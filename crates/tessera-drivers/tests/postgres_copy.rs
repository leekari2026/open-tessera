//! PostgreSQL `COPY FROM STDIN` 批量写入：引号、换行与 NULL 的处理。

mod common;

use tessera_core::{Connection, QueryOptions};

fn exec(conn: &mut Box<dyn Connection>, sql: &str) -> tessera_core::QueryResult {
    conn.query_with(sql, QueryOptions { max_rows: 10 })
        .unwrap_or_else(|error| panic!("执行失败：{error}\n{sql}"))
}

#[test]
fn copy_in_handles_quotes_newlines_and_null() {
    let Some(profile) = common::postgres(Some("shop")) else {
        return;
    };
    let Some(mut conn) = common::connect(&profile) else {
        return;
    };

    exec(&mut conn, "DROP TABLE IF EXISTS copy_probe");
    exec(
        &mut conn,
        "CREATE TABLE copy_probe (id integer PRIMARY KEY, name text, note text)",
    );

    let columns = vec![
        String::from("id"),
        String::from("name"),
        String::from("note"),
    ];
    let rows = vec![
        vec![String::from("1"), String::from("张三"), String::new()],
        vec![
            String::from("2"),
            String::from("a\"b"),
            String::from("line1\nline2"),
        ],
    ];
    let copied = conn
        .copy_in(Some("public"), "copy_probe", &columns, &rows)
        .expect("COPY 应成功");
    assert_eq!(copied, 2);

    let result = exec(
        &mut conn,
        "SELECT id, name, note, note IS NULL AS is_null FROM copy_probe ORDER BY id",
    );
    assert_eq!(result.rows.len(), 2);
    assert_eq!(result.rows[0][1].display(), "张三");
    assert_eq!(result.rows[0][3].display(), "t", "空字段应写入 NULL");
    assert_eq!(result.rows[1][1].display(), "a\"b", "引号应原样保留");
    assert_eq!(
        result.rows[1][2].display(),
        "line1\nline2",
        "字段内换行应保留"
    );

    exec(&mut conn, "DROP TABLE copy_probe");
    conn.close();
}
