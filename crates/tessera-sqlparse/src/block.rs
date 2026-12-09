//! `BEGIN ... END` 块栈。
//!
//! 对应 DBeaver `SQLScriptParser` 的 `curBlock` 链表。只有栈非空时，
//! 分隔符才被当作块内内容而不是语句边界。
//!
//! 与 DBeaver 的差异：DBeaver 用「`T_BLOCK_BEGIN` 紧跟 `T_BLOCK_END` 时
//! 把后者降级为 `T_UNKNOWN`」绕开 `END IF` / `END LOOP` 被拆成两个 token
//! 的问题；这里改成**先匹配多字结束词**（`block_end_compounds`），
//! 语义等价但不需要「降级」这种事后修补。

use crate::dialect::DialectConfig;
/// 块的身份。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BlockKind {
    /// 普通块（`BEGIN ... END`、`(...)`）。
    Regular,
    /// 块头块（`DECLARE`、`PACKAGE`）：等待其后的 `BEGIN` 把它转成实体块。
    Header,
}

/// 一个块。
#[derive(Debug, Clone)]
pub(crate) struct ScriptBlock {
    pub(crate) kind: BlockKind,
    /// 开启该块的词（`BEGIN`、`CASE`、`(` 等），用于 `CASE...END` 判定。
    pub(crate) begin_token: Option<&'static str>,
}

/// 块栈。
pub(crate) struct ScriptBlockStack {
    config: DialectConfig,
    stack: Vec<ScriptBlock>,
}

impl ScriptBlockStack {
    pub(crate) fn new(config: DialectConfig) -> Self {
        Self {
            config,
            stack: Vec::new(),
        }
    }

    /// 该方言是否声明了块边界或块头（都没有时无需扫描关键字）。
    pub(crate) fn is_configured(&self) -> bool {
        !self.config.block_bounds.is_empty() || !self.config.block_headers.is_empty()
    }

    /// 是否正处在块内部（分隔符不切分）。
    pub(crate) fn is_inside(&self) -> bool {
        !self.stack.is_empty()
    }

    /// 弹出栈顶块，返回它是否是 `CASE` 表达式块。
    ///
    /// DBeaver issue 40779：`CASE ... END` 是表达式不是控制块，
    /// 它的 `END` 不能被当成「语句块结束」去影响尾分隔符的保留逻辑。
    pub(crate) fn pop_is_case(&mut self) -> bool {
        self.stack
            .pop()
            .and_then(|block| block.begin_token)
            .is_some_and(|token| token.eq_ignore_ascii_case("CASE"))
    }

