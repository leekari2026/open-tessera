//! 库到库传输的端到端验证：源库的表结构与数据必须完整出现在目标库。
//!
//! 用 SQLite 是因为能在一个进程里建两个库、传完直接查目标库验证，
//! 不需要外部服务。

use std::sync::atomic::AtomicBool;

use tessera_core::{ConnectionProfile, DriverRegistry, QueryOptions, TransferOptions};
use tessera_drivers::default_registry;

fn temp_path(tag: &str) -> std::path::PathBuf {
    let mut path = std::env::temp_dir();
    path.push(format!(
        "tessera_transfer_{tag}_{}_{}.db",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    path
}

fn connect(registry: &DriverRegistry, path: &std::path::Path) -> Box<dyn tessera_core::Connection> {
    let mut profile = ConnectionProfile::new("sqlite", "transfer-test");
    profile.database = path.display().to_string();
    registry.connect(&profile).expect("connect sqlite")
}

fn count(conn: &mut dyn tessera_core::Connection, table: &str) -> i64 {
    let result = conn
        .query_with(&format!("SELECT COUNT(*) FROM \"{table}\""), QueryOptions::default())
        .expect("count");
    match result.rows.first().and_then(|row| row.first()) {
        Some(tessera_core::Value::Integer(value)) => *value,
        other => panic!("意外的计数结果: {other:?}"),
    }
}

#[test]
fn transfers_structure_and_data_to_a_fresh_database() {
    let source_path = temp_path("src");
    let target_path = temp_path("dst");
    tessera_drivers::sqlite::create_demo_database(&source_path).expect("create demo");

    let registry = default_registry();
    let driver = registry.find("sqlite").expect("sqlite driver");
    let mut source = connect(&registry, &source_path);
    let mut target = connect(&registry, &target_path);

    // 源库有 users / orders 两张表（见 create_demo_database）。
    let source_users = count(source.as_mut(), "users");

    let cancel = AtomicBool::new(false);
    let stats = tessera_core::transfer(
        source.as_mut(),
        driver,
        target.as_mut(),
        driver,
        &TransferOptions::default(),
        &cancel,
        |_| {},
    )
    .expect("transfer");

    assert!(stats.statements > 0, "应该执行了语句");
    assert_eq!(stats.failed, 0, "不该有失败语句");

    // 目标库的行数必须与源库一致。
    assert_eq!(count(target.as_mut(), "users"), source_users);
    assert!(count(target.as_mut(), "orders") > 0, "orders 也要传过来");

    let _ = std::fs::remove_file(&source_path);
    let _ = std::fs::remove_file(&target_path);
}

#[test]
fn transfer_reports_progress_stages() {
    let source_path = temp_path("stage-src");
    let target_path = temp_path("stage-dst");
    tessera_drivers::sqlite::create_demo_database(&source_path).expect("create demo");

    let registry = default_registry();
    let driver = registry.find("sqlite").expect("sqlite driver");
    let mut source = connect(&registry, &source_path);
    let mut target = connect(&registry, &target_path);

    let cancel = AtomicBool::new(false);
    let mut stages = Vec::new();
    tessera_core::transfer(
        source.as_mut(),
        driver,
        target.as_mut(),
        driver,
        &TransferOptions::default(),
        &cancel,
        |progress| {
            if stages.last() != Some(&progress.stage) {
                stages.push(progress.stage);
            }
        },
    )
    .expect("transfer");

    // 至少要经过「读取源库」和「写入目标库」两个阶段。
    assert!(stages.contains(&tessera_core::TransferStage::Dumping));
    assert!(stages.contains(&tessera_core::TransferStage::Executing));

    let _ = std::fs::remove_file(&source_path);
    let _ = std::fs::remove_file(&target_path);
}

#[test]
fn cancelling_before_execute_stops_the_transfer() {
    let source_path = temp_path("cancel-src");
    let target_path = temp_path("cancel-dst");
    tessera_drivers::sqlite::create_demo_database(&source_path).expect("create demo");

    let registry = default_registry();
    let driver = registry.find("sqlite").expect("sqlite driver");
    let mut source = connect(&registry, &source_path);
    let mut target = connect(&registry, &target_path);

    // 一开始就置位：转储完成后应该立即停下。
    let cancel = AtomicBool::new(true);
    let result = tessera_core::transfer(
        source.as_mut(),
        driver,
        target.as_mut(),
        driver,
        &TransferOptions::default(),
        &cancel,
        |_| {},
    );

    assert!(result.is_err(), "取消后不该成功");
    // 目标库应该是空的：脚本没有执行。
    let tables = target.schema_in(None).expect("schema");
    assert!(tables.is_empty(), "取消后目标库不该有表");

    let _ = std::fs::remove_file(&source_path);
    let _ = std::fs::remove_file(&target_path);
}
