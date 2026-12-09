//! OpenAI 兼容的聊天补全客户端（`/chat/completions`，SSE 流式）。
//!
//! 一套代码覆盖 OpenAI / DeepSeek / 通义 / Moonshot / 智谱 / Ollama / LM Studio：
//! 这些端点都实现了同一套 `messages` + `stream` + `tools` 协议。
//!
//! 流式回复里除了文本增量，还可能是工具调用（`delta.tool_calls`）：
//! 调用的 id、名称和参数分片陆续到达，由 [`StreamAccumulator`] 按下标拼回完整调用。

use crate::error::{AiError, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::{BufRead, BufReader};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// 对话里的一条消息，序列化后就是补全协议里 `messages` 数组的元素。
///
/// 也能反序列化：桌面端不保存对话，前端每轮把历史原样传回来。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "role", rename_all = "lowercase")]
pub enum ChatMessage {
    System {
        content: String,
    },
    User {
        content: String,
    },
    /// 模型的回复。带 `tool_calls` 时表示模型请求调用工具，`content` 可能为空。
    Assistant {
        content: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        tool_calls: Vec<ToolCall>,
    },
    /// 工具的执行结果，`tool_call_id` 对应请求里的那次调用。
    Tool {
        tool_call_id: String,
        content: String,
    },
}

impl ChatMessage {
    pub fn system(content: impl Into<String>) -> Self {
        Self::System {
            content: content.into(),
        }
    }

    pub fn user(content: impl Into<String>) -> Self {
        Self::User {
            content: content.into(),
        }
    }

    pub fn assistant(content: impl Into<String>, tool_calls: Vec<ToolCall>) -> Self {
        Self::Assistant {
            content: content.into(),
            tool_calls,
        }
    }

    pub fn tool(tool_call_id: impl Into<String>, content: impl Into<String>) -> Self {
        Self::Tool {
            tool_call_id: tool_call_id.into(),
            content: content.into(),
        }
    }

    /// 文本部分；工具消息里是结果文本。
    pub fn content(&self) -> &str {
        match self {
            Self::System { content }
            | Self::User { content }
            | Self::Assistant { content, .. }
            | Self::Tool { content, .. } => content,
        }
    }

    /// 粗略估算这条消息占多少字符（历史裁剪用）。
    pub fn char_len(&self) -> usize {
        let calls = match self {
            Self::Assistant { tool_calls, .. } => tool_calls
                .iter()
                .map(|call| call.function.name.len() + call.function.arguments.len() + 24)
                .sum::<usize>(),
            _ => 0,
        };
        self.content().len() + calls + 12
    }
}

/// 模型发起的一次工具调用。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    /// 目前只有 `function`。
    #[serde(rename = "type")]
    pub kind: String,
    pub function: FunctionCall,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FunctionCall {
    pub name: String,
    /// 参数，JSON 文本。模型可能给出不合法的 JSON，由调用方决定如何处理。
    pub arguments: String,
}

/// 请求里声明的工具。
#[derive(Debug, Clone, Serialize)]
pub struct ToolSpec {
    #[serde(rename = "type")]
    kind: &'static str,
    function: ToolFunction,
}

#[derive(Debug, Clone, Serialize)]
pub struct ToolFunction {
    pub name: String,
    pub description: String,
    /// JSON Schema。
    pub parameters: Value,
}

impl ToolSpec {
    pub fn function(name: &str, description: &str, parameters: Value) -> Self {
        Self {
            kind: "function",
            function: ToolFunction {
                name: name.to_string(),
                description: description.to_string(),
                parameters,
            },
        }
    }
}

/// 一次补全的 token 用量（服务端返回时才有）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenUsage {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
}

/// 一次补全的完整结果。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ChatOutput {
    pub content: String,
    pub tool_calls: Vec<ToolCall>,
    /// 服务端返回的用量；兼容端点不返回时为 `None`。
    pub usage: Option<TokenUsage>,
}

impl ChatOutput {
    pub fn text(content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            tool_calls: Vec::new(),
            usage: None,
        }
    }
}

