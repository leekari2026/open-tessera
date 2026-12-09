/**
 * 分块结果集的本地缓存与拉取调度。
 *
 * 后端把大结果集存在 `ResultStore` 里，只发一个 `resultId`。前端按虚拟滚动的
 * 可视区间拉行，拉到的行累积在本地。这个模块负责三件事：
 *
 * 1. 按需拉取（`ensureRange`），已经有的区间不重复请求
 * 2. 去重（同一区间并发请求只发一次）
 * 3. 拼装成网格能直接渲染的行数组
 *
 * 不做的事：不做淘汰。后端有 LRU，前端只缓存当前活跃标签页的结果，
 * 标签页关闭时整块丢掉。
 */

import { invoke } from "./platform/core";
import type { Cell, ResultSet } from "./types";

/** 每块拉多少行。与后端 `MAX_ROWS_PER_CHUNK` 配合，这里只是期望值。 */
const CHUNK_ROWS = 500;

/** 可视区间前后各预取多少行，滚动时不至于白屏。 */
const PREFETCH_ROWS = 200;

/**
 * 结果集一打开就往后预取到这么多行（不阻塞渲染）。
 *
 * 只按可视区间拉的话，用户一按 End 或拖动滚动条，网格就得到处等网络；
 * 提前把前几千行填满，正常浏览几乎碰不到「加载中」。
 */
const WARMUP_ROWS = 2000;

type Chunk = {
  rows: Cell[][];
  count: number;
  hasMore: boolean;
  total: number;
};

type Entry = {
  connId: string;
  resultId: number;
  /** 已拉到的行，按顺序拼接。 */
  rows: Cell[][];
  total: number;
  hasMore: boolean;
  /** 正在进行的请求，避免同一区间重复拉。 */
  inflight: Promise<void> | null;
  /** 拉取失败的原因。 */
  error: string | null;
  /** 有新行到达时通知网格重渲染。 */
  listeners: Set<() => void>;
  /** 后台预热是否已经启动过。 */
  warmed: boolean;
};

const entries = new Map<number, Entry>();

/** 注册一个分块结果集。收到 `resultReady` 事件时调用。 */
export function registerChunked(connId: string, resultId: number, total: number): void {
  entries.set(resultId, {
    connId,
    resultId,
    rows: [],
    total,
    hasMore: total > 0,
    inflight: null,
    error: null,
    listeners: new Set(),
    warmed: false,
  });
}

/**
 * 订阅某个结果集的数据变化。
 *
 * 网格用它替代「拉完就无条件 setState」：只有真的来了新行才重渲染，
 * 否则每次 effect 都触发一次 setState 会把渲染拖成死循环。
 */
export function subscribeChunked(resultId: number, listener: () => void): () => void {
  const entry = entries.get(resultId);
  if (!entry) return () => {};
  entry.listeners.add(listener);
  return () => {
    entry.listeners.delete(listener);
  };
}

/**
 * 后台把前 `WARMUP_ROWS` 行填进来。
 *
 * 打开结果集时调用一次，不阻塞首屏：首屏只渲染可视区，预热在后台补齐，
 * 用户往下滚时大部分行已经在本地了。
 */
export function warmup(resultId: number): void {
  const entry = entries.get(resultId);
  if (!entry || entry.warmed) return;
  entry.warmed = true;
  const target = Math.min(entry.total, WARMUP_ROWS);
  if (target <= 0) return;
  void ensureRange(resultId, 0, target - 1);
}

/** 丢弃一个分块结果集，并通知后端释放内存。 */
export function releaseChunked(connId: string, resultId: number): void {
  if (!entries.delete(resultId)) return;
  void invoke("release_result", { connId, resultId }).catch(() => {
    // 释放失败不影响前端：后端还有 LRU 兜底。
  });
}

/**
 * 释放一个结果集（内联或分块）并通知后端。
 *
 * 内联结果的行虽然已经随事件到了前端，后端为了支持回取完整单元格也存了一份；
 * 标签页关闭、重新执行或翻页替换掉旧结果时调用。
 */
export function releaseResult(connId: string, result: ResultSet | undefined): void {
  if (!result) return;
  if (result.chunked) {
    releaseChunked(connId, result.chunked.resultId);
    return;
  }
  const resultId = result.resultId;
  if (resultId === undefined) return;
  void invoke("release_result", { connId, resultId }).catch(() => {
    // 同上：后端有 LRU 兜底。
  });
}

/** 清空某个连接的全部缓存（断开连接时调用）。 */
export function clearConnection(connId: string): void {
  for (const [id, entry] of entries) {
    if (entry.connId === connId) entries.delete(id);
  }
}

