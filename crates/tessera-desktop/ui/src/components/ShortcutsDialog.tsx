import { t } from "../i18n";

const GROUPS: { title: string; items: [string, string][] }[] = [
  {
    title: t("编辑器"),
    items: [
      ["Ctrl+Enter / F5", t("执行选区或光标所在语句")],
      ["Ctrl+Shift+Enter", t("执行整个标签页")],
      ["Alt+P", t("从光标所在语句执行到末尾")],
      ["Esc", t("取消正在执行的查询")],
      ["Ctrl+/", t("行注释")],
      ["Ctrl+Shift+/", t("块注释")],
      ["Ctrl+Space", t("触发补全")],
      ["Ctrl+Shift+F", t("格式化 SQL")],
      ["Ctrl+F", t("查找替换")],
      ["Ctrl+S", t("保存 SQL 文件")],
    ],
  },
  {
    title: t("结果网格"),
    items: [
      ["Ctrl+C / Ctrl+V", t("复制 / 粘贴单元格")],
      ["Ctrl+Z / Ctrl+Y", t("撤销 / 重做")],
      ["Ctrl+F", t("网格内查找")],
      ["Ctrl+G", t("跳到指定行")],
    ],
  },
  {
    title: t("全局"),
    items: [
      ["Ctrl+Q", t("新建查询")],
      ["Ctrl+W", t("关闭标签页")],
      ["F5", t("刷新")],
    ],
  },
];

export function ShortcutsDialog({ onClose }: { onClose: () => void }) {
  return (
    <div className="modal-mask" onMouseDown={onClose}>
      <div className="modal wide" onMouseDown={(event) => event.stopPropagation()}>
        <div className="modal-head">
          <h2>{t("快捷键")}</h2>
          <button className="icon-btn" onClick={onClose} title={t("关闭")}>
            ×
          </button>
        </div>
        <div className="shortcut-list">
          {GROUPS.map((group) => (
            <div key={group.title} className="shortcut-group">
              <div className="settings-section-title">{group.title}</div>
              {group.items.map(([keys, label]) => (
                <div key={keys} className="shortcut-row">
                  <kbd>{keys}</kbd>
                  <span>{label}</span>
                </div>
              ))}
            </div>
          ))}
        </div>
        <div className="modal-foot">
          <span className="spacer" />
          <button className="btn primary" onClick={onClose}>
            {t("关闭")}
          </button>
        </div>
      </div>
    </div>
  );
}
