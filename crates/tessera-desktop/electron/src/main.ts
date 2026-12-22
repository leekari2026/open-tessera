import {
  app,
  BrowserWindow,
  dialog,
  ipcMain,
  Menu,
  type MenuItemConstructorOptions,
  type MessageBoxOptions,
  type OpenDialogOptions,
  type SaveDialogOptions,
  nativeImage,
  session,
  webContents,
} from "electron";
import fs from "node:fs";
import path from "node:path";

import { dataDir } from "./paths";
import { DaemonClient, protocolWarning } from "./rpc";
import { initialBounds, trackWindowState } from "./windowState";

type IpcResult = { ok: true; value: unknown } | { ok: false; error: string };

/** 崩溃循环保护：这段时间内最多重启这么多次，超过就放弃并退出。 */
const RESTART_WINDOW_MS = 60_000;
const MAX_RESTARTS = 3;

/**
 * 自动化测试：`TESSERA_HEADLESS=1` 时窗口保持隐藏。
 * Playwright 仍能通过渲染进程 DOM / CDP 驱动界面，但不会弹窗、不会抢焦点。
 */
const headlessWindow = process.env.TESSERA_HEADLESS === "1";

let win: BrowserWindow | null = null;
let daemon: DaemonClient | null = null;
let quitting = false;
let disposed = false;
const restarts: number[] = [];

/**
 * 关闭窗口前的确认，对应界面的 `onCloseRequested`。
 * 界面登记 handler 之后，close 事件先交给它：调用了 preventDefault 才留下窗口。
 */
let closeGuardHandlers = 0;
let closeRequestSeq = 0;
let pendingClose: ((prevent: boolean) => void) | null = null;
/**
 * 询问结果是不拦截时，下一次 close 不再进守卫。
 * 否则 `win.close()` 会再被拦一次，形成「拦截 → 询问 → 放行 → 再拦截」的死循环。
 */
let allowNextClose = false;
/** 退出请求被关窗确认拦下时置位，窗口之后关完再退出。 */
let quitAfterWindowsClosed = false;
/** 渲染进程不回应时不再等它，照常关闭。 */
const CLOSE_RESPONSE_TIMEOUT_MS = 15_000;

/** 应用主动退出（后端故障等）：不经过关窗确认。 */
function quitNow(): void {
  quitting = true;
  app.quit();
}

const devUrl =
  process.env.TESSERA_DEV_SERVER ||
  (process.argv.includes("--dev") ? "http://127.0.0.1:1420" : null);
const devtools = process.argv.includes("--devtools");

/** 打包产物里 daemon 按 `<os>-<arch>` 分目录，命名规则与 scripts/dist-targets.mjs 一致。 */
function daemonBinary(): string {
  if (process.env.TESSERA_DAEMON_PATH) return process.env.TESSERA_DAEMON_PATH;
  const name = process.platform === "win32" ? "tessera-daemon.exe" : "tessera-daemon";
  if (app.isPackaged) {
    const os = process.platform === "win32" ? "win" : process.platform === "darwin" ? "mac" : "linux";
    const arch = process.arch === "arm64" ? "arm64" : "x64";
    return path.join(process.resourcesPath, "bin", `${os}-${arch}`, name);
  }
  const debug = path.resolve(__dirname, "../../../../target/debug", name);
  if (fs.existsSync(debug)) return debug;
  return path.resolve(__dirname, "../../../../target/release", name);
}

