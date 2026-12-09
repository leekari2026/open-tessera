import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { save as saveDialog } from "../platform/dialog";
import { api } from "../api";
import {
  ER_HEADER_HEIGHT,
  erRows,
  layoutEr,
  longestRow,
  routeEdge,
  routePath,
  type ErBox,
  type ErEdge,
} from "../erLayout";
import { buildErSvg, type ErColors, type ErTableText } from "../erSvg";
import type { SchemaGraph } from "../types";
import { t } from "../i18n";

type Props = {
  connId: string;
  namespace: string | null;
  /** 双击一张表：打开它的表设计。 */
  onOpenTable: (name: string) => void;
  onToast: (message: string) => void;
};

type Point = { x: number; y: number };
type View = Point & { scale: number };
type Gesture =
  | { kind: "pan"; start: Point; origin: Point }
  | { kind: "drag"; table: string; start: Point; origin: Point };

const MIN_SCALE = 0.12;
const MAX_SCALE = 3;
/** 导出 PNG 的最长边上限：再大浏览器画布会拒绝或占满内存。 */
const MAX_EXPORT_PIXELS = 8000;

/** 从当前主题取画图用的颜色（导出文件里要写成具体值）。 */
function themeColors(): ErColors {
  const style = getComputedStyle(document.documentElement);
  const read = (name: string, fallback: string) =>
    style.getPropertyValue(name).trim() || fallback;
  return {
    background: read("--paper", "#ffffff"),
    header: read("--accent", "#2f6fd0"),
    headerText: "#ffffff",
    body: read("--panel", "#ffffff"),
    border: read("--line-strong", "#9aa1ad"),
    text: read("--ink", "#1f2328"),
    muted: read("--ink-muted", "#5b6472"),
    key: read("--accent", "#2f6fd0"),
    line: read("--ink-faint", "#8b93a1"),
  };
}

