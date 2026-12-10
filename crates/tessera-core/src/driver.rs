use crate::error::{TesseraError, Result};
use crate::form::ConnectionForm;
use crate::profile::ConnectionProfile;
use crate::value::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    pub type_name: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TableKind {
    Table,
    View,
    /// PostgreSQL 物化视图（`pg_class.relkind = 'm'`）。
    MaterializedView,
    /// PostgreSQL 序列（`pg_class.relkind = 'S'`）。
    Sequence,
}

/// 一个待删除的对象。
///
/// 带上 `kind` 是因为「表」和「视图」的删除语句不同：MySQL 的
/// `DROP TABLE` 对视图无效（`IF EXISTS` 下静默跳过，视图照样留着），
/// 必须发 `DROP VIEW`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DropTarget {
    pub name: String,
    pub kind: TableKind,
}

impl DropTarget {
    pub fn table(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            kind: TableKind::Table,
        }
    }

    pub fn view(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            kind: TableKind::View,
        }
    }
}

/// 批量删除的结果。
///
/// 删除是「尽量删」：能删的都删掉，删不掉的逐条带回原因，
/// 不能让一个失败挡住其余对象。
#[derive(Debug, Default, Clone)]
pub struct DropOutcome {
    pub dropped: Vec<String>,
    pub failed: Vec<DropFailure>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DropFailure {
    pub name: String,
    pub message: String,
}

impl DropOutcome {
    pub fn is_empty(&self) -> bool {
        self.dropped.is_empty() && self.failed.is_empty()
    }
}

#[derive(Debug, Clone)]
pub struct TableInfo {
    pub name: String,
    pub kind: TableKind,
    /// 表/视图注释；驱动读不到时为空。
    pub comment: Option<String>,
}

/// 无模式集合（MongoDB）的概要信息。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CollectionInfo {
    /// 文档数；命令失败时为 None。
    pub count: Option<u64>,
    /// 逻辑数据大小。
    pub size_bytes: Option<u64>,
    /// 物理存储大小。
    pub storage_bytes: Option<u64>,
    pub indexes: Vec<crate::schema::Index>,
}

impl TableInfo {
    pub fn new(name: impl Into<String>, kind: TableKind) -> Self {
        Self {
            name: name.into(),
            kind,
            comment: None,
        }
    }
}

/// 一张表/视图的存储统计（对应 DBeaver 导航器右侧的大小/行数）。
///
/// 各驱动来源不同：MySQL `information_schema.TABLES`、PostgreSQL
/// `pg_total_relation_size`、ClickHouse `system.parts`、SQLite `dbstat`。
/// 读不到的字段为 `None`，界面只显示有值的部分。
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TableStat {
    pub name: String,
    /// 估算行数（MySQL/PG 为估计值，ClickHouse 为精确值）。
    pub rows: Option<u64>,
    /// 总占用字节（含索引）。
    pub size_bytes: Option<u64>,
    /// 索引占用字节；驱动不区分时为 None。
    pub index_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ColumnInfo {
    pub name: String,
    pub type_name: Option<String>,
    pub not_null: bool,
    pub primary_key: bool,
    /// 列注释；驱动读不到时为空。
    pub comment: Option<String>,
    /// 列默认值，补全项的 `SubInfo` 会一并展示。
    pub default_value: Option<String>,
    /// 自增（MySQL 的 `AUTO_INCREMENT`）。其他驱动读不到时为 false。
    pub auto_increment: bool,
    /// 无符号（MySQL 的 `UNSIGNED`）。
    pub unsigned: bool,
    /// 填充零（MySQL 的 `ZEROFILL`）。
    pub zerofill: bool,
    /// 生成列表达式（MySQL 的 `GENERATED ALWAYS AS (...)`）；普通列为空。
    pub generated: Option<String>,
}

impl ColumnInfo {
    /// 只有名称与类型的列，注释和默认值留空。
    pub fn new(name: impl Into<String>, type_name: Option<String>) -> Self {
        Self {
            name: name.into(),
            type_name,
            not_null: false,
            primary_key: false,
            comment: None,
            default_value: None,
            auto_increment: false,
            unsigned: false,
            zerofill: false,
            generated: None,
        }
    }
}

/// 一条外键关系。
///
/// 用于「双击单元格跳到被引用的行」：知道本表的哪些列指向哪张表的哪些列，
/// 就能生成一条按主键定位的查询。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForeignKeyInfo {
    /// 约束名；驱动读不到时为空。
    pub name: Option<String>,
    /// 本表的列，按顺序对应 `ref_columns`。
    pub columns: Vec<String>,
    /// 被引用的表（不含 schema）。
    pub ref_table: String,
    /// 被引用表所在的 schema / 库。
    pub ref_namespace: Option<String>,
    /// 被引用的列。
    pub ref_columns: Vec<String>,
}

/// 一个表的完整结构（表信息 + 列）。用于 SQL 编辑器的结构补全。
#[derive(Debug, Clone)]
pub struct TableCatalog {
    pub table: TableInfo,
    pub columns: Vec<ColumnInfo>,
}

/// 单次结构目录最多加载的表数量，避免大库阻塞会话线程。
pub const CATALOG_TABLE_LIMIT: usize = 400;

/// 表设计器能改什么。
///
/// 各数据库的 ALTER TABLE 能力差别很大：SQLite 不能改列类型/主键，
/// ClickHouse 不能改主键，PostgreSQL 改类型要带 USING。
/// 设计器按这份声明裁剪可编辑项，而不是让用户改完才在保存时报错。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AlterCapabilities {
    /// 是否支持表设计器（不支持时右键菜单不出现「编辑表结构」）。
    pub supported: bool,
    /// 新增列。
    pub add_column: bool,
    /// 修改列（类型 / 非空 / 默认值 / 注释）。
    pub modify_column: bool,
    /// 删除列。
    pub drop_column: bool,
    /// 修改主键。
    pub modify_primary_key: bool,
    /// 改列名（目前设计器不改名，为后续预留）。
    pub rename_column: bool,
    /// 支持列注释。
    pub column_comment: bool,
    /// 支持自增（MySQL AUTO_INCREMENT）。
    pub auto_increment: bool,
    /// 支持无符号（MySQL UNSIGNED）。
    pub unsigned: bool,
    /// 支持填充零（MySQL ZEROFILL）。
    pub zerofill: bool,
    /// 类型提示：给设计器的类型输入框做候选提示。
    pub type_hints: &'static [&'static str],
}

impl AlterCapabilities {
    /// 完全不支持。
    pub const NONE: Self = Self {
        supported: false,
        add_column: false,
        modify_column: false,
        drop_column: false,
        modify_primary_key: false,
        rename_column: false,
        column_comment: false,
        auto_increment: false,
        unsigned: false,
        zerofill: false,
        type_hints: &[],
    };

    /// MySQL：全套支持。
    pub const MYSQL: Self = Self {
        supported: true,
        add_column: true,
        modify_column: true,
        drop_column: true,
        modify_primary_key: true,
        rename_column: true,
        column_comment: true,
        auto_increment: true,
        unsigned: true,
        zerofill: true,
        type_hints: &[
            "int", "bigint", "smallint", "tinyint", "decimal(10,2)", "float", "double",
            "varchar(255)", "char(36)", "text", "longtext", "json", "date", "datetime",
            "timestamp", "time", "year", "blob", "binary(16)", "enum('a','b')",
        ],
    };

    /// PostgreSQL：能改列与主键，类型候选用 PG 的叫法。
    pub const POSTGRES: Self = Self {
        supported: true,
        add_column: true,
        modify_column: true,
        drop_column: true,
        modify_primary_key: true,
        rename_column: true,
        column_comment: true,
        // PostgreSQL 的自增是 serial / identity 类型，不是列级开关。
        auto_increment: false,
        unsigned: false,
        zerofill: false,
        type_hints: &[
            "integer", "bigint", "smallint", "numeric(10,2)", "real", "double precision",
            "varchar(255)", "char(36)", "text", "jsonb", "json", "uuid", "date",
            "timestamp", "timestamptz", "time", "boolean", "bytea", "serial", "bigserial",
        ],
    };

