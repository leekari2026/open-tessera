/**
 * 把 ER 图输出成独立的 SVG 文本（导出 .svg，或转成 PNG）。
 *
 * 画法与界面上的 `ErDiagram` 一致：位置和连线都来自 `erLayout`，
 * 区别只在于这里把颜色、字体直接写进属性，文件离开应用也能正常显示。
 */

import type { TableKind } from "./types";

import {
  ER_HEADER_HEIGHT,
  erRows,
  routeEdge,
  routePath,
  type ErBox,
  type ErEdge,
} from "./erLayout";

export type ErTableText = {
  name: string;
  kind: TableKind;
  columns: { name: string; typeName: string | null; primaryKey?: boolean }[];
};

export type ErColors = {
  background: string;
  header: string;
  headerText: string;
  body: string;
  border: string;
  text: string;
  muted: string;
  key: string;
  line: string;
};

/** 导出文件里的字体：不依赖应用加载的字体。 */
export const ER_FONT = "Segoe UI, Microsoft YaHei, PingFang SC, sans-serif";

export function escapeXml(text: string): string {
  return text
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

/** 表头：上圆角、下直角的形状。 */
function headerPath(width: number): string {
  const r = 5;
  return [
    `M0 ${r}`,
    `a${r} ${r} 0 0 1 ${r} -${r}`,
    `H${width - r}`,
    `a${r} ${r} 0 0 1 ${r} ${r}`,
    `V${ER_HEADER_HEIGHT}`,
    "H0",
    "Z",
  ].join(" ");
}

/** 生成整张图的 SVG；`padding` 是四周留白。 */
export function buildErSvg(
  tables: ErTableText[],
  boxes: Record<string, ErBox>,
  edges: ErEdge[],
  width: number,
  height: number,
  colors: ErColors,
  padding = 24,
): string {
  const out: string[] = [];
  const totalWidth = Math.ceil(width + padding * 2);
  const totalHeight = Math.ceil(height + padding * 2);
  out.push(
    `<svg xmlns="http://www.w3.org/2000/svg" width="${totalWidth}" height="${totalHeight}" viewBox="0 0 ${totalWidth} ${totalHeight}" font-family="${escapeXml(ER_FONT)}">`,
  );
  out.push(
    `<rect width="${totalWidth}" height="${totalHeight}" fill="${colors.background}"/>`,
  );
  out.push(`<g transform="translate(${padding} ${padding})">`);

  for (const edge of edges) {
    const from = boxes[edge.from];
    const to = boxes[edge.to];
    if (!from || !to) continue;
    const route = routeEdge(from, edge.fromRow, to, edge.toRow);
    out.push(
      `<path d="${routePath(route)}" fill="none" stroke="${colors.line}" stroke-width="1.2"/>`,
    );
    // 父表一端画一个小圆点，表示「被引用」的一侧。
    out.push(
      `<circle cx="${route.to.x}" cy="${route.to.y}" r="2.4" fill="${colors.line}"/>`,
    );
  }

  for (const table of tables) {
    const box = boxes[table.name];
    if (!box) continue;
    out.push(`<g transform="translate(${box.x} ${box.y})">`);
    const dash = table.kind !== "table" ? ' stroke-dasharray="4 3"' : "";
    out.push(
      `<rect width="${box.width}" height="${box.height}" rx="5" fill="${colors.body}" stroke="${colors.border}"${dash}/>`,
    );
    out.push(`<path d="${headerPath(box.width)}" fill="${colors.header}"/>`);
    out.push(
      `<text x="10" y="17" font-size="12" font-weight="600" fill="${colors.headerText}">${escapeXml(table.name)}</text>`,
    );
    if (table.kind !== "table") {
      out.push(
        `<text x="${box.width - 8}" y="17" font-size="10" text-anchor="end" fill="${colors.headerText}">VIEW</text>`,
      );
    }
    for (const row of erRows(table, box)) {
      if (row.key) {
        out.push(
          `<text x="8" y="${row.y}" font-size="9" font-weight="700" fill="${colors.key}">${row.key}</text>`,
        );
      }
      out.push(
        `<text x="26" y="${row.y}" font-size="11" fill="${colors.text}">${escapeXml(row.name)}</text>`,
      );
      if (row.type) {
        out.push(
          `<text x="${box.width - 8}" y="${row.y}" font-size="10" text-anchor="end" fill="${colors.muted}">${escapeXml(row.type)}</text>`,
        );
      }
    }
    out.push("</g>");
  }
  out.push("</g>");
  out.push("</svg>");
  return out.join("\n");
}
