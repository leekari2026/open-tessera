/**
 * AI 助手的类型与纯函数。
 *
 * 与后端 `crates/tessera-service/src/ai.rs` 的 DTO 一一对应。
 *
 * 对话是分轮进行的：前端每轮把上一轮拿到的历史原样传回去，后端裁剪后发给模型。
 * 模型可以请求调用工具（列表 / 查看表结构 / 执行只读查询），过程通过
 * `ai://event` 事件回传，这里的纯函数负责把这些事件翻译成界面状态。
 */

import type { TableCatalog } from "./types";
import { t } from "./i18n";

/** 一条用户消息的意图，决定后端怎么拼这条消息。 */
export type AiTask = "generate" | "explain" | "optimize" | "fix";

/** AI 设置快照（不含明文 Key）。 */
export type AiSettings = {
  baseUrl: string;
  model: string;
  hasApiKey: boolean;
  /** Key 来自环境变量而不是配置文件。 */
  keyFromEnv: boolean;
  timeoutSecs: number;
  contextTokens: number;
  sendComments: boolean;
  sendTypes: boolean;
  sendForeignKeys: boolean;
  sendIndexes: boolean;
  /** AI 助手总开关。 */
  enabled: boolean;
  /** 追加到系统提示词末尾的自定义指令。 */
  extraInstructions: string;
  /** 已同意发送表结构的连接配置 id。 */
  schemaConfirmed: string[];
  profiles: {
    id: string;
    name: string;
    baseUrl: string;
    model: string;
    hasApiKey: boolean;
    timeoutSecs: number;
  }[];
  defaultProfileId: string;
  connectionProfiles: Record<string, string>;
  /** 配置文件位置，显示在设置页底部。 */
  path: string;
};

/** 告诉模型有哪些表：只有名字、类型和注释，列由模型用工具按需查。 */
export type AiTableInput = {
  name: string;
  kind: string;
  comment?: string | null;
};

/** 当前结果集的元数据；不发送单元格内容。 */
export type AiResultContext = {
  rows: number;
  columns: string[];
  truncated: boolean;
};

/** 模型请求的一次工具调用（后端 `ToolCall` 的镜像）。 */
export type AiToolCall = {
  id: string;
  type: "function";
  function: { name: string; arguments: string };
};

/**
 * 模型对话历史里的一条，与后端 `ChatMessage` 同构。
 * 前端只负责原样保存、原样传回，不解析其中的内容。
 */
export type AiHistoryEntry =
  | { role: "user"; content: string }
  | { role: "assistant"; content: string; toolCalls?: AiToolCall[] }
  | { role: "tool"; toolCallId: string; content: string };

/** 开始一轮对话的请求（后端 `AiChatInput` 的镜像）。 */
export type AiChatInput = {
  requestId: number;
  connId: string;
  namespace?: string | null;
  driver: string;
  task: AiTask;
  sql: string;
  message: string;
  history: AiHistoryEntry[];
  tables: AiTableInput[];
  /** 当前结果集的行列元数据；没有结果集时省略。 */
  result?: AiResultContext;
  /** 用户是否允许发送表结构。 */
  allowSchema: boolean;
  /** 用户选了「本对话内不再询问」：这次请求里的查询直接执行，不再弹确认。 */
  autoApprove: boolean;
};

/** 模型回复解析后的结果（后端 `ParsedReplyDto`）。 */
export type AiReply = {
  explanation: string;
  sql: string;
  allSql: string;
};

/** 后端在对话过程中推来的事件（后端 `AiEvent` 的镜像）。 */
export type AiEvent =
  | { kind: "delta"; requestId: number; text: string }
  | {
      kind: "toolCall";
      requestId: number;
      callId: string;
      name: string;
      arguments: string;
    }
  | {
      kind: "toolResult";
      requestId: number;
      callId: string;
      ok: boolean;
      summary: string;
    }
  | { kind: "confirm"; requestId: number; callId: string; sql: string }
  | { kind: "confirmResolved"; requestId: number; callId: string; approved: boolean }
  | {
      /** 请求异常中断，后端正在自动重试。 */
      kind: "retry";
      requestId: number;
      /** 即将开始的第几次尝试（1 基）。 */
      attempt: number;
      maxAttempts: number;
      delayMs: number;
      reason: string;
      /** 上一次尝试已经推送的文本长度（UTF-16 码元），界面据此撤回半截回答。 */
      discardChars: number;
    }
  | {
      kind: "done";
      requestId: number;
      reply: AiReply;
      history: AiHistoryEntry[];
      /** 服务端返回的 token 用量；不返回时没有这个字段。 */
      usage?: { promptTokens: number; completionTokens: number };
    }
  | { kind: "error"; requestId: number; message: string; cancelled: boolean };

