//! Navicat 连接导出文件（`.ncx`）的解析与密码解密。
//!
//! `.ncx` 是 Navicat「文件 → 导出连接」生成的 XML，结构很扁平：
//! `<Connections Ver="1.5">` 下每个 `<Connection>` 用属性描述一条连接。
//! 属性名与导出模板取自 `libcc.dll` 的静态字符串（`Connections` / `Ver` /
//! `ConnectionName` / `SSH_Host` / `SSH_AuthenMethod` / `SSL_Authen` 等）。
//!
//! 密码是 Navicat 12 起的 AES-128-CBC 密文（十六进制），密钥和 IV 都是
//! 编译期常量，所以可以还原成明文再交给本机 DPAPI 重新加密保存。

use crate::error::{TesseraError, Result};
use crate::profile::ConnectionProfile;
use cbc::cipher::{block_padding::Pkcs7, BlockDecryptMut, KeyIvInit};
use quick_xml::events::Event;
use quick_xml::Reader;
use std::collections::BTreeMap;

/// Navicat 12+ 保存连接密码使用的 AES-128-CBC 密钥。
const NAVICAT_KEY: &[u8; 16] = b"libcckeylibcckey";
/// 对应 IV，注意结尾的空格（共 16 字节）。
const NAVICAT_IV: &[u8; 16] = b"libcciv libcciv ";

/// 一条无法导入的连接及原因。
#[derive(Debug, Clone)]
pub struct NavicatSkipped {
    pub name: String,
    pub conn_type: String,
    pub reason: String,
}

/// 一次导入的结果。
#[derive(Debug, Default)]
pub struct NavicatImport {
    pub profiles: Vec<ConnectionProfile>,
    pub skipped: Vec<NavicatSkipped>,
    /// 不阻断导入、但用户应当知道的细节（例如密码无法解密）。
    pub warnings: Vec<String>,
}

/// 解密 `.ncx` 里的密码字段。返回 `None` 表示格式不认识或解密失败。
pub fn decrypt_password(cipher_hex: &str) -> Option<String> {
    let cipher = hex::decode(cipher_hex.trim()).ok()?;
    if cipher.is_empty() || cipher.len() % 16 != 0 {
        return None;
    }
    let mut buf = cipher;
    let plain = cbc::Decryptor::<aes::Aes128>::new(NAVICAT_KEY.into(), NAVICAT_IV.into())
        .decrypt_padded_mut::<Pkcs7>(&mut buf)
        .ok()?;
    String::from_utf8(plain.to_vec()).ok()
}

/// 解析整个 `.ncx` 文件。
pub fn parse_ncx(text: &str) -> Result<NavicatImport> {
    let mut result = NavicatImport::default();
    for entry in parse_connections(text)? {
        match entry_to_profile(&entry, &mut result.warnings) {
            Ok(profile) => result.profiles.push(profile),
            Err(skipped) => result.skipped.push(skipped),
        }
    }
    Ok(result)
}

/// 解析出来的一条原始连接：名称、类型和全部属性。
#[derive(Debug, Clone)]
struct RawConnection {
    name: String,
    conn_type: String,
    attrs: BTreeMap<String, String>,
}

