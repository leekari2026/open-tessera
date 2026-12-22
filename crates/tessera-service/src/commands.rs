//! 命令层：界面唯一的后端入口。

use crate::dto::{
    json_to_value, CellInput, CellValueDto, DriverDto, DropTargetInput, DumpInput, EventDto,
    MemoryBudgetDto, AlterStatementDto, ColumnChangeDto, DiagnosticDto, ModifiedTableDto, NavicatImportDto,
    ConnectionImportDto,
    TextFilePreviewDto,
    ProfileDto, ProfileInput, ResultDto, RowsChunkDto, SavedQueryInput, SchemaCompareResult,
    SchemaGraphDto, ScopeDto, ScriptInput, SortKeyInput, SqlParamDto, TableAlterInput, TableChangesInput,
    TableQueryInput, TransferResultDto,
};
use tessera_core::ScheduledTask;
use crate::state::{AppState, Session};
use tessera_core::{
    CollectionInfo, ConnectionProfile, Driver, ExecOptions, SavedQuery, ScriptOptions,
    SearchRequest, SearchResponse, SearchScope, SessionCommand, SessionHandle, Settings, SettingsPatch,
    TableAlter, TableDiff, TableModel, TableQuery, Value,
};
use tessera_sqlparse::{split_statements, Dialect};
use hostshim::State;

fn merge_input(state: &AppState, input: ProfileInput) -> Result<ConnectionProfile, String> {
    let mut profile = match input.id.as_deref() {
        Some(id) => state.profile(id)?,
        None => ConnectionProfile::new(&input.driver, &input.name),
    };
    apply_input(&mut profile, input)?;
    Ok(profile)
}

/// 把连接对话框提交的内容写进连接配置。
///
/// 与存储无关，便于直接测试「读出连接 → 编辑 → 提交」这条回路上字段是否丢失。
fn apply_input(profile: &mut ConnectionProfile, input: ProfileInput) -> Result<(), String> {
    if input.name.trim().is_empty() {
        return Err(String::from("连接名不能为空"));
    }
    profile.driver = input.driver;
    profile.name = input.name;
    profile.host = input.host;
    profile.port = input.port;
    profile.auth = input.auth;
    profile.user = input.user;
    profile.database = input.database;
    profile.read_only = input.read_only;
    profile.autocommit = input.autocommit;
    profile.connection_type = input.connection_type.trim().to_string();
    if profile.connection_type.is_empty() {
        profile.connection_type = String::from("dev");
    }
    if profile.connection_type.len() > 40
        || !profile
            .connection_type
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
    {
        return Err(String::from("连接类型 id 只能包含字母、数字、下划线和连字符"));
    }
    profile.color = input.color.trim().to_string();
    if !profile.color.is_empty() && tessera_core::profile::parse_hex_color(&profile.color).is_none()
    {
        return Err(String::from("连接颜色必须是 #rrggbb 格式"));
    }
    profile.bootstrap_sql = input.bootstrap_sql.trim().to_string();
    profile.group = input.group.trim().to_string();
    profile.hidden_objects = input.hidden_objects;
    profile.keepalive_sec = input.keepalive_sec;
    profile.reconnect_attempts = input.reconnect_attempts;
    profile.bootstrap_ignore_errors = input.bootstrap_ignore_errors;
    profile.transaction_isolation = input.transaction_isolation.trim().to_string();
    profile.overrides = input.overrides;
    if let Some(options) = input.options {
        profile.options = options;
    }
    if let Some(password) = input.password {
        if password.is_empty() {
            profile.clear_password();
        } else {
            profile.set_password(&password);
        }
    }
    profile.use_ssh = input.use_ssh;
    if input.id.is_some() || !input.ssh_host.is_empty() {
        profile.ssh_host = input.ssh_host;
    }
    profile.ssh_port = if input.ssh_port == 0 { 22 } else { input.ssh_port };
    if !input.ssh_user.is_empty() || input.id.is_some() {
        profile.ssh_user = input.ssh_user;
    }
    if !input.ssh_auth.is_empty() {
        profile.ssh_auth = input.ssh_auth;
    }
    if !input.ssh_key_path.is_empty() || input.id.is_some() {
        profile.ssh_key_path = input.ssh_key_path;
    }
    if let Some(password) = input.ssh_password {
        if password.is_empty() {
            profile.clear_ssh_password();
        } else {
            profile.set_ssh_password(&password);
        }
    }
    profile.ssh_save_passphrase = input.ssh_save_passphrase;
    if let Some(passphrase) = input.ssh_passphrase {
        if passphrase.is_empty() || !profile.ssh_save_passphrase {
            profile.clear_ssh_passphrase();
        } else {
            profile.set_ssh_passphrase(&passphrase);
        }
    } else if !profile.ssh_save_passphrase {
        profile.clear_ssh_passphrase();
    }
    profile.ssl_mode = if input.ssl_mode.is_empty() {
        String::from("disable")
    } else {
        input.ssl_mode
    };
    profile.ssl_ca = input.ssl_ca;
    profile.ssl_cert = input.ssl_cert;
    profile.ssl_key = input.ssl_key;
    profile.ssl_cipher = input.ssl_cipher;
    profile.ssl_crl = input.ssl_crl;
    // SSH 与 HTTP 是互斥的两条隧道，勾了新的就关掉旧的。
    profile.use_http = input.use_http;
    if profile.use_http {
        profile.use_ssh = false;
    }
    profile.http_url = input.http_url.trim().to_string();
    profile.http_cache = input.http_cache;
    Ok(())
}

fn send(state: &AppState, conn_id: &str, command: SessionCommand) -> Result<(), String> {
    let sent = state.with_session(conn_id, |session| session.handle.send(command))?;
    if sent {
        Ok(())
    } else {
        Err(String::from("会话已关闭"))
    }
}

#[hostshim::command]
pub fn list_drivers() -> Vec<DriverDto> {
    let registry = tessera_drivers::default_registry();
    registry
        .display_names()
        .into_iter()
        .map(|(name, display_name)| {
            let driver = registry.find(name);
            DriverDto {
                name: name.to_string(),
                display_name: display_name.to_string(),
                default_port: driver.map(|d| d.default_port()).unwrap_or(0),
                supports_tables: driver.map(|d| d.supports_table_browse()).unwrap_or(false),
                supports_editing: driver.map(|d| d.supports_editing()).unwrap_or(false),
                explain_options: driver.map(|d| d.explain_options()).unwrap_or(false),
                supports_locks: driver.map(|d| d.supports_locks()).unwrap_or(false),
                maintenance: driver.map(|d| d.supports_maintenance()).unwrap_or(false),
                tls: driver.map(|d| d.supports_tls()).unwrap_or(false),
                form: driver
                    .map(|d| d.connection_form())
                    .unwrap_or_else(|| tessera_core::ConnectionForm::user_password("")),
                capabilities: crate::debug::simulated_capabilities(
                    driver
                        .map(|d| d.schema_capabilities())
                        .unwrap_or(tessera_core::SchemaCapabilities::NONE),
                )
                .into(),
                alter: driver
                    .map(|d| d.alter_capabilities())
                    .unwrap_or(tessera_core::AlterCapabilities::NONE)
                    .into(),
            }
        })
        .collect()
}

#[hostshim::command]
pub fn list_profiles(state: State<'_, AppState>) -> Result<Vec<ProfileDto>, String> {
    let store = state.profiles()?;
    Ok(store.profiles().iter().map(ProfileDto::from).collect())
}

#[hostshim::command(rename_all = "camelCase")]
pub fn save_profile(
    state: State<'_, AppState>,
    input: ProfileInput,
) -> Result<ProfileDto, String> {
    let profile = merge_input(state.inner(), input)?;
    let dto = ProfileDto::from(&profile);
    let mut store = state.profiles()?;
    store.update(profile);
    store.save().map_err(|e| e.to_string())?;
    Ok(dto)
}

/// 把连接移动到分组（空字符串表示移出分组）。
#[hostshim::command(rename_all = "camelCase")]
pub fn set_profile_group(
    state: State<'_, AppState>,
    profile_id: String,
    group: String,
) -> Result<ProfileDto, String> {
    let mut profile = state.profile(&profile_id)?;
    profile.group = group.trim().to_string();
    let dto = ProfileDto::from(&profile);
    let mut store = state.profiles()?;
    store.update(profile);
    store.save().map_err(|e| e.to_string())?;
    Ok(dto)
}

/// 保存连接的对象过滤名单（隐藏的表 / 视图）。
#[hostshim::command(rename_all = "camelCase")]
pub fn set_profile_hidden(
    state: State<'_, AppState>,
    profile_id: String,
    hidden: Vec<String>,
) -> Result<ProfileDto, String> {
    let mut profile = state.profile(&profile_id)?;
    profile.hidden_objects = hidden;
    let dto = ProfileDto::from(&profile);
    let mut store = state.profiles()?;
    store.update(profile);
    store.save().map_err(|e| e.to_string())?;
    Ok(dto)
}

/// 生成示例库（如果不存在）并保存成一个连接，返回该连接。
#[hostshim::command]
pub fn create_demo_connection(state: State<'_, AppState>) -> Result<ProfileDto, String> {
    let dir = match std::env::var("TESSERA_DATA_DIR") {
        Ok(dir) if !dir.trim().is_empty() => std::path::PathBuf::from(dir),
        _ => dirs::data_dir()
            .unwrap_or_else(|| std::path::PathBuf::from("."))
            .join("tessera"),
    };
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建数据目录失败：{e}"))?;
    let path = dir.join("demo.db");
    if !path.exists() {
        tessera_drivers::sqlite::create_demo_database(&path)
            .map_err(|e| format!("创建示例库失败：{e}"))?;
    }
    let database = path.to_string_lossy().to_string();
    let mut store = state.profiles()?;
    if let Some(existing) = store
        .profiles()
        .iter()
        .find(|profile| profile.driver == "sqlite" && profile.database == database)
    {
        return Ok(ProfileDto::from(existing));
    }
    let mut profile = ConnectionProfile::new("sqlite", "示例数据库");
    profile.database = database;
    let dto = ProfileDto::from(&profile);
    store.update(profile);
    store.save().map_err(|e| e.to_string())?;
    Ok(dto)
}

#[hostshim::command]
pub fn delete_profile(state: State<'_, AppState>, id: String) -> Result<(), String> {
    let mut store = state.profiles()?;
    store.remove(&id);
    store.save().map_err(|e| e.to_string())?;
    // 配置删掉后，钥匙串里的密码条目也得跟着删，不能留成孤儿。
    tessera_core::secret::forget(&id);
    Ok(())
}

/// 导入 Navicat 导出的连接文件（`.ncx`）。
///
/// 密码在 Navicat 侧是 AES-128-CBC 密文，这里解出明文后立刻用本机 DPAPI
/// 重新加密再落盘；解不开的连接仍会导入，只是密码留空并给出提示。
#[hostshim::command(rename_all = "camelCase")]
pub fn import_navicat_ncx(
    state: State<'_, AppState>,
    path: String,
) -> Result<NavicatImportDto, String> {
    let text = std::fs::read_to_string(&path)
        .map_err(|e| format!("读取文件失败（{path}）: {e}"))?;
    let mut result = tessera_core::parse_ncx(&text).map_err(|e| e.to_string())?;

    let mut store = state.profiles()?;
    // 同名连接加序号后缀，避免导入后分不清哪个是新的；
    // 文件内部也可能重名，所以要连已占用的名字一起比较。
    let mut taken: Vec<String> = store.profiles().iter().map(|p| p.name.clone()).collect();
    for profile in &mut result.profiles {
        profile.name = unique_name(&taken, &profile.name);
        taken.push(profile.name.clone());
    }
    // 写入用的副本与回传给前端的清单各自独立，避免一方取走另一方。
    for profile in result.profiles.iter().cloned() {
        store.update(profile);
    }
    store.save().map_err(|e| e.to_string())?;
    Ok(NavicatImportDto::from(result))
}

/// 在已占用的名字里找一个不重名的。
fn unique_name(taken: &[String], name: &str) -> String {
    if !taken.iter().any(|item| item == name) {
        return name.to_string();
    }
    for index in 2..1000 {
        let candidate = format!("{name} ({index})");
        if !taken.iter().any(|item| item == &candidate) {
            return candidate;
        }
    }
    format!("{name} ({})", tessera_core::profile::new_id())
}

/// 把选中的连接导出成 Tessera 连接文件（`.tconn`）。
///
/// 密码默认不导出；勾选包含密码时必须带口令，文件里保存的是加密后的
/// 密码块，明文不会落盘。
#[hostshim::command(rename_all = "camelCase")]
pub fn export_connections(
    state: State<'_, AppState>,
    path: String,
    profile_ids: Vec<String>,
    include_passwords: bool,
    passphrase: Option<String>,
) -> Result<usize, String> {
    if profile_ids.is_empty() {
        return Err(String::from("请选择要导出的连接"));
    }
    let store = state.profiles()?;
    let mut profiles = Vec::with_capacity(profile_ids.len());
    for id in &profile_ids {
        let profile = store
            .get(id)
            .ok_or_else(|| format!("连接不存在: {id}"))?;
        profiles.push(profile.clone());
    }
    let options = tessera_core::ConnectionExportOptions {
        include_passwords,
        passphrase,
    };
    let text =
        tessera_core::export_connections(&profiles, &options).map_err(|e| e.to_string())?;
    std::fs::write(&path, text)
        .map_err(|e| format!("写入文件失败（{path}）: {e}"))?;
    Ok(profiles.len())
}

/// 导入 Tessera 连接文件（`.tconn`）。
///
/// 文件里有加密密码时必须提供口令；导入的连接会重新分配 id 和重名后缀。
#[hostshim::command(rename_all = "camelCase")]
pub fn import_connections(
    state: State<'_, AppState>,
    path: String,
    passphrase: Option<String>,
) -> Result<ConnectionImportDto, String> {
    let text = std::fs::read_to_string(&path)
        .map_err(|e| format!("读取文件失败（{path}）: {e}"))?;
    let mut result =
        tessera_core::import_connections(&text, passphrase.as_deref()).map_err(|e| e.to_string())?;
    if result.needs_passphrase {
        return Ok(ConnectionImportDto::from(result));
    }

    let mut store = state.profiles()?;
    let mut taken: Vec<String> = store.profiles().iter().map(|p| p.name.clone()).collect();
    for profile in &mut result.profiles {
        profile.name = unique_name(&taken, &profile.name);
        taken.push(profile.name.clone());
    }
    for profile in result.profiles.iter().cloned() {
        store.update(profile);
    }
    store.save().map_err(|e| e.to_string())?;
    Ok(ConnectionImportDto::from(result))
}

#[hostshim::command(rename_all = "camelCase")]
pub async fn test_profile(
    state: State<'_, AppState>,
    input: ProfileInput,
) -> Result<String, String> {
    let profile = merge_input(state.inner(), input)?;
    hostshim::async_runtime::spawn_blocking(move || {
        let registry = tessera_drivers::default_registry();
        let mut connection = registry.connect(&profile).map_err(|e| e.to_string())?;
        connection.ping().map_err(|e| e.to_string())?;
        connection.close();
        Ok::<String, String>(format!("连接成功（{}）", profile.driver))
    })
    .await
    .map_err(|e| e.to_string())?
}

fn spawn_session(state: &AppState, profile: ConnectionProfile) -> Result<String, String> {
    tracing::info!(
        driver = %profile.driver,
        host = %profile.host,
        port = profile.port,
        "建立会话"
    );
    let handle = SessionHandle::spawn(profile.clone(), tessera_drivers::default_registry);
    let conn_id = tessera_core::profile::new_id();
    state.sessions()?.insert(
        conn_id.clone(),
        Session {
            handle,
            profile,
        },
    );
    Ok(conn_id)
}

