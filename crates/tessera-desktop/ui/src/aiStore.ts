/**
 * AI 助手的对话状态。
 *
 * 放在组件之外（模块级）：关掉面板再打开、切换标签页都不会丢对话。
 * 同一时刻全局只跑一轮请求，后端事件按 requestId 归位到对应的连接。
 * 状态变更全部走 `aiReducer`，可以在自检里直接测试。
 */

import { useSyncExternalStore } from "react";
import { listen } from "./platform/event";
import { api } from "./api";
import { t } from "./i18n";
import type {
  AiChatInput,
  AiEvent,
  AiHistoryEntry,
  AiReply,
  AiSettings,
  AiTableInput,
  AiTask,
} from "./ai";

export type AiToolStatus = "running" | "confirming" | "done" | "failed";

/** 助手的一条回复里的一次工具调用。 */
export type AiToolCard = {
  callId: string;
  name: string;
  arguments: string;
  status: AiToolStatus;
  /** 给人看的结果摘要，例如「12 行」「3 列」「已拒绝」。 */
  summary: string;
};

export type AiAssistantMessage = {
  id: number;
  role: "assistant";
  /** 流式收到的全部文本（含中间说明）。 */
  text: string;
  streaming: boolean;
  error: string | null;
  /** 这条回复是用户主动停止的（不显示「重试」）。 */
  cancelled: boolean;
  /** 后端正在自动重试：界面显示「连接中断，正在重试」。 */
  retrying: { attempt: number; maxAttempts: number; reason: string } | null;
  reply: AiReply | null;
  tools: AiToolCard[];
  usage?: { promptTokens: number; completionTokens: number };
};

export type AiUserMessage = {
  id: number;
  role: "user";
  text: string;
  task: AiTask;
};

export type AiUiMessage = AiUserMessage | AiAssistantMessage;

export type AiConversation = {
  messages: AiUiMessage[];
  /** 发给模型的对话历史，由后端裁剪后返回；前端原样保存、原样传回。 */
  history: AiHistoryEntry[];
  running: boolean;
  /** 正在等待用户确认的查询。 */
  confirm: { callId: string; sql: string } | null;
  /** 用户选了「本对话内不再询问」：后续的只读查询直接执行。 */
  autoApprove: boolean;
};

export type AiState = {
  settings: AiSettings | null;
  conversations: Record<string, AiConversation>;
  /** 正在进行的请求；同一时刻只有一轮。 */
  active: { requestId: number; connId: string } | null;
};

export type AiAction =
  | { type: "settings"; settings: AiSettings | null }
  | {
      type: "sent";
      connId: string;
      requestId: number;
      task: AiTask;
      text: string;
      autoApprove: boolean;
      /** 重新生成失败的那一轮：不再追加一条重复的用户消息。 */
      reuseUserMessage?: boolean;
    }
  | { type: "event"; event: AiEvent }
  | { type: "sendFailed"; connId: string; requestId: number; message: string }
  | { type: "reset"; connId: string }
  | { type: "setAutoApprove"; connId: string; value: boolean };

const EMPTY_CONVERSATION: AiConversation = {
  messages: [],
  history: [],
  running: false,
  confirm: null,
  autoApprove: false,
};

let nextMessageId = 1;

export function emptyConversation(): AiConversation {
  return EMPTY_CONVERSATION;
}

function updateConversation(
  state: AiState,
  connId: string,
  update: (conversation: AiConversation) => AiConversation,
): AiState {
  return {
    ...state,
    conversations: {
      ...state.conversations,
      [connId]: update(state.conversations[connId] ?? EMPTY_CONVERSATION),
    },
  };
}

function updateAssistant(
  conversation: AiConversation,
  update: (message: AiAssistantMessage) => AiAssistantMessage,
): AiConversation {
  const messages = [...conversation.messages];
  // 从后往前找最后一条助手消息。
  for (let i = messages.length - 1; i >= 0; i -= 1) {
    const message = messages[i];
    if (message.role === "assistant") {
      messages[i] = update(message);
      break;
    }
  }
  return { ...conversation, messages };
}

function updateTool(
  conversation: AiConversation,
  callId: string,
  update: (tool: AiToolCard) => AiToolCard,
): AiConversation {
  return updateAssistant(conversation, (message) => ({
    ...message,
    tools: message.tools.map((tool) => (tool.callId === callId ? update(tool) : tool)),
  }));
}

