import type { Tab } from "../types";
import { serverObjectLabel } from "../serverObjects";
import { Icon } from "./Icon";
import { t } from "../i18n";

type Props = {
  tabs: Tab[];
  activeId: number | null;
  onSelect: (id: number) => void;
  onClose: (id: number) => void;
  onNew: () => void;
  onMenu?: (tab: Tab, x: number, y: number) => void;
  /** 标签页的悬停说明：连接名 / 驱动 / 库，由上层按连接解析。 */
  contextOf?: (tab: Tab) => string;
  /**
   * 标签页所属连接的颜色（连接类型或自定义颜色）；返回 `null` 时不显示。
   * 同一个窗口里可能开着多个连接的查询，颜色用来一眼分清。
   */
  colorOf?: (tab: Tab) => string | null;
};

export function QueryTabs({
  tabs,
  activeId,
  onSelect,
  onClose,
  onNew,
  onMenu,
  contextOf,
  colorOf,
}: Props) {
  return (
    <div className="tabs">
      <div className="tabs-scroll">
        {tabs.map((tab) => {
          const context = contextOf?.(tab);
          const color = colorOf?.(tab) ?? null;
          const fallback =
            tab.kind === "table"
              ? `${tab.namespace ?? ""}.${tab.table ?? tab.title}`
              : tab.kind === "objects"
                ? `${tab.namespace ?? t("默认")} · ${
                    tab.category === "view" ? t("视图") : t("表")
                  }`
                : tab.kind === "designer"
                  ? t("{0}.{1}（结构）", { 0: tab.namespace ?? "", 1: tab.table ?? tab.title })
                  : tab.kind === "er"
                    ? `${tab.namespace ?? t("默认")} · ER 图`
                    : tab.kind === "serverObjects"
                      ? `${tab.namespace ?? t("默认")} · ${serverObjectLabel(tab.objectKind ?? "event")}`
                      : tab.title;
          return (
            <div
              key={tab.id}
              className={`tab${tab.id === activeId ? " active" : ""}`}
              onClick={() => onSelect(tab.id)}
              onAuxClick={(event) => {
                if (event.button === 1) {
                  event.preventDefault();
                  onClose(tab.id);
                }
              }}
              onContextMenu={(event) => {
                if (!onMenu) return;
                event.preventDefault();
                onSelect(tab.id);
                onMenu(tab, event.clientX, event.clientY);
              }}
              title={context ?? fallback}
            >
              {color ? (
                <span className="tab-dot" style={{ background: color }} />
              ) : null}
              <Icon
                name={
                  tab.kind === "query"
                    ? "query"
                    : tab.kind === "key"
                      ? "key"
                      : tab.kind === "objects"
                        ? tab.category === "view"
                          ? "view"
                          : "table"
                        : tab.kind === "designer"
                          ? "model"
                          : tab.kind === "er"
                            ? "diagram"
                            : tab.kind === "routines" ||
                                tab.kind === "routine"
                              ? "function"
                              : "table"
                }
                size={12}
                className="tab-icon"
              />
              <span className="tab-title">
                {tab.sqlDirty ? `• ${tab.title}` : tab.title}
              </span>
              {tab.running ? <span className="tab-spinner" /> : null}
              <button
                className="tab-close"
                title={t("关闭 (Ctrl+W)")}
                onClick={(event) => {
                  event.stopPropagation();
                  onClose(tab.id);
                }}
              >
                <Icon name="close" size={11} />
              </button>
            </div>
          );
        })}
        <button className="tab-new" title={t("新建查询 (Ctrl+Q)")} onClick={onNew}>
          <Icon name="plus" size={14} />
        </button>
      </div>
    </div>
  );
}