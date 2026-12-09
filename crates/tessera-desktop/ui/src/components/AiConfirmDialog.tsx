import { useEffect, useState } from "react";
import { answerAiConfirm, useAiConfirm } from "../aiStore";
import { t } from "../i18n";

/**
 * 「AI 助手请求执行查询」的确认框。
 *
 * 模型每次要执行只读查询都会经过这里：显示完整 SQL，用户同意后才会执行。
 * 即使应用里没有打开 AI 面板，确认框也会出现，请求不会在后台悄悄执行。
 */
export function AiConfirmDialog() {
  const pending = useAiConfirm();
  const [autoApprove, setAutoApprove] = useState(false);

  // 每次新的确认都从不勾选开始。
  useEffect(() => {
    setAutoApprove(false);
  }, [pending]);

  useEffect(() => {
    if (!pending) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        void answerAiConfirm(false, false);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [pending]);

  if (!pending) return null;

  return (
    <div
      className="modal-mask"
      onMouseDown={() => void answerAiConfirm(false, false)}
    >
      <div
        className="modal prompt ai-confirm"
        role="dialog"
        aria-labelledby="ai-confirm-title"
        onMouseDown={(event) => event.stopPropagation()}
      >
        <div className="modal-head">
          <h2 id="ai-confirm-title">{t("AI 助手请求执行查询")}</h2>
        </div>
        <div className="prompt-body">
          <p className="prompt-desc">
            {t("模型想要执行下面这条只读查询（最多返回 200 行），执行结果只用于回答你的问题。 同意后才会执行。")}</p>
          <pre className="ai-confirm-sql">{pending.sql}</pre>
          <label className="ai-confirm-check">
            <input
              type="checkbox"
              checked={autoApprove}
              onChange={(event) => setAutoApprove(event.target.checked)}
            />
            {t("本对话内不再询问（仍然只允许只读查询）")}</label>
        </div>
        <div className="modal-foot">
          <button className="btn" onClick={() => void answerAiConfirm(false, false)}>
            {t("拒绝")}</button>
          <button
            className="btn primary"
            autoFocus
            onClick={() => void answerAiConfirm(true, autoApprove)}
          >
            {t("执行")}</button>
        </div>
      </div>
    </div>
  );
}
