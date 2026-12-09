// 存储过程调试的状态。与 aiStore 一样是模块级 store：调试会话同一时间只有一个，
// 源码标签页、工具栏和状态栏都从这里读。
import { listen } from "./platform/event";
import { useSyncExternalStore } from "react";
import { api, type DebugStartInput, type DebugStarted } from "./api";
import type { ResultSet } from "./types";

export type DebugFrame = {
  /** 0 是最里层，也就是正在执行的那一帧。 */
  level: number;
  targetName: string;
  funcOid: number;
  /** 相对函数体正文的行号。 */
  line: number;
  args: string | null;
};

export type DebugVariable = {
  name: string;
  /** `argument` / `local variable` / `constant` …。 */
  varClass: string;
  line: number;
  isConst: boolean;
  isNotNull: boolean;
  typeName: string | null;
  /** 值的文本形式；NULL 为 null。 */
  value: string | null;
};

export type DebugStatus =
  | "idle"
  | "starting"
  | "running"
  | "stopped"
  | "finished";

export type DebugState = {
  status: DebugStatus;
  /** 正在调试的函数、连接和标签页；没有会话时为 null。 */
  oid: number | null;
  connId: string | null;
  tabId: number | null;
  frames: DebugFrame[];
  variables: DebugVariable[];
  /** 目标执行结束后的返回结果。 */
  result: ResultSet | null;
  error: string | null;
  aborted: boolean;
  /** 服务器拒绝的断点行（没有可执行语句），界面上显示成空心。 */
  rejected: number[];
};

export type DebugEvent =
  | { kind: "stopped"; frames: DebugFrame[]; variables: DebugVariable[] }
  | { kind: "breakpoint"; line: number; set: boolean }
  | {
      kind: "finished";
      result: ResultSet | null;
      error: string | null;
      aborted: boolean;
    }
  | { kind: "error"; message: string };

type Action =
  | { type: "begin"; oid: number; connId: string; tabId: number }
  | { type: "stepping" }
  | { type: "event"; event: DebugEvent }
  | { type: "started"; rejected: number[] }
  | { type: "startFailed"; message: string }
  | { type: "reset" };

export const IDLE_DEBUG: DebugState = {
  status: "idle",
  oid: null,
  connId: null,
  tabId: null,
  frames: [],
  variables: [],
  result: null,
  error: null,
  aborted: false,
  rejected: [],
};

/** 事件归约。导出给自检用。 */
export function reduceDebug(state: DebugState, action: Action): DebugState {
  switch (action.type) {
    case "begin":
      return {
        ...IDLE_DEBUG,
        status: "starting",
        oid: action.oid,
        connId: action.connId,
        tabId: action.tabId,
      };
    case "startFailed":
      return { ...IDLE_DEBUG, status: "idle", error: action.message };
    case "stepping":
      // 发出单步之后、下一次停下之前：目标正在执行，除了停止以外的按钮都先禁用。
      if (state.status !== "stopped") return state;
      return { ...state, status: "running" };
    case "started":
      // 目标可能已经执行完（没有碰到断点）：那时会话已结束，不再改状态。
      if (state.status !== "starting" && state.status !== "stopped") return state;
      return { ...state, rejected: action.rejected };
    case "reset":
      return IDLE_DEBUG;
    case "event": {
      const { event } = action;
      if (event.kind === "stopped") {
        return { ...state, status: "stopped", frames: event.frames, variables: event.variables, error: null };
      }
      if (event.kind === "breakpoint") {
        const rejected = event.set
          ? state.rejected.filter((line) => line !== event.line)
          : [...state.rejected.filter((line) => line !== event.line), event.line].sort((a, b) => a - b);
        return { ...state, rejected };
      }
      if (event.kind === "finished") {
        return {
          ...state,
          status: "finished",
          result: event.result,
          error: event.error,
          aborted: event.aborted,
        };
      }
      // 单步出错时会话已经关闭；只是改断点出错时会话还在，界面继续可用。
      // 用户主动停止后，后端在途的单步可能以「查询被取消」结束：会话已经
      // 按 aborted 收尾，不能再把取消错误盖上去。
      if (state.aborted) return state;
      if (state.status === "stopped") return { ...state, error: event.message };
      return { ...state, status: "finished", error: event.message };
    }
  }
}

let state: DebugState = IDLE_DEBUG;
const listeners = new Set<() => void>();

function dispatch(action: Action) {
  state = reduceDebug(state, action);
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function useDebugState(): DebugState {
  return useSyncExternalStore(subscribe, () => state, () => state);
}

/** 不订阅地读一次当前状态（用在卸载清理这类不方便订阅的地方）。 */
export function debugSnapshot(): DebugState {
  return state;
}

/** 每个函数记住自己的断点（函数体行号），关掉标签页再打开还在。 */
const breakpoints = new Map<number, Set<number>>();

export function breakpointsOf(oid: number): number[] {
  return [...(breakpoints.get(oid) ?? [])].sort((a, b) => a - b);
}

/** 增删一个断点；返回增删之后它是否还在。 */
export function toggleBreakpoint(oid: number, line: number, force?: boolean): boolean {
  const lines = breakpoints.get(oid) ?? new Set<number>();
  const present = force ?? !lines.has(line);
  if (present) lines.add(line);
  else lines.delete(line);
  breakpoints.set(oid, lines);
  return present;
}

let initialized = false;

/** 订阅后端的调试事件。返回取消订阅的函数。 */
export function initDebugEvents(): () => void {
  if (initialized) return () => undefined;
  initialized = true;
  const registered = listen<DebugEvent>("debug://event", (event) => {
    dispatch({ type: "event", event: event.payload });
  }).catch(() => null);
  return () => {
    void registered.then((unlisten) => unlisten?.());
    initialized = false;
  };
}

export type StartDebugInput = DebugStartInput & { tabId: number };

/** 开始调试。停在第一个断点处时 resolve；出错时 reject，并把会话状态复位。 */
export async function startDebug(input: StartDebugInput): Promise<DebugStarted> {
  const { tabId, ...request } = input;
  dispatch({ type: "begin", oid: input.oid, connId: input.connId, tabId });
  try {
    const started = await api.debugStart(request);
    dispatch({
      type: "started",
      rejected: started.breakpoints.filter((item) => !item.set).map((item) => item.line),
    });
    return started;
  } catch (reason) {
    dispatch({ type: "startFailed", message: String(reason) });
    throw reason;
  }
}

export const stepDebug = (step: "into" | "over" | "continue") =>
  api.debugStep(step);

/** 发出单步之前调用：在结果回来之前把界面切到「执行中」。 */
export function markStepping() {
  dispatch({ type: "stepping" });
}

export const stopDebug = () => api.debugStop();

/** 调试进行中在服务器上增删断点；本地的断点记录由调用方维护。 */
export const setServerBreakpoint = (line: number, enabled: boolean) =>
  api.debugBreakpoint(line, enabled);

/** 调试会话结束时清掉状态（状态栏、工具栏据此恢复）。 */
export function resetDebug() {
  dispatch({ type: "reset" });
}