/// 连接参数。
#[derive(Debug, Clone)]
pub struct ClientConfig {
    pub base_url: String,
    pub model: String,
    pub api_key: String,
    pub timeout: Duration,
    /// 采样温度。生成 SQL 要稳定，默认偏低。
    pub temperature: f32,
}

/// 请求失败后的重试策略。
///
/// 只有临时性错误（连不上、限流、5xx、流被截断、空回复）会重试；
/// 认证失败、参数错误这类再试也一样的结果直接报给用户。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryPolicy {
    /// 最多尝试几次（含第一次）。
    pub max_attempts: u32,
    /// 第一次重试前等多久，之后每次翻倍。
    pub base_delay: Duration,
    pub max_delay: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 3,
            base_delay: Duration::from_millis(800),
            max_delay: Duration::from_secs(5),
        }
    }
}

impl RetryPolicy {
    /// 不重试：测试或需要快速失败时用。
    pub const fn none() -> Self {
        Self {
            max_attempts: 1,
            base_delay: Duration::ZERO,
            max_delay: Duration::ZERO,
        }
    }

    /// 第 `failed` 次尝试失败后要等多久：base、2×base、4×base……封顶 max。
    fn delay_after(&self, failed: u32) -> Duration {
        let shift = failed.saturating_sub(1).min(6);
        self.base_delay
            .saturating_mul(1u32 << shift)
            .min(self.max_delay)
    }
}

impl ClientConfig {
    /// 拼接补全端点。
    ///
    /// 用户可能填三种形态，都要能工作：
    /// - `https://api.openai.com/v1`（推荐，预设给的就是这个）
    /// - `https://api.openai.com/v1/`（尾斜杠）
    /// - `https://api.openai.com/v1/chat/completions`（直接粘贴完整端点）
    ///
    /// 最后一种如果不识别，会拼成 `.../chat/completions/chat/completions`，
    /// 报一个和真实原因无关的 404。
    fn endpoint(&self) -> String {
        let base = self.base_url.trim().trim_end_matches('/');
        if base.ends_with("/chat/completions") {
            base.to_string()
        } else {
            format!("{base}/chat/completions")
        }
    }
}

#[derive(Serialize)]
struct ChatRequest<'a> {
    model: &'a str,
    messages: &'a [ChatMessage],
    stream: bool,
    temperature: f32,
    /// 不带工具时整个字段省略：有些兼容端点不认识空的 `tools`。
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<&'a [ToolSpec]>,
    /// 让服务端在最后一个流式块里带上 token 用量。
    #[serde(skip_serializing_if = "Option::is_none")]
    stream_options: Option<StreamOptions>,
}

#[derive(Serialize)]
struct StreamOptions {
    include_usage: bool,
}

/// 流式增量回调。
pub trait StreamSink {
    /// 收到一段增量文本。返回 `false` 表示用户取消，客户端应立即停止。
    fn on_delta(&mut self, text: &str) -> bool;

    /// 这一次请求异常中断，客户端即将重试。`attempt` 是即将开始的
    /// 第几次尝试（1 基），`discarded` 是失败尝试已经推给界面的文本——
    /// 界面应当把它从气泡里撤回，再接收重试后的内容，避免出现两份回答。
    ///
    /// 返回 `false` 表示用户已经取消，客户端不再重试。
    fn on_retry(
        &mut self,
        _attempt: u32,
        _max_attempts: u32,
        _delay: Duration,
        _reason: &str,
        _discarded: &str,
    ) -> bool {
        true
    }
}

/// 取消标志的共享句柄。
#[derive(Clone, Default)]
pub struct CancelToken {
    flag: std::sync::Arc<AtomicBool>,
}

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.flag.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }
}

/// 从流式块里读取 token 用量。
fn parse_usage(value: &Value) -> Option<TokenUsage> {
    let usage = value.get("usage")?;
    let prompt = usage.get("prompt_tokens").and_then(Value::as_u64)?;
    let completion = usage.get("completion_tokens").and_then(Value::as_u64)?;
    Some(TokenUsage {
        prompt_tokens: prompt,
        completion_tokens: completion,
    })
}