    /// 游标处若是块关键字，返回其字节长度并更新栈。
    ///
    /// 匹配顺序（顺序即语义）：
    /// 1. **多字结束词**（`END IF` 等）——必须优先，否则 `END` 会先命中。
    /// 2. 块起止词对。
    /// 3. 块头词。
    ///
    /// `delimiter` 是当前分隔符：`END$$` 里的 `$` 属于标识符字符，
    /// 但紧跟分隔符时 `END` 仍然要算独立词（MySQL 的 `DELIMITER $$` 场景）。
    ///
    /// `next_word_after` 用于识别 `BEGIN;` 事务语句（DBeaver #7821）：
    /// 传入 `begin` 词的长度，返回该词之后是否紧跟分隔符。
    pub(crate) fn match_word(
        &mut self,
        bytes: &[u8],
        delimiter: &[u8],
        last_keyword: Option<&str>,
        next_word_after: impl Fn(usize) -> Option<bool>,
    ) -> Option<usize> {
        // 1. 多字结束词：先匹配，避免 `END IF` 被 `END` 抢先。
        //
        // 这些词是**中性**的——既不压栈也不弹栈。原因：
        // `IF ... THEN` / `WHILE ... DO` / `LOOP` / `REPEAT` / `CASE` 在
        // MySQL 里没有对应的压栈动作（`IF(` 还是函数），只有裸 `END`
        // 才关闭 `BEGIN` 块。若在此弹栈，`END IF` 会把过程体的 BEGIN 块
        // 提前关掉，后面的 `;` 就切分了。
        for compound in self.config.block_end_compounds {
            if let Some(len) = compound_at(bytes, compound, delimiter) {
                // `END CASE` 关闭的是 `CASE` 块。`CASE` 压过栈，若把
                // `END CASE` 当纯中性词，后面的 `END` 会去关 CASE、留下
                // 未闭合的 BEGIN，整段脚本被合并成一条语句。
                if compound.eq_ignore_ascii_case("END CASE") {
                    let closes_case = self.stack.last().is_some_and(|block| {
                        block
                            .begin_token
                            .is_some_and(|token| token.eq_ignore_ascii_case("CASE"))
                    });
                    if closes_case {
                        self.stack.pop();
                    }
                }
                return Some(len);
            }
        }

        // 2. 块起止词对。
        for (begin, end) in self.config.block_bounds {
            if word_at(bytes, begin.as_bytes(), delimiter) {
                // DBeaver #7821：`BEGIN` 后紧跟分隔符时它是事务语句，不是块开始。
                let is_transaction = next_word_after(begin.len()) == Some(true);
                if !is_transaction {
                    // `DECLARE ... BEGIN ... END`：BEGIN 把头块转成实体块。
                    self.promote_header(last_keyword);
                    self.stack.push(ScriptBlock {
                        kind: BlockKind::Regular,
                        begin_token: Some(begin),
                    });
                }
                return Some(begin.len());
            }
            if word_at(bytes, end.as_bytes(), delimiter) {
                // `CASE ... END` 是表达式不是控制块（DBeaver 40779）：
                // 弹出但让调用方知道这不是真正的块结束。
                self.pop_is_case();
                return Some(end.len());
            }
        }

        // 3. `CASE`：SQL 里它总是以 `END` 收尾，压栈保证配对。
        //    弹出时 `pop_is_case()` 会告诉调用方这是表达式。
        if word_at(bytes, b"CASE", delimiter) {
            self.stack.push(ScriptBlock {
                kind: BlockKind::Regular,
                begin_token: Some("CASE"),
            });
            return Some(4);
        }

        // 3. 块头词。
        for header in self.config.block_headers {
            if word_at(bytes, header.as_bytes(), delimiter) {
                self.stack.push(ScriptBlock {
                    kind: BlockKind::Header,
                    begin_token: Some(header),
                });
                return Some(header.len());
            }
        }

        None
    }

    /// `BEGIN` 出现时把头块转成实体块（`DECLARE ... BEGIN ... END`）。
    ///
    /// 对应 DBeaver 的「header 块后面跟普通块且没有 inner-block-prefix 时先弹 header」。
    pub(crate) fn promote_header(&mut self, last_keyword: Option<&str>) {
        if self
            .stack
            .last()
            .is_some_and(|block| block.kind == BlockKind::Header)
        {
            let keep_header = self
                .config
                .inner_block_prefixes
                .iter()
                .any(|prefix| last_keyword.is_some_and(|kw| kw.eq_ignore_ascii_case(prefix)));
            if !keep_header {
                self.stack.pop();
            }
        }
    }

}

/// `bytes` 是否以独立单词 `word` 开头（大小写不敏感）。
///
/// `delimiter` 是当前分隔符：紧跟分隔符时也算词边界。
/// 这是 `END$$`（`DELIMITER $$` 下的过程体结束）能正确识别的前提。
pub(crate) fn word_at(bytes: &[u8], word: &[u8], delimiter: &[u8]) -> bool {
    if bytes.len() < word.len() || !bytes[..word.len()].eq_ignore_ascii_case(word) {
        return false;
    }
    let rest = &bytes[word.len()..];
    if rest.is_empty() {
        return true;
    }
    if rest.starts_with(delimiter) {
        return true;
    }
    !is_word_byte(rest[0])
}

/// `bytes` 是否以多字词 `phrase`（如 `END IF`）开头。
///
/// 词内空白可以是任意连续空白，词前后必须是边界。
pub(crate) fn compound_at(bytes: &[u8], phrase: &str, delimiter: &[u8]) -> Option<usize> {
    let mut cursor = 0usize;
    for (index, part) in phrase.split(' ').enumerate() {
        if index > 0 {
            let start = cursor;
            while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
            if cursor == start {
                return None;
            }
        }
        if !word_at(&bytes[cursor..], part.as_bytes(), delimiter) {
            return None;
        }
        cursor += part.len();
    }
    Some(cursor)
}

pub(crate) fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$'
}

/// `BEGIN` 之后（跳过空白）是否立刻是分隔符，用于识别 `BEGIN;` 事务语句。
pub(crate) fn starts_with_delimiter_after(bytes: &[u8], offset: usize) -> bool {
    bytes[offset..]
        .iter()
        .find(|byte| !byte.is_ascii_whitespace())
        .is_some_and(|byte| *byte == b';')
}