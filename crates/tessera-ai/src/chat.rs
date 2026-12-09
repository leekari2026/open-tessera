//! 多轮对话与工具调用。
//!
//! 模型可以在一轮回复里请求调用工具（查看表结构、执行只读查询）。流程是：
//! 请求 → 模型要求调用工具 → 宿主执行并把结果作为 `tool` 消息追加 → 再次请求，
//! 直到模型给出最终文本，或达到轮数上限。上限那一轮不再声明工具，
//! 模型只能根据已有信息作答，循环一定会结束。
//!
//! 这里不知道数据库的存在：工具怎么执行由 [`ToolHost`] 的实现决定。

use crate::client::{ChatMessage, ChatOutput, StreamSink, ToolCall, ToolSpec};
use crate::error::{AiError, Result};
use serde_json::{json, Value};

/// 一轮对话里最多执行多少批工具调用。
pub const MAX_TOOL_ROUNDS: usize = 6;

/// 历史消息的字符预算：超出的部分从最早的对话开始丢。
///
/// 各家模型的上下文窗口差别很大，这里按字符保守估计（约为常见窗口的一成），
/// system 提示词和最新一轮不计入。
pub const HISTORY_CHAR_BUDGET: usize = 48_000;

/// 一次模型请求：`tools` 为 `false` 时这一轮不声明工具。
pub type ModelFn<'a> = dyn FnMut(&[ChatMessage], bool) -> Result<ChatOutput> + 'a;

/// 工具的执行方。
pub trait ToolHost {
    /// 执行一次调用。`call.function.arguments` 是模型给出的 JSON 文本，
    /// `call.id` 用来把结果和这次调用对应起来。
    /// 返回给模型的结果文本（通常是 JSON）；`Err` 的内容会原样告诉模型。
    fn call_tool(&mut self, call: &ToolCall) -> std::result::Result<String, String>;
}

/// 对话过程的回调。文本增量沿用 [`StreamSink`]。
pub trait ChatSink: StreamSink {
    /// 模型请求了一次工具调用。
    fn on_tool_call(&mut self, call: &ToolCall);
    /// 工具执行完毕；`summary` 是给界面看的一句话。
    fn on_tool_result(&mut self, call: &ToolCall, ok: bool, summary: &str);
}

/// 声明助手可用的三个工具。
pub fn tool_specs() -> Vec<ToolSpec> {
    vec![
        ToolSpec::function(
            "list_tables",
            "List the tables and views available in the current database. Call this before guessing table names.",
            json!({"type": "object", "properties": {}, "required": []}),
        ),
        ToolSpec::function(
            "describe_table",
            "Show the columns of one table or view: name, type, nullability, key and comment. Call it before writing a query that uses the table.",
            json!({
                "type": "object",
                "properties": {
                    "table": {"type": "string", "description": "Table or view name exactly as returned by list_tables."}
                },
                "required": ["table"]
            }),
        ),
        ToolSpec::function(
            "run_query",
            "Run one read-only SELECT query against the database and return up to 200 rows. Only queries are allowed; the user sees the SQL and confirms it before it runs. Use it to check data or verify assumptions instead of guessing.",
            json!({
                "type": "object",
                "properties": {
                    "sql": {"type": "string", "description": "A single SELECT statement in the database's SQL dialect."}
                },
                "required": ["sql"]
            }),
        ),
    ]
}

/// 把一段文本编码成 JSON 字符串，放进工具结果里。
pub fn json_string(text: &str) -> String {
    Value::String(text.to_string()).to_string()
}

/// 从工具参数（JSON 文本）里取一个字符串字段；缺失或不是字符串时返回 `None`。
pub fn argument(arguments: &str, name: &str) -> Option<String> {
    serde_json::from_str::<Value>(arguments)
        .ok()?
        .get(name)?
        .as_str()
        .map(str::to_string)
}

