/**
 * 前端侧的轻量 SQL 词法与语句拆分。
 *
 * 与 `tessera-sqlparse`（Rust）保持同一套规则：字符串、引号标识符、
 * 行注释、块注释、PostgreSQL dollar-quote 都不参与分号拆分。
 * 前端需要它来做格式化、大纲与补全位置判断，但不必为每次按键走一次 IPC。
 */

export type Dialect =
  | "generic"
  | "sqlite"
  | "mysql"
  | "postgres"
  | "mssql"
  | "clickhouse";

export function dialectOf(driver: string): Dialect {
  switch (driver) {
    case "sqlite":
      return "sqlite";
    case "mysql":
      return "mysql";
    case "postgres":
      return "postgres";
    case "mssql":
      return "mssql";
    case "clickhouse":
      return "clickhouse";
    default:
      return "generic";
  }
}

/** MySQL 在字符串里支持反斜杠转义。 */
function backslashEscapes(dialect: Dialect): boolean {
  return dialect === "mysql";
}

/** 跳过一个字面量，返回其后的位置。未闭合时返回文本末尾。 */
export function skipLiteral(sql: string, start: number, dialect: Dialect): number {
  const ch = sql[start];
  const next = sql[start + 1];

  if (ch === "-" && next === "-") {
    const end = sql.indexOf("\n", start);
    return end === -1 ? sql.length : end;
  }
  if (ch === "#" && dialect === "mysql") {
    const end = sql.indexOf("\n", start);
    return end === -1 ? sql.length : end;
  }
  if (ch === "/" && next === "*") {
    const end = sql.indexOf("*/", start + 2);
    return end === -1 ? sql.length : end + 2;
  }
  if (ch === "$" && dialect === "postgres") {
    // dollar-quote：$tag$ ... $tag$
    const match = /^\$([A-Za-z_][A-Za-z0-9_]*)?\$/.exec(sql.slice(start));
    if (match) {
      const tag = match[0];
      const bodyStart = start + tag.length;
      const end = sql.indexOf(tag, bodyStart);
      return end === -1 ? sql.length : end + tag.length;
    }
    return start + 1;
  }
  if (ch === "'" || ch === '"' || ch === "`" || ch === "[") {
    const close = ch === "[" ? "]" : ch;
    let i = start + 1;
    while (i < sql.length) {
      if (backslashEscapes(dialect) && sql[i] === "\\") {
        i += 2;
        continue;
      }
      if (sql[i] === close) {
        if (sql[i + 1] === close && close !== "]") {
          i += 2;
          continue;
        }
        return i + 1;
      }
      i += 1;
    }
    return sql.length;
  }
  return start + 1;
}

/** 按分号拆分语句，忽略字面量内部的分号。 */
export function splitStatements(sql: string, dialect: Dialect = "generic"): string[] {
  const out: string[] = [];
  let start = 0;
  let i = 0;
  while (i < sql.length) {
    const ch = sql[i];
    const next = sql[i + 1];
    const isLiteralStart =
      (ch === "-" && next === "-") ||
      (ch === "/" && next === "*") ||
      (ch === "#" && dialect === "mysql") ||
      ch === "'" ||
      ch === '"' ||
      ch === "`" ||
      ch === "[" ||
      (ch === "$" && dialect === "postgres" && /^\$([A-Za-z_][A-Za-z0-9_]*)?\$/.test(sql.slice(i)));
    if (isLiteralStart) {
      i = skipLiteral(sql, i, dialect);
      continue;
    }
    if (ch === ";") {
      const statement = sql.slice(start, i).trim();
      if (statement.length > 0) out.push(statement);
      start = i + 1;
    }
    i += 1;
  }
  const tail = sql.slice(start).trim();
  if (tail.length > 0) out.push(tail);
  return out;
}

/**
 * 去掉注释与字符串字面量，用于关键字扫描。
 *
 * `keepQuotedIdentifiers` 默认 true：保留 `` `x` `` / `"x"` / `[x]` 这类
 * **引号标识符**，只抹掉 `'...'` 字符串。补全需要表名，所以不能把它们抹掉。
 * 设成 false 时连引号标识符一起抹（用于纯关键字扫描，例如大纲）。
 */
export function stripNoise(
  sql: string,
  dialect: Dialect = "generic",
  keepQuotedIdentifiers = true,
): string {
  let out = "";
  let i = 0;
  while (i < sql.length) {
    const ch = sql[i];
    const next = sql[i + 1];
    const isComment =
      (ch === "-" && next === "-") ||
      (ch === "/" && next === "*") ||
      (ch === "#" && dialect === "mysql");
    // 单引号永远是字符串字面量。
    const isString = ch === "'";
    // 双引号/反引号/方括号是标识符引用（MySQL 的 " 也可能是字符串，
    // 但补全场景下按标识符处理更有用；标准 SQL 与 PG 都是标识符）。
    const isIdentifier = ch === '"' || ch === "`" || ch === "[";
    const shouldStrip = isComment || isString || (isIdentifier && !keepQuotedIdentifiers);
    if (shouldStrip) {
      const end = skipLiteral(sql, i, dialect);
      out += " ".repeat(end - i);
      i = end;
      continue;
    }
    out += ch;
    i += 1;
  }
  return out;
}

