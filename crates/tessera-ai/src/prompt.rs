//! 提示词拼装：对齐 DBeaver `AIPromptAbstract` 的分段结构
//! （Instructions / Context / Output Format）。
//!
//! 四条硬规则来自 DBeaver 的 `AIPromptUtils`：
//! 严格用目标方言、不编造表与列、标识符按方言引用、结果放在 ```sql 代码块里。

use crate::context::RenderedContext;

/// 一次请求的意图。不同意图的 system prompt 差别只在「指令」段。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiTask {
    /// 自然语言 → SQL。
    Generate,
    /// 解释一段 SQL。
    Explain,
    /// 优化一段 SQL。
    Optimize,
    /// 按报错修复 SQL。
    Fix,
}

impl AiTask {
    pub fn as_str(self) -> &'static str {
        match self {
            AiTask::Generate => "generate",
            AiTask::Explain => "explain",
            AiTask::Optimize => "optimize",
            AiTask::Fix => "fix",
        }
    }
}

/// 一次请求需要的全部素材。
pub struct PromptInput<'a> {
    pub task: AiTask,
    pub dialect: &'a str,
    /// 标识符引用符，例如 MySQL 的反引号、PostgreSQL 的双引号。
    pub quote: &'a str,
    /// 用户当前编辑器里的 SQL（生成时是上下文，解释/优化/修复时是被处理对象）。
    pub sql: &'a str,
    /// 用户问题；修复模式下是报错信息。
    pub question: &'a str,
    pub context: &'a RenderedContext,
}

/// 拼出 system + user 两条消息。
pub fn build_messages(input: &PromptInput<'_>) -> (String, String) {
    let mut system = String::new();
    system.push_str("Instructions:\n");
    for line in task_instructions(input) {
        system.push_str("- ");
        system.push_str(&line);
        system.push('\n');
    }

    system.push_str("\nContext:\n");
    system.push_str(&format!("- SQL dialect: {}\n", input.dialect));
    if !input.quote.is_empty() {
        system.push_str(&format!("- Quote identifiers with {}\n", input.quote));
    }
    if input.context.is_empty() {
        system.push_str("- No schema information is available. Do not invent tables or columns.\n");
    } else {
        system.push_str("- Schema:\n");
        system.push_str(input.context.text.as_str());
        system.push('\n');
        if input.context.omitted > 0 {
            system.push_str(&format!(
                "- {} more tables were omitted for context length. Ask the user which table they mean rather than guessing.\n",
                input.context.omitted
            ));
        }
    }

    system.push_str("\nOutput Format:\n");
    system.push_str("- Put any explanation before the SQL code block.\n");
    system.push_str("- Provide the SQL in a fenced ```sql code block.\n");
    system.push_str("- Use the same language as the user for explanations.\n");

    let user = user_message(input);
    (system, user)
}

fn task_instructions(input: &PromptInput<'_>) -> Vec<String> {
    let mut lines = vec![
        String::from("You are Tessera's SQL assistant. Act as a database architect and SQL expert."),
        String::from("Stick strictly to the SQL dialect syntax."),
        String::from("Do not invent columns, tables, or data that aren't explicitly defined."),
    ];
    match input.task {
        AiTask::Generate => {
            lines.push(String::from(
                "Generate SQL that answers the request. If the request is ambiguous, state the assumption briefly, then give the query.",
            ));
            lines.push(String::from(
                "Prefer explicit column lists over SELECT *.",
            ));
        }
        AiTask::Explain => {
            lines.push(String::from(
                "Explain what the given SQL does, step by step. Do not rewrite it unless asked.",
            ));
            lines.push(String::from(
                "If you include SQL, put it in a separate code block from the explanation.",
            ));
        }
        AiTask::Optimize => {
            lines.push(String::from(
                "Point out performance problems and give an improved version of the SQL.",
            ));
            lines.push(String::from(
                "Only change what is necessary; keep the result set identical.",
            ));
        }
        AiTask::Fix => {
            lines.push(String::from(
                "The given SQL failed with the error below. Explain the cause briefly and give a corrected version.",
            ));
            lines.push(String::from(
                "Do not change the intent of the query; fix only what the error requires.",
            ));
        }
    }
    lines
}

