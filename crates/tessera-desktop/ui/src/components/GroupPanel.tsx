import { useEffect, useMemo, useRef, useState } from "react";
import { api } from "../api";
import {
  GROUP_LIMIT,
  groupFilter,
  groupPlan,
  isNumericType,
  type GroupPlan,
  type GroupSource,
} from "../grouping";
import type { Cell, ColumnInfo } from "../types";
import { cellText } from "../types";
import { t } from "../i18n";

type Props = {
  connId: string;
  driver: string;
  /** 发起面板的标签页所在的库 / 模式。 */
  namespace?: string | null;
  /**
   * 分组的数据来源：表数据页是表 + 当前筛选，查询页是光标所在的语句。
   * 为 `null` 时面板提示先选中一条语句。
   */
  source: GroupSource | null;
  /** 可供分组的列。 */
  columns: ColumnInfo[];
  /** 表数据页：点击取值应用为筛选条件。 */
  onApplyFilter?: (condition: string) => void;
  /** 查询页：点击取值把筛选条件插入编辑器。 */
  onInsertCondition?: (condition: string) => void;
  onClose: () => void;
};

type GroupRow = { cells: Cell[]; key: string };

function displayValue(cell: Cell): string {
  if (cell === null) return "(NULL)";
  if (typeof cell === "object") return t("<BLOB {0} 字节>", { 0: cell.__blob });
  return cellText(cell);
}

function formatCount(cell: Cell): string {
  if (cell === null) return "—";
  if (typeof cell === "number") {
    return Number.isInteger(cell) ? cell.toLocaleString() : cell.toLocaleString(undefined, { maximumFractionDigits: 4 });
  }
  return String(cell);
}

/** 分组面板：按某一列分组统计行数与数值列合计，点击取值可应用为筛选条件。 */
export function GroupPanel({
  connId,
  driver,
  namespace,
  source,
  columns,
  onApplyFilter,
  onInsertCondition,
  onClose,
}: Props) {
  const [column, setColumn] = useState<string>(columns[0]?.name ?? "");
  const [plan, setPlan] = useState<GroupPlan | null>(null);
  const [rows, setRows] = useState<GroupRow[]>([]);
  const [truncated, setTruncated] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // 只采纳最后一次请求的结果：快速切换分组列时，早到的旧结果要丢掉。
  const request = useRef(0);

  // 上层每次渲染都可能传入新的数组和对象：这里按「内容」算键，
  // 内容没变就不触发重新统计或重置分组列。
  const columnsKey = columns
    .map((info) => `${info.name}\u0000${info.typeName ?? ""}`)
    .join("\u0001");
  const numericColumns = useMemo(
    () => columns.filter((info) => isNumericType(info.typeName)).map((info) => info.name),
    [columnsKey],
  );
  const sourceKey = source
    ? source.kind === "table"
      ? `table\u0001${source.namespace ?? ""}\u0001${source.table}\u0001${source.filter}`
      : `query\u0001${source.sql}`
    : "";
  const columnType = columns.find((info) => info.name === column)?.typeName ?? null;
  const canApply = Boolean(onApplyFilter || onInsertCondition);

  // 换了结果集（列的集合变了）时把分组列重置到第一列。
  useEffect(() => {
    setColumn(columns[0]?.name ?? "");
  }, [columnsKey]);

  useEffect(() => {
    if (!source || !column) return;
    const next = groupPlan(source, driver, column, numericColumns);
    const id = request.current + 1;
    request.current = id;
    setBusy(true);
    setError(null);
    setPlan(next);
    api
      .groupQuery(connId, next.sql, namespace ?? null)
      .then((result) => {
        if (request.current !== id) return;
        setRows(
          result.rows.map((cells, index) => ({ cells, key: String(index) })),
        );
        // 后端多取一行来判断是否超过上限，界面上不显示第 201 行。
        setTruncated(result.rows.length > GROUP_LIMIT);
      })
      .catch((cause: unknown) => {
        if (request.current !== id) return;
        setRows([]);
        setTruncated(false);
        setError(String(cause));
      })
      .finally(() => {
        if (request.current === id) setBusy(false);
      });
  }, [connId, namespace, sourceKey, driver, column, numericColumns]);

  function apply(cells: Cell[]) {
    const condition = groupFilter(column, cells[0] ?? null, columnType, driver);
    if (condition === null) {
      setError(t("BLOB 列的值不适合作为筛选条件"));
      return;
    }
    if (onApplyFilter) onApplyFilter(condition);
    else onInsertCondition?.(condition);
  }

  return (
    <div className="side-panel group-panel">
      <div className="side-panel-head">
        <strong>{t("分组统计")}</strong>
        <div className="side-panel-actions">
          <button className="btn btn-small" onClick={onClose} title={t("关闭")}>
            ×
          </button>
        </div>
      </div>

      <label className="group-column">
        {t("分组列")}<select
          value={column}
          onChange={(event) => setColumn(event.target.value)}
          disabled={columns.length === 0}
        >
          {columns.map((info) => (
            <option key={info.name} value={info.name}>
              {info.name}
              {info.typeName ? ` (${info.typeName})` : ""}
            </option>
          ))}
        </select>
      </label>

      {!source ? (
        <div className="side-panel-empty">
          {t("把光标放在一条 SELECT 语句上，这里会按选中的列统计每个取值的行数。")}</div>
      ) : columns.length === 0 ? (
        <div className="side-panel-empty">{t("当前没有可分组的列。")}</div>
      ) : null}

      {error ? <div className="group-error">{error}</div> : null}

      {plan && rows.length > 0 ? (
        <div className="group-results">
          <div className="group-hint">
            {t("按行数从多到少排列")}{" "}{canApply ? t("；点击取值应用为筛选条件") : ""}
          </div>
          <table className="group-table">
            <thead>
              <tr>
                {plan.columns.map((info) => (
                  <th key={info.name}>{info.label}</th>
                ))}
              </tr>
            </thead>
            <tbody>
              {rows.slice(0, GROUP_LIMIT).map((row) => (
                <tr key={row.key}>
                  <td>
                    <button
                      className="group-value"
                      disabled={!canApply}
                      title={
                        canApply
                          ? t("筛选：{0}", { 0: groupFilter(column, row.cells[0] ?? null, columnType, driver) ?? "" })
                          : undefined
                      }
                      onClick={() => apply(row.cells)}
                    >
                      {displayValue(row.cells[0] ?? null)}
                    </button>
                  </td>
                  {row.cells.slice(1).map((cell, index) => (
                    <td key={plan.columns[index + 1]?.name ?? index} className="group-number">
                      {formatCount(cell)}
                    </td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
          {truncated ? (
            <div className="group-hint">
              {t("取值超过")}{" "}{GROUP_LIMIT} {t("个，只显示行数最多的前")}{" "}{GROUP_LIMIT} {t("个。")}</div>
          ) : null}
        </div>
      ) : null}
      {busy ? <div className="group-hint">{t("正在统计…")}</div> : null}
    </div>
  );
}
