use tessera_core::{
    Column, ColumnInfo, Connection, ConnectionForm, ConnectionProfile, Driver, ExplainOptions,
    ForeignKeyInfo, FormField, FormFieldKey, TesseraError, NamespaceOptions, QueryOptions,
    QueryResult, Result, TableAlter, TableInfo, TableKind, TableStat, Value, AlterCapabilities,
    SchemaCapabilities,};
use rusqlite::types::ValueRef;
use rusqlite::Connection as SqliteConn;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

pub struct SqliteDriver;

impl Driver for SqliteDriver {
    fn name(&self) -> &'static str {
        "sqlite"
    }

    /// SQLite 的 `database` 是文件路径，不是模式名，不能当表名前缀。
    /// 显式传入的 namespace（`main`、`temp` 或 ATTACH 的别名）照常使用。
    fn database_is_namespace(&self) -> bool {
        false
    }

    fn display_name(&self) -> &'static str {
        "SQLite"
    }

    /// SQLite 没有主机和账号：常规页只有文件路径一项。
    fn connection_form(&self) -> ConnectionForm {
        ConnectionForm {
            auth_options: Vec::new(),
            default_auth: String::new(),
            fields: vec![FormField::new(
                FormFieldKey::Database,
                "数据库文件",
                "例如 C:\\data\\app.db",
                true,
            )],
            default_database: String::new(),
            note: String::from("SQLite 是本地文件数据库，不需要主机和账号。"),
        }
    }

    /// SQLite 的转储要关掉外键检查，否则回放时表顺序会影响插入。
    fn dump_preamble(&self, _namespace: Option<&str>) -> String {
        String::from("PRAGMA foreign_keys = OFF;\nBEGIN TRANSACTION;\n")
    }

    fn dump_epilogue(&self) -> String {
        String::from("COMMIT;\nPRAGMA foreign_keys = ON;\n")
    }

    /// SQLite 有 ANALYZE / VACUUM / REINDEX（Navicat 手册 p76 的维护菜单）。
    fn supports_maintenance(&self) -> bool {
        true
    }

    /// SQLite 的「库」是文件里 attached 的命名空间，不能新建/改名；
    /// 表和 SQL 导出/导入则完全支持。
    fn schema_capabilities(&self) -> SchemaCapabilities {
        SchemaCapabilities {
            create_namespace: false,
            rename_namespace: false,
            maintenance_database: true,
            has_master_table: true,
            ..SchemaCapabilities::SQL
        }
    }

    /// SQLite 只能加列和删列；改列定义与主键都要重建表。
    fn alter_capabilities(&self) -> AlterCapabilities {
        AlterCapabilities::SQLITE
    }

    /// `EXPLAIN QUERY PLAN` 给出 `id / parent / detail` 的计划行；
    /// 裸 `EXPLAIN` 是字节码，不是用户能读的执行计划。
    fn explain_sql(&self, sql: &str, _options: &ExplainOptions) -> String {
        format!("EXPLAIN QUERY PLAN {sql}")
    }

    /// SQLite 的 ALTER TABLE 只支持 ADD COLUMN / RENAME / DROP COLUMN（3.35+），
    /// 不支持修改列类型与非空约束。超出范围时明确报错，不静默忽略。
    fn alter_statements(
        &self,
        namespace: Option<&str>,
        table: &str,
        alter: &TableAlter,
    ) -> Result<Vec<String>> {
        let qualified = self.qualified(namespace, table);
        let mut statements = Vec::new();

        if !alter.modify.is_empty() {
            let names: Vec<&str> = alter
                .modify
                .iter()
                .map(|column| column.name.as_str())
                .collect();
            return Err(TesseraError::Unsupported(format!(
                "SQLite 不支持修改列定义（{}）；请重建表",
                names.join(", ")
            )));
        }
        if alter.old_primary_key != alter.new_primary_key {
            return Err(TesseraError::Unsupported(String::from(
                "SQLite 不支持修改主键；请重建表",
            )));
        }

        for column in &alter.add {
            let mut def = format!(
                "ALTER TABLE {qualified} ADD COLUMN {} {}",
                self.quote_ident(&column.name),
                column.type_name
            );
            if column.not_null {
                // SQLite 要求带 NOT NULL 时必须给默认值。
                match column.default_value.as_deref() {
                    Some(default) if !default.trim().is_empty() => {
                        def.push_str(&format!(" NOT NULL DEFAULT {}", default.trim()));
                    }
                    _ => {
                        return Err(TesseraError::Unsupported(format!(
                            "SQLite 新增 NOT NULL 列 {} 时必须提供默认值",
                            column.name
                        )));
                    }
                }
            } else if let Some(default) = column.default_value.as_deref() {
                if !default.trim().is_empty() {
                    def.push_str(&format!(" DEFAULT {}", default.trim()));
                }
            }
            statements.push(def);
        }
        for name in &alter.drop {
            statements.push(format!(
                "ALTER TABLE {qualified} DROP COLUMN {}",
                self.quote_ident(name)
            ));
        }
        Ok(statements)
    }

    fn connect(&self, profile: &ConnectionProfile) -> Result<Box<dyn Connection>> {
        // 远程 SQLite 文件只能通过隧道脚本访问；本地路径直接开文件。
        if profile.use_http {
            return crate::http_tunnel::connect(profile, crate::http_tunnel::TunnelDialect::Sqlite);
        }
        let path = if !profile.database.trim().is_empty() {
            profile.database.trim().to_string()
        } else if !profile.host.trim().is_empty() {
            profile.host.trim().to_string()
        } else {
            return Err(TesseraError::Connection("请填写 SQLite 数据库文件路径".into()));
        };
        let conn = SqliteConn::open(&path).map_err(|e| TesseraError::Connection(e.to_string()))?;
        let interrupt = Arc::new(conn.get_interrupt_handle());
        Ok(Box::new(SqliteConnection {
            conn,
            path,
            interrupt,
        }))
    }
}

