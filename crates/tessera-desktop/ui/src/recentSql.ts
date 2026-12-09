/**
 * 最近打开的 SQL 文件。
 *
 * 只存路径，不存内容；文件被删掉时在打开失败后移出列表。
 */

const STORAGE_KEY = "tessera.recentSql";
const MAX_ENTRIES = 10;

/** 把一条路径放到最前面并去重，最多保留 `MAX_ENTRIES` 条。 */
export function mergeRecent(list: string[], path: string): string[] {
  const text = path.trim();
  if (!text) return list;
  return [text, ...list.filter((item) => item !== text)].slice(0, MAX_ENTRIES);
}

/** 最近打开的文件，最近的在前。 */
export function listRecentSql(): string[] {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return [];
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    return parsed.filter((item): item is string => typeof item === "string");
  } catch {
    return [];
  }
}

function write(list: string[]): string[] {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(list));
  } catch {
    // 配额不足时只影响记忆，不影响打开。
  }
  return list;
}

/** 记住一次打开（或另存）。返回新的列表。 */
export function rememberSqlFile(path: string): string[] {
  return write(mergeRecent(listRecentSql(), path));
}

/** 文件打不开时从列表里移除。返回新的列表。 */
export function forgetSqlFile(path: string): string[] {
  return write(listRecentSql().filter((item) => item !== path));
}
