import { useCallback, useEffect, useImperativeHandle, useRef, forwardRef } from "react";
import { isMacPlatform } from "../platform/app";
import { Compartment, EditorState, Prec } from "@codemirror/state";
import {
  crosshairCursor,
  Decoration,
  drawSelection,
  dropCursor,
  EditorView,
  highlightActiveLine,
  highlightActiveLineGutter,
  highlightSpecialChars,
  keymap,
  lineNumbers,
  rectangularSelection,
  ViewPlugin,
  WidgetType,
  type DecorationSet,
  type ViewUpdate,
} from "@codemirror/view";
import {
  autocompletion,
  closeBrackets,
  closeBracketsKeymap,
  completionKeymap,
  snippet,
  snippetCompletion,
  startCompletion,
  type Completion,
  type CompletionContext,
  type CompletionResult,
  type CompletionSource,
} from "@codemirror/autocomplete";
import { MySQL, PostgreSQL, SQLite, StandardSQL } from "@codemirror/lang-sql";
import {
  bracketMatching,
  defaultHighlightStyle,
  foldGutter,
  foldKeymap,
  HighlightStyle,
  indentOnInput,
  indentUnit,
  syntaxHighlighting,
} from "@codemirror/language";
import { tags } from "@lezer/highlight";
import {
  allowsKind,
  columnItem,
  PRIORITY,
  scopeAt,
  toCompletion,
  type CompletionItem,
} from "../sqlSchema";
import {
  resolveQualifier,
  scopeAtCursor,
  type StatementScope,
  type TableRef,
} from "../sqlScope";
import {
  cachedScope,
  fetchDiagnostics,
  refreshScope,
  toTableRefs,
} from "../rustScope";
import { statementKeywords } from "../sqlKeywords";
import { dialectOf as lintDialectOf } from "../sqlLint";
import { snippetItem, type Snippet } from "../snippets";
import type { TableCatalog } from "../types";
import { formatSql } from "../sqlFormat";
import {
  closeDocument,
  completionAt,
  definitionAt,
  diagnosticsFor,
  hoverAt,
  syncDocument,
  toCodeMirrorCompletion,
  type LspDefinitionTarget,
  type LspForeignKey,
  type LspRoutine,
} from "../languageClient";
import {
  commandName,
  currentCommandToken,
  hintsFor,
  queryLanguageOf,
} from "../queryLanguage";
import {
  highlightSelectionMatches,
  search,
  searchKeymap,
  selectNextOccurrence,
  selectSelectionMatches,
} from "@codemirror/search";
import {
  linter,
  lintGutter,
  lintKeymap,
  type Diagnostic as LintDiagnostic,
} from "@codemirror/lint";
import { hoverTooltip } from "@codemirror/view";
import { t } from "../i18n";
import {
  addCursorAbove,
  addCursorBelow,
  defaultKeymap,
  deleteLine,
  history,
  historyKeymap,
  redo,
  selectAll,
  toggleBlockComment,
  undo,
} from "@codemirror/commands";

/**
 * 悬停卡片的 DOM。
 *
 * 用 DOM 而不是字符串：表名和类型要分样式显示，`textContent` 赋值也能
 * 天然避免把 SQL 里的内容当 HTML 解析（列注释可能含尖括号）。
 */
function buildHoverDom(parent: string | null, name: string, detail: string): HTMLElement {
  const dom = document.createElement("div");
  dom.className = "cm-hover-card";

  if (parent) {
    const owner = document.createElement("div");
    owner.className = "cm-hover-owner";
    owner.textContent = parent;
    dom.appendChild(owner);
  }

  const title = document.createElement("div");
  title.className = "cm-hover-title";
  title.textContent = name;
  dom.appendChild(title);

  const meta = document.createElement("div");
  meta.className = "cm-hover-detail";
  meta.textContent = detail;
  dom.appendChild(meta);

  return dom;
}

/** 外部可以调用的编辑器操作。 */
export type SqlEditorHandle = {
  /** 在当前光标处插入文本（片段正文会展开占位符）。 */
  insertSnippet: (body: string) => void;
  /** 用新文本替换全文。 */
  replaceAll: (text: string) => void;
  /** 格式化全文。 */
  format: () => void;
  /** 把光标移到指定偏移。 */
  jumpTo: (offset: number) => void;
  /** 聚焦。 */
  focus: () => void;
  /** 暴露底层 EditorView，供查找替换面板使用。 */
  getView: () => EditorView | null;
  /** 在编辑器内执行一次原生编辑动作（右键菜单用）。 */
  runCommand: (command: EditorCommand) => void;
};

/** 编辑器右键菜单能触发的动作。 */
export type EditorCommand =
  | "undo"
  | "redo"
  | "cut"
  | "copy"
  | "paste"
  | "selectAll"
  | "format";

type Props = {
  tabId: number;
  value: string;
  driver: string;
  /**
   * 连接 ID：用于读取后端切分缓存。
   *
   * 后端切分理解 `BEGIN...END` 块与 `DELIMITER`，前端本地切分不理解；
   * 补全与光标定位优先用后端结果（见 `sqlLint.cacheBackendSpans`）。
   */
  connId?: string;
  defaultSchema?: string;
  /** 外键关系：JOIN 候选与 ON 条件补全用。 */
  foreignKeys?: LspForeignKey[];
  /** 函数 / 存储过程目录：补全与跳转定义用。 */
  routines?: LspRoutine[];
  /** Ctrl+点击命中表 / 视图 / 函数时调用。 */
  onOpenDefinition?: (target: LspDefinitionTarget) => void;
  /** 当前方言可用的片段。 */
  snippets: Snippet[];
  /** 编辑器里出现的表（当前 schema 的目录），用于按位置裁剪候选与悬停。 */
  tables: TableCatalog[];
  onChange: (value: string) => void;
  onRun: () => void;
  onCancel: () => void;
  /**
   * Ctrl+F。编辑器不自己开面板：`basicSetup` 自带的 `searchKeymap`
   * 会抢先绑定 Mod-f 并 preventDefault，把事件挡在 App 的全局监听之前。
   * 这里显式接管，交给外部的查找替换面板（FindPanel）。
   */
  onFind: () => void;
  /**
   * Ctrl+Shift+Enter：执行整个标签页的脚本。
   * `onRun` 只跑选区或光标所在语句（对应 DBeaver 的 Ctrl+Enter / Alt+X 分工）。
   */
  onRunScript?: () => void;
  /**
   * 大文档阈值（字符数），由后端按物理内存算出。
   *
   * 超过它就降级：不再每键回传全文、关掉选中高亮与结构补全。
   * 不传时用 `DEFAULT_LARGE_DOC_CHARS`。
   */
  largeDocChars?: number;
};

