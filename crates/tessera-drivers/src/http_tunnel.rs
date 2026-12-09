//! HTTP 隧道。
//!
//! 与 SSH 隧道不同，HTTP 隧道不是把 TCP 报文封进 HTTP，而是把
//! 「一条 SQL」POST 给服务端的 `ntunnel_*.php`，由 PHP 侧连数据库执行，再把
//! 结果按自定义二进制块流回传。所以这里实现的是一个 `Connection`（SQL 通道），
//! 而不是像 SSH 那样的本地端口转发。
//!
//! 协议取自安装目录 `resource/httptunnel/ntunnel_{mysql,pgsql,sqlite}.php`：
//!
//! - 请求：`application/x-www-form-urlencoded`，字段
//!   `actn`（`C` 建连 / `Q` 查询）、`host`、`port`、`login`、`password`、
//!   `db`（SQLite 用 `dbfile`）、`q[]`、`encodeBase64`。
//! - 响应：16 字节头（`1111` 魔数、脚本版本、errno、6 字节填充），
//!   之后是 `GetBlock` 块流 —— 长度 < 254 时用 1 字节，否则 `0xFE` + 4 字节大端。
//! - 数据行里 `0xFF` 表示 NULL（它不可能是一个块的长度前缀，块的 254 用 `0xFE`）。
//!
//! 每次 POST 都会新建一条数据库连接，所以隧道不支持跨请求的事务；`begin`
//! 直接报「不支持」，避免用户以为开出来的是真事务。

use std::io::Read;
use std::time::{Duration, Instant};

use tessera_core::{
    Column, ColumnInfo, Connection, ConnectionProfile, TesseraError, QueryOptions, QueryResult,
    Result, TableInfo, TableKind, Value,
};

/// 隧道脚本支持的数据库方言。三种脚本的响应布局并不相同。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TunnelDialect {
    MySql,
    Postgres,
    Sqlite,
}

impl TunnelDialect {
    fn label(self) -> &'static str {
        match self {
            Self::MySql => "MySQL",
            Self::Postgres => "PostgreSQL",
            Self::Sqlite => "SQLite",
        }
    }

    fn quote_ident(self, name: &str) -> String {
        match self {
            Self::MySql => format!("`{}`", name.replace('`', "``")),
            _ => format!("\"{}\"", name.replace('"', "\"\"")),
        }
    }

    fn quote_string(self, text: &str) -> String {
        match self {
            // MySQL 默认把反斜杠当转义符。
            Self::MySql => format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'")),
            _ => format!("'{}'", text.replace('\'', "''")),
        }
    }
}

/// 打开一条 HTTP 隧道连接。`use_ssh` 与 `use_http` 互斥。
pub fn connect(profile: &ConnectionProfile, dialect: TunnelDialect) -> Result<Box<dyn Connection>> {
    if profile.use_ssh {
        return Err(TesseraError::Connection(String::from(
            "HTTP 隧道与 SSH 隧道不能同时使用，请在「SSH」页签关闭 SSH 隧道",
        )));
    }
    let url = profile.http_url.trim();
    if url.is_empty() {
        return Err(TesseraError::Connection(String::from(
            "请填写 HTTP 隧道地址（服务端 ntunnel_*.php 的 URL）",
        )));
    }
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err(TesseraError::Connection(format!(
            "HTTP 隧道地址必须以 http:// 或 https:// 开头：{url}"
        )));
    }

    let tunnel = HttpTunnel {
        url: url.to_string(),
        host: profile.host.trim().to_string(),
        port: profile.port,
        user: profile.user.clone(),
        password: profile.password(),
        database: profile.database.clone(),
        search_path: None,
        agent: ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(15))
            // 隧道脚本自己 set_time_limit(0)，长查询要允许客户端等下去。
            .timeout(Duration::from_secs(300))
            .build(),
    };

    let version = tunnel.handshake(dialect)?;
    Ok(Box::new(HttpTunnelConnection {
        tunnel,
        dialect,
        server_version: version,
    }))
}

/// 一条 HTTP 隧道连接。
pub struct HttpTunnelConnection {
    tunnel: HttpTunnel,
    dialect: TunnelDialect,
    server_version: String,
}

struct HttpTunnel {
    url: String,
    host: String,
    port: u16,
    user: String,
    password: String,
    database: String,
    /// PostgreSQL 的查询上下文（schema）。每次 POST 都是新连接，所以只能
    /// 在语句前面拼一条 `SET search_path`，不能单独发一次就指望它留着。
    search_path: Option<String>,
    agent: ureq::Agent,
}

impl HttpTunnel {
    /// `actn=C`：验证地址与凭据，并取回服务端版本。
    fn handshake(&self, dialect: TunnelDialect) -> Result<String> {
        let body = self.build_body(dialect, "C", &[]);
        let bytes = self.post(&body)?;
        let mut cursor = Cursor::new(&bytes);
        let header = read_header(&mut cursor)?;
        if header.errno != 0 {
            let message = cursor.block().unwrap_or_default();
            return Err(TesseraError::Connection(format!(
                "HTTP 隧道连接失败（{}，错误码 {}）：{}",
                dialect.label(),
                header.errno,
                clean_message(&message)
            )));
        }
        Ok(read_conn_info(dialect, &mut cursor))
    }

