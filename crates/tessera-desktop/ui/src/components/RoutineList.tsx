import { useCallback, useEffect, useMemo, useState } from "react";
import { api } from "../api";
import { namespaceLabel, type Conn, type Routine, type Tab } from "../types";
import type { MenuItem } from "./ContextMenu";
import { Icon } from "./Icon";
import { t } from "../i18n";

type Props = {
  conn: Conn;
  tab: Tab;
  /** 外层要求重新读取时加一。 */
  refreshKey: number;
  onOpenRoutine: (conn: Conn, routine: Routine) => void;
  onMenu: (x: number, y: number, items: MenuItem[]) => void;
};

/** 某个库下的函数 / 存储过程列表；双击打开源码。 */
export function RoutineList({ conn, tab, refreshKey, onOpenRoutine, onMenu }: Props) {
  const namespace = tab.namespace ?? null;
  const [routines, setRoutines] = useState<Routine[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [filter, setFilter] = useState("");
  const [selected, setSelected] = useState<number | null>(null);

  const load = useCallback(() => {
    setLoading(true);
    setError(null);
    api.routines(conn.id, namespace).then(
      (result) => {
        setRoutines(result);
        setLoading(false);
      },
      (reason) => {
        setError(String(reason));
        setLoading(false);
      },
    );
  }, [conn.id, namespace]);

  useEffect(() => {
    setFilter("");
    setSelected(null);
    load();
  }, [load, refreshKey]);

  const visible = useMemo(() => {
    const needle = filter.trim().toLowerCase();
    return needle
      ? routines.filter(
          (routine) =>
            routine.name.toLowerCase().includes(needle) ||
            (routine.comment ?? "").toLowerCase().includes(needle),
        )
      : routines;
  }, [routines, filter]);

  function menu(routine: Routine, x: number, y: number) {
    setSelected(routine.oid);
    const items: MenuItem[] = [
      {
        label: t("查看源码"),
        onClick: () => onOpenRoutine(conn, routine),
      },
      {
        label: t("复制名称"),
        onClick: () => void navigator.clipboard.writeText(routine.name),
      },
    ];
    onMenu(x, y, items);
  }

  return (
    <div className="routine-list" onClick={() => setSelected(null)}>
      <div className="routine-list-bar">
        <span className="routine-list-title">
          {namespaceLabel(namespace ?? "")} {t("· 函数")}<span className="count">{routines.length}</span>
        </span>
        <input
          className="routine-list-filter"
          placeholder={t("按名称或注释筛选")}
          value={filter}
          onChange={(event) => setFilter(event.target.value)}
          onClick={(event) => event.stopPropagation()}
        />
        <button className="icon-btn" onClick={load} title={t("刷新")} disabled={loading}>
          <Icon name="refresh" size={14} />
        </button>
      </div>
      {error ? (
        <div className="routine-error">{error}</div>
      ) : loading ? (
        <div className="routine-error">{t("正在读取函数目录…")}</div>
      ) : routines.length === 0 ? (
        <div className="routine-error">
          {t("这个")}{namespaceLabel(namespace ?? "")}{t("里没有函数或存储过程。")}</div>
      ) : (
        <table className="grid routine-table">
          <thead className="grid-head">
            <tr>
              <th className="grid-cell">{t("名称")}</th>
              <th className="grid-cell">{t("类型")}</th>
              <th className="grid-cell">{t("语言")}</th>
              <th className="grid-cell">{t("参数")}</th>
              <th className="grid-cell">{t("返回类型")}</th>
              <th className="grid-cell">{t("注释")}</th>
            </tr>
          </thead>
          <tbody>
            {visible.map((routine) => (
              <tr
                key={routine.oid}
                className={selected === routine.oid ? "selected" : undefined}
                onClick={(event) => {
                  event.stopPropagation();
                  setSelected(routine.oid);
                }}
                onDoubleClick={() => onOpenRoutine(conn, routine)}
                onContextMenu={(event) => {
                  event.preventDefault();
                  event.stopPropagation();
                  menu(routine, event.clientX, event.clientY);
                }}
              >
                <td className="grid-cell">
                  <Icon name="function" size={12} className="routine-row-icon" />
                  {routine.name}
                </td>
                <td className="grid-cell">
                  {routine.kind === "procedure" ? t("存储过程") : t("函数")}
                </td>
                <td className="grid-cell">{routine.language}</td>
                <td className="grid-cell routine-args">{routine.arguments || "—"}</td>
                <td className="grid-cell">{routine.returnType ?? "—"}</td>
                <td className="grid-cell">{routine.comment ?? ""}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </div>
  );
}