/** 四种意图在面板上的文案。 */
export const AI_TASKS: {
  task: AiTask;
  label: string;
  /** 输入框的占位提示。 */
  placeholder: string;
  /** 发送按钮的文案。 */
  action: string;
}[] = [
  {
    task: "generate",
    label: t("生成"),
    placeholder: t("描述你要查什么，例如：统计最近 30 天每天的订单数和金额"),
    action: t("发送"),
  },
  {
    task: "explain",
    label: t("解释"),
    placeholder: t("可选：想重点了解哪部分？留空则整体解释"),
    action: t("解释 SQL"),
  },
  {
    task: "optimize",
    label: t("优化"),
    placeholder: t("可选：说明数据量或性能问题"),
    action: t("优化 SQL"),
  },
  {
    task: "fix",
    label: t("修复"),
    placeholder: t("报错信息会自动带上；这里可以补充说明"),
    action: t("修复 SQL"),
  },
];

/** 取意图对应的文案。 */
export function taskMeta(task: AiTask) {
  return AI_TASKS.find((item) => item.task === task) ?? AI_TASKS[0];
}

/**
 * 把结构目录转成告诉模型的表清单。
 *
 * `selected` 为空表示「全部带上」。选表只是为了让提示词小一点，
 * 模型仍然可以通过工具查看没选中的表。
 */
export function tablesForRequest(
  catalog: TableCatalog[],
  selected: Set<string>,
): AiTableInput[] {
  const source =
    selected.size > 0 ? catalog.filter((table) => selected.has(table.name)) : catalog;
  return source.map((table) => ({
    name: table.name,
    kind: table.kind,
    comment: table.comment ?? null,
  }));
}

/**
 * 判断这次请求是否缺少必要输入。
 *
 * 返回错误文案；`null` 表示可以发送。空 SQL 在解释/优化/修复下没有意义，
 * 提前拦住比让模型回一句「没有 SQL」更好。
 */
export function validateRequest(task: AiTask, sql: string, question: string): string | null {
  const hasSql = sql.trim().length > 0;
  if (task === "generate") {
    return question.trim() ? null : t("请描述要生成什么");
  }
  if (!hasSql) {
    return t("编辑器里没有 SQL");
  }
  if (task === "fix" && !question.trim()) {
    return t("没有可用的报错信息：请先执行一次以拿到错误，或手动填写");
  }
  return null;
}

/** 把回复里的 SQL 拼成可插入编辑器的文本：带说明注释，方便回看来源。 */
export function sqlForInsert(reply: AiReply, question: string): string {
  const head = question.trim();
  if (!head) return reply.allSql || reply.sql;
  // 说明里的换行会破坏注释行，压成一行。
  const comment = head.replace(/\s+/g, " ").slice(0, 200);
  return `-- AI: ${comment}\n${reply.allSql || reply.sql}`;
}

/** 工具在界面上的名字。 */
export function toolLabel(name: string): string {
  switch (name) {
    case "list_tables":
      return t("查看表清单");
    case "describe_table":
      return t("查看表结构");
    case "run_query":
      return t("执行查询");
    default:
      return name;
  }
}

/** 从工具参数（JSON 文本）里取一个字符串字段；缺失或不是字符串时返回 `null`。 */
function toolArgument(args: string, key: string): string | null {
  try {
    const parsed: unknown = JSON.parse(args);
    if (!parsed || typeof parsed !== "object") return null;
    const field = (parsed as Record<string, unknown>)[key];
    return typeof field === "string" ? field : null;
  } catch {
    return null;
  }
}

/** 工具调用的标题：执行查询显示 SQL 的第一行，查看表结构显示表名。 */
export function toolTitle(name: string, args: string): string {
  switch (name) {
    case "describe_table":
      return toolArgument(args, "table") ?? "";
    case "run_query":
      return (toolArgument(args, "sql") ?? "").trim().split("\n")[0].slice(0, 120);
    default:
      return "";
  }
}

/** 工具调用展开后显示的完整内容：查询的全文、表名，或模型给的原始参数。 */
export function toolDetail(name: string, args: string): string {
  switch (name) {
    case "describe_table":
      return toolArgument(args, "table") ?? "";
    case "run_query":
      return toolArgument(args, "sql") ?? "";
    default:
      return "";
  }
}

/** 工具调用分组的一句话摘要，例如「查询 3 次 · 查看表 4 张」。 */
export function toolGroupSummary(tools: { name: string }[]): string {
  const counts = new Map<string, number>();
  for (const tool of tools) {
    counts.set(tool.name, (counts.get(tool.name) ?? 0) + 1);
  }
  const parts: string[] = [];
  const queries = counts.get("run_query") ?? 0;
  if (queries > 0) parts.push(t("查询 {0} 次", { 0: queries }));
  const describes = counts.get("describe_table") ?? 0;
  if (describes > 0) parts.push(t("查看表 {0} 张", { 0: describes }));
  const lists = counts.get("list_tables") ?? 0;
  if (lists > 0) parts.push(t("列出表 {0} 次", { 0: lists }));
  let others = 0;
  for (const [name, count] of counts) {
    if (name !== "run_query" && name !== "describe_table" && name !== "list_tables") {
      others += count;
    }
  }
  if (others > 0) parts.push(t("其它 {0} 次", { 0: others }));
  return parts.length > 0 ? parts.join(" · ") : t("{0} 个步骤", { 0: tools.length });
}
