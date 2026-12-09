import { screen, type BrowserWindow } from "electron";
import fs from "node:fs";
import path from "node:path";

import { dataDir } from "./paths";

/**
 * 窗口尺寸与位置的记忆。
 *
 * 固定 1320×860 在 1920×1080 @125%/150% 缩放下装不下：CSS 视口只有
 * 1536×864 或 1280×720。首次启动取期望尺寸与显示器工作区的较小者，
 * 之后恢复上次的大小与位置。
 */

/** 期望尺寸（逻辑像素），即内容区大小。 */
const DESIRED = { width: 1320, height: 860 };
/** 再小就不适合使用，与窗口的 minWidth / minHeight 一致。 */
const MIN = { width: 960, height: 620 };
/** 与屏幕边缘的留白。 */
const MARGIN = 24;

type WindowState = { width: number; height: number; x: number; y: number };

export type Bounds = { width: number; height: number; x?: number; y?: number };

function statePath(): string {
  return path.join(dataDir(), "window.json");
}

function loadState(): WindowState | null {
  let parsed: unknown;
  try {
    parsed = JSON.parse(fs.readFileSync(statePath(), "utf8"));
  } catch {
    return null;
  }
  if (typeof parsed !== "object" || parsed === null) return null;
  const record = parsed as Record<string, unknown>;
  const { width, height, x, y } = record;
  if (typeof width !== "number" || typeof height !== "number") return null;
  return { width, height, x: typeof x === "number" ? x : 0, y: typeof y === "number" ? y : 0 };
}

/** 上次的位置是否还在某块屏幕上（外接显示器拔掉后可能落空）。 */
function isOnScreen(state: WindowState): boolean {
  // 探测标题栏附近的一个点而不是左上角：窗口允许有一部分伸出屏幕。
  const probe = {
    x: state.x + Math.min(80, state.width / 2),
    y: state.y + Math.min(20, state.height / 2),
  };
  const { x, y, width, height } = screen.getDisplayNearestPoint(probe).workArea;
  return probe.x >= x && probe.x < x + width && probe.y >= y && probe.y < y + height;
}

/** 启动时的窗口尺寸：恢复上次的大小与位置，否则取期望尺寸与工作区的较小者。 */
export function initialBounds(): Bounds {
  const { width: areaWidth, height: areaHeight } = screen.getPrimaryDisplay().workArea;
  const saved = loadState();
  const fits =
    saved !== null &&
    saved.width >= MIN.width &&
    saved.height >= MIN.height &&
    saved.width <= areaWidth - MARGIN &&
    saved.height <= areaHeight - MARGIN;
  if (saved && fits && saved.x >= 0 && saved.y >= 0 && isOnScreen(saved)) {
    return saved;
  }
  if (saved && fits) {
    // 尺寸可恢复，但位置已经落到屏幕外：只恢复大小，位置交给默认的居中。
    return { width: saved.width, height: saved.height };
  }
  return {
    width: Math.max(MIN.width, Math.min(DESIRED.width, areaWidth - MARGIN)),
    height: Math.max(MIN.height, Math.min(DESIRED.height, areaHeight - MARGIN)),
  };
}

/**
 * 关闭窗口时把最近一次「非最大化 / 非最小化」的大小与位置写盘。
 *
 * 记的是内容区大小：启动时按内容区恢复，窗口不会因为标题栏高度被
 * 反复累加而越开越大。
 */
export function trackWindowState(win: BrowserWindow): void {
  let lastNormal: WindowState | null = null;

  const remember = () => {
    if (win.isMaximized() || win.isMinimized()) return;
    const [width, height] = win.getContentSize();
    const { x, y } = win.getBounds();
    lastNormal = { width, height, x, y };
  };

  win.on("resize", remember);
  win.on("move", remember);
  win.on("close", () => {
    remember();
    if (!lastNormal) return;
    const file = statePath();
    try {
      fs.mkdirSync(path.dirname(file), { recursive: true });
      fs.writeFileSync(file, JSON.stringify(lastNormal));
    } catch {
      // 记不住窗口位置不影响使用，下次按默认尺寸打开。
    }
  });
}
