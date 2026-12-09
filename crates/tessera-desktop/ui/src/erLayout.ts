/**
 * ER 图的分层布局：被引用的表（父表）排在左边，引用它的表排在右边；
 * 同一层里按连接关系的重心排序，尽量让连线少交叉。
 *
 * 纯函数，不碰 DOM；尺寸按字符宽度估算，渲染时再由 `ErDiagram` 平移和缩放。
 */

import type { TableKind } from "./types";

export type ErNode = {
  name: string;
  kind: TableKind;
  /** 列数（不含表头）。 */
  rows: number;
};

/** 一条外键连线：`from` 是持有外键的表（子表），`to` 是被引用的表（父表）。 */
export type ErEdge = {
  id: string;
  from: string;
  /** 子表里外键列的下标。 */
  fromRow: number;
  to: string;
  /** 父表里被引用列的下标。 */
  toRow: number;
};

export const ER_ROW_HEIGHT = 18;
export const ER_HEADER_HEIGHT = 26;
export const ER_GAP_X = 88;
export const ER_GAP_Y = 28;
export const ER_MIN_WIDTH = 150;
/** 每个字符的估算宽度（与渲染时的字号对应）。 */
const CHAR_WIDTH = 7;
/** 文本两侧留白（主键标记 + 内边距）。 */
const BOX_PADDING = 44;

export type ErBox = {
  x: number;
  y: number;
  width: number;
  height: number;
  /** 每一行中心相对表头底边的纵坐标，连线端点用。 */
  rowYs: number[];
};

export type ErLayout = {
  boxes: Record<string, ErBox>;
  width: number;
  height: number;
};

/** 估算文本宽度：中日韩字符按 2 个单位，其余按 1 个。 */
export function textUnits(text: string): number {
  let units = 0;
  for (const ch of text) {
    units += ch.charCodeAt(0) > 0x2e7f ? 2 : 1;
  }
  return units;
}

/** 一张表画成多宽：至少 `ER_MIN_WIDTH`，表名和列名放得下。 */
export function boxWidth(node: ErNode, longestLabel: number): number {
  const text = Math.max(textUnits(node.name), longestLabel) * CHAR_WIDTH;
  return Math.max(ER_MIN_WIDTH, Math.ceil(text + BOX_PADDING));
}

/** 每张表所在层的下标：没有父表的在第 0 层，其余比它最右的父表再靠右一层。 */
export function assignLayers(nodes: ErNode[], edges: ErEdge[]): Map<string, number> {
  const parents = new Map<string, string[]>();
  for (const node of nodes) parents.set(node.name, []);
  for (const edge of edges) {
    // 自引用画不出有意义的连线，忽略。
    if (edge.from === edge.to || !parents.has(edge.from) || !parents.has(edge.to)) continue;
    parents.get(edge.from)!.push(edge.to);
  }
  const layers = new Map<string, number>();
  const visiting = new Set<string>();
  const resolve = (name: string): number => {
    const known = layers.get(name);
    if (known !== undefined) return known;
    // 回到正在计算的表说明有环：这条边不再往上推，否则会无限递归。
    if (visiting.has(name)) return 0;
    visiting.add(name);
    let value = 0;
    for (const parent of parents.get(name)!) {
      value = Math.max(value, resolve(parent) + 1);
    }
    visiting.delete(name);
    layers.set(name, value);
    return value;
  };
  for (const node of nodes) resolve(node.name);
  return layers;
}

/** 按相邻层里连接对象的位置排序：连到上面那行附近的表排在一起，连线就不容易交叉。 */
function sortByNeighbors(
  layer: string[],
  adjacent: string[],
  neighborsOf: Map<string, Set<string>>,
): string[] {
  const index = new Map(adjacent.map((name, i) => [name, i]));
  const score = (name: string, fallback: number): number => {
    const linked = [...(neighborsOf.get(name) ?? [])]
      .map((other) => index.get(other))
      .filter((position): position is number => position !== undefined);
    // 没有连接的表保持在原位附近。
    return linked.length > 0
      ? linked.reduce((sum, position) => sum + position, 0) / linked.length
      : fallback;
  };
  return layer
    .map((name, i) => ({ name, score: score(name, i) }))
    .sort((a, b) => a.score - b.score)
    .map((item) => item.name);
}

