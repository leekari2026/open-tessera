/**
 * Electron 桥接：读取应用版本（打包时写入的 package.json 版本）。
 */
export async function getVersion(): Promise<string> {
  if (!window.tessera) throw new Error("Tessera 桥接未初始化");
  return window.tessera.getVersion();
}
