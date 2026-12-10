use tessera_core::{
    Column, ColumnDef, ColumnInfo, Connection, ConnectionForm, ConnectionProfile, DbUser,
    Driver, ExplainOptions, ForeignKeyInfo, FormField, FormFieldKey, Grant, NamespaceOptions,
    QueryOptions, QueryResult, Result, RoutineInfo, RoutineKind, RoutineSource, SchemaGraph,
    ServerLock, ServerSession,
    TableAlter, TableCatalog, TableInfo, TableKind, TableStat, Value, TesseraError,
    AlterCapabilities, SchemaCapabilities,
};
use tessera_core::driver::CATALOG_TABLE_LIMIT;
use tessera_core::{body_line_offset, routine::normalize_newlines};
use crate::pg_debug::{PgDebugger, PgTransport};
use postgres::{Client, NoTls, Row, SimpleQueryMessage};
use std::collections::HashMap;
use std::time::Instant;

/// 把 `information_schema.columns` 查询的一行转成列信息。
///
/// `base` 是第一个列字段的下标：整库查询时最前面多一个 `table_name`。
fn pg_column(row: &Row, base: usize) -> ColumnInfo {
    let name: String = row.get(base);
    let ty: String = row.get(base + 1);
    let nullable: String = row.get(base + 2);
    let primary_key: bool = row.get(base + 3);
    let comment: Option<String> = row.get(base + 4);
    let default_value: Option<String> = row.get(base + 5);
    ColumnInfo {
        name,
        type_name: Some(ty),
        not_null: nullable.eq_ignore_ascii_case("NO"),
        primary_key,
        comment: comment.filter(|c| !c.is_empty()),
        default_value,
        // PostgreSQL 的自增是 serial / identity，不是列级修饰词；
        // 这些属性只对 MySQL 有意义。
        auto_increment: false,
        unsigned: false,
        zerofill: false,
        generated: None,
    }
}

/// 渲染 PostgreSQL 的列定义片段。
fn pg_column_def(driver: &PostgresDriver, column: &ColumnDef) -> String {
    let mut out = format!("{} {}", driver.quote_ident(&column.name), column.type_name);
    if column.not_null {
        out.push_str(" NOT NULL");
    }
    if let Some(default) = column.default_value.as_deref() {
        if !default.trim().is_empty() {
            out.push_str(" DEFAULT ");
            out.push_str(default.trim());
        }
    }
    out
}

/// PostgreSQL 的列注释要单独一条 COMMENT ON COLUMN。
fn pg_comment_statements(
    driver: &PostgresDriver,
    namespace: Option<&str>,
    table: &str,
    columns: &[ColumnDef],
) -> Vec<String> {
    let mut out = Vec::new();
    let qualified = driver.qualified(namespace, table);
    for column in columns {
        if let Some(comment) = column.comment.as_deref() {
            let text = if comment.trim().is_empty() {
                String::from("NULL")
            } else {
                driver.quote_string(comment)
            };
            out.push(format!(
                "COMMENT ON COLUMN {qualified}.{} IS {text}",
                driver.quote_ident(&column.name)
            ));
        }
    }
    out
}

pub struct PostgresDriver;

