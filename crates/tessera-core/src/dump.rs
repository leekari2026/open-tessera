//! SQL 转储：把结构 + 数据渲染成可直接回放的 SQL 脚本。
//!
//! 选项面板是「创建表 / 添加 DROP TABLE / 完整插入语句 / 扩展插入语句 /
//! 锁定表以便写入」这几项的组合。
//!
//! 方言差异由 `Driver` 的几个钩子承担：前导语句、DROP 语句、插入前缀。
//! 这里只负责编排：列出表 → 取 DDL → 取行 → 拼 INSERT。

use crate::driver::{Connection, Driver, QueryOptions, TableCatalog};
use crate::error::Result;
use crate::value::Value;

/// 转储选项：对应「转储 SQL 文件」对话框里的勾选项。
#[derive(Debug, Clone)]
pub struct DumpOptions {
    /// 要转储的库/模式；`None` 表示连接当前默认。
    pub namespace: Option<String>,
    /// 只导出这些表；空表示全部。
    pub tables: Vec<String>,
    /// 创建表（结构）。
    pub include_structure: bool,
    /// 导出数据。
    pub include_data: bool,
    /// 建表前先 `DROP TABLE IF EXISTS`。
    pub add_drop: bool,
    /// 完整插入语句：`INSERT INTO t (a, b) VALUES ...`。
    pub complete_inserts: bool,
    /// 扩展插入语句：一条 INSERT 带多行 VALUES。
    pub extended_inserts: bool,
    /// 扩展插入时每条语句最多多少行。
    pub rows_per_insert: usize,
    /// 语句里的表名是否带库前缀（`db.table`）。
    ///
    /// 默认 `false`：脚本只含 `CREATE TABLE t` / `INSERT INTO t`，
    /// 可以导进任意库。带上前缀会把脚本绑死在导出时那个库上——
    /// 导进改名后的库要先手工改全文。
    ///
    /// 仅当需要在**同一个连接**里跨库写入时才有必要打开。
    pub qualify_tables: bool,
    /// 生成「遇到重复键就跳过」的插入语句（MySQL/SQLite 前缀、PostgreSQL
    /// `ON CONFLICT DO NOTHING`）。在生成 SQL 时处理，不能事后做字符串替换：
    /// 值里出现 `INSERT INTO` 也会被改掉，字符串里的换行还会把后缀插进字面量。
    pub ignore_duplicates: bool,
}

impl Default for DumpOptions {
    fn default() -> Self {
        Self {
            namespace: None,
            tables: Vec::new(),
            include_structure: true,
            include_data: true,
            add_drop: true,
            complete_inserts: true,
            extended_inserts: true,
            rows_per_insert: 250,
            qualify_tables: false,
            ignore_duplicates: false,
        }
    }
}

/// 一次转储的统计。
#[derive(Debug, Clone, Default)]
pub struct DumpStats {
    pub tables: usize,
    pub rows: usize,
    /// 数据超过 [`DUMP_ROW_LIMIT`] 而被截断的表。脚本里会写警告注释；
    /// 库到库传输看到这个列表必须报错，不能把半份数据当成功。
    pub truncated_tables: Vec<String>,
}

/// 单表一次最多取多少行，避免超大表把会话线程内存吃光。
pub const DUMP_ROW_LIMIT: usize = 1_000_000;

/// 导出进度的一次快照。
///
/// 大库导出可能跑几十秒到几分钟，没有进度用户不知道卡在哪。
/// `tables_done / tables_total` 是主进度，`rows_done` 是辅助信息
/// （表的行数事先不知道，只有导出到那一步才累积出来）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DumpProgress {
    /// 已完成的对象数（表 + 视图）。
    pub tables_done: usize,
    /// 待处理的对象总数。
    pub tables_total: usize,
    /// 已写入的 INSERT 行数。
    pub rows_done: usize,
    /// 当前正在处理的对象名；阶段切换时为空。
    pub current: String,
    /// 当前所处的阶段。
    pub phase: DumpPhase,
}

/// 导出阶段，用于给进度条配文案。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DumpPhase {
    /// 正在读库结构（列目录 + 对象清单）。
    #[default]
    ReadingCatalog,
    /// 正在逐表导出。
    WritingTables,
    /// 收尾（写 epilogue）。
    Finishing,
}

