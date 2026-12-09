//! Redis 命令式驱动。
//!
//! 输入按 Redis 命令行解析（支持引号），例如：
//! `GET foo`、`HGETALL user:1`、`SCAN 0 MATCH user:* COUNT 100`。
//! 结果统一映射为结果集：标量一列；数组多行；HGETALL/CONFIG 这类成对返回两列。

use tessera_core::{
    AuthOption, Column, ColumnInfo, Connection, ConnectionForm, ConnectionProfile, Driver, FormField,
    FormFieldKey, TesseraError, QueryOptions, QueryResult, Result, TableInfo, TableKind, Value,
    SchemaCapabilities, SslMode,
};
use std::time::{Duration, Instant};

pub struct RedisDriver;

impl Driver for RedisDriver {
    fn name(&self) -> &'static str {
        "redis"
    }

    fn display_name(&self) -> &'static str {
        "Redis"
    }

    fn default_port(&self) -> u16 {
        6379
    }

    /// 常规页字段：主机 / 端口 / 验证。
    /// 用户名和密码始终声明在表单里，由「验证」决定是否显示——
    /// 选 None 时这两项不出现，而不是显示成可留空。
    fn connection_form(&self) -> ConnectionForm {
        ConnectionForm {
            auth_options: vec![
                AuthOption::new("none", "None", false, false),
                AuthOption::new("password", "密码", false, true),
                AuthOption::new("acl", "用户名 + 密码", true, true),
            ],
            default_auth: String::from("none"),
            fields: vec![
                FormField::new(FormFieldKey::Host, "主机", "localhost", true),
                FormField::new(FormFieldKey::Port, "端口", "", true),
                FormField::new(FormFieldKey::User, "用户名", "default", true),
                FormField::new(FormFieldKey::Password, "密码", "可留空", false),
            ],
            default_database: String::from("0"),
            note: String::from(
                "数据库编号在「数据库」页填写，留空为 0。
                 高级选项：redis.keyPattern 限定扫描模式（默认 *）；                 redis.keyStats=false 关闭键的类型 / TTL / 内存统计。",
            ),
        }
    }

    fn supports_editing(&self) -> bool {
        false
    }

    fn supports_table_browse(&self) -> bool {
        false
    }

    /// 命令式驱动：没有表结构，也不能导出成 SQL 脚本。
    fn schema_capabilities(&self) -> SchemaCapabilities {
        SchemaCapabilities {
            // Redis 的对象树列出的是键，界面按「键」展示。
            browse_keys: true,
            ..SchemaCapabilities::COMMAND
        }
    }

    fn supports_tls(&self) -> bool {
        true
    }

    fn connect(&self, profile: &ConnectionProfile) -> Result<Box<dyn Connection>> {
        let db = if profile.database.trim().is_empty() {
            String::from("0")
        } else {
            profile.database.trim().to_string()
        };
        let (user, password) = auth_parts(profile);
        let auth = if user.is_empty() && password.is_empty() {
            String::new()
        } else {
            format!("{}:{}@", uri_encode(&user), uri_encode(&password))
        };
        let (host, port, tunnel) = crate::ssh::prepare(profile)?;
        // SSL 页签的开关决定 rediss://；require 档不校验证书（#insecure），
        // verify_ca / verify_identity 用系统根证书或显式 CA。
        let mode = profile.ssl_mode();
        let scheme = if mode.uses_tls() { "rediss" } else { "redis" };
        let mut url = format!("{scheme}://{}{}:{}/{}", auth, host, port, db);
        let mut certificates: Option<redis::TlsCertificates> = None;
        if mode.uses_tls() {
            if !mode.verifies_certificate() {
                // redis-rs 用 URL 片段表示「加密但不校验证书」。
                url.push_str("#insecure");
            }
            let root_cert = match crate::tls::path(&profile.ssl_ca) {
                Some(ca) => Some(crate::tls::read_file(&ca.to_string_lossy(), "CA 证书")?),
                None => None,
            };
            let client_tls = match (
                crate::tls::path(&profile.ssl_cert),
                crate::tls::path(&profile.ssl_key),
            ) {
                (Some(cert), Some(key)) => Some(redis::ClientTlsConfig {
                    client_cert: crate::tls::read_file(&cert.to_string_lossy(), "客户端证书")?,
                    client_key: crate::tls::read_file(&key.to_string_lossy(), "客户端私钥")?,
                }),
                (None, None) => None,
                _ => {
                    return Err(TesseraError::Connection(String::from(
                        "客户端证书与私钥要同时提供",
                    )))
                }
            };
            if root_cert.is_some() || client_tls.is_some() {
                certificates = Some(redis::TlsCertificates {
                    client_tls,
                    root_cert,
                });
            }
        }
        let client = match certificates {
            // 带自定义证书时不能用 `Client::open`：它只认 URL，没法塞证书。
            Some(certificates) => redis::Client::build_with_tls(url.as_str(), certificates),
            None => redis::Client::open(url.as_str()),
        }
        .map_err(|e| TesseraError::Connection(e.to_string()))?;
        // redis-rs 的 TLS 握手是懒执行的，连到明文实例时 rustls 会一直等
        // 更多字节，`PING` 就永远不返回。把首次 `PING` 放到独立线程里并
        // 限时等待：成功拿回连接；超时或失败时按模式决定报错还是回退明文。
        // 超时线程留着也无害（进程退出时一并结束），不能阻塞界面。
        let tls_attempt: std::result::Result<Option<redis::Connection>, String> =
            if mode.uses_tls() {
                let (tx, rx) = std::sync::mpsc::channel();
                let probe_client = client.clone();
                std::thread::spawn(move || {
                    let result = (|| {
                        let mut conn = probe_client
                            .get_connection_with_timeout(Duration::from_secs(10))?;
                        let _: String = redis::cmd("PING").query(&mut conn)?;
                        Ok::<redis::Connection, redis::RedisError>(conn)
                    })();
                    let _ = tx.send(result);
                });
                match rx.recv_timeout(Duration::from_secs(12)) {
                    Ok(Ok(conn)) => Ok(Some(conn)),
                    Ok(Err(error)) => Err(error.to_string()),
                    Err(_) => Err(String::from("TLS 握手超时（12 秒）")),
                }
            } else {
                Ok(None)
            };
        let conn = match tls_attempt {
            Ok(Some(conn)) => conn,
            Ok(None) => client
                .get_connection_with_timeout(Duration::from_secs(10))
                .map_err(|e| TesseraError::Connection(e.to_string()))?,
            // preferred 的语义是「能 TLS 就 TLS」：失败时退回明文，
            // 典型场景是同一套配置连老版本 / 未开 TLS 的实例。
            Err(tls_error) if mode == SslMode::Prefer => {
                let plain_url = format!("redis://{}{}:{}/{}", auth, host, port, db);
                let plain = redis::Client::open(plain_url.as_str())
                    .map_err(|e| TesseraError::Connection(e.to_string()))?;
                plain
                    .get_connection_with_timeout(Duration::from_secs(10))
                    .map_err(|plain_error| {
                        TesseraError::Connection(format!(
                            "TLS 连接失败（{tls_error}），回退明文也失败（{plain_error}）"
                        ))
                    })?
            }
            Err(e) => return Err(TesseraError::Connection(e)),
        };
        let key_pattern = profile
            .options
            .get("redis.keyPattern")
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| String::from("*"));
        let key_stats = profile
            .options
            .get("redis.keyStats")
            .map(|value| !matches!(value.trim(), "false" | "0" | "off" | "no"))
            .unwrap_or(true);
        Ok(Box::new(RedisConnection {
            conn,
            in_transaction: false,
            key_pattern,
            key_stats,
            _tunnel: tunnel,
        }))
    }
}

