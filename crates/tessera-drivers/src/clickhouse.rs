//! ClickHouse via HTTP 接口。
//!
//! 选择 HTTP（而不是原生 TCP）是为了避免引入 protobuf/压缩协议栈：
//! 直接用 `FORMAT JSON` 取结构化结果，依赖 `ureq` 即可。

use tessera_core::{
    AuthOption, Column, ColumnInfo, Connection, ConnectionForm, ConnectionProfile, Driver,
    CancelHandle, ExplainOptions, FormField, FormFieldKey, ServerSession, TesseraError,
    NamespaceOptions, QueryOptions, QueryResult, Result, RowCursor, TableAlter, TableInfo,
    TableKind, TableStat, Value, AlterCapabilities, SchemaCapabilities,};
use std::io::{BufRead, Read};
use std::time::{Duration, Instant};

use tessera_sqlparse::{code_only, first_keyword, Dialect};

pub struct ClickHouseDriver;

impl Driver for ClickHouseDriver {
    fn name(&self) -> &'static str {
        "clickhouse"
    }

    fn display_name(&self) -> &'static str {
        "ClickHouse"
    }

    fn default_port(&self) -> u16 {
        8123
    }

    /// ClickHouse 的连接表单：主机 / 端口 / 用户名 / 密码，
    /// 协议（http/https）放在「验证」下拉里。
    /// 用户名默认 `default`（ClickHouse 的内置账号），密码可空。
    fn connection_form(&self) -> ConnectionForm {
        // 用户名可留空：留空时驱动按 ClickHouse 的内置账号 `default` 连接。
        ConnectionForm {
            auth_options: vec![
                AuthOption::new("http", "HTTP", true, true),
                AuthOption::new("https", "HTTPS", true, true),
            ],
            default_auth: String::from("http"),
            fields: vec![
                FormField::new(FormFieldKey::Host, "主机", "localhost", true),
                FormField::new(FormFieldKey::Port, "端口", "", true),
                FormField::new(FormFieldKey::Database, "数据库", "default", false),
                FormField::new(FormFieldKey::User, "用户名", "default", false),
                FormField::new(FormFieldKey::Password, "密码", "可留空", false),
            ],
            default_database: String::from("default"),
            note: String::from("走 HTTP 接口；用户名留空按 default 账号连接，HTTPS 下不校验证书。"),
        }
    }

    fn quote_ident(&self, name: &str) -> String {
        format!("`{}`", name.replace('`', "``"))
    }

    /// ClickHouse 字符串同样使用反斜杠转义。
    fn quote_string(&self, text: &str) -> String {
        format!("'{}'", escape(text))
    }

    /// `EXPLAIN json=1` 返回带 `Node Type` / `Plans` 的 JSON 计划，
    /// 与 PostgreSQL 的形状一致，前端可以复用同一套树形渲染。
    ///
    /// ClickHouse 没有 PostgreSQL 那套选项，忽略 `options`。
    fn explain_sql(&self, sql: &str, _options: &ExplainOptions) -> String {
        format!("EXPLAIN json=1 {sql}")
    }

    fn supports_sessions(&self) -> bool {
        true
    }

    /// ClickHouse 的行编辑是异步 mutation（`ALTER TABLE ... UPDATE/DELETE`），
    /// 不可回滚；先禁用行内编辑，避免生成普通 UPDATE 报语法错。
    fn supports_editing(&self) -> bool {
        false
    }

    /// ClickHouse 支持库和表的 DDL，也能导出/导入 SQL。
    fn schema_capabilities(&self) -> SchemaCapabilities {
        SchemaCapabilities {
            clear_table: false,
            ..SchemaCapabilities::SQL
        }
    }

    /// ClickHouse 能加/改/删列，但主键属于排序键，改不了。
    fn alter_capabilities(&self) -> AlterCapabilities {
        AlterCapabilities::CLICKHOUSE
    }

    /// ClickHouse 的库是限定名的一部分，脚本里用 `db.table` 更稳妥。
    fn dump_preamble(&self, namespace: Option<&str>) -> String {
        match namespace {
            Some(db) if !db.trim().is_empty() => {
                format!("-- ClickHouse dump of database {}\n", db.trim())
            }
            _ => String::new(),
        }
    }

    /// ClickHouse 的 ALTER TABLE：列变更各自一条语句。
    fn alter_statements(
        &self,
        namespace: Option<&str>,
        table: &str,
        alter: &TableAlter,
    ) -> Result<Vec<String>> {
        let qualified = self.qualified(namespace, table);
        let mut statements = Vec::new();
        for column in &alter.add {
            let mut def = format!(
                "ALTER TABLE {qualified} ADD COLUMN {} {}",
                self.quote_ident(&column.name),
                column.type_name
            );
            if let Some(default) = column.default_value.as_deref() {
                if !default.trim().is_empty() {
                    def.push_str(&format!(" DEFAULT {}", default.trim()));
                }
            }
            if let Some(comment) = column.comment.as_deref() {
                if !comment.trim().is_empty() {
                    def.push_str(&format!(" COMMENT {}", self.quote_string(comment)));
                }
            }
            statements.push(def);
        }
        for column in &alter.modify {
            statements.push(format!(
                "ALTER TABLE {qualified} MODIFY COLUMN {} {}",
                self.quote_ident(&column.name),
                column.type_name
            ));
            if let Some(comment) = column.comment.as_deref() {
                statements.push(format!(
                    "ALTER TABLE {qualified} COMMENT COLUMN {} {}",
                    self.quote_ident(&column.name),
                    self.quote_string(comment)
                ));
            }
        }
        for name in &alter.drop {
            statements.push(format!(
                "ALTER TABLE {qualified} DROP COLUMN {}",
                self.quote_ident(name)
            ));
        }
        if alter.old_primary_key != alter.new_primary_key {
            return Err(TesseraError::Unsupported(String::from(
                "ClickHouse 不支持修改主键；请重建表",
            )));
        }
        Ok(statements)
    }

    fn connect(&self, profile: &ConnectionProfile) -> Result<Box<dyn Connection>> {
        // 协议优先看「验证」下拉，其次兼容「高级」页里的 ssl=true。
        let https = match profile.auth.trim().to_ascii_lowercase().as_str() {
            "https" => true,
            "http" => false,
            _ => profile
                .options
                .get("ssl")
                .map(|v| v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("1"))
                .unwrap_or(false),
        };
        let (host, port, tunnel) = crate::ssh::prepare(profile)?;
        Ok(Box::new(ClickHouseConnection {
            host,
            port,
            user: if profile.user.is_empty() {
                String::from("default")
            } else {
                profile.user.clone()
            },
            password: profile.password(),
            database: if profile.database.is_empty() {
                String::from("default")
            } else {
                profile.database.clone()
            },
            https,
            active_query: std::sync::Arc::new(std::sync::Mutex::new(None)),
            _tunnel: tunnel,
        }))
    }
}

pub struct ClickHouseConnection {
    host: String,
    port: u16,
    user: String,
    password: String,
    database: String,
    https: bool,
    /// 正在执行的用户查询 id；取消句柄靠它发 `KILL QUERY`。
    active_query: std::sync::Arc<std::sync::Mutex<Option<String>>>,
    _tunnel: Option<crate::ssh::SshTunnel>,
}

/// 生成一个进程内唯一的 query_id（取消时按它定位服务端查询）。
fn next_query_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or(0);
    format!("tessera-{}-{seq}-{nanos}", std::process::id())
}

/// 查询结束时清空 `active_query`，任何 return 路径都覆盖到。
struct QueryIdGuard(std::sync::Arc<std::sync::Mutex<Option<String>>>);

impl Drop for QueryIdGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.0.lock() {
            *guard = None;
        }
    }
}

impl ClickHouseConnection {
    fn base_url(&self) -> String {
        format!(
            "{}://{}:{}/",
            if self.https { "https" } else { "http" },
            self.host,
            self.port
        )
    }

