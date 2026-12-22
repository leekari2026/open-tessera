import { t } from "./i18n";
/** 「验证」下拉的一项。needsUser / needsPassword 决定是否显示用户名、密码。 */
export type AuthOption = {
  value: string;
  label: string;
  needsUser: boolean;
  needsPassword: boolean;
};

export type FormFieldKey = "host" | "port" | "user" | "password" | "database";

export type FormField = {
  key: FormFieldKey;
  label: string;
  placeholder: string;
  required: boolean;
};

/** 驱动声明的「常规」页形状：不同数据库的连接字段不一样。 */
export type ConnectionForm = {
  authOptions: AuthOption[];
  defaultAuth: string;
  fields: FormField[];
  /** 新建连接时预填的库名；空表示不预填。 */
  defaultDatabase: string;
  note: string;
};

/**
 * 对象树操作能力，由驱动声明（`Driver::schema_capabilities()`）。
 *
 * 前端只按它渲染右键菜单，不再写 `if (driver === "redis")` 这类判断：
 * 不同数据库能做的事差别很大，能力归驱动管。
 */
export type SchemaCapabilities = {
  createNamespace: boolean;
  dropNamespace: boolean;
  renameNamespace: boolean;
  dropTable: boolean;
  renameTable: boolean;
  duplicateTable: boolean;
  dumpSql: boolean;
  runSqlFile: boolean;
  hasTables: boolean;
  listsNamespaces: boolean;
  /** 对象树里有「函数」分类：能列出函数 / 存储过程并查看源码。 */
  hasRoutines: boolean;
  /** 能逐行调试函数 / 存储过程。 */
  debugRoutines: boolean;
  /** 对象树里的「表」实际是键（Redis）。 */
  browseKeys: boolean;
  /** 对象树里的「表」实际是集合（MongoDB）。 */
  browseCollections: boolean;
  /** 右键「清空表」：DELETE 全表但不重置自增（Navicat 的清空表）。 */
  clearTable: boolean;
  /** 库级维护入口（整库 ANALYZE / VACUUM / REINDEX）。 */
  maintenanceDatabase: boolean;
  /** 对象树有「事件」分类（MySQL / MariaDB）。 */
  hasEvents: boolean;
  /** 对象树有「表空间」分类（MySQL）。 */
  hasTablespaces: boolean;
  /** 对象树有「扩展」分类 + 管理扩展对话框（PostgreSQL）。 */
  hasExtensions: boolean;
  /** 对象树有「类型」分类（PostgreSQL 的 enum / domain / composite / range）。 */
  hasTypes: boolean;
  /** 信息窗格能查看「使用 / 被使用」依赖（PostgreSQL 的 pg_depend）。 */
  hasDependencies: boolean;
  /** 库右键「查看主表」（SQLite 的 sqlite_master）。 */
  hasMasterTable: boolean;
};

/**
 * 表设计器能力，由驱动声明（`Driver::alter_capabilities()`）。
 *
 * 各数据库的 ALTER TABLE 差别很大：SQLite 不能改列类型和主键，
 * ClickHouse 不能改主键。设计器按这份声明裁剪可编辑项，
 * 而不是让用户改完才在保存时报错。
 */
export type AlterCapabilities = {
  supported: boolean;
  addColumn: boolean;
  modifyColumn: boolean;
  dropColumn: boolean;
  modifyPrimaryKey: boolean;
  renameColumn: boolean;
  columnComment: boolean;
  /** 自增（MySQL AUTO_INCREMENT）。 */
  autoIncrement: boolean;
  /** 无符号（MySQL UNSIGNED）。 */
  unsigned: boolean;
  /** 填充零（MySQL ZEROFILL）。 */
  zerofill: boolean;
  /** 类型输入框的候选（按方言给，例如 MySQL 的 int / PG 的 integer）。 */
  typeHints: string[];
};

export type Driver = {
  name: string;
  displayName: string;
  defaultPort: number;
  supportsTables: boolean;
  supportsEditing: boolean;
  /** 执行计划是否支持选项（PostgreSQL 的 ANALYZE / BUFFERS / WAL 等）。 */
  explainOptions: boolean;
  /** 是否有锁等待面板。 */
  supportsLocks: boolean;
  /** 是否有表维护工具。 */
  maintenance: boolean;
  /** 连接对话框的 SSL 页签是否会被驱动读取。 */
  tls: boolean;
  form: ConnectionForm;
  capabilities: SchemaCapabilities;
  alter: AlterCapabilities;
};

/** 执行计划选项；默认值与 DBeaver 的 PostgreSQL 计划配置一致。 */
export type ExplainOptions = {
  analyze: boolean;
  verbose: boolean;
  costs: boolean;
  settings: boolean;
  buffers: boolean;
  wal: boolean;
  timing: boolean;
  summary: boolean;
};