/// 按「验证」方式决定实际要用的用户名和密码。
///
/// Redis 的 ACL 是 6.0 才有的：老版本只认 `AUTH <password>`，带上用户名会直接报
/// `ERR wrong number of arguments`。所以只有明确选了 ACL 才把用户名发出去。
fn auth_parts(profile: &ConnectionProfile) -> (String, String) {
    match profile.auth.trim().to_ascii_lowercase().as_str() {
        "none" => (String::new(), String::new()),
        "password" => (String::new(), profile.password()),
        "acl" => (profile.user.clone(), profile.password()),
        // 老配置没有 auth 字段：有用户名按 ACL，只有密码按密码认证。
        _ => {
            if profile.user.is_empty() {
                (String::new(), profile.password())
            } else {
                (profile.user.clone(), profile.password())
            }
        }
    }
}

pub struct RedisConnection {
    conn: redis::Connection,
    in_transaction: bool,
    /// 扫描键时用的 MATCH 模式（连接配置 `redis.keyPattern`）。
    key_pattern: String,
    /// 是否为每个键统计类型 / TTL / 内存（连接配置 `redis.keyStats`）。
    key_stats: bool,
    _tunnel: Option<crate::ssh::SshTunnel>,
}

impl Connection for RedisConnection {
    fn query_with(&mut self, sql: &str, options: QueryOptions) -> Result<QueryResult> {
        let start = Instant::now();
        let tokens = tokenize(sql);
        if tokens.is_empty() {
            return Err(TesseraError::Sql(String::from("请输入 Redis 命令")));
        }
        let command = tokens[0].clone();
        let mut cmd = redis::cmd(&command);
        for arg in &tokens[1..] {
            cmd.arg(arg);
        }
        let value: redis::Value = cmd
            .query(&mut self.conn)
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        let mut result = convert(value, &tokens);
        // `KEYS *` / `LRANGE k 0 -1` / `HGETALL` 可能一次返回几十万项，
        // 按与 SQL 驱动相同的行数上限截断，避免把结果仓库撑爆。
        if options.max_rows > 0 && result.rows.len() > options.max_rows {
            result.rows.truncate(options.max_rows);
            result.truncated = true;
        }
        result.elapsed_ms = start.elapsed().as_millis();
        Ok(result)
    }