/** 一段 SQL 里定义的对象（供代码大纲使用）。 */
export type OutlineEntry = {
  /** CREATE / ALTER / DROP 等动作，或语句类别。 */
  action: string;
  /** 对象类型：table / view / index / function / ... */
  objectKind: string;
  /** 对象名，取不到时为空。 */
  name: string;
  /** 在原文里的起始偏移（用于点击跳转）。 */
  from: number;
  /** 语句文本的前若干字符，作为无对象名时的显示文本。 */
  preview: string;
};

const OBJECT_KINDS = [
  "table",
  "view",
  "materialized view",
  "index",
  "unique index",
  "function",
  "procedure",
  "trigger",
  "event",
  "sequence",
  "schema",
  "database",
  "type",
  "extension",
];

/**
 * 从 SQL 里提取大纲条目。
 *
 * 只识别语句级对象（CREATE/ALTER/DROP ...），不做完整语法分析；
 * 普通的 SELECT/INSERT 等作为一条「语句」条目列出，便于在长脚本里定位。
 */
export function outlineOf(sql: string, dialect: Dialect = "generic"): OutlineEntry[] {
  const entries: OutlineEntry[] = [];
  let offset = 0;

  for (const raw of splitStatementsWithOffsets(sql, dialect)) {
    offset = raw.from;
    const text = raw.text;
    const cleaned = stripNoise(text, dialect).trim();
    if (cleaned.length === 0) continue;

    const words = cleaned.toLowerCase().match(/[a-z_][a-z0-9_]*/g) ?? [];
    if (words.length === 0) continue;

    const action = words[0];
    if (!action) continue;
    if (action === "create" || action === "alter" || action === "drop") {
      // CREATE [OR REPLACE] [UNIQUE] [TEMPORARY|TEMP|UNLOGGED|MATERIALIZED] VIEW|TABLE|...
      let cursor = 1;
      let unique = false;
      if (words[cursor] === "or" && words[cursor + 1] === "replace") cursor += 2;
      if (words[cursor] === "unique") {
        unique = true;
        cursor += 1;
      }
      // 跳过对象类型之前的修饰词。
      while (
        words[cursor] === "temporary" ||
        words[cursor] === "temp" ||
        words[cursor] === "unlogged" ||
        words[cursor] === "global" ||
        words[cursor] === "local"
      ) {
        cursor += 1;
      }
      let objectKind = "";
      let nameIndex = cursor + 1;
      for (const candidate of OBJECT_KINDS) {
        const parts = candidate.split(" ");
        if (parts.every((part, at) => words[cursor + at] === part)) {
          objectKind = candidate;
          nameIndex = cursor + parts.length;
          break;
        }
      }
      if (unique && objectKind === "index") objectKind = "unique index";
      // `DROP TABLE IF EXISTS t` / `CREATE TABLE IF NOT EXISTS t`：跳过 IF [NOT] EXISTS。
      if (words[nameIndex] === "if") {
        nameIndex += 1;
        if (words[nameIndex] === "not") nameIndex += 1;
        if (words[nameIndex] === "exists") nameIndex += 1;
      }
      const name = extractName(text, words[nameIndex]);
      entries.push({
        action: action.toUpperCase(),
        objectKind,
        name,
        from: offset,
        preview: firstLine(text),
      });
      continue;
    }

    // 其他语句：按首个关键字归类，作为定位锚点。
    entries.push({
      action: action.toUpperCase(),
      objectKind: "",
      name: "",
      from: offset,
      preview: firstLine(text),
    });
  }
  return entries;
}

/** 在原文里定位对象名（保留原始大小写）。 */
function extractName(text: string, lowered: string | undefined): string {
  if (!lowered) return "";
  const pattern = new RegExp(`\\b${lowered.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}\\b`, "i");
  const match = pattern.exec(text);
  return match ? match[0] : lowered;
}

function firstLine(text: string): string {
  const line = text.split("\n")[0].trim();
  return line.length > 80 ? `${line.slice(0, 77)}...` : line;
}

