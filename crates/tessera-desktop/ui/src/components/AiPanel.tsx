import { useEffect, useMemo, useRef, useState } from "react";
import {
  AI_TASKS,
  sqlForInsert,
  tablesForRequest,
  taskMeta,
  toolDetail,
  toolGroupSummary,
  toolLabel,
  toolTitle,
  validateRequest,
  type AiReply,
  type AiResultContext,
  type AiTask,
} from "../ai";
import {
  cancelAi,
  loadAiSettings,
  resetConversation,
  sendAiMessage,
  useAiConversation,
  useAiSettings,
  type AiAssistantMessage,
  type AiToolCard,
} from "../aiStore";
import { api } from "../api";
import type { TableCatalog } from "../types";
import { Markdown } from "./Markdown";
import { Icon } from "./Icon";
import { t } from "../i18n";

/** 与后端的本地端点判断保持一致：这些地址不要求 API Key。 */
function isLocalEndpoint(url: string): boolean {
  const rest = url.includes("://") ? url.split("://")[1] ?? "" : url;
  const authority = rest.split("/")[0] ?? "";
  const host = authority.startsWith("[")
    ? authority.slice(1, authority.indexOf("]"))
    : authority.split(":")[0] ?? "";
  return ["localhost", "127.0.0.1", "::1", "0.0.0.0"].includes(host.toLowerCase());
}

type Props = {
  /** 对话归属的连接；工具在这条连接的会话上执行。 */
  connId: string;
  /** 连接的配置 id：用于记住「是否同意发送表结构」。 */
  connProfileId: string;
  /** 当前查询标签页的驱动，决定方言。 */
  driver: string;
  /** 当前标签页的目标库。 */
  namespace: string | null;
  /** 编辑器里的 SQL。 */
  sql: string;
  /** 最近一次执行失败的原因（「修复」模式的默认输入）。 */
  lastError?: string | null;
  /** 该库的结构目录；为空时模型通过工具自己查。 */
  catalog: TableCatalog[];
  /** 当前结果集的行列元数据；不含单元格内容。 */
  resultContext?: AiResultContext | null;
  /** 把生成的 SQL 插到编辑器光标处。 */
  onInsert: (sql: string) => void;
  /** 用生成的 SQL 替换编辑器全文。 */
  onReplace: (sql: string) => void;
  /** 直接运行生成的 SQL（仍走危险语句确认）。 */
  onRun: (sql: string) => void;
  onOpenSettings: () => void;
  onClose: () => void;
};

/**
 * AI 助手面板：多轮对话。
 *
 * 布局参考主流 AI 助手：顶部是模型和会话操作，中间是对话流，
 * 底部是一体化输入区（意图切换 + 输入 + 发送/停止），SQL 代码块可以直接
 * 插入编辑器或运行。
 *
 * 模型可以查看表结构、执行只读查询；每条查询执行前都会弹确认框（见 `AiConfirmDialog`），
 * 生成的 SQL 只回编辑器，由用户自己运行。请求异常中断时后端会自动重试，
 * 界面上显示重试进度；全部失败后气泡里提供手动「重试」。
 *
 * 对话内容存在 `aiStore` 里，关掉面板再打开不会丢。
 */