    fn namespaces(&mut self) -> Result<Vec<String>> {
        // Redis 的“数据库”是固定编号的 DB；数量由 CONFIG GET databases 决定。
        let count = self.database_count();
        Ok((0..count).map(|index| index.to_string()).collect())
    }

    /// Redis 切库就是一条 `SELECT n`；DB 编号由 namespace 字符串给出。
    fn use_database(&mut self, database: &str) -> Result<()> {
        let db: u32 = database
            .trim()
            .parse()
            .map_err(|_| TesseraError::Sql(format!("Redis 数据库编号无效: {database}")))?;
        let _: redis::Value = redis::cmd("SELECT")
            .arg(db)
            .query(&mut self.conn)
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        Ok(())
    }

    fn schema_in(&mut self, namespace: Option<&str>) -> Result<Vec<TableInfo>> {
        // Redis 的“对象”就是键：SCAN 当前 DB，最多取 5000 个。
        let db = parse_db(namespace);
        let _: redis::Value = redis::cmd("SELECT")
            .arg(db)
            .query(&mut self.conn)
            .map_err(|e| TesseraError::Sql(e.to_string()))?;

        let mut keys = Vec::new();
        let mut cursor: u64 = 0;
        loop {
            let (next, batch): (u64, Vec<String>) = redis::cmd("SCAN")
                .arg(cursor)
                .arg("MATCH")
                .arg(&self.key_pattern)
                .arg("COUNT")
                .arg(500)
                .query(&mut self.conn)
                .map_err(|e| TesseraError::Sql(e.to_string()))?;
            for name in batch {
                keys.push(TableInfo {
                    name,
                    kind: TableKind::Table,
                    comment: None,
                });
                if keys.len() >= 5000 {
                    break;
                }
            }
            cursor = next;
            if cursor == 0 || keys.len() >= 5000 {
                break;
            }
        }
        keys.sort_by(|left, right| left.name.cmp(&right.name));
        if self.key_stats {
            self.attach_key_stats(&mut keys);
        }
        Ok(keys)
    }

    fn key_detail(&mut self, namespace: Option<&str>, key: &str) -> Result<QueryResult> {
        let db = parse_db(namespace);
        let _: redis::Value = redis::cmd("SELECT")
            .arg(db)
            .query(&mut self.conn)
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        let kind: String = redis::cmd("TYPE")
            .arg(key)
            .query(&mut self.conn)
            .map_err(|e| TesseraError::Sql(e.to_string()))?;

        let start = Instant::now();
        let (value, shape): (redis::Value, &str) = match kind.as_str() {
            "string" => (
                redis::cmd("GET")
                    .arg(key)
                    .query(&mut self.conn)
                    .map_err(|e| TesseraError::Sql(e.to_string()))?,
                "GET",
            ),
            "hash" => (
                redis::cmd("HGETALL")
                    .arg(key)
                    .query(&mut self.conn)
                    .map_err(|e| TesseraError::Sql(e.to_string()))?,
                "HGETALL",
            ),
            "list" => (
                redis::cmd("LRANGE")
                    .arg(key)
                    .arg(0)
                    .arg(-1)
                    .query(&mut self.conn)
                    .map_err(|e| TesseraError::Sql(e.to_string()))?,
                "LRANGE",
            ),
            "set" => (
                redis::cmd("SMEMBERS")
                    .arg(key)
                    .query(&mut self.conn)
                    .map_err(|e| TesseraError::Sql(e.to_string()))?,
                "SMEMBERS",
            ),
            "zset" => (
                redis::cmd("ZRANGE")
                    .arg(key)
                    .arg(0)
                    .arg(-1)
                    .arg("WITHSCORES")
                    .query(&mut self.conn)
                    .map_err(|e| TesseraError::Sql(e.to_string()))?,
                // 成对返回：member / score。
                "HGETALL",
            ),
            "stream" => (
                redis::cmd("XRANGE")
                    .arg(key)
                    .arg("-")
                    .arg("+")
                    .arg("COUNT")
                    .arg(100)
                    .query(&mut self.conn)
                    .map_err(|e| TesseraError::Sql(e.to_string()))?,
                "XRANGE",
            ),
            "none" => {
                return Err(TesseraError::Sql(format!("键不存在: {key}")));
            }
            other => {
                return Err(TesseraError::Unsupported(format!(
                    "暂不支持浏览 {other} 类型"
                )));
            }
        };

        let mut result = convert_command(value, shape);
        result.elapsed_ms = start.elapsed().as_millis();
        Ok(result)
    }

