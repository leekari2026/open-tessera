import { invoke } from "./platform/core";
import type { AiChatInput, AiSettings } from "./ai";
import type {
  AvailableExtension,
  ConnectionImportResult,
  Driver,
  DumpInput,
  ExplainOptions,
  MemoryBudget,
  NavicatImportResult,
  ObjectDependencies,
  Profile,
  ProfileInput,
  Routine,
  RoutineSource,
  ScriptInput,
  ServerObject,
  ServerObjectKind,
  SessionEvent,
  StatementSpan,
  TableAlter,
  TableChanges,
  TableQuery,
} from "./types";

export const api = {
  listDrivers: () => invoke<Driver[]>("list_drivers"),
  /**
   * 编辑器的大文档预算：后端按物理内存的 5% 算，启动时取一次。
   *
   * 硬编码阈值在小内存机器上会撑爆渲染进程，在大内存机器上又太保守。
   */
  memoryBudget: () => invoke<MemoryBudget>("memory_budget"),
  listProfiles: () => invoke<Profile[]>("list_profiles"),
  setProfileGroup: (profileId: string, group: string) =>
    invoke<Profile>("set_profile_group", { profileId, group }),
  setProfileHidden: (profileId: string, hidden: string[]) =>
    invoke<Profile>("set_profile_hidden", { profileId, hidden }),
  saveProfile: (input: ProfileInput) => invoke<Profile>("save_profile", { input }),
  createDemoConnection: () => invoke<Profile>("create_demo_connection"),
  deleteProfile: (id: string) => invoke<void>("delete_profile", { id }),
  /** 导入 Navicat 导出的连接文件（.ncx）。 */
  importNavicatNcx: (path: string) =>
    invoke<NavicatImportResult>("import_navicat_ncx", { path }),
  /** 导出 Tessera 连接文件（.tconn）。 */
  exportConnections: (
    path: string,
    profileIds: string[],
    includePasswords: boolean,
    passphrase: string | null,
  ) =>
    invoke<number>("export_connections", {
      path,
      profileIds,
      includePasswords,
      passphrase,
    }),
  /** 导入 Tessera 连接文件（.tconn）。 */
  importConnections: (path: string, passphrase: string | null) =>
    invoke<ConnectionImportResult>("import_connections", { path, passphrase }),
  testProfile: (input: ProfileInput) => invoke<string>("test_profile", { input }),

  connect: (profileId: string) => invoke<string>("connect", { profileId }),
  connectWithSsh: (
    profileId: string,
    sshPassword: string | null,
    sshPassphrase: string | null,
  ) =>
    invoke<string>("connect_with_ssh", { profileId, sshPassword, sshPassphrase }),
  disconnect: (connId: string) => invoke<void>("disconnect", { connId }),
  pollEvents: (connId: string) => invoke<SessionEvent[]>("poll_events", { connId }),

  namespaces: (connId: string) => invoke<void>("namespaces", { connId }),
  schema: (connId: string, namespace: string | null) =>
    invoke<void>("schema", { connId, namespace }),
  columns: (connId: string, namespace: string | null, table: string) =>
    invoke<void>("columns", { connId, namespace, table }),
  catalog: (connId: string, namespace: string | null) =>
    invoke<void>("catalog", { connId, namespace }),
  ddl: (connId: string, namespace: string | null, table: string) =>
    invoke<void>("ddl", { connId, namespace, table }),
  connectionInfo: (connId: string) =>
    invoke<void>("connection_info", { connId }),
  redisKey: (connId: string, namespace: string | null, key: string) =>
    invoke<void>("redis_key", { connId, namespace, key }),
  databases: (connId: string) => invoke<void>("databases", { connId }),
  useDatabase: (connId: string, database: string) =>
    invoke<void>("use_database", { connId, database }),

  /** 拉取用户列表（结果走 `users` 事件）。 */
  users: (connId: string) => invoke<void>("users", { connId }),
  /** 拉取授权列表（结果走 `grants` 事件）。 */
  grants: (connId: string) => invoke<void>("grants", { connId }),

  /** 把结果集写成 XLSX。 */
  exportXlsx: (
    path: string,
    sheetName: string,
    columns: string[],
    rows: import("./types").Cell[][],
  ) =>
    invoke<void>("export_xlsx", { path, sheetName, columns, rows }),
  /** 按统一 TransferSpec 导出：多表 → 目录，或单结果 → 单文件。 */
  exportTables: (connId: string, spec: import("./types").TransferSpec) =>
    invoke<import("./types").TransferExportOutcome>("export_tables", { connId, spec }),

  /** 读一张表的完整结构模型。 */
  /** 新建表（生成 CREATE TABLE 并执行）。 */
  createTable: (connId: string, model: unknown) =>
    invoke<string[]>("create_table", { connId, model }),
  /** 预览新建表的语句。 */
  previewCreateTable: (connId: string, model: unknown) =>
    invoke<import("./types").AlterStatement[]>("preview_create_table", { connId, model }),
  tableModel: (connId: string, namespace: string | null, table: string) =>
    invoke<import("./types").TableModel>("table_model", {
      connId,
      namespace,
      table,
    }),
  /** 对象依赖：使用 / 被使用（PostgreSQL pg_depend）。 */
  objectDependencies: (
    connId: string,
    namespace: string | null,
    object: string,
  ) => invoke<ObjectDependencies>("object_dependencies", { connId, namespace, object }),
  /** 同步读取表的 DDL（信息窗格内联展示）。 */
  tableDdl: (connId: string, namespace: string | null, table: string) =>
    invoke<string>("table_ddl", { connId, namespace, table }),

  /** 读无模式集合的概要：文档数、大小与索引。 */
  collectionInfo: (
    connId: string,
    namespace: string | null,
    collection: string,
  ) =>
    invoke<import("./types").CollectionInfo>("collection_info", {
      connId,
      namespace,
      collection,
    }),

  /** 读当前库各表的存储统计（大小、行数）；驱动不支持时返回空数组。 */
  tableStats: (connId: string, namespace: string | null) =>
    invoke<import("./types").TableStat[]>("table_stats", { connId, namespace }),

  /** 预览结构变更会生成哪些语句。 */
  previewTableDiff: (
    connId: string,
    namespace: string | null,
    table: string,
    diff: import("./types").TableDiff,
  ) =>
    invoke<import("./types").AlterStatement[]>("preview_table_diff", {
      connId,
      namespace,
      table,
      diff,
    }),

  /** 执行结构变更。 */
  applyTableDiff: (
    connId: string,
    namespace: string | null,
    table: string,
    diff: import("./types").TableDiff,
  ) =>
    invoke<string[]>("apply_table_diff", { connId, namespace, table, diff }),

  /** 读表的外键关系。结果通过 `foreignKeys` 事件回传。 */
  foreignKeys: (connId: string, namespace: string | null, table: string) =>
    invoke<void>("foreign_keys", { connId, namespace, table }),

  loadTable: (
    connId: string,
    namespace: string | null,
    table: string,
    limit: number,
    offset: number,
    query?: TableQuery | null,
  ) =>
    invoke<number>("load_table", {
      connId,
      namespace,
      table,
      limit,
      offset,
      query: query ?? null,
    }),

  sessions: (connId: string) => invoke<void>("sessions", { connId }),
  killSession: (connId: string, id: string) =>
    invoke<void>("kill_session", { connId, id }),
  locks: (connId: string) => invoke<void>("locks", { connId }),
  explainSql: (
    connId: string,
    sql: string,
    options?: ExplainOptions,
    inTransaction = false,
  ) =>
    invoke<string>("explain_sql", {
      connId,
      sql,
      options: options ?? null,
      inTransaction,
    }),
  alterPreview: (
    connId: string,
    namespace: string | null,
    table: string,
    alter: TableAlter,
  ) =>
    invoke<string[]>("alter_preview", { connId, namespace, table, alter }),
  alterTable: (
    connId: string,
    namespace: string | null,
    table: string,
    alter: TableAlter,
  ) => invoke<void>("alter_table", { connId, namespace, table, alter }),

  previewTableChanges: (
    connId: string,
    namespace: string | null,
    table: string,
    changes: TableChanges,
  ) =>
    invoke<string[]>("preview_table_changes", {
      connId,
      namespace,
      table,
      changes,
    }),
  applyTableChanges: (
    connId: string,
    namespace: string | null,
    table: string,
    changes: TableChanges,
  ) =>
    invoke<number>("apply_table_changes", {
      connId,
      namespace,
      table,
      changes,
    }),

  execute: (connId: string, sql: string, maxRows: number, namespace?: string | null) =>
    invoke<number>("execute", { connId, sql, maxRows, namespace: namespace ?? null }),
  /**
   * 按后端方言切分 SQL，返回每条语句的偏移。
   *
   * 前端不再自己实现切分器：两套语义必然打架（执行按后端的块规则，
   * 高亮按前端的简化规则，光标定位会落到错的语句里）。
   */
  splitSql: (connId: string, sql: string) =>
    invoke<StatementSpan[]>("split_sql", { connId, sql }),
  cancel: (connId: string) => invoke<void>("cancel", { connId }),
  beginTx: (connId: string) => invoke<void>("begin_tx", { connId }),
  commitTx: (connId: string) => invoke<void>("commit_tx", { connId }),
  rollbackTx: (connId: string) => invoke<void>("rollback_tx", { connId }),

  saveTextFile: (path: string, contents: string) =>
    invoke<void>("save_text_file", { path, contents }),
  /** 在资源管理器中选中这个文件（导出完成后的收尾动作）。 */
  openLogFolder: () => invoke<string>("open_log_folder"),
  showInFolder: (path: string) => invoke<void>("show_in_folder", { path }),
  /** 把二进制内容写盘（ER 图导出 PNG），返回字节数；超过 64 MB 会被拒绝。 */
  saveBinaryFile: (path: string, bytes: number[]) =>
    invoke<number>("save_binary_file", { path, bytes }),
  /** 文件预览：前 N 行 + 编码识别。 */
  readTextFilePreview: (path: string, maxLines = 100) =>
    invoke<import("./types").TextFilePreview>("read_text_file_preview", {
      path,
      maxLines,
    }),
  /** 读整个文本文件（导入用，自动识别 GBK）。 */
  readTextFileAuto: (path: string) =>
    invoke<string>("read_text_file_auto", { path }),
  /** 从 CSV 文件导入（后端读取，支持 GBK）。 */
  importCsvFile: (input: {
    connId: string;
    table: string;
    namespace: string | null;
    path: string;
    delimiter?: string;
    hasHeader?: boolean;
    strategy?: "error" | "ignore" | "update" | "replace";
  }) =>
    invoke<{ rows: number; failed: number; statements: number; elapsedMs: number }>(
      "import_csv_file",
      input,
    ),
  /** 同步执行一条维护 / 监控查询。 */
  queryOnce: (connId: string, sql: string) =>
    invoke<import("./types").QueryOnceResult>("query_once", { connId, sql }),
  readTextFile: (path: string) => invoke<string>("read_text_file", { path }),
  /** 整库结构（ER 图）：表、列、主键和外键关系。 */
  schemaGraph: (connId: string, namespace: string | null) =>
    invoke<import("./types").SchemaGraph>("schema_graph", { connId, namespace }),

  /**
   * 读取一个单元格的完整内容。
   *
   * 结果事件里的 BLOB 只带前 48 字节的预览；值查看器显示图片、完整 Hex 时用这个回取。
   * 超过 32 MB 的值会报错，此时应改用 `saveResultCell` 直接写文件。
   */
  resultCell: (connId: string, resultId: number, row: number, column: number) =>
    invoke<import("./types").FullCell>("result_cell", {
      connId,
      resultId,
      row,
      column,
    }),
  /** 把一个单元格的完整内容写入文件（BLOB 为原始字节，文本为 UTF-8），返回字节数。 */
  saveResultCell: (
    connId: string,
    resultId: number,
    row: number,
    column: number,
    path: string,
  ) =>
    invoke<number>("save_result_cell", { connId, resultId, row, column, path }),
  /**
   * 分组面板的统计查询：同步返回结果。只接受单条 SELECT，
   * 最多返回 201 行（多出的一行用来判断分组是否超过 200 个）。
   */
  groupQuery: (connId: string, sql: string, namespace: string | null) =>
    invoke<import("./types").ResultSet>("group_query", { connId, sql, namespace }),
  /**
   * 导出 SQL：后端直接把脚本流式写入 `path`，内容不进前端。
   * 完成后由 `dumpDone` 事件回传路径与统计。
   */
  dumpSqlFile: (connId: string, path: string, input: DumpInput) =>
    invoke<void>("dump_sql_file", { connId, path, input }),
  /**
   * 运行 SQL 文件：后端直接读盘执行，内容不进前端。
   *
   * 进度与结果由 `scriptProgress` / `scriptDone` / `scriptFailed` 事件回传。
   */
  runSqlFile: (connId: string, input: ScriptInput) =>
    invoke<void>("run_sql_file", { connId, input }),

  createNamespace: (
    connId: string,
    name: string,
    charset?: string,
    collation?: string,
  ) =>
    invoke<void>("create_namespace", {
      connId,
      name,
      charset: charset ?? null,
      collation: collation ?? null,
    }),
  dropNamespace: (connId: string, name: string) =>
    invoke<void>("drop_namespace", { connId, name }),
  renameNamespace: (connId: string, from: string, to: string) =>
    invoke<void>("rename_namespace", { connId, from, to }),
  /**
   * 批量删除表 / 视图。
   *
   * 带 `kind` 是因为视图要用 `DROP VIEW`：MySQL 的 `DROP TABLE` 对视图
   * 会静默跳过，删完视图还在。
   *
   * 结果由 `objectsDropped` 事件回传——这个命令只是投递，
   * 真正删没删掉要看那条事件。
   */
  dropTable: (
    connId: string,
    namespace: string | null,
    targets: { name: string; kind: string }[],
  ) => invoke<void>("drop_table", { connId, namespace, targets }),
  renameTable: (
    connId: string,
    namespace: string | null,
    from: string,
    to: string,
  ) => invoke<void>("rename_table", { connId, namespace, from, to }),
  duplicateTable: (
    connId: string,
    namespace: string | null,
    from: string,
    to: string,
    withData: boolean,
  ) =>
    invoke<void>("duplicate_table", {
      connId,
      namespace,
      from,
      to,
      withData,
    }),

  aiSettings: () => invoke<AiSettings>("ai_settings"),
  /**
   * 保存 AI 设置。`apiKey` 为 `null` 表示不改，空串表示清除。
   *
   * Key 在 Rust 侧用 DPAPI 加密后落盘，前端从不持有明文。
   */
  saveAiSettings: (input: {
    sendTypes?: boolean;
    sendForeignKeys?: boolean;
    sendIndexes?: boolean;
    enabled?: boolean;
    extraInstructions?: string;
    baseUrl: string;
    model: string;
    apiKey: string | null;
    timeoutSecs: number;
    contextTokens: number;
    sendComments: boolean;
  }) => invoke<AiSettings>("save_ai_settings", input),
  aiTest: (baseUrl: string, model: string, apiKey: string | null) =>
    invoke<string>("ai_test", { baseUrl, model, apiKey }),
  /**
   * 开始一轮对话。过程由 `ai://event` 事件回传（文本增量、工具调用、确认、结束、出错）。
   */
  aiChat: (input: AiChatInput) => invoke<void>("ai_chat", { input }),
  /** 答复「执行查询」的确认；返回 `false` 表示这次确认已经失效（请求已结束）。 */
  aiConfirm: (requestId: number, callId: string, approve: boolean, autoApprove: boolean) =>
    invoke<boolean>("ai_confirm", { requestId, callId, approve, autoApprove }),
  aiCancel: () => invoke<boolean>("ai_cancel"),
  confirmAiSchema: (connId: string) =>
    invoke<void>("confirm_ai_schema", { connId }),
  aiSaveProfile: (input: {
    id?: string | null;
    name: string;
    baseUrl: string;
    model: string;
    apiKey?: string | null;
    timeoutSecs: number;
  }) => invoke<void>("ai_save_profile", input),
  aiDeleteProfile: (id: string) => invoke<boolean>("ai_delete_profile", { id }),
  aiSetDefaultProfile: (id: string) =>
    invoke<void>("ai_set_default_profile", { id }),
  aiAssignProfile: (connId: string, profileId: string | null) =>
    invoke<void>("ai_assign_profile", { connId, profileId }),

  /** 函数 / 存储过程目录。 */
  routines: (connId: string, namespace: string | null) =>
    invoke<Routine[]>("routines", { connId, namespace }),
  serverObjects: (
    connId: string,
    namespace: string | null,
    kind: ServerObjectKind,
  ) => invoke<ServerObject[]>("server_objects", { connId, namespace, kind }),
  serverObjectDdl: (
    connId: string,
    namespace: string | null,
    kind: ServerObjectKind,
    name: string,
  ) => invoke<string>("server_object_ddl", { connId, namespace, kind, name }),
  availableExtensions: (connId: string) =>
    invoke<AvailableExtension[]>("available_extensions", { connId }),
  routineSource: (connId: string, namespace: string | null, key: string) =>
    invoke<RoutineSource>("routine_source", { connId, namespace, key }),
  /**
   * 开始调试，停在第一个断点处后返回。之后的单步、断点、结束都通过
   * `debug://event` 事件回传。
   */
  debugStart: (input: DebugStartInput) =>
    invoke<DebugStarted>("debug_start", { input }),
  /** `into` / `over` / `continue`；返回 false 表示没有进行中的调试。 */
  debugStep: (step: "into" | "over" | "continue") =>
    invoke<boolean>("debug_step", { step }),
  debugBreakpoint: (line: number, enabled: boolean) =>
    invoke<boolean>("debug_breakpoint", { line, enabled }),
  debugStop: () => invoke<boolean>("debug_stop"),
  debugActive: () => invoke<boolean>("debug_active"),
};

export type DebugStartInput = {
  connId: string;
  namespace: string | null;
  oid: number;
  /** 完整的调用语句。 */
  call: string;
  /** 断点所在的行，相对函数体正文。 */
  breakpoints: number[];
};

export type DebugStarted = {
  breakpoints: { line: number; set: boolean }[];
  /** false：目标没有碰到断点就执行完了。 */
  stopped: boolean;
};