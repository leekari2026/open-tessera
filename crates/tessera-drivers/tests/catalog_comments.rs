//! 表/列注释必须通过 `catalog_in` 返回。
//!
//! 这两个用例原来分别在 `mysql.rs` / `postgres.rs` 里标了
//! `#[ignore = "需要本地 Docker 测试库"]`，因此默认 `cargo test` 永远不会跑。
//! 现在改成集成测试：测试表自己建（`catalog_probe`），不再依赖手工准备的
//! `shop.users`；连不上测试库时按 `common` 的规则跳过或失败。

mod common;

use tessera_core::{Connection, QueryOptions};

fn exec(conn: &mut Box<dyn Connection>, sql: &str) {
    conn.query_with(sql, QueryOptions { max_rows: 0 })
        .unwrap_or_else(|error| panic!("执行失败：{error}\n{sql}"));
}

#[test]
fn mysql_catalog_exposes_table_and_column_comments() {
    let Some(profile) = common::mysql(Some("shop")) else {
        return;
    };
    let Some(mut conn) = common::connect(&profile) else {
        return;
    };

    exec(&mut conn, "DROP TABLE IF EXISTS catalog_probe");
    exec(
        &mut conn,
        "CREATE TABLE catalog_probe (\
         id INT PRIMARY KEY, \
         email VARCHAR(120) COMMENT '登录邮箱'\
         ) COMMENT='用户表'",
    );

    let (tables, _) = conn.catalog_in(Some("shop")).expect("catalog");
    let table = tables
        .iter()
        .find(|table| table.table.name == "catalog_probe")
        .expect("catalog_probe 表存在");
    assert_eq!(table.table.comment.as_deref(), Some("用户表"));
    let email = table
        .columns
        .iter()
        .find(|column| column.name == "email")
        .expect("email 列存在");
    assert_eq!(email.comment.as_deref(), Some("登录邮箱"));

    exec(&mut conn, "DROP TABLE IF EXISTS catalog_probe");
    conn.close();
}

#[test]
fn postgres_catalog_exposes_table_and_column_comments() {
    let Some(profile) = common::postgres(Some("shop")) else {
        return;
    };
    let Some(mut conn) = common::connect(&profile) else {
        return;
    };

    exec(&mut conn, "DROP TABLE IF EXISTS catalog_probe");
    exec(
        &mut conn,
        "CREATE TABLE catalog_probe (id integer PRIMARY KEY, email varchar(120))",
    );
    exec(&mut conn, "COMMENT ON TABLE catalog_probe IS '用户表'");
    exec(
        &mut conn,
        "COMMENT ON COLUMN catalog_probe.email IS '登录邮箱'",
    );

    let (tables, _) = conn.catalog_in(Some("public")).expect("catalog");
    let table = tables
        .iter()
        .find(|table| table.table.name == "catalog_probe")
        .expect("catalog_probe 表存在");
    assert_eq!(table.table.comment.as_deref(), Some("用户表"));
    let email = table
        .columns
        .iter()
        .find(|column| column.name == "email")
        .expect("email 列存在");
    assert_eq!(email.comment.as_deref(), Some("登录邮箱"));

    exec(&mut conn, "DROP TABLE IF EXISTS catalog_probe");
    conn.close();
}
