//! 只读查询的把关。
//!
//! AI 助手会代用户执行模型生成的 SQL，这类执行只允许查询。判断分两步：
//! 先看首关键字是不是查询，再把字符串、注释和引用标识符以外的部分扫一遍，
//! 出现任何写入类关键字都拒绝。只看首关键字拦不住
//! `WITH … DELETE`、`SELECT … INTO`、`SELECT … FOR UPDATE` 这些写法。
//!
//! 分词交给 `tessera-sqlparse` 的方言感知词法器：`'…'`、`"…"`、`` `…` ``、
//! `$$…$$`、`--`、`/* */`、MySQL 的 `#` 注释都按各自方言的规则跳过。

use tessera_sqlparse::cst::lexer::tokenize;
use tessera_sqlparse::cst::token::{Keyword, Punct, TokenKind};
use tessera_sqlparse::Dialect;

/// 允许作为只读查询开头的第一个关键字。
const READ_STARTERS: &[Keyword] = &[
    Keyword::Select,
    Keyword::With,
    Keyword::Show,
    Keyword::Explain,
    Keyword::Describe,
];

/// 语句里任何位置（字符串、注释、引用标识符之外）出现都算写入的关键字。
///
/// `Use` 不在其中：`USE 库名` 已经被首关键字拦下，而查询内部的 `USE INDEX (…)`
/// 只是索引提示。`Comment` 同理只在建表语句里出现。
const WRITE_KEYWORDS: &[Keyword] = &[
    Keyword::Insert,
    Keyword::Update,
    Keyword::Delete,
    Keyword::Merge,
    Keyword::Into,
    Keyword::Create,
    Keyword::Alter,
    Keyword::Drop,
    Keyword::Truncate,
    Keyword::Rename,
    Keyword::Grant,
    Keyword::Revoke,
    Keyword::Call,
    Keyword::Do,
    Keyword::Declare,
    Keyword::Begin,
    Keyword::Commit,
    Keyword::Rollback,
    Keyword::Set,
];

/// 不在关键字表里、但同样表示写入的词（按标识符全文比较，不区分大小写）。
const WRITE_WORDS: &[&str] = &[
    "REPLACE", "UPSERT", "EXEC", "EXECUTE", "VACUUM", "ATTACH", "DETACH", "PRAGMA", "COPY",
    "LOAD", "LOCK", "HANDLER",
];

/// 检查一条 SQL 能否作为只读查询执行。
///
/// `None` 表示可以；`Some` 给出面向用户的拒绝原因。
pub fn read_only_violation(sql: &str, dialect: Dialect) -> Option<String> {
    let text = sql.as_bytes();
    let tokens: Vec<_> = tokenize(sql, dialect)
        .into_iter()
        .filter(|token| !token.is_trivia())
        .collect();
    let Some(first) = tokens.first().copied() else {
        return Some(String::from("语句为空"));
    };
    let word = |token: &tessera_sqlparse::cst::token::Token| {
        std::str::from_utf8(&text[token.range()]).unwrap_or("")
    };
    match first.kind {
        TokenKind::Keyword(keyword) if READ_STARTERS.contains(&keyword) => {}
        _ => {
            return Some(format!(
                "只允许执行 SELECT / SHOW / EXPLAIN 查询，这条语句以「{}」开头",
                preview(word(&first))
            ))
        }
    }
    for (index, token) in tokens.iter().enumerate().skip(1) {
        let reason = match token.kind {
            // PostgreSQL 的简单查询协议允许一条文本里放多条语句，分号必须在这里拦。
            TokenKind::Punct(Punct::Semicolon) => Some(String::from("一次只能执行一条查询语句")),
            TokenKind::Keyword(keyword) if WRITE_KEYWORDS.contains(&keyword) => Some(format!(
                "查询里出现了写入类的关键字 {}，不会执行",
                word(token).to_uppercase()
            )),
            // 后跟左括号的标识符是函数调用：`replace()` / `copy()` 这些
            // 常见字符串函数不能因为名字撞上写入词就被当成写入。
            TokenKind::Ident
                if !is_function_call(&tokens, index)
                    && WRITE_WORDS
                        .iter()
                        .any(|candidate| word(token).eq_ignore_ascii_case(candidate)) =>
            {
                Some(format!(
                    "查询里出现了写入类的关键字 {}，不会执行",
                    word(token).to_uppercase()
                ))
            }
            _ => None,
        };
        if reason.is_some() {
            return reason;
        }
    }
    None
}

