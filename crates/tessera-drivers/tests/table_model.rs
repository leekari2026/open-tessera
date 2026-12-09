//! 表结构模型的端到端验证：设计器的索引/外键页依赖它。
//!
//! 这条用例是回归防线：`table_model` 的默认实现只返回列，
//! 曾经因为三个 SQL 驱动都没覆盖它，设计器的索引页永远空白。

use tessera_core::{ConnectionProfile, DriverRegistry};
use tessera_drivers::default_registry;

fn temp_path(tag: &str) -> std::path::PathBuf {
    let mut path = std::env::temp_dir();
    path.push(format!(
        "tessera_model_{tag}_{}_{}.db",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    path
}

fn connect(registry: &DriverRegistry, path: &std::path::Path) -> Box<dyn tessera_core::Connection> {
    let mut profile = ConnectionProfile::new("sqlite", "model-test");
    profile.database = path.display().to_string();
    registry.connect(&profile).expect("connect sqlite")
}

#[test]
fn sqlite_table_model_includes_indexes_and_primary_key() {
    let path = temp_path("indexes");
    let registry = default_registry();
    let mut conn = connect(&registry, &path);

    conn.query("CREATE TABLE t (id INTEGER PRIMARY KEY, name TEXT, age INT)")
        .expect("create table");
    conn.query("CREATE INDEX idx_name ON t (name)")
        .expect("create index");
    conn.query("CREATE UNIQUE INDEX idx_age ON t (age)")
        .expect("create unique index");

    let model = conn.table_model(None, "t").expect("table model");

    let pk = model.primary_key.expect("应该有主键");
    assert_eq!(pk.columns, vec![String::from("id")]);

    let names: Vec<&str> = model.indexes.iter().map(|i| i.name.as_str()).collect();
    assert!(names.contains(&"idx_name"), "缺少 idx_name: {names:?}");
    assert!(names.contains(&"idx_age"), "缺少 idx_age: {names:?}");

    let unique = model
        .indexes
        .iter()
        .find(|i| i.name == "idx_age")
        .expect("idx_age");
    assert!(unique.unique, "idx_age 应该是唯一索引");
    assert_eq!(unique.columns[0].name, "age");

    // 主键索引不该重复出现在索引列表里。
    assert!(
        !names.iter().any(|n| n.starts_with("sqlite_autoindex")),
        "主键索引不该进列表: {names:?}"
    );

    let _ = std::fs::remove_file(&path);
}

#[test]
fn sqlite_table_model_includes_foreign_keys() {
    let path = temp_path("fkeys");
    let registry = default_registry();
    let mut conn = connect(&registry, &path);

    conn.query("CREATE TABLE parent (id INTEGER PRIMARY KEY)")
        .expect("create parent");
    conn.query(
        "CREATE TABLE child (id INTEGER PRIMARY KEY, parent_id INTEGER \
         REFERENCES parent(id) ON DELETE CASCADE)",
    )
    .expect("create child");

    let model = conn.table_model(None, "child").expect("table model");
    assert_eq!(model.foreign_keys.len(), 1, "{:?}", model.foreign_keys);
    let fk = &model.foreign_keys[0];
    assert_eq!(fk.ref_table, "parent");
    assert_eq!(fk.columns, vec![String::from("parent_id")]);
    assert_eq!(fk.ref_columns, vec![String::from("id")]);

    let _ = std::fs::remove_file(&path);
}

#[test]
fn sqlite_table_model_columns_carry_types_and_nullability() {
    let path = temp_path("columns");
    let registry = default_registry();
    let mut conn = connect(&registry, &path);

    conn.query("CREATE TABLE t (id INTEGER PRIMARY KEY, name TEXT NOT NULL)")
        .expect("create table");

    let model = conn.table_model(None, "t").expect("table model");
    let name = model
        .columns
        .iter()
        .find(|c| c.name == "name")
        .expect("name 列");
    assert!(name.not_null, "name 应该是 NOT NULL");
    assert!(name.type_name.to_ascii_uppercase().contains("TEXT"));

    let _ = std::fs::remove_file(&path);
}

/// 端到端：读结构模型 → 加索引 → 执行 diff → 再读，索引必须真的存在。
///
/// 这条用例覆盖设计器的完整链路：`table_model` 读到的索引列表，
/// 加上新索引后生成 ALTER，执行后再读回来应该多一条。
#[test]
fn adding_an_index_through_diff_lands_in_the_database() {
    use tessera_core::AlterApplier;

    let path = temp_path("diff");
    let registry = default_registry();
    let mut conn = connect(&registry, &path);

    conn.query("CREATE TABLE t (id INTEGER PRIMARY KEY, name TEXT)")
        .expect("create table");

    // 1. 读当前结构
    let before = conn.table_model(None, "t").expect("model");
    assert!(before.indexes.is_empty(), "初始不该有索引");

    // 2. 构造目标态：多一个索引
    let mut target = before.clone();
    target.indexes.push(tessera_core::Index {
        name: String::from("idx_name"),
        unique: false,
        columns: vec![tessera_core::IndexColumn {
            name: String::from("name"),
            descending: None,
            prefix_len: None,
        }],
        method: None,
        predicate: None,
        comment: None,
    });

    // 3. diff + 执行
    let diff = tessera_core::diff_models(&before, &target);
    assert_eq!(diff.indexes.added.len(), 1, "应该识别出新增索引");

    let statements = tessera_core::alter::SqliteApplier
        .apply("t", &diff)
        .expect("generate sql");
    assert_eq!(statements.len(), 1);
    for statement in &statements {
        conn.query(&statement.sql).expect("execute");
    }

    // 4. 回读：索引真的在了
    let after = conn.table_model(None, "t").expect("model");
    assert_eq!(after.indexes.len(), 1, "{:?}", after.indexes);
    assert_eq!(after.indexes[0].name, "idx_name");
    assert_eq!(after.indexes[0].columns[0].name, "name");

    let _ = std::fs::remove_file(&path);
}
