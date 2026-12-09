/**
 * 查询历史。
 *
 * 只在本地内存 + localStorage 保存；不联网、不写配置文件之外的路径。
 * 每条记录保留 SQL、连接、耗时、影响行数与成功/失败。
 */

export type HistoryEntry = {
  id: string;
  /** 执行时间（毫秒时间戳）。 */
  at: number;
  connName: string;
  driver: string;
  sql: string;
  elapsedMs: number;
  /** 结果行数；非查询语句为 0。 */
  rows: number;
  /** 影响行数；查询语句为 0。 */
  affected: number;
  ok: boolean;
  error?: string;
  /** 收藏：常用 SQL 置顶保留，清空历史前需要单独取消收藏。 */
  favorite?: boolean;
};

const STORAGE_KEY = "tessera.history";
/** 上限：超出后丢弃最旧的记录。 */
const MAX_ENTRIES = 500;

let cache: HistoryEntry[] | null = null;

function read(): HistoryEntry[] {
  if (cache) return cache;
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) {
      cache = [];
      return cache;
    }
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) {
      cache = [];
      return cache;
    }
    cache = parsed.filter((item): item is HistoryEntry => {
      if (typeof item !== "object" || item === null) return false;
      const candidate = item as Partial<HistoryEntry>;
      return (
        typeof candidate.id === "string" &&
        typeof candidate.sql === "string" &&
        typeof candidate.at === "number"
      );
    });
    return cache;
  } catch {
    cache = [];
    return cache;
  }
}

function write(entries: HistoryEntry[]): void {
  cache = entries;
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(entries));
  } catch {
    // 配额不足时仅保留内存副本。
  }
}

/** 最近的记录在前。 */
export function listHistory(): HistoryEntry[] {
  return read().slice().sort((left, right) => right.at - left.at);
}

export function appendHistory(entry: Omit<HistoryEntry, "id" | "at">): HistoryEntry {
  const record: HistoryEntry = {
    ...entry,
    id: `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`,
    at: Date.now(),
  };
  const entries = read();
  entries.push(record);
  // 超限时从最旧开始裁剪。
  const trimmed =
    entries.length > MAX_ENTRIES
      ? entries.sort((left, right) => left.at - right.at).slice(entries.length - MAX_ENTRIES)
      : entries;
  write(trimmed);
  return record;
}

export function clearHistory(): void {
  // 收藏的记录不清：它们是用户主动保留的常用 SQL。要彻底清空需先取消收藏。
  write(read().filter((entry) => entry.favorite));
}

/** 删除一条历史记录。 */
export function removeHistoryEntry(id: string): void {
  write(read().filter((entry) => entry.id !== id));
}

/** 切换收藏状态；返回切换后的值。 */
export function toggleHistoryFavorite(id: string): boolean {
  let next = false;
  write(
    read().map((entry) => {
      if (entry.id !== id) return entry;
      next = !entry.favorite;
      return { ...entry, favorite: next };
    }),
  );
  return next;
}

/** 导出为 JSON 文本（含 SQL、连接、耗时与错误），用于备份或分享。 */
export function historyAsJson(entries: HistoryEntry[]): string {
  return JSON.stringify(entries, null, 2);
}

/** 按关键字过滤（不区分大小写，匹配 SQL 与连接名）。 */
export function filterHistory(entries: HistoryEntry[], query: string): HistoryEntry[] {
  const needle = query.trim().toLowerCase();
  if (!needle) return entries;
  return entries.filter(
    (entry) =>
      entry.sql.toLowerCase().includes(needle) ||
      entry.connName.toLowerCase().includes(needle),
  );
}

/** 一次执行结束时拿到的真实数据（来自 queryDone 事件和结果事件）。 */
export type ExecutionOutcome = {
  /** 这次执行取回的总行数。 */
  rows: number;
  /** 服务端返回的影响行数。 */
  affected: number;
  /** 执行耗时，来自会话线程，不是命令投递的耗时。 */
  elapsedMs: number;
  /** 失败原因；执行成功时不传。取消时传「已停止」。 */
  error?: string;
};

/**
 * 由一次执行的结果生成历史记录（不含 id 与时间，由 appendHistory 补）。
 *
 * 单独抽出来是为了让字段映射有自检覆盖：以前这里固定写 0，
 * 记录的行数和耗时都是假的。
 */
export function historyEntryFromExecution(
  base: Pick<HistoryEntry, "connName" | "driver" | "sql">,
  outcome: ExecutionOutcome,
): Omit<HistoryEntry, "id" | "at"> {
  const rows = Number.isFinite(outcome.rows) ? Math.max(0, Math.round(outcome.rows)) : 0;
  const affected = Number.isFinite(outcome.affected)
    ? Math.max(0, Math.round(outcome.affected))
    : 0;
  const elapsedMs = Number.isFinite(outcome.elapsedMs)
    ? Math.max(0, Math.round(outcome.elapsedMs))
    : 0;
  return {
    ...base,
    rows,
    affected,
    elapsedMs,
    ok: outcome.error === undefined,
    error: outcome.error,
  };
}
