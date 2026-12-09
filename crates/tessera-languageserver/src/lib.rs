//! Tessera 编辑器用的 SQL 语言服务。
//!
//! 按语言服务协议的形状分发请求：初始化、文档打开与变更、补全、悬停、诊断、
//! 文档符号。只服务 Tessera 自己的编辑器，不走进程间协议，也没有第三方库。
//!
//! 文档按 URI 保存；语法树与版本一起缓存，文本不变时不重新解析。
//! 补全与悬停都基于语法树的作用域（`tessera-sqlparse` 的 CST）与真实表结构：
//! 光标所在的语句能看到哪些表、`u.` 指的是哪张表，都由 CST 决定，
//! 不是按正则数括号猜出来的。

use std::collections::{HashMap, HashSet};
use std::panic::{catch_unwind, AssertUnwindSafe};

use serde::{Deserialize, Serialize};
use tessera_sqlparse::cst::lexer::tokenize;
use tessera_sqlparse::cst::parser::parse;
use tessera_sqlparse::cst::token::{Punct, TokenKind};
use tessera_sqlparse::cst::scope::{Scope, VisibleTable};
use tessera_sqlparse::cst::Cst;
use tessera_sqlparse::{split_statements, Dialect};

/// 一次请求。`kind` 决定用哪个变体，其余字段随之变化。
#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Request {
    /// 问服务支持哪些能力。
    Initialize,
    /// 打开文档：带上方言、命名空间、表结构和全文。
    DidOpen {
        uri: String,
        version: i32,
        /// 驱动的名字（`postgres` / `mysql` …），用来选词法规则。
        dialect: String,
        namespace: Option<String>,
        text: String,
        catalog: Vec<CatalogTable>,
        /// 结构目录是否因为表太多被截断；截断时不做「表不存在」检查。
        catalog_truncated: bool,
        /// 表名补全时的别名方式：`none` / `plain` / `as`。
        #[serde(default = "default_alias_mode")]
        table_alias_mode: String,
        /// 当前库的外键关系，用于 JOIN 候选与连接条件。
        #[serde(default)]
        foreign_keys: Vec<CatalogForeignKey>,
        /// 当前库的函数 / 存储过程，用于补全与跳转。
        #[serde(default)]
        routines: Vec<CatalogRoutine>,
    },
    /// 文档变化：只带全文和新版本号。
    DidChange {
        uri: String,
        version: i32,
        text: String,
    },
    DidClose {
        uri: String,
    },
    Completion {
        uri: String,
        /// 字节偏移（不是 UTF-16 码元）。
        offset: u32,
    },
    Hover {
        uri: String,
        offset: u32,
    },
    Diagnostics {
        uri: String,
    },
    DocumentSymbols {
        uri: String,
    },
    /// 光标处的对象定义（Ctrl+点击）。
    Definition {
        uri: String,
        offset: u32,
    },
}

/// 一次应答。
#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Response {
    Initialized { capabilities: Vec<String> },
    Completion { items: Vec<CompletionItem> },
    Hover { hover: Option<Hover> },
    Diagnostics { diagnostics: Vec<TextDiagnostic> },
    DocumentSymbols { symbols: Vec<Symbol> },
    Definition { target: Option<DefinitionTarget> },
    /// 文档没打开、偏移越界之类：调用方按「这次没有结果」处理。
    None { reason: String },
}

/// 结构目录里的一张表。字段与前端 `TableCatalog`（后端 `TableCatalogDto`）一致。
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogTable {
    pub name: String,
    /// `table` / `view`。
    #[serde(default)]
    pub kind: String,
    pub comment: Option<String>,
    pub columns: Vec<CatalogColumn>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogColumn {
    pub name: String,
    pub type_name: Option<String>,
    #[serde(default)]
    pub not_null: bool,
    #[serde(default)]
    pub primary_key: bool,
    pub comment: Option<String>,
    pub default_value: Option<String>,
}

/// 一条外键关系（与后端 `ForeignKeyDto` 同形）。
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogForeignKey {
    pub table: String,
    #[serde(default)]
    pub columns: Vec<String>,
    pub ref_table: String,
    #[serde(default)]
    pub ref_columns: Vec<String>,
}

/// 一个函数或存储过程。
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogRoutine {
    pub name: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub arguments: String,
    pub return_type: Option<String>,
}

/// Ctrl+点击命中的对象。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DefinitionTarget {
    /// `table` / `view` / `routine`。
    pub kind: &'static str,
    pub name: String,
    pub namespace: Option<String>,
}

