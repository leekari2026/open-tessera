//! 批量删除表 / 视图的端到端验证。
//!
//! 只跑本机 Docker 测试库（`127.0.0.1:13306`），`TESSERA_TEST_MYSQL=0` 跳过。
//!
//! 覆盖三个真实踩过的坑：
//! 1. 视图混在表里一起删——`DROP TABLE` 对视图无效，必须 `DROP VIEW`
//! 2. 表之间有外键引用——逐条删要先排依赖顺序
//! 3. 别的会话占着元数据锁——`DROP` 会一直等，把会话线程卡死

mod common;

use std::time::{Duration, Instant};
use tessera_core::{
    DropTarget, ExecOptions, SessionCommand, SessionEvent, SessionHandle,
};

fn wait_for<F: FnMut(&SessionEvent) -> bool>(
    handle: &SessionHandle,
    mut matches: F,
    timeout: Duration,
) -> Option<SessionEvent> {
    let deadline = Instant::now() + timeout;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return None;
        }
        let event = handle.recv_timeout(remaining)?;
        if matches(&event) {
            return Some(event);
        }
    }
}

fn connect() -> Option<SessionHandle> {
    let profile = common::mysql(None)?;
    common::session(profile)
}

/// 在连接默认库上执行一批语句。
fn exec(handle: &SessionHandle, statements: Vec<String>) {
    handle.send(SessionCommand::Query {
        statements,
        max_rows: 10,
        namespace: None,
        options: ExecOptions::default(),
    });
    let done = wait_for(
        handle,
        |e| {
            matches!(
                e,
                SessionEvent::QueryDone { .. } | SessionEvent::QueryFailed { .. }
            )
        },
        Duration::from_secs(30),
    );
    assert!(done.is_some(), "执行语句超时");
}

fn scalar(handle: &SessionHandle, sql: &str) -> String {
    handle.send(SessionCommand::Query {
        statements: vec![sql.to_string()],
        max_rows: 1,
        namespace: None,
        options: ExecOptions::default(),
    });
    let result = match wait_for(
        handle,
        |e| matches!(e, SessionEvent::Result { .. }),
        Duration::from_secs(20),
    ) {
        Some(SessionEvent::Result { result, .. }) => result,
        _ => panic!("查询没有返回结果：{sql}"),
    };
    result
        .rows
        .first()
        .and_then(|row| row.first())
        .map(|value| value.display())
        .unwrap_or_default()
}

/// 发一条删除命令并等它的结果。
/// 删除结果：成功的对象名 + 失败项（名称，原因）。
type DropResult = (Vec<String>, Vec<(String, String)>);

fn drop_targets(
    handle: &SessionHandle,
    namespace: Option<&str>,
    targets: Vec<DropTarget>,
    timeout: Duration,
) -> Option<DropResult> {
    handle.send(SessionCommand::DropTable {
        namespace: namespace.map(str::to_string),
        targets,
    });
    match wait_for(
        handle,
        |e| matches!(e, SessionEvent::ObjectsDropped { .. }),
        timeout,
    ) {
        Some(SessionEvent::ObjectsDropped {
            dropped, failed, ..
        }) => Some((
            dropped,
            failed
                .into_iter()
                .map(|failure| (failure.name, failure.message))
                .collect(),
        )),
        _ => None,
    }
}

#[test]
fn drops_tables_and_views_together() {
    let Some(handle) = connect() else { return };
    let db = "tessera_drop_mixed";
    exec(
        &handle,
        vec![
            format!("DROP DATABASE IF EXISTS `{db}`"),
            format!("CREATE DATABASE `{db}`"),
            format!("CREATE TABLE `{db}`.t1 (id INT PRIMARY KEY) ENGINE=InnoDB"),
            format!("CREATE TABLE `{db}`.t2 (id INT PRIMARY KEY) ENGINE=InnoDB"),
            format!("CREATE VIEW `{db}`.v1 AS SELECT id FROM `{db}`.t1"),
        ],
    );

    let (dropped, failed) = drop_targets(
        &handle,
        Some(db),
        vec![
            DropTarget::table("t1"),
            DropTarget::table("t2"),
            DropTarget::view("v1"),
        ],
        Duration::from_secs(30),
    )
    .expect("删除没有返回结果");

    assert!(failed.is_empty(), "不应有失败：{failed:?}");
    assert_eq!(dropped.len(), 3, "三个对象都应删掉：{dropped:?}");
    assert_eq!(
        scalar(
            &handle,
            &format!("SELECT COUNT(*) FROM information_schema.tables WHERE table_schema = '{db}'")
        ),
        "0",
        "库里不应再有对象"
    );
    exec(&handle, vec![format!("DROP DATABASE IF EXISTS `{db}`")]);
}