function createWindow(): void {
  win = new BrowserWindow({
    ...initialBounds(),
    minWidth: 960,
    minHeight: 620,
    useContentSize: true,
    show: false,
    title: "Tessera",
    webPreferences: {
      preload: path.join(__dirname, "preload.cjs"),
      contextIsolation: true,
      sandbox: true,
      nodeIntegration: false,
      webSecurity: true,
      spellcheck: false,
    },
  });

  // 触控板双指缩放；Ctrl + 滚轮与快捷键缩放见下面两处。
  // 窗口在设置完成前就被关掉时这个 Promise 会拒绝，不影响使用。
  win.webContents.setVisualZoomLevelLimits(1, 1).catch(() => {});
  // 页面不响应缩放快捷键，布局不会因为误触而错位。
  win.webContents.on("before-input-event", (event, input) => {
    if (input.type !== "keyDown" && input.type !== "keyUp") return;
    if (!(input.control || input.meta)) return;
    const key = (input.key ?? "").toLowerCase();
    if (key === "+" || key === "=" || key === "-" || key === "0") event.preventDefault();
  });
  // 关掉浏览器默认的右键菜单（返回 / 刷新 / 另存为 / 检查）。
  // 应用自己的右键菜单由前端的 onContextMenu 驱动，不依赖它。
  win.webContents.on("context-menu", (event) => {
    if (!devtools) event.preventDefault();
  });

  if (!headlessWindow) win.once("ready-to-show", () => win?.show());
  win.on("closed", () => {
    win = null;
  });
  trackWindowState(win);

  win.on("close", (event) => {
    if (allowNextClose) {
      allowNextClose = false;
      return;
    }
    if (closeGuardHandlers === 0 || !win) return;
    event.preventDefault();
    // 上一次询问还没得到回应时不再追加，避免同一个关闭动作问两遍。
    if (pendingClose) return;
    const id = ++closeRequestSeq;
    pendingClose = (prevent) => {
      pendingClose = null;
      clearTimeout(timer);
      if (prevent) return;
      allowNextClose = true;
      win?.close();
    };
    const timer = setTimeout(() => pendingClose?.(false), CLOSE_RESPONSE_TIMEOUT_MS);
    win.webContents.send("tessera:close-requested", id);
  });

  win.webContents.setWindowOpenHandler(() => ({ action: "deny" }));
  win.webContents.on("will-navigate", (event, url) => {
    const allowed = devUrl ? url.startsWith(devUrl) : url.startsWith("file:");
    if (!allowed) event.preventDefault();
  });

  if (devUrl) {
    void win.loadURL(devUrl);
    if (devtools) win.webContents.openDevTools({ mode: "detach" });
  } else {
    void win.loadFile(path.join(__dirname, "renderer/index.html"));
  }
}

function installMenu(): void {
  app.setAboutPanelOptions({
    applicationName: "Tessera",
    applicationVersion: app.getVersion(),
    copyright: "Apache-2.0",
  });
  if (process.platform !== "darwin") {
    Menu.setApplicationMenu(null);
    return;
  }
  // 渲染层还没提交菜单模型前的兜底：只放编辑与全屏。
  // View 菜单的默认角色带「放大 / 缩小」，与禁用缩放的约定冲突。
  const template: MenuItemConstructorOptions[] = [
    { role: "appMenu" },
    { role: "editMenu" },
    {
      label: "View",
      submenu: [
        { role: "togglefullscreen" },
        ...(devtools ? [{ role: "toggleDevTools" } as MenuItemConstructorOptions] : []),
      ],
    },
    { role: "windowMenu" },
  ];
  Menu.setApplicationMenu(Menu.buildFromTemplate(template));
}

type NativeMenuItem = {
  action?: string;
  label?: string;
  disabled?: boolean;
  separator?: boolean;
  children?: NativeMenuItem[];
};

type NativeMenu = { id: string; label: string; items: NativeMenuItem[] };

/** 模型项 → 原生菜单项；点击只回传动作 id，handler 在渲染层。 */
function nativeItem(item: NativeMenuItem): MenuItemConstructorOptions {
  if (item.separator) return { type: "separator" };
  if (item.children) {
    return {
      label: item.label,
      enabled: !item.disabled,
      submenu: item.children.map(nativeItem),
    };
  }
  return {
    label: item.label,
    enabled: !item.disabled,
    click: () => {
      if (item.action) win?.webContents.send("tessera:menu-action", item.action);
    },
  };
}

/**
 * macOS 的系统菜单条由渲染层的菜单模型重建：禁用态、最近文件、
 * 查询菜单的动态项与界面语言都以模型为准，主进程不另维护一份。
 * 自定义项不注册加速键——registerAccelerator: false 只支持 Windows / Linux，
 * mac 上注册了会抢走编辑器 / 网格 / 对象树的页面按键；⌘ 编辑键由渲染层
 * 按操作系统自行处理（见 ui/src/editKeys.ts 与 App 的输入框键位监听），
 * 菜单标签里内嵌 ⌘ 提示。只有 appMenu 角色自带 ⌘Q / ⌘H 等系统约定。
 */
function installNativeMenu(model: unknown): void {
  if (process.platform !== "darwin") return;
  const menus = (Array.isArray(model) ? model : []) as NativeMenu[];
  const template: MenuItemConstructorOptions[] = [{ role: "appMenu" }];
  for (const menu of menus) {
    const submenu = menu.items.map(nativeItem);
    if (menu.id === "view") {
      submenu.push(
        { type: "separator" },
        { role: "togglefullscreen" },
        ...(devtools ? [{ role: "toggleDevTools" } as MenuItemConstructorOptions] : []),
      );
    }
    if (menu.id === "window") {
      submenu.push({ type: "separator" }, { role: "minimize" }, { role: "zoom" });
    }
    template.push({ label: menu.label, submenu });
  }
  Menu.setApplicationMenu(Menu.buildFromTemplate(template));
}

