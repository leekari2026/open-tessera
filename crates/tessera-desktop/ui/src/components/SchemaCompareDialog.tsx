import { useMemo, useState } from "react";
import { invoke } from "../platform/core";
import type { Conn } from "../types";
import { t } from "../i18n";

/** 一列的具体变化，与后端 `ColumnChangeDto` 对齐。 */
type ColumnChange = {
  name: string;
  beforeType: string | null;
  afterType: string | null;
  /** 类型 / 可空 / 默认值 / 注释 / 自增 / 排序规则。 */
  fields: string[];
};

/** 一张表的差异摘要，与后端 `ModifiedTableDto` 对齐。 */
type ModifiedTable = {
  table: string;
  addedColumns: string[];
  removedColumns: string[];
  modifiedColumns: ColumnChange[];
  primaryKeyChanged: boolean;
  addedIndexes: string[];
  removedIndexes: string[];
  addedForeignKeys: string[];
  removedForeignKeys: string[];
  addedUniques: string[];
  removedUniques: string[];
  commentChanged: boolean;
};

/** 结构对比结果，与后端 `SchemaCompareResult` 对齐。 */
type CompareResult = {
  addedTables: string[];
  removedTables: string[];
  modifiedTables: ModifiedTable[];
  problems: string[];
  script: string;
};

type Props = {
  conns: Conn[];
  onClose: () => void;
};

function namespaceOptions(conn: Conn | undefined): { value: string; label: string }[] {
  if (!conn) return [{ value: "", label: t("默认") }];
  return [
    { value: "", label: t("默认") },
    ...conn.namespaces.map((namespace) => ({
      value: namespace,
      label: namespace,
    })),
  ];
}

/**
 * 结构对比对话框。
 *
 * 可以选两个连接，也可以选同一连接下的两个库 / 模式。跨方言的类型系统
 * 差异太大，后端直接拒绝。
 */
