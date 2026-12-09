// 导入文件的类型推断与建表模型。
//
// 采样前 100 行按内容猜类型；用户可以改。纯函数，自检覆盖。
import type { TableModel } from "./types";

export type ImportType =
  | "integer"
  | "decimal"
  | "boolean"
  | "date"
  | "datetime"
  | "text";

const INTEGER = /^-?\d+$/;
const DECIMAL = /^-?(\d+\.\d*|\.\d+|\d+)([eE][-+]?\d+)?$/;
const BOOLEAN = /^(true|false|yes|no)$/i;
const DATE = /^\d{4}-\d{2}-\d{2}$/;
const DATETIME =
  /^\d{4}-\d{2}-\d{2}[ T]\d{2}:\d{2}(:\d{2}(\.\d+)?)?(Z|[-+]\d{2}:?\d{2})?$/;

/** 按一列的非空样本推断类型。 */
export function inferColumnType(values: (string | null)[]): ImportType {
  const sample = values
    .filter((value): value is string => value !== null && value.trim() !== "")
    .slice(0, 100);
  if (sample.length === 0) return "text";
  if (sample.every((value) => INTEGER.test(value.trim()))) return "integer";
  if (sample.every((value) => DECIMAL.test(value.trim()))) return "decimal";
  if (sample.every((value) => BOOLEAN.test(value.trim()))) return "boolean";
  if (sample.every((value) => DATE.test(value.trim()))) return "date";
  if (sample.every((value) => DATETIME.test(value.trim()))) return "datetime";
  return "text";
}

/** 推断每一列的类型。 */
export function inferTypes(
  rows: Record<string, string | null>[],
  columns: string[],
): Record<string, ImportType> {
  const out: Record<string, ImportType> = {};
  for (const column of columns) {
    out[column] = inferColumnType(rows.map((row) => row[column] ?? null));
  }
  return out;
}

/** 推断类型 → 方言类型名。 */
export function sqlTypeFor(type: ImportType, driver: string): string {
  if (driver === "postgres") {
    switch (type) {
      case "integer":
        return "integer";
      case "decimal":
        return "numeric(18,4)";
      case "boolean":
        return "boolean";
      case "date":
        return "date";
      case "datetime":
        return "timestamp";
      case "text":
        return "text";
    }
  }
  if (driver === "sqlite") {
    switch (type) {
      case "integer":
      case "boolean":
        return "integer";
      case "decimal":
        return "real";
      case "date":
      case "datetime":
        return "text";
      case "text":
        return "text";
    }
  }
  if (driver === "clickhouse") {
    switch (type) {
      case "integer":
        return "Int64";
      case "decimal":
        return "Decimal(18, 4)";
      case "boolean":
        return "UInt8";
      case "date":
        return "Date";
      case "datetime":
        return "DateTime";
      case "text":
        return "String";
    }
  }
  switch (type) {
    case "integer":
      return "int";
    case "decimal":
      return "decimal(18,4)";
    case "boolean":
      return "tinyint(1)";
    case "date":
      return "date";
    case "datetime":
      return "datetime";
    case "text":
      return "varchar(255)";
  }
}

/** 新建表的模型：列名来自文件，类型来自推断（用户可改）。 */
export function importTableModel(
  table: string,
  columns: string[],
  types: Record<string, ImportType>,
  driver: string,
  namespace: string | null,
): TableModel {
  return {
    name: table.trim(),
    namespace,
    comment: null,
    partitions: [],
    columns: columns.map((name) => ({
      name,
      typeName: sqlTypeFor(types[name] ?? "text", driver),
      notNull: false,
      default: null,
      comment: null,
      autoIncrement: false,
      unsigned: false,
      zerofill: false,
      generated: null,
      collation: null,
    })),
    primaryKey: null,
    indexes: [],
    foreignKeys: [],
    uniques: [],
    checks: [],
    triggers: [],
    options: { engine: null, charset: null, collation: null, extra: [] },
  };
}
