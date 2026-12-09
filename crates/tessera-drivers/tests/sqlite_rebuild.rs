//! SQLite 重建表：改列类型 / 加外键时走「临时表 → 搬数据 → 重命名」，
//! 数据、索引、触发器与 AUTOINCREMENT 都要保留。

use tessera_core::schema::{
    CheckConstraint, ColumnChanges, ColumnModification, ColumnsDiff, ForeignKey, ListDiff,
    ReferentialAction, TableDiff,
};
use tessera_core::{Connection, ConnectionProfile, QueryOptions};

fn connection() -> Box<dyn Connection> {
    let mut path = std::env::temp_dir();
    path.push(format!(
        "tessera_sqlite_rebuild_{}_{}.db",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let mut profile = ConnectionProfile::new("sqlite", "sqlite-rebuild");
    profile.database = path.display().to_string();
    tessera_drivers::default_registry()
        .connect(&profile)
        .expect("connect sqlite")
}

fn exec(conn: &mut Box<dyn Connection>, sql: &str) {
    conn.query_with(sql, QueryOptions { max_rows: 10 })
        .unwrap_or_else(|error| panic!("执行失败：{error}\n{sql}"));
}

fn scalar(conn: &mut Box<dyn Connection>, sql: &str) -> String {
    let result = conn
        .query_with(sql, QueryOptions { max_rows: 1 })
        .expect("query");
    result
        .rows
        .first()
        .and_then(|row| row.first())
        .map(|value| value.display())
        .unwrap_or_default()
}

#[test]
fn rebuild_preserves_data_indexes_triggers_and_autoincrement() {
    let mut conn = connection();
    exec(
        &mut conn,
        "CREATE TABLE t (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL)",
    );
    exec(&mut conn, "CREATE TABLE log (id INTEGER PRIMARY KEY, t_id INTEGER)");
    exec(&mut conn, "CREATE INDEX t_name_idx ON t (name)");
    exec(
        &mut conn,
        "CREATE TRIGGER t_log AFTER INSERT ON t BEGIN \
         INSERT INTO log (t_id) VALUES (NEW.id); END",
    );
    exec(&mut conn, "INSERT INTO t (name) VALUES ('a'), ('b')");

    let diff = TableDiff {
        columns: ColumnsDiff {
            modified: vec![ColumnModification {
                name: String::from("name"),
                changes: ColumnChanges {
                    type_name: Some(String::from("VARCHAR(120)")),
                    ..ColumnChanges::default()
                },
            }],
            ..ColumnsDiff::default()
        },
        checks: ListDiff {
            added: vec![CheckConstraint {
                name: Some(String::from("t_name_check")),
                expression: String::from("length(name) > 0"),
                enforced: true,
            }],
            ..ListDiff::default()
        },
        ..TableDiff::default()
    };

    let preview = conn
        .preview_diff(Some("main"), "t", &diff)
        .expect("preview")
        .expect("SQLite 应返回自建的重建语句");
    assert_eq!(preview.first().map(|s| s.sql.as_str()), Some("BEGIN"));
    assert_eq!(preview.last().map(|s| s.sql.as_str()), Some("COMMIT"));

    let executed = conn
        .apply_diff(Some("main"), "t", &diff)
        .expect("rebuild should succeed");
    assert!(
        executed.iter().any(|sql| sql.contains("ALTER TABLE")),
        "{executed:?}"
    );

    // 数据还在，类型已改，AUTOINCREMENT 与索引/触发器/检查约束都还在。
    assert_eq!(scalar(&mut conn, "SELECT count(*) FROM t"), "2");
    assert_eq!(scalar(&mut conn, "SELECT name FROM t WHERE id = 1"), "a");
    assert_eq!(
        scalar(
            &mut conn,
            "SELECT type FROM pragma_table_info('t') WHERE name = 'name'",
        ),
        "VARCHAR(120)"
    );
    assert_eq!(
        scalar(
            &mut conn,
            "SELECT count(*) FROM sqlite_master WHERE name = 't_name_idx'",
        ),
        "1"
    );
    assert_eq!(
        scalar(
            &mut conn,
            "SELECT count(*) FROM sqlite_master WHERE name = 't_log'",
        ),
        "1"
    );
    let create_sql = scalar(
        &mut conn,
        "SELECT sql FROM sqlite_master WHERE name = 't'",
    );
    assert!(create_sql.contains("AUTOINCREMENT"), "{create_sql}");
    assert!(create_sql.contains("t_name_check"), "{create_sql}");

    // 自增仍然可用。
    exec(&mut conn, "INSERT INTO t (name) VALUES ('c')");
    assert_eq!(scalar(&mut conn, "SELECT max(id) FROM t"), "3");

    conn.close();
}

#[test]
fn rebuild_can_add_a_foreign_key() {
    let mut conn = connection();
    exec(
        &mut conn,
        "CREATE TABLE parent (id INTEGER PRIMARY KEY, name TEXT)",
    );
    exec(
        &mut conn,
        "CREATE TABLE child (id INTEGER PRIMARY KEY, parent_id INTEGER)",
    );
    exec(&mut conn, "INSERT INTO parent VALUES (1, 'p')");
    exec(&mut conn, "INSERT INTO child VALUES (10, 1)");

    let diff = TableDiff {
        foreign_keys: ListDiff {
            added: vec![ForeignKey {
                name: Some(String::from("child_parent_fk")),
                columns: vec![String::from("parent_id")],
                ref_table: String::from("parent"),
                ref_namespace: None,
                ref_columns: vec![String::from("id")],
                on_delete: ReferentialAction::Cascade,
                on_update: ReferentialAction::NoAction,
                deferrable: false,
            }],
            ..ListDiff::default()
        },
        ..TableDiff::default()
    };
    conn.apply_diff(Some("main"), "child", &diff)
        .expect("add fk via rebuild");

    let create_sql = scalar(
        &mut conn,
        "SELECT sql FROM sqlite_master WHERE name = 'child'",
    );
    assert!(create_sql.contains("FOREIGN KEY"), "{create_sql}");
    assert!(create_sql.contains("ON DELETE CASCADE"), "{create_sql}");
    assert_eq!(scalar(&mut conn, "SELECT count(*) FROM child"), "1");

    conn.close();
}
