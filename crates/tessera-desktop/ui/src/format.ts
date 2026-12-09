import type { Cell, ResultSet } from "./types";
import { cellText } from "./types";
import { isNumericType, quoteIdent } from "./grouping";
import { sqlLiteral } from "./importParse";

/** 一段结果里要取的行与列（0 基下标）；不传表示全部。 */
export type ResultSlice = {
  rows?: number[];
  columns?: number[];
};

/** 复制与导出共用的文本选项。 */
export type TextOptions = {
  /** 是否输出表头。 */
  header: boolean;
  /** NULL 写成什么。 */
  nullText: string;
  /** 列分隔符。 */
  delimiter: string;
  /** 引号字符。 */
  quote: string;
  /**
   * 是否给以 `=`、`+`、`-`、`@` 开头的文本加一个单引号。
   *
   * 表格软件会把这类值当成公式执行。导出 CSV 默认打开；复制到剪贴板默认关闭，
   * 免得粘到文本编辑器里多出引号。
   */
  escapeFormulas: boolean;
  /** 是否在开头写 UTF-8 BOM（只在导出文件时有意义）。 */
  bom: boolean;
};

export const DEFAULT_TEXT_OPTIONS: TextOptions = {
  header: true,
  nullText: "NULL",
  delimiter: ",",
  quote: '"',
  escapeFormulas: true,
  bom: true,
};

/** 复制到剪贴板的默认选项：制表符分隔、不带表头、不带 BOM。 */
export const DEFAULT_COPY_OPTIONS: TextOptions = {
  ...DEFAULT_TEXT_OPTIONS,
  header: false,
  delimiter: "\t",
  escapeFormulas: false,
  bom: false,
};

function sliceOf(
  result: ResultSet,
  slice?: ResultSlice,
): { rows: number[]; columns: number[] } {
  return {
    rows: slice?.rows ?? result.rows.map((_, index) => index),
    columns: slice?.columns ?? result.columns.map((_, index) => index),
  };
}

/** 防止以 `=` `+` `-` `@` 开头（含全角写法）的文本被表格软件当成公式。 */
export function escapeFormula(text: string): string {
  return /^[=+\-@\t\r\n＝＋－＠]/.test(text) ? `'${text}` : text;
}

/** 按 CSV 规则给单元格加引号：含分隔符、引号或换行时才加。 */
function quoteCell(text: string, options: TextOptions): string {
  const needs =
    text.includes(options.delimiter) ||
    text.includes(options.quote) ||
    /[\r\n]/.test(text);
  if (!needs) return text;
  return `${options.quote}${text.split(options.quote).join(options.quote + options.quote)}${options.quote}`;
}

/** 单元格要输出的文本，按选项决定是否防公式注入。 */
function cellOutput(
  cell: Cell,
  typeName: string | null | undefined,
  options: TextOptions,
): string {
  const text = cellText(cell, options.nullText);
  if (options.escapeFormulas && cell !== null && !isNumericType(typeName)) {
    return escapeFormula(text);
  }
  return text;
}

function withBom(text: string, options: TextOptions): string {
  return options.bom ? `\uFEFF${text}` : text;
}

/**
 * 制表符分隔文本（复制用）。
 *
 * 含制表符或换行的单元格按 CSV 规则加引号，不再把内容压成空格——
 * 粘到 Excel 里能正确落进同一个单元格。
 */
export function toTsv(
  result: ResultSet,
  slice?: ResultSlice,
  options: TextOptions = DEFAULT_COPY_OPTIONS,
): string {
  const { rows, columns } = sliceOf(result, slice);
  const lines: string[] = [];
  if (options.header) {
    lines.push(
      columns
        .map((index) => quoteCell(result.columns[index].name, options))
        .join(options.delimiter),
    );
  }
  for (const row of rows) {
    lines.push(
      columns
        .map((column) =>
          quoteCell(
            cellOutput(
              result.rows[row]?.[column] ?? null,
              result.columns[column]?.typeName,
              options,
            ),
            options,
          ),
        )
        .join(options.delimiter),
    );
  }
  return withBom(lines.join("\n"), options);
}

export function toCsv(
  result: ResultSet,
  slice?: ResultSlice,
  options: TextOptions = DEFAULT_TEXT_OPTIONS,
): string {
  const { rows, columns } = sliceOf(result, slice);
  const lines: string[] = [];
  if (options.header) {
    lines.push(
      columns
        .map((index) => quoteCell(result.columns[index].name, options))
        .join(options.delimiter),
    );
  }
  for (const row of rows) {
    lines.push(
      columns
        .map((column) =>
          quoteCell(
            cellOutput(
              result.rows[row]?.[column] ?? null,
              result.columns[column]?.typeName,
              options,
            ),
            options,
          ),
        )
        .join(options.delimiter),
    );
  }
  // 默认带 BOM，Excel 打开中文不乱码。
  return withBom(lines.join("\r\n"), options);
}

