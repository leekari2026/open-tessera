import { useState } from "react";
import { t } from "../i18n";

/** 导出的格式。 */
export type ExportKind =
  | "csv"
  | "json"
  | "xml"
  | "markdown"
  | "html"
  | "sql"
  | "xlsx";

/** 导出对话框确认后的请求。 */
export type ExportRequest = {
  format: ExportKind;
  /** 行范围：全部已加载的行，或网格里选中的行。 */
  rows: "all" | "selected";
  /** 列下标（0 基）。 */
  columns: number[];
  header: boolean;
  nullText: string;
  delimiter: string;
  bom: boolean;
  escapeFormulas: boolean;
  /** 每条 INSERT 语句包含的行数。 */
  rowsPerStatement: number;
  /** 遇到重复键时的写法。 */
  conflict: "none" | "ignore" | "update";
};

type Props = {
  initialFormat: ExportKind;
  columns: string[];
  /** 网格当前选中的行数；为 0 时不能选「仅选中的行」。 */
  selectedRowCount: number;
  onCancel: () => void;
  onExport: (request: ExportRequest) => void;
};

const FORMATS: { id: ExportKind; label: string }[] = [
  { id: "csv", label: "CSV" },
  { id: "json", label: "JSON" },
  { id: "xml", label: "XML" },
  { id: "markdown", label: "Markdown" },
  { id: "html", label: "HTML" },
  { id: "sql", label: "SQL INSERT" },
  { id: "xlsx", label: "Excel (XLSX)" },
];

/**
 * 导出选项对话框。
 *
 * 格式、行范围、列清单和各格式自己的选项都在这里选；真正的存盘动作由
 * 调用方完成（`ExportDialog` 不碰文件系统）。
 */
