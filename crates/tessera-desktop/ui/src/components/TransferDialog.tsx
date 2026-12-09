import { useState } from "react";
import { invoke } from "../platform/core";
import type { Conn } from "../types";
import { t } from "../i18n";

type TransferResult = {
  statements: number;
  affected: number;
  failed: number;
  elapsedMs: number;
};

type Props = {
  conns: Conn[];
  /** 源连接与库的默认值（从对象树右键进来时带上）。 */
  initialSource?: string;
  initialTables?: string[];
  onClose: () => void;
};

/**
 * 库到库数据传输。
 *
 * 做法是「转储成 SQL 再执行」：后端读源库生成脚本，在目标库逐条跑。
 * 跨驱动也能用（MySQL → SQLite 之类），代价是类型按目标方言重新解释。
 */
export function TransferDialog({
  conns,
  initialSource,
  initialTables = [],
  onClose,
}: Props) {
  const connected = conns.filter((conn) => conn.status === "connected");
  const [source, setSource] = useState(initialSource ?? connected[0]?.id ?? "");
  const [target, setTarget] = useState(connected[1]?.id ?? "");
  const [dropTarget, setDropTarget] = useState(true);
  const [clearTarget, setClearTarget] = useState(false);
  const [ignoreErrors, setIgnoreErrors] = useState(false);
  const [insertStrategy, setInsertStrategy] = useState("error");
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<TransferResult | null>(null);
  const [error, setError] = useState<string | null>(null);

  const sourceConn = connected.find((conn) => conn.id === source);
  // 源库当前 namespace 下的表，作为「要传哪些表」的默认集合。
  const sourceTables =
    sourceConn && initialTables.length === 0
      ? Object.values(sourceConn.tables).flat()
      : [];

  const run = async () => {
    if (!source || !target) {
      setError(t("请选择源连接与目标连接"));
      return;
    }
    if (source === target) {
      setError(t("源与目标不能是同一个连接"));
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const stats = await invoke<TransferResult>("transfer_tables", {
        sourceConn: source,
        targetConn: target,
        tables: initialTables,
        dropTarget,
        clearTarget,
        ignoreErrors,
        insertStrategy,
      });
      setResult(stats);
    } catch (cause) {
      setError(String(cause));
      setResult(null);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div
        className="modal transfer-modal"
        onClick={(event) => event.stopPropagation()}
      >
        <div className="modal-head">
          <strong>{t("数据传输")}</strong>
          <button className="btn btn-small" onClick={onClose}>
            {t("关闭")}</button>
        </div>

        <div className="transfer-body">
          <Row label={t("源连接")}>
            <select value={source} onChange={(event) => setSource(event.target.value)}>
              {connected.map((conn) => (
                <option key={conn.id} value={conn.id}>
                  {conn.name}
                </option>
              ))}
            </select>
          </Row>
          <Row label={t("目标连接")}>
            <select value={target} onChange={(event) => setTarget(event.target.value)}>
              {connected.map((conn) => (
                <option key={conn.id} value={conn.id}>
                  {conn.name}
                </option>
              ))}
            </select>
          </Row>
          <Row label={t("范围")}>
            <span className="transfer-note">
              {initialTables.length > 0
                ? t("选中的 {0} 张表", { 0: initialTables.length })
                : sourceTables.length > 0
                  ? t("源库当前的全部表（{0} 张）", { 0: sourceTables.length })
                  : t("源库的全部表")}
            </span>
          </Row>
          <label className="settings-row settings-check">
            <input
              type="checkbox"
              checked={dropTarget}
              onChange={(event) => setDropTarget(event.target.checked)}
            />
            <span>{t("目标表已存在时先删除")}</span>
          </label>
          <label className="search-check">
            <input
              type="checkbox"
              checked={clearTarget}
              disabled={dropTarget}
              onChange={(event) => setClearTarget(event.target.checked)}
            />
            <span>{t("传输前清空目标表")}</span>
          </label>
          <label className="search-check">
            <input
              type="checkbox"
              checked={ignoreErrors}
              onChange={(event) => setIgnoreErrors(event.target.checked)}
            />
            <span>{t("出错后继续")}</span>
          </label>
          <label>
            {t("遇到重复键时")}
            <select
              value={insertStrategy}
              onChange={(event) => setInsertStrategy(event.target.value)}
            >
              <option value="error">{t("报错")}</option>
              <option value="ignore">{t("忽略")}</option>
            </select>
          </label>

          {error ? <div className="side-panel-error">{error}</div> : null}

          {result ? (
            <div className="transfer-result">
              {t("执行")}{" "}{result.statements.toLocaleString()} {t("条语句 · 影响")}{" "}
              {result.affected.toLocaleString()} {t("行 · 耗时")}{" "}
              {(result.elapsedMs / 1000).toFixed(1)} {t("秒")}{" "}{result.failed > 0 ? (
                <span className="transfer-failed">
                  {" "}
                  · {result.failed} {t("条失败")}</span>
              ) : null}
            </div>
          ) : null}

          <div className="transfer-actions">
            <button
              className="btn primary"
              onClick={() => void run()}
              disabled={busy}
            >
              {busy ? t("传输中…") : t("开始传输")}
            </button>
          </div>

          {busy ? (
            <div className="transfer-note">
              {t("传输在后台进行，大库可能需要几分钟。完成后会显示结果。")}</div>
          ) : null}
        </div>
      </div>
    </div>
  );
}

function Row({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <label className="settings-row">
      <span className="settings-label">{label}</span>
      <span className="settings-control">{children}</span>
    </label>
  );
}