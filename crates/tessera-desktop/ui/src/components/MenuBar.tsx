import type { MenuItem } from "./ContextMenu";
import type { EditorCommand } from "./SqlEditor";
import type { RibbonPanel } from "./Ribbon";
import { t } from "../i18n";

type Props = {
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

export function MenuBar({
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
  onMenu,
}: Props) {
  const menus: { label: string; items: MenuItem[] }[] = [
    {
      label: t("文件"),
      items: [
        { label: t("新建连接..."), onClick: onNewConnection },
        { label: t("导入 Navicat 连接..."), onClick: onImportNavicat },
        { label: t("导入连接..."), onClick: onImportConnections },
        { label: t("导出连接..."), onClick: onExportConnections },
        { label: t("新建查询"), onClick: onNewQuery },
        { separator: true },
        { label: t("打开 SQL 文件..."), onClick: onOpenSqlFile },
        ...(recentSqlFiles.length > 0
          ? [
              {
                label: t("最近打开的文件"),
                children: recentSqlFiles.map((path) => ({
                  label: path.split(/[\/]/).pop() ?? path,
                  onClick: () => onOpenRecentSql(path),
                })),
              },
            ]
          : []),
        { label: t("另存为 SQL 文件..."), onClick: onSaveSqlFile },
        { separator: true },
        { label: t("关闭标签页"), onClick: onCloseTab },
        { label: t("关闭所有标签页"), onClick: onCloseAllTabs },
      ],
    },
    {
      label: t("编辑"),
      // 这些命令以前是四个灰着的占位项；编辑器其实早就支持，直接接上。
      items: [
        { label: t("撤销 · Ctrl+Z"), onClick: () => onEditCommand("undo") },
        { label: t("重做 · Ctrl+Y"), onClick: () => onEditCommand("redo") },
        { separator: true },
        { label: t("剪切 · Ctrl+X"), onClick: () => onEditCommand("cut") },
        { label: t("复制 · Ctrl+C"), onClick: () => onEditCommand("copy") },
        { label: t("粘贴 · Ctrl+V"), onClick: () => onEditCommand("paste") },
        { separator: true },
        { label: t("全选 · Ctrl+A"), onClick: () => onEditCommand("selectAll") },
      ],
    },
    {
      label: t("查看"),
      items: [
        { label: t("刷新"), onClick: onRefresh },
        { separator: true },
        { label: t("连接信息"), onClick: onToggleInfo },
        { label: t("查询历史"), onClick: onHistory },
        { label: t("代码片段"), onClick: onSnippets },
        { label: t("查询库"), onClick: () => onOpenPanel("library") },
      ],
    },
    ...(queryMenu && queryMenu.length > 0
      ? [{ label: t("查询"), items: queryMenu }]
      : []),
    {
      label: t("工具"),
      items: [
        { label: t("全局搜索..."), onClick: onSearch },
        { label: t("会话管理..."), onClick: onSessions },
        { label: t("锁等待..."), onClick: onLocks },
        { label: t("用户与权限"), onClick: () => onOpenPanel("users") },
        { label: t("计划任务"), onClick: () => onOpenPanel("tasks") },
        { separator: true },
        { label: t("结构对比..."), onClick: onCompareSchemas },
        { label: t("数据传输..."), onClick: onTransfer },
        { label: t("数据同步..."), onClick: onDataSync },
      ],
    },
    {
      label: t("设置"),
      items: [
        { label: t("选项..."), onClick: onSettings },
        { label: t("AI 助手..."), onClick: onAiSettings },
      ],
    },
    {
      label: t("窗口"),
      items: [
        { label: t("关闭标签页"), onClick: onCloseTab },
        { label: t("关闭所有标签页"), onClick: onCloseAllTabs },
      ],
    },
    {
      label: t("帮助"),
      items: [
        { label: t("快捷键"), onClick: onShortcuts },
        { separator: true },
        { label: t("关于 Tessera"), onClick: onAbout },
      ],
    },
  ];

  return (
    <div className="menubar">
      {menus.map((menu) => (
        <button
          key={menu.label}
          className="menubar-item"
          onClick={(event) => {
            const rect = event.currentTarget.getBoundingClientRect();
            onMenu(rect.left, rect.bottom + 2, menu.items);
          }}
        >
          {menu.label}
        </button>
      ))}
    </div>
  );
}
