//! SQLite / ClickHouse 的执行计划语句。
//!
//! SQLite 必须用 `EXPLAIN QUERY PLAN`（`EXPLAIN` 是字节码）；
//! ClickHouse 用 `EXPLAIN json=1` 得到可解析的 JSON 计划。

mod common;

use tessera_core::{Connection, ConnectionProfile, Driver, ExplainOptions, QueryOptions};
use tessera_drivers::{clickhouse::ClickHouseDriver, sqlite::SqliteDriver};

fn sqlite_connection() -> Box<dyn Connection> {
    let mut path = std::env::temp_dir();
    path.push(format!(
        "tessera_explain_{}_{}.db",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let mut profile = ConnectionProfile::new("sqlite", "explain-sqlite");
    profile.database = path.display().to_string();
    tessera_drivers::default_registry()
        .connect(&profile)
        .expect("connect sqlite")
}

#[test]
fn sqlite_explain_uses_query_plan() {
    let mut conn = sqlite_connection();
    conn.query_with(
        "CREATE TABLE t (id INTEGER PRIMARY KEY, email TEXT)",
        QueryOptions { max_rows: 0 },
    )
    .expect("建表应成功");

    let statements = SqliteDriver.explain_statements(
        "SELECT * FROM t WHERE email = 'x'",
        &ExplainOptions::default(),
        false,
    );
    assert_eq!(statements.len(), 1);
    assert!(statements[0].starts_with("EXPLAIN QUERY PLAN"));

    let result = conn
        .query_with(&statements[0], QueryOptions { max_rows: 100 })
        .expect("EXPLAIN QUERY PLAN 应成功");
    let columns: Vec<&str> = result
        .columns
        .iter()
        .map(|column| column.name.as_str())
        .collect();
    assert_eq!(columns, ["id", "parent", "notused", "detail"]);
    assert!(!result.rows.is_empty(), "应至少有一行计划");
    let detail = result.rows[0][3].display();
    assert!(detail.contains("SCAN"), "应是可读计划而不是字节码：{detail}");

    conn.close();
}

#[test]
fn clickhouse_explain_returns_json_plan() {
    let Some(profile) = common::clickhouse_main() else {
        return;
    };
    let Some(mut conn) = common::connect(&profile) else {
        return;
    };

    conn.query_with(
        "CREATE TABLE IF NOT EXISTS shop.explain_probe \
         (id UInt64, name String) ENGINE = MergeTree ORDER BY id",
        QueryOptions { max_rows: 0 },
    )
    .expect("建表应成功");
    // 空表会被优化成 NullSource，计划里就没有 ReadFromMergeTree；
    // 放一行数据让计划保持真实的读取节点。
    conn.query_with(
        "INSERT INTO shop.explain_probe VALUES (1, 'a')",
        QueryOptions { max_rows: 0 },
    )
    .expect("插入应成功");

    let statements = ClickHouseDriver.explain_statements(
        "SELECT name, count() FROM shop.explain_probe GROUP BY name",
        &ExplainOptions::default(),
        false,
    );
    assert_eq!(statements.len(), 1);
    assert!(statements[0].starts_with("EXPLAIN json=1"));

    let result = conn
        .query_with(&statements[0], QueryOptions { max_rows: 10 })
        .expect("EXPLAIN json=1 应成功");
    let text = result
        .rows
        .first()
        .and_then(|row| row.first())
        .map(|value| value.display())
        .unwrap_or_default();
    assert!(text.contains("\"Plan\""), "应返回 JSON 计划：{text}");
    assert!(
        text.contains("ReadFromMergeTree"),
        "应包含读取节点：{text}"
    );

    conn.query_with(
        "DROP TABLE IF EXISTS shop.explain_probe",
        QueryOptions { max_rows: 0 },
    )
    .expect("清理应成功");
    conn.close();
}
