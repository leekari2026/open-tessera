import { useEffect } from "react";
import { t } from "../i18n";

/** 用户对「语句出错」的选择。 */
export type ScriptErrorChoice = "stop" | "retry" | "skip" | "ignoreAll";

type Props = {
  /** 出错的语句下标（0 基）。 */
  index: number;
  message: string;
  /** 后面还有没有语句：没有时只提供「停止」和「重试」。 */
  hasMore: boolean;
  onChoose: (choice: ScriptErrorChoice) => void;
};

/**
 * 脚本出错时的选择框（DBeaver 的 ExecutionQueueErrorDialog）。
 *
 * 不能点遮罩关闭：必须做出选择脚本才会继续。Esc 等同于「停止」。
 */
export function ScriptErrorDialog({ index, message, hasMore, onChoose }: Props) {
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      event.stopPropagation();
      onChoose("stop");
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [onChoose]);

  return (
    <div className="modal-backdrop">
      <div className="modal script-error-modal">
        <div className="modal-head">
          <strong>{t("语句执行出错")}</strong>
        </div>
        <div className="script-error-body">
          <div className="grid-hint">
            {t("第 {0} 条语句", { 0: index + 1 })}
          </div>
          <pre className="script-error-message">{message}</pre>
          <div className="script-error-hint">
            {t("选择如何处理这条语句。停止会结束本次执行，已执行的部分按设置的提交策略处理。")}
          </div>
        </div>
        <div className="script-error-actions">
          <button className="btn" onClick={() => onChoose("stop")}>
            {t("停止")}</button>
          <button className="btn primary" onClick={() => onChoose("retry")}>
            {t("重试")}</button>
          {hasMore ? (
            <>
              <button className="btn" onClick={() => onChoose("skip")}>
                {t("跳过这一条")}</button>
              <button className="btn" onClick={() => onChoose("ignoreAll")}>
                {t("之后全部忽略")}</button>
            </>
          ) : null}
        </div>
      </div>
    </div>
  );
}