    fn columns_in(&mut self, _namespace: Option<&str>, _table: &str) -> Result<Vec<ColumnInfo>> {
        Ok(Vec::new())
    }

    fn begin(&mut self) -> Result<()> {
        self.run_control("MULTI")?;
        self.in_transaction = true;
        Ok(())
    }

    fn commit(&mut self) -> Result<()> {
        self.run_control("EXEC")?;
        self.in_transaction = false;
        Ok(())
    }

    fn rollback(&mut self) -> Result<()> {
        self.run_control("DISCARD")?;
        self.in_transaction = false;
        Ok(())
    }

    fn in_transaction(&self) -> bool {
        self.in_transaction
    }

    fn server_version(&mut self) -> Result<String> {
        let result = self.query("INFO server")?;
        for row in &result.rows {
            if let Some(Value::Text(text)) = row.first() {
                for line in text.lines() {
                    if let Some(version) = line.strip_prefix("redis_version:") {
                        return Ok(version.trim().to_string());
                    }
                }
            }
        }
        Ok(String::from("未知"))
    }

    fn ping(&mut self) -> Result<()> {
        let _: String = redis::cmd("PING")
            .query(&mut self.conn)
            .map_err(|e| TesseraError::Connection(e.to_string()))?;
        Ok(())
    }

    fn close(&mut self) {}
}

impl RedisConnection {
    /// 配置的 DB 数量；ACL 禁止 CONFIG 时回退到 keyspace 最大编号或 16。
    fn database_count(&mut self) -> u32 {
        if let Ok(value) = redis::cmd("CONFIG")
            .arg("GET")
            .arg("databases")
            .query::<redis::Value>(&mut self.conn)
        {
            if let Some(count) = config_databases(&value) {
                if count > 0 {
                    return count.min(256);
                }
            }
        }
        if let Ok(value) = redis::cmd("INFO")
            .arg("keyspace")
            .query::<redis::Value>(&mut self.conn)
        {
            if let Some(text) = value_text(&value) {
                let mut max_index: Option<u32> = None;
                for line in text.lines() {
                    let Some(rest) = line.strip_prefix("db") else {
                        continue;
                    };
                    let Some((index, _)) = rest.split_once(':') else {
                        continue;
                    };
                    let Ok(index) = index.parse::<u32>() else {
                        continue;
                    };
                    max_index = Some(max_index.map_or(index, |current| current.max(index)));
                }
                if let Some(index) = max_index {
                    return (index + 1).min(256);
                }
            }
        }
        16
    }

    fn run_control(&mut self, command: &str) -> Result<()> {
        let value: redis::Value = redis::cmd(command)
            .query(&mut self.conn)
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        let _ = value;
        Ok(())
    }
}

impl RedisConnection {
    /// 为键列表补上类型 / TTL / 内存占用。
    ///
    /// TYPE 与 TTL 一次 pipeline 取完；MEMORY USAGE 单独一趟——托管实例上它
    /// 可能被禁用或没有权限，失败时只是不显示内存，不影响键列表本身。
    fn attach_key_stats(&mut self, keys: &mut [TableInfo]) {
        if keys.is_empty() {
            return;
        }
        let mut pipe = redis::pipe();
        for key in keys.iter() {
            pipe.cmd("TYPE")
                .arg(&key.name)
                .cmd("TTL")
                .arg(&key.name);
        }
        let basic: Vec<redis::Value> = match pipe.query(&mut self.conn) {
            Ok(values) => values,
            Err(_) => return,
        };
        let memory: Option<Vec<redis::Value>> = {
            let mut pipe = redis::pipe();
            for key in keys.iter() {
                pipe.cmd("MEMORY").arg("USAGE").arg(&key.name);
            }
            pipe.query(&mut self.conn).ok()
        };
        for (index, key) in keys.iter_mut().enumerate() {
            let type_name = basic.get(index * 2).and_then(value_text);
            let ttl = basic.get(index * 2 + 1).and_then(value_int);
            let memory_bytes = memory
                .as_ref()
                .and_then(|values| values.get(index))
                .and_then(value_int);
            if let Some(text) = format_key_stats(type_name.as_deref(), ttl, memory_bytes) {
                key.comment = Some(text);
            }
        }
    }
}

