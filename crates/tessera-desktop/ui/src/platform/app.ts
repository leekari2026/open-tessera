/**
 * Electron 桥接：读取应用版本（打包时写入的 package.json 版本）。
 */
export async function getVersion(): Promise<string> {
  if (!window.tessera) throw new Error("Tessera 桥接未初始化");
  return window.tessera.getVersion();
}

/** 是否 macOS：编辑键位与菜单快捷键提示按操作系统区分。 */
export function isMacPlatform(): boolean {
  return window.tessera?.platform === "macos";
}
