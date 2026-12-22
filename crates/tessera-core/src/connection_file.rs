//! Tessera 连接文件（`.tconn`）的导出与导入。
//!
//! 文件是 JSON，保存一组连接配置（不含本机密钥存储里的引用）。密码只在
//! 用户选择「包含密码」时写入：先用口令经 PBKDF2-HMAC-SHA256 派生 AES-256-GCM
//! 密钥，再整体加密后以十六进制保存，明文密码不会出现在文件里。

use crate::error::{Result, TesseraError};
use crate::profile::ConnectionProfile;
use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 文件里的格式标记，用来拒绝把别的 JSON 当连接文件导入。
pub const CONNECTION_FILE_FORMAT: &str = "tessera-connections";
/// 当前连接文件版本。
pub const CONNECTION_FILE_VERSION: u32 = 1;

const PBKDF2_ITERATIONS: u32 = 200_000;
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 12;
const KEY_LEN: usize = 32;
const SUPPORTED_DRIVERS: [&str; 6] = [
    "sqlite",
    "mysql",
    "postgres",
    "clickhouse",
    "redis",
    "mongodb",
];

/// 导出选项。
#[derive(Debug, Clone, Default)]
pub struct ConnectionExportOptions {
    /// 是否把密码（主密码、SSH 密码、SSH 口令）一起导出。
    pub include_passwords: bool,
    /// 加密密码用的口令；`include_passwords` 为真时必填。
    pub passphrase: Option<String>,
}

/// 一条无法导入的连接及原因。
#[derive(Debug, Clone)]
pub struct ConnectionSkipped {
    pub name: String,
    pub conn_type: String,
    pub reason: String,
}

/// 一次连接文件导入的结果。
#[derive(Debug, Default)]
pub struct ConnectionImport {
    pub profiles: Vec<ConnectionProfile>,
    pub skipped: Vec<ConnectionSkipped>,
    pub warnings: Vec<String>,
    /// 文件包含加密密码但没有提供口令；此时尚未导入任何连接。
    pub needs_passphrase: bool,
}

#[derive(Debug, Serialize, Deserialize)]
struct ConnectionFile {
    format: String,
    version: u32,
    profiles: Vec<Value>,
    #[serde(default)]
    secrets: Option<EncryptedSecrets>,
}