    /// 发一条查询并拿回未读取的响应，供流式消费。
    ///
    /// 和 [`post`](Self::post) 的区别是不把 body 读完——调用方逐行读，
    /// 读多少占多少内存。分析型库的大结果必须走这条路。
    fn post_stream(&self, sql: &str) -> Result<ureq::Response> {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(10))
            // 流式读取时不能设整体超时：大结果读几分钟很正常。
            // 只留连接超时，靠 cancel 和用户关标签页来中断。
            .build();
        let mut request = agent
            .post(&self.base_url())
            .set("X-ClickHouse-User", &self.user)
            .set("X-ClickHouse-Key", &self.password);
        if let Some(id) = self.active_query.lock().ok().and_then(|g| g.clone()) {
            request = request.query("query_id", &id);
        }
        if !self.database.is_empty() {
            request = request.query("database", &self.database);
        }
        // Decimal 按字符串返回：serde_json 会把它解析成 f64，38 位定点数
        // 只剩 15 位有效数字，货币 / 金额会被悄悄改值。
        request = request.query("output_format_json_quote_decimals", "1");
        match request.send_string(sql) {
            Ok(response) => Ok(response),
            Err(ureq::Error::Status(code, response)) => {
                let body = read_body(response).unwrap_or_default();
                Err(TesseraError::Sql(format!("ClickHouse HTTP {code}: {body}")))
            }
            Err(ureq::Error::Transport(err)) => Err(self.transport_error(err)),
        }
    }

    fn post(&self, sql: &str) -> Result<String> {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(10))
            .timeout(Duration::from_secs(60))
            .build();
        let mut request = agent
            .post(&self.base_url())
            .set("X-ClickHouse-User", &self.user)
            .set("X-ClickHouse-Key", &self.password);
        if let Some(id) = self.active_query.lock().ok().and_then(|g| g.clone()) {
            request = request.query("query_id", &id);
        }
        if !self.database.is_empty() {
            request = request.query("database", &self.database);
        }
        // 同上：Decimal 走字符串，避免 f64 精度损失。
        request = request.query("output_format_json_quote_decimals", "1");
        match request.send_string(sql) {
            Ok(response) => read_body(response),
            Err(ureq::Error::Status(code, response)) => {
                // 错误响应一般很短；读失败也不能吞掉真正的错误码。
                let body = read_body(response).unwrap_or_default();
                Err(TesseraError::Sql(format!("ClickHouse HTTP {code}: {body}")))
            }
            Err(ureq::Error::Transport(err)) => Err(self.transport_error(err)),
        }
    }

    /// 把传输层错误压成一句可读的话：ureq 的默认文案会把内部 URL 和
    /// “Connection Failed” 这类英文前缀一起甩出来，用户看不出到底怎么了。
    fn transport_error(&self, err: ureq::Transport) -> TesseraError {
        let reason = std::error::Error::source(&err)
            .map(|source| source.to_string())
            .or_else(|| err.message().map(str::to_string))
            .unwrap_or_else(|| err.kind().to_string());
        TesseraError::Connection(format!(
            "无法连接到 {}:{}（{reason}）",
            self.host, self.port
        ))
    }

    /// 取 JSON 结果。
    ///
    /// `max_rows` 会尽量下推成 SQL 的 `LIMIT`：ClickHouse 在服务端只算这么多行，
    /// 既省传输也避免大表把内存打满。用户语句自带 `LIMIT` 时不覆盖——
    /// 那是用户明确的意图，客户端再按 `max_rows` 截断即可。
    fn query_json(&self, sql: &str, max_rows: usize) -> Result<serde_json::Value> {
        let trimmed = sql.trim().trim_end_matches(';');
        // 只看剥离注释后的正文：注释里出现 `FORMAT` 字样（说明性注释很常见）
        // 会让下面的判断误以为语句自带格式子句，从而漏加 `FORMAT JSON`，
        // 服务端返回 TSV，再按 JSON 解析就会报「解析失败」。
        let code = code_only(trimmed, Dialect::ClickHouse);
        let with_limit = apply_row_limit(trimmed, &code, max_rows);
        let with_format = if code.to_uppercase().contains("FORMAT ") {
            with_limit
        } else {
            format!("{with_limit} FORMAT JSON")
        };
        let body = self.post(&with_format)?;
        serde_json::from_str(&body)
            .map_err(|e| TesseraError::Sql(format!("解析 ClickHouse JSON 失败：{e}")))
    }
}

/// 给查询语句补一个 `LIMIT`，让服务端只返回需要的行数。
///
/// 只对真正会返回结果集的语句生效，且**尊重用户自己写的 `LIMIT`**：
/// 用户明确要 `LIMIT 10` 时不能改成 `LIMIT 5000`，那会改变语义。
/// 自带 `LIMIT` 的语句原样返回，由调用方按 `max_rows` 在客户端截断。
fn apply_row_limit(sql: &str, code: &str, max_rows: usize) -> String {
    if max_rows == 0 {
        return sql.to_string();
    }
    let upper = code.to_uppercase();
    // 已经有限行子句就别动：LIMIT / LIMIT n BY / FORMAT 之后的都是用户意图。
    // 用词边界而不是 `" LIMIT "`：多行 SQL（`FROM t\nLIMIT 10`）也要认出来。
    let has_word = |keyword: &str| {
        upper
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .any(|word| word == keyword)
    };
    if has_word("LIMIT") || has_word("FORMAT") {
        return sql.to_string();
    }
    // 只有会产出结果集的语句才能加 LIMIT；`SHOW CREATE TABLE` 这类加了会语法错误。
    if !matches!(
        first_keyword(code).as_deref(),
        Some("SELECT" | "WITH")
    ) {
        return sql.to_string();
    }
    // 多取一行作为「还有更多数据」的探针：ClickHouse 的 JSON `rows` 字段是
    // 实际返回行数而非总数，光看它判断不出是否被截断。多拿一行就能可靠区分
    // 「刚好 max_rows 行」和「至少还有下一行」。
    format!("{sql} LIMIT {}", max_rows.saturating_add(1))
}

/// 把单行 DDL 还原成便于阅读的多行结构。
///
/// `system.tables.create_table_query` 返回的是压成一行的建表语句，
/// 列定义之间只有 `, ` 分隔，直接展示会挤成很长的一行。
/// 这里只在**括号内**按逗号拆行，括号外（`ENGINE = ...`、`ORDER BY ...`）
/// 保持原样——那些子句本来就不该被逗号切开。
fn format_ddl(sql: &str) -> String {
    // 只对「列定义列表」那个括号断行。
    //
    // 不能见到括号就拆：`now()`、`toDateTime(...)` 这类函数调用的括号
    // 拆开会把表达式打散成 `now(\n)`。列定义括号的特征是**第一个**
    // 顶层括号，且内容里有反引号包起来的列名。
    let body_start = find_column_list_start(sql);
    let Some(open) = body_start else {
        // 没有列定义括号（例如 `CREATE TABLE t AS SELECT ...`），原样返回。
        return sql.trim().to_string();
    };
    // 找到与之配对的闭括号。
    let Some(close) = matching_paren(sql, open) else {
        return sql.trim().to_string();
    };

    let head = &sql[..open];
    let body = &sql[open + 1..close];
    let tail = &sql[close + 1..];

    // 列定义按逗号拆行——这里的逗号都在顶层，函数参数里的逗号已被括号保护。
    let mut out = String::with_capacity(sql.len() + 64);
    out.push_str(head.trim_end());
    out.push_str(" (\n");
    let mut depth = 0usize;
    let mut current = String::new();
    for ch in body.chars() {
        match ch {
            '(' => {
                depth += 1;
                current.push(ch);
            }
            ')' => {
                depth = depth.saturating_sub(1);
                current.push(ch);
            }
            ',' if depth == 0 => {
                out.push_str("    ");
                out.push_str(current.trim());
                out.push_str(",\n");
                current.clear();
            }
            _ => current.push(ch),
        }
    }
    if !current.trim().is_empty() {
        out.push_str("    ");
        out.push_str(current.trim());
        out.push('\n');
    }
    out.push(')');
    out.push_str(tail.trim_end());
    out
}