fn user_message(input: &PromptInput<'_>) -> String {
    build_user_message(input.task, input.sql, input.question)
}

/// 多轮对话里表清单的一项：只有名字、类型和注释，列由模型用工具按需查。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatTable {
    pub name: String,
    /// `table` 或 `view`。
    pub kind: String,
    pub comment: Option<String>,
}

/// 多轮对话的 system 提示词素材。
pub struct ChatPrompt<'a> {
    pub dialect: &'a str,
    pub quote: &'a str,
    /// 目标库 / 模式。
    pub namespace: Option<&'a str>,
    pub tables: &'a [ChatTable],
    /// 因为上下文长度没有列出的表数。
    pub omitted: usize,
}

/// 拼多轮对话的 system 提示词。
///
/// 与单次生成的区别：不带列定义，只给表清单。列信息由模型通过
/// `describe_table` 按需获取，提示词更小，也不会把没用的表喂给模型。
pub fn build_chat_system(prompt: &ChatPrompt<'_>) -> String {
    let mut system = String::new();
    system.push_str("Instructions:\n");
    for line in [
        "You are Tessera's SQL assistant. Act as a database architect and SQL expert.",
        "Stick strictly to the SQL dialect syntax.",
        "Do not invent columns, tables, or data that aren't explicitly defined.",
        "This is an ongoing conversation: later messages may refer to earlier ones.",
        "You may call tools. Call describe_table before writing a query that uses a table whose columns you have not seen yet in this conversation.",
        "run_query only runs read-only SELECT statements and the user approves each one before it runs. Use it to check data or verify assumptions; never try to change data.",
    ] {
        system.push_str("- ");
        system.push_str(line);
        system.push('\n');
    }

    system.push_str("\nContext:\n");
    system.push_str(&format!("- SQL dialect: {}\n", prompt.dialect));
    if !prompt.quote.is_empty() {
        system.push_str(&format!("- Quote identifiers with {}\n", prompt.quote));
    }
    if let Some(namespace) = prompt.namespace.filter(|value| !value.is_empty()) {
        system.push_str(&format!("- Schema: {namespace}\n"));
    }
    match prompt.tables {
        [] => system.push_str(
            "- No table list is available yet. Call list_tables before guessing table names.\n",
        ),
        tables => {
            system.push_str("- Tables (name, kind, comment):\n");
            for table in tables {
                system.push_str(&format!("  - {} ({})", table.name, table.kind));
                if let Some(comment) = table.comment.as_deref().map(str::trim) {
                    if !comment.is_empty() {
                        // 注释里的换行会把清单拆断，压成一行。
                        system.push_str(&format!(": {}", comment.replace(['\r', '\n'], " ")));
                    }
                }
                system.push('\n');
            }
            if prompt.omitted > 0 {
                system.push_str(&format!(
                    "- {} more tables were omitted for context length. Call list_tables to see them.\n",
                    prompt.omitted
                ));
            }
        }
    }

    system.push_str("\nOutput Format:\n");
    system.push_str("- Put any explanation before the SQL code block.\n");
    system.push_str("- Provide the SQL in a fenced ```sql code block.\n");
    system.push_str("- Use the same language as the user for explanations.\n");
    system
}

