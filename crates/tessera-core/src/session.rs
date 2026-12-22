//! 连接会话 Actor：一个后台线程长期持有连接，UI 通过消息通道发命令。
//!
//! 同一连接上可以连续查询、开事务、浏览结构，而不必每次查询都重新连接。

use crate::driver::{
    ColumnInfo, DriverRegistry, QueryOptions, QueryResult, ServerLock, ServerSession, TableAlter,
    TableCatalog, TableInfo,
};
use crate::dump::{dump_sql_to, DumpOptions};
use crate::exec::{CommitType, ErrorChoice, ErrorHandling, ExecOptions, ScriptProcessor};
use crate::result_store::{estimate_result, ResultStore};
use crate::profile::ConnectionProfile;
use crate::script::{run_script, ScriptOptions, ScriptStats};
use std::io::Write as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tessera_sqlparse::{split_statements, Dialect};

/// 代用户执行的只读查询（AI 助手的工具调用）最多返回的行数。
///
/// 结果会原样进入模型的上下文，行数再多既占 token 也看不完；
/// 需要完整结果时由用户自己把 SQL 放进编辑器执行。
pub const READ_ONLY_MAX_ROWS: usize = 200;

/// 行数不超过这个值时，结果仍然一次塞进事件里。
///
/// 分块传输的价值在「行多、序列化贵」的时候。两千行以内的结果，
/// 多一次 IPC 往返反而比整包传更慢。
pub const INLINE_RESULT_ROWS: usize = 2000;

/// 内联结果的事件体积上限（字节，按字符串长度粗估）。
///
/// 只看行数不够：两千行、每行一个几百 KB 的 TEXT/BLOB，拼出来的 JSON
/// 能到几百 MB，经 IPC 交给 WebView 时直接把它撑崩。体积超了也走分块。
pub const INLINE_RESULT_BYTES: usize = 8 * 1024 * 1024;

/// 重连的重试间隔与次数上限。
///
/// 断线多半是网络抖动或服务端重启，前几次几乎总能连上；
/// 连续失败到上限就放弃，把状态交给前端去提示，免得后台无限重试。
const RECONNECT_RETRY_INTERVAL: Duration = Duration::from_secs(5);
const RECONNECT_MAX_ATTEMPTS: usize = 6;

/// 重连策略。抽成参数是为了让测试用零间隔跑完「连续失败后放弃」的路径。
#[derive(Debug, Clone, Copy)]
pub struct RetryPolicy {
    pub interval: Duration,
    pub max_attempts: usize,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            interval: RECONNECT_RETRY_INTERVAL,
            max_attempts: RECONNECT_MAX_ATTEMPTS,
        }
    }
}


#[derive(Debug)]
pub enum SessionCommand {
    Query {
        statements: Vec<String>,
        max_rows: usize,
        /// 该查询所属标签页的目标库/模式；`None` 表示沿用当前上下文。
        ///
        /// 每个查询标签页各自记住自己的库（对应查询窗口的
        /// 库/模式下拉），所以执行前按标签页切一次，
        /// 而不是依赖连接上那个被侧边栏改来改去的「当前库」。
        namespace: Option<String>,
        /// 出错策略与提交策略。编辑器执行用默认值（遇错即停、不回滚）；
        /// 脚本导入按用户选择传 `Ignore` / `EveryLines`。
        options: ExecOptions,
    },
    /// 表数据编辑保存：按顺序执行，只回传影响行数，不产生结果集事件。
    Apply {
        statements: Vec<String>,
    },
    Namespaces,
    Schema {
        namespace: Option<String>,
    },
    Columns {
        namespace: Option<String>,
        table: String,
    },
    /// 读表的外键关系（用于单元格跳转）。
    ForeignKeys {
        namespace: Option<String>,
        table: String,
    },
    /// 读完整表结构模型。结果通过 reply 通道直接返回，不走事件。
    TableModel {
        namespace: Option<String>,
        table: String,
        reply: Sender<crate::error::Result<Box<crate::schema::TableModel>>>,
    },
    /// 读无模式集合的概要（文档数、大小、索引），同步返回。
    CollectionInfo {
        namespace: Option<String>,
        collection: String,
        reply: Sender<crate::error::Result<crate::driver::CollectionInfo>>,
    },
    /// 读当前库各表的存储统计（大小、行数），同步返回。
    TableStats {
        namespace: Option<String>,
        reply: Sender<crate::error::Result<Vec<crate::driver::TableStat>>>,
    },
    /// 按 diff 执行结构变更。返回执行的语句。
    ApplyDiff {
        namespace: Option<String>,
        table: String,
        diff: Box<crate::schema::TableDiff>,
        reply: Sender<crate::error::Result<Vec<String>>>,
    },
    /// 预览结构变更。驱动可返回自建语句（SQLite 重建表），否则用通用 applier。
    PreviewDiff {
        namespace: Option<String>,
        table: String,
        diff: Box<crate::schema::TableDiff>,
        reply: Sender<crate::error::Result<Vec<crate::alter::AlterStatement>>>,
    },
    /// 生成表数据页的「取数据 / 数总数」两条语句。
    ///
    /// 连接可能要给语句加驱动相关的列（SQLite 无主键表加 rowid），
    /// 所以不能只靠命令层用 `Driver` 拼。
    PageStatements {
        page: Box<crate::driver::TableQuery>,
        reply: Sender<crate::error::Result<(String, String)>>,
    },
    /// 新建表：生成并执行 CREATE TABLE。
    CreateTable {
        model: Box<crate::schema::TableModel>,
        reply: Sender<crate::error::Result<Vec<String>>>,
    },
    /// 整库结构目录：表 + 列，供编辑器补全。
    Catalog {
        namespace: Option<String>,
    },
    /// 同步读目录：结果通过 reply 通道直接返回，不走事件。
    ///
    /// 全局搜索要用它：搜索是同步请求，等事件会把前端的 poll 搅乱。
    CatalogNow {
        namespace: Option<String>,
        reply: Sender<crate::error::Result<(Vec<TableCatalog>, bool)>>,
    },
    /// 同步读列：数据剖析要用。
    ColumnsNow {
        namespace: Option<String>,
        table: String,
        reply: Sender<crate::error::Result<Vec<ColumnInfo>>>,
    },
    /// 搜索用的查询：只回结果，不发事件。
    SearchQuery {
        sql: String,
        reply: Sender<crate::error::Result<QueryResult>>,
    },
    /// 分组面板的统计查询：先切到指定库 / 模式，再同步返回结果，不发事件。
    GroupQuery {
        sql: String,
        namespace: Option<String>,
        reply: Sender<crate::error::Result<QueryResult>>,
    },
    /// 导出用查询：切换库 / 模式后按指定行数上限同步返回结果。
    ExportQuery {
        sql: String,
        namespace: Option<String>,
        max_rows: usize,
        reply: Sender<crate::error::Result<QueryResult>>,
    },
    /// AI 助手代用户执行的查询：只允许只读语句，最多返回 [`READ_ONLY_MAX_ROWS`] 行。
    ///
    /// 会话线程内把关（见 [`crate::readonly::read_only_violation`]），不信任调用方。
    ReadOnlyQuery {
        sql: String,
        namespace: Option<String>,
        reply: Sender<crate::error::Result<QueryResult>>,
    },
    /// 整库结构（ER 图）：表、列、主键和外键，同步返回，不发事件。
    SchemaGraph {
        namespace: Option<String>,
        reply: Sender<crate::error::Result<Box<crate::schema_graph::SchemaGraph>>>,
    },
    /// 当前命名空间下的函数 / 存储过程目录。
    Routines {
        namespace: Option<String>,
        reply: Sender<crate::error::Result<Vec<crate::routine::RoutineInfo>>>,
    },
    /// 函数 / 存储过程的源码。
    RoutineSource {
        namespace: Option<String>,
        key: String,
        reply: Sender<crate::error::Result<crate::routine::RoutineSource>>,
    },
    /// 对象依赖（使用 / 被使用）。
    ObjectDependencies {
        namespace: Option<String>,
        object: String,
        reply: Sender<crate::error::Result<crate::dependency::ObjectDependencies>>,
    },
    /// 表的 DDL（同步返回，信息窗格内联展示；`Ddl` 是弹窗用的通知式命令）。
    TableDdl {
        namespace: Option<String>,
        table: String,
        reply: Sender<crate::error::Result<String>>,
    },
    /// 长尾服务器对象目录（事件 / 表空间 / 扩展）。
    ServerObjects {
        namespace: Option<String>,
        kind: crate::server_object::ServerObjectKind,
        reply: Sender<crate::error::Result<Vec<crate::server_object::ServerObject>>>,
    },
    /// 长尾对象的定义语句。
    ServerObjectDdl {
        namespace: Option<String>,
        kind: crate::server_object::ServerObjectKind,
        name: String,
        reply: Sender<crate::error::Result<String>>,
    },
    /// 可安装扩展清单。
    AvailableExtensions {
        reply: Sender<crate::error::Result<Vec<crate::server_object::AvailableExtension>>>,
    },
    Ddl {
        namespace: Option<String>,
        table: String,
    },
    ConnectionInfo,
    Databases,
    UseDatabase {
        database: String,
    },
    KeyDetail {
        namespace: Option<String>,
        key: String,
    },
    /// 数据库用户列表。
    Users,
    /// 授权记录列表。
    Grants,
    /// 授予权限。
    Grant {
        grantee: String,
        object: String,
        privilege: String,
    },
    /// 收回权限。
    Revoke {
        grantee: String,
        object: String,
        privilege: String,
    },

    /// 服务端会话列表（会话管理面板）。
    Sessions,
    /// 终止一个服务端会话。
    KillSession {
        id: String,
    },
    /// 服务端锁等待关系（锁等待面板）。
    Locks,
    /// 表设计器：执行 ALTER TABLE。
    AlterTable {
        namespace: Option<String>,
        table: String,
        alter: TableAlter,
    },
    /// 导出 SQL：把结构 + 数据渲染成脚本，由会话线程直接流式写入 `path`
    /// （对应「转储 SQL 文件」）。脚本不经过前端——整份经 IPC 搬运会把
    /// 主进程 / 渲染进程的 V8 堆撑爆，大库直接闪退。
    Dump {
        options: DumpOptions,
        path: String,
        /// 计划任务用的同步回执：结果同时仍以事件发给前端（手动导出靠它）。
        reply: Option<Sender<crate::error::Result<crate::dump::DumpStats>>>,
    },
    /// 运行 SQL 文件：从磁盘流式读取并逐条执行（对应 `NICON_EXECUTESQLFILE`）。
    ///
    /// 和 `Query` 的区别是文件不经过前端：大脚本整份读进 webview 会 OOM。
    RunScript {
        options: ScriptOptions,
    },
    /// 新建数据库 / 模式（对应 `acNewDatabase`）。
    CreateNamespace {
        name: String,
        options: crate::driver::NamespaceOptions,
    },
    /// 删除数据库 / 模式（对应 `acDropDatabase`）。
    DropNamespace {
        name: String,
    },
    /// 重命名数据库 / 模式。
    RenameNamespace {
        from: String,
        to: String,
    },
    /// 删除表 / 视图（批量）。
    ///
    /// 一次命令带全部目标，而不是前端逐条发：批量删除必须能一次拿到
    /// 「哪些删了、哪些为什么没删」，否则前端只能猜。
    DropTable {
        namespace: Option<String>,
        targets: Vec<crate::driver::DropTarget>,
    },
    /// 重命名表 / 视图（对应 `acRenameTableChild`）。
    RenameTable {
        namespace: Option<String>,
        from: String,
        to: String,
    },
    /// 复制表 / 视图（对应 `acDuplicateTableStructure` / `...StructureData`）。
    DuplicateTable {
        namespace: Option<String>,
        from: String,
        to: String,
        with_data: bool,
    },
    Begin,
    Commit,
    Rollback,
    Close,
}

#[derive(Debug)]
pub enum SessionEvent {
    Connected,
    ConnectFailed(String),
    /// 初始化 SQL 失败但被忽略（连接仍然成功）。
    BootstrapWarning(String),
    Namespaces(Vec<String>),
    Schema {
        namespace: Option<String>,
        tables: Vec<TableInfo>,
    },
    Columns {
        namespace: Option<String>,
        table: String,
        columns: Vec<ColumnInfo>,
    },
    /// 数据库用户列表。
    Users {
        users: Vec<crate::driver::DbUser>,
    },
    /// 授权记录列表。
    Grants {
        grants: Vec<crate::driver::Grant>,
    },
    /// 权限变更完成。
    GrantChanged {
        action: String,
        detail: String,
    },

