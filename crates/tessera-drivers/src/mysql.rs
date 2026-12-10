use mysql::consts::ColumnType;
use mysql::prelude::Queryable;
use mysql::{OptsBuilder, Pool, Value as MyValue};
use tessera_core::{
    Column, ColumnDef, ColumnInfo, Connection, ConnectionForm, ConnectionProfile, DbUser,
    Driver, ExplainOptions, ForeignKeyInfo, Grant, NamespaceOptions, QueryOptions, QueryResult,
    Result, RoutineInfo, RoutineKind, RoutineSource, SchemaGraph, ServerSession, SslMode,
    TableAlter, TableCatalog, TableInfo, TableKind, TableStat, TesseraError, Value,
    AlterCapabilities, SchemaCapabilities,
};
use tessera_core::driver::CATALOG_TABLE_LIMIT;
use tessera_core::{body_line_offset, routine::normalize_newlines};
use std::collections::HashMap;
use std::time::Instant;

/// `information_schema.TABLES` 的一行：表名、估算行数、数据大小、索引大小。
type TableStatRow = (String, Option<u64>, Option<u64>, Option<u64>);
/// information_schema.EVENTS 的一行：名称 / 定义者 / 状态 / 类型 / 调度 / 开始 / 结束。
type EventRow = (
    String,
    String,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
);
/// information_schema.ROUTINES 的一行：名称 / 类型 / 返回类型 / 注释 / 参数签名。
type RoutineRow = (String, String, Option<String>, Option<String>, String);

/// 渲染 MySQL 的列定义片段（`ADD COLUMN` / `MODIFY COLUMN` 共用）。
fn mysql_column_def(driver: &MySqlDriver, column: &ColumnDef) -> String {
    let mut out = format!("{} {}", driver.quote_ident(&column.name), column.type_name);
    // UNSIGNED / ZEROFILL 必须紧跟在类型后面，顺序不能变。
    if column.unsigned {
        out.push_str(" UNSIGNED");
    }
    if column.zerofill {
        out.push_str(" ZEROFILL");
    }
    if column.not_null {
        out.push_str(" NOT NULL");
    } else {
        out.push_str(" NULL");
    }
    if let Some(default) = column.default_value.as_deref() {
        if !default.trim().is_empty() {
            out.push_str(" DEFAULT ");
            out.push_str(default.trim());
        }
    }
    if column.auto_increment {
        out.push_str(" AUTO_INCREMENT");
    }
    if let Some(comment) = column.comment.as_deref() {
        if !comment.trim().is_empty() {
            out.push_str(" COMMENT ");
            out.push_str(&driver.quote_string(comment));
        }
    }
    out
}

pub struct MySqlDriver;

impl Driver for MySqlDriver {
    fn name(&self) -> &'static str {
        "mysql"
    }

    fn display_name(&self) -> &'static str {
        "MySQL / MariaDB"
    }

    fn default_port(&self) -> u16 {
        3306
    }

    /// MySQL 必须有用户名（`mysql` crate 不接受空用户），初始库放到「数据库」页。
    fn connection_form(&self) -> ConnectionForm {
        ConnectionForm::user_password("root")
    }

    fn quote_ident(&self, name: &str) -> String {
        format!("`{}`", name.replace('`', "``"))
    }

    /// MySQL 默认把反斜杠当转义符，字符串字面量要同时转义 `\` 和 `'`。
    fn quote_string(&self, text: &str) -> String {
        let escaped = text.replace('\\', "\\\\").replace('\'', "\\'");
        format!("'{escaped}'")
    }

    fn supports_sessions(&self) -> bool {
        true
    }

    fn supports_maintenance(&self) -> bool {
        true
    }

    /// MySQL 的库和表都能建、删、改名，也能整库导出/导入 SQL。
    fn schema_capabilities(&self) -> SchemaCapabilities {
        SchemaCapabilities {
            // Navicat 把事件 / 表空间放在「其它」里（手册 p50）。
            has_events: true,
            has_tablespaces: true,
            // 存储过程 / 函数：information_schema.ROUTINES + SHOW CREATE。
            has_routines: true,
            ..SchemaCapabilities::SQL
        }
    }

    /// MySQL 的表设计器支持全套列操作。
    fn alter_capabilities(&self) -> AlterCapabilities {
        AlterCapabilities::MYSQL
    }

    /// MySQL 的 `EXPLAIN FORMAT=JSON` 给出结构化的执行计划，
    /// 比默认的表格输出更适合渲染成树。
    ///
    /// MySQL 没有 PostgreSQL 那套 `ANALYZE / BUFFERS / WAL` 选项，
    /// 所以忽略 `options`。
    fn explain_sql(&self, sql: &str, _options: &ExplainOptions) -> String {
        format!("EXPLAIN FORMAT=JSON {sql}")
    }

    /// 先关外键检查，再显式声明字符集。
    ///
    /// 默认**不写 `USE`**：脚本要能导进任意库（导入时由「运行 SQL 文件」
    /// 先切到目标库）。只有调用方显式要求带库前缀时才会写。
    fn dump_preamble(&self, namespace: Option<&str>) -> String {
        let mut out = String::from("SET NAMES utf8mb4;\nSET FOREIGN_KEY_CHECKS = 0;\n");
        if let Some(db) = namespace {
            out.push_str(&format!(
                "USE `{}`;\n",
                db.replace('`', "``")
            ));
        }
        out
    }

    fn dump_epilogue(&self) -> String {
        String::from("SET FOREIGN_KEY_CHECKS = 1;\n")
    }

    /// MySQL 的列定义：`name type [NOT NULL] [DEFAULT x] [COMMENT 'x']`。
    fn alter_statements(
        &self,
        namespace: Option<&str>,
        table: &str,
        alter: &TableAlter,
    ) -> Result<Vec<String>> {
        let qualified = self.qualified(namespace, table);
        let mut statements: Vec<String> = Vec::new();

        // 新增自增列有个顺序陷阱：MySQL 在解析 `ADD COLUMN ... AUTO_INCREMENT`
        // 时就要求该列已经是键，而此时主键还没加上。所以拆三步走：
        //   1. ADD COLUMN（先不带 AUTO_INCREMENT）
        //   2. ADD PRIMARY KEY
        //   3. MODIFY COLUMN 补回 AUTO_INCREMENT
        let adds_auto_increment = alter.add.iter().any(|column| column.auto_increment);
        let primary_changed = alter.old_primary_key != alter.new_primary_key;
        let staged_auto_increment = adds_auto_increment && primary_changed;

        let mut clauses: Vec<String> = Vec::new();
        for column in &alter.add {
            if staged_auto_increment && column.auto_increment {
                // 第一步先去掉 AUTO_INCREMENT，等主键加好再补。
                let mut stripped = column.clone();
                stripped.auto_increment = false;
                clauses.push(format!("ADD COLUMN {}", mysql_column_def(self, &stripped)));
            } else {
                clauses.push(format!("ADD COLUMN {}", mysql_column_def(self, column)));
            }
        }
        for column in &alter.modify {
            clauses.push(format!(
                "MODIFY COLUMN {}",
                mysql_column_def(self, column)
            ));
        }
        for name in &alter.drop {
            clauses.push(format!("DROP COLUMN {}", self.quote_ident(name)));
        }

        // 主键变更；staged 模式下不在第一条里做。
        if primary_changed && !staged_auto_increment {
            if !alter.old_primary_key.is_empty() {
                clauses.push(String::from("DROP PRIMARY KEY"));
            }
            if !alter.new_primary_key.is_empty() {
                let keys: Vec<String> = alter
                    .new_primary_key
                    .iter()
                    .map(|name| self.quote_ident(name))
                    .collect();
                clauses.push(format!("ADD PRIMARY KEY ({})", keys.join(", ")));
            }
        }

        if !clauses.is_empty() {
            statements.push(format!("ALTER TABLE {qualified} {}", clauses.join(", ")));
        }

        if staged_auto_increment {
            // 第二步：主键。
            let mut primary: Vec<String> = Vec::new();
            if !alter.old_primary_key.is_empty() {
                primary.push(String::from("DROP PRIMARY KEY"));
            }
            if !alter.new_primary_key.is_empty() {
                let keys: Vec<String> = alter
                    .new_primary_key
                    .iter()
                    .map(|name| self.quote_ident(name))
                    .collect();
                primary.push(format!("ADD PRIMARY KEY ({})", keys.join(", ")));
            }
            if !primary.is_empty() {
                statements.push(format!("ALTER TABLE {qualified} {}", primary.join(", ")));
            }
            // 第三步：把 AUTO_INCREMENT 补回去。
            for column in alter.add.iter().filter(|c| c.auto_increment) {
                statements.push(format!(
                    "ALTER TABLE {qualified} MODIFY COLUMN {}",
                    mysql_column_def(self, column)
                ));
            }
        }

        Ok(statements)
    }

    fn supports_tls(&self) -> bool {
        true
    }

    fn connect(&self, profile: &ConnectionProfile) -> Result<Box<dyn Connection>> {
        if profile.use_http {
            return crate::http_tunnel::connect(profile, crate::http_tunnel::TunnelDialect::MySql);
        }
        let (host, port, tunnel) = crate::ssh::prepare(profile)?;
        let mode = profile.ssl_mode();
        let ssl = crate::tls::mysql_ssl_opts(profile)?;
        let conn = match open(&host, port, profile, ssl) {
            Ok(conn) => conn,
            // PREFERRED：仅当服务端不支持 TLS 且用户没配证书时退回明文，
            // 与 libmysqlclient 的 opportunistic TLS 一致；证书配置错误不降级。
            Err(err) if mode == SslMode::Prefer && can_fall_back(profile, &err) => {
                open(&host, port, profile, None).map_err(|_| err)?
            }
            Err(err) => return Err(err),
        };
        let mut conn = MySqlConnection {
            conn,
            in_transaction: false,
            _tunnel: tunnel,
            local_host: host,
            local_port: port,
            profile: profile.clone(),
            thread_id: None,
        };
        // 连接建立时把会话 id 查出来存好：取消句柄只有 &self，查不了。
        let cached: Option<Option<u64>> = conn
            .conn
            .query_first("SELECT CONNECTION_ID()")
            .ok();
        conn.thread_id = cached.flatten();
        Ok(Box::new(conn))
    }
}

