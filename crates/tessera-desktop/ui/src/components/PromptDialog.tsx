import { useEffect, useRef, useState } from "react";
import { t } from "../i18n";

/** 一个输入框的对话框配置。 */
export type PromptField = {
  key: string;
  label: string;
  /** 初始值。 */
  value?: string;
  placeholder?: string;
  /** 只读展示（例如「重命名 xxx」里的原名）。 */
  readOnly?: boolean;
  /** 说明文字，显示在输入框下方。 */
  hint?: string;
};

type Props = {
  title: string;
  /** 一句话说明，显示在标题下方。 */
  description?: string;
  fields: PromptField[];
  /** 确认按钮文案，默认「确定」。 */
  confirmLabel?: string;
  /** 危险操作时确认按钮用红色。 */
  danger?: boolean;
  onCancel: () => void;
  /** 返回 `null` 表示校验失败（已由组件内提示），否则返回字段值。 */
  onSubmit: (values: Record<string, string>) => string | null | Promise<string | null>;
};

/**
 * 通用输入对话框：重命名表 / 新建数据库这类「填一个名字再执行」的操作都用它。
 *
 * 重命名与建库对话框（`acRenameTableChild` / `acNewDatabase`
 * 都会先弹一个输入框）。校验失败时把错误显示在对话框里，不关窗。
 */
export function PromptDialog({
  title,
  description,
  fields,
  confirmLabel = t("确定"),
  danger,
  onCancel,
  onSubmit,
}: Props) {
  const [values, setValues] = useState<Record<string, string>>(() => {
    const initial: Record<string, string> = {};
    for (const field of fields) initial[field.key] = field.value ?? "";
    return initial;
  });
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const firstEditable = useRef<HTMLInputElement>(null);

  useEffect(() => {
    // 打开就把焦点放到第一个可编辑框，省一次点击。
    const target = firstEditable.current;
    if (target) {
      target.focus();
      target.select();
    }
  }, []);

  async function submit() {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      const message = await onSubmit(values);
      if (message) {
        setError(message);
        setBusy(false);
      }
      // 成功时由上层关闭对话框（onSubmit 里 onCancel 或重新拉数据）。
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
          {description ? (
            <p className="prompt-desc">{description}</p>
          ) : null}
          {fields.map((field, index) => (
            <label className="prompt-field" key={field.key}>
              <span>{field.label}</span>
              <input
                ref={index === 0 && !field.readOnly ? firstEditable : undefined}
                value={values[field.key] ?? ""}
                readOnly={field.readOnly}
                placeholder={field.placeholder}
                onChange={(event) =>
                  setValues((previous) => ({
                    ...previous,
                    [field.key]: event.target.value,
                  }))
                }
              />
              {field.hint ? (
                <span className="prompt-hint">{field.hint}</span>
              ) : null}
            </label>
          ))}
          {error ? <div className="prompt-error">{error}</div> : null}
        </div>
        <div className="modal-foot">
          <span className="spacer" />
          <button className="btn" onClick={onCancel} disabled={busy}>
            {t("取消")}</button>
          <button
            className={`btn ${danger ? "danger" : "primary"}`}
            onClick={() => void submit()}
            disabled={busy}
          >
            {busy ? t("执行中…") : confirmLabel}
          </button>
        </div>
      </div>
    </div>
  );
}
