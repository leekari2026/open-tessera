import { useMemo, useState } from "react";
import { t } from "../i18n";
import {
  parseClickHousePlan,
  parseMySqlPlan,
  parsePostgresPlan,
  parseSqlitePlan,
  planCostPercent,
  type PlanKind,
  type PlanNode,
} from "../planTree";

type Props = {
  driver: string;
  /**
   * 执行计划的原始输出：MySQL / PostgreSQL / ClickHouse 是单格 JSON 文本；
   * SQLite 是整个 `EXPLAIN QUERY PLAN` 结果序列化后的 JSON。
   */
  raw: string;
  /** 双击计划里的表节点时打开对应表。 */
  onOpenRelation?: (name: string) => void;
  /** 保存成 `.dbplan` 文件。 */
  onSave?: () => void;
  /** 从 `.dbplan` 文件加载一份只读计划。 */
  onLoad?: () => void;
  onClose: () => void;
};

const KIND_BADGE: Record<PlanKind, string> = {
  scan: "扫",
  index: "索",
  join: "连",
  aggregate: "聚",
  sort: "排",
  limit: "限",
  modify: "写",
  other: "·",
};

function kindTitle(kind: PlanKind): string {
  switch (kind) {
    case "scan":
      return t("扫描");
    case "index":
      return t("索引");
    case "join":
      return t("连接");
    case "aggregate":
      return t("聚合");
    case "sort":
      return t("排序");
    case "limit":
      return t("限制");
    case "modify":
      return t("写入");
    default:
      return t("其他");
  }
}

function PlanTree({
  node,
  depth,
  totalCost,
  onOpenRelation,
}: {
  node: PlanNode;
  depth: number;
  totalCost?: number;
  onOpenRelation?: (name: string) => void;
}) {
  const percent = planCostPercent(node.costValue, totalCost);
  return (
    <div className="plan-node">
      <div className="plan-line" style={{ paddingLeft: depth * 18 }}>
        <span className="plan-bullet">▸</span>
        <span
          className={`plan-kind plan-kind-${node.kind}`}
          title={kindTitle(node.kind)}
        >
          {KIND_BADGE[node.kind]}
        </span>
        <span
          className={`plan-label${node.relation ? " plan-label-link" : ""}`}
          title={node.relation ? t("双击打开表") : undefined}
          onDoubleClick={() => {
            if (node.relation) onOpenRelation?.(node.relation);
          }}
        >
          {node.label}
        </span>
        {node.rowsValue !== undefined ? (
          <span className="plan-tag">{t("{0} 行", { 0: node.rowsValue })}</span>
        ) : null}
        {node.actualRows !== undefined ? (
          <span className="plan-tag">
            {t("实际 {0} 行", { 0: node.actualRows })}
          </span>
        ) : null}
        {node.costValue !== undefined ? (
          <span className="plan-tag">
            {`cost ${node.costValue}`}
            {percent === null ? "" : ` (${percent}%)`}
          </span>
        ) : null}
        {node.actualMs !== undefined ? (
          <span className="plan-tag">{t("实际 {0} ms", { 0: node.actualMs })}</span>
        ) : null}
        {node.note ? <span className="plan-tag">{node.note}</span> : null}
      </div>
      {node.children.map((child, index) => (
        <PlanTree
          key={index}
          node={child}
          depth={depth + 1}
          totalCost={totalCost}
          onOpenRelation={onOpenRelation}
        />
      ))}
    </div>
  );
}

/**
 * 执行计划视图。
 *
 * 四种方言都解析成同一棵树：MySQL / PostgreSQL / ClickHouse 的 JSON 计划，
 * 以及 SQLite 的 `EXPLAIN QUERY PLAN` 结果集。解析失败时退回等宽文本，
 * 至少不会把服务端的原始输出吞掉。
 */
export function ExplainPanel({
  driver,
  raw,
  onOpenRelation,
  onSave,
  onLoad,
  onClose,
}: Props) {
  const [rawView, setRawView] = useState(false);
  const tree = useMemo(() => {
    const text = raw.trim();
    if (driver === "mysql") return parseMySqlPlan(text);
    if (driver === "postgres") return parsePostgresPlan(text);
    if (driver === "clickhouse") return parseClickHousePlan(text);
    if (driver === "sqlite") return parseSqlitePlan(text);
    return null;
  }, [driver, raw]);

  return (
    <div className="explain-panel">
      <div className="explain-head">
        <strong>{t("执行计划")}</strong>
        <div className="side-panel-actions">
          {onSave ? (
            <button className="btn btn-small" onClick={onSave}>
              {t("保存计划…")}
            </button>
          ) : null}
          {onLoad ? (
            <button className="btn btn-small" onClick={onLoad}>
              {t("加载计划…")}
            </button>
          ) : null}
          {tree ? (
            <button
              className="btn btn-small"
              onClick={() => setRawView((previous) => !previous)}
            >
              {rawView ? t("显示计划树") : t("原始输出")}
            </button>
          ) : null}
          <button className="btn btn-small" onClick={onClose}>
            {t("关闭")}</button>
        </div>
      </div>
      <div className="explain-body">
        {tree && !rawView ? (
          <PlanTree
            node={tree}
            depth={0}
            totalCost={tree.costValue}
            onOpenRelation={onOpenRelation}
          />
        ) : (
          <pre className="explain-text">{raw}</pre>
        )}
      </div>
    </div>
  );
}
