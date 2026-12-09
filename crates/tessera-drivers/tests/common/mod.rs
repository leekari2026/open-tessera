//! 真实数据库测试的公共连接参数与「跳过」语义。
//!
//! 端口 / 账号只在这里声明，测试文件不再各写一份：
//!
//! | 驱动 | 地址 | 账号 | 库 |
//! |---|---|---|---|
//! | MySQL | 127.0.0.1:13306 | root / tessera | shop |
//! | PostgreSQL | 127.0.0.1:15432 | postgres / tessera | shop |
//! | ClickHouse | 127.0.0.1:18123 | tessera / tessera | shop |
//! | ClickHouse（大结果） | 127.0.0.1:18124 | default / demo-pass-ch | demo_db |
//! | ClickHouse（DDL） | 127.0.0.1:18125 | demo_user / demo-pass-ch | demo_db |
//! | Redis | 127.0.0.1:16380 | 无密码 | 0 |
//! | MongoDB | 127.0.0.1:17017 | tessera / tessera（admin） | shop |
//!
//! 对应的容器见 `scripts/dev-databases.compose.yml`。
//!
//! 连不上时默认打印一行 `skipped: <原因>` 并让调用方 `return`，
//! 汇总里仍然显示 ok——但输出里能看见跳过，不再假装跑过。
//! 设置 `TESSERA_REQUIRE_TEST_DBS=1` 后改为 panic，CI 用它保证不假绿。
//! 各驱动仍可用 `TESSERA_TEST_MYSQL=0` 这类变量显式关闭。

#![allow(dead_code)]

use std::time::{Duration, Instant};

use tessera_core::{Connection, ConnectionProfile, SessionEvent, SessionHandle};

/// 要求测试库必须可用；缺少时失败而不是跳过。
pub const REQUIRE_ENV: &str = "TESSERA_REQUIRE_TEST_DBS";

fn required() -> bool {
    std::env::var(REQUIRE_ENV).as_deref() == Ok("1")
}

/// 显式关闭某个驱动的测试。
fn disabled(name: &str) -> bool {
    std::env::var(name).as_deref() == Ok("0")
}

fn env_or(name: &str, default: &str) -> String {
    match std::env::var(name) {
        Ok(value) if !value.trim().is_empty() => value,
        _ => String::from(default),
    }
}

fn env_port(name: &str, default: u16) -> u16 {
    std::env::var(name)
        .ok()
        .and_then(|value| value.trim().parse().ok())
        .unwrap_or(default)
}

/// 记录一次跳过；`TESSERA_REQUIRE_TEST_DBS=1` 时直接失败。
///
/// 直接写 `stderr` 句柄而不是 `eprintln!`：libtest 默认会捕获
/// `print!` / `eprintln!` 的输出，只有失败时才显示，跳过行会被吞掉。
/// 写句柄能绕过捕获，所以普通 `cargo test` 输出里就能看到
/// `skipped: ...`，不会再把「没跑」看成「跑过了」。
pub fn skip(reason: impl AsRef<str>) -> bool {
    use std::io::Write;

    let reason = reason.as_ref();
    if required() {
        panic!("测试库不可用：{reason}（{REQUIRE_ENV}=1）");
    }
    let mut stderr = std::io::stderr();
    let _ = writeln!(stderr, "skipped: {reason}");
    let _ = stderr.flush();
    false
}

// 连接参数集中在一处声明，调用方只传差异；参数多是有意的。
#[allow(clippy::too_many_arguments)]
fn profile(
    driver: &str,
    disable_var: &str,
    host_var: &str,
    port_var: &str,
    default_port: u16,
    user: &str,
    password: &str,
    database: &str,
    auth: &str,
) -> Option<ConnectionProfile> {
    if disabled(disable_var) {
        skip(format!("{disable_var}=0"));
        return None;
    }
    let name = format!("test-{driver}");
    let mut profile = ConnectionProfile::new(driver, &name);
    profile.host = env_or(host_var, "127.0.0.1");
    profile.port = env_port(port_var, default_port);
    profile.user = String::from(user);
    if !password.is_empty() {
        profile.set_password(password);
    }
    profile.database = String::from(database);
    profile.auth = String::from(auth);
    Some(profile)
}

/// MySQL 测试库。`database=None` 表示连接时不指定库。
pub fn mysql(database: Option<&str>) -> Option<ConnectionProfile> {
    let mut profile = profile(
        "mysql",
        "TESSERA_TEST_MYSQL",
        "TESSERA_TEST_MYSQL_HOST",
        "TESSERA_TEST_MYSQL_PORT",
        13306,
        &env_or("TESSERA_TEST_MYSQL_USER", "root"),
        &env_or("TESSERA_TEST_MYSQL_PASSWORD", "tessera"),
        "",
        "",
    )?;
    if let Some(database) = database {
        profile.database = String::from(database);
    }
    Some(profile)
}

/// PostgreSQL 测试库（默认库 shop，用户 postgres）。
pub fn postgres(database: Option<&str>) -> Option<ConnectionProfile> {
    let mut profile = profile(
        "postgres",
        "TESSERA_TEST_POSTGRES",
        "TESSERA_TEST_POSTGRES_HOST",
        "TESSERA_TEST_POSTGRES_PORT",
        15432,
        &env_or("TESSERA_TEST_POSTGRES_USER", "postgres"),
        &env_or("TESSERA_TEST_POSTGRES_PASSWORD", "tessera"),
        "",
        "",
    )?;
    profile.database = String::from(database.unwrap_or("shop"));
    Some(profile)
}

