//! `DELIMITER` 客户端指令的切分语义。
//!
//! 这类脚本最容易在真实场景里出问题：Navicat / mysqldump 导出的存储过程
//! 几乎都带注释头，而 `DELIMITER` 只在「语句边界」上才是客户端指令。
//! 边界判定只认空白时，注释头会把指令当成普通标识符，整段脚本合并成
//! 一条发给服务器，MySQL 报语法错误——用户看到的就是「不支持 DELIMITER」。

use tessera_sqlparse::{split_statements, Dialect};

fn bodies(sql: &str, dialect: Dialect) -> Vec<String> {
    split_statements(sql, dialect)
        .into_iter()
        .map(|statement| statement.sql)
        .collect()
}

/// 基线：指令前后没有其他内容。
#[test]
fn plain_delimiter_block() {
    let sql = "DELIMITER $$\nCREATE PROCEDURE p()\nBEGIN\n  SELECT 1;\n  SELECT 2;\nEND$$\nDELIMITER ;\nSELECT 3;";
    let got = bodies(sql, Dialect::MySql);
    assert_eq!(got.len(), 2, "应为 过程 + SELECT，实际 {got:?}");
    assert!(got[0].starts_with("CREATE PROCEDURE p()"));
    // 过程体的分号属于正文，不能被切掉。
    assert!(got[0].contains("SELECT 1;"), "过程体被切碎：{:?}", got[0]);
    assert!(got[0].ends_with("END"), "结束词被切掉：{:?}", got[0]);
    assert_eq!(got[1], "SELECT 3");
}

/// 指令绝不能出现在下发内容里——服务器不认这个客户端语法。
#[test]
fn directive_never_reaches_server() {
    let sql = "DELIMITER $$\nCREATE PROCEDURE p() BEGIN SELECT 1; END$$\nDELIMITER ;\nSELECT 3;";
    for statement in bodies(sql, Dialect::MySql) {
        assert!(
            !statement.to_ascii_uppercase().contains("DELIMITER"),
            "DELIMITER 被当成语句下发：{statement:?}"
        );
    }
}

/// 注释头是最常见的写法，也是原先失效的场景。
#[test]
fn line_comment_before_directive() {
    let sql = "-- 建过程\nDELIMITER $$\nCREATE PROCEDURE p() BEGIN SELECT 1; END$$\nDELIMITER ;\nSELECT 3;";
    let got = bodies(sql, Dialect::MySql);
    assert_eq!(got.len(), 2, "注释头让指令失效，实际 {got:?}");
    assert!(got[0].starts_with("CREATE PROCEDURE p()"));
    assert_eq!(got[1], "SELECT 3");
}

/// 块注释头同理。
#[test]
fn block_comment_before_directive() {
    let sql = "/* 建过程 */\nDELIMITER //\nCREATE PROCEDURE p() BEGIN SELECT 1; END//\nDELIMITER ;\nSELECT 3;";
    let got = bodies(sql, Dialect::MySql);
    assert_eq!(got.len(), 2, "块注释头让指令失效，实际 {got:?}");
    assert_eq!(got[1], "SELECT 3");
}

/// 多行注释 + 空行 + 缩进，都算语句边界。
#[test]
fn mixed_comments_and_indent_before_directive() {
    let sql = "/* 第一行\n   第二行 */\n\n   -- 行注释\n\n   DELIMITER $$\nCREATE PROCEDURE p() BEGIN SELECT 1; END$$\nDELIMITER ;\nSELECT 3;";
    let got = bodies(sql, Dialect::MySql);
    assert_eq!(got.len(), 2, "混合注释头让指令失效，实际 {got:?}");
    assert_eq!(got[1], "SELECT 3");
}

/// 小写写法与自定义分隔符都要支持。
#[test]
fn lowercase_and_custom_delimiters() {
    let sql = "delimiter //\nCREATE PROCEDURE p() BEGIN SELECT 1; END//\ndelimiter ;\nSELECT 3;";
    let got = bodies(sql, Dialect::MySql);
    assert_eq!(got.len(), 2, "小写 delimiter 未生效，实际 {got:?}");
    assert_eq!(got[1], "SELECT 3");
}

/// 前一条语句已用分号结束后，指令照常生效。
#[test]
fn directive_after_terminated_statement() {
    let sql = "SELECT 1;\n-- 注释\nDELIMITER $$\nCREATE PROCEDURE p() BEGIN SELECT 1; END$$\nDELIMITER ;\nSELECT 3;";
    let got = bodies(sql, Dialect::MySql);
    assert_eq!(got.len(), 3, "指令在语句后未生效，实际 {got:?}");
    assert_eq!(got[0], "SELECT 1");
    assert_eq!(got[2], "SELECT 3");
}

/// 指令出现在语句中间时是普通标识符，不能当指令处理。
///
/// `SELECT 1 AS DELIMITER` 里的 `DELIMITER` 前有实际代码，
/// 换分隔符会破坏这条语句。
#[test]
fn directive_keyword_mid_statement_is_not_a_directive() {
    let sql = "SELECT 1 AS DELIMITER, 2 AS x;";
    let got = bodies(sql, Dialect::MySql);
    assert_eq!(got.len(), 1, "语句中间的 DELIMITER 被误判，实际 {got:?}");
    assert!(got[0].contains("AS DELIMITER"));
}

/// 只含注释的片段不构成语句，即便中间夹了 `DELIMITER`。
#[test]
fn comment_only_directive_script_yields_nothing() {
    let sql = "-- 只有注释\nDELIMITER ;\n-- 还是注释";
    let got = bodies(sql, Dialect::MySql);
    assert!(got.is_empty(), "纯注释脚本不应产出语句，实际 {got:?}");
}

/// 没有 `DELIMITER` 指令的方言不受影响。
#[test]
fn postgres_ignores_delimiter_keyword() {
    let sql = "DELIMITER $$\nSELECT 1;";
    let got = bodies(sql, Dialect::Postgres);
    // PostgreSQL 没有该指令，`DELIMITER` 只是普通词，按 `;` 正常切分。
    assert_eq!(got.len(), 1, "实际 {got:?}");
    assert!(got[0].starts_with("DELIMITER"));
}

/// 行号要指向语句正文，不能因为跳过指令行而错位。
#[test]
fn start_line_points_at_statement() {
    let sql = "-- 建过程\nDELIMITER $$\nCREATE PROCEDURE p() BEGIN SELECT 1; END$$\nDELIMITER ;\nSELECT 3;";
    let statements = split_statements(sql, Dialect::MySql);
    assert_eq!(statements.len(), 2);
    assert_eq!(statements[0].start_line, 3, "过程起始行错位");
    assert_eq!(statements[1].start_line, 5, "SELECT 起始行错位");
}
