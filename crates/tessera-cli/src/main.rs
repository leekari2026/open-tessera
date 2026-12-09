use tessera_core::{ConnectionProfile, QueryOptions, QueryResult, Value};
use tessera_sqlparse::{split_statements, Dialect};
use std::process::ExitCode;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Format {
    Table,
    Csv,
    Json,
}

struct Options {
    driver: String,
    db: String,
    host: String,
    port: u16,
    user: String,
    password: String,
    sql: String,
    file: Option<String>,
    format: Format,
    limit: usize,
    init_demo: bool,
    profile: Option<String>,
    ssl_mode: String,
    ssl_ca: String,
    ssl_cert: String,
    ssl_key: String,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            driver: "sqlite".to_string(),
            db: String::new(),
            host: "127.0.0.1".to_string(),
            port: 0,
            user: String::new(),
            password: String::new(),
            sql: String::new(),
            file: None,
            format: Format::Table,
            limit: 0,
            init_demo: false,
            profile: None,
            ssl_mode: String::new(),
            ssl_ca: String::new(),
            ssl_cert: String::new(),
            ssl_key: String::new(),
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        usage();
        return ExitCode::from(2);
    }

    let mut options = Options::default();
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--driver" | "-d" => {
                index += 1;
                options.driver = args.get(index).cloned().unwrap_or_default();
            }
            "--db" | "-f" => {
                index += 1;
                options.db = args.get(index).cloned().unwrap_or_default();
            }
            "--host" => {
                index += 1;
                options.host = args.get(index).cloned().unwrap_or_default();
            }
            "--port" => {
                index += 1;
                options.port = args.get(index).and_then(|v| v.parse().ok()).unwrap_or(0);
            }
            "--user" | "-u" => {
                index += 1;
                options.user = args.get(index).cloned().unwrap_or_default();
            }
            "--password" | "-p" => {
                index += 1;
                options.password = args.get(index).cloned().unwrap_or_default();
            }
            "--sql" | "-q" => {
                index += 1;
                options.sql = args.get(index).cloned().unwrap_or_default();
            }
            "--file" => {
                index += 1;
                options.file = args.get(index).cloned();
            }
            "--format" => {
                index += 1;
                options.format = match args.get(index).map(String::as_str) {
                    Some("csv") => Format::Csv,
                    Some("json") => Format::Json,
                    Some("table") | None => Format::Table,
                    Some(other) => {
                        eprintln!("未知输出格式：{other}");
                        return ExitCode::from(2);
                    }
                };
            }
            "--limit" => {
                index += 1;
                options.limit = args.get(index).and_then(|v| v.parse().ok()).unwrap_or(0);
            }
            "--ssl-mode" => {
                index += 1;
                options.ssl_mode = args.get(index).cloned().unwrap_or_default();
            }
            "--ssl-ca" => {
                index += 1;
                options.ssl_ca = args.get(index).cloned().unwrap_or_default();
            }
            "--ssl-cert" => {
                index += 1;
                options.ssl_cert = args.get(index).cloned().unwrap_or_default();
            }
            "--ssl-key" => {
                index += 1;
                options.ssl_key = args.get(index).cloned().unwrap_or_default();
            }
            "--init-demo" => options.init_demo = true,
            "--profile" => {
                index += 1;
                options.profile = args.get(index).cloned();
            }
            "--help" | "-h" => {
                usage();
                return ExitCode::SUCCESS;
            }
            other => {
                if options.sql.is_empty() && !other.starts_with('-') {
                    options.sql = other.to_string();
                } else {
                    eprintln!("未知参数：{other}");
                    usage();
                    return ExitCode::from(2);
                }
            }
        }
        index += 1;
    }

    if let Some(path) = &options.file {
        match std::fs::read_to_string(path) {
            Ok(text) => options.sql = text,
            Err(err) => {
                eprintln!("读取 {path} 失败：{err}");
                return ExitCode::FAILURE;
            }
        }
    }

    if options.init_demo {
        let path = if options.db.trim().is_empty() {
            "demo.db"
        } else {
            options.db.as_str()
        };
        match tessera_drivers::sqlite::create_demo_database(std::path::Path::new(path)) {
            Ok(()) => eprintln!("已创建示例数据库：{path}"),
            Err(err) => {
                eprintln!("创建示例数据库失败：{err}");
                return ExitCode::FAILURE;
            }
        }
        if options.sql.trim().is_empty() {
            return ExitCode::SUCCESS;
        }
    }

    if options.sql.trim().is_empty() {
        usage();
        return ExitCode::from(2);
    }
    if options.profile.is_none()
        && options.driver == "sqlite"
        && options.db.trim().is_empty()
    {
        eprintln!("SQLite 需要 --db <文件路径>");
        return ExitCode::from(2);
    }

    let profile = if let Some(name) = &options.profile {
        let store = tessera_core::ProfileStore::load();
        let Some(found) = store
            .profiles()
            .iter()
            .find(|profile| profile.name.eq_ignore_ascii_case(name))
        else {
            eprintln!("没有名为「{name}」的连接。可用连接：");
            for profile in store.profiles() {
                eprintln!("  {} ({})", profile.name, profile.driver);
            }
            return ExitCode::FAILURE;
        };
        found.clone()
    } else {
        let mut profile = ConnectionProfile::new(&options.driver, "cli");
        profile.host = options.host.clone();
        if options.port > 0 {
            profile.port = options.port;
        }
        profile.user = options.user.clone();
        profile.set_password(&options.password);
        profile.database = options.db.clone();
        profile.ssl_mode = options.ssl_mode.clone();
        profile.ssl_ca = options.ssl_ca.clone();
        profile.ssl_cert = options.ssl_cert.clone();
        profile.ssl_key = options.ssl_key.clone();
        profile
    };

    let registry = tessera_drivers::default_registry();
    let mut connection = match registry.connect(&profile) {
        Ok(conn) => conn,
        Err(err) => {
            eprintln!("连接失败：{err}");
            return ExitCode::FAILURE;
        }
    };

    let statements = split_statements(&options.sql, Dialect::from_driver(&options.driver));
    if statements.is_empty() {
        eprintln!("没有可执行的语句");
        return ExitCode::FAILURE;
    }

    let mut results: Vec<QueryResult> = Vec::new();
    let mut affected_total = 0u64;
    for statement in statements {
        // 0 表示不限制：交给驱动/结果存储自己的上限。
        let max_rows = if options.limit > 0 {
            options.limit
        } else {
            usize::MAX
        };
        match connection.query_with(&statement.sql, QueryOptions { max_rows }) {
            Ok(result) => {
                if result.columns.is_empty() {
                    affected_total += result.affected_rows.unwrap_or(0);
                    eprintln!(
                        "OK：影响 {} 行（{} ms）",
                        result.affected_rows.unwrap_or(0),
                        result.elapsed_ms
                    );
                } else {
                    results.push(result);
                }
            }
            Err(err) => {
                eprintln!("第 {} 行执行失败：{err}", statement.start_line);
                return ExitCode::FAILURE;
            }
        }
    }

    match options.format {
        Format::Table => {
            for (index, result) in results.iter().enumerate() {
                if index > 0 {
                    println!();
                }
                print_table(result);
            }
        }
        Format::Csv => {
            if let Some(result) = results.last() {
                print_csv(result);
            }
        }
        Format::Json => {
            if let Some(result) = results.last() {
                print_json(result);
            }
        }
    }

    if results.len() > 1 && options.format != Format::Table {
        eprintln!("（共 {} 个结果集，仅输出最后一个）", results.len());
    }
    if affected_total > 0 && options.format == Format::Table {
        eprintln!("总计影响 {affected_total} 行");
    }
    ExitCode::SUCCESS
}