#[hostshim::command(rename_all = "camelCase")]
pub fn connect(state: State<'_, AppState>, profile_id: String) -> Result<String, String> {
    let profile = state.profile(&profile_id)?;
    spawn_session(state.inner(), profile)
}

/// 连接时临时提供未保存的 SSH 密码/口令（连接前弹出的输入框），
/// 只写入本次会话的 profile 副本，不落盘。
#[hostshim::command(rename_all = "camelCase")]
pub fn connect_with_ssh(
    state: State<'_, AppState>,
    profile_id: String,
    ssh_password: Option<String>,
    ssh_passphrase: Option<String>,
) -> Result<String, String> {
    let mut profile = state.profile(&profile_id)?;
    if let Some(password) = ssh_password {
        if !password.is_empty() {
            profile.set_ssh_password(&password);
        }
    }
    if let Some(passphrase) = ssh_passphrase {
        if !passphrase.is_empty() {
            profile.set_ssh_passphrase(&passphrase);
        }
    }
    spawn_session(state.inner(), profile)
}

#[hostshim::command(rename_all = "camelCase")]
pub fn disconnect(state: State<'_, AppState>, conn_id: String) -> Result<(), String> {
    tracing::info!(%conn_id, "断开会话");
    // 调试会话用的是这条连接的配置另开的连接，连接断开后不再保留它。
    crate::debug::forget();
    let mut sessions = state.sessions()?;
    if let Some(session) = sessions.remove(&conn_id) {
        session.handle.close();
    }
    Ok(())
}

/// 单次轮询最多取走的事件条数。
///
/// 会话线程发事件不受前端消费速度约束：几百条语句的脚本、或者前端主线程
/// 正忙着渲染大表格时，队列会积压。一次全取出来会拼成一个巨大的 JSON，
/// 经 IPC 传给 WebView 时可能直接把它撑崩。分页取，剩下的下一轮继续。
const MAX_EVENTS_PER_POLL: usize = 200;

#[hostshim::command(rename_all = "camelCase")]
pub fn poll_events(
    state: State<'_, AppState>,
    conn_id: String,
) -> Result<Vec<EventDto>, String> {
    let mut events = Vec::new();
    state.with_session(&conn_id, |session| {
        while events.len() < MAX_EVENTS_PER_POLL {
            let Some(event) = session.handle.try_recv() else {
                break;
            };
            events.push(EventDto::from(event));
        }
    })?;
    Ok(events)
}

/// 读全部设置。
#[hostshim::command]
pub fn settings_get(state: State<'_, AppState>) -> Result<Settings, String> {
    Ok(state.settings()?.get().clone())
}

/// 部分更新设置并落盘。
#[hostshim::command]
pub fn settings_update(
    state: State<'_, AppState>,
    patch: SettingsPatch,
) -> Result<Settings, String> {
    state
        .settings()?
        .update(patch)
        .map_err(|e| e.to_string())
}

/// 恢复默认设置。
#[hostshim::command]
pub fn settings_reset(state: State<'_, AppState>) -> Result<Settings, String> {
    state.settings()?.reset().map_err(|e| e.to_string())
}

/// 查询执行用的选项（提交策略 / 出错处理），取自全局设置的「查询」页。
///
/// 读不到设置时退回默认值：设置只是偏好，不应该因为它读不出来就挡住执行。
/// 回答「脚本出错怎么办」：stop / retry / skip / ignoreAll。
#[hostshim::command(rename_all = "camelCase")]
pub fn script_error_choice(
    state: State<'_, AppState>,
    conn_id: String,
    choice: String,
) -> Result<bool, String> {
    use tessera_core::exec::ErrorChoice;
    let choice = match choice.as_str() {
        "stop" => ErrorChoice::Stop,
        "retry" => ErrorChoice::Retry,
        "skip" => ErrorChoice::Skip,
        "ignoreAll" => ErrorChoice::IgnoreAll,
        _ => return Err(format!("无法识别的选择：{choice}")),
    };
    state.with_session(&conn_id, |session| {
        session.handle.answer_script_error(choice)
    })
}

/// 编辑器执行的单条语句超时；0 或不读配置时不限制。
fn statement_timeout(state: &AppState) -> Option<std::time::Duration> {
    let seconds = state.settings().ok()?.get().query.statement_timeout_sec;
    (seconds > 0).then(|| std::time::Duration::from_secs(u64::from(seconds)))
}

fn query_exec_options(state: &AppState) -> ExecOptions {
    state
        .settings()
        .map(|store| store.get().query.exec_options())
        .unwrap_or_default()
}

/// 列出保存的查询（收藏优先，然后按更新时间倒序）。
#[hostshim::command]
pub fn list_queries(state: State<'_, AppState>) -> Result<Vec<SavedQuery>, String> {
    Ok(state.queries()?.list())
}

/// 保存一条查询。`id` 为空表示新建。
#[hostshim::command(rename_all = "camelCase")]
pub fn save_query(
    state: State<'_, AppState>,
    input: SavedQueryInput,
) -> Result<SavedQuery, String> {
    let mut store = state.queries()?;
    let query = match input.id.as_deref() {
        Some(id) if !id.is_empty() => {
            let mut existing = store
                .get(id)
                .cloned()
                .ok_or_else(|| format!("查询不存在: {id}"))?;
            existing.name = input.name;
            existing.sql = input.sql;
            existing.folder = input.folder;
            existing.conn_id = input.conn_id;
            existing.namespace = input.namespace;
            existing
        }
        _ => {
            let mut fresh = SavedQuery::new(input.name, input.sql);
            fresh.folder = input.folder;
            fresh.conn_id = input.conn_id;
            fresh.namespace = input.namespace;
            fresh
        }
    };
    store.save(query).map_err(|e| e.to_string())
}

#[hostshim::command(rename_all = "camelCase")]
pub fn delete_query(state: State<'_, AppState>, id: String) -> Result<bool, String> {
    state.queries()?.delete(&id).map_err(|e| e.to_string())
}

#[hostshim::command(rename_all = "camelCase")]
pub fn toggle_query_favorite(
    state: State<'_, AppState>,
    id: String,
) -> Result<Option<bool>, String> {
    state
        .queries()?
        .toggle_favorite(&id)
        .map_err(|e| e.to_string())
}

#[hostshim::command(rename_all = "camelCase")]
pub fn rename_query(
    state: State<'_, AppState>,
    id: String,
    name: String,
) -> Result<bool, String> {
    state
        .queries()?
        .rename(&id, name)
        .map_err(|e| e.to_string())
}

#[hostshim::command(rename_all = "camelCase")]
pub fn move_query(
    state: State<'_, AppState>,
    id: String,
    folder: Option<String>,
) -> Result<bool, String> {
    state
        .queries()?
        .move_to_folder(&id, folder)
        .map_err(|e| e.to_string())
}

/// 计算光标位置的作用域：能看到哪些表、在期待表还是列。
///
/// 补全、诊断、悬停都调这个。解析在 Rust 侧做，前端只管渲染候选。
///
/// 解析器面对的是任意用户输入，任何一处没料到的切片都不该把进程带走：
/// panic 一旦跨过命令边界就会让整个进程退出（日志里的
/// "panic in a function that cannot unwind"），用户看到的是闪退。
/// 这里兜住 panic，退化成「算不出作用域」，前端会自动回落到正则实现。
#[hostshim::command(rename_all = "camelCase")]
pub fn scope_at(
    state: State<'_, AppState>,
    conn_id: String,
    sql: String,
    offset: u32,
) -> Result<Option<ScopeDto>, String> {
    let dialect = state.with_session(&conn_id, |session| {
        Dialect::from_driver(&session.profile.driver)
    })?;
    let parsed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let cst = tessera_sqlparse::cst::parser::parse(&sql, dialect);
        cst.scope_at(offset).map(|scope| ScopeDto::from(&scope))
    }));
    match parsed {
        Ok(scope) => Ok(scope),
        Err(_) => {
            tracing::error!(
                target: "tessera::scope",
                offset,
                sql_len = sql.len(),
                "作用域解析 panic，已降级为无作用域"
            );
            Ok(None)
        }
    }
}

/// 语法诊断：把解析出的错误节点转成可展示的区间与消息。
#[hostshim::command(rename_all = "camelCase")]
pub fn diagnostics(
    state: State<'_, AppState>,
    conn_id: String,
    sql: String,
) -> Result<Vec<DiagnosticDto>, String> {
    let dialect = state.with_session(&conn_id, |session| {
        Dialect::from_driver(&session.profile.driver)
    })?;
    // 解析器面对奇怪的输入可能 panic；跨命令边界的 panic 会直接
    // 中止进程，所以和 `scope_at` 一样兜一层。
    let parsed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let cst = tessera_sqlparse::cst::parser::parse(&sql, dialect);
        cst.diagnostics()
            .iter()
            .map(DiagnosticDto::from)
            .collect::<Vec<_>>()
    }));
    match parsed {
        Ok(diagnostics) => Ok(diagnostics),
        Err(_) => {
            tracing::error!(
                target: "tessera::diagnostics",
                sql_len = sql.len(),
                "语法诊断解析 panic，已降级为空诊断"
            );
            Ok(Vec::new())
        }
    }
}

/// 分块拉取结果行。
///
/// `result_id` 来自 `SessionEvent::ResultReady`。结果集可能已被 LRU 淘汰，
/// 那时返回错误，前端提示「请重新执行查询」。
#[hostshim::command(rename_all = "camelCase")]
pub fn result_rows(
    state: State<'_, AppState>,
    conn_id: String,
    result_id: u64,
    offset: u64,
    limit: u32,
) -> Result<RowsChunkDto, String> {
    state.with_session(&conn_id, |session| {
        session
            .handle
            .result_rows(result_id, offset, limit)
            .map(RowsChunkDto::from)
            .map_err(|err| err.to_string())
    })?
}

/// 释放一个结果集（标签页关闭时调用）。
#[hostshim::command(rename_all = "camelCase")]
pub fn release_result(
    state: State<'_, AppState>,
    conn_id: String,
    result_id: u64,
) -> Result<(), String> {
    state.with_session(&conn_id, |session| {
        session.handle.release_result(result_id);
    })
}

/// 单个单元格可以通过 IPC 查看的最大字节数。
///
/// 十六进制传输会把体积翻倍，再大的值硬塞给 WebView 只会把它卡死；
/// 超过上限的值仍然可以另存为文件（不经过 IPC 传内容）。
const MAX_VIEWABLE_CELL_BYTES: usize = 32 * 1024 * 1024;

/// 读取一个单元格的完整内容。
///
/// 结果事件里的 BLOB 只带前 48 字节的预览；值查看器显示图片、完整 Hex
/// 或复制原文时用这个命令回取。`result_id` 来自 `result` / `resultReady` 事件。
#[hostshim::command(rename_all = "camelCase")]
pub fn result_cell(
    state: State<'_, AppState>,
    conn_id: String,
    result_id: u64,
    row: u64,
    column: usize,
) -> Result<CellValueDto, String> {
    state.with_session(&conn_id, |session| {
        let value = session
            .handle
            .result_cell(result_id, row, column)
            .map_err(|err| err.to_string())?;
        if value.size_bytes() > MAX_VIEWABLE_CELL_BYTES {
            return Err(format!(
                "该值有 {} MB，超过查看上限（32 MB）；请使用「另存为」导出到文件",
                value.size_bytes() / (1024 * 1024)
            ));
        }
        Ok(CellValueDto::from(&value))
    })?
}

/// 把一个单元格的完整内容写入文件：BLOB 按原始字节，文本按 UTF-8。
///
/// 内容不经过 IPC 传输，所以没有大小上限。返回写入的字节数。
#[hostshim::command(rename_all = "camelCase")]
pub fn save_result_cell(
    state: State<'_, AppState>,
    conn_id: String,
    result_id: u64,
    row: u64,
    column: usize,
    path: String,
) -> Result<u64, String> {
    if path.trim().is_empty() {
        return Err(String::from("未选择保存位置"));
    }
    let bytes = state.with_session(&conn_id, |session| {
        let value = session
            .handle
            .result_cell(result_id, row, column)
            .map_err(|err| err.to_string())?;
        Ok::<_, String>(match value {
            Value::Blob(bytes) => bytes,
            Value::Text(text) => text.into_bytes(),
            Value::Null => Vec::new(),
            other => other.display().into_bytes(),
        })
    })??;
    std::fs::write(&path, &bytes).map_err(|err| format!("写入文件失败：{err}"))?;
    Ok(bytes.len() as u64)
}

#[hostshim::command(rename_all = "camelCase")]
pub fn namespaces(state: State<'_, AppState>, conn_id: String) -> Result<(), String> {
    send(state.inner(), &conn_id, SessionCommand::Namespaces)
}

#[hostshim::command(rename_all = "camelCase")]
pub fn schema(
    state: State<'_, AppState>,
    conn_id: String,
    namespace: Option<String>,
) -> Result<(), String> {
    send(state.inner(), &conn_id, SessionCommand::Schema { namespace })
}

/// 对比两个 schema 的结构，返回差异与迁移脚本。
///
/// 只支持同驱动之间对比：跨方言的类型无法可靠判断等价。
#[hostshim::command(rename_all = "camelCase")]
pub fn compare_schemas(
    state: State<'_, AppState>,
    source_conn: String,
    source_namespace: Option<String>,
    target_conn: String,
    target_namespace: Option<String>,
) -> Result<SchemaCompareResult, String> {
    let (source_driver, target_driver) = (
        state.with_session(&source_conn, |session| session.profile.driver.clone())?,
        state.with_session(&target_conn, |session| session.profile.driver.clone())?,
    );
    if source_driver != target_driver {
        return Err(format!(
            "只支持同类型数据库对比：{source_driver} 与 {target_driver} 的类型系统不同，无法可靠判断等价"
        ));
    }
    if source_conn == target_conn && source_namespace == target_namespace {
        return Err(String::from("源和目标是同一个库，请选择不同的库或模式"));
    }

    let source = read_schema_models(state.inner(), &source_conn, source_namespace)?;
    let target = read_schema_models(state.inner(), &target_conn, target_namespace)?;
    let diff = tessera_core::diff_schemas(&source, &target);

    let applier: Box<dyn tessera_core::AlterApplier> = match source_driver.as_str() {
        "mysql" => Box::new(tessera_core::alter::MySqlApplier),
        "postgres" => Box::new(tessera_core::alter::PostgresApplier),
        "sqlite" => Box::new(tessera_core::alter::SqliteApplier),
        "clickhouse" => Box::new(tessera_core::alter::ClickHouseApplier),
        other => return Err(format!("{other} 不支持结构对比")),
    };
    let plan = tessera_core::plan_migration(&diff, applier.as_ref());
    let script = tessera_core::render_script(&plan);

    Ok(SchemaCompareResult {
        added_tables: diff
            .added_tables
            .iter()
            .map(|table| table.name.clone())
            .collect(),
        removed_tables: diff.removed_tables.clone(),
        modified_tables: diff
            .modified_tables
            .iter()
            .map(|change| {
                let before = source.iter().find(|table| table.name == change.table);
                let after = target.iter().find(|table| table.name == change.table);
                ModifiedTableDto {
                    table: change.table.clone(),
                    added_columns: change
                        .diff
                        .columns
                        .added
                        .iter()
                        .map(|column| column.name.clone())
                        .collect(),
                    removed_columns: change.diff.columns.removed.clone(),
                    modified_columns: change
                        .diff
                        .columns
                        .modified
                        .iter()
                        .map(|item| {
                            let mut fields = Vec::new();
                            let changes = &item.changes;
                            if changes.type_name.is_some() {
                                fields.push(String::from("类型"));
                            }
                            if changes.not_null.is_some() {
                                fields.push(String::from("可空"));
                            }
                            if changes.default.is_some() {
                                fields.push(String::from("默认值"));
                            }
                            if changes.comment.is_some() {
                                fields.push(String::from("注释"));
                            }
                            if changes.auto_increment.is_some() {
                                fields.push(String::from("自增"));
                            }
                            if changes.collation.is_some() {
                                fields.push(String::from("排序规则"));
                            }
                            ColumnChangeDto {
                                name: item.name.clone(),
                                before_type: before
                                    .and_then(|table| {
                                        table.columns.iter().find(|column| column.name == item.name)
                                    })
                                    .map(|column| column.type_name.clone()),
                                after_type: after
                                    .and_then(|table| {
                                        table.columns.iter().find(|column| column.name == item.name)
                                    })
                                    .map(|column| column.type_name.clone()),
                                fields,
                            }
                        })
                        .collect(),
                    primary_key_changed: change.diff.primary_key.is_some(),
                    added_indexes: change
                        .diff
                        .indexes
                        .added
                        .iter()
                        .map(|index| index.name.clone())
                        .collect(),
                    removed_indexes: change.diff.indexes.removed.clone(),
                    added_foreign_keys: change
                        .diff
                        .foreign_keys
                        .added
                        .iter()
                        .map(|fk| {
                            fk.name.clone().unwrap_or_else(|| {
                                format!("{} → {}", fk.columns.join(","), fk.ref_table)
                            })
                        })
                        .collect(),
                    removed_foreign_keys: change.diff.foreign_keys.removed.clone(),
                    added_uniques: change
                        .diff
                        .uniques
                        .added
                        .iter()
                        .map(|unique| {
                            unique
                                .name
                                .clone()
                                .unwrap_or_else(|| unique.columns.join(","))
                        })
                        .collect(),
                    removed_uniques: change.diff.uniques.removed.clone(),
                    comment_changed: change.diff.comment.is_some(),
                }
            })
            .collect(),
        problems: plan.problems.clone(),
        script,
    })
}

