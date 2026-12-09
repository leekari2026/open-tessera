#[test]
fn registers_all_configured_drivers() {
    let registry = tessera_drivers::default_registry();
    let names = registry.names();
    for expected in [
        "sqlite",
        "mysql",
        "postgres",
        "clickhouse",
        "redis",
        "mongodb",
    ] {
        assert!(
            names.contains(&expected),
            "缺少驱动 {expected}，实际：{names:?}"
        );
    }
}