#[test]
fn drops_tables_with_foreign_key_between_them() {
    let Some(handle) = connect() else { return };
    let db = "tessera_drop_fk";
    exec(
        &handle,
        vec![
            format!("DROP DATABASE IF EXISTS `{db}`"),
            format!("CREATE DATABASE `{db}`"),
            format!("CREATE TABLE `{db}`.parent (id INT PRIMARY KEY) ENGINE=InnoDB"),
            format!(
                "CREATE TABLE `{db}`.child (id INT PRIMARY KEY, pid INT, \
                 CONSTRAINT fk_child FOREIGN KEY (pid) REFERENCES `{db}`.parent(id)) ENGINE=InnoDB"
            ),
        ],
    );

    // 故意按「先父后子」提交：逐条删时第一条就会因外键报错。
    let (dropped, failed) = drop_targets(
        &handle,
        Some(db),
        vec![DropTarget::table("parent"), DropTarget::table("child")],
        Duration::from_secs(30),
    )
    .expect("删除没有返回结果");

    assert!(failed.is_empty(), "外键互引的表应当能一起删掉：{failed:?}");
    assert_eq!(dropped.len(), 2, "两张表都应删掉：{dropped:?}");
    exec(&handle, vec![format!("DROP DATABASE IF EXISTS `{db}`")]);
}

#[test]
fn reports_failure_for_table_referenced_outside_the_batch() {
    let Some(handle) = connect() else { return };
    let db = "tessera_drop_fk_outside";
    exec(
        &handle,
        vec![
            format!("DROP DATABASE IF EXISTS `{db}`"),
            format!("CREATE DATABASE `{db}`"),
            format!("CREATE TABLE `{db}`.parent (id INT PRIMARY KEY) ENGINE=InnoDB"),
            format!(
                "CREATE TABLE `{db}`.outsider (id INT PRIMARY KEY, pid INT, \
                 CONSTRAINT fk_out FOREIGN KEY (pid) REFERENCES `{db}`.parent(id)) ENGINE=InnoDB"
            ),
        ],
    );

    let (dropped, failed) = drop_targets(
        &handle,
        Some(db),
        vec![DropTarget::table("parent")],
        Duration::from_secs(30),
    )
    .expect("删除没有返回结果");

    assert!(dropped.is_empty(), "被批次外的表引用时删不掉：{dropped:?}");
    assert_eq!(failed.len(), 1, "应当带回一条失败原因");
    assert_eq!(failed[0].0, "parent");
    assert!(
        failed[0].1.contains("foreign key") || failed[0].1.contains("3730"),
        "失败原因应说明是外键引用：{}",
        failed[0].1
    );
    exec(&handle, vec![format!("DROP DATABASE IF EXISTS `{db}`")]);
}

#[test]
fn metadata_lock_does_not_hang_the_session() {
    let Some(handle) = connect() else { return };
    let db = "tessera_drop_mdl";
    exec(
        &handle,
        vec![
            format!("DROP DATABASE IF EXISTS `{db}`"),
            format!("CREATE DATABASE `{db}`"),
            format!("CREATE TABLE `{db}`.locked (id INT PRIMARY KEY) ENGINE=InnoDB"),
        ],
    );

    // 另一条连接开事务读表且不提交：它会一直持有这张表的元数据锁。
    let pool = mysql::Pool::new(
        mysql::Opts::from_url("mysql://root:tessera@127.0.0.1:13306/tessera_drop_mdl").unwrap(),
    )
    .unwrap();
    let mut blocker = pool.get_conn().unwrap();
    use mysql::prelude::Queryable;
    blocker.query_drop("START TRANSACTION").unwrap();
    let _: Option<u32> = blocker
        .query_first("SELECT id FROM locked LIMIT 1")
        .unwrap();

    // 删除必须在上限内返回失败，而不是永远挂着。
    let started = Instant::now();
    let outcome = drop_targets(
        &handle,
        Some(db),
        vec![DropTarget::table("locked")],
        // 驱动侧把 lock_wait_timeout 压到了 15 秒，这里留出余量。
        Duration::from_secs(40),
    );
    let elapsed = started.elapsed();

    let (dropped, failed) = outcome.expect("删除卡住没返回：元数据锁把会话堵死了");
    assert!(dropped.is_empty(), "锁没释放时删不掉：{dropped:?}");
    assert_eq!(failed.len(), 1, "应当带回锁等待失败原因");
    assert!(
        elapsed < Duration::from_secs(35),
        "应当在锁等待上限内返回，实际用了 {elapsed:?}"
    );

    // 关键：会话没被卡死，后面的命令照样能跑。
    assert_eq!(
        scalar(&handle, "SELECT 1"),
        "1",
        "删表失败后会话应当仍然可用"
    );

    blocker.query_drop("ROLLBACK").unwrap();
    exec(&handle, vec![format!("DROP DATABASE IF EXISTS `{db}`")]);
}
