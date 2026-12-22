import { useCallback, useEffect, useMemo, useRef, useReducer, useState } from "react";
import {
  confirm as confirmDialog,
  open as openDialog,
  save as saveDialog,
} from "./platform/dialog";
import { invoke } from "./platform/core";
import { getVersion, isMacPlatform } from "./platform/app";
import { api } from "./api";
import { quoteIdentifier } from "./sqlGenerator";
import { initialModel, reducer, type Model } from "./state";
import type {
  Cell,
  CellSource,
  ColumnInfo,
  Conn,
  DumpInput,
  DumpMode,
  DumpPhase,
  ExplainOptions,
  NavicatImportResult,
  ObjectKind,
  Profile,
  ProfileInput,
  Routine,
  ResultSet,
  SchemaGraph,
  ServerObject,
  ServerObjectKind,
  Tab,
  TableAlter,
  TableCatalog,
  TableChanges,
  TableModel,
  TableQuery,
} from "./types";
import {
  alterCapabilitiesOf,
  capabilitiesOf,
  cellText,
  columnKey,
  connectionErrorText,
  defaultExplainOptions,
  dumpInputFor,
  namespaceLabel,
  objectFilterKey,
} from "./types";
import { defaultSchemaOf } from "./sqlSchema";
import { PRESET_SNIPPETS, loadUserSnippets, snippetsFor } from "./snippets";
import { appendCondition } from "./filterBy";
import { listFilterHistory, rememberFilter } from "./filterHistory";
import { quoteIdent } from "./grouping";
import { sqlLiteral } from "./importParse";
import { appendHistory, historyEntryFromExecution } from "./history";
import { exportText, toHtml, toInsertSql } from "./format";
import { collectAllRows, releaseResult } from "./resultChunks";
import { isSqlDriver, queryLanguageOf } from "./queryLanguage";
import type { LspForeignKey } from "./languageClient";
import {
  cacheBackendSpans,
  dialectOf,
  spansFromBackend,
  splitStatementsWithOffsets,
  statementAtCursor,
} from "./sqlLint";
import { countSql, expressionSql, isQueryLike, statementTextsOf } from "./sqlRun";
import {
  baseQueryTitle,
  defaultNamespaceOf,
  defaultQueryNamespace,
  namespaceKindLabel,
  queryNamespaceOptionLabel,
  queryNamespaceOptions,
  queryTabContext,
  queryTabTitle,
  switchableNamespaces,
  tabNamespace,
} from "./queryTab";
import { Sidebar } from "./components/Sidebar";
import { ObjectList } from "./components/ObjectList";
import { InfoPane } from "./components/InfoPane";
import {
  MenuBar,
  buildMenuBarMenus,
  toNativeMenus,
  type MenuBarMenu,
} from "./components/MenuBar";
import { setNativeMenu, onNativeMenuAction } from "./platform/menu";
import { Ribbon, type RibbonPanel } from "./components/Ribbon";
import { QueryTabs } from "./components/QueryTabs";
import { SqlEditor, type EditorCommand, type SqlEditorHandle } from "./components/SqlEditor";
import { HistoryPanel } from "./components/HistoryPanel";
import { QueryLibraryPanel } from "./components/QueryLibraryPanel";
import { SchemaCompareDialog } from "./components/SchemaCompareDialog";
import { TransferDialog } from "./components/TransferDialog";
import { UsersPanel, type DbUser, type Grant } from "./components/UsersPanel";
import { TasksPanel } from "./components/TasksPanel";
import { SearchPanel } from "./components/SearchPanel";
import { ParamDialog, type SqlParam } from "./components/ParamDialog";
import { ProfilePanel } from "./components/ProfilePanel";
import { DataSyncDialog } from "./components/DataSyncDialog";
import {
  DEFAULT_ROWS,
  ROW_LIMITS,
  SettingsDialog,
  applySettings,
  loadSettings,
  updateSettings,
  type Settings,
} from "./components/SettingsDialog";
import { dangerousStatements, dangerConfirmMessage } from "./sqlDanger";
import {
  connectionColor,
  connectionTypePolicy,
  isProductionConnection,
} from "./connectionType";
import { OutlinePanel } from "./components/OutlinePanel";
import { GroupPanel } from "./components/GroupPanel";
import type { GroupSource } from "./grouping";
import { SnippetPanel } from "./components/SnippetPanel";
import { AiPanel } from "./components/AiPanel";
import { AiConfirmDialog } from "./components/AiConfirmDialog";
import { ErDiagram } from "./components/ErDiagram";
import { RoutineList } from "./components/RoutineList";
import { ServerObjectList } from "./components/ServerObjectList";
import { ExtensionsDialog } from "./components/ExtensionsDialog";
import { serverObjectLabel } from "./serverObjects";
import { RoutineEditor } from "./components/RoutineEditor";
import { initDebugEvents, useDebugState } from "./debugStore";
import { initAiEvents, loadAiSettings, useAiSettings } from "./aiStore";
import { ValueViewer } from "./components/ValueViewer";
import { ExplainPanel } from "./components/ExplainPanel";
import { ExplainOptionsDialog } from "./components/ExplainOptionsDialog";
import { SessionPanel, type SessionGroup } from "./components/SessionPanel";
import { LocksPanel, type LockGroup } from "./components/LocksPanel";
import { TableDesigner } from "./components/TableDesigner";
import {
  ImportWizard,
  type ImportRequest,
  type ImportTargetTable,
} from "./components/ImportWizard";
import { MaintenanceDialog } from "./components/MaintenanceDialog";
import { CollectionInfoDialog } from "./components/CollectionInfoDialog";
import { HiddenObjectsDialog } from "./components/HiddenObjectsDialog";
import { WelcomePage } from "./components/WelcomePage";
import { ShortcutsDialog } from "./components/ShortcutsDialog";
import {
  InAppConfirmDialog,
  type ConfirmRequest,
} from "./components/InAppConfirmDialog";
import { insertStatements } from "./importSql";
import { FindPanel } from "./components/FindPanel";
import { ResultGrid, type IncomingReference } from "./components/ResultGrid";
import { ObjectInfoPane } from "./components/ObjectInfoPane";
import { MultiExportDialog } from "./components/MultiExportDialog";
import { ExportDialog, type ExportRequest } from "./components/ExportDialog";
import { ValueFilterDialog } from "./components/ValueFilterDialog";
import { ChoiceDialog, type Choice } from "./components/ChoiceDialog";
import { SavePreviewDialog } from "./components/SavePreviewDialog";
import { forgetSqlFile, listRecentSql, rememberSqlFile } from "./recentSql";
import { loadTabs, saveTabs } from "./tabRestore";
import {
  ScriptErrorDialog,
  type ScriptErrorChoice,
} from "./components/ScriptErrorDialog";
import { ConnectionDialog } from "./components/ConnectionDialog";
import { ConnectionExportDialog } from "./components/ConnectionExportDialog";
import { ImportResultDialog } from "./components/ImportResultDialog";
import { PassphraseDialog } from "./components/PassphraseDialog";
import { ErrorDialog } from "./components/ErrorDialog";
import {
  appendError,
  connectionErrorEntry,
  errorDialogTitle,
  type ErrorEntry,
} from "./errorQueue";
import { SshPrompt } from "./components/SshPrompt";
import { DdlDialog } from "./components/DdlDialog";
import { SqlGeneratorDialog } from "./components/SqlGeneratorDialog";
import { SqlPreviewDialog } from "./components/SqlPreviewDialog";
import type { ReferenceTable } from "./components/StructurePages";
import {
  dropTableSql,
  renameTableSql,
  type GenerateTable,
} from "./sqlGenerator";
import {
  PromptDialog,
  type PromptField,
} from "./components/PromptDialog";
import { DumpProgressDialog } from "./components/DumpProgressDialog";
import { ScriptProgressDialog } from "./components/ScriptProgressDialog";
import {
  scriptDoneMessage,
  type ScriptFailureInfo,
  type ScriptProgressState,
} from "./scriptImport";
import { ContextMenu, type MenuItem } from "./components/ContextMenu";
import { isTextField, runTextFieldCommand, textFieldMenuItems } from "./textMenu";
import { inputEditCommand } from "./editKeys";
import { redoDepth, undoDepth } from "@codemirror/commands";
import { Icon } from "./components/Icon";
import { useMediaQuery, useResizableWidth } from "./useResizable";
import { t } from "./i18n";

const PAGE_SIZES = [100, 500, 1000, 5000];
const DEFAULT_PAGE_SIZE = 1000;

/**
 * 一次结构刷新最多转多久。
 *
 * 正常刷新是毫秒级；转这么久还没结果，基本可以断定会话线程正卡在
 * 某条语句上（典型是 DDL 在等元数据锁），再转下去也不会有结果。
 */
const SCHEMA_LOAD_TIMEOUT_MS = 20_000;

/**
 * 事件轮询间隔。
 *
 * 有查询在跑时收得勤一点，进度条和结果才跟手；空闲时降频——
 * 空闲状态下 80ms 一次就是每秒 12 次 IPC 往返，纯属白烧主线程。
 */
const BUSY_POLL_MS = 80;
const IDLE_POLL_MS = 400;

/** 一次待填写的输入对话框请求。 */
type PromptRequest = {
  title: string;
  description?: string;
  fields: PromptField[];
  confirmLabel?: string;
  danger?: boolean;
  /** 返回错误信息字符串表示校验/执行失败，返回 null 表示成功。 */
  onSubmit: (values: Record<string, string>) => Promise<string | null> | string | null;
};

/** 编辑器最小可见高度：低于此值时优先保住结果区。 */
const MIN_EDITOR_HEIGHT = 120;
/** 「取全部」的上限：再多就会把内存与结果存储一起压垮。 */
const MAX_FETCH_ROWS = 200_000;
/** 除编辑器外其余外壳（菜单/命令栏/标签/工具栏/分页/状态栏）的垂直占位。 */
const SHELL_HEIGHT = 260;

function currentResultOf(model: Model): ResultSet | null {
  const tab = model.tabs.find((item) => item.id === model.activeTab);
  if (!tab) return null;
  if (tab.kind === "table") {
    // 表数据页的两条语句（取页 + 数总数）哪个先到先显示哪个：
    // 大表上 COUNT(*) 可能比取页慢得多，等它会让界面一直空着。
    return tab.results[0] ?? tab.results[1] ?? null;
  }
  return tab.results[tab.activeResult] ?? null;
}

/** 单元格的 SQL 字面量：数字不加引号，其余按字符串转义。 */
function cellLiteral(cell: Cell): string {
  if (cell === null) return "NULL";
  if (typeof cell === "number") return String(cell);
  if (typeof cell === "object") return sqlLiteral(cell.preview, null);
  return sqlLiteral(cell, null);
}

/**
 * 由外键（或被引用）的列与若干行的取值生成跳转条件。
 *
 * 一行用 `=`，多行用 `IN`；复合外键逐列 AND。行里的 NULL 单独用
 * `IS NULL` 表达——`IN` 匹配不到 NULL。
 */
function fkCondition(
  columns: string[],
  rows: Cell[][],
  driver: string,
): string {
  return columns
    .map((name, index) => {
      const values = rows.map((row) => row[index] ?? null);
      const nonNull = values.filter(
        (value): value is Exclude<Cell, null> => value !== null,
      );
      const hasNull = nonNull.length !== values.length;
      const quoted = quoteIdent(name, driver);
      if (nonNull.length === 0) return `${quoted} IS NULL`;
      const matches =
        nonNull.length === 1
          ? `${quoted} = ${cellLiteral(nonNull[0])}`
          : `${quoted} IN (${nonNull.map(cellLiteral).join(", ")})`;
      return hasNull ? `(${matches} OR ${quoted} IS NULL)` : matches;
    })
    .join(" AND ");
}

/** 一次执行的临时状态：结果事件累加行数，queryDone 时写入历史。 */
type PendingHistoryRun = {
  connName: string;
  driver: string;
  sql: string;
  rows: number;
  error?: string;
};