/** 选区文本；多选区时按行拼接，与浏览器复制行为一致。 */
function selectedText(view: EditorView): string {
  const { state } = view;
  if (state.selection.ranges.length > 1) {
    return state.selection.ranges
      .map((range) => state.sliceDoc(range.from, range.to))
      .filter((text) => text.length > 0)
      .join("\n");
  }
  const range = state.selection.main;
  return state.sliceDoc(range.from, range.to);
}

/** 用文本替换选区（无选区时插入到光标处）。 */
function replaceSelection(view: EditorView, text: string) {
  view.dispatch(view.state.replaceSelection(text));
}

/** 格式化全文。方言决定 `#` 注释与 `$$` 字符串的判定。 */
function formatDocument(view: EditorView, driver: string) {
  const current = view.state.doc.toString();
  // 缩进宽度跟设置走，格式化出来的缩进与 Tab 键插入的保持一致。
  const formatted = formatSql(current, {
    dialect: lintDialectOf(driver),
    indent: editorPrefs.tabSize,
    keywordCase: editorPrefs.keywordCase,
    commaPosition: editorPrefs.commaPosition,
    breakSelectList: editorPrefs.breakSelectList,
    blankLineBetweenStatements: editorPrefs.blankLineBetweenStatements,
  });
  if (formatted === current) return;
  view.dispatch({
    changes: { from: 0, to: current.length, insert: formatted },
  });
}

/** 写剪贴板，失败时退回 execCommand。 */
async function writeClipboard(text: string) {
  if (!text) return;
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
}

function dialectOf(driver: string) {
  switch (driver) {
    case "mysql":
      return MySQL;
    case "postgres":
      return PostgreSQL;
    case "sqlite":
      return SQLite;
    default:
      return StandardSQL;
  }
}

/**
 * 语言支持只挂方言扩展（高亮、括号、缩进）。
 *
 * 关键字与结构补全由语言服务按语法位置给出；`@codemirror/lang-sql` 自带的
 * 关键字源没有开关，留着会和服务的候选重复且不分位置，所以不启用它。
 * 命令式驱动（Redis / MongoDB）不是 SQL 方言，返回空扩展。
 */
function supportOf(driver: string) {
  if (queryLanguageOf(driver).language !== "sql") return [];
  return dialectOf(driver).extension;
}

/**
 * 该驱动用哪一套补全来源。
 *
 * SQL 走按语句作用域裁剪的结构补全；Redis / MongoDB 走内置命令提示表
 * （`TEECodeLanguage` 里 `CodeREDIS` / `CodeMONGODB` 是独立语言，不是 SQL 方言）。
 */
export type CompletionLanguage = {
  uri: string;
  namespace: string | null;
  /** 表名补全时怎么带别名：none / plain / as。 */
  tableAliasMode: string;
  foreignKeys: LspForeignKey[];
  routines: LspRoutine[];
};

function completionSource(
  driver: string,
  tables: Props["tables"],
  snippets: Snippet[],
  largeDocChars: number,
  connId?: string,
  language?: CompletionLanguage,
): (context: CompletionContext) => CompletionResult | null | Promise<CompletionResult | null> {
  if (queryLanguageOf(driver).language !== "sql") return commandSource(driver);
  return scopedSource(tables, snippets, driver, largeDocChars, connId, language);
}

/**
 * 按语句作用域裁剪候选，对应 `NParser::findPossibleIdents(offset)`。
 *
 * 做法是「定位语句 → 在 AST 里找光标命中的节点 → 只从该节点的
 * 表引用收集列」。这里用等价的轻量实现：
 *
 * 1. 按偏移切出光标所在的那条语句；
 * 2. 从它的 FROM / JOIN 子句解析出可见表与别名；
 * 3. 列候选**只来自这些表**；`u.` / `users.` 按限定符解析到具体表；
 * 4. 语句开头补方言语句级关键字（`USE`/`SHOW`/`DESCRIBE` 等）。
 *
 * 没有 FROM 时退回「当前命名空间的表」。
 */
