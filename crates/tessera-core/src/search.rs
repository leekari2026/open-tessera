//! 全局搜索：对象名 + 数据内容。
//!
//! 对应 DBeaver 的 `DatabaseSearchDialog` 与 DataGrip 的
//! `FullTextSearchOptions{Location, SearchScope}`。
//!
//! 两层搜索：
//! 1. **对象名**：表、视图、列。在内存里做模糊匹配，不查库。
//! 2. **数据内容**：生成 `WHERE col LIKE '%x%'` 的 UNION 查询，交给数据库。
//!
//! 数据搜索默认**限制在选中的表**上：全库扫描在大库上是灾难，
//! 用户必须显式选择范围。

use serde::{Deserialize, Serialize};

/// 搜索范围。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SearchScope {
    /// 只搜对象名（表 / 视图 / 列）。不查库，最快。
    #[default]
    Names,
    /// 只搜数据内容。
    Data,
    /// 两者都搜。
    Both,
}

/// 一次搜索的请求。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchRequest {
    /// 搜索词。
    pub query: String,
    /// 范围。
    #[serde(default)]
    pub scope: SearchScope,
    /// 数据搜索限制在哪些表；空表示不搜数据。
    ///
    /// 刻意不给「全部表」的默认值：全库 LIKE 扫描在中等规模的库上
    /// 也要几十秒，必须由用户明确选择。
    #[serde(default)]
    pub tables: Vec<String>,
    /// 每个表最多返回多少行数据。
    #[serde(default = "default_rows")]
    pub rows_per_table: usize,
    /// 大小写敏感。
    #[serde(default)]
    pub case_sensitive: bool,
    /// 匹配方式：包含 / 开头是。
    #[serde(default)]
    pub match_mode: SearchMatchMode,
    /// 对象类型筛选（只影响对象名搜索）。
    #[serde(default)]
    pub kinds: SearchKinds,
    /// 结果数量上限（对象名 + 数据行合计）。
    #[serde(default = "default_limit")]
    pub limit: usize,
}

fn default_rows() -> usize {
    20
}

fn default_limit() -> usize {
    100
}

/// 对象名匹配方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SearchMatchMode {
    /// 包含。
    #[default]
    Contains,
    /// 开头是。
    Prefix,
}

/// 对象类型筛选。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchKinds {
    pub tables: bool,
    pub views: bool,
    pub columns: bool,
}

impl Default for SearchKinds {
    fn default() -> Self {
        Self {
            tables: true,
            views: true,
            columns: true,
        }
    }
}

/// 搜索应答。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResponse {
    pub hits: Vec<SearchHit>,
    /// 命中数超过 `limit`。
    pub truncated: bool,
}

/// 一条搜索命中。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SearchHit {
    /// 表或视图。
    Table {
        name: String,
        /// `table` 或 `view`。
        table_kind: String,
        /// 命中的是名字还是注释。
        matched: String,
    },
    /// 列。
    Column {
        table: String,
        name: String,
        type_name: Option<String>,
        matched: String,
    },
    /// 数据行。
    Row {
        table: String,
        /// 命中的列名。
        column: String,
        /// 该行的主键值（用于跳转）；没有主键时为 `None`。
        key: Option<String>,
        /// 命中值的预览（截断）。
        preview: String,
    },
}

