import { useMemo, useState } from "react";
import { save as saveDialog } from "../platform/dialog";
import { api } from "../api";
import {
  clearHistory,
  filterHistory,
  historyAsJson,
  listHistory,
  removeHistoryEntry,
  toggleHistoryFavorite,
  type HistoryEntry,
} from "../history";
import { t } from "../i18n";

type Props = {
  /** 把一条历史记录填回编辑器。 */
  onPick: (sql: string) => void;
  onClose: () => void;
};

function formatTime(at: number): string {
  const date = new Date(at);
  const pad = (value: number) => String(value).padStart(2, "0");
  return `${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(
    date.getHours(),
  )}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`;
}

/** 查询历史面板：搜索、按结果过滤、收藏、单条删除与导出。 */
export function HistoryPanel({ onPick, onClose }: Props) {
  const [version, setVersion] = useState(0);
  const [query, setQuery] = useState("");
  const [status, setStatus] = useState<"all" | "ok" | "failed">("all");
  const [favoriteOnly, setFavoriteOnly] = useState(false);

  const entries = useMemo(() => {
    void version;
    let result = filterHistory(listHistory(), query);
    if (status !== "all") {
      result = result.filter((entry) => entry.ok === (status === "ok"));
    }
    if (favoriteOnly) result = result.filter((entry) => entry.favorite);
    return result;
  }, [query, status, favoriteOnly, version]);

  async function exportHistory() {
    const path = await saveDialog({
      title: t("导出查询历史"),
      defaultPath: "tessera-history.json",
      filters: [{ name: "JSON", extensions: ["json"] }],
    });
    if (!path) return;
    await api.saveTextFile(path, historyAsJson(entries));
  }

  return (
    <div className="side-panel history-panel">
      <div className="side-panel-head">
        <strong>{t("查询历史")}</strong>
        <div className="side-panel-actions">
          <button
            className="btn btn-small"
            onClick={() => void exportHistory()}
            disabled={entries.length === 0}
            title={t("把当前筛选结果导出为 JSON")}
          >
            {t("导出")}</button>
          <button
            className="btn btn-small"
            onClick={() => {
              clearHistory();
              setVersion((value) => value + 1);
            }}
            disabled={entries.length === 0}
            title={t("清空未收藏的记录；收藏会保留")}
          >
            {t("清空")}</button>
          <button className="btn btn-small" onClick={onClose}>
            {t("关闭")}</button>
        </div>
      </div>
      <input
        className="side-panel-search"
        placeholder={t("搜索 SQL 或连接名")}
        value={query}
        onChange={(event) => setQuery(event.target.value)}
      />
      <div className="history-filters">
        <select
          value={status}
          onChange={(event) =>
            setStatus(event.target.value as "all" | "ok" | "failed")
          }
          title={t("按执行结果过滤")}
        >
          <option value="all">{t("全部结果")}</option>
          <option value="ok">{t("成功")}</option>
          <option value="failed">{t("失败")}</option>
        </select>
        <label className="search-check">
          <input
            type="checkbox"
            checked={favoriteOnly}
            onChange={(event) => setFavoriteOnly(event.target.checked)}
          />
          {t("只看收藏")}
        </label>
      </div>
      <div className="side-panel-list">
        {entries.length === 0 ? (
          <div className="side-panel-empty">{t("没有匹配的记录")}</div>
        ) : (
          entries.map((entry: HistoryEntry) => (
            <div
              key={entry.id}
              className={`history-item${entry.ok ? "" : " failed"}${
                entry.favorite ? " favorite" : ""
              }`}
            >
              <button
                className="history-main"
                onClick={() => onPick(entry.sql)}
                title={entry.sql}
              >
                <div className="history-item-head">
                  <span className="history-conn">{entry.connName}</span>
                  <span className="history-time">{formatTime(entry.at)}</span>
                </div>
                <div className="history-sql">{entry.sql.trim().slice(0, 200)}</div>
                <div className="history-meta">
                  {entry.ok ? t("成功") : t("失败")} · {entry.elapsedMs} ms
                  {entry.error ? ` · ${entry.error.slice(0, 60)}` : ""}
                </div>
              </button>
              <div className="history-actions">
                <button
                  className={`icon-btn history-star${entry.favorite ? " on" : ""}`}
                  title={entry.favorite ? t("取消收藏") : t("收藏")}
                  onClick={() => {
                    toggleHistoryFavorite(entry.id);
                    setVersion((value) => value + 1);
                  }}
                >
                  {entry.favorite ? "★" : "☆"}
                </button>
                <button
                  className="icon-btn"
                  title={t("删除这条记录")}
                  onClick={() => {
                    removeHistoryEntry(entry.id);
                    setVersion((value) => value + 1);
                  }}
                >
                  ×
                </button>
              </div>
            </div>
          ))
        )}
      </div>
    </div>
  );
}
