//! Schema 上下文：把表目录渲染成 DDL 文本，并按 token 预算裁剪。
//!
//! 对应 DBeaver 的 `AISchemaGeneratorImpl`（生成 DDL）与
//! `AIDatabaseSnapshotService`（token 预算内裁剪）。两点取舍：
//!
//! - **用 DDL 而不是 JSON**：模型对 `CREATE TABLE` 的方言理解远好于自定义
//!   结构，而且列类型、主键、注释能一次说清。
//! - **预算按字符估算而不是真 tokenizer**：接的是任意 OpenAI 兼容端点，
//!   没有统一的 tokenizer；中文按 1 字 ≈ 1 token、ASCII 按 4 字符 ≈ 1 token
//!   估算，偏保守即可。

use tessera_core::{ColumnInfo, TableCatalog, TableKind};

/// 估算一段文本的 token 数。
///
/// 不追求精确：目的是「别把上下文撑爆」，宁可高估。CJK 字符按 1 token/字，
/// 其余按 4 字符/token，与主流 BPE 对中英混排的经验值接近。
pub fn estimate_tokens(text: &str) -> usize {
    let mut cjk = 0usize;
    let mut other = 0usize;
    for ch in text.chars() {
        if is_cjk(ch) {
            cjk += 1;
        } else {
            other += 1;
        }
    }
    cjk + other.div_ceil(4)
}

fn is_cjk(ch: char) -> bool {
    matches!(ch as u32,
        0x3040..=0x30FF      // 日文假名
        | 0x3400..=0x4DBF    // 扩展 A
        | 0x4E00..=0x9FFF    // 基本汉字
        | 0xF900..=0xFAFF    // 兼容汉字
        | 0xAC00..=0xD7AF    // 韩文
        | 0xFF00..=0xFFEF    // 全角标点
    )
}

/// 渲染上下文时的选项。
#[derive(Debug, Clone, Copy)]
pub struct ContextOptions {
    /// 是否带表/列注释。
    pub send_comments: bool,
    /// token 预算。
    pub token_budget: usize,
    /// 生成 SQL 的方言名，写进注释头让模型知道该用哪套语法。
    pub dialect: &'static str,
}

impl Default for ContextOptions {
    fn default() -> Self {
        Self {
            send_comments: true,
            token_budget: 6000,
            dialect: "Standard SQL",
        }
    }
}

/// 渲染结果。`truncated` 为 true 时说明有表因为预算被丢掉，
/// 提示词里要明确告诉模型「上下文不完整，缺的表可以用工具查」。
#[derive(Debug, Clone, Default)]
pub struct RenderedContext {
    pub text: String,
    /// 实际带上的表数。
    pub included: usize,
    /// 因为预算被丢掉的数量。
    pub omitted: usize,
}

impl RenderedContext {
    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty()
    }
}

/// 按预算渲染 schema 上下文。
///
/// `preferred` 里的表优先（通常是当前 SQL 里已经出现的表），
/// 其余按目录顺序补——用户问「所有订单」时，至少先给订单表。
pub fn render_context(
    catalog: &[TableCatalog],
    namespace: Option<&str>,
    preferred: &[String],
    options: ContextOptions,
) -> RenderedContext {
    if catalog.is_empty() {
        return RenderedContext::default();
    }

    let mut ordered: Vec<&TableCatalog> = Vec::with_capacity(catalog.len());
    for name in preferred {
        if let Some(found) = catalog.iter().find(|entry| entry.table.name == *name) {
            if !ordered.iter().any(|item| item.table.name == found.table.name) {
                ordered.push(found);
            }
        }
    }
    for entry in catalog {
        if !ordered.iter().any(|item| item.table.name == entry.table.name) {
            ordered.push(entry);
        }
    }

    let header = match namespace {
        Some(ns) if !ns.is_empty() => {
            format!("-- Schema context ({})\n", ns)
        }
        _ => String::from("-- Schema context\n"),
    };
    let mut text = header;
    let mut tokens = estimate_tokens(&text);
    let mut included = 0usize;
    let mut omitted = 0usize;

    for entry in ordered {
        let ddl = render_table(entry, options.send_comments);
        let cost = estimate_tokens(&ddl);
        if tokens + cost > options.token_budget && included > 0 {
            omitted += 1;
            continue;
        }
        text.push_str(&ddl);
        text.push('\n');
        tokens += cost;
        included += 1;
    }

    RenderedContext {
        text: text.trim_end().to_string(),
        included,
        omitted,
    }
}

