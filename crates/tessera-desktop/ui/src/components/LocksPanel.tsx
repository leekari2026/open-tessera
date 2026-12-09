import { useMemo, useState } from "react";
import { t } from "../i18n";
import type { ServerLock } from "../types";

/** 一个连接的锁等待数据。 */
export type LockGroup = {
  connId: string;
  connName: string;
  driver: string;
  supported: boolean;
  locks: ServerLock[];
};

type Props = {
  groups: LockGroup[];
  onRefresh: () => void;
  /** 终止阻塞者（pid 是服务端会话 id）。 */
  onKill: (connId: string, pid: string) => void;
  onClose: () => void;
};

/**
 * 锁等待面板：谁在等谁、等了多久、在跑什么 SQL。
 *
 * 数据来自 `Connection::locks()`；目前只有 PostgreSQL 实现
 * （`pg_blocking_pids`）。终止按钮会二次确认，目标默认是阻塞者。
 */
export function LocksPanel({ groups, onRefresh, onKill, onClose }: Props) {
  const [query, setQuery] = useState("");
  const [confirming, setConfirming] = useState<string | null>(null);

  const filtered = useMemo(() => {
    const text = query.trim().toLowerCase();
    return groups
      .map((group) => ({
        ...group,
        locks: group.locks.filter((lock) => {
          if (!text) return true;
          return [
            lock.blockedPid,
            lock.blockedUser,
            lock.blockingPid,
            lock.blockingUser,
            lock.blockedStatement,
            lock.blockingStatement,
          ]
            .join(" ")
            .toLowerCase()
            .includes(text);
        }),
      }))
      .filter((group) => group.supported);
  }, [groups, query]);

  const total = filtered.reduce((sum, group) => sum + group.locks.length, 0);

  return (
    <aside className="side-panel session-panel">
      <div className="side-panel-head">
        <strong>{t("锁等待")}</strong>
        <div className="side-panel-actions">
          <button className="btn btn-small" onClick={onRefresh}>
            {t("刷新")}
          </button>
          <button className="btn btn-small" onClick={onClose}>
            {t("关闭")}</button>
        </div>
      </div>
      <input
        className="side-panel-search"
        placeholder={t("搜索 pid / 用户 / SQL")}
        value={query}
        onChange={(event) => setQuery(event.target.value)}
      />
      <div className="side-panel-list">
        {filtered.length === 0 ? (
          <div className="side-panel-empty">
            {t("没有支持锁等待的已连接数据库")}
          </div>
        ) : total === 0 ? (
          <div className="side-panel-empty">{t("没有锁等待")}</div>
        ) : (
          filtered.map((group) => (
            <div key={group.connId} className="session-group">
              <div className="session-group-head">
                <span className="session-group-name">{group.connName}</span>
                <span className="session-group-driver">{group.driver}</span>
                <span className="session-group-count">{group.locks.length}</span>
              </div>
              {group.locks.map((lock) => {
                const key = `${group.connId}\u0000${lock.blockedPid}\u0000${lock.blockingPid}`;
                return (
                  <div key={key} className="lock-item">
                    <div className="lock-head">
                      <span className="session-id">#{lock.blockedPid}</span>
                      <span className="session-user">{lock.blockedUser}</span>
                      <span className="lock-arrow">←</span>
                      <span className="session-id">#{lock.blockingPid}</span>
                      <span className="session-user">{lock.blockingUser}</span>
                      <span className="session-time">
                        {t("等待 {0}s", { 0: lock.waitSeconds })}
                      </span>
                    </div>
                    <div className="lock-sql">
                      <div className="lock-sql-label">{t("被阻塞")}</div>
                      <pre>{lock.blockedStatement || "—"}</pre>
                    </div>
                    <div className="lock-sql">
                      <div className="lock-sql-label">{t("阻塞者")}</div>
                      <pre>{lock.blockingStatement || "—"}</pre>
                    </div>
                    <div className="lock-actions">
                      {confirming === key ? (
                        <>
                          <span className="session-warn">
                            {t("终止阻塞会话 #{0}？", { 0: lock.blockingPid })}
                          </span>
                          <button
                            className="btn btn-small danger"
                            onClick={() => {
                              setConfirming(null);
                              onKill(group.connId, lock.blockingPid);
                            }}
                          >
                            {t("终止")}
                          </button>
                          <button
                            className="btn btn-small"
                            onClick={() => setConfirming(null)}
                          >
                            {t("取消")}
                          </button>
                        </>
                      ) : (
                        <button
                          className="btn btn-small"
                          onClick={() => setConfirming(key)}
                        >
                          {t("终止阻塞会话")}
                        </button>
                      )}
                    </div>
                  </div>
                );
              })}
            </div>
          ))
        )}
      </div>
    </aside>
  );
}
