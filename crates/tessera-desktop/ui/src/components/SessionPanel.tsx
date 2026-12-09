import { useMemo, useState } from "react";
import type { ServerSession } from "../types";
import { t } from "../i18n";

/** 一个连接的会话分组。 */
export type SessionGroup = {
  connId: string;
  connName: string;
  driver: string;
  sessions: ServerSession[];
};

type Props = {
  groups: SessionGroup[];
  /** 刷新所有已连接连接。 */
  onRefresh: () => void;
  onKill: (connId: string, sessionId: string) => void;
  /** 只取消该会话正在执行的查询，不断开连接。 */
  onCancelQuery: (connId: string, sessionId: string) => void;
  onClose: () => void;
};

/**
 * 会话管理（全局）。
 *
 * 列出**所有已连接连接**的服务端会话，按连接分组；不跟当前标签页走。
 * 对应 Navicat 的「工具 → 服务器监控」：想看谁在跑慢查询时，
 * 不应该要求先打开那个库的查询窗口。
 */
export function SessionPanel({
  groups,
  onRefresh,
  onKill,
  onCancelQuery,
  onClose,
}: Props) {
  const [query, setQuery] = useState("");
  const [pendingKill, setPendingKill] = useState<string | null>(null);
  const [selected, setSelected] = useState<string | null>(null);

  const total = useMemo(
    () => groups.reduce((sum, group) => sum + group.sessions.length, 0),
    [groups],
  );

  const filtered = useMemo(() => {
    const needle = query.trim().toLowerCase();
    if (!needle) return groups;
    return groups
      .map((group) => ({
        ...group,
        sessions: group.sessions.filter(
          (session) =>
            session.id.toLowerCase().includes(needle) ||
            session.user.toLowerCase().includes(needle) ||
            session.host.toLowerCase().includes(needle) ||
            session.query.toLowerCase().includes(needle),
        ),
      }))
      .filter((group) => group.sessions.length > 0);
  }, [groups, query]);

  return (
    <div className="side-panel side-panel-wide">
      <div className="side-panel-head">
        <strong>{t("会话（")}{total}）</strong>
        <div className="side-panel-actions">
          <button className="btn btn-small" onClick={onRefresh}>
            {t("刷新")}</button>
          <button className="btn btn-small" onClick={onClose}>
            {t("关闭")}</button>
        </div>
      </div>
      <input
        className="side-panel-search"
        placeholder={t("搜索 id / 用户 / 主机 / SQL")}
        value={query}
        onChange={(event) => setQuery(event.target.value)}
      />
      <div className="side-panel-list">
        {filtered.length === 0 ? (
          <div className="side-panel-empty">
            {total === 0 ? t("没有会话（点刷新重新拉取）") : t("没有匹配的会话")}
          </div>
        ) : (
          filtered.map((group) => (
            <div key={group.connId} className="session-group">
              <div className="session-group-head">
                <span className="session-group-name">{group.connName}</span>
                <span className="session-group-driver">{group.driver}</span>
                <span className="session-group-count">
                  {group.sessions.length}
                </span>
              </div>
              {group.sessions.map((session) => {
                const key = `${group.connId}\u0000${session.id}`;
                return (
                  <div
                    key={key}
                    className={`session-item${session.isCurrent ? " current" : ""}`}
                  >
                    <div
                      className="session-head"
                      role="button"
                      tabIndex={0}
                      onClick={() => setSelected(key)}
                    >
                      <span className="session-id">#{session.id}</span>
                      <span className="session-user">{session.user}</span>
                      <span className="session-host">{session.host}</span>
                      {session.isCurrent ? (
                        <span className="session-badge">{t("当前")}</span>
                      ) : null}
                      <span className="session-time">{session.seconds}s</span>
                    </div>
                    <div className="session-meta">
                      {session.database || "—"} · {session.command}
                      {session.state ? ` · ${session.state}` : ""}
                    </div>
                    {session.query ? (
                      <div className="session-query">
                        {session.query.slice(0, 160)}
                      </div>
                    ) : null}
                    <div className="session-actions">
                      {(group.driver === "mysql" ||
                        group.driver === "postgres") &&
                      !session.isCurrent ? (
                        <button
                          className="btn btn-small"
                          onClick={() => onCancelQuery(group.connId, session.id)}
                          title={t("只取消正在执行的查询，保留会话")}
                        >
                          {t("取消查询")}
                        </button>
                      ) : null}
                      {pendingKill === key ? (
                        <>
                          <span className="session-warn">{t("确认终止？")}</span>
                          <button
                            className="btn btn-small danger"
                            onClick={() => {
                              onKill(group.connId, session.id);
                              setPendingKill(null);
                            }}
                          >
                            {t("终止")}</button>
                          <button
                            className="btn btn-small"
                            onClick={() => setPendingKill(null)}
                          >
                            {t("取消")}</button>
                        </>
                      ) : (
                        <button
                          className="btn btn-small"
                          onClick={() => setPendingKill(key)}
                          disabled={session.isCurrent}
                          title={
                            session.isCurrent
                              ? t("不能终止 Tessera 自己的会话")
                              : t("终止该会话")
                          }
                        >
                          {t("终止会话")}</button>
                      )}
                    </div>
                  </div>
                );
              })}
            </div>
          ))
        )}
      </div>
      {(() => {
        const found = groups
          .flatMap((group) => group.sessions.map((session) => ({ group, session })))
          .find(({ group, session }) => `${group.connId}\u0000${session.id}` === selected);
        return found && found.session.query ? (
          <div className="session-sql">
            <div className="session-sql-head">
              {t("会话")} #{found.session.id} {t("的 SQL")}
            </div>
            <pre>{found.session.query}</pre>
          </div>
        ) : null;
      })()}
    </div>
  );
}