/** 计算整张图的布局。 */
export function layoutEr(nodes: ErNode[], edges: ErEdge[], labels: Record<string, number>): ErLayout {
  if (nodes.length === 0) return { boxes: {}, width: 0, height: 0 };
  const layers = assignLayers(nodes, edges);
  const depth = Math.max(...layers.values()) + 1;
  const columns: string[][] = Array.from({ length: depth }, () => []);
  // 初始顺序按名字，保证同样的输入得到同样的图。
  for (const node of [...nodes].sort((a, b) => a.name.localeCompare(b.name))) {
    columns[layers.get(node.name)!].push(node.name);
  }
  const parentsOf = new Map<string, Set<string>>();
  const childrenOf = new Map<string, Set<string>>();
  for (const node of nodes) {
    parentsOf.set(node.name, new Set());
    childrenOf.set(node.name, new Set());
  }
  for (const edge of edges) {
    if (edge.from === edge.to || !parentsOf.has(edge.from) || !parentsOf.has(edge.to)) continue;
    parentsOf.get(edge.from)!.add(edge.to);
    childrenOf.get(edge.to)!.add(edge.from);
  }
  // 自上而下、再自下而上各扫几遍，让相邻层的顺序互相靠拢。
  for (let pass = 0; pass < 4; pass += 1) {
    for (let i = 1; i < columns.length; i += 1) {
      columns[i] = sortByNeighbors(columns[i], columns[i - 1], parentsOf);
    }
    for (let i = columns.length - 2; i >= 0; i -= 1) {
      columns[i] = sortByNeighbors(columns[i], columns[i + 1], childrenOf);
    }
  }

  const byName = new Map(nodes.map((node) => [node.name, node]));
  const widths = columns.map((column) =>
    Math.max(...column.map((name) => boxWidth(byName.get(name)!, labels[name] ?? 0))),
  );
  const heights = columns.map((column) =>
    column.reduce(
      (sum, name) => sum + ER_HEADER_HEIGHT + byName.get(name)!.rows * ER_ROW_HEIGHT,
      0,
    ) + Math.max(0, column.length - 1) * ER_GAP_Y,
  );
  const tallest = Math.max(...heights);

  const boxes: Record<string, ErBox> = {};
  let x = 0;
  columns.forEach((column, index) => {
    // 每一层整体垂直居中，图看起来是往中间收拢的。
    let y = (tallest - heights[index]) / 2;
    for (const name of column) {
      const node = byName.get(name)!;
      const height = ER_HEADER_HEIGHT + node.rows * ER_ROW_HEIGHT;
      boxes[name] = {
        x,
        y,
        width: widths[index],
        height,
        rowYs: Array.from({ length: node.rows }, (_, row) => ER_HEADER_HEIGHT + row * ER_ROW_HEIGHT + ER_ROW_HEIGHT / 2),
      };
      y += height + ER_GAP_Y;
    }
    x += widths[index] + (index < columns.length - 1 ? ER_GAP_X : 0);
  });
  return { boxes, width: x, height: tallest };
}

/** 把文本截到不超过 `maxUnits` 个宽度单位，超出部分用省略号结尾。 */
export function clipLabel(text: string, maxUnits: number): string {
  if (textUnits(text) <= maxUnits) return text;
  let out = "";
  // 省略号自己占一个单位。
  let used = 1;
  for (const ch of text) {
    const width = ch.charCodeAt(0) > 0x2e7f ? 2 : 1;
    if (used + width > maxUnits) break;
    out += ch;
    used += width;
  }
  return `${out}…`;
}