/// 把流式回复的增量拼成完整结果。
///
/// 工具调用按 `index` 归位：同一次调用的 id、名称、参数会分多片到达，
/// 第一片通常带着 id 和名称，之后的片只带参数的片段。
#[derive(Debug, Default)]
struct StreamAccumulator {
    content: String,
    /// (下标, 调用)
    tool_calls: Vec<(usize, ToolCall)>,
    usage: Option<TokenUsage>,
}

impl StreamAccumulator {
    fn push(&mut self, delta: &Value) {
        if let Some(text) = delta.get("content").and_then(Value::as_str) {
            if !text.is_empty() {
                self.content.push_str(text);
            }
        }
        let Some(calls) = delta.get("tool_calls").and_then(Value::as_array) else {
            return;
        };
        for (position, call) in calls.iter().enumerate() {
            // 部分端点不返回 index：用数组位置兜底，不能全部挤到 0 号槽。
            let index = call
                .get("index")
                .and_then(Value::as_u64)
                .map(|index| index as usize)
                .unwrap_or(position);
            let function = call.get("function");
            let slot = match self.tool_calls.iter_mut().find(|(i, _)| *i == index) {
                Some(slot) => &mut slot.1,
                None => {
                    self.tool_calls.push((
                        index,
                        ToolCall {
                            id: String::new(),
                            kind: String::from("function"),
                            function: FunctionCall {
                                name: String::new(),
                                arguments: String::new(),
                            },
                        },
                    ));
                    &mut self.tool_calls.last_mut().expect("刚放进去").1
                }
            };
            if let Some(id) = call.get("id").and_then(Value::as_str) {
                // 有的端点每个分片都重发完整 id：重复的整串不要再拼接。
                if slot.id.is_empty() {
                    slot.id = id.to_string();
                } else if id != slot.id && !slot.id.ends_with(id) {
                    slot.id.push_str(id);
                }
            }
            if let Some(function) = function {
                if let Some(name) = function.get("name").and_then(Value::as_str) {
                    if slot.function.name.is_empty() {
                        slot.function.name = name.to_string();
                    } else if name != slot.function.name
                        && !slot.function.name.ends_with(name)
                    {
                        slot.function.name.push_str(name);
                    }
                }
                if let Some(arguments) = function.get("arguments").and_then(Value::as_str) {
                    slot.function.arguments.push_str(arguments);
                }
            }
        }
    }

    fn finish(mut self) -> ChatOutput {
        self.tool_calls.sort_by_key(|(index, _)| *index);
        let tool_calls = self
            .tool_calls
            .into_iter()
            .enumerate()
            .map(|(position, (_, mut call))| {
                // 兼容端点可能不给 id；工具结果要靠它对应，补一个确定性的。
                if call.id.trim().is_empty() {
                    call.id = format!("call_{position}");
                }
                call
            })
            .collect();
        ChatOutput {
            content: self.content,
            tool_calls,
            usage: self.usage,
        }
    }
}

/// 本地推理服务（Ollama / LM Studio）通常不校验 API Key。
pub fn is_local_endpoint(base_url: &str) -> bool {
    let after_scheme = base_url.split("://").nth(1).unwrap_or(base_url);
    let authority = after_scheme.split('/').next().unwrap_or("");
    let host = if let Some(rest) = authority.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        authority.split(':').next().unwrap_or("")
    };
    matches!(
        host.to_ascii_lowercase().as_str(),
        "localhost" | "127.0.0.1" | "::1" | "0.0.0.0"
    )
}

