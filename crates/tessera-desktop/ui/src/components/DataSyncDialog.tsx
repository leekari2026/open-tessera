import { useMemo, useState } from "react";
import { invoke } from "../platform/core";
import type { Conn } from "../types";
import { t } from "../i18n";

/** 一条行差异，与后端 `RowChange` 对齐（tagged by `kind`）。 */
export type RowChange =
  | { kind: "insert"; key: string; sql: string }
  | { kind: "update"; key: string; columns: string[]; sql: string }
  | { kind: "delete"; key: string; sql: string };

/** 同步计划，与后端 `SyncPlan` 对齐。 */
export type SyncPlan = {
  changes: RowChange[];
  problems: string[];
};

type Props = {
  conns: Conn[];
  /** 当前表数据页的表，作为目标默认值。 */
  initialTarget?: { connId: string; namespace: string | null; table: string };
  onClose: () => void;
};

/**
 * 数据同步对话框。
 *
 * 比较两张表的行，生成 INSERT / UPDATE / DELETE。
 * 只生成 SQL，执行要用户确认——这是破坏性操作，不能顺手就跑。
 */
/** 表引用：同一个连接里不同 namespace 可能有同名表，必须带着 namespace 比较。 */
type TableRef = { namespace: string | null; name: string };

const refValue = (ref: TableRef) => `${ref.namespace ?? ""}\u0000${ref.name}`;

function parseRef(value: string): TableRef | null {
  if (!value) return null;
  const [namespace, name] = value.split("\u0000");
  return { namespace: namespace === "" ? null : namespace, name };
}

const refLabel = (ref: TableRef) =>
  ref.namespace ? `${ref.namespace}.${ref.name}` : ref.name;

