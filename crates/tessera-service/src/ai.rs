//! AI 命令：设置读写、连通性测试、多轮对话。
//!
//! 一轮对话在阻塞线程里跑（ureq 是同步的）：模型请求工具 → 这里执行 →
//! 回传结果 → 再请求，直到模型给出最终回复。过程通过 daemon 事件 `ai://event`
//! 推给前端，前端按 `requestId` 归位。
//!
//! 模型可以执行查询，但只限只读语句、最多 200 行，并且每次执行前都要用户确认
//! （用户可以对当前这次请求选择「不再询问」）。确认是异步的：这里发出确认事件后
//! 在通道上等待，前端调用 [`ai_confirm`] 把结果送回来；用户关掉面板或迟迟不答，
//! 等待会在 [`CONFIRM_TIMEOUT`] 后超时，查询不会执行。
//!
//! 对话历史不在这里保存：前端每轮把上一轮返回的历史原样传回来，
//! 这里只负责裁到预算内。

use crate::state::AppState;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use hostshim::{AppHandle, State};
use tessera_ai::{
    build_chat_system, build_user_message, parse_reply, run_chat, stream_chat, trim_history,
    tool_specs, AiSettingsSnapshot, AiTask, CancelToken, ChatMessage, ChatPrompt, ChatSink,
    ChatTable, ClientConfig, HISTORY_CHAR_BUDGET, ParsedReply, StreamSink, ToolCall, ToolHost,
};
use tessera_core::Value as Cell;
use tessera_core::{read_only_violation, QueryResult, SessionCommand, TableKind};
use tessera_sqlparse::Dialect;

/// 过程事件的通道名；载荷是 [`AiEvent`]，按 `kind` 区分。
pub const EVENT: &str = "ai://event";

/// 等用户确认一条查询的最长时间。
const CONFIRM_TIMEOUT: Duration = Duration::from_secs(120);
/// 等数据库返回表结构或查询结果的最长时间。
const QUERY_TIMEOUT: Duration = Duration::from_secs(120);
/// 查询结果里单个文本值回给模型时的字符上限。
const CELL_CHARS: usize = 2_000;
/// 一次查询结果回给模型的总字符上限，超出部分不再返回。
const RESULT_CHARS: usize = 60_000;

/// 表清单由前端传进来：后端不重复查库，也让「哪些表告诉模型」在界面上可见可改。
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiTableInput {
    pub name: String,
    pub kind: String,
    #[serde(default)]
    pub comment: Option<String>,
}

impl AiTableInput {
    fn chat_table_with(&self, include_comments: bool) -> ChatTable {
        let kind = if self.kind == "view" { "view" } else { "table" };
        ChatTable {
            name: self.name.clone(),
            kind: String::from(kind),
            comment: if include_comments {
                self.comment.clone()
            } else {
                None
            },
        }
    }
}

/// 当前结果集的元数据（只有行列数，不含单元格内容）。
///
/// 带上它，模型在解释/优化时能知道查询实际返回了多少行、有哪些列；
/// 不发送任何数据值，避免把业务数据带出本地。
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiResultContext {
    pub rows: usize,
    pub columns: Vec<String>,
    #[serde(default)]
    pub truncated: bool,
}

/// 开始一轮对话的请求。
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiChatInput {
    /// 请求 id，前端生成；事件按它归位。
    pub request_id: u64,
    /// 工具在哪条连接上执行。
    pub conn_id: String,
    /// 目标库 / 模式。
    #[serde(default)]
    pub namespace: Option<String>,
    /// 驱动名，用于选方言与引用符。
    pub driver: String,
    /// generate / explain / optimize / fix，决定这条用户消息怎么拼。
    pub task: String,
    /// 当前编辑器里的 SQL；修复模式下用户消息里是报错信息。
    #[serde(default)]
    pub sql: String,
    /// 用户这一轮的话；修复模式下是报错信息。
    #[serde(default)]
    pub message: String,
    /// 上一轮返回的历史，原样传回。
    #[serde(default)]
    pub history: Vec<ChatMessage>,
    /// 告诉模型有哪些表；为空时由 `list_tables` 工具现查。
    #[serde(default)]
    pub tables: Vec<AiTableInput>,
    /// 当前结果集的元数据；没有结果集时为 None。
    #[serde(default)]
    pub result: Option<AiResultContext>,
    /// 用户是否允许发送表结构（首次确认 / 设置里已同意）。
    #[serde(default)]
    pub allow_schema: bool,
    /// 用户选了「本对话内不再询问」：这次请求里的查询直接执行，不再弹确认。
    #[serde(default)]
    pub auto_approve: bool,
}

/// 对话过程中推给前端的事件。`kind` 区分类型，字段按驼峰命名。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum AiEvent {
    /// 回复文本的增量。
    Delta {
        request_id: u64,
        text: String,
    },
    /// 模型请求调用一个工具。
    ToolCall {
        request_id: u64,
        call_id: String,
        name: String,
        arguments: String,
    },
    /// 工具执行完毕；`summary` 是给界面看的一句话。
    ToolResult {
        request_id: u64,
        call_id: String,
        ok: bool,
        summary: String,
    },
    /// 模型要执行一条查询，等待用户确认。
    Confirm {
        request_id: u64,
        call_id: String,
        sql: String,
    },
    /// 确认有了结果（同意、拒绝或超时）。
    ConfirmResolved {
        request_id: u64,
        call_id: String,
        approved: bool,
    },
    /// 请求异常中断，正在自动重试。
    Retry {
        request_id: u64,
        /// 即将开始的第几次尝试（1 基）。
        attempt: u32,
        max_attempts: u32,
        delay_ms: u64,
        /// 给界面看的失败原因。
        reason: String,
        /// 上一次尝试已经推送的文本长度（UTF-16 码元）。
        /// 界面据此撤回半截回答，重试的内容不会和它叠在一起。
        discard_chars: usize,
    },
    /// 这一轮结束：最终回复里解析出的 SQL，以及裁剪后的完整历史。
    Done {
        request_id: u64,
        reply: ParsedReplyDto,
        history: Vec<ChatMessage>,
        #[serde(skip_serializing_if = "Option::is_none")]
        usage: Option<tessera_ai::client::TokenUsage>,
    },
    Error {
        request_id: u64,
        message: String,
        /// 用户主动取消不算失败。
        cancelled: bool,
    },
}

