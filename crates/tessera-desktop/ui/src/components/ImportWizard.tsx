import { useMemo, useState } from "react";
import { open as openDialog } from "../platform/dialog";
import { api } from "../api";
import { matrixToRows, parseDelimited, parseJson } from "../importParse";
import { t } from "../i18n";
import { inferTypes, importTableModel, type ImportType } from "../importTypes";
import {
  strategyOptions,
  type ImportStrategy,
} from "../importSql";
import type { TableModel } from "../types";

export type ImportTargetTable = {
  name: string;
  columns: { name: string; typeName: string | null }[];
  primaryKey: string[];
};

export type ImportRequest = {
  table: string;
  /** 新建表时先执行的模型。 */
  createModel?: TableModel;
  strategy: ImportStrategy;
  /** 文件路径：走后端读取 / 分批导入。 */
  path?: string;
  delimiter: string;
  hasHeader: boolean;
  /** 粘贴文本的路径：前端解析后的行。 */
  rows?: Record<string, string | null>[];
};

type Props = {
  driver: string;
  namespace: string | null;
  /** 默认目标表（从表页进来时）。 */
  initialTable?: string;
  tables: ImportTargetTable[];
  onClose: () => void;
  onImport: (request: ImportRequest) => Promise<void>;
};

type Format = "csv" | "json" | "tsv";

const NEW_TABLE = "__new__";

/**
 * 导入向导（CSV / JSON → 表）。
 *
 * 文件走「后端读取 + 分批导入」，100 MB 的 CSV 不会变成前端的字符串；
 * 粘贴文本框保留给少量数据的快速导入。
 */