/// 键详情的一行文本：`string · ttl 1m30s · 48 B`。
///
/// TTL 为 -1（不过期）或 -2（键已不存在）时不显示；内存未知时不显示。
fn format_key_stats(type_name: Option<&str>, ttl: Option<i64>, memory: Option<i64>) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(name) = type_name.map(str::trim).filter(|name| !name.is_empty()) {
        parts.push(name.to_string());
    }
    if let Some(seconds) = ttl.filter(|seconds| *seconds >= 0) {
        parts.push(format!("ttl {}", format_ttl(seconds)));
    }
    if let Some(bytes) = memory.filter(|bytes| *bytes >= 0) {
        parts.push(format_size(bytes));
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(" · "))
    }
}

fn format_ttl(seconds: i64) -> String {
    if seconds < 60 {
        return format!("{seconds}s");
    }
    if seconds < 3600 {
        let (minutes, rest) = (seconds / 60, seconds % 60);
        return if rest == 0 {
            format!("{minutes}m")
        } else {
            format!("{minutes}m{rest}s")
        };
    }
    if seconds < 86400 {
        let (hours, rest) = (seconds / 3600, (seconds % 3600) / 60);
        return if rest == 0 {
            format!("{hours}h")
        } else {
            format!("{hours}h{rest}m")
        };
    }
    let (days, rest) = (seconds / 86400, (seconds % 86400) / 3600);
    if rest == 0 {
        format!("{days}d")
    } else {
        format!("{days}d{rest}h")
    }
}

fn format_size(bytes: i64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    if bytes < 1024 * 1024 {
        return format!("{:.1} KB", bytes as f64 / 1024.0);
    }
    if bytes < 1024 * 1024 * 1024 {
        return format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0));
    }
    format!("{:.1} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
}

fn value_int(value: &redis::Value) -> Option<i64> {
    match value {
        redis::Value::Int(number) => Some(*number),
        redis::Value::BulkString(bytes) => String::from_utf8_lossy(bytes).trim().parse().ok(),
        _ => None,
    }
}

fn value_text(value: &redis::Value) -> Option<String> {
    match value {
        redis::Value::BulkString(bytes) => Some(String::from_utf8_lossy(bytes).to_string()),
        redis::Value::SimpleString(text) | redis::Value::VerbatimString { text, .. } => {
            Some(text.clone())
        }
        redis::Value::Int(number) => Some(number.to_string()),
        redis::Value::Double(number) => Some(number.to_string()),
        _ => None,
    }
}

fn parse_u32(value: &redis::Value) -> Option<u32> {
    value_text(value)?.trim().parse().ok().or_else(|| match value {
        redis::Value::Int(number) => u32::try_from(*number).ok(),
        _ => None,
    })
}

/// CONFIG GET databases 在 RESP2 下是 [key, value]，RESP3 下可能是 Map。
fn config_databases(value: &redis::Value) -> Option<u32> {
    match value {
        redis::Value::Array(items) | redis::Value::Set(items) => {
            items.get(1).and_then(parse_u32)
        }
        redis::Value::Map(pairs) => pairs.iter().find_map(|(key, value)| {
            if value_text(key).as_deref() == Some("databases") {
                parse_u32(value)
            } else {
                None
            }
        }),
        _ => None,
    }
}

fn parse_db(namespace: Option<&str>) -> u32 {
    namespace
        .and_then(|value| value.trim().parse::<u32>().ok())
        .unwrap_or(0)
}

fn two_columns(first: &str, second: &str) -> Vec<Column> {
    vec![
        Column {
            name: first.to_string(),
            type_name: None,
        },
        Column {
            name: second.to_string(),
            type_name: None,
        },
    ]
}

fn convert_command(value: redis::Value, command: &str) -> QueryResult {
    convert(value, &[command.to_string()])
}