fn default_alias_mode() -> String {
    String::from("plain")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletionItem {
    pub label: String,
    /// `column` / `table` / `view` / `alias`。
    pub kind: &'static str,
    /// 一行摘要：类型、PK / NOT NULL、所属表。
    pub detail: Option<String>,
    /// 展开说明：所属表、注释、默认值。
    pub documentation: Option<String>,
    /// 排序权重，小的排前面。
    pub sort: u8,
    /// 选中时插入的文本（表名带别名、函数带括号）；没有时插入 `label`。
    pub insert_text: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hover {
    /// 悬停时显示的文本（多行用 `\n`）。
    pub text: String,
    /// 命中的单词在原文里的字节区间。
    pub start: u32,
    pub end: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextDiagnostic {
    /// 字节区间。
    pub start: u32,
    pub end: u32,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Symbol {
    /// `CREATE` / `ALTER` / `DROP` / 其他语句的首关键字。
    pub action: String,
    /// 对象种类：`table` / `view` / `index` …，普通语句为空。
    pub object_kind: String,
    /// 对象名；普通语句为空。
    pub name: String,
    /// 语句起始行（从 1 数）。
    pub start_line: u32,
    /// 首行预览，最多 80 个字符。
    pub preview: String,
}

struct Document {
    version: i32,
    dialect: Dialect,
    namespace: Option<String>,
    catalog: Vec<CatalogTable>,
    catalog_truncated: bool,
    table_alias_mode: String,
    foreign_keys: Vec<CatalogForeignKey>,
    routines: Vec<CatalogRoutine>,
    text: String,
    /// 与 `version` 一起缓存的语法树。
    parsed: Option<Cst>,
    parsed_version: i32,
}

/// 语言服务。
#[derive(Default)]
pub struct LanguageServer {
    documents: HashMap<String, Document>,
}

const MAX_SEMANTIC_CHECKS: usize = 400;
const SUPPORTED_CAPABILITIES: &[&str] = &[
    "completion",
    "hover",
    "diagnostics",
    "documentSymbols",
];

impl LanguageServer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn handle(&mut self, request: Request) -> Response {
        match request {
            Request::Initialize => Response::Initialized {
                capabilities: SUPPORTED_CAPABILITIES.iter().map(|item| item.to_string()).collect(),
            },
            Request::DidOpen {
                uri,
                version,
                dialect,
                namespace,
                text,
                catalog,
                catalog_truncated,
                table_alias_mode,
                foreign_keys,
                routines,
            } => {
                self.documents.insert(
                    uri,
                    Document {
                        version,
                        dialect: dialect_of(&dialect),
                        namespace,
                        catalog,
                        catalog_truncated,
                        table_alias_mode,
                        foreign_keys,
                        routines,
                        text,
                        parsed: None,
                        parsed_version: 0,
                    },
                );
                Response::None { reason: String::from("已打开") }
            }
            Request::DidChange { uri, version, text } => match self.documents.get_mut(&uri) {
                Some(document) => {
                    document.version = version;
                    document.text = text;
                    Response::None { reason: String::from("已更新") }
                }
                None => Response::None {
                    reason: format!("文档没有打开：{uri}"),
                },
            },
            Request::DidClose { uri } => {
                self.documents.remove(&uri);
                Response::None { reason: String::from("已关闭") }
            }
            Request::Completion { uri, offset } => {
                let Some(document) = self.documents.get_mut(&uri) else {
                    return missing(&uri);
                };
                if offset as usize > document.text.len() {
                    return Response::None { reason: String::from("偏移超出文档范围") };
                }
                Response::Completion {
                    items: document_completion(document, offset),
                }
            }
            Request::Hover { uri, offset } => {
                let Some(document) = self.documents.get_mut(&uri) else {
                    return missing(&uri);
                };
                if offset as usize > document.text.len() {
                    return Response::None { reason: String::from("偏移超出文档范围") };
                }
                Response::Hover {
                    hover: document_hover(document, offset),
                }
            }
            Request::Diagnostics { uri } => {
                let Some(document) = self.documents.get_mut(&uri) else {
                    return missing(&uri);
                };
                Response::Diagnostics {
                    diagnostics: document_diagnostics(document),
                }
            }
            Request::Definition { uri, offset } => {
                let Some(document) = self.documents.get_mut(&uri) else {
                    return missing(&uri);
                };
                if offset as usize > document.text.len() {
                    return Response::None { reason: String::from("偏移超出文档范围") };
                }
                Response::Definition {
                    target: document_definition(document, offset),
                }
            }
            Request::DocumentSymbols { uri } => {
                let Some(document) = self.documents.get(&uri) else {
                    return missing(&uri);
                };
                Response::DocumentSymbols {
                    symbols: document_symbols(&document.text, document.dialect),
                }
            }
        }
    }
}

fn missing(uri: &str) -> Response {
    Response::None {
        reason: format!("文档没有打开：{uri}"),
    }
}

fn dialect_of(driver: &str) -> Dialect {
    Dialect::from_driver(driver)
}

impl Document {
    /// 语法树：版本没变就复用上一次解析的结果。
    fn parsed(&mut self) -> Option<&Cst> {
        if self.parsed.is_none() || self.parsed_version != self.version {
            let parsed = catch_unwind(AssertUnwindSafe(|| parse(&self.text, self.dialect))).ok();
            self.parsed = parsed;
            self.parsed_version = self.version;
        }
        self.parsed.as_ref()
    }
}

// ---- 补全 ----

/// 一个表引用的三个要素；语法树和补救扫描都产出这个形状。
#[derive(Debug, Clone, PartialEq, Eq)]
struct TableRef {
    name: String,
    schema: Option<String>,
    alias: Option<String>,
}

impl TableRef {
    fn from_visible(table: &VisibleTable) -> Self {
        Self {
            name: table.name.clone(),
            schema: table.schema.clone(),
            alias: table.alias.clone(),
        }
    }
}

fn document_completion(document: &mut Document, offset: u32) -> Vec<CompletionItem> {
    let namespace = document.namespace.clone();
    let catalog = document.catalog.clone();
    let text = document.text.clone();
    let dialect = document.dialect;
    let table_alias_mode = document.table_alias_mode.clone();
    let foreign_keys = document.foreign_keys.clone();
    let routines = document.routines.clone();
    let parsed = match document.parsed() {
        Some(parsed) => parsed,
        None => return Vec::new(),
    };
    let scope = catch_unwind(AssertUnwindSafe(|| parsed.scope_at(offset)))
        .ok()
        .flatten();

    // 光标前可能已经敲了半个词（`u.i` 里的 `i`）：限定符要从这个词之前算。
    let mut word_start = (offset as usize).min(text.len());
    let bytes = text.as_bytes();
    while word_start > 0
        && (bytes[word_start - 1].is_ascii_alphanumeric()
            || bytes[word_start - 1] == b'_'
            || bytes[word_start - 1] == b'$')
    {
        word_start -= 1;
    }
    let qualifier = catch_unwind(AssertUnwindSafe(|| parsed.qualifier_before(word_start as u32)))
        .ok()
        .flatten()
        .or_else(|| scope.as_ref().and_then(|scope| scope.qualifier.clone()));
    let tables = visible_refs(scope.as_ref(), &text, dialect);
    if let Some(qualifier) = qualifier.as_deref() {
        // `u.` 或 `public.users.`：只给这几张表的列。语法树的作用域里找不到时
        // （输入写到一半，内层子查询还没成形）再补救扫描一次。
        let mut resolved = resolve_qualifier(&tables, qualifier, &catalog, namespace.as_deref());
        if resolved.is_empty() {
            let recovered = recovered_tables(&text, dialect);
            resolved = resolve_qualifier(&recovered, qualifier, &catalog, namespace.as_deref());
        }
        let mut items = Vec::new();
        for table in resolved {
            push_columns(&mut items, table);
        }
        return items;
    }

    let last_keyword = last_keyword_before(&text, word_start, dialect);

    if table_position(
        &text,
        word_start,
        last_keyword.as_ref(),
        scope.as_ref().map(|scope| scope.expects_table).unwrap_or(false),
    ) {
        // 期待表名：整个结构目录；`JOIN` 之后只给能关联上的表。
        let join_position = last_keyword
            .as_ref()
            .map(|(keyword, _)| is_join_keyword(keyword))
            .unwrap_or(false);
        let mut candidates: Vec<&CatalogTable> = catalog.iter().collect();
        if join_position {
            let related = related_table_names(&tables, &foreign_keys);
            if !related.is_empty() {
                let filtered: Vec<&CatalogTable> = catalog
                    .iter()
                    .filter(|table| related.contains(&table.name.to_ascii_lowercase()))
                    .collect();
                // 外键数据里一张都没匹配上时退回全部，别让补全突然全空。
                if !filtered.is_empty() {
                    candidates = filtered;
                }
            }
        }
        let identifiers = identifiers_in(&text, dialect);
        let mut items: Vec<CompletionItem> = candidates
            .into_iter()
            .map(|table| {
                let alias = alias_with_conflicts(&alias_for(&table.name), &identifiers);
                let mut insert = table_insert_text(&table.name, &table_alias_mode, &alias);
                if join_position {
                    match insert.as_mut() {
                        Some(value) => value.push_str(" ON"),
                        None => insert = Some(format!("{} ON", table.name)),
                    }
                }
                table_item(table, insert)
            })
            .collect();
        items.sort_by(|left, right| (left.sort, &left.label).cmp(&(right.sort, &right.label)));
        items.dedup_by(|left, right| left.label == right.label && left.kind == right.kind);
        return items;
    }

    // 默认位置：连接条件 → 可见表的列 → 函数 → 按位置裁剪的关键字。
    let mut items = Vec::new();
    if last_keyword
        .as_ref()
        .map(|(keyword, _)| keyword.eq_ignore_ascii_case("ON"))
        .unwrap_or(false)
    {
        items.extend(join_conditions(&tables, &foreign_keys));
    }

    let mut seen: Vec<String> = Vec::new();
    for table in &tables {
        if seen.contains(&table.name) {
            continue;
        }
        seen.push(table.name.clone());
        for catalog_table in matching_tables(&catalog, table, namespace.as_deref()) {
            push_columns(&mut items, catalog_table);
        }
    }

    // 可见表的别名（PostgreSQL 的整行引用 `SELECT u FROM users u`）。
    for table in &tables {
        if let Some(alias) = &table.alias {
            items.push(CompletionItem {
                label: alias.clone(),
                kind: "alias",
                detail: Some(format!("别名 → {}", table.name)),
                documentation: None,
                sort: 2,
                insert_text: None,
            });
        }
    }

    for (name, signature) in builtin_functions(dialect) {
        items.push(CompletionItem {
            label: String::from(name),
            kind: "function",
            detail: Some(String::from(signature)),
            documentation: Some(String::from("内置函数")),
            sort: 2,
            insert_text: Some(format!("{name}()")),
        });
    }
    for routine in &routines {
        if !routine.kind.is_empty() && !routine.kind.eq_ignore_ascii_case("function") {
            continue;
        }
        let mut detail = format!("{}({})", routine.name, routine.arguments);
        if let Some(return_type) = &routine.return_type {
            detail.push_str(" → ");
            detail.push_str(return_type);
        }
        items.push(CompletionItem {
            label: routine.name.clone(),
            kind: "function",
            detail: Some(detail),
            documentation: Some(String::from("自定义函数")),
            sort: 2,
            insert_text: Some(format!("{}()", routine.name)),
        });
    }

    for keyword in keyword_candidates(&text, word_start, dialect) {
        items.push(CompletionItem {
            label: String::from(keyword),
            kind: "keyword",
            detail: Some(String::from("关键字")),
            documentation: None,
            sort: 3,
            insert_text: None,
        });
    }
    items
}

/// 光标前最后一个关键字（含它在原文里的结束偏移）。
fn last_keyword_before(text: &str, offset: usize, dialect: Dialect) -> Option<(String, usize)> {
    let offset = offset.min(text.len());
    let slice = text.get(..offset)?;
    let mut found = None;
    for token in tokenize(slice, dialect) {
        if token.is_trivia() {
            continue;
        }
        if let TokenKind::Keyword(_) = token.kind {
            if let Some(raw) = text.get(token.start as usize..token.end() as usize) {
                found = Some((unquote_ident(raw), token.end() as usize));
            }
        }
    }
    found
}

/// 光标处是否在等一个表名。
///
/// 不完全依赖语法树的 `expects_table`：输入写到一半时（`FROM users u, `）
/// 语法树最后看到的词是别名，会误判成列位置。这里用「前一个关键字 +
/// 关键字后面写了什么」兜底：关键字后为空或以逗号结尾才算表位置。
fn table_position(
    text: &str,
    offset: usize,
    last_keyword: Option<&(String, usize)>,
    expects_table: bool,
) -> bool {
    let Some((keyword, end)) = last_keyword else {
        return expects_table;
    };
    if !table_keyword(keyword) {
        return false;
    }
    let after = text
        .get(*end..offset.min(text.len()))
        .unwrap_or("")
        .trim_end();
    after.is_empty() || after.ends_with(',')
}

fn table_keyword(keyword: &str) -> bool {
    matches!(
        keyword.to_ascii_uppercase().as_str(),
        "FROM" | "JOIN" | "LEFT" | "RIGHT" | "INNER" | "FULL" | "CROSS" | "INTO" | "UPDATE"
            | "TABLE" | "TRUNCATE" | "DESCRIBE"
    )
}

fn is_join_keyword(keyword: &str) -> bool {
    matches!(
        keyword.to_ascii_uppercase().as_str(),
        "JOIN" | "LEFT" | "RIGHT" | "INNER" | "FULL" | "OUTER" | "CROSS"
    )
}

/// 语句里出现过的标识符与关键字（小写），用来避开别名冲突。
fn identifiers_in(text: &str, dialect: Dialect) -> HashSet<String> {
    tokenize(text, dialect)
        .into_iter()
        .filter(|token| {
            matches!(
                token.kind,
                TokenKind::Ident | TokenKind::Keyword(_) | TokenKind::QuotedIdent(_)
            )
        })
        .filter_map(|token| text.get(token.start as usize..token.end() as usize))
        .map(|raw| unquote_ident(raw).to_ascii_lowercase())
        .collect()
}

/// 表名 → 默认别名：按下划线 / 非字母数字分词，取每段首字母。
fn alias_for(name: &str) -> String {
    let mut alias = String::new();
    for part in name.split(|ch: char| !ch.is_alphanumeric()) {
        if let Some(first) = part.chars().find(|ch| ch.is_alphabetic()) {
            alias.extend(first.to_lowercase());
        }
    }
    if alias.is_empty() {
        alias = name.chars().take(2).collect::<String>().to_lowercase();
    }
    alias
}

/// 别名与已有标识符冲突时追加序号。
fn alias_with_conflicts(base: &str, identifiers: &HashSet<String>) -> String {
    if !identifiers.contains(&base.to_ascii_lowercase()) {
        return base.to_string();
    }
    for index in 1..100 {
        let candidate = format!("{base}{index}");
        if !identifiers.contains(&candidate) {
            return candidate;
        }
    }
    format!("{base}_")
}

fn table_insert_text(table: &str, mode: &str, alias: &str) -> Option<String> {
    match mode {
        "none" => None,
        "as" => Some(format!("{table} AS {alias}")),
        _ => Some(format!("{table} {alias}")),
    }
}

/// 与可见表有外键关系的表名（小写）；没有外键数据时为空。
fn related_table_names(tables: &[TableRef], foreign_keys: &[CatalogForeignKey]) -> HashSet<String> {
    let mut related = HashSet::new();
    for table in tables {
        for fk in foreign_keys {
            if fk.table.eq_ignore_ascii_case(&table.name) {
                related.insert(fk.ref_table.to_ascii_lowercase());
            } else if fk.ref_table.eq_ignore_ascii_case(&table.name) {
                related.insert(fk.table.to_ascii_lowercase());
            }
        }
    }
    related
}

/// 可见表之间的连接条件（`orders.user_id = users.id`）。
fn join_conditions(tables: &[TableRef], foreign_keys: &[CatalogForeignKey]) -> Vec<CompletionItem> {
    let mut items = Vec::new();
    for fk in foreign_keys {
        let Some(left) = tables
            .iter()
            .find(|table| table.name.eq_ignore_ascii_case(&fk.table))
        else {
            continue;
        };
        let Some(right) = tables
            .iter()
            .find(|table| table.name.eq_ignore_ascii_case(&fk.ref_table))
        else {
            continue;
        };
        let left_name = left.alias.as_deref().unwrap_or(&left.name);
        let right_name = right.alias.as_deref().unwrap_or(&right.name);
        for (column, ref_column) in fk.columns.iter().zip(fk.ref_columns.iter()) {
            items.push(CompletionItem {
                label: format!("{left_name}.{column} = {right_name}.{ref_column}"),
                kind: "join",
                detail: Some(String::from("连接条件")),
                documentation: Some(format!("外键：{} → {}", fk.table, fk.ref_table)),
                sort: 0,
                insert_text: None,
            });
        }
    }
    items
}

/// 按光标前的子句给出允许的关键字。
fn keyword_candidates(text: &str, offset: usize, dialect: Dialect) -> Vec<&'static str> {
    let Some((keyword, end)) = last_keyword_before(text, offset, dialect) else {
        return vec![
            "SELECT", "INSERT", "UPDATE", "DELETE", "WITH", "CREATE", "ALTER", "DROP", "EXPLAIN",
            "SHOW", "TRUNCATE", "BEGIN", "COMMIT", "ROLLBACK",
        ];
    };
    let after = text
        .get(end..offset.min(text.len()))
        .unwrap_or("")
        .trim()
        .to_ascii_uppercase();
    let returns = matches!(dialect, Dialect::Postgres | Dialect::Sqlite);
    match keyword.to_ascii_uppercase().as_str() {
        "SELECT" => vec!["FROM", "DISTINCT", "ALL", "AS", "CASE"],
        "FROM" => vec![
            "WHERE", "JOIN", "LEFT", "RIGHT", "INNER", "FULL", "CROSS", "ON", "GROUP", "ORDER",
            "HAVING", "LIMIT", "OFFSET", "UNION",
        ],
        "WHERE" | "AND" | "OR" | "ON" | "HAVING" => {
            vec!["AND", "OR", "GROUP", "ORDER", "LIMIT", "OFFSET", "HAVING"]
        }
        "UPDATE" => vec!["SET"],
        "SET" => vec!["WHERE"],
        "DELETE" => vec!["FROM"],
        "INSERT" => vec!["INTO"],
        "INTO" => vec!["VALUES", "SELECT"],
        "VALUES" => {
            if returns {
                vec!["RETURNING"]
            } else {
                vec!["ON"]
            }
        }
        "JOIN" | "LEFT" | "RIGHT" | "INNER" | "FULL" | "OUTER" | "CROSS" => vec!["ON", "USING"],
        "GROUP" | "ORDER" => {
            if after.is_empty() {
                vec!["BY"]
            } else {
                vec!["LIMIT", "OFFSET", "HAVING"]
            }
        }
        "BY" => vec!["LIMIT", "OFFSET"],
        _ => vec!["WHERE", "GROUP", "ORDER", "LIMIT", "HAVING"],
    }
}

/// 常用内置函数（名称、参数签名）。
fn builtin_functions(dialect: Dialect) -> Vec<(&'static str, &'static str)> {
    let mut functions = vec![
        ("COUNT", "COUNT(*) / COUNT(expr)"),
        ("SUM", "SUM(expr)"),
        ("AVG", "AVG(expr)"),
        ("MIN", "MIN(expr)"),
        ("MAX", "MAX(expr)"),
        ("COALESCE", "COALESCE(a, b, ...)"),
        ("NULLIF", "NULLIF(a, b)"),
        ("CAST", "CAST(expr AS type)"),
        ("LENGTH", "LENGTH(text)"),
        ("LOWER", "LOWER(text)"),
        ("UPPER", "UPPER(text)"),
        ("TRIM", "TRIM(text)"),
        ("SUBSTRING", "SUBSTRING(text FROM start FOR length)"),
        ("CONCAT", "CONCAT(a, b, ...)"),
        ("ROUND", "ROUND(value, digits)"),
        ("ABS", "ABS(value)"),
        ("CEIL", "CEIL(value)"),
        ("FLOOR", "FLOOR(value)"),
        ("NOW", "NOW()"),
        ("EXTRACT", "EXTRACT(field FROM value)"),
    ];
    if matches!(dialect, Dialect::Postgres | Dialect::Sqlite) {
        functions.push(("DATE_TRUNC", "DATE_TRUNC(field, source)"));
    }
    if dialect == Dialect::MySql {
        functions.push(("IFNULL", "IFNULL(expr, fallback)"));
        functions.push(("DATE_FORMAT", "DATE_FORMAT(date, format)"));
    }
    functions
}

/// 光标位置能看到哪些表：优先用语法树的作用域；语法树里没有表时（输入写到一半，
/// 比如 `SELECT u. FROM users` 这种还带着半个表达式）用词法器扫描 FROM / JOIN 补救。
fn visible_refs(scope: Option<&Scope>, text: &str, dialect: Dialect) -> Vec<TableRef> {
    if let Some(scope) = scope {
        if !scope.tables.is_empty() {
            return scope.tables.iter().map(TableRef::from_visible).collect();
        }
    }
    recovered_tables(text, dialect)
}

/// 补救扫描：`FROM` / `JOIN` 后面的表引用（含 `AS` 别名与逗号分隔的多张表）。
/// 只用于输入写了一半、语法树还不完整的时候；子查询里的引用也会一并收进来。
fn recovered_tables(text: &str, dialect: Dialect) -> Vec<TableRef> {
    const LIMIT: usize = 64;
    let tokens: Vec<_> = tokenize(text, dialect)
        .into_iter()
        .filter(|token| !token.is_trivia())
        .collect();
    let word = |index: usize| -> Option<(String, TokenKind)> {
        let token = tokens.get(index)?;
        if !matches!(
            token.kind,
            TokenKind::Ident | TokenKind::Keyword(_) | TokenKind::QuotedIdent(_)
        ) {
            return None;
        }
        let range = token.range();
        if range.end > text.len() {
            return None;
        }
        Some((unquote_ident(&text[range]), token.kind))
    };
    const STOP_WORDS: &[&str] = &[
        "WHERE", "GROUP", "ORDER", "LIMIT", "HAVING", "JOIN", "ON", "USING", "UNION", "EXCEPT",
        "INTERSECT", "SET", "RETURNING", "WINDOW", "OFFSET", "FETCH", "FOR", "LEFT", "RIGHT",
        "INNER", "OUTER", "CROSS", "NATURAL", "FULL",
    ];
    let mut out = Vec::new();
    for index in 0..tokens.len() {
        let Some((keyword, _)) = word(index) else {
            continue;
        };
        if !keyword.eq_ignore_ascii_case("FROM") && !keyword.eq_ignore_ascii_case("JOIN") {
            continue;
        }
        let mut cursor = index + 1;
        while let Some((mut name, _)) = word(cursor) {
            cursor += 1;
            let mut schema = None;
            // schema.table
            while tokens
                .get(cursor)
                .map(|token| matches!(token.kind, TokenKind::Punct(Punct::Dot)))
                .unwrap_or(false)
            {
                match word(cursor + 1) {
                    Some((next, _)) => {
                        schema = Some(name);
                        name = next;
                        cursor += 2;
                    }
                    None => break,
                }
            }
            let mut alias = None;
            match word(cursor) {
                Some((candidate, _)) if candidate.eq_ignore_ascii_case("AS") => {
                    if let Some((alias_name, _)) = word(cursor + 1) {
                        alias = Some(alias_name);
                        cursor += 2;
                    }
                }
                Some((candidate, _))
                    if !STOP_WORDS
                        .iter()
                        .any(|stop| candidate.eq_ignore_ascii_case(stop)) =>
                {
                    alias = Some(candidate);
                    cursor += 1;
                }
                _ => {}
            }
            out.push(TableRef {
                name,
                schema,
                alias,
            });
            if out.len() >= LIMIT {
                return out;
            }
            if tokens
                .get(cursor)
                .map(|token| matches!(token.kind, TokenKind::Punct(Punct::Comma)))
                .unwrap_or(false)
            {
                cursor += 1;
                continue;
            }
            break;
        }
    }
    out
}

fn unquote_ident(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() >= 2
        && ((trimmed.starts_with('"') && trimmed.ends_with('"'))
            || (trimmed.starts_with('`') && trimmed.ends_with('`')))
    {
        let inner = &trimmed[1..trimmed.len() - 1];
        if trimmed.starts_with('"') {
            return inner.replace("\"\"", "\"");
        }
        return inner.replace("``", "`");
    }
    trimmed.to_string()
}

/// 把一张表的列加进候选。
fn push_columns(items: &mut Vec<CompletionItem>, table: &CatalogTable) {
    for column in &table.columns {
        let mut detail = column
            .type_name
            .clone()
            .unwrap_or_else(|| String::from("?"));
        if column.primary_key {
            detail.push_str(" · PK");
        } else if column.not_null {
            detail.push_str(" · NOT NULL");
        }
        detail.push_str(" · ");
        detail.push_str(&table.name);

        let mut documentation = format!("表 {}", table.name);
        if let Some(comment) = &table.comment {
            documentation.push('（');
            documentation.push_str(comment);
            documentation.push('）');
        }
        if let Some(comment) = &column.comment {
            documentation.push('\n');
            documentation.push_str(comment);
        }
        if let Some(default) = &column.default_value {
            documentation.push_str("\n默认值 ");
            documentation.push_str(default);
        }
        items.push(CompletionItem {
            label: column.name.clone(),
            kind: "column",
            detail: Some(detail),
            documentation: Some(documentation),
            sort: 0,
            insert_text: None,
        });
    }
}

fn table_item(table: &CatalogTable, insert_text: Option<String>) -> CompletionItem {
    let is_view = table.kind.eq_ignore_ascii_case("view");
    let kind = if is_view { "view" } else { "table" };
    let detail = format!(
        "{} · {} 列",
        if is_view { "视图" } else { "表" },
        table.columns.len()
    );
    CompletionItem {
        label: table.name.clone(),
        kind,
        detail: Some(detail),
        documentation: table.comment.clone(),
        sort: 1,
        insert_text,
    }
}

/// 限定符能指到的表：别名优先，其次表名。
fn resolve_qualifier<'a>(
    tables: &[TableRef],
    qualifier: &str,
    catalog: &'a [CatalogTable],
    namespace: Option<&str>,
) -> Vec<&'a CatalogTable> {
    let wanted = qualifier.rsplit('.').next().unwrap_or(qualifier);
    tables
        .iter()
        .filter(|table| {
            table
                .alias
                .as_deref()
                .map(|alias| alias.eq_ignore_ascii_case(wanted))
                .unwrap_or(false)
                || table.name.eq_ignore_ascii_case(wanted)
        })
        .flat_map(|table| matching_tables(catalog, table, namespace))
        .collect()
}