/// ClickHouse 测试库：按用例需要的端口/账号取。
///
/// - `disable_var`：`TESSERA_TEST_CLICKHOUSE` / `TESSERA_TEST_CLICKHOUSE_BIG`
/// - 端口可用 `TESSERA_TEST_CLICKHOUSE_PORT` / `_BIG_PORT` / `_DDL_PORT` 覆盖。
pub fn clickhouse(
    disable_var: &str,
    port_var: &str,
    default_port: u16,
    user: &str,
    password: &str,
    database: &str,
) -> Option<ConnectionProfile> {
    profile(
        "clickhouse",
        disable_var,
        "TESSERA_TEST_CLICKHOUSE_HOST",
        port_var,
        default_port,
        user,
        password,
        database,
        "",
    )
}

pub fn clickhouse_main() -> Option<ConnectionProfile> {
    clickhouse(
        "TESSERA_TEST_CLICKHOUSE",
        "TESSERA_TEST_CLICKHOUSE_PORT",
        18123,
        "tessera",
        "tessera",
        "shop",
    )
}

pub fn clickhouse_big() -> Option<ConnectionProfile> {
    clickhouse(
        "TESSERA_TEST_CLICKHOUSE_BIG",
        "TESSERA_TEST_CLICKHOUSE_BIG_PORT",
        18124,
        "default",
        "demo-pass-ch",
        "demo_db",
    )
}

pub fn clickhouse_ddl() -> Option<ConnectionProfile> {
    clickhouse(
        "TESSERA_TEST_CLICKHOUSE",
        "TESSERA_TEST_CLICKHOUSE_DDL_PORT",
        18125,
        "demo_user",
        "demo-pass-ch",
        "demo_db",
    )
}

/// Redis 测试库。默认无密码；本地容器设了密码时用
/// `TESSERA_TEST_REDIS_PASSWORD` 覆盖。
pub fn redis() -> Option<ConnectionProfile> {
    let password = env_or("TESSERA_TEST_REDIS_PASSWORD", "");
    let auth = if password.is_empty() { "none" } else { "password" };
    profile(
        "redis",
        "TESSERA_TEST_REDIS",
        "TESSERA_TEST_REDIS_HOST",
        "TESSERA_TEST_REDIS_PORT",
        16380,
        "",
        &password,
        "0",
        auth,
    )
}

/// Redis TLS 测试实例（compose 的 `redis-tls`，端口 16381）。
///
/// 自签 CA 在 `scripts/redis-tls/ca.crt`；用 `CARGO_MANIFEST_DIR` 拼绝对路径，
/// 不依赖测试进程的工作目录。
pub fn redis_tls() -> Option<ConnectionProfile> {
    let mut profile = profile(
        "redis",
        "TESSERA_TEST_REDIS_TLS",
        "TESSERA_TEST_REDIS_TLS_HOST",
        "TESSERA_TEST_REDIS_TLS_PORT",
        16381,
        "",
        "",
        "0",
        "none",
    )?;
    profile.ssl_mode = String::from("verify_ca");
    profile.ssl_ca = env_or(
        "TESSERA_TEST_REDIS_TLS_CA",
        &format!(
            "{}/../../scripts/redis-tls/ca.crt",
            env!("CARGO_MANIFEST_DIR")
        ),
    );
    Some(profile)
}

/// MongoDB 测试库；认证库固定 admin（compose 里的 root 用户）。
pub fn mongodb(database: &str) -> Option<ConnectionProfile> {
    let mut profile = profile(
        "mongodb",
        "TESSERA_TEST_MONGO",
        "TESSERA_TEST_MONGO_HOST",
        "TESSERA_TEST_MONGO_PORT",
        17017,
        &env_or("TESSERA_TEST_MONGO_USER", "tessera"),
        &env_or("TESSERA_TEST_MONGO_PASSWORD", "tessera"),
        database,
        "scram-sha-256",
    )?;
    profile
        .options
        .insert(String::from("mongo.authSource"), String::from("admin"));
    Some(profile)
}

/// 建立连接并 ping 一次；失败时按跳过/失败规则处理。
pub fn connect(profile: &ConnectionProfile) -> Option<Box<dyn Connection>> {
    let mut connection = match tessera_drivers::default_registry().connect(profile) {
        Ok(connection) => connection,
        Err(error) => {
            skip(format!("{} 连接失败：{error}", profile.driver));
            return None;
        }
    };
    if let Err(error) = connection.ping() {
        skip(format!("{} ping 失败：{error}", profile.driver));
        return None;
    }
    Some(connection)
}

/// 启动会话线程并等到 Connected；失败时按跳过/失败规则处理。
pub fn session(profile: ConnectionProfile) -> Option<SessionHandle> {
    let handle = SessionHandle::spawn(profile, tessera_drivers::default_registry);
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            skip("会话连接超时");
            return None;
        }
        match handle.recv_timeout(remaining) {
            Some(SessionEvent::Connected) => return Some(handle),
            Some(SessionEvent::ConnectFailed(error)) => {
                skip(format!("会话连接失败：{error}"));
                return None;
            }
            Some(_) => {}
            None => {
                skip("会话连接超时");
                return None;
            }
        }
    }
}
