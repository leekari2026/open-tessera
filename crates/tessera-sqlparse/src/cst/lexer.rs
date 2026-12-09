//! 分词器：把 SQL 切成 token 序列，每个字节都归属于某个 token。
//!
//! 与语句切分器（`crate::lib::split_statements`）的区别：切分器只关心
//! 「语句边界在哪」，遇到字符串和注释整体跳过即可；分词器要为语法树服务，
//! 必须把空白、注释也保留成 token，否则「按偏移找节点」和「无损回写」都做不到。

use crate::dialect::{Dialect, DialectConfig};
use crate::cst::token::{Keyword, Punct, QuoteStyle, StringStyle, Token, TokenKind};
use crate::lexer;

/// 把整段 SQL 切成 token。
///
/// 返回的序列覆盖 `text` 的每个字节，相邻 token 首尾相接，没有空隙。
pub fn tokenize(text: &str, dialect: Dialect) -> Vec<Token> {
    let config = dialect.config();
    let bytes = text.as_bytes();
    let mut tokens = Vec::with_capacity(bytes.len() / 4);
    let mut i = 0usize;

    while i < bytes.len() {
        let start = i;
        let kind = next_token(bytes, i, &config);
        let end = advance(bytes, i, kind, &config);
        debug_assert!(end > i, "token must consume at least one byte at {i}");
        let end = end.max(i + 1).min(bytes.len());

        tokens.push(Token {
            start: start as u32,
            len: (end - start) as u32,
            kind,
        });
        i = end;
    }
    tokens
}

/// 识别从 `i` 开始的 token 类型。不推进位置。
fn next_token(bytes: &[u8], i: usize, config: &DialectConfig) -> TokenKind {
    let c = bytes[i];

    // 空白
    if c.is_ascii_whitespace() {
        return TokenKind::Whitespace;
    }

    // 行注释
    if c == b'-' && bytes.get(i + 1) == Some(&b'-') {
        return TokenKind::LineComment;
    }
    if config.hash_line_comment && c == b'#' {
        return TokenKind::LineComment;
    }

    // 块注释
    if c == b'/' && bytes.get(i + 1) == Some(&b'*') {
        return TokenKind::BlockComment;
    }

    // 字符串
    if c == b'\'' {
        return TokenKind::Str(if config.backslash_escapes {
            StringStyle::SingleBackslash
        } else {
            StringStyle::Single
        });
    }
    if config.dollar_quoted && c == b'$' {
        if let Some(style) = dollar_string_style(bytes, i) {
            return TokenKind::Str(style);
        }
    }

    // 引号标识符
    if c == b'"' {
        return TokenKind::QuotedIdent(QuoteStyle::Double);
    }
    if c == b'`' {
        return TokenKind::QuotedIdent(QuoteStyle::Backtick);
    }
    if c == b'[' {
        // `[` 在 MySQL / PostgreSQL 里是数组下标，只有 SQLite / MSSQL 当标识符。
        // 用「前面是否是标识符」区分：`a[1]` 是下标，`[x]` 是标识符。
        if looks_like_bracket_ident(bytes, i) {
            return TokenKind::QuotedIdent(QuoteStyle::Bracket);
        }
        return TokenKind::Punct(Punct::LBracket);
    }

    // 变量。`:` 只有后面紧跟标识符字符时才是命名参数（`:name`），
    // 否则是运算符（`::` 类型转换、`:=` 赋值）。
    if c == b'@' {
        return TokenKind::Variable;
    }
    if c == b':' && bytes.get(i + 1).is_some_and(|b| is_ident_start(*b)) {
        return TokenKind::Variable;
    }
    if c == b'$' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit) {
        return TokenKind::Variable;
    }

    // 数字
    if c.is_ascii_digit() {
        return TokenKind::Number;
    }
    // `.5` 这种以点开头的数字
    if c == b'.' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit) {
        return TokenKind::Number;
    }

    // 标识符 / 关键字
    if is_ident_start(c) {
        let end = ident_end(bytes, i);
        // 只有纯 ASCII 才可能是关键字；中文标识符直接当 Ident。
        let word = std::str::from_utf8(&bytes[i..end]).unwrap_or("");
        if word.is_ascii() {
            if let Some(keyword) = Keyword::from_ident(word, Dialect::MySql) {
                return TokenKind::Keyword(keyword);
            }
        }
        return TokenKind::Ident;
    }

    // 标点与运算符
    match c {
        b'(' => TokenKind::Punct(Punct::LParen),
        b')' => TokenKind::Punct(Punct::RParen),
        b']' => TokenKind::Punct(Punct::RBracket),
        b',' => TokenKind::Punct(Punct::Comma),
        b';' => TokenKind::Punct(Punct::Semicolon),
        b'.' => TokenKind::Punct(Punct::Dot),
        b'*' => TokenKind::Punct(Punct::Star),
        b'+' | b'-' | b'/' | b'%' | b'=' | b'<' | b'>' | b'!' | b'|' | b'&' | b'^' | b'~'
        | b':' => TokenKind::Operator,
        _ => TokenKind::Unknown,
    }
}

