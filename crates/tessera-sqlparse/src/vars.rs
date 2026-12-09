//! 脚本变量：`@set` / `@unset` / `@echo` 指令与 `${name}` 展开。
//!
//! 对应 DBeaver 的脚本指令（`SQLCommandSet` 等）。变量只在这一批语句内有效：
//! 编辑器一次执行 = 一批语句，和 DBeaver 的脚本上下文一致。
//!
//! 字符串与注释里的 `${...}` 不展开——那里的文本属于数据，不是变量。

use std::collections::BTreeMap;

use crate::cst::lexer::tokenize;
use crate::cst::token::TokenKind;
use crate::dialect::Dialect;

/// 一批语句里的变量表。
#[derive(Debug, Default)]
pub struct ScriptVariables {
    vars: BTreeMap<String, String>,
}

/// 一条语句被指令处理之后的结果。
#[derive(Debug, PartialEq, Eq)]
pub enum StatementAction {
    /// 指令被消费掉，不需要执行。
    Consumed,
    /// 要执行的语句（可能做过变量替换）。
    Execute(String),
}

impl ScriptVariables {
    pub fn new() -> Self {
        Self::default()
    }

    /// 处理一条语句：先看是不是指令，否则展开变量后返回。
    pub fn apply(&mut self, statement: &str, dialect: Dialect) -> Result<StatementAction, String> {
        let trimmed = statement.trim();
        if let Some(rest) = strip_directive(trimmed, "@set") {
            let Some((name, value)) = rest.split_once('=') else {
                return Err(String::from("@set 需要写成「@set 变量 = 值」"));
            };
            let name = name.trim();
            if name.is_empty() {
                return Err(String::from("@set 缺少变量名"));
            }
            self.vars
                .insert(name.to_string(), unquote(value.trim()));
            return Ok(StatementAction::Consumed);
        }
        if let Some(rest) = strip_directive(trimmed, "@unset") {
            let name = rest.trim();
            if name.is_empty() {
                return Err(String::from("@unset 缺少变量名"));
            }
            self.vars.remove(name);
            return Ok(StatementAction::Consumed);
        }
        if let Some(rest) = strip_directive(trimmed, "@echo") {
            let text = self.substitute(rest.trim(), dialect)?;
            // 用一条 SELECT 把文本变成结果集里的消息行，前端不用另做通道。
            return Ok(StatementAction::Execute(format!(
                "SELECT '{}'",
                text.replace('\'', "''")
            )));
        }
        self.substitute(statement, dialect)
            .map(StatementAction::Execute)
    }

    /// 展开文本里的 `${name}`，跳过字符串与注释。
    pub fn substitute(&self, text: &str, dialect: Dialect) -> Result<String, String> {
        let tokens = tokenize(text, dialect);
        let mut out = String::with_capacity(text.len());
        let mut index = 0;
        while index < text.len() {
            // 落在字符串 / 注释里的位置原样复制。
            if let Some(token) = tokens
                .iter()
                .find(|token| token.start as usize <= index && index < token.end() as usize)
            {
                let end = token.end() as usize;
                if matches!(
                    token.kind,
                    TokenKind::Str(_)
                        | TokenKind::LineComment
                        | TokenKind::BlockComment
                        | TokenKind::QuotedIdent(_)
                ) {
                    out.push_str(&text[index..end.min(text.len())]);
                    index = end.min(text.len());
                    continue;
                }
            }
            if text[index..].starts_with("${") {
                let rest = &text[index + 2..];
                if let Some(close) = rest.find('}') {
                    let name = &rest[..close];
                    if !name.is_empty() {
                        let Some(value) = self.vars.get(name) else {
                            return Err(format!("未定义的脚本变量：{name}"));
                        };
                        out.push_str(value);
                        index += 2 + close + 1;
                        continue;
                    }
                }
            }
            let ch = text[index..].chars().next().unwrap_or_default();
            out.push(ch);
            index += ch.len_utf8();
        }
        Ok(out)
    }
}

/// 去掉语句开头的指令名（不区分大小写，后面必须是空白）。
fn strip_directive<'a>(statement: &'a str, name: &str) -> Option<&'a str> {
    let head = statement.get(..name.len())?;
    if !head.eq_ignore_ascii_case(name) {
        return None;
    }
    let rest = &statement[name.len()..];
    rest.starts_with(char::is_whitespace).then_some(rest)
}

/// `@set` 的值两侧有一对匹配的引号时去掉它们。
fn unquote(value: &str) -> String {
    let bytes = value.as_bytes();
    if bytes.len() >= 2 {
        let first = bytes[0];
        let last = bytes[bytes.len() - 1];
        if (first == b'\'' && last == b'\'') || (first == b'"' && last == b'"') {
            return value[1..value.len() - 1].to_string();
        }
    }
    value.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply_all(script: &[&str]) -> Result<Vec<String>, String> {
        let mut vars = ScriptVariables::new();
        let mut out = Vec::new();
        for statement in script {
            match vars.apply(statement, Dialect::Postgres)? {
                StatementAction::Consumed => {}
                StatementAction::Execute(text) => out.push(text),
            }
        }
        Ok(out)
    }

    #[test]
    fn set_and_use_variable() {
        let out = apply_all(&["@set limit = 10", "SELECT * FROM t LIMIT ${limit}"]).unwrap();
        assert_eq!(out, vec![String::from("SELECT * FROM t LIMIT 10")]);
    }

    #[test]
    fn quoted_value_loses_quotes() {
        let out = apply_all(&["@set city = 'Paris'", "SELECT '${city}'"]).unwrap();
        assert_eq!(out, vec![String::from("SELECT '${city}'")], "字符串里的不展开");
        let out = apply_all(&["@set city = 'Paris'", "SELECT ${city}"]).unwrap();
        assert_eq!(out, vec![String::from("SELECT Paris")]);
    }

    #[test]
    fn unset_removes_variable() {
        let err = apply_all(&["@set x = 1", "@unset x", "SELECT ${x}"])
            .expect_err("变量已删除，应报未定义");
        assert!(err.contains("未定义"), "{err}");
    }

    #[test]
    fn undefined_variable_is_an_error() {
        let err = apply_all(&["SELECT ${missing}"]).expect_err("应报未定义");
        assert!(err.contains("missing"), "{err}");
    }

    #[test]
    fn echo_becomes_a_select() {
        let out = apply_all(&["@echo hello"]).unwrap();
        assert_eq!(out, vec![String::from("SELECT 'hello'")]);
    }

    #[test]
    fn variables_inside_comments_are_not_expanded() {
        let out = apply_all(&["SELECT 1 -- ${missing}\n"]).unwrap();
        assert_eq!(out.len(), 1);
        assert!(out[0].contains("${missing}"));
    }

    #[test]
    fn set_requires_a_value() {
        let err = apply_all(&["@set broken"]).expect_err("应报格式错误");
        assert!(err.contains("@set"), "{err}");
    }
}
