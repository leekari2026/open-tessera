//! PostgreSQL 存储过程调试（服务器上的 `pldbgapi` 扩展）。
//!
//! 用三条连接：
//!
//! - **控制连接** 创建调试会话、设置断点、单步，以及读取调用栈和变量；
//! - **目标连接** 把 `application_name` 设成会话号后执行被调试的调用——代理进程
//!   靠它认出哪个后端是调试目标；
//! - **管理连接** 只用来中止目标和查类型名：单步期间控制连接是阻塞的，不能再发语句。
//!
//! 流程与 DBeaver 的 `PostgreDebugSession` 一致：创建监听 → 设断点 → 等待目标 →
//! 单步 / 继续，每一步阻塞到目标再次停下或执行结束。
//!
//! 协议逻辑只依赖 [`DebugTransport`]（执行一条语句、取回文本行），
//! 所以可以用脚本化的假实现做单元测试，不需要装了扩展的服务器。

use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use tessera_core::debug::{
    DebugBreakpoint, DebugEvent, DebugFinish, DebugFrame, Debugger, DebugStarted, DebugStep,
    DebugStop, DebugTarget, DebugVariable,
};
use tessera_core::driver::{Column, QueryResult};
use tessera_core::error::{Result, TesseraError};
use tessera_core::{Driver as _, Value};

/// 目标调用最多带回多少行结果。
const TARGET_MAX_ROWS: usize = 200;
/// 目标执行结束后等它交回结果的时间：正常情况下立刻就有。
const TARGET_JOIN_TIMEOUT: Duration = Duration::from_secs(5);

/// 调试语句的执行通道。三条连接各有一个实例；测试用脚本化的假实现。
pub trait DebugTransport: Send + 'static {
    /// 执行一条带文本参数的语句，取回全部行；每个格子是文本形式，NULL 为 `None`。
    fn rows(&mut self, sql: &str, params: &[String]) -> Result<Vec<Vec<Option<String>>>>;
    /// 执行调用语句并取回结果，最多 `max_rows` 行。
    fn execute(&mut self, sql: &str, max_rows: usize) -> Result<QueryResult>;
}

/// 会话号在创建监听之后才知道，中止句柄要晚一点才能读到它。
type SessionSlot = Arc<Mutex<Option<String>>>;

fn corrupted() -> TesseraError {
    TesseraError::Sql(String::from("调试会话的内部状态被破坏"))
}

/// `pldbgapi` 的调试会话。
pub struct PgDebugger<T: DebugTransport> {
    control: T,
    /// 包在 `Arc<Mutex<…>>` 里：中止句柄从别的线程用它。
    admin: Arc<Mutex<T>>,
    target: Option<T>,
    namespace: Option<String>,
    session: SessionSlot,
    /// 正在调试的函数；设断点要用它的 oid。
    oid: Option<u64>,
    /// 目标连接线程的返回通道；发起调用之后才有。
    target_result: Option<mpsc::Receiver<Result<QueryResult>>>,
}

impl<T: DebugTransport> PgDebugger<T> {
    pub fn new(control: T, target: T, admin: T, namespace: Option<&str>) -> Self {
        Self {
            control,
            admin: Arc::new(Mutex::new(admin)),
            target: Some(target),
            namespace: namespace.map(str::to_string),
            session: Arc::new(Mutex::new(None)),
            oid: None,
            target_result: None,
        }
    }

    fn session(&self) -> Result<String> {
        self.session
            .lock()
            .map_err(|_| corrupted())?
            .clone()
            .ok_or_else(|| TesseraError::Sql(String::from("调试会话还没有建立")))
    }

    /// 扩展已安装、函数是 PL/pgSQL 写的。
    fn check_prerequisites(&self, oid: u64) -> Result<()> {
        let mut admin = self.admin.lock().map_err(|_| corrupted())?;
        admin
            .rows(
                "SELECT serverversionstr, proxyapiver FROM pldbg_get_proxy_info()",
                &[],
            )
            .map_err(|_| {
                TesseraError::Unsupported(String::from(
                    "服务器没有安装调试扩展 pldbgapi，无法逐行调试。\
                     请在要调试的库里执行 CREATE EXTENSION pldbgapi（需要超级用户）",
                ))
            })?;
        let rows = admin.rows(
            "SELECT l.lanname \
             FROM pg_proc p JOIN pg_language l ON l.oid = p.prolang \
             WHERE p.oid = $1::oid",
            &[oid.to_string()],
        )?;
        let language = rows
            .first()
            .and_then(|row| row[0].clone())
            .ok_or_else(|| TesseraError::Sql(format!("服务器上找不到 oid 为 {oid} 的函数")))?;
        if language != "plpgsql" {
            return Err(TesseraError::Unsupported(format!(
                "只有 PL/pgSQL 写的函数可以逐行调试，这个函数用的是 {language}"
            )));
        }
        Ok(())
    }

