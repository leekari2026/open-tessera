//! ClickHouse 查询取消与运行中查询面板。
//!
//! 取消靠 `query_id` + `KILL QUERY`；会话面板读 `system.processes`。
//! 用 `SELECT sleep(N)` 造一条真实的长时间查询。

mod common;

use std::time::{Duration, Instant};

use tessera_core::QueryOptions;

#[test]
fn cancel_stops_a_running_query() {
    let Some(profile) = common::clickhouse_main() else {
        return;
    };
    let Some(mut conn) = common::connect(&profile) else {
        return;
    };

    let handle = conn.cancel_handle().expect("ClickHouse 应提供取消句柄");
    let started = Instant::now();
    let worker = std::thread::spawn(move || {
        let _ = conn.query_with("SELECT sleepEachRow(0.2) FROM numbers(100)", QueryOptions { max_rows: 10 });
    });

    std::thread::sleep(Duration::from_secs(1));
    let cancelled = handle.cancel().expect("发送取消请求应成功");
    assert!(cancelled, "应有正在执行的查询可取消");

    worker.join().expect("查询线程应结束");
    assert!(
        started.elapsed() < Duration::from_secs(6),
        "取消后查询应尽快返回，实际 {:?}",
        started.elapsed()
    );
}

#[test]
fn sessions_lists_running_queries_and_can_kill_them() {
    let Some(profile) = common::clickhouse_main() else {
        return;
    };
    let Some(mut observer) = common::connect(&profile) else {
        return;
    };
    let Some(mut victim) = common::connect(&profile) else {
        return;
    };

    let worker = std::thread::spawn(move || {
        let _ = victim.query_with("SELECT sleepEachRow(0.2) FROM numbers(100)", QueryOptions { max_rows: 10 });
    });
    std::thread::sleep(Duration::from_secs(1));

    let sessions = observer.sessions().expect("读取运行中查询");
    let target = sessions
        .iter()
        .find(|session| session.query.contains("sleepEachRow(0.2)"))
        .unwrap_or_else(|| panic!("应看到 sleepEachRow 查询，实际 {sessions:?}"))
        .clone();

    observer
        .kill_session(&target.id)
        .expect("KILL QUERY 应成功");

    worker.join().expect("被终止的查询应很快结束");
}