function safeStem(text: string): string {
  return text.replace(/[\\/:*?"<>|\s]+/g, "_") || "schema";
}

function loadImage(url: string): Promise<HTMLImageElement> {
  return new Promise((resolve, reject) => {
    const image = new Image();
    image.onload = () => resolve(image);
    image.onerror = () => reject(new Error(t("无法读取生成的图像")));
    image.src = url;
  });
}

/**
 * ER 图：把整库的表、主键和外键关系画成图。
 *
 * 支持拖动表、滚轮缩放、拖动空白处平移；点一条连线高亮它两端的外键列和表；
 * 双击一张表打开表设计。可以导出 SVG 和 PNG。
 */
export function ErDiagram({ connId, namespace, onOpenTable, onToast }: Props) {
  const [graph, setGraph] = useState<SchemaGraph | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [reloadCount, setReloadCount] = useState(0);
  /** 用户拖动后每张表相对布局位置的偏移。 */
  const [moved, setMoved] = useState<Record<string, Point>>({});
  const [view, setView] = useState<View>({ x: 0, y: 0, scale: 1 });
  /** 选中的连线（外键列）标识。 */
  const [selected, setSelected] = useState<string | null>(null);
  const [size, setSize] = useState({ width: 0, height: 0 });
  /** 还没有手动平移或缩放过：窗口大小变化时重新适应。 */
  const autoFit = useRef(true);
  const hostRef = useRef<HTMLDivElement | null>(null);
  const svgRef = useRef<SVGSVGElement | null>(null);
  const gesture = useRef<Gesture | null>(null);
  /** 最近一次按下指针时所在的表，双击打开表设计用。 */
  const lastTablePress = useRef<{ name: string; at: number } | null>(null);

  useEffect(() => {
    let alive = true;
    setLoading(true);
    setError(null);
    api
      .schemaGraph(connId, namespace)
      .then((loaded) => {
        if (!alive) return;
        setGraph(loaded);
        setMoved({});
        setSelected(null);
        autoFit.current = true;
      })
      .catch((reason: unknown) => {
        if (alive) setError(String(reason));
      })
      .finally(() => {
        if (alive) setLoading(false);
      });
    return () => {
      alive = false;
    };
  }, [connId, namespace, reloadCount]);

  useEffect(() => {
    const host = hostRef.current;
    if (!host) return;
    const observer = new ResizeObserver((entries) => {
      const rect = entries[0]?.contentRect;
      if (rect) setSize({ width: rect.width, height: rect.height });
    });
    observer.observe(host);
    return () => observer.disconnect();
  }, []);

  const tables = graph?.tables ?? [];
  const edges = useMemo<ErEdge[]>(() => {
    const byName = new Map(tables.map((table) => [table.name, table]));
    const result: ErEdge[] = [];
    for (const fk of graph?.foreignKeys ?? []) {
      const from = byName.get(fk.table);
      const to = byName.get(fk.refTable);
      // 自引用的外键画不出有意义的连线，这里不画。
      if (!from || !to || from === to) continue;
      fk.columns.forEach((column, index) => {
        const refColumn = fk.refColumns[index];
        const fromRow = from.columns.findIndex((item) => item.name === column);
        const toRow = to.columns.findIndex((item) => item.name === refColumn);
        if (fromRow < 0 || toRow < 0) return;
        result.push({
          id: `${fk.table}.${column} → ${fk.refTable}.${refColumn}`,
          from: from.name,
          fromRow,
          to: to.name,
          toRow,
        });
      });
    }
    return result;
  }, [graph, tables]);

  const layout = useMemo(() => {
    const labels: Record<string, number> = {};
    for (const table of tables) labels[table.name] = longestRow(table);
    return layoutEr(
      tables.map((table) => ({ name: table.name, kind: table.kind, rows: table.columns.length })),
      edges,
      labels,
    );
  }, [tables, edges]);

  const boxes = useMemo<Record<string, ErBox>>(() => {
    const out: Record<string, ErBox> = {};
    for (const [name, box] of Object.entries(layout.boxes)) {
      const shift = moved[name];
      out[name] = shift ? { ...box, x: box.x + shift.x, y: box.y + shift.y } : box;
    }
    return out;
  }, [layout, moved]);

  const selectedEdge = edges.find((edge) => edge.id === selected) ?? null;
  /** 选中连线两端的表。 */
  const linked = useMemo(
    () => new Set(selectedEdge ? [selectedEdge.from, selectedEdge.to] : []),
    [selectedEdge],
  );

  const fit = useCallback(() => {
    if (!layout.width || !size.width || !size.height) return;
    const scale = Math.max(
      MIN_SCALE,
      Math.min(1, (size.width - 48) / layout.width, (size.height - 48) / layout.height),
    );
    setView({
      scale,
      x: (size.width - layout.width * scale) / 2,
      y: (size.height - layout.height * scale) / 2,
    });
  }, [layout, size]);

  // 结构变化（重新加载）时适应窗口；窗口大小变化时，只要用户还没手动动过，也重新适应。
  useEffect(() => {
    autoFit.current = true;
    fit();
  }, [layout]);
  useEffect(() => {
    if (autoFit.current) fit();
  }, [size, fit]);

  function zoomAt(clientX: number, clientY: number, factor: number) {
    const svg = svgRef.current;
    if (!svg) return;
    setView((current) => {
      const scale = Math.min(MAX_SCALE, Math.max(MIN_SCALE, current.scale * factor));
      const rect = svg.getBoundingClientRect();
      const px = clientX - rect.left;
      const py = clientY - rect.top;
      // 让光标下的那一点在缩放前后保持不动。
      return {
        scale,
        x: px - ((px - current.x) / current.scale) * scale,
        y: py - ((py - current.y) / current.scale) * scale,
      };
    });
    autoFit.current = false;
  }

  function zoomBy(factor: number) {
    // 以画布中心为缩放基准。
    const rect = svgRef.current?.getBoundingClientRect();
    if (!rect) return;
    zoomAt(rect.left + rect.width / 2, rect.top + rect.height / 2, factor);
  }

  function onPointerDown(event: React.PointerEvent<SVGSVGElement>) {
    const target = event.target as Element;
    const edge = target.closest("[data-edge]");
    const table = target.closest("[data-table]");
    if (edge) {
      setSelected(edge.getAttribute("data-edge"));
      return;
    }
    // 左键才会拖动；右键留给以后的上下文菜单。
    if (event.button !== 0) return;
    const start = { x: event.clientX, y: event.clientY };
    if (table) {
      const name = table.getAttribute("data-table") ?? "";
      lastTablePress.current = { name, at: event.timeStamp };
      gesture.current = {
        kind: "drag",
        table: name,
        start,
        origin: moved[name] ?? { x: 0, y: 0 },
      };
      setSelected(null);
    } else {
      gesture.current = { kind: "pan", start, origin: { x: view.x, y: view.y } };
      setSelected(null);
    }
    event.currentTarget.setPointerCapture(event.pointerId);
  }

  function onPointerMove(event: React.PointerEvent<SVGSVGElement>) {
    const current = gesture.current;
    if (!current) return;
    const dx = event.clientX - current.start.x;
    const dy = event.clientY - current.start.y;
    if (current.kind === "pan") {
      autoFit.current = false;
      setView((state) => ({ ...state, x: current.origin.x + dx, y: current.origin.y + dy }));
      return;
    }
    setMoved((state) => {
      const scale = view.scale || 1;
      return {
        ...state,
        [current.table]: {
          x: current.origin.x + dx / scale,
          y: current.origin.y + dy / scale,
        },
      };
    });
  }

  function onPointerUp() {
    gesture.current = null;
  }

  function onDoubleClick(event: React.MouseEvent<SVGSVGElement>) {
    // 拖动用了指针捕获，双击事件的目标会变成画布自己，所以按「最后一次按下的表」
    // 来判断，再确认双击的位置确实落在那张表里。
    const pressed = lastTablePress.current;
    if (!pressed || event.timeStamp - pressed.at > 600) return;
    const svg = svgRef.current;
    const box = boxes[pressed.name];
    if (!svg || !box) return;
    const rect = svg.getBoundingClientRect();
    const x = (event.clientX - rect.left - view.x) / view.scale;
    const y = (event.clientY - rect.top - view.y) / view.scale;
    if (x >= box.x && x <= box.x + box.width && y >= box.y && y <= box.y + box.height) {
      onOpenTable(pressed.name);
    }
  }

  function onWheel(event: React.WheelEvent<SVGSVGElement>) {
    // 触控板的双指缩放带 ctrlKey；鼠标滚轮直接缩放。
    const delta = event.deltaY === 0 ? 0 : event.deltaY;
    if (delta === 0) return;
    event.preventDefault();
    zoomAt(event.clientX, event.clientY, Math.exp(-delta * (event.ctrlKey ? 0.01 : 0.0015)));
  }

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") setSelected(null);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const exportData = useCallback(() => {
    const texts: ErTableText[] = tables.map((table) => ({
      name: table.name,
      kind: table.kind,
      columns: table.columns.map((column) => ({
        name: column.name,
        typeName: column.typeName,
        primaryKey: column.primaryKey,
      })),
    }));
    return {
      svg: buildErSvg(texts, boxes, edges, layout.width, layout.height, themeColors()),
      width: Math.ceil(layout.width + 48),
      height: Math.ceil(layout.height + 48),
    };
  }, [tables, boxes, edges, layout]);

  async function exportSvg() {
    const path = await saveDialog({
      defaultPath: `${safeStem(namespace ?? "schema")}-er.svg`,
      filters: [{ name: t("SVG 矢量图"), extensions: ["svg"] }],
    });
    if (!path) return;
    try {
      await api.saveTextFile(path, exportData().svg);
      onToast(t("已导出 {0}", { 0: path }));
    } catch (reason) {
      setError(String(reason));
    }
  }

  async function exportPng() {
    const { svg, width, height } = exportData();
    const scale = Math.min(2, MAX_EXPORT_PIXELS / Math.max(width, height));
    const url = URL.createObjectURL(new Blob([svg], { type: "image/svg+xml;charset=utf-8" }));
    try {
      const image = await loadImage(url);
      const canvas = document.createElement("canvas");
      canvas.width = Math.ceil(width * scale);
      canvas.height = Math.ceil(height * scale);
      const context = canvas.getContext("2d");
      if (!context) throw new Error(t("浏览器不支持导出图像"));
      context.drawImage(image, 0, 0, canvas.width, canvas.height);
      const png = await new Promise<Blob>((resolve, reject) => {
        canvas.toBlob((blob) => (blob ? resolve(blob) : reject(new Error(t("PNG 编码失败")))), "image/png");
      });
      const path = await saveDialog({
        defaultPath: `${safeStem(namespace ?? "schema")}-er.png`,
        filters: [{ name: t("PNG 图片"), extensions: ["png"] }],
      });
      if (!path) return;
      const bytes = await api.saveBinaryFile(path, Array.from(new Uint8Array(await png.arrayBuffer())));
      onToast(t("已导出 {0}（{1} KB）", { 0: path, 1: (bytes / 1024).toFixed(0) }));
    } catch (reason) {
      setError(String(reason));
    } finally {
      URL.revokeObjectURL(url);
    }
  }

  function headerPath(width: number): string {
    const r = 5;
    return `M0 ${r} a${r} ${r} 0 0 1 ${r} -${r} H${width - r} a${r} ${r} 0 0 1 ${r} ${r} V${ER_HEADER_HEIGHT} H0 Z`;
  }

  return (
    <div className="er-host" ref={hostRef}>
      <div className="er-toolbar">
        <span className="er-status">
          {loading
            ? t("正在读取整库结构…")
            : graph
              ? t("{0} 张表 · {1} 条外键", { 0: tables.length, 1: edges.length })
              : ""}
          {graph?.truncated ? t("（表太多，只显示前面的一部分）") : ""}
        </span>
        {error ? <span className="er-error">{error}</span> : null}
        <span className="spacer" />
        <button className="btn btn-small" onClick={() => setReloadCount((count) => count + 1)} disabled={loading}>
          {t("刷新")}</button>
        <button className="btn btn-small" onClick={fit} title={t("整张图缩放到窗口大小")}>
          {t("适应窗口")}</button>
        <button
          className="btn btn-small"
          onClick={() => zoomBy(1 / 1.25)}
          title={t("缩小")}
        >
          −
        </button>
        <span className="er-zoom">{Math.round(view.scale * 100)}%</span>
        <button
          className="btn btn-small"
          onClick={() => zoomBy(1.25)}
          title={t("放大")}
        >
          +
        </button>
        <button className="btn btn-small" onClick={() => void exportSvg()} disabled={!graph}>
          {t("导出 SVG")}</button>
        <button className="btn btn-small" onClick={() => void exportPng()} disabled={!graph}>
          {t("导出 PNG")}</button>
      </div>
      <div className="er-canvas">
        {error && !graph ? (
          <div className="side-panel-error">{error}</div>
        ) : !loading && graph && tables.length === 0 ? (
          <div className="er-empty">{t("这个库里还没有表。")}</div>
        ) : (
          <svg
            ref={svgRef}
            className="er-svg"
            width="100%"
            height="100%"
            onPointerDown={onPointerDown}
            onPointerMove={onPointerMove}
            onPointerUp={onPointerUp}
            onPointerCancel={onPointerUp}
            onWheel={onWheel}
            onDoubleClick={onDoubleClick}
          >
            <g transform={`translate(${view.x} ${view.y}) scale(${view.scale})`}>
              {edges.map((edge) => {
                const from = boxes[edge.from];
                const to = boxes[edge.to];
                if (!from || !to) return null;
                const route = routeEdge(from, edge.fromRow, to, edge.toRow);
                const active = edge.id === selected;
                return (
                  <g key={edge.id} className={`er-edge${active ? " active" : ""}`}>
                    <path className="er-edge-hit" d={routePath(route)} data-edge={edge.id} />
                    <path className="er-edge-line" d={routePath(route)} data-edge={edge.id} />
                    {active ? (
                      <>
                        <circle className="er-edge-dot" cx={route.from.x} cy={route.from.y} r="3.5" />
                        <circle className="er-edge-dot" cx={route.to.x} cy={route.to.y} r="3.5" />
                      </>
                    ) : null}
                  </g>
                );
              })}
              {tables.map((table) => {
                const box = boxes[table.name];
                if (!box) return null;
                return (
                  <g
                    key={table.name}
                    className={`er-table${table.kind !== "table" ? " view" : ""}${linked.has(table.name) ? " linked" : ""}`}
                    transform={`translate(${box.x} ${box.y})`}
                    data-table={table.name}
                  >
                    <title>{table.comment ? `${table.name} — ${table.comment}` : t("{0}（双击打开表设计）", { 0: table.name })}</title>
                    <rect className="er-table-body" width={box.width} height={box.height} rx={5} />
                    <path className="er-table-head" d={headerPath(box.width)} />
                    <text className="er-table-title" x={10} y={17}>
                      {table.name}
                    </text>
                    {table.kind !== "table" ? (
                      <text className="er-table-kind" x={box.width - 8} y={17} textAnchor="end">
                        VIEW
                      </text>
                    ) : null}
                    {erRows(table, box).map((row, index) => {
                      const isEndpoint =
                        table.name === selectedEdge?.from
                          ? index === selectedEdge.fromRow
                          : table.name === selectedEdge?.to
                            ? index === selectedEdge.toRow
                            : false;
                      return (
                        <g key={table.columns[index].name} className={`er-row${isEndpoint ? " endpoint" : ""}`}>
                          {row.key ? (
                            <text className="er-row-key" x={8} y={row.y}>
                              {row.key}
                            </text>
                          ) : null}
                          <text className="er-row-name" x={26} y={row.y}>
                            {row.name}
                          </text>
                          {row.type ? (
                            <text className="er-row-type" x={box.width - 8} y={row.y} textAnchor="end">
                              {row.type}
                            </text>
                          ) : null}
                        </g>
                      );
                    })}
                  </g>
                );
              })}
            </g>
          </svg>
        )}
      </div>
      <div className="er-hint">
        {t("拖动表可以调整位置；滚轮缩放，拖动空白处平移；点连线高亮两端的外键列；双击表打开表设计。")}</div>
    </div>
  );
}
