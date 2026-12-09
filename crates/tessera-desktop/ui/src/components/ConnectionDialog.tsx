import { useState } from "react";
import { open as openDialog } from "../platform/dialog";
import { api } from "../api";
import {
  connectionColor,
  connectionTypeLabel,
  connectionTypePolicies,
  connectionTypePolicy,
  normalizeConnectionAppearance,
} from "../connectionType";
import { activeAuth, firstMissing, httpTunnelError, httpTunnelScript, visibleFields } from "../connForm";
import { t } from "../i18n";
import type {
  ConnectionForm,
  Driver,
  FormField,
  Profile,
  ProfileInput,
} from "../types";

type Props = {
  drivers: Driver[];
  initial: Profile | null;
  onClose: () => void;
  onSave: (input: ProfileInput) => Promise<void>;
};

type FormState = {
  driver: string;
  name: string;
  host: string;
  port: number;
  auth: string;
  user: string;
  password: string;
  savePassword: boolean;
  database: string;
  options: string;
  useSsh: boolean;
  sshHost: string;
  sshPort: number;
  sshUser: string;
  sshAuth: string;
  sshKeyPath: string;
  sshPassword: string;
  sshPassphrase: string;
  sshSavePassphrase: boolean;
  sslMode: string;
  sslCa: string;
  sslCert: string;
  sslKey: string;
  sslCipher: string;
  sslCrl: string;
  useHttp: boolean;
  httpUrl: string;
  httpCache: boolean;
  /** 只读模式：拒绝写操作。 */
  readOnly: boolean;
  /** 自动提交。 */
  autocommit: boolean;
  /** 连接类型：`dev` / `test` / `prod`。 */
  connectionType: string;
  /** 自定义颜色；空表示跟随连接类型的默认色。 */
  color: string;
  /** 连接成功后执行的初始化 SQL。 */
  bootstrapSql: string;
  group: string;
  keepaliveSec: string;
  reconnectAttempts: string;
  bootstrapIgnoreErrors: boolean;
  transactionIsolation: string;
  overrideRowLimit: string;
  overrideCommit: string;
  overrideError: string;
  overrideTimeout: string;
};

const TABS = [t("常规"), t("高级"), t("数据库"), "SSL", "SSH", "HTTP"] as const;
type TabName = (typeof TABS)[number];

/** 后端没给表单描述时的兜底形状，保证页面不会空掉。 */
const FALLBACK_FORM: ConnectionForm = {
  authOptions: [],
  defaultAuth: "",
  fields: [
    { key: "host", label: t("主机"), placeholder: "localhost", required: true },
    { key: "port", label: t("端口"), placeholder: "", required: true },
    { key: "user", label: t("用户名"), placeholder: "", required: false },
    { key: "password", label: t("密码"), placeholder: t("可留空"), required: false },
  ],
  defaultDatabase: "",
  note: "",
};

function optionsToText(options: Record<string, string>): string {
  return Object.entries(options)
    .map(([key, value]) => `${key}=${value}`)
    .join("\n");
}

function textToOptions(text: string): Record<string, string> {
  const result: Record<string, string> = {};
  for (const line of text.split(/\r?\n/)) {
    const trimmed = line.trim();
    if (!trimmed || trimmed.startsWith("#")) continue;
    const index = trimmed.indexOf("=");
    if (index <= 0) continue;
    result[trimmed.slice(0, index).trim()] = trimmed.slice(index + 1).trim();
  }
  return result;
}

