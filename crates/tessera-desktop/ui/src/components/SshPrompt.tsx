import { useState } from "react";
import type { Profile } from "../types";
import { Icon } from "./Icon";
import { t } from "../i18n";

type Props = {
  profile: Profile;
  needPassword: boolean;
  needPassphrase: boolean;
  onSubmit: (password: string, passphrase: string) => void;
  onCancel: () => void;
};

/** 未保存密码/口令时，连接前询问。 */
export function SshPrompt({
  profile,
  needPassword,
  needPassphrase,
  onSubmit,
  onCancel,
}: Props) {
  const [password, setPassword] = useState("");
  const [passphrase, setPassphrase] = useState("");

  function submit() {
    onSubmit(password, passphrase);
  }

  return (
    <div className="modal-mask" onMouseDown={onCancel}>
      <div
        className="modal ssh-prompt"
        onMouseDown={(event) => event.stopPropagation()}
      >
        <div className="modal-head">
          <h2>{t("SSH 登录 ·")}{" "}{profile.name}</h2>
          <button className="icon-btn" onClick={onCancel} title={t("关闭")}>
            <Icon name="close" size={12} />
          </button>
        </div>

        <div className="conn-body">
          <div className="form-table">
            {needPassword ? (
              <label>
                <span>{t("SSH 密码")}</span>
                <input
                  type="password"
                  autoFocus
                  value={password}
                  onChange={(event) => setPassword(event.target.value)}
                  onKeyDown={(event) => {
                    if (event.key === "Enter" && !needPassphrase) submit();
                  }}
                />
              </label>
            ) : null}
            {needPassphrase ? (
              <label>
                <span>{t("私钥口令")}</span>
                <input
                  type="password"
                  autoFocus={!needPassword}
                  value={passphrase}
                  onChange={(event) => setPassphrase(event.target.value)}
                  onKeyDown={(event) => {
                    if (event.key === "Enter") submit();
                  }}
                />
              </label>
            ) : null}
            <div className="form-note">
              {t("密码/口令未保存，只用于本次连接。")}</div>
          </div>
        </div>

        <div className="modal-foot conn-foot">
          <span className="spacer" />
          <button className="btn" onClick={onCancel}>
            {t("取消")}</button>
          <button className="btn primary" onClick={submit}>
            {t("确定")}</button>
        </div>
      </div>
    </div>
  );
}
