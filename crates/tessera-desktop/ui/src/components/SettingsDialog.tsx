import { useEffect, useState } from "react";
import { invoke } from "../platform/core";
import { AiSettingsPanel } from "./AiSettingsPanel";
import { switchLanguage, systemUiLanguage, t } from "../i18n";
import { setEditorPrefs } from "./SqlEditor";
import {
  setConnectionTypePolicies,
  type ConnectionTypePolicy,
} from "../connectionType";
import { setNullDisplay, setRowNumbersVisible } from "../types";
import { setResultDisplay } from "../gridDisplay";

/** 结果集行数上限的可选值。工具栏下拉与设置页共用同一份。 */
export const ROW_LIMITS = [100, 1000, 5000, 20000, 100000];
/** 没有保存过设置时的行数上限，与后端 `ResultSettings::default` 保持一致。 */
export const DEFAULT_ROWS = 5000;

/** 与后端 `Settings` 对齐。 */
export type Settings = {
  version: number;
  /** 界面语言：`system` / `zh` / `en`。 */
  language: string;
  editor: {
    fontSize: number;
    fontFamily: string;
    tabSize: number;
    wordWrap: boolean;
    lineNumbers: boolean;
    highlightActiveLine: boolean;
    completionDelayMs: number;
    autoCloseBrackets: boolean;
    diagnostics: boolean;
    hover: boolean;
    /** 表名补全时的别名方式：none / plain / as。 */
    tableAliasMode: string;
    /** SQL 格式化的关键字大小写：upper / lower / preserve。 */
    sqlKeywordCase: string;
    /** 格式化时逗号位置：after / before。 */
    sqlCommaPosition: string;
    /** SELECT 列清单每项一行。 */
    sqlBreakSelectList: boolean;
    /** 多条语句之间空一行。 */
    sqlBlankLineBetweenStatements: boolean;
  };
  results: {
    maxRows: number;
    nullDisplay: string;
    showRowNumbers: boolean;
    booleanCheckbox: boolean;
    rightAlignNumbers: boolean;
    rightAlignDates: boolean;
    showWhitespace: boolean;
  };
  query: {
    confirmDestructive: boolean;
    commitMode: string;
    errorHandling: string;
    /** 单条语句的超时（秒）；0 表示不限制。 */
    statementTimeoutSec: number;
    /** 保存表数据更改前先显示将要执行的 SQL。 */
    previewTableChanges: boolean;
  };
  appearance: {
    theme: string;
    density: string;
    accentColor: string;
  };
  behavior: {
    doubleClickAction: string;
    connectionTypes: ConnectionTypePolicy[];
    dismissedConfirmations: string[];
    showTableStats: boolean;
  };
};

/** 读设置。 */
export async function loadSettings(): Promise<Settings> {
  return invoke<Settings>("settings_get");
}

/** 部分更新。 */
export async function updateSettings(patch: Partial<Settings>): Promise<Settings> {
  return invoke<Settings>("settings_update", { patch });
}

/**
 * 把主题写到 `<html data-theme>` 并同步编辑器字号/字体。
 *
 * CSS 变量在 `styles.css` 里按 `[data-theme="dark"]` 覆盖，
 * 这里只负责切换属性，不碰任何具体颜色。
 */
export function applyTheme(settings: Settings): void {
  const root = document.documentElement;
  root.dataset.theme = settings.appearance.theme === "dark" ? "dark" : "light";
  // 密度：`compact` 由样式表里的一组覆盖规则实现（行高、内边距更紧）。
  root.dataset.density =
    settings.appearance.density === "compact" ? "compact" : "comfortable";
  root.style.setProperty("--editor-font-size", `${settings.editor.fontSize}px`);
  // 字体留空要清掉旧值，否则界面还沿用上一次设置的字体。
  if (settings.editor.fontFamily.trim()) {
    root.style.setProperty("--editor-font-family", settings.editor.fontFamily);
  } else {
    root.style.removeProperty("--editor-font-family");
  }
  // 强调色只接受 `#rrggbb`（取色器给的也是这个格式）；配置文件被手改坏时
  // 退回样式表的默认值，而不是把非法颜色写进 CSS 变量。
  if (/^#[0-9a-fA-F]{6}$/.test(settings.appearance.accentColor)) {
    root.style.setProperty("--accent", settings.appearance.accentColor);
  } else {
    root.style.removeProperty("--accent");
  }
  // 网格行高是 JS 从 `--row-height` 读出来的，密度变了要通知结果网格重读。
  window.dispatchEvent(new Event("tessera-density"));
}

