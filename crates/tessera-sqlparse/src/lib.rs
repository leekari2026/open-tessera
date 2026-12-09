//! tessera-sqlparse：SQL 语句拆分与粗略分类。
//!
//! 对应逆向分析中的 `NSplitter`/`NParser`：按方言正确处理字符串、
//! 标识符、注释与 PostgreSQL 的 dollar-quote，然后按分隔符拆分。
//!
//! 两条路径：内存里已有的文本走 [`split_statements`]（编辑器执行）；
//! 磁盘上的大脚本走 [`script::ScriptReader`]（「运行 SQL 文件」），
//! 后者按块读，不会把整个文件读进内存。两条路径共用 [`Dialect`] 的声明式
//! 配置与 [`block`] 的块栈，切分语义只在一处定义。
//!
//! 方言模型逐项对齐 DBeaver 26.2.4 的 `SQLDialect`
//! （`getBlockBoundStrings` / `getBlockHeaderStrings` / `getScriptDelimiterRedefiner`）
//! 与 Navicat 的 `NSplitter`：**分隔符和块边界都是方言声明出来的数据**，
//! 切分器本身不含任何 `if dialect == ...` 的特判。

mod block;
mod continuation;
mod dialect;
mod lexer;

pub mod cst;
pub mod params;
pub mod script;
pub mod vars;

pub use dialect::{Dialect, DialectConfig};

use block::ScriptBlockStack;
use continuation::Fragment;

/// 语句类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatementKind {
    Query,
    Dml,
    Ddl,
    Transaction,
    Unknown,
}

#[derive(Debug, Clone)]
pub struct Statement {
    pub sql: String,
    /// 1-based 起始行号。
    pub start_line: usize,
    pub kind: StatementKind,
    /// 在原文中的字节起点（已跳过前导空白）。
    pub start: usize,
    /// 在原文中的字节终点（不含分隔符）。
    pub end: usize,
}

