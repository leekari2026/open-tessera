use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use tessera_secret::Slot;

use crate::secret;

/// 一条连接配置。
#[derive(Debug, Clone, Serialize, Deserialize)]

pub struct ConnectionProfile {
    pub id: String,
    pub name: String,
    /// 驱动名：sqlite / mysql / postgres。
    pub driver: String,
    pub host: String,
    pub port: u16,
    /// 认证方式（对应「验证」下拉）：空表示驱动默认。
    /// Redis/MongoDB 用 `none` / `password` / `acl` 等，SQL 驱动留空。
    #[serde(default)]
    pub auth: String,
    pub user: String,
    /// 密码密文/引用：Windows 是 `dpapi:<hex>`，macOS 是 `keychain:<account>`，
    /// Linux 是 `secret-service:<account>`；历史配置可能是 XOR 十六进制。
    pub password_obf: String,
    /// sqlite 存放文件路径；其余驱动为数据库名。
    pub database: String,
    #[serde(default)]
    pub options: BTreeMap<String, String>,
    /// 只读模式：拒绝任何写操作（INSERT / UPDATE / DELETE / DDL）。
    ///
    /// 用于连生产库时防手滑。在会话层拦截，不依赖数据库自身的权限。
    #[serde(default)]
    pub read_only: bool,
    /// 是否自动提交。`false` 时每条语句后不自动提交，由用户显式 COMMIT。
    #[serde(default = "default_true")]
    pub autocommit: bool,
    /// SSH 隧道（连接对话框的 SSH 页签）。
    #[serde(default)]
    pub use_ssh: bool,
    #[serde(default)]
    pub ssh_host: String,
    #[serde(default)]
    pub ssh_port: u16,
    #[serde(default)]
    pub ssh_user: String,
    /// password / publickey / password_publickey
    #[serde(default)]
    pub ssh_auth: String,
    #[serde(default)]
    pub ssh_key_path: String,
    #[serde(default)]
    pub ssh_password_obf: String,
    #[serde(default)]
    pub ssh_passphrase_obf: String,
    /// 不勾选时口令只用于本次连接。
    #[serde(default = "default_true")]
    pub ssh_save_passphrase: bool,
    /// SSL/TLS（连接对话框的 SSL 页签）。
    /// disable / preferred / require / verify_ca / verify_identity
    #[serde(default)]
    pub ssl_mode: String,
    /// CA 证书路径（PEM 或 DER，取决于驱动）。
    #[serde(default)]
    pub ssl_ca: String,
    /// 客户端证书路径。
    #[serde(default)]
    pub ssl_cert: String,
    /// 客户端私钥路径。
    #[serde(default)]
    pub ssl_key: String,
    /// SSL 加密套件；当前驱动只记录，不参与握手。
    #[serde(default)]
    pub ssl_cipher: String,
    /// SSL 证书吊销列表路径；当前驱动只记录，不参与校验。
    #[serde(default)]
    pub ssl_crl: String,
    /// HTTP 隧道（连接对话框的 HTTP 页签）：把请求交给服务端的 `ntunnel_*.php`。
    #[serde(default)]
    pub use_http: bool,
    /// 隧道脚本 URL，例如 `https://example.com/ntunnel_mysql.php`。
    #[serde(default)]
    pub http_url: String,
    /// 隧道要求 `q[]` 走 base64，勾选后把请求体先落临时文件再发送。
    #[serde(default)]
    pub http_cache: bool,
    /// 连接类型：`dev`（开发）/ `test`（测试）/ `prod`（生产）。
    ///
    /// 类型决定连接在界面上的颜色；生产连接的危险语句确认始终开启。
    #[serde(default = "default_connection_type")]
    pub connection_type: String,
    /// 自定义颜色（`#rrggbb`）；留空时按连接类型取默认色。
    #[serde(default)]
    pub color: String,
    /// 连接成功后执行的初始化 SQL（多条语句用分号分隔），自动重连后重新执行。
    #[serde(default)]
    pub bootstrap_sql: String,
    /// 连接分组，用 `/` 分隔多级（`公司/生产`）。
    #[serde(default)]
    pub group: String,
    /// 对象过滤：隐藏的表 / 视图（`命名空间\u0000对象名`）。
    #[serde(default)]
    pub hidden_objects: Vec<String>,
    /// 空闲保活间隔（秒）；0 表示关闭。
    #[serde(default = "default_keepalive")]
    pub keepalive_sec: u64,
    /// 自动重连次数；0 表示不自动重连。
    #[serde(default = "default_reconnect_attempts")]
    pub reconnect_attempts: u32,
    /// 初始化 SQL 某条失败时继续连接。
    #[serde(default)]
    pub bootstrap_ignore_errors: bool,
    /// 事务隔离级别（空 = 驱动默认）。
    #[serde(default)]
    pub transaction_isolation: String,
    /// 按连接覆盖的设置。
    #[serde(default)]
    pub overrides: ConnectionOverrides,
}

