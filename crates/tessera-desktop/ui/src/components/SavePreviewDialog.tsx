import { t } from "../i18n";

type Props = {
  statements: string[];
  inserts: number;
  updates: number;
  deletes: number;
  onCancel: () => void;
  onConfirm: () => void;
};

/**
 * 保存表更改前的 SQL 预览（DBeaver 的 Save Preview）。
 *
 * 只展示将要执行的语句，不执行；确认后由调用方真正提交。
 */
export function SavePreviewDialog({
  statements,
  inserts,
  updates,
  deletes,
  onCancel,
  onConfirm,
}: Props) {
  return (
    <div className="modal-backdrop" onClick={onCancel}>
      <div
        className="modal save-preview-modal"
        onClick={(event) => event.stopPropagation()}
      >
        <div className="modal-head">
          <strong>{t("保存更改")}</strong>
          <button className="btn btn-small" onClick={onCancel}>
            {t("关闭")}</button>
        </div>
        <div className="save-preview-body">
          <div className="grid-hint">
            {t("新增 {0} 行 · 修改 {1} 行 · 删除 {2} 行", {
              0: inserts,
              1: updates,
              2: deletes,
            })}
          </div>
          <pre className="save-preview-sql">{statements.join("\n")}</pre>
        </div>
        <div className="save-preview-actions">
          <button className="btn" onClick={onCancel}>
            {t("取消")}</button>
          <button className="btn primary" onClick={onConfirm}>
            {t("执行")}</button>
        </div>
      </div>
    </div>
  );
}
