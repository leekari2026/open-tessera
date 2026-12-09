//! 日志初始化。
//!
//! 出问题时用户不需要装调试器：把 `RUST_LOG` 设成 `tessera=debug` 重启，
//! 日志落在 `%APPDATA%\tessera\logs\tessera.log`，发过来就能查。
//!
//! 默认写 `info` 以上。文件按天滚动，保留最近 7 天。

use std::path::PathBuf;

use tracing_subscriber::filter::EnvFilter;
use tracing_subscriber::fmt::writer::MakeWriterExt;

/// 日志保留天数。
const KEEP_DAYS: usize = 7;

/// 默认过滤器的构建块：按 target 精确匹配，方便测试逐个核对。
///
/// `EnvFilter` 的 `tessera=info` 只匹配 target 为 `tessera` 或 `tessera::*` 的日志，
/// 不会前缀匹配 `tessera_service`。漏写任何一个 crate，它的日志就静默消失。
const DEFAULT_TARGETS: [&str; 4] = [
    "tessera",
    "tessera_desktop",
    "tessera_service",
    "tessera_daemon",
];

/// 默认过滤器：`tessera=info,tessera_desktop=info,...`。
fn default_filter() -> String {
    DEFAULT_TARGETS
        .iter()
        .map(|target| format!("{target}=info"))
        .collect::<Vec<_>>()
        .join(",")
}

/// 初始化全局日志。重复调用是安全的（第二次会直接返回）。
pub fn init() {
    let directory = log_directory();
    // 默认 info：出问题时日志里要有执行脉络可看，只留 warn 等于什么都没有。
    // 真要安静可以用 RUST_LOG 覆盖。
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new(default_filter()));

    // 拿不到可写目录时退到只输出到 stderr，不能让日志把启动搞挂。
    let Some(directory) = directory else {
        let _ = tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_writer(std::io::stderr)
            .try_init();
        return;
    };

    if std::fs::create_dir_all(&directory).is_err() {
        let _ = tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_writer(std::io::stderr)
            .try_init();
        return;
    }

    let file = tracing_appender::rolling::Builder::new()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .filename_prefix("tessera")
        .filename_suffix("log")
        .max_log_files(KEEP_DAYS)
        .build(&directory);

    match file {
        Ok(appender) => {
            // 同时写文件与 stderr：开发时能直接在终端看到。
            let writer = appender.and(std::io::stderr);
            let _ = tracing_subscriber::fmt()
                .with_env_filter(filter)
                .with_writer(writer)
                .with_ansi(false)
                .with_target(true)
                .with_thread_names(true)
                .try_init();
        }
        Err(_) => {
            let _ = tracing_subscriber::fmt()
                .with_env_filter(filter)
                .with_writer(std::io::stderr)
                .try_init();
        }
    }
}

/// 日志目录：`%APPDATA%\tessera\logs`；设置了 `TESSERA_DATA_DIR` 时是 `<data>\logs`。
///
/// 隔离实例（测试、冒烟）的数据不能混进用户正在用的目录，日志也一样。
pub fn log_directory() -> Option<PathBuf> {
    if let Ok(dir) = std::env::var("TESSERA_DATA_DIR") {
        if !dir.trim().is_empty() {
            return Some(PathBuf::from(dir).join("logs"));
        }
    }
    dirs::config_dir().map(|base| base.join("tessera").join("logs"))
}

/// 把 panic 记进日志。
///
/// 默认的 panic 只打到 stderr，而桌面应用在 Windows 上没有控制台，
/// 用户报「崩溃」时日志文件里什么都看不到。装上这个钩子后，panic 的
/// 位置和消息都会落到 `tessera.<date>.log`，同时保留默认行为。
pub fn install_panic_hook() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let location = info
            .location()
            .map(|loc| format!("{}:{}", loc.file(), loc.line()))
            .unwrap_or_else(|| String::from("<unknown>"));
        let payload = info
            .payload()
            .downcast_ref::<&str>()
            .map(|text| (*text).to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| String::from("<non-string panic payload>"));
        let thread = std::thread::current();
        tracing::error!(
            target: "tessera::panic",
            location = %location,
            thread = %thread.name().unwrap_or("<unnamed>"),
            "线程 panic：{payload}"
        );
        default_hook(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_directory_ends_with_logs() {
        if let Some(path) = log_directory() {
            assert!(path.ends_with("logs"));
            assert!(path.to_string_lossy().contains("tessera"));
        }
    }
}
