import {
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
  type ClipboardEvent as ReactClipboardEvent,
  type KeyboardEvent as ReactKeyboardEvent,
  type MouseEvent as ReactMouseEvent,
} from "react";
import { isMacPlatform } from "../platform/app";
import type {
  Cell,
  CellValue,
  ColumnInfo,
  ResultSet,
  TableChanges,
  TableQuery,
} from "../types";
import { cellText, showingRowNumbers } from "../types";
import { api } from "../api";
import { quoteIdentifier } from "../sqlGenerator";
import {
  cellValueAt,
  chunkPending,
  chunkRows,
  ensureRange,
  subscribeChunked,
  warmup,
} from "../resultChunks";
import type { MenuItem } from "./ContextMenu";
import { RecordView } from "./RecordView";
import { ValueViewer } from "./ValueViewer";
import { t } from "../i18n";
import { isNumericType } from "../grouping";
import {
  booleanGlyph,
  isBooleanType,
  isDateLikeType,
  resultDisplay,
  sameCellValue,
  visualizeWhitespace,
} from "../gridDisplay";
import {
  conditionText,
  operatorsFor,
  type FilterOperator,
} from "../filterBy";
import {
  DEFAULT_COPY_OPTIONS,
  DEFAULT_TEXT_OPTIONS,
  toCsv,
  toHtml,
  toInsertSql,
  toJson,
  toMarkdown,
  toTsv,
  toUpdateSql,
  toXml,
} from "../format";

/** 「复制为」支持的格式。 */
type CopyFormat =
  | "tsv"
  | "tsvHeader"
  | "csv"
  | "html"
  | "markdown"
  | "json"
  | "xml"
  | "sql"
  | "sqlUpdate";

const DEFAULT_ROW_HEIGHT = 26;
const ROW_NUM_WIDTH = 56;
const OVERSCAN = 8;

/** 行高以 CSS 变量 --row-height 为准，避免 JS 与样式表各写一份数字。 */
function readRowHeight(): number {
  if (typeof window === "undefined") return DEFAULT_ROW_HEIGHT;
  const raw = getComputedStyle(document.documentElement).getPropertyValue(
    "--row-height",
  );
  const parsed = Number.parseFloat(raw);
  return Number.isFinite(parsed) && parsed > 0 ? parsed : DEFAULT_ROW_HEIGHT;
}

type Edits = Record<number, Record<number, CellValue>>;
type DraftRow = { values: Record<number, CellValue> };

type EditorKind =
  | "text"
  | "number"
  | "date"
  | "datetime"
  | "time"
  | "bool"
  | "enum";

function editorKindOf(typeName: string | null | undefined): EditorKind {
  const type = (typeName ?? "").trim().toLowerCase();
  if (type.startsWith("enum(")) return "enum";
  if (type === "date") return "date";
  if (/^(datetime|timestamp|smalldatetime)/.test(type)) return "datetime";
  if (/^time/.test(type)) return "time";
  if (/^(bool|boolean|bit\(1\)|tinyint\(1\))/.test(type)) return "bool";
  if (
    /(int|serial|numeric|decimal|number|real|double|float|money|uint)/.test(
      type,
    )
  ) {
    return "number";
  }
  return "text";
}

function enumOptionsOf(typeName: string | null | undefined): string[] {
  const match = /^enum\((.*)\)$/i.exec((typeName ?? "").trim());
  if (!match) return [];
  return match[1]
    .split(",")
    .map((item) => item.trim().replace(/^'(.*)'$/s, "$1").replace(/''/g, "'"));
}

/** 数据库文本 → 浏览器控件需要的格式。 */
function toEditorText(text: string, kind: EditorKind): string {
  switch (kind) {
    case "date":
      return text.slice(0, 10);
    case "datetime":
      return text.replace(" ", "T").slice(0, 19);
    case "time":
      return text.slice(0, 8);
    case "bool": {
      const lowered = text.trim().toLowerCase();
      if (["1", "true", "t", "yes", "y"].includes(lowered)) return "1";
      if (["0", "false", "f", "no", "n"].includes(lowered)) return "0";
      return "";
    }
    default:
      return text;
  }
}

/** 浏览器控件值 → 写回数据库的文本。 */
function fromEditorText(text: string, kind: EditorKind): string {
  if (kind === "datetime") return text.replace("T", " ");
  if (kind === "time" && text.length === 5) return `${text}:00`;
  return text;
}

type CellEditorProps = {
  kind: EditorKind;
  options: string[];
  text: string;
  /** 单列外键：编辑时列出被引用表的候选值。 */
  foreignKey?: ForeignKey | null;
  connId?: string;
  driver: string;
  onChange: (text: string) => void;
  onCommit: (direction?: "right" | "down") => void;
  onCancel: () => void;
};

/** 按列类型选择编辑控件：日期/时间用原生选择器，布尔/枚举用下拉，数值用 number。 */
function CellEditor({
  kind,
  options,
  text,
  foreignKey,
  connId,
  driver,
  onChange,
  onCommit,
  onCancel,
}: CellEditorProps) {
  function onKeyDown(event: ReactKeyboardEvent<HTMLElement>) {
    event.stopPropagation();
    if (event.key === "Enter") {
      event.preventDefault();
      onCommit("down");
    } else if (event.key === "Escape") {
      event.preventDefault();
      onCancel();
    } else if (event.key === "Tab") {
      event.preventDefault();
      onCommit("right");
    }
  }

  if (foreignKey && connId && foreignKey.columns.length === 1) {
    return (
      <ForeignKeyCellEditor
        foreignKey={foreignKey}
        connId={connId}
        driver={driver}
        text={text}
        onChange={onChange}
        onCommit={onCommit}
        onCancel={onCancel}
      />
    );
  }

  if (kind === "bool") {
    return (
      <select
        className="cell-input"
        autoFocus
        value={text}
        onChange={(event) => onChange(event.target.value)}
        onKeyDown={onKeyDown}
        onBlur={() => onCommit()}
      >
        <option value="">NULL</option>
        <option value="1">TRUE</option>
        <option value="0">FALSE</option>
      </select>
    );
  }

  if (kind === "enum") {
    return (
      <select
        className="cell-input"
        autoFocus
        value={text}
        onChange={(event) => onChange(event.target.value)}
        onKeyDown={onKeyDown}
        onBlur={() => onCommit()}
      >
        <option value="">NULL</option>
        {options.map((option) => (
          <option key={option} value={option}>
            {option}
          </option>
        ))}
      </select>
    );
  }

  const type =
    kind === "date"
      ? "date"
      : kind === "datetime"
        ? "datetime-local"
        : kind === "time"
          ? "time"
          : kind === "number"
            ? "number"
            : "text";

  return (
    <input
      className="cell-input"
      type={type}
      step={
        kind === "datetime" || kind === "time"
          ? 1
          : kind === "number"
            ? "any"
            : undefined
      }
      autoFocus
      value={text}
      onChange={(event) => onChange(event.target.value)}
      onFocus={(event) => {
        if (kind === "text") event.currentTarget.select();
      }}
      onKeyDown={onKeyDown}
      onBlur={() => onCommit()}
    />
  );
}

/**
 * 单列外键单元格：输入时给出被引用表前 200 行的候选值。
 *
 * 用 datalist 而不是 select：候选之外的值仍然可以手输，网络慢或表很大时
 * 也不会把编辑卡住。候选只查当前库，不跨连接。
 */
function ForeignKeyCellEditor({
  foreignKey,
  connId,
  driver,
  text,
  onChange,
  onCommit,
  onCancel,
}: {
  foreignKey: ForeignKey;
  connId: string;
  driver: string;
  text: string;
  onChange: (text: string) => void;
  onCommit: (direction?: "right" | "down") => void;
  onCancel: () => void;
}) {
  const listId = useId();
  const [options, setOptions] = useState<{ value: string; label: string }[]>([]);
  const [error, setError] = useState<string | null>(null);
  const refColumn = foreignKey.refColumns[0] ?? "";

  useEffect(() => {
    let alive = true;
    const table = quoteIdentifier(foreignKey.refTable, driver);
    const target = foreignKey.refNamespace
      ? `${quoteIdentifier(foreignKey.refNamespace, driver)}.${table}`
      : table;
    setError(null);
    api
      .queryOnce(connId, `SELECT * FROM ${target} LIMIT 200`)
      .then((result) => {
        if (!alive) return;
        const keyIndex = result.columns.findIndex(
          (column) => column.name.toLowerCase() === refColumn.toLowerCase(),
        );
        if (keyIndex < 0) {
          setError(t("被引用表里找不到列 {0}", { 0: refColumn }));
          return;
        }
        const next = result.rows
          .map((row) => {
            const raw = row[keyIndex];
            const value =
              raw === null || raw === undefined ? "" : cellText(raw as Cell);
            const label = row
              .map((cell, index) =>
                index === keyIndex ? "" : cellText(cell as Cell),
              )
              .filter(Boolean)
              .join(" · ")
              .slice(0, 80);
            return { value, label: label || value };
          })
          .filter((option) => option.value !== "");
        setOptions(next);
      })
      .catch((reason) => {
        if (alive) setError(String(reason));
      });
    return () => {
      alive = false;
    };
  }, [connId, driver, foreignKey.refNamespace, foreignKey.refTable, refColumn]);

  function onKeyDown(event: ReactKeyboardEvent<HTMLElement>) {
    event.stopPropagation();
    if (event.key === "Enter") {
      event.preventDefault();
      onCommit("down");
    } else if (event.key === "Escape") {
      event.preventDefault();
      onCancel();
    } else if (event.key === "Tab") {
      event.preventDefault();
      onCommit("right");
    }
  }

  return (
    <div
      className="cell-fk-editor"
      title={
        error ?? t("候选来自 {0}.{1}（前 200 行）", {
          0: foreignKey.refTable,
          1: refColumn,
        })
      }
    >
      <input
        className="cell-input"
        list={listId}
        autoFocus
        value={text}
        onChange={(event) => onChange(event.target.value)}
        onFocus={(event) => event.currentTarget.select()}
        onKeyDown={onKeyDown}
        onBlur={() => onCommit()}
      />
      <datalist id={listId}>
        {options.map((option) => (
          <option key={option.value} value={option.value}>
            {option.label}
          </option>
        ))}
      </datalist>
    </div>
  );
}

