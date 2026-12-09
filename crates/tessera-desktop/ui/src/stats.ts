// 对象统计的显示格式化（纯函数，供对象列表/自检使用）。
//
// 与 scriptImport.formatBytes 的区别：这里对 null/undefined 返回空串
// （对象列表里“读不到大小”要留空，而不是显示 0 B）。

/** 字节数转人类可读（B/KB/MB/GB/TB），保留一位小数；null/undefined 返回空串。 */
export function formatSize(bytes: number | null | undefined): string {
  if (bytes === null || bytes === undefined || !Number.isFinite(bytes) || bytes < 0) {
    return "";
  }
  if (bytes < 1024) return `${Math.round(bytes)} B`;
  const units = ["KB", "MB", "GB", "TB", "PB"];
  let value = bytes / 1024;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  const text = value >= 100 ? Math.round(value).toString() : value.toFixed(1);
  return `${text} ${units[unit]}`;
}

/** 行数转千分位；null/undefined 返回空串。 */
export function formatRows(rows: number | null | undefined): string {
  if (rows === null || rows === undefined || !Number.isFinite(rows) || rows < 0) {
    return "";
  }
  return Math.round(rows).toLocaleString();
}

/** 大小 + 索引 + 行数的组合标题（tooltip 用）。 */
export function statTitle(
  sizeBytes: number | null | undefined,
  indexBytes: number | null | undefined,
  rows: number | null | undefined,
): string {
  const parts: string[] = [];
  const size = formatSize(sizeBytes);
  if (size) parts.push(`大小 ${size}`);
  const index = formatSize(indexBytes);
  if (index) parts.push(`索引 ${index}`);
  const rowCount = formatRows(rows);
  if (rowCount) parts.push(`约 ${rowCount} 行`);
  return parts.join(" · ");
}
