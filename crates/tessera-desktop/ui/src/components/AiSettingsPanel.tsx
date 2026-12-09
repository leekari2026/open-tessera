import { useEffect, useState } from "react";
import { api } from "../api";
import { loadAiSettings } from "../aiStore";
import type { AiSettings } from "../ai";
import { t } from "../i18n";

type Props = {
  /** 保存成功后通知外层刷新快照。 */
  onSaved: (settings: AiSettings) => void;
  /** 「是否有未保存的修改」变化时通知外层，外层据此在关闭前提醒。 */
  onDirtyChange?: (dirty: boolean) => void;
};

/** 常见的 OpenAI 兼容端点，选中后自动填地址与模型。 */
const PRESETS: { label: string; baseUrl: string; model: string }[] = [
  { label: "OpenAI", baseUrl: "https://api.openai.com/v1", model: "gpt-4o-mini" },
  { label: "DeepSeek", baseUrl: "https://api.deepseek.com/v1", model: "deepseek-chat" },
  {
    label: t("通义千问"),
    baseUrl: "https://dashscope.aliyuncs.com/compatible-mode/v1",
    model: "qwen-plus",
  },
  { label: "Moonshot", baseUrl: "https://api.moonshot.cn/v1", model: "moonshot-v1-8k" },
  { label: t("智谱 GLM"), baseUrl: "https://open.bigmodel.cn/api/paas/v4", model: "glm-4-flash" },
  { label: t("Ollama（本地）"), baseUrl: "http://127.0.0.1:11434/v1", model: "qwen2.5-coder" },
  { label: t("LM Studio（本地）"), baseUrl: "http://127.0.0.1:1234/v1", model: "local-model" },
];

/**
 * AI 助手设置面板。
 *
 * 只渲染表单本身，不套弹窗外壳，供主设置对话框的「AI 助手」页内嵌。
 * 与其它页签不同，这里必须显式保存：API Key 的「留空即不改」语义
 * 没法用逐字段落盘表达。
 */
