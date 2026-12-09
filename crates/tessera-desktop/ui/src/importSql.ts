// 导入 INSERT 语句生成：按目标驱动与重复键策略拼 SQL。
//
// 纯函数；执行仍交给上层（分块调用 execute，避免一次拼出几百 MB 的脚本）。
import { sqlLiteral } from "./importParse";
import { quoteIdentifier } from "./sqlGenerator";

/** 遇到重复键时的策略。 */
export type ImportStrategy = "error" | "ignore" | "update" | "replace";

export type ImportTarget = {
  driver: string;
  namespace: string | null;
  table: string;
  /** 目标表的列（类型用于数值转换）。 */
  columns: { name: string; typeName: string | null }[];
  /** 主键列；update 策略需要。 */
  primaryKey: string[];
};

/** 该驱动支持哪些策略。ClickHouse 没有通用 upsert。 */
export function strategyOptions(
  driver: string,
  hasPrimaryKey: boolean,
): { value: ImportStrategy; label: string }[] {
  const options: { value: ImportStrategy; label: string }[] = [
    { value: "error", label: "报错" },
  ];
  if (driver !== "clickhouse") {
    options.push({ value: "ignore", label: "忽略" });
  }
  if (driver !== "clickhouse" && hasPrimaryKey) {
    options.push({ value: "update", label: "更新" });
  }
  if (driver === "mysql") {
    options.push({ value: "replace", label: "替换（先删后插）" });
  }
  return options;
}

function qualified(target: ImportTarget): string {
  const table = quoteIdentifier(target.table, target.driver);
  if (!target.namespace) return table;
  return `${quoteIdentifier(target.namespace, target.driver)}.${table}`;
}

function valueFor(value: string | null, typeName: string | null): string {
  if (value === null) return "NULL";
  // 布尔列要显式写 TRUE / FALSE：MySQL 的 tinyint(1) 会把字符串 'true' 存成 0。
  if (/bool/.test((typeName ?? "").toLowerCase())) {
    const lower = value.trim().toLowerCase();
    if (["true", "yes", "1"].includes(lower)) return "TRUE";
    if (["false", "no", "0"].includes(lower)) return "FALSE";
  }
  return sqlLiteral(value, typeName);
}

/** 一条 INSERT；策略只影响前缀 / 后缀。 */
export function insertStatement(
  row: Record<string, string | null>,
  target: ImportTarget,
  strategy: ImportStrategy,
): string {
  const names = Object.keys(row);
  const columns = names
    .map((name) => quoteIdentifier(name, target.driver))
    .join(", ");
  const values = names
    .map((name) => valueFor(row[name], target.columns.find((c) => c.name === name)?.typeName ?? null))
    .join(", ");
  let prefix = "INSERT INTO";
  if (strategy === "ignore") {
    if (target.driver === "mysql") prefix = "INSERT IGNORE INTO";
    else if (target.driver === "sqlite") prefix = "INSERT OR IGNORE INTO";
  }
  let statement = `${prefix} ${qualified(target)} (${columns}) VALUES (${values})`;

  if (strategy === "update") {
    const updateColumns = names.filter(
      (name) => !target.primaryKey.some((key) => key.toLowerCase() === name.toLowerCase()),
    );
    if (target.driver === "mysql") {
      statement += ` ON DUPLICATE KEY UPDATE ${updateColumns
        .map(
          (name) =>
            `${quoteIdentifier(name, target.driver)} = VALUES(${quoteIdentifier(name, target.driver)})`,
        )
        .join(", ")}`;
    } else if (target.driver === "postgres" || target.driver === "sqlite") {
      const key = target.primaryKey
        .map((name) => quoteIdentifier(name, target.driver))
        .join(", ");
      statement += ` ON CONFLICT (${key}) DO UPDATE SET ${updateColumns
        .map(
          (name) =>
            `${quoteIdentifier(name, target.driver)} = EXCLUDED.${quoteIdentifier(
              name,
              target.driver,
            )}`,
        )
        .join(", ")}`;
    }
  } else if (strategy === "ignore" && target.driver === "postgres") {
    statement += " ON CONFLICT DO NOTHING";
  }
  return statement;
}

/** 一批行 → 语句。 */
export function insertStatements(
  rows: Record<string, string | null>[],
  target: ImportTarget,
  strategy: ImportStrategy,
): string[] {
  return rows.map((row) => insertStatement(row, target, strategy));
}