export function SchemaCompareDialog({ conns, onClose }: Props) {
  const connected = conns.filter((conn) => conn.status === "connected");
  const [sourceConn, setSourceConn] = useState(connected[0]?.id ?? "");
  const [sourceNs, setSourceNs] = useState("");
  const [targetConn, setTargetConn] = useState(
    connected[1]?.id ?? connected[0]?.id ?? "",
  );
  const [targetNs, setTargetNs] = useState("");
  const [result, setResult] = useState<CompareResult | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const source = connected.find((conn) => conn.id === sourceConn);
  const target = connected.find((conn) => conn.id === targetConn);
  const sourceNamespaces = useMemo(() => namespaceOptions(source), [source]);
  const targetNamespaces = useMemo(() => namespaceOptions(target), [target]);

  const compare = async () => {
    if (!sourceConn || !targetConn) {
      setError(t("请选择两个连接"));
      return;
    }
    if (sourceConn === targetConn && sourceNs === targetNs) {
      setError(t("请选择不同的库或模式"));
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const found = await invoke<CompareResult>("compare_schemas", {
        sourceConn,
        sourceNamespace: sourceNs || null,
        targetConn,
        targetNamespace: targetNs || null,
      });
      setResult(found);
    } catch (cause) {
      setError(String(cause));
      setResult(null);
    } finally {
      setBusy(false);
    }
  };

  const copyScript = async () => {
    if (!result?.script) return;
    try {
      await navigator.clipboard.writeText(result.script);
    } catch {
      // 剪贴板不可用时退到选中文本
    }
  };

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div
        className="modal compare-modal"
        onClick={(event) => event.stopPropagation()}
      >
        <div className="modal-head">
          <strong>{t("结构对比")}</strong>
          <button className="btn btn-small" onClick={onClose}>
            {t("关闭")}
          </button>
        </div>

        <div className="compare-pickers">
          <label>
            <span>{t("源（要改的）")}</span>
            <select
              value={sourceConn}
              onChange={(event) => {
                setSourceConn(event.target.value);
                setSourceNs("");
              }}
            >
              {connected.map((conn) => (
                <option key={conn.id} value={conn.id}>
                  {conn.name}
                </option>
              ))}
            </select>
          </label>
          <label>
            <span>{t("库 / 模式")}</span>
            <select
              value={sourceNs}
              onChange={(event) => setSourceNs(event.target.value)}
            >
              {sourceNamespaces.map((option) => (
                <option key={option.value} value={option.value}>
                  {option.label}
                </option>
              ))}
            </select>
          </label>
          <label>
            <span>{t("目标（想变成的）")}</span>
            <select
              value={targetConn}
              onChange={(event) => {
                setTargetConn(event.target.value);
                setTargetNs("");
              }}
            >
              {connected.map((conn) => (
                <option key={conn.id} value={conn.id}>
                  {conn.name}
                </option>
              ))}
            </select>
          </label>
          <label>
            <span>{t("库 / 模式")}</span>
            <select
              value={targetNs}
              onChange={(event) => setTargetNs(event.target.value)}
            >
              {targetNamespaces.map((option) => (
                <option key={option.value} value={option.value}>
                  {option.label}
                </option>
              ))}
            </select>
          </label>
          <button
            className="btn btn-small primary"
            onClick={() => void compare()}
            disabled={busy}
          >
            {busy ? t("对比中…") : t("开始对比")}
          </button>
        </div>

        {error ? <div className="side-panel-error">{error}</div> : null}

        <div className="compare-body">
          {!result ? (
            <div className="side-panel-empty">
              {t("选择连接和库后点「开始对比」")}
            </div>
          ) : (
            <>
              <div className="compare-summary">
                {result.addedTables.length === 0 &&
                result.removedTables.length === 0 &&
                result.modifiedTables.length === 0 ? (
                  <span className="compare-same">{t("两个库结构一致")}</span>
                ) : (
                  <>
                    {t("新增")} {result.addedTables.length} {t("表 · 删除")}{" "}
                    {result.removedTables.length} {t("表 · 修改")}{" "}
                    {result.modifiedTables.length} {t("表")}
                  </>
                )}
              </div>

              {result.problems.length > 0 ? (
                <div className="compare-problems">
                  {result.problems.map((problem) => (
                    <div key={problem}>{problem}</div>
                  ))}
                </div>
              ) : null}

              <div className="compare-tables">
                {result.addedTables.map((table) => (
                  <div key={`add-${table}`} className="compare-row add">
                    <span className="compare-badge">+</span> {table}
                  </div>
                ))}
                {result.removedTables.map((table) => (
                  <div key={`del-${table}`} className="compare-row remove">
                    <span className="compare-badge">−</span> {table}
                  </div>
                ))}
                {result.modifiedTables.map((table) => (
                  <details key={`mod-${table.table}`} className="compare-change">
                    <summary className="compare-row modify">
                      <span className="compare-badge">~</span>
                      <span className="compare-table-name">{table.table}</span>
                    </summary>
                    <ul className="compare-detail-list">
                      {table.addedColumns.length > 0 ? (
                        <li>
                          {t("新增列")}：{table.addedColumns.join(", ")}
                        </li>
                      ) : null}
                      {table.removedColumns.length > 0 ? (
                        <li>
                          {t("删除列")}：{table.removedColumns.join(", ")}
                        </li>
                      ) : null}
                      {table.modifiedColumns.map((column) => (
                        <li key={`col-${column.name}`}>
                          {column.name}：
                          {column.beforeType ?? "—"} → {column.afterType ?? "—"}
                          {column.fields.length > 0
                            ? `（${column.fields.join("、")}）`
                            : ""}
                        </li>
                      ))}
                      {table.primaryKeyChanged ? <li>{t("主键有变化")}</li> : null}
                      {table.addedIndexes.length > 0 ? (
                        <li>
                          {t("新增索引")}：{table.addedIndexes.join(", ")}
                        </li>
                      ) : null}
                      {table.removedIndexes.length > 0 ? (
                        <li>
                          {t("删除索引")}：{table.removedIndexes.join(", ")}
                        </li>
                      ) : null}
                      {table.addedForeignKeys.length > 0 ? (
                        <li>
                          {t("新增外键")}：{table.addedForeignKeys.join(", ")}
                        </li>
                      ) : null}
                      {table.removedForeignKeys.length > 0 ? (
                        <li>
                          {t("删除外键")}：{table.removedForeignKeys.join(", ")}
                        </li>
                      ) : null}
                      {table.addedUniques.length > 0 ? (
                        <li>
                          {t("新增唯一约束")}：{table.addedUniques.join(", ")}
                        </li>
                      ) : null}
                      {table.removedUniques.length > 0 ? (
                        <li>
                          {t("删除唯一约束")}：{table.removedUniques.join(", ")}
                        </li>
                      ) : null}
                      {table.commentChanged ? <li>{t("表注释有变化")}</li> : null}
                    </ul>
                  </details>
                ))}
              </div>

              {result.script ? (
                <div className="compare-script">
                  <div className="compare-script-head">
                    <span>{t("迁移脚本")}</span>
                    <button className="btn btn-small" onClick={() => void copyScript()}>
                      {t("复制")}
                    </button>
                  </div>
                  <pre>{result.script}</pre>
                </div>
              ) : null}
            </>
          )}
        </div>
      </div>
    </div>
  );
}
