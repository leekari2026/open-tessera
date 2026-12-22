//! IPC 数据模型：把 tessera-core 的类型转成前端可直接消费的 JSON。

use tessera_core::{
    Column, ColumnDef, ColumnInfo, ConnectionForm, ConnectionProfile, QueryResult, ServerSession,
    SessionEvent, SortKey, TableAlter, TableCatalog, TableInfo, TableKind, Value,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};
use std::collections::BTreeMap;

/// 编辑器的大文档预算，按机器物理内存动态算。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryBudgetDto {
    /// 物理内存总量（字节）；读不到时为 0。
    pub total_bytes: u64,
    /// 取用的比例（百分比）。
    pub percent: u64,
    /// 编辑器能容纳的字符数上限，超过就降级。
    pub editor_char_budget: usize,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriverDto {
    pub name: String,
    pub display_name: String,
    pub default_port: u16,
    pub supports_tables: bool,
    pub supports_editing: bool,
    /// 执行计划是否支持选项（PostgreSQL 的 ANALYZE / BUFFERS / WAL 等）。
    pub explain_options: bool,
    /// 是否有锁等待面板（目前只有 PostgreSQL）。
    pub supports_locks: bool,
    /// 是否有表维护工具（ANALYZE / VACUUM / OPTIMIZE）。
    pub maintenance: bool,
    /// 连接对话框的 SSL 页签是否会被驱动读取。
    pub tls: bool,
    /// 「常规」页的表单形状；不同数据库的连接字段不一样。
    pub form: ConnectionForm,
    /// 对象树右键菜单能做什么；由驱动声明，前端只按它渲染。
    pub capabilities: SchemaCapabilitiesDto,
    /// 表设计器能改什么（右键「编辑表结构」按它裁剪）。
    pub alter: AlterCapabilitiesDto,
}

/// 表设计器能力。字段与 `tessera_core::AlterCapabilities` 对应。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AlterCapabilitiesDto {
    pub supported: bool,
    pub add_column: bool,
    pub modify_column: bool,
    pub drop_column: bool,
    pub modify_primary_key: bool,
    pub rename_column: bool,
    pub column_comment: bool,
    pub auto_increment: bool,
    pub unsigned: bool,
    pub zerofill: bool,
    pub type_hints: Vec<String>,
}

impl From<tessera_core::AlterCapabilities> for AlterCapabilitiesDto {
    fn from(cap: tessera_core::AlterCapabilities) -> Self {
        Self {
            supported: cap.supported,
            add_column: cap.add_column,
            modify_column: cap.modify_column,
            drop_column: cap.drop_column,
            modify_primary_key: cap.modify_primary_key,
            rename_column: cap.rename_column,
            column_comment: cap.column_comment,
            auto_increment: cap.auto_increment,
            unsigned: cap.unsigned,
            zerofill: cap.zerofill,
            type_hints: cap.type_hints.iter().map(|s| s.to_string()).collect(),
        }
    }
}

/// 对象树操作能力。字段与 `tessera_core::SchemaCapabilities` 一一对应。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SchemaCapabilitiesDto {
    pub create_namespace: bool,
    pub drop_namespace: bool,
    pub rename_namespace: bool,
    pub drop_table: bool,
    pub rename_table: bool,
    pub duplicate_table: bool,
    pub dump_sql: bool,
    pub run_sql_file: bool,
    pub has_tables: bool,
    pub lists_namespaces: bool,
    /// 对象树里有「函数」分类。
    pub has_routines: bool,
    /// 能逐行调试函数 / 存储过程。
    pub debug_routines: bool,
    /// 对象树里的「表」实际是键（Redis）。
    pub browse_keys: bool,
    /// 对象树里的「表」实际是集合（MongoDB）。
    pub browse_collections: bool,
    /// 右键「清空表」（DELETE 全表、不重置自增）。
    pub clear_table: bool,
    /// 库级维护入口（整库 ANALYZE / VACUUM / REINDEX）。
    pub maintenance_database: bool,
    /// 对象树有「事件」分类。
    pub has_events: bool,
    /// 对象树有「表空间」分类。
    pub has_tablespaces: bool,
    /// 对象树有「扩展」分类 + 管理扩展对话框。
    pub has_extensions: bool,
    /// 对象树有「类型」分类（enum / domain / composite / range）。
    pub has_types: bool,
    /// 信息窗格能查看「使用 / 被使用」依赖（pg_depend）。
    pub has_dependencies: bool,
    /// 库右键「查看主表」（sqlite_master）。
    pub has_master_table: bool,
}

