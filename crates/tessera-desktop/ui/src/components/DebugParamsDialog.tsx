import { useEffect, useMemo, useRef, useState } from "react";
import { argumentLabel, buildRoutineCall, parseRoutineArguments } from "../routines";
import type { RoutineRef } from "../types";
import { t } from "../i18n";

type Props = {
  routine: RoutineRef;
  namespace: string | null;
  driver: string;
  onCancel: () => void;
  /** `call` 是完整的调用语句。 */
  onStart: (call: string) => void;
};

/**
 * 调试前填写实参。值按 SQL 表达式原样拼进调用语句：数字写 `7`，文本写 `'abc'`，
 * 留空就是 NULL；声明了默认值的参数可以不填。
 */
export function DebugParamsDialog({ routine, namespace, driver, onCancel, onStart }: Props) {
  const arguments_ = useMemo(
    () => parseRoutineArguments(routine.arguments),
    [routine.arguments],
  );
  const [values, setValues] = useState<string[]>(() => arguments_.map(() => ""));
  const [error, setError] = useState<string | null>(null);
  const firstInput = useRef<HTMLInputElement>(null);

  useEffect(() => {
    firstInput.current?.focus();
  }, []);

  const call = useMemo(
    () =>
      buildRoutineCall(
        routine,
        namespace,
        driver,
        // 预览时空参数先用占位符，真正开始前会校验。
        values.map((value, index) =>
          value.trim() ? value.trim() : `<${argumentLabel(arguments_[index], index)}>`,
        ),
      ),
    [routine, namespace, driver, values, arguments_],
  );

  function start() {
    const missing = values.findIndex(
      (value, index) => !value.trim() && !arguments_[index].hasDefault,
    );
    if (missing >= 0) {
      setError(t("请填写 {0}（类型 {1}）", { 0: argumentLabel(arguments_[missing], missing), 1: arguments_[missing].type }));
      return;
    }
    onStart(buildRoutineCall(routine, namespace, driver, values));
  }

  return (
    <div className="modal-mask" onMouseDown={onCancel}>
      <div
        className="modal prompt debug-params"
        onMouseDown={(event) => event.stopPropagation()}
        onKeyDown={(event) => {
          if (event.key === "Enter") {
            event.preventDefault();
            start();
          }
          if (event.key === "Escape") {
            event.preventDefault();
            onCancel();
          }
        }}
      >
        <div className="modal-head">
          <h2>{t("调试")}{" "}{routine.name}</h2>
          <button className="icon-btn" onClick={onCancel} title={t("关闭")}>
            ×
          </button>
        </div>
        <div className="prompt-body">
          <p className="prompt-desc">
            {t("填写调用时要传的实参。值是 SQL 表达式：数字直接写，文本用单引号，留空表示 NULL。 调试会真正执行这次调用，函数里的写操作也会生效。")}</p>
          {arguments_.map((argument, index) => (
            <label className="prompt-field" key={`${argument.name}-${index}`}>
              <span>
                {argumentLabel(argument, index)}
                <span className="debug-params-type">{argument.type}</span>
                {argument.hasDefault ? (
                  <span className="prompt-hint">{t("有默认值，可以不填")}</span>
                ) : null}
              </span>
              <input
                ref={index === 0 ? firstInput : undefined}
                value={values[index]}
                placeholder={argument.hasDefault ? t("默认值") : t("必填")}
                onChange={(event) => {
                  setValues((previous) =>
                    previous.map((value, position) =>
                      position === index ? event.target.value : value,
                    ),
                  );
                  setError(null);
                }}
              />
            </label>
          ))}
          <div className="debug-params-call">
            <span>{t("将要执行")}</span>
            <code>{call}</code>
          </div>
          {error ? <div className="prompt-error">{error}</div> : null}
        </div>
        <div className="modal-foot">
          <span className="spacer" />
          <button className="btn" onClick={onCancel}>
            {t("取消")}</button>
          <button className="btn primary" onClick={start}>
            {t("开始调试")}</button>
        </div>
      </div>
    </div>
  );
}
