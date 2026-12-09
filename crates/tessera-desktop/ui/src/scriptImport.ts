import { t } from "./i18n";
/**
 * 「运行 SQL 文件」的前端状态逻辑，抽出来便于自检。
 *
 * 为什么不在前端读文件：把几百 MB 的 .sql 读成一个 JS 字符串，
 * 会在 webview 里同时驻留「文件字节 → UTF-16 字符串 → 编辑器文档」
 * 多份副本，实测直接把渲染进程撑到 Out of Memory。
 * 所以路径交给后端，前端只收进度事件。
 */

/** 一条失败语句的摘要，对应后端 `ScriptFailure`。 */
export type ScriptFailureInfo = {
  line: number;
  preview: string;
  message: string;
};

/** 导入进度快照。 */
export type ScriptProgressState = {
  /** 目标连接，用于只更新发起这次导入的弹窗。 */
  connId: string;
  /** 脚本文件路径，显示在标题栏。 */
  path: string;
  /** 连接 / 库名，说明导到哪。 */
  source: string;
  statementsDone: number;
  bytesDone: number;
  bytesTotal: number;
  /** 当前语句的起始行号。 */
  line: number;
  failed: number;
  /** 用户已点取消，正在等会话线程收尾。 */
  cancelling: boolean;
  /** 开始执行的时刻（`Date.now()`），用于算已用时间和预计剩余。 */
  startedAt: number;
  /** 失败明细（勾了「遇到错误继续」时会有多条）。 */
  failures: ScriptFailureInfo[];
};

/** 进度百分比（0~100）。总字节数未知时返回 0，避免除零。 */
export function scriptPercent(progress: ScriptProgressState): number {
  if (progress.bytesTotal <= 0) return 0;
  const ratio = progress.bytesDone / progress.bytesTotal;
  return Math.max(0, Math.min(100, Math.floor(ratio * 100)));
}

/**
 * 弹窗上实际显示的百分比。
 *
 * 跑完之后直接给 100%：字节进度按「已处理到哪」估，最后一条语句
 * 没有尾随分隔符时永远差一截，`floor` 之后就停在 99%。
 * 取消和失败不算跑完，继续显示真实进度——那时「没跑完」正是要传达的信息。
 */
export function displayedScriptPercent(
  progress: ScriptProgressState,
  done: { ok: boolean } | null,
): number {
  if (done && done.ok && !progress.cancelling) return 100;
  return scriptPercent(progress);
}

/** 把字节数渲染成人类可读的大小。 */
export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB"];
  let value = bytes;
  let index = 0;
  while (value >= 1024 && index < units.length - 1) {
    value /= 1024;
    index += 1;
  }
  const text = index === 0 || value >= 10 ? String(Math.round(value)) : value.toFixed(1);
  return `${text} ${units[index]}`;
}

/**
 * 结束文案。
 *
 * 取消和失败要分开：取消是用户主动的，不是错误；失败要带原因。
 */
export function scriptDoneMessage(
  outcome: {
    statements: number;
    affected: number;
    failed: number;
    elapsedMs: number;
    cancelled: boolean;
  },
  failureMessages: string[],
): { ok: boolean; message: string } {
  const seconds = Math.max(0, Math.round(outcome.elapsedMs / 1000));
  const elapsed = seconds >= 1 ? t("，用时 {0} 秒", { 0: seconds }) : "";
  const head = outcome.cancelled
    ? t("已取消，执行了 {0} 条语句", { 0: outcome.statements.toLocaleString() })
    : t("已执行 {0} 条语句", { 0: outcome.statements.toLocaleString() });
  const affected =
    outcome.affected > 0 ? t("，影响 {0} 行", { 0: outcome.affected.toLocaleString() }) : "";
  const failed =
    outcome.failed > 0 ? t("，{0} 条失败", { 0: outcome.failed.toLocaleString() }) : "";
  const detail =
    failureMessages.length > 0 ? t("\n首个错误：{0}", { 0: failureMessages[0] }) : "";
  return {
    // 用户取消不算失败；有语句失败但整体跑完，按「完成但有错误」提示。
    ok: outcome.cancelled || outcome.failed === 0,
    message: `${head}${affected}${failed}${elapsed}${detail}`,
  };
}

/** 文件大小 / 已执行条数的简短摘要（用于 toast）。 */
export function scriptSummary(progress: ScriptProgressState): string {
  const size = progress.bytesTotal > 0 ? formatBytes(progress.bytesTotal) : "";
  const parts = [t("{0} 条语句", { 0: progress.statementsDone.toLocaleString() })];
  if (size) parts.push(size);
  if (progress.failed > 0) parts.push(t("{0} 条失败", { 0: progress.failed }));
  return parts.join(" · ");
}