/// 返回该 token 的结束位置（不含）。
fn advance(bytes: &[u8], i: usize, kind: TokenKind, config: &DialectConfig) -> usize {
    match kind {
        TokenKind::Whitespace => {
            let mut j = i;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            j
        }
        TokenKind::LineComment => {
            let mut j = i;
            while j < bytes.len() && bytes[j] != b'\n' {
                j += 1;
            }
            j
        }
        TokenKind::BlockComment => {
            let mut line = 0usize;
            lexer::skip_block_comment(bytes, i, &mut line, config.nested_block_comments)
        }
        TokenKind::Str(StringStyle::Single) | TokenKind::Str(StringStyle::SingleBackslash) => {
            let backslash = matches!(kind, TokenKind::Str(StringStyle::SingleBackslash));
            let mut line = 0usize;
            lexer::skip_quoted(bytes, i, b'\'', backslash, &mut line)
        }
        TokenKind::Str(StringStyle::Dollar) => {
            let mut line = 0usize;
            lexer::skip_dollar_quoted(bytes, i, &mut line).unwrap_or(bytes.len())
        }
        TokenKind::QuotedIdent(QuoteStyle::Double) => {
            let mut line = 0usize;
            lexer::skip_quoted(bytes, i, b'"', false, &mut line)
        }
        TokenKind::QuotedIdent(QuoteStyle::Backtick) => {
            let mut line = 0usize;
            lexer::skip_quoted(bytes, i, b'`', false, &mut line)
        }
        TokenKind::QuotedIdent(QuoteStyle::Bracket) => {
            let mut line = 0usize;
            lexer::skip_bracket_identifier(bytes, i, &mut line)
        }
        TokenKind::Number => number_end(bytes, i),
        TokenKind::Ident | TokenKind::Keyword(_) => ident_end(bytes, i),
        TokenKind::Variable => variable_end(bytes, i),
        TokenKind::Operator => operator_end(bytes, i),
        TokenKind::Punct(_) => i + 1,
        TokenKind::Unknown => i + 1,
    }
}

/// 标识符的起始字节。允许非 ASCII，中文列名也是合法标识符。
fn is_ident_start(c: u8) -> bool {
    c.is_ascii_alphabetic() || c == b'_' || c >= 0x80
}

fn is_ident_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'$' || c >= 0x80
}

fn ident_end(bytes: &[u8], start: usize) -> usize {
    let mut j = start;
    while j < bytes.len() && is_ident_char(bytes[j]) {
        j += 1;
    }
    j.max(start + 1)
}

/// 数字：`123`、`1.5`、`1e10`、`0x1f`、`1_000`。
fn number_end(bytes: &[u8], start: usize) -> usize {
    let mut j = start;
    // 十六进制
    if bytes[j] == b'0' && matches!(bytes.get(j + 1), Some(b'x' | b'X')) {
        j += 2;
        while j < bytes.len() && (bytes[j].is_ascii_hexdigit() || bytes[j] == b'_') {
            j += 1;
        }
        return j;
    }
    let mut seen_dot = false;
    let mut seen_exp = false;
    while j < bytes.len() {
        let c = bytes[j];
        if c.is_ascii_digit() || c == b'_' {
            j += 1;
        } else if c == b'.' && !seen_dot && !seen_exp {
            seen_dot = true;
            j += 1;
        } else if (c == b'e' || c == b'E') && !seen_exp {
            // `1e10` / `1e+10`：后面必须是数字或正负号
            let next = bytes.get(j + 1).copied();
            let after_sign = if matches!(next, Some(b'+' | b'-')) {
                bytes.get(j + 2).copied()
            } else {
                next
            };
            if after_sign.is_some_and(|d| d.is_ascii_digit()) {
                seen_exp = true;
                j += 1;
                if matches!(bytes.get(j), Some(b'+' | b'-')) {
                    j += 1;
                }
            } else {
                break;
            }
        } else {
            break;
        }
    }
    j.max(start + 1)
}