export function toJson(result: ResultSet, slice?: ResultSlice): string {
  const { rows, columns } = sliceOf(result, slice);
  const names = columns.map((index) => {
    const name = result.columns[index].name;
    return name === "" ? `column_${index + 1}` : name;
  });
  const data = rows.map((row) => {
    const object: Record<string, unknown> = {};
    columns.forEach((column, at) => {
      const cell = result.rows[row]?.[column] ?? null;
      object[names[at]] =
        cell !== null && typeof cell === "object"
          ? `<BLOB ${cell.__blob} bytes>`
          : cell;
    });
    return object;
  });
  return JSON.stringify(data, null, 2);
}

/** XML 转义。只处理会破坏结构的五个字符。 */
function xmlEscape(text: string): string {
  return text
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&apos;");
}

/** 把列名转成合法的 XML 元素名：非法字符换成下划线，数字开头加前缀。 */
function xmlName(name: string, index: number): string {
  const base = (name || `column_${index + 1}`).replace(/[^A-Za-z0-9_.-]/g, "_");
  return /^[A-Za-z_]/.test(base) ? base : `_${base}`;
}

/**
 * 导出为 XML。
 *
 * 结构是 `rows > row > 列名`，每个单元格带 `null="true"` 标记空值——
 * 空字符串和 NULL 在 XML 里都是空元素，不给标记就分不出来。
 */
export function toXml(result: ResultSet, slice?: ResultSlice): string {
  const { rows, columns } = sliceOf(result, slice);
  const names = columns.map((index) =>
    xmlName(result.columns[index].name, index),
  );
  const lines = ['<?xml version="1.0" encoding="UTF-8"?>', "<rows>"];
  for (const row of rows) {
    lines.push("  <row>");
    columns.forEach((column, at) => {
      const name = names[at];
      const cell = result.rows[row]?.[column] ?? null;
      if (cell === null) {
        lines.push(`    <${name} null="true"/>`);
        return;
      }
      if (typeof cell === "object") {
        lines.push(`    <${name} blob="${cell.__blob}">${xmlEscape(cell.preview)}</${name}>`);
        return;
      }
      lines.push(`    <${name}>${xmlEscape(String(cell))}</${name}>`);
    });
    lines.push("  </row>");
  }
  lines.push("</rows>");
  return lines.join("\n");
}

/**
 * 导出为 Markdown 表格。
 *
 * 单元格里的竖线和换行会破坏表格结构，分别替换成 `\|` 和 `<br>`。
 */
export function toMarkdown(
  result: ResultSet,
  slice?: ResultSlice,
  options: TextOptions = DEFAULT_TEXT_OPTIONS,
): string {
  const { rows, columns } = sliceOf(result, slice);
  const escape = (text: string) =>
    text.replace(/\|/g, "\\|").replace(/\r?\n/g, "<br>");
  const header = `| ${columns
    .map((index) => escape(result.columns[index].name))
    .join(" | ")} |`;
  const divider = `| ${columns.map(() => "---").join(" | ")} |`;
  const lines = [header, divider];
  for (const row of rows) {
    lines.push(
      `| ${columns
        .map((column) =>
          escape(cellText(result.rows[row]?.[column] ?? null, options.nullText)),
        )
        .join(" | ")} |`,
    );
  }
  return lines.join("\n");
}

/** 导出为 HTML 表格。 */
export function toHtml(
  result: ResultSet,
  slice?: ResultSlice,
  options: TextOptions = DEFAULT_TEXT_OPTIONS,
): string {
  const { rows, columns } = sliceOf(result, slice);
  const escape = (text: string) =>
    text
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;")
      .replace(/\r?\n/g, "<br>");
  const head = options.header
    ? `  <thead>\n    <tr>${columns
        .map((index) => `<th>${escape(result.columns[index].name)}</th>`)
        .join("")}</tr>\n  </thead>\n`
    : "";
  const body = rows
    .map(
      (row) =>
        `    <tr>${columns
          .map((column) =>
            `<td>${escape(
              cellText(result.rows[row]?.[column] ?? null, options.nullText),
            )}</td>`,
          )
          .join("")}</tr>`,
    )
    .join("\n");
  return `<table>\n${head}  <tbody>\n${body}\n  </tbody>\n</table>`;
}

/** INSERT 语句的生成选项。 */
export type InsertOptions = {
  /** 每条语句包含多少行；1 表示一行一条。 */
  rowsPerStatement: number;
  /**
   * 重复键时怎么办。
   *
   * 写法按驱动生成：MySQL 用 `ON DUPLICATE KEY UPDATE`，PostgreSQL 用
   * `ON CONFLICT`，SQLite 用 `INSERT OR IGNORE` / `INSERT OR REPLACE`；
   * 其他驱动没有通用写法，退回普通 INSERT。
   */
  conflict: "none" | "ignore" | "update";
};

export const DEFAULT_INSERT_OPTIONS: InsertOptions = {
  rowsPerStatement: 1,
  conflict: "none",
};

/** 一个单元格的 SQL 字面量。BLOB 只有预览，无法还原，写成 NULL。 */
function sqlCell(cell: Cell, typeName: string | null | undefined): string {
  if (cell === null) return "NULL";
  if (typeof cell === "number") return String(cell);
  if (typeof cell === "string") return sqlLiteral(cell, typeName ?? null);
  return "NULL";
}

