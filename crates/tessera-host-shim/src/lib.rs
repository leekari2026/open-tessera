//! 命令层的宿主抽象。
//!
//! 命令实现需要三个宿主能力：读取应用状态、向界面发事件、把阻塞工作
//! 放到后台线程。这里用最小的 trait / 类型提供它们，让 service 不链接任何 GUI 框架；
//! daemon 负责把事件写到 stdout。为了不改动 119 个命令的行为，这里提供同名 API 的轻量实现：
//!
//! - `State`：对 `&AppState` 的透明包装；
//! - `AppHandle`：持有 `Arc<AppState>` 和一个事件 sink；
//! - `spawn_blocking`：同步执行后返回已就绪的 future；
//! - `#[hostshim::command]`：无操作属性宏（标记命令边界，供工具链识别）。
//!
//! daemon 把 `State`/`AppHandle` 适配成这里的类型后调用同一份 service 函数。

pub mod app;
pub mod async_runtime;
pub mod state;

pub use app::AppHandle;
pub use state::State;
pub use tessera_host_shim_macros::command;

/// 事件发射的 trait 占位；命令代码只 import，调用的仍是 `AppHandle::emit`。
pub trait Emitter {}

/// 管理器 trait 占位；`state` 是 `AppHandle` 的固有方法。
pub trait Manager {}
