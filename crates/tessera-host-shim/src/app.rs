use std::any::Any;
use std::sync::Arc;

use serde::Serialize;

use crate::state::State;

type Sink = Arc<dyn Fn(&str, serde_json::Value) + Send + Sync>;

/// 命令实现只用到 `state()` 和 `emit()`。
#[derive(Clone)]
pub struct AppHandle {
    data: Arc<dyn Any + Send + Sync>,
    sink: Sink,
}

impl AppHandle {
    pub fn new<T: Any + Send + Sync>(data: Arc<T>, sink: Sink) -> Self {
        Self { data, sink }
    }

    pub fn state<T: Any + Send + Sync>(&self) -> State<'_, T> {
        let data = self
            .data
            .downcast_ref::<T>()
            .expect("AppHandle 中的数据不是请求的类型");
        State::new(data)
    }

    /// 返回 `Result`：调用点普遍写成 `let _ = app.emit(..)`，序列化失败不该中断命令。
    pub fn emit<S: Serialize>(&self, event: &str, payload: S) -> Result<(), String> {
        let value = serde_json::to_value(payload).map_err(|error| error.to_string())?;
        (self.sink)(event, value);
        Ok(())
    }
}
