import type { NavicatImportResult } from "../types";
import { Icon } from "./Icon";
import { t } from "../i18n";

type Props = {
  result: NavicatImportResult;
  /** 对话框标题；默认是 Navicat 导入。 */
  title?: string;
  onClose: () => void;
};

/**
 * 连接导入的汇总。被跳过的连接和密码警告集中展示，
 * 避免用户以为「全部导入成功」。
 */
export function ImportResultDialog({ result, title, onClose }: Props) {
  const { imported, skipped, warnings } = result;
  const total = imported.length + skipped.length;

  return (
    <div className="modal-mask" onMouseDown={onClose}>
      <div
        className="modal wide import-result"
        onMouseDown={(event) => event.stopPropagation()}
      >
        <div className="modal-head">
          <h2>{title ?? t("导入 Navicat 连接")}</h2>
          <button className="icon-btn" onClick={onClose} title={t("关闭")}>
            <Icon name="close" size={12} />
          </button>
        </div>

        <div className="conn-body">
          <div className="import-summary">
            {t("共")}{" "}{total} {t("条连接，成功导入")}<strong>{imported.length}</strong> {t("条")}{" "}{skipped.length > 0 ? t("，跳过 {0} 条", { 0: skipped.length }) : ""}。
          </div>

          {imported.length > 0 ? (
            <div className="import-section">
              <div className="import-section-title">{t("已导入")}</div>
              <ul className="import-list">
                {imported.map((profile) => (
                  <li key={profile.id}>
                    <span className="import-name">{profile.name}</span>
                    <span className="import-meta">{profile.driver}</span>
                    <span className="import-meta">
                      {profile.driver === "sqlite"
                        ? profile.database
                        : `${profile.host}:${profile.port}`}
                    </span>
                    {profile.hasPassword ? null : (
                      <span className="import-flag">{t("无密码")}</span>
                    )}
                    {profile.useSsh ? (
                      <span className="import-flag">SSH</span>
                    ) : null}
                  </li>
                ))}
              </ul>
            </div>
          ) : null}

          {skipped.length > 0 ? (
            <div className="import-section">
              <div className="import-section-title">{t("已跳过")}</div>
              <ul className="import-list">
                {skipped.map((item) => (
                  <li key={`${item.connType}:${item.name}`}>
                    <span className="import-name">{item.name}</span>
                    <span className="import-meta">{item.connType}</span>
                    <span className="import-reason">{item.reason}</span>
                  </li>
                ))}
              </ul>
            </div>
          ) : null}

          {warnings.length > 0 ? (
            <div className="import-section">
              <div className="import-section-title">{t("需要注意")}</div>
              <ul className="import-list">
                {warnings.map((warning) => (
                  <li key={warning}>
                    <span className="import-reason">{warning}</span>
                  </li>
                ))}
              </ul>
            </div>
          ) : null}
        </div>

        <div className="modal-foot conn-foot">
          <span className="spacer" />
          <button className="btn primary" onClick={onClose}>
            {t("完成")}</button>
        </div>
      </div>
    </div>
  );
}