/// 读一个 schema 下全部表的结构模型。
///
/// 用**独立连接**而不是复用会话：会话的事件通道是前端 `poll_events` 在读，
/// 这里同步等事件会把用户该收到的 schema/columns 事件吞掉。
/// 对比是低频操作，多开一条连接比抢事件安全。
fn read_schema_models(
    state: &AppState,
    conn_id: &str,
    namespace: Option<String>,
) -> Result<Vec<TableModel>, String> {
    let profile_id = state.with_session(conn_id, |session| session.profile.id.clone())?;
    let profile = state.profile(&profile_id)?;
    let registry = tessera_drivers::default_registry();
    let mut conn = registry.connect(&profile).map_err(|e| e.to_string())?;

    let tables = conn
        .schema_in(namespace.as_deref())
        .map_err(|e| e.to_string())?;

    let mut models = Vec::with_capacity(tables.len());
    for table in tables {
        if table.kind != tessera_core::TableKind::Table {
            continue;
        }
        match conn.table_model(namespace.as_deref(), &table.name) {
            Ok(model) => models.push(model),
            // 单张表读不到不中断整体对比：某些对象可能需要更高权限。
            Err(_) => continue,
        }
    }
    conn.close();
    Ok(models)
}

/// 比较两张表的数据，生成同步计划。
///
/// 只生成 SQL，不执行——用户先看差异再决定。
#[hostshim::command(rename_all = "camelCase")]
pub fn diff_table_data(
    state: State<'_, AppState>,
    source_conn: String,
    source_namespace: Option<String>,
    source_table: String,
    target_conn: String,
    target_namespace: Option<String>,
    target_table: String,
) -> Result<tessera_core::SyncPlan, String> {
    let (driver_name, _) = state.with_session(&source_conn, |session| {
        (session.profile.driver.clone(), ())
    })?;
    let registry = tessera_drivers::default_registry();
    let driver = registry
        .find(&driver_name)
        .ok_or_else(|| format!("未找到驱动: {driver_name}"))?;

    // 读两边的列与主键。
    let (source_columns, source_pk) = read_columns_and_pk(
        state.inner(),
        &source_conn,
        source_namespace.clone(),
        source_table.clone(),
    )?;
    let (target_columns, target_pk) = read_columns_and_pk(
        state.inner(),
        &target_conn,
        target_namespace.clone(),
        target_table.clone(),
    )?;

    if source_pk.is_empty() || target_pk.is_empty() {
        let mut plan = tessera_core::SyncPlan::default();
        plan.problems.push(String::from(
            "两张表都必须有主键才能比较。没有主键无法可靠配对行。",
        ));
        return Ok(plan);
    }

    // 用目标表的列做基准：同步是「把目标改成源的样子」，
    // 目标不存在的列没法写进去。
    let columns = target_columns.clone();

    // 源表缺少目标表的列时，读源会报「未知列」。先检查，
    // 缺列的直接报问题，而不是让 SQL 报一个看不懂的错。
    let missing: Vec<&String> = columns
        .iter()
        .filter(|name| !source_columns.contains(name))
        .collect();
    if !missing.is_empty() {
        let mut plan = tessera_core::SyncPlan::default();
        plan.problems.push(format!(
            "源表缺少这些列，无法同步：{}",
            missing
                .iter()
                .map(|name| name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ));
        return Ok(plan);
    }

    let source_rows = read_all_rows(
        state.inner(),
        &source_conn,
        source_namespace,
        &source_table,
        &columns,
    )?;
    let target_rows = read_all_rows(
        state.inner(),
        &target_conn,
        target_namespace,
        &target_table,
        &columns,
    )?;

    Ok(tessera_core::diff_rows(
        driver,
        &target_table,
        &columns,
        &target_pk,
        &source_rows,
        &target_rows,
    ))
}

/// 读列名与主键列名。
fn read_columns_and_pk(
    state: &AppState,
    conn_id: &str,
    namespace: Option<String>,
    table: String,
) -> Result<(Vec<String>, Vec<String>), String> {
    let columns = {
        let mut sessions = state.sessions()?;
        let session = sessions
            .get_mut(conn_id)
            .ok_or_else(|| format!("连接未建立: {conn_id}"))?;
        let (tx, rx) = std::sync::mpsc::channel();
        session.handle.send(SessionCommand::ColumnsNow {
            namespace: namespace.clone(),
            table: table.clone(),
            reply: tx,
        });
        drop(sessions);
        rx.recv_timeout(std::time::Duration::from_secs(30))
            .map_err(|_| String::from("读取列超时"))?
            .map_err(|e| e.to_string())?
    };
    let names = columns.iter().map(|c| c.name.clone()).collect();
    let pk = columns
        .iter()
        .filter(|c| c.primary_key)
        .map(|c| c.name.clone())
        .collect();
    Ok((names, pk))
}

/// 读整张表的数据（按给定列顺序）。
fn read_all_rows(
    state: &AppState,
    conn_id: &str,
    namespace: Option<String>,
    table: &str,
    columns: &[String],
) -> Result<Vec<Vec<tessera_core::Value>>, String> {
    let (driver_name, database) = state.with_session(conn_id, |session| {
        (session.profile.driver.clone(), session.profile.database.clone())
    })?;
    let registry = tessera_drivers::default_registry();
    let driver = registry
        .find(&driver_name)
        .ok_or_else(|| format!("未找到驱动: {driver_name}"))?;

    let column_list = columns
        .iter()
        .map(|name| driver.quote_ident(name))
        .collect::<Vec<_>>()
        .join(", ");
    let ns = driver.namespace_or_database(namespace.as_deref(), &database);
    let sql = format!(
        "SELECT {column_list} FROM {}",
        driver.qualified(ns, table)
    );

    let result = run_search_query(state, conn_id, &sql)?;
    Ok(result.rows)
}

/// 数据剖析：对一张表的每一列算统计。
///
/// 每列一次查询（`profile_sql` 已经把该项统计合并成一条），
/// 所以 N 列就是 N 次往返。表列很多时用户要等一会儿，但比每项一条快得多。
#[hostshim::command(rename_all = "camelCase", async)]
pub fn profile_table(
    state: State<'_, AppState>,
    conn_id: String,
    namespace: Option<String>,
    table: String,
    options: tessera_core::ProfileOptions,
) -> Result<Vec<tessera_core::ColumnProfile>, String> {
    let (driver_name, database) = state.with_session(&conn_id, |session| {
        (session.profile.driver.clone(), session.profile.database.clone())
    })?;
    let registry = tessera_drivers::default_registry();
    let driver = registry
        .find(&driver_name)
        .ok_or_else(|| format!("未找到驱动: {driver_name}"))?;
    let ns = driver.namespace_or_database(namespace.as_deref(), &database);

    let columns = {
        let mut sessions = state.sessions()?;
        let session = sessions
            .get_mut(&conn_id)
            .ok_or_else(|| format!("连接未建立: {conn_id}"))?;
        let (tx, rx) = std::sync::mpsc::channel();
        session.handle.send(SessionCommand::ColumnsNow {
            namespace: namespace.clone(),
            table: table.clone(),
            reply: tx,
        });
        drop(sessions);
        rx.recv_timeout(std::time::Duration::from_secs(30))
            .map_err(|_| String::from("读取列超时"))?
            .map_err(|e| e.to_string())?
    };

    let mut profiles = Vec::with_capacity(columns.len());
    for column in columns {
        let sql = tessera_core::profile_sql(driver, ns, &table, &column, options);
        let result = run_search_query(state.inner(), &conn_id, &sql)?;

        let mut profile = tessera_core::ColumnProfile {
            column: column.name.clone(),
            type_name: column.type_name.clone(),
            ..tessera_core::ColumnProfile::default()
        };
        if let Some(row) = result.rows.first() {
            // 列顺序与 profile_sql 里 parts 的顺序一致。
            let mut at = 0usize;
            profile.total = as_u64(row.get(at));
            at += 1;
            if options.counts {
                profile.non_null = as_u64(row.get(at));
                profile.nulls = profile.total.saturating_sub(profile.non_null);
                at += 1;
            }
            if options.distinct {
                profile.distinct = Some(as_u64(row.get(at)));
                at += 1;
            }
            if options.numeric {
                profile.min = row.get(at).map(|value| value.display());
                profile.max = row.get(at + 1).map(|value| value.display());
                // 只有数值列有 AVG。
                if row.len() > at + 2 {
                    profile.avg = row.get(at + 2).map(|value| value.display());
                }
            }
        }

        if options.top_values {
            let top_sql = tessera_core::top_values_sql(
                driver,
                ns,
                &table,
                &column,
                options.top_n.max(1),
            );
            if let Ok(top_result) = run_search_query(state.inner(), &conn_id, &top_sql) {
                for row in top_result.rows {
                    if row.len() >= 2 {
                        profile.top.push((row[0].display(), as_u64(row.get(1))));
                    }
                }
            }
        }

        profiles.push(profile);
    }
    Ok(profiles)
}

/// 在会话里跑一条查询并同步等结果（走 reply 通道，不碰事件）。
fn run_search_query(
    state: &AppState,
    conn_id: &str,
    sql: &str,
) -> Result<tessera_core::QueryResult, String> {
    let mut sessions = state.sessions()?;
    let session = sessions
        .get_mut(conn_id)
        .ok_or_else(|| format!("连接未建立: {conn_id}"))?;
    let (tx, rx) = std::sync::mpsc::channel();
    session.handle.send(SessionCommand::SearchQuery {
        sql: sql.to_string(),
        reply: tx,
    });
    drop(sessions);
    rx.recv_timeout(std::time::Duration::from_secs(120))
        .map_err(|_| String::from("查询超时"))?
        .map_err(|e| e.to_string())
}

/// 分组面板的统计查询：同步返回结果，不走事件。
///
/// 只接受单条 SELECT：这条 SQL 由前端按列名拼出来，这里再拦一道，
/// 避免面板被用来执行写操作。会话正忙时排队，超过 120 秒按超时处理。
#[hostshim::command(rename_all = "camelCase", async)]
pub fn group_query(
    state: State<'_, AppState>,
    conn_id: String,
    sql: String,
    namespace: Option<String>,
) -> Result<ResultDto, String> {
    let statements = split_statements(&sql, Dialect::Generic);
    let is_single_query = matches!(
        statements.as_slice(),
        [statement] if statement.kind == tessera_sqlparse::StatementKind::Query
    );
    if !is_single_query {
        return Err(String::from("分组统计只接受单条 SELECT 语句"));
    }
    let mut sessions = state.sessions()?;
    let session = sessions
        .get_mut(&conn_id)
        .ok_or_else(|| format!("连接未建立: {conn_id}"))?;
    let (tx, rx) = std::sync::mpsc::channel();
    session.handle.send(SessionCommand::GroupQuery {
        sql,
        namespace,
        reply: tx,
    });
    drop(sessions);
    let result = rx
        .recv_timeout(std::time::Duration::from_secs(120))
        .map_err(|_| String::from("查询超时：连接可能正在执行其他语句"))?
        .map_err(|e| e.to_string())?;
    Ok(ResultDto::from(&result))
}

fn as_u64(value: Option<&tessera_core::Value>) -> u64 {
    match value {
        Some(tessera_core::Value::Integer(number)) => (*number).max(0) as u64,
        Some(tessera_core::Value::Real(number)) => number.max(0.0) as u64,
        _ => 0,
    }
}

/// 整库结构（ER 图）：表、列、主键和外键关系。
///
/// 会话正忙时排队，超过 120 秒按超时处理。
#[hostshim::command(rename_all = "camelCase", async)]
pub fn schema_graph(
    state: State<'_, AppState>,
    conn_id: String,
    namespace: Option<String>,
) -> Result<SchemaGraphDto, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    let sent = state.with_session(&conn_id, |session| {
        session.handle.send(SessionCommand::SchemaGraph {
            namespace,
            reply: tx,
        })
    })?;
    if !sent {
        return Err(format!("连接已断开: {conn_id}"));
    }
    let graph = rx
        .recv_timeout(std::time::Duration::from_secs(120))
        .map_err(|_| String::from("读取整库结构超时：连接可能正在执行其他语句"))?
        .map_err(|e| e.to_string())?;
    Ok(SchemaGraphDto::from(&*graph))
}

/// 提取 SQL 里的参数占位符。
///
/// 返回去重后的参数名与每个的位置，前端据此弹绑定对话框。
#[hostshim::command(rename_all = "camelCase")]
pub fn sql_params(
    conn_id: String,
    sql: String,
    state: State<'_, AppState>,
) -> Result<Vec<SqlParamDto>, String> {
    let dialect = state.with_session(&conn_id, |session| {
        Dialect::from_driver(&session.profile.driver)
    })?;
    let tokens = tessera_sqlparse::cst::lexer::tokenize(&sql, dialect);
    let found = tessera_sqlparse::params::extract(&sql, &tokens, dialect);
    Ok(found
        .into_iter()
        .map(|param| SqlParamDto {
            name: param.name,
            style: match param.style {
                tessera_sqlparse::params::ParameterStyle::Colon => "colon",
                tessera_sqlparse::params::ParameterStyle::At => "at",
                tessera_sqlparse::params::ParameterStyle::Dollar => "dollar",
            }
            .to_string(),
            start: param.start,
            end: param.end,
        })
        .collect())
}