/// 解析后的回复。`ParsedReply` 是 `tessera-ai` 的类型，这里转成可序列化的 DTO。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedReplyDto {
    pub explanation: String,
    pub sql: String,
    pub all_sql: String,
}

impl From<ParsedReply> for ParsedReplyDto {
    fn from(reply: ParsedReply) -> Self {
        Self {
            explanation: reply.explanation,
            sql: reply.sql,
            all_sql: reply.all_sql,
        }
    }
}

/// 方言信息：写进 prompt，让模型知道该用哪套语法。
fn dialect_of(driver: &str) -> (&'static str, &'static str) {
    match driver {
        "mysql" => ("MySQL", "`"),
        "postgres" => ("PostgreSQL", "\""),
        "clickhouse" => ("ClickHouse", "`"),
        "sqlite" => ("SQLite", "\""),
        _ => ("Standard SQL", "\""),
    }
}

fn parse_task(task: &str) -> AiTask {
    match task {
        "explain" => AiTask::Explain,
        "optimize" => AiTask::Optimize,
        "fix" => AiTask::Fix,
        _ => AiTask::Generate,
    }
}

#[hostshim::command]
pub fn ai_settings(state: State<'_, AppState>) -> Result<AiSettingsSnapshot, String> {
    Ok(state.ai_settings()?.snapshot())
}

/// 记住某条连接已同意把表结构发送给模型。
#[hostshim::command(rename_all = "camelCase")]
pub fn confirm_ai_schema(
    state: State<'_, AppState>,
    conn_id: String,
) -> Result<(), String> {
    let profile_id = state.with_session(&conn_id, |session| session.profile.id.clone())?;
    let mut store = state.ai_settings()?;
    store
        .confirm_schema(&profile_id)
        .map_err(|e| e.to_string())
}

/// 保存设置。`apiKey` 为 `None` 表示不改；空串表示清除。
#[hostshim::command(rename_all = "camelCase")]
#[allow(clippy::too_many_arguments)]
pub fn save_ai_settings(
    state: State<'_, AppState>,
    base_url: String,
    model: String,
    api_key: Option<String>,
    timeout_secs: u64,
    context_tokens: usize,
    send_comments: bool,
    send_types: Option<bool>,
    send_foreign_keys: Option<bool>,
    send_indexes: Option<bool>,
    enabled: Option<bool>,
    extra_instructions: Option<String>,
) -> Result<AiSettingsSnapshot, String> {
    let mut store = state.ai_settings()?;
    let enabled = enabled.unwrap_or(true);
    store
        .save(
            base_url,
            model,
            api_key,
            timeout_secs,
            context_tokens,
            send_comments,
            send_types.unwrap_or(true),
            send_foreign_keys.unwrap_or(true),
            send_indexes.unwrap_or(false),
            enabled,
            extra_instructions.unwrap_or_default(),
        )
        .map_err(|e| e.to_string())?;
    Ok(store.snapshot())
}

