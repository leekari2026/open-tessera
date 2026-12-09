/**
 * SQL 补全的核心：把结构目录变成「带分类、注释、父级、优先级」的补全项，
 * 并按光标所在的语法位置裁剪候选。
 *
 * 补全项包含分类、注释、父级与优先级，并按光标位置裁剪候选：
 * - `CompletionKind`      补全项分类
 * - `CompletionItem.comment` 补全项注释
 * - `CompletionItem.parent`  补全项父级（所属表等）
 * - `PRIORITY`            补全项优先级
 * - `candidatesAt()`      按光标偏移取候选
 */

import type { SQLNamespace } from "@codemirror/lang-sql";
import type { Completion } from "@codemirror/autocomplete";
import type { ColumnInfo, Conn, Tab, TableCatalog } from "./types";
import { t } from "./i18n";

/** 补全项分类。 */
export type CompletionKind =
  | "table"
  | "view"
  | "column"
  | "alias"
  | "function"
  | "snippet"
  | "keyword"
  | "join";

/**
 * 类型优先级，对应 `SetAutoCompleteTypePriority`。
 * 数值越大越靠前；表 > 列 > 别名 > 函数 > 片段 > 关键字。
 *
 * 量级说明：CodeMirror 的模糊匹配罚分是 -100（前缀不完整）到 -1100（有间隔），
 * boost 直接加到该分数上。所以这里的值必须在数百量级才能起作用，
 * 但又不能大到让「类型」压过「匹配质量」——用户敲 `id` 时仍应优先列 `id`。
 */
export const PRIORITY: Record<CompletionKind, number> = {
  table: 400,
  view: 380,
  column: 300,
  alias: 250,
  function: 120,
  snippet: 100,
  keyword: 0,
  join: 500,
};

/** CodeMirror 的补全图标分类。 */
const CM_TYPE: Record<CompletionKind, string> = {
  table: "class",
  view: "interface",
  column: "property",
  alias: "variable",
  function: "function",
  snippet: "text",
  keyword: "keyword",
  join: "text",
};

/** 一个补全项。字段名对齐 `TEEAutoCompleteKeyword`。 */
export type CompletionItem = {
  /** Name：列表里显示的文本。 */
  label: string;
  /** InsertString：需要引用时与 label 不同的插入文本。 */
  apply?: string;
  /** SubInfo：次要信息，这里是列类型或表的列数。 */
  detail?: string;
  /** Comment：注释，作为补全项的 info 展示。 */
  comment?: string;
  /** ParentInfo：父级（列所属的表、表的 schema）。 */
  parent?: string;
  kind: CompletionKind;
  /** 由 `PRIORITY[kind]` 得到。 */
  boost: number;
};

const PLAIN_IDENT = /^[A-Za-z_][A-Za-z0-9_]*$/;

function quoteForDriver(driver: string): string {
  return driver === "mysql" ? "`" : '"';
}

function quoteIdentifier(name: string, quote: string): string {
  const close = quote === "[" ? "]" : quote;
  return `${quote}${name.split(close).join(close + close)}${close}`;
}

function maybeQuoted(name: string, quote: string): string | undefined {
  return PLAIN_IDENT.test(name) ? undefined : quoteIdentifier(name, quote);
}

function makeItem(
  label: string,
  kind: CompletionKind,
  quote: string,
  extra: Partial<CompletionItem> = {},
): CompletionItem {
  const item: CompletionItem = { label, kind, boost: PRIORITY[kind] };
  const apply = maybeQuoted(label, quote);
  if (apply) item.apply = apply;
  return { ...item, ...extra, kind, boost: PRIORITY[kind] };
}

/** 列 → 补全项。`parent` 是所属表名。 */
export function columnItem(
  column: ColumnInfo,
  tableName: string,
  quote: string,
): CompletionItem {
  const detailParts: string[] = [];
  if (column.typeName) detailParts.push(column.typeName);
  if (column.primaryKey) detailParts.push("PK");
  if (column.notNull) detailParts.push("NOT NULL");
  if (column.defaultValue) detailParts.push(t("默认 {0}", { 0: column.defaultValue }));
  return makeItem(column.name, "column", quote, {
    detail: detailParts.join(" · ") || undefined,
    comment: column.comment ?? undefined,
    parent: tableName,
  });
}