/// 全局搜索：对象名 + 数据内容。
///
/// 对象名在内存里匹配（目录已经在会话缓存里）；数据内容生成 SQL 查库，
/// 且只查用户显式选中的表。结果总数受 `request.limit` 限制。
#[hostshim::command(rename_all = "camelCase", async)]
pub fn search(
    state: State<'_, AppState>,
    conn_id: String,
    request: SearchRequest,
) -> Result<SearchResponse, String> {
    let query = request.query.trim().to_string();
    if query.is_empty() {
        return Ok(SearchResponse::default());
    }
    let limit = request.limit.max(1);

    let mut hits = Vec::new();
    let mut truncated = false;
    let mut catalog: Vec<tessera_core::TableCatalog> = Vec::new();

    let wants_names = matches!(request.scope, SearchScope::Names | SearchScope::Both);
    let wants_data = matches!(request.scope, SearchScope::Data | SearchScope::Both)
        && !request.tables.is_empty();

    // 对象名搜索与数据搜索都需要目录（数据搜索还要用目录里的列生成 SQL）。
    if wants_names || wants_data {
        let loaded = {
            let mut sessions = state.sessions()?;
            let session = sessions
                .get_mut(&conn_id)
                .ok_or_else(|| format!("连接未建立: {conn_id}"))?;
            // 用 reply 通道读目录，不碰事件通道。
            let (tx, rx) = std::sync::mpsc::channel();
            session.handle.send(SessionCommand::CatalogNow {
                namespace: None,
                reply: tx,
            });
            drop(sessions);
            rx.recv_timeout(std::time::Duration::from_secs(30))
                .map_err(|_| String::from("读取目录超时"))?
                .map_err(|e| e.to_string())?
        };
        catalog = loaded.0;
    }

    if wants_names {
        let (found, cut) = tessera_core::search_names(
            &catalog,
            &query,
            request.case_sensitive,
            request.match_mode,
            request.kinds,
            limit,
        );
        hits = found;
        truncated = cut;
    }

    // 数据搜索：只查选中的表；命中数已经到上限就不再查库。
    if wants_data && !truncated && hits.len() < limit {
        let (driver_name, database) = state.with_session(&conn_id, |session| {
            (session.profile.driver.clone(), session.profile.database.clone())
        })?;
        let registry = tessera_drivers::default_registry();
        let driver = registry
            .find(&driver_name)
            .ok_or_else(|| format!("未找到驱动: {driver_name}"))?;

        'tables: for table_name in &request.tables {
            let table = catalog
                .iter()
                .find(|item| &item.table.name == table_name)
                .cloned();
            let Some(table) = table else { continue };
            let Some(sql) = tessera_core::data_search_sql(
                driver,
                driver.namespace_or_database(None, &database),
                &table,
                &query,
                request.match_mode,
                request.case_sensitive,
                request.rows_per_table,
            ) else {
                continue;
            };

            let result = {
                let mut sessions = state.sessions()?;
                let session = sessions
                    .get_mut(&conn_id)
                    .ok_or_else(|| format!("连接未建立: {conn_id}"))?;
                let (tx, rx) = std::sync::mpsc::channel();
                session.handle.send(SessionCommand::SearchQuery {
                    sql,
                    reply: tx,
                });
                drop(sessions);
                rx.recv_timeout(std::time::Duration::from_secs(60))
                    .map_err(|_| String::from("数据搜索超时"))?
                    .map_err(|e| e.to_string())?
            };

            // 把每行转成命中项。
            for row in result.rows {
                // 找到第一个命中搜索词的列。
                let mut hit_column = None;
                for (index, value) in row.iter().enumerate() {
                    let text = value.display();
                    let lower = text.to_lowercase();
                    let needle = if request.case_sensitive {
                        query.clone()
                    } else {
                        query.to_lowercase()
                    };
                    let haystack = if request.case_sensitive { text.clone() } else { lower };
                    let matched = match request.match_mode {
                        tessera_core::SearchMatchMode::Contains => haystack.contains(&needle),
                        tessera_core::SearchMatchMode::Prefix => haystack.starts_with(&needle),
                    };
                    if matched {
                        hit_column = Some((index, text));
                        break;
                    }
                }
                let Some((index, text)) = hit_column else { continue };
                if hits.len() >= limit {
                    truncated = true;
                    break 'tables;
                }
                hits.push(tessera_core::SearchHit::Row {
                    table: table_name.clone(),
                    column: result
                        .columns
                        .get(index)
                        .map(|c| c.name.clone())
                        .unwrap_or_default(),
                    key: None,
                    preview: text.chars().take(80).collect(),
                });
            }
        }
    }

    Ok(SearchResponse { hits, truncated })
}

/// 读一张表的完整结构模型（列 + 主键 + 索引 + 外键 + 检查 + 触发器）。
#[hostshim::command(rename_all = "camelCase", async)]
pub fn table_model(    state: State<'_, AppState>,
    conn_id: String,
    namespace: Option<String>,
    table: String,
) -> Result<TableModel, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    // 结构模型要独占连接，走会话命令拿不到返回值，这里直接投递并等待。
    {
        let sessions = state.sessions()?;
        let session = sessions
            .get(&conn_id)
            .ok_or_else(|| format!("连接未建立: {conn_id}"))?;
        if !session.handle.send(SessionCommand::TableModel {
            namespace,
            table,
            reply: tx,
        }) {
            return Err(String::from("会话已关闭"));
        }
    }
    rx.recv_timeout(std::time::Duration::from_secs(30))
        .map_err(|_| String::from("读取表结构超时"))?
        .map(|model| *model)
        .map_err(|e| e.to_string())
}

/// 对象依赖：使用（我依赖谁）/ 被使用（谁依赖我，DROP 时会被牵连）。
#[hostshim::command(rename_all = "camelCase", async)]
pub fn object_dependencies(
    state: State<'_, AppState>,
    conn_id: String,
    namespace: Option<String>,
    object: String,
) -> Result<tessera_core::dependency::ObjectDependencies, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    let sent = state.with_session(&conn_id, |session| {
        session.handle.send(SessionCommand::ObjectDependencies {
            namespace,
            object,
            reply: tx,
        })
    })?;
    if !sent {
        return Err(format!("连接已断开: {conn_id}"));
    }
    rx.recv_timeout(std::time::Duration::from_secs(30))
        .map_err(|_| String::from("读取对象依赖超时：连接可能正在执行其他语句"))?
        .map_err(|e| e.to_string())
}

/// 同步读取表的 DDL（信息窗格内联展示）。`ddl` 命令是通知式弹窗，不返回内容。
#[hostshim::command(rename_all = "camelCase", async)]
pub fn table_ddl(
    state: State<'_, AppState>,
    conn_id: String,
    namespace: Option<String>,
    table: String,
) -> Result<String, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    let sent = state.with_session(&conn_id, |session| {
        session
            .handle
            .send(SessionCommand::TableDdl {
                namespace,
                table,
                reply: tx,
            })
    })?;
    if !sent {
        return Err(format!("连接已断开: {conn_id}"));
    }
    rx.recv_timeout(std::time::Duration::from_secs(30))
        .map_err(|_| String::from("读取 DDL 超时：连接可能正在执行其他语句"))?
        .map_err(|e| e.to_string())
}

/// 读无模式集合的概要：文档数、数据大小、存储大小与索引。
///
/// 只对 MongoDB 这类命令式驱动有意义；普通 SQL 驱动会返回「不支持」。
#[hostshim::command(rename_all = "camelCase", async)]
pub fn collection_info(
    state: State<'_, AppState>,
    conn_id: String,
    namespace: Option<String>,
    collection: String,
) -> Result<CollectionInfo, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    {
        let sessions = state.sessions()?;
        let session = sessions
            .get(&conn_id)
            .ok_or_else(|| format!("连接未建立: {conn_id}"))?;
        if !session.handle.send(SessionCommand::CollectionInfo {
            namespace,
            collection,
            reply: tx,
        }) {
            return Err(String::from("会话已关闭"));
        }
    }
    rx.recv_timeout(std::time::Duration::from_secs(30))
        .map_err(|_| String::from("读取集合信息超时"))?
        .map_err(|e| e.to_string())
}

/// 当前库各表的存储统计（大小、行数），对应 DBeaver 导航器的对象统计。
/// 驱动不支持时返回空列表，界面不显示大小列。
#[hostshim::command(rename_all = "camelCase", async)]
pub fn table_stats(
    state: State<'_, AppState>,
    conn_id: String,
    namespace: Option<String>,
) -> Result<Vec<tessera_core::driver::TableStat>, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    {
        let sessions = state.sessions()?;
        let session = sessions
            .get(&conn_id)
            .ok_or_else(|| format!("连接未建立: {conn_id}"))?;
        if !session.handle.send(SessionCommand::TableStats {
            namespace,
            reply: tx,
        }) {
            return Err(String::from("会话已关闭"));
        }
    }
    rx.recv_timeout(std::time::Duration::from_secs(30))
        .map_err(|_| String::from("读取表统计超时"))?
        .map_err(|e| e.to_string())
}

/// 按 diff 执行结构变更。返回实际执行的语句。
#[hostshim::command(rename_all = "camelCase", async)]
pub fn apply_table_diff(
    state: State<'_, AppState>,
    conn_id: String,
    namespace: Option<String>,
    table: String,
    diff: TableDiff,
) -> Result<Vec<String>, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    {
        let sessions = state.sessions()?;
        let session = sessions
            .get(&conn_id)
            .ok_or_else(|| format!("连接未建立: {conn_id}"))?;
        if !session.handle.send(SessionCommand::ApplyDiff {
            namespace,
            table,
            diff: Box::new(diff),
            reply: tx,
        }) {
            return Err(String::from("会话已关闭"));
        }
    }
    rx.recv_timeout(std::time::Duration::from_secs(120))
        .map_err(|_| String::from("执行结构变更超时"))?
        .map_err(|e| e.to_string())
}

/// 预览新建表会生成哪些语句，不执行。
#[hostshim::command(rename_all = "camelCase")]
pub fn preview_create_table(
    state: State<'_, AppState>,
    conn_id: String,
    model: TableModel,
) -> Result<Vec<AlterStatementDto>, String> {
    let driver = state.with_session(&conn_id, |session| session.profile.driver.clone())?;
    let applier = tessera_core::alter::create::applier_for(&driver)
        .ok_or_else(|| format!("{driver} 不支持新建表"))?;
    let statements =
        tessera_core::alter::create::create_table_statements(applier.as_ref(), &model, true)?;
    Ok(statements
        .into_iter()
        .map(|sql| AlterStatementDto {
            phase: String::from("建表"),
            sql,
        })
        .collect())
}

/// 新建表：生成 CREATE TABLE 并执行，返回实际执行的语句。
#[hostshim::command(rename_all = "camelCase", async)]
pub fn create_table(
    state: State<'_, AppState>,
    conn_id: String,
    model: TableModel,
) -> Result<Vec<String>, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    {
        let sessions = state.sessions()?;
        let session = sessions
            .get(&conn_id)
            .ok_or_else(|| format!("连接未建立: {conn_id}"))?;
        if !session.handle.send(SessionCommand::CreateTable {
            model: Box::new(model),
            reply: tx,
        }) {
            return Err(String::from("会话已关闭"));
        }
    }
    rx.recv_timeout(std::time::Duration::from_secs(120))
        .map_err(|_| String::from("新建表超时"))?
        .map_err(|e| e.to_string())
}

/// 预览 diff 会生成哪些语句，不执行。
#[hostshim::command(rename_all = "camelCase", async)]
pub fn preview_table_diff(
    state: State<'_, AppState>,
    conn_id: String,
    namespace: Option<String>,
    table: String,
    diff: TableDiff,
) -> Result<Vec<AlterStatementDto>, String> {
    // 交给会话线程：SQLite 重建表要读当前模型，命令层拿不到连接。
    let (tx, rx) = std::sync::mpsc::channel();
    {
        let sessions = state.sessions()?;
        let session = sessions
            .get(&conn_id)
            .ok_or_else(|| format!("连接未建立: {conn_id}"))?;
        if !session.handle.send(SessionCommand::PreviewDiff {
            namespace,
            table,
            diff: Box::new(diff),
            reply: tx,
        }) {
            return Err(String::from("会话已关闭"));
        }
    }
    let statements = rx
        .recv_timeout(std::time::Duration::from_secs(120))
        .map_err(|_| String::from("预览结构变更超时"))?
        .map_err(|e| e.to_string())?;
    Ok(statements
        .into_iter()
        .map(|statement| AlterStatementDto {
            phase: statement.phase.label().to_string(),
            sql: statement.sql,
        })
        .collect())
}

/// 读表的外键关系。结果通过 `foreignKeys` 事件回传。
#[hostshim::command(rename_all = "camelCase")]
pub fn foreign_keys(
    state: State<'_, AppState>,
    conn_id: String,
    namespace: Option<String>,
    table: String,
) -> Result<(), String> {
    send(
        state.inner(),
        &conn_id,
        SessionCommand::ForeignKeys { namespace, table },
    )
}

#[hostshim::command(rename_all = "camelCase")]
pub fn columns(
    state: State<'_, AppState>,
    conn_id: String,
    namespace: Option<String>,
    table: String,
) -> Result<(), String> {
    send(
        state.inner(),
        &conn_id,
        SessionCommand::Columns { namespace, table },
    )
}

#[hostshim::command(rename_all = "camelCase")]
pub fn databases(state: State<'_, AppState>, conn_id: String) -> Result<(), String> {
    send(state.inner(), &conn_id, SessionCommand::Databases)
}

#[hostshim::command(rename_all = "camelCase")]
pub fn use_database(
    state: State<'_, AppState>,
    conn_id: String,
    database: String,
) -> Result<(), String> {
    send(
        state.inner(),
        &conn_id,
        SessionCommand::UseDatabase { database },
    )
}

#[hostshim::command(rename_all = "camelCase")]
pub fn redis_key(
    state: State<'_, AppState>,
    conn_id: String,
    namespace: Option<String>,
    key: String,
) -> Result<(), String> {
    send(
        state.inner(),
        &conn_id,
        SessionCommand::KeyDetail { namespace, key },
    )
}

#[hostshim::command(rename_all = "camelCase")]
pub fn connection_info(state: State<'_, AppState>, conn_id: String) -> Result<(), String> {
    send(state.inner(), &conn_id, SessionCommand::ConnectionInfo)
}

#[hostshim::command(rename_all = "camelCase")]
pub fn catalog(
    state: State<'_, AppState>,
    conn_id: String,
    namespace: Option<String>,
) -> Result<(), String> {
    send(
        state.inner(),
        &conn_id,
        SessionCommand::Catalog { namespace },
    )
}

#[hostshim::command(rename_all = "camelCase")]
pub fn ddl(
    state: State<'_, AppState>,
    conn_id: String,
    namespace: Option<String>,
    table: String,
) -> Result<(), String> {
    send(
        state.inner(),
        &conn_id,
        SessionCommand::Ddl { namespace, table },
    )
}

