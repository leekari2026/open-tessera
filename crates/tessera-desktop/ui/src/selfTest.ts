/**
 * 前端纯函数的自检。用 `npm run check` 运行。
 *
 * 覆盖：语句拆分、补全位置判定、SQL 格式化、代码大纲、片段展开。
 * 用 esbuild 打包后由 Node 执行，不引入测试框架依赖。
 */

import { invokeErrorMessage } from "./platform/core";
import { buildShortcutGroups, editMenuItems, inputEditCommand } from "./editKeys";
import { dialectOf, outlineOf, splitStatements, statementAtCursor } from "./sqlLint";
import {
  parseClickHousePlan,
  parseMySqlPlan,
  parsePostgresPlan,
  parseSqlitePlan,
  planCostPercent,
  planKind,
} from "./planTree";
import {
  allIndexStatements,
  formatByteSize,
  formatDocumentCount,
  indexColumnText,
  indexCreateStatement,
} from "./collectionInfo";
import type { SchemaIndex } from "./types";
import {
  booleanGlyph,
  isBooleanType,
  isDateLikeType,
  sameCellValue,
  visualizeWhitespace,
} from "./gridDisplay";
import {
  dangerConfirmMessage,
  dangerousStatements,
  dangerOf,
  hasTopLevelWhere,
} from "./sqlDanger";
import {
  connectionTypePolicies,
  connectionColor,
  connectionTypeLabel,
  connectionTypeOf,
  isProductionConnection,
  normalizeConnectionAppearance,
} from "./connectionType";
import {
  availableViews,
  bytesToHex,
  bytesToText,
  hexDumpBytes,
  hexToBytes,
  isImageUrl,
  isSvgText,
  looksLikeXml,
  prettyXml,
  safeFileStem,
  sniffImage,
} from "./valueViews";
import {
  GROUP_LIMIT,
  groupFilter,
  groupPlan,
  isNumericType,
  numericColumnsOf,
  quoteIdent,
} from "./grouping";
import { allowsKind, PRIORITY, scopeAt } from "./sqlSchema";
import { parseTableRefs, resolveQualifier, scopeAtCursor } from "./sqlScope";
import { statementKeywords } from "./sqlKeywords";
import { formatSql } from "./sqlFormat";
import { expandSnippet } from "./snippets";
import { matrixToRows, parseDelimited, parseJson, sqlLiteral } from "./importParse";
import { sqlForInsert, tablesForRequest, toolDetail, toolGroupSummary, toolTitle, validateRequest, type AiEvent, type AiHistoryEntry } from "./ai";
import { dropTableSql, generateSql, renameTableSql, type GenerateTable } from "./sqlGenerator";
import { inferColumnType, importTableModel, sqlTypeFor } from "./importTypes";
import { insertStatement, strategyOptions } from "./importSql";
import { maintenanceOps, maintenanceSql } from "./maintenance";
import {
  countSql,
  expressionSql,
  isQueryLike,
  resultNameOf,
  statementTextsOf,
} from "./sqlRun";
import {
  extensionDropSql,
  extensionInstallSql,
  serverObjectColumns,
  serverObjectLabel,
} from "./serverObjects";
import {
  dependencyDisplayName,
  dependencyKindLabel,
  dependencyRows,
  dependencyTypeLabel,
} from "./dependencyView";
import {
  buildTableExportSpec,
  DEFAULT_EXPORT_TEMPLATE,
  transferSummary,
} from "./transferPlan";
import { formatSize, formatRows, statTitle } from "./stats";
import { aiReducer, discardTail, type AiAssistantMessage, type AiState } from "./aiStore";
import { parseInline, parseMarkdown } from "./markdown";
import {
  assignLayers,
  boxWidth,
  clipLabel,
  layoutEr,
  routeEdge,
  routePath,
  textUnits,
  type ErEdge,
} from "./erLayout";
import { buildErSvg, type ErColors } from "./erSvg";
import {
  argumentLabel,
  bodyLineCount,
  buildRoutineCall,
  isStatementLine,
  parseRoutineArguments,
} from "./routines";
import { IDLE_DEBUG, reduceDebug, type DebugState } from "./debugStore";
import { lineStartOffset } from "./languageClient";
import { hasTranslation } from "./i18n";
import EN from "./i18n-en.json";
import {
  appendError,
  connectionErrorEntry,
  errorDialogTitle,
  type ErrorEntry,
} from "./errorQueue";
import { activeAuth, firstMissing, httpTunnelError, httpTunnelScript, visibleFields } from "./connForm";
import type { ConnectionForm } from "./types";
import {
  alterCapabilitiesOf,
  capabilitiesOf,
  cellText,
  connectionErrorText,
  dumpInputFor,
  isResultSet,
  setNullDisplay,
} from "./types";
import { initialModel, reducer } from "./state";
import { exportText, toCsv, toJson, toMarkdown, toXml } from "./format";
import {
  escapeFormula,
  toHtml,
  toInsertSql,
  toUpdateSql,
  toTsv,
} from "./format";
import { historyEntryFromExecution } from "./history";
import { mergeFilterHistory } from "./filterHistory";
import { mergeRecent } from "./recentSql";
import { snapshotTabs } from "./tabRestore";
import {
  appendCondition,
  conditionText,
  operatorsFor,
} from "./filterBy";
import {
  commandName,
  currentCommandToken,
  hintsFor,
  isSqlDriver,
  queryLanguageOf,
  REDIS_COMMANDS,
} from "./queryLanguage";
import {
  baseQueryTitle,
  defaultNamespaceOf,
  defaultQueryNamespace,
  dropConfirmMessage,
  namespaceKindLabel,
  namespaceToSwitch,
  queryNamespaceOptionLabel,
  queryNamespaceOptions,
  queryTabContext,
  queryTabTitle,
  switchableNamespaces,
  tabNamespace,
} from "./queryTab";
import { byteToUtf16Offset, utf16ToByteOffset } from "./rustScope";
import type { Conn, ResultSet, Tab } from "./types";
import {
  displayedScriptPercent,
  formatBytes,
  scriptDoneMessage,
  scriptPercent,
  scriptSummary,
  type ScriptProgressState,
} from "./scriptImport";
import {
  estimateRemaining,
  formatDuration,
  progressEtaLabel,
  recordSample,
  type EtaSample,
} from "./progressEta";

const scopeOfTest = scopeAt;

/** 只保留表引用的语义字段，避免断言依赖内部偏移。 */
const briefRef = (ref: { table: string; schema: string | null; alias: string | null }) => ({
  table: ref.table,
  schema: ref.schema,
  alias: ref.alias,
});

let passed = 0;
let failed = 0;

function eq(name: string, actual: unknown, expected: unknown): void {
  const a = JSON.stringify(actual);
  const b = JSON.stringify(expected);
  if (a === b) {
    passed += 1;
  } else {
    failed += 1;
    console.error(`FAIL ${name}\n  actual:   ${a}\n  expected: ${b}`);
  }
}

// ---------- 语句拆分 ----------
eq(
  "split: 字符串里的分号不拆",
  splitStatements("SELECT 'a;b'; SELECT 2", "generic"),
  ["SELECT 'a;b'", "SELECT 2"],
);
eq(
  "split: 注释里的分号不拆",
  splitStatements("SELECT 1 -- a;b\n; SELECT 2", "generic"),
  ["SELECT 1 -- a;b", "SELECT 2"],
);
eq(
  "split: PG dollar-quote",
  splitStatements("SELECT $$a;b$$; SELECT 2", "postgres"),
  ["SELECT $$a;b$$", "SELECT 2"],
);
eq(
  "split: MySQL 反斜杠转义",
  splitStatements("SELECT 'a\\';b'; SELECT 2", "mysql"),
  ["SELECT 'a\\';b'", "SELECT 2"],
);
eq("split: 空输入", splitStatements("   ", "generic"), []);

// ---------- 补全位置 ----------
eq("scope: FROM 之后给表", scopeOfTest("SELECT * FROM "), "table");
eq("scope: JOIN 之后给表", scopeOfTest("SELECT * FROM a JOIN "), "table");
eq("scope: SELECT 之后给列", scopeOfTest("SELECT "), "column");
eq("scope: WHERE 之后给列", scopeOfTest("SELECT * FROM t WHERE "), "column");
eq("scope: UPDATE 之后给表", scopeOfTest("UPDATE "), "table");
eq("scope: UPDATE ... SET 之后给列", scopeOfTest("UPDATE t SET "), "column");
eq(
  "scope: 字符串里的 from 不算关键字",
  scopeOfTest("SELECT * FROM t WHERE x = 'from '"),
  "column",
);
eq("scope: 空文档不限", scopeOfTest(""), "any");

// ---------- SQL 格式化 ----------
eq(
  "format: 主子句各占一行且关键字大写",
  formatSql("select a, b from t where a = 1"),
  "SELECT a, b\nFROM t\nWHERE a = 1",
);
eq(
  "format: 字符串原样保留",
  formatSql("select 'from x' from t"),
  "SELECT 'from x'\nFROM t",
);
eq(
  "format: 两条语句之间空行，末尾分号跟随原文",
  formatSql("select 1; select 2"),
  "SELECT 1;\n\nSELECT 2",
);
eq(
  "format: 原文末尾有分号则保留",
  formatSql("select 1; select 2;"),
  "SELECT 1;\n\nSELECT 2;",
);
eq(
  "format: 格式化可重复执行",
  formatSql(formatSql("select a from t where b = 1;")),
  formatSql("select a from t where b = 1;"),
);

// 多字符运算符必须整体保留，拆成 `> =` / `: =` 会让 SQL 直接跑不起来。
eq(
  "format: 比较运算符不被拆开",
  formatSql("select * from t where a>=1 and b<=2 and c!=3 and d<>4;", {
    dialect: "mysql",
  }),
  "SELECT *\nFROM t\nWHERE a >= 1\n  AND b <= 2\n  AND c != 3\n  AND d <> 4;",
);
eq(
  "format: MySQL 变量与赋值号",
  formatSql("set @x := 1; select @@global.max_connections, @x;", {
    dialect: "mysql",
  }),
  "SET @x := 1;\n\nSELECT @@global.max_connections, @x;",
);
eq(
  "format: PG 转型与 JSON 运算符",
  formatSql("select a::text, j->'k', j->>'v' from t;", { dialect: "postgres" }),
  "SELECT a::text, j->'k', j->>'v'\nFROM t;",
);
eq(
  "format: BETWEEN 里的 AND 不断行",
  formatSql("select * from t where d between 'a' and 'b' and x=1;", {
    dialect: "mysql",
  }),
  "SELECT *\nFROM t\nWHERE d BETWEEN 'a' AND 'b'\n  AND x = 1;",
);
eq(
  "format: MySQL # 注释里的分号不切语句",
  formatSql("# 说明; 仍在注释里\nselect 1;", { dialect: "mysql" }),
  "# 说明; 仍在注释里\nSELECT 1;",
);
eq(
  "format: PG dollar-quote 原样保留",
  formatSql("select $$a;b$$ as x;", { dialect: "postgres" }),
  "SELECT $$a;b$$ AS x;",
);
eq(
  "format: 表名后的列清单留空格",
  formatSql("insert into users(a, b) values(1, 2);", { dialect: "mysql" }),
  "INSERT INTO users (a, b)\nVALUES (1, 2);",
);
// 存储过程体里有自己的分号，前端切分器不认识块结构，原样返回比改坏安全。
eq(
  "format: DELIMITER 脚本原样返回",
  formatSql("DELIMITER $$\nCREATE PROCEDURE p() BEGIN SELECT 1; END$$\nDELIMITER ;", {
    dialect: "mysql",
  }),
  "DELIMITER $$\nCREATE PROCEDURE p() BEGIN SELECT 1; END$$\nDELIMITER ;",
);

// ---------- 片段展开 ----------
eq("snippet: 展开占位符", expandSnippet("SELECT ${1:*}\nFROM ${2:table};"), {
  text: "SELECT *\nFROM table;",
  placeholders: [
    { from: 7, to: 8, index: 1 },
    { from: 14, to: 19, index: 2 },
  ],
});
eq("snippet: 无占位符原样", expandSnippet("SELECT 1"), {
  text: "SELECT 1",
  placeholders: [],
});
eq("snippet: 未闭合原样保留", expandSnippet("a ${1:b"), {
  text: "a ${1:b",
  placeholders: [],
});

// ---------- 代码大纲 ----------
eq(
  "outline: CREATE TABLE 识别表名",
  outlineOf("CREATE TABLE users (id INT);", "generic").map((entry) => ({
    action: entry.action,
    kind: entry.objectKind,
    name: entry.name,
  })),
  [{ action: "CREATE", kind: "table", name: "users" }],
);
eq(
  "outline: CREATE OR REPLACE VIEW",
  outlineOf("create or replace view v1 as select 1", "generic").map((entry) => ({
    action: entry.action,
    kind: entry.objectKind,
    name: entry.name,
  })),
  [{ action: "CREATE", kind: "view", name: "v1" }],
);
eq(
  "outline: CREATE UNIQUE INDEX",
  outlineOf("CREATE UNIQUE INDEX idx_a ON t(a);", "generic").map((entry) => ({
    kind: entry.objectKind,
    name: entry.name,
  })),
  [{ kind: "unique index", name: "idx_a" }],
);

// ---------- 方言映射 ----------
eq("dialect: mysql", dialectOf("mysql"), "mysql");
eq("dialect: 未知驱动回退 generic", dialectOf("redis"), "generic");

// ---------- 导入解析 ----------
eq(
  "csv: 基本解析",
  parseDelimited("id,name\n1,a\n2,b", ","),
  [["id", "name"], ["1", "a"], ["2", "b"]],
);
eq(
  "csv: 引号内逗号不拆",
  parseDelimited('id,note\n1,"a,b"', ","),
  [["id", "note"], ["1", "a,b"]],
);
eq(
  "csv: 双写引号还原",
  parseDelimited('1,"say ""hi"""', ","),
  [["1", 'say "hi"']],
);
eq(
  "csv: CRLF 处理",
  parseDelimited("a,b\r\n1,2\r\n", ","),
  [["a", "b"], ["1", "2"]],
);
eq(
  "tsv: 制表符分隔",
  parseDelimited("a\tb\n1\t2", "\t"),
  [["a", "b"], ["1", "2"]],
);
eq(
  "csv: 空行被丢弃",
  parseDelimited("a\n\n1\n\n", ","),
  [["a"], ["1"]],
);
eq(
  "matrix: 有表头映射成行对象",
  matrixToRows(
    [["id", "name"], ["1", "a"]],
    true,
  ),
  { sourceColumns: ["id", "name"], rows: [{ id: "1", name: "a" }] },
);
eq(
  "matrix: 无表头自动命名",
  matrixToRows([["1", "a"]], false),
  { sourceColumns: ["col1", "col2"], rows: [{ col1: "1", col2: "a" }] },
);
eq(
  "matrix: 空单元格变 NULL",
  matrixToRows([["id", "name"], ["1", ""]], true),
  { sourceColumns: ["id", "name"], rows: [{ id: "1", name: null }] },
);
eq("json: 数组取并集列", parseJson('[{"a":1},{"b":2}]'), {
  columns: ["a", "b"],
  rows: [{ a: 1 }, { b: 2 }],
});
eq("json: 单对象视为一行", parseJson('{"a":1}').rows.length, 1);
eq("sql 字面量: 数值列不加引号", sqlLiteral("42", "int"), "42");
eq("sql 字面量: 文本列加引号", sqlLiteral("a", "varchar(10)"), "'a'");
eq("sql 字面量: 单引号转义", sqlLiteral("it's", "text"), "'it''s'");
eq("sql 字面量: NULL", sqlLiteral(null, "text"), "NULL");
eq(
  "sql 字面量: 数值列非数字退回文本",
  sqlLiteral("abc", "int"),
  "'abc'",
);

// ---------- 补全优先级 ----------
eq(
  "priority: 表高于列高于关键字",
  PRIORITY.table > PRIORITY.column && PRIORITY.column > PRIORITY.keyword,
  true,
);
eq(
  "priority: 别名高于函数",
  PRIORITY.alias > PRIORITY.function,
  true,
);
eq("allows: FROM 位置不给列", allowsKind("column", "table"), false);
eq("allows: FROM 位置给表", allowsKind("table", "table"), true);
eq("allows: WHERE 位置给列", allowsKind("column", "column"), true);
eq("allows: WHERE 位置不给表", allowsKind("table", "column"), false);

// ---------- FROM 子句解析（补全作用域）----------
eq(
  "scope: 单表",
  parseTableRefs("SELECT * FROM users", "mysql").map(briefRef),
  [{ table: "users", schema: null, alias: null }],
);
eq(
  "scope: 表 + 别名",
  parseTableRefs("SELECT * FROM users u", "mysql").map(briefRef),
  [{ table: "users", schema: null, alias: "u" }],
);
eq(
  "scope: AS 别名",
  parseTableRefs("SELECT * FROM users AS u", "mysql").map(briefRef),
  [{ table: "users", schema: null, alias: "u" }],
);
eq(
  "scope: schema.table",
  parseTableRefs("SELECT * FROM public.users", "postgres").map(briefRef),
  [{ table: "users", schema: "public", alias: null }],
);
eq(
  "scope: 逗号分隔多表",
  parseTableRefs("SELECT * FROM users u, orders o", "mysql").map(briefRef),
  [
    { table: "users", schema: null, alias: "u" },
    { table: "orders", schema: null, alias: "o" },
  ],
);
eq(
  "scope: JOIN 多表",
  parseTableRefs("SELECT * FROM users u JOIN orders o ON o.user_id = u.id", "mysql").map(briefRef),
  [
    { table: "users", schema: null, alias: "u" },
    { table: "orders", schema: null, alias: "o" },
  ],
);
eq(
  "scope: 没有 FROM 时为空",
  parseTableRefs("SELECT id, name", "mysql"),
  [],
);
eq(
  "scope: FROM 子查询：只有别名 t 作为派生表",
  parseTableRefs("SELECT * FROM (SELECT 1) t", "mysql").map(briefRef),
  [{ table: "t", schema: null, alias: null }],
);
eq(
  "scope: WHERE 后的词不当表名",
  parseTableRefs("SELECT * FROM users WHERE name = 'x'", "mysql").map(briefRef),
  [{ table: "users", schema: null, alias: null }],
);

