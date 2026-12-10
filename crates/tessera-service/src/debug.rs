//! 函数 / 存储过程的目录命令，以及存储过程调试的桌面端命令与事件。
//!
//! 调试器的方法都是阻塞的（等到目标停下才返回），所以放在专门的工作线程上：
//! [`debug_start`] 建好会话、等目标第一次停下后返回；之后每一步的结果通过
//! [`EVENT`] 上的事件回传。一次只允许一个调试会话，简单可靠。
//!
//! 调试需要 PostgreSQL 服务器上的 `pldbgapi` 扩展。为了在没有这种服务器的机器上
//! 也能检查界面，调试版可以用环境变量 `TESSERA_DEBUG_SIMULATOR=1` 换成一个
//! 按脚本走的模拟调试器（见 [`simulator`]），正式构建里没有这段代码。

use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use hostshim::{AppHandle, State};
use tessera_core::debug::{
    DebugBreakpoint, DebugEvent as CoreEvent, DebugFrame, DebugStep, DebugTarget, Debugger,
};
use tessera_core::driver::Connection;
use tessera_core::session::SessionCommand;
use tessera_core::{ConnectionProfile, RoutineInfo, RoutineSource};
#[cfg(debug_assertions)]
use tessera_core::RoutineKind;

use crate::dto::ResultDto;
use crate::state::AppState;

pub const EVENT: &str = "debug://event";

/// 等目标第一次停下的最长时间：连接、前置检查出错会立刻返回，
/// 这里兜住「目标迟迟不在入口处停下」的情况。
const START_TIMEOUT: Duration = Duration::from_secs(30);

// ---- 函数 / 存储过程目录 ----

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RoutineDto {
    pub name: String,
    /// 驱动内唯一标识，取源码时原样传回。
    pub key: String,
    /// `function` / `procedure`。
    pub kind: &'static str,
    /// 实现语言（`plpgsql` / `sql` …）。
    pub language: String,
    /// 输入参数签名，例如 `a integer, b text`。
    pub arguments: String,
    pub return_type: Option<String>,
    pub comment: Option<String>,
    /// 服务器上的对象 id。
    pub oid: u64,
    /// 能不能逐行调试：只有 PL/pgSQL 写的可以。
    pub debuggable: bool,
}