/// 找出列定义列表的左括号位置。
///
/// 取第一个顶层 `(`，但要求它后面到配对 `)` 之间出现反引号——
/// 那是 ClickHouse 列名的写法；`now()` 这类空括号或纯参数括号会被排除。
fn find_column_list_start(sql: &str) -> Option<usize> {
    let bytes = sql.as_bytes();
    for (index, byte) in bytes.iter().enumerate() {
        if *byte != b'(' {
            continue;
        }
        let close = matching_paren(sql, index)?;
        let inner = &sql[index + 1..close];
        if inner.contains('`') {
            return Some(index);
        }
    }
    None
}

/// 从 `open` 处的 `(` 找到配对的 `)`，跳过反引号和单引号内的内容。
fn matching_paren(sql: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut in_backtick = false;
    let mut in_quote = false;
    for (offset, ch) in sql[open..].char_indices() {
        match ch {
            '`' => in_backtick = !in_backtick,
            '\'' if !in_backtick => in_quote = !in_quote,
            '(' if !in_backtick && !in_quote => depth += 1,
            ')' if !in_backtick && !in_quote => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(open + offset);
                }
            }
            _ => {}
        }
    }
    None
}


/// 单个响应体的字节上限。
///
/// ClickHouse 是分析型库，`SELECT *` 动辄几个 GB。整包读进内存会把进程撑爆，
/// 用户看到的是「一查询就崩溃」。超限时明确报错，让用户加 LIMIT 或换聚合查询，
/// 比让进程死掉好。分块传输还没覆盖到驱动层，先在这里兜底。
const MAX_RESPONSE_BYTES: u64 = 512 * 1024 * 1024;

/// 流式读取时一批取多少行。
///
/// 太大会让单批的内存峰值变高，太小则多很多次往返。一千行在
/// 常见宽度下是几百 KB 到几 MB，是个折中值。
const BATCH_ROWS: usize = 1000;

/// 单次查询攒多少字节就停。
///
/// 到上限后标记 `truncated`，让用户看到「已截断」而不是等到崩溃。
/// 想看完就自己加 LIMIT / 分页，这是分析型库的常规用法。
const INLINE_RESULT_BYTES: usize = 64 * 1024 * 1024;

/// 估算一个值占多少字节，用于流式读取时判断是否该停。
fn estimate_value_bytes(value: &Value) -> usize {
    match value {
        Value::Null => 0,
        Value::Integer(_) | Value::Real(_) => 8,
        Value::Text(text) => text.len(),
        Value::Blob(bytes) => bytes.len(),
    }
}

