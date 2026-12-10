import { useCallback, useEffect, useMemo, useState } from "react";
import { confirm as confirmDialog } from "../platform/dialog";
import { api } from "../api";
import { namespaceLabel, type Conn, type ServerObject, type Tab } from "../types";
import {
  extensionDropSql,
  serverObjectColumns,
  serverObjectLabel,
} from "../serverObjects";
import type { MenuItem } from "./ContextMenu";
import { Icon } from "./Icon";
import { t } from "../i18n";

type Props = {
  conn: Conn;
  tab: Tab;
  /** 外层要求重新读取时加一。 */
  refreshKey: number;
  onDdl: (conn: Conn, tab: Tab, object: ServerObject) => void;
  onManageExtensions: (conn: Conn) => void;
  onMenu: (x: number, y: number, items: MenuItem[]) => void;
};

/** 长尾对象列表：事件 / 表空间 / 扩展（Navicat 的「其它」与管理扩展）。 */
export function ServerObjectList({
  conn,
  tab,
  refreshKey,
  onDdl,
  onManageExtensions,
  onMenu,
}: Props) {
  const kind = tab.objectKind ?? "event";
  const namespace = tab.namespace ?? null;
  const [objects, setObjects] = useState<ServerObject[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [filter, setFilter] = useState("");
  const [selected, setSelected] = useState<string | null>(null);

  const load = useCallback(() => {
    setLoading(true);
    setError(null);
    api.serverObjects(conn.id, namespace, kind).then(
      (result) => {
        setObjects(result);
        setLoading(false);
      },
      (reason) => {
        setError(String(reason));
        setLoading(false);
      },
    );
  }, [conn.id, namespace, kind]);

  useEffect(() => {
    setFilter("");
    setSelected(null);
    load();
  }, [load, refreshKey]);

  const columns = useMemo(() => serverObjectColumns(kind), [kind]);
  const visible = useMemo(() => {
    const needle = filter.trim().toLowerCase();
    return needle
      ? objects.filter((object) => object.name.toLowerCase().includes(needle))
      : objects;
  }, [objects, filter]);

  const canDdl = kind === "event" || kind === "extension" || kind === "type";

  async function dropExtension(object: ServerObject) {
    const ok = await confirmDialog(
      t("卸载扩展 {0} 会删除它提供的函数、类型等对象。确定执行吗？", {
        0: object.name,
      }),
      {
        title: t("卸载扩展"),
        kind: "warning",
        okLabel: t("执行"),
        cancelLabel: t("取消"),
      },
    );
    if (!ok) return;
    try {
      await api.queryOnce(conn.id, extensionDropSql(object.name, false));
      load();
    } catch (cause) {
      setError(String(cause));
    }
  }

  function menu(object: ServerObject, x: number, y: number) {
    setSelected(object.name);
    const items: MenuItem[] = [];
    if (canDdl) {
      items.push({
        label: t("查看 DDL"),
        onClick: () => onDdl(conn, tab, object),
      });
    }
    if (kind === "extension") {
      items.push({
        label: t("卸载扩展..."),
        onClick: () => void dropExtension(object),
      });
    }
    items.push({
      label: t("复制名称"),
      onClick: () => void navigator.clipboard.writeText(object.name),
    });
    items.push({ label: t("刷新"), onClick: load });
    onMenu(x, y, items);
  }

  return (
    <div className="object-pane">
      <div className="object-toolbar">
        <span className="object-title">
          {namespaceLabel(namespace ?? "")} · {serverObjectLabel(kind)}
        </span>
        <input
          className="object-filter"
          placeholder={t("筛选{0}", { 0: serverObjectLabel(kind) })}
          value={filter}
          onChange={(event) => setFilter(event.target.value)}
        />
        <span className="spacer" />
        {kind === "extension" ? (
          <button className="btn" onClick={() => onManageExtensions(conn)}>
            {t("管理扩展...")}
          </button>
        ) : null}
        <button className="btn" onClick={load} title={t("刷新")}>
          <Icon name="refresh" size={12} /> {t("刷新")}
        </button>
      </div>
      {error ? <div className="designer-error">{error}</div> : null}
      <div className="object-scroll">
        {loading ? (
          <div className="object-empty">{t("加载中…")}</div>
        ) : visible.length === 0 ? (
          <div className="object-empty">
            {t("没有{0}", { 0: serverObjectLabel(kind) })}
          </div>
        ) : (
          <table className="object-table">
            <thead>
              <tr>
                <th>{t("名称")}</th>
                {columns.map((column) => (
                  <th key={column}>{column}</th>
                ))}
              </tr>
            </thead>
            <tbody>
              {visible.map((object) => (
                <tr
                  key={object.name}
                  className={selected === object.name ? "selected" : ""}
                  onClick={() => setSelected(object.name)}
                  onDoubleClick={() => canDdl && onDdl(conn, tab, object)}
                  onContextMenu={(event) => {
                    event.preventDefault();
                    menu(object, event.clientX, event.clientY);
                  }}
                >
                  <td>{object.name}</td>
                  {columns.map((column, index) => (
                    <td key={column}>{object.fields[index] ?? ""}</td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </div>
    </div>
  );
}