/// 解析工具参数，尽量容忍模型的小毛病。
///
/// 常见的两种：把 JSON 包在 ```` ```json ```` 围栏里，或前后带一句解释。
/// 两种都能剥出来；实在不是 JSON 时返回明确的错误，模型下一轮可以自己改对
/// （比只说「缺少参数」更容易纠正）。
pub fn parse_tool_arguments(arguments: &str) -> std::result::Result<Value, String> {
    let text = arguments.trim();
    if text.is_empty() {
        return Ok(Value::Object(serde_json::Map::new()));
    }
    if let Ok(value) = serde_json::from_str::<Value>(text) {
        return if value.is_object() {
            Ok(value)
        } else {
            Err(String::from("工具参数必须是一个 JSON 对象"))
        };
    }
    // 代码围栏：```json … ``` 或 ``` … ```。
    let mut inner = text;
    for fence in ["```json", "```JSON", "```"] {
        if let Some(rest) = inner.strip_prefix(fence) {
            inner = rest;
            break;
        }
    }
    let inner = inner.strip_suffix("```").unwrap_or(inner).trim();
    if let Ok(value) = serde_json::from_str::<Value>(inner) {
        if value.is_object() {
            return Ok(value);
        }
    }
    // 前后夹带文字：取第一个 `{` 到最后一个 `}`。
    if let (Some(start), Some(end)) = (inner.find('{'), inner.rfind('}')) {
        if start < end {
            return match serde_json::from_str::<Value>(&inner[start..=end]) {
                Ok(value) if value.is_object() => Ok(value),
                Ok(_) => Err(String::from("工具参数必须是一个 JSON 对象")),
                Err(error) => Err(format!(
                    "工具参数不是合法的 JSON（{error}），请重新调用并只输出一个 JSON 对象"
                )),
            };
        }
    }
    Err(String::from(
        "工具参数不是合法的 JSON，请重新调用并只输出一个 JSON 对象",
    ))
}

/// 跑完一轮对话：`messages` 是进入这一轮之前的完整历史（第一条是 system），
/// 返回这一轮新增的消息（助手回复与工具结果），调用方把它们追加进历史。
pub fn run_chat(
    model: &mut ModelFn<'_>,
    messages: &mut Vec<ChatMessage>,
    host: &mut dyn ToolHost,
    sink: &mut dyn ChatSink,
    cancel: &crate::client::CancelToken,
) -> Result<Vec<ChatMessage>> {
    let mut added = Vec::new();
    let mut round = 0usize;
    // 达到上限后模型仍要求调用工具：第一次告诉它上限已到并再问一次；
    // 如果它还不肯作答，就不再继续，避免死循环。
    let mut refused_once = false;
    loop {
        if cancel.is_cancelled() {
            return Err(AiError::Cancelled);
        }
        // 到达上限的轮次不再声明工具：模型只能根据已有信息作答。
        let with_tools = round < MAX_TOOL_ROUNDS;
        let output = model(messages, with_tools)?;
        let calls = output.tool_calls.clone();
        let assistant = ChatMessage::assistant(output.content, calls.clone());
        messages.push(assistant.clone());
        added.push(assistant);
        if calls.is_empty() {
            return Ok(added);
        }
        for call in calls {
            let content = if with_tools {
                if cancel.is_cancelled() {
                    return Err(AiError::Cancelled);
                }
                sink.on_tool_call(&call);
                match host.call_tool(&call) {
                    Ok(content) => {
                        sink.on_tool_result(&call, true, &result_summary(&content));
                        content
                    }
                    Err(error) => {
                        sink.on_tool_result(&call, false, &error);
                        json!({ "error": error }).to_string()
                    }
                }
            } else {
                if refused_once {
                    return Err(AiError::Response(String::from(
                        "模型在工具调用达到上限后仍然要求调用工具，已停止",
                    )));
                }
                refused_once = true;
                sink.on_tool_result(&call, false, "已达到本次对话的工具调用上限");
                json!({
                    "error": "Tool call limit reached for this turn. Answer from the information you already have."
                })
                .to_string()
            };
            let tool = ChatMessage::tool(&call.id, content);
            messages.push(tool.clone());
            added.push(tool);
        }
        round += 1;
    }
}

/// 工具结果给界面看的一句话。
fn result_summary(content: &str) -> String {
    match serde_json::from_str::<Value>(content) {
        Ok(Value::Object(map)) => {
            if let Some(rows) = map.get("row_count").and_then(Value::as_u64) {
                let truncated = if map.get("truncated").and_then(Value::as_bool) == Some(true) {
                    "（已截断）"
                } else {
                    ""
                };
                return format!("{rows} 行{truncated}");
            }
            if let Some(tables) = map.get("tables").and_then(Value::as_array) {
                return format!("{} 张表", tables.len());
            }
            if let Some(columns) = map.get("columns").and_then(Value::as_array) {
                return format!("{} 列", columns.len());
            }
            String::from("完成")
        }
        _ => String::from("完成"),
    }
}

