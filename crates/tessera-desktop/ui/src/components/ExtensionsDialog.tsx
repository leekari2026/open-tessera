import { useCallback, useEffect, useMemo, useState } from "react";
import { confirm as confirmDialog } from "../platform/dialog";
import { api } from "../api";
import type { AvailableExtension, Conn, ServerObject } from "../types";
import { extensionDropSql, extensionInstallSql } from "../serverObjects";
import { t } from "../i18n";

type Props = {
  conn: Conn;
  onClose: () => void;
  /** 安装 / 卸载成功后通知外层刷新扩展页签。 */
  onChanged: () => void;
};

/**
 * 管理扩展（Navicat 数据库右键「管理扩展」，手册 p68）：
 * 左列表是可安装扩展，右列表是已安装；选中后安装 / 卸载。
 */
export function ExtensionsDialog({ conn, onClose, onChanged }: Props) {
  const [available, setAvailable] = useState<AvailableExtension[]>([]);
  const [installed, setInstalled] = useState<ServerObject[]>([]);
  const [pickAvailable, setPickAvailable] = useState<string | null>(null);
  const [pickInstalled, setPickInstalled] = useState<string | null>(null);
  const [schema, setSchema] = useState("");
  const [cascade, setCascade] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(() => {
    setError(null);
    void Promise.all([
      api.availableExtensions(conn.id),
      api.serverObjects(conn.id, null, "extension"),
    ]).then(
      ([avail, inst]) => {
        setAvailable(avail);
        setInstalled(inst);
      },
      (reason) => setError(String(reason)),
    );
  }, [conn.id]);

  useEffect(load, [load]);

  const notInstalled = useMemo(
    () => available.filter((item) => item.installedVersion === null),
    [available],
  );

  async function install() {
    if (!pickAvailable) return;
    setBusy(true);
    setError(null);
    try {
      await api.queryOnce(
        conn.id,
        extensionInstallSql(pickAvailable, {
          schema: schema.trim() || null,
        }),
      );
      setPickAvailable(null);
      load();
      onChanged();
    } catch (cause) {
      setError(String(cause));
    } finally {
      setBusy(false);
    }
  }

  async function drop() {
    if (!pickInstalled) return;
    const ok = await confirmDialog(
      cascade
        ? t("DROP EXTENSION {0} CASCADE 会连带删除依赖它的对象，且无法撤销。确定执行吗？", {
            0: pickInstalled,
          })
        : t("卸载扩展 {0} 会删除它提供的函数、类型等对象。确定执行吗？", {
            0: pickInstalled,
          }),
      {
        title: t("卸载扩展"),
        kind: "warning",
        okLabel: t("执行"),
        cancelLabel: t("取消"),
      },
    );
    if (!ok) return;
    setBusy(true);
    setError(null);
    try {
      await api.queryOnce(
        conn.id,
        extensionDropSql(pickInstalled, cascade),
      );
      setPickInstalled(null);
      load();
      onChanged();
    } catch (cause) {
      setError(String(cause));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="modal-mask" onMouseDown={onClose}>
      <div className="modal wide" onMouseDown={(event) => event.stopPropagation()}>
        <div className="modal-head">
          <h2>{t("管理扩展")}</h2>
          <button className="icon-btn" onClick={onClose} title={t("关闭")}>
            ×
          </button>
        </div>
        {error ? <div className="designer-error">{error}</div> : null}
        <div className="ext-columns">
          <div className="ext-column">
            <div className="import-mapping-head">{t("可用")}</div>
            <div className="import-preview-scroll">
              <table>
                <thead>
                  <tr>
                    <th>{t("名称")}</th>
                    <th>{t("默认版本")}</th>
                    <th>{t("注释")}</th>
                  </tr>
                </thead>
                <tbody>
                  {notInstalled.map((item) => (
                    <tr
                      key={item.name}
                      className={pickAvailable === item.name ? "selected" : ""}
                      onClick={() => setPickAvailable(item.name)}
                    >
                      <td>{item.name}</td>
                      <td>{item.defaultVersion}</td>
                      <td>{item.comment ?? ""}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </div>
          <div className="ext-column">
            <div className="import-mapping-head">{t("已安装")}</div>
            <div className="import-preview-scroll">
              <table>
                <thead>
                  <tr>
                    <th>{t("名称")}</th>
                    <th>{t("版本")}</th>
                    <th>{t("模式")}</th>
                  </tr>
                </thead>
                <tbody>
                  {installed.map((item) => (
                    <tr
                      key={item.name}
                      className={pickInstalled === item.name ? "selected" : ""}
                      onClick={() => setPickInstalled(item.name)}
                    >
                      <td>{item.name}</td>
                      <td>{item.fields[0] ?? ""}</td>
                      <td>{item.fields[1] ?? ""}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </div>
        </div>
        <div className="generator-options">
          <label className="generator-kind">
            <span>{t("安装到模式")}</span>
            <input
              className="ext-schema"
              placeholder={t("留空用服务器默认")}
              value={schema}
              onChange={(event) => setSchema(event.target.value)}
            />
          </label>
          <label className="search-check">
            <input
              type="checkbox"
              checked={cascade}
              onChange={(event) => setCascade(event.target.checked)}
            />
            {t("卸载时 CASCADE")}
          </label>
          <span className="spacer" />
          <button
            className="btn primary"
            disabled={busy || !pickAvailable}
            onClick={() => void install()}
          >
            {t("安装")}
          </button>
          <button
            className="btn danger"
            disabled={busy || !pickInstalled}
            onClick={() => void drop()}
          >
            {t("卸载")}
          </button>
        </div>
        <div className="modal-foot">
          <span className="spacer" />
          <button className="btn primary" onClick={onClose}>
            {t("关闭")}
          </button>
        </div>
      </div>
    </div>
  );
}