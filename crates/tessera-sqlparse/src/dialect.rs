//! 方言声明：切分语义的唯一数据来源。
//!
//! 对应 DBeaver 的 `SQLDialect` 接口。**方言只声明数据，切分逻辑对所有
//! 方言是同一套**——切分器里不出现任何 `if dialect == ...` 的特判。
//!
//! 取值逐项对齐 DBeaver 26.2.4 源码：
//! - `MySQLDialect.getBlockBoundStrings() == null`（"No anonymous blocks in MySQL"）
//! - `PostgreDialect.BLOCK_BOUND_KEYWORDS` 为空（`DO $$...$$` 交给 dollar-quote）
//! - `SQLiteSQLDialect.getBlockBoundStrings() == null`
//! - `SQLServerDialectBase.TSQL_BEGIN_END_BLOCK == {{BEGIN, END}}`
//! - `ClickhouseSQLDialect` 继承 `GenericSQLDialect`，未覆盖块配置

/// 一种方言的切分配置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DialectConfig {
    /// 脚本分隔符重定义指令的关键字，例如 MySQL 的 `DELIMITER`。
    /// `None` 表示该方言没有这种客户端指令。
    pub delimiter_redefiner: Option<&'static str>,

    /// 块起止记号对，例如 `("BEGIN", "END")`。
    ///
    /// 空数组表示该方言不靠关键字配对判断块边界。
    /// 对应 DBeaver `getBlockBoundStrings()`。
    pub block_bounds: &'static [(&'static str, &'static str)],

    /// 多字块结束词：`END IF`、`END LOOP`、`END WHILE`、`END REPEAT`、`END CASE`。
    ///
    /// 这些必须**先于**单字 `END` 匹配，否则 `END IF` 会被拆成「结束块 + 开始块」。
    /// DBeaver 用 `T_BLOCK_BEGIN` 紧跟 `T_BLOCK_END` 降级为 `T_UNKNOWN` 的
    /// 方式绕开，这里用显式声明更直接。
    pub block_end_compounds: &'static [&'static str],

    /// 块头词：`DECLARE`、`PACKAGE` 等。对应 `getBlockHeaderStrings()`。
    ///
    /// 块头开启一个「头块」，其后的 `BEGIN` 会把头块转成实体块，
    /// 从而框住 `DECLARE ... BEGIN ... END`。
    pub block_headers: &'static [&'static str],

    /// 头块转实体块的前缀词（Oracle 的 `AS` / `IS`）。
    /// 对应 `getInnerBlockPrefixes()`。
    pub inner_block_prefixes: &'static [&'static str],

    /// 字符串字面量里是否支持反斜杠转义。
    pub backslash_escapes: bool,

    /// 是否支持 `#` 行注释。
    pub hash_line_comment: bool,

    /// 是否支持 PostgreSQL 风格的 `$tag$ ... $tag$`。
    pub dollar_quoted: bool,

    /// 块注释是否可嵌套（`/* /* */ */`）。
    ///
    /// ClickHouse / PostgreSQL / T-SQL 支持；MySQL / SQLite 不支持。
    pub nested_block_comments: bool,

    /// 纯注释片段是否算有效语句。对应 `supportsCommentQuery()`。
    ///
    /// MySQL / PostgreSQL 为 true（`/*!40101 ... */` 这类可执行注释是语句）。
    pub supports_comment_query: bool,

    /// 语句结束后是否需要保留分隔符。对应 `isDelimiterAfterQuery()`。
    pub delimiter_after_query: bool,

    /// 块结束后是否需要保留分隔符。对应 `isDelimiterAfterBlock()`。
    /// Oracle 为 true；Tessera 现有五库均为 false。
    pub delimiter_after_block: bool,

    /// 行注释记号。对应 `getSingleLineComments()`。
    /// `--` 总是被识别；这里的额外项用于 `#` 等方言记号。
    pub extra_line_comments: &'static [&'static str],

    /// 查询类语句的起始关键字（用于 smart delimiter 判定）。
    pub query_keywords: &'static [&'static str],

    /// DML 语句的起始关键字。
    pub dml_keywords: &'static [&'static str],

    /// DDL 语句的起始关键字。
    pub ddl_keywords: &'static [&'static str],

    /// 会话/管理类语句的起始关键字（`USE`、`SET`、`ANALYZE` 等）。
    ///
    /// 它们既不是查询也不是 DML/DDL，但确实是语句开头；缺了它们，
    /// smart delimiter 会把 `CREATE DATABASE x; USE x;` 误合并成一条。
    pub session_keywords: &'static [&'static str],

    /// 存储过程调用关键字（`CALL` / `EXEC`）。
    pub execute_keywords: &'static [&'static str],

    /// 事务语句关键字。
    pub transaction_keywords: &'static [&'static str],
}

/// SQL 方言。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    Generic,
    Sqlite,
    MySql,
    Postgres,
    MsSql,
    ClickHouse,
}