    fn query_one(&self, dialect: TunnelDialect, sql: &str) -> Result<StatementResult> {
        // PostgreSQL 隧道：每次请求都是一条新连接，schema 只能跟语句一起发。
        // `pg_query` 允许多条语句，结果为最后一条。
        let scoped;
        let sql = if dialect == TunnelDialect::Postgres {
            match self.search_path.as_deref().filter(|path| !path.trim().is_empty()) {
                Some(path) => {
                    scoped = format!(
                        "SET search_path TO {}; {sql}",
                        dialect.quote_ident(path.trim())
                    );
                    scoped.as_str()
                }
                None => sql,
            }
        } else {
            sql
        };
        let body = self.build_body(dialect, "Q", &[sql]);
        let bytes = self.post(&body)?;
        let mut cursor = Cursor::new(&bytes);
        let header = read_header(&mut cursor)?;
        if header.errno != 0 {
            let message = cursor.block().unwrap_or_default();
            return Err(TesseraError::Connection(format!(
                "HTTP 隧道拒绝了请求（错误码 {}）：{}",
                header.errno,
                clean_message(&message)
            )));
        }
        let statement = read_statement(dialect, &mut cursor)?;
        if statement.errno != 0 {
            return Err(TesseraError::Sql(statement.error));
        }
        Ok(statement)
    }

    fn build_body(&self, dialect: TunnelDialect, action: &str, queries: &[&str]) -> String {
        let mut body = String::new();
        push_param(&mut body, "actn", action);
        // MySQL / PostgreSQL 脚本要 host+port+login；SQLite 脚本要 dbfile。
        // 两套一起发，对方脚本会忽略自己不认识的字段。
        push_param(&mut body, "host", &self.host);
        push_param(&mut body, "port", &self.port.to_string());
        push_param(&mut body, "login", &self.user);
        push_param(&mut body, "password", &self.password);
        push_param(&mut body, "db", &self.database);
        if dialect == TunnelDialect::Sqlite {
            push_param(&mut body, "dbfile", &self.database);
        }
        for query in queries {
            push_param(&mut body, "q[]", query);
        }
        // 走 URL 编码而不是 base64：三种版本的脚本都支持，且不必猜编码。
        push_param(&mut body, "encodeBase64", "0");
        body
    }

    fn post(&self, body: &str) -> Result<Vec<u8>> {
        let request = self
            .agent
            .post(&self.url)
            .set("Content-Type", "application/x-www-form-urlencoded");
        let response = match request.send_string(body) {
            Ok(response) => response,
            Err(ureq::Error::Status(code, _)) => {
                return Err(TesseraError::Connection(format!(
                    "HTTP 隧道返回 HTTP {code}；请确认 URL 指向 ntunnel_*.php 且允许 POST"
                )))
            }
            Err(ureq::Error::Transport(err)) => return Err(self.transport_error(err)),
        };
        let mut bytes = Vec::new();
        response
            .into_reader()
            .read_to_end(&mut bytes)
            .map_err(|e| TesseraError::Connection(format!("读取 HTTP 隧道响应失败：{e}")))?;
        Ok(bytes)
    }

    /// ureq 的默认文案会带上内部 URL 和英文前缀，压成一句能看懂的话。
    fn transport_error(&self, err: ureq::Transport) -> TesseraError {
        let reason = std::error::Error::source(&err)
            .map(|source| source.to_string())
            .or_else(|| err.message().map(str::to_string))
            .unwrap_or_else(|| err.kind().to_string());
        TesseraError::Connection(format!("无法连接到 HTTP 隧道 {}（{reason}）", self.url))
    }
}

/// form-urlencoded 参数；`q[]` 由 PHP 解析成数组。
fn push_param(body: &mut String, key: &str, value: &str) {
    if !body.is_empty() {
        body.push('&');
    }
    body.push_str(&form_encode(key));
    body.push('=');
    body.push_str(&form_encode(value));
}

/// 只放行 RFC 3986 的非保留字符，其余全部百分号编码。
///
/// 不能只处理 `&` 和 `=`：SQL 里带中文、`#`、`+`、`%` 都很常见，
/// 交给 PHP 的 `$_POST` 解析前必须原样转义。
fn form_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 3);
    for byte in text.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(*byte as char)
            }
            b' ' => out.push('+'),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