pub struct SqliteConnection {
    conn: SqliteConn,
    path: String,
    /// rusqlite 的中断句柄。克隆开销很小，可以跨线程持有。
    interrupt: Arc<rusqlite::InterruptHandle>,
}

/// SQLite 的取消句柄。直接转发给 rusqlite 的 `InterruptHandle`。
struct SqliteCancelHandle {
    interrupt: Arc<rusqlite::InterruptHandle>,
}

impl tessera_core::CancelHandle for SqliteCancelHandle {
    fn cancel(&self) -> Result<bool> {
        self.interrupt.interrupt();
        Ok(true)
    }
}

impl SqliteConnection {
    /// 读一个索引的列，按顺序。
    ///
    /// `PRAGMA index_info` 只给列号与列名；表达式索引的列名为空，跳过。
    fn index_columns_of(&self, index: &str) -> Result<Vec<tessera_core::IndexColumn>> {
        let quoted = index.replace('"', "\"\"");
        let mut stmt = self
            .conn
            .prepare(&format!("PRAGMA index_info(\"{quoted}\")"))
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        let rows = stmt
            .query_map([], |row| row.get::<_, Option<String>>(2))
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        let mut out = Vec::new();
        for row in rows {
            let name = row.map_err(|e| TesseraError::Sql(e.to_string()))?;
            if let Some(name) = name {
                out.push(tessera_core::IndexColumn {
                    name,
                    descending: None,
                    prefix_len: None,
                });
            }
        }
        Ok(out)
    }
}


impl SqliteConnection {
    /// SQLite 把触发器定义原文存在 `sqlite_master.sql` 里。
    ///
    /// 解析出时机 / 事件 / 正文；解析不了的定义跳过，不影响其余结构。
    fn triggers_of(&mut self, table: &str) -> Result<Vec<tessera_core::Trigger>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT name, sql FROM sqlite_master                  WHERE type = 'trigger' AND tbl_name = ?1                  ORDER BY name",
            )
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        let rows = stmt
            .query_map([table], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
            })
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        let mut out = Vec::new();
        for row in rows {
            let (name, sql) = row.map_err(|e| TesseraError::Sql(e.to_string()))?;
            let Some(sql) = sql else { continue };
            let Some((timing, event, body)) = parse_sqlite_trigger(&sql) else {
                continue;
            };
            out.push(tessera_core::Trigger {
                name,
                timing,
                event,
                body,
            });
        }
        Ok(out)
    }
}

/// 从 `CREATE TRIGGER ...` 原文里解析时机、事件和 BEGIN...END 正文。
fn parse_sqlite_trigger(
    sql: &str,
) -> Option<(
    tessera_core::TriggerTiming,
    tessera_core::TriggerEvent,
    String,
)> {
    let upper = sql.to_ascii_uppercase();
    let timing = if upper.contains("INSTEAD OF") {
        tessera_core::TriggerTiming::InsteadOf
    } else if upper.contains("BEFORE") {
        tessera_core::TriggerTiming::Before
    } else if upper.contains("AFTER") {
        tessera_core::TriggerTiming::After
    } else {
        return None;
    };
    let event = if upper.contains("INSERT") {
        tessera_core::TriggerEvent::Insert
    } else if upper.contains("UPDATE") {
        tessera_core::TriggerEvent::Update
    } else if upper.contains("DELETE") {
        tessera_core::TriggerEvent::Delete
    } else {
        return None;
    };
    let body = match upper.find("BEGIN") {
        Some(begin) => {
            let start = begin + "BEGIN".len();
            match upper.rfind("END") {
                Some(end) if end > start => sql[start..end].trim().to_string(),
                _ => sql[start..].trim().to_string(),
            }
        }
        None => match upper.find("FOR EACH ROW") {
            Some(at) => sql[at + "FOR EACH ROW".len()..].trim().to_string(),
            None => String::new(),
        },
    };
    Some((timing, event, body))
}

