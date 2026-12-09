import { t } from "../i18n";

type Props = {
  title: string;
  sql: string;
  /** 红字提醒（例如外键引用）。 */
  warning?: string | null;
  /** 附带的清单，例如引用这张表的外键。 */
  details?: { title: string; items: string[] } | null;
  confirmLabel: string;
  busy?: boolean;
  onConfirm: () => void;
  onClose: () => void;
};

/**
 * 执行破坏性 / 结构变更前的 SQL 预览。
 *
 * 删除与重命名共用：先让用户看到「将要执行什么」，再决定。
 */
export function SqlPreviewDialog({
  title,
  sql,
  warning,
  details,
  confirmLabel,
  busy,
  onConfirm,
  onClose,
}: Props) {
  async function copy() {
    try {
      await navigator.clipboard.writeText(sql);
    } catch {
      // 剪贴板不可用时用户仍可手动选中。
    }
  }

  return (
    <div className="modal-mask" onMouseDown={busy ? undefined : onClose}>
      <div className="modal wide" onMouseDown={(event) => event.stopPropagation()}>
        <div className="modal-head">
          <h2>{title}</h2>
          <button className="icon-btn" onClick={onClose} title={t("关闭")}>
            ×
          </button>
        </div>

        {warning ? <div className="preview-warning">{warning}</div> : null}
        {details && details.items.length > 0 ? (
          <div className="preview-details">
            <div className="preview-details-title">
              {details.title}（{details.items.length}）
            </div>
            <ul>
              {details.items.map((item) => (
                <li key={item}>{item}</li>
              ))}
            </ul>
          </div>
        ) : null}

        <pre className="ddl-text generator-sql">{sql}</pre>

        <div className="modal-foot">
          <button className="btn" onClick={() => void copy()}>
            {t("复制")}
          </button>
          <span className="spacer" />
          <button className="btn" onClick={onClose} disabled={busy}>
            {t("取消")}
          </button>
          <button className="btn primary" onClick={onConfirm} disabled={busy}>
            {busy ? t("执行中…") : confirmLabel}
          </button>
        </div>
      </div>
    </div>
  );
}
