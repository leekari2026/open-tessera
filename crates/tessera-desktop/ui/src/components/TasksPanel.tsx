import { useCallback, useEffect, useState } from "react";
import { invoke } from "../platform/core";
import type { Conn, TransferSpec } from "../types";
import { transferSummary } from "../transferPlan";
import { t } from "../i18n";

/** 计划任务的动作。与后端 `TaskAction` 对齐（tagged by `kind`）。 */
export type TaskAction =
  | { kind: "backup"; directory: string; prefix: string }
  | { kind: "query"; sql: string; logResult: boolean }
  | { kind: "transfer"; spec: TransferSpec };

export type ScheduledTask = {
  id: string;
  name: string;
  connId: string;
  namespace: string | null;
  schedule: string;
  action: TaskAction;
  enabled: boolean;
  lastRun: number | null;
  lastResult: string | null;
  runs?: TaskRun[];
};

export type TaskRun = {
  at: number;
  durationMs: number;
  ok: boolean;
  output: string;
};

type Props = {
  conns: Conn[];
  onClose: () => void;
};

/**
 * 计划任务面板。
 *
 * 只做本地调度：应用开着才会触发，关掉就停。这与 Navicat 的「自动运行」
 * 行为一致，也避免为了定时任务装一个常驻服务。
 */