/**
 * 编辑器右键菜单的「粘贴」走 navigator.clipboard.readText()，需要放行
 * 剪贴板读取；其余权限（定位、摄像头、通知等）一律拒绝。
 */
function installPermissionPolicy(): void {
  const allowed = new Set(["clipboard-read", "clipboard-sanitized-write"]);
  session.defaultSession.setPermissionRequestHandler((_contents, permission, callback) => {
    callback(allowed.has(permission));
  });
  session.defaultSession.setPermissionCheckHandler((_contents, permission) => {
    return allowed.has(permission);
  });
}

async function startDaemon(): Promise<void> {
  daemon = new DaemonClient(
    daemonBinary(),
    (channel, payload) => {
      win?.webContents.send("tessera:event", { channel, payload });
    },
    (reason) => {
      void recoverFromDaemonExit(reason);
    }
  );
  await daemon.ready;
  const warning = protocolWarning(daemon.protocol);
  if (warning) console.warn(`[tessera] ${warning}`);
}

/** daemon 崩溃或卡死后自动重启；不恢复会话，整页重载回到干净状态。 */
async function recoverFromDaemonExit(reason: string): Promise<void> {
  // 退出过程中 daemon 被结束是正常收尾，不是崩溃，不能再拉起来。
  if (quitting || disposed) return;
  const now = Date.now();
  while (restarts.length > 0 && now - restarts[0] > RESTART_WINDOW_MS) restarts.shift();
  restarts.push(now);

  if (restarts.length > MAX_RESTARTS) {
    console.error(`[tessera] 后端反复退出，放弃重启：${reason}`);
    await dialog.showMessageBox({
      type: "error",
      title: "Tessera 后端反复退出",
      message: "数据库后端在短时间内多次退出，Tessera 即将关闭。",
      detail: reason,
      buttons: ["退出"],
    });
    quitNow();
    return;
  }

  console.error(`[tessera] 后端意外退出，自动重启：${reason}`);
  try {
    await startDaemon();
  } catch (error) {
    await dialog.showMessageBox({
      type: "error",
      title: "Tessera 后端启动失败",
      message: String(error),
      buttons: ["退出"],
    });
    quitNow();
    return;
  }

  await dialog.showMessageBox({
    type: "warning",
    title: "Tessera",
    message: "数据库后端意外退出，已自动重启。",
    detail: "所有连接已断开，未保存的编辑器内容会丢失，请重新连接。",
    buttons: ["确定"],
  });
  // 界面里还留着旧后端的连接与结果，整页重载是最干净的恢复方式。
  for (const contents of webContents.getAllWebContents()) contents.reload();
}