export const defaultExplainOptions: ExplainOptions = {
  analyze: false,
  verbose: false,
  costs: true,
  settings: false,
  buffers: false,
  wal: false,
  timing: true,
  summary: false,
};

/** 该连接的驱动支持哪些表结构编辑；驱动没加载完时按不支持处理。 */
export function alterCapabilitiesOf(
  drivers: Driver[],
  driverName: string,
): AlterCapabilities {
  return (
    drivers.find((item) => item.name === driverName)?.alter ?? {
      supported: false,
      addColumn: false,
      modifyColumn: false,
      dropColumn: false,
      modifyPrimaryKey: false,
      renameColumn: false,
      columnComment: false,
      autoIncrement: false,
      unsigned: false,
      zerofill: false,
      typeHints: [],
    }
  );
}

/** 该连接对应驱动的能力；驱动列表还没加载完时按「什么都不支持」处理。 */
export function capabilitiesOf(
  drivers: Driver[],
  driverName: string,
): SchemaCapabilities {
  return (
    drivers.find((item) => item.name === driverName)?.capabilities ?? {
      createNamespace: false,
      dropNamespace: false,
      renameNamespace: false,
      dropTable: false,
      renameTable: false,
      duplicateTable: false,
      dumpSql: false,
      runSqlFile: false,
      hasTables: false,
      listsNamespaces: false,
      hasRoutines: false,
      debugRoutines: false,
      browseKeys: false,
      browseCollections: false,
      clearTable: false,
      maintenanceDatabase: false,
      hasEvents: false,
      hasTablespaces: false,
      hasExtensions: false,
      hasTypes: false,
      hasDependencies: false,
      hasMasterTable: false,
    }
  );
}

export type Profile = {
  id: string;
  name: string;
  driver: string;
  host: string;
  port: number;
  /** 认证方式（「验证」下拉）；SQL 驱动为空。 */
  auth: string;
  user: string;
  database: string;
  options: Record<string, string>;
  hasPassword: boolean;
  readOnly: boolean;
  autocommit: boolean;
  useSsh: boolean;
  sshHost: string;
  sshPort: number;
  sshUser: string;
  sshAuth: string;
  sshKeyPath: string;
  hasSshPassword: boolean;
  hasSshPassphrase: boolean;
  sshSavePassphrase: boolean;
  sslMode: string;
  sslCa: string;
  sslCert: string;
  sslKey: string;
  sslCipher: string;
  sslCrl: string;
  /** HTTP 隧道（连接对话框的 HTTP 页签）：把 SQL POST 给服务端 ntunnel_*.php。 */
  useHttp: boolean;
  httpUrl: string;
  httpCache: boolean;
  /** 连接类型：`dev` / `test` / `prod`。 */
  connectionType: string;
  /** 自定义颜色（`#rrggbb`）；空表示跟随连接类型的默认色。 */
  color: string;
  /** 连接成功后执行的初始化 SQL。 */
  bootstrapSql: string;
  /** 连接分组（`/` 分隔多级）。 */
  group: string;
  /** 隐藏的表 / 视图（`namespace\u0000name`）。 */
  hiddenObjects: string[];
  keepaliveSec: number;
  reconnectAttempts: number;
  bootstrapIgnoreErrors: boolean;
  transactionIsolation: string;
  overrides: ConnectionOverrides;
};

export type ConnectionOverrides = {
  rowLimit: number | null;
  commitMode: string | null;
  errorHandling: string | null;
  statementTimeoutSec: number | null;
};

export type ProfileInput = {
  id?: string | null;
  name: string;
  driver: string;
  host: string;
  port: number;
  auth?: string;
  user: string;
  database: string;
  password?: string | null;
  options?: Record<string, string>;
  useSsh?: boolean;
  sshHost?: string;
  sshPort?: number;
  sshUser?: string;
  sshAuth?: string;
  sshKeyPath?: string;
  sshPassword?: string | null;
  sshPassphrase?: string | null;
  sshSavePassphrase?: boolean;
  sslMode?: string;
  sslCa?: string;
  sslCert?: string;
  sslKey?: string;
  sslCipher?: string;
  sslCrl?: string;
  useHttp?: boolean;
  httpUrl?: string;
  httpCache?: boolean;
  /** 只读模式：拒绝写操作。 */
  readOnly?: boolean;
  /** 自动提交。 */
  autocommit?: boolean;
  /** 连接类型：`dev` / `test` / `prod`。 */
  connectionType?: string;
  /** 自定义颜色；空表示跟随连接类型的默认色。 */
  color?: string;
  /** 连接成功后执行的初始化 SQL。 */
  bootstrapSql?: string;
  group?: string;
  hiddenObjects?: string[];
  keepaliveSec?: number;
  reconnectAttempts?: number;
  bootstrapIgnoreErrors?: boolean;
  transactionIsolation?: string;
  overrides?: ConnectionOverrides;
};

