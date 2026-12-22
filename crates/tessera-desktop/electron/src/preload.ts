import { contextBridge, ipcRenderer } from "electron";

const platform =
  process.platform === "win32" ? "windows" : process.platform === "darwin" ? "macos" : "linux";

type IpcResult = { ok: true; value: unknown } | { ok: false; error: string };

/**
 * 主进程用 `{ ok, value | error }` 回传而不是让 Promise reject：
 * `ipcRenderer.invoke` 会给 rejection 套一层 "Error invoking remote method ..."。
 * 这里还原成只带后端原话的 Error，renderer 侧的 shim 再转回裸字符串。
 */
async function invoke(method: string, params?: Record<string, unknown>): Promise<unknown> {
  const result = (await ipcRenderer.invoke("tessera:invoke", method, params ?? {})) as IpcResult;
  if (result.ok) return result.value;
  throw new Error(result.error);
}

// Ctrl + 滚轮缩放是 Chromium 的滚轮手势，主进程拦不到，只能在页面里取消
// 这次事件（触控板双指缩放与快捷键缩放已在主进程禁用）。
window.addEventListener(
  "wheel",
  (event) => {
    if (event.ctrlKey) event.preventDefault();
  },
  { passive: false }
);

contextBridge.exposeInMainWorld("tessera", {
  invoke,

  listen: (channel: string, handler: (event: { event: string; payload: unknown }) => void) => {
    const listener = (_event: unknown, payload: { channel: string; payload: unknown }) => {
      if (payload?.channel === channel) {
        handler({ event: payload.channel, payload: payload.payload });
      }
    };
    ipcRenderer.on("tessera:event", listener);
    return () => {
      ipcRenderer.removeListener("tessera:event", listener);
    };
  },

  onCloseRequested: (handler: (event: { preventDefault: () => void }) => void) => {
    // 登记之后主进程才会拦截关闭事件；取消登记后恢复直接关闭。
    ipcRenderer.send("tessera:window:close-guard", true);
    const listener = (_event: unknown, id: number) => {
      // 界面的 handler 同步决定是否拦截（preventDefault 在第一个 await 之前调用）。
      let prevented = false;
      handler({ preventDefault: () => (prevented = true) });
      ipcRenderer.send("tessera:close-response", { id, prevent: prevented });
    };
    ipcRenderer.on("tessera:close-requested", listener);
    return () => {
      ipcRenderer.removeListener("tessera:close-requested", listener);
      ipcRenderer.send("tessera:window:close-guard", false);
    };
  },
  closeWindow: () => ipcRenderer.invoke("tessera:window:close"),

  getVersion: () => ipcRenderer.invoke("tessera:version"),
  openDialog: (options: unknown) => ipcRenderer.invoke("tessera:dialog:open", options),
  saveDialog: (options: unknown) => ipcRenderer.invoke("tessera:dialog:save", options),
  confirmDialog: (message: string, options: unknown) =>
    ipcRenderer.invoke("tessera:dialog:confirm", message, options),

  // macOS 原生菜单：渲染层提交模型，主进程重建系统菜单条；点击回传动作 id。
  setMenu: (menus: unknown) => ipcRenderer.send("tessera:menu:set", menus),
  onMenuAction: (handler: (action: string) => void) => {
    const listener = (_event: unknown, action: string) => handler(action);
    ipcRenderer.on("tessera:menu-action", listener);
    return () => {
      ipcRenderer.removeListener("tessera:menu-action", listener);
    };
  },
  platform,
});