impl From<tessera_core::SchemaCapabilities> for SchemaCapabilitiesDto {
    fn from(cap: tessera_core::SchemaCapabilities) -> Self {
        Self {
            create_namespace: cap.create_namespace,
            drop_namespace: cap.drop_namespace,
            rename_namespace: cap.rename_namespace,
            drop_table: cap.drop_table,
            rename_table: cap.rename_table,
            duplicate_table: cap.duplicate_table,
            dump_sql: cap.dump_sql,
            run_sql_file: cap.run_sql_file,
            has_tables: cap.has_tables,
            lists_namespaces: cap.lists_namespaces,
            has_routines: cap.has_routines,
            debug_routines: cap.debug_routines,
            browse_keys: cap.browse_keys,
            browse_collections: cap.browse_collections,
            clear_table: cap.clear_table,
            maintenance_database: cap.maintenance_database,
            has_events: cap.has_events,
            has_tablespaces: cap.has_tablespaces,
            has_extensions: cap.has_extensions,
            has_types: cap.has_types,
            has_dependencies: cap.has_dependencies,
            has_master_table: cap.has_master_table,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileDto {
    pub id: String,
    pub name: String,
    pub driver: String,
    pub host: String,
    pub port: u16,
    /// 认证方式（「验证」下拉）；SQL 驱动为空。
    pub auth: String,
    pub user: String,
    pub database: String,
    pub options: BTreeMap<String, String>,
    pub has_password: bool,
    pub use_ssh: bool,
    pub ssh_host: String,
    pub ssh_port: u16,
    pub ssh_user: String,
    pub ssh_auth: String,
    pub ssh_key_path: String,
    pub has_ssh_password: bool,
    pub has_ssh_passphrase: bool,
    pub ssh_save_passphrase: bool,
    pub ssl_mode: String,
    pub ssl_ca: String,
    pub ssl_cert: String,
    pub ssl_key: String,
    pub ssl_cipher: String,
    pub ssl_crl: String,
    /// HTTP 隧道（连接对话框的 HTTP 页签）。
    pub use_http: bool,
    pub http_url: String,
    pub http_cache: bool,
    /// 只读模式与自动提交。缺了这两个字段，编辑连接时会把它们按默认值写回。
    pub read_only: bool,
    pub autocommit: bool,
    /// 连接类型：`dev` / `test` / `prod`。
    pub connection_type: String,
    /// 自定义颜色（`#rrggbb`）；空表示跟随连接类型的默认色。
    pub color: String,
    /// 连接成功后执行的初始化 SQL。
    pub bootstrap_sql: String,
    pub group: String,
    pub hidden_objects: Vec<String>,
    pub keepalive_sec: u64,
    pub reconnect_attempts: u32,
    pub bootstrap_ignore_errors: bool,
    pub transaction_isolation: String,
    pub overrides: tessera_core::profile::ConnectionOverrides,
}

impl From<&ConnectionProfile> for ProfileDto {
    fn from(profile: &ConnectionProfile) -> Self {
        Self {
            id: profile.id.clone(),
            name: profile.name.clone(),
            driver: profile.driver.clone(),
            host: profile.host.clone(),
            port: profile.port,
            auth: profile.auth.clone(),
            user: profile.user.clone(),
            database: profile.database.clone(),
            options: profile.options.clone(),
            has_password: !profile.password_obf.is_empty(),
            use_ssh: profile.use_ssh,
            ssh_host: profile.ssh_host.clone(),
            ssh_port: profile.ssh_port,
            ssh_user: profile.ssh_user.clone(),
            ssh_auth: profile.ssh_auth.clone(),
            ssh_key_path: profile.ssh_key_path.clone(),
            has_ssh_password: profile.has_ssh_password(),
            has_ssh_passphrase: profile.has_ssh_passphrase(),
            ssh_save_passphrase: profile.ssh_save_passphrase,
            ssl_mode: profile.ssl_mode.clone(),
            ssl_ca: profile.ssl_ca.clone(),
            ssl_cert: profile.ssl_cert.clone(),
            ssl_key: profile.ssl_key.clone(),
            ssl_cipher: profile.ssl_cipher.clone(),
            ssl_crl: profile.ssl_crl.clone(),
            use_http: profile.use_http,
            http_url: profile.http_url.clone(),
            http_cache: profile.http_cache,
            read_only: profile.read_only,
            autocommit: profile.autocommit,
            connection_type: profile.connection_type.clone(),
            color: profile.color.clone(),
            bootstrap_sql: profile.bootstrap_sql.clone(),
            group: profile.group.clone(),
            hidden_objects: profile.hidden_objects.clone(),
            keepalive_sec: profile.keepalive_sec,
            reconnect_attempts: profile.reconnect_attempts,
            bootstrap_ignore_errors: profile.bootstrap_ignore_errors,
            transaction_isolation: profile.transaction_isolation.clone(),
            overrides: profile.overrides.clone(),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileInput {
    /// 只读模式。
    #[serde(default)]
    pub read_only: bool,
    /// 自动提交。
    #[serde(default = "default_true")]
    pub autocommit: bool,
    /// 连接类型：`dev` / `test` / `prod`；无法识别的值按 `dev` 保存。
    #[serde(default)]
    pub connection_type: String,
    /// 自定义颜色；空表示跟随连接类型的默认色。
    #[serde(default)]
    pub color: String,
    #[serde(default)]
    pub bootstrap_sql: String,
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub hidden_objects: Vec<String>,
    #[serde(default = "default_keepalive")]
    pub keepalive_sec: u64,
    #[serde(default = "default_reconnect_attempts")]
    pub reconnect_attempts: u32,
    #[serde(default)]
    pub bootstrap_ignore_errors: bool,
    #[serde(default)]
    pub transaction_isolation: String,
    #[serde(default)]
    pub overrides: tessera_core::profile::ConnectionOverrides,
    pub id: Option<String>,
    pub name: String,
    pub driver: String,
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub port: u16,
    /// 认证方式；空表示驱动默认。
    #[serde(default)]
    pub auth: String,
    #[serde(default)]
    pub user: String,
    #[serde(default)]
    pub database: String,
    /// None = 保持原密码；Some("") = 清空；Some(v) = 设置为 v。
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub options: Option<BTreeMap<String, String>>,
    #[serde(default)]
    pub use_ssh: bool,
    #[serde(default)]
    pub ssh_host: String,
    #[serde(default)]
    pub ssh_port: u16,
    #[serde(default)]
    pub ssh_user: String,
    #[serde(default)]
    pub ssh_auth: String,
    #[serde(default)]
    pub ssh_key_path: String,
    /// None = 保持原值；Some("") = 清空；Some(v) = 设置。
    #[serde(default)]
    pub ssh_password: Option<String>,
    #[serde(default)]
    pub ssh_passphrase: Option<String>,
    #[serde(default = "default_true")]
    pub ssh_save_passphrase: bool,
    #[serde(default)]
    pub ssl_mode: String,
    #[serde(default)]
    pub ssl_ca: String,
    #[serde(default)]
    pub ssl_cert: String,
    #[serde(default)]
    pub ssl_key: String,
    #[serde(default)]
    pub ssl_cipher: String,
    #[serde(default)]
    pub ssl_crl: String,
    #[serde(default)]
    pub use_http: bool,
    #[serde(default)]
    pub http_url: String,
    #[serde(default)]
    pub http_cache: bool,
}

fn default_true() -> bool {
    true
}

fn default_keepalive() -> u64 {
    60
}

fn default_reconnect_attempts() -> u32 {
    6
}

/// 一条无法导入的 Navicat 连接。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkippedDto {
    pub name: String,
    pub conn_type: String,
    pub reason: String,
}

/// Navicat `.ncx` 导入结果。
///
/// 密码已在后端解密并用本机 DPAPI 重新加密保存，这里只回传 `ProfileDto`，
/// 明文不经过前端。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NavicatImportDto {
    pub imported: Vec<ProfileDto>,
    pub skipped: Vec<SkippedDto>,
    pub warnings: Vec<String>,
}

impl From<tessera_core::NavicatImport> for NavicatImportDto {
    fn from(result: tessera_core::NavicatImport) -> Self {
        Self {
            imported: result.profiles.iter().map(ProfileDto::from).collect(),
            skipped: result
                .skipped
                .into_iter()
                .map(|item| SkippedDto {
                    name: item.name,
                    conn_type: item.conn_type,
                    reason: item.reason,
                })
                .collect(),
            warnings: result.warnings,
        }
    }
}

/// Tessera 连接文件（`.tconn`）导入结果。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionImportDto {
    pub imported: Vec<ProfileDto>,
    pub skipped: Vec<SkippedDto>,
    pub warnings: Vec<String>,
    /// 文件包含加密密码但没有提供口令；此时尚未导入任何连接。
    pub needs_passphrase: bool,
}

impl From<tessera_core::ConnectionImport> for ConnectionImportDto {
    fn from(result: tessera_core::ConnectionImport) -> Self {
        Self {
            imported: result.profiles.iter().map(ProfileDto::from).collect(),
            skipped: result
                .skipped
                .into_iter()
                .map(|item| SkippedDto {
                    name: item.name,
                    conn_type: item.conn_type,
                    reason: item.reason,
                })
                .collect(),
            warnings: result.warnings,
            needs_passphrase: result.needs_passphrase,
        }
    }
}

/// 一个服务端会话（会话管理面板）。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerSessionDto {
    pub id: String,
    pub user: String,
    pub host: String,
    pub database: String,
    pub command: String,
    pub seconds: i64,
    pub state: String,
    pub query: String,
    pub is_current: bool,
}

impl From<&ServerSession> for ServerSessionDto {
    fn from(session: &ServerSession) -> Self {
        Self {
            id: session.id.clone(),
            user: session.user.clone(),
            host: session.host.clone(),
            database: session.database.clone(),
            command: session.command.clone(),
            seconds: session.seconds,
            state: session.state.clone(),
            query: session.query.clone(),
            is_current: session.is_current,
        }
    }
}

/// 表设计器提交的一列定义。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ColumnDefInput {
    pub name: String,
    pub type_name: String,
    #[serde(default)]
    pub not_null: bool,
    #[serde(default)]
    pub primary_key: bool,
    #[serde(default)]
    pub default_value: Option<String>,
    #[serde(default)]
    pub comment: Option<String>,
    #[serde(default)]
    pub auto_increment: bool,
    #[serde(default)]
    pub unsigned: bool,
    #[serde(default)]
    pub zerofill: bool,
}

impl From<ColumnDefInput> for ColumnDef {
    fn from(input: ColumnDefInput) -> Self {
        Self {
            name: input.name,
            type_name: input.type_name,
            not_null: input.not_null,
            primary_key: input.primary_key,
            default_value: input.default_value,
            comment: input.comment,
            auto_increment: input.auto_increment,
            unsigned: input.unsigned,
            zerofill: input.zerofill,
        }
    }
}

/// 表设计器提交的结构变更。
#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct TableAlterInput {
    #[serde(default)]
    pub add: Vec<ColumnDefInput>,
    #[serde(default)]
    pub modify: Vec<ColumnDefInput>,
    #[serde(default)]
    pub drop: Vec<String>,
    #[serde(default)]
    pub old_primary_key: Vec<String>,
    #[serde(default)]
    pub new_primary_key: Vec<String>,
}