/// 拼一条用户消息。四种意图的格式与单次生成相同：生成时带上编辑器里的 SQL 作为上下文，
/// 解释 / 优化 / 修复时带上被处理的 SQL 和报错。
pub fn build_user_message(task: AiTask, sql: &str, question: &str) -> String {
    match task {
        AiTask::Generate => {
            let mut message = String::new();
            if !sql.trim().is_empty() {
                message.push_str("Current SQL in the editor (context):\n```sql\n");
                message.push_str(sql.trim());
                message.push_str("\n```\n\n");
            }
            message.push_str("Request:\n");
            message.push_str(question.trim());
            message
        }
        AiTask::Explain | AiTask::Optimize => {
            let mut message = String::new();
            if !question.trim().is_empty() {
                message.push_str(question.trim());
                message.push_str("\n\n");
            }
            message.push_str("SQL:\n```sql\n");
            message.push_str(sql.trim());
            message.push_str("\n```");
            message
        }
        AiTask::Fix => {
            format!(
                "SQL:\n```sql\n{}\n```\n\nError:\n{}",
                sql.trim(),
                question.trim()
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_system_lists_tables_without_columns() {
        let tables = vec![
            ChatTable {
                name: String::from("orders"),
                kind: String::from("table"),
                comment: Some(String::from("订单\n主表")),
            },
            ChatTable {
                name: String::from("v_users"),
                kind: String::from("view"),
                comment: None,
            },
        ];
        let system = build_chat_system(&ChatPrompt {
            dialect: "PostgreSQL",
            quote: "\"",
            namespace: Some("shop"),
            tables: &tables,
            omitted: 3,
        });
        assert!(system.contains("SQL dialect: PostgreSQL"));
        assert!(system.contains("Schema: shop"));
        assert!(system.contains("  - orders (table): 订单 主表"));
        assert!(system.contains("  - v_users (view)\n"));
        assert!(system.contains("3 more tables were omitted"));
        // 列定义不进提示词，由工具按需查。
        assert!(!system.contains("CREATE TABLE"));
        assert!(system.contains("describe_table"));
    }

    #[test]
    fn chat_system_without_tables_tells_the_model_to_list_them() {
        let system = build_chat_system(&ChatPrompt {
            dialect: "SQLite",
            quote: "\"",
            namespace: None,
            tables: &[],
            omitted: 0,
        });
        assert!(system.contains("Call list_tables before guessing"));
        assert!(!system.contains("Schema:"));
    }

    #[test]
    fn user_message_fix_carries_the_error() {
        let message = build_user_message(AiTask::Fix, "SELECT nope", "column \"nope\" does not exist");
        assert!(message.contains("```sql\nSELECT nope\n```"));
        assert!(message.contains("Error:\ncolumn \"nope\" does not exist"));
        let generate = build_user_message(AiTask::Generate, "", "最近 7 天的订单");
        assert!(!generate.contains("Current SQL in the editor"));
        assert!(generate.ends_with("最近 7 天的订单"));
    }

    fn input<'a>(task: AiTask, context: &'a RenderedContext) -> PromptInput<'a> {
        PromptInput {
            task,
            dialect: "MySQL",
            quote: "`",
            sql: "SELECT * FROM users",
            question: "统计每天的订单数",
            context,
        }
    }

    #[test]
    fn system_prompt_has_three_sections() {
        let context = RenderedContext::default();
        let (system, _) = build_messages(&input(AiTask::Generate, &context));
        assert!(system.contains("Instructions:"));
        assert!(system.contains("Context:"));
        assert!(system.contains("Output Format:"));
        assert!(system.contains("SQL dialect: MySQL"));
    }

    #[test]
    fn empty_context_tells_model_not_to_invent() {
        let context = RenderedContext::default();
        let (system, _) = build_messages(&input(AiTask::Generate, &context));
        assert!(system.contains("Do not invent tables or columns"));
    }

    #[test]
    fn truncated_context_warns_about_omitted_tables() {
        let context = RenderedContext {
            text: String::from("CREATE TABLE t (id INT);"),
            included: 1,
            omitted: 7,
        };
        let (system, _) = build_messages(&input(AiTask::Generate, &context));
        assert!(system.contains("7 more tables were omitted"));
    }

    #[test]
    fn explain_puts_sql_in_user_message() {
        let context = RenderedContext::default();
        let (_, user) = build_messages(&input(AiTask::Explain, &context));
        assert!(user.contains("SELECT * FROM users"));
        assert!(user.contains("```sql"));
    }

    #[test]
    fn fix_message_contains_error() {
        let context = RenderedContext::default();
        let mut input = input(AiTask::Fix, &context);
        input.question = "Unknown column 'foo'";
        let (_, user) = build_messages(&input);
        assert!(user.contains("Unknown column 'foo'"));
        assert!(user.contains("SELECT * FROM users"));
    }

    #[test]
    fn generate_includes_editor_sql_as_context() {
        let context = RenderedContext::default();
        let (_, user) = build_messages(&input(AiTask::Generate, &context));
        assert!(user.contains("Current SQL in the editor"));
        assert!(user.contains("统计每天的订单数"));
    }
}
