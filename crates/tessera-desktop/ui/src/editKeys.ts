/**
 * 按操作系统区分的编辑键位约定。
 *
 * macOS 的系统菜单不注册编辑加速键（Electron 的 registerAccelerator 只支持
 * Windows / Linux，注册了会把按键从编辑器 / 网格 / 对象树的页面监听里抢走），
 * 输入框里的 ⌘Z / ⌘X / ⌘C / ⌘V / ⌘A 又没有原生 Edit 菜单可依赖，
 * 由页面层对焦点控件自行执行。这里只放纯逻辑，DOM 执行在 App。
 */
import type { MenuItem } from "./components/ContextMenu";
import type { EditorCommand } from "./components/SqlEditor";
import { t } from "./i18n";

export type InputEditCommand =
  | "undo"
  | "redo"
  | "cut"
  | "copy"
  | "paste"
  | "selectAll";

/** ⌘ + 按键 → 输入框编辑命令；非编辑键返回 null。按键不区分大小写。 */
export function inputEditCommand(
  key: string,
  shiftKey: boolean,
): InputEditCommand | null {
  const lower = key.toLowerCase();
  if (lower === "z") return shiftKey ? "redo" : "undo";
  if (lower === "y") return "redo";
  if (lower === "x") return "cut";
  if (lower === "c") return "copy";
  if (lower === "v") return "paste";
  if (lower === "a") return "selectAll";
  return null;
}

/**
 * 「编辑」菜单项。快捷键提示内嵌在标签里（系统菜单不注册加速键，
 * 按键仍交给页面，见 electron/src/main.ts 的 installNativeMenu）：
 * mac 用 ⌘ 约定（重做是 ⌘⇧Z），Windows / Linux 保持 Ctrl+… 文案。
 */
export function editMenuItems(
  isMac: boolean,
  onEditCommand: (command: EditorCommand) => void,
): MenuItem[] {
  const item = (
    label: string,
    mac: string,
    win: string,
    action: string,
    command: EditorCommand,
  ): MenuItem => ({
    label: isMac ? `${t(label)} · ${mac}` : t(`${label} · ${win}`),
    action,
    onClick: () => onEditCommand(command),
  });
  return [
    item("撤销", "⌘Z", "Ctrl+Z", "edit-undo", "undo"),
    item("重做", "⌘⇧Z", "Ctrl+Y", "edit-redo", "redo"),
    { separator: true },
    item("剪切", "⌘X", "Ctrl+X", "edit-cut", "cut"),
    item("复制", "⌘C", "Ctrl+C", "edit-copy", "copy"),
    item("粘贴", "⌘V", "Ctrl+V", "edit-paste", "paste"),
    { separator: true },
    item("全选", "⌘A", "Ctrl+A", "edit-select-all", "selectAll"),
  ];
}

export type ShortcutGroup = { title: string; items: [string, string][] };

/** 快捷键对话框内容：mac 用 ⌘ / ⌥ / ⌃ 符号，Windows / Linux 用 Ctrl / Alt 文案。 */
export function buildShortcutGroups(isMac: boolean): ShortcutGroup[] {
  const key = (mac: string, win: string) => (isMac ? mac : win);
  return [
    {
      title: t("编辑器"),
      items: [
        [key("⌘Enter / F5", "Ctrl+Enter / F5"), t("执行选区或光标所在语句")],
        [key("⌘⇧Enter", "Ctrl+Shift+Enter"), t("执行整个标签页")],
        [key("⌥P", "Alt+P"), t("从光标所在语句执行到末尾")],
        ["Esc", t("取消正在执行的查询")],
        [key("⌘/", "Ctrl+/"), t("行注释")],
        [key("⌘⇧/", "Ctrl+Shift+/"), t("块注释")],
        // ⌘Space 被系统 Spotlight 占用，mac 另绑了 Ctrl+Space（见 SqlEditor）。
        [key("⌃Space", "Ctrl+Space"), t("触发补全")],
        [key("⌘⇧F", "Ctrl+Shift+F"), t("格式化 SQL")],
        [key("⌘F", "Ctrl+F"), t("查找替换")],
        [key("⌘S", "Ctrl+S"), t("保存 SQL 文件")],
      ],
    },
    {
      title: t("结果网格"),
      items: [
        [key("⌘C / ⌘V", "Ctrl+C / Ctrl+V"), t("复制 / 粘贴单元格")],
        [key("⌘Z / ⌘⇧Z", "Ctrl+Z / Ctrl+Y"), t("撤销 / 重做")],
        [key("⌘F", "Ctrl+F"), t("网格内查找")],
        [key("⌘G", "Ctrl+G"), t("跳到指定行")],
      ],
    },
    {
      title: t("全局"),
      items: [
        // mac 的 ⌘Q 是系统退出约定，新建查询仍是 Ctrl+Q（⌃Q）。
        [key("⌃Q", "Ctrl+Q"), t("新建查询")],
        [key("⌘W", "Ctrl+W"), t("关闭标签页")],
        ["F5", t("刷新")],
      ],
    },
  ];
}