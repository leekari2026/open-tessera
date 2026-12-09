//! Redis 真实实例冒烟：命令模式、结果整形与切库。
//!
//! 之前只有转换函数的单元测试，没有一条用例真正连过 Redis。
//! 这里断言的是**当前行为**（例如 `SCAN` 目前把游标与键数组各当一行），
//! 第 9 批做结果整形时再改这些断言。

mod common;

use tessera_core::{QueryOptions, Value};

fn key(tag: &str) -> String {
    format!(
        "tessera_live:{}:{}:{}",
        tag,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    )
}

fn display(result: &tessera_core::QueryResult) -> String {
    result
        .rows
        .iter()
        .flat_map(|row| row.iter())
        .map(Value::display)
        .collect::<Vec<_>>()
        .join("|")
}

#[test]
fn commands_roundtrip() {
    let Some(profile) = common::redis() else {
        return;
    };
    let Some(mut conn) = common::connect(&profile) else {
        return;
    };

    let plain = key("plain");
    let hash = key("hash");
    let zset = key("zset");

    conn.query_with(&format!("SET {} hello", plain), QueryOptions { max_rows: 10 })
        .expect("SET 应成功");
    let value = conn
        .query_with(&format!("GET {}", plain), QueryOptions { max_rows: 10 })
        .expect("GET 应成功");
    assert_eq!(value.rows.len(), 1);
    assert_eq!(value.rows[0][0].display(), "hello");

    conn.query_with(
        &format!("HSET {} title 键盘 price 199", hash),
        QueryOptions { max_rows: 10 },
    )
    .expect("HSET 应成功");
    let fields = conn
        .query_with(&format!("HGETALL {}", hash), QueryOptions { max_rows: 10 })
        .expect("HGETALL 应成功");
    assert_eq!(fields.columns.len(), 2, "HGETALL 应整形成 field/value 两列");
    assert_eq!(display(&fields), "title|键盘|price|199");

    conn.query_with(
        &format!("ZADD {} 199 user:1 89.5 user:2", zset),
        QueryOptions { max_rows: 10 },
    )
    .expect("ZADD 应成功");
    let members = conn
        .query_with(
            &format!("ZRANGE {} 0 -1 WITHSCORES", zset),
            QueryOptions { max_rows: 10 },
        )
        .expect("ZRANGE 应成功");
    assert_eq!(
        members
            .columns
            .iter()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>(),
        ["member", "score"]
    );
    let text = display(&members);
    assert!(text.contains("user:1"), "结果里应有 user:1：{text}");
    assert!(text.contains("user:2"), "结果里应有 user:2：{text}");

    conn.query_with(&format!("DEL {} {} {}", plain, hash, zset), QueryOptions { max_rows: 10 })
        .expect("清理应成功");
    conn.close();
}

#[test]
fn scan_lists_matching_keys() {
    let Some(profile) = common::redis() else {
        return;
    };
    let Some(mut conn) = common::connect(&profile) else {
        return;
    };

    let first = key("scan_a");
    let second = key("scan_b");
    for name in [&first, &second] {
        conn.query_with(&format!("SET {} 1", name), QueryOptions { max_rows: 10 })
            .expect("SET 应成功");
    }

    // 整形：一列 cursor、一列 key，每个键一行。
    let result = conn
        .query_with(
            "SCAN 0 MATCH tessera_live:scan_* COUNT 100",
            QueryOptions { max_rows: 100 },
        )
        .expect("SCAN 应成功");
    assert_eq!(
        result.columns.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
        ["cursor", "key"]
    );
    let keys: Vec<String> = result
        .rows
        .iter()
        .map(|row| row[1].display())
        .collect();
    assert!(keys.contains(&first), "SCAN 结果应包含 {first}：{keys:?}");
    assert!(keys.contains(&second), "SCAN 结果应包含 {second}：{keys:?}");

    conn.query_with(&format!("DEL {} {}", first, second), QueryOptions { max_rows: 10 })
        .expect("清理应成功");
    conn.close();
}