    /// 函数体正文；用来在没有断点时找到第一条可执行语句。
    fn function_body(&self, oid: u64) -> Result<String> {
        let mut admin = self.admin.lock().map_err(|_| corrupted())?;
        let rows = admin.rows(
            "SELECT prosrc FROM pg_proc WHERE oid = $1::oid",
            &[oid.to_string()],
        )?;
        Ok(rows
            .first()
            .and_then(|row| row[0].clone())
            .unwrap_or_default())
    }

    fn set_breakpoints(
        &mut self,
        session: &str,
        oid: u64,
        lines: &[u32],
    ) -> Result<Vec<DebugBreakpoint>> {
        let mut breakpoints = Vec::with_capacity(lines.len());
        for line in lines {
            let set = self.set_breakpoint_on(session, oid, *line, true)?;
            breakpoints.push(DebugBreakpoint { line: *line, set });
        }
        Ok(breakpoints)
    }

    /// 在控制连接上新增或删除一个断点；服务器返回它是否接受这个行号。
    fn set_breakpoint_on(
        &mut self,
        session: &str,
        oid: u64,
        line: u32,
        enabled: bool,
    ) -> Result<bool> {
        let call = if enabled {
            "pldbg_set_breakpoint"
        } else {
            "pldbg_drop_breakpoint"
        };
        let rows = self.control.rows(
            &format!("SELECT {call}($1::int, $2::oid, $3::int)"),
            &[session.to_string(), oid.to_string(), line.to_string()],
        )?;
        Ok(rows.first().map(|row| cell_bool(cell(row, 0))).unwrap_or(false))
    }

    /// 在目标连接上执行调用。线程在调用结束时交回结果，并顺手叫醒还阻塞着的控制连接。
    fn launch_target(&mut self, target: DebugTarget, session: &str) -> Result<()> {
        let mut transport = self
            .target
            .take()
            .ok_or_else(|| TesseraError::Sql(String::from("目标连接已经用过")))?;
        let (tx, rx) = mpsc::channel();
        let abort = self.abort_handle();
        let session = session.to_string();
        let namespace = self.namespace.clone();
        std::thread::Builder::new()
            .name(String::from("tessera-pg-debug-target"))
            .spawn(move || {
                let outcome = run_target(&mut transport, &target.call, &session, namespace.as_deref());
                let _ = tx.send(outcome);
                // 目标已经结束：控制连接如果还在等目标或等下一次停下，现在该返回了。
                let _ = abort();
            })
            .map_err(|e| TesseraError::Connection(e.to_string()))?;
        self.target_result = Some(rx);
        Ok(())
    }

    /// 读取调用栈和最里层那一帧的变量。
    fn read_stop(&mut self, session: &str) -> Result<DebugStop> {
        let stack = self.control.rows(
            "SELECT level, targetname, func, linenumber, args FROM pldbg_get_stack($1::int)",
            &[session.to_string()],
        )?;
        let frames: Vec<DebugFrame> = stack
            .iter()
            .map(|row| DebugFrame {
                level: cell_i32(cell(row, 0)),
                target_name: cell(row, 1).clone().unwrap_or_default(),
                func_oid: cell_u64(cell(row, 2)),
                line: cell_i32(cell(row, 3)),
                args: cell(row, 4).clone(),
            })
            .collect();
        let rows = self.control.rows(
            "SELECT name, varclass, linenumber, isunique, isconst, isnotnull, dtype, value \
             FROM pldbg_get_variables($1::int)",
            &[session.to_string()],
        )?;
        let mut variables: Vec<DebugVariable> = rows
            .iter()
            .map(|row| DebugVariable {
                name: cell(row, 0).clone().unwrap_or_default(),
                var_class: cell(row, 1).clone().unwrap_or_default(),
                line: cell_i32(cell(row, 2)),
                is_unique: cell_bool(cell(row, 3)),
                is_const: cell_bool(cell(row, 4)),
                is_not_null: cell_bool(cell(row, 5)),
                dtype: cell_u64(cell(row, 6)),
                type_name: None,
                value: cell(row, 7).clone(),
            })
            .collect();
        let names = self.type_names(&variables)?;
        for variable in &mut variables {
            variable.type_name = names.get(&variable.dtype).cloned();
        }
        Ok(DebugStop { frames, variables })
    }

    /// 变量的类型以 oid 给出，换成 `integer` 这样的名字才看得懂。
    fn type_names(&self, variables: &[DebugVariable]) -> Result<std::collections::HashMap<u64, String>> {
        let mut oids: Vec<u64> = variables
            .iter()
            .map(|variable| variable.dtype)
            .filter(|oid| *oid != 0)
            .collect();
        oids.sort_unstable();
        oids.dedup();
        if oids.is_empty() {
            return Ok(std::collections::HashMap::new());
        }
        let literal = format!(
            "{{{}}}",
            oids.iter().map(u64::to_string).collect::<Vec<_>>().join(",")
        );
        let mut admin = self.admin.lock().map_err(|_| corrupted())?;
        let rows = admin.rows(
            "SELECT t.oid, format_type(t.oid, NULL) FROM unnest($1::oid[]) AS t(oid)",
            &[literal],
        )?;
        Ok(rows
            .iter()
            .filter_map(|row| Some((cell_u64(cell(row, 0)), cell(row, 1).clone()?)))
            .collect())
    }

