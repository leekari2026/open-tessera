/**
 * MongoDB 集合概要的展示与索引语句生成（纯函数）。
 *
 * 后端只给数字和索引结构，格式化放在这里，便于 `npm run check` 覆盖。
 */

import type { SchemaIndex } from "./types";

/** 大小显示：后端给字节数，这里只用 ASCII 单位，避免界面语言影响测试。 */
export function formatByteSize(bytes: number | null | undefined): string {
  if (bytes === null || bytes === undefined) return "—";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  if (bytes < 1024 * 1024 * 1024) {
    return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
  }
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}

/** 文档数：千位分隔；未知时给破折号。 */
export function formatDocumentCount(count: number | null | undefined): string {
  if (count === null || count === undefined) return "—";
  return String(Math.trunc(count)).replace(/\B(?=(\d{3})+(?!\d))/g, ",");
}

/**
 * 索引字段的一行说明：`email`、`created_at DESC`、`title (text)`。
 *
 * Mongo 的文本 / 地理索引在字段值位置放的是索引类型，不是方向。
 */
export function indexColumnText(index: SchemaIndex): string {
  const kind = indexKind(index);
  return index.columns
    .map((column) =>
      kind
        ? `${column.name} (${kind})`
        : column.descending
          ? `${column.name} DESC`
          : column.name,
    )
    .join(", ");
}

/** 索引类型：`text` / `2dsphere` 等；普通 B 树返回 null。 */
export function indexKind(index: SchemaIndex): string | null {
  const method = (index.method ?? "").trim();
  if (!method || method === "btree") return null;
  return method;
}

/**
 * 生成 `createIndex` 语句，供「复制创建语句」使用。
 *
 * 只生成查看用的等价语句，不在这里执行；改索引仍走命令框。
 */
export function indexCreateStatement(
  collection: string,
  index: SchemaIndex,
): string {
  const kind = indexKind(index);
  const keys: Record<string, number | string> = {};
  for (const column of index.columns) {
    keys[column.name] = kind ?? (column.descending ? -1 : 1);
  }
  const options: Record<string, unknown> = { name: index.name };
  if (index.unique) options.unique = true;
  if (index.predicate) {
    try {
      options.partialFilterExpression = JSON.parse(index.predicate);
    } catch {
      // 后端给的是 JSON 文本；解析失败就忽略条件，不生成半截语句。
    }
  }
  return `db.getCollection(${JSON.stringify(collection)}).createIndex(${JSON.stringify(
    keys,
  )}, ${JSON.stringify(options)})`;
}

/** 一次复制全部索引的脚本，每行一条。 */
export function allIndexStatements(
  collection: string,
  indexes: SchemaIndex[],
): string {
  return indexes
    .map((index) => indexCreateStatement(collection, index))
    .join("\n");
}
