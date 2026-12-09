//! SQLite 表结构细节：STRICT / WITHOUT ROWID / rowid 可用性 / 错误提示。


use tessera_core::{Connection, ConnectionProfile, Driver, QueryOptions, TableQuery, Value};
use tessera_drivers::sqlite::SqliteDriver;

fn connection() -> Box<dyn Connection> {
    let mut path = std::env::temp_dir();
    path.push(format!(
        "tessera_sqlite_features_{}_{}.db",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let mut profile = ConnectionProfile::new("sqlite", "sqlite-features");
    profile.database = path.display().to_string();
    tessera_drivers::default_registry()
        .connect(&profile)
        .expect("connect sqlite")
}

fn exec(conn: &mut Box<dyn Connection>, sql: &str) {
    conn.query_with(sql, QueryOptions { max_rows: 10 })
        .unwrap_or_else(|error| panic!("执行失败：{error}\n{sql}"));
}

fn marker(conn: &mut Box<dyn Connection>, table: &str, key: &str) -> Option<String> {
    let model = conn.table_model(None, table).expect("table model");
    model
        .options
        .extra
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value.clone())
}

#[test]
fn strict_and_without_rowid_are_reported() {
    let mut conn = connection();
    exec(&mut conn, "CREATE TABLE s (id INTEGER PRIMARY KEY, v TEXT) STRICT");
    exec(
        &mut conn,
        "CREATE TABLE w (id INTEGER PRIMARY KEY, v TEXT) WITHOUT ROWID",
    );
    exec(&mut conn, "CREATE TABLE k (id INTEGER, v TEXT)");

    assert_eq!(marker(&mut conn, "s", "STRICT").as_deref(), Some("true"));
    assert_eq!(
        marker(&mut conn, "w", "WITHOUT ROWID").as_deref(),
        Some("true")
    );
    assert_eq!(marker(&mut conn, "w", "ROWID"), None, "WITHOUT ROWID 不提供 rowid");
    assert_eq!(marker(&mut conn, "k", "ROWID").as_deref(), Some("可用"));
    assert_eq!(marker(&mut conn, "s", "ROWID"), None, "有主键时不标 rowid");

    conn.close();
}

#[test]
fn constraint_errors_are_translated() {
    let mut conn = connection();
    exec(
        &mut conn,
        "CREATE TABLE u (email TEXT UNIQUE NOT NULL)",
    );
    exec(&mut conn, "INSERT INTO u VALUES ('a@example.com')");
    let error = conn
        .query_with(
            "INSERT INTO u VALUES ('a@example.com')",
            QueryOptions { max_rows: 0 },
        )
        .expect_err("重复值应失败");
    let message = error.to_string();
    assert!(
        message.contains("约束冲突"),
        "错误应翻译成约束冲突：{message}"
    );

    conn.close();
}

#[test]
fn non_finite_numbers_are_written_as_quoted_text() {
    assert_eq!(SqliteDriver.literal(&Value::Real(f64::INFINITY)), "'inf'");
    assert_eq!(SqliteDriver.literal(&Value::Real(1.5)), "1.5");
}

#[test]
fn keyless_tables_get_rowid_for_single_row_edits() {
    let mut conn = connection();
    exec(&mut conn, "CREATE TABLE k (v TEXT)");
    exec(&mut conn, "INSERT INTO k VALUES ('same'), ('same')");
    exec(
        &mut conn,
        "CREATE TABLE w (id INTEGER PRIMARY KEY, v TEXT) WITHOUT ROWID",
    );

    let page = TableQuery::new(None, String::from("k"), 10, 0);
    let sql = conn.table_page_sql(&SqliteDriver, &page);
    assert!(sql.contains("rowid AS \"__rowid\""), "{sql}");

    let result = conn
        .query_with(&sql, QueryOptions { max_rows: 10 })
        .expect("page query");
    assert_eq!(result.columns[0].name, "__rowid");
    assert_eq!(result.rows.len(), 2);
    let first = result.rows[0][0].display();
    let second = result.rows[1][0].display();
    assert_ne!(first, second, "两行内容相同，但 rowid 必须不同");

    // 按 rowid 更新只影响一行。
    exec(
        &mut conn,
        &format!("UPDATE k SET v = 'changed' WHERE rowid = {first}"),
    );
    let changed = conn
        .query_with(
            "SELECT count(*) FROM k WHERE v = 'changed'",
            QueryOptions { max_rows: 1 },
        )
        .expect("count");
    assert_eq!(changed.rows[0][0].display(), "1");

    let without = TableQuery::new(None, String::from("w"), 10, 0);
    let sql = conn.table_page_sql(&SqliteDriver, &without);
    assert!(!sql.contains("__rowid"), "WITHOUT ROWID 不应加 rowid：{sql}");

    conn.close();
}