    /// 目标执行结束后取回它的结果。
    fn take_finish(&mut self, aborted: bool) -> DebugEvent {
        let outcome = self
            .target_result
            .take()
            .and_then(|rx| rx.recv_timeout(TARGET_JOIN_TIMEOUT).ok())
            .unwrap_or_else(|| Err(TesseraError::Sql(String::from("目标连接没有返回结果"))));
        let finish = match outcome {
            Ok(result) => DebugFinish {
                result: Some(result),
                error: None,
                aborted,
            },
            // 用户中止时目标会被服务器打断，这是预期内的，不算执行失败。
            Err(error) if aborted && is_cancelled(&error) => DebugFinish {
                result: None,
                error: None,
                aborted,
            },
            Err(error) => DebugFinish {
                result: None,
                error: Some(error.to_string()),
                aborted,
            },
        };
        DebugEvent::Finished(finish)
    }
}

impl<T: DebugTransport> Debugger for PgDebugger<T> {
    fn abort_handle(&self) -> Arc<dyn Fn() -> Result<()> + Send + Sync> {
        let admin = Arc::clone(&self.admin);
        let session = Arc::clone(&self.session);
        Arc::new(move || {
            let session = session
                .lock()
                .map_err(|_| corrupted())?
                .clone()
                .ok_or_else(|| TesseraError::Sql(String::from("调试会话还没有建立")))?;
            let mut admin = admin.lock().map_err(|_| corrupted())?;
            admin.rows("SELECT pldbg_abort_target($1::int)", &[session])?;
            Ok(())
        })
    }

    fn start(&mut self, target: DebugTarget, breakpoints: &[u32]) -> Result<DebugStarted> {
        self.check_prerequisites(target.oid)?;
        let rows = self
            .control
            .rows("SELECT pldbg_create_listener()", &[])?;
        let session = rows
            .first()
            .and_then(|row| row[0].clone())
            .ok_or_else(|| TesseraError::Sql(String::from("无法创建调试会话")))?;
        *self.session.lock().map_err(|_| corrupted())? = Some(session.clone());
        self.oid = Some(target.oid);

        // 一个断点都没有时停在第一条可执行语句上，否则调用会直接跑完。
        let mut lines = breakpoints.to_vec();
        if lines.is_empty() {
            lines.push(entry_line(&self.function_body(target.oid)?));
        }
        let breakpoints = self.set_breakpoints(&session, target.oid, &lines)?;
        if !breakpoints.iter().any(|breakpoint| breakpoint.set) {
            return Err(TesseraError::Sql(String::from(
                "断点所在的行没有可执行的语句，请把断点设在函数体的语句上",
            )));
        }

        self.launch_target(target, &session)?;
        let rows = self.control.rows(
            "SELECT pldbg_wait_for_target($1::int)",
            std::slice::from_ref(&session),
        )?;
        let outcome = if rows.first().map(|row| cell_bool(cell(row, 0))).unwrap_or(false) {
            DebugEvent::Stopped(self.read_stop(&session)?)
        } else {
            // 目标没碰到任何断点就执行完了；线程结束时已经把这次等待叫醒。
            self.take_finish(false)
        };
        Ok(DebugStarted {
            breakpoints,
            outcome,
        })
    }

    fn step(&mut self, step: DebugStep) -> Result<DebugEvent> {
        let session = self.session()?;
        let call = match step {
            DebugStep::Into => "pldbg_step_into",
            DebugStep::Over => "pldbg_step_over",
            DebugStep::Continue => "pldbg_continue",
        };
        let rows = self
            .control
            .rows(&format!("SELECT {call}($1::int)"), std::slice::from_ref(&session))?;
        if rows.first().map(|row| cell_bool(cell(row, 0))).unwrap_or(false) {
            Ok(DebugEvent::Stopped(self.read_stop(&session)?))
        } else {
            Ok(self.take_finish(false))
        }
    }

    fn set_breakpoint(&mut self, line: u32, enabled: bool) -> Result<bool> {
        let session = self.session()?;
        let oid = self
            .oid
            .ok_or_else(|| TesseraError::Sql(String::from("还没有开始调试")))?;
        self.set_breakpoint_on(&session, oid, line, enabled)
    }
}

/// 目标连接上的步骤：登记为调试目标，再执行调用。
fn run_target<T: DebugTransport>(
    transport: &mut T,
    call: &str,
    session: &str,
    namespace: Option<&str>,
) -> Result<QueryResult> {
    transport.rows(
        "SELECT set_config('application_name', $1, false)",
        &[session.to_string()],
    )?;
    if let Some(schema) = namespace.map(str::trim).filter(|schema| !schema.is_empty()) {
        let quoted = crate::postgres::PostgresDriver.quote_ident(schema);
        transport.rows(
            "SELECT set_config('search_path', $1, false)",
            &[quoted],
        )?;
    }
    transport.execute(call, TARGET_MAX_ROWS)
}

