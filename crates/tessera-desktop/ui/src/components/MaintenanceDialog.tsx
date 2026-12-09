import { useMemo, useState } from "react";
import { confirm as confirmDialog } from "../platform/dialog";
import { api } from "../api";
import { t } from "../i18n";
import {
  maintenanceOps,
  maintenanceSql,
  type MaintenanceOp,
  type MaintenanceOptions,
  type MaintenanceScope,
} from "../maintenance";
import type { QueryOnceResult } from "../types";

type Props = {
  connId: string;
  driver: string;
  namespace: string | null;
  table: string;
  /** 对象类型：物化视图才出现「刷新物化视图」。 */
  kind?: string | null;
  /** 库级维护（整库 ANALYZE / VACUUM / REINDEX）；默认表级。 */
  scope?: MaintenanceScope;
  /** PostgreSQL 库级 REINDEX 需要库名（namespace 是 schema）。 */
  database?: string | null;
  /** 生产连接执行前始终确认。 */
  production: boolean;
  onClose: () => void;
};

/** 表 / 库维护：选项 → SQL 预览 → 结果显示。 */
export function MaintenanceDialog({
  connId,
  driver,
  namespace,
  table,
  kind,
  scope = "table",
  database,
  production,
  onClose,
}: Props) {
  const ops = useMemo(
    () => maintenanceOps(driver, kind, scope),
    [driver, kind, scope],
  );
  const [op, setOp] = useState<MaintenanceOp>(ops[0]?.value ?? "analyze");
  const [options, setOptions] = useState<MaintenanceOptions>({
    full: false,
    verbose: false,
    freeze: false,
    analyze: false,
    skipLocked: false,
    indexCleanup: false,
    restartIdentity: false,
    cascade: false,
    concurrently: false,
    withData: true,
    triggerAll: true,
  });
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [result, setResult] = useState<QueryOnceResult | null>(null);

  const sql = maintenanceSql(driver, namespace, table, op, options, database);
  const scopeLabel = scope === "database" ? t("数据库维护") : t("表维护");
  const targetLabel = scope === "database" ? (namespace ?? database ?? "") : table;

  async function run() {
    // TRUNCATE / 清空表无论连接类型都再确认一次：清空整张表且不可撤销。
    const destructive = op === "truncate" || op === "deleteAll";
    if (production || destructive) {
      const ok = await confirmDialog(
        op === "truncate"
          ? t("TRUNCATE 会清空 {0} 的全部数据并重置自增，且无法撤销。确定执行吗？", { 0: table })
          : op === "deleteAll"
            ? t("清空表会删除 {0} 的全部数据（不重置自增），且无法撤销。确定执行吗？", { 0: table })
            : t("这是生产连接，确定要对 {0} 执行维护操作吗？", { 0: targetLabel }),
        { title: scopeLabel, kind: "warning", okLabel: t("执行"), cancelLabel: t("取消") },
      );
      if (!ok) return;
    }
    setBusy(true);
    setError(null);
    try {
      setResult(await api.queryOnce(connId, sql));
    } catch (cause) {
      setError(String(cause));
      setResult(null);
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="modal-mask" onMouseDown={onClose}>
      <div className="modal wide" onMouseDown={(event) => event.stopPropagation()}>
        <div className="modal-head">
          <h2>{scopeLabel} · {targetLabel}</h2>
          <button className="icon-btn" onClick={onClose} title={t("关闭")}>
            ×
          </button>
        </div>

        <div className="generator-options">
          <label className="generator-kind">
            <span>{t("操作")}</span>
            <select value={op} onChange={(event) => setOp(event.target.value as MaintenanceOp)}>
              {ops.map((item) => (
                <option key={item.value} value={item.value}>
                  {item.label}
                </option>
              ))}
            </select>
          </label>
          {driver === "postgres" && op === "vacuum" ? (
            <>
              <OptionCheck
                label="FULL"
                checked={Boolean(options.full)}
                onChange={(checked) => setOptions({ ...options, full: checked })}
              />
              <OptionCheck
                label="FREEZE"
                checked={Boolean(options.freeze)}
                onChange={(checked) => setOptions({ ...options, freeze: checked })}
              />
              <OptionCheck
                label="ANALYZE"
                checked={Boolean(options.analyze)}
                onChange={(checked) => setOptions({ ...options, analyze: checked })}
              />
              <OptionCheck
                label="SKIP_LOCKED"
                checked={Boolean(options.skipLocked)}
                onChange={(checked) => setOptions({ ...options, skipLocked: checked })}
              />
              <OptionCheck
                label="INDEX_CLEANUP"
                checked={Boolean(options.indexCleanup)}
                onChange={(checked) =>
                  setOptions({ ...options, indexCleanup: checked })
                }
              />
              <OptionCheck
                label="VERBOSE"
                checked={Boolean(options.verbose)}
                onChange={(checked) => setOptions({ ...options, verbose: checked })}
              />
            </>
          ) : null}
          {driver === "postgres" && op === "truncate" ? (
            <>
              <OptionCheck
                label={t("重置自增")}
                checked={Boolean(options.restartIdentity)}
                onChange={(checked) =>
                  setOptions({ ...options, restartIdentity: checked })
                }
              />
              <OptionCheck
                label="CASCADE"
                checked={Boolean(options.cascade)}
                onChange={(checked) => setOptions({ ...options, cascade: checked })}
              />
            </>
          ) : null}
          {op === "refreshMv" ? (
            <>
              <OptionCheck
                label="CONCURRENTLY"
                checked={Boolean(options.concurrently)}
                onChange={(checked) =>
                  setOptions({ ...options, concurrently: checked })
                }
              />
              <OptionCheck
                label={t("不带数据")}
                checked={options.withData === false}
                onChange={(checked) => setOptions({ ...options, withData: !checked })}
              />
            </>
          ) : null}
          {op === "enableTrigger" || op === "disableTrigger" ? (
            <OptionCheck
              label={t("仅用户触发器")}
              checked={options.triggerAll === false}
              onChange={(checked) => setOptions({ ...options, triggerAll: !checked })}
            />
          ) : null}
          <span className="spacer" />
          <button className="btn primary" onClick={() => void run()} disabled={busy}>
            {busy ? t("执行中…") : t("执行")}
          </button>
        </div>

        {error ? <div className="designer-error">{error}</div> : null}
        <pre className="ddl-text generator-sql">{sql}</pre>

        {result ? (
          <div className="maintenance-result">
            <div className="import-mapping-head">
              {t("结果（{0} 行）", { 0: result.rows.length })}
            </div>
            <div className="import-preview-scroll">
              <table>
                <thead>
                  <tr>
                    {result.columns.map((column) => (
                      <th key={column.name}>{column.name}</th>
                    ))}
                  </tr>
                </thead>
                <tbody>
                  {result.rows.slice(0, 50).map((row, index) => (
                    <tr key={index}>
                      {row.map((value, at) => (
                        <td key={at}>
                          {value === null ? "NULL" : String(value)}
                        </td>
                      ))}
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </div>
        ) : null}

        <div className="modal-foot">
          <span className="spacer" />
          <button className="btn primary" onClick={onClose}>
            {t("关闭")}
          </button>
        </div>
      </div>
    </div>
  );
}

/** 维护选项的小复选框；选项多时比重复写 label/input 清楚。 */
function OptionCheck({
  label,
  checked,
  onChange,
}: {
  label: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
}) {
  return (
    <label className="search-check">
      <input
        type="checkbox"
        checked={checked}
        onChange={(event) => onChange(event.target.checked)}
      />
      {label}
    </label>
  );
}