    /// ClickHouse：能加/改/删列，但不能改主键（主键是排序键的一部分）。
    pub const CLICKHOUSE: Self = Self {
        supported: true,
        add_column: true,
        modify_column: true,
        drop_column: true,
        modify_primary_key: false,
        rename_column: true,
        column_comment: true,
        auto_increment: false,
        unsigned: false,
        zerofill: false,
        type_hints: &[
            "UInt8", "UInt16", "UInt32", "UInt64", "Int32", "Int64", "Float32", "Float64",
            "String", "FixedString(16)", "Date", "DateTime", "DateTime64(3)", "UUID",
            "Decimal(18,4)", "Nullable(String)", "LowCardinality(String)",
        ],
    };

    /// SQLite：只能加列和删列；改列定义与主键都要重建表。
    pub const SQLITE: Self = Self {
        supported: true,
        add_column: true,
        // 改列 / 改主键通过「重建表」完成（见 `alter::sqlite_rebuild`）。
        modify_column: true,
        drop_column: true,
        modify_primary_key: true,
        rename_column: true,
        column_comment: false,
        auto_increment: false,
        unsigned: false,
        zerofill: false,
        type_hints: &[
            "INTEGER", "REAL", "TEXT", "BLOB", "NUMERIC", "BOOLEAN", "DATETIME",
        ],
    };
}
///
/// 各数据库的可选参数差别很大（MySQL 的字符集 + 排序规则、PostgreSQL 的
/// 模板库、ClickHouse 的引擎），这里只保留跨库通用的两项，其余留空走服务端默认。
#[derive(Debug, Clone, Default)]
pub struct NamespaceOptions {
    /// 字符集，例如 `utf8mb4`；空表示服务端默认。
    pub charset: String,
    /// 排序规则，例如 `utf8mb4_general_ci`；空表示服务端默认。
    pub collation: String,
}

impl NamespaceOptions {
    pub fn is_empty(&self) -> bool {
        self.charset.trim().is_empty() && self.collation.trim().is_empty()
    }
}

/// 一个驱动支持哪些对象树操作。
///
/// 不同数据库能做的事差别很大（Redis 没有表，MongoDB 没有 DDL，SQLite 没有
/// 「新建数据库」），所以**由驱动声明**，前端只按声明渲染右键菜单——
/// 而不是在前端写 `if (driver === "redis")` 这类判断。
///
/// 各动作在不同连接类型上的可用性。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SchemaCapabilities {
    /// 新建数据库 / 模式（`acNewDatabase`）。
    pub create_namespace: bool,
    /// 删除数据库 / 模式（`acDropDatabase`）。
    pub drop_namespace: bool,
    /// 重命名数据库 / 模式。
    pub rename_namespace: bool,
    /// 删除表 / 视图。
    pub drop_table: bool,
    /// 重命名表 / 视图（`acRenameTableChild`）。
    pub rename_table: bool,
    /// 复制表 / 视图（`acDuplicateTableStructure` / `...StructureData`）。
    pub duplicate_table: bool,
    /// 导出整个库为 SQL（`TDumpSQLForm`）。
    pub dump_sql: bool,
    /// 把 SQL 文件跑进这个库（`NICON_EXECUTESQLFILE`）。
    pub run_sql_file: bool,
    /// 对象树的「表」节点（Redis 是键，MongoDB 是集合）。
    pub has_tables: bool,
    /// 库列表本身是否可枚举（Redis 的 DB 是固定编号）。
    pub lists_namespaces: bool,
    /// 对象树的「函数」节点：能列出函数 / 存储过程并查看源码。
    pub has_routines: bool,
    /// 能逐行调试函数 / 存储过程（PostgreSQL 装了 `pldbgapi` 扩展）。
    pub debug_routines: bool,
    /// 对象树的「表」节点实际是键（Redis）：界面按「键」而不是「表」展示。
    pub browse_keys: bool,
    /// 对象树的「表」节点实际是集合（MongoDB）：可以列出集合名和概要信息。
    pub browse_collections: bool,
    /// 右键「清空表」：`DELETE FROM` 全表但**不重置自增**（Navicat 的清空表）。
    /// 与 TRUNCATE 的区别在自增与触发器语义；ClickHouse 的 DELETE 是异步
    /// mutation，语义不符，故关闭。
    pub clear_table: bool,
    /// 库级维护入口（整库 ANALYZE / VACUUM / REINDEX）。
    /// Navicat 在 PostgreSQL / SQLite 的数据库右键提供，MySQL 没有。
    pub maintenance_database: bool,
    /// 对象树有「事件」分类（MySQL / MariaDB 的计划事件）。
    pub has_events: bool,
    /// 对象树有「表空间」分类（MySQL InnoDB 表空间）。
    pub has_tablespaces: bool,
    /// 对象树有「扩展」分类 + 管理扩展对话框（PostgreSQL）。
    pub has_extensions: bool,
    /// 对象树有「类型」分类（PostgreSQL 的 enum / domain / composite / range）。
    pub has_types: bool,
    /// 对象信息窗格能查看「使用 / 被使用」依赖（PostgreSQL 的 pg_depend）。
    pub has_dependencies: bool,
    /// 库右键「查看主表」（SQLite 的 sqlite_master）。
    pub has_master_table: bool,
}

impl SchemaCapabilities {
    /// 一个操作都不支持（只读型驱动）。
    pub const NONE: Self = Self {
        create_namespace: false,
        drop_namespace: false,
        rename_namespace: false,
        drop_table: false,
        rename_table: false,
        duplicate_table: false,
        dump_sql: false,
        run_sql_file: false,
        has_tables: false,
        lists_namespaces: false,
        has_routines: false,
        debug_routines: false,
        browse_keys: false,
        browse_collections: false,
        clear_table: false,
        maintenance_database: false,
        has_events: false,
        has_tablespaces: false,
        has_extensions: false,
        has_types: false,
        has_dependencies: false,
        has_master_table: false,
    };

    /// 标准 SQL 驱动的默认能力：库和表都能管，能导出/导入 SQL。
    pub const SQL: Self = Self {
        create_namespace: true,
        drop_namespace: true,
        rename_namespace: true,
        drop_table: true,
        rename_table: true,
        duplicate_table: true,
        dump_sql: true,
        run_sql_file: true,
        has_tables: true,
        lists_namespaces: true,
        has_routines: false,
        debug_routines: false,
        browse_keys: false,
        browse_collections: false,
        clear_table: true,
        maintenance_database: false,
        has_events: false,
        has_tablespaces: false,
        has_extensions: false,
        has_types: false,
        has_dependencies: false,
        has_master_table: false,
    };

    /// 命令式驱动（Redis / MongoDB）：没有 DDL，也不能导出成 SQL。
    pub const COMMAND: Self = Self {
        create_namespace: false,
        drop_namespace: false,
        rename_namespace: false,
        drop_table: false,
        rename_table: false,
        duplicate_table: false,
        dump_sql: false,
        run_sql_file: false,
        has_tables: false,
        lists_namespaces: true,
        has_routines: false,
        debug_routines: false,
        browse_keys: false,
        browse_collections: false,
        clear_table: false,
        maintenance_database: false,
        has_events: false,
        has_tablespaces: false,
        has_extensions: false,
        has_types: false,
        has_dependencies: false,
        has_master_table: false,
    };
}

#[derive(Debug, Clone, Copy)]
pub struct QueryOptions {
    pub max_rows: usize,
}

impl Default for QueryOptions {
    fn default() -> Self {
        Self { max_rows: 5000 }
    }
}

/// 执行计划的选项。
///
/// 只有 PostgreSQL 用得上这些开关；默认值与 DBeaver 的
/// `PostgreExplainPlanConfigurator` 一致：`costs` / `timing` 默认开，
/// 其余关闭。`ANALYZE` 会**实际执行**语句（可能是 INSERT/UPDATE），
/// 因此 `EXPLAIN ANALYZE` 必须在事务里跑完再回滚——这件事由
/// [`Driver::explain_statements`] 包装，而不是让用户自己拼。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ExplainOptions {
    pub analyze: bool,
    pub verbose: bool,
    pub costs: bool,
    pub settings: bool,
    pub buffers: bool,
    pub wal: bool,
    pub timing: bool,
    pub summary: bool,
}

