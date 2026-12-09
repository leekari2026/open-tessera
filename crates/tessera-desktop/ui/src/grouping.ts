/**
 * 分组面板的纯函数部分：生成按列分组的统计 SQL，以及点击取值时的筛选条件。
 *
 * 面板把这里的 SQL 交给后端的 `group_query`（只接受单条 SELECT）执行。
 */

import { sqlLiteral } from "./importParse";
import type { Cell, ColumnInfo } from "./types";
import { t } from "./i18n";

/** 分组面板最多显示的取值个数。 */
export const GROUP_LIMIT = 200;

/** 除行数外，最多参与合计的数值列数。 */
const MAX_SUMS = 8;

/**
 * 分组的数据来源。
 *
 * - 表数据页：表 + 当前生效的 WHERE；
 * - 查询页：光标所在的那条语句，作为子查询包一层。
 */
export type GroupSource =
  | { kind: "table"; namespace: string | null; table: string; filter: string }
  | { kind: "query"; sql: string };

export type GroupPlan = {
  sql: string;
  /** 结果列：输出列名与界面上的标题。第一列固定是分组列。 */
  columns: { name: string; label: string }[];
};

/** 按方言引用标识符：MySQL / ClickHouse 用反引号，其余用双引号。 */
export function quoteIdent(name: string, driver: string): string {
  const quote = driver === "mysql" || driver === "clickhouse" ? "`" : '"';
  return `${quote}${name.replaceAll(quote, `${quote}${quote}`)}${quote}`;
}

/** 这一类列是否适合求合计。 */
export function isNumericType(typeName: string | null | undefined): boolean {
  return /(tiny|small|medium|big)?int|serial|real|double|float|decimal|numeric|number|money/i.test(
    typeName ?? "",
  );
}

/**
 * 生成分组统计语句：
 *
 * ```sql
 * SELECT "status" AS "tessera_group", COUNT(*) AS "tessera_count", SUM("amount") AS "tessera_sum_0"
 * FROM … GROUP BY "status" ORDER BY 2 DESC
 * ```
 *
 * 输出列统一加 `tessera_` 前缀，避免和子查询自己的列重名。
 */
export function groupPlan(
  source: GroupSource,
  driver: string,
  column: string,
  numericColumns: string[],
): GroupPlan {
  const quote = (name: string) => quoteIdent(name, driver);
  // 分组列自己不求合计；同名列只算一次；数值列太多时只取前几个，避免一条语句几十个 SUM。
  const sumNames = [...new Set(numericColumns)]
    .filter((name) => name !== column)
    .slice(0, MAX_SUMS);
  const selects = [
    `${quote(column)} AS "tessera_group"`,
    'COUNT(*) AS "tessera_count"',
    ...sumNames.map(
      (name, index) => `SUM(${quote(name)}) AS "tessera_sum_${index}"`,
    ),
  ];
  const from =
    source.kind === "table"
      ? `${source.namespace ? `${quote(source.namespace)}.` : ""}${quote(source.table)}${
          source.filter.trim() ? `\nWHERE ${source.filter.trim()}` : ""
        }`
      : `(\n${source.sql.trim()}\n) AS "tessera_source"`;
  return {
    sql: `SELECT ${selects.join(", ")}\nFROM ${from}\nGROUP BY 1\nORDER BY 2 DESC`,
    columns: [
      { name: "tessera_group", label: column },
      { name: "tessera_count", label: t("行数") },
      ...sumNames.map((name, index) => ({
        name: `tessera_sum_${index}`,
        label: t("合计 {0}", { 0: name }),
      })),
    ],
  };
}

/**
 * 点击某个取值后得到的筛选条件；NULL 对应 `IS NULL`。
 * BLOB 列不适合作为筛选条件，返回 `null`。
 */
export function groupFilter(
  column: string,
  value: Cell,
  typeName: string | null,
  driver: string,
): string | null {
  if (typeof value === "object" && value !== null) return null;
  const left = quoteIdent(column, driver);
  if (value === null) return `${left} IS NULL`;
  if (typeof value === "number") return `${left} = ${value}`;
  return `${left} = ${sqlLiteral(value, typeName)}`;
}

/** 从表结构里挑出适合求合计的数值列。 */
export function numericColumnsOf(columns: Pick<ColumnInfo, "name" | "typeName">[]): string[] {
  return columns.filter((column) => isNumericType(column.typeName)).map((column) => column.name);
}
