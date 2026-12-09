//! 多查询窗口的库隔离：同一个连接上交替对不同库执行，结果不能串。
//!
//! 对应修复前的真实缺陷：查询只带 `connId`，库取自连接的 `currentDatabase`，
//! 于是「在 A 库的窗口执行」与「在 B 库的窗口执行」互相覆盖。
//! 每个查询窗口各自持有自己的库/模式，这里用
//! `SessionCommand::Query.namespace` 实现同样的语义。
//!
//! 需要 MySQL 测试库（默认 `127.0.0.1:13306`，`TESSERA_TEST_MYSQL=0` 跳过）。

mod common;

use tessera_core::{ExecOptions, SessionCommand, SessionEvent, SessionHandle, Value};
use std::time::Duration;

fn wait_for<F>(handle: &SessionHandle, mut matches: F) -> SessionEvent
where
    F: FnMut(&SessionEvent) -> bool,
{
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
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

/// 在指定 namespace 上执行一条查询，返回第一行第一列的文本。
fn query_in(handle: &SessionHandle, sql: &str, namespace: Option<&str>) -> String {
    handle.send(SessionCommand::Query {
        statements: vec![sql.to_string()],
        max_rows: 10,
        namespace: namespace.map(str::to_string),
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

#[test]
fn two_windows_on_different_databases_do_not_cross_talk() {
    let Some(profile) = common::mysql(Some("shop")) else {
        return;
    };
    let Some(handle) = common::session(profile) else {
        return;
    };

    // 准备两个库各一张可识别的表（幂等）。
    for sql in [
        "CREATE DATABASE IF NOT EXISTS shop CHARACTER SET utf8mb4",
        "CREATE DATABASE IF NOT EXISTS crm CHARACTER SET utf8mb4",
        "CREATE TABLE IF NOT EXISTS shop.win_shop (v VARCHAR(32))",
        "CREATE TABLE IF NOT EXISTS crm.win_crm (v VARCHAR(32))",
        "DELETE FROM shop.win_shop",
        "DELETE FROM crm.win_crm",
        "INSERT INTO shop.win_shop VALUES ('from-shop')",
        "INSERT INTO crm.win_crm VALUES ('from-crm')",
    ] {
        // namespace 为 None：这些语句自带库前缀。
        handle.send(SessionCommand::Query {
            statements: vec![sql.to_string()],
            max_rows: 10,
            namespace: None,
            options: ExecOptions::default(),
        });
        wait_for(&handle, |e| {
            matches!(
                e,
                SessionEvent::Result { .. }
                    | SessionEvent::QueryFailed { .. }
                    | SessionEvent::QueryDone { .. }
            )
        });
        // 把同一条命令剩余的事件排空，避免影响下一次 wait_for。
        while let Some(event) = handle.recv_timeout(Duration::from_millis(30)) {
            if matches!(event, SessionEvent::QueryDone { .. }) {
                break;
            }
        }
    }

    // 交替执行：每次都只带自己的库，不依赖连接上的「当前库」。
    // 用不带库前缀的表名，这样只有 namespace 生效才能查对。
    for _ in 0..3 {
        let shop = query_in(&handle, "SELECT v FROM win_shop", Some("shop"));
        let crm = query_in(&handle, "SELECT v FROM win_crm", Some("crm"));
        assert_eq!(shop, "from-shop", "shop 窗口应当查的是 shop 库");
        assert_eq!(crm, "from-crm", "crm 窗口应当查的是 crm 库");
    }

    // 显式切到 crm 后，不带 namespace 的查询落在 crm —— 说明切库确实生效。
    let current = query_in(&handle, "SELECT DATABASE()", None);
    assert_eq!(current, "crm", "上一条带 namespace 的查询应把连接切到 crm");

    // 清理。
    for sql in ["DROP TABLE IF EXISTS shop.win_shop", "DROP TABLE IF EXISTS crm.win_crm"] {
        handle.send(SessionCommand::Query {
            statements: vec![sql.to_string()],
            max_rows: 10,
            namespace: None,
            options: ExecOptions::default(),
        });
        let _ = handle.recv_timeout(Duration::from_secs(2));
    }
}