fn print_table(result: &QueryResult) {
    let headers: Vec<String> = result.columns.iter().map(|c| c.name.clone()).collect();
    let body: Vec<Vec<String>> = result
        .rows
        .iter()
        .map(|row| row.iter().map(export_cell).collect())
        .collect();
    let mut widths: Vec<usize> = headers.iter().map(|h| visual_width(h)).collect();
    for row in &body {
        for (index, cell) in row.iter().enumerate() {
            if index < widths.len() {
                widths[index] = widths[index].max(visual_width(cell).min(48));
            }
        }
    }

    println!(
        "{}",
        headers
            .iter()
            .enumerate()
            .map(|(i, h)| pad(h, widths[i]))
            .collect::<Vec<_>>()
            .join(" | ")
    );
    println!(
        "{}",
        widths
            .iter()
            .map(|w| "-".repeat(*w))
            .collect::<Vec<_>>()
            .join("-+-")
    );
    for row in &body {
        println!(
            "{}",
            row.iter()
                .enumerate()
                .map(|(i, cell)| pad(cell, widths.get(i).copied().unwrap_or(0)))
                .collect::<Vec<_>>()
                .join(" | ")
        );
    }
    println!(
        "\n{} 行（{} ms）{}",
        result.rows.len(),
        result.elapsed_ms,
        if result.truncated { "，已截断" } else { "" }
    );
}

