export {};

type TesseraEvent<T> = { event: string; payload: T };

type OpenOptions = {
  title?: string;
  multiple?: boolean;
  directory?: boolean;
  defaultPath?: string;
  filters?: { name: string; extensions: string[] }[];
};

type SaveOptions = {
  title?: string;
  defaultPath?: string;
  filters?: { name: string; extensions: string[] }[];
};

type ConfirmOptions = {
  title?: string;
  kind?: "info" | "warning" | "error";
  okLabel?: string;
  cancelLabel?: string;
};

declare global {
  interface Window {
    tessera: {
      invoke<T>(method: string, params?: Record<string, unknown>): Promise<T>;
      listen<T>(channel: string, handler: (event: TesseraEvent<T>) => void): () => void;
      getVersion(): Promise<string>;
      openDialog(options: OpenOptions): Promise<string | string[] | null>;
      saveDialog(options: SaveOptions): Promise<string | null>;
      confirmDialog(message: string, options: ConfirmOptions): Promise<boolean>;
      /** 登记关闭窗口前的确认；handler 同步调用 `preventDefault()` 才会留下窗口。 */
      onCloseRequested(handler: (event: { preventDefault(): void }) => void): () => void;
      /** 关闭主窗口；会再触发一次 onCloseRequested，确认通过后才真正关闭。 */
      closeWindow(): Promise<void>;
      /** 提交 macOS 原生菜单模型；其他平台主进程忽略。 */
      setMenu(menus: unknown): void;
      /** macOS 原生菜单点击回传动作 id。 */
      onMenuAction(handler: (action: string) => void): () => void;
      platform: "windows" | "macos" | "linux";
    };
  }
}
