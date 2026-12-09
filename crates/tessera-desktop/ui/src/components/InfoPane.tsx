import { useEffect, useMemo, useState } from "react";
import { api } from "../api";
import type { Conn, Profile } from "../types";
import { connectionColor, connectionTypeLabel } from "../connectionType";
import { Icon } from "./Icon";
import { t } from "../i18n";

type Props = {
  conn: Conn;
  profile: Profile | null;
  driverLabel: string;
  /** 面板宽度（可拖拽，见 useResizableWidth）。 */
  width?: number;
  onClose: () => void;
};

/** 右侧连接信息栏。 */
export function InfoPane({ conn, profile, driverLabel, width, onClose }: Props) {
  const [tab, setTab] = useState<"info" | "variables">("info");
  const [variables, setVariables] = useState<
    { name: string; value: string; description: string | null }[]
  >([]);
  const [variableFilter, setVariableFilter] = useState("");
  const [variableError, setVariableError] = useState<string | null>(null);
  const supportsVariables = conn.driver === "mysql" || conn.driver === "postgres";

  useEffect(() => {
    if (tab !== "variables" || !supportsVariables) return;
    const sql =
      conn.driver === "mysql"
        ? "SHOW VARIABLES"
        : "SELECT name, setting AS value, short_desc AS description FROM pg_settings ORDER BY name";
    let cancelled = false;
    void api
      .queryOnce(conn.id, sql)
      .then((result) => {
        if (cancelled) return;
        setVariables(
          result.rows.map((row) => ({
            name: String(row[0] ?? ""),
            value: String(row[1] ?? ""),
            description:
              row[2] === undefined || row[2] === null ? null : String(row[2]),
          })),
        );
        setVariableError(null);
      })
      .catch((error) => {
        if (!cancelled) setVariableError(String(error));
      });
    return () => {
      cancelled = true;
    };
  }, [tab, conn.id, conn.driver, supportsVariables]);

  const filteredVariables = useMemo(() => {
    const needle = variableFilter.trim().toLowerCase();
    if (!needle) return variables;
    return variables.filter((item) => item.name.toLowerCase().includes(needle));
  }, [variables, variableFilter]);

  // 连接类型及其颜色；只读 / 手动提交也一并标出来，连上的是哪种连接一眼可见。
  const typeLabel = profile ? connectionTypeLabel(profile.connectionType) : "";
  const color = profile ? connectionColor(profile) : "transparent";
  const flags = [
    profile?.readOnly ? t("只读") : null,
    profile && !profile.autocommit ? t("手动提交") : null,
  ].filter(Boolean);
  return (
    <aside
      className="info-pane"
      style={
        width
          ? ({ "--info-width": `${width}px` } as React.CSSProperties)
          : undefined
      }
    >
      <div className="info-head">
        <div className="info-ident">
          <Icon name="database" size={30} className="info-icon" />
          <div className="info-title">
            <strong>{profile?.name ?? conn.name}</strong>
            <span>{driverLabel}</span>
          </div>
        </div>
        <button className="icon-btn light" title={t("关闭信息栏")} onClick={onClose}>
          ×
        </button>
      </div>

      {supportsVariables ? (
        <div className="designer-tabs info-tabs">
          <button
            className={`designer-tab${tab === "info" ? " active" : ""}`}
            onClick={() => setTab("info")}
          >
            {t("基本信息")}
          </button>
          <button
            className={`designer-tab${tab === "variables" ? " active" : ""}`}
            onClick={() => setTab("variables")}
          >
            {t("服务器变量")}
          </button>
        </div>
      ) : null}

      {tab === "variables" ? (
        <div className="info-variables">
          <input
            className="side-panel-search"
            placeholder={t("搜索变量名")}
            value={variableFilter}
            onChange={(event) => setVariableFilter(event.target.value)}
          />
          {variableError ? (
            <div className="side-panel-error">{variableError}</div>
          ) : null}
          <div className="info-variable-list">
            {filteredVariables.map((item) => (
              <div key={item.name} className="info-variable">
                <div className="info-variable-name">{item.name}</div>
                <div className="info-variable-value">{item.value}</div>
                {item.description ? (
                  <div className="info-variable-desc">{item.description}</div>
                ) : null}
              </div>
            ))}
            {filteredVariables.length === 0 && !variableError ? (
              <div className="side-panel-empty">{t("没有匹配的变量")}</div>
            ) : null}
          </div>
        </div>
      ) : (
      <dl className="info-list">
        <dt>{t("活动配置文件")}</dt>
        <dd>{profile?.name ?? "—"}</dd>
        <dt>{t("主要配置文件")}</dt>
        <dd>{profile?.name ?? "—"}</dd>
        <dt>{t("连接类型")}</dt>
        <dd className="info-conn-type">
          <span className="conn-color-swatch" style={{ background: color }} />
          {profile ? typeLabel : "—"}
          {flags.length > 0 ? ` · ${flags.join(" · ")}` : ""}
        </dd>
        <dt>{t("服务器版本")}</dt>
        <dd>{conn.serverVersion ?? t("读取中…")}</dd>
        <dt>{t("会话")}</dt>
        <dd>{conn.status === "connected" ? 1 : 0}</dd>
        <dt>{t("主机")}</dt>
        <dd>{profile?.host || t("本地文件")}</dd>
        <dt>{t("端口")}</dt>
        <dd>{profile?.port || "—"}</dd>
        <dt>{t("初始数据库")}</dt>
        <dd>{profile?.database || "—"}</dd>
        <dt>{t("用户名")}</dt>
        <dd>{profile?.user || "—"}</dd>
        <dt>{t("设置位置")}</dt>
        <dd className="info-path">%APPDATA%\tessera</dd>
      </dl>
      )}
    </aside>
  );
}
