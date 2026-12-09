//! tessera-ai：AI 辅助生成 SQL 的核心逻辑。
//!
//! 分层与 DBeaver 的 `model.ai` 插件对应：
//! - [`context`]：表目录 → DDL 文本，并按 token 预算裁剪；
//! - [`prompt`]：按意图（生成 / 解释 / 优化 / 修复）拼 system + user；
//! - [`client`]：OpenAI 兼容端点的流式补全；
//! - [`response`]：把回复拆成「解释 + SQL 代码块」；
//! - [`settings`]：端点 / 模型 / API Key 的落盘（Key 走 DPAPI）。
//!
//! 这里不碰数据库连接，也不执行任何 SQL：上下文由调用方从已有的
//! 结构目录取好传进来。多轮对话里模型可以请求调用工具（[`chat`]），
//! 工具怎么执行、只读查询要不要先问用户，都由桌面端的 [`ToolHost`] 实现决定。

pub mod chat;
pub mod client;
pub mod context;
pub mod error;
pub mod prompt;
pub mod response;
pub mod settings;

pub use chat::{argument, json_string, parse_tool_arguments, run_chat, tool_specs, trim_history, ChatSink, ModelFn, ToolHost, HISTORY_CHAR_BUDGET, MAX_TOOL_ROUNDS};
pub use client::{is_local_endpoint, stream_chat, stream_chat_with, CancelToken, ChatMessage, ChatOutput, ClientConfig, FunctionCall, RetryPolicy, StreamSink, ToolCall, ToolSpec};
pub use context::{estimate_tokens, render_context, ContextOptions, RenderedContext};
pub use error::{AiError, Result};
pub use prompt::{build_chat_system, build_messages, build_user_message, AiTask, ChatPrompt, ChatTable, PromptInput};
pub use response::{parse_reply, ParsedReply};
pub use settings::{AiSettingsFile, AiSettingsSnapshot, AiSettingsStore, PRESETS};