/// `BEGIN` / `END` 是最常见的块边界。
const BEGIN_END: &[(&str, &str)] = &[("BEGIN", "END")];

/// MySQL 过程体里的复合语句结束词。
///
/// 这些词必须以**整词**形式在 `END` 之后被识别，否则：
/// - `END IF` 被拆成「弹块 + 压块」，深度错乱；
/// - `IF ... END IF` 的 `IF` 没有对应的开始词，块永远关不掉。
const MYSQL_END_COMPOUNDS: &[&str] = &["END IF", "END LOOP", "END WHILE", "END REPEAT", "END CASE"];

const QUERY_KEYWORDS: &[&str] = &["SELECT", "WITH", "SHOW", "EXPLAIN", "DESCRIBE", "DESC", "PRAGMA"];
const DML_KEYWORDS: &[&str] = &["INSERT", "UPDATE", "DELETE", "REPLACE", "MERGE", "UPSERT"];
const DDL_KEYWORDS: &[&str] = &[
    "CREATE", "ALTER", "DROP", "TRUNCATE", "RENAME", "COMMENT", "GRANT", "REVOKE",
];
const TRANSACTION_KEYWORDS: &[&str] = &[
    "BEGIN", "START", "COMMIT", "ROLLBACK", "SAVEPOINT", "RELEASE", "END",
];
/// 既不是查询也不是 DML/DDL，但确实是语句开头的词。
///
/// `USE` / `SET` / `DO` / `CALL` / `LOCK` / `UNLOCK` / `ANALYZE` / `OPTIMIZE`
/// 在 MySQL 里都是独立语句；缺了它们，smart delimiter 会把
/// `CREATE DATABASE x; USE x;` 误合并成一条。
const SESSION_KEYWORDS: &[&str] = &[
    "USE", "SET", "DO", "LOCK", "UNLOCK", "ANALYZE", "OPTIMIZE", "CHECK", "REPAIR", "FLUSH",
    "KILL", "RESET", "PREPARE", "EXECUTE", "DEALLOCATE",
];

impl Dialect {
    pub fn from_driver(driver: &str) -> Self {
        match driver {
            "sqlite" => Dialect::Sqlite,
            "mysql" => Dialect::MySql,
            "postgres" => Dialect::Postgres,
            "mssql" => Dialect::MsSql,
            "clickhouse" => Dialect::ClickHouse,
            _ => Dialect::Generic,
        }
    }

