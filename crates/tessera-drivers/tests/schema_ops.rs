//! 库 / 表的增删改端到端验证。
//!
//! 只跑本机 Docker 测试库（`127.0.0.1:13306`），`TESSERA_TEST_MYSQL=0` 跳过。
//! **不要**把这里改成指向任何外部环境：这些用例会真的建库、删库、删表。

mod common;

use tessera_core::{ExecOptions, 
    ColumnDef, NamespaceOptions, SessionCommand, SessionEvent, SessionHandle,
    TableAlter, Value,
};
use std::time::Duration;

fn wait_for<F>(handle: &SessionHandle, mut matches: F) -> SessionEvent
where
    F: FnMut(&SessionEvent) -> bool,
{
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    loop {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        assert!(!remaining.is_zero(), "等待会话事件超时");
        let event = handle
            .recv_timeout(remaining)
            .unwrap_or_else(|| panic!("等待会话事件超时"));
        if matches(&event) {
            return event;
        }
    }
}

fn connect() -> Option<SessionHandle> {
    let profile = common::mysql(Some("shop"))?;
    common::session(profile)
}

/// 发一条命令并等它对应的结果事件。
fn run(handle: &SessionHandle, command: SessionCommand, expect: &str) -> String {
    handle.send(command);
    let event = wait_for(handle, |e| {
        matches!(
            e,
            SessionEvent::SchemaChanged { .. }
                | SessionEvent::SchemaChangeFailed { .. }
                | SessionEvent::Result { .. }
        )
    });
    match event {
        SessionEvent::SchemaChanged { action, detail, .. } => {
            assert_eq!(action, expect, "unexpected action");
            detail
        }
        SessionEvent::SchemaChangeFailed { action, message } => {
            panic!("{action} 失败：{message}")
        }
        SessionEvent::Result { .. } => {
            wait_for(handle, |e| matches!(e, SessionEvent::QueryDone { .. }));
            String::new()
        }
        _ => unreachable!(),
    }
}

fn scalar(handle: &SessionHandle, sql: &str) -> String {
    handle.send(SessionCommand::Query {
        statements: vec![sql.to_string()],
        max_rows: 10,
        namespace: None,
        options: ExecOptions::default(),
    });
    let result = match wait_for(handle, |e| matches!(e, SessionEvent::Result { .. })) {
        SessionEvent::Result { result, .. } => result,
        _ => unreachable!(),
    };
    wait_for(handle, |e| matches!(e, SessionEvent::QueryDone { .. }));
    result
        .rows
        .first()
        .and_then(|row| row.first())
        .map(Value::display)
        .unwrap_or_default()
}