/** 表 → 补全项。`parent` 是所属 schema/库。 */
export function tableItem(
  table: TableCatalog,
  namespace: string | undefined,
  quote: string,
): CompletionItem {
  const isView = table.kind === "view" || table.kind === "matview";
  const kindLabel =
    table.kind === "sequence" ? t("序列") : isView ? t("视图") : t("表");
  return makeItem(table.name, isView ? "view" : "table", quote, {
    detail: `${kindLabel} · ${table.columns.length} 列`,
    comment: table.comment ?? undefined,
    parent: namespace,
  });
}

/**
 * 把结构目录转成 `@codemirror/lang-sql` 的 schema。
 *
 * - 已知命名空间（MySQL 库 / PG schema / SQLite main）嵌套为 `namespace.table`；
 * - 未知命名空间（null → 当前库）平铺到顶层，配合 defaultSchema 仍可
 *   用 `table.` 和 `alias.` 补全；
 * - 表项带注释与列数，列项带类型、PK/NOT NULL/默认值与列注释。
 */
export function buildSqlSchema(
  catalogs: Record<string, TableCatalog[]>,
  driver: string,
): SQLNamespace | undefined {
  const quote = quoteForDriver(driver);
  const entries = Object.entries(catalogs).filter(([, tables]) => tables.length > 0);
  if (entries.length === 0) return undefined;

  const tableMap = (
    tables: TableCatalog[],
    namespace: string | undefined,
  ): Record<string, SQLNamespace> => {
    const map: Record<string, SQLNamespace> = {};
    for (const table of tables) {
      // self 是表名本身作为父级补全项，children 只放列，
      // 这样 `alias.` 之后不会再把表名自己列出来。
      map[table.name] = {
        self: tableItem(table, namespace, quote),
        children: table.columns.map((column) => columnItem(column, table.name, quote)),
      } as unknown as SQLNamespace;
    }
    return map;
  };

  const root: Record<string, SQLNamespace> = {};
  for (const [namespace, tables] of entries) {
    if (namespace === "") Object.assign(root, tableMap(tables, undefined));
    else root[namespace] = tableMap(tables, namespace);
  }
  return root;
}

/**
 * 查询标签页补全使用的命名空间：
 * - 表/对象页直接用它自己的 namespace；
 * - PG 用 public（没有则第一个 schema）；
 * - MySQL 用初始库，切库后跟随 currentDatabase；
 * - SQLite 用 main。
 */
export function editorNamespace(
  conn: Conn,
  tab: Tab,
  initialDatabase: string,
): string | null {
  if (tab.namespace) return tab.namespace;
  if (conn.driver === "postgres") {
    if (conn.namespaces.includes("public")) return "public";
    return conn.namespaces[0] ?? null;
  }
  if (conn.driver === "mysql") {
    return conn.currentDatabase || initialDatabase || null;
  }
  if (conn.driver === "sqlite") return "main";
  return null;
}

/** 只有目录里确实有该命名空间时，才把它作为默认 schema。 */
export function defaultSchemaOf(
  namespace: string | null,
  catalogs: Record<string, TableCatalog[]>,
): string | undefined {
  return namespace && catalogs[namespace] ? namespace : undefined;
}

/**
 * 光标位置允许出现的补全分类，对应 `NParser::findPossibleIdents(offset)`。
 *
 * 做法：取光标前的一段文本，找到最后一个决定语法的关键字。
 * 不做完整语法分析（那是 `tessera-sqlparse` 的活），只按最近的关键字裁剪。
 */
export type CandidateScope = "table" | "column" | "any";

const TABLE_KEYWORDS = ["from", "join", "into", "update", "table", "truncate"];
const COLUMN_KEYWORDS = [
  "select",
  "where",
  "and",
  "or",
  "on",
  "having",
  "set",
  "by",
  "using",
];

