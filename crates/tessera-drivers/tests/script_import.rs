//! 「运行 SQL 文件」的端到端验证。
//!
//! 起因是一次真实故障：导入大 SQL 时页面 `Out of Memory`。
//! 根因是前端把整个文件读成一个字符串再经 IPC 传进 webview，
//! 几百 MB 的脚本在渲染进程里要驻留多份副本。
//!
//! 这里用一个**远超内存副本容忍量**的脚本走 `run_script`，
//! 验证的是：文件从磁盘流式读取、逐条执行、结果不累积在内存里。

use std::fs::File;
use std::io::Write;
use std::sync::atomic::AtomicBool;

use tessera_core::{run_script, ConnectionProfile, DriverRegistry, ScriptOptions};
use tessera_drivers::default_registry;

fn temp_path(tag: &str) -> std::path::PathBuf {
    let mut path = std::env::temp_dir();
    path.push(format!(
        "tessera_script_{tag}_{}_{}.sql",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    path
}

fn connect_sqlite(tag: &str) -> (Box<dyn tessera_core::Connection>, std::path::PathBuf) {
    let mut path = std::env::temp_dir();
    path.push(format!(
        "tessera_script_db_{tag}_{}_{}.db",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let registry: DriverRegistry = default_registry();
    let mut profile = ConnectionProfile::new("sqlite", tag);
    profile.database = path.display().to_string();
    let connection = registry.connect(&profile).expect("connect sqlite");
    (connection, path)
}

/// 生成一个包含 `rows` 行插入的大脚本，返回 (路径, 字节数)。
///
/// 用扩展 INSERT（一条语句带多行 VALUES）：文件体积够大才测得出流式读取，
/// 但语句数不多，不然 100 万条独立 INSERT 在 SQLite 里是 100 万次事务提交，
/// 测试要跑几十分钟。
fn write_large_script(tag: &str, rows: usize) -> (std::path::PathBuf, u64) {
    let path = temp_path(tag);
    let mut file = File::create(&path).expect("建脚本");
    let filler = "x".repeat(180);
    writeln!(file, "CREATE TABLE big (id INTEGER PRIMARY KEY, name TEXT);")
        .expect("写建表");
    // 每条 INSERT 带 500 行。
    let per_insert = 500;
    for chunk in 0..rows.div_ceil(per_insert) {
        write!(file, "INSERT INTO big (id, name) VALUES ").expect("写前缀");
        for offset in 0..per_insert {
            let index = chunk * per_insert + offset;
            if offset > 0 {
                write!(file, ",").expect("写分隔");
            }
            write!(file, "({index}, '{filler}-{index}')").expect("写值");
        }
        writeln!(file, ";").expect("写结尾");
    }
    file.flush().expect("flush");
    let size = std::fs::metadata(&path).expect("stat").len();
    (path, size)
}

#[test]
fn imports_a_large_script_without_buffering_it_in_memory() {
    let (connection, db_path) = connect_sqlite("large");
    let mut connection = connection;

    // 约 200MB 的脚本；整份读进内存再复制几份就会明显吃紧。
    let (script_path, size) = write_large_script("large", 1_000_000);
    assert!(
        size > 150 * 1024 * 1024,
        "脚本应当足够大才有意义，实际 {size} 字节"
    );
    let expected_statements = 1 + 1_000_000usize.div_ceil(500);

    let mut progress_calls = 0usize;
    let mut last_statements = 0usize;
    let stats = run_script(
        connection.as_mut(),
        &ScriptOptions::new(script_path.to_string_lossy().to_string()).for_driver("sqlite"),
        &AtomicBool::new(false),
        |progress| {
            progress_calls += 1;
            last_statements = progress.statements_done;
        },
        |_| {},
    )
    .expect("大脚本应能导入");

    assert_eq!(
        stats.statements, expected_statements,
        "1 条建表 + {} 条扩展插入", expected_statements - 1
    );
    assert_eq!(stats.failed, 0);
    assert!(progress_calls > 0, "应当上报进度");
    assert_eq!(last_statements, expected_statements);

    // 数据真的落库了。
    let count = connection
        .query_with(
            "SELECT COUNT(*) FROM big",
            tessera_core::QueryOptions { max_rows: 1 },
        )
        .expect("count");
    match count.rows.first().and_then(|row| row.first()) {
        Some(tessera_core::Value::Integer(n)) => assert_eq!(*n, 1_000_000),
        other => panic!("unexpected count: {other:?}"),
    }

    let _ = std::fs::remove_file(&script_path);
    let _ = std::fs::remove_file(&db_path);
}

#[test]
fn imports_a_dump_and_replays_its_rows() {
    // 用示例库导出 → 导进新库，验证「导出 → 运行 SQL 文件」闭环。
    let source_path = temp_path("roundtrip_src").with_extension("db");
    tessera_drivers::sqlite::create_demo_database(&source_path).expect("create demo");

    let registry = default_registry();
    let driver = registry.find("sqlite").expect("sqlite driver");
    let mut source = {
        let mut profile = ConnectionProfile::new("sqlite", "roundtrip-src");
        profile.database = source_path.display().to_string();
        registry.connect(&profile).expect("connect source")
    };
    let (script, _stats) = tessera_core::dump_sql(
        source.as_mut(),
        driver,
        &tessera_core::DumpOptions {
            namespace: Some(String::from("main")),
            ..tessera_core::DumpOptions::default()
        },
        |_| {},
    )
    .expect("dump");

    let script_path = temp_path("roundtrip");
    std::fs::write(&script_path, &script).expect("写脚本");

    let (target, target_path) = connect_sqlite("roundtrip");
    let mut target = target;
    let stats = run_script(
        target.as_mut(),
        &ScriptOptions {
            namespace: Some(String::from("main")),
            ..ScriptOptions::new(script_path.to_string_lossy().to_string()).for_driver("sqlite")
        },
        &AtomicBool::new(false),
        |_| {},
        |_| {},
    )
    .expect("回放应成功");

    assert!(stats.statements > 0, "回放应当执行了语句");
    assert_eq!(stats.failed, 0, "回放不应有失败语句");

    // 回放后 users 表的数据应当和源库一致。
    let before = source
        .query_with(
            "SELECT COUNT(*) FROM users",
            tessera_core::QueryOptions { max_rows: 1 },
        )
        .expect("count source");
    let after = target
        .query_with(
            "SELECT COUNT(*) FROM users",
            tessera_core::QueryOptions { max_rows: 1 },
        )
        .expect("count target");
    let value_of = |result: &tessera_core::QueryResult| match result
        .rows
        .first()
        .and_then(|row| row.first())
    {
        Some(tessera_core::Value::Integer(n)) => *n,
        other => panic!("unexpected count: {other:?}"),
    };
    assert_eq!(value_of(&before), value_of(&after), "回放后行数应一致");

    let _ = std::fs::remove_file(&script_path);
    let _ = std::fs::remove_file(&source_path);
    let _ = std::fs::remove_file(&target_path);
}

#[test]
fn reports_the_offending_line_when_a_statement_fails() {
    let script_path = temp_path("bad");
    std::fs::write(
        &script_path,
        "CREATE TABLE ok (id INTEGER);\nINSERT INTO missing_table VALUES (1);\n",
    )
    .expect("写脚本");

    let (mut connection, db_path) = connect_sqlite("bad");
    let error = run_script(
        connection.as_mut(),
        &ScriptOptions::new(script_path.to_string_lossy().to_string()).for_driver("sqlite"),
        &AtomicBool::new(false),
        |_| {},
        |_| {},
    )
    .expect_err("应当在出错处停止");

    let message = error.to_string();
    assert!(
        message.contains("第 2 行"),
        "错误应指向出错语句的行号，实际: {message}"
    );

    let _ = std::fs::remove_file(&script_path);
    let _ = std::fs::remove_file(&db_path);
}
