import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "../platform/core";
import { t } from "../i18n";

/** 搜索范围。与后端 `SearchScope` 对齐。 */
export type SearchScope = "names" | "data" | "both";

/** 对象名匹配方式。与后端 `SearchMatchMode` 对齐。 */
export type SearchMatchMode = "contains" | "prefix";

/** 对象类型筛选。 */
export type SearchKinds = {
  tables: boolean;
  views: boolean;
  columns: boolean;
};

type SearchResponse = { hits: SearchHit[]; truncated: boolean };

/** 一条命中。与后端 `SearchHit` 对齐（tagged by `kind`）。 */
export type SearchHit =
  | { kind: "table"; name: string; tableKind: string; matched: string }
  | {
      kind: "column";
      table: string;
      name: string;
      typeName: string | null;
      matched: string;
    }
  | {
      kind: "row";
      table: string;
      column: string;
      key: string | null;
      preview: string;
    };

type Props = {
  connId: string;
  /** 当前库；搜索数据时作为范围。 */
  namespace: string | null;
  /** 该库的全部表，用于选择数据搜索范围。 */
  tables: { name: string; kind: string }[];
  /** 打开一张表的数据页。 */
  onOpenTable: (table: string) => void;
  onClose: () => void;
};

/**
 * 全局搜索面板。
 *
 * 分两层：对象名在内存里匹配（毫秒级），数据内容生成 SQL 查库。
 * 数据搜索必须显式选表——全库 LIKE 扫描在大库上是灾难。
 */
