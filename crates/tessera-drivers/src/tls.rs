//! SSL/TLS 公共逻辑：把 `ConnectionProfile` 的 SSL 页签字段翻译成各驱动参数。
//!
//! 证书路径为空时使用系统根证书（MySQL 走 webpki-roots，PostgreSQL 走
//! 平台信任存储）。

use std::path::PathBuf;
use tessera_core::{ConnectionProfile, TesseraError, Result, SslMode};

/// 读取 CA / 客户端证书等文件，错误信息带上字段名便于定位。
pub fn read_file(path: &str, label: &str) -> Result<Vec<u8>> {
    std::fs::read(path).map_err(|e| TesseraError::Connection(format!("读取{label}失败：{e}")))
}

/// 拼接错误链：PostgreSQL 的 TLS 失败往往只显示 "error performing TLS handshake"，
/// 真正原因（证书过期、域名不匹配）在 source 里。
pub fn describe(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        text.push_str(&format!("（{cause}）"));
        source = cause.source();
    }
    text
}

/// 非空转 `PathBuf`。
pub fn path(value: &str) -> Option<PathBuf> {
    if value.trim().is_empty() {
        None
    } else {
        Some(PathBuf::from(value.trim()))
    }
}

/// MySQL 的 `SslOpts`。返回 `None` 表示不启用 TLS。
///
/// - preferred / require：加密但不校验证书
/// - verify_ca：校验证书链，跳过主机名
/// - verify_identity：同时校验主机名
#[cfg(feature = "mysql")]
pub fn mysql_ssl_opts(profile: &ConnectionProfile) -> Result<Option<mysql::SslOpts>> {
    let mode = profile.ssl_mode();
    if !mode.uses_tls() {
        return Ok(None);
    }
    let mut opts = mysql::SslOpts::default();
    if !mode.verifies_certificate() {
        opts = opts
            .with_danger_accept_invalid_certs(true)
            .with_danger_skip_domain_validation(true);
    } else if !mode.verifies_hostname() {
        opts = opts.with_danger_skip_domain_validation(true);
    }
    if let Some(ca) = path(&profile.ssl_ca) {
        opts = opts.with_root_cert_path(Some(ca));
    }
    if !profile.ssl_cert.trim().is_empty() || !profile.ssl_key.trim().is_empty() {
        if profile.ssl_cert.trim().is_empty() || profile.ssl_key.trim().is_empty() {
            return Err(TesseraError::Connection(String::from(
                "客户端证书和私钥必须同时填写",
            )));
        }
        opts = opts.with_client_identity(Some(mysql::ClientIdentity::new(
            PathBuf::from(profile.ssl_cert.trim()),
            PathBuf::from(profile.ssl_key.trim()),
        )));
    }
    Ok(Some(opts))
}

/// PostgreSQL 的 TLS 连接器。返回 `None` 表示明文连接。
#[cfg(feature = "postgres")]
pub fn postgres_tls(
    profile: &ConnectionProfile,
) -> Result<Option<postgres_native_tls::MakeTlsConnector>> {
    let mode = profile.ssl_mode();
    if !mode.uses_tls() {
        return Ok(None);
    }
    let mut builder = native_tls::TlsConnector::builder();
    if mode.verifies_certificate() {
        if let Some(ca) = path(&profile.ssl_ca) {
            let pem = read_file(&ca.to_string_lossy(), "CA 证书")?;
            let cert = native_tls::Certificate::from_pem(&pem)
                .map_err(|e| TesseraError::Connection(format!("解析 CA 证书失败：{e}")))?;
            builder.add_root_certificate(cert);
        }
        // native-tls 无法只关掉主机名校验，verify_ca 在这里等同 verify_identity。
    } else {
        builder.danger_accept_invalid_certs(true);
    }
    let has_cert = !profile.ssl_cert.trim().is_empty();
    let has_key = !profile.ssl_key.trim().is_empty();
    if has_cert || has_key {
        if !has_cert || !has_key {
            return Err(TesseraError::Connection(String::from(
                "客户端证书和私钥必须同时填写",
            )));
        }
        let cert = read_file(profile.ssl_cert.trim(), "客户端证书")?;
        let key = read_file(profile.ssl_key.trim(), "客户端私钥")?;
        let identity = native_tls::Identity::from_pkcs8(&cert, &key).map_err(|e| {
            TesseraError::Connection(format!("加载客户端证书失败（私钥需为 PKCS#8 PEM）：{e}"))
        })?;
        builder.identity(identity);
    }
    let connector = builder
        .build()
        .map_err(|e| TesseraError::Connection(format!("构建 TLS 连接器失败：{e}")))?;
    Ok(Some(postgres_native_tls::MakeTlsConnector::new(connector)))
}

/// PostgreSQL 的 sslmode；`prefer` 在服务端不支持时回退明文。
#[cfg(feature = "postgres")]
pub fn postgres_ssl_mode(mode: SslMode) -> postgres::config::SslMode {
    match mode {
        SslMode::Disable => postgres::config::SslMode::Disable,
        SslMode::Prefer => postgres::config::SslMode::Prefer,
        SslMode::Require | SslMode::VerifyCa | SslMode::VerifyIdentity => {
            postgres::config::SslMode::Require
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_parsing_is_lenient() {
        assert_eq!(SslMode::parse(""), SslMode::Disable);
        assert_eq!(SslMode::parse("PREFERRED"), SslMode::Prefer);
        assert_eq!(SslMode::parse("require"), SslMode::Require);
        assert_eq!(SslMode::parse("verify-ca"), SslMode::VerifyCa);
        assert_eq!(SslMode::parse("verify_identity"), SslMode::VerifyIdentity);
    }

    #[test]
    fn profile_defaults_to_disable() {
        let profile = ConnectionProfile::new("mysql", "t");
        assert_eq!(profile.ssl_mode(), SslMode::Disable);
        assert!(!profile.ssl_mode().uses_tls());
    }
}