export function AiPanel({
  connId,
  connProfileId,
  driver,
  namespace,
  sql,
  lastError,
  catalog,
  resultContext,
  onInsert,
  onReplace,
  onRun,
  onOpenSettings,
  onClose,
}: Props) {
  const conversation = useAiConversation(connId);
  const settings = useAiSettings();
  const [task, setTask] = useState<AiTask>("generate");
  const [question, setQuestion] = useState("");
  /** 选中的表；空集合表示全部告诉模型。 */
  const [selectedTables, setSelectedTables] = useState<Set<string>>(new Set());
  const [showTables, setShowTables] = useState(false);
  const [tableFilter, setTableFilter] = useState("");
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const inputRef = useRef<HTMLTextAreaElement | null>(null);
  /** 用户停留在底部时才自动跟随新内容；向上翻看历史时不打扰。 */
  const stickToBottom = useRef(true);

  useEffect(() => {
    loadAiSettings();
  }, []);

  // 切换到「修复」时，把最近的报错带进输入框。
  useEffect(() => {
    if (task === "fix" && lastError && !question.trim()) {
      setQuestion(lastError);
    }
    // 只在报错变化时补一次，不覆盖用户已经写的内容。
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [lastError, task]);

  // 新内容到达时贴底滚动。
  useEffect(() => {
    const node = scrollRef.current;
    if (!node || !stickToBottom.current) return;
    node.scrollTop = node.scrollHeight;
  }, [conversation.messages]);

  // 输入框随内容长高，最高到 7 行左右。
  useEffect(() => {
    const node = inputRef.current;
    if (!node) return;
    node.style.height = "auto";
    node.style.height = `${Math.min(node.scrollHeight, 168)}px`;
  }, [question]);

  const meta = taskMeta(task);
  const tables = useMemo(() => {
    const keyword = tableFilter.trim().toLowerCase();
    if (!keyword) return catalog;
    return catalog.filter((table) => table.name.toLowerCase().includes(keyword));
  }, [catalog, tableFilter]);

  const blocked = validateRequest(task, sql, question);
  // 本地推理服务（Ollama / LM Studio）不需要 Key；只看旧的顶层
  // hasApiKey 会让这类配置永远无法发送。
  const configured =
    Boolean(settings?.hasApiKey) ||
    Boolean(
      settings?.profiles?.some(
        (profile) => profile.hasApiKey || isLocalEndpoint(profile.baseUrl),
      ),
    );
  const running = conversation.running;

  const activeProfile = settings?.profiles.find(
    (profile) => profile.id === settings.connectionProfiles[connProfileId],
  );
  // 后端选配置档的顺序：连接指定的 → 默认 → 第一个。
  const fallbackProfile =
    settings?.profiles.find((profile) => profile.id === settings.defaultProfileId) ??
    settings?.profiles[0];
  const modelLabel =
    activeProfile?.model || fallbackProfile?.model || settings?.model || t("未配置模型");

  async function send(options?: {
    task?: AiTask;
    message?: string;
    /** 重试失败的那一轮：复用上一条用户消息，不再重复显示。 */
    reuseUserMessage?: boolean;
  }) {
    const activeTask = options?.task ?? task;
    const activeMeta = taskMeta(activeTask);
    const draft = options?.message ?? question;
    const activeBlocked = validateRequest(activeTask, sql, draft);
    if (running || activeBlocked) return;
    if (!configured) {
      onOpenSettings();
      return;
    }
    // 解释 / 优化允许不填问题，气泡里要有可读的标题，而不是输入框的占位提示。
    const message =
      draft.trim() ||
      (activeTask === "explain" || activeTask === "optimize"
        ? t("{0}这段 SQL", { 0: activeMeta.label })
        : "");
    if (!message) return;
    // 发送后立刻清空输入框：内容已经进对话流了，留在框里会让人以为没发出去。
    setQuestion("");
    stickToBottom.current = true;
    let tables = tablesForRequest(catalog, selectedTables);
    let allowSchema = Boolean(
      settings && settings.schemaConfirmed.includes(connProfileId),
    );
    if (!allowSchema) {
      const agreed = window.confirm(
        t("首次使用 AI 助手会把表名、列名和类型发送给模型服务商，继续吗？拒绝后本次不发送表结构。"),
      );
      if (agreed) {
        allowSchema = true;
        await api.confirmAiSchema(connId);
        loadAiSettings();
      } else {
        allowSchema = false;
        tables = [];
      }
    }
    await sendAiMessage({
      connId,
      namespace,
      driver,
      task: activeTask,
      sql,
      message,
      allowSchema,
      tables,
      result: resultContext ?? undefined,
      reuseUserMessage: options?.reuseUserMessage,
    });
  }

  /** 一键执行面板上方的快捷动作；固定用当前编辑器里的 SQL / 报错。 */
  function quickSend(nextTask: AiTask) {
    setTask(nextTask);
    const message =
      nextTask === "fix" ? (lastError ?? "") : "";
    void send({ task: nextTask, message });
  }

  /** 重试：沿用上一条用户消息和当前编辑器上下文，重新生成失败的那一轮。 */
  function retryLast() {
    if (running) return;
    const lastUser = [...conversation.messages]
      .reverse()
      .find((message) => message.role === "user");
    if (!lastUser) return;
    void send({
      task: lastUser.task,
      message: lastUser.text,
      reuseUserMessage: true,
    });
  }

  /** 建议问题：只填入输入框，让用户改完再发。 */
  function draftSuggestion(text: string) {
    setTask("generate");
    setQuestion(text);
    inputRef.current?.focus();
  }

  function newConversation() {
    if (running) return;
    resetConversation(connId);
  }

  function handleScroll() {
    const node = scrollRef.current;
    if (!node) return;
    stickToBottom.current =
      node.scrollHeight - node.scrollTop - node.clientHeight < 48;
  }

  /** 插入编辑器；给出来源问题时带一行注释，方便回看这段 SQL 的由来。 */
  function insertSql(code: string, question?: string) {
    onInsert(
      question
        ? sqlForInsert({ explanation: "", sql: code, allSql: code }, question)
        : code,
    );
  }

  /** 某条助手回复对应的用户问题（用于插入时的来源注释）。 */
  function questionBefore(index: number): string {
    return (
      [...conversation.messages.slice(0, index)]
        .reverse()
        .find((message) => message.role === "user")?.text ?? ""
    );
  }

  function runReply(reply: AiReply) {
    const code = reply.allSql || reply.sql;
    if (code.trim()) onRun(code);
  }

  return (
    <div className="side-panel ai-panel">
      <header className="ai-head">
        <div className="ai-brand">
          <span className="ai-brand-mark" aria-hidden="true">
            <Icon name="ai" size={15} />
          </span>
          <div className="ai-brand-text">
            <strong className="ai-brand-title">
              {t("AI 助手")}
              {running ? <span className="ai-running-dot" title={t("生成中…")} /> : null}
            </strong>
            {settings && settings.profiles.length > 0 ? (
              <select
                className="ai-model-select"
                value={settings.connectionProfiles[connProfileId] ?? ""}
                title={t("选择这条连接使用的模型配置档")}
                onChange={(event) => {
                  void api
                    .aiAssignProfile(connId, event.target.value || null)
                    .then(() => loadAiSettings())
                    .catch(() => {});
                }}
              >
                <option value="">
                  {t("默认 · {0}", {
                    0: fallbackProfile?.model ?? modelLabel,
                  })}
                </option>
                {settings.profiles.map((profile) => (
                  <option key={profile.id} value={profile.id}>
                    {profile.name} · {profile.model}
                  </option>
                ))}
              </select>
            ) : (
              <span className="ai-model-name">{modelLabel}</span>
            )}
          </div>
        </div>
        <div className="ai-head-actions">
          <button
            className="ai-icon-btn"
            onClick={newConversation}
            disabled={conversation.messages.length === 0 || running}
            title={t("新对话")}
            aria-label={t("新对话")}
          >
            <Icon name="plus" size={15} />
          </button>
          <button
            className="ai-icon-btn"
            onClick={onOpenSettings}
            title={t("模型：{0}", { 0: modelLabel })}
            aria-label={t("设置")}
          >
            <Icon name="settings" size={15} />
          </button>
          <button
            className="ai-icon-btn"
            onClick={onClose}
            title={t("关闭")}
            aria-label={t("关闭")}
          >
            <Icon name="close" size={15} />
          </button>
        </div>
      </header>

      {/* 当前上下文：让用户清楚这次对话会带上的 SQL、结果概况和报错。 */}
      <div className="ai-context-line">
        <span className={sql.trim() ? "ai-fact" : "ai-fact muted"}>
          {sql.trim() ? t("SQL {0} 字符", { 0: sql.length.toLocaleString() }) : t("无 SQL")}
        </span>
        {resultContext ? (
          <span className="ai-fact" title={t("只发送行列数，不发送单元格内容")}>
            {t("结果 {0} 行", { 0: resultContext.rows.toLocaleString() })}
            {resultContext.columns.length > 0
              ? ` · ${t("{0} 列", { 0: resultContext.columns.length })}`
              : ""}
          </span>
        ) : null}
        {lastError ? (
          <span className="ai-fact danger" title={lastError}>
            {t("有报错")}
          </span>
        ) : null}
      </div>

      <div className="ai-quickbar">
        <button
          className="ai-quick"
          onClick={() => quickSend("explain")}
          disabled={running || !sql.trim()}
          title={t("解释编辑器里的 SQL，可先在下方补充重点")}
        >
          <Icon name="query" size={12} />
          {t("解释 SQL")}
        </button>
        <button
          className="ai-quick"
          onClick={() => quickSend("optimize")}
          disabled={running || !sql.trim()}
          title={t("分析并优化编辑器里的 SQL")}
        >
          <Icon name="refresh" size={12} />
          {t("优化 SQL")}
        </button>
        <button
          className="ai-quick"
          onClick={() => quickSend("fix")}
          disabled={running || !lastError || !sql.trim()}
          title={lastError ? t("按最近一次执行错误修复 SQL") : t("还没有可用的报错信息")}
        >
          <Icon name="ai" size={12} />
          {t("修复错误")}
        </button>
        {catalog.length > 0 ? (
          <button
            className={`ai-context-toggle${showTables ? " active" : ""}`}
            onClick={() => setShowTables((value) => !value)}
            title={t("选择哪些表会告诉模型；模型也可以用工具查看其它表")}
          >
            <Icon name="table" size={12} />
            {selectedTables.size > 0
              ? t("{0} 张表", { 0: selectedTables.size })
              : t("全部 {0} 张表", { 0: catalog.length })}
          </button>
        ) : (
          <span
            className="ai-context-hint"
            title={t("表结构由助手在需要时通过工具查询，不会一次性发送")}
          >
            {t("表结构按需加载")}
          </span>
        )}
      </div>

      {lastError ? (
        <div className="ai-context-error" title={lastError}>
          {lastError}
        </div>
      ) : null}

      {!configured ? (
        <div className="ai-notice">
          {t("还没有配置 AI。填入 OpenAI 兼容端点的地址、模型和 API Key 即可开始。")}
          <button className="btn btn-small" onClick={onOpenSettings}>
            {t("去设置")}
          </button>
        </div>
      ) : null}

      <div className="ai-messages" ref={scrollRef} onScroll={handleScroll}>
        {conversation.messages.length === 0 ? (
          <div className="ai-empty">
            <span className="ai-empty-mark" aria-hidden="true">
              <Icon name="ai" size={20} />
            </span>
            <div className="ai-empty-title">
              {task === "generate" ? t("今天想让 AI 帮你做什么？") : t("{0} SQL", { 0: meta.label })}
            </div>
            <div className="ai-empty-hint">
              {task === "generate"
                ? t("描述需求后，助手会按当前库的结构生成查询；执行只读查询前会先请你确认。")
                : task === "fix"
                  ? t("会带上最近一次执行的报错。")
                  : t("针对编辑器里的 SQL 进行。")}
            </div>
            {task === "generate" ? (
              <div className="ai-suggestions">
                <button
                  className="ai-suggestion"
                  onClick={() => draftSuggestion(t("按天统计最近 30 天的数据量"))}
                >
                  {t("按天统计最近 30 天的数据量")}
                </button>
                <button
                  className="ai-suggestion"
                  onClick={() => draftSuggestion(t("找出表里重复的记录"))}
                >
                  {t("找出表里重复的记录")}
                </button>
                <button
                  className="ai-suggestion"
                  onClick={() => quickSend("explain")}
                  disabled={!sql.trim()}
                >
                  {t("解释编辑器里的 SQL")}
                </button>
                <button
                  className="ai-suggestion"
                  onClick={() => quickSend("fix")}
                  disabled={!lastError || !sql.trim()}
                >
                  {t("修复最近一次报错")}
                </button>
              </div>
            ) : null}
          </div>
        ) : (
          conversation.messages.map((message, index) =>
            message.role === "user" ? (
              <div key={message.id} className="ai-turn user">
                <div className="ai-bubble">
                  <div className="ai-bubble-head">{taskMeta(message.task).label}</div>
                  <div className="ai-bubble-text">{message.text}</div>
                </div>
              </div>
            ) : (
              <AssistantBubble
                key={message.id}
                message={message}
                running={running}
                onInsertCode={(code) => insertSql(code, questionBefore(index))}
                onReplaceCode={onReplace}
                onRunCode={onRun}
                onInsertReply={() =>
                  message.reply &&
                  insertSql(
                    message.reply.allSql || message.reply.sql,
                    questionBefore(index),
                  )
                }
                onRunReply={() => message.reply && runReply(message.reply)}
                onRetry={retryLast}
              />
            ),
          )
        )}
      </div>

      <div className="ai-compose">
        {showTables ? (
          <div className="ai-table-picker">
            <input
              className="side-panel-search"
              placeholder={t("搜索表名")}
              value={tableFilter}
              onChange={(event) => setTableFilter(event.target.value)}
            />
            <div className="ai-table-list">
              {tables.length === 0 ? (
                <div className="side-panel-empty">{t("没有可用的表")}</div>
              ) : (
                tables.map((table) => (
                  <label key={table.name} className="ai-table-item">
                    <input
                      type="checkbox"
                      checked={selectedTables.has(table.name)}
                      onChange={(event) => {
                        setSelectedTables((current) => {
                          const next = new Set(current);
                          if (event.target.checked) next.add(table.name);
                          else next.delete(table.name);
                          return next;
                        });
                      }}
                    />
                    <span className="ai-table-name">{table.name}</span>
                    <span className="ai-table-meta">
                      {table.kind === "view"
                        ? t("视图")
                        : table.kind === "matview"
                          ? t("物化视图")
                          : table.kind === "sequence"
                            ? t("序列")
                            : t("表")} · {table.columns.length} {t("列")}
                    </span>
                  </label>
                ))
              )}
            </div>
          </div>
        ) : null}

        <div className="ai-composer">
          <div className="ai-task-tabs" role="tablist">
            {AI_TASKS.map((item) => (
              <button
                key={item.task}
                className={`ai-task${task === item.task ? " active" : ""}`}
                role="tab"
                aria-selected={task === item.task}
                onClick={() => setTask(item.task)}
                disabled={running}
              >
                {item.label}
              </button>
            ))}
          </div>
          <textarea
            ref={inputRef}
            className="ai-input"
            placeholder={meta.placeholder}
            value={question}
            rows={2}
            disabled={running}
            onChange={(event) => setQuestion(event.target.value)}
            onKeyDown={(event) => {
              // Ctrl+Enter 发送，与编辑器执行一致；单独 Enter 换行。
              if (event.key === "Enter" && (event.ctrlKey || event.metaKey)) {
                event.preventDefault();
                void send();
              }
            }}
          />
          <div className="ai-compose-foot">
            <span className="ai-hint">
              {running ? t("生成中…") : blocked ?? t("Ctrl+Enter 发送")}
            </span>
            {running ? (
              <button
                className="ai-send stop"
                onClick={() => void cancelAi()}
                title={t("停止生成")}
              >
                <Icon name="stop" size={12} />
                {t("停止")}
              </button>
            ) : (
              <button
                className="ai-send"
                onClick={() => void send()}
                disabled={Boolean(blocked)}
                title={meta.action}
              >
                <Icon name="play" size={12} />
                {meta.action}
              </button>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}

/** 一条助手回复：正文按 Markdown 渲染，工具调用折叠成「步骤」摘要。 */
function AssistantBubble({
  message,
  running,
  onInsertCode,
  onReplaceCode,
  onRunCode,
  onInsertReply,
  onRunReply,
  onRetry,
}: {
  message: AiAssistantMessage;
  running: boolean;
  onInsertCode: (code: string) => void;
  onReplaceCode: (code: string) => void;
  onRunCode: (code: string) => void;
  onInsertReply: () => void;
  onRunReply: () => void;
  onRetry: () => void;
}) {
  const hasSql = Boolean(message.reply?.sql);
  const canRetry = Boolean(message.error) && !message.cancelled && !message.streaming;
  return (
    <div className="ai-turn assistant">
      {message.retrying ? (
        <div className="ai-retry-note" title={message.retrying.reason}>
          <span className="ai-spinner small" />
          {t("请求失败，正在重试（{0}/{1}）…", {
            0: message.retrying.attempt,
            1: message.retrying.maxAttempts,
          })}
        </div>
      ) : null}

      {message.error && !message.cancelled ? (
        <div className="ai-error">
          <div className="ai-error-head">
            <span className="ai-error-icon" aria-hidden="true">
              !
            </span>
            <span className="ai-error-title">{t("这次没有生成完成")}</span>
            {canRetry ? (
              <button className="btn btn-small" onClick={onRetry} disabled={running}>
                {t("重试")}
              </button>
            ) : null}
          </div>
          <div className="ai-error-text">{message.error}</div>
        </div>
      ) : null}
      {message.cancelled ? <div className="ai-stopped">{t("已停止生成")}</div> : null}

      {message.tools.length > 0 ? <StepsPanel tools={message.tools} /> : null}

      {message.text.trim() ? (
        <Markdown
          text={message.text}
          renderCodeActions={(lang, code) =>
            isSqlLang(lang) ? (
              <div className="ai-code-actions">
                <button className="ai-code-btn" onClick={() => onInsertCode(code)}>
                  {t("插入")}
                </button>
                <button className="ai-code-btn" onClick={() => onReplaceCode(code)}>
                  {t("替换全文")}
                </button>
                <button className="ai-code-btn" onClick={() => onRunCode(code)}>
                  {t("运行")}
                </button>
                <button
                  className="ai-code-btn"
                  onClick={() => void navigator.clipboard.writeText(code)}
                >
                  {t("复制")}
                </button>
              </div>
            ) : (
              <div className="ai-code-actions">
                <button
                  className="ai-code-btn"
                  onClick={() => void navigator.clipboard.writeText(code)}
                >
                  {t("复制")}
                </button>
              </div>
            )
          }
        />
      ) : message.streaming && !message.retrying ? (
        <div className="ai-typing">
          <span className="ai-typing-text">
            {message.tools.length > 0 ? t("正在查询数据…") : t("思考中…")}
          </span>
          <span className="ai-dots" aria-hidden="true">
            <i />
            <i />
            <i />
          </span>
        </div>
      ) : null}
      {message.streaming && message.text.trim() ? (
        <span className="ai-caret" aria-hidden="true" />
      ) : null}

      <div className="ai-message-foot">
        <div className="ai-message-actions">
          {message.text.trim() ? (
            <button
              className="ai-text-btn"
              onClick={() => void navigator.clipboard.writeText(message.text)}
            >
              {t("复制回复")}
            </button>
          ) : null}
          {message.reply && hasSql ? (
            <>
              <button className="ai-text-btn" onClick={onInsertReply}>
                {t("插入编辑器")}
              </button>
              <button className="ai-text-btn" onClick={onRunReply}>
                {t("运行")}
              </button>
            </>
          ) : null}
        </div>
        {message.usage ? (
          <span className="ai-usage">
            {t("↑ {0} · ↓ {1} tokens", {
              0: message.usage.promptTokens.toLocaleString(),
              1: message.usage.completionTokens.toLocaleString(),
            })}
          </span>
        ) : null}
      </div>
    </div>
  );
}

function isSqlLang(lang: string): boolean {
  return lang === "" || lang === "sql" || lang === "mysql" || lang === "postgres" ||
    lang === "postgresql" || lang === "sqlite" || lang === "plpgsql";
}

/** 工具调用折叠成一段「执行过程」：执行中展开，结束后收起。 */
function StepsPanel({ tools }: { tools: AiToolCard[] }) {
  const active = tools.some(
    (tool) => tool.status === "running" || tool.status === "confirming",
  );
  const [open, setOpen] = useState(active);

  // 生成过程中自动展开，让用户看到进行到哪一步；结束后收起来，把版面留给回答。
  useEffect(() => {
    setOpen(active);
  }, [active]);

  return (
    <div className={`ai-steps${open ? " open" : ""}`}>
      <button className="ai-steps-head" onClick={() => setOpen((value) => !value)}>
        <span className={`ai-steps-mark${active ? " running" : ""}`} aria-hidden="true">
          {active ? <span className="ai-spinner small" /> : "✓"}
        </span>
        <span className="ai-steps-summary">{toolGroupSummary(tools)}</span>
        <Icon
          name="chevron"
          size={12}
          className={`ai-steps-chevron${open ? " open" : ""}`}
        />
      </button>
      {open ? (
        <div className="ai-steps-body">
          {tools.map((tool) => (
            <ToolStep key={tool.callId} tool={tool} />
          ))}
        </div>
      ) : null}
    </div>
  );
}

const TOOL_STATUS_TEXT: Record<"running" | "confirming", string> = {
  running: t("执行中…"),
  confirming: t("等待确认"),
};

function ToolStep({ tool }: { tool: AiToolCard }) {
  const title = toolTitle(tool.name, tool.arguments);
  const detail = toolDetail(tool.name, tool.arguments);
  // 进行中的状态词；已结束时为空，改为显示结果或失败原因。
  const stateText =
    tool.status === "running" || tool.status === "confirming"
      ? TOOL_STATUS_TEXT[tool.status]
      : null;
  const head = (
    <>
      <span className="ai-step-icon" aria-hidden="true">
        {tool.status === "done" ? "✓" : tool.status === "failed" ? "×" : "•"}
      </span>
      <span className="ai-step-name">{toolLabel(tool.name)}</span>
      {title ? <span className="ai-step-title">{title}</span> : null}
      {stateText ? (
        <span className="ai-step-state">{stateText}</span>
      ) : tool.summary ? (
        <span className="ai-step-summary">{tool.summary}</span>
      ) : null}
    </>
  );
  if (!detail) {
    return <div className={`ai-step ${tool.status}`}>{head}</div>;
  }
  return (
    <details className={`ai-step ${tool.status}`}>
      <summary>{head}</summary>
      <div className="ai-step-detail">
        <pre>{detail}</pre>
        {tool.name === "run_query" ? (
          <button
            className="ai-code-btn"
            onClick={() => void navigator.clipboard.writeText(detail)}
          >
            {t("复制 SQL")}
          </button>
        ) : null}
      </div>
    </details>
  );
}