/**
 * 把结果集写成 INSERT 语句。
 *
 * `table` 由调用方给出（表数据页用表名；任意查询结果没有表名，用 `result`）。
 */
export function toInsertSql(
  result: ResultSet,
  table: string,
  slice?: ResultSlice,
  options: InsertOptions = DEFAULT_INSERT_OPTIONS,
  driver = "",
): string {
  const { rows, columns } = sliceOf(result, slice);
  if (rows.length === 0 || columns.length === 0) return "";
  const names = columns.map((index) =>
    quoteIdent(result.columns[index].name || `column_${index + 1}`, driver),
  );
  const qualifiedTable = table
    .split(".")
    .map((part) => quoteIdent(part, driver))
    .join(".");
  const perStatement = Math.max(1, Math.floor(options.rowsPerStatement) || 1);
  const statements: string[] = [];
  for (let start = 0; start < rows.length; start += perStatement) {
    const chunk = rows.slice(start, start + perStatement);
    const values = chunk.map(
      (row) =>
        `(${columns
          .map((column) =>
            sqlCell(
              result.rows[row]?.[column] ?? null,
              result.columns[column]?.typeName,
            ),
          )
          .join(", ")})`,
    );
    let head = "INSERT INTO";
    if (driver === "sqlite" && options.conflict === "ignore") {
      head = "INSERT OR IGNORE INTO";
    } else if (driver === "sqlite" && options.conflict === "update") {
      head = "INSERT OR REPLACE INTO";
    }
    let tail = "";
    if (driver === "mysql" && options.conflict === "update") {
      tail = ` ON DUPLICATE KEY UPDATE ${names
        .map((name) => `${name} = VALUES(${name})`)
        .join(", ")}`;
    } else if (driver === "postgres" && options.conflict === "ignore") {
      tail = " ON CONFLICT DO NOTHING";
    } else if (driver === "postgres" && options.conflict === "update") {
      tail = ` ON CONFLICT DO UPDATE SET ${names
        .map((name) => `${name} = EXCLUDED.${name}`)
        .join(", ")}`;
    }
    statements.push(
      `${head} ${qualifiedTable} (${names.join(", ")}) VALUES ${values.join(", ")}${tail};`,
    );
  }
  return statements.join("\n");
}

/**
 * 把结果集写成 UPDATE 语句（Navicat 的「复制为 → Update 语句」，手册 p90）。
 *
 * WHERE 用主键列定位行；调用方没给主键时用全部列定位（NULL 写 IS NULL），
 * 保证语句只命中原来那一行。SET 只写非主键列——改主键不是这个动作的语义。
 */
export function toUpdateSql(
  result: ResultSet,
  table: string,
  slice?: ResultSlice,
  driver = "",
  keyColumns: string[] = [],
): string {
  const { rows, columns } = sliceOf(result, slice);
  if (rows.length === 0 || columns.length === 0) return "";
  const qualifiedTable = table
    .split(".")
    .map((part) => quoteIdent(part, driver))
    .join(".");
  const keyIndexes = columns.filter((index) =>
    keyColumns.includes(result.columns[index]?.name ?? ""),
  );
  const whereIndexes = keyIndexes.length > 0 ? keyIndexes : columns;
  const setIndexes =
    keyIndexes.length > 0
      ? columns.filter((index) => !keyIndexes.includes(index))
      : columns;
  const statements: string[] = [];
  for (const row of rows) {
    const sets = setIndexes.map((index) => {
      const name = quoteIdent(
        result.columns[index].name || `column_${index + 1}`,
        driver,
      );
      return `${name} = ${sqlCell(
        result.rows[row]?.[index] ?? null,
        result.columns[index]?.typeName,
      )}`;
    });
    const where = whereIndexes.map((index) => {
      const name = quoteIdent(
        result.columns[index].name || `column_${index + 1}`,
        driver,
      );
      const cell = result.rows[row]?.[index] ?? null;
      return cell === null
        ? `${name} IS NULL`
        : `${name} = ${sqlCell(cell, result.columns[index]?.typeName)}`;
    });
    if (sets.length === 0) continue;
    statements.push(
      `UPDATE ${qualifiedTable} SET ${sets.join(", ")} WHERE ${where.join(" AND ")};`,
    );
  }
  return statements.join("\n");
}

/** 导出格式。 */
export type ExportFormat = "csv" | "json" | "xml" | "markdown";

/** 按格式生成文本。XLSX 是二进制，走后端，不在这里。 */
export function exportText(
  result: ResultSet,
  format: ExportFormat,
  slice?: ResultSlice,
  options: TextOptions = DEFAULT_TEXT_OPTIONS,
): string {
  switch (format) {
    case "csv":
      return toCsv(result, slice, options);
    case "json":
      return toJson(result, slice);
    case "xml":
      return toXml(result, slice);
    case "markdown":
      return toMarkdown(result, slice, options);
  }
}
