/**
 * 启动时恢复上次打开的查询标签页。
 *
 * 只恢复查询页（表数据页需要重新取数，启动时恢复反而会连一串库）。
 * SQL 文本超过 1 MB 的标签页不保存文本，避免把 localStorage 撑爆。
 */

import type { Tab } from "./types";

/** 一条可恢复的标签页。 */
export type RestoredTab = {
  connId: string;
  title: string;
  sql: string;
  queryNamespace: string | null;
  path?: string;
};

const STORAGE_KEY = "tessera.openTabs";
const MAX_SQL_CHARS = 1024 * 1024;

/** 从当前标签页里挑出可以恢复的部分（纯函数，便于自检）。 */
export function snapshotTabs(tabs: Tab[]): RestoredTab[] {
  return tabs
    .filter(
      (tab) =>
        tab.kind === "query" &&
        tab.sql.trim().length > 0 &&
        tab.sql.length <= MAX_SQL_CHARS,
    )
    .map((tab) => ({
      connId: tab.connId,
      title: tab.title,
      sql: tab.sql,
      queryNamespace: tab.queryNamespace ?? null,
      path: tab.path,
    }));
}

export function saveTabs(tabs: Tab[]): void {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(snapshotTabs(tabs)));
  } catch {
    // 配额不足时放弃本次快照，不影响使用。
  }
}

export function loadTabs(): RestoredTab[] {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return [];
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    return parsed.filter((item): item is RestoredTab => {
      if (typeof item !== "object" || item === null) return false;
      const candidate = item as Partial<RestoredTab>;
      return (
        typeof candidate.connId === "string" &&
        typeof candidate.title === "string" &&
        typeof candidate.sql === "string"
      );
    });
  } catch {
    return [];
  }
}

export function clearTabs(): void {
  try {
    localStorage.removeItem(STORAGE_KEY);
  } catch {
    // 忽略。
  }
}
