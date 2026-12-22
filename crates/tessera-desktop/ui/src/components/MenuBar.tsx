import type { MenuItem } from "./ContextMenu";
import type { EditorCommand } from "./SqlEditor";
import type { RibbonPanel } from "./Ribbon";
import type { NativeMenu, NativeMenuItem } from "../platform/menu";
import { editMenuItems } from "../editKeys";
import { t } from "../i18n";

type Props = {
  /** macOS：编辑菜单的快捷键提示用 ⌘ 约定（窗内 HTML 菜单条只在其他平台渲染）。 */
  isMac?: boolean;
  onNewConnection: () => void;
  onImportNavicat: () => void;
  /** 导出 Tessera 连接文件（.tconn）。 */
  onExportConnections: () => void;
  /** 导入 Tessera 连接文件（.tconn）。 */
  onImportConnections: () => void;
  onNewQuery: () => void;
  /** 打开 .sql 文件到新标签页。 */
  onOpenSqlFile: () => void;
  /** 最近打开过的 .sql 文件（完整路径），最近的在前。 */
  recentSqlFiles: string[];
  /** 重新打开一个最近的文件。 */
  onOpenRecentSql: (path: string) => void;
  /** 把当前编辑器内容保存为 .sql 文件。 */
  onSaveSqlFile: () => void;
  /** 对当前编辑器执行编辑命令（撤销 / 重做 / 剪切 / 复制 / 粘贴 / 全选）。 */
  onEditCommand: (command: EditorCommand) => void;
  onRefresh: () => void;
  onToggleInfo: () => void;
  /** 打开右侧查询历史面板。 */
  onHistory: () => void;
  /** 打开右侧代码片段面板。 */
  onSnippets: () => void;
  /** 打开右侧面板（查询库 / 用户 / 计划任务）。 */
  onOpenPanel: (panel: RibbonPanel) => void;
  /**
   * 「查询」菜单的命令。
   *
   * 查询窗口的杂项命令（执行方式、事务、查找、大纲…）都收在这里，
   * 查询工具栏只留运行 / 停止 / 库 / 行数上限这些高频输入项。
   * 由 App 按当前标签页与语言能力生成，MenuBar 不再重复判断状态。
   */
  queryMenu?: MenuItem[];
  onCloseTab: () => void;
  onCloseAllTabs: () => void;
  /** 打开全局会话面板（服务端会话管理）。 */
  onSessions: () => void;
  /** 打开锁等待面板（PostgreSQL）。 */
  onLocks: () => void;
  /** 打开全局搜索面板（需要查询标签页）。 */
  onSearch: () => void;
  /** 打开 AI 设置（端点 / 模型 / API Key）。 */
  onAiSettings: () => void;
  /** 打开全局设置。 */
  onSettings: () => void;
  onShortcuts: () => void;
  /** 打开结构对比。 */
  onCompareSchemas: () => void;
  /** 打开数据传输。 */
  onTransfer: () => void;
  /** 打开数据同步（行级 diff）。 */
  onDataSync: () => void;
  onAbout: () => void;
  onMenu: (x: number, y: number, items: MenuItem[]) => void;
};

export type MenuBarMenu = { id: string; label: string; items: MenuItem[] };

/**
 * HTML 菜单条与 macOS 原生菜单共用的菜单模型。
 *
 * 每项带稳定 `action` id：macOS 上主进程只拿得到序列化后的模型，
 * 点击回传 id，由 App 在最新模型里找回 onClick 执行，禁用态、
 * 最近文件、查询菜单的动态项因此两边完全一致。
 */