function scopedSource(
  tables: Props["tables"],
  snippets: Snippet[],
  driver: string,
  largeDocChars: number,
  connId?: string,
  language?: CompletionLanguage,
): (context: CompletionContext) => CompletionResult | null | Promise<CompletionResult | null> {
  const dialect = lintDialectOf(driver);
  const quote = driver === "mysql" ? "`" : '"';

  return async (context) => {
    const word = context.matchBefore(/[A-Za-z_][A-Za-z0-9_$]*$/);
    if (!word && !context.explicit) return null;
    if (word && word.from === word.to && !context.explicit) return null;

    // 先做最便宜的判断再复制文档：补全每敲一个字符都会触发，
    // 大文档下 `doc.toString()` + `slice` 是两份全文副本，不能白做。
    if (context.state.doc.length > largeDocChars) {
      // 超大文档：只给关键字与片段，跳过需要整份解析的结构补全。
      const from = word ? word.from : context.pos;
      return { from, options: keywordOnlyOptions(snippets), validFor: /^[A-Za-z0-9_$]*$/ };
    }

    const doc = context.state.doc.toString();

    // 语言服务优先：表 / 列 / 别名由它按语法树作用域给出。
    // 没有打开文档（没连接）或没算出候选时，落回下面的本地解析。
    if (language) {
      await syncDocument({
        uri: language.uri,
        dialect: driver,
        namespace: language.namespace,
        catalog: tables,
        text: doc,
        tableAliasMode: language.tableAliasMode,
        foreignKeys: language.foreignKeys,
        routines: language.routines,
      });
      const items = await completionAt(language.uri, doc, context.pos);
      if (items && items.length > 0) {
        const from = word ? word.from : context.pos;
        // 限定符位置（`u.`）只给列，与本地解析的行为一致。
        const qualified = from > 0 && doc.slice(from - 1, from) === ".";
        const options: Completion[] = items.map(toCodeMirrorCompletion);
        if (!qualified) {
          const keywordScope = scopeAt(doc.slice(0, context.pos));
          for (const snippet of snippets) {
            if (!allowsKind("snippet", keywordScope)) continue;
            options.push(
              snippetCompletion(snippet.body, toCompletion(snippetItem(snippet))),
            );
          }
        }
        return { from, options, validFor: /^[A-Za-z0-9_$]*$/ };
      }
    }

    const before = doc.slice(0, context.pos);
    const keywordScope = scopeAt(before);

    const from = word ? word.from : context.pos;
    const items: Completion[] = [];
    // 优先用 Rust 语法树算出的作用域（缓存命中），否则退回前端正则。
    // 两条路径返回同一种形状，下游代码不必区分。
    const rustScope = cachedScope(doc, context.pos);
    const scope: StatementScope | null = rustScope
      ? {
          text: doc,
          from: 0,
          to: doc.length,
          offset: context.pos,
          tables: toTableRefs(rustScope),
          hasFrom: rustScope.tables.length > 0,
          atStatementStart: false,
          qualifier: rustScope.qualifier,
          kind:
            rustScope.kind === "query"
              ? "select"
              : rustScope.kind === "dml"
                ? "update"
                : "other",
        }
      : scopeAtCursor(doc, context.pos, dialect, connId);

    // 目录按表名索引，便于把 FROM 里的表引用映射到列信息。
    const byName = new Map<string, Props["tables"][number]>();
    for (const table of tables) byName.set(table.name.toLowerCase(), table);

    /** 把 FROM 里的表引用解析成目录里的表（含 schema 过滤）。 */
    const resolve = (ref: TableRef): Props["tables"][number] | null => {
      const direct = byName.get(ref.table.toLowerCase());
      if (direct) return direct;
      // 视图/表名大小写不敏感兜底。
      for (const [name, table] of byName) {
        if (name === ref.table.toLowerCase()) return table;
      }
      return null;
    };

    // ---- 1. 限定符补全：`u.` / `users.` ----
    if (scope?.qualifier) {
      const ref = resolveQualifier(scope, scope.qualifier);
      const table = ref ? resolve(ref) : null;
      if (table) {
        for (const raw of table.columns as ColumnInfoLike[]) {
          items.push(toCompletion(columnItem(raw, table.name, quote)));
        }
        return { from, options: items, validFor: /^[A-Za-z0-9_$]*$/ };
      }
      // 限定符解析不到：给出空结果，避免列出无关表的列。
      return null;
    }

    // ---- 2. 语句开头的方言关键字 ----
    // 空文档（scope 为 null）同样视为语句开头：用户在空编辑器里敲第一个词。
    const atStart = scope === null || scope.atStatementStart;
    if (atStart) {
      for (const keyword of statementKeywords(dialect)) {
        items.push({
          label: keyword,
          type: "keyword",
          boost: PRIORITY.keyword,
        });
      }
    }

    // ---- 3. 表位置：只给表 ----
    // 语句开头（含空文档）不当作表位置，避免与语句级关键字混在一起。
    // 表位置：光标前的关键字是 FROM / JOIN 之类。
    //
    // 不排除「已经写了 FROM」的情况：`FROM m` 里的 `m` 正是用户输入的表名前缀，
    // 这时也要列出表供替换（CodeMirror 会按已输入的前缀过滤）。
    const tablePosition = keywordScope === "table" && !atStart;
    if (tablePosition) {
      for (const table of tables) {
        const isView = table.kind === "view" || table.kind === "matview";
        const kindLabel =
          table.kind === "sequence" ? t("序列") : isView ? t("视图") : t("表");
        const item: CompletionItem = {
          label: table.name,
          kind: isView ? "view" : "table",
          boost: PRIORITY[isView ? "view" : "table"],
          detail: `${kindLabel} · ${table.columns.length} 列`,
        };
        items.push(toCompletion(item));
      }
    } else {
      // ---- 4. 列位置：只来自本语句 FROM 里的表 ----
      //
      // 在语句既非 SELECT 类、也没有可用表引用时
      // 直接返回空候选，不会退回「命名空间全部表」。这里保持一致：没有 FROM 就不给列，
      // 避免在 `select ` 里列出与语句无关的表字段。
      const sources: Props["tables"] = [];
      for (const ref of scope?.tables ?? []) {
        const table = resolve(ref);
        if (table && !sources.includes(table)) sources.push(table);
      }
      for (const table of sources) {
        for (const raw of table.columns as ColumnInfoLike[]) {
          items.push(toCompletion(columnItem(raw, table.name, quote)));
        }
      }
    }

    for (const snippet of snippets) {
      if (!allowsKind("snippet", keywordScope)) continue;
      const completion = toCompletion(snippetItem(snippet));
      items.push(snippetCompletion(snippet.body, completion));
    }

    if (items.length === 0) return null;
    return { from, options: items, validFor: /^[A-Za-z0-9_$]*$/ };
  };
}

/**
 * 超大文档的降级补全：只给语句关键字和片段，不碰整份文档。
 *
 * 结构补全（表/列）要先 `doc.toString()` 再对整段重新分词，
 * 在几十 MB 的文档里每次触发都是几份全文副本。这里只回固定列表，
 * 代价与文档大小无关。
 */
function keywordOnlyOptions(snippets: Snippet[]): Completion[] {
  const items: Completion[] = [];
  for (const keyword of statementKeywords("generic")) {
    items.push({ label: keyword, type: "keyword", boost: PRIORITY.keyword });
  }
  for (const snippet of snippets) {
    items.push(snippetCompletion(snippet.body, toCompletion(snippetItem(snippet))));
  }
  return items;
}

/** 目录里列的形态（与 `TableCatalog.columns` 一致）。 */
type ColumnInfoLike = {
  name: string;
  typeName: string | null;
  primaryKey?: boolean;
  notNull?: boolean;
  comment?: string | null;
  defaultValue?: string | null;
};

/**
 * 命令式驱动（Redis / MongoDB）的补全来源。
 *
 * 对应 `libcc.dll` 内置的命令提示表：每个条目是「语法骨架 + 说明」。
 * 这里按首词过滤——Redis 的命令名就是首个 token，MongoDB 的则是 JSON 里的键。
 * 不做语法位置推断（命令式输入没有 FROM/WHERE 这类子句结构）。
 */
