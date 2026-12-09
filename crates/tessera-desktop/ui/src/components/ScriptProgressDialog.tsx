/**
 * 运行 SQL 文件的进度弹窗。
 *
 * 和导出弹窗的区别：导入是**可中断**的。几百 MB 的脚本可能跑很久，
 * 用户点取消后后端在语句边界停下来，已经执行的语句保持生效
 * （导入不在事务里包一层——脚本自己可能就有
 * `BEGIN` / `COMMIT`，外面再包一层会改变语义）。
 */
import {
  displayedScriptPercent,
  formatBytes,
  type ScriptProgressState,
} from "../scriptImport";
import { useProgressEta } from "../useProgressEta";
import { t } from "../i18n";

type Props = {
  progress: ScriptProgressState;
  /** 结束（成功 / 失败 / 取消）后才有值；有值时才能关闭。 */
  done: { ok: boolean; message: string } | null;
  onCancel: () => void;
  onClose: () => void;
};

export function ScriptProgressDialog({ progress, done, onCancel, onClose }: Props) {
  const running = done === null;
  const percent = displayedScriptPercent(progress, done);
  /** 取消后还在等会话线程收尾，这时按钮显示「正在停止」。 */
  const stopping = progress.cancelling;
  // 导入按已处理字节数估速率：总字节数一开始就知道，比导出的对象数更准。
  const etaText = useProgressEta(
    progress.startedAt,
    progress.bytesDone,
    progress.bytesTotal,
    running && !stopping,
  );

  return (
    <div
      className="modal-mask"
      onMouseDown={() => {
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
          <h2>
            {running
              ? t("正在运行 SQL 文件")
              : done.ok
                ? t("导入完成")
                : t("导入失败")}
          </h2>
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
            <span>{progress.statementsDone.toLocaleString()} {t("条语句")}</span>
            {progress.bytesTotal > 0 ? (
              <span>
                {formatBytes(progress.bytesDone)} / {formatBytes(progress.bytesTotal)}
              </span>
            ) : null}
            {progress.failed > 0 ? (
              <span className="dump-progress-error">
                {progress.failed.toLocaleString()} {t("条失败")}</span>
            ) : null}
          </div>

          <div className="dump-progress-status">
            {running ? (
              stopping ? (
                <span>{t("正在停止…（等待当前语句执行完）")}</span>
              ) : (
                <span>{t("正在执行第")}{" "}{progress.line.toLocaleString()} {t("行起的语句…")}</span>
              )
            ) : (
              <span className={done.ok ? "" : "dump-progress-error"}>
                {done.message}
              </span>
            )}
          </div>

          {/* 已用时间 / 预计剩余：只在真正执行时显示，取消后不再倒数。 */}
          {etaText ? <div className="dump-progress-eta">{etaText}</div> : null}

          {/* 勾了「遇到错误继续」时会有多条失败，列出前几条供排查。 */}
          {progress.failures.length > 0 ? (
            <ul className="script-failures">
              {progress.failures.slice(0, 5).map((failure, index) => (
                <li key={`${failure.line}-${index}`}>
                  <span className="script-failure-line">{t("第")}{" "}{failure.line} {t("行")}</span>
                  <span className="script-failure-message">{failure.message}</span>
                  <span className="script-failure-preview" title={failure.preview}>
                    {failure.preview}
                  </span>
                </li>
              ))}
              {progress.failures.length > 5 ? (
                <li className="script-failure-more">
                  {t("还有")}{" "}{progress.failures.length - 5} {t("条失败未显示")}</li>
              ) : null}
            </ul>
          ) : null}
        </div>

        <div className="modal-foot">
          <span className="spacer" />
          {running ? (
            <button
              className="btn danger"
              onClick={onCancel}
              disabled={stopping}
              title={t("在当前语句执行完后停止")}
            >
              {stopping ? t("正在停止…") : t("取消")}
            </button>
          ) : (
            <button className="btn primary" onClick={onClose}>
              {t("关闭")}</button>
          )}
        </div>
      </div>
    </div>
  );
}