/// 单表渲染成 `CREATE TABLE` 形式，与 DBeaver 的 custom DDL 一致。
fn render_table(entry: &TableCatalog, send_comments: bool) -> String {
    let mut out = String::new();
    let keyword = match entry.table.kind {
        TableKind::View => "CREATE VIEW",
        TableKind::MaterializedView => "CREATE MATERIALIZED VIEW",
        TableKind::Sequence => "CREATE SEQUENCE",
        TableKind::Table => "CREATE TABLE",
    };
    if send_comments {
        if let Some(comment) = entry.table.comment.as_deref() {
            let trimmed = comment.trim();
            if !trimmed.is_empty() {
                out.push_str(&format!("-- {trimmed}\n"));
            }
        }
    }
    out.push_str(&format!("{keyword} {} (", entry.table.name));

    let mut parts: Vec<String> = Vec::with_capacity(entry.columns.len() + 1);
    for column in &entry.columns {
        parts.push(render_column(column, send_comments));
    }
    let keys: Vec<&str> = entry
        .columns
        .iter()
        .filter(|column| column.primary_key)
        .map(|column| column.name.as_str())
        .collect();
    if !keys.is_empty() {
        parts.push(format!("PRIMARY KEY ({})", keys.join(", ")));
    }
    out.push_str(&parts.join(", "));
    out.push_str(");");
    out
}

fn render_column(column: &ColumnInfo, send_comments: bool) -> String {
    let mut out = column.name.clone();
    if let Some(type_name) = column.type_name.as_deref() {
        if !type_name.trim().is_empty() {
            out.push(' ');
            out.push_str(type_name);
        }
    }
    if column.not_null && !column.primary_key {
        out.push_str(" NOT NULL");
    }
    if send_comments {
        if let Some(comment) = column.comment.as_deref() {
            let trimmed = comment.trim();
            if !trimmed.is_empty() {
                // 注释里换行会把 DDL 拆断，压成一行。
                out.push_str(&format!(" -- {}", trimmed.replace(['\r', '\n'], " ")));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use tessera_core::{TableInfo, TableKind};

    fn column(name: &str, type_name: &str, primary_key: bool) -> ColumnInfo {
        let mut column = ColumnInfo::new(name, Some(type_name.to_string()));
        column.primary_key = primary_key;
        column
    }

    fn table(name: &str, columns: Vec<ColumnInfo>) -> TableCatalog {
        TableCatalog {
            table: TableInfo::new(name, TableKind::Table),
            columns,
        }
    }

    #[test]
    fn renders_create_table_with_primary_key() {
        let catalog = vec![table(
            "users",
            vec![
                column("id", "INTEGER", true),
                column("email", "TEXT", false),
            ],
        )];
        let rendered = render_context(&catalog, None, &[], ContextOptions::default());
        assert!(rendered.text.contains("CREATE TABLE users ("));
        assert!(rendered.text.contains("id INTEGER"));
        assert!(rendered.text.contains("PRIMARY KEY (id)"));
        assert_eq!(rendered.included, 1);
        assert_eq!(rendered.omitted, 0);
    }

    #[test]
    fn preferred_tables_come_first() {
        let catalog = vec![
            table("a", vec![column("id", "INT", true)]),
            table("b", vec![column("id", "INT", true)]),
            table("c", vec![column("id", "INT", true)]),
        ];
        let rendered = render_context(
            &catalog,
            None,
            &[String::from("c")],
            ContextOptions {
                token_budget: 10_000,
                ..ContextOptions::default()
            },
        );
        let c_at = rendered.text.find("CREATE TABLE c").unwrap();
        let a_at = rendered.text.find("CREATE TABLE a").unwrap();
        assert!(c_at < a_at);
    }

    #[test]
    fn budget_drops_tables_and_reports_omitted() {
        let catalog: Vec<TableCatalog> = (0..50)
            .map(|index| {
                table(
                    &format!("table_{index}"),
                    vec![column("id", "INTEGER", true), column("name", "TEXT", false)],
                )
            })
            .collect();
        let rendered = render_context(
            &catalog,
            None,
            &[],
            ContextOptions {
                token_budget: 100,
                ..ContextOptions::default()
            },
        );
        assert!(rendered.omitted > 0);
        assert!(rendered.included > 0);
        assert!(estimate_tokens(&rendered.text) <= 200);
    }

    #[test]
    fn comments_are_omitted_when_disabled() {
        let mut entry = table("t", vec![column("id", "INT", true)]);
        entry.table.comment = Some(String::from("订单表"));
        let with = render_context(
            &[entry.clone()],
            None,
            &[],
            ContextOptions {
                send_comments: true,
                ..ContextOptions::default()
            },
        );
        let without = render_context(
            &[entry],
            None,
            &[],
            ContextOptions {
                send_comments: false,
                ..ContextOptions::default()
            },
        );
        assert!(with.text.contains("订单表"));
        assert!(!without.text.contains("订单表"));
    }

    #[test]
    fn cjk_costs_more_than_ascii_per_char() {
        assert!(estimate_tokens("订单表") > estimate_tokens("abc"));
        assert_eq!(estimate_tokens(""), 0);
    }
}
