//! 所有公共入口的对抗性测试。
//!
//! 目标是「任何输入都不 panic」：这些函数直接面对用户输入和前端 IPC，
//! panic 一旦跨过命令边界就会让进程退出，用户看到的是闪退。

use tessera_sqlparse::{
    classify, classify_in, code_only, first_keyword, first_keyword_in, is_query, split_statements,
    Dialect,
};
use tessera_sqlparse::cst::parser::parse;
use tessera_sqlparse::params;

const DIALECTS: [Dialect; 5] = [
    Dialect::MySql,
    Dialect::Postgres,
    Dialect::Sqlite,
    Dialect::ClickHouse,
    Dialect::MsSql,
];

/// 覆盖面广的恶意输入集。
fn corpus() -> Vec<String> {
    let mut out: Vec<String> = vec![
        String::new(),
        " ".into(),
        "\n\n\n".into(),
        ";".into(),
        ";;;;".into(),
        "-- 只有注释".into(),
        "/* 未闭合注释".into(),
        "'未闭合字符串".into(),
        "\"未闭合双引号".into(),
        "`未闭合反引号".into(),
        "SELECT '中文'".into(),
        "-- ┌────┐\n-- │ 报表 │\n-- └────┘\nSELECT 1".into(),
        "SELECT '─' FROM t".into(),
        "SELECT 😀 FROM t".into(),
        "SELECT * FROM 用户表 WHERE 姓名 = '张三'".into(),
        "SELECT * FROM t WHERE a = 1 -- 行尾中文注释".into(),
        "/* 多行\n中文\n注释 */ SELECT 1".into(),
        "DELIMITER $$\nCREATE PROCEDURE p() BEGIN SELECT 1; END$$\nDELIMITER ;".into(),
        "BEGIN SELECT 1; END;".into(),
        "SELECT $1, $2 FROM t".into(),
        "SELECT :name, @var FROM t".into(),
        "WITH c AS (SELECT 1) SELECT * FROM c".into(),
        "SELECT * FROM (SELECT * FROM (SELECT 1) a) b".into(),
        "SELECT * FROM a JOIN b ON a.id=b.id JOIN c ON b.id=c.id".into(),
        "INSERT INTO t VALUES (1),(2)".into(),
        "UPDATE t SET a=1 WHERE b=2".into(),
        "DELETE FROM t".into(),
        "CREATE TABLE t (id INT PRIMARY KEY, name VARCHAR(50))".into(),
        "ALTER TABLE t ADD COLUMN c INT".into(),
        "DROP TABLE IF EXISTS t".into(),
        "SELECT 1; SELECT 2; SELECT 3".into(),
        "\\".into(),
        "\0".into(),
        "\r\n\r\n".into(),
        "SELECT\t1\r\nFROM\tt".into(),
    ];
    // 深嵌套
    out.push(format!("SELECT {}1{}", "(".repeat(200), ")".repeat(200)));
    // 超长单行
    out.push(format!("SELECT {}", "a,".repeat(5000)));
    // 每字节位置都有非 ASCII 的文本
    out.push("中─😀文\u{FEFF}字".into());
    out
}

#[test]
fn split_statements_never_panics() {
    for sql in corpus() {
        for dialect in DIALECTS {
            let _ = split_statements(&sql, dialect);
        }
    }
}

#[test]
fn code_only_never_panics() {
    for sql in corpus() {
        for dialect in DIALECTS {
            let _ = code_only(&sql, dialect);
        }
    }
}

#[test]
fn first_keyword_never_panics() {
    for sql in corpus() {
        for dialect in DIALECTS {
            let _ = first_keyword(&sql);
            let _ = first_keyword_in(&sql, dialect);
        }
    }
}

#[test]
fn classify_never_panics() {
    for sql in corpus() {
        for dialect in DIALECTS {
            let _ = classify(&sql);
            let _ = classify_in(&sql, dialect);
            let _ = is_query(&sql);
        }
    }
}

#[test]
fn params_never_panics() {
    for sql in corpus() {
        for dialect in DIALECTS {
            let tokens = tessera_sqlparse::cst::lexer::tokenize(&sql, dialect);
            let found = params::extract(&sql, &tokens, dialect);
            let names = params::unique_names(&found);
            let values: Vec<(String, String)> =
                names.into_iter().map(|n| (n, "v".to_string())).collect();
            let _ = params::bind(&sql, &found, &values);
        }
    }
}

/// 关键：任意字节偏移都不能让解析器 panic。
#[test]
fn scope_at_every_offset_never_panics() {
    for sql in corpus() {
        for dialect in DIALECTS {
            let cst = parse(&sql, dialect);
            // 遍历到 len+8，覆盖越界偏移。
            for offset in 0..=(sql.len() as u32 + 8) {
                let _ = cst.scope_at(offset);
                let _ = cst.qualifier_before(offset);
                let _ = cst.node_at(offset);
            }
            let _ = cst.diagnostics();
            // 也扫一遍 u32 边界值
            for offset in [0u32, 1, u32::MAX, u32::MAX - 1] {
                let _ = cst.scope_at(offset);
                let _ = cst.qualifier_before(offset);
                let _ = cst.node_at(offset);
            }
        }
    }
}

/// 参数与文本不同源时不能 panic（公共 API 的隐式契约）。
#[test]
fn bind_with_mismatched_text_never_panics() {
    let sql = "SELECT * FROM t WHERE a = :name";
    let tokens = tessera_sqlparse::cst::lexer::tokenize(sql, Dialect::MySql);
    let found = params::extract(sql, &tokens, Dialect::MySql);
    assert!(!found.is_empty(), "应解析出参数");
    // 换一段短得多的文本：区间必然越界。
    let values = vec![("name".to_string(), "'x'".to_string())];
    let _ = params::bind("SELECT 1", &found, &values);
    // 换一段多字节文本：区间可能落在字符中间。
    let _ = params::bind("中文中文中文中文中文中文中文中文中文中文中文中文", &found, &values);
}

/// 同一批 token 去切另一段文本，extract 不能 panic。
#[test]
fn extract_with_mismatched_text_never_panics() {
    let sql = "SELECT :name FROM t";
    let tokens = tessera_sqlparse::cst::lexer::tokenize(sql, Dialect::MySql);
    for other in ["", "短", "中文中文中文", "─😀─"] {
        let _ = params::extract(other, &tokens, Dialect::MySql);
    }
}