#[derive(Debug, Serialize, Deserialize)]
struct EncryptedSecrets {
    algorithm: String,
    kdf: String,
    iterations: u32,
    salt: String,
    nonce: String,
    data: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct SecretEntry {
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    ssh_password: Option<String>,
    #[serde(default)]
    ssh_passphrase: Option<String>,
}

/// 把一组连接导出成连接文件文本。
pub fn export_connections(
    profiles: &[ConnectionProfile],
    options: &ConnectionExportOptions,
) -> Result<String> {
    if options.include_passwords
        && options
            .passphrase
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .is_empty()
    {
        return Err(TesseraError::Import(String::from("包含密码时必须设置口令")));
    }

    let mut exported = Vec::with_capacity(profiles.len());
    let mut secrets = Vec::with_capacity(profiles.len());
    for profile in profiles {
        let mut value = serde_json::to_value(profile)?;
        let map = value
            .as_object_mut()
            .ok_or_else(|| TesseraError::Import(String::from("连接配置无法序列化")))?;
        // 本机密钥存储引用和 id 都不能带出去：导入时会重新生成。
        map.remove("id");
        map.remove("password_obf");
        map.remove("ssh_password_obf");
        map.remove("ssh_passphrase_obf");
        map.insert(
            String::from("has_password"),
            Value::Bool(!profile.password_obf.is_empty()),
        );
        map.insert(
            String::from("has_ssh_password"),
            Value::Bool(profile.has_ssh_password()),
        );
        map.insert(
            String::from("has_ssh_passphrase"),
            Value::Bool(profile.has_ssh_passphrase()),
        );

        if options.include_passwords {
            secrets.push(SecretEntry {
                password: non_empty(profile.password()),
                ssh_password: non_empty(profile.ssh_password()),
                ssh_passphrase: non_empty(profile.ssh_passphrase()),
            });
        }
        exported.push(value);
    }

    let secrets = if options.include_passwords {
        let passphrase = options.passphrase.as_deref().unwrap_or("").trim();
        Some(encrypt_secrets(&secrets, passphrase)?)
    } else {
        None
    };

    let file = ConnectionFile {
        format: String::from(CONNECTION_FILE_FORMAT),
        version: CONNECTION_FILE_VERSION,
        profiles: exported,
        secrets,
    };
    Ok(serde_json::to_string_pretty(&file)?)
}

/// 解析连接文件文本。`passphrase` 在文件包含加密密码时才需要。
pub fn import_connections(text: &str, passphrase: Option<&str>) -> Result<ConnectionImport> {
    let file: ConnectionFile = serde_json::from_str(text)
        .map_err(|e| TesseraError::Import(format!("连接文件格式无效: {e}")))?;
    if file.format != CONNECTION_FILE_FORMAT {
        return Err(TesseraError::Import(String::from(
            "不是有效的 Tessera 连接文件",
        )));
    }
    if file.version == 0 || file.version > CONNECTION_FILE_VERSION {
        return Err(TesseraError::Import(format!(
            "不支持的连接文件版本: {}",
            file.version
        )));
    }
    if file.profiles.is_empty() {
        return Err(TesseraError::Import(String::from("连接文件里没有连接")));
    }

    let passphrase = passphrase.map(str::trim).filter(|value| !value.is_empty());
    let secrets = match (&file.secrets, passphrase) {
        (Some(_), None) => {
            return Ok(ConnectionImport {
                needs_passphrase: true,
                ..Default::default()
            });
        }
        (Some(encrypted), Some(passphrase)) => Some(decrypt_secrets(encrypted, passphrase)?),
        (None, _) => None,
    };

    let mut result = ConnectionImport::default();
    for (index, value) in file.profiles.iter().enumerate() {
        let raw_name = value
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        let name = if raw_name.is_empty() {
            "未命名连接"
        } else {
            raw_name
        };
        let driver = value
            .get("driver")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_ascii_lowercase();
        if !SUPPORTED_DRIVERS.contains(&driver.as_str()) {
            let label = if driver.is_empty() {
                String::from("未知类型")
            } else {
                driver.to_ascii_uppercase()
            };
            result.skipped.push(ConnectionSkipped {
                name: name.to_string(),
                conn_type: label.clone(),
                reason: format!("暂不支持 {label} 连接"),
            });
            continue;
        }

        let Some(object) = value.as_object() else {
            result.skipped.push(ConnectionSkipped {
                name: name.to_string(),
                conn_type: driver.to_ascii_uppercase(),
                reason: String::from("连接配置格式无效"),
            });
            continue;
        };
        let mut map = object.clone();
        // 导入必须分配新 id：沿用文件里的 id 会覆盖本机已有连接。
        map.insert(String::from("id"), Value::String(crate::profile::new_id()));
        map.insert(String::from("password_obf"), Value::String(String::new()));
        map.insert(
            String::from("ssh_password_obf"),
            Value::String(String::new()),
        );
        map.insert(
            String::from("ssh_passphrase_obf"),
            Value::String(String::new()),
        );
        let mut profile: ConnectionProfile = match serde_json::from_value(Value::Object(map)) {
            Ok(profile) => profile,
            Err(error) => {
                result.skipped.push(ConnectionSkipped {
                    name: name.to_string(),
                    conn_type: driver.to_ascii_uppercase(),
                    reason: format!("配置格式无效: {error}"),
                });
                continue;
            }
        };
        profile.normalize_auth();

        let has_password = value
            .get("has_password")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let has_ssh_password = value
            .get("has_ssh_password")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let has_ssh_passphrase = value
            .get("has_ssh_passphrase")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        let secret = secrets.as_ref().and_then(|entries| entries.get(index));
        let mut missing: Vec<&str> = Vec::new();
        if let Some(secret) = secret {
            if let Some(password) = secret.password.as_deref().filter(|v| !v.is_empty()) {
                profile.set_password(password);
            } else if has_password {
                missing.push("密码");
            }
            if let Some(password) = secret.ssh_password.as_deref().filter(|v| !v.is_empty()) {
                profile.set_ssh_password(password);
            } else if has_ssh_password {
                missing.push("SSH 密码");
            }
            if let Some(passphrase) = secret.ssh_passphrase.as_deref().filter(|v| !v.is_empty()) {
                profile.set_ssh_passphrase(passphrase);
            } else if has_ssh_passphrase {
                missing.push("SSH 口令");
            }
        } else {
            if has_password {
                missing.push("密码");
            }
            if has_ssh_password {
                missing.push("SSH 密码");
            }
            if has_ssh_passphrase {
                missing.push("SSH 口令");
            }
        }
        if !missing.is_empty() {
            result.warnings.push(format!(
                "连接「{}」的{}未包含在文件中，已留空，请重新输入",
                profile.name,
                missing.join(" / ")
            ));
        }
        result.profiles.push(profile);
    }
    Ok(result)
}

fn encrypt_secrets(entries: &[SecretEntry], passphrase: &str) -> Result<EncryptedSecrets> {
    let plaintext = serde_json::to_vec(entries)?;
    let mut salt = [0u8; SALT_LEN];
    let mut nonce = [0u8; NONCE_LEN];
    getrandom::getrandom(&mut salt)
        .map_err(|e| TesseraError::Import(format!("生成随机盐值失败: {e}")))?;
    getrandom::getrandom(&mut nonce)
        .map_err(|e| TesseraError::Import(format!("生成随机数失败: {e}")))?;
    let key = derive_key(passphrase, &salt, PBKDF2_ITERATIONS);
    let cipher = Aes256Gcm::new_from_slice(&key)
        .map_err(|_| TesseraError::Import(String::from("初始化加密器失败")))?;
    let data = cipher
        .encrypt(Nonce::from_slice(&nonce), plaintext.as_ref())
        .map_err(|_| TesseraError::Import(String::from("加密连接密码失败")))?;
    Ok(EncryptedSecrets {
        algorithm: String::from("aes-256-gcm"),
        kdf: String::from("pbkdf2-sha256"),
        iterations: PBKDF2_ITERATIONS,
        salt: hex::encode(salt),
        nonce: hex::encode(nonce),
        data: hex::encode(data),
    })
}

fn decrypt_secrets(encrypted: &EncryptedSecrets, passphrase: &str) -> Result<Vec<SecretEntry>> {
    if encrypted.algorithm != "aes-256-gcm" || encrypted.kdf != "pbkdf2-sha256" {
        return Err(TesseraError::Import(format!(
            "不支持的密码加密方式: {} / {}",
            encrypted.algorithm, encrypted.kdf
        )));
    }
    if encrypted.iterations == 0 || encrypted.iterations > 10_000_000 {
        return Err(TesseraError::Import(String::from(
            "连接文件的密钥派生参数无效",
        )));
    }
    let salt = hex::decode(&encrypted.salt)
        .map_err(|_| TesseraError::Import(String::from("连接文件的盐值无效")))?;
    let nonce = hex::decode(&encrypted.nonce)
        .map_err(|_| TesseraError::Import(String::from("连接文件的随机数无效")))?;
    let data = hex::decode(&encrypted.data)
        .map_err(|_| TesseraError::Import(String::from("连接文件的加密数据无效")))?;
    if salt.len() != SALT_LEN || nonce.len() != NONCE_LEN || data.is_empty() {
        return Err(TesseraError::Import(String::from("连接文件的加密数据无效")));
    }
    let key = derive_key(passphrase, &salt, encrypted.iterations);
    let cipher = Aes256Gcm::new_from_slice(&key)
        .map_err(|_| TesseraError::Import(String::from("初始化解密器失败")))?;
    let plain = cipher
        .decrypt(Nonce::from_slice(&nonce), data.as_ref())
        .map_err(|_| TesseraError::Import(String::from("口令错误，无法解密连接密码")))?;
    serde_json::from_slice(&plain)
        .map_err(|e| TesseraError::Import(format!("连接密码数据损坏: {e}")))
}

fn derive_key(passphrase: &str, salt: &[u8], iterations: u32) -> [u8; KEY_LEN] {
    let mut key = [0u8; KEY_LEN];
    pbkdf2::pbkdf2_hmac::<sha2::Sha256>(passphrase.as_bytes(), salt, iterations, &mut key);
    key
}

fn non_empty(value: String) -> Option<String> {
    if value.is_empty() {
        None
    } else {
        Some(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_profiles() -> Vec<ConnectionProfile> {
        let mut mysql = ConnectionProfile::new("mysql", "测试 MySQL");
        mysql.host = String::from("192.0.2.10");
        mysql.user = String::from("demo_user");
        mysql.database = String::from("app");
        mysql.set_password("demo-pass");
        mysql.group = String::from("公司/测试");
        mysql.color = String::from("#336699");

        let mut pg = ConnectionProfile::new("postgres", "带 SSH 的 PG");
        pg.host = String::from("db.internal");
        pg.database = String::from("prod");
        pg.use_ssh = true;
        pg.ssh_host = String::from("jump.example.com");
        pg.ssh_user = String::from("ops");
        pg.ssh_auth = String::from("password");
        pg.set_ssh_password("ssh-pass");
        pg.set_ssh_passphrase("key-pass");

        vec![mysql, pg]
    }

    #[test]
    fn export_without_passwords_omits_secrets() {
        let text = export_connections(&sample_profiles(), &ConnectionExportOptions::default())
            .expect("export");
        assert!(!text.contains("demo-pass"));
        assert!(!text.contains("ssh-pass"));
        assert!(!text.contains("key-pass"));
        assert!(!text.contains("password_obf"));

        let imported = import_connections(&text, None).expect("import");
        assert!(!imported.needs_passphrase);
        assert_eq!(imported.profiles.len(), 2);
        assert!(imported.profiles[0].password().is_empty());
        assert_eq!(imported.profiles[0].group, "公司/测试");
        assert_eq!(imported.profiles[0].color, "#336699");
        assert_eq!(imported.profiles[1].ssh_host, "jump.example.com");
        assert_eq!(imported.warnings.len(), 2);
    }

    #[test]
    fn export_and_import_with_passphrase_restores_secrets() {
        let options = ConnectionExportOptions {
            include_passwords: true,
            passphrase: Some(String::from("file-passphrase")),
        };
        let text = export_connections(&sample_profiles(), &options).expect("export");
        assert!(!text.contains("demo-pass"));
        assert!(!text.contains("ssh-pass"));
        assert!(!text.contains("key-pass"));

        // 没给口令：不报错，但明确要求补口令。
        let pending = import_connections(&text, None).expect("import");
        assert!(pending.needs_passphrase);
        assert!(pending.profiles.is_empty());

        let imported = import_connections(&text, Some("file-passphrase")).expect("import");
        assert_eq!(imported.profiles.len(), 2);
        assert!(imported.warnings.is_empty());
        assert_eq!(imported.profiles[0].password(), "demo-pass");
        assert_eq!(imported.profiles[1].ssh_password(), "ssh-pass");
        assert_eq!(imported.profiles[1].ssh_passphrase(), "key-pass");
        // 每次导入都分配新 id，避免覆盖本机已有连接。
        assert_ne!(imported.profiles[0].id, sample_profiles()[0].id);
        assert_ne!(imported.profiles[0].id, imported.profiles[1].id);
    }

    #[test]
    fn wrong_passphrase_is_rejected() {
        let options = ConnectionExportOptions {
            include_passwords: true,
            passphrase: Some(String::from("right")),
        };
        let text = export_connections(&sample_profiles(), &options).expect("export");
        let error = import_connections(&text, Some("wrong")).unwrap_err();
        assert!(error.to_string().contains("口令错误"));
    }

    #[test]
    fn export_requires_passphrase_when_including_passwords() {
        let options = ConnectionExportOptions {
            include_passwords: true,
            passphrase: None,
        };
        assert!(export_connections(&sample_profiles(), &options).is_err());
    }

    #[test]
    fn rejects_foreign_or_malformed_files() {
        assert!(import_connections("{\"format\":\"other\"}", None).is_err());
        assert!(import_connections("not json", None).is_err());
        assert!(import_connections(
            r#"{"format":"tessera-connections","version":1,"profiles":[]}"#,
            None
        )
        .is_err());
    }

    #[test]
    fn unsupported_driver_is_skipped_with_reason() {
        let text = r#"{
          "format": "tessera-connections",
          "version": 1,
          "profiles": [
            {"name": "MySQL", "driver": "mysql", "host": "h", "port": 3306, "user": "u", "database": "d"},
            {"name": "Oracle", "driver": "oracle", "host": "h", "port": 1521}
          ]
        }"#;
        let imported = import_connections(text, None).expect("import");
        assert_eq!(imported.profiles.len(), 1);
        assert_eq!(imported.skipped.len(), 1);
        assert_eq!(imported.skipped[0].name, "Oracle");
        assert_eq!(imported.skipped[0].conn_type, "ORACLE");
        assert!(imported.skipped[0].reason.contains("ORACLE"));
    }
}
