/**
 * macOS 原生菜单桥接。
 *
 * 菜单模型由渲染层生成（禁用态、最近文件、i18n 都在这一侧），主进程
 * 只负责按模型重建系统菜单条；点击回传动作 id，渲染层分发回原 handler。
 * Windows / Linux 仍用窗内 HTML 菜单条，主进程会忽略模型。
 */

export type NativeMenuItem = {
  action?: string;
  label?: string;
  disabled?: boolean;
  separator?: boolean;
  children?: NativeMenuItem[];
};

export type NativeMenu = { id: string; label: string; items: NativeMenuItem[] };

export function setNativeMenu(menus: NativeMenu[]): void {
  if (!window.tessera) throw new Error("Tessera 桥接未初始化");
  window.tessera.setMenu(menus);
}

export function onNativeMenuAction(handler: (action: string) => void): () => void {
  if (!window.tessera) throw new Error("Tessera 桥接未初始化");
  return window.tessera.onMenuAction(handler);
}