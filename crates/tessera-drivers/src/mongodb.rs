//! MongoDB 驱动（命令模式）。
//!
//! 不做 shell 语法解析：查询框输入一个 JSON 命令文档，等价于
//! `db.runCommand({...})`。例如：
//! `{"find":"users","filter":{"city":"北京"},"limit":20}`
//! `{"count":"users"}`
//! `{"ping":1}`
//!
//! 结果取 `cursor.firstBatch`（最多 101 条），或把命令返回文档作为一行。

use mongodb::bson::{doc, Bson, Document};
use mongodb::Client;
use tessera_core::{
    AuthOption, CollectionInfo, Column, ColumnInfo, Connection, ConnectionForm, ConnectionProfile,
    Driver, FormField, FormFieldKey, QueryOptions, QueryResult, Result, SchemaCapabilities,
    TableInfo, TableKind, TesseraError, Value,
};
use std::time::Instant;

pub struct MongoDriver;

impl Driver for MongoDriver {
    fn name(&self) -> &'static str {
        "mongodb"
    }

    fn display_name(&self) -> &'static str {
        "MongoDB"
    }

    fn default_port(&self) -> u16 {
        27017
    }

    /// 主机 / 端口 / 验证。目前只支持单机，暂不提供副本集与 SRV 记录。
    /// 用户名和密码始终声明在表单里，由「验证」决定是否显示。
    fn connection_form(&self) -> ConnectionForm {
        ConnectionForm {
            auth_options: vec![
                AuthOption::new("none", "None", false, false),
                AuthOption::new("password", "密码", false, true),
                AuthOption::new("scram_sha_1", "SCRAM-SHA-1", true, true),
                AuthOption::new("scram_sha_256", "SCRAM-SHA-256", true, true),
            ],
            default_auth: String::from("none"),
            fields: vec![
                FormField::new(FormFieldKey::Host, "主机", "localhost", true),
                FormField::new(FormFieldKey::Port, "端口", "", true),
                FormField::new(FormFieldKey::User, "用户名", "", true),
                FormField::new(FormFieldKey::Password, "密码", "可留空", false),
            ],
            default_database: String::from("admin"),
            note: String::from("认证库默认 admin，可在「高级」页用 authSource 指定。"),
        }
    }

    fn supports_editing(&self) -> bool {
        false
    }

    fn supports_table_browse(&self) -> bool {
        false
    }

    /// 命令式驱动：没有表结构，也不能导出成 SQL 脚本；集合可以列出来看概要。
    fn schema_capabilities(&self) -> SchemaCapabilities {
        SchemaCapabilities {
            browse_collections: true,
            ..SchemaCapabilities::COMMAND
        }
    }

    fn connect(&self, profile: &ConnectionProfile) -> Result<Box<dyn Connection>> {
        let (user, password) = auth_parts(profile);
        let auth = if user.is_empty() && password.is_empty() {
            String::new()
        } else {
            format!("{}:{}@", uri_encode(&user), uri_encode(&password))
        };
        let (host, port, tunnel) = crate::ssh::prepare(profile)?;
        // 连接阶段会真的发一次 ping，默认 30 秒的选主超时会让 UI 长时间无响应。
        let mut query = vec![
            format!("authSource={}", uri_encode(&auth_source(profile))),
            String::from("serverSelectionTimeoutMS=10000"),
            String::from("connectTimeoutMS=10000"),
        ];
        if let Some(mechanism) = auth_mechanism(profile) {
            query.push(format!("authMechanism={mechanism}"));
        }
        let uri = format!(
            "mongodb://{}{}:{}/?{}",
            auth,
            host,
            port,
            query.join("&")
        );
        let runtime = tokio::runtime::Runtime::new()
            .map_err(|e| TesseraError::Connection(e.to_string()))?;
        let client = runtime
            .block_on(Client::with_uri_str(&uri))
            .map_err(|e| TesseraError::Connection(e.to_string()))?;
        Ok(Box::new(MongoConnection {
            client,
            runtime,
            database: if profile.database.is_empty() {
                String::from("admin")
            } else {
                profile.database.clone()
            },
            _tunnel: tunnel,
        }))
    }
}

/// 按「验证」方式决定实际要用的用户名和密码。
fn auth_parts(profile: &ConnectionProfile) -> (String, String) {
    match profile.auth.trim().to_ascii_lowercase().as_str() {
        "none" => (String::new(), String::new()),
        "password" => (String::new(), profile.password()),
        // 老配置没有 auth 字段：有用户名就走 SCRAM。
        _ => (profile.user.clone(), profile.password()),
    }
}

/// 认证库：优先取「高级」页的 `authSource`，否则 admin。
fn auth_source(profile: &ConnectionProfile) -> String {
    profile
        .options
        .get("mongo.authSource")
        .or_else(|| profile.options.get("authSource"))
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .unwrap_or("admin")
        .to_string()
}

