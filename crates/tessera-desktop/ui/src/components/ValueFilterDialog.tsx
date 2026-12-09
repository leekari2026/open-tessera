import { useEffect, useMemo, useState } from "react";
import { api } from "../api";
import { GROUP_LIMIT, groupPlan, type GroupSource } from "../grouping";
import type { ColumnInfo } from "../types";
import { conditionText } from "../filterBy";
import { t } from "../i18n";

type Props = {
  connId: string;
  driver: string;
  /** 发起面板的标签页所在的库 / 模式。 */
  namespace?: string | null;
  /** 取值来源：表 + 当前筛选，或光标所在的语句。 */
  source: GroupSource | null;
  column: ColumnInfo;
  onApply: (condition: string) => void;
  onClose: () => void;
};

type Row = {
  /** 原始文本；NULL 为 null。 */
  text: string | null;
  label: string;
  count: string;
};

/**
 * 取值选择器：列出某一列的去重取值（带行数），勾选后生成 `IN` 条件。
 *
 * 数据复用分组统计的查询（`GROUP BY` 在数据库侧完成），不把整表拉回前端。
 */
export function ValueFilterDialog({
  connId,
  driver,
  namespace,
  source,
  column,
  onApply,
  onClose,
}: Props) {
  const [rows, setRows] = useState<Row[]>([]);
  const [picked, setPicked] = useState<Set<number>>(new Set());
  const [search, setSearch] = useState("");
  const [busy, setBusy] = useState(true);
  const [truncated, setTruncated] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const plan = useMemo(
    () => (source ? groupPlan(source, driver, column.name, []) : null),
    [source, driver, column.name],
  );

  useEffect(() => {
    if (!plan) {
      setBusy(false);
      return;
    }
    let cancelled = false;
    setBusy(true);
    setError(null);
    api
      .groupQuery(connId, plan.sql, namespace ?? null)
      .then((result) => {
        if (cancelled) return;
        // 第一列是分组值，最后一列是计数（GROUP BY 一个列时如此）。
        const all = result.rows.map((row) => {
          const cell = row[0] ?? null;
          const count = row[row.length - 1];
          return {
            text: cell === null || typeof cell === "object" ? (cell === null ? null : cell.preview) : String(cell),
            label:
              cell === null
                ? "(NULL)"
                : typeof cell === "object"
                  ? t("<BLOB {0} 字节>", { 0: cell.__blob })
                  : String(cell),
            count:
              typeof count === "number"
                ? count.toLocaleString()
                : String(count ?? ""),
          } satisfies Row;
        });
        setTruncated(all.length > GROUP_LIMIT);
        setRows(all.slice(0, GROUP_LIMIT));
      })
      .catch((cause) => {
        if (!cancelled) setError(String(cause));
      })
      .finally(() => {
        if (!cancelled) setBusy(false);
      });
    return () => {
      cancelled = true;
    };
  }, [plan?.sql, connId, namespace]);

  const visible = rows
    .map((row, index) => ({ row, index }))
    .filter(({ row }) =>
      row.label.toLowerCase().includes(search.trim().toLowerCase()),
    );

  const apply = () => {
    const selected = rows.filter((_, index) => picked.has(index));
    if (selected.length === 0) return;
    const nonNull = selected
      .map((row) => row.text)
      .filter((text): text is string => text !== null);
    const hasNull = selected.some((row) => row.text === null);
    const conditions: string[] = [];
    if (nonNull.length > 0) {
      conditions.push(
        conditionText(
          column.name,
          column.typeName,
          "in",
          nonNull,
          driver,
        ),
      );
    }
    if (hasNull) {
      conditions.push(
        conditionText(column.name, column.typeName, "isNull", [], driver),
      );
    }
    onApply(
      conditions.length === 1 ? conditions[0] : `(${conditions.join(" OR ")})`,
    );
  };

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div
        className="modal value-filter-modal"
        onClick={(event) => event.stopPropagation()}
      >
        <div className="modal-head">
          <strong>
            {t("按值筛选：{0}", { 0: column.name })}
          </strong>
          <button className="btn btn-small" onClick={onClose}>
            {t("关闭")}</button>
        </div>

        <div className="value-filter-body">
          <input
            autoFocus
            className="value-filter-search"
            placeholder={t("查找取值")}
            value={search}
            onChange={(event) => setSearch(event.target.value)}
          />
          {busy ? (
            <div className="side-panel-empty">{t("正在读取取值…")}</div>
          ) : error ? (
            <div className="side-panel-error">{error}</div>
          ) : visible.length === 0 ? (
            <div className="side-panel-empty">{t("没有取值")}</div>
          ) : (
            <div className="value-filter-list">
              {visible.map(({ row, index }) => (
                <label key={`${row.label}-${index}`} className="value-filter-item">
                  <input
                    type="checkbox"
                    checked={picked.has(index)}
                    onChange={() => {
                      setPicked((previous) => {
                        const next = new Set(previous);
                        if (next.has(index)) next.delete(index);
                        else next.add(index);
                        return next;
                      });
                    }}
                  />
                  <span className="value-filter-label">{row.label}</span>
                  <span className="value-filter-count">{row.count}</span>
                </label>
              ))}
            </div>
          )}
          {truncated ? (
            <div className="grid-hint">
              {t("只列出前 {0} 个取值", { 0: GROUP_LIMIT })}</div>
          ) : null}
        </div>

        <div className="value-filter-actions">
          <button className="btn" onClick={onClose}>
            {t("取消")}</button>
          <button
            className="btn primary"
            disabled={picked.size === 0}
            onClick={apply}
          >
            {t("应用（{0}）", { 0: picked.size })}</button>
        </div>
      </div>
    </div>
  );
}