/// 服务器打断目标执行时的错误信息。
fn is_cancelled(error: &TesseraError) -> bool {
    let message = error.to_string();
    message.contains("canceling statement") || message.contains("due to user request")
}

/// 没有断点时用：函数体里第一条可执行的语句在哪一行（从 1 数）。
///
/// 跳过 `DECLARE` 段、`BEGIN` 这一行、空行和注释。找不到时退回第 1 行。
pub fn entry_line(body: &str) -> u32 {
    let mut in_body = false;
    let mut in_block_comment = false;
    for (index, raw) in tessera_core::routine::normalize_newlines(body).lines().enumerate() {
        let line = raw.trim();
        if in_block_comment {
            if line.contains("*/") {
                in_block_comment = false;
            }
            continue;
        }
        let first_word = line.split_whitespace().next().unwrap_or_default();
        if !in_body {
            if first_word.eq_ignore_ascii_case("BEGIN") {
                in_body = true;
            }
            continue;
        }
        if line.is_empty() || line.starts_with("--") {
            continue;
        }
        if line.starts_with("/*") {
            in_block_comment = !line.contains("*/");
            continue;
        }
        return index as u32 + 1;
    }
    1
}

/// 取第 `index` 个格子；行比预期短时当作 NULL，不让调试线程因为下标越界崩掉。
fn cell(row: &[Option<String>], index: usize) -> &Option<String> {
    static EMPTY: Option<String> = None;
    row.get(index).unwrap_or(&EMPTY)
}

fn cell_bool(cell: &Option<String>) -> bool {
    matches!(cell.as_deref().map(str::trim), Some("t") | Some("true") | Some("1"))
}

fn cell_i32(cell: &Option<String>) -> i32 {
    cell.as_deref()
        .and_then(|text| text.trim().parse().ok())
        .unwrap_or(0)
}

fn cell_u64(cell: &Option<String>) -> u64 {
    cell.as_deref()
        .and_then(|text| text.trim().parse().ok())
        .unwrap_or(0)
}

/// 真实连接上的通道：把参数原样交给 `postgres` 客户端，结果统一转成文本。
pub struct PgTransport {
    client: postgres::Client,
}

impl PgTransport {
    pub fn new(client: postgres::Client) -> Self {
        Self { client }
    }
}

impl DebugTransport for PgTransport {
    fn rows(&mut self, sql: &str, params: &[String]) -> Result<Vec<Vec<Option<String>>>> {
        let params: Vec<&(dyn postgres::types::ToSql + Sync)> = params
            .iter()
            .map(|param| param as &(dyn postgres::types::ToSql + Sync))
            .collect();
        let rows = self
            .client
            .query(sql, params.as_slice())
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        Ok(rows
            .iter()
            .map(|row| (0..row.len()).map(|index| cell_text(row, index)).collect())
            .collect())
    }

    fn execute(&mut self, sql: &str, max_rows: usize) -> Result<QueryResult> {
        let start = Instant::now();
        let rows = self
            .client
            .query(sql, &[])
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        let columns = rows
            .first()
            .map(|row| {
                row.columns()
                    .iter()
                    .map(|column| Column {
                        name: column.name().to_string(),
                        type_name: None,
                    })
                    .collect()
            })
            .unwrap_or_default();
        let truncated = rows.len() > max_rows;
        let rows = rows
            .into_iter()
            .take(max_rows)
            .map(|row| {
                (0..row.len())
                    .map(|index| cell_text(&row, index).map(Value::Text).unwrap_or(Value::Null))
                    .collect()
            })
            .collect();
        Ok(QueryResult {
            columns,
            rows,
            affected_rows: None,
            truncated,
            elapsed_ms: start.elapsed().as_millis(),
        })
    }
}