/// 把作用域里的表引用对应到结构目录里的表：先按 schema（如果写了），再按名字。
fn matching_tables<'a>(
    catalog: &'a [CatalogTable],
    table: &TableRef,
    namespace: Option<&str>,
) -> Vec<&'a CatalogTable> {
    catalog
        .iter()
        .filter(|candidate| {
            if !candidate.name.eq_ignore_ascii_case(&table.name) {
                return false;
            }
            match &table.schema {
                // 写了 schema：目录是按名字空间取的，只有同名或当前名字空间才算。
                Some(schema) => namespace
                    .map(|current| current.eq_ignore_ascii_case(schema))
                    .unwrap_or(true),
                None => true,
            }
        })
        .collect()
}

// ---- 悬停 ----

fn document_hover(document: &mut Document, offset: u32) -> Option<Hover> {
    let text = document.text.clone();
    let (start, end, word) = word_at(&text, offset)?;
    if word.is_empty() {
        return None;
    }
    let parts: Vec<&str> = word.split('.').filter(|part| !part.is_empty()).collect();
    let (name, _) = parts.split_last()?;
    let qualifier = if parts.len() > 1 {
        Some(parts[..parts.len() - 1].join("."))
    } else {
        None
    };
    let namespace = document.namespace.clone();
    let catalog = document.catalog.clone();
    let dialect = document.dialect;
    let scope = document
        .parsed()
        .and_then(|parsed| catch_unwind(AssertUnwindSafe(|| parsed.scope_at(start))).ok().flatten());
    let tables = visible_refs(scope.as_ref(), &text, dialect);

    if let Some(qualifier) = qualifier {
        for table in resolve_qualifier(&tables, &qualifier, &catalog, namespace.as_deref()) {
            if let Some(column) = table
                .columns
                .iter()
                .find(|column| column.name.eq_ignore_ascii_case(name))
            {
                return Some(Hover {
                    text: column_text(table, column),
                    start,
                    end,
                });
            }
        }
        // 限定符不是表（可能是 schema 名）：把最后一段当作表试试。
        if let Some(table) = find_table(&catalog, name) {
            return Some(Hover {
                text: table_text(table),
                start,
                end,
            });
        }
        return None;
    }

    // 不带限定符：先看可见表的列，再看表。
    for visible in &tables {
        for table in matching_tables(&catalog, visible, namespace.as_deref()) {
            if let Some(column) = table
                .columns
                .iter()
                .find(|column| column.name.eq_ignore_ascii_case(name))
            {
                return Some(Hover {
                    text: column_text(table, column),
                    start,
                    end,
                });
            }
        }
    }
    if let Some(table) = find_table(&catalog, name) {
        return Some(Hover {
            text: table_text(table),
            start,
            end,
        });
    }
    None
}

