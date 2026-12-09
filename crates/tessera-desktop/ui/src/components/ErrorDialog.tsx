import { useEffect, useRef } from "react";
import { t } from "../i18n";

type Props = {
  /** 弹窗标题，说明失败发生在哪一步。 */
  title: string;
  message: string;
  onClose: () => void;
};

/**
 * 操作失败的错误弹窗。
 *
 * 错误原来贴在结果区顶部的一条横幅里，长错误（驱动会把服务端整段
 * 报错拼进来）只能靠那个 110px 的小框滚动，很容易被当成结果区的一部分
 * 直接忽略。弹窗把错误顶到眼前，并给出一键复制——用户多半要把这段
 * 拿去搜索或贴给 DBA。
 */
export function ErrorDialog({ title, message, onClose }: Props) {
  const closeRef = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    // 弹窗出现就把焦点收进来，回车/Esc 才有落点。
    // 关掉一条后下一条会接着显示（同一个弹窗换内容），焦点要重新收回来。
    closeRef.current?.focus();
  }, [message]);

  useEffect(() => {
    function onKeyDown(event: KeyboardEvent) {
      if (event.key === "Escape") {
        event.stopPropagation();
        onClose();
      }
    }
    // 捕获阶段：编辑器里也绑了 Esc（关补全/多选），别让它先吃掉这次按键。
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [onClose]);

  async function copy() {
    try {
      await navigator.clipboard.writeText(message);
    } catch {
      // 剪贴板不可用时用户仍可手动选中文本。
    }
  }

  return (
    <div className="modal-mask" onMouseDown={onClose}>
      <div
        className="modal error-dialog"
        onMouseDown={(event) => event.stopPropagation()}
      >
        <div className="modal-head">
          <h2>{title}</h2>
          <button className="icon-btn" onClick={onClose} title={t("关闭")}>
            ×
          </button>
        </div>
        <div className="error-dialog-body">
          <pre className="error-dialog-text">{message}</pre>
        </div>
        <div className="modal-foot">
          <span className="spacer" />
          <button className="btn" onClick={() => void copy()}>
            {t("复制")}</button>
          <button className="btn primary" ref={closeRef} onClick={onClose}>
            {t("关闭")}</button>
        </div>
      </div>
    </div>
  );
}
