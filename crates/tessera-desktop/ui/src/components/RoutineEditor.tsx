import { useEffect, useMemo, useRef, useState } from "react";
import { EditorState, RangeSet, StateEffect, StateField } from "@codemirror/state";
import {
  Decoration,
  EditorView,
  GutterMarker,
  gutter,
  lineNumbers,
  type DecorationSet,
} from "@codemirror/view";
import { PostgreSQL, sql } from "@codemirror/lang-sql";
import { syntaxHighlighting } from "@codemirror/language";
import { api } from "../api";
import { capabilitiesOf, type Conn, type Driver, type RoutineSource, type Tab } from "../types";
import { buildRoutineCall, isStatementLine } from "../routines";
import {
  breakpointsOf,
  debugSnapshot,
  markStepping,
  resetDebug,
  setServerBreakpoint,
  startDebug,
  stepDebug,
  stopDebug,
  toggleBreakpoint,
  useDebugState,
  type DebugState,
} from "../debugStore";
import { Icon } from "./Icon";
import { editorTheme, sqlHighlight } from "./SqlEditor";
import { DebugParamsDialog } from "./DebugParamsDialog";
import { t } from "../i18n";

type Props = {
  conn: Conn;
  tab: Tab;
  drivers: Driver[];
  onToast: (message: string) => void;
};

/** 函数 / 存储过程的源码标签页：只读的函数体、断点、调试工具栏和变量 / 调用栈。 */
export function RoutineEditor({ conn, tab, drivers, onToast }: Props) {
  const routine = tab.routine;
  const namespace = tab.namespace ?? null;
  const debug = useDebugState();
  const [source, setSource] = useState<RoutineSource | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [paramsOpen, setParamsOpen] = useState(false);
  const [reloadKey, setReloadKey] = useState(0);
  const [points, setPoints] = useState<number[]>(() => breakpointsOf(routine?.oid ?? 0));
  // 标签页关掉时如果还在这上面调试，先停掉。
  useEffect(
    () => () => {
      const current = debugSnapshot();
      if (current.tabId === tab.id && current.status !== "finished" && current.status !== "idle") {
        void stopDebug();
      }
    },
    [tab.id],
  );

  useEffect(() => {
    if (!routine) return;
    let cancelled = false;
    setError(null);
    api
      .routineSource(conn.id, namespace, routine.key)
      .then(
        (result) => {
          if (!cancelled) setSource(result);
        },
        (reason) => {
          if (!cancelled) setError(String(reason));
        },
      );
    return () => {
      cancelled = true;
    };
  }, [conn.id, namespace, routine, reloadKey]);

  // 这次标签页上的调试会话；别的标签页在调试时为 null。
  const own = debug.tabId === tab.id ? debug : null;
  const active =
    own !== null &&
    (own.status === "starting" || own.status === "running" || own.status === "stopped");
  const currentLine = own?.status === "stopped" ? (own.frames[0]?.line ?? null) : null;
  const debuggable =
    Boolean(routine?.debuggable) &&
    capabilitiesOf(drivers, conn.driver).debugRoutines;
  const argumentCount = routine?.arguments.trim() ? routine.arguments : "";

  if (!routine) return <div className="routine-error">{t("这个标签页没有关联的函数。")}</div>;
  // 上面的判断之后 routine 一定有值；下面的回调要靠这个别名拿到收窄后的类型。
  const target = routine;

  function toggle(line: number) {
    const present = toggleBreakpoint(target.oid, line);
    setPoints(breakpointsOf(target.oid));
    if (active && own) {
      // 调试进行中：直接改服务器上的断点，结果通过事件回来。
      void setServerBreakpoint(line, present).then((sent) => {
        if (!sent) onToast(t("调试会话已经结束，断点会在下次调试时生效"));
      });
    } else if (source && !isStatementLine(source.body, line)) {
      onToast(t("这一行不是可执行的语句，调试时服务器可能不接受这个断点"));
    }
  }

  function start(call: string) {
    setParamsOpen(false);
    void startDebug({
      connId: conn.id,
      namespace,
      oid: target.oid,
      call,
      breakpoints: breakpointsOf(target.oid),
      tabId: tab.id,
    }).then(
      (started) => {
        if (!started.stopped) onToast(t("调用没有碰到断点就执行完了"));
      },
      (reason) => onToast(String(reason)),
    );
  }

  function step(kind: "into" | "over" | "continue") {
    markStepping();
    void stepDebug(kind);
  }

  const statusText =
    own?.status === "starting"
      ? t("正在启动调试…")
      : own?.status === "running"
        ? t("目标执行中…")
        : own?.status === "stopped"
          ? t("停在 {0} 第 {1} 行", { 0: routine.name, 1: currentLine ?? "?" })
          : own?.status === "finished"
            ? own.aborted
              ? t("调试已停止")
              : own.error
                ? t("执行出错：{0}", { 0: own.error })
                : t("执行完毕")
            : null;

  return (
    <div className="routine-host">
      <div className="routine-toolbar">
        <span className={`routine-kind ${routine.kind}`}>
          {routine.kind === "procedure" ? t("存储过程") : t("函数")}
        </span>
        <span className="routine-signature">
          {routine.name}({routine.arguments})
          <span className="routine-language">{routine.language}</span>
        </span>
        <span className="spacer" />
        {debuggable && !active ? (
          <button
            className="btn"
            onClick={() => {
              if (own?.status === "finished") resetDebug();
              if (argumentCount) setParamsOpen(true);
              else start(buildRoutineCall(routine, namespace, conn.driver, []));
            }}
            title={t("执行这次调用，在断点处停下来")}
          >
            <Icon name="play" size={12} />
            {t("调试")}</button>
        ) : null}
        {active ? (
          <>
            <button
              className="btn"
              disabled={own?.status !== "stopped"}
              onClick={() => step("into")}
              title={t("步入：进入这一行调用的函数")}
            >
              <Icon name="stepInto" size={14} />
              {t("步入")}</button>
            <button
              className="btn"
              disabled={own?.status !== "stopped"}
              onClick={() => step("over")}
              title={t("步过：执行完这一行，停在下一行")}
            >
              <Icon name="stepOver" size={14} />
              {t("步过")}</button>
            <button
              className="btn"
              disabled={own?.status !== "stopped"}
              onClick={() => step("continue")}
              title={t("继续：执行到下一个断点")}
            >
              <Icon name="play" size={12} />
              {t("继续")}</button>
            <button className="btn danger" onClick={() => void stopDebug()} title={t("停止调试")}>
              <Icon name="stop" size={12} />
              {t("停止")}</button>
          </>
        ) : null}
        <button
          className="btn"
          onClick={() => {
            if (!source) return;
            void navigator.clipboard.writeText(source.ddl);
            onToast(t("已复制函数定义"));
          }}
          disabled={!source}
        >
          {t("复制定义")}</button>
        <button
          className="icon-btn"
          onClick={() => setReloadKey((key) => key + 1)}
          title={t("重新读取源码")}
        >
          <Icon name="refresh" size={14} />
        </button>
      </div>
      {statusText ? <div className={`routine-status ${own?.status ?? ""}`}>{statusText}</div> : null}
      <div className="routine-body">
        <div className="routine-code">
          {error ? (
            <div className="routine-error">{error}</div>
          ) : source ? (
            <RoutineCode
              code={source.body}
              points={points}
              rejected={active ? (own?.rejected ?? []) : []}
              currentLine={currentLine}
              onToggle={toggle}
            />
          ) : (
            <div className="routine-error">{t("正在读取源码…")}</div>
          )}
        </div>
        {own && own.status !== "idle" ? (
          <DebugPanel
            state={own}
            onClose={() => resetDebug()}
          />
        ) : null}
      </div>
      {paramsOpen && routine ? (
        <DebugParamsDialog
          routine={routine}
          namespace={namespace}
          driver={conn.driver}
          onCancel={() => setParamsOpen(false)}
          onStart={start}
        />
      ) : null}
    </div>
  );
}