impl From<TableAlterInput> for TableAlter {
    fn from(input: TableAlterInput) -> Self {
        Self {
            add: input.add.into_iter().map(ColumnDef::from).collect(),
            modify: input.modify.into_iter().map(ColumnDef::from).collect(),
            drop: input.drop,
            old_primary_key: input.old_primary_key,
            new_primary_key: input.new_primary_key,
        }
    }
}

/// 表数据页的筛选 + 排序 + 分页条件。
#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct TableQueryInput {
    #[serde(default)]
    pub filter: String,
    #[serde(default)]
    pub order: Vec<SortKeyInput>,
}

/// 待删除的一个对象（表或视图）。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DropTargetInput {
    pub name: String,
    /// `"table"` 或 `"view"`；未知值按表处理。
    #[serde(default)]
    pub kind: String,
}

/// 导出 SQL 的选项（对应「转储 SQL 文件」对话框）。
#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DumpInput {
    /// 目标库/模式；空表示连接当前默认。
    #[serde(default)]
    pub namespace: Option<String>,
    /// 只导出这些表；空表示全部。
    #[serde(default)]
    pub tables: Vec<String>,
    #[serde(default = "default_true")]
    pub include_structure: bool,
    #[serde(default = "default_true")]
    pub include_data: bool,
    #[serde(default = "default_true")]
    pub add_drop: bool,
    #[serde(default = "default_true")]
    pub complete_inserts: bool,
    #[serde(default = "default_true")]
    pub extended_inserts: bool,
    #[serde(default = "default_rows_per_insert")]
    pub rows_per_insert: usize,
    /// 语句里是否带库前缀（`db.table` / `USE db`）。默认 `false`：
    /// 导出的脚本要能导进任意库名的目标库。
    #[serde(default)]
    pub qualify_tables: bool,
}