export type TableInfo = {
  name: string;
  kind: TableKind;
  /** 注释或驱动附加的说明（Redis 键的类型 / TTL / 内存）。 */
  comment?: string | null;
};

/** 一张表的存储统计（后端 `TableStat` 的镜像）。 */
export type TableStat = {
  name: string;
  rows?: number | null;
  sizeBytes?: number | null;
  indexBytes?: number | null;
};

/** Navicat `.ncx` 导入里被跳过的一条连接。 */
export type SkippedConnection = {
  name: string;
  connType: string;
  reason: string;
};

/** Navicat `.ncx` 导入结果。 */
export type NavicatImportResult = {
  imported: Profile[];
  skipped: SkippedConnection[];
  warnings: string[];
};

/** Tessera 连接文件（`.tconn`）导入结果。 */
export type ConnectionImportResult = {
  imported: Profile[];
  skipped: SkippedConnection[];
  warnings: string[];
  /** 文件包含加密密码但没有提供口令；此时尚未导入任何连接。 */
  needsPassphrase: boolean;
};

export type TableKind = "table" | "view" | "matview" | "sequence";

export type ColumnInfo = {
  name: string;
  typeName: string | null;
  notNull?: boolean;
  primaryKey?: boolean;
  /** 列注释；驱动读不到时为 null。 */
  comment?: string | null;
  /** 列默认值。 */
  defaultValue?: string | null;
  /** 自增（MySQL AUTO_INCREMENT）。 */
  autoIncrement?: boolean;
  /** 无符号（MySQL UNSIGNED）。 */
  unsigned?: boolean;
  /** 填充零（MySQL ZEROFILL）。 */
  zerofill?: boolean;
  /** 生成列表达式；普通列为 null。 */
  generated?: string | null;
};

/** 表 + 列，SQL 编辑器补全用。 */
export type TableCatalog = {
  name: string;
  kind: TableKind;
  /** 表/视图注释；驱动读不到时为 null。 */
  comment?: string | null;
  columns: ColumnInfo[];
};

/** 整库结构（ER 图）里的一张表。 */
export type GraphTable = TableCatalog & {
  /** 主键列，按定义顺序。 */
  primaryKey: string[];
};

/** 一条外键关系：`table.columns[i]` 引用 `refTable.refColumns[i]`。 */
export type GraphForeignKey = {
  table: string;
  name?: string | null;
  columns: string[];
  refTable: string;
  refColumns: string[];
};

/** 整库结构（ER 图）。 */
export type SchemaGraph = {
  tables: GraphTable[];
  foreignKeys: GraphForeignKey[];
  /** 表太多，只返回了前面的部分。 */
  truncated: boolean;
};

export type BlobCell = { __blob: number; preview: string };
export type Cell = null | number | string | BlobCell;
/** 网格里可编辑的标量值。 */
export type CellValue = null | number | string;

/**
 * 单元格的完整内容（`result_cell` 命令的返回值）。
 *
 * `kind` 为 `blob` 时内容在 `hex` 里（十六进制文本），其余在 `text` 里。
 */
export type FullCell = {
  kind: "null" | "integer" | "real" | "text" | "blob";
  text: string | null;
  hex: string | null;
  size: number;
};

/** 单元格在结果存储里的位置，用于回取完整内容。 */
export type CellSource = {
  connId: string;
  resultId: number;
  row: number;
  col: number;
};

/** 表数据页的排序键。 */
export type SortKey = { column: string; descending: boolean };

/** 表数据页的筛选 + 排序条件。 */
export type TableQuery = {
  filter: string;
  order: SortKey[];
};

/** 一个服务端会话（会话管理面板）。 */
export type ServerSession = {
  id: string;
  user: string;
  host: string;
  database: string;
  command: string;
  seconds: number;
  state: string;
  query: string;
  isCurrent: boolean;
};

/** 一条锁等待关系：被阻塞的会话 → 阻塞它的会话。 */
export type ServerLock = {
  blockedPid: string;
  blockedUser: string;
  blockingPid: string;
  blockingUser: string;
  blockedStatement: string;
  blockingStatement: string;
  waitSeconds: number;
};

/** 表设计器的一列定义。 */
export type ColumnDef = {
  name: string;
  /** 完整类型文本，例如 varchar(255)、decimal(10,2)。 */
  typeName: string;
  notNull: boolean;
  primaryKey: boolean;
  defaultValue: string | null;
  comment: string | null;
  autoIncrement: boolean;
  unsigned: boolean;
  zerofill: boolean;
};

