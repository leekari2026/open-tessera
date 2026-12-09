//! 连不上时必须报“连接失败”，而不是假装连上了。
//!
//! ClickHouse 走 HTTP，`connect` 只构造连接对象、不发请求；如果会话层
//! 不补一次真实往返，停掉的服务端会被报成已连接（见 Sidebar 的“连接已关闭”）。

use tessera_core::{ConnectionProfile, SessionEvent, SessionHandle};
use std::time::Duration;

fn wait_for<F>(handle: &SessionHandle, mut matches: F) -> SessionEvent
where
    F: FnMut(&SessionEvent) -> bool,
{
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    loop {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        assert!(!remaining.is_zero(), "等待会话事件超时");
        let event = handle
            .recv_timeout(remaining)
            .unwrap_or_else(|| panic!("等待会话事件超时"));
        if matches(&event) {
            return event;
        }
    }
}

/// 取一个本地必然没人监听的端口：先绑定再释放。
fn dead_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("绑定临时端口失败");
    let port = listener.local_addr().expect("读取临时端口失败").port();
    drop(listener);
    port
}

#[test]
fn unreachable_clickhouse_reports_connect_failure() {
    let mut profile = ConnectionProfile::new("clickhouse", "unreachable");
    profile.host = String::from("127.0.0.1");
    profile.port = dead_port();
    profile.user = String::from("tessera");
    profile.database = String::from("shop");

    let handle = SessionHandle::spawn(profile, tessera_drivers::default_registry);

    let event = wait_for(&handle, |event| {
        matches!(
            event,
            SessionEvent::Connected | SessionEvent::ConnectFailed(_)
        )
    });
    let message = match event {
        SessionEvent::ConnectFailed(message) => message,
        SessionEvent::Connected => panic!("服务端不可达却报告连接成功"),
        other => unreachable!("{other:?}"),
    };

    // 给用户看的一句话，不该把内部 URL 和英文前缀直接甩出来。
    assert!(
        message.contains("无法连接"),
        "错误文案应当可读，实际：{message}"
    );
    assert!(
        !message.contains("http://"),
        "错误文案不应包含内部 URL，实际：{message}"
    );
    assert!(
        !message.contains("Connection Failed"),
        "错误文案不应包含 ureq 的英文前缀，实际：{message}"
    );
}