/// 新建 / 更新一套 AI 配置档。
#[hostshim::command(rename_all = "camelCase")]
#[allow(clippy::too_many_arguments)]
pub fn ai_save_profile(
    state: State<'_, AppState>,
    id: Option<String>,
    name: String,
    base_url: String,
    model: String,
    api_key: Option<String>,
    timeout_secs: u64,
) -> Result<(), String> {
    let mut store = state.ai_settings()?;
    store
        .save_profile(id, name, base_url, model, api_key, timeout_secs)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[hostshim::command(rename_all = "camelCase")]
pub fn ai_delete_profile(state: State<'_, AppState>, id: String) -> Result<bool, String> {
    let mut store = state.ai_settings()?;
    store.delete_profile(&id).map_err(|e| e.to_string())
}

#[hostshim::command(rename_all = "camelCase")]
pub fn ai_set_default_profile(state: State<'_, AppState>, id: String) -> Result<(), String> {
    let mut store = state.ai_settings()?;
    store.set_default_profile(&id).map_err(|e| e.to_string())
}

/// 给连接指定配置档；`profile_id` 为空表示跟随默认。
#[hostshim::command(rename_all = "camelCase")]
pub fn ai_assign_profile(
    state: State<'_, AppState>,
    conn_id: String,
    profile_id: Option<String>,
) -> Result<(), String> {
    let conn_profile_id =
        state.with_session(&conn_id, |session| session.profile.id.clone())?;
    let mut store = state.ai_settings()?;
    store
        .assign_profile(&conn_profile_id, profile_id.as_deref())
        .map_err(|e| e.to_string())
}

/// 用当前（或刚填的）设置发一次最小请求，验证端点、模型和 Key。
#[hostshim::command(rename_all = "camelCase")]
pub async fn ai_test(
    state: State<'_, AppState>,
    base_url: String,
    model: String,
    api_key: Option<String>,
) -> Result<String, String> {
    let stored = state.ai_settings()?.snapshot();
    let key = match api_key {
        Some(key) if !key.trim().is_empty() => key,
        _ => state.ai_settings()?.api_key(),
    };
    if key.trim().is_empty() {
        return Err(String::from("还没有填写 API Key"));
    }
    let config = ClientConfig {
        base_url: if base_url.trim().is_empty() {
            stored.base_url
        } else {
            base_url
        },
        model: if model.trim().is_empty() {
            stored.model
        } else {
            model
        },
        api_key: key,
        timeout: Duration::from_secs(30),
        temperature: 0.0,
    };
    hostshim::async_runtime::spawn_blocking(move || {
        tessera_ai::client::ping(&config)
            .map(|_| format!("连接成功（{}）", config.model))
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

// ---- 请求登记：同一时刻只跑一轮，并记住等待中的确认 ----

struct PendingConfirm {
    call_id: String,
    reply: Sender<bool>,
}

struct ActiveRequest {
    id: u64,
    cancel: CancelToken,
    confirm: Option<PendingConfirm>,
    /// 用户选了「不再询问」：这次请求里后续的查询直接执行。
    auto_approve: Arc<AtomicBool>,
}

/// 正在进行的请求。全局只有一份，桌面端同一时刻只跑一轮对话。
static GATE: Mutex<RequestGate> = Mutex::new(RequestGate {
    active: None,
});

#[derive(Default)]
struct RequestGate {
    active: Option<ActiveRequest>,
}

impl RequestGate {
    /// 登记一个新请求，返回它的取消令牌和「不再询问」标记。
    fn begin(&mut self, id: u64) -> (CancelToken, Arc<AtomicBool>) {
        let cancel = CancelToken::new();
        let auto_approve = Arc::new(AtomicBool::new(false));
        self.active = Some(ActiveRequest {
            id,
            cancel: cancel.clone(),
            confirm: None,
            auto_approve: auto_approve.clone(),
        });
        (cancel, auto_approve)
    }

    /// 上一轮还没结束（也没被取消）时为 true。
    fn is_busy(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|request| !request.cancel.is_cancelled())
    }

    /// 请求结束时注销；只注销自己这一次，不动后来接替的请求。
    fn finish(&mut self, id: u64) {
        if self.active.as_ref().map(|request| request.id) == Some(id) {
            self.active = None;
        }
    }

    /// 取消当前请求；如果它正等着确认，把确认答复成「拒绝」，线程才能醒来。
    fn cancel(&mut self) -> bool {
        let Some(request) = self.active.as_mut() else {
            return false;
        };
        request.cancel.cancel();
        if let Some(pending) = request.confirm.take() {
            let _ = pending.reply.send(false);
        }
        true
    }

    /// 为一次工具调用登记一个等待中的确认，返回等待答复的通道。
    /// 请求已被取消或已被别的请求接替时返回 `None`。
    fn open_confirm(&mut self, request_id: u64, call_id: &str) -> Option<Receiver<bool>> {
        let request = self.active.as_mut()?;
        if request.id != request_id || request.cancel.is_cancelled() {
            return None;
        }
        let (tx, rx) = channel();
        request.confirm = Some(PendingConfirm {
            call_id: call_id.to_string(),
            reply: tx,
        });
        Some(rx)
    }

    /// 送回用户对某次确认的答复。请求或调用对不上时返回 false。
    fn resolve_confirm(
        &mut self,
        request_id: u64,
        call_id: &str,
        approve: bool,
        auto_approve: bool,
    ) -> bool {
        let Some(request) = self.active.as_mut() else {
            return false;
        };
        if request.id != request_id {
            return false;
        }
        if request
            .confirm
            .as_ref()
            .map(|pending| pending.call_id.as_str())
            != Some(call_id)
        {
            return false;
        }
        let pending = request.confirm.take().expect("checked above");
        if auto_approve {
            request.auto_approve.store(true, Ordering::SeqCst);
        }
        pending.reply.send(approve).is_ok()
    }

    /// 等待结束后清掉登记（答复已送回，或等待超时）。
    fn clear_confirm(&mut self, call_id: &str) {
        let matches_call = |pending: &PendingConfirm| pending.call_id == call_id;
        if let Some(request) = self.active.as_mut() {
            if request.confirm.as_ref().is_some_and(matches_call) {
                request.confirm = None;
            }
        }
    }
}

fn lock_gate() -> Result<MutexGuard<'static, RequestGate>, String> {
    GATE.lock().map_err(|_| String::from("AI 请求登记表锁定失败"))
}

// ---- 工具执行 ----

/// 在一条连接的会话上执行模型请求的工具。
struct ToolRunner<'a> {
    send_comments: bool,
    send_types: bool,
    send_foreign_keys: bool,
    send_indexes: bool,
    allow_schema: bool,
    state: State<'a, AppState>,
    app: &'a AppHandle,
    conn_id: &'a str,
    namespace: Option<&'a str>,
    /// 前端给的表清单；为空时现查。
    tables: &'a [AiTableInput],
    request_id: u64,
    cancel: CancelToken,
    auto_approve: Arc<AtomicBool>,
}

impl ToolRunner<'_> {
    fn driver(&self) -> String {
        self.state
            .with_session(self.conn_id, |session| session.profile.driver.clone())
            .unwrap_or_default()
    }

    /// 往会话线程发一条带答复通道的命令。
    fn send<T>(&self, make: impl FnOnce(Sender<T>) -> SessionCommand) -> Result<Receiver<T>, String> {
        let (tx, rx) = channel();
        let sent = self
            .state
            .with_session(self.conn_id, |session| session.handle.send(make(tx)))?;
        if !sent {
            return Err(format!("连接已断开，无法执行 AI 的请求（{}）", self.conn_id));
        }
        Ok(rx)
    }

    fn namespace(&self) -> Option<String> {
        self.namespace.map(str::to_string)
    }

    fn list_tables(&self) -> Result<String, String> {
        if !self.allow_schema {
            return Err(String::from("用户未允许发送表结构，不能列出表"));
        }
        let tables: Vec<ChatTable> = if self.tables.is_empty() {
            let rx = self.send(|reply| SessionCommand::CatalogNow {
                namespace: self.namespace(),
                reply,
            })?;
            let (catalog, _) = recv(rx)?;
            catalog
                .iter()
                .map(|entry| ChatTable {
                    name: entry.table.name.clone(),
                    kind: String::from(kind_name(entry.table.kind)),
                    comment: if self.send_comments {
                        entry.table.comment.clone()
                    } else {
                        None
                    },
                })
                .collect()
        } else {
            self.tables.iter().map(|table| table.chat_table_with(self.send_comments)).collect()
        };
        Ok(json!({ "tables": tables }).to_string())
    }

    fn describe_table(&self, table: Option<&str>) -> Result<String, String> {
        if !self.allow_schema {
            return Err(String::from("用户未允许发送表结构，不能查看列"));
        }
        let table = table.ok_or("缺少参数：table")?;
        let rx = self.send(|reply| SessionCommand::TableModel {
            namespace: self.namespace(),
            table: table.to_string(),
            reply,
        })?;
        let model = *recv(rx)?;
        if model.columns.is_empty() {
            return Err(format!("没有找到表或视图：{table}"));
        }
        Ok(describe_model_json(
            &model,
            self.send_types,
            self.send_comments,
            self.send_foreign_keys,
            self.send_indexes,
        ))
    }

    fn run_query(&self, call_id: &str, sql: Option<&str>) -> Result<String, String> {
        let sql = sql
            .map(str::trim)
            .filter(|sql| !sql.is_empty())
            .ok_or("缺少参数：sql")?;
        // 写语句在这里就拒绝，不让用户看到一个注定不能执行的确认框。
        // 会话线程里还会再检查一次，这里只是为了少打扰用户。
        let driver = self.driver();
        if let Some(reason) = read_only_violation(sql, Dialect::from_driver(&driver)) {
            return Err(reason);
        }
        if !self.auto_approve.load(Ordering::SeqCst) && !self.ask_confirmation(call_id, sql)? {
            return Err(String::from("用户拒绝执行这条查询"));
        }
        let rx = self.send(|reply| SessionCommand::ReadOnlyQuery {
            sql: sql.to_string(),
            namespace: self.namespace(),
            reply,
        })?;
        let result = recv(rx)?;
        Ok(result_json(&result))
    }

    /// 发出确认事件并等用户答复。请求被取消或已不是当前请求时报错。
    fn ask_confirmation(&self, call_id: &str, sql: &str) -> Result<bool, String> {
        let rx = lock_gate()?
            .open_confirm(self.request_id, call_id)
            .ok_or("请求已结束，这条查询没有执行")?;
        self.emit(AiEvent::Confirm {
            request_id: self.request_id,
            call_id: call_id.to_string(),
            sql: sql.to_string(),
        });
        let answer = rx.recv_timeout(CONFIRM_TIMEOUT);
        lock_gate()?.clear_confirm(call_id);
        let approved = match answer {
            Ok(approved) => approved,
            Err(RecvTimeoutError::Timeout) => {
                self.resolve_confirmation(call_id, false);
                return Err(String::from("等待确认超时，这条查询没有执行"));
            }
            Err(RecvTimeoutError::Disconnected) => {
                return Err(String::from("请求已结束，这条查询没有执行"));
            }
        };
        if self.cancel.is_cancelled() {
            return Err(String::from("已取消"));
        }
        self.resolve_confirmation(call_id, approved);
        Ok(approved)
    }

    fn resolve_confirmation(&self, call_id: &str, approved: bool) {
        self.emit(AiEvent::ConfirmResolved {
            request_id: self.request_id,
            call_id: call_id.to_string(),
            approved,
        });
    }

    fn emit(&self, event: AiEvent) {
        let _ = self.app.emit(EVENT, event);
    }
}

