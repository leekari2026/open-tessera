//! smart delimiter：把被错误切碎的片段重新合并成完整语句。
//!
//! 对应 DBeaver `SQLScriptParser` 内部类 `ScriptElementContinuationDetector`。
//!
//! 为什么需要它：MySQL 的存储过程体里 `DECLARE x;` 后面的分号是**真实分隔符**，
//! 切分器无从知道它属于过程体——除非用户写了 `DELIMITER`。DBeaver 的做法是
//! 切完之后再合并：如果一段片段不以分隔符结束，且下一段片段「不像语句开头」，
//! 就把它们拼回去。
//!
//! Tessera 的 MySQL 方言已经启用 `BEGIN/END` 块保护（见 `dialect.rs`），
//! 正常情况下轮不到合并。但块保护有盲区（例如 `DECLARE` 出现在 `BEGIN` 之前、
//! 或过程体语法超出预期），合并作为**第二道保险**保留。

use crate::dialect::{Dialect, DialectConfig};

/// 切分出的原始片段。
#[derive(Debug, Clone)]
pub(crate) struct Fragment {
    /// 片段正文（已去掉首尾空白）。
    pub(crate) text: String,
    /// 1-based 起始行号。
    pub(crate) start_line: usize,
    /// 在原文中的字节起点。
    pub(crate) start: usize,
    /// 在原文中的字节终点（不含分隔符）。
    pub(crate) end: usize,
    /// 片段原文后面是否紧跟着分隔符。
    pub(crate) ends_with_delimiter: bool,
}

impl Fragment {
    /// 把 `next` 拼到当前片段末尾，保留当前片段的起点与行号。
    pub(crate) fn append(&mut self, next: Fragment) {
        self.text.push('\n');
        self.text.push_str(&next.text);
        self.end = next.end;
        self.ends_with_delimiter = next.ends_with_delimiter;
    }
}

/// 合并片段。
///
/// 规则严格对齐 DBeaver `findSmartStatementEnding`：**当前片段不以分隔符结束**
/// 且下一片段不像语句开头时继续合并。
///
/// 「不以分隔符结束」这个前提很关键：片段后面有分隔符说明切分器认为语句已经
/// 完整，此时再合并会把 `CREATE DATABASE ...;` 和 `USE ...;` 粘成一条。
/// MySQL 无 `DELIMITER` 的存储过程由块栈（`BEGIN/END`）保证不被切碎，
/// 不依赖这里的合并。
pub(crate) fn merge(fragments: Vec<Fragment>, dialect: Dialect) -> Vec<Fragment> {
    if fragments.is_empty() {
        return fragments;
    }
    let config = dialect.config();
    let mut out: Vec<Fragment> = Vec::with_capacity(fragments.len());
    let mut iter = fragments.into_iter();

    let Some(mut current) = iter.next() else {
        return out;
    };

    for next in iter {
        // 当前片段以分隔符结束 → 它是完整语句，不合并。
        if current.ends_with_delimiter {
            out.push(std::mem::replace(&mut current, next));
            continue;
        }

        // 纯注释/空白片段不是语句的一部分，不能并进前一条。
        if !has_code(&next.text, &config) {
            out.push(std::mem::replace(&mut current, next));
            continue;
        }

        // 当前片段不以分隔符结束：被切碎了（缺少 `DELIMITER` 的过程体）。
        // 若下一片段确实像一条新语句开头，说明切分点是对的，不合并；
        // 否则继续合并（DBeaver 的 `findSmartStatementEnding` 语义）。
        if starts_like_statement(&next.text, &config) {
            out.push(std::mem::replace(&mut current, next));
            continue;
        }
        current.append(next);
    }
    out.push(current);
    out
}

/// 片段里是否有真实代码（不是纯注释/空白）。
fn has_code(text: &str, config: &DialectConfig) -> bool {
    first_code_keyword(text, config).is_some()
}

/// 一段 SQL 是否「像一条语句的开头」。
///
/// 取第一个非注释关键字，判断它是否在该方言的语句起始关键字集里。
pub(crate) fn starts_like_statement(text: &str, config: &DialectConfig) -> bool {
    let Some(keyword) = first_code_keyword(text, config) else {
        return false;
    };
    let keyword = keyword.to_ascii_uppercase();
    config
        .block_headers
        .iter()
        .chain(config.block_bounds.iter().map(|(begin, _)| begin))
        .chain(config.transaction_keywords.iter())
        .chain(config.execute_keywords.iter())
        .chain(config.query_keywords.iter())
        .chain(config.dml_keywords.iter())
        .chain(config.ddl_keywords.iter())
        .chain(config.session_keywords.iter())
        .any(|candidate| candidate.eq_ignore_ascii_case(&keyword))
}

/// 取第一个真实代码的关键字（跳过前导注释与空白）。
fn first_code_keyword(text: &str, config: &DialectConfig) -> Option<String> {
    let bytes = text.as_bytes();
    let mut i = 0usize;
    let mut line = 1usize;
    while i < bytes.len() {
        let c = bytes[i];
        match c {
            b'-' if i + 1 < bytes.len() && bytes[i + 1] == b'-' => {
                i = crate::lexer::skip_line_comment(bytes, i, &mut line);
            }
            b'#' if config.hash_line_comment => {
                i = crate::lexer::skip_line_comment(bytes, i, &mut line);
            }
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'*' => {
                // 可执行注释 `/*!...*/` 是代码，不是注释。
                if matches!(bytes.get(i + 2), Some(b'!') | Some(b'+')) {
                    break;
                }
                i = crate::lexer::skip_block_comment(
                    bytes,
                    i,
                    &mut line,
                    config.nested_block_comments,
                );
            }
            _ if c.is_ascii_whitespace() => i += 1,
            _ => break,
        }
    }
    if i >= bytes.len() {
        return None;
    }
    let start = i;
    while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
        i += 1;
    }
    if start == i {
        return None;
    }
    Some(text[start..i].to_string())
}