/// 打开表数据页：第 1 条语句取总行数，第 2 条取当前页。
///
/// `query` 里的筛选与排序会下推到 SQL，而不是在前端内存里过滤。
#[hostshim::command(rename_all = "camelCase", async)]
pub fn load_table(
    state: State<'_, AppState>,
    conn_id: String,
    namespace: Option<String>,
    table: String,
    limit: usize,
    offset: usize,
    query: Option<TableQueryInput>,
) -> Result<usize, String> {
    let (driver_name, overrides) = state.with_session(&conn_id, |session| {
        (
            session.profile.driver.clone(),
            session.profile.overrides.clone(),
        )
    })?;
    let registry = tessera_drivers::default_registry();
    let driver = registry
        .find(&driver_name)
        .ok_or_else(|| format!("未找到驱动: {driver_name}"))?;
    if !driver.supports_table_browse() {
        return Err(format!(
            "{} 暂不支持表数据浏览",
            driver.display_name()
        ));
    }
    let limit = limit.clamp(1, 10_000);
    let input = query.unwrap_or_default();
    let mut page = TableQuery::new(namespace, table, limit, offset);
    page.filter = input.filter;
    page.order = input.order.into_iter().map(SortKeyInput::into_key).collect();
    // 表数据页的语句已经把库名写进限定名了，这里只需要按标签页切一次上下文，
    // 让未限定名的函数（例如 PG 的 search_path）落在正确的 schema 上。
    let page_namespace = page.namespace.clone();

    // 先取这一页数据，再数总行数。
    //
    // 反过来（先 COUNT 再取页）时，大表上的 COUNT(*) 会把整页数据堵在后面：
    // InnoDB 要扫全表，几千万行能等十几秒，期间界面一直空着。
    // 数据先到就能先显示，行数随后补上。
    // 让会话线程生成语句：SQLite 无主键表要额外选 rowid 作为编辑键。
    let (page_sql, count_sql) = state.with_session(&conn_id, |session| {
        let (tx, rx) = std::sync::mpsc::channel();
        if !session.handle.send(SessionCommand::PageStatements {
            page: Box::new(page.clone()),
            reply: tx,
        }) {
            return Err(String::from("会话已关闭"));
        }
        rx.recv_timeout(std::time::Duration::from_secs(30))
            .map_err(|_| String::from("生成表数据语句超时"))?
            .map_err(|e| e.to_string())
    })??;
    let statements = vec![page_sql, count_sql];
    let count = statements.len();
    let mut options = query_exec_options(&state);
    // 连接自己的覆盖优先；留空的项沿用全局设置。
    if let Some(mode) = &overrides.commit_mode {
        options.commit_type = match mode.as_str() {
            "noCommit" | "manual" => tessera_core::exec::CommitType::NoCommit,
            _ => tessera_core::exec::CommitType::Autocommit,
        };
    }
    if let Some(handling) = &overrides.error_handling {
        options.error_handling = match handling.as_str() {
            "stopCommit" => tessera_core::exec::ErrorHandling::StopCommit,
            "ignore" => tessera_core::exec::ErrorHandling::Ignore,
            "ask" => tessera_core::exec::ErrorHandling::Ask,
            _ => tessera_core::exec::ErrorHandling::StopRollback,
        };
    }
    // 语句超时只作用于编辑器的执行；「运行 SQL 文件」和计划任务不受影响。
    options.statement_timeout = overrides
        .statement_timeout_sec
        .filter(|seconds| *seconds > 0)
        .map(|seconds| std::time::Duration::from_secs(u64::from(seconds)))
        .or_else(|| statement_timeout(&state));
    let sent = state.with_session(&conn_id, |session| {
        session.handle.reset_cancel();
        session.handle.send(SessionCommand::Query {
            statements,
            max_rows: limit,
            // 表数据页的库由标签页自带，与查询标签页同一套语义。
            namespace: page_namespace,
            options,
        })
    })?;
    if !sent {
        return Err(String::from("会话已关闭"));
    }
    Ok(count)
}

/// 取服务端会话列表（会话管理面板）。
#[hostshim::command(rename_all = "camelCase")]
pub fn sessions(state: State<'_, AppState>, conn_id: String) -> Result<(), String> {
    send(state.inner(), &conn_id, SessionCommand::Sessions)
}

/// 终止一个服务端会话。
#[hostshim::command(rename_all = "camelCase")]
pub fn kill_session(
    state: State<'_, AppState>,
    conn_id: String,
    id: String,
) -> Result<(), String> {
    send(state.inner(), &conn_id, SessionCommand::KillSession { id })
}

/// 拉取服务端锁等待关系（锁等待面板）。
#[hostshim::command(rename_all = "camelCase")]
pub fn locks(state: State<'_, AppState>, conn_id: String) -> Result<(), String> {
    send(state.inner(), &conn_id, SessionCommand::Locks)
}

/// 生成执行计划 SQL 并返回（由前端再执行，复用现有结果渲染）。
#[hostshim::command(rename_all = "camelCase")]
pub fn explain_sql(
    state: State<'_, AppState>,
    conn_id: String,
    sql: String,
    options: Option<tessera_core::ExplainOptions>,
    in_transaction: bool,
) -> Result<String, String> {
    let (driver_name, autocommit) = state.with_session(&conn_id, |session| {
        (session.profile.driver.clone(), session.profile.autocommit)
    })?;
    let registry = tessera_drivers::default_registry();
    let driver = registry
        .find(&driver_name)
        .ok_or_else(|| format!("未找到驱动: {driver_name}"))?;
    if !driver.supports_explain() {
        return Err(format!("{} 暂不支持执行计划", driver.display_name()));
    }
    let options = options.unwrap_or_default();
    // 用户 SQL 末尾的分号会让脚本拼出空语句，先去掉。
    let sql = sql.trim().trim_end_matches(';');
    // 关闭自动提交时，会话会在每条脚本前自动 BEGIN；即使界面还没收到
    // txState，也要按「已在事务里」处理，避免 ROLLBACK 掉用户的事务。
    Ok(driver
        .explain_statements(sql, &options, in_transaction || !autocommit)
        .join(";\n"))
}

/// 生成表结构变更的 SQL（供表设计器预览），不执行。
#[hostshim::command(rename_all = "camelCase")]
pub fn alter_preview(
    state: State<'_, AppState>,
    conn_id: String,
    namespace: Option<String>,
    table: String,
    alter: TableAlterInput,
) -> Result<Vec<String>, String> {
    let driver_name = state.with_session(&conn_id, |session| session.profile.driver.clone())?;
    let registry = tessera_drivers::default_registry();
    let driver = registry
        .find(&driver_name)
        .ok_or_else(|| format!("未找到驱动: {driver_name}"))?;
    if !driver.supports_alter() {
        return Err(format!("{} 暂不支持修改表结构", driver.display_name()));
    }
    driver
        .alter_statements(namespace.as_deref(), &table, &TableAlter::from(alter))
        .map_err(|e| e.to_string())
}

/// 执行表结构变更。
#[hostshim::command(rename_all = "camelCase")]
pub fn alter_table(
    state: State<'_, AppState>,
    conn_id: String,
    namespace: Option<String>,
    table: String,
    alter: TableAlterInput,
) -> Result<(), String> {
    send(
        state.inner(),
        &conn_id,
        SessionCommand::AlterTable {
            namespace,
            table,
            alter: TableAlter::from(alter),
        },
    )
}

/// 用主键值生成 WHERE 子句；NULL 用 IS NULL（主键通常非空，兜底用）。
fn where_clause(driver: &dyn Driver, key: &[CellInput]) -> Result<String, String> {
    let mut parts = Vec::with_capacity(key.len());
    for cell in key {
        let value = json_to_value(&cell.value)?;
        let column = driver.quote_ident(&cell.column);
        if value.is_null() {
            parts.push(format!("{column} IS NULL"));
        } else {
            parts.push(format!("{column} = {}", driver.literal(&value)));
        }
    }
    Ok(parts.join(" AND "))
}

/// 把一次表数据编辑转成 SQL 语句：删除 → 更新 → 插入。
fn build_table_change_statements(
    driver: &dyn Driver,
    qualified: &str,
    changes: &TableChangesInput,
) -> Result<Vec<String>, String> {
    let mut statements = Vec::new();

    for key in &changes.deletes {
        if key.is_empty() {
            return Err(String::from("删除记录缺少主键条件"));
        }
        statements.push(format!(
            "DELETE FROM {qualified} WHERE {}",
            where_clause(driver, key)?
        ));
    }

    for update in &changes.updates {
        if update.set.is_empty() {
            continue;
        }
        if update.key.is_empty() {
            return Err(String::from("更新记录缺少主键条件"));
        }
        let mut assignments = Vec::with_capacity(update.set.len());
        for cell in &update.set {
            let value = json_to_value(&cell.value)?;
            assignments.push(format!(
                "{} = {}",
                driver.quote_ident(&cell.column),
                driver.literal(&value)
            ));
        }
        statements.push(format!(
            "UPDATE {qualified} SET {} WHERE {}",
            assignments.join(", "),
            where_clause(driver, &update.key)?
        ));
    }

    for insert in &changes.inserts {
        if insert.is_empty() {
            continue;
        }
        let mut columns = Vec::with_capacity(insert.len());
        let mut values = Vec::with_capacity(insert.len());
        for cell in insert {
            let value = json_to_value(&cell.value)?;
            columns.push(driver.quote_ident(&cell.column));
            values.push(driver.literal(&value));
        }
        statements.push(format!(
            "INSERT INTO {qualified} ({}) VALUES ({})",
            columns.join(", "),
            values.join(", ")
        ));
    }

    Ok(statements)
}

/// 返回保存表更改将要执行的 SQL，不执行（保存前预览用）。
#[hostshim::command(rename_all = "camelCase")]
pub fn preview_table_changes(
    state: State<'_, AppState>,
    conn_id: String,
    namespace: Option<String>,
    table: String,
    changes: TableChangesInput,
) -> Result<Vec<String>, String> {
    let driver_name = state.with_session(&conn_id, |session| session.profile.driver.clone())?;
    let registry = tessera_drivers::default_registry();
    let driver = registry
        .find(&driver_name)
        .ok_or_else(|| format!("未找到驱动: {driver_name}"))?;
    if !driver.supports_editing() {
        return Err(format!("{} 不支持编辑表数据", driver.display_name()));
    }
    let qualified = driver.qualified(namespace.as_deref(), &table);
    build_table_change_statements(driver, &qualified, &changes)
}

/// 保存表数据编辑：按「删除 → 更新 → 插入」生成语句，交给会话顺序执行。
#[hostshim::command(rename_all = "camelCase")]
pub fn apply_table_changes(
    state: State<'_, AppState>,
    conn_id: String,
    namespace: Option<String>,
    table: String,
    changes: TableChangesInput,
) -> Result<usize, String> {
    let driver_name = state.with_session(&conn_id, |session| session.profile.driver.clone())?;
    let registry = tessera_drivers::default_registry();
    let driver = registry
        .find(&driver_name)
        .ok_or_else(|| format!("未找到驱动: {driver_name}"))?;
    if !driver.supports_editing() {
        return Err(format!("{} 不支持编辑表数据", driver.display_name()));
    }
    let qualified = driver.qualified(namespace.as_deref(), &table);
    let statements = build_table_change_statements(driver, &qualified, &changes)?;
    if statements.is_empty() {
        return Ok(0);
    }
    let count = statements.len();
    let sent = state.with_session(&conn_id, |session| {
        session.handle.reset_cancel();
        session.handle.send(SessionCommand::Apply { statements })
    })?;
    if !sent {
        return Err(String::from("会话已关闭"));
    }
    Ok(count)
}

/// 一条语句在原文中的位置，供编辑器做光标定位与高亮。
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatementSpan {
    /// 原文中的字节起点。
    pub start: usize,
    /// 原文中的字节终点（不含分隔符）。
    pub end: usize,
    /// 1-based 起始行号。
    pub start_line: usize,
    /// 语句类别（`query` / `dml` / `ddl` / `transaction` / `unknown`）。
    pub kind: &'static str,
}

/// 按方言切分 SQL 并返回每条语句的偏移。
///
/// 前端不再自己实现切分器——两套语义必然打架（执行按后端的块规则，
/// 高亮按前端的简化规则，光标定位会落在错的语句里）。
#[hostshim::command(rename_all = "camelCase")]
pub fn split_sql(
    state: State<'_, AppState>,
    conn_id: String,
    sql: String,
) -> Result<Vec<StatementSpan>, String> {
    let (driver, dialect) = state.with_session(&conn_id, |session| {
        (
            session.profile.driver.clone(),
            Dialect::from_driver(&session.profile.driver),
        )
    })?;
    // 命令式驱动整段当一条语句（与 `execute` 一致）。
    if !is_statement_language(&driver) {
        let trimmed = sql.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        let start = sql.len() - sql.trim_start().len();
        return Ok(vec![StatementSpan {
            start,
            end: start + trimmed.len(),
            start_line: 1,
            kind: "unknown",
        }]);
    }
    Ok(split_statements(&sql, dialect)
        .into_iter()
        .map(|statement| StatementSpan {
            start: statement.start,
            end: statement.end,
            start_line: statement.start_line,
            kind: match statement.kind {
                tessera_sqlparse::StatementKind::Query => "query",
                tessera_sqlparse::StatementKind::Dml => "dml",
                tessera_sqlparse::StatementKind::Ddl => "ddl",
                tessera_sqlparse::StatementKind::Transaction => "transaction",
                tessera_sqlparse::StatementKind::Unknown => "unknown",
            },
        })
        .collect())
}

#[hostshim::command(rename_all = "camelCase")]
pub fn execute(
    state: State<'_, AppState>,
    conn_id: String,
    sql: String,
    max_rows: usize,
    namespace: Option<String>,
) -> Result<usize, String> {
    let (driver, dialect, overrides) = state.with_session(&conn_id, |session| {
        (
            session.profile.driver.clone(),
            Dialect::from_driver(&session.profile.driver),
            session.profile.overrides.clone(),
        )
    })?;
    // Redis 命令 / Mongo JSON 不是 SQL：按分号拆会把命令拆坏，
    // 也拆不出「语句」。命令式驱动整段当作一次执行。
    let statements: Vec<String> = if is_statement_language(&driver) {
        // 先处理脚本指令（@set / @unset / @echo）并展开 ${变量}。
        use tessera_sqlparse::vars::{ScriptVariables, StatementAction};
        let mut variables = ScriptVariables::new();
        let mut out = Vec::new();
        for statement in split_statements(&sql, dialect) {
            match variables.apply(&statement.sql, dialect)? {
                StatementAction::Consumed => {}
                StatementAction::Execute(text) => out.push(text),
            }
        }
        out
    } else {
        let trimmed = sql.trim();
        if trimmed.is_empty() {
            Vec::new()
        } else {
            vec![trimmed.to_string()]
        }
    };
    if statements.is_empty() {
        return Err(String::from("没有可执行的语句"));
    }
    let count = statements.len();
    let mut options = query_exec_options(&state);
    if let Some(mode) = &overrides.commit_mode {
        options.commit_type = match mode.as_str() {
            "noCommit" | "manual" => tessera_core::exec::CommitType::NoCommit,
            _ => tessera_core::exec::CommitType::Autocommit,
        };
    }
    if let Some(handling) = &overrides.error_handling {
        options.error_handling = match handling.as_str() {
            "stopCommit" => tessera_core::exec::ErrorHandling::StopCommit,
            "ignore" => tessera_core::exec::ErrorHandling::Ignore,
            "ask" => tessera_core::exec::ErrorHandling::Ask,
            _ => tessera_core::exec::ErrorHandling::StopRollback,
        };
    }
    // 语句超时只作用于编辑器的执行；「运行 SQL 文件」和计划任务不受影响。
    options.statement_timeout = overrides
        .statement_timeout_sec
        .filter(|seconds| *seconds > 0)
        .map(|seconds| std::time::Duration::from_secs(u64::from(seconds)))
        .or_else(|| statement_timeout(&state));
    let sent = state.with_session(&conn_id, |session| {
        session.handle.reset_cancel();
        session.handle.send(SessionCommand::Query {
            statements,
            max_rows: max_rows.clamp(1, 1_000_000),
            namespace: namespace.filter(|value| !value.is_empty()),
            options,
        })
    })?;
    if !sent {
        return Err(String::from("会话已关闭"));
    }
    Ok(count)
}