/** 拆分语句并带回原文偏移（`from` 已跳过前导空白，`text` 与之对齐，`to` 为语句结束位置）。 */
export function splitStatementsWithOffsets(
  sql: string,
  dialect: Dialect,
): { text: string; from: number; to: number }[] {
  const out: { text: string; from: number; to: number }[] = [];
  let start = 0;
  let i = 0;
  const push = (raw: string, rawFrom: number, rawTo: number) => {
    if (raw.trim().length === 0) return;
    const lead = leadingSpace(raw);
    // text 与 from 必须对齐：from 指向 text[0] 在原文中的位置。
    out.push({ text: raw.slice(lead), from: rawFrom + lead, to: rawTo });
  };
  while (i < sql.length) {
    if (isLiteralStart(sql, i, dialect)) {
      i = skipLiteral(sql, i, dialect);
      continue;
    }
    if (sql[i] === ";") {
      push(sql.slice(start, i), start, i);
      start = i + 1;
    }
    i += 1;
  }
  push(sql.slice(start), start, sql.length);
  return out;
}

/** `i` 处是否是一个字面量或注释的起点。切分、定位语句、危险语句判定共用这一套规则。 */
export function isLiteralStart(sql: string, i: number, dialect: Dialect): boolean {
  const ch = sql[i];
  const next = sql[i + 1];
  return (
    (ch === "-" && next === "-") ||
    (ch === "/" && next === "*") ||
    (ch === "#" && dialect === "mysql") ||
    ch === "'" ||
    ch === '"' ||
    ch === "`" ||
    ch === "[" ||
    (ch === "$" &&
      dialect === "postgres" &&
      /^\$([A-Za-z_][A-Za-z0-9_]*)?\$/.test(sql.slice(i)))
  );
}

/**
 * 光标所在的语句。有选区时由调用方直接用选区，这里只回答「光标落在哪条语句上」。
 *
 * 光标停在两条语句之间时取下一条；停在全文末尾的空白处时取最后一条——
 * 在末尾敲了回车再按运行，重跑的仍是刚才那条，而不是什么都不执行。
 */
export function statementAtCursor(
  sql: string,
  head: number,
  dialect: Dialect = "generic",
): string | null {
  const parts = splitStatementsWithOffsets(sql, dialect);
  if (parts.length === 0) return null;
  const inside = parts.find((part) => head >= part.from && head <= part.to);
  if (inside) return inside.text;
  const next = parts.find((part) => part.from > head);
  return (next ?? parts[parts.length - 1]).text;
}

function leadingSpace(text: string): number {
  const match = /^\s*/.exec(text);
  return match ? match[0].length : 0;
}

/**
 * 后端切分结果缓存。
 *
 * 前端本地切分（`splitStatementsWithOffsets`）只理解字面量与注释，
 * 不理解块（`BEGIN...END`）与 `DELIMITER`——它会把 MySQL 存储过程切碎。
 * 执行走的是后端 `tessera-sqlparse`，语义比这里完整得多。
 *
 * 策略：本地结果先返回（同步、无延迟），后端结果到达后覆盖。
 * 这样编辑器不会因为等 IPC 而卡顿，光标定位最终也和后端一致。
 */
type Span = { text: string; from: number; to: number };

const backendSpans = new Map<string, { sql: string; spans: Span[] }>();

/** 用后端结果覆盖本地切分；`sql` 变化时旧缓存自动失效。 */
export function cacheBackendSpans(connId: string, sql: string, spans: Span[]): void {
  backendSpans.set(connId, { sql, spans });
}

/** 取后端切分结果（仅当 SQL 文本一致时有效）。 */
export function getBackendSpans(connId: string, sql: string): Span[] | null {
  const cached = backendSpans.get(connId);
  if (!cached || cached.sql !== sql) return null;
  return cached.spans;
}

/** 清掉某个连接的后端切分缓存（断开连接时调用）。 */
export function clearBackendSpans(connId: string): void {
  backendSpans.delete(connId);
}

/**
 * 把后端返回的语句偏移转成前端使用的 `{ text, from, to }`。
 *
 * 后端偏移是字节位置，前端是 UTF-16 码元位置——含中文的 SQL 两者不同。
 * 这里用前缀长度换算，保证多字节字符不会错位。
 */
export function spansFromBackend(
  sql: string,
  spans: { start: number; end: number }[],
): Span[] {
  const byteToChar = buildByteToCharMap(sql);
  return spans
    .map((span) => {
      const from = byteToChar[span.start];
      const to = byteToChar[span.end];
      if (from === undefined || to === undefined || to <= from) return null;
      return { text: sql.slice(from, to), from, to };
    })
    .filter((item): item is Span => item !== null);
}

/**
 * 字节偏移 → UTF-16 码元偏移的映射表。
 *
 * 只对多字节字符做稀疏记录，纯 ASCII 的 SQL 不额外占内存。
 */
function buildByteToCharMap(sql: string): number[] {
  const map: number[] = [];
  let bytes = 0;
  for (let i = 0; i < sql.length; ) {
    const code = sql.codePointAt(i) ?? 0;
    const units = code > 0xffff ? 2 : 1;
    const width = code < 0x80 ? 1 : code < 0x800 ? 2 : code < 0x10000 ? 3 : 4;
    map[bytes] = i;
    bytes += width;
    i += units;
  }
  map[bytes] = sql.length;
  return map;
}