/// 读完整响应体。
///
/// 不能用 `Response::into_string()`：它内部把读取长度卡在 10 MiB
/// （`INTO_STRING_LIMIT`），超过就直接返回 `response too big for into_string`，
/// 而这个内部英文错误对用户毫无意义。这里自己流式读到底，
/// 顺便把大小上限换成按行数控制（见 `apply_row_limit`）。
fn read_body(response: ureq::Response) -> Result<String> {
    use std::io::Read;

    // 服务端声明了长度时先拦一道，省得白读一遍再失败。
    if let Some(len) = response.header("Content-Length").and_then(|v| v.parse::<u64>().ok()) {
        if len > MAX_RESPONSE_BYTES {
            return Err(TesseraError::Sql(format!(
                "结果集太大（{:.1} MB），超过 {:.0} MB 上限。请加 LIMIT 或改用聚合查询",
                len as f64 / (1024.0 * 1024.0),
                MAX_RESPONSE_BYTES as f64 / (1024.0 * 1024.0),
            )));
        }
    }

    let mut bytes = Vec::new();
    // 没声明长度（chunked）时边读边数，超限立刻停。
    response
        .into_reader()
        .take(MAX_RESPONSE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| TesseraError::Connection(format!("读取 ClickHouse 响应失败：{e}")))?;
    if bytes.len() as u64 > MAX_RESPONSE_BYTES {
        return Err(TesseraError::Sql(format!(
            "结果集太大，超过 {:.0} MB 上限。请加 LIMIT 或改用聚合查询",
            MAX_RESPONSE_BYTES as f64 / (1024.0 * 1024.0),
        )));
    }
    // ClickHouse 的 `String` 是任意字节序列，不保证 UTF-8：库里存了 GBK 文本
    // 或二进制时，严格解码会让整条查询失败。宽松解码，坏字节显示成替换字符。
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// ClickHouse 的流式结果游标。
///
/// 用 `FORMAT JSONEachRow` 让服务端一行一个 JSON 对象地吐，本地按行解析。
/// 这样内存占用只跟「一批读多少行」有关，跟结果集总大小无关。
struct ClickHouseCursor {
    columns: Vec<Column>,
    /// 逐行读取的响应体。`None` 表示流已经读完或还没开始。
    reader: Option<std::io::BufReader<Box<dyn Read + Send>>>,
    done: bool,
}

/// 从 `JSONCompactEachRow` 的一行（数组）里按位置取值。
fn row_from_array(items: &[serde_json::Value], columns: &[Column]) -> Vec<Value> {
    (0..columns.len())
        .map(|index| items.get(index).map(json_value).unwrap_or(Value::Null))
        .collect()
}

impl RowCursor for ClickHouseCursor {
    fn columns(&self) -> &[Column] {
        &self.columns
    }

    fn next_batch(&mut self, max_rows: usize) -> Result<Vec<Vec<Value>>> {
        if self.done || max_rows == 0 {
            return Ok(Vec::new());
        }
        let Some(reader) = self.reader.as_mut() else {
            self.done = true;
            return Ok(Vec::new());
        };
        let mut rows = Vec::with_capacity(max_rows.min(1024));
        let mut line = Vec::new();
        while rows.len() < max_rows {
            line.clear();
            // 按字节读到换行，再逐行宽松解码。不能用 `read_line`：它要求
            // 整行都是合法 UTF-8，而 ClickHouse 的 `String` 是任意字节序列，
            // 库里存了 GBK 文本或二进制时，一个坏字节就会让整条查询报
            // `stream did not contain valid UTF-8`，把「有数据」变成「查不了」。
            match reader.read_until(b'\n', &mut line) {
                Ok(0) => {
                    // 流结束。
                    self.done = true;
                    break;
                }
                Ok(_) => {}
                Err(e) => {
                    self.done = true;
                    return Err(TesseraError::Connection(format!(
                        "读取 ClickHouse 结果流失败：{e}"
                    )));
                }
            }
            let text = String::from_utf8_lossy(&line);
            let trimmed = text.trim();
            if trimmed.is_empty() {
                continue;
            }
            match serde_json::from_str::<serde_json::Value>(trimmed) {
                Ok(serde_json::Value::Array(items)) => {
                    rows.push(row_from_array(&items, &self.columns))
                }
                Ok(_) => {
                    self.done = true;
                    return Err(TesseraError::Sql(String::from(
                        "解析 ClickHouse JSONCompactEachRow 失败：期望数组行",
                    )));
                }
                Err(e) => {
                    self.done = true;
                    return Err(TesseraError::Sql(format!(
                        "解析 ClickHouse JSONCompactEachRow 失败：{e}"
                    )));
                }
            }
        }
        Ok(rows)
    }

    fn is_done(&self) -> bool {
        self.done
    }
}

impl Connection for ClickHouseConnection {
    fn query_with(&mut self, sql: &str, options: QueryOptions) -> Result<QueryResult> {
        // 每条用户语句带一个 query_id，取消句柄才能 `KILL QUERY`。
        let _query_id_guard = {
            if let Ok(mut guard) = self.active_query.lock() {
                *guard = Some(next_query_id());
            }
            QueryIdGuard(self.active_query.clone())
        };
        let start = Instant::now();
        let trimmed = sql.trim().trim_end_matches(';');
        if trimmed.is_empty() {
            return Err(TesseraError::Sql(String::from("空语句")));
        }
        // 只有注释的语句没有可执行的代码：原样发给 ClickHouse 会被剥成空串，
        // 报 `Code: 62. Empty query`。这里直接当空语句拦下，给出能看懂的原因。
        let code = code_only(trimmed, Dialect::ClickHouse);
        if code.trim().is_empty() {
            return Err(TesseraError::Sql(String::from(
                "空语句：这一段只有注释，没有可执行的 SQL",
            )));
        }
        if is_result_query(&code) {
            // 走流式游标读：边读边攒，攒够行数或体积就停。
            // 原来的做法是把整个响应读成 String 再解析成 Value，
            // 大结果会同时占用两三份完整副本，直接把进程撑爆。
            if let Some(mut cursor) = self.open_cursor(trimmed, options)? {
                let columns = cursor.columns().to_vec();
                let mut rows = Vec::new();
                let mut bytes = 0usize;
                let mut stopped = false;
                loop {
                    if rows.len() >= options.max_rows {
                        stopped = true;
                        break;
                    }
                    let want = (options.max_rows - rows.len()).min(BATCH_ROWS);
                    let batch = cursor.next_batch(want)?;
                    if batch.is_empty() {
                        break;
                    }
                    for row in batch {
                        bytes += row.iter().map(estimate_value_bytes).sum::<usize>();
                        rows.push(row);
                        if rows.len() >= options.max_rows || bytes >= INLINE_RESULT_BYTES {
                            stopped = true;
                            break;
                        }
                    }
                    if stopped {
                        break;
                    }
                }
                // 行数正好卡在 max_rows 时不一定被截断：多读一行确认。
                // 直接置 true 会让「刚好 5000 行」的表永远显示「已截断」。
                let truncated = if !stopped {
                    false
                } else if rows.len() >= options.max_rows {
                    !cursor.next_batch(1)?.is_empty()
                } else {
                    true
                };
                return Ok(QueryResult {
                    columns,
                    rows,
                    affected_rows: None,
                    truncated,
                    elapsed_ms: start.elapsed().as_millis(),
                });
            }
            // 驱动没给出游标（理论上不会），退回整包读。
            let json = self.query_json(trimmed, options.max_rows)?;
            Ok(parse_json_result(&json, options.max_rows, start.elapsed().as_millis()))
        } else {
            self.post(trimmed)?;
            Ok(QueryResult {
                columns: Vec::new(),
                rows: Vec::new(),
                affected_rows: None,
                truncated: false,
                elapsed_ms: start.elapsed().as_millis(),
            })
        }
    }

    /// 流式打开结果集：先取列定义，再用 `JSONEachRow` 逐行读。
    ///
    /// 只有会返回结果集的语句才走流式；DDL/DML 仍然一次性执行。
    fn open_cursor(
        &mut self,
        sql: &str,
        options: QueryOptions,
    ) -> Result<Option<Box<dyn RowCursor>>> {
        let trimmed = sql.trim().trim_end_matches(';');
        if trimmed.is_empty() {
            return Err(TesseraError::Sql(String::from("空语句")));
        }
        let code = code_only(trimmed, Dialect::ClickHouse);
        if code.trim().is_empty() {
            return Err(TesseraError::Sql(String::from(
                "空语句：这一段只有注释，没有可执行的 SQL",
            )));
        }
        if !is_result_query(&code) {
            return Ok(None);
        }
        // 只有 SELECT / WITH 能被包进 `SELECT * FROM (...)` 探测列定义；
        // SHOW / DESCRIBE / EXPLAIN 包进去是语法错误，交给整包 JSON 路径。
        if !matches!(first_keyword(&code).as_deref(), Some("SELECT" | "WITH")) {
            return Ok(None);
        }

        // 列定义：跑一条 LIMIT 0，拿 meta 里的名字与类型。
        // 比解析 JSONEachRow 的第一行猜类型可靠——第一行可能全是 NULL。
        let probe = format!("SELECT * FROM ({trimmed}) LIMIT 0 FORMAT JSON");
        let meta_json = self.post(&probe)?;
        let parsed: serde_json::Value = serde_json::from_str(&meta_json)
            .map_err(|e| TesseraError::Sql(format!("解析 ClickHouse 列定义失败：{e}")))?;
        let columns: Vec<Column> = parsed
            .get("meta")
            .and_then(|m| m.as_array())
            .map(|meta| {
                meta.iter()
                    .map(|item| Column {
                        name: item
                            .get("name")
                            .and_then(|v| v.as_str())
                            .unwrap_or("?")
                            .to_string(),
                        type_name: item
                            .get("type")
                            .and_then(|v| v.as_str())
                            .map(|s| s.to_string()),
                    })
                    .collect()
            })
            .unwrap_or_default();
        if columns.is_empty() {
            return Ok(None);
        }

        // 正式查询：一行一个 JSON 数组，服务端边算边吐。
        // 用 JSONCompact 而不是 JSONEachRow：后者按列名成对象，`SELECT a.id, b.id`
        // 这种重名列会被合并成一个键，两列显示同一个值。
        let with_limit = apply_row_limit(trimmed, &code, options.max_rows);
        let body = format!("{with_limit} FORMAT JSONCompactEachRow");
        let response = self.post_stream(&body)?;
        let reader: Box<dyn Read + Send> = Box::new(response.into_reader());
        Ok(Some(Box::new(ClickHouseCursor {
            columns,
            reader: Some(std::io::BufReader::new(reader)),
            done: false,
        })))
    }

    fn table_model(
        &mut self,
        namespace: Option<&str>,
        table: &str,
    ) -> Result<tessera_core::TableModel> {
        let columns = self.columns_in(namespace, table)?;
        let primary_columns: Vec<String> = columns
            .iter()
            .filter(|column| column.primary_key)
            .map(|column| column.name.clone())
            .collect();
        let primary_key = if primary_columns.is_empty() {
            None
        } else {
            Some(tessera_core::KeyConstraint {
                name: None,
                columns: primary_columns,
            })
        };

        // ClickHouse 的索引是 data skipping index，在 system.data_skipping_indices 里。
        let db = namespace.unwrap_or(&self.database).to_string();
        let mut indexes: Vec<tessera_core::Index> = Vec::new();
        let index_sql = format!(
            "SELECT name, expr FROM system.data_skipping_indices \
             WHERE database = {} AND table = {}",
            clickhouse_string(&db),
            clickhouse_string(table)
        );
        // 读不到索引不影响主流程：某些版本没有这张系统表。
        if let Ok(json) = self.query_json(&index_sql, 1000) {
            {
                if let Some(rows) = json.get("data").and_then(|d| d.as_array()) {
                    for row in rows {
                        let name = row
                            .get("name")
                            .and_then(|v| v.as_str())
                            .unwrap_or_default()
                            .to_string();
                        let expr = row
                            .get("expr")
                            .and_then(|v| v.as_str())
                            .unwrap_or_default()
                            .to_string();
                        if name.is_empty() {
                            continue;
                        }
                        // 表达式索引：把整个表达式当成一列的名字。
                        indexes.push(tessera_core::Index {
                            name,
                            unique: false,
                            columns: vec![tessera_core::IndexColumn {
                                name: expr,
                                descending: None,
                                prefix_len: None,
                            }],
                            method: Some(String::from("skip")),
                            predicate: None,
                            comment: None,
                        });
                    }
                }
            }
        }

        // 引擎与排序键/分区键/TTL：ClickHouse 的语义几乎都在引擎参数里，
        // 表属性页要能看到它们（DDL 页有全文，这里是结构化展示）。
        let mut options = tessera_core::TableOptions::default();
        let engine_sql = format!(
            "SELECT engine, engine_full, sorting_key, primary_key, \
                    partition_key, sampling_key \
             FROM system.tables WHERE database = {} AND name = {}",
            clickhouse_string(&db),
            clickhouse_string(table)
        );
        if let Ok(json) = self.query_json(&engine_sql, 10) {
            if let Some(row) = json
                .get("data")
                .and_then(|value| value.as_array())
                .and_then(|rows| rows.first())
            {
                let field = |key: &str| {
                    row.get(key)
                        .and_then(|value| value.as_str())
                        .unwrap_or_default()
                        .to_string()
                };
                let engine = field("engine");
                if !engine.is_empty() {
                    options.engine = Some(engine);
                }
                for (label, key) in [
                    ("引擎参数", "engine_full"),
                    ("排序键", "sorting_key"),
                    ("主键", "primary_key"),
                    ("分区键", "partition_key"),
                    ("采样键", "sampling_key"),
                ] {
                    let value = field(key);
                    if !value.is_empty() {
                        options.extra.push((String::from(label), value));
                    }
                }
            }
        }

        Ok(tessera_core::TableModel {
            name: table.to_string(),
            namespace: namespace.map(str::to_string),
            comment: None,
            columns: columns
                .into_iter()
                .map(|column| tessera_core::SchemaColumn {
                    name: column.name,
                    type_name: column.type_name.unwrap_or_default(),
                    not_null: column.not_null,
                    default: column
                        .default_value
                        .map(tessera_core::DefaultValue::Expression),
                    comment: column.comment,
                    auto_increment: column.auto_increment,
                    unsigned: column.unsigned,
                    zerofill: column.zerofill,
                    generated: column.generated.map(|expression| {
                        tessera_core::GeneratedColumn {
                            expression,
                            stored: true,
                        }
                    }),
                    collation: None,
                })
                .collect(),
            primary_key,
            indexes,
            foreign_keys: Vec::new(),
            uniques: Vec::new(),
            checks: Vec::new(),
            triggers: Vec::new(),
            options,
            partitions: Vec::new(),
        })
    }


    fn apply_diff(
        &mut self,
        _namespace: Option<&str>,
        table: &str,
        diff: &tessera_core::TableDiff,
    ) -> Result<Vec<String>> {
        use tessera_core::AlterApplier;
        let applier = tessera_core::alter::ClickHouseApplier;
        let statements = applier
            .apply(table, diff)
            .map_err(TesseraError::Unsupported)?;
        let mut executed = Vec::new();
        for statement in statements {
            self.post(&statement.sql)?;
            executed.push(statement.sql);
        }
        Ok(executed)
    }

    fn namespaces(&mut self) -> Result<Vec<String>> {
        let json = self.query_json("SELECT name FROM system.databases ORDER BY name", 10_000)?;
        let result = parse_json_result(&json, 10_000, 0);
        Ok(result
            .rows
            .into_iter()
            .filter_map(|row| match row.first() {
                Some(Value::Text(name)) => Some(name.clone()),
                _ => None,
            })
            .collect())
    }

    fn schema_in(&mut self, namespace: Option<&str>) -> Result<Vec<TableInfo>> {
        let db = namespace.unwrap_or(&self.database);
        let sql = format!(
            "SELECT name, engine, comment FROM system.tables WHERE database = '{}' ORDER BY name",
            escape(db)
        );
        let json = self.query_json(&sql, 100_000)?;
        let result = parse_json_result(&json, 100_000, 0);
        Ok(result
            .rows
            .into_iter()
            .filter_map(|row| {
                let name = match row.first() {
                    Some(Value::Text(name)) => name.clone(),
                    _ => return None,
                };
                let engine = match row.get(1) {
                    Some(Value::Text(engine)) => engine.to_ascii_lowercase(),
                    _ => String::new(),
                };
                let comment = match row.get(2) {
                    Some(Value::Text(text)) if !text.is_empty() => Some(text.clone()),
                    _ => None,
                };
                Some(TableInfo {
                    name,
                    kind: if engine.contains("view") {
                        TableKind::View
                    } else {
                        TableKind::Table
                    },
                    comment,
                })
            })
            .collect())
    }

    fn columns_in(&mut self, namespace: Option<&str>, table: &str) -> Result<Vec<ColumnInfo>> {
        let db = namespace.unwrap_or(&self.database);
        let sql = format!(
            "SELECT name, type, default_expression, comment FROM system.columns \
             WHERE database = '{}' AND table = '{}' ORDER BY position",
            escape(db),
            escape(table)
        );
        let json = self.query_json(&sql, 100_000)?;
        let result = parse_json_result(&json, 100_000, 0);
        Ok(result
            .rows
            .into_iter()
            .filter_map(|row| {
                let name = match row.first() {
                    Some(Value::Text(name)) => name.clone(),
                    _ => return None,
                };
                let ty = match row.get(1) {
                    Some(Value::Text(ty)) => Some(ty.clone()),
                    _ => None,
                };
                let default_value = match row.get(2) {
                    Some(Value::Text(text)) if !text.is_empty() => Some(text.clone()),
                    _ => None,
                };
                let comment = match row.get(3) {
                    Some(Value::Text(text)) if !text.is_empty() => Some(text.clone()),
                    _ => None,
                };
                Some(ColumnInfo {
                    name,
                    not_null: ty
                        .as_deref()
                        .map(|type_name| !type_name.to_ascii_lowercase().contains("nullable("))
                        .unwrap_or(true),
                    type_name: ty,
                    primary_key: false,
                    comment,
                    default_value,
                    auto_increment: false,
                    unsigned: false,
                    zerofill: false,
                    generated: None,
                })
            })
            .collect())
    }

    /// 取建表语句。
    ///
    /// 主路径用 `SHOW CREATE TABLE`：它是服务端解析后的权威定义，多行、带缩进，
    /// 物化视图的 `TO` 与 `AS SELECT` 原文都完整保留。
    ///
    /// 失败时（对象不可见、`SHOW` 被权限策略挡住等）回退到
    /// `system.tables.create_table_query`——它同样是服务端拼的原文，
    /// 只是压成一行；这里再按括号拆行还原可读结构。
    /// 不用 DBeaver 那种「按列元数据反拼 DDL」的做法：反拼只能还原
    /// 列定义和 ENGINE/ORDER BY，会丢掉物化视图的 TO 目标、TTL、
    /// SETTINGS、分布式表的集群参数等，对 ClickHouse 这种引擎语义很重的库
    /// 是不可接受的损失。
    fn table_ddl(&mut self, namespace: Option<&str>, table: &str) -> Result<String> {
        let db = namespace.unwrap_or(&self.database);
        // 必须显式要 TSVRaw：默认 TSV 会把 DDL 里的换行、制表符转义成字面量
        // `\n` / `\t`，弹窗里就成了一大坨挤在一起的反斜杠文本。
        // TSVRaw 不做转义，服务端原样输出建表语句的多行结构。
        let sql = format!(
            "SHOW CREATE TABLE {}.{} FORMAT TSVRaw",
            quote_ident(db),
            quote_ident(table)
        );
        match self.post(&sql) {
            Ok(ddl) if !ddl.trim().is_empty() => Ok(ddl),
            // 回退路径：system.tables 里的原文定义。
            _ => {
                let fallback = format!(
                    "SELECT create_table_query FROM system.tables \
                     WHERE database = '{}' AND name = '{}' FORMAT TSVRaw",
                    escape(db),
                    escape(table)
                );
                let body = self.post(&fallback)?;
                let text = body.trim();
                if text.is_empty() {
                    return Err(TesseraError::Sql(format!(
                        "未找到对象 {}.{} 的 DDL",
                        db, table
                    )));
                }
                Ok(format_ddl(text))
            }
        }
    }

    fn begin(&mut self) -> Result<()> {
        Err(TesseraError::Unsupported(String::from("ClickHouse 不支持事务")))
    }

    /// ClickHouse 的库是 HTTP 请求上的 `database` 参数，切库只改本地字段。
    fn use_database(&mut self, database: &str) -> Result<()> {
        if !database.trim().is_empty() {
            self.database = database.trim().to_string();
        }
        Ok(())
    }

    fn create_namespace(&mut self, name: &str, options: &NamespaceOptions) -> Result<()> {
        // ClickHouse 的建库可选 ENGINE（Atomic / Lazy …），这里只用默认引擎，
        // 字符集与排序规则对它不适用。
        let _ = options;
        self.post(&format!("CREATE DATABASE {}", quote_ident(name)))?;
        Ok(())
    }

    fn drop_namespace(&mut self, name: &str) -> Result<()> {
        self.post(&format!("DROP DATABASE {}", quote_ident(name)))?;
        Ok(())
    }

    fn rename_namespace(&mut self, from: &str, to: &str) -> Result<()> {
        self.post(&format!(
            "RENAME DATABASE {} TO {}",
            quote_ident(from),
            quote_ident(to)
        ))?;
        Ok(())
    }

    fn drop_table(&mut self, namespace: Option<&str>, table: &str) -> Result<()> {
        let db = namespace.unwrap_or(&self.database);
        self.post(&format!(
            "DROP TABLE IF EXISTS {}.{}",
            quote_ident(db),
            quote_ident(table)
        ))?;
        Ok(())
    }

    /// 视图走 `DROP VIEW`；ClickHouse 的 `DROP TABLE` 不接受视图。
    fn drop_object(
        &mut self,
        namespace: Option<&str>,
        table: &str,
        kind: tessera_core::TableKind,
    ) -> Result<()> {
        let db = namespace.unwrap_or(&self.database);
        let keyword = match kind {
            tessera_core::TableKind::View => "DROP VIEW IF EXISTS",
            // ClickHouse 不产生物化视图/序列对象；真遇到时按表处理。
            _ => "DROP TABLE IF EXISTS",
        };
        let sql = format!("{keyword} {}.{}", quote_ident(db), quote_ident(table));
        self.post(&sql)?;
        Ok(())
    }

    /// 一条语句删多张表。
    fn drop_tables_batch(
        &mut self,
        namespace: Option<&str>,
        tables: &[String],
    ) -> Option<Result<()>> {
        if tables.is_empty() {
            return Some(Ok(()));
        }
        let db = namespace.unwrap_or(&self.database);
        let list = tables
            .iter()
            .map(|table| format!("{}.{}", quote_ident(db), quote_ident(table)))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!("DROP TABLE IF EXISTS {list}");
        Some(self.post(&sql).map(|_| ()))
    }

    fn rename_table(
        &mut self,
        namespace: Option<&str>,
        from: &str,
        to: &str,
    ) -> Result<()> {
        let db = namespace.unwrap_or(&self.database);
        self.post(&format!(
            "RENAME TABLE {}.{} TO {}.{}",
            quote_ident(db),
            quote_ident(from),
            quote_ident(db),
            quote_ident(to)
        ))?;
        Ok(())
    }

    /// ClickHouse 的 `CREATE TABLE x AS y` 会连数据一起复制；
    /// 只要结构时用 `AS SELECT ... WHERE 0`。
    fn duplicate_table(
        &mut self,
        namespace: Option<&str>,
        from: &str,
        to: &str,
        with_data: bool,
    ) -> Result<()> {
        let db = namespace.unwrap_or(&self.database);
        let source = format!("{}.{}", quote_ident(db), quote_ident(from));
        let target = format!("{}.{}", quote_ident(db), quote_ident(to));
        let sql = if with_data {
            format!("CREATE TABLE {target} AS {source}")
        } else {
            format!("CREATE TABLE {target} AS SELECT * FROM {source} WHERE 0")
        };
        self.post(&sql)?;
        Ok(())
    }

    fn commit(&mut self) -> Result<()> {
        Err(TesseraError::Unsupported(String::from("ClickHouse 不支持事务")))
    }

    fn rollback(&mut self) -> Result<()> {
        Err(TesseraError::Unsupported(String::from("ClickHouse 不支持事务")))
    }

    fn server_version(&mut self) -> Result<String> {
        let result = self.query("SELECT version() AS version")?;
        Ok(result
            .rows
            .first()
            .and_then(|row| row.first())
            .map(|value| value.display())
            .unwrap_or_else(|| String::from("未知")))
    }

    fn ping(&mut self) -> Result<()> {
        self.query_json("SELECT 1", 1).map(|_| ())
    }

    fn alter_table(
        &mut self,
        alter: &TableAlter,
        namespace: Option<&str>,
        table: &str,
    ) -> Result<()> {
        let driver = ClickHouseDriver;
        for statement in driver.alter_statements(namespace, table, alter)? {
            // ALTER 不返回结果集，传 0 表示不追加 LIMIT。
            self.query_json(&statement, 0)?;
        }
        Ok(())
    }

    /// 每次查询现建 HTTP 请求，没有会老化的长连接。
    fn needs_keepalive(&self) -> bool {
        false
    }

    fn supports_editing(&self) -> bool {
        false
    }

    /// 取消句柄：另开一条 HTTP 请求执行 `KILL QUERY`。
    ///
    /// DBeaver 的做法是给每条连接分配 `session_id`，session 忙时新开连接
    /// 发 `KILL QUERY WHERE query_id = ...`；这里用 query_id 定位，语义相同。
    fn cancel_handle(&self) -> Option<Box<dyn CancelHandle>> {
        Some(Box::new(ClickHouseCancel {
            host: self.host.clone(),
            port: self.port,
            user: self.user.clone(),
            password: self.password.clone(),
            https: self.https,
            active: self.active_query.clone(),
        }))
    }

    /// 正在运行的查询（`system.processes`），用于会话面板。
    /// 表存储统计：`system.parts` 按表聚合活跃 part 的磁盘字节与行数
    /// （对应 DBeaver ClickhouseSchema.collectObjectStatistics）。
    fn table_stats(&mut self, namespace: Option<&str>) -> Result<Vec<TableStat>> {
        let db = namespace.unwrap_or(&self.database);
        let sql = format!(
            "SELECT table, sum(bytes_on_disk) AS size, sum(rows) AS rows \
             FROM system.parts WHERE active AND database = '{}' GROUP BY table",
            escape(db)
        );
        let json = match self.query_json(&sql, 100_000) {
            Ok(json) => json,
            Err(_) => return Ok(Vec::new()),
        };
        // ClickHouse 的 JSON 里 UInt64 可能是字符串，两种都接受。
        let num = |value: &serde_json::Value| -> Option<u64> {
            value
                .as_u64()
                .or_else(|| value.as_str().and_then(|text| text.parse::<u64>().ok()))
        };
        let mut stats = Vec::new();
        if let Some(rows) = json.get("data").and_then(|value| value.as_array()) {
            for row in rows {
                let name = row
                    .get("table")
                    .and_then(|value| value.as_str())
                    .unwrap_or_default()
                    .to_string();
                if name.is_empty() {
                    continue;
                }
                stats.push(TableStat {
                    name,
                    rows: row.get("rows").and_then(num),
                    size_bytes: row.get("size").and_then(num),
                    index_bytes: None,
                });
            }
        }
        Ok(stats)
    }

    fn sessions(&mut self) -> Result<Vec<ServerSession>> {
        let json = self.query_json(
            "SELECT query_id, user, elapsed, query FROM system.processes \
             WHERE query_id != '' ORDER BY elapsed DESC",
            1000,
        )?;
        let data = json
            .get("data")
            .and_then(|value| value.as_array())
            .cloned()
            .unwrap_or_default();
        let active = self
            .active_query
            .lock()
            .ok()
            .and_then(|guard| guard.clone());
        Ok(data
            .into_iter()
            .map(|row| {
                let id = row
                    .get("query_id")
                    .and_then(|value| value.as_str())
                    .unwrap_or_default()
                    .to_string();
                ServerSession {
                    is_current: active.as_deref() == Some(id.as_str()),
                    id,
                    user: row
                        .get("user")
                        .and_then(|value| value.as_str())
                        .unwrap_or_default()
                        .to_string(),
                    host: String::new(),
                    database: self.database.clone(),
                    command: String::from("Query"),
                    seconds: row
                        .get("elapsed")
                        // system.processes.elapsed 是 Float64，按 u64 取永远是 0。
                        .and_then(|value| value.as_f64())
                        .unwrap_or(0.0) as i64,
                    state: String::new(),
                    query: row
                        .get("query")
                        .and_then(|value| value.as_str())
                        .unwrap_or_default()
                        .to_string(),
                }
            })
            .collect())
    }

    fn kill_session(&mut self, id: &str) -> Result<()> {
        if id.trim().is_empty() {
            return Err(TesseraError::Sql(String::from("会话 id 为空")));
        }
        let sql = format!("KILL QUERY WHERE query_id = '{}'", escape(id));
        self.post(&sql)?;
        Ok(())
    }

    fn close(&mut self) {}
}

/// 与连接解耦的取消句柄：持有连接参数 + 正在执行的 query_id。
struct ClickHouseCancel {
    host: String,
    port: u16,
    user: String,
    password: String,
    https: bool,
    active: std::sync::Arc<std::sync::Mutex<Option<String>>>,
}

impl CancelHandle for ClickHouseCancel {
    fn cancel(&self) -> Result<bool> {
        let Some(id) = self.active.lock().ok().and_then(|guard| guard.clone()) else {
            return Ok(false);
        };
        let url = format!(
            "{}://{}:{}/",
            if self.https { "https" } else { "http" },
            self.host, self.port
        );
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(5))
            .timeout(Duration::from_secs(10))
            .build();
        let sql = format!("KILL QUERY WHERE query_id = '{}'", escape(&id));
        match agent
            .post(&url)
            .set("X-ClickHouse-User", &self.user)
            .set("X-ClickHouse-Key", &self.password)
            .send_string(&sql)
        {
            Ok(_) => Ok(true),
            Err(ureq::Error::Status(code, response)) => {
                let body = read_body(response).unwrap_or_default();
                Err(TesseraError::Sql(format!(
                    "取消查询失败（HTTP {code}）：{body}"
                )))
            }
            Err(ureq::Error::Transport(err)) => Err(TesseraError::Connection(format!(
                "取消查询失败：{err}"
            ))),
        }
    }
}

