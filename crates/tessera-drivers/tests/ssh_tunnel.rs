//! 手动 SSH 隧道测试：依赖本机 Docker 的 tessera-ssh（12222）与 tessera-mysql。
//! 运行：REA_SSH_TEST=1 cargo test -p tessera-drivers --test ssh_tunnel -- --nocapture

use std::io::Read;
use std::net::TcpStream;

use tessera_core::{ConnectionProfile, QueryOptions};

#[test]
fn ssh_tunnel_forwards_mysql() {
    if std::env::var("REA_SSH_TEST").is_err() {
        eprintln!("skip: set REA_SSH_TEST=1 to run");
        return;
    }
    let mut profile = ConnectionProfile::new("mysql", "ssh-test");
    profile.host = std::env::var("SSH_TEST_DB_HOST")
        .unwrap_or_else(|_| String::from("172.17.0.2"));
    profile.port = 3306;
    profile.user = String::from("root");
    profile.database = String::from("shop");
    profile.set_password("tessera");
    profile.use_ssh = true;
    profile.ssh_host = String::from("127.0.0.1");
    profile.ssh_port = 12222;
    profile.ssh_user = String::from("tessera");
    profile.ssh_auth = String::from("password");
    profile.set_ssh_password("tessera");

    let (host, port, tunnel) =
        tessera_drivers::ssh::prepare(&profile).expect("prepare ssh tunnel");
    eprintln!("tunnel on {host}:{port}");
    assert!(tunnel.is_some());

    let mut stream = TcpStream::connect((host.as_str(), port)).expect("connect tunnel");
    let mut greeting = [0u8; 64];
    let size = stream.read(&mut greeting).expect("read greeting");
    eprintln!("greeting bytes: {size}");
    assert!(size > 0);

    let mut local = profile.clone();
    local.use_ssh = false;
    local.host = host;
    local.port = port;
    let registry = tessera_drivers::default_registry();
    let mut connection = registry.connect(&local).expect("connect mysql via tunnel");
    let result = connection
        .query_with("SELECT 1 AS one", QueryOptions { max_rows: 10 })
        .expect("query via tunnel");
    eprintln!("rows: {:?}", result.rows);
    assert_eq!(result.rows.len(), 1);
}
