import { useEffect, useState } from "react";
import { api } from "../api";
import {
  capabilitiesOf,
  type Conn,
  type Driver,
  type ObjectDependencies,
  type ResultSet,
  type Tab,
} from "../types";
import {
  dependencyDisplayName,
  dependencyKindLabel,
  dependencyRows,
  dependencyTypeLabel,
} from "../dependencyView";
import { ReadOnlySql } from "./ReadOnlySql";
import { t } from "../i18n";

type InfoTab = "general" | "ddl" | "uses" | "usedBy";

type Props = {
  conn: Conn;
  tab: Tab;
  drivers: Driver[];
  result: ResultSet | null;
  onClose: () => void;
};

/**
 * 对象信息窗格（Navicat 右侧信息窗格的骨架）。
 *
 * 只覆盖当前页签的对象：常规属性、DDL、使用、被使用。DDL 与依赖按需加载，
 * 不打开对应页签就不查库；依赖只对声明了 `hasDependencies` 的驱动显示。
 */
export function ObjectInfoPane({ conn, tab, drivers, result, onClose }: Props) {
  const namespace = tab.namespace ?? null;
  const table = tab.table ?? "";
  const supported = capabilitiesOf(drivers, conn.driver).hasDependencies;

  const [active, setActive] = useState<InfoTab>("general");
  const [deps, setDeps] = useState<ObjectDependencies | null>(null);
  const [ddl, setDdl] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);

  // 切表 / 切连接时清掉上一张表的内容。
  useEffect(() => {
    setActive("general");
    setDeps(null);
    setDdl(null);
    setError(null);
    setLoading(false);
  }, [conn.id, namespace, table]);

  useEffect(() => {
    if (active !== "uses" && active !== "usedBy") return;
    if (!supported || deps || !table) return;
    let cancelled = false;
    setLoading(true);
    setError(null);
    api.objectDependencies(conn.id, namespace, table).then(
      (value) => {
        if (cancelled) return;
        setDeps(value);
        setLoading(false);
      },
      (reason) => {
        if (cancelled) return;
        setError(String(reason));
        setLoading(false);
      },
    );
    return () => {
      cancelled = true;
    };
  }, [active, deps, supported, conn.id, namespace, table]);

  useEffect(() => {
    if (active !== "ddl" || ddl !== null || !table) return;
    let cancelled = false;
    setLoading(true);
    setError(null);
    api.tableDdl(conn.id, namespace, table).then(
      (value) => {
        if (cancelled) return;
        setDdl(value);
        setLoading(false);
      },
      (reason) => {
        if (cancelled) return;
        setError(String(reason));
        setLoading(false);
      },
    );
    return () => {
      cancelled = true;
    };
  }, [active, ddl, conn.id, namespace, table]);

  const tabs: { id: InfoTab; label: string }[] = [
    { id: "general", label: t("常规") },
    { id: "ddl", label: "DDL" },
    { id: "uses", label: t("使用") },
    { id: "usedBy", label: t("被使用") },
  ];
  const rows = dependencyRows(deps, active === "uses" ? "uses" : "usedBy");
  const rowCount = result?.chunked?.total ?? result?.rows.length ?? 0;

  return (
    <aside className="object-info-pane" aria-label={t("对象信息")}>
      <div className="object-info-head">
        <span className="object-info-title">{t("对象信息")}</span>
        <button className="icon-btn" onClick={onClose} title={t("关闭")}>
          ×
        </button>
      </div>
      <div className="object-info-subject" title={`${namespace ?? ""}.${table}`}>
        {table}
      </div>
      <div className="object-info-tabs" role="tablist">
        {tabs.map((item) => (
          <button
            key={item.id}
            role="tab"
            aria-selected={active === item.id}
            className={`object-info-tab${active === item.id ? " active" : ""}`}
            onClick={() => setActive(item.id)}
          >
            {item.label}
          </button>
        ))}
      </div>

      <div className="object-info-body">
        {active === "general" ? (
          <dl className="object-info-list">
            <dt>{t("连接")}</dt>
            <dd>{conn.name}</dd>
            <dt>{t("驱动")}</dt>
            <dd>{conn.driver}</dd>
            <dt>{t("模式")}</dt>
            <dd>{namespace || "—"}</dd>
            <dt>{t("对象")}</dt>
            <dd>{table}</dd>
            <dt>{t("当前结果行数")}</dt>
            <dd>{rowCount.toLocaleString()}</dd>
            <dt>{t("字段数")}</dt>
            <dd>{result?.columns.length ?? 0}</dd>
            <dt>{t("说明")}</dt>
            <dd className="object-info-note">
              {t("信息来自当前对象；DDL 与依赖按需读取。")}
            </dd>
          </dl>
        ) : null}

        {active === "ddl" ? (
          loading ? (
            <div className="object-info-note">{t("正在读取 DDL…")}</div>
          ) : error ? (
            <div className="object-info-error">{error}</div>
          ) : ddl ? (
            <div className="object-info-ddl">
              <ReadOnlySql value={ddl} driver={conn.driver} />
            </div>
          ) : null
        ) : null}

        {active === "uses" || active === "usedBy" ? (
          !supported ? (
            <div className="object-info-note">{t("当前驱动不支持依赖分析。")}</div>
          ) : loading ? (
            <div className="object-info-note">{t("正在读取依赖…")}</div>
          ) : error ? (
            <div className="object-info-error">{error}</div>
          ) : rows.length === 0 ? (
            <div className="object-info-note">{t("没有依赖对象。")}</div>
          ) : (
            <table className="object-info-deps">
              <thead>
                <tr>
                  <th>{t("类型")}</th>
                  <th>{t("名称")}</th>
                  <th>{t("说明")}</th>
                </tr>
              </thead>
              <tbody>
                {rows.map((dep, index) => (
                  <tr key={`${dep.identity}-${index}`}>
                    <td>{dependencyKindLabel(dep.kind)}</td>
                    <td title={dep.identity}>{dependencyDisplayName(dep)}</td>
                    <td>
                      {[
                        dep.detail ? t("列 {0}", { 0: dep.detail }) : "",
                        dependencyTypeLabel(dep.dependencyType),
                      ]
                        .filter(Boolean)
                        .join(" · ")}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )
        ) : null}
      </div>
    </aside>
  );
}
