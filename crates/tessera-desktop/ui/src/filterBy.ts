/**
 * 按值筛选：把「某一列满足某个条件」变成 SQL 条件文本。
 *
 * 纯函数，复制/导出的其它文本逻辑不在这里；这里只关心条件本身。
 */

import { quoteIdent } from "./grouping";
import { sqlLiteral } from "./importParse";

/** 可用的筛选操作符。 */
export type FilterOperator =
  | "eq"
  | "ne"
  | "gt"
  | "lt"
  | "like"
  | "in"
  | "isNull"
  | "isNotNull";

/**
 * 这一列可用的操作符。
 *
 * 数值与日期多出「大于 / 小于」；字符串多出「包含」；可空列多出 IS NULL。
 * 布尔、二进制、JSON 这类列只给等于与不等于——大小比较没有意义。
 */
export function operatorsFor(
  typeName: string | null | undefined,
  nullable = true,
): FilterOperator[] {
  const type = (typeName ?? "").toLowerCase();
  const numeric = /(int|serial|numeric|decimal|real|double|float|number|money)/.test(
    type,
  );
  const dateTime = /date|time/.test(type);
  const textual = !numeric && !dateTime && !/(bool|blob|binary|bytea|json|xml)/.test(type);
  const operators: FilterOperator[] = ["eq", "ne"];
  if (numeric || dateTime) operators.push("gt", "lt");
  if (textual) operators.push("like");
  operators.push("in");
  if (nullable) operators.push("isNull", "isNotNull");
  return operators;
}

/**
 * 生成一个列条件。
 *
 * `values` 至少有一个元素；`in` 使用全部非 NULL 值。值先经过 `sqlLiteral`
 * 按列类型格式化（数值列不加引号），列名按驱动加引号。
 */
export function conditionText(
  column: string,
  typeName: string | null | undefined,
  operator: FilterOperator,
  values: (string | null)[],
  driver: string,
): string {
  const name = quoteIdent(column, driver);
  const value = values[0] ?? null;
  const literal = (text: string) => sqlLiteral(text, typeName ?? null);
  switch (operator) {
    case "isNull":
      return `${name} IS NULL`;
    case "isNotNull":
      return `${name} IS NOT NULL`;
    case "in": {
      const list = values.filter((item): item is string => item !== null);
      if (list.length === 0) return `${name} IS NULL`;
      return `${name} IN (${list.map((item) => literal(item)).join(", ")})`;
    }
    case "like": {
      const text = `%${value ?? ""}%`;
      return `${name} LIKE ${literal(text)}`;
    }
    case "eq":
      return value === null ? `${name} IS NULL` : `${name} = ${literal(value)}`;
    case "ne":
      return value === null
        ? `${name} IS NOT NULL`
        : `${name} <> ${literal(value)}`;
    case "gt":
      return value === null ? `${name} IS NOT NULL` : `${name} > ${literal(value)}`;
    case "lt":
      return value === null ? `${name} IS NOT NULL` : `${name} < ${literal(value)}`;
  }
}

/**
 * 条件文本里是否有顶层的 `OR`（引号里的不算）。
 *
 * 用来决定拼接时要不要给已有条件加括号：`a = 1 OR b = 2` 后面直接接
 * `AND c = 3` 会被理解成 `a = 1 OR (b = 2 AND c = 3)`。
 */
function hasTopLevelOr(text: string): boolean {
  let quote: string | null = null;
  for (let index = 0; index < text.length; index += 1) {
    const char = text[index];
    if (quote) {
      if (char === quote) quote = null;
      continue;
    }
    if (char === "'" || char === '"' || char === "`") {
      quote = char;
      continue;
    }
    if (
      (char === "o" || char === "O") &&
      (text[index + 1] === "r" || text[index + 1] === "R") &&
      !/[A-Za-z0-9_]/.test(text[index - 1] ?? "") &&
      !/[A-Za-z0-9_]/.test(text[index + 2] ?? "")
    ) {
      return true;
    }
  }
  return false;
}

/** 把新条件用 AND 接到已有条件后面；已有条件含顶层 OR 时先加括号。 */
export function appendCondition(existing: string, condition: string): string {
  const base = existing.trim();
  if (!base) return condition;
  return `${hasTopLevelOr(base) ? `(${base})` : base} AND ${condition}`;
}