fn default_rows_per_insert() -> usize {
    250
}

impl From<DumpInput> for tessera_core::DumpOptions {
    fn from(input: DumpInput) -> Self {
        Self {
            namespace: input.namespace.filter(|value| !value.is_empty()),
            tables: input.tables,
            include_structure: input.include_structure,
            include_data: input.include_data,
            add_drop: input.add_drop,
            complete_inserts: input.complete_inserts,
            extended_inserts: input.extended_inserts,
            rows_per_insert: input.rows_per_insert.max(1),
            qualify_tables: input.qualify_tables,
            // 手动导出不跳过重复键；数据传输的「忽略」策略在 transfer 里设置。
            ignore_duplicates: false,
        }
    }
}

/// 运行 SQL 文件的输入（对应 `NICON_EXECUTESQLFILE`）。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptInput {
    /// 脚本文件的绝对路径。文件由后端读，内容不经过前端。
    pub path: String,
    /// 目标库/模式；空表示连接当前默认。
    #[serde(default)]
    pub namespace: Option<String>,
    /// 单条语句出错后是否继续执行。
    #[serde(default)]
    pub continue_on_error: bool,
    /// 出错停止时是否提交已成功的部分（DBeaver 的 `STOP_COMMIT`）。
    #[serde(default)]
    pub commit_on_error: bool,
    /// 每执行 N 条提交一次；0 表示不分批。
    #[serde(default)]
    pub commit_every: usize,
}

