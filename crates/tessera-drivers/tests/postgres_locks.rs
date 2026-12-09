//! PostgreSQL 锁等待：一个会话锁住行时，另一个会话的等待关系要能查出来。
//!
//! 数据来自 `Connection::locks()`（`pg_blocking_pids`），界面上的
//! 「锁等待」面板和终止按钮都走这条路径。

mod common;

use std::sync::mpsc;
use std::time::Duration;

use tessera_core::{Connection, QueryOptions};

fn exec(conn: &mut Box<dyn Connection>, sql: &str) {
    conn.query_with(sql, QueryOptions { max_rows: 10 })
        .unwrap_or_else(|error| panic!("执行失败：{error}\n{sql}"));
}

fn scalar(conn: &mut Box<dyn Connection>, sql: &str) -> String {
    let result = conn
        .query_with(sql, QueryOptions { max_rows: 1 })
        .unwrap_or_else(|error| panic!("查询失败：{error}\n{sql}"));
    result
        .rows
        .first()
        .and_then(|row| row.first())
        .map(|value| value.display())
        .unwrap_or_default()
}

#[test]
fn lock_wait_is_reported_with_blocking_pid() {
    let Some(profile) = common::postgres(Some("shop")) else {
        return;
    };
    let Some(mut blocker) = common::connect(&profile) else {
        return;
    };
    // 从第三条连接观察：如果用 blocker 自己查，它当前的查询会变成
    // 这条锁查询本身，面板里就看不到真正的 UPDATE 了。
    let Some(mut observer) = common::connect(&profile) else {
        return;
    };

    exec(&mut blocker, "DROP TABLE IF EXISTS lock_probe");
    exec(
        &mut blocker,
        "CREATE TABLE lock_probe (id integer PRIMARY KEY, n integer NOT NULL)",
    );
    exec(&mut blocker, "INSERT INTO lock_probe VALUES (1, 1)");

    let blocker_pid = scalar(&mut blocker, "SELECT pg_backend_pid()");
    exec(&mut blocker, "BEGIN");
    exec(&mut blocker, "UPDATE lock_probe SET n = n + 1 WHERE id = 1");

    // 第二条连接在另一个线程里等这把锁；先把它的 pid 传回来。
    let mut waiter_profile = profile.clone();
    waiter_profile.name = String::from("lock-waiter");
    let (tx, rx) = mpsc::channel::<String>();
    let waiter = std::thread::spawn(move || {
        let registry = tessera_drivers::default_registry();
        let mut conn = registry.connect(&waiter_profile).expect("waiter connect");
        let pid = scalar(&mut conn, "SELECT pg_backend_pid()");
        conn.query_with("SET lock_timeout = '10s'", QueryOptions { max_rows: 0 })
            .expect("set lock_timeout");
        let _ = tx.send(pid);
        // 阻塞在这里，直到 blocker 回滚。
        let _ = conn.query_with(
            "UPDATE lock_probe SET n = n + 1 WHERE id = 1",
            QueryOptions { max_rows: 0 },
        );
    });

    let waiter_pid = rx
        .recv_timeout(Duration::from_secs(10))
        .expect("应拿到等待会话的 pid");
    std::thread::sleep(Duration::from_millis(800));

    let locks = observer.locks().expect("读取锁等待应成功");
    let pair = locks
        .iter()
        .find(|lock| lock.blocked_pid == waiter_pid && lock.blocking_pid == blocker_pid)
        .unwrap_or_else(|| {
            panic!(
                "应找到 {waiter_pid} 等 {blocker_pid} 的锁，实际 {locks:?}"
            )
        });
    assert!(pair.wait_seconds >= 1, "等待秒数应 >= 1：{pair:?}");
    assert!(
        pair.blocked_statement.to_lowercase().contains("update"),
        "被阻塞语句应包含 UPDATE：{pair:?}"
    );
    assert!(
        pair.blocking_statement.to_lowercase().contains("update"),
        "阻塞者语句应包含 UPDATE：{pair:?}"
    );

    exec(&mut blocker, "ROLLBACK");
    waiter.join().expect("等待线程应结束");
    exec(&mut blocker, "DROP TABLE lock_probe");
    observer.close();
    blocker.close();
}
