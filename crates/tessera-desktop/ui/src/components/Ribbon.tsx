import type { ObjectKind } from "../types";
import { Icon } from "./Icon";
import { t } from "../i18n";

/** Ribbon 上能直接打开的右侧面板。 */
export type RibbonPanel = "library" | "users" | "tasks";

type Props = {
  hasConnection: boolean;
  connected: boolean;
  onNewConnection: () => void;
  onNewQuery: () => void;
  onOpenObjects: (kind: ObjectKind) => void;
  /** 打开当前库的 ER 图。 */
  onOpenModel: () => void;
  onRefresh: () => void;
  /** 打开右侧面板（查询库 / 用户 / 计划任务）。 */
  onOpenPanel: (panel: RibbonPanel) => void;
  /** 打开主窗口右侧的 AI 助手面板。 */
  onOpenAi: () => void;
  /** 把当前库导出为 SQL 脚本。 */
  onBackup: () => void;
  /** 导出当前库的一张或多张表为 CSV / XLSX。 */
  onExportTables: () => void;
  /** 打开全局设置。 */
  onSettings: () => void;
};

type RibbonIcon =
  | "database"
  | "query"
  | "table"
  | "view"
  | "diagram"
  | "user"
  | "backup"
  | "clock"
  | "ai"
  | "refresh";

function RibbonButton({
  icon,
  label,
  onClick,
  disabled,
  title,
}: {
  icon: RibbonIcon;
  label: string;
  onClick?: () => void;
  disabled?: boolean;
  title?: string;
}) {
  return (
    <button
      className="ribbon-btn"
      onClick={onClick}
      disabled={disabled}
      title={title ?? label}
    >
      <Icon name={icon} size={24} />
      <span>{label}</span>
    </button>
  );
}

/**
 * 顶部命令栏：大图标 + 分组。
 *
 * 只放真正能用的命令。以前这里还有「函数 / 查询构建器 / 模型 / BI」四个
 * 永远灰着的按钮——功能没做，摆在最显眼的位置只会让人反复去点。
 * 「模型」（ER 图）已经做出来，所以加回来了；其余三个等功能做出来再说。
 */
export function Ribbon({
  hasConnection,
  connected,
  onNewConnection,
  onNewQuery,
  onOpenObjects,
  onOpenModel,
  onRefresh,
  onOpenPanel,
  onOpenAi,
  onBackup,
  onExportTables,
  onSettings,
}: Props) {
  return (
    <div className="ribbon">
      <div className="ribbon-group">
        <RibbonButton
          icon="database"
          label={t("连接")}
          onClick={onNewConnection}
          title={t("新建连接")}
        />
        <RibbonButton
          icon="query"
          label={t("新建查询")}
          onClick={onNewQuery}
          disabled={!connected}
        />
      </div>

      <span className="ribbon-sep" />

      <div className="ribbon-group">
        <RibbonButton
          icon="table"
          label={t("表")}
          onClick={() => onOpenObjects("table")}
          disabled={!connected}
        />
        <RibbonButton
          icon="view"
          label={t("视图")}
          onClick={() => onOpenObjects("view")}
          disabled={!connected}
        />
        <RibbonButton
          icon="diagram"
          label={t("模型")}
          onClick={onOpenModel}
          disabled={!connected}
          title={t("ER 图：整库的表、主键和外键关系")}
        />
        <RibbonButton
          icon="user"
          label={t("用户")}
          onClick={() => onOpenPanel("users")}
          disabled={!connected}
          title={t("用户与权限")}
        />
      </div>

      <span className="ribbon-sep" />

      <div className="ribbon-group">
        <RibbonButton
          icon="query"
          label={t("查询库")}
          onClick={() => onOpenPanel("library")}
          disabled={!connected}
          title={t("保存的查询")}
        />
        <RibbonButton
          icon="backup"
          label={t("备份")}
          onClick={onBackup}
          disabled={!connected}
          title={t("把当前库导出为 SQL 脚本")}
        />
        <RibbonButton
          icon="table"
          label={t("导出表")}
          onClick={onExportTables}
          disabled={!connected}
          title={t("把一张或多张表导出为 CSV / XLSX，可保存为计划任务")}
        />
        <RibbonButton
          icon="clock"
          label={t("计划任务")}
          onClick={() => onOpenPanel("tasks")}
          disabled={!connected}
        />
        <RibbonButton
          icon="ai"
          label={t("AI 助手")}
          onClick={onOpenAi}
          disabled={!hasConnection}
          title={t("在右侧打开 AI 助手：生成 / 解释 / 优化 / 修复 SQL")}
        />
      </div>

      <span className="ribbon-sep" />

      <div className="ribbon-group">
        <RibbonButton
          icon="refresh"
          label={t("刷新")}
          onClick={onRefresh}
          disabled={!hasConnection}
        />
      </div>

      <span className="ribbon-spacer" />
      <button
        className="ribbon-icon-btn"
        onClick={onSettings}
        title={t("设置")}
      >
        <Icon name="settings" size={19} />
      </button>
      <div className="ribbon-brand">
        <span className="ribbon-brand-mark">T</span>
        Tessera
      </div>
    </div>
  );
}
