//! MySQL 元数据：分区与全用户授权。

mod common;

use tessera_core::{Connection, QueryOptions};

fn exec(conn: &mut Box<dyn Connection>, sql: &str) {
    conn.query_with(sql, QueryOptions { max_rows: 10 })
        .unwrap_or_else(|error| panic!("执行失败：{error}\n{sql}"));
}

#[test]
fn partitioned_table_reports_partitions() {
    let Some(profile) = common::mysql(Some("shop")) else {
        return;
    };
    let Some(mut conn) = common::connect(&profile) else {
        return;
    };

    exec(&mut conn, "DROP TABLE IF EXISTS partition_probe");
    exec(
        &mut conn,
        "CREATE TABLE partition_probe (id INT NOT NULL, v VARCHAR(20)) \
         PARTITION BY RANGE (id) ( \
           PARTITION p0 VALUES LESS THAN (10), \
           PARTITION p1 VALUES LESS THAN (20) \
         )",
    );
    exec(&mut conn, "INSERT INTO partition_probe VALUES (1, 'a'), (15, 'b')");

    let model = conn
        .table_model(Some("shop"), "partition_probe")
        .expect("读取表模型");
    assert_eq!(model.partitions.len(), 2, "{:?}", model.partitions);
    assert_eq!(model.partitions[0].name, "p0");
    assert_eq!(model.partitions[0].method.as_deref(), Some("RANGE"));
    assert_eq!(model.partitions[1].name, "p1");

    exec(&mut conn, "DROP TABLE partition_probe");
    conn.close();
}

#[test]
fn grants_cover_all_users_not_just_current() {
    let Some(profile) = common::mysql(Some("shop")) else {
        return;
    };
    let Some(mut conn) = common::connect(&profile) else {
        return;
    };

    exec(&mut conn, "DROP USER IF EXISTS 'tessera_probe'@'%'");
    exec(
        &mut conn,
        "CREATE USER 'tessera_probe'@'%' IDENTIFIED BY 'probe-pass'",
    );
    exec(
        &mut conn,
        "GRANT SELECT ON shop.* TO 'tessera_probe'@'%'",
    );

    let grants = conn.grants().expect("读取授权");
    assert!(
        grants
            .iter()
            .any(|grant| grant.grantee.contains("tessera_probe")),
        "应包含新用户的授权，实际 {:?}",
        grants
            .iter()
            .map(|grant| &grant.grantee)
            .collect::<Vec<_>>()
    );

    exec(&mut conn, "DROP USER 'tessera_probe'@'%'");
    conn.close();
}