/// 把历史裁到预算内。
///
/// system 提示词和最后一组消息（最新一条用户消息及其后的内容）总是保留；
/// 从最早的对话开始，按「一条用户消息到下一条用户消息之前」为一组整组丢弃，
/// 这样助手的工具调用和对应的结果不会只剩一半。
pub fn trim_history(messages: &mut Vec<ChatMessage>, budget: usize) -> usize {
    let Some(first) = messages.first() else {
        return 0;
    };
    let system = usize::from(matches!(first, ChatMessage::System { .. }));
    let total: usize = messages[system..].iter().map(ChatMessage::char_len).sum();
    if total <= budget {
        return 0;
    }
    let is_user = |message: &ChatMessage| matches!(message, ChatMessage::User { .. });
    // 最近两轮始终保留：从倒数第二条用户消息开始不许删。
    let user_indexes: Vec<usize> = messages
        .iter()
        .enumerate()
        .filter(|(index, message)| *index > system && is_user(message))
        .map(|(index, _)| index)
        .collect();
    let protect_from = if user_indexes.len() >= 2 {
        user_indexes[user_indexes.len() - 2]
    } else {
        user_indexes.first().copied().unwrap_or(messages.len())
    };
    let mut removed = 0;
    let mut used = total;
    while used > budget {
        let Some(end) = messages[system + 1..]
            .iter()
            .position(is_user)
            .map(|offset| system + 1 + offset)
        else {
            break;
        };
        if end > protect_from {
            break;
        }
        used -= messages[system..end].iter().map(ChatMessage::char_len).sum::<usize>();
        messages.drain(system..end);
        removed += end - system;
    }
    if removed > 0
        && !messages.iter().any(|message| {
            matches!(message, ChatMessage::User { content } if content.starts_with("（更早的对话已截断"))
        })
    {
        messages.insert(
            system,
            ChatMessage::user(
                "（更早的对话已截断，请不要让用户重复之前已经说过的内容；需要时直接继续。）",
            ),
        );
    }
    removed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::CancelToken;

    /// 按脚本回答的模型：每次请求弹出一条预设结果，并记下收到的消息。
    struct Scripted(Vec<ChatOutput>, Vec<(usize, bool)>);

    impl Scripted {
        fn run(
            mut self,
            messages: &mut Vec<ChatMessage>,
            host: &mut dyn ToolHost,
            sink: &mut dyn ChatSink,
        ) -> (Result<Vec<ChatMessage>>, Vec<(usize, bool)>) {
            let seen = &mut self.1;
            let mut model = |input: &[ChatMessage], with_tools: bool| {
                seen.push((input.len(), with_tools));
                Ok(self.0.remove(0))
            };
            let result = run_chat(&mut model, messages, host, sink, &CancelToken::new());
            (result, self.1)
        }
    }

    fn call(id: &str, name: &str, arguments: &str) -> ToolCall {
        ToolCall {
            id: id.to_string(),
            kind: String::from("function"),
            function: crate::client::FunctionCall {
                name: name.to_string(),
                arguments: arguments.to_string(),
            },
        }
    }

    #[derive(Default)]
    struct Recorder {
        calls: Vec<(String, String)>,
        events: Vec<String>,
    }

    impl ToolHost for Recorder {
        fn call_tool(&mut self, call: &ToolCall) -> std::result::Result<String, String> {
            let name = call.function.name.as_str();
            let arguments = call.function.arguments.as_str();
            self.calls.push((name.to_string(), arguments.to_string()));
            match name {
                "list_tables" => Ok(json!({ "tables": ["orders"] }).to_string()),
                "describe_table" => Ok(json!({"columns": [{"name": "id"}, {"name": "amt"}]})
                    .to_string()),
                "run_query" if argument(arguments, "sql").as_deref() == Some("SELECT fail") => {
                    Err(String::from("用户拒绝执行这条查询"))
                }
                _ => Ok(json!({"row_count": 3}).to_string()),
            }
        }
    }

    impl StreamSink for Recorder {
        fn on_delta(&mut self, _text: &str) -> bool {
            true
        }
    }

    impl ChatSink for Recorder {
        fn on_tool_call(&mut self, call: &ToolCall) {
            self.events.push(format!("call:{}", call.function.name));
        }

        fn on_tool_result(&mut self, _call: &ToolCall, ok: bool, summary: &str) {
            self.events.push(format!("result:{ok}:{summary}"));
        }
    }

    fn history() -> Vec<ChatMessage> {
        vec![ChatMessage::system("s"), ChatMessage::user("u")]
    }

    #[test]
    fn plain_answer_adds_one_assistant_message() {
        let mut messages = history();
        let mut host = Recorder::default();
        let mut sink = Recorder::default();
        let (result, seen) = Scripted(vec![ChatOutput::text("hello")], Vec::new())
            .run(&mut messages, &mut host, &mut sink);
        let added = result.unwrap();
        assert_eq!(added.len(), 1);
        assert_eq!(messages.len(), 3);
        assert_eq!(messages.last().unwrap().content(), "hello");
        // 第一轮就声明工具。
        assert_eq!(seen, vec![(2, true)]);
        assert!(host.calls.is_empty());
    }

    #[test]
    fn tool_calls_are_executed_and_fed_back() {
        let mut messages = history();
        let mut host = Recorder::default();
        let mut sink = Recorder::default();
        let script = vec![
            ChatOutput {
                content: String::from("先看结构。"),
                tool_calls: vec![
                    call("a", "list_tables", "{}"),
                    call("b", "describe_table", r#"{"table": "orders"}"#),
                ],
                usage: None,
            },
            ChatOutput {
                content: String::new(),
                tool_calls: vec![call("c", "run_query", r#"{"sql": "SELECT 1"}"#)],
                usage: None,
            },
            ChatOutput::text("这是答案。"),
        ];
        let (result, seen) = Scripted(script, Vec::new()).run(&mut messages, &mut host, &mut sink);
        let added = result.unwrap();
        assert_eq!(added.len(), 6, "3 条助手消息 + 3 条工具结果");
        assert_eq!(
            host.calls,
            vec![
                ("list_tables".to_string(), "{}".to_string()),
                ("describe_table".to_string(), r#"{"table": "orders"}"#.to_string()),
                ("run_query".to_string(), r#"{"sql": "SELECT 1"}"#.to_string()),
            ]
        );
        // 三次请求，每次都带着越来越长的历史（2 → +助手和两条结果 5 → +助手和一条结果 7）。
        assert_eq!(seen, vec![(2, true), (5, true), (7, true)]);
        let last = messages.last().unwrap();
        assert_eq!(last.content(), "这是答案。");
        // 工具结果按调用 id 对应。
        // 顺序：system、user、助手、结果 a、结果 b、助手、结果 c、助手。
        let tool = &messages[3];
        assert!(matches!(tool, ChatMessage::Tool { tool_call_id, .. } if tool_call_id == "a"));
        assert_eq!(
            sink.events,
            vec![
                "call:list_tables".to_string(),
                "result:true:1 张表".to_string(),
                "call:describe_table".to_string(),
                "result:true:2 列".to_string(),
                "call:run_query".to_string(),
                "result:true:3 行".to_string(),
            ]
        );
    }

    #[test]
    fn failed_tools_report_the_error_to_the_model() {
        let mut messages = history();
        let mut host = Recorder::default();
        let mut sink = Recorder::default();
        let script = vec![
            ChatOutput {
                content: String::new(),
                tool_calls: vec![call("c", "run_query", r#"{"sql": "SELECT fail"}"#)],
                usage: None,
            },
            ChatOutput::text("好的，不执行了。"),
        ];
        let (result, _) = Scripted(script, Vec::new()).run(&mut messages, &mut host, &mut sink);
        assert!(result.is_ok());
        let tool = &messages[3];
        assert!(matches!(tool, ChatMessage::Tool { content, .. } if content == r#"{"error":"用户拒绝执行这条查询"}"#));
        assert_eq!(sink.events.last().unwrap(), "result:false:用户拒绝执行这条查询");
    }

    #[test]
    fn the_last_round_runs_without_tools_and_stops_the_loop() {
        let mut messages = history();
        let mut host = Recorder::default();
        let mut sink = Recorder::default();
        let endless = || ChatOutput {
            content: String::new(),
            tool_calls: vec![call("x", "list_tables", "{}")],
            usage: None,
        };
        let mut script: Vec<ChatOutput> = (0..MAX_TOOL_ROUNDS).map(|_| endless()).collect();
        // 最后一轮即使模型仍然要求调用工具，也只会得到「已达上限」。
        script.push(endless());
        script.push(ChatOutput::text("只能这样了"));
        let (result, seen) = Scripted(script, Vec::new()).run(&mut messages, &mut host, &mut sink);
        let added = result.unwrap();
        assert_eq!(host.calls.len(), MAX_TOOL_ROUNDS, "上限之后不再执行工具");
        // 上限轮数 + 一次「已达上限」的回复 + 一次最终作答。
        assert_eq!(seen.len(), MAX_TOOL_ROUNDS + 2);
        assert!(seen[..MAX_TOOL_ROUNDS].iter().all(|(_, tools)| *tools));
        assert!(
            seen[MAX_TOOL_ROUNDS..].iter().all(|(_, tools)| !*tools),
            "上限之后不再声明工具"
        );
        // 达到上限后的那次调用没有被真正执行，只给模型一条说明。
        let tool = added
            .iter()
            .rfind(|message| matches!(message, ChatMessage::Tool { .. }))
            .unwrap();
        assert!(tool.content().contains("Tool call limit reached"));
        assert_eq!(messages.last().unwrap().content(), "只能这样了");
    }

    #[test]
    fn a_model_that_never_stops_calling_tools_ends_with_an_error() {
        let mut messages = history();
        let mut host = Recorder::default();
        let mut sink = Recorder::default();
        let endless = || ChatOutput {
            content: String::new(),
            tool_calls: vec![call("x", "list_tables", "{}")],
            usage: None,
        };
        let script = (0..MAX_TOOL_ROUNDS + 3).map(|_| endless()).collect();
        let (result, _) = Scripted(script, Vec::new()).run(&mut messages, &mut host, &mut sink);
        let error = result.unwrap_err().to_string();
        assert!(error.contains("仍然要求调用工具"), "{error}");
        assert_eq!(host.calls.len(), MAX_TOOL_ROUNDS);
    }

    #[test]
    fn unknown_tool_arguments_are_extracted_safely() {
        assert_eq!(argument(r#"{"table": "users"}"#, "table").as_deref(), Some("users"));
        assert_eq!(argument("not json", "table"), None);
        assert_eq!(argument(r#"{"table": 3}"#, "table"), None);
    }

    #[test]
    fn tool_arguments_tolerate_code_fences_and_stray_text() {
        let parsed = parse_tool_arguments("```json\n{\"table\": \"users\"}\n```").unwrap();
        assert_eq!(parsed["table"], "users");
        let parsed = parse_tool_arguments("好的，参数如下：{\"sql\": \"SELECT 1\"}").unwrap();
        assert_eq!(parsed["sql"], "SELECT 1");
        // 空参数按空对象处理：无参工具可以不带 arguments。
        assert_eq!(parse_tool_arguments("  ").unwrap(), json!({}));
        // 数组不是工具参数。
        assert!(parse_tool_arguments("[]").is_err());
        // 修不了的给一句明确错误，让模型自己重试。
        let error = parse_tool_arguments("{\"table\": ").unwrap_err();
        assert!(error.contains("不是合法的 JSON"), "{error}");
    }

    #[test]
    fn history_is_trimmed_in_whole_turns() {
        let mut messages = vec![
            ChatMessage::system("system"),
            ChatMessage::user("a".repeat(100)),
            ChatMessage::assistant("b".repeat(100), Vec::new()),
            ChatMessage::user("c".repeat(100)),
            ChatMessage::assistant("", vec![call("1", "list_tables", "{}")]),
            ChatMessage::tool("1", "d".repeat(100)),
            ChatMessage::user("latest"),
        ];
        // 预算刚好放得下：不动。
        let mut copy = messages.clone();
        assert_eq!(trim_history(&mut copy, 1000), 0);
        assert_eq!(copy.len(), 7);
        // 只放得下最后两轮：第一轮整组丢掉，最近两轮（含工具调用）保留。
        let removed = trim_history(&mut messages, 50);
        assert_eq!(removed, 2);
        assert!(matches!(&messages[0], ChatMessage::System { .. }));
        assert!(matches!(&messages[1], ChatMessage::User { .. }));
        assert!(messages[1].content().starts_with("（更早的对话已截断"));
        assert_eq!(messages.last().map(ChatMessage::content), Some("latest"));
        // 只放得下后两轮：只丢第一轮。
        let mut messages = vec![
            ChatMessage::system("system"),
            ChatMessage::user("a".repeat(100)),
            ChatMessage::assistant("b".repeat(100), Vec::new()),
            ChatMessage::user("short"),
            ChatMessage::user("latest"),
        ];
        assert_eq!(trim_history(&mut messages, 120), 2);
        assert_eq!(messages.len(), 4);
        assert!(messages[1].content().starts_with("（更早的对话已截断"));
        assert_eq!(messages[2].content(), "short");
        assert_eq!(messages[3].content(), "latest");
    }

    #[test]
    fn history_without_a_user_message_is_left_alone() {
        let mut messages = vec![ChatMessage::system("system"), ChatMessage::assistant("x", Vec::new())];
        assert_eq!(trim_history(&mut messages, 1), 0);
        assert_eq!(messages.len(), 2);
    }
}
