//! 存储过程调试的通用约定。
//!
//! 具体协议在驱动里实现（目前只有 PostgreSQL 的 `pldbgapi`）；core 只约定
//! 一次调试会话的形状：怎么开始、单步得到什么、怎么中止，以及事件的数据结构。
//! 桌面端按这些类型驱动界面，不依赖某个数据库。

use std::sync::Arc;

use crate::driver::QueryResult;
use crate::error::Result;

/// 单步的方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DebugStep {
    /// 步入：进入当前行调用的函数。
    Into,
    /// 步过：执行完当前行，停在同一个函数的下一行。
    Over,
    /// 继续：一直执行到下一个断点或结束。
    Continue,
}

/// 调用栈里的一帧。
#[derive(Debug, Clone, PartialEq)]
pub struct DebugFrame {
    /// 0 是最里层，也就是正在执行的那一帧。
    pub level: i32,
    /// 函数签名，例如 `public.add(integer, integer)`。
    pub target_name: String,
    pub func_oid: u64,
    /// 当前停在这一帧的哪一行（相对函数体正文，从 1 数）。
    pub line: i32,
    /// 实参，例如 `a=1, b=2`。
    pub args: Option<String>,
}

/// 一个参数或局部变量的当前值。
#[derive(Debug, Clone, PartialEq)]
pub struct DebugVariable {
    pub name: String,
    /// 种类：`argument` / `local variable` / `constant` …，由服务器给出。
    pub var_class: String,
    /// 声明所在的行。
    pub line: i32,
    pub is_unique: bool,
    pub is_const: bool,
    pub is_not_null: bool,
    /// 数据类型的 oid。
    pub dtype: u64,
    /// 类型名，例如 `integer`；服务器给不出时为空。
    pub type_name: Option<String>,
    /// 值的文本形式；`None` 表示 NULL。
    pub value: Option<String>,
}

/// 一次停下的现场：调用栈和当前帧的变量。
#[derive(Debug, Clone, PartialEq)]
pub struct DebugStop {
    pub frames: Vec<DebugFrame>,
    pub variables: Vec<DebugVariable>,
}

/// 目标执行结束。
#[derive(Debug, Clone)]
pub struct DebugFinish {
    /// 调用语句的结果（有结果集时）。
    pub result: Option<QueryResult>,
    /// 目标执行出错时的错误信息。
    pub error: Option<String>,
    /// 是不是被用户中止的。
    pub aborted: bool,
}

/// 单步 / 继续的结果。
#[derive(Debug, Clone)]
pub enum DebugEvent {
    Stopped(DebugStop),
    Finished(DebugFinish),
}

/// 要调试的目标：哪个函数、怎么调用。
#[derive(Debug, Clone, PartialEq)]
pub struct DebugTarget {
    /// 函数在服务器上的对象 id。
    pub oid: u64,
    /// 完整的调用语句，例如 `SELECT * FROM public.add(1, 2)`。
    pub call: String,
}

/// 一个断点的设置结果：服务器不接受这个行号（那一行没有可执行的语句）时 `set` 为 false。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DebugBreakpoint {
    pub line: u32,
    pub set: bool,
}

/// [`Debugger::start`] 的返回值：断点设置结果和目标的第一个状态。
#[derive(Debug, Clone)]
pub struct DebugStarted {
    pub breakpoints: Vec<DebugBreakpoint>,
    pub outcome: DebugEvent,
}

/// 一次调试会话。
///
/// 方法都是阻塞的：`start` 和 `step` 要等到目标停下或执行完才返回，
/// 所以整个对象必须放在专门的后台线程上使用；中止走 [`Debugger::abort_handle`]，
/// 可以从别的线程调用。
pub trait Debugger: Send {
    /// 返回中止句柄：中断目标的执行，让正在阻塞的 `start` / `step` 以「已结束」返回。
    fn abort_handle(&self) -> Arc<dyn Fn() -> Result<()> + Send + Sync>;

    /// 建立调试会话、设置断点、在目标连接上发起调用，停在第一个断点处。
    ///
    /// `breakpoints` 是相对函数体正文的行号。为空时由实现决定在入口处停下。
    /// 目标没有遇到任何断点就执行完时，`outcome` 是 `Finished`。
    fn start(&mut self, target: DebugTarget, breakpoints: &[u32]) -> Result<DebugStarted>;

    /// 单步或继续，阻塞到下一次停下或执行结束。
    fn step(&mut self, step: DebugStep) -> Result<DebugEvent>;

    /// 目标停在断点处时新增（`enabled`）或删除一个断点，返回服务器是否接受这个行号。
    /// 只能在两次停下之间调用。
    fn set_breakpoint(&mut self, line: u32, enabled: bool) -> Result<bool>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debugger_object_is_usable_through_a_boxed_trait_object() {
        struct Idle;
        impl Debugger for Idle {
            fn abort_handle(&self) -> Arc<dyn Fn() -> Result<()> + Send + Sync> {
                Arc::new(|| Ok(()))
            }
            fn start(&mut self, _target: DebugTarget, _breakpoints: &[u32]) -> Result<DebugStarted> {
                Ok(DebugStarted {
                    breakpoints: Vec::new(),
                    outcome: DebugEvent::Finished(DebugFinish {
                        result: None,
                        error: None,
                        aborted: false,
                    }),
                })
            }
            fn step(&mut self, _step: DebugStep) -> Result<DebugEvent> {
                Ok(DebugEvent::Finished(DebugFinish {
                    result: None,
                    error: None,
                    aborted: false,
                }))
            }
            fn set_breakpoint(&mut self, _line: u32, _enabled: bool) -> Result<bool> {
                Ok(true)
            }
        }
        let mut debugger: Box<dyn Debugger> = Box::new(Idle);
        let abort = debugger.abort_handle();
        let started = debugger
            .start(DebugTarget { oid: 1, call: String::from("SELECT f()") }, &[])
            .unwrap();
        assert!(matches!(started.outcome, DebugEvent::Finished(_)));
        abort().unwrap();
    }
}