/** 表设计器提交的结构变更。 */
export type TableAlter = {
  add: ColumnDef[];
  modify: ColumnDef[];
  drop: string[];
  oldPrimaryKey: string[];
  newPrimaryKey: string[];
};

export type CellChange = { column: string; value: CellValue };
export type RowUpdate = { key: CellChange[]; set: CellChange[] };
export type TableChanges = {
  deletes: CellChange[][];
  updates: RowUpdate[];
  inserts: CellChange[][];
};

/** 导出 SQL 的阶段，与后端 `DumpPhase` 对应。 */
export type DumpPhase = "readingCatalog" | "writingTables" | "finishing";

/**
 * 导出的内容范围。
 *
 * - `schema`：只导表结构（建表 / DROP），不带数据；
 * - `all`：结构 + 数据，完整备份。
 *
 * 对应 Navicat 转储对话框里「仅结构 / 结构和数据」那两档。
 */
export type DumpMode = "schema" | "all";

/**
 * 编辑器的大文档预算，由后端按机器物理内存算出（默认 5%）。
 *
 * 超过 `editorCharBudget` 的 SQL 会降级：不再每键回传全文、
 * 关掉选中高亮与结构补全，只保证能看能改不崩。
 */
export type MemoryBudget = {
  /** 物理内存总量（字节）；后端读不到时为 0。 */
  totalBytes: number;
  /** 取用的比例（百分比）。 */
  percent: number;
  /** 编辑器能容纳的字符数上限。 */
  editorCharBudget: number;
};

/** 运行 SQL 文件的输入。 */export type ScriptInput = {
  /** 脚本文件的绝对路径。文件由后端读，内容不进前端。 */
  path: string;
  /** 目标库/模式；`null` 表示连接当前默认。 */
  namespace?: string | null;
  /** 单条语句出错后是否继续。 */
  continueOnError: boolean;
};

/** 导出 SQL 的选项，对应「转储 SQL 文件」对话框。 */export type DumpInput = {
  /** 目标库/模式；`null` 表示连接当前默认。 */
  namespace?: string | null;
  /** 只导出这些表；空数组表示全部。 */
  tables?: string[];
  includeStructure: boolean;
  includeData: boolean;
  addDrop: boolean;
  completeInserts: boolean;
  extendedInserts: boolean;
  rowsPerInsert: number;
  /**
   * 语句里是否带库前缀（`db.table` / `USE db`）。
   *
   * 默认 `false`：脚本里只写表名，导进任意库名的目标库都能用。
   * 打开后脚本会绑死在导出时那个库上。
   */
  qualifyTables?: boolean;
};

export type ResultSet = {
  columns: ColumnInfo[];
  rows: Cell[][];
  affectedRows: number | null;
  truncated: boolean;
  elapsedMs: number;
  /**
   * 这份结果在后端结果存储里的编号。
   *
   * 无论内联还是分块，后端都存一份完整的行。事件里的 BLOB 只带前 48 字节的预览，
   * 值查看器凭这个编号回取单个单元格的完整内容（图片、另存为）。
   * 标签页关闭或重新执行时据此释放。
   */
  resultId?: number;
  /** 固定住的结果不会被下一次执行替换（结果工具栏的「固定结果」）。 */
  pinned?: boolean;
  /** 语句开头 `-- NAME:x` 注释给的页签名（Navicat 手册 p140）。 */
  name?: string;
  /**
   * 分块拉取的结果集：行数据不在 `rows` 里，要按 `resultId` 现拉。
   *
   * 行数超过后端阈值（2000）的结果走这条路，避免整包 JSON 序列化。
   * `rows` 此时是已拉到的部分，`loadedRows` 是它的长度。
   */
  chunked?: {
    resultId: number;
    total: number;
    /** 已经拉到本地的行数。 */
    loadedRows: number;
    /** 正在拉取，避免重复请求。 */
    loading: boolean;
    /** 拉取失败的原因（如结果集已被释放）。 */
    error?: string;
  };
};

/** 一条语句在原文中的位置，由后端 `split_sql` 返回。 */
export type StatementSpan = {
  /** 原文中的字节起点。 */
  start: number;
  /** 原文中的字节终点（不含分隔符）。 */
  end: number;
  /** 1-based 起始行号。 */
  startLine: number;
  /** 语句类别。 */
  kind: "query" | "dml" | "ddl" | "transaction" | "unknown";
};

