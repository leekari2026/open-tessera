//! PostgreSQL 对象树：物化视图与序列要能被列出、取 DDL、按类型删除。

mod common;

use tessera_core::{Connection, DropTarget, QueryOptions, TableKind};

fn exec(conn: &mut Box<dyn Connection>, sql: &str) {
    conn.query_with(sql, QueryOptions { max_rows: 10 })
        .unwrap_or_else(|error| panic!("执行失败：{error}\n{sql}"));
}

#[test]
fn materialized_views_and_sequences_are_listed_and_dropped() {
    let Some(profile) = common::postgres(Some("shop")) else {
        return;
    };
    let Some(mut conn) = common::connect(&profile) else {
        return;
    };

    exec(&mut conn, "DROP MATERIALIZED VIEW IF EXISTS mv_probe");
    exec(&mut conn, "DROP SEQUENCE IF EXISTS seq_probe");
    exec(&mut conn, "DROP TABLE IF EXISTS obj_probe CASCADE");
    exec(
        &mut conn,
        "CREATE TABLE obj_probe (id integer PRIMARY KEY, name text)",
    );
    exec(&mut conn, "INSERT INTO obj_probe VALUES (1, 'a')");
    exec(
        &mut conn,
        "CREATE MATERIALIZED VIEW mv_probe AS SELECT * FROM obj_probe",
    );
    exec(
        &mut conn,
        "CREATE SEQUENCE seq_probe START WITH 5 INCREMENT BY 2",
    );

    let objects = conn.schema_in(Some("public")).expect("schema");
    let matview = objects
        .iter()
        .find(|object| object.name == "mv_probe")
        .expect("应列出物化视图");
    assert_eq!(matview.kind, TableKind::MaterializedView);
    let sequence = objects
        .iter()
        .find(|object| object.name == "seq_probe")
        .expect("应列出序列");
    assert_eq!(sequence.kind, TableKind::Sequence);

    let matview_ddl = conn
        .table_ddl(Some("public"), "mv_probe")
        .expect("物化视图 DDL");
    assert!(
        matview_ddl.starts_with("CREATE MATERIALIZED VIEW"),
        "{matview_ddl}"
    );
    let sequence_ddl = conn
        .table_ddl(Some("public"), "seq_probe")
        .expect("序列 DDL");
    assert!(sequence_ddl.starts_with("CREATE SEQUENCE"), "{sequence_ddl}");
    assert!(sequence_ddl.contains("START WITH 5"), "{sequence_ddl}");
    assert!(sequence_ddl.contains("INCREMENT BY 2"), "{sequence_ddl}");

    let outcome = conn.drop_objects(
        Some("public"),
        &[
            DropTarget {
                name: String::from("mv_probe"),
                kind: TableKind::MaterializedView,
            },
            DropTarget {
                name: String::from("seq_probe"),
                kind: TableKind::Sequence,
            },
        ],
    );
    assert!(outcome.failed.is_empty(), "{outcome:?}");
    assert_eq!(outcome.dropped.len(), 2, "{outcome:?}");
    let remaining = conn.schema_in(Some("public")).expect("schema");
    assert!(!remaining.iter().any(|object| object.name == "mv_probe"));
    assert!(!remaining.iter().any(|object| object.name == "seq_probe"));

    exec(&mut conn, "DROP TABLE obj_probe CASCADE");
    conn.close();
}