export function buildMenuBarMenus({
  isMac = false,
  onNewConnection,
  onImportNavicat,
  onExportConnections,
  onImportConnections,
  onNewQuery,
  onOpenSqlFile,
  recentSqlFiles,
  onOpenRecentSql,
  onSaveSqlFile,
  onEditCommand,
  onRefresh,
  onToggleInfo,
  onHistory,
  onSnippets,
  onOpenPanel,
  queryMenu,
  onCloseTab,
  onCloseAllTabs,
  onSessions,
  onLocks,
  onSearch,
  onAiSettings,
  onSettings,
  onShortcuts,
  onCompareSchemas,
  onTransfer,
  onDataSync,
  onAbout,
}: Omit<Props, "onMenu">): MenuBarMenu[] {
  return [
    {
      id: "file",
      label: t("文件"),
      items: [
        { label: t("新建连接..."), action: "new-connection", onClick: onNewConnection },
        { label: t("导入 Navicat 连接..."), action: "import-navicat", onClick: onImportNavicat },
        { label: t("导入连接..."), action: "import-connections", onClick: onImportConnections },
        { label: t("导出连接..."), action: "export-connections", onClick: onExportConnections },
        { label: t("新建查询"), action: "new-query", onClick: onNewQuery },
        { separator: true },
        { label: t("打开 SQL 文件..."), action: "open-sql-file", onClick: onOpenSqlFile },
        ...(recentSqlFiles.length > 0
          ? [
              {
                label: t("最近打开的文件"),
                children: recentSqlFiles.map((path) => ({
                  label: path.split(/[\/]/).pop() ?? path,
                  action: `open-recent:${path}`,
                  onClick: () => onOpenRecentSql(path),
                })),
              },
            ]
          : []),
        { label: t("另存为 SQL 文件..."), action: "save-sql-file", onClick: onSaveSqlFile },
        { separator: true },
        { label: t("关闭标签页"), action: "close-tab", onClick: onCloseTab },
        { label: t("关闭所有标签页"), action: "close-all-tabs", onClick: onCloseAllTabs },
      ],
    },
    {
      id: "edit",
      label: t("编辑"),
      // 这些命令以前是四个灰着的占位项；编辑器其实早就支持，直接接上。
      // 快捷键提示按操作系统区分：mac 是 ⌘ 约定，其他平台是 Ctrl+…。
      items: editMenuItems(isMac, onEditCommand),
    },
    {
      id: "view",
      label: t("查看"),
      items: [
        { label: t("刷新"), action: "refresh", onClick: onRefresh },
        { separator: true },
        { label: t("连接信息"), action: "toggle-info", onClick: onToggleInfo },
        { label: t("查询历史"), action: "history", onClick: onHistory },
        { label: t("代码片段"), action: "snippets", onClick: onSnippets },
        { label: t("查询库"), action: "panel-library", onClick: () => onOpenPanel("library") },
      ],
    },
    ...(queryMenu && queryMenu.length > 0
      ? [{ id: "query", label: t("查询"), items: queryMenu }]
      : []),
    {
      id: "tools",
      label: t("工具"),
      items: [
        { label: t("全局搜索..."), action: "search", onClick: onSearch },
        { label: t("会话管理..."), action: "sessions", onClick: onSessions },
        { label: t("锁等待..."), action: "locks", onClick: onLocks },
        { label: t("用户与权限"), action: "panel-users", onClick: () => onOpenPanel("users") },
        { label: t("计划任务"), action: "panel-tasks", onClick: () => onOpenPanel("tasks") },
        { separator: true },
        { label: t("结构对比..."), action: "compare-schemas", onClick: onCompareSchemas },
        { label: t("数据传输..."), action: "transfer", onClick: onTransfer },
        { label: t("数据同步..."), action: "data-sync", onClick: onDataSync },
      ],
    },
    {
      id: "settings",
      label: t("设置"),
      items: [
        { label: t("选项..."), action: "settings", onClick: onSettings },
        { label: t("AI 助手..."), action: "ai-settings", onClick: onAiSettings },
      ],
    },
    {
      id: "window",
      label: t("窗口"),
      items: [
        { label: t("关闭标签页"), action: "close-tab", onClick: onCloseTab },
        { label: t("关闭所有标签页"), action: "close-all-tabs", onClick: onCloseAllTabs },
      ],
    },
    {
      id: "help",
      label: t("帮助"),
      items: [
        { label: t("快捷键"), action: "shortcuts", onClick: onShortcuts },
        { separator: true },
        { label: t("关于 Tessera"), action: "about", onClick: onAbout },
      ],
    },
  ];
}

/** 去掉 onClick 等不可序列化字段，只留主进程建原生菜单需要的部分。 */
export function toNativeMenus(menus: MenuBarMenu[]): NativeMenu[] {
  const item = (entry: MenuItem): NativeMenuItem =>
    entry.separator
      ? { separator: true }
      : {
          action: entry.action,
          label: entry.label,
          disabled: entry.disabled,
          children: entry.children?.map(item),
        };
  return menus.map((menu) => ({
    id: menu.id,
    label: menu.label,
    items: menu.items.map(item),
  }));
}

export function MenuBar(props: Props) {
  const menus = buildMenuBarMenus(props);

  return (
    <div className="menubar">
      {menus.map((menu) => (
        <button
          key={menu.id}
          className="menubar-item"
          onClick={(event) => {
            const rect = event.currentTarget.getBoundingClientRect();
            props.onMenu(rect.left, rect.bottom + 2, menu.items);
          }}
        >
          {menu.label}
        </button>
      ))}
    </div>
  );
}