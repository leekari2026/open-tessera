//! PostgreSQL 执行计划：选项拼接与 `ANALYZE` 的数据安全。
//!
//! `EXPLAIN ANALYZE` 会真的执行语句，所以驱动返回的是
//! `BEGIN` / `EXPLAIN …` / `ROLLBACK` 三条；连接本来就在事务里时改用
//! `SAVEPOINT`。这里用真实 PG 验证「计划拿到了，数据没被改」。

mod common;

use tessera_core::{Connection, Driver, ExplainOptions, QueryOptions};
use tessera_drivers::postgres::PostgresDriver;

fn exec(conn: &mut Box<dyn Connection>, sql: &str) -> tessera_core::QueryResult {
    conn.query_with(sql, QueryOptions { max_rows: 10 })
        .unwrap_or_else(|error| panic!("执行失败：{error}\n{sql}"))
}

fn scalar(conn: &mut Box<dyn Connection>, sql: &str) -> String {
    let result = exec(conn, sql);
    result
        .rows
        .first()
        .and_then(|row| row.first())
        .map(|value| value.display())
        .unwrap_or_default()
}

#[test]
fn explain_analyze_runs_inside_a_rolled_back_transaction() {
    let Some(profile) = common::postgres(Some("shop")) else {
        return;
    };
    let Some(mut conn) = common::connect(&profile) else {
        return;
    };

    exec(&mut conn, "DROP TABLE IF EXISTS explain_probe");
    exec(
        &mut conn,
        "CREATE TABLE explain_probe (id integer PRIMARY KEY, n integer NOT NULL)",
    );
    exec(&mut conn, "INSERT INTO explain_probe VALUES (1, 1)");

    let options = ExplainOptions {
        analyze: true,
        ..ExplainOptions::default()
    };
    let statements = PostgresDriver.explain_statements(
        "UPDATE explain_probe SET n = n + 1",
        &options,
        false,
    );
    assert_eq!(statements.first().map(String::as_str), Some("BEGIN"));
    assert_eq!(statements.last().map(String::as_str), Some("ROLLBACK"));

    // 先开事务，再取 EXPLAIN 的结果，最后回滚。
    exec(&mut conn, &statements[0]);
    let plan = exec(&mut conn, &statements[1]);
    let text = plan
        .rows
        .first()
        .and_then(|row| row.first())
        .map(|value| value.display())
        .unwrap_or_default();
    assert!(
        text.contains("ModifyTable") && text.contains("explain_probe"),
        "应返回 UPDATE 的计划：{text}"
    );
    exec(&mut conn, &statements[2]);

    // 关键断言：UPDATE 实际执行过，但事务回滚后数据没变。
    assert_eq!(scalar(&mut conn, "SELECT n FROM explain_probe WHERE id = 1"), "1");

    exec(&mut conn, "DROP TABLE explain_probe");
    conn.close();
}

#[test]
fn explain_without_analyze_is_a_single_statement() {
    let Some(profile) = common::postgres(Some("shop")) else {
        return;
    };
    let Some(mut conn) = common::connect(&profile) else {
        return;
    };

    let statements = PostgresDriver.explain_statements(
        "SELECT 1",
        &ExplainOptions::default(),
        false,
    );
    assert_eq!(
        statements,
        vec![String::from("EXPLAIN (FORMAT JSON) SELECT 1")]
    );
    let result = exec(&mut conn, &statements[0]);
    let text = result
        .rows
        .first()
        .and_then(|row| row.first())
        .map(|value| value.display())
        .unwrap_or_default();
    assert!(text.contains("Plan"), "应返回 JSON 计划：{text}");

    conn.close();
}