export function DataSyncDialog({ conns, initialTarget, onClose }: Props) {
  const connected = conns.filter((conn) => conn.status === "connected");
  const [sourceConn, setSourceConn] = useState(connected[0]?.id ?? "");
  const [sourceTable, setSourceTable] = useState("");
  const [targetConn, setTargetConn] = useState(initialTarget?.connId ?? connected[1]?.id ?? "");
  const [targetTable, setTargetTable] = useState(
    initialTarget
      ? refValue({ namespace: initialTarget.namespace, name: initialTarget.table })
      : "",
  );
  const [plan, setPlan] = useState<SyncPlan | null>(null);
  const [busy, setBusy] = useState(false);
  const [applying, setApplying] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [done, setDone] = useState<string | null>(null);

  const sourceConnObj = connected.find((conn) => conn.id === sourceConn);
  const targetConnObj = connected.find((conn) => conn.id === targetConn);

  /** 某个连接下所有表（拍平各 namespace，保留 namespace）。 */
  const tablesOf = (conn: Conn | undefined): TableRef[] =>
    conn
      ? Object.entries(conn.tables).flatMap(([namespace, list]) =>
          list
            .filter((table) => table.kind === "table")
            .map((table) => ({
              namespace: namespace === "" ? null : namespace,
              name: table.name,
            })),
        )
      : [];

  const sourceTables = useMemo(() => tablesOf(sourceConnObj), [sourceConnObj]);
  const targetTables = useMemo(() => tablesOf(targetConnObj), [targetConnObj]);

  const compare = async () => {
    const source = parseRef(sourceTable);
    const target = parseRef(targetTable);
    if (!sourceConn || !targetConn || !source || !target) {
      setError(t("请选择源表与目标表"));
      return;
    }
    setBusy(true);
    setError(null);
    setDone(null);
    try {
      const found = await invoke<SyncPlan>("diff_table_data", {
        sourceConn,
        sourceNamespace: source.namespace,
        sourceTable: source.name,
        targetConn,
        targetNamespace: target.namespace,
        targetTable: target.name,
      });
      setPlan(found);
    } catch (cause) {
      setError(String(cause));
      setPlan(null);
    } finally {
      setBusy(false);
    }
  };

  /** 执行同步：按 DELETE → UPDATE → INSERT 的顺序，先删后加更安全。 */
  const apply = async () => {
    const target = parseRef(targetTable);
    if (!plan || plan.changes.length === 0 || !target) return;
    if (
      !window.confirm(
        t("将在目标表执行 {0} 条变更。这个操作不可撤销，确定继续？", { 0: plan.changes.length }),
      )
    ) {
      return;
    }
    setApplying(true);
    setError(null);
    try {
      // 顺序很重要：先删（腾出主键）、再改、最后加。
      const ordered = [
        ...plan.changes.filter((change) => change.kind === "delete"),
        ...plan.changes.filter((change) => change.kind === "update"),
        ...plan.changes.filter((change) => change.kind === "insert"),
      ];
      for (const change of ordered) {
        await invoke("execute", {
          connId: targetConn,
          sql: change.sql,
          maxRows: 1,
          namespace: target.namespace,
        });
      }
      setDone(t("已执行 {0} 条变更", { 0: ordered.length }));
      setPlan(null);
    } catch (cause) {
      setError(String(cause));
    } finally {
      setApplying(false);
    }
  };

  const counts = useMemo(() => {
    if (!plan) return { insert: 0, update: 0, delete: 0 };
    return {
      insert: plan.changes.filter((c) => c.kind === "insert").length,
      update: plan.changes.filter((c) => c.kind === "update").length,
      delete: plan.changes.filter((c) => c.kind === "delete").length,
    };
  }, [plan]);

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div
        className="modal sync-modal"
        onClick={(event) => event.stopPropagation()}
      >
        <div className="modal-head">
          <strong>{t("数据同步")}</strong>
          <button className="btn btn-small" onClick={onClose}>
            {t("关闭")}</button>
        </div>

        <div className="sync-pickers">
          <div className="sync-side">
            <div className="sync-side-title">{t("源（以它为准）")}</div>
            <select
              value={sourceConn}
              onChange={(event) => {
                setSourceConn(event.target.value);
                setSourceTable("");
              }}
            >
              {connected.map((conn) => (
                <option key={conn.id} value={conn.id}>
                  {conn.name}
                </option>
              ))}
            </select>
            <select
              value={sourceTable}
              onChange={(event) => setSourceTable(event.target.value)}
            >
              <option value="">{t("选择表")}</option>
              {sourceTables.map((table) => (
                <option key={refValue(table)} value={refValue(table)}>
                  {refLabel(table)}
                </option>
              ))}
            </select>
          </div>

          <div className="sync-arrow">→</div>

          <div className="sync-side">
            <div className="sync-side-title">{t("目标（要被改的）")}</div>
            <select
              value={targetConn}
              onChange={(event) => {
                setTargetConn(event.target.value);
                setTargetTable("");
              }}
            >
              {connected.map((conn) => (
                <option key={conn.id} value={conn.id}>
                  {conn.name}
                </option>
              ))}
            </select>
            <select
              value={targetTable}
              onChange={(event) => setTargetTable(event.target.value)}
            >
              <option value="">{t("选择表")}</option>
              {targetTables.map((table) => (
                <option key={refValue(table)} value={refValue(table)}>
                  {refLabel(table)}
                </option>
              ))}
            </select>
          </div>
        </div>

        <div className="sync-actions">
          <button
            className="btn btn-small primary"
            onClick={() => void compare()}
            disabled={busy || applying}
          >
            {busy ? t("比较中…") : t("比较")}
          </button>
          {plan && plan.changes.length > 0 ? (
            <button
              className="btn btn-small danger"
              onClick={() => void apply()}
              disabled={applying}
            >
              {applying ? t("执行中…") : t("执行 {0} 条变更", { 0: plan.changes.length })}
            </button>
          ) : null}
        </div>

        {error ? <div className="side-panel-error">{error}</div> : null}
        {done ? <div className="sync-done">{done}</div> : null}

        <div className="sync-body">
          {!plan ? (
            <div className="side-panel-empty">
              {t("选择源表与目标表后点「比较」")}</div>
          ) : plan.problems.length > 0 ? (
            <div className="compare-problems">
              {plan.problems.map((problem) => (
                <div key={problem}>{problem}</div>
              ))}
            </div>
          ) : plan.changes.length === 0 ? (
            <div className="compare-same">{t("两张表数据一致")}</div>
          ) : (
            <>
              <div className="sync-summary">
                {t("新增")}{" "}{counts.insert} {t("· 修改")}{" "}{counts.update} {t("· 删除")}{" "}{counts.delete}
              </div>
              <div className="sync-changes">
                {plan.changes.map((change, index) => (
                  <div key={index} className={`sync-row ${change.kind}`}>
                    <span className="sync-badge">
                      {change.kind === "insert"
                        ? "+"
                        : change.kind === "update"
                          ? "~"
                          : "−"}
                    </span>
                    <span className="sync-key">{change.key}</span>
                    {change.kind === "update" ? (
                      <span className="sync-columns">{change.columns.join(", ")}</span>
                    ) : null}
                    <code className="sync-sql" title={change.sql}>
                      {change.sql.length > 90
                        ? `${change.sql.slice(0, 90)}…`
                        : change.sql}
                    </code>
                  </div>
                ))}
              </div>
            </>
          )}
        </div>
      </div>
    </div>
  );
}