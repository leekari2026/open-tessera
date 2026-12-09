import { useState, type KeyboardEvent } from "react";
import type { Cell, ColumnInfo, ResultSet } from "../types";
import { cellText } from "../types";
import { t } from "../i18n";

type Props = {
  result: ResultSet;
  /** 列的类型信息（表数据页有精确类型；查询结果只有结果列上的类型）。 */
  columns: ColumnInfo[] | undefined;
  /** 当前显示的行（结果里的行号，从 0 开始）。 */
  row: number;
  /** 结果总行数（分块结果按后端报告的总数）。 */
  total: number;
  /** 取某一列在当前行的值；分块结果可能还没加载，返回 `undefined`。 */
  valueAt: (col: number) => Cell | undefined;
  onRowChange: (row: number) => void;
  /** 打开值查看器（参数为列下标）。 */
  onViewValue: (col: number) => void;
};

/**
 * 表单视图：把当前行按「列名 / 类型 / 值」竖排显示，用上一条 / 下一条切换记录。
 *
 * 只读。适合列很多、一行在表格里看不全的时候；每个值都可以点开查看器或复制。
 */
export function RecordView({
  result,
  columns,
  row,
  total,
  valueAt,
  onRowChange,
  onViewValue,
}: Props) {
  /** 刚刚复制了哪一列，用来在按钮上给出反馈。 */
  const [copied, setCopied] = useState<number | null>(null);

  function move(delta: number) {
    onRowChange(Math.min(Math.max(row + delta, 0), Math.max(0, total - 1)));
  }

  function onKeyDown(event: KeyboardEvent<HTMLDivElement>) {
    // 与网格的习惯一致：方向键换行。焦点在表单内时生效。
    if (event.key === "ArrowUp" || event.key === "ArrowDown") {
      event.preventDefault();
      move(event.key === "ArrowUp" ? -1 : 1);
    } else if (event.key === "Home") {
      event.preventDefault();
      onRowChange(0);
    } else if (event.key === "End") {
      event.preventDefault();
      onRowChange(Math.max(0, total - 1));
    }
  }

  async function copy(value: Cell | undefined, index: number) {
    if (value === undefined) return;
    try {
      // 复制时 NULL 固定写成 NULL，与导出一致。
      await navigator.clipboard.writeText(cellText(value, "NULL"));
      setCopied(index);
      window.setTimeout(() => setCopied(null), 1200);
    } catch {
      // 剪贴板不可用时忽略：值仍可手动选择。
    }
  }

  return (
    <div className="record-view" tabIndex={0} onKeyDown={onKeyDown}>
      <div className="record-nav">
        <button
          className="btn small"
          onClick={() => move(-1)}
          disabled={row <= 0}
          title={t("上一条 (↑)")}
        >
          {t("‹ 上一条")}</button>
        <span className="record-position">
          {t("第")}{" "}{total === 0 ? 0 : row + 1} {t("条，共")}{" "}{total} {t("条")}</span>
        <button
          className="btn small"
          onClick={() => move(1)}
          disabled={row >= total - 1}
          title={t("下一条 (↓)")}
        >
          {t("下一条 ›")}</button>
        <span className="record-hint">{t("方向键 ↑ ↓ 切换记录；点击值打开查看器")}</span>
      </div>
      <dl className="record-list">
        {result.columns.map((column, index) => {
          const value = valueAt(index);
          const type =
            columns?.find((info) => info.name === column.name)?.typeName ??
            column.typeName;
          return (
            <div className="record-field" key={column.name}>
              <dt title={column.name}>
                <span className="record-name">{column.name}</span>
                {type ? <span className="record-type">{type}</span> : null}
              </dt>
              <dd>
                <button
                  className={`record-value${value === null ? " is-null" : ""}`}
                  title={t("打开值查看器")}
                  disabled={value === undefined}
                  onClick={() => onViewValue(index)}
                >
                  {value === undefined ? t("加载中…") : cellText(value)}
                </button>
                <button
                  className="btn small record-copy"
                  title={t("复制")}
                  disabled={value === undefined}
                  onClick={() => void copy(value, index)}
                >
                  {copied === index ? t("已复制") : t("复制")}
                </button>
              </dd>
            </div>
          );
        })}
      </dl>
    </div>
  );
}