export function ConnectionDialog({ drivers, initial, onClose, onSave }: Props) {
  const first = drivers[0];
  const [form, setForm] = useState<FormState>({
    driver: initial?.driver ?? first?.name ?? "sqlite",
    name: initial?.name ?? "",
    host: initial?.host ?? (first?.name === "sqlite" ? "" : "127.0.0.1"),
    port: initial?.port ?? first?.defaultPort ?? 0,
    auth: initial?.auth || first?.form.defaultAuth || "",
    user: initial?.user ?? "",
    password: "",
    savePassword: initial ? initial.hasPassword : true,
    database: initial?.database ?? first?.form.defaultDatabase ?? "",
    options: optionsToText(initial?.options ?? {}),
    useSsh: initial?.useSsh ?? false,
    sshHost: initial?.sshHost ?? "",
    sshPort: initial?.sshPort || 22,
    sshUser: initial?.sshUser ?? "",
    sshAuth: initial?.sshAuth || "password",
    sshKeyPath: initial?.sshKeyPath ?? "",
    sshPassword: "",
    sshPassphrase: "",
    sshSavePassphrase: initial?.sshSavePassphrase ?? true,
    sslMode: initial?.sslMode || "disable",
    sslCa: initial?.sslCa ?? "",
    sslCert: initial?.sslCert ?? "",
    sslKey: initial?.sslKey ?? "",
    sslCipher: initial?.sslCipher ?? "",
    sslCrl: initial?.sslCrl ?? "",
    useHttp: initial?.useHttp ?? false,
    httpUrl: initial?.httpUrl ?? "",
    httpCache: initial?.httpCache ?? false,
    readOnly: initial?.readOnly ?? false,
    autocommit: initial?.autocommit ?? true,
    connectionType: initial?.connectionType || "dev",
    color: initial?.color ?? "",
    bootstrapSql: initial?.bootstrapSql ?? "",
    group: initial?.group ?? "",
    keepaliveSec: String(initial?.keepaliveSec ?? 60),
    reconnectAttempts: String(initial?.reconnectAttempts ?? 6),
    bootstrapIgnoreErrors: initial?.bootstrapIgnoreErrors ?? false,
    transactionIsolation: initial?.transactionIsolation ?? "",
    overrideRowLimit:
      initial?.overrides?.rowLimit === null ||
      initial?.overrides?.rowLimit === undefined
        ? ""
        : String(initial.overrides.rowLimit),
    overrideCommit: initial?.overrides?.commitMode ?? "",
    overrideError: initial?.overrides?.errorHandling ?? "",
    overrideTimeout:
      initial?.overrides?.statementTimeoutSec === null ||
      initial?.overrides?.statementTimeoutSec === undefined
        ? ""
        : String(initial.overrides.statementTimeoutSec),
  });
  const [tab, setTab] = useState<TabName>(t("常规"));
  const [testing, setTesting] = useState(false);
  const [saving, setSaving] = useState(false);
  const [message, setMessage] = useState<{ ok: boolean; text: string } | null>(
    null,
  );

  const driver = drivers.find((item) => item.name === form.driver);
  const isSqlite = form.driver === "sqlite";
  // 由驱动声明，避免在对话框里写死驱动名（Redis 现在也读 SSL 页签）。
  const tlsCapable = driver?.tls ?? false;
  // HTTP 隧道的服务端脚本只覆盖这三种；其余驱动填了也用不上。
  const httpCapable = httpTunnelScript(form.driver) !== null;
  const httpScriptName = httpTunnelScript(form.driver) ?? "ntunnel_*.php";
  // 没有表单描述时退回「主机/端口/用户名/密码」，避免驱动漏实现时页面空掉。
  const shape: ConnectionForm = driver?.form ?? FALLBACK_FORM;
  const fields = visibleFields(shape, form.auth);
  const authOption = activeAuth(shape, form.auth);
  // 「数据库」字段在常规页出现过，就不必在「数据库」页重复要求。
  const databaseInGeneral = shape.fields.some(
    (field) => field.key === "database",
  );
  // 没有密码字段（验证选 None）时，「保存密码」也没有意义。
  const showSavePassword = fields.some((field) => field.key === "password");
  // 界面上实际使用的颜色：没有自定义颜色时跟随连接类型。
  const effectiveColor = connectionColor(form);
  const isProduction = form.connectionType === "prod";

  function update<K extends keyof FormState>(key: K, value: FormState[K]) {
    setForm((previous) => ({ ...previous, [key]: value }));
  }

  function changeDriver(name: string) {
    const next = drivers.find((item) => item.name === name);
    setForm((previous) => ({
      ...previous,
      driver: name,
      port: next?.defaultPort ?? 0,
      host: name === "sqlite" ? "" : previous.host || "127.0.0.1",
      auth: next?.form.defaultAuth ?? "",
      user: name === "sqlite" ? "" : previous.user,
      // 新建时带上驱动的默认库（PostgreSQL 的 postgres、ClickHouse 的 default）。
      database: initial ? previous.database : (next?.form.defaultDatabase ?? ""),
    }));
  }

  /** 按字段 key 读写表单值；只用于常规页的动态字段。 */
  function fieldValue(key: FormField["key"]): string {
    switch (key) {
      case "host":
        return form.host;
      case "port":
        return String(form.port || "");
      case "user":
        return form.user;
      case "password":
        return form.password;
      case "database":
        return form.database;
    }
  }

  function setFieldValue(key: FormField["key"], value: string) {
    switch (key) {
      case "host":
        update("host", value);
        break;
      case "port":
        update("port", Number(value) || 0);
        break;
      case "user":
        update("user", value);
        break;
      case "password":
        update("password", value);
        break;
      case "database":
        update("database", value);
        break;
    }
  }

  function validate(): string | null {
    if (!form.name.trim()) return t("请先填写连接名称");
    // 隧道开着时，主机/端口/账号是脚本侧连库用的，同样必填。
    if (form.useHttp) {
      const problem = httpTunnelError(form.driver, form.httpUrl);
      if (problem) return problem;
    }
    const appearance = normalizeConnectionAppearance(form.connectionType, form.color);
    if ("error" in appearance) return appearance.error;
    const values: Record<string, string> = {
      host: form.host,
      port: String(form.port || ""),
      user: form.user,
      password: form.password,
      database: form.database,
    };
    return firstMissing(shape, form.auth, values);
  }

  function buildInput(): ProfileInput {
    let password: string | null;
    if (!form.savePassword) {
      password = "";
    } else if (form.password === "") {
      password = initial ? null : "";
    } else {
      password = form.password;
    }
    const appearance = normalizeConnectionAppearance(form.connectionType, form.color);
    // validate() 已经拦过颜色格式；走到这里说明调用顺序不对。
    if ("error" in appearance) throw new Error(appearance.error);
    return {
      id: initial?.id ?? null,
      name: form.name.trim(),
      driver: form.driver,
      host: form.host.trim(),
      port: Number(form.port) || 0,
      auth: form.auth,
      user: form.user,
      database: form.database,
      password,
      options: textToOptions(form.options),
      useSsh: form.useSsh,
      sshHost: form.sshHost.trim(),
      sshPort: Number(form.sshPort) || 22,
      sshUser: form.sshUser,
      sshAuth: form.sshAuth,
      sshKeyPath: form.sshKeyPath,
      sshPassword:
        form.sshPassword === ""
          ? initial?.hasSshPassword
            ? null
            : ""
          : form.sshPassword,
      sshPassphrase:
        form.sshPassphrase === ""
          ? initial?.hasSshPassphrase
            ? null
            : ""
          : form.sshPassphrase,
      sshSavePassphrase: form.sshSavePassphrase,
      sslMode: form.sslMode,
      sslCa: form.sslCa.trim(),
      sslCert: form.sslCert.trim(),
      sslKey: form.sslKey.trim(),
      sslCipher: form.sslCipher.trim(),
      sslCrl: form.sslCrl.trim(),
      useHttp: form.useHttp,
      httpUrl: form.httpUrl.trim(),
      httpCache: form.httpCache,
      readOnly: form.readOnly,
      autocommit: form.autocommit,
      connectionType: appearance.connectionType,
      color: appearance.color,
      bootstrapSql: form.bootstrapSql.trim(),
      group: form.group.trim(),
      keepaliveSec: Math.max(0, Number(form.keepaliveSec) || 0),
      reconnectAttempts: Math.max(0, Number(form.reconnectAttempts) || 0),
      bootstrapIgnoreErrors: form.bootstrapIgnoreErrors,
      transactionIsolation: form.transactionIsolation,
      overrides: {
        rowLimit: form.overrideRowLimit ? Number(form.overrideRowLimit) : null,
        commitMode: form.overrideCommit || null,
        errorHandling: form.overrideError || null,
        statementTimeoutSec: form.overrideTimeout
          ? Number(form.overrideTimeout)
          : null,
      },
    };
  }

  async function browseSslFile(
    key: "sslCa" | "sslCert" | "sslKey" | "sslCrl",
    title: string,
  ) {
    const picked = await openDialog({
      multiple: false,
      directory: false,
      title,
      filters: [{ name: t("所有文件"), extensions: ["*"] }],
    });
    if (typeof picked === "string") update(key, picked);
  }

  async function browseFile() {
    const picked = await openDialog({
      multiple: false,
      directory: false,
      title: t("选择 SQLite 数据库文件"),
      filters: [
        {
          name: t("SQLite 数据库"),
          extensions: ["db", "sqlite", "sqlite3", "db3"],
        },
        { name: t("所有文件"), extensions: ["*"] },
      ],
    });
    if (typeof picked === "string") update("database", picked);
  }

  async function browseKey() {
    const picked = await openDialog({
      multiple: false,
      directory: false,
      title: t("选择 SSH 私钥"),
      filters: [{ name: t("所有文件"), extensions: ["*"] }],
    });
    if (typeof picked === "string") update("sshKeyPath", picked);
  }

  async function test() {
    const problem = validate();
    if (problem) {
      setMessage({ ok: false, text: problem });
      return;
    }
    setTesting(true);
    setMessage(null);
    try {
      const text = await api.testProfile(buildInput());
      setMessage({ ok: true, text });
    } catch (error) {
      setMessage({ ok: false, text: String(error) });
    } finally {
      setTesting(false);
    }
  }

  async function save() {
    const problem = validate();
    if (problem) {
      setMessage({ ok: false, text: problem });
      return;
    }
    setSaving(true);
    setMessage(null);
    try {
      await onSave(buildInput());
      onClose();
    } catch (error) {
      setMessage({ ok: false, text: String(error) });
    } finally {
      setSaving(false);
    }
  }

  return (
    <div className="modal-mask" onMouseDown={onClose}>
      <div
        className="modal conn-dialog"
        onMouseDown={(event) => event.stopPropagation()}
      >
        <div className="modal-head">
          <h2>
            {initial ? t("编辑连接") : t("新建连接")} ({driver?.displayName ?? form.driver})
          </h2>
          <button className="icon-btn" onClick={onClose} title={t("关闭")}>
            ×
          </button>
        </div>

        <div className="conn-tabs">
          {TABS.map((item) => (
            <button
              key={item}
              className={`conn-tab${tab === item ? " active" : ""}`}
              onClick={() => setTab(item)}
            >
              {item}
            </button>
          ))}
        </div>

        <div className="conn-body">
          {tab === t("常规") ? (
            <div className="form-table">
              <label>
                <span>{t("连接名称")}</span>
                <input
                  value={form.name}
                  autoFocus
                  placeholder={`${driver?.displayName ?? t("数据库")} 连接`}
                  onChange={(event) => update("name", event.target.value)}
                />
              </label>
              <label>
                <span>{t("驱动")}</span>
                <select
                  value={form.driver}
                  onChange={(event) => changeDriver(event.target.value)}
                >
                  {drivers.map((item) => (
                    <option key={item.name} value={item.name}>
                      {item.displayName}
                    </option>
                  ))}
                </select>
              </label>
              {shape.authOptions.length > 0 ? (
                <label>
                  <span>{t("验证")}</span>
                  <select
                    value={authOption?.value ?? ""}
                    onChange={(event) => update("auth", event.target.value)}
                  >
                    {shape.authOptions.map((option) => (
                      <option key={option.value} value={option.value}>
                        {option.label}
                      </option>
                    ))}
                  </select>
                </label>
              ) : null}
              {fields.map((field) => (
                <label key={field.key}>
                  <span>{field.label}</span>
                  {field.key === "database" && isSqlite ? (
                    <div className="input-row">
                      <input
                        value={form.database}
                        placeholder={field.placeholder}
                        onChange={(event) =>
                          setFieldValue("database", event.target.value)
                        }
                      />
                      <button
                        className="btn"
                        onClick={() => void browseFile()}
                      >
                        {t("浏览…")}</button>
                    </div>
                  ) : (
                    <input
                      type={field.key === "password" ? "password" : "text"}
                      value={fieldValue(field.key)}
                      placeholder={
                        field.key === "password"
                          ? initial?.hasPassword
                            ? t("留空表示不修改")
                            : field.placeholder || t("可留空")
                          : field.placeholder
                      }
                      onChange={(event) =>
                        setFieldValue(field.key, event.target.value)
                      }
                    />
                  )}
                </label>
              ))}
              {showSavePassword ? (
                <label className="checkbox-row">
                  <input
                    type="checkbox"
                    checked={form.savePassword}
                    onChange={(event) =>
                      update("savePassword", event.target.checked)
                    }
                  />
                  <span>{t("保存密码")}</span>
                </label>
              ) : null}
              {shape.note ? (
                <div className="form-note span-2">{shape.note}</div>
              ) : null}
            </div>
          ) : null}

          {tab === t("高级") ? (
            <div className="form-table">
              <label>
                <span>{t("连接类型")}</span>
                <select
                  value={form.connectionType}
                  onChange={(event) => {
                    const next = event.target.value;
                    setForm((previous) => ({
                      ...previous,
                      connectionType: next,
                      // 新建连接时按类型的默认自动提交；编辑已有连接不覆盖用户的选择。
                      autocommit: initial
                        ? previous.autocommit
                        : (connectionTypePolicy(next)?.autoCommit ?? true),
                    }));
                  }}
                >
                  {connectionTypePolicies().map((entry) => (
                    <option key={entry.id} value={entry.id}>
                      {entry.label}
                    </option>
                  ))}
                </select>
              </label>
              <label>
                <span>{t("颜色")}</span>
                <div className="input-row">
                  <input
                    type="color"
                    className="conn-color-input"
                    value={effectiveColor}
                    title={t("选择连接颜色")}
                    onChange={(event) => update("color", event.target.value)}
                  />
                  <span
                    className="conn-color-swatch"
                    style={{ background: effectiveColor }}
                  />
                  {form.color ? (
                    <button
                      className="btn"
                      title={t("恢复为「{0}」的默认颜色", { 0: connectionTypeLabel(form.connectionType) })}
                      onClick={() => update("color", "")}
                    >
                      {t("使用默认颜色")}</button>
                  ) : null}
                </div>
              </label>
              {isProduction ? (
                <div className="form-note span-2">
                  {t("生产连接：执行危险语句（DROP / TRUNCATE、不带 WHERE 的 UPDATE / DELETE）时始终需要确认，不受设置里的开关影响。")}</div>
              ) : null}
              <label className="span-2">
                <span>{t("连接参数")}</span>
                <textarea
                  className="options-text"
                  value={form.options}
                  placeholder={t("每行一个，格式 KEY=VALUE，例如：\nssl=true\ncharset=utf8mb4")}
                  onChange={(event) => update("options", event.target.value)}
                />
              </label>
              <label className="form-check span-2">
                <input
                  type="checkbox"
                  checked={form.readOnly}
                  onChange={(event) => update("readOnly", event.target.checked)}
                />
                <span>{t("只读模式（拒绝所有写操作）")}</span>
              </label>
              <label className="form-check span-2">
                <input
                  type="checkbox"
                  checked={form.autocommit}
                  onChange={(event) => update("autocommit", event.target.checked)}
                />
                <span>{t("自动提交（关闭后需手动 COMMIT）")}</span>
              </label>
              <label className="span-2">
                <span>{t("初始化 SQL")}</span>
                <textarea
                  className="options-text"
                  value={form.bootstrapSql}
                  placeholder={"SET NAMES utf8mb4;\nSET time_zone = '+08:00';"}
                  title={t("连接成功后执行，多条语句用分号分隔")}
                  onChange={(event) => update("bootstrapSql", event.target.value)}
                />
              </label>
              <label>
                <span>{t("分组")}</span>
                <input
                  value={form.group}
                  placeholder={t("例如 公司/生产")}
                  onChange={(event) => update("group", event.target.value)}
                />
              </label>
              <label>
                <span>{t("保活间隔（秒，0 关闭）")}</span>
                <input
                  value={form.keepaliveSec}
                  onChange={(event) => update("keepaliveSec", event.target.value)}
                />
              </label>
              <label>
                <span>{t("自动重连次数")}</span>
                <input
                  value={form.reconnectAttempts}
                  onChange={(event) => update("reconnectAttempts", event.target.value)}
                />
              </label>
              <label>
                <span>{t("事务隔离级别")}</span>
                <select
                  value={form.transactionIsolation}
                  onChange={(event) => update("transactionIsolation", event.target.value)}
                >
                  <option value="">{t("驱动默认")}</option>
                  <option value="readUncommitted">READ UNCOMMITTED</option>
                  <option value="readCommitted">READ COMMITTED</option>
                  <option value="repeatableRead">REPEATABLE READ</option>
                  <option value="serializable">SERIALIZABLE</option>
                </select>
              </label>
              <label className="form-check span-2">
                <input
                  type="checkbox"
                  checked={form.bootstrapIgnoreErrors}
                  onChange={(event) =>
                    update("bootstrapIgnoreErrors", event.target.checked)
                  }
                />
                <span>{t("初始化 SQL 出错时忽略（连接仍然成功）")}</span>
              </label>
              <div className="form-note span-2">{t("按连接覆盖（留空沿用全局设置）")}</div>
              <label>
                <span>{t("行数上限")}</span>
                <input
                  value={form.overrideRowLimit}
                  placeholder={t("全局")}
                  onChange={(event) => update("overrideRowLimit", event.target.value)}
                />
              </label>
              <label>
                <span>{t("提交策略")}</span>
                <select
                  value={form.overrideCommit}
                  onChange={(event) => update("overrideCommit", event.target.value)}
                >
                  <option value="">{t("全局")}</option>
                  <option value="commit">{t("自动提交")}</option>
                  <option value="manual">{t("手动提交")}</option>
                  <option value="rollback">{t("执行后回滚")}</option>
                </select>
              </label>
              <label>
                <span>{t("出错处理")}</span>
                <select
                  value={form.overrideError}
                  onChange={(event) => update("overrideError", event.target.value)}
                >
                  <option value="">{t("全局")}</option>
                  <option value="ask">{t("每次询问")}</option>
                  <option value="stop">{t("停止并回滚")}</option>
                  <option value="stopCommit">{t("停止并提交")}</option>
                  <option value="ignore">{t("忽略错误")}</option>
                </select>
              </label>
              <label>
                <span>{t("语句超时（秒）")}</span>
                <input
                  value={form.overrideTimeout}
                  placeholder={t("全局")}
                  onChange={(event) => update("overrideTimeout", event.target.value)}
                />
              </label>
              <div className="form-note span-2">
                {t("连接参数会原样传给驱动，例如 ClickHouse 的 ssl=true。初始化 SQL 在每次连接成功后按顺序执行，自动重连后也会重新执行；任何一条失败，这次连接就算失败。")}</div>
            </div>
          ) : null}

          {tab === t("数据库") ? (
            <div className="form-table">
              {isSqlite ? (
                <label className="span-2">
                  <span>{t("数据库文件")}</span>
                  <div className="input-row">
                    <input
                      value={form.database}
                      placeholder={t("例如 C:\\data\\app.db")}
                      onChange={(event) =>
                        update("database", event.target.value)
                      }
                    />
                    <button className="btn" onClick={() => void browseFile()}>
                      {t("浏览…")}</button>
                  </div>
                </label>
              ) : databaseInGeneral ? (
                <div className="form-note span-2">
                  {t("当前驱动的数据库在「常规」页填写。")}</div>
              ) : (
                <label>
                  <span>{t("初始数据库")}</span>
                  <input
                    value={form.database}
                    placeholder={t("可留空")}
                    onChange={(event) => update("database", event.target.value)}
                  />
                </label>
              )}
            </div>
          ) : null}

          {tab === "SSH" ? (
            <div className="form-table">
              <label className="checkbox-row">
                <input
                  type="checkbox"
                  checked={form.useSsh}
                  onChange={(event) => {
                    update("useSsh", event.target.checked);
                    // 两条隧道互斥：开 SSH 就关掉 HTTP。
                    if (event.target.checked) update("useHttp", false);
                  }}
                />
                <span>{t("使用 SSH 隧道")}</span>
              </label>
              {form.useSsh ? (
                <>
                  <label>
                    <span>{t("SSH 主机")}</span>
                    <input
                      value={form.sshHost}
                      placeholder="127.0.0.1"
                      onChange={(event) =>
                        update("sshHost", event.target.value)
                      }
                    />
                  </label>
                  <label>
                    <span>{t("SSH 端口")}</span>
                    <input
                      type="number"
                      value={form.sshPort}
                      onChange={(event) =>
                        update("sshPort", Number(event.target.value) || 22)
                      }
                    />
                  </label>
                  <label>
                    <span>{t("用户名")}</span>
                    <input
                      value={form.sshUser}
                      placeholder="root"
                      onChange={(event) =>
                        update("sshUser", event.target.value)
                      }
                    />
                  </label>
                  <label>
                    <span>{t("认证方式")}</span>
                    <select
                      value={form.sshAuth}
                      onChange={(event) =>
                        update("sshAuth", event.target.value)
                      }
                    >
                      <option value="password">{t("密码")}</option>
                      <option value="publickey">{t("公钥")}</option>
                      <option value="password_publickey">{t("密码 + 公钥")}</option>
                    </select>
                  </label>
                  {form.sshAuth !== "publickey" ? (
                    <label>
                      <span>{t("SSH 密码")}</span>
                      <input
                        type="password"
                        value={form.sshPassword}
                        placeholder={
                          initial?.hasSshPassword ? t("留空表示不修改") : t("可留空")
                        }
                        onChange={(event) =>
                          update("sshPassword", event.target.value)
                        }
                      />
                    </label>
                  ) : null}
                  {form.sshAuth !== "password" ? (
                    <>
                      <label>
                        <span>{t("私钥文件")}</span>
                        <div className="input-row">
                          <input
                            value={form.sshKeyPath}
                            placeholder={t("例如 C:\\Users\\me\\.ssh\\id_ed25519")}
                            onChange={(event) =>
                              update("sshKeyPath", event.target.value)
                            }
                          />
                          <button
                            className="btn"
                            onClick={() => void browseKey()}
                          >
                            {t("浏览…")}</button>
                        </div>
                      </label>
                      <label>
                        <span>{t("私钥口令")}</span>
                        <input
                          type="password"
                          value={form.sshPassphrase}
                          placeholder={
                            initial?.hasSshPassphrase
                              ? t("留空表示不修改")
                              : t("没有可留空")
                          }
                          onChange={(event) =>
                            update("sshPassphrase", event.target.value)
                          }
                        />
                      </label>
                      <label className="checkbox-row">
                        <input
                          type="checkbox"
                          checked={form.sshSavePassphrase}
                          onChange={(event) =>
                            update("sshSavePassphrase", event.target.checked)
                          }
                        />
                        <span>{t("保存口令（不勾选则连接时询问）")}</span>
                      </label>
                    </>
                  ) : null}
                  <div className="form-note span-2">
                    {t("数据库主机/端口填 SSH 服务器能访问到的地址；本机只连接隧道端口， 认证方式：密码 / 公钥 / 密码 + 公钥。")}</div>
                </>
              ) : null}
            </div>
          ) : null}

          {tab === "SSL" ? (
            <div className="form-table">
              <label className="checkbox-row">
                <input
                  type="checkbox"
                  checked={form.sslMode !== "disable"}
                  onChange={(event) =>
                    update(
                      "sslMode",
                      event.target.checked ? "preferred" : "disable",
                    )
                  }
                />
                <span>{t("使用 SSL")}</span>
              </label>
              {form.sslMode !== "disable" ? (
                <>
                  <label>
                    <span>{t("SSL 模式")}</span>
                    <select
                      value={form.sslMode}
                      onChange={(event) =>
                        update("sslMode", event.target.value)
                      }
                    >
                      <option value="preferred">{t("优先（PREFERRED）")}</option>
                      <option value="require">{t("必需（REQUIRE）")}</option>
                      <option value="verify_ca">{t("校验 CA（VERIFY_CA）")}</option>
                      <option value="verify_identity">
                        {t("校验 CA 和主机名（VERIFY_IDENTITY）")}</option>
                    </select>
                  </label>
                  <label>
                    <span>{t("CA 证书")}</span>
                    <div className="input-row">
                      <input
                        value={form.sslCa}
                        placeholder={t("留空使用系统根证书")}
                        onChange={(event) =>
                          update("sslCa", event.target.value)
                        }
                      />
                      <button
                        className="btn"
                        onClick={() =>
                          void browseSslFile("sslCa", t("选择 CA 证书"))
                        }
                      >
                        {t("浏览…")}</button>
                    </div>
                  </label>
                  <label>
                    <span>{t("客户端证书")}</span>
                    <div className="input-row">
                      <input
                        value={form.sslCert}
                        placeholder={t("双向认证时填写")}
                        onChange={(event) =>
                          update("sslCert", event.target.value)
                        }
                      />
                      <button
                        className="btn"
                        onClick={() =>
                          void browseSslFile("sslCert", t("选择客户端证书"))
                        }
                      >
                        {t("浏览…")}</button>
                    </div>
                  </label>
                  <label>
                    <span>{t("客户端私钥")}</span>
                    <div className="input-row">
                      <input
                        value={form.sslKey}
                        placeholder={t("PEM 私钥（PKCS#8 或 PKCS#1）")}
                        onChange={(event) =>
                          update("sslKey", event.target.value)
                        }
                      />
                      <button
                        className="btn"
                        onClick={() =>
                          void browseSslFile("sslKey", t("选择客户端私钥"))
                        }
                      >
                        {t("浏览…")}</button>
                    </div>
                  </label>
                  <label>
                    <span>{t("密码套件")}</span>
                    <input
                      value={form.sslCipher}
                      placeholder={t("SSL 加密套件；仅记录")}
                      onChange={(event) =>
                        update("sslCipher", event.target.value)
                      }
                    />
                  </label>
                  <label>
                    <span>{t("证书吊销列表")}</span>
                    <div className="input-row">
                      <input
                        value={form.sslCrl}
                        placeholder={t("SSL 证书吊销列表；仅记录")}
                        onChange={(event) =>
                          update("sslCrl", event.target.value)
                        }
                      />
                      <button
                        className="btn"
                        onClick={() =>
                          void browseSslFile("sslCrl", t("选择证书吊销列表"))
                        }
                      >
                        {t("浏览…")}</button>
                    </div>
                  </label>
                  <div className="form-note span-2">
                    {t("MySQL / PostgreSQL / Redis 会读取这里的设置：Redis 用 rediss://，require 不校验证书；verify_ca 在 PostgreSQL 下按 verify_identity 处理。密码套件与 CRL 当前只保存，不参与握手和校验。")}</div>
                </>
              ) : null}
              {!tlsCapable ? (
                <div className="form-note span-2">
                  {t("当前驱动不读取 SSL 配置；这些字段会保存，供支持 TLS 的驱动使用。")}</div>
              ) : null}
            </div>
          ) : null}

          {tab === "HTTP" ? (
            <div className="form-table">
              <label className="checkbox-row">
                <input
                  type="checkbox"
                  checked={form.useHttp}
                  onChange={(event) => {
                    update("useHttp", event.target.checked);
                    if (event.target.checked) update("useSsh", false);
                  }}
                />
                <span>{t("使用 HTTP 隧道")}</span>
              </label>
              {form.useHttp ? (
                <>
                  <label>
                    <span>{t("隧道地址")}</span>
                    <input
                      value={form.httpUrl}
                      placeholder={`https://example.com/${httpScriptName}`}
                      onChange={(event) =>
                        update("httpUrl", event.target.value)
                      }
                    />
                  </label>
                  <label className="checkbox-row">
                    <input
                      type="checkbox"
                      checked={form.httpCache}
                      onChange={(event) =>
                        update("httpCache", event.target.checked)
                      }
                    />
                    <span>{t("缓存请求（请求体先落临时文件再发送）")}</span>
                  </label>
                  <div className="form-note span-2">
                    {t("服务端需要部署")}{" "}{httpScriptName}{t("；地址就填这个脚本的 URL。主机 / 端口 / 用户名 / 密码会一并发给脚本，由它去连数据库。 HTTP 隧道每次请求都会新建一条数据库连接，")}<strong>{t("因此不支持事务")}</strong>{t("，也不能与 SSH 隧道同时启用。")}</div>
                </>
              ) : null}
              {!httpCapable ? (
                <div className="form-note span-2">
                  {t("当前驱动没有对应的隧道脚本；HTTP 隧道只支持 MySQL / PostgreSQL / SQLite。")}</div>
              ) : null}
            </div>
          ) : null}
        </div>

        {message ? (
          <div className={`conn-message ${message.ok ? "ok" : "bad"}`}>
            {message.text}
          </div>
        ) : null}

        <div className="modal-foot conn-foot">
          <button className="btn" onClick={() => void test()} disabled={testing}>
            {testing ? t("测试中…") : t("测试连接")}
          </button>
          <span className="spacer" />
          <button className="btn" onClick={onClose}>
            {t("取消")}</button>
          <button
            className="btn primary"
            onClick={() => void save()}
            disabled={saving}
          >
            {saving ? t("保存中…") : t("确定")}
          </button>
        </div>
      </div>
    </div>
  );
}
