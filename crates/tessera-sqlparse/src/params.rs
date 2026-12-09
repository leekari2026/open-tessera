//! 参数查询：从 SQL 里提取 `:name` 占位符，按方言识别 `@name` / `$1`，按用户输入替换。
//!
//! 对应 DBeaver 的 `SQLQueryParametersProvider`（`:name` 绑定对话框）。
//!
//! 关键约束：**只替换代码里的占位符**，字符串和注释里的不算。
//! `SELECT ':not_a_param'` 不该被当成参数。

use crate::cst::token::{TokenKind, Token};
use crate::dialect::Dialect;

/// 一个参数占位符。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parameter {
    /// 名字（不含前缀）。
    pub name: String,
    /// 前缀样式。
    pub style: ParameterStyle,
    /// 在原文中的字节起点（含前缀）。
    pub start: u32,
    /// 字节终点（不含）。
    pub end: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParameterStyle {
    /// `:name`（标准 / Oracle / DBeaver 默认）。
    Colon,
    /// `@name`（T-SQL / MySQL 用户变量）。
    At,
    /// `$1`（PostgreSQL 位置参数）。
    Dollar,
}

impl ParameterStyle {
    /// 前缀字符。
    pub fn prefix(self) -> char {
        match self {
            Self::Colon => ':',
            Self::At => '@',
            Self::Dollar => '$',
        }
    }
}

/// 某种方言下哪些前缀算参数。
///
/// 规则放在这里而不是散在调用点：`@name` 在 MySQL / PostgreSQL 里是
/// 用户变量，不是参数；`$1` 是 PostgreSQL 的位置参数写法。目前没有
/// SQL Server 驱动，所以 `@` 实际不会被当作参数。
fn accepts(dialect: Dialect, style: ParameterStyle) -> bool {
    match style {
        ParameterStyle::Colon => true,
        ParameterStyle::At => dialect == Dialect::MsSql,
        ParameterStyle::Dollar => dialect == Dialect::Postgres,
    }
}

/// 提取 SQL 里的全部参数占位符。
///
/// 只看 `TokenKind::Variable`，字符串与注释在分词阶段就已经是别的类型，
/// 天然被排除。
pub fn extract(text: &str, tokens: &[Token], dialect: Dialect) -> Vec<Parameter> {
    let mut out: Vec<Parameter> = Vec::new();
    for token in tokens {
        if token.kind != TokenKind::Variable {
            continue;
        }
        // 用 `get` 而不是直接下标：`tokens` 和 `text` 是分开传进来的，
        // 万一不是同一次分词的结果（例如文本改过、token 是缓存的），
        // 下标可能越界或落在多字节字符中间，直接切会 panic。
        let Some(raw) = text.get(token.range()) else {
            continue;
        };
        let Some(first) = raw.chars().next() else {
            continue;
        };
        let style = match first {
            ':' => ParameterStyle::Colon,
            // `@@version` 这类系统变量不是参数。
            '@' if raw.starts_with("@@") => continue,
            '@' => ParameterStyle::At,
            '$' => ParameterStyle::Dollar,
            _ => continue,
        };
        if !accepts(dialect, style) {
            continue;
        }
        let name = raw[first.len_utf8()..].to_string();
        // 空名字（单个 `:`）不是参数。
        if name.is_empty() {
            continue;
        }
        out.push(Parameter {
            name,
            style,
            start: token.start,
            end: token.end(),
        });
    }
    out
}

/// 去重后的参数名，按首次出现顺序。
pub fn unique_names(parameters: &[Parameter]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for param in parameters {
        if seen.insert(param.name.clone()) {
            out.push(param.name.clone());
        }
    }
    out
}

