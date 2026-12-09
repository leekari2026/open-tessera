// 常用 SQL 生成：右键「生成 SQL」、删除 / 重命名预览共用。
//
// 纯函数，不碰数据库；表和列来自目录（`TableCatalog`）。生成的语句
// 只用于展示 / 复制 / 打开到编辑器，执行仍走用户确认后的正常通道。
import type { ColumnInfo } from "./types";

/** 生成器类型。 */
export type GenerateKind =
  | "select"
  | "insert"
  | "update"
  | "delete"
  | "ddl"
  | "insertOnConflict"
  | "updateFrom"
  | "deleteUsing"
  | "replaceInto";

export type GenerateTable = {
  name: string;
  kind?: "table" | "view" | "matview" | "sequence";
  comment?: string | null;
  columns: ColumnInfo[];
};

export type GenerateOptions = {
  /** 当前库 / 模式；带全限定名时使用。 */
  namespace?: string | null;
  /** 使用全限定名（`库.表`）。 */
  qualified?: boolean;
  /** 在语句前加注释（表注释、无主键说明）。 */
  includeComments?: boolean;
  /** INSERT 排除自增列（默认 true）。 */
  excludeAutoIncrement?: boolean;
};

/** 按方言引用标识符。 */
export function quoteIdentifier(name: string, driver: string): string {
  if (driver === "mysql" || driver === "clickhouse") {
    return `\`${name.split("`").join("``")}\``;
  }
  return `"${name.split('"').join('""')}"`;
}

function qualifiedName(
  table: GenerateTable,
  driver: string,
  options: GenerateOptions,
): string {
  const name = quoteIdentifier(table.name, driver);
  if (!options.qualified || !options.namespace) return name;
  return `${quoteIdentifier(options.namespace, driver)}.${name}`;
}

