//! SQL 转储的端到端验证：导出的脚本必须能被同方言重新回放。
//!
//! 用 SQLite 是因为它能在一个进程里建库、导出、再建一个空库回放，
//! 全程不需要外部服务；MySQL / PostgreSQL 的方言钩子由 `dump` 单元测试覆盖。

mod common;

use tessera_core::{dump_sql, ConnectionProfile, DriverRegistry, QueryOptions, DumpOptions};
use tessera_drivers::default_registry;

fn temp_path(tag: &str) -> std::path::PathBuf {
    let mut path = std::env::temp_dir();
    path.push(format!(
        "tessera_dump_{tag}_{}_{}.db",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    path
}

fn connect(path: &std::path::Path) -> Box<dyn tessera_core::Connection> {
    let registry: DriverRegistry = default_registry();
    let mut profile = ConnectionProfile::new("sqlite", "dump-test");
    profile.database = path.display().to_string();
    registry.connect(&profile).expect("connect sqlite")
}

#[test]
fn sqlite_dump_roundtrips_into_a_fresh_database() {
    let source_path = temp_path("src");
    tessera_drivers::sqlite::create_demo_database(&source_path).expect("create demo");

    let registry = default_registry();
    let driver = registry.find("sqlite").expect("sqlite driver");
    let mut source = connect(&source_path);

    // 示例库的 users 有 5 行以上；记下来作为回放后的断言。
    let before = source
        .query_with("SELECT COUNT(*) FROM users", QueryOptions { max_rows: 10 })
        .expect("count source");
    let users = match before.rows.first().and_then(|row| row.first()) {
        Some(tessera_core::Value::Integer(n)) => *n,
        other => panic!("unexpected count: {other:?}"),
    };
    assert!(users > 0, "示例库应当有数据");

    let options = DumpOptions {
        namespace: Some(String::from("main")),
        ..DumpOptions::default()
    };
    let (script, stats) = dump_sql(source.as_mut(), driver, &options, |_| {}).expect("dump");

    // 结构 + 数据都在，且脚本带事务包裹（SQLite 方言的 preamble/epilogue）。
    assert!(stats.tables >= 2, "示例库至少有两张表，实际 {}", stats.tables);
    assert!(stats.rows > 0, "默认选项应当导出数据");
    assert!(script.contains("CREATE TABLE"), "脚本应包含建表语句");
    assert!(script.contains("INSERT INTO"), "脚本应包含插入语句");
    assert!(script.contains("PRAGMA foreign_keys = OFF"), "应关外键检查");
    assert!(script.contains("COMMIT;"), "应以 COMMIT 结尾");
    // 脚本不能带命名空间前缀：否则导进别的库（文件）要先全文替换。
    assert!(
        !script.contains("\"main\"."),
        "默认不应带命名空间前缀，实际脚本：\n{script}"
    );

    // 回放到一个全新的空库：这是「导出的 SQL 真的能用」的唯一硬证据。
    let target_path = temp_path("dst");
    let mut target = connect(&target_path);
    for statement in script.split(";\n") {
        let sql = statement.trim();
        if sql.is_empty() || sql.starts_with("--") {
            continue;
        }
        // 逐条执行，出错时把语句带进断言便于定位。
        target
            .query_with(sql, QueryOptions { max_rows: 10 })
            .unwrap_or_else(|err| panic!("回放失败：{err}\n语句：{sql}"));
    }

    let after = target
        .query_with("SELECT COUNT(*) FROM users", QueryOptions { max_rows: 10 })
        .expect("count target");
    assert_eq!(
        after.rows.first().and_then(|row| row.first()),
        Some(&tessera_core::Value::Integer(users)),
        "回放后的行数应与源库一致"
    );

    let _ = std::fs::remove_file(&source_path);
    let _ = std::fs::remove_file(&target_path);
}

#[test]
fn sqlite_dump_structure_only_has_no_inserts() {
    let source_path = temp_path("schema");
    tessera_drivers::sqlite::create_demo_database(&source_path).expect("create demo");

    let registry = default_registry();
    let driver = registry.find("sqlite").expect("sqlite driver");
    let mut source = connect(&source_path);

    let options = DumpOptions {
        namespace: Some(String::from("main")),
        include_data: false,
        ..DumpOptions::default()
    };
    let (script, stats) = dump_sql(source.as_mut(), driver, &options, |_| {}).expect("dump");
    assert_eq!(stats.rows, 0);
    assert!(script.contains("CREATE TABLE"));
    assert!(!script.contains("INSERT INTO"), "仅结构时不应有插入语句");

    let _ = std::fs::remove_file(&source_path);
}

/// 真实 MySQL 的转储：验证方言钩子（SET NAMES / 外键开关 / USE）、
/// 视图只导出定义不导出数据、以及脚本能回放到另一个库。
///
/// 需要一个可用的 MySQL：默认连本机 `127.0.0.1:13306`（docker 测试库），
/// 用 `TESSERA_TEST_MYSQL=0` 跳过。
#[test]
fn mysql_dump_roundtrips_into_a_fresh_database() {
    let registry = default_registry();
    let driver = registry.find("mysql").expect("mysql driver");

    let Some(profile) = common::mysql(Some("shop")) else {
        return;
    };
    let Some(mut source) = common::connect(&profile) else {
        return;
    };

    // 造一个干净的源库：一张表 + 一个视图，带中文与引号。
    let setup = [
        "DROP VIEW IF EXISTS v_dump_check",
        "DROP TABLE IF EXISTS dump_check",
        "CREATE TABLE dump_check (id INT PRIMARY KEY, name VARCHAR(64) NOT NULL, note TEXT)",
        "INSERT INTO dump_check VALUES (1, '张三', 'it''s a test'), (2, '李四', NULL)",
        "CREATE VIEW v_dump_check AS SELECT id, name FROM dump_check",
    ];
    for sql in setup {
        source
            .query_with(sql, QueryOptions { max_rows: 10 })
            .unwrap_or_else(|err| panic!("准备失败：{err}\n{sql}"));
    }

    let options = DumpOptions {
        namespace: Some(String::from("shop")),
        tables: vec![String::from("dump_check"), String::from("v_dump_check")],
        ..DumpOptions::default()
    };
    let (script, stats) = dump_sql(source.as_mut(), driver, &options, |_| {}).expect("dump");

    // 方言钩子：字符集、外键开关。
    assert!(script.contains("SET NAMES utf8mb4;"), "应有字符集声明");
    assert!(script.contains("SET FOREIGN_KEY_CHECKS = 0;"), "应关外键检查");
    assert!(script.contains("SET FOREIGN_KEY_CHECKS = 1;"), "应恢复外键检查");
    // 关键：脚本不能带库名，否则导进改了名的库要先全文替换。
    assert!(
        !script.contains("USE `shop`"),
        "默认不应写 USE 语句，实际脚本：\n{script}"
    );
    assert!(
        !script.contains("`shop`."),
        "默认不应带库前缀，实际脚本：\n{script}"
    );
    // 视图只有定义，没有 INSERT。
    assert!(script.contains("CREATE VIEW") || script.contains("VIEW `v_dump_check`"));
    assert!(
        !script.contains("INSERT INTO `v_dump_check`"),
        "视图不应导出数据"
    );
    // 中文与引号正确转义：MySQL 方言用反斜杠转义单引号。
    assert!(script.contains("张三"));
    assert!(
        script.contains("it\\'s a test"),
        "MySQL 的字符串应当用反斜杠转义单引号，实际脚本：\n{script}"
    );
    assert_eq!(stats.tables, 2, "应当处理两张对象");

    // 回放到另一个库：脚本里没有任何库名，切到目标库后原样执行即可。
    let target = String::from("shop_dump_target");
    for sql in [
        format!("DROP DATABASE IF EXISTS `{target}`"),
        format!("CREATE DATABASE `{target}` CHARACTER SET utf8mb4"),
    ] {
        source
            .query_with(&sql, QueryOptions { max_rows: 10 })
            .unwrap_or_else(|err| panic!("建目标库失败：{err}"));
    }

    // 切到目标库，等价于导入时选「运行到 shop_dump_target」。
    source
        .query_with(
            &format!("USE `{target}`"),
            QueryOptions { max_rows: 10 },
        )
        .unwrap_or_else(|err| panic!("切库失败：{err}"));

    for statement in script.split(";\n") {
        let sql = statement.trim();
        if sql.is_empty() || sql.starts_with("--") {
            continue;
        }
        // 跳过 MySQL 客户端专用语句；其余**原样执行**，不做任何替换。
        if sql.starts_with("SET NAMES") {
            continue;
        }
        source
            .query_with(sql, QueryOptions { max_rows: 10 })
            .unwrap_or_else(|err| panic!("回放失败：{err}\n语句：{sql}"));
    }

    let check = source
        .query_with(
            &format!("SELECT COUNT(*) FROM `{target}`.dump_check"),
            QueryOptions { max_rows: 10 },
        )
        .expect("count target");
    assert_eq!(
        check.rows.first().and_then(|row| row.first()),
        Some(&tessera_core::Value::Integer(2)),
        "回放后应有 2 行"
    );

    // 清理。
    for sql in [
        String::from("DROP VIEW IF EXISTS v_dump_check"),
        String::from("DROP TABLE IF EXISTS dump_check"),
        format!("DROP DATABASE IF EXISTS `{target}`"),
    ] {
        let _ = source.query_with(&sql, QueryOptions { max_rows: 10 });
    }
}