impl ToolHost for ToolRunner<'_> {
    fn call_tool(&mut self, call: &ToolCall) -> Result<String, String> {
        if self.cancel.is_cancelled() {
            return Err(String::from("已取消"));
        }
        // 模型偶尔会把参数包在代码围栏里或前后带一句话：先尽量修，
        // 修不了就回一句明确的错误，它下一轮会自己重新调用。
        let arguments = tessera_ai::parse_tool_arguments(&call.function.arguments)?;
        let string = |key: &str| {
            arguments
                .get(key)
                .and_then(Json::as_str)
                .map(str::to_string)
        };
        match call.function.name.as_str() {
            "list_tables" => self.list_tables(),
            "describe_table" => self.describe_table(string("table").as_deref()),
            "run_query" => self.run_query(&call.id, string("sql").as_deref()),
            other => Err(format!("未知的工具：{other}")),
        }
    }
}

/// 等会话线程的答复；超时或出错都转成给模型 / 界面看的文字。
fn recv<T>(rx: Receiver<tessera_core::Result<T>>) -> Result<T, String> {
    rx.recv_timeout(QUERY_TIMEOUT)
        .map_err(|_| String::from("等待数据库响应超时"))?
        .map_err(|e| e.to_string())
}

/// 表结构回给模型的 JSON，按发送范围裁剪。
pub fn describe_model_json(
    model: &tessera_core::TableModel,
    send_types: bool,
    send_comments: bool,
    send_foreign_keys: bool,
    send_indexes: bool,
) -> String {
    let primary: std::collections::HashSet<&str> = model
        .primary_key
        .as_ref()
        .map(|key| key.columns.iter().map(String::as_str).collect())
        .unwrap_or_default();
    let columns: Vec<Json> = model
        .columns
        .iter()
        .map(|column| {
            let mut item = serde_json::Map::new();
            item.insert("name".to_string(), json!(column.name));
            if send_types {
                item.insert("type".to_string(), json!(column.type_name));
            }
            item.insert("nullable".to_string(), json!(!column.not_null));
            if primary.contains(column.name.as_str()) {
                item.insert("key".to_string(), json!("PRIMARY KEY"));
            }
            if send_comments {
                if let Some(comment) = column.comment.as_deref().map(str::trim) {
                    if !comment.is_empty() {
                        item.insert("comment".to_string(), json!(comment));
                    }
                }
            }
            if let Some(default) = &column.default {
                let text = match default {
                    tessera_core::schema::DefaultValue::Literal(text)
                    | tessera_core::schema::DefaultValue::Expression(text) => text.clone(),
                    tessera_core::schema::DefaultValue::Null => String::from("NULL"),
                };
                item.insert("default".to_string(), json!(text));
            }
            if column.auto_increment {
                item.insert("autoIncrement".to_string(), json!(true));
            }
            Json::Object(item)
        })
        .collect();
    let mut out = serde_json::Map::new();
    out.insert("table".to_string(), json!(model.name));
    out.insert("columns".to_string(), Json::Array(columns));
    if send_foreign_keys && !model.foreign_keys.is_empty() {
        out.insert("foreignKeys".to_string(), json!(model.foreign_keys));
    }
    if send_indexes && !model.indexes.is_empty() {
        out.insert("indexes".to_string(), json!(model.indexes));
    }
    Json::Object(out).to_string()
}

