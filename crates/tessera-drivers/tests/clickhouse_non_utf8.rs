//! ClickHouse 非 UTF-8 数据：不能因为一个坏字节就让整条查询失败。
//!
//! ClickHouse 的 `String` 是任意字节序列，服务端不校验编码。库里存了 GBK
//! 文本或二进制时，严格按 UTF-8 解码整行会报
//! `stream did not contain valid UTF-8`，用户看到「操作失败」，
//! 而实际上其他行都是好的。
//!
//! 需要 ClickHouse 测试库（默认 `127.0.0.1:18123`）。

mod common;

use tessera_core::{QueryOptions, Value};

#[test]
fn non_utf8_string_column_does_not_fail_the_query() {
    let Some(profile) = common::clickhouse_main() else {
        return;
    };
    let Some(mut conn) = common::connect(&profile) else {
        return;
    };

    // 用 unhex 直接写入非法 UTF-8 字节：D6D0CEC4 是 GBK 的「中文」。
    conn.query_with(
        "DROP TABLE IF EXISTS shop.non_utf8",
        QueryOptions { max_rows: 0 },
    )
    .expect("建表前的清理应成功");
    conn.query_with(
        "CREATE TABLE shop.non_utf8 (id UInt32, name String) ENGINE = MergeTree ORDER BY id",
        QueryOptions { max_rows: 0 },
    )
    .expect("建表应成功");
    conn.query_with(
        "INSERT INTO shop.non_utf8 VALUES (1, 'ok'), (2, unhex('D6D0CEC4')), (3, 'tail')",
        QueryOptions { max_rows: 0 },
    )
    .expect("插入应成功");

    let result = conn
        .query_with(
            "SELECT id, name FROM shop.non_utf8 ORDER BY id",
            QueryOptions { max_rows: 100 },
        )
        .expect("非 UTF-8 数据不该让整条查询失败");

    assert_eq!(result.rows.len(), 3, "三行都要读出来");
    // 坏字节变成替换字符，但行本身还在。
    assert!(
        matches!(&result.rows[1][1], Value::Text(text) if text.contains('\u{FFFD}')),
        "坏字节应显示为替换字符，实际 {:?}",
        result.rows[1][1]
    );
    // 前后两行完全正常。
    assert!(matches!(&result.rows[0][1], Value::Text(text) if text == "ok"));
    assert!(matches!(&result.rows[2][1], Value::Text(text) if text == "tail"));

    conn.query_with(
        "DROP TABLE IF EXISTS shop.non_utf8",
        QueryOptions { max_rows: 0 },
    )
    .expect("清理应成功");
    conn.close();
}