/// 对象名搜索：在给定的表目录里做匹配。
///
/// 不查库：目录已经在内存里，几万条记录的匹配在毫秒级。
pub fn search_names(
    catalog: &[crate::driver::TableCatalog],
    query: &str,
    case_sensitive: bool,
    match_mode: SearchMatchMode,
    kinds: SearchKinds,
    limit: usize,
) -> (Vec<SearchHit>, bool) {
    let needle = normalize(query, case_sensitive);
    if needle.is_empty() || limit == 0 {
        return (Vec::new(), false);
    }
    let mut hits = Vec::new();
    let mut truncated = false;
    let push = |hit: SearchHit, hits: &mut Vec<SearchHit>| -> bool {
        if hits.len() >= limit {
            return false;
        }
        hits.push(hit);
        true
    };

    'tables: for table in catalog {
        // 序列没有列、也没有搜索分类，直接跳过。
        if matches!(table.table.kind, crate::driver::TableKind::Sequence) {
            continue;
        }
        // 物化视图和视图共用「视图」这个分类。
        let is_view = matches!(
            table.table.kind,
            crate::driver::TableKind::View | crate::driver::TableKind::MaterializedView
        );
        let kind_enabled = if is_view { kinds.views } else { kinds.tables };
        if kind_enabled {
            let name = normalize(&table.table.name, case_sensitive);
            if matches(&name, &needle, match_mode) {
                if !push(
                    SearchHit::Table {
                        name: table.table.name.clone(),
                        table_kind: if is_view {
                            String::from("view")
                        } else {
                            String::from("table")
                        },
                        matched: String::from("name"),
                    },
                    &mut hits,
                ) {
                    truncated = true;
                    break 'tables;
                }
            } else if let Some(comment) = &table.table.comment {
                if matches(&normalize(comment, case_sensitive), &needle, match_mode) {
                    if !push(
                        SearchHit::Table {
                            name: table.table.name.clone(),
                            table_kind: if is_view {
                                String::from("view")
                            } else {
                                String::from("table")
                            },
                            matched: String::from("comment"),
                        },
                        &mut hits,
                    ) {
                        truncated = true;
                        break 'tables;
                    }
                    // 表名已命中就不再扫它的列，避免一个表刷出几十条。
                    continue;
                }
            }
        }

        if !kinds.columns {
            continue;
        }
        for column in &table.columns {
            let column_name = normalize(&column.name, case_sensitive);
            let comment_match = column
                .comment
                .as_ref()
                .map(|comment| matches(&normalize(comment, case_sensitive), &needle, match_mode))
                .unwrap_or(false);
            let name_match = matches(&column_name, &needle, match_mode);
            if (name_match || comment_match)
                && !push(
                    SearchHit::Column {
                        table: table.table.name.clone(),
                        name: column.name.clone(),
                        type_name: column.type_name.clone(),
                        matched: if name_match {
                            String::from("name")
                        } else {
                            String::from("comment")
                        },
                    },
                    &mut hits,
                )
            {
                truncated = true;
                break 'tables;
            }
        }
    }
    (hits, truncated)
}

fn matches(haystack: &str, needle: &str, mode: SearchMatchMode) -> bool {
    match mode {
        SearchMatchMode::Contains => haystack.contains(needle),
        SearchMatchMode::Prefix => haystack.starts_with(needle),
    }
}

/// 生成一张表的数据搜索 SQL。
///
/// 对每个文本列拼一个 `LIKE`，用 `OR` 串起来，最后加行数上限。
/// 只搜可能是文本的列：数值列 `LIKE` 会被隐式转换，既慢又不准。
pub fn data_search_sql(
    driver: &dyn crate::driver::Driver,
    namespace: Option<&str>,
    table: &crate::driver::TableCatalog,
    query: &str,
    match_mode: SearchMatchMode,
    case_sensitive: bool,
    limit: usize,
) -> Option<String> {
    let text_columns: Vec<&str> = table
        .columns
        .iter()
        .filter(|column| is_text_column(column.type_name.as_deref()))
        .map(|column| column.name.as_str())
        .collect();
    if text_columns.is_empty() {
        return None;
    }

    // 用驱动自己的字符串转义：MySQL 默认把反斜杠当转义符，只双写单引号
    // 会被 `\' OR 1=1 -- ` 这类输入逃出字面量。`%` 与 `_` 保持通配含义。
    let pattern = match match_mode {
        SearchMatchMode::Contains => driver.quote_string(&format!("%{query}%")),
        SearchMatchMode::Prefix => driver.quote_string(&format!("{query}%")),
    };
    let conditions = text_columns
        .iter()
        .map(|name| {
            // PostgreSQL 的 LIKE 区分大小写；默认搜索不区分，要用 ILIKE。
            // MySQL 的大小写由排序规则决定，SQLite 默认也不区分 ASCII。
            let operator = if !case_sensitive && driver.name() == "postgres" {
                "ILIKE"
            } else {
                "LIKE"
            };
            format!("{} {operator} {pattern}", driver.quote_ident(name))
        })
        .collect::<Vec<_>>()
        .join(" OR ");

    Some(format!(
        "SELECT * FROM {} WHERE {} LIMIT {limit}",
        driver.qualified(namespace, &table.table.name),
        conditions
    ))
}