    /// 表的外键关系。
    ForeignKeys {
        namespace: Option<String>,
        table: String,
        keys: Vec<crate::driver::ForeignKeyInfo>,
    },
    Catalog {
        namespace: Option<String>,
        tables: Vec<TableCatalog>,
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
        result: QueryResult,
    },
    Sessions {
        sessions: Vec<ServerSession>,
    },
    Locks {
        locks: Vec<ServerLock>,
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
    /// 转储完成：脚本已由会话线程写盘，这里只带路径与统计。
    DumpDone {
        path: String,
        tables: usize,
        rows: usize,
        /// 超过单表行数上限、只导出了部分数据的表；前端要提示。
        truncated_tables: Vec<String>,
    },
    DumpFailed {
        message: String,
    },
    /// 导出进度（逐表推进时推送）。
    DumpProgress {
        tables_done: usize,
        tables_total: usize,
        rows_done: usize,
        current: String,
        phase: String,
    },
    /// 运行 SQL 文件的进度：已执行语句数 + 字节进度。
    ScriptProgress {
        statements_done: usize,
        bytes_done: u64,
        bytes_total: u64,
        line: usize,
        failed: usize,
    },
    /// 勾选「遇到错误继续」时，逐条上报失败的语句。
    ScriptFailure {
        line: usize,
        preview: String,
        message: String,
    },
    /// 脚本执行结束（成功或被取消）。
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
    /// 库 / 表的增删改完成。`action` 是操作名（便于前端提示与刷新判断）。
    SchemaChanged {
        action: String,
        namespace: Option<String>,
        detail: String,
    },
    /// 库 / 表操作失败。
    SchemaChangeFailed {
        action: String,
        message: String,
    },
    /// 批量删除表 / 视图的结果。
    ///
    /// 成功删掉的进 `dropped`，没删掉的连同原因进 `failed`。
    /// 一次操作只发一条事件，前端据此给出确定的结论，不必猜。
    ObjectsDropped {
        namespace: Option<String>,
        dropped: Vec<String>,
        failed: Vec<crate::driver::DropFailure>,
    },
    Result {
        index: usize,
        total: usize,
        result: QueryResult,
        /// 这份结果在 `ResultStore` 里的 id。
        ///
        /// 行数据已经在 `result` 里，存一份是为了让前端能按 id 回取单个单元格的
        /// 完整内容——事件里的 BLOB 只带预览（见 [`crate::result_store::ResultStore::cell`]）。
        result_id: u64,
    },
    /// 查询产生了结果集。只带元数据，行数据通过 [`ResultStore`] 分块拉取。
    ///
    /// 小结果集仍然走 [`SessionEvent::Result`]（一次传完，省一次往返）；
    /// 行数超过 [`INLINE_RESULT_ROWS`] 才走这条。
    ResultReady {
        index: usize,
        total: usize,
        /// 在 `ResultStore` 里的 id，前端用它调 `result_rows`。
        result_id: u64,
        columns: Vec<crate::driver::Column>,
        row_count: u64,
        truncated: bool,
        elapsed_ms: u128,
    },
    QueryFailed {
        index: usize,
        cancelled: bool,
        message: String,
    },
    /// 脚本里某条语句出错，等待用户选择处理方式（停止 / 重试 / 跳过 / 全部忽略）。
    ScriptError {
        index: usize,
        message: String,
        has_more: bool,
    },
    QueryDone {
        statements: usize,
        affected: u64,
        elapsed_ms: u128,
    },
    ApplyDone {
        statements: usize,
        affected: u64,
        elapsed_ms: u128,
    },
    ApplyFailed {
        message: String,
    },
    TxState(bool),
    Error(String),
    /// 空闲探活发现连接已断，正在后台重连。
    Reconnecting {
        attempt: usize,
        message: String,
    },
    /// 重连成功，连接已恢复可用。
    Reconnected {
        /// 断线时还有未提交的事务，这些改动已随旧连接丢失。
        lost_transaction: bool,
    },
    /// 重连放弃（连续失败），会话到此结束。
    ReconnectFailed {
        message: String,
    },
    Closed,
}

pub struct SessionHandle {
    tx: Sender<SessionCommand>,
    rx: Receiver<SessionEvent>,
    cancel: Arc<AtomicBool>,
    /// 查询结果存储。前端按 `result_id` 从这里分块拉行。
    results: Arc<ResultStore>,
    /// 脚本出错时前端回传选择的通道。
    script_reply: ScriptReplySlot,
    /// 当前执行中的语句的取消句柄。
    ///
    /// 会话线程在开始执行前放进去，执行完取出来。`cancel` 从这里拿到句柄，
    /// 才能在语句执行中途把它打断（只置 `AtomicBool` 只能作用于语句之间）。
    cancel_slot: Arc<Mutex<Option<Box<dyn crate::driver::CancelHandle>>>>,
}

impl SessionHandle {
    /// 启动会话线程；`make_registry` 在会话线程内构造驱动注册表。
    pub fn spawn<F>(profile: ConnectionProfile, make_registry: F) -> Self
    where
        F: FnOnce() -> DriverRegistry + Send + 'static,
    {
        let keepalive = if profile.keepalive_sec == 0 {
            // 关闭保活：仍然用 recv_timeout 等命令，只是不再主动探活。
            Duration::from_secs(24 * 60 * 60)
        } else {
            Duration::from_secs(profile.keepalive_sec)
        };
        let retry = RetryPolicy {
            interval: RECONNECT_RETRY_INTERVAL,
            max_attempts: profile.reconnect_attempts as usize,
        };
        Self::spawn_with(profile, make_registry, keepalive, retry)
    }

    /// 同 [`spawn`](Self::spawn)，但探活周期与重连策略可调。
    ///
    /// 生产代码用默认值；测试要验证「空闲探活发现断线后重连」这条路径，
    /// 不能真等一分钟，所以把它开放出来。
    pub fn spawn_with<F>(
        profile: ConnectionProfile,
        make_registry: F,
        keepalive: Duration,
        retry: RetryPolicy,
    ) -> Self
    where
        F: FnOnce() -> DriverRegistry + Send + 'static,
    {
        let (tx, command_rx) = mpsc::channel::<SessionCommand>();
        let (event_tx, rx) = mpsc::channel::<SessionEvent>();
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_thread = Arc::clone(&cancel);
        let cancel_slot = Arc::new(Mutex::new(None));
        let cancel_slot_thread = Arc::clone(&cancel_slot);
        let script_reply: ScriptReplySlot = Arc::new(Mutex::new(None));
        let script_reply_thread = Arc::clone(&script_reply);
        // 预算用默认值（物理内存的 5%，夹在 64 MB 到 4 GB 之间）。
        // 精确的物理内存探测在桌面端做，core 不依赖平台 API。
        let results = Arc::new(ResultStore::default());
        let results_thread = Arc::clone(&results);
        let _ = std::thread::Builder::new()
            .name(format!("tessera-session-{}", profile.name))
            .spawn(move || {
                run_session(
                    profile,
                    make_registry,
                    command_rx,
                    event_tx,
                    SharedState {
                        cancel: cancel_thread,
                        results: results_thread,
                        cancel_slot: cancel_slot_thread,
                        script_reply: script_reply_thread,
                    },
                    keepalive,
                    retry,
                )
            });
        Self {
            tx,
            rx,
            cancel,
            results,
            cancel_slot,
            script_reply,
        }
    }

    pub fn send(&self, command: SessionCommand) -> bool {
        self.tx.send(command).is_ok()
    }

    /// 请求取消。
    ///
    /// 两件事同时做：
    /// 1. 置位 `AtomicBool`，让语句循环在两条语句之间停下
    /// 2. 取当前执行中的取消句柄，向服务端发中断（能打断正在跑的单条语句）
    ///
    /// 返回 `true` 表示服务端取消请求已送达；`false` 表示只能等语句自己结束。
    pub fn cancel(&self) -> bool {
        self.cancel.store(true, Ordering::Relaxed);
        let slot = self
            .cancel_slot
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        match slot.as_ref() {
            Some(handle) => handle.cancel().unwrap_or(false),
            None => false,
        }
    }

    /// 回答「脚本出错怎么办」。没有正在等待的询问时返回 `false`。
    pub fn answer_script_error(&self, choice: ErrorChoice) -> bool {
        let slot = self.script_reply.lock().unwrap_or_else(|e| e.into_inner());
        match slot.as_ref() {
            Some(reply) => reply.send(choice).is_ok(),
            None => false,
        }
    }

    /// 新查询开始前清除取消标志。
    pub fn reset_cancel(&self) {
        self.cancel.store(false, Ordering::Relaxed);
    }

    pub fn try_recv(&self) -> Option<SessionEvent> {
        self.rx.try_recv().ok()
    }

    pub fn recv_timeout(&self, timeout: std::time::Duration) -> Option<SessionEvent> {
        self.rx.recv_timeout(timeout).ok()
    }

    pub fn close(&self) {
        let _ = self.tx.send(SessionCommand::Close);
    }

    /// 分块拉取结果行。`result_id` 来自 [`SessionEvent::ResultReady`]。
    pub fn result_rows(
        &self,
        result_id: u64,
        offset: u64,
        limit: u32,
    ) -> std::result::Result<crate::result_store::RowsChunk, crate::result_store::RowsError>
    {
        self.results.rows(result_id, offset, limit)
    }

    /// 释放一个结果集（标签页关闭时调用）。
    pub fn release_result(&self, result_id: u64) {
        self.results.release(result_id);
    }

    /// 取一个单元格的完整值；`result_id` 来自 [`SessionEvent::Result`] 或
    /// [`SessionEvent::ResultReady`]。
    pub fn result_cell(
        &self,
        result_id: u64,
        row: u64,
        column: usize,
    ) -> std::result::Result<crate::value::Value, crate::result_store::RowsError> {
        self.results.cell(result_id, row, column)
    }
}

impl Drop for SessionHandle {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        let _ = self.tx.send(SessionCommand::Close);
    }
}

/// 这条语句是否是写操作。
///
/// 用语句分类而不是正则：`tessera_sqlparse::classify` 已经处理了
/// 注释、字符串与方言差异，直接复用比再写一套判断可靠。
fn is_write_statement(sql: &str) -> bool {
    matches!(
        tessera_sqlparse::classify(sql),
        tessera_sqlparse::StatementKind::Dml | tessera_sqlparse::StatementKind::Ddl
    )
}

/// 手动提交模式下，在执行前先开一个事务。
///
/// 「手动提交」来自两处：连接属性里关掉了「自动提交」，或全局提交策略是
/// 「不自动提交」。不先 `BEGIN` 的话，服务端会把每条语句各自提交，开关就成了空话。
/// 已经在事务里时不重复开；驱动不支持事务（ClickHouse / Mongo / HTTP 隧道）时
/// 按自动提交照常执行。
///
/// Redis 例外：它的 `MULTI` 会把后续命令全部排队、不返回结果，没法套用
/// 「执行前自动开事务」，它的事务只由工具栏按钮显式控制。
fn begin_if_manual(
    connection: &mut dyn crate::driver::Connection,
    manual: bool,
    driver: &str,
) -> crate::error::Result<()> {
    if !manual || driver == "redis" || connection.in_transaction() {
        return Ok(());
    }
    match connection.begin() {
        Err(crate::error::TesseraError::Unsupported(_)) => Ok(()),
        other => other,
    }
}

/// 库 / 表操作的结果统一发一对事件：成功发 `SchemaChanged`，失败发 `SchemaChangeFailed`。
fn emit_schema_change(
    event_tx: &Sender<SessionEvent>,
    action: &str,
    namespace: Option<String>,
    detail: String,
    result: crate::error::Result<()>,
) {
    match result {
        Ok(()) => {
            let _ = event_tx.send(SessionEvent::SchemaChanged {
                action: action.to_string(),
                namespace,
                detail,
            });
        }
        Err(err) => {
            let _ = event_tx.send(SessionEvent::SchemaChangeFailed {
                action: action.to_string(),
                message: err.to_string(),
            });
        }
    }
}

/// 脚本出错时前端回传选择的通道（一次一条，用完清空）。
type ScriptReplySlot = Arc<Mutex<Option<mpsc::Sender<ErrorChoice>>>>;

/// 会话线程与外部共享的状态。
///
/// 三样东西都要被 `SessionHandle` 与线程同时持有，打包成一个结构体
/// 既避免参数列表过长，也让「哪些状态是跨线程共享的」一眼可见。
struct SharedState {
    cancel: Arc<AtomicBool>,
    results: Arc<ResultStore>,
    cancel_slot: Arc<Mutex<Option<Box<dyn crate::driver::CancelHandle>>>>,
    /// 脚本出错时前端回传选择的通道（一次一条，用完清空）。
    script_reply: ScriptReplySlot,
}