export function ExportDialog({
  initialFormat,
  columns,
  selectedRowCount,
  onCancel,
  onExport,
}: Props) {
  const [format, setFormat] = useState<ExportKind>(initialFormat);
  const [rows, setRows] = useState<"all" | "selected">("all");
  const [picked, setPicked] = useState<Set<number>>(
    () => new Set(columns.map((_, index) => index)),
  );
  const [header, setHeader] = useState(true);
  const [nullText, setNullText] = useState("NULL");
  const [delimiter, setDelimiter] = useState(",");
  const [bom, setBom] = useState(true);
  const [escapeFormulas, setEscapeFormulas] = useState(true);
  const [rowsPerStatement, setRowsPerStatement] = useState(1);
  const [conflict, setConflict] = useState<"none" | "ignore" | "update">("none");

  const allPicked = picked.size === columns.length;
  const showHeader = format === "csv" || format === "html";
  const showNullText = format === "csv" || format === "markdown" || format === "html";

  const toggleColumn = (index: number) => {
    setPicked((previous) => {
      const next = new Set(previous);
      if (next.has(index)) next.delete(index);
      else next.add(index);
      return next;
    });
  };

  const submit = () => {
    if (picked.size === 0) return;
    onExport({
      format,
      rows: selectedRowCount > 0 ? rows : "all",
      columns: Array.from(picked).sort((left, right) => left - right),
      header,
      nullText,
      delimiter,
      bom,
      escapeFormulas,
      rowsPerStatement,
      conflict,
    });
  };

  return (
    <div className="modal-backdrop" onClick={onCancel}>
      <div
        className="modal export-modal"
        onClick={(event) => event.stopPropagation()}
      >
        <div className="modal-head">
          <strong>{t("导出结果")}</strong>
          <button className="btn btn-small" onClick={onCancel}>
            {t("关闭")}</button>
        </div>

        <div className="export-body">
          <div className="export-row">
            <span className="export-label">{t("格式")}</span>
            <select
              value={format}
              onChange={(event) => setFormat(event.target.value as ExportKind)}
            >
              {FORMATS.map((item) => (
                <option key={item.id} value={item.id}>
                  {item.label}
                </option>
              ))}
            </select>
          </div>

          <div className="export-row">
            <span className="export-label">{t("行")}</span>
            <label className="export-choice">
              <input
                type="radio"
                checked={rows === "all"}
                onChange={() => setRows("all")}
              />
              {t("全部已加载的行")}
            </label>
            <label
              className={`export-choice${
                selectedRowCount === 0 ? " disabled" : ""
              }`}
            >
              <input
                type="radio"
                checked={rows === "selected"}
                disabled={selectedRowCount === 0}
                onChange={() => setRows("selected")}
              />
              {t("仅选中的行（{0}）", { 0: selectedRowCount })}
            </label>
          </div>

          <div className="export-row export-row-top">
            <span className="export-label">{t("列")}</span>
            <div className="export-columns">
              <label className="export-choice">
                <input
                  type="checkbox"
                  checked={allPicked}
                  onChange={() =>
                    setPicked(
                      allPicked
                        ? new Set()
                        : new Set(columns.map((_, index) => index)),
                    )
                  }
                />
                {t("全选")}
              </label>
              <div className="export-column-list">
                {columns.map((name, index) => (
                  <label key={`${name}-${index}`} className="export-choice">
                    <input
                      type="checkbox"
                      checked={picked.has(index)}
                      onChange={() => toggleColumn(index)}
                    />
                    {name || t("列 {0}", { 0: index + 1 })}
                  </label>
                ))}
              </div>
            </div>
          </div>

          {showHeader || showNullText ? (
            <div className="export-row">
              <span className="export-label">{t("选项")}</span>
              {showHeader ? (
                <label className="export-choice">
                  <input
                    type="checkbox"
                    checked={header}
                    onChange={(event) => setHeader(event.target.checked)}
                  />
                  {t("包含表头")}
                </label>
              ) : null}
              {showNullText ? (
                <label className="export-choice">
                  {t("NULL 文本")}
                  <input
                    className="export-text"
                    value={nullText}
                    onChange={(event) => setNullText(event.target.value)}
                  />
                </label>
              ) : null}
            </div>
          ) : null}

          {format === "csv" ? (
            <div className="export-row">
              <span className="export-label">{t("分隔符")}</span>
              <select
                value={delimiter}
                onChange={(event) => setDelimiter(event.target.value)}
              >
                <option value=",">{t("逗号")}</option>
                <option value=";">{t("分号")}</option>
                <option value={"\t"}>{t("制表符")}</option>
              </select>
              <label className="export-choice">
                <input
                  type="checkbox"
                  checked={escapeFormulas}
                  onChange={(event) => setEscapeFormulas(event.target.checked)}
                />
                {t("防止公式注入")}
              </label>
              <label className="export-choice">
                <input
                  type="checkbox"
                  checked={bom}
                  onChange={(event) => setBom(event.target.checked)}
                />
                {t("写 BOM")}
              </label>
            </div>
          ) : null}

          {format === "sql" ? (
            <div className="export-row">
              <span className="export-label">{t("SQL")}</span>
              <label className="export-choice">
                {t("每条语句的行数")}
                <input
                  className="export-number"
                  type="number"
                  min={1}
                  value={rowsPerStatement}
                  onChange={(event) =>
                    setRowsPerStatement(
                      Math.max(1, Number(event.target.value) || 1),
                    )
                  }
                />
              </label>
              <label className="export-choice">
                {t("遇到重复键时")}
                <select
                  value={conflict}
                  onChange={(event) =>
                    setConflict(
                      event.target.value as "none" | "ignore" | "update",
                    )
                  }
                >
                  <option value="none">{t("报错")}</option>
                  <option value="ignore">{t("忽略")}</option>
                  <option value="update">{t("更新")}</option>
                </select>
              </label>
            </div>
          ) : null}
        </div>

        <div className="export-actions">
          <button className="btn" onClick={onCancel}>
            {t("取消")}</button>
          <button className="btn primary" onClick={submit} disabled={picked.size === 0}>
            {t("导出")}</button>
        </div>
      </div>
    </div>
  );
}