export function ImportWizard({
  driver,
  namespace,
  initialTable,
  tables,
  onClose,
  onImport,
}: Props) {
  const [target, setTarget] = useState(
    initialTable ?? tables[0]?.name ?? NEW_TABLE,
  );
  const [format, setFormat] = useState<Format>("csv");
  const [text, setText] = useState("");
  const [path, setPath] = useState<string | null>(null);
  const [encoding, setEncoding] = useState<string | null>(null);
  const [delimiter, setDelimiter] = useState(",");
  const [hasHeader, setHasHeader] = useState(true);
  const [newTable, setNewTable] = useState("");
  const [types, setTypes] = useState<Record<string, ImportType>>({});
  const [strategy, setStrategy] = useState<ImportStrategy>("error");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [busyNote, setBusyNote] = useState<string | null>(null);

  const creating = target === NEW_TABLE;
  const targetTable = tables.find((table) => table.name === target);

  /** 解析文本（粘贴路径或文件预览）：列名 + 前 100 行。 */
  const parsed = useMemo(() => {
    if (!text.trim()) return null;
    try {
      if (format === "json") {
        const { columns: keys, rows } = parseJson(text);
        const data: Record<string, string | null>[] = rows.map((row) => {
          const out: Record<string, string | null> = {};
          for (const key of keys) {
            const value = row[key];
            out[key] = value === null || value === undefined ? null : String(value);
          }
          return out;
        });
        return { sourceColumns: keys, rows: data };
      }
      const separator = format === "tsv" ? "\t" : delimiter;
      const matrix = parseDelimited(text, separator);
      if (matrix.length === 0) return null;
      return matrixToRows(matrix, hasHeader);
    } catch (cause) {
      setError(String(cause));
      return null;
    }
  }, [text, format, delimiter, hasHeader]);

  // 首次拿到样本时推断类型，之后让用户改。
  const inferredKey = parsed?.sourceColumns.join("\u0000") ?? "";
  const inferred = useMemo(() => {
    if (!parsed) return {};
    return inferTypes(parsed.rows.slice(0, 100), parsed.sourceColumns);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [inferredKey, parsed?.rows.length]);
  const effectiveTypes = { ...inferred, ...types };

  const strategyChoices = strategyOptions(
    driver,
    creating ? false : (targetTable?.primaryKey.length ?? 0) > 0,
  );

  async function pickFile() {
    try {
      const selected = await openDialog({
        multiple: false,
        filters: [
          { name: "CSV / TSV", extensions: ["csv", "tsv", "txt"] },
          { name: "所有文件", extensions: ["*"] },
        ],
      });
      if (typeof selected !== "string") return;
      const preview = await api.readTextFilePreview(selected, 100);
      setPath(selected);
      setEncoding(preview.encoding);
      setText(preview.text);
      setFormat(selected.toLowerCase().endsWith(".tsv") ? "tsv" : "csv");
      setDelimiter(selected.toLowerCase().endsWith(".tsv") ? "\t" : ",");
      setError(null);
    } catch (cause) {
      setError(String(cause));
    }
  }

  async function run() {
    setError(null);
    const table = creating ? newTable.trim() : target;
    if (!table) {
      setError(t("表名不能为空"));
      return;
    }
    if (path) {
      // 文件路径走后端：读取整份文件并分批 INSERT。
      setBusy(true);
      setBusyNote(t("正在导入文件…"));
      try {
        await onImport({
          table,
          createModel: creating
            ? importTableModel(table, parsed?.sourceColumns ?? [], effectiveTypes, driver, namespace)
            : undefined,
          strategy,
          path,
          delimiter: format === "tsv" ? "\t" : delimiter,
          hasHeader,
        });
        onClose();
      } catch (cause) {
        setError(String(cause));
      } finally {
        setBusy(false);
        setBusyNote(null);
      }
      return;
    }
    if (!parsed) return;
    let rows: Record<string, string | null>[];
    if (creating) {
      // 新表按源列名建列，不做映射。
      rows = parsed.rows;
    } else {
      const targetColumns = targetTable?.columns.map((column) => column.name) ?? [];
      const mapped = parsed.sourceColumns
        .map((source) => ({
          source,
          target: targetColumns.includes(source) ? source : "",
        }))
        .filter((item) => item.target !== "");
      if (mapped.length === 0) {
        setError(t("至少需要把一列映射到目标表的列"));
        return;
      }
      rows = parsed.rows.map((row) => {
        const out: Record<string, string | null> = {};
        for (const { source, target: column } of mapped) {
          out[column] = row[source] ?? null;
        }
        return out;
      });
    }
    setBusy(true);
    setBusyNote(t("正在导入…"));
    try {
      await onImport({
        table,
        createModel: creating
          ? importTableModel(
              table,
              parsed.sourceColumns,
              effectiveTypes,
              driver,
              namespace,
            )
          : undefined,
        strategy,
        delimiter: format === "tsv" ? "\t" : delimiter,
        hasHeader,
        rows,
      });
      onClose();
    } catch (cause) {
      setError(String(cause));
    } finally {
      setBusy(false);
      setBusyNote(null);
    }
  }

  const previewRows = parsed?.rows.slice(0, 5) ?? [];

  return (
    <div className="designer-backdrop" onClick={onClose}>
      <div
        className="designer import-wizard"
        onClick={(event) => event.stopPropagation()}
        role="dialog"
        aria-label={t("导入数据")}
      >
        <div className="designer-head">
          <strong>{t("导入数据")}</strong>
          <div className="side-panel-actions">
            <button
              className="btn btn-small primary"
              onClick={() => void run()}
              disabled={busy || !parsed}
            >
              {busy ? t("导入中…") : t("开始导入")}
            </button>
            <button className="btn btn-small" onClick={onClose}>
              {t("关闭")}
            </button>
          </div>
        </div>

        {error ? <div className="designer-error">{error}</div> : null}
        {busyNote ? <div className="designer-note">{busyNote}</div> : null}

        <div className="designer-body">
          <div className="import-controls">
            <label>
              {t("目标表")}
              <select
                value={target}
                onChange={(event) => {
                  setTarget(event.target.value);
                  setStrategy("error");
                }}
              >
                {tables.map((table) => (
                  <option key={table.name} value={table.name}>
                    {table.name}
                  </option>
                ))}
                <option value={NEW_TABLE}>{t("新建表…")}</option>
              </select>
            </label>
            {creating ? (
              <label>
                {t("新表名")}
                <input
                  value={newTable}
                  placeholder={t("表名")}
                  onChange={(event) => setNewTable(event.target.value)}
                />
              </label>
            ) : null}
            <label>
              {t("格式")}
              <select
                value={format}
                onChange={(event) => setFormat(event.target.value as Format)}
              >
                <option value="csv">CSV</option>
                <option value="tsv">TSV</option>
                <option value="json">JSON</option>
              </select>
            </label>
            {format !== "json" ? (
              <>
                <label>
                  {t("分隔符")}
                  <select
                    value={delimiter}
                    onChange={(event) => setDelimiter(event.target.value)}
                  >
                    <option value=",">{t("逗号")}</option>
                    <option value=";">{t("分号")}</option>
                    <option value="\t">{t("制表符")}</option>
                    <option value="|">{t("竖线")}</option>
                  </select>
                </label>
                <label className="import-check">
                  <input
                    type="checkbox"
                    checked={hasHeader}
                    onChange={(event) => setHasHeader(event.target.checked)}
                  />
                  {t("首行是列名")}
                </label>
              </>
            ) : null}
            <label>
              {t("遇到重复键时")}
              <select
                value={strategy}
                onChange={(event) => setStrategy(event.target.value as ImportStrategy)}
              >
                {strategyChoices.map((choice) => (
                  <option key={choice.value} value={choice.value}>
                    {choice.label}
                  </option>
                ))}
              </select>
            </label>
            <button className="btn btn-small" onClick={() => void pickFile()}>
              {t("选择文件…")}
            </button>
            {encoding ? (
              <span className="search-options-label">
                {t("编码：{0}", { 0: encoding })}
              </span>
            ) : null}
          </div>

          {path ? (
            <div className="designer-note">
              {t("文件导入按首行列名直接写入目标表，不做列映射。")}
            </div>
          ) : (
            <textarea
              className="import-text"
              placeholder={
                format === "json"
                  ? '[{"id": 1, "name": "a"}]'
                  : "id,name\n1,a\n2,b"
              }
              value={text}
              onChange={(event) => {
                setText(event.target.value);
                setPath(null);
                setEncoding(null);
              }}
            />
          )}

          {parsed ? (
            <>
              {creating ? (
                <div className="import-mapping">
                  <div className="import-mapping-head">
                    {t("新建表的列与类型（可修改）")}
                  </div>
                  {parsed.sourceColumns.map((source) => (
                    <div key={source} className="import-mapping-row">
                      <span className="import-source">{source}</span>
                      <select
                        value={effectiveTypes[source] ?? "text"}
                        onChange={(event) =>
                          setTypes({
                            ...types,
                            [source]: event.target.value as ImportType,
                          })
                        }
                      >
                        {(
                          [
                            ["integer", t("整数")],
                            ["decimal", t("小数")],
                            ["boolean", t("布尔")],
                            ["date", t("日期")],
                            ["datetime", t("日期时间")],
                            ["text", t("文本")],
                          ] as const
                        ).map(([value, label]) => (
                          <option key={value} value={value}>
                            {label}
                          </option>
                        ))}
                      </select>
                    </div>
                  ))}
                </div>
              ) : null}

              <div className="import-preview">
                <div className="import-mapping-head">
                  {t("预览（前 5 行 / 已读取")} {parsed.rows.length} {t("行）")}
                </div>
                <div className="import-preview-scroll">
                  <table>
                    <thead>
                      <tr>
                        {parsed.sourceColumns.map((name) => (
                          <th key={name}>{name}</th>
                        ))}
                      </tr>
                    </thead>
                    <tbody>
                      {previewRows.map((row, index) => (
                        <tr key={index}>
                          {parsed.sourceColumns.map((name) => (
                            <td key={name}>{row[name] ?? "NULL"}</td>
                          ))}
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              </div>
            </>
          ) : null}
        </div>
      </div>
    </div>
  );
}