/// 发起一次流式补全，把增量文本推给 `sink`，返回完整回复。
///
/// `tools` 为 `Some` 时在请求里声明工具；模型可能返回 [`ChatOutput::tool_calls`]
/// 而不是文本，由调用方执行后再次请求。
///
/// 临时的网络 / 服务端故障会按 [`RetryPolicy::default`] 自动重试；
/// 重试前通过 [`StreamSink::on_retry`] 通知界面撤回半截回复。
///
/// ureq 没有「中断进行中的请求」的 API，所以取消只能做到「读完当前块就停」。
pub fn stream_chat(
    config: &ClientConfig,
    messages: &[ChatMessage],
    tools: Option<&[ToolSpec]>,
    sink: &mut dyn StreamSink,
    cancel: &CancelToken,
) -> Result<ChatOutput> {
    stream_chat_with(
        config,
        messages,
        tools,
        sink,
        cancel,
        RetryPolicy::default(),
    )
}

/// 同 [`stream_chat`]，但由调用方决定重试策略。
pub fn stream_chat_with(
    config: &ClientConfig,
    messages: &[ChatMessage],
    tools: Option<&[ToolSpec]>,
    sink: &mut dyn StreamSink,
    cancel: &CancelToken,
    policy: RetryPolicy,
) -> Result<ChatOutput> {
    let max_attempts = policy.max_attempts.max(1);
    let mut attempt = 0u32;
    loop {
        attempt += 1;
        if cancel.is_cancelled() {
            return Err(AiError::Cancelled);
        }
        match stream_chat_once(config, messages, tools, sink, cancel) {
            Ok(output) => return Ok(output),
            Err((error, partial)) => {
                if !error.is_retryable() {
                    return Err(error);
                }
                if attempt >= max_attempts {
                    // 已经流出来的内容比一个错误更有用：交给调用方，
                    // 让用户至少能看到（可能被截断的）回答。
                    if !partial.content.trim().is_empty() || !partial.tool_calls.is_empty() {
                        return Ok(partial);
                    }
                    return Err(error);
                }
                let delay = policy.delay_after(attempt);
                if !sink.on_retry(
                    attempt + 1,
                    max_attempts,
                    delay,
                    &error.to_string(),
                    &partial.content,
                ) {
                    return Err(AiError::Cancelled);
                }
                wait_before_retry(delay, cancel)?;
            }
        }
    }
}

/// 一次尝试的结果：成功，或者「错误 + 已经收到的半截回复」。
type Attempt = std::result::Result<ChatOutput, (AiError, ChatOutput)>;