/// 变量：`@x`、`@`、`:name`、`$1`。
fn variable_end(bytes: &[u8], start: usize) -> usize {
    let mut j = start + 1;
    if bytes[start] == b'@' && bytes.get(j) == Some(&b'@') {
        j += 1;
    }
    while j < bytes.len() && is_ident_char(bytes[j]) {
        j += 1;
    }
    j.max(start + 1)
}

/// 运算符：吞掉连续的多字符运算符（`<=`、`<>`、`!=`、`||`、`::`、`->>`）。
fn operator_end(bytes: &[u8], start: usize) -> usize {
    let mut j = start + 1;
    while j < bytes.len() && j - start < 4 && is_operator_char(bytes[j]) {
        // `--` 是注释开头，不能并进运算符
        if bytes[j] == b'-' && bytes.get(j.wrapping_sub(1)) == Some(&b'-') {
            return start + 1;
        }
        j += 1;
    }
    j
}

fn is_operator_char(c: u8) -> bool {
    matches!(
        c,
        b'+' | b'-' | b'*' | b'/' | b'%' | b'=' | b'<' | b'>' | b'!' | b'|' | b'&' | b'^' | b'~' | b':'
    )
}

/// `$tag$` / `$$` 的判定。返回 `None` 表示这个 `$` 不是 dollar-quote 开头。
fn dollar_string_style(bytes: &[u8], start: usize) -> Option<StringStyle> {
    let mut j = start + 1;
    while j < bytes.len() {
        let c = bytes[j];
        if c == b'$' {
            return Some(StringStyle::Dollar);
        }
        if !(c.is_ascii_alphanumeric() || c == b'_') {
            return None;
        }
        j += 1;
    }
    None
}

