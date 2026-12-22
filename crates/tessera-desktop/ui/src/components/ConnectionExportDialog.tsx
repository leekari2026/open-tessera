import { useMemo, useState } from "react";
import { save as saveDialog } from "../platform/dialog";
import { api } from "../api";
import type { Profile } from "../types";
import { t } from "../i18n";

type Props = {
  profiles: Profile[];
  /** 打开时预选的连接（从连接右键进来时带上）。 */
  initialSelected?: string[];
  onClose: () => void;
  onToast: (message: string) => void;
};

/**
 * 导出连接：把选中的连接写成 `.tconn` 文件。
 *
 * 密码默认不导出；勾选「包含密码」时必须设置口令，文件里保存的是
 * 口令加密后的密码块，换一台机器导入时需要同一个口令。
 */
export function ConnectionExportDialog({
  profiles,
  initialSelected = [],
  onClose,
  onToast,
}: Props) {
  const [selected, setSelected] = useState<Set<string>>(
    () => new Set(initialSelected),
  );
  const [filter, setFilter] = useState("");
  const [includePasswords, setIncludePasswords] = useState(false);
  const [passphrase, setPassphrase] = useState("");
  const [confirmPassphrase, setConfirmPassphrase] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const visible = useMemo(() => {
    const needle = filter.trim().toLowerCase();
    return needle
      ? profiles.filter(
          (profile) =>
            profile.name.toLowerCase().includes(needle) ||
            profile.driver.toLowerCase().includes(needle) ||
            profile.host.toLowerCase().includes(needle),
        )
      : profiles;
  }, [profiles, filter]);

  function toggle(id: string) {
    setSelected((current) => {
      const next = new Set(current);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  }

  async function run() {
    if (selected.size === 0) {
      setError(t("请至少选择一个连接。"));
      return;
    }
    if (includePasswords) {
      if (!passphrase.trim()) {
        setError(t("勾选包含密码时必须设置口令。"));
        return;
      }
      if (passphrase !== confirmPassphrase) {
        setError(t("两次输入的口令不一致。"));
        return;
      }
    }
    let path: string | null = null;
    try {
      path = await saveDialog({
        title: t("导出连接"),
        defaultPath: "connections.tconn",
        filters: [{ name: t("Tessera 连接文件"), extensions: ["tconn"] }],
      });
    } catch (cause) {
      setError(String(cause));
      return;
    }
    if (!path) return;
    setBusy(true);
    setError(null);
    try {
      const count = await api.exportConnections(
        path,
        [...selected],
        includePasswords,
        includePasswords ? passphrase : null,
      );
      onToast(t("已导出 {0} 个连接到 {1}", { 0: count, 1: path }));
      onClose();
    } catch (cause) {
      setError(String(cause));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="modal-mask" onMouseDown={onClose}>
      <div
        className="modal wide export-dialog"
        onMouseDown={(event) => event.stopPropagation()}
      >
        <div className="modal-head">
          <h2>{t("导出连接")}</h2>
          <button className="icon-btn" onClick={onClose} title={t("关闭")}>
            ×
          </button>
        </div>

        <div className="export-body">
          <div className="export-tables">
            <div className="export-tables-bar">
              <strong>
                {t("连接")}（{selected.size}/{profiles.length}）
              </strong>
              <button
                className="btn btn-small"
                onClick={() => setSelected(new Set(visible.map((item) => item.id)))}
              >
                {t("全选")}
              </button>
              <button className="btn btn-small" onClick={() => setSelected(new Set())}>
                {t("清空")}
              </button>
              <input
                className="export-filter"
                placeholder={t("筛选连接名")}
                value={filter}
                onChange={(event) => setFilter(event.target.value)}
              />
            </div>
            <div className="export-table-list">
              {visible.length === 0 ? (
                <div className="designer-note">{t("没有匹配的连接。")}</div>
              ) : (
                visible.map((profile) => (
                  <label key={profile.id} className="export-table-row">
                    <input
                      type="checkbox"
                      checked={selected.has(profile.id)}
                      onChange={() => toggle(profile.id)}
                    />
                    <span className="export-table-name">{profile.name}</span>
                    <span className="export-table-kind">{profile.driver}</span>
                    <span className="export-table-kind">
                      {profile.driver === "sqlite"
                        ? profile.database
                        : `${profile.host}:${profile.port}`}
                    </span>
                  </label>
                ))
              )}
            </div>
          </div>

          <div className="export-options">
            <label className="settings-row settings-check">
              <input
                type="checkbox"
                checked={includePasswords}
                onChange={(event) => setIncludePasswords(event.target.checked)}
              />
              <span>{t("包含密码")}</span>
            </label>
            <div className="designer-note">
              {includePasswords
                ? t("密码会用下面的口令加密后写入文件；导入时需要输入同一个口令。")
                : t("不包含密码时，导入后需要重新输入各连接的密码。")}
            </div>
            {includePasswords ? (
              <>
                <label className="settings-row">
                  <span className="settings-label">{t("口令")}</span>
                  <span className="settings-control">
                    <input
                      type="password"
                      value={passphrase}
                      onChange={(event) => setPassphrase(event.target.value)}
                    />
                  </span>
                </label>
                <label className="settings-row">
                  <span className="settings-label">{t("确认口令")}</span>
                  <span className="settings-control">
                    <input
                      type="password"
                      value={confirmPassphrase}
                      onChange={(event) => setConfirmPassphrase(event.target.value)}
                    />
                  </span>
                </label>
              </>
            ) : null}
            {error ? <div className="prompt-error">{error}</div> : null}
          </div>
        </div>

        <div className="modal-foot">
          <span className="spacer" />
          <button className="btn" onClick={onClose} disabled={busy}>
            {t("取消")}
          </button>
          <button
            className="btn primary"
            onClick={() => void run()}
            disabled={busy}
          >
            {busy ? t("导出中…") : t("导出所选")}
          </button>
        </div>
      </div>
    </div>
  );
}
