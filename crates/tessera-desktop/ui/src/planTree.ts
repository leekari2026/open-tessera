/** 执行计划节点的统一类型：不同方言的节点名归一到这几类。 */
export type PlanKind =
  | "scan"
  | "index"
  | "join"
  | "aggregate"
  | "sort"
  | "limit"
  | "modify"
  | "other";

/** 解析后的计划节点；显示文本由组件按语言格式化。 */
export type PlanNode = {
  label: string;
  kind: PlanKind;
  /** 估算代价（MySQL / PostgreSQL）。 */
  costValue?: number;
  /** 估算行数（MySQL / PostgreSQL）。 */
  rowsValue?: number;
  /** `EXPLAIN ANALYZE` 的实际行数。 */
  actualRows?: number;
  /** `EXPLAIN ANALYZE` 的实际总耗时（毫秒）。 */
  actualMs?: number;
  /** 可跳转的表名。 */
  relation?: string;
  /** 用到的索引。 */
  index?: string;
  /** MySQL `key:` 之类的补充说明。 */
  note?: string;
  children: PlanNode[];
};

/**
 * 从计划节点名推断类型。
 *
 * 顺序有讲究：`Index Scan` 里也有 `scan`，必须先判索引；
 * `Bitmap Index Scan` 也算索引；`Seq Scan` / `Table Scan` / ClickHouse
 * 的 `ReadFromMergeTree` 算全表扫描。
 */
export function planKind(label: string): PlanKind {
  const text = label.toLowerCase();
  if (/(update on|insert on|delete on|modify|mutation)/.test(text)) {
    return "modify";
  }
  if (/(hash join|nested loop|merge join|join)/.test(text)) {
    return "join";
  }
  if (/(index only scan|index scan|index lookup|bitmap index|index cond)/.test(text)) {
    return "index";
  }
  if (/(seq scan|table scan|scan|readfrom|read in order)/.test(text)) {
    return "scan";
  }
  if (/(aggregat|group|unique|distinct)/.test(text)) {
    return "aggregate";
  }
  if (/(sort|order by)/.test(text)) {
    return "sort";
  }
  if (/(limit|top-n|offset)/.test(text)) {
    return "limit";
  }
  return "other";
}

/** 节点代价占根节点的百分比；缺代价或根代价为 0 时返回 null。 */
export function planCostPercent(
  cost: number | undefined,
  total: number | undefined,
): number | null {
  if (cost === undefined || total === undefined) return null;
  if (!Number.isFinite(cost) || !Number.isFinite(total) || total <= 0) return null;
  const percent = (cost / total) * 100;
  if (!Number.isFinite(percent)) return null;
  // 小于 10% 的节点保留一位小数，否则四舍五入到整数。
  return percent >= 10 ? Math.round(percent) : Math.round(percent * 10) / 10;
}

const numberOrUndefined = (value: unknown): number | undefined =>
  typeof value === "number" && Number.isFinite(value) ? value : undefined;

/** MySQL 的访问方式 → 节点类型（`ALL` 是全表扫描）。 */
function mySqlAccessKind(access: string): PlanKind {
  const text = access.toLowerCase();
  if (text === "all" || text === "") return "scan";
  if (/(index|range|ref|fulltext)/.test(text)) return "index";
  return "other";
}

/** MySQL `EXPLAIN FORMAT=JSON` → 计划树。 */
export function parseMySqlPlan(text: string): PlanNode | null {
  try {
    const parsed = JSON.parse(text) as {
      query_block?: Record<string, unknown>;
    };
    if (!parsed.query_block) return null;
    return mySqlBlock(parsed.query_block, "Query Block");
  } catch {
    return null;
  }
}

function mySqlBlock(block: Record<string, unknown>, label: string): PlanNode {
  const node: PlanNode = {
    label,
    kind: planKind(label),
    children: [],
  };
  const costInfo = block.cost_info as
    | { query_cost?: string; read_cost?: string }
    | undefined;
  if (costInfo?.query_cost) {
    node.costValue = numberOrUndefined(Number(costInfo.query_cost));
  }

  const table = block.table as Record<string, unknown> | undefined;
  if (table) {
    const access = String(table.access_type ?? "");
    const name = String(table.table_name ?? "");
    const cost = table.cost_info as { read_cost?: string } | undefined;
    node.children.push({
      label: `${name}${access ? ` (${access})` : ""}`,
      kind: mySqlAccessKind(access),
      note: typeof table.key === "string" ? `key: ${table.key}` : undefined,
      rowsValue: numberOrUndefined(table.rows_examined_per_scan),
      costValue: cost?.read_cost
        ? numberOrUndefined(Number(cost.read_cost))
        : undefined,
      relation: name || undefined,
      index: typeof table.key === "string" ? table.key : undefined,
      children: [],
    });
  }

  for (const [key, kind] of [
    ["ordering_operation", "sort"],
    ["grouping_operation", "aggregate"],
    ["duplicates_removal", "aggregate"],
  ] as const) {
    const inner = block[key] as Record<string, unknown> | undefined;
    if (inner) {
      const child = mySqlBlock(inner, key.replace(/_/g, " "));
      child.kind = kind;
      node.children.push(child);
    }
  }

  const nested = block.nested_loop as Record<string, unknown>[] | undefined;
  if (Array.isArray(nested)) {
    for (const item of nested) {
      if (item.table) {
        node.children.push(mySqlBlock(item, "table"));
      }
    }
  }

  if (block.union_result) {
    node.children.push({
      label: "UNION RESULT",
      kind: "aggregate",
      children: [],
    });
  }

  return node;
}