/// 把参数替换成实际值。
///
/// `values` 是「参数名 → 已格式化的 SQL 字面量」（调用方负责加引号与转义）。
/// 没给值的参数**原样保留**：用户可能只想填一部分，剩下的留给数据库报错
/// 比静默替换成 NULL 更好。
///
/// 从后往前替换，避免前面的替换改变后面参数的位置。
pub fn bind(text: &str, parameters: &[Parameter], values: &[(String, String)]) -> String {
    let mut result = text.to_string();
    let mut sorted: Vec<&Parameter> = parameters.iter().collect();
    sorted.sort_by_key(|param| std::cmp::Reverse(param.start));

    for param in sorted {
        let Some((_, value)) = values.iter().find(|(name, _)| name == &param.name) else {
            continue;
        };
        let start = param.start as usize;
        let end = param.end as usize;
        // 除长度外还要确认落在字符边界：参数区间来自分词结果，正常情况
        // 一定是边界，但 `text` 与 `parameters` 不同源时就不是了。
        if end <= result.len()
            && start < end
            && result.is_char_boundary(start)
            && result.is_char_boundary(end)
        {
            result.replace_range(start..end, value);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cst::lexer::tokenize;
    use crate::dialect::Dialect;

    fn params(sql: &str) -> Vec<Parameter> {
        params_in(sql, Dialect::MySql)
    }

    fn params_in(sql: &str, dialect: Dialect) -> Vec<Parameter> {
        let tokens = tokenize(sql, dialect);
        extract(sql, &tokens, dialect)
    }

    #[test]
    fn finds_colon_parameters() {
        let found = params("SELECT * FROM t WHERE id = :id AND name = :name");
        let names = unique_names(&found);
        assert_eq!(names, vec![String::from("id"), String::from("name")]);
    }

    #[test]
    fn finds_at_parameters_in_tsql() {
        let found = params_in("SELECT * FROM t WHERE id = @id", Dialect::MsSql);
        assert_eq!(unique_names(&found), vec![String::from("id")]);
    }

    #[test]
    fn mysql_session_variables_are_not_parameters() {
        let found = params_in("SELECT @total := SUM(x), @@version FROM t", Dialect::MySql);
        assert!(found.is_empty(), "MySQL 的 @ 变量不是参数：{found:?}");
    }

    #[test]
    fn finds_dollar_parameters_in_postgres() {
        let found = params_in(
            "SELECT * FROM t WHERE a = $1 AND b = $2",
            Dialect::Postgres,
        );
        assert_eq!(unique_names(&found), vec![String::from("1"), String::from("2")]);
    }

    #[test]
    fn dollar_parameters_only_in_postgres() {
        assert!(params_in("SELECT * FROM t WHERE a = $1", Dialect::MySql).is_empty());
        assert_eq!(
            params_in("SELECT * FROM t WHERE a = $1", Dialect::Postgres).len(),
            1
        );
    }

    #[test]
    fn parameters_inside_dollar_quoted_body_are_ignored() {
        let sql = "CREATE FUNCTION f() RETURNS int AS $$ SELECT $1 $$ LANGUAGE sql";
        assert!(
            params_in(sql, Dialect::Postgres).is_empty(),
            "函数体里的 $1 不是参数"
        );
    }

    #[test]
    fn ignores_parameters_inside_strings() {
        let found = params("SELECT ':not_a_param' AS s FROM t WHERE id = :real");
        let names = unique_names(&found);
        assert_eq!(names, vec![String::from("real")], "字符串里的不算");
    }

    #[test]
    fn ignores_parameters_inside_comments() {
        let found = params("SELECT 1 -- :commented\nFROM t WHERE id = :real");
        assert_eq!(unique_names(&found), vec![String::from("real")]);
    }

    #[test]
    fn bind_replaces_values() {
        let sql = "SELECT * FROM t WHERE id = :id AND name = :name";
        let found = params(sql);
        let bound = bind(
            sql,
            &found,
            &[
                (String::from("id"), String::from("42")),
                (String::from("name"), String::from("'abc'")),
            ],
        );
        assert_eq!(bound, "SELECT * FROM t WHERE id = 42 AND name = 'abc'");
    }

    #[test]
    fn bind_leaves_unbound_parameters() {
        let sql = "SELECT * FROM t WHERE id = :id AND name = :name";
        let found = params(sql);
        let bound = bind(sql, &found, &[(String::from("id"), String::from("42"))]);
        assert!(bound.contains("id = 42"));
        assert!(bound.contains(":name"), "没给值的参数原样保留: {bound}");
    }

    #[test]
    fn bind_handles_repeated_parameters() {
        let sql = "SELECT :x AS a, :x AS b";
        let found = params(sql);
        let bound = bind(sql, &found, &[(String::from("x"), String::from("1"))]);
        assert_eq!(bound, "SELECT 1 AS a, 1 AS b");
    }

    #[test]
    fn no_parameters_yields_empty() {
        assert!(params("SELECT * FROM t").is_empty());
    }
}