import { useEffect, useRef, useState } from "react";
import {
  estimateRemaining,
  progressEtaLabel,
  recordSample,
  type EtaSample,
} from "./progressEta";

/**
 * 把「已用时间 + 预计剩余」接到进度弹窗上。
 *
 * 导出和导入的完成量不同（对象数 / 字节数），但估法一样，
 * 所以抽成一个 hook，调用方只管把当前的完成量和总量传进来。
 *
 * 每秒重算一次：后端只在进度推进时推事件，不重算的话
 * 剩余时间会停在最后一次事件那一刻，看着像卡死了。
 */
export function useProgressEta(
  /** 开始时刻（`Date.now()`）。 */
  startedAt: number,
  /** 当前完成量；总量未知时传 0。 */
  done: number,
  /** 总完成量；未知时传 0，此时不估。 */
  total: number,
  /** 是否还在进行。结束后不再采样也不再倒数。 */
  running: boolean,
): string | null {
  const samplesRef = useRef<EtaSample[]>([]);
  /** 每秒 +1 只为触发重算，值本身不用。 */
  const [, setTick] = useState(0);

  useEffect(() => {
    if (!running || total <= 0) return;
    recordSample(samplesRef.current, Date.now(), done);
  }, [running, done, total]);

  useEffect(() => {
    if (!running) return;
    const timer = window.setInterval(() => setTick((value) => value + 1), 1000);
    return () => window.clearInterval(timer);
  }, [running]);

  if (!running) return null;
  const now = Date.now();
  const remaining = total > 0 ? estimateRemaining(samplesRef.current, total, now) : null;
  return progressEtaLabel(Math.max(0, now - startedAt), remaining);
}