/// 该驱动的输入是否按 SQL 语句拆分（Redis / MongoDB 是命令式，不拆）。
fn is_statement_language(driver: &str) -> bool {
    !matches!(driver, "redis" | "mongodb")
}

#[hostshim::command(rename_all = "camelCase")]
/// 请求取消当前查询。
///
/// 返回 `true` 表示已向服务端发出中断（能打断正在跑的单条语句），
/// `false` 表示只能等当前语句结束、在语句之间停下。
pub fn cancel(state: State<'_, AppState>, conn_id: String) -> Result<bool, String> {
    let sent = state.with_session(&conn_id, |session| session.handle.cancel())?;
    tracing::info!(%conn_id, server_cancel_sent = sent, "请求取消");
    Ok(sent)
}

#[hostshim::command(rename_all = "camelCase")]
pub fn begin_tx(state: State<'_, AppState>, conn_id: String) -> Result<(), String> {
    send(state.inner(), &conn_id, SessionCommand::Begin)
}

#[hostshim::command(rename_all = "camelCase")]
pub fn commit_tx(state: State<'_, AppState>, conn_id: String) -> Result<(), String> {
    send(state.inner(), &conn_id, SessionCommand::Commit)
}

#[hostshim::command(rename_all = "camelCase")]
pub fn rollback_tx(state: State<'_, AppState>, conn_id: String) -> Result<(), String> {
    send(state.inner(), &conn_id, SessionCommand::Rollback)
}

/// 检查并执行到期的计划任务。
///
/// 前端每 30 秒调一次。为什么不放后端定时器：任务要执行 SQL 与备份，
/// 得访问会话表；放命令层能复用已有的 `AppState`，也不必为它单起线程。
///
/// 返回本次执行的任务名与结果，供前端提示。
#[hostshim::command(async)]
pub fn run_due_tasks(state: State<'_, AppState>) -> Result<Vec<String>, String> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);

    // 先收集到期的任务，避免持锁执行（执行可能要几秒）。
    let due: Vec<ScheduledTask> = {
        let store = state.tasks()?;
        store
            .list()
            .iter()
            .filter(|task| task.enabled && is_due(task, now))
            .cloned()
            .collect()
    };

    let mut messages = Vec::new();
    for task in due {
        let started = std::time::Instant::now();
        let result = execute_task(state.inner(), &task);
        let duration_ms = started.elapsed().as_millis() as u64;
        let text = match &result {
            Ok(detail) => detail.clone(),
            Err(err) => format!("失败：{err}"),
        };
        messages.push(format!("{} · {text}", task.name));
        let _ = state
            .tasks()?
            .record_run(&task.id, now, duration_ms, result.is_ok(), &text);
    }
    Ok(messages)
}

/// 这个任务现在该不该跑。
///
/// 用「上一分钟」判断：`now` 落在第 N 分钟时，检查第 N-1 分钟是否匹配。
/// 这样前端 30 秒轮询一次也不会在同一分钟里重复触发。
fn is_due(task: &ScheduledTask, now_millis: i64) -> bool {
    let Some(cron) = tessera_core::CronSchedule::parse(&task.schedule) else {
        return false;
    };
    // 已经在这一分钟跑过就不再跑。
    if let Some(last) = task.last_run {
        if now_millis / 60_000 == last / 60_000 {
            return false;
        }
    }
    // 用本地时间：用户写「0 9 * * *」想的是早上 9 点，不是 UTC 9 点。
    let parts = tessera_core::DateTimeParts::from_local_millis(now_millis);
    cron.matches(&parts)
}

/// 执行一个任务。
fn execute_task(state: &AppState, task: &ScheduledTask) -> Result<String, String> {
    match &task.action {
        tessera_core::TaskAction::Query { sql, .. } => {
            state.with_session(&task.conn_id, |session| {
                session.handle.send(SessionCommand::Query {
                    statements: vec![sql.clone()],
                    max_rows: 100,
                    namespace: task.namespace.clone(),
                    options: ExecOptions::interactive(100),
                })
            })?;
            Ok(String::from("已提交查询"))
        }
        tessera_core::TaskAction::Backup { directory, prefix } => {
            // 文件名带时间戳，同一天多次备份不会互相覆盖。
            let stamp = chrono_stamp();
            let file = std::path::Path::new(directory).join(format!("{prefix}-{stamp}.sql"));
            let options = tessera_core::DumpOptions {
                namespace: task.namespace.clone(),
                ..tessera_core::DumpOptions::default()
            };
            // 转储走带回复通道的命令：在锁外等结果，不能一边持锁一边等
            // 600 秒——那会把 poll_events 和所有其他连接一起堵死。
            // 脚本由会话线程直接写盘，这里只等统计，不把整份 SQL 收进内存。
            let (tx, rx) = std::sync::mpsc::channel();
            let sent = state.with_session(&task.conn_id, |session| {
                session.handle.send(SessionCommand::Dump {
                    options,
                    path: file.to_string_lossy().into_owned(),
                    reply: Some(tx),
                })
            })?;
            if !sent {
                return Err(String::from("连接已断开"));
            }
            rx.recv_timeout(std::time::Duration::from_secs(600))
                .map_err(|_| String::from("备份超时（10 分钟）"))?
                .map_err(|e| e.to_string())?;
            Ok(format!("已备份到 {}", file.display()))
        }
        tessera_core::TaskAction::Transfer { spec } => {
            let outcome =
                crate::transfer_export::run_file_export(state, &task.conn_id, spec)?;
            if outcome.failed > 0 {
                let errors = outcome
                    .files
                    .iter()
                    .filter_map(|file| file.error.as_deref())
                    .collect::<Vec<_>>()
                    .join("；");
                return Err(format!("{}（{errors}）", outcome.summary()));
            }
            Ok(outcome.summary())
        }
    }
}

/// 时间戳：`20261109-143000`。
fn chrono_stamp() -> String {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let parts = tessera_core::DateTimeParts::from_millis(millis);
    format!(
        "{year:04}{month:02}{day:02}-{hour:02}{minute:02}00",
        year = parts.year,
        month = parts.month,
        day = parts.day,
        hour = parts.hour,
        minute = parts.minute
    )
}

/// 列出计划任务。
#[hostshim::command]
pub fn list_tasks(state: State<'_, AppState>) -> Result<Vec<ScheduledTask>, String> {
    Ok(state.tasks()?.list().to_vec())
}

/// 新增或更新一个计划任务。
#[hostshim::command]
pub fn save_task(
    state: State<'_, AppState>,
    task: ScheduledTask,
) -> Result<ScheduledTask, String> {
    // 先校验 cron：存进去一个解析不了的计划，运行时才报错就晚了。
    tessera_core::CronSchedule::parse(&task.schedule)
        .ok_or_else(|| format!("cron 表达式无法解析: {}", task.schedule))?;
    state.tasks()?.save(task).map_err(|e| e.to_string())
}

/// 删除一个计划任务。
#[hostshim::command(rename_all = "camelCase")]
pub fn delete_task(state: State<'_, AppState>, id: String) -> Result<bool, String> {
    state.tasks()?.delete(&id).map_err(|e| e.to_string())
}

/// 列出数据库用户。结果通过 `users` 事件回传。
#[hostshim::command(rename_all = "camelCase")]
pub fn users(state: State<'_, AppState>, conn_id: String) -> Result<(), String> {
    send(state.inner(), &conn_id, SessionCommand::Users)
}

/// 列出授权记录。结果通过 `grants` 事件回传。
#[hostshim::command(rename_all = "camelCase")]
pub fn grants(state: State<'_, AppState>, conn_id: String) -> Result<(), String> {
    send(state.inner(), &conn_id, SessionCommand::Grants)
}

/// 授予权限。
#[hostshim::command(rename_all = "camelCase")]
pub fn grant_privilege(
    state: State<'_, AppState>,
    conn_id: String,
    grantee: String,
    object: String,
    privilege: String,
) -> Result<(), String> {
    send(
        state.inner(),
        &conn_id,
        SessionCommand::Grant {
            grantee,
            object,
            privilege,
        },
    )
}

/// 收回权限。
#[hostshim::command(rename_all = "camelCase")]
pub fn revoke_privilege(
    state: State<'_, AppState>,
    conn_id: String,
    grantee: String,
    object: String,
    privilege: String,
) -> Result<(), String> {
    send(
        state.inner(),
        &conn_id,
        SessionCommand::Revoke {
            grantee,
            object,
            privilege,
        },
    )
}

/// 库到库数据传输。
///
/// 用两条**新建**的连接而不是复用会话：传输要独占两个库一段时间，
/// 复用会话会把用户的查询一起堵住。传完即关。
#[hostshim::command(rename_all = "camelCase", async)]
#[allow(clippy::too_many_arguments)]
pub fn transfer_tables(
    state: State<'_, AppState>,
    source_conn: String,
    target_conn: String,
    tables: Vec<String>,
    drop_target: bool,
    clear_target: Option<bool>,
    ignore_errors: Option<bool>,
    insert_strategy: Option<String>,
) -> Result<TransferResultDto, String> {
    let source_profile = state.profile(
        &state.with_session(&source_conn, |session| session.profile.id.clone())?,
    )?;
    let target_profile = state.profile(
        &state.with_session(&target_conn, |session| session.profile.id.clone())?,
    )?;

    let registry = tessera_drivers::default_registry();
    let source_driver = registry
        .find(&source_profile.driver)
        .ok_or_else(|| format!("未找到驱动: {}", source_profile.driver))?;
    let target_driver = registry
        .find(&target_profile.driver)
        .ok_or_else(|| format!("未找到驱动: {}", target_profile.driver))?;

    let mut source = registry.connect(&source_profile).map_err(|e| e.to_string())?;
    let mut target = registry.connect(&target_profile).map_err(|e| e.to_string())?;

    // 统一入口：先构造 TransferSpec（Table* → Tables），再翻译到旧执行器。
    let source_namespace = source_driver
        .namespace_or_database(None, &source_profile.database)
        .map(str::to_string);
    let target_namespace = target_driver
        .namespace_or_database(None, &target_profile.database)
        .map(str::to_string);
    let spec = tessera_core::transfer_spec::TransferSpec {
        producers: tables
            .iter()
            .map(|table| tessera_core::transfer_spec::TransferProducer::Table {
                namespace: source_namespace.clone(),
                table: table.clone(),
            })
            .collect(),
        consumer: tessera_core::transfer_spec::TransferConsumer::Tables {
            conn_id: target_conn,
            namespace: target_namespace,
            mode: tessera_core::transfer_spec::TransferWriteMode::parse(
                insert_strategy.as_deref().unwrap_or("error"),
            ),
            drop_target,
            clear_target: clear_target.unwrap_or(false),
            ignore_errors: ignore_errors.unwrap_or(false),
        },
        max_rows: None,
        csv: tessera_core::transfer_spec::TransferCsvOptions::default(),
    };
    spec.validate()?;
    let tables: Vec<String> = spec
        .producers
        .iter()
        .filter_map(|producer| match producer {
            tessera_core::transfer_spec::TransferProducer::Table { table, .. } => {
                Some(table.clone())
            }
            _ => None,
        })
        .collect();
    let (target_namespace, mode, drop_target, clear_target, ignore_errors) =
        match &spec.consumer {
            tessera_core::transfer_spec::TransferConsumer::Tables {
                namespace,
                mode,
                drop_target,
                clear_target,
                ignore_errors,
                ..
            } => (
                namespace.clone(),
                *mode,
                *drop_target,
                *clear_target,
                *ignore_errors,
            ),
            _ => return Err(String::from("传输目标配置无效")),
        };

    let options = tessera_core::TransferOptions {
        // 数据源与目标表的模式前缀：SQLite 的 database 是文件路径，不能当前缀。
        source_namespace,
        target_namespace,
        tables,
        drop_target,
        commit: true,
        clear_target,
        ignore_errors,
        insert_strategy: mode.as_str().to_string(),
    };

    let cancel = std::sync::atomic::AtomicBool::new(false);
    let stats = tessera_core::transfer(
        source.as_mut(),
        source_driver,
        target.as_mut(),
        target_driver,
        &options,
        &cancel,
        |_| {},
    )
    .map_err(|e| e.to_string())?;

    Ok(TransferResultDto {
        statements: stats.statements,
        affected: stats.affected,
        failed: stats.failed,
        elapsed_ms: stats.elapsed_ms,
    })
}

/// 把结果集写成 XLSX 文件。
///
/// 行数据由前端传进来（它已经有分块缓存）。这里构造一个统一的
/// [`TransferSpec`]（Rows → File），写文件逻辑与多表导出一致。
#[hostshim::command(rename_all = "camelCase", async)]
pub fn export_xlsx(
    state: State<'_, AppState>,
    path: String,
    sheet_name: String,
    columns: Vec<String>,
    rows: Vec<Vec<serde_json::Value>>,
) -> Result<(), String> {
    use tessera_core::transfer_spec::{
        TransferConsumer, TransferCsvOptions, TransferFormat, TransferProducer, TransferSpec,
    };
    let values: Vec<Vec<tessera_core::Value>> = rows
        .iter()
        .map(|row| row.iter().map(json_to_value_lossy).collect())
        .collect();
    let spec = TransferSpec {
        producers: vec![TransferProducer::Rows {
            columns,
            rows: values,
            label: Some(sheet_name),
        }],
        consumer: TransferConsumer::File {
            path,
            format: TransferFormat::Xlsx,
        },
        max_rows: None,
        csv: TransferCsvOptions::default(),
    };
    let outcome = crate::transfer_export::run_file_export(state.inner(), "", &spec)?;
    match outcome.files.into_iter().find(|file| file.error.is_some()) {
        Some(file) => Err(file.error.unwrap_or_else(|| String::from("导出失败"))),
        None => Ok(()),
    }
}

/// 按统一 [`tessera_core::transfer_spec::TransferSpec`] 导出：
/// 多张表 → 目录（每表一个 CSV / XLSX），或单个结果 → 单文件。
#[hostshim::command(rename_all = "camelCase", async)]
pub fn export_tables(
    state: State<'_, AppState>,
    conn_id: String,
    spec: tessera_core::transfer_spec::TransferSpec,
) -> Result<crate::transfer_export::TransferExportOutcome, String> {
    crate::transfer_export::run_file_export(state.inner(), &conn_id, &spec)
}

/// JSON 值转回 `Value`。
///
/// 前端传回来的是 `serde_json::Value`：数字统一是 f64，
/// 整数会丢精度但导出场景可以接受；字符串原样保留。
fn json_to_value_lossy(value: &serde_json::Value) -> tessera_core::Value {
    use serde_json::Value as Json;
    match value {
        Json::Null => tessera_core::Value::Null,
        Json::Bool(b) => tessera_core::Value::Integer(i64::from(*b)),
        Json::Number(number) => {
            if let Some(int) = number.as_i64() {
                tessera_core::Value::Integer(int)
            } else {
                tessera_core::Value::Real(number.as_f64().unwrap_or(0.0))
            }
        }
        Json::String(text) => tessera_core::Value::Text(text.clone()),
        // 数组与对象（比如 BLOB 的预览）转成 JSON 文本。
        other => tessera_core::Value::Text(other.to_string()),
    }
}