/**
 * 把一份完整设置应用到所有角落：主题、编辑器扩展、结果网格。
 *
 * 每个设置项都必须在这里（或各自的保存路径里）被消费——只写进配置文件、
 * 没有任何地方读取的开关，等于给用户一个改了没反应的选项。
 */
export function applySettings(settings: Settings): void {
  applyTheme(settings);
  setConnectionTypePolicies(settings.behavior.connectionTypes);
  // 设置里的字段名是 `sqlKeywordCase`，编辑器快照用的是 `keywordCase`；
  // 直接展开会把两者对不上，格式化设置看起来「保存了但没生效」。
  setEditorPrefs({
    ...settings.editor,
    keywordCase: settings.editor.sqlKeywordCase as
      | "upper"
      | "lower"
      | "preserve",
    commaPosition: settings.editor.sqlCommaPosition as "after" | "before",
    breakSelectList: settings.editor.sqlBreakSelectList,
    blankLineBetweenStatements: settings.editor.sqlBlankLineBetweenStatements,
  });
  setNullDisplay(settings.results.nullDisplay);
  setRowNumbersVisible(settings.results.showRowNumbers);
  setResultDisplay({
    booleanCheckbox: settings.results.booleanCheckbox,
    rightAlignNumbers: settings.results.rightAlignNumbers,
    rightAlignDates: settings.results.rightAlignDates,
    showWhitespace: settings.results.showWhitespace,
  });
}

type Props = {
  onClose: () => void;
  onSaved: (settings: Settings) => void;
  /** AI 设置保存后回调（它有自己的存储，不走 settings.json）。 */
  onAiSaved?: () => void;
  /** 打开时落在哪一页。 */
  initialTab?: "editor" | "results" | "query" | "appearance" | "behavior" | "ai";
};