fn print_csv(result: &QueryResult) {
    println!(
        "{}",
        result
            .columns
            .iter()
            .map(|c| csv_escape(&c.name))
            .collect::<Vec<_>>()
            .join(",")
    );
    for row in &result.rows {
        println!(
            "{}",
            row.iter()
                .map(|v| csv_escape(&export_cell(v)))
                .collect::<Vec<_>>()
                .join(",")
        );
    }
}

fn print_json(result: &QueryResult) {
    let columns: Vec<String> = result.columns.iter().map(|c| c.name.clone()).collect();
    let mut rows = Vec::with_capacity(result.rows.len());
    for row in &result.rows {
        let mut object = serde_json::Map::new();
        for (index, cell) in row.iter().enumerate() {
            let key = columns
                .get(index)
                .cloned()
                .unwrap_or_else(|| format!("column_{index}"));
            object.insert(key, value_to_json(cell));
        }
        rows.push(serde_json::Value::Object(object));
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&rows).unwrap_or_else(|_| String::from("[]"))
    );
}

fn export_cell(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::Blob(bytes) => hex(bytes),
        other => other.display(),
    }
}

fn value_to_json(value: &Value) -> serde_json::Value {
    match value {
        Value::Null => serde_json::Value::Null,
        Value::Integer(i) => serde_json::Value::from(*i),
        Value::Real(f) => serde_json::Value::from(*f),
        Value::Text(t) => serde_json::Value::from(t.clone()),
        Value::Blob(bytes) => serde_json::Value::from(hex(bytes)),
    }
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn csv_escape(text: &str) -> String {
    if text.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.to_string()
    }
}

/// 粗略的显示宽度：CJK 字符按 2 列计算，保证中文表格对齐。
fn visual_width(text: &str) -> usize {
    text.chars()
        .map(|ch| {
            let code = ch as u32;
            let wide = matches!(code,
                0x1100..=0x115F | 0x2E80..=0xA4CF | 0xAC00..=0xD7A3 |
                0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFF60 |
                0xFFE0..=0xFFE6 | 0x20000..=0x3FFFD);
            if wide {
                2
            } else {
                1
            }
        })
        .sum::<usize>()
        .min(48)
}

fn pad(text: &str, width: usize) -> String {
    let mut out = String::new();
    let mut used = 0usize;
    for ch in text.chars() {
        let w = visual_width(&ch.to_string());
        if used + w > width {
            break;
        }
        out.push(ch);
        used += w;
    }
    if used < width {
        out.push_str(&" ".repeat(width - used));
    }
    out
}

fn usage() {
    eprintln!(
        "Tessera CLI {}\n\
         用法：\n\
           tessera-cli --driver sqlite --db <文件> --sql \"SELECT ...\" [--format table|csv|json] [--limit N]\n\
           tessera-cli --driver sqlite --db <文件> --file query.sql --format csv\n\
           tessera-cli --driver mysql --host 127.0.0.1 --port 3306 --user root --password *** --db test --sql \"...\"\n\
           tessera-cli --driver postgres --host 127.0.0.1 --port 5432 --user postgres --password *** --db postgres --sql \"...\"\n\
           tessera-cli --init-demo [--db demo.db] [--sql \"...\"]\n\
         选项：\n\
           --format   table（默认）| csv | json；csv/json 输出最后一个结果集\n\
           --limit    仅显示/导出前 N 行（0 表示不限制）\n\
           --ssl-mode disable（默认）| preferred | require | verify_ca | verify_identity\n\
           --ssl-ca / --ssl-cert / --ssl-key  证书路径（MySQL / PostgreSQL）",
        env!("CARGO_PKG_VERSION")
    );
}