impl Connection for SqliteConnection {
    fn query_with(&mut self, sql: &str, options: QueryOptions) -> Result<QueryResult> {
        let start = Instant::now();
        let mut stmt = self
            .conn
            .prepare(sql)
            .map_err(sqlite_error)?;

        let column_count = stmt.column_count();
        if column_count == 0 {
            drop(stmt);
            let affected = self.conn.execute(sql, []).map_err(sqlite_error)?;
            return Ok(QueryResult {
                columns: Vec::new(),
                rows: Vec::new(),
                affected_rows: Some(affected as u64),
                truncated: false,
                elapsed_ms: start.elapsed().as_millis(),
            });
        }

        let columns: Vec<Column> = (0..column_count)
            .map(|i| Column {
                name: stmt
                    .column_name(i)
                    .map(|s| s.to_string())
                    .unwrap_or_else(|_| format!("column_{i}")),
                type_name: None,
            })
            .collect();

        let mut rows = Vec::new();
        let mut truncated = false;
        let mut cursor = stmt.query([]).map_err(sqlite_error)?;
        while let Some(row) = cursor.next().map_err(sqlite_error)? {
            if rows.len() >= options.max_rows {
                truncated = true;
                break;
            }
            let mut values = Vec::with_capacity(column_count);
            for i in 0..column_count {
                let cell = row.get_ref(i).map_err(sqlite_error)?;
                values.push(convert(cell));
            }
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
        let mut stmt = self
            .conn
            .prepare("PRAGMA database_list")
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        let iter = stmt
            .query_map([], |row| row.get::<_, String>(1))
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        let mut out = Vec::new();
        for item in iter {
            out.push(item.map_err(|e| TesseraError::Sql(e.to_string()))?);
        }
        Ok(out)
    }

    /// SQLite 的「库」是 attach 上来的名字，`main` 永远是当前默认库。
    ///
    /// 默认实现会调 `use_database` 报「不支持切换数据库」，
    /// 于是从 main 库右键「运行 SQL 文件」/ 执行查询都会直接失败。
    /// 这里按 SQLite 的语义处理：切到当前已 attach 的库就是无操作，
    /// 未 attach 的名字才报错（要用 `ATTACH` 显式挂载）。
    fn use_namespace(&mut self, namespace: Option<&str>) -> Result<()> {
        let Some(name) = namespace.map(str::trim).filter(|name| !name.is_empty()) else {
            return Ok(());
        };
        if self.namespaces()?.iter().any(|known| known == name) {
            return Ok(());
        }
        Err(TesseraError::Unsupported(format!(
            "SQLite 未挂载数据库 {name}，请先 ATTACH"
        )))
    }

    fn schema_in(&mut self, namespace: Option<&str>) -> Result<Vec<TableInfo>> {
        let ns = namespace.unwrap_or("main");
        let sql = format!(
            "SELECT name, type FROM {}.sqlite_master \
             WHERE type IN ('table','view') AND name NOT LIKE 'sqlite_%' \
             ORDER BY type, name",
            quote_ident(ns)
        );
        let mut stmt = self
            .conn
            .prepare(&sql)
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        let iter = stmt
            .query_map([], |row| {
                let name: String = row.get(0)?;
                let kind: String = row.get(1)?;
                Ok(TableInfo {
                    name,
                    kind: if kind.eq_ignore_ascii_case("view") {
                        TableKind::View
                    } else {
                        TableKind::Table
                    },
                    // sqlite_master 没有注释概念，留空。
                    comment: None,
                })
            })
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        let mut out = Vec::new();
        for item in iter {
            out.push(item.map_err(|e| TesseraError::Sql(e.to_string()))?);
        }
        Ok(out)
    }

    fn columns_in(&mut self, namespace: Option<&str>, table: &str) -> Result<Vec<ColumnInfo>> {
        let ns = namespace.unwrap_or("main");
        let sql = format!(
            "PRAGMA {}.table_info({})",
            quote_ident(ns),
            quote_ident(table)
        );
        let mut stmt = self
            .conn
            .prepare(&sql)
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        let iter = stmt
            .query_map([], |row| {
                let name: String = row.get(1)?;
                let decl: Option<String> = row.get(2)?;
                let not_null: i64 = row.get(3)?;
                let pk: i64 = row.get(5)?;
                Ok(ColumnInfo {
                    name,
                    type_name: decl,
                    not_null: not_null != 0,
                    primary_key: pk != 0,
                    // PRAGMA table_info 不含注释；默认值在 dflt_value 列（索引 4）。
                    comment: None,
                    default_value: row.get::<_, Option<String>>(4)?,
                    auto_increment: false,
                    unsigned: false,
                    zerofill: false,
                    generated: None,
                })
            })
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        let mut out = Vec::new();
        for item in iter {
            out.push(item.map_err(|e| TesseraError::Sql(e.to_string()))?);
        }
        // PRAGMA 不报告 AUTOINCREMENT：从建表 SQL 里认一下。
        let ddl_sql = format!(
            "SELECT sql FROM {}.sqlite_master WHERE type = 'table' AND name = ?1",
            quote_ident(ns)
        );
        if let Ok(Some(ddl)) = self
            .conn
            .query_row(&ddl_sql, [table], |row| row.get::<_, Option<String>>(0))
        {
            if ddl.to_ascii_uppercase().contains("AUTOINCREMENT") {
                if let Some(column) = out.iter_mut().find(|column| column.primary_key) {
                    column.auto_increment = true;
                }
            }
        }
        Ok(out)
    }

    fn table_ddl(&mut self, namespace: Option<&str>, table: &str) -> Result<String> {
        let ns = namespace.unwrap_or("main");
        let sql = format!(
            "SELECT sql FROM {}.sqlite_master WHERE name = ?1",
            quote_ident(ns)
        );
        let mut stmt = self
            .conn
            .prepare(&sql)
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        let ddl: Option<String> = stmt
            .query_row([table], |row| row.get(0))
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        ddl.ok_or_else(|| TesseraError::Sql(format!("未找到对象 {table} 的 DDL")))
    }

    /// SQLite 没有「数据库」概念：命名空间是文件里 attached 的库，
    /// 所以这里只支持「断开」，不支持新建。
    fn create_namespace(&mut self, name: &str, _options: &NamespaceOptions) -> Result<()> {
        Err(TesseraError::Unsupported(format!(
            "SQLite 不支持新建数据库（{name}）；请换一个数据库文件"
        )))
    }

    fn drop_namespace(&mut self, name: &str) -> Result<()> {
        let sql = format!("DETACH DATABASE {}", quote_ident(name));
        self.conn
            .execute_batch(&sql)
            .map_err(|e| TesseraError::Sql(e.to_string()))
    }

    fn rename_namespace(&mut self, from: &str, to: &str) -> Result<()> {
        Err(TesseraError::Unsupported(format!(
            "SQLite 不支持重命名数据库（{from} → {to}）"
        )))
    }

    fn drop_table(&mut self, namespace: Option<&str>, table: &str) -> Result<()> {
        let ns = namespace.unwrap_or("main");
        let sql = format!(
            "DROP TABLE IF EXISTS {}.{}",
            quote_ident(ns),
            quote_ident(table)
        );
        self.conn
            .execute_batch(&sql)
            .map_err(|e| TesseraError::Sql(e.to_string()))
    }

    /// 视图走 `DROP VIEW`：SQLite 的 `DROP TABLE` 对视图报
    /// 「use DROP VIEW to delete view」。
    fn drop_object(
        &mut self,
        namespace: Option<&str>,
        table: &str,
        kind: tessera_core::TableKind,
    ) -> Result<()> {
        let ns = namespace.unwrap_or("main");
        let keyword = match kind {
            tessera_core::TableKind::View => "DROP VIEW IF EXISTS",
            // 这两个驱动不会产生物化视图/序列对象；真遇到时按表处理。
            _ => "DROP TABLE IF EXISTS",
        };
        let sql = format!("{keyword} {}.{}", quote_ident(ns), quote_ident(table));
        self.conn
            .execute_batch(&sql)
            .map_err(|e| TesseraError::Sql(format!("{e}\n{sql}")))
    }

    /// 一条语句删多张表。
    ///
    /// SQLite 默认不开外键（`PRAGMA foreign_keys`），表之间的引用本来就不
    /// 阻止删除；但批量语句仍比逐条快，也让「一次操作一个结果」保持一致。
    fn drop_tables_batch(
        &mut self,
        namespace: Option<&str>,
        tables: &[String],
    ) -> Option<Result<()>> {
        if tables.is_empty() {
            return Some(Ok(()));
        }
        let ns = namespace.unwrap_or("main");
        // SQLite 的 DROP TABLE 一次只能删一张：用 execute_batch 把多条语句
        // 放进同一个批次，既是一次往返，也是合法语法。
        let sql = tables
            .iter()
            .map(|table| {
                format!(
                    "DROP TABLE IF EXISTS {}.{};",
                    quote_ident(ns),
                    quote_ident(table)
                )
            })
            .collect::<String>();
        Some(
            self.conn
                .execute_batch(&sql)
                .map_err(|e| TesseraError::Sql(format!("{e}\n{sql}"))),
        )
    }

    fn rename_table(&mut self, namespace: Option<&str>, from: &str, to: &str) -> Result<()> {
        let ns = namespace.unwrap_or("main");
        let sql = format!(
            "ALTER TABLE {}.{} RENAME TO {}",
            quote_ident(ns),
            quote_ident(from),
            quote_ident(to)
        );
        self.conn
            .execute_batch(&sql)
            .map_err(|e| TesseraError::Sql(e.to_string()))
    }

    /// SQLite 没有 `CREATE TABLE ... LIKE`，所以取 `sqlite_master` 里的原始
    /// 建表语句，把表名换成目标名后重放。索引与触发器不在这份 DDL 里，
    /// 这里只保证列定义与约束一致。
    fn duplicate_table(
        &mut self,
        namespace: Option<&str>,
        from: &str,
        to: &str,
        with_data: bool,
    ) -> Result<()> {
        let ns = namespace.unwrap_or("main");
        let ddl = self.table_ddl(Some(ns), from)?;
        let renamed = rename_in_create(&ddl, from, to);
        self.conn
            .execute_batch(&renamed)
            .map_err(|e| TesseraError::Sql(format!("{e}
{renamed}")))?;
        if with_data {
            let insert = format!(
                "INSERT INTO {}.{} SELECT * FROM {}.{}",
                quote_ident(ns),
                quote_ident(to),
                quote_ident(ns),
                quote_ident(from)
            );
            if let Err(err) = self.conn.execute_batch(&insert) {
                let _ = self.conn.execute_batch(&format!(
                    "DROP TABLE IF EXISTS {}.{}",
                    quote_ident(ns),
                    quote_ident(to)
                ));
                return Err(TesseraError::Sql(format!("{err}
{insert}")));
            }
        }
        Ok(())
    }

    fn supports_savepoints(&self) -> bool {
        true
    }

    fn begin(&mut self) -> Result<()> {
        self.conn
            .execute_batch("BEGIN")
            .map_err(|e| TesseraError::Sql(e.to_string()))
    }

    fn commit(&mut self) -> Result<()> {
        self.conn
            .execute_batch("COMMIT")
            .map_err(|e| TesseraError::Sql(e.to_string()))
    }

    fn rollback(&mut self) -> Result<()> {
        self.conn
            .execute_batch("ROLLBACK")
            .map_err(|e| TesseraError::Sql(e.to_string()))
    }

    fn in_transaction(&self) -> bool {
        !self.conn.is_autocommit()
    }

    fn server_version(&mut self) -> Result<String> {
        self.conn
            .query_row("SELECT sqlite_version()", [], |row| {
                row.get::<_, String>(0)
            })
            .map_err(|e| TesseraError::Sql(e.to_string()))
    }

    fn ping(&mut self) -> Result<()> {
        self.conn
            .query_row("SELECT 1", [], |_| Ok(()))
            .map_err(|e| TesseraError::Connection(e.to_string()))
    }

    fn alter_table(
        &mut self,
        alter: &TableAlter,
        namespace: Option<&str>,
        table: &str,
    ) -> Result<()> {
        let driver = SqliteDriver;
        for statement in driver.alter_statements(namespace, table, alter)? {
            self.conn
                .execute_batch(&statement)
                .map_err(|e| TesseraError::Sql(format!("{e}\n{statement}")))?;
        }
        Ok(())
    }

    /// 本地文件句柄，不存在服务端回收或 NAT 老化。
    fn needs_keepalive(&self) -> bool {
        false
    }

    fn apply_diff(
        &mut self,
        namespace: Option<&str>,
        table: &str,
        diff: &tessera_core::TableDiff,
    ) -> Result<Vec<String>> {
        use tessera_core::alter::sqlite_rebuild::{needs_rebuild, rebuild_statements};
        use tessera_core::schema::apply_diff_to_model;

        let current = self.table_model(namespace, table)?;
        if needs_rebuild(&current, diff) {
            let target = apply_diff_to_model(&current, diff);
            let statements =
                rebuild_statements(&current, &target).map_err(TesseraError::Unsupported)?;
            // `PRAGMA foreign_keys` 在事务里是空操作，必须在 BEGIN 之前关。
            let _ = self.conn.execute_batch("PRAGMA foreign_keys = OFF");
            let result = (|| -> rusqlite::Result<()> {
                let tx = self.conn.transaction()?;
                for sql in &statements {
                    tx.execute_batch(sql)?;
                }
                tx.commit()
            })();
            let _ = self.conn.execute_batch("PRAGMA foreign_keys = ON");
            result.map_err(sqlite_error)?;
            return Ok(statements);
        }

        use tessera_core::AlterApplier;
        let applier = tessera_core::alter::SqliteApplier;
        let statements = applier
            .apply(table, diff)
            .map_err(TesseraError::Unsupported)?;
        let mut executed = Vec::new();
        for statement in statements {
            self.conn
                .execute_batch(&statement.sql)
                .map_err(|e| TesseraError::Sql(format!("{}：{e}", statement.sql)))?;
            executed.push(statement.sql);
        }
        Ok(executed)
    }

    /// 无主键表整页查询额外选出 `rowid`，编辑/删除时按单行定位。
    ///
    /// WITHOUT ROWID 表没有 rowid，保持原语句；有主键的表也不需要。
    fn table_page_sql(
        &mut self,
        driver: &dyn tessera_core::Driver,
        page: &tessera_core::TableQuery,
    ) -> String {
        let sql = driver.table_page_sql(page);
        let has_rowid = self
            .table_model(page.namespace.as_deref(), &page.table)
            .map(|model| {
                model.primary_key.is_none()
                    && !model
                        .options
                        .extra
                        .iter()
                        .any(|(key, _)| key == "WITHOUT ROWID")
            })
            .unwrap_or(false);
        if has_rowid {
            // 语句一定是 `SELECT * FROM ...`，在 SELECT 后插入伪列。
            sql.replacen("SELECT ", "SELECT rowid AS \"__rowid\", ", 1)
        } else {
            sql
        }
    }

    /// 重建表的预览：把 `BEGIN` / `COMMIT` 也列出来，用户能看到完整脚本。
    fn preview_diff(
        &mut self,
        namespace: Option<&str>,
        table: &str,
        diff: &tessera_core::TableDiff,
    ) -> Result<Option<Vec<tessera_core::alter::AlterStatement>>> {
        use tessera_core::alter::sqlite_rebuild::{needs_rebuild, rebuild_statements};
        use tessera_core::alter::{AlterPhase, AlterStatement};
        use tessera_core::schema::apply_diff_to_model;

        let current = self.table_model(namespace, table)?;
        if !needs_rebuild(&current, diff) {
            return Ok(None);
        }
        let target = apply_diff_to_model(&current, diff);
        let statements =
            rebuild_statements(&current, &target).map_err(TesseraError::Unsupported)?;
        let mut out = vec![AlterStatement {
            phase: AlterPhase::RebuildTable,
            sql: String::from("BEGIN"),
        }];
        out.extend(statements.into_iter().map(|sql| AlterStatement {
            phase: AlterPhase::RebuildTable,
            sql,
        }));
        out.push(AlterStatement {
            phase: AlterPhase::RebuildTable,
            sql: String::from("COMMIT"),
        });
        Ok(Some(out))
    }

    /// 表存储统计：bundled SQLite 启用了 `dbstat` 虚表，按表聚合页大小。
    /// DBeaver CE 的 SQLite 没有这个能力；这里补上。dbstat 不可用时返回空。
    fn table_stats(&mut self, _namespace: Option<&str>) -> Result<Vec<TableStat>> {
        let sql = "SELECT s.name, SUM(d.pgsize) \
                   FROM dbstat d JOIN sqlite_master s ON s.name = d.name \
                   WHERE s.type = 'table' GROUP BY s.name";
        let mut stmt = match self.conn.prepare(sql) {
            Ok(stmt) => stmt,
            Err(_) => return Ok(Vec::new()),
        };
        let rows = match stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        }) {
            Ok(rows) => rows,
            Err(_) => return Ok(Vec::new()),
        };
        let mut stats = Vec::new();
        for row in rows.flatten() {
            stats.push(TableStat {
                name: row.0,
                rows: None,
                size_bytes: Some(row.1.max(0) as u64),
                index_bytes: None,
            });
        }
        Ok(stats)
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

        // PRAGMA index_list 给出索引清单，再对每个索引跑 index_info 拿列。
        let quoted = table.replace('"', "\"\"");
        let mut indexes: Vec<tessera_core::Index> = Vec::new();
        let mut uniques: Vec<tessera_core::UniqueConstraint> = Vec::new();
        {
            let mut stmt = self
                .conn
                .prepare(&format!("PRAGMA index_list(\"{quoted}\")"))
                .map_err(|e| TesseraError::Sql(e.to_string()))?;
            // 列：seq, name, unique, origin, partial
            let rows = stmt
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?,
                        row.get::<_, Option<String>>(3)?,
                    ))
                })
                .map_err(|e| TesseraError::Sql(e.to_string()))?;
            for row in rows {
                let (name, unique, origin) = row.map_err(|e| TesseraError::Sql(e.to_string()))?;
                // origin 为 `pk` 的是主键索引，不重复列出。
                if origin.as_deref() == Some("pk") {
                    continue;
                }
                let index_columns = self.index_columns_of(&name)?;
                if index_columns.is_empty() {
                    continue;
                }
                // origin 为 `u` 的是 UNIQUE 约束；放进 uniques，设计器用它
                // 回显列上的「唯一」勾选。显式创建的唯一索引仍是索引。
                if origin.as_deref() == Some("u") {
                    uniques.push(tessera_core::UniqueConstraint {
                        name: Some(name),
                        columns: index_columns
                            .into_iter()
                            .map(|column| column.name)
                            .collect(),
                    });
                    continue;
                }
                indexes.push(tessera_core::Index {
                    name,
                    unique: unique != 0,
                    columns: index_columns,
                    method: None,
                    predicate: None,
                    comment: None,
                });
            }
        }

        // STRICT / WITHOUT ROWID 只存在于建表语句里，没有 pragma 能直接读
        // （`pragma_table_list` 要 3.37+，这里用 DDL 原文判断，兼容更广）。
        let mut options = tessera_core::TableOptions::default();
        let ns = namespace.unwrap_or("main");
        let create_sql: Option<String> = self
            .conn
            .query_row(
                &format!(
                    "SELECT sql FROM {}.sqlite_master WHERE type = 'table' AND name = ?1",
                    SqliteDriver.quote_ident(ns)
                ),
                [table],
                |row| row.get(0),
            )
            .ok();
        if let Some(create_sql) = create_sql {
            let tokens: Vec<String> = create_sql
                .split(|ch: char| {
                    ch.is_whitespace() || ch == '(' || ch == ')' || ch == ','
                })
                .map(|token| token.trim_matches('"').to_uppercase())
                .collect();
            if tokens.iter().any(|token| token == "STRICT") {
                options
                    .extra
                    .push((String::from("STRICT"), String::from("true")));
            }
            if create_sql.to_uppercase().contains("WITHOUT ROWID") {
                options
                    .extra
                    .push((String::from("WITHOUT ROWID"), String::from("true")));
            } else if primary_key.is_none() {
                options
                    .extra
                    .push((String::from("ROWID"), String::from("可用")));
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
            foreign_keys,
            uniques,
            checks: Vec::new(),
            triggers: self.triggers_of(table).unwrap_or_default(),
            options,
            partitions: Vec::new(),
        })
    }


    fn foreign_keys(
        &mut self,
        _namespace: Option<&str>,
        table: &str,
    ) -> Result<Vec<ForeignKeyInfo>> {
        // PRAGMA 的表名不能参数化，只能拼；用双引号转义防注入。
        let quoted = table.replace('"', "\"\"");
        let sql = format!("PRAGMA foreign_key_list(\"{quoted}\")");
        let mut stmt = self
            .conn
            .prepare(&sql)
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        // 列：id, seq, table, from, to, on_update, on_delete, match
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, Option<String>>(4)?,
                ))
            })
            .map_err(|e| TesseraError::Sql(e.to_string()))?;

        let mut out: Vec<ForeignKeyInfo> = Vec::new();
        for row in rows {
            let (id, ref_table, column, ref_column) =
                row.map_err(|e| TesseraError::Sql(e.to_string()))?;
            let Some(ref_column) = ref_column else {
                // `to` 为空表示引用目标表的主键，SQLite 不给出列名。
                continue;
            };
            let key = format!("fk_{id}");
            match out.iter_mut().find(|fk| fk.name.as_deref() == Some(key.as_str())) {
                Some(existing) => {
                    existing.columns.push(column);
                    existing.ref_columns.push(ref_column);
                }
                None => out.push(ForeignKeyInfo {
                    // SQLite 不暴露约束名，用 id 造一个稳定的。
                    name: Some(key),
                    columns: vec![column],
                    ref_table,
                    ref_namespace: None,
                    ref_columns: vec![ref_column],
                }),
            }
        }
        Ok(out)
    }

    fn cancel_handle(&self) -> Option<Box<dyn tessera_core::CancelHandle>> {
        Some(Box::new(SqliteCancelHandle {
            interrupt: Arc::clone(&self.interrupt),
        }))
    }

    fn close(&mut self) {
        let _ = &self.path;
    }
}