impl From<ScriptInput> for tessera_core::ScriptOptions {
    fn from(input: ScriptInput) -> Self {
        // 方言由调用方按连接驱动补齐（见 `run_sql_file`）。
        Self {
            path: input.path,
            namespace: input.namespace.filter(|value| !value.is_empty()),
            max_rows: 1,
            continue_on_error: input.continue_on_error,
            commit_on_error: input.commit_on_error,
            commit_every: input.commit_every,
            dialect: tessera_sqlparse::Dialect::Generic,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SortKeyInput {
    pub column: String,
    #[serde(default)]
    pub descending: bool,
}

impl SortKeyInput {
    pub fn into_key(self) -> SortKey {
        SortKey {
            column: self.column,
            descending: self.descending,
        }
    }
}

/// 表数据编辑：一个单元格的取值输入。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CellInput {
    pub column: String,
    pub value: Json,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RowUpdateInput {
    /// 定位行用的主键列及原值。
    pub key: Vec<CellInput>,
    /// 要更新的列及新值。
    pub set: Vec<CellInput>,
}

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct TableChangesInput {
    #[serde(default)]
    pub deletes: Vec<Vec<CellInput>>,
    #[serde(default)]
    pub updates: Vec<RowUpdateInput>,
    #[serde(default)]
    pub inserts: Vec<Vec<CellInput>>,
}

/// 前端 JSON 单元格 → 统一 Value。
pub fn json_to_value(value: &Json) -> Result<Value, String> {
    Ok(match value {
        Json::Null => Value::Null,
        Json::Bool(flag) => Value::Integer(if *flag { 1 } else { 0 }),
        Json::Number(number) => {
            if let Some(int) = number.as_i64() {
                Value::Integer(int)
            } else if let Some(uint) = number.as_u64() {
                Value::Integer(uint.min(i64::MAX as u64) as i64)
            } else if let Some(real) = number.as_f64() {
                Value::Real(real)
            } else {
                return Err(String::from("不支持的数值"));
            }
        }
        Json::String(text) => Value::Text(text.clone()),
        Json::Object(map) if map.contains_key("__blob") => {
            return Err(String::from("暂不支持编辑 BLOB 列"));
        }
        _ => return Err(String::from("不支持的单元格值类型")),
    })
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TableDto {
    pub name: String,
    pub kind: &'static str,
    pub comment: Option<String>,
}

/// 删除失败的一个对象。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DropFailureDto {
    pub name: String,
    pub message: String,
}

impl From<&TableInfo> for TableDto {
    fn from(table: &TableInfo) -> Self {
        Self {
            name: table.name.clone(),
            kind: match table.kind {
                TableKind::Table => "table",
                TableKind::View => "view",
                TableKind::MaterializedView => "matview",
                TableKind::Sequence => "sequence",
            },
            comment: table.comment.clone(),
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ColumnDto {
    pub name: String,
    pub type_name: Option<String>,
    pub not_null: bool,
    pub primary_key: bool,
    pub comment: Option<String>,
    pub default_value: Option<String>,
    pub auto_increment: bool,
    pub unsigned: bool,
    pub zerofill: bool,
    pub generated: Option<String>,
}

impl From<&ColumnInfo> for ColumnDto {
    fn from(column: &ColumnInfo) -> Self {
        Self {
            name: column.name.clone(),
            type_name: column.type_name.clone(),
            not_null: column.not_null,
            primary_key: column.primary_key,
            comment: column.comment.clone(),
            default_value: column.default_value.clone(),
            auto_increment: column.auto_increment,
            unsigned: column.unsigned,
            zerofill: column.zerofill,
            generated: column.generated.clone(),
        }
    }
}

/// 表 + 列的结构目录，SQL 编辑器补全用。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TableCatalogDto {
    pub name: String,
    pub kind: &'static str,
    pub comment: Option<String>,
    pub columns: Vec<ColumnDto>,
}

impl From<&TableCatalog> for TableCatalogDto {
    fn from(catalog: &TableCatalog) -> Self {
        Self {
            name: catalog.table.name.clone(),
            kind: match catalog.table.kind {
                TableKind::Table => "table",
                TableKind::View => "view",
                TableKind::MaterializedView => "matview",
                TableKind::Sequence => "sequence",
            },
            comment: catalog.table.comment.clone(),
            columns: catalog.columns.iter().map(ColumnDto::from).collect(),
        }
    }
}

/// 整库结构（ER 图）：表、列、主键和外键关系。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SchemaGraphDto {
    pub tables: Vec<GraphTableDto>,
    pub foreign_keys: Vec<GraphForeignKeyDto>,
    /// 表太多，只返回了前面的部分。
    pub truncated: bool,
}

impl From<&tessera_core::SchemaGraph> for SchemaGraphDto {
    fn from(graph: &tessera_core::SchemaGraph) -> Self {
        Self {
            tables: graph.tables.iter().map(GraphTableDto::from).collect(),
            foreign_keys: graph
                .foreign_keys
                .iter()
                .map(GraphForeignKeyDto::from)
                .collect(),
            truncated: graph.truncated,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphTableDto {
    pub name: String,
    /// `table` 或 `view`。
    pub kind: &'static str,
    pub comment: Option<String>,
    pub columns: Vec<ColumnDto>,
    /// 主键列，按定义顺序。
    pub primary_key: Vec<String>,
}

impl From<&tessera_core::GraphTable> for GraphTableDto {
    fn from(table: &tessera_core::GraphTable) -> Self {
        Self {
            name: table.name.clone(),
            kind: match table.kind {
                TableKind::Table => "table",
                TableKind::View => "view",
                TableKind::MaterializedView => "matview",
                TableKind::Sequence => "sequence",
            },
            comment: table.comment.clone(),
            columns: table.columns.iter().map(ColumnDto::from).collect(),
            primary_key: table.primary_key.clone(),
        }
    }
}

/// 一条外键关系：`table.columns[i]` 引用 `refTable.refColumns[i]`。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphForeignKeyDto {
    pub table: String,
    pub name: Option<String>,
    pub columns: Vec<String>,
    pub ref_table: String,
    pub ref_columns: Vec<String>,
}

impl From<&tessera_core::GraphForeignKey> for GraphForeignKeyDto {
    fn from(fk: &tessera_core::GraphForeignKey) -> Self {
        Self {
            table: fk.table.clone(),
            name: fk.name.clone(),
            columns: fk.columns.clone(),
            ref_table: fk.ref_table.clone(),
            ref_columns: fk.ref_columns.clone(),
        }
    }
}

/// 查询结果里的列只有名字和类型，主键/非空/注释信息不适用。
impl From<&tessera_core::Column> for ColumnDto {
    fn from(column: &tessera_core::Column) -> Self {
        Self {
            name: column.name.clone(),
            type_name: column.type_name.clone(),
            not_null: false,
            primary_key: false,
            comment: None,
            default_value: None,
            auto_increment: false,
            unsigned: false,
            zerofill: false,
            generated: None,
        }
    }
}

/// 单元格的紧凑表示：null / number / string / {__blob, preview}。
fn cell_json(value: &Value) -> Json {
    match value {
        Value::Null => Json::Null,
        Value::Integer(v) => json!(v),
        Value::Real(v) => {
            if v.is_finite() {
                json!(v)
            } else {
                Json::String(v.to_string())
            }
        }
        Value::Text(v) => Json::String(v.clone()),
        Value::Blob(bytes) => {
            let preview_len = bytes.len().min(48);
            let mut hex = String::with_capacity(preview_len * 2);
            for byte in &bytes[..preview_len] {
                hex.push_str(&format!("{byte:02x}"));
            }
            json!({ "__blob": bytes.len(), "preview": hex })
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResultDto {
    pub columns: Vec<ColumnDto>,
    pub rows: Vec<Vec<Json>>,
    pub affected_rows: Option<u64>,
    pub truncated: bool,
    pub elapsed_ms: u64,
}

/// 一个单元格的完整内容。
///
/// 结果事件里的 BLOB 只带前 48 字节的预览；值查看器通过 `result_cell`
/// 取完整值。二进制以十六进制文本传输（体积是原数据的两倍）。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CellValueDto {
    /// `null` / `integer` / `real` / `text` / `blob`。
    pub kind: &'static str,
    /// 文本类值的原文。
    pub text: Option<String>,
    /// BLOB 的完整内容（十六进制）。
    pub hex: Option<String>,
    /// 原始内容的字节数。
    pub size: usize,
}

impl From<&Value> for CellValueDto {
    fn from(value: &Value) -> Self {
        match value {
            Value::Null => Self {
                kind: "null",
                text: None,
                hex: None,
                size: 0,
            },
            Value::Integer(v) => Self {
                kind: "integer",
                text: Some(v.to_string()),
                hex: None,
                size: v.to_string().len(),
            },
            Value::Real(v) => Self {
                kind: "real",
                text: Some(v.to_string()),
                hex: None,
                size: v.to_string().len(),
            },
            Value::Text(v) => Self {
                kind: "text",
                size: v.len(),
                text: Some(v.clone()),
                hex: None,
            },
            Value::Blob(bytes) => Self {
                kind: "blob",
                size: bytes.len(),
                text: None,
                hex: Some(to_hex(bytes)),
            },
        }
    }
}

/// 字节转小写十六进制文本。
fn to_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = Vec::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(DIGITS[usize::from(byte >> 4)]);
        out.push(DIGITS[usize::from(byte & 0x0f)]);
    }
    String::from_utf8(out).expect("hex digits are ASCII")
}

/// 一个数据库用户。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DbUserDto {
    pub name: String,
    pub host: String,
    pub superuser: bool,
    pub can_login: bool,
    pub locked: bool,
}

impl From<&tessera_core::DbUser> for DbUserDto {
    fn from(user: &tessera_core::DbUser) -> Self {
        Self {
            name: user.name.clone(),
            host: user.host.clone(),
            superuser: user.superuser,
            can_login: user.can_login,
            locked: user.locked,
        }
    }
}

/// 一条授权记录。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GrantDto {
    pub grantee: String,
    pub object: String,
    pub privilege: String,
    pub grantable: bool,
}

impl From<&tessera_core::Grant> for GrantDto {
    fn from(grant: &tessera_core::Grant) -> Self {
        Self {
            grantee: grant.grantee.clone(),
            object: grant.object.clone(),
            privilege: grant.privilege.clone(),
            grantable: grant.grantable,
        }
    }
}

/// 库到库传输的结果。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferResultDto {
    pub statements: usize,
    pub affected: u64,
    pub failed: usize,
    pub elapsed_ms: u128,
}

/// 一个 SQL 参数占位符。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SqlParamDto {
    pub name: String,
    /// `colon` / `at` / `dollar`。
    pub style: String,
    pub start: u32,
    pub end: u32,
}

/// 结构对比的结果。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SchemaCompareResult {
    pub added_tables: Vec<String>,
    pub removed_tables: Vec<String>,
    pub modified_tables: Vec<ModifiedTableDto>,
    /// 无法自动生成的变更。
    pub problems: Vec<String>,
    /// 迁移脚本（可直接执行）。
    pub script: String,
}

/// 一张表的结构差异摘要。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModifiedTableDto {
    pub table: String,
    pub added_columns: Vec<String>,
    pub removed_columns: Vec<String>,
    pub modified_columns: Vec<ColumnChangeDto>,
    pub primary_key_changed: bool,
    pub added_indexes: Vec<String>,
    pub removed_indexes: Vec<String>,
    pub added_foreign_keys: Vec<String>,
    pub removed_foreign_keys: Vec<String>,
    pub added_uniques: Vec<String>,
    pub removed_uniques: Vec<String>,
    pub comment_changed: bool,
}