fn run_session<F>(
    profile: ConnectionProfile,
    make_registry: F,
    command_rx: Receiver<SessionCommand>,
    event_tx: Sender<SessionEvent>,
    shared: SharedState,
    keepalive: Duration,
    retry: RetryPolicy,
) where
    F: FnOnce() -> DriverRegistry,
{
    let registry = make_registry();
    // 转储需要驱动的方言钩子；拿不到驱动时整个会话都无法建立。
    let driver = match registry.find(&profile.driver) {
        Some(driver) => driver,
        None => {
            let _ = event_tx.send(SessionEvent::ConnectFailed(format!(
                "未找到驱动: {}",
                profile.driver
            )));
            let _ = event_tx.send(SessionEvent::Closed);
            return;
        }
    };
    let mut connection = match registry.connect(&profile) {
        Ok(connection) => connection,
        Err(err) => {
            let _ = event_tx.send(SessionEvent::ConnectFailed(err.to_string()));
            let _ = event_tx.send(SessionEvent::Closed);
            return;
        }
    };
    // 有些驱动的 connect 只是构造连接对象、不发任何请求（ClickHouse 的 HTTP 接口
    // 就是如此），不先做一次真实往返就会把已经停掉的服务端报成“已连接”。
    if let Err(err) = connection.ping() {
        let _ = event_tx.send(SessionEvent::ConnectFailed(err.to_string()));
        let _ = event_tx.send(SessionEvent::Closed);
        return;
    }
    if let Err(message) = run_bootstrap(connection.as_mut(), &profile) {
        let _ = event_tx.send(SessionEvent::ConnectFailed(message));
        let _ = event_tx.send(SessionEvent::Closed);
        return;
    }
    let _ = event_tx.send(SessionEvent::Connected);
    let _ = event_tx.send(SessionEvent::TxState(connection.in_transaction()));

    // 断线前的查询上下文。重连后的连接是一条全新的服务端会话，
    // 库 / 模式要按这里的记录补回去，否则查询会悄悄落到默认库上。
    let mut context = SessionContext::default();
    // 只读模式：会话层拦截所有写操作。
    let read_only = profile.read_only;

    loop {
        // `recv_timeout` 本身就是空闲计时器：有命令就立即返回（连接在被使用，
        // 无需保活），静默满一个周期才走到下面的探活分支。
        let command = match command_rx.recv_timeout(keepalive) {
            Ok(command) => command,
            // 空闲到点：探活一次，把服务端和 NAT 的空闲超时挡在外面。
            Err(RecvTimeoutError::Timeout) => {
                if connection.needs_keepalive() && connection.ping().is_err() {
                    match reconnect(&registry, &profile, &context, &event_tx, retry) {
                        Some(fresh) => connection = fresh,
                        None => break,
                    }
                }
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => break,
        };

        // 只读守卫：结构类命令一律拒绝。
        //
        // `Query` 与 `Apply` 在各自分支里拦（它们要按语句逐条判断），
        // 这里的命令本身就是写操作，直接整条拒掉。带 reply 通道的命令
        // 必须回错误，否则调用方会一直等到超时。
        if read_only {
            let action = match &command {
                SessionCommand::AlterTable { .. } => Some("修改表结构"),
                SessionCommand::CreateTable { .. } => Some("新建表"),
                SessionCommand::ApplyDiff { .. } => Some("修改表结构"),
                SessionCommand::CreateNamespace { .. } => Some("新建数据库"),
                SessionCommand::DropNamespace { .. } => Some("删除数据库"),
                SessionCommand::RenameNamespace { .. } => Some("重命名数据库"),
                SessionCommand::DropTable { .. } => Some("删除表"),
                SessionCommand::RenameTable { .. } => Some("重命名表"),
                SessionCommand::DuplicateTable { .. } => Some("复制表"),
                SessionCommand::Grant { .. } => Some("授权"),
                SessionCommand::Revoke { .. } => Some("回收权限"),
                SessionCommand::KillSession { .. } => Some("终止其他会话"),
                SessionCommand::RunScript { .. } => Some("运行 SQL 文件"),
                _ => None,
            };
            if let Some(action) = action {
                let message = format!("当前连接是只读模式，拒绝{action}");
                match &command {
                    SessionCommand::CreateTable { reply, .. }
                    | SessionCommand::ApplyDiff { reply, .. } => {
                        let _ = reply.send(Err(crate::error::TesseraError::Unsupported(
                            message,
                        )));
                    }
                    _ => {
                        let _ = event_tx.send(SessionEvent::Error(message));
                    }
                }
                continue;
            }
        }

        match command {
            SessionCommand::Close => break,
            SessionCommand::Query {
                statements,
                max_rows,
                namespace,
                options,
            } => {
                let started = Instant::now();
                let total = statements.len();
                // 每次执行都从「未取消」开始：否则上一次查询的取消会
                // 让这一次刚发出去就被打断（定时任务尤其容易撞上）。
                shared.cancel.store(false, Ordering::Relaxed);

                // 只读连接：按语句判断，任何写入类语句都拒绝。
                if read_only {
                    let dialect = Dialect::from_driver(&profile.driver);
                    if let Some((index, reason)) = statements.iter().enumerate().find_map(
                        |(index, sql)| {
                            crate::readonly::read_only_violation(sql, dialect)
                                .map(|reason| (index, reason))
                        },
                    ) {
                        let _ = event_tx.send(SessionEvent::QueryFailed {
                            index,
                            cancelled: false,
                            message: format!("当前连接是只读模式：{reason}"),
                        });
                        let _ = event_tx.send(SessionEvent::QueryDone {
                            statements: 0,
                            affected: 0,
                            elapsed_ms: started.elapsed().as_millis(),
                        });
                        continue;
                    }
                }

                // 先把会话切到该标签页的库：同一个连接上可能同时开着
                // 指向不同库的查询标签页，执行前按标签页对齐上下文。
                if let Err(err) = connection.use_namespace(namespace.as_deref()) {
                    let _ = event_tx.send(SessionEvent::QueryFailed {
                        index: 0,
                        cancelled: false,
                        message: format!("切换数据库失败：{err}"),
                    });
                    let _ = event_tx.send(SessionEvent::QueryDone {
                        statements: 0,
                        affected: 0,
                        elapsed_ms: started.elapsed().as_millis(),
                    });
                    continue;
                }
                // 切库成功才记：失败时连接仍在原来的库上。
                context.namespace = namespace.clone();

                // 手动提交：先开事务再执行（见 `begin_if_manual`）。
                let manual = !profile.autocommit || options.commit_type == CommitType::NoCommit;
                if let Err(err) = begin_if_manual(connection.as_mut(), manual, &profile.driver) {
                    let _ = event_tx.send(SessionEvent::QueryFailed {
                        index: 0,
                        cancelled: false,
                        message: format!("开启事务失败：{err}"),
                    });
                    let _ = event_tx.send(SessionEvent::QueryDone {
                        statements: 0,
                        affected: 0,
                        elapsed_ms: started.elapsed().as_millis(),
                    });
                    continue;
                }

                // 执行调度交给 ScriptProcessor：错误策略、分批提交都在那里，
                // 会话层只负责把结果事件转发给前端。
                let exec_options = {
                    let mut options = ExecOptions {
                        max_rows,
                        ..options
                    };
                    // 连接属性关掉自动提交时，会话已经先开事务；把提交策略
                    // 同步成 NoCommit，否则「停止并提交」永远不会提交，
                    // 用户选的和实际执行的对不上。
                    if !profile.autocommit && options.commit_type == CommitType::Autocommit {
                        options.commit_type = CommitType::NoCommit;
                    }
                    options
                };
                // 把取消句柄放进槽位，`cancel` 命令才能打断正在跑的语句。
                {
                    let mut slot = shared
                        .cancel_slot
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    *slot = connection.cancel_handle();
                }
                let outcome = {
                    let mut processor =
                        ScriptProcessor::new(connection.as_mut(), exec_options);
                    if exec_options.error_handling == ErrorHandling::Ask {
                        let reply_slot = Arc::clone(&shared.script_reply);
                        let cancel_flag = Arc::clone(&shared.cancel);
                        let events = event_tx.clone();
                        processor.set_error_resolver(Box::new(
                            move |index, message, has_more| {
                                let (reply_tx, reply_rx) = mpsc::channel();
                                {
                                    let mut slot = reply_slot
                                        .lock()
                                        .unwrap_or_else(|e| e.into_inner());
                                    *slot = Some(reply_tx);
                                }
                                let _ = events.send(SessionEvent::ScriptError {
                                    index,
                                    message: message.to_string(),
                                    has_more,
                                });
                                let choice = loop {
                                    // 等待期间仍然响应取消（Esc / 断开连接）。
                                    if cancel_flag.load(Ordering::Relaxed) {
                                        break ErrorChoice::Stop;
                                    }
                                    match reply_rx.recv_timeout(Duration::from_millis(100)) {
                                        Ok(choice) => break choice,
                                        Err(mpsc::RecvTimeoutError::Timeout) => continue,
                                        Err(mpsc::RecvTimeoutError::Disconnected) => {
                                            break ErrorChoice::Stop;
                                        }
                                    }
                                };
                                let mut slot = reply_slot
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner());
                                *slot = None;
                                choice
                            },
                        ));
                    }
                    processor.run(
                        &statements,
                        |executed| {
                            let result = executed.result;
                            // 行数少、体积也小才内联。只看行数会让
                            // 「两千行大文本」拼出几百 MB 的 JSON 把 WebView 撑崩。
                            let fits_inline = result.rows.len() <= INLINE_RESULT_ROWS
                                && estimate_result(&result) <= INLINE_RESULT_BYTES;
                            if fits_inline {
                                // 小结果直接塞事件，省一次 IPC 往返。同时存一份：
                                // 事件里的 BLOB 只带预览，完整内容凭 result_id 回取。
                                let meta = shared.results.insert(result.clone());
                                let _ = event_tx.send(SessionEvent::Result {
                                    index: executed.index,
                                    total,
                                    result_id: meta.id,
                                    result,
                                });
                            } else {
                                // 大结果存起来，只发元数据。
                                let meta = shared.results.insert(result);
                                let _ = event_tx.send(SessionEvent::ResultReady {
                                    index: executed.index,
                                    total,
                                    result_id: meta.id,
                                    columns: meta.columns,
                                    row_count: meta.row_count,
                                    truncated: meta.truncated,
                                    elapsed_ms: meta.elapsed_ms,
                                });
                            }
                        },
                        || shared.cancel.load(Ordering::Relaxed),
                    )
                };

                // 执行结束，清掉句柄：之后到来的 cancel 不该再打服务端。
                {
                    let mut slot = shared
                        .cancel_slot
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    *slot = None;
                }

                // 取消与失败各发一个事件；`Ignore` 策略下逐条上报失败。
                if outcome.cancelled {
                    let _ = event_tx.send(SessionEvent::QueryFailed {
                        index: outcome.executed,
                        cancelled: true,
                        message: String::from("已取消"),
                    });
                } else {
                    for failure in &outcome.failures {
                        let _ = event_tx.send(SessionEvent::QueryFailed {
                            index: failure.index,
                            cancelled: false,
                            message: failure.message.clone(),
                        });
                    }
                }
                let _ = event_tx.send(SessionEvent::QueryDone {
                    statements: outcome.executed,
                    affected: outcome.affected,
                    elapsed_ms: outcome.elapsed_ms,
                });
                let _ = event_tx.send(SessionEvent::TxState(connection.in_transaction()));
            }
            SessionCommand::Apply { statements } => {
                shared.cancel.store(false, Ordering::Relaxed);
                // 只读连接拒绝任何写操作。检查放在这里而不是驱动层：
                // 驱动不知道连接配置，会话层才有 profile。
                if read_only && statements.iter().any(|sql| is_write_statement(sql)) {
                    let _ = event_tx.send(SessionEvent::ApplyFailed {
                        message: String::from("当前连接是只读模式，拒绝执行写操作"),
                    });
                    continue;
                }
                // 表数据的保存同样遵守手动提交：改动留在事务里，等用户提交或回滚。
                if let Err(err) = begin_if_manual(connection.as_mut(), !profile.autocommit, &profile.driver) {
                    let _ = event_tx.send(SessionEvent::ApplyFailed {
                        message: format!("开启事务失败：{err}"),
                    });
                    continue;
                }
                let started = Instant::now();
                let mut affected = 0u64;
                let mut executed = 0usize;
                let mut failure: Option<String> = None;

                for sql in statements.iter() {
                    if shared.cancel.load(Ordering::Relaxed) {
                        failure = Some(String::from("已取消"));
                        break;
                    }
                    match connection.query_with(sql, QueryOptions { max_rows: 1 }) {
                        Ok(result) => {
                            executed += 1;
                            affected += result.affected_rows.unwrap_or(0);
                        }
                        Err(err) => {
                            failure = Some(err.to_string());
                            break;
                        }
                    }
                }

                match failure {
                    Some(message) => {
                        let _ = event_tx.send(SessionEvent::ApplyFailed { message });
                    }
                    None => {
                        let _ = event_tx.send(SessionEvent::ApplyDone {
                            statements: executed,
                            affected,
                            elapsed_ms: started.elapsed().as_millis(),
                        });
                    }
                }
                let _ = event_tx.send(SessionEvent::TxState(connection.in_transaction()));
            }
            SessionCommand::Namespaces => match connection.namespaces() {
                Ok(namespaces) => {
                    let _ = event_tx.send(SessionEvent::Namespaces(namespaces));
                }
                Err(err) => {
                    let _ = event_tx.send(SessionEvent::Error(err.to_string()));
                }
            },
            SessionCommand::Schema { namespace } => {
                match connection.schema_in(namespace.as_deref()) {
                    Ok(tables) => {
                        let _ = event_tx.send(SessionEvent::Schema { namespace, tables });
                    }
                    Err(err) => {
                        let _ = event_tx.send(SessionEvent::Error(err.to_string()));
                    }
                }
            }
            SessionCommand::TableModel {
                namespace,
                table,
                reply,
            } => {
                let result = connection
                    .table_model(namespace.as_deref(), &table)
                    .map(Box::new);
                let _ = reply.send(result);
            }
            SessionCommand::CollectionInfo {
                namespace,
                collection,
                reply,
            } => {
                let result = connection.collection_info(namespace.as_deref(), &collection);
                let _ = reply.send(result);
            }
            SessionCommand::TableStats { namespace, reply } => {
                let result = connection.table_stats(namespace.as_deref());
                let _ = reply.send(result);
            }
            SessionCommand::CreateTable { model, reply } => {
                // 先切到目标库/模式：MySQL 的 ALTER/CREATE 不带库前缀，
                // 依赖连接当前库；PostgreSQL 依赖 search_path。
                let result = connection
                    .use_namespace(model.namespace.as_deref())
                    .and_then(|()| connection.create_table(&profile.driver, &model));
                let _ = reply.send(result);
            }
            SessionCommand::ApplyDiff {
                namespace,
                table,
                diff,
                reply,
            } => {
                let result = connection
                    .use_namespace(namespace.as_deref())
                    .and_then(|()| connection.apply_diff(namespace.as_deref(), &table, &diff));
                let _ = reply.send(result);
            }
            SessionCommand::PreviewDiff {
                namespace,
                table,
                diff,
                reply,
            } => {
                let result = connection
                    .preview_diff(namespace.as_deref(), &table, &diff)
                    .and_then(|rebuilt| match rebuilt {
                        Some(statements) => Ok(statements),
                        None => {
                            let applier = crate::alter::applier_for(&profile.driver)
                                .ok_or_else(|| {
                                    crate::error::TesseraError::Unsupported(format!(
                                        "{} 不支持结构变更",
                                        profile.driver
                                    ))
                                })?;
                            applier
                                .apply(&table, &diff)
                                .map_err(crate::error::TesseraError::Unsupported)
                        }
                    });
                let _ = reply.send(result);
            }
            SessionCommand::PageStatements { page, reply } => {
                let page_sql = connection.table_page_sql(driver, &page);
                let count_sql = driver.table_count_sql(&page);
                let _ = reply.send(Ok((page_sql, count_sql)));
            }
            SessionCommand::ForeignKeys { namespace, table } => {
                match connection.foreign_keys(namespace.as_deref(), &table) {
                    Ok(keys) => {
                        let _ = event_tx.send(SessionEvent::ForeignKeys {
                            namespace,
                            table,
                            keys,
                        });
                    }
                    Err(err) => {
                        let _ = event_tx.send(SessionEvent::Error(err.to_string()));
                    }
                }
            }
            SessionCommand::Columns { namespace, table } => {
                match connection.columns_in(namespace.as_deref(), &table) {
                    Ok(columns) => {
                        let _ = event_tx.send(SessionEvent::Columns {
                            namespace,
                            table,
                            columns,
                        });
                    }
                    Err(err) => {
                        let _ = event_tx.send(SessionEvent::Error(err.to_string()));
                    }
                }
            }
            SessionCommand::ColumnsNow {
                namespace,
                table,
                reply,
            } => {
                let result = connection.columns_in(namespace.as_deref(), &table);
                let _ = reply.send(result);
            }
            SessionCommand::CatalogNow { namespace, reply } => {
                let result = connection.catalog_in(namespace.as_deref());
                let _ = reply.send(result);
            }
            SessionCommand::SchemaGraph { namespace, reply } => {
                let result = connection
                    .schema_graph(namespace.as_deref())
                    .map(Box::new);
                let _ = reply.send(result);
            }
            SessionCommand::Routines { namespace, reply } => {
                let _ = reply.send(connection.routines_in(namespace.as_deref()));
            }
            SessionCommand::RoutineSource {
                namespace,
                key,
                reply,
            } => {
                let _ = reply.send(connection.routine_source(namespace.as_deref(), &key));
            }
            SessionCommand::ObjectDependencies {
                namespace,
                object,
                reply,
            } => {
                let _ = reply.send(connection.object_dependencies(namespace.as_deref(), &object));
            }
            SessionCommand::TableDdl {
                namespace,
                table,
                reply,
            } => {
                let _ = reply.send(connection.table_ddl(namespace.as_deref(), &table));
            }
            SessionCommand::ServerObjects {
                namespace,
                kind,
                reply,
            } => {
                let _ = reply.send(connection.server_objects_in(namespace.as_deref(), kind));
            }
            SessionCommand::ServerObjectDdl {
                namespace,
                kind,
                name,
                reply,
            } => {
                let _ = reply.send(connection.server_object_ddl(
                    namespace.as_deref(),
                    kind,
                    &name,
                ));
            }
            SessionCommand::AvailableExtensions { reply } => {
                let _ = reply.send(connection.available_extensions());
            }
            SessionCommand::SearchQuery { sql, reply } => {
                // 搜索只要前 N 行，给一个保守上限。
                let result = connection.query_with(&sql, QueryOptions { max_rows: 200 });
                let _ = reply.send(result);
            }

            SessionCommand::GroupQuery {
                sql,
                namespace,
                reply,
            } => {
                // 与查询标签页一样先对齐库 / 模式：分组语句里的表名不带库前缀时，
                // 要落到发起面板的那个标签页所在的库上。
                let result = if read_only && is_write_statement(&sql) {
                    Err(crate::error::TesseraError::Unsupported(
                        "只读模式下不能执行这条语句".to_string(),
                    ))
                } else {
                    connection
                        .use_namespace(namespace.as_deref())
                        .and_then(|()| {
                            // 201 行：第 201 行只用来判断「分组超过 200 个」。
                            connection.query_with(&sql, QueryOptions { max_rows: 201 })
                        })
                };
                if result.is_ok() {
                    // 切库成功才记：失败时连接仍在原来的库上。
                    context.namespace = namespace;
                }
                let _ = reply.send(result);
            }

            SessionCommand::ExportQuery {
                sql,
                namespace,
                max_rows,
                reply,
            } => {
                // 导出只允许读语句；写语句在只读连接上拒绝。
                let result = if read_only && is_write_statement(&sql) {
                    Err(crate::error::TesseraError::Unsupported(
                        "只读模式下不能执行这条语句".to_string(),
                    ))
                } else {
                    connection
                        .use_namespace(namespace.as_deref())
                        .and_then(|()| {
                            connection.query_with(&sql, QueryOptions { max_rows })
                        })
                };
                if result.is_ok() {
                    context.namespace = namespace;
                }
                let _ = reply.send(result);
            }

            SessionCommand::ReadOnlyQuery {
                sql,
                namespace,
                reply,
            } => {
                let result = match crate::readonly::read_only_violation(
                    &sql,
                    tessera_sqlparse::Dialect::from_driver(&profile.driver),
                ) {
                    Some(reason) => Err(crate::error::TesseraError::Unsupported(reason)),
                    None => connection
                        .use_namespace(namespace.as_deref())
                        .and_then(|()| {
                            connection.query_with(&sql, QueryOptions {
                                max_rows: READ_ONLY_MAX_ROWS,
                            })
                        }),
                };
                if result.is_ok() {
                    context.namespace = namespace;
                }
                let _ = reply.send(result);
            }

            SessionCommand::Catalog { namespace } => {
                match connection.catalog_in(namespace.as_deref()) {
                    Ok((tables, truncated)) => {
                        let _ = event_tx.send(SessionEvent::Catalog {
                            namespace,
                            tables,
                            truncated,
                        });
                    }
                    Err(err) => {
                        let _ = event_tx.send(SessionEvent::Error(err.to_string()));
                    }
                }
            }
            SessionCommand::Ddl { namespace, table } => {
                match connection.table_ddl(namespace.as_deref(), &table) {
                    Ok(ddl) => {
                        let _ = event_tx.send(SessionEvent::Ddl { table, ddl });
                    }
                    Err(err) => {
                        let _ = event_tx.send(SessionEvent::Error(err.to_string()));
                    }
                }
            }
            SessionCommand::KeyDetail { namespace, key } => {
                match connection.key_detail(namespace.as_deref(), &key) {
                    Ok(result) => {
                        let _ = event_tx.send(SessionEvent::KeyDetail { key, result });
                    }
                    Err(err) => {
                        let _ = event_tx.send(SessionEvent::Error(err.to_string()));
                    }
                }
            }
            SessionCommand::Users => match connection.users() {
                Ok(users) => {
                    let _ = event_tx.send(SessionEvent::Users { users });
                }
                Err(err) => {
                    let _ = event_tx.send(SessionEvent::Error(err.to_string()));
                }
            },
            SessionCommand::Grants => match connection.grants() {
                Ok(grants) => {
                    let _ = event_tx.send(SessionEvent::Grants { grants });
                }
                Err(err) => {
                    let _ = event_tx.send(SessionEvent::Error(err.to_string()));
                }
            },
            SessionCommand::Grant {
                grantee,
                object,
                privilege,
            } => {
                let result = connection.grant(&grantee, &object, &privilege);
                let detail = format!("{privilege} ON {object} → {grantee}");
                emit_schema_change(&event_tx, "grant", None, detail, result);
            }
            SessionCommand::Revoke {
                grantee,
                object,
                privilege,
            } => {
                let result = connection.revoke(&grantee, &object, &privilege);
                let detail = format!("{privilege} ON {object} ← {grantee}");
                emit_schema_change(&event_tx, "revoke", None, detail, result);
            }
            SessionCommand::Sessions => match connection.sessions() {
                Ok(sessions) => {
                    let _ = event_tx.send(SessionEvent::Sessions { sessions });
                }
                Err(err) => {
                    let _ = event_tx.send(SessionEvent::Error(err.to_string()));
                }
            },
            SessionCommand::KillSession { id } => match connection.kill_session(&id) {
                Ok(()) => {
                    let _ = event_tx.send(SessionEvent::SessionKilled { id });
                }
                Err(err) => {
                    let _ = event_tx.send(SessionEvent::Error(err.to_string()));
                }
            },
            SessionCommand::Locks => match connection.locks() {
                Ok(locks) => {
                    let _ = event_tx.send(SessionEvent::Locks { locks });
                }
                Err(err) => {
                    let _ = event_tx.send(SessionEvent::Error(err.to_string()));
                }
            },
            SessionCommand::AlterTable {
                namespace,
                table,
                alter,
            } => {
                let result = connection
                    .use_namespace(namespace.as_deref())
                    .and_then(|()| connection.alter_table(&alter, namespace.as_deref(), &table));
                match result {
                    Ok(()) => {
                        let _ = event_tx.send(SessionEvent::AlterDone { statements: 1 });
                    }
                    Err(err) => {
                        let _ = event_tx.send(SessionEvent::AlterFailed {
                            message: err.to_string(),
                        });
                    }
                }
            }
            SessionCommand::Dump {
                options,
                path,
                reply,
            } => {
                // 转储走会话线程，避免与查询抢同一连接。
                // 进度事件可能很密集（每张表两次），这里按「阶段 + 表数 + 行数」去重，
                // 只在真正推进时才发，避免把事件队列刷爆。
                let mut last_sent: Option<(crate::dump::DumpPhase, usize, usize)> = None;
                // 脚本直接流式写盘：整份经事件回传再落盘会在 V8 里驻留多份
                // 副本，大库把主进程撑爆（实测「导出 SQL 闪退」就是这个原因）。
                let result = (|| -> crate::error::Result<crate::dump::DumpStats> {
                    if let Some(parent) = std::path::Path::new(&path).parent() {
                        if !parent.as_os_str().is_empty() {
                            std::fs::create_dir_all(parent)?;
                        }
                    }
                    let file = std::fs::File::create(&path)?;
                    let mut writer = std::io::BufWriter::new(file);
                    let stats = dump_sql_to(
                        connection.as_mut(),
                        driver,
                        &options,
                        &mut writer,
                        |progress| {
                            let key = (progress.phase, progress.tables_done, progress.rows_done);
                            if last_sent == Some(key) {
                                return;
                            }
                            last_sent = Some(key);
                            let _ = event_tx.send(SessionEvent::DumpProgress {
                                tables_done: progress.tables_done,
                                tables_total: progress.tables_total,
                                rows_done: progress.rows_done,
                                current: progress.current.clone(),
                                phase: match progress.phase {
                                    crate::dump::DumpPhase::ReadingCatalog => "readingCatalog",
                                    crate::dump::DumpPhase::WritingTables => "writingTables",
                                    crate::dump::DumpPhase::Finishing => "finishing",
                                }
                                .to_string(),
                            });
                        },
                    )?;
                    writer.flush()?;
                    Ok(stats)
                })();
                match result {
                    Ok(stats) => {
                        let _ = event_tx.send(SessionEvent::DumpDone {
                            path: path.clone(),
                            tables: stats.tables,
                            rows: stats.rows,
                            truncated_tables: stats.truncated_tables.clone(),
                        });
                        if let Some(reply) = reply {
                            let _ = reply.send(Ok(stats));
                        }
                    }
                    Err(err) => {
                        let _ = event_tx.send(SessionEvent::DumpFailed {
                            message: err.to_string(),
                        });
                        if let Some(reply) = reply {
                            let _ = reply.send(Err(err));
                        }
                    }
                }
            }
            SessionCommand::RunScript { options } => {
                // 脚本走会话线程：同一连接上不能并发跑两条命令。
                // 进度按「语句数 + 已读字节」去重，几十万条语句的脚本不会把事件队列刷爆。
                //
                // 字节位置必须进去重键：`run_script` 结束前会把 `bytes_done` 补到文件
                // 大小再上报一次，那次语句数没变，只按语句数去重会把这条「100%」丢掉，
                // 弹窗就永远停在 99%。
                let started = Instant::now();
                let mut last_sent: Option<(usize, u64)> = None;
                let mut last_failure = 0usize;
                let mut failure_summary: Option<String> = None;
                let result = run_script(
                    connection.as_mut(),
                    &options,
                    &shared.cancel,
                    |progress| {
                        let key = (progress.statements_done, progress.bytes_done);
                        if last_sent == Some(key) {
                            return;
                        }
                        last_sent = Some(key);
                        let _ = event_tx.send(SessionEvent::ScriptProgress {
                            statements_done: progress.statements_done,
                            bytes_done: progress.bytes_done,
                            bytes_total: progress.bytes_total,
                            line: progress.line,
                            failed: progress.failed,
                        });
                    },
                    |failure| {
                        // 失败明细不节流（数量通常很少），但要留个摘要给结束事件。
                        last_failure += 1;
                        if failure_summary.is_none() {
                            failure_summary = Some(format!(
                                "第 {} 行：{}",
                                failure.line, failure.message
                            ));
                        }
                        let _ = event_tx.send(SessionEvent::ScriptFailure {
                            line: failure.line,
                            preview: failure.preview.clone(),
                            message: failure.message.clone(),
                        });
                    },
                );
                match result {
                    Ok(ScriptStats {
                        statements,
                        affected,
                        failed,
                    }) => {
                        let cancelled = shared.cancel.load(Ordering::Relaxed);
                        let _ = event_tx.send(SessionEvent::ScriptDone {
                            statements,
                            affected,
                            failed,
                            elapsed_ms: started.elapsed().as_millis(),
                            cancelled,
                        });
                    }
                    Err(err) => {
                        let message = match failure_summary {
                            Some(summary) => format!("{err}（{summary}）"),
                            None => err.to_string(),
                        };
                        let _ = event_tx.send(SessionEvent::ScriptFailed { message });
                    }
                }
                let _ = event_tx.send(SessionEvent::TxState(connection.in_transaction()));
            }
            SessionCommand::Databases => match connection.databases() {
                Ok(databases) => {
                    let _ = event_tx.send(SessionEvent::Databases { databases });
                }
                Err(err) => {
                    let _ = event_tx.send(SessionEvent::Error(err.to_string()));
                }
            },
            SessionCommand::CreateNamespace { name, options } => {
                emit_schema_change(
                    &event_tx,
                    "createNamespace",
                    Some(name.clone()),
                    name.clone(),
                    connection.create_namespace(&name, &options),
                );
            }
            SessionCommand::DropNamespace { name } => {
                emit_schema_change(
                    &event_tx,
                    "dropNamespace",
                    Some(name.clone()),
                    name.clone(),
                    connection.drop_namespace(&name),
                );
            }
            SessionCommand::RenameNamespace { from, to } => {
                emit_schema_change(
                    &event_tx,
                    "renameNamespace",
                    Some(to.clone()),
                    format!("{from} → {to}"),
                    connection.rename_namespace(&from, &to),
                );
            }
            SessionCommand::DropTable { namespace, targets } => {
                // 批量删除自带结果：前端要知道「哪些删了、哪些为什么没删」。
                // 逐条发命令时前端只能看到一串独立的成功/失败事件，
                // 没法把结果对应回它发起的那一次操作。
                let outcome = connection.drop_objects(namespace.as_deref(), &targets);
                let _ = event_tx.send(SessionEvent::ObjectsDropped {
                    namespace,
                    dropped: outcome.dropped,
                    failed: outcome.failed,
                });
            }
            SessionCommand::RenameTable { namespace, from, to } => {
                emit_schema_change(
                    &event_tx,
                    "renameTable",
                    namespace.clone(),
                    format!("{from} → {to}"),
                    connection.rename_table(namespace.as_deref(), &from, &to),
                );
            }
            SessionCommand::DuplicateTable {
                namespace,
                from,
                to,
                with_data,
            } => {
                emit_schema_change(
                    &event_tx,
                    "duplicateTable",
                    namespace.clone(),
                    format!("{from} → {to}"),
                    connection.duplicate_table(namespace.as_deref(), &from, &to, with_data),
                );
            }
            SessionCommand::UseDatabase { database } => {
                match connection.use_database(&database) {
                    Ok(()) => {
                        context.namespace = Some(database.clone());
                        context.database = Some(database.clone());
                        let _ = event_tx.send(SessionEvent::DatabaseChanged { database });
                        let _ = event_tx
                            .send(SessionEvent::TxState(connection.in_transaction()));
                    }
                    Err(err) => {
                        let _ = event_tx.send(SessionEvent::Error(err.to_string()));
                    }
                }
            }
            SessionCommand::ConnectionInfo => match connection.server_version() {
                Ok(version) => {
                    let _ = event_tx.send(SessionEvent::ConnectionInfo { version });
                }
                Err(err) => {
                    let _ = event_tx.send(SessionEvent::Error(err.to_string()));
                }
            },
            SessionCommand::Begin => match connection.begin() {
                Ok(()) => {
                    let _ = event_tx.send(SessionEvent::TxState(connection.in_transaction()));
                }
                Err(err) => {
                    let _ = event_tx.send(SessionEvent::Error(err.to_string()));
                }
            },
            SessionCommand::Commit => match connection.commit() {
                Ok(()) => {
                    let _ = event_tx.send(SessionEvent::TxState(connection.in_transaction()));
                }
                Err(err) => {
                    let _ = event_tx.send(SessionEvent::Error(err.to_string()));
                }
            },
            SessionCommand::Rollback => match connection.rollback() {
                Ok(()) => {
                    let _ = event_tx.send(SessionEvent::TxState(connection.in_transaction()));
                }
                Err(err) => {
                    let _ = event_tx.send(SessionEvent::Error(err.to_string()));
                }
            },
        }

        // 每条命令执行完同步一次事务标记：断线时才知道有没有未提交的改动要提醒。
        context.in_transaction = connection.in_transaction();
    }

    connection.close();
    let _ = event_tx.send(SessionEvent::Closed);
}