    /// 该方言的切分配置。取值与 DBeaver 的方言声明逐项对应。
    pub fn config(self) -> DialectConfig {
        match self {
            // DBeaver `MySQLDialect`：
            //   getScriptDelimiterRedefiner() == "DELIMITER"
            //   getBlockBoundStrings() == null（"No anonymous blocks in MySQL"）
            //   supportsCommentQuery() == true
            //   getSingleLineComments() == {"-- ", "--\t", "#"}
            //
            // Tessera 增强：额外启用 BEGIN/END 块保护 + 多字结束词，
            // 让无 `DELIMITER` 的存储过程不被 `DECLARE x;` 切碎。
            // `BEGIN;` 事务语句由块栈的「分隔符紧跟 BEGIN」判定排除。
            Dialect::MySql => DialectConfig {
                delimiter_redefiner: Some("DELIMITER"),
                block_bounds: BEGIN_END,
                block_end_compounds: MYSQL_END_COMPOUNDS,
                block_headers: &[],
                inner_block_prefixes: &[],
                backslash_escapes: true,
                hash_line_comment: true,
                dollar_quoted: false,
                nested_block_comments: false,
                supports_comment_query: true,
                delimiter_after_query: false,
                delimiter_after_block: false,
                extra_line_comments: &["#"],
                query_keywords: QUERY_KEYWORDS,
                dml_keywords: DML_KEYWORDS,
                ddl_keywords: DDL_KEYWORDS,
                session_keywords: SESSION_KEYWORDS,
                execute_keywords: &["CALL"],
                transaction_keywords: TRANSACTION_KEYWORDS,
            },
            // DBeaver `PostgreDialect`：
            //   BLOCK_BOUND_KEYWORDS 为空（"DO $$ ... $$ queries are processed as strings"）
            //   supportsCommentQuery() == true
            //   dollar-quote 由 `SQLDollarQuoteRule` 处理
            Dialect::Postgres => DialectConfig {
                delimiter_redefiner: None,
                block_bounds: &[],
                block_end_compounds: &[],
                block_headers: &[],
                inner_block_prefixes: &[],
                backslash_escapes: false,
                hash_line_comment: false,
                dollar_quoted: true,
                nested_block_comments: true,
                supports_comment_query: true,
                delimiter_after_query: false,
                delimiter_after_block: false,
                extra_line_comments: &[],
                query_keywords: QUERY_KEYWORDS,
                dml_keywords: DML_KEYWORDS,
                ddl_keywords: DDL_KEYWORDS,
                session_keywords: SESSION_KEYWORDS,
                execute_keywords: &["CALL"],
                transaction_keywords: TRANSACTION_KEYWORDS,
            },
            // DBeaver `ClickhouseSQLDialect` 继承 `GenericSQLDialect`，
            // 未覆盖块配置，因此沿用 `{BEGIN, END}`；
            // `supportsNestedComments() == true`。
            Dialect::ClickHouse => DialectConfig {
                delimiter_redefiner: None,
                block_bounds: BEGIN_END,
                block_end_compounds: &[],
                block_headers: &[],
                inner_block_prefixes: &[],
                backslash_escapes: true,
                hash_line_comment: false,
                dollar_quoted: false,
                nested_block_comments: true,
                supports_comment_query: false,
                delimiter_after_query: false,
                delimiter_after_block: false,
                extra_line_comments: &[],
                query_keywords: QUERY_KEYWORDS,
                dml_keywords: DML_KEYWORDS,
                ddl_keywords: DDL_KEYWORDS,
                session_keywords: SESSION_KEYWORDS,
                execute_keywords: &["CALL"],
                transaction_keywords: TRANSACTION_KEYWORDS,
            },
            // DBeaver `SQLiteSQLDialect.getBlockBoundStrings() == null`。
            // SQLite 没有存储过程块，`BEGIN TRANSACTION;` 是事务语句，
            // 当成块开始会把整个转储吞成一条语句。
            Dialect::Sqlite => DialectConfig {
                delimiter_redefiner: None,
                block_bounds: &[],
                block_end_compounds: &[],
                block_headers: &[],
                inner_block_prefixes: &[],
                backslash_escapes: false,
                hash_line_comment: false,
                dollar_quoted: false,
                nested_block_comments: false,
                supports_comment_query: false,
                delimiter_after_query: false,
                delimiter_after_block: false,
                extra_line_comments: &[],
                query_keywords: QUERY_KEYWORDS,
                dml_keywords: DML_KEYWORDS,
                ddl_keywords: DDL_KEYWORDS,
                session_keywords: SESSION_KEYWORDS,
                execute_keywords: &[],
                transaction_keywords: TRANSACTION_KEYWORDS,
            },
            // DBeaver `SQLServerDialectBase.TSQL_BEGIN_END_BLOCK == {{BEGIN, END}}`，
            // T-SQL 支持嵌套块注释。
            Dialect::MsSql => DialectConfig {
                delimiter_redefiner: None,
                block_bounds: BEGIN_END,
                block_end_compounds: &[],
                block_headers: &[],
                inner_block_prefixes: &[],
                backslash_escapes: false,
                hash_line_comment: false,
                dollar_quoted: false,
                nested_block_comments: true,
                supports_comment_query: false,
                delimiter_after_query: false,
                delimiter_after_block: false,
                extra_line_comments: &[],
                query_keywords: QUERY_KEYWORDS,
                dml_keywords: DML_KEYWORDS,
                ddl_keywords: DDL_KEYWORDS,
                session_keywords: SESSION_KEYWORDS,
                execute_keywords: &["EXEC", "EXECUTE"],
                transaction_keywords: TRANSACTION_KEYWORDS,
            },
            Dialect::Generic => DialectConfig {
                delimiter_redefiner: None,
                block_bounds: BEGIN_END,
                block_end_compounds: &[],
                block_headers: &[],
                inner_block_prefixes: &[],
                backslash_escapes: false,
                hash_line_comment: false,
                dollar_quoted: false,
                nested_block_comments: false,
                supports_comment_query: false,
                delimiter_after_query: false,
                delimiter_after_block: false,
                extra_line_comments: &[],
                query_keywords: QUERY_KEYWORDS,
                dml_keywords: DML_KEYWORDS,
                ddl_keywords: DDL_KEYWORDS,
                session_keywords: SESSION_KEYWORDS,
                execute_keywords: &["EXEC", "CALL"],
                transaction_keywords: TRANSACTION_KEYWORDS,
            },
        }
    }

    /// 该方言下「像一条语句开头」的关键字集合。
    ///
    /// 对应 DBeaver `ScriptElementContinuationDetector.prepareStatementStartKeywordsSet`：
    /// 块头 + 块起点 + 事务词 + 执行词 + 查询/DML/DDL 关键字。
    /// smart delimiter 用它判断两段片段该合并还是断开。
    pub fn statement_start_keywords(self) -> Vec<&'static str> {
        let config = self.config();
        let mut out = Vec::new();
        out.extend_from_slice(config.block_headers);
        for (begin, _) in config.block_bounds {
            out.push(begin);
        }
        out.extend_from_slice(config.transaction_keywords);
        out.extend_from_slice(config.execute_keywords);
        out.extend_from_slice(config.query_keywords);
        out.extend_from_slice(config.dml_keywords);
        out.extend_from_slice(config.ddl_keywords);
        out.extend_from_slice(config.session_keywords);
        out
    }
}