impl Driver for PostgresDriver {
    fn name(&self) -> &'static str {
        "postgres"
    }

    fn display_name(&self) -> &'static str {
        "PostgreSQL"
    }

    fn default_port(&self) -> u16 {
        5432
    }

    /// 常规页字段：主机 / 端口 / 初始数据库 / 用户名 / 密码。
    /// 初始库默认 `postgres`，空值会让 libpq 用与用户名同名的库。
    fn connection_form(&self) -> ConnectionForm {
        ConnectionForm::user_password("postgres")
            .with_field(
                2,
                FormField::new(FormFieldKey::Database, "初始数据库", "postgres", false),
            )
            .with_default_database("postgres")
    }

    fn supports_sessions(&self) -> bool {
        true
    }

    fn supports_maintenance(&self) -> bool {
        true
    }

    fn supports_locks(&self) -> bool {
        true
    }

    /// PostgreSQL 的「库」在对象树里是 schema：能建、删、改名，
    /// 也能把 schema 导出成 SQL 再导入。装了 `pldbgapi` 的服务器还能逐行调试函数。
    fn schema_capabilities(&self) -> SchemaCapabilities {
        SchemaCapabilities {
            has_routines: true,
            debug_routines: true,
            maintenance_database: true,
            has_extensions: true,
            has_types: true,
            has_dependencies: true,
            ..SchemaCapabilities::SQL
        }
    }

    /// PostgreSQL 能改列与主键；类型候选是 PG 的叫法。
    fn alter_capabilities(&self) -> AlterCapabilities {
        AlterCapabilities::POSTGRES
    }

    /// PostgreSQL 的 `EXPLAIN (FORMAT JSON, …)` 返回 JSON 计划树。
    ///
    /// 选项规则对齐 DBeaver `PostgreExecutionPlan.getPlanQueryString()`：
    /// - `COSTS` / `TIMING` 默认就是 true，只在为 false 时才写进语句；
    /// - `TIMING` 只有 `ANALYZE` 打开时才有意义，否则直接丢弃；
    /// - `BUFFERS` / `WAL` / `SUMMARY` 也要求 `ANALYZE`；
    /// - `SETTINGS` 不要求 `ANALYZE`。
    fn explain_sql(&self, sql: &str, options: &ExplainOptions) -> String {
        let mut parts = vec![String::from("FORMAT JSON")];
        if options.analyze {
            parts.push(String::from("ANALYZE"));
        }
        if options.verbose {
            parts.push(String::from("VERBOSE"));
        }
        if !options.costs {
            parts.push(String::from("COSTS false"));
        }
        if options.settings {
            parts.push(String::from("SETTINGS"));
        }
        if options.analyze {
            if options.buffers {
                parts.push(String::from("BUFFERS"));
            }
            if options.wal {
                parts.push(String::from("WAL"));
            }
            if !options.timing {
                parts.push(String::from("TIMING false"));
            }
            if options.summary {
                parts.push(String::from("SUMMARY"));
            }
        }
        format!("EXPLAIN ({}) {sql}", parts.join(", "))
    }

    fn explain_options(&self) -> bool {
        true
    }

    /// `ANALYZE` 会真的执行语句（可能是 INSERT/UPDATE），
    /// 所以计划必须在事务里跑完再回滚，保证数据不变。
    ///
    /// 连接本来就在事务里（关闭了自动提交）时不能用 `BEGIN` / `ROLLBACK`：
    /// 后者会把用户还没提交的事务一起回滚掉。此时改用
    /// `SAVEPOINT` / `ROLLBACK TO SAVEPOINT`，只撤销计划本身。
    fn explain_statements(
        &self,
        sql: &str,
        options: &ExplainOptions,
        in_transaction: bool,
    ) -> Vec<String> {
        let explain = self.explain_sql(sql, options);
        if !options.analyze {
            return vec![explain];
        }
        if in_transaction {
            vec![
                String::from("SAVEPOINT tessera_explain"),
                explain,
                String::from("ROLLBACK TO SAVEPOINT tessera_explain"),
            ]
        } else {
            vec![
                String::from("BEGIN"),
                explain,
                String::from("ROLLBACK"),
            ]
        }
    }

    /// PostgreSQL 转储：显式指定 schema 的 search_path，并关掉外键检查，
    /// 让脚本可以按任意表顺序回放。
    fn dump_preamble(&self, namespace: Option<&str>) -> String {
        let mut out = String::new();
        if let Some(schema) = namespace {
            out.push_str(&format!(
                "SET search_path = {}, public;\n",
                self.quote_ident(schema)
            ));
        }
        out.push_str("SET statement_timeout = 0;\n");
        out.push_str("SET client_encoding = 'UTF8';\n");
        out
    }

    /// PostgreSQL 的 ALTER TABLE：列变更 + 单独的注释语句。
    fn alter_statements(
        &self,
        namespace: Option<&str>,
        table: &str,
        alter: &TableAlter,
    ) -> Result<Vec<String>> {
        let qualified = self.qualified(namespace, table);
        let mut clauses: Vec<String> = Vec::new();

        for column in &alter.add {
            clauses.push(format!("ADD COLUMN {}", pg_column_def(self, column)));
        }
        // PostgreSQL 9.6+ 的 ALTER COLUMN TYPE 需要单独一条，且要带上 USING。
        for column in &alter.modify {
            clauses.push(format!(
                "ALTER COLUMN {} TYPE {}",
                self.quote_ident(&column.name),
                column.type_name
            ));
            clauses.push(format!(
                "ALTER COLUMN {} {}",
                self.quote_ident(&column.name),
                if column.not_null {
                    "SET NOT NULL"
                } else {
                    "DROP NOT NULL"
                }
            ));
            if let Some(default) = column.default_value.as_deref() {
                clauses.push(if default.trim().is_empty() {
                    format!("ALTER COLUMN {} DROP DEFAULT", self.quote_ident(&column.name))
                } else {
                    format!(
                        "ALTER COLUMN {} SET DEFAULT {}",
                        self.quote_ident(&column.name),
                        default.trim()
                    )
                });
            }
        }
        for name in &alter.drop {
            clauses.push(format!("DROP COLUMN {}", self.quote_ident(name)));
        }
        if alter.old_primary_key != alter.new_primary_key {
            if !alter.old_primary_key.is_empty() {
                // 约束名未知时用 <表名>_pkey，这是 PostgreSQL 的默认命名。
                clauses.push(format!(
                    "DROP CONSTRAINT {}",
                    self.quote_ident(&format!("{table}_pkey"))
                ));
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

        let mut statements = Vec::new();
        if !clauses.is_empty() {
            statements.push(format!("ALTER TABLE {qualified} {}", clauses.join(", ")));
        }
        let mut comments = pg_comment_statements(self, namespace, table, &alter.add);
        comments.extend(pg_comment_statements(self, namespace, table, &alter.modify));
        statements.extend(comments);
        Ok(statements)
    }

    fn supports_tls(&self) -> bool {
        true
    }

    fn connect(&self, profile: &ConnectionProfile) -> Result<Box<dyn Connection>> {
        if profile.use_http {
            return crate::http_tunnel::connect(
                profile,
                crate::http_tunnel::TunnelDialect::Postgres,
            );
        }
        let (host, port, tunnel) = crate::ssh::prepare(profile)?;
        let mut client = pg_connect(&host, port, profile)?;
        let backend_pid = client
            .query_one("SELECT pg_backend_pid()", &[])
            .ok()
            .map(|row| row.get::<_, i32>(0));
        Ok(Box::new(PostgresConnection {
            client,
            in_transaction: false,
            host,
            port,
            profile: profile.clone(),
            _tunnel: tunnel,
            backend_pid,
        }))
    }
}

const PG_DATABASES_SQL: &str = "SELECT datname FROM pg_database \
     WHERE datallowconn AND NOT datistemplate ORDER BY datname";

pub(crate) fn pg_connect(host: &str, port: u16, profile: &ConnectionProfile) -> Result<Client> {
    let mut config = postgres::Config::new();
    config
        .ssl_mode(crate::tls::postgres_ssl_mode(profile.ssl_mode()))
        .host(host)
        .port(port);
    // 留空时不要写入空串：libpq 会回退到当前系统用户 / 与用户同名的库。
    if !profile.user.trim().is_empty() {
        config.user(profile.user.trim());
    }
    if !profile.database.trim().is_empty() {
        config.dbname(profile.database.trim());
    }
    let password = profile.password();
    if !password.is_empty() {
        config.password(&password);
    }
    match crate::tls::postgres_tls(profile)? {
        Some(connector) => config
            .connect(connector)
            .map_err(|e| TesseraError::Connection(crate::tls::describe(&e))),
        None => config
            .connect(NoTls)
            .map_err(|e| TesseraError::Connection(e.to_string())),
    }
}

pub struct PostgresConnection {
    client: Client,
    in_transaction: bool,
    host: String,
    port: u16,
    profile: ConnectionProfile,
    _tunnel: Option<crate::ssh::SshTunnel>,
    /// 后端进程 id，建连时查一次缓存。
    ///
    /// `cancel_handle` 只有 `&self`，查不了 `pg_backend_pid()`。
    backend_pid: Option<i32>,
}

impl PostgresConnection {
    /// 服务器版本号，形如 `160003`；查不到时按 0 处理。
    fn server_version_num(&mut self) -> Result<i32> {
        let rows = self
            .client
            .query("SHOW server_version_num", &[])
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        Ok(rows
            .first()
            .and_then(|row| row.try_get::<_, String>(0).ok())
            .and_then(|text| text.trim().parse().ok())
            .unwrap_or(0))
    }
}

/// PostgreSQL 的取消句柄：另开一条连接执行 `pg_cancel_backend(pid)`。
///
/// 只取消当前语句，不终止连接（`pg_terminate_backend` 才是断连接）。
struct PgCancelHandle {
    host: String,
    port: u16,
    profile: ConnectionProfile,
    backend_pid: i32,
}

impl tessera_core::CancelHandle for PgCancelHandle {
    fn cancel(&self) -> Result<bool> {
        let mut client = pg_connect(&self.host, self.port, &self.profile)?;
        let row = client
            .query_one("SELECT pg_cancel_backend($1)", &[&self.backend_pid])
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        Ok(row.get::<_, bool>(0))
    }
}

impl Connection for PostgresConnection {
    fn query_with(&mut self, sql: &str, options: QueryOptions) -> Result<QueryResult> {
        let start = Instant::now();
        let messages = self
            .client
            .simple_query(sql)
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        let mut columns: Vec<Column> = Vec::new();
        let mut rows: Vec<Vec<Value>> = Vec::new();
        let mut affected: Option<u64> = None;
        let mut truncated = false;

        for message in messages {
            match message {
                SimpleQueryMessage::Row(row) => {
                    if columns.is_empty() {
                        columns = row
                            .columns()
                            .iter()
                            .map(|c| Column {
                                name: c.name().to_string(),
                                type_name: None,
                            })
                            .collect();
                    }
                    if rows.len() >= options.max_rows {
                        truncated = true;
                        continue;
                    }
                    let mut values = Vec::with_capacity(row.len());
                    for i in 0..row.len() {
                        values.push(match row.get(i) {
                            Some(text) => Value::Text(text.to_string()),
                            None => Value::Null,
                        });
                    }
                    rows.push(values);
                }
                SimpleQueryMessage::CommandComplete(count) => {
                    affected = Some(count);
                }
                _ => {}
            }
        }

        Ok(QueryResult {
            columns,
            rows,
            affected_rows: affected,
            truncated,
            elapsed_ms: start.elapsed().as_millis(),
        })
    }

    /// `COPY ... FROM STDIN (FORMAT CSV)`：大文件导入比逐行 INSERT 快一个量级。
    ///
    /// 空字符串按 CSV 的空字段处理 → NULL，与现有导入路径「空字段即 NULL」
    /// 一致；非空值统一加引号，服务端按列类型转换。
    fn copy_in(
        &mut self,
        namespace: Option<&str>,
        table: &str,
        columns: &[String],
        rows: &[Vec<String>],
    ) -> Result<u64> {
        use std::io::Write as _;

        let target = PostgresDriver.qualified(namespace, table);
        let column_sql = columns
            .iter()
            .map(|name| quote_pg(name))
            .collect::<Vec<_>>()
            .join(", ");
        let statement =
            format!("COPY {target} ({column_sql}) FROM STDIN WITH (FORMAT CSV)");
        let mut writer = self
            .client
            .copy_in(&statement)
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        for row in rows {
            let mut line = String::new();
            for (index, value) in row.iter().enumerate() {
                if index > 0 {
                    line.push(',');
                }
                if !value.is_empty() {
                    line.push('"');
                    line.push_str(&value.replace('"', "\"\""));
                    line.push('"');
                }
            }
            line.push('\n');
            writer
                .write_all(line.as_bytes())
                .map_err(|e| TesseraError::Sql(e.to_string()))?;
        }
        writer
            .finish()
            .map_err(|e| TesseraError::Sql(e.to_string()))
    }

    fn namespaces(&mut self) -> Result<Vec<String>> {
        let rows = self
            .client
            .query(
                "SELECT schema_name FROM information_schema.schemata \
                 WHERE schema_name NOT IN ('pg_catalog','information_schema') \
                 AND schema_name NOT LIKE 'pg_%' ORDER BY schema_name",
                &[],
            )
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        Ok(rows.into_iter().map(|row| row.get(0)).collect())
    }

    fn databases(&mut self) -> Result<Vec<String>> {
        let rows = self
            .client
            .query(PG_DATABASES_SQL, &[])
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        Ok(rows.into_iter().map(|row| row.get(0)).collect())
    }

    fn use_database(&mut self, database: &str) -> Result<()> {
        if database == self.profile.database {
            return Ok(());
        }
        // PostgreSQL 不能跨库查询，切库必须重连（沿用同一套 TLS 参数）。
        self.profile.database = database.to_string();
        let mut client = pg_connect(&self.host, self.port, &self.profile)?;
        // 新连接是新后端进程：不刷新 pid，取消会打到旧会话上。
        let backend_pid = client
            .query_one("SELECT pg_backend_pid()", &[])
            .ok()
            .map(|row| row.get(0));
        self.client = client;
        self.backend_pid = backend_pid;
        self.in_transaction = false;
        Ok(())
    }

    /// PostgreSQL 的查询上下文是 schema，不是库；切 schema 只改 `search_path`，
    /// 不用重连，也不会影响其他查询标签页的数据。
    fn use_namespace(&mut self, namespace: Option<&str>) -> Result<()> {
        let Some(schema) = namespace.map(str::trim).filter(|s| !s.is_empty()) else {
            return Ok(());
        };
        let statement = format!("SET search_path TO {}", PostgresDriver.quote_ident(schema));
        self.client
            .batch_execute(&statement)
            .map_err(|e| TesseraError::Sql(e.to_string()))
    }

    /// PostgreSQL 的 namespace 是 schema，所以「新建数据库」实际是建 schema。
    fn create_namespace(&mut self, name: &str, _options: &NamespaceOptions) -> Result<()> {
        let sql = format!("CREATE SCHEMA {}", PostgresDriver.quote_ident(name));
        self.client
            .batch_execute(&sql)
            .map_err(|e| TesseraError::Sql(e.to_string()))
    }

    fn drop_namespace(&mut self, name: &str) -> Result<()> {
        let sql = format!("DROP SCHEMA {} CASCADE", PostgresDriver.quote_ident(name));
        self.client
            .batch_execute(&sql)
            .map_err(|e| TesseraError::Sql(e.to_string()))
    }

    fn rename_namespace(&mut self, from: &str, to: &str) -> Result<()> {
        let sql = format!(
            "ALTER SCHEMA {} RENAME TO {}",
            PostgresDriver.quote_ident(from),
            PostgresDriver.quote_ident(to)
        );
        self.client
            .batch_execute(&sql)
            .map_err(|e| TesseraError::Sql(e.to_string()))
    }

    fn drop_table(&mut self, namespace: Option<&str>, table: &str) -> Result<()> {
        let sql = format!(
            "DROP TABLE IF EXISTS {} CASCADE",
            PostgresDriver.qualified(namespace, table)
        );
        self.client
            .batch_execute(&sql)
            .map_err(|e| TesseraError::Sql(e.to_string()))
    }

    /// 视图走 `DROP VIEW`：`DROP TABLE` 对 PostgreSQL 的视图同样报错。
    fn drop_object(
        &mut self,
        namespace: Option<&str>,
        table: &str,
        kind: tessera_core::TableKind,
    ) -> Result<()> {
        let keyword = match kind {
            tessera_core::TableKind::View => "DROP VIEW IF EXISTS",
            tessera_core::TableKind::MaterializedView => "DROP MATERIALIZED VIEW IF EXISTS",
            tessera_core::TableKind::Sequence => "DROP SEQUENCE IF EXISTS",
            tessera_core::TableKind::Table => "DROP TABLE IF EXISTS",
        };
        let sql = format!(
            "{keyword} {} CASCADE",
            PostgresDriver.qualified(namespace, table)
        );
        self.client
            .batch_execute(&sql)
            .map_err(|e| TesseraError::Sql(format!("{e}\n{sql}")))
    }

    /// 一条语句删多张表，服务端负责批次内的引用关系。
    fn drop_tables_batch(
        &mut self,
        namespace: Option<&str>,
        tables: &[String],
    ) -> Option<Result<()>> {
        if tables.is_empty() {
            return Some(Ok(()));
        }
        let list = tables
            .iter()
            .map(|table| PostgresDriver.qualified(namespace, table))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!("DROP TABLE IF EXISTS {list} CASCADE");
        Some(
            self.client
                .batch_execute(&sql)
                .map_err(|e| TesseraError::Sql(format!("{e}\n{sql}"))),
        )
    }

    fn rename_table(
        &mut self,
        namespace: Option<&str>,
        from: &str,
        to: &str,
    ) -> Result<()> {
        let sql = format!(
            "ALTER TABLE {} RENAME TO {}",
            PostgresDriver.qualified(namespace, from),
            PostgresDriver.quote_ident(to)
        );
        self.client
            .batch_execute(&sql)
            .map_err(|e| TesseraError::Sql(e.to_string()))
    }

    /// PostgreSQL 用 `LIKE ... INCLUDING ALL` 复制结构（列、约束、索引、默认值）；
    /// 带数据时再 `INSERT ... SELECT`。
    fn duplicate_table(
        &mut self,
        namespace: Option<&str>,
        from: &str,
        to: &str,
        with_data: bool,
    ) -> Result<()> {
        let source = PostgresDriver.qualified(namespace, from);
        let target = PostgresDriver.qualified(namespace, to);
        let create = format!("CREATE TABLE {target} (LIKE {source} INCLUDING ALL)");
        self.client
            .batch_execute(&create)
            .map_err(|e| TesseraError::Sql(format!("{e}
{create}")))?;
        if with_data {
            let insert = format!("INSERT INTO {target} SELECT * FROM {source}");
            if let Err(err) = self.client.batch_execute(&insert) {
                let _ = self
                    .client
                    .batch_execute(&format!("DROP TABLE IF EXISTS {target}"));
                return Err(TesseraError::Sql(format!("{e}
{insert}", e = err)));
            }
        }
        Ok(())
    }

    /// 取表 / 视图 / 物化视图的 DDL。
    ///
    /// PostgreSQL 没有 `SHOW CREATE TABLE`，DBeaver 也是从系统目录反拼。
    /// 这里覆盖列（类型、默认值、生成列、标识列、collation、注释）、
    /// 约束（主键/唯一/外键/检查）、非约束索引、分区键、表空间与 owner；
    /// 视图与物化视图直接取 `pg_get_viewdef` 的原文，不重新拼查询。
    /// 已安装扩展（Navicat 数据库右键「管理扩展」的右列表，手册 p68）。
    fn server_objects_in(
        &mut self,
        namespace: Option<&str>,
        kind: tessera_core::server_object::ServerObjectKind,
    ) -> Result<Vec<tessera_core::server_object::ServerObject>> {
        use tessera_core::server_object::{ServerObject, ServerObjectKind};
        match kind {
            ServerObjectKind::Extension => {
                let rows = self
                    .client
                    .query(
                        "SELECT e.extname, e.extversion, n.nspname, \
                         COALESCE(d.description, '') \
                         FROM pg_extension e \
                         JOIN pg_namespace n ON n.oid = e.extnamespace \
                         LEFT JOIN pg_description d \
                           ON d.objoid = e.oid AND d.classoid = 'pg_extension'::regclass \
                         ORDER BY e.extname",
                        &[],
                    )
                    .map_err(|e| TesseraError::Sql(e.to_string()))?;
                Ok(rows
                    .iter()
                    .map(|row| ServerObject {
                        name: row.get(0),
                        kind,
                        fields: vec![row.get(1), row.get(2), row.get(3)],
                    })
                    .collect())
            }
            ServerObjectKind::Type => {
                // 只列用户自定义类型；表的行类型（typtype='c' 且 relkind='r'）
                // 不属于「类型」分类，用 pg_class.relkind 排除。
                let rows = self
                    .client
                    .query(
                        "SELECT t.typname, \
                                CASE t.typtype WHEN 'e' THEN 'ENUM' WHEN 'd' THEN 'DOMAIN' \
                                     WHEN 'c' THEN 'COMPOSITE' WHEN 'r' THEN 'RANGE' END, \
                                COALESCE(CASE t.typtype \
                                  WHEN 'e' THEN (SELECT string_agg(e.enumlabel, ', ' ORDER BY e.enumsortorder) \
                                                 FROM pg_enum e WHERE e.enumtypid = t.oid) \
                                  WHEN 'd' THEN format_type(t.typbasetype, t.typtypmod) \
                                  WHEN 'c' THEN (SELECT string_agg(a.attname || ' ' || format_type(a.atttypid, a.atttypmod), ', ' ORDER BY a.attnum) \
                                                 FROM pg_attribute a WHERE a.attrelid = t.typrelid \
                                                   AND a.attnum > 0 AND NOT a.attisdropped) \
                                  WHEN 'r' THEN (SELECT format_type(r.rngsubtype, NULL) \
                                                 FROM pg_range r WHERE r.rngtypid = t.oid) \
                                END, ''), \
                                COALESCE(obj_description(t.oid, 'pg_type'), '') \
                         FROM pg_type t \
                         JOIN pg_namespace n ON n.oid = t.typnamespace \
                         WHERE n.nspname = COALESCE($1::text, current_schema()) \
                           AND t.typtype IN ('e', 'd', 'c', 'r') \
                           AND (t.typtype <> 'c' OR EXISTS ( \
                                 SELECT 1 FROM pg_class c \
                                 WHERE c.oid = t.typrelid AND c.relkind = 'c')) \
                         ORDER BY t.typname",
                        &[&namespace],
                    )
                    .map_err(|e| TesseraError::Sql(e.to_string()))?;
                Ok(rows
                    .iter()
                    .map(|row| ServerObject {
                        name: row.get(0),
                        kind,
                        fields: vec![row.get(1), row.get(2), row.get(3)],
                    })
                    .collect())
            }
            _ => Ok(Vec::new()),
        }
    }

    /// 可安装扩展清单（管理扩展对话框的左列表）。
    fn available_extensions(
        &mut self,
    ) -> Result<Vec<tessera_core::server_object::AvailableExtension>> {
        let rows = self
            .client
            .query(
                "SELECT name, default_version, installed_version, COALESCE(comment, '') \
                 FROM pg_available_extensions ORDER BY name",
                &[],
            )
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        Ok(rows
            .iter()
            .map(|row| tessera_core::server_object::AvailableExtension {
                name: row.get(0),
                default_version: row.get(1),
                installed_version: row.get(2),
                comment: Some(row.get::<_, String>(3)).filter(|c| !c.is_empty()),
            })
            .collect())
    }

    /// 扩展 / 自定义类型的定义语句：PG 13+ 用 pg_get_extensiondef，老版本退回 CREATE 原文。
    fn server_object_ddl(
        &mut self,
        namespace: Option<&str>,
        kind: tessera_core::server_object::ServerObjectKind,
        name: &str,
    ) -> Result<String> {
        use tessera_core::server_object::ServerObjectKind;
        match kind {
            ServerObjectKind::Extension => {
                let rows = self
                    .client
                    .query(
                        &format!(
                            "SELECT CASE \
                               WHEN to_regprocedure('pg_catalog.pg_get_extensiondef(oid)') IS NOT NULL \
                               THEN pg_catalog.pg_get_extensiondef(e.oid) \
                               ELSE 'CREATE EXTENSION ' || quote_ident(e.extname) || ';' \
                             END \
                             FROM pg_extension e WHERE e.extname = {}",
                            pg_literal(name)
                        ),
                        &[],
                    )
                    .map_err(|e| TesseraError::Sql(e.to_string()))?;
                let row = rows
                    .first()
                    .ok_or_else(|| TesseraError::Sql(format!("扩展不存在: {name}")))?;
                Ok(row.get(0))
            }
            ServerObjectKind::Type => {
                let rows = self
                    .client
                    .query(
                        "SELECT t.oid::int8, t.typtype::text, n.nspname, \
                                format_type(t.typbasetype, t.typtypmod), t.typnotnull, \
                                COALESCE(pg_get_expr(t.typdefaultbin, t.oid), ''), \
                                t.typrelid::int8 \
                         FROM pg_type t \
                         JOIN pg_namespace n ON n.oid = t.typnamespace \
                         WHERE t.typname = $1 \
                           AND n.nspname = COALESCE($2::text, current_schema())",
                        &[&name, &namespace],
                    )
                    .map_err(|e| TesseraError::Sql(e.to_string()))?;
                let row = rows
                    .first()
                    .ok_or_else(|| TesseraError::Sql(format!("类型不存在: {name}")))?;
                let oid: i64 = row.get(0);
                let typtype: String = row.get(1);
                let schema: String = row.get(2);
                let qualified = format!("{}.{}", quote_pg(&schema), quote_pg(name));
                let quote_literal = |text: &str| format!("'{}'", text.replace('\'', "''"));
                match typtype.as_str() {
                    "e" => {
                        let labels = self
                            .client
                            .query(
                                "SELECT enumlabel FROM pg_enum WHERE enumtypid = $1::bigint::oid \
                                 ORDER BY enumsortorder",
                                &[&oid],
                            )
                            .map_err(|e| TesseraError::Sql(e.to_string()))?;
                        let list = labels
                            .iter()
                            .map(|label| quote_literal(&label.get::<_, String>(0)))
                            .collect::<Vec<_>>()
                            .join(", ");
                        Ok(format!("CREATE TYPE {qualified} AS ENUM ({list});"))
                    }
                    "d" => {
                        let base: String = row.get(3);
                        let mut ddl = format!("CREATE DOMAIN {qualified} AS {base}");
                        let default: String = row.get(5);
                        if !default.is_empty() {
                            ddl.push_str(&format!(" DEFAULT {default}"));
                        }
                        if row.get::<_, bool>(4) {
                            ddl.push_str(" NOT NULL");
                        }
                        let checks = self
                            .client
                            .query(
                                "SELECT conname, pg_get_constraintdef(oid, true) \
                                 FROM pg_constraint \
                                 WHERE contypid = $1::bigint::oid AND contype = 'c' \
                                 ORDER BY conname",
                                &[&oid],
                            )
                            .map_err(|e| TesseraError::Sql(e.to_string()))?;
                        for check in checks {
                            ddl.push_str(&format!(
                                " CONSTRAINT {} {}",
                                quote_pg(&check.get::<_, String>(0)),
                                check.get::<_, String>(1)
                            ));
                        }
                        ddl.push(';');
                        Ok(ddl)
                    }
                    "c" => {
                        let relid: i64 = row.get(6);
                        let attrs = self
                            .client
                            .query(
                                "SELECT attname, format_type(atttypid, atttypmod) \
                                 FROM pg_attribute \
                                 WHERE attrelid = $1::bigint::oid AND attnum > 0 \
                                   AND NOT attisdropped \
                                 ORDER BY attnum",
                                &[&relid],
                            )
                            .map_err(|e| TesseraError::Sql(e.to_string()))?;
                        let list = attrs
                            .iter()
                            .map(|attr| {
                                format!(
                                    "{} {}",
                                    quote_pg(&attr.get::<_, String>(0)),
                                    attr.get::<_, String>(1)
                                )
                            })
                            .collect::<Vec<_>>()
                            .join(", ");
                        Ok(format!("CREATE TYPE {qualified} AS ({list});"))
                    }
                    "r" => {
                        let ranges = self
                            .client
                            .query(
                                "SELECT format_type(rngsubtype, NULL) FROM pg_range \
                                 WHERE rngtypid = $1::bigint::oid",
                                &[&oid],
                            )
                            .map_err(|e| TesseraError::Sql(e.to_string()))?;
                        let subtype: String = ranges
                            .first()
                            .map(|range| range.get(0))
                            .ok_or_else(|| TesseraError::Sql(format!("区间类型缺少定义: {name}")))?;
                        Ok(format!(
                            "CREATE TYPE {qualified} AS RANGE (subtype = {subtype});"
                        ))
                    }
                    _ => Err(TesseraError::Unsupported(format!(
                        "不支持生成类型 {name} 的定义语句"
                    ))),
                }
            }
            _ => Err(TesseraError::Unsupported(String::from(
                "PostgreSQL 只有扩展和自定义类型能查看定义语句",
            ))),
        }
    }

    fn table_ddl(&mut self, namespace: Option<&str>, table: &str) -> Result<String> {
        let schema = namespace.unwrap_or("public");
        let lookup = format!(
            "SELECT c.oid::int8, c.relkind::text, pg_get_userbyid(c.relowner), \
                    COALESCE(t.spcname, ''), \
                    COALESCE(obj_description(c.oid, 'pg_class'), ''), \
                    CASE WHEN c.relkind = 'p' \
                         THEN COALESCE(pg_get_partkeydef(c.oid), '') ELSE '' END, \
                    CASE WHEN c.relkind = 'm' THEN c.relispopulated ELSE true END, \
                    pg_get_userbyid(c.relowner) = current_user \
             FROM pg_class c \
             JOIN pg_namespace n ON n.oid = c.relnamespace \
             LEFT JOIN pg_tablespace t ON t.oid = c.reltablespace \
             WHERE n.nspname = '{}' AND c.relname = '{}'",
            pg_literal(schema),
            pg_literal(table)
        );
        let rows = self
            .client
            .query(&lookup, &[])
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        let Some(row) = rows.first() else {
            return Err(TesseraError::Sql(format!("未找到对象 {schema}.{table}")));
        };
        let oid: i64 = row.get(0);
        let relkind: String = row.get(1);
        let owner: String = row.get(2);
        let tablespace: String = row.get(3);
        let comment: String = row.get(4);
        let partkey: String = row.get(5);
        let populated: bool = row.get(6);
        let owned_by_me: bool = row.get(7);

        let qualified = format!("{}.{}", quote_pg(schema), quote_pg(table));

        // 视图 / 物化视图：定义取服务端原文。
        if relkind == "v" || relkind == "m" {
            let defs = self
                .client
                .query(&format!("SELECT pg_get_viewdef({oid}::oid, true)"), &[])
                .map_err(|e| TesseraError::Sql(e.to_string()))?;
            let body = defs
                .first()
                .map(|row| row.get::<_, String>(0))
                .unwrap_or_default();
            let mut ddl = if relkind == "m" {
                format!(
                    "CREATE MATERIALIZED VIEW {qualified} AS\n{body}\nWITH {};",
                    if populated { "DATA" } else { "NO DATA" }
                )
            } else {
                format!("CREATE OR REPLACE VIEW {qualified} AS\n{body};")
            };
            if !comment.is_empty() {
                ddl.push_str(&format!(
                    "\nCOMMENT ON {} {qualified} IS '{}';",
                    if relkind == "m" {
                        "MATERIALIZED VIEW"
                    } else {
                        "VIEW"
                    },
                    pg_literal(&comment)
                ));
            }
            return Ok(ddl);
        }
        // 序列：参数在 `pg_sequences` 里（类型、步长、最值、循环、缓存）。
        if relkind == "S" {
            let params = self
                .client
                .query(
                    &format!(
                        "SELECT data_type::text, start_value, min_value, max_value, \
                                increment_by, cycle, cache_size \
                         FROM pg_sequences \
                         WHERE schemaname = '{}' AND sequencename = '{}'",
                        pg_literal(schema),
                        pg_literal(table)
                    ),
                    &[],
                )
                .map_err(|e| TesseraError::Sql(e.to_string()))?;
            let Some(param) = params.first() else {
                return Err(TesseraError::Sql(format!(
                    "未找到序列 {schema}.{table} 的参数"
                )));
            };
            let data_type: String = param.get(0);
            let start: Option<i64> = param.get(1);
            let min: Option<i64> = param.get(2);
            let max: Option<i64> = param.get(3);
            let increment: i64 = param.get(4);
            let cycle: bool = param.get(5);
            let cache: i64 = param.get(6);

            let mut ddl = format!("CREATE SEQUENCE {qualified}\n  AS {data_type}");
            if let Some(value) = start {
                ddl.push_str(&format!("\n  START WITH {value}"));
            }
            ddl.push_str(&format!("\n  INCREMENT BY {increment}"));
            if let Some(value) = min {
                ddl.push_str(&format!("\n  MINVALUE {value}"));
            }
            if let Some(value) = max {
                ddl.push_str(&format!("\n  MAXVALUE {value}"));
            }
            ddl.push_str(&format!("\n  CACHE {cache}"));
            if cycle {
                ddl.push_str("\n  CYCLE");
            }
            ddl.push(';');
            if !comment.is_empty() {
                ddl.push_str(&format!(
                    "\nCOMMENT ON SEQUENCE {qualified} IS '{}';",
                    pg_literal(&comment)
                ));
            }
            if !owned_by_me {
                ddl.push_str(&format!(
                    "\nALTER SEQUENCE {qualified} OWNER TO {};",
                    quote_pg(&owner)
                ));
            }
            return Ok(ddl);
        }
        if relkind != "r" && relkind != "p" {
            return Err(TesseraError::Unsupported(format!(
                "对象 {schema}.{table} 的类型（{relkind}）暂不支持查看 DDL"
            )));
        }

        let columns = self
            .client
            .query(
                &format!(
                    "SELECT a.attname, format_type(a.atttypid, a.atttypmod), a.attnotnull, \
                        COALESCE(pg_get_expr(d.adbin, d.adrelid), ''), \
                        a.attidentity::text, a.attgenerated::text, \
                        COALESCE(col_description(a.attrelid, a.attnum), ''), \
                        COALESCE(NULLIF(cl.collname, 'default'), '') \
                 FROM pg_attribute a \
                 LEFT JOIN pg_attrdef d \
                   ON d.adrelid = a.attrelid AND d.adnum = a.attnum \
                 LEFT JOIN pg_collation cl \
                   ON cl.oid = a.attcollation AND a.attcollation <> 0 \
                 WHERE a.attrelid = {oid}::oid AND a.attnum > 0 AND NOT a.attisdropped \
                 ORDER BY a.attnum"
                ),
                &[],
            )
            .map_err(|e| TesseraError::Sql(e.to_string()))?;

        let constraints = self
            .client
            .query(
                &format!(
                    "SELECT conname, pg_get_constraintdef(oid) \
                 FROM pg_constraint WHERE conrelid = {oid}::oid \
                 ORDER BY CASE contype \
                     WHEN 'p' THEN 0 WHEN 'u' THEN 1 WHEN 'f' THEN 2 ELSE 3 END, \
                     conname"
                ),
                &[],
            )
            .map_err(|e| TesseraError::Sql(e.to_string()))?;

        let indexes = self
            .client
            .query(
                &format!(
                    "SELECT pg_get_indexdef(i.indexrelid) \
                 FROM pg_index i \
                 WHERE i.indrelid = {oid}::oid \
                   AND NOT EXISTS ( \
                     SELECT 1 FROM pg_constraint c WHERE c.conindid = i.indexrelid \
                   ) \
                 ORDER BY i.indexrelid"
                ),
                &[],
            )
            .map_err(|e| TesseraError::Sql(e.to_string()))?;

        let mut body: Vec<String> = Vec::new();
        let mut column_comments: Vec<String> = Vec::new();
        for row in &columns {
            let name: String = row.get(0);
            let type_name: String = row.get(1);
            let not_null: bool = row.get(2);
            let default: String = row.get(3);
            let identity: String = row.get(4);
            let generated: String = row.get(5);
            let column_comment: String = row.get(6);
            let collation: String = row.get(7);

            let mut parts = vec![quote_pg(&name), type_name];
            if !collation.is_empty() {
                parts.push(format!("COLLATE {}", quote_pg(&collation)));
            }
            match identity.as_str() {
                "a" => parts.push(String::from("GENERATED ALWAYS AS IDENTITY")),
                "d" => parts.push(String::from("GENERATED BY DEFAULT AS IDENTITY")),
                _ => {
                    if generated == "s" && !default.is_empty() {
                        parts.push(format!("GENERATED ALWAYS AS ({default}) STORED"));
                    } else if !default.is_empty() {
                        parts.push(format!("DEFAULT {default}"));
                    }
                }
            }
            if not_null {
                parts.push(String::from("NOT NULL"));
            }
            body.push(parts.join(" "));

            if !column_comment.is_empty() {
                column_comments.push(format!(
                    "COMMENT ON COLUMN {qualified}.{} IS '{}';",
                    quote_pg(&name),
                    pg_literal(&column_comment)
                ));
            }
        }
        for row in &constraints {
            let name: String = row.get(0);
            let definition: String = row.get(1);
            body.push(format!("CONSTRAINT {} {definition}", quote_pg(&name)));
        }

        let mut ddl = format!(
            "CREATE TABLE {qualified} (\n  {}\n)",
            body.join(",\n  ")
        );
        if !partkey.is_empty() {
            ddl.push_str(&format!("\nPARTITION BY {partkey}"));
        }
        if !tablespace.is_empty() {
            ddl.push_str(&format!("\nTABLESPACE {}", quote_pg(&tablespace)));
        }
        ddl.push(';');

        if !comment.is_empty() {
            ddl.push_str(&format!(
                "\nCOMMENT ON TABLE {qualified} IS '{}';",
                pg_literal(&comment)
            ));
        }
        for line in column_comments {
            ddl.push('\n');
            ddl.push_str(&line);
        }
        for row in &indexes {
            let definition: String = row.get(0);
            ddl.push('\n');
            ddl.push_str(&definition);
            ddl.push(';');
        }
        if !owned_by_me {
            ddl.push_str(&format!(
                "\nALTER TABLE {qualified} OWNER TO {};",
                quote_pg(&owner)
            ));
        }
        Ok(ddl)
    }

    /// 对象列表：表、视图、物化视图、序列。
    ///
    /// 不复用 `information_schema.tables`：它只有表和视图，物化视图与序列
    /// 不在里面（物化视图在 `pg_matviews`，序列在 `pg_sequences`）。
    fn schema_in(&mut self, namespace: Option<&str>) -> Result<Vec<TableInfo>> {
        let rows = self
            .client
            .query(
                "SELECT c.relname, c.relkind::text, \
                        COALESCE(obj_description(c.oid, 'pg_class'), '') \
                 FROM pg_class c \
                 JOIN pg_namespace n ON n.oid = c.relnamespace \
                 WHERE n.nspname = COALESCE($1::text, current_schema()) \
                   AND c.relkind IN ('r', 'p', 'v', 'm', 'S') \
                 ORDER BY CASE c.relkind \
                     WHEN 'r' THEN 0 WHEN 'p' THEN 0 \
                     WHEN 'v' THEN 1 WHEN 'm' THEN 2 WHEN 'S' THEN 3 \
                     ELSE 4 END, c.relname",
                &[&namespace],
            )
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        Ok(rows
            .into_iter()
            .map(|row| {
                let name: String = row.get(0);
                let relkind: String = row.get(1);
                let comment: String = row.get(2);
                TableInfo {
                    name,
                    kind: match relkind.as_str() {
                        "v" => TableKind::View,
                        "m" => TableKind::MaterializedView,
                        "S" => TableKind::Sequence,
                        _ => TableKind::Table,
                    },
                    comment: (!comment.is_empty()).then_some(comment),
                }
            })
            .collect())
    }

    fn columns_in(&mut self, namespace: Option<&str>, table: &str) -> Result<Vec<ColumnInfo>> {
        let rows = self
            .client
            .query(
                "SELECT c.column_name, c.data_type, c.is_nullable, \
                        EXISTS ( \
                          SELECT 1 \
                          FROM information_schema.table_constraints tc \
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
                 WHERE c.table_schema = COALESCE($1::text, current_schema()) \
                   AND c.table_name = $2::text \
                 ORDER BY c.ordinal_position",
                &[&namespace, &table],
            )
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        Ok(rows.iter().map(|row| pg_column(row, 0)).collect())
    }

    /// 一条查询取回模式下所有表的列：表多时比默认的逐表查询快得多。
    fn catalog_in(&mut self, namespace: Option<&str>) -> Result<(Vec<TableCatalog>, bool)> {
        let tables = self.schema_in(namespace)?;
        let truncated = tables.len() > CATALOG_TABLE_LIMIT;
        let rows = self
            .client
            .query(
                "SELECT c.table_name, c.column_name, c.data_type, c.is_nullable, \
                        EXISTS ( \
                          SELECT 1 \
                          FROM information_schema.table_constraints tc \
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
                 WHERE c.table_schema = COALESCE($1::text, current_schema()) \
                 ORDER BY c.table_name, c.ordinal_position",
                &[&namespace],
            )
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        let mut columns: HashMap<String, Vec<ColumnInfo>> = HashMap::new();
        for row in &rows {
            let table: String = row.get(0);
            columns.entry(table).or_default().push(pg_column(row, 1));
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
        // 与 `foreign_keys` 相同，只是不按表过滤。
        let sql = "SELECT c.relname, con.conname, a.attname, rc.relname, ra.attname \
                   FROM pg_constraint con \
                   JOIN pg_class c ON c.oid = con.conrelid \
                   JOIN pg_namespace n ON n.oid = c.relnamespace \
                   JOIN pg_class rc ON rc.oid = con.confrelid \
                   JOIN LATERAL unnest(con.conkey, con.confkey) AS k(attnum, refattnum) ON true \
                   JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum = k.attnum \
                   JOIN pg_attribute ra ON ra.attrelid = rc.oid AND ra.attnum = k.refattnum \
                   WHERE con.contype = 'f' \
                     AND ($1::text IS NULL OR n.nspname = $1) \
                   ORDER BY c.relname, con.conname, k.attnum";
        let rows = self
            .client
            .query(sql, &[&namespace])
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        let mut foreign_keys: Vec<(String, ForeignKeyInfo)> = Vec::new();
        for row in &rows {
            let table: String = row.get(0);
            let name: String = row.get(1);
            let column: String = row.get(2);
            let ref_table: String = row.get(3);
            let ref_column: String = row.get(4);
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
                        ref_namespace: namespace.map(str::to_string),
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

    /// 当前 schema 下的函数与存储过程：不含聚合、窗口函数，以及 C / 内部实现。
    fn routines_in(&mut self, namespace: Option<&str>) -> Result<Vec<RoutineInfo>> {
        // `prokind` 是 PostgreSQL 11 才有的；更早的版本用两个布尔列区分，也没有存储过程。
        let version = self.server_version_num()?;
        let sql = if version >= 110_000 {
            "SELECT p.proname, p.prokind, l.lanname, \
                    pg_get_function_arguments(p.oid), \
                    CASE WHEN p.prokind = 'p' THEN NULL ELSE pg_get_function_result(p.oid) END, \
                    obj_description(p.oid, 'pg_proc'), \
                    p.oid::bigint \
             FROM pg_proc p \
             JOIN pg_namespace n ON n.oid = p.pronamespace \
             JOIN pg_language l ON l.oid = p.prolang \
             WHERE n.nspname = COALESCE($1::text, current_schema()) \
               AND p.prokind IN ('f', 'p') \
               AND l.lanname NOT IN ('c', 'internal') \
             ORDER BY p.prokind, p.proname"
        } else {
            "SELECT p.proname, 'f', l.lanname, \
                    pg_get_function_arguments(p.oid), \
                    pg_get_function_result(p.oid), \
                    obj_description(p.oid, 'pg_proc'), \
                    p.oid::bigint \
             FROM pg_proc p \
             JOIN pg_namespace n ON n.oid = p.pronamespace \
             JOIN pg_language l ON l.oid = p.prolang \
             WHERE n.nspname = COALESCE($1::text, current_schema()) \
               AND NOT p.proisagg AND NOT p.proiswindow \
               AND l.lanname NOT IN ('c', 'internal') \
             ORDER BY p.proname"
        };
        let rows = self
            .client
            .query(sql, &[&namespace])
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        Ok(rows
            .iter()
            .map(|row| {
                let kind: String = row.get(1);
                let oid = row.get::<_, i64>(6).max(0) as u64;
                RoutineInfo {
                    name: row.get(0),
                    key: oid.to_string(),
                    kind: if kind == "p" {
                        RoutineKind::Procedure
                    } else {
                        RoutineKind::Function
                    },
                    language: row.get(2),
                    arguments: row.get::<_, Option<String>>(3).unwrap_or_default(),
                    return_type: row.get(4),
                    comment: row.get::<_, Option<String>>(5).filter(|c| !c.is_empty()),
                    oid,
                }
            })
            .collect())
    }

    /// 函数 / 存储过程的完整定义和正文。行号换算在这里做完，前端直接用。
    fn routine_source(
        &mut self,
        _namespace: Option<&str>,
        key: &str,
    ) -> Result<RoutineSource> {
        let oid: i64 = key
            .trim()
            .parse()
            .map_err(|_| TesseraError::Sql(format!("无效的函数标识: {key}")))?;
        let rows = self
            .client
            .query(
                "SELECT pg_get_functiondef(p.oid), p.prosrc FROM pg_proc p WHERE p.oid = $1::bigint::oid",
                &[&oid],
            )
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        let row = rows
            .first()
            .ok_or_else(|| TesseraError::Sql(format!("服务器上找不到 oid 为 {oid} 的函数")))?;
        let ddl = normalize_newlines(&row.get::<_, String>(0));
        let body = normalize_newlines(&row.get::<_, String>(1));
        let body_line_offset = body_line_offset(&ddl, &body);
        Ok(RoutineSource {
            ddl,
            body,
            body_line_offset,
        })
    }

    /// 对象依赖：`pg_depend` + `pg_identify_object` 双向查询。
    ///
    /// 视图/规则对表的依赖记在 `pg_rewrite` 上，所以「被使用」一侧要把
    /// 依赖方是规则的行解析回它所属的视图，否则用户只会看到 `_RETURN`。
    fn object_dependencies(
        &mut self,
        namespace: Option<&str>,
        object: &str,
    ) -> Result<tessera_core::dependency::ObjectDependencies> {
        use tessera_core::dependency::{ObjectDependencies, ObjectDependency};

        let exists = self
            .client
            .query(
                "SELECT 1 FROM pg_class c \
                 JOIN pg_namespace n ON n.oid = c.relnamespace \
                 WHERE c.relname = $1 AND n.nspname = COALESCE($2::text, current_schema())",
                &[&object, &namespace],
            )
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        if exists.is_empty() {
            return Err(TesseraError::Sql(format!("未找到对象: {object}")));
        }

        // 当前对象依赖别人：列类型、默认值、约束、触发器和视图规则都算。
        let uses_rows = self
            .client
            .query(
                "WITH target AS ( \
                   SELECT c.oid AS relid, COALESCE(t.oid, 0) AS typid \
                   FROM pg_class c \
                   JOIN pg_namespace n ON n.oid = c.relnamespace \
                   LEFT JOIN pg_type t ON t.typrelid = c.oid \
                   WHERE c.relname = $1 AND n.nspname = COALESCE($2::text, current_schema()) \
                 ), owned AS ( \
                   SELECT 'pg_class'::regclass AS classid, relid AS objid FROM target \
                   UNION ALL SELECT 'pg_type'::regclass, typid FROM target WHERE typid <> 0 \
                   UNION ALL SELECT 'pg_attrdef'::regclass, a.oid \
                     FROM pg_attrdef a JOIN target ON a.adrelid = target.relid \
                   UNION ALL SELECT 'pg_constraint'::regclass, c.oid \
                     FROM pg_constraint c JOIN target ON c.conrelid = target.relid \
                   UNION ALL SELECT 'pg_trigger'::regclass, t.oid \
                     FROM pg_trigger t JOIN target \
                       ON t.tgrelid = target.relid AND NOT t.tgisinternal \
                   UNION ALL SELECT 'pg_rewrite'::regclass, r.oid \
                     FROM pg_rewrite r JOIN target ON r.ev_class = target.relid \
                 ) \
                 SELECT i.object_type, i.schema, i.name, i.identity, d.deptype::text, \
                        COALESCE( \
                          CASE WHEN d.classid = 'pg_class'::regclass AND d.objsubid > 0 \
                               THEN (SELECT a.attname FROM pg_attribute a \
                                     WHERE a.attrelid = d.objid AND a.attnum = d.objsubid) \
                          END, \
                          CASE WHEN d.refclassid = 'pg_class'::regclass AND d.refobjsubid > 0 \
                               THEN (SELECT a.attname FROM pg_attribute a \
                                     WHERE a.attrelid = d.refobjid AND a.attnum = d.refobjsubid) \
                          END \
                        ) \
                 FROM pg_depend d \
                 JOIN owned o ON o.classid = d.classid AND o.objid = d.objid \
                 LEFT JOIN pg_index ix \
                   ON d.refclassid = 'pg_class'::regclass AND ix.indexrelid = d.refobjid \
                 LEFT JOIN pg_type rt \
                   ON d.refclassid = 'pg_type'::regclass AND rt.oid = d.refobjid \
                 LEFT JOIN pg_class rc \
                   ON rt.typrelid <> 0 AND rc.oid = rt.typrelid \
                  AND rc.relkind IN ('r', 'p', 'v', 'm', 'f') \
                 CROSS JOIN LATERAL pg_identify_object( \
                   CASE WHEN d.refclassid = 'pg_class'::regclass OR rc.oid IS NOT NULL \
                        THEN 'pg_class'::regclass ELSE d.refclassid END, \
                   CASE WHEN d.refclassid = 'pg_class'::regclass AND ix.indrelid IS NOT NULL \
                        THEN ix.indrelid \
                        WHEN d.refclassid = 'pg_class'::regclass THEN d.refobjid \
                        WHEN rc.oid IS NOT NULL THEN rc.oid \
                        ELSE d.refobjid END, \
                   CASE WHEN d.refclassid = 'pg_class'::regclass OR rc.oid IS NOT NULL \
                        THEN 0 ELSE d.refobjsubid END \
                 ) AS i(object_type, schema, name, identity) \
                 WHERE d.deptype IN ('n', 'a', 'i') \
                   AND NOT (d.refclassid = 'pg_class'::regclass \
                            AND d.refobjid = (SELECT relid FROM target)) \
                   AND NOT (d.refclassid = 'pg_type'::regclass \
                            AND d.refobjid = (SELECT typid FROM target)) \
                   AND d.refclassid <> 'pg_namespace'::regclass \
                 ORDER BY i.object_type, i.schema, i.name",
                &[&object, &namespace],
            )
            .map_err(|e| TesseraError::Sql(e.to_string()))?;

        // 谁依赖当前对象：视图规则解析回视图；索引只是表的附属物，不列。
        let used_by_rows = self
            .client
            .query(
                "WITH target AS ( \
                   SELECT c.oid AS relid, COALESCE(t.oid, 0) AS typid \
                   FROM pg_class c \
                   JOIN pg_namespace n ON n.oid = c.relnamespace \
                   LEFT JOIN pg_type t ON t.typrelid = c.oid \
                   WHERE c.relname = $1 AND n.nspname = COALESCE($2::text, current_schema()) \
                 ), refs AS ( \
                   SELECT 'pg_class'::regclass AS refclassid, relid AS refobjid FROM target \
                   UNION ALL SELECT 'pg_type'::regclass, typid FROM target WHERE typid <> 0 \
                 ) \
                 SELECT DISTINCT i.object_type, i.schema, i.name, i.identity, d.deptype::text \
                 FROM pg_depend d \
                 JOIN refs r ON r.refclassid = d.refclassid AND r.refobjid = d.refobjid \
                 CROSS JOIN target \
                 LEFT JOIN pg_rewrite rw \
                   ON d.classid = 'pg_rewrite'::regclass AND rw.oid = d.objid \
                 CROSS JOIN LATERAL pg_identify_object( \
                   CASE WHEN rw.oid IS NOT NULL THEN 'pg_class'::regclass ELSE d.classid END, \
                   CASE WHEN rw.oid IS NOT NULL THEN rw.ev_class ELSE d.objid END, \
                   0 \
                 ) AS i(object_type, schema, name, identity) \
                 WHERE d.deptype IN ('n', 'a', 'i') \
                   AND d.classid NOT IN ('pg_type'::regclass, 'pg_attrdef'::regclass) \
                   AND NOT (rw.oid IS NOT NULL AND rw.ev_class = target.relid) \
                   AND NOT (d.classid = 'pg_constraint'::regclass \
                            AND EXISTS (SELECT 1 FROM pg_constraint c \
                                        WHERE c.oid = d.objid \
                                          AND c.conrelid = target.relid)) \
                   AND i.object_type NOT IN ('index', 'sequence', 'toast table') \
                 ORDER BY i.object_type, i.schema, i.name",
                &[&object, &namespace],
            )
            .map_err(|e| TesseraError::Sql(e.to_string()))?;

        let to_dependency = |row: &Row, detail: Option<String>| {
            let schema: Option<String> = row.get(1);
            let identity: String = row.get::<_, Option<String>>(3).unwrap_or_default();
            let name = row
                .get::<_, Option<String>>(2)
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| dependency_name(&identity, schema.as_deref()));
            ObjectDependency {
                kind: row.get(0),
                schema,
                name,
                identity,
                dependency_type: row.get(4),
                detail: detail.filter(|text| !text.is_empty()),
            }
        };

        let mut deps = ObjectDependencies::default();
        for row in &uses_rows {
            let dep = to_dependency(row, row.get::<_, Option<String>>(5));
            push_dependency(&mut deps.uses, dep);
        }
        for row in &used_by_rows {
            let dep = to_dependency(row, None);
            push_dependency(&mut deps.used_by, dep);
        }
        Ok(deps)
    }

    /// 调试会话另开三条连接（控制、目标、管理），与当前会话互不干扰。
    fn debugger(
        &mut self,
        namespace: Option<&str>,
    ) -> Result<Box<dyn tessera_core::debug::Debugger>> {
        if self.profile.use_http {
            return Err(TesseraError::Unsupported(String::from(
                "通过 HTTP 隧道的连接不支持调试存储过程",
            )));
        }
        let open = || pg_connect(&self.host, self.port, &self.profile).map(PgTransport::new);
        let control = open()?;
        let target = open()?;
        let admin = open()?;
        Ok(Box::new(PgDebugger::new(
            control, target, admin, namespace,
        )))
    }

    fn supports_savepoints(&self) -> bool {
        true
    }

    fn begin(&mut self) -> Result<()> {
        self.client
            .batch_execute("BEGIN")
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        self.in_transaction = true;
        Ok(())
    }

    fn commit(&mut self) -> Result<()> {
        self.client
            .batch_execute("COMMIT")
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        self.in_transaction = false;
        Ok(())
    }

    fn rollback(&mut self) -> Result<()> {
        self.client
            .batch_execute("ROLLBACK")
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        self.in_transaction = false;
        Ok(())
    }

    fn in_transaction(&self) -> bool {
        self.in_transaction
    }

    fn server_version(&mut self) -> Result<String> {
        let row = self
            .client
            .query_one("SHOW server_version", &[])
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        Ok(row.get::<_, String>(0))
    }

    fn ping(&mut self) -> Result<()> {
        self.client
            .simple_query("SELECT 1")
            .map(|_| ())
            .map_err(|e| TesseraError::Connection(e.to_string()))
    }

    /// 表存储统计：`pg_total_relation_size` / `pg_indexes_size`（对应 DBeaver
    /// PostgreSchema.collectObjectStatistics）。行数为 reltuples 估计值，
    /// 从未 ANALYZE 时为 -1，按 None 处理。
    fn table_stats(&mut self, namespace: Option<&str>) -> Result<Vec<TableStat>> {
        let rows = self
            .client
            .query(
                "SELECT c.relname, \
                        pg_catalog.pg_total_relation_size(c.oid), \
                        pg_catalog.pg_indexes_size(c.oid), \
                        c.reltuples::bigint \
                 FROM pg_class c \
                 JOIN pg_namespace n ON n.oid = c.relnamespace \
                 WHERE n.nspname = COALESCE($1, current_schema()) \
                   AND c.relkind IN ('r', 'm', 'p')",
                &[&namespace],
            )
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        Ok(rows
            .iter()
            .map(|row| {
                let estimated: i64 = row.get(3);
                TableStat {
                    name: row.get(0),
                    rows: if estimated >= 0 {
                        Some(estimated as u64)
                    } else {
                        None
                    },
                    size_bytes: Some(row.get::<_, i64>(1).max(0) as u64),
                    index_bytes: Some(row.get::<_, i64>(2).max(0) as u64),
                }
            })
            .collect())
    }

    fn users(&mut self) -> Result<Vec<DbUser>> {
        let rows = self
            .client
            .query(
                "SELECT rolname, rolsuper, rolcanlogin                  FROM pg_roles ORDER BY rolname",
                &[],
            )
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        Ok(rows
            .into_iter()
            .map(|row| DbUser {
                name: row.get(0),
                // PostgreSQL 的用户不带 host 概念，连接由 pg_hba 控制。
                host: String::new(),
                superuser: row.get(1),
                can_login: row.get(2),
                locked: false,
            })
            .collect())
    }

    fn grants(&mut self) -> Result<Vec<Grant>> {
        // information_schema.role_table_grants 覆盖表与视图的授权。
        let rows = self
            .client
            .query(
                "SELECT grantee, table_schema || '.' || table_name, privilege_type, is_grantable                  FROM information_schema.role_table_grants                  ORDER BY grantee, table_schema, table_name, privilege_type",
                &[],
            )
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        Ok(rows
            .into_iter()
            .map(|row| Grant {
                grantee: row.get(0),
                object: row.get(1),
                privilege: row.get(2),
                grantable: row.get::<_, String>(3) == "YES",
            })
            .collect())
    }

    fn grant(&mut self, grantee: &str, object: &str, privilege: &str) -> Result<()> {
        let privilege = pg_safe_privilege(privilege)?;
        let sql = format!(
            "GRANT {privilege} ON {} TO {}",
            pg_relation(object),
            pg_role(grantee)
        );
        self.client
            .simple_query(&sql)
            .map(|_| ())
            .map_err(|e| TesseraError::Sql(e.to_string()))
    }

    fn revoke(&mut self, grantee: &str, object: &str, privilege: &str) -> Result<()> {
        let privilege = pg_safe_privilege(privilege)?;
        let sql = format!(
            "REVOKE {privilege} ON {} FROM {}",
            pg_relation(object),
            pg_role(grantee)
        );
        self.client
            .simple_query(&sql)
            .map(|_| ())
            .map_err(|e| TesseraError::Sql(e.to_string()))
    }

    fn apply_diff(
        &mut self,
        _namespace: Option<&str>,
        table: &str,
        diff: &tessera_core::TableDiff,
    ) -> Result<Vec<String>> {
        use tessera_core::AlterApplier;
        let applier = tessera_core::alter::PostgresApplier;
        let statements = applier
            .apply(table, diff)
            .map_err(TesseraError::Unsupported)?;
        let mut executed = Vec::new();
        for statement in statements {
            // 跳过生成器留下的注释行（PG 删主键需要约束名，拿不到时不出语句）。
            if statement.sql.trim_start().starts_with("--") {
                continue;
            }
            self.client
                .simple_query(&statement.sql)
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
        // 手工拼（默认实现会调回本方法）：先列，再主键、外键、索引。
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

        // pg_indexes 给出索引定义原文；用 indexdef 解析列名不稳，
        // 改从 pg_index 的 indkey 拿列号再映射到 pg_attribute。
        let index_rows = self
            .client
            .query(
                "SELECT i.relname, ix.indisunique, a.attname, ix.indisprimary                  FROM pg_index ix                  JOIN pg_class i ON i.oid = ix.indexrelid                  JOIN pg_class t ON t.oid = ix.indrelid                  JOIN pg_namespace n ON n.oid = t.relnamespace                  JOIN LATERAL unnest(ix.indkey) WITH ORDINALITY AS k(attnum, ord) ON true                  LEFT JOIN pg_attribute a ON a.attrelid = t.oid AND a.attnum = k.attnum                  WHERE t.relname = $1                    AND ($2::text IS NULL OR n.nspname = $2)                  ORDER BY i.relname, k.ord",
                &[&table, &namespace],
            )
            .map_err(|e| TesseraError::Sql(e.to_string()))?;

        let mut indexes: Vec<tessera_core::Index> = Vec::new();
        for row in index_rows {
            let name: String = row.get(0);
            let unique: bool = row.get(1);
            let column: Option<String> = row.get(2);
            let is_primary: bool = row.get(3);
            // 主键索引不重复放进索引列表。
            if is_primary {
                continue;
            }
            let Some(column) = column else { continue };
            let index_column = tessera_core::IndexColumn {
                name: column,
                descending: None,
                prefix_len: None,
            };
            match indexes.iter_mut().find(|index| index.name == name) {
                Some(existing) => existing.columns.push(index_column),
                None => indexes.push(tessera_core::Index {
                    name,
                    unique,
                    columns: vec![index_column],
                    method: None,
                    predicate: None,
                    comment: None,
                }),
            }
        }

        // 唯一约束（不含主键）。
        let mut uniques: Vec<tessera_core::UniqueConstraint> = Vec::new();
        if let Ok(rows) = self.client.query(
            "SELECT tc.constraint_name, kcu.column_name              FROM information_schema.table_constraints tc              JOIN information_schema.key_column_usage kcu                ON kcu.constraint_name = tc.constraint_name               AND kcu.table_schema = tc.table_schema               AND kcu.table_name = tc.table_name              WHERE tc.constraint_type = 'UNIQUE'                AND tc.table_schema = COALESCE($1::text, current_schema())                AND tc.table_name = $2              ORDER BY tc.constraint_name, kcu.ordinal_position",
            &[&namespace, &table],
        ) {
            for row in rows {
                let name: String = row.get(0);
                let column: String = row.get(1);
                match uniques
                    .iter_mut()
                    .find(|item| item.name.as_deref() == Some(name.as_str()))
                {
                    Some(existing) => existing.columns.push(column),
                    None => uniques.push(tessera_core::UniqueConstraint {
                        name: Some(name),
                        columns: vec![column],
                    }),
                }
            }
        }

        // 触发器：pg_get_triggerdef 给出完整定义，正文取 EXECUTE 之后。
        let mut triggers = Vec::new();
        if let Ok(rows) = self.client.query(
            "SELECT t.tgname, pg_get_triggerdef(t.oid)              FROM pg_trigger t              JOIN pg_class c ON c.oid = t.tgrelid              JOIN pg_namespace n ON n.oid = c.relnamespace              WHERE c.relname = $1 AND NOT t.tgisinternal                AND ($2::text IS NULL OR n.nspname = $2)              ORDER BY t.tgname",
            &[&table, &namespace],
        ) {
            for row in rows {
                let name: String = row.get(0);
                let definition: String = row.get(1);
                let upper = definition.to_ascii_uppercase();
                let timing = if upper.contains("INSTEAD OF") {
                    tessera_core::TriggerTiming::InsteadOf
                } else if upper.contains("BEFORE") {
                    tessera_core::TriggerTiming::Before
                } else {
                    tessera_core::TriggerTiming::After
                };
                let event = if upper.contains("INSERT") {
                    tessera_core::TriggerEvent::Insert
                } else if upper.contains("UPDATE") {
                    tessera_core::TriggerEvent::Update
                } else if upper.contains("DELETE") {
                    tessera_core::TriggerEvent::Delete
                } else {
                    continue;
                };
                let body = match upper.find("EXECUTE ") {
                    Some(at) => definition[at..].trim().to_string(),
                    None => definition,
                };
                triggers.push(tessera_core::Trigger {
                    name,
                    timing,
                    event,
                    body,
                });
            }
        }

        // 表注释。
        let comment: Option<String> = self
            .client
            .query(
                "SELECT obj_description(c.oid, 'pg_class')                  FROM pg_class c                  JOIN pg_namespace n ON n.oid = c.relnamespace                  WHERE c.relname = $1 AND ($2::text IS NULL OR n.nspname = $2)",
                &[&table, &namespace],
            )
            .ok()
            .and_then(|rows| rows.first().and_then(|row| row.get::<_, Option<String>>(0)));

        // 分区：pg_inherits 的父表就是当前表，子表用 relispartition 区分。
        // 分区键与策略在父表的 pg_partitioned_table 上，子表只存边界。
        let mut partitions = Vec::new();
        if let Ok(rows) = self.client.query(
            "SELECT c.relname, \
                    CASE pt.partstrat WHEN 'r' THEN 'RANGE' WHEN 'l' THEN 'LIST' \
                         WHEN 'h' THEN 'HASH' ELSE NULL END, \
                    pg_get_expr(c.relpartbound, c.oid), \
                    GREATEST(c.reltuples, 0::real)::bigint, \
                    pg_total_relation_size(c.oid) \
             FROM pg_inherits i \
             JOIN pg_class c ON c.oid = i.inhrelid \
             JOIN pg_class p ON p.oid = i.inhparent \
             JOIN pg_namespace pn ON pn.oid = p.relnamespace \
             LEFT JOIN pg_partitioned_table pt ON pt.partrelid = i.inhparent \
             WHERE p.relname = $1 AND ($2::text IS NULL OR pn.nspname = $2) \
               AND c.relispartition \
             ORDER BY c.relname",
            &[&table, &namespace],
        ) {
            partitions = rows
                .iter()
                .map(|row| tessera_core::Partition {
                    name: row.get(0),
                    method: row.get(1),
                    expression: row.get(2),
                    rows: Some(row.get::<_, i64>(3).max(0) as u64),
                    data_bytes: Some(row.get::<_, i64>(4).max(0) as u64),
                })
                .collect();
        }

        Ok(tessera_core::TableModel {
            name: table.to_string(),
            namespace: namespace.map(str::to_string),
            comment,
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
            foreign_keys,
            uniques,
            checks: Vec::new(),
            triggers,
            options: tessera_core::TableOptions::default(),
            partitions,
        })
    }


    fn foreign_keys(
        &mut self,
        namespace: Option<&str>,
        table: &str,
    ) -> Result<Vec<ForeignKeyInfo>> {
        // 用 pg_constraint 一次拿到多列外键的配对关系：
        // conkey / confkey 是同序的列号数组。
        let sql = "SELECT con.conname,                           a.attname,                           rn.nspname,                           rc.relname,                           ra.attname                    FROM pg_constraint con                    JOIN pg_class c ON c.oid = con.conrelid                    JOIN pg_namespace n ON n.oid = c.relnamespace                    JOIN pg_class rc ON rc.oid = con.confrelid                    JOIN pg_namespace rn ON rn.oid = rc.relnamespace                    JOIN LATERAL unnest(con.conkey, con.confkey) AS k(attnum, refattnum) ON true                    JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum = k.attnum                    JOIN pg_attribute ra ON ra.attrelid = rc.oid AND ra.attnum = k.refattnum                    WHERE con.contype = 'f'                      AND c.relname = $1                      AND ($2::text IS NULL OR n.nspname = $2)                    ORDER BY con.conname, k.attnum";
        let rows = self
            .client
            .query(sql, &[&table, &namespace])
            .map_err(|e| TesseraError::Sql(e.to_string()))?;

        let mut out: Vec<ForeignKeyInfo> = Vec::new();
        for row in rows {
            let name: String = row.get(0);
            let column: String = row.get(1);
            let ref_ns: String = row.get(2);
            let ref_table: String = row.get(3);
            let ref_column: String = row.get(4);
            match out.iter_mut().find(|fk| fk.name.as_deref() == Some(name.as_str())) {
                Some(existing) => {
                    existing.columns.push(column);
                    existing.ref_columns.push(ref_column);
                }
                None => out.push(ForeignKeyInfo {
                    name: Some(name),
                    columns: vec![column],
                    ref_table,
                    ref_namespace: Some(ref_ns),
                    ref_columns: vec![ref_column],
                }),
            }
        }
        Ok(out)
    }

    fn session_id(&mut self) -> Option<String> {
        if let Some(pid) = self.backend_pid {
            return Some(pid.to_string());
        }
        let row = self.client.query_one("SELECT pg_backend_pid()", &[]).ok()?;
        let pid: i32 = row.get(0);
        self.backend_pid = Some(pid);
        Some(pid.to_string())
    }

    fn cancel_handle(&self) -> Option<Box<dyn tessera_core::CancelHandle>> {
        Some(Box::new(PgCancelHandle {
            host: self.host.clone(),
            port: self.port,
            profile: self.profile.clone(),
            backend_pid: self.backend_pid?,
        }))
    }

    fn sessions(&mut self) -> Result<Vec<ServerSession>> {
        let current = self.session_id();
        let rows = self
            .client
            .query(
                "SELECT pid::text, COALESCE(usename, ''), \
                        COALESCE(client_addr::text, 'local'), \
                        COALESCE(datname, ''), \
                        COALESCE(state, ''), \
                        EXTRACT(EPOCH FROM (now() - COALESCE(query_start, backend_start)))::bigint, \
                        COALESCE(state, ''), \
                        COALESCE(query, '') \
                 FROM pg_stat_activity \
                 WHERE pid <> pg_backend_pid() OR pid = pg_backend_pid() \
                 ORDER BY pid",
                &[],
            )
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        Ok(rows
            .into_iter()
            .map(|row| {
                let id: String = row.get(0);
                let is_current = current.as_deref() == Some(id.as_str());
                let seconds: i64 = row.get(5);
                ServerSession {
                    id,
                    user: row.get(1),
                    host: row.get(2),
                    database: row.get(3),
                    command: row.get(4),
                    seconds,
                    state: row.get(6),
                    query: row.get(7),
                    is_current,
                }
            })
            .collect())
    }

    fn kill_session(&mut self, id: &str) -> Result<()> {
        let pid: i32 = id
            .parse()
            .map_err(|_| TesseraError::Sql(format!("非法的会话 id: {id}")))?;
        self.client
            .execute("SELECT pg_terminate_backend($1)", &[&pid])
            .map(|_| ())
            .map_err(|e| TesseraError::Sql(e.to_string()))
    }

    fn supports_locks(&self) -> bool {
        true
    }

    /// 锁等待关系。
    ///
    /// `pg_blocking_pids(pid)` 是 PostgreSQL 9.6+ 的内置函数，已经按锁冲突
    /// 矩阵算好了「谁挡住了谁」；比 DBeaver 手写 8×8 冲突表更短且随版本更新。
    /// 一行对应一个阻塞对，一个会话被多个会话挡住时会有多行。
    fn locks(&mut self) -> Result<Vec<ServerLock>> {
        let rows = self
            .client
            .query(
                "SELECT blocked.pid::text, COALESCE(blocked.usename, ''), \
                        blocker.pid::text, COALESCE(blocker.usename, ''), \
                        COALESCE(blocked.query, ''), COALESCE(blocker.query, ''), \
                        round(EXTRACT(EPOCH FROM (now() - blocked.query_start)))::int8 \
                 FROM pg_stat_activity blocked \
                 CROSS JOIN LATERAL unnest(pg_blocking_pids(blocked.pid)) AS b(pid) \
                 JOIN pg_stat_activity blocker ON blocker.pid = b.pid \
                 WHERE cardinality(pg_blocking_pids(blocked.pid)) > 0 \
                 ORDER BY blocked.pid, blocker.pid",
                &[],
            )
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        Ok(rows
            .into_iter()
            .map(|row| ServerLock {
                blocked_pid: row.get(0),
                blocked_user: row.get(1),
                blocking_pid: row.get(2),
                blocking_user: row.get(3),
                blocked_statement: row.get(4),
                blocking_statement: row.get(5),
                wait_seconds: row.get(6),
            })
            .collect())
    }

    fn alter_table(
        &mut self,
        alter: &TableAlter,
        namespace: Option<&str>,
        table: &str,
    ) -> Result<()> {
        let driver = PostgresDriver;
        for statement in driver.alter_statements(namespace, table, alter)? {
            self.client
                .simple_query(&statement)
                .map_err(|e| TesseraError::Sql(format!("{e}\n{statement}")))?;
        }
        Ok(())
    }

    fn close(&mut self) {}
}
/// 表设计器的 SQL 生成：PostgreSQL 的列变更与注释分开生成。
/// 允许出现在 `GRANT` / `REVOKE` 里的权限名。
const PG_SAFE_PRIVILEGES: &[&str] = &[
    "ALL PRIVILEGES",
    "SELECT",
    "INSERT",
    "UPDATE",
    "DELETE",
    "TRUNCATE",
    "REFERENCES",
    "TRIGGER",
    "CREATE",
    "CONNECT",
    "TEMPORARY",
    "EXECUTE",
    "USAGE",
];

fn pg_safe_privilege(privilege: &str) -> Result<String> {
    let upper = privilege.trim().to_ascii_uppercase();
    let mut checked = Vec::new();
    for part in upper.split(',') {
        let part = part.trim();
        if !PG_SAFE_PRIVILEGES.contains(&part) {
            return Err(TesseraError::Unsupported(format!("不支持的权限名: {part}")));
        }
        checked.push(part);
    }
    Ok(checked.join(", "))
}

/// 双引号包裹标识符。
fn quote_pg(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// 授权对象：`schema.table` 要分别引用，整串引用会变成一个不存在的标识符。
fn pg_relation(object: &str) -> String {
    match object.rsplit_once('.') {
        Some((schema, table)) if !schema.is_empty() && !table.is_empty() => {
            format!("{}.{}", quote_pg(schema), quote_pg(table))
        }
        _ => quote_pg(object),
    }
}

/// 角色名：`PUBLIC` 是关键字，不能加引号（加了就变成名为 PUBLIC 的角色）。
fn pg_role(grantee: &str) -> String {
    if grantee.trim().eq_ignore_ascii_case("public") {
        String::from("PUBLIC")
    } else {
        quote_pg(grantee.trim())
    }
}

/// `pg_identify_object` 对函数 / 约束的 `name` 为空，用 identity 兜底：
/// 函数是 `public.order_count()`，约束是 `orders_user_id_fkey on public.orders`。
fn dependency_name(identity: &str, schema: Option<&str>) -> String {
    if let Some(schema) = schema {
        if let Some(rest) = identity.strip_prefix(&format!("{schema}.")) {
            return rest.to_string();
        }
    }
    if let Some((name, _)) = identity.split_once(" on ") {
        return name.trim_matches('"').to_string();
    }
    identity.to_string()
}

/// 同一目标可能从列和索引两条路径出现；保留一条，合并列名细节。
fn push_dependency(
    list: &mut Vec<tessera_core::dependency::ObjectDependency>,
    dep: tessera_core::dependency::ObjectDependency,
) {
    if let Some(existing) = list.iter_mut().find(|item| {
        item.kind == dep.kind
            && item.schema == dep.schema
            && item.name == dep.name
            && item.identity == dep.identity
            && item.dependency_type == dep.dependency_type
    }) {
        if existing.detail.is_none() {
            existing.detail = dep.detail;
        }
    } else {
        list.push(dep);
    }
}

/// 单引号字符串字面量里转义单引号。
fn pg_literal(text: &str) -> String {
    text.replace('\'', "''")
}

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
    fn add_column_with_comment_emits_two_statements() {
        let driver = PostgresDriver;
        let mut email = column("email", "text");
        email.comment = Some(String::from("登录邮箱"));
        let alter = TableAlter {
            add: vec![email],
            ..Default::default()
        };
        let statements = driver.alter_statements(Some("public"), "users", &alter).unwrap();
        assert_eq!(
            statements,
            vec![
                "ALTER TABLE \"public\".\"users\" ADD COLUMN \"email\" text",
                "COMMENT ON COLUMN \"public\".\"users\".\"email\" IS '登录邮箱'",
            ]
        );
    }

    #[test]
    fn modify_expands_to_type_nullability_and_default() {
        let driver = PostgresDriver;
        let mut name = column("name", "varchar(100)");
        name.not_null = true;
        name.default_value = Some(String::from("''"));
        let alter = TableAlter {
            modify: vec![name],
            ..Default::default()
        };
        let statements = driver.alter_statements(None, "users", &alter).unwrap();
        assert_eq!(
            statements,
            vec![
                "ALTER TABLE \"users\" ALTER COLUMN \"name\" TYPE varchar(100), \
                 ALTER COLUMN \"name\" SET NOT NULL, \
                 ALTER COLUMN \"name\" SET DEFAULT ''",
            ]
        );
    }

    #[test]
    fn primary_key_change_uses_default_constraint_name() {
        let driver = PostgresDriver;
        let alter = TableAlter {
            old_primary_key: vec![String::from("id")],
            new_primary_key: vec![String::from("uuid")],
            ..Default::default()
        };
        let statements = driver.alter_statements(None, "users", &alter).unwrap();
        assert_eq!(
            statements[0],
            "ALTER TABLE \"users\" DROP CONSTRAINT \"users_pkey\", ADD PRIMARY KEY (\"uuid\")"
        );
    }

    #[test]
    fn explain_uses_json_format() {
        assert_eq!(
            PostgresDriver.explain_sql("SELECT 1", &ExplainOptions::default()),
            "EXPLAIN (FORMAT JSON) SELECT 1"
        );
    }

    #[test]
    fn explain_options_follow_dbeaver_rules() {
        let options = ExplainOptions {
            analyze: true,
            verbose: true,
            costs: false,
            buffers: true,
            wal: true,
            timing: false,
            summary: true,
            settings: true,
        };
        assert_eq!(
            PostgresDriver.explain_sql("SELECT 1", &options),
            "EXPLAIN (FORMAT JSON, ANALYZE, VERBOSE, COSTS false, SETTINGS, \
             BUFFERS, WAL, TIMING false, SUMMARY) SELECT 1"
        );
        // 没有 ANALYZE 时，依赖它的选项都要丢掉。
        let no_analyze = ExplainOptions {
            analyze: false,
            timing: false,
            buffers: true,
            wal: true,
            summary: true,
            ..ExplainOptions::default()
        };
        assert_eq!(
            PostgresDriver.explain_sql("SELECT 1", &no_analyze),
            "EXPLAIN (FORMAT JSON) SELECT 1"
        );
    }

    #[test]
    fn explain_statements_wrap_analyze_in_a_transaction() {
        let options = ExplainOptions {
            analyze: true,
            ..ExplainOptions::default()
        };
        assert_eq!(
            PostgresDriver.explain_statements("SELECT 1", &options, false),
            vec![
                String::from("BEGIN"),
                String::from("EXPLAIN (FORMAT JSON, ANALYZE) SELECT 1"),
                String::from("ROLLBACK"),
            ]
        );
        // 已经在事务里（关闭了自动提交）：用 SAVEPOINT，不碰用户事务。
        assert_eq!(
            PostgresDriver.explain_statements("SELECT 1", &options, true),
            vec![
                String::from("SAVEPOINT tessera_explain"),
                String::from("EXPLAIN (FORMAT JSON, ANALYZE) SELECT 1"),
                String::from("ROLLBACK TO SAVEPOINT tessera_explain"),
            ]
        );
    }
}



#[cfg(test)]
mod dependency_tests {
    use super::dependency_name;

    #[test]
    fn function_identity_fills_name() {
        assert_eq!(
            dependency_name("public.order_count()", Some("public")),
            "order_count()"
        );
    }

    #[test]
    fn constraint_identity_fills_name() {
        assert_eq!(
            dependency_name("orders_user_id_fkey on public.orders", Some("public")),
            "orders_user_id_fkey"
        );
    }
}
