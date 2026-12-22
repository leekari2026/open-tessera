//! daemon 的协议级集成测试：真实 spawn 进程，走 stdin/stdout。

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{json, Value};

static SEQ: AtomicU64 = AtomicU64::new(0);

struct Daemon {
    child: Child,
    stdin: Option<std::process::ChildStdin>,
    reader: BufReader<std::process::ChildStdout>,
    next_id: u64,
    /// 这个实例独占的数据目录（`TESSERA_DATA_DIR`）。
    dir: std::path::PathBuf,
}

impl Daemon {
    fn start() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "tessera-daemon-test-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_tessera-daemon"))
            .env("TESSERA_DATA_DIR", &dir)
            // 开发机上的 RUST_LOG 不该改变被测进程的默认过滤级别。
            .env_remove("RUST_LOG")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn tessera-daemon");
        let stdin = child.stdin.take().unwrap();
        let reader = BufReader::new(child.stdout.take().unwrap());
        let mut daemon = Self {
            child,
            stdin: Some(stdin),
            reader,
            next_id: 1,
            dir,
        };
        let ready = daemon.read_json();
        assert_eq!(ready["method"], "ready", "第一行应当是 ready: {ready}");
        assert_eq!(ready["params"]["protocol"], 1);
        daemon
    }

    fn read_json(&mut self) -> Value {
        let mut line = String::new();
        self.reader.read_line(&mut line).expect("read response");
        assert!(!line.trim().is_empty(), "daemon 提前关闭了 stdout");
        serde_json::from_str(&line).unwrap_or_else(|e| panic!("非法 JSON {line:?}: {e}"))
    }

    fn call(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        let request = json!({"jsonrpc":"2.0","id":id,"method":method,"params":params});
        writeln!(self.stdin.as_mut().unwrap(), "{request}").unwrap();
        self.stdin.as_mut().unwrap().flush().unwrap();
        loop {
            let response = self.read_json();
            if response.get("id").and_then(Value::as_u64) == Some(id) {
                return response;
            }
            assert!(response.get("method").is_some(), "收到意外响应: {response}");
        }
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn rpc_smoke() {
    let mut daemon = Daemon::start();

    let pong = daemon.call("ping", json!({}));
    assert_eq!(pong["result"], "pong");

    let drivers = daemon.call("list_drivers", json!({}));
    let drivers = drivers["result"].as_array().expect("驱动列表");
    assert_eq!(drivers.len(), 6, "驱动数量");

    let demo = daemon.call("create_demo_connection", json!({}));
    let profile_id = demo["result"]["id"].as_str().expect("demo 连接 id").to_string();
    assert_eq!(demo["result"]["hasPassword"], false);

    let connected = daemon.call("connect", json!({ "profileId": profile_id }));
    let conn_id = connected["result"].as_str().expect("会话 id").to_string();
    assert!(!conn_id.is_empty());

    let disconnected = daemon.call("disconnect", json!({ "connId": conn_id }));
    assert!(disconnected["result"].is_null());

    let unknown = daemon.call("no_such_method", json!({}));
    assert_eq!(unknown["error"]["code"], -32000);
    assert!(unknown["error"]["message"]
        .as_str()
        .unwrap()
        .contains("未知方法"));
}

/// daemon 自己的日志必须落在隔离数据目录里，而且默认过滤器要放行它。
///
/// 这条断言同时守住两件事：`tessera_daemon` 没被默认过滤器漏掉，以及
/// 日志目录跟随 `TESSERA_DATA_DIR` 而不是用户的全局目录。
#[test]
fn startup_log_lands_in_the_isolated_data_dir() {
    let daemon = Daemon::start();

    let logs = std::fs::read_dir(daemon.dir.join("logs")).expect("隔离数据目录下应有 logs");
    let contents: String = logs
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("tessera.")
        })
        .map(|entry| std::fs::read_to_string(entry.path()).unwrap_or_default())
        .collect();
    assert!(
        contents.contains("tessera-daemon 启动"),
        "启动日志没有写进数据目录的日志文件：{contents:?}"
    );
}

#[test]
fn connection_file_export_and_import_roundtrip() {
    let mut daemon = Daemon::start();

    // 先建一条带密码的连接，再导出成 .tconn。
    let saved = daemon.call(
        "save_profile",
        json!({
            "input": {
                "name": "导出测试",
                "driver": "mysql",
                "host": "192.0.2.10",
                "port": 3306,
                "user": "demo_user",
                "database": "app",
                "password": "demo-pass",
                "connectionType": "test",
                "group": "公司/测试",
                "color": "#336699"
            }
        }),
    );
    let profile_id = saved["result"]["id"].as_str().expect("保存连接").to_string();

    let file = daemon.dir.join("connections.tconn");
    let exported = daemon.call(
        "export_connections",
        json!({
            "path": file.to_string_lossy(),
            "profileIds": [profile_id],
            "includePasswords": true,
            "passphrase": "file-passphrase"
        }),
    );
    assert_eq!(exported["result"], 1, "导出条数: {exported}");
    let text = std::fs::read_to_string(&file).expect("读取导出文件");
    assert!(!text.contains("demo-pass"), "导出文件不应出现明文密码");

    // 不带口令：明确要求补口令，不写入任何连接。
    let pending = daemon.call(
        "import_connections",
        json!({ "path": file.to_string_lossy(), "passphrase": null }),
    );
    assert_eq!(pending["result"]["needsPassphrase"], true);
    assert_eq!(pending["result"]["imported"].as_array().unwrap().len(), 0);

    // 带正确口令：导入成功，密码可解密，名字与 id 都重新分配。
    let imported = daemon.call(
        "import_connections",
        json!({ "path": file.to_string_lossy(), "passphrase": "file-passphrase" }),
    );
    let imported_profiles = imported["result"]["imported"].as_array().expect("导入结果");
    assert_eq!(imported_profiles.len(), 1);
    let imported = &imported_profiles[0];
    assert_eq!(imported["name"], "导出测试 (2)");
    assert_ne!(imported["id"].as_str().unwrap(), profile_id);
    assert_eq!(imported["hasPassword"], true);
    assert_eq!(imported["group"], "公司/测试");
    assert_eq!(imported["color"], "#336699");

    // 口令错误时给出明确错误。
    let wrong = daemon.call(
        "import_connections",
        json!({ "path": file.to_string_lossy(), "passphrase": "wrong" }),
    );
    assert!(wrong["error"]["message"]
        .as_str()
        .unwrap()
        .contains("口令错误"));
}

#[test]
fn malformed_json_and_eof() {
    let mut daemon = Daemon::start();
    writeln!(daemon.stdin.as_mut().unwrap(), "{{not json").unwrap();
    daemon.stdin.as_mut().unwrap().flush().unwrap();
    let response = daemon.read_json();
    assert_eq!(response["error"]["code"], -32700);

    daemon.stdin.take();
    let status = daemon.child.wait().unwrap();
    assert!(status.success(), "stdin 关闭后 daemon 应当正常退出: {status}");
}