export type SessionEvent =
  | { type: "connected" }
  | { type: "connectFailed"; message: string }
  /** 初始化 SQL 失败但被忽略（连接仍然成功）。 */
  | { type: "bootstrapWarning"; message: string }
  | { type: "namespaces"; namespaces: string[] }
  | { type: "schema"; namespace: string | null; tables: TableInfo[] }
  | { type: "columns"; namespace: string | null; table: string; columns: ColumnInfo[] }
  | {
      type: "catalog";
      namespace: string | null;
      tables: TableCatalog[];
      truncated: boolean;
    }
  | { type: "ddl"; table: string; ddl: string }
  | { type: "connectionInfo"; version: string }
  | { type: "keyDetail"; key: string; result: ResultSet }
  | {
      type: "foreignKeys";
      namespace: string | null;
      table: string;
      keys: ForeignKey[];
    }
  | {
      type: "users";
      users: {
        name: string;
        host: string;
        superuser: boolean;
        canLogin: boolean;
        locked: boolean;
      }[];
    }
  | {
      type: "grants";
      grants: {
        grantee: string;
        object: string;
        privilege: string;
        grantable: boolean;
      }[];
    }
  | { type: "grantChanged"; action: string; detail: string }
  | {
      type: "resultReady";
      index: number;
      total: number;
      resultId: number;
      columns: { name: string; typeName: string | null }[];
      rowCount: number;
      truncated: boolean;
      elapsedMs: number;
    }
  | { type: "sessions"; sessions: ServerSession[] }
  | { type: "locks"; locks: ServerLock[] }
  | { type: "sessionKilled"; id: string }
  | { type: "alterDone"; statements: number }
  | { type: "alterFailed"; message: string }
  | {
      type: "dumpDone";
      /** 脚本已由后端写盘，这里只带路径与统计。 */
      path: string;
      tables: number;
      rows: number;
      truncatedTables: string[];
    }
  | { type: "dumpFailed"; message: string }
  | {
      type: "dumpProgress";
      tablesDone: number;
      tablesTotal: number;
      rowsDone: number;
      current: string;
      phase: DumpPhase;
    }
  | {
      type: "scriptProgress";
      statementsDone: number;
      bytesDone: number;
      bytesTotal: number;
      line: number;
      failed: number;
    }
  | { type: "scriptFailure"; line: number; preview: string; message: string }
  | {
      type: "scriptDone";
      statements: number;
      affected: number;
      failed: number;
      elapsedMs: number;
      cancelled: boolean;
    }
  | { type: "scriptFailed"; message: string }
  | {
      type: "schemaChanged";
      action: string;
      namespace: string | null;
      detail: string;
    }
  | { type: "schemaChangeFailed"; action: string; message: string }
  | {
      type: "objectsDropped";
      namespace: string | null;
      dropped: string[];
      failed: { name: string; message: string }[];
    }
  | { type: "databases"; databases: string[] }
  | { type: "databaseChanged"; database: string }
  | {
      type: "result";
      index: number;
      total: number;
      result: ResultSet;
      /** 这份结果在后端结果存储里的编号。 */
      resultId: number;
    }
  | { type: "queryFailed"; index: number; cancelled: boolean; message: string }
  | { type: "scriptError"; index: number; message: string; hasMore: boolean }
  | { type: "queryDone"; statements: number; affected: number; elapsedMs: number }
  | { type: "applyDone"; statements: number; affected: number; elapsedMs: number }
  | { type: "applyFailed"; message: string }
  | { type: "txState"; inTx: boolean }
  | { type: "error"; message: string }
  | { type: "reconnecting"; attempt: number; message: string }
  | { type: "reconnected"; lostTransaction: boolean }
  | { type: "reconnectFailed"; message: string }
  | { type: "closed" };

export type ConnStatus =
  | "connecting"
  | "connected"
  /** 连接断了，后台正在重连；这期间不接受新查询。 */
  | "reconnecting"
  | "error"
  | "closed";

export type Conn = {
  id: string;
  profileId: string;
  name: string;
  driver: string;
  status: ConnStatus;
  error?: string;
  namespaces: string[];
  tables: Record<string, TableInfo[]>;
  columns: Record<string, ColumnInfo[]>;
  /** namespace → 表 + 列，SQL 编辑器补全缓存。 */
  catalog: Record<string, TableCatalog[]>;
  loading: Record<string, boolean>;
  expanded: Record<string, boolean>;
  expandedCats: Record<string, boolean>;
  expandedTables: Record<string, boolean>;
  tx: boolean;
  pending: number[];
  serverVersion?: string;
  databases?: string[];
  currentDatabase?: string;
  /**
   * 用户最近在连接树里点过的库/模式。
   *
   * 新建查询窗口默认落在这里（对应 Navicat 里「在哪个库里点新建查询」的直觉），
   * 而不是下拉列表的第一个库。`undefined` 表示还没点过。
   */
  activeNamespace?: string | null;
  /** 服务端会话列表（会话管理面板）。 */
  sessions?: ServerSession[];
  /** 锁等待关系（锁等待面板）。 */
  locks?: ServerLock[];
};