/// SQLite 的错误码 19（约束冲突）翻成用户能看懂的中文。
fn sqlite_error(err: rusqlite::Error) -> TesseraError {
    if let rusqlite::Error::SqliteFailure(code, message) = &err {
        if code.code == rusqlite::ErrorCode::ConstraintViolation {
            return TesseraError::Sql(format!(
                "约束冲突：{}",
                message.as_deref().unwrap_or("违反唯一 / 非空 / 外键约束")
            ));
        }
    }
    TesseraError::Sql(err.to_string())
}

/// SQLite 的类型亲和性（按 sqlite.org/datatype3 的规则）。
///
/// 顺序很重要：`CHARINT` 同时含 CHAR 与 INT，SQLite 的实际规则是
/// 先看 INT，再看 CHAR/CLOB/TEXT。未知类型按 TEXT 处理。
pub fn affinity(declared: &str) -> &'static str {
    let text = declared.to_uppercase();
    if text.contains("INT") {
        return "INTEGER";
    }
    if text.contains("CHAR")
        || text.contains("CLOB")
        || text.contains("TEXT")
        || text.starts_with("DATE")
        || text.starts_with("TIME")
    {
        return "TEXT";
    }
    if text.contains("BLOB") || text.contains("GUID") {
        return "BLOB";
    }
    if text.contains("REAL") || text.contains("FLOA") || text.contains("DOUB") {
        return "REAL";
    }
    if text.contains("NUMERIC") || text.contains("DECIMAL") || text.contains("BOOL") {
        return "NUMERIC";
    }
    "TEXT"
}