/// `[...]` 是否像标识符：内部不能有未转义的 `]`，且长度合理。
///
/// MySQL 的 `a[1]` 是数组下标，不该被当成标识符。区分办法是看方括号内
/// 是否只含标识符字符；下标里的数字也满足这个条件，所以再加一条：
/// 前面紧跟标识符时按下标处理。
fn looks_like_bracket_ident(bytes: &[u8], start: usize) -> bool {
    // 前一个非空白字节是标识符字符或 `]` → 这是下标
    let mut k = start;
    while k > 0 {
        k -= 1;
        let c = bytes[k];
        if c.is_ascii_whitespace() {
            continue;
        }
        if is_ident_char(c) || c == b']' {
            return false;
        }
        break;
    }
    let mut j = start + 1;
    while j < bytes.len() {
        if bytes[j] == b']' {
            return true;
        }
        if bytes[j] == b'\n' {
            return false;
        }
        j += 1;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(text: &str) -> Vec<TokenKind> {
        tokenize(text, Dialect::MySql)
            .into_iter()
            .filter(|t| !t.is_trivia())
            .map(|t| t.kind)
            .collect()
    }

    #[test]
    fn tokens_cover_every_byte() {
        let text = "SELECT a, 'x;y' FROM t -- tail\nWHERE b = 1;";
        let tokens = tokenize(text, Dialect::MySql);
        let mut cursor = 0u32;
        for token in &tokens {
            assert_eq!(token.start, cursor, "token 之间不能有间隙");
            cursor = token.end();
        }
        assert_eq!(cursor as usize, text.len(), "必须覆盖到文本末尾");
    }

    #[test]
    fn identifies_keywords_case_insensitively() {
        assert_eq!(
            kinds("select * from users"),
            vec![
                TokenKind::Keyword(Keyword::Select),
                TokenKind::Punct(Punct::Star),
                TokenKind::Keyword(Keyword::From),
                TokenKind::Ident,
            ]
        );
    }

    #[test]
    fn keeps_comment_and_whitespace_as_trivia() {
        // a / 空格 / 块注释 / 空格 / b
        let tokens = tokenize("a /* c */ b", Dialect::MySql);
        assert_eq!(tokens.len(), 5);
        assert_eq!(tokens[0].kind, TokenKind::Ident);
        assert!(matches!(tokens[1].kind, TokenKind::Whitespace));
        assert!(matches!(tokens[2].kind, TokenKind::BlockComment));
        assert!(matches!(tokens[3].kind, TokenKind::Whitespace));
        assert_eq!(tokens[4].kind, TokenKind::Ident);
        // 除了两个标识符，其余都是 trivia。
        assert_eq!(tokens.iter().filter(|t| !t.is_trivia()).count(), 2);
    }

    #[test]
    fn string_with_semicolon_is_one_token() {
        let tokens = tokenize("'a;b'", Dialect::MySql);
        assert_eq!(tokens.len(), 1);
        assert!(matches!(tokens[0].kind, TokenKind::Str(_)));
    }

    #[test]
    fn mysql_backslash_escape() {
        let tokens = tokenize(r"'a\'b'", Dialect::MySql);
        assert_eq!(tokens.len(), 1);
        // PostgreSQL 不认反斜杠转义，会在这里提前结束。
        let pg = tokenize(r"'a\'b'", Dialect::Postgres);
        assert!(pg.len() > 1);
    }

    #[test]
    fn dollar_quoted_body_is_one_token() {
        let tokens = tokenize("$$ a ; b $$", Dialect::Postgres);
        let nontrivia: Vec<_> = tokens.iter().filter(|t| !t.is_trivia()).collect();
        assert_eq!(nontrivia.len(), 1);
        assert!(matches!(nontrivia[0].kind, TokenKind::Str(StringStyle::Dollar)));
    }

    #[test]
    fn numbers_with_exponent_and_hex() {
        assert_eq!(kinds("1.5e10"), vec![TokenKind::Number]);
        assert_eq!(kinds("0xFF"), vec![TokenKind::Number]);
        assert_eq!(kinds("1_000"), vec![TokenKind::Number]);
    }

    #[test]
    fn identifiers_allow_unicode() {
        let tokens = tokenize("用户名", Dialect::MySql);
        assert_eq!(tokens.len(), 1);
        assert_eq!(tokens[0].kind, TokenKind::Ident);
        assert_eq!(&"用户名"[tokens[0].range()], "用户名");
    }

    #[test]
    fn quoted_identifiers() {
        assert!(matches!(
            kinds("`a b`")[0],
            TokenKind::QuotedIdent(QuoteStyle::Backtick)
        ));
        assert!(matches!(
            kinds("\"a b\"")[0],
            TokenKind::QuotedIdent(QuoteStyle::Double)
        ));
    }

    #[test]
    fn bracket_is_ident_at_start_but_index_after_identifier() {
        // 语句开头的 `[x]` 是标识符（SQL Server 风格）
        assert!(matches!(
            kinds("[x]")[0],
            TokenKind::QuotedIdent(QuoteStyle::Bracket)
        ));
        // `a[1]` 里的方括号是下标，不是标识符
        let tokens = kinds("a[1]");
        assert_eq!(tokens[0], TokenKind::Ident);
        assert_eq!(tokens[1], TokenKind::Punct(Punct::LBracket));
    }

    #[test]
    fn operators_are_grouped() {
        assert_eq!(kinds("<="), vec![TokenKind::Operator]);
        assert_eq!(kinds("::"), vec![TokenKind::Operator]);
        // `--` 是注释，不是两个减号
        let tokens = tokenize("a--b", Dialect::MySql);
        assert_eq!(tokens[0].kind, TokenKind::Ident);
        assert_eq!(tokens[1].kind, TokenKind::LineComment);
    }

    #[test]
    fn variables() {
        assert_eq!(kinds("@name"), vec![TokenKind::Variable]);
        assert_eq!(kinds(":param"), vec![TokenKind::Variable]);
        assert_eq!(kinds("$1"), vec![TokenKind::Variable]);
    }

    #[test]
    fn empty_input_yields_no_tokens() {
        assert!(tokenize("", Dialect::MySql).is_empty());
    }

    #[test]
    fn unterminated_string_consumes_to_end() {
        let text = "SELECT 'unclosed";
        let tokens = tokenize(text, Dialect::MySql);
        assert_eq!(tokens.last().unwrap().end() as usize, text.len());
    }
}