impl DumpProgress {
    /// 0.0 ~ 1.0 的完成比例。总数为 0 时按 0 处理，避免除零。
    pub fn fraction(&self) -> f32 {
        if self.tables_total == 0 {
            return match self.phase {
                DumpPhase::ReadingCatalog => 0.0,
                DumpPhase::Finishing => 1.0,
                DumpPhase::WritingTables => 0.0,
            };
        }
        (self.tables_done as f32 / self.tables_total as f32).clamp(0.0, 1.0)
    }
}

/// 把结构 + 数据渲染成 SQL 脚本（整份留在内存里）。
///
/// 只给库到库传输这类「生成后马上在进程内消费」的场景用；
/// 导出到文件请走 [`dump_sql_to`]，别让整份脚本经过 IPC。
pub fn dump_sql(
    connection: &mut dyn Connection,
    driver: &dyn Driver,
    options: &DumpOptions,
    on_progress: impl FnMut(&DumpProgress),
) -> Result<(String, DumpStats)> {
    let mut buf = Vec::new();
    let stats = dump_sql_to(connection, driver, options, &mut buf, on_progress)?;
    // 写入内容全部来自 Rust 字符串，必然是合法 UTF-8。
    let sql = String::from_utf8(buf).expect("dump output must be UTF-8");
    Ok((sql, stats))
}

/// 把结构 + 数据渲染成 SQL 脚本，**流式写入** `out`。
///
/// 整库转储可能有几百 MB 甚至更大：脚本经 NDJSON → 主进程 → 渲染进程
/// 来回搬运会在 V8 里驻留多份副本，大库直接把主进程撑爆（实测闪退）。
/// 所以文件导出由会话线程直接写盘，事件里只回统计与路径。
///
/// `on_progress` 在每个对象开始/结束时被调用；传 `|_| {}` 表示不关心进度。
pub fn dump_sql_to(
    connection: &mut dyn Connection,
    driver: &dyn Driver,
    options: &DumpOptions,
    out: &mut dyn std::io::Write,
    mut on_progress: impl FnMut(&DumpProgress),
) -> Result<DumpStats> {
    let namespace = options.namespace.as_deref();
    // 读库用 namespace，写语句用 `script_ns`：两者分开，脚本才不会绑死库名。
    let script_ns = if options.qualify_tables { namespace } else { None };
    let mut stats = DumpStats::default();
    let mut progress = DumpProgress {
        phase: DumpPhase::ReadingCatalog,
        ..DumpProgress::default()
    };
    on_progress(&progress);

    out.write_all(driver.dump_preamble(script_ns).as_bytes())?;
    out.write_all(b"\n")?;

    let catalog = connection.catalog_in(namespace)?;
    let catalog: Vec<TableCatalog> = if options.tables.is_empty() {
        catalog.0
    } else {
        let wanted: Vec<String> = options.tables.iter().map(|t| t.to_lowercase()).collect();
        catalog
            .0
            .into_iter()
            .filter(|table| wanted.contains(&table.table.name.to_lowercase()))
            .collect()
    };

    // 结构读完了，进入逐表导出阶段。
    progress.tables_total = catalog.len();
    progress.phase = DumpPhase::WritingTables;
    on_progress(&progress);

    for table in &catalog {
        let name = &table.table.name;
        progress.current = name.clone();
        on_progress(&progress);
        // 视图 / 物化视图 / 序列只有定义，没有可回放的数据：
        // 对视图发 INSERT 会被服务端拒绝，序列连列都没有。
        let no_data = !matches!(table.table.kind, crate::driver::TableKind::Table);
        write!(
            out,
            "\n-- ----------------------------\n-- Table structure for {name}\n-- ----------------------------\n"
        )?;

        if options.include_structure {
            if options.add_drop
                && matches!(table.table.kind, crate::driver::TableKind::Table)
            {
                // 只给表写 DROP TABLE；视图/物化视图/序列的删除语句不是它。
                out.write_all(driver.dump_drop(script_ns, name).as_bytes())?;
                out.write_all(b"\n")?;
            }
            // 优先用服务端 DDL（含索引、约束、引擎参数）；拿不到时按列拼一份。
            let ddl = match connection.table_ddl(namespace, name) {
                Ok(ddl) => ddl,
                Err(_) if no_data => {
                    // 视图 / 物化视图 / 序列拿不到 DDL 时不能按列拼一份
                    // CREATE TABLE——那会生成一个结构完全错误的对象。
                    progress.tables_done += 1;
                    stats.tables += 1;
                    on_progress(&progress);
                    continue;
                }
                Err(_) => synthesize_create(driver, script_ns, &table.table.name, &table.columns),
            };
            out.write_all(ensure_terminated(&ddl).as_bytes())?;
            out.write_all(b"\n")?;
        }

        if options.include_data && !no_data {
            let select = driver.preview_sql(namespace, name, DUMP_ROW_LIMIT);
            let result = connection.query_with(
                &select,
                QueryOptions {
                    max_rows: DUMP_ROW_LIMIT,
                },
            )?;
            let column_names: Vec<String> = result.columns.iter().map(|c| c.name.clone()).collect();
            if result.truncated {
                // 不能静默少数据：脚本里留一条明显警告，传输方也据此报错。
                writeln!(
                    out,
                    "-- 警告：表 {name} 超过 {} 行，下面只包含前 {} 行的数据",
                    DUMP_ROW_LIMIT, DUMP_ROW_LIMIT
                )?;
                stats.truncated_tables.push(name.clone());
            }
            // SELECT 用 namespace（要从正确的库读），INSERT 用 script_ns（写哪由导入方决定）。
            let mut prefix = driver.dump_insert_prefix(
                script_ns,
                name,
                if options.complete_inserts {
                    Some(&column_names)
                } else {
                    None
                },
            );
            let mut suffix = driver.dump_insert_suffix().to_string();
            if options.ignore_duplicates {
                match driver.name() {
                    "mysql" => {
                        prefix = prefix.replacen("INSERT INTO", "INSERT IGNORE INTO", 1);
                    }
                    "sqlite" => {
                        prefix = prefix.replacen("INSERT INTO", "INSERT OR IGNORE INTO", 1);
                    }
                    _ => {}
                }
                if driver.name() == "postgres" {
                    // 后缀形如 `;`，把冲突处理插在分号之前。
                    suffix = format!(" ON CONFLICT DO NOTHING{suffix}");
                }
            }

            if options.extended_inserts {
                for chunk in result.rows.chunks(options.rows_per_insert.max(1)) {
                    out.write_all(prefix.as_bytes())?;
                    out.write_all(b" ")?;
                    out.write_all(
                        chunk
                            .iter()
                            .map(|row| value_tuple(driver, row))
                            .collect::<Vec<_>>()
                            .join(", ")
                            .as_bytes(),
                    )?;
                    out.write_all(suffix.as_bytes())?;
                    out.write_all(b"\n")?;
                    progress.rows_done += chunk.len();
                }
            } else {
                for row in &result.rows {
                    out.write_all(prefix.as_bytes())?;
                    out.write_all(b" ")?;
                    out.write_all(value_tuple(driver, row).as_bytes())?;
                    out.write_all(suffix.as_bytes())?;
                    out.write_all(b"\n")?;
                    progress.rows_done += 1;
                }
            }
            stats.rows += result.rows.len();
        }

        stats.tables += 1;
        progress.tables_done += 1;
        on_progress(&progress);
    }

    progress.phase = DumpPhase::Finishing;
    progress.current.clear();
    on_progress(&progress);

    out.write_all(b"\n")?;
    out.write_all(driver.dump_epilogue().as_bytes())?;
    Ok(stats)
}

