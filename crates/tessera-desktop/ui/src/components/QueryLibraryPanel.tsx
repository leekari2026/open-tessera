import { useCallback, useEffect, useMemo, useState } from "react";
import { invoke } from "../platform/core";
import { t } from "../i18n";

/** 一条保存的查询。字段与后端 `SavedQuery` 对齐。 */
export type SavedQuery = {
  id: string;
  name: string;
  sql: string;
  folder: string | null;
  favorite: boolean;
  connId: string | null;
  namespace: string | null;
  createdAt: number;
  updatedAt: number;
};

type Props = {
  /** 把查询填回编辑器。 */
  onPick: (sql: string) => void;
  /** 当前编辑器的内容，用于「保存当前查询」。 */
  currentSql: string;
  /** 当前标签页的连接，保存时一并记录。 */
  connId: string | null;
  namespace: string | null;
  onClose: () => void;
};

/**
 * 查询库面板：保存的查询 + 收藏夹 + 文件夹。
 *
 * 与查询历史的区别：历史是自动流水，这里全是用户主动保存的东西。
 */
export function QueryLibraryPanel({
  onPick,
  currentSql,
  connId,
  namespace,
  onClose,
}: Props) {
  const [queries, setQueries] = useState<SavedQuery[]>([]);
  const [search, setSearch] = useState("");
  const [activeFolder, setActiveFolder] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const reload = useCallback(async () => {
    try {
      const list = await invoke<SavedQuery[]>("list_queries");
      setQueries(list);
      setError(null);
    } catch (err) {
      setError(String(err));
    }
  }, []);

  useEffect(() => {
    void reload();
  }, [reload]);

  /** 保存当前编辑器内容。名字用第一条注释或首行推断，用户可以改。 */
  const saveCurrent = useCallback(async () => {
    const sql = currentSql.trim();
    if (!sql) {
      setError(t("编辑器是空的，没有可保存的内容"));
      return;
    }
    const name = suggestName(sql);
    setBusy(true);
    try {
      await invoke("save_query", {
        input: { id: null, name, sql, folder: activeFolder, connId, namespace },
      });
      await reload();
      setError(null);
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }, [currentSql, activeFolder, connId, namespace, reload]);

  const folders = useMemo(() => {
    const set = new Set<string>();
    for (const query of queries) {
      if (query.folder) set.add(query.folder);
    }
    return Array.from(set).sort();
  }, [queries]);

  const visible = useMemo(() => {
    const needle = search.trim().toLowerCase();
    return queries.filter((query) => {
      if (activeFolder !== null && query.folder !== activeFolder) return false;
      if (!needle) return true;
      return (
        query.name.toLowerCase().includes(needle) ||
        query.sql.toLowerCase().includes(needle)
      );
    });
  }, [queries, search, activeFolder]);

  const toggleFavorite = async (id: string) => {
    try {
      await invoke("toggle_query_favorite", { id });
      await reload();
    } catch (err) {
      setError(String(err));
    }
  };

  const remove = async (id: string) => {
    try {
      await invoke("delete_query", { id });
      await reload();
    } catch (err) {
      setError(String(err));
    }
  };

  const rename = async (query: SavedQuery) => {
    const name = window.prompt(t("查询名"), query.name);
    if (name === null) return;
    const trimmed = name.trim();
    if (!trimmed) return;
    try {
      await invoke("rename_query", { id: query.id, name: trimmed });
      await reload();
    } catch (err) {
      setError(String(err));
    }
  };

  /** 把查询移到某个文件夹；传 null 表示移出分组。 */
  const moveTo = async (query: SavedQuery, folder: string | null) => {
    try {
      await invoke("move_query", { id: query.id, folder });
      await reload();
    } catch (err) {
      setError(String(err));
    }
  };

  return (
    <div className="side-panel">
      <div className="side-panel-head">
        <strong>{t("查询库")}</strong>
        <div className="side-panel-actions">
          <button
            className="btn btn-small"
            onClick={() => void saveCurrent()}
            disabled={busy || !currentSql.trim()}
            title={t("把当前编辑器的 SQL 存进查询库")}
          >
            {t("保存当前")}</button>
          <button className="btn btn-small" onClick={onClose}>
            {t("关闭")}</button>
        </div>
      </div>

      <input
        className="side-panel-search"
        placeholder={t("搜索名称或 SQL")}
        value={search}
        onChange={(event) => setSearch(event.target.value)}
      />

      <div className="query-folders">
          <button
            className={`query-folder${activeFolder === null ? " active" : ""}`}
            onClick={() => setActiveFolder(null)}
          >
            {t("全部")}</button>
          <button
            className="query-folder"
            onClick={() => {
              const name = window.prompt(t("新建文件夹"));
              const trimmed = name?.trim();
              if (!trimmed) return;
              // 文件夹由查询的 folder 字段体现，没有独立的文件夹表。
              // 新建后切到该文件夹，用户接下来用每行的下拉把查询移进来。
              setActiveFolder(trimmed);
            }}
            title={t("新建文件夹（把查询移进去即生效）")}
          >
            {t("＋ 文件夹")}</button>
          {folders.map((folder) => (
            <button
              key={folder}
              className={`query-folder${activeFolder === folder ? " active" : ""}`}
              onClick={() => setActiveFolder(folder)}
            >
              {folder}
            </button>
          ))}
        </div>

      {error ? <div className="side-panel-error">{error}</div> : null}

      <div className="side-panel-list">
        {visible.length === 0 ? (
          <div className="side-panel-empty">
            {queries.length === 0 ? t("还没有保存的查询") : t("没有匹配的查询")}
          </div>
        ) : (
          visible.map((query) => (
            <div key={query.id} className="query-item">
              <div className="query-item-head">
                <button
                  className={`query-star${query.favorite ? " on" : ""}`}
                  onClick={() => void toggleFavorite(query.id)}
                  title={query.favorite ? t("取消收藏") : t("收藏")}
                >
                  {query.favorite ? "★" : "☆"}
                </button>
                <button
                  className="query-name"
                  onClick={() => onPick(query.sql)}
                  title={query.sql.slice(0, 200)}
                >
                  {query.name}
                </button>
              </div>
              <div className="query-preview">{firstLine(query.sql)}</div>
              <div className="query-item-foot">
                {query.folder ? (
                  <span className="query-tag">{query.folder}</span>
                ) : null}
                <span className="query-time">{formatTime(query.updatedAt)}</span>
                <select
                  className="query-folder-select"
                  value={query.folder ?? ""}
                  onChange={(event) =>
                    void moveTo(query, event.target.value || null)
                  }
                  title={t("移动到文件夹")}
                >
                  <option value="">{t("未分组")}</option>
                  {folders.map((folder) => (
                    <option key={folder} value={folder}>
                      {folder}
                    </option>
                  ))}
                </select>
                <button className="link-btn" onClick={() => void rename(query)}>
                  {t("改名")}</button>
                <button className="link-btn danger" onClick={() => void remove(query.id)}>
                  {t("删除")}</button>
              </div>
            </div>
          ))
        )}
      </div>
    </div>
  );
}

/** 从 SQL 猜一个名字：优先第一条注释，否则第一行截断。 */
function suggestName(sql: string): string {
  const first = sql.split("\n").find((line) => line.trim().length > 0) ?? "";
  const comment = first.match(/^\s*--\s*(.+)$/);
  if (comment) return comment[1].trim().slice(0, 60);
  return first.trim().slice(0, 60) || t("未命名查询");
}

function firstLine(sql: string): string {
  const line = sql.split("\n").find((item) => item.trim().length > 0) ?? "";
  return line.trim().slice(0, 100);
}

function formatTime(at: number): string {
  if (!at) return "";
  const date = new Date(at);
  const pad = (value: number) => String(value).padStart(2, "0");
  return `${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
}
