//! 空闲保活与断线重连：真连 MySQL，杀掉服务端会话后验证自动恢复。
//!
//! 需要 MySQL 测试库（默认 `127.0.0.1:13306`，`TESSERA_TEST_MYSQL=0` 跳过）。

mod common;

use tessera_core::{
    ExecOptions, RetryPolicy, SessionCommand, SessionEvent, SessionHandle, Value,
};
use std::time::Duration;

fn wait_for<F>(handle: &SessionHandle, mut matches: F, timeout: Duration) -> SessionEvent
where
    F: FnMut(&SessionEvent) -> bool,
{
    let deadline = std::time::Instant::now() + timeout;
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

const KEEPALIVE_DB: &str = "shop";

/// 执行一条查询并取第一行第一列。
fn query_scalar(handle: &SessionHandle, sql: &str, namespace: Option<&str>) -> Value {
    handle.send(SessionCommand::Query {
        statements: vec![sql.to_string()],
        max_rows: 10,
        namespace: namespace.map(str::to_string),
        options: ExecOptions::default(),
    });
    let result = match wait_for(
        handle,
        |e| matches!(e, SessionEvent::Result { .. }),
        Duration::from_secs(20),
    ) {
        SessionEvent::Result { result, .. } => result,
        _ => unreachable!(),
    };
    wait_for(
        handle,
        |e| matches!(e, SessionEvent::QueryDone { .. }),
        Duration::from_secs(20),
    );
    result.rows[0][0].clone()
}

fn server_connection_id(handle: &SessionHandle) -> i64 {
    match query_scalar(handle, "SELECT CONNECTION_ID()", None) {
        Value::Integer(id) => id,
        other => panic!("CONNECTION_ID() 应返回整数，实际 {other:?}"),
    }
}

#[test]
fn keepalive_reconnects_after_the_server_drops_the_connection() {
    let Some(profile) = common::mysql(Some(KEEPALIVE_DB)) else {
        return;
    };
    let Some(mut probe) = common::connect(&profile) else {
        return;
    };
    probe.close();

    // 把探活周期压到 1 秒，测试不必真等一分钟。
    let handle = SessionHandle::spawn_with(
        profile,
        tessera_drivers::default_registry,
        Duration::from_secs(1),
        RetryPolicy {
            interval: Duration::from_millis(200),
            max_attempts: 10,
        },
    );
    wait_for(
        &handle,
        |e| matches!(e, SessionEvent::Connected),
        Duration::from_secs(20),
    );

    // 先切到一个非默认库，验证重连后上下文被补回去。
    handle.send(SessionCommand::UseDatabase {
        database: String::from(KEEPALIVE_DB),
    });
    wait_for(
        &handle,
        |e| matches!(e, SessionEvent::DatabaseChanged { .. }),
        Duration::from_secs(20),
    );

    let before = server_connection_id(&handle);

    // 从另一条连接把这条会话杀掉，模拟服务端回收 / 网络中断。
    // 用 KILL 而不是停容器，能精确断掉当前会话，其余服务照常。
    let Some(killer) = common::mysql(Some(KEEPALIVE_DB)) else {
        return;
    };
    let Some(mut killer_conn) = common::connect(&killer) else {
        return;
    };
    killer_conn
        .query_with(
            &format!("KILL {}", before),
            tessera_core::QueryOptions { max_rows: 1 },
        )
        .expect("KILL 应执行成功");
    killer_conn.close();

    // 会话线程此刻空闲；下一次探活会发现 ping 失败并自动重连。
    wait_for(
        &handle,
        |e| matches!(e, SessionEvent::Reconnected { .. }),
        Duration::from_secs(30),
    );

    // 重连拿到的是新的服务端会话，但查询仍然可用。
    let after = server_connection_id(&handle);
    assert_ne!(before, after, "重连后应换了一条新的服务端连接");

    // 断线前停在非默认库，重连后必须还在同一个库上，
    // 否则用户的查询会悄悄落到默认库。
    let database = match query_scalar(&handle, "SELECT DATABASE()", None) {
        Value::Text(name) => name,
        other => panic!("DATABASE() 应返回库名，实际 {other:?}"),
    };
    assert_eq!(database, KEEPALIVE_DB, "重连后应恢复断线前的库");

    handle.close();
}

/// 服务端空闲超时远短于探活周期时，连接靠探活一直活着。
///
/// 这条测试要求测试库把 `wait_timeout` 设成很小的值（例如 4 秒）；
/// 没设时跳过——它验证的是「探活真的在续命」，不是重连。
#[test]
fn keepalive_keeps_the_session_alive_past_the_server_idle_timeout() {
    let Some(profile) = common::mysql(Some(KEEPALIVE_DB)) else {
        return;
    };
    let Some(mut probe) = common::connect(&profile) else {
        return;
    };
    let wait_timeout = probe
        .query_with("SELECT @@wait_timeout", tessera_core::QueryOptions { max_rows: 1 })
        .ok()
        .and_then(|result| result.rows.first().and_then(|row| row.first().cloned()));
    probe.close();
    let Some(Value::Integer(wait_timeout)) = wait_timeout else {
        eprintln!("读不到 wait_timeout，跳过");
        return;
    };
    if wait_timeout > 10 {
        eprintln!(
            "wait_timeout={wait_timeout} 太长，这条测试要在短超时的库上跑，跳过"
        );
        return;
    }

    // 探活周期取服务端空闲超时的 1/3，确保远早于被回收。
    let keepalive = Duration::from_secs((wait_timeout as u64 / 3).max(1));
    let handle = SessionHandle::spawn_with(
        profile,
        tessera_drivers::default_registry,
        keepalive,
        RetryPolicy {
            interval: Duration::from_millis(200),
            max_attempts: 10,
        },
    );
    wait_for(
        &handle,
        |e| matches!(e, SessionEvent::Connected),
        Duration::from_secs(20),
    );

    let before = server_connection_id(&handle);

    // 静默超过服务端空闲超时的时间：没有探活的话这里必然被服务端断掉。
    std::thread::sleep(Duration::from_secs(wait_timeout as u64 * 2));

    // 连接还活着：同一个服务端会话、查询照常返回。
    let after = server_connection_id(&handle);
    assert_eq!(
        before, after,
        "探活应让同一个服务端会话存活，而不是被迫重连"
    );

    handle.close();
}