// 回归：截图的错误场景 —— 只查 users 时不应出现 orders 的列
const bugSql = "select use from users";
const bugScope = scopeAtCursor(bugSql, bugSql.length, "mysql");
eq("scope: 光标作用域只含 users", (bugScope?.tables ?? []).map(briefRef), [
  { table: "users", schema: null, alias: null },
]);
eq("scope: 识别出 hasFrom", bugScope?.hasFrom, true);
eq("scope: 别名 u 解析到 users", (() => {
  const sql = "SELECT * FROM users u WHERE u.";
  const scope = scopeAtCursor(sql, sql.length, "mysql");
  const ref = scope ? resolveQualifier(scope, "u") : null;
  return ref?.table;
})(), "users");
eq("scope: 表名限定符解析到 users", (() => {
  const sql = "SELECT * FROM users WHERE users.";
  const scope = scopeAtCursor(sql, sql.length, "mysql");
  const ref = scope ? resolveQualifier(scope, "users") : null;
  return ref?.table;
})(), "users");
eq("scope: 未知限定符返回 null", (() => {
  const sql = "SELECT * FROM users WHERE x.";
  const scope = scopeAtCursor(sql, sql.length, "mysql");
  return scope ? resolveQualifier(scope, "x") : "no-scope";
})(), null);
eq("scope: 限定符识别", (() => {
  // 光标紧跟在 `u.` 之后（限定符补全场景）。
  const sql = "SELECT * FROM users u WHERE u.";
  const scope = scopeAtCursor(sql, sql.length, "mysql");
  return scope?.qualifier;
})(), "u");
eq("scope: 输入到一半时不再是限定符", (() => {
  const sql = "SELECT * FROM users u WHERE u.ema";
  const scope = scopeAtCursor(sql, sql.length, "mysql");
  return scope?.qualifier;
})(), null);
eq("scope: 空语句开头判定", (() => {
  // 光标在语句最开头（还没输入任何内容）。
  const sql = "  ";
  const scope = scopeAtCursor(sql, sql.length, "mysql");
  // 只有空白时没有语句，返回 null；这里直接验证「输入 U 之后」的场景。
  const typed = "  U";
  const typedScope = scopeAtCursor(typed, typed.length, "mysql");
  return { blank: scope, typedStart: typedScope?.atStatementStart };
})(), { blank: null, typedStart: true });
eq("scope: 输入到 FROM 之后不再是语句开头", (() => {
  const sql = "SELECT * FROM ";
  const scope = scopeAtCursor(sql, sql.length, "mysql");
  return scope?.atStatementStart;
})(), false);
eq("scope: 多语句只取光标所在那条", (() => {
  const sql = "SELECT * FROM a; SELECT * FROM b";
  const scope = scopeAtCursor(sql, sql.length, "mysql");
  return scope?.tables.map((t) => t.table);
})(), ["b"]);

// ---------- 语句级关键字 ----------
eq(
  "keywords: MySQL 含 USE",
  statementKeywords("mysql").includes("USE"),
  true,
);
eq(
  "keywords: MySQL 含 SHOW/DESCRIBE",
  ["SHOW", "DESCRIBE"].every((k) => statementKeywords("mysql").includes(k)),
  true,
);
eq(
  "keywords: PostgreSQL 含 COPY",
  statementKeywords("postgres").includes("COPY"),
  true,
);
eq(
  "keywords: SQLite 含 PRAGMA",
  statementKeywords("sqlite").includes("PRAGMA"),
  true,
);
eq(
  "keywords: 通用含 SELECT",
  statementKeywords("generic").includes("SELECT"),
  true,
);

// ---------- 回归：截图的错误场景 ----------
// `select use from users` 里只声明了 users，不应出现 orders 的列。
eq("回归: 只有 users 时不含 orders", (() => {
  const sql = "select use from users";
  const scope = scopeAtCursor(sql, sql.length, "mysql");
  const names = (scope?.tables ?? []).map((t) => t.table);
  return names.includes("orders");
})(), false);
eq("回归: 空语句没有表引用（不退回全表）", (() => {
  const sql = "select us";
  const scope = scopeAtCursor(sql, sql.length, "mysql");
  return { hasFrom: scope?.hasFrom, tables: scope?.tables.length };
})(), { hasFrom: false, tables: 0 });
eq("回归: 多表 JOIN 两个表都在作用域里", (() => {
  const sql = "select  from users u join orders o on o.user_id = u.id";
  const scope = scopeAtCursor(sql, sql.length, "mysql");
  return (scope?.tables ?? []).map((t) => `${t.table}:${t.alias}`);
})(), ["users:u", "orders:o"]);
eq("回归: 别名 o 解析到 orders", (() => {
  const sql = "select * from users u join orders o on o.";
  const scope = scopeAtCursor(sql, sql.length, "mysql");
  return scope ? resolveQualifier(scope, "o")?.table : "no-scope";
})(), "orders");

// ---------- 第二轮：边界场景（探测发现的缺陷）----------
eq("边界: EXTRACT 里的 FROM 不算表", parseTableRefs(
  "SELECT EXTRACT(YEAR FROM created_at) FROM users", "mysql",
).map(briefRef), [{ table: "users", schema: null, alias: null }]);
eq("边界: 子查询里的表不进外层", parseTableRefs(
  "SELECT * FROM users WHERE EXISTS (SELECT 1 FROM orders)", "mysql",
).map(briefRef), [{ table: "users", schema: null, alias: null }]);
eq("边界: 反引号表名保留", parseTableRefs(
  "SELECT * FROM `users` u", "mysql",
).map(briefRef), [{ table: "users", schema: null, alias: "u" }]);
eq("边界: 双引号表名保留", parseTableRefs(
  'SELECT * FROM "users"', "postgres",
).map(briefRef), [{ table: "users", schema: null, alias: null }]);
eq("边界: UPDATE 的表与 SET 不当别名", parseTableRefs(
  "UPDATE users SET name = 1", "mysql",
).map(briefRef), [{ table: "users", schema: null, alias: null }]);
eq("边界: UPDATE 带别名", parseTableRefs(
  "UPDATE users u SET u.name = 1", "mysql",
).map(briefRef), [{ table: "users", schema: null, alias: "u" }]);
eq("边界: INSERT INTO 目标表", parseTableRefs(
  "INSERT INTO users (name) VALUES (1)", "mysql",
).map(briefRef), [{ table: "users", schema: null, alias: null }]);
eq("边界: CTE 定义体不进主作用域", (() => {
  const sql = "WITH x AS (SELECT * FROM orders) SELECT * FROM users";
  const scope = scopeAtCursor(sql, sql.length, "mysql");
  return (scope?.tables ?? []).map((ref) => ref.table).sort();
})(), ["users", "x"]);
eq("边界: CTE 语句类别是 select", (() => {
  const sql = "WITH x AS (SELECT 1) SELECT * FROM x";
  return scopeAtCursor(sql, sql.length, "mysql")?.kind;
})(), "select");
eq("边界: 多个 CTE", (() => {
  const sql = "WITH a AS (SELECT 1), b AS (SELECT 2) SELECT * FROM users";
  const scope = scopeAtCursor(sql, sql.length, "mysql");
  return (scope?.tables ?? []).map((ref) => ref.table).sort();
})(), ["a", "b", "users"]);
eq("边界: TRIM 的 FROM", parseTableRefs(
  "SELECT TRIM(BOTH FROM name) FROM users", "mysql",
).map(briefRef), [{ table: "users", schema: null, alias: null }]);
eq("边界: UPDATE 语句类别", scopeAtCursor(
  "UPDATE users SET name = 1", 24, "mysql",
)?.kind, "update");
eq("边界: INSERT 语句类别", scopeAtCursor(
  "INSERT INTO users (a) VALUES (1)", 24, "mysql",
)?.kind, "insert");
eq("边界: DELETE 语句类别", scopeAtCursor(
  "DELETE FROM users WHERE id = 1", 22, "mysql",
)?.kind, "delete");

// ---------- 第三轮：格式化器边界 ----------
eq("fmt: LIMIT 数字不被拆开", formatSql("select a from t limit 10"), "SELECT a\nFROM t\nLIMIT 10");
eq("fmt: IN 括号", formatSql("select a from t where x in (1,2,3)"), "SELECT a\nFROM t\nWHERE x IN (1, 2, 3)");
eq("fmt: VALUES 括号", formatSql("insert into users (a,b) values (1,2)"), "INSERT INTO users (a, b)\nVALUES (1, 2)");
eq("fmt: COUNT(*)", formatSql("SELECT COUNT(*) FROM t"), "SELECT COUNT(*)\nFROM t");
eq("fmt: 一元负号", formatSql("select a from t where b = -3.14"), "SELECT a\nFROM t\nWHERE b = -3.14");
eq("fmt: 二元减号", formatSql("select a - b from t"), "SELECT a - b\nFROM t");
eq("fmt: 小数", formatSql("select a from t where b = 1.5"), "SELECT a\nFROM t\nWHERE b = 1.5");
eq("fmt: 科学计数", formatSql("select a from t where b = 1e10"), "SELECT a\nFROM t\nWHERE b = 1e10");
eq("fmt: 幂等", (() => {
  const once = formatSql("select a,b from t where c=1 limit 5");
  return formatSql(once) === once;
})(), true);

// ---------- 第三轮：大纲边界 ----------
eq("outline: CREATE TEMPORARY TABLE", outlineOf("CREATE TEMPORARY TABLE tmp (a INT);", "mysql").map((e) => ({
  action: e.action, kind: e.objectKind, name: e.name,
})), [{ action: "CREATE", kind: "table", name: "tmp" }]);
eq("outline: DROP TABLE IF EXISTS", outlineOf("DROP TABLE IF EXISTS users;", "mysql").map((e) => ({
  action: e.action, kind: e.objectKind, name: e.name,
})), [{ action: "DROP", kind: "table", name: "users" }]);
eq("outline: CREATE TABLE IF NOT EXISTS", outlineOf("CREATE TABLE IF NOT EXISTS users (id INT);", "mysql").map((e) => ({
  kind: e.objectKind, name: e.name,
})), [{ kind: "table", name: "users" }]);
eq("outline: CREATE MATERIALIZED VIEW", outlineOf("CREATE MATERIALIZED VIEW mv AS SELECT 1;", "postgres").map((e) => ({
  kind: e.objectKind, name: e.name,
})), [{ kind: "materialized view", name: "mv" }]);

// ---------- 第三轮：片段边界 ----------
eq("snippet: 0 号保留为最后停靠点", expandSnippet("${0:last} ${1:first}").placeholders.map((p) => p.index), [0, 1]);
eq("snippet: 自动编号从 1 开始", expandSnippet("${1:a} ${2:b}").placeholders.map((p) => p.index), [1, 2]);
eq("snippet: 空占位符", expandSnippet("a ${} b").placeholders.length, 1);
eq("snippet: 非法编号退化为自动", expandSnippet("${abc}").placeholders[0].index, 1);
eq("snippet: 中文占位符", expandSnippet("中文 ${1:占位} 测试").text, "中文 占位 测试");

// ---------- 第三轮：导入边界 ----------
eq("csv: UTF-8 BOM 被剥离", parseDelimited("\ufeffa,b\n1,2", ",")[0], ["a", "b"]);
eq("csv: 引号内含换行", parseDelimited('a,b\n"x\ny",2', ","), [["a", "b"], ["x\ny", "2"]]);
eq("csv: 空字段保留", parseDelimited("a,b\n,2", ","), [["a", "b"], ["", "2"]]);
eq("csv: 末尾逗号", parseDelimited("a,b,\n1,2,", ","), [["a", "b", ""], ["1", "2", ""]]);
eq("csv: 只有表头", parseDelimited("a,b", ","), [["a", "b"]]);
eq("json: 嵌套对象", parseJson('[{"a":{"b":1}}]').columns, ["a"]);
eq("json: 空数组", parseJson("[]").rows.length, 0);
eq("json: 非对象数组被跳过", parseJson("[1,2,3]").rows.length, 0);
eq("literal: 指数转数值", sqlLiteral("1e5", "float"), "100000");
eq("literal: 十六进制转数值", sqlLiteral("0x1f", "int"), "31");
eq("literal: 前后空格被 trim", sqlLiteral(" 5 ", "int"), "5");

