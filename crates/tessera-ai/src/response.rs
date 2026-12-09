//! 模型输出解析：把 Markdown 回复拆成「解释文本 + SQL 代码块」。
//!
//! 对应 DBeaver 的 `AITextUtils.splitIntoChunks` / `extractCode`。
//! 前端拿到的 `sql` 直接进编辑器，`explanation` 显示在面板里。

/// 一段解析结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedReply {
    /// 代码块之外的说明文字（已去掉首尾空白）。
    pub explanation: String,
    /// 第一个 ```sql / ``` 代码块的内容；没有则为空。
    pub sql: String,
    /// 所有代码块拼起来（多语句脚本用）。
    pub all_sql: String,
}

impl ParsedReply {
    pub fn has_sql(&self) -> bool {
        !self.sql.trim().is_empty()
    }
}

/// 解析模型回复。
///
/// 代码块识别规则与 DBeaver 一致：以 ``` 开头的行开启块，
/// 下一行 ``` 结束；语言标记（`sql` / `mysql` / `postgresql`）忽略。
pub fn parse_reply(text: &str) -> ParsedReply {
    let mut explanation = String::new();
    let mut blocks: Vec<String> = Vec::new();
    let mut current: Option<String> = None;

    for line in text.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            match current.take() {
                Some(block) => blocks.push(block.trim().to_string()),
                None => current = Some(String::new()),
            }
            continue;
        }
        match current.as_mut() {
            Some(block) => {
                block.push_str(line);
                block.push('\n');
            }
            None => {
                explanation.push_str(line);
                explanation.push('\n');
            }
        }
    }
    // 模型忘了闭合代码块：把剩余内容当作最后一块。
    if let Some(block) = current {
        if !block.trim().is_empty() {
            blocks.push(block.trim().to_string());
        }
    }

    let sql = blocks.first().cloned().unwrap_or_default();
    let all_sql = blocks.join("\n");
    ParsedReply {
        explanation: explanation.trim().to_string(),
        sql,
        all_sql,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_explanation_and_sql_block() {
        let reply = "这个查询按天统计订单数。\n\n```sql\nSELECT DATE(created_at) AS d, COUNT(*) FROM orders GROUP BY d;\n```\n";
        let parsed = parse_reply(reply);
        assert_eq!(parsed.explanation, "这个查询按天统计订单数。");
        assert!(parsed.sql.starts_with("SELECT DATE(created_at)"));
        assert!(parsed.sql.ends_with(';'));
    }

    #[test]
    fn sql_without_fence_is_treated_as_explanation() {
        // 没有代码块时不猜：宁可让用户看到原文，也不把说明文字塞进编辑器。
        let parsed = parse_reply("SELECT 1;");
        assert!(!parsed.has_sql());
        assert_eq!(parsed.explanation, "SELECT 1;");
    }

    #[test]
    fn multiple_blocks_are_joined() {
        let reply = "分两步：\n```sql\nCREATE TABLE t (id INT);\n```\n然后：\n```sql\nINSERT INTO t VALUES (1);\n```";
        let parsed = parse_reply(reply);
        assert!(parsed.all_sql.contains("CREATE TABLE"));
        assert!(parsed.all_sql.contains("INSERT INTO"));
        assert_eq!(parsed.sql, "CREATE TABLE t (id INT);");
        assert!(parsed.explanation.contains("分两步"));
    }

    #[test]
    fn unclosed_block_is_still_captured() {
        let parsed = parse_reply("说明\n```sql\nSELECT 1");
        assert_eq!(parsed.sql, "SELECT 1");
        assert_eq!(parsed.explanation, "说明");
    }

    #[test]
    fn language_tag_is_ignored() {
        let parsed = parse_reply("```mysql\nSELECT 1;\n```");
        assert_eq!(parsed.sql, "SELECT 1;");
    }
}