/** PostgreSQL `EXPLAIN (FORMAT JSON)` → 计划树。 */
export function parsePostgresPlan(text: string): PlanNode | null {
  try {
    const parsed = JSON.parse(text) as
      | { Plan?: Record<string, unknown> }[]
      | { Plan?: Record<string, unknown> };
    const root = Array.isArray(parsed) ? parsed[0] : parsed;
    if (!root?.Plan) return null;
    return pgNode(root.Plan);
  } catch {
    return null;
  }
}

function pgNode(plan: Record<string, unknown>): PlanNode {
  const rawType = String(plan["Node Type"] ?? "Plan");
  // ModifyTable 的实际动作在 Operation 里（Update / Insert / Delete）。
  const operation =
    rawType === "ModifyTable" && typeof plan.Operation === "string"
      ? plan.Operation
      : undefined;
  const nodeType = operation ? `${rawType} (${operation})` : rawType;
  const relation =
    typeof plan["Relation Name"] === "string"
      ? plan["Relation Name"]
      : undefined;
  const index =
    typeof plan["Index Name"] === "string" ? plan["Index Name"] : undefined;
  const parts: string[] = [];
  if (relation) parts.push(relation);
  if (index) parts.push(`index ${index}`);
  const label = parts.length ? `${nodeType} · ${parts.join(" ")}` : nodeType;

  const children: PlanNode[] = [];
  const inner = plan.Plans;
  if (Array.isArray(inner)) {
    for (const child of inner) {
      children.push(pgNode(child as Record<string, unknown>));
    }
  }

  return {
    label,
    kind: planKind(label),
    costValue: numberOrUndefined(plan["Total Cost"]),
    rowsValue: numberOrUndefined(plan["Plan Rows"]),
    actualRows: numberOrUndefined(plan["Actual Rows"]),
    actualMs: numberOrUndefined(plan["Actual Total Time"]),
    relation,
    index,
    children,
  };
}

/**
 * ClickHouse `EXPLAIN json=1` → 计划树。
 *
 * 输出形状和 PostgreSQL 的 JSON 计划一致（`Plan` / `Node Type` / `Plans`），
 * 只是表名放在 `Description` 里（如 `shop.events`）。
 */
export function parseClickHousePlan(text: string): PlanNode | null {
  try {
    const parsed = JSON.parse(text) as
      | { Plan?: Record<string, unknown> }[]
      | { Plan?: Record<string, unknown> };
    const root = Array.isArray(parsed) ? parsed[0] : parsed;
    if (!root?.Plan) return null;
    return clickHouseNode(root.Plan);
  } catch {
    return null;
  }
}

function clickHouseNode(plan: Record<string, unknown>): PlanNode {
  const nodeType = String(plan["Node Type"] ?? "Plan");
  const description =
    typeof plan.Description === "string" ? plan.Description : undefined;
  const label = description ? `${nodeType} · ${description}` : nodeType;
  // `ReadFromMergeTree · shop.events` 里的 Description 是「库.表」，
  // 双击跳转只认表名，库由当前查询的 namespace 决定。
  const relation = description && /^[\w$]+\.[\w$]+$/.test(description)
    ? description.split(".").pop()
    : undefined;

  const children: PlanNode[] = [];
  const inner = plan.Plans;
  if (Array.isArray(inner)) {
    for (const child of inner) {
      children.push(clickHouseNode(child as Record<string, unknown>));
    }
  }

  return {
    label,
    kind: planKind(label),
    relation,
    children,
  };
}

/**
 * SQLite `EXPLAIN QUERY PLAN` → 计划树。
 *
 * 输入是整个结果集序列化后的 JSON：每行 `[id, parent, notused, detail]`，
 * `parent` 指向父节点的 `id`，0 表示根。复合查询可能有多个根，用一个
 * 虚拟根把它们串起来。
 */
export function parseSqlitePlan(text: string): PlanNode | null {
  let rows: unknown;
  try {
    rows = JSON.parse(text);
  } catch {
    return null;
  }
  if (!Array.isArray(rows)) return null;
  const nodes = new Map<number, PlanNode>();
  const parents: { id: number; parent: number }[] = [];

  for (const row of rows) {
    if (!Array.isArray(row) || row.length < 4) continue;
    const id = Number(row[0]);
    const parent = Number(row[1]);
    const detail = String(row[3] ?? "");
    if (!Number.isFinite(id) || !Number.isFinite(parent)) continue;
    nodes.set(id, {
      label: detail || `#${id}`,
      kind: sqliteKind(detail),
      children: [],
    });
    parents.push({ id, parent });
  }
  if (nodes.size === 0) return null;

  const roots: PlanNode[] = [];
  for (const { id, parent } of parents) {
    const node = nodes.get(id);
    if (!node) continue;
    const parentNode = nodes.get(parent);
    if (parent !== 0 && parentNode) {
      parentNode.children.push(node);
    } else {
      roots.push(node);
    }
  }

  if (roots.length === 1) return roots[0];
  return { label: "Query Plan", kind: "other", children: roots };
}

function sqliteKind(detail: string): PlanKind {
  // 顺序：先认索引（"SEARCH ... USING COVERING INDEX" 也算索引），
  // 再认扫描，最后看临时 B 树 / 排序。
  if (/USING (COVERING )?INDEX/i.test(detail)) return "index";
  if (/^SEARCH/i.test(detail)) return "index";
  if (/^SCAN/i.test(detail)) return "scan";
  if (/(TEMP B-TREE|ORDER BY|SORT)/i.test(detail)) return "sort";
  return "other";
}