function commandSource(
  driver: string,
): (context: CompletionContext) => CompletionResult | null {
  const hints = hintsFor(driver);
  const language = queryLanguageOf(driver).language;
  return (context) => {
    const before = context.state.doc.sliceString(0, context.pos);
    const word = context.matchBefore(/[A-Za-z_$][A-Za-z0-9_$]*$/);
    if (!word && !context.explicit) return null;
    if (word && word.from === word.to && !context.explicit) return null;

    const typed = (word?.text ?? currentCommandToken(before)).toLowerCase();
    const from = word ? word.from : context.pos;
    const items: Completion[] = [];

    for (const hint of hints) {
      const name = commandName(hint);
      if (typed && !name.toLowerCase().startsWith(typed)) continue;
      const item: Completion = {
        label: name,
        type: language === "redis" ? "keyword" : "property",
        detail: hint.group,
        info: () => {
          const dom = document.createElement("div");
          const syntax = document.createElement("div");
          syntax.className = "cm-completionInfoParent";
          syntax.textContent = hint.syntax;
          const body = document.createElement("div");
          body.className = "cm-completionInfoBody";
          body.textContent = hint.description;
          dom.append(syntax, body);
          return dom;
        },
        // 语法骨架带参数时，插入整条骨架比只插命令名更有用。
        apply: hint.syntax,
      };
      items.push(item);
    }
    if (items.length === 0) return null;
    return { from, options: items, validFor: /^[A-Za-z_$][A-Za-z0-9_$]*$/ };
  };
}

/** 空文档时显示的提示文本；文档非空时自动隐藏。 */
function placeholderOf(text: string) {
  return ViewPlugin.fromClass(
    class {
      decorations: DecorationSet;
      constructor(view: EditorView) {
        this.decorations = this.build(view);
      }
      update(update: ViewUpdate) {
        if (update.docChanged) this.decorations = this.build(update.view);
      }
      private build(view: EditorView): DecorationSet {
        if (view.state.doc.length > 0) return Decoration.none;
        const widget = Decoration.widget({
          widget: new PlaceholderWidget(text),
          side: -1,
        });
        return Decoration.set([widget.range(0)]);
      }
    },
    { decorations: (plugin) => plugin.decorations },
  );
}

/** 提示文本的 widget：纯展示，不占文档位置。 */
class PlaceholderWidget extends WidgetType {
  constructor(private readonly text: string) {
    super();
  }
  eq(other: PlaceholderWidget) {
    return other.text === this.text;
  }
  toDOM() {
    const node = document.createElement("span");
    node.className = "cm-placeholder";
    node.textContent = this.text;
    return node;
  }
  ignoreEvent() {
    return true;
  }
}

/**
 * 大文档阈值（字符数）的兜底值。
 *
 * 实际值由后端按物理内存算（默认 5%，见 `memory_budget`），启动时经
 * `largeDocChars` 传进来。这里的兜底用于「后端还没答复」的那一小段时间：
 * 32 MB 大约对应 8 GB 内存机器上 5% 的预算，足够宽松且不至于失控。
 */
const DEFAULT_LARGE_DOC_CHARS = 32 * 1024 * 1024;

/**
 * 编辑器相关的设置快照。
 *
 * 由 `setEditorPrefs` 在启动时与设置变更后写入。补全源与 linter 是
 * 同步执行的，没法等异步读设置，所以先缓存一份。
 */
const editorPrefs = {
  diagnostics: true,
  hover: true,
  completionDelayMs: 75,
  tabSize: 2,
  keywordCase: "upper" as "upper" | "lower" | "preserve",
  commaPosition: "after" as "after" | "before",
  breakSelectList: false,
  blankLineBetweenStatements: true,
  wordWrap: false,
  lineNumbers: true,
  highlightActiveLine: true,
  autoCloseBrackets: true,
  tableAliasMode: "plain",
};

/** 已挂载的编辑器。设置变化后逐个重配，不重建编辑器。 */
const editorPrefListeners = new Set<() => void>();

/** 更新编辑器设置快照。设置对话框保存后调用。 */
export function setEditorPrefs(prefs: Partial<typeof editorPrefs>): void {
  Object.assign(editorPrefs, prefs);
  for (const listener of editorPrefListeners) {
    listener();
  }
}

/** 随设置切换的编辑器扩展。放进同一个 compartment，改设置时整体重配。 */
function prefExtensions() {
  return [
    EditorState.tabSize.of(editorPrefs.tabSize),
    indentUnit.of(" ".repeat(editorPrefs.tabSize)),
    editorPrefs.lineNumbers ? lineNumbers() : [],
    editorPrefs.highlightActiveLine ? highlightActiveLine() : [],
    editorPrefs.autoCloseBrackets ? closeBrackets() : [],
    // `lineWrapping` 本身就是一个 Extension（不是函数）。
    editorPrefs.wordWrap ? EditorView.lineWrapping : [],
  ];
}

/** 补全配置：触发延迟跟设置走，其余与 `basicSetup` 的默认值一致。 */
function autocompletionOf(source: CompletionSource) {
  return autocompletion({
    activateOnTyping: true,
    activateOnTypingDelay: editorPrefs.completionDelayMs,
    maxRenderedOptions: 80,
    override: [source],
  });
}

/** 读当前主题。设置面板切换后由 `applyTheme` 写到 `<html data-theme>`。 */
function currentTheme(): string {
  return document.documentElement.dataset.theme ?? "light";
}

/** 大文档回传防抖：停手 250ms 后再同步一次全文。 */
const LARGE_DOC_DEBOUNCE_MS = 250;

/**
 * 编辑器主题。
 *
 * 所有颜色走 CSS 变量，跟随 `data-theme` 切换；`dark` 标志只影响
 * CodeMirror 内部的默认样式（如选区透明度处理）。
 */
/**
 * SQL 语法高亮配色。
 *
 * 颜色走 CSS 变量，跟随 `data-theme` 切换——这样加主题不用改 TS。
 * 变量在 `styles.css` 的 `:root` 与 `[data-theme="dark"]` 里定义。
 *
 * 函数源码视图（`RoutineEditor`）复用同一份配色和主题。
 */