/// PREFERRED 的明文回退条件：没有显式证书配置，且失败原因是服务端不支持 TLS。
fn can_fall_back(profile: &ConnectionProfile, error: &TesseraError) -> bool {
    profile.ssl_ca.trim().is_empty()
        && profile.ssl_cert.trim().is_empty()
        && profile.ssl_key.trim().is_empty()
        && error.to_string().contains("does not have this capability")
}

/// 建立一条 MySQL 连接；`ssl` 为 `None` 表示明文。
fn open(
    host: &str,
    port: u16,
    profile: &ConnectionProfile,
    ssl: Option<mysql::SslOpts>,
) -> Result<mysql::PooledConn> {
    let opts = OptsBuilder::new()
        .ip_or_hostname(Some(host))
        .tcp_port(port)
        .user(if profile.user.trim().is_empty() {
            None
        } else {
            Some(profile.user.as_str())
        })
        .pass(Some(profile.password()))
        .db_name(if profile.database.is_empty() {
            None
        } else {
            Some(profile.database.as_str())
        })
        .ssl_opts(ssl);
    let pool = Pool::new(opts).map_err(|e| TesseraError::Connection(e.to_string()))?;
    let mut conn = pool
        .get_conn()
        .map_err(|e| TesseraError::Connection(e.to_string()))?;
    // 显式声明客户端字符集，避免中文被按 latin1 转码。
    conn.query_drop("SET NAMES utf8mb4")
        .map_err(|e| TesseraError::Connection(e.to_string()))?;
    // 元数据锁（MDL）默认等一年（`lock_wait_timeout` = 31536000 秒）。
    // 只要还有别的会话持有这张表的元数据锁——另一个标签页开着表数据页、
    // 某个事务读过它没提交——`DROP TABLE` 就会一直挂在那里。
    // 会话线程是单线程的，一条语句挂住，后面排队的刷新命令永远执行不到，
    // 界面就停在「加载中」。这里压到一个用户能接受的等待上限。
    conn.query_drop(format!("SET SESSION lock_wait_timeout = {LOCK_WAIT_TIMEOUT_SECS}"))
        .map_err(|e| TesseraError::Connection(e.to_string()))?;
    Ok(conn)
}

/// `DROP` / `ALTER` 等 DDL 等元数据锁的上限（秒）。
///
/// 取 15 秒：正常情况下删表是毫秒级的事，等这么久还没拿到锁，
/// 说明确实有别的会话占着表，早点报错比让用户对着转圈干等有用。
const LOCK_WAIT_TIMEOUT_SECS: u32 = 15;

pub struct MySqlConnection {
    conn: mysql::PooledConn,
    in_transaction: bool,
    _tunnel: Option<crate::ssh::SshTunnel>,
    /// 连接实际使用的地址（SSH 隧道下是本地转发端口），取消句柄要用。
    local_host: String,
    local_port: u16,
    /// 建立连接用的参数。取消句柄要用它另开一条连接发 `KILL QUERY`。
    profile: ConnectionProfile,
    /// 服务端会话 id，连接建立时查一次并缓存。
    ///
    /// `cancel_handle` 只拿得到 `&self`，不能现查，所以必须提前存好。
    thread_id: Option<u64>,
}

/// `information_schema.KEY_COLUMN_USAGE` 里一条外键记录的形状。
type FkRow = (
    String,         // 约束名
    String,         // 本表列
    Option<String>, // 被引用 schema
    Option<String>, // 被引用表
    Option<String>, // 被引用列
);

/// `information_schema.columns` 里一列的形状。
#[allow(clippy::type_complexity)]
type ColumnRow = (
    String,         // column_name
    String,         // column_type
    String,         // is_nullable
    String,         // column_key
    Option<String>, // column_comment
    Option<String>, // column_default
    Option<String>, // extra
    Option<String>, // generation_expression
);

