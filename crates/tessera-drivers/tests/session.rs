use tessera_core::{ExecOptions, 
    ConnectionProfile, QueryResult, SessionCommand, SessionEvent, SessionHandle, Value,
};
use std::time::Duration;

fn wait_for<F>(handle: &SessionHandle, mut matches: F) -> SessionEvent
where
    F: FnMut(&SessionEvent) -> bool,
{
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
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

#[test]
fn session_query_and_transaction_rollback() {
    let mut path = std::env::temp_dir();
    path.push(format!(
        "tessera_session_test_{}_{}.db",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    tessera_drivers::sqlite::create_demo_database(&path).expect("create demo");

    let mut profile = ConnectionProfile::new("sqlite", "session-test");
    profile.database = path.display().to_string();

    let handle = SessionHandle::spawn(profile, tessera_drivers::default_registry);
    wait_for(&handle, |e| matches!(e, SessionEvent::Connected));

    handle.send(SessionCommand::Namespaces);
    let namespaces = match wait_for(&handle, |e| matches!(e, SessionEvent::Namespaces(_))) {
        SessionEvent::Namespaces(list) => list,
        _ => unreachable!(),
    };
    assert!(namespaces.contains(&String::from("main")));

    handle.send(SessionCommand::Schema {
        namespace: Some(String::from("main")),
    });
    let tables = match wait_for(&handle, |e| matches!(e, SessionEvent::Schema { .. })) {
        SessionEvent::Schema { tables, .. } => tables,
        _ => unreachable!(),
    };
    assert!(tables.iter().any(|t| t.name == "users"));

    let count = |handle: &SessionHandle, sql: &str| -> QueryResult {
        handle.send(SessionCommand::Query {
            statements: vec![sql.to_string()],
            max_rows: 100,
            namespace: None,
            options: ExecOptions::default(),
        });
        let result = match wait_for(handle, |e| matches!(e, SessionEvent::Result { .. })) {
            SessionEvent::Result { result, .. } => result,
            _ => unreachable!(),
        };
        wait_for(handle, |e| matches!(e, SessionEvent::QueryDone { .. }));
        result
    };

    let before = count(&handle, "SELECT COUNT(*) AS n FROM users");
    assert!(matches!(before.rows[0][0], Value::Integer(n) if n >= 5));

    handle.send(SessionCommand::Begin);
    wait_for(&handle, |e| matches!(e, SessionEvent::TxState(true)));

    handle.send(SessionCommand::Query {
        statements: vec![String::from("INSERT INTO users(name) VALUES ('tx-user')")],
        max_rows: 100,
        namespace: None,
        options: ExecOptions::default(),
    });
    wait_for(&handle, |e| matches!(e, SessionEvent::QueryDone { .. }));

    handle.send(SessionCommand::Rollback);
    wait_for(&handle, |e| matches!(e, SessionEvent::TxState(false)));

    let after = count(
        &handle,
        "SELECT COUNT(*) AS n FROM users WHERE name = 'tx-user'",
    );
    assert!(matches!(after.rows[0][0], Value::Integer(0)));

    handle.send(SessionCommand::ConnectionInfo);
    let version = match wait_for(&handle, |e| {
        matches!(e, SessionEvent::ConnectionInfo { .. })
    }) {
        SessionEvent::ConnectionInfo { version } => version,
        _ => unreachable!(),
    };
    assert!(!version.is_empty());

    handle.close();
    let _ = std::fs::remove_file(&path);
}
