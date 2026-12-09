#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Tessera 无界面后端：Electron 主进程通过 stdin/stdout 上的 JSON-RPC 调用。
//!
//! 协议是 NDJSON + JSON-RPC 2.0；方法名与前端 `invoke` 完全一致，
//! 事件以 notification 形式回传（`ai://event`、`debug://event`）。

mod dispatch;

use std::io::{BufRead, Write};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use tessera_service::state::AppState;

type Out = Arc<Mutex<std::io::Stdout>>;

fn write_line(out: &Out, value: Value) {
    if let Ok(mut lock) = out.lock() {
        let _ = writeln!(lock, "{value}");
        let _ = lock.flush();
    }
}

fn main() {
    tessera_service::logging::init();
    tracing::info!(version = env!("CARGO_PKG_VERSION"), "tessera-daemon 启动");

    let state = Arc::new(AppState::new());
    let out: Out = Arc::new(Mutex::new(std::io::stdout()));

    let sink: dispatch::Sink = {
        let out = out.clone();
        Arc::new(move |channel: &str, payload: Value| {
            write_line(
                &out,
                json!({
                    "jsonrpc": "2.0",
                    "method": "event",
                    "params": { "channel": channel, "payload": payload }
                }),
            );
        })
    };

    write_line(
        &out,
        json!({
            "jsonrpc": "2.0",
            "method": "ready",
            "params": { "protocol": 1, "version": env!("CARGO_PKG_VERSION") }
        }),
    );

    let stdin = std::io::stdin();
    let mut reader = stdin.lock();
    let mut line = String::new();

    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => break,
        }
        if line.trim().is_empty() {
            continue;
        }

        let request: Value = match serde_json::from_str(&line) {
            Ok(value) => value,
            Err(error) => {
                write_line(
                    &out,
                    json!({
                        "jsonrpc": "2.0",
                        "id": null,
                        "error": { "code": -32700, "message": format!("JSON 解析失败: {error}") }
                    }),
                );
                continue;
            }
        };

        let id = request.get("id").cloned().unwrap_or(Value::Null);
        let method = request
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let params = request.get("params").cloned().unwrap_or_else(|| json!({}));

        if method == "ping" {
            write_line(&out, json!({ "jsonrpc": "2.0", "id": id, "result": "pong" }));
            continue;
        }

        let state = state.clone();
        let sink = sink.clone();
        let out = out.clone();
        std::thread::spawn(move || {
            let result = dispatch::dispatch(&state, &sink, &method, params);
            let response = match result {
                Ok(value) => json!({ "jsonrpc": "2.0", "id": id, "result": value }),
                Err(message) => json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": { "code": -32000, "message": message }
                }),
            };
            write_line(&out, response);
        });
    }
}