/// 按连接覆盖的设置；`None` 表示沿用全局设置。
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionOverrides {
    #[serde(default)]
    pub row_limit: Option<usize>,
    /// `commit` / `manual` / `rollback`。
    #[serde(default)]
    pub commit_mode: Option<String>,
    /// `ask` / `stop` / `stopCommit` / `ignore`。
    #[serde(default)]
    pub error_handling: Option<String>,
    #[serde(default)]
    pub statement_timeout_sec: Option<u32>,
}

fn default_keepalive() -> u64 {
    60
}

fn default_reconnect_attempts() -> u32 {
    6
}

fn default_true() -> bool {
    true
}

fn default_connection_type() -> String {
    String::from("dev")
}

/// 连接类型的合法取值。显示名称与颜色由界面层决定。
pub const CONNECTION_TYPES: [&str; 3] = ["dev", "test", "prod"];

/// `#rrggbb` 形式的颜色才有效。
pub fn parse_hex_color(value: &str) -> Option<&str> {
    let value = value.trim();
    let digits = value.strip_prefix('#')?;
    if digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(value)
    } else {
        None
    }
}

impl ConnectionProfile {
    pub fn new(driver: &str, name: &str) -> Self {
        let (port, database) = match driver {
            "mysql" => (3306u16, String::new()),
            "postgres" => (5432, String::from("postgres")),
            "clickhouse" => (8123, String::from("default")),
            "redis" => (6379, String::new()),
            "mongodb" => (27017, String::new()),
            _ => (0, String::new()),
        };
        Self {
            id: new_id(),
            name: name.to_string(),
            driver: driver.to_string(),
            host: if driver == "sqlite" {
                String::new()
            } else {
                "127.0.0.1".to_string()
            },
            port,
            auth: String::new(),
            user: String::new(),
            password_obf: String::new(),
            database,
            options: BTreeMap::new(),
            use_ssh: false,
            ssh_host: String::new(),
            ssh_port: 22,
            ssh_user: String::new(),
            ssh_auth: String::from("password"),
            ssh_key_path: String::new(),
            ssh_password_obf: String::new(),
            ssh_passphrase_obf: String::new(),
            ssh_save_passphrase: true,
            ssl_mode: String::new(),
            ssl_ca: String::new(),
            ssl_cert: String::new(),
            ssl_key: String::new(),
            ssl_cipher: String::new(),
            ssl_crl: String::new(),
            use_http: false,
            http_url: String::new(),
            http_cache: false,
            read_only: false,
            autocommit: true,
            connection_type: default_connection_type(),
            color: String::new(),
            bootstrap_sql: String::new(),
            group: String::new(),
            hidden_objects: Vec::new(),
            keepalive_sec: default_keepalive(),
            reconnect_attempts: default_reconnect_attempts(),
            bootstrap_ignore_errors: false,
            transaction_isolation: String::new(),
            overrides: ConnectionOverrides::default(),
        }
    }

