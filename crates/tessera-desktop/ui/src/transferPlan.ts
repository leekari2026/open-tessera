// 多表导出的纯逻辑：把对话框输入变成统一的 TransferSpec，并生成摘要。
import type { TransferCsvOptions, TransferFormat, TransferSpec } from "./types";
import { t } from "./i18n";

/** 默认文件名模板；后端支持 `{table}` / `{namespace}` / `{timestamp}`。 */
export const DEFAULT_EXPORT_TEMPLATE = "{table}";
/** 每张表默认最多导出的行数（与后端 `DEFAULT_MAX_ROWS` 一致）。 */
export const DEFAULT_EXPORT_MAX_ROWS = 100_000;

export type TableExportInput = {
  tables: string[];
  namespace: string | null;
  directory: string;
  format: TransferFormat;
  fileTemplate: string;
  maxRows: number;
  csv: TransferCsvOptions;
};

/** 构造「多表 → 目录」的 TransferSpec。 */
export function buildTableExportSpec(input: TableExportInput): TransferSpec {
  const template = input.fileTemplate.trim() || DEFAULT_EXPORT_TEMPLATE;
  return {
    producers: input.tables.map((table) => ({
      kind: "table",
      namespace: input.namespace,
      table,
    })),
    consumer: {
      kind: "directory",
      directory: input.directory.trim(),
      format: input.format,
      fileTemplate: template,
    },
    maxRows: input.maxRows > 0 ? input.maxRows : null,
    csv: input.csv,
  };
}

/** 导出配置的一句话摘要，用于对话框结果和任务列表。 */
export function transferSummary(spec: TransferSpec): string {
  const tables = spec.producers.filter((producer) => producer.kind === "table").length;
  const rows = spec.producers.filter((producer) => producer.kind === "rows").length;
  const consumer = spec.consumer;
  const target =
    consumer.kind === "directory"
      ? `${consumer.directory} (${consumer.format.toUpperCase()})`
      : consumer.kind === "file"
        ? consumer.path
        : consumer.kind === "table"
          ? consumer.table
          : t("数据库");
  if (tables > 0) {
    return t("导出 {0} 张表到 {1}", { 0: tables, 1: target });
  }
  if (rows > 0) {
    return t("导出当前结果到 {0}", { 0: target });
  }
  return t("导出到 {0}", { 0: target });
}