/// 显式认证机制：验证下拉优先，其次「高级」页。
fn auth_mechanism(profile: &ConnectionProfile) -> Option<String> {
    let auth = profile.auth.trim().to_ascii_lowercase();
    if auth.starts_with("scram") {
        return Some(auth.replace('_', "-").to_ascii_uppercase());
    }
    profile
        .options
        .get("mongo.authMechanism")
        .or_else(|| profile.options.get("authMechanism"))
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

pub struct MongoConnection {
    client: Client,
    runtime: tokio::runtime::Runtime,
    database: String,
    _tunnel: Option<crate::ssh::SshTunnel>,
}

impl Connection for MongoConnection {
    fn query_with(&mut self, sql: &str, options: QueryOptions) -> Result<QueryResult> {
        let start = Instant::now();
        let value: serde_json::Value = serde_json::from_str(sql.trim())
            .map_err(|e| TesseraError::Sql(format!("请输入 JSON 命令文档：{e}")))?;
        let command = mongodb::bson::to_document(&value)
            .map_err(|e| TesseraError::Sql(format!("无法转换为 BSON：{e}")))?;
        let database = self.client.database(&self.database);
        let response = self
            .runtime
            .block_on(async { database.run_command(command.clone()).await })
            .map_err(|e| TesseraError::Sql(e.to_string()))?;

        // 游标分页：firstBatch 只有服务端默认的一批（通常 101 条），
        // 结果没到上限且游标还在时用 getMore 继续取。
        let (mut documents, mut cursor_id, namespace) = cursor_documents(&response);
        let collection = collection_name(&namespace, &command);
        while cursor_id != 0 && documents.len() < options.max_rows {
            if collection.is_empty() {
                break;
            }
            let mut get_more = Document::new();
            get_more.insert("getMore", Bson::Int64(cursor_id));
            get_more.insert("collection", Bson::String(collection.clone()));
            let next = self
                .runtime
                .block_on(async { database.run_command(get_more).await })
                .map_err(|e| TesseraError::Sql(e.to_string()))?;
            let (batch, next_id, _) = cursor_documents(&next);
            cursor_id = next_id;
            if batch.is_empty() {
                break;
            }
            documents.extend(batch);
        }

        // 达到行数上限时主动关掉服务端游标，否则它会一直占着资源到超时。
        if cursor_id != 0 && !collection.is_empty() {
            let mut kill = Document::new();
            kill.insert("killCursors", Bson::String(collection));
            kill.insert(
                "cursors",
                Bson::Array(vec![Bson::Int64(cursor_id)]),
            );
            let _ = self.runtime.block_on(async { database.run_command(kill).await });
        }

        // 没有 cursor 字段的命令（dbStats / ping 之类）把整个响应当一行；
        // 有 cursor 但结果为空时保持空结果集，不能凭空造一行 `cursor`/`ok`。
        if documents.is_empty() && response.get_document("cursor").is_err() {
            documents.push(response.clone());
        }
        let truncated =
            documents.len() > options.max_rows || (cursor_id != 0 && documents.len() >= options.max_rows);
        Ok(convert_documents(
            documents,
            options.max_rows,
            truncated,
            start.elapsed().as_millis(),
        ))
    }

    fn namespaces(&mut self) -> Result<Vec<String>> {
        let mut names = self
            .runtime
            .block_on(async { self.client.list_database_names().await })
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        names.sort();
        Ok(names)
    }

    fn schema_in(&mut self, namespace: Option<&str>) -> Result<Vec<TableInfo>> {
        let database = self
            .client
            .database(namespace.unwrap_or(&self.database));
        let mut names = self
            .runtime
            .block_on(async { database.list_collection_names().await })
            .map_err(|e| TesseraError::Sql(e.to_string()))?;
        names.sort();
        Ok(names
            .into_iter()
            .map(|name| TableInfo {
                name,
                kind: TableKind::Table,
                comment: None,
            })
            .collect())
    }

    fn columns_in(&mut self, _namespace: Option<&str>, _table: &str) -> Result<Vec<ColumnInfo>> {
        // 无模式：字段在文档里，这里不提供列信息。
        Ok(Vec::new())
    }

    /// 集合概要：`count` 给文档数，`collStats` 给大小，`listIndexes` 给索引。
    ///
    /// 三个命令互不依赖，任一失败（例如视图不支持 count）只让对应字段为空，
    /// 不影响其它信息。集合不存在时三个命令都会失败，这里把错误抛出。
    fn collection_info(
        &mut self,
        namespace: Option<&str>,
        collection: &str,
    ) -> Result<CollectionInfo> {
        let database = self.client.database(namespace.unwrap_or(&self.database));

        let count = self
            .runtime
            .block_on(async { database.run_command(doc! { "count": collection }).await })
            .ok()
            .and_then(|response| bson_u64(response.get("n")));

        let stats = self
            .runtime
            .block_on(async { database.run_command(doc! { "collStats": collection }).await });
        let (size_bytes, storage_bytes) = match stats {
            Ok(response) => (
                bson_u64(response.get("size")),
                bson_u64(response.get("storageSize")),
            ),
            Err(_) => (None, None),
        };

        let indexes = self
            .runtime
            .block_on(async { database.run_command(doc! { "listIndexes": collection }).await })
            .map(|response| index_list(&response))
            .map_err(|e| TesseraError::Sql(e.to_string()))?;

        Ok(CollectionInfo {
            count,
            size_bytes,
            storage_bytes,
            indexes,
        })
    }

    fn begin(&mut self) -> Result<()> {
        Err(TesseraError::Unsupported(String::from(
            "MongoDB 命令模式不支持事务按钮，请在命令中使用事务参数",
        )))
    }

    fn commit(&mut self) -> Result<()> {
        Err(TesseraError::Unsupported(String::from("MongoDB 不支持事务按钮")))
    }

    fn rollback(&mut self) -> Result<()> {
        Err(TesseraError::Unsupported(String::from("MongoDB 不支持事务按钮")))
    }

    fn ping(&mut self) -> Result<()> {
        let database = self.client.database(&self.database);
        self.runtime
            .block_on(async { database.run_command(doc! { "ping": 1 }).await })
            .map(|_| ())
            .map_err(|e| TesseraError::Connection(e.to_string()))
    }

    /// MongoDB 的库只决定 `runCommand` 的目标，切换不需要重连。
    fn use_database(&mut self, database: &str) -> Result<()> {
        if !database.trim().is_empty() {
            self.database = database.trim().to_string();
        }
        Ok(())
    }

    fn close(&mut self) {}
}

/// 从命令响应里取出游标批次、游标 id 与命名空间。
fn cursor_documents(response: &Document) -> (Vec<Document>, i64, String) {
    let mut documents = Vec::new();
    let mut cursor_id = 0i64;
    let mut namespace = String::new();
    if let Ok(cursor) = response.get_document("cursor") {
        cursor_id = cursor.get_i64("id").unwrap_or(0);
        namespace = cursor.get_str("ns").unwrap_or_default().to_string();
        for key in ["firstBatch", "nextBatch"] {
            if let Ok(batch) = cursor.get_array(key) {
                for item in batch {
                    if let Bson::Document(document) = item {
                        documents.push(document.clone());
                    }
                }
            }
        }
    }
    (documents, cursor_id, namespace)
}

/// 游标所在的集合名：优先用 `ns`（`db.collection`），否则看原始命令。
fn collection_name(namespace: &str, command: &Document) -> String {
    if let Some((_, collection)) = namespace.split_once('.') {
        if !collection.is_empty() {
            return collection.to_string();
        }
    }
    for key in ["find", "aggregate"] {
        if let Ok(name) = command.get_str(key) {
            if !name.is_empty() {
                return name.to_string();
            }
        }
    }
    String::new()
}

/// BSON 数值转 u64；负数与非数值一律当作未知。
fn bson_u64(value: Option<&Bson>) -> Option<u64> {
    match value? {
        Bson::Int32(n) => u64::try_from(*n).ok(),
        Bson::Int64(n) => u64::try_from(*n).ok(),
        Bson::Double(n) if *n >= 0.0 => Some(*n as u64),
        _ => None,
    }
}

/// 把 `listIndexes` 的游标结果转成通用索引模型。
fn index_list(response: &Document) -> Vec<tessera_core::schema::Index> {
    let (documents, _, _) = cursor_documents(response);
    documents
        .into_iter()
        .map(|document| {
            let name = document
                .get_str("name")
                .unwrap_or_default()
                .to_string();
            let unique = document.get_bool("unique").unwrap_or(false);
            let mut method = None;
            let mut columns = Vec::new();
            if let Ok(key) = document.get_document("key") {
                for (field, direction) in key.iter() {
                    let descending = match direction {
                        Bson::Int32(1) | Bson::Int64(1) => Some(false),
                        Bson::Int32(-1) | Bson::Int64(-1) => Some(true),
                        Bson::Double(value) if *value == 1.0 => Some(false),
                        Bson::Double(value) if *value == -1.0 => Some(true),
                        // 文本 / 地理索引的方向位置是索引类型，不是排序方向。
                        Bson::String(kind) => {
                            method = Some(kind.clone());
                            None
                        }
                        _ => None,
                    };
                    columns.push(tessera_core::schema::IndexColumn {
                        name: field.clone(),
                        descending,
                        prefix_len: None,
                    });
                }
            }
            tessera_core::schema::Index {
                name,
                unique,
                columns,
                method,
                predicate: document
                    .get_document("partialFilterExpression")
                    .ok()
                    .and_then(|filter| serde_json::to_string(&filter).ok()),
                comment: document.get_str("comment").ok().map(str::to_string),
            }
        })
        .collect()
}

fn convert_documents(
    documents: Vec<Document>,
    max_rows: usize,
    mut truncated: bool,
    elapsed_ms: u128,
) -> QueryResult {
    let mut columns: Vec<Column> = Vec::new();
    let mut rows: Vec<Vec<Value>> = Vec::new();

    for document in documents {
        if rows.len() >= max_rows {
            truncated = true;
            break;
        }
        for (key, _) in document.iter() {
            if !columns.iter().any(|c| &c.name == key) {
                columns.push(Column {
                    name: key.clone(),
                    type_name: None,
                });
                for row in rows.iter_mut() {
                    row.push(Value::Null);
                }
            }
        }
        let mut row = Vec::with_capacity(columns.len());
        for column in &columns {
            row.push(
                document
                    .get(&column.name)
                    .map(bson_value)
                    .unwrap_or(Value::Null),
            );
        }
        rows.push(row);
    }

    QueryResult {
        columns,
        rows,
        affected_rows: None,
        truncated,
        elapsed_ms,
    }
}

fn bson_value(value: &Bson) -> Value {
    match value {
        Bson::Null | Bson::Undefined => Value::Null,
        Bson::Double(f) => Value::Real(*f),
        Bson::Int32(i) => Value::Integer(*i as i64),
        Bson::Int64(i) => Value::Integer(*i),
        Bson::Boolean(b) => Value::Text(b.to_string()),
        Bson::String(s) => Value::Text(s.clone()),
        Bson::ObjectId(oid) => Value::Text(oid.to_hex()),
        Bson::DateTime(dt) => Value::Text(
            dt.try_to_rfc3339_string()
                .unwrap_or_else(|_| format!("{dt:?}")),
        ),
        Bson::Binary(binary) => match String::from_utf8(binary.bytes.clone()) {
            Ok(text) => Value::Text(text),
            Err(_) => Value::Blob(binary.bytes.clone()),
        },
        Bson::Array(items) => Value::Text(array_to_json(items).to_string()),
        Bson::Document(document) => Value::Text(document_to_json(document).to_string()),
        other => Value::Text(format!("{other:?}")),
    }
}

fn array_to_json(items: &[Bson]) -> serde_json::Value {
    serde_json::Value::Array(items.iter().map(bson_to_json).collect())
}

fn document_to_json(document: &Document) -> serde_json::Value {
    let mut object = serde_json::Map::new();
    for (key, value) in document.iter() {
        object.insert(key.clone(), bson_to_json(value));
    }
    serde_json::Value::Object(object)
}

fn bson_to_json(value: &Bson) -> serde_json::Value {
    match bson_value(value) {
        Value::Null => serde_json::Value::Null,
        Value::Integer(i) => serde_json::Value::from(i),
        Value::Real(f) => serde_json::Value::from(f),
        Value::Text(t) => serde_json::Value::from(t),
        Value::Blob(b) => serde_json::Value::from(String::from_utf8_lossy(&b).to_string()),
    }
}

fn uri_encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// 单元测试用的简化入口：把命令回复当成一次完整结果。
#[cfg(test)]
fn convert_response(response: &Document, max_rows: usize, elapsed_ms: u128) -> QueryResult {
    let (mut documents, _, _) = cursor_documents(response);
    if documents.is_empty() {
        documents.push(response.clone());
    }
    let truncated = documents.len() > max_rows;
    convert_documents(documents, max_rows, truncated, elapsed_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_cursor_batch() {
        let response = doc! {
            "cursor": {
                "firstBatch": [
                    { "name": "张三", "age": 30 },
                    { "name": "李四", "age": 28, "city": "上海" }
                ],
                "id": 0i64,
                "ns": "db.users"
            },
            "ok": 1.0
        };
        let result = convert_response(&response, 100, 0);
        assert!(result.columns.iter().any(|c| c.name == "name"));
        assert!(result.columns.iter().any(|c| c.name == "city"));
        assert_eq!(result.rows.len(), 2);
        // 第二行多出的 city 列补齐，第一行为 NULL
        let city = result.columns.iter().position(|c| c.name == "city").unwrap();
        assert!(result.rows[0][city].is_null());
        assert!(matches!(&result.rows[1][city], Value::Text(s) if s == "上海"));
    }

    #[test]
    fn converts_command_reply() {
        let response = doc! { "ok": 1.0, "n": 3i32 };
        let result = convert_response(&response, 100, 0);
        assert_eq!(result.rows.len(), 1);
        let ok = result.columns.iter().position(|c| c.name == "ok").unwrap();
        assert!(matches!(result.rows[0][ok], Value::Real(_)));
    }
}