/// 一行数据 → `(v1, v2, ...)`。
fn value_tuple(driver: &dyn Driver, row: &[Value]) -> String {
    let cells: Vec<String> = row.iter().map(|value| driver.literal(value)).collect();
    format!("({})", cells.join(", "))
}

fn ensure_terminated(statement: &str) -> String {
    let trimmed = statement.trim();
    if trimmed.ends_with(';') {
        trimmed.to_string()
    } else {
        format!("{trimmed};")
    }
}

/// 拿不到服务端 DDL 时，按列信息拼一份最简 CREATE TABLE。
///
/// PostgreSQL 没有 `SHOW CREATE TABLE`，这里保证结构导出不会整表缺失；
/// 索引与外键不在这份兜底里（`table_ddl` 能拿到时优先用服务端版本）。
fn synthesize_create(
    driver: &dyn Driver,
    namespace: Option<&str>,
    table: &str,
    columns: &[crate::driver::ColumnInfo],
) -> String {
    let mut lines: Vec<String> = Vec::new();
    for column in columns {
        let mut line = format!("  {}", driver.quote_ident(&column.name));
        if let Some(type_name) = &column.type_name {
            line.push(' ');
            line.push_str(type_name);
        }
        if column.not_null {
            line.push_str(" NOT NULL");
        }
        if let Some(default) = &column.default_value {
            if !default.trim().is_empty() {
                line.push_str(" DEFAULT ");
                line.push_str(default.trim());
            }
        }
        lines.push(line);
    }
    let keys: Vec<String> = columns
        .iter()
        .filter(|column| column.primary_key)
        .map(|column| driver.quote_ident(&column.name))
        .collect();
    if !keys.is_empty() {
        lines.push(format!("  PRIMARY KEY ({})", keys.join(", ")));
    }
    format!(
        "CREATE TABLE {} (\n{}\n)",
        driver.qualified(namespace, table),
        lines.join(",\n")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::{
        Column, ColumnInfo, DriverRegistry, QueryResult, TableInfo, TableKind,
    };
    use crate::error::TesseraError;
    use crate::profile::ConnectionProfile;

    struct Stub;

    impl Driver for Stub {
        fn name(&self) -> &'static str {
            "stub"
        }
        fn display_name(&self) -> &'static str {
            "Stub"
        }
        fn connect(&self, _profile: &ConnectionProfile) -> Result<Box<dyn Connection>> {
            Err(TesseraError::Unsupported(String::from("stub")))
        }
    }

    fn columns() -> Vec<ColumnInfo> {
        vec![
            ColumnInfo {
                name: String::from("id"),
                type_name: Some(String::from("integer")),
                not_null: true,
                primary_key: true,
                comment: None,
                default_value: None,
                auto_increment: false,
                unsigned: false,
                zerofill: false,
                generated: None,
            },
            ColumnInfo {
                name: String::from("name"),
                type_name: Some(String::from("text")),
                not_null: false,
                primary_key: false,
                comment: None,
                default_value: None,
                auto_increment: false,
                unsigned: false,
                zerofill: false,
                generated: None,
            },
        ]
    }

    #[test]
    fn synthesize_create_includes_primary_key() {
        let sql = synthesize_create(&Stub, Some("public"), "users", &columns());
        assert!(sql.contains("\"id\" integer NOT NULL"));
        assert!(sql.contains("PRIMARY KEY (\"id\")"));
    }

    #[test]
    fn value_tuple_uses_driver_literals() {
        let row = vec![Value::Integer(1), Value::Text(String::from("a'b"))];
        assert_eq!(value_tuple(&Stub, &row), "(1, 'a''b')");
    }

    #[test]
    fn ensure_terminated_adds_missing_semicolon() {
        assert_eq!(ensure_terminated("CREATE TABLE t (a int)"), "CREATE TABLE t (a int);");
        assert_eq!(ensure_terminated("SELECT 1;"), "SELECT 1;");
    }

    /// 转储编排的最小闭环：两张表、结构 + 数据、扩展插入。
    struct FakeConnection {
        catalog: Vec<TableCatalog>,
    }

    impl Connection for FakeConnection {
        fn query_with(&mut self, sql: &str, _options: QueryOptions) -> Result<QueryResult> {
            assert!(sql.starts_with("SELECT * FROM"), "unexpected query: {sql}");
            Ok(QueryResult {
                columns: vec![
                    Column {
                        name: String::from("id"),
                        type_name: None,
                    },
                    Column {
                        name: String::from("name"),
                        type_name: None,
                    },
                ],
                rows: vec![
                    vec![Value::Integer(1), Value::Text(String::from("a"))],
                    vec![Value::Integer(2), Value::Null],
                ],
                affected_rows: None,
                truncated: false,
                elapsed_ms: 0,
            })
        }

        fn schema_in(&mut self, _namespace: Option<&str>) -> Result<Vec<TableInfo>> {
            Ok(self
                .catalog
                .iter()
                .map(|table| table.table.clone())
                .collect())
        }

        fn columns_in(
            &mut self,
            _namespace: Option<&str>,
            table: &str,
        ) -> Result<Vec<ColumnInfo>> {
            Ok(self
                .catalog
                .iter()
                .find(|item| item.table.name == table)
                .map(|item| item.columns.clone())
                .unwrap_or_default())
        }

        fn table_ddl(&mut self, _namespace: Option<&str>, table: &str) -> Result<String> {
            Ok(format!("CREATE TABLE \"{table}\" (id integer)"))
        }

        fn begin(&mut self) -> Result<()> {
            Ok(())
        }
        fn commit(&mut self) -> Result<()> {
            Ok(())
        }
        fn rollback(&mut self) -> Result<()> {
            Ok(())
        }
        fn ping(&mut self) -> Result<()> {
            Ok(())
        }
        fn close(&mut self) {}
    }

    #[test]
    fn dump_includes_structure_and_extended_inserts() {
        let mut connection = FakeConnection {
            catalog: vec![TableCatalog {
                table: TableInfo::new("users", TableKind::Table),
                columns: columns(),
            }],
        };
        let options = DumpOptions::default();
        let (sql, stats) = dump_sql(&mut connection, &Stub, &options, |_| {}).unwrap();
        assert_eq!(stats.tables, 1);
        assert_eq!(stats.rows, 2);
        assert!(sql.contains("DROP TABLE IF EXISTS \"users\""));
        assert!(sql.contains("CREATE TABLE \"users\" (id integer);"));
        assert!(sql.contains("INSERT INTO \"users\" (\"id\", \"name\") VALUES (1, 'a'), (2, NULL);"));
    }

    #[test]
    fn dump_to_writer_matches_in_memory_script() {
        // 文件导出走流式写入：内容必须和整份生成完全一致。
        let mut connection = FakeConnection {
            catalog: vec![TableCatalog {
                table: TableInfo::new("users", TableKind::Table),
                columns: columns(),
            }],
        };
        let options = DumpOptions::default();
        let (sql, stats) = dump_sql(&mut connection, &Stub, &options, |_| {}).unwrap();
        let mut buf = Vec::new();
        let streamed = dump_sql_to(&mut connection, &Stub, &options, &mut buf, |_| {}).unwrap();
        assert_eq!(String::from_utf8(buf).unwrap(), sql);
        assert_eq!(streamed.tables, stats.tables);
        assert_eq!(streamed.rows, stats.rows);
    }

    struct NamedDriver(&'static str);
    impl Driver for NamedDriver {
        fn name(&self) -> &'static str {
            self.0
        }
        fn display_name(&self) -> &'static str {
            self.0
        }
        fn connect(&self, _profile: &ConnectionProfile) -> Result<Box<dyn Connection>> {
            Err(TesseraError::Unsupported(String::from("stub")))
        }
    }

    #[test]
    fn dump_ignore_duplicates_is_applied_while_generating_sql() {
        let mut connection = FakeConnection {
            catalog: vec![TableCatalog {
                table: TableInfo::new("users", TableKind::Table),
                columns: columns(),
            }],
        };
        let options = DumpOptions {
            ignore_duplicates: true,
            ..DumpOptions::default()
        };
        let (mysql, _) = dump_sql(&mut connection, &NamedDriver("mysql"), &options, |_| {}).unwrap();
        assert!(
            mysql.contains("INSERT IGNORE INTO \"users\""),
            "MySQL 前缀要改在生成处: {mysql}"
        );
        let (sqlite, _) = dump_sql(&mut connection, &NamedDriver("sqlite"), &options, |_| {}).unwrap();
        assert!(sqlite.contains("INSERT OR IGNORE INTO \"users\""), "{sqlite}");
        let (postgres, _) = dump_sql(&mut connection, &NamedDriver("postgres"), &options, |_| {}).unwrap();
        assert!(
            postgres.contains("VALUES (1, 'a'), (2, NULL) ON CONFLICT DO NOTHING;"),
            "PostgreSQL 冲突子句要插在分号前: {postgres}"
        );
    }

    /// 默认导出的脚本**不能带库名**，否则导不进改了名的库。
    #[test]
    fn dump_omits_namespace_prefix_by_default() {
        let mut connection = FakeConnection {
            catalog: vec![TableCatalog {
                table: TableInfo::new("users", TableKind::Table),
                columns: columns(),
            }],
        };
        let options = DumpOptions {
            namespace: Some(String::from("shop")),
            ..DumpOptions::default()
        };
        let (sql, _) = dump_sql(&mut connection, &Stub, &options, |_| {}).unwrap();

        assert!(
            !sql.contains("\"shop\""),
            "脚本不应出现库名：\n{sql}"
        );
        assert!(sql.contains("DROP TABLE IF EXISTS \"users\";"));
        assert!(sql.contains("CREATE TABLE \"users\" (id integer);"));
        assert!(sql.contains("INSERT INTO \"users\""));
    }

    /// 显式要求时仍可带上库前缀（同连接跨库写入的场景）。
    #[test]
    fn dump_can_qualify_tables_on_request() {
        let mut connection = FakeConnection {
            catalog: vec![TableCatalog {
                table: TableInfo::new("users", TableKind::Table),
                columns: columns(),
            }],
        };
        let options = DumpOptions {
            namespace: Some(String::from("shop")),
            qualify_tables: true,
            ..DumpOptions::default()
        };
        let (sql, _) = dump_sql(&mut connection, &Stub, &options, |_| {}).unwrap();

        assert!(sql.contains("DROP TABLE IF EXISTS \"shop\".\"users\";"));
        assert!(sql.contains("INSERT INTO \"shop\".\"users\""));
    }

    /// 进度必须单调不减、最后到 100%，否则进度条会倒退。
    #[test]
    fn dump_progress_is_monotonic_and_completes() {
        let mut connection = FakeConnection {
            catalog: vec![
                TableCatalog {
                    table: TableInfo::new("users", TableKind::Table),
                    columns: columns(),
                },
                TableCatalog {
                    table: TableInfo::new("orders", TableKind::Table),
                    columns: columns(),
                },
            ],
        };
        let options = DumpOptions::default();
        let mut seen: Vec<DumpProgress> = Vec::new();
        dump_sql(&mut connection, &Stub, &options, |p| seen.push(p.clone())).unwrap();

        assert!(!seen.is_empty(), "应当至少回调一次进度");
        assert_eq!(seen.first().unwrap().phase, DumpPhase::ReadingCatalog);
        assert_eq!(seen.last().unwrap().phase, DumpPhase::Finishing);

        // 阶段切换后总数才知道，最终必须等于对象数。
        let last = seen.last().unwrap();
        assert_eq!(last.tables_total, 2);
        assert_eq!(last.tables_done, 2);
        assert_eq!(last.fraction(), 1.0, "结束时应当是 100%");
        assert_eq!(last.rows_done, 4, "两张表各 2 行");

        // 同一个阶段内，完成比例不能倒退。
        let mut previous = 0.0f32;
        for item in seen.iter().filter(|p| p.phase == DumpPhase::WritingTables) {
            assert!(
                item.fraction() >= previous,
                "进度倒退了：{} -> {}",
                previous,
                item.fraction()
            );
            previous = item.fraction();
        }
        assert_eq!(previous, 1.0);
    }

    /// 空库也要给出明确的 0 → 1 收尾，不能让进度条永远停在 0。
    #[test]
    fn dump_progress_on_empty_database_finishes() {
        let mut connection = FakeConnection { catalog: vec![] };
        let options = DumpOptions::default();
        let mut seen: Vec<DumpProgress> = Vec::new();
        dump_sql(&mut connection, &Stub, &options, |p| seen.push(p.clone())).unwrap();
        let last = seen.last().unwrap();
        assert_eq!(last.phase, DumpPhase::Finishing);
        assert_eq!(last.fraction(), 1.0);
    }

    #[test]
    fn dump_without_structure_only_emits_inserts() {
        let mut connection = FakeConnection {
            catalog: vec![TableCatalog {
                table: TableInfo::new("users", TableKind::Table),
                columns: columns(),
            }],
        };
        let options = DumpOptions {
            include_structure: false,
            ..DumpOptions::default()
        };
        let (sql, _) = dump_sql(&mut connection, &Stub, &options, |_| {}).unwrap();
        assert!(!sql.contains("CREATE TABLE"));
        assert!(!sql.contains("DROP TABLE"));
        assert!(sql.contains("INSERT INTO"));
    }

    #[test]
    fn dump_can_limit_to_selected_tables() {
        let mut connection = FakeConnection {
            catalog: vec![
                TableCatalog {
                    table: TableInfo::new("users", TableKind::Table),
                    columns: columns(),
                },
                TableCatalog {
                    table: TableInfo::new("orders", TableKind::Table),
                    columns: columns(),
                },
            ],
        };
        let options = DumpOptions {
            tables: vec![String::from("orders")],
            ..DumpOptions::default()
        };
        let (sql, stats) = dump_sql(&mut connection, &Stub, &options, |_| {}).unwrap();
        assert_eq!(stats.tables, 1);
        assert!(sql.contains("orders"));
        assert!(!sql.contains("\"users\""));
    }

    #[test]
    fn registry_stub_is_reachable() {
        let mut registry = DriverRegistry::new();
        registry.register(Box::new(Stub));
        assert!(registry.find("stub").is_some());
    }
}