function isNumeric(type: string): boolean {
  return /(^|\b)(int|tinyint|smallint|mediumint|bigint|serial|decimal|numeric|number|float|double|real|money)(\b|\()/.test(
    type,
  );
}

function isBoolean(type: string): boolean {
  return /(^|\b)(bool|boolean|bit)(\b|\()/.test(type);
}

function isDate(type: string): boolean {
  return /(^|\b)date(\b|$)/.test(type);
}

function isTimestamp(type: string): boolean {
  return /timestamp|datetime/.test(type);
}

function isText(type: string): boolean {
  return /char|text|clob|string|enum|json|uuid|xml/.test(type);
}

/** 列在 INSERT / UPDATE 里的占位值：优先用真实默认值，其次按类型。 */
export function placeholderFor(column: ColumnInfo): string {
  if (column.defaultValue) return column.defaultValue;
  const type = (column.typeName ?? "").toLowerCase();
  if (isBoolean(type)) return "FALSE";
  if (isTimestamp(type)) return "CURRENT_TIMESTAMP";
  if (isDate(type)) return "CURRENT_DATE";
  if (isNumeric(type)) return "0";
  if (isText(type)) return "'text'";
  return "NULL";
}

function columnComment(column: ColumnInfo): string {
  const parts = [`-- ${quoteIdentifier(column.name, "postgres")}`];
  if (column.typeName) parts[0] += ` ${column.typeName}`;
  if (column.notNull) parts[0] += " NOT NULL";
  if (column.primaryKey) parts[0] += " PK";
  if (column.comment) parts[0] += ` · ${column.comment}`;
  return parts[0];
}

function tableComment(table: GenerateTable): string[] {
  const lines: string[] = [];
  if (!table.comment) return lines;
  lines.push(`-- ${table.name}：${table.comment}`);
  return lines;
}

function primaryKeyColumns(table: GenerateTable): ColumnInfo[] {
  return table.columns.filter((column) => column.primaryKey);
}

function insertColumns(table: GenerateTable, options: GenerateOptions): ColumnInfo[] {
  const excludeAuto = options.excludeAutoIncrement !== false;
  const columns = table.columns.filter(
    (column) => !(excludeAuto && column.autoIncrement) && !column.generated,
  );
  // 全被排掉（表只有自增列）时退回全部列，至少给用户一个可改的语句。
  return columns.length > 0 ? columns : table.columns;
}

function selectStatement(
  table: GenerateTable,
  driver: string,
  options: GenerateOptions,
): string {
  const lines = options.includeComments ? [...tableComment(table)] : [];
  const name = qualifiedName(table, driver, options);
  const columns = table.columns.map((column) => quoteIdentifier(column.name, driver));
  lines.push(
    columns.length > 0
      ? `SELECT ${columns.join(", ")}\nFROM ${name};`
      : `SELECT *\nFROM ${name};`,
  );
  return lines.join("\n");
}

function insertStatement(
  table: GenerateTable,
  driver: string,
  options: GenerateOptions,
): string {
  const lines = options.includeComments ? [...tableComment(table)] : [];
  const columns = insertColumns(table, options);
  const name = qualifiedName(table, driver, options);
  lines.push(
    `INSERT INTO ${name} (${columns
      .map((column) => quoteIdentifier(column.name, driver))
      .join(", ")})`,
  );
  lines.push(`VALUES (${columns.map(placeholderFor).join(", ")});`);
  return lines.join("\n");
}

function updateStatement(
  table: GenerateTable,
  driver: string,
  options: GenerateOptions,
): string {
  const lines: string[] = [];
  if (options.includeComments) {
    lines.push(...tableComment(table));
  }
  const key = primaryKeyColumns(table);
  const assignments = table.columns
    .filter(
      (column) =>
        !column.primaryKey && !column.autoIncrement && !column.generated,
    )
    .map((column) => `${quoteIdentifier(column.name, driver)} = ${placeholderFor(column)}`);
  if (assignments.length === 0) {
    assignments.push(`${quoteIdentifier(table.columns[0]?.name ?? "id", driver)} = 0`);
  }
  const name = qualifiedName(table, driver, options);
  lines.push(`UPDATE ${name}`);
  lines.push(`SET ${assignments.join(", ")}`);
  if (key.length === 0) {
    lines.push("-- 没有主键：请把下面的条件换成能定位行的条件");
    lines.push("WHERE 1 = 0;");
  } else {
    lines.push(
      `WHERE ${key
        .map((column) => `${quoteIdentifier(column.name, driver)} = ${placeholderFor(column)}`)
        .join(" AND ")};`,
    );
  }
  return lines.join("\n");
}

function deleteStatement(
  table: GenerateTable,
  driver: string,
  options: GenerateOptions,
): string {
  const lines: string[] = [];
  if (options.includeComments) {
    lines.push(...tableComment(table));
  }
  const key = primaryKeyColumns(table);
  const name = qualifiedName(table, driver, options);
  if (key.length === 0) {
    lines.push(`DELETE FROM ${name}`);
    lines.push("-- 没有主键：请把下面的条件换成能定位行的条件");
    lines.push("WHERE 1 = 0;");
  } else {
    lines.push(
      `DELETE FROM ${name}\nWHERE ${key
        .map((column) => `${quoteIdentifier(column.name, driver)} = ${placeholderFor(column)}`)
        .join(" AND ")};`,
    );
  }
  return lines.join("\n");
}

function ddlStatement(
  table: GenerateTable,
  driver: string,
  options: GenerateOptions,
): string {
  const lines: string[] = [];
  lines.push(`CREATE TABLE ${qualifiedName(table, driver, options)} (`);
  const parts: string[] = table.columns.map((column) => {
    let text = `  ${quoteIdentifier(column.name, driver)} ${column.typeName ?? "text"}`;
    if (column.unsigned) text += " UNSIGNED";
    if (column.notNull) text += " NOT NULL";
    if (column.defaultValue) text += ` DEFAULT ${column.defaultValue}`;
    if (column.autoIncrement) text += " AUTO_INCREMENT";
    if (column.comment && (driver === "mysql" || driver === "clickhouse")) {
      text += ` COMMENT '${column.comment.replace(/'/g, "''")}'`;
    }
    return text;
  });
  const key = primaryKeyColumns(table);
  if (key.length > 0) {
    parts.push(
      `  PRIMARY KEY (${key
        .map((column) => quoteIdentifier(column.name, driver))
        .join(", ")})`,
    );
  }
  lines.push(parts.join(",\n"));
  lines.push(");");
  if (driver === "postgres") {
    for (const column of table.columns) {
      if (!column.comment) continue;
      lines.push(
        `COMMENT ON COLUMN ${qualifiedName(table, driver, options)}.${quoteIdentifier(
          column.name,
          driver,
        )} IS '${column.comment.replace(/'/g, "''")}';`,
      );
    }
    if (table.comment) {
      lines.push(
        `COMMENT ON TABLE ${qualifiedName(table, driver, options)} IS '${table.comment.replace(
          /'/g,
          "''",
        )}';`,
      );
    }
  }
  return lines.join("\n");
}

/** PostgreSQL：INSERT ... ON CONFLICT DO UPDATE（有主键时按主键）。 */
function insertOnConflictStatement(
  table: GenerateTable,
  driver: string,
  options: GenerateOptions,
): string {
  const lines = options.includeComments ? [...tableComment(table)] : [];
  const columns = insertColumns(table, options);
  const name = qualifiedName(table, driver, options);
  const key = primaryKeyColumns(table);
  const columnList = columns
    .map((column) => quoteIdentifier(column.name, driver))
    .join(", ");
  lines.push(`INSERT INTO ${name} (${columnList})`);
  lines.push(`VALUES (${columns.map(placeholderFor).join(", ")})`);
  if (key.length === 0) {
    lines.push("ON CONFLICT DO NOTHING;");
    return lines.join("\n");
  }
  lines.push(
    `ON CONFLICT (${key
      .map((column) => quoteIdentifier(column.name, driver))
      .join(", ")})`,
  );
  const assignments = columns
    .filter((column) => !column.primaryKey)
    .map(
      (column) =>
        `${quoteIdentifier(column.name, driver)} = EXCLUDED.${quoteIdentifier(
          column.name,
          driver,
        )}`,
    );
  if (assignments.length === 0) {
    lines.push("DO NOTHING;");
  } else {
    lines.push("DO UPDATE SET");
    lines.push(`  ${assignments.join(",\n  ")};`);
  }
  return lines.join("\n");
}

/** PostgreSQL：UPDATE ... FROM SOURCE_TABLE（按主键关联）。 */
function updateFromStatement(
  table: GenerateTable,
  driver: string,
  options: GenerateOptions,
): string {
  const lines = options.includeComments ? [...tableComment(table)] : [];
  const name = qualifiedName(table, driver, options);
  const key = primaryKeyColumns(table);
  const assignments = table.columns
    .filter(
      (column) =>
        !column.primaryKey && !column.autoIncrement && !column.generated,
    )
    .map(
      (column) =>
        `${quoteIdentifier(column.name, driver)} = src.${quoteIdentifier(
          column.name,
          driver,
        )}`,
    );
  lines.push(`UPDATE ${name} AS tgt`);
  lines.push(`SET ${assignments.length > 0 ? assignments.join(", ") : "/* 要更新的列 */"}`);
  lines.push("FROM SOURCE_TABLE AS src");
  if (key.length === 0) {
    lines.push("-- 没有主键：请补上 tgt 与 src 的关联条件");
    lines.push("WHERE 1 = 0;");
  } else {
    lines.push(
      `WHERE ${key
        .map(
          (column) =>
            `tgt.${quoteIdentifier(column.name, driver)} = src.${quoteIdentifier(
              column.name,
              driver,
            )}`,
        )
        .join(" AND ")};`,
    );
  }
  return lines.join("\n");
}

/** PostgreSQL：DELETE ... USING SOURCE_TABLE（按主键关联）。 */
function deleteUsingStatement(
  table: GenerateTable,
  driver: string,
  options: GenerateOptions,
): string {
  const lines = options.includeComments ? [...tableComment(table)] : [];
  const name = qualifiedName(table, driver, options);
  let key = primaryKeyColumns(table);
  if (key.length === 0) {
    // 没有主键时退到全部普通列，至少给用户一个能改的关联条件。
    key = table.columns.filter((column) => !column.generated && !column.autoIncrement);
    lines.push("-- 没有主键：下面按全部列关联，请确认后使用");
  }
  lines.push(`DELETE FROM ${name} AS tgt`);
  lines.push("USING SOURCE_TABLE AS src");
  if (key.length === 0) {
    lines.push("WHERE 1 = 0;");
  } else {
    lines.push(
      `WHERE ${key
        .map(
          (column) =>
            `tgt.${quoteIdentifier(column.name, driver)} = src.${quoteIdentifier(
              column.name,
              driver,
            )}`,
        )
        .join(" AND ")};`,
    );
  }
  return lines.join("\n");
}

/** MySQL：REPLACE INTO（先删后插）。 */
function replaceIntoStatement(
  table: GenerateTable,
  driver: string,
  options: GenerateOptions,
): string {
  const lines = options.includeComments
    ? [...tableComment(table), "-- REPLACE 会先删除冲突行再插入；触发器和级联会生效"]
    : ["-- REPLACE 会先删除冲突行再插入；触发器和级联会生效"];
  const columns = insertColumns(table, options);
  const name = qualifiedName(table, driver, options);
  lines.push(
    `REPLACE INTO ${name} (${columns
      .map((column) => quoteIdentifier(column.name, driver))
      .join(", ")})`,
  );
  lines.push(`VALUES (${columns.map(placeholderFor).join(", ")});`);
  return lines.join("\n");
}

/** 生成一条常用 SQL。 */
export function generateSql(
  kind: GenerateKind,
  table: GenerateTable,
  driver: string,
  options: GenerateOptions = {},
): string {
  switch (kind) {
    case "select":
      return selectStatement(table, driver, options);
    case "insert":
      return insertStatement(table, driver, options);
    case "update":
      return updateStatement(table, driver, options);
    case "delete":
      return deleteStatement(table, driver, options);
    case "ddl":
      return ddlStatement(table, driver, options);
    case "insertOnConflict":
      return insertOnConflictStatement(table, driver, options);
    case "updateFrom":
      return updateFromStatement(table, driver, options);
    case "deleteUsing":
      return deleteUsingStatement(table, driver, options);
    case "replaceInto":
      return replaceIntoStatement(table, driver, options);
  }
}

/** 删除表 / 视图的语句（预览用）。 */
export function dropTableSql(
  driver: string,
  namespace: string | null | undefined,
  targets: { name: string; kind: string }[],
  qualified = true,
): string {
  const prefix = namespace && qualified ? `${quoteIdentifier(namespace, driver)}.` : "";
  return targets
    .map((target) => {
      const keyword = target.kind === "view"
        ? "DROP VIEW"
        : target.kind === "matview"
          ? "DROP MATERIALIZED VIEW"
          : target.kind === "sequence"
            ? "DROP SEQUENCE"
            : "DROP TABLE";
      return `${keyword} IF EXISTS ${prefix}${quoteIdentifier(target.name, driver)};`;
    })
    .join("\n");
}

/** 重命名表的语句（预览用）。 */
export function renameTableSql(
  driver: string,
  namespace: string | null | undefined,
  from: string,
  to: string,
  qualified = true,
): string {
  const full =
    namespace && qualified
      ? `${quoteIdentifier(namespace, driver)}.${quoteIdentifier(from, driver)}`
      : quoteIdentifier(from, driver);
  if (driver === "mysql" || driver === "clickhouse") {
    return `RENAME TABLE ${full} TO ${quoteIdentifier(to, driver)};`;
  }
  return `ALTER TABLE ${full} RENAME TO ${quoteIdentifier(to, driver)};`;
}

/** 给预览面板附带的列注释（DDL 之外的类型说明用）。 */
export function columnSummary(table: GenerateTable): string[] {
  return table.columns.map((column) => columnComment(column));
}
