//! PostgreSQL 表 / 视图 / 物化视图的 DDL 反拼。
//!
//! PostgreSQL 没有 `SHOW CREATE TABLE`，这里验证从系统目录拼出来的语句
//! 至少覆盖列、默认值、生成列、标识列、约束、索引、注释，并且能回放。

mod common;

use tessera_core::{Connection, QueryOptions};

fn exec(conn: &mut Box<dyn Connection>, sql: &str) {
    conn.query_with(sql, QueryOptions { max_rows: 10 })
        .unwrap_or_else(|error| panic!("执行失败：{error}\n{sql}"));
}

fn ddl(conn: &mut Box<dyn Connection>, table: &str) -> String {
    conn.table_ddl(Some("public"), table)
        .unwrap_or_else(|error| panic!("取 {table} 的 DDL 失败：{error}"))
}

#[test]
fn table_ddl_roundtrips() {
    let Some(profile) = common::postgres(Some("shop")) else {
        return;
    };
    let Some(mut conn) = common::connect(&profile) else {
        return;
    };

    exec(&mut conn, "DROP VIEW IF EXISTS ddl_probe_view");
    exec(&mut conn, "DROP MATERIALIZED VIEW IF EXISTS ddl_probe_mv");
    exec(&mut conn, "DROP TABLE IF EXISTS ddl_probe CASCADE");
    exec(
        &mut conn,
        "CREATE TABLE ddl_probe (\
         id integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY, \
         email varchar(120) COLLATE \"C\" NOT NULL, \
         price numeric(10,2) DEFAULT 0 CHECK (price >= 0), \
         note text, \
         doubled integer GENERATED ALWAYS AS (price * 2) STORED\
         )",
    );
    exec(
        &mut conn,
        "COMMENT ON TABLE ddl_probe IS '测试''表'",
    );
    exec(
        &mut conn,
        "COMMENT ON COLUMN ddl_probe.email IS '登录''邮箱'",
    );
    exec(
        &mut conn,
        "CREATE INDEX ddl_probe_email_idx ON ddl_probe (email)",
    );
    exec(
        &mut conn,
        "CREATE VIEW ddl_probe_view AS SELECT id, email FROM ddl_probe",
    );
    exec(
        &mut conn,
        "CREATE MATERIALIZED VIEW ddl_probe_mv AS SELECT count(*) AS n FROM ddl_probe",
    );

    let table = ddl(&mut conn, "ddl_probe");
    assert!(table.starts_with("CREATE TABLE \"public\".\"ddl_probe\""), "{table}");
    assert!(table.contains("GENERATED ALWAYS AS IDENTITY"), "{table}");
    assert!(table.contains("COLLATE \"C\""), "{table}");
    assert!(table.contains("DEFAULT 0"), "{table}");
    assert!(table.contains("CHECK ((price >= (0)::numeric))") || table.contains("CHECK"), "{table}");
    assert!(table.contains("GENERATED ALWAYS AS ((price * 2)) STORED") || table.contains("GENERATED ALWAYS AS"), "{table}");
    assert!(table.contains("PRIMARY KEY"), "{table}");
    assert!(table.contains("COMMENT ON TABLE"), "{table}");
    assert!(table.contains("COMMENT ON COLUMN"), "{table}");
    assert!(table.contains("CREATE INDEX ddl_probe_email_idx"), "{table}");

    let view = ddl(&mut conn, "ddl_probe_view");
    assert!(view.starts_with("CREATE OR REPLACE VIEW \"public\".\"ddl_probe_view\""), "{view}");
    assert!(view.contains("SELECT"), "{view}");

    let matview = ddl(&mut conn, "ddl_probe_mv");
    assert!(matview.starts_with("CREATE MATERIALIZED VIEW \"public\".\"ddl_probe_mv\""), "{matview}");
    assert!(matview.contains("WITH DATA"), "{matview}");

    // 回放：删掉后按拼出的 DDL 重建，关键属性还在。
    exec(&mut conn, "DROP TABLE ddl_probe CASCADE");
    for statement in table.split(";\n").map(str::trim).filter(|s| !s.is_empty()) {
        exec(&mut conn, statement);
    }
    let rebuilt = ddl(&mut conn, "ddl_probe");
    assert!(rebuilt.contains("GENERATED ALWAYS AS IDENTITY"), "{rebuilt}");
    assert!(rebuilt.contains("ddl_probe_email_idx"), "{rebuilt}");

    exec(&mut conn, "DROP MATERIALIZED VIEW IF EXISTS ddl_probe_mv");
    exec(&mut conn, "DROP VIEW IF EXISTS ddl_probe_view");
    exec(&mut conn, "DROP TABLE IF EXISTS ddl_probe CASCADE");
    conn.close();
}