/**
 * 撤回文本末尾的 `chars` 个 UTF-16 码元。
 * 后端统计的是 `encode_utf16().count()`，和 JS 的 `string.length` 同一把尺子。
 */
export function discardTail(text: string, chars: number): string {
  if (!Number.isFinite(chars) || chars <= 0) return text;
  return text.slice(0, Math.max(0, text.length - Math.trunc(chars)));
}

/** 把一个后端事件应用到它所属的对话上。 */
export function applyAiEvent(conversation: AiConversation, event: AiEvent): AiConversation {
  switch (event.kind) {
    case "delta":
      return updateAssistant(conversation, (message) => ({
        ...message,
        text: message.text + event.text,
        // 第一段新内容说明重试成功了。
        retrying: null,
      }));
    case "toolCall":
      return updateAssistant(conversation, (message) => ({
        ...message,
        tools: [
          ...message.tools,
          {
            callId: event.callId,
            name: event.name,
            arguments: event.arguments,
            status: "running",
            summary: "",
          },
        ],
      }));
    case "toolResult":
      return updateTool(conversation, event.callId, (tool) => ({
        ...tool,
        status: event.ok ? "done" : "failed",
        summary: event.summary,
      }));
    case "confirm": {
      const asked = updateTool(conversation, event.callId, (tool) => ({
        ...tool,
        status: "confirming",
      }));
      return { ...asked, confirm: { callId: event.callId, sql: event.sql } };
    }
    case "confirmResolved": {
      const resolved = updateTool(conversation, event.callId, (tool) => ({
        ...tool,
        status: event.approved ? "running" : "failed",
        summary: event.approved ? tool.summary : t("已拒绝"),
      }));
      return {
        ...resolved,
        confirm: conversation.confirm?.callId === event.callId ? null : conversation.confirm,
      };
    }
    case "retry":
      return updateAssistant(conversation, (message) => ({
        ...message,
        // 半截回答撤回，等重试后的内容；否则界面上会有两份开头。
        text: discardTail(message.text, event.discardChars),
        retrying: {
          attempt: event.attempt,
          maxAttempts: event.maxAttempts,
          reason: event.reason,
        },
      }));
    case "done":
      return {
        ...updateAssistant(conversation, (message) => ({
          ...message,
          streaming: false,
          error: null,
          cancelled: false,
          retrying: null,
          reply: event.reply,
          usage: event.usage,
        })),
        history: event.history,
        running: false,
        confirm: null,
      };
    case "error":
      return {
        ...updateAssistant(conversation, (message) => ({
          ...message,
          streaming: false,
          retrying: null,
          error: event.cancelled ? t("已取消") : event.message,
          cancelled: event.cancelled,
          // 还没结束的工具调用随请求一起停止。
          tools: message.tools.map((tool) =>
            tool.status === "running" || tool.status === "confirming"
              ? { ...tool, status: "failed", summary: t("已停止") }
              : tool,
          ),
        })),
        running: false,
        confirm: null,
      };
  }
}

export function aiReducer(state: AiState, action: AiAction): AiState {
  switch (action.type) {
    case "settings":
      if (state.settings === action.settings) return state;
      return { ...state, settings: action.settings };
    case "sent":
      return {
        ...updateConversation(state, action.connId, (conversation) => {
          const messages = [...conversation.messages];
          if (action.reuseUserMessage) {
            // 重新生成：上一条失败的助手回复由新的占位替换，用户消息保留。
            if (messages[messages.length - 1]?.role === "assistant") messages.pop();
          } else {
            messages.push({
              id: nextMessageId++,
              role: "user",
              text: action.text,
              task: action.task,
            });
          }
          messages.push({
            id: nextMessageId++,
            role: "assistant",
            text: "",
            streaming: true,
            error: null,
            cancelled: false,
            retrying: null,
            reply: null,
            tools: [],
          });
          return {
            ...conversation,
            messages,
            running: true,
            confirm: null,
            autoApprove: action.autoApprove,
          };
        }),
        active: { requestId: action.requestId, connId: action.connId },
      };
    case "event": {
      const active = state.active;
      if (!active || active.requestId !== action.event.requestId) return state;
      const finished =
        action.event.kind === "done" || action.event.kind === "error";
      return {
        ...updateConversation(state, active.connId, (conversation) =>
          applyAiEvent(conversation, action.event),
        ),
        active: finished ? null : active,
      };
    }
    case "sendFailed":
      if (state.active?.requestId !== action.requestId) return state;
      return {
        ...updateConversation(state, action.connId, (conversation) => ({
          ...updateAssistant(conversation, (message) => ({
            ...message,
            streaming: false,
            retrying: null,
            cancelled: false,
            error: action.message,
          })),
          running: false,
          confirm: null,
        })),
        active: null,
      };
    case "reset":
      if (state.conversations[action.connId]?.running) return state;
      return { ...state, conversations: { ...state.conversations, [action.connId]: EMPTY_CONVERSATION } };
    case "setAutoApprove":
      return updateConversation(state, action.connId, (conversation) => ({
        ...conversation,
        autoApprove: action.value,
      }));
  }
}