/** 表里一列在图上的文字。 */
export type ErRow = {
  /** 文字基线相对表头的纵坐标。 */
  y: number;
  /** 主键列显示「PK」，其余为空。 */
  key: string;
  name: string;
  /** 类型名，放不下时截断。 */
  type: string;
};

/** 计算一张表里每一列的文字和位置；界面和导出共用，保证两处画得一样。 */
export function erRows(
  table: { columns: { name: string; typeName: string | null; primaryKey?: boolean }[] },
  box: ErBox,
): ErRow[] {
  const nameUnits = Math.max(1, ...table.columns.map((column) => textUnits(column.name)));
  // 列名右边的剩余宽度留给类型名。
  const typeRoom = Math.max(
    4,
    Math.floor((box.width - BOX_PADDING - nameUnits * CHAR_WIDTH) / CHAR_WIDTH),
  );
  return table.columns.map((column, row) => ({
    y: box.rowYs[row] + 4,
    key: column.primaryKey ? "PK" : "",
    name: column.name,
    type: clipLabel(column.typeName ?? "", typeRoom),
  }));
}

/** 一张表里最长的一行（列名 + 类型名）有多少个宽度单位，决定表画多宽。 */
export function longestRow(table: { columns: { name: string; typeName: string | null }[] }): number {
  return Math.max(
    0,
    ...table.columns.map(
      (column) => textUnits(column.name) + textUnits(column.typeName ?? "") + 2,
    ),
  );
}

export type ErAnchor = { x: number; y: number };

/** 连线的两个端点和弯折方式。 */
export type ErRoute = {
  from: ErAnchor;
  to: ErAnchor;
  /** 两端左右相对时水平连；叠在同一列时上下连。 */
  bend: "horizontal" | "vertical";
};

/**
 * 连线端点：从子表的外键列出发，到父表被引用的列。
 *
 * 正常布局里父表在左边，所以从子表的左边缘连到父表的右边缘；
 * 拖动之后如果相对位置变了，就改用朝向对方的那一侧。
 */
export function routeEdge(from: ErBox, fromRow: number, to: ErBox, toRow: number): ErRoute {
  const fromY = from.y + (from.rowYs[fromRow] ?? from.height / 2);
  const toY = to.y + (to.rowYs[toRow] ?? to.height / 2);
  const fromRight = from.x + from.width;
  const toRight = to.x + to.width;
  if (toRight <= from.x) {
    return {
      from: { x: from.x, y: fromY },
      to: { x: toRight, y: toY },
      bend: "horizontal",
    };
  }
  if (fromRight <= to.x) {
    return {
      from: { x: fromRight, y: fromY },
      to: { x: to.x, y: toY },
      bend: "horizontal",
    };
  }
  // 左右重叠（同一列或拖到了一起）：从子表的底部连到父表的顶部，或反过来。
  const fromX = from.x + from.width / 2;
  const toX = to.x + to.width / 2;
  return from.y >= to.y + to.height
    ? { from: { x: fromX, y: from.y }, to: { x: toX, y: to.y + to.height }, bend: "vertical" }
    : { from: { x: fromX, y: from.y + from.height }, to: { x: toX, y: to.y }, bend: "vertical" };
}

/** 把连线画成 SVG 路径：两端水平（或垂直）切出的三次贝塞尔曲线。 */
export function routePath(route: ErRoute): string {
  const { from, to, bend } = route;
  if (bend === "vertical") {
    const middle = (from.y + to.y) / 2;
    return `M ${from.x} ${from.y} C ${from.x} ${middle}, ${to.x} ${middle}, ${to.x} ${to.y}`;
  }
  const middle = (from.x + to.x) / 2;
  return `M ${from.x} ${from.y} C ${middle} ${from.y}, ${middle} ${to.y}, ${to.x} ${to.y}`;
}