function setupIpc(): void {
  ipcMain.on("tessera:menu:set", (_event, model: unknown) => installNativeMenu(model));

  ipcMain.handle("tessera:invoke", async (_event, method: unknown, params: unknown): Promise<IpcResult> => {
    if (typeof method !== "string" || method.length === 0) {
      return { ok: false, error: "非法方法名" };
    }
    if (!daemon) return { ok: false, error: "tessera-daemon 未启动" };
    try {
      return { ok: true, value: await daemon.request(method, params ?? {}) };
    } catch (error) {
      // 这里不让 Promise reject：ipcRenderer.invoke 会给 rejection 套一层
      // "Error invoking remote method ..."，用户看到的报错就不再是后端原话。
      return { ok: false, error: error instanceof Error ? error.message : String(error) };
    }
  });

  ipcMain.handle("tessera:version", () => app.getVersion());

  ipcMain.on("tessera:window:close-guard", (_event, armed: unknown) => {
    closeGuardHandlers = Math.max(0, closeGuardHandlers + (armed ? 1 : -1));
  });

  ipcMain.on("tessera:close-response", (_event, payload: unknown) => {
    const reply = (payload ?? {}) as { id?: unknown; prevent?: unknown };
    if (reply.id !== closeRequestSeq) return;
    pendingClose?.(Boolean(reply.prevent));
  });

  ipcMain.handle("tessera:window:close", () => {
    win?.close();
  });

  ipcMain.handle("tessera:dialog:open", async (_event, raw: unknown) => {
    const options = (raw ?? {}) as {
      title?: string;
      multiple?: boolean;
      directory?: boolean;
      defaultPath?: string;
      filters?: { name: string; extensions: string[] }[];
    };
    const properties: OpenDialogOptions["properties"] = [
      options.directory ? "openDirectory" : "openFile",
    ];
    if (options.multiple) properties.push("multiSelections");
    const dialogOptions: OpenDialogOptions = {
      title: options.title,
      defaultPath: options.defaultPath,
      filters: options.filters,
      properties,
    };
    const result = win
      ? await dialog.showOpenDialog(win, dialogOptions)
      : await dialog.showOpenDialog(dialogOptions);
    if (result.canceled || result.filePaths.length === 0) return null;
    return options.multiple ? result.filePaths : result.filePaths[0];
  });

  ipcMain.handle("tessera:dialog:save", async (_event, raw: unknown) => {
    const options = (raw ?? {}) as {
      title?: string;
      defaultPath?: string;
      filters?: { name: string; extensions: string[] }[];
    };
    const dialogOptions: SaveDialogOptions = {
      title: options.title,
      defaultPath: options.defaultPath,
      filters: options.filters,
    };
    const result = win
      ? await dialog.showSaveDialog(win, dialogOptions)
      : await dialog.showSaveDialog(dialogOptions);
    return result.canceled ? null : result.filePath ?? null;
  });

  ipcMain.handle(
    "tessera:dialog:confirm",
    async (_event, message: unknown, raw: unknown) => {
      const options = (raw ?? {}) as {
        title?: string;
        kind?: "info" | "warning" | "error";
        okLabel?: string;
        cancelLabel?: string;
      };
      const type: NonNullable<MessageBoxOptions["type"]> =
        options.kind === "warning" || options.kind === "error" ? options.kind : "question";
      const box = {
        type,
        title: options.title ?? "Tessera",
        message: String(message ?? ""),
        buttons: [options.okLabel ?? "OK", options.cancelLabel ?? "Cancel"],
        defaultId: 0,
        cancelId: 1,
        noLink: true,
      };
      const result = win
        ? await dialog.showMessageBox(win, box)
        : await dialog.showMessageBox(box);
      return result.response === 0;
    }
  );
}

// Chromium 的 profile、daemon 日志和单实例锁都挂在 userData 上。默认放到
// <数据目录>/electron：设置了 TESSERA_DATA_DIR 的隔离实例因此既不会写进用户
// 正在用的目录，也不会触发那个实例的 `second-instance`（它会把窗口拉到前台）。
const userData = path.join(dataDir(), "electron");
fs.mkdirSync(userData, { recursive: true });
app.setPath("userData", userData);

if (!app.requestSingleInstanceLock()) {
  app.quit();
} else {
  app.on("second-instance", () => {
    if (!win) return;
    if (headlessWindow) return;
    if (win.isMinimized()) win.restore();
    win.show();
    win.focus();
  });

  app.setAppUserModelId("com.tessera.desktop");
  // dev 下跑的是 Electron.app，菜单与 Dock 默认显示 Electron；名字与图标在这里纠正。
  app.setName("Tessera");

  app
    .whenReady()
    .then(async () => {
      if (process.platform === "darwin" && !app.isPackaged) {
        const icon = path.resolve(__dirname, "../../icons/icon.png");
        if (fs.existsSync(icon)) app.dock?.setIcon(nativeImage.createFromPath(icon));
      }
      installMenu();
      installPermissionPolicy();
      setupIpc();
      await startDaemon();
      createWindow();
    })
    .catch((error: unknown) => {
      dialog.showErrorBox("Tessera 启动失败", String(error));
      quitNow();
    });

  app.on("activate", () => {
    if (BrowserWindow.getAllWindows().length === 0 && daemon) createWindow();
  });

  app.on("window-all-closed", () => {
    // macOS 上关掉窗口后应用常驻；由退出请求触发的关闭除外。
    if (process.platform !== "darwin" || quitAfterWindowsClosed) app.quit();
  });

  app.on("before-quit", (event) => {
    if (disposed) return;
    // 退出请求（macOS 的 Cmd+Q 等）先经过关窗确认：有未保存内容时应用留在原地。
    if (!quitting && win && !win.isDestroyed() && closeGuardHandlers > 0) {
      event.preventDefault();
      quitAfterWindowsClosed = true;
      win.close();
      return;
    }
    event.preventDefault();
    disposed = true;
    quitting = true;
    const finish = () => app.quit();
    if (daemon) {
      void daemon.dispose().finally(finish);
    } else {
      finish();
    }
  });
}