fn parse_connections(text: &str) -> Result<Vec<RawConnection>> {    let mut reader = Reader::from_str(text);
    reader.config_mut().trim_text(true);

    let mut entries = Vec::new();
    let mut current: Option<RawConnection> = None;
    // 元素形式的 `<Password>…</Password>`（旧版本导出）用它接文本。
    let mut pending_text_key: Option<String> = None;

    loop {
        let event = reader
            .read_event()
            .map_err(|e| TesseraError::Import(format!("XML 解析失败: {e}")))?;
        let empty = matches!(event, Event::Empty(_));
        match event {
            // 导出的连接通常是自闭合的 `<Connection ... />`，没有 End 事件；
            // 旧版本也可能写成 `<Connection>…</Connection>`，两种都要接。
            Event::Start(tag) | Event::Empty(tag) => {
                let local = tag.name().as_ref().to_string();
                if local == "Connection" {
                    let entry = connection_from_tag(&tag);
                    // `Event::Empty` 没有后续 End 事件，直接入列。
                    if empty {
                        entries.push(entry);
                    } else {
                        current = Some(entry);
                    }
                } else if current.is_some() {
                    pending_text_key = Some(local);
                }
            }
            Event::Text(text) => {
                if let (Some(slot), Some(key)) = (current.as_mut(), pending_text_key.as_ref()) {
                    let value = text.into_inner();
                    if !value.trim().is_empty() {
                        slot.attrs.entry(key.clone()).or_insert(value.into_owned());
                    }
                }
            }
            Event::End(tag) => {
                if tag.name().as_ref() == "Connection" {
                    if let Some(entry) = current.take() {
                        entries.push(entry);
                    }
                    pending_text_key = None;
                } else {
                    pending_text_key = None;
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }

    if entries.is_empty() {
        return Err(TesseraError::Import(String::from(
            "文件里没有找到 <Connection> 节点，可能不是 Navicat 导出的连接文件",
        )));
    }
    Ok(entries)
}

/// 从 `<Connection>` 标签的属性构造一条原始连接。
fn connection_from_tag(tag: &quick_xml::events::BytesStart<'_>) -> RawConnection {
    let mut attrs = BTreeMap::new();
    for attr in tag.attributes().flatten() {
        let key = attr.key.as_ref().to_string();
        let value = attr
            .normalized_value(quick_xml::XmlVersion::Implicit1_0)
            .map(|v| v.into_owned())
            .unwrap_or_default();
        attrs.insert(key, value);
    }
    let name = attrs
        .get("ConnectionName")
        .cloned()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| String::from("未命名连接"));
    let conn_type = attrs
        .get("ConnType")
        .cloned()
        .unwrap_or_default()
        .trim()
        .to_ascii_uppercase();
    RawConnection {
        name,
        conn_type,
        attrs,
    }
}

/// 把一条原始连接映射成 Tessera 的连接配置。
fn entry_to_profile(
    entry: &RawConnection,
    warnings: &mut Vec<String>,
) -> std::result::Result<ConnectionProfile, NavicatSkipped> {
    let skip = |reason: &str| NavicatSkipped {
        name: entry.name.clone(),
        conn_type: entry.conn_type.clone(),
        reason: reason.to_string(),
    };

    let driver = match entry.conn_type.as_str() {
        "MYSQL" | "MARIADB" => "mysql",
        "POSTGRESQL" => "postgres",
        "MONGODB" => "mongodb",
        "REDIS" => "redis",
        "SQLITE" => "sqlite",
        "ORACLE" => return Err(skip("暂不支持 Oracle 连接")),
        "SQLSERVER" => return Err(skip("暂不支持 SQL Server 连接")),
        "SNOWFLAKE" => return Err(skip("暂不支持 Snowflake 连接")),
        other => {
            let label = if other.is_empty() { "未知类型" } else { other };
            return Err(skip(&format!("暂不支持 {label} 连接")));
        }
    };

    // Redis 的哨兵/集群地址形态与单机不同，直接导入会连错端口。
    if driver == "redis" {
        let kind = attr(entry, "Type").to_ascii_lowercase();
        if kind == "sentinel" || kind == "cluster" {
            return Err(skip("暂不支持 Redis 哨兵/集群连接"));
        }
    }

    let mut profile = ConnectionProfile::new(driver, &entry.name);
    profile.host = attr(entry, "Host");
    profile.port = attr(entry, "Port")
        .parse::<u16>()
        .ok()
        .filter(|port| *port > 0)
        .unwrap_or_else(|| default_port(driver));
    profile.user = attr(entry, "UserName");
    profile.auth = auth_of(driver, entry);

    if driver == "sqlite" {
        profile.database = first_non_empty(entry, &["Database", "SQLite_DatabaseFile", "File"]);
    } else {
        profile.database = first_non_empty(entry, &["Database", "InitialDatabase"]);
    }

    // 密码：解不开就留空，让用户重新输入，而不是存一串垃圾密文。
    let cipher = attr(entry, "Password");
    if !cipher.is_empty() {
        match decrypt_password(&cipher) {
            Some(plain) if !plain.is_empty() => profile.set_password(&plain),
            Some(_) => {}
            None => warnings.push(format!(
                "连接「{}」的密码无法解密，已留空，请重新输入",
                entry.name
            )),
        }
    }

    if driver == "mongodb" {
        let auth_source = attr(entry, "AuthSource");
        if !auth_source.is_empty() {
            profile
                .options
                .insert(String::from("mongo.authSource"), auth_source);
        }
        if let Some(mechanism) = non_empty(attr(entry, "AuthMechanism")) {
            profile
                .options
                .insert(String::from("mongo.authMechanism"), mechanism);
        }
    }

    apply_ssh(entry, &mut profile);
    apply_ssl(entry, &mut profile);
    apply_http(entry, &mut profile);
    Ok(profile)
}

/// HTTP 页签：`UseHTTP` 打开时才有意义。
///
/// Navicat 把隧道地址存在 `HTTPTunnelURL`，另有 `HTTPTunnelURLValue` 是它在
/// 界面上缓存的同一份值；两者取非空的那个。
fn apply_http(entry: &RawConnection, profile: &mut ConnectionProfile) {
    if !truthy(&attr(entry, "UseHTTP")) {
        return;
    }
    profile.use_http = true;
    profile.http_url = first_non_empty(entry, &["HTTPTunnelURL", "HTTPTunnelURLValue"]);
    profile.http_cache = truthy(&attr(entry, "UseHTTP_Cache"));
    // 两条隧道不能同时生效；Navicat 的界面也只会开一个页签。
    profile.use_ssh = false;
}

/// SSH 页签：`UseSSH` 打开时才有意义。
fn apply_ssh(entry: &RawConnection, profile: &mut ConnectionProfile) {
    if !truthy(&attr(entry, "UseSSH")) {
        return;
    }
    profile.use_ssh = true;
    profile.ssh_host = attr(entry, "SSH_Host");
    profile.ssh_port = attr(entry, "SSH_Port")
        .parse::<u16>()
        .ok()
        .filter(|port| *port > 0)
        .unwrap_or(22);
    profile.ssh_user = attr(entry, "SSH_UserName");
    profile.ssh_auth = ssh_auth_method(&attr(entry, "SSH_AuthenMethod"));
    profile.ssh_key_path = attr(entry, "SSH_PrivateKey");
    profile.ssh_save_passphrase = !attr(entry, "SSH_SavePassphrase").eq_ignore_ascii_case("false");

    if let Some(plain) = decrypt_password(&attr(entry, "SSH_Password")) {
        if !plain.is_empty() {
            profile.set_ssh_password(&plain);
        }
    }
    if let Some(plain) = decrypt_password(&attr(entry, "SSH_Passphrase")) {
        if !plain.is_empty() {
            profile.set_ssh_passphrase(&plain);
        }
    }
}

/// SSL 页签：模式归一化成驱动认识的 `ssl_mode`。
fn apply_ssl(entry: &RawConnection, profile: &mut ConnectionProfile) {
    if !truthy(&attr(entry, "UseSSL")) {
        profile.ssl_mode = String::from("disable");
        return;
    }
    let mode = first_non_empty(entry, &["SSL_PGSSLMode", "SSLMode", "SSL_Authen"]);
    profile.ssl_mode = ssl_mode(&mode);
    profile.ssl_ca = first_non_empty(entry, &["SSL_CACert", "SSL_RootCert"]);
    profile.ssl_cert = first_non_empty(entry, &["SSL_ClientCert", "SSLCert"]);
    profile.ssl_key = first_non_empty(entry, &["SSL_ClientKey", "SSLKey"]);
    // `SSL_Clpher` 是 Navicat 自己的拼写错误，两种都读。
    profile.ssl_cipher = first_non_empty(entry, &["SSL_Cipher", "SSL_Clpher", "SSLCipher"]);
    profile.ssl_crl = first_non_empty(entry, &["SSL_PGSSLCRL", "SSLCRL"]);
}

/// Navicat 的 SSL 模式文本 → 驱动的 `ssl_mode`。
fn ssl_mode(value: &str) -> String {
    let normalized: String = value
        .trim()
        .to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    match normalized.as_str() {
        "verifyca" => String::from("verify_ca"),
        "verifyfull" | "verifyidentity" | "verifyfullidentity" => String::from("verify_identity"),
        "require" | "required" => String::from("require"),
        "prefer" | "preferred" | "allow" | "any" => String::from("preferred"),
        "disable" | "disabled" | "none" | "notset" => String::from("disable"),
        // 打开了 SSL 但没写模式：按「优先加密」处理，连不上时驱动会回退。
        _ => String::from("preferred"),
    }
}

/// Navicat 的「验证」下拉 → Tessera 的 `auth`。
///
/// Navicat 用 `AuthenticationMode`（Redis/MongoDB）表达认证方式，取值如
/// `None` / `Password` / `UsernamePassword`；没写这个属性时按凭据推断。
fn auth_of(driver: &str, entry: &RawConnection) -> String {
    let mode = attr(entry, "AuthenticationMode").to_ascii_lowercase();
    let has_user = !attr(entry, "UserName").is_empty();
    let has_password = !attr(entry, "Password").is_empty();
    match driver {
        "redis" => match mode.as_str() {
            "none" => String::from("none"),
            "password" => String::from("password"),
            "usernamepassword" | "acl" => String::from("acl"),
            // 没写模式：有用户名说明是 ACL，否则只有密码。
            _ => {
                if has_user {
                    String::from("acl")
                } else if has_password {
                    String::from("password")
                } else {
                    String::from("none")
                }
            }
        },
        "mongodb" => {
            let mechanism = attr(entry, "AuthMechanism").to_ascii_lowercase();
            if mechanism.contains("scram-sha-256") {
                return String::from("scram_sha_256");
            }
            if mechanism.contains("scram-sha-1") {
                return String::from("scram_sha_1");
            }
            match mode.as_str() {
                "none" => String::from("none"),
                "password" | "scram" => String::from("scram_sha_256"),
                _ => {
                    if has_user || has_password {
                        String::from("scram_sha_256")
                    } else {
                        String::from("none")
                    }
                }
            }
        }
        _ => String::new(),
    }
}

/// Navicat 的 SSH 认证方式 → Tessera 的 `ssh_auth`。
fn ssh_auth_method(value: &str) -> String {
    let normalized: String = value
        .to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphabetic())
        .collect();
    match normalized.as_str() {
        "publickey" => String::from("publickey"),
        "passwordandpublickey" | "publickeyandpassword" => String::from("password_publickey"),
        _ => String::from("password"),
    }
}

fn default_port(driver: &str) -> u16 {
    match driver {
        "mysql" => 3306,
        "postgres" => 5432,
        "mongodb" => 27017,
        "redis" => 6379,
        "clickhouse" => 8123,
        _ => 0,
    }
}

fn attr(entry: &RawConnection, key: &str) -> String {
    entry
        .attrs
        .get(key)
        .map(|value| value.trim().to_string())
        .unwrap_or_default()
}

fn non_empty(value: String) -> Option<String> {
    if value.is_empty() {
        None
    } else {
        Some(value)
    }
}

fn first_non_empty(entry: &RawConnection, keys: &[&str]) -> String {
    keys.iter()
        .map(|key| attr(entry, key))
        .find(|value| !value.is_empty())
        .unwrap_or_default()
}

fn truthy(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "true" | "1" | "yes"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 密文是用下面的公开 AES 常量对已知明文加密得到的合成向量。
    #[test]
    fn decrypts_navicat_password_vectors() {
        assert_eq!(
            decrypt_password("BFFC7286D530DCE45034431F0F78B14D").as_deref(),
            Some("sample-pass")
        );
        assert_eq!(
            decrypt_password("37CE752120EB053CD9FC0DA96C9CA94B19A366A7B9E1A8F456AAF13B979E3361")
                .as_deref(),
            Some("sample-passphrase")
        );
        assert_eq!(
            decrypt_password("88A2AE2F23FBD91F3D171571CA698315C2B0B15FF6DB95CB5BD5D24777D36A01")
                .as_deref(),
            Some("sample-redis-pass")
        );
    }

    #[test]
    fn rejects_malformed_password() {
        assert!(decrypt_password("").is_none());
        assert!(decrypt_password("zzzz").is_none());
        assert!(decrypt_password("BFFC7286D530DCE4").is_none());
    }

    #[test]
    fn redis_auth_mode_follows_navicat() {
        let entry = |attrs: &[(&str, &str)]| RawConnection {
            name: String::from("r"),
            conn_type: String::from("REDIS"),
            attrs: attrs
                .iter()
                .map(|(key, value)| (key.to_string(), value.to_string()))
                .collect(),
        };
        // 显式 None：即便残留了用户名也不发凭据。
        let mut warnings = Vec::new();
        let profile = entry_to_profile(
            &entry(&[("AuthenticationMode", "None"), ("UserName", "default")]),
            &mut warnings,
        )
        .unwrap();
        assert_eq!(profile.auth, "none");

        // 没写模式但带用户名 → ACL。
        let profile = entry_to_profile(
            &entry(&[("UserName", "default"), ("Password", "BFFC7286D530DCE45034431F0F78B14D")]),
            &mut warnings,
        )
        .unwrap();
        assert_eq!(profile.auth, "acl");

        // 只有密码 → password。
        let profile = entry_to_profile(
            &entry(&[("Password", "BFFC7286D530DCE45034431F0F78B14D")]),
            &mut warnings,
        )
        .unwrap();
        assert_eq!(profile.auth, "password");
    }

    #[test]
    fn mongodb_auth_mode_follows_mechanism() {
        let mut warnings = Vec::new();
        let entry = RawConnection {
            name: String::from("m"),
            conn_type: String::from("MONGODB"),
            attrs: [
                ("AuthMechanism", "SCRAM-SHA-1"),
                ("UserName", "demo_user"),
            ]
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect(),
        };
        let profile = entry_to_profile(&entry, &mut warnings).unwrap();
        assert_eq!(profile.auth, "scram_sha_1");
    }

    const SAMPLE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Connections Ver="1.5">
  <Connection ConnectionName="测试 MySQL" ConnType="MYSQL" Host="192.0.2.10" Port="3306" UserName="demo_user" Password="BFFC7286D530DCE45034431F0F78B14D" SavePassword="true" SSL="false" SSH="false"/>
  <Connection ConnectionName="本地 PG" ConnType="POSTGRESQL" Host="localhost" Port="5432" Database="app" UserName="demo_user" Password="37CE752120EB053CD9FC0DA96C9CA94B19A366A7B9E1A8F456AAF13B979E3361" UseSSL="true" SSL_PGSSLMode="verify-full" SSL_CACert="C:\ca.pem"/>
  <Connection ConnectionName="远程 Redis" ConnType="REDIS" Type="Standalone" Host="192.0.2.11" Port="6379" UserName="default" Password="88A2AE2F23FBD91F3D171571CA698315C2B0B15FF6DB95CB5BD5D24777D36A01"/>
  <Connection ConnectionName="带 SSH" ConnType="MYSQL" Host="127.0.0.1" Port="3306" UserName="demo_user" UseSSH="true" SSH_Host="jump.example.com" SSH_Port="2222" SSH_UserName="demo_user" SSH_AuthenMethod="PublicKey" SSH_PrivateKey="C:\id_rsa" SSH_Passphrase="37CE752120EB053CD9FC0DA96C9CA94B19A366A7B9E1A8F456AAF13B979E3361"/>
  <Connection ConnectionName="带 HTTP" ConnType="MYSQL" Host="db.internal" Port="3306" UserName="demo_user" UseHTTP="true" HTTPTunnelURL="https://example.com/ntunnel_mysql.php" UseHTTP_Cache="true"/>
  <Connection ConnectionName="Oracle 库" ConnType="ORACLE" Host="db" Port="1521" UserName="demo_user"/>
  <Connection ConnectionName="哨兵" ConnType="REDIS" Type="Sentinel" Host="192.0.2.13" Port="26379"/>
</Connections>"#;

    #[test]
    fn parses_sample_file() {
        let result = parse_ncx(SAMPLE).expect("parse");
        assert_eq!(result.profiles.len(), 5);
        assert_eq!(result.skipped.len(), 2);

        let mysql = &result.profiles[0];
        assert_eq!(mysql.name, "测试 MySQL");
        assert_eq!(mysql.driver, "mysql");
        assert_eq!(mysql.host, "192.0.2.10");
        assert_eq!(mysql.port, 3306);
        assert_eq!(mysql.user, "demo_user");
        assert_eq!(mysql.password(), "sample-pass");
        assert_eq!(mysql.ssl_mode(), crate::profile::SslMode::Disable);

        let pg = &result.profiles[1];
        assert_eq!(pg.driver, "postgres");
        assert_eq!(pg.database, "app");
        assert_eq!(pg.ssl_mode(), crate::profile::SslMode::VerifyIdentity);
        assert_eq!(pg.ssl_ca, r"C:\ca.pem");

        let redis = &result.profiles[2];
        assert_eq!(redis.driver, "redis");
        assert_eq!(redis.port, 6379);

        let ssh = &result.profiles[3];
        assert!(ssh.use_ssh);
        assert_eq!(ssh.ssh_host, "jump.example.com");
        assert_eq!(ssh.ssh_port, 2222);
        assert_eq!(ssh.ssh_auth, "publickey");
        assert_eq!(ssh.ssh_key_path, r"C:\id_rsa");
        assert_eq!(ssh.ssh_passphrase(), "sample-passphrase");

        // HTTP 隧道：URL 与缓存开关都要迁过来，且不会同时留着 SSH。
        let http = &result.profiles[4];
        assert!(http.use_http);
        assert!(!http.use_ssh);
        assert_eq!(http.http_url, "https://example.com/ntunnel_mysql.php");
        assert!(http.http_cache);

        assert_eq!(result.skipped[0].conn_type, "ORACLE");
        assert_eq!(result.skipped[1].name, "哨兵");
    }

    #[test]
    fn missing_port_falls_back_to_driver_default() {
        let xml = r#"<Connections Ver="1.5">
  <Connection ConnectionName="x" ConnType="POSTGRESQL" Host="h" UserName="u"/>
</Connections>"#;
        let result = parse_ncx(xml).expect("parse");
        assert_eq!(result.profiles[0].port, 5432);
    }

    #[test]
    fn rejects_non_ncx_xml() {
        assert!(parse_ncx("<html><body/></html>").is_err());
    }

    #[test]
    fn undecryptable_password_becomes_warning() {
        let xml = r#"<Connections Ver="1.5">
  <Connection ConnectionName="x" ConnType="MYSQL" Host="h" Port="3306" Password="00"/>
</Connections>"#;
        let result = parse_ncx(xml).expect("parse");
        assert!(result.profiles[0].password().is_empty());
        assert_eq!(result.warnings.len(), 1);
    }

    #[test]
    fn http_url_falls_back_to_cached_value() {
        // Navicat 同时写 HTTPTunnelURL 和 HTTPTunnelURLValue；前者为空时用后者。
        let xml = r#"<Connections Ver="1.5">
  <Connection ConnectionName="h" ConnType="POSTGRESQL" Host="h" Port="5432" UseHTTP="true" HTTPTunnelURL="" HTTPTunnelURLValue="http://example.com/ntunnel_pgsql.php"/>
</Connections>"#;
        let result = parse_ncx(xml).expect("parse");
        assert!(result.profiles[0].use_http);
        assert_eq!(
            result.profiles[0].http_url,
            "http://example.com/ntunnel_pgsql.php"
        );
        // 没勾 UseHTTP_Cache 就不缓存。
        assert!(!result.profiles[0].http_cache);
    }

    #[test]
    fn http_disabled_keeps_ssh() {
        // UseHTTP 没开时不能把 SSH 隧道顺手关掉。
        let xml = r#"<Connections Ver="1.5">
  <Connection ConnectionName="h" ConnType="MYSQL" Host="h" Port="3306" UseSSH="true" SSH_Host="jump" SSH_UserName="ops"/>
</Connections>"#;
        let result = parse_ncx(xml).expect("parse");
        assert!(result.profiles[0].use_ssh);
        assert!(!result.profiles[0].use_http);
    }

    #[test]
    fn ssl_mode_mapping() {
        assert_eq!(ssl_mode("verifyca"), "verify_ca");
        assert_eq!(ssl_mode("verify-full"), "verify_identity");
        assert_eq!(ssl_mode("Require"), "require");
        assert_eq!(ssl_mode("Any"), "preferred");
        assert_eq!(ssl_mode(""), "preferred");
    }
}
