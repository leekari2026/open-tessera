//! 完整分词：把 SQL 文本切成带字节偏移的 token，含空白与注释。
//!
//! 与 [`crate::lexer`] 的区别：那个模块只提供「跳过某段」的辅助函数，
//! 服务于语句切分；这里是给语法树用的，要求**每个字节都归属于某个 token**，
//! 否则「任意偏移找节点」就做不到。
//!
//! 设计取舍：
//! - 偏移用 `u32`：200 MB 脚本远不到 4 GB，`u32` 让 `Token` 只占 12 字节
//! - 不复制文本：token 只记 `(start, len)`，需要文本时 `&text[range]`
//! - 关键字识别在分词阶段做：语法分析只看 `TokenKind::Keyword` 即可

use crate::dialect::Dialect;

/// 一个 token。偏移是相对整段 SQL 的字节位置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Token {
    pub start: u32,
    pub len: u32,
    pub kind: TokenKind,
}

impl Token {
    /// 该 token 覆盖的字节区间。
    pub fn range(&self) -> std::ops::Range<usize> {
        let start = self.start as usize;
        start..start + self.len as usize
    }

    pub fn end(&self) -> u32 {
        self.start + self.len
    }

    /// 是否是可忽略的 trivia（空白或注释）。
    pub fn is_trivia(&self) -> bool {
        matches!(
            self.kind,
            TokenKind::Whitespace | TokenKind::LineComment | TokenKind::BlockComment
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenKind {
    /// 关键字。具体是哪个由 [`Keyword`] 给出。
    Keyword(Keyword),
    /// 未加引号的标识符。
    Ident,
    /// 带引号的标识符。引号样式决定转义规则。
    QuotedIdent(QuoteStyle),
    /// 字符串字面量。
    Str(StringStyle),
    /// 数字字面量。
    Number,
    /// 运算符（`+ - * / % = <> != <= >= || ::` 等）。
    Operator,
    /// 标点（括号、逗号、分号、点）。
    Punct(Punct),
    /// 变量（`@x` / `:x` / `$1`）。
    Variable,
    Whitespace,
    LineComment,
    BlockComment,
    /// 无法识别的字节。语法树会把它包进 `Error` 节点。
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuoteStyle {
    /// `"x"`（标准 / PostgreSQL / SQLite / ClickHouse）
    Double,
    /// `` `x` ``（MySQL / SQLite / ClickHouse）
    Backtick,
    /// `[x]`（SQL Server / SQLite）
    Bracket,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StringStyle {
    /// `'x'`，单引号，双写转义。
    Single,
    /// `'x'`，反斜杠转义（MySQL / ClickHouse）。
    SingleBackslash,
    /// `$$x$$` 或 `$tag$x$tag$`（PostgreSQL）。
    Dollar,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Punct {
    LParen,
    RParen,
    LBracket,
    RBracket,
    Comma,
    Semicolon,
    Dot,
    Star,
}

/// SQL 关键字。
///
/// 只收语法分析真正需要区分的那些。其余常见词（如 `VARCHAR`、`ENGINE`）
/// 在补全里当关键字展示，但语法上按标识符处理即可。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keyword {
    // 语句起始
    Select,
    Insert,
    Update,
    Delete,
    Create,
    Alter,
    Drop,
    Truncate,
    With,
    Explain,
    Show,
    Describe,
    Use,
    Set,
    Begin,
    Commit,
    Rollback,
    Grant,
    Revoke,
    Merge,
    Call,
    Do,
    Declare,

    // 子句
    From,
    Where,
    Group,
    By,
    Having,
    Order,
    Limit,
    Offset,
    Fetch,
    First,
    Next,
    Rows,
    Only,
    Into,
    Values,
    Value,
    Returning,
    On,
    Using,
    As,
    Distinct,
    All,
    Top,
    Window,
    Partition,
    Over,
    Qualify,

    // 连接
    Join,
    Inner,
    Left,
    Right,
    Full,
    Cross,
    Outer,
    Natural,
    Lateral,
    Apply,

    // 集合运算
    Union,
    Intersect,
    Except,
    Minus,

    // 逻辑与谓词
    And,
    Or,
    Not,
    Is,
    Null,
    In,
    Between,
    Like,
    Ilike,
    Exists,
    Case,
    When,
    Then,
    Else,
    End,
    Cast,
    Asc,
    Desc,
    Nulls,

    // DDL 子句
    Table,
    View,
    Index,
    Unique,
    Primary,
    Key,
    Foreign,
    References,
    Constraint,
    Check,
    Default,
    Column,
    Add,
    Modify,
    Change,
    Rename,
    To,
    If,
    Exists2,
    Temporary,
    Materialized,
    Trigger,
    Function,
    Procedure,
    Database,
    Schema,
    Namespace,
    Cascade,
    Restrict,
    No,
    Action,
    Deferrable,
    Initially,
    Deferred,
    Immediate,
    Enforced,
    Generated,
    Always,
    AutoIncrement,
    Last,
    Stored,
    Virtual,
    Comment,

    // 类型与修饰（语法上常见，补全也常用）
    Int,
    Integer,
    Bigint,
    Smallint,
    Tinyint,
    Boolean,
    Bool,
    Text,
    Varchar,
    Char,
    Date,
    Time,
    Timestamp,
    Decimal,
    Numeric,
    Float,
    Double,
    Real,
    Blob,
    Json,
    Uuid,

    // 其他
    True,
    False,
    Unknown2,
}

impl Keyword {
    /// 从标识符文本识别关键字。大小写不敏感。
    ///
    /// `dialect` 目前不参与判断：各方言的关键字集合差异主要在类型名和
    /// 少数扩展子句上，语法分析对它们一视同仁。保留参数是为了将来
    /// 需要区分时不必改签名。
    pub fn from_ident(text: &str, _dialect: Dialect) -> Option<Self> {
        let upper = text.to_ascii_uppercase();
        Some(match upper.as_str() {
            "SELECT" => Self::Select,
            "INSERT" => Self::Insert,
            "UPDATE" => Self::Update,
            "DELETE" => Self::Delete,
            "CREATE" => Self::Create,
            "ALTER" => Self::Alter,
            "DROP" => Self::Drop,
            "TRUNCATE" => Self::Truncate,
            "WITH" => Self::With,
            "EXPLAIN" => Self::Explain,
            "SHOW" => Self::Show,
            "DESCRIBE" | "DESC" => Self::Describe,
            "USE" => Self::Use,
            "SET" => Self::Set,
            "BEGIN" => Self::Begin,
            "COMMIT" => Self::Commit,
            "ROLLBACK" => Self::Rollback,
            "GRANT" => Self::Grant,
            "REVOKE" => Self::Revoke,
            "MERGE" => Self::Merge,
            "CALL" => Self::Call,
            "DO" => Self::Do,
            "DECLARE" => Self::Declare,
            "FROM" => Self::From,
            "WHERE" => Self::Where,
            "GROUP" => Self::Group,
            "BY" => Self::By,
            "HAVING" => Self::Having,
            "ORDER" => Self::Order,
            "LIMIT" => Self::Limit,
            "OFFSET" => Self::Offset,
            "FETCH" => Self::Fetch,
            "FIRST" => Self::First,
            "NEXT" => Self::Next,
            "ROWS" => Self::Rows,
            "ONLY" => Self::Only,
            "INTO" => Self::Into,
            "VALUES" => Self::Values,
            "VALUE" => Self::Value,
            "RETURNING" => Self::Returning,
            "ON" => Self::On,
            "USING" => Self::Using,
            "AS" => Self::As,
            "DISTINCT" => Self::Distinct,
            "ALL" => Self::All,
            "TOP" => Self::Top,
            "WINDOW" => Self::Window,
            "PARTITION" => Self::Partition,
            "OVER" => Self::Over,
            "QUALIFY" => Self::Qualify,
            "JOIN" => Self::Join,
            "INNER" => Self::Inner,
            "LEFT" => Self::Left,
            "RIGHT" => Self::Right,
            "FULL" => Self::Full,
            "CROSS" => Self::Cross,
            "OUTER" => Self::Outer,
            "NATURAL" => Self::Natural,
            "LATERAL" => Self::Lateral,
            "APPLY" => Self::Apply,
            "UNION" => Self::Union,
            "INTERSECT" => Self::Intersect,
            "EXCEPT" => Self::Except,
            "MINUS" => Self::Minus,
            "AND" => Self::And,
            "OR" => Self::Or,
            "NOT" => Self::Not,
            "IS" => Self::Is,
            "NULL" => Self::Null,
            "IN" => Self::In,
            "BETWEEN" => Self::Between,
            "LIKE" => Self::Like,
            "ILIKE" => Self::Ilike,
            "EXISTS" => Self::Exists,
            "CASE" => Self::Case,
            "WHEN" => Self::When,
            "THEN" => Self::Then,
            "ELSE" => Self::Else,
            "END" => Self::End,
            "CAST" => Self::Cast,
            "ASC" => Self::Asc,
            "NULLS" => Self::Nulls,
            "TABLE" => Self::Table,
            "VIEW" => Self::View,
            "INDEX" => Self::Index,
            "UNIQUE" => Self::Unique,
            "PRIMARY" => Self::Primary,
            "KEY" => Self::Key,
            "FOREIGN" => Self::Foreign,
            "REFERENCES" => Self::References,
            "CONSTRAINT" => Self::Constraint,
            "CHECK" => Self::Check,
            "DEFAULT" => Self::Default,
            "COLUMN" => Self::Column,
            "ADD" => Self::Add,
            "MODIFY" => Self::Modify,
            "CHANGE" => Self::Change,
            "RENAME" => Self::Rename,
            "TO" => Self::To,
            "IF" => Self::If,
            "TEMPORARY" | "TEMP" => Self::Temporary,
            "MATERIALIZED" => Self::Materialized,
            "TRIGGER" => Self::Trigger,
            "FUNCTION" => Self::Function,
            "PROCEDURE" => Self::Procedure,
            "DATABASE" => Self::Database,
            "SCHEMA" => Self::Schema,
            "NAMESPACE" => Self::Namespace,
            "CASCADE" => Self::Cascade,
            "RESTRICT" => Self::Restrict,
            "NO" => Self::No,
            "ACTION" => Self::Action,
            "DEFERRABLE" => Self::Deferrable,
            "INITIALLY" => Self::Initially,
            "DEFERRED" => Self::Deferred,
            "IMMEDIATE" => Self::Immediate,
            "ENFORCED" => Self::Enforced,
            "GENERATED" => Self::Generated,
            "AUTO_INCREMENT" | "AUTOINCREMENT" => Self::AutoIncrement,
            "LAST" => Self::Last,
            "ALWAYS" => Self::Always,
            "STORED" => Self::Stored,
            "VIRTUAL" => Self::Virtual,
            "COMMENT" => Self::Comment,
            "INT" => Self::Int,
            "INTEGER" => Self::Integer,
            "BIGINT" => Self::Bigint,
            "SMALLINT" => Self::Smallint,
            "TINYINT" => Self::Tinyint,
            "BOOLEAN" => Self::Boolean,
            "BOOL" => Self::Bool,
            "TEXT" => Self::Text,
            "VARCHAR" => Self::Varchar,
            "CHAR" => Self::Char,
            "DATE" => Self::Date,
            "TIME" => Self::Time,
            "TIMESTAMP" => Self::Timestamp,
            "DECIMAL" => Self::Decimal,
            "NUMERIC" => Self::Numeric,
            "FLOAT" => Self::Float,
            "DOUBLE" => Self::Double,
            "REAL" => Self::Real,
            "BLOB" => Self::Blob,
            "JSON" => Self::Json,
            "UUID" => Self::Uuid,
            "TRUE" => Self::True,
            "FALSE" => Self::False,
            _ => return None,
        })
    }
}
