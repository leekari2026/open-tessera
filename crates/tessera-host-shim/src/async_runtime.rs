use std::fmt;
use std::future::Future;

/// 后台线程异常结束；daemon 只把它转成字符串回给调用方。
#[derive(Debug)]
pub struct JoinError(pub String);

impl fmt::Display for JoinError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for JoinError {}

/// 在独立线程上执行闭包，返回一个等待结果的 future。
///
/// 语义：即使调用方不 await（例如 AI 对话命令），闭包也会
/// 继续跑完并通过 sink 推事件；await 时则拿到返回值。
pub fn spawn_blocking<F, T>(f: F) -> impl Future<Output = Result<T, JoinError>>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    let (tx, rx) = futures::channel::oneshot::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    async move { rx.await.map_err(|error| JoinError(error.to_string())) }
}

/// 在没有异步 runtime 的环境里驱动 service 的 future。
pub fn block_on<F: Future>(future: F) -> F::Output {
    futures::executor::block_on(future)
}
