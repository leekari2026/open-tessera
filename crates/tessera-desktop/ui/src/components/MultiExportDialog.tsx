import { useEffect, useMemo, useState } from "react";
import { api } from "../api";
import { invoke } from "../platform/core";
import { open as openDialog } from "../platform/dialog";
import type {
  Conn,
  TableInfo,
  TransferExportOutcome,
  TransferFormat,
} from "../types";
import {
  buildTableExportSpec,
  DEFAULT_EXPORT_MAX_ROWS,
  DEFAULT_EXPORT_TEMPLATE,
  transferSummary,
} from "../transferPlan";
import { t } from "../i18n";

type Props = {
  conn: Conn;
  namespace: string | null;
  onClose: () => void;
  onToast: (message: string) => void;
};

/**
 * 多表导出：选择当前库/模式下的表，统一走 TransferSpec（Table → Directory）。
 * 可以只导一次，也可以存成计划任务（TaskAction::Transfer）反复执行。
 */
export function MultiExportDialog({ conn, namespace, onClose, onToast }: Props) {
  const [tables, setTables] = useState<TableInfo[]>([]);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [filter, setFilter] = useState("");
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [format, setFormat] = useState<TransferFormat>("csv");
  const [directory, setDirectory] = useState("");
  const [template, setTemplate] = useState(DEFAULT_EXPORT_TEMPLATE);
  const [maxRows, setMaxRows] = useState(DEFAULT_EXPORT_MAX_ROWS);
  const [delimiter, setDelimiter] = useState(",");
  const [header, setHeader] = useState(true);
  const [bom, setBom] = useState(true);
  const [result, setResult] = useState<TransferExportOutcome | null>(null);
  const [busy, setBusy] = useState(false);
  const [saveAsTask, setSaveAsTask] = useState(false);
  const [taskName, setTaskName] = useState("");
  const [schedule, setSchedule] = useState("0 2 * * *");

  useEffect(() => {
    let cancelled = false;
    setLoading(true);
    api.schemaGraph(conn.id, namespace).then(
      (graph) => {
        if (cancelled) return;
        setTables(
          graph.tables.map((table) => ({
            name: table.name,
            kind: table.kind,
            comment: table.comment ?? null,
          })),
        );
        setLoading(false);
      },
      (reason) => {
        if (cancelled) return;
        setError(String(reason));
        setLoading(false);
      },
    );
    return () => {
      cancelled = true;
    };
  }, [conn.id, namespace]);

  const visible = useMemo(() => {
    const needle = filter.trim().toLowerCase();
    return needle
      ? tables.filter(
          (table) =>
            table.name.toLowerCase().includes(needle) ||
            (table.comment ?? "").toLowerCase().includes(needle),
        )
      : tables;
  }, [tables, filter]);

  function toggle(name: string) {
    setSelected((current) => {
      const next = new Set(current);
      if (next.has(name)) next.delete(name);
      else next.add(name);
      return next;
    });
  }

  function spec() {
    return buildTableExportSpec({
      tables: [...selected],
      namespace,
      directory,
      format,
      fileTemplate: template,
      maxRows,
      csv: { delimiter, header, bom },
    });
  }

  async function runExport() {
    if (selected.size === 0) {
      setError(t("请至少选择一张表。"));
      return;
    }
    if (!directory.trim()) {
      setError(t("请选择导出目录。"));
      return;
    }
    setBusy(true);
    setError(null);
    setResult(null);
    try {
      const current = spec();
      const outcome = await api.exportTables(conn.id, current);
      setResult(outcome);
      if (outcome.failed === 0) {
        onToast(outcome.files.length > 1 ? t("已导出 {0} 个文件", { 0: outcome.files.length }) : t("导出完成"));
      }
      if (saveAsTask) {
        await invoke("save_task", {
          task: {
            id: "",
            name: taskName.trim() || t("导出数据"),
            connId: conn.id,
            namespace,
            schedule,
            action: { kind: "transfer", spec: current },
            enabled: true,
            lastRun: null,
            lastResult: null,
          },
        });
        onToast(t("已保存计划任务"));
      }
    } catch (cause) {
      setError(String(cause));
    } finally {
      setBusy(false);
    }
  }

  async function pickDirectory() {
    const picked = await openDialog({
      directory: true,
      title: t("选择导出目录"),
    });
    if (typeof picked === "string") setDirectory(picked);
  }

  return (
    <div className="modal-mask" onMouseDown={onClose}>
      <div
        className="modal wide export-dialog"
        onMouseDown={(event) => event.stopPropagation()}
      >
        <div className="modal-head">
          <h2>{t("导出多张表")}</h2>
          <button className="icon-btn" onClick={onClose} title={t("关闭")}>
            ×
          </button>
        </div>

        <div className="export-body">
          <div className="export-tables">
            <div className="export-tables-bar">
              <strong>{t("表")}（{selected.size}/{tables.length}）</strong>
              <button
                className="btn btn-small"
                onClick={() => setSelected(new Set(visible.map((table) => table.name)))}
              >
                {t("全选")}
              </button>
              <button className="btn btn-small" onClick={() => setSelected(new Set())}>
                {t("清空")}
              </button>
              <input
                className="export-filter"
                placeholder={t("筛选表名")}
                value={filter}
                onChange={(event) => setFilter(event.target.value)}
              />
            </div>
            <div className="export-table-list">
              {loading ? (
                <div className="designer-note">{t("正在读取表目录…")}</div>
              ) : visible.length === 0 ? (
                <div className="designer-note">{t("没有匹配的表。")}</div>
              ) : (
                visible.map((table) => (
                  <label key={table.name} className="export-table-row">
                    <input
                      type="checkbox"
                      checked={selected.has(table.name)}
                      onChange={() => toggle(table.name)}
                    />
                    <span className="export-table-name">{table.name}</span>
                    {table.kind !== "table" ? (
                      <span className="export-table-kind">{table.kind}</span>
                    ) : null}
                  </label>
                ))
              )}
            </div>
          </div>

          <div className="export-options">
            <label className="settings-row">
              <span className="settings-label">{t("格式")}</span>
              <span className="settings-control">
                <select
                  value={format}
                  onChange={(event) => setFormat(event.target.value as TransferFormat)}
                >
                  <option value="csv">CSV</option>
                  <option value="xlsx">XLSX</option>
                </select>
              </span>
            </label>
            <label className="settings-row">
              <span className="settings-label">{t("目录")}</span>
              <span className="settings-control export-path">
                <input
                  value={directory}
                  placeholder={t("选择导出目录")}
                  onChange={(event) => setDirectory(event.target.value)}
                />
                <button className="btn btn-small" onClick={() => void pickDirectory()}>
                  {t("浏览…")}
                </button>
              </span>
            </label>
            <label className="settings-row">
              <span className="settings-label">{t("文件名模板")}</span>
              <span className="settings-control">
                <input
                  value={template}
                  placeholder="{table}"
                  onChange={(event) => setTemplate(event.target.value)}
                />
              </span>
            </label>
            <div className="designer-note">
              {t("可用占位符：{table} / {namespace} / {timestamp}。")}
            </div>
            <label className="settings-row">
              <span className="settings-label">{t("每表行数上限")}</span>
              <span className="settings-control">
                <input
                  type="number"
                  min={1}
                  value={maxRows}
                  onChange={(event) => setMaxRows(Number(event.target.value))}
                />
              </span>
            </label>
            {format === "csv" ? (
              <>
                <label className="settings-row">
                  <span className="settings-label">{t("分隔符")}</span>
                  <span className="settings-control">
                    <input
                      className="export-delimiter"
                      value={delimiter}
                      maxLength={1}
                      onChange={(event) => setDelimiter(event.target.value || ",")}
                    />
                  </span>
                </label>
                <label className="settings-row settings-check">
                  <input
                    type="checkbox"
                    checked={header}
                    onChange={(event) => setHeader(event.target.checked)}
                  />
                  <span>{t("包含表头")}</span>
                </label>
                <label className="settings-row settings-check">
                  <input
                    type="checkbox"
                    checked={bom}
                    onChange={(event) => setBom(event.target.checked)}
                  />
                  <span>{t("写入 UTF-8 BOM（Excel 中文不乱码）")}</span>
                </label>
              </>
            ) : null}

            <label className="settings-row settings-check">
              <input
                type="checkbox"
                checked={saveAsTask}
                onChange={(event) => setSaveAsTask(event.target.checked)}
              />
              <span>{t("同时保存为计划任务")}</span>
            </label>
            {saveAsTask ? (
              <>
                <label className="settings-row">
                  <span className="settings-label">{t("任务名称")}</span>
                  <span className="settings-control">
                    <input
                      value={taskName}
                      placeholder={t("导出数据")}
                      onChange={(event) => setTaskName(event.target.value)}
                    />
                  </span>
                </label>
                <label className="settings-row">
                  <span className="settings-label">{t("计划（分 时 日 月 周）")}</span>
                  <span className="settings-control">
                    <input
                      value={schedule}
                      placeholder="0 2 * * *"
                      onChange={(event) => setSchedule(event.target.value)}
                    />
                  </span>
                </label>
              </>
            ) : null}

            {error ? <div className="designer-error">{error}</div> : null}
            {result ? (
              <div className="export-result">
                <div className="designer-note">{transferSummary(spec())}</div>
                {result.files.map((file) => (
                  <div
                    key={`${file.source}-${file.path}`}
                    className={`export-result-row${file.error ? " failed" : ""}`}
                  >
                    <span className="export-result-name">{file.source}</span>
                    <span className="export-result-path" title={file.path}>
                      {file.error ?? file.path}
                    </span>
                    {file.error ? null : (
                      <span className="export-result-rows">
                        {file.rows.toLocaleString()} {t("行")}
                        {file.truncated ? ` · ${t("已截断")}` : ""}
                      </span>
                    )}
                  </div>
                ))}
              </div>
            ) : null}
          </div>
        </div>

        <div className="modal-foot">
          <button className="btn" onClick={onClose}>
            {t("取消")}
          </button>
          <button
            className="btn primary"
            onClick={() => void runExport()}
            disabled={busy || selected.size === 0}
          >
            {busy ? t("导出中…") : saveAsTask ? t("导出并保存任务") : t("开始导出")}
          </button>
        </div>
      </div>
    </div>
  );
}
