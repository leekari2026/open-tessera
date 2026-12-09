import { t } from "./i18n";
/**
 * 进度弹窗的「已用时间 / 预计剩余」。
 *
 * 导入和导出都能用：只要调用方在进度推进时喂一个**单调不减的完成量**
 * （导出是对象数，导入是已处理字节数），这里就按最近 30 秒的速率外推。
 * 取近期而不是全程平均，是因为「前几张表很小、后面有大表」时
 * 全程平均会把剩余时间估得离谱。
 *
 * 抽成纯函数是为了自检（`npm run check`）：估时算错只会表现为
 * 「数字很怪」，在界面上很难发现。
 */

/** 一次进度采样：时刻 + 完成量。 */
export type EtaSample = {
  /** 采样时刻（`Date.now()`）。 */
  at: number;
  /** 完成量，单位由调用方决定（对象数 / 字节数）。 */
  done: number;
};

/** 速率窗口：只看最近这么久的推进情况。 */
export const ETA_WINDOW_MS = 30_000;

/** 采样上限，防止一张大表导很久时数组无限长。 */
const MAX_SAMPLES = 240;

/**
 * 热身门槛：跨度至少这么久，速率才有意义。
 *
 * 取 0.8 秒是折中：太快（<0.5 秒）单次采样抖动就能把估算放大几倍，
 * 太慢（>1.5 秒）则几十秒就导完的库全程只显示「估算中」，等于没做。
 */
const WARMUP_MS = 800;

/**
 * 记一次采样。
 *
 * 完成量没变就不记——同一步内的空转只会把窗口撑大、把速率压低。
 */
export function recordSample(samples: EtaSample[], at: number, done: number): void {
  const last = samples[samples.length - 1];
  if (last && last.done === done) return;
  samples.push({ at, done });
  if (samples.length > MAX_SAMPLES) samples.splice(0, samples.length - MAX_SAMPLES);
}

/**
 * 取用来算速率的采样区间。
 *
 * 优先用最近 30 秒；但如果一张大表导了两分钟没有新采样，
 * 窗口里只剩一个点，这时退回用全部采样——宁可估得保守，
 * 也比「剩余时间」突然消失好。
 */
function rateWindow(samples: EtaSample[]): EtaSample[] {
  if (samples.length < 2) return samples;
  const last = samples[samples.length - 1];
  const cutoff = last.at - ETA_WINDOW_MS;
  let start = samples.length - 1;
  for (let index = samples.length - 2; index >= 0; index -= 1) {
    if (samples[index].at < cutoff) break;
    start = index;
  }
  return samples.length - start >= 2 ? samples.slice(start) : samples;
}

/**
 * 估剩余时间（毫秒），`now` 是当前时刻。
 *
 * - 还没热身（完成量不足 / 跨度太短）返回 `null`——宁可不显示，也别瞎猜；
 * - 已经完成返回 `0`；
 * - 从最后一个采样时刻外推，再减掉那之后已经过去的时间，
 *   这样调用方每秒重算一次，数字会自然倒数。
 */
export function estimateRemaining(
  samples: EtaSample[],
  total: number,
  now: number,
): number | null {
  if (!(total > 0) || samples.length === 0) return null;
  const last = samples[samples.length - 1];
  if (last.done >= total) return 0;
  const window = rateWindow(samples);
  if (window.length < 2) return null;
  const first = window[0];
  const span = last.at - first.at;
  const advanced = last.done - first.done;
  if (span < WARMUP_MS || !(advanced > 0)) return null;
  const perMs = advanced / span;
  const fromLastSample = (total - last.done) / perMs;
  return Math.max(0, fromLastSample - Math.max(0, now - last.at));
}

/** 时长文案：`45 秒` / `1 分 5 秒` / `1 小时 20 分`。 */
export function formatDuration(ms: number): string {
  const seconds = Math.max(1, Math.round(Math.max(0, ms) / 1000));
  if (seconds < 60) return t("{0} 秒", { 0: seconds });
  const minutes = Math.floor(seconds / 60);
  const rest = seconds % 60;
  if (minutes < 60) {
    return rest === 0 ? t("{0} 分", { 0: minutes }) : t("{0} 分 {1} 秒", { 0: minutes, 1: rest });
  }
  const hours = Math.floor(minutes / 60);
  const restMinutes = minutes % 60;
  return restMinutes === 0 ? t("{0} 小时", { 0: hours }) : t("{0} 小时 {1} 分", { 0: hours, 1: restMinutes });
}

/**
 * 进度行文案：「已用 12 秒 · 预计剩余 1 分 5 秒」。
 *
 * `remainingMs` 为 `null` 表示还在热身，退化成「估算中」。
 *
 * 归零但还没结束，说明剩下的对象比前面的平均值大得多（常见于
 * 最后一张表特别大的库）。这时不写「即将完成」——那句话配上
 * 一个二十分钟不动的进度条，比不给时间更像卡死。
 */
export function progressEtaLabel(elapsedMs: number, remainingMs: number | null): string {
  const elapsed = t("已用 {0}", { 0: formatDuration(elapsedMs) });
  if (remainingMs === null) return t("{0} · 剩余时间估算中…", { 0: elapsed });
  if (remainingMs <= 0) return t("{0} · 剩余对象较大，仍在处理…", { 0: elapsed });
  return t("{0} · 预计剩余 {1}", { 0: elapsed, 1: formatDuration(remainingMs) });
}