impl From<&RoutineInfo> for RoutineDto {
    fn from(routine: &RoutineInfo) -> Self {
        Self {
            name: routine.name.clone(),
            key: routine.key.clone(),
            kind: routine.kind.as_str(),
            language: routine.language.clone(),
            arguments: routine.arguments.clone(),
            return_type: routine.return_type.clone(),
            comment: routine.comment.clone(),
            oid: routine.oid,
            debuggable: routine.language == "plpgsql",
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RoutineSourceDto {
    /// 完整的定义语句。
    pub ddl: String,
    /// 函数体正文；调试器的行号以它为准。
    pub body: String,
    /// 正文第一行在 `ddl` 里是第几行（从 0 数）。
    pub body_line_offset: usize,
}

impl From<&RoutineSource> for RoutineSourceDto {
    fn from(source: &RoutineSource) -> Self {
        Self {
            ddl: source.ddl.clone(),
            body: source.body.clone(),
            body_line_offset: source.body_line_offset,
        }
    }
}

/// 列出命名空间下的函数与存储过程。
///
/// 会话正忙时排队，超过 120 秒按超时处理。
#[hostshim::command(rename_all = "camelCase", async)]
pub fn routines(
    state: State<'_, AppState>,
    conn_id: String,
    namespace: Option<String>,
) -> Result<Vec<RoutineDto>, String> {
    // 模拟器只存在于调试构建；release 包必须走真实驱动。
    #[cfg(debug_assertions)]
    if simulator_enabled() {
        return Ok(simulated_routines());
    }
    let (tx, rx) = channel();
    let sent = state.with_session(&conn_id, |session| {
        session.handle.send(SessionCommand::Routines {
            namespace,
            reply: tx,
        })
    })?;
    if !sent {
        return Err(format!("连接已断开: {conn_id}"));
    }
    let routines = rx
        .recv_timeout(Duration::from_secs(120))
        .map_err(|_| String::from("读取函数目录超时：连接可能正在执行其他语句"))?
        .map_err(|e| e.to_string())?;
    Ok(routines.iter().map(RoutineDto::from).collect())
}

/// 取函数 / 存储过程的源码。
#[hostshim::command(rename_all = "camelCase", async)]
pub fn routine_source(
    state: State<'_, AppState>,
    conn_id: String,
    namespace: Option<String>,
    key: String,
) -> Result<RoutineSourceDto, String> {
    #[cfg(debug_assertions)]
    if simulator_enabled() {
        return Ok(RoutineSourceDto::from(&simulated_source(&key)));
    }
    let (tx, rx) = channel();
    let sent = state.with_session(&conn_id, |session| {
        session.handle.send(SessionCommand::RoutineSource {
            namespace,
            key,
            reply: tx,
        })
    })?;
    if !sent {
        return Err(format!("连接已断开: {conn_id}"));
    }
    let source = rx
        .recv_timeout(Duration::from_secs(60))
        .map_err(|_| String::from("读取函数源码超时：连接可能正在执行其他语句"))?
        .map_err(|e| e.to_string())?;
    Ok(RoutineSourceDto::from(&source))
}

// ---- 调试：数据形状 ----

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DebugFrameDto {
    /// 0 是最里层，也就是正在执行的那一帧。
    pub level: i32,
    /// 函数签名，例如 `public.add(integer, integer)`。
    pub target_name: String,
    pub func_oid: u64,
    /// 相对函数体正文的行号。
    pub line: i32,
    pub args: Option<String>,
}

impl From<&DebugFrame> for DebugFrameDto {
    fn from(frame: &DebugFrame) -> Self {
        Self {
            level: frame.level,
            target_name: frame.target_name.clone(),
            func_oid: frame.func_oid,
            line: frame.line,
            args: frame.args.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DebugVariableDto {
    pub name: String,
    /// `argument` / `local variable` / `constant` …。
    pub var_class: String,
    /// 声明所在的行。
    pub line: i32,
    pub is_const: bool,
    pub is_not_null: bool,
    /// 例如 `integer`。
    pub type_name: Option<String>,
    /// 值的文本形式；NULL 为空。
    pub value: Option<String>,
}

impl From<&tessera_core::debug::DebugVariable> for DebugVariableDto {
    fn from(variable: &tessera_core::debug::DebugVariable) -> Self {
        Self {
            name: variable.name.clone(),
            var_class: variable.var_class.clone(),
            line: variable.line,
            is_const: variable.is_const,
            is_not_null: variable.is_not_null,
            type_name: variable.type_name.clone(),
            value: variable.value.clone(),
        }
    }
}

/// 回传给前端的事件。
#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum DebugEvent {
    /// 目标停在断点处，或单步之后停在下一行。
    Stopped {
        frames: Vec<DebugFrameDto>,
        variables: Vec<DebugVariableDto>,
    },
    /// 调试过程中增删断点的结果：`set` 为 false 表示服务器拒绝了这个行号。
    Breakpoint {
        line: u32,
        set: bool,
    },
    /// 目标执行结束，调试会话随之关闭。
    Finished {
        result: Option<ResultDto>,
        error: Option<String>,
        aborted: bool,
    },
    /// 调试本身出错（连接断开、语句失败），调试会话随之关闭。
    Error {
        message: String,
    },
}

impl DebugEvent {
    fn from_core(event: &CoreEvent) -> Self {
        match event {
            CoreEvent::Stopped(stop) => DebugEvent::Stopped {
                frames: stop.frames.iter().map(DebugFrameDto::from).collect(),
                variables: stop.variables.iter().map(DebugVariableDto::from).collect(),
            },
            CoreEvent::Finished(finish) => DebugEvent::Finished {
                result: finish.result.as_ref().map(ResultDto::from),
                error: finish.error.clone(),
                aborted: finish.aborted,
            },
        }
    }

    fn is_stopped(&self) -> bool {
        matches!(self, DebugEvent::Stopped { .. })
    }
}

// ---- 调试：会话 ----

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DebugStartInput {
    pub conn_id: String,
    /// 目标连接的查询上下文（PostgreSQL 的 schema）。
    pub namespace: Option<String>,
    pub oid: u64,
    /// 完整的调用语句，例如 `SELECT * FROM public.add(1, 2)`。
    pub call: String,
    /// 断点所在的行，相对函数体正文。
    pub breakpoints: Vec<u32>,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DebugBreakpointDto {
    /// 相对函数体正文的行号。
    pub line: u32,
    /// 服务器是否接受了这个断点；没有可执行语句的行会被拒绝。
    pub set: bool,
}

impl From<&DebugBreakpoint> for DebugBreakpointDto {
    fn from(breakpoint: &DebugBreakpoint) -> Self {
        Self {
            line: breakpoint.line,
            set: breakpoint.set,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DebugStartedDto {
    /// 每个断点是否设置成功；没设上的行在界面上显示成空心。
    pub breakpoints: Vec<DebugBreakpointDto>,
    /// `false` 表示目标没有碰到断点就执行完了，调试会话已经关闭。
    pub stopped: bool,
}

/// 桌面端发给工作线程的命令。
#[derive(Debug)]
enum DebugCommand {
    Step(DebugStep),
    Breakpoint { line: u32, enabled: bool },
}

/// 进行中的调试会话里，桌面端这一侧能做的事。
struct Active {
    commands: Sender<DebugCommand>,
    abort: Arc<dyn Fn() -> tessera_core::Result<()> + Send + Sync>,
}

static ACTIVE: Mutex<Option<Active>> = Mutex::new(None);

fn lock_active() -> Result<std::sync::MutexGuard<'static, Option<Active>>, String> {
    ACTIVE.lock().map_err(|_| String::from("调试会话的状态被破坏"))
}

/// 取走当前的调试会话（之后的单步命令就找不到它了）。
fn take_active() -> Result<Option<Active>, String> {
    lock_active().map(|mut active| active.take())
}

fn emit(app: &AppHandle, event: &DebugEvent) {
    let _ = app.emit(EVENT, event);
}

fn parse_step(step: &str) -> Result<DebugStep, String> {
    match step {
        "into" => Ok(DebugStep::Into),
        "over" => Ok(DebugStep::Over),
        "continue" => Ok(DebugStep::Continue),
        other => Err(format!("未知的单步方式：{other}")),
    }
}

/// 打开调试器的结果：调试器本身，以及要一直留着的连接（SSH 隧道靠它维持）。
type OpenedDebugger = (Box<dyn Debugger>, Option<Box<dyn Connection>>);

/// 打开调试器。真实调试要多开一条连接，这条连接要留着：SSH 隧道靠它维持。
fn open_debugger(profile: &ConnectionProfile, namespace: Option<&str>) -> Result<OpenedDebugger, String> {
    if let Some(simulated) = simulator() {
        return Ok((simulated, None));
    }
    let registry = tessera_drivers::default_registry();
    let mut lease = registry.connect(profile).map_err(|e| e.to_string())?;
    let debugger = lease.debugger(namespace).map_err(|e| e.to_string())?;
    Ok((debugger, Some(lease)))
}

/// 调试器所在的工作线程：建好会话后等桌面端发来的单步命令，每一步的结果都发给前端。
/// 单步命令的通道一关（用户停止、断开连接）就退出，调试器随之释放。
fn run_worker(
    app: AppHandle,
    mut debugger: Box<dyn Debugger>,
    _lease: Option<Box<dyn Connection>>,
    target: DebugTarget,
    breakpoints: Vec<u32>,
    commands: Receiver<DebugCommand>,
    started: Sender<Result<DebugStartedDto, String>>,
) {
    let first = match debugger.start(target, &breakpoints) {
        Ok(first) => first,
        Err(error) => {
            let _ = started.send(Err(error.to_string()));
            return;
        }
    };
    let event = DebugEvent::from_core(&first.outcome);
    let stopped = event.is_stopped();
    emit(&app, &event);
    let _ = started.send(Ok(DebugStartedDto {
        breakpoints: first.breakpoints.iter().map(DebugBreakpointDto::from).collect(),
        stopped,
    }));

    if !stopped {
        let _ = take_active();
        return;
    }
    loop {
        let Ok(command) = commands.recv() else {
            return;
        };
        let event = match command {
            // 增删断点不会让目标继续执行，处理完接着等下一条命令。
            DebugCommand::Breakpoint { line, enabled } => {
                let event = debugger
                    .set_breakpoint(line, enabled)
                    .map(|set| DebugEvent::Breakpoint { line, set })
                    .unwrap_or_else(|error| DebugEvent::Error {
                        message: error.to_string(),
                    });
                emit(&app, &event);
                continue;
            }
            DebugCommand::Step(step) => match debugger.step(step) {
                Ok(event) => DebugEvent::from_core(&event),
                Err(error) => DebugEvent::Error {
                    message: error.to_string(),
                },
            },
        };
        let again = event.is_stopped();
        emit(&app, &event);
        if !again {
            break;
        }
    }
    let _ = take_active();
}

/// 开始调试：另开控制连接和目标连接，执行调用，停在第一个断点处。
///
/// 之后的单步结果通过 [`EVENT`] 上的事件回传。
#[hostshim::command(rename_all = "camelCase")]
pub async fn debug_start(app: AppHandle, input: DebugStartInput) -> Result<DebugStartedDto, String> {
    if input.call.trim().is_empty() {
        return Err(String::from("调用语句不能为空"));
    }
    let profile = app.state::<AppState>().with_session(&input.conn_id, |session| {
        session.profile.clone()
    })?;
    hostshim::async_runtime::spawn_blocking(move || {
        let (debugger, lease) = open_debugger(&profile, input.namespace.as_deref())?;
        let abort = debugger.abort_handle();
        let (commands, commands_rx) = channel();
        {
            let mut active = lock_active()?;
            if active.is_some() {
                return Err(String::from("已经有一个调试会话在进行，请先停止它"));
            }
            *active = Some(Active { commands, abort });
        }
        let target = DebugTarget {
            oid: input.oid,
            call: input.call,
        };
        let (started, started_rx) = channel();
        let spawned = std::thread::Builder::new()
            .name(String::from("tessera-debug"))
            .spawn({
                let app = app.clone();
                move || {
                    run_worker(
                        app,
                        debugger,
                        lease,
                        target,
                        input.breakpoints,
                        commands_rx,
                        started,
                    )
                }
            });
        if let Err(error) = spawned {
            let _ = take_active();
            return Err(error.to_string());
        }
        match started_rx.recv_timeout(START_TIMEOUT) {
            Ok(result) => result,
            Err(_) => {
                let _ = take_active();
                Err(String::from("等待目标在断点处停下超时，调试已取消"))
            }
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 单步或继续。结果通过事件回传；没有进行中的调试会话时返回 false。
#[hostshim::command(rename_all = "camelCase")]
pub fn debug_step(step: String) -> Result<bool, String> {
    send_command(DebugCommand::Step(parse_step(&step)?))
}

/// 调试过程中增删一个断点。结果通过事件回传；没有进行中的调试会话时返回 false。
#[hostshim::command(rename_all = "camelCase")]
pub fn debug_breakpoint(line: u32, enabled: bool) -> Result<bool, String> {
    send_command(DebugCommand::Breakpoint { line, enabled })
}

fn send_command(command: DebugCommand) -> Result<bool, String> {
    let sent = lock_active()?
        .as_ref()
        .map(|active| active.commands.send(command).is_ok())
        .unwrap_or(false);
    Ok(sent)
}

/// 停止调试：中止目标的执行，并通知前端会话已经结束。
#[hostshim::command(rename_all = "camelCase")]
pub fn debug_stop(app: AppHandle) -> Result<bool, String> {
    let Some(active) = take_active()? else {
        return Ok(false);
    };
    // 先叫停目标，再关掉单步通道：工作线程从等待命令中醒来后直接退出，连接随之释放。
    let aborted = (active.abort)();
    drop(active);
    emit(
        &app,
        &DebugEvent::Finished {
            result: None,
            error: aborted.err().map(|e| e.to_string()),
            aborted: true,
        },
    );
    Ok(true)
}

/// 当前是否有进行中的调试会话。
#[hostshim::command(rename_all = "camelCase")]
pub fn debug_active() -> Result<bool, String> {
    Ok(lock_active()?.is_some())
}

/// 连接断开时调用：调试会话依附于这条连接的配置。
pub fn forget() {
    let _ = take_active();
}

// ---- 调试版的模拟调试器 ----

/// 环境变量 `TESSERA_DEBUG_SIMULATOR` 非空时，函数目录和调试器都换成固定的样例。
#[cfg(debug_assertions)]
fn simulator_enabled() -> bool {
    !std::env::var("TESSERA_DEBUG_SIMULATOR")
        .unwrap_or_default()
        .is_empty()
}

#[cfg(not(debug_assertions))]
fn simulator_enabled() -> bool {
    false
}

/// 模拟模式下所有驱动都声明「有函数、能调试」，这样用一条 SQLite 连接也能走通界面。
pub fn simulated_capabilities(cap: tessera_core::SchemaCapabilities) -> tessera_core::SchemaCapabilities {
    if simulator_enabled() {
        tessera_core::SchemaCapabilities {
            has_routines: true,
            debug_routines: true,
            ..cap
        }
    } else {
        cap
    }
}

#[cfg(debug_assertions)]
fn simulator() -> Option<Box<dyn Debugger>> {
    simulator_enabled().then(|| Box::new(SimulatedDebugger::default()) as Box<dyn Debugger>)
}

#[cfg(not(debug_assertions))]
fn simulator() -> Option<Box<dyn Debugger>> {
    None
}

/// 样例函数：对明细求和，中间经过一个 IF。
#[cfg(debug_assertions)]
const SAMPLE_DDL: &str = "CREATE OR REPLACE FUNCTION public.order_total(order_id bigint)
 RETURNS numeric
 LANGUAGE plpgsql
AS $function$
DECLARE
  total numeric := 0;
BEGIN
  -- 累加每一行明细
  SELECT sum(price * quantity) INTO total
    FROM order_items
   WHERE order_id = order_id;

  IF total IS NULL THEN
    total := 0;
  END IF;

  RETURN total;
END;
$function$
";

#[cfg(debug_assertions)]
const SAMPLE_BODY: &str = "DECLARE
  total numeric := 0;
BEGIN
  -- 累加每一行明细
  SELECT sum(price * quantity) INTO total
    FROM order_items
   WHERE order_id = order_id;

  IF total IS NULL THEN
    total := 0;
  END IF;

  RETURN total;
END;
";

#[cfg(debug_assertions)]
fn simulated_routines() -> Vec<RoutineDto> {
    vec![RoutineDto::from(&RoutineInfo {
        name: String::from("order_total"),
        key: String::from("42"),
        kind: RoutineKind::Function,
        language: String::from("plpgsql"),
        arguments: String::from("order_id bigint"),
        return_type: Some(String::from("numeric")),
        comment: Some(String::from("样例：计算一张订单的总额")),
        oid: 42,
    })]
}

#[cfg(debug_assertions)]
fn simulated_source(_key: &str) -> RoutineSource {
    let ddl = tessera_core::routine::normalize_newlines(SAMPLE_DDL);
    let body = String::from(SAMPLE_BODY);
    let offset = tessera_core::body_line_offset(&ddl, &body);
    RoutineSource {
        ddl,
        body,
        body_line_offset: offset,
    }
}

/// 模拟调试器：每次停下相隔 400 毫秒，走三步之后目标执行完。
#[cfg(debug_assertions)]
#[derive(Default)]
struct SimulatedDebugger {
    steps: u32,
}

#[cfg(debug_assertions)]
impl Debugger for SimulatedDebugger {
    fn abort_handle(&self) -> Arc<dyn Fn() -> tessera_core::Result<()> + Send + Sync> {
        Arc::new(|| Ok(()))
    }

    fn start(
        &mut self,
        _target: DebugTarget,
        breakpoints: &[u32],
    ) -> tessera_core::Result<tessera_core::debug::DebugStarted> {
        std::thread::sleep(Duration::from_millis(400));
        Ok(tessera_core::debug::DebugStarted {
            // 样例函数的第 2 行是声明、第 8 行是空行：这两处设不上。
            breakpoints: breakpoints
                .iter()
                .map(|line| DebugBreakpoint {
                    line: *line,
                    set: !matches!(line, 2 | 8),
                })
                .collect(),
            outcome: CoreEvent::Stopped(sample_stop(5)),
        })
    }

    fn step(&mut self, _step: DebugStep) -> tessera_core::Result<CoreEvent> {
        std::thread::sleep(Duration::from_millis(400));
        self.steps += 1;
        Ok(match self.steps {
            1 => CoreEvent::Stopped(sample_stop(9)),
            2 => CoreEvent::Stopped(sample_stop(10)),
            _ => CoreEvent::Finished(tessera_core::debug::DebugFinish {
                result: Some(sample_result()),
                error: None,
                aborted: false,
            }),
        })
    }

    fn set_breakpoint(&mut self, line: u32, _enabled: bool) -> tessera_core::Result<bool> {
        Ok(!matches!(line, 2 | 8))
    }
}

/// 模拟的一次停下：停在函数体的第 `line` 行，带一个参数和一个局部变量。
#[cfg(debug_assertions)]
fn sample_stop(line: i32) -> tessera_core::debug::DebugStop {
    tessera_core::debug::DebugStop {
        frames: vec![DebugFrame {
            level: 0,
            target_name: String::from("public.order_total(bigint)"),
            func_oid: 42,
            line,
            args: Some(String::from("order_id=7")),
        }],
        variables: vec![
            tessera_core::debug::DebugVariable {
                name: String::from("order_id"),
                var_class: String::from("argument"),
                line: 1,
                is_unique: false,
                is_const: false,
                is_not_null: false,
                dtype: 20,
                type_name: Some(String::from("bigint")),
                value: Some(String::from("7")),
            },
            tessera_core::debug::DebugVariable {
                name: String::from("total"),
                var_class: String::from("local variable"),
                line: 2,
                is_unique: false,
                is_const: false,
                is_not_null: false,
                dtype: 1700,
                type_name: Some(String::from("numeric")),
                value: (line >= 10).then(|| String::from("1299.00")),
            },
        ],
    }
}

#[cfg(debug_assertions)]
fn sample_result() -> tessera_core::driver::QueryResult {
    tessera_core::driver::QueryResult {
        columns: vec![tessera_core::driver::Column {
            name: String::from("order_total"),
            type_name: None,
        }],
        rows: vec![vec![tessera_core::Value::Text(String::from("1299.00"))]],
        affected_rows: None,
        truncated: false,
        elapsed_ms: 12,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_events_become_dto_events() {
        let stopped = DebugEvent::from_core(&CoreEvent::Stopped(sample_stop(4)));
        let DebugEvent::Stopped { frames, variables } = &stopped else {
            panic!("应当是停下事件");
        };
        assert!(stopped.is_stopped());
        assert_eq!((frames[0].line, frames[0].args.as_deref()), (4, Some("order_id=7")));
        assert_eq!(variables[1].type_name.as_deref(), Some("numeric"));

        let finished = DebugEvent::from_core(&CoreEvent::Finished(tessera_core::debug::DebugFinish {
            result: Some(sample_result()),
            error: None,
            aborted: true,
        }));
        assert!(!finished.is_stopped());
        let json = serde_json::to_string(&finished).unwrap();
        assert!(json.contains(r#""kind":"finished""#), "{json}");
        assert!(json.contains(r#""aborted":true"#), "{json}");
        assert!(json.contains("order_total"), "{json}");
    }

    #[test]
    fn unknown_step_names_are_rejected() {
        assert_eq!(parse_step("over").unwrap(), DebugStep::Over);
        assert_eq!(parse_step("continue").unwrap(), DebugStep::Continue);
        assert!(parse_step("out").is_err());
    }

    #[test]
    fn stopping_without_a_session_reports_false() {
        let _ = take_active();
        assert!(!debug_step(String::from("over")).unwrap());
        assert!(!debug_active().unwrap());
    }

    #[cfg(debug_assertions)]
    #[test]
    fn simulated_source_points_at_the_body_lines() {
        let source = simulated_source("42");
        // 头部占四行（CREATE / RETURNS / LANGUAGE / AS），正文从第五行开始。
        assert_eq!(source.body_line_offset, 4);
        assert_eq!(source.ddl.lines().nth(4).unwrap().trim_end(), "DECLARE");
        let routines = simulated_routines();
        assert!(routines[0].debuggable);
        assert_eq!(routines[0].kind, "function");
    }
}
