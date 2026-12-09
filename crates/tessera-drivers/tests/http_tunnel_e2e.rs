//! HTTP 隧道端到端测试：真的去 POST 服务端的 `ntunnel_mysql.php`。
//!
//! 依赖：
//!   - Docker 里的 `tessera-mysql`（13306，root/tessera，库 shop）
//!   - 一个能跑 `ntunnel_mysql.php` 的 PHP 服务，地址由 `REA_HTTP_TUNNEL_URL` 指定
//!
//! 运行：
//!   REA_HTTP_TUNNEL_URL=http://127.0.0.1:18080/ntunnel_mysql.php \
//!     cargo test -p tessera-drivers --test http_tunnel_e2e -- --nocapture

use tessera_core::{ConnectionProfile, QueryOptions, Value};

fn tunnel_url() -> Option<String> {
    std::env::var("REA_HTTP_TUNNEL_URL").ok()
}

fn profile(url: &str) -> ConnectionProfile {
    let mut profile = ConnectionProfile::new("mysql", "tunnel-e2e");
    // 隧道脚本自己连数据库；这里的 host 是 PHP 侧看到的地址。
    profile.host = std::env::var("HTTP_TUNNEL_DB_HOST").unwrap_or_else(|_| String::from("tessera-mysql"));
    profile.port = 3306;
    profile.user = String::from("root");
    profile.set_password("tessera");
    profile.database = String::from("shop");
    profile.use_http = true;
    profile.http_url = url.to_string();
    profile
}

#[test]
fn http_tunnel_runs_queries_through_php() {
    let Some(url) = tunnel_url() else {
        eprintln!("skip: set REA_HTTP_TUNNEL_URL to run");
        return;
    };
    let registry = tessera_drivers::default_registry();
    let mut connection = registry.connect(&profile(&url)).expect("connect via tunnel");

    // handshake 的版本来自 actn=C。
    let version = connection.server_version().expect("server version");
    eprintln!("tunnel server version: {version}");
    assert!(!version.is_empty());

    let result = connection
        .query_with("SELECT id, name, age FROM users ORDER BY id", QueryOptions { max_rows: 100 })
        .expect("select via tunnel");
    assert_eq!(result.columns.len(), 3);
    assert_eq!(result.columns[1].name, "name");
    assert!(result.rows.len() >= 2);
    assert_eq!(result.rows[0][1], Value::Text(String::from("张三")));
    // MySQL 文本协议下整数是字节，按列类型还原。
    assert_eq!(result.rows[0][2], Value::Integer(42));

    // NULL 用 0xFF 单字节表示，必须和空串区分开。
    let nulls = connection
        .query_with("SELECT note FROM users ORDER BY id", QueryOptions { max_rows: 100 })
        .expect("select nulls");
    assert_eq!(nulls.rows[0][0], Value::Null);
    assert_eq!(nulls.rows[1][0], Value::Text(String::from("hello")));

    // 结构浏览走同一条隧道。
    let tables = connection.schema_in(Some("shop")).expect("schema");
    assert!(tables.iter().any(|table| table.name == "users"));
    let columns = connection.columns_in(Some("shop"), "users").expect("columns");
    let name = columns
        .iter()
        .find(|column| column.name == "name")
        .expect("name column");
    assert_eq!(name.type_name.as_deref(), Some("varchar(50)"));
    assert!(name.not_null);
    assert_eq!(name.comment.as_deref(), Some("姓名"));

    let namespaces = connection.namespaces().expect("namespaces");
    assert!(namespaces.iter().any(|name| name == "shop"));

    let ddl = connection.table_ddl(Some("shop"), "users").expect("ddl");
    assert!(ddl.contains("CREATE TABLE"));

    // 写入：没有结果集时按 affected_rows 回报。
    // 注意 mysqli_affected_rows 统计的是「实际变更」行数，所以这里必须真的改值。
    let created = connection
        .query_with(
            "CREATE TEMPORARY TABLE tunnel_probe (id INT)",
            QueryOptions { max_rows: 10 },
        )
        .expect("create temp table");
    assert!(created.columns.is_empty());
    let updated = connection
        .query_with(
            "UPDATE users SET age = 43 WHERE name = '张三'",
            QueryOptions { max_rows: 10 },
        )
        .expect("update");
    eprintln!("tunnel affected rows: {:?}", updated.affected_rows);
    assert_eq!(updated.affected_rows, Some(1));
    connection
        .query_with(
            "UPDATE users SET age = 42 WHERE name = '张三'",
            QueryOptions { max_rows: 10 },
        )
        .expect("restore");

    connection.close();
}

#[test]
fn http_tunnel_reports_sql_errors() {
    let Some(url) = tunnel_url() else {
        eprintln!("skip: set REA_HTTP_TUNNEL_URL to run");
        return;
    };
    let registry = tessera_drivers::default_registry();
    let mut connection = registry.connect(&profile(&url)).expect("connect via tunnel");
    let error = connection
        .query_with("SELECT * FROM no_such_table", QueryOptions { max_rows: 10 })
        .expect_err("query should fail");
    let message = error.to_string();
    eprintln!("tunnel sql error: {message}");
    assert!(message.contains("no_such_table"), "unexpected: {message}");
}

#[test]
fn http_tunnel_rejects_bad_url() {
    let registry = tessera_drivers::default_registry();
    let mut profile = profile("ftp://example.com/ntunnel_mysql.php");
    profile.use_ssh = false;
    let error = registry
        .connect(&profile)
        .err()
        .expect("bad scheme must fail");
    assert!(error.to_string().contains("http://"));
}

#[test]
fn http_and_ssh_are_mutually_exclusive() {
    let registry = tessera_drivers::default_registry();
    let mut profile = profile("http://127.0.0.1:18080/ntunnel_mysql.php");
    profile.use_ssh = true;
    let error = registry.connect(&profile).err().expect("must reject");
    assert!(error.to_string().contains("SSH"));
}