#[test]
fn key_list_reports_type_ttl_and_memory() {
    let Some(mut profile) = common::redis() else {
        return;
    };
    // 只扫描本用例的键，顺带验证 redis.keyPattern 会下推到 SCAN MATCH。
    profile.options.insert(
        String::from("redis.keyPattern"),
        format!("tessera_live:stats:{}:*", std::process::id()),
    );
    let Some(mut conn) = common::connect(&profile) else {
        return;
    };

    let string_key = key("stats");
    let hash_key = format!("{}_hash", key("stats"));
    conn.query_with(
        &format!("SET {} hello EX 90", string_key),
        QueryOptions { max_rows: 10 },
    )
    .expect("SET 应成功");
    conn.query_with(
        &format!("HSET {} title 键盘", hash_key),
        QueryOptions { max_rows: 10 },
    )
    .expect("HSET 应成功");

    let keys = conn.schema_in(Some("0")).expect("读取键列表");
    let names: Vec<&str> = keys.iter().map(|key| key.name.as_str()).collect();
    assert_eq!(
        names.len(),
        2,
        "redis.keyPattern 应只扫到本用例的键：{names:?}"
    );
    let string_entry = keys
        .iter()
        .find(|key| key.name == string_key)
        .expect("应包含 string 键");
    let detail = string_entry.comment.as_deref().unwrap_or("");
    assert!(detail.starts_with("string"), "类型应在详情里：{detail}");
    assert!(detail.contains("ttl "), "TTL 应在详情里：{detail}");
    let hash_entry = keys
        .iter()
        .find(|key| key.name == hash_key)
        .expect("应包含 hash 键");
    let hash_detail = hash_entry.comment.as_deref().unwrap_or("");
    assert!(hash_detail.starts_with("hash"), "类型应在详情里：{hash_detail}");
    // 没有过期时间的键不显示 ttl。
    assert!(!hash_detail.contains("ttl "), "不应虚构 TTL：{hash_detail}");
    // MEMORY USAGE 应给出正数大小。
    assert!(
        hash_detail.contains(" B") || hash_detail.contains("KB"),
        "应显示内存占用：{hash_detail}"
    );

    conn.query_with(
        &format!("DEL {} {}", string_key, hash_key),
        QueryOptions { max_rows: 10 },
    )
    .expect("清理应成功");
    conn.close();
}

#[test]
fn xrange_shapes_stream_entries_as_id_and_fields() {
    let Some(profile) = common::redis() else {
        return;
    };
    let Some(mut conn) = common::connect(&profile) else {
        return;
    };

    let name = key("stream");
    conn.query_with(
        &format!("XADD {} * event login user u1", name),
        QueryOptions { max_rows: 10 },
    )
    .expect("XADD 应成功");
    let result = conn
        .query_with(
            &format!("XRANGE {} - +", name),
            QueryOptions { max_rows: 10 },
        )
        .expect("XRANGE 应成功");
    assert_eq!(
        result
            .columns
            .iter()
            .map(|column| column.name.as_str())
            .collect::<Vec<_>>(),
        ["id", "fields"]
    );
    assert_eq!(result.rows.len(), 1);
    assert!(result.rows[0][0].display().contains('-'));
    let fields = result.rows[0][1].display();
    assert!(fields.contains("event"), "字段应在 JSON 里：{fields}");
    assert!(fields.contains("login"), "字段值应在 JSON 里：{fields}");

    conn.query_with(&format!("DEL {}", name), QueryOptions { max_rows: 10 })
        .expect("清理应成功");
    conn.close();
}

#[test]
fn switching_database_isolates_keys() {
    let Some(profile) = common::redis() else {
        return;
    };
    let Some(mut conn) = common::connect(&profile) else {
        return;
    };

    let name = key("db");
    conn.query_with(&format!("SET {} zero", name), QueryOptions { max_rows: 10 })
        .expect("SET 应成功");

    conn.use_database("1").expect("切到 DB 1");
    let other = conn
        .query_with(&format!("GET {}", name), QueryOptions { max_rows: 10 })
        .expect("GET 应成功");
    assert!(
        other.rows.is_empty(),
        "DB 1 里不应看到 DB 0 的键，实际 {:?}",
        other.rows
    );

    conn.use_database("0").expect("切回 DB 0");
    let back = conn
        .query_with(&format!("GET {}", name), QueryOptions { max_rows: 10 })
        .expect("GET 应成功");
    assert_eq!(back.rows[0][0].display(), "zero");

    conn.query_with(&format!("DEL {}", name), QueryOptions { max_rows: 10 })
        .expect("清理应成功");
    conn.close();
}

#[test]
fn multi_exec_returns_results() {
    let Some(profile) = common::redis() else {
        return;
    };
    let Some(mut conn) = common::connect(&profile) else {
        return;
    };

    let name = key("multi");
    conn.query_with("MULTI", QueryOptions { max_rows: 10 })
        .expect("MULTI 应成功");
    let queued = conn
        .query_with(&format!("SET {} tx", name), QueryOptions { max_rows: 10 })
        .expect("入队应成功");
    assert_eq!(display(&queued), "QUEUED");
    conn.query_with("EXEC", QueryOptions { max_rows: 10 })
        .expect("EXEC 应成功");

    let value = conn
        .query_with(&format!("GET {}", name), QueryOptions { max_rows: 10 })
        .expect("GET 应成功");
    assert_eq!(value.rows[0][0].display(), "tx");

    conn.query_with(&format!("DEL {}", name), QueryOptions { max_rows: 10 })
        .expect("清理应成功");
    conn.close();
}