/// 各类列统一转成文本，和假实现的返回形状一致。
fn cell_text(row: &postgres::Row, index: usize) -> Option<String> {
    macro_rules! text_of {
        ($($ty:ty),* $(,)?) => {
            $(if let Ok(value) = row.try_get::<_, Option<$ty>>(index) {
                return value.map(|value| value.to_string());
            })*
        };
    }
    text_of!(String, i16, i32, i64, bool, f32, f64);
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 每条语句及其参数的记录。
    type Log = Arc<Mutex<Vec<(String, Vec<String>)>>>;

    fn log() -> Log {
        Arc::new(Mutex::new(Vec::new()))
    }

    fn calls(log: &Log) -> Vec<(String, Vec<String>)> {
        log.lock().unwrap().clone()
    }

    /// 等某个线程跑到指定的那一步。
    fn wait_for_call(log: &Log, needle: &str) {
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(5) {
            if calls(log).iter().any(|(sql, _)| sql.contains(needle)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("没有等到这条语句：{needle}");
    }

    fn text(value: &str) -> Option<String> {
        Some(String::from(value))
    }

    fn empty_result() -> QueryResult {
        QueryResult {
            columns: Vec::new(),
            rows: Vec::new(),
            affected_rows: None,
            truncated: false,
            elapsed_ms: 0,
        }
    }

    fn target() -> DebugTarget {
        DebugTarget {
            oid: 42,
            call: String::from("SELECT * FROM public.outer()"),
        }
    }

    /// 脚本化的通道：按语句内容挑一条预设的应答（同一条语句多次出现时按先后顺序），
    /// 并记下每条语句。三条连接上发生的事有先后交错的余地，所以不按调用顺序排队。
    /// 一条预设应答：匹配语句的片段和返回的行（用过之后变为 `None`）。
    type Answer = (&'static str, Option<Vec<Vec<Option<String>>>>);
    /// 还没用过的应答清单。
    type AnswerList = Vec<(&'static str, Vec<Vec<Option<String>>>)>;

    struct Script {
        answers: Vec<Answer>,
        log: Log,
        target: Option<Result<QueryResult>>,
        /// 目标连接上的登记语句（set_config）不关心结果，一律回空行。
        auto_answer: bool,
    }

    impl Script {
        fn answers(answers: AnswerList, log: Log) -> Self {
            Self {
                answers: answers.into_iter().map(|(needle, rows)| (needle, Some(rows))).collect(),
                log,
                target: None,
                auto_answer: false,
            }
        }

        fn target(outcome: Result<QueryResult>, log: Log) -> Self {
            Self {
                answers: Vec::new(),
                log,
                target: Some(outcome),
                auto_answer: true,
            }
        }

        /// 管理连接的应答：扩展已装、函数用指定语言、类型 23 是 integer、中止成功。
        fn admin(language: &str, log: Log) -> Self {
            Self::answers(
                vec![
                    ("pldbg_get_proxy_info", vec![vec![text("9.0"), text("1.2")]]),
                    ("pg_language", vec![vec![text(language)]]),
                    ("format_type", vec![vec![text("23"), text("integer")]]),
                    // 目标线程结束时也会中止一次，所以准备两条。
                    ("pldbg_abort_target", vec![vec![text("t")]]),
                    ("pldbg_abort_target", vec![vec![text("t")]]),
                ],
                log,
            )
        }

        /// 让某条语句没有应答（模拟服务器报错）。
        fn drop_answer(&mut self, needle: &str) {
            self.answers.retain(|(found, _)| *found != needle);
        }
    }

    impl DebugTransport for Script {
        fn rows(&mut self, sql: &str, params: &[String]) -> Result<Vec<Vec<Option<String>>>> {
            self.log
                .lock()
                .unwrap()
                .push((sql.to_string(), params.to_vec()));
            if self.auto_answer {
                return Ok(Vec::new());
            }
            let index = self
                .answers
                .iter()
                .position(|(needle, answer)| answer.is_some() && sql.contains(needle))
                .ok_or_else(|| TesseraError::Sql(format!("没有为这条语句准备应答：{sql}")))?;
            Ok(self.answers[index].1.take().unwrap())
        }

        fn execute(&mut self, sql: &str, _max_rows: usize) -> Result<QueryResult> {
            self.log
                .lock()
                .unwrap()
                .push((sql.to_string(), Vec::new()));
            self.target.take().expect("目标连接只执行一次调用")
        }
    }

    /// 一次正常停下的控制连接应答：会话号、一个断点、等待目标、两层调用栈、两个变量。
    fn control_stop_answers() -> Vec<(&'static str, Vec<Vec<Option<String>>>)> {
        vec![
            ("pldbg_create_listener", vec![vec![text("7")]]),
            ("pldbg_set_breakpoint", vec![vec![text("t")]]),
            ("pldbg_wait_for_target", vec![vec![text("t")]]),
            ("pldbg_get_stack", stack_answer()),
            ("pldbg_get_variables", variables_answer()),
        ]
    }

    /// 两层调用栈：最里层是 inner 的第 4 行，外面一层是 outer 的第 9 行。
    fn stack_answer() -> Vec<Vec<Option<String>>> {
        vec![
            vec![
                text("0"),
                text("public.inner(integer)"),
                text("43"),
                text("4"),
                text("n=2"),
            ],
            vec![
                text("1"),
                text("public.outer()"),
                text("42"),
                text("9"),
                text(""),
            ],
        ]
    }

    /// 最里层那一帧的两个变量：一个参数、一个声明为不为空的局部变量。
    fn variables_answer() -> Vec<Vec<Option<String>>> {
        vec![
            vec![
                text("n"),
                text("argument"),
                text("1"),
                text("f"),
                text("f"),
                text("f"),
                text("23"),
                text("2"),
            ],
            vec![
                text("total"),
                text("local variable"),
                text("3"),
                text("f"),
                text("f"),
                text("t"),
                text("23"),
                None,
            ],
        ]
    }

    /// 两个断点、停在 `inner` 第 4 行的调试会话；之后的单步由调用方准备应答。
    fn stopped_debugger(control: Script, admin: Script, target_log: Log) -> PgDebugger<Script> {
        let mut debugger = PgDebugger::new(
            control,
            Script::target(Ok(empty_result()), target_log),
            admin,
            None,
        );
        debugger.start(target(), &[1]).unwrap();
        debugger
    }

    #[test]
    fn start_follows_the_pldbgapi_handshake() {
        let admin_log = log();
        let control_log = log();
        let target_log = log();
        let mut control = Script::answers(control_stop_answers(), Arc::clone(&control_log));
        // 第二个断点落在空行上：服务器设不上，会话照常建立。
        control
            .answers
            .insert(2, ("pldbg_set_breakpoint", Some(vec![vec![text("f")]])));
        let mut debugger = PgDebugger::new(
            control,
            Script::target(Ok(empty_result()), Arc::clone(&target_log)),
            Script::admin("plpgsql", Arc::clone(&admin_log)),
            Some("public"),
        );
        let started = debugger.start(target(), &[2, 5]).unwrap();
        let DebugEvent::Stopped(ref stop) = started.outcome else {
            panic!("应当在第一个断点处停下");
        };
        assert_eq!(
            started.breakpoints,
            vec![
                DebugBreakpoint { line: 2, set: true },
                DebugBreakpoint { line: 5, set: false }
            ]
        );
        assert_eq!(stop.frames.len(), 2);
        assert_eq!((stop.frames[0].line, stop.frames[1].line), (4, 9));
        assert_eq!(stop.frames[0].args.as_deref(), Some("n=2"));
        assert_eq!(stop.frames[1].func_oid, 42);
        assert_eq!(stop.variables.len(), 2);
        assert_eq!(stop.variables[0].var_class, "argument");
        assert_eq!(stop.variables[0].type_name.as_deref(), Some("integer"));
        assert!(stop.variables[1].is_not_null && stop.variables[1].value.is_none());

        let control = calls(&control_log);
        let statements: Vec<&str> = control.iter().map(|(sql, _)| sql.as_str()).collect();
        assert_eq!(
            statements,
            vec![
                "SELECT pldbg_create_listener()",
                "SELECT pldbg_set_breakpoint($1::int, $2::oid, $3::int)",
                "SELECT pldbg_set_breakpoint($1::int, $2::oid, $3::int)",
                "SELECT pldbg_wait_for_target($1::int)",
                "SELECT level, targetname, func, linenumber, args FROM pldbg_get_stack($1::int)",
                "SELECT name, varclass, linenumber, isunique, isconst, isnotnull, dtype, value FROM pldbg_get_variables($1::int)",
            ]
        );
        assert_eq!(control[1].1, vec!["7", "42", "2"]);
        assert_eq!(control[2].1, vec!["7", "42", "5"]);
        assert_eq!(control[3].1, vec!["7"]);

        wait_for_call(&target_log, "public.outer()");
        assert_eq!(
            calls(&target_log),
            vec![
                (
                    String::from("SELECT set_config('application_name', $1, false)"),
                    vec![String::from("7")]
                ),
                (
                    String::from("SELECT set_config('search_path', $1, false)"),
                    vec![String::from("\"public\"")]
                ),
                (String::from("SELECT * FROM public.outer()"), Vec::new()),
            ]
        );
        // 目标跑完之后要叫醒控制连接：在管理连接上中止目标。
        wait_for_call(&admin_log, "pldbg_abort_target");
        let admin = calls(&admin_log);
        assert_eq!(admin[0].0, "SELECT serverversionstr, proxyapiver FROM pldbg_get_proxy_info()");
        assert_eq!(admin[1].1, vec!["42"]);
        let types = admin
            .iter()
            .find(|(sql, _)| sql.contains("format_type"))
            .expect("要把类型 oid 换成名字");
        assert_eq!(types.1, vec!["{23}"]);
        let abort = admin
            .iter()
            .find(|(sql, _)| sql.contains("pldbg_abort_target"))
            .unwrap();
        assert_eq!(abort.1, vec!["7"]);
    }

    #[test]
    fn step_that_returns_false_reports_the_target_result() {
        let control_log = log();
        let target_log = log();
        let mut control = Script::answers(control_stop_answers(), Arc::clone(&control_log));
        control.answers.push(("pldbg_step_over", Some(vec![vec![text("f")]])));
        let mut debugger = PgDebugger::new(
            control,
            Script::target(
                Ok(QueryResult {
                    affected_rows: Some(1),
                    ..empty_result()
                }),
                Arc::clone(&target_log),
            ),
            Script::admin("plpgsql", log()),
            None,
        );
        debugger.start(target(), &[1]).unwrap();
        let outcome = debugger.step(DebugStep::Over).unwrap();
        let DebugEvent::Finished(finish) = outcome else {
            panic!("单步返回 false 表示目标已执行完");
        };
        assert_eq!(finish.result.map(|result| result.affected_rows), Some(Some(1)));
        assert!(!finish.aborted && finish.error.is_none());
        let last = calls(&control_log).pop().unwrap();
        assert_eq!(
            last,
            (String::from("SELECT pldbg_step_over($1::int)"), vec![String::from("7")])
        );
        // 目标线程没有设 search_path：这次没有命名空间。
        assert_eq!(calls(&target_log).len(), 2);
    }

    #[test]
    fn steps_use_the_command_matching_the_step_kind() {
        let control_log = log();
        let mut control = Script::answers(control_stop_answers(), Arc::clone(&control_log));
        // 步入后再次停下，继续后目标执行完。
        control.answers.push(("pldbg_step_into", Some(vec![vec![text("t")]])));
        control.answers.push(("pldbg_get_stack", Some(stack_answer())));
        control.answers.push(("pldbg_get_variables", Some(variables_answer())));
        control.answers.push(("pldbg_continue", Some(vec![vec![text("f")]])));
        // 停下两次，类型名也要查两次。
        let mut admin = Script::admin("plpgsql", log());
        admin
            .answers
            .push(("format_type", Some(vec![vec![text("23"), text("integer")]])));
        let mut debugger = stopped_debugger(control, admin, log());
        assert!(matches!(
            debugger.step(DebugStep::Into).unwrap(),
            DebugEvent::Stopped(_)
        ));
        assert!(matches!(
            debugger.step(DebugStep::Continue).unwrap(),
            DebugEvent::Finished(_)
        ));
        let statements: Vec<String> = calls(&control_log)
            .into_iter()
            .filter(|(sql, _)| sql.contains("pldbg_step_") || sql.contains("pldbg_continue"))
            .map(|(sql, _)| sql)
            .collect();
        assert_eq!(
            statements,
            vec![
                String::from("SELECT pldbg_step_into($1::int)"),
                String::from("SELECT pldbg_continue($1::int)"),
            ]
        );
    }

    #[test]
    fn missing_extension_is_reported_before_anything_else() {
        let control_log = log();
        let mut admin = Script::admin("plpgsql", log());
        admin.drop_answer("pldbg_get_proxy_info");
        let mut debugger = PgDebugger::new(
            Script::answers(Vec::new(), Arc::clone(&control_log)),
            Script::target(Ok(empty_result()), log()),
            admin,
            None,
        );
        let error = debugger.start(target(), &[1]).unwrap_err().to_string();
        assert!(error.contains("pldbgapi"), "{error}");
        assert!(calls(&control_log).is_empty(), "扩展没装时不应继续建会话");
    }

    #[test]
    fn non_plpgsql_function_is_rejected() {
        let mut debugger = PgDebugger::new(
            Script::answers(Vec::new(), log()),
            Script::target(Ok(empty_result()), log()),
            Script::admin("sql", log()),
            None,
        );
        let error = debugger.start(target(), &[1]).unwrap_err().to_string();
        assert!(error.contains("PL/pgSQL") && error.contains("sql"), "{error}");
    }

    #[test]
    fn a_target_that_never_reaches_a_breakpoint_finishes_on_its_own() {
        let control_log = log();
        let mut control = Script::answers(control_stop_answers(), Arc::clone(&control_log));
        control.answers[2] = ("pldbg_wait_for_target", Some(vec![vec![text("f")]]));
        let mut debugger = PgDebugger::new(
            control,
            Script::target(
                Ok(QueryResult {
                    affected_rows: Some(3),
                    ..empty_result()
                }),
                log(),
            ),
            Script::admin("plpgsql", log()),
            None,
        );
        let started = debugger.start(target(), &[3]).unwrap();
        let DebugEvent::Finished(finish) = started.outcome else {
            panic!("目标没有停在断点上");
        };
        assert_eq!(finish.result.map(|result| result.affected_rows), Some(Some(3)));
        assert!(!finish.aborted && finish.error.is_none());
    }

    #[test]
    fn a_target_error_is_reported_with_the_finish() {
        let mut control = Script::answers(control_stop_answers(), log());
        control.answers[2] = ("pldbg_wait_for_target", Some(vec![vec![text("f")]]));
        let mut debugger = PgDebugger::new(
            control,
            Script::target(
                Err(TesseraError::Sql(String::from("ERROR:  division by zero"))),
                log(),
            ),
            Script::admin("plpgsql", log()),
            None,
        );
        let started = debugger.start(target(), &[3]).unwrap();
        let DebugEvent::Finished(finish) = started.outcome else {
            panic!("目标没有停在断点上");
        };
        // 错误沿用其他查询失败的显示格式。
        assert_eq!(finish.error.as_deref(), Some("SQL 错误: ERROR:  division by zero"));
        assert!(finish.result.is_none() && !finish.aborted);
    }

    #[test]
    fn no_usable_breakpoint_refuses_to_launch() {
        let control_log = log();
        let target_log = log();
        let mut control = Script::answers(control_stop_answers(), Arc::clone(&control_log));
        control.answers[1] = ("pldbg_set_breakpoint", Some(vec![vec![text("f")]])); // 空行上设不上
        let mut debugger = PgDebugger::new(
            control,
            Script::target(Ok(empty_result()), Arc::clone(&target_log)),
            Script::admin("plpgsql", log()),
            None,
        );
        let error = debugger.start(target(), &[8]).unwrap_err().to_string();
        assert!(error.contains("没有可执行的语句"), "{error}");
        assert!(calls(&target_log).is_empty(), "没有可用断点时不应发起调用");
        assert_eq!(calls(&control_log).len(), 2, "设完断点就应当停下");
    }

    #[test]
    fn without_breakpoints_it_stops_at_the_first_statement() {
        let admin_log = log();
        let control_log = log();
        let mut admin = Script::admin("plpgsql", Arc::clone(&admin_log));
        admin.answers.insert(
            2,
            (
                "prosrc",
                Some(vec![vec![
                    text("DECLARE\n  n integer := 0;\nBEGIN\n  -- 说明\n  n := n + 1;\n  RETURN n;\nEND;"),
                ]]),
            ),
        );
        let mut debugger = PgDebugger::new(
            Script::answers(control_stop_answers(), Arc::clone(&control_log)),
            Script::target(Ok(empty_result()), log()),
            admin,
            None,
        );
        debugger.start(target(), &[]).unwrap();
        assert_eq!(
            calls(&control_log)[1].1,
            vec!["7", "42", "5"],
            "断点应设在第一条语句上"
        );
        assert!(calls(&admin_log)[2].0.contains("prosrc"));
    }

    #[test]
    fn abort_runs_on_the_admin_connection_with_the_session() {
        let admin_log = log();
        let mut debugger = PgDebugger::new(
            Script::answers(control_stop_answers(), log()),
            Script::target(Ok(empty_result()), log()),
            Script::admin("plpgsql", Arc::clone(&admin_log)),
            None,
        );
        // 还没建立会话：中止句柄不知道会话号，应当报错而不是发出语句。
        assert!(debugger.abort_handle()().is_err());
        debugger.start(target(), &[1]).unwrap();
        debugger.abort_handle()().unwrap();
        let abort = calls(&admin_log)
            .into_iter()
            .find(|(sql, _)| sql.contains("pldbg_abort_target"))
            .unwrap();
        assert_eq!(abort.1, vec!["7"]);
    }

    #[test]
    fn breakpoints_can_be_changed_while_stopped() {
        let control_log = log();
        let mut control = Script::answers(control_stop_answers(), Arc::clone(&control_log));
        control
            .answers
            .push(("pldbg_set_breakpoint", Some(vec![vec![text("t")]])));
        control
            .answers
            .push(("pldbg_drop_breakpoint", Some(vec![vec![text("t")]])));
        let mut debugger = stopped_debugger(control, Script::admin("plpgsql", log()), log());
        assert!(debugger.set_breakpoint(12, true).unwrap());
        assert!(debugger.set_breakpoint(12, false).unwrap());
        let toggled: Vec<(String, Vec<String>)> = calls(&control_log)
            .into_iter()
            .filter(|(_, params)| params.iter().any(|param| param == "12"))
            .collect();
        assert_eq!(
            toggled,
            vec![
                (
                    String::from("SELECT pldbg_set_breakpoint($1::int, $2::oid, $3::int)"),
                    vec![String::from("7"), String::from("42"), String::from("12")]
                ),
                (
                    String::from("SELECT pldbg_drop_breakpoint($1::int, $2::oid, $3::int)"),
                    vec![String::from("7"), String::from("42"), String::from("12")]
                ),
            ]
        );
    }

    #[test]
    fn entry_line_skips_declarations_comments_and_begin() {
        let body = "\nDECLARE\n  n integer := 0;\nBEGIN\n  -- 说明\n  /* 块注释\n     还没结束 */\n  n := n + 1;\n  RETURN n;\nEND;\n";
        assert_eq!(entry_line(body), 8);
        assert_eq!(entry_line("begin\n  RETURN 1;"), 2);
        // 没有语句的函数体落在 END 上：服务器会拒绝这个断点，用户能看到提示。
        assert_eq!(entry_line("BEGIN\nEND;"), 2);
        assert_eq!(entry_line(""), 1);
    }

    #[test]
    fn cells_parse_the_way_postgres_prints_them() {
        assert!(cell_bool(&text("t")) && cell_bool(&text(" true ")) && !cell_bool(&text("f")) && !cell_bool(&None));
        assert_eq!(cell_i32(&text(" 12 ")), 12);
        assert_eq!(cell_u64(&None), 0);
        assert_eq!(cell(&[], 3), &None);
    }
}
