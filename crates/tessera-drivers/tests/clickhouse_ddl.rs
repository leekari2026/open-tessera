//! ClickHouse DDL 取法：优先 SHOW CREATE TABLE，失败回退 system.tables。
//!
//! 需要 ClickHouse 测试库（默认 `127.0.0.1:18125`，`TESSERA_TEST_CLICKHOUSE=0` 跳过）。

mod common;

use tessera_core::QueryOptions;

fn connect() -> Option<Box<dyn tessera_core::Connection>> {
    let profile = common::clickhouse_ddl()?;
    common::connect(&profile)
}

fn exec(conn: &mut Box<dyn tessera_core::Connection>, sql: &str) {
    let _ = conn.query_with(sql, QueryOptions { max_rows: 1 });
}

#[test]
fn table_ddl_is_multiline_and_unescaped() {
    let Some(mut conn) = connect() else {
        return;
    };

    exec(&mut conn, "CREATE DATABASE IF NOT EXISTS demo_db");
    exec(&mut conn, "DROP TABLE IF EXISTS demo_db.ddl_probe");
    exec(
        &mut conn,
        "CREATE TABLE demo_db.ddl_probe (\
         id String, note String DEFAULT 'x' COMMENT '备注', ts DateTime DEFAULT now()\
         ) ENGINE = MergeTree() ORDER BY id",
    );

    let ddl = conn
        .table_ddl(Some("demo_db"), "ddl_probe")
        .expect("应能取到 DDL");

    // 不能出现字面量转义（默认 TSV 的产物）。
    assert!(!ddl.contains("\\n"), "不应有字面量 \\n：\n{ddl}");
    assert!(!ddl.contains("\\t"), "不应有字面量 \\t：\n{ddl}");
    // 应保留完整引擎信息——这正是「按元数据反拼 DDL」会丢掉的部分。
    assert!(ddl.contains("ENGINE = MergeTree"), "缺少引擎：\n{ddl}");
    assert!(ddl.contains("ORDER BY"), "缺少排序键：\n{ddl}");
    assert!(ddl.lines().count() > 3, "应为多行：\n{ddl}");
}

#[test]
fn materialized_view_keeps_to_target_and_select_body() {
    let Some(mut conn) = connect() else {
        return;
    };

    exec(&mut conn, "CREATE DATABASE IF NOT EXISTS demo_db");
    exec(
        &mut conn,
        "CREATE TABLE IF NOT EXISTS demo_db.mv_src (id UInt64, ts DateTime) \
         ENGINE = MergeTree ORDER BY id",
    );
    exec(&mut conn, "DROP TABLE IF EXISTS demo_db.mv_probe");
    exec(
        &mut conn,
        "CREATE MATERIALIZED VIEW demo_db.mv_probe TO demo_db.mv_src \
         AS SELECT id, now() AS ts FROM demo_db.mv_src",
    );

    let ddl = conn
        .table_ddl(Some("demo_db"), "mv_probe")
        .expect("物化视图应能取到 DDL");

    // 这三样是反拼方案最容易丢的信息：TO 目标、AS SELECT 原文、MATERIALIZED 关键字。
    assert!(ddl.contains("MATERIALIZED VIEW"), "缺少物化视图类型：\n{ddl}");
    assert!(ddl.contains("TO demo_db.mv_src"), "缺少 TO 目标表：\n{ddl}");
    assert!(ddl.contains("AS SELECT"), "缺少 AS SELECT 定义：\n{ddl}");
    assert!(ddl.contains("now()"), "应保留原始表达式：\n{ddl}");
}

#[test]
fn missing_object_reports_a_clear_error() {
    let Some(mut conn) = connect() else {
        return;
    };

    // 表不存在时不能返回空串，也不能把内部错误原样抛给用户。
    let result = conn.table_ddl(Some("demo_db"), "definitely_not_exists_xyz");
    assert!(result.is_err(), "不存在的对象应报错而不是返回空 DDL");
}
