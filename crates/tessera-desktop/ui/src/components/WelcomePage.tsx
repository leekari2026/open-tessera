import { t } from "../i18n";
import { Icon } from "./Icon";

type Props = {
  busy: boolean;
  onCreateConnection: () => void;
  onOpenDemo: () => void;
  onOpenSqlFile: () => void;
};

/** 没有任何连接时的欢迎页。 */
export function WelcomePage({
  busy,
  onCreateConnection,
  onOpenDemo,
  onOpenSqlFile,
}: Props) {
  return (
    <div className="welcome welcome-home">
      <Icon name="database" size={42} />
      <strong>{t("欢迎使用 Tessera")}</strong>
      <span>{t("从一个连接开始。也可以先打开内置的示例库看看。")}</span>
      <div className="welcome-actions">
        <button className="btn primary" onClick={onCreateConnection}>
          {t("新建连接")}
        </button>
        <button className="btn" onClick={onOpenDemo} disabled={busy}>
          {busy ? t("正在准备示例库…") : t("打开示例库")}
        </button>
        <button className="btn" onClick={onOpenSqlFile}>
          {t("打开 SQL 文件")}
        </button>
      </div>
    </div>
  );
}