fn column_text(table: &CatalogTable, column: &CatalogColumn) -> String {
    let mut text = format!(
        "{} · {}",
        column.name,
        column.type_name.as_deref().unwrap_or("?")
    );
    if column.primary_key {
        text.push_str(" · 主键");
    } else if column.not_null {
        text.push_str(" · NOT NULL");
    }
    text.push_str(&format!("\n表 {}", table.name));
    if let Some(kind) = table_kind_label(table) {
        text.push('（');
        text.push_str(kind);
        text.push('）');
    }
    if let Some(comment) = &table.comment {
        text.push('：');
        text.push_str(comment);
    }
    if let Some(comment) = &column.comment {
        text.push('\n');
        text.push_str(comment);
    }
    if let Some(default) = &column.default_value {
        text.push_str("\n默认值 ");
        text.push_str(default);
    }
    text
}

fn table_text(table: &CatalogTable) -> String {
    let mut text = format!(
        "{} · {} 列",
        table.name,
        table.columns.len()
    );
    if let Some(kind) = table_kind_label(table) {
        text.push('（');
        text.push_str(kind);
        text.push('）');
    }
    if let Some(comment) = &table.comment {
        text.push('\n');
        text.push_str(comment);
    }
    text
}

fn table_kind_label(table: &CatalogTable) -> Option<&'static str> {
    if table.kind.eq_ignore_ascii_case("view") {
        Some("视图")
    } else if table.kind.is_empty() {
        None
    } else {
        Some("表")
    }
}