fn kind_name(kind: TableKind) -> &'static str {
    match kind {
        TableKind::Table => "table",
        TableKind::View => "view",
        TableKind::MaterializedView => "materialized view",
        TableKind::Sequence => "sequence",
    }
}

/// 把一个值转成回给模型的 JSON：二进制只说明大小，长文本截断。
fn cell_json(value: &Cell) -> Json {
    match value {
        Cell::Null => Json::Null,
        Cell::Integer(value) => json!(value),
        Cell::Real(value) if value.is_finite() => json!(value),
        Cell::Real(value) => json!(value.to_string()),
        Cell::Text(text) => json!(clip(text, CELL_CHARS)),
        Cell::Blob(bytes) => json!(format!("<BLOB {} bytes>", bytes.len())),
    }
}

fn clip(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let mut clipped: String = text.chars().take(limit).collect();
    clipped.push('…');
    clipped
}

/// 查询结果回给模型的 JSON：列名、行、行数和是否被截断。
fn result_json(result: &QueryResult) -> String {
    result_json_within(result, CELL_CHARS, RESULT_CHARS)
}

fn result_json_within(result: &QueryResult, cell_chars: usize, total_chars: usize) -> String {
    let columns: Vec<&str> = result.columns.iter().map(|column| column.name.as_str()).collect();
    let mut rows: Vec<Vec<Json>> = Vec::new();
    let mut used = 0usize;
    let mut truncated = result.truncated;
    for row in &result.rows {
        let cells: Vec<Json> = row
            .iter()
            .map(|value| match value {
                Cell::Text(text) => json!(clip(text, cell_chars)),
                other => cell_json(other),
            })
            .collect();
        let size: usize = cells.iter().map(|cell| cell.to_string().len()).sum();
        // 至少保留一行，哪怕它自己就超了预算。
        if used + size > total_chars && !rows.is_empty() {
            truncated = true;
            break;
        }
        used += size;
        rows.push(cells);
    }
    json!({
        "columns": columns,
        "rows": rows,
        "row_count": rows.len(),
        "truncated": truncated,
    })
    .to_string()
}

// ---- 一轮对话 ----

/// 把用户附加指令追加到系统提示词末尾。
pub fn append_extra_instructions(system: &mut String, extra: &str) {
    let extra = extra.trim();
    if extra.is_empty() {
        return;
    }
    system.push_str("

Additional user instructions:
");
    system.push_str(extra);
}

fn chat_config_for(app: &AppHandle, conn_id: &str) -> Result<ClientConfig, String> {
    let state = app.state::<AppState>();
    let store = state.ai_settings()?;
    let conn_profile_id =
        state.with_session(conn_id, |session| session.profile.id.clone())?;
    let profile = store
        .profile_for_connection(&conn_profile_id)
        .cloned()
        .ok_or_else(|| String::from("没有可用的 AI 配置档"))?;
    let api_key = profile.api_key();
    if api_key.trim().is_empty() && !tessera_ai::is_local_endpoint(&profile.base_url) {
        return Err(String::from(
            "AI 尚未配置：请在「工具 → AI 设置」里填写 API Key",
        ));
    }
    Ok(ClientConfig {
        base_url: profile.base_url,
        model: profile.model,
        api_key,
        timeout: Duration::from_secs(profile.timeout_secs),
        temperature: 0.2,
    })
}

/// 把流式增量转发给前端。前端关掉了监听时 `emit` 会失败，这里忽略。
struct EventSink<'a> {
    app: &'a AppHandle,
    request_id: u64,
    cancel: CancelToken,
}

impl StreamSink for EventSink<'_> {
    fn on_delta(&mut self, text: &str) -> bool {
        if self.cancel.is_cancelled() {
            return false;
        }
        let _ = self.app.emit(
            EVENT,
            AiEvent::Delta {
                request_id: self.request_id,
                text: text.to_string(),
            },
        );
        true
    }

    fn on_retry(
        &mut self,
        attempt: u32,
        max_attempts: u32,
        delay: Duration,
        reason: &str,
        discarded: &str,
    ) -> bool {
        if self.cancel.is_cancelled() {
            return false;
        }
        let delay_ms = u64::try_from(delay.as_millis()).unwrap_or(u64::MAX);
        let _ = self.app.emit(
            EVENT,
            AiEvent::Retry {
                request_id: self.request_id,
                attempt,
                max_attempts,
                delay_ms,
                reason: reason.to_string(),
                // 前端用 JS 字符串长度度量，UTF-16 码元数正好对齐。
                discard_chars: discarded.encode_utf16().count(),
            },
        );
        true
    }
}

impl ChatSink for EventSink<'_> {
    fn on_tool_call(&mut self, call: &ToolCall) {
        let _ = self.app.emit(
            EVENT,
            AiEvent::ToolCall {
                request_id: self.request_id,
                call_id: call.id.clone(),
                name: call.function.name.clone(),
                arguments: call.function.arguments.clone(),
            },
        );
    }

    fn on_tool_result(&mut self, call: &ToolCall, ok: bool, summary: &str) {
        let _ = self.app.emit(
            EVENT,
            AiEvent::ToolResult {
                request_id: self.request_id,
                call_id: call.id.clone(),
                ok,
                summary: summary.to_string(),
            },
        );
    }
}