/// 建库 → 建表 → 重命名表 → 删表 → 删库，全链路。
#[test]
fn mysql_create_rename_drop_namespace_and_table() {
    let Some(handle) = connect() else { return };

    let db = String::from("tessera_ops_probe");
    let db2 = String::from("tessera_ops_probe_renamed");

    // 清掉上次可能的残留，保证幂等。
    for name in [&db, &db2] {
        let _ = handle.recv_timeout(Duration::from_millis(10));
        handle.send(SessionCommand::DropNamespace { name: name.clone() });
        let _ = handle.recv_timeout(Duration::from_secs(5));
    }

    // 建库（带字符集）。
    run(
        &handle,
        SessionCommand::CreateNamespace {
            name: db.clone(),
            options: NamespaceOptions {
                charset: String::from("utf8mb4"),
                collation: String::new(),
            },
        },
        "createNamespace",
    );
    assert_eq!(
        scalar(
            &handle,
            &format!(
                "SELECT COUNT(*) FROM information_schema.schemata WHERE schema_name = '{db}'"
            )
        ),
        "1",
        "库应当已创建"
    );

    // 建表 + 插数据（用 namespace 切到新库，验证 use_namespace 生效）。
    run(
        &handle,
        SessionCommand::Query {
            statements: vec![
                "CREATE TABLE probe (id INT PRIMARY KEY, name VARCHAR(32))".to_string(),
            ],
            max_rows: 10,
            namespace: Some(db.clone()),
            options: ExecOptions::default(),
        },
        "",
    );
    run(
        &handle,
        SessionCommand::Query {
            statements: vec![
                "INSERT INTO probe VALUES (1, '张三'), (2, '李四')".to_string()
            ],
            max_rows: 10,
            namespace: Some(db.clone()),
            options: ExecOptions::default(),
        },
        "",
    );
    assert_eq!(
        scalar(&handle, &format!("SELECT COUNT(*) FROM `{db}`.probe")),
        "2"
    );

    // 重命名表。
    run(
        &handle,
        SessionCommand::RenameTable {
            namespace: Some(db.clone()),
            from: String::from("probe"),
            to: String::from("probe_renamed"),
        },
        "renameTable",
    );
    assert_eq!(
        scalar(&handle, &format!("SELECT COUNT(*) FROM `{db}`.probe_renamed")),
        "2",
        "重命名后数据应当还在"
    );

    // 删表。
    handle.send(SessionCommand::DropTable {
        namespace: Some(db.clone()),
        targets: vec![tessera_core::DropTarget::table("probe_renamed")],
    });
    match wait_for(&handle, |e| {
        matches!(e, SessionEvent::ObjectsDropped { .. })
    }) {
        SessionEvent::ObjectsDropped { dropped, failed, .. } => {
            assert_eq!(dropped, ["probe_renamed"], "应当删掉这张表");
            assert!(failed.is_empty(), "不应有失败：{failed:?}");
        }
        _ => unreachable!(),
    }
    assert_eq!(
        scalar(
            &handle,
            &format!(
                "SELECT COUNT(*) FROM information_schema.tables \
                 WHERE table_schema = '{db}' AND table_name = 'probe_renamed'"
            )
        ),
        "0",
        "表应当已删除"
    );

    // 重命名数据库：建新库 → 搬表 → 删旧库。
    run(
        &handle,
        SessionCommand::Query {
            statements: vec![
                format!("CREATE TABLE `{db}`.keepme (id INT PRIMARY KEY)"),
                format!("INSERT INTO `{db}`.keepme VALUES (7)"),
            ],
            max_rows: 10,
            namespace: None,
            options: ExecOptions::default(),
        },
        "",
    );
    run(
        &handle,
        SessionCommand::RenameNamespace {
            from: db.clone(),
            to: db2.clone(),
        },
        "renameNamespace",
    );
    assert_eq!(
        scalar(
            &handle,
            &format!(
                "SELECT COUNT(*) FROM information_schema.schemata WHERE schema_name = '{db}'"
            )
        ),
        "0",
        "旧库应当已删除"
    );
    assert_eq!(
        scalar(&handle, &format!("SELECT COUNT(*) FROM `{db2}`.keepme")),
        "1",
        "表应当已搬到新库且数据完整"
    );

    // 删库收尾。
    run(
        &handle,
        SessionCommand::DropNamespace { name: db2.clone() },
        "dropNamespace",
    );
    assert_eq!(
        scalar(
            &handle,
            &format!(
                "SELECT COUNT(*) FROM information_schema.schemata WHERE schema_name = '{db2}'"
            )
        ),
        "0",
        "库应当已删除"
    );
}