// ---- 模块级存储 ----

/**
 * 对话持久化：只保存消息、发给模型的历史和「本对话不再询问」标记。
 * 进行中的请求、确认状态不落盘；重启后恢复到「空闲」。
 */
const AI_STORAGE_KEY = "tessera.aiConversations.v1";
/** 每条连接最多保留的消息数；更早的对话仍可通过「新对话」丢弃。 */
const MAX_PERSISTED_MESSAGES = 80;

type PersistedConversation = {
  messages: AiUiMessage[];
  history: AiHistoryEntry[];
  autoApprove: boolean;
};

function loadPersistedConversations(): Record<string, AiConversation> {
  if (typeof localStorage === "undefined") return {};
  try {
    const raw = localStorage.getItem(AI_STORAGE_KEY);
    if (!raw) return {};
    const parsed = JSON.parse(raw) as Record<string, PersistedConversation>;
    const result: Record<string, AiConversation> = {};
    for (const [connId, stored] of Object.entries(parsed)) {
      if (!stored || !Array.isArray(stored.messages)) continue;
      const messages = stored.messages
        .filter(
          (message) =>
            message &&
            (message.role === "user" || message.role === "assistant"),
        )
        .slice(-MAX_PERSISTED_MESSAGES)
        .map((message) => {
          if (message.role === "user") return message;
          // 上次退出时可能还在生成：恢复成已完成/已中断的样子。
          return {
            ...message,
            streaming: false,
            // 旧版本存档没有这两个字段。
            cancelled: Boolean(message.cancelled),
            retrying: null,
            tools: Array.isArray(message.tools) ? message.tools : [],
          };
        });
      result[connId] = {
        messages,
        history: Array.isArray(stored.history) ? stored.history : [],
        running: false,
        confirm: null,
        autoApprove: Boolean(stored.autoApprove),
      };
      for (const message of messages) {
        if (message.id >= nextMessageId) nextMessageId = message.id + 1;
      }
    }
    return result;
  } catch {
    // 存档损坏或浏览器禁用了 localStorage：按空对话启动。
    return {};
  }
}

let persistTimer: ReturnType<typeof setTimeout> | null = null;

function persistConversations() {
  if (typeof localStorage === "undefined") return;
  try {
    const data: Record<string, PersistedConversation> = {};
    for (const [connId, conversation] of Object.entries(state.conversations)) {
      if (conversation.messages.length === 0) continue;
      data[connId] = {
        messages: conversation.messages.slice(-MAX_PERSISTED_MESSAGES),
        history: conversation.history,
        autoApprove: conversation.autoApprove,
      };
    }
    localStorage.setItem(AI_STORAGE_KEY, JSON.stringify(data));
  } catch {
    // 配额不足或隐私模式：对话照常可用，只是不跨重启保存。
  }
}

function schedulePersist() {
  if (typeof localStorage === "undefined") return;
  if (persistTimer !== null) clearTimeout(persistTimer);
  persistTimer = setTimeout(() => {
    persistTimer = null;
    persistConversations();
  }, 300);
}

let state: AiState = {
  settings: null,
  conversations: loadPersistedConversations(),
  active: null,
};
const listeners = new Set<() => void>();