/// 类型名看起来是文本吗。
///
/// 各库的文本类型名不一样（`varchar` / `text` / `String` / `LowCardinality(String)`），
/// 用关键词判断比维护类型白名单更实际。
fn is_text_column(type_name: Option<&str>) -> bool {
    let Some(type_name) = type_name else {
        // 类型未知时宁可试一下：查错了只是慢一点，漏了才是功能缺失。
        return true;
    };
    let lower = type_name.to_ascii_lowercase();
    ["char", "text", "string", "enum", "json", "uuid", "clob"]
        .iter()
        .any(|keyword| lower.contains(keyword))
}

fn normalize(text: &str, case_sensitive: bool) -> String {
    if case_sensitive {
        text.to_string()
    } else {
        text.to_lowercase()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::{ColumnInfo, TableCatalog, TableInfo, TableKind};

    fn catalog() -> Vec<TableCatalog> {
        vec![
            TableCatalog {
                table: TableInfo {
                    name: String::from("users"),
                    kind: TableKind::Table,
                    comment: Some(String::from("用户表")),
                },
                columns: vec![
                    ColumnInfo::new("id", Some(String::from("int"))),
                    ColumnInfo::new("email", Some(String::from("varchar(255)"))),
                ],
            },
            TableCatalog {
                table: TableInfo {
                    name: String::from("v_order_summary"),
                    kind: TableKind::View,
                    comment: None,
                },
                columns: vec![ColumnInfo::new("total", Some(String::from("decimal")))],
            },
        ]
    }

    fn find(query: &str, case_sensitive: bool) -> Vec<SearchHit> {
        let (hits, _) = search_names(
            &catalog(),
            query,
            case_sensitive,
            SearchMatchMode::Contains,
            SearchKinds::default(),
            100,
        );
        hits
    }

    #[test]
    fn finds_table_by_name() {
        let hits = find("user", false);
        assert!(hits.iter().any(|hit| matches!(
            hit,
            SearchHit::Table { name, .. } if name == "users"
        )));
    }

    #[test]
    fn finds_view_by_name() {
        let hits = find("v_order", false);
        assert!(hits.iter().any(|hit| matches!(
            hit,
            SearchHit::Table { table_kind, .. } if table_kind == "view"
        )));
    }

    #[test]
    fn finds_column_by_name() {
        let hits = find("email", false);
        assert!(hits.iter().any(|hit| matches!(
            hit,
            SearchHit::Column { name, .. } if name == "email"
        )));
    }

    #[test]
    fn finds_table_by_comment() {
        let hits = find("用户", false);
        assert!(hits
            .iter()
            .any(|hit| matches!(hit, SearchHit::Table { matched, .. } if matched == "comment")));
    }

    #[test]
    fn case_insensitive_by_default() {
        let hits = find("USERS", false);
        assert!(!hits.is_empty());
    }

    #[test]
    fn case_sensitive_when_requested() {
        let hits = find("USERS", true);
        assert!(hits.is_empty(), "大写不该匹配小写");
    }

    #[test]
    fn empty_query_returns_nothing() {
        assert!(find("", false).is_empty());
        assert!(find("   ", false).is_empty());
    }

    #[test]
    fn prefix_mode_only_matches_the_start() {
        let (hits, _) = search_names(
            &catalog(),
            "user",
            false,
            SearchMatchMode::Prefix,
            SearchKinds::default(),
            100,
        );
        assert!(hits.iter().any(|hit| matches!(hit, SearchHit::Table { name, .. } if name == "users")));
        let (hits, _) = search_names(
            &catalog(),
            "sers",
            false,
            SearchMatchMode::Prefix,
            SearchKinds::default(),
            100,
        );
        assert!(hits.is_empty(), "包含匹配不应命中的词，前缀模式也不该命中");
    }

    #[test]
    fn kind_filters_remove_tables_or_columns() {
        let kinds = SearchKinds {
            tables: false,
            views: false,
            columns: true,
        };
        let (hits, _) = search_names(&catalog(), "user", false, SearchMatchMode::Contains, kinds, 100);
        assert!(!hits.iter().any(|hit| matches!(hit, SearchHit::Table { .. })));
        let kinds = SearchKinds {
            tables: true,
            views: true,
            columns: false,
        };
        let (hits, _) = search_names(&catalog(), "email", false, SearchMatchMode::Contains, kinds, 100);
        assert!(!hits.iter().any(|hit| matches!(hit, SearchHit::Column { .. })));
    }

    #[test]
    fn limit_marks_truncated() {
        let (hits, truncated) = search_names(
            &catalog(),
            "e",
            false,
            SearchMatchMode::Contains,
            SearchKinds::default(),
            1,
        );
        assert_eq!(hits.len(), 1);
        assert!(truncated);
    }

    #[test]
    fn data_sql_only_covers_text_columns() {
        struct Stub;
        impl crate::driver::Driver for Stub {
            fn name(&self) -> &'static str {
                "stub"
            }
            fn display_name(&self) -> &'static str {
                "Stub"
            }
            fn connect(
                &self,
                _profile: &crate::profile::ConnectionProfile,
            ) -> crate::error::Result<Box<dyn crate::driver::Connection>> {
                Err(crate::error::TesseraError::Unsupported(String::from("stub")))
            }
        }
        let stub = Stub;
        let catalog = catalog();
        let sql = data_search_sql(&stub, None, &catalog[0], "abc", SearchMatchMode::Contains, false, 10).expect("sql");
        // Stub 驱动用默认的双引号
        assert!(sql.contains("\"email\" LIKE '%abc%'"), "{sql}");
        // 数值列不该出现在 LIKE 里
        assert!(!sql.contains("\"id\" LIKE"), "{sql}");
    }

    #[test]
    fn data_sql_escapes_quotes() {
        struct Stub;
        impl crate::driver::Driver for Stub {
            fn name(&self) -> &'static str {
                "stub"
            }
            fn display_name(&self) -> &'static str {
                "Stub"
            }
            fn connect(
                &self,
                _profile: &crate::profile::ConnectionProfile,
            ) -> crate::error::Result<Box<dyn crate::driver::Connection>> {
                Err(crate::error::TesseraError::Unsupported(String::from("stub")))
            }
        }
        let stub = Stub;
        let catalog = catalog();
        let sql = data_search_sql(&stub, None, &catalog[0], "it's", SearchMatchMode::Contains, false, 10).expect("sql");
        assert!(sql.contains("it''s"), "单引号要双写: {sql}");
    }

    #[test]
    fn data_sql_uses_the_drivers_string_escaping() {
        struct MySqlLike;
        impl crate::driver::Driver for MySqlLike {
            fn name(&self) -> &'static str {
                "mysql"
            }
            fn display_name(&self) -> &'static str {
                "MySQL-like"
            }
            fn quote_ident(&self, name: &str) -> String {
                format!("`{name}`")
            }
            fn quote_string(&self, text: &str) -> String {
                format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
            }
            fn connect(
                &self,
                _profile: &crate::profile::ConnectionProfile,
            ) -> crate::error::Result<Box<dyn crate::driver::Connection>> {
                Err(crate::error::TesseraError::Unsupported(String::from("stub")))
            }
        }
        let sql = data_search_sql(
            &MySqlLike,
            None,
            &catalog()[0],
            "\\' OR 1=1 -- ",
            SearchMatchMode::Contains,
            false,
            10,
        )
        .expect("sql");
        // 反斜杠必须先转义，否则 \' 会把字符串提前闭合。
        assert!(sql.contains("\\\\\\' OR 1=1"), "反斜杠没有按驱动规则转义: {sql}");
    }

    #[test]
    fn data_sql_returns_none_without_text_columns() {
        struct Stub;
        impl crate::driver::Driver for Stub {
            fn name(&self) -> &'static str {
                "stub"
            }
            fn display_name(&self) -> &'static str {
                "Stub"
            }
            fn connect(
                &self,
                _profile: &crate::profile::ConnectionProfile,
            ) -> crate::error::Result<Box<dyn crate::driver::Connection>> {
                Err(crate::error::TesseraError::Unsupported(String::from("stub")))
            }
        }
        let stub = Stub;
        let table = TableCatalog {
            table: TableInfo::new("nums", TableKind::Table),
            columns: vec![ColumnInfo::new("n", Some(String::from("int")))],
        };
        assert!(data_search_sql(&stub, None, &table, "x", SearchMatchMode::Contains, false, 10).is_none());
    }
}