/**
 * Electron 桥接：renderer 调用后端命令的统一入口。
 *
 * 主进程转发给 tessera-daemon（stdio JSON-RPC），这里把错误还原成
 * 裸字符串，和界面的 `String(err)` 显示约定一致。
 */
export async function invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  if (!window.tessera) {
    throw new Error("Tessera 桥接未初始化");
  }
  try {
    return await window.tessera.invoke<T>(cmd, args);
  } catch (error) {
    // 命令失败时界面直接用
    // `String(err)` 显示报错，所以这里抛裸字符串，提示里不会多出 "Error:"。
    throw invokeErrorMessage(error);
  }
}

/** 把 preload 抛出的 Error 还原成裸字符串，和界面的 `String(err)` 对齐。 */
export function invokeErrorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}
