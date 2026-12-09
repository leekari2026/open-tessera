import { useState } from "react";
import { invoke } from "../platform/core";
import { t } from "../i18n";

/** 一个数据库用户，与后端 `DbUserDto` 对齐。 */
export type DbUser = {
  name: string;
  host: string;
  superuser: boolean;
  canLogin: boolean;
  locked: boolean;
};

/** 一条授权记录。 */
export type Grant = {
  grantee: string;
  object: string;
  privilege: string;
  grantable: boolean;
};

type Props = {
  connId: string;
  /** 当前库名，仅用于提示。 */
  namespace: string | null;
  /** 用户列表，由外层从事件里收。 */
  users: DbUser[];
  /** 授权列表，由外层从事件里收。 */
  grants: Grant[];
  /** 重新拉取。 */
  onRefresh: () => void;
  onClose: () => void;
};

/**
 * 用户与权限面板。
 *
 * 只做「看」和「单项授予/收回」：批量授权矩阵（DataGrip 那种）需要
 * 一次性读全库所有对象与权限的笛卡尔积，在中等规模的库上就是几万行，
 * 不适合做进侧栏。这里按「用户 + 对象 + 权限」逐条操作，够用且不会卡。
 */
export function UsersPanel({
  connId,
  namespace,
  users,
  grants,
  onRefresh,
  onClose,
}: Props) {
  const [tab, setTab] = useState<"users" | "grants">("users");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const revoke = async (grant: Grant) => {
    setBusy(true);
    try {
      await invoke("revoke_privilege", {
        connId,
        grantee: grant.grantee,
        object: grant.object,
        privilege: grant.privilege,
      });
      // 收回成功后重新拉一次：授权列表是服务端的真实状态，
      // 前端自己删容易和实际情况对不上。
      onRefresh();
      setError(null);
    } catch (cause) {
      setError(String(cause));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="side-panel">
      <div className="side-panel-head">
        <strong>{t("用户与权限")}</strong>
        <div className="side-panel-actions">
          <button className="btn btn-small" onClick={onRefresh} disabled={busy}>
            {t("刷新")}</button>
          <button className="btn btn-small" onClick={onClose}>
            {t("关闭")}</button>
        </div>
      </div>

      <div className="designer-tabs">
        <button
          className={`designer-tab${tab === "users" ? " active" : ""}`}
          onClick={() => setTab("users")}
        >
          {t("用户（")}{users.length}）
        </button>
        <button
          className={`designer-tab${tab === "grants" ? " active" : ""}`}
          onClick={() => setTab("grants")}
        >
          {t("授权（")}{grants.length}）
        </button>
      </div>

      {error ? <div className="side-panel-error">{error}</div> : null}

      <div className="side-panel-list">
        {tab === "users" ? (
          users.length === 0 ? (
            <div className="side-panel-empty">
              {t("该驱动不支持读取用户，或还没有用户")}</div>
          ) : (
            users.map((user) => (
              <div key={`${user.name}@${user.host}`} className="user-item">
                <div className="user-name">
                  {user.name}
                  {user.host ? (
                    <span className="user-host">@{user.host}</span>
                  ) : null}
                </div>
                <div className="user-tags">
                  {user.superuser ? (
                    <span className="user-tag super">{t("超级用户")}</span>
                  ) : null}
                  {!user.canLogin ? (
                    <span className="user-tag">{t("不可登录")}</span>
                  ) : null}
                  {user.locked ? (
                    <span className="user-tag danger">{t("已锁定")}</span>
                  ) : null}
                </div>
              </div>
            ))
          )
        ) : grants.length === 0 ? (
          <div className="side-panel-empty">
            {t("没有读到授权记录（部分驱动只显示当前用户的权限）")}</div>
        ) : (
          grants.map((grant, index) => (
            <div
              key={`${grant.grantee}-${grant.object}-${grant.privilege}-${index}`}
              className="grant-item"
            >
              <div className="grant-line">
                <span className="grant-privilege">{grant.privilege}</span>
                <span className="grant-object">{grant.object}</span>
              </div>
              <div className="grant-foot">
                <span className="grant-grantee">{grant.grantee}</span>
                {grant.grantable ? (
                  <span className="user-tag">{t("可转授")}</span>
                ) : null}
                <button
                  className="link-btn danger"
                  onClick={() => void revoke(grant)}
                  disabled={busy}
                >
                  {t("收回")}</button>
              </div>
            </div>
          ))
        )}
      </div>

      {tab === "grants" ? (
        <GrantForm
          connId={connId}
          namespace={namespace}
          users={users}
          onDone={onRefresh}
        />
      ) : null}

      {namespace ? (
        <div className="side-panel-footnote">{t("当前库：")}{namespace}</div>
      ) : null}
    </div>
  );
}

/** 授予权限的表单。收回在列表里逐条做，授予在这里一次填完。 */
function GrantForm({
  connId,
  namespace,
  users,
  onDone,
}: {
  connId: string;
  namespace: string | null;
  users: DbUser[];
  onDone: () => void;
}) {
  const [grantee, setGrantee] = useState(users[0]?.name ?? "");
  const [privilege, setPrivilege] = useState("SELECT");
  const [object, setObject] = useState(`${namespace ?? ""}.*`);
  const [error, setError] = useState<string | null>(null);

  const privileges = [
    "SELECT",
    "INSERT",
    "UPDATE",
    "DELETE",
    "ALL PRIVILEGES",
    "CREATE",
    "DROP",
    "ALTER",
    "INDEX",
    "EXECUTE",
  ];

  const submit = async () => {
    if (!grantee.trim() || !object.trim()) {
      setError(t("请填写用户与对象"));
      return;
    }
    try {
      await invoke("grant_privilege", {
        connId,
        grantee: grantee.trim(),
        object: object.trim(),
        privilege,
      });
      setError(null);
      onDone();
    } catch (cause) {
      setError(String(cause));
    }
  };

  return (
    <div className="grant-form">
      <div className="grant-form-title">{t("授予权限")}</div>
      {error ? <div className="side-panel-error">{error}</div> : null}
      <label className="settings-row">
        <span className="settings-label">{t("用户")}</span>
        <span className="settings-control">
          {users.length > 0 ? (
            <select value={grantee} onChange={(e) => setGrantee(e.target.value)}>
              {users.map((user) => (
                <option key={`${user.name}@${user.host}`} value={user.name}>
                  {user.name}
                </option>
              ))}
            </select>
          ) : (
            <input value={grantee} onChange={(e) => setGrantee(e.target.value)} />
          )}
        </span>
      </label>
      <label className="settings-row">
        <span className="settings-label">{t("对象")}</span>
        <span className="settings-control">
          <input
            value={object}
            placeholder={t("db.table 或 db.*")}
            onChange={(e) => setObject(e.target.value)}
          />
        </span>
      </label>
      <label className="settings-row">
        <span className="settings-label">{t("权限")}</span>
        <span className="settings-control">
          <select value={privilege} onChange={(e) => setPrivilege(e.target.value)}>
            {privileges.map((item) => (
              <option key={item} value={item}>
                {item}
              </option>
            ))}
          </select>
        </span>
      </label>
      <button className="btn btn-small primary" onClick={() => void submit()}>
        {t("授予")}</button>
    </div>
  );
}