function measureWidths(result: ResultSet): number[] {
  return result.columns.map((column, index) => {
    let longest = column.name.length;
    const sample = result.rows.slice(0, 60);
    for (const row of sample) {
      const cell = row[index];
      const text = cellText(cell);
      if (text.length > longest) longest = text.length;
    }
    const width = Math.max(80, Math.min(340, longest * 8 + 30));
    return width;
  });
}

/** 按列类型把输入框文本转成可写回的值；空串视为 NULL。 */
function coerceValue(
  text: string,
  column: ColumnInfo | undefined,
  original: Cell | undefined,
): CellValue {
  if (text === "") return null;
  const type = (column?.typeName ?? "").toLowerCase();
  // 两个单引号表示空字符串；留空仍然是 NULL。
  const numericType =
    /(int|serial|numeric|decimal|number|real|double|float|money)/.test(type) ||
    typeof original === "number";
  if (text === "''" && !numericType) return "";
  if (type.includes("bool")) {
    const lowered = text.toLowerCase();
    if (["true", "t", "yes", "y", "1"].includes(lowered)) return 1;
    if (["false", "f", "no", "n", "0"].includes(lowered)) return 0;
  }
  const numeric = numericType;
  if (numeric) {
    const value = Number(text);
    if (Number.isFinite(value)) return value;
  }
  return text;
}

/** 聚合结果显示：整数不带小数，小数保留两位。 */
function formatNumber(value: number): string {
  if (Number.isInteger(value)) return value.toLocaleString();
  return value.toLocaleString(undefined, {
    minimumFractionDigits: 2,
    maximumFractionDigits: 2,
  });
}

/** 一条外键关系，与后端 `ForeignKeyDto` 对齐。 */
export type ForeignKey = {
  name: string | null;
  columns: string[];
  refTable: string;
  refNamespace: string | null;
  refColumns: string[];
};

/** 一条指向当前表的外键（反向引用），来源是整库结构（ER 图用的那份数据）。 */
export type IncomingReference = {
  /** 外键所在表。 */
  table: string;
  namespace: string | null;
  /** 外键列（在对方表里）。 */
  columns: string[];
  /** 被引用的列（在当前表里）。 */
  refColumns: string[];
  name: string | null;
};

/** 筛选操作符的显示名。 */
function filterOperatorLabel(operator: FilterOperator): string {
  switch (operator) {
    case "eq":
      return t("等于");
    case "ne":
      return t("不等于");
    case "gt":
      return t("大于");
    case "lt":
      return t("小于");
    case "like":
      return t("包含");
    case "in":
      return t("在选中的值中");
    case "isNull":
      return t("为 NULL");
    case "isNotNull":
      return t("不为 NULL");
  }
}

type Props = {
  result: ResultSet;
  /** 表数据页显示编辑工具栏。 */
  showEditBar?: boolean;
  /** 是否允许编辑（有主键且驱动支持）。 */
  editable?: boolean;
  editHint?: string | null;
  primaryKey?: string[];
  /** 表结构元数据（精确类型/枚举值），用于选择编辑控件。 */
  columns?: ColumnInfo[];
  saving?: boolean;
  /** 当前筛选与排序条件（表数据页）。 */
  query?: TableQuery;
  /** 应用筛选 + 排序（下推到 SQL）。 */
  onQueryChange?: (query: TableQuery) => void;
  /**
   * 打开值查看器。`row` / `col` 是这个值在结果里的位置，
   * 查看器用它向后端回取 BLOB 的完整内容。
   */
  onViewValue?: (
    column: string,
    typeName: string | null,
    value: Cell,
    row: number,
    col: number,
  ) => void;
  onSave?: (changes: TableChanges) => void;
  onDirtyChange?: (dirty: boolean) => void;
  onMenu?: (x: number, y: number, items: MenuItem[]) => void;
  /** 本表的外键关系，用于双击跳转。 */
  foreignKeys?: ForeignKey[];
  /** 双击有外键的单元格：跳到被引用的行。`rows` 的每一行按外键列顺序取值。 */
  onFollowForeignKey?: (fk: ForeignKey, rows: Cell[][]) => void;
  /** 驱动名，复制为 SQL 时决定标识符的引号与重复键写法。 */
  driver?: string;
  /** 连接 id：外键单元格的下拉候选要查被引用表。 */
  connId?: string;
  /** 表名，复制为 SQL 时作为 INSERT 的目标；查询结果没有表名。 */
  tableName?: string;
  /** 选中的行变化时通知外部（导出对话框的「仅选中的行」要用）。 */
  onSelectionChange?: (rows: number[]) => void;
  /** 无主键的表：用户点「用全部列定位并编辑」时回调（由调用方确认并放行）。 */
  onEnableEdit?: () => void;
  /** 按条件筛选当前结果（表数据页下推；查询页插入编辑器）。 */
  onFilter?: (condition: string) => void;
  /** 打开某一列的取值选择器。 */
  onPickValues?: (columnIndex: number) => void;
  /** WHERE 输入框的历史建议。 */
  filterSuggestions?: string[];
  /** 指向当前表的外键（反向导航）。 */
  incomingReferences?: IncomingReference[];
  /** 从「被引用于」跳转：`rows` 的每一行按被引用列顺序取值。 */
  onFollowReference?: (reference: IncomingReference, rows: Cell[][]) => void;
};

