//! 词法辅助：跳过字符串、标识符、注释、dollar-quote。
//!
//! 所有函数都按**字节**推进、只在命中 UTF-8 边界时整体拷贝，
//! 保证中文注释/中文标识符不会被切断。行号只在遇到 `\n` 时累加。

/// 跳过引号包裹的字面量或标识符，返回结束位置（开引号之后）。
///
/// - `backslash`：字符串里是否支持 `\'` 转义（MySQL / ClickHouse）。
/// - 连续两个引号视为转义（`''`、`""`、`` `` ``）。
pub(crate) fn skip_quoted(
    bytes: &[u8],
    mut i: usize,
    quote: u8,
    backslash: bool,
    line: &mut usize,
) -> usize {
    i += 1;
    while i < bytes.len() {
        let c = bytes[i];
        if c == b'\n' {
            *line += 1;
        }
        if backslash && c == b'\\' && i + 1 < bytes.len() {
            if bytes[i + 1] == b'\n' {
                *line += 1;
            }
            i += 2;
            continue;
        }
        if c == quote {
            if i + 1 < bytes.len() && bytes[i + 1] == quote {
                i += 2;
                continue;
            }
            return i + 1;
        }
        i += 1;
    }
    i
}

/// 跳过 `[...]` 方括号标识符（MSSQL / SQLite）。
pub(crate) fn skip_bracket_identifier(bytes: &[u8], mut i: usize, line: &mut usize) -> usize {
    i += 1;
    while i < bytes.len() {
        let c = bytes[i];
        if c == b'\n' {
            *line += 1;
        }
        if c == b']' {
            if i + 1 < bytes.len() && bytes[i + 1] == b']' {
                i += 2;
                continue;
            }
            return i + 1;
        }
        i += 1;
    }
    i
}

/// 跳行注释，返回到行尾之后（含换行）。
pub(crate) fn skip_line_comment(bytes: &[u8], mut i: usize, line: &mut usize) -> usize {
    while i < bytes.len() {
        if bytes[i] == b'\n' {
            *line += 1;
            return i + 1;
        }
        i += 1;
    }
    i
}

/// 跳块注释。
///
/// `nested` 为真时按深度配对（ClickHouse / PostgreSQL / T-SQL 的 `/* /* */ */`），
/// 为假时遇到第一个 `*/` 就结束（MySQL / SQLite）。
pub(crate) fn skip_block_comment(
    bytes: &[u8],
    mut i: usize,
    line: &mut usize,
    nested: bool,
) -> usize {
    i += 2;
    let mut depth = 1usize;
    while i < bytes.len() {
        if bytes[i] == b'\n' {
            *line += 1;
        }
        if i + 1 < bytes.len() {
            if nested && bytes[i] == b'/' && bytes[i + 1] == b'*' {
                depth += 1;
                i += 2;
                continue;
            }
            if bytes[i] == b'*' && bytes[i + 1] == b'/' {
                depth -= 1;
                if depth == 0 {
                    return i + 2;
                }
                i += 2;
                continue;
            }
        }
        i += 1;
    }
    bytes.len()
}

/// PostgreSQL `$tag$ ... $tag$`。返回结束位置；不是 dollar-quote 时返回 `None`。
pub(crate) fn skip_dollar_quoted(bytes: &[u8], start: usize, line: &mut usize) -> Option<usize> {
    let mut j = start + 1;
    while j < bytes.len() {
        let c = bytes[j];
        if c == b'$' {
            break;
        }
        if !(c.is_ascii_alphanumeric() || c == b'_') {
            return None;
        }
        j += 1;
    }
    if j >= bytes.len() || bytes[j] != b'$' {
        return None;
    }
    let tag = &bytes[start..=j];
    let mut i = j + 1;
    while i + tag.len() <= bytes.len() {
        if bytes[i] == b'\n' {
            *line += 1;
        }
        if &bytes[i..i + tag.len()] == tag {
            return Some(i + tag.len());
        }
        i += 1;
    }
    Some(bytes.len())
}

/// `bytes` 是否以独立单词 `word` 开头（大小写不敏感）。
pub(crate) fn starts_with_word(bytes: &[u8], word: &[u8]) -> bool {
    bytes.len() > word.len()
        && bytes[..word.len()].eq_ignore_ascii_case(word)
        && bytes[word.len()].is_ascii_whitespace()
}

/// 这一段是否只有空白与注释（没有实际 SQL 代码）。
///
/// 判断 `DELIMITER` 是不是语句边界的客户端指令时用。只看空白不够：
/// `-- 建过程\nDELIMITER $$` 是最常见的写法（Navicat 导出、手写脚本都这样），
/// 注释头会让 `DELIMITER` 被判成普通标识符，整段脚本于是合并成一条语句
/// 原样发给服务器，MySQL 直接报语法错误。
///
/// 注释不构成语句，所以这里把行注释与块注释一起跳过。
pub(crate) fn is_blank(
    bytes: &[u8],
    mut i: usize,
    end: usize,
    hash_line_comment: bool,
    nested_block_comments: bool,
) -> bool {
    let end = end.min(bytes.len());
    let mut line = 0usize;
    while i < end {
        let c = bytes[i];
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if c == b'-' && i + 1 < end && bytes[i + 1] == b'-' {
            i = skip_line_comment(&bytes[..end], i, &mut line);
            continue;
        }
        if c == b'#' && hash_line_comment {
            i = skip_line_comment(&bytes[..end], i, &mut line);
            continue;
        }
        if c == b'/' && i + 1 < end && bytes[i + 1] == b'*' {
            i = skip_block_comment(&bytes[..end], i, &mut line, nested_block_comments);
            continue;
        }
        return false;
    }
    true
}

/// 解析 `DELIMITER $$` 这一行，返回新的分隔符；格式不对时返回 `None`。
pub(crate) fn delimiter_directive(line: &str, keyword: &str) -> Option<String> {
    let mut parts = line.split_whitespace();
    let first = parts.next()?;
    if !first.eq_ignore_ascii_case(keyword) {
        return None;
    }
    let delimiter = parts.next()?;
    if delimiter.is_empty() {
        return None;
    }
    Some(delimiter.to_string())
}