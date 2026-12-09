import { t } from "./i18n";
/**
 * 错误弹窗的排队与合并规则。
 *
 * 错误不一定由用户眼前的操作触发：断线后重连放弃、跑了很久的查询报错，
 * 都可能在弹窗开着的时候再来一条。只留一个位置的话，后来的会把用户还没
 * 看完的那条顶掉，所以排队——关一个，显示下一个。
 *
 * 连接类的错误还会成批出现：网络一断，每条打开的连接都会各报一次重连
 * 失败。同类的合并进同一个弹窗，免得用户对着几份几乎一样的报错挨个关。
 */

/** 一条连接打不开（`connect`）或断线后重连放弃（`reconnect`）。 */
type ConnErrorEntry = {
  kind: "connect" | "reconnect";
  /** 涉及的连接名；合并后有多条。 */
  names: string[];
  message: string;
};

export type ErrorEntry =
  | { kind: "operation"; title: string; message: string }
  | ConnErrorEntry;

function isConnError(entry: ErrorEntry): entry is ConnErrorEntry {
  return entry.kind !== "operation";
}

/** 连接失败的弹窗条目；后端没给出原因时也别让弹窗正文空着。 */
export function connectionErrorEntry(
  kind: ConnErrorEntry["kind"],
  name: string,
  message: string,
): ErrorEntry {
  return { kind, names: [name], message: message.trim() || t("未知错误") };
}

/**
 * 合并后的正文里每条连接各占一段。只有一条时连接名已经在标题上，
 * 正文直接是报错本身。
 */
function withName(entry: ConnErrorEntry): string {
  return entry.names.length === 1
    ? `「${entry.names[0]}」\n${entry.message}`
    : entry.message;
}

export function appendError(
  queue: ErrorEntry[],
  entry: ErrorEntry,
): ErrorEntry[] {
  if (!isConnError(entry)) return [...queue, entry];
  const { kind } = entry;
  // 并进队列里最后一条同类连接错误——它可能正是屏幕上开着的那个。
  let index = -1;
  queue.forEach((item, i) => {
    if (isConnError(item) && item.kind === kind) index = i;
  });
  if (index < 0) return [...queue, entry];
  return queue.map((item, i): ErrorEntry => {
    if (i !== index || !isConnError(item)) return item;
    return {
      kind,
      names: [...item.names, ...entry.names],
      message: `${withName(item)}\n\n${withName(entry)}`,
    };
  });
}

export function errorDialogTitle(entry: ErrorEntry): string {
  if (!isConnError(entry)) return entry.title;
  const [first] = entry.names;
  if (entry.names.length > 1) {
    return entry.kind === "connect"
      ? t("无法连接 {0} 个连接", { 0: entry.names.length })
      : t("{0} 个连接已断开，重连失败", { 0: entry.names.length });
  }
  return entry.kind === "connect"
    ? t("无法连接「{0}」", { 0: first })
    : t("「{0}」已断开，重连失败", { 0: first });
}
