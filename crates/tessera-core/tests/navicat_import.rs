//! 用一份 `.ncx` 走一遍「解析 → 解密 → 重新加密 → 落盘 → 读回」，
//! 验证导入结果能被 ProfileStore 正常保存和再次加载。
//!
//! 样本里的主机名、账号与密码都是虚构的：主机用 RFC 5737 的文档专用地址段，
//! 密码密文是用公开的 AES 常量对 `demo-pass-*` 加密得到的，不指向任何真实环境。

use tessera_core::{parse_ncx, ConnectionProfile, ProfileStore};

/// 覆盖密码解密与类型映射的合成样本。
const NCX: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Connections Ver="1.5">
	<Connection ConnectionName="demo-mysql" ConnType="MYSQL" Host="192.0.2.10" Port="3306" UserName="demo_user" Password="71EAE55A422047F3D886ED4C6A285CC3" SavePassword="true" SSL="false" SSH="false"/>
	<Connection ConnectionName="demo-pg" ConnType="POSTGRESQL" Host="localhost" Port="5432" Database="demo_db" UserName="demo_user" Password="8BE04E62B76F5AD9D4E4BC2ECAFBD92C" SavePassword="true" SSL="false" SSH="false"/>
	<Connection ConnectionName="demo-mongo" ConnType="MONGODB" Host="192.0.2.11" Port="27017" AuthMechanism="Password" AuthSource="demo_auth" UserName="demo_user" Password="8D4F2C3188D6ADF08E5F55A620EB0764" SavePassword="true" SSL="false" SSH="false"/>
	<Connection ConnectionName="demo-redis" ConnType="REDIS" Type="Standalone" Host="192.0.2.12" Port="6379" AuthenticationMode="Password" UserName="default" Password="D71A527B55E91700BD6E8C976C1E6E2E" SavePassword="true" SSL="false" SSH="false">
		<SentinelAddr Host="" Port="0"/>
	</Connection>
	<Connection ConnectionName="demo-oracle" ConnType="ORACLE" Host="db" Port="1521" UserName="demo_user"/>
</Connections>"#;

#[test]
fn imported_profiles_survive_store_roundtrip() {
    let dir = std::env::temp_dir().join(format!("tessera-ncx-{}", tessera_core::profile::new_id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("profiles.json");

    let result = parse_ncx(NCX).expect("parse");
    assert_eq!(result.profiles.len(), 4, "四种支持的连接都应导入");
    assert_eq!(result.skipped.len(), 1, "Oracle 应被跳过");

    // 模拟后端命令：重名加后缀后写入 store。
    let mut store = ProfileStore::load_from(path.clone());
    let mut taken: Vec<String> = Vec::new();
    for mut profile in result.profiles.clone() {
        if taken.contains(&profile.name) {
            profile.name = format!("{} (2)", profile.name);
        }
        taken.push(profile.name.clone());
        store.update(profile);
    }
    store.save().expect("save");

    // 重新加载：密码必须仍然可读（DPAPI 在 Windows 上生效）。
    let reloaded = ProfileStore::load_from(path.clone());
    assert_eq!(reloaded.profiles().len(), 4);
    let mysql = reloaded
        .profiles()
        .iter()
        .find(|p: &&ConnectionProfile| p.driver == "mysql")
        .expect("mysql");
    assert_eq!(mysql.password(), "demo-pass-1");
    assert_eq!(mysql.host, "192.0.2.10");
    assert_eq!(mysql.port, 3306);

    let redis = reloaded
        .profiles()
        .iter()
        .find(|p| p.driver == "redis")
        .expect("redis");
    assert_eq!(redis.password(), "demo-pass-4");

    let mongo = reloaded
        .profiles()
        .iter()
        .find(|p| p.driver == "mongodb")
        .expect("mongodb");
    assert_eq!(mongo.options.get("mongo.authSource").map(String::as_str), Some("demo_auth"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn import_is_idempotent_about_duplicate_names() {
    let result = parse_ncx(NCX).expect("parse");
    let names: Vec<&str> = result.profiles.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names.len(), 4);
    assert!(names.contains(&"demo-pg"));
}