/// 前端用系统保存对话框选好路径后，把文本写盘（CSV / JSON / SQL 导出）。
#[hostshim::command]
pub fn save_text_file(path: String, contents: String) -> Result<(), String> {
    ensure_parent_dir(&path)?;
    std::fs::write(&path, contents).map_err(|e| format!("写入失败: {e}"))
}

/// 在文件管理器中选中指定文件（导出完成后的收尾动作）。
///
/// Windows 用 `explorer /select,`；macOS 用 `open -R`；Linux 用 `xdg-open`
/// 打开所在目录。文件已经不在了就返回错误，前端提示一下即可。
#[hostshim::command]
pub fn show_in_folder(path: String) -> Result<(), String> {
    let target = std::path::PathBuf::from(&path);
    if !target.exists() {
        return Err(String::from("文件不存在"));
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(format!("/select,{}", target.display()))
            .spawn()
            .map_err(|error| format!("打开文件夹失败: {error}"))?;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg("-R")
            .arg(&target)
            .spawn()
            .map_err(|error| format!("打开文件夹失败: {error}"))?;
        Ok(())
    }
    #[cfg(target_os = "linux")]
    {
        let dir = target.parent().unwrap_or(&target);
        std::process::Command::new("xdg-open")
            .arg(dir)
            .spawn()
            .map_err(|error| format!("打开文件夹失败: {error}"))?;
        Ok(())
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        Err(String::from("当前平台不支持打开文件夹"))
    }
}

/// 打开日志目录。
#[hostshim::command]
pub fn open_log_folder() -> Result<String, String> {
    let dir = crate::logging::log_directory().ok_or_else(|| String::from("找不到日志目录"))?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建日志目录失败：{e}"))?;
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(&dir)
            .spawn()
            .map_err(|e| format!("打开日志目录失败：{e}"))?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(&dir)
            .spawn()
            .map_err(|e| format!("打开日志目录失败：{e}"))?;
    }
    #[cfg(target_os = "linux")]
    {
        std::process::Command::new("xdg-open")
            .arg(&dir)
            .spawn()
            .map_err(|e| format!("打开日志目录失败：{e}"))?;
    }
    Ok(dir.to_string_lossy().to_string())
}

/// 二进制文件的大小上限：前端按 JSON 数组传字节，太大时序列化本身就很重。
const MAX_BINARY_FILE_BYTES: usize = 64 * 1024 * 1024;

/// 把二进制内容写盘（ER 图导出 PNG 等），返回字节数。
#[hostshim::command]
pub fn save_binary_file(path: String, bytes: Vec<u8>) -> Result<usize, String> {
    if bytes.len() > MAX_BINARY_FILE_BYTES {
        return Err(format!(
            "文件太大（{} MB），超过 64 MB 上限",
            bytes.len() / 1024 / 1024
        ));
    }
    ensure_parent_dir(&path)?;
    let written = bytes.len();
    std::fs::write(&path, bytes).map_err(|e| format!("写入失败: {e}"))?;
    Ok(written)
}

fn ensure_parent_dir(path: &str) -> Result<(), String> {
    let target = std::path::Path::new(path);
    if let Some(dir) = target.parent() {
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir).map_err(|e| format!("创建目录失败: {e}"))?;
        }
    }
    Ok(())
}

/// 读一个文本文件（SQL 脚本导入）。
#[hostshim::command]
pub fn read_text_file(path: String) -> Result<String, String> {
    std::fs::read_to_string(&path).map_err(|e| format!("读取失败: {e}"))
}

/// 读取文本文件的前若干行用于预览，自动识别 UTF-8 / GBK。
#[hostshim::command(rename_all = "camelCase")]
pub fn read_text_file_preview(
    path: String,
    max_lines: Option<usize>,
) -> Result<TextFilePreviewDto, String> {
    use std::io::Read;
    const PREVIEW_BYTES: u64 = 256 * 1024;
    let mut file = std::fs::File::open(&path).map_err(|e| format!("打开失败: {e}"))?;
    let size = file
        .metadata()
        .map(|meta| meta.len())
        .map_err(|e| format!("读取文件信息失败: {e}"))?;
    let mut bytes = Vec::new();
    file.by_ref()
        .take(PREVIEW_BYTES)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("读取失败: {e}"))?;
    // 截断点可能劈开一个多字节字符。整个缓冲区解码失败会退回 GBK，
    // 让一份正常的 UTF-8 文件整页显示成乱码；先回退到字符边界。
    if std::str::from_utf8(&bytes).is_err() {
        let floor = bytes.len().saturating_sub(3);
        for end in (floor..bytes.len()).rev() {
            if std::str::from_utf8(&bytes[..end]).is_ok() {
                bytes.truncate(end);
                break;
            }
        }
    }
    let decoded = crate::encoding::decode(&bytes);
    let limit = max_lines.unwrap_or(100).max(1);
    let lines: Vec<&str> = decoded.text.lines().take(limit).collect();
    // 截断到行尾：预览不返回半行。
    let text = lines.join("
");
    let line_truncated = decoded.text.lines().count() > limit;
    Ok(TextFilePreviewDto {
        text,
        encoding: decoded.encoding.to_string(),
        truncated: size > PREVIEW_BYTES || line_truncated,
        size,
    })
}

/// 读取整个文本文件（导入用），自动识别 UTF-8 / GBK。
#[hostshim::command(rename_all = "camelCase")]
pub fn read_text_file_auto(path: String) -> Result<String, String> {
    const MAX_BYTES: u64 = 512 * 1024 * 1024;
    let metadata = std::fs::metadata(&path).map_err(|e| format!("读取文件信息失败: {e}"))?;
    if metadata.len() > MAX_BYTES {
        return Err(format!(
            "文件过大（{} MB），请拆分成多个文件后导入",
            metadata.len() / 1024 / 1024
        ));
    }
    let bytes = std::fs::read(&path).map_err(|e| format!("读取失败: {e}"))?;
    Ok(crate::encoding::decode(&bytes).text)
}

/// 从 CSV 文件导入：后端读取（支持 GBK）、分批 INSERT。
#[hostshim::command(rename_all = "camelCase", async)]
#[allow(clippy::too_many_arguments)]
pub fn import_csv_file(
    state: State<'_, AppState>,
    conn_id: String,
    table: String,
    namespace: Option<String>,
    path: String,
    delimiter: Option<String>,
    has_header: Option<bool>,
    strategy: Option<String>,
) -> Result<crate::import::CsvImportStats, String> {
    // 统一入口：CSV 文件 → 表，先构造并校验 TransferSpec，再翻译到导入执行器。
    let delimiter = delimiter.unwrap_or_else(|| String::from(","));
    let has_header = has_header.unwrap_or(true);
    let spec = tessera_core::transfer_spec::TransferSpec {
        producers: vec![tessera_core::transfer_spec::TransferProducer::CsvFile {
            path: path.clone(),
            delimiter: delimiter.clone(),
            has_header,
        }],
        consumer: tessera_core::transfer_spec::TransferConsumer::Table {
            conn_id: conn_id.clone(),
            namespace: namespace.clone(),
            table: table.clone(),
            mode: tessera_core::transfer_spec::TransferWriteMode::parse(
                strategy.as_deref().unwrap_or("error"),
            ),
        },
        max_rows: None,
        csv: tessera_core::transfer_spec::TransferCsvOptions {
            delimiter: delimiter.clone(),
            header: has_header,
            bom: false,
        },
    };
    spec.validate()?;
    let (path, delimiter, has_header) = match &spec.producers[0] {
        tessera_core::transfer_spec::TransferProducer::CsvFile {
            path,
            delimiter,
            has_header,
        } => (path.clone(), delimiter.clone(), *has_header),
        _ => return Err(String::from("导入来源配置无效")),
    };
    let (table, namespace, mode) = match &spec.consumer {
        tessera_core::transfer_spec::TransferConsumer::Table {
            table,
            namespace,
            mode,
            ..
        } => (table.clone(), namespace.clone(), *mode),
        _ => return Err(String::from("导入目标配置无效")),
    };

    let profile_id = state.with_session(&conn_id, |session| session.profile.id.clone())?;
    let profile = state.profile(&profile_id)?;
    let registry = tessera_drivers::default_registry();
    let driver = registry
        .find(&profile.driver)
        .ok_or_else(|| format!("未找到驱动: {}", profile.driver))?;
    let mut conn = registry.connect(&profile).map_err(|e| e.to_string())?;

    let primary_key = conn
        .table_model(namespace.as_deref(), &table)
        .ok()
        .and_then(|model| model.primary_key)
        .map(|key| key.columns)
        .unwrap_or_default();

    let strategy = match mode {
        tessera_core::transfer_spec::TransferWriteMode::Ignore => {
            crate::import::ImportStrategy::Ignore
        }
        tessera_core::transfer_spec::TransferWriteMode::Update => {
            crate::import::ImportStrategy::Update
        }
        tessera_core::transfer_spec::TransferWriteMode::Replace => {
            crate::import::ImportStrategy::Replace
        }
        tessera_core::transfer_spec::TransferWriteMode::Error => {
            crate::import::ImportStrategy::Error
        }
    };
    let options = crate::import::CsvImportOptions {
        path,
        delimiter: delimiter.chars().next().unwrap_or(','),
        has_header,
        table,
        namespace,
        strategy,
        primary_key,
        rows_per_statement: 100,
    };
    crate::import::import_csv(conn.as_mut(), driver, &options)
}

/// 在会话上同步执行一条语句并返回结果（维护工具、服务器变量等）。
///
/// 走 `SearchQuery`：不经过前端事件通道，不干扰用户正在看的查询结果。
#[hostshim::command(rename_all = "camelCase", async)]
pub fn query_once(
    state: State<'_, AppState>,
    conn_id: String,
    sql: String,
) -> Result<ResultDto, String> {
    let mut sessions = state.sessions()?;
    let session = sessions
        .get_mut(&conn_id)
        .ok_or_else(|| format!("连接未建立: {conn_id}"))?;
    let (tx, rx) = std::sync::mpsc::channel();
    session
        .handle
        .send(SessionCommand::SearchQuery { sql, reply: tx });
    drop(sessions);
    let result = rx
        .recv_timeout(std::time::Duration::from_secs(120))
        .map_err(|_| String::from("执行超时"))?
        .map_err(|e| e.to_string())?;
    Ok(ResultDto::from(&result))
}

/// 编辑器的大文档预算：按机器物理内存动态算（默认 5%）。
///
/// 前端启动时取一次，用它决定「多大以上的 SQL 要降级」——
/// 硬编码阈值在 8 GB 机器上会撑爆进程，在 64 GB 机器上又太保守。
#[hostshim::command]
pub fn memory_budget() -> MemoryBudgetDto {
    let total = crate::memory::total_memory();
    let percent = crate::memory::DEFAULT_PERCENT;
    // 读不到物理内存时退到 16 GB 的保守假设，避免按 0 算成下限。
    let assumed = total.unwrap_or(16 * 1024 * 1024 * 1024);
    MemoryBudgetDto {
        total_bytes: total.unwrap_or(0),
        percent,
        editor_char_budget: crate::memory::editor_char_budget(assumed, percent),
    }
}

/// 运行 SQL 文件：由会话线程从磁盘流式读取并逐条执行。
///
/// 与 [`execute`] 的关键差别：脚本文本**不经过前端**。把几百 MB 的转储
/// 读成一个字符串经 IPC 传给 webview，会在渲染进程里驻留多份副本直接 OOM
/// （实测「导入大 SQL 卡死」就是这个原因）。
#[hostshim::command(rename_all = "camelCase")]
pub fn run_sql_file(
    state: State<'_, AppState>,
    conn_id: String,
    input: ScriptInput,
) -> Result<(), String> {
    let path = input.path.clone();
    if path.trim().is_empty() {
        return Err(String::from("脚本路径不能为空"));
    }
    if !std::path::Path::new(&path).is_file() {
        return Err(format!("脚本文件不存在: {path}"));
    }
    let sent = state.with_session(&conn_id, |session| {
        session.handle.reset_cancel();
        let driver = session.profile.driver.clone();
        session.handle.send(SessionCommand::RunScript {
            options: ScriptOptions::from(input).for_driver(&driver),
        })
    })?;
    if !sent {
        return Err(String::from("会话已关闭"));
    }
    Ok(())
}

/// 导出 SQL：把结构 + 数据渲染成脚本，由会话线程直接流式写入 `path`，
/// 完成后由 `DumpDone` 事件回传路径与统计。
///
/// 走会话线程而不是在这里另开连接：同一会话上未提交的事务和刚切换的库
/// 都在那条连接上，另开连接导出的数据会和界面看到的不一致。
///
/// 脚本不经过前端：整份经 IPC 搬运会在 V8 里驻留多份副本，大库直接闪退。
#[hostshim::command(rename_all = "camelCase")]
pub fn dump_sql_file(
    state: State<'_, AppState>,
    conn_id: String,
    path: String,
    input: DumpInput,
) -> Result<(), String> {
    if path.trim().is_empty() {
        return Err(String::from("导出路径不能为空"));
    }
    send(
        state.inner(),
        &conn_id,
        SessionCommand::Dump {
            options: input.into(),
            path,
            reply: None,
        },
    )
}

/// 新建数据库 / 模式（对应对象树右键的「新建数据库」）。
#[hostshim::command(rename_all = "camelCase")]
pub fn create_namespace(
    state: State<'_, AppState>,
    conn_id: String,
    name: String,
    charset: Option<String>,
    collation: Option<String>,
) -> Result<(), String> {
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err(String::from("数据库名不能为空"));
    }
    send(
        state.inner(),
        &conn_id,
        SessionCommand::CreateNamespace {
            name,
            options: tessera_core::NamespaceOptions {
                charset: charset.unwrap_or_default(),
                collation: collation.unwrap_or_default(),
            },
        },
    )
}

/// 删除数据库 / 模式（`acDropDatabase`）。破坏性操作，前端已二次确认。
#[hostshim::command(rename_all = "camelCase")]
pub fn drop_namespace(
    state: State<'_, AppState>,
    conn_id: String,
    name: String,
) -> Result<(), String> {
    if name.trim().is_empty() {
        return Err(String::from("数据库名不能为空"));
    }
    send(
        state.inner(),
        &conn_id,
        SessionCommand::DropNamespace { name },
    )
}

#[hostshim::command(rename_all = "camelCase")]
pub fn rename_namespace(
    state: State<'_, AppState>,
    conn_id: String,
    from: String,
    to: String,
) -> Result<(), String> {
    let to = to.trim().to_string();
    if to.is_empty() {
        return Err(String::from("新名称不能为空"));
    }
    if from == to {
        return Ok(());
    }
    send(
        state.inner(),
        &conn_id,
        SessionCommand::RenameNamespace { from, to },
    )
}

/// 删除表 / 视图（批量）。破坏性操作，前端已二次确认。
///
/// `targets` 带类型：视图必须用 `DROP VIEW`，MySQL 的 `DROP TABLE` 对视图
/// 会静默跳过（`IF EXISTS`），用户以为删了其实还在。
#[hostshim::command(rename_all = "camelCase")]
pub fn drop_table(
    state: State<'_, AppState>,
    conn_id: String,
    namespace: Option<String>,
    targets: Vec<DropTargetInput>,
) -> Result<(), String> {
    let targets: Vec<tessera_core::DropTarget> = targets
        .into_iter()
        .map(|target| tessera_core::DropTarget {
            name: target.name,
            kind: match target.kind.as_str() {
                "view" => tessera_core::TableKind::View,
                "matview" => tessera_core::TableKind::MaterializedView,
                "sequence" => tessera_core::TableKind::Sequence,
                _ => tessera_core::TableKind::Table,
            },
        })
        .collect();
    if targets.is_empty() {
        return Err(String::from("没有要删除的对象"));
    }
    send(
        state.inner(),
        &conn_id,
        SessionCommand::DropTable { namespace, targets },
    )
}