export type TabKind =
  | "query"
  | "table"
  | "objects"
  | "key"
  | "designer"
  | "er"
  | "routines"
  | "routine"
  | "serverObjects";
export type ObjectKind = "table" | "view" | "matview" | "sequence";

/** 长尾服务器对象：Navicat 的「其它」与管理扩展（手册 p50 / p68）。 */
export type ServerObjectKind = "event" | "tablespace" | "extension" | "type";

export type ServerObject = {
  name: string;
  kind: ServerObjectKind;
  /** 附加列的值，顺序见 `serverObjectColumns(kind)`。 */
  fields: string[];
};

/** 依赖关系里的一个对象（PostgreSQL `pg_identify_object`）。 */
export type ObjectDependency = {
  /** `pg_identify_object` 的类型原文：table / view / sequence / index / function … */
  kind: string;
  schema: string | null;
  name: string;
  /** 完整标识，例如 `public.orders.id`。 */
  identity: string;
  /** n 普通 / a 自动 / i 内部。 */
  dependencyType: string;
  /** 当前对象内部产生依赖的部分（列名）。 */
  detail: string | null;
};

/** 一个对象的双向依赖。 */
export type ObjectDependencies = {
  /** 当前对象依赖谁。 */
  uses: ObjectDependency[];
  /** 谁依赖当前对象（DROP 时会被牵连）。 */
  usedBy: ObjectDependency[];
};

/** 统一数据搬运描述（与后端 `tessera_core::transfer_spec` 对齐）。 */
export type TransferFormat = "csv" | "xlsx";
export type TransferWriteMode = "error" | "ignore" | "update" | "replace";

export type TransferProducer =
  | {
      kind: "rows";
      columns: string[];
      rows: unknown[][];
      label?: string | null;
    }
  | { kind: "table"; namespace: string | null; table: string }
  | { kind: "csvFile"; path: string; delimiter: string; hasHeader: boolean };

export type TransferConsumer =
  | {
      kind: "directory";
      directory: string;
      format: TransferFormat;
      fileTemplate: string;
    }
  | { kind: "file"; path: string; format: TransferFormat }
  | {
      kind: "table";
      connId: string;
      namespace: string | null;
      table: string;
      mode: TransferWriteMode;
    }
  | {
      kind: "tables";
      connId: string;
      namespace: string | null;
      mode: TransferWriteMode;
      dropTarget?: boolean;
      clearTarget?: boolean;
      ignoreErrors?: boolean;
    };

export type TransferCsvOptions = {
  delimiter: string;
  header: boolean;
  bom: boolean;
};

export type TransferSpec = {
  producers: TransferProducer[];
  consumer: TransferConsumer;
  maxRows?: number | null;
  csv: TransferCsvOptions;
};

export type TransferFileResult = {
  source: string;
  path: string;
  rows: number;
  truncated: boolean;
  error: string | null;
};

export type TransferExportOutcome = {
  files: TransferFileResult[];
  rows: number;
  failed: number;
};

export type AvailableExtension = {
  name: string;
  defaultVersion: string;
  installedVersion: string | null;
  comment: string | null;
};

/** 函数 / 存储过程目录里的一条。 */
export type Routine = {
  name: string;
  /** 驱动内唯一标识，取源码时原样传回。 */
  key: string;
  kind: "function" | "procedure";
  /** 实现语言（`plpgsql` / `sql` …）。 */
  language: string;
  /** 输入参数签名，例如 `a integer, b text`。 */
  arguments: string;
  returnType: string | null;
  comment: string | null;
  /** 服务器上的对象 id。 */
  oid: number;
  /** 能不能逐行调试：只有 PL/pgSQL 写的可以。 */
  debuggable: boolean;
};

/** 函数 / 存储过程的源码。 */
export type RoutineSource = {
  /** 完整的定义语句。 */
  ddl: string;
  /** 函数体正文；调试器的行号以它为准。 */
  body: string;
  /** 正文第一行在 `ddl` 里是第几行（从 0 数）。 */
  bodyLineOffset: number;
};

/** routine 标签页要记住的对象。 */
export type RoutineRef = {
  key: string;
  oid: number;
  name: string;
  kind: "function" | "procedure";
  language: string;
  arguments: string;
  debuggable: boolean;
};

/** 多语句执行时，每条语句的耗时与结果（「统计」面板）。 */
export type StatementStat = {
  /** 语句下标（0 基，按执行顺序）。 */
  index: number;
  elapsedMs: number;
  /** 结果集行数；不是查询语句时为 0。 */
  rows: number;
  /** 影响行数。 */
  affected: number;
  /** 这条语句的可见结果在 `results` 里的下标；没有结果集时为空。 */
  resultIndex?: number;
  /** 出错信息；重试成功后会被清掉。 */
  error?: string;
};