fn stream_chat_once(
    config: &ClientConfig,
    messages: &[ChatMessage],
    tools: Option<&[ToolSpec]>,
    sink: &mut dyn StreamSink,
    cancel: &CancelToken,
) -> Attempt {
    if config.api_key.trim().is_empty() && !is_local_endpoint(&config.base_url) {
        return Err((AiError::NotConfigured, ChatOutput::default()));
    }
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(15))
        // 流式响应可能持续几分钟：整体超时会把正在输出的回答截断，
        // 这里只限制两次读取之间的停顿。
        .timeout_read(config.timeout)
        .build();

    let body = serde_json::to_string(&ChatRequest {
        model: &config.model,
        messages,
        stream: true,
        temperature: config.temperature,
        stream_options: Some(StreamOptions {
            include_usage: true,
        }),
        tools,
    })
    .map_err(|error| (AiError::Serde(error), ChatOutput::default()))?;

    let response = agent
        .post(&config.endpoint())
        .set("Content-Type", "application/json")
        .set("Accept", "text/event-stream")
        .set("Authorization", &format!("Bearer {}", config.api_key))
        .send_string(&body);

    let response = match response {
        Ok(response) => response,
        Err(ureq::Error::Status(code, response)) => {
            let body = response.into_string().unwrap_or_default();
            return Err((
                AiError::Http {
                    status: code,
                    message: extract_error_message(&body),
                },
                ChatOutput::default(),
            ));
        }
        Err(ureq::Error::Transport(err)) => {
            return Err((
                AiError::Request(transport_reason(&err)),
                ChatOutput::default(),
            ));
        }
    };

    let reader = BufReader::new(response.into_reader());
    let mut accumulator = StreamAccumulator::default();
    // 收到结束标记（[DONE] 或非空 finish_reason）才算完整；否则连接是中途断的。
    let mut finished = false;
    for line in reader.lines() {
        if cancel.is_cancelled() {
            return Err((AiError::Cancelled, accumulator.finish()));
        }
        let line = match line {
            Ok(line) => line,
            Err(error) => {
                return Err((AiError::Request(error.to_string()), accumulator.finish()));
            }
        };
        let Some(payload) = line.strip_prefix("data:") else {
            continue;
        };
        let payload = payload.trim();
        if payload.is_empty() {
            continue;
        }
        // 流结束标记。
        if payload == "[DONE]" {
            finished = true;
            break;
        }
        let Ok(value) = serde_json::from_str::<Value>(payload) else {
            continue;
        };
        // 有的兼容实现会在流里夹一条 error 事件。
        if let Some(message) = value.get("error").and_then(|error| error.get("message")) {
            return Err((
                AiError::Response(message.as_str().unwrap_or("未知错误").to_string()),
                accumulator.finish(),
            ));
        }
        if let Some(usage) = parse_usage(&value) {
            accumulator.usage = Some(usage);
        }
        let choice = value.get("choices").and_then(|choices| choices.get(0));
        if choice
            .and_then(|choice| choice.get("finish_reason"))
            .is_some_and(|reason| !reason.is_null())
        {
            finished = true;
        }
        let Some(delta) = choice.and_then(|choice| choice.get("delta")) else {
            continue;
        };
        let before = accumulator.content.len();
        accumulator.push(delta);
        if accumulator.content.len() > before {
            let fresh = &accumulator.content[before..];
            if !sink.on_delta(fresh) {
                return Err((AiError::Cancelled, accumulator.finish()));
            }
        }
    }

    // 没等到结束标记就 EOF：回答可能缺了一半。
    if !finished {
        return Err((
            AiError::Incomplete(String::from("连接在回复结束前断开")),
            accumulator.finish(),
        ));
    }
    let output = accumulator.finish();
    if output.content.trim().is_empty() && output.tool_calls.is_empty() {
        return Err((
            AiError::Response(String::from("模型没有返回任何内容")),
            output,
        ));
    }
    Ok(output)
}

/// 重试前等待，期间随时响应取消。
fn wait_before_retry(delay: Duration, cancel: &CancelToken) -> Result<()> {
    let deadline = Instant::now() + delay;
    loop {
        if cancel.is_cancelled() {
            return Err(AiError::Cancelled);
        }
        let now = Instant::now();
        if now >= deadline {
            return Ok(());
        }
        std::thread::sleep((deadline - now).min(Duration::from_millis(100)));
    }
}

/// 非流式请求，用于「测试连接」：要的就是快速失败。
pub fn ping(config: &ClientConfig) -> Result<String> {
    if config.api_key.trim().is_empty() && !is_local_endpoint(&config.base_url) {
        return Err(AiError::NotConfigured);
    }
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .build();
    let body = serde_json::to_string(&ChatRequest {
        model: &config.model,
        messages: &[ChatMessage::user("Reply with the single word: ok")],
        stream: false,
        temperature: 0.0,
        tools: None,
        stream_options: None,
    })?;
    match agent
        .post(&config.endpoint())
        .set("Content-Type", "application/json")
        .set("Authorization", &format!("Bearer {}", config.api_key))
        .send_string(&body)
    {
        Ok(response) => {
            let text = response.into_string().unwrap_or_default();
            let value: Value = serde_json::from_str(&text)?;
            let content = value
                .get("choices")
                .and_then(|choices| choices.get(0))
                .and_then(|choice| choice.get("message"))
                .and_then(|message| message.get("content"))
                .and_then(|content| content.as_str())
                .unwrap_or("");
            Ok(content.trim().to_string())
        }
        Err(ureq::Error::Status(code, response)) => {
            let body = response.into_string().unwrap_or_default();
            Err(AiError::Http {
                status: code,
                message: extract_error_message(&body),
            })
        }
        Err(ureq::Error::Transport(err)) => Err(AiError::Request(transport_reason(&err))),
    }
}