/// `tokens[left]` 后面紧跟 `(` 时视为函数调用。
fn is_function_call(tokens: &[tessera_sqlparse::cst::token::Token], left: usize) -> bool {
    matches!(
        tokens.get(left + 1).map(|token| token.kind),
        Some(TokenKind::Punct(Punct::LParen))
    )
}

fn preview(word: &str) -> String {
    let trimmed = word.trim();
    if trimmed.is_empty() {
        String::from("空")
    } else {
        trimmed.chars().take(24).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn violation(sql: &str) -> Option<String> {
        read_only_violation(sql, Dialect::Generic)
    }

    #[test]
    fn plain_queries_pass() {
        for sql in [
            "SELECT 1",
            "select id, name from users where age > 18 order by id limit 10",
            "WITH recent AS (SELECT * FROM orders) SELECT count(*) FROM recent",
            "SHOW TABLES",
            "EXPLAIN SELECT * FROM users",
            "DESCRIBE users",
            "  -- 注释\nSELECT /* 块注释 */ 1",
        ] {
            assert_eq!(violation(sql), None, "{sql}");
        }
    }

    #[test]
    fn non_queries_and_empty_input_are_rejected() {
        let reason = violation("UPDATE users SET name = 'x'").unwrap();
        assert!(reason.contains("UPDATE"), "{reason}");
        assert_eq!(violation(""), Some(String::from("语句为空")));
        assert_eq!(violation("   -- 只有注释"), Some(String::from("语句为空")));
        assert!(violation("DROP TABLE users").unwrap().contains("DROP"));
    }

    #[test]
    fn writes_hidden_behind_a_read_keyword_are_rejected() {
        let cases = [
            "WITH deleted AS (DELETE FROM users RETURNING *) SELECT * FROM deleted",
            "SELECT * INTO new_table FROM users",
            "SELECT * FROM users FOR UPDATE",
            "EXPLAIN ANALYZE DELETE FROM users",
            "SELECT 1; DELETE FROM users",
            "SELECT * FROM users; -- two",
            "REPLACE INTO users VALUES (1)",
            "SELECT * FROM users WHERE id IN (EXEC something)",
        ];
        for sql in cases {
            let reason = violation(sql).unwrap_or_else(|| panic!("应当拒绝：{sql}"));
            assert!(!reason.is_empty(), "{sql}");
        }
        assert!(violation("SELECT 1; DELETE FROM users").unwrap().contains("一条"));
    }

    #[test]
    fn strings_comments_and_quoted_identifiers_are_ignored() {
        for sql in [
            "SELECT 'DELETE FROM users' AS note",
            "SELECT \"update\" FROM t",
            "SELECT `delete` FROM t",
            "SELECT * FROM t WHERE note = 'it''s; fine'",
            "-- DELETE FROM users\nSELECT 1",
            "/* UPDATE x */ SELECT 1",
            "SELECT update_time, deletion_flag FROM logs",
            "SELECT * FROM t USE INDEX (idx_a)",
            "SELECT * FROM mysql.user",
            // 常见字符串函数：名字撞上写入词，但后面是括号，是函数调用。
            "SELECT replace(name, 'a', 'b') FROM users",
            "SELECT pg_catalog.replace(name, 'a', 'b') FROM users",
        ] {
            assert_eq!(violation(sql), None, "{sql}");
        }
    }

    #[test]
    fn write_words_without_parentheses_are_still_rejected() {
        for sql in [
            "SELECT 1; REPLACE INTO users VALUES (1)",
            "WITH x AS (SELECT 1) REPLACE INTO users VALUES (1)",
        ] {
            assert!(violation(sql).is_some(), "{sql}");
        }
    }

    #[test]
    fn dialect_specific_literals_are_skipped() {
        // MySQL：反斜杠转义与 # 注释。
        assert_eq!(
            read_only_violation(
                "SELECT 'a\\'; DELETE FROM t' AS x\n# DELETE FROM users\n",
                Dialect::MySql
            ),
            None
        );
        // PostgreSQL：$$ 引用的字符串里可以有任何内容。
        assert_eq!(
            read_only_violation(
                "SELECT $$; DELETE FROM users; $$::text AS body",
                Dialect::Postgres
            ),
            None
        );
        // 字符串结束之后的写入仍然会被发现。
        let reason = read_only_violation(
            "SELECT 'x' ; DELETE FROM users",
            Dialect::Postgres,
        )
        .unwrap();
        assert!(reason.contains("一条"), "{reason}");
    }
}