/** 设置对话框。 */
export function SettingsDialog({ onClose, onSaved, onAiSaved, initialTab }: Props) {
  const [settings, setSettings] = useState<Settings | null>(null);
  const [tab, setTab] = useState<
    "editor" | "results" | "query" | "appearance" | "behavior" | "ai"
  >(initialTab ?? "editor");
  const [error, setError] = useState<string | null>(null);
  /** AI 助手页有未保存的修改（它必须显式保存，和其他页的即时生效不同）。 */
  const [aiDirty, setAiDirty] = useState(false);
  /** 强调色的草稿：拖动取色器时只预览，松手（失焦）才落盘。 */
  const [accentDraft, setAccentDraft] = useState<string | null>(null);

  useEffect(() => {
    void loadSettings()
      .then(setSettings)
      .catch((err) => setError(String(err)));
  }, []);

  /** 关闭前确认：AI 助手页有未保存的修改时提醒一句，避免随手点到遮罩就丢掉刚填的 Key。 */
  const requestClose = () => {
    if (aiDirty && !window.confirm(t("AI 助手设置有未保存的修改，关闭后会丢失。确定关闭吗？"))) {
      return;
    }
    onClose();
  };

  useEffect(() => {
    // 走捕获阶段并截断传播：App 的全局 Esc 是「取消正在执行的查询」，
    // 关设置对话框不应该把后台的查询也取消掉。
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      event.stopPropagation();
      requestClose();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [aiDirty, onClose]);

  /** 改一个字段：本地立即生效，同时落盘。 */
  const patch = async (next: Settings) => {
    setSettings(next);
    applyTheme(next);
    try {
      const saved = await updateSettings(next);
      onSaved(saved);
      setError(null);
    } catch (err) {
      setError(String(err));
    }
  };

  /** 恢复默认：后端重写配置文件，前端同步主题与开关。 */
  const resetAll = async () => {
    if (!window.confirm(t("把所有设置恢复成默认值？"))) return;
    try {
      const restored = await invoke<Settings>("settings_reset");
      setSettings(restored);
      applyTheme(restored);
      onSaved(restored);
      setError(null);
    } catch (err) {
      setError(String(err));
    }
  };

  if (!settings) {
    return (
      <div className="modal-mask" onMouseDown={requestClose}>
        <div className="modal settings-modal" onMouseDown={(event) => event.stopPropagation()}>
          <div className="modal-head">
            <h2>{t("设置")}</h2>
            <button className="icon-btn" onClick={requestClose} title={t("关闭")}>
              ×
            </button>
          </div>
          <div className="settings-loading">
            {error ? <div className="side-panel-error">{error}</div> : t("加载中…")}
          </div>
        </div>
      </div>
    );
  }

  const setEditor = <K extends keyof Settings["editor"]>(
    key: K,
    value: Settings["editor"][K],
  ) => void patch({ ...settings, editor: { ...settings.editor, [key]: value } });

  const setResults = <K extends keyof Settings["results"]>(
    key: K,
    value: Settings["results"][K],
  ) => void patch({ ...settings, results: { ...settings.results, [key]: value } });

  const setAppearance = <K extends keyof Settings["appearance"]>(
    key: K,
    value: Settings["appearance"][K],
  ) =>
    void patch({ ...settings, appearance: { ...settings.appearance, [key]: value } });

  const setQuery = <K extends keyof Settings["query"]>(
    key: K,
    value: Settings["query"][K],
  ) => void patch({ ...settings, query: { ...settings.query, [key]: value } });

  const setBehavior = <K extends keyof Settings["behavior"]>(
    key: K,
    value: Settings["behavior"][K],
  ) => void patch({ ...settings, behavior: { ...settings.behavior, [key]: value } });

  const accent = accentDraft ?? settings.appearance.accentColor;

  return (
    <div className="modal-mask" onMouseDown={requestClose}>
      <div
        className="modal settings-modal"
        onMouseDown={(event) => event.stopPropagation()}
      >
        <div className="modal-head">
          <h2>{t("设置")}</h2>
          <div className="side-panel-actions">
            <button
              className="btn btn-small"
              onClick={() => void resetAll()}
              title={t("把所有设置恢复成默认值")}
            >
              {t("恢复默认")}</button>
            <button className="icon-btn" onClick={requestClose} title={t("关闭")}>
              ×
            </button>
          </div>
        </div>

        <div className="settings-body">
          <div className="settings-nav">
            {(
              [
                ["editor", t("编辑器")],
                ["results", t("结果集")],
                ["query", t("查询")],
                ["appearance", t("外观")],
                ["behavior", t("行为")],
                ["ai", t("AI 助手")],
              ] as const
            ).map(([key, label]) => (
              <button
                key={key}
                className={`settings-nav-item${tab === key ? " active" : ""}`}
                onClick={() => setTab(key)}
              >
                {label}
              </button>
            ))}
          </div>

          <div className="settings-page">
            {error ? <div className="side-panel-error">{error}</div> : null}

            {tab === "editor" ? (
              <>
                <Row label={t("字号")}>
                  <input
                    type="number"
                    min={9}
                    max={28}
                    value={settings.editor.fontSize}
                    onChange={(e) =>
                      setEditor("fontSize", Math.min(28, Math.max(9, Number(e.target.value) || 13)))
                    }
                  />
                </Row>
                <Row label={t("字体")}>
                  <input
                    type="text"
                    value={settings.editor.fontFamily}
                    onChange={(e) => setEditor("fontFamily", e.target.value)}
                  />
                </Row>
                <Row label={t("缩进宽度")}>
                  <input
                    type="number"
                    min={1}
                    max={8}
                    value={settings.editor.tabSize}
                    onChange={(e) =>
                      setEditor("tabSize", Math.min(8, Math.max(1, Number(e.target.value) || 2)))
                    }
                  />
                </Row>
                <Row label={t("补全延迟 (ms)")}>
                  <input
                    type="number"
                    min={0}
                    max={1000}
                    step={25}
                    value={settings.editor.completionDelayMs}
                    onChange={(e) =>
                      setEditor(
                        "completionDelayMs",
                        Math.min(1000, Math.max(0, Number(e.target.value) || 0)),
                      )
                    }
                  />
                </Row>
                <Check
                  label={t("自动换行")}
                  checked={settings.editor.wordWrap}
                  onChange={(v) => setEditor("wordWrap", v)}
                />
                <Check
                  label={t("显示行号")}
                  checked={settings.editor.lineNumbers}
                  onChange={(v) => setEditor("lineNumbers", v)}
                />
                <Check
                  label={t("高亮当前行")}
                  checked={settings.editor.highlightActiveLine}
                  onChange={(v) => setEditor("highlightActiveLine", v)}
                />
                <Check
                  label={t("自动补全括号")}
                  checked={settings.editor.autoCloseBrackets}
                  onChange={(v) => setEditor("autoCloseBrackets", v)}
                />
                <Check
                  label={t("语法诊断")}
                  checked={settings.editor.diagnostics}
                  onChange={(v) => setEditor("diagnostics", v)}
                />
                <Check
                  label={t("悬停提示")}
                  checked={settings.editor.hover}
                  onChange={(v) => setEditor("hover", v)}
                />
                <Row label={t("表名补全时")}>
                  <select
                    value={settings.editor.tableAliasMode}
                    onChange={(e) => setEditor("tableAliasMode", e.target.value)}
                  >
                    <option value="plain">{t("追加别名")}</option>
                    <option value="as">{t("追加 AS 别名")}</option>
                    <option value="none">{t("不加别名")}</option>
                  </select>
                </Row>
                <Row label={t("格式化关键字")}>
                  <select
                    value={settings.editor.sqlKeywordCase}
                    onChange={(e) => setEditor("sqlKeywordCase", e.target.value)}
                  >
                    <option value="upper">{t("大写")}</option>
                    <option value="lower">{t("小写")}</option>
                    <option value="preserve">{t("保持原样")}</option>
                  </select>
                </Row>
                <Check
                  label={t("SELECT 列清单每项一行")}
                  checked={settings.editor.sqlBreakSelectList}
                  onChange={(v) => setEditor("sqlBreakSelectList", v)}
                />
                <Check
                  label={t("语句之间空一行")}
                  checked={settings.editor.sqlBlankLineBetweenStatements}
                  onChange={(v) =>
                    setEditor("sqlBlankLineBetweenStatements", v)
                  }
                />
                <Row label={t("格式化逗号")}>
                  <select
                    value={settings.editor.sqlCommaPosition}
                    onChange={(e) =>
                      setEditor("sqlCommaPosition", e.target.value)
                    }
                  >
                    <option value="after">{t("放在行尾")}</option>
                    <option value="before">{t("放在行首")}</option>
                  </select>
                </Row>
                <div className="settings-note">
                  {t("格式化（Ctrl+Shift+F）会按这里的设置调整关键字大小写与 SELECT 列清单的逗号位置。")}</div>
              </>
            ) : null}

            {tab === "results" ? (
              <>
                <Row label={t("默认行数上限")}>
                  <select
                    value={settings.results.maxRows}
                    onChange={(e) => setResults("maxRows", Number(e.target.value))}
                  >
                    {ROW_LIMITS.map((limit) => (
                      <option key={limit} value={limit}>
                        {limit.toLocaleString()}
                      </option>
                    ))}
                  </select>
                </Row>
                <div className="settings-note">
                  {t("这是安全上限：SQL 没写 LIMIT 时也不会一次拉回超过这个行数；超出部分会被截断，并在结果下方提示。")}</div>
                <Row label={t("NULL 显示为")}>
                  <input
                    type="text"
                    value={settings.results.nullDisplay}
                    onChange={(e) => setResults("nullDisplay", e.target.value)}
                    placeholder={t("留空则不显示任何文字")}
                  />
                </Row>
                <div className="settings-note">
                  {t("只影响屏幕显示；复制与导出文件里仍然写")}<code>NULL</code>。
                </div>
                <Check
                  label={t("显示行号列")}
                  checked={settings.results.showRowNumbers}
                  onChange={(v) => setResults("showRowNumbers", v)}
                />
                <Check
                  label={t("布尔值显示为勾选框")}
                  checked={settings.results.booleanCheckbox}
                  onChange={(v) => setResults("booleanCheckbox", v)}
                />
                <Check
                  label={t("数字右对齐")}
                  checked={settings.results.rightAlignNumbers}
                  onChange={(v) => setResults("rightAlignNumbers", v)}
                />
                <Check
                  label={t("日期时间右对齐")}
                  checked={settings.results.rightAlignDates}
                  onChange={(v) => setResults("rightAlignDates", v)}
                />
                <Check
                  label={t("显示空白字符（空格 / 制表 / 换行）")}
                  checked={settings.results.showWhitespace}
                  onChange={(v) => setResults("showWhitespace", v)}
                />
                <div className="settings-note">
                  {t("空白字符只影响屏幕显示，复制与导出仍是原值。")}</div>
              </>
            ) : null}

            {tab === "query" ? (
              <>
                <Check
                  label={t("执行危险语句前二次确认")}
                  checked={settings.query.confirmDestructive}
                  onChange={(v) => setQuery("confirmDestructive", v)}
                />
                <div className="settings-note">
                  {t("危险语句指")}<code>DROP</code> / <code>TRUNCATE</code>{t("，以及不带")}{" "}
                  <code>WHERE</code> {t("条件的")}<code>UPDATE</code> / <code>DELETE</code>。
                </div>
                <Row label={t("提交策略")}>
                  <select
                    value={settings.query.commitMode}
                    onChange={(e) => setQuery("commitMode", e.target.value)}
                  >
                    <option value="autocommit">{t("自动提交")}</option>
                    <option value="noCommit">{t("不自动提交")}</option>
                  </select>
                </Row>
                <div className="settings-note">
                  {t("选「不自动提交」时，执行前会先开启事务，改动要手动提交或回滚。 在连接属性里关掉「自动提交」也有同样的效果。")}</div>
                <Row label={t("出错处理")}>
                  <select
                    value={settings.query.errorHandling}
                    onChange={(e) => setQuery("errorHandling", e.target.value)}
                  >
                    <option value="ask">{t("每次询问")}</option>
                    <option value="stopRollback">{t("停止并回滚")}</option>
                    <option value="stopCommit">{t("停止并提交")}</option>
                    <option value="ignore">{t("忽略错误继续")}</option>
                  </select>
                </Row>
                <div className="settings-note">
                  {t("「停止并回滚 / 停止并提交」只在不自动提交时才有区别： 自动提交模式下每条语句执行完就已经生效，没有可回滚的内容。")}</div>
                <Check
                  label={t("保存数据修改前预览 SQL")}
                  checked={settings.query.previewTableChanges}
                  onChange={(v) => setQuery("previewTableChanges", v)}
                />
                <Row label={t("语句超时（秒）")}>
                  <input
                    type="number"
                    min={0}
                    value={settings.query.statementTimeoutSec}
                    onChange={(e) =>
                      setQuery(
                        "statementTimeoutSec",
                        Math.max(0, Number(e.target.value) || 0),
                      )
                    }
                  />
                </Row>
                <div className="settings-note">
                  {t("0 表示不限制。超时只对编辑器里的执行生效：PostgreSQL、MySQL、SQLite 会中断正在执行的语句，其他驱动没有原生取消能力，不受限制。")}</div>
              </>
            ) : null}

            {tab === "appearance" ? (
              <>
                <Row label={t("界面语言")}>
                  <select
                    value={settings.language}
                    onChange={(e) =>
                      void switchLanguage(e.target.value as "system" | "zh" | "en")
                    }
                  >
                    <option value="system">
                      {t("跟随系统（")}{systemUiLanguage() === "zh" ? t("中文") : "English"}）
                    </option>
                    <option value="zh">{t("中文")}</option>
                    <option value="en">English</option>
                  </select>
                </Row>
                <Row label={t("主题")}>
                  <select
                    value={settings.appearance.theme}
                    onChange={(e) => setAppearance("theme", e.target.value)}
                  >
                    <option value="light">{t("浅色")}</option>
                    <option value="dark">{t("深色")}</option>
                  </select>
                </Row>
                <Row label={t("密度")}>
                  <select
                    value={settings.appearance.density}
                    onChange={(e) => setAppearance("density", e.target.value)}
                  >
                    <option value="comfortable">{t("舒适")}</option>
                    <option value="compact">{t("紧凑")}</option>
                  </select>
                </Row>
                <Row label={t("强调色")}>
                  <input
                    type="color"
                    value={accent}
                    onChange={(e) => {
                      // 拖动取色器时只预览，松手（失焦）才落盘。
                      setAccentDraft(e.target.value);
                      applyTheme({
                        ...settings,
                        appearance: { ...settings.appearance, accentColor: e.target.value },
                      });
                    }}
                    onBlur={() => {
                      if (accentDraft === null) return;
                      setAccentDraft(null);
                      setAppearance("accentColor", accentDraft);
                    }}
                  />
                </Row>
              </>
            ) : null}

            {tab === "behavior" ? (
              <>
                <Row label={t("日志")}>
                  <button
                    className="btn btn-small"
                    onClick={() => {
                      void invoke<string>("open_log_folder").catch((error) =>
                        setError(String(error)),
                      );
                    }}
                  >
                    {t("打开日志文件夹")}
                  </button>
                </Row>
                <Row label={t("双击对象列表里的表")}>
                  <select
                    value={settings.behavior.doubleClickAction}
                    onChange={(e) => setBehavior("doubleClickAction", e.target.value)}
                  >
                    <option value="openData">{t("打开数据")}</option>
                    <option value="openDesign">{t("打开表设计")}</option>
                    <option value="none">{t("不动作")}</option>
                  </select>
                </Row>
                <Check
                  label={t("对象列表显示表大小与行数")}
                  checked={settings.behavior.showTableStats}
                  onChange={(value) => setBehavior("showTableStats", value)}
                />
                <div className="settings-section-title">{t("连接类型策略")}</div>
                {settings.behavior.connectionTypes.map((policy, index) => {
                  const updatePolicy = (patch: Partial<ConnectionTypePolicy>) =>
                    setBehavior(
                      "connectionTypes",
                      settings.behavior.connectionTypes.map((item, at) =>
                        at === index ? { ...item, ...patch } : item,
                      ),
                    );
                  return (
                    <div key={policy.id} className="conn-type-policy">
                      <input
                        className="conn-type-name"
                        value={policy.label}
                        onChange={(event) =>
                          updatePolicy({ label: event.target.value })
                        }
                      />
                      <input
                        type="color"
                        value={policy.color}
                        onChange={(event) =>
                          updatePolicy({ color: event.target.value })
                        }
                      />
                      <label className="search-check">
                        <input
                          type="checkbox"
                          checked={policy.autoCommit}
                          onChange={(event) =>
                            updatePolicy({ autoCommit: event.target.checked })
                          }
                        />
                        {t("默认自动提交")}
                      </label>
                      <label className="search-check">
                        <input
                          type="checkbox"
                          checked={
                            policy.confirmNonQuery || policy.id === "prod"
                          }
                          disabled={policy.id === "prod"}
                          onChange={(event) =>
                            updatePolicy({
                              confirmNonQuery: event.target.checked,
                            })
                          }
                        />
                        {t("执行非查询语句前确认")}
                      </label>
                      <label className="search-check">
                        <input
                          type="checkbox"
                          checked={policy.confirmSave}
                          onChange={(event) =>
                            updatePolicy({ confirmSave: event.target.checked })
                          }
                        />
                        {t("保存数据修改前确认")}
                      </label>
                      {policy.id !== "dev" &&
                      policy.id !== "test" &&
                      policy.id !== "prod" ? (
                        <button
                          className="link-btn danger"
                          onClick={() =>
                            setBehavior(
                              "connectionTypes",
                              settings.behavior.connectionTypes.filter(
                                (_, at) => at !== index,
                              ),
                            )
                          }
                        >
                          {t("删除")}
                        </button>
                      ) : null}
                    </div>
                  );
                })}
                <button
                  className="btn btn-small"
                  onClick={() =>
                    setBehavior("connectionTypes", [
                      ...settings.behavior.connectionTypes,
                      {
                        id: `custom_${Date.now()}`,
                        label: t("自定义"),
                        color: "#6b7280",
                        autoCommit: true,
                        confirmNonQuery: false,
                        confirmSave: false,
                      },
                    ])
                  }
                >
                  {t("＋ 新增连接类型")}
                </button>
                <div className="settings-section-title">{t("已关闭的确认")}</div>
                {settings.behavior.dismissedConfirmations.length === 0 ? (
                  <div className="settings-note">{t("没有关闭的确认")}</div>
                ) : (
                  settings.behavior.dismissedConfirmations.map((id) => (
                    <div key={id} className="hidden-object-row">
                      <span>{id}</span>
                      <button
                        className="link-btn"
                        onClick={() =>
                          setBehavior(
                            "dismissedConfirmations",
                            settings.behavior.dismissedConfirmations.filter(
                              (item) => item !== id,
                            ),
                          )
                        }
                      >
                        {t("恢复为每次询问")}
                      </button>
                    </div>
                  ))
                )}
              </>
            ) : null}

            {/* AI 助手页始终保持挂载：它有「未保存的修改」这一份本地状态，
                按其他页的方式随页签卸载，会让用户切一下页签就丢掉刚填的内容。 */}
            <div hidden={tab !== "ai"}>
              <AiSettingsPanel
                onSaved={() => onAiSaved?.()}
                onDirtyChange={setAiDirty}
              />
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}

function Row({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <label className="settings-row">
      <span className="settings-label">{label}</span>
      <span className="settings-control">{children}</span>
    </label>
  );
}

function Check({
  label,
  checked,
  onChange,
}: {
  label: string;
  checked: boolean;
  onChange: (value: boolean) => void;
}) {
  return (
    <label className="settings-row settings-check">
      <input
        type="checkbox"
        checked={checked}
        onChange={(event) => onChange(event.target.checked)}
      />
      <span>{label}</span>
    </label>
  );
}