    /// 归一化后的 SSL 模式；空值按 `disable` 处理。
    pub fn ssl_mode(&self) -> SslMode {
        SslMode::parse(&self.ssl_mode)
    }

    pub fn set_ssh_password(&mut self, password: &str) {
        // 密钥环不可用时返回 None：不保存密码，绝不退回 XOR 明文可读的混淆。
        self.ssh_password_obf =
            tessera_secret::protect(&self.id, Slot::SshPassword, password).unwrap_or_default();
    }

    pub fn ssh_password(&self) -> String {
        self.read_secret(Slot::SshPassword, &self.ssh_password_obf)
    }

    pub fn set_ssh_passphrase(&mut self, passphrase: &str) {
        self.ssh_passphrase_obf =
            tessera_secret::protect(&self.id, Slot::SshPassphrase, passphrase).unwrap_or_default();
    }

    pub fn ssh_passphrase(&self) -> String {
        self.read_secret(Slot::SshPassphrase, &self.ssh_passphrase_obf)
    }

    pub fn has_ssh_password(&self) -> bool {
        !self.ssh_password_obf.is_empty()
    }

    pub fn has_ssh_passphrase(&self) -> bool {
        !self.ssh_passphrase_obf.is_empty()
    }

    /// 主密码：优先系统密钥存储；不可用时不保存。
    pub fn set_password(&mut self, password: &str) {
        self.password_obf =
            tessera_secret::protect(&self.id, Slot::Password, password).unwrap_or_default();
    }

    pub fn password(&self) -> String {
        self.read_secret(Slot::Password, &self.password_obf)
    }

    /// 清空主密码，并把密钥环里的条目一起删掉。
    pub fn clear_password(&mut self) {
        self.password_obf.clear();
        tessera_secret::forget_slot(&self.id, Slot::Password);
    }

    pub fn clear_ssh_password(&mut self) {
        self.ssh_password_obf.clear();
        tessera_secret::forget_slot(&self.id, Slot::SshPassword);
    }

    pub fn clear_ssh_passphrase(&mut self) {
        self.ssh_passphrase_obf.clear();
        tessera_secret::forget_slot(&self.id, Slot::SshPassphrase);
    }

    /// 读一个槽位：新格式按引用取；旧 XOR 格式就地解码；引用失效时当作没有密码。
    fn read_secret(&self, slot: Slot, stored: &str) -> String {
        if stored.is_empty() {
            return String::new();
        }
        if let Some(plain) = tessera_secret::unprotect(&self.id, slot, stored) {
            return plain;
        }
        if secret::is_protected(stored) {
            // 例如提前在钥匙串里删掉了条目，或配置来自另一台机器：
            // 返回空串让连接以「没有密码」失败，而不是拿一串乱码去认证。
            return String::new();
        }
        secret::xor_deobfuscate(stored)
    }

    /// 是否是旧格式（XOR 混淆）且非空。
    pub fn has_legacy_password(&self) -> bool {
        !self.password_obf.is_empty() && !secret::is_protected(&self.password_obf)
    }

    /// 补齐旧配置缺失的 `auth`。
    ///
    /// `auth` 是后加的字段：在此之前保存的 Redis / MongoDB 连接没有它，但可能已经
    /// 存了用户名和密码。这时不能按「验证=None」处理，否则凭据会被静默丢弃。
    pub fn normalize_auth(&mut self) {
        if !self.auth.trim().is_empty() {
            return;
        }
        match self.driver.as_str() {
            "redis" => {
                self.auth = if !self.user.trim().is_empty() {
                    String::from("acl")
                } else if !self.password_obf.is_empty() {
                    String::from("password")
                } else {
                    String::from("none")
                };
            }
            "mongodb" => {
                self.auth = if !self.user.trim().is_empty() || !self.password_obf.is_empty() {
                    String::from("scram_sha_256")
                } else {
                    String::from("none")
                };
            }
            "clickhouse" => {
                // ClickHouse 的 auth 表示协议，旧配置可能只写了 options 里的 ssl=true。
                let https = self
                    .options
                    .get("ssl")
                    .map(|value| {
                        value.eq_ignore_ascii_case("true") || value.eq_ignore_ascii_case("1")
                    })
                    .unwrap_or(false);
                self.auth = if https {
                    String::from("https")
                } else {
                    String::from("http")
                };
            }
            _ => {}
        }
    }
}

