import { t } from "./i18n";
/**
 * 危险语句判定：执行前拦下「会删对象」和「会动整张表」的语句。
 *
 * 对应 DBeaver 的 `SQLEditor.stopDangerousQueriesExecutionConfirmation`：
 * 它把语句分成两类分别确认——`DROP`（删对象）与不带 `WHERE` 的
 * `UPDATE` / `DELETE`（动整张表）。这里用同样的口径，但判定是词法级的：
 * 不建语法树，只看首个关键字，以及括号外是否出现 `WHERE`。
 *
 * 做成无 IPC 的纯函数，便于自检。
 */

import {
  dialectOf,
  isLiteralStart,
  skipLiteral,
  splitStatements,
  type Dialect,
} from "./sqlLint";

export type DangerKind =
  /** 删对象或清空表：`DROP` / `TRUNCATE`。 */
  | "drop"
  /** 不带 `WHERE` 的 `UPDATE` / `DELETE`。 */
  | "noWhere";

export type DangerousStatement = { kind: DangerKind; sql: string };

/** 语句首个关键字（跳过前导空白与注释）。 */
function firstKeyword(sql: string, dialect: Dialect): string {
  let i = 0;
  while (i < sql.length) {
    if (/\s/.test(sql[i])) {
      i += 1;
      continue;
    }
    const ch = sql[i];
    const next = sql[i + 1];
    const isComment =
      (ch === "-" && next === "-") || (ch === "/" && next === "*") || (ch === "#" && dialect === "mysql");
    if (!isComment) break;
    i = skipLiteral(sql, i, dialect);
  }
  const match = /^[A-Za-z_]+/.exec(sql.slice(i));
  return match ? match[0].toUpperCase() : "";
}

/**
 * 顶层（括号外）是否出现 `WHERE`。
 *
 * 子查询里的 `WHERE` 不算：`UPDATE t SET a = (SELECT max(b) FROM x WHERE …)`
 * 仍然会改到 `t` 的每一行。字符串与注释里的同样不算。
 */
export function hasTopLevelWhere(sql: string, dialect: Dialect): boolean {
  let depth = 0;
  let i = 0;
  while (i < sql.length) {
    if (isLiteralStart(sql, i, dialect)) {
      i = skipLiteral(sql, i, dialect);
      continue;
    }
    const ch = sql[i];
    if (ch === "(") {
      depth += 1;
    } else if (ch === ")") {
      depth = Math.max(0, depth - 1);
    } else if (depth === 0 && /[A-Za-z_]/.test(ch)) {
      let end = i + 1;
      while (end < sql.length && /[A-Za-z0-9_$]/.test(sql[end])) end += 1;
      if (sql.slice(i, end).toUpperCase() === "WHERE") return true;
      i = end;
      continue;
    }
    i += 1;
  }
  return false;
}

/** 单条语句的危险类型；不危险返回 `null`。 */
export function dangerOf(sql: string, dialect: Dialect): DangerKind | null {
  const keyword = firstKeyword(sql, dialect);
  if (keyword === "DROP" || keyword === "TRUNCATE") return "drop";
  if (
    (keyword === "DELETE" || keyword === "UPDATE") &&
    !hasTopLevelWhere(sql, dialect)
  ) {
    return "noWhere";
  }
  return null;
}

/** 一段脚本里所有危险语句，保持原有顺序。 */
export function dangerousStatements(
  sql: string,
  dialect: Dialect,
): DangerousStatement[] {
  const found: DangerousStatement[] = [];
  for (const text of splitStatements(sql, dialect)) {
    const kind = dangerOf(text, dialect);
    if (kind) found.push({ kind, sql: text });
  }
  return found;
}

/** 确认框里的语句预览：折成一行并截断，太长的语句没必要整段展示。 */
export function dangerPreview(sql: string, max = 160): string {
  const line = sql.replace(/\s+/g, " ").trim();
  return line.length > max ? `${line.slice(0, max - 1)}…` : line;
}

/**
 * 确认框文案。
 *
 * `production` 为 true 时（生产连接）在开头标明，提醒这次操作落在生产库上。
 */
export function dangerConfirmMessage(
  found: DangerousStatement[],
  production = false,
): string {
  const drops = found.filter((item) => item.kind === "drop").length;
  const fullTable = found.filter((item) => item.kind === "noWhere").length;
  const parts: string[] = [];
  if (drops > 0) parts.push(t("{0} 条会删除对象或清空表数据", { 0: drops }));
  if (fullTable > 0) parts.push(t("{0} 条不带 WHERE 条件，会作用于整张表", { 0: fullTable }));
  const prefix = production ? t("【生产连接】") : "";
  const tail = production ? t("这是生产连接，确定要继续吗？") : t("确定要继续吗？");
  return [
    t("{0}即将执行 {1} 条语句，其中 {2}：", { 0: prefix, 1: found.length, 2: parts.join("，") }),
    "",
    dangerPreview(found[0].sql),
    "",
    tail,
  ].join("\n");
}
