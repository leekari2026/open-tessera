//! Redis TLS：rediss://、自签 CA 与「只开 TLS」的服务端。
//!
//! 对应 compose 的 `redis-tls` 实例（127.0.0.1:16381，证书在 scripts/redis-tls）。

mod common;

use tessera_core::QueryOptions;

fn set_and_get(mut conn: Box<dyn tessera_core::Connection>) {
    let key = format!(
        "tessera_tls:{}:{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    conn.query_with(
        &format!("SET {} secure", key),
        QueryOptions { max_rows: 10 },
    )
    .expect("SET 应成功");
    let value = conn
        .query_with(&format!("GET {}", key), QueryOptions { max_rows: 10 })
        .expect("GET 应成功");
    assert_eq!(value.rows[0][0].display(), "secure");
    conn.query_with(&format!("DEL {}", key), QueryOptions { max_rows: 10 })
        .expect("清理应成功");
    conn.close();
}

#[test]
fn tls_with_custom_ca_roundtrips() {
    let Some(profile) = common::redis_tls() else {
        return;
    };
    assert_eq!(profile.ssl_mode, "verify_ca");
    let Some(conn) = common::connect(&profile) else {
        return;
    };
    set_and_get(conn);
}

#[test]
fn require_mode_encrypts_without_verifying_certificate() {
    let Some(mut profile) = common::redis_tls() else {
        return;
    };
    // require 档不配 CA：加密但不校验证书（对应 rediss://...#insecure）。
    profile.ssl_mode = String::from("require");
    profile.ssl_ca.clear();
    let Some(conn) = common::connect(&profile) else {
        return;
    };
    set_and_get(conn);
}

#[test]
fn preferred_falls_back_to_plaintext_on_a_plain_server() {
    let Some(mut profile) = common::redis() else {
        return;
    };
    // 普通明文实例（16380）：preferred 先试 rediss，失败后必须回退明文。
    profile.ssl_mode = String::from("preferred");
    let Some(conn) = common::connect(&profile) else {
        return;
    };
    set_and_get(conn);
}

#[test]
fn plaintext_client_is_rejected_by_tls_only_server() {
    let Some(mut profile) = common::redis_tls() else {
        return;
    };
    profile.ssl_mode = String::from("disable");
    profile.ssl_ca.clear();
    // 服务端只开了 TLS 端口，明文握手会被断开；这里必须真失败。
    let result = tessera_drivers::default_registry().connect(&profile);
    assert!(
        result.is_err(),
        "只开 TLS 的实例不应接受明文连接"
    );
}
