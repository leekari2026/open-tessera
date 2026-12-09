//! 端到端：真发一次 HTTP 请求，验证流式解析与回复拆分。
//!
//! 用本地 mock 服务而不是真端点：CI 里没有 Key，也不该产生费用。
//! 设 `TESSERA_AI_TEST_URL` 可以指向任何 OpenAI 兼容端点做联调。

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use tessera_ai::{
    parse_reply, stream_chat, stream_chat_with, CancelToken, ChatMessage, ClientConfig,
    RetryPolicy, StreamSink,
};

/// 起一个只回一次请求的假服务，返回 (地址, 收到的请求体)。
fn spawn_mock() -> (String, mpsc::Receiver<String>) {
    let deltas = ["```sql\n", "SELECT id FROM users;\n", "```"]
        .map(|chunk| serde_json::json!({ "content": chunk }))
        .to_vec();
    spawn_mock_with(deltas)
}

/// 同 [`spawn_mock`]，但由调用方指定流里每个 `delta` 的内容。
fn spawn_mock_with(deltas: Vec<serde_json::Value>) -> (String, mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr");
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let Ok((stream, _)) = listener.accept() else {
            return;
        };
        let mut reader = BufReader::new(stream.try_clone().expect("clone"));
        let mut content_length = 0usize;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                return;
            }
            let trimmed = line.trim_end();
            if trimmed.is_empty() {
                break;
            }
            if let Some(value) = trimmed
                .to_ascii_lowercase()
                .strip_prefix("content-length:")
            {
                content_length = value.trim().parse().unwrap_or(0);
            }
        }
        let mut body = vec![0u8; content_length];
        std::io::Read::read_exact(&mut reader, &mut body).ok();
        let _ = tx.send(String::from_utf8_lossy(&body).to_string());

        let mut out = stream;
        out.write_all(
            b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
        )
        .ok();
        for delta in deltas {
            let payload = serde_json::json!({
                "choices": [{ "delta": delta, "finish_reason": null }]
            });
            out.write_all(format!("data: {payload}\n\n").as_bytes()).ok();
            out.flush().ok();
        }
        out.write_all(b"data: [DONE]\n\n").ok();
        out.flush().ok();
    });
    (format!("http://{addr}/v1"), rx)
}

struct Collector {
    text: String,
}

impl StreamSink for Collector {
    fn on_delta(&mut self, text: &str) -> bool {
        self.text.push_str(text);
        true
    }
}

#[test]
fn streams_deltas_and_parses_sql_block() {
    let (base_url, requests) = spawn_mock();
    let config = ClientConfig {
        base_url,
        model: String::from("test-model"),
        api_key: String::from("test-key"),
        timeout: Duration::from_secs(10),
        temperature: 0.0,
    };
    let messages = vec![
        ChatMessage::system("system prompt"),
        ChatMessage::user("查所有用户"),
    ];
    let mut sink = Collector {
        text: String::new(),
    };
    let full = stream_chat(
        &config,
        &messages,
        None,
        &mut sink,
        &CancelToken::new(),
    )
    .expect("stream should succeed");

    assert_eq!(full.content, sink.text, "回调收到的增量应与返回值一致");
    assert!(full.tool_calls.is_empty());
    assert!(full.content.contains("SELECT id FROM users;"));

    let parsed = parse_reply(&full.content);
    assert_eq!(parsed.sql, "SELECT id FROM users;");

    // 请求体确实按 OpenAI 协议发出去了。
    let body = requests.recv_timeout(Duration::from_secs(5)).expect("request");
    let value: serde_json::Value = serde_json::from_str(&body).expect("json body");
    assert_eq!(value["model"], "test-model");
    assert_eq!(value["stream"], true);
    assert_eq!(value["messages"][0]["role"], "system");
    assert_eq!(value["messages"][1]["content"], "查所有用户");
    assert!(value.get("tools").is_none(), "不声明工具时不带 tools 字段");
}