/// 一列的具体变化。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ColumnChangeDto {
    pub name: String,
    /// 源类型；列在目标里新增时为空。
    pub before_type: Option<String>,
    /// 目标类型；列被删除时为空。
    pub after_type: Option<String>,
    /// 变了哪些方面：类型 / 可空 / 默认值 / 注释 / 自增 / 排序规则。
    pub fields: Vec<String>,
}

/// 一条待执行的 ALTER 语句。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AlterStatementDto {
    /// 阶段名（删除约束 / 修改列 / …），用于在预览里分组。
    pub phase: String,
    pub sql: String,
}

/// 一条外键关系。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ForeignKeyDto {
    pub name: Option<String>,
    pub columns: Vec<String>,
    pub ref_table: String,
    pub ref_namespace: Option<String>,
    pub ref_columns: Vec<String>,
}

impl From<&tessera_core::ForeignKeyInfo> for ForeignKeyDto {
    fn from(fk: &tessera_core::ForeignKeyInfo) -> Self {
        Self {
            name: fk.name.clone(),
            columns: fk.columns.clone(),
            ref_table: fk.ref_table.clone(),
            ref_namespace: fk.ref_namespace.clone(),
            ref_columns: fk.ref_columns.clone(),
        }
    }
}

/// 保存查询的输入。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedQueryInput {
    /// 为空表示新建。
    pub id: Option<String>,
    pub name: String,
    pub sql: String,
    pub folder: Option<String>,
    pub conn_id: Option<String>,
    pub namespace: Option<String>,
}

/// 光标位置的作用域，供前端做补全裁剪。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScopeDto {
    /// 可见的表，按由内到外排列。
    pub tables: Vec<VisibleTableDto>,
    /// 光标是否处在期待表名的位置。
    pub expects_table: bool,
    /// 光标是否处在期待列名的位置。
    pub expects_column: bool,
    /// 光标前的限定符（`u.` 里的 `u`）。
    pub qualifier: Option<String>,
    /// 语句类别：`query` / `dml` / `ddl` / `unknown`。
    pub kind: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VisibleTableDto {
    pub name: String,
    pub schema: Option<String>,
    pub alias: Option<String>,
    pub depth: u32,
}

impl From<&tessera_sqlparse::cst::scope::Scope> for ScopeDto {
    fn from(scope: &tessera_sqlparse::cst::scope::Scope) -> Self {
        Self {
            tables: scope
                .tables
                .iter()
                .map(|table| VisibleTableDto {
                    name: table.name.clone(),
                    schema: table.schema.clone(),
                    alias: table.alias.clone(),
                    depth: table.depth,
                })
                .collect(),
            expects_table: scope.expects_table,
            expects_column: scope.expects_column,
            qualifier: scope.qualifier.clone(),
            kind: match scope.kind {
                tessera_sqlparse::StatementKind::Query => "query",
                tessera_sqlparse::StatementKind::Dml => "dml",
                tessera_sqlparse::StatementKind::Ddl => "ddl",
                _ => "unknown",
            }
            .to_string(),
        }
    }
}

/// 一条语法诊断。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticDto {
    pub start: u32,
    pub end: u32,
    pub message: String,
}

impl From<&tessera_sqlparse::cst::scope::Diagnostic> for DiagnosticDto {
    fn from(diag: &tessera_sqlparse::cst::scope::Diagnostic) -> Self {
        Self {
            start: diag.start,
            end: diag.end,
            message: diag.message.clone(),
        }
    }
}

/// 分块拉取返回的一段行。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RowsChunkDto {
    pub rows: Vec<Vec<Json>>,
    pub count: u32,
    pub has_more: bool,
    pub total: u64,
}

impl From<tessera_core::RowsChunk> for RowsChunkDto {
    fn from(chunk: tessera_core::RowsChunk) -> Self {
        Self {
            rows: chunk
                .rows
                .iter()
                .map(|row| row.iter().map(cell_json).collect())
                .collect(),
            count: chunk.count,
            has_more: chunk.has_more,
            total: chunk.total,
        }
    }
}

