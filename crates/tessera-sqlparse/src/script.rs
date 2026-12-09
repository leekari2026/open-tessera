//! 流式 SQL 脚本读取器。
//!
//! 「运行 SQL 文件」不能把整个文件读成一个 `String`：几百 MB 的转储在
//! webview 里要同时驻留多份副本（IPC 的 JSON、JS 字符串、编辑器文档树），
//! 直接把渲染进程撑爆（真实故障：导入大 SQL 时页面 `Out of Memory`）。
//!
//! 这里按块从 `BufRead` 读字节、逐条吐出语句，内存占用只和**单条语句**
//! 的大小有关，与文件总大小无关。切分规则与 [`crate::split_statements`]
//! 保持一致（引号、反引号、方括号标识符、注释、PG dollar-quote），
//! 额外支持 MySQL 客户端的 `DELIMITER` 指令——存储过程/触发器转储里常见。
//!
//! 字节层面处理，最后才做 UTF-8 有损解码：这样非 UTF-8 的脚本不会在读入
//! 阶段直接报错，也和「行号按 `\n` 计数」的直觉一致。

use std::io::BufRead;

use crate::block::{starts_with_delimiter_after, ScriptBlockStack};
use crate::{classify, Dialect, DialectConfig, Statement};

/// 默认单条语句上限。一条语句终究要整条发给服务端，超过这个量级说明
/// 切分可能出了问题（比如漏掉了 `DELIMITER`），报错比把内存吃光好。
pub const DEFAULT_MAX_STATEMENT_BYTES: usize = 256 * 1024 * 1024;

const DEFAULT_CHUNK: usize = 64 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ScanState {
    Normal,
    SingleQuote,
    DoubleQuote,
    Backtick,
    Bracket,
    LineComment,
    BlockComment,
    DollarQuote,
}

/// `$tag$` 的解析结果。
enum TagParse {
    Tag(Vec<u8>),
    NotTag,
    /// 缓冲区到末尾了，标签还没读完。
    NeedMore,
}

/// 按块读取并逐条切分 SQL 语句。
pub struct ScriptReader<R: BufRead> {
    reader: R,
    /// 方言的切分配置；与 [`crate::split_statements`] 共用同一份声明。
    config: DialectConfig,
    /// `BEGIN ... END` 块栈；块内的分隔符不切分。
    blocks: ScriptBlockStack,
    /// 未消费的字节窗口；已消费的前缀会随 `compact()` 丢弃。
    buf: Vec<u8>,
    /// 扫描游标（`buf` 内偏移）。
    cursor: usize,
    /// 当前语句在 `buf` 内的起点。
    stmt_start: usize,
    state: ScanState,
    dollar_tag: Vec<u8>,
    /// 进入 dollar-quote 后已匹配到标签的第几个字节。
    dollar_matched: usize,
    /// 块注释的嵌套深度（PostgreSQL / ClickHouse 等方言支持嵌套）。
    comment_depth: usize,
    /// 当前行号（1 基）。
    line: usize,
    /// 当前语句的起始行；0 表示还没遇到非空白字符。
    stmt_line: usize,
    eof: bool,
    finished: bool,
    bom_checked: bool,
    /// 当前语句里是否出现过真正的代码（非空白、非注释）。
    ///
    /// 纯注释的片段不能当语句发给服务端（MySQL 对 `-- 注释` 会报
    /// "Query was empty"），但 MySQL 的可执行注释 `/*!40101 ... */`
    /// 本身就是语句，要算作代码。
    has_code: bool,
    /// `buf` 之前已丢弃的字节数，用于把内部偏移换算成文件偏移。
    base_offset: u64,
    /// 读文件出错时只报一次。
    read_error: Option<String>,
    /// 当前分隔符，`DELIMITER` 指令可改。
    delimiter: Vec<u8>,
    max_statement_bytes: usize,
    chunk: usize,
    scratch: Vec<u8>,
}

impl<R: BufRead> ScriptReader<R> {
    pub fn new(reader: R, dialect: Dialect) -> Self {
        Self {
            reader,
            config: dialect.config(),
            blocks: ScriptBlockStack::new(dialect.config()),
            buf: Vec::with_capacity(DEFAULT_CHUNK * 2),
            cursor: 0,
            stmt_start: 0,
            state: ScanState::Normal,
            dollar_tag: Vec::new(),
            dollar_matched: 0,
            comment_depth: 0,
            line: 1,
            stmt_line: 0,
            eof: false,
            finished: false,
            bom_checked: false,
            has_code: false,
            base_offset: 0,
            read_error: None,
            delimiter: vec![b';'],
            max_statement_bytes: DEFAULT_MAX_STATEMENT_BYTES,
            chunk: DEFAULT_CHUNK,
            scratch: vec![0u8; DEFAULT_CHUNK],
        }
    }

