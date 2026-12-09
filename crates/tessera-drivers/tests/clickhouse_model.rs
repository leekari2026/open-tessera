//! ClickHouse 表属性：引擎、排序键与行编辑开关。

mod common;

use tessera_core::{Driver, QueryOptions};
use tessera_drivers::clickhouse::ClickHouseDriver;

#[test]
fn table_model_reports_engine_and_sorting_key() {
    let Some(profile) = common::clickhouse_main() else {
        return;
    };
    let Some(mut conn) = common::connect(&profile) else {
        return;
    };

    conn.query_with(
        "CREATE TABLE IF NOT EXISTS shop.model_probe \
         (id UInt64, name String) ENGINE = MergeTree ORDER BY id",
        QueryOptions { max_rows: 0 },
    )
    .expect("建表应成功");

    let model = conn
        .table_model(Some("shop"), "model_probe")
        .expect("读取表模型");
    assert_eq!(
        model.options.engine.as_deref(),
        Some("MergeTree"),
        "应读到引擎"
    );
    assert!(
        model
            .options
            .extra
            .iter()
            .any(|(key, value)| key == "排序键" && value == "id"),
        "应读到排序键，实际 {:?}",
        model.options.extra
    );

    conn.query_with(
        "DROP TABLE IF EXISTS shop.model_probe",
        QueryOptions { max_rows: 0 },
    )
    .expect("清理应成功");
    conn.close();
}

#[test]
fn clickhouse_disables_row_editing() {
    assert!(!ClickHouseDriver.supports_editing());
}