export function ResultGrid({
  result,
  showEditBar = false,
  editable = false,
  editHint,
  primaryKey = [],
  columns,
  saving = false,
  query,
  onQueryChange,
  onViewValue,
  onSave,
  onDirtyChange,
  onMenu,
  foreignKeys = [],
  onFollowForeignKey,
  driver = "",
  connId,
  tableName,
  onSelectionChange,
  onEnableEdit,
  onFilter,
  onPickValues,
  filterSuggestions,
  incomingReferences = [],
  onFollowReference,
}: Props) {
  const [widths, setWidths] = useState<number[]>(() => measureWidths(result));
  const [scrollTop, setScrollTop] = useState(0);
  /** 分块数据拉到新行时自增，用来触发重渲染。 */
  const [, setChunkVersion] = useState(0);
  /** 隐藏的列名。 */
  const [hiddenColumns, setHiddenColumns] = useState<Set<string>>(new Set());
  /** 列顺序（原始列下标）；为空表示按结果列的自然顺序。 */
  const [columnOrder, setColumnOrder] = useState<number[] | null>(null);
  /** 固定在左侧的列数（按当前列顺序的前 N 列）。 */
  const [pinnedCount, setPinnedCount] = useState(0);
  const [height, setHeight] = useState(320);
  const [rowHeight, setRowHeight] = useState(readRowHeight);
  /** 网格内查找条：查找文本、当前命中位置、跳转行号。 */
  const [findOpen, setFindOpen] = useState(false);
  const [findText, setFindText] = useState("");
  const [findCursor, setFindCursor] = useState(0);
  const [gotoText, setGotoText] = useState("");
  const filterListId = useId();

  // 外观密度会改写 --row-height：切换后重读一次，虚拟滚动按新行高重排。
  useEffect(() => {
    const reread = () => setRowHeight(readRowHeight());
    window.addEventListener("tessera-density", reread);
    return () => window.removeEventListener("tessera-density", reread);
  }, []);
  const [selection, setSelection] = useState<Set<number>>(new Set());
  const [copied, setCopied] = useState(false);
  const [edits, setEdits] = useState<Edits>({});
  /** 单元格撤销 / 重做：记录改动前后的值。 */
  const undoRef = useRef<
    { row: number; col: number; before: CellValue; after: CellValue }[]
  >([]);
  const redoRef = useRef<typeof undoRef.current>([]);
  const [deleted, setDeleted] = useState<Set<number>>(new Set());
  const [newRows, setNewRows] = useState<DraftRow[]>([]);
  const [selected, setSelected] = useState<{
    row: number;
    col: number;
  } | null>(null);
  /** 在值查看器里编辑长文本 / JSON / XML 的临时状态。 */
  const [valueEditor, setValueEditor] = useState<{
    row: number;
    col: number;
    column: string;
    typeName: string | null;
    value: Cell;
  } | null>(null);
  /** 结果的显示方式：表格（虚拟滚动网格）或表单（一行竖排）。 */
  const [layout, setLayout] = useState<"grid" | "form">("grid");
  /** 表单视图当前显示的行。 */
  const [formRow, setFormRow] = useState(0);
  const [editing, setEditing] = useState<{
    row: number;
    col: number;
    text: string;
  } | null>(null);
  /** 筛选条草稿；回车或点「应用」才下发。 */
  const [filterDraft, setFilterDraft] = useState(query?.filter ?? "");

  // 外部应用了筛选（右键「筛选」、取值选择器）时，把输入框同步成新的条件；
  // 用户正在输入但还没应用时 query 没变，不会被打断。
  useEffect(() => {
    setFilterDraft(query?.filter ?? "");
  }, [query?.filter]);
  const scroller = useRef<HTMLDivElement>(null);
  const anchor = useRef<number | null>(null);
  // 与 state 同步维护一份引用：输入框 blur 后立刻点“保存”时，
  // React 状态可能还没刷新，用 ref 保证最后一格不丢。
  const editsRef = useRef<Edits>({});
  const deletedRef = useRef<Set<number>>(new Set());
  const newRowsRef = useRef<DraftRow[]>([]);
  /** 滚动事件的 rAF 句柄，用来把一帧内的多次滚动合并成一次重渲染。 */
  const rafRef = useRef<number | null>(null);

  const chunked = result.chunked;
  /**
   * 行数：分块结果用后端报的总数，普通结果用本地数组长度。
   *
   * 分块时 `result.rows` 只装已经拉下来的部分，直接拿它算会少画行。
   */
  /**
   * 参与渲染的列。
   *
   * 隐藏列不参与布局，但**保留原始索引**——取值、编辑、外键都要用
   * `result.columns` 里的位置，不能用渲染顺序。
   */
  const visibleColumns = useMemo(() => {
    const columns = result.columns
      .map((column, index) => ({ column, index }))
      .filter(({ column }) => !hiddenColumns.has(column.name));
    if (!columnOrder || columnOrder.length !== result.columns.length) {
      return columns;
    }
    const rank = new Map(columnOrder.map((index, position) => [index, position]));
    return columns
      .slice()
      .sort(
        (left, right) =>
          (rank.get(left.index) ?? left.index) -
          (rank.get(right.index) ?? right.index),
      );
  }, [result.columns, hiddenColumns, columnOrder]);

  /** 可见列的原始下标：复制时按这个顺序取列，隐藏列不复制。 */
  const visibleColumnIndexes = useMemo(
    () => visibleColumns.map(({ index }) => index),
    [visibleColumns],
  );

  // 选中的行变化时通知外部：导出对话框的「仅选中的行」要读它。
  useEffect(() => {
    onSelectionChange?.(
      Array.from(selection).sort((left, right) => left - right),
    );
  }, [selection, onSelectionChange]);

  /** 每列的编辑控件类型与枚举选项：逐格跑正则会拖垮整屏渲染。 */
  const columnEditors = useMemo(
    () =>
      result.columns.map((column, index) => {
        const meta = columns?.[index] ?? column;
        const kind = editorKindOf(meta?.typeName);
        return {
          kind,
          options: kind === "enum" ? enumOptionsOf(meta?.typeName) : [],
        };
      }),
    [result.columns, columns],
  );

  /** 固定列的累计左偏移。第 i 个固定列的 left 是前面所有固定列宽度之和。 */
  const pinnedOffsets: number[] = [];
  // 行号列可以在设置里关掉：关掉后它不再占宽，固定列从最左边起算。
  const rowNumbers = showingRowNumbers();
  const display = resultDisplay();
  // base 必须在 markedValue 之前声明：cellAt 内部读 base，
  // 选中单元格触发重渲染时若 base 还在 TDZ 会直接白屏。
  const base = chunked ? chunked.total : result.rows.length;
  // 同值高亮：以当前选中单元格的值为准；NULL 不参与。
  const markedValue = selected
    ? cellAt(selected.row, selected.col)
    : undefined;
  {
    let left = rowNumbers ? ROW_NUM_WIDTH : 0;
    for (let i = 0; i < Math.min(pinnedCount, visibleColumns.length); i += 1) {
      pinnedOffsets.push(left);
      left += widths[visibleColumns[i].index] ?? 120;
    }
  }

  const columnCount = result.columns.length;
  const displayRows = base + newRows.length;
  /** 没取到的行画骨架条还是留空：只有还能继续取时才画。 */
  const canStillLoad = chunked ? chunkPending(chunked.resultId) : false;
  const dirty =
    Object.keys(edits).length > 0 || deleted.size > 0 || newRows.length > 0;

  useEffect(() => {
    setWidths(measureWidths(result));
    setSelection(new Set());
    setScrollTop(0);
    editsRef.current = {};
    deletedRef.current = new Set();
    newRowsRef.current = [];
    undoRef.current = [];
    redoRef.current = [];
    setEdits({});
    setDeleted(new Set());
    setNewRows([]);
    setSelected(null);
    setEditing(null);
    setHiddenColumns(new Set());
    setColumnOrder(null);
    setPinnedCount(0);
    if (scroller.current) scroller.current.scrollTop = 0;
  }, [result]);

  useEffect(() => {
    onDirtyChange?.(dirty);
  }, [dirty, onDirtyChange]);

  // Ctrl+滚轮调整行高（DBeaver 的网格缩放语义：改字体/行高，不改数据）。
  // 用原生监听并显式 passive:false，React 的合成 wheel 事件在部分环境里
  // 是 passive 的，preventDefault 会被忽略、连带触发 WebView 的页面缩放。
  useEffect(() => {
    const node = scroller.current;
    if (!node) return;
    const onWheel = (event: WheelEvent) => {
      if (!event.ctrlKey) return;
      event.preventDefault();
      setRowHeight((current) =>
        Math.max(18, Math.min(44, current + (event.deltaY < 0 ? 2 : -2))),
      );
    };
    node.addEventListener("wheel", onWheel, { passive: false });
    return () => node.removeEventListener("wheel", onWheel);
  }, []);

  // 外部条件变化（例如切表）时同步筛选条草稿。
  useEffect(() => {
    setFilterDraft(query?.filter ?? "");
  }, [query?.filter]);

  useEffect(() => {
    const node = scroller.current;
    if (!node) return;
    const observer = new ResizeObserver(() => setHeight(node.clientHeight));
    observer.observe(node);
    setHeight(node.clientHeight);
    return () => observer.disconnect();
  }, []);

  // 系统缩放/浏览器缩放会改变 --row-height 的解析结果，需要重新测量。
  useEffect(() => {
    const sync = () => setRowHeight(readRowHeight());
    const observer = new ResizeObserver(sync);
    observer.observe(document.documentElement);
    sync();
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    if (!newRows.length) return;
    const node = scroller.current;
    if (node) node.scrollTop = node.scrollHeight;
  }, [newRows.length]);

  const totalWidth =
    (rowNumbers ? ROW_NUM_WIDTH : 0) +
    widths.reduce((sum, width) => sum + width, 0);
  const start = Math.max(0, Math.floor(scrollTop / rowHeight) - OVERSCAN);
  const end = Math.min(
    displayRows,
    Math.ceil((scrollTop + height) / rowHeight) + OVERSCAN,
  );
  const visible: number[] = [];
  for (let index = start; index < end; index += 1) visible.push(index);

  // 可视区间落到还没拉取的部分时，向后端要数据。
  // 依赖里带 scrollTop 与 height，滚动就会重新判断一次。
  // 只在真的拉到了新行时才重渲染：无条件 setState 会把这里变成
  // 「渲染 → 拉取 → 渲染」的死循环，滚动时整窗都在重排。
  useEffect(() => {
    if (!chunked) return;
    let cancelled = false;
    void ensureRange(chunked.resultId, start, end).then((grew) => {
      if (grew && !cancelled) setChunkVersion((v) => v + 1);
    });
    return () => {
      cancelled = true;
    };
  }, [chunked?.resultId, start, end]);

  // 打开结果集时后台预热前几千行，滚动时少等网络。
  useEffect(() => {
    if (!chunked) return;
    warmup(chunked.resultId);
    return subscribeChunked(chunked.resultId, () =>
      setChunkVersion((v) => v + 1),
    );
  }, [chunked?.resultId]);

  /** 该列是否属于某条外键（复合外键的任一列都算）。 */
  function foreignKeyFor(columnName: string): ForeignKey | null {
    return foreignKeys.find((fk) => fk.columns.includes(columnName)) ?? null;
  }

  /** 参与取值的行：选中了多行（且点在其中）时用全部选中行，否则只当前行。 */
  function rowsWithRow(row: number): number[] {
    return selection.size > 1 && selection.has(row)
      ? Array.from(selection).sort((left, right) => left - right)
      : [row];
  }

  /** 按列名从若干行取值；列不存在时给 null。复合外键用它按列对齐。 */
  function valuesFor(rows: number[], columnNames: string[]): Cell[][] {
    return rows.map((row) =>
      columnNames.map((name) => {
        const index = result.columns.findIndex(
          (column) => column.name === name,
        );
        return index >= 0 ? (cellAt(row, index) ?? null) : null;
      }),
    );
  }

  /** 当前行（或多行）在某一列的文本值；NULL 保留为 null，BLOB 用预览文本。 */
  function valueTexts(row: number, col: number): (string | null)[] {
    return rowsWithRow(row).map((index) => {
      const cell = cellAt(index, col);
      if (cell === null || cell === undefined) return null;
      if (typeof cell === "object") return cell.preview;
      return String(cell);
    });
  }

  /**
   * 选中行的数值聚合。
   *
   * 只对当前选中的那一列算：用户选中一列数字时想看的是这一列的统计。
   * 没有选中列或该列不是数值时返回 `null`，脚注不显示聚合。
   */
  function aggregateOf(): {
    count: number;
    sum: number;
    avg: number;
    min: number;
    max: number;
  } | null {
    if (selection.size === 0 || !selected) return null;
    const col = selected.col;
    let count = 0;
    let sum = 0;
    let min = Infinity;
    let max = -Infinity;
    for (const row of selection) {
      const value = cellAt(row, col);
      if (typeof value !== "number" || !Number.isFinite(value)) continue;
      count += 1;
      sum += value;
      if (value < min) min = value;
      if (value > max) max = value;
    }
    if (count === 0) return null;
    return { count, sum, avg: sum / count, min, max };
  }

  function cellAt(row: number, col: number): Cell | undefined {
    if (row < base) {
      const rowEdits = edits[row];
      if (rowEdits && col in rowEdits) return rowEdits[col];
      // 直接按坐标取，不经过 `sliceRows`：后者每格都要新建一个数组，
      // 一屏几百格就是几百次无谓分配。
      if (chunked) return cellValueAt(chunked.resultId, row, col);
      return result.rows[row]?.[col];
    }
    const draft = newRows[row - base];
    if (!draft) return undefined;
    return col in draft.values ? draft.values[col] : undefined;
  }

  function cellIsDirty(row: number, col: number): boolean {
    if (row < base) return edits[row]?.[col] !== undefined;
    return newRows[row - base]?.values[col] !== undefined;
  }

  function isEditableCell(row: number, col: number): boolean {
    if (!editable || deleted.has(row)) return false;
    // rowid 是定位用的伪列，不能改成别的值。
    if (result.columns[col]?.name === "__rowid") return false;
    if (row >= base) return true;
    const cell = result.rows[row]?.[col];
    return cell === null || typeof cell !== "object";
  }

  /** 单元格当前生效的值（待提交的修改优先，其次是结果里的原值）。 */
  function currentValueOf(row: number, col: number): CellValue {
    if (row >= base) return newRowsRef.current[row - base]?.values[col] ?? null;
    const edited = editsRef.current[row]?.[col];
    if (edited !== undefined) return edited;
    const cell = result.rows[row]?.[col];
    return cell === undefined || cell === null || typeof cell === "object"
      ? null
      : cell;
  }

  /** 直接写值，不记撤销。撤销与重做自己调用它，避免把撤销动作又记一笔。 */
  function applyCellValue(row: number, col: number, value: CellValue) {
    if (row >= base) {
      const next = newRowsRef.current.map((draft, index) =>
        index === row - base
          ? { values: { ...draft.values, [col]: value } }
          : draft,
      );
      newRowsRef.current = next;
      setNewRows(next);
      return;
    }
    // 改回原值时把这个单元格的修改删掉：撤销到初始状态后不应再算「未保存」。
    const originalCell = result.rows[row]?.[col];
    const originalValue =
      originalCell === undefined ||
      originalCell === null ||
      typeof originalCell === "object"
        ? null
        : originalCell;
    const rowEdits = { ...(editsRef.current[row] ?? {}) };
    if (value === originalValue) delete rowEdits[col];
    else rowEdits[col] = value;
    const next = { ...editsRef.current };
    if (Object.keys(rowEdits).length === 0) delete next[row];
    else next[row] = rowEdits;
    editsRef.current = next;
    setEdits(next);
  }

  function setCellValue(row: number, col: number, value: CellValue) {
    const before = currentValueOf(row, col);
    if (before === value) return;
    undoRef.current = [
      ...undoRef.current,
      { row, col, before, after: value },
    ];
    redoRef.current = [];
    applyCellValue(row, col, value);
  }

  function undoEdit() {
    if (saving) return;
    const entry = undoRef.current.pop();
    if (!entry) return;
    redoRef.current = [...redoRef.current, entry];
    applyCellValue(entry.row, entry.col, entry.before);
    setEditing(null);
  }

  function redoEdit() {
    if (saving) return;
    const entry = redoRef.current.pop();
    if (!entry) return;
    undoRef.current = [...undoRef.current, entry];
    applyCellValue(entry.row, entry.col, entry.after);
    setEditing(null);
  }

  function move(row: number, col: number) {
    const nextRow = Math.max(0, Math.min(displayRows - 1, row));
    const nextCol = Math.max(0, Math.min(columnCount - 1, col));
    setSelected({ row: nextRow, col: nextCol });
    const node = scroller.current;
    if (node) {
      const top = nextRow * rowHeight;
      if (top < node.scrollTop) node.scrollTop = top;
      else if (top + rowHeight > node.scrollTop + node.clientHeight) {
        node.scrollTop = top + rowHeight - node.clientHeight;
      }
    }
  }

  function beginEdit(row: number, col: number, initial?: string) {
    if (!isEditableCell(row, col)) return;
    const current = cellAt(row, col);
    const text =
      initial ??
      (current === undefined || current === null ? "" : String(current));
    setSelected({ row, col });
    setEditing({ row, col, text });
  }

  function finishEdit(
    row: number,
    col: number,
    text: string,
    direction?: "right" | "down",
  ) {
    const original = row < base ? result.rows[row]?.[col] : undefined;
    setCellValue(row, col, coerceValue(text, result.columns[col], original));
    setEditing(null);
    if (direction === "right") move(row, col + 1);
    else if (direction === "down") move(row + 1, col);
  }

  function addRow() {
    if (!editable) return;
    const row = base + newRowsRef.current.length;
    newRowsRef.current = [...newRowsRef.current, { values: {} }];
    setNewRows(newRowsRef.current);
    setSelected({ row, col: 0 });
    scroller.current?.focus();
  }

  /** 复制当前选中行：非主键列带入原值，主键留空由数据库生成。 */
  function duplicateRow() {
    if (!editable || !selected) return;
    const values: Record<number, CellValue> = {};
    result.columns.forEach((column, index) => {
      if (primaryKey.includes(column.name) || column.name === "__rowid") return;
      const value = cellAt(selected.row, index);
      if (value === null || value === undefined) return;
      if (typeof value === "object") return;
      values[index] = value;
    });
    const row = base + newRowsRef.current.length;
    newRowsRef.current = [...newRowsRef.current, { values }];
    setNewRows(newRowsRef.current);
    setSelected({ row, col: 0 });
    scroller.current?.focus();
  }

  /** 粘贴制表符分隔的文本：从当前单元格开始填充，只读列跳过，末尾自动补行。 */
  function pasteText(text: string) {
    if (!editable || !text) return;
    const lines = text.replace(/\r\n?/g, "\n").split("\n");
    while (lines.length > 0 && lines[lines.length - 1] === "") lines.pop();
    if (lines.length === 0) return;
    const start = selected ?? { row: 0, col: visibleColumnIndexes[0] ?? 0 };
    const matrix = lines.map((line) => line.split("\t"));
    const needed = start.row + matrix.length - base;
    if (needed > newRowsRef.current.length) {
      const drafts = [...newRowsRef.current];
      while (drafts.length < needed) drafts.push({ values: {} });
      newRowsRef.current = drafts;
      setNewRows(drafts);
    }
    const totalRows = base + newRowsRef.current.length;
    matrix.forEach((cells, rowOffset) => {
      const row = start.row + rowOffset;
      if (row >= totalRows) return;
      cells.forEach((cellTextValue, colOffset) => {
        const col = start.col + colOffset;
        if (col >= result.columns.length) return;
        if (row < base && !isEditableCell(row, col)) return;
        const original = row < base ? result.rows[row]?.[col] : undefined;
        setCellValue(
          row,
          col,
          coerceValue(cellTextValue, result.columns[col], original),
        );
      });
    });
    scroller.current?.focus();
  }

  /** Windows / Linux 的原生 paste 事件入口；macOS 走 onGridKeyDown 的 ⌘V。 */
  function pasteFromClipboard(event: ReactClipboardEvent) {
    if (!editable) return;
    const text = event.clipboardData.getData("text/plain");
    if (!text) return;
    event.preventDefault();
    pasteText(text);
  }

  function deleteRows(rows: number[]) {
    if (!editable) return;
    if (!rows.length) return;
    const nextRows = newRowsRef.current.filter(
      (_, index) => !rows.includes(base + index),
    );
    newRowsRef.current = nextRows;
    setNewRows(nextRows);

    const existing = rows.filter((row) => row < base);
    const nextDeleted = new Set(deletedRef.current);
    for (const row of existing) nextDeleted.add(row);
    deletedRef.current = nextDeleted;
    setDeleted(nextDeleted);

    const nextEdits = { ...editsRef.current };
    for (const row of existing) delete nextEdits[row];
    editsRef.current = nextEdits;
    setEdits(nextEdits);

    setSelection(new Set());
    setSelected(null);
  }

  function deleteSelectedRows() {
    if (!editable) return;
    const rows = selection.size
      ? Array.from(selection)
      : selected
        ? [selected.row]
        : [];
    deleteRows(rows);
  }

  function resetChanges() {
    if (saving) return;
    editsRef.current = {};
    deletedRef.current = new Set();
    newRowsRef.current = [];
    undoRef.current = [];
    redoRef.current = [];
    setEdits({});
    setDeleted(new Set());
    setNewRows([]);
    setEditing(null);
    setSelection(new Set());
    setSelected(null);
  }

  function buildChanges(): TableChanges {
    // SQLite 无主键表会带一列 `__rowid`：优先用它单行定位，比全列匹配安全。
    // 没有 rowid 时才退回「全部列」。
    const keyNames = result.columns.some((column) => column.name === "__rowid")
      ? ["__rowid"]
      : primaryKey.length > 0
        ? primaryKey
        : result.columns.map((column) => column.name);
    const keyIndexes = keyNames
      .map((name) => result.columns.findIndex((column) => column.name === name))
      .filter((index) => index >= 0);

    const keyOf = (row: number) =>
      keyIndexes.map((index) => ({
        column: result.columns[index].name,
        value: (result.rows[row][index] ?? null) as CellValue,
      }));

    const deletes = Array.from(deletedRef.current)
      .filter((row) => row < base)
      .map(keyOf);

    const updates: TableChanges["updates"] = [];
    for (const [rawRow, rowEdits] of Object.entries(editsRef.current)) {
      const row = Number(rawRow);
      if (row >= base || deleted.has(row)) continue;
      const set: TableChanges["updates"][number]["set"] = [];
      for (const [rawCol, value] of Object.entries(rowEdits)) {
        const col = Number(rawCol);
        const original = result.rows[row]?.[col];
        if (original === value) continue;
        set.push({ column: result.columns[col].name, value });
      }
      if (set.length) updates.push({ key: keyOf(row), set });
    }

    const inserts = newRowsRef.current
      .map((draft) =>
        Object.entries(draft.values).map(([rawCol, value]) => ({
          column: result.columns[Number(rawCol)].name,
          value,
        })),
      )
      .filter((row) => row.length > 0);

    return { deletes, updates, inserts };
  }

  function save() {
    if (!editable || saving || !onSave) return;
    const changes = buildChanges();
    if (
      !changes.deletes.length &&
      !changes.updates.length &&
      !changes.inserts.length
    ) {
      // 编辑过但又改回原值：直接清掉待提交状态。
      resetChanges();
      return;
    }
    onSave(changes);
  }

  function copyCell(row: number, col: number) {
    const value = cellAt(row, col);
    void writeClipboard(value === undefined ? "" : cellText(value));
  }

  /**
   * 复制 / 查找使用的结果：分块结果的行在本模块缓存里，
   * `result.rows` 只有空壳，直接用会复制出一片 NULL。
   */
  function dataResult(): ResultSet {
    const chunked = result.chunked;
    if (!chunked) return result;
    return { ...result, rows: chunkRows(chunked.resultId) };
  }

  /** 复制时使用的行下标：有选中行用选中的，否则用全部已加载的行。 */
  function rowsToCopy(): number[] {
    return selection.size
      ? Array.from(selection).sort((a, b) => a - b)
      : dataResult().rows.map((_, index) => index);
  }

  function copyRow(row: number) {
    if (row >= base) {
      // 新增行还没有进结果集：临时拼一份只有这一行的结果，走同一套引号规则。
      const draft = newRows[row - base];
      const cells = result.columns.map(
        (_, index) => (draft?.values[index] ?? null) as Cell,
      );
      void writeClipboard(
        toTsv({ ...result, rows: [cells] }, { columns: visibleColumnIndexes }),
      );
      return;
    }
    void writeClipboard(toTsv(dataResult(), { rows: [row], columns: visibleColumnIndexes }));
  }

  function copySelection() {
    if (selected && selection.size === 0) {
      copyCell(selected.row, selected.col);
      return;
    }
    void writeClipboard(
      toTsv(dataResult(), { rows: rowsToCopy(), columns: visibleColumnIndexes }),
    );
  }

  /** 复制为指定格式。没有选中行时复制已加载的全部行。 */
  function copyAs(format: CopyFormat) {
    const source = dataResult();
    const slice = { rows: rowsToCopy(), columns: visibleColumnIndexes };
    let text = "";
    switch (format) {
      case "tsv":
        text = toTsv(source, slice);
        break;
      case "tsvHeader":
        text = toTsv(source, slice, { ...DEFAULT_COPY_OPTIONS, header: true });
        break;
      case "csv":
        // 复制不带 BOM：粘到文本编辑器里不该出现不可见字符。
        text = toCsv(source, slice, { ...DEFAULT_TEXT_OPTIONS, bom: false });
        break;
      case "html":
        text = toHtml(source, slice);
        break;
      case "markdown":
        text = toMarkdown(source, slice);
        break;
      case "json":
        text = toJson(source, slice);
        break;
      case "xml":
        text = toXml(source, slice);
        break;
      case "sql":
        text = toInsertSql(
          source,
          tableName ?? "result",
          slice,
          { rowsPerStatement: 1, conflict: "none" },
          driver,
        );
        break;
      case "sqlUpdate":
        text = toUpdateSql(
          source,
          tableName ?? "result",
          slice,
          driver,
          primaryKey,
        );
        break;
    }
    if (text) void writeClipboard(text);
  }

  /** 复制可见列的名字，用制表符分隔。 */
  function copyColumnNames() {
    const text = visibleColumnIndexes
      .map((index) => result.columns[index].name)
      .join("\t");
    if (text) void writeClipboard(text);
  }

  async function writeClipboard(text: string) {
    try {
      await navigator.clipboard.writeText(text);
    } catch {
      const area = document.createElement("textarea");
      area.value = text;
      document.body.appendChild(area);
      area.select();
      document.execCommand("copy");
      area.remove();
    }
    setCopied(true);
    window.setTimeout(() => setCopied(false), 1200);
  }

  function openMenu(
    event: ReactMouseEvent,
    row: number,
    col: number,
  ) {
    if (!onMenu) return;
    event.preventDefault();
    setSelected({ row, col });
    const column = result.columns[col];
    // 「筛选」子菜单：操作符按列类型裁剪；多选时 IN 用选中的各行取值。
    const filterItems: MenuItem[] =
      onFilter && column
        ? operatorsFor(column.typeName, true).map((operator) => ({
            label: filterOperatorLabel(operator),
            onClick: () => {
              const values =
                operator === "isNull" || operator === "isNotNull"
                  ? []
                  : valueTexts(row, col).slice(0, 200);
              onFilter(
                conditionText(
                  column.name,
                  column.typeName,
                  operator,
                  values,
                  driver,
                ),
              );
            },
          }))
        : [];
    // 「被引用于」子菜单：只有本列是被引用的列时才出现。
    const referenceItems: MenuItem[] =
      onFollowReference && column
        ? incomingReferences
            .filter((reference) => reference.refColumns.includes(column.name))
            .map((reference) => ({
              label: `${reference.table} (${reference.columns.join(", ")})`,
              onClick: () =>
                onFollowReference(
                  reference,
                  valuesFor(rowsWithRow(row), reference.refColumns),
                ),
            }))
        : [];
    const items: MenuItem[] = [
      { label: t("复制单元格"), onClick: () => copyCell(row, col) },
      { label: t("复制整行"), onClick: () => copyRow(row) },
      {
        label: t("复制为"),
        children: [
          { label: "CSV", onClick: () => copyAs("csv") },
          { label: t("制表符分隔（带表头）"), onClick: () => copyAs("tsvHeader") },
          { label: "Markdown", onClick: () => copyAs("markdown") },
          { label: "HTML", onClick: () => copyAs("html") },
          { label: "JSON", onClick: () => copyAs("json") },
          { label: "XML", onClick: () => copyAs("xml") },
          { label: t("SQL INSERT"), onClick: () => copyAs("sql") },
          { label: t("SQL UPDATE"), onClick: () => copyAs("sqlUpdate") },
        ],
      },
      { label: t("复制列名"), onClick: copyColumnNames },
      ...(filterItems.length
        ? ([
            { label: t("筛选"), children: filterItems },
            { separator: true },
          ] as MenuItem[])
        : []),
      ...(referenceItems.length
        ? ([
            { label: t("被引用于"), children: referenceItems },
          ] as MenuItem[])
        : []),
      { separator: true },
      {
        label: t("在值查看器中编辑…"),
        disabled: !isEditableCell(row, col),
        onClick: () =>
          setValueEditor({
            row,
            col,
            column: column?.name ?? "",
            typeName: column?.typeName ?? null,
            value: cellAt(row, col) ?? null,
          }),
      },
      {
        label: t("设置为 NULL"),
        disabled: !isEditableCell(row, col),
        onClick: () => setCellValue(row, col, null),
      },
      {
        // 空串与 NULL 是两回事：NOT NULL 列只能写空串（Navicat 手册 p89）。
        label: t("设置为空白字符串"),
        disabled: !isEditableCell(row, col),
        onClick: () => setCellValue(row, col, ""),
      },
      {
        label: t("生成 UUID"),
        disabled: !isEditableCell(row, col),
        onClick: () => setCellValue(row, col, crypto.randomUUID()),
      },
      {
        label: t("恢复原值"),
        disabled: !isEditableCell(row, col),
        onClick: () => {
          if (row >= base) {
            setCellValue(row, col, null);
            return;
          }
          const original = result.rows[row]?.[col];
          setCellValue(
            row,
            col,
            original === null || original === undefined ||
              typeof original === "object"
              ? null
              : original,
          );
        },
      },
      { separator: true },
      {
        label: t("固定到「{0}」为止", { 0: result.columns[col]?.name ?? "" }),
        onClick: () => setPinnedCount(col + 1),
      },
      {
        label: t("取消固定"),
        disabled: pinnedCount === 0,
        onClick: () => setPinnedCount(0),
      },
      {
        label: t("隐藏此列"),
        onClick: () => {
          const name = result.columns[col]?.name;
          if (!name) return;
          setHiddenColumns((previous) => new Set(previous).add(name));
        },
      },
      {
        label: t("显示全部列"),
        disabled: hiddenColumns.size === 0,
        onClick: () => setHiddenColumns(new Set()),
      },
      { separator: true },
      {
        label: t("添加记录"),
        disabled: !editable,
        onClick: addRow,
      },
      {
        label: t("复制当前记录"),
        disabled: !editable || !selected,
        onClick: duplicateRow,
      },
      {
        label: t("删除记录"),
        disabled: !editable,
        onClick: () => {
          // 直接删右键点中的那一行：闭包里的 `selected` 是打开菜单时的
          // 旧状态，先 setSelected 再读它会删掉上一行的选择。
          deleteRows([row]);
        },
      },
      { separator: true },
      {
        label: t("保存更改"),
        disabled: !editable || !dirty || saving,
        onClick: save,
      },
      {
        label: t("取消更改"),
        disabled: !dirty || saving,
        onClick: resetChanges,
      },
    ];
    onMenu(event.clientX, event.clientY, items);
  }

  /** 左右移动一列（按当前可见顺序换位）。 */
  function moveColumn(originalIndex: number, delta: number) {
    const order =
      columnOrder && columnOrder.length === result.columns.length
        ? [...columnOrder]
        : result.columns.map((_, index) => index);
    const position = order.indexOf(originalIndex);
    const target = position + delta;
    if (position < 0 || target < 0 || target >= order.length) return;
    [order[position], order[target]] = [order[target], order[position]];
    setColumnOrder(order);
  }

  /** 按已加载内容或窗口宽度调整列宽。 */
  function fitWidths(mode: "content" | "screen") {
    const next = widths.slice();
    if (mode === "content") {
      for (const { column, index } of visibleColumns) {
        let longest = column.name.length;
        for (const row of result.rows.slice(0, 500)) {
          const cell = row[index];
          if (cell === null || cell === undefined) continue;
          const text = cellText(cell);
          if (text.length > longest) longest = text.length;
        }
        next[index] = Math.max(80, Math.min(640, longest * 8 + 30));
      }
      setWidths(next);
      return;
    }
    const total = scroller.current?.clientWidth ?? 0;
    const current = visibleColumns.reduce(
      (sum, { index }) => sum + (widths[index] ?? 120),
      0,
    );
    if (!total || !current) return;
    const scale = total / current;
    for (const { index } of visibleColumns) {
      next[index] = Math.max(60, Math.round((widths[index] ?? 120) * scale));
    }
    setWidths(next);
  }

  /** 把当前结果里整列都是 NULL / 空串的列隐藏掉。 */
  function hideEmptyColumns() {
    const sample = result.rows.slice(0, 200);
    if (sample.length === 0) return;
    const empty = result.columns.filter((column, index) => {
      if (hiddenColumns.has(column.name)) return false;
      return sample.every((row) => {
        const cell = row[index];
        return cell === null || cell === undefined || cell === "";
      });
    });
    if (empty.length === 0) return;
    setHiddenColumns((previous) => {
      const next = new Set(previous);
      for (const column of empty) next.add(column.name);
      return next;
    });
  }

  /** 输入列名并把横向滚动定位到那一列。 */
  function goToColumn() {
    const name = window.prompt(t("跳转到列（输入列名）"), "");
    if (!name) return;
    const position = visibleColumns.findIndex(
      ({ column }) => column.name.toLowerCase() === name.trim().toLowerCase(),
    );
    if (position < 0) return;
    const target = visibleColumns[position];
    let left = rowNumbers ? ROW_NUM_WIDTH : 0;
    for (let i = 0; i < position; i += 1) {
      left += widths[visibleColumns[i].index] ?? 120;
    }
    if (scroller.current) scroller.current.scrollLeft = Math.max(0, left - 24);
    setSelected({ row: selected?.row ?? 0, col: target.index });
  }

  /** 列头右键菜单：按值筛选、固定、隐藏。 */
  function openHeaderMenu(event: ReactMouseEvent, col: number, name: string) {
    if (!onMenu) return;
    event.preventDefault();
    const items: MenuItem[] = [];
    if (onPickValues) {
      items.push({ label: t("按值筛选…"), onClick: () => onPickValues(col) });
      items.push({ separator: true });
    }
    items.push(
      {
        label: t("固定到「{0}」为止", { 0: name }),
        onClick: () => setPinnedCount(col + 1),
      },
      {
        label: t("取消固定"),
        disabled: pinnedCount === 0,
        onClick: () => setPinnedCount(0),
      },
      {
        label: t("隐藏此列"),
        onClick: () =>
          setHiddenColumns((previous) => new Set(previous).add(name)),
      },
      {
        label: t("显示全部列"),
        disabled: hiddenColumns.size === 0,
        onClick: () => setHiddenColumns(new Set()),
      },
      { separator: true },
      { label: t("左移此列"), onClick: () => moveColumn(col, -1) },
      { label: t("右移此列"), onClick: () => moveColumn(col, 1) },
      { label: t("适应内容宽度"), onClick: () => fitWidths("content") },
      { label: t("适应窗口宽度"), onClick: () => fitWidths("screen") },
      {
        label: t("隐藏空列"),
        disabled: result.rows.length === 0,
        onClick: hideEmptyColumns,
      },
      { label: t("跳转到列…"), onClick: goToColumn },
    );
    onMenu(event.clientX, event.clientY, items);
  }

  /** 已加载行里匹配查找文本的单元格；最多 500 个，避免大结果集卡住。 */
  function findMatches(): { row: number; col: number }[] {
    const needle = findText.trim().toLowerCase();
    if (!needle) return [];
    const rows = dataResult().rows;
    const matches: { row: number; col: number }[] = [];
    for (let row = 0; row < rows.length; row += 1) {
      for (const col of visibleColumnIndexes) {
        const cell = rows[row]?.[col];
        if (cell === null || cell === undefined) continue;
        const text = typeof cell === "object" ? cell.preview : String(cell);
        if (text.toLowerCase().includes(needle)) {
          matches.push({ row, col });
          if (matches.length >= 500) return matches;
        }
      }
    }
    return matches;
  }

  /** 滚动到单元格（虚拟滚动没有 DOM 节点可滚动到，直接改 scrollTop）。 */
  function revealCell(row: number) {
    const viewport = scroller.current;
    if (!viewport) return;
    const top = row * rowHeight;
    if (
      top < viewport.scrollTop ||
      top + rowHeight > viewport.scrollTop + viewport.clientHeight
    ) {
      viewport.scrollTop = Math.max(0, top - viewport.clientHeight / 3);
    }
  }

  /** 跳到下一个/上一个匹配（`delta` 为 1 或 -1）。 */
  function jumpToMatch(delta: number) {
    const matches = findMatches();
    if (matches.length === 0) return;
    const next = (findCursor + delta + matches.length) % matches.length;
    setFindCursor(next);
    const target = matches[next];
    setSelected(target);
    setSelection(new Set([target.row]));
    revealCell(target.row);
  }

  /** 跳到指定行号（1 基，与行号列一致）。 */
  function jumpToRow() {
    const row = Number(gotoText) - 1;
    if (!Number.isInteger(row) || row < 0 || row >= dataResult().rows.length) return;
    setSelected({ row, col: visibleColumnIndexes[0] ?? 0 });
    setSelection(new Set([row]));
    revealCell(row);
  }

  /** 跳到下一个 / 上一个与当前单元格同值的单元格（Ctrl+. / Ctrl+,）。 */
  function jumpToValueMatch(direction: 1 | -1) {
    if (!selected) return;
    const target = cellAt(selected.row, selected.col);
    if (target === undefined || target === null) return;
    const matches: { row: number; col: number }[] = [];
    for (const row of visible) {
      for (const { index } of visibleColumns) {
        if (sameCellValue(cellAt(row, index), target)) {
          matches.push({ row, col: index });
        }
      }
    }
    if (matches.length === 0) return;
    const current = matches.findIndex(
      (item) => item.row === selected.row && item.col === selected.col,
    );
    const next =
      current < 0
        ? 0
        : (current + direction + matches.length) % matches.length;
    move(matches[next].row, matches[next].col);
  }

  function onGridKeyDown(event: ReactKeyboardEvent) {
    const target = event.target as HTMLElement;
    if (target.tagName === "INPUT" || target.tagName === "TEXTAREA") return;
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "f") {
      // 网格里 Ctrl+F 是查找网格，不是编辑器里的查找替换。
      event.preventDefault();
      setFindOpen(true);
      return;
    }
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "g") {
      event.preventDefault();
      setFindOpen(true);
      return;
    }
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "c") {
      event.preventDefault();
      copySelection();
      return;
    }
    if (event.metaKey && isMacPlatform() && event.key.toLowerCase() === "v") {
      // macOS 没有原生 Edit 菜单，⌘V 不会触发 paste 事件，读剪贴板自行填充。
      // Windows / Linux 仍走原生 onPaste，避免双重粘贴。
      event.preventDefault();
      void navigator.clipboard
        .readText()
        .then((text) => pasteText(text))
        .catch(() => {});
      return;
    }
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "s") {
      event.preventDefault();
      save();
      return;
    }
    if (
      (event.ctrlKey || event.metaKey) &&
      event.key.toLowerCase() === "z" &&
      !event.shiftKey
    ) {
      event.preventDefault();
      undoEdit();
      return;
    }
    if (
      (event.ctrlKey || event.metaKey) &&
      (event.key.toLowerCase() === "y" ||
        (event.key.toLowerCase() === "z" && event.shiftKey))
    ) {
      event.preventDefault();
      redoEdit();
      return;
    }
    if (
      (event.ctrlKey || event.metaKey) &&
      (event.key === "." || event.key === ",")
    ) {
      event.preventDefault();
      jumpToValueMatch(event.key === "." ? 1 : -1);
      return;
    }
    if (!selected) return;
    const { row, col } = selected;
    if (event.key === "Enter" || event.key === "F2") {
      event.preventDefault();
      beginEdit(row, col);
    } else if (event.key === "Delete" || event.key === "Backspace") {
      if (isEditableCell(row, col)) {
        event.preventDefault();
        setCellValue(row, col, null);
      }
    } else if (event.key === "ArrowDown") {
      event.preventDefault();
      move(row + 1, col);
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      move(row - 1, col);
    } else if (event.key === "ArrowRight") {
      event.preventDefault();
      move(row, col + 1);
    } else if (event.key === "ArrowLeft") {
      event.preventDefault();
      move(row, col - 1);
    } else if (event.key === "Tab") {
      event.preventDefault();
      move(row, col + 1);
    } else if (
      event.key.length === 1 &&
      !event.ctrlKey &&
      !event.metaKey &&
      !event.altKey
    ) {
      beginEdit(row, col, event.key);
    }
  }

  const saveRef = useRef(save);
  saveRef.current = save;

  useEffect(() => {
    if (!editable) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.defaultPrevented) return;
      // 只有焦点在网格里才保存单元格改动；否则编辑器里的 Ctrl+S
      // 会同时触发「保存 SQL 文件」和这里的保存，改动会被提交两次。
      const active = document.activeElement as HTMLElement | null;
      if (!active?.closest(".grid-wrap")) return;
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "s") {
        event.preventDefault();
        saveRef.current();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [editable]);

  function startResize(event: ReactMouseEvent, index: number) {
    event.preventDefault();
    event.stopPropagation();
    const startX = event.clientX;
    const startWidth = widths[index];
    const onMove = (moveEvent: MouseEvent) => {
      setWidths((previous) => {
        const next = previous.slice();
        next[index] = Math.max(
          56,
          Math.min(640, startWidth + moveEvent.clientX - startX),
        );
        return next;
      });
    };
    const onUp = () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
    };
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
  }

  function onRowClick(event: ReactMouseEvent, index: number) {
    if (event.shiftKey && anchor.current !== null) {
      const from = Math.min(anchor.current, index);
      const to = Math.max(anchor.current, index);
      const next = new Set<number>();
      for (let i = from; i <= to; i += 1) next.add(i);
      setSelection(next);
    } else if (event.ctrlKey || event.metaKey) {
      const next = new Set(selection);
      if (next.has(index)) next.delete(index);
      else next.add(index);
      setSelection(next);
      anchor.current = index;
    } else {
      setSelection(new Set([index]));
      anchor.current = index;
    }
    setSelected(null);
    scroller.current?.focus();
  }

  function onCellClick(event: ReactMouseEvent, row: number, col: number) {
    event.stopPropagation();
    setSelected({ row, col });
    setSelection(new Set());
    scroller.current?.focus();
    // 新增行单击即进入编辑。
    if (row >= base && isEditableCell(row, col)) beginEdit(row, col);
  }

  const changedRows = Object.values(edits).filter(
    (row) => Object.keys(row).length > 0,
  ).length;

  return (
    <div className="grid-wrap">
      {query && onQueryChange ? (
        <div className="grid-toolbar grid-filterbar">
          <label className="grid-filter">
            WHERE
            <input
              className="grid-filter-input"
              list={filterSuggestions?.length ? filterListId : undefined}
              placeholder={t("例如 status = 'paid' AND amount > 100")}
              value={filterDraft}
              onChange={(event) => setFilterDraft(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "Enter") {
                  event.preventDefault();
                  onQueryChange({ filter: filterDraft, order: query.order });
                }
              }}
            />
            {filterSuggestions?.length ? (
              <datalist id={filterListId}>
                {filterSuggestions.map((suggestion) => (
                  <option key={suggestion} value={suggestion} />
                ))}
              </datalist>
            ) : null}
          </label>
          <button
            className="btn small primary"
            onClick={() => onQueryChange({ filter: filterDraft, order: query.order })}
          >
            {t("应用")}</button>
          <button
            className="btn small"
            onClick={() => {
              setFilterDraft("");
              onQueryChange({ filter: "", order: query.order });
            }}
            disabled={!filterDraft && !query.filter}
          >
            {t("清除")}</button>
          {query.order.length > 0 ? (
            <span className="grid-order">
              {t("排序：")}{query.order.map((key) => `${key.column} ${key.descending ? "↓" : "↑"}`).join("，")}
            </span>
          ) : null}
          <span className="spacer" />
          {query.order.length > 0 ? (
            <button
              className="btn small"
              onClick={() => onQueryChange({ filter: query.filter, order: [] })}
            >
              {t("清除排序")}</button>
          ) : null}
        </div>
      ) : null}
      {showEditBar ? (
        <div className="grid-toolbar">
          <button
            className="btn small"
            onClick={addRow}
            disabled={!editable || saving}
            title={t("添加记录")}
          >
            {t("＋ 添加记录")}</button>
          <button
            className="btn small"
            onClick={deleteSelectedRows}
            disabled={!editable || saving || (!selection.size && !selected)}
            title={t("删除选中记录")}
          >
            {t("－ 删除记录")}</button>
          <span className="sep" />
          <button
            className="btn small primary"
            onClick={save}
            disabled={!editable || !dirty || saving}
            title={t("保存更改 (Ctrl+S)")}
          >
            {t("保存")}</button>
          <button
            className="btn small"
            onClick={resetChanges}
            disabled={!dirty || saving}
            title={t("放弃所有未保存的更改")}
          >
            {t("取消")}</button>
          <span className="spacer" />
          {!editable && onEnableEdit ? (
            <button className="btn small" onClick={onEnableEdit}>
              {t("用全部列定位并编辑")}
            </button>
          ) : null}
          {!editable && editHint ? (
            <span className="grid-hint">{editHint}</span>
          ) : null}
          {editable && dirty ? (
            <span className="grid-dirty">
              {t("未保存：新增")}{" "}{newRows.length} {t("· 修改")}{" "}{changedRows} {t("· 删除")}{" "}
              {deleted.size}
            </span>
          ) : null}
          {saving ? <span className="grid-hint">{t("正在保存…")}</span> : null}
        </div>
      ) : null}

      <div className="grid-toolbar grid-viewbar">
        <span className="grid-view-label">{t("视图")}</span>
        <button
          className={`btn small${layout === "grid" ? " primary" : ""}`}
          onClick={() => setLayout("grid")}
          title={t("表格视图")}
        >
          {t("表格")}</button>
        <button
          className={`btn small${layout === "form" ? " primary" : ""}`}
          onClick={() => {
            // 从当前选中的行开始看；没选中时从第一行开始。
            setFormRow(selected?.row ?? 0);
            setLayout("form");
          }}
          title={t("表单视图：把一行竖排显示，适合列很多的结果")}
        >
          {t("表单")}</button>
        {layout === "form" && (dirty || deleted.size > 0 || newRows.length > 0) ? (
          <span className="grid-hint">{t("表单视图只读；修改数据请切回表格视图")}</span>
        ) : null}
      </div>

      {findOpen ? (
        <div className="grid-toolbar grid-findbar">
          <input
            autoFocus
            className="grid-filter-input"
            placeholder={t("查找已加载的行")}
            value={findText}
            onChange={(event) => {
              setFindText(event.target.value);
              setFindCursor(0);
            }}
            onKeyDown={(event) => {
              if (event.key === "Enter") {
                event.preventDefault();
                jumpToMatch(event.shiftKey ? -1 : 1);
              } else if (event.key === "Escape") {
                setFindOpen(false);
              }
            }}
          />
          <span className="grid-hint">
            {findText.trim()
              ? t("{0} 个匹配", { 0: findMatches().length })
              : t("输入要查找的内容")}
          </span>
          <button className="btn small" onClick={() => jumpToMatch(1)}>
            {t("下一个")}
          </button>
          <input
            className="grid-goto"
            placeholder={t("行号")}
            value={gotoText}
            onChange={(event) => setGotoText(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "Enter") {
                event.preventDefault();
                jumpToRow();
              }
            }}
          />
          <button className="btn small" onClick={jumpToRow}>
            {t("跳转")}
          </button>
          <button className="btn small" onClick={() => setFindOpen(false)}>
            ×
          </button>
        </div>
      ) : null}

      {layout === "form" ? (
        <RecordView
          result={result}
          columns={columns}
          row={Math.min(formRow, Math.max(0, displayRows - 1))}
          total={displayRows}
          valueAt={(col) =>
            chunked
              ? cellValueAt(chunked.resultId, formRow, col)
              : result.rows[formRow]?.[col]
          }
          onRowChange={(row) => {
            setFormRow(row);
            // 分块结果：目标行还没加载时先把它取回来。
            if (chunked) void ensureRange(chunked.resultId, row, row);
          }}
          onViewValue={(col) => {
            const column = result.columns[col];
            if (!column) return;
            const value = chunked
              ? cellValueAt(chunked.resultId, formRow, col)
              : result.rows[formRow]?.[col];
            if (value !== undefined) {
              onViewValue?.(
                column.name,
                columns?.find((info) => info.name === column.name)?.typeName ??
                  column.typeName,
                value,
                formRow,
                col,
              );
            }
          }}
        />
      ) : (
      <div
        className="grid-scroll"
        ref={scroller}
        tabIndex={0}
        style={{ "--row-height": `${rowHeight}px` } as CSSProperties}
        onScroll={(event) => {
          // 滚动事件每帧能来好几次，每次都 setState 会把整片可视行重排。
          // 用 rAF 合并到一帧一次。
          const top = event.currentTarget.scrollTop;
          if (rafRef.current !== null) return;
          rafRef.current = window.requestAnimationFrame(() => {
            rafRef.current = null;
            setScrollTop(top);
          });
        }}
        onKeyDown={onGridKeyDown}
        onPaste={pasteFromClipboard}
      >
        <div className="grid-inner" style={{ width: totalWidth }}>
          <div className="grid-head">
            {rowNumbers ? (
              <div className="grid-cell rownum" style={{ width: ROW_NUM_WIDTH }}>
                #
              </div>
            ) : null}
            {visibleColumns.map(({ column, index }, renderIndex) => {
              const sortKey = query?.order.find(
                (key) => key.column === column.name,
              );
              const pinned = renderIndex < pinnedCount;
              return (
                <div
                  key={`${column.name}-${index}`}
                  className={`grid-cell head${sortKey ? " sorted" : ""}${
                    pinned ? " pinned" : ""
                  }`}
                  style={{
                    width: widths[index],
                    ...(pinned
                      ? { position: "sticky", left: pinnedOffsets[renderIndex], zIndex: 3 }
                      : {}),
                  }}
                  title={(() => {
                    const fk = foreignKeyFor(column.name);
                    const parts = [column.name, column.typeName];
                    if (primaryKey.includes(column.name)) parts.push("PK");
                    if (fk) parts.push(`→ ${fk.refTable}.${fk.refColumns[0]}`);
                    return parts.filter(Boolean).join(" · ");
                  })()}
                  onClick={() => {
                    if (!query || !onQueryChange) return;
                    // 点击表头循环：升序 → 降序 → 取消；按住 Shift 追加多列排序。
                    const existing = query.order.find(
                      (key) => key.column === column.name,
                    );
                    let order = query.order.slice();
                    if (!existing) {
                      if (!query.order.length) order = [];
                      order.push({ column: column.name, descending: false });
                    } else if (!existing.descending) {
                      order = order.map((key) =>
                        key.column === column.name
                          ? { ...key, descending: true }
                          : key,
                      );
                    } else {
                      order = order.filter((key) => key.column !== column.name);
                    }
                    onQueryChange({ filter: query.filter, order });
                  }}
                  onContextMenu={(event) =>
                    openHeaderMenu(event, index, column.name)
                  }
                >
                  <span className="col-name">{column.name}</span>
                  {sortKey ? (
                    <span className="sort-mark">{sortKey.descending ? "↓" : "↑"}</span>
                  ) : null}
                  {primaryKey.includes(column.name) ? (
                    <span className="pk">PK</span>
                  ) : null}
                  <span
                    className="col-resizer"
                    onMouseDown={(event) => startResize(event, index)}
                  />
                </div>
              );
            })}
          </div>
          <div className="grid-body" style={{ height: displayRows * rowHeight }}>
            {visible.map((index) => {
              const isNew = index >= base;
              const draft = isNew ? newRows[index - base] : null;
              const rowClass = `grid-row${index % 2 === 1 ? " odd" : ""}${
                selection.has(index) ? " selected" : ""
              }${deleted.has(index) ? " deleted" : ""}${
                isNew ? " insert" : ""
              }`;
              return (
                <div
                  key={index}
                  className={rowClass}
                  style={{ top: index * rowHeight, height: rowHeight }}
                >
                  {rowNumbers ? (
                    <div
                      className="grid-cell rownum"
                      style={{ width: ROW_NUM_WIDTH }}
                      onClick={(event) => onRowClick(event, index)}
                    >
                      {isNew ? "*" : index + 1}
                    </div>
                  ) : null}
                  {visibleColumns.map(({ column, index: columnIndex }, renderIndex) => {
                    const pinned = renderIndex < pinnedCount;
                    const value = isNew
                      ? draft?.values[columnIndex]
                      : cellAt(index, columnIndex);
                    // 分块结果里还没拉到的行：渲染骨架条，别显示成一片空白，
                    // 否则用户会以为这行本来就是空的。拉完了或出错就别再转。
                    const pending =
                      !isNew && value === undefined && canStillLoad;
                    const isEditingCell =
                      editing !== null &&
                      editing.row === index &&
                      editing.col === columnIndex;
                    const classes = [
                      "grid-cell",
                      isNumericType(
                        columns?.[columnIndex]?.typeName ?? column.typeName,
                      ) && display.rightAlignNumbers
                        ? "num"
                        : "",
                      isDateLikeType(
                        columns?.[columnIndex]?.typeName ?? column.typeName,
                      ) && display.rightAlignDates
                        ? "date"
                        : "",
                      value !== undefined &&
                      markedValue !== undefined &&
                      sameCellValue(value, markedValue)
                        ? "cell-match"
                        : "",
                      pinned ? "pinned" : "",
                      value === null ? "null" : "",
                      pending ? "pending" : "",
                      cellIsDirty(index, columnIndex) ? "dirty" : "",
                      selected?.row === index && selected?.col === columnIndex
                        ? "cell-selected"
                        : "",
                    ]
                      .filter(Boolean)
                      .join(" ");
                    const meta =
                      columns?.[columnIndex] ?? result.columns[columnIndex];
                    const editor = columnEditors[columnIndex];
                    // 每格只算一次文本：title 和内容都要用，
                    // 大文本单元格重复拼一遍很贵。
                    const rawText = value === undefined ? "" : cellText(value);
                    const text = display.showWhitespace &&
                      typeof value === "string"
                      ? visualizeWhitespace(rawText)
                      : rawText;
                    const shown =
                      display.booleanCheckbox &&
                      isBooleanType(meta?.typeName ?? column.typeName) &&
                      value !== undefined &&
                      value !== null
                        ? booleanGlyph(value)
                        : text;
                    return (
                      <div
                        key={columnIndex}
                        className={classes}
                        style={{
                          width: widths[columnIndex],
                          ...(pinned
                            ? {
                                position: "sticky",
                                left: pinnedOffsets[renderIndex],
                                zIndex: 1,
                              }
                            : {}),
                        }}
                        title={text}
                        onClick={(event) =>
                          onCellClick(event, index, columnIndex)
                        }
                        onDoubleClick={() => {
                          // 优先级：外键跳转 > 可编辑进入编辑 > 值查看器。
                          // 外键放最前是因为它最省事——用户想看关联行时
                          // 不该先进入编辑态再取消。
                          const fk = foreignKeyFor(column.name);
                          if (fk && onFollowForeignKey) {
                            onFollowForeignKey(
                              fk,
                              valuesFor(rowsWithRow(index), fk.columns),
                            );
                            return;
                          }
                          if (isEditableCell(index, columnIndex)) {
                            beginEdit(index, columnIndex);
                          } else if (onViewValue && value !== undefined) {
                            onViewValue(
                              column.name,
                              meta?.typeName ?? column.typeName,
                              value,
                              index,
                              columnIndex,
                            );
                          }
                        }}
                        onContextMenu={(event) =>
                          openMenu(event, index, columnIndex)
                        }
                      >
                        {isEditingCell ? (
                          <CellEditor
                            kind={editor.kind}
                            options={editor.options}
                            text={toEditorText(editing.text, editor.kind)}
                            foreignKey={(() => {
                              const fk = foreignKeyFor(
                                result.columns[editing.col]?.name ?? "",
                              );
                              return fk && fk.columns.length === 1 ? fk : null;
                            })()}
                            connId={connId}
                            driver={driver}
                            onChange={(text) =>
                              setEditing({
                                ...editing,
                                text: fromEditorText(text, editor.kind),
                              })
                            }
                            onCommit={(direction) =>
                              finishEdit(
                                editing.row,
                                editing.col,
                                editing.text,
                                direction,
                              )
                            }
                            onCancel={() => setEditing(null)}
                          />
                        ) : pending ? (
                          <span className="cell-skeleton" />
                        ) : (
                          shown
                        )}
                      </div>
                    );
                  })}
                </div>
              );
            })}
          </div>
        </div>
      </div>
      )}
      <div className="grid-footnote">
        {(() => {
          const agg = aggregateOf();
          if (!agg) return null;
          return (
            <span className="grid-aggregate">
              {t("选中")}{" "}{agg.count} {t("个数值 · 合计")}{" "}{formatNumber(agg.sum)} {t("· 平均")}{" "}
              {formatNumber(agg.avg)} {t("· 最小")}{" "}{formatNumber(agg.min)} {t("· 最大")}{" "}
              {formatNumber(agg.max)}
            </span>
          );
        })()}
        <span>
          {displayRows.toLocaleString()} {t("行")}{" "}{result.truncated ? t("（已达行数上限，结果被截断；可在设置中调整）") : ""}
          {selection.size
            ? t(" · 已选 {0} 行 · Ctrl+C 复制", { 0: selection.size })
            : selected
              ? t(" · Ctrl+C 复制单元格")
              : t(" · Ctrl+C 复制全部")}
          {editable && !selection.size && !selected
            ? t(" · 双击单元格编辑")
            : ""}
        </span>
        {copied ? <span className="copied">{t("已复制到剪贴板")}</span> : null}
      </div>
      {valueEditor ? (
        <ValueViewer
          column={valueEditor.column}
          typeName={valueEditor.typeName}
          value={valueEditor.value}
          onSave={(text) => {
            setCellValue(valueEditor.row, valueEditor.col, text);
            setValueEditor(null);
          }}
          onClose={() => setValueEditor(null)}
        />
      ) : null}
    </div>
  );
}