/// 跑完一轮对话，返回最终回复里解析出的 SQL 和这一轮结束后的完整历史（不含 system）。
#[allow(clippy::type_complexity)]
fn run_turn(
    app: &AppHandle,
    request_id: u64,
    config: &ClientConfig,
    input: &AiChatInput,
    cancel: CancelToken,
    auto_approve: Arc<AtomicBool>,
 ) -> tessera_ai::Result<(ParsedReply, Vec<ChatMessage>, Option<tessera_ai::client::TokenUsage>)> {
    let state = app.state::<AppState>();
    let (dialect, quote) = dialect_of(&input.driver);
    let send_comments = app
        .state::<AppState>()
        .ai_settings()
        .map(|store| store.file().send_comments)
        .unwrap_or(true);
    let tables: Vec<ChatTable> = if input.allow_schema {
        input
            .tables
            .iter()
            .map(|table| table.chat_table_with(send_comments))
            .collect()
    } else {
        Vec::new()
    };
    let mut system = build_chat_system(&ChatPrompt {
        dialect,
        quote,
        namespace: input.namespace.as_deref(),
        tables: &tables,
        omitted: 0,
    });
    if let Ok(store) = app.state::<AppState>().ai_settings() {
        append_extra_instructions(&mut system, &store.file().extra_instructions);
    }

    if !input.allow_schema {
        system.push_str(
            "\n\nSchema sharing is disabled by the user. Do not call list_tables or describe_table and do not assume table or column names.\n",
        );
    }

    let mut messages = vec![ChatMessage::system(system)];
    // 历史里的 system 提示词一律丢弃：提示词只由这里生成。
    messages.extend(
        input
            .history
            .iter()
            .filter(|message| !matches!(message, ChatMessage::System { .. }))
            .cloned(),
    );
    trim_history(&mut messages, HISTORY_CHAR_BUDGET);
    let task = parse_task(&input.task);
    let mut user = build_user_message(task, &input.sql, &input.message);
    if let Some(result) = &input.result {
        // 只带元数据：行数和列名，不带任何单元格值。
        user.push_str("\n\nCurrent result metadata (no row values were sent):");
        user.push_str(&format!("\n- Rows: {}", result.rows));
        if result.truncated {
            user.push_str(" (truncated by the configured row limit)");
        }
        if !result.columns.is_empty() {
            let columns: Vec<&str> = result
                .columns
                .iter()
                .take(100)
                .map(String::as_str)
                .collect();
            user.push_str("\n- Columns: ");
            user.push_str(&columns.join(", "));
        }
    }
    messages.push(ChatMessage::user(user));

    let send_comments = state
        .ai_settings()
        .map(|store| store.file().send_comments)
        .unwrap_or(true);
    let mut runner = ToolRunner {
        send_comments,
        send_types: state
            .ai_settings()
            .map(|store| store.file().send_types)
            .unwrap_or(true),
        send_foreign_keys: state
            .ai_settings()
            .map(|store| store.file().send_foreign_keys)
            .unwrap_or(true),
        send_indexes: state
            .ai_settings()
            .map(|store| store.file().send_indexes)
            .unwrap_or(false),
        allow_schema: input.allow_schema,
        state,
        app,
        conn_id: &input.conn_id,
        namespace: input.namespace.as_deref(),
        tables: &input.tables,
        request_id,
        cancel: cancel.clone(),
        auto_approve,
    };
    let mut sink = EventSink {
        app,
        request_id,
        cancel: cancel.clone(),
    };
    let usage_slot = std::sync::Arc::new(std::sync::Mutex::new(None));
    let mut model = |history: &[ChatMessage], with_tools: bool| {
        let tools = with_tools.then(tool_specs);
        let mut stream = EventSink {
            app,
            request_id,
            cancel: cancel.clone(),
        };
        let output = stream_chat(config, history, tools.as_deref(), &mut stream, &cancel);
        if let Ok(output) = &output {
            if output.usage.is_some() {
                if let Ok(mut slot) = usage_slot.lock() {
                    *slot = output.usage;
                }
            }
        }
        output
    };
    run_chat(&mut model, &mut messages, &mut runner, &mut sink, &cancel)?;

    let final_text = messages
        .last()
        .map(ChatMessage::content)
        .unwrap_or_default()
        .to_string();
    let usage = usage_slot.lock().ok().and_then(|mut slot| slot.take());
    Ok((parse_reply(&final_text), messages[1..].to_vec(), usage))
}

/// 开始一轮对话。结果通过 [`EVENT`] 上的 `done` / `error` 事件回传。
#[hostshim::command(rename_all = "camelCase")]
pub async fn ai_chat(app: AppHandle, input: AiChatInput) -> Result<(), String> {
    let config = chat_config_for(&app, &input.conn_id)?;
    // 工具在这条连接的会话上执行，先确认会话存在。
    app.state::<AppState>().with_session(&input.conn_id, |_| ())?;
    if input.message.trim().is_empty() && input.sql.trim().is_empty() {
        return Err(String::from("没有可发送的内容"));
    }

    let request_id = input.request_id;
    let (cancel, auto_approve) = {
        let mut gate = lock_gate()?;
        if gate.is_busy() {
            return Err(String::from("上一轮对话还在进行，请先停止"));
        }
        gate.begin(request_id)
    };
    if input.auto_approve {
        auto_approve.store(true, Ordering::SeqCst);
    }

    // 会话在后台线程跑，结果通过事件回传；这里不等待它，也不能等
    //（命令本身要立刻返回，界面才能继续发 cancel/confirm）。
    // spawn_blocking 在调用时就启动，丢弃返回值不影响执行。
    #[allow(clippy::let_underscore_future)]
    let _ = hostshim::async_runtime::spawn_blocking(move || {
        let outcome = run_turn(&app, request_id, &config, &input, cancel, auto_approve);
        if let Ok(mut gate) = lock_gate() {
            gate.finish(request_id);
        }
        let event = match outcome {
            Ok((reply, history, usage)) => AiEvent::Done {
                request_id,
                reply: reply.into(),
                history,
                usage,
            },
            Err(tessera_ai::AiError::Cancelled) => AiEvent::Error {
                request_id,
                message: String::from("已取消"),
                cancelled: true,
            },
            Err(error) => AiEvent::Error {
                request_id,
                message: error.to_string(),
                cancelled: false,
            },
        };
        let _ = app.emit(EVENT, event);
    });

    Ok(())
}

/// 取消当前对话：让流式读取在下一块数据到达后停下，并拒绝等待中的确认。
#[hostshim::command]
pub fn ai_cancel() -> bool {
    lock_gate().map(|mut gate| gate.cancel()).unwrap_or(false)
}

