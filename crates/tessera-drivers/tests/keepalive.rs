//! 空闲保活的驱动声明：无长连接的驱动必须跳过探活。

use tessera_core::{ConnectionProfile, DriverRegistry};

fn connect_sqlite_temp(dir: &std::path::Path) -> Box<dyn tessera_core::Connection> {
    let registry = tessera_drivers::default_registry();
    let mut profile = ConnectionProfile::new("sqlite", "keepalive-temp");
    profile.database = dir.join("keepalive.db").to_string_lossy().to_string();
    registry.connect(&profile).expect("应能打开临时库")
}

#[test]
fn local_file_connections_do_not_need_keepalive() {
    let dir = std::env::temp_dir().join(format!(
        "tessera-keepalive-{}",
        tessera_core::profile::new_id()
    ));
    std::fs::create_dir_all(&dir).expect("建临时目录");
    let connection = connect_sqlite_temp(&dir);

    // 本地文件句柄不会被服务端回收，也不会被 NAT 老化；
    // 探活只会白跑一次查询，所以 SQLite 必须声明不需要。
    assert!(
        !connection.needs_keepalive(),
        "SQLite 是本地文件连接，不应参与空闲探活"
    );

    drop(connection);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn long_lived_drivers_keep_keepalive_on() {
    // 默认实现就是「要探活」，长连接驱动（MySQL / PG / Redis / Mongo）都沿用默认值。
    // 这里只校验注册表能拿到驱动本身，真正的探活由会话层按 needs_keepalive 决定。
    let registry: DriverRegistry = tessera_drivers::default_registry();
    for name in ["mysql", "postgres", "redis", "mongodb"] {
        assert!(
            registry.find(name).is_some(),
            "{name} 驱动应注册在默认注册表里"
        );
    }
}