/// 复制表 / 视图（`acDuplicateTableStructure` / `...StructureData`）。
///
/// 目标已存在时由驱动报错，不覆盖；前端已做过名称冲突检查。
#[hostshim::command(rename_all = "camelCase")]
pub fn duplicate_table(
    state: State<'_, AppState>,
    conn_id: String,
    namespace: Option<String>,
    from: String,
    to: String,
    with_data: bool,
) -> Result<(), String> {
    let to = to.trim().to_string();
    if to.is_empty() {
        return Err(String::from("新表名不能为空"));
    }
    if from == to {
        return Err(String::from("新表名与原名相同"));
    }
    send(
        state.inner(),
        &conn_id,
        SessionCommand::DuplicateTable {
            namespace,
            from,
            to,
            with_data,
        },
    )
}

/// 重命名表 / 视图（`acRenameTableChild`）。
#[hostshim::command(rename_all = "camelCase")]
pub fn rename_table(
    state: State<'_, AppState>,
    conn_id: String,
    namespace: Option<String>,
    from: String,
    to: String,
) -> Result<(), String> {
    let to = to.trim().to_string();
    if to.is_empty() {
        return Err(String::from("新名称不能为空"));
    }
    if from == to {
        return Ok(());
    }
    send(
        state.inner(),
        &conn_id,
        SessionCommand::RenameTable {
            namespace,
            from,
            to,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dto::RowUpdateInput;
    use serde_json::json;
    use tessera_core::Value;

    fn cell(column: &str, value: serde_json::Value) -> CellInput {
        CellInput {
            column: column.to_string(),
            value,
        }
    }

    /// 模拟连接对话框：读出 `ProfileDto`，按前端的方式拼出提交用的 `ProfileInput`。
    /// 缺失的字段在这里会取默认值——这正是编辑连接会重置设置的原因。
    fn edit_input_from(dto: &serde_json::Value) -> ProfileInput {
        let field = |name: &str| dto.get(name).cloned().unwrap_or(serde_json::Value::Null);
        serde_json::from_value(json!({
            "id": field("id"),
            "name": field("name"),
            "driver": field("driver"),
            "readOnly": field("readOnly"),
            "autocommit": field("autocommit"),
            "connectionType": field("connectionType"),
            "color": field("color"),
            "bootstrapSql": field("bootstrapSql"),
        }))
        .expect("ProfileInput")
    }

    /// 读出连接 → 编辑 → 提交这条回路上，任何一边漏了字段都会让设置被悄悄重置。
    #[test]
    fn editing_a_profile_keeps_read_only_autocommit_type_color_and_bootstrap() {
        let mut stored = ConnectionProfile::new("postgres", "线上");
        stored.read_only = true;
        stored.autocommit = false;
        stored.connection_type = String::from("prod");
        stored.color = String::from("#aa0000");
        stored.bootstrap_sql = String::from("SET TIME ZONE 'UTC'");
        stored.set_password("secret");

        let dto = serde_json::to_value(ProfileDto::from(&stored)).expect("ProfileDto");
        assert_eq!(dto["readOnly"], true, "交给对话框的数据必须带上只读模式");
        assert_eq!(dto["autocommit"], false, "交给对话框的数据必须带上自动提交");

        let mut edited = stored.clone();
        apply_input(&mut edited, edit_input_from(&dto)).expect("提交编辑");
        assert!(edited.read_only, "编辑连接不应关闭只读模式");
        assert!(!edited.autocommit, "编辑连接不应重新打开自动提交");
        assert_eq!(edited.connection_type, "prod");
        assert_eq!(edited.color, "#aa0000");
        assert_eq!(edited.bootstrap_sql, "SET TIME ZONE 'UTC'");
        assert_eq!(edited.password(), "secret", "未提交新密码时应保留旧密码");
    }

    #[test]
    fn connection_type_defaults_to_dev_and_rejects_unknown_values() {
        let mut profile = ConnectionProfile::new("mysql", "m");
        let minimal: ProfileInput = serde_json::from_value(json!({ "name": "m", "driver": "mysql" }))
            .expect("ProfileInput");
        apply_input(&mut profile, minimal).expect("旧版前端不传连接类型也能保存");
        assert_eq!(profile.connection_type, "dev");
        assert!(profile.color.is_empty());

        // 自定义连接类型允许保存。
        let custom: ProfileInput = serde_json::from_value(json!({
            "name": "m", "driver": "mysql", "connectionType": "staging"
        }))
        .expect("ProfileInput");
        apply_input(&mut profile, custom).expect("自定义连接类型");
        assert_eq!(profile.connection_type, "staging");

        let bad: ProfileInput = serde_json::from_value(json!({
            "name": "m", "driver": "mysql", "connectionType": "bad type!"
        }))
        .expect("ProfileInput");
        let err = apply_input(&mut profile, bad).unwrap_err();
        assert!(err.contains("连接类型"), "{err}");

        let bad: ProfileInput = serde_json::from_value(json!({
            "name": "m", "driver": "mysql", "color": "red"
        }))
        .expect("ProfileInput");
        let err = apply_input(&mut profile, bad).unwrap_err();
        assert!(err.contains("#rrggbb"), "{err}");
    }

    /// 用真实 SQLite 库跑一遍“删除 → 更新（含置 NULL）→ 插入”。
    #[test]
    fn apply_statements_roundtrip_sqlite() {
        let path = std::env::temp_dir().join(format!(
            "tessera-edit-{}.db",
            tessera_core::profile::new_id()
        ));
        let mut profile = ConnectionProfile::new("sqlite", "test");
        profile.database = path.to_string_lossy().to_string();

        let registry = tessera_drivers::default_registry();
        let mut connection = registry.connect(&profile).expect("connect sqlite");
        connection
            .query("CREATE TABLE t (id INTEGER PRIMARY KEY, name TEXT, qty INTEGER)")
            .unwrap();
        connection
            .query("INSERT INTO t (id, name, qty) VALUES (1, 'a', 10), (2, 'b', 20)")
            .unwrap();

        let changes = TableChangesInput {
            deletes: vec![vec![cell("id", json!(2))]],
            updates: vec![RowUpdateInput {
                key: vec![cell("id", json!(1))],
                set: vec![
                    cell("name", json!("z")),
                    cell("qty", serde_json::Value::Null),
                ],
            }],
            inserts: vec![vec![
                cell("id", json!(3)),
                cell("name", json!("c")),
                cell("qty", json!(30)),
            ]],
        };

        let driver = registry.find("sqlite").unwrap();
        let statements = build_table_change_statements(
            driver,
            &driver.qualified(None, "t"),
            &changes,
        )
        .unwrap();
        assert_eq!(statements.len(), 3);
        for statement in &statements {
            connection.query(statement).unwrap();
        }

        let result = connection
            .query("SELECT id, name, qty FROM t ORDER BY id")
            .unwrap();
        assert_eq!(result.rows.len(), 2);
        assert_eq!(result.rows[0][0], Value::Integer(1));
        assert_eq!(result.rows[0][1], Value::Text(String::from("z")));
        assert_eq!(result.rows[0][2], Value::Null);
        assert_eq!(result.rows[1][0], Value::Integer(3));

        connection.close();
        let _ = std::fs::remove_file(path);
    }

    /// 结构目录要能一次取回表、视图和各自的列（SQL 编辑器补全的数据源）。
    #[test]
    fn catalog_includes_tables_views_and_columns() {
        let path = std::env::temp_dir().join(format!(
            "tessera-catalog-{}.db",
            tessera_core::profile::new_id()
        ));
        let mut profile = ConnectionProfile::new("sqlite", "test");
        profile.database = path.to_string_lossy().to_string();

        let registry = tessera_drivers::default_registry();
        let mut connection = registry.connect(&profile).expect("connect sqlite");
        connection
            .query("CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT NOT NULL, email TEXT)")
            .unwrap();
        connection
            .query("CREATE VIEW v_users AS SELECT id, name FROM users")
            .unwrap();

        let (catalog, truncated) = connection.catalog_in(None).unwrap();
        assert!(!truncated);
        assert_eq!(catalog.len(), 2);

        let users = catalog
            .iter()
            .find(|entry| entry.table.name == "users")
            .expect("users table");
        assert_eq!(users.table.kind, tessera_core::TableKind::Table);
        let names: Vec<&str> = users.columns.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["id", "name", "email"]);
        assert_eq!(
            users.columns[0].type_name.as_deref(),
            Some("INTEGER")
        );
        assert!(users.columns[0].primary_key);
        assert!(users.columns[1].not_null);

        let view = catalog
            .iter()
            .find(|entry| entry.table.name == "v_users")
            .expect("v_users view");
        assert_eq!(view.table.kind, tessera_core::TableKind::View);

        connection.close();
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(test)]
mod alter_integration {
    use super::*;
    use tessera_core::{ColumnDef, TableAlter};

    /// 用真实 SQLite 跑一遍表设计器的语句：新增列 + 删除列。
    #[test]
    fn alter_table_roundtrip_sqlite() {
        let path = std::env::temp_dir().join(format!(
            "tessera-alter-{}.db",
            tessera_core::profile::new_id()
        ));
        let mut profile = ConnectionProfile::new("sqlite", "test");
        profile.database = path.to_string_lossy().to_string();

        let registry = tessera_drivers::default_registry();
        let mut connection = registry.connect(&profile).expect("connect sqlite");
        connection
            .query("CREATE TABLE t (id INTEGER PRIMARY KEY, legacy TEXT)")
            .unwrap();

        let alter = TableAlter {
            add: vec![ColumnDef {
                name: String::from("age"),
                type_name: String::from("INTEGER"),
                not_null: false,
                primary_key: false,
                default_value: None,
                comment: None,
                auto_increment: false,
                unsigned: false,
                zerofill: false,
            }],
            drop: vec![String::from("legacy")],
            ..Default::default()
        };
        connection.alter_table(&alter, None, "t").unwrap();

        let columns = connection.columns_in(None, "t").unwrap();
        let names: Vec<&str> = columns.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["id", "age"]);

        connection.close();
        let _ = std::fs::remove_file(path);
    }

    /// 带筛选的表数据语句要能在真实 SQLite 上执行并返回正确行数。
    #[test]
    fn filtered_page_query_sqlite() {
        let path = std::env::temp_dir().join(format!(
            "tessera-filter-{}.db",
            tessera_core::profile::new_id()
        ));
        let mut profile = ConnectionProfile::new("sqlite", "test");
        profile.database = path.to_string_lossy().to_string();

        let registry = tessera_drivers::default_registry();
        let mut connection = registry.connect(&profile).expect("connect sqlite");
        connection
            .query("CREATE TABLE t (id INTEGER PRIMARY KEY, status TEXT)")
            .unwrap();
        connection
            .query("INSERT INTO t (id, status) VALUES (1,'paid'),(2,'open'),(3,'paid')")
            .unwrap();

        let driver = registry.find("sqlite").unwrap();
        let mut page = TableQuery::new(None, String::from("t"), 10, 0);
        page.filter = String::from("status = 'paid'");
        page.order = vec![tessera_core::SortKey {
            column: String::from("id"),
            descending: true,
        }];

        let count = connection.query(&driver.table_count_sql(&page)).unwrap();
        assert_eq!(count.rows[0][0], tessera_core::Value::Integer(2));

        let rows = connection.query(&driver.table_page_sql(&page)).unwrap();
        assert_eq!(rows.rows.len(), 2);
        assert_eq!(rows.rows[0][0], tessera_core::Value::Integer(3));

        connection.close();
        let _ = std::fs::remove_file(path);
    }

    /// SQLite 之间同步：database 是文件路径，不能当作模式前缀。
    ///
    /// 命令层按 `namespace_or_database` 算模式前缀；这里用同样的规则跑一遍
    /// 真实的「转储 → 回放」，覆盖之前 `no such table: <路径>.sqlite_master` 的出错路径。
    #[test]
    fn transfer_between_sqlite_files_roundtrip() {
        let source_path = std::env::temp_dir().join(format!(
            "tessera-transfer-src-{}.db",
            tessera_core::profile::new_id()
        ));
        let target_path = std::env::temp_dir().join(format!(
            "tessera-transfer-dst-{}.db",
            tessera_core::profile::new_id()
        ));
        let mut source_profile = ConnectionProfile::new("sqlite", "src");
        source_profile.database = source_path.to_string_lossy().to_string();
        let mut target_profile = ConnectionProfile::new("sqlite", "dst");
        target_profile.database = target_path.to_string_lossy().to_string();

        let registry = tessera_drivers::default_registry();
        let source_driver = registry.find("sqlite").expect("sqlite driver");
        let target_driver = registry.find("sqlite").expect("sqlite driver");
        let mut source = registry.connect(&source_profile).expect("connect source");
        let mut target = registry.connect(&target_profile).expect("connect target");
        source
            .query("CREATE TABLE t (id INTEGER PRIMARY KEY, name TEXT)")
            .unwrap();
        source.query("INSERT INTO t VALUES (1, 'a')").unwrap();

        let options = tessera_core::TransferOptions {
            source_namespace: source_driver
                .namespace_or_database(None, &source_profile.database)
                .map(str::to_string),
            target_namespace: target_driver
                .namespace_or_database(None, &target_profile.database)
                .map(str::to_string),
            tables: vec![String::from("t")],
            drop_target: false,
            commit: true,
            clear_target: false,
            ignore_errors: false,
            insert_strategy: String::from("error"),
        };
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let stats = tessera_core::transfer(
            source.as_mut(),
            source_driver,
            target.as_mut(),
            target_driver,
            &options,
            &cancel,
            |_| {},
        )
        .expect("transfer");
        assert_eq!(stats.failed, 0);

        let rows = target.query("SELECT COUNT(*) FROM t").unwrap();
        assert_eq!(rows.rows[0][0], tessera_core::Value::Integer(1));

        source.close();
        target.close();
        let _ = std::fs::remove_file(source_path);
        let _ = std::fs::remove_file(target_path);
    }
}

/// SQL 语言服务：补全、悬停、诊断、文档符号，以及文档同步（didOpen / didChange）。
///
/// 请求与应答都是语言服务协议的形状（`kind` 标签 + 字段），
/// 服务本身在 `tessera-languageserver`，按文档缓存解析结果。
#[hostshim::command(rename_all = "camelCase")]
pub fn language_request(
    state: State<'_, AppState>,
    request: tessera_languageserver::Request,
) -> Result<tessera_languageserver::Response, String> {
    let mut server = state.language()?;
    Ok(server.handle(request))
}

/// 界面语言：设置里的取值、实际生效的语言、系统语言。
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UiLanguageDto {
    /// 设置里选的：`system` / `zh` / `en`。
    pub setting: String,
    /// 实际生效的语言：`zh` / `en`。
    pub language: &'static str,
    /// 系统语言；设置页的「跟随系统」后面显示它。
    pub system: &'static str,
}

#[hostshim::command(rename_all = "camelCase")]
pub fn ui_language(state: State<'_, AppState>) -> Result<UiLanguageDto, String> {
    let settings = state.settings()?;
    let setting = settings.get().language.clone();
    Ok(UiLanguageDto {
        language: crate::i18n::resolve(&setting),
        system: crate::i18n::system_language(),
        setting,
    })
}