/// 不支持的操作要报明确的错误，而不是静默成功。
///
/// 这里用「删一个不存在的库」验证失败路径——**不能**拿系统库做实验：
/// MySQL 的 `RENAME TABLE` 真的会把 `information_schema` 里的表搬走。
#[test]
fn failing_operations_report_errors() {
    let Some(handle) = connect() else { return };

    handle.send(SessionCommand::RenameTable {
        namespace: Some(String::from("shop")),
        from: String::from("tessera_no_such_table_xyz"),
        to: String::from("whatever"),
    });
    let event = wait_for(&handle, |e| {
        matches!(
            e,
            SessionEvent::SchemaChanged { .. } | SessionEvent::SchemaChangeFailed { .. }
        )
    });
    assert!(
        matches!(event, SessionEvent::SchemaChangeFailed { .. }),
        "重命名不存在的表应当失败：{event:?}"
    );
}
/// 复制表：结构与数据都要过来，且目标名冲突时不覆盖。
#[test]
fn mysql_duplicate_table_copies_structure_and_data() {
    let Some(handle) = connect() else { return };

    let db = String::from("tessera_dup_probe");
    // 用带 IF EXISTS 的语句清场：DropNamespace 对不存在的库会报错（这是对的，
    // 用户点删库时应该知道它不存在），测试里不该依赖它来兜底。
    handle.send(SessionCommand::Query {
        statements: vec![format!("DROP DATABASE IF EXISTS `{db}`")],
        max_rows: 10,
        namespace: None,
        options: ExecOptions::default(),
    });
    wait_for(&handle, |e| matches!(e, SessionEvent::QueryDone { .. }));

    run(
        &handle,
        SessionCommand::CreateNamespace {
            name: db.clone(),
            options: NamespaceOptions::default(),
        },
        "createNamespace",
    );

    for sql in [
        "CREATE TABLE src (id INT PRIMARY KEY, v VARCHAR(32) NOT NULL, KEY idx_v (v))".to_string(),
        "INSERT INTO src VALUES (1,'a'),(2,'b'),(3,'c')".to_string(),
    ] {
        handle.send(SessionCommand::Query {
            statements: vec![sql],
            max_rows: 10,
            namespace: Some(db.clone()),
            options: ExecOptions::default(),
        });
        wait_for(&handle, |e| matches!(e, SessionEvent::QueryDone { .. }));
    }

    // 带数据复制。
    run(
        &handle,
        SessionCommand::DuplicateTable {
            namespace: Some(db.clone()),
            from: String::from("src"),
            to: String::from("dst"),
            with_data: true,
        },
        "duplicateTable",
    );
    assert_eq!(
        scalar(&handle, &format!("SELECT COUNT(*) FROM `{db}`.dst")),
        "3",
        "复制后的行数应与源表一致"
    );
    // 索引也应当被 CREATE TABLE ... LIKE 带过来。
    assert_eq!(
        scalar(
            &handle,
            &format!(
                "SELECT COUNT(DISTINCT index_name) FROM information_schema.statistics \
                 WHERE table_schema = '{db}' AND table_name = 'dst' AND index_name <> 'PRIMARY'"
            )
        ),
        "1",
        "索引应当一并复制"
    );

    // 仅结构复制：新表为空。
    run(
        &handle,
        SessionCommand::DuplicateTable {
            namespace: Some(db.clone()),
            from: String::from("src"),
            to: String::from("dst_schema_only"),
            with_data: false,
        },
        "duplicateTable",
    );
    assert_eq!(
        scalar(&handle, &format!("SELECT COUNT(*) FROM `{db}`.dst_schema_only")),
        "0",
        "仅结构复制不应带数据"
    );

    // 目标已存在时失败，且不覆盖原表。
    handle.send(SessionCommand::DuplicateTable {
        namespace: Some(db.clone()),
        from: String::from("src"),
        to: String::from("dst"),
        with_data: true,
    });
    let event = wait_for(&handle, |e| {
        matches!(
            e,
            SessionEvent::SchemaChanged { .. } | SessionEvent::SchemaChangeFailed { .. }
        )
    });
    assert!(
        matches!(event, SessionEvent::SchemaChangeFailed { .. }),
        "重名复制应当失败：{event:?}"
    );
    assert_eq!(
        scalar(&handle, &format!("SELECT COUNT(*) FROM `{db}`.dst")),
        "3",
        "失败不应影响已存在的表"
    );

    handle.send(SessionCommand::DropNamespace { name: db });
    let _ = handle.recv_timeout(Duration::from_secs(5));
}