/// 流里的工具调用分片应被拼成完整调用，请求里带上工具声明。
#[test]
fn streams_tool_calls_from_the_wire() {
    let (base_url, requests) = spawn_mock_with(vec![
        serde_json::json!({ "content": "先看一下表。" }),
        serde_json::json!({ "tool_calls": [{ "index": 0, "id": "call_9", "type": "function",
            "function": { "name": "describe_table", "arguments": "" } }] }),
        serde_json::json!({ "tool_calls": [{ "index": 0, "function": { "arguments": "{\"table\":" } }] }),
        serde_json::json!({ "tool_calls": [{ "index": 0, "function": { "arguments": " \"orders\"}" } }] }),
        serde_json::json!({ "tool_calls": [{ "index": 1, "id": "call_10", "type": "function",
            "function": { "name": "run_query", "arguments": "{\"sql\": \"SELECT 1\"}" } }] }),
    ]);
    let config = ClientConfig {
        base_url,
        model: String::from("test-model"),
        api_key: String::from("test-key"),
        timeout: Duration::from_secs(10),
        temperature: 0.0,
    };
    let messages = vec![ChatMessage::user("订单表有哪些列？")];
    let tools = tessera_ai::tool_specs();
    let mut sink = Collector {
        text: String::new(),
    };
    let full = stream_chat(&config, &messages, Some(&tools), &mut sink, &CancelToken::new())
        .expect("stream should succeed");

    assert_eq!(full.content, "先看一下表。");
    assert_eq!(sink.text, full.content);
    assert_eq!(full.tool_calls.len(), 2);
    assert_eq!(full.tool_calls[0].id, "call_9");
    assert_eq!(full.tool_calls[0].function.name, "describe_table");
    assert_eq!(
        full.tool_calls[0].function.arguments,
        r#"{"table": "orders"}"#
    );
    assert_eq!(full.tool_calls[1].function.arguments, r#"{"sql": "SELECT 1"}"#);

    let body = requests.recv_timeout(Duration::from_secs(5)).expect("request");
    let value: serde_json::Value = serde_json::from_str(&body).expect("json body");
    let names: Vec<&str> = value["tools"]
        .as_array()
        .expect("tools array")
        .iter()
        .map(|tool| tool["function"]["name"].as_str().unwrap_or(""))
        .collect();
    assert_eq!(names, vec!["list_tables", "describe_table", "run_query"]);
    assert_eq!(value["tools"][0]["type"], "function");
}

#[test]
fn transport_error_is_readable() {
    // 未监听的端口：应立即失败并给出可读原因，而不是 panic。
    let config = ClientConfig {
        base_url: String::from("http://127.0.0.1:1/v1"),
        model: String::from("m"),
        api_key: String::from("k"),
        timeout: Duration::from_secs(2),
        temperature: 0.0,
    };
    let mut sink = Collector {
        text: String::new(),
    };
    // 这里只验证错误文案，不需要重试，避免测试白等退避时间。
    let error = stream_chat_with(
        &config,
        &[],
        None,
        &mut sink,
        &CancelToken::new(),
        RetryPolicy::none(),
    )
    .unwrap_err();
    let message = error.to_string();
    assert!(
        message.contains("无法连接 AI 服务"),
        "错误文案应可读，实际：{message}"
    );
}

// ---- 自动重试 ----

/// 假服务按脚本依次回答；脚本用完就停，不会留下永远阻塞的线程。
enum Reply {
    Status(u16, &'static str),
    Stream {
        chunks: Vec<serde_json::Value>,
        /// 是否发送 `[DONE]`；false 模拟连接在回答中途断开。
        finish: bool,
    },
}

fn spawn_sequence(script: Vec<Reply>) -> (String, mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr");
    listener.set_nonblocking(true).expect("nonblocking");
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for reply in script {
            // 客户端不重试时不会再有连接：最多等 5 秒就收工。
            let deadline = Instant::now() + Duration::from_secs(5);
            let stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        if Instant::now() >= deadline {
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => return,
                }
            };
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut content_length = 0usize;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 {
                    break;
                }
                let trimmed = line.trim_end();
                if trimmed.is_empty() {
                    break;
                }
                if let Some(value) = trimmed
                    .to_ascii_lowercase()
                    .strip_prefix("content-length:")
                {
                    content_length = value.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0u8; content_length];
            std::io::Read::read_exact(&mut reader, &mut body).ok();
            let _ = tx.send(String::from_utf8_lossy(&body).to_string());

            let mut out = stream;
            match reply {
                Reply::Status(code, body) => {
                    out.write_all(
                        format!(
                            "HTTP/1.1 {code} Error\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        )
                        .as_bytes(),
                    )
                    .ok();
                }
                Reply::Stream { chunks, finish } => {
                    out.write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
                    )
                    .ok();
                    for chunk in chunks {
                        let payload = serde_json::json!({
                            "choices": [{ "delta": chunk, "finish_reason": null }]
                        });
                        out.write_all(format!("data: {payload}\n\n").as_bytes()).ok();
                        out.flush().ok();
                    }
                    if finish {
                        out.write_all(b"data: [DONE]\n\n").ok();
                    }
                }
            }
            out.flush().ok();
        }
    });
    (format!("http://{addr}/v1"), rx)
}