/// 断线重连时要补回去的会话上下文。
///
/// 重连拿到的是全新的服务端会话，`USE` / `SET search_path` / `SELECT` 这些
/// 上下文都丢了。不补回去，用户的查询会悄悄落到默认库上——
/// 结果可能完全对，但操作的是另一张同名表。
#[derive(Debug, Default, Clone)]
struct SessionContext {
    /// 最近一次切到的查询上下文（MySQL 的库、PG 的 schema、Redis 的 DB 编号）。
    namespace: Option<String>,
    /// 最近一次显式切的库（PG 切库要重连，重连后仍要停在同一个库上）。
    database: Option<String>,
    /// 断线时是否还开着事务。未提交的改动随旧连接一起没了，要明确告诉用户。
    in_transaction: bool,
}

/// 执行连接的初始化 SQL（`ConnectionProfile::bootstrap_sql`）。
///
/// 在连接建立之后、对外报告「已连接」之前执行；自动重连后再跑一遍——
/// 新连接是一条全新的服务端会话，`SET` 一类的设置不会自己跟过来。
/// 任何一条失败都算连接失败：带着只执行了一半的初始化继续工作，
/// 之后出的问题很难和这条初始化联系起来。
///
/// 初始化 SQL 是用户在连接配置里显式写下的，不受会话的只读模式约束。
/// 放在恢复库 / 模式之后执行，用户显式写的设置才能覆盖默认值。
fn run_bootstrap(
    connection: &mut dyn crate::driver::Connection,
    profile: &ConnectionProfile,
) -> Result<Vec<String>, String> {
    let dialect = Dialect::from_driver(&profile.driver);
    let mut warnings = Vec::new();
    for (index, statement) in split_statements(&profile.bootstrap_sql, dialect)
        .into_iter()
        .enumerate()
    {
        let sql = statement.sql.trim();
        if sql.is_empty() {
            continue;
        }
        if let Err(err) = connection.query(sql) {
            let message = format!(
                "初始化 SQL 第 {} 条执行失败：{}\n{}",
                index + 1,
                sql,
                err
            );
            if profile.bootstrap_ignore_errors {
                warnings.push(message);
            } else {
                return Err(message);
            }
        }
    }
    Ok(warnings)
}

