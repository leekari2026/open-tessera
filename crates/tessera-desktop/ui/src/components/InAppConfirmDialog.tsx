import { useState } from "react";
import { t } from "../i18n";

export type ConfirmRequest = {
  id: string;
  title: string;
  message: string;
  confirmLabel?: string;
  /** 生产连接等不能关闭的确认：不显示「不再提示」。 */
  locked?: boolean;
};

type Props = {
  request: ConfirmRequest;
  onResolve: (confirmed: boolean, dontAskAgain: boolean) => void;
};

/** 应用内确认框：支持「不再提示」。 */
export function InAppConfirmDialog({ request, onResolve }: Props) {
  const [dontAsk, setDontAsk] = useState(false);
  return (
    <div className="modal-mask" onMouseDown={() => onResolve(false, false)}>
      <div className="modal" onMouseDown={(event) => event.stopPropagation()}>
        <div className="modal-head">
          <h2>{request.title}</h2>
        </div>
        <div className="confirm-body">{request.message}</div>
        {!request.locked ? (
          <label className="search-check confirm-check">
            <input
              type="checkbox"
              checked={dontAsk}
              onChange={(event) => setDontAsk(event.target.checked)}
            />
            {t("不再提示")}
          </label>
        ) : null}
        <div className="modal-foot">
          <span className="spacer" />
          <button className="btn" onClick={() => onResolve(false, false)}>
            {t("取消")}
          </button>
          <button
            className="btn primary"
            onClick={() => onResolve(true, dontAsk)}
          >
            {request.confirmLabel ?? t("确定")}
          </button>
        </div>
      </div>
    </div>
  );
}