fn convert(cell: ValueRef<'_>) -> Value {
    match cell {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(v) => Value::Integer(v),
        ValueRef::Real(v) => Value::Real(v),
        ValueRef::Text(bytes) => Value::Text(String::from_utf8_lossy(bytes).to_string()),
        ValueRef::Blob(bytes) => Value::Blob(bytes.to_vec()),
    }
}

/// 把 `CREATE TABLE ...` 里的表名替换成新名字。
///
/// SQLite 的原始 DDL 形如 `CREATE TABLE "users" (...)` 或
/// `CREATE TABLE users (...)`，两种引号形式都要能换。
fn rename_in_create(ddl: &str, from: &str, to: &str) -> String {
    let quoted_from = quote_ident(from);
    let quoted_to = quote_ident(to);
    if let Some(rest) = ddl.strip_prefix("CREATE TABLE") {
        // 保留 IF NOT EXISTS 之类的修饰词，只替换紧跟其后的表名。
        let trimmed = rest.trim_start();
        let (head, tail) = if let Some(after) = trimmed.strip_prefix(&quoted_from) {
            (rest[..rest.len() - trimmed.len()].to_string(), after.to_string())
        } else if let Some(after) = trimmed.strip_prefix(from) {
            (rest[..rest.len() - trimmed.len()].to_string(), after.to_string())
        } else {
            return ddl.to_string();
        };
        return format!("CREATE TABLE{head}{quoted_to}{tail}");
    }
    ddl.to_string()
}

fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// 创建一个可玩的示例数据库（用户、订单两张表）。
pub fn create_demo_database(path: &Path) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let conn = SqliteConn::open(path).map_err(|e| TesseraError::Connection(e.to_string()))?;
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS users (
            id       INTEGER PRIMARY KEY AUTOINCREMENT,
            name     TEXT NOT NULL,
            email    TEXT UNIQUE,
            city     TEXT,
            created_at TEXT DEFAULT (datetime('now'))
        );
        CREATE TABLE IF NOT EXISTS orders (
            id       INTEGER PRIMARY KEY AUTOINCREMENT,
            user_id  INTEGER NOT NULL REFERENCES users(id),
            amount   REAL NOT NULL,
            status   TEXT NOT NULL DEFAULT 'pending',
            created_at TEXT DEFAULT (datetime('now'))
        );
        CREATE VIEW IF NOT EXISTS v_order_summary AS
            SELECT u.name AS user_name, COUNT(o.id) AS order_count, SUM(o.amount) AS total
            FROM users u LEFT JOIN orders o ON o.user_id = u.id
            GROUP BY u.id;
        "#,
    )
    .map_err(|e| TesseraError::Sql(e.to_string()))?;

    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))
        .map_err(|e| TesseraError::Sql(e.to_string()))?;
    if count == 0 {
        let users = [
            ("张三", "zhang@example.com", "北京"),
            ("李四", "li@example.com", "上海"),
            ("王五", "wang@example.com", "深圳"),
            ("Alice", "alice@example.com", "Hangzhou"),
            ("Bob", "bob@example.com", "Chengdu"),
        ];
        for (name, email, city) in users {
            conn.execute(
                "INSERT INTO users(name, email, city) VALUES (?1, ?2, ?3)",
                rusqlite::params![name, email, city],
            )
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        }
        let statuses = ["paid", "pending", "cancelled", "refunded"];
        for i in 0..24 {
            let user_id = (i % 5) + 1;
            let amount = 99.0 + (i as f64) * 17.5;
            let status = statuses[i % statuses.len()];
            conn.execute(
                "INSERT INTO orders(user_id, amount, status) VALUES (?1, ?2, ?3)",
                rusqlite::params![user_id, amount, status],
            )
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tessera_core::Driver;

    fn temp_db(name: &str) -> std::path::PathBuf {
        let mut path = std::env::temp_dir();
        let unique = format!(
            "tessera_test_{}_{}_{}.db",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            name
        );
        path.push(unique);
        path
    }

    #[test]
    fn demo_database_roundtrip() {
        let path = temp_db("roundtrip");
        create_demo_database(&path).expect("create demo");

        let mut profile = ConnectionProfile::new("sqlite", "t");
        profile.database = path.display().to_string();
        let mut conn = SqliteDriver.connect(&profile).expect("connect");

        let namespaces = conn.namespaces().expect("namespaces");
        assert!(namespaces.contains(&String::from("main")));

        let schema = conn.schema_in(Some("main")).expect("schema");
        let names: Vec<&str> = schema.iter().map(|t| t.name.as_str()).collect();
        assert!(names.contains(&"users"));
        assert!(names.contains(&"orders"));
        assert!(names.contains(&"v_order_summary"));

        let columns = conn.columns_in(Some("main"), "users").expect("columns");
        assert!(columns.iter().any(|c| c.name == "id" && c.primary_key));
        assert!(columns.iter().any(|c| c.name == "email"));

        let result = conn
            .query("SELECT COUNT(*) AS n FROM users")
            .expect("query");
        assert_eq!(result.columns.len(), 1);
        assert_eq!(result.rows.len(), 1);
        assert!(matches!(result.rows[0][0], Value::Integer(n) if n >= 5));

        let affected = conn
            .query("INSERT INTO users(name) VALUES ('测试')")
            .expect("insert");
        assert_eq!(affected.affected_rows, Some(1));

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn transactions_rollback() {
        let path = temp_db("tx");
        create_demo_database(&path).expect("create demo");
        let mut profile = ConnectionProfile::new("sqlite", "t");
        profile.database = path.display().to_string();
        let mut conn = SqliteDriver.connect(&profile).expect("connect");

        assert!(!conn.in_transaction());
        conn.begin().expect("begin");
        assert!(conn.in_transaction());
        conn.query("INSERT INTO users(name) VALUES ('tx-user')")
            .expect("insert");
        conn.rollback().expect("rollback");
        assert!(!conn.in_transaction());

        let result = conn
            .query("SELECT COUNT(*) AS n FROM users WHERE name = 'tx-user'")
            .expect("count");
        assert!(matches!(result.rows[0][0], Value::Integer(0)));

        let _ = std::fs::remove_file(&path);
    }
}
/// 表设计器的 SQL 生成：SQLite 只支持 ADD/DROP COLUMN，且 NOT NULL 必须带默认值。
#[cfg(test)]
mod alter_tests {
    use super::*;
    use tessera_core::ColumnDef;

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
    fn add_and_drop_column() {
        let driver = SqliteDriver;
        let alter = TableAlter {
            add: vec![column("age", "INTEGER")],
            drop: vec![String::from("legacy")],
            ..Default::default()
        };
        let statements = driver.alter_statements(None, "users", &alter).unwrap();
        assert_eq!(
            statements,
            vec![
                "ALTER TABLE \"users\" ADD COLUMN \"age\" INTEGER",
                "ALTER TABLE \"users\" DROP COLUMN \"legacy\"",
            ]
        );
    }

    #[test]
    fn not_null_add_requires_default() {
        let driver = SqliteDriver;
        let mut required = column("email", "TEXT");
        required.not_null = true;
        let alter = TableAlter {
            add: vec![required],
            ..Default::default()
        };
        assert!(driver.alter_statements(None, "users", &alter).is_err());

        let mut with_default = column("email", "TEXT");
        with_default.not_null = true;
        with_default.default_value = Some(String::from("''"));
        let alter = TableAlter {
            add: vec![with_default],
            ..Default::default()
        };
        let statements = driver.alter_statements(None, "users", &alter).unwrap();
        assert_eq!(
            statements,
            vec!["ALTER TABLE \"users\" ADD COLUMN \"email\" TEXT NOT NULL DEFAULT ''"]
        );
    }

    #[test]
    fn modify_and_primary_key_are_rejected() {
        let driver = SqliteDriver;
        let modify = TableAlter {
            modify: vec![column("age", "BIGINT")],
            ..Default::default()
        };
        let error = driver
            .alter_statements(None, "users", &modify)
            .unwrap_err()
            .to_string();
        assert!(error.contains("不支持修改列定义"));

        let pk = TableAlter {
            old_primary_key: vec![String::from("id")],
            new_primary_key: vec![String::from("uuid")],
            ..Default::default()
        };
        let error = driver
            .alter_statements(None, "users", &pk)
            .unwrap_err()
            .to_string();
        assert!(error.contains("不支持修改主键"));
    }
}

#[cfg(test)]
mod trigger_parse_tests {
    use super::{affinity, parse_sqlite_trigger};
    use tessera_core::{TriggerEvent, TriggerTiming};

    #[test]
    fn parses_after_insert_trigger() {
        let sql = "CREATE TRIGGER trg AFTER INSERT ON users FOR EACH ROW BEGIN UPDATE stats SET n = n + 1; END";
        let (timing, event, body) = parse_sqlite_trigger(sql).expect("parse");
        assert!(matches!(timing, TriggerTiming::After));
        assert!(matches!(event, TriggerEvent::Insert));
        assert_eq!(body, "UPDATE stats SET n = n + 1;");
    }

    #[test]
    fn parses_instead_of_delete_trigger() {
        let sql = "create trigger trg instead of delete on v_users begin delete from users; end";
        let (timing, event, _body) = parse_sqlite_trigger(sql).expect("parse");
        assert!(matches!(timing, TriggerTiming::InsteadOf));
        assert!(matches!(event, TriggerEvent::Delete));
    }

    #[test]
    fn rejects_non_trigger_sql() {
        assert!(parse_sqlite_trigger("CREATE TABLE users (id int)").is_none());
    }

    #[test]
    fn affinity_follows_sqlite_rules() {
        assert_eq!(affinity("INTEGER"), "INTEGER");
        assert_eq!(affinity("VARCHAR(20)"), "TEXT");
        assert_eq!(affinity("GUID"), "BLOB");
        assert_eq!(affinity("DOUBLE PRECISION"), "REAL");
        assert_eq!(affinity("DECIMAL(10,2)"), "NUMERIC");
        assert_eq!(affinity("DATETIME"), "TEXT");
        assert_eq!(affinity("JSON"), "TEXT");
        // CHARINT 同时含 CHAR 与 INT：先命中 INT。
        assert_eq!(affinity("CHARINT"), "INTEGER");
    }

    /// SQLite 的 database 是文件路径，不能当表名的模式前缀。
    ///
    /// 数据对比、数据传输和数据剖析都会在没有显式 namespace 时回退到
    /// `profile.database`；对 SQLite 来说那会拼出 `"D:\...\app.db"."users"`。
    #[test]
    fn database_path_is_not_a_schema_prefix() {
        use tessera_core::Driver;
        let driver = crate::sqlite::SqliteDriver;
        assert_eq!(driver.namespace_or_database(None, r"D:\data\app.db"), None);
        assert_eq!(driver.namespace_or_database(None, ""), None);
        assert_eq!(
            driver.namespace_or_database(Some("main"), r"D:\data\app.db"),
            Some("main")
        );
        assert_eq!(driver.qualified(None, "users"), "\"users\"");
    }
}
