import { useEffect, useState } from "react";
import { t } from "../i18n";
import type { ExplainOptions } from "../types";

type Props = {
  initial: ExplainOptions;
  onRun: (options: ExplainOptions) => void;
  onCancel: () => void;
};

/**
 * 执行计划选项（PostgreSQL）。
 *
 * 选项与 DBeaver 的 PlanConfigDialog 对齐；`ANALYZE` 会真的执行语句，
 * 所以这里把风险写在勾选项里，执行端会在事务里跑完再回滚。
 */
export function ExplainOptionsDialog({ initial, onRun, onCancel }: Props) {
  const [options, setOptions] = useState<ExplainOptions>(initial);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      event.stopPropagation();
      onCancel();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [onCancel]);

  function toggle(key: keyof ExplainOptions) {
    setOptions((previous) => ({ ...previous, [key]: !previous[key] }));
  }

  const analyzeOnly = !options.analyze;

  return (
    <div className="modal-backdrop">
      <div className="modal choice-modal">
        <div className="modal-head">
          <strong>{t("执行计划选项")}</strong>
        </div>
        <div className="choice-body">
          <label className="search-check">
            <input
              type="checkbox"
              checked={options.analyze}
              onChange={() => toggle("analyze")}
            />
            {t("ANALYZE：实际执行语句，随后回滚（会真实运行，可能较慢）")}
          </label>
          <label className="search-check">
            <input
              type="checkbox"
              checked={options.verbose}
              onChange={() => toggle("verbose")}
            />
            {t("VERBOSE：输出详细计划")}
          </label>
          <label className="search-check">
            <input
              type="checkbox"
              checked={options.costs}
              onChange={() => toggle("costs")}
            />
            {t("COSTS：显示估算代价（默认开）")}
          </label>
          <label className="search-check">
            <input
              type="checkbox"
              checked={options.settings}
              onChange={() => toggle("settings")}
            />
            {t("SETTINGS：显示影响计划的参数")}
          </label>
          <label className="search-check">
            <input
              type="checkbox"
              checked={options.buffers}
              disabled={analyzeOnly}
              onChange={() => toggle("buffers")}
            />
            {t("BUFFERS：显示缓冲区使用（需 ANALYZE）")}
          </label>
          <label className="search-check">
            <input
              type="checkbox"
              checked={options.wal}
              disabled={analyzeOnly}
              onChange={() => toggle("wal")}
            />
            {t("WAL：显示 WAL 使用（需 ANALYZE）")}
          </label>
          <label className="search-check">
            <input
              type="checkbox"
              checked={options.timing}
              disabled={analyzeOnly}
              onChange={() => toggle("timing")}
            />
            {t("TIMING：显示实际耗时（默认开，需 ANALYZE）")}
          </label>
          <label className="search-check">
            <input
              type="checkbox"
              checked={options.summary}
              disabled={analyzeOnly}
              onChange={() => toggle("summary")}
            />
            {t("SUMMARY：显示汇总（需 ANALYZE）")}
          </label>
        </div>
        <div className="choice-actions">
          <button className="btn" onClick={onCancel}>
            {t("取消")}
          </button>
          <button className="btn primary" onClick={() => onRun(options)}>
            {t("生成计划")}
          </button>
        </div>
      </div>
    </div>
  );
}