export const sqlHighlight = HighlightStyle.define([
  { tag: tags.keyword, color: "var(--cm-keyword)", fontWeight: "600" },
  { tag: tags.string, color: "var(--cm-string)" },
  // 反引号/双引号标识符在 lang-sql 里是 `tags.special(tags.string)`，
  // 只写 tags.string 会让它和真正的字符串字面量同色（`` `id` `` 与 `'custom'` 分不开）。
  { tag: tags.special(tags.string), color: "var(--cm-identifier)" },
  { tag: tags.comment, color: "var(--cm-comment)", fontStyle: "italic" },
  { tag: tags.number, color: "var(--cm-number)" },
  { tag: tags.variableName, color: "var(--cm-variable)" },
  { tag: tags.typeName, color: "var(--cm-type)" },
  { tag: tags.function(tags.variableName), color: "var(--cm-function)" },
  // 内置函数（COUNT/SUM/NOW…）在 lang-sql 里标的是 Builtin → standard(name)，
  // 不是 function(variableName)，不单独列出来就完全不上色。
  { tag: tags.standard(tags.name), color: "var(--cm-function)" },
  { tag: tags.operator, color: "var(--cm-operator)" },
  { tag: tags.punctuation, color: "var(--cm-punctuation)" },
  { tag: tags.bool, color: "var(--cm-number)" },
  { tag: tags.null, color: "var(--cm-keyword)" },
  { tag: tags.invalid, color: "var(--cm-invalid)" },
]);


export function editorTheme(dark: boolean) {
  return EditorView.theme(
    {
      "&": {
        height: "100%",
        fontSize: "var(--editor-font-size, 13px)",
        backgroundColor: "var(--panel)",
        color: "var(--ink)",
      },
      ".cm-scroller": {
        fontFamily:
          "var(--editor-font-family, 'Cascadia Mono', Consolas, 'Microsoft YaHei', monospace)",
        lineHeight: "1.65",
      },
      ".cm-content": { caretColor: "var(--amber-strong)", padding: "10px 0" },
      ".cm-gutters": {
        backgroundColor: "var(--panel-2)",
        color: "var(--ink-faint)",
        borderRight: "1px solid var(--line)",
      },
      "&.cm-focused": { outline: "none" },
      // activeLine 用半透明背景：CodeMirror 把选区画在 z-index:-2 的下层，
      // 如果当前行有不透明背景，选区就被盖住了。
      ".cm-activeLine": { backgroundColor: dark ? "#ffffff0a" : "#fdf6e780" },
      ".cm-activeLineGutter": {
        backgroundColor: "var(--panel-3)",
        color: "var(--amber-strong)",
      },
      // 选区：浅黄在 activeLine 的淡黄上几乎看不见，改用高对比的琥珀色。
      // CodeMirror 默认规则特异性很高，必须同等特异性 + !important 才能覆盖。
      "&.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground": {
        backgroundColor: "var(--cm-selection) !important",
      },
      "&.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground:not(:last-child)":
        {
          backgroundColor: "var(--cm-selection-soft) !important",
        },
      ".cm-selectionLayer .cm-selectionBackground": {
        backgroundColor: "var(--cm-selection-soft) !important",
      },
      // 原生选区（双击选词等走浏览器路径时）也用同一色系。
      ".cm-line ::selection, .cm-line::selection": {
        backgroundColor: "var(--cm-selection) !important",
      },
      ".cm-tooltip": {
        border: "1px solid var(--line-strong)",
        backgroundColor: "var(--panel)",
        color: "var(--ink)",
      },
      ".cm-tooltip-autocomplete > ul > li[aria-selected]": {
        backgroundColor: "var(--amber-soft)",
        color: "var(--ink)",
      },
      ".cm-completionDetail": { color: "var(--ink-faint)", fontStyle: "normal" },
      // 空文档时显示的语言相关提示（Redis 命令 / Mongo JSON / SQL 骨架）。
      ".cm-placeholder": {
        color: "var(--ink-faint)",
        fontStyle: "italic",
        pointerEvents: "none",
      },
      // 补全项的 info 面板：显示父级与注释。
      ".cm-completionInfo": {
        maxWidth: "420px",
        whiteSpace: "pre-wrap",
        padding: "6px 8px",
        lineHeight: "1.5",
      },
      ".cm-snippetField": { backgroundColor: "var(--amber-soft)" },
    },
    { dark },
  );
}