/// SSL/TLS 模式，对应 libmysqlclient / libpq 的 `ssl-mode` 语义。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SslMode {
    Disable,
    Prefer,
    Require,
    VerifyCa,
    VerifyIdentity,
}

impl SslMode {
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "preferred" | "prefer" => Self::Prefer,
            "required" | "require" => Self::Require,
            "verify_ca" | "verify-ca" => Self::VerifyCa,
            "verify_identity" | "verify-identity" => Self::VerifyIdentity,
            _ => Self::Disable,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Disable => "disable",
            Self::Prefer => "preferred",
            Self::Require => "require",
            Self::VerifyCa => "verify_ca",
            Self::VerifyIdentity => "verify_identity",
        }
    }

    /// 是否要求先尝试 TLS 握手。
    pub fn uses_tls(self) -> bool {
        !matches!(self, Self::Disable)
    }

    /// 是否校验服务器证书链（CA）。
    pub fn verifies_certificate(self) -> bool {
        matches!(self, Self::VerifyCa | Self::VerifyIdentity)
    }

    /// 是否校验证书里的主机名。
    pub fn verifies_hostname(self) -> bool {
        matches!(self, Self::VerifyIdentity)
    }
}

/// 生成一个足够唯一的本地 id（不引入 uuid 依赖）。
pub fn new_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{nanos:x}{seq:04x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_roundtrip() {
        let mut p = ConnectionProfile::new("mysql", "test");
        p.set_password("p@ss w0rd 中文");
        assert_eq!(p.password(), "p@ss w0rd 中文");
        assert!(!p.password_obf.contains("p@ss"));
    }

    #[test]
    fn legacy_xor_is_still_readable() {
        let mut p = ConnectionProfile::new("mysql", "test");
        p.password_obf = secret::xor_obfuscate("legacy-pass");
        assert!(p.has_legacy_password());
        assert_eq!(p.password(), "legacy-pass");
    }

    #[test]
    fn new_profile_is_dev_connection_with_no_bootstrap() {
        let p = ConnectionProfile::new("postgres", "test");
        assert_eq!(p.connection_type, "dev");
        assert!(p.color.is_empty());
        assert!(p.bootstrap_sql.is_empty());
    }

    #[test]
    fn legacy_profile_without_new_fields_gets_defaults() {
        let legacy = r#"{
            "id": "1", "name": "old", "driver": "sqlite", "host": "", "port": 0,
            "user": "", "password_obf": "", "database": "demo.db"
        }"#;
        let p: ConnectionProfile = serde_json::from_str(legacy).expect("legacy profile parses");
        assert_eq!(p.connection_type, "dev");
        assert!(p.color.is_empty());
        assert!(p.bootstrap_sql.is_empty());
        assert!(p.autocommit);
    }

    #[test]
    fn hex_color_parsing() {
        assert_eq!(parse_hex_color("#a1b2c3"), Some("#a1b2c3"));
        assert_eq!(parse_hex_color("  #A1B2C3 "), Some("#A1B2C3"));
        assert_eq!(parse_hex_color("a1b2c3"), None);
        assert_eq!(parse_hex_color("#a1b2"), None);
        assert_eq!(parse_hex_color("#a1b2cg"), None);
        assert_eq!(parse_hex_color(""), None);
    }

    #[cfg(windows)]
    #[test]
    fn new_passwords_use_dpapi() {
        let mut p = ConnectionProfile::new("mysql", "test");
        p.set_password("secret");
        assert!(p.password_obf.starts_with("dpapi:"));
        assert!(!p.has_legacy_password());
    }
}