fn find_table<'a>(catalog: &'a [CatalogTable], name: &str) -> Option<&'a CatalogTable> {
    catalog
        .iter()
        .find(|table| table.name.eq_ignore_ascii_case(name))
}

/// 光标处的单词及其字节区间。单词由字母、数字、下划线、`$` 与 `.` 组成。
fn word_at(text: &str, offset: u32) -> Option<(u32, u32, String)> {
    let bytes = text.as_bytes();
    let mut start = (offset as usize).min(bytes.len());
    while start > 0 && !text.is_char_boundary(start) {
        start -= 1;
    }
    let mut end = start;
    while start > 0 && is_word_byte(bytes[start - 1]) {
        start -= 1;
    }
    while end < bytes.len() && is_word_byte(bytes[end]) {
        end += 1;
    }
    if start == end {
        return None;
    }
    Some((start as u32, end as u32, text[start..end].to_string()))
}

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$' || byte == b'.'
}

// ---- 跳转到定义 ----

/// 光标处的词指向哪个对象：表 / 视图 / 函数。
fn document_definition(document: &mut Document, offset: u32) -> Option<DefinitionTarget> {
    let text = document.text.clone();
    let (start, _end, word) = word_at(&text, offset)?;
    let parts: Vec<&str> = word.split('.').filter(|part| !part.is_empty()).collect();
    let name = parts.last()?;
    let qualifier = if parts.len() > 1 {
        Some(parts[..parts.len() - 1].join("."))
    } else {
        None
    };
    let namespace = document.namespace.clone();
    let catalog = document.catalog.clone();
    let routines = document.routines.clone();
    let dialect = document.dialect;
    let scope = document
        .parsed()
        .and_then(|parsed| catch_unwind(AssertUnwindSafe(|| parsed.scope_at(start))).ok().flatten());
    let tables = visible_refs(scope.as_ref(), &text, dialect);

    if let Some(qualifier) = qualifier {
        for table in resolve_qualifier(&tables, &qualifier, &catalog, namespace.as_deref()) {
            if table.name.eq_ignore_ascii_case(name) {
                return Some(target_of(table, namespace));
            }
        }
    }
    // 当前语句里用到的表，其次整个目录里的表 / 视图。
    for table in &tables {
        if table.name.eq_ignore_ascii_case(name) {
            if let Some(found) = matching_tables(&catalog, table, namespace.as_deref())
                .into_iter()
                .find(|candidate| candidate.name.eq_ignore_ascii_case(name))
            {
                return Some(target_of(found, namespace));
            }
        }
    }
    for table in &catalog {
        if table.name.eq_ignore_ascii_case(name) {
            return Some(target_of(table, namespace));
        }
    }
    // 函数 / 存储过程。
    for routine in &routines {
        if routine.name.eq_ignore_ascii_case(name) {
            return Some(DefinitionTarget {
                kind: "routine",
                name: routine.name.clone(),
                namespace,
            });
        }
    }
    None
}

fn target_of(table: &CatalogTable, namespace: Option<String>) -> DefinitionTarget {
    DefinitionTarget {
        kind: if table.kind.eq_ignore_ascii_case("view") {
            "view"
        } else {
            "table"
        },
        name: table.name.clone(),
        namespace,
    }
}

// ---- 诊断 ----

fn document_diagnostics(document: &mut Document) -> Vec<TextDiagnostic> {
    let mut out: Vec<TextDiagnostic> = {
        let Some(parsed) = document.parsed() else {
            return Vec::new();
        };
        match catch_unwind(AssertUnwindSafe(|| parsed.diagnostics())).ok() {
            Some(found) => found
                .into_iter()
                .map(|diagnostic| TextDiagnostic {
                    start: diagnostic.start,
                    end: diagnostic.end,
                    message: diagnostic.message,
                })
                .collect(),
            None => Vec::new(),
        }
    };
    out.extend(semantic_diagnostics(document));
    out.sort_by_key(|diagnostic| (diagnostic.start, diagnostic.end));
    out.dedup_by(|left, right| left.start == right.start && left.message == right.message);
    out
}

/// 语义检查（保守版）：只报「别名.列」里列不存在。CTE、子查询别名都可能造成误报，
/// 所以只对能在结构目录里找到的表做检查；目录被截断时整个跳过。
fn semantic_diagnostics(document: &mut Document) -> Vec<TextDiagnostic> {
    if document.catalog_truncated || document.catalog.is_empty() {
        return Vec::new();
    }
    let text = document.text.clone();
    let dialect = document.dialect;
    let tokens: Vec<_> = tokenize(&text, dialect);
    let words: Vec<usize> = tokens
        .iter()
        .enumerate()
        .filter(|(_, token)| {
            matches!(token.kind, TokenKind::Ident | TokenKind::Keyword(_) | TokenKind::QuotedIdent(_))
        })
        .map(|(index, _)| index)
        .collect();

    let namespace = document.namespace.clone();
    let catalog = document.catalog.clone();
    let mut out = Vec::new();
    let mut checks = 0usize;
    for pair in words.windows(2) {
        if checks >= MAX_SEMANTIC_CHECKS {
            break;
        }
        let (left_index, right_index) = (pair[0], pair[1]);
        // 两个词之间必须正好是一个点号。
        if !tokens[left_index + 1..right_index]
            .iter()
            .any(|token| matches!(token.kind, TokenKind::Punct(Punct::Dot)))
        {
            continue;
        }
        if tokens[left_index + 1..right_index]
            .iter()
            .any(|token| !matches!(token.kind, TokenKind::Punct(Punct::Dot) | TokenKind::Whitespace))
        {
            continue;
        }
        let left = token_text(&text, &tokens[left_index]);
        let right = token_text(&text, &tokens[right_index]);
        if left.is_empty() || right.is_empty() {
            continue;
        }
        checks += 1;
        let offset = tokens[left_index].start;
        let scope = document
            .parsed()
            .and_then(|parsed| catch_unwind(AssertUnwindSafe(|| parsed.scope_at(offset))).ok().flatten());
        let dialect = document.dialect;
        let refs = visible_refs(scope.as_ref(), &text, dialect);
        let tables = resolve_qualifier(&refs, &left, &catalog, namespace.as_deref());
        if tables.is_empty() {
            continue;
        }
        let known = tables.iter().any(|table| {
            table
                .columns
                .iter()
                .any(|column| column.name.eq_ignore_ascii_case(&right))
        });
        if !known {
            out.push(TextDiagnostic {
                start: tokens[right_index].start,
                end: tokens[right_index].start + tokens[right_index].len,
                message: format!("表 {} 里没有列 {}", left, right),
            });
        }
    }
    out
}

