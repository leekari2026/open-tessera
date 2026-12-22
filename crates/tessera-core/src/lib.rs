//! tessera-core：与具体数据库无关的核心模型。
//!
//! 统一取值类型、连接配置、驱动接口与注册表。

pub mod alter;
pub mod driver;
pub mod data_sync;
pub mod connection_file;
pub mod debug;
pub mod dependency;
pub mod dump;
pub mod error;
pub mod exec;
pub mod form;
pub mod navicat;
mod persist;
pub mod profile;
pub mod profile_column;
pub mod readonly;
pub mod query_store;
pub mod result_store;
pub mod routine;
pub mod schema;
pub mod schema_diff;
pub mod schema_graph;
pub mod script;
pub mod search;
pub mod server_object;
pub mod settings;
pub mod secret;
pub mod session;
pub mod store;
pub mod tasks;
pub mod transfer;
pub mod transfer_spec;
pub mod value;

pub use alter::{
    AlterApplier, AlterPhase, AlterStatement, AlterSupport, UnsupportedChange,
};
pub use driver::{
    AlterCapabilities, CancelHandle, CollectionInfo, Column, ColumnDef, ColumnInfo, Connection, Driver,
    DriverRegistry,
    DbUser, DropFailure, DropOutcome, DropTarget, ExplainOptions, ForeignKeyInfo, Grant,
    NamespaceOptions, QueryOptions, QueryResult,
    RowCursor,
    SchemaCapabilities, ServerLock, ServerSession, SortKey, TableAlter, TableCatalog, TableInfo,
    TableKind, TableStat,
    TableQuery,
};
pub use data_sync::{diff_rows, RowChange, SyncPlan};
pub use connection_file::{
    export_connections, import_connections, ConnectionExportOptions, ConnectionImport,
    ConnectionSkipped,
};
pub use debug::{
    DebugBreakpoint, DebugEvent, DebugFinish, DebugFrame, Debugger, DebugStarted, DebugStep,
    DebugStop, DebugTarget, DebugVariable,
};
pub use dump::{dump_sql, DumpOptions, DumpPhase, DumpProgress, DumpStats};
pub use error::{TesseraError, Result};
pub use exec::{CommitType, ErrorHandling, ExecOptions, ExecOutcome, Executed, Failure, ScriptProcessor};
pub use form::{AuthOption, ConnectionForm, FormField, FormFieldKey};
pub use navicat::{decrypt_password, parse_ncx, NavicatImport, NavicatSkipped};
pub use profile::{parse_hex_color, ConnectionProfile, SslMode, CONNECTION_TYPES};
pub use profile_column::{
    profile_sql, top_values_sql, ColumnProfile, ProfileOptions,
};
pub use query_store::{QueryStore, SavedQuery};
pub use search::{
    data_search_sql, search_names, SearchHit, SearchKinds, SearchMatchMode, SearchRequest,
    SearchResponse, SearchScope,
};
pub use schema_diff::{
    diff_schemas, plan_migration, render_script, MigrationPlan, PlannedStatement, SchemaDiff,
    TableChange,
};
pub use schema::{
    diff_models, Change, CheckConstraint, Column as SchemaColumn, ColumnChanges,
    ColumnModification, ColumnsDiff,
    DefaultValue, ForeignKey, GeneratedColumn, Index, IndexColumn, KeyConstraint, ListDiff,
    Partition, ReferentialAction, TableDiff, TableModel, TableOptions, Trigger, TriggerEvent,
    TriggerTiming, UniqueConstraint,
};
pub use settings::{Settings, SettingsPatch, SettingsStore};
pub use tasks::{
    CronSchedule, DateTimeParts, ScheduledTask, TaskAction, TaskStore,
};
pub use transfer::{
    transfer, TransferOptions, TransferProgress, TransferStage, TransferStats,
};
pub use result_store::{ResultMeta, ResultStore, RowsChunk, RowsError, MAX_ROWS_PER_CHUNK};
pub use readonly::read_only_violation;
pub use routine::{body_line_offset, RoutineInfo, RoutineKind, RoutineSource};
pub use schema_graph::{graph_from_catalog, GraphForeignKey, GraphTable, SchemaGraph};
pub use script::{run_script, script_size, ScriptFailure, ScriptOptions, ScriptProgress, ScriptStats};
pub use session::{RetryPolicy, SessionCommand, SessionEvent, SessionHandle, READ_ONLY_MAX_ROWS};
pub use store::ProfileStore;
pub use value::Value;
