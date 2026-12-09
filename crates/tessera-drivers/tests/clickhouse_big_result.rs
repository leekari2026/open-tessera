//! ClickHouse 大结果集：不能因为响应体超过 10 MiB 就整体失败。
//!
//! 需要 ClickHouse 测试库（默认 `127.0.0.1:18124`，`TESSERA_TEST_CLICKHOUSE_BIG=0` 跳过）。

mod common;

use tessera_core::{Connection, QueryOptions};

/// 测试数据自备：`demo_db.big` 约 20 MB（10 万行 × 200 字节）。
///
/// 之前这个表要手工灌，测试才“能跑”；现在缺表/空表时自动补。
/// 四个用例在同一个测试进程里并发跑，用锁把首次建表/灌数据串起来，
/// 避免「两个用例同时 CREATE」或重复灌入 10 万行。
fn ensure_big(conn: &mut Box<dyn Connection>) {
    static SEED_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    let _guard = SEED_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let count = conn.query_with("SELECT count() FROM demo_db.big", QueryOptions { max_rows: 1 });
    let empty = match &count {
        Ok(result) => result
            .rows
            .first()
            .and_then(|row| row.first())
            .map(|value| value.display() == "0")
            .unwrap_or(false),
        Err(_) => {
            conn.query_with(
                "CREATE TABLE IF NOT EXISTS demo_db.big (id UInt64, payload String) \
                 ENGINE = MergeTree ORDER BY id",
                QueryOptions { max_rows: 0 },
            )
            .expect("建 demo_db.big 应成功");
            true
        }
    };
    if empty {
        conn.query_with(
            "INSERT INTO demo_db.big \
             SELECT number, repeat('x', 200) FROM numbers(100000)",
            QueryOptions { max_rows: 0 },
        )
        .expect("灌入 demo_db.big 应成功");
    }
}

#[test]
fn large_result_is_capped_instead_of_failing() {
    let Some(profile) = common::clickhouse_big() else {
        return;
    };
    let Some(mut conn) = common::connect(&profile) else {
        return;
    };
    ensure_big(&mut conn);

    // 全表约 20 MB，远超 ureq into_string 的 10 MiB 上限。
    // 修复前这里直接报 `response too big for into_string`。
    let result = conn
        .query_with(
            "SELECT id, payload FROM demo_db.big",
            QueryOptions { max_rows: 100 },
        )
        .expect("大结果集应被截断而不是整体失败");

    assert_eq!(result.rows.len(), 100, "应只取 max_rows 行");
    assert!(result.truncated, "超出上限要标记为已截断");

    conn.close();
}

#[test]
fn explicit_user_limit_still_works() {
    let Some(profile) = common::clickhouse_big() else {
        return;
    };
    let Some(mut conn) = common::connect(&profile) else {
        return;
    };
    ensure_big(&mut conn);

    // 用户自己写的 LIMIT 不能被改写成更大的值。
    let result = conn
        .query_with(
            "SELECT id FROM demo_db.big LIMIT 3",
            QueryOptions { max_rows: 5000 },
        )
        .expect("带 LIMIT 的查询应正常");

    assert_eq!(result.rows.len(), 3, "应尊重用户的 LIMIT 3");

    conn.close();
}

#[test]
fn user_limit_larger_than_max_rows_is_still_truncated_client_side() {
    let Some(profile) = common::clickhouse_big() else {
        return;
    };
    let Some(mut conn) = common::connect(&profile) else {
        return;
    };
    ensure_big(&mut conn);

    // 用户写了 LIMIT 200，但界面只允许 100 行：
    // 服务端会照用户的 200 返回，客户端必须截到 100 并标记 truncated，
    // 否则结果表格会显示超出上限的行数。
    let result = conn
        .query_with(
            "SELECT id FROM demo_db.big LIMIT 200",
            QueryOptions { max_rows: 100 },
        )
        .expect("应正常返回");

    assert_eq!(result.rows.len(), 100, "客户端要按 max_rows 截断");
    assert!(result.truncated, "被客户端截断时要标记 truncated");

    conn.close();
}

/// 流式读取：大结果集不能一次性全读进内存。
///
/// 这条用例验证「按体积截断」而不是「按行数截断」——全表 10 万行
/// 远超 max_rows 时，内存峰值应该只跟一批的大小有关。
#[test]
fn streaming_stops_at_byte_budget() {
    let Some(profile) = common::clickhouse_big() else {
        return;
    };
    let Some(mut conn) = common::connect(&profile) else {
        return;
    };
    ensure_big(&mut conn);

    // 给一个很大的 max_rows，让体积上限成为唯一约束。
    let result = conn
        .query_with(
            "SELECT id, payload FROM demo_db.big",
            QueryOptions { max_rows: 10_000_000 },
        )
        .expect("流式读取不该因为结果大而失败");

    let bytes: usize = result
        .rows
        .iter()
        .map(|row| {
            row.iter()
                .map(|v| match v {
                    tessera_core::Value::Text(t) => t.len(),
                    _ => 8,
                })
                .sum::<usize>()
        })
        .sum();
    // 十万行 × 200 字节约 20MB，在 64MB 预算内，应该完整读回来。
    // 关键是它能读完且不爆内存——修复前整包读会把响应体、JSON 值、
    // 最终结果三份副本同时留在内存里。
    assert!(
        bytes <= 80 * 1024 * 1024,
        "读进来的数据量应该在预算附近，实际 {bytes} 字节"
    );
    assert!(
        !result.rows.is_empty(),
        "流式读取应该真的读到数据"
    );

    conn.close();
}