export function TasksPanel({ conns, onClose }: Props) {
  const [tasks, setTasks] = useState<ScheduledTask[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [editing, setEditing] = useState<ScheduledTask | null>(null);

  const reload = useCallback(async () => {
    try {
      setTasks(await invoke<ScheduledTask[]>("list_tasks"));
      setError(null);
    } catch (cause) {
      setError(String(cause));
    }
  }, []);

  useEffect(() => {
    void reload();
  }, [reload]);

  const save = async (task: ScheduledTask) => {
    try {
      await invoke("save_task", { task });
      await reload();
      setEditing(null);
      setError(null);
    } catch (cause) {
      setError(String(cause));
    }
  };

  const remove = async (id: string) => {
    try {
      await invoke("delete_task", { id });
      await reload();
    } catch (cause) {
      setError(String(cause));
    }
  };

  return (
    <div className="side-panel">
      <div className="side-panel-head">
        <strong>{t("计划任务")}</strong>
        <div className="side-panel-actions">
          <button
            className="btn btn-small"
            onClick={() => {
              const first = conns.find((conn) => conn.status === "connected");
              setEditing({
                id: "",
                name: t("每日备份"),
                connId: first?.id ?? "",
                namespace: null,
                schedule: "0 2 * * *",
                action: { kind: "backup", directory: "", prefix: "backup" },
                enabled: true,
                lastRun: null,
                lastResult: null,
              });
            }}
          >
            {t("＋ 新建")}</button>
          <button className="btn btn-small" onClick={onClose}>
            {t("关闭")}</button>
        </div>
      </div>

      {error ? <div className="side-panel-error">{error}</div> : null}

      {editing ? (
        <TaskEditor
          task={editing}
          conns={conns}
          onChange={setEditing}
          onSave={() => void save(editing)}
          onCancel={() => setEditing(null)}
        />
      ) : null}

      <div className="side-panel-list">
        {tasks.length === 0 ? (
          <div className="side-panel-empty">{t("还没有计划任务")}</div>
        ) : (
          tasks.map((task) => (
            <div key={task.id} className="task-item">
              <div className="task-head">
                <span className="task-name">{task.name}</span>
                <span className={`user-tag${task.enabled ? " super" : ""}`}>
                  {task.enabled ? t("启用") : t("停用")}
                </span>
              </div>
              <div className="task-schedule">
                {task.schedule}
                {task.action.kind === "backup"
                  ? t(" · 备份")
                  : task.action.kind === "transfer"
                    ? t(" · 导出表")
                    : t(" · 执行 SQL")}
              </div>
              {task.lastRun ? (
                <div className="task-last">
                  {t("上次：")}{new Date(task.lastRun).toLocaleString()}
                  {task.lastResult ? ` · ${task.lastResult}` : ""}
                </div>
              ) : null}
              {task.runs && task.runs.length > 0 ? (
                <details className="task-runs">
                  <summary>
                    {t("运行记录（{0}）", { 0: task.runs.length })}
                  </summary>
                  <ul>
                    {task.runs
                      .slice()
                      .reverse()
                      .map((run) => (
                        <li key={run.at} className={run.ok ? "" : "failed"}>
                          <span>{new Date(run.at).toLocaleString()}</span>
                          <span>{run.durationMs} ms</span>
                          <span>{run.ok ? t("成功") : t("失败")}</span>
                          <span className="task-run-output">{run.output}</span>
                        </li>
                      ))}
                  </ul>
                </details>
              ) : null}
              <div className="task-actions">
                <button className="link-btn" onClick={() => setEditing(task)}>
                  {t("编辑")}</button>
                <button
                  className="link-btn danger"
                  onClick={() => void remove(task.id)}
                >
                  {t("删除")}</button>
              </div>
            </div>
          ))
        )}
      </div>

      <div className="side-panel-footnote">
        {t("应用运行时按计划触发；关闭应用后不再执行。")}</div>
    </div>
  );
}

function TaskEditor({
  task,
  conns,
  onChange,
  onSave,
  onCancel,
}: {
  task: ScheduledTask;
  conns: Conn[];
  onChange: (task: ScheduledTask) => void;
  onSave: () => void;
  onCancel: () => void;
}) {
  const update = (patch: Partial<ScheduledTask>) =>
    onChange({ ...task, ...patch });

  return (
    <div className="task-editor">
      <label className="settings-row">
        <span className="settings-label">{t("名称")}</span>
        <span className="settings-control">
          <input
            value={task.name}
            onChange={(event) => update({ name: event.target.value })}
          />
        </span>
      </label>
      <label className="settings-row">
        <span className="settings-label">{t("连接")}</span>
        <span className="settings-control">
          <select
            value={task.connId}
            onChange={(event) => update({ connId: event.target.value })}
          >
            {conns
              .filter((conn) => conn.status === "connected")
              .map((conn) => (
                <option key={conn.id} value={conn.id}>
                  {conn.name}
                </option>
              ))}
          </select>
        </span>
      </label>
      <label className="settings-row">
        <span className="settings-label">{t("计划（分 时 日 月 周）")}</span>
        <span className="settings-control">
          <input
            value={task.schedule}
            placeholder="0 2 * * *"
            onChange={(event) => update({ schedule: event.target.value })}
          />
        </span>
      </label>
      {task.action.kind === "transfer" ? (
        <div className="settings-row">
          <span className="settings-label">{t("动作")}</span>
          <span className="settings-control designer-note">
            {transferSummary(task.action.spec)}
          </span>
        </div>
      ) : (
        <label className="settings-row">
          <span className="settings-label">{t("类型")}</span>
          <span className="settings-control">
            <select
              value={task.action.kind}
              onChange={(event) =>
                update({
                  action:
                    event.target.value === "backup"
                      ? { kind: "backup", directory: "", prefix: "backup" }
                      : { kind: "query", sql: "", logResult: false },
                })
              }
            >
              <option value="backup">{t("备份到 SQL 文件")}</option>
              <option value="query">{t("执行 SQL")}</option>
            </select>
          </span>
        </label>
      )}

      {task.action.kind === "transfer" ? (
        <div className="designer-note">
          {t("导出任务在「导出表」对话框中创建；这里可以改名称、计划和启停。")}
        </div>
      ) : task.action.kind === "backup" ? (
        <>
          <label className="settings-row">
            <span className="settings-label">{t("目录")}</span>
            <span className="settings-control">
              <input
                value={task.action.directory}
                placeholder="D:\\backup"
                onChange={(event) =>
                  update({
                    action: {
                      ...task.action,
                      directory: event.target.value,
                    } as TaskAction,
                  })
                }
              />
            </span>
          </label>
          <label className="settings-row">
            <span className="settings-label">{t("文件名前缀")}</span>
            <span className="settings-control">
              <input
                value={task.action.prefix}
                onChange={(event) =>
                  update({
                    action: {
                      ...task.action,
                      prefix: event.target.value,
                    } as TaskAction,
                  })
                }
              />
            </span>
          </label>
        </>
      ) : (
        <label className="settings-row">
          <span className="settings-label">SQL</span>
          <span className="settings-control">
            <textarea
              className="options-text"
              value={task.action.sql}
              onChange={(event) =>
                update({
                  action: { ...task.action, sql: event.target.value } as TaskAction,
                })
              }
            />
          </span>
        </label>
      )}

      <label className="settings-row settings-check">
        <input
          type="checkbox"
          checked={task.enabled}
          onChange={(event) => update({ enabled: event.target.checked })}
        />
        <span>{t("启用")}</span>
      </label>

      <div className="task-editor-actions">
        <button className="btn btn-small primary" onClick={onSave}>
          {t("保存")}</button>
        <button className="btn btn-small" onClick={onCancel}>
          {t("取消")}</button>
      </div>
    </div>
  );
}