/// 答复一次「执行查询」的确认。`auto_approve` 为 true 时，这次请求里后续的查询不再询问
/// （前端会记住这个选择，并在同一对话的后续请求里继续带上）。
#[hostshim::command(rename_all = "camelCase")]
pub fn ai_confirm(
    request_id: u64,
    call_id: String,
    approve: bool,
    auto_approve: bool,
) -> bool {
    lock_gate()
        .map(|mut gate| gate.resolve_confirm(request_id, &call_id, approve, auto_approve))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(rows: Vec<Vec<Cell>>, truncated: bool) -> QueryResult {
        QueryResult {
            columns: vec![
                tessera_core::driver::Column {
                    name: String::from("id"),
                    type_name: Some(String::from("INT")),
                },
                tessera_core::driver::Column {
                    name: String::from("body"),
                    type_name: Some(String::from("TEXT")),
                },
            ],
            rows,
            affected_rows: None,
            truncated,
            elapsed_ms: 0,
        }
    }

    #[test]
    fn dialect_mapping_matches_quoting_rules() {
        assert_eq!(dialect_of("mysql").1, "`");
        assert_eq!(dialect_of("postgres").1, "\"");
        assert_eq!(dialect_of("clickhouse").0, "ClickHouse");
        assert_eq!(dialect_of("unknown").0, "Standard SQL");
    }

    #[test]
    fn tasks_map_to_prompt_intents() {
        assert_eq!(parse_task("fix"), AiTask::Fix);
        assert_eq!(parse_task("optimize"), AiTask::Optimize);
        assert_eq!(parse_task("explain"), AiTask::Explain);
        assert_eq!(parse_task(""), AiTask::Generate);
    }

    #[test]
    fn table_input_becomes_a_chat_table() {
        let view = AiTableInput {
            name: String::from("v_orders"),
            kind: String::from("view"),
            comment: Some(String::from("订单视图")),
        };
        let table = AiTableInput {
            name: String::from("orders"),
            kind: String::from("whatever"),
            comment: None,
        };
        assert_eq!(view.chat_table_with(true).kind, "view");
        assert_eq!(view.chat_table_with(true).comment.as_deref(), Some("订单视图"));
        // 只认 view；其余一律当表。
        assert_eq!(table.chat_table_with(true).kind, "table");
    }

    #[test]
    fn result_json_reports_rows_and_truncation() {
        let text = "x".repeat(50);
        let result = result(
            vec![
                vec![Cell::Integer(1), Cell::Text(text.clone())],
                vec![Cell::Null, Cell::Blob(vec![0; 10])],
            ],
            false,
        );
        let value: Json = serde_json::from_str(&result_json_within(&result, 20, 10_000)).unwrap();
        assert_eq!(value["columns"], json!(["id", "body"]));
        assert_eq!(value["row_count"], 2);
        assert_eq!(value["truncated"], false);
        assert_eq!(value["rows"][0][0], 1);
        // 单元格按字符截断并带省略号。
        assert_eq!(value["rows"][0][1].as_str().unwrap().chars().count(), 21);
        assert!(value["rows"][0][1].as_str().unwrap().ends_with('…'));
        assert_eq!(value["rows"][1][0], Json::Null);
        assert_eq!(value["rows"][1][1], "<BLOB 10 bytes>");
    }

    #[test]
    fn result_json_drops_rows_beyond_the_budget_but_keeps_the_first() {
        let long = "y".repeat(100);
        let result = result(
            vec![
                vec![Cell::Integer(1), Cell::Text(long.clone())],
                vec![Cell::Integer(2), Cell::Text(long.clone())],
                vec![Cell::Integer(3), Cell::Text(long)],
            ],
            false,
        );
        let value: Json = serde_json::from_str(&result_json_within(&result, 1_000, 300)).unwrap();
        assert_eq!(value["row_count"], 2);
        assert_eq!(value["truncated"], true);
        assert_eq!(value["rows"][1][0], 2);

        // 预算连第一行都放不下：仍然保留第一行，并标记截断。
        let value: Json = serde_json::from_str(&result_json_within(&result, 1_000, 10)).unwrap();
        assert_eq!(value["row_count"], 1);
        assert_eq!(value["truncated"], true);
    }

    #[test]
    fn events_serialize_with_a_kind_tag() {
        let event = AiEvent::Confirm {
            request_id: 7,
            call_id: String::from("call_1"),
            sql: String::from("SELECT 1"),
        };
        let value = serde_json::to_value(&event).unwrap();
        assert_eq!(value["kind"], "confirm");
        assert_eq!(value["requestId"], 7);
        assert_eq!(value["callId"], "call_1");
        assert_eq!(value["sql"], "SELECT 1");
    }

    #[test]
    fn retry_event_tells_the_ui_how_much_to_withdraw() {
        let event = AiEvent::Retry {
            request_id: 3,
            attempt: 2,
            max_attempts: 3,
            delay_ms: 800,
            reason: String::from("连接被重置"),
            discard_chars: 12,
        };
        let value = serde_json::to_value(&event).unwrap();
        assert_eq!(value["kind"], "retry");
        assert_eq!(value["requestId"], 3);
        assert_eq!(value["attempt"], 2);
        assert_eq!(value["maxAttempts"], 3);
        assert_eq!(value["delayMs"], 800);
        assert_eq!(value["discardChars"], 12);
        assert_eq!(value["reason"], "连接被重置");
    }

    #[test]
    fn gate_runs_one_request_at_a_time() {
        let mut gate = RequestGate::default();
        assert!(!gate.is_busy());
        let (cancel, _) = gate.begin(1);
        assert!(gate.is_busy());
        // 已被取消的请求不算占用。
        cancel.cancel();
        assert!(!gate.is_busy());
        let (cancel, _) = gate.begin(2);
        assert!(!cancel.is_cancelled());
        // 结束的是旧请求：不能把新请求注销掉。
        gate.finish(1);
        assert!(gate.is_busy());
        gate.finish(2);
        assert!(!gate.is_busy());
        assert!(!gate.cancel(), "没有请求时取消返回 false");
    }

    #[test]
    fn confirm_is_matched_by_request_and_call() {
        let mut gate = RequestGate::default();
        let (_, auto_approve) = gate.begin(5);
        let first = gate.open_confirm(5, "call_a").expect("pending");
        // 请求号或调用号对不上：答复无效，确认仍在等待。
        assert!(!gate.resolve_confirm(4, "call_a", true, true));
        assert!(!gate.resolve_confirm(5, "call_b", true, true));
        assert!(!auto_approve.load(Ordering::SeqCst));
        // 之前的等待没有收到任何答复。
        assert_eq!(
            first.recv_timeout(Duration::from_millis(10)),
            Err(RecvTimeoutError::Timeout)
        );
        // 同一请求只挂一个等待：再次登记会接替前一个，前一个通道被丢弃。
        let rx = gate.open_confirm(5, "call_b").expect("pending again");
        assert!(gate.resolve_confirm(5, "call_b", true, true));
        assert_eq!(rx.recv_timeout(Duration::from_millis(100)), Ok(true));
        assert!(auto_approve.load(Ordering::SeqCst));
        // 答复已经送出，登记随之清掉。
        assert!(!gate.resolve_confirm(5, "call_b", true, true));
        let _ = gate.open_confirm(5, "call_c");
        gate.clear_confirm("call_b");
        // 只清掉调用号一致的那个。
        assert!(gate.open_confirm(5, "call_d").is_some());
    }

    #[test]
    fn cancel_answers_a_pending_confirmation_with_reject() {
        let mut gate = RequestGate::default();
        let (cancel, _) = gate.begin(9);
        let rx = gate.open_confirm(9, "call_1").expect("pending");
        assert!(gate.cancel());
        assert!(cancel.is_cancelled());
        // 等待的线程会收到「拒绝」而不是一直等下去。
        assert_eq!(rx.recv_timeout(Duration::from_millis(100)), Ok(false));
        // 取消之后不能再挂新的确认。
        assert!(gate.open_confirm(9, "call_2").is_none());
    }

    #[test]
    fn approving_with_auto_approve_flags_the_request() {
        let mut gate = RequestGate::default();
        let (_, auto_approve) = gate.begin(3);
        let rx = gate.open_confirm(3, "call_1").expect("pending");
        assert!(gate.resolve_confirm(3, "call_1", true, true));
        assert_eq!(rx.recv_timeout(Duration::from_millis(100)), Ok(true));
        assert!(auto_approve.load(Ordering::SeqCst));
        // 答复之后登记已清掉。
        gate.clear_confirm("call_1");
        assert!(!gate.resolve_confirm(3, "call_1", true, true));
    }
}