/// 结果集的列。查询结果只有名字和类型，比表结构的 `ColumnDto` 轻。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResultColumnDto {
    pub name: String,
    pub type_name: Option<String>,
}

impl From<&Column> for ResultColumnDto {
    fn from(column: &Column) -> Self {
        Self {
            name: column.name.clone(),
            type_name: column.type_name.clone(),
        }
    }
}

impl From<&QueryResult> for ResultDto {
    fn from(result: &QueryResult) -> Self {
        Self {
            columns: result.columns.iter().map(ColumnDto::from).collect(),
            rows: result
                .rows
                .iter()
                .map(|row| row.iter().map(cell_json).collect())
                .collect(),
            affected_rows: result.affected_rows,
            truncated: result.truncated,
            elapsed_ms: result.elapsed_ms.min(u64::MAX as u128) as u64,
        }
    }
}

/// 会话事件。`type` 字段是前端分发用的判别标签。
#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum EventDto {
    Connected,
    ConnectFailed {
        message: String,
    },
    BootstrapWarning {
        message: String,
    },
    Namespaces {
        namespaces: Vec<String>,
    },
    Schema {
        namespace: Option<String>,
        tables: Vec<TableDto>,
    },
    Columns {
        namespace: Option<String>,
        table: String,
        columns: Vec<ColumnDto>,
    },
    ForeignKeys {
        namespace: Option<String>,
        table: String,
        keys: Vec<ForeignKeyDto>,
    },
    Users {
        users: Vec<DbUserDto>,
    },
    Grants {
        grants: Vec<GrantDto>,
    },
    GrantChanged {
        action: String,
        detail: String,
    },
    Catalog {
        namespace: Option<String>,
        tables: Vec<TableCatalogDto>,
        truncated: bool,
    },
    Ddl {
        table: String,
        ddl: String,
    },
    ConnectionInfo {
        version: String,
    },
    Databases {
        databases: Vec<String>,
    },
    DatabaseChanged {
        database: String,
    },
    KeyDetail {
        key: String,
        result: ResultDto,
    },
    Sessions {
        sessions: Vec<ServerSessionDto>,
    },
    Locks {
        locks: Vec<tessera_core::ServerLock>,
    },
    SessionKilled {
        id: String,
    },
    AlterDone {
        statements: usize,
    },
    AlterFailed {
        message: String,
    },
    DumpDone {
        path: String,
        tables: usize,
        rows: usize,
        truncated_tables: Vec<String>,
    },
    DumpFailed {
        message: String,
    },
    DumpProgress {
        tables_done: usize,
        tables_total: usize,
        rows_done: usize,
        current: String,
        phase: String,
    },
    ScriptProgress {
        statements_done: usize,
        bytes_done: u64,
        bytes_total: u64,
        line: usize,
        failed: usize,
    },
    ScriptFailure {
        line: usize,
        preview: String,
        message: String,
    },
    ScriptDone {
        statements: usize,
        affected: u64,
        failed: usize,
        elapsed_ms: u128,
        cancelled: bool,
    },
    ScriptFailed {
        message: String,
    },
    SchemaChanged {
        action: String,
        namespace: Option<String>,
        detail: String,
    },
    SchemaChangeFailed {
        action: String,
        message: String,
    },
    /// 批量删除表 / 视图的结果。
    ObjectsDropped {
        namespace: Option<String>,
        dropped: Vec<String>,
        failed: Vec<DropFailureDto>,
    },
    Result {
        index: usize,
        total: usize,
        result: ResultDto,
        /// 这份结果在结果存储里的 id，用于回取单个单元格的完整内容。
        result_id: u64,
    },
    /// 大结果集：只带元数据，行数据由 `result_rows` 分块拉取。
    ResultReady {
        index: usize,
        total: usize,
        result_id: u64,
        columns: Vec<ResultColumnDto>,
        row_count: u64,
        truncated: bool,
        elapsed_ms: u64,
    },
    QueryFailed {
        index: usize,
        cancelled: bool,
        message: String,
    },
    ScriptError {
        index: usize,
        message: String,
        has_more: bool,
    },
    QueryDone {
        statements: usize,
        affected: u64,
        elapsed_ms: u64,
    },
    ApplyDone {
        statements: usize,
        affected: u64,
        elapsed_ms: u64,
    },
    ApplyFailed {
        message: String,
    },
    TxState {
        in_tx: bool,
    },
    Error {
        message: String,
    },
    /// 空闲探活发现连接已断，后台正在重连。
    Reconnecting {
        attempt: u64,
        message: String,
    },
    /// 断线时还有未提交的事务，`lostTransaction` 为 true 表示改动已丢失。
    Reconnected {
        lost_transaction: bool,
    },
    ReconnectFailed {
        message: String,
    },
    Closed,
}