export function AiSettingsPanel({ onSaved, onDirtyChange }: Props) {
  const [loading, setLoading] = useState(true);
  const [baseUrl, setBaseUrl] = useState("");
  const [model, setModel] = useState("");
  const [apiKey, setApiKey] = useState("");
  const [timeoutSecs, setTimeoutSecs] = useState(120);
  const [contextTokens, setContextTokens] = useState(6000);
  const [sendComments, setSendComments] = useState(true);
  const [sendTypes, setSendTypes] = useState(true);
  const [sendForeignKeys, setSendForeignKeys] = useState(true);
  const [sendIndexes, setSendIndexes] = useState(false);
  const [enabled, setEnabled] = useState(true);
  const [extraInstructions, setExtraInstructions] = useState("");
  const [profileId, setProfileId] = useState<string | null>(null);
  const [profileName, setProfileName] = useState("默认");
  const [snapshot, setSnapshot] = useState<AiSettings | null>(null);
  const [testing, setTesting] = useState(false);
  const [message, setMessage] = useState<{ ok: boolean; text: string } | null>(null);

  /** 表单与已保存快照是否一致。API Key 输入框非空即算有修改。 */
  const dirty =
    snapshot !== null &&
    (baseUrl !== snapshot.baseUrl ||
      model !== snapshot.model ||
      apiKey.trim() !== "" ||
      timeoutSecs !== snapshot.timeoutSecs ||
      contextTokens !== snapshot.contextTokens ||
      sendComments !== snapshot.sendComments ||
      sendTypes !== snapshot.sendTypes ||
      sendForeignKeys !== snapshot.sendForeignKeys ||
      sendIndexes !== snapshot.sendIndexes ||
      enabled !== snapshot.enabled ||
      extraInstructions !== snapshot.extraInstructions);

  useEffect(() => {
    onDirtyChange?.(dirty);
  }, [dirty, onDirtyChange]);

  /** 保存后以返回值为准：后端会裁掉首尾空白并把数值夹到合法区间。 */
  const adopt = (settings: AiSettings) => {
    setSnapshot(settings);
    setBaseUrl(settings.baseUrl);
    setModel(settings.model);
    setTimeoutSecs(settings.timeoutSecs);
    setContextTokens(settings.contextTokens);
    setSendComments(settings.sendComments);
    setSendTypes(settings.sendTypes);
    setSendForeignKeys(settings.sendForeignKeys);
    setSendIndexes(settings.sendIndexes);
    setEnabled(settings.enabled);
    setExtraInstructions(settings.extraInstructions);
    onSaved(settings);
  };

  useEffect(() => {
    void api
      .aiSettings()
      .then((settings) => {
        setSnapshot(settings);
        setBaseUrl(settings.baseUrl);
        setModel(settings.model);
        setTimeoutSecs(settings.timeoutSecs);
        setContextTokens(settings.contextTokens);
        setSendComments(settings.sendComments);
        setSendTypes(settings.sendTypes);
        setSendForeignKeys(settings.sendForeignKeys);
        setSendIndexes(settings.sendIndexes);
        setEnabled(settings.enabled);
        setExtraInstructions(settings.extraInstructions);
        const active =
          settings.profiles.find((profile) => profile.id === profileId) ??
          settings.profiles.find((profile) => profile.id === settings.defaultProfileId) ??
          settings.profiles[0];
        if (active && !profileId) {
          setProfileId(active.id);
          // 名字也要带上：否则保存时用默认名把用户改过的配置档名字覆盖掉。
          setProfileName(active.name);
        }
      })
      .catch((error) => setMessage({ ok: false, text: String(error) }))
      .finally(() => setLoading(false));
  }, []);

  async function save() {
    setMessage(null);
    try {
      // 空输入表示「不改已保存的 Key」；要清除得显式点「清除」。
      const selected = profileId ?? snapshot?.defaultProfileId;
      await api.aiSaveProfile({
        id: selected,
        name: profileName.trim() || t("默认"),
        baseUrl,
        model,
        apiKey: apiKey.trim() ? apiKey.trim() : null,
        timeoutSecs,
      });
      const settings = await api.saveAiSettings({
        baseUrl,
        model,
        apiKey: apiKey.trim() ? apiKey.trim() : null,
        timeoutSecs,
        contextTokens,
        sendComments,
        sendTypes,
        sendForeignKeys,
        sendIndexes,
        enabled,
        extraInstructions,
      });
      adopt(settings);
      setApiKey("");
      setMessage({ ok: true, text: t("已保存") });
    } catch (error) {
      setMessage({ ok: false, text: String(error) });
    }
  }

  async function clearKey() {
    setMessage(null);
    try {
      // 聊天实际用的是配置档里的 Key：只清旧的顶层字段，用户以为删掉
      // 的 Key 仍留在磁盘上、也仍在使用。
      const selected = profileId ?? snapshot?.defaultProfileId;
      const active = snapshot?.profiles.find((profile) => profile.id === selected);
      if (selected) {
        await api.aiSaveProfile({
          id: selected,
          name: profileName.trim() || active?.name || t("默认"),
          baseUrl,
          model,
          apiKey: "",
          timeoutSecs,
        });
      }
      const settings = await api.saveAiSettings({
        baseUrl,
        model,
        apiKey: "",
        timeoutSecs,
        contextTokens,
        sendComments,
        sendTypes,
        sendForeignKeys,
        sendIndexes,
        enabled,
        extraInstructions,
      });
      adopt(settings);
      setApiKey("");
      setMessage({ ok: true, text: t("已清除 API Key") });
    } catch (error) {
      setMessage({ ok: false, text: String(error) });
    }
  }

  async function test() {
    setTesting(true);
    setMessage(null);
    try {
      const result = await api.aiTest(
        baseUrl,
        model,
        apiKey.trim() ? apiKey.trim() : null,
      );
      setMessage({ ok: true, text: result });
    } catch (error) {
      setMessage({ ok: false, text: String(error) });
    } finally {
      setTesting(false);
    }
  }

  if (loading) {
    return <div className="settings-note">{t("读取中…")}</div>;
  }

  return (
    <div className="ai-settings-panel">
      <label className="ai-field">
        <span>{t("预设")}</span>
        <select
          value=""
          onChange={(event) => {
            const preset = PRESETS.find((item) => item.label === event.target.value);
            if (preset) {
              setBaseUrl(preset.baseUrl);
              setModel(preset.model);
            }
          }}
        >
          <option value="">{t("选择常见服务（可选）")}</option>
          {PRESETS.map((preset) => (
            <option key={preset.label} value={preset.label}>
              {preset.label}
            </option>
          ))}
        </select>
      </label>

      <label className="ai-field">
        <span>{t("接口地址")}</span>
        <input
          value={baseUrl}
          onChange={(event) => setBaseUrl(event.target.value)}
          placeholder="https://api.openai.com/v1"
          spellCheck={false}
        />
        <em>
          {t("任意 OpenAI 兼容地址。填到")}<code>/v1</code> {t("会自动补")}<code>/chat/completions</code>{t("，直接粘完整端点也可以")}</em>
      </label>

      <label className="ai-field">
        <span>{t("模型")}</span>
        <input
          value={model}
          onChange={(event) => setModel(event.target.value)}
          placeholder="gpt-4o-mini"
          spellCheck={false}
        />
      </label>

      <label className="ai-field">
        <span>API Key</span>
        <input
          type="password"
          value={apiKey}
          onChange={(event) => setApiKey(event.target.value)}
          placeholder={snapshot?.hasApiKey ? t("已保存，留空表示不修改") : "sk-…"}
          spellCheck={false}
          autoComplete="off"
        />
        <em>
          {snapshot?.keyFromEnv
            ? t("当前 Key 来自环境变量 TESSERA_AI_API_KEY")
            : t("用 Windows DPAPI 加密后保存到本机，不会写进连接配置")}
        </em>
      </label>

      <div className="ai-field-row">
        <label className="ai-field">
          <span>{t("超时（秒）")}</span>
          <input
            type="number"
            min={5}
            max={600}
            value={timeoutSecs}
            onChange={(event) => setTimeoutSecs(Number(event.target.value))}
          />
        </label>
        <label className="ai-field">
          <span>{t("上下文 token 预算")}</span>
          <input
            type="number"
            min={500}
            max={200000}
            step={500}
            value={contextTokens}
            onChange={(event) => setContextTokens(Number(event.target.value))}
          />
        </label>
      </div>

      {snapshot && snapshot.profiles.length > 0 ? (
        <div className="ai-profile-row">
          <label className="ai-field">
            <span>{t("配置档")}</span>
            <select
              value={profileId ?? snapshot.defaultProfileId}
              onChange={(event) => {
                const id = event.target.value;
                setProfileId(id);
                const profile = snapshot.profiles.find((item) => item.id === id);
                if (profile) {
                  setBaseUrl(profile.baseUrl);
                  setModel(profile.model);
                  setProfileName(profile.name);
                  setTimeoutSecs(profile.timeoutSecs);
                  setApiKey("");
                }
              }}
            >
              {snapshot.profiles.map((profile) => (
                <option key={profile.id} value={profile.id}>
                  {profile.name}
                  {profile.id === snapshot.defaultProfileId ? t("（默认）") : ""}
                </option>
              ))}
            </select>
          </label>
          <button
            className="btn btn-small"
            onClick={async () => {
              const name = window.prompt(t("配置档名称"), t("新配置"));
              if (!name) return;
              await api.aiSaveProfile({
                name,
                baseUrl,
                model,
                apiKey: apiKey.trim() ? apiKey.trim() : null,
                timeoutSecs,
              });
              loadAiSettings();
              setMessage({ ok: true, text: t("已创建配置档") });
            }}
          >
            {t("＋ 新建配置档")}
          </button>
          <button
            className="btn btn-small"
            onClick={async () => {
              const id = profileId ?? snapshot.defaultProfileId;
              if (!window.confirm(t("删除配置档「{0}」？使用它的连接会改用默认配置。", { 0: profileName }))) return;
              await api.aiDeleteProfile(id);
              loadAiSettings();
            }}
          >
            {t("删除")}
          </button>
          <button
            className="btn btn-small"
            onClick={async () => {
              await api.aiSetDefaultProfile(profileId ?? snapshot.defaultProfileId);
              loadAiSettings();
              setMessage({ ok: true, text: t("已设为默认配置档") });
            }}
          >
            {t("设为默认")}
          </button>
        </div>
      ) : null}
      <label className="ai-field">
        <span>{t("名称")}</span>
        <input
          value={profileName}
          onChange={(event) => setProfileName(event.target.value)}
        />
      </label>
      <label className="ai-check">
        <input
          type="checkbox"
          checked={enabled}
          onChange={(event) => setEnabled(event.target.checked)}
        />
        <span>{t("启用 AI 助手（关闭后隐藏所有 AI 入口）")}</span>
      </label>
      <label className="ai-check">
        <input
          type="checkbox"
          checked={sendComments}
          onChange={(event) => setSendComments(event.target.checked)}
        />
        <span>{t("把表与列的注释一起发给模型（有助于理解业务含义）")}</span>
      </label>
      <label className="ai-check">
        <input
          type="checkbox"
          checked={sendTypes}
          onChange={(event) => setSendTypes(event.target.checked)}
        />
        <span>{t("发送列类型")}</span>
      </label>
      <label className="ai-check">
        <input
          type="checkbox"
          checked={sendForeignKeys}
          onChange={(event) => setSendForeignKeys(event.target.checked)}
        />
        <span>{t("发送外键关系")}</span>
      </label>
      <label className="ai-check">
        <input
          type="checkbox"
          checked={sendIndexes}
          onChange={(event) => setSendIndexes(event.target.checked)}
        />
        <span>{t("发送索引")}</span>
      </label>
      <label className="ai-field">
        <span>{t("附加指令")}</span>
        <textarea
          rows={4}
          value={extraInstructions}
          placeholder={t("例如：生成的 SQL 不要使用 SELECT *")}
          onChange={(event) => setExtraInstructions(event.target.value)}
        />
      </label>

      {message ? (
        <div className={`ai-settings-message${message.ok ? " ok" : ""}`}>
          {message.text}
        </div>
      ) : null}

      <p className="ai-privacy">
        {t("只会发送表名、列名、类型、主键和注释，以及你输入的 SQL 与问题； 不会发送连接地址、用户名或密码。")}</p>

      <div className="ai-settings-actions">
        {snapshot?.hasApiKey ? (
          <button className="btn btn-small" onClick={() => void clearKey()}>
            {t("清除 Key")}</button>
        ) : null}
        <span className="spacer" />
        <button
          className="btn btn-small"
          onClick={() => void test()}
          disabled={testing}
        >
          {testing ? t("测试中…") : t("测试连接")}
        </button>
        <button className="btn btn-small primary" onClick={() => void save()}>
          {t("保存")}</button>
      </div>

      {snapshot ? (
        <div className="ai-settings-path" title={snapshot.path}>
          {t("配置：")}{snapshot.path}
        </div>
      ) : null}
    </div>
  );
}