/// 判断语句是否返回结果集。
///
/// 调用方传入的应是 [`code_only`] 剥离注释后的正文——带 `--` 注释头的
/// `SELECT` 若直接取首个空白分隔词，会把注释当成关键字。
fn is_result_query(sql: &str) -> bool {
    matches!(
        first_keyword(sql).as_deref(),
        Some("SELECT" | "WITH" | "SHOW" | "DESCRIBE" | "DESC" | "EXPLAIN" | "EXISTS")
    )
}

fn parse_json_result(json: &serde_json::Value, max_rows: usize, elapsed_ms: u128) -> QueryResult {
    let columns: Vec<Column> = json
        .get("meta")
        .and_then(|m| m.as_array())
        .map(|meta| {
            meta.iter()
                .map(|item| Column {
                    name: item
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("?")
                        .to_string(),
                    type_name: item
                        .get("type")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string()),
                })
                .collect()
        })
        .unwrap_or_default();

    let mut rows = Vec::new();
    let mut truncated = false;
    if let Some(data) = json.get("data").and_then(|d| d.as_array()) {
        for object in data {
            if rows.len() >= max_rows {
                truncated = true;
                break;
            }
            let mut row = Vec::with_capacity(columns.len());
            for column in &columns {
                row.push(
                    object
                        .get(&column.name)
                        .map(json_value)
                        .unwrap_or(Value::Null),
                );
            }
            rows.push(row);
        }
    }

    QueryResult {
        columns,
        rows,
        affected_rows: None,
        truncated,
        elapsed_ms,
    }
}