/// 列属性（自增 / 无符号 / 填充零 / 注释）要能读出来，也要能写回去。
#[test]
fn mysql_column_attributes_roundtrip() {
    let Some(handle) = connect() else { return };

    let db = String::from("tessera_attr_probe");
    handle.send(SessionCommand::Query {
        statements: vec![format!("DROP DATABASE IF EXISTS `{db}`")],
        max_rows: 10,
        namespace: None,
        options: ExecOptions::default(),
    });
    wait_for(&handle, |e| matches!(e, SessionEvent::QueryDone { .. }));

    run(
        &handle,
        SessionCommand::CreateNamespace {
            name: db.clone(),
            options: NamespaceOptions::default(),
        },
        "createNamespace",
    );

    run(
        &handle,
        SessionCommand::Query {
            statements: vec![
                "CREATE TABLE attrs (                   id INT UNSIGNED NOT NULL AUTO_INCREMENT PRIMARY KEY,                    qty INT UNSIGNED ZEROFILL NOT NULL DEFAULT 0,                    name VARCHAR(32) COMMENT '名字')"
                    .to_string(),
            ],
            max_rows: 10,
            namespace: Some(db.clone()),
            options: ExecOptions::default(),
        },
        "",
    );

    // 读回来：属性必须还原。
    handle.send(SessionCommand::Columns {
        namespace: Some(db.clone()),
        table: String::from("attrs"),
    });
    let columns = match wait_for(&handle, |e| matches!(e, SessionEvent::Columns { .. })) {
        SessionEvent::Columns { columns, .. } => columns,
        _ => unreachable!(),
    };
    assert_eq!(columns.len(), 3);

    let id = &columns[0];
    assert_eq!(id.name, "id");
    assert!(id.auto_increment, "id 应当是自增");
    assert!(id.unsigned, "id 应当是无符号");
    assert_eq!(
        id.type_name.as_deref(),
        Some("int"),
        "unsigned 应当从类型文本里拆出来，实际 {:?}",
        id.type_name
    );
    assert!(id.primary_key);

    let qty = &columns[1];
    assert!(qty.unsigned, "qty 应当是无符号");
    assert!(qty.zerofill, "qty 应当是填充零");
    // ZEROFILL 会带出显示宽度 `int(10)`；设计器会把它拆成类型 + 长度两格，
    // 这里断言修饰词已经剥掉、类型名本身还在。
    let qty_type = qty.type_name.as_deref().unwrap_or("");
    assert!(
        qty_type.starts_with("int"),
        "qty 的类型应当是 int 系，实际 {qty_type:?}"
    );
    assert!(
        !qty_type.contains("unsigned") && !qty_type.contains("zerofill"),
        "修饰词应当已经从类型文本里剥离，实际 {qty_type:?}"
    );

    let name = &columns[2];
    assert_eq!(name.comment.as_deref(), Some("名字"));
    assert!(!name.auto_increment);
    assert!(!name.unsigned);

    // 写回去：用设计器提交的形状（unsigned + auto_increment）。
    // 注意 AlterTable 发的是 AlterDone / AlterFailed，不是 SchemaChanged。
    run(
        &handle,
        SessionCommand::Query {
            statements: vec![String::from("CREATE TABLE seq_probe (k INT NOT NULL)")],
            max_rows: 10,
            namespace: Some(db.clone()),
            options: ExecOptions::default(),
        },
        "",
    );
    handle.send(SessionCommand::AlterTable {
        namespace: Some(db.clone()),
        table: String::from("seq_probe"),
        alter: TableAlter {
            add: vec![ColumnDef {
                name: String::from("seq"),
                type_name: String::from("bigint"),
                not_null: true,
                // MySQL 要求自增列必须是键，所以这里同时设成主键。
                primary_key: true,
                default_value: None,
                comment: Some(String::from("序号")),
                auto_increment: true,
                unsigned: true,
                zerofill: false,
            }],
            // 设计器会把勾了主键的列放进 newPrimaryKey。
            new_primary_key: vec![String::from("seq")],
            ..TableAlter::default()
        },
    });
    match wait_for(&handle, |e| {
        matches!(
            e,
            SessionEvent::AlterDone { .. } | SessionEvent::AlterFailed { .. }
        )
    }) {
        SessionEvent::AlterDone { .. } => {}
        SessionEvent::AlterFailed { message } => panic!("ALTER 失败：{message}"),
        _ => unreachable!(),
    }

    handle.send(SessionCommand::Columns {
        namespace: Some(db.clone()),
        table: String::from("seq_probe"),
    });
    let after = match wait_for(&handle, |e| matches!(e, SessionEvent::Columns { .. })) {
        SessionEvent::Columns { columns, .. } => columns,
        _ => unreachable!(),
    };
    let seq = after.iter().find(|c| c.name == "seq").expect("seq 应当存在");
    assert!(seq.unsigned, "写回的 unsigned 应当保留");
    assert!(seq.auto_increment, "写回的 auto_increment 应当保留");
    assert_eq!(seq.comment.as_deref(), Some("序号"));

    handle.send(SessionCommand::Query {
        statements: vec![format!("DROP DATABASE IF EXISTS `{db}`")],
        max_rows: 10,
        namespace: None,
        options: ExecOptions::default(),
    });
    wait_for(&handle, |e| matches!(e, SessionEvent::QueryDone { .. }));
}