impl From<SessionEvent> for EventDto {
    fn from(event: SessionEvent) -> Self {
        match event {
            SessionEvent::Connected => EventDto::Connected,
            SessionEvent::ConnectFailed(message) => EventDto::ConnectFailed { message },
            SessionEvent::BootstrapWarning(message) => {
                EventDto::BootstrapWarning { message }
            }
            SessionEvent::Namespaces(namespaces) => EventDto::Namespaces { namespaces },
            SessionEvent::Schema { namespace, tables } => EventDto::Schema {
                namespace,
                tables: tables.iter().map(TableDto::from).collect(),
            },
            SessionEvent::Columns {
                namespace,
                table,
                columns,
            } => EventDto::Columns {
                namespace,
                table,
                columns: columns.iter().map(ColumnDto::from).collect(),
            },
            SessionEvent::Users { users } => EventDto::Users {
                users: users.iter().map(DbUserDto::from).collect(),
            },
            SessionEvent::Grants { grants } => EventDto::Grants {
                grants: grants.iter().map(GrantDto::from).collect(),
            },
            SessionEvent::GrantChanged { action, detail } => {
                EventDto::GrantChanged { action, detail }
            }
            SessionEvent::ForeignKeys {
                namespace,
                table,
                keys,
            } => EventDto::ForeignKeys {
                namespace,
                table,
                keys: keys.iter().map(ForeignKeyDto::from).collect(),
            },
            SessionEvent::Catalog {
                namespace,
                tables,
                truncated,
            } => EventDto::Catalog {
                namespace,
                tables: tables.iter().map(TableCatalogDto::from).collect(),
                truncated,
            },
            SessionEvent::Ddl { table, ddl } => EventDto::Ddl { table, ddl },
            SessionEvent::ConnectionInfo { version } => {
                EventDto::ConnectionInfo { version }
            }
            SessionEvent::Databases { databases } => EventDto::Databases { databases },
            SessionEvent::DatabaseChanged { database } => {
                EventDto::DatabaseChanged { database }
            }
            SessionEvent::KeyDetail { key, result } => EventDto::KeyDetail {
                key,
                result: ResultDto::from(&result),
            },
            SessionEvent::Sessions { sessions } => EventDto::Sessions {
                sessions: sessions.iter().map(ServerSessionDto::from).collect(),
            },
            SessionEvent::Locks { locks } => EventDto::Locks { locks },
            SessionEvent::SessionKilled { id } => EventDto::SessionKilled { id },
            SessionEvent::AlterDone { statements } => EventDto::AlterDone { statements },
            SessionEvent::AlterFailed { message } => EventDto::AlterFailed { message },
            SessionEvent::DumpDone {
                path,
                tables,
                rows,
                truncated_tables,
            } => EventDto::DumpDone {
                path,
                tables,
                rows,
                truncated_tables,
            },
            SessionEvent::DumpFailed { message } => EventDto::DumpFailed { message },
            SessionEvent::DumpProgress {
                tables_done,
                tables_total,
                rows_done,
                current,
                phase,
            } => EventDto::DumpProgress {
                tables_done,
                tables_total,
                rows_done,
                current,
                phase,
            },
            SessionEvent::ScriptProgress {
                statements_done,
                bytes_done,
                bytes_total,
                line,
                failed,
            } => EventDto::ScriptProgress {
                statements_done,
                bytes_done,
                bytes_total,
                line,
                failed,
            },
            SessionEvent::ScriptFailure {
                line,
                preview,
                message,
            } => EventDto::ScriptFailure {
                line,
                preview,
                message,
            },
            SessionEvent::ScriptDone {
                statements,
                affected,
                failed,
                elapsed_ms,
                cancelled,
            } => EventDto::ScriptDone {
                statements,
                affected,
                failed,
                elapsed_ms,
                cancelled,
            },
            SessionEvent::ScriptFailed { message } => EventDto::ScriptFailed { message },
            SessionEvent::SchemaChanged {
                action,
                namespace,
                detail,
            } => EventDto::SchemaChanged {
                action,
                namespace,
                detail,
            },
            SessionEvent::SchemaChangeFailed { action, message } => {
                EventDto::SchemaChangeFailed { action, message }
            }
            SessionEvent::ObjectsDropped {
                namespace,
                dropped,
                failed,
            } => EventDto::ObjectsDropped {
                namespace,
                dropped,
                failed: failed
                    .into_iter()
                    .map(|failure| DropFailureDto {
                        name: failure.name,
                        message: failure.message,
                    })
                    .collect(),
            },
            SessionEvent::Result {
                index,
                total,
                result,
                result_id,
            } => EventDto::Result {
                index,
                total,
                result_id,
                result: ResultDto::from(&result),
            },
            SessionEvent::ResultReady {
                index,
                total,
                result_id,
                columns,
                row_count,
                truncated,
                elapsed_ms,
            } => EventDto::ResultReady {
                index,
                total,
                result_id,
                columns: columns.iter().map(ResultColumnDto::from).collect(),
                row_count,
                truncated,
                elapsed_ms: elapsed_ms.min(u64::MAX as u128) as u64,
            },
            SessionEvent::QueryFailed {
                index,
                cancelled,
                message,
            } => EventDto::QueryFailed {
                index,
                cancelled,
                message,
            },
            SessionEvent::ScriptError {
                index,
                message,
                has_more,
            } => EventDto::ScriptError {
                index,
                message,
                has_more,
            },
            SessionEvent::QueryDone {
                statements,
                affected,
                elapsed_ms,
            } => EventDto::QueryDone {
                statements,
                affected,
                elapsed_ms: elapsed_ms.min(u64::MAX as u128) as u64,
            },
            SessionEvent::ApplyDone {
                statements,
                affected,
                elapsed_ms,
            } => EventDto::ApplyDone {
                statements,
                affected,
                elapsed_ms: elapsed_ms.min(u64::MAX as u128) as u64,
            },
            SessionEvent::ApplyFailed { message } => EventDto::ApplyFailed { message },
            SessionEvent::TxState(in_tx) => EventDto::TxState { in_tx },
            SessionEvent::Error(message) => EventDto::Error { message },
            SessionEvent::Reconnecting { attempt, message } => EventDto::Reconnecting {
                attempt: attempt as u64,
                message,
            },
            SessionEvent::Reconnected { lost_transaction } => EventDto::Reconnected {
                lost_transaction,
            },
            SessionEvent::ReconnectFailed { message } => EventDto::ReconnectFailed { message },
            SessionEvent::Closed => EventDto::Closed,
        }
    }
}
/// 文件预览：只返回前若干行，编码已识别。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextFilePreviewDto {
    pub text: String,
    /// `utf-8` / `utf-8-bom` / `gbk`。
    pub encoding: String,
    /// 文件还有更多内容（按字节上限或行数截断）。
    pub truncated: bool,
    pub size: u64,
}