/** 已经拉到本地的行数。 */
export function loadedRows(resultId: number): number {
  return entries.get(resultId)?.rows.length ?? 0;
}

/** 已经拉到本地的行。复制 / 查找只能看到这部分。 */
export function chunkRows(resultId: number): Cell[][] {
  return entries.get(resultId)?.rows ?? [];
}

/** 结果集当前的错误（如果有）。 */
export function chunkError(resultId: number): string | null {
  return entries.get(resultId)?.error ?? null;
}

/**
 * 这个结果集还能不能再往下取。
 *
 * 网格用它决定没取到的行画骨架条还是留空：拉完了或出错了，
 * 骨架条就该停，否则会一直转下去。
 */
export function chunkPending(resultId: number): boolean {
  const entry = entries.get(resultId);
  if (!entry) return false;
  return entry.hasMore && !entry.error;
}

/**
 * 确保 `[start, end)` 区间的行已经在本地。
 *
 * 缺口在尾部时继续往后拉，直到覆盖 `end` 或没有更多行。
 * 已经覆盖的区间直接返回，不发请求。
 *
 * 返回**本次是否真的拉到了新行**。调用方据此决定要不要重渲染：
 * 无脑每次都刷会把网格拖进「拉取 → 重渲染 → 再拉取」的死循环。
 */
export async function ensureRange(
  resultId: number,
  start: number,
  end: number,
): Promise<boolean> {
  const entry = entries.get(resultId);
  if (!entry || entry.error) return false;

  const target = end + PREFETCH_ROWS;
  // 已经有足够多的行，且请求的起点在已拉范围内。
  if (entry.rows.length >= target && start < entry.rows.length) return false;
  if (!entry.hasMore) return false;

  // 同一时刻只发一个请求；后到的调用等前一个完成再判断是否还缺。
  if (entry.inflight) {
    await entry.inflight;
    return ensureRange(resultId, start, end);
  }

  const before = entry.rows.length;
  entry.inflight = (async () => {
    try {
      while (entry.hasMore && entry.rows.length < target) {
        const chunk = await invoke<Chunk>("result_rows", {
          connId: entry.connId,
          resultId: entry.resultId,
          offset: entry.rows.length,
          limit: CHUNK_ROWS,
        });
        entry.rows.push(...chunk.rows);
        entry.hasMore = chunk.hasMore;
        entry.total = chunk.total;
        // 后端返回空块但说还有更多，说明状态不一致，停下来避免死循环。
        if (chunk.count === 0) {
          entry.hasMore = false;
          break;
        }
      }
      // 有新行才通知：无变化的重渲染会让网格反复触发拉取。
      if (entry.rows.length > before) {
        for (const listener of entry.listeners) listener();
      }
    } catch (error) {
      entry.error = String(error);
      entry.hasMore = false;
      // 出错也要通知：网格得把骨架条换成错误态，否则会一直转下去。
      for (const listener of entry.listeners) listener();
    } finally {
      entry.inflight = null;
    }
  })();

  await entry.inflight;
  return entry.rows.length > before;
}

/**
 * 取一段行用于渲染。
 *
 * 返回的数组长度等于 `[start, end)`，没拉到的位置填 `null` 行，
 * 网格据此渲染骨架。
 */
export function sliceRows(resultId: number, start: number, end: number): Cell[][] | null {
  const entry = entries.get(resultId);
  if (!entry) return null;
  const out: Cell[][] = [];
  for (let i = start; i < end; i += 1) {
    out.push(entry.rows[i] ?? []);
  }
  return out;
}

/**
 * 取单个单元格。
 *
 * 网格逐格渲染时用这个，不要用 `sliceRows(id, row, row + 1)`：
 * 后者每格都新建一个数组，一屏几百格就是几百次无谓分配。
 */
export function cellValueAt(
  resultId: number,
  row: number,
  col: number,
): Cell | undefined {
  return entries.get(resultId)?.rows[row]?.[col];
}

/**
 * 把分块结果全部拉到本地。
 *
 * 导出前调用：分块结果只缓存了滚动过的部分，直接导出会少数据。
 * 非分块结果直接返回它的 `rows`。
 */
export async function collectAllRows(
  result: import("./types").ResultSet,
): Promise<import("./types").Cell[][]> {
  if (!result.chunked) return result.rows;
  const { resultId, total } = result.chunked;
  // 拉到 total 为止；`ensureRange` 会一直请求到没有更多数据。
  await ensureRange(resultId, 0, Math.max(0, total - 1));
  const entry = entries.get(resultId);
  if (!entry) return result.rows;
  if (entry.error) throw new Error(entry.error);
  return entry.rows;
}