/// 整库查询列时多带一个 `table_name`，排在最前面。
#[allow(clippy::type_complexity)]
type CatalogRow = (
    String, // table_name
    String,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

/// 把 `information_schema.columns` 的一行转成列信息。
///
/// EXTRA 里带 auto_increment / generated，COLUMN_TYPE 里带 unsigned / zerofill：
/// 这两项是 MySQL 设计器的关键属性，不能丢。
fn column_info(
    (name, ty, nullable, key, comment, default_value, extra, generated): ColumnRow,
) -> ColumnInfo {
    let extra_lower = extra.unwrap_or_default().to_ascii_lowercase();
    let ty_lower = ty.to_ascii_lowercase();
    ColumnInfo {
        name,
        // UNSIGNED / ZEROFILL 已经从 type_name 里拆出来，
        // 设计器分开显示，拼 DDL 时再合回去。
        type_name: Some(strip_numeric_modifiers(&ty)),
        not_null: nullable.eq_ignore_ascii_case("NO"),
        primary_key: key.eq_ignore_ascii_case("PRI"),
        comment: comment.filter(|c| !c.is_empty()),
        default_value,
        auto_increment: extra_lower.contains("auto_increment"),
        unsigned: ty_lower.contains("unsigned"),
        zerofill: ty_lower.contains("zerofill"),
        generated: generated.filter(|g| !g.trim().is_empty()),
    }
}

/// 整库查询外键时多带一个 `TABLE_NAME`，排在最前面。
type GraphFkRow = (
    String,         // TABLE_NAME
    String,         // 约束名
    String,         // 本表列
    Option<String>, // 被引用 schema
    Option<String>, // 被引用表
    Option<String>, // 被引用列
);

/// `information_schema.PROCESSLIST` 一行的形状。
///
/// 单独起名是为了让 `sessions()` 的返回类型可读：直接写元组会在
/// 类型推断失败时报出一串难看的嵌套尖括号。
type ProcessRow = (
    u64,            // ID
    String,         // USER
    String,         // HOST
    Option<String>, // DB
    String,         // COMMAND
    u64,            // TIME
    String,         // STATE
    Option<String>, // INFO
);

/// 允许出现在 `GRANT` / `REVOKE` 里的权限名。
///
/// 白名单而不是转义：权限名是关键字，不能加引号；只放行这些已知的，
/// 其余一律拒绝，避免把任意文本拼进语句。
const SAFE_PRIVILEGES: &[&str] = &[
    "ALL PRIVILEGES",
    "SELECT",
    "INSERT",
    "UPDATE",
    "DELETE",
    "CREATE",
    "DROP",
    "ALTER",
    "INDEX",
    "REFERENCES",
    "CREATE VIEW",
    "SHOW VIEW",
    "TRIGGER",
    "EXECUTE",
    "CREATE ROUTINE",
    "ALTER ROUTINE",
    "GRANT OPTION",
    "USAGE",
];

fn safe_privilege(privilege: &str) -> Result<String> {
    let upper = privilege.trim().to_ascii_uppercase();
    // 允许逗号分隔的多项，逐项校验。
    let mut checked = Vec::new();
    for part in upper.split(',') {
        let part = part.trim();
        if !SAFE_PRIVILEGES.contains(&part) {
            return Err(TesseraError::Unsupported(format!("不支持的权限名: {part}")));
        }
        checked.push(part);
    }
    Ok(checked.join(", "))
}

/// 用户写成 `'user'@'host'`；只给用户名时默认 `%`。
fn quote_grantee(grantee: &str) -> String {
    let escaped = grantee.replace('\'', "''");
    if let Some((user, host)) = escaped.split_once('@') {
        format!("'{user}'@'{host}'")
    } else {
        format!("'{escaped}'@'%'")
    }
}

/// 解析 `SHOW GRANTS` 的一行。
fn parse_mysql_grant(line: &str) -> Option<Grant> {
    // GRANT <priv> ON <object> TO <grantee>[ WITH GRANT OPTION]
    let rest = line.strip_prefix("GRANT ")?;
    let (privilege, rest) = rest.split_once(" ON ")?;
    let (object, rest) = rest.split_once(" TO ")?;
    let (grantee, tail) = match rest.split_once(" WITH GRANT OPTION") {
        Some((grantee, tail)) => (grantee, tail),
        None => (rest, ""),
    };
    Some(Grant {
        grantee: grantee.trim().to_string(),
        object: object.trim().to_string(),
        privilege: privilege.trim().to_string(),
        grantable: !tail.is_empty() || line.contains("WITH GRANT OPTION"),
    })
}

/// MySQL 的取消句柄：另开一条连接执行 `KILL QUERY`。
///
/// `KILL QUERY` 只能由另一条连接发出，所以在原连接阻塞时也能生效。
/// 句柄持有建立连接所需的全部参数，不引用原连接。
struct MySqlCancelHandle {
    profile: ConnectionProfile,
    thread_id: u64,
    /// 连接实际使用的地址：SSH 隧道下是本地转发端口，不能拿
    /// `profile.host/port` 直连（那会连到用户网络里的另一条路径）。
    host: String,
    port: u16,
}

impl tessera_core::CancelHandle for MySqlCancelHandle {
    fn cancel(&self) -> Result<bool> {
        // 取消用的连接走与原连接相同的地址；隧道由原连接持有，
        // 原连接还在时本地转发端口仍然可用。
        // 直连失败时返回 false，由调用方退到「断开连接」。
        let mut conn = open(
            &self.host,
            self.port,
            &self.profile,
            crate::tls::mysql_ssl_opts(&self.profile)?,
        )?;
        conn.query_drop(format!("KILL QUERY {}", self.thread_id))
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        Ok(true)
    }
}

impl Connection for MySqlConnection {
    fn query_with(&mut self, sql: &str, options: QueryOptions) -> Result<QueryResult> {
        let start = Instant::now();
        let mut result = self
            .conn
            .query_iter(sql)
            .map_err(|e| TesseraError::Sql(e.to_string()))?;

        let columns_meta: Vec<mysql::Column> = result.columns().as_ref().to_vec();
        if columns_meta.is_empty() {
            let affected = result.affected_rows();
            drop(result);
            return Ok(QueryResult {
                columns: Vec::new(),
                rows: Vec::new(),
                affected_rows: Some(affected),
                truncated: false,
                elapsed_ms: start.elapsed().as_millis(),
            });
        }

        let columns: Vec<Column> = columns_meta
            .iter()
            .map(|c| Column {
                name: c.name_str().to_string(),
                type_name: Some(friendly_type(c.column_type())),
            })
            .collect();

        let mut rows = Vec::new();
        let mut truncated = false;
        for row in &mut result {
            let row = row.map_err(|e| TesseraError::Sql(e.to_string()))?;
            if rows.len() >= options.max_rows {
                truncated = true;
                break;
            }
            let values = row
                .unwrap()
                .into_iter()
                .enumerate()
                .map(|(index, value)| {
                    // 正常情况下行长度等于列数；用 `get` 兜一层，
                    // 畸形结果不该让整个进程崩掉。
                    let column_type = columns_meta
                        .get(index)
                        .map(|c| c.column_type())
                        .unwrap_or(mysql::consts::ColumnType::MYSQL_TYPE_STRING);
                    convert(value, column_type)
                })
                .collect();
            rows.push(values);
        }

        Ok(QueryResult {
            columns,
            rows,
            affected_rows: None,
            truncated,
            elapsed_ms: start.elapsed().as_millis(),
        })
    }

    fn namespaces(&mut self) -> Result<Vec<String>> {
        let rows: Vec<(String,)> = self
            .conn
            .query("SHOW DATABASES")
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        let mut out: Vec<String> = rows.into_iter().map(|(name,)| name).collect();
        out.sort();
        Ok(out)
    }

    /// 长尾对象：事件 / 表空间（Navicat 的「其它」，手册 p50）。
    fn server_objects_in(
        &mut self,
        namespace: Option<&str>,
        kind: tessera_core::server_object::ServerObjectKind,
    ) -> Result<Vec<tessera_core::server_object::ServerObject>> {
        use tessera_core::server_object::{ServerObject, ServerObjectKind};
        match kind {
            ServerObjectKind::Event => {
                let rows: Vec<EventRow> = self
                    .conn
                    .exec(
                        "SELECT EVENT_NAME, DEFINER, STATUS, EVENT_TYPE, \
                         TRIM(CONCAT(COALESCE(INTERVAL_VALUE, ''), ' ', COALESCE(INTERVAL_FIELD, ''))), \
                         DATE_FORMAT(STARTS, '%Y-%m-%d %H:%i:%s'), \
                         DATE_FORMAT(ENDS, '%Y-%m-%d %H:%i:%s') \
                         FROM information_schema.EVENTS \
                         WHERE EVENT_SCHEMA = COALESCE(?, DATABASE()) \
                         ORDER BY EVENT_NAME",
                        (namespace,),
                    )
                    .map_err(|e| TesseraError::Sql(e.to_string()))?;
                Ok(rows
                    .into_iter()
                    .map(|(name, definer, status, ty, schedule, starts, ends)| ServerObject {
                        name,
                        kind,
                        fields: vec![
                            definer,
                            status,
                            ty,
                            schedule,
                            starts.unwrap_or_default(),
                            ends.unwrap_or_default(),
                        ],
                    })
                    .collect())
            }
            ServerObjectKind::Tablespace => {
                // MariaDB 旧版本没有 INNODB_TABLESPACES：读不到就当没有表空间。
                let rows: Vec<(String, String, String, String)> = match self.conn.exec(
                    "SELECT NAME, SPACE_TYPE, STATE, CAST(FILE_SIZE AS CHAR) \
                     FROM information_schema.INNODB_TABLESPACES ORDER BY NAME",
                    (),
                ) {
                    Ok(rows) => rows,
                    Err(_) => return Ok(Vec::new()),
                };
                Ok(rows
                    .into_iter()
                    .map(|(name, space_type, state, size)| ServerObject {
                        name,
                        kind,
                        fields: vec![space_type, state, size],
                    })
                    .collect())
            }
            ServerObjectKind::Extension => Ok(Vec::new()),
            // MySQL 没有自定义类型分类；由 capability 控制不展示。
            ServerObjectKind::Type => Ok(Vec::new()),
        }
    }

    /// 事件的定义语句；表空间没有 SHOW CREATE，明确报不支持。
    fn server_object_ddl(
        &mut self,
        namespace: Option<&str>,
        kind: tessera_core::server_object::ServerObjectKind,
        name: &str,
    ) -> Result<String> {
        use tessera_core::server_object::ServerObjectKind;
        if kind != ServerObjectKind::Event {
            return Err(TesseraError::Unsupported(String::from(
                "MySQL 只有事件能查看定义语句",
            )));
        }
        // 会话未必 USE 了目标库：SHOW CREATE EVENT 必须带库名限定。
        let escaped = name.replace('`', "``");
        let qualified = match namespace {
            Some(db) if !db.is_empty() => {
                format!("`{}`.`{}`", db.replace('`', "``"), escaped)
            }
            _ => format!("`{escaped}`"),
        };
        let result = self.query_with(
            &format!("SHOW CREATE EVENT {qualified}"),
            QueryOptions { max_rows: 1 },
        )?;
        let row = result
            .rows
            .first()
            .ok_or_else(|| TesseraError::Sql(format!("事件不存在: {name}")))?;
        // SHOW CREATE EVENT 的列序是 Event / sql_mode / time_zone / 语句，
        // 按列名取语句，别数下标。
        let at = result
            .columns
            .iter()
            .position(|column| column.name == "SQL_ORIGINAL_STATEMENT")
            .unwrap_or(3);
        Ok(row.get(at).map(|v| v.display()).unwrap_or_default())
    }

    /// 存储过程 / 函数：`information_schema.ROUTINES`，参数签名从
    /// `information_schema.PARAMETERS` 拼出来。
    fn routines_in(&mut self, namespace: Option<&str>) -> Result<Vec<RoutineInfo>> {
        let rows: Vec<RoutineRow> = self
            .conn
            .exec(
                "SELECT r.ROUTINE_NAME, r.ROUTINE_TYPE, r.DTD_IDENTIFIER, \
                        r.ROUTINE_COMMENT, \
                        COALESCE((SELECT GROUP_CONCAT( \
                                    CONCAT(COALESCE(p.PARAMETER_MODE, 'IN'), ' ', \
                                           p.PARAMETER_NAME, ' ', p.DTD_IDENTIFIER) \
                                    ORDER BY p.ORDINAL_POSITION SEPARATOR ', ') \
                                  FROM information_schema.PARAMETERS p \
                                  WHERE p.SPECIFIC_SCHEMA = r.ROUTINE_SCHEMA \
                                    AND p.SPECIFIC_NAME = r.ROUTINE_NAME \
                                    AND p.ROUTINE_TYPE = r.ROUTINE_TYPE \
                                    AND p.ORDINAL_POSITION > 0), '') \
                 FROM information_schema.ROUTINES r \
                 WHERE r.ROUTINE_SCHEMA = COALESCE(?, DATABASE()) \
                 ORDER BY r.ROUTINE_TYPE, r.ROUTINE_NAME",
                (namespace,),
            )
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        Ok(rows
            .into_iter()
            .map(|(name, routine_type, return_type, comment, arguments)| {
                let is_procedure = routine_type.eq_ignore_ascii_case("PROCEDURE");
                let kind = if is_procedure {
                    RoutineKind::Procedure
                } else {
                    RoutineKind::Function
                };
                RoutineInfo {
                    key: format!("{}:{}", kind.as_str(), name),
                    name,
                    kind,
                    // MySQL / MariaDB 的例程只有 SQL 一种语言。
                    language: String::from("SQL"),
                    arguments,
                    return_type: if is_procedure { None } else { return_type },
                    comment: comment.filter(|value| !value.is_empty()),
                    // MySQL 没有可用的对象 id；调试也只支持 PostgreSQL。
                    oid: 0,
                }
            })
            .collect())
    }

    /// 存储过程 / 函数的定义：`SHOW CREATE PROCEDURE|FUNCTION` 带库名限定。
    fn routine_source(
        &mut self,
        namespace: Option<&str>,
        key: &str,
    ) -> Result<RoutineSource> {
        let (kind, name) = key
            .split_once(':')
            .ok_or_else(|| TesseraError::Sql(format!("无效的函数标识: {key}")))?;
        let (keyword, routine_type) = match kind {
            "procedure" => ("PROCEDURE", "PROCEDURE"),
            "function" => ("FUNCTION", "FUNCTION"),
            _ => {
                return Err(TesseraError::Sql(format!(
                    "无效的函数类型: {kind}（应为 function 或 procedure）"
                )))
            }
        };
        let escaped = name.replace('`', "``");
        let qualified = match namespace {
            Some(db) if !db.is_empty() => {
                format!("`{}`.`{}`", db.replace('`', "``"), escaped)
            }
            _ => format!("`{escaped}`"),
        };
        let result = self.query_with(
            &format!("SHOW CREATE {keyword} {qualified}"),
            QueryOptions { max_rows: 1 },
        )?;
        let row = result
            .rows
            .first()
            .ok_or_else(|| TesseraError::Sql(format!("存储过程或函数不存在: {name}")))?;
        // 列名是 `Create Procedure` / `Create Function`，按前缀找，别数下标。
        let at = result
            .columns
            .iter()
            .position(|column| column.name.starts_with("Create "))
            .unwrap_or(2);
        let ddl = normalize_newlines(&row.get(at).map(|value| value.display()).unwrap_or_default());
        let body: Option<String> = self
            .conn
            .exec(
                "SELECT ROUTINE_DEFINITION FROM information_schema.ROUTINES \
                 WHERE ROUTINE_SCHEMA = COALESCE(?, DATABASE()) \
                   AND ROUTINE_NAME = ? AND ROUTINE_TYPE = ?",
                (namespace, name, routine_type),
            )
            .map_err(|e| TesseraError::Sql(e.to_string()))?
            .into_iter()
            .next()
            .flatten();
        let body = normalize_newlines(&body.unwrap_or_default());
        let body_line_offset = body_line_offset(&ddl, &body);
        Ok(RoutineSource {
            ddl,
            body,
            body_line_offset,
        })
    }

    fn schema_in(&mut self, namespace: Option<&str>) -> Result<Vec<TableInfo>> {
        let rows: Vec<(String, String, Option<String>)> = self
            .conn
            .exec(
                "SELECT table_name, table_type, table_comment FROM information_schema.tables \
                 WHERE table_schema = COALESCE(?, DATABASE()) \
                 ORDER BY table_type, table_name",
                (namespace,),
            )
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        Ok(rows
            .into_iter()
            .map(|(name, kind, comment)| TableInfo {
                name,
                kind: if kind.to_ascii_uppercase().contains("VIEW") {
                    TableKind::View
                } else {
                    TableKind::Table
                },
                comment: comment.filter(|c| !c.is_empty()),
            })
            .collect())
    }

    /// 表存储统计：`information_schema.TABLES` 一次拿整库（对应 DBeaver 的
    /// `SHOW TABLE STATUS`）。行数是 InnoDB 估计值，大小 = 数据 + 索引。
    fn table_stats(&mut self, namespace: Option<&str>) -> Result<Vec<TableStat>> {
        let rows: Vec<TableStatRow> = self
            .conn
            .exec(
                "SELECT table_name, table_rows, data_length, index_length \
                 FROM information_schema.tables \
                 WHERE table_schema = COALESCE(?, DATABASE())",
                (namespace,),
            )
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        Ok(rows
            .into_iter()
            .map(|(name, rows, data, index)| TableStat {
                name,
                rows,
                size_bytes: match (data, index) {
                    (Some(d), Some(i)) => Some(d + i),
                    (Some(d), None) => Some(d),
                    (None, Some(i)) => Some(i),
                    (None, None) => None,
                },
                index_bytes: index,
            })
            .collect())
    }

    fn columns_in(&mut self, namespace: Option<&str>, table: &str) -> Result<Vec<ColumnInfo>> {
        let rows: Vec<ColumnRow> = self
            .conn
            .exec(
                "SELECT column_name, column_type, is_nullable, column_key, column_comment, \
                        column_default, extra, generation_expression \
                 FROM information_schema.columns \
                 WHERE table_schema = COALESCE(?, DATABASE()) AND table_name = ? \
                 ORDER BY ordinal_position",
                (namespace, table),
            )
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        Ok(rows
            .into_iter()
            .map(column_info)
            .collect())
    }

    /// 一条查询取回库下所有表的列：表多时比默认的逐表查询快得多。
    fn catalog_in(&mut self, namespace: Option<&str>) -> Result<(Vec<TableCatalog>, bool)> {
        let tables = self.schema_in(namespace)?;
        let truncated = tables.len() > CATALOG_TABLE_LIMIT;
        let rows: Vec<CatalogRow> = self
            .conn
            .exec(
                "SELECT table_name, column_name, column_type, is_nullable, column_key, \
                        column_comment, column_default, extra, generation_expression \
                 FROM information_schema.columns \
                 WHERE table_schema = COALESCE(?, DATABASE()) \
                 ORDER BY table_name, ordinal_position",
                (namespace,),
            )
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        let mut columns: HashMap<String, Vec<ColumnInfo>> = HashMap::new();
        for (table, name, ty, nullable, key, comment, default_value, extra, generated) in rows {
            columns
                .entry(table)
                .or_default()
                .push(column_info((
                    name,
                    ty,
                    nullable,
                    key,
                    comment,
                    default_value,
                    extra,
                    generated,
                )));
        }
        let catalog = tables
            .into_iter()
            .take(CATALOG_TABLE_LIMIT)
            .map(|table| TableCatalog {
                columns: columns.remove(&table.name).unwrap_or_default(),
                table,
            })
            .collect();
        Ok((catalog, truncated))
    }

    /// 整库结构：列和外键各一条查询。
    fn schema_graph(&mut self, namespace: Option<&str>) -> Result<SchemaGraph> {
        let (catalog, truncated) = self.catalog_in(namespace)?;
        // 与 `foreign_keys` 相同，只是不按表过滤；约束名只在表内唯一，按（表, 约束名）分组。
        let rows: Vec<GraphFkRow> = self
            .conn
            .exec(
                "SELECT TABLE_NAME, CONSTRAINT_NAME, COLUMN_NAME, REFERENCED_TABLE_SCHEMA, \
                        REFERENCED_TABLE_NAME, REFERENCED_COLUMN_NAME \
                 FROM information_schema.KEY_COLUMN_USAGE \
                 WHERE TABLE_SCHEMA = COALESCE(?, DATABASE()) \
                   AND REFERENCED_TABLE_NAME IS NOT NULL \
                 ORDER BY TABLE_NAME, CONSTRAINT_NAME, ORDINAL_POSITION",
                (namespace,),
            )
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        let mut foreign_keys: Vec<(String, ForeignKeyInfo)> = Vec::new();
        for (table, name, column, ref_ns, ref_table, ref_column) in rows {
            let (Some(ref_table), Some(ref_column)) = (ref_table, ref_column) else {
                continue;
            };
            let existing = foreign_keys.iter_mut().find(|(owner, fk)| {
                owner == &table && fk.name.as_deref() == Some(name.as_str())
            });
            match existing {
                Some((_, fk)) => {
                    fk.columns.push(column);
                    fk.ref_columns.push(ref_column);
                }
                None => foreign_keys.push((
                    table,
                    ForeignKeyInfo {
                        name: Some(name),
                        columns: vec![column],
                        ref_table,
                        ref_namespace: ref_ns,
                        ref_columns: vec![ref_column],
                    },
                )),
            }
        }
        Ok(tessera_core::graph_from_catalog(
            catalog,
            truncated,
            foreign_keys,
        ))
    }

    fn table_ddl(&mut self, namespace: Option<&str>, table: &str) -> Result<String> {
        let db = match namespace {
            Some(db) => db.to_string(),
            None => {
                let current: Option<Option<String>> = self
                    .conn
                    .query_first("SELECT DATABASE()")
                    .map_err(|e| TesseraError::Sql(e.to_string()))?;
                current
                    .flatten()
                    .ok_or_else(|| TesseraError::Sql(String::from("未选择数据库")))?
            }
        };
        let sql = format!("SHOW CREATE TABLE `{}`.`{}`", db.replace('`', "``"), table.replace('`', "``"));
        // 表和视图的返回列数不同：表是 (Table, Create Table)，
        // 视图是 (View, Create View, character_set_client, collation_connection)。
        // 按 2 列强转会在视图上直接报错，所以取整行后按第 2 列取值。
        let mut result = self
            .conn
            .query_iter(sql)
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        let mut row = result
            .next()
            .transpose()
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        let ddl: Option<String> = row.as_mut().and_then(|row| row.take(1));
        ddl.ok_or_else(|| TesseraError::Sql(format!("未找到对象 {table} 的 DDL")))
    }

    fn supports_savepoints(&self) -> bool {
        true
    }

    fn begin(&mut self) -> Result<()> {
        self.conn
            .query_drop("START TRANSACTION")
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        self.in_transaction = true;
        Ok(())
    }

    fn commit(&mut self) -> Result<()> {
        self.conn
            .query_drop("COMMIT")
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        self.in_transaction = false;
        Ok(())
    }

    fn rollback(&mut self) -> Result<()> {
        self.conn
            .query_drop("ROLLBACK")
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        self.in_transaction = false;
        Ok(())
    }

    fn in_transaction(&self) -> bool {
        self.in_transaction
    }

    fn server_version(&mut self) -> Result<String> {
        let version: Option<Option<String>> = self
            .conn
            .query_first("SELECT VERSION()")
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        Ok(version.flatten().unwrap_or_else(|| String::from("未知")))
    }

    fn ping(&mut self) -> Result<()> {
        self.conn
            .query_drop("SELECT 1")
            .map_err(|e| TesseraError::Connection(e.to_string()))
    }

    fn users(&mut self) -> Result<Vec<DbUser>> {
        // MySQL 8 起账户信息在 mysql.user；5.7 也兼容。
        let rows: Vec<(String, String, String, String)> = self
            .conn
            .query(
                "SELECT User, Host,                         IF(Super_priv = 'Y', 'Y', 'N'),                         IF(account_locked = 'Y', 'Y', 'N')                  FROM mysql.user ORDER BY User, Host",
            )
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        Ok(rows
            .into_iter()
            .map(|(name, host, super_priv, locked)| DbUser {
                name,
                host,
                superuser: super_priv == "Y",
                // MySQL 的账户只要存在就能登录（除非 locked）。
                can_login: locked != "Y",
                locked: locked == "Y",
            })
            .collect())
    }

    fn grants(&mut self) -> Result<Vec<Grant>> {
        // DBeaver 也是逐用户跑 `SHOW GRANTS`。这里先列出账户再逐个查；
        // 账户多的实例会多几百次往返，但授权页是用户显式打开的，
        // 比只显示当前用户更有用。
        let users: Vec<(String, String)> = self
            .conn
            .query("SELECT User, Host FROM mysql.user ORDER BY User, Host")
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        let mut out = Vec::new();
        for (user, host) in users {
            let escaped_user = user.replace('\'', "''");
            let escaped_host = host.replace('\'', "''");
            let sql = format!("SHOW GRANTS FOR '{escaped_user}'@'{escaped_host}'");
            let rows: Vec<(String,)> = self
                .conn
                .query(&sql)
                .map_err(|e| TesseraError::Sql(format!("{e}\n{sql}")))?;
            for (line,) in rows {
                // 形如 `GRANT SELECT, INSERT ON `db`.* TO `u`@`%``
                if let Some(mut parsed) = parse_mysql_grant(&line) {
                    if parsed.grantee.is_empty() {
                        parsed.grantee = format!("{user}@{host}");
                    }
                    out.push(parsed);
                }
            }
        }
        Ok(out)
    }

    fn grant(&mut self, grantee: &str, object: &str, privilege: &str) -> Result<()> {
        // 权限名与对象名来自 UI 的固定选项，但仍然过一遍白名单，
        // 避免把任意文本拼进 GRANT。
        let privilege = safe_privilege(privilege)?;
        let sql = format!("GRANT {privilege} ON {object} TO {}", quote_grantee(grantee));
        self.conn
            .query_drop(&sql)
            .map_err(|e| TesseraError::Sql(e.to_string()))
    }

    fn revoke(&mut self, grantee: &str, object: &str, privilege: &str) -> Result<()> {
        let privilege = safe_privilege(privilege)?;
        let sql = format!("REVOKE {privilege} ON {object} FROM {}", quote_grantee(grantee));
        self.conn
            .query_drop(&sql)
            .map_err(|e| TesseraError::Sql(e.to_string()))
    }

    fn apply_diff(
        &mut self,
        _namespace: Option<&str>,
        table: &str,
        diff: &tessera_core::TableDiff,
    ) -> Result<Vec<String>> {
        use tessera_core::AlterApplier;
        let applier = tessera_core::alter::MySqlApplier;
        let statements = applier
            .apply(table, diff)
            .map_err(TesseraError::Unsupported)?;
        let mut executed = Vec::new();
        for statement in statements {
            self.conn
                .query_drop(&statement.sql)
                .map_err(|e| TesseraError::Sql(format!("{}：{e}", statement.sql)))?;
            executed.push(statement.sql);
        }
        Ok(executed)
    }

    fn table_model(
        &mut self,
        namespace: Option<&str>,
        table: &str,
    ) -> Result<tessera_core::TableModel> {
        // 先拿默认实现（列 + 主键 + 外键），再补索引。
        // 默认实现会调回本方法，所以这里手工拼：先列，再主键与外键。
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
        let foreign_keys: Vec<tessera_core::ForeignKey> = self
            .foreign_keys(namespace, table)
            .unwrap_or_default()
            .into_iter()
            .map(|fk| tessera_core::ForeignKey {
                name: fk.name,
                columns: fk.columns,
                ref_table: fk.ref_table,
                ref_namespace: fk.ref_namespace,
                ref_columns: fk.ref_columns,
                on_delete: tessera_core::ReferentialAction::NoAction,
                on_update: tessera_core::ReferentialAction::NoAction,
                deferrable: false,
            })
            .collect();
        let mut model = tessera_core::TableModel {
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
            indexes: Vec::new(),
            foreign_keys,
            uniques: Vec::new(),
            checks: Vec::new(),
            triggers: Vec::new(),
            options: tessera_core::TableOptions::default(),
            partitions: Vec::new(),
        };

        // information_schema.STATISTICS 每行是一个索引列，按索引名分组。
        let rows: Vec<(String, String, i64, Option<String>)> = self
            .conn
            .exec(
                "SELECT INDEX_NAME, COLUMN_NAME, NON_UNIQUE, INDEX_TYPE                  FROM information_schema.STATISTICS                  WHERE TABLE_SCHEMA = COALESCE(?, DATABASE()) AND TABLE_NAME = ?                  ORDER BY INDEX_NAME, SEQ_IN_INDEX",
                (namespace.map(str::to_string), table.to_string()),
            )
            .map_err(|e| TesseraError::Sql(e.to_string()))?;

        for (name, column, non_unique, method) in rows {
            // PRIMARY 已经在主键里了，不重复放进索引列表。
            if name == "PRIMARY" {
                continue;
            }
            let unique = non_unique == 0;
            if unique {
                // 唯一索引与唯一约束在 MySQL 里是同一套东西：放进 uniques，
                // 设计器的「唯一」勾选与约束页才能回显。
                match model
                    .uniques
                    .iter_mut()
                    .find(|item| item.name.as_deref() == Some(name.as_str()))
                {
                    Some(existing) => existing.columns.push(column),
                    None => model.uniques.push(tessera_core::UniqueConstraint {
                        name: Some(name),
                        columns: vec![column],
                    }),
                }
                continue;
            }
            let index_column = tessera_core::IndexColumn {
                name: column,
                descending: None,
                prefix_len: None,
            };
            match model.indexes.iter_mut().find(|index| index.name == name) {
                Some(existing) => existing.columns.push(index_column),
                None => model.indexes.push(tessera_core::Index {
                    name,
                    unique,
                    columns: vec![index_column],
                    method,
                    predicate: None,
                    comment: None,
                }),
            }
        }

        // 表注释 / 引擎 / 字符集 / 排序规则。
        if let Ok(rows) = self.conn.exec::<(Option<String>, Option<String>, Option<String>), _, _>(
            "SELECT ENGINE, TABLE_COLLATION, TABLE_COMMENT              FROM information_schema.TABLES              WHERE TABLE_SCHEMA = COALESCE(?, DATABASE()) AND TABLE_NAME = ?",
            (namespace.map(str::to_string), table.to_string()),
        ) {
            if let Some((engine, collation, comment)) = rows.into_iter().next() {
                model.options.engine = engine;
                model.options.charset = collation
                    .as_deref()
                    .and_then(|value| value.split('_').next().map(str::to_string));
                model.options.collation = collation;
                model.comment = comment.filter(|value| !value.is_empty());
            }
        }

        // 触发器：ACTION_STATEMENT 是完整正文（BEGIN…END）。
        if let Ok(rows) = self.conn.exec::<(String, String, String, String), _, _>(
            "SELECT TRIGGER_NAME, ACTION_TIMING, EVENT_MANIPULATION, ACTION_STATEMENT              FROM information_schema.TRIGGERS              WHERE TRIGGER_SCHEMA = COALESCE(?, DATABASE()) AND EVENT_OBJECT_TABLE = ?              ORDER BY TRIGGER_NAME",
            (namespace.map(str::to_string), table.to_string()),
        ) {
            let mut triggers = Vec::new();
            for (name, timing, event, body) in rows {
                let timing = match timing.to_ascii_uppercase().as_str() {
                    "BEFORE" => tessera_core::TriggerTiming::Before,
                    "AFTER" => tessera_core::TriggerTiming::After,
                    _ => continue,
                };
                let event = match event.to_ascii_uppercase().as_str() {
                    "INSERT" => tessera_core::TriggerEvent::Insert,
                    "UPDATE" => tessera_core::TriggerEvent::Update,
                    "DELETE" => tessera_core::TriggerEvent::Delete,
                    _ => continue,
                };
                triggers.push(tessera_core::Trigger {
                    name,
                    timing,
                    event,
                    body,
                });
            }
            model.triggers = triggers;
        }

        // 分区：PARTITION_NAME 非空才说明是分区表。
        if let Ok(rows) = self.conn.exec::<
            (String, Option<String>, Option<String>, Option<u64>, Option<u64>),
            _,
            _,
        >(
            "SELECT PARTITION_NAME, PARTITION_METHOD, PARTITION_EXPRESSION,                     TABLE_ROWS, DATA_LENGTH              FROM information_schema.PARTITIONS              WHERE TABLE_SCHEMA = COALESCE(?, DATABASE()) AND TABLE_NAME = ?                AND PARTITION_NAME IS NOT NULL              ORDER BY PARTITION_ORDINAL_POSITION",
            (namespace.map(str::to_string), table.to_string()),
        ) {
            model.partitions = rows
                .into_iter()
                .map(|(name, method, expression, rows, data_bytes)| {
                    tessera_core::Partition {
                        name,
                        method,
                        expression,
                        rows,
                        data_bytes,
                    }
                })
                .collect();
        }

        Ok(model)
    }


    fn foreign_keys(
        &mut self,
        namespace: Option<&str>,
        table: &str,
    ) -> Result<Vec<ForeignKeyInfo>> {
        // KEY_COLUMN_USAGE 给出「列 → 被引用表.列」；按约束名分组还原多列外键。
        const SQL: &str = "SELECT CONSTRAINT_NAME, COLUMN_NAME, REFERENCED_TABLE_SCHEMA,                     REFERENCED_TABLE_NAME, REFERENCED_COLUMN_NAME              FROM information_schema.KEY_COLUMN_USAGE              WHERE TABLE_SCHEMA = COALESCE(?, DATABASE())                AND TABLE_NAME = ?                AND REFERENCED_TABLE_NAME IS NOT NULL              ORDER BY CONSTRAINT_NAME, ORDINAL_POSITION";
        let ns = namespace.map(str::to_string);
        let rows: Vec<FkRow> = self
            .conn
            .exec(SQL, (ns, table.to_string()))
            .map_err(|e| TesseraError::Sql(e.to_string()))?;

        let mut out: Vec<ForeignKeyInfo> = Vec::new();
        for (name, column, ref_ns, ref_table, ref_column) in rows {
            let (Some(ref_table), Some(ref_column)) = (ref_table, ref_column) else {
                continue;
            };
            match out.iter_mut().find(|fk| fk.name.as_deref() == Some(name.as_str())) {
                Some(existing) => {
                    existing.columns.push(column);
                    existing.ref_columns.push(ref_column);
                }
                None => out.push(ForeignKeyInfo {
                    name: Some(name),
                    columns: vec![column],
                    ref_table,
                    ref_namespace: ref_ns,
                    ref_columns: vec![ref_column],
                }),
            }
        }
        Ok(out)
    }

    fn session_id(&mut self) -> Option<String> {
        // 优先用建连时缓存的；没有就现查一次（重连后缓存会失效）。
        if let Some(id) = self.thread_id {
            return Some(id.to_string());
        }
        let id: Option<Option<u64>> = self.conn.query_first("SELECT CONNECTION_ID()").ok()?;
        let id = id.flatten()?;
        self.thread_id = Some(id);
        Some(id.to_string())
    }

    fn cancel_handle(&self) -> Option<Box<dyn tessera_core::CancelHandle>> {
        Some(Box::new(MySqlCancelHandle {
            profile: self.profile.clone(),
            thread_id: self.thread_id?,
            host: self.local_host.clone(),
            port: self.local_port,
        }))
    }

    fn sessions(&mut self) -> Result<Vec<ServerSession>> {
        let current = self.session_id();
        let rows: Vec<ProcessRow> = self
            .conn
            .exec(
                "SELECT ID, USER, HOST, DB, COMMAND, TIME, STATE, INFO \
                 FROM information_schema.PROCESSLIST \
                 ORDER BY ID",
                (),
            )
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        Ok(rows
            .into_iter()
            .map(|(id, user, host, db, command, seconds, state, info)| {
                let id = id.to_string();
                let is_current = current.as_deref() == Some(id.as_str());
                ServerSession {
                    id,
                    user,
                    host,
                    database: db.unwrap_or_default(),
                    command,
                    seconds: seconds as i64,
                    state,
                    query: info.unwrap_or_default(),
                    is_current,
                }
            })
            .collect())
    }

    fn kill_session(&mut self, id: &str) -> Result<()> {
        // KILL 的目标 id 必须是数字；先校验避免拼进任意 SQL。
        if !id.chars().all(|ch| ch.is_ascii_digit()) {
            return Err(TesseraError::Sql(format!("非法的会话 id: {id}")));
        }
        self.conn
            .query_drop(format!("KILL {id}"))
            .map_err(|e| TesseraError::Sql(e.to_string()))
    }

    /// MySQL 的库只是同一连接上的 `USE`，不需要重连。
    fn use_database(&mut self, database: &str) -> Result<()> {
        if database.trim().is_empty() {
            return Ok(());
        }
        let statement = format!("USE `{}`", database.replace('`', "``"));
        self.conn
            .query_drop(statement)
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        // `USE` 只切换默认库，不会提交或结束当前事务：这里不能把
        // `in_transaction` 清零，否则手动提交模式下每条语句都会重新
        // START TRANSACTION，把前一条默默提交掉。
        Ok(())
    }

    fn create_namespace(&mut self, name: &str, options: &NamespaceOptions) -> Result<()> {
        let driver = MySqlDriver;
        let mut sql = format!("CREATE DATABASE {}", driver.quote_ident(name));
        if !options.charset.trim().is_empty() {
            sql.push_str(&format!(
                " CHARACTER SET {}",
                driver.quote_ident(options.charset.trim())
            ));
        }
        if !options.collation.trim().is_empty() {
            sql.push_str(&format!(
                " COLLATE {}",
                driver.quote_ident(options.collation.trim())
            ));
        }
        self.conn
            .query_drop(sql)
            .map_err(|e| TesseraError::Sql(e.to_string()))
    }

    fn drop_namespace(&mut self, name: &str) -> Result<()> {
        let driver = MySqlDriver;
        self.conn
            .query_drop(format!("DROP DATABASE {}", driver.quote_ident(name)))
            .map_err(|e| TesseraError::Sql(e.to_string()))
    }

    /// MySQL 没有 `RENAME DATABASE`（5.1 之后被移除）。
    /// 这里用「建新库 → 逐表 RENAME TABLE 搬过去 → 删旧库」实现，
    /// 表很多时会比较慢，但不会丢数据。
    fn rename_namespace(&mut self, from: &str, to: &str) -> Result<()> {
        let driver = MySqlDriver;
        self.create_namespace(to, &NamespaceOptions::default())?;
        let rows: Vec<(String,)> = self
            .conn
            .exec(
                "SELECT table_name FROM information_schema.tables WHERE table_schema = ?",
                (from,),
            )
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        for (table,) in rows {
            let sql = format!(
                "RENAME TABLE {}.{} TO {}.{}",
                driver.quote_ident(from),
                driver.quote_ident(&table),
                driver.quote_ident(to),
                driver.quote_ident(&table)
            );
            self.conn
                .query_drop(&sql)
                .map_err(|e| TesseraError::Sql(format!("{e}
{sql}")))?;
        }
        self.drop_namespace(from)
    }

    fn drop_table(&mut self, namespace: Option<&str>, table: &str) -> Result<()> {
        let driver = MySqlDriver;
        self.conn
            .query_drop(format!(
                "DROP TABLE IF EXISTS {}",
                driver.qualified(namespace, table)
            ))
            .map_err(|e| TesseraError::Sql(e.to_string()))
    }

    /// 视图必须用 `DROP VIEW`。
    ///
    /// MySQL 的 `DROP TABLE` 不接受视图：带 `IF EXISTS` 时它静默跳过，
    /// 用户看到「删除成功」但视图还在。
    fn drop_object(
        &mut self,
        namespace: Option<&str>,
        table: &str,
        kind: tessera_core::TableKind,
    ) -> Result<()> {
        let driver = MySqlDriver;
        let keyword = match kind {
            tessera_core::TableKind::View => "DROP VIEW IF EXISTS",
            // 这两个驱动不会产生物化视图/序列对象；真遇到时按表处理。
            _ => "DROP TABLE IF EXISTS",
        };
        let sql = format!("{keyword} {}", driver.qualified(namespace, table));
        self.conn
            .query_drop(&sql)
            .map_err(|e| TesseraError::Sql(format!("{e}\n{sql}")))
    }

    /// 一条语句删多张表。
    ///
    /// 表之间有外键引用时，逐条删要先排依赖顺序；多表 `DROP TABLE` 由
    /// 服务端处理批次内的引用关系，一次就能删掉互相引用的整组表。
    fn drop_tables_batch(
        &mut self,
        namespace: Option<&str>,
        tables: &[String],
    ) -> Option<Result<()>> {
        if tables.is_empty() {
            return Some(Ok(()));
        }
        let driver = MySqlDriver;
        let list = tables
            .iter()
            .map(|table| driver.qualified(namespace, table))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!("DROP TABLE IF EXISTS {list}");
        Some(
            self.conn
                .query_drop(&sql)
                .map_err(|e| TesseraError::Sql(format!("{e}\n{sql}"))),
        )
    }

    fn rename_table(&mut self, namespace: Option<&str>, from: &str, to: &str) -> Result<()> {
        let driver = MySqlDriver;
        let sql = format!(
            "RENAME TABLE {} TO {}",
            driver.qualified(namespace, from),
            driver.qualified(namespace, to)
        );
        self.conn
            .query_drop(sql)
            .map_err(|e| TesseraError::Sql(e.to_string()))
    }

    /// MySQL 一条 `CREATE TABLE ... LIKE` 就能复制结构（含索引与约束）；
    /// 带数据时再补一条 `INSERT ... SELECT`，比逐行搬运快得多。
    fn duplicate_table(
        &mut self,
        namespace: Option<&str>,
        from: &str,
        to: &str,
        with_data: bool,
    ) -> Result<()> {
        let driver = MySqlDriver;
        let source = driver.qualified(namespace, from);
        let target = driver.qualified(namespace, to);
        let create = format!("CREATE TABLE {target} LIKE {source}");
        self.conn
            .query_drop(&create)
            .map_err(|e| TesseraError::Sql(format!("{e}\n{create}")))?;
        if with_data {
            let insert = format!("INSERT INTO {target} SELECT * FROM {source}");
            if let Err(err) = self.conn.query_drop(&insert) {
                // 结构已建好但搬数据失败：回滚半成品，避免留下空表让人误解。
                let _ = self.conn.query_drop(format!("DROP TABLE IF EXISTS {target}"));
                return Err(TesseraError::Sql(format!("{err}\n{insert}")));
            }
        }
        Ok(())
    }

    fn alter_table(
        &mut self,
        alter: &TableAlter,
        namespace: Option<&str>,
        table: &str,
    ) -> Result<()> {
        let driver = MySqlDriver;
        for statement in driver.alter_statements(namespace, table, alter)? {
            self.conn
                .query_drop(&statement)
                .map_err(|e| TesseraError::Sql(format!("{e}\n{statement}")))?;
        }
        Ok(())
    }

    fn close(&mut self) {}
}

/// 从 `column_type` 里去掉 `unsigned` / `zerofill` 修饰词。
///
/// 这两项在设计器里是独立开关，拼 DDL 时由 `mysql_column_def` 重新加回去；
/// 留在类型文本里会导致「改了类型却把 unsigned 丢了」或重复出现。
fn strip_numeric_modifiers(column_type: &str) -> String {
    let mut out = column_type.to_string();
    for modifier in [" unsigned", " zerofill"] {
        loop {
            let lowered = out.to_ascii_lowercase();
            match lowered.find(modifier) {
                Some(index) => {
                    out.replace_range(index..index + modifier.len(), "");
                }
                None => break,
            }
        }
    }
    out.trim().to_string()
}

fn convert(v: MyValue, column_type: ColumnType) -> Value {
    match v {
        MyValue::NULL => Value::Null,
        MyValue::Bytes(bytes) => {
            // 文本协议下数值也以字节返回，按列类型还原为数字。
            if let Some(number) = parse_numeric(&bytes, column_type) {
                return number;
            }
            match String::from_utf8(bytes) {
                Ok(text) => Value::Text(text),
                Err(err) => Value::Blob(err.into_bytes()),
            }
        }
        MyValue::Int(i) => Value::Integer(i),
        MyValue::UInt(u) => Value::Integer(u as i64),
        MyValue::Float(f) => Value::Real(f as f64),
        MyValue::Double(f) => Value::Real(f),
        MyValue::Date(y, mo, d, h, mi, s, us) => {
            Value::Text(format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}.{us:06}"))
        }
        MyValue::Time(neg, d, h, mi, s, us) => {
            let sign = if neg { "-" } else { "" };
            Value::Text(format!("{sign}{d} {h:02}:{mi:02}:{s:02}.{us:06}"))
        }
    }
}

fn friendly_type(column_type: ColumnType) -> String {
    let raw = format!("{column_type:?}");
    let raw = raw.strip_prefix("MYSQL_TYPE_").unwrap_or(&raw);
    let name = match raw {
        "LONG" => "INT",
        "LONGLONG" => "BIGINT",
        "SHORT" => "SMALLINT",
        "INT24" => "MEDIUMINT",
        "VAR_STRING" => "VARCHAR",
        "STRING" => "CHAR",
        "NEWDECIMAL" => "DECIMAL",
        "TINY_BLOB" | "MEDIUM_BLOB" | "LONG_BLOB" => "BLOB",
        other => other,
    };
    name.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_requires_no_cert_and_missing_server_capability() {
        let mut profile = ConnectionProfile::new("mysql", "t");
        let no_tls = TesseraError::Connection(String::from(
            "DriverError { Client requires secure connection but server does not have this capability }",
        ));
        assert!(can_fall_back(&profile, &no_tls));

        profile.ssl_ca = String::from("ca.pem");
        assert!(!can_fall_back(&profile, &no_tls));

        profile.ssl_ca.clear();
        let other = TesseraError::Connection(String::from("Access denied"));
        assert!(!can_fall_back(&profile, &other));
    }
}

fn parse_numeric(bytes: &[u8], column_type: ColumnType) -> Option<Value> {
    // BIT 在文本协议里是原始大端字节（BIT(1) 的 true 就是 0x01），
    // 直接按 UTF-8 解码会得到不可见的控制字符。
    if column_type == ColumnType::MYSQL_TYPE_BIT {
        if bytes.is_empty() || bytes.len() > 8 {
            return None;
        }
        let mut value: u64 = 0;
        for byte in bytes {
            value = (value << 8) | u64::from(*byte);
        }
        return Some(Value::Integer(value as i64));
    }
    let text = std::str::from_utf8(bytes).ok()?;
    match column_type {
        ColumnType::MYSQL_TYPE_TINY
        | ColumnType::MYSQL_TYPE_SHORT
        | ColumnType::MYSQL_TYPE_LONG
        | ColumnType::MYSQL_TYPE_INT24
        | ColumnType::MYSQL_TYPE_LONGLONG
        | ColumnType::MYSQL_TYPE_YEAR => text.parse::<i64>().ok().map(Value::Integer),
        ColumnType::MYSQL_TYPE_FLOAT | ColumnType::MYSQL_TYPE_DOUBLE => {
            text.parse::<f64>().ok().map(Value::Real)
        }
        _ => None,
    }
}
/// 表设计器的 SQL 生成：MySQL 把所有变更合并成一条 ALTER TABLE。
#[cfg(test)]
mod alter_tests {
    use super::*;

    fn column(name: &str, type_name: &str) -> ColumnDef {
        ColumnDef {
            name: name.to_string(),
            type_name: type_name.to_string(),
            not_null: false,
            primary_key: false,
            default_value: None,
            comment: None,
            auto_increment: false,
            unsigned: false,
            zerofill: false,
        }
    }

    #[test]
    fn merges_changes_into_single_statement() {
        let driver = MySqlDriver;
        let mut email = column("email", "varchar(255)");
        email.not_null = true;
        email.comment = Some(String::from("登录邮箱"));
        let alter = TableAlter {
            add: vec![email],
            modify: vec![column("name", "varchar(100)")],
            drop: vec![String::from("legacy")],
            ..Default::default()
        };
        let statements = driver.alter_statements(Some("shop"), "users", &alter).unwrap();
        assert_eq!(statements.len(), 1);
        assert_eq!(
            statements[0],
            "ALTER TABLE `shop`.`users` \
             ADD COLUMN `email` varchar(255) NOT NULL COMMENT '登录邮箱', \
             MODIFY COLUMN `name` varchar(100) NULL, \
             DROP COLUMN `legacy`"
        );
    }

    #[test]
    fn primary_key_change_adds_drop_and_add() {
        let driver = MySqlDriver;
        let alter = TableAlter {
            old_primary_key: vec![String::from("id")],
            new_primary_key: vec![String::from("uuid"), String::from("tenant")],
            ..Default::default()
        };
        let statements = driver.alter_statements(None, "users", &alter).unwrap();
        assert_eq!(
            statements[0],
            "ALTER TABLE `users` DROP PRIMARY KEY, ADD PRIMARY KEY (`uuid`, `tenant`)"
        );
    }

    #[test]
    fn no_changes_produces_no_statement() {
        let driver = MySqlDriver;
        let statements = driver
            .alter_statements(None, "users", &TableAlter::default())
            .unwrap();
        assert!(statements.is_empty());
    }

    #[test]
    fn explain_uses_json_format() {
        assert_eq!(
            MySqlDriver.explain_sql("SELECT 1", &ExplainOptions::default()),
            "EXPLAIN FORMAT=JSON SELECT 1"
        );
    }

    /// MySQL 的 database 就是模式名，没有显式 namespace 时照旧拿它当前缀。
    #[test]
    fn database_name_is_a_schema_prefix() {
        let driver = MySqlDriver;
        assert_eq!(driver.namespace_or_database(None, "shop"), Some("shop"));
        assert_eq!(driver.namespace_or_database(None, ""), None);
        assert_eq!(driver.qualified(Some("shop"), "users"), "`shop`.`users`");
    }
}
