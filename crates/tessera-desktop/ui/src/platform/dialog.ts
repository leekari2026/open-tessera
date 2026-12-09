/**
 * Electron 桥接：系统文件对话框与确认框。
 *
 * 确认框的按钮文案由调用方传入（i18n 在 renderer）。
 */
export type DialogFilter = { name: string; extensions: string[] };

export type OpenDialogOptions = {
  title?: string;
  multiple?: boolean;
  directory?: boolean;
  defaultPath?: string;
  filters?: DialogFilter[];
};

export type SaveDialogOptions = {
  title?: string;
  defaultPath?: string;
  filters?: DialogFilter[];
};

export type ConfirmDialogOptions = {
  title?: string;
  kind?: "info" | "warning" | "error";
  okLabel?: string;
  cancelLabel?: string;
};

/**
 * 打开文件 / 目录。重载与插件保持一致：多选返回数组，否则返回单个路径。
 * 取消一律返回 `null`。
 */
export function open(options: OpenDialogOptions & { multiple: true }): Promise<string[] | null>;
export function open(options?: OpenDialogOptions & { multiple?: false }): Promise<string | null>;
export function open(options?: OpenDialogOptions): Promise<string | string[] | null>;
export async function open(options?: OpenDialogOptions): Promise<string | string[] | null> {
  if (!window.tessera) throw new Error("Tessera 桥接未初始化");
  return window.tessera.openDialog(options ?? {});
}

export async function save(options?: SaveDialogOptions): Promise<string | null> {
  if (!window.tessera) throw new Error("Tessera 桥接未初始化");
  return window.tessera.saveDialog(options ?? {});
}

export async function confirm(
  message: string,
  options?: ConfirmDialogOptions
): Promise<boolean> {
  if (!window.tessera) throw new Error("Tessera 桥接未初始化");
  return window.tessera.confirmDialog(message, options ?? {});
}