impl Default for ExplainOptions {
    fn default() -> Self {
        Self {
            analyze: false,
            verbose: false,
            costs: true,
            settings: false,
            buffers: false,
            wal: false,
            timing: true,
            summary: false,
        }
    }
}

/// 表数据页的查询条件：筛选 + 排序 + 分页。
///
/// 条件直接下推到 SQL，而不是在前端内存里过滤，这样大表也能用。
#[derive(Debug, Clone, Default)]
pub struct TableQuery {
    pub namespace: Option<String>,
    pub table: String,
    pub limit: usize,
    pub offset: usize,
    /// 用户输入的 WHERE 片段（不含 `WHERE` 关键字）。空表示不过滤。
    pub filter: String,
    /// 排序键，按顺序拼进 ORDER BY。
    pub order: Vec<SortKey>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SortKey {
    pub column: String,
    pub descending: bool,
}

impl TableQuery {
    pub fn new(namespace: Option<String>, table: String, limit: usize, offset: usize) -> Self {
        Self {
            namespace,
            table,
            limit,
            offset,
            filter: String::new(),
            order: Vec::new(),
        }
    }

    pub fn has_filter(&self) -> bool {
        !self.filter.trim().is_empty()
    }
}

/// 一个服务端会话（连接），用于会话管理面板。
#[derive(Debug, Clone)]
pub struct ServerSession {
    /// 会话 id（MySQL 的 `Id`、PostgreSQL 的 `pid`）。
    pub id: String,
    pub user: String,
    pub host: String,
    pub database: String,
    pub command: String,
    /// 已运行秒数。
    pub seconds: i64,
    pub state: String,
    pub query: String,
    /// 是否为当前 Tessera 自己的会话。
    pub is_current: bool,
}

/// 一条锁等待关系（谁在等谁）。
///
/// 一行对应一个「被阻塞 → 阻塞者」对：一个会话被多个会话挡住时会出现多行。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerLock {
    pub blocked_pid: String,
    pub blocked_user: String,
    pub blocking_pid: String,
    pub blocking_user: String,
    /// 被阻塞的 SQL。
    pub blocked_statement: String,
    /// 阻塞者的 SQL。
    pub blocking_statement: String,
    /// 已经等待的秒数。
    pub wait_seconds: i64,
}

/// 一个数据库用户。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DbUser {
    /// 用户名（MySQL 的 `User`、PostgreSQL 的 `rolname`）。
    pub name: String,
    /// 主机（MySQL 的 `Host`；其他驱动留空）。
    pub host: String,
    /// 是否是超级用户 / 有全部权限。
    pub superuser: bool,
    /// 是否可登录。
    pub can_login: bool,
    /// 账户是否被锁定或密码过期。
    pub locked: bool,
}

/// 一条授权记录。
///
/// 粒度按「对象 + 权限」：`db1.users` 上的 `SELECT` 是一条。
/// 不同数据库的权限名差异很大，这里保留原文。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grant {
    /// 被授权的用户。
    pub grantee: String,
    /// 对象（`db.table` / `schema.table` / `*.*`）。
    pub object: String,
    /// 权限名，例如 `SELECT` / `INSERT` / `ALL PRIVILEGES`。
    pub privilege: String,
    /// 是否可转授（`WITH GRANT OPTION`）。
    pub grantable: bool,
}

/// 表设计器提交的一列定义。
#[derive(Debug, Clone)]
pub struct ColumnDef {
    pub name: String,
    /// 完整类型文本，例如 `varchar(255)`、`int`。
    ///
    /// 长度与小数位在 `ColumnDef` 里单独拆开（`length` / `scale`），
    /// 由驱动决定拼回类型文本还是作为独立子句。
    pub type_name: String,
    pub not_null: bool,
    pub primary_key: bool,
    /// 默认值表达式；`None` 表示不写 DEFAULT。
    pub default_value: Option<String>,
    pub comment: Option<String>,
    /// 自增（MySQL `AUTO_INCREMENT`）。
    pub auto_increment: bool,
    /// 无符号（MySQL `UNSIGNED`）。
    pub unsigned: bool,
    /// 填充零（MySQL `ZEROFILL`）。
    pub zerofill: bool,
}

/// 表设计器要执行的结构变更。
#[derive(Debug, Clone, Default)]
pub struct TableAlter {
    /// 新增列。
    pub add: Vec<ColumnDef>,
    /// 修改已有列（按 `name` 定位）。
    pub modify: Vec<ColumnDef>,
    /// 删除列（列名）。
    pub drop: Vec<String>,
    /// 原主键列（用于判断主键是否变化）。
    pub old_primary_key: Vec<String>,
    /// 新主键列。
    pub new_primary_key: Vec<String>,
}

