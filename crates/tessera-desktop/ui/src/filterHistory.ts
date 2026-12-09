/**
 * 表数据页的筛选历史。
 *
 * 按「连接 + 库 / 模式 + 表」保存最近用过的 WHERE 条件，换回来时可以直接选。
 * 存在 localStorage 里，和查询历史一样属于本地数据。
 */

const STORAGE_KEY = "tessera.filterHistory";
const MAX_ENTRIES = 20;

/** 一条筛选历史归属的对象。 */
export type FilterKey = {
  connId: string;
  namespace: string | null;
  table: string;
};

function keyOf(key: FilterKey): string {
  return `${key.connId}\u0000${key.namespace ?? ""}\u0000${key.table}`;
}

type Stored = Record<string, string[]>;

function read(): Stored {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return {};
    const parsed: unknown = JSON.parse(raw);
    if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) {
      return {};
    }
    const out: Stored = {};
    for (const [id, value] of Object.entries(parsed as Record<string, unknown>)) {
      if (Array.isArray(value)) {
        out[id] = value.filter((item): item is string => typeof item === "string");
      }
    }
    return out;
  } catch {
    return {};
  }
}

function write(all: Stored): void {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(all));
  } catch {
    // 配额不足时放弃本次记忆，不影响筛选本身。
  }
}

/** 把一条筛选放到最前面并去重，最多保留 `MAX_ENTRIES` 条。 */
export function mergeFilterHistory(
  existing: string[],
  filter: string,
): string[] {
  const text = filter.trim();
  if (!text) return existing;
  return [text, ...existing.filter((item) => item !== text)].slice(0, MAX_ENTRIES);
}

/** 某张表用过的筛选条件，最近的在前。 */
export function listFilterHistory(key: FilterKey): string[] {
  return read()[keyOf(key)] ?? [];
}

/** 记住一次筛选。相同条件会挪到最前面。 */
export function rememberFilter(key: FilterKey, filter: string): void {
  const text = filter.trim();
  if (!text) return;
  const all = read();
  const id = keyOf(key);
  all[id] = mergeFilterHistory(all[id] ?? [], text);
  write(all);
}