export type Tab = {
  id: number;
  kind: TabKind;
  title: string;
  connId: string;
  sql: string;
  running: boolean;
  results: ResultSet[];
  activeResult: number;
  /** 本次执行的后端切分原文；结果按语句下标回查 `-- NAME:` 页签名。 */
  statementTexts?: string[];
  /** serverObjects 页签看的是哪一类长尾对象。 */
  objectKind?: ServerObjectKind;
  error?: string;
  note?: string;
  elapsedMs?: number;
  affected?: number;
  /** 逐条语句的执行统计（多语句脚本用）。 */
  stats?: StatementStat[];
  /** 查询标签页绑定的 .sql 文件路径；从文件打开或另存后记录。 */
  path?: string;
  /** 编辑器里的 SQL 有未保存的修改。 */
  sqlDirty?: boolean;
  /** 没有主键的表：用户已确认用全部列定位来编辑。 */
  noPkEdit?: boolean;
  /** 表数据页 / 对象列表页字段。 */
  namespace?: string | null;
  table?: string;
  /** objects 标签页展示的对象类别。 */
  category?: ObjectKind;
  /** 表设计器：新建模式（表名可编辑、草稿为空）。 */
  creating?: boolean;
  /**
   * 查询标签页固定的目标库/模式。
   *
   * 对应查询窗口里的 catalog / schema 下拉
   * （`TQueryForm.cbCatalog` / `cbSchema` / `cbCatalogChange`）：
   * 每个查询窗口自己记住连的是哪个库，多个窗口互不影响。
   * `null` 表示跟随连接的当前库。
   */
  queryNamespace?: string | null;
  page: number;
  pageSize: number;
  total?: number;
  /** 表数据页的筛选 + 排序条件（下推到 SQL）。 */
  query?: TableQuery;
  /** 表数据保存中。 */
  saving?: boolean;
  /** 表数据页的外键关系，用于双击跳转。 */
  foreignKeys?: ForeignKey[];
  /** routine 标签页显示的函数。 */
  routine?: RoutineRef;
  /** 源码加载失败时的错误信息。 */
  routineError?: string;
};

/** 表结构模型，与后端 `TableModel` 对齐。 */
export type TableModel = {
  name: string;
  namespace: string | null;
  comment: string | null;
  columns: SchemaColumn[];
  primaryKey: KeyConstraint | null;
  indexes: SchemaIndex[];
  foreignKeys: SchemaForeignKey[];
  uniques: UniqueConstraint[];
  checks: CheckConstraint[];
  triggers: SchemaTrigger[];
  options: TableOptions;
  partitions: TablePartition[];
};

/** 表分区（MySQL information_schema / PostgreSQL pg_inherits）。 */
export type TablePartition = {
  name: string;
  method: string | null;
  expression: string | null;
  rows: number | null;
  dataBytes: number | null;
};

export type SchemaColumn = {
  name: string;
  typeName: string;
  notNull: boolean;
  default: DefaultValue | null;
  comment: string | null;
  autoIncrement: boolean;
  unsigned: boolean;
  zerofill: boolean;
  generated: { expression: string; stored: boolean } | null;
  collation: string | null;
};

export type DefaultValue =
  | { literal: string }
  | { expression: string }
  | "null";

export type KeyConstraint = { name: string | null; columns: string[] };

/** 无模式集合的概要（MongoDB）。 */
export type CollectionInfo = {
  /** 文档数；命令失败（例如视图）时为 null。 */
  count: number | null;
  sizeBytes: number | null;
  storageBytes: number | null;
  indexes: SchemaIndex[];
};

export type SchemaIndex = {
  name: string;
  unique: boolean;
  columns: IndexColumn[];
  method: string | null;
  predicate: string | null;
  comment: string | null;
};

export type IndexColumn = {
  name: string;
  descending: boolean | null;
  prefixLen: number | null;
};

export type SchemaForeignKey = {
  name: string | null;
  columns: string[];
  refTable: string;
  refNamespace: string | null;
  refColumns: string[];
  onDelete: ReferentialAction;
  onUpdate: ReferentialAction;
  deferrable: boolean;
};

export type ReferentialAction =
  | "noAction"
  | "restrict"
  | "cascade"
  | "setNull"
  | "setDefault";

export type UniqueConstraint = { name: string | null; columns: string[] };

export type CheckConstraint = {
  name: string | null;
  expression: string;
  enforced: boolean;
};

export type SchemaTrigger = {
  name: string;
  timing: "before" | "after" | "insteadOf";
  event: "insert" | "update" | "delete";
  body: string;
};

export type TableOptions = {
  engine: string | null;
  charset: string | null;
  collation: string | null;
  extra: [string, string][];
};