fn convert(value: redis::Value, tokens: &[String]) -> QueryResult {
    let command = tokens.first().map(String::as_str).unwrap_or_default();
    let one_column = || {
        vec![Column {
            name: String::from("value"),
            type_name: None,
        }]
    };
    let single = |value: Value| QueryResult {
        columns: one_column(),
        rows: vec![vec![value]],
        affected_rows: None,
        truncated: false,
        elapsed_ms: 0,
    };
    let empty = || QueryResult {
        columns: one_column(),
        rows: Vec::new(),
        affected_rows: None,
        truncated: false,
        elapsed_ms: 0,
    };
    let rows_from = |items: Vec<redis::Value>| QueryResult {
        columns: one_column(),
        rows: items.into_iter().map(|item| vec![scalar(item)]).collect(),
        affected_rows: None,
        truncated: false,
        elapsed_ms: 0,
    };
    let pairs_from = |pairs: Vec<(redis::Value, redis::Value)>| QueryResult {
        columns: vec![
            Column {
                name: String::from("field"),
                type_name: None,
            },
            Column {
                name: String::from("value"),
                type_name: None,
            },
        ],
        rows: pairs
            .into_iter()
            .map(|(field, value)| vec![scalar(field), scalar(value)])
            .collect(),
        affected_rows: None,
        truncated: false,
        elapsed_ms: 0,
    };

    match value {
        redis::Value::Nil => empty(),
        redis::Value::Int(number) => single(Value::Integer(number)),
        redis::Value::Double(number) => single(Value::Real(number)),
        redis::Value::Boolean(flag) => single(Value::Text(flag.to_string())),
        redis::Value::BulkString(bytes) => single(bytes_value(bytes)),
        redis::Value::SimpleString(text) => single(Value::Text(text)),
        redis::Value::Okay => single(Value::Text(String::from("OK"))),
        redis::Value::VerbatimString { text, .. } => single(Value::Text(text)),
        redis::Value::BigNumber(number) => single(Value::Text(number.to_string())),
        redis::Value::ServerError(error) => single(Value::Text(format!("ERR {error:?}"))),
        redis::Value::Map(pairs) => pairs_from(pairs),
        redis::Value::Attribute { data, .. } => single(scalar(*data)),
        redis::Value::Set(items) => rows_from(items),
        redis::Value::Push { data, .. } => rows_from(data),
        redis::Value::Array(items) => {
            // SCAN：`[cursor, [key...]]`。按每个键一行展开，游标单独一列。
            if command.eq_ignore_ascii_case("SCAN") && items.len() == 2 {
                let mut iter = items.into_iter();
                let cursor = iter.next().map(scalar).unwrap_or(Value::Null);
                let keys = match iter.next() {
                    Some(redis::Value::Array(keys)) => keys,
                    Some(other) => vec![other],
                    None => Vec::new(),
                };
                if keys.is_empty() {
                    return QueryResult {
                        columns: two_columns("cursor", "key"),
                        rows: vec![vec![cursor, Value::Null]],
                        affected_rows: None,
                        truncated: false,
                        elapsed_ms: 0,
                    };
                }
                return QueryResult {
                    columns: two_columns("cursor", "key"),
                    rows: keys
                        .into_iter()
                        .map(|key| vec![cursor.clone(), scalar(key)])
                        .collect(),
                    affected_rows: None,
                    truncated: false,
                    elapsed_ms: 0,
                };
            }
            // ZRANGE / ZREVRANGE WITHSCORES：扁平数组，两两成对。
            let with_scores = tokens.iter().any(|token| {
                token.eq_ignore_ascii_case("WITHSCORES")
            });
            if (command.eq_ignore_ascii_case("ZRANGE")
                || command.eq_ignore_ascii_case("ZREVRANGE")
                || command.eq_ignore_ascii_case("ZRANGEBYSCORE"))
                && with_scores
                && items.len() % 2 == 0
            {
                let mut rows = Vec::new();
                let mut iter = items.into_iter();
                while let (Some(member), Some(score)) = (iter.next(), iter.next()) {
                    rows.push(vec![scalar(member), scalar(score)]);
                }
                return QueryResult {
                    columns: two_columns("member", "score"),
                    rows,
                    affected_rows: None,
                    truncated: false,
                    elapsed_ms: 0,
                };
            }
            // XRANGE / XREVRANGE：`[[id, [field, value, ...]], ...]`，
            // 每个条目一行，字段拼成 JSON 对象，避免把整条流塞进一个单元格。
            if command.eq_ignore_ascii_case("XRANGE")
                || command.eq_ignore_ascii_case("XREVRANGE")
            {
                let mut rows = Vec::new();
                for item in items {
                    let redis::Value::Array(pair) = item else {
                        continue;
                    };
                    let mut iter = pair.into_iter();
                    let id = iter.next().map(scalar).unwrap_or(Value::Null);
                    let fields = match iter.next() {
                        Some(redis::Value::Array(flat)) if flat.len() % 2 == 0 => {
                            let mut pairs = Vec::new();
                            let mut iter = flat.into_iter();
                            while let (Some(field), Some(value)) = (iter.next(), iter.next()) {
                                pairs.push((field, value));
                            }
                            Value::Text(pairs_to_json(pairs).to_string())
                        }
                        Some(other) => scalar(other),
                        None => Value::Null,
                    };
                    rows.push(vec![id, fields]);
                }
                return QueryResult {
                    columns: two_columns("id", "fields"),
                    rows,
                    affected_rows: None,
                    truncated: false,
                    elapsed_ms: 0,
                };
            }
            let pair_command = command.eq_ignore_ascii_case("HGETALL")
                || command.eq_ignore_ascii_case("CONFIG");
            if pair_command && items.len() % 2 == 0 && !items.is_empty() {
                let mut pairs = Vec::new();
                let mut iter = items.into_iter();
                while let (Some(field), Some(value)) = (iter.next(), iter.next()) {
                    pairs.push((field, value));
                }
                pairs_from(pairs)
            } else {
                rows_from(items)
            }
        }
    }
}

