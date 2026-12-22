import { buildShortcutGroups } from "../editKeys";
import { t } from "../i18n";

export function ShortcutsDialog({
  isMac,
  onClose,
}: {
  /** macOS：键位提示用 ⌘ / ⌥ / ⌃ 符号，其他平台用 Ctrl / Alt 文案。 */
  isMac: boolean;
  onClose: () => void;
}) {
  const groups = buildShortcutGroups(isMac);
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
          {groups.map((group) => (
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