/// 从错误响应体里挑出可读的一句话。
fn extract_error_message(body: &str) -> String {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|value| {
            value
                .get("error")
                .and_then(|error| error.get("message"))
                .and_then(|message| message.as_str())
                .map(str::to_string)
        })
        .unwrap_or_else(|| {
            let trimmed = body.trim();
            if trimmed.is_empty() {
                String::from("空响应")
            } else {
                trimmed.chars().take(300).collect()
            }
        })
}

/// 把传输层错误压成一句中文，别把 ureq 的英文前缀甩给用户。
fn transport_reason(err: &ureq::Transport) -> String {
    let reason = std::error::Error::source(err)
        .map(|source| source.to_string())
        .or_else(|| err.message().map(str::to_string))
        .unwrap_or_else(|| err.kind().to_string());
    format!("无法连接 AI 服务（{reason}）")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn config(base: &str) -> ClientConfig {
        ClientConfig {
            base_url: base.to_string(),
            model: String::from("m"),
            api_key: String::from("k"),
            timeout: Duration::from_secs(5),
            temperature: 0.2,
        }
    }

    #[test]
    fn endpoint_handles_trailing_slash_and_missing_v1() {
        assert_eq!(
            config("https://api.openai.com/v1/").endpoint(),
            "https://api.openai.com/v1/chat/completions"
        );
        assert_eq!(
            config("http://127.0.0.1:11434/v1").endpoint(),
            "http://127.0.0.1:11434/v1/chat/completions"
        );
        // 自建网关常常挂在别的路径下，原样拼接。
        assert_eq!(
            config("https://gw.example.com/llm/openai/v2").endpoint(),
            "https://gw.example.com/llm/openai/v2/chat/completions"
        );
    }

    #[test]
    fn endpoint_accepts_full_completion_url() {
        // 直接粘贴完整端点时不能再拼一次，否则是 .../chat/completions/chat/completions。
        assert_eq!(
            config("https://api.deepseek.com/v1/chat/completions").endpoint(),
            "https://api.deepseek.com/v1/chat/completions"
        );
        assert_eq!(
            config("https://api.deepseek.com/v1/chat/completions/").endpoint(),
            "https://api.deepseek.com/v1/chat/completions"
        );
    }

    #[test]
    fn missing_key_is_not_configured() {
        let mut cfg = config("https://example.com/v1");
        cfg.api_key = String::new();
        let mut sink = NoopSink;
        let err = stream_chat(&cfg, &[], None, &mut sink, &CancelToken::new()).unwrap_err();
        assert!(matches!(err, AiError::NotConfigured));
    }

    #[test]
    fn error_body_message_is_extracted() {
        let body = r#"{"error":{"message":"Incorrect API key provided"}}"#;
        assert_eq!(extract_error_message(body), "Incorrect API key provided");
    }

    #[test]
    fn error_body_without_json_falls_back_to_text() {
        assert_eq!(extract_error_message("Bad Gateway"), "Bad Gateway");
    }

    #[test]
    fn cancel_token_is_shared_between_clones() {
        let token = CancelToken::new();
        let clone = token.clone();
        clone.cancel();
        assert!(token.is_cancelled());
    }

    #[test]
    fn messages_serialize_to_the_chat_protocol() {
        let messages = vec![
            ChatMessage::system("s"),
            ChatMessage::user("u"),
            ChatMessage::assistant(
                "",
                vec![ToolCall {
                    id: String::from("call_1"),
                    kind: String::from("function"),
                    function: FunctionCall {
                        name: String::from("list_tables"),
                        arguments: String::from("{}"),
                    },
                }],
            ),
            ChatMessage::tool("call_1", "{\"tables\":[]}"),
        ];
        let value = serde_json::to_value(&messages).unwrap();
        assert_eq!(value[0], json!({"role": "system", "content": "s"}));
        assert_eq!(value[1], json!({"role": "user", "content": "u"}));
        assert_eq!(
            value[2],
            json!({
                "role": "assistant",
                "content": "",
                "tool_calls": [{
                    "id": "call_1",
                    "type": "function",
                    "function": {"name": "list_tables", "arguments": "{}"}
                }]
            })
        );
        assert_eq!(
            value[3],
            json!({"role": "tool", "tool_call_id": "call_1", "content": "{\"tables\":[]}"})
        );
        // 没有工具调用的助手消息不带 tool_calls 字段。
        let plain = serde_json::to_value(ChatMessage::assistant("hi", Vec::new())).unwrap();
        assert!(plain.get("tool_calls").is_none());
    }

    /// 前端把历史原样传回来时必须能还原成同样的消息。
    #[test]
    fn messages_round_trip_through_json() {
        let messages = vec![
            ChatMessage::system("s"),
            ChatMessage::user("查订单"),
            ChatMessage::assistant("好的。", Vec::new()),
            ChatMessage::assistant(
                "",
                vec![ToolCall {
                    id: String::from("call_2"),
                    kind: String::from("function"),
                    function: FunctionCall {
                        name: String::from("run_query"),
                        arguments: String::from(r#"{"sql":"SELECT 1"}"#),
                    },
                }],
            ),
            ChatMessage::tool("call_2", r#"{"row_count":1}"#),
        ];
        let text = serde_json::to_string(&messages).unwrap();
        let back: Vec<ChatMessage> = serde_json::from_str(&text).unwrap();
        assert_eq!(back, messages);
        // 不带 tool_calls 字段的助手消息也能读回来。
        let plain: ChatMessage = serde_json::from_str(r#"{"role":"assistant","content":"hi"}"#).unwrap();
        assert_eq!(plain, ChatMessage::assistant("hi", Vec::new()));
        // 未知角色直接报错，不会被悄悄当成别的消息。
        assert!(serde_json::from_str::<ChatMessage>(r#"{"role":"robot","content":"x"}"#).is_err());
    }

    #[test]
    fn usage_is_read_from_the_final_stream_chunk() {
        let usage = parse_usage(&json!({
            "usage": { "prompt_tokens": 12, "completion_tokens": 7 }
        }));
        assert_eq!(
            usage,
            Some(TokenUsage {
                prompt_tokens: 12,
                completion_tokens: 7
            })
        );
        assert!(parse_usage(&json!({"choices": []})).is_none());
    }

    #[test]
    fn request_omits_tools_when_none() {
        let messages = vec![ChatMessage::user("hi")];
        let request = ChatRequest {
            model: "m",
            messages: &messages,
            stream: false,
            temperature: 0.0,
            tools: None,
            stream_options: None,
        };
        let text = serde_json::to_string(&request).unwrap();
        assert!(!text.contains("tools"), "{text}");
        let tools = [ToolSpec::function("list_tables", "d", json!({"type": "object"}))];
        let request = ChatRequest {
            model: "m",
            messages: &messages,
            stream: true,
            temperature: 0.0,
            tools: Some(&tools),
            stream_options: None,
        };
        let text = serde_json::to_string(&request).unwrap();
        assert!(text.contains(r#""type":"function""#), "{text}");
    }

    #[test]
    fn stream_pieces_are_joined_into_text() {
        let mut accumulator = StreamAccumulator::default();
        for piece in ["SELECT ", "1", " + ", "2"] {
            accumulator.push(&json!({"content": piece}));
        }
        assert_eq!(accumulator.finish(), ChatOutput::text("SELECT 1 + 2"));
    }

    #[test]
    fn tool_call_fragments_are_joined_by_index() {
        let mut accumulator = StreamAccumulator::default();
        accumulator.push(&json!({"content": "我先看一下有哪些表。"}));
        accumulator.push(&json!({"tool_calls": [{"index": 0, "id": "call_a", "type": "function", "function": {"name": "list_tables", "arguments": ""}}]}));
        accumulator.push(&json!({"tool_calls": [{"index": 1, "id": "call_b", "type": "function", "function": {"name": "describe_table", "arguments": "{\"tab"}}]}));
        accumulator.push(&json!({"tool_calls": [{"index": 1, "function": {"arguments": "le\": \"users\"}"}}]}));
        let output = accumulator.finish();
        assert_eq!(output.content, "我先看一下有哪些表。");
        assert_eq!(output.tool_calls.len(), 2);
        assert_eq!(output.tool_calls[0].function.name, "list_tables");
        assert_eq!(output.tool_calls[0].function.arguments, "");
        assert_eq!(output.tool_calls[1].id, "call_b");
        assert_eq!(
            output.tool_calls[1].function.arguments,
            r#"{"table": "users"}"#
        );
    }

    #[test]
    fn tool_call_without_id_gets_a_stable_one() {
        let mut accumulator = StreamAccumulator::default();
        accumulator.push(&json!({"tool_calls": [{"index": 0, "function": {"name": "list_tables", "arguments": "{}"}}]}));
        let output = accumulator.finish();
        assert_eq!(output.tool_calls[0].id, "call_0");
        // 乱序到达时按 index 排序，编号与位置一致。
        let mut accumulator = StreamAccumulator::default();
        accumulator.push(&json!({"tool_calls": [{"index": 1, "function": {"name": "b", "arguments": "{}"}}]}));
        accumulator.push(&json!({"tool_calls": [{"index": 0, "function": {"name": "a", "arguments": "{}"}}]}));
        let output = accumulator.finish();
        assert_eq!(
            output.tool_calls.iter().map(|c| c.function.name.as_str()).collect::<Vec<_>>(),
            vec!["a", "b"]
        );
        assert_eq!(output.tool_calls[0].id, "call_0");
    }

    #[test]
    fn tool_calls_without_index_are_not_merged() {
        // 有的端点一次 delta 里给多个调用、且不带 index：按数组位置分槽。
        let mut accumulator = StreamAccumulator::default();
        accumulator.push(&json!({"tool_calls": [
            {"id": "call_a", "function": {"name": "a", "arguments": "{}"}},
            {"id": "call_b", "function": {"name": "b", "arguments": "{}"}}
        ]}));
        let output = accumulator.finish();
        assert_eq!(output.tool_calls.len(), 2);
        assert_eq!(output.tool_calls[0].function.name, "a");
        assert_eq!(output.tool_calls[1].function.name, "b");
    }

    #[test]
    fn repeated_id_and_name_fragments_are_not_duplicated() {
        let mut accumulator = StreamAccumulator::default();
        accumulator.push(&json!({"tool_calls": [{"index": 0, "id": "call_x", "function": {"name": "run_query", "arguments": "{\"sql\":"}}]}));
        // 端点重发完整 id / name，但这一片没有参数。
        accumulator.push(&json!({"tool_calls": [{"index": 0, "id": "call_x", "function": {"name": "run_query"}}]}));
        accumulator.push(&json!({"tool_calls": [{"index": 0, "function": {"arguments": "\"SELECT 1\"}"}}]}));
        let output = accumulator.finish();
        assert_eq!(output.tool_calls[0].id, "call_x");
        assert_eq!(output.tool_calls[0].function.name, "run_query");
        assert_eq!(output.tool_calls[0].function.arguments, "{\"sql\":\"SELECT 1\"}");
    }

    #[test]
    fn local_endpoints_do_not_require_an_api_key() {
        assert!(is_local_endpoint("http://127.0.0.1:11434/v1"));
        assert!(is_local_endpoint("http://localhost:1234/v1"));
        assert!(is_local_endpoint("http://[::1]:8080/v1"));
        assert!(!is_local_endpoint("https://api.openai.com/v1"));
    }

    #[test]
    fn finish_reason_and_unknown_fields_are_ignored() {
        let mut accumulator = StreamAccumulator::default();
        accumulator.push(&json!({"finish_reason": "stop", "content": null}));
        assert_eq!(accumulator.finish(), ChatOutput::text(""));
    }

    struct NoopSink;
    impl StreamSink for NoopSink {
        fn on_delta(&mut self, _text: &str) -> bool {
            true
        }
    }
}