    /// 调整每次从底层读取的字节数（测试用小块以覆盖跨块边界）。
    pub fn with_chunk(mut self, chunk: usize) -> Self {
        let chunk = chunk.max(1);
        self.chunk = chunk;
        self.scratch = vec![0u8; chunk];
        self
    }

    pub fn with_max_statement_bytes(mut self, max: usize) -> Self {
        self.max_statement_bytes = max.max(1);
        self
    }

    /// 已处理到的文件字节偏移，用于算进度。
    pub fn position(&self) -> u64 {
        self.base_offset + self.stmt_start as u64
    }

    /// 取下一条语句。`None` 表示文件读完。
    pub fn next_statement(&mut self) -> Option<Result<Statement, String>> {
        loop {
            if let Some(message) = self.read_error.take() {
                return Some(Err(message));
            }
            if self.cursor >= self.buf.len() {
                if self.eof {
                    return self.finish_tail();
                }
                if let Err(err) = self.fill() {
                    return Some(Err(err));
                }
                continue;
            }
            // 多字符记号（分隔符、`--`、`*/`、`DELIMITER`）要能看到足够的前瞻字节。
            let lookahead = match self.config.delimiter_redefiner {
                Some(keyword) => self.delimiter.len().max(keyword.len() + 1),
                None => self.delimiter.len().max(2),
            };
            if self.cursor + lookahead > self.buf.len() && !self.eof {
                if let Err(err) = self.fill() {
                    return Some(Err(err));
                }
                continue;
            }
            if self.max_statement_bytes > 0
                && self.cursor.saturating_sub(self.stmt_start) > self.max_statement_bytes
            {
                return Some(Err(format!(
                    "第 {} 行开始的单条语句超过 {} MB，可能缺少分隔符或 DELIMITER 指令",
                    self.stmt_line.max(1),
                    self.max_statement_bytes / (1024 * 1024)
                )));
            }
            match self.state {
                ScanState::Normal => {
                    if let Some(keyword) = self.config.delimiter_redefiner {
                        if self.at_word(keyword.as_bytes()) && self.only_whitespace_so_far() {
                            match self.read_delimiter_directive() {
                                Some(Ok(())) => continue,
                                Some(Err(err)) => return Some(Err(err)),
                                None => {
                                    if let Err(err) = self.fill() {
                                        return Some(Err(err));
                                    }
                                    continue;
                                }
                            }
                        }
                    }
                    let byte = self.buf[self.cursor];
                    if self.delimiter_matches() {
                        // 块内部（`BEGIN ... END`）的分隔符属于过程体，不切分。
                        if self.blocks.is_inside() {
                            self.has_code = true;
                            self.cursor += self.delimiter.len();
                            continue;
                        }
                        if let Some(result) = self.emit() {
                            return Some(result);
                        }
                        continue;
                    }
                    if byte.is_ascii_whitespace() {
                        if byte == b'\n' {
                            self.line += 1;
                        }
                        self.cursor += 1;
                        continue;
                    }
                    if self.stmt_line == 0 {
                        self.stmt_line = self.line;
                    }
                    // 块起止关键字：只有整词才计入配对。
                    if self.blocks.is_configured() && byte.is_ascii_alphabetic() {
                        let rest = &self.buf[self.cursor..];
                        let after = |offset: usize| Some(starts_with_delimiter_after(rest, offset));
                        let delimiter = self.delimiter.clone();
                        if let Some(len) = self.blocks.match_word(rest, &delimiter, None, after) {
                            self.has_code = true;
                            self.cursor += len;
                            continue;
                        }
                    }
                    match byte {
                        b'\'' => {
                            self.has_code = true;
                            self.state = ScanState::SingleQuote;
                            self.cursor += 1;
                        }
                        b'"' => {
                            self.has_code = true;
                            self.state = ScanState::DoubleQuote;
                            self.cursor += 1;
                        }
                        b'`' => {
                            self.has_code = true;
                            self.state = ScanState::Backtick;
                            self.cursor += 1;
                        }
                        b'[' => {
                            self.has_code = true;
                            self.state = ScanState::Bracket;
                            self.cursor += 1;
                        }
                        b'-' if self.peek(1) == Some(b'-') => {
                            self.state = ScanState::LineComment;
                            self.cursor += 2;
                        }
                        b'#' if self.config.hash_line_comment => {
                            self.state = ScanState::LineComment;
                            self.cursor += 1;
                        }
                        b'/' if self.peek(1) == Some(b'*') => {
                            // `/*!...*/` / `/*+...*/` 是 MySQL 的可执行注释，
                            // mysqldump 用它写 `SET` 语句和优化器提示。
                            if matches!(self.peek(2), Some(b'!') | Some(b'+')) {
                                self.has_code = true;
                            }
                            self.state = ScanState::BlockComment;
                            self.comment_depth = 1;
                            self.cursor += 2;
                        }
                        b'$' if self.config.dollar_quoted => match self.parse_dollar_tag() {
                            TagParse::Tag(tag) => {
                                self.has_code = true;
                                self.dollar_tag = tag;
                                self.dollar_matched = 0;
                                self.state = ScanState::DollarQuote;
                                self.cursor += self.dollar_tag.len();
                            }
                            TagParse::NotTag => {
                                self.has_code = true;
                                self.cursor += 1;
                            }
                            TagParse::NeedMore => {
                                if let Err(err) = self.fill() {
                                    return Some(Err(err));
                                }
                                continue;
                            }
                        },
                        _ => {
                            self.has_code = true;
                            self.cursor += 1;
                        }
                    }
                }
                ScanState::SingleQuote => {
                    let byte = self.buf[self.cursor];
                    if byte == b'\n' {
                        self.line += 1;
                    }
                    if self.config.backslash_escapes && byte == b'\\' && self.peek(1).is_some() {
                        if self.peek(1) == Some(b'\n') {
                            self.line += 1;
                        }
                        self.cursor += 2;
                        continue;
                    }
                    if byte == b'\'' {
                        if self.peek(1) == Some(b'\'') {
                            self.cursor += 2;
                            continue;
                        }
                        self.state = ScanState::Normal;
                    }
                    self.cursor += 1;
                }
                ScanState::DoubleQuote => {
                    let byte = self.buf[self.cursor];
                    if byte == b'\n' {
                        self.line += 1;
                    }
                    // MySQL 的双引号字符串同样吃反斜杠转义（`"a\"b"`）。
                    if self.config.backslash_escapes && byte == b'\\' && self.peek(1).is_some() {
                        if self.peek(1) == Some(b'\n') {
                            self.line += 1;
                        }
                        self.cursor += 2;
                        continue;
                    }
                    if byte == b'"' {
                        if self.peek(1) == Some(b'"') {
                            self.cursor += 2;
                            continue;
                        }
                        self.state = ScanState::Normal;
                    }
                    self.cursor += 1;
                }
                ScanState::Backtick => {
                    let byte = self.buf[self.cursor];
                    if byte == b'\n' {
                        self.line += 1;
                    }
                    if byte == b'`' {
                        if self.peek(1) == Some(b'`') {
                            self.cursor += 2;
                            continue;
                        }
                        self.state = ScanState::Normal;
                    }
                    self.cursor += 1;
                }
                ScanState::Bracket => {
                    let byte = self.buf[self.cursor];
                    if byte == b'\n' {
                        self.line += 1;
                    }
                    if byte == b']' {
                        if self.peek(1) == Some(b']') {
                            self.cursor += 2;
                            continue;
                        }
                        self.state = ScanState::Normal;
                    }
                    self.cursor += 1;
                }
                ScanState::LineComment => {
                    if self.buf[self.cursor] == b'\n' {
                        self.line += 1;
                        self.state = ScanState::Normal;
                    }
                    self.cursor += 1;
                }
                ScanState::BlockComment => {
                    let byte = self.buf[self.cursor];
                    if byte == b'\n' {
                        self.line += 1;
                    }
                    // PostgreSQL / ClickHouse 的块注释可以嵌套：`/* a /* b */ c */`。
                    // 只认第一个 `*/` 会把注释后半段当 SQL 执行。
                    if self.config.nested_block_comments
                        && byte == b'/'
                        && self.peek(1) == Some(b'*')
                    {
                        self.comment_depth += 1;
                        self.cursor += 2;
                        continue;
                    }
                    if byte == b'*' && self.peek(1) == Some(b'/') {
                        self.comment_depth = self.comment_depth.saturating_sub(1);
                        self.cursor += 2;
                        if self.comment_depth == 0 {
                            self.state = ScanState::Normal;
                        }
                        continue;
                    }
                    self.cursor += 1;
                }
                ScanState::DollarQuote => {
                    let byte = self.buf[self.cursor];
                    if byte == b'\n' {
                        self.line += 1;
                    }
                    if byte == self.dollar_tag[self.dollar_matched] {
                        self.dollar_matched += 1;
                        self.cursor += 1;
                        if self.dollar_matched == self.dollar_tag.len() {
                            self.state = ScanState::Normal;
                            self.dollar_matched = 0;
                        }
                        continue;
                    }
                    // 失配：已匹配的前缀本身可能包含下一个标签的首字节，
                    // 这里退回一位重新比对，避免漏掉 `$x$$x$` 这类紧邻写法。
                    if self.dollar_matched > 0 {
                        self.dollar_matched = 0;
                        continue;
                    }
                    self.cursor += 1;
                }
            }
        }
    }