/// 记录增量并模拟界面：重试时把上一次推送的文本撤回。
#[derive(Default)]
struct RetryRecorder {
    text: String,
    /// (即将开始的尝试, 最多尝试, 撤回的文本, 原因)
    retries: Vec<(u32, u32, String, String)>,
}

impl StreamSink for RetryRecorder {
    fn on_delta(&mut self, text: &str) -> bool {
        self.text.push_str(text);
        true
    }

    fn on_retry(
        &mut self,
        attempt: u32,
        max_attempts: u32,
        _delay: Duration,
        reason: &str,
        discarded: &str,
    ) -> bool {
        self.text.truncate(self.text.len() - discarded.len());
        self.retries
            .push((attempt, max_attempts, discarded.to_string(), reason.to_string()));
        true
    }
}

fn config(base_url: String) -> ClientConfig {
    ClientConfig {
        base_url,
        model: String::from("m"),
        api_key: String::from("k"),
        timeout: Duration::from_secs(10),
        temperature: 0.0,
    }
}

fn fast_retry() -> RetryPolicy {
    RetryPolicy {
        max_attempts: 2,
        base_delay: Duration::from_millis(5),
        max_delay: Duration::from_millis(5),
    }
}

#[test]
fn temporary_http_errors_are_retried() {
    let (base_url, requests) = spawn_sequence(vec![
        Reply::Status(500, r#"{"error":{"message":"upstream exploded"}}"#),
        Reply::Stream {
            chunks: vec![serde_json::json!({ "content": "这次好了" })],
            finish: true,
        },
    ]);
    let mut sink = RetryRecorder::default();
    let output = stream_chat_with(
        &config(base_url),
        &[ChatMessage::user("hi")],
        None,
        &mut sink,
        &CancelToken::new(),
        fast_retry(),
    )
    .expect("第二次尝试应成功");

    assert_eq!(output.content, "这次好了");
    assert_eq!(sink.text, "这次好了");
    assert_eq!(sink.retries.len(), 1);
    assert_eq!(sink.retries[0].0, 2, "重试的是第 2 次尝试");
    assert_eq!(sink.retries[0].1, 2);
    assert!(sink.retries[0].3.contains("500"), "{}", sink.retries[0].3);
    // 两次请求都发出去了。
    assert!(requests.recv_timeout(Duration::from_secs(2)).is_ok());
    assert!(requests.recv_timeout(Duration::from_secs(2)).is_ok());
}

#[test]
fn a_cut_stream_is_retried_and_the_half_answer_is_withdrawn() {
    let (base_url, _requests) = spawn_sequence(vec![
        Reply::Stream {
            chunks: vec![serde_json::json!({ "content": "半截的答" })],
            // 没发 [DONE]：连接中途断开。
            finish: false,
        },
        Reply::Stream {
            chunks: vec![serde_json::json!({ "content": "完整的回答" })],
            finish: true,
        },
    ]);
    let mut sink = RetryRecorder::default();
    let output = stream_chat_with(
        &config(base_url),
        &[ChatMessage::user("hi")],
        None,
        &mut sink,
        &CancelToken::new(),
        fast_retry(),
    )
    .expect("重试后应成功");

    assert_eq!(output.content, "完整的回答");
    assert_eq!(sink.text, "完整的回答", "界面里不能留下两份回答");
    assert_eq!(sink.retries.len(), 1);
    assert_eq!(sink.retries[0].2, "半截的答");
    assert!(sink.retries[0].3.contains("意外中断"), "{}", sink.retries[0].3);
}

#[test]
fn authentication_errors_are_not_retried() {
    let (base_url, requests) = spawn_sequence(vec![
        Reply::Status(401, r#"{"error":{"message":"bad key"}}"#),
        Reply::Status(401, r#"{"error":{"message":"bad key"}}"#),
    ]);
    let mut sink = RetryRecorder::default();
    let error = stream_chat(
        &config(base_url),
        &[ChatMessage::user("hi")],
        None,
        &mut sink,
        &CancelToken::new(),
    )
    .unwrap_err();
    assert!(error.to_string().contains("401"), "{error}");
    assert!(sink.retries.is_empty(), "认证失败不该重试");
    assert!(requests.recv_timeout(Duration::from_secs(2)).is_ok());
    assert!(
        requests.recv_timeout(Duration::from_millis(100)).is_err(),
        "只应发出一次请求"
    );
}