fn token_text(text: &str, token: &tessera_sqlparse::cst::token::Token) -> String {
    let range = token.range();
    if range.end > text.len() {
        return String::new();
    }
    let raw = &text[range];
    // 带引号的标识符去掉引号与转义。
    match token.kind {
        TokenKind::QuotedIdent(_) => raw
            .trim_matches(|ch| ch == '"' || ch == '`' || ch == '[' || ch == ']')
            .replace("\"\"", "\""),
        _ => raw.to_string(),
    }
}

// ---- 文档符号 ----

const OBJECT_KINDS: &[&str] = &[
    "table",
    "view",
    "materialized view",
    "index",
    "unique index",
    "function",
    "procedure",
    "trigger",
    "event",
    "sequence",
    "schema",
    "database",
    "type",
    "extension",
];

fn document_symbols(text: &str, dialect: Dialect) -> Vec<Symbol> {
    split_statements(text, dialect)
        .into_iter()
        .filter_map(|statement| symbol_of(&statement.sql, statement.start_line, dialect))
        .collect()
}

fn symbol_of(sql: &str, start_line: usize, dialect: Dialect) -> Option<Symbol> {
    // 语句片段可能以空行或注释开头（切分时它们跟着下一条语句）：从第一条真正的
    // token 算起，行号和预览都按它来。
    let first_code = tokenize(sql, dialect)
        .iter()
        .find(|token| !token.is_trivia())
        .map(|token| token.start as usize)
        .unwrap_or(0)
        .min(sql.len());
    let start_line = start_line + sql[..first_code].matches('\n').count();
    let sql = &sql[first_code..];
    let words = word_tokens(sql, dialect);
    let first = words.first()?;
    let action = first.text.to_uppercase();
    let preview = {
        let line = sql.lines().next().unwrap_or_default().trim();
        let mut chars: Vec<char> = line.chars().collect();
        if chars.len() > 80 {
            chars.truncate(77);
            format!("{}...", chars.into_iter().collect::<String>())
        } else {
            line.to_string()
        }
    };
    if action != "CREATE" && action != "ALTER" && action != "DROP" {
        return Some(Symbol {
            action,
            object_kind: String::new(),
            name: String::new(),
            start_line: start_line as u32,
            preview,
        });
    }

    let mut cursor = 1usize;
    if words.get(cursor).map(|word| word.lower.as_str()) == Some("or")
        && words.get(cursor + 1).map(|word| word.lower.as_str()) == Some("replace")
    {
        cursor += 2;
    }
    let mut unique = false;
    if words.get(cursor).map(|word| word.lower.as_str()) == Some("unique") {
        unique = true;
        cursor += 1;
    }
    while matches!(
        words.get(cursor).map(|word| word.lower.as_str()),
        Some("temporary" | "temp" | "unlogged" | "global" | "local")
    ) {
        cursor += 1;
    }
    let mut object_kind = String::new();
    let mut name_index = cursor + 1;
    for candidate in OBJECT_KINDS {
        let parts: Vec<&str> = candidate.split(' ').collect();
        if parts
            .iter()
            .enumerate()
            .all(|(at, part)| words.get(cursor + at).map(|word| word.lower.as_str()) == Some(*part))
        {
            object_kind = (*candidate).to_string();
            name_index = cursor + parts.len();
            break;
        }
    }
    if unique && object_kind == "index" {
        object_kind = String::from("unique index");
    }
    // `IF [NOT] EXISTS` 不是对象名。
    if words.get(name_index).map(|word| word.lower.as_str()) == Some("if") {
        name_index += 1;
        if words.get(name_index).map(|word| word.lower.as_str()) == Some("not") {
            name_index += 1;
        }
        if words.get(name_index).map(|word| word.lower.as_str()) == Some("exists") {
            name_index += 1;
        }
    }
    let name = words
        .get(name_index)
        .map(|word| word.text.clone())
        .unwrap_or_default();
    Some(Symbol {
        action,
        object_kind,
        name,
        start_line: start_line as u32,
        preview,
    })
}

struct WordToken {
    /// 原文（带引号的标识符保留引号，与前端大纲一致）。
    text: String,
    /// 小写形式，用于比较关键字。
    lower: String,
}