fn bytes_value(bytes: Vec<u8>) -> Value {
    match String::from_utf8(bytes.clone()) {
        Ok(text) => Value::Text(text),
        Err(_) => Value::Blob(bytes),
    }
}

fn scalar(value: redis::Value) -> Value {
    match value {
        redis::Value::Nil => Value::Null,
        redis::Value::Int(number) => Value::Integer(number),
        redis::Value::Double(number) => Value::Real(number),
        redis::Value::Boolean(flag) => Value::Text(flag.to_string()),
        redis::Value::BulkString(bytes) => bytes_value(bytes),
        redis::Value::SimpleString(text) => Value::Text(text),
        redis::Value::Okay => Value::Text(String::from("OK")),
        redis::Value::VerbatimString { text, .. } => Value::Text(text),
        redis::Value::BigNumber(number) => Value::Text(number.to_string()),
        redis::Value::ServerError(error) => Value::Text(format!("ERR {error:?}")),
        redis::Value::Map(pairs) => Value::Text(pairs_to_json(pairs).to_string()),
        redis::Value::Attribute { data, .. } => scalar(*data),
        redis::Value::Set(items) | redis::Value::Push { data: items, .. } => {
            Value::Text(items_to_json(items).to_string())
        }
        redis::Value::Array(items) => Value::Text(items_to_json(items).to_string()),
    }
}

fn items_to_json(items: Vec<redis::Value>) -> serde_json::Value {
    serde_json::Value::Array(items.into_iter().map(to_json).collect())
}

fn pairs_to_json(pairs: Vec<(redis::Value, redis::Value)>) -> serde_json::Value {
    let mut object = serde_json::Map::new();
    for (key, value) in pairs {
        object.insert(scalar(key).display(), to_json(value));
    }
    serde_json::Value::Object(object)
}

fn to_json(value: redis::Value) -> serde_json::Value {
    match scalar(value) {
        Value::Null => serde_json::Value::Null,
        Value::Integer(i) => serde_json::Value::from(i),
        Value::Real(f) => serde_json::Value::from(f),
        Value::Text(t) => serde_json::Value::from(t),
        Value::Blob(b) => serde_json::Value::from(String::from_utf8_lossy(&b).to_string()),
    }
}

fn tokenize(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    // 引号打开过就算一个参数：`SET k ""` 的最后一个参数是空字符串，
    // 不能因为 current 为空就被丢掉（那会发成参数不足的错误命令）。
    let mut started = false;
    for ch in input.chars() {
        if escaped {
            current.push(ch);
            started = true;
            escaped = false;
            continue;
        }
        if ch == '\\' && quote.is_some() {
            escaped = true;
            continue;
        }
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => {
                current.push(ch);
                started = true;
            }
            None => {
                if ch == '"' || ch == '\'' {
                    quote = Some(ch);
                    started = true;
                } else if ch.is_whitespace() {
                    if started {
                        tokens.push(std::mem::take(&mut current));
                        started = false;
                    }
                } else {
                    current.push(ch);
                    started = true;
                }
            }
        }
    }
    if started {
        tokens.push(current);
    }
    tokens
}

