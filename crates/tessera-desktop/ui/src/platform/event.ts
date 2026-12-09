/**
 * Electron 桥接：订阅 daemon 事件（主进程转发到 `tessera:event`）。
 *
 * 主进程把 daemon 的 JSON-RPC notification 转成 `tessera:event`，
 * 这里按频道名过滤，回调形状是 `{ event, payload }`。
 */
export type UnlistenFn = () => void;

export async function listen<T>(
  event: string,
  handler: (event: { event: string; payload: T }) => void,
  _options?: unknown
): Promise<UnlistenFn> {
  if (!window.tessera) throw new Error("Tessera 桥接未初始化");
  return window.tessera.listen(event, handler);
}
