import { useEffect } from "react";
import { t } from "../i18n";

/** 一个可选项。`danger` 用于删除、放弃这类不可撤销的动作。 */
export type Choice = {
  id: string;
  label: string;
  danger?: boolean;
  primary?: boolean;
};

type Props = {
  title: string;
  message: string;
  choices: Choice[];
  onChoose: (id: string) => void;
  /** Esc 的处理；默认选最后一项（约定最后一项是「取消」）。 */
  onCancel?: () => void;
};

/**
 * 三个以上选项的确认框。
 *
 * 系统自带的确认框只有确定 / 取消，断开连接时要问「提交 / 回滚 / 取消」，
 * 关闭标签页时要问「保存 / 放弃 / 取消」，所以这里自己画一个。
 */
export function ChoiceDialog({ title, message, choices, onChoose, onCancel }: Props) {
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      event.stopPropagation();
      onCancel?.();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [onCancel]);

  return (
    <div className="modal-backdrop">
      <div className="modal choice-modal">
        <div className="modal-head">
          <strong>{title}</strong>
        </div>
        <div className="choice-body">{message}</div>
        <div className="choice-actions">
          {choices.map((choice) => (
            <button
              key={choice.id}
              className={`btn${choice.primary ? " primary" : ""}${
                choice.danger ? " danger" : ""
              }`}
              onClick={() => onChoose(choice.id)}
            >
              {choice.label}
            </button>
          ))}
        </div>
      </div>
    </div>
  );
}