// ---- 只读的源码视图：行号栏里点一下切换断点 ----

type Marks = {
  markers: RangeSet<BreakpointMarker>;
  lines: DecorationSet;
};

/** 重新摆放断点和当前行：`lines` 是断点所在行，`rejected` 是服务器没接受的断点。 */
const setMarks = StateEffect.define<{
  lines: number[];
  rejected: number[];
  current: number | null;
}>();

class BreakpointMarker extends GutterMarker {
  constructor(readonly rejected: boolean) {
    super();
  }
  toDOM() {
    const dot = document.createElement("span");
    dot.className = this.rejected ? "cm-breakpoint rejected" : "cm-breakpoint";
    dot.title = this.rejected
      ? t("服务器没有接受这个断点：这一行没有可执行的语句")
      : t("断点（点击取消）");
    return dot;
  }
}

const markField = StateField.define<Marks>({
  create: () => ({ markers: RangeSet.empty, lines: Decoration.none }),
  update(value, transaction) {
    for (const effect of transaction.effects) {
      if (!effect.is(setMarks)) continue;
      const doc = transaction.state.doc;
      const lineCount = doc.lines;
      const inRange = (line: number) => line >= 1 && line <= lineCount;
      const { lines, rejected, current } = effect.value;
      return {
        markers: RangeSet.of(
          lines
            .filter(inRange)
            .map((line) =>
              new BreakpointMarker(rejected.includes(line)).range(doc.line(line).from),
            ),
          true,
        ),
        lines: Decoration.set(
          [
            ...lines
              .filter(inRange)
              .map((line) =>
                Decoration.line({ class: "cm-breakpoint-line" }).range(doc.line(line).from),
              ),
            ...(current && inRange(current)
              ? [Decoration.line({ class: "cm-debug-line" }).range(doc.line(current).from)]
              : []),
          ],
          true,
        ),
      };
    }
    return value;
  },
  provide: (field) => [
    EditorView.decorations.from(field, (marks) => marks.lines),
    gutter({
      class: "cm-breakpoint-gutter",
      markers: (view) => view.state.field(field).markers,
      domEventHandlers: {
        mousedown(view, line) {
          gutterClick.current(view.state.doc.lineAt(line.from).number);
          return true;
        },
      },
    }),
  ],
});