export function SearchPanel({
  connId,
  namespace,
  tables,
  onOpenTable,
  onClose,
}: Props) {
  const [query, setQuery] = useState("");
  const [scope, setScope] = useState<SearchScope>("names");
  const [caseSensitive, setCaseSensitive] = useState(false);
  const [matchMode, setMatchMode] = useState<SearchMatchMode>("contains");
  const [kinds, setKinds] = useState<SearchKinds>({
    tables: true,
    views: true,
    columns: true,
  });
  const [selectedTables, setSelectedTables] = useState<Set<string>>(new Set());
  const [hits, setHits] = useState<SearchHit[]>([]);
  const [truncated, setTruncated] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const timer = useRef<number | null>(null);

  /** 防抖 250ms：打字时不要每次都查库。 */
  const run = useCallback(
    (
      text: string,
      nextScope: SearchScope,
      selected: Set<string>,
      nextMatch: SearchMatchMode,
      nextKinds: SearchKinds,
    ) => {
      if (timer.current !== null) window.clearTimeout(timer.current);
      timer.current = window.setTimeout(() => {
        const trimmed = text.trim();
        if (!trimmed) {
          setHits([]);
          setTruncated(false);
          return;
        }
        setBusy(true);
        void invoke<SearchResponse>("search", {
          connId,
          request: {
            query: trimmed,
            scope: nextScope,
            tables: Array.from(selected),
            rowsPerTable: 20,
            caseSensitive,
            matchMode: nextMatch,
            kinds: nextKinds,
            limit: 100,
          },
        })
          .then((found) => {
            setHits(found.hits);
            setTruncated(found.truncated);
            setError(null);
          })
          .catch((cause) => setError(String(cause)))
          .finally(() => setBusy(false));
      }, 250);
    },
    [connId, caseSensitive],
  );

  useEffect(() => {
    run(query, scope, selectedTables, matchMode, kinds);
  }, [query, scope, selectedTables, matchMode, kinds, run]);

  /** 按类型分组，便于扫读。 */
  const grouped = useMemo(() => {
    const tables = hits.filter(
      (hit): hit is Extract<SearchHit, { kind: "table" }> => hit.kind === "table",
    );
    const columns = hits.filter(
      (hit): hit is Extract<SearchHit, { kind: "column" }> => hit.kind === "column",
    );
    const rows = hits.filter(
      (hit): hit is Extract<SearchHit, { kind: "row" }> => hit.kind === "row",
    );
    return { tables, columns, rows };
  }, [hits]);

  const toggleTable = (name: string) => {
    setSelectedTables((previous) => {
      const next = new Set(previous);
      if (next.has(name)) next.delete(name);
      else next.add(name);
      return next;
    });
  };

  const needsData = scope === "data" || scope === "both";

  return (
    <div className="side-panel">
      <div className="side-panel-head">
        <strong>{t("全局搜索")}</strong>
        <button className="btn btn-small" onClick={onClose}>
          {t("关闭")}</button>
      </div>

      <input
        className="side-panel-search"
        placeholder={t("搜索表、列、数据…")}
        value={query}
        autoFocus
        onChange={(event) => setQuery(event.target.value)}
      />

      <div className="search-options">
        <select
          value={scope}
          onChange={(event) => setScope(event.target.value as SearchScope)}
        >
          <option value="names">{t("只搜对象名")}</option>
          <option value="data">{t("只搜数据")}</option>
          <option value="both">{t("两者都搜")}</option>
        </select>
        <label className="search-check">
          <input
            type="checkbox"
            checked={caseSensitive}
            onChange={(event) => setCaseSensitive(event.target.checked)}
          />
          {t("区分大小写")}</label>
        <select
          value={matchMode}
          onChange={(event) => setMatchMode(event.target.value as SearchMatchMode)}
          title={t("匹配方式")}
        >
          <option value="contains">{t("包含")}</option>
          <option value="prefix">{t("开头是")}</option>
        </select>
      </div>

      {scope !== "data" ? (
        <div className="search-options">
          <span className="search-options-label">{t("对象类型")}</span>
          {(
            [
              ["tables", t("表")],
              ["views", t("视图")],
              ["columns", t("列")],
            ] as const
          ).map(([key, label]) => (
            <label key={key} className="search-check">
              <input
                type="checkbox"
                checked={kinds[key]}
                onChange={(event) =>
                  setKinds((previous) => ({
                    ...previous,
                    [key]: event.target.checked,
                  }))
                }
              />
              {label}
            </label>
          ))}
        </div>
      ) : null}

      {needsData ? (
        <div className="search-tables">
          <div className="search-tables-head">
            {t("数据搜索范围（已选")}{" "}{selectedTables.size} {t("张）")}</div>
          <div className="search-table-list">
            {tables
              .filter((table) => table.kind === "table")
              .map((table) => (
                <label key={table.name} className="search-table-item">
                  <input
                    type="checkbox"
                    checked={selectedTables.has(table.name)}
                    onChange={() => toggleTable(table.name)}
                  />
                  {table.name}
                </label>
              ))}
          </div>
        </div>
      ) : null}

      {error ? <div className="side-panel-error">{error}</div> : null}
      {busy ? <div className="search-busy">{t("搜索中…")}</div> : null}
      {truncated ? (
        <div className="search-busy">
          {t("结果超过 100 条，只显示前 100 条；请缩小搜索范围。")}
        </div>
      ) : null}

      <div className="side-panel-list">
        {!busy && hits.length === 0 && query.trim() ? (
          <div className="side-panel-empty">{t("没有匹配")}</div>
        ) : null}

        {grouped.tables.length > 0 ? (
          <div className="search-group">
            <div className="search-group-head">{t("表与视图（")}{grouped.tables.length}）</div>
            {grouped.tables.map((hit) => (
              <button
                key={`t-${hit.name}`}
                className="search-hit"
                onClick={() => onOpenTable(hit.name)}
              >
                <span className="search-hit-icon">
                  {hit.tableKind === "view" ? "◫" : "▤"}
                </span>
                <span className="search-hit-name">{hit.name}</span>
                {hit.matched === "comment" ? (
                  <span className="user-tag">{t("注释命中")}</span>
                ) : null}
              </button>
            ))}
          </div>
        ) : null}

        {grouped.columns.length > 0 ? (
          <div className="search-group">
            <div className="search-group-head">{t("列（")}{grouped.columns.length}）</div>
            {grouped.columns.map((hit) => (
              <button
                key={`c-${hit.table}.${hit.name}`}
                className="search-hit"
                onClick={() => onOpenTable(hit.table)}
              >
                <span className="search-hit-icon">▥</span>
                <span className="search-hit-name">{hit.name}</span>
                <span className="search-hit-meta">
                  {hit.table}
                  {hit.typeName ? ` · ${hit.typeName}` : ""}
                </span>
              </button>
            ))}
          </div>
        ) : null}

        {grouped.rows.length > 0 ? (
          <div className="search-group">
            <div className="search-group-head">{t("数据（")}{grouped.rows.length}）</div>
            {grouped.rows.map((hit, index) => (
              <button
                key={`r-${hit.table}-${index}`}
                className="search-hit"
                onClick={() => onOpenTable(hit.table)}
              >
                <span className="search-hit-icon">▦</span>
                <span className="search-hit-name">{hit.column}</span>
                <span className="search-hit-meta">
                  {hit.table} · {hit.preview}
                </span>
              </button>
            ))}
          </div>
        ) : null}
      </div>

      {namespace ? (
        <div className="side-panel-footnote">{t("搜索范围：")}{namespace}</div>
      ) : null}
    </div>
  );
}