// ---------- 连接失败状态 ----------
{
  const base = reducer(initialModel, {
    type: "addConn",
    conn: {
      id: "c1",
      profileId: "p1",
      name: "probe",
      driver: "clickhouse",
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
  const failed = reducer(base, {
    type: "events",
    connId: "c1",
    events: [{ type: "connectFailed", message: "无法连接到 127.0.0.1:18123" }],
  });
  eq("conn: 失败后状态为 error", failed.conns.c1.status, "error");
  eq("conn: 失败原因保留", failed.conns.c1.error, "无法连接到 127.0.0.1:18123");

  // 后端在 ConnectFailed 之后紧接着发 closed；不能把失败盖成“连接已关闭”。
  const closedAfterFail = reducer(failed, {
    type: "events",
    connId: "c1",
    events: [{ type: "closed" }],
  });
  eq("conn: closed 不覆盖失败状态", closedAfterFail.conns.c1.status, "error");
  eq("conn: closed 后失败原因仍在", closedAfterFail.conns.c1.error, "无法连接到 127.0.0.1:18123");

  // 正常关闭仍然显示“连接已关闭”。
  const closedNormally = reducer(base, {
    type: "events",
    connId: "c1",
    events: [{ type: "closed" }],
  });
  eq("conn: 正常关闭为 closed", closedNormally.conns.c1.status, "closed");

  // 空闲探活发现断线：先进入重连中，成功后回到 connected。
  const reconnecting = reducer(base, {
    type: "events",
    connId: "c1",
    events: [{ type: "reconnecting", attempt: 1, message: "连接被重置" }],
  });
  eq("conn: 重连中状态", reconnecting.conns.c1.status, "reconnecting");
  eq("conn: 重连中保留失败原因", reconnecting.conns.c1.error, "连接被重置");

  const reconnected = reducer(reconnecting, {
    type: "events",
    connId: "c1",
    events: [{ type: "reconnected", lostTransaction: false }],
  });
  eq("conn: 重连成功回到 connected", reconnected.conns.c1.status, "connected");
  eq("conn: 重连成功清掉失败原因", reconnected.conns.c1.error, undefined);

  // 断线时开着事务：改动已丢，事务标记必须一起清掉。
  const txLost = reducer(
    { ...reconnecting, conns: { c1: { ...reconnecting.conns.c1, tx: true } } },
    {
      type: "events",
      connId: "c1",
      events: [{ type: "reconnected", lostTransaction: true }],
    },
  );
  eq("conn: 重连后事务标记清掉", txLost.conns.c1.tx, false);

  // 重连放弃：状态落到 error，用户可以手动重连。
  const gaveUp = reducer(reconnecting, {
    type: "events",
    connId: "c1",
    events: [{ type: "reconnectFailed", message: "服务端未就绪" }],
  });
  eq("conn: 重连失败为 error", gaveUp.conns.c1.status, "error");
  eq("conn: 重连失败保留原因", gaveUp.conns.c1.error, "服务端未就绪");

  // 重连中若先收到 closed（会话被关掉），不能盖成“连接已关闭”以外的错误态。
  const closedWhileReconnecting = reducer(reconnecting, {
    type: "events",
    connId: "c1",
    events: [{ type: "closed" }],
  });
  eq(
    "conn: 重连中被关闭显示 closed",
    closedWhileReconnecting.conns.c1.status,
    "closed",
  );
}
eq(
  "error: 去掉驱动层重复前缀",
  connectionErrorText("连接错误: 无法连接到 127.0.0.1:18123"),
  "无法连接到 127.0.0.1:18123",
);
eq(
  "error: 去掉 ureq 英文前缀",
  connectionErrorText("Connection Failed: 由于目标计算机积极拒绝"),
  "由于目标计算机积极拒绝",
);

// ---------- 错误弹窗队列 ----------
{
  const a = connectionErrorEntry(
    "connect",
    "演示库 (测试)",
    "初始化 SQL 第 1 条执行失败",
  );
  eq("errq: 单条连接失败的标题带连接名", errorDialogTitle(a), "无法连接「演示库 (测试)」");
  eq("errq: 单条时正文只有报错本身", a.message, "初始化 SQL 第 1 条执行失败");
  eq(
    "errq: 没有原因时正文不空",
    connectionErrorEntry("connect", "x", "  ").message,
    "未知错误",
  );

  // 断网时几条连接先后报错：并进同一个弹窗，每条连接各占一段。
  const b = connectionErrorEntry("connect", "演示库 (生产)", "连接被拒绝");
  const merged = appendError([a], b);
  eq("errq: 同类连接失败合并成一个弹窗", merged.length, 1);
  eq("errq: 合并后的标题报数量", errorDialogTitle(merged[0]), "无法连接 2 个连接");
  eq(
    "errq: 合并后每条连接各占一段",
    merged[0].message,
    "「演示库 (测试)」\n初始化 SQL 第 1 条执行失败\n\n「演示库 (生产)」\n连接被拒绝",
  );
  eq("errq: 合并不改动原条目", errorDialogTitle(a), "无法连接「演示库 (测试)」");
  const three = appendError(
    merged,
    connectionErrorEntry("connect", "演示库 (ER)", "超时"),
  );
  eq("errq: 第三条继续并入", errorDialogTitle(three[0]), "无法连接 3 个连接");
  eq("errq: 并入后已有的段落不变", three[0].message.startsWith(merged[0].message), true);

  const r = connectionErrorEntry("reconnect", "演示库 (测试)", "服务端未就绪");
  eq(
    "errq: 重连失败的标题说明连接已断",
    errorDialogTitle(r),
    "「演示库 (测试)」已断开，重连失败",
  );
  eq(
    "errq: 合并后的重连标题",
    errorDialogTitle(
      appendError(
        [r],
        connectionErrorEntry("reconnect", "演示库 (生产)", "服务端未就绪"),
      )[0],
    ),
    "2 个连接已断开，重连失败",
  );

  const mixed = appendError(appendError([a], r), b);
  eq("errq: 连接失败与重连失败不合并", mixed.length, 2);
  eq(
    "errq: 合并会越过不同类的条目",
    mixed.map(errorDialogTitle),
    ["无法连接 2 个连接", "「演示库 (测试)」已断开，重连失败"],
  );

  const operation = (message: string): ErrorEntry => ({
    kind: "operation",
    title: "操作失败",
    message,
  });
  const queued = appendError(
    appendError([operation("语法错误")], a),
    operation("主键冲突"),
  );
  eq(
    "errq: 操作失败逐个排队、不合并",
    queued.map((item) => item.message),
    ["语法错误", "初始化 SQL 第 1 条执行失败", "主键冲突"],
  );
  eq("errq: 操作失败的标题原样保留", errorDialogTitle(queued[0]), "操作失败");
}

// ---------- 常规页：按驱动的字段与「验证」 ----------
const redisForm: ConnectionForm = {
  authOptions: [
    { value: "none", label: "None", needsUser: false, needsPassword: false },
    { value: "password", label: "密码", needsUser: false, needsPassword: true },
    { value: "acl", label: "用户名 + 密码", needsUser: true, needsPassword: true },
  ],
  defaultAuth: "none",
  fields: [
    { key: "host", label: "主机", placeholder: "localhost", required: true },
    { key: "port", label: "端口", placeholder: "", required: true },
    { key: "user", label: "用户名", placeholder: "default", required: true },
    { key: "password", label: "密码", placeholder: "", required: false },
  ],
  defaultDatabase: "",
  note: "",
};
const keysOf = (form: ConnectionForm, auth: string) =>
  visibleFields(form, auth).map((field) => field.key);

eq("connForm: 未选验证时按默认项（None）", activeAuth(redisForm, "")?.value, "none");
eq("connForm: 未知验证回退到默认项", activeAuth(redisForm, "bogus")?.value, "none");
eq("connForm: None 时不显示用户名密码", keysOf(redisForm, "none"), ["host", "port"]);
eq(
  "connForm: 密码认证只显示密码",
  keysOf(redisForm, "password"),
  ["host", "port", "password"],
);
eq(
  "connForm: ACL 显示用户名密码",
  keysOf(redisForm, "acl"),
  ["host", "port", "user", "password"],
);

const pgForm: ConnectionForm = {
  authOptions: [],
  defaultAuth: "",
  fields: [
    { key: "host", label: "主机", placeholder: "localhost", required: true },
    { key: "port", label: "端口", placeholder: "", required: true },
    { key: "database", label: "初始数据库", placeholder: "postgres", required: false },
    { key: "user", label: "用户名", placeholder: "postgres", required: true },
    { key: "password", label: "密码", placeholder: "", required: false },
  ],
  defaultDatabase: "postgres",
  note: "",
};
eq(
  "connForm: PG 常规页含初始数据库且顺序稳定",
  keysOf(pgForm, ""),
  ["host", "port", "database", "user", "password"],
);
eq(
  "connForm: 必填缺失时报字段名",
  firstMissing(pgForm, "", {
    host: "localhost",
    port: "5432",
    database: "",
    user: "",
    password: "",
  }),
  "请先填写用户名",
);
eq(
  "connForm: 必填齐全时通过",
  firstMissing(pgForm, "", {
    host: "localhost",
    port: "5432",
    database: "",
    user: "postgres",
    password: "",
  }),
  null,
);
eq(
  "connForm: 端口为 0 视为未填",
  firstMissing(pgForm, "", {
    host: "localhost",
    port: "0",
    database: "",
    user: "postgres",
    password: "",
  }),
  "请先填写端口",
);

const aclForm: ConnectionForm = {
  authOptions: [
    { value: "none", label: "None", needsUser: false, needsPassword: false },
    { value: "acl", label: "用户名 + 密码", needsUser: true, needsPassword: true },
  ],
  defaultAuth: "none",
  fields: [
    { key: "host", label: "主机", placeholder: "localhost", required: true },
    { key: "user", label: "用户名", placeholder: "root", required: true },
    { key: "password", label: "密码", placeholder: "", required: false },
  ],
  defaultDatabase: "",
  note: "",
};
eq(
  "connForm: None 时不因用户名为空而拦截",
  firstMissing(aclForm, "none", { host: "localhost", user: "", password: "" }),
  null,
);
eq(
  "connForm: 选 ACL 后用户名变必填",
  firstMissing(aclForm, "acl", { host: "localhost", user: "", password: "" }),
  "请先填写用户名",
);

// ---------- HTTP 隧道：脚本选择与地址校验 ----------
eq("httpTunnel: MySQL 用 ntunnel_mysql.php", httpTunnelScript("mysql"), "ntunnel_mysql.php");
eq("httpTunnel: PostgreSQL 用 ntunnel_pgsql.php", httpTunnelScript("postgres"), "ntunnel_pgsql.php");
eq("httpTunnel: SQLite 用 ntunnel_sqlite.php", httpTunnelScript("sqlite"), "ntunnel_sqlite.php");
// 只有这三份脚本，其余驱动没有可部署的服务端。
eq("httpTunnel: ClickHouse 不支持", httpTunnelScript("clickhouse"), null);
eq("httpTunnel: Redis 不支持", httpTunnelScript("redis"), null);
eq("httpTunnel: MongoDB 不支持", httpTunnelScript("mongodb"), null);

eq(
  "httpTunnel: 不支持的驱动先报驱动",
  httpTunnelError("redis", "https://example.com/ntunnel_mysql.php"),
  "当前驱动不支持 HTTP 隧道",
);
eq("httpTunnel: 空地址要拦", httpTunnelError("mysql", "  "), "请先填写 HTTP 隧道地址");
eq(
  "httpTunnel: 非 http(s) 协议要拦",
  httpTunnelError("mysql", "ftp://example.com/x.php"),
  "HTTP 隧道地址必须以 http:// 或 https:// 开头",
);
eq("httpTunnel: https 地址通过", httpTunnelError("mysql", "https://example.com/ntunnel_mysql.php"), null);
eq("httpTunnel: 大小写不敏感", httpTunnelError("mysql", "HTTPS://example.com/x.php"), null);

// ---------- 查询语言：同一个标签页在不同数据库里是不同语言 ----------
eq("queryLanguage: MySQL 是 SQL", queryLanguageOf("mysql").language, "sql");
eq("queryLanguage: PostgreSQL 是 SQL", queryLanguageOf("postgres").language, "sql");
eq("queryLanguage: ClickHouse 是 SQL", queryLanguageOf("clickhouse").language, "sql");
eq("queryLanguage: Redis 是命令式", queryLanguageOf("redis").language, "redis");
eq("queryLanguage: MongoDB 是命令式", queryLanguageOf("mongodb").language, "mongo");
eq("queryLanguage: Redis 运行按钮文案", queryLanguageOf("redis").runLabel, "运行命令");
eq("queryLanguage: Mongo 运行按钮文案", queryLanguageOf("mongodb").runLabel, "运行命令");
eq("queryLanguage: SQL 可格式化", queryLanguageOf("mysql").supportsFormat, true);
eq("queryLanguage: Redis 不可格式化", queryLanguageOf("redis").supportsFormat, false);
eq("queryLanguage: Redis 不可执行计划", queryLanguageOf("redis").supportsExplain, false);
eq("queryLanguage: Mongo 不可用事务", queryLanguageOf("mongodb").supportsTransaction, false);
eq("queryLanguage: Mongo 不可用大纲", queryLanguageOf("mongodb").supportsOutline, false);
// 空结果提示按语言区分，这正是「不同数据库不同提示内容」的落点。
eq(
  "queryLanguage: Redis 空结果提示",
  queryLanguageOf("redis").emptyHint,
  "运行 Redis 命令后在这里查看结果",
);
eq(
  "queryLanguage: Mongo 空结果提示",
  queryLanguageOf("mongodb").emptyHint,
  "运行 MongoDB 命令后在这里查看结果",
);
eq("isSqlDriver: Redis 不是 SQL", isSqlDriver("redis"), false);
eq("isSqlDriver: MySQL 是 SQL", isSqlDriver("mysql"), true);

// 提示条目：取命令名与分组（对应 libcc.dll 里「语法 + 说明」的成对记录）。
eq("hints: Redis 有命令提示", hintsFor("redis").length > 0, true);
eq("hints: Mongo 有操作符提示", hintsFor("mongodb").length > 0, true);
eq("hints: SQL 驱动没有命令提示", hintsFor("mysql").length, 0);
eq("hints: ZADD 的语法", commandName({ syntax: "ZADD key score member", description: "" }), "ZADD");
eq(
  "hints: ZRANGE 取首词",
  commandName({ syntax: "ZRANGE key start stop [WITHSCORES]", description: "" }),
  "ZRANGE",
);
eq(
  "hints: Mongo JSON 骨架取引号里的命令名",
  commandName({ syntax: '{"find": "collection", "filter": {...}}', description: "" }),
  "find",
);
eq(
  "hints: Redis 命令不重复",
  new Set(REDIS_COMMANDS.map(commandName)).size,
  REDIS_COMMANDS.length,
);
eq("hints: 行内 token 不算首词", currentCommandToken("HSET user:1 name"), "");
eq("hints: 行首 token", currentCommandToken("HSE"), "HSE");

// ---------- 查询标签页的库上下文 ----------
const makeConn = (driver: string, extra: Record<string, unknown> = {}) =>
  ({
    id: "c1",
    profileId: "p1",
    name: "本地测试",
    driver,
    status: "connected",
    namespaces: ["public", "sales"],
    tables: {},
    columns: {},
    catalog: {},
    loading: {},
    expanded: {},
    expandedCats: {},
    expandedTables: {},
    tx: false,
    pending: [],
    ...extra,
  }) as unknown as Conn;
const makeTab = (extra: Record<string, unknown> = {}) =>
  ({
    id: 1,
    kind: "query",
    title: "查询 1",
    connId: "c1",
    sql: "",
    running: false,
    results: [],
    activeResult: 0,
    page: 1,
    pageSize: 1000,
    ...extra,
  }) as unknown as Tab;

const mysqlConn = makeConn("mysql", { namespaces: ["shop", "crm"], currentDatabase: "shop" });
eq("queryTab: MySQL 跟随当前库", defaultNamespaceOf(mysqlConn, ""), "shop");
eq("queryTab: MySQL 初始库兜底", defaultNamespaceOf(makeConn("mysql"), "seed"), "seed");
eq("queryTab: PG 默认 public", defaultNamespaceOf(makeConn("postgres"), "postgres"), "public");
eq("queryTab: SQLite 默认 main", defaultNamespaceOf(makeConn("sqlite"), ""), "main");
eq("queryTab: Redis 默认 DB 0", defaultNamespaceOf(makeConn("redis"), ""), "0");

// 标签页钉住的库优先于连接当前库——这是多窗口互不干扰的关键。
const pinnedTab = makeTab({ queryNamespace: "crm" });
eq("queryTab: 标签页钉住的库生效", tabNamespace(mysqlConn, pinnedTab, ""), "crm");
eq("queryTab: 未钉住时跟随连接", tabNamespace(mysqlConn, makeTab(), ""), "shop");
eq(
  "queryTab: 钉住不同库的两个窗口互不影响",
  [
    tabNamespace(mysqlConn, makeTab({ queryNamespace: "crm" }), ""),
    tabNamespace(mysqlConn, makeTab({ queryNamespace: "shop" }), ""),
  ],
  ["crm", "shop"],
);
// 侧边栏切库后，未钉住的标签页跟随变化，钉住的不动。
const switchedConn = { ...mysqlConn, currentDatabase: "crm" } as Conn;
eq("queryTab: 切库后未钉住的跟随", tabNamespace(switchedConn, makeTab(), ""), "crm");
eq(
  "queryTab: 切库后钉住的不动",
  tabNamespace(switchedConn, makeTab({ queryNamespace: "shop" }), ""),
  "shop",
);

// 标题带库名，多个窗口才分得清。
eq("queryTab: 标题带库名", queryTabTitle("查询 1", mysqlConn, "shop"), "查询 1 · shop");
eq("queryTab: 无库时不加后缀", queryTabTitle("查询 1", mysqlConn, null), "查询 1");
eq("queryTab: 去掉库后缀取基础标题", baseQueryTitle("查询 1 · shop"), "查询 1");
eq("queryTab: 无后缀原样返回", baseQueryTitle("查询 1"), "查询 1");
eq("queryTab: 悬停上下文", queryTabContext(mysqlConn, "shop"), "本地测试 / mysql / shop");
// Redis 的库是 DB 编号，标题要写成「DB 0」而不是裸数字。
const redisConn = makeConn("redis", { namespaces: ["0", "1"], currentDatabase: "0" });
eq("queryTab: Redis 标题带 DB 前缀", queryTabTitle("查询 1", redisConn, "0"), "查询 1 · DB 0");
eq("queryTab: Redis 悬停上下文带 DB 前缀", queryTabContext(redisConn, "0"), "本地测试 / redis / DB 0");

// 可切换的库列表按驱动取不同字段。
eq(
  "queryTab: MySQL 切库列表来自 namespaces",
  switchableNamespaces(mysqlConn),
  ["shop", "crm"],
);
eq(
  "queryTab: PG 切库列表来自 schema",
  switchableNamespaces(
    makeConn("postgres", { namespaces: ["public", "sales"], databases: ["postgres"] }),
  ),
  ["public", "sales"],
);

// 需要切库时返回目标库，不需要时返回 null。
eq(
  "queryTab: 同库不切换",
  namespaceToSwitch(mysqlConn, makeTab({ queryNamespace: "shop" }), ""),
  null,
);
eq(
  "queryTab: 异库要切换",
  namespaceToSwitch(mysqlConn, makeTab({ queryNamespace: "crm" }), ""),
  "crm",
);
eq(
  "queryTab: 表数据页不参与切库",
  namespaceToSwitch(mysqlConn, makeTab({ kind: "table", queryNamespace: "crm" }), ""),
  null,
);

// ---------- 新建查询的默认库 ----------
// 缺陷：新建查询时下拉显示列表第一项，实际却没钉库。
// 期望：左侧点过的库 > 连接默认库 > null（下拉显示「默认」），
// 且下拉选项永远包含当前生效值。
const crmConn = makeConn("mysql", {
  namespaces: ["information_schema", "crm", "shop"],
  currentDatabase: "shop",
});
eq(
  "default: 优先用左侧最近点过的库",
  defaultQueryNamespace(
    makeConn("mysql", {
      namespaces: ["information_schema", "crm", "shop"],
      activeNamespace: "crm",
    }),
    "",
  ),
  "crm",
);
eq(
  "default: 没有最近操作时用连接当前库",
  defaultQueryNamespace(crmConn, ""),
  "shop",
);
eq(
  "default: 连接当前库为空时不留空钉库",
  defaultQueryNamespace(
    makeConn("mysql", { namespaces: ["information_schema", "crm"] }),
    "",
  ),
  null,
);
eq(
  "default: 记住的库不存在时退回默认",
  defaultQueryNamespace(
    makeConn("mysql", { namespaces: ["crm"], activeNamespace: "已删除的库" }),
    "",
  ),
  null,
);
eq(
  "default: 左侧点「默认」表示跟随连接",
  defaultQueryNamespace(
    makeConn("mysql", { namespaces: ["crm"], activeNamespace: "" }),
    "",
  ),
  null,
);
eq(
  "default: PG 用 public 而不是库名",
  defaultQueryNamespace(makeConn("postgres", { namespaces: ["public", "sales"] }), "postgres"),
  "public",
);

// 下拉选项必须包含当前生效值，否则 <select> 会静默显示第一项。
eq(
  "options: 含全部可切换库",
  queryNamespaceOptions(crmConn, "crm"),
  ["information_schema", "crm", "shop"],
);
eq(
  "options: 当前值不在列表时补到最前",
  queryNamespaceOptions(crmConn, "detached"),
  ["detached", "information_schema", "crm", "shop"],
);
eq(
  "options: 未钉库时有「默认」项",
  queryNamespaceOptions(crmConn, null),
  ["", "information_schema", "crm", "shop"],
);
eq(
  "options: 未钉库的文案写明跟随哪个库",
  queryNamespaceOptionLabel(crmConn, "", ""),
  "默认（shop）",
);
eq(
  "options: 普通库名不加前缀",
  queryNamespaceOptionLabel(crmConn, "crm", ""),
  "crm",
);
eq("options: Redis 标签是 DB", namespaceKindLabel(redisConn), "DB");
eq("options: PG 标签是模式", namespaceKindLabel(makeConn("postgres")), "模式");

// 选中库节点会记成「最近操作的库」，新建查询就落在它上面。
const selected = reducer(
  { ...initialModel, conns: { c1: mysqlConn } },
  { type: "selectNamespace", connId: "c1", namespace: "crm" },
);
eq("state: 选中库写入 activeNamespace", selected.conns.c1.activeNamespace, "crm");
eq(
  "state: 同值重复选中不换对象",
  reducer(selected, { type: "selectNamespace", connId: "c1", namespace: "crm" }) ===
    selected,
  true,
);

// ---------- 结果区只展示有输出的语句 ----------
const resultOf = (columns: string[], rows: number, affected: number | null) =>
  ({
    columns: columns.map((name) => ({ name, typeName: null })),
    rows: Array.from({ length: rows }, () => columns.map(() => null)),
    affectedRows: affected,
    truncated: false,
    elapsedMs: 1,
  }) as unknown as ResultSet;

eq("result: 有列即结果集", isResultSet(resultOf(["id"], 1, null)), true);
eq("result: 无列的 DML 不算结果集", isResultSet(resultOf([], 0, 3)), false);

{
  // 一次执行三条语句：UPDATE（无输出）、SELECT（有输出）、INSERT（无输出）。
  const withQueryTab = {
    ...initialModel,
    conns: { c1: { ...mysqlConn, pending: [1] } },
    tabs: [makeTab({ id: 1 })],
    activeTab: 1,
  };
  const afterUpdate = reducer(withQueryTab, {
    type: "events",
    connId: "c1",
    events: [{ type: "result", index: 0, total: 3, result: resultOf([], 0, 2), resultId: 1 }],
  });
  eq("result: 无输出语句不占结果位", afterUpdate.tabs[0].results.length, 0);

  const afterSelect = reducer(afterUpdate, {
    type: "events",
    connId: "c1",
    events: [{ type: "result", index: 1, total: 3, result: resultOf(["id"], 4, null), resultId: 2 }],
  });
  eq("result: 有输出语句进结果区", afterSelect.tabs[0].results.length, 1);
  eq("result: 选中该结果", afterSelect.tabs[0].activeResult, 0);
  eq("result: 带上后端的结果编号（回取完整单元格用）", afterSelect.tabs[0].results[0].resultId, 2);

  const afterInsert = reducer(afterSelect, {
    type: "events",
    connId: "c1",
    events: [{ type: "result", index: 2, total: 3, result: resultOf([], 0, 1), resultId: 3 }],
  });
  eq("result: 后续无输出语句仍不占位", afterInsert.tabs[0].results.length, 1);
  eq("result: 选中项不变", afterInsert.tabs[0].activeResult, 0);
}

{
  // 两条 SELECT 连续到达：编号要连续，不能留空洞。
  const withQueryTab = {
    ...initialModel,
    conns: { c1: { ...mysqlConn, pending: [1] } },
    tabs: [makeTab({ id: 1 })],
    activeTab: 1,
  };
  const two = reducer(withQueryTab, {
    type: "events",
    connId: "c1",
    events: [
      { type: "result", index: 0, total: 3, result: resultOf([], 0, 0), resultId: 4 },
      { type: "result", index: 1, total: 3, result: resultOf(["a"], 2, null), resultId: 5 },
      { type: "result", index: 2, total: 3, result: resultOf(["b"], 3, null), resultId: 6 },
    ],
  });
  eq("result: 两条结果紧邻排列", two.tabs[0].results.length, 2);
  eq("result: 停在最后一条", two.tabs[0].activeResult, 1);
}

// ---------- 表数据页：数据先到先显示 ----------
{
  // 后端先取这一页、再数总数。数据一到就得能渲染，不能等 COUNT(*)。
  const withTableTab = {
    ...initialModel,
    conns: { c1: { ...mysqlConn, pending: [1] } },
    tabs: [makeTab({ kind: "table", table: "token_usage" })],
    activeTab: 1,
  };
  const afterPage = reducer(withTableTab, {
    type: "events",
    connId: "c1",
    events: [
      { type: "result", index: 0, total: 2, result: resultOf(["id"], 3, null), resultId: 7 },
    ],
  });
  eq("表数据页: 取页结果落在结果位 0", afterPage.tabs[0].results[0]?.rows.length, 3);
  eq("表数据页: 取页结果即为当前结果", afterPage.tabs[0].activeResult, 0);

  const afterCount = reducer(afterPage, {
    type: "events",
    connId: "c1",
    events: [
      { type: "result", index: 1, total: 2, result: resultOf(["count"], 1, null), resultId: 8 },
    ],
  });
  eq("表数据页: 总数后到不覆盖数据", afterCount.tabs[0].results[0]?.rows.length, 3);
}

// ---------- 批量删除：一次确认 N 个 ----------
const single = dropConfirmMessage(["users"]);
eq("drop: 单表标题", single.title, "删除表");
eq("drop: 单表文案含表名", single.message.includes("users"), true);
eq("drop: 单表不提数量", single.message.includes("个对象"), false);

const many = dropConfirmMessage(["a", "b", "c"]);
eq("drop: 多表标题带数量", many.title, "删除 3 个对象");
eq(
  "drop: 多表文案列出全部表名",
  ["a", "b", "c"].every((name) => many.message.includes(name)),
  true,
);
eq(
  "drop: 多表只提示一次不可撤销",
  (many.message.match(/无法撤销/g) ?? []).length,
  1,
);



// ---------- 对象树右键能力由驱动声明 ----------
const capsDriver = (name: string, caps: Record<string, boolean>) =>
  ({ name, capabilities: caps }) as never;

const alterDriver = (name: string, alter: Record<string, unknown>) =>
  ({ name, alter }) as never;

const capsList = [
  capsDriver("mysql", {
    createNamespace: true, dropNamespace: true, renameNamespace: true,
    dropTable: true, renameTable: true, duplicateTable: true, dumpSql: true, runSqlFile: true,
    hasTables: true, listsNamespaces: true,
  }),
  capsDriver("sqlite", {
    createNamespace: false, dropNamespace: true, renameNamespace: false,
    dropTable: true, renameTable: true, duplicateTable: true, dumpSql: true, runSqlFile: true,
    hasTables: true, listsNamespaces: true,
  }),
  capsDriver("redis", {
    createNamespace: false, dropNamespace: false, renameNamespace: false,
    dropTable: false, renameTable: false, duplicateTable: false, dumpSql: false, runSqlFile: false,
    hasTables: false, listsNamespaces: true,
  }),
];

eq("capabilities: MySQL 能建库", capabilitiesOf(capsList, "mysql").createNamespace, true);
eq("capabilities: MySQL 能导出 SQL", capabilitiesOf(capsList, "mysql").dumpSql, true);
eq("capabilities: MySQL 能复制表", capabilitiesOf(capsList, "mysql").duplicateTable, true);
eq("capabilities: SQLite 能复制表", capabilitiesOf(capsList, "sqlite").duplicateTable, true);
eq("capabilities: Redis 不能复制表", capabilitiesOf(capsList, "redis").duplicateTable, false);
eq("capabilities: SQLite 不能建库", capabilitiesOf(capsList, "sqlite").createNamespace, false);
eq("capabilities: SQLite 能删表", capabilitiesOf(capsList, "sqlite").dropTable, true);
eq("capabilities: Redis 没有表", capabilitiesOf(capsList, "redis").hasTables, false);
eq("capabilities: Redis 不能导出 SQL", capabilitiesOf(capsList, "redis").dumpSql, false);
eq("capabilities: Redis 不能建库", capabilitiesOf(capsList, "redis").createNamespace, false);
// 未知驱动一律按「什么都不支持」处理，避免误放行破坏性操作。
eq("capabilities: 未知驱动不能删库", capabilitiesOf(capsList, "nope").dropNamespace, false);

// ---------- 表设计器能力按驱动裁剪 ----------
const alterList = [
  alterDriver("mysql", {
    supported: true, addColumn: true, modifyColumn: true, dropColumn: true,
    modifyPrimaryKey: true, renameColumn: true, columnComment: true,
    typeHints: ["int", "varchar(255)"],
  }),
  alterDriver("sqlite", {
    supported: true, addColumn: true, modifyColumn: true, dropColumn: true,
    modifyPrimaryKey: true, renameColumn: true, columnComment: false,
    typeHints: ["INTEGER", "TEXT"],
  }),
  alterDriver("redis", {
    supported: false, addColumn: false, modifyColumn: false, dropColumn: false,
    modifyPrimaryKey: false, renameColumn: false, columnComment: false,
    typeHints: [],
  }),
];

eq("alter: MySQL 支持设计器", alterCapabilitiesOf(alterList, "mysql").supported, true);
eq("alter: MySQL 能改列", alterCapabilitiesOf(alterList, "mysql").modifyColumn, true);
eq("alter: MySQL 能改主键", alterCapabilitiesOf(alterList, "mysql").modifyPrimaryKey, true);
eq("alter: SQLite 能加列", alterCapabilitiesOf(alterList, "sqlite").addColumn, true);
// SQLite 的改列/改主键走重建表，设计器应允许编辑。
eq("alter: SQLite 能改列（重建表）", alterCapabilitiesOf(alterList, "sqlite").modifyColumn, true);
eq("alter: SQLite 能改主键（重建表）", alterCapabilitiesOf(alterList, "sqlite").modifyPrimaryKey, true);
eq("alter: SQLite 无列注释", alterCapabilitiesOf(alterList, "sqlite").columnComment, false);
eq("alter: Redis 不支持设计器", alterCapabilitiesOf(alterList, "redis").supported, false);
eq("alter: 未知驱动不支持", alterCapabilitiesOf(alterList, "nope").supported, false);
eq(
  "alter: 类型候选按方言给",
  alterCapabilitiesOf(alterList, "sqlite").typeHints[0],
  "INTEGER",
);

// ---- 运行 SQL 文件：进度与结束文案 ----

const progressBase: ScriptProgressState = {
  connId: "c1",
  path: "D:/dump.sql",
  source: "本地 / shop",
  statementsDone: 0,
  bytesDone: 0,
  bytesTotal: 1000,
  line: 1,
  failed: 0,
  cancelling: false,
  startedAt: 0,
  failures: [],
};

eq("script: 空进度为 0%", scriptPercent(progressBase), 0);
eq("script: 半程进度 50%", scriptPercent({ ...progressBase, bytesDone: 500 }), 50);
eq(
  "script: 进度不因总量未知而除零",
  scriptPercent({ ...progressBase, bytesTotal: 0, bytesDone: 10 }),
  0,
);
eq(
  "script: 超额字节封顶 100%",
  scriptPercent({ ...progressBase, bytesDone: 2000 }),
  100,
);

// 收尾事件可能因节流丢掉，弹窗不能停在 99%。
eq(
  "script: 成功结束后显示 100%",
  displayedScriptPercent({ ...progressBase, bytesDone: 999 }, { ok: true }),
  100,
);
eq(
  "script: 运行中按真实进度显示",
  displayedScriptPercent({ ...progressBase, bytesDone: 999 }, null),
  99,
);
eq(
  "script: 取消后不谎报 100%",
  displayedScriptPercent(
    { ...progressBase, bytesDone: 400, cancelling: true },
    { ok: true },
  ),
  40,
);
eq(
  "script: 失败后保留真实进度",
  displayedScriptPercent({ ...progressBase, bytesDone: 250 }, { ok: false }),
  25,
);
eq("script: 字节格式化 KB", formatBytes(2048), "2.0 KB");
eq("script: 字节格式化 0", formatBytes(0), "0 B");
eq("script: 字节格式化 MB", formatBytes(5 * 1024 * 1024), "5.0 MB");

eq(
  "script: 成功文案含语句数",
  scriptDoneMessage(
    { statements: 120, affected: 0, failed: 0, elapsedMs: 3000, cancelled: false },
    [],
  ).message.startsWith("已执行 120 条语句"),
  true,
);
eq(
  "script: 成功算 ok",
  scriptDoneMessage(
    { statements: 1, affected: 0, failed: 0, elapsedMs: 0, cancelled: false },
    [],
  ).ok,
  true,
);
eq(
  "script: 取消不算失败",
  scriptDoneMessage(
    { statements: 40, affected: 0, failed: 0, elapsedMs: 1000, cancelled: true },
    [],
  ).ok,
  true,
);
eq(
  "script: 取消文案带已执行数",
  scriptDoneMessage(
    { statements: 40, affected: 0, failed: 0, elapsedMs: 1000, cancelled: true },
    [],
  ).message.startsWith("已取消，执行了 40 条语句"),
  true,
);
eq(
  "script: 有失败则 ok 为 false",
  scriptDoneMessage(
    { statements: 10, affected: 0, failed: 2, elapsedMs: 0, cancelled: false },
    ["Duplicate entry"],
  ).ok,
  false,
);
eq(
  "script: 失败文案带首个错误",
  scriptDoneMessage(
    { statements: 10, affected: 0, failed: 2, elapsedMs: 0, cancelled: false },
    ["Duplicate entry"],
  ).message.includes("首个错误：Duplicate entry"),
  true,
);
eq(
  "script: 摘要含失败数",
  scriptSummary({ ...progressBase, statementsDone: 8, failed: 2 }),
  "8 条语句 · 1000 B · 2 条失败",
);

// ---------- 导出预计时间 ----------
{
  /** 10 张表，每 2 秒完成一张；到 t=10s 时完成 5 张。 */
  const samples: EtaSample[] = [];
  for (let index = 0; index <= 5; index += 1) {
    recordSample(samples, index * 2000, index);
  }
  eq("eta: 半程时剩余时间约等于已用时间", Math.round((estimateRemaining(samples, 10, 10_000) ?? -1) / 1000), 10);
  eq("eta: 导完返回 0", estimateRemaining(samples, 5, 10_000), 0);
  eq("eta: 总数未知时不估", estimateRemaining(samples, 0, 10_000), null);
  eq("eta: 只有起点时不估", estimateRemaining([{ at: 0, done: 0 }], 10, 1000), null);
  // 采样之后时间继续走，剩余时间要跟着倒数。
  eq("eta: 收到采样后 4 秒，剩余少 4 秒", Math.round((estimateRemaining(samples, 10, 14_000) ?? -1) / 1000), 6);
  // 停留太久（超窗口且没新采样）也不能算出负数。
  eq("eta: 超时也不会给出负值", (estimateRemaining(samples, 10, 60_000) ?? -1) >= 0, true);
}

{
  // 同一对象内的行推进不该采样：完成率没变。
  const samples: EtaSample[] = [];
  recordSample(samples, 0, 0);
  recordSample(samples, 1000, 0);
  recordSample(samples, 2000, 0);
  eq("eta: 完成数没变不重复采样", samples.length, 1);
}

{
  // 窗口只取最近 30 秒：前面很慢、后面很快时，估算要跟上近况。
  const samples: EtaSample[] = [];
  recordSample(samples, 0, 0);
  recordSample(samples, 45_000, 2); // 前 45 秒只导完 2 张
  for (let index = 3; index <= 13; index += 1) {
    recordSample(samples, 45_000 + (index - 2) * 2_500, index); // 之后每 2.5 秒一张
  }
  // 窗口内：t=45s 完成 2 张 → t=72.5s 完成 13 张，约 0.4 张/秒；
  // 还剩 10 张 → 约 25 秒。按全程平均会算成 56 秒，那是错的。
  const remaining = estimateRemaining(samples, 23, 72_500) ?? -1;
  eq("eta: 大表拖慢后用近期速率", Math.round(remaining / 1000), 25);
}

eq("eta: 秒级文案", formatDuration(45_000), "45 秒");
eq("eta: 分钟文案", formatDuration(65_000), "1 分 5 秒");
eq("eta: 整分不带秒", formatDuration(120_000), "2 分");
eq("eta: 小时文案", formatDuration(3_600_000 + 20 * 60_000), "1 小时 20 分");
eq("eta: 不足 1 秒按 1 秒", formatDuration(200), "1 秒");
eq(
  "eta: 未知时显示估算中",
  progressEtaLabel(12_000, null),
  "已用 12 秒 · 剩余时间估算中…",
);
eq(
  "eta: 已知时显示剩余",
  progressEtaLabel(12_000, 65_000),
  "已用 12 秒 · 预计剩余 1 分 5 秒",
);
eq(
  "eta: 超时不说「即将完成」",
  progressEtaLabel(12_000, 0),
  "已用 12 秒 · 剩余对象较大，仍在处理…",
);

// ---------- 导出范围 ----------
eq("dump: 仅结构不导数据", dumpInputFor("shop", "schema").includeData, false);
eq("dump: 结构及数据要导数据", dumpInputFor("shop", "all").includeData, true);
eq("dump: 两档都导结构", dumpInputFor("shop", "schema").includeStructure, true);
eq("dump: 两档都带 DROP", dumpInputFor("shop", "schema").addDrop, true);
eq("dump: 默认不带库名", dumpInputFor("shop", "all").qualifyTables, false);
eq("dump: 保留目标库", dumpInputFor("shop", "schema").namespace, "shop");

// ---------- AI 助手 ----------
eq("ai: 生成需要描述", validateRequest("generate", "", ""), "请描述要生成什么");
eq("ai: 生成可以带上下文 SQL", validateRequest("generate", "SELECT 1", "统计"), null);
eq("ai: 解释要求有 SQL", validateRequest("explain", "  ", ""), "编辑器里没有 SQL");
eq(
  "ai: 修复要求有报错",
  validateRequest("fix", "SELECT 1", ""),
  "没有可用的报错信息：请先执行一次以拿到错误，或手动填写",
);
eq("ai: 修复带报错可通过", validateRequest("fix", "SELECT 1", "Unknown column"), null);
eq(
  "ai: 插入文本带来源注释",
  sqlForInsert({ explanation: "", sql: "SELECT 1", allSql: "SELECT 1" }, "统计订单"),
  "-- AI: 统计订单\nSELECT 1",
);
eq(
  "ai: 没有问题时只插 SQL",
  sqlForInsert({ explanation: "", sql: "SELECT 1", allSql: "SELECT 1" }, "   "),
  "SELECT 1",
);
eq(
  "ai: 选表时只带选中的",
  tablesForRequest(
    [
      { name: "a", kind: "table", columns: [] },
      { name: "b", kind: "view", columns: [] },
    ],
    new Set(["b"]),
  ).map((table) => table.name),
  ["b"],
);
eq(
  "ai: 不选表时全带",
  tablesForRequest([{ name: "a", kind: "table", columns: [] }], new Set()).length,
  1,
);
// 表清单只带名字、类型和注释：列由模型用工具按需查。
eq(
  "ai: 表清单不带列",
  JSON.stringify(
    tablesForRequest(
      [{ name: "a", kind: "table", comment: "订单", columns: [{ name: "id", typeName: "int" }] }],
      new Set(),
    )[0],
  ),
  JSON.stringify({ name: "a", kind: "table", comment: "订单" }),
);
eq(
  "ai: 工具标题",
  [
    toolTitle("run_query", JSON.stringify({ sql: "SELECT id\nFROM orders" })),
    toolTitle("describe_table", JSON.stringify({ table: "orders" })),
    toolTitle("describe_table", "不是 JSON"),
  ],
  ["SELECT id", "orders", ""],
);
eq(
  "ai: 工具详情显示完整 SQL",
  toolDetail("run_query", JSON.stringify({ sql: "SELECT id\nFROM orders" })),
  "SELECT id\nFROM orders",
);
eq("ai: 列表工具没有详情", toolDetail("list_tables", "{}"), "");

// ---------- Markdown ----------
eq("md: 空文本没有块", parseMarkdown("").length, 0);
eq(
  "md: 代码块与语言标记",
  parseMarkdown("说明\n```sql\nSELECT 1;\n```\n")[1],
  { type: "code", lang: "sql", text: "SELECT 1;" },
);
eq(
  "md: 没闭合的代码块照样识别",
  parseMarkdown("```sql\nSELECT 1")[0],
  { type: "code", lang: "sql", text: "SELECT 1" },
);
eq(
  "md: 标题层级",
  parseMarkdown("## 二级\n# 一级").map((block) => (block as { level?: number }).level),
  [2, 1],
);
eq(
  "md: 无序列表",
  parseMarkdown("- 一\n* 二\n+ 三")[0],
  { type: "list", ordered: false, start: 1, items: [[{ type: "text", text: "一" }], [{ type: "text", text: "二" }], [{ type: "text", text: "三" }]] },
);
eq(
  "md: 有序列表保留起始编号",
  parseMarkdown("3. 三\n4. 四")[0],
  { type: "list", ordered: true, start: 3, items: [[{ type: "text", text: "三" }], [{ type: "text", text: "四" }]] },
);
eq(
  "md: 分隔线与引用",
  parseMarkdown("---\n> 引用").map((block) => block.type),
  ["hr", "quote"],
);
type MdTable = {
  type: string;
  align: string[];
  header: { text: string }[][];
  rows: { text: string }[][][];
};
const table = parseMarkdown("| a | b |\n|:--|--:|\n| 1 | 2 |")[0] as MdTable;
eq("md: 表格", table.type, "table");
eq("md: 表格对齐", table.align, ["left", "right"]);
eq(
  "md: 表头与单元格",
  [table.header.map((cell) => cell[0].text), table.rows[0].map((cell) => cell[0].text)],
  [["a", "b"], ["1", "2"]],
);
eq(
  "md: 单元格里转义的竖线",
  (parseMarkdown("| a \\| b |\n|---|\n| x |")[0] as MdTable).header[0][0].text,
  "a | b",
);
eq(
  "md: 段落里的多行与行内格式",
  parseInline("**粗**体 *斜* `code` [链](http://x) snake_case 2*3*4"),
  [
    { type: "strong", children: [{ type: "text", text: "粗" }] },
    { type: "text", text: "体 " },
    { type: "em", children: [{ type: "text", text: "斜" }] },
    { type: "text", text: " " },
    { type: "code", text: "code" },
    { type: "text", text: " " },
    { type: "link", text: "链", href: "http://x" },
    { type: "text", text: " snake_case 2*3*4" },
  ],
);
eq("md: 没有配对的强调符按原文显示", parseInline("a * b"), [{ type: "text", text: "a * b" }]);
eq("md: 转义的星号", parseInline("\\*不是强调\\*"), [{ type: "text", text: "*不是强调*" }]);
eq("md: 粗体里的斜体", parseInline("**a *b* c**")[0], {
  type: "strong",
  children: [
    { type: "text", text: "a " },
    { type: "em", children: [{ type: "text", text: "b" }] },
    { type: "text", text: " c" },
  ],
});

// ---------- AI 对话状态 ----------
const started = aiReducer(
  { settings: null, conversations: {}, active: null },
  { type: "sent", connId: "c1", requestId: 1, task: "generate", text: "你好", autoApprove: false },
);
eq("ai 状态: 发送后有用户消息和占位回复", started.conversations.c1.messages.length, 2);
eq("ai 状态: 发送后处于进行中", started.conversations.c1.running, true);
eq("ai 状态: 记录进行中的请求", started.active, { requestId: 1, connId: "c1" });
eq(
  "ai 状态: 其它请求的事件被忽略",
  aiReducer(started, { type: "event", event: { kind: "delta", requestId: 99, text: "x" } }),
  started,
);
const withTools = [
  { kind: "toolCall", requestId: 1, callId: "a", name: "describe_table", arguments: "{}" },
  { kind: "toolResult", requestId: 1, callId: "a", ok: true, summary: "3 列" },
  { kind: "toolCall", requestId: 1, callId: "b", name: "run_query", arguments: "{}" },
  { kind: "confirm", requestId: 1, callId: "b", sql: "SELECT 1" },
].reduce(
  (state, event) => aiReducer(state, { type: "event", event: event as AiEvent }),
  aiReducer(started, { type: "event", event: { kind: "delta", requestId: 1, text: "你好！" } }),
);
/** 取对话里最后一条助手回复。 */
function replyOf(state: AiState): AiAssistantMessage {
  const messages = state.conversations.c1.messages;
  const last = messages[messages.length - 1];
  if (last.role !== "assistant") throw new Error("最后一条应是助手回复");
  return last;
}
const assistant = replyOf(withTools);
eq("ai 状态: 文本增量拼到回复里", assistant.text, "你好！");
eq(
  "ai 状态: 工具卡片状态",
  assistant.tools.map((tool): [string, string, string] => [tool.name, tool.status, tool.summary]),
  [
    ["describe_table", "done", "3 列"],
    ["run_query", "confirming", ""],
  ],
);
eq("ai 状态: 等待确认的查询", withTools.conversations.c1.confirm, { callId: "b", sql: "SELECT 1" });
const refused = aiReducer(withTools, {
  type: "event",
  event: { kind: "confirmResolved", requestId: 1, callId: "b", approved: false },
});
eq("ai 状态: 拒绝后卡片标记为失败", replyOf(refused).tools[1].summary, "已拒绝");
eq("ai 状态: 拒绝后不再等待确认", refused.conversations.c1.confirm, null);
const history: AiHistoryEntry[] = [
  { role: "user", content: "你好" },
  { role: "assistant", content: "你好！", toolCalls: [] },
];
const done = aiReducer(withTools, {
  type: "event",
  event: {
    kind: "done",
    requestId: 1,
    reply: { explanation: "", sql: "SELECT 1", allSql: "SELECT 1" },
    history,
  },
});
eq("ai 状态: 结束后不再进行中", done.conversations.c1.running, false);
eq("ai 状态: 结束后保存历史", done.conversations.c1.history, history);
eq("ai 状态: 结束后清掉进行中的请求", done.active, null);
eq(
  "ai 状态: 结束后回复里有 SQL",
  replyOf(done).reply?.sql,
  "SELECT 1",
);
const cancelled = aiReducer(withTools, {
  type: "event",
  event: { kind: "error", requestId: 1, message: "已取消", cancelled: true },
});
eq(
  "ai 状态: 取消后未完成的工具标记为停止",
  replyOf(cancelled).tools.map((tool): [string, string] => [tool.status, tool.summary]),
  [
    ["done", "3 列"],
    ["failed", "已停止"],
  ],
);
eq("ai 状态: 取消后显示已取消", replyOf(cancelled).error, "已取消");
eq(
  "ai 状态: 发送失败时显示原因",
  replyOf(
    aiReducer(started, { type: "sendFailed", connId: "c1", requestId: 1, message: "连接未建立" }),
  ).error,
  "连接未建立",
);
eq("ai 状态: 进行中不能清空对话", aiReducer(started, { type: "reset", connId: "c1" }), started);
eq(
  "ai 状态: 结束后可以清空对话",
  aiReducer(done, { type: "reset", connId: "c1" }).conversations.c1.messages.length,
  0,
);
eq(
  "ai 状态: 记住不再询问",
  aiReducer(started, { type: "setAutoApprove", connId: "c1", value: true }).conversations.c1
    .autoApprove,
  true,
);

// 重试：撤回失败尝试的半截文本，再接收重试后的内容。
eq("ai 状态: 撤回文本按 UTF-16 码元计算", [discardTail("abcdef", 2), discardTail("你好", 1), discardTail("abc", 0)], ["abcd", "你", "abc"]);
const retried = aiReducer(withTools, {
  type: "event",
  event: {
    kind: "retry",
    requestId: 1,
    attempt: 2,
    maxAttempts: 3,
    delayMs: 800,
    reason: "AI 请求失败: 连接被重置",
    // 「你好！」3 个码元。
    discardChars: 3,
  },
});
eq("ai 状态: 重试时撤回半截回答", replyOf(retried).text, "");
eq("ai 状态: 重试状态可显示", replyOf(retried).retrying, {
  attempt: 2,
  maxAttempts: 3,
  reason: "AI 请求失败: 连接被重置",
});
const resumed = aiReducer(retried, {
  type: "event",
  event: { kind: "delta", requestId: 1, text: "重试后的回答" },
});
eq("ai 状态: 重试后新内容清掉重试标记", replyOf(resumed).retrying, null);
eq("ai 状态: 重试后文本不再重复", replyOf(resumed).text, "重试后的回答");
eq("ai 状态: 取消的回复不给重试", replyOf(cancelled).cancelled, true);
const failedTurn = aiReducer(withTools, {
  type: "event",
  event: { kind: "error", requestId: 1, message: "连接被重置", cancelled: false },
});
eq("ai 状态: 失败标记可重试", [replyOf(failedTurn).cancelled, replyOf(failedTurn).retrying], [false, null]);
const regenerated = aiReducer(failedTurn, {
  type: "sent",
  connId: "c1",
  requestId: 2,
  task: "generate",
  text: "你好",
  autoApprove: false,
  reuseUserMessage: true,
});
eq("ai 状态: 重试不重复追加用户消息", regenerated.conversations.c1.messages.length, 2);
eq("ai 状态: 重试用新的占位替换失败回复", replyOf(regenerated).error, null);
eq("ai 状态: 重试后恢复进行中", regenerated.conversations.c1.running, true);

// 工具调用摘要：按工具种类计数。
eq(
  "ai: 工具摘要按种类计数",
  toolGroupSummary([
    { name: "run_query" },
    { name: "run_query" },
    { name: "describe_table" },
  ]),
  "查询 2 次 · 查看表 1 张",
);
eq(
  "ai: 未知工具也计入摘要",
  toolGroupSummary([{ name: "weird_tool" }]),
  "其它 1 次",
);

// ---------- ER 图布局 ----------
eq("er: 文本宽度按字符估算", [textUnits("orders"), textUnits("订单表"), textUnits("")], [6, 6, 0]);
eq("er: 过长的文本截断", [clipLabel("VARCHAR(255)", 8), clipLabel("short", 8), clipLabel("订单编号", 5)], ["VARCHAR…", "short", "订单…"]);
const erNodes = [
  { name: "users", kind: "table" as const, rows: 2 },
  { name: "products", kind: "table" as const, rows: 3 },
  { name: "orders", kind: "table" as const, rows: 3 },
  { name: "stock", kind: "table" as const, rows: 2 },
  { name: "order_items", kind: "table" as const, rows: 3 },
  { name: "orphan", kind: "view" as const, rows: 1 },
];
const erEdges: ErEdge[] = [
  { id: "orders.user_id", from: "orders", fromRow: 1, to: "users", toRow: 0 },
  { id: "stock.product_id", from: "stock", fromRow: 0, to: "products", toRow: 0 },
  { id: "order_items.order_id", from: "order_items", fromRow: 0, to: "orders", toRow: 0 },
];
eq(
  "er: 父表在第 0 层，子表在父表的右边一层",
  [...assignLayers(erNodes, erEdges)]
    .filter(([name]) => ["users", "products", "orders", "order_items"].includes(name))
    .map(([name, layer]) => `${name}:${layer}`),
  ["users:0", "products:0", "orders:1", "order_items:2"],
);
const erLayout = layoutEr(erNodes, erEdges, { products: 30 });
eq(
  "er: 同一层的表左边缘对齐",
  erLayout.boxes.users.x === erLayout.boxes.products.x && erLayout.boxes.orders.x === erLayout.boxes.stock.x,
  true,
);
eq("er: 子表完全在父表右侧", erLayout.boxes.orders.x >= erLayout.boxes.users.x + erLayout.boxes.users.width, true);
eq(
  "er: 同一层里的表上下不重叠",
  erLayout.boxes.products.y + erLayout.boxes.products.height <= erLayout.boxes.users.y,
  true,
);
// 重心排序后，products–stock、users–orders 两条连线保持水平，不交叉。
eq(
  "er: 相连的表排在相近的高度",
  erLayout.boxes.products.y < erLayout.boxes.users.y && erLayout.boxes.stock.y < erLayout.boxes.orders.y,
  true,
);
eq(
  "er: 最长的一行决定表的宽度",
  boxWidth({ name: "users", kind: "table", rows: 2 }, 30) > boxWidth({ name: "users", kind: "table", rows: 2 }, 0),
  true,
);
eq("er: 同一层里的表等宽", erLayout.boxes.users.width, erLayout.boxes.products.width);
eq("er: 图的宽度到最后一列的右边缘", erLayout.width, erLayout.boxes.order_items.x + erLayout.boxes.order_items.width);
eq(
  "er: 互相引用的表也能排出来",
  Object.keys(layoutEr(
    [{ name: "a", kind: "table", rows: 1 }, { name: "b", kind: "table", rows: 1 }],
    [
      { id: "ab", from: "a", fromRow: 0, to: "b", toRow: 0 },
      { id: "ba", from: "b", fromRow: 0, to: "a", toRow: 0 },
    ],
    {},
  ).boxes).sort(),
  ["a", "b"],
);
eq("er: 空图", layoutEr([], [], {}), { boxes: {}, width: 0, height: 0 });

const erChild = { x: 300, y: 0, width: 150, height: 44, rowYs: [35] };
const erParent = { x: 0, y: 0, width: 150, height: 44, rowYs: [35] };
eq(
  "er: 连线从子表左缘连到父表右缘",
  routeEdge(erChild, 0, erParent, 0),
  { from: { x: 300, y: 35 }, to: { x: 150, y: 35 }, bend: "horizontal" },
);
eq(
  "er: 表被拖到左边后改从另一侧连",
  routeEdge(erParent, 0, erChild, 0),
  { from: { x: 150, y: 35 }, to: { x: 300, y: 35 }, bend: "horizontal" },
);
eq("er: 左右重叠的表之间上下连", routeEdge(erChild, 0, { ...erParent, x: 300, y: 200 }, 0).bend, "vertical");
eq(
  "er: 水平连线的路径",
  routePath({ from: { x: 300, y: 35 }, to: { x: 150, y: 35 }, bend: "horizontal" }),
  "M 300 35 C 225 35, 225 35, 150 35",
);

const erColors: ErColors = {
  background: "#f6f7f9",
  header: "#2f6fd0",
  headerText: "#ffffff",
  body: "#ffffff",
  border: "#9aa1ad",
  text: "#1f2328",
  muted: "#5b6472",
  key: "#2f6fd0",
  line: "#8b93a1",
};
const erSvg = buildErSvg(
  [
    {
      name: "orders",
      kind: "view",
      columns: [
        { name: "id", typeName: "INTEGER", primaryKey: true },
        { name: "note", typeName: "<text>" },
      ],
    },
  ],
  { orders: { x: 0, y: 0, width: 150, height: 62, rowYs: [35, 53] } },
  [],
  150,
  62,
  erColors,
);
eq("er: 导出的 SVG 带命名空间和尺寸", [erSvg.startsWith("<svg xmlns="), erSvg.includes('width="198" height="110"')], [true, true]);
eq("er: 导出的 SVG 转义特殊字符并标出主键", [erSvg.includes("&lt;text&gt;"), erSvg.includes(">PK</"), erSvg.includes(">VIEW</")], [true, true, true]);

// ---- 导出格式 ----

const exportSample = {
  columns: [
    { name: "id", typeName: "int" },
    { name: "name", typeName: "text" },
  ],
  rows: [
    [1, "a,b"],
    [2, null],
  ] as (number | string | null)[][],
  affectedRows: null,
  truncated: false,
  elapsedMs: 1,
};

eq("export: CSV 转义逗号", toCsv(exportSample).includes('"a,b"'), true);
eq("export: CSV 带 BOM", toCsv(exportSample).startsWith("\uFEFF"), true);
eq("export: JSON 保留 null", JSON.parse(toJson(exportSample))[1].name, null);
eq(
  "export: XML 标记 null",
  toXml(exportSample).includes('<name null="true"/>'),
  true,
);
eq(
  "export: XML 转义特殊字符",
  toXml({ ...exportSample, rows: [[1, "<a&b>"]] }).includes("&lt;a&amp;b&gt;"),
  true,
);
eq("export: Markdown 表格行数", toMarkdown(exportSample).split("\n").length, 4);
eq(
  "export: Markdown 转义竖线",
  toMarkdown({ ...exportSample, rows: [[1, "a|b"]] }).includes("a\\|b"),
  true,
);
eq(
  "export: exportText 分派",
  exportText(exportSample, "csv").startsWith("\uFEFF"),
  true,
);

// ---- 复制与导出：选项 ----
eq("export: 公式转义", escapeFormula("=1+1"), "'=1+1");
eq("export: 普通文本不转义", escapeFormula("1+1"), "1+1");
const trickySample = {
  ...exportSample,
  rows: [["a\tb", "line1\nline2"]] as (string | null)[][],
};
eq(
  "export: TSV 保留制表符与换行并加引号",
  toTsv(trickySample),
  '"a\tb"\t"line1\nline2"',
);
eq(
  "export: CSV 同样加引号",
  toCsv(trickySample).includes('a\tb,"line1\nline2"'),
  true,
);
eq(
  "export: 数值列不转义负数、文本列转义公式",
  toCsv({ ...exportSample, rows: [[-5, "=1+1"]] }).includes("-5,'=1+1"),
  true,
);
eq(
  "export: 只导出选中的列",
  toCsv(exportSample, { columns: [1] }).startsWith("\uFEFFname"),
  true,
);
eq("export: HTML 表格带表头", toHtml(exportSample).includes("<th>id</th>"), true);

const insertSample = {
  ...exportSample,
  rows: [
    [1, "a"],
    [2, null],
    [3, "c"],
    [4, "d"],
    [5, "e"],
  ] as (number | string | null)[][],
};
const insertSql = toInsertSql(
  insertSample,
  "users",
  undefined,
  { rowsPerStatement: 2, conflict: "none" },
  "postgres",
);
eq("export: INSERT 每两条一行语句", insertSql.split("\n").length, 3);
eq("export: INSERT 的 NULL", insertSql.includes("(2, NULL)"), true);
eq(
  "export: UPDATE 用主键定位、SET 不含主键",
  toUpdateSql(insertSample, "users", { rows: [1] }, "postgres", ["id"]),
  'UPDATE "users" SET "name" = NULL WHERE "id" = 2;',
);
eq(
  "export: UPDATE 无主键时全列定位且 NULL 写 IS NULL",
  toUpdateSql(insertSample, "users", { rows: [1] }, "postgres").includes(
    'WHERE "id" = 2 AND "name" IS NULL',
  ),
  true,
);
eq(
  "export: UPDATE 一行一条语句",
  toUpdateSql(insertSample, "users", undefined, "mysql", ["id"]).split("\n")
    .length,
  5,
);
eq(
  "export: MySQL 重复键更新",
  toInsertSql(
    insertSample,
    "users",
    { rows: [0] },
    { rowsPerStatement: 1, conflict: "update" },
    "mysql",
  ).includes("ON DUPLICATE KEY UPDATE"),
  true,
);
eq(
  "export: PostgreSQL 忽略重复键",
  toInsertSql(
    insertSample,
    "users",
    { rows: [0] },
    { rowsPerStatement: 1, conflict: "ignore" },
    "postgres",
  ).includes("ON CONFLICT DO NOTHING"),
  true,
);
eq(
  "export: SQLite 忽略重复键",
  toInsertSql(
    insertSample,
    "users",
    { rows: [0] },
    { rowsPerStatement: 1, conflict: "ignore" },
    "sqlite",
  ).startsWith("INSERT OR IGNORE INTO"),
  true,
);

// 光标偏移换算：CodeMirror 给的是 UTF-16 码元，Rust 侧要字节偏移。
// 换算错了后端会切在多字节字符中间，panic 跨过命令边界后整个进程 abort。
eq("offset: 纯 ASCII 不变", utf16ToByteOffset("SELECT 1", 6), 6);
eq("offset: 中文按 3 字节算", utf16ToByteOffset("中文", 1), 3);
eq("offset: 中文两字全选", utf16ToByteOffset("中文", 2), 6);
eq("offset: 框线字符 U+2500", utf16ToByteOffset("─", 1), 3);
eq("offset: emoji 代理对占 4 字节", utf16ToByteOffset("😀", 2), 4);
eq("offset: 混合文本", utf16ToByteOffset("SELECT '中─' FROM t", 10), 14);
eq("offset: 超出长度按全文算", utf16ToByteOffset("中文", 99), 6);
// 反向换算：后端报的字节区间要还原成编辑器位置。
eq("offset: 字节转回纯 ASCII", byteToUtf16Offset("SELECT 1", 6), 6);
eq("offset: 字节转回中文", byteToUtf16Offset("中文", 3), 1);
eq("offset: 字节转回混合文本", byteToUtf16Offset("SELECT '中─' FROM t", 14), 10);
eq("offset: 字节转回落字符中间归到起点", byteToUtf16Offset("中文", 4), 1);
eq("offset: 字节转回越界归到末尾", byteToUtf16Offset("中文", 99), 2);
eq(
  "offset: 两个方向互逆",
  byteToUtf16Offset("SELECT '中─' FROM t", utf16ToByteOffset("SELECT '中─' FROM t", 10)),
  10,
);

// ---------- 光标所在语句（运行时只执行光标所在的那条） ----------
eq("cursor: 光标在语句上", statementAtCursor("SELECT 1;\nSELECT 2;", 4), "SELECT 1");
eq("cursor: 光标在第二条上", statementAtCursor("SELECT 1;\nSELECT 2;", 12), "SELECT 2");
eq("cursor: 停在两条之间取下一条", statementAtCursor("SELECT 1;\nSELECT 2;", 9), "SELECT 2");
eq("cursor: 末尾空白处取最后一条", statementAtCursor("SELECT 1;\nSELECT 2;\n\n", 21), "SELECT 2");
eq("cursor: 字符串里的分号不切", statementAtCursor("SELECT 'a;b';", 11), "SELECT 'a;b'");
eq("cursor: 空文档没有语句", statementAtCursor("   ", 0), null);
eq("cursor: 注释跟着语句走", statementAtCursor("-- 说明\nSELECT 1;", 5), "-- 说明\nSELECT 1");

// ---------- 危险语句（对应 DBeaver 的 DROP / 无 WHERE 确认） ----------
eq("danger: DROP TABLE", dangerOf("DROP TABLE t", "generic"), "drop");
eq("danger: TRUNCATE 清空表", dangerOf("truncate table t", "mysql"), "drop");
eq("danger: DROP DATABASE IF EXISTS", dangerOf("DROP DATABASE IF EXISTS x", "mysql"), "drop");
eq("danger: 跳过前导注释", dangerOf("-- 清理\n/* 旧视图 */ DROP VIEW v", "generic"), "drop");
eq("danger: SELECT 不算", dangerOf("SELECT * FROM t", "generic"), null);
eq("danger: EXPLAIN 前缀不算", dangerOf("EXPLAIN DELETE FROM t", "postgres"), null);
eq("danger: DELETE 带 WHERE", dangerOf("DELETE FROM t WHERE id = 1", "generic"), null);
eq("danger: DELETE 不带 WHERE", dangerOf("DELETE FROM t", "generic"), "noWhere");
eq("danger: 小写的 UPDATE 不带 WHERE", dangerOf("update t set a = 1", "generic"), "noWhere");
eq(
  "danger: 子查询里的 WHERE 不算顶层",
  hasTopLevelWhere("UPDATE t SET a = (SELECT max(b) FROM x WHERE x.id = t.id)", "generic"),
  false,
);
eq(
  "danger: 子查询之后的顶层 WHERE 算数",
  hasTopLevelWhere("UPDATE t SET a = (SELECT 1) WHERE id = 2", "generic"),
  true,
);
eq("danger: 注释里的 where 不算", dangerOf("DELETE FROM t -- where\n", "mysql"), "noWhere");
eq("danger: 字符串里的 where 不算", dangerOf("UPDATE t SET a = 'where'", "generic"), "noWhere");
eq(
  "danger: 脚本里按顺序列出所有危险语句",
  dangerousStatements(
    "SELECT 1; DROP TABLE a; DELETE FROM b WHERE 1; UPDATE c SET x = 1",
    "generic",
  ).map((item) => item.kind),
  ["drop", "noWhere"],
);
eq(
  "danger: 确认文案写明条数",
  dangerConfirmMessage(dangerousStatements("DROP TABLE a", "generic")).includes("1 条会删除对象"),
  true,
);

// ---------- NULL 显示文本 ----------
setNullDisplay("(空)");
eq("null: 网格显示跟随设置", cellText(null), "(空)");
eq("null: 导出与复制固定写 NULL", cellText(null, "NULL"), "NULL");
setNullDisplay("NULL");

// ---------- 连接类型与颜色 ----------
eq(
  "conn type: 三种类型各有名称与颜色",
  connectionTypePolicies().map((entry) => `${entry.id}:${entry.label}:${entry.color}`),
  ["dev:开发:#2f6fd0", "test:测试:#d97706", "prod:生产:#b91c1c"],
);
eq("conn type: 缺失或无法识别的类型按开发处理", connectionTypeOf({ connectionType: "" }), "dev");
eq("conn type: 无法识别的类型按开发处理", connectionTypeOf({ connectionType: "staging" }), "dev");
eq("conn type: 显示名称", connectionTypeLabel("prod"), "生产");
eq("conn type: 无法识别的显示名称回退", connectionTypeLabel("x"), "开发");
eq(
  "conn color: 没有自定义颜色时取类型默认色",
  [connectionColor({ connectionType: "dev", color: "" }), connectionColor({ connectionType: "test", color: "" }), connectionColor({ connectionType: "prod", color: "" })],
  ["#2f6fd0", "#d97706", "#b91c1c"],
);
eq(
  "conn color: 合法的自定义颜色优先",
  connectionColor({ connectionType: "prod", color: " #12ABef " }),
  "#12ABef",
);
eq(
  "conn color: 非法的自定义颜色不会进入样式表",
  connectionColor({ connectionType: "test", color: "red; background:url(x)" }),
  "#d97706",
);
eq(
  "conn color: 缺失 color 字段时按类型取色",
  connectionColor({ connectionType: "prod", color: undefined as unknown as string }),
  "#b91c1c",
);
eq("conn type: 只有生产连接算生产", [isProductionConnection({ connectionType: "prod" }), isProductionConnection({ connectionType: "test" }), isProductionConnection(null)], [true, false, false]);
eq(
  "conn type: 提交前整理类型与颜色",
  normalizeConnectionAppearance("prod", " #112233 "),
  { connectionType: "prod", color: "#112233" },
);
eq(
  "conn type: 颜色可留空，类型无法识别时按开发",
  normalizeConnectionAppearance("whatever", ""),
  { connectionType: "dev", color: "" },
);
eq(
  "conn type: 不合法的颜色给出提示",
  "error" in normalizeConnectionAppearance("dev", "blue"),
  true,
);
eq(
  "danger: 生产连接的确认文案标明生产",
  dangerConfirmMessage(dangerousStatements("DROP TABLE a", "generic"), true).startsWith("【生产连接】"),
  true,
);
eq(
  "danger: 普通连接的确认文案不带生产标记",
  dangerConfirmMessage(dangerousStatements("DROP TABLE a", "generic")).includes("生产"),
  false,
);

// ---------- 值查看器：十六进制 / 图片识别 / XML ----------
eq("hex: 文本转字节", Array.from(hexToBytes("89ff0A")), [0x89, 0xff, 0x0a]);
eq("hex: 奇数长度与非法字符在出错处停止", Array.from(hexToBytes("ab czzz")), [0xab]);
eq("hex: 空串", hexToBytes("").length, 0);
eq("hex: 字节转文本再转回来", bytesToHex(hexToBytes("00ff10")), "00ff10");
eq(
  "hex: dump 的偏移、双列与 ASCII",
  hexDumpBytes(new Uint8Array([0x41, 0x42, 0x00, 0x7f])).text,
  "00000000  41 42 00 7f                                       |AB··|",
);
const big = new Uint8Array(40);
eq("hex: dump 按参数截断", hexDumpBytes(big, 20).shownBytes, 20);
eq("hex: dump 不超过实际长度", hexDumpBytes(new Uint8Array(3), 20).shownBytes, 3);
const png = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0]);
eq("image: 识别 PNG", sniffImage(png)?.ext, "png");
eq("image: 识别 JPEG", sniffImage(new Uint8Array([0xff, 0xd8, 0xff, 0xe0]))?.mime, "image/jpeg");
eq(
  "image: 识别 WebP（RIFF 容器）",
  sniffImage(new Uint8Array([...[0x52, 0x49, 0x46, 0x46], 0, 0, 0, 0, ...[0x57, 0x45, 0x42, 0x50]]))?.ext,
  "webp",
);
eq("image: RIFF 但不是 WebP", sniffImage(new Uint8Array([0x52, 0x49, 0x46, 0x46, 0, 0, 0, 0, 0x41, 0x56, 0x49, 0x20])), null);
eq("image: 识别不出返回 null", sniffImage(new Uint8Array([1, 2, 3])), null);
eq("image: SVG 文本", [isSvgText("<svg xmlns=\"a\"><rect/></svg>"), isSvgText("<?xml version=\"1.0\"?><svg/>"), isSvgText("<div/>")], [true, true, false]);
eq("image: 图片地址", [isImageUrl("https://x/y.png"), isImageUrl("data:image/png;base64,AAAA"), isImageUrl("hello")], [true, true, false]);
eq("text: BLOB 按 UTF-8 解码", bytesToText(new Uint8Array([0xe4, 0xb8, 0xad, 0x41])), "中A");
eq("file: 默认文件名去掉非法字符", safeFileStem('a/b:c*d?"<>|'), "a_b_c_d_____");
eq("file: 空名回退", safeFileStem("  "), "value");

eq("xml: 是否像 XML", [looksLikeXml("<a><b/></a>"), looksLikeXml("{"), looksLikeXml("<a>")], [true, false, true]);
eq(
  "xml: 缩进格式化",
  prettyXml('<?xml version="1.0"?><root id="1"><!-- note --><item>x</item><empty/><item><![CDATA[<raw>]]></item></root>').text,
  [
    '<?xml version="1.0"?>',
    '<root id="1">',
    "  <!-- note -->",
    "  <item>x</item>",
    "  <empty/>",
    "  <item><![CDATA[<raw>]]></item>",
    "</root>",
  ].join("\n"),
);
eq("xml: 格式化成功时没有错误", prettyXml("<a><b/></a>").error, null);
eq("xml: 空内容", prettyXml("   "), { text: "", error: null });
eq("xml: 标签不匹配", prettyXml("<a><b></a>").error, "标签不匹配：期望 </b>，遇到 </a>");
eq("xml: 缺少闭合标签", prettyXml("<a><b>x</b>").error, "缺少闭合标签 </a>");
eq("xml: 属性值里的尖括号", prettyXml('<a v=">"><b/></a>').error, null);
eq(
  "xml: 出错时返回原文",
  prettyXml("<a><b></a>").text,
  "<a><b></a>",
);
eq(
  "views: BLOB 有文本 / Hex / 图片",
  availableViews({ __blob: 10, preview: "00" }),
  ["text", "hex", "image"],
);
eq(
  "views: 文本值按内容追加 JSON / XML",
  availableViews('{"a":1}', "text"),
  ["text", "json"],
);
eq("views: XML 文本", availableViews("<a/>", "text"), ["text", "xml"]);
eq("views: 图片地址文本可看图", availableViews("https://x/y.png", "text"), ["text", "image"]);
eq("views: 普通文本只有文本视图", availableViews("hello", "varchar(10)"), ["text"]);

// ---------- 分组统计 ----------
eq("group: 按方言引用标识符", [quoteIdent("t", "mysql"), quoteIdent('a"b', "postgres"), quoteIdent("t", "sqlite")], ["`t`", '"a""b"', '"t"']);
eq(
  "group: 数值类型",
  ["INT", "bigint(20)", "DECIMAL(10,2)", "DOUBLE", "varchar(10)", "TEXT", "DATE", "BOOL"].map(isNumericType),
  [true, true, true, true, false, false, false, false],
);
const tableSource = {
  kind: "table" as const,
  namespace: "shop",
  table: "orders",
  filter: "status = 'paid'",
};
const tablePlan = groupPlan(tableSource, "postgres", "status", ["amount", "qty", "id", "amount"]);
eq(
  "group: 表数据页的分组语句（带库前缀、当前筛选、合计）",
  tablePlan.sql,
  [
    'SELECT "status" AS "tessera_group", COUNT(*) AS "tessera_count", SUM("amount") AS "tessera_sum_0", SUM("qty") AS "tessera_sum_1", SUM("id") AS "tessera_sum_2"',
    'FROM "shop"."orders"',
    "WHERE status = 'paid'",
    "GROUP BY 1",
    "ORDER BY 2 DESC",
  ].join("\n"),
);
eq(
  "group: 结果列的标题",
  tablePlan.columns.map((column) => column.label),
  ["status", "行数", "合计 amount", "合计 qty", "合计 id"],
);
eq(
  "group: 查询页把语句包成子查询",
  groupPlan({ kind: "query", sql: "SELECT id, amount FROM orders" }, "mysql", "id", ["amount"]).sql,
  "SELECT `id` AS \"tessera_group\", COUNT(*) AS \"tessera_count\", SUM(`amount`) AS \"tessera_sum_0\"\nFROM (\nSELECT id, amount FROM orders\n) AS \"tessera_source\"\nGROUP BY 1\nORDER BY 2 DESC",
);
eq(
  "group: 分组列自己不求合计",
  groupPlan(tableSource, "sqlite", "amount", ["amount"]).columns.length,
  2,
);
eq(
  "group: 最多 8 个合计列",
  groupPlan(tableSource, "sqlite", "status", Array.from({ length: 12 }, (_, index) => `n${index}`)).columns.length,
  10,
);
eq(
  "group: 点击取值生成筛选条件",
  [
    groupFilter("status", "paid", "varchar(10)", "mysql"),
    groupFilter("qty", 3, "int", "postgres"),
    groupFilter("note", null, "text", "sqlite"),
    groupFilter("name", "O'Reilly", "text", "postgres"),
  ],
  ["`status` = 'paid'", '"qty" = 3', '"note" IS NULL', '"name" = \'O\'\'Reilly\''],
);
eq("group: BLOB 值不能作为筛选条件", groupFilter("img", { __blob: 4, preview: "00" }, "blob", "sqlite"), null);
eq("group: 分组上限", GROUP_LIMIT, 200);
eq(
  "group: 从表结构里挑数值列",
  numericColumnsOf([
    { name: "id", typeName: "INTEGER" },
    { name: "name", typeName: "TEXT" },
    { name: "qty", typeName: "int" },
  ]),
  ["id", "qty"],
);

// ---- 函数 / 存储过程 ----
const parsedArgs = parseRoutineArguments(
  'a integer, INOUT "order id" numeric(10,2) DEFAULT 0, VARIADIC tags text[], plain text',
);
eq("routine: 按顶层逗号拆参数，括号里的逗号不算", parsedArgs.length, 4);
eq("routine: 参数名与类型", parsedArgs.map((item) => [item.name, item.type]), [
  ["a", "integer"],
  ["order id", "numeric(10,2)"],
  ["tags", "text[]"],
  ["plain", "text"],
]);
eq("routine: 认出默认值", parsedArgs.map((item) => item.hasDefault), [false, true, false, false]);
eq("routine: 没有名字的位置参数", parseRoutineArguments("integer, text").map((item) => item.type), ["integer", "text"]);
eq("routine: 没有参数", parseRoutineArguments(""), []);
eq("routine: 位置参数的显示名", argumentLabel({ name: "", type: "integer", hasDefault: false }, 1), "参数 2");
eq(
  "routine: 函数用 SELECT * FROM，存储过程用 CALL",
  [
    buildRoutineCall({ name: "total", kind: "function" }, "public", "postgres", ["7", "NULL"]),
    buildRoutineCall({ name: "ship", kind: "procedure" }, null, "postgres", []),
    buildRoutineCall({ name: "t", kind: "function" }, null, "mysql", ["1"]),
  ],
  ['SELECT * FROM "public"."total"(7, NULL)', 'CALL "ship"()', "SELECT * FROM `t`(1)"],
);
eq("routine: 空值当作 NULL", buildRoutineCall({ name: "f", kind: "function" }, null, "postgres", ["  "]), 'SELECT * FROM "f"(NULL)');
const sampleBody = "DECLARE\n  n integer := 0;\nBEGIN\n  -- 说明\n  n := n + 1;\n\n  RETURN n;\nEND;\n";
eq(
  "routine: 只有语句行才建议设断点",
  [1, 2, 3, 4, 5, 6, 7, 8].map((line) => isStatementLine(sampleBody, line)),
  [false, true, false, false, true, false, true, false],
);
eq("routine: 函数体行数", bodyLineCount(sampleBody), 8);

// ---- 调试状态 ----
const frame = (line: number) => ({ level: 0, targetName: "public.f()", funcOid: 42, line, args: null });
const variable = { name: "n", varClass: "local variable", line: 2, isConst: false, isNotNull: false, typeName: "integer", value: "1" };
let debug: DebugState = reduceDebug(IDLE_DEBUG, { type: "begin", oid: 42, connId: "c1", tabId: 7 });
eq("debug: 开始后处于启动中", [debug.status, debug.oid, debug.tabId], ["starting", 42, 7]);
debug = reduceDebug(debug, { type: "event", event: { kind: "stopped", frames: [frame(5)], variables: [variable] } });
eq("debug: 停在断点处", [debug.status, debug.frames[0].line, debug.variables[0].value], ["stopped", 5, "1"]);
debug = reduceDebug(debug, { type: "stepping" });
eq("debug: 发出单步后先进入执行中", debug.status, "running");
eq("debug: 不是停着的时候忽略单步标记", reduceDebug(IDLE_DEBUG, { type: "stepping" }).status, "idle");
debug = reduceDebug(debug, { type: "event", event: { kind: "breakpoint", line: 9, set: false } });
eq("debug: 服务器拒绝的断点行记下来", debug.rejected, [9]);
debug = reduceDebug(debug, { type: "event", event: { kind: "breakpoint", line: 9, set: true } });
eq("debug: 后来接受了就从拒绝列表里去掉", debug.rejected, []);
// 单步之后又停住了，这时只是改断点出错：会话还在。
debug = reduceDebug(debug, { type: "event", event: { kind: "stopped", frames: [frame(7)], variables: [variable] } });
debug = reduceDebug(debug, { type: "event", event: { kind: "error", message: "改断点失败" } });
eq("debug: 停着时出错不影响会话", [debug.status, debug.error], ["stopped", "改断点失败"]);
// 目标执行中出错：这一轮单步失败了，会话随之关闭。
eq(
  "debug: 执行中出错按结束处理",
  reduceDebug({ ...IDLE_DEBUG, status: "running" }, { type: "event", event: { kind: "error", message: "连接断了" } }).status,
  "finished",
);
debug = reduceDebug(debug, { type: "event", event: { kind: "finished", result: null, error: null, aborted: true } });
eq("debug: 结束", [debug.status, debug.aborted], ["finished", true]);
eq(
  "debug: 主动停止后的取消错误不覆盖结束状态",
  reduceDebug(debug, { type: "event", event: { kind: "error", message: "canceling statement" } }).error,
  null,
);
eq(
  "debug: 开始失败时复位并留下错误",
  [reduceDebug(debug, { type: "startFailed", message: "没装扩展" }).status, reduceDebug(debug, { type: "startFailed", message: "没装扩展" }).error],
  ["idle", "没装扩展"],
);
eq("debug: 目标已经跑完时不再覆盖状态", reduceDebug({ ...IDLE_DEBUG, status: "finished" }, { type: "started", rejected: [3] }).rejected, []);

// ---- 语言服务 ----
eq("language: 第 1 行行首是 0", lineStartOffset("SELECT 1", 1), 0);
eq("language: 按行号算行首偏移", lineStartOffset("SELECT 1\nFROM t\nWHERE x", 2), 9);
eq("language: 行号超出文档时落到末尾", lineStartOffset("SELECT 1\nFROM t", 9), 15);
eq("language: 中文按 UTF-16 码元计数", lineStartOffset("-- 注释\nSELECT 1", 2), 6);

// ---- 查询历史 ----
const historyBase = { connName: "本地", driver: "sqlite", sql: "SELECT 1" };
eq(
  "history: 查询记行数与真实耗时",
  historyEntryFromExecution(historyBase, { rows: 1, affected: 0, elapsedMs: 12 }),
  {
    connName: "本地",
    driver: "sqlite",
    sql: "SELECT 1",
    rows: 1,
    affected: 0,
    elapsedMs: 12,
    ok: true,
  },
);
eq(
  "history: 更新语句记影响行数",
  historyEntryFromExecution(historyBase, { rows: 0, affected: 3, elapsedMs: 8 }),
  {
    connName: "本地",
    driver: "sqlite",
    sql: "SELECT 1",
    rows: 0,
    affected: 3,
    elapsedMs: 8,
    ok: true,
  },
);
eq(
  "history: 失败带错误信息",
  historyEntryFromExecution(historyBase, {
    rows: 0,
    affected: 0,
    elapsedMs: 5,
    error: "syntax error",
  }),
  {
    connName: "本地",
    driver: "sqlite",
    sql: "SELECT 1",
    rows: 0,
    affected: 0,
    elapsedMs: 5,
    ok: false,
    error: "syntax error",
  },
);
eq(
  "history: 取消记为失败",
  historyEntryFromExecution(historyBase, {
    rows: 0,
    affected: 0,
    elapsedMs: 30,
    error: "已停止",
  }),
  {
    connName: "本地",
    driver: "sqlite",
    sql: "SELECT 1",
    rows: 0,
    affected: 0,
    elapsedMs: 30,
    ok: false,
    error: "已停止",
  },
);
eq(
  "history: 异常数值归零",
  [
    historyEntryFromExecution(historyBase, { rows: -3, affected: NaN, elapsedMs: -1 }).rows,
    historyEntryFromExecution(historyBase, { rows: -3, affected: NaN, elapsedMs: -1 }).affected,
    historyEntryFromExecution(historyBase, { rows: -3, affected: NaN, elapsedMs: -1 }).elapsedMs,
  ],
  [0, 0, 0],
);

// ---- 按值筛选 ----
eq(
  "filter: 数值列有大小比较、没有包含",
  [operatorsFor("int").includes("gt"), operatorsFor("int").includes("like")],
  [true, false],
);
eq(
  "filter: 文本列有包含、没有大小比较",
  [
    operatorsFor("varchar").includes("like"),
    operatorsFor("varchar").includes("gt"),
  ],
  [true, false],
);
eq("filter: 布尔列只有等于和 IN", operatorsFor("bool"), [
  "eq",
  "ne",
  "in",
  "isNull",
  "isNotNull",
]);
eq(
  "filter: 可空列才有 IS NULL",
  [
    operatorsFor("text", true).includes("isNull"),
    operatorsFor("text", false).includes("isNull"),
  ],
  [true, false],
);
eq(
  "filter: 数值条件不加引号",
  conditionText("qty", "int", "gt", ["42"], "postgres"),
  '"qty" > 42',
);
eq(
  "filter: 字符串条件转义单引号",
  conditionText("name", "text", "eq", ["O'Neil"], "postgres"),
  `"name" = 'O''Neil'`,
);
eq(
  "filter: 包含写成 LIKE",
  conditionText("name", "text", "like", ["ab"], "mysql"),
  "`name` LIKE '%ab%'",
);
eq(
  "filter: IN 多值",
  conditionText("status", "text", "in", ["a", "b"], "postgres"),
  `"status" IN ('a', 'b')`,
);
eq(
  "filter: IS NULL",
  conditionText("x", "text", "isNull", [], "postgres"),
  '"x" IS NULL',
);
eq("filter: 追加到空条件", appendCondition("", "a = 1"), "a = 1");
eq(
  "filter: 已有条件用 AND 连接",
  appendCondition("a = 1", "b = 2"),
  "a = 1 AND b = 2",
);
eq(
  "filter: 已有条件含 OR 时加括号",
  appendCondition("a = 1 OR b = 2", "c = 3"),
  "(a = 1 OR b = 2) AND c = 3",
);
eq(
  "filter: 引号里的 OR 不加括号",
  appendCondition("a = 'x OR y'", "c = 3"),
  "a = 'x OR y' AND c = 3",
);
eq(
  "filterHistory: 新条件排最前",
  mergeFilterHistory(["a = 1"], "b = 2"),
  ["b = 2", "a = 1"],
);
eq(
  "filterHistory: 重复条件挪到最前",
  mergeFilterHistory(["a = 1", "b = 2"], "a = 1"),
  ["a = 1", "b = 2"],
);
eq("filterHistory: 空条件忽略", mergeFilterHistory(["a = 1"], "  "), ["a = 1"]);
eq(
  "filterHistory: 最多保留 20 条",
  mergeFilterHistory(
    Array.from({ length: 20 }, (_, index) => `c${index}`),
    "new",
  ).length,
  20,
);


// ---- 最近文件与标签页恢复 ----
eq("recent: 新路径排最前", mergeRecent(["/a.sql"], "/b.sql"), ["/b.sql", "/a.sql"]);
eq(
  "recent: 重复路径挪到最前",
  mergeRecent(["/a.sql", "/b.sql"], "/a.sql"),
  ["/a.sql", "/b.sql"],
);
eq(
  "recent: 最多保留 10 条",
  mergeRecent(
    Array.from({ length: 10 }, (_, index) => `/f${index}.sql`),
    "/new.sql",
  ).length,
  10,
);
const baseTab: Tab = {
  id: 1,
  kind: "query",
  title: "q",
  connId: "p1",
  sql: "SELECT 1",
  running: false,
  results: [],
  activeResult: 0,
  page: 1,
  pageSize: 100,
};
eq(
  "restore: 只保存有 SQL 的查询页",
  snapshotTabs([
    baseTab,
    { ...baseTab, id: 2, kind: "table" },
    { ...baseTab, id: 3, sql: "   " },
    { ...baseTab, id: 4, sql: "x".repeat(1024 * 1024 + 1) },
  ]).length,
  1,
);
eq(
  "restore: 保留连接、库与路径",
  snapshotTabs([{ ...baseTab, path: "C:/q.sql", queryNamespace: "main" }])[0],
  {
    connId: "p1",
    title: "q",
    sql: "SELECT 1",
    queryNamespace: "main",
    path: "C:/q.sql",
  },
);

// ---- 生成 SQL ----
const genTable: GenerateTable = {
  name: "users",
  comment: "用户表",
  columns: [
    { name: "id", typeName: "int", primaryKey: true, autoIncrement: true },
    { name: "name", typeName: "varchar(50)", defaultValue: "'guest'" },
    { name: "age", typeName: "int", notNull: true },
    { name: "created_at", typeName: "timestamp" },
  ],
};
eq(
  "生成 SQL: INSERT 排除自增列并使用默认值",
  generateSql("insert", genTable, "mysql"),
  "INSERT INTO `users` (`name`, `age`, `created_at`)\nVALUES ('guest', 0, CURRENT_TIMESTAMP);",
);
eq(
  "生成 SQL: UPDATE 用主键做 WHERE",
  generateSql("update", genTable, "postgres").includes('WHERE "id" = 0;'),
  true,
);
const noPk: GenerateTable = {
  name: "logs",
  columns: [{ name: "message", typeName: "text" }],
};
const noPkUpdate = generateSql("update", noPk, "sqlite");
eq(
  "生成 SQL: 无主键时给出安全占位条件",
  noPkUpdate.includes("WHERE 1 = 0") && noPkUpdate.includes("没有主键"),
  true,
);
eq(
  "生成 SQL: 全限定名按方言引用",
  generateSql("select", genTable, "postgres", { namespace: "public", qualified: true }).includes(
    'FROM "public"."users";',
  ),
  true,
);
eq(
  "生成 SQL: DDL 带主键与非空",
  generateSql("ddl", genTable, "mysql").includes("PRIMARY KEY (`id`)") &&
    generateSql("ddl", genTable, "mysql").includes("`age` int NOT NULL"),
  true,
);
eq(
  "生成 SQL: 删除预览区分表与视图",
  dropTableSql("sqlite", null, [
    { name: "users", kind: "table" },
    { name: "v_users", kind: "view" },
  ]),
  'DROP TABLE IF EXISTS "users";\nDROP VIEW IF EXISTS "v_users";',
);
eq(
  "生成 SQL: 删除预览支持物化视图与序列",
  dropTableSql("postgres", null, [
    { name: "mv", kind: "matview" },
    { name: "seq", kind: "sequence" },
  ]),
  'DROP MATERIALIZED VIEW IF EXISTS "mv";\nDROP SEQUENCE IF EXISTS "seq";',
);
eq(
  "生成 SQL: 重命名按方言",
  [renameTableSql("mysql", null, "a", "b"), renameTableSql("postgres", null, "a", "b")],
  ['RENAME TABLE `a` TO `b`;', 'ALTER TABLE "a" RENAME TO "b";'],
);

// ---- 导入推断 / 重复键 / 维护 ----
eq(
  "导入推断: 整数 / 小数 / 布尔 / 日期 / 文本",
  [
    inferColumnType(["1", "-2", ""]),
    inferColumnType(["1.5", "2"]),
    inferColumnType(["true", "no"]),
    inferColumnType(["2024-01-02"]),
    inferColumnType(["2024-01-02 10:00:00"]),
    inferColumnType(["abc"]),
  ],
  ["integer", "decimal", "boolean", "date", "datetime", "text"],
);
eq(
  "导入推断: 方言类型映射",
  [sqlTypeFor("integer", "mysql"), sqlTypeFor("boolean", "postgres"), sqlTypeFor("text", "sqlite")],
  ["int", "boolean", "text"],
);
const imported = importTableModel("t", ["id", "name"], { id: "integer", name: "text" }, "sqlite", null);
eq(
  "导入推断: 建表模型",
  [imported.columns.map((column) => column.typeName), imported.primaryKey],
  [["integer", "text"], null],
);
const importTarget = {
  driver: "mysql",
  namespace: "db",
  table: "users",
  columns: [
    { name: "id", typeName: "int" },
    { name: "name", typeName: "varchar(10)" },
  ],
  primaryKey: ["id"],
};
eq(
  "重复键: MySQL 更新语句",
  insertStatement({ id: "1", name: "a" }, importTarget, "update"),
  "INSERT INTO `db`.`users` (`id`, `name`) VALUES (1, 'a') ON DUPLICATE KEY UPDATE `name` = VALUES(`name`)",
);
eq(
  "重复键: SQLite 忽略",
  insertStatement({ id: "1", name: "a" }, { ...importTarget, driver: "sqlite" }, "ignore").startsWith(
    'INSERT OR IGNORE INTO "db"."users"',
  ),
  true,
);
eq(
  "重复键: PostgreSQL 更新按主键",
  insertStatement(
    { id: "1", name: "a" },
    { ...importTarget, driver: "postgres", namespace: null },
    "update",
  ),
  `INSERT INTO "users" ("id", "name") VALUES (1, 'a') ON CONFLICT ("id") DO UPDATE SET "name" = EXCLUDED."name"`,
);
eq(
  "重复键: 可用策略按驱动与主键",
  strategyOptions("clickhouse", true).map((item) => item.value),
  ["error"],
);
eq(
  "导入数值: 超出 IEEE-754 精度的整数保持原样",
  insertStatement({ id: "9007199254740993", name: "a" }, importTarget, "error"),
  "INSERT INTO `db`.`users` (`id`, `name`) VALUES (9007199254740993, 'a')",
);
eq(
  "导入数值: 空值不变成 0",
  insertStatement({ id: "", name: "a" }, importTarget, "error"),
  "INSERT INTO `db`.`users` (`id`, `name`) VALUES ('', 'a')",
);
eq(
  "导入数值: interval 列不当成数字",
  insertStatement(
    { iv: "1 day" },
    {
      driver: "postgres",
      namespace: null,
      table: "t",
      columns: [{ name: "iv", typeName: "interval" }],
      primaryKey: [],
    },
    "error",
  ),
  `INSERT INTO "t" ("iv") VALUES ('1 day')`,
);
eq(
  "重复键: MySQL 额外提供 REPLACE",
  strategyOptions("mysql", true).map((item) => item.value),
  ["error", "ignore", "update", "replace"],
);
eq(
  "维护: PostgreSQL VACUUM FULL",
  maintenanceSql("postgres", "public", "users", "vacuum", { full: true, verbose: true }),
  'VACUUM (FULL, VERBOSE) "public"."users";',
);
eq(
  "维护: MySQL ANALYZE",
  maintenanceSql("mysql", null, "users", "analyze"),
  "ANALYZE TABLE `users`;",
);
eq(
  "维护: PostgreSQL TRUNCATE 选项",
  maintenanceSql("postgres", "public", "users", "truncate", {
    restartIdentity: true,
    cascade: true,
  }),
  'TRUNCATE TABLE "public"."users" RESTART IDENTITY CASCADE;',
);
eq(
  "维护: PostgreSQL 刷新物化视图",
  maintenanceSql("postgres", "public", "mv_users", "refreshMv", {
    concurrently: true,
    withData: false,
  }),
  'REFRESH MATERIALIZED VIEW CONCURRENTLY "public"."mv_users" WITH NO DATA;',
);
eq(
  "维护: PostgreSQL 禁用触发器",
  maintenanceSql("postgres", "public", "users", "disableTrigger", {
    triggerAll: false,
  }),
  'ALTER TABLE "public"."users" DISABLE TRIGGER USER;',
);
eq(
  "维护: MySQL TRUNCATE",
  maintenanceSql("mysql", null, "users", "truncate"),
  "TRUNCATE TABLE `users`;",
);
eq(
  "维护: 物化视图才出现刷新操作",
  maintenanceOps("postgres", "matview").map((item) => item.value).includes("refreshMv"),
  true,
);
eq(
  "维护: 普通表不出现刷新操作",
  maintenanceOps("postgres", "table").map((item) => item.value).includes("refreshMv"),
  false,
);
eq(
  "维护: SQLite 表级 ANALYZE 带命名空间",
  maintenanceSql("sqlite", "main", "users", "analyze"),
  'ANALYZE "main"."users";',
);
eq(
  "维护: SQLite 表级 REINDEX",
  maintenanceSql("sqlite", "main", "users", "reindex"),
  'REINDEX "main"."users";',
);
eq(
  "维护: SQLite VACUUM 只整库",
  maintenanceSql("sqlite", "main", "", "vacuum"),
  'VACUUM "main";',
);
eq(
  "维护: SQLite 库级 REINDEX",
  maintenanceSql("sqlite", "main", "", "reindex"),
  'REINDEX "main";',
);
eq(
  "维护: PostgreSQL 库级 VACUUM 不带表名",
  maintenanceSql("postgres", "public", "", "vacuum", { analyze: true }),
  "VACUUM (ANALYZE);",
);
eq(
  "维护: PostgreSQL 库级 REINDEX 用库名",
  maintenanceSql("postgres", "public", "", "reindex", {}, "shop"),
  'REINDEX DATABASE "shop";',
);
eq(
  "维护: PostgreSQL 表级 REINDEX",
  maintenanceSql("postgres", "public", "users", "reindex"),
  'REINDEX TABLE "public"."users";',
);
eq(
  "维护: 获取行的总数",
  maintenanceSql("mysql", "shop", "users", "rowCount"),
  "SELECT COUNT(*) AS row_count FROM `shop`.`users`;",
);
eq(
  "维护: 清空表是 DELETE 而非 TRUNCATE",
  maintenanceSql("mysql", null, "users", "deleteAll"),
  "DELETE FROM `users`;",
);
eq(
  "维护: SQLite 表级菜单没有 VACUUM",
  maintenanceOps("sqlite", "table").map((item) => item.value),
  ["analyze", "reindex", "rowCount"],
);
eq(
  "维护: SQLite 库级菜单三件套",
  maintenanceOps("sqlite", null, "database").map((item) => item.value),
  ["analyze", "vacuum", "reindex"],
);
eq(
  "维护: MySQL 没有库级维护",
  maintenanceOps("mysql", null, "database"),
  [],
);
eq(
  "维护: MySQL 表级菜单含获取行的总数",
  maintenanceOps("mysql", "table").map((item) => item.value).includes("rowCount"),
  true,
);

eq(
  "生成器: PostgreSQL INSERT ON CONFLICT",
  generateSql("insertOnConflict", genTable, "postgres").includes(
    'ON CONFLICT ("id")',
  ) && generateSql("insertOnConflict", genTable, "postgres").includes("EXCLUDED"),
  true,
);
eq(
  "生成器: PostgreSQL UPDATE FROM",
  generateSql("updateFrom", genTable, "postgres").includes("FROM SOURCE_TABLE AS src") &&
    generateSql("updateFrom", genTable, "postgres").includes(
      'tgt."id" = src."id"',
    ),
  true,
);
eq(
  "生成器: PostgreSQL DELETE USING",
  generateSql("deleteUsing", genTable, "postgres").includes("USING SOURCE_TABLE AS src"),
  true,
);
eq(
  "生成器: MySQL REPLACE INTO",
  generateSql("replaceInto", genTable, "mysql").includes("REPLACE INTO `users`"),
  true,
);

eq(
  "执行方式: 计数包装",
  countSql("SELECT * FROM users;"),
  "SELECT COUNT(*) FROM (\nSELECT * FROM users\n) AS tessera_count;",
);
eq("执行方式: 表达式包装", expressionSql(" 1 + 2; "), "SELECT 1 + 2;");
eq(
  "结果命名: -- NAME 注释",
  resultNameOf("-- NAME:月度汇总\nSELECT 1;"),
  "月度汇总",
);
eq(
  "结果命名: 块注释 NAME",
  resultNameOf("/*NAME:orders*/ SELECT 1;"),
  "orders",
);
eq(
  "结果命名: Redis 双斜杠",
  resultNameOf("// NAME:keys\nGET a"),
  "keys",
);
eq("结果命名: 没有注释返回 null", resultNameOf("SELECT 1;"), null);
eq(
  "结果命名: 空名字返回 null",
  resultNameOf("-- NAME:  \nSELECT 1;"),
  null,
);
eq(
  "结果命名: 按字节偏移切语句不切坏中文",
  statementTextsOf("SELECT '中文';\nSELECT 2;", [
    { start: 0, end: 16 },
    { start: 17, end: 26 },
  ]),
  ["SELECT '中文';", "SELECT 2;"],
);
eq(
  "长尾对象: 事件列头与驱动 fields 顺序一致",
  serverObjectColumns("event").length,
  6,
);
eq(
  "长尾对象: 表空间列头",
  serverObjectColumns("tablespace").length,
  3,
);
eq(
  "长尾对象: 扩展列头",
  serverObjectColumns("extension").length,
  3,
);
eq(
  "长尾对象: 类型列头",
  serverObjectColumns("type").length,
  3,
);
eq("长尾对象: 类型分类名", serverObjectLabel("type"), "类型");
eq("依赖: 表类型标签", dependencyKindLabel("table"), "表");
eq("依赖: 未知类型保留原文", dependencyKindLabel("composite type"), "composite type");
eq("依赖: 自动依赖标签", dependencyTypeLabel("a"), "自动");
eq("依赖: 显示名带模式", dependencyDisplayName({
  kind: "table",
  schema: "public",
  name: "orders",
  identity: "public.orders",
  dependencyType: "n",
  detail: null,
}), "public.orders");
eq("依赖: 空数据取空列表", dependencyRows(null, "usedBy").length, 0);
const exportSpec = buildTableExportSpec({
  tables: ["orders", "users"],
  namespace: "shop",
  directory: "D:/out",
  format: "csv",
  fileTemplate: "",
  maxRows: 0,
  csv: { delimiter: ",", header: true, bom: true },
});
eq("导出计划: producer 数量", exportSpec.producers.length, 2);
eq(
  "导出计划: 空模板回退",
  exportSpec.consumer.kind === "directory" ? exportSpec.consumer.fileTemplate : "",
  DEFAULT_EXPORT_TEMPLATE,
);
eq("导出计划: 0 行上限视为默认", exportSpec.maxRows, null);
eq("导出计划: 摘要", transferSummary(exportSpec), "导出 2 张表到 D:/out (CSV)");
eq(
  "管理扩展: 安装语句带模式",
  extensionInstallSql("citext", { schema: "public" }),
  'CREATE EXTENSION IF NOT EXISTS "citext" WITH SCHEMA "public";',
);
eq(
  "管理扩展: 安装语句默认不带模式",
  extensionInstallSql("pg_trgm"),
  'CREATE EXTENSION IF NOT EXISTS "pg_trgm";',
);
eq(
  "管理扩展: 卸载默认不 CASCADE",
  extensionDropSql("citext", false),
  'DROP EXTENSION "citext";',
);
eq(
  "管理扩展: 卸载 CASCADE",
  extensionDropSql("citext", true),
  'DROP EXTENSION "citext" CASCADE;',
);
eq("执行方式: 只对查询类语句计数", [isQueryLike("WITH x AS (SELECT 1) SELECT * FROM x"), isQueryLike("UPDATE t SET x = 1")], [true, false]);

eq("统计: 字节格式化", [formatSize(0), formatSize(512), formatSize(2048), formatSize(5 * 1024 * 1024), formatSize(null)], ["0 B", "512 B", "2.0 KB", "5.0 MB", ""]);
eq("统计: 行数格式化", [formatRows(1234567), formatRows(null), formatRows(0)], [(1234567).toLocaleString(), "", "0"]);
eq("统计: 组合标题", statTitle(2048, 1024, 42), "大小 2.0 KB · 索引 1.0 KB · 约 42 行");
eq("统计: 缺字段时省略", statTitle(null, null, null), "");

// ---- 界面语言 ----
eq("i18n: 词典覆盖常用条目", [hasTranslation("新建查询"), hasTranslation("运行"), hasTranslation("设置")], [true, true, true]);
eq("i18n: 词典条目数不少于 900", Object.keys(EN).length >= 900, true);
const placeholderKeys = Object.keys(EN).filter((key) => /\{\d\}/.test(key));
eq(
  "i18n: 模板占位符原样保留",
  placeholderKeys.length > 100 &&
    placeholderKeys.every(
      (key) =>
        (key.match(/\{\d\}/g) ?? []).join(",") ===
          ((EN as Record<string, string>)[key].match(/\{\d\}/g) ?? []).join(","),
    ),
  true,
);
eq("i18n: 英文值里没有残留中文", Object.values(EN).every((value) => !/[\u4e00-\u9fff]/.test(value)), true);

eq("plan: Index Scan 归为索引", planKind("Index Scan · users"), "index");
eq("plan: Bitmap Index Scan 归为索引", planKind("Bitmap Index Scan"), "index");
eq("plan: Seq Scan 归为扫描", planKind("Seq Scan · users"), "scan");
eq("plan: ReadFromMergeTree 归为扫描", planKind("ReadFromMergeTree"), "scan");
eq("plan: Hash Join 归为连接", planKind("Hash Join"), "join");
eq("plan: Nested Loop 归为连接", planKind("Nested Loop"), "join");
eq("plan: Update on 归为写入", planKind("Update on users"), "modify");
eq("plan: Aggregate 归为聚合", planKind("Aggregate"), "aggregate");
eq("plan: Sort 归为排序", planKind("Sort"), "sort");
eq("plan: Limit 归为限制", planKind("Limit"), "limit");
eq("plan: 未知节点归为其他", planKind("Result"), "other");
eq("plan: 代价占比取整", planCostPercent(25, 100), 25);
eq("plan: 小于 10% 保留一位小数", planCostPercent(0.5, 100), 0.5);
eq("plan: 缺总代价时为空", planCostPercent(25, undefined), null);
eq("plan: 总代价为 0 时为空", planCostPercent(0, 0), null);

const sqlitePlan = parseSqlitePlan(
  JSON.stringify([
    [2, 0, 0, "SCAN t"],
    [3, 2, 0, "SEARCH t USING INDEX idx_email (email=?)"],
    [4, 2, 0, "USE TEMP B-TREE FOR ORDER BY"],
  ]),
);
eq("plan(sqlite): 根节点", sqlitePlan?.label, "SCAN t");
eq("plan(sqlite): 根类型", sqlitePlan?.kind, "scan");
eq("plan(sqlite): 子节点数", sqlitePlan?.children.length, 2);
eq("plan(sqlite): 索引节点", sqlitePlan?.children[0]?.kind, "index");
eq("plan(sqlite): 排序节点", sqlitePlan?.children[1]?.kind, "sort");

const clickhousePlan = parseClickHousePlan(
  JSON.stringify([
    {
      Plan: {
        "Node Type": "Expression",
        Plans: [
          {
            "Node Type": "Aggregating",
            Plans: [
              { "Node Type": "ReadFromMergeTree", Description: "shop.events" },
            ],
          },
        ],
      },
    },
  ]),
);
eq("plan(ch): 聚合节点", clickhousePlan?.children[0]?.kind, "aggregate");
eq(
  "plan(ch): 扫描节点",
  clickhousePlan?.children[0]?.children[0]?.kind,
  "scan",
);
eq(
  "plan(ch): 表名取自 Description",
  clickhousePlan?.children[0]?.children[0]?.relation,
  "events",
);

const mysqlPlan = parseMySqlPlan(
  JSON.stringify({
    query_block: {
      cost_info: { query_cost: "10.5" },
      table: {
        table_name: "users",
        access_type: "ALL",
        rows_examined_per_scan: 3,
      },
    },
  }),
);
eq("plan(mysql): 根代价", mysqlPlan?.costValue, 10.5);
eq("plan(mysql): 全表扫描", mysqlPlan?.children[0]?.kind, "scan");
eq("plan(mysql): 表名", mysqlPlan?.children[0]?.relation, "users");

const pgPlan = parsePostgresPlan(
  JSON.stringify([
    {
      Plan: {
        "Node Type": "Index Scan",
        "Relation Name": "users",
        "Index Name": "users_email_idx",
        "Total Cost": 8.2,
        "Plan Rows": 1,
        "Actual Rows": 2,
        "Actual Total Time": 0.05,
      },
    },
  ]),
);
eq("plan(pg): 索引节点", pgPlan?.kind, "index");
eq("plan(pg): 估算行数", pgPlan?.rowsValue, 1);
eq("plan(pg): 实际行数", pgPlan?.actualRows, 2);

eq(
  "format: 函数参数与 IN 列表不拆行",
  formatSql("select f(a, b), g(h(i, j)) from t where x in (1,2,3)"),
  "SELECT f(a, b), g(h(i, j))\nFROM t\nWHERE x IN (1, 2, 3)",
);
eq(
  "format: 函数参数里的 AND 不换行",
  formatSql("select f(a and b) from t"),
  "SELECT f(a AND b)\nFROM t",
);
eq(
  "format: CHECK 与表名的括号前有空格",
  formatSql("CREATE TABLE t (id INT PRIMARY KEY, age INT CHECK (age > 0))"),
  "CREATE TABLE t (id INT PRIMARY KEY, age INT CHECK (age > 0))",
);
eq(
  "format: SELECT 列清单可选项（逗号在行尾）",
  formatSql("select a, b from t", { breakSelectList: true }),
  "SELECT a,\n  b\nFROM t",
);
eq(
  "format: 逗号在行首 + 关键字小写",
  formatSql("select a, b from t", {
    breakSelectList: true,
    commaPosition: "before",
    keywordCase: "lower",
  }),
  "select a\n  , b\nfrom t",
);

eq("grid: 空格可视化", visualizeWhitespace("a b\tc\nd"), "a·b⇥c↵d");
eq("grid: 布尔类型识别", isBooleanType("tinyint(1)"), true);
eq("grid: 非布尔类型", isBooleanType("int"), false);
eq("grid: 日期类型识别", isDateLikeType("datetime"), true);
eq("grid: 时间戳类型识别", isDateLikeType("timestamp without time zone"), true);
eq("grid: 布尔勾选符号", [booleanGlyph(1), booleanGlyph(0), booleanGlyph("true")], ["☑", "☐", "☑"]);
eq("grid: 同值比较", [sameCellValue("a", "a"), sameCellValue(1, 1), sameCellValue("a", "b")], [true, true, false]);
eq("grid: NULL 不参与同值高亮", sameCellValue(null, null), false);

eq(
  "format: 多条语句之间默认空一行",
  formatSql("select 1; select 2"),
  "SELECT 1;\n\nSELECT 2",
);
eq(
  "format: 可关闭语句之间的空行",
  formatSql("select 1; select 2", { blankLineBetweenStatements: false }),
  "SELECT 1;\nSELECT 2",
);
eq(
  "format: CTE 的右括号独占一行",
  formatSql(
    "with recent as (select id from orders where created_at > now() - interval '7 days') select * from recent where id in (1,2,3)",
  ),
  "WITH recent AS (\n  SELECT id\n  FROM orders\n  WHERE created_at > now() - interval '7 days'\n)\nSELECT *\nFROM recent\nWHERE id IN (1, 2, 3)",
);
eq(
  "format: 窗口定义不拆行",
  formatSql(
    "select id, row_number() over (partition by user_id order by created_at desc) as rn from events where kind = 'click'",
  ),
  "SELECT id, row_number() over (partition by user_id ORDER BY created_at DESC) AS rn\nFROM events\nWHERE kind = 'click'",
);
eq(
  "format: 子查询的右括号与别名对齐",
  formatSql(
    "select * from (select id from users where active = true) u where u.id > 10",
  ),
  "SELECT *\nFROM (\n  SELECT id\n  FROM users\n  WHERE active = true\n) u\nWHERE u.id > 10",
);
eq(
  "format: 建表约束保持成群",
  formatSql("create table t (id int primary key, age int check (age > 0), unique (id))"),
  "CREATE TABLE t (id int PRIMARY KEY, age int CHECK (age > 0), UNIQUE (id))",
);

const emailIndex: SchemaIndex = {
  name: "email_1",
  unique: true,
  columns: [{ name: "email", descending: false, prefixLen: null }],
  method: null,
  predicate: null,
  comment: null,
};
const createdIndex: SchemaIndex = {
  name: "created_desc",
  unique: false,
  columns: [{ name: "created_at", descending: true, prefixLen: null }],
  method: null,
  predicate: null,
  comment: null,
};
const textIndex: SchemaIndex = {
  name: "title_text",
  unique: false,
  columns: [{ name: "title", descending: null, prefixLen: null }],
  method: "text",
  predicate: null,
  comment: null,
};
eq("collection: 字节", formatByteSize(1023), "1023 B");
eq("collection: KB", formatByteSize(1536), "1.5 KB");
eq("collection: MB", formatByteSize(1024 * 1024), "1.00 MB");
eq("collection: 未知大小", formatByteSize(null), "—");
eq("collection: 文档数千位分隔", formatDocumentCount(1234567), "1,234,567");
eq("collection: 未知文档数", formatDocumentCount(null), "—");
eq("collection: 索引字段", indexColumnText(emailIndex), "email");
eq("collection: 倒序字段", indexColumnText(createdIndex), "created_at DESC");
eq("collection: 文本索引字段", indexColumnText(textIndex), "title (text)");
eq(
  "collection: 唯一索引语句",
  indexCreateStatement("users", emailIndex),
  'db.getCollection("users").createIndex({"email":1}, {"name":"email_1","unique":true})',
);
eq(
  "collection: 倒序索引语句",
  indexCreateStatement("events", createdIndex),
  'db.getCollection("events").createIndex({"created_at":-1}, {"name":"created_desc"})',
);
eq(
  "collection: 文本索引语句",
  indexCreateStatement("posts", textIndex),
  'db.getCollection("posts").createIndex({"title":"text"}, {"name":"title_text"})',
);
eq(
  "collection: 全部索引脚本",
  allIndexStatements("users", [emailIndex, createdIndex]).split("\n").length,
  2,
);

// Electron 桥接：把 preload 的 Error 还原成裸字符串拒绝值。
// 界面用 `String(err)` 显示报错，多出 "Error:" 前缀就是可见的回归。
eq(
  "bridge: Error 还原为裸消息",
  invokeErrorMessage(new Error("数据库名不能为空")),
  "数据库名不能为空",
);
eq("bridge: 字符串原样返回", invokeErrorMessage("未知方法: x"), "未知方法: x");
eq("bridge: 非 Error 值转成字符串", invokeErrorMessage(42), "42");

// 按操作系统区分的编辑键位：mac 的 ⌘ 编辑键由页面自行执行，
// 菜单 / 快捷键对话框的提示用 ⌘ / ⌥ / ⌃ 符号，其他平台保持 Ctrl 文案。
eq("editKeys: ⌘Z 撤销", inputEditCommand("z", false), "undo");
eq("editKeys: ⌘⇧Z 重做", inputEditCommand("z", true), "redo");
eq("editKeys: ⌘Y 重做", inputEditCommand("Y", false), "redo");
eq("editKeys: ⌘X 剪切", inputEditCommand("x", false), "cut");
eq("editKeys: ⌘C 复制", inputEditCommand("c", false), "copy");
eq("editKeys: ⌘V 粘贴", inputEditCommand("v", false), "paste");
eq("editKeys: ⌘A 全选", inputEditCommand("a", false), "selectAll");
eq("editKeys: 非编辑键不接管", inputEditCommand("s", false), null);

const macEditItems = editMenuItems(true, () => {});
const winEditItems = editMenuItems(false, () => {});
eq("editKeys: mac 撤销标签", macEditItems[0].label, "撤销 · ⌘Z");
eq("editKeys: mac 重做标签", macEditItems[1].label, "重做 · ⌘⇧Z");
eq("editKeys: win 撤销标签", winEditItems[0].label, "撤销 · Ctrl+Z");
eq("editKeys: win 重做标签", winEditItems[1].label, "重做 · Ctrl+Y");
eq(
  "editKeys: 动作 id 两平台一致",
  macEditItems.map((item) => item.action ?? "|"),
  winEditItems.map((item) => item.action ?? "|"),
);
eq("editKeys: 编辑菜单项数", macEditItems.length, 8);

const macGroups = buildShortcutGroups(true);
const winGroups = buildShortcutGroups(false);
eq("editKeys: mac 执行提示", macGroups[0].items[0][0], "⌘Enter / F5");
eq("editKeys: win 执行提示", winGroups[0].items[0][0], "Ctrl+Enter / F5");
eq("editKeys: mac 新建查询是 ⌃Q（⌘Q 留给退出）", macGroups[2].items[0][0], "⌃Q");
eq("editKeys: mac 补全是 ⌃Space（⌘Space 被 Spotlight 占用）", macGroups[0].items[6][0], "⌃Space");
eq(
  "editKeys: 分组结构两平台一致",
  macGroups.map((group) => group.items.length),
  winGroups.map((group) => group.items.length),
);

console.log(`\n${passed} passed, ${failed} failed`);
if (failed > 0) {
  // 用 throw 让 Node 以非零码退出，避免依赖 @types/node。
  throw new Error(`${failed} check(s) failed`);
}