/** 行号栏的点击回调。CodeMirror 的扩展在创建时固定，回调放在 ref 里。 */
const gutterClick = { current: (_line: number) => {} };

type CodeProps = {
  code: string;
  points: number[];
  rejected: number[];
  currentLine: number | null;
  onToggle: (line: number) => void;
};

function RoutineCode({ code, points, rejected, currentLine, onToggle }: CodeProps) {
  const host = useRef<HTMLDivElement>(null);
  const view = useRef<EditorView | null>(null);

  useEffect(() => {
    if (!host.current) return;
    gutterClick.current = onToggle;
    const dark = document.documentElement.dataset.theme === "dark";
    const instance = new EditorView({
      parent: host.current,
      state: EditorState.create({
        doc: code,
        extensions: [
          lineNumbers(),
          markField,
          syntaxHighlighting(sqlHighlight),
          sql({ dialect: PostgreSQL }),
          editorTheme(dark),
          EditorState.readOnly.of(true),
          EditorView.contentAttributes.of({ "aria-label": t("函数源码") }),
        ],
      }),
    });
    view.current = instance;
    return () => {
      instance.destroy();
      view.current = null;
    };
    // 源码只读取一次；之后的刷新走下面的 dispatch。
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    gutterClick.current = onToggle;
  }, [onToggle]);

  useEffect(() => {
    view.current?.dispatch({
      effects: setMarks.of({ lines: points, rejected, current: currentLine }),
    });
  }, [points, rejected, currentLine, code]);

  return <div className="routine-cm" ref={host} />;
}

// ---- 变量与调用栈 ----

type PanelProps = {
  state: DebugState;
  onClose: () => void;
};

function DebugPanel({ state, onClose }: PanelProps) {
  const frame = state.frames[0];
  const variableCount = useMemo(() => state.variables.length, [state.variables]);
  return (
    <div className="debug-panel">
      <div className="debug-panel-head">
        <span>{t("变量")}{" "}{variableCount ? `(${variableCount})` : ""}</span>
        <span className="spacer" />
        {frame ? (
          <span className="debug-panel-frame">
            {frame.targetName}
            {frame.args ? ` · ${frame.args}` : ""}
          </span>
        ) : null}
        {state.status === "finished" ? (
          <button className="icon-btn" onClick={onClose} title={t("关闭调试结果")}>
            <Icon name="close" size={12} />
          </button>
        ) : null}
      </div>
      {state.status === "finished" ? (
        state.result && state.result.rows.length ? (
          <div className="debug-result">
            <table>
              <thead>
                <tr>
                  {state.result.columns.map((column) => (
                    <th key={column.name}>{column.name}</th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {state.result.rows.map((row, index) => (
                  <tr key={index}>
                    {row.map((cell, position) => (
                      <td key={position}>{cell === null ? "NULL" : String(cell)}</td>
                    ))}
                  </tr>
                ))}
              </tbody>
            </table>
            {state.result.truncated ? <div className="debug-result-note">{t("结果已截断")}</div> : null}
          </div>
        ) : (
          <div className="debug-result-note">
            {state.aborted
              ? t("目标已被中止，没有返回结果。")
              : state.error
                ? ""
                : t("调用结束，没有返回结果集。")}
          </div>
        )
      ) : (
        <>
          <table className="debug-vars">
            <thead>
              <tr>
                <th>{t("名称")}</th>
                <th>{t("类型")}</th>
                <th>{t("值")}</th>
              </tr>
            </thead>
            <tbody>
              {state.variables.map((variable) => (
                <tr key={`${variable.varClass}-${variable.name}`}>
                  <td>
                    {variable.name}
                    <span className="debug-var-class">{variable.varClass}</span>
                  </td>
                  <td>{variable.typeName ?? variable.varClass}</td>
                  <td className={variable.value === null ? "debug-null" : undefined}>
                    {variable.value ?? "NULL"}
                  </td>
                </tr>
              ))}
              {variableCount === 0 && state.status === "stopped" ? (
                <tr>
                  <td colSpan={3} className="debug-result-note">
                    {t("这一帧没有变量")}</td>
                </tr>
              ) : null}
            </tbody>
          </table>
          <div className="debug-panel-head">
            <span>{t("调用栈 (")}{state.frames.length})</span>
          </div>
          <ol className="debug-stack">
            {state.frames.map((item) => (
              <li key={item.level} className={item.level === 0 ? "current" : undefined}>
                <span className="debug-stack-name">{item.targetName}</span>
                <span className="debug-stack-line">{t("第")}{" "}{item.line} {t("行")}</span>
              </li>
            ))}
          </ol>
        </>
      )}
    </div>
  );
}