/// 隧道响应的字节游标。
struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8]> {
        let end = self
            .pos
            .checked_add(count)
            .filter(|end| *end <= self.data.len())
            .ok_or_else(truncated)?;
        let slice = &self.data[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16> {
        let bytes = self.take(2)?;
        Ok(u16::from_be_bytes([bytes[0], bytes[1]]))
    }

    fn u32(&mut self) -> Result<u32> {
        let bytes = self.take(4)?;
        Ok(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    /// `GetBlock`：长度 < 254 用 1 字节前缀，否则 `0xFE` + 4 字节大端长度。
    fn block(&mut self) -> Result<Vec<u8>> {
        let first = self.u8()?;
        let len = if first < 254 {
            first as usize
        } else {
            self.u32()? as usize
        };
        Ok(self.take(len)?.to_vec())
    }

    /// 数据行的单元格：`0xFF` 是 NULL，否则是一个块。
    fn cell(&mut self) -> Result<Option<Vec<u8>>> {
        if self.data.get(self.pos).copied() == Some(0xFF) {
            self.pos += 1;
            return Ok(None);
        }
        Ok(Some(self.block()?))
    }
}

fn truncated() -> TesseraError {
    TesseraError::Connection(String::from(
        "HTTP 隧道响应被截断（可能是 PHP 输出被截断或脚本中途报错）",
    ))
}

#[derive(Debug)]
struct TunnelHeader {
    errno: u32,
}

fn read_header(cursor: &mut Cursor<'_>) -> Result<TunnelHeader> {
    let magic = cursor.u32()?;
    if magic != 1111 {
        return Err(TesseraError::Connection(String::from(
            "服务器返回的不是隧道脚本的响应；请确认 URL 指向 ntunnel_*.php，\
             且该地址没有先输出 BOM 或其他内容",
        )));
    }
    let _script_version = cursor.u16()?;
    let errno = cursor.u32()?;
    cursor.take(6)?;
    Ok(TunnelHeader { errno })
}

/// `actn=C` 的三段连接信息。三种脚本的第三段都是「版本」，前两段含义不同。
fn read_conn_info(dialect: TunnelDialect, cursor: &mut Cursor<'_>) -> String {
    let first = cursor.block().map(text_of).unwrap_or_default();
    let _second = cursor.block().map(text_of).unwrap_or_default();
    let third = cursor.block().map(text_of).unwrap_or_default();
    let version = match dialect {
        // host_info / proto_info / server_info，例如 "Localhost via UNIX socket" / "10" / "8.4.0"
        TunnelDialect::MySql | TunnelDialect::Sqlite => third.trim().to_string(),
        // host / protocol / version_int（major*10000 + minor*100 + patch）
        TunnelDialect::Postgres => match third.trim().parse::<u32>() {
            // 脚本解析不出补丁号时给 0，此时退回主机名，至少说明连上了谁。
            Ok(value) if value > 0 => {
                format!("{}.{}.{}", value / 10000, (value / 100) % 100, value % 100)
            }
            _ if !first.trim().is_empty() => format!("PostgreSQL（{}）", first.trim()),
            _ => String::new(),
        },
    };
    if version.is_empty() {
        dialect.label().to_string()
    } else {
        version
    }
}

fn text_of(bytes: Vec<u8>) -> String {
    String::from_utf8_lossy(&bytes).into_owned()
}

/// PHP 的错误信息常带 "mysqli::real_connect():" 这类前缀，去掉驱动层重复部分。
fn clean_message(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        String::from("隧道脚本没有返回错误信息")
    } else {
        trimmed.to_string()
    }
}

/// 单条语句的执行结果（隧道协议层，尚未转成 `QueryResult`）。
struct StatementResult {
    errno: u32,
    error: String,
    affected_rows: u64,
    columns: Vec<RawColumn>,
    rows: Vec<Vec<Value>>,
}

struct RawColumn {
    name: String,
    type_name: Option<String>,
}

fn read_statement(dialect: TunnelDialect, cursor: &mut Cursor<'_>) -> Result<StatementResult> {
    let errno = cursor.u32()?;
    let affected_rows = cursor.u32()? as u64;
    let _insert_id = cursor.u32()?;
    let num_fields = cursor.u32()? as usize;
    let num_rows = cursor.u32()? as usize;
    cursor.take(12)?;

    if errno != 0 {
        return Ok(StatementResult {
            errno,
            error: clean_message(&cursor.block()?),
            affected_rows: 0,
            columns: Vec::new(),
            rows: Vec::new(),
        });
    }

    if num_fields == 0 {
        // 无结果集：脚本回一个信息块（MySQL 的 "Rows matched: …"、PG/SQLite 的空串）。
        // 内容只用于协议对齐，受影响行数取前面那个 u32。
        let _info = cursor.block()?;
        return Ok(StatementResult {
            errno: 0,
            error: String::new(),
            affected_rows,
            columns: Vec::new(),
            rows: Vec::new(),
        });
    }

    let mut columns = Vec::with_capacity(num_fields);
    let mut field_types = Vec::with_capacity(num_fields);
    for _ in 0..num_fields {
        let name = text_of(cursor.block()?);
        // 第二个块：MySQL 是表名，PG/SQLite 是空串。
        let _table = cursor.block()?;
        let type_id = cursor.u32()?;
        let _flags = cursor.u32()?;
        let _length = cursor.u32()?;
        field_types.push(type_id);
        columns.push(RawColumn {
            name,
            type_name: Some(friendly_type(dialect, type_id)),
        });
    }

    let mut rows = Vec::with_capacity(num_rows.min(4096));
    for _ in 0..num_rows {
        let mut row = Vec::with_capacity(num_fields);
        for (index, type_id) in field_types.iter().enumerate() {
            let cell = cursor.cell()?;
            // SQLite 的 EchoData3 在每个单元格后面还跟一个 4 字节的列类型。
            let cell_type = if dialect == TunnelDialect::Sqlite {
                Some(cursor.u32()?)
            } else {
                None
            };
            row.push(convert_cell(dialect, *type_id, cell, cell_type, index));
        }
        rows.push(row);
    }

    // 语句之间的分隔字节：0x01 还有下一条，0x00 是最后一条。
    let _more = cursor.u8().unwrap_or(0);

    Ok(StatementResult {
        errno: 0,
        error: String::new(),
        affected_rows,
        columns,
        rows,
    })
}

fn convert_cell(
    dialect: TunnelDialect,
    field_type: u32,
    cell: Option<Vec<u8>>,
    sqlite_type: Option<u32>,
    _index: usize,
) -> Value {
    let Some(bytes) = cell else {
        return Value::Null;
    };
    match dialect {
        TunnelDialect::MySql => mysql_value(bytes, field_type),
        TunnelDialect::Postgres => text_or_blob(bytes),
        TunnelDialect::Sqlite => match sqlite_type.unwrap_or(3) {
            // SQLITE_INTEGER
            1 => std::str::from_utf8(&bytes)
                .ok()
                .and_then(|text| text.parse::<i64>().ok())
                .map(Value::Integer)
                .unwrap_or_else(|| text_or_blob(bytes)),
            // SQLITE_FLOAT
            2 => std::str::from_utf8(&bytes)
                .ok()
                .and_then(|text| text.parse::<f64>().ok())
                .map(Value::Real)
                .unwrap_or_else(|| text_or_blob(bytes)),
            // SQLITE_BLOB
            4 => Value::Blob(bytes),
            _ => text_or_blob(bytes),
        },
    }
}

fn text_or_blob(bytes: Vec<u8>) -> Value {
    match String::from_utf8(bytes) {
        Ok(text) => Value::Text(text),
        Err(err) => Value::Blob(err.into_bytes()),
    }
}

/// MySQL 走文本协议，数值也以字节返回；按列类型还原成数字。
/// DECIMAL 保持文本，避免大数/高精度被 f64 截断。
fn mysql_value(bytes: Vec<u8>, type_id: u32) -> Value {
    let as_text = || std::str::from_utf8(&bytes).ok();
    match type_id {
        1 | 2 | 3 | 8 | 9 | 13 => as_text()
            .and_then(|text| text.parse::<i64>().ok())
            .map(Value::Integer)
            .unwrap_or_else(|| text_or_blob(bytes)),
        4 | 5 => as_text()
            .and_then(|text| text.parse::<f64>().ok())
            .map(Value::Real)
            .unwrap_or_else(|| text_or_blob(bytes)),
        _ => text_or_blob(bytes),
    }
}

/// 结果集列的显示类型。与 MySQL / PostgreSQL 的类型编号一致。
fn friendly_type(dialect: TunnelDialect, type_id: u32) -> String {
    match dialect {
        TunnelDialect::MySql => match type_id {
            0 | 246 => "DECIMAL",
            1 => "TINYINT",
            2 => "SMALLINT",
            3 => "INT",
            4 => "FLOAT",
            5 => "DOUBLE",
            6 => "NULL",
            7 => "TIMESTAMP",
            8 => "BIGINT",
            9 => "MEDIUMINT",
            10 => "DATE",
            11 => "TIME",
            12 => "DATETIME",
            13 => "YEAR",
            15 => "VARCHAR",
            16 => "BIT",
            245 => "JSON",
            247 => "ENUM",
            248 => "SET",
            249..=252 => "BLOB",
            253 => "VARCHAR",
            254 => "CHAR",
            255 => "GEOMETRY",
            _ => "TEXT",
        }
        .to_string(),
        TunnelDialect::Postgres => match type_id {
            16 => "bool",
            17 => "bytea",
            20 => "int8",
            21 => "int2",
            23 => "int4",
            25 => "text",
            700 => "float4",
            701 => "float8",
            1042 => "bpchar",
            1043 => "varchar",
            1082 => "date",
            1083 => "time",
            1114 => "timestamp",
            1184 => "timestamptz",
            1186 => "interval",
            1266 => "timetz",
            1700 => "numeric",
            _ => "text",
        }
        .to_string(),
        // 脚本的字段头固定写 SQLITE3_NULL，真实类型在每行单元格后面。
        TunnelDialect::Sqlite => String::new(),
    }
}

impl HttpTunnelConnection {
    fn run(&self, sql: &str) -> Result<StatementResult> {
        self.tunnel.query_one(self.dialect, sql)
    }

    fn to_result(&self, statement: StatementResult, options: QueryOptions) -> QueryResult {
        let mut rows = statement.rows;
        let truncated = rows.len() > options.max_rows;
        if truncated {
            rows.truncate(options.max_rows);
        }
        // 有列就是结果集，受影响行数无意义；没有列才按写入统计。
        let affected_rows = if statement.columns.is_empty() {
            Some(statement.affected_rows)
        } else {
            None
        };
        QueryResult {
            columns: statement
                .columns
                .into_iter()
                .map(|column| Column {
                    name: column.name,
                    type_name: column.type_name,
                })
                .collect(),
            rows,
            affected_rows,
            truncated,
            elapsed_ms: 0,
        }
    }

    /// 取一列文本（数字也按文本读，隧道里一切皆字节）。
    fn first_text(statement: &StatementResult, index: usize) -> String {
        statement
            .rows
            .first()
            .and_then(|row| row.get(index))
            .map(|value| match value {
                Value::Null => String::new(),
                other => other.display(),
            })
            .unwrap_or_default()
    }
}

impl Connection for HttpTunnelConnection {
    fn query_with(&mut self, sql: &str, options: QueryOptions) -> Result<QueryResult> {
        let start = Instant::now();
        if sql.trim().is_empty() {
            return Ok(QueryResult {
                columns: Vec::new(),
                rows: Vec::new(),
                affected_rows: Some(0),
                truncated: false,
                elapsed_ms: 0,
            });
        }
        let statement = self.run(sql)?;
        let mut result = self.to_result(statement, options);
        result.elapsed_ms = start.elapsed().as_millis();
        Ok(result)
    }

    fn namespaces(&mut self) -> Result<Vec<String>> {
        let sql = match self.dialect {
            TunnelDialect::MySql => String::from("SHOW DATABASES"),
            TunnelDialect::Postgres => String::from(
                "SELECT schema_name FROM information_schema.schemata \
                 WHERE schema_name NOT IN ('pg_catalog','information_schema') \
                 AND schema_name NOT LIKE 'pg_%' ORDER BY schema_name",
            ),
            TunnelDialect::Sqlite => String::from("PRAGMA database_list"),
        };
        let statement = self.run(&sql)?;
        // PRAGMA database_list 的第 2 列才是库名（seq, name, file）。
        let index = if self.dialect == TunnelDialect::Sqlite { 1 } else { 0 };
        let mut out: Vec<String> = statement
            .rows
            .iter()
            .filter_map(|row| row.get(index))
            .filter(|value| !value.is_null())
            .map(|value| value.display())
            .collect();
        out.sort();
        Ok(out)
    }

    fn schema_in(&mut self, namespace: Option<&str>) -> Result<Vec<TableInfo>> {
        let sql = match self.dialect {
            TunnelDialect::MySql => {
                let scope = match namespace {
                    Some(ns) => format!("table_schema = {}", self.dialect.quote_string(ns)),
                    None => String::from("table_schema = DATABASE()"),
                };
                format!(
                    "SELECT table_name, table_type, table_comment FROM information_schema.tables \
                     WHERE {scope} ORDER BY table_type, table_name"
                )
            }
            TunnelDialect::Postgres => {
                let scope = match namespace {
                    Some(ns) => format!("t.table_schema = {}", self.dialect.quote_string(ns)),
                    None => String::from("t.table_schema = current_schema()"),
                };
                format!(
                    "SELECT t.table_name, t.table_type, \
                            obj_description((quote_ident(t.table_schema) || '.' || quote_ident(t.table_name))::regclass, 'pg_class') \
                     FROM information_schema.tables t WHERE {scope} \
                     ORDER BY t.table_type, t.table_name"
                )
            }
            TunnelDialect::Sqlite => {
                let ns = self.dialect.quote_ident(namespace.unwrap_or("main"));
                format!(
                    "SELECT name, type FROM {ns}.sqlite_master \
                     WHERE type IN ('table','view') AND name NOT LIKE 'sqlite_%' \
                     ORDER BY type, name"
                )
            }
        };
        let statement = self.run(&sql)?;
        Ok(statement
            .rows
            .iter()
            .filter_map(|row| {
                let name = row.first()?.display();
                let kind = row.get(1).map(|value| value.display()).unwrap_or_default();
                Some(TableInfo {
                    name,
                    kind: if kind.to_ascii_uppercase().contains("VIEW") {
                        TableKind::View
                    } else {
                        TableKind::Table
                    },
                    comment: row
                        .get(2)
                        .map(|value| value.display())
                        .filter(|text| !text.is_empty()),
                })
            })
            .collect())
    }

    fn columns_in(&mut self, namespace: Option<&str>, table: &str) -> Result<Vec<ColumnInfo>> {
        let sql = match self.dialect {
            TunnelDialect::MySql => {
                let scope = match namespace {
                    Some(ns) => format!("table_schema = {}", self.dialect.quote_string(ns)),
                    None => String::from("table_schema = DATABASE()"),
                };
                format!(
                    "SELECT column_name, column_type, is_nullable, column_key, column_comment, column_default \
                     FROM information_schema.columns \
                     WHERE {scope} AND table_name = {} ORDER BY ordinal_position",
                    self.dialect.quote_string(table)
                )
            }
            TunnelDialect::Postgres => {
                let scope = match namespace {
                    Some(ns) => format!("c.table_schema = {}", self.dialect.quote_string(ns)),
                    None => String::from("c.table_schema = current_schema()"),
                };
                format!(
                    "SELECT c.column_name, c.data_type, c.is_nullable, \
                            EXISTS ( \
                              SELECT 1 FROM information_schema.table_constraints tc \
                              JOIN information_schema.key_column_usage kcu \
                                ON tc.constraint_name = kcu.constraint_name \
                               AND tc.table_schema = kcu.table_schema \
                               AND tc.table_name = kcu.table_name \
                              WHERE tc.constraint_type = 'PRIMARY KEY' \
                                AND tc.table_schema = c.table_schema \
                                AND tc.table_name = c.table_name \
                                AND kcu.column_name = c.column_name \
                            ) AS is_primary_key, \
                            col_description((quote_ident(c.table_schema) || '.' || quote_ident(c.table_name))::regclass, \
                                            c.ordinal_position::int) AS column_comment, \
                            c.column_default \
                     FROM information_schema.columns c \
                     WHERE {scope} AND c.table_name = {} ORDER BY c.ordinal_position",
                    self.dialect.quote_string(table)
                )
            }
            TunnelDialect::Sqlite => {
                let ns = self.dialect.quote_ident(namespace.unwrap_or("main"));
                format!(
                    "PRAGMA {ns}.table_info({})",
                    self.dialect.quote_ident(table)
                )
            }
        };
        let statement = self.run(&sql)?;
        Ok(statement
            .rows
            .iter()
            .map(|row| {
                if self.dialect == TunnelDialect::Sqlite {
                    // PRAGMA table_info: cid, name, type, notnull, dflt_value, pk
                    return ColumnInfo {
                        name: row.get(1).map(|v| v.display()).unwrap_or_default(),
                        type_name: row
                            .get(2)
                            .map(|v| v.display())
                            .filter(|text| !text.is_empty()),
                        not_null: row.get(3).map(|v| v.display()) == Some(String::from("1")),
                        primary_key: row.get(5).map(|v| v.display()) != Some(String::from("0")),
                        comment: None,
                        default_value: row.get(4).map(|v| v.display()),
                        auto_increment: false,
                        unsigned: false,
                        zerofill: false,
                        generated: None,
                    };
                }
                let key = row.get(3).map(|v| v.display()).unwrap_or_default();
                let nullable = row.get(2).map(|v| v.display()).unwrap_or_default();
                ColumnInfo {
                    name: row.first().map(|v| v.display()).unwrap_or_default(),
                    type_name: row.get(1).map(|v| v.display()),
                    not_null: nullable.eq_ignore_ascii_case("NO"),
                    primary_key: if self.dialect == TunnelDialect::MySql {
                        key.eq_ignore_ascii_case("PRI")
                    } else {
                        key.eq_ignore_ascii_case("true") || key == "1"
                    },
                    comment: row
                        .get(4)
                        .map(|v| v.display())
                        .filter(|text| !text.is_empty()),
                    default_value: row.get(5).map(|v| v.display()),
                    // 隧道协议只传基础列信息，这些修饰词读不到。
                    auto_increment: false,
                    unsigned: false,
                    zerofill: false,
                    generated: None,
                }
            })
            .collect())
    }

    fn table_ddl(&mut self, namespace: Option<&str>, table: &str) -> Result<String> {
        let sql = match self.dialect {
            TunnelDialect::MySql => {
                let db = match namespace {
                    Some(ns) => ns.to_string(),
                    None => {
                        let current = self.run("SELECT DATABASE()")?;
                        Self::first_text(&current, 0)
                    }
                };
                if db.is_empty() {
                    return Err(TesseraError::Sql(String::from("未选择数据库")));
                }
                format!(
                    "SHOW CREATE TABLE {}.{}",
                    self.dialect.quote_ident(&db),
                    self.dialect.quote_ident(table)
                )
            }
            TunnelDialect::Sqlite => {
                let ns = self.dialect.quote_ident(namespace.unwrap_or("main"));
                format!(
                    "SELECT sql FROM {ns}.sqlite_master WHERE name = {}",
                    self.dialect.quote_string(table)
                )
            }
            TunnelDialect::Postgres => {
                return Err(TesseraError::Unsupported(String::from(
                    "PostgreSQL 的 HTTP 隧道暂不支持查看 DDL",
                )))
            }
        };
        let statement = self.run(&sql)?;
        // MySQL 的 SHOW CREATE TABLE 第 2 列是 DDL；SQLite 只有 1 列。
        let index = if self.dialect == TunnelDialect::MySql { 1 } else { 0 };
        let ddl = Self::first_text(&statement, index);
        if ddl.is_empty() {
            Err(TesseraError::Sql(format!("未找到对象 {table} 的 DDL")))
        } else {
            Ok(ddl)
        }
    }

    fn databases(&mut self) -> Result<Vec<String>> {
        if self.dialect != TunnelDialect::Postgres {
            return Ok(Vec::new());
        }
        let statement = self.run(
            "SELECT datname FROM pg_database \
             WHERE datallowconn AND NOT datistemplate ORDER BY datname",
        )?;
        Ok(statement
            .rows
            .iter()
            .filter_map(|row| row.first())
            .map(|value| value.display())
            .collect())
    }

    /// 隧道每次 POST 都新建连接，切库只需改后续请求里的 `db` 参数。
    fn use_database(&mut self, database: &str) -> Result<()> {
        match self.dialect {
            TunnelDialect::MySql | TunnelDialect::Postgres => {
                self.tunnel.database = database.to_string();
                Ok(())
            }
            TunnelDialect::Sqlite => Err(TesseraError::Unsupported(String::from(
                "HTTP 隧道下的 SQLite 不能切换数据库文件",
            ))),
        }
    }

    /// 查询上下文：MySQL 的 namespace 就是库名（改请求里的 `db`）；
    /// SQLite 只有 `main`；PostgreSQL 的 namespace 是 schema（`search_path`），
    /// 不能当成数据库名去连。
    fn use_namespace(&mut self, namespace: Option<&str>) -> Result<()> {
        let name = namespace.unwrap_or("").trim();
        if name.is_empty() {
            return Ok(());
        }
        match self.dialect {
            TunnelDialect::MySql => {
                self.tunnel.database = name.to_string();
                Ok(())
            }
            TunnelDialect::Sqlite => {
                if name.eq_ignore_ascii_case("main") {
                    Ok(())
                } else {
                    Err(TesseraError::Unsupported(format!(
                        "HTTP 隧道下的 SQLite 只支持 main 库，无法切换到 {name}"
                    )))
                }
            }
            TunnelDialect::Postgres => {
                self.tunnel.search_path = Some(name.to_string());
                Ok(())
            }
        }
    }

    fn begin(&mut self) -> Result<()> {
        Err(TesseraError::Unsupported(String::from(
            "HTTP 隧道每次请求都会新建数据库连接，不支持事务",
        )))
    }

    fn commit(&mut self) -> Result<()> {
        Err(TesseraError::Unsupported(String::from(
            "HTTP 隧道不支持事务",
        )))
    }

    fn rollback(&mut self) -> Result<()> {
        Err(TesseraError::Unsupported(String::from(
            "HTTP 隧道不支持事务",
        )))
    }

    fn in_transaction(&self) -> bool {
        false
    }

    fn server_version(&mut self) -> Result<String> {
        Ok(self.server_version.clone())
    }

    fn ping(&mut self) -> Result<()> {
        let sql = match self.dialect {
            TunnelDialect::MySql => "SELECT 1",
            TunnelDialect::Postgres => "SELECT 1",
            TunnelDialect::Sqlite => "SELECT 1",
        };
        self.run(sql).map(|_| ()).map_err(|err| match err {
            TesseraError::Sql(message) => TesseraError::Connection(message),
            other => other,
        })
    }

    /// 每次请求都是独立的 HTTP 调用，隧道脚本那边也没有可保活的会话。
    fn needs_keepalive(&self) -> bool {
        false
    }

    fn close(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 构造一个 `GetBlock` 块。
    fn block(value: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        if value.len() < 254 {
            out.push(value.len() as u8);
        } else {
            out.push(0xFE);
            out.extend_from_slice(&(value.len() as u32).to_be_bytes());
        }
        out.extend_from_slice(value);
        out
    }

    fn header(errno: u32) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&1111u32.to_be_bytes());
        out.extend_from_slice(&206u16.to_be_bytes());
        out.extend_from_slice(&errno.to_be_bytes());
        out.extend_from_slice(&[0u8; 6]);
        out
    }

    fn result_header(
        errno: u32,
        affected: u32,
        insert_id: u32,
        fields: u32,
        rows: u32,
    ) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&errno.to_be_bytes());
        out.extend_from_slice(&affected.to_be_bytes());
        out.extend_from_slice(&insert_id.to_be_bytes());
        out.extend_from_slice(&fields.to_be_bytes());
        out.extend_from_slice(&rows.to_be_bytes());
        out.extend_from_slice(&[0u8; 12]);
        out
    }

    #[test]
    fn form_encoding_escapes_sql_metacharacters() {
        // & = + # % 与中文都必须转义，否则 PHP 的 $_POST 解析会把 SQL 拆坏。
        assert_eq!(form_encode("a&b=c"), "a%26b%3Dc");
        assert_eq!(form_encode("a+b"), "a%2Bb");
        assert_eq!(form_encode("100%"), "100%25");
        assert_eq!(form_encode("a b"), "a+b");
        assert_eq!(form_encode("中文"), "%E4%B8%AD%E6%96%87");
        assert_eq!(form_encode("it's"), "it%27s");
    }

    #[test]
    fn block_reads_short_and_long_lengths() {
        let short = block(b"abc");
        let mut cursor = Cursor::new(&short);
        assert_eq!(cursor.block().unwrap(), b"abc");

        let payload = vec![b'x'; 300];
        let long = block(&payload);
        let mut cursor = Cursor::new(&long);
        assert_eq!(cursor.block().unwrap(), payload);
    }

    #[test]
    fn null_cell_is_distinct_from_empty_string() {
        let mut data = vec![0xFF];
        data.extend(block(b""));
        let mut cursor = Cursor::new(&data);
        assert_eq!(cursor.cell().unwrap(), None);
        assert_eq!(cursor.cell().unwrap(), Some(Vec::new()));
    }

    #[test]
    fn rejects_non_tunnel_response() {
        let html = b"<!DOCTYPE html><html></html>";
        let mut cursor = Cursor::new(html);
        let error = read_header(&mut cursor).unwrap_err();
        assert!(error.to_string().contains("ntunnel"));
    }

    #[test]
    fn parses_mysql_result_set() {
        let mut data = header(0);
        data.extend(result_header(0, 0, 0, 2, 2));
        // 字段：name(VAR_STRING=253) / age(LONG=3)
        data.extend(block(b"name"));
        data.extend(block(b"users"));
        data.extend_from_slice(&253u32.to_be_bytes());
        data.extend_from_slice(&0u32.to_be_bytes());
        data.extend_from_slice(&255u32.to_be_bytes());
        data.extend(block(b"age"));
        data.extend(block(b"users"));
        data.extend_from_slice(&3u32.to_be_bytes());
        data.extend_from_slice(&0u32.to_be_bytes());
        data.extend_from_slice(&11u32.to_be_bytes());
        // 行
        data.extend(block("张三".as_bytes()));
        data.extend(block(b"42"));
        data.push(0xFF);
        data.extend(block(b"7"));
        data.push(0x00);

        let mut cursor = Cursor::new(&data);
        read_header(&mut cursor).unwrap();
        let statement = read_statement(TunnelDialect::MySql, &mut cursor).unwrap();
        assert_eq!(statement.errno, 0);
        assert_eq!(statement.columns.len(), 2);
        assert_eq!(statement.columns[0].name, "name");
        assert_eq!(statement.columns[1].type_name.as_deref(), Some("INT"));
        assert_eq!(statement.rows.len(), 2);
        assert_eq!(statement.rows[0][0], Value::Text(String::from("张三")));
        // MySQL 文本协议下整数是字节，按列类型还原成数字。
        assert_eq!(statement.rows[0][1], Value::Integer(42));
        assert_eq!(statement.rows[1][0], Value::Null);
        assert_eq!(statement.rows[1][1], Value::Integer(7));
    }

    #[test]
    fn parses_sqlite_cell_types() {
        let mut data = header(0);
        data.extend(result_header(0, 0, 0, 2, 1));
        for name in ["id", "ratio"] {
            data.extend(block(name.as_bytes()));
            data.extend(block(b""));
            data.extend_from_slice(&5u32.to_be_bytes());
            data.extend_from_slice(&0u32.to_be_bytes());
            data.extend_from_slice(&0u32.to_be_bytes());
        }
        // 第 1 列 INTEGER(1)，第 2 列 FLOAT(2)
        data.extend(block(b"9"));
        data.extend_from_slice(&1u32.to_be_bytes());
        data.extend(block(b"1.5"));
        data.extend_from_slice(&2u32.to_be_bytes());
        data.push(0x00);

        let mut cursor = Cursor::new(&data);
        read_header(&mut cursor).unwrap();
        let statement = read_statement(TunnelDialect::Sqlite, &mut cursor).unwrap();
        assert_eq!(statement.rows[0][0], Value::Integer(9));
        assert_eq!(statement.rows[0][1], Value::Real(1.5));
    }

    #[test]
    fn sql_error_is_reported_with_server_message() {
        let mut data = header(0);
        data.extend(result_header(1146, 0, 0, 0, 0));
        data.extend(block(b"Table 'shop.nope' doesn't exist"));
        data.push(0x00);

        let mut cursor = Cursor::new(&data);
        read_header(&mut cursor).unwrap();
        let statement = read_statement(TunnelDialect::MySql, &mut cursor).unwrap();
        assert_eq!(statement.errno, 1146);
        assert!(statement.error.contains("doesn't exist"));
    }

    #[test]
    fn writes_without_result_set_report_affected_rows() {
        let mut data = header(0);
        data.extend(result_header(0, 3, 0, 0, 0));
        // MySQL 的 mysqli_info()；客户端只用来对齐协议，不展示。
        data.extend(block(b"Rows matched: 3  Changed: 3  Warnings: 0"));
        data.push(0x00);

        let mut cursor = Cursor::new(&data);
        read_header(&mut cursor).unwrap();
        let statement = read_statement(TunnelDialect::MySql, &mut cursor).unwrap();
        assert_eq!(statement.affected_rows, 3);
        assert!(statement.columns.is_empty());
        assert!(statement.rows.is_empty());
    }

    #[test]
    fn postgres_version_int_is_formatted() {
        let mut data = Vec::new();
        data.extend(block(b"127.0.0.1"));
        data.extend(block(b"3"));
        data.extend(block(b"160004"));
        let mut cursor = Cursor::new(&data);
        assert_eq!(
            read_conn_info(TunnelDialect::Postgres, &mut cursor),
            "16.0.4"
        );
    }
}