function emitChange() {
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

function dispatch(action: AiAction) {
  state = aiReducer(state, action);
  emitChange();
  // 设置不是对话内容，不触发写盘；其余动作（含流式增量）防抖后保存。
  if (action.type !== "settings") schedulePersist();
}

export function aiState(): AiState {
  return state;
}

/** 整个 AI 状态；组件里优先用下面的选择器，避免无关更新触发重渲染。 */
export function useAiState(): AiState {
  return useSyncExternalStore(subscribe, aiState);
}

export function useAiSettings(): AiSettings | null {
  return useSyncExternalStore(subscribe, () => state.settings);
}

/** 某条连接的对话；没有对话时返回一个稳定的空对象。 */
export function useAiConversation(connId: string): AiConversation {
  return useSyncExternalStore(subscribe, () => state.conversations[connId] ?? EMPTY_CONVERSATION);
}

// 快照必须返回同一个对象，直到内容真的变化：`useSyncExternalStore` 每次渲染都会调用它，
// 每次新建对象会让 React 认为状态一直在变，陷入无限重渲染。
let confirmCache: { connId: string; sql: string; callId: string } | null = null;

function confirmSnapshot(): { connId: string; sql: string } | null {
  const active = state.active;
  const confirm = active ? state.conversations[active.connId]?.confirm : null;
  if (!active || !confirm) return null;
  if (
    confirmCache &&
    confirmCache.callId === confirm.callId &&
    confirmCache.sql === confirm.sql &&
    confirmCache.connId === active.connId
  ) {
    return confirmCache;
  }
  confirmCache = { connId: active.connId, sql: confirm.sql, callId: confirm.callId };
  return confirmCache;
}

/** 当前等待确认的查询（全局只有一轮请求，所以最多一个）。 */
export function useAiConfirm(): { connId: string; sql: string } | null {
  return useSyncExternalStore(subscribe, confirmSnapshot);
}

export function loadAiSettings(): void {
  void api
    .aiSettings()
    .then((settings) => dispatch({ type: "settings", settings }))
    .catch(() => dispatch({ type: "settings", settings: null }));
}

let initialized = false;

/** 订阅后端的对话事件并加载设置；整个应用只需要调用一次。 */
export function initAiEvents(): () => void {
  if (initialized) return () => undefined;
  initialized = true;
  loadAiSettings();
  const registered = listen<AiEvent>("ai://event", (event) => {
    dispatch({ type: "event", event: event.payload });
  }).catch(() => null);
  return () => {
    void registered.then((unlisten) => unlisten?.());
    initialized = false;
  };
}

export type SendAiMessageInput = Omit<
  AiChatInput,
  "requestId" | "history" | "autoApprove"
> & {
  tables: AiTableInput[];
  /** 重新生成失败的那一轮：不追加新的用户消息。 */
  reuseUserMessage?: boolean;
};

/** 发送一条消息并开始一轮对话。失败时把原因写进助手气泡。 */
export async function sendAiMessage(input: SendAiMessageInput): Promise<void> {
  const { reuseUserMessage, ...chat } = input;
  const conversation = state.conversations[input.connId] ?? EMPTY_CONVERSATION;
  const requestId = Date.now();
  dispatch({
    type: "sent",
    connId: input.connId,
    requestId,
    task: input.task,
    text: input.message,
    autoApprove: conversation.autoApprove,
    reuseUserMessage,
  });
  try {
    await api.aiChat({
      requestId,
      ...chat,
      history: conversation.history,
      autoApprove: conversation.autoApprove,
    });
  } catch (error) {
    dispatch({
      type: "sendFailed",
      connId: input.connId,
      requestId,
      message: String(error),
    });
  }
}

/** 答复「执行查询」的确认；界面随后靠 `confirmResolved` 事件更新。 */
export async function answerAiConfirm(approve: boolean, autoApprove: boolean): Promise<void> {
  const active = state.active;
  const confirm = active ? state.conversations[active.connId]?.confirm : null;
  if (!active || !confirm) return;
  if (autoApprove) {
    dispatch({ type: "setAutoApprove", connId: active.connId, value: true });
  }
  await api.aiConfirm(active.requestId, confirm.callId, approve, autoApprove);
}

/** 「新对话」：清空某条连接的对话。请求进行中不会清空。 */
export function resetConversation(connId: string): void {
  dispatch({ type: "reset", connId });
}

/** 停止当前这一轮。后端会拒绝等待中的确认并结束请求。 */
export async function cancelAi(): Promise<void> {
  await api.aiCancel();
}