    fn fill(&mut self) -> Result<(), String> {
        if self.eof {
            return Ok(());
        }
        loop {
            match self.reader.read(&mut self.scratch) {
                Ok(0) => {
                    self.eof = true;
                    self.check_bom();
                    return Ok(());
                }
                Ok(n) => {
                    self.buf.extend_from_slice(&self.scratch[..n]);
                    self.check_bom();
                    return Ok(());
                }
                Err(ref err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(err) => {
                    self.eof = true;
                    let message = format!("读取 SQL 文件失败: {err}");
                    self.read_error = Some(message.clone());
                    return Err(message);
                }
            }
        }
    }

    /// 去掉 UTF-8 BOM，否则第一条语句会带上不可见字符。
    fn check_bom(&mut self) {
        if self.bom_checked || self.base_offset > 0 || self.stmt_start > 0 {
            return;
        }
        if self.buf.len() < 3 {
            return;
        }
        self.bom_checked = true;
        if self.buf.starts_with(&[0xEF, 0xBB, 0xBF]) {
            self.buf.drain(..3);
            self.cursor = self.cursor.saturating_sub(3);
        }
    }

    fn peek(&self, offset: usize) -> Option<u8> {
        self.buf.get(self.cursor + offset).copied()
    }

    /// 游标处是否是 `word`（ASCII 大小写不敏感），且后面跟着空白。
    fn at_word(&self, word: &[u8]) -> bool {
        if self.cursor + word.len() >= self.buf.len() {
            return false;
        }
        let candidate = &self.buf[self.cursor..self.cursor + word.len()];
        if !candidate.eq_ignore_ascii_case(word) {
            return false;
        }
        self.buf[self.cursor + word.len()].is_ascii_whitespace()
    }

    /// 游标之前（本语句内）是否只有空白与注释。`DELIMITER` 只有在语句边界上
    /// 才是客户端指令，出现在语句中间就是普通标识符。
    ///
    /// 注释也要放行：脚本开头的 `-- 建过程` 后紧跟 `DELIMITER $$` 是常见写法，
    /// 只认空白会把它当标识符，整段脚本合并成一条下发。
    fn only_whitespace_so_far(&self) -> bool {
        crate::lexer::is_blank(
            &self.buf,
            self.stmt_start,
            self.cursor,
            self.config.hash_line_comment,
            self.config.nested_block_comments,
        )
    }

    fn delimiter_matches(&self) -> bool {
        let end = self.cursor + self.delimiter.len();
        end <= self.buf.len() && self.buf[self.cursor..end] == self.delimiter[..]
    }

    /// `DELIMITER $$` 这类客户端指令：改分隔符并整行丢弃，不作为语句执行。
    /// 返回 `None` 表示这一行还没读全，需要补数据。
    fn read_delimiter_directive(&mut self) -> Option<Result<(), String>> {
        let line_end = self.buf[self.cursor..].iter().position(|byte| *byte == b'\n');
        let Some(offset) = line_end else {
            if self.eof {
                // 文件末尾没有换行，整行就是指令。
            } else {
                return None;
            }
            let offset = self.buf.len() - self.cursor;
            return Some(self.apply_delimiter_directive(offset));
        };
        Some(self.apply_delimiter_directive(offset))
    }

    fn apply_delimiter_directive(&mut self, line_len: usize) -> Result<(), String> {
        let line = &self.buf[self.cursor..self.cursor + line_len];
        let text = String::from_utf8_lossy(line);
        let mut parts = text.split_whitespace();
        let _keyword = parts.next();
        let delimiter = parts.next().unwrap_or("").trim();
        if delimiter.is_empty() {
            let keyword = self.config.delimiter_redefiner.unwrap_or("DELIMITER");
            return Err(format!("第 {} 行的 {keyword} 指令缺少分隔符", self.line));
        }
        self.delimiter = delimiter.as_bytes().to_vec();
        self.cursor += line_len;
        if self.peek(0) == Some(b'\n') {
            self.cursor += 1;
            self.line += 1;
        }
        self.stmt_start = self.cursor;
        self.stmt_line = 0;
        Ok(())
    }

    fn parse_dollar_tag(&self) -> TagParse {
        let mut index = self.cursor + 1;
        while index < self.buf.len() {
            let byte = self.buf[index];
            if byte == b'$' {
                // 至少 `$$` 两个字符才算标签。
                let tag = self.buf[self.cursor..=index].to_vec();
                return TagParse::Tag(tag);
            }
            if !(byte.is_ascii_alphanumeric() || byte == b'_') {
                return TagParse::NotTag;
            }
            index += 1;
        }
        if self.eof {
            TagParse::NotTag
        } else {
            TagParse::NeedMore
        }
    }

    /// 遇到分隔符：吐出当前语句（可能为空），并把游标推到分隔符之后。
    fn emit(&mut self) -> Option<Result<Statement, String>> {
        let raw_end = self.cursor;
        let raw = &self.buf[self.stmt_start..raw_end];
        let start_line = self.stmt_line.max(1);
        let has_code = self.has_code;
        let sql = String::from_utf8_lossy(raw).trim().to_string();
        let start = self.base_offset as usize + self.stmt_start;
        let end = start + sql.len();
        self.cursor += self.delimiter.len();
        self.stmt_start = self.cursor;
        self.stmt_line = 0;
        self.state = ScanState::Normal;
        self.has_code = false;
        self.compact();
        if sql.is_empty() || !has_code {
            return None;
        }
        let kind = classify(&sql);
        Some(Ok(Statement {
            sql,
            start_line,
            kind,
            start,
            end,
        }))
    }

    fn finish_tail(&mut self) -> Option<Result<Statement, String>> {
        if self.finished {
            return None;
        }
        self.finished = true;
        let raw = &self.buf[self.stmt_start..];
        let start_line = self.stmt_line.max(1);
        let has_code = self.has_code;
        let sql = String::from_utf8_lossy(raw).trim().to_string();
        let start = self.base_offset as usize + self.stmt_start;
        let end = start + sql.len();
        if sql.is_empty() || !has_code {
            return None;
        }
        let kind = classify(&sql);
        Some(Ok(Statement {
            sql,
            start_line,
            kind,
            start,
            end,
        }))
    }

    /// 丢弃已消费的前缀，把内存钉在「一个块 + 一条语句」的量级。
    fn compact(&mut self) {
        if self.stmt_start == 0 {
            return;
        }
        self.buf.drain(..self.stmt_start);
        self.base_offset += self.stmt_start as u64;
        self.cursor -= self.stmt_start;
        self.stmt_start = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn collect(sql: &str, dialect: Dialect, chunk: usize) -> Vec<String> {
        let mut reader = ScriptReader::new(Cursor::new(sql.as_bytes()), dialect).with_chunk(chunk);
        let mut out = Vec::new();
        while let Some(item) = reader.next_statement() {
            out.push(item.expect("语句应能解析").sql);
        }
        out
    }

    #[test]
    fn splits_across_chunk_boundaries() {
        let sql = "SELECT 'a;b' AS x; SELECT 2;";
        for chunk in 1..sql.len() + 2 {
            assert_eq!(
                collect(sql, Dialect::Sqlite, chunk),
                vec!["SELECT 'a;b' AS x", "SELECT 2"],
                "chunk={chunk}"
            );
        }
    }

    #[test]
    fn ignores_comments_and_quotes() {
        let sql = "-- 注释; 仍在注释\nSELECT 1;\n/* 块注释; */ SELECT `a;b`, \"c;d\" FROM t;";
        for chunk in 1..sql.len() + 2 {
            assert_eq!(
                collect(sql, Dialect::MySql, chunk),
                vec![
                    "-- 注释; 仍在注释\nSELECT 1",
                    "/* 块注释; */ SELECT `a;b`, \"c;d\" FROM t"
                ],
                "chunk={chunk}"
            );
        }
    }

    #[test]
    fn handles_dollar_quote_across_chunks() {
        let sql = "CREATE FUNCTION f() RETURNS void AS $body$ BEGIN; END $body$ LANGUAGE plpgsql; SELECT 1;";
        for chunk in 1..sql.len() + 2 {
            assert_eq!(
                collect(sql, Dialect::Postgres, chunk).len(),
                2,
                "chunk={chunk}"
            );
        }
    }

    #[test]
    fn nested_block_comments_do_not_leak_code() {
        let sql = "/* outer /* inner */ SELECT 1; */\nSELECT 2;";
        for chunk in 1..sql.len() + 2 {
            assert_eq!(
                collect(sql, Dialect::Postgres, chunk),
                vec!["/* outer /* inner */ SELECT 1; */\nSELECT 2"],
                "嵌套块注释里的 SELECT 不能被执行 (chunk={chunk})"
            );
        }
    }

    #[test]
    fn mysql_double_quoted_strings_honor_backslash_escapes() {
        let sql = "SELECT \"a\\\";b\"; SELECT 2;";
        let statements = collect(sql, Dialect::MySql, 3);
        assert_eq!(statements.len(), 2, "实际: {statements:#?}");
        assert!(statements[0].contains("\"a\\\";b\""));
        assert_eq!(statements[1], "SELECT 2");
    }

    #[test]
    fn handles_mysql_delimiter_directive() {
        let sql = "CREATE PROCEDURE p()\nBEGIN\n  SELECT 1;\nEND$$\nDELIMITER ;\nSELECT 2;";
        let script = format!("DELIMITER $$\n{sql}");
        let statements = collect(&script, Dialect::MySql, 7);
        assert_eq!(statements.len(), 2, "实际: {statements:#?}");
        assert!(statements[0].contains("CREATE PROCEDURE"));
        assert_eq!(statements[1], "SELECT 2");
    }

    #[test]
    fn tracks_line_numbers() {
        let sql = "SELECT 1;\n\nSELECT 2;";
        let mut reader = ScriptReader::new(Cursor::new(sql.as_bytes()), Dialect::Generic);
        let first = reader.next_statement().unwrap().unwrap();
        let second = reader.next_statement().unwrap().unwrap();
        assert_eq!(first.start_line, 1);
        assert_eq!(second.start_line, 3);
    }

    #[test]
    fn strips_utf8_bom() {
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice(b"SELECT 1;");
        let mut reader = ScriptReader::new(Cursor::new(bytes), Dialect::Generic).with_chunk(2);
        assert_eq!(reader.next_statement().unwrap().unwrap().sql, "SELECT 1");
    }

    #[test]
    fn reports_oversized_statement() {
        let sql = "INSERT INTO t VALUES (1),(2),(3),(4),(5);";
        let mut reader = ScriptReader::new(Cursor::new(sql.as_bytes()), Dialect::Generic)
            .with_chunk(4)
            .with_max_statement_bytes(8);
        let first = reader.next_statement().unwrap();
        assert!(first.is_err(), "超过上限应报错");
    }

    #[test]
    fn empty_script_yields_nothing() {
        assert!(collect("   \n\n -- 只有注释\n", Dialect::Generic, 3).is_empty());
    }

    /// mysqldump 用 `/*!40101 SET ... */;` 写版本相关的 SET，这些是可执行语句。
    #[test]
    fn keeps_mysql_executable_comments() {
        let sql = "/*!40101 SET NAMES utf8mb4 */;\n-- 普通注释\nSELECT 1;";
        let statements = collect(sql, Dialect::MySql, 5);
        assert_eq!(statements.len(), 2, "实际: {statements:#?}");
        assert!(statements[0].contains("SET NAMES utf8mb4"));
        assert_eq!(statements[1], "-- 普通注释\nSELECT 1");
    }

    /// `DELIMITER` 出现在语句中间时是普通标识符，不能当指令吃掉。
    #[test]
    fn delimiter_mid_statement_is_not_a_directive() {
        let sql = "SELECT 1 AS DELIMITER x; SELECT 2;";
        let statements = collect(sql, Dialect::MySql, 4);
        assert_eq!(statements.len(), 2, "实际: {statements:#?}");
    }

    #[test]
    fn reports_position_for_progress() {
        let sql = "SELECT 1;\nSELECT 2;\n";
        let mut reader = ScriptReader::new(Cursor::new(sql.as_bytes()), Dialect::Generic);
        let _ = reader.next_statement().unwrap().unwrap();
        assert!(reader.position() >= 9);
    }
}