export const SqlEditor = forwardRef<SqlEditorHandle, Props>(function SqlEditor(
  {
    tabId,
    value,
    driver,
    connId,
    defaultSchema,
    foreignKeys,
    routines,
    onOpenDefinition,
    snippets,
    tables,
    onChange,
    onRun,
    onRunScript,
    onCancel,
    onFind,
    largeDocChars: largeDocCharsProp,
  },
  ref,
) {
  const host = useRef<HTMLDivElement>(null);
  const view = useRef<EditorView | null>(null);
  /** 程序化替换文档（切标签 / 从外部写入）期间抑制 onChange。 */
  const suppressChange = useRef(false);
  const support = useRef(new Compartment());
  const completion = useRef(new Compartment());
  const placeholder = useRef(new Compartment());
  /** 大文档下要摘掉的重量级扩展（选中内容高亮等）。 */
  const heavy = useRef(new Compartment());
  /** 行号 / 当前行高亮 / 括号补全 / 换行 / 缩进：随设置对话框切换。 */
  const prefs = useRef(new Compartment());
  /** 阈值由后端按物理内存算，没拿到时用兜底值。 */
  const largeDocChars = largeDocCharsProp ?? DEFAULT_LARGE_DOC_CHARS;
  const callbacks = useRef({
    onChange,
    onRun,
    onRunScript,
    onCancel,
    onFind,
    driver,
    largeDocChars,
  });
  callbacks.current = {
    onChange,
    onRun,
    onRunScript,
    onCancel,
    onFind,
    driver,
    largeDocChars,
  };
  const completionArgs = useRef({ tables, snippets, driver, largeDocChars, connId });
  completionArgs.current = { tables, snippets, driver, largeDocChars, connId };
  /** 语言服务按文档 URI 缓存解析结果：每个查询标签页一个。 */
  const languageUri = `tessera://query/${tabId}`;
  /** 原地更新：补全源与悬停拿的是这个对象的引用，换对象会让它们读到旧值。 */
  const language = useRef<CompletionLanguage>({
    uri: languageUri,
    namespace: defaultSchema ?? null,
    tableAliasMode: editorPrefs.tableAliasMode,
    foreignKeys: [],
    routines: [],
  });
  language.current.uri = languageUri;
  language.current.namespace = defaultSchema ?? null;
  // 设置对话框改别名方式后立即生效，不用重开编辑器。
  language.current.tableAliasMode = editorPrefs.tableAliasMode;
  language.current.foreignKeys = foreignKeys ?? [];
  language.current.routines = routines ?? [];
  /** Ctrl+点击的回调放 ref：编辑器只创建一次，回调每次渲染都可能变。 */
  const definitionHandler = useRef(onOpenDefinition);
  definitionHandler.current = onOpenDefinition;

  /** 作用域预解析的防抖定时器。 */
  const scopeTimer = useRef<number | null>(null);

  /**
   * 排一次作用域预解析。
   *
   * 120ms 防抖：补全的触发延迟是 75ms，如果这里也 75ms，用户刚停下就被
   * 补全读到还没更新的缓存。稍长一点让缓存先就位。
   */
  const scheduleScopeRefresh = useCallback((doc: string, pos: number) => {
    if (scopeTimer.current !== null) window.clearTimeout(scopeTimer.current);
    scopeTimer.current = window.setTimeout(() => {
      scopeTimer.current = null;
      const connId = completionArgs.current.connId;
      // 没连数据库时不解析：作用域只服务于补全，没连接也没有目录可用。
      if (connId) void refreshScope(connId, doc, pos);
    }, 120);
  }, []);
  /**
   * 大文档的待同步全文与定时器。
   *
   * 只在停手后同步一次：每键都复制整份文本（几十 MB）会直接 OOM。
   */
  const largeDocTimer = useRef<number | null>(null);
  const pendingLargeText = useRef<string | null>(null);
  const scheduleLargeDocSync = (text: string) => {
    pendingLargeText.current = text;
    if (largeDocTimer.current !== null) {
      window.clearTimeout(largeDocTimer.current);
    }
    largeDocTimer.current = window.setTimeout(() => {
      largeDocTimer.current = null;
      const pending = pendingLargeText.current;
      pendingLargeText.current = null;
      if (pending !== null) callbacks.current.onChange(pending);
    }, LARGE_DOC_DEBOUNCE_MS);
  };
  // 卸载时把待同步的内容刷出去，避免用户刚打完字就切标签丢掉修改。
  useEffect(
    () => () => {
      if (largeDocTimer.current !== null) {
        window.clearTimeout(largeDocTimer.current);
        largeDocTimer.current = null;
      }
      const pending = pendingLargeText.current;
      pendingLargeText.current = null;
      if (pending !== null) callbacks.current.onChange(pending);
    },
    [],
  );

  useEffect(() => {
    if (!host.current) return;
    const state = EditorState.create({
      doc: value,
      extensions: [
        Prec.highest(
          keymap.of([
            {
              key: "Mod-Enter",
              run: () => {
                callbacks.current.onRun();
                return true;
              },
            },
            {
              key: "F5",
              run: () => {
                callbacks.current.onRun();
                return true;
              },
            },
            {
              // Ctrl+Shift+Enter：执行整个标签页的脚本。
              key: "Mod-Shift-Enter",
              run: () => {
                callbacks.current.onRunScript?.();
                return true;
              },
            },
            {
              key: "Escape",
              run: () => {
                callbacks.current.onCancel();
                return true;
              },
            },
            {
              // Ctrl+D 选中下一个相同内容（多光标核心操作）。
              // 对应 VS Code / DataGrip 的「添加到下一个匹配」。
              key: "Mod-d",
              run: selectNextOccurrence,
            },
            {
              // Ctrl+Shift+L 选中全部相同内容。
              key: "Mod-Shift-l",
              run: selectSelectionMatches,
            },
            {
              // Alt+↑ / ↓ 在上/下一行插入光标（多行同时编辑）。
              key: "Alt-ArrowUp",
              run: addCursorAbove,
            },
            {
              key: "Alt-ArrowDown",
              run: addCursorBelow,
            },
            {
              // Ctrl+Shift+K 删除当前行（多光标时删多行）。
              key: "Mod-Shift-k",
              run: deleteLine,
            },

            {
              // Ctrl+Space 手动触发补全。
              key: "Mod-Space",
              run: (target) => {
                startCompletion(target);
                return true;
              },
            },
            {
              // mac 的 ⌘Space（Mod-Space）被系统 Spotlight 占用，
              // 另绑 Ctrl+Space 保证补全可用；其他平台与 Mod-Space 重复，无副作用。
              key: "Ctrl-Space",
              run: (target) => {
                startCompletion(target);
                return true;
              },
            },
            {
              // macOS 没有原生 Edit 菜单，⌘V 不会触发 paste 事件，
              // 这里读剪贴板插入（与右键菜单的粘贴同路径）。
              // 其他平台返回 false，保留原生 paste 事件。
              key: "Mod-v",
              run: (target) => {
                if (!isMacPlatform()) return false;
                void navigator.clipboard
                  .readText()
                  .then((text) => {
                    if (text) replaceSelection(target, text);
                  })
                  .catch(() => {});
                return true;
              },
            },
            {
              // Ctrl+F 交给应用自己的查找替换面板。
              // basicSetup 的 searchKeymap 也绑了 Mod-f（会开 CodeMirror 内置
              // 面板并 preventDefault），这里用 Prec.highest 压过它。
              key: "Mod-f",
              run: () => {
                callbacks.current.onFind();
                return true;
              },
            },
            {
              // Ctrl+Shift+F 格式化，对应 DBeaver 的 Format SQL。
              // Redis 命令 / Mongo JSON 不是 SQL，格式化会把输入改坏。
              key: "Mod-Shift-f",
              run: (target) => {
                if (!queryLanguageOf(callbacks.current.driver).supportsFormat) {
                  return true;
                }
                const current = target.state.doc.toString();
                const formatted = formatSql(current, {
                  dialect: lintDialectOf(callbacks.current.driver),
                  indent: editorPrefs.tabSize,
                  keywordCase: editorPrefs.keywordCase,
                  commaPosition: editorPrefs.commaPosition,
                  breakSelectList: editorPrefs.breakSelectList,
                  blankLineBetweenStatements:
                    editorPrefs.blankLineBetweenStatements,
                });
                if (formatted === current) return true;
                target.dispatch({
                  changes: { from: 0, to: current.length, insert: formatted },
                });
                return true;
              },
            },
          ]),
        ),
        // `basicSetup` 的逐项展开。行号、当前行高亮、括号补全不在这里给固定值，
        // 而是放进 prefs compartment，随设置即时切换。
        highlightActiveLineGutter(),
        highlightSpecialChars(),
        history(),
        foldGutter(),
        drawSelection(),
        dropCursor(),
        EditorState.allowMultipleSelections.of(true),
        indentOnInput(),
        syntaxHighlighting(defaultHighlightStyle, { fallback: true }),
        bracketMatching(),
        rectangularSelection(),
        crosshairCursor(),
        prefs.current.of(prefExtensions()),
        keymap.of([
          // Ctrl+/ 行注释来自 defaultKeymap（lang-sql 已声明 -- 与 /* */ 注释记号）。
          // 块注释默认绑在 Alt-A，这里补一个与 DBeaver 一致的 Ctrl+Shift+/。
          { key: "Shift-Mod-/", run: toggleBlockComment },
          ...closeBracketsKeymap,
          ...defaultKeymap,
          ...searchKeymap,
          ...historyKeymap,
          ...foldKeymap,
          ...completionKeymap,
          ...lintKeymap,
        ]),
        // 超大文档关掉「选中内容高亮」：它会扫描整份文档找相同文本，
        // 在几十 MB 的脚本里每次选区变化都要遍历全文。
        heavy.current.of(
          value.length > largeDocChars ? [] : highlightSelectionMatches(),
        ),
        // 显式注册 search 状态字段，供自定义查找替换面板读写查询。
        search({ top: true }),
        support.current.of(supportOf(driver)),
        placeholder.current.of(
          placeholderOf(queryLanguageOf(driver).placeholder),
        ),
        completion.current.of(
          autocompletionOf(
            completionSource(
              completionArgs.current.driver,
              completionArgs.current.tables,
              completionArgs.current.snippets,
              completionArgs.current.largeDocChars,
              completionArgs.current.connId,
              language.current,
            ),
          ),
        ),
        // Ctrl+点击跳到表 / 视图 / 函数的定义。不吞事件：按住 Ctrl 拖选、
        // 普通点击定位光标都照旧，只是额外发一次定义查询。
        EditorView.domEventHandlers({
          mousedown: (event, instance) => {
            if (!event.ctrlKey && !event.metaKey) return false;
            if (event.button !== 0) return false;
            const open = definitionHandler.current;
            if (!open) return false;
            const pos = instance.posAtCoords({ x: event.clientX, y: event.clientY });
            if (pos === null) return false;
            void definitionAt(language.current.uri, instance.state.doc.toString(), pos).then(
              (target) => {
                if (target) open(target);
              },
            );
            return false;
          },
        }),
        // 悬停：先问语言服务（它会按语法树把 `u.id` 解析到具体的表），
        // 服务没有结果时再从目录里查一次。
        hoverTooltip(async (view, pos) => {
          if (!editorPrefs.hover) return null;
          const doc = view.state.doc.toString();
          const fromService = await hoverAt(language.current.uri, doc, pos);
          if (fromService) {
            const [head, ...rest] = fromService.text.split("\n");
            return {
              pos: fromService.from,
              end: fromService.to,
              create: () => ({
                dom: buildHoverDom(null, head, rest.join("\n")),
              }),
            };
          }
          const word = view.state.wordAt(pos);
          if (!word) return null;
          const name = view.state.sliceDoc(word.from, word.to);
          if (!name || !/^[A-Za-z_][A-Za-z0-9_]*$/.test(name)) return null;

          const current = completionArgs.current;
          const lower = name.toLowerCase();
          // 先在可见表的列里找
          for (const table of current.tables) {
            const column = table.columns.find(
              (c) => c.name.toLowerCase() === lower,
            );
            if (!column) continue;
            const parts = [
              column.typeName ?? "unknown",
              column.notNull ? "NOT NULL" : "NULL",
              column.primaryKey ? "PK" : null,
              column.comment || null,
            ].filter(Boolean);
            return {
              pos: word.from,
              end: word.to,
              create: () => ({
                dom: buildHoverDom(table.name, name, parts.join(" · ")),
              }),
            };
          }
          // 再找表名
          for (const table of current.tables) {
            if (table.name.toLowerCase() !== lower) continue;
            const parts = [
              table.kind === "view"
                ? t("视图")
                : table.kind === "matview"
                  ? t("物化视图")
                  : table.kind === "sequence"
                    ? t("序列")
                    : t("表"),
              t("{0} 列", { 0: table.columns.length }),
              table.comment || null,
            ].filter(Boolean);
            return {
              pos: word.from,
              end: word.to,
              create: () => ({
                dom: buildHoverDom(null, table.name, parts.join(" · ")),
              }),
            };
          }
          return null;
        }),
        // 语法诊断：防抖 400ms，避免每次按键都解析全文。
        linter(
          async (view): Promise<LintDiagnostic[]> => {
            if (!editorPrefs.diagnostics) return [];
            const connId = completionArgs.current.connId;
            const doc = view.state.doc.toString();
            if (doc.length > callbacks.current.largeDocChars) return [];
            const length = view.state.doc.length;
            const found = connId ? await fetchDiagnostics(connId, doc) : [];
            // 语言服务补上语义检查（「别名.列」不存在），并顺带给出语法错误。
            const semantic = await diagnosticsFor(language.current.uri, doc);
            const merged = new Map<string, LintDiagnostic>();
            for (const diag of found) {
              merged.set(
                `${diag.start}:${diag.end}:${diag.message}`,
                {
                  // 越界的区间裁到文档长度内，否则 CodeMirror 会抛异常。
                  from: Math.min(diag.start, length),
                  to: Math.min(Math.max(diag.end, diag.start + 1), length),
                  severity: "error",
                  message: diag.message,
                },
              );
            }
            for (const diag of semantic ?? []) {
              merged.set(`${diag.from}:${diag.to}:${diag.message}`, {
                from: Math.min(diag.from, length),
                to: Math.min(Math.max(diag.to, diag.from + 1), length),
                severity: "error",
                message: diag.message,
              });
            }
            return [...merged.values()].filter((diag) => diag.from < length);
          },
          { delay: 400 },
        ),
        lintGutter(),
        EditorView.updateListener.of((update) => {
          // 光标移动或文档变化都触发一次后台作用域预解析。
          // 防抖 120ms：比补全的 75ms 稍长，避免每次按键都发请求。
          if (update.docChanged || update.selectionSet) {
            scheduleScopeRefresh(update.state.doc.toString(), update.state.selection.main.head);
          }
          if (update.docChanged && !suppressChange.current) {
            // 只在真正改了文档时才回传全文。
            //
            // `doc.toString()` 必然是整份复制（CodeMirror 的 doc 是 rope，
            // 上游 API 只能给字符串）。几百 KB 的脚本每敲一个字就复制一份，
            // 再经 dispatch 进全局 state 触发整个 App 重渲染，很快就会把
            // 渲染进程撑爆。所以：大文档走防抖，只在停手后回传一次。
            const length = update.state.doc.length;
            if (length > callbacks.current.largeDocChars) {
              scheduleLargeDocSync(update.state.doc.toString());
            } else {
              callbacks.current.onChange(update.state.doc.toString());
            }
          }
        }),
        editorTheme(currentTheme() === "dark"),
        syntaxHighlighting(sqlHighlight),
      ],
    });
    const instance = new EditorView({ state, parent: host.current });
    view.current = instance;
    return () => {
      instance.destroy();
      view.current = null;
    };
  }, []);

  // 设置对话框改了行号 / 换行 / 缩进 / 补全延迟：重配已打开的编辑器。
  // 多标签页下每个编辑器各自注册，切换设置后全部即时生效。
  useEffect(() => {
    const apply = () => {
      const instance = view.current;
      if (!instance) return;
      const args = completionArgs.current;
      instance.dispatch({
        effects: [
          prefs.current.reconfigure(prefExtensions()),
          completion.current.reconfigure(
            autocompletionOf(
              completionSource(
                args.driver,
                args.tables,
                args.snippets,
                args.largeDocChars,
                args.connId,
              ),
            ),
          ),
        ],
      });
    };
    editorPrefListeners.add(apply);
    return () => {
      editorPrefListeners.delete(apply);
    };
  }, []);

  // 切换标签时把编辑器内容同步成该标签的 SQL。
  useEffect(() => {
    const instance = view.current;
    if (!instance) return;
    const current = instance.state.doc.toString();
    if (current !== value) {
      // 这是程序化同步，不是用户编辑：不能把它当成一次修改，
      // 否则每切换一次标签页就把 SQL 标成「未保存」。
      suppressChange.current = true;
      instance.dispatch({
        changes: { from: 0, to: current.length, insert: value },
      });
      suppressChange.current = false;
    }
    instance.focus();
  }, [tabId]);

  useEffect(() => {
    const instance = view.current;
    if (!instance) return;
    instance.dispatch({
      effects: [
        support.current.reconfigure(supportOf(driver)),
        placeholder.current.reconfigure(
          placeholderOf(queryLanguageOf(driver).placeholder),
        ),
      ],
    });
  }, [driver, defaultSchema, tabId]);

  // 目录或片段变化时重建补全来源（不重建整个编辑器）。
  useEffect(() => {
    const instance = view.current;
    if (!instance) return;
    instance.dispatch({
      effects: completion.current.reconfigure(
        autocompletionOf(
          // 与初始配置保持同一组参数：少了 connId 会让作用域缓存跨标签页串用。
          completionSource(driver, tables, snippets, largeDocChars, connId, language.current),
        ),
      ),
    });
  }, [tables, snippets, driver, tabId]);

  // 把全文同步给语言服务（防抖 200ms）：补全、悬停、诊断、大纲都以它为准。
  // 目录变化时 `syncDocument` 会重新打开文档，不需要单独处理。
  useEffect(() => {
    const timer = window.setTimeout(() => {
      void syncDocument({
        uri: languageUri,
        dialect: driver,
        namespace: defaultSchema ?? null,
        catalog: tables,
        text: value,
        tableAliasMode: editorPrefs.tableAliasMode,
        foreignKeys: foreignKeys ?? [],
        routines: routines ?? [],
      });
    }, 200);
    return () => window.clearTimeout(timer);
  }, [languageUri, driver, defaultSchema, tables, value, foreignKeys, routines]);

  // 标签页关掉时把文档从语言服务里摘掉。
  useEffect(() => () => closeDocument(languageUri), [languageUri]);

  useImperativeHandle(
    ref,
    (): SqlEditorHandle => ({
      insertSnippet(body) {
        const instance = view.current;
        if (!instance) return;
        const range = instance.state.selection.main;
        // 片段正文的 `${n:默认}` 交给 CodeMirror 的 snippet 处理，
        // 插入后可以直接用 Tab 在占位符间跳转（对应 GotoPlaceholder）。
        snippet(body)(instance, null, range.from, range.to);
        instance.focus();
      },
      replaceAll(text) {
        const instance = view.current;
        if (!instance) return;
        const length = instance.state.doc.length;
        instance.dispatch({ changes: { from: 0, to: length, insert: text } });
        instance.focus();
      },
      format() {
        const instance = view.current;
        if (!instance) return;
        if (!queryLanguageOf(callbacks.current.driver).supportsFormat) return;
        formatDocument(instance, callbacks.current.driver);
        instance.focus();
      },
      jumpTo(offset) {
        const instance = view.current;
        if (!instance) return;
        const pos = Math.max(0, Math.min(offset, instance.state.doc.length));
        instance.dispatch({
          selection: { anchor: pos },
          effects: EditorView.scrollIntoView(pos, { y: "center" }),
        });
        instance.focus();
      },
      focus() {
        view.current?.focus();
      },
      getView() {
        return view.current;
      },
      runCommand(command) {
        const instance = view.current;
        if (!instance) return;
        switch (command) {
          case "undo":
            undo(instance);
            break;
          case "redo":
            redo(instance);
            break;
          case "selectAll":
            selectAll(instance);
            break;
          case "copy":
            void writeClipboard(selectedText(instance));
            break;
          case "cut":
            void writeClipboard(selectedText(instance)).then(() => {
              replaceSelection(instance, "");
            });
            break;
          case "paste":
            void navigator.clipboard
              .readText()
              .then((text) => {
                if (text) replaceSelection(instance, text);
              })
              // 剪贴板不可用时静默：Ctrl+V 仍可用。
              .catch(() => {});
            break;
          case "format":
            formatDocument(instance, callbacks.current.driver);
            break;
        }
        instance.focus();
      },
    }),
    [],
  );

  return <div className="editor-host" ref={host} />;
});