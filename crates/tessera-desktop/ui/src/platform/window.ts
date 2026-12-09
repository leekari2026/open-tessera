/**
 * Electron 桥接：主窗口的关闭确认（界面实际用到的两个能力）。
 *
 * 界面只在关闭窗口前的确认里用到 `getCurrentWindow()`：
 * - `onCloseRequested(handler)`：主进程在窗口将要关闭时先问一句，
 *   handler 同步调用 `event.preventDefault()` 才会留下窗口；
 * - `close()`：确认通过后再关一次，这一次不会被拦截（界面用 closingRef 跳过）。
 */
export type CloseRequestedEvent = { preventDefault(): void };

class CurrentWindow {
  onCloseRequested(handler: (event: CloseRequestedEvent) => void | Promise<void>) {
    if (!window.tessera) throw new Error("Tessera 桥接未初始化");
    return Promise.resolve(window.tessera.onCloseRequested(handler));
  }

  close(): Promise<void> {
    if (!window.tessera) throw new Error("Tessera 桥接未初始化");
    return window.tessera.closeWindow();
  }
}

export function getCurrentWindow(): CurrentWindow {
  return new CurrentWindow();
}