export default function App() {
  const [model, dispatch] = useReducer(reducer, initialModel);
  const [dialog, setDialog] = useState<{ initial: Profile | null } | null>(null);
  const [ddl, setDdl] = useState<{
    table: string;
    ddl: string;
    connId: string;
    driver: string;
    namespace: string | null;
  } | null>(null);
  /** 右键「生成 SQL」的对话框。 */
  const [generator, setGenerator] = useState<{
    connId: string;
    table: GenerateTable;
    driver: string;
    namespace: string | null;
  } | null>(null);
  /** 删除 / 重命名前的 SQL 预览。 */
  const [sqlPreview, setSqlPreview] = useState<{
    title: string;
    sql: string;
    warning?: string | null;
    details?: { title: string; items: string[] } | null;
    confirmLabel: string;
    busy?: boolean;
    onConfirm: () => void | Promise<void>;
  } | null>(null);
  /** 导出对话框预选的格式；为 null 表示对话框关闭。 */
  const [exportFormat, setExportFormat] = useState<
    ExportRequest["format"] | null
  >(null);
  /** 三个以上选项的确认框（提交 / 回滚 / 取消这类）。 */
  const [choicePrompt, setChoicePrompt] = useState<{
    title: string;
    message: string;
    choices: Choice[];
    resolve: (id: string) => void;
  } | null>(null);
  /** 弹出确认框并等待用户选择，返回所选项的 id。 */
  const choose = useCallback(
    (title: string, message: string, choices: Choice[]): Promise<string> =>
      new Promise((resolve) => setChoicePrompt({ title, message, choices, resolve })),
    [],
  );
  const answerChoice = useCallback(
    (id: string) => {
      const prompt = choicePrompt;
      setChoicePrompt(null);
      prompt?.resolve(id);
    },
    [choicePrompt],
  );
  /** 一个待填写的输入对话框（重命名表 / 新建数据库 / 重命名数据库）。 */
  const [prompt, setPrompt] = useState<PromptRequest | null>(null);
  /**
   * 导出进度弹窗状态。
   *
   * `done` 为 null 表示还在导出，此时弹窗不可关闭——否则用户关掉后
   * 后台还在写文件，会以为导出失败了。
   */
  const [dumpProgress, setDumpProgress] = useState<{
    connId: string;
    path: string;
    source: string;
    tablesDone: number;
    tablesTotal: number;
    rowsDone: number;
    current: string;
    phase: DumpPhase;
    /** 开始导出的时刻，弹窗用它算已用时间和预计剩余。 */
    startedAt: number;
    done: { ok: boolean; message: string } | null;
  } | null>(null);
  const [importResult, setImportResult] = useState<NavicatImportResult | null>(
    null,
  );
  /** 导入结果对话框的标题；`undefined` 时沿用默认的 Navicat 标题。 */
  const [importResultTitle, setImportResultTitle] = useState<string | undefined>(
    undefined,
  );
  /** 导出连接对话框：`null` 关闭；`initialSelected` 为预选的连接 id。 */
  const [exportConnections, setExportConnections] = useState<{
    initialSelected: string[];
  } | null>(null);
  /** 导入 .tconn 需要口令时的待处理文件。 */
  const [passphraseRequest, setPassphraseRequest] = useState<{
    path: string;
  } | null>(null);
  /**
   * 错误弹窗的队列，屏幕上只显示第一条，关掉再显示下一条。
   *
   * `tab.error` 仍然是错误的唯一真相（AI 面板的「修复」要读它），
   * 这个 state 只决定弹窗里显示哪段文本。连接失败也走这里：
   * 侧边栏里不再贴报错，原因统一弹窗给全。
   */
  const [errorQueue, setErrorQueue] = useState<ErrorEntry[]>([]);
  const pushError = useCallback(
    (entry: ErrorEntry) => setErrorQueue((queue) => appendError(queue, entry)),
    [],
  );
  /**
   * 「运行 SQL 文件」的进度弹窗。
   *
   * 脚本由后端直接读盘执行，前端只持有进度快照——大文件不进 webview。
   * `done` 为 null 表示还在跑。
   */
  const [scriptProgress, setScriptProgress] =
    useState<ScriptProgressState | null>(null);
  /** 结束态与运行态分开：运行中 `done` 恒为 null。 */
  const [scriptDone, setScriptDone] = useState<{
    ok: boolean;
    message: string;
  } | null>(null);
  const [menu, setMenu] = useState<{ x: number; y: number; items: MenuItem[] } | null>(
    null,
  );
  const [maxRows, setMaxRows] = useState<number>(DEFAULT_ROWS);
  /** 全局设置快照。危险语句确认、双击动作等处要同步读取，所以同时留一份 ref。 */
  const [appSettings, setAppSettings] = useState<Settings | null>(null);
  const appSettingsRef = useRef<Settings | null>(null);
  /** 应用内确认（支持「不再提示」）。 */
  const [demoBusy, setDemoBusy] = useState(false);
  const [shortcutsOpen, setShortcutsOpen] = useState(false);
  const [confirmState, setConfirmState] = useState<{
    request: ConfirmRequest;
    resolve: (confirmed: boolean) => void;
  } | null>(null);

  const askConfirm = useCallback(
    (request: ConfirmRequest): Promise<boolean> =>
      new Promise((resolve) => {
        const dismissed =
          appSettingsRef.current?.behavior.dismissedConfirmations ?? [];
        if (!request.locked && dismissed.includes(request.id)) {
          resolve(true);
          return;
        }
        setConfirmState({ request, resolve });
      }),
    [],
  );

  /** 记住「不再提示」并清掉本次对话框。 */
  const resolveConfirm = useCallback(
    (confirmed: boolean, dontAskAgain: boolean) => {
      const pending = confirmState;
      if (!pending) return;
      if (confirmed && dontAskAgain) {
        const settings = appSettingsRef.current;
        if (settings) {
          const next: Settings = {
            ...settings,
            behavior: {
              ...settings.behavior,
              dismissedConfirmations: Array.from(
                new Set([
                  ...settings.behavior.dismissedConfirmations,
                  pending.request.id,
                ]),
              ),
            },
          };
          appSettingsRef.current = next;
          setAppSettings(next);
          void updateSettings(next).catch(() => {});
        }
      }
      pending.resolve(confirmed);
      setConfirmState(null);
    },
    [confirmState],
  );
  const [editorHeight, setEditorHeight] = useState<number>(() => {
    const saved = Number(localStorage.getItem("tessera.editorHeight"));
    return Number.isFinite(saved) && saved >= MIN_EDITOR_HEIGHT ? saved : 300;
  });
  /** ER 图标签页的刷新计数：变化时组件重新挂载并重新读取整库结构。 */
  const [erRefresh, setErRefresh] = useState(0);
  const [routinesRefresh, setRoutinesRefresh] = useState(0);
  const [serverObjectsRefresh, setServerObjectsRefresh] = useState(0);
  /** 管理扩展对话框（PostgreSQL）。 */
  const [extensionsDialog, setExtensionsDialog] = useState<{
    conn: Conn;
  } | null>(null);
  const [pageDraft, setPageDraft] = useState("1");
  const [dirtyTabs, setDirtyTabs] = useState<Set<number>>(() => new Set());
  const [showInfo, setShowInfo] = useState(true);
  const [userSnippets, setUserSnippets] = useState(() => loadUserSnippets());
  /** 编辑器的大文档预算；后端启动时按物理内存算出（默认 5%）。 */
  const [editorCharBudget, setEditorCharBudget] = useState<number | undefined>(
    undefined,
  );
  /** 右侧辅助面板：历史 / 片段 / 大纲 / 分组统计。 */
  const aiSettings = useAiSettings();
  const [sidePanel, setSidePanel] = useState<
    | "history"
    | "snippets"
    | "outline"
    | "group"
    | "library"
    | "users"
    | "tasks"
    | "search"
    | "profile"
    | null
  >(null);
  /** AI 助手是主窗口右侧的全局面板，不占用编辑器旁边的辅助面板位置。 */
  const [aiOpen, setAiOpen] = useState(false);
  /**
   * 查询页打开分组面板时，记下光标所在的那条语句。
   * 编辑器的文档不是 React 状态，只能在打开面板的那一刻取一次。
   */
  const [groupStatement, setGroupStatement] = useState<string | null>(null);
  /** 全局设置对话框。 */
  const [settingsOpen, setSettingsOpen] = useState(false);
  /** 打开设置时落在哪一页（「AI 设置」入口直接跳到 AI 页）。 */
  const [settingsTab, setSettingsTab] = useState<
    "editor" | "results" | "query" | "appearance" | "behavior" | "ai" | undefined
  >(undefined);
  /** 表设计器的完整结构模型（索引/外键/检查页要用）。 */
  /** 表设计器的完整结构模型，按「连接:库:表」索引。
   *  不能只存一个：同时打开两个表的设计器会串数据。 */
  const [designerModels, setDesignerModels] = useState<Record<string, TableModel>>({});
  /** 结构对比对话框。 */
  const [compareOpen, setCompareOpen] = useState(false);
  /** 数据传输对话框。 */
  const [transferOpen, setTransferOpen] = useState(false);
  /** 数据同步对话框。 */
  const [syncOpen, setSyncOpen] = useState(false);
  /** 用户与授权列表（由事件回传）。 */
  const [dbUsers, setDbUsers] = useState<DbUser[]>([]);
  const [dbGrants, setDbGrants] = useState<Grant[]>([]);
  /** 待绑定的参数：有占位符时先弹对话框再执行。 */
  const [pendingParams, setPendingParams] = useState<{
    tabId: number;
    connId: string;
    sql: string;
    params: SqlParam[];
  } | null>(null);
  /** 焦点模式：编辑器占满主区，隐藏结果区与侧栏。 */
  const [focusMode, setFocusMode] = useState(false);
  /**
   * 会话面板（全局）。
   *
   * 它不属于某个查询标签页：会话是**服务端**的状态，要能一次看所有连接。
   * 所以独立于 `sidePanel`，挂在主区右侧，而不是编辑器旁边。
   */
  const [sessionsOpen, setSessionsOpen] = useState(false);
  /** 锁等待面板（全局，目前只有 PostgreSQL 有数据）。 */
  const [locksOpen, setLocksOpen] = useState(false);

  /** 面板宽度可拖拽并记忆；窄窗口下由 useResizableWidth 自动收敛。 */
  const sidebar = useResizableWidth("tessera.sidebarWidth", 272, 180, 460, "right");
  const info = useResizableWidth("tessera.infoWidth", 232, 170, 400, "left");
  const sidePanelWidth = useResizableWidth(
    "tessera.sidePanelWidth",
    300,
    220,
    560,
    "left",
  );
  // AI 面板在主窗口最右侧，默认比辅助面板宽；上限按常见 1080p 屏幕留出主区。
  const aiWidth = useResizableWidth("tessera.aiWidth", 480, 360, 760, "left");
  /** 窄窗口：连接信息栏自动让位给主编辑区。 */
  const narrow = useMediaQuery("(max-width: 1180px)");
  /** 更窄：辅助面板改为覆盖式，不再挤压编辑器。 */
  const compact = useMediaQuery("(max-width: 980px)");
  const editorRef = useRef<SqlEditorHandle>(null);
  /** 最新菜单模型：macOS 原生菜单点击回传 id 时在这里找回 onClick。 */
  const menuModelRef = useRef<MenuBarMenu[]>([]);
  const isMac = isMacPlatform();
  /**
   * 每次执行在历史里的临时状态，按连接排队。
   *
   * 一条连接上的执行是串行的，`queryDone` 也按顺序到达，所以先进先出
   * 就能把事件对回发起它的那条 SQL。表格页、刷新等内部查询没有登记，
   * 不会写进查询历史。
   */
  const pendingHistoryRef = useRef<Map<string, PendingHistoryRun[]>>(new Map());
  /** 网格里当前选中的行；导出对话框的「仅选中的行」用它。 */
  const gridSelectionRef = useRef<number[]>([]);
  /** 「取更多行」时每条标签页最近一次用的行数上限。 */
  const moreRowsRef = useRef<Map<number, number>>(new Map());
  /** 外键跳转的返回路径：目标标签页 → 来源标签页。 */
  const fkBackRef = useRef<Map<number, number>>(new Map());
  /** 整库外键关系的缓存（反向引用要用），按「连接 + 库」存。 */
  const schemaGraphRef = useRef<Map<string, SchemaGraph>>(new Map());
  /** 当前表被哪些外键引用。 */
  const [incomingRefs, setIncomingRefs] = useState<IncomingReference[]>([]);
  /** 结果工具栏的「统计」面板是否展开。 */
  const [statsOpen, setStatsOpen] = useState(false);
  /** 表数据页右侧的对象信息窗格（常规 / DDL / 使用 / 被使用）。 */
  const [infoOpen, setInfoOpen] = useState(false);
  /** 取值选择器要看的列下标；null 表示关闭。 */
  const [valueFilter, setValueFilter] = useState<number | null>(null);
  /** 脚本出错、等待用户选择处理方式。 */
  const [scriptError, setScriptError] = useState<{
    connId: string;
    index: number;
    message: string;
    hasMore: boolean;
  } | null>(null);
  /** 值查看器（双击 BLOB / 只读单元格打开）。 */
  const [valueView, setValueView] = useState<{
    column: string;
    typeName: string | null;
    value: Cell;
    source: CellSource | null;
  } | null>(null);
  /** 执行计划面板。 */
  const [explain, setExplain] = useState<{
    driver: string;
    raw: string;
    connId: string;
    namespace: string | null;
  } | null>(null);
  /** 执行计划选项（PostgreSQL；记住上次选择）。 */
  const [explainOptions, setExplainOptions] = useState<ExplainOptions>(
    defaultExplainOptions,
  );
  /** 选项对话框打开时暂存的目标，确认后再执行。 */
  const [explainDialog, setExplainDialog] = useState<{
    connId: string;
    sql: string;
    namespace: string | null;
    inTx: boolean;
  } | null>(null);
  const [importer, setImporter] = useState<{
    conn: Conn;
    namespace: string | null;
    table?: string;
    graph: SchemaGraph | null;
  } | null>(null);
  /** 多表导出对话框：当前连接与库/模式。 */
  const [multiExport, setMultiExport] = useState<{
    conn: Conn;
    namespace: string | null;
  } | null>(null);
  /** 正在等待执行计划结果的连接 → 该计划所属的库（用于双击节点打开表）。 */
  const explainPendingRef = useRef<Map<string, string | null>>(new Map());
  /** 查找替换面板开关。 */
  const [findOpen, setFindOpen] = useState(false);
  const [sshPrompt, setSshPrompt] = useState<{
    profile: Profile;
    needPassword: boolean;
    needPassphrase: boolean;
  } | null>(null);

  const modelRef = useRef(model);
  modelRef.current = model;
  const maxRowsRef = useRef(maxRows);
  maxRowsRef.current = maxRows;
  /**
   * 当前标签页对应的连接。
   *
   * `activeConn` 是渲染期算出来的，回调里读它可能拿到旧值（依赖数组里放不下
   * 整个 conns），所以导出/导入这类「点一下才用一次」的动作走 ref。
   */
  const activeConnRef = useRef<Conn | null>(null);
  /**
   * 左侧连接树里正在选中的节点。
   *
   * 新建查询（Ctrl+Q / 工具栏）要落在「用户眼前这个库」上，
   * 而不是连接默认库或下拉列表第一项。`namespace` 为 `undefined`
   * 表示选中的是连接节点本身（此时按最近操作过的库走默认逻辑）。
   */
  const sidebarSelectionRef = useRef<{
    connId: string;
    namespace?: string | null;
  } | null>(null);
  const nextTabId = useRef(1);
  const applyingRef = useRef<Map<string, number>>(new Map());
  const keyTabRef = useRef<Map<string, number>>(new Map());
  const dirtyTabsRef = useRef(dirtyTabs);
  dirtyTabsRef.current = dirtyTabs;
  /** 刚保存成功、正在关闭的标签页：不再弹「未保存」。 */
  const savedTabsRef = useRef<Set<number>>(new Set());
  const fetchTablePageRef = useRef<(tab: Tab, page: number, size: number) => void>(
    () => {},
  );
  /** 正在请求的结构目录 key（connId\0namespace），防止重复请求。 */
  const catalogRequests = useRef<Set<string>>(new Set());
  const catalogWarnings = useRef<Set<string>>(new Set());
  /**
   * 正在等删除结果的连接。
   *
   * 删除命令只是把活排进会话队列，成功与否由 `objectsDropped` 事件带回。
   * 存一个 resolve 让发起删除的那次调用能等到真实结论，
   * 而不是 `invoke` 一返回就当删好了。
   */
  const dropPendingRef = useRef<
    Map<
      string,
      (result: {
        dropped: string[];
        failed: { name: string; message: string }[];
      }) => void
    >
  >(new Map());
  /**
   * 结构刷新的看门狗：`connId\0namespace` → 定时器。
   *
   * 「加载中」标记只有等到 `schema` 事件才会清掉，可命令是排在会话线程里
   * 执行的：只要前面有一条语句卡住（典型的是 `DROP TABLE` 在等元数据锁），
   * 刷新命令就永远轮不到，转圈也就永远停不下来。
   * 给每次刷新上个时限，超时就如实说「没等到结果」，别无声地转下去。
   */
  const schemaLoadTimers = useRef<Map<string, number>>(new Map());
  /**
   * 本次导入已收到的失败明细。
   *
   * 放在 ref 里而不是只放 state：`scriptDone` 事件要用它拼摘要，
   * 而在 setState 的更新函数里读 state 拿不到最新值。
   */
  const scriptFailuresRef = useRef<ScriptFailureInfo[]>([]);

  const toast = useCallback(
    (message: string) => dispatch({ type: "toast", message }),
    [],
  );

  /** 结束一次结构刷新：清 loading 标记并撤销看门狗。 */
  const endSchemaLoad = useCallback((connId: string, key: string) => {
    const timerKey = `${connId}\u0000${key}`;
    const timer = schemaLoadTimers.current.get(timerKey);
    if (timer !== undefined) {
      window.clearTimeout(timer);
      schemaLoadTimers.current.delete(timerKey);
    }
    dispatch({ type: "loading", connId, key, value: false });
  }, []);

  /** 开始一次结构刷新：置 loading 并上看门狗。 */
  const beginSchemaLoad = useCallback(
    (connId: string, key: string) => {
      const timerKey = `${connId}\u0000${key}`;
      const existing = schemaLoadTimers.current.get(timerKey);
      if (existing !== undefined) window.clearTimeout(existing);
      dispatch({ type: "loading", connId, key, value: true });
      const timer = window.setTimeout(() => {
        schemaLoadTimers.current.delete(timerKey);
        dispatch({ type: "loading", connId, key, value: false });
        toast(t("刷新超时：会话正忙或连接已断开，稍后再试"));
      }, SCHEMA_LOAD_TIMEOUT_MS);
      schemaLoadTimers.current.set(timerKey, timer);
    },
    [toast],
  );

  /**
   * 刷新所有已连接连接的会话列表。
   *
   * 会话面板是全局的，所以不能只刷当前标签页那条连接。
   */
  const refreshSessions = useCallback(() => {
    const connected = Object.values(modelRef.current.conns).filter(
      (conn) => conn.status === "connected",
    );
    if (connected.length === 0) {
      toast(t("没有已连接的连接"));
      return;
    }
    for (const conn of connected) {
      void api.sessions(conn.id).catch(() => {});
    }
  }, [toast]);

  /** 刷新所有已连接连接的锁等待关系（不支持锁面板的驱动会返回空列表）。 */
  const refreshLocks = useCallback(() => {
    const connected = Object.values(modelRef.current.conns).filter(
      (conn) => conn.status === "connected",
    );
    if (connected.length === 0) {
      toast(t("没有已连接的连接"));
      return;
    }
    const supports = new Set(
      modelRef.current.drivers
        .filter((driver) => driver.supportsLocks)
        .map((driver) => driver.name),
    );
    for (const conn of connected) {
      if (!supports.has(conn.driver)) continue;
      void api.locks(conn.id).catch(() => {});
    }
  }, [toast]);

  const markDirty = useCallback((tabId: number, dirty: boolean) => {
    setDirtyTabs((previous) => {
      const has = previous.has(tabId);
      if (has === dirty) return previous;
      const next = new Set(previous);
      if (dirty) next.add(tabId);
      else next.delete(tabId);
      return next;
    });
  }, []);

  /** 切换/关闭/刷新会让网格卸载，先确认是否放弃未保存的编辑。 */
  const guardDirty = useCallback(async (): Promise<boolean> => {
    const activeId = modelRef.current.activeTab;
    if (
      activeId === null ||
      !dirtyTabsRef.current.has(activeId) ||
      savedTabsRef.current.has(activeId)
    ) {
      return true;
    }
    const ok = await confirmDialog(t("当前表有未保存的更改，放弃这些更改吗？"), {
      title: t("未保存的更改"),
      kind: "warning",
      okLabel: t("放弃更改"),
      cancelLabel: t("继续编辑"),
    });
    if (ok) markDirty(activeId, false);
    return ok;
  }, [markDirty]);

  const switchDatabase = useCallback(
    async (conn: Conn, database: string) => {
      if (!(await guardDirty())) return;
      try {
        await api.useDatabase(conn.id, database);
      } catch (error) {
        toast(String(error));
      }
    },
    [guardDirty, toast],
  );

  /**
   * 切换**当前查询标签页**的目标库。
   *
   * 只改这个窗口，不动连接树，
   * 也不影响其他已打开的查询窗口。切换后重新拉一次该库的结构目录，
   * 让补全立即跟上。
   */
  const switchQueryNamespace = useCallback(
    (tab: Tab, namespace: string) => {
      const current = modelRef.current;
      const conn = current.conns[tab.connId];
      if (!conn) return;
      const target = namespace === "" ? null : namespace;
      dispatch({ type: "setQueryNamespace", tabId: tab.id, namespace: target });
      // 在查询窗口里切库也算「最近操作过这个库」，新建查询时沿用。
      if (target !== null) {
        dispatch({
          type: "selectNamespace",
          connId: conn.id,
          namespace: target,
        });
      }
      const database =
        current.profiles.find((item) => item.id === conn.profileId)?.database ?? "";
      dispatch({
        type: "renameTab",
        tabId: tab.id,
        title: queryTabTitle(
          baseQueryTitle(tab.title),
          conn,
          target ?? defaultNamespaceOf(conn, database),
        ),
      });
      if (!isSqlDriver(conn.driver)) return;
      const key = target ?? "";
      if (conn.catalog[key]) return;
      const requestKey = `${conn.id}\u0000${key}`;
      if (catalogRequests.current.has(requestKey)) return;
      catalogRequests.current.add(requestKey);
      void api.catalog(conn.id, target).catch((error) => {
        catalogRequests.current.delete(requestKey);
        toast(t("加载字段补全失败：{0}", { 0: String(error) }));
      });
    },
    [toast],
  );

  useEffect(() => {
    void (async () => {
      try {
        const [drivers, profiles] = await Promise.all([
          api.listDrivers(),
          api.listProfiles(),
        ]);
        dispatch({ type: "init", drivers, profiles });
        // 大文档预算按物理内存算，取不到就沿用编辑器的兜底值。
        void api
          .memoryBudget()
          .then((budget) => setEditorCharBudget(budget.editorCharBudget))
          .catch(() => {});
      } catch (error) {
        toast(t("初始化失败：{0}", { 0: String(error) }));
      }
    })();
  }, [toast]);

  // AI 对话事件在应用级订阅：面板关掉时对话也在继续，确认框照样能弹出。
  useEffect(() => initAiEvents(), []);
  useEffect(() => initDebugEvents(), []);
  const debugState = useDebugState();
  const debugging =
    debugState.status === "starting" ||
    debugState.status === "running" ||
    debugState.status === "stopped";

  useEffect(() => {
    if (!model.toast) return;
    const timer = window.setTimeout(
      () => dispatch({ type: "toast", message: null }),
      3200,
    );
    return () => window.clearTimeout(timer);
  }, [model.toast]);

  // 行数上限属于全局设置（设置 → 结果集），查询工具栏不再放下拉：
  // 查询页自己写 LIMIT 更直接，工具栏只留执行相关的按钮。
  // 上限本身仍然生效，避免误跑 SELECT * 把整张表拉回界面。

  // 统一轮询所有活动会话，避免为每条连接创建线程。
  //
  // 频率自适应：有查询在跑时用 80ms（进度要跟手），空闲时退到 400ms。
  // 空闲时 80ms 一次就是每秒 12 次 IPC，每次都要过一遍 daemon 的命令
  // 分发与 JSON 序列化，白白占着主线程。
  useEffect(() => {
    const inflight = new Set<string>();
    let stopped = false;
    let timer = 0;
    const poll = async () => {
      for (const conn of Object.values(modelRef.current.conns)) {
        // 重连中也必须继续收事件，否则「重连成功」永远到不了前端。
        if (
          conn.status !== "connected" &&
          conn.status !== "connecting" &&
          conn.status !== "reconnecting"
        ) {
          continue;
        }
        if (inflight.has(conn.id)) continue;
        inflight.add(conn.id);
        try {
          const events = await api.pollEvents(conn.id);
          if (events.length) {
            dispatch({ type: "events", connId: conn.id, events });
            for (const event of events) {
              // 查询历史：行数来自结果事件，影响行数和真实耗时来自 queryDone。
              const historyQueue = pendingHistoryRef.current.get(conn.id);
              const pendingRun = historyQueue?.[0];
              if (pendingRun) {
                if (event.type === "result") {
                  pendingRun.rows += event.result.rows.length;
                } else if (event.type === "resultReady") {
                  pendingRun.rows += event.rowCount;
                } else if (event.type === "queryFailed") {
                  if (pendingRun.error === undefined) {
                    pendingRun.error = event.cancelled ? t("已停止") : event.message;
                  }
                } else if (event.type === "queryDone") {
                  appendHistory(
                    historyEntryFromExecution(
                      {
                        connName: pendingRun.connName,
                        driver: pendingRun.driver,
                        sql: pendingRun.sql,
                      },
                      {
                        rows: pendingRun.rows,
                        affected: event.affected,
                        elapsedMs: event.elapsedMs,
                        error: pendingRun.error,
                      },
                    ),
                  );
                  historyQueue.shift();
                  if (historyQueue.length === 0) {
                    pendingHistoryRef.current.delete(conn.id);
                  }
                } else if (
                  event.type === "closed" ||
                  event.type === "reconnectFailed"
                ) {
                  // 这条连接上未完成的执行不会再有 queryDone：丢弃，
                  // 免得下一条执行的结果记到它头上。
                  pendingHistoryRef.current.delete(conn.id);
                }
              }
              if (event.type === "scriptError") {
                // 脚本停下来等用户决定：停止 / 重试 / 跳过 / 之后全部忽略。
                setScriptError({
                  connId: conn.id,
                  index: event.index,
                  message: event.message,
                  hasMore: event.hasMore,
                });
              }
              if (event.type === "users") {
                setDbUsers(event.users);
              }
              if (event.type === "grants") {
                setDbGrants(event.grants);
              }
              if (event.type === "ddl") {
                const current = modelRef.current;
                const tab = current.tabs.find(
                  (item) => item.id === current.activeTab,
                );
                setDdl({
                  table: event.table,
                  ddl: event.ddl,
                  connId: conn.id,
                  driver: conn.driver,
                  namespace: tab?.namespace ?? null,
                });
              }
              if (event.type === "dumpProgress") {
                // 只更新当前正在导出的那个弹窗。
                setDumpProgress((previous) =>
                  previous && previous.connId === conn.id
                    ? {
                        ...previous,
                        tablesDone: event.tablesDone,
                        tablesTotal: event.tablesTotal,
                        rowsDone: event.rowsDone,
                        current: event.current,
                        phase: event.phase,
                      }
                    : previous,
                );
              }
              if (event.type === "dumpDone") {
                // 脚本已由会话线程直接写盘（整份经前端搬运会把大库导崩），
                // 这里只收尾：弹窗进入完成态，截断的表要明说。
                // 仅结构导出没有行，别写成「0 行」让人以为漏了数据。
                const base =
                  event.rows > 0
                    ? t("已导出 {0} 个对象 / {1} 行", { 0: event.tables, 1: event.rows.toLocaleString() })
                    : t("已导出 {0} 个对象（仅结构）", { 0: event.tables });
                const message =
                  event.truncatedTables.length > 0
                    ? `${base}。${t("注意：{0} 超过单表 100 万行上限，只导出了前 100 万行", { 0: event.truncatedTables.join("、") })}`
                    : base;
                setDumpProgress((previous) =>
                  previous && previous.connId === conn.id
                    ? {
                        ...previous,
                        phase: "finishing",
                        tablesDone: event.tables,
                        tablesTotal: event.tables,
                        rowsDone: event.rows,
                        done: { ok: true, message },
                      }
                    : previous,
                );
              }
              if (event.type === "dumpFailed") {
                setDumpProgress((previous) =>
                  previous && previous.connId === conn.id
                    ? {
                        ...previous,
                        done: { ok: false, message: t("导出失败：{0}", { 0: event.message }) },
                      }
                    : previous,
                );
              }
              if (event.type === "scriptProgress") {
                // 只推进发起这次导入的那个弹窗。
                setScriptProgress((previous) =>
                  previous && previous.connId === conn.id
                    ? {
                        ...previous,
                        statementsDone: event.statementsDone,
                        bytesDone: event.bytesDone,
                        bytesTotal: event.bytesTotal,
                        line: event.line,
                        failed: event.failed,
                      }
                    : previous,
                );
              }
              if (event.type === "scriptFailure") {
                // 失败明细同时进 state（渲染列表）和 ref（结束事件里算摘要）。
                scriptFailuresRef.current.push({
                  line: event.line,
                  preview: event.preview,
                  message: event.message,
                });
                setScriptProgress((previous) =>
                  previous && previous.connId === conn.id
                    ? { ...previous, failures: [...scriptFailuresRef.current] }
                    : previous,
                );
              }
              if (event.type === "scriptDone") {
                setScriptDone(
                  scriptDoneMessage(
                    event,
                    scriptFailuresRef.current.map((failure) => failure.message),
                  ),
                );
                // 脚本可能建表/删表，刷新一下连接树。
                void api.schema(conn.id, null).catch(() => {});
                void api.namespaces(conn.id).catch(() => {});
              }
              if (event.type === "scriptFailed") {
                setScriptDone({ ok: false, message: t("导入失败：{0}", { 0: event.message }) });
              }
              if (event.type === "schemaChanged") {
                // 建库/删库/改名后连接树的库列表会变；表级变化由调用方
                // 主动刷新，这里只兜住「库里对象数变了」的情况。
                if (
                  event.action === "createNamespace" ||
                  event.action === "dropNamespace" ||
                  event.action === "renameNamespace"
                ) {
                  void api.namespaces(conn.id).catch(() => {});
                  void api.schema(conn.id, null).catch(() => {});
                }
              }
              if (event.type === "schemaChangeFailed") {
                toast(t("操作失败：{0}", { 0: event.message }));
              }
              if (event.type === "objectsDropped") {
                // 删除命令的真实结论到了：唤醒等结果的那次调用。
                const resolve = dropPendingRef.current.get(conn.id);
                dropPendingRef.current.delete(conn.id);
                resolve?.({
                  dropped: event.dropped,
                  failed: event.failed,
                });
              }
              if (event.type === "reconnected") {
                // 未提交的事务随旧连接一起没了，这种损失必须说清楚，
                // 不能只提示一句“连接已恢复”。
                toast(
                  event.lostTransaction
                    ? t("连接已恢复，但断线前的未提交事务已丢失")
                    : t("连接已恢复"),
                );
              }
              if (event.type === "bootstrapWarning") {
                toast(event.message);
              }
              if (event.type === "connectFailed") {
                // 失败原因弹窗给全；几条连接一起失败时合并进同一个弹窗。
                pushError(
                  connectionErrorEntry(
                    "connect",
                    conn.name,
                    connectionErrorText(event.message),
                  ),
                );
              }
              if (event.type === "reconnectFailed") {
                // 重试到上限、这条连接已经断了。只用弹窗报一次。
                pushError(
                  connectionErrorEntry(
                    "reconnect",
                    conn.name,
                    connectionErrorText(event.message),
                  ),
                );
              }
              if (event.type === "catalog") {
                const key = `${conn.id}\u0000${event.namespace ?? ""}`;
                catalogRequests.current.delete(key);
                if (event.truncated && !catalogWarnings.current.has(key)) {
                  catalogWarnings.current.add(key);
                  toast(t("表数量超过 400，字段补全只加载了前 400 张表"));
                }
              }
              if (event.type === "schema") {
                // 刷新有了结果，撤掉看门狗；否则它会晚一步再报一次超时。
                endSchemaLoad(conn.id, event.namespace ?? "");
              }
              if (
                event.type === "result" &&
                explainPendingRef.current.has(conn.id) &&
                // `BEGIN` / `ROLLBACK` 这类包装语句没有结果列，不能当成计划；
                // 等真正的 EXPLAIN 结果到达再接管。
                event.result.columns.length > 0
              ) {
                // 执行计划结果：取第一行第一列（JSON 或文本）交给面板渲染。
                const namespace = explainPendingRef.current.get(conn.id) ?? null;
                explainPendingRef.current.delete(conn.id);
                // 单列（MySQL/PG/ClickHouse 的 JSON）取第一格；
                // 多列（SQLite 的 EXPLAIN QUERY PLAN）把整个结果序列化，
                // 由计划面板按 id/parent 还原成树。
                const text =
                  event.result.columns.length === 1
                    ? cellText(event.result.rows[0]?.[0] ?? null, "")
                    : JSON.stringify(
                        event.result.rows.map((row) =>
                          row.map((cell) => cellText(cell, "")),
                        ),
                      );
                setExplain({
                  driver: conn.driver,
                  raw: text,
                  connId: conn.id,
                  namespace,
                });
              }
              if (event.type === "sessions") {
                // 会话面板是全局的，一次刷新会收到多条；不逐条弹提示。
              }
              if (event.type === "connected") {
                void api.namespaces(conn.id).catch((error) => toast(String(error)));
                void api.schema(conn.id, null).catch(() => {});
                void api.connectionInfo(conn.id).catch(() => {});
                if (conn.driver === "postgres") {
                  void api.databases(conn.id).catch(() => {});
                }
              }
              if (event.type === "databaseChanged") {
                void api.namespaces(conn.id).catch((error) => toast(String(error)));
                void api.schema(conn.id, null).catch(() => {});
                toast(t("已切换数据库：{0}", { 0: event.database }));
              }
              if (event.type === "applyDone") {
                const tabId = applyingRef.current.get(conn.id);
                applyingRef.current.delete(conn.id);
                toast(
                  t("已保存，影响 {0} 行（{1} ms）", { 0: event.affected, 1: event.elapsedMs }),
                );
                if (tabId !== undefined) {
                  markDirty(tabId, false);
                  const tab = modelRef.current.tabs.find(
                    (item) => item.id === tabId,
                  );
                  if (tab && tab.kind === "table") {
                    fetchTablePageRef.current(tab, tab.page, tab.pageSize);
                  }
                }
              }
              if (event.type === "applyFailed") {
                applyingRef.current.delete(conn.id);
                toast(t("保存失败：{0}", { 0: event.message }));
              }
              if (event.type === "keyDetail") {
                const tabId = keyTabRef.current.get(conn.id);
                keyTabRef.current.delete(conn.id);
                if (tabId !== undefined) {
                  dispatch({
                    type: "keyResult",
                    tabId,
                    key: event.key,
                    result: event.result,
                  });
                }
              }
              if (event.type === "error") {
                for (const key of catalogRequests.current) {
                  if (key.startsWith(`${conn.id}\u0000`)) {
                    catalogRequests.current.delete(key);
                  }
                }
                // 这条连接上所有等结果的刷新都不会再回 `schema` 了，
                // 立刻把「加载中」收掉，别让转圈留到看门狗超时。
                for (const key of Array.from(schemaLoadTimers.current.keys())) {
                  if (key.startsWith(`${conn.id}\u0000`)) {
                    endSchemaLoad(conn.id, key.slice(conn.id.length + 1));
                  }
                }
                const tabId = keyTabRef.current.get(conn.id);
                if (tabId !== undefined) {
                  keyTabRef.current.delete(conn.id);
                  dispatch({
                    type: "queryError",
                    tabId,
                    message: event.message,
                  });
                }
              }
            }
          }
        } catch (error) {
          dispatch({
            type: "events",
            connId: conn.id,
            events: [{ type: "error", message: String(error) }],
          });
        } finally {
          inflight.delete(conn.id);
        }
      }
      // 有查询在跑就快点收事件，空闲时降频，别让轮询自己占满主线程。
      const busy = modelRef.current.tabs.some((tab) => tab.running);
      if (!stopped) {
        timer = window.setTimeout(
          () => void poll(),
          busy ? BUSY_POLL_MS : IDLE_POLL_MS,
        );
      }
    };
    void poll();
    return () => {
      stopped = true;
      window.clearTimeout(timer);
    };
  }, [toast, markDirty, endSchemaLoad, pushError]);

  // 查询标签页激活时加载所在库/模式的结构目录，供 SQL 编辑器补全。
  useEffect(() => {
    const tab = model.tabs.find((item) => item.id === model.activeTab);
    if (!tab || tab.kind !== "query") return;
    const conn = model.conns[tab.connId];
    if (!conn || conn.status !== "connected") return;
    // 命令式驱动（Redis / MongoDB）没有 SQL 表结构，不需要目录。
    if (!isSqlDriver(conn.driver)) return;
    const driver = model.drivers.find((item) => item.name === conn.driver);
    if (!driver?.supportsTables) return;
    const database =
      model.profiles.find((item) => item.id === conn.profileId)?.database ?? "";
    const namespace = tabNamespace(conn, tab, database);
    // PG 等 namespaces、MySQL 等初始库时先不请求，依赖变化后会再次进入。
    if (namespace === null && (conn.driver === "postgres" || conn.driver === "mysql")) {
      return;
    }
    const key = namespace ?? "";
    if (conn.catalog[key]) return;
    const requestKey = `${conn.id}\u0000${key}`;
    if (catalogRequests.current.has(requestKey)) return;
    catalogRequests.current.add(requestKey);
    void api.catalog(conn.id, namespace).catch((error) => {
      catalogRequests.current.delete(requestKey);
      toast(t("加载字段补全失败：{0}", { 0: String(error) }));
    });
  }, [
    model.activeTab,
    model.tabs,
    model.conns,
    model.profiles,
    model.drivers,
    toast,
  ]);

  const runSql = useCallback(async (connId: string, tabId: number, sql: string, limit?: number) => {
    const current = modelRef.current;
    const conn = current.conns[connId];
    // 危险语句确认（对应 DBeaver 的 DROP / 无 WHERE 确认，可在设置里关掉）。
    // 放在 runSql 而不是按钮上：自动运行、参数对话框回填等入口都会经过这里。
    // 生产连接不受开关影响，始终确认。
    let dangerConfirmed = false;
    if (conn && isSqlDriver(conn.driver)) {
      const profile = current.profiles.find((item) => item.id === conn.profileId);
      const production = isProductionConnection(profile);
      const found = dangerousStatements(sql, dialectOf(conn.driver));
      if (found.length > 0) {
        if (
          production ||
          appSettingsRef.current?.query.confirmDestructive !== false
        ) {
          const ok = await askConfirm({
            id: "dangerousSql",
            title: t("危险语句"),
            message: dangerConfirmMessage(found, production),
            confirmLabel: t("执行"),
            locked: production,
          });
          if (!ok) return;
          dangerConfirmed = true;
        }
      }
      // 连接类型的执行策略：非查询语句前确认。
      const policy = connectionTypePolicy(profile?.connectionType ?? "");
      const write =
        /^\s*(insert|update|delete|create|alter|drop|truncate|grant|revoke|merge|replace)\b/i.test(
          sql,
        );
      if (policy?.confirmNonQuery && write && !dangerConfirmed) {
        const ok = await askConfirm({
          id: "confirmNonQuery",
          title: t("执行非查询语句"),
          message: t("该连接类型设置了「执行非查询语句前确认」，继续执行吗？"),
          confirmLabel: t("执行"),
        });
        if (!ok) return;
      }
    }
    const tab = current.tabs.find((item) => item.id === tabId);
    const startedAt = performance.now();
    dispatch({ type: "startQuery", connId, tabId, reset: true });
    // 按标签页自己钉住的库执行：同一个连接上可能开着指向不同库的多个查询窗口，
    // 不能依赖连接上那个会被侧边栏改掉的「当前库」。
    const namespace =
      conn && tab
        ? tabNamespace(
            conn,
            tab,
            current.profiles.find((item) => item.id === conn.profileId)?.database ?? "",
          )
        : null;
    const historyBase = {
      connName: conn?.name ?? connId,
      driver: conn?.driver ?? "",
      sql,
    };
    const pendingRun: PendingHistoryRun = { ...historyBase, rows: 0 };
    const historyQueue = pendingHistoryRef.current.get(connId) ?? [];
    historyQueue.push(pendingRun);
    pendingHistoryRef.current.set(connId, historyQueue);
    try {
      // 结果页签命名（Navicat 的 -- NAME:）：先取权威切分，把每条语句原文
      // 存进标签页；结果到达时按语句下标回查名字（见 state 的 result 分支）。
      try {
        const spans = await api.splitSql(connId, sql);
        dispatch({
          type: "setStatementTexts",
          tabId,
          texts: statementTextsOf(sql, spans),
        });
      } catch {
        dispatch({ type: "setStatementTexts", tabId, texts: [sql] });
      }
      const overrideRows = current.profiles.find(
        (item) => item.id === conn?.profileId,
      )?.overrides.rowLimit;
      await api.execute(
        connId,
        sql,
        limit ?? overrideRows ?? maxRowsRef.current,
        namespace,
      );
      // 执行结果由 poll_events 填充；真实耗时、影响行数在 queryDone 里，
      // 到那时才写历史（见事件轮询）。
    } catch (error) {
      // 命令没有投递出去（会话已关闭等）：不会再有 queryDone，直接记失败。
      const at = historyQueue.indexOf(pendingRun);
      if (at >= 0) historyQueue.splice(at, 1);
      if (historyQueue.length === 0) pendingHistoryRef.current.delete(connId);
      appendHistory(
        historyEntryFromExecution(historyBase, {
          rows: 0,
          affected: 0,
          elapsedMs: Math.round(performance.now() - startedAt),
          error: String(error),
        }),
      );
      dispatch({ type: "queryError", tabId, message: String(error) });
    }
  }, [askConfirm]);

  const openQueryTab = useCallback(
    async (
      connId: string,
      sql: string,
      title?: string,
      autoRun = false,
      namespace?: string | null,
      path?: string,
    ) => {
      if (!(await guardDirty())) return;
      const current = modelRef.current;
      const conn = current.conns[connId];
      const count =
        current.tabs.filter(
          (tab) => tab.kind === "query" && tab.connId === connId,
        ).length + 1;
      const id = nextTabId.current;
      nextTabId.current += 1;
      const initialDatabase =
        current.profiles.find((item) => item.id === conn?.profileId)?.database ?? "";
      // 新窗口默认钉住「此刻的库」，之后侧边栏切库不会改动已经打开的窗口
      // （查询窗口各自持有 catalog/schema）。
      // 优先用连接树上最近点过/操作的库，其次连接默认库；
      // 都不成立时留 null（下拉显示「默认」），绝不假装选了列表第一项。
      const pinned =
        namespace !== undefined
          ? namespace
          : conn
            ? defaultQueryNamespace(conn, initialDatabase)
            : null;
      // 显式指定库（库节点右键新建查询）同样算「最近操作过这个库」。
      if (conn && namespace !== undefined && namespace !== null) {
        dispatch({ type: "selectNamespace", connId: conn.id, namespace });
      }
      const base = title ?? t("查询 {0}", { 0: count });
      const tab: Tab = {
        id,
        kind: "query",
        title: queryTabTitle(base, conn, pinned),
        connId,
        sql,
        running: false,
        results: [],
        activeResult: 0,
        queryNamespace: pinned,
        page: 1,
        pageSize: DEFAULT_PAGE_SIZE,
        path,
      };
      dispatch({ type: "newTab", tab });
      if (autoRun) void runSql(connId, id, sql);
    },
    [runSql, guardDirty],
  );

  const fetchTablePage = useCallback(
    (tab: Tab, page: number, pageSize: number, query?: TableQuery) => {
      const current = modelRef.current;
      const conn = current.conns[tab.connId];
      if (!conn || conn.status !== "connected" || !tab.table) {
        toast(t("连接未就绪"));
        return;
      }
      const offset = Math.max(0, (page - 1) * pageSize);
      dispatch({
        type: "pageQuery",
        connId: tab.connId,
        tabId: tab.id,
        page,
        pageSize,
        query,
      });
      void api
        .loadTable(
          conn.id,
          tab.namespace ?? null,
          tab.table,
          pageSize,
          offset,
          query ?? tab.query ?? null,
        )
        .catch((error) =>
          dispatch({ type: "queryError", tabId: tab.id, message: String(error) }),
        );
    },
    [toast],
  );
  fetchTablePageRef.current = fetchTablePage;

  const openTableTab = useCallback(
    async (conn: Conn, namespace: string | null, table: string) => {
      if (!(await guardDirty())) return;
      // 打开表也属于「在这个库里操作过」，新建查询沿用这个库。
      dispatch({ type: "selectNamespace", connId: conn.id, namespace });
      const current = modelRef.current;
      const existing = current.tabs.find(
        (tab) =>
          tab.kind === "table" &&
          tab.connId === conn.id &&
          (tab.namespace ?? null) === (namespace ?? null) &&
          tab.table === table,
      );
      if (existing) {
        dispatch({ type: "selectTab", id: existing.id });
        return;
      }
      if (conn.status !== "connected") {
        toast(t("连接未就绪"));
        return;
      }
      const id = nextTabId.current;
      nextTabId.current += 1;
      const tab: Tab = {
        id,
        kind: "table",
        title: table,
        connId: conn.id,
        sql: "",
        running: false,
        results: [],
        activeResult: 0,
        namespace,
        table,
        page: 1,
        pageSize: DEFAULT_PAGE_SIZE,
      };
      dispatch({ type: "newTab", tab });
      dispatch({ type: "startQuery", connId: conn.id, tabId: id, reset: true });
      // 主键信息用于生成 UPDATE/DELETE 的定位条件。
      const ckey = columnKey(namespace ?? null, table);
      if (!current.conns[conn.id]?.columns[ckey]) {
        dispatch({ type: "loading", connId: conn.id, key: ckey, value: true });
        void api.columns(conn.id, namespace, table).catch((error) => {
          dispatch({ type: "loading", connId: conn.id, key: ckey, value: false });
          toast(String(error));
        });
      }
      // 外键关系用于双击跳转，失败不影响数据浏览。
      void api.foreignKeys(conn.id, namespace, table).catch(() => {});
      void api
        .loadTable(conn.id, namespace, table, DEFAULT_PAGE_SIZE, 0)
        .catch((error) =>
          dispatch({ type: "queryError", tabId: id, message: String(error) }),
        );
    },
    [toast, guardDirty],
  );

  /** 对当前结果按条件筛选：表数据页下推，查询页插入编辑器。 */
  const applyGridFilter = useCallback(
    (condition: string) => {
      const current = modelRef.current;
      const tab = current.tabs.find((item) => item.id === current.activeTab);
      if (!tab) return;
      if (tab.kind === "table") {
        void (async () => {
          if (!(await guardDirty())) return;
          const query = tab.query ?? { filter: "", order: [] };
          const next = {
            ...query,
            filter: appendCondition(query.filter, condition),
          };
          rememberFilter(
            {
              connId: tab.connId,
              namespace: tab.namespace ?? null,
              table: tab.table ?? "",
            },
            next.filter,
          );
          fetchTablePage(tab, 1, tab.pageSize, next);
        })();
      } else if (tab.kind === "query") {
        editorRef.current?.insertSnippet(condition);
      }
    },
    [fetchTablePage, guardDirty],
  );

  /** 打开一张表并把条件套为筛选；`fromTabId` 用于「返回上一张表」。 */
  const openTableWithFilter = useCallback(
    async (
      conn: Conn,
      namespace: string | null,
      table: string,
      condition: string,
      fromTabId?: number,
    ) => {
      await openTableTab(conn, namespace, table);
      const opened = modelRef.current.tabs.find(
        (tab) =>
          tab.kind === "table" &&
          tab.connId === conn.id &&
          (tab.namespace ?? null) === (namespace ?? null) &&
          tab.table === table,
      );
      if (!opened) return;
      if (fromTabId !== undefined) fkBackRef.current.set(opened.id, fromTabId);
      rememberFilter({ connId: conn.id, namespace, table }, condition);
      fetchTablePage(opened, 1, opened.pageSize, {
        filter: condition,
        order: [],
      });
    },
    [fetchTablePage, openTableTab],
  );

  /** Redis 键查看页。 */
  const openKeyTab = useCallback(
    async (conn: Conn, namespace: string | null, key: string) => {
      if (!(await guardDirty())) return;
      const current = modelRef.current;
      const existing = current.tabs.find(
        (tab) =>
          tab.kind === "key" &&
          tab.connId === conn.id &&
          (tab.namespace ?? null) === (namespace ?? null) &&
          tab.table === key,
      );
      if (existing) {
        dispatch({ type: "selectTab", id: existing.id });
        return;
      }
      const id = nextTabId.current;
      nextTabId.current += 1;
      const tab: Tab = {
        id,
        kind: "key",
        title: key,
        connId: conn.id,
        sql: "",
        running: true,
        results: [],
        activeResult: 0,
        namespace,
        table: key,
        page: 1,
        pageSize: DEFAULT_PAGE_SIZE,
      };
      dispatch({ type: "newTab", tab });
      keyTabRef.current.set(conn.id, id);
      void api
        .redisKey(conn.id, namespace, key)
        .catch((error) => {
          keyTabRef.current.delete(conn.id);
          dispatch({
            type: "queryError",
            tabId: id,
            message: String(error),
          });
        });
    },
    [guardDirty],
  );

  /** 打开“表 / 视图”对象列表页。 */
  const openObjectsTab = useCallback(
    async (conn: Conn, namespace: string | null, category: ObjectKind) => {
      if (!(await guardDirty())) return;
      if (conn.status !== "connected") {
        toast(t("连接未就绪"));
        return;
      }
      // 打开「表 / 视图」列表也记一次「最近操作的库」。
      dispatch({ type: "selectNamespace", connId: conn.id, namespace });
      const current = modelRef.current;
      const existing = current.tabs.find(
        (tab) =>
          tab.kind === "objects" &&
          tab.connId === conn.id &&
          (tab.namespace ?? null) === (namespace ?? null) &&
          tab.category === category,
      );
      if (existing) {
        dispatch({ type: "selectTab", id: existing.id });
      } else {
        const id = nextTabId.current;
        nextTabId.current += 1;
        const tab: Tab = {
          id,
          kind: "objects",
          title: `${namespace ?? t("默认")} · ${
            capabilitiesOf(modelRef.current.drivers, conn.driver).browseKeys
              ? t("键")
              : capabilitiesOf(modelRef.current.drivers, conn.driver)
                    .browseCollections && category === "table"
                ? t("集合")
                : category === "table"
                  ? t("表")
                  : category === "matview"
                    ? t("物化视图")
                    : category === "sequence"
                      ? t("序列")
                      : t("视图")
          }`,
          connId: conn.id,
          sql: "",
          running: false,
          results: [],
          activeResult: 0,
          namespace,
          category,
          page: 1,
          pageSize: DEFAULT_PAGE_SIZE,
        };
        dispatch({ type: "newTab", tab });
      }
      const key = namespace ?? "";
      if (!current.conns[conn.id]?.tables[key]) {
        beginSchemaLoad(conn.id, key);
        void api.schema(conn.id, namespace).catch((error) => {
          endSchemaLoad(conn.id, key);
          toast(String(error));
        });
      }
    },
    [beginSchemaLoad, endSchemaLoad, guardDirty, toast],
  );

  /** 打开某个库的 ER 图；同一个库已经有标签页时切过去。 */
  const openErTab = useCallback(
    async (conn: Conn, namespace: string | null) => {
      if (!(await guardDirty())) return;
      if (conn.status !== "connected") {
        toast(t("连接未就绪"));
        return;
      }
      const current = modelRef.current;
      const existing = current.tabs.find(
        (tab) => tab.kind === "er" && tab.connId === conn.id && (tab.namespace ?? null) === (namespace ?? null),
      );
      if (existing) {
        dispatch({ type: "selectTab", id: existing.id });
        return;
      }
      const id = nextTabId.current;
      nextTabId.current += 1;
      const tab: Tab = {
        id,
        kind: "er",
        title: `${namespace ?? t("默认")} · ER 图`,
        connId: conn.id,
        sql: "",
        running: false,
        results: [],
        activeResult: 0,
        namespace,
        page: 1,
        pageSize: DEFAULT_PAGE_SIZE,
      };
      dispatch({ type: "newTab", tab });
    },
    [guardDirty, toast],
  );

  /** 打开某个库的函数 / 存储过程列表。 */
  const openRoutinesTab = useCallback(
    async (conn: Conn, namespace: string | null) => {
      if (!(await guardDirty())) return;
      if (conn.status !== "connected") {
        toast(t("连接未就绪"));
        return;
      }
      const existing = modelRef.current.tabs.find(
        (tab) =>
          tab.kind === "routines" &&
          tab.connId === conn.id &&
          (tab.namespace ?? null) === (namespace ?? null),
      );
      if (existing) {
        dispatch({ type: "selectTab", id: existing.id });
        return;
      }
      const id = nextTabId.current;
      nextTabId.current += 1;
      const tab: Tab = {
        id,
        kind: "routines",
        title: `${namespace ?? t("默认")} · 函数`,
        connId: conn.id,
        sql: "",
        running: false,
        results: [],
        activeResult: 0,
        namespace,
        page: 1,
        pageSize: DEFAULT_PAGE_SIZE,
      };
      dispatch({ type: "newTab", tab });
    },
    [guardDirty, toast],
  );

  /** 打开长尾对象页签（事件 / 表空间 / 扩展，Navicat 的「其它」）。 */
  const openServerObjectsTab = useCallback(
    async (conn: Conn, namespace: string | null, kind: ServerObjectKind) => {
      if (!(await guardDirty())) return;
      if (conn.status !== "connected") {
        toast(t("连接未就绪"));
        return;
      }
      const existing = modelRef.current.tabs.find(
        (tab) =>
          tab.kind === "serverObjects" &&
          tab.connId === conn.id &&
          (tab.namespace ?? null) === (namespace ?? null) &&
          tab.objectKind === kind,
      );
      if (existing) {
        dispatch({ type: "selectTab", id: existing.id });
        return;
      }
      const id = nextTabId.current;
      nextTabId.current += 1;
      const tab: Tab = {
        id,
        kind: "serverObjects",
        title: `${namespace ?? t("默认")} · ${serverObjectLabel(kind)}`,
        connId: conn.id,
        sql: "",
        running: false,
        results: [],
        activeResult: 0,
        namespace,
        objectKind: kind,
        page: 1,
        pageSize: DEFAULT_PAGE_SIZE,
      };
      dispatch({ type: "newTab", tab });
    },
    [guardDirty, toast],
  );

  /** 长尾对象的定义语句（事件 / 扩展），复用 DDL 对话框。 */
  const requestServerObjectDdl = useCallback(
    async (conn: Conn, tab: Tab, object: ServerObject) => {
      try {
        const ddl = await api.serverObjectDdl(
          conn.id,
          tab.namespace ?? null,
          object.kind,
          object.name,
        );
        setDdl({
          table: object.name,
          ddl,
          connId: conn.id,
          driver: conn.driver,
          namespace: tab.namespace ?? null,
        });
      } catch (error) {
        toast(String(error));
      }
    },
    [toast],
  );

  /** SQLite「查看主表」：sqlite_master 进查询页签并执行（Navicat 手册 p74）。 */
  const openMasterTable = useCallback(
    (conn: Conn, namespace: string | null) => {
      const ns = namespace ?? "main";
      const sql = `SELECT name, type, tbl_name, sql FROM ${quoteIdentifier(ns, conn.driver)}.sqlite_master ORDER BY type, name;`;
      const id = nextTabId.current;
      nextTabId.current += 1;
      const tab: Tab = {
        id,
        kind: "query",
        title: `${ns} · sqlite_master`,
        connId: conn.id,
        sql,
        running: false,
        results: [],
        activeResult: 0,
        namespace: ns,
        page: 1,
        pageSize: DEFAULT_PAGE_SIZE,
      };
      dispatch({ type: "newTab", tab });
      void runSql(conn.id, id, sql);
    },
    [runSql],
  );

  /** 打开一个函数 / 存储过程的源码（也是调试入口）。 */
  const openRoutineTab = useCallback(
    async (conn: Conn, routine: Routine, namespace: string | null) => {
      if (!(await guardDirty())) return;
      const existing = modelRef.current.tabs.find(
        (tab) =>
          tab.kind === "routine" &&
          tab.connId === conn.id &&
          (tab.namespace ?? null) === namespace &&
          tab.routine?.key === routine.key,
      );
      if (existing) {
        dispatch({ type: "selectTab", id: existing.id });
        return;
      }
      const id = nextTabId.current;
      nextTabId.current += 1;
      const tab: Tab = {
        id,
        kind: "routine",
        title: `${namespace ? `${namespace} · ` : ""}${routine.name}`,
        connId: conn.id,
        sql: "",
        running: false,
        results: [],
        activeResult: 0,
        namespace,
        routine: {
          key: routine.key,
          oid: routine.oid,
          name: routine.name,
          kind: routine.kind,
          language: routine.language,
          arguments: routine.arguments,
          debuggable: routine.debuggable,
        },
        page: 1,
        pageSize: DEFAULT_PAGE_SIZE,
      };
      dispatch({ type: "newTab", tab });
    },
    [guardDirty],
  );

  const loadSchema = useCallback(
    (connId: string, key: string, namespace: string | null) => {
      beginSchemaLoad(connId, key);
      void api.schema(connId, namespace).catch((error) => {
        endSchemaLoad(connId, key);
        toast(String(error));
      });
    },
    [beginSchemaLoad, endSchemaLoad, toast],
  );

  const doConnect = useCallback(
    async (profile: Profile, sshPassword?: string, sshPassphrase?: string) => {
      const stale = Object.values(modelRef.current.conns).filter(
        (conn) => conn.profileId === profile.id,
      );
      if (
        stale.some(
          (conn) => conn.status === "connected" || conn.status === "connecting",
        )
      ) {
        return;
      }
      // 失败或已关闭的旧会话在后端还占着一条记录，重连前先收掉。
      for (const conn of stale) {
        try {
          await api.disconnect(conn.id);
        } catch {
          // 会话可能已经结束。
        }
        dispatch({ type: "dropConn", connId: conn.id });
      }
      try {
        const connId =
          sshPassword || sshPassphrase
            ? await api.connectWithSsh(
                profile.id,
                sshPassword ?? null,
                sshPassphrase ?? null,
              )
            : await api.connect(profile.id);
        dispatch({
          type: "addConn",
          conn: {
            id: connId,
            profileId: profile.id,
            name: profile.name,
            driver: profile.driver,
            status: "connecting",
            namespaces: [],
            tables: {},
            columns: {},
            catalog: {},
            loading: {},
            expanded: {},
            expandedCats: {},
            expandedTables: {},
            tx: false,
            pending: [],
          },
        });
      } catch (error) {
        // 连接还没建起来就失败（找不到配置等）：和后面的连接失败一样弹窗。
        pushError(
          connectionErrorEntry(
            "connect",
            profile.name,
            connectionErrorText(String(error)),
          ),
        );
      }
    },
    [pushError],
  );

  /** 打开连接；SSH 密码/口令未保存时先弹窗询问。 */
  const connectProfile = useCallback(
    (profile: Profile) => {
      if (profile.useSsh) {
        const auth = profile.sshAuth || "password";
        const needPassword = auth !== "publickey" && !profile.hasSshPassword;
        const needPassphrase =
          auth !== "password" && !profile.hasSshPassphrase;
        if (needPassword || needPassphrase) {
          setSshPrompt({ profile, needPassword, needPassphrase });
          return;
        }
      }
      void doConnect(profile);
    },
    [doConnect],
  );

  /** 断开前处理未提交事务；用户取消或提交/回滚失败时返回 false。 */
  const disconnectWithTxCheck = useCallback(
    async (conn: Conn): Promise<boolean> => {
      if (conn.tx) {
        const choice = await choose(
          t("断开连接"),
          t("连接「{0}」还有未提交的事务。", { 0: conn.name }),
          [
            { id: "commit", label: t("提交并断开") },
            { id: "rollback", label: t("回滚并断开"), danger: true },
            { id: "cancel", label: t("取消") },
          ],
        );
        if (choice === "cancel") return false;
        try {
          if (choice === "commit") await api.commitTx(conn.id);
          else await api.rollbackTx(conn.id);
        } catch (error) {
          toast(String(error));
          return false;
        }
      }
      // 未完成的执行不会再有 queryDone：清掉，别让下一条执行的历史记错。
      pendingHistoryRef.current.delete(conn.id);
      try {
        await api.disconnect(conn.id);
      } catch {
        // 会话可能已经结束。
      }
      dispatch({ type: "dropConn", connId: conn.id });
      return true;
    },
    [choose, toast],
  );

  const disconnect = useCallback(
    async (conn: Conn) => {
      await disconnectWithTxCheck(conn);
    },
    [disconnectWithTxCheck],
  );

  const deleteProfile = useCallback(
    async (profile: Profile) => {
      const ok = await confirmDialog(t("确定删除连接「{0}」？", { 0: profile.name }), {
        title: t("删除连接"),
        kind: "warning",
        okLabel: t("删除"),
        cancelLabel: t("取消"),
      });
      if (!ok) return;
      const conn = Object.values(modelRef.current.conns).find(
        (item) => item.profileId === profile.id,
      );
      if (conn) {
        if (!(await disconnectWithTxCheck(conn))) return;
      }
      try {
        await api.deleteProfile(profile.id);
        const profiles = await api.listProfiles();
        dispatch({ type: "setProfiles", profiles });
      } catch (error) {
        toast(String(error));
      }
    },
    [disconnectWithTxCheck, toast],
  );

  const saveProfile = useCallback(async (input: ProfileInput) => {
    await api.saveProfile(input);
    const profiles = await api.listProfiles();
    dispatch({ type: "setProfiles", profiles });
  }, []);

  /** 导入 Navicat 导出的 .ncx：选文件 → 后端解析并落盘 → 汇总对话框。 */
  const importNavicat = useCallback(async () => {
    let path: string | null = null;
    try {
      path = await openDialog({
        title: t("导入 Navicat 连接"),
        multiple: false,
        directory: false,
        filters: [{ name: t("Navicat 连接文件"), extensions: ["ncx"] }],
      });
    } catch (error) {
      toast(String(error));
      return;
    }
    if (!path) return;
    try {
      const result = await api.importNavicatNcx(path);
      const profiles = await api.listProfiles();
      dispatch({ type: "setProfiles", profiles });
      setImportResultTitle(undefined);
      setImportResult(result);
    } catch (error) {
      toast(String(error));
    }
  }, [toast]);

  /**
   * 导入 Tessera 连接文件（.tconn）：选文件 → 后端解析并落盘 → 汇总对话框。
   * 文件带加密密码时先问口令，再重新调用后端。
   */
  const importConnections = useCallback(async () => {
    let path: string | null = null;
    try {
      path = await openDialog({
        title: t("导入连接"),
        multiple: false,
        directory: false,
        filters: [{ name: t("Tessera 连接文件"), extensions: ["tconn"] }],
      });
    } catch (error) {
      toast(String(error));
      return;
    }
    if (!path) return;
    try {
      const result = await api.importConnections(path, null);
      if (result.needsPassphrase) {
        setPassphraseRequest({ path });
        return;
      }
      const profiles = await api.listProfiles();
      dispatch({ type: "setProfiles", profiles });
      setImportResultTitle(t("导入连接"));
      setImportResult(result);
    } catch (error) {
      toast(String(error));
    }
  }, [toast]);

  const toggleNamespace = useCallback(
    (conn: Conn, key: string) => {
      const current = modelRef.current.conns[conn.id];
      const wasExpanded = Boolean(current?.expanded[key]);
      dispatch({ type: "toggleNs", connId: conn.id, key });
      if (!wasExpanded && !current?.tables[key]) {
        loadSchema(conn.id, key, key === "" ? null : key);
      }
    },
    [loadSchema],
  );

  const requestDdl = useCallback(
    async (conn: Conn, namespace: string | null, table: string) => {
      try {
        await api.ddl(conn.id, namespace, table);
      } catch (error) {
        toast(String(error));
      }
    },
    [toast],
  );

  const refreshNamespaces = useCallback(
    (conn: Conn) => {
      void api.namespaces(conn.id).catch((error) => toast(String(error)));
      void api.schema(conn.id, null).catch(() => {});
    },
    [toast],
  );

  const refreshSchema = useCallback(
    (conn: Conn, key: string) => {
      loadSchema(conn.id, key, key === "" ? null : key);
    },
    [loadSchema],
  );

  /**
   * 清空表：`DELETE FROM` 全表但**不重置自增**（Navicat 的「清空表」，
   * 手册 p51；与 TRUNCATE 的差别就在自增与触发器语义）。始终确认。
   */
  const clearTableRows = useCallback(
    async (conn: Conn, namespace: string | null, table: string) => {
      const ok = await confirmDialog(
        t("清空表会删除 {0} 的全部数据（不重置自增），且无法撤销。确定执行吗？", {
          0: table,
        }),
        {
          title: t("清空表"),
          kind: "warning",
          okLabel: t("执行"),
          cancelLabel: t("取消"),
        },
      );
      if (!ok) return;
      const target = namespace
        ? `${quoteIdentifier(namespace, conn.driver)}.${quoteIdentifier(table, conn.driver)}`
        : quoteIdentifier(table, conn.driver);
      try {
        await api.queryOnce(conn.id, `DELETE FROM ${target};`);
        refreshSchema(conn, namespace ?? "");
      } catch (cause) {
        pushError({
          kind: "operation",
          title: t("清空表失败"),
          message: String(cause),
        });
      }
    },
    [pushError, refreshSchema],
  );

  const newQueryTab = useCallback(() => {
    const current = modelRef.current;
    const active = current.tabs.find((tab) => tab.id === current.activeTab);
    // 左侧连接树正在选中的节点优先：用户刚在哪个库里点过，就查哪个库。
    const selection = sidebarSelectionRef.current;
    const selected = selection ? current.conns[selection.connId] : undefined;
    const conn =
      selected && selected.status === "connected"
        ? selected
        : active
          ? current.conns[active.connId]
          : Object.values(current.conns).find(
              (item) => item.status === "connected",
            );
    if (!conn || conn.status !== "connected") {
      toast(t("请先打开一个连接"));
      return;
    }
    // `undefined` = 选中的是连接节点，交给默认逻辑（最近操作的库）。
    const namespace =
      selected && selected.id === conn.id ? selection?.namespace : undefined;
    void openQueryTab(conn.id, "", undefined, false, namespace);
  }, [openQueryTab, toast]);

  /** 打开一个 .sql 文件到新标签页。 */
  /** 最近打开的 SQL 文件（文件菜单里的子菜单）。 */
  const [recentSql, setRecentSql] = useState<string[]>(() => listRecentSql());

  /** 把一个 .sql 文件打开到新标签页。 */
  const openSqlPath = useCallback(
    async (path: string) => {
      try {
        // SQL 文件可能是 Windows 上保存的 GBK：用自动识别编码的读取命令。
        const text = await api.readTextFileAuto(path);
        const current = modelRef.current;
        const active = current.tabs.find((tab) => tab.id === current.activeTab);
        const conn = active
          ? current.conns[active.connId]
          : Object.values(current.conns).find(
              (item) => item.status === "connected",
            );
        if (!conn || conn.status !== "connected") {
          toast(t("请先打开一个连接"));
          return;
        }
        // 标题用文件名，方便和标签页里的其他查询区分。
        const name = path.split(/[\/]/).pop() ?? t("查询");
        await openQueryTab(
          conn.id,
          text,
          name.replace(/\.sql$/i, ""),
          false,
          undefined,
          path,
        );
        setRecentSql(rememberSqlFile(path));
      } catch (error) {
        // 文件被删掉时把它移出最近列表，避免一直点一直失败。
        setRecentSql(forgetSqlFile(path));
        toast(t("打开失败：{0}", { 0: String(error) }));
      }
    },
    [openQueryTab, toast],
  );

  // 启动时恢复上次打开的查询标签页；连接在后台自动建好，标签页可直接执行。
  const restoredRef = useRef(false);
  useEffect(() => {
    if (!model.ready || restoredRef.current) return;
    restoredRef.current = true;
    const saved = loadTabs();
    if (saved.length === 0) return;
    const profiles = model.profiles;
    void (async () => {
      const used = new Set<string>();
      for (const item of saved) {
        if (!profiles.some((profile) => profile.id === item.connId)) continue;
        await openQueryTab(
          item.connId,
          item.sql,
          item.title,
          false,
          item.queryNamespace ?? undefined,
          item.path,
        );
        used.add(item.connId);
      }
      for (const id of used) {
        const profile = profiles.find((item) => item.id === id);
        if (profile) void doConnect(profile);
      }
    })();
  }, [model.ready, model.profiles, openQueryTab, doConnect]);

  // 标签页内容变化后延迟保存快照（打字时不每键写一次 localStorage）。
  useEffect(() => {
    if (!model.ready) return;
    const timer = window.setTimeout(() => saveTabs(model.tabs), 500);
    return () => window.clearTimeout(timer);
  }, [model.ready, model.tabs]);

  /** 欢迎页：生成示例库并自动建立连接。 */
  const openDemo = useCallback(async () => {
    setDemoBusy(true);
    try {
      const profile = await api.createDemoConnection();
      const profiles = await api.listProfiles();
      dispatch({ type: "setProfiles", profiles });
      connectProfile(
        profiles.find((item) => item.id === profile.id) ?? profile,
      );
    } catch (error) {
      toast(String(error));
    } finally {
      setDemoBusy(false);
    }
  }, [connectProfile, toast]);

  const openSqlFile = useCallback(async () => {
    const path = await openDialog({
      multiple: false,
      filters: [{ name: "SQL", extensions: ["sql"] }],
    });
    if (!path || Array.isArray(path)) return;
    await openSqlPath(path);
  }, [openSqlPath]);

  /**
   * 保存一个标签页的 SQL。
   *
   * 有路径时直接写回原文件；没有路径时弹另存为，成功后记住路径。
   * 返回是否真的保存了（取消另存为时返回 false）。
   */
  const saveTabSql = useCallback(
    async (tab: Tab): Promise<boolean> => {
      let path = tab.path;
      if (!path) {
        const chosen = await saveDialog({
          defaultPath: `${tab.title || "query"}.sql`,
          filters: [{ name: "SQL", extensions: ["sql"] }],
        });
        if (!chosen) return false;
        path = chosen;
      }
      try {
        await api.saveTextFile(path, tab.sql);
        dispatch({ type: "markSqlSaved", id: tab.id, path });
        toast(t("已保存到 {0}", { 0: path }));
        return true;
      } catch (error) {
        toast(t("保存失败：{0}", { 0: String(error) }));
        return false;
      }
    },
    [toast],
  );

  /** 保存当前编辑器的 SQL（Ctrl+S / 文件菜单）。 */
  const saveSqlFile = useCallback(async () => {
    const tab = modelRef.current.tabs.find(
      (item) => item.id === modelRef.current.activeTab,
    );
    if (!tab) {
      toast(t("没有打开的标签页"));
      return;
    }
    await saveTabSql(tab);
  }, [saveTabSql, toast]);

  // 计划任务：每 30 秒问一次后端有没有到期的。
  // 调度本身在后端算（cron 解析在 Rust 里），前端只负责按时催。
  useEffect(() => {
    const timer = window.setInterval(() => {
      void invoke<string[]>("run_due_tasks")
        .then((messages) => {
          for (const message of messages) toast(t("计划任务 · {0}", { 0: message }));
        })
        .catch(() => {
          // 没有任务或后端不可用，静默跳过。
        });
    }, 30_000);
    return () => window.clearInterval(timer);
  }, [toast]);

  /** 打开右侧面板（查询库 / 用户 / 计划任务）；再点一次同一个入口则收起。 */
  const openSidePanel = useCallback(
    (panel: RibbonPanel) => {
      if (modelRef.current.activeTab === null) {
        toast(t("请先打开一个标签页"));
        return;
      }
      setSidePanel((current) => (current === panel ? null : panel));
    },
    [toast],
  );

  /** 收到一份已落盘的设置：更新快照，并应用到主题、编辑器与结果网格。 */
  const adoptSettings = useCallback((settings: Settings) => {
    appSettingsRef.current = settings;
    setAppSettings(settings);
    applySettings(settings);
    if (ROW_LIMITS.includes(settings.results.maxRows)) setMaxRows(settings.results.maxRows);
  }, []);

  // 启动时读一次设置，应用到主题、编辑器与结果网格。
  useEffect(() => {
    void loadSettings()
      .then(adoptSettings)
      .catch(() => {
        // 读不到设置不影响使用，按默认主题走。
      });
  }, [adoptSettings]);

  const refreshActive = useCallback(async () => {
    if (!(await guardDirty())) return;
    const current = modelRef.current;
    const tab = current.tabs.find((item) => item.id === current.activeTab);
    if (!tab) return;
    if (tab.kind === "key" && tab.table) {
      dispatch({ type: "startKey", tabId: tab.id });
      keyTabRef.current.set(tab.connId, tab.id);
      void api
        .redisKey(tab.connId, tab.namespace ?? null, tab.table)
        .catch((error) => {
          keyTabRef.current.delete(tab.connId);
          dispatch({
            type: "queryError",
            tabId: tab.id,
            message: String(error),
          });
        });
      return;
    }
    if (tab.kind === "objects") {
      loadSchema(tab.connId, tab.namespace ?? "", tab.namespace ?? null);
      return;
    }
    if (tab.kind === "er") {
      // ER 图自己取数：换个 key 重新挂载就会重新读取整库结构。
      setErRefresh((count) => count + 1);
      return;
    }
    if (tab.kind === "routines") {
      setRoutinesRefresh((count) => count + 1);
      return;
    }
    if (tab.kind === "table") {
      fetchTablePage(tab, tab.page, tab.pageSize);
      return;
    }
    const conn = current.conns[tab.connId];
    if (conn && conn.status === "connected") {
      void api.namespaces(conn.id).catch(() => {});
      void api.schema(conn.id, null).catch(() => {});
    }
  }, [fetchTablePage, guardDirty, loadSchema]);

  /**
   * 把当前 SQL 的后端切分结果写进前端缓存。
   *
   * 前端本地切分只理解字面量与注释，不理解 `BEGIN...END` 块与 `DELIMITER`，
   * 会把 MySQL 存储过程切碎；后端 `tessera-sqlparse` 才是权威。
   * 这里异步取一次，结果覆盖本地切分（见 `sqlLint.cacheBackendSpans`）。
   */
  const refreshSplitCache = useCallback((connId: string, sql: string) => {
    void api
      .splitSql(connId, sql)
      .then((spans) => {
        cacheBackendSpans(
          connId,
          sql,
          spansFromBackend(sql, spans),
        );
      })
      .catch(() => {
        // 后端不可用时保留本地切分，不影响编辑。
      });
  }, []);

  /**
   * 本次要执行的 SQL：有选区用选区，否则取光标所在的那条语句。
   *
   * 对应 DBeaver 的默认行为（Ctrl+Enter 跑光标所在语句，Alt+X 跑整个脚本）。
   * 非 SQL 语言（Redis / Mongo）没有「一条语句」的可靠切分，照旧跑全文。
   */
  const sqlToRun = useCallback((): string | null => {
    const current = modelRef.current;
    const tab = current.tabs.find((item) => item.id === current.activeTab);
    if (!tab) return null;
    const conn = current.conns[tab.connId];
    if (!conn || !isSqlDriver(conn.driver)) return tab.sql;
    const view = editorRef.current?.getView();
    if (!view) return tab.sql;
    const doc = view.state.doc.toString();
    const range = view.state.selection.main;
    if (!range.empty) return doc.slice(range.from, range.to);
    return statementAtCursor(doc, range.head, dialectOf(conn.driver)) ?? tab.sql;
  }, []);

  /** 从光标所在语句的开头到文档末尾。 */
  const sqlFromCursor = useCallback((): string | null => {
    const current = modelRef.current;
    const tab = current.tabs.find((item) => item.id === current.activeTab);
    if (!tab) return null;
    const conn = current.conns[tab.connId];
    if (!conn || !isSqlDriver(conn.driver)) return tab.sql;
    const view = editorRef.current?.getView();
    if (!view) return tab.sql;
    const doc = view.state.doc.toString();
    const head = view.state.selection.main.head;
    const statements = splitStatementsWithOffsets(doc, dialectOf(conn.driver));
    const hit =
      statements.find((item) => head <= item.to) ??
      statements[statements.length - 1];
    return hit ? doc.slice(hit.from) : tab.sql;
  }, []);

  /**
   * 执行当前标签页。`scope` 为 `statement` 时只跑选区或光标所在语句，
   * 为 `script` 时跑标签页里的全部语句，为 `fromCursor` 时从光标所在语句跑到末尾。
   */
  const runTab = useCallback(
    (scope: "statement" | "script" | "fromCursor") => {
      const current = modelRef.current;
      const tab = current.tabs.find((item) => item.id === current.activeTab);
      if (!tab) {
        toast(t("没有可执行的标签页"));
        return;
      }
      if (tab.kind === "table" || tab.kind === "key") {
        void refreshActive();
        return;
      }
      if (tab.running) return;
      const conn = current.conns[tab.connId];
      if (!conn || conn.status !== "connected") {
        toast(t("连接未就绪"));
        return;
      }
      const sql =
        scope === "script"
          ? tab.sql
          : scope === "fromCursor"
            ? (sqlFromCursor() ?? tab.sql)
            : (sqlToRun() ?? tab.sql);
      // 执行前先看有没有参数占位符：有就弹绑定对话框，没有就直接跑。
      void (async () => {
        try {
          const found = await invoke<SqlParam[]>("sql_params", {
            connId: tab.connId,
            sql,
          });
          if (found.length > 0) {
            setPendingParams({ tabId: tab.id, connId: tab.connId, sql, params: found });
            return;
          }
        } catch {
          // 读不到参数（老驱动 / 后端异常）就直接执行，不要挡住主流程。
        }
        void runSql(tab.connId, tab.id, sql);
      })();
    },
    [refreshActive, runSql, sqlFromCursor, sqlToRun, toast],
  );

  /** 运行：有选区跑选区，否则只跑光标所在的语句。 */
  const runActive = useCallback(() => runTab("statement"), [runTab]);
  /** 执行整个标签页的脚本。 */
  const runScript = useCallback(() => runTab("script"), [runTab]);
  /** 从光标所在语句执行到脚本末尾。 */
  const runFromCursor = useCallback(() => runTab("fromCursor"), [runTab]);

  const stopActive = useCallback(() => {
    const current = modelRef.current;
    const tab = current.tabs.find((item) => item.id === current.activeTab);
    if (!tab) return;
    void api.cancel(tab.connId).catch(() => {});
  }, []);

  /** 按指定选项生成并执行 EXPLAIN，把结果交给执行计划面板渲染。 */
  const runExplainWith = useCallback(
    async (
      connId: string,
      sql: string,
      namespace: string | null,
      options: ExplainOptions,
      inTx: boolean,
    ) => {
      try {
        const explainSql = await api.explainSql(connId, sql, options, inTx);
        // 复用现有执行通道，结果由 poll_events 拦截后交给执行计划面板。
        explainPendingRef.current.set(connId, namespace);
        await api.execute(connId, explainSql, 100);
      } catch (error) {
        explainPendingRef.current.delete(connId);
        toast(String(error));
      }
    },
    [toast],
  );

  /** 生成并执行 EXPLAIN；支持选项的方言先弹选项框。 */
  const runExplain = useCallback(() => {
    const current = modelRef.current;
    const tab = current.tabs.find((item) => item.id === current.activeTab);
    if (!tab || tab.kind !== "query") {
      toast(t("请先打开一个查询标签页"));
      return;
    }
    const conn = current.conns[tab.connId];
    if (!conn || conn.status !== "connected") {
      toast(t("连接未就绪"));
      return;
    }
    if (!queryLanguageOf(conn.driver).supportsExplain) {
      toast(t("当前查询语言不支持执行计划"));
      return;
    }
    const sql = tab.sql.trim();
    if (!sql) {
      toast(t("SQL 为空"));
      return;
    }
    const hasOptions =
      current.drivers.find((driver) => driver.name === conn.driver)
        ?.explainOptions ?? false;
    if (!hasOptions) {
      void runExplainWith(
        conn.id,
        sql,
        tab.namespace ?? null,
        defaultExplainOptions,
        conn.tx,
      );
      return;
    }
    setExplainDialog({
      connId: conn.id,
      sql,
      namespace: tab.namespace ?? null,
      inTx: conn.tx,
    });
  }, [runExplainWith, toast]);

  /** 保存当前执行计划成 `.dbplan`（只存原始输出，加载时重新解析）。 */
  const saveExplainPlan = useCallback(async () => {
    if (!explain) return;
    try {
      const path = await saveDialog({
        defaultPath: "plan.dbplan",
        filters: [
          { name: "执行计划", extensions: ["dbplan"] },
          { name: "JSON", extensions: ["json"] },
        ],
      });
      if (!path) return;
      const payload = JSON.stringify(
        {
          version: 1,
          driver: explain.driver,
          raw: explain.raw,
          savedAt: new Date().toISOString(),
        },
        null,
        2,
      );
      await api.saveTextFile(path, payload);
    } catch (error) {
      toast(String(error));
    }
  }, [explain, toast]);

  /** 加载 `.dbplan`；只读展示，不重新执行。 */
  const loadExplainPlan = useCallback(async () => {
    try {
      const path = await openDialog({
        multiple: false,
        filters: [{ name: "执行计划", extensions: ["dbplan", "json"] }],
      });
      if (!path || Array.isArray(path)) return;
      const text = await api.readTextFile(path);
      const parsed = JSON.parse(text) as {
        driver?: unknown;
        raw?: unknown;
      };
      if (typeof parsed.driver !== "string" || typeof parsed.raw !== "string") {
        toast(t("不是有效的执行计划文件"));
        return;
      }
      setExplain({
        driver: parsed.driver,
        raw: parsed.raw,
        connId: "",
        namespace: null,
      });
    } catch (error) {
      toast(String(error));
    }
  }, [toast]);

  /**
   * 打开（或聚焦）某张表的结构设计器标签页。
   *
   * 同一张表只开一个：设计器里是待提交的草稿，重复打开会让两份草稿
   * 互相覆盖，所以已存在就直接切过去。
   */
  const openDesignerTab = useCallback(
    (connId: string, namespace: string | null, table: string) => {
      const existing = modelRef.current.tabs.find(
        (item) =>
          item.kind === "designer" &&
          item.connId === connId &&
          (item.namespace ?? null) === namespace &&
          item.table === table,
      );
      if (existing) {
        dispatch({ type: "selectTab", id: existing.id });
        return;
      }
      const id = nextTabId.current;
      nextTabId.current += 1;
      dispatch({
        type: "newTab",
        tab: {
          id,
          kind: "designer",
          title: table,
          connId,
          sql: "",
          running: false,
          results: [],
          activeResult: 0,
          namespace,
          table,
          page: 1,
          pageSize: DEFAULT_PAGE_SIZE,
        },
      });
      // 完整结构模型给「索引 / 外键 / 检查」页用；读不到就只显示字段页。
      const modelKey = `${connId}:${namespace ?? ""}:${table}`;
      void api
        .tableModel(connId, namespace, table)
        .then((model) =>
          setDesignerModels((previous) => ({ ...previous, [modelKey]: model })),
        )
        .catch(() => {});
    },
    [],
  );

  /**
   * 打开表设计器：先取列结构（带注释/默认值）。
   *
   * 不传参时用当前「表数据」标签页的目标；对象列表右键会显式传参，
   * 因为那边没有打开数据页。
   */
  const openDesigner = useCallback(
    async (
      connArg?: Conn,
      namespaceArg?: string | null,
      tableArg?: string,
    ) => {
      const current = modelRef.current;
      const tab = current.tabs.find((item) => item.id === current.activeTab);
      const conn =
        connArg ??
        (tab && tab.kind === "table" ? current.conns[tab.connId] : undefined);
      const namespace =
        namespaceArg !== undefined
          ? namespaceArg
          : tab && tab.kind === "table"
            ? (tab.namespace ?? null)
            : null;
      const table =
        tableArg ?? (tab && tab.kind === "table" ? tab.table : undefined);
      if (!conn || !table) return;
      // 该驱动是否支持表设计器；不支持就别打开一个改不动的对话框。
      const alter = alterCapabilitiesOf(current.drivers, conn.driver);
      if (!alter.supported) {
        toast(t("{0} 不支持编辑表结构", { 0: conn.driver }));
        return;
      }
      const cached = conn.columns[columnKey(namespace, table)];
      // 先开标签页：列结构通过事件回填，设计器的草稿会跟着更新。
      // 以前要等事件到了才开，新建的表还没缓存列时会卡在 300ms 超时。
      openDesignerTab(conn.id, namespace, table);
      if (cached && cached.length > 0) return;
      void api.columns(conn.id, namespace, table).catch((error) => {
        toast(String(error));
      });
      window.setTimeout(() => {
        const latest = modelRef.current.conns[conn.id];
        const columns = latest?.columns[columnKey(namespace, table)] ?? [];
        if (columns.length === 0) toast(t("未能读取表结构"));
      }, 2000);
    },
    [toast],
  );

  /** 按目录生成一条常用 SQL，打开对话框。 */
  const openSqlGenerator = useCallback(
    async (conn: Conn, namespace: string | null, tableName: string) => {
      const catalog =
        conn.catalog[namespace ?? ""] ??
        Object.values(conn.catalog).flat();
      let table: GenerateTable | undefined = catalog.find(
        (item) => item.name === tableName,
      );
      if (!table) {
        // 对象列表只加载了表名；列结构按需从表模型取。
        try {
          const model = await api.tableModel(conn.id, namespace, tableName);
          const primary = new Set(model.primaryKey?.columns ?? []);
          table = {
            name: model.name,
            kind: "table",
            comment: model.comment,
            columns: model.columns.map((column) => ({
              name: column.name,
              typeName: column.typeName,
              notNull: column.notNull,
              primaryKey: primary.has(column.name),
              comment: column.comment,
              defaultValue:
                column.default === null
                  ? null
                  : typeof column.default === "string"
                    ? null
                    : "literal" in column.default
                      ? `'${column.default.literal.replace(/'/g, "''")}'`
                      : column.default.expression,
              autoIncrement: column.autoIncrement,
              unsigned: column.unsigned,
              zerofill: column.zerofill,
              generated: column.generated?.expression ?? null,
            })),
          };
        } catch (error) {
          toast(String(error));
          return;
        }
      }
      setGenerator({ connId: conn.id, table, driver: conn.driver, namespace });
    },
    [toast],
  );

  /** 打开一个空表设计器（新建表）。 */
  const openNewDesigner = useCallback(
    async (conn: Conn, namespace: string | null) => {
      if (!(await guardDirty())) return;
      if (conn.status !== "connected") {
        toast(t("连接未就绪"));
        return;
      }
      const existing = modelRef.current.tabs.find(
        (item) =>
          item.kind === "designer" &&
          item.creating &&
          item.connId === conn.id &&
          (item.namespace ?? null) === (namespace ?? null),
      );
      if (existing) {
        dispatch({ type: "selectTab", id: existing.id });
        return;
      }
      const alter = alterCapabilitiesOf(modelRef.current.drivers, conn.driver);
      if (!alter.supported) {
        toast(t("{0} 不支持编辑表结构", { 0: conn.driver }));
        return;
      }
      const id = nextTabId.current;
      nextTabId.current += 1;
      dispatch({
        type: "newTab",
        tab: {
          id,
          kind: "designer",
          title: t("新建表"),
          connId: conn.id,
          sql: "",
          running: false,
          results: [],
          activeResult: 0,
          namespace,
          table: "",
          creating: true,
          page: 1,
          pageSize: DEFAULT_PAGE_SIZE,
        },
      });
    },
    [guardDirty, toast],
  );

  /** 打开导入向导：先取整库结构，目标表的列与主键都在里面。 */
  const openImport = useCallback(
    async (conn: Conn, namespace: string | null, table?: string) => {
      const cacheKey = `${conn.id}` + "\u0000" + `${namespace ?? ""}`;
      let graph = schemaGraphRef.current.get(cacheKey) ?? null;
      if (!graph) {
        try {
          graph = await api.schemaGraph(conn.id, namespace);
          schemaGraphRef.current.set(cacheKey, graph);
        } catch {
          graph = null;
        }
      }
      setImporter({ conn, namespace, table, graph });
    },
    [],
  );

  /** 「隐藏的对象」对话框。 */
  const [hiddenDialog, setHiddenDialog] = useState<Profile | null>(null);

  /** 正在打开表维护对话框的表。 */
  const [maintenance, setMaintenance] = useState<{
    conn: Conn;
    namespace: string | null;
    table: string;
    kind: string;
    /** 库级维护（整库 ANALYZE / VACUUM / REINDEX）。 */
    scope?: "table" | "database";
  } | null>(null);

  /** 正在查看概要的 MongoDB 集合。 */
  const [collectionInfo, setCollectionInfo] = useState<{
    conn: Conn;
    namespace: string | null;
    collection: string;
  } | null>(null);

  /** 隐藏对象：把键并进连接配置，目录仍保留，随时可恢复。 */
  const hideObjects = useCallback(
    (conn: Conn, namespace: string | null, names: string[]) => {
      const profile = modelRef.current.profiles.find(
        (item) => item.id === conn.profileId,
      );
      if (!profile) return;
      const next = Array.from(
        new Set([
          ...(profile.hiddenObjects ?? []),
          ...names.map((name) => objectFilterKey(namespace, name)),
        ]),
      );
      void api
        .setProfileHidden(profile.id, next)
        .then(() => api.listProfiles())
        .then((profiles) => dispatch({ type: "setProfiles", profiles }))
        .catch((error) => toast(String(error)));
    },
    [toast],
  );

  /** 恢复隐藏对象：传空数组以外的键集合。 */
  const restoreHidden = useCallback(
    (profile: Profile, keys: string[]) => {
      const remove = new Set(keys);
      const next = (profile.hiddenObjects ?? []).filter(
        (key) => !remove.has(key),
      );
      void api
        .setProfileHidden(profile.id, next)
        .then(() => api.listProfiles())
        .then((profiles) => {
          dispatch({ type: "setProfiles", profiles });
          setHiddenDialog(
            profiles.find((item) => item.id === profile.id) ?? null,
          );
        })
        .catch((error) => toast(String(error)));
    },
    [toast],
  );

  /** 导入向导里的目标表清单：列与主键来自整库结构。 */
  const importTables = useMemo<ImportTargetTable[]>(() => {
    if (!importer) return [];
    if (!importer.graph) return [];
    return importer.graph.tables
      .filter((table) => table.kind === "table")
      .map((table) => ({
        name: table.name,
        columns: table.columns.map((column) => ({
          name: column.name,
          typeName: column.typeName,
        })),
        primaryKey: table.primaryKey,
      }));
  }, [importer]);

  /** 执行导入：新建表 → 文件走后端 / 粘贴文本走前端分块。 */
  const runImport = useCallback(
    async (request: ImportRequest) => {
      if (!importer) return;
      const { conn, namespace } = importer;
      if (request.createModel) {
        await api.createTable(conn.id, request.createModel);
        schemaGraphRef.current.delete(`${conn.id}` + "\u0000" + `${namespace ?? ""}`);
      }
      if (request.path) {
        const stats = await api.importCsvFile({
          connId: conn.id,
          table: request.table,
          namespace,
          path: request.path,
          delimiter: request.delimiter,
          hasHeader: request.hasHeader,
          strategy: request.strategy,
        });
        toast(
          stats.failed > 0
            ? t("已导入 {0} 行，失败 {1} 行", {
                0: stats.rows,
                1: stats.failed,
              })
            : t("已导入 {0} 行", { 0: stats.rows }),
        );
      } else if (request.rows && request.rows.length > 0) {
        const targetInfo = importTables.find(
          (table) => table.name === request.table,
        );
        const columns = request.createModel
          ? request.createModel.columns.map((column) => ({
              name: column.name,
              typeName: column.typeName,
            }))
          : (targetInfo?.columns ?? []);
        const primaryKey = request.createModel
          ? (request.createModel.primaryKey?.columns ?? [])
          : (targetInfo?.primaryKey ?? []);
        const statements = insertStatements(
          request.rows,
          {
            driver: conn.driver,
            namespace,
            table: request.table,
            columns,
            primaryKey,
          },
          request.strategy,
        );
        // 分块交给会话：一次拼几千条语句会撑大 IPC 与后端队列。
        for (let index = 0; index < statements.length; index += 200) {
          await api.execute(
            conn.id,
            statements.slice(index, index + 200).join(";\n"),
            1,
          );
        }
        toast(t("已导入 {0} 行", { 0: request.rows.length }));
      }
      void api.schema(conn.id, namespace).catch(() => {});
      void api.catalog(conn.id, namespace).catch(() => {});
    },
    [importer, importTables, toast],
  );

  const txAction = useCallback(
    async (action: "begin" | "commit" | "rollback") => {
      const current = modelRef.current;
      const tab = current.tabs.find((item) => item.id === current.activeTab);
      if (!tab) return;
      try {
        if (action === "begin") await api.beginTx(tab.connId);
        else if (action === "commit") await api.commitTx(tab.connId);
        else await api.rollbackTx(tab.connId);
      } catch (error) {
        toast(String(error));
      }
    },
    [toast],
  );

/** 表设计器结构模型的缓存键。 */
function designerKey(
  connId: string,
  namespace: string | null | undefined,
  table: string | null | undefined,
): string {
  return `${connId}:${namespace ?? ""}:${table ?? ""}`;
}

/**
 * 释放一个标签页持有的分块结果集。
 *
 * 分块结果的行数据在后端 `ResultStore` 里，前端只拿 id。
 * 标签页关闭时不释放，这些行会一直占着内存直到 LRU 淘汰。
 */
function releaseTabResults(tab: Tab | undefined) {
  if (!tab) return;
  for (const result of tab.results) {
    releaseResult(tab.connId, result);
  }
}


  /** 关闭前的确认：运行中的查询、未保存的 SQL、未保存的网格修改。 */
  const confirmCloseTabs = useCallback(
    async (ids: number[]): Promise<boolean> => {
      const current = modelRef.current;
      const activeId = current.activeTab;
      if (activeId !== null && ids.includes(activeId) && !(await guardDirty())) {
        return false;
      }
      for (const id of ids) {
        const tab = current.tabs.find((item) => item.id === id);
        if (!tab) continue;
        if (tab.running) {
          const choice = await choose(
            t("关闭标签页"),
            t("「{0}」正在执行查询，关闭会取消它。", { 0: tab.title }),
            [
              { id: "close", label: t("关闭"), danger: true },
              { id: "cancel", label: t("取消") },
            ],
          );
          if (choice !== "close") return false;
        }
        if (dirtyTabsRef.current.has(tab.id) && !savedTabsRef.current.has(tab.id)) {
          const ok = await confirmDialog(
            t("「{0}」有未保存的数据修改，关闭会丢弃这些修改。", {
              0: tab.title,
            }),
            {
              title: t("关闭标签页"),
              kind: "warning",
              okLabel: t("关闭"),
              cancelLabel: t("取消"),
            },
          );
          if (!ok) return false;
        }
        if (tab.sqlDirty) {
          const choice = await choose(
            t("未保存的 SQL"),
            t("「{0}」有未保存的修改。", { 0: tab.title }),
            [
              { id: "save", label: t("保存"), primary: true },
              { id: "discard", label: t("放弃修改"), danger: true },
              { id: "cancel", label: t("取消") },
            ],
          );
          if (choice === "cancel") return false;
          if (choice === "save" && !(await saveTabSql(tab))) return false;
        }
      }
      return true;
    },
    [choose, guardDirty, saveTabSql],
  );

  const closeTab = useCallback(
    async (id: number) => {
      if (!(await confirmCloseTabs([id]))) return;
      // 关标签前释放它持有的分块结果集：后端有 LRU 兜底，
      // 但主动释放能让大结果更快还给系统。
      releaseTabResults(modelRef.current.tabs.find((tab) => tab.id === id));
      dispatch({ type: "closeTab", id });
      savedTabsRef.current.delete(id);
      setDirtyTabs((previous) => {
        if (!previous.has(id)) return previous;
        const next = new Set(previous);
        next.delete(id);
        return next;
      });
    },
    [confirmCloseTabs],
  );

  const closeTabs = useCallback(
    async (ids: number[]) => {
      if (!(await confirmCloseTabs(ids))) return;
      // 批量关闭同样要释放。
      for (const id of ids) {
        releaseTabResults(modelRef.current.tabs.find((tab) => tab.id === id));
      }
      dispatch({ type: "closeTabs", ids });
      setDirtyTabs((previous) => {
        const next = new Set(previous);
        for (const id of ids) next.delete(id);
        return next;
      });
    },
    [confirmCloseTabs],
  );

  /**
   * 关窗口前的确认。有未保存内容时阻止默认关闭，逐个确认后再关一次；
   * `closingRef` 挡住第二次事件，避免又弹一遍。
   */
  const closingRef = useRef(false);
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let disposed = false;
    void import("./platform/window").then(async ({ getCurrentWindow }) => {
      if (disposed) return;
      unlisten = await getCurrentWindow().onCloseRequested((event) => {
        if (closingRef.current) return;
        const current = modelRef.current;
        const needsAttention = current.tabs.some(
          (tab) =>
            tab.running || tab.sqlDirty || dirtyTabsRef.current.has(tab.id),
        );
        if (!needsAttention) return;
        event.preventDefault();
        void (async () => {
          const ids = current.tabs.map((tab) => tab.id);
          if (!(await confirmCloseTabs(ids))) return;
          closingRef.current = true;
          await getCurrentWindow().close();
        })();
      });
    });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [confirmCloseTabs]);

  const selectTab = useCallback(
    async (id: number) => {
      if (id === modelRef.current.activeTab) return;
      if (!(await guardDirty())) return;
      dispatch({ type: "selectTab", id });
    },
    [guardDirty],
  );

  /** 真正提交表更改（预览确认之后）。 */
  const applyTableChangesNow = useCallback((tab: Tab, changes: TableChanges) => {
    if (!tab.table) return;
    dispatch({ type: "startApply", tabId: tab.id });
    applyingRef.current.set(tab.connId, tab.id);
    void api
      .applyTableChanges(tab.connId, tab.namespace ?? null, tab.table, changes)
      .catch((error) => {
        applyingRef.current.delete(tab.connId);
        dispatch({
          type: "finishApply",
          tabId: tab.id,
          message: String(error),
        });
      });
  }, []);

  /** 保存前的 SQL 预览；null 表示不显示。 */
  const [savePreview, setSavePreview] = useState<{
    tab: Tab;
    changes: TableChanges;
    statements: string[];
  } | null>(null);

  /**
   * 保存表更改：默认先取 SQL 预览，确认后再执行。生产连接始终预览；
   * 设置里可以关掉普通连接的预览。
   */
  const saveTableChanges = useCallback(
    async (tab: Tab, changes: TableChanges) => {
      if (!tab.table) return;
      const conn = modelRef.current.conns[tab.connId];
      const profile = modelRef.current.profiles.find(
        (item) => item.id === conn?.profileId,
      );
      const production = isProductionConnection(profile);
      const policy = connectionTypePolicy(profile?.connectionType ?? "");
      if (policy?.confirmSave) {
        const ok = await askConfirm({
          id: "confirmSave",
          title: t("保存数据修改"),
          message: t("该连接类型设置了「保存数据修改前确认」，继续保存吗？"),
          confirmLabel: t("保存"),
        });
        if (!ok) return;
      }
      const preview =
        production ||
        appSettingsRef.current?.query.previewTableChanges !== false;
      if (!preview) {
        applyTableChangesNow(tab, changes);
        return;
      }
      try {
        const statements = await api.previewTableChanges(
          tab.connId,
          tab.namespace ?? null,
          tab.table,
          changes,
        );
        setSavePreview({ tab, changes, statements });
      } catch (error) {
        toast(String(error));
      }
    },
    [applyTableChangesNow, toast],
  );

  /** 网格选中行变化：只记在 ref 里，导出对话框打开时读。 */
  const handleGridSelection = useCallback((rows: number[]) => {
    gridSelectionRef.current = rows;
  }, []);

  /**
   * 打开发出对话框。`format` 是菜单里点的那一项，对话框打开时预选它。
   */
  const openExport = useCallback(
    (format: ExportRequest["format"]) => {
      if (!currentResultOf(modelRef.current)) {
        toast(t("没有可导出的结果"));
        return;
      }
      setExportFormat(format);
    },
    [toast],
  );

  /**
   * 按导出对话框的选项写文件。
   *
   * 分块结果只加载了一部分行：要导出全部时先把剩下的取完，否则会少数据。
   */
  const runExport = useCallback(
    async (request: ExportRequest) => {
      setExportFormat(null);
      const current = modelRef.current;
      const found = currentResultOf(current);
      if (!found) {
        toast(t("没有可导出的结果"));
        return;
      }
      const tab = current.tabs.find((item) => item.id === current.activeTab);
      const conn = tab ? current.conns[tab.connId] : undefined;
      let result = found;
      if (found.chunked) {
        // 分块结果的行不在 `result.rows` 里：无论导出全部还是选中行，
        // 都要先把行取全，否则选中的行号会对到空行上。
        const all = await collectAllRows(found);
        result = { ...found, rows: all };
      }
      const rows =
        request.rows === "selected"
          ? gridSelectionRef.current
          : result.rows.map((_, index) => index);
      const columns = request.columns;
      if (rows.length === 0 || columns.length === 0) {
        toast(t("没有可导出的结果"));
        return;
      }
      const extension =
        request.format === "markdown"
          ? "md"
          : request.format === "html"
            ? "html"
            : request.format === "sql"
              ? "sql"
              : request.format;
      const path = await saveDialog({
        defaultPath: `result.${extension}`,
        filters: [
          {
            name:
              request.format === "markdown"
                ? "Markdown"
                : request.format === "sql"
                  ? "SQL"
                  : request.format.toUpperCase(),
            extensions: [extension],
          },
        ],
      });
      if (!path) return;
      const options = {
        header: request.header,
        nullText: request.nullText,
        delimiter: request.delimiter,
        quote: '"',
        escapeFormulas: request.escapeFormulas,
        bom: request.bom,
      };
      try {
        if (request.format === "xlsx") {
          await api.exportXlsx(
            path,
            "Result",
            columns.map((column) => result.columns[column].name),
            rows.map((row) =>
              columns.map((column) => result.rows[row]?.[column] ?? null),
            ),
          );
        } else if (request.format === "sql") {
          const table = tab?.kind === "table" ? tab.table : undefined;
          await api.saveTextFile(
            path,
            toInsertSql(
              result,
              table ?? "result",
              { rows, columns },
              {
                rowsPerStatement: request.rowsPerStatement,
                conflict: request.conflict,
              },
              conn?.driver ?? "",
            ),
          );
        } else if (request.format === "html") {
          await api.saveTextFile(
            path,
            toHtml(result, { rows, columns }, options),
          );
        } else {
          await api.saveTextFile(
            path,
            exportText(result, request.format, { rows, columns }, options),
          );
        }
        toast(t("已导出到 {0}", { 0: path }));
        const open = await confirmDialog(
          t("已导出到 {0}。要打开所在文件夹吗？", { 0: path }),
          {
            title: t("导出完成"),
            okLabel: t("打开所在文件夹"),
            cancelLabel: t("关闭"),
            kind: "info",
          },
        );
        if (open) {
          await api.showInFolder(path).catch((error) => toast(String(error)));
        }
      } catch (error) {
        toast(String(error));
      }
    },
    [toast],
  );

  /**
   * 导出 SQL：结构 + 数据 → .sql 脚本。
   *
   * 对应「转储 SQL 文件」：
   * 先选路径，再由会话线程读库生成脚本，结果通过 `dumpDone` 事件回来。
   */
  /** 表结构变化后刷新侧边栏与对象列表（删表 / 改名都会影响两者）。 */
  const refreshAfterSchemaChange = useCallback(
    (conn: Conn, namespace: string | null) => {
      const key = namespace ?? "";
      void api.schema(conn.id, namespace).catch(() => {});
      // 结构目录缓存也失效：补全不该再给出已经删掉的表。
      void api.catalog(conn.id, namespace).catch(() => {});
      void key;
    },
    [],
  );

  /**
   * 导出整个数据库为 SQL 脚本。
   *
   * 对应对象树里数据库节点右键的「转储 SQL 文件」——
   * 导出的是**整个库**，不是在查询结果上另存。
   *
   * `mode` 决定带不带数据：只迁表结构时不必把几百万行读出来。
   */
  const exportDatabase = useCallback(
    async (conn: Conn, namespace: string | null, mode: DumpMode) => {
      if (conn.status !== "connected") {
        toast(t("连接未就绪"));
        return;
      }
      const base = `${conn.name}${namespace ? `-${namespace}` : ""}`;
      // 文件名带后缀，避免同一个库的两种导出互相覆盖。
      const suggested = `${base}${mode === "schema" ? "-schema" : ""}.sql`;
      let path: string | null = null;
      try {
        path = await saveDialog({
          defaultPath: suggested,
          filters: [{ name: "SQL", extensions: ["sql"] }],
        });
      } catch (error) {
        toast(String(error));
        return;
      }
      if (!path) return;
      const input: DumpInput = dumpInputFor(namespace, mode);
      // 先开进度弹窗（0%），后续由 dumpProgress 事件推进。
      setDumpProgress({
        connId: conn.id,
        path,
        source: `${conn.name} / ${namespaceLabel(namespace ?? "")}`,
        tablesDone: 0,
        tablesTotal: 0,
        rowsDone: 0,
        current: "",
        phase: "readingCatalog",
        startedAt: Date.now(),
        done: null,
      });
      try {
        await api.dumpSqlFile(conn.id, path, input);
      } catch (error) {
        // 命令都没发出去：直接让弹窗进入失败态，用户看到原因后可以关闭。
        setDumpProgress((previous) =>
          previous && previous.connId === conn.id
            ? { ...previous, done: { ok: false, message: String(error) } }
            : previous,
        );
      }
    },
    [toast],
  );

  /**
   * 运行 SQL 文件：直接跑进目标库。
   *
   * 对应数据库节点右键的「运行 SQL 文件」。
   *
   * 两条关键差异（都是大文件导入卡死的直接原因）：
   * 1. 文件由**后端**读盘执行，内容不进 webview——原来是把整份文件读成
   *    一个字符串塞进查询编辑器，几百 MB 的脚本在渲染进程里要驻留
   *    多份副本，直接 Out of Memory。
   * 2. 逐条流式执行、只回传进度，不把每条语句的结果集搬回界面。
   */
  const importDatabase = useCallback(
    async (conn: Conn, namespace: string | null) => {
      if (conn.status !== "connected") {
        toast(t("连接未就绪"));
        return;
      }
      let path: string | null = null;
      try {
        path = await openDialog({
          title: t("运行 SQL 文件到 {0}", { 0: namespaceLabel(namespace ?? "") }),
          multiple: false,
          directory: false,
          filters: [{ name: "SQL", extensions: ["sql"] }],
        });
      } catch (error) {
        toast(String(error));
        return;
      }
      if (!path) return;

      // 脚本可能包含 DROP / TRUNCATE，直接执行前先确认一次。
      const target = namespaceLabel(namespace ?? "") || t("当前库");
      const confirmed = await confirmDialog(
        t("将把脚本执行到「{0}」，脚本里的 DROP / TRUNCATE 会直接生效且无法撤销。\n\n要继续吗？", { 0: target }),
        {
          title: t("运行 SQL 文件"),
          kind: "warning",
          okLabel: t("执行"),
          cancelLabel: t("取消"),
        },
      );
      if (!confirmed) return;

      const name = path.split(/[\/]/).pop() ?? path;
      scriptFailuresRef.current = [];
      setScriptDone(null);
      // 先开弹窗（0%），后续由 scriptProgress 事件推进。
      setScriptProgress({
        connId: conn.id,
        path,
        source: `${conn.name} / ${target}`,
        statementsDone: 0,
        bytesDone: 0,
        bytesTotal: 0,
        line: 1,
        failed: 0,
        cancelling: false,
        startedAt: Date.now(),
        failures: [],
      });
      try {
        await api.runSqlFile(conn.id, {
          path,
          namespace,
          // 默认遇错即停：导入中途出错继续跑
          // 往往只会制造更难排查的半成品状态。
          continueOnError: false,
        });
      } catch (error) {
        // 命令都没发出去：让弹窗进入失败态。
        setScriptDone({ ok: false, message: t("无法启动导入：{0}", { 0: String(error) }) });
        toast(t("无法运行 {0}：{1}", { 0: name, 1: String(error) }));
      }
    },
    [toast],
  );

  /** 新建数据库 / 模式（`acNewDatabase`）。 */
  const newDatabase = useCallback(
    (conn: Conn) => {
      setPrompt({
        title: t("新建数据库"),
        description:
          conn.driver === "postgres"
            ? t("PostgreSQL 的对象树是 schema，这里新建一个 schema。")
            : t("新数据库建好后会出现在左侧连接树里。"),
        confirmLabel: t("创建"),
        fields: [
          {
            key: "name",
            label: t("数据库名"),
            placeholder: t("例如 app_prod"),
          },
          {
            key: "charset",
            label: t("字符集（可选）"),
            placeholder: t("例如 utf8mb4"),
            hint:
              conn.driver === "mysql"
                ? t("留空使用服务端默认；中文建议 utf8mb4。")
                : t("该驱动可能忽略此项。"),
          },
        ],
        onSubmit: async (values) => {
          const name = (values.name ?? "").trim();
          if (!name) return t("数据库名不能为空");
          if (!/^[A-Za-z_][A-Za-z0-9_$]*$/.test(name)) {
            return t("数据库名只能包含字母、数字、下划线和 $，且不能以数字开头");
          }
          try {
            await api.createNamespace(
              conn.id,
              name,
              (values.charset ?? "").trim() || undefined,
            );
            setPrompt(null);
            toast(t("已创建数据库 {0}", { 0: name }));
            refreshNamespaces(conn);
            return null;
          } catch (error) {
            return String(error);
          }
        },
      });
    },
    [refreshNamespaces, toast],
  );

  /** 删除数据库 / 模式（`acDropDatabase`）—— 破坏性操作，必须二次确认。 */
  const dropDatabase = useCallback(
    async (conn: Conn, namespace: string | null) => {
      const label = namespaceLabel(namespace ?? "");
      const confirmed = await confirmDialog(
        t("确定要删除数据库「{0}」吗？\n\n这会永久删除该库下的所有表和数据，无法撤销。", { 0: label }),
        { title: t("删除数据库"), kind: "warning" },
      );
      if (!confirmed) return;
      try {
        await api.dropNamespace(conn.id, namespace ?? "");
        toast(t("已删除数据库 {0}", { 0: label }));
        refreshNamespaces(conn);
      } catch (error) {
        toast(String(error));
      }
    },
    [refreshNamespaces, toast],
  );

  /** 重命名数据库 / 模式。 */
  const renameDatabase = useCallback(
    (conn: Conn, namespace: string | null) => {
      const from = namespace ?? "";
      setPrompt({
        title: t("重命名数据库"),
        description:
          conn.driver === "mysql"
            ? t("MySQL 没有 RENAME DATABASE，会按「建新库 → 搬表 → 删旧库」执行。")
            : undefined,
        confirmLabel: t("重命名"),
        fields: [
          { key: "from", label: t("当前名称"), value: from, readOnly: true },
          { key: "to", label: t("新名称"), value: from },
        ],
        onSubmit: async (values) => {
          const to = (values.to ?? "").trim();
          if (!to) return t("新名称不能为空");
          if (to === from) return t("新名称与当前名称相同");
          if (!/^[A-Za-z_][A-Za-z0-9_$]*$/.test(to)) {
            return t("名称只能包含字母、数字、下划线和 $，且不能以数字开头");
          }
          try {
            await api.renameNamespace(conn.id, from, to);
            setPrompt(null);
            toast(t("已重命名为 {0}", { 0: to }));
            refreshNamespaces(conn);
            return null;
          } catch (error) {
            return String(error);
          }
        },
      });
    },
    [refreshNamespaces, toast],
  );

  /** 重命名表 / 视图（`acRenameTableChild`）。 */
  const renameTable = useCallback(
    (conn: Conn, namespace: string | null, table: string) => {
      setPrompt({
        title: t("重命名表"),
        confirmLabel: t("重命名"),
        fields: [
          { key: "from", label: t("当前名称"), value: table, readOnly: true },
          { key: "to", label: t("新名称"), value: table },
        ],
        onSubmit: async (values) => {
          const to = (values.to ?? "").trim();
          if (!to) return t("新名称不能为空");
          if (to === table) return t("新名称与当前名称相同");
          setPrompt(null);
          setSqlPreview({
            title: t("重命名表"),
            sql: renameTableSql(conn.driver, namespace, table, to),
            confirmLabel: t("重命名"),
            onConfirm: async () => {
              setSqlPreview((previous) =>
                previous ? { ...previous, busy: true } : previous,
              );
              try {
                await api.renameTable(conn.id, namespace, table, to);
                setSqlPreview(null);
                toast(t("已重命名为 {0}", { 0: to }));
                refreshAfterSchemaChange(conn, namespace);
              } catch (error) {
                setSqlPreview(null);
                toast(String(error));
              }
            },
          });
          return null;
        },
      });
    },
    [refreshAfterSchemaChange, toast],
  );

  /**
   * 复制表 / 视图（结构 + 数据）。
   *
   * 默认带数据；目标名取「原名_copy」，已存在时自动加序号，
   * 避免复制到一半因为重名失败。多个源表逐个复制，失败的汇总报告。
   */
  const duplicateTables = useCallback(
    async (
      conn: Conn,
      namespace: string | null,
      names: string[],
      withData: boolean,
    ) => {
      if (names.length === 0) return;
      const existing = new Set(
        (conn.tables[namespace ?? ""] ?? []).map((table) =>
          table.name.toLowerCase(),
        ),
      );
      /** 生成不冲突的新名字：`x` → `x_copy` → `x_copy2` → … */
      const uniqueName = (base: string): string => {
        let candidate = `${base}_copy`;
        let index = 2;
        while (existing.has(candidate.toLowerCase())) {
          candidate = `${base}_copy${index}`;
          index += 1;
        }
        existing.add(candidate.toLowerCase());
        return candidate;
      };

      const created: string[] = [];
      const failures: string[] = [];
      for (const name of names) {
        const target = uniqueName(name);
        try {
          await api.duplicateTable(conn.id, namespace, name, target, withData);
          created.push(target);
        } catch (error) {
          failures.push(`${name}：${String(error)}`);
        }
      }

      if (created.length > 0) {
        toast(
          withData
            ? t("已复制 {0} 个对象（含数据）：{1}", { 0: created.length, 1: created.join(", ") })
            : t("已复制 {0} 个对象（仅结构）", { 0: created.length }),
        );
        refreshAfterSchemaChange(conn, namespace);
      }
      if (failures.length > 0) {
        toast(t("复制失败 {0} 个：{1}", { 0: failures.length, 1: failures[0] }));
      }
    },
    [refreshAfterSchemaChange, toast],
  );

  /** 真正执行删除（预览确认后调用）。 */
  const runDrop = useCallback(
    async (
      conn: Conn,
      namespace: string | null,
      targets: { name: string; kind: string }[],
    ) => {
      const label = namespaceLabel(namespace ?? "");
      const result = await new Promise<{
        dropped: string[];
        failed: { name: string; message: string }[];
      }>((resolve) => {
        dropPendingRef.current.set(conn.id, resolve);
        void api
          .dropTable(conn.id, namespace, targets)
          .catch((error) => {
            // 命令没投递出去（会话已关闭等）：直接按全部失败处理。
            dropPendingRef.current.delete(conn.id);
            resolve({
              dropped: [],
              failed: targets.map((target) => ({
                name: target.name,
                message: String(error),
              })),
            });
          });
      });

      // 删掉的先刷新：失败的那些还在，列表要反映真实状态。
      if (result.dropped.length > 0) {
        refreshAfterSchemaChange(conn, namespace);
      }
      if (result.failed.length === 0) {
        toast(
          result.dropped.length === 1
            ? t("已删除 {0}{1}", { 0: label ? `${label}.` : "", 1: result.dropped[0] })
            : t("已删除 {0} 个对象", { 0: result.dropped.length }),
        );
        return;
      }
      // 失败原因逐条带出来：外键引用和锁等待的处理办法完全不同，
      // 只报「失败了」用户没法判断下一步。
      const detail = result.failed
        .slice(0, 3)
        .map((failure) => `${failure.name}：${failure.message}`)
        .join("；");
      const more =
        result.failed.length > 3 ? t(" 等 {0} 个", { 0: result.failed.length }) : "";
      toast(
        result.dropped.length > 0
          ? t("已删除 {0} 个，失败 {1} 个{2}——{3}", { 0: result.dropped.length, 1: result.failed.length, 2: more, 3: detail })
          : t("删除失败{0}——{1}", { 0: more, 1: detail }),
      );
    },
    [refreshAfterSchemaChange, toast],
  );

  /**
   * 删除表 / 视图：先弹 SQL 预览，并列出引用它们的外键。
   *
   * 批量时一次确认（对话框列出全部表名），不是逐个弹框。
   */
  const dropTable = useCallback(
    async (
      conn: Conn,
      namespace: string | null,
      targets: { name: string; kind: string }[],
    ) => {
      if (targets.length === 0) return;
      const names = new Set(targets.map((target) => target.name));
      let references: string[] = [];
      try {
        const cacheKey = `${conn.id}\u0000${namespace ?? ""}`;
        let graph = schemaGraphRef.current.get(cacheKey);
        if (!graph) {
          graph = await api.schemaGraph(conn.id, namespace);
          schemaGraphRef.current.set(cacheKey, graph);
        }
        references = graph.foreignKeys
          .filter((fk) => names.has(fk.refTable) && !names.has(fk.table))
          .map(
            (fk) =>
              `${fk.table} (${fk.columns.join(", ")}) → ${fk.refTable} (${fk.refColumns.join(
                ", ",
              )})`,
          );
      } catch {
        // 外键信息读不到不该挡住删除：预览里少一段提示即可。
        references = [];
      }
      setSqlPreview({
        title: t("删除对象"),
        sql: dropTableSql(conn.driver, namespace, targets),
        warning:
          references.length > 0
            ? t("有 {0} 个外键引用这些对象，删除可能失败。", {
                0: references.length,
              })
            : null,
        details:
          references.length > 0
            ? { title: t("引用它们的外键"), items: references }
            : null,
        confirmLabel: t("删除"),
        onConfirm: async () => {
          setSqlPreview((previous) =>
            previous ? { ...previous, busy: true } : previous,
          );
          try {
            await runDrop(conn, namespace, targets);
          } finally {
            setSqlPreview(null);
          }
        },
      });
    },
    [runDrop, t],
  );

  useEffect(() => {
    if (!sessionsOpen) return;
    const timer = window.setInterval(() => refreshSessions(), 5000);
    return () => window.clearInterval(timer);
  }, [sessionsOpen, refreshSessions]);

  useEffect(() => {
    if (!locksOpen) return;
    const timer = window.setInterval(() => refreshLocks(), 3000);
    return () => window.clearInterval(timer);
  }, [locksOpen, refreshLocks]);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.defaultPrevented) return;
      // 表单控件里的按键归控件自己：否则在筛选框 / 连接对话框里敲
      // Ctrl+W、Ctrl+Q、Esc 会触发全局快捷键（关标签页 / 取消查询）。
      const target = event.target as HTMLElement | null;
      const tag = target?.tagName;
      if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
      const mod = event.ctrlKey || event.metaKey;
      if (mod && event.key === "Enter" && event.shiftKey) {
        // Ctrl+Shift+Enter：执行整个标签页的脚本。
        event.preventDefault();
        runScript();
      } else if (mod && event.key === "Enter") {
        // 焦点不在编辑器里时 CodeMirror 的键位不生效，这里兜住 Ctrl+Enter。
        event.preventDefault();
        runActive();
      } else if (mod && event.key.toLowerCase() === "r") {
        event.preventDefault();
        runActive();
      } else if (mod && event.key.toLowerCase() === "s") {
        // 只在查询标签页、且焦点不在结果网格里时保存 SQL；
        // 网格有自己的一套 Ctrl+S（保存单元格改动）。
        const activeTab = modelRef.current.tabs.find(
          (item) => item.id === modelRef.current.activeTab,
        );
        const inGrid = target?.closest?.(".grid-wrap") != null;
        if (activeTab?.kind === "query" && !inGrid) {
          event.preventDefault();
          void saveSqlFile();
        }
      } else if (event.altKey && event.key.toLowerCase() === "p") {
        // Alt+P：从光标所在语句执行到末尾（与 DBeaver 一致）。
        event.preventDefault();
        runFromCursor();
      } else if (mod && event.key.toLowerCase() === "q" && !(isMac && event.metaKey)) {
        // macOS 的 ⌘Q 是系统退出约定，交给原生 appMenu；Ctrl+Q 与其他平台一致新建查询。
        event.preventDefault();
        newQueryTab();
      } else if (mod && event.key.toLowerCase() === "w") {
        event.preventDefault();
        const id = modelRef.current.activeTab;
        if (id !== null) closeTab(id);
      } else if (event.key === "F5") {
        event.preventDefault();
        refreshActive();
      } else if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "f") {
        // Ctrl+F 打开查找面板（仅查询标签页）。
        const tab = modelRef.current.tabs.find(
          (item) => item.id === modelRef.current.activeTab,
        );
        if (tab?.kind === "query") {
          event.preventDefault();
          setFindOpen(true);
        }
      } else if (event.key === "Escape") {
        // 焦点模式下的 Esc 已在捕获阶段拦掉，这里只处理普通模式。
        stopActive();
      }
    };
    // F11 / Esc 走捕获阶段：焦点在编辑器里时，CodeMirror 会先消费掉这些键
    // 并阻止冒泡，冒泡阶段的监听永远收不到。捕获阶段先一步处理。
    const onKeyCapture = (event: KeyboardEvent) => {
      if (event.key === "F11") {
        event.preventDefault();
        event.stopPropagation();
        setFocusMode((value) => !value);
      } else if (event.key === "Escape" && focusMode) {
        // 焦点模式下 Esc 只退出全屏，不取消查询。
        event.preventDefault();
        event.stopPropagation();
        setFocusMode(false);
      }
    };
    window.addEventListener("keydown", onKeyCapture, true);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("keydown", onKeyCapture, true);
      window.removeEventListener("keydown", onKey);
    };
  }, [newQueryTab, closeTab, runActive, runFromCursor, runScript, refreshActive, saveSqlFile, stopActive, focusMode, isMac]);

  // macOS 输入框的编辑键：系统菜单不注册编辑加速键（registerAccelerator 不支持
  // mac，注册了会抢走编辑器 / 网格的按键），⌘Z / ⌘X / ⌘C / ⌘V / ⌘A 没有原生
  // Edit 菜单可依赖，这里对焦点控件执行，与右键菜单同一套实现。
  // 编辑器 / 网格 / 对象树各有键位处理，只接管原生输入框；其他平台原生生效，不接管。
  useEffect(() => {
    if (!isMac) return;
    const onInputKey = (event: KeyboardEvent) => {
      if (event.defaultPrevented || !event.metaKey || event.ctrlKey || event.altKey) return;
      if (!isTextField(event.target)) return;
      const command = inputEditCommand(event.key, event.shiftKey);
      if (!command) return;
      event.preventDefault();
      runTextFieldCommand(event.target, command);
    };
    window.addEventListener("keydown", onInputKey);
    return () => window.removeEventListener("keydown", onInputKey);
  }, [isMac]);

  // 浏览器右键菜单在宿主侧已关闭（见 electron/src/main.ts 的 context-menu 处理）。
  // 这里给编辑器和输入框补上应用自己的菜单，其余没接管右键的区域一律吞掉默认行为。
  useEffect(() => {
    const onContextMenu = (event: MouseEvent) => {
      if (event.defaultPrevented) return;
      event.preventDefault();

      // SQL 编辑器：剪切/复制/粘贴走 CodeMirror 的命令，保留多选区语义。
      const editor = editorRef.current?.getView();
      if (editor && event.target instanceof Node && editor.dom.contains(event.target)) {
        const hasSelection = editor.state.selection.ranges.some(
          (range) => !range.empty,
        );
        const items: MenuItem[] = [
          {
            label: t("撤销"),
            disabled: undoDepth(editor.state) === 0,
            onClick: () => editorRef.current?.runCommand("undo"),
          },
          {
            label: t("重做"),
            disabled: redoDepth(editor.state) === 0,
            onClick: () => editorRef.current?.runCommand("redo"),
          },
          { separator: true },
          {
            label: t("剪切"),
            disabled: !hasSelection,
            onClick: () => editorRef.current?.runCommand("cut"),
          },
          {
            label: t("复制"),
            disabled: !hasSelection,
            onClick: () => editorRef.current?.runCommand("copy"),
          },
          {
            label: t("粘贴"),
            onClick: () => editorRef.current?.runCommand("paste"),
          },
          { separator: true },
          {
            label: t("全选"),
            onClick: () => editorRef.current?.runCommand("selectAll"),
          },
          {
            label: t("格式化"),
            onClick: () => editorRef.current?.runCommand("format"),
          },
        ];
        setMenu({ x: event.clientX, y: event.clientY, items });
        return;
      }

      if (!isTextField(event.target)) return;
      setMenu({
        x: event.clientX,
        y: event.clientY,
        items: textFieldMenuItems(event.target),
      });
    };
    // 捕获阶段：先于 React 合成事件执行；组件自己接管时已经 preventDefault，直接放行。
    document.addEventListener("contextmenu", onContextMenu, true);
    return () =>
      document.removeEventListener("contextmenu", onContextMenu, true);
  }, []);

  const activeTab =
    model.tabs.find((tab) => tab.id === model.activeTab) ?? null;
  const activeConn = activeTab
    ? model.conns[activeTab.connId] ?? null
    : null;
  activeConnRef.current = activeConn;
  const ribbonConn =
    activeConn ??
    Object.values(model.conns).find((conn) => conn.status === "connected") ??
    null;
  const editorConn = activeTab?.kind === "query" ? activeConn : null;

  // 反向引用：表数据页加载当前库的外键关系，找出指向这张表的外键。
  // 整库结构可能比较大，按「连接 + 库」缓存，切表时不重复拉。
  useEffect(() => {
    if (activeTab?.kind !== "table" || !activeConn || !activeTab.table) {
      setIncomingRefs([]);
      return;
    }
    const table = activeTab.table;
    const profile = model.profiles.find(
      (item) => item.id === activeConn.profileId,
    );
    const namespace = tabNamespace(
      activeConn,
      activeTab,
      profile?.database ?? "",
    );
    const cacheKey = `${activeConn.id}\u0000${namespace ?? ""}`;
    let cancelled = false;
    const apply = (graph: SchemaGraph) => {
      if (cancelled) return;
      setIncomingRefs(
        graph.foreignKeys
          .filter((fk) => fk.refTable === table)
          .map((fk) => ({
            table: fk.table,
            namespace,
            columns: fk.columns,
            refColumns: fk.refColumns,
            name: fk.name ?? null,
          })),
      );
    };
    const cached = schemaGraphRef.current.get(cacheKey);
    if (cached) {
      apply(cached);
      return;
    }
    void api
      .schemaGraph(activeConn.id, namespace)
      .then((graph) => {
        schemaGraphRef.current.set(cacheKey, graph);
        apply(graph);
      })
      .catch(() => {
        if (!cancelled) setIncomingRefs([]);
      });
    return () => {
      cancelled = true;
    };
  }, [
    activeTab?.id,
    activeTab?.table,
    activeTab?.kind,
    activeConn?.id,
    activeConn?.profileId,
    model.profiles,
  ]);
  /**
   * 哪个标签页的哪条错误已经弹过，键是「标签页 id + 错误文本」。
   *
   * 标签页来回切换时 `activeTab.error` 会重新变成那个旧错误；没有这层
   * 去重，用户早就关掉的弹窗会被一遍遍弹回来。错误被清掉（重新执行、
   * 换页）时对应的键也一并作废，这样同一个错误再次发生还能再弹一次。
   */
  const shownErrorsRef = useRef<Set<string>>(new Set());

  useEffect(() => {
    const tabId = activeTab?.id;
    const message = activeTab?.error;
    if (tabId === undefined) return;
    if (!message) {
      // 这个标签页的错误没了：忘掉它弹过的记录，下次再失败要重新弹。
      const prefix = `${tabId}\u0000`;
      for (const key of Array.from(shownErrorsRef.current)) {
        if (key.startsWith(prefix)) shownErrorsRef.current.delete(key);
      }
      return;
    }
    const key = `${tabId}\u0000${message}`;
    if (shownErrorsRef.current.has(key)) return;
    shownErrorsRef.current.add(key);
    pushError({ kind: "operation", title: t("操作失败"), message });
  }, [activeTab?.id, activeTab?.error, pushError]);
  /**
   * 查询标签页自己的目标库。
   *
   * 对应查询窗口的库/模式下拉：库跟着**标签页**走，
   * 不是跟着连接走。这样开两个窗口查不同的库时，补全与执行互不干扰。
   */
  const editorQueryNamespace = useMemo(() => {
    if (!activeTab || !editorConn) return null;
    const database =
      model.profiles.find((item) => item.id === editorConn.profileId)?.database ?? "";
    return tabNamespace(editorConn, activeTab, database);
  }, [activeTab, editorConn, model.profiles]);
  const editorDefaultSchema = useMemo(() => {
    if (!editorConn) return undefined;
    return defaultSchemaOf(editorQueryNamespace, editorConn.catalog);
  }, [editorQueryNamespace, editorConn?.catalog]);
  /** 当前编辑器命名空间下的表，供按语法位置裁剪候选。 */
  const editorTables = useMemo(() => {
    if (!editorConn) return [];
    const hidden = new Set(
      model.profiles.find((profile) => profile.id === editorConn.profileId)
        ?.hiddenObjects ?? [],
    );
    const visible = (tables: TableCatalog[]) =>
      tables.filter(
        (table) =>
          !hidden.has(objectFilterKey(editorQueryNamespace, table.name)),
      );
    if (editorQueryNamespace && editorConn.catalog[editorQueryNamespace]) {
      return visible(editorConn.catalog[editorQueryNamespace]);
    }
    // 命令式驱动没有表结构；SQL 驱动在目录未加载时退回全部已缓存表。
    if (!isSqlDriver(editorConn.driver)) return [];
    return visible(Object.values(editorConn.catalog).flat());
  }, [
    editorConn?.catalog,
    editorQueryNamespace,
    editorConn?.driver,
    model.profiles,
  ]);
  /** 编辑器用的外键关系：JOIN 候选与 ON 条件补全。与 ER 图共用一份缓存。 */
  const [editorForeignKeys, setEditorForeignKeys] = useState<LspForeignKey[]>([]);
  /** 编辑器所在库的函数 / 存储过程，供补全与 Ctrl+点击跳定义。 */
  const [editorRoutines, setEditorRoutines] = useState<Routine[]>([]);
  useEffect(() => {
    if (!editorConn || !isSqlDriver(editorConn.driver)) {
      setEditorForeignKeys([]);
      setEditorRoutines([]);
      return;
    }
    const connId = editorConn.id;
    const namespace = editorDefaultSchema ?? null;
    const cacheKey = `${connId}\u0000${namespace ?? ""}`;
    let cancelled = false;
    const applyGraph = (graph: SchemaGraph) => {
      if (cancelled) return;
      setEditorForeignKeys(
        graph.foreignKeys.map((fk) => ({
          table: fk.table,
          columns: fk.columns,
          refTable: fk.refTable,
          refColumns: fk.refColumns,
        })),
      );
    };
    const cached = schemaGraphRef.current.get(cacheKey);
    if (cached) {
      applyGraph(cached);
    } else {
      void api
        .schemaGraph(connId, namespace)
        .then((graph) => {
          schemaGraphRef.current.set(cacheKey, graph);
          applyGraph(graph);
        })
        .catch(() => {
          if (!cancelled) setEditorForeignKeys([]);
        });
    }
    void api
      .routines(connId, namespace)
      .then((list) => {
        if (!cancelled) setEditorRoutines(list);
      })
      .catch(() => {
        // 该驱动没有函数目录（SQLite）或还没准备好：补全少一类，不影响编辑。
        if (!cancelled) setEditorRoutines([]);
      });
    return () => {
      cancelled = true;
    };
  }, [editorConn?.id, editorConn?.driver, editorDefaultSchema]);
  /** 设计器所在库的整库结构：外键页要拿每张表的主键当可选引用键。 */
  const [designerGraph, setDesignerGraph] = useState<SchemaGraph | null>(null);
  useEffect(() => {
    if (activeTab?.kind !== "designer" || !activeConn) {
      setDesignerGraph(null);
      return;
    }
    const namespace = activeTab.namespace ?? null;
    const cacheKey = `${activeConn.id}\u0000${namespace ?? ""}`;
    const cached = schemaGraphRef.current.get(cacheKey);
    if (cached) {
      setDesignerGraph(cached);
      return;
    }
    let cancelled = false;
    void api
      .schemaGraph(activeConn.id, namespace)
      .then((graph) => {
        schemaGraphRef.current.set(cacheKey, graph);
        if (!cancelled) setDesignerGraph(graph);
      })
      .catch(() => {
        if (!cancelled) setDesignerGraph(null);
      });
    return () => {
      cancelled = true;
    };
  }, [activeTab?.kind, activeTab?.namespace, activeConn?.id]);

  /** 表设计器外键页的可引用表与键（主键来自整库结构）。 */
  const designerReferenceTables = useMemo<ReferenceTable[]>(() => {
    if (!activeConn || activeTab?.kind !== "designer") return [];
    if (designerGraph) {
      return designerGraph.tables
        .filter((table) => table.kind === "table")
        .map((table) => ({
          name: table.name,
          keys:
            table.primaryKey.length > 0
              ? [{ name: t("主键"), columns: table.primaryKey }]
              : [],
        }));
    }
    const namespace = activeTab.namespace ?? null;
    const catalog =
      activeConn.catalog[namespace ?? ""] ??
      Object.values(activeConn.catalog).flat();
    return catalog
      .filter((table) => table.kind === "table")
      .map((table) => {
        const primary = table.columns
          .filter((column) => column.primaryKey)
          .map((column) => column.name);
        return {
          name: table.name,
          keys:
            primary.length > 0
              ? [{ name: t("主键"), columns: primary }]
              : [],
        };
      });
  }, [activeConn?.catalog, activeTab?.kind, activeTab?.namespace, designerGraph]);
  /** 当前查询标签页的输入语言（SQL / Redis 命令 / Mongo JSON）。 */
  const activeLanguage = queryLanguageOf(activeConn?.driver ?? "");
  /** 当前方言可用的片段（内置 + 用户），对应 `FShowDiffConnTypeSnippets`。 */
  const editorSnippets = useMemo(
    () =>
      snippetsFor(
        [...PRESET_SNIPPETS, ...userSnippets],
        editorConn?.driver ?? "sqlite",
      ),
    [editorConn?.driver, userSnippets],
  );
  const activeResult = currentResultOf(model);
  /**
   * AI 面板的上下文：跟随当前标签页；没有标签页时跟随选中的连接。
   * AI 面板挂在主窗口最右侧，不再占用编辑器旁边的辅助面板。
   */
  const aiConn = activeConn ?? ribbonConn;
  const aiNamespace = useMemo(() => {
    if (!aiConn) return null;
    const database =
      model.profiles.find((profile) => profile.id === aiConn.profileId)?.database ?? "";
    return activeTab
      ? tabNamespace(aiConn, activeTab, database)
      // 没有标签页时也要按驱动取默认库：SQLite 的 database 是文件路径，
      // 直接当 namespace 会让 AI 工具去查一张叫路径的表。
      : defaultQueryNamespace(aiConn, database);
  }, [aiConn, activeTab, model.profiles]);
  const aiCatalog = useMemo(() => {
    if (!aiConn) return [];
    return aiNamespace
      ? (aiConn.catalog[aiNamespace] ?? [])
      : Object.values(aiConn.catalog).flat();
  }, [aiConn, aiNamespace]);
  const aiSql = activeTab?.kind === "query" ? activeTab.sql : "";
  const aiResultContext = activeResult
    ? {
        rows: activeResult.chunked?.total ?? activeResult.rows.length,
        columns: activeResult.columns.map((column) => column.name),
        truncated: Boolean(activeResult.truncated),
      }
    : null;

  /** AI 生成的 SQL：查询页直接插入；其它页新开一个查询标签页。 */
  const insertAiSql = (text: string) => {
    if (activeTab?.kind === "query") {
      editorRef.current?.insertSnippet(text);
      return;
    }
    if (aiConn) {
      void openQueryTab(aiConn.id, text, t("AI 查询"), false, aiNamespace);
    }
  };
  const replaceAiSql = (text: string) => {
    if (activeTab?.kind === "query") {
      dispatch({ type: "setSql", id: activeTab.id, sql: text });
      editorRef.current?.replaceAll(text);
      return;
    }
    if (aiConn) {
      void openQueryTab(aiConn.id, text, t("AI 查询"), false, aiNamespace);
    }
  };
  const runAiSql = (text: string) => {
    if (activeTab?.kind === "query" && aiConn) {
      dispatch({ type: "setSql", id: activeTab.id, sql: text });
      // 编辑器只在切换标签时同步外部文本，这里必须显式替换，
      // 否则执行的 SQL 与屏幕上显示的（旧）SQL 不是同一份。
      editorRef.current?.replaceAll(text);
      void runSql(aiConn.id, activeTab.id, text);
      return;
    }
    if (aiConn) {
      void openQueryTab(aiConn.id, text, t("AI 查询"), true, aiNamespace);
    }
  };

  /** 把当前语句包成 COUNT 再执行；只对查询类语句开放。 */
  const runCountNow = () => {
    const current = modelRef.current;
    const tab = current.tabs.find((item) => item.id === current.activeTab);
    const conn = tab ? current.conns[tab.connId] : null;
    if (!tab || tab.kind !== "query" || !conn) {
      toast(t("请先打开一个查询标签页"));
      return;
    }
    const sql = sqlToRun();
    if (!sql || !sql.trim()) {
      toast(t("没有可执行的 SQL"));
      return;
    }
    if (!isQueryLike(sql)) {
      toast(t("计数只适用于 SELECT / WITH / VALUES / TABLE 查询"));
      return;
    }
    void runSql(conn.id, tab.id, countSql(sql));
  };

  /** 执行编辑器里选中的表达式（包成 SELECT <expr>）。 */
  const runSelectionExpression = () => {
    const current = modelRef.current;
    const tab = current.tabs.find((item) => item.id === current.activeTab);
    const conn = tab ? current.conns[tab.connId] : null;
    if (!tab || tab.kind !== "query" || !conn) {
      toast(t("请先打开一个查询标签页"));
      return;
    }
    const view = editorRef.current?.getView();
    const range = view?.state.selection.main;
    if (!view || !range || range.empty) {
      toast(t("请先在编辑器里选中一个表达式"));
      return;
    }
    const text = view.state.doc.sliceString(range.from, range.to);
    if (!text.trim()) {
      toast(t("请先在编辑器里选中一个表达式"));
      return;
    }
    void runSql(conn.id, tab.id, expressionSql(text));
  };

  /** 把当前 SQL 复制到一个新查询标签页并立即执行。 */
  const runInNewTab = () => {
    const current = modelRef.current;
    const tab = current.tabs.find((item) => item.id === current.activeTab);
    const conn = tab ? current.conns[tab.connId] : null;
    if (!tab || !conn) {
      toast(t("请先打开一个标签页"));
      return;
    }
    if (tab.kind !== "query") {
      void refreshActive();
      return;
    }
    const sql = sqlToRun() ?? tab.sql;
    const database =
      current.profiles.find((profile) => profile.id === conn.profileId)?.database ?? "";
    void openQueryTab(
      conn.id,
      sql,
      t("查询副本"),
      true,
      tabNamespace(conn, tab, database),
    );
  };

  /**
   * 打开 / 关闭分组统计面板。
   *
   * 从工具栏挪进「更多」菜单后仍然要保持原来的行为：查询页按光标所在的
   * 语句分组，表数据页按表本身分组。
   */
  const toggleGroupPanel = () => {
    if (sidePanel === "group") {
      setSidePanel(null);
      return;
    }
    if (activeTab?.kind === "query") {
      const view = editorRef.current?.getView();
      const doc = view?.state.doc.toString() ?? activeTab.sql;
      const head = view?.state.selection.main.head ?? doc.length;
      setGroupStatement(
        statementAtCursor(doc, head, dialectOf(activeConn?.driver ?? "sqlite")),
      );
    }
    setSidePanel("group");
  };

  /** 分组面板：数据来源（表数据页用表，查询页用光标所在语句）与可分组的列。 */
  const groupNamespace = useMemo(() => {
    if (!activeTab || !activeConn) return null;
    return tabNamespace(
      activeConn,
      activeTab,
      model.profiles.find((profile) => profile.id === activeConn.profileId)?.database ?? "",
    );
  }, [activeTab, activeConn, model.profiles]);
  const groupSource = useMemo<GroupSource | null>(() => {
    if (!activeTab) return null;
    if (activeTab.kind === "table") {
      if (!activeTab.table) return null;
      return {
        kind: "table",
        namespace: activeTab.namespace ?? null,
        table: activeTab.table,
        filter: activeTab.query?.filter ?? "",
      };
    }
    return groupStatement ? { kind: "query", sql: groupStatement } : null;
  }, [
    activeTab?.kind,
    activeTab?.namespace,
    activeTab?.table,
    activeTab?.query?.filter,
    groupStatement,
  ]);
  const groupColumns = useMemo(() => activeResult?.columns ?? [], [activeResult]);
  const activeColumns =
    activeTab?.kind === "table" && activeConn
      ? activeConn.columns[
          columnKey(activeTab.namespace ?? null, activeTab.table ?? "")
        ]
      : undefined;
  const activePrimaryKey = (activeColumns ?? [])
    .filter((column) => column.primaryKey)
    .map((column) => column.name);
  const driverSupportsEditing =
    model.drivers.find((driver) => driver.name === activeConn?.driver)
      ?.supportsEditing ?? false;
  /** 没有主键、但驱动支持编辑：可以确认后用全部列定位。 */
  const noPkTable =
    activeTab?.kind === "table" &&
    driverSupportsEditing &&
    activePrimaryKey.length === 0;
  const canEditTable =
    activeTab?.kind === "table" &&
    driverSupportsEditing &&
    (activePrimaryKey.length > 0 || Boolean(activeTab?.noPkEdit));
  const editHint =
    activeTab?.kind === "table"
      ? !driverSupportsEditing
        ? t("该驱动不支持编辑表数据")
        : activePrimaryKey.length === 0 && !activeTab.noPkEdit
          ? t("该表没有主键。点「用全部列定位并编辑」启用编辑。")
          : null
      : null;
  const connected = activeConn?.status === "connected";
  const connectedCount = Object.values(model.conns).filter(
    (conn) => conn.status === "connected",
  ).length;
  const resultCount =
    activeTab && activeTab.kind === "query"
      ? activeTab.results.filter(Boolean).length
      : 0;
  /** 会话面板的数据：所有已连接连接，按连接分组。 */
  const sessionGroups: SessionGroup[] = Object.values(model.conns)
    .filter((conn) => conn.status === "connected")
    .map((conn) => ({
      connId: conn.id,
      connName: conn.name,
      driver: conn.driver,
      sessions: conn.sessions ?? [],
    }));
  /** 锁等待面板的数据：只包含声明支持锁面板的驱动。 */
  const lockGroups: LockGroup[] = Object.values(model.conns)
    .filter((conn) => conn.status === "connected")
    .map((conn) => ({
      connId: conn.id,
      connName: conn.name,
      driver: conn.driver,
      supported:
        model.drivers.find((driver) => driver.name === conn.driver)
          ?.supportsLocks ?? false,
      locks: conn.locks ?? [],
    }));
  const totalPages =
    activeTab && activeTab.kind === "table"
      ? Math.max(1, Math.ceil((activeTab.total ?? 0) / activeTab.pageSize))
      : 1;

  useEffect(() => {
    setPageDraft(
      String(activeTab && activeTab.kind === "table" ? activeTab.page : 1),
    );
  }, [activeTab?.id, activeTab?.kind, activeTab?.page]);

  async function goPage(raw: number) {
    if (!activeTab || activeTab.kind !== "table") return;
    const page = Math.min(totalPages, Math.max(1, raw));
    if (page === activeTab.page && activeResult) return;
    if (!(await guardDirty())) return;
    fetchTablePage(activeTab, page, activeTab.pageSize);
  }

  async function changePageSize(size: number) {
    if (!activeTab || activeTab.kind !== "table") return;
    if (!(await guardDirty())) return;
    fetchTablePage(activeTab, 1, size);
  }

  /** 编辑器可用的最大高度：窗口高度减去外壳占位，保证结果区与状态栏可达。 */
  const maxEditorHeight = useCallback(
    () => Math.max(MIN_EDITOR_HEIGHT, window.innerHeight - SHELL_HEIGHT),
    [],
  );

  // 窗口变矮时把编辑器高度收敛回来，否则结果区塌成 0、分页条与状态栏被挤出视口。
  useEffect(() => {
    const onResize = () =>
      setEditorHeight((current) => Math.min(current, maxEditorHeight()));
    window.addEventListener("resize", onResize);
    onResize();
    return () => window.removeEventListener("resize", onResize);
  }, [maxEditorHeight]);

  // AI 面板是主窗口右侧的全高度面板，不再需要为了对话区去抬高编辑器。

  function startResize(event: React.MouseEvent) {
    event.preventDefault();
    const startY = event.clientY;
    const startHeight = editorHeight;
    const onMove = (moveEvent: MouseEvent) => {
      const next = startHeight + moveEvent.clientY - startY;
      setEditorHeight(
        Math.max(MIN_EDITOR_HEIGHT, Math.min(maxEditorHeight(), next)),
      );
    };
    const onUp = () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
      document.body.style.cursor = "";
      document.body.style.userSelect = "";
    };
    document.body.style.cursor = "row-resize";
    document.body.style.userSelect = "none";
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
  }

  /**
   * 「查询」菜单：查询窗口里除运行 / 停止 / 库 / 行数上限之外的命令。
   *
   * 之前这些命令堆在查询工具栏的「更多」下拉里，工具栏还是太厚；
   * 现在按 Navicat 的做法收进菜单栏，工具栏只留高频输入项，
   * 低频命令仍有入口（查找、大纲、分组、全屏、事务、执行方式）。
   */
  const queryMenu: MenuItem[] = (() => {
    const tab = activeTab?.kind === "query" ? activeTab : null;
    const canRun = Boolean(tab && connected && !tab.running);
    const hasSql = Boolean(tab?.sql.trim());
    const canExplain = Boolean(
      tab && connected && hasSql && activeLanguage.supportsExplain,
    );
    const items: MenuItem[] = [
      {
        label: `${activeLanguage.runLabel} · Ctrl+Enter`,
        action: "run-active",
        onClick: runActive,
        disabled: !canRun || !hasSql,
      },
      {
        label: `${t("执行全部")} · Ctrl+Shift+Enter`,
        action: "run-script",
        onClick: runScript,
        disabled: !canRun || !hasSql,
      },
      {
        label: `${t("从光标执行到末尾")} · Alt+P`,
        action: "run-from-cursor",
        onClick: runFromCursor,
        disabled: !canRun || !hasSql,
      },
      { separator: true },
      {
        label: t("执行为计数"),
        action: "run-count",
        onClick: runCountNow,
        disabled: !canRun || !hasSql,
      },
      {
        label: t("执行选中表达式"),
        action: "run-selection",
        onClick: runSelectionExpression,
        disabled: !canRun || !hasSql,
      },
      {
        label: t("在新标签页执行"),
        action: "run-new-tab",
        onClick: runInNewTab,
        disabled: !canRun || !hasSql,
      },
      { separator: true },
      {
        label: `${t("停止")} · Esc`,
        action: "stop",
        onClick: stopActive,
        disabled: !tab?.running,
      },
      { separator: true },
      {
        label: `${t("格式化")} · Ctrl+Shift+F`,
        action: "format",
        onClick: () => editorRef.current?.format(),
        disabled: !tab || !activeLanguage.supportsFormat,
      },
      {
        label: t("执行计划"),
        action: "explain",
        onClick: () => void runExplain(),
        disabled: !canExplain,
      },
      { separator: true },
      {
        label: `${findOpen ? t("关闭查找替换") : t("查找替换")} · Ctrl+F`,
        action: "find",
        onClick: () => setFindOpen(!findOpen),
        disabled: !tab,
      },
      {
        label:
          sidePanel === "outline" ? t("关闭代码大纲") : t("代码大纲"),
        action: "outline",
        onClick: () =>
          setSidePanel(sidePanel === "outline" ? null : "outline"),
        disabled: !tab || !activeLanguage.supportsOutline,
      },
      {
        label:
          sidePanel === "group" ? t("关闭分组统计") : t("分组统计"),
        action: "group",
        onClick: toggleGroupPanel,
        disabled: !tab || !activeResult,
      },
      {
        label: `${focusMode ? t("退出全屏编辑") : t("全屏编辑")} · F11`,
        action: "focus-mode",
        onClick: () => setFocusMode(!focusMode),
        disabled: !tab,
      },
    ];
    if (activeLanguage.supportsTransaction) {
      items.push(
        { separator: true },
        {
          label: activeConn?.tx ? t("事务中") : t("事务"),
          children: [
            {
              label: t("开始事务"),
              action: "tx-begin",
              onClick: () => void txAction("begin"),
              disabled: !connected || Boolean(activeConn?.tx),
            },
            {
              label: t("提交"),
              action: "tx-commit",
              onClick: () => void txAction("commit"),
              disabled: !connected || !activeConn?.tx,
            },
            {
              label: t("回滚"),
              action: "tx-rollback",
              onClick: () => void txAction("rollback"),
              disabled: !connected || !activeConn?.tx,
            },
          ],
        },
      );
    }
    return items;
  })();

  // macOS 用系统菜单条：窗内 HTML 菜单条隐藏，菜单模型提交给主进程重建，
  // 点击回传动作 id 后在最新模型里找回 onClick。其他平台照旧渲染 MenuBar。
  const menuBarProps = {
    isMac,
    onNewConnection: () => setDialog({ initial: null }),
    onImportNavicat: () => void importNavicat(),
    onExportConnections: () => setExportConnections({ initialSelected: [] }),
    onImportConnections: () => void importConnections(),
    onNewQuery: newQueryTab,
    onOpenSqlFile: () => void openSqlFile(),
    recentSqlFiles: recentSql,
    onOpenRecentSql: (path: string) => void openSqlPath(path),
    onSaveSqlFile: () => void saveSqlFile(),
    onEditCommand: (command: EditorCommand) => {
      // 焦点在原生输入框时，菜单的编辑命令作用于它；否则交给 SQL 编辑器。
      const active = document.activeElement;
      if (command !== "format" && isTextField(active)) {
        runTextFieldCommand(active, command);
        return;
      }
      editorRef.current?.runCommand(command);
    },
    onOpenPanel: openSidePanel,
    queryMenu,
    onRefresh: () => {
      if (activeTab) void refreshActive();
      else if (ribbonConn) refreshNamespaces(ribbonConn);
    },
    onCloseTab: () => {
      if (activeTab) void closeTab(activeTab.id);
    },
    onCloseAllTabs: () => void closeTabs(model.tabs.map((tab) => tab.id)),
    onToggleInfo: () => setShowInfo((value) => !value),
    onHistory: () => setSidePanel("history"),
    onSnippets: () => setSidePanel("snippets"),
    onSearch: () => {
      const tab = modelRef.current.tabs.find(
        (item) => item.id === modelRef.current.activeTab,
      );
      if (!tab || tab.kind !== "query") {
        toast(t("请先打开一个查询标签页"));
        return;
      }
      setSidePanel("search");
    },
    onSessions: () => {
      setSessionsOpen(true);
      refreshSessions();
    },
    onLocks: () => {
      setLocksOpen(true);
      refreshLocks();
    },
    onAiSettings: () => {
      setSettingsTab("ai");
      setSettingsOpen(true);
    },
    onSettings: () => {
      setSettingsTab(undefined);
      setSettingsOpen(true);
    },
    onShortcuts: () => setShortcutsOpen(true),
    onCompareSchemas: () => setCompareOpen(true),
    onTransfer: () => setTransferOpen(true),
    onDataSync: () => setSyncOpen(true),
    onAbout: () => {
      // 版本号以安装包为准（package.json），不要再手写一份，免得改版时漏掉。
      void getVersion()
        .then((version) => toast(`Tessera ${version} · Rust + Electron`))
        .catch(() => toast("Tessera · Rust + Electron"));
    },
  };
  const menuModel = buildMenuBarMenus(menuBarProps);
  menuModelRef.current = menuModel;
  const nativeMenuJson = isMac ? JSON.stringify(toNativeMenus(menuModel)) : "";

  // 模型变化（禁用态 / 最近文件 / 语言）才重发，避免每次渲染都重建系统菜单。
  useEffect(() => {
    if (!isMac || !nativeMenuJson) return;
    setNativeMenu(JSON.parse(nativeMenuJson));
  }, [isMac, nativeMenuJson]);

  useEffect(() => {
    if (!isMac) return;
    const find = (items: MenuItem[], id: string): MenuItem | undefined => {
      for (const item of items) {
        if (item.action === id) return item;
        const hit = item.children && find(item.children, id);
        if (hit) return hit;
      }
      return undefined;
    };
    return onNativeMenuAction((id) => {
      for (const menu of menuModelRef.current) {
        const hit = find(menu.items, id);
        if (hit?.onClick) {
          hit.onClick();
          return;
        }
      }
    });
  }, [isMac]);

  return (
    <div className="app" data-focus={focusMode ? "on" : undefined}>
      {!isMac && (
        <MenuBar
          {...menuBarProps}
          onMenu={(x, y, items) => setMenu({ x, y, items })}
        />
      )}
      <Ribbon
        hasConnection={Boolean(ribbonConn)}
        connected={Boolean(ribbonConn && ribbonConn.status === "connected")}
        onNewConnection={() => setDialog({ initial: null })}
        onNewQuery={newQueryTab}
        onOpenObjects={(kind) => {
          const conn = ribbonConn;
          if (!conn || conn.status !== "connected") {
            toast(t("请先打开一个连接"));
            return;
          }
          const namespace =
            activeTab?.connId === conn.id
              ? (activeTab.namespace ?? null)
              : (conn.namespaces[0] ?? null);
          void openObjectsTab(conn, namespace, kind);
        }}
        onOpenModel={() => {
          const conn = ribbonConn;
          if (!conn || conn.status !== "connected") {
            toast(t("请先打开一个连接"));
            return;
          }
          const namespace =
            activeTab?.connId === conn.id
              ? (activeTab.namespace ?? null)
              : (conn.namespaces[0] ?? null);
          void openErTab(conn, namespace);
        }}
        onRefresh={() => {
          if (activeTab) void refreshActive();
          else if (ribbonConn) refreshNamespaces(ribbonConn);
        }}
        // 查询库 / 用户 / 计划任务都是右侧面板：这些功能早就实现了，
        // 但以前 Ribbon 上的按钮是灰的，界面上没有别的入口能打开它们。
        onOpenPanel={openSidePanel}
        onOpenAi={() => setAiOpen(true)}
        onBackup={() => {
          const conn = ribbonConn;
          if (!conn || conn.status !== "connected") {
            toast(t("请先打开一个连接"));
            return;
          }
          const namespace =
            activeTab?.connId === conn.id
              ? (activeTab.namespace ?? null)
              : (conn.namespaces[0] ?? null);
          void exportDatabase(conn, namespace, "all");
        }}
        onExportTables={() => {
          const conn = ribbonConn;
          if (!conn || conn.status !== "connected") {
            toast(t("请先打开一个连接"));
            return;
          }
          const namespace =
            activeTab?.connId === conn.id
              ? (activeTab.namespace ?? null)
              : (conn.namespaces[0] ?? null);
          setMultiExport({ conn, namespace });
        }}
        onSettings={() => {
          setSettingsTab(undefined);
          setSettingsOpen(true);
        }}
      />

      <div className="workbench">
      <Sidebar
        width={sidebar.width}
        model={model}
        onNewConnection={() => setDialog({ initial: null })}
        onImportNavicat={() => void importNavicat()}
        onExportConnections={(profileIds) =>
          setExportConnections({ initialSelected: profileIds ?? [] })
        }
        onImportConnections={() => void importConnections()}
        onOpenConnection={connectProfile}
        onCloseConnection={disconnect}
        onEditProfile={(profile) => setDialog({ initial: profile })}
        onDeleteProfile={deleteProfile}
        onNewQuery={(conn, namespace) =>
          void openQueryTab(conn.id, "", undefined, false, namespace)
        }
        onRefreshNamespaces={refreshNamespaces}
        onRefreshSchema={refreshSchema}
        onToggleNamespace={toggleNamespace}
        onSelectNamespace={(conn, namespace) => {
          // 记进 ref（供 newQueryTab 同步读取），同时写进 model：
          // 前者决定「左侧当前选中」，后者是「最近操作过的库」。
          sidebarSelectionRef.current = { connId: conn.id, namespace };
          if (namespace !== undefined) {
            dispatch({
              type: "selectNamespace",
              connId: conn.id,
              namespace,
            });
          }
        }}
        onSelectDatabase={(conn, database) =>
          void switchDatabase(conn, database)
        }
        onNewTable={(conn, namespace) => void openNewDesigner(conn, namespace)}
        onOpenObjects={(conn, namespace, kind) =>
          void openObjectsTab(conn, namespace, kind)
        }
        onOpenEr={(conn, namespace) => void openErTab(conn, namespace)}
        onOpenRoutines={(conn, namespace) => void openRoutinesTab(conn, namespace)}
        onMaintainDatabase={(conn, namespace) =>
          setMaintenance({
            conn,
            namespace,
            table: "",
            kind: "table",
            scope: "database",
          })
        }
        onOpenServerObjects={(conn, namespace, kind) =>
          void openServerObjectsTab(conn, namespace, kind)
        }
        onOpenMasterTable={(conn, namespace) =>
          openMasterTable(conn, namespace)
        }
        onExportDatabase={(conn, namespace, mode) =>
          void exportDatabase(conn, namespace, mode)
        }
        onImportDatabase={(conn, namespace) =>
          void importDatabase(conn, namespace)
        }
        onNewDatabase={newDatabase}
        onDropDatabase={(conn, namespace) => void dropDatabase(conn, namespace)}
        onRenameDatabase={renameDatabase}
        onMenu={(x, y, items) => setMenu({ x, y, items })}
        onShowHidden={setHiddenDialog}
        onMoveProfile={(profileId, group) => {
          void api
            .setProfileGroup(profileId, group)
            .then(() => api.listProfiles())
            .then((profiles) => dispatch({ type: "setProfiles", profiles }))
            .catch((error) => toast(String(error)));
        }}
      />
      <div
        className="panel-resizer"
        onMouseDown={sidebar.startResize}
        title={t("拖动调整连接树宽度")}
      />

      <main className="main">
        <QueryTabs
          tabs={model.tabs}
          activeId={model.activeTab}
          onSelect={(id) => void selectTab(id)}
          onClose={(id) => void closeTab(id)}
          onNew={newQueryTab}
          contextOf={(tab) => {
            const conn = model.conns[tab.connId];
            if (!conn) return tab.title;
            if (tab.kind !== "query") return `${conn.name} / ${tab.title}`;
            const database =
              model.profiles.find((item) => item.id === conn.profileId)?.database ??
              "";
            return `${queryTabContext(conn, tabNamespace(conn, tab, database))} · ${queryLanguageOf(
              conn.driver,
            ).language.toUpperCase()}`;
          }}
          colorOf={(tab) => {
            const conn = model.conns[tab.connId];
            const profile = conn
              ? model.profiles.find((item) => item.id === conn.profileId)
              : undefined;
            return profile ? connectionColor(profile) : null;
          }}
          onMenu={(tab, x, y) =>
            setMenu({
              x,
              y,
              items: [
                { label: t("关闭"), onClick: () => void closeTab(tab.id) },
                {
                  label: t("关闭其他"),
                  disabled: model.tabs.length <= 1,
                  onClick: () =>
                    void closeTabs(
                      model.tabs
                        .filter((item) => item.id !== tab.id)
                        .map((item) => item.id),
                    ),
                },
                {
                  label: t("关闭所有"),
                  onClick: () =>
                    void closeTabs(model.tabs.map((item) => item.id)),
                },
              ],
            })
          }
        />

        {activeTab?.kind === "objects" && activeConn ? (
          <ObjectList
            conn={activeConn}
            tab={activeTab}
            drivers={model.drivers}
            showStats={appSettings?.behavior.showTableStats ?? true}
            loading={Boolean(activeConn.loading[activeTab.namespace ?? ""])}
            onOpenTable={(conn, namespace, name) => {
              const caps = capabilitiesOf(model.drivers, conn.driver);
              if (caps.browseKeys) {
                void openKeyTab(conn, namespace, name);
                return;
              }
              // MongoDB：双击集合直接跑一条 find，省去手写命令文档。
              if (caps.browseCollections) {
                void openQueryTab(
                  conn.id,
                  JSON.stringify({ find: name, limit: 100 }, null, 2),
                  name,
                  true,
                  namespace,
                );
                return;
              }
              // 对象列表里的双击动作可在设置里改：打开数据 / 打开设计 / 不动作。
              // 设计器要看驱动是否支持表结构编辑，不支持时退回打开数据。
              const action = appSettings?.behavior.doubleClickAction ?? "openData";
              if (action === "none") return;
              if (action === "openDesign" && alterCapabilitiesOf(model.drivers, conn.driver).supported) {
                void openDesigner(conn, namespace, name);
                return;
              }
              void openTableTab(conn, namespace, name);
            }}
            onCollectionInfo={(conn, namespace, collection) =>
              setCollectionInfo({ conn, namespace, collection })
            }
            onDdl={requestDdl}
            onOpenEr={(conn, namespace) => void openErTab(conn, namespace)}
            onGenerateSql={(conn, namespace, table) =>
              void openSqlGenerator(conn, namespace, table)
            }
            onCreateTable={(conn, namespace) => void openNewDesigner(conn, namespace)}
            onImportData={(conn, namespace, table) =>
              void openImport(conn, namespace, table)
            }
            onMaintain={(conn, namespace, table, kind) =>
              setMaintenance({ conn, namespace, table, kind })
            }
            onClearTable={(conn, namespace, table) =>
              void clearTableRows(conn, namespace, table)
            }
            hiddenObjects={
              model.profiles.find(
                (profile) => profile.id === activeConn.profileId,
              )?.hiddenObjects ?? []
            }
            onHideObjects={hideObjects}
            onRenameTable={(conn, namespace, table) =>
              renameTable(conn, namespace, table)
            }
            onDropTable={(conn, namespace, tables) =>
              void dropTable(conn, namespace, tables)
            }
            onEditStructure={(conn, namespace, table) =>
              void openDesigner(conn, namespace, table)
            }
            onDuplicateTables={(conn, namespace, names, withData) =>
              void duplicateTables(conn, namespace, names, withData)
            }
            onRefresh={() => void refreshActive()}
            onMenu={(x, y, items) => setMenu({ x, y, items })}
          />
        ) : activeTab?.kind === "designer" && activeConn ? (
          <TableDesigner
            table={activeTab.table ?? ""}
            columns={
              activeTab.creating
                ? []
                : (activeConn.columns[
                    columnKey(activeTab.namespace ?? null, activeTab.table ?? "")
                  ] ?? [])
            }
            capabilities={alterCapabilitiesOf(model.drivers, activeConn.driver)}
            driver={activeConn.driver}
            namespace={activeTab.namespace ?? null}
            creating={activeTab.creating}
            referenceTables={designerReferenceTables}
            model={
              activeTab.creating
                ? null
                : (designerModels[
                    designerKey(
                      activeTab.connId,
                      activeTab.namespace,
                      activeTab.table,
                    )
                  ] ?? null)
            }
            onPreviewCreate={(target) =>
              api.previewCreateTable(activeConn.id, target)
            }
            onCreate={async (target) => {
              const namespace = activeTab.namespace ?? null;
              const exists = (activeConn.tables[namespace ?? ""] ?? []).some(
                (table) =>
                  table.name.toLowerCase() === target.name.toLowerCase(),
              );
              if (exists) {
                throw new Error(t("表 {0} 已存在", { 0: target.name }));
              }
              const executed = await api.createTable(activeConn.id, target);
              savedTabsRef.current.add(activeTab.id);
              refreshAfterSchemaChange(activeConn, namespace);
              toast(t("已创建表 {0}", { 0: target.name }));
              return executed;
            }}
            onPreviewDiff={(diff) =>
              api.previewTableDiff(
                activeConn.id,
                activeTab.namespace ?? null,
                activeTab.table ?? "",
                diff,
              )
            }
            onApplyDiff={async (diff) => {
              const executed = await api.applyTableDiff(
                activeConn.id,
                activeTab.namespace ?? null,
                activeTab.table ?? "",
                diff,
              );
              // 结构变了：列缓存、目录、结构模型都要重读。
              void api.columns(
                activeConn.id,
                activeTab.namespace ?? null,
                activeTab.table ?? "",
              );
              void api.catalog(activeConn.id, activeTab.namespace ?? null);
              void api
                .tableModel(
                  activeConn.id,
                  activeTab.namespace ?? null,
                  activeTab.table ?? "",
                )
                .then((model) =>
                  setDesignerModels((previous) => ({
                    ...previous,
                    [`${activeConn.id}:${activeTab.namespace ?? ""}:${activeTab.table ?? ""}`]:
                      model,
                  })),
                )
                .catch(() => {});
              savedTabsRef.current.add(activeTab.id);
              toast(t("已执行 {0} 条结构变更", { 0: executed.length }));
              return executed;
            }}
            onClose={() => void closeTab(activeTab.id)}
            onDirtyChange={(dirty) => markDirty(activeTab.id, dirty)}
          />
        ) : activeTab?.kind === "er" && activeConn ? (
          <ErDiagram
            key={erRefresh}
            connId={activeConn.id}
            namespace={activeTab.namespace ?? null}
            onOpenTable={(name) => void openDesigner(activeConn, activeTab.namespace ?? null, name)}
            onToast={toast}
          />
        ) : activeTab?.kind === "routines" && activeConn ? (
          <RoutineList
            key={`${activeTab.id}-${routinesRefresh}`}
            conn={activeConn}
            tab={activeTab}
            refreshKey={routinesRefresh}
            onOpenRoutine={(conn, routine) =>
              void openRoutineTab(conn, routine, activeTab.namespace ?? null)
            }
            onMenu={(x, y, items) => setMenu({ x, y, items })}
          />
        ) : activeTab?.kind === "routine" && activeConn ? (
          <RoutineEditor conn={activeConn} tab={activeTab} drivers={model.drivers} onToast={toast} />
        ) : activeTab?.kind === "serverObjects" && activeConn ? (
          <ServerObjectList
            key={`${activeTab.id}-${serverObjectsRefresh}`}
            conn={activeConn}
            tab={activeTab}
            refreshKey={serverObjectsRefresh}
            onDdl={(conn, tab, object) =>
              void requestServerObjectDdl(conn, tab, object)
            }
            onManageExtensions={(conn) => setExtensionsDialog({ conn })}
            onMenu={(x, y, items) => setMenu({ x, y, items })}
          />
        ) : activeTab ? (
          <>
        <div className="toolbar">
          {activeTab?.kind === "table" || activeTab?.kind === "key" ? (
            <>
              <button
                className="btn"
                onClick={refreshActive}
                title={t("刷新 (F5)")}
              >
                <Icon name="refresh" size={13} /> {t("刷新")}</button>
              {activeTab?.kind === "table" ? (
                <>
                  <span className="sep" />
                  <button
                    className="btn"
                    onClick={() => void openDesigner()}
                    disabled={!connected || !activeTab.table}
                    title={t("设计表结构（ALTER TABLE）")}
                  >
                    {t("设计表")}</button>
                  <button
                    className={`btn${infoOpen ? " active" : ""}`}
                    onClick={() => setInfoOpen((open) => !open)}
                    disabled={!connected || !activeTab.table}
                    title={t("对象信息：常规 / DDL / 使用 / 被使用")}
                  >
                    {t("信息")}</button>
              <button
                className="btn"
                onClick={() => {
                  if (activeTab?.table && activeConn) {
                    setImporter({
                      conn: activeConn,
                      namespace: activeTab.namespace ?? null,
                      table: activeTab.table,
                      graph:
                        schemaGraphRef.current.get(
                          `${activeConn.id}\u0000${activeTab.namespace ?? ""}`,
                        ) ?? null,
                    });
                  }
                }}
                disabled={!connected || !activeTab.table}
                title={t("从 CSV / JSON 导入数据")}
              >
                {t("导入")}</button>
              <button
                className={`btn${sidePanel === "group" ? " active" : ""}`}
                onClick={() =>
                  setSidePanel(sidePanel === "group" ? null : "group")
                }
                disabled={!activeResult}
                title={t("分组统计：按某一列统计行数与合计，点击取值可应用为筛选条件")}
              >
                {t("分组")}</button>
                </>
              ) : null}
              <span className="sep" />
            </>
          ) : (
            <>
              {/* 运行：主按钮执行默认动作，箭头展开其它执行方式。
                  对应 Navicat 查询工具栏的「运行▾」——以前「全部 / 从光标 /
                  运行方式」三个按钮常驻一排，现在收进同一个下拉。 */}
              <span className="btn-split">
                <button
                  className={`btn primary split-main${
                    activeTab?.running ? " running" : ""
                  }`}
                  onClick={runActive}
                  disabled={!activeTab || !connected || activeTab.running}
                  title={
                    activeTab?.running
                      ? t("正在执行，按 Esc 可停止")
                      : t("{0} (Ctrl+Enter)：有选区跑选区，否则跑光标所在的语句", { 0: activeLanguage.runLabel })
                  }
                >
                  {activeTab?.running ? (
                    <>
                      <span className="btn-spinner" /> {t("运行中…")}</>
                  ) : (
                    <>
                      <Icon name="play" size={12} /> {activeLanguage.runLabel}
                    </>
                  )}
                </button>
                <button
                  className="btn primary split-caret"
                  onClick={(event) => {
                    const rect = event.currentTarget.getBoundingClientRect();
                    setMenu({
                      x: rect.left,
                      y: rect.bottom + 2,
                      items: [
                        {
                          label: activeLanguage.runLabel,
                          onClick: runActive,
                          disabled: !activeTab?.sql.trim(),
                        },
                        {
                          label: `${t("执行全部")} · Ctrl+Shift+Enter`,
                          onClick: runScript,
                          disabled: !activeTab?.sql.trim(),
                        },
                        {
                          label: `${t("从光标执行到末尾")} · Alt+P`,
                          onClick: runFromCursor,
                          disabled: !activeTab?.sql.trim(),
                        },
                        { separator: true },
                        {
                          label: t("执行为计数"),
                          onClick: runCountNow,
                          disabled: !activeTab?.sql.trim(),
                        },
                        {
                          label: t("执行选中表达式"),
                          onClick: runSelectionExpression,
                          disabled: !activeTab?.sql.trim(),
                        },
                        { separator: true },
                        {
                          label: t("在新标签页执行"),
                          onClick: runInNewTab,
                          disabled: !activeTab?.sql.trim(),
                        },
                      ],
                    });
                  }}
                  disabled={!activeTab || !connected || activeTab.running}
                  title={t("更多执行方式：全部、从光标、计数、选中表达式、在新标签页执行")}
                >
                  <span className="split-caret-mark">▾</span>
                </button>
              </span>
              <button
                className="btn danger"
                onClick={stopActive}
                disabled={!activeTab?.running}
                title={t("停止 (Esc)")}
              >
                <Icon name="stop" size={11} /> {t("停止")}</button>
              {activeTab?.kind === "query" && activeConn ? (
                <>
                  <span className="sep" />
                  {/* 查询窗口的库/模式下拉：
                      只影响当前窗口，不动连接树。
                      选项一定要包含当前生效值，否则 <select> 会静默
                      显示第一项，看起来像默认选了别的库。 */}
                  <label
                    className="limit"
                    title={`当前查询窗口的${
                      capabilitiesOf(model.drivers, activeConn.driver).browseKeys
                        ? t("数据库编号")
                        : t("目标库")
                    }`}
                  >
                    {namespaceKindLabel(activeConn)}
                    <select
                      value={editorQueryNamespace ?? ""}
                      onChange={(event) =>
                        activeTab && switchQueryNamespace(activeTab, event.target.value)
                      }
                      disabled={switchableNamespaces(activeConn).length === 0}
                    >
                      {queryNamespaceOptions(
                        activeConn,
                        editorQueryNamespace,
                      ).map((name) => (
                        <option key={name} value={name}>
                          {queryNamespaceOptionLabel(
                            activeConn,
                            name,
                            model.profiles.find(
                              (item) => item.id === activeConn.profileId,
                            )?.database ?? "",
                          )}
                        </option>
                      ))}
                    </select>
                  </label>
                </>
              ) : null}
              <span className="sep" />
              <button
                className="btn"
                onClick={() => editorRef.current?.format()}
                disabled={!activeLanguage.supportsFormat}
                title={
                  activeLanguage.supportsFormat
                    ? t("格式化 SQL (Ctrl+Shift+F)")
                    : t("当前查询语言不支持格式化")
                }
              >
                {t("格式化")}</button>
              <button
                className="btn"
                onClick={() => void runExplain()}
                disabled={
                  !connected ||
                  !activeTab?.sql.trim() ||
                  !activeLanguage.supportsExplain
                }
                title={
                  activeLanguage.supportsExplain
                    ? t("执行计划（EXPLAIN）")
                    : t("当前查询语言不支持执行计划")
                }
              >
                {t("执行计划")}</button>
            </>
          )}
        </div>

        {activeTab?.kind === "query" ? (
          <>
            <div
              className="editor-pane"
              // 焦点模式下不设固定高度：让 CSS 的 flex:1 接管。
              style={focusMode ? undefined : { height: editorHeight }}
            >
              {findOpen ? (
                <FindPanel
                  getView={() => editorRef.current?.getView() ?? null}
                  onClose={() => setFindOpen(false)}
                />
              ) : null}
              {activeTab ? (
                <div className="editor-row">
                  <div className="editor-main">
                    <SqlEditor
                      ref={editorRef}
                      tabId={activeTab.id}
                      value={activeTab.sql}
                      driver={activeConn?.driver ?? "sqlite"}
                      connId={activeTab.connId}
                      defaultSchema={editorDefaultSchema}
                      foreignKeys={editorForeignKeys}
                      routines={editorRoutines}
                      onOpenDefinition={(target) => {
                        if (!activeConn) return;
                        const namespace =
                          target.namespace ?? editorDefaultSchema ?? null;
                        if (target.kind === "routine") {
                          const routine = editorRoutines.find(
                            (item) =>
                              item.name.toLowerCase() === target.name.toLowerCase(),
                          );
                          if (routine) {
                            void openRoutineTab(activeConn, routine, namespace);
                          } else {
                            toast(t("未找到函数 {0}", { 0: target.name }));
                          }
                          return;
                        }
                        void openTableTab(activeConn, namespace, target.name);
                      }}
                      snippets={editorSnippets}
                      tables={editorTables}
                      onChange={(sql) => {
                        dispatch({ type: "setSql", id: activeTab.id, sql });
                        refreshSplitCache(activeTab.connId, sql);
                      }}
                      onRun={runActive}
                      onRunScript={runScript}
                      onCancel={stopActive}
                      onFind={() => setFindOpen(true)}
                      largeDocChars={editorCharBudget}
                    />
                  </div>
                  {sidePanel ? (
                    <div
                      className="panel-resizer"
                      onMouseDown={sidePanelWidth.startResize}
                      title={t("拖动调整面板宽度")}
                    />
                  ) : null}
                  <div
                    className={`side-panel-host${compact ? " overlay" : ""}`}
                    style={
                      {
                        "--side-panel-width": `${sidePanelWidth.width}px`,
                      } as React.CSSProperties
                    }
                  >
                  {sidePanel === "history" ? (
                    <HistoryPanel
                      onPick={(sql) => {
                        dispatch({ type: "setSql", id: activeTab.id, sql });
                        editorRef.current?.replaceAll(sql);
                      }}
                      onClose={() => setSidePanel(null)}
                    />
                  ) : null}
                  {sidePanel === "snippets" ? (
                    <SnippetPanel
                      driver={activeConn?.driver ?? "sqlite"}
                      userSnippets={userSnippets}
                      onChange={setUserSnippets}
                      onInsert={(body) => editorRef.current?.insertSnippet(body)}
                      onClose={() => setSidePanel(null)}
                    />
                  ) : null}
                  {sidePanel === "profile" ? (
                    <ProfilePanel
                      connId={activeTab.connId}
                      namespace={editorQueryNamespace}
                      table={activeTab.table ?? activeTab.title}
                      onClose={() => setSidePanel(null)}
                    />
                  ) : null}
                  {sidePanel === "search" ? (
                    <SearchPanel
                      connId={activeTab.connId}
                      namespace={editorQueryNamespace}
                      tables={
                        editorQueryNamespace
                          ? (activeConn?.tables[editorQueryNamespace] ?? [])
                          : []
                      }
                      onOpenTable={(table) => {
                        const conn = model.conns[activeTab.connId];
                        if (conn) {
                          void openTableTab(conn, editorQueryNamespace, table);
                        }
                      }}
                      onClose={() => setSidePanel(null)}
                    />
                  ) : null}
                  {sidePanel === "tasks" ? (
                    <TasksPanel
                      conns={Object.values(model.conns)}
                      onClose={() => setSidePanel(null)}
                    />
                  ) : null}
                  {sidePanel === "users" ? (
                    <UsersPanel
                      connId={activeTab.connId}
                      namespace={editorQueryNamespace}
                      users={dbUsers}
                      grants={dbGrants}
                      onRefresh={() => {
                        void api.users(activeTab.connId).catch(() => {});
                        void api.grants(activeTab.connId).catch(() => {});
                      }}
                      onClose={() => setSidePanel(null)}
                    />
                  ) : null}
                  {sidePanel === "library" ? (
                    <QueryLibraryPanel
                      currentSql={activeTab.sql}
                      connId={activeTab.connId}
                      namespace={editorQueryNamespace}
                      onPick={(sql) => {
                        dispatch({ type: "setSql", id: activeTab.id, sql });
                        editorRef.current?.replaceAll(sql);
                      }}
                      onClose={() => setSidePanel(null)}
                    />
                  ) : null}
                  {sidePanel === "outline" ? (
                    <OutlinePanel
                      sql={activeTab.sql}
                      driver={activeConn?.driver ?? "sqlite"}
                      uri={`tessera://query/${activeTab.id}`}
                      onJump={(offset) => editorRef.current?.jumpTo(offset)}
                    />
                  ) : null}
                  {sidePanel === "group" && activeConn && activeTab ? (
                    <GroupPanel
                      connId={activeConn.id}
                      driver={activeConn.driver}
                      namespace={groupNamespace}
                      source={groupSource}
                      columns={groupColumns}
                      onInsertCondition={(condition) =>
                        editorRef.current?.insertSnippet(condition)
                      }
                      onClose={() => setSidePanel(null)}
                    />
                  ) : null}
                  </div>
                </div>
              ) : (
                <div className="editor-empty">
                  {t("双击左侧连接打开数据库，或按 Ctrl+Q 新建查询")}</div>
              )}
            </div>
            <div className="splitter" onMouseDown={startResize} />
          </>
        ) : null}

        <div className="result-pane">

          {/* 结果集自己的工具条：导出针对的是下面这张表，不是编辑器。
              放在结果区顶部，用户不用在「编辑器命令」里找它。 */}
          {activeResult ? (
            <div className="result-toolbar">
              <span className="result-toolbar-label">
                {/* 分块结果只把滚动到的行放进内存，rows.length 是「已加载」
                    而不是「总行数」。用户要看的是总数，别显示成 0 行。 */}
                {(activeResult.chunked?.total ?? activeResult.rows.length).toLocaleString()} {t("行")}{" "}{activeResult.truncated ? t(" · 已截断") : ""}
              </span>
              {activeTab?.kind === "table" &&
              fkBackRef.current.has(activeTab.id) ? (
                <button
                  className="btn btn-small"
                  onClick={() => {
                    const back = fkBackRef.current.get(activeTab.id);
                    if (back !== undefined) {
                      dispatch({ type: "selectTab", id: back });
                    }
                  }}
                >
                  ← {t("返回")}</button>
              ) : null}
              {activeTab?.kind === "query" && activeResult.truncated ? (
                <>
                  <button
                    className="btn btn-small"
                    onClick={() => {
                      const limit =
                        (moreRowsRef.current.get(activeTab.id) ??
                          maxRows) + 1000;
                      moreRowsRef.current.set(activeTab.id, limit);
                      void runSql(
                        activeTab.connId,
                        activeTab.id,
                        activeTab.sql,
                        limit,
                      );
                    }}
                  >
                    {t("再取 1000 行")}</button>
                  <button
                    className="btn btn-small"
                    onClick={() => {
                      if (
                        !window.confirm(
                          t(
                            "将重新执行这条查询并最多取回 20 万行，大结果集可能很慢。继续？",
                          ),
                        )
                      ) {
                        return;
                      }
                      moreRowsRef.current.set(activeTab.id, MAX_FETCH_ROWS);
                      void runSql(
                        activeTab.connId,
                        activeTab.id,
                        activeTab.sql,
                        MAX_FETCH_ROWS,
                      );
                    }}
                  >
                    {t("取全部")}</button>
                </>
              ) : null}
              {activeTab?.kind === "query" &&
              (activeTab.stats?.length ?? 0) > 0 ? (
                <button
                  className={`btn btn-small${statsOpen ? " primary" : ""}`}
                  onClick={() => setStatsOpen((value) => !value)}
                  title={t("逐条语句的执行时间与结果")}
                >
                  {t("统计")}</button>
              ) : null}
              {activeTab?.kind === "query" && activeResult ? (
                <button
                  className={`btn btn-small${
                    activeResult.pinned ? " primary" : ""
                  }`}
                  onClick={() =>
                    dispatch({
                      type: "pinResult",
                      tabId: activeTab.id,
                      index: activeTab.activeResult,
                      pinned: !activeResult.pinned,
                    })
                  }
                  title={t("固定的结果不会被下一次执行替换")}
                >
                  {activeResult.pinned ? t("已固定") : t("固定结果")}
                </button>
              ) : null}
              <span className="spacer" />
              <button
                className="btn btn-small"
                onClick={(event) => {
                  const rect = event.currentTarget.getBoundingClientRect();
                  setMenu({
                    x: rect.left,
                    y: rect.bottom + 2,
                    items: [
                      { label: "CSV", onClick: () => openExport("csv") },
                      { label: "JSON", onClick: () => openExport("json") },
                      { label: "XML", onClick: () => openExport("xml") },
                      {
                        label: "Markdown",
                        onClick: () => openExport("markdown"),
                      },
                      { label: "HTML", onClick: () => openExport("html") },
                      { label: "SQL INSERT", onClick: () => openExport("sql") },
                      { separator: true },
                      { label: "Excel (XLSX)", onClick: () => openExport("xlsx") },
                    ],
                  });
                }}
                title={t("把当前结果导出为文件")}
              >
                {t("导出 ▾")}</button>
            </div>
          ) : null}

          {resultCount > 1 ? (
            <div className="result-chips">
              {activeTab?.kind === "query"
                ? activeTab.results.map((result, index) =>
                    result ? (
                      <button
                        key={index}
                        className={`chip${
                          index === activeTab.activeResult ? " active" : ""
                        }${result.pinned ? " pinned" : ""}`}
                        onClick={() =>
                          dispatch({
                            type: "setActiveResult",
                            tabId: activeTab.id,
                            index,
                          })
                        }
                      >
                        {result.name ?? `${t("结果")} ${index + 1}`}（
                        {(result.chunked?.total ?? result.rows.length).toLocaleString()}{" "}
                        {t("行）")}</button>
                    ) : null,
                  )
                : null}
            </div>
          ) : null}

          {/* 表数据页没有右侧面板区：分组统计显示在网格上方的一条可收起区域里。 */}
          {activeTab?.kind === "table" &&
          sidePanel === "group" &&
          activeConn &&
          activeResult ? (
            <div className="table-group-strip">
              <GroupPanel
                connId={activeConn.id}
                driver={activeConn.driver}
                namespace={groupNamespace}
                source={groupSource}
                columns={groupColumns}
                onApplyFilter={(condition) => {
                  void (async () => {
                    if (!(await guardDirty())) return;
                    fetchTablePage(activeTab, 1, activeTab.pageSize, {
                      filter: condition,
                      order: activeTab.query?.order ?? [],
                    });
                  })();
                }}
                onClose={() => setSidePanel(null)}
              />
            </div>
          ) : null}

          {statsOpen &&
          activeTab?.kind === "query" &&
          (activeTab.stats?.length ?? 0) > 0 ? (
            <div className="statement-stats">
              <table className="stats-table">
                <thead>
                  <tr>
                    <th>#</th>
                    <th>{t("耗时")}</th>
                    <th>{t("结果")}</th>
                    <th>{t("状态")}</th>
                  </tr>
                </thead>
                <tbody>
                  {activeTab.stats!.map((stat) => (
                    <tr
                      key={stat.index}
                      className={`${stat.error ? "failed" : ""}${
                        stat.resultIndex !== undefined &&
                        stat.resultIndex === activeTab.activeResult
                          ? " active"
                          : ""
                      }`}
                      onClick={() => {
                        if (stat.resultIndex !== undefined) {
                          dispatch({
                            type: "setActiveResult",
                            tabId: activeTab.id,
                            index: stat.resultIndex,
                          });
                        }
                      }}
                    >
                      <td>{stat.index + 1}</td>
                      <td>{stat.elapsedMs} ms</td>
                      <td>
                        {stat.rows > 0
                          ? t("{0} 行", { 0: stat.rows.toLocaleString() })
                          : stat.affected > 0
                            ? t("影响 {0} 行", {
                                0: stat.affected.toLocaleString(),
                              })
                            : "—"}
                      </td>
                      <td>{stat.error ?? t("成功")}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          ) : null}

          {activeResult && activeResult.columns.length > 0 ? (
            <ResultGrid
              result={activeResult}
              showEditBar={activeTab?.kind === "table"}
              editable={canEditTable}
              editHint={editHint}
              onEnableEdit={
                noPkTable && !activeTab?.noPkEdit
                  ? () => {
                      void (async () => {
                        const ok = await confirmDialog(
                          t(
                            "这张表没有主键。SQLite 会用 rowid 定位；其他数据库用全部列定位，内容完全相同的行会被一起修改。继续？",
                          ),
                          {
                            title: t("编辑无主键表"),
                            kind: "warning",
                            okLabel: t("继续"),
                            cancelLabel: t("取消"),
                          },
                        );
                        if (ok && activeTab) {
                          dispatch({
                            type: "allowNoPkEdit",
                            tabId: activeTab.id,
                          });
                        }
                      })();
                    }
                  : undefined
              }
              primaryKey={activePrimaryKey}
              columns={activeColumns}
              saving={Boolean(activeTab?.saving)}
              driver={activeConn?.driver ?? ""}
              connId={activeConn?.id}
              tableName={activeTab?.kind === "table" ? activeTab.table : undefined}
              onSelectionChange={handleGridSelection}
              query={
                activeTab?.kind === "table"
                  ? (activeTab.query ?? { filter: "", order: [] })
                  : undefined
              }
              onQueryChange={(query) => {
                if (!activeTab || activeTab.kind !== "table") return;
                rememberFilter(
                  {
                    connId: activeTab.connId,
                    namespace: activeTab.namespace ?? null,
                    table: activeTab.table ?? "",
                  },
                  query.filter,
                );
                void (async () => {
                  if (!(await guardDirty())) return;
                  fetchTablePage(activeTab, 1, activeTab.pageSize, query);
                })();
              }}
              filterSuggestions={
                activeTab?.kind === "table"
                  ? listFilterHistory({
                      connId: activeTab.connId,
                      namespace: activeTab.namespace ?? null,
                      table: activeTab.table ?? "",
                    })
                  : undefined
              }
              onFilter={applyGridFilter}
              onPickValues={(columnIndex) => {
                // 查询页：取值选择器和分组面板一样，按光标所在的那条语句统计。
                if (activeTab?.kind === "query") {
                  const view = editorRef.current?.getView();
                  const doc = view?.state.doc.toString() ?? activeTab.sql;
                  const head = view?.state.selection.main.head ?? doc.length;
                  setGroupStatement(
                    statementAtCursor(
                      doc,
                      head,
                      dialectOf(activeConn?.driver ?? "sqlite"),
                    ),
                  );
                }
                setValueFilter(columnIndex);
              }}
              incomingReferences={incomingRefs}
              onFollowReference={(reference, rows) => {
                if (!activeTab || !activeConn) return;
                void openTableWithFilter(
                  activeConn,
                  reference.namespace,
                  reference.table,
                  fkCondition(reference.columns, rows, activeConn.driver),
                  activeTab.id,
                );
              }}
              onViewValue={(column, typeName, value, row, col) => {
                // 记下这个值在后端结果里的位置：BLOB 的完整内容要凭它回取。
                const resultId = activeResult?.chunked?.resultId ?? activeResult?.resultId;
                setValueView({
                  column,
                  typeName,
                  value,
                  source:
                    activeTab && resultId !== undefined
                      ? {
                          connId: activeTab.connId,
                          resultId,
                          row,
                          col,
                        }
                      : null,
                });
              }}
              onSave={(changes) => {
                if (activeTab) saveTableChanges(activeTab, changes);
              }}
              onDirtyChange={(dirty) => {
                if (activeTab) markDirty(activeTab.id, dirty);
              }}
              onMenu={(x, y, items) => setMenu({ x, y, items })}
              foreignKeys={activeTab?.foreignKeys ?? []}
              onFollowForeignKey={(fk, rows) => {
                if (!activeTab) return;
                const conn = model.conns[activeTab.connId];
                if (!conn) return;
                void openTableWithFilter(
                  conn,
                  fk.refNamespace,
                  fk.refTable,
                  fkCondition(fk.refColumns, rows, conn.driver),
                  activeTab.id,
                );
              }}
            />
          ) : activeTab?.running ? (
            <div className="result-hint">
              <span className="mini-spinner" /> {t("正在取数…")}</div>
          ) : activeTab?.kind === "query" && activeTab.elapsedMs !== undefined ? (
            // 整条脚本没有产出结果集（纯 INSERT / UPDATE / DDL）：
            // 只报整次执行的合计，不逐条列「影响 0 行」的空结果。
            <div className="affected">
              {activeTab.affected
                ? t("影响 {0} 行 · ", { 0: activeTab.affected.toLocaleString() })
                : ""}
              {t("总耗时")}{" "}{activeTab.elapsedMs} ms
            </div>
          ) : (
            <div className="result-hint">
              {activeTab
                ? activeTab.kind === "table"
                  ? t("表数据为空")
                  : activeLanguage.emptyHint
                : t("还没有打开的标签页")}
            </div>
          )}

          {activeTab?.kind === "table" ? (
            <div className="pager">
              <button
                className="btn small"
                onClick={() => goPage(1)}
                disabled={activeTab.page <= 1 || activeTab.running}
              >
                {t("首页")}</button>
              <button
                className="btn small"
                onClick={() => goPage(activeTab.page - 1)}
                disabled={activeTab.page <= 1 || activeTab.running}
              >
                {t("上一页")}</button>
              <span className="pager-label">
                {t("第")}<input
                  value={pageDraft}
                  onChange={(event) => setPageDraft(event.target.value)}
                  onBlur={() => goPage(Number(pageDraft) || 1)}
                  onKeyDown={(event) => {
                    if (event.key === "Enter") {
                      goPage(Number(pageDraft) || 1);
                    }
                  }}
                />
                / {totalPages} {t("页")}</span>
              <button
                className="btn small"
                onClick={() => goPage(activeTab.page + 1)}
                disabled={activeTab.page >= totalPages || activeTab.running}
              >
                {t("下一页")}</button>
              <button
                className="btn small"
                onClick={() => goPage(totalPages)}
                disabled={activeTab.page >= totalPages || activeTab.running}
              >
                {t("末页")}</button>
              <span className="pager-total">
                {activeTab.total === undefined
                  ? // 数据已经出来了，COUNT(*) 还在跑：别显示「共 0 行」误导人。
                    t("正在统计总行数…")
                  : t("共 {0} 行", { 0: activeTab.total.toLocaleString() })}
              </span>
              <span className="spacer" />
              <label className="limit">
                {t("每页")}<select
                  value={activeTab.pageSize}
                  onChange={(event) =>
                    changePageSize(Number(event.target.value))
                  }
                >
                  {PAGE_SIZES.map((size) => (
                    <option key={size} value={size}>
                      {size.toLocaleString()}
                    </option>
                  ))}
                </select>
                {t("条")}</label>
            </div>
          ) : null}

          {activeTab?.kind === "table" && infoOpen && activeConn ? (
            <ObjectInfoPane
              conn={activeConn}
              tab={activeTab}
              drivers={model.drivers}
              result={activeResult}
              onClose={() => setInfoOpen(false)}
            />
          ) : null}
        </div>
          </>
        ) : model.profiles.length === 0 ? (
          <WelcomePage
            busy={demoBusy}
            onCreateConnection={() => setDialog({ initial: null })}
            onOpenDemo={() => void openDemo()}
            onOpenSqlFile={() => void openSqlFile()}
          />
        ) : (
          <div className="welcome">
            <Icon name="database" size={34} />
            <strong>{t("还没有打开的标签页")}</strong>
            <span>
              {t("在左侧双击连接，或从顶部「连接」新建一个；双击数据库打开对象列表。")}</span>
          </div>
        )}

        <footer className="statusbar">
          <span className="status-left">
            {activeConn ? (
              <>
                <span className={`status-dot ${activeConn.status}`} />
                {activeConn.name}
                <span className="status-sep">/</span>
                {activeConn.driver}
                {activeConn.tx ? <span className="tx-badge">{t("事务中")}</span> : null}
                {debugging ? (
                  <span className="tx-badge debug-badge" title={t("正在调试存储过程")}>
                    {t("调试中")}</span>
                ) : null}
              </>
            ) : connectedCount > 0 ? (
              t("就绪 · {0} 个连接", { 0: connectedCount })
            ) : (
              t("未连接")
            )}
          </span>
          <span className="status-right">
            {activeTab?.kind === "table" && activeTab.total !== undefined ? (
              <span>
                {t("第")}{" "}{activeTab.page} / {totalPages} {t("页")}</span>
            ) : null}
            {activeResult ? (
              <span>
                {(activeResult.chunked?.total ?? activeResult.rows.length).toLocaleString()} {t("行")}{" "}{activeResult.truncated ? t(" · 已截断") : ""}
              </span>
            ) : null}
            {activeTab?.note ? <span>{activeTab.note}</span> : null}
          </span>
        </footer>
      </main>

      {/* 会话面板：全局，不依附当前标签页，所以挂在主区外侧。 */}
      {sessionsOpen ? (
        <SessionPanel
          groups={sessionGroups}
          onRefresh={refreshSessions}
          onKill={(connId, sessionId) => {
            void api
              .killSession(connId, sessionId)
              .then(() => api.sessions(connId).catch(() => {}))
              .catch((error) => toast(String(error)));
          }}
          onCancelQuery={(connId, sessionId) => {
            const group = sessionGroups.find((item) => item.connId === connId);
            if (!group) return;
            if (group.driver === "clickhouse") {
              // ClickHouse 的会话 id 就是 query_id，取消即 KILL QUERY。
              void api
                .killSession(connId, sessionId)
                .then(() => api.sessions(connId).catch(() => {}))
                .catch((error) => toast(String(error)));
              return;
            }
            if (!/^\d+$/.test(sessionId)) {
              toast(t("无法识别会话 id"));
              return;
            }
            const sql =
              group.driver === "mysql"
                ? `KILL QUERY ${sessionId}`
                : `SELECT pg_cancel_backend(${sessionId})`;
            void api
              .queryOnce(connId, sql)
              .then(() =>
                toast(t("已取消会话 {0} 的查询", { 0: sessionId })),
              )
              .catch((error) => toast(String(error)));
          }}
          onClose={() => setSessionsOpen(false)}
        />
      ) : null}

      {/* 锁等待面板：全局，PostgreSQL 用 pg_blocking_pids 给出阻塞链。 */}
      {locksOpen ? (
        <LocksPanel
          groups={lockGroups}
          onRefresh={refreshLocks}
          onKill={(connId, pid) => {
            void api
              .killSession(connId, pid)
              .then(() => api.locks(connId).catch(() => {}))
              .catch((error) => toast(String(error)));
          }}
          onClose={() => setLocksOpen(false)}
        />
      ) : null}

      {showInfo && ribbonConn && !narrow ? (
        <>
          <div
            className="panel-resizer"
            onMouseDown={info.startResize}
            title={t("拖动调整连接信息宽度")}
          />
          <InfoPane
            width={info.width}
            conn={ribbonConn}
            profile={
              model.profiles.find(
                (profile) => profile.id === ribbonConn.profileId,
              ) ?? null
            }
            driverLabel={
              model.drivers.find((driver) => driver.name === ribbonConn.driver)
                ?.displayName ?? ribbonConn.driver
            }
            onClose={() => setShowInfo(false)}
          />
        </>
      ) : null}

      {/* AI 助手：主窗口最右侧的全局面板，不占用查询编辑器旁边的辅助面板。 */}
      {aiOpen && !focusMode ? (
        <div
          className={`ai-panel-host${compact ? " overlay" : ""}`}
          style={
            {
              "--ai-width": `${aiWidth.width}px`,
            } as React.CSSProperties
          }
        >
          <div
            className="panel-resizer"
            onMouseDown={aiWidth.startResize}
            title={t("拖动调整 AI 面板宽度")}
          />
          {aiConn ? (
            <AiPanel
              connId={aiConn.id}
              connProfileId={aiConn.profileId}
              driver={aiConn.driver}
              namespace={aiNamespace}
              sql={aiSql}
              lastError={activeTab?.error ?? null}
              catalog={aiCatalog}
              resultContext={aiResultContext}
              onInsert={insertAiSql}
              onReplace={replaceAiSql}
              onRun={runAiSql}
              onOpenSettings={() => {
                setSettingsTab("ai");
                setSettingsOpen(true);
              }}
              onClose={() => setAiOpen(false)}
            />
          ) : (
            <aside className="side-panel ai-panel">
              <div className="side-panel-head">
                <strong>{t("AI 助手")}</strong>
                <div className="side-panel-actions">
                  <button className="btn btn-small" onClick={() => setAiOpen(false)}>
                    {t("关闭")}
                  </button>
                </div>
              </div>
              <div className="side-panel-empty">
                {t("先连接一个数据库，再使用 AI 助手。")}
              </div>
            </aside>
          )}
        </div>
      ) : null}
      </div>

      {dialog ? (
        <ConnectionDialog
          drivers={model.drivers}
          initial={dialog.initial}
          onClose={() => setDialog(null)}
          onSave={saveProfile}
        />
      ) : null}

      {errorQueue[0] ? (
        <ErrorDialog
          title={errorDialogTitle(errorQueue[0])}
          message={errorQueue[0].message}
          onClose={() => setErrorQueue((queue) => queue.slice(1))}
        />
      ) : null}

      {importResult ? (
        <ImportResultDialog
          result={importResult}
          title={importResultTitle}
          onClose={() => {
            setImportResult(null);
            setImportResultTitle(undefined);
          }}
        />
      ) : null}

      {exportConnections ? (
        <ConnectionExportDialog
          profiles={model.profiles}
          initialSelected={exportConnections.initialSelected}
          onClose={() => setExportConnections(null)}
          onToast={toast}
        />
      ) : null}

      {passphraseRequest ? (
        <PassphraseDialog
          title={t("输入口令")}
          description={t("这个连接文件里的密码已用口令加密，请输入导出时设置的口令。")}
          onSubmit={async (passphrase) => {
            try {
              const result = await api.importConnections(
                passphraseRequest.path,
                passphrase,
              );
              const profiles = await api.listProfiles();
              dispatch({ type: "setProfiles", profiles });
              setPassphraseRequest(null);
              setImportResult(result);
              setImportResultTitle(t("导入连接"));
              return null;
            } catch (error) {
              return String(error);
            }
          }}
          onCancel={() => setPassphraseRequest(null)}
        />
      ) : null}

      {savePreview ? (
        <SavePreviewDialog
          statements={savePreview.statements}
          inserts={savePreview.changes.inserts.length}
          updates={savePreview.changes.updates.length}
          deletes={savePreview.changes.deletes.length}
          onCancel={() => setSavePreview(null)}
          onConfirm={() => {
            const pending = savePreview;
            setSavePreview(null);
            applyTableChangesNow(pending.tab, pending.changes);
          }}
        />
      ) : null}

      {choicePrompt ? (
        <ChoiceDialog
          title={choicePrompt.title}
          message={choicePrompt.message}
          choices={choicePrompt.choices}
          onChoose={answerChoice}
          onCancel={() =>
            answerChoice(
              choicePrompt.choices[choicePrompt.choices.length - 1].id,
            )
          }
        />
      ) : null}

      {scriptError ? (
        <ScriptErrorDialog
          index={scriptError.index}
          message={scriptError.message}
          hasMore={scriptError.hasMore}
          onChoose={(choice: ScriptErrorChoice) => {
            const pending = scriptError;
            setScriptError(null);
            void invoke("script_error_choice", {
              connId: pending.connId,
              choice,
            }).catch((error) => toast(String(error)));
          }}
        />
      ) : null}

      {valueFilter !== null &&
      activeResult?.columns[valueFilter] &&
      activeConn &&
      groupSource ? (
        <ValueFilterDialog
          connId={activeConn.id}
          driver={activeConn.driver}
          namespace={groupNamespace}
          source={groupSource}
          column={activeResult.columns[valueFilter]}
          onApply={(condition) => {
            setValueFilter(null);
            applyGridFilter(condition);
          }}
          onClose={() => setValueFilter(null)}
        />
      ) : null}

      {exportFormat && activeResult ? (
        <ExportDialog
          initialFormat={exportFormat}
          columns={activeResult.columns.map((column) => column.name)}
          selectedRowCount={gridSelectionRef.current.length}
          onCancel={() => setExportFormat(null)}
          onExport={(request) => void runExport(request)}
        />
      ) : null}

      {pendingParams ? (
        <ParamDialog
          sql={pendingParams.sql}
          params={pendingParams.params}
          onCancel={() => setPendingParams(null)}
          onRun={(bound) => {
            const pending = pendingParams;
            setPendingParams(null);
            void runSql(pending.connId, pending.tabId, bound);
          }}
        />
      ) : null}
      {syncOpen ? (
        <DataSyncDialog
          conns={Object.values(model.conns)}
          initialTarget={
            activeTab?.kind === "table" && activeTab.table
              ? {
                  connId: activeTab.connId,
                  namespace: activeTab.namespace ?? null,
                  table: activeTab.table,
                }
              : undefined
          }
          onClose={() => setSyncOpen(false)}
        />
      ) : null}
      {transferOpen ? (
        <TransferDialog
          conns={Object.values(model.conns)}
          onClose={() => setTransferOpen(false)}
        />
      ) : null}
      {compareOpen ? (
        <SchemaCompareDialog
          conns={Object.values(model.conns)}
          onClose={() => setCompareOpen(false)}
        />
      ) : null}
      {settingsOpen ? (
        <SettingsDialog
          initialTab={settingsTab}
          onClose={() => setSettingsOpen(false)}
          onSaved={(settings) => {
            // 设置已落盘：同步快照，并应用到编辑器、结果网格与主题。
            adoptSettings(settings);
          }}
          onAiSaved={() => {
            toast(t("AI 设置已保存"));
            // 面板上的「尚未配置」提示要跟着更新。
            loadAiSettings();
          }}
        />
      ) : null}
      <AiConfirmDialog />

      {ddl ? (
        <DdlDialog
          table={ddl.table}
          ddl={ddl.ddl}
          driver={ddl.driver}
          onClose={() => setDdl(null)}
          onOpenInEditor={(sql) =>
            void openQueryTab(ddl.connId, sql, undefined, false, ddl.namespace)
          }
        />
      ) : null}

      {generator ? (
        <SqlGeneratorDialog
          table={generator.table}
          driver={generator.driver}
          namespace={generator.namespace}
          onClose={() => setGenerator(null)}
          onOpenInEditor={(sql) =>
            void openQueryTab(
              generator.connId,
              sql,
              undefined,
              false,
              generator.namespace,
            )
          }
        />
      ) : null}

      {sqlPreview ? (
        <SqlPreviewDialog
          title={sqlPreview.title}
          sql={sqlPreview.sql}
          warning={sqlPreview.warning}
          details={sqlPreview.details}
          confirmLabel={sqlPreview.confirmLabel}
          busy={sqlPreview.busy}
          onConfirm={() => void sqlPreview.onConfirm()}
          onClose={() => {
            if (!sqlPreview.busy) setSqlPreview(null);
          }}
        />
      ) : null}

      {prompt ? (
        <PromptDialog
          title={prompt.title}
          description={prompt.description}
          fields={prompt.fields}
          confirmLabel={prompt.confirmLabel}
          danger={prompt.danger}
          onCancel={() => setPrompt(null)}
          onSubmit={prompt.onSubmit}
        />
      ) : null}

      {dumpProgress ? (
        <DumpProgressDialog
          progress={dumpProgress}
          done={dumpProgress.done}
          onClose={() => setDumpProgress(null)}
        />
      ) : null}

      {scriptProgress ? (
        <ScriptProgressDialog
          progress={scriptProgress}
          done={scriptDone}
          onCancel={() => {
            // 先标记「正在停止」，后端在语句边界停下后才回 scriptDone。
            setScriptProgress((previous) =>
              previous ? { ...previous, cancelling: true } : previous,
            );
            void api.cancel(scriptProgress.connId).catch((error) =>
              toast(t("取消失败：{0}", { 0: String(error) })),
            );
          }}
          onClose={() => {
            setScriptProgress(null);
            setScriptDone(null);
            scriptFailuresRef.current = [];
          }}
        />
      ) : null}

      {sshPrompt ? (
        <SshPrompt
          profile={sshPrompt.profile}
          needPassword={sshPrompt.needPassword}
          needPassphrase={sshPrompt.needPassphrase}
          onSubmit={(password, passphrase) => {
            const pending = sshPrompt;
            setSshPrompt(null);
            void doConnect(
              pending.profile,
              password || undefined,
              passphrase || undefined,
            );
          }}
          onCancel={() => setSshPrompt(null)}
        />
      ) : null}

      {explainDialog ? (
        <ExplainOptionsDialog
          initial={explainOptions}
          onRun={(options) => {
            const pending = explainDialog;
            setExplainDialog(null);
            setExplainOptions(options);
            void runExplainWith(
              pending.connId,
              pending.sql,
              pending.namespace,
              options,
              pending.inTx,
            );
          }}
          onCancel={() => setExplainDialog(null)}
        />
      ) : null}

      {menu ? (
        <ContextMenu
          x={menu.x}
          y={menu.y}
          items={menu.items}
          onClose={() => setMenu(null)}
        />
      ) : null}

      {valueView ? (
        <ValueViewer
          column={valueView.column}
          typeName={valueView.typeName}
          value={valueView.value}
          source={valueView.source}
          onClose={() => setValueView(null)}
        />
      ) : null}

      {explain ? (
        <ExplainPanel
          driver={explain.driver}
          raw={explain.raw}
          onOpenRelation={(name) => {
            const conn = modelRef.current.conns[explain.connId];
            if (conn) void openTableTab(conn, explain.namespace, name);
          }}
          onSave={() => void saveExplainPlan()}
          onLoad={() => void loadExplainPlan()}
          onClose={() => setExplain(null)}
        />
      ) : null}

      {shortcutsOpen ? (
        <ShortcutsDialog isMac={isMac} onClose={() => setShortcutsOpen(false)} />
      ) : null}

      {confirmState ? (
        <InAppConfirmDialog
          request={confirmState.request}
          onResolve={resolveConfirm}
        />
      ) : null}

      {hiddenDialog ? (
        <HiddenObjectsDialog
          profile={hiddenDialog}
          onRestore={(keys) => restoreHidden(hiddenDialog, keys)}
          onClose={() => setHiddenDialog(null)}
        />
      ) : null}

      {extensionsDialog ? (
        <ExtensionsDialog
          conn={extensionsDialog.conn}
          onClose={() => setExtensionsDialog(null)}
          onChanged={() => setServerObjectsRefresh((count) => count + 1)}
        />
      ) : null}

      {maintenance ? (
        <MaintenanceDialog
          connId={maintenance.conn.id}
          driver={maintenance.conn.driver}
          namespace={maintenance.namespace}
          table={maintenance.table}
          kind={maintenance.kind}
          scope={maintenance.scope ?? "table"}
          database={
            maintenance.conn.currentDatabase ||
            model.profiles.find(
              (profile) => profile.id === maintenance.conn.profileId,
            )?.database ||
            null
          }
          production={isProductionConnection(
            model.profiles.find(
              (profile) => profile.id === maintenance.conn.profileId,
            ),
          )}
          onClose={() => setMaintenance(null)}
        />
      ) : null}

      {collectionInfo ? (
        <CollectionInfoDialog
          conn={collectionInfo.conn}
          namespace={collectionInfo.namespace}
          collection={collectionInfo.collection}
          onClose={() => setCollectionInfo(null)}
        />
      ) : null}

      {importer ? (
        <ImportWizard
          driver={importer.conn.driver}
          namespace={importer.namespace}
          initialTable={importer.table}
          tables={importTables}
          onImport={runImport}
          onClose={() => setImporter(null)}
        />
      ) : null}

      {multiExport ? (
        <MultiExportDialog
          conn={multiExport.conn}
          namespace={multiExport.namespace}
          onClose={() => setMultiExport(null)}
          onToast={toast}
        />
      ) : null}

      {model.toast ? <div className="toast">{model.toast}</div> : null}
    </div>
  );
}