fn uri_encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokenizes_quoted_commands() {
        let tokens = tokenize("SET greeting \"hello world\" EX 60");
        assert_eq!(tokens, vec!["SET", "greeting", "hello world", "EX", "60"]);
    }

    #[test]
    fn converts_flat_array_to_rows() {
        let value = redis::Value::Array(vec![
            redis::Value::BulkString(b"a".to_vec()),
            redis::Value::Int(2),
        ]);
        let result = convert_command(value, "LRANGE");
        assert_eq!(result.columns.len(), 1);
        assert_eq!(result.rows.len(), 2);
        assert!(matches!(&result.rows[0][0], Value::Text(s) if s == "a"));
    }

    #[test]
    fn xrange_becomes_id_and_fields() {
        let value = redis::Value::Array(vec![
            redis::Value::Array(vec![
                redis::Value::BulkString(b"1-0".to_vec()),
                redis::Value::Array(vec![
                    redis::Value::BulkString(b"field".to_vec()),
                    redis::Value::BulkString(b"value".to_vec()),
                ]),
            ]),
            redis::Value::Array(vec![
                redis::Value::BulkString(b"2-0".to_vec()),
                redis::Value::Array(vec![
                    redis::Value::BulkString(b"field".to_vec()),
                    redis::Value::BulkString(b"second".to_vec()),
                ]),
            ]),
        ]);
        let result = convert_command(value, "XRANGE");
        assert_eq!(
            result
                .columns
                .iter()
                .map(|column| column.name.as_str())
                .collect::<Vec<_>>(),
            ["id", "fields"]
        );
        assert_eq!(result.rows.len(), 2);
        assert_eq!(result.rows[0][0].display(), "1-0");
        assert!(result.rows[0][1].display().contains("\"field\":\"value\""));
    }

    #[test]
    fn hgetall_becomes_field_value() {
        let value = redis::Value::Array(vec![
            redis::Value::BulkString(b"f1".to_vec()),
            redis::Value::BulkString(b"v1".to_vec()),
        ]);
        let result = convert_command(value, "HGETALL");
        assert_eq!(result.columns.len(), 2);
        assert_eq!(result.rows[0][0].display(), "f1");
        assert_eq!(result.rows[0][1].display(), "v1");
    }

    fn profile(auth: &str, user: &str, password: &str) -> ConnectionProfile {
        let mut profile = ConnectionProfile::new("redis", "test");
        profile.auth = auth.to_string();
        profile.user = user.to_string();
        if !password.is_empty() {
            profile.set_password(password);
        }
        profile
    }

    #[test]
    fn auth_none_sends_no_credentials() {
        let (user, password) = auth_parts(&profile("none", "root", "secret"));
        assert!(user.is_empty());
        assert!(password.is_empty());
    }

    #[test]
    fn auth_password_sends_password_only() {
        // Redis 6.0 之前只认 AUTH <password>，带用户名会报参数个数错误。
        let (user, password) = auth_parts(&profile("password", "root", "secret"));
        assert!(user.is_empty());
        assert_eq!(password, "secret");
    }

    #[test]
    fn auth_acl_sends_both() {
        let (user, password) = auth_parts(&profile("acl", "app", "secret"));
        assert_eq!(user, "app");
        assert_eq!(password, "secret");
    }

    #[test]
    fn legacy_profile_without_auth_keeps_username() {
        let (user, password) = auth_parts(&profile("", "default", "secret"));
        assert_eq!(user, "default");
        assert_eq!(password, "secret");
    }

    #[test]
    fn key_stats_line_includes_type_ttl_and_memory() {
        assert_eq!(
            format_key_stats(Some("string"), Some(90), Some(48)).as_deref(),
            Some("string · ttl 1m30s · 48 B")
        );
        // TTL -1 表示不过期，-2 表示键不存在：都不显示。
        assert_eq!(
            format_key_stats(Some("hash"), Some(-1), Some(2048)).as_deref(),
            Some("hash · 2.0 KB")
        );
        assert_eq!(
            format_key_stats(Some("list"), None, None).as_deref(),
            Some("list")
        );
        assert_eq!(format_key_stats(None, None, None), None);
    }

    #[test]
    fn ttl_is_humanized() {
        assert_eq!(format_ttl(45), "45s");
        assert_eq!(format_ttl(90), "1m30s");
        assert_eq!(format_ttl(3600), "1h");
        assert_eq!(format_ttl(90000), "1d1h");
    }

    #[test]
    fn form_exposes_auth_choices() {
        let form = RedisDriver.connection_form();
        assert_eq!(form.default_auth, "none");
        let values: Vec<&str> = form
            .auth_options
            .iter()
            .map(|option| option.value.as_str())
            .collect();
        assert_eq!(values, ["none", "password", "acl"]);
        // None 时不显示用户名和密码，这正是“不是所有连接都要用户名”。
        let none = form.auth_option("none").expect("none option");
        assert!(!none.needs_user && !none.needs_password);
        let acl = form.auth_option("acl").expect("acl option");
        assert!(acl.needs_user && acl.needs_password);
    }
}
