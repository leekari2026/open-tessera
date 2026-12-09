import type { DumpPhase } from "../types";
import { useProgressEta } from "../useProgressEta";
import { t } from "../i18n";

/** 导出进度快照，与后端 `SessionEvent::DumpProgress` 对齐。 */
export type DumpProgressState = {
  tablesDone: number;
  tablesTotal: number;
  rowsDone: number;
  /** 当前正在导出的表名；阶段切换时为空。 */
  current: string;
  phase: DumpPhase;
  /** 目标文件路径，用于在标题里显示。 */
  path: string;
  /** 数据库 / 连接名，说明这次导的是哪个库。 */
  source: string;
  /** 开始导出的时刻（`Date.now()`），用于算已用时间。 */
  startedAt: number;
};

type Props = {
  progress: DumpProgressState;
  /** 导出结束（成功或失败）后才有值；有值时才能关闭。 */
  done: { ok: boolean; message: string } | null;
  onClose: () => void;
};

/** 阶段 → 文案。 */
function phaseLabel(phase: DumpPhase): string {
  switch (phase) {
    case "readingCatalog":
      return t("正在读取数据库结构…");
    case "writingTables":
      return t("正在导出表结构与数据…");
    case "finishing":
      return t("正在写入文件…");
    default:
      return t("正在导出…");
  }
}

/**
 * 导出进度弹窗。
 *
 * 大库导出可能跑几分钟，没有进度用户不知道卡在哪、也不知道还要等多久。
 * 所以除了进度条，还显示「已用时间 + 预计剩余」——预计时间按对象完成率估，
 * 详见 `progressEta.ts`。
 *
 * 导出期间**不能关闭**（`done` 为 null 时按钮禁用、遮罩点击无效），
 * 避免关掉后进程还在后台跑、用户以为失败了。
 */
export function DumpProgressDialog({ progress, done, onClose }: Props) {
  const total = progress.tablesTotal;
  const percent =
    total > 0
      ? Math.min(100, Math.round((progress.tablesDone / total) * 100))
      : progress.phase === "finishing"
        ? 99
        : 0;
  const running = done === null;

  // 结构读取阶段对象总数还不知道（total 为 0），这时只显示已用时间。
  const etaText = useProgressEta(
    progress.startedAt,
    progress.tablesDone,
    total,
    running,
  );

  return (
    <div
      className="modal-mask"
      onMouseDown={() => {
        // 导出中不允许点遮罩关闭。
        if (!running) onClose();
      }}
    >
      <div
        className="modal dump-progress"
        onMouseDown={(event) => event.stopPropagation()}
        onKeyDown={(event) => {
          if (event.key === "Escape" && !running) onClose();
        }}
      >
        <div className="modal-head">
          <h2>{running ? t("正在导出 SQL") : done.ok ? t("导出完成") : t("导出失败")}</h2>
          {running ? null : (
            <button className="icon-btn" onClick={onClose} title={t("关闭")}>
              ×
            </button>
          )}
        </div>

        <div className="dump-progress-body">
          <div className="dump-progress-target" title={progress.path}>
            <span className="dump-progress-source">{progress.source}</span>
            <span className="dump-progress-path">{progress.path}</span>
          </div>

          <div className="dump-progress-bar">
            <div
              className={`dump-progress-fill${done && !done.ok ? " failed" : ""}`}
              style={{ width: `${percent}%` }}
            />
          </div>

          <div className="dump-progress-meta">
            <span>{percent}%</span>
            <span className="spacer" />
            {total > 0 ? (
              <span>
                {progress.tablesDone} / {total} {t("个对象")}</span>
            ) : null}
            {progress.rowsDone > 0 ? (
              <span>{progress.rowsDone.toLocaleString()} {t("行")}</span>
            ) : null}
          </div>

          <div className="dump-progress-status">
            {running ? (
              <>
                {phaseLabel(progress.phase)}
                {progress.current ? (
                  <span className="dump-progress-current">
                    {" "}
                    {progress.current}
                  </span>
                ) : null}
              </>
            ) : (
              <span className={done.ok ? "" : "dump-progress-error"}>
                {done.message}
              </span>
            )}
          </div>

          {/* 已用时间 / 预计剩余：只在导出中显示，结束后用结果文案代替。 */}
          {etaText ? <div className="dump-progress-eta">{etaText}</div> : null}
        </div>

        <div className="modal-foot">
          <span className="spacer" />
          <button
            className="btn primary"
            onClick={onClose}
            disabled={running}
            title={running ? t("导出进行中，完成前无法关闭") : t("关闭")}
          >
            {running ? t("导出中…") : t("关闭")}
          </button>
        </div>
      </div>
    </div>
  );
}