import { useEffect, useRef, useState } from "react";
import { t } from "../i18n";

type Props = {
  title: string;
  description?: string;
  confirmLabel?: string;
  /** 返回错误信息表示失败（显示在对话框里），返回 null 表示成功。 */
  onSubmit: (passphrase: string) => Promise<string | null>;
  onCancel: () => void;
};

/**
 * 输入口令的对话框：导入带加密密码的连接文件时使用。
 *
 * 与 `PromptDialog` 分开是因为这里的输入框需要 `type="password"`，
 * 且取消时上层不需要处理未决 Promise。
 */
export function PassphraseDialog({
  title,
  description,
  confirmLabel = t("确定"),
  onSubmit,
  onCancel,
}: Props) {
  const [value, setValue] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    inputRef.current?.focus();
  }, []);

  async function submit() {
    if (busy) return;
    if (!value.trim()) {
      setError(t("口令不能为空"));
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const message = await onSubmit(value.trim());
      if (message) {
        setError(message);
        setBusy(false);
      }
    } catch (cause) {
      setError(String(cause));
      setBusy(false);
    }
  }

  return (
    <div className="modal-mask" onMouseDown={onCancel}>
      <div
        className="modal prompt"
        onMouseDown={(event) => event.stopPropagation()}
        onKeyDown={(event) => {
          if (event.key === "Enter") {
            event.preventDefault();
            void submit();
          }
          if (event.key === "Escape") {
            event.preventDefault();
            onCancel();
          }
        }}
      >
        <div className="modal-head">
          <h2>{title}</h2>
          <button className="icon-btn" onClick={onCancel} title={t("关闭")}>
            ×
          </button>
        </div>
        <div className="prompt-body">
          {description ? <p className="prompt-desc">{description}</p> : null}
          <label className="prompt-field">
            <span>{t("口令")}</span>
            <input
              ref={inputRef}
              type="password"
              value={value}
              placeholder={t("导出连接时设置的口令")}
              onChange={(event) => setValue(event.target.value)}
            />
          </label>
          {error ? <div className="prompt-error">{error}</div> : null}
        </div>
        <div className="modal-foot">
          <span className="spacer" />
          <button className="btn" onClick={onCancel} disabled={busy}>
            {t("取消")}
          </button>
          <button
            className="btn primary"
            onClick={() => void submit()}
            disabled={busy}
          >
            {busy ? t("处理中…") : confirmLabel}
          </button>
        </div>
      </div>
    </div>
  );
}
