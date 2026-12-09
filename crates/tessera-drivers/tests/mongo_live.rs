//! MongoDB 真实实例冒烟：命令文档、游标首屏与聚合。
//!
//! 之前只测过 BSON → 结果集的转换函数，没有连过真实实例。
//! 这里把当前行为钉住：`find` 不带 `batchSize` 时只读 `firstBatch`（最多 101 条），
//! 第 9 批做分页时再改断言。

mod common;

use tessera_core::{QueryOptions, Value};

fn collection(tag: &str) -> String {
    format!(
        "tessera_live_{tag}_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    )
}

fn exec(
    conn: &mut Box<dyn tessera_core::Connection>,
    command: &str,
    max_rows: usize,
) -> tessera_core::QueryResult {
    conn.query_with(command, QueryOptions { max_rows })
        .unwrap_or_else(|error| panic!("命令失败：{error}\n{command}"))
}

fn column(result: &tessera_core::QueryResult, name: &str) -> String {
    let index = result
        .columns
        .iter()
        .position(|column| column.name == name)
        .unwrap_or_else(|| panic!("缺少列 {name}，实际 {:?}", result.columns));
    result
        .rows
        .iter()
        .filter_map(|row| row.get(index))
        .map(Value::display)
        .collect::<Vec<_>>()
        .join("|")
}

#[test]
fn find_returns_documents_and_nested_values() {
    let Some(profile) = common::mongodb("shop") else {
        return;
    };
    let Some(mut conn) = common::connect(&profile) else {
        return;
    };

    let name = collection("find");
    exec(
        &mut conn,
        &format!(
            r#"{{"insert":"{name}","documents":[
                {{"i":1,"name":"张三","meta":{{"city":"北京"}},"tags":["a","b"]}},
                {{"i":2,"name":"李四","meta":{{"city":"上海"}},"tags":[]}}
            ]}}"#
        ),
        10,
    );

    let found = exec(
        &mut conn,
        &format!(r#"{{"find":"{name}","filter":{{}},"sort":{{"i":1}}}}"#),
        100,
    );
    assert_eq!(found.rows.len(), 2, "应返回两条文档");
    assert_eq!(column(&found, "name"), "张三|李四");
    // 嵌套对象/数组按 JSON 文本显示，列取所有文档键的并集。
    assert!(column(&found, "meta").contains("北京"));
    assert!(column(&found, "tags").contains('a'));
    // _id 由服务端生成，应显示为 24 位 hex。
    let ids = column(&found, "_id");
    assert_eq!(ids.split('|').count(), 2);
    assert!(ids.split('|').all(|id| id.len() == 24), "_id 应是 24 位 hex：{ids}");

    exec(&mut conn, &format!(r#"{{"drop":"{name}"}}"#), 10);
    conn.close();
}

#[test]
fn find_follows_the_cursor_past_the_first_batch() {
    let Some(profile) = common::mongodb("shop") else {
        return;
    };
    let Some(mut conn) = common::connect(&profile) else {
        return;
    };

    let name = collection("cursor");
    let documents = (0..1000)
        .map(|i| format!(r#"{{"i":{i}}}"#))
        .collect::<Vec<_>>()
        .join(",");
    exec(
        &mut conn,
        &format!(r#"{{"insert":"{name}","documents":[{documents}]}}"#),
        10,
    );

    // 不带 batchSize 也会自动 getMore：firstBatch 默认约 101 条，
    // 剩余文档由驱动继续取，直到游标耗尽或达到 max_rows。
    let default_find = exec(
        &mut conn,
        &format!(r#"{{"find":"{name}","filter":{{}},"sort":{{"i":1}}}}"#),
        1000,
    );
    assert_eq!(default_find.rows.len(), 1000, "应自动跟完游标");
    assert!(!default_find.truncated, "全部取完时不应标记截断");

    // 达到 max_rows 时停止并标记截断。
    let capped = exec(
        &mut conn,
        &format!(r#"{{"find":"{name}","filter":{{}},"sort":{{"i":1}}}}"#),
        100,
    );
    assert_eq!(capped.rows.len(), 100, "应按 max_rows 截断");
    assert!(capped.truncated, "还有剩余文档时应标记截断");

    // 显式放大 batchSize 能拿到全部——说明驱动没有丢数据，只是没有继续取游标。
    let batched = exec(
        &mut conn,
        &format!(
            r#"{{"find":"{name}","filter":{{}},"sort":{{"i":1}},"batchSize":1000}}"#
        ),
        1000,
    );
    assert_eq!(batched.rows.len(), 1000, "batchSize 覆盖后应拿到全部文档");

    // 命令自带的 limit 优先于 max_rows。
    let limited = exec(
        &mut conn,
        &format!(r#"{{"find":"{name}","filter":{{}},"sort":{{"i":1}},"limit":10}}"#),
        1000,
    );
    assert_eq!(limited.rows.len(), 10, "limit 应限制返回行数");

    // 聚合游标同样自动 getMore。
    let aggregated = exec(
        &mut conn,
        &format!(r#"{{"aggregate":"{name}","pipeline":[{{"$match":{{}}}}],"cursor":{{}}}}"#),
        2000,
    );
    assert_eq!(aggregated.rows.len(), 1000, "聚合游标应取完全部文档");

    exec(&mut conn, &format!(r#"{{"drop":"{name}"}}"#), 10);
    conn.close();
}

#[test]
fn collection_info_reports_count_size_and_indexes() {
    let Some(profile) = common::mongodb("shop") else {
        return;
    };
    let Some(mut conn) = common::connect(&profile) else {
        return;
    };

    let name = collection("info");
    exec(
        &mut conn,
        &format!(
            r#"{{"insert":"{name}","documents":[
                {{"email":"a@example.com"}},
                {{"email":"b@example.com"}},
                {{"email":"c@example.com"}}
            ]}}"#
        ),
        10,
    );
    exec(
        &mut conn,
        &format!(
            r#"{{"createIndexes":"{name}","indexes":[
                {{"key":{{"email":1}},"name":"email_1","unique":true}}
            ]}}"#
        ),
        10,
    );

    let info = conn
        .collection_info(Some("shop"), &name)
        .expect("读取集合概要");
    assert_eq!(info.count, Some(3), "文档数应来自 count");
    assert!(
        info.size_bytes.unwrap_or(0) > 0,
        "collStats 应给出数据大小：{:?}",
        info.size_bytes
    );
    assert!(
        info.storage_bytes.unwrap_or(0) > 0,
        "collStats 应给出存储大小：{:?}",
        info.storage_bytes
    );
    let email = info
        .indexes
        .iter()
        .find(|index| index.name == "email_1")
        .unwrap_or_else(|| panic!("缺少 email_1 索引：{:?}", info.indexes));
    assert!(email.unique, "email_1 应是唯一索引");
    assert_eq!(email.columns.len(), 1);
    assert_eq!(email.columns[0].name, "email");
    assert_eq!(email.columns[0].descending, Some(false));
    // _id 的默认索引也应列出。
    assert!(
        info.indexes.iter().any(|index| index.name == "_id_"),
        "应包含默认 _id 索引：{:?}",
        info.indexes
    );

    exec(&mut conn, &format!(r#"{{"drop":"{name}"}}"#), 10);
    conn.close();
}

#[test]
fn aggregate_groups_documents() {
    let Some(profile) = common::mongodb("shop") else {
        return;
    };
    let Some(mut conn) = common::connect(&profile) else {
        return;
    };

    let name = collection("agg");
    exec(
        &mut conn,
        &format!(
            r#"{{"insert":"{name}","documents":[
                {{"status":"paid","amount":199}},
                {{"status":"paid","amount":89.5}},
                {{"status":"new","amount":50}}
            ]}}"#
        ),
        10,
    );

    let result = exec(
        &mut conn,
        &format!(
            r#"{{"aggregate":"{name}","pipeline":[{{"$group":{{"_id":"$status","n":{{"$sum":1}}}}}}],"cursor":{{}}}}"#
        ),
        100,
    );
    assert_eq!(result.rows.len(), 2, "两个状态各一行");
    assert!(column(&result, "_id").contains("paid"));
    assert!(column(&result, "n").contains('2'));

    exec(&mut conn, &format!(r#"{{"drop":"{name}"}}"#), 10);
    conn.close();
}