/** 从光标往前找，最后一个影响候选范围的关键字。 */
export function scopeAt(textBefore: string): CandidateScope {
  // 去掉注释与字符串，避免把 'from' 当成关键字。
  const cleaned = stripLiteralsAndComments(textBefore);
  const words = cleaned.toLowerCase().match(/[a-z_][a-z0-9_]*/g) ?? [];
  for (let i = words.length - 1; i >= 0; i -= 1) {
    const word = words[i];
    if (TABLE_KEYWORDS.includes(word)) {
      // `UPDATE x SET` 之后是列，不是表；`SET` 更近，会被下一轮先命中，
      // 这里只在紧跟表关键字且其后没有 set 时返回 table。
      return "table";
    }
    if (COLUMN_KEYWORDS.includes(word)) return "column";
    // 遇到语句边界就不再往前找。
    if (word === "insert" || word === "delete" || word === "create") return "table";
  }
  return "any";
}

/** 把字符串字面量与注释替换成空格，长度保持不变。 */
function stripLiteralsAndComments(text: string): string {
  let out = "";
  let i = 0;
  while (i < text.length) {
    const ch = text[i];
    const next = text[i + 1];
    if (ch === "-" && next === "-") {
      const end = text.indexOf("\n", i);
      const stop = end === -1 ? text.length : end;
      out += " ".repeat(stop - i);
      i = stop;
    } else if (ch === "/" && next === "*") {
      const end = text.indexOf("*/", i + 2);
      const stop = end === -1 ? text.length : end + 2;
      out += " ".repeat(stop - i);
      i = stop;
    } else if (ch === "'" || ch === '"' || ch === "`") {
      const quote = ch;
      let j = i + 1;
      while (j < text.length) {
        if (text[j] === "\\" && quote !== "`") {
          j += 2;
          continue;
        }
        if (text[j] === quote) {
          if (text[j + 1] === quote) {
            j += 2;
            continue;
          }
          j += 1;
          break;
        }
        j += 1;
      }
      out += " ".repeat(j - i);
      i = j;
    } else {
      out += ch;
      i += 1;
    }
  }
  return out;
}

/** 该分类在当前语法位置是否允许出现。 */
export function allowsKind(kind: CompletionKind, scope: CandidateScope): boolean {
  if (scope === "any") return true;
  if (scope === "table") {
    return kind === "table" || kind === "view" || kind === "snippet";
  }
  // column scope：列、别名、函数、片段、关键字都可以。
  return kind !== "table" && kind !== "view";
}

/** 自检用：直接暴露语法位置判定。 */
export { scopeAt as scopeOfTest };

/**
 * 把补全项转成 CodeMirror 的 `Completion`。
 * `info` 用函数形式，只有真正展开某项时才求值。
 */
export function toCompletion(item: CompletionItem): Completion {
  const completion: Completion = {
    label: item.label,
    type: CM_TYPE[item.kind],
    boost: item.boost,
  };
  if (item.detail) completion.detail = item.detail;
  if (item.apply) completion.apply = item.apply;
  const infoParts: string[] = [];
  if (item.parent) infoParts.push(t("父级：{0}", { 0: item.parent }));
  if (item.comment) infoParts.push(item.comment);
  if (infoParts.length > 0) {
    const text = infoParts.join("\n\n");
    completion.info = () => ({ dom: infoDom(text) });
  }
  return completion;
}

/** 补全项的 info 面板：父级与注释分两段显示。 */
function infoDom(text: string): HTMLElement {
  const host = document.createElement("div");
  const [head, ...rest] = text.split("\n\n");
  const parent = document.createElement("div");
  parent.className = "cm-completionInfoParent";
  parent.textContent = head;
  host.appendChild(parent);
  for (const block of rest) {
    const body = document.createElement("div");
    body.className = "cm-completionInfoBody";
    body.textContent = block;
    host.appendChild(body);
  }
  return host;
}