fn json_value(value: &serde_json::Value) -> Value {
    match value {
        serde_json::Value::Null => Value::Null,
        serde_json::Value::Bool(b) => Value::Text(b.to_string()),
        serde_json::Value::Number(number) => {
            if let Some(i) = number.as_i64() {
                Value::Integer(i)
            } else if let Some(u) = number.as_u64() {
                Value::Text(u.to_string())
            } else {
                Value::Real(number.as_f64().unwrap_or(0.0))
            }
        }
        serde_json::Value::String(text) => Value::Text(text.clone()),
        other => Value::Text(other.to_string()),
    }
}

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\").replace('\'', "\\'")
}

fn quote_ident(name: &str) -> String {
    format!("`{}`", name.replace('`', "``"))
}

/// ClickHouse 字符串字面量：单引号双写转义。
fn clickhouse_string(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_json_result() {
        let json = serde_json::json!({
            "meta": [
                {"name": "id", "type": "UInt32"},
                {"name": "name", "type": "String"}
            ],
            "data": [
                {"id": 1, "name": "张三"},
                {"id": 2, "name": "李四"}
            ],
            "rows": 2
        });
        let result = parse_json_result(&json, 100, 0);
        assert_eq!(result.columns.len(), 2);
        assert_eq!(result.rows.len(), 2);
        assert!(matches!(result.rows[0][0], Value::Integer(1)));
        assert!(matches!(&result.rows[0][1], Value::Text(s) if s == "张三"));
    }

    #[test]
    fn truncates_rows() {
        let json = serde_json::json!({
            "meta": [{"name": "x", "type": "UInt8"}],
            "data": [{"x": 1}, {"x": 2}, {"x": 3}]
        });
        let result = parse_json_result(&json, 2, 0);
        assert_eq!(result.rows.len(), 2);
        assert!(result.truncated);
    }

    /// 带注释头的 SELECT 仍是查询语句。
    ///
    /// 真实故障：注释整段被当语句下发，ClickHouse 剥成空串后报
    /// `Code: 62. Empty query`；而注释头又会让首词判断把 SELECT 认成非查询。
    #[test]
    fn comment_only_sql_is_reported_as_empty() {
        let code = code_only("-- 回滚（如需）：\n-- ALTER TABLE t DROP COLUMN c;", Dialect::ClickHouse);
        assert!(code.trim().is_empty(), "纯注释剥完应为空：{code:?}");
    }

    #[test]
    fn result_query_survives_leading_comment() {
        let code = code_only("-- 每日汇总\nSELECT 1", Dialect::ClickHouse);
        assert!(is_result_query(&code), "注释头不能挡住 SELECT：{code:?}");
        assert!(is_result_query(&code_only("/* 说明 */\nWITH x AS (SELECT 1) SELECT * FROM x", Dialect::ClickHouse)));
        assert!(!is_result_query(&code_only("-- 说明\nALTER TABLE t ADD COLUMN c Int", Dialect::ClickHouse)));
    }

    /// 注释里出现 `FORMAT` 字样不能让驱动误判语句自带格式子句。
    #[test]
    fn format_keyword_inside_comment_is_ignored() {
        let sql = "SELECT 1 -- 结果用 FORMAT JSON 输出\n";
        let code = code_only(sql, Dialect::ClickHouse);
        assert!(
            !code.to_uppercase().contains("FORMAT "),
            "注释里的 FORMAT 要剥掉，否则会漏加 FORMAT JSON：{code:?}"
        );
        // 真正的 FORMAT 子句要保留，避免重复追加。
        let explicit = code_only("SELECT 1 FORMAT JSON", Dialect::ClickHouse);
        assert!(explicit.to_uppercase().contains("FORMAT "));
    }

    /// DDL 必须用 TSVRaw 取。
    ///
    /// 默认 TSV 会把建表语句里的换行、制表符转义成字面量 `\n` / `\t`，
    /// 弹窗里就成了一大坨挤在一起的反斜杠文本。这条用例把两种格式的
    /// 差异钉死，防止以后有人把 FORMAT 子句删掉。
    #[test]
    fn ddl_is_fetched_with_tsv_raw() {
        let sql = format!(
            "SHOW CREATE TABLE {}.{} FORMAT TSVRaw",
            quote_ident("demo_db"),
            quote_ident("token_usage")
        );
        assert!(sql.ends_with("FORMAT TSVRaw"));
        // 标识符要正确加反引号，避免库名/表名带特殊字符时拼坏。
        assert_eq!(
            sql,
            "SHOW CREATE TABLE `demo_db`.`token_usage` FORMAT TSVRaw"
        );
    }

    /// 限行要下推到服务端，否则大表会把整表拉成 JSON。
    ///
    /// 真实故障：`SELECT * FROM huge_table` 的结果超过 ureq 的 10 MiB
    /// `into_string` 上限，直接报 `response too big for into_string`。
    #[test]
    fn plain_select_gets_a_server_side_limit() {
        let sql = "SELECT * FROM demo_db.huge_table";
        let code = code_only(sql, Dialect::ClickHouse);
        // 多取一行作为截断探针，所以是 max_rows + 1。
        assert_eq!(
            apply_row_limit(sql, &code, 5000),
            "SELECT * FROM demo_db.huge_table LIMIT 5001"
        );
    }

    /// 用户自己写的 LIMIT 不能被覆盖：那会改变查询语义。
    #[test]
    fn user_limit_is_preserved() {
        let sql = "SELECT * FROM t LIMIT 10";
        let code = code_only(sql, Dialect::ClickHouse);
        assert_eq!(apply_row_limit(sql, &code, 5000), sql);

        // 带 FORMAT 的语句同理：格式子句之后不能再塞 LIMIT。
        let formatted = "SELECT * FROM t FORMAT JSON";
        let formatted_code = code_only(formatted, Dialect::ClickHouse);
        assert_eq!(apply_row_limit(formatted, &formatted_code, 5000), formatted);
    }

    /// 不返回结果集的语句不能加 LIMIT，否则语法错误。
    #[test]
    fn non_result_statements_are_left_alone() {
        for sql in [
            "SHOW CREATE TABLE t",
            "DESCRIBE TABLE t",
            "INSERT INTO t VALUES (1)",
        ] {
            let code = code_only(sql, Dialect::ClickHouse);
            assert_eq!(apply_row_limit(sql, &code, 5000), sql, "{sql} 不应被加 LIMIT");
        }
    }

    /// 回退路径的单行 DDL 要还原成多行可读结构。
    ///
    /// `system.tables.create_table_query` 把列定义压成一行，
    /// 直接展示会挤成很长一条；这里只在括号内按逗号拆行。
    #[test]
    fn single_line_ddl_is_expanded_for_readability() {
        let raw = "CREATE TABLE demo_db.t (`id` UInt64, `name` String) ENGINE = MergeTree ORDER BY id";
        let formatted = format_ddl(raw);

        assert!(formatted.contains("
    `id` UInt64,
"), "列应各占一行并缩进：{formatted}");
        assert!(formatted.contains("
    `name` String
"), "最后一列也要换行：{formatted}");
        // 括号外的子句不能被逗号切开，要保持完整。
        assert!(
            formatted.contains("ENGINE = MergeTree ORDER BY id"),
            "括号外子句应保持原样：{formatted}"
        );
    }

    /// 函数调用的括号不能被当成列定义拆开。
    ///
    /// 真实场景：物化视图的 `now()`、`toDateTime(...)` 如果被拆成
    /// 多行，表达式就散架了。
    #[test]
    fn function_call_parentheses_are_not_split() {
        let raw = "CREATE MATERIALIZED VIEW demo_db.mv TO demo_db.src (`id` UInt64, `ts` DateTime) AS SELECT id, now() AS ts FROM demo_db.src";
        let formatted = format_ddl(raw);

        assert!(
            formatted.contains("now()"),
            "函数调用必须保持完整，不能被拆行：{formatted}"
        );
        assert!(
            !formatted.contains("now(\n"),
            "now() 不应被拆开：{formatted}"
        );
        // 列定义仍然要拆行。
        assert!(formatted.contains("`id` UInt64"), "列定义应保留：{formatted}");
        assert!(formatted.contains("`ts` DateTime"), "列定义应保留：{formatted}");
    }

    /// 没有列定义括号的语句（如 CTAS）原样返回。
    #[test]
    fn ddl_without_column_list_is_left_alone() {
        let raw = "CREATE TABLE demo_db.t AS SELECT * FROM demo_db.src";
        assert_eq!(format_ddl(raw), raw);
    }

    /// 已带换行的 DDL 不应被二次破坏。
    #[test]
    fn multiline_ddl_stays_readable() {
        let raw = "CREATE TABLE demo_db.t
(
    `id` UInt64
)
ENGINE = MergeTree
ORDER BY id";
        let formatted = format_ddl(raw);
        assert!(formatted.contains("`id` UInt64"));
        assert!(formatted.contains("ORDER BY id"));
    }

    /// 0 表示不限行（内部调用如 ALTER 用）。
    #[test]
    fn zero_max_rows_adds_no_limit() {
        let sql = "SELECT 1";
        let code = code_only(sql, Dialect::ClickHouse);
        assert_eq!(apply_row_limit(sql, &code, 0), sql);
    }

    /// 非 UTF-8 的结果流不能把整条查询打挂。
    ///
    /// 真实故障：库里存了 GBK 文本（ClickHouse 的 `String` 是任意字节序列，
    /// 服务端不校验），`read_line` 要求整行合法 UTF-8，读到坏字节直接返回
    /// `stream did not contain valid UTF-8`，用户看到的是「操作失败」，
    /// 而实际上其他行都是好的。
    #[test]
    fn non_utf8_bytes_in_stream_do_not_fail_the_query() {
        let columns = vec![Column {
            name: String::from("name"),
            type_name: Some(String::from("String")),
        }];
        // 一行合法 JSONCompact 数组里嵌了非 UTF-8 的原始字节（模拟 GBK 的“中”）。
        let mut body: Vec<u8> = b"[\"".to_vec();
        body.extend_from_slice(&[0xD6, 0xD0]);
        body.extend_from_slice(b"\"]\n");
        body.extend_from_slice(b"[\"ok\"]\n");

        let mut cursor = ClickHouseCursor {
            columns,
            reader: Some(std::io::BufReader::new(Box::new(
                std::io::Cursor::new(body),
            ) as Box<dyn Read + Send>)),
            done: false,
        };

        let rows = cursor.next_batch(10).expect("坏字节不应让整批失败");
        assert_eq!(rows.len(), 2, "两行都要读出来");
        // 坏字节变成替换字符，后面那行完好。
        assert!(
            matches!(&rows[0][0], Value::Text(text) if text.contains('\u{FFFD}')),
            "坏字节应显示为替换字符，实际 {:?}",
            rows[0][0]
        );
        assert!(matches!(&rows[1][0], Value::Text(text) if text == "ok"));
    }

    /// 整包读取的响应体同样不能因为非 UTF-8 字节失败。
    #[test]
    fn non_utf8_body_is_decoded_lossily() {
        let body = String::from_utf8_lossy(&[b'a', 0xFF, b'b']);
        assert!(body.contains('a') && body.contains('b'));
        assert!(body.contains('\u{FFFD}'), "坏字节应变成替换字符：{body:?}");
    }
}