/** 结构变更 diff，与后端 `TableDiff` 对齐。 */
export type TableDiff = {
  columns: {
    added: SchemaColumn[];
    removed: string[];
    modified: { name: string; changes: Record<string, unknown> }[];
  };
  /** 变更前的完整列定义（MySQL MODIFY COLUMN 需要）。 */
  currentColumns?: SchemaColumn[];
  primaryKey: unknown | null;
  indexes: { added: SchemaIndex[]; removed: string[]; modified: [string, SchemaIndex][] };
  foreignKeys: { added: SchemaForeignKey[]; removed: string[]; modified: [string, SchemaForeignKey][] };
  uniques: { added: UniqueConstraint[]; removed: string[]; modified: [string, UniqueConstraint][] };
  checks: { added: CheckConstraint[]; removed: string[]; modified: [string, CheckConstraint][] };
  triggers: { added: SchemaTrigger[]; removed: string[]; modified: [string, SchemaTrigger][] };
  comment: unknown | null;
  options: { engine: unknown; charset: unknown; collation: unknown };
};

/** 一条待执行的 ALTER 语句。 */
export type AlterStatement = { phase: string; sql: string };

/** 一条外键关系。 */
export type ForeignKey = {
  name: string | null;
  columns: string[];
  refTable: string;
  refNamespace: string | null;
  refColumns: string[];
};

/**
 * 语句是否产出了结果集。
 *
 * 与后端 `QueryResult::is_result_set()` 同口径：只有 SELECT / SHOW / EXPLAIN
 * 这类语句带列，INSERT / UPDATE / DDL 只回影响行数。结果区只展示有输出的
 * 语句，否则一次执行多条语句时会冒出一串「影响 0 行」的空块。
 */
export function isResultSet(result: ResultSet): boolean {
  return result.columns.length > 0;
}

/**
 * 结果网格里 NULL 的显示文本，由设置对话框写入。
 *
 * 只影响屏幕显示；复制与导出仍写固定的 `NULL`，避免自定义文本（比如「无」）
 * 被下游程序当成真实数据。
 */
let nullText = "NULL";

export function setNullDisplay(text: string): void {
  nullText = text;
}

/** 结果网格是否显示行号列，由设置对话框写入。 */
let rowNumbersVisible = true;

export function setRowNumbersVisible(visible: boolean): void {
  rowNumbersVisible = visible;
}

export function showingRowNumbers(): boolean {
  return rowNumbersVisible;
}

/** `nulls`：NULL 单元格的显示文本，默认取设置里的值。 */
export function cellText(cell: Cell, nulls: string = nullText): string {
  if (cell === null) return nulls;
  if (typeof cell === "number") return String(cell);
  if (typeof cell === "string") return cell;
  return `<BLOB ${cell.__blob} bytes>`;
}

export function columnKey(namespace: string | null, table: string): string {
  return `${namespace ?? ""}\u0000${table}`;
}

export function categoryKey(namespace: string, kind: TableKind): string {
  return `${namespace}\u0000${kind}`;
}

export function namespaceLabel(namespace: string): string {
  return namespace === "" ? t("默认") : namespace;
}

/**
 * 按导出范围生成后端需要的选项。
 *
 * 抽成纯函数是为了自检能覆盖「仅结构」这一档——把 `includeData` 写错成
 * `true`，界面上看不出任何异常，只会白导出一份几 GB 的数据。
 */
export function dumpInputFor(
  namespace: string | null,
  mode: DumpMode,
): DumpInput {
  return {
    namespace,
    includeStructure: true,
    includeData: mode === "all",
    addDrop: true,
    completeInserts: true,
    extendedInserts: true,
    rowsPerInsert: 250,
    // 脚本里只写表名：同一个导出文件要能导进任意库名的目标库。
    qualifyTables: false,
  };
}

/** 侧边栏显示用的连接错误：去掉驱动层重复的前缀，只留一句话。 */
export function connectionErrorText(message: string): string {
  return message
    .replace(/^连接错误:\s*/, "")
    .replace(/^Connection Failed:\s*/i, "")
    .trim();
}
/** `query_once` 的返回：同步执行一条维护 / 监控查询。 */
export type QueryOnceResult = {
  columns: { name: string; typeName: string | null }[];
  rows: unknown[][];
  affectedRows: number | null;
  truncated: boolean;
  elapsedMs: number;
};

/** 文本文件预览（导入用）。 */
export type TextFilePreview = {
  text: string;
  encoding: string;
  truncated: boolean;
  size: number;
};

/** 对象过滤键：命名空间 + NUL + 对象名。 */
export function objectFilterKey(
  namespace: string | null | undefined,
  name: string,
): string {
  return `${namespace ?? ""}${String.fromCharCode(0)}${name}`;
}