impl TableAlter {
    /// 转成新的 `TableDiff` 模型。
    ///
    /// 两条路径（旧的 `TableAlter` 与新的 `TableDiff`）最终都要生成 SQL，
    /// 转换放在这里，让调用方只需要走一条路。
    pub fn to_diff(&self) -> crate::schema::TableDiff {
        use crate::schema::{
            Change, Column, ColumnChanges, ColumnModification, ColumnsDiff, DefaultValue,
            KeyConstraint, TableDiff,
        };

        let to_column = |def: &ColumnDef| Column {
            name: def.name.clone(),
            type_name: def.type_name.clone(),
            not_null: def.not_null,
            default: def
                .default_value
                .as_ref()
                .map(|text| DefaultValue::Expression(text.clone())),
            comment: def.comment.clone(),
            auto_increment: def.auto_increment,
            unsigned: def.unsigned,
            zerofill: def.zerofill,
            generated: None,
            collation: None,
        };

        let mut columns = ColumnsDiff {
            added: self.add.iter().map(to_column).collect(),
            removed: self.drop.clone(),
            modified: Vec::new(),
        };
        for def in &self.modify {
            let target = to_column(def);
            // 修改记录「改了哪些字段」：旧模型给的是完整新列，
            // 所以这里把每个字段都标成变更。
            columns.modified.push(ColumnModification {
                name: def.name.clone(),
                changes: ColumnChanges {
                    type_name: Some(target.type_name.clone()),
                    not_null: Some(target.not_null),
                    default: target.default.clone().map(Change::Added),
                    comment: target.comment.clone().map(Change::Added),
                    auto_increment: Some(target.auto_increment),
                    collation: None,
                },
            });
        }

        let primary_key = if self.old_primary_key == self.new_primary_key {
            None
        } else if self.new_primary_key.is_empty() {
            Some(Change::Removed(KeyConstraint {
                name: None,
                columns: self.old_primary_key.clone(),
            }))
        } else if self.old_primary_key.is_empty() {
            Some(Change::Added(KeyConstraint {
                name: None,
                columns: self.new_primary_key.clone(),
            }))
        } else {
            Some(Change::Changed {
                from: KeyConstraint {
                    name: None,
                    columns: self.old_primary_key.clone(),
                },
                to: KeyConstraint {
                    name: None,
                    columns: self.new_primary_key.clone(),
                },
            })
        };

        TableDiff {
            columns,
            primary_key,
            ..TableDiff::default()
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct QueryResult {
    pub columns: Vec<Column>,
    pub rows: Vec<Vec<Value>>,
    /// 非查询语句（INSERT/UPDATE/…）影响的行数。
    pub affected_rows: Option<u64>,
    /// 因为行数上限被截断时为 true。
    pub truncated: bool,
    pub elapsed_ms: u128,
}

impl QueryResult {
    pub fn is_result_set(&self) -> bool {
        !self.columns.is_empty()
    }
}

/// 流式结果游标：一批一批地取行，避免把整个结果集读进内存。
///
/// 生命周期绑在连接上（`&mut self` 借用），因为底层的 HTTP 响应流、
/// 服务端游标都依附于连接。用完即丢弃，不需要显式关闭。
pub trait RowCursor {
    /// 结果集的列定义。在读到第一行之前就应该可用。
    fn columns(&self) -> &[Column];

    /// 取下一批行。返回空 `Vec` 表示读完了。
    ///
    /// `max_rows` 只是上限，驱动可以返回更少（比如响应流按块到达）。
    fn next_batch(&mut self, max_rows: usize) -> Result<Vec<Vec<Value>>>;

    /// 是否已经读到底。
    fn is_done(&self) -> bool;
}

/// 一个已建立的连接会话。
///
/// 命名空间（namespace）用于统一 MySQL 的 database 与 PostgreSQL 的 schema：
/// `None` 表示当前默认库/模式。
pub trait Connection: Send {
    fn query(&mut self, sql: &str) -> Result<QueryResult> {
        self.query_with(sql, QueryOptions::default())
    }

    fn query_with(&mut self, sql: &str, options: QueryOptions) -> Result<QueryResult>;

    /// 批量写入（PostgreSQL 的 `COPY ... FROM STDIN`），返回写入行数。
    ///
    /// `rows` 里的空字符串表示 NULL（与 CSV 导入的现有语义一致）。
    /// 默认不支持；导入路径在失败时回退逐行 INSERT。
    fn copy_in(
        &mut self,
        _namespace: Option<&str>,
        _table: &str,
        _columns: &[String],
        _rows: &[Vec<String>],
    ) -> Result<u64> {
        Err(TesseraError::Unsupported(String::from(
            "该驱动不支持批量写入",
        )))
    }

    /// 打开一个流式结果游标，按批读取行。
    ///
    /// 默认实现退化成「一次查完再切片」——对本地/嵌入式驱动够用，因为它们的
    /// 结果本来就在进程内存里。分析型库（ClickHouse）必须覆盖它：`SELECT *`
    /// 的响应可能是几个 GB，整包读进来会直接把进程撑爆。
    ///
    /// 返回 `None` 表示这个驱动不支持流式，调用方回退到 [`query_with`]。
    fn open_cursor(&mut self, _sql: &str, _options: QueryOptions) -> Result<Option<Box<dyn RowCursor>>> {
        Ok(None)
    }

    /// 当前连接可见的数据库/模式列表。
    fn namespaces(&mut self) -> Result<Vec<String>> {
        Ok(Vec::new())
    }

    fn schema_in(&mut self, namespace: Option<&str>) -> Result<Vec<TableInfo>>;

    fn columns_in(&mut self, namespace: Option<&str>, table: &str) -> Result<Vec<ColumnInfo>>;

    /// 一次取回命名空间下的表与列，供 SQL 编辑器补全。
    ///
    /// 默认实现逐表查询；单表失败（例如权限不足）只跳过该表的列，
    /// 不影响其余表。返回值第二项表示是否因为表数量上限被截断。
    fn catalog_in(&mut self, namespace: Option<&str>) -> Result<(Vec<TableCatalog>, bool)> {
        let tables = self.schema_in(namespace)?;
        let truncated = tables.len() > CATALOG_TABLE_LIMIT;
        let mut catalog = Vec::with_capacity(tables.len().min(CATALOG_TABLE_LIMIT));
        for table in tables.into_iter().take(CATALOG_TABLE_LIMIT) {
            let columns = self
                .columns_in(namespace, &table.name)
                .unwrap_or_default();
            catalog.push(TableCatalog { table, columns });
        }
        Ok((catalog, truncated))
    }

    /// 整库结构（ER 图用）：表、列、主键和表之间的外键。
    ///
    /// 默认实现取结构目录后逐表读外键，表很多时是 2N+1 次查询；
    /// 驱动可以用一条查询覆盖来加速。
    fn schema_graph(&mut self, namespace: Option<&str>) -> Result<crate::schema_graph::SchemaGraph> {
        crate::schema_graph::schema_graph(self, namespace)
    }

    /// 当前命名空间下的函数 / 存储过程。不支持的驱动返回空列表。
    fn routines_in(&mut self, _namespace: Option<&str>) -> Result<Vec<crate::routine::RoutineInfo>> {
        Ok(Vec::new())
    }

    /// 长尾服务器对象（事件 / 表空间 / 扩展）。不支持的驱动返回空列表。
    fn server_objects_in(
        &mut self,
        _namespace: Option<&str>,
        _kind: crate::server_object::ServerObjectKind,
    ) -> Result<Vec<crate::server_object::ServerObject>> {
        Ok(Vec::new())
    }

    /// 长尾对象的定义语句。不支持的驱动返回 Unsupported。
    /// `namespace` 用于限定对象（MySQL 会话未必 USE 了目标库）。
    fn server_object_ddl(
        &mut self,
        _namespace: Option<&str>,
        _kind: crate::server_object::ServerObjectKind,
        _name: &str,
    ) -> Result<String> {
        Err(TesseraError::Unsupported(String::from(
            "该驱动不支持查看此类对象的定义",
        )))
    }

    /// 可安装扩展清单（PostgreSQL 管理扩展对话框的左列表）。
    fn available_extensions(&mut self) -> Result<Vec<crate::server_object::AvailableExtension>> {
        Ok(Vec::new())
    }

    /// 函数 / 存储过程的源码。不支持的驱动返回 Unsupported。
    ///
    /// `key` 是 [`crate::routine::RoutineInfo::key`]；`namespace` 用于 MySQL
    /// 这种需要库名限定 `SHOW CREATE` 的场景（会话未必 USE 了目标库）。
    fn routine_source(
        &mut self,
        _namespace: Option<&str>,
        _key: &str,
    ) -> Result<crate::routine::RoutineSource> {
        Err(TesseraError::Unsupported(String::from(
            "该驱动不支持查看函数源码",
        )))
    }

    /// 对象依赖（谁依赖我 / 我依赖谁）。不支持的驱动返回空列表。
    fn object_dependencies(
        &mut self,
        _namespace: Option<&str>,
        _object: &str,
    ) -> Result<crate::dependency::ObjectDependencies> {
        Ok(crate::dependency::ObjectDependencies::default())
    }

    /// 打开一个调试会话：另开控制连接和目标连接，与当前会话互不干扰。
    ///
    /// `namespace` 是目标连接的查询上下文（PostgreSQL 的 schema），让函数体里
    /// 不带限定的表名和编辑器里解析到同一个地方。不支持的驱动返回 Unsupported。
    fn debugger(&mut self, _namespace: Option<&str>) -> Result<Box<dyn crate::debug::Debugger>> {
        Err(TesseraError::Unsupported(String::from(
            "该驱动不支持调试存储过程",
        )))
    }

    fn begin(&mut self) -> Result<()>;
    fn commit(&mut self) -> Result<()>;
    fn rollback(&mut self) -> Result<()>;

    /// 是否支持 `SAVEPOINT` / `ROLLBACK TO SAVEPOINT`。
    ///
    /// 语句失败会中止整个事务的数据库（PostgreSQL）需要它，才能在
    /// 「停止并提交」时保住失败语句之前的改动。
    fn supports_savepoints(&self) -> bool {
        false
    }

    fn in_transaction(&self) -> bool {
        false
    }

    /// 是否支持结果集编辑（按主键生成 UPDATE/DELETE/INSERT）。
    fn supports_editing(&self) -> bool {
        true
    }

    /// 取对象的 DDL 文本；不支持时返回 Unsupported。
    fn table_ddl(&mut self, _namespace: Option<&str>, _table: &str) -> Result<String> {
        Err(TesseraError::Unsupported(String::from("该驱动不支持查看 DDL")))
    }

    fn ping(&mut self) -> Result<()>;

    /// 空闲时是否需要探活。
    ///
    /// 无长连接的驱动（ClickHouse 的 HTTP 接口、HTTP 隧道、本地 SQLite 文件）
    /// 没有会被服务端或 NAT 老化掉的连接，探活只会白跑一次请求。
    fn needs_keepalive(&self) -> bool {
        true
    }

    /// 键值浏览（Redis 等非表型数据源）；不支持时返回 Unsupported。
    fn key_detail(&mut self, _namespace: Option<&str>, _key: &str) -> Result<QueryResult> {
        Err(TesseraError::Unsupported(String::from("该驱动不支持键浏览")))
    }

    /// 可切换的数据库列表（PostgreSQL）；其他驱动返回空。
    fn databases(&mut self) -> Result<Vec<String>> {
        Ok(Vec::new())
    }

    /// 切换当前数据库（PostgreSQL 需要重连）。
    fn use_database(&mut self, _database: &str) -> Result<()> {
        Err(TesseraError::Unsupported(String::from("该驱动不支持切换数据库")))
    }

    /// 把会话切到指定命名空间，供**单个查询**使用。
    ///
    /// 与 `use_database` 的区别：这里的 namespace 是该驱动的「查询上下文」，
    /// 不一定是数据库本身——PostgreSQL 的 namespace 是 schema（改 `search_path`），
    /// MySQL 是库（`USE`），Redis 是 DB 编号（`SELECT`）。
    ///
    /// 默认实现直接调 `use_database`；PostgreSQL 这类「库固定、模式可变」的
    /// 驱动会覆盖它。`None` 表示保持当前上下文不变。
    fn use_namespace(&mut self, namespace: Option<&str>) -> Result<()> {
        match namespace {
            Some(name) if !name.trim().is_empty() => self.use_database(name),
            _ => Ok(()),
        }
    }

    // ---- 库 / 表的增删改（对应对象树右键的
    //      新建数据库 / 删除数据库 / 重命名表）----
    //
    // 这些都是**破坏性操作**，默认一律 Unsupported，由各驱动显式打开；
    // 前端还会再弹一次确认框。

    /// 新建数据库 / 模式。`options` 是驱动自定义的建库参数（字符集、排序规则…）。
    fn create_namespace(
        &mut self,
        _name: &str,
        _options: &NamespaceOptions,
    ) -> Result<()> {
        Err(TesseraError::Unsupported(String::from(
            "该驱动不支持新建数据库",
        )))
    }

    /// 删除数据库 / 模式。
    fn drop_namespace(&mut self, _name: &str) -> Result<()> {
        Err(TesseraError::Unsupported(String::from(
            "该驱动不支持删除数据库",
        )))
    }

    /// 重命名数据库 / 模式。
    fn rename_namespace(&mut self, _from: &str, _to: &str) -> Result<()> {
        Err(TesseraError::Unsupported(String::from(
            "该驱动不支持重命名数据库",
        )))
    }

    /// 删除表 / 视图。
    fn drop_table(&mut self, _namespace: Option<&str>, _table: &str) -> Result<()> {
        Err(TesseraError::Unsupported(String::from("该驱动不支持删除表")))
    }

    /// 按对象类型删除：表走 `DROP TABLE`，视图走 `DROP VIEW`。
    ///
    /// 对象列表里「表」和「视图」是混在一起的，全选时两样都会进来。
    /// MySQL 的 `DROP TABLE v` 对视图会报 `ERROR 1051`（`IF EXISTS` 只是把
    /// 报错吞掉，视图照样留着），所以必须按类型分开删。
    ///
    /// 默认实现忽略类型直接调 [`drop_table`](Self::drop_table)，
    /// 需要区分视图的驱动覆盖它。
    fn drop_object(&mut self, namespace: Option<&str>, table: &str, kind: TableKind) -> Result<()> {
        let _ = kind;
        self.drop_table(namespace, table)
    }

    /// 一条语句删多张表。
    ///
    /// 返回 `None` 表示该驱动不支持批量删除，调用方退回逐条删。
    ///
    /// 为什么值得单独开一个钩子：表之间可能有外键引用，逐条删需要自己
    /// 排依赖顺序，先删被引用的父表就会报错。MySQL / PostgreSQL 的
    /// 多表 `DROP TABLE a, b, c` 由服务端处理批次内的引用关系，一次就成。
    fn drop_tables_batch(
        &mut self,
        _namespace: Option<&str>,
        _tables: &[String],
    ) -> Option<Result<()>> {
        None
    }

    /// 批量删除表 / 视图。
    ///
    /// 尽量删：能删的都删掉，删不掉的逐条带回原因，一个失败不挡住其余对象。
    ///
    /// 顺序上先视图后表：视图可能引用表，反过来不会。
    fn drop_objects(&mut self, namespace: Option<&str>, targets: &[DropTarget]) -> DropOutcome {
        let mut outcome = DropOutcome::default();
        let views: Vec<&DropTarget> = targets
            .iter()
            .filter(|target| target.kind == TableKind::View)
            .collect();
        let matviews: Vec<&DropTarget> = targets
            .iter()
            .filter(|target| target.kind == TableKind::MaterializedView)
            .collect();
        let tables: Vec<&DropTarget> = targets
            .iter()
            .filter(|target| target.kind == TableKind::Table)
            .collect();
        let sequences: Vec<&DropTarget> = targets
            .iter()
            .filter(|target| target.kind == TableKind::Sequence)
            .collect();

        self.drop_targets_with_retry(namespace, &views, &mut outcome);
        self.drop_targets_with_retry(namespace, &matviews, &mut outcome);

        if !tables.is_empty() {
            let names: Vec<String> = tables.iter().map(|target| target.name.clone()).collect();
            match self.drop_tables_batch(namespace, &names) {
                Some(Ok(())) => outcome.dropped.extend(names),
                // 批量语句失败时服务端什么都没删（MySQL / PG 的多表 DROP
                // 是整条语句原子生效的），退回逐条删是安全的。
                Some(Err(_)) | None => {
                    self.drop_targets_with_retry(namespace, &tables, &mut outcome)
                }
            }
        }
        self.drop_targets_with_retry(namespace, &sequences, &mut outcome);
        outcome
    }

    /// 逐个删除，多轮重试。
    ///
    /// 一轮只删「当前能删的」：被外键引用的父表要等引用它的子表先删掉。
    /// 一轮下来毫无进展就收手——剩下的要么被批次外的对象引用，要么成环，
    /// 再重试也是同样的错。
    fn drop_targets_with_retry(
        &mut self,
        namespace: Option<&str>,
        targets: &[&DropTarget],
        outcome: &mut DropOutcome,
    ) {
        let mut pending: Vec<&DropTarget> = targets.to_vec();
        // 每轮至少删掉一个才会继续，所以轮数天然不超过对象数；这里再加个
        // 上限，防止某个驱动的「删不掉也不报错」把循环拖住。
        let max_passes = pending.len().max(1) + 1;
        for _ in 0..max_passes {
            if pending.is_empty() {
                return;
            }
            let before = pending.len();
            let mut next: Vec<&DropTarget> = Vec::new();
            let mut errors: Vec<DropFailure> = Vec::new();
            for target in pending {
                match self.drop_object(namespace, &target.name, target.kind) {
                    Ok(()) => outcome.dropped.push(target.name.clone()),
                    Err(err) => {
                        errors.push(DropFailure {
                            name: target.name.clone(),
                            message: err.to_string(),
                        });
                        next.push(target);
                    }
                }
            }
            if next.len() == before {
                outcome.failed.extend(errors);
                return;
            }
            pending = next;
        }
    }

    /// 重命名表 / 视图。
    fn rename_table(
        &mut self,
        _namespace: Option<&str>,
        _from: &str,
        _to: &str,
    ) -> Result<()> {
        Err(TesseraError::Unsupported(String::from("该驱动不支持重命名表")))
    }

    /// 复制表 / 视图。
    ///
    /// 仅结构（`structure_only`）或结构 + 数据两个动作。
    /// 目标已存在时返回错误，不覆盖。
    fn duplicate_table(
        &mut self,
        _namespace: Option<&str>,
        _from: &str,
        _to: &str,
        _with_data: bool,
    ) -> Result<()> {
        Err(TesseraError::Unsupported(String::from("该驱动不支持复制表")))
    }

    /// 服务器版本字符串，用于连接信息栏；不支持时返回 Unsupported。
    fn server_version(&mut self) -> Result<String> {
        Err(TesseraError::Unsupported(String::from(
            "该驱动不支持读取服务器版本",
        )))
    }

    /// 服务端会话列表，用于会话管理面板；不支持时返回 Unsupported。
    /// 列出数据库用户。驱动不支持时返回空列表。
    fn users(&mut self) -> Result<Vec<DbUser>> {
        Ok(Vec::new())
    }

    /// 列出授权记录。驱动不支持时返回空列表。
    fn grants(&mut self) -> Result<Vec<Grant>> {
        Ok(Vec::new())
    }

    /// 授予权限。`privilege` 是原文（`SELECT` / `ALL PRIVILEGES` 等）。
    fn grant(&mut self, _grantee: &str, _object: &str, _privilege: &str) -> Result<()> {
        Err(TesseraError::Unsupported(String::from(
            "该驱动不支持权限管理",
        )))
    }

    /// 收回权限。
    fn revoke(&mut self, _grantee: &str, _object: &str, _privilege: &str) -> Result<()> {
        Err(TesseraError::Unsupported(String::from(
            "该驱动不支持权限管理",
        )))
    }


    fn sessions(&mut self) -> Result<Vec<ServerSession>> {
        Err(TesseraError::Unsupported(String::from(
            "该驱动不支持会话管理",
        )))
    }

    /// 终止一个服务端会话；不支持时返回 Unsupported。
    fn kill_session(&mut self, _id: &str) -> Result<()> {
        Err(TesseraError::Unsupported(String::from(
            "该驱动不支持终止会话",
        )))
    }

    /// 服务端锁等待关系；不支持时返回空列表。
    fn locks(&mut self) -> Result<Vec<ServerLock>> {
        Ok(Vec::new())
    }

    /// 是否有锁等待面板。目前只有 PostgreSQL 实现（MySQL 的锁管理不在 CE 里）。
    fn supports_locks(&self) -> bool {
        false
    }

    /// 按列定义做结构变更；不支持时返回 Unsupported。
    fn alter_table(&mut self, _alter: &TableAlter, _namespace: Option<&str>, _table: &str) -> Result<()> {
        Err(TesseraError::Unsupported(String::from(
            "该驱动不支持修改表结构",
        )))
    }

    /// 本会话在服务端的 id，用于在会话列表里标出“当前”。
    fn session_id(&mut self) -> Option<String> {
        None
    }

    /// 读一张表的完整结构（列 + 主键 + 索引 + 外键 + 检查 + 触发器）。
    ///
    /// 表设计器和结构对比都从这里取。默认实现只能拼出列，
    /// 驱动应当覆盖它以提供完整信息。
    fn table_model(&mut self, namespace: Option<&str>, table: &str) -> Result<crate::schema::TableModel> {
        let columns = self.columns_in(namespace, table)?;
        // 主键从 `ColumnInfo.primary_key` 拼出来：驱动读列时已经带了这个标记，
        // 不必再查一次元数据。
        let primary_columns: Vec<String> = columns
            .iter()
            .filter(|column| column.primary_key)
            .map(|column| column.name.clone())
            .collect();
        let primary_key = if primary_columns.is_empty() {
            None
        } else {
            Some(crate::schema::KeyConstraint {
                name: None,
                columns: primary_columns,
            })
        };
        // 外键复用已有的 `foreign_keys()`：三个 SQL 驱动都实现了它。
        let foreign_keys: Vec<crate::schema::ForeignKey> = self
            .foreign_keys(namespace, table)
            .unwrap_or_default()
            .into_iter()
            .map(|fk| crate::schema::ForeignKey {
                name: fk.name,
                columns: fk.columns,
                ref_table: fk.ref_table,
                ref_namespace: fk.ref_namespace,
                ref_columns: fk.ref_columns,
                on_delete: crate::schema::ReferentialAction::NoAction,
                on_update: crate::schema::ReferentialAction::NoAction,
                deferrable: false,
            })
            .collect();
        Ok(crate::schema::TableModel {
            name: table.to_string(),
            namespace: namespace.map(str::to_string),
            comment: None,
            columns: columns
                .into_iter()
                .map(|column| crate::schema::Column {
                    name: column.name,
                    type_name: column.type_name.unwrap_or_default(),
                    not_null: column.not_null,
                    default: column
                        .default_value
                        .map(crate::schema::DefaultValue::Expression),
                    comment: column.comment,
                    auto_increment: column.auto_increment,
                    unsigned: column.unsigned,
                    zerofill: column.zerofill,
                    generated: column.generated.map(|expression| {
                        crate::schema::GeneratedColumn {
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
            options: crate::schema::TableOptions::default(),
            partitions: Vec::new(),
        })
    }

    /// 按 `TableDiff` 执行结构变更。返回执行的语句列表。
    fn apply_diff(
        &mut self,
        _namespace: Option<&str>,
        _table: &str,
        _diff: &crate::schema::TableDiff,
    ) -> Result<Vec<String>> {
        Err(TesseraError::Unsupported(String::from(
            "该驱动不支持按 diff 修改表结构",
        )))
    }

    /// 表数据页的查询语句。
    ///
    /// 默认直接用驱动的 `table_page_sql`；SQLite 在无主键表上会额外选出
    /// `rowid AS "__rowid"`，让编辑/删除能按单行定位，而不是靠全部列匹配。
    fn table_page_sql(&mut self, driver: &dyn crate::driver::Driver, page: &TableQuery) -> String {
        driver.table_page_sql(page)
    }

    /// 无模式集合的概要信息（文档数、大小、索引）。默认不支持。
    fn collection_info(
        &mut self,
        _namespace: Option<&str>,
        _collection: &str,
    ) -> Result<CollectionInfo> {
        Err(TesseraError::Unsupported(String::from(
            "该驱动没有集合信息",
        )))
    }

    /// 当前库/模式下各表的存储统计（大小、行数）。默认返回空（驱动不支持）。
    ///
    /// 对应 DBeaver 导航器的对象统计：一次查询拿整库，避免逐表往返。
    fn table_stats(&mut self, _namespace: Option<&str>) -> Result<Vec<TableStat>> {
        Ok(Vec::new())
    }

    /// 预览结构变更。返回 `Some` 表示驱动自建了语句（例如 SQLite 重建表），
    /// `None` 表示调用方用通用 `AlterApplier` 生成。
    fn preview_diff(
        &mut self,
        _namespace: Option<&str>,
        _table: &str,
        _diff: &crate::schema::TableDiff,
    ) -> Result<Option<Vec<crate::alter::AlterStatement>>> {
        Ok(None)
    }

    /// 新建表：生成 `CREATE TABLE` 并执行。
    ///
    /// 默认实现按驱动名选方言生成语句，再逐条走 `query`。驱动不需要
    /// 各自重复这一套；特殊方言（例如需要切库）可以覆盖。
    fn create_table(
        &mut self,
        driver: &str,
        model: &crate::schema::TableModel,
    ) -> Result<Vec<String>> {
        let applier = crate::alter::create::applier_for(driver)
            .ok_or_else(|| TesseraError::Unsupported(format!("{driver} 不支持新建表")))?;
        let statements =
            crate::alter::create::create_table_statements(applier.as_ref(), model, true)
                .map_err(TesseraError::Unsupported)?;
        for statement in &statements {
            self.query(statement)?;
        }
        Ok(statements)
    }

    /// 读表的外键关系。驱动不支持时返回空列表。
    ///
    /// 用于「双击单元格跳到被引用的行」。读不到就退化成普通单元格，
    /// 不影响其他功能。
    fn foreign_keys(
        &mut self,
        _namespace: Option<&str>,
        _table: &str,
    ) -> Result<Vec<ForeignKeyInfo>> {
        Ok(Vec::new())
    }

    /// 取一个取消句柄，可在另一线程调用以中断正在执行的语句。
    ///
    /// 返回 `None` 表示这个驱动没有原生取消能力（Redis / MongoDB），
    /// 调用方只能退到「断开连接」。
    ///
    /// 为什么不直接给 `cancel_current(&mut self)`：执行时 `self` 正被占用，
    /// 取消命令来自另一个线程，拿不到可变借用。句柄把「发取消请求」需要的
    /// 信息（连接参数 + 服务端会话 id）复制出来，与连接本身解耦。
    fn cancel_handle(&self) -> Option<Box<dyn CancelHandle>> {
        None
    }

    fn close(&mut self);
}

/// 跨线程的取消句柄。
///
/// 实现要保证：即使原连接正在执行一条长语句，也能把取消请求送出去。
/// 多数数据库的做法是另开一条连接执行 `KILL` / `pg_cancel_backend`，
/// 所以句柄持有连接参数，而不是原连接的可变引用。
pub trait CancelHandle: Send + Sync {
    /// 发送取消请求。返回 `Ok(true)` 表示请求已送达服务端。
    fn cancel(&self) -> Result<bool>;
}

/// 驱动工厂：按名称解析到具体驱动实现。
pub trait Driver: Send + Sync {
    fn name(&self) -> &'static str;
    fn display_name(&self) -> &'static str;
    /// 该驱动端口的默认值，用于新建连接时预填。
    fn default_port(&self) -> u16 {
        0
    }
    /// 「常规」页的表单形状。不同数据库的连接方式差异很大，由驱动自己声明。
    fn connection_form(&self) -> ConnectionForm {
        ConnectionForm::user_password("")
    }
    /// 按方言给标识符加引用（表名可能包含空格或关键字）。
    fn quote_ident(&self, name: &str) -> String {
        format!("\"{}\"", name.replace('"', "\"\""))
    }
    /// 生成限定名：namespace.table。
    fn qualified(&self, namespace: Option<&str>, table: &str) -> String {
        match namespace {
            Some(ns) => format!("{}.{}", self.quote_ident(ns), self.quote_ident(table)),
            None => self.quote_ident(table),
        }
    }
    /// 连接的 `database` 能不能当 schema 前缀用。
    ///
    /// MySQL / PostgreSQL / ClickHouse 的 database 就是模式名；SQLite 的
    /// database 是数据库文件路径，拿来限定表名会得到 `"D:\...\demo.db"."users"`。
    fn database_is_namespace(&self) -> bool {
        true
    }
    /// 命令没有显式传 namespace 时的默认前缀。
    fn namespace_or_database<'a>(
        &self,
        namespace: Option<&'a str>,
        database: &'a str,
    ) -> Option<&'a str> {
        namespace.or(if self.database_is_namespace() && !database.is_empty() {
            Some(database)
        } else {
            None
        })
    }
    /// 生成“查看表数据”的预览语句。
    /// 是否允许编辑（NoSQL/命令式驱动为 false）。
    fn supports_editing(&self) -> bool {
        true
    }
    /// 把字符串包成 SQL 字面量。默认按 SQL 标准双写单引号；
    /// MySQL / ClickHouse 等把反斜杠当转义符的方言需要覆盖。
    fn quote_string(&self, text: &str) -> String {
        format!("'{}'", text.replace('\'', "''"))
    }
    /// 把 Value 渲染成 SQL 字面量（用于生成编辑语句）。
    fn literal(&self, value: &Value) -> String {
        match value {
            Value::Null => String::from("NULL"),
            Value::Integer(i) => i.to_string(),
            // inf / nan 不是合法的 SQL 数字字面量，按字符串写；读回时
            // SQLite 会把它当 TEXT，需要时再由用户转换。
            Value::Real(f) if !f.is_finite() => self.quote_string(&format!("{f}")),
            Value::Real(f) => format!("{f}"),
            Value::Text(s) => self.quote_string(s),
            Value::Blob(bytes) => {
                let mut hex = String::with_capacity(bytes.len() * 2);
                for byte in bytes {
                    hex.push_str(&format!("{byte:02x}"));
                }
                format!("X'{hex}'")
            }
        }
    }
    fn preview_sql(&self, namespace: Option<&str>, table: &str, limit: usize) -> String {
        format!(
            "SELECT * FROM {} LIMIT {}",
            self.qualified(namespace, table),
            limit
        )
    }
    /// 是否支持“浏览表数据”（分页网格）。NoSQL 驱动返回 false。
    fn supports_table_browse(&self) -> bool {
        true
    }
    /// 表数据页的总行数语句。
    fn count_sql(&self, namespace: Option<&str>, table: &str) -> String {
        format!("SELECT COUNT(*) FROM {}", self.qualified(namespace, table))
    }
    /// 表数据页的分页语句。默认使用 SQL 方言的 LIMIT/OFFSET。
    fn page_sql(
        &self,
        namespace: Option<&str>,
        table: &str,
        limit: usize,
        offset: usize,
    ) -> String {
        format!(
            "SELECT * FROM {} LIMIT {} OFFSET {}",
            self.qualified(namespace, table),
            limit,
            offset
        )
    }

    /// 表数据页的筛选 + 排序子句。空返回空串。
    ///
    /// 默认按 SQL 标准拼接 `WHERE <filter> ORDER BY <col> ASC|DESC`；
    /// 方言差异（例如 MSSQL 的 TOP）由驱动覆盖。
    fn where_order_clause(&self, query: &TableQuery) -> String {
        let mut out = String::new();
        let filter = query.filter.trim();
        if !filter.is_empty() {
            out.push_str(" WHERE ");
            out.push_str(filter);
        }
        if !query.order.is_empty() {
            let keys: Vec<String> = query
                .order
                .iter()
                .map(|key| {
                    format!(
                        "{} {}",
                        self.quote_ident(&key.column),
                        if key.descending { "DESC" } else { "ASC" }
                    )
                })
                .collect();
            out.push_str(" ORDER BY ");
            out.push_str(&keys.join(", "));
        }
        out
    }

    /// 带筛选/排序/分页的表数据语句。
    fn table_page_sql(&self, query: &TableQuery) -> String {
        format!(
            "SELECT * FROM {}{} LIMIT {} OFFSET {}",
            self.qualified(query.namespace.as_deref(), &query.table),
            self.where_order_clause(query),
            query.limit,
            query.offset
        )
    }

    /// 带筛选条件的总行数语句。
    fn table_count_sql(&self, query: &TableQuery) -> String {
        let filter = query.filter.trim();
        if filter.is_empty() {
            format!(
                "SELECT COUNT(*) FROM {}",
                self.qualified(query.namespace.as_deref(), &query.table)
            )
        } else {
            format!(
                "SELECT COUNT(*) FROM {} WHERE {}",
                self.qualified(query.namespace.as_deref(), &query.table),
                filter
            )
        }
    }

    /// 执行计划语句。默认 `EXPLAIN <sql>`；方言差异由驱动覆盖。
    fn explain_sql(&self, sql: &str, _options: &ExplainOptions) -> String {
        format!("EXPLAIN {sql}")
    }

    /// 是否支持执行计划选项（目前只有 PostgreSQL 暴露这些开关）。
    fn explain_options(&self) -> bool {
        false
    }

    /// 执行计划要跑的完整语句序列。
    ///
    /// 默认只有一条。`EXPLAIN ANALYZE` 会真的执行语句，PostgreSQL
    /// 覆盖此方法：连接本来就在事务里时用 `SAVEPOINT`（不能 `ROLLBACK`
    /// 掉用户未提交的事务），否则用 `BEGIN` / `ROLLBACK` 包起来。
    fn explain_statements(
        &self,
        sql: &str,
        options: &ExplainOptions,
        _in_transaction: bool,
    ) -> Vec<String> {
        vec![self.explain_sql(sql, options)]
    }

    // ---- SQL 转储 ----
    //
    // 默认实现按 SQL 标准生成；方言差异（MySQL 的 SET NAMES / 反引号、
    // SQLite 的 PRAGMA foreign_keys、ClickHouse 的库前缀）由驱动覆盖。

    /// 转储脚本开头的前导语句（字符集、外键开关等）。空串表示不写。
    ///
    /// `namespace` 为 `None` 表示脚本**不带库名**（默认），此时不应写
    /// `USE db` / `SET search_path` 之类把脚本绑死在某个库上的语句。
    fn dump_preamble(&self, _namespace: Option<&str>) -> String {
        String::new()
    }

    /// 建表前的删除语句。
    ///
    /// `namespace` 为 `None` 时不带库前缀，脚本可以导进任意库。
    fn dump_drop(&self, namespace: Option<&str>, table: &str) -> String {
        format!("DROP TABLE IF EXISTS {};", self.qualified(namespace, table))
    }

    /// 插入语句的前缀（不含 `VALUES`）。
    ///
    /// `columns` 为 `Some` 时输出完整插入（带列名），`None` 时省略列名。
    fn dump_insert_prefix(
        &self,
        namespace: Option<&str>,
        table: &str,
        columns: Option<&[String]>,
    ) -> String {
        let target = self.qualified(namespace, table);
        match columns {
            Some(names) if !names.is_empty() => {
                let quoted: Vec<String> = names.iter().map(|name| self.quote_ident(name)).collect();
                format!("INSERT INTO {target} ({}) VALUES", quoted.join(", "))
            }
            _ => format!("INSERT INTO {target} VALUES"),
        }
    }

    /// 每条插入语句的结尾。SQLite / MySQL 都是分号。
    fn dump_insert_suffix(&self) -> &'static str {
        ";"
    }

    /// 转储脚本结尾（提交事务、恢复外键检查等）。
    fn dump_epilogue(&self) -> String {
        String::new()
    }

    /// 是否支持可视化执行计划。
    fn supports_explain(&self) -> bool {
        true
    }

    /// 是否支持表设计器（ALTER TABLE）。
    fn supports_alter(&self) -> bool {
        true
    }

    /// 是否支持会话管理。
    fn supports_sessions(&self) -> bool {
        false
    }

    /// 是否支持锁等待面板（目前只有 PostgreSQL）。
    fn supports_locks(&self) -> bool {
        false
    }

    /// 是否有表维护工具（ANALYZE / VACUUM / OPTIMIZE …）。
    fn supports_maintenance(&self) -> bool {
        false
    }

    /// 连接对话框的 SSL 页签是否真的会被驱动读取。
    fn supports_tls(&self) -> bool {
        false
    }

    /// 该驱动支持哪些对象树操作（右键菜单按它渲染）。
    ///
    /// 默认按标准 SQL 驱动声明；命令式驱动覆盖成 `SchemaCapabilities::COMMAND`。
    fn schema_capabilities(&self) -> SchemaCapabilities {
        SchemaCapabilities::SQL
    }

    /// 表设计器能改什么（右键「编辑表结构」按它裁剪）。
    fn alter_capabilities(&self) -> AlterCapabilities {
        AlterCapabilities::NONE
    }

    /// 把一组列变更渲染成 ALTER TABLE 语句。
    ///
    /// 默认按 SQL 标准生成；MySQL / PostgreSQL 等方言差异由驱动覆盖。
    fn alter_statements(
        &self,
        _namespace: Option<&str>,
        _table: &str,
        _alter: &TableAlter,
    ) -> Result<Vec<String>> {
        Err(TesseraError::Unsupported(String::from(
            "该驱动不支持修改表结构",
        )))
    }

    fn connect(&self, profile: &ConnectionProfile) -> Result<Box<dyn Connection>>;
}

#[derive(Default)]
pub struct DriverRegistry {
    drivers: Vec<Box<dyn Driver>>,
}

impl DriverRegistry {
    pub fn new() -> Self {
        Self {
            drivers: Vec::new(),
        }
    }

    pub fn register(&mut self, driver: Box<dyn Driver>) {
        self.drivers.push(driver);
    }

    pub fn names(&self) -> Vec<&'static str> {
        self.drivers.iter().map(|d| d.name()).collect()
    }

    pub fn display_names(&self) -> Vec<(&'static str, &'static str)> {
        self.drivers
            .iter()
            .map(|d| (d.name(), d.display_name()))
            .collect()
    }

    pub fn find(&self, name: &str) -> Option<&dyn Driver> {
        self.drivers
            .iter()
            .find(|d| d.name() == name)
            .map(|d| d.as_ref())
    }

    pub fn connect(&self, profile: &ConnectionProfile) -> Result<Box<dyn Connection>> {
        let driver = self
            .find(&profile.driver)
            .ok_or_else(|| TesseraError::DriverNotFound(profile.driver.clone()))?;
        driver.connect(profile)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 测试用的最小驱动：只实现必需方法，用来验证默认 SQL 生成。
    struct StubDriver;

    impl Driver for StubDriver {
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

    fn query(filter: &str, order: Vec<(&str, bool)>) -> TableQuery {
        let mut page = TableQuery::new(Some(String::from("public")), String::from("users"), 100, 200);
        page.filter = filter.to_string();
        page.order = order
            .into_iter()
            .map(|(column, descending)| SortKey {
                column: column.to_string(),
                descending,
            })
            .collect();
        page
    }

    #[test]
    fn table_page_sql_without_filter_has_no_where() {
        let sql = StubDriver.table_page_sql(&query("", vec![]));
        assert_eq!(
            sql,
            "SELECT * FROM \"public\".\"users\" LIMIT 100 OFFSET 200"
        );
        assert!(!sql.contains("WHERE"));
    }

    #[test]
    fn table_page_sql_pushes_filter_and_order() {
        let sql = StubDriver.table_page_sql(&query("status = 'paid'", vec![("id", true), ("name", false)]));
        assert_eq!(
            sql,
            "SELECT * FROM \"public\".\"users\" WHERE status = 'paid' \
             ORDER BY \"id\" DESC, \"name\" ASC LIMIT 100 OFFSET 200"
        );
    }

    #[test]
    fn table_count_sql_respects_filter() {
        assert_eq!(
            StubDriver.table_count_sql(&query("", vec![])),
            "SELECT COUNT(*) FROM \"public\".\"users\""
        );
        assert_eq!(
            StubDriver.table_count_sql(&query("a > 1", vec![])),
            "SELECT COUNT(*) FROM \"public\".\"users\" WHERE a > 1"
        );
    }

    #[test]
    fn filter_whitespace_only_counts_as_empty() {
        let mut page = query("", vec![]);
        page.filter = String::from("   ");
        assert!(!page.has_filter());
        assert!(!StubDriver.table_page_sql(&page).contains("WHERE"));
    }

    #[test]
    fn explain_sql_defaults_to_explain_prefix() {
        assert_eq!(
            StubDriver.explain_sql("SELECT 1", &ExplainOptions::default()),
            "EXPLAIN SELECT 1"
        );
        assert_eq!(
            StubDriver.explain_statements("SELECT 1", &ExplainOptions::default(), false),
            vec![String::from("EXPLAIN SELECT 1")]
        );
    }

    #[test]
    fn alter_statements_unsupported_by_default() {
        let alter = TableAlter::default();
        assert!(StubDriver.alter_statements(None, "t", &alter).is_err());
    }

    #[test]
    fn table_alter_converts_to_diff() {
        let alter = TableAlter {
            add: vec![ColumnDef {
                name: String::from("email"),
                type_name: String::from("varchar(255)"),
                not_null: true,
                primary_key: false,
                default_value: None,
                comment: Some(String::from("邮箱")),
                auto_increment: false,
                unsigned: false,
                zerofill: false,
            }],
            modify: Vec::new(),
            drop: vec![String::from("old_col")],
            old_primary_key: vec![String::from("id")],
            new_primary_key: vec![String::from("id"), String::from("email")],
        };

        let diff = alter.to_diff();

        assert_eq!(diff.columns.added.len(), 1);
        assert_eq!(diff.columns.added[0].name, "email");
        assert!(diff.columns.added[0].not_null);
        assert_eq!(diff.columns.added[0].comment.as_deref(), Some("邮箱"));
        assert_eq!(diff.columns.removed, vec![String::from("old_col")]);
        // 主键从单列变成两列：应该是 Changed
        assert!(matches!(
            diff.primary_key,
            Some(crate::schema::Change::Changed { .. })
        ));
    }

    #[test]
    fn unchanged_primary_key_produces_no_change() {
        let alter = TableAlter {
            old_primary_key: vec![String::from("id")],
            new_primary_key: vec![String::from("id")],
            ..TableAlter::default()
        };
        let diff = alter.to_diff();
        assert!(diff.primary_key.is_none(), "主键没变就不该有变更");
    }

    #[test]
    fn removing_all_primary_key_columns_is_a_removal() {
        let alter = TableAlter {
            old_primary_key: vec![String::from("id")],
            new_primary_key: Vec::new(),
            ..TableAlter::default()
        };
        let diff = alter.to_diff();
        assert!(matches!(
            diff.primary_key,
            Some(crate::schema::Change::Removed(_))
        ));
    }

}