fn word_tokens(sql: &str, dialect: Dialect) -> Vec<WordToken> {
    let tokens = tokenize(sql, dialect);
    tokens
        .iter()
        .filter_map(|token| {
            if !matches!(
                token.kind,
                TokenKind::Ident | TokenKind::Keyword(_) | TokenKind::QuotedIdent(_)
            ) {
                return None;
            }
            let range = token.range();
            if range.end > sql.len() {
                return None;
            }
            let text = sql[range.clone()].to_string();
            let lower = text
                .trim_matches(|ch| ch == '"' || ch == '`')
                .to_lowercase();
            Some(WordToken { text, lower })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog() -> Vec<CatalogTable> {
        vec![
            CatalogTable {
                name: String::from("users"),
                kind: String::from("table"),
                comment: Some(String::from("用户")),
                columns: vec![
                    column("id", "integer", true, true, Some("主键")),
                    column("name", "text", true, false, None),
                    column("email", "text", false, false, None),
                ],
            },
            CatalogTable {
                name: String::from("orders"),
                kind: String::from("table"),
                comment: None,
                columns: vec![
                    column("id", "bigint", true, true, None),
                    column("user_id", "integer", true, false, None),
                    column("total", "numeric(10,2)", false, false, None),
                ],
            },
            CatalogTable {
                name: String::from("v_users"),
                kind: String::from("view"),
                comment: None,
                columns: vec![column("id", "integer", false, false, None)],
            },
        ]
    }

    fn column(name: &str, ty: &str, not_null: bool, pk: bool, comment: Option<&str>) -> CatalogColumn {
        CatalogColumn {
            name: name.to_string(),
            type_name: Some(ty.to_string()),
            not_null,
            primary_key: pk,
            comment: comment.map(str::to_string),
            default_value: None,
        }
    }

    fn server_with(sql: &str) -> LanguageServer {
        let mut server = LanguageServer::new();
        server.handle(Request::DidOpen {
            uri: String::from("file://q1.sql"),
            version: 1,
            dialect: String::from("postgres"),
            namespace: Some(String::from("public")),
            text: sql.to_string(),
            catalog: catalog(),
            catalog_truncated: false,
            table_alias_mode: String::from("plain"),
            foreign_keys: Vec::new(),
            routines: Vec::new(),
        });
        server
    }

    fn completion_at(server: &mut LanguageServer, sql: &str, cursor_marker: &str) -> Vec<CompletionItem> {
        let offset = sql.find(cursor_marker).expect("光标标记") as u32;
        match server.handle(Request::Completion {
            uri: String::from("file://q1.sql"),
            offset,
        }) {
            Response::Completion { items } => items,
            other => panic!("应当是补全应答：{other:?}"),
        }
    }

    fn labels(items: &[CompletionItem]) -> Vec<&str> {
        items.iter().map(|item| item.label.as_str()).collect()
    }

    #[test]
    fn initialize_lists_the_supported_capabilities() {
        let mut server = LanguageServer::new();
        match server.handle(Request::Initialize) {
            Response::Initialized { capabilities } => {
                assert_eq!(
                    capabilities,
                    vec!["completion", "hover", "diagnostics", "documentSymbols"]
                );
            }
            other => panic!("应当是初始化应答：{other:?}"),
        }
    }

    #[test]
    fn completion_offers_columns_of_the_visible_table() {
        let sql = "SELECT | FROM users";
        let mut server = server_with(&sql.replace('|', ""));
        let items = completion_at(&mut server, sql, "FROM");
        let columns: Vec<&str> = items
            .iter()
            .filter(|item| item.kind == "column")
            .map(|item| item.label.as_str())
            .collect();
        assert_eq!(columns, vec!["id", "name", "email"]);
        assert_eq!(items[0].kind, "column");
        assert!(items[0].detail.as_deref().unwrap().contains("integer"));
        assert!(items[0].documentation.as_deref().unwrap().contains("用户"));
    }

    #[test]
    fn completion_after_a_qualifier_only_offers_that_tables_columns() {
        let sql = "SELECT u. FROM users u";
        let mut server = server_with(sql);
        // 光标紧跟在点号后面。
        let offset = sql.find("u.").unwrap() as u32 + 2;
        let items = match server.handle(Request::Completion {
            uri: String::from("file://q1.sql"),
            offset,
        }) {
            Response::Completion { items } => items,
            other => panic!("应当是补全应答：{other:?}"),
        };
        assert_eq!(labels(&items), vec!["id", "name", "email"]);
    }

    #[test]
    fn completion_after_a_table_name_qualifier_works_too() {
        let sql = "SELECT users. FROM users";
        let mut server = server_with(sql);
        let offset = sql.find("users.").unwrap() as u32 + 6;
        let items = match server.handle(Request::Completion {
            uri: String::from("file://q1.sql"),
            offset,
        }) {
            Response::Completion { items } => items,
            other => panic!("应当是补全应答：{other:?}"),
        };
        assert_eq!(labels(&items), vec!["id", "name", "email"]);
    }

    #[test]
    fn completion_in_an_nested_subquery_sees_the_inner_table() {
        let sql = "SELECT * FROM users u WHERE EXISTS (SELECT 1 FROM orders o WHERE o.  = 1)";
        let mut server = server_with(sql);
        let offset = sql.find("o.  = 1").unwrap() as u32 + 2;
        let items = match server.handle(Request::Completion {
            uri: String::from("file://q1.sql"),
            offset,
        }) {
            Response::Completion { items } => items,
            other => panic!("应当是补全应答：{other:?}"),
        };
        assert_eq!(labels(&items), vec!["id", "user_id", "total"]);
    }

    #[test]
    fn completion_after_from_offers_tables_and_views() {
        let sql = "SELECT * FROM ";
        let mut server = server_with(sql);
        let offset = sql.len() as u32;
        let items = match server.handle(Request::Completion {
            uri: String::from("file://q1.sql"),
            offset,
        }) {
            Response::Completion { items } => items,
            other => panic!("应当是补全应答：{other:?}"),
        };
        let labels: Vec<&str> = items.iter().map(|item| item.label.as_str()).collect();
        assert_eq!(labels, vec!["orders", "users", "v_users"]);
        assert_eq!(items[2].kind, "view");
    }

    #[test]
    fn hover_shows_the_column_type_and_table() {
        let sql = "SELECT u.id FROM users u";
        let mut server = server_with(sql);
        let offset = sql.find("id FROM").unwrap() as u32;
        match server.handle(Request::Hover {
            uri: String::from("file://q1.sql"),
            offset,
        }) {
            Response::Hover { hover } => {
                let hover = hover.expect("应当有悬停信息");
                assert!(hover.text.contains("integer"), "{}", hover.text);
                assert!(hover.text.contains("主键"), "{}", hover.text);
                assert!(hover.text.contains("users"), "{}", hover.text);
            }
            other => panic!("应当是悬停应答：{other:?}"),
        }
    }

    #[test]
    fn hover_over_a_table_name_shows_the_table() {
        let sql = "SELECT * FROM orders";
        let mut server = server_with(sql);
        let offset = sql.find("orders").unwrap() as u32 + 2;
        match server.handle(Request::Hover {
            uri: String::from("file://q1.sql"),
            offset,
        }) {
            Response::Hover { hover } => {
                let hover = hover.expect("应当有悬停信息");
                assert!(hover.text.contains("orders"), "{}", hover.text);
                assert!(hover.text.contains("3 列"), "{}", hover.text);
            }
            other => panic!("应当是悬停应答：{other:?}"),
        }
    }

    #[test]
    fn diagnostics_report_missing_columns_and_syntax_errors() {
        let sql = "SELECT u.nope FROM users u";
        let mut server = server_with(sql);
        match server.handle(Request::Diagnostics {
            uri: String::from("file://q1.sql"),
        }) {
            Response::Diagnostics { diagnostics } => {
                assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
                assert!(diagnostics[0].message.contains("没有列 nope"));
                let start = sql.find("nope").unwrap() as u32;
                assert_eq!(diagnostics[0].start, start);
            }
            other => panic!("应当是诊断应答：{other:?}"),
        }

        let broken = "SELECT FROM";
        let mut server = server_with(broken);
        match server.handle(Request::Diagnostics {
            uri: String::from("file://q1.sql"),
        }) {
            Response::Diagnostics { diagnostics } => {
                assert!(!diagnostics.is_empty(), "语法错误应当被报出来");
            }
            other => panic!("应当是诊断应答：{other:?}"),
        }
    }

    #[test]
    fn diagnostics_skip_the_missing_table_check_when_the_catalog_is_truncated() {
        let mut server = LanguageServer::new();
        server.handle(Request::DidOpen {
            uri: String::from("file://q1.sql"),
            version: 1,
            dialect: String::from("postgres"),
            namespace: None,
            text: String::from("SELECT u.nope FROM users u"),
            catalog: catalog(),
            catalog_truncated: true,
            table_alias_mode: String::from("plain"),
            foreign_keys: Vec::new(),
            routines: Vec::new(),
        });
        match server.handle(Request::Diagnostics {
            uri: String::from("file://q1.sql"),
        }) {
            Response::Diagnostics { diagnostics } => assert!(diagnostics.is_empty(), "{diagnostics:?}"),
            other => panic!("应当是诊断应答：{other:?}"),
        }
    }

    #[test]
    fn symbols_describe_create_and_plain_statements() {
        let sql = "CREATE TABLE public.users (id integer);\n\n-- 注释\nCREATE UNIQUE INDEX users_pk ON users (id);\nSELECT * FROM users;";
        let symbols = document_symbols(sql, Dialect::Postgres);
        assert_eq!(symbols.len(), 3, "{symbols:?}");
        assert_eq!(
            (symbols[0].action.as_str(), symbols[0].object_kind.as_str(), symbols[0].name.as_str(), symbols[0].start_line),
            ("CREATE", "table", "public", 1)
        );
        assert_eq!(symbols[1].object_kind, "unique index");
        assert_eq!(symbols[1].name, "users_pk");
        assert_eq!(symbols[1].start_line, 4);
        assert_eq!((symbols[2].action.as_str(), symbols[2].object_kind.as_str()), ("SELECT", ""));
        assert!(symbols[2].preview.starts_with("SELECT * FROM users"));
    }

    #[test]
    fn symbols_skip_if_not_exists_for_drop_statements() {
        let symbols = document_symbols("DROP TABLE IF EXISTS orders;", Dialect::Postgres);
        assert_eq!(symbols[0].name, "orders");
    }

    #[test]
    fn documents_are_parsed_once_per_version() {
        let mut server = server_with("SELECT * FROM users");
        let first = match server.handle(Request::Diagnostics {
            uri: String::from("file://q1.sql"),
        }) {
            Response::Diagnostics { diagnostics } => diagnostics,
            other => panic!("{other:?}"),
        };
        // 同一版本再查一次：命中缓存，结果一致。
        let again = match server.handle(Request::Diagnostics {
            uri: String::from("file://q1.sql"),
        }) {
            Response::Diagnostics { diagnostics } => diagnostics,
            other => panic!("{other:?}"),
        };
        assert_eq!(first, again);
        // 改文档之后按新文本解析。
        server.handle(Request::DidChange {
            uri: String::from("file://q1.sql"),
            version: 2,
            text: String::from("SELECT u.nope FROM users u"),
        });
        let changed = match server.handle(Request::Diagnostics {
            uri: String::from("file://q1.sql"),
        }) {
            Response::Diagnostics { diagnostics } => diagnostics,
            other => panic!("{other:?}"),
        };
        assert_eq!(changed.len(), 1);
    }

    #[test]
    fn unknown_documents_report_none() {
        let mut server = LanguageServer::new();
        match server.handle(Request::Completion {
            uri: String::from("file://missing.sql"),
            offset: 0,
        }) {
            Response::None { reason } => assert!(reason.contains("没有打开")),
            other => panic!("应当是「没有结果」：{other:?}"),
        }
    }

    #[test]
    fn table_alias_is_initial_letters() {
        assert_eq!(alias_for("order_items"), "oi");
        assert_eq!(alias_for("users"), "u");
        assert_eq!(alias_for("v_users"), "vu");
    }

    #[test]
    fn table_alias_avoids_conflicts() {
        let identifiers = HashSet::from([String::from("u")]);
        assert_eq!(alias_with_conflicts("u", &identifiers), "u1");
    }

    #[test]
    fn table_insert_text_follows_mode() {
        assert_eq!(
            table_insert_text("users", "plain", "u"),
            Some(String::from("users u"))
        );
        assert_eq!(
            table_insert_text("users", "as", "u"),
            Some(String::from("users AS u"))
        );
        assert_eq!(table_insert_text("users", "none", "u"), None);
    }

    fn server_with_mode(sql: &str, mode: &str) -> LanguageServer {
        let mut server = LanguageServer::new();
        server.handle(Request::DidOpen {
            uri: String::from("file://q1.sql"),
            version: 1,
            dialect: String::from("postgres"),
            namespace: Some(String::from("public")),
            text: sql.to_string(),
            catalog: catalog(),
            catalog_truncated: false,
            table_alias_mode: String::from(mode),
            foreign_keys: Vec::new(),
            routines: Vec::new(),
        });
        server
    }

    fn foreign_keys() -> Vec<CatalogForeignKey> {
        vec![CatalogForeignKey {
            table: String::from("orders"),
            columns: vec![String::from("user_id")],
            ref_table: String::from("users"),
            ref_columns: vec![String::from("id")],
        }]
    }

    fn server_with_fks(sql: &str, fks: Vec<CatalogForeignKey>) -> LanguageServer {
        let mut server = LanguageServer::new();
        server.handle(Request::DidOpen {
            uri: String::from("file://q1.sql"),
            version: 1,
            dialect: String::from("postgres"),
            namespace: Some(String::from("public")),
            text: sql.to_string(),
            catalog: catalog(),
            catalog_truncated: false,
            table_alias_mode: String::from("plain"),
            foreign_keys: fks,
            routines: vec![CatalogRoutine {
                name: String::from("my_func"),
                kind: String::from("function"),
                arguments: String::from("a integer"),
                return_type: Some(String::from("integer")),
            }],
        });
        server
    }

    #[test]
    fn completion_inserts_table_alias() {
        let mut server = server_with("SELECT * FROM |");
        let items = completion_at(&mut server, "SELECT * FROM |", "|");
        let users = items
            .iter()
            .find(|item| item.label == "users")
            .expect("users 候选");
        assert_eq!(users.insert_text.as_deref(), Some("users u"));
    }

    #[test]
    fn completion_uses_alias_mode_from_did_open() {
        let mut server = server_with_mode("SELECT * FROM |", "as");
        let items = completion_at(&mut server, "SELECT * FROM |", "|");
        let users = items
            .iter()
            .find(|item| item.label == "users")
            .expect("users 候选");
        assert_eq!(users.insert_text.as_deref(), Some("users AS u"));
    }

    #[test]
    fn completion_avoids_alias_conflicts_in_statement() {
        let mut server = server_with("SELECT u.id FROM |");
        let items = completion_at(&mut server, "SELECT u.id FROM |", "|");
        let users = items
            .iter()
            .find(|item| item.label == "users")
            .expect("users 候选");
        assert_eq!(users.insert_text.as_deref(), Some("users u1"));
    }

    #[test]
    fn aliases_are_offered_in_expressions() {
        let sql = "SELECT | FROM users u";
        let mut server = server_with(&sql.replace('|', ""));
        let items = completion_at(&mut server, sql, "FROM");
        let alias = items
            .iter()
            .find(|item| item.kind == "alias")
            .expect("别名候选");
        assert_eq!(alias.label, "u");
    }

    #[test]
    fn join_position_only_offers_related_tables() {
        let mut server = server_with_fks("SELECT * FROM orders JOIN |", foreign_keys());
        let items = completion_at(&mut server, "SELECT * FROM orders JOIN |", "|");
        let names = labels(&items);
        assert!(names.contains(&"users"), "{names:?}");
        assert!(!names.contains(&"v_users"), "无关视图不应出现：{names:?}");
        let users = items.iter().find(|item| item.label == "users").unwrap();
        assert!(users.insert_text.as_deref().unwrap().ends_with(" ON"));
    }

    #[test]
    fn on_position_offers_join_condition_first() {
        let mut server = server_with_fks(
            "SELECT * FROM orders o JOIN users u ON |",
            foreign_keys(),
        );
        let items = completion_at(
            &mut server,
            "SELECT * FROM orders o JOIN users u ON |",
            "|",
        );
        assert_eq!(items[0].kind, "join");
        assert_eq!(items[0].label, "o.user_id = u.id");
    }

    #[test]
    fn keywords_follow_the_clause() {
        let mut server = server_with("SELECT ");
        let items = completion_at(&mut server, "SELECT |", "|");
        let names = labels(&items);
        assert!(names.contains(&"FROM"), "{names:?}");
        assert!(!names.contains(&"CREATE"), "{names:?}");

        let mut server = server_with("SELECT * FROM users ");
        let items = completion_at(&mut server, "SELECT * FROM users |", "|");
        let names = labels(&items);
        assert!(names.contains(&"WHERE"), "{names:?}");

        let mut server = server_with("UPDATE users ");
        let items = completion_at(&mut server, "UPDATE users |", "|");
        let names = labels(&items);
        assert!(names.contains(&"SET"), "{names:?}");

        let mut server = server_with("INSERT ");
        let items = completion_at(&mut server, "INSERT |", "|");
        let names = labels(&items);
        assert!(names.contains(&"INTO"), "{names:?}");
    }

    #[test]
    fn functions_are_offered_with_parentheses() {
        let mut server = server_with_fks("SELECT UP", Vec::new());
        let items = completion_at(&mut server, "SELECT UP|", "|");
        let upper = items
            .iter()
            .find(|item| item.label == "UPPER")
            .expect("UPPER 候选");
        assert_eq!(upper.insert_text.as_deref(), Some("UPPER()"));
        assert!(items.iter().any(|item| item.label == "my_func"));
    }

    #[test]
    fn definition_resolves_table_and_routine() {
        let mut server = server_with_fks("SELECT * FROM users", Vec::new());
        let offset = "SELECT * FROM users".find("users").unwrap() as u32 + 1;
        match server.handle(Request::Definition {
            uri: String::from("file://q1.sql"),
            offset,
        }) {
            Response::Definition { target } => {
                let target = target.expect("应命中 users");
                assert_eq!((target.kind, target.name.as_str()), ("table", "users"));
            }
            other => panic!("应当是定义应答：{other:?}"),
        }

        let mut server = server_with_fks("SELECT my_func(1)", Vec::new());
        let offset = "SELECT my_func(1)".find("my_func").unwrap() as u32 + 1;
        match server.handle(Request::Definition {
            uri: String::from("file://q1.sql"),
            offset,
        }) {
            Response::Definition { target } => {
                let target = target.expect("应命中函数");
                assert_eq!((target.kind, target.name.as_str()), ("routine", "my_func"));
            }
            other => panic!("应当是定义应答：{other:?}"),
        }
    }
}

#[cfg(test)]
mod probe_tests {
    use super::*;

    #[test]
    fn probe_scope() {
        let sql = "SELECT u. FROM users u";
        let parsed = parse(sql, Dialect::Postgres);
        let offset = sql.find("u.").unwrap() as u32 + 2;
        let scope = parsed.scope_at(offset);
        println!("offset={offset} scope={scope:?}");
        println!("qualifier={:?}", parsed.qualifier_before(offset));
        println!("diagnostics={:?}", parsed.diagnostics().len());
    }
}