/// 拆分 SQL 文本为独立语句；空语句会被丢弃。
///
/// 流水线：
/// 1. 逐字节扫描，跳过字符串/标识符/注释/dollar-quote；
/// 2. 用块栈判断分隔符是否属于块内（块内不切分）；
/// 3. 按分隔符切出原始片段；
/// 4. smart delimiter 合并被错误切碎的片段；
/// 5. 丢弃纯注释片段，分类。
///
/// 与 [`script::ScriptReader`] 共用同一套配置与块栈，两条执行路径语义一致。
pub fn split_statements(text: &str, dialect: Dialect) -> Vec<Statement> {
    let config = dialect.config();
    let bytes = text.as_bytes();
    let mut fragments: Vec<Fragment> = Vec::new();
    let mut start = 0usize;
    let mut start_line = 1usize;
    let mut line = 1usize;
    let mut i = 0usize;
    let mut delimiter: Vec<u8> = vec![b';'];
    let mut blocks = ScriptBlockStack::new(config);
    let mut last_keyword: Option<String> = None;

    while i < bytes.len() {
        let c = bytes[i];

        // 分隔符重定义指令只在语句边界上是客户端指令；
        // 出现在语句中间就是普通标识符（`SELECT 1 AS DELIMITER x`）。
        //
        // 边界判定要放行纯注释：`-- 建过程\nDELIMITER $$` 是最常见的写法，
        // 只认空白会让注释头把指令判成标识符，整段脚本合并成一条下发，
        // 服务器拿到 `DELIMITER` 直接报语法错误。
        if let Some(keyword) = config.delimiter_redefiner {
            if lexer::starts_with_word(&bytes[i..], keyword.as_bytes())
                && lexer::is_blank(
                    bytes,
                    start,
                    i,
                    config.hash_line_comment,
                    config.nested_block_comments,
                )
            {
                let line_len = bytes[i..].iter().position(|byte| *byte == b'\n');
                let end = line_len.map_or(bytes.len(), |offset| i + offset);
                if let Some(next) = lexer::delimiter_directive(&text[i..end], keyword) {
                    delimiter = next.into_bytes();
                }
                i = end;
                if line_len.is_some() {
                    line += 1;
                    i += 1;
                }
                start = i;
                start_line = line;
                continue;
            }
        }

        // 当前分隔符可能多字符（`$$`、`//`），命中即断句——但在块内部不算。
        if bytes[i..].starts_with(&delimiter) {
            if blocks.is_inside() {
                // `BEGIN ... END` 里的 `;` 属于过程体，原样保留。
                i += delimiter.len();
            } else {
                push_fragment(&mut fragments, &text[start..i], start_line, start, i, true);
                i += delimiter.len();
                start = i;
                start_line = line;
                last_keyword = None;
            }
            continue;
        }

        if c == b'\n' {
            line += 1;
            // 语句之间的空行/缩进不应影响下一条语句的行号。
            if text[start..i].trim().is_empty() {
                start_line = line;
            }
            i += 1;
            continue;
        }
        match c {
            b'\'' | b'"' => {
                i = lexer::skip_quoted(bytes, i, c, config.backslash_escapes, &mut line);
            }
            b'`' => {
                i = lexer::skip_quoted(bytes, i, b'`', false, &mut line);
            }
            b'[' => {
                i = lexer::skip_bracket_identifier(bytes, i, &mut line);
            }
            b'-' if i + 1 < bytes.len() && bytes[i + 1] == b'-' => {
                i = lexer::skip_line_comment(bytes, i, &mut line);
            }
            b'#' if config.hash_line_comment => {
                i = lexer::skip_line_comment(bytes, i, &mut line);
            }
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'*' => {
                i = lexer::skip_block_comment(bytes, i, &mut line, config.nested_block_comments);
            }
            b'$' if config.dollar_quoted => {
                if let Some(next) = lexer::skip_dollar_quoted(bytes, i, &mut line) {
                    i = next;
                } else {
                    i += 1;
                }
            }
            // 块边界关键字：只有整词才算，避免 `BEGINNING` 这类标识符误判。
            _ if c.is_ascii_alphabetic() && blocks.is_configured() => {
                let rest = &bytes[i..];
                let after = |offset: usize| Some(block::starts_with_delimiter_after(rest, offset));
                if let Some(len) = blocks.match_word(rest, &delimiter, last_keyword.as_deref(), after) {
                    // 记录最后一个关键字，供 `promote_header` 判断 inner-block-prefix。
                    let word_end = rest[..len]
                        .iter()
                        .position(|byte| !byte.is_ascii_alphabetic() && *byte != b'_')
                        .unwrap_or(len);
                    last_keyword = Some(text[i..i + word_end].to_ascii_uppercase());
                    i += len;
                    continue;
                }
                i += 1;
            }
            b';' => {
                // 默认分隔符走这里；换过分隔符后 `;` 是普通字符。
                if delimiter == b";" && !blocks.is_inside() {
                    push_fragment(&mut fragments, &text[start..i], start_line, start, i, true);
                    start = i + 1;
                    start_line = line;
                    last_keyword = None;
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    push_fragment(&mut fragments, &text[start..], start_line, start, bytes.len(), false);

    // smart delimiter：合并被错误切碎的片段（DBeaver 的第二道保险）。
    let merged = continuation::merge(fragments, dialect);

    let mut statements = Vec::with_capacity(merged.len());
    for fragment in merged {
        push_statement(&mut statements, fragment, dialect);
    }
    statements
}

fn push_fragment(
    out: &mut Vec<Fragment>,
    raw: &str,
    start_line: usize,
    start: usize,
    end: usize,
    ends_with_delimiter: bool,
) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return;
    }
    let lead = raw.len() - raw.trim_start().len();
    out.push(Fragment {
        text: trimmed.to_string(),
        start_line,
        start: start + lead,
        end: end - (raw.len() - raw.trim_end().len()),
        ends_with_delimiter,
    });
}

fn push_statement(out: &mut Vec<Statement>, fragment: Fragment, dialect: Dialect) {
    let sql = fragment.text.trim();
    if sql.is_empty() {
        return;
    }
    // 纯注释的片段不是语句。编辑器里常见整段 `-- 说明` 或注释掉的旧语句，
    // 原样下发会被服务端剥成空串（ClickHouse: "Empty query"，
    // MySQL: "Query was empty"）。对齐 DBeaver `SQLScriptParser` 的
    // `hasValuableTokens`，以及本 crate `script::ScriptReader` 的 `has_code`。
    if code_only(sql, dialect).trim().is_empty() {
        return;
    }
    out.push(Statement {
        sql: sql.to_string(),
        start_line: fragment.start_line,
        kind: classify_in(sql, dialect),
        start: fragment.start,
        end: fragment.end,
    });
}

/// 取语句的第一个关键字（大写），跳过前导注释。
///
/// 带注释头的语句很常见（`-- 每日汇总\nSELECT ...`），把注释当正文会让
/// `classify` 判成 `Unknown`，进而按「非查询」执行、丢掉结果集。
pub fn first_keyword(sql: &str) -> Option<String> {
    first_keyword_in(sql, Dialect::Generic)
}

/// 同 [`first_keyword`]，按方言的词法规则剥离注释后再取关键字。
pub fn first_keyword_in(sql: &str, dialect: Dialect) -> Option<String> {
    let mut word = String::new();
    for ch in code_only(sql, dialect).chars() {
        if ch.is_alphabetic() || ch == '_' {
            word.push(ch.to_ascii_uppercase());
        } else if !word.is_empty() {
            break;
        } else if ch.is_whitespace() || ch == '(' {
            continue;
        } else {
            break;
        }
    }
    if word.is_empty() {
        None
    } else {
        Some(word)
    }
}

/// 剥离注释后的 SQL 正文（保留字符串字面量里的 `--`、`/*`）。
///
/// 只用于**分析判断**（是不是空语句、首关键字是什么、有没有 `FORMAT` 子句），
/// 下发给服务端的语句仍然是原文：MySQL 的 `/*!40101 ... */` 是可执行注释、
/// `/*+ ... */` 是优化器提示，删掉会改变语义。DBeaver 的
/// `SQLScriptParser` 同样保留原文，只用 token 判定是否为语句。
pub fn code_only(sql: &str, dialect: Dialect) -> String {
    let config = dialect.config();
    let bytes = sql.as_bytes();
    let mut out = String::with_capacity(sql.len());
    // 用字节游标扫描，只在命中非注释片段时按 UTF-8 边界整体拷贝，
    // 保证多字节字符（中文注释、中文标识符）不会被切断。
    let mut copied = 0usize;
    let mut i = 0usize;
    let mut line = 1usize;

    while i < bytes.len() {
        let c = bytes[i];
        // MySQL 的 `/*!...*/` 是可执行注释（mysqldump 用它写 SET 语句）、
        // `/*+...*/` 是优化器提示：两者都是真实代码，不能剥。
        let executable_comment = c == b'/'
            && matches!(bytes.get(i + 2), Some(b'!') | Some(b'+'));
        let skip_to = match c {
            b'\'' | b'"' => Some(lexer::skip_quoted(
                bytes,
                i,
                c,
                config.backslash_escapes,
                &mut line,
            )),
            b'`' => Some(lexer::skip_quoted(bytes, i, b'`', false, &mut line)),
            b'[' => Some(lexer::skip_bracket_identifier(bytes, i, &mut line)),
            b'-' if i + 1 < bytes.len() && bytes[i + 1] == b'-' => {
                Some(lexer::skip_line_comment(bytes, i, &mut line))
            }
            b'#' if config.hash_line_comment => Some(lexer::skip_line_comment(bytes, i, &mut line)),
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'*' && !executable_comment => Some(
                lexer::skip_block_comment(bytes, i, &mut line, config.nested_block_comments),
            ),
            b'$' if config.dollar_quoted => lexer::skip_dollar_quoted(bytes, i, &mut line),
            _ => None,
        };
        match skip_to {
            Some(end) => {
                let is_comment = c == b'-' || (c == b'#' && config.hash_line_comment) || c == b'/';
                if is_comment {
                    // 注释整段丢弃，两侧各留一个空格避免把相邻词粘在一起。
                    out.push_str(&sql[copied..i]);
                    out.push(' ');
                    copied = end;
                }
                i = end;
            }
            None => i += 1,
        }
    }
    out.push_str(&sql[copied..]);
    out
}

pub fn classify(sql: &str) -> StatementKind {
    classify_in(sql, Dialect::Generic)
}

/// 同 [`classify`]，按方言的词法规则判定（`#` 行注释、`$tag$` 等）。
pub fn classify_in(sql: &str, dialect: Dialect) -> StatementKind {
    match first_keyword_in(sql, dialect).as_deref() {
        Some("SELECT" | "WITH" | "SHOW" | "EXPLAIN" | "DESCRIBE" | "DESC" | "PRAGMA") => {
            StatementKind::Query
        }
        // `CALL` / `DO` / `EXECUTE` 执行的是服务端代码，可能改数据：
        // 按写操作对待，手动提交模式下才会先开事务。
        Some(
            "INSERT" | "UPDATE" | "DELETE" | "REPLACE" | "MERGE" | "UPSERT" | "CALL" | "DO"
            | "EXEC" | "EXECUTE",
        ) => StatementKind::Dml,
        Some("CREATE" | "ALTER" | "DROP" | "TRUNCATE" | "RENAME" | "COMMENT") => {
            StatementKind::Ddl
        }
        Some("BEGIN" | "START" | "COMMIT" | "ROLLBACK" | "SAVEPOINT" | "RELEASE" | "END") => {
            StatementKind::Transaction
        }
        _ => StatementKind::Unknown,
    }
}

/// 判断语句是否需要返回结果集（用于决定是否渲染表格）。
pub fn is_query(sql: &str) -> bool {
    classify(sql) == StatementKind::Query
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn call_and_do_count_as_writes() {
        assert_eq!(classify("CALL public.ship_order(7)"), StatementKind::Dml);
        assert_eq!(classify_in("DO $$ BEGIN RAISE NOTICE 'x'; END $$", Dialect::Postgres), StatementKind::Dml);
        assert_eq!(classify("-- 说明\nCALL p()"), StatementKind::Dml);
        // 列名里的 call 不算：只看第一个关键字。
        assert_eq!(classify("SELECT call FROM routes"), StatementKind::Query);
    }

    #[test]
    fn splits_semicolons_in_strings() {
        let sql = "SELECT 'a;b' AS x; SELECT 2";
        let stmts = split_statements(sql, Dialect::Sqlite);
        assert_eq!(stmts.len(), 2);
        assert_eq!(stmts[0].sql, "SELECT 'a;b' AS x");
        assert_eq!(stmts[1].sql, "SELECT 2");
    }

    #[test]
    fn ignores_comments() {
        let sql = "-- 注释; 仍在注释\nSELECT 1;\n/* 块注释; */ SELECT 2;";
        let stmts = split_statements(sql, Dialect::MySql);
        assert_eq!(stmts.len(), 2);
        assert_eq!(stmts[0].sql, "-- 注释; 仍在注释\nSELECT 1");
        assert!(stmts[1].sql.starts_with("/* 块注释; */ SELECT 2"));
    }

    /// 纯注释的片段不是语句，不能下发给服务端。
    ///
    /// 真实故障：一段迁移脚本末尾是 `-- ALTER TABLE ... DROP COLUMN;` 形式的
    /// 回滚说明（整段注释），编辑器执行时它被当成一条语句发出去，
    /// ClickHouse 剥掉注释后得到空串，报 `Code: 62. Empty query`。
    #[test]
    fn comment_only_fragment_is_not_a_statement() {
        let sql = "SELECT 1;\n\
                   -- 回滚（如需）：\n\
                   --   先回滚插件，再删列。\n\
                   -- ALTER TABLE t DROP COLUMN IF EXISTS c;\n";
        let stmts = split_statements(sql, Dialect::ClickHouse);
        assert_eq!(stmts.len(), 1, "尾部的纯注释段不能成为语句");
        assert_eq!(stmts[0].sql, "SELECT 1");
    }

    /// 注释掉的多条语句：注释跟着后一条语句走（语句文本保留注释，与
    /// DBeaver 一致），但不会切出只有注释的空壳。
    #[test]
    fn commented_out_statements_are_dropped() {
        let sql = "SELECT 1;\n-- SELECT 2;\n-- SELECT 3;\nSELECT 4;";
        let stmts = split_statements(sql, Dialect::ClickHouse);
        assert_eq!(stmts.len(), 2, "注释里的分号不能切出额外语句");
        assert_eq!(stmts[0].sql, "SELECT 1");
        assert!(stmts[1].sql.ends_with("SELECT 4"));
        // 注释掉的部分留在语句文本里，不会被当成独立语句执行。
        assert!(stmts[1].sql.contains("-- SELECT 2"));
    }

    /// 只有注释的输入产出零条语句。
    #[test]
    fn comment_only_input_yields_no_statements() {
        let sql = "-- 只有注释\n-- 没有语句\n";
        assert!(split_statements(sql, Dialect::ClickHouse).is_empty());
        assert!(split_statements(sql, Dialect::MySql).is_empty());
        assert!(split_statements(sql, Dialect::Postgres).is_empty());
    }

    /// 块注释里带分号、且整段只有注释时同样丢弃。
    #[test]
    fn block_comment_only_fragment_is_dropped() {
        let sql = "SELECT 1;\n/* ALTER TABLE t ADD COLUMN c Int; */\n";
        let stmts = split_statements(sql, Dialect::ClickHouse);
        assert_eq!(stmts.len(), 1);
        assert_eq!(stmts[0].sql, "SELECT 1");
    }

    /// 带注释头的查询仍要判成 Query，否则执行端会当非查询、丢掉结果集。
    #[test]
    fn leading_comment_does_not_hide_the_keyword() {
        assert_eq!(
            classify("-- 每日汇总\nSELECT 1"),
            StatementKind::Query,
            "注释头不能让 SELECT 判成 Unknown"
        );
        assert_eq!(classify("/* 说明 */\nUPDATE t SET a=1"), StatementKind::Dml);
        assert_eq!(first_keyword("-- x\n  SELECT 1").as_deref(), Some("SELECT"));
        assert_eq!(
            first_keyword("/* a */ /* b */\nWITH x AS (SELECT 1) SELECT * FROM x").as_deref(),
            Some("WITH")
        );
    }

    /// 剥离注释时不能碰字符串字面量里的 `--` / `/*`。
    #[test]
    fn code_only_keeps_comment_like_text_in_strings() {
        let code = code_only(
            "SELECT '-- not a comment', '/* nor this */' -- real\nFROM t",
            Dialect::MySql,
        );
        assert!(
            code.contains("'-- not a comment'"),
            "字符串里的 -- 要保留：{code}"
        );
        assert!(
            code.contains("'/* nor this */'"),
            "字符串里的 /* 要保留：{code}"
        );
        assert!(!code.contains("-- real"), "真正的注释要剥掉：{code}");
        assert!(code.contains("FROM t"));
    }

    /// MySQL 的可执行注释 `/*!...*/` 与优化器提示 `/*+...*/` 是代码，不能剥。
    #[test]
    fn executable_comments_are_code() {
        let sql = "/*!40101 SET NAMES utf8 */";
        let code = code_only(sql, Dialect::MySql);
        assert!(code.contains("40101"), "可执行注释本身是语句：{code}");
        // 切分时它必须作为一条语句产出，不能被当纯注释丢掉。
        assert_eq!(split_statements(sql, Dialect::MySql).len(), 1);

        let hint = "SELECT /*+ MAX_EXECUTION_TIME(1000) */ 1";
        assert!(code_only(hint, Dialect::MySql).contains("MAX_EXECUTION_TIME"));
    }

    /// `#` 行注释按方言生效：MySQL 认，Postgres 不认。
    #[test]
    fn hash_comment_respects_dialect() {
        let my = code_only("SELECT 1 # 行尾说明\n", Dialect::MySql);
        assert!(!my.contains("行尾说明"), "MySQL 的 # 注释要剥掉：{my}");
        assert!(code_only("# 说明\n", Dialect::MySql).trim().is_empty());
        // PostgreSQL 不认 `#`，它是普通字符，剥离时不能吃掉后面的内容。
        let pg = code_only("# SELECT 1", Dialect::Postgres);
        assert!(pg.contains("SELECT 1"));
    }

    /// 多字节字符（中文注释）剥离后不能产生非法 UTF-8 或被截断。
    #[test]
    fn code_only_handles_multibyte_comments() {
        let sql = "SELECT 1; -- 中文注释：说明性文字，含 emoji ✅\nSELECT 2;";
        let stmts = split_statements(sql, Dialect::ClickHouse);
        assert_eq!(stmts.len(), 2);
        assert!(stmts[1].sql.ends_with("SELECT 2"), "{}", stmts[1].sql);
        let code = code_only("-- 中文注释\nSELECT '中文'", Dialect::ClickHouse);
        assert!(code.contains("'中文'"), "字符串里的中文要保留：{code}");
        assert!(!code.contains("中文注释"), "中文注释要剥掉：{code}");
        // 只有中文注释时，剥离结果是空白（即「空语句」）。
        assert!(code_only("-- 只有中文注释 ✅\n", Dialect::ClickHouse)
            .trim()
            .is_empty());
    }

    #[test]
    fn handles_backticks_and_quotes() {
        let sql = "SELECT `a;b`, \"c;d\" FROM t;";
        let stmts = split_statements(sql, Dialect::MySql);
        assert_eq!(stmts.len(), 1);
    }

    #[test]
    fn handles_dollar_quote() {
        let sql = "CREATE FUNCTION f() RETURNS void AS $body$ BEGIN; END $body$ LANGUAGE plpgsql; SELECT 1;";
        let stmts = split_statements(sql, Dialect::Postgres);
        assert_eq!(stmts.len(), 2);
        assert!(stmts[0].sql.contains("BEGIN; END"));
    }

    #[test]
    fn tracks_line_numbers() {
        let sql = "SELECT 1;\n\nSELECT 2;";
        let stmts = split_statements(sql, Dialect::Generic);
        assert_eq!(stmts[1].start_line, 3);
    }

    #[test]
    fn classifies() {
        assert_eq!(classify("select * from t"), StatementKind::Query);
        assert_eq!(classify("UPDATE t SET a=1"), StatementKind::Dml);
        assert_eq!(classify("CREATE TABLE t(a int)"), StatementKind::Ddl);
        assert_eq!(classify("BEGIN"), StatementKind::Transaction);
    }

    #[test]
    fn mysql_backslash_escape() {
        let sql = "SELECT 'it\\'s; fine'; SELECT 2;";
        let stmts = split_statements(sql, Dialect::MySql);
        assert_eq!(stmts.len(), 2);
    }

    #[test]
    fn mysql_delimiter_directive_keeps_procedure_body_intact() {
        let sql = "DELIMITER $$\n\
                   CREATE PROCEDURE sp_rename_deprecated_tables()\n\
                   BEGIN\n\
                     DECLARE done INT DEFAULT 0;\n\
                     DECLARE cur CURSOR FOR SELECT 1;\n\
                     SELECT 1;\n\
                   END$$\n\
                   DELIMITER ;\n\
                   CALL sp_rename_deprecated_tables();";
        let stmts = split_statements(sql, Dialect::MySql);
        assert_eq!(stmts.len(), 2, "指令本身不能当语句下发");
        assert!(stmts[0].sql.starts_with("CREATE PROCEDURE"));
        assert!(stmts[0].sql.contains("DECLARE done INT DEFAULT 0;"));
        assert!(!stmts[0].sql.contains("DELIMITER"));
        assert_eq!(stmts[1].sql, "CALL sp_rename_deprecated_tables()");
    }

    #[test]
    fn delimiter_resets_so_later_semicolons_split() {
        let sql = "DELIMITER //\nSELECT 1//\nDELIMITER ;\nSELECT 2; SELECT 3;";
        let stmts = split_statements(sql, Dialect::MySql);
        let sqls: Vec<&str> = stmts.iter().map(|s| s.sql.as_str()).collect();
        assert_eq!(sqls, vec!["SELECT 1", "SELECT 2", "SELECT 3"]);
    }

    #[test]
    fn delimiter_mid_statement_is_a_plain_identifier() {
        let sql = "SELECT 1 AS DELIMITER x; SELECT 2;";
        let stmts = split_statements(sql, Dialect::MySql);
        assert_eq!(stmts.len(), 2);
    }

    #[test]
    fn delimiter_directive_is_mysql_only() {
        // PostgreSQL 里 `DELIMITER` 是普通标识符，不能当指令吃掉。
        let sql = "SELECT 1 AS DELIMITER;\nSELECT 2;";
        let stmts = split_statements(sql, Dialect::Postgres);
        assert_eq!(stmts.len(), 2);
    }

    // ---- 五库矩阵 ----

    /// MySQL 无 `DELIMITER` 的存储过程必须整条保留（本次 1064 的回归用例）。
    #[test]
    fn mysql_procedure_without_delimiter_stays_whole() {
        let sql = "CREATE PROCEDURE p_rename()\n\
                   BEGIN\n\
                     DECLARE src_name VARCHAR(64);\n\
                     DECLARE dst_name VARCHAR(64);\n\
                     DECLARE src_exists INT DEFAULT 0;\n\
                     SELECT 1;\n\
                   END;";
        let stmts = split_statements(sql, Dialect::MySql);
        assert_eq!(stmts.len(), 1, "存储过程不能被 DECLARE 后的分号切碎");
        assert!(stmts[0].sql.contains("DECLARE src_name VARCHAR(64);"));
        assert!(stmts[0].sql.contains("DECLARE dst_name VARCHAR(64);"));
        assert!(stmts[0].sql.trim_end().ends_with("END"));
    }

    /// `END IF` / `END LOOP` 不能被拆成「弹块 + 压块」。
    #[test]
    fn mysql_end_compounds_are_not_split() {
        let sql = "CREATE PROCEDURE p()\n\
                   BEGIN\n\
                     IF 1 THEN\n\
                       SELECT 1;\n\
                     END IF;\n\
                     WHILE 0 DO\n\
                       SELECT 2;\n\
                     END WHILE;\n\
                   END;";
        let stmts = split_statements(sql, Dialect::MySql);
        assert_eq!(stmts.len(), 1, "END IF / END WHILE 不能提前关闭过程体");
    }

    /// `CASE ... END` 是表达式，不是控制块：它的 `END` 不能关闭外层块。
    #[test]
    fn case_expression_end_does_not_close_block() {
        let sql = "CREATE PROCEDURE p()\n\
                   BEGIN\n\
                     SELECT CASE WHEN 1 THEN 'a' ELSE 'b' END;\n\
                     SELECT 2;\n\
                   END;";
        let stmts = split_statements(sql, Dialect::MySql);
        assert_eq!(stmts.len(), 1, "CASE 的 END 不能提前关闭过程体：{stmts:#?}");
    }

    /// `CASE ... END CASE` 语句必须成对关闭：`END CASE` 既要吃掉
    /// `CASE` 块，又不能把过程体的 `END` 一起带走。
    #[test]
    fn mysql_case_statement_end_case_pops_only_case() {
        let sql = "CREATE PROCEDURE p()\n\
                   BEGIN\n\
                     CASE x WHEN 1 THEN SELECT 1; END CASE;\n\
                   END;\n\
                   SELECT 9;";
        let stmts = split_statements(sql, Dialect::MySql);
        assert_eq!(stmts.len(), 2, "END CASE 后过程体应当正常结束：{stmts:#?}");
        assert!(stmts[0].sql.trim_end().ends_with("END"));
        assert!(stmts[1].sql.contains("SELECT 9"));
    }

    /// `BEGIN;` 是事务语句，不能把后续内容吞进块里（DBeaver #7821）。
    #[test]
    fn mysql_begin_followed_by_delimiter_is_not_a_block() {
        let sql = "BEGIN; SELECT 1; END;";
        let stmts = split_statements(sql, Dialect::MySql);
        assert_eq!(stmts.len(), 3, "BEGIN; 不是块开始");
        assert_eq!(stmts[0].sql, "BEGIN");
    }

    /// PostgreSQL 没有块边界，`DO $$...$$` 交给 dollar-quote。
    #[test]
    fn postgres_has_no_block_bounds_and_uses_dollar_quote() {
        let config = Dialect::Postgres.config();
        assert_eq!(config.delimiter_redefiner, None);
        assert!(config.block_bounds.is_empty());
        assert!(config.dollar_quoted);

        let sql = "DO $$ BEGIN PERFORM 1; END $$;\nSELECT 1;";
        let stmts = split_statements(sql, Dialect::Postgres);
        assert_eq!(stmts.len(), 2, "dollar-quote 内部的分号不能切分");
        assert!(stmts[0].sql.starts_with("DO $$"));
        assert_eq!(stmts[1].sql, "SELECT 1");
    }

    /// ClickHouse 继承 Generic 的 BEGIN/END 块边界，没有 DELIMITER 指令。
    #[test]
    fn clickhouse_inherits_begin_end_blocks() {
        let config = Dialect::ClickHouse.config();
        assert_eq!(config.delimiter_redefiner, None);
        assert_eq!(config.block_bounds, &[("BEGIN", "END")]);
    }

    /// ClickHouse 支持嵌套块注释。
    #[test]
    fn clickhouse_supports_nested_block_comments() {
        let sql = "/* outer /* inner */ still outer */ SELECT 1;";
        let stmts = split_statements(sql, Dialect::ClickHouse);
        assert_eq!(stmts.len(), 1, "嵌套块注释要整体跳过");
        assert!(stmts[0].sql.contains("still outer"));
    }

    /// MySQL 不支持嵌套块注释：遇到第一个 `*/` 就结束。
    #[test]
    fn mysql_does_not_support_nested_block_comments() {
        // `/* outer /* inner */` 在 MySQL 里到第一个 `*/` 就结束，
        // 所以 `SELECT 1` 是紧随其后的真实代码。
        let sql = "/* outer /* inner */ SELECT 1;";
        let stmts = split_statements(sql, Dialect::MySql);
        assert_eq!(stmts.len(), 1);
        assert!(stmts[0].sql.ends_with("SELECT 1"));
    }

    /// 块内的分号不切分，块结束后恢复正常切分。
    #[test]
    fn block_bounds_protect_inner_semicolons() {
        let sql = "CREATE PROCEDURE p()\nBEGIN\n  SET @a = 1;\n  SET @b = 2;\nEND;\nSELECT 9;";
        let stmts = split_statements(sql, Dialect::ClickHouse);
        assert_eq!(stmts.len(), 2, "块内的分号属于过程体");
        assert!(stmts[0].sql.contains("SET @a = 1;"));
        assert!(stmts[0].sql.contains("SET @b = 2;"));
        assert_eq!(stmts[1].sql, "SELECT 9");
    }

    /// 嵌套块要正确配对，不能提前结束。
    #[test]
    fn nested_blocks_are_balanced() {
        let sql = "BEGIN BEGIN SELECT 1; END; END; SELECT 2;";
        let stmts = split_statements(sql, Dialect::Generic);
        assert_eq!(stmts.len(), 2);
        assert!(stmts[0].sql.contains("SELECT 1;"));
        assert_eq!(stmts[1].sql, "SELECT 2");
    }

    /// `BEGINNING` / `ENDLESS` 这类标识符不能当块关键字。
    #[test]
    fn block_keywords_require_word_boundaries() {
        let sql = "SELECT beginning, endless FROM t; SELECT 2;";
        let stmts = split_statements(sql, Dialect::Generic);
        assert_eq!(stmts.len(), 2);
    }

    /// SQLite 没有块边界（对齐 DBeaver SQLiteSQLDialect），
    /// 转储开头的 `BEGIN TRANSACTION;` 必须是独立语句。
    #[test]
    fn sqlite_transaction_script_splits_per_statement() {
        assert!(
            Dialect::Sqlite.config().block_bounds.is_empty(),
            "SQLite 没有存储过程块，块边界必须为空"
        );
        let sql = "PRAGMA foreign_keys = OFF;\nBEGIN TRANSACTION;\n\
                   CREATE TABLE users(id INTEGER);\nINSERT INTO users VALUES(1);\nCOMMIT;";
        let stmts = split_statements(sql, Dialect::Sqlite);
        assert_eq!(stmts.len(), 5, "每条语句都要独立下发");
        assert_eq!(stmts[1].sql, "BEGIN TRANSACTION");
        assert_eq!(stmts[4].sql, "COMMIT");
    }

    /// MSSQL 的 `BEGIN TRY ... END TRY` 块内分号不切分。
    #[test]
    fn mssql_block_protects_inner_semicolons() {
        let sql = "BEGIN\n  SELECT 1;\n  SELECT 2;\nEND;\nSELECT 3;";
        let stmts = split_statements(sql, Dialect::MsSql);
        assert_eq!(stmts.len(), 2);
        assert!(stmts[0].sql.contains("SELECT 1;"));
        assert_eq!(stmts[1].sql, "SELECT 3");
    }

    /// `from_driver` 要认识五种驱动的名字。
    #[test]
    fn maps_driver_names_to_dialects() {
        assert_eq!(Dialect::from_driver("mysql"), Dialect::MySql);
        assert_eq!(Dialect::from_driver("postgres"), Dialect::Postgres);
        assert_eq!(Dialect::from_driver("clickhouse"), Dialect::ClickHouse);
        assert_eq!(Dialect::from_driver("sqlite"), Dialect::Sqlite);
        assert_eq!(Dialect::from_driver("mssql"), Dialect::MsSql);
        // Redis / MongoDB 是命令式驱动，不走 SQL 切分，落到 Generic 即可。
        assert_eq!(Dialect::from_driver("redis"), Dialect::Generic);
        assert_eq!(Dialect::from_driver("mongodb"), Dialect::Generic);
    }

    /// 语句偏移必须与原文对齐，供前端做光标定位。
    #[test]
    fn statement_offsets_align_with_source() {
        let sql = "SELECT 1;\n\n  SELECT 2;";
        let stmts = split_statements(sql, Dialect::MySql);
        assert_eq!(stmts.len(), 2);
        assert_eq!(&sql[stmts[0].start..stmts[0].end], "SELECT 1");
        assert_eq!(&sql[stmts[1].start..stmts[1].end], "SELECT 2");
    }
}