/// 应用连接配置里的事务隔离级别。
fn apply_isolation(
    connection: &mut dyn crate::driver::Connection,
    profile: &ConnectionProfile,
) -> Result<(), String> {
    let isolation = profile.transaction_isolation.trim();
    if isolation.is_empty() {
        return Ok(());
    }
    let level = match isolation {
        "readUncommitted" | "read_uncommitted" => "READ UNCOMMITTED",
        "readCommitted" | "read_committed" => "READ COMMITTED",
        "repeatableRead" | "repeatable_read" => "REPEATABLE READ",
        "serializable" => "SERIALIZABLE",
        other => return Err(format!("未知的事务隔离级别：{other}")),
    };
    let sql = match profile.driver.as_str() {
        "mysql" => format!("SET SESSION TRANSACTION ISOLATION LEVEL {level}"),
        "postgres" => {
            format!("SET SESSION CHARACTERISTICS AS TRANSACTION ISOLATION LEVEL {level}")
        }
        // SQLite / ClickHouse 没有会话级隔离级别。
        _ => return Ok(()),
    };
    connection
        .query(&sql)
        .map(|_| ())
        .map_err(|e| format!("设置事务隔离级别失败：{e}"))
}

/// 建一条新连接，把断线前的上下文补回去。
///
/// 成功返回新连接并广播 `Reconnected`；连续失败到上限返回 `None`，
/// 此时会话该结束了——后台无限重试只会让 UI 一直停在“重连中”。
fn reconnect(
    registry: &DriverRegistry,
    profile: &ConnectionProfile,
    context: &SessionContext,
    event_tx: &Sender<SessionEvent>,
    policy: RetryPolicy,
) -> Option<Box<dyn crate::driver::Connection>> {
    // 直接连到断线前所在的库：PostgreSQL 的库切换本身就是重连，
    // 先连原库再切会多握手一次。
    let mut target = profile.clone();
    if let Some(database) = context.database.as_deref() {
        target.database = database.to_string();
    }

    let mut last_error = String::new();
    for attempt in 1..=policy.max_attempts {
        let _ = event_tx.send(SessionEvent::Reconnecting {
            attempt,
            message: last_error.clone(),
        });
        match registry.connect(&target) {
            Ok(mut fresh) => match fresh.use_namespace(context.namespace.as_deref()) {
                Ok(()) => match run_bootstrap(fresh.as_mut(), &target) {
                    Ok(_warnings) => {
                        if let Err(message) = apply_isolation(fresh.as_mut(), &target) {
                            last_error = message;
                            continue;
                        }
                        let _ = event_tx.send(SessionEvent::Reconnected {
                            lost_transaction: context.in_transaction,
                        });
                        // 断线会连同未提交的事务一起丢掉，新连接一定是自动提交状态。
                        // 不显式报一次，前端的事务标记会一直亮着。
                        let _ = event_tx.send(SessionEvent::TxState(fresh.in_transaction()));
                        return Some(fresh);
                    }
                    Err(message) => last_error = message,
                },
                Err(err) => last_error = format!("恢复查询上下文失败：{err}"),
            },
            Err(err) => last_error = err.to_string(),
        }
        if attempt < policy.max_attempts {
            std::thread::sleep(policy.interval);
        }
    }
    let _ = event_tx.send(SessionEvent::ReconnectFailed {
        message: last_error,
    });
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::{ColumnInfo, Connection, Driver, QueryOptions, QueryResult, TableInfo};
    use crate::error::{TesseraError, Result};
    use std::time::Duration;

    /// connect 成功但 ping 失败的连接：模拟 ClickHouse 这类
    /// 懒建连的驱动在服务端已经停掉时的行为。
    struct DeadConnection;

    impl Connection for DeadConnection {
        fn query_with(&mut self, _sql: &str, _options: QueryOptions) -> Result<QueryResult> {
            Err(TesseraError::Connection(String::from("未连接")))
        }
        fn schema_in(&mut self, _namespace: Option<&str>) -> Result<Vec<TableInfo>> {
            Ok(Vec::new())
        }
        fn columns_in(
            &mut self,
            _namespace: Option<&str>,
            _table: &str,
        ) -> Result<Vec<ColumnInfo>> {
            Ok(Vec::new())
        }
        fn ping(&mut self) -> Result<()> {
            Err(TesseraError::Connection(String::from("拒绝连接")))
        }
        fn begin(&mut self) -> Result<()> {
            Ok(())
        }
        fn commit(&mut self) -> Result<()> {
            Ok(())
        }
        fn rollback(&mut self) -> Result<()> {
            Ok(())
        }
        fn close(&mut self) {}
    }

    struct DeadDriver;

    impl Driver for DeadDriver {
        fn name(&self) -> &'static str {
            "dead"
        }
        fn display_name(&self) -> &'static str {
            "Dead"
        }
        fn connect(&self, _profile: &ConnectionProfile) -> Result<Box<dyn Connection>> {
            Ok(Box::new(DeadConnection))
        }
    }

    #[test]
    fn failed_ping_is_reported_as_connect_failure() {
        let profile = ConnectionProfile::new("dead", "dead");
        let handle = SessionHandle::spawn(profile, || {
            let mut registry = DriverRegistry::new();
            registry.register(Box::new(DeadDriver));
            registry
        });

        // 会话在独立线程里跑，事件是异步到达的，用超时接收等它跑完。
        let mut events = Vec::new();
        while let Some(event) = handle.recv_timeout(Duration::from_secs(5)) {
            let closed = matches!(event, SessionEvent::Closed);
            events.push(event);
            if closed {
                break;
            }
        }

        assert!(
            !events
                .iter()
                .any(|event| matches!(event, SessionEvent::Connected)),
            "ping 失败时不应广播 Connected"
        );
        assert!(
            events
                .iter()
                .any(|event| matches!(event, SessionEvent::ConnectFailed(_))),
            "应当报告连接失败"
        );
    }

    /// 记录初始化 SQL 执行情况的连接；`fail_on` 非空时，包含该片段的语句执行失败。
    struct BootstrapDriver {
        log: Arc<Mutex<Vec<String>>>,
        fail_on: Option<&'static str>,
    }

    impl Driver for BootstrapDriver {
        fn name(&self) -> &'static str {
            "bootstrap"
        }
        fn display_name(&self) -> &'static str {
            "Bootstrap"
        }
        fn connect(&self, _profile: &ConnectionProfile) -> Result<Box<dyn Connection>> {
            Ok(Box::new(BootstrapConnection {
                log: self.log.clone(),
                fail_on: self.fail_on,
            }))
        }
    }

    struct BootstrapConnection {
        log: Arc<Mutex<Vec<String>>>,
        fail_on: Option<&'static str>,
    }

    impl Connection for BootstrapConnection {
        fn query_with(&mut self, sql: &str, _options: QueryOptions) -> Result<QueryResult> {
            self.log.lock().unwrap().push(sql.to_string());
            if self.fail_on.is_some_and(|fragment| sql.contains(fragment)) {
                return Err(TesseraError::Sql(String::from("near \"b\": syntax error")));
            }
            Ok(QueryResult {
                columns: Vec::new(),
                rows: Vec::new(),
                affected_rows: Some(0),
                truncated: false,
                elapsed_ms: 0,
            })
        }
        fn schema_in(&mut self, _namespace: Option<&str>) -> Result<Vec<TableInfo>> {
            Ok(Vec::new())
        }
        fn columns_in(
            &mut self,
            _namespace: Option<&str>,
            _table: &str,
        ) -> Result<Vec<ColumnInfo>> {
            Ok(Vec::new())
        }
        fn ping(&mut self) -> Result<()> {
            Ok(())
        }
        fn begin(&mut self) -> Result<()> {
            Ok(())
        }
        fn commit(&mut self) -> Result<()> {
            Ok(())
        }
        fn rollback(&mut self) -> Result<()> {
            Ok(())
        }
        fn use_namespace(&mut self, namespace: Option<&str>) -> Result<()> {
            if let Some(name) = namespace {
                self.log.lock().unwrap().push(format!("use_namespace:{name}"));
            }
            Ok(())
        }
        fn close(&mut self) {}
    }

    #[test]
    fn bootstrap_sql_runs_before_the_connected_event() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let log_for_driver = log.clone();
        let mut profile = ConnectionProfile::new("bootstrap", "bootstrap");
        profile.bootstrap_sql = String::from("SET a = 1;\n\n  SET b = 2; -- 注释\n");
        let handle = SessionHandle::spawn(profile, move || {
            let mut registry = DriverRegistry::new();
            registry.register(Box::new(BootstrapDriver {
                log: log_for_driver,
                fail_on: None,
            }));
            registry
        });

        while let Some(event) = handle.recv_timeout(Duration::from_secs(5)) {
            if matches!(event, SessionEvent::Connected) {
                break;
            }
        }
        assert_eq!(
            *log.lock().unwrap(),
            vec!["SET a = 1", "SET b = 2"],
            "收到 Connected 时初始化 SQL 应已全部按顺序执行完（空语句跳过）"
        );
    }

    #[test]
    fn failing_bootstrap_is_reported_as_connect_failure() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let log_for_driver = log.clone();
        let mut profile = ConnectionProfile::new("bootstrap", "bootstrap");
        profile.bootstrap_sql = String::from("SET a = 1; SET b = 2; SET c = 3;");
        let handle = SessionHandle::spawn(profile, move || {
            let mut registry = DriverRegistry::new();
            registry.register(Box::new(BootstrapDriver {
                log: log_for_driver,
                fail_on: Some("SET b"),
            }));
            registry
        });

        let mut events = Vec::new();
        while let Some(event) = handle.recv_timeout(Duration::from_secs(5)) {
            let closed = matches!(event, SessionEvent::Closed);
            events.push(event);
            if closed {
                break;
            }
        }

        assert!(
            !events
                .iter()
                .any(|event| matches!(event, SessionEvent::Connected)),
            "初始化 SQL 失败时不应广播 Connected"
        );
        let message = events
            .iter()
            .find_map(|event| match event {
                SessionEvent::ConnectFailed(message) => Some(message.clone()),
                _ => None,
            })
            .expect("应当报告连接失败");
        assert!(message.contains("第 2 条"), "错误应指出是第几条：{message}");
        assert!(message.contains("SET b = 2"), "错误应包含出问题的语句：{message}");
        assert!(message.contains("syntax error"), "错误应包含数据库返回的原因：{message}");
        assert_eq!(
            *log.lock().unwrap(),
            vec!["SET a = 1", "SET b = 2"],
            "出错的语句之后不应继续执行"
        );
    }

    #[test]
    fn reconnect_runs_bootstrap_again_after_restoring_context() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let log_for_driver = log.clone();
        let mut registry = DriverRegistry::new();
        registry.register(Box::new(BootstrapDriver {
            log: log_for_driver,
            fail_on: None,
        }));

        let mut profile = ConnectionProfile::new("bootstrap", "bootstrap");
        profile.bootstrap_sql = String::from("SET timezone = 'UTC'");
        let context = SessionContext {
            namespace: Some(String::from("shop")),
            ..SessionContext::default()
        };
        let (event_tx, event_rx) = mpsc::channel();
        assert!(reconnect(&registry, &profile, &context, &event_tx, fast_retry()).is_some());

        assert_eq!(
            *log.lock().unwrap(),
            vec!["use_namespace:shop", "SET timezone = 'UTC'"],
            "重连后应先恢复 schema，再重新执行初始化 SQL"
        );
        assert!(
            event_rx
                .try_iter()
                .any(|event| matches!(event, SessionEvent::Reconnected { .. })),
            "初始化成功后应广播 Reconnected"
        );
    }

    #[test]
    fn failing_bootstrap_makes_the_reconnect_attempt_fail() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut registry = DriverRegistry::new();
        registry.register(Box::new(BootstrapDriver {
            log: log.clone(),
            fail_on: Some("SET"),
        }));

        let mut profile = ConnectionProfile::new("bootstrap", "bootstrap");
        profile.bootstrap_sql = String::from("SET a = 1");
        let (event_tx, event_rx) = mpsc::channel();
        assert!(
            reconnect(
                &registry,
                &profile,
                &SessionContext::default(),
                &event_tx,
                fast_retry()
            )
            .is_none(),
            "初始化 SQL 失败时不应把这条连接当成已恢复"
        );

        let events: Vec<SessionEvent> = event_rx.try_iter().collect();
        assert!(
            events
                .iter()
                .any(|event| matches!(event, SessionEvent::ReconnectFailed { message } if message.contains("初始化 SQL"))),
            "应报告重连失败并说明是初始化 SQL 出错：{events:?}"
        );
        assert_eq!(log.lock().unwrap().len(), fast_retry().max_attempts);
    }

    /// 可编排的假连接：记录被调用的方法，用于观察重连时补了哪些上下文。
    #[derive(Default)]
    struct RecordingConnection {
        /// 依次记录 `use_database` / `use_namespace` 收到的参数。
        calls: Vec<String>,
    }

    impl Connection for RecordingConnection {
        fn query_with(&mut self, _sql: &str, _options: QueryOptions) -> Result<QueryResult> {
            Ok(QueryResult {
                columns: Vec::new(),
                rows: Vec::new(),
                affected_rows: Some(0),
                truncated: false,
                elapsed_ms: 0,
            })
        }
        fn schema_in(&mut self, _namespace: Option<&str>) -> Result<Vec<TableInfo>> {
            Ok(Vec::new())
        }
        fn columns_in(
            &mut self,
            _namespace: Option<&str>,
            _table: &str,
        ) -> Result<Vec<ColumnInfo>> {
            Ok(Vec::new())
        }
        fn ping(&mut self) -> Result<()> {
            Ok(())
        }
        fn begin(&mut self) -> Result<()> {
            Ok(())
        }
        fn commit(&mut self) -> Result<()> {
            Ok(())
        }
        fn rollback(&mut self) -> Result<()> {
            Ok(())
        }
        fn use_namespace(&mut self, namespace: Option<&str>) -> Result<()> {
            if let Some(name) = namespace {
                self.calls.push(format!("namespace:{name}"));
            }
            Ok(())
        }
        fn close(&mut self) {}
    }

    /// 前 `fail_times` 次 connect 失败，之后成功。
    struct FlakyDriver {
        remaining_failures: std::sync::atomic::AtomicUsize,
        connected: std::sync::Mutex<Vec<String>>,
    }

    impl Driver for FlakyDriver {
        fn name(&self) -> &'static str {
            "flaky"
        }
        fn display_name(&self) -> &'static str {
            "Flaky"
        }
        fn connect(&self, profile: &ConnectionProfile) -> Result<Box<dyn Connection>> {
            let left = self
                .remaining_failures
                .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
                    n.checked_sub(1)
                });
            if left.is_ok() {
                return Err(TesseraError::Connection(String::from("服务端未就绪")));
            }
            self.connected.lock().unwrap().push(profile.database.clone());
            Ok(Box::new(RecordingConnection::default()))
        }
    }

    fn fast_retry() -> RetryPolicy {
        RetryPolicy {
            interval: Duration::from_millis(1),
            max_attempts: 3,
        }
    }

    #[test]
    fn reconnect_retries_then_succeeds_and_restores_context() {
        let driver = FlakyDriver {
            remaining_failures: std::sync::atomic::AtomicUsize::new(1),
            connected: std::sync::Mutex::new(Vec::new()),
        };
        let mut registry = DriverRegistry::new();
        registry.register(Box::new(driver));

        let profile = ConnectionProfile::new("flaky", "flaky");
        let context = SessionContext {
            namespace: Some(String::from("shop")),
            database: Some(String::from("shop")),
            in_transaction: false,
        };
        let (event_tx, event_rx) = mpsc::channel();

        let fresh = reconnect(&registry, &profile, &context, &event_tx, fast_retry());
        assert!(fresh.is_some(), "第二次 connect 应当成功");

        let events: Vec<SessionEvent> = event_rx.try_iter().collect();
        assert!(
            matches!(events.first(), Some(SessionEvent::Reconnecting { attempt: 1, .. })),
            "第一次尝试应先报重连中"
        );
        assert!(
            events
                .iter()
                .any(|event| matches!(event, SessionEvent::Reconnected { .. })),
            "成功时应广播 Reconnected"
        );
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, SessionEvent::ReconnectFailed { .. })),
            "中途成功不应报重连失败"
        );
        assert!(
            events.iter().any(
                |event| matches!(event, SessionEvent::Reconnected { lost_transaction: false })
            ),
            "断线前没有事务时不应误报事务丢失"
        );
    }

    #[test]
    fn reconnect_reports_a_lost_transaction() {
        let driver = FlakyDriver {
            remaining_failures: std::sync::atomic::AtomicUsize::new(0),
            connected: std::sync::Mutex::new(Vec::new()),
        };
        let mut registry = DriverRegistry::new();
        registry.register(Box::new(driver));

        let profile = ConnectionProfile::new("flaky", "flaky");
        let context = SessionContext {
            in_transaction: true,
            ..SessionContext::default()
        };
        let (event_tx, event_rx) = mpsc::channel();
        assert!(reconnect(&registry, &profile, &context, &event_tx, fast_retry()).is_some());

        // 断线时开着事务，未提交的改动已经随旧连接消失——必须报出来，
        // 否则用户会以为那些改动还在。
        let events: Vec<SessionEvent> = event_rx.try_iter().collect();
        assert!(
            events.iter().any(
                |event| matches!(event, SessionEvent::Reconnected { lost_transaction: true })
            ),
            "断线时开着事务应标记 lost_transaction"
        );
    }

    #[test]
    fn reconnect_gives_up_after_attempts_are_exhausted() {
        let driver = FlakyDriver {
            remaining_failures: std::sync::atomic::AtomicUsize::new(usize::MAX),
            connected: std::sync::Mutex::new(Vec::new()),
        };
        let mut registry = DriverRegistry::new();
        registry.register(Box::new(driver));

        let profile = ConnectionProfile::new("flaky", "flaky");
        let (event_tx, event_rx) = mpsc::channel();
        let fresh = reconnect(
            &registry,
            &profile,
            &SessionContext::default(),
            &event_tx,
            fast_retry(),
        );

        assert!(fresh.is_none(), "连不上时必须放弃，不能无限重试");
        let events: Vec<SessionEvent> = event_rx.try_iter().collect();
        let attempts = events
            .iter()
            .filter(|event| matches!(event, SessionEvent::Reconnecting { .. }))
            .count();
        assert_eq!(attempts, 3, "应按策略重试 3 次");
        assert!(
            matches!(events.last(), Some(SessionEvent::ReconnectFailed { .. })),
            "最后应报重连失败"
        );
    }

    #[test]
    fn reconnect_lands_directly_on_the_previous_database() {
        let driver = std::sync::Arc::new(FlakyDriver {
            remaining_failures: std::sync::atomic::AtomicUsize::new(0),
            connected: std::sync::Mutex::new(Vec::new()),
        });
        struct SharedDriver(std::sync::Arc<FlakyDriver>);
        impl Driver for SharedDriver {
            fn name(&self) -> &'static str {
                self.0.name()
            }
            fn display_name(&self) -> &'static str {
                self.0.display_name()
            }
            fn connect(&self, profile: &ConnectionProfile) -> Result<Box<dyn Connection>> {
                self.0.connect(profile)
            }
        }

        let mut registry = DriverRegistry::new();
        registry.register(Box::new(SharedDriver(std::sync::Arc::clone(&driver))));

        let profile = ConnectionProfile::new("flaky", "flaky");
        let context = SessionContext {
            namespace: None,
            database: Some(String::from("analytics")),
            in_transaction: false,
        };
        let (event_tx, _event_rx) = mpsc::channel();
        assert!(reconnect(&registry, &profile, &context, &event_tx, fast_retry()).is_some());

        // 驱动只能在 connect 时从 profile 看到库名；这里记到的就是重连实际连的库，
        // 说明它直接连回了断线前的库，而不是先连默认库再切一次。
        assert_eq!(
            driver.connected.lock().unwrap().as_slice(),
            ["analytics"],
            "重连应直接连到断线前所在的库"
        );
    }

    /// 什么都能执行的连接：用于验证会话层的进度转发，不关心 SQL 内容。
    struct OkConnection;

    impl Connection for OkConnection {
        fn query_with(&mut self, _sql: &str, _options: QueryOptions) -> Result<QueryResult> {
            Ok(QueryResult {
                columns: Vec::new(),
                rows: Vec::new(),
                affected_rows: Some(0),
                truncated: false,
                elapsed_ms: 0,
            })
        }
        fn schema_in(&mut self, _namespace: Option<&str>) -> Result<Vec<TableInfo>> {
            Ok(Vec::new())
        }
        fn columns_in(
            &mut self,
            _namespace: Option<&str>,
            _table: &str,
        ) -> Result<Vec<ColumnInfo>> {
            Ok(Vec::new())
        }
        fn ping(&mut self) -> Result<()> {
            Ok(())
        }
        fn begin(&mut self) -> Result<()> {
            Ok(())
        }
        fn commit(&mut self) -> Result<()> {
            Ok(())
        }
        fn rollback(&mut self) -> Result<()> {
            Ok(())
        }
        fn close(&mut self) {}
    }

    struct OkDriver;

    impl Driver for OkDriver {
        fn name(&self) -> &'static str {
            "ok"
        }
        fn display_name(&self) -> &'static str {
            "Ok"
        }
        fn connect(&self, _profile: &ConnectionProfile) -> Result<Box<dyn Connection>> {
            Ok(Box::new(OkConnection))
        }
    }

    /// 会话层按「语句数 + 字节」去重；如果只按语句数去重，
    /// `run_script` 收尾时补满字节的那次上报会被丢掉，弹窗永远停在 99%。
    #[test]
    fn script_progress_reaches_full_size_through_session() {
        let mut path = std::env::temp_dir();
        path.push("tessera-session-script-progress.sql");
        std::fs::write(&path, "SELECT 1;\nSELECT 2;\n").expect("写临时脚本");

        let profile = ConnectionProfile::new("ok", "ok");
        let handle = SessionHandle::spawn(profile, || {
            let mut registry = DriverRegistry::new();
            registry.register(Box::new(OkDriver));
            registry
        });

        // 先等连接建立，再下发脚本。
        while let Some(event) = handle.recv_timeout(Duration::from_secs(5)) {
            if matches!(event, SessionEvent::Connected) {
                break;
            }
        }
        handle.send(SessionCommand::RunScript {
            options: ScriptOptions::new(path.to_string_lossy().to_string()).for_driver("mysql"),
        });

        let mut last: Option<(u64, u64)> = None;
        while let Some(event) = handle.recv_timeout(Duration::from_secs(5)) {
            match event {
                SessionEvent::ScriptProgress {
                    bytes_done,
                    bytes_total,
                    ..
                } => last = Some((bytes_done, bytes_total)),
                SessionEvent::ScriptDone { .. } | SessionEvent::ScriptFailed { .. } => break,
                _ => {}
            }
        }

        let (done, total) = last.expect("应当收到至少一条进度事件");
        assert!(total > 0);
        assert_eq!(
            done, total,
            "收尾的 100% 进度必须穿过会话层到达前端（实际 {done} / {total}）"
        );
    }

    /// 返回一行大 BLOB 的连接：事件里只带预览，完整字节要能凭 result_id 回取。
    struct BlobDriver;

    impl Driver for BlobDriver {
        fn name(&self) -> &'static str {
            "blob"
        }
        fn display_name(&self) -> &'static str {
            "Blob"
        }
        fn connect(&self, _profile: &ConnectionProfile) -> Result<Box<dyn Connection>> {
            Ok(Box::new(BlobConnection))
        }
    }

    struct BlobConnection;

    impl Connection for BlobConnection {
        fn query_with(&mut self, _sql: &str, _options: QueryOptions) -> Result<QueryResult> {
            Ok(QueryResult {
                columns: vec![crate::driver::Column {
                    name: String::from("data"),
                    type_name: Some(String::from("BLOB")),
                }],
                rows: vec![vec![crate::value::Value::Blob((0..40_000u32).map(|i| i as u8).collect())]],
                affected_rows: None,
                truncated: false,
                elapsed_ms: 0,
            })
        }
        fn schema_in(&mut self, _namespace: Option<&str>) -> Result<Vec<TableInfo>> {
            Ok(Vec::new())
        }
        fn columns_in(
            &mut self,
            _namespace: Option<&str>,
            _table: &str,
        ) -> Result<Vec<ColumnInfo>> {
            Ok(Vec::new())
        }
        fn ping(&mut self) -> Result<()> {
            Ok(())
        }
        fn begin(&mut self) -> Result<()> {
            Ok(())
        }
        fn commit(&mut self) -> Result<()> {
            Ok(())
        }
        fn rollback(&mut self) -> Result<()> {
            Ok(())
        }
        fn close(&mut self) {}
    }

    #[test]
    fn inline_results_can_be_read_back_in_full() {
        let profile = ConnectionProfile::new("blob", "blob");
        let handle = SessionHandle::spawn(profile, || {
            let mut registry = DriverRegistry::new();
            registry.register(Box::new(BlobDriver));
            registry
        });
        while let Some(event) = handle.recv_timeout(Duration::from_secs(5)) {
            if matches!(event, SessionEvent::Connected) {
                break;
            }
        }
        handle.send(SessionCommand::Query {
            statements: vec![String::from("SELECT data FROM t")],
            max_rows: 100,
            namespace: None,
            options: ExecOptions::default(),
        });

        let mut result_id = None;
        while let Some(event) = handle.recv_timeout(Duration::from_secs(5)) {
            match event {
                SessionEvent::Result { result_id: id, result, .. } => {
                    // 小结果仍然内联在事件里。
                    assert_eq!(result.rows.len(), 1);
                    result_id = Some(id);
                }
                SessionEvent::QueryDone { .. } => break,
                _ => {}
            }
        }
        let result_id = result_id.expect("应当收到内联结果");

        let full = handle.result_cell(result_id, 0, 0).expect("凭 result_id 回取");
        assert_eq!(full.size_bytes(), 40_000);
        // 释放后再取就是「已释放」，前端据此提示重新执行。
        handle.release_result(result_id);
        assert!(handle.result_cell(result_id, 0, 0).is_err());
    }

    #[test]
    fn group_query_switches_namespace_and_returns_rows_synchronously() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let log_for_driver = log.clone();
        let profile = ConnectionProfile::new("bootstrap", "bootstrap");
        let handle = SessionHandle::spawn(profile, move || {
            let mut registry = DriverRegistry::new();
            registry.register(Box::new(BootstrapDriver {
                log: log_for_driver,
                fail_on: None,
            }));
            registry
        });
        while let Some(event) = handle.recv_timeout(Duration::from_secs(5)) {
            if matches!(event, SessionEvent::Connected) {
                break;
            }
        }

        let (tx, rx) = mpsc::channel();
        handle.send(SessionCommand::GroupQuery {
            sql: String::from("SELECT a, COUNT(*) FROM t GROUP BY a"),
            namespace: Some(String::from("shop")),
            reply: tx,
        });
        rx.recv_timeout(Duration::from_secs(5))
            .expect("应当同步收到结果")
            .expect("分组查询应当成功");
        assert_eq!(
            *log.lock().unwrap(),
            vec![
                "use_namespace:shop",
                "SELECT a, COUNT(*) FROM t GROUP BY a",
            ],
            "分组前应先切到发起面板所在的库"
        );
    }

    #[test]
    fn group_query_refuses_writes_on_read_only_sessions() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let log_for_driver = log.clone();
        let mut profile = ConnectionProfile::new("bootstrap", "bootstrap");
        profile.read_only = true;
        let handle = SessionHandle::spawn(profile, move || {
            let mut registry = DriverRegistry::new();
            registry.register(Box::new(BootstrapDriver {
                log: log_for_driver,
                fail_on: None,
            }));
            registry
        });
        while let Some(event) = handle.recv_timeout(Duration::from_secs(5)) {
            if matches!(event, SessionEvent::Connected) {
                break;
            }
        }

        let (tx, rx) = mpsc::channel();
        handle.send(SessionCommand::GroupQuery {
            sql: String::from("DELETE FROM t"),
            namespace: None,
            reply: tx,
        });
        let error = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("应当收到回复")
            .expect_err("只读会话不应执行写语句");
        assert!(error.to_string().contains("只读"), "{error}");
        assert!(
            log.lock().unwrap().is_empty(),
            "被拒绝的语句不应到达连接"
        );
    }

    #[test]
    fn read_only_query_rejects_writes_before_reaching_the_connection() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let log_for_driver = log.clone();
        let profile = ConnectionProfile::new("bootstrap", "bootstrap");
        let handle = SessionHandle::spawn(profile, move || {
            let mut registry = DriverRegistry::new();
            registry.register(Box::new(BootstrapDriver {
                log: log_for_driver,
                fail_on: None,
            }));
            registry
        });
        while let Some(event) = handle.recv_timeout(Duration::from_secs(5)) {
            if matches!(event, SessionEvent::Connected) {
                break;
            }
        }

        // 三种被拒绝的情况各有对应的提示：开头不是查询、中间出现写入关键字、一次多条语句。
        for (sql, expected) in [
            ("DELETE FROM t", "只允许执行 SELECT"),
            (
                "WITH x AS (UPDATE t SET a = 1 RETURNING *) SELECT * FROM x",
                "不会执行",
            ),
            ("SELECT 1; DROP TABLE t", "一条"),
        ] {
            let (tx, rx) = mpsc::channel();
            handle.send(SessionCommand::ReadOnlyQuery {
                sql: String::from(sql),
                namespace: None,
                reply: tx,
            });
            let error = rx
                .recv_timeout(Duration::from_secs(5))
                .expect("应当收到回复")
                .expect_err("写语句不应被执行");
            assert!(
                error.to_string().contains(expected),
                "{sql}: {error}"
            );
        }
        assert!(log.lock().unwrap().is_empty(), "被拒绝的语句不应到达连接");

        let (tx, rx) = mpsc::channel();
        handle.send(SessionCommand::ReadOnlyQuery {
            sql: String::from("SELECT * FROM t"),
            namespace: None,
            reply: tx,
        });
        rx.recv_timeout(Duration::from_secs(5))
            .expect("应当收到回复")
            .expect("查询应当成功");
        assert_eq!(*log.lock().unwrap(), vec!["SELECT * FROM t"]);
    }

    /// 有两张表、一条外键的连接：验证 ER 图取到的整库结构。
    struct GraphDriver;

    impl Driver for GraphDriver {
        fn name(&self) -> &'static str {
            "graph"
        }
        fn display_name(&self) -> &'static str {
            "Graph"
        }
        fn connect(&self, _profile: &ConnectionProfile) -> Result<Box<dyn Connection>> {
            Ok(Box::new(GraphConnection))
        }
    }

    struct GraphConnection;

    impl Connection for GraphConnection {
        fn query_with(&mut self, _sql: &str, _options: QueryOptions) -> Result<QueryResult> {
            Ok(QueryResult {
                columns: Vec::new(),
                rows: Vec::new(),
                affected_rows: Some(0),
                truncated: false,
                elapsed_ms: 0,
            })
        }
        fn schema_in(&mut self, _namespace: Option<&str>) -> Result<Vec<TableInfo>> {
            Ok(vec![
                TableInfo::new("orders", crate::TableKind::Table),
                TableInfo::new("users", crate::TableKind::Table),
            ])
        }
        fn columns_in(&mut self, _namespace: Option<&str>, table: &str) -> Result<Vec<ColumnInfo>> {
            let mut id = ColumnInfo::new("id", Some(String::from("INTEGER")));
            id.primary_key = true;
            let mut columns = vec![id];
            if table == "orders" {
                columns.push(ColumnInfo::new("user_id", Some(String::from("INTEGER"))));
            }
            Ok(columns)
        }
        fn foreign_keys(
            &mut self,
            _namespace: Option<&str>,
            table: &str,
        ) -> Result<Vec<crate::ForeignKeyInfo>> {
            Ok(if table == "orders" {
                vec![crate::ForeignKeyInfo {
                    name: Some(String::from("fk_orders_user")),
                    columns: vec![String::from("user_id")],
                    ref_table: String::from("users"),
                    ref_namespace: None,
                    ref_columns: vec![String::from("id")],
                }]
            } else {
                Vec::new()
            })
        }
        fn routines_in(&mut self, namespace: Option<&str>) -> Result<Vec<crate::routine::RoutineInfo>> {
            // 只在显式给出命名空间时报函数，顺带验证参数传到了驱动。
            Ok(match namespace {
                Some(_) => vec![crate::routine::RoutineInfo {
                    name: String::from("total"),
                    key: String::from("42"),
                    kind: crate::routine::RoutineKind::Function,
                    language: String::from("plpgsql"),
                    arguments: String::from("a integer"),
                    return_type: Some(String::from("integer")),
                    comment: None,
                    oid: 42,
                }],
                None => Vec::new(),
            })
        }
        fn routine_source(
            &mut self,
            _namespace: Option<&str>,
            key: &str,
        ) -> Result<crate::routine::RoutineSource> {
            Ok(crate::routine::RoutineSource {
                ddl: format!("CREATE FUNCTION f{key}()\n RETURNS integer\n LANGUAGE plpgsql\nAS $f$\nBEGIN\n  RETURN 1;\nEND;\n$f$"),
                body: String::from("BEGIN\n  RETURN 1;\nEND;\n"),
                body_line_offset: 4,
            })
        }
        fn ping(&mut self) -> Result<()> {
            Ok(())
        }
        fn begin(&mut self) -> Result<()> {
            Ok(())
        }
        fn commit(&mut self) -> Result<()> {
            Ok(())
        }
        fn rollback(&mut self) -> Result<()> {
            Ok(())
        }
        fn close(&mut self) {}
    }

    #[test]
    fn schema_graph_command_returns_tables_and_foreign_keys() {
        let profile = ConnectionProfile::new("graph", "graph");
        let handle = SessionHandle::spawn(profile, || {
            let mut registry = DriverRegistry::new();
            registry.register(Box::new(GraphDriver));
            registry
        });
        while let Some(event) = handle.recv_timeout(Duration::from_secs(5)) {
            if matches!(event, SessionEvent::Connected) {
                break;
            }
        }

        let (tx, rx) = mpsc::channel();
        handle.send(SessionCommand::SchemaGraph {
            namespace: None,
            reply: tx,
        });
        let graph = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("应当收到回复")
            .expect("读取整库结构应当成功");
        assert_eq!(
            graph.tables.iter().map(|table| table.name.as_str()).collect::<Vec<_>>(),
            vec!["orders", "users"]
        );
        assert_eq!(graph.tables[0].primary_key, vec!["id"]);
        assert_eq!(graph.tables[0].columns.len(), 2);
        assert_eq!(graph.foreign_keys.len(), 1);
        assert_eq!(graph.foreign_keys[0].table, "orders");
        assert_eq!(graph.foreign_keys[0].ref_table, "users");
        assert!(!graph.truncated);
    }

    #[test]
    fn routine_commands_reach_the_driver_with_their_arguments() {
        let profile = ConnectionProfile::new("graph", "graph");
        let handle = SessionHandle::spawn(profile, || {
            let mut registry = DriverRegistry::new();
            registry.register(Box::new(GraphDriver));
            registry
        });
        while let Some(event) = handle.recv_timeout(Duration::from_secs(5)) {
            if matches!(event, SessionEvent::Connected) {
                break;
            }
        }

        let (tx, rx) = mpsc::channel();
        handle.send(SessionCommand::Routines {
            namespace: Some(String::from("public")),
            reply: tx,
        });
        let routines = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("应当收到回复")
            .expect("读取函数目录应当成功");
        assert_eq!(routines.len(), 1);
        assert_eq!((routines[0].name.as_str(), routines[0].oid), ("total", 42));

        let (tx, rx) = mpsc::channel();
        handle.send(SessionCommand::RoutineSource {
            namespace: None,
            key: String::from("42"),
            reply: tx,
        });
        let source = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("应当收到回复")
            .expect("读取函数源码应当成功");
        assert!(source.ddl.starts_with("CREATE FUNCTION f42()"));
        assert_eq!(source.body_line_offset, 4);
    }

    /// 记录事务相关调用的连接：`begin` 之后处于事务中，`commit` / `rollback` 之后退出。
    /// 日志与测试线程共享，用来断言「什么时候开了事务」。
    struct TxLoggingConnection {
        log: Arc<Mutex<Vec<String>>>,
        in_tx: bool,
    }

    impl Connection for TxLoggingConnection {
        fn query_with(&mut self, _sql: &str, _options: QueryOptions) -> Result<QueryResult> {
            Ok(QueryResult {
                columns: Vec::new(),
                rows: Vec::new(),
                affected_rows: Some(0),
                truncated: false,
                elapsed_ms: 0,
            })
        }
        fn schema_in(&mut self, _namespace: Option<&str>) -> Result<Vec<TableInfo>> {
            Ok(Vec::new())
        }
        fn columns_in(
            &mut self,
            _namespace: Option<&str>,
            _table: &str,
        ) -> Result<Vec<ColumnInfo>> {
            Ok(Vec::new())
        }
        fn ping(&mut self) -> Result<()> {
            Ok(())
        }
        fn begin(&mut self) -> Result<()> {
            self.log.lock().unwrap().push(String::from("begin"));
            self.in_tx = true;
            Ok(())
        }
        fn commit(&mut self) -> Result<()> {
            self.log.lock().unwrap().push(String::from("commit"));
            self.in_tx = false;
            Ok(())
        }
        fn rollback(&mut self) -> Result<()> {
            self.log.lock().unwrap().push(String::from("rollback"));
            self.in_tx = false;
            Ok(())
        }
        fn in_transaction(&self) -> bool {
            self.in_tx
        }
        fn close(&mut self) {}
    }

    struct TxLoggingDriver {
        log: Arc<Mutex<Vec<String>>>,
    }

    impl Driver for TxLoggingDriver {
        fn name(&self) -> &'static str {
            "txlog"
        }
        fn display_name(&self) -> &'static str {
            "TxLogging"
        }
        fn connect(&self, _profile: &ConnectionProfile) -> Result<Box<dyn Connection>> {
            Ok(Box::new(TxLoggingConnection {
                log: Arc::clone(&self.log),
                in_tx: false,
            }))
        }
    }

    /// 等到连接建立。
    fn wait_connected(handle: &SessionHandle) {
        while let Some(event) = handle.recv_timeout(Duration::from_secs(5)) {
            if matches!(event, SessionEvent::Connected) {
                return;
            }
        }
        panic!("没有收到 Connected 事件");
    }

    /// 发一条查询并等到它结束，返回期间最后的 `TxState`。
    fn run_one_query(handle: &SessionHandle, options: ExecOptions) -> Option<bool> {
        handle.send(SessionCommand::Query {
            statements: vec![String::from("UPDATE t SET a = 1")],
            max_rows: 1,
            namespace: None,
            options,
        });
        let mut tx = None;
        while let Some(event) = handle.recv_timeout(Duration::from_secs(5)) {
            match event {
                SessionEvent::TxState(in_tx) => tx = Some(in_tx),
                SessionEvent::QueryDone { .. } => break,
                _ => {}
            }
        }
        // 会话层在 `QueryDone` 之后才发收尾的 `TxState`，再读一条把它取到。
        if let Some(SessionEvent::TxState(in_tx)) = handle.recv_timeout(Duration::from_secs(5)) {
            tx = Some(in_tx);
        }
        tx
    }

    /// 连接关掉「自动提交」后，第一条语句执行前应自动开事务；
    /// 提交之后的下一条再开一个新事务。
    #[test]
    fn manual_commit_opens_transaction_before_statements() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut profile = ConnectionProfile::new("txlog", "txlog");
        profile.autocommit = false;
        let handle = SessionHandle::spawn(profile, {
            let log = Arc::clone(&log);
            move || {
                let mut registry = DriverRegistry::new();
                registry.register(Box::new(TxLoggingDriver { log }));
                registry
            }
        });
        wait_connected(&handle);

        let options = ExecOptions::default();
        assert_eq!(run_one_query(&handle, options), Some(true), "执行后应处于事务中");
        // 同一个事务里继续执行，不应重复 BEGIN（重复 BEGIN 在 PG / SQLite 上会报错）。
        run_one_query(&handle, options);
        handle.send(SessionCommand::Commit);
        assert_eq!(run_one_query(&handle, options), Some(true), "提交后的下一条应开启新事务");

        let recorded = log.lock().unwrap().clone();
        assert_eq!(recorded, vec!["begin", "commit", "begin"]);
    }

    /// 保持自动提交的连接不应被打开事务——这是绝大多数连接的默认状态。
    #[test]
    fn autocommit_connection_never_opens_transaction() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let profile = ConnectionProfile::new("txlog", "txlog");
        let handle = SessionHandle::spawn(profile, {
            let log = Arc::clone(&log);
            move || {
                let mut registry = DriverRegistry::new();
                registry.register(Box::new(TxLoggingDriver { log }));
                registry
            }
        });
        wait_connected(&handle);

        let options = ExecOptions::default();
        assert_eq!(run_one_query(&handle, options), Some(false));
        run_one_query(&handle, options);
        assert!(log.lock().unwrap().is_empty(), "自动提交模式下不应调用 begin");
    }

    /// 全局提交策略是「不自动提交」时，即使连接本身开着自动提交，也要先进事务。
    #[test]
    fn no_commit_policy_opens_transaction() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let profile = ConnectionProfile::new("txlog", "txlog");
        let handle = SessionHandle::spawn(profile, {
            let log = Arc::clone(&log);
            move || {
                let mut registry = DriverRegistry::new();
                registry.register(Box::new(TxLoggingDriver { log }));
                registry
            }
        });
        wait_connected(&handle);

        let options = ExecOptions {
            commit_type: CommitType::NoCommit,
            ..ExecOptions::default()
        };
        assert_eq!(run_one_query(&handle, options), Some(true));
        assert_eq!(log.lock().unwrap().len(), 1);
    }

    /// 行数不多但单行特别大的结果不能内联。
    ///
    /// 只看行数的话，两千行、每行几百 KB 的文本会拼出几百 MB 的 JSON，
    /// 经 IPC 交给 WebView 时直接把渲染进程撑崩（表现为「一查询就崩溃」）。
    #[test]
    fn wide_rows_are_not_inlined_even_when_row_count_is_small() {
        use crate::value::Value;

        let make = |rows: usize, text_len: usize| QueryResult {
            columns: vec![crate::driver::Column {
                name: String::from("body"),
                type_name: Some(String::from("TEXT")),
            }],
            rows: (0..rows)
                .map(|_| vec![Value::Text("x".repeat(text_len))])
                .collect(),
            affected_rows: None,
            truncated: false,
            elapsed_ms: 1,
        };

        // 行数在阈值内、体积也小 —— 可以内联。
        let small = make(10, 100);
        assert!(small.rows.len() <= INLINE_RESULT_ROWS);
        assert!(estimate_result(&small) <= INLINE_RESULT_BYTES);

        // 行数在阈值内，但体积远超上限 —— 必须走分块。
        let wide = make(INLINE_RESULT_ROWS, 64 * 1024);
        assert!(
            wide.rows.len() <= INLINE_RESULT_ROWS,
            "这条用例要证明的就是「行数合规但体积超标」"
        );
        assert!(
            estimate_result(&wide) > INLINE_RESULT_BYTES,
            "两千行 × 64KB 必须被判为超标，否则会拼出巨大的 IPC 负载"
        );
    }
}

#[cfg(test)]
mod readonly_tests {
    use super::*;

    #[test]
    fn selects_are_not_writes() {
        assert!(!is_write_statement("SELECT 1"));
        assert!(!is_write_statement("SHOW TABLES"));
        assert!(!is_write_statement("EXPLAIN SELECT 1"));
    }

    #[test]
    fn dml_is_a_write() {
        assert!(is_write_statement("INSERT INTO t VALUES (1)"));
        assert!(is_write_statement("UPDATE t SET a = 1"));
        assert!(is_write_statement("DELETE FROM t"));
    }

    #[test]
    fn ddl_is_a_write() {
        assert!(is_write_statement("CREATE TABLE t (id INT)"));
        assert!(is_write_statement("ALTER TABLE t ADD COLUMN a INT"));
        assert!(is_write_statement("DROP TABLE t"));
    }

    #[test]
    fn comments_do_not_confuse_the_check() {
        // 注释里的 INSERT 不该让 SELECT 被当成写操作。
        assert!(!is_write_statement("-- INSERT INTO t
SELECT 1"));
        assert!(!is_write_statement("/* DELETE FROM t */ SELECT 1"));
    }
}