#[cfg(test)]
mod schema_scope_tests {
    use super::*;
    use tessera_core::schema::{Column, DefaultValue, ForeignKey, Index, IndexColumn, KeyConstraint, TableModel};

    fn model() -> TableModel {
        let mut model = TableModel {
            name: String::from("orders"),
            columns: vec![
                Column {
                    name: String::from("id"),
                    type_name: String::from("integer"),
                    not_null: true,
                    comment: Some(String::from("主键")),
                    ..Column::new("id", "integer")
                },
                Column {
                    name: String::from("user_id"),
                    type_name: String::from("integer"),
                    comment: Some(String::from("用户")),
                    default: Some(DefaultValue::Literal(String::from("0"))),
                    ..Column::new("user_id", "integer")
                },
            ],
            primary_key: Some(KeyConstraint {
                name: None,
                columns: vec![String::from("id")],
            }),
            ..TableModel::default()
        };
        model.foreign_keys.push(ForeignKey {
            name: Some(String::from("orders_user_fk")),
            columns: vec![String::from("user_id")],
            ref_table: String::from("users"),
            ref_namespace: None,
            ref_columns: vec![String::from("id")],
            on_delete: tessera_core::schema::ReferentialAction::Cascade,
            on_update: tessera_core::schema::ReferentialAction::NoAction,
            deferrable: false,
        });
        model.indexes.push(Index {
            name: String::from("orders_user_idx"),
            unique: false,
            columns: vec![IndexColumn {
                name: String::from("user_id"),
                descending: None,
                prefix_len: None,
            }],
            method: None,
            predicate: None,
            comment: None,
        });
        model
    }

    #[test]
    fn all_scopes_off_sends_only_names_and_nullability() {
        let json: serde_json::Value =
            serde_json::from_str(&describe_model_json(&model(), false, false, false, false)).unwrap();
        assert!(json["columns"][0].get("type").is_none());
        assert!(json["columns"][0].get("comment").is_none());
        assert!(json.get("foreignKeys").is_none());
        assert!(json.get("indexes").is_none());
        assert_eq!(json["columns"][0]["key"], "PRIMARY KEY");
    }

    #[test]
    fn flags_control_types_comments_foreign_keys_and_indexes() {
        let json: serde_json::Value =
            serde_json::from_str(&describe_model_json(&model(), true, true, true, true)).unwrap();
        assert_eq!(json["columns"][0]["type"], "integer");
        assert_eq!(json["columns"][0]["comment"], "主键");
        assert_eq!(json["foreignKeys"][0]["refTable"], "users");
        assert_eq!(json["indexes"][0]["name"], "orders_user_idx");
    }

    #[test]
    fn chat_input_requires_explicit_schema_permission() {
        let input: AiChatInput = serde_json::from_value(serde_json::json!({
            "requestId": 1,
            "connId": "c",
            "driver": "sqlite",
            "task": "generate"
        }))
        .unwrap();
        assert!(!input.allow_schema, "未明确允许时默认不发送表结构");
    }

    #[test]
    fn extra_instructions_are_appended() {
        let mut system = String::from("base");
        append_extra_instructions(&mut system, "不要使用 SELECT *");
        assert!(system.contains("Additional user instructions"));
        assert!(system.contains("不要使用 SELECT *"));
        let mut unchanged = String::from("base");
        append_extra_instructions(&mut unchanged, "   ");
        assert_eq!(unchanged, "base");
    }
}
