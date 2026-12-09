import { useMemo, useState } from "react";
import { t } from "../i18n";
import {
  PRESET_SNIPPETS,
  saveUserSnippets,
  snippetsFor,
  type Snippet,
} from "../snippets";

type Props = {
  driver: string;
  userSnippets: Snippet[];
  onChange: (snippets: Snippet[]) => void;
  /** 把片段正文插入编辑器。 */
  onInsert: (body: string) => void;
  onClose: () => void;
};

/** 片段管理。 */
export function SnippetPanel({
  driver,
  userSnippets,
  onChange,
  onInsert,
  onClose,
}: Props) {
  const [draft, setDraft] = useState<Snippet>({
    id: "",
    name: "",
    description: "",
    body: "",
    dialects: [driver],
    preset: false,
  });
  const [editing, setEditing] = useState(false);

  const presets = useMemo(
    () => snippetsFor(PRESET_SNIPPETS, driver),
    [driver],
  );
  const users = useMemo(
    () => snippetsFor(userSnippets, driver),
    [userSnippets, driver],
  );

  function save() {
    const name = draft.name.trim();
    const body = draft.body.trim();
    if (!name || !body) return;
    const id = draft.id || `user:${Date.now().toString(36)}`;
    const next = draft.id
      ? userSnippets.map((item) => (item.id === id ? { ...draft, id, name, body } : item))
      : [...userSnippets, { ...draft, id, name, body, preset: false }];
    onChange(next);
    saveUserSnippets(next);
    setDraft({ id: "", name: "", description: "", body: "", dialects: [driver], preset: false });
    setEditing(false);
  }

  function remove(id: string) {
    const next = userSnippets.filter((item) => item.id !== id);
    onChange(next);
    saveUserSnippets(next);
  }

  return (
    <div className="side-panel">
      <div className="side-panel-head">
        <strong>{t("代码片段")}</strong>
        <div className="side-panel-actions">
          <button
            className="btn btn-small"
            onClick={() => {
              setDraft({ id: "", name: "", description: "", body: "", dialects: [driver], preset: false });
              setEditing(true);
            }}
          >
            {t("新建")}</button>
          <button className="btn btn-small" onClick={onClose}>
            {t("关闭")}</button>
        </div>
      </div>

      {editing ? (
        <div className="snippet-editor">
          <input
            className="side-panel-search"
            placeholder={t("触发词，如 sel")}
            value={draft.name}
            onChange={(event) => setDraft({ ...draft, name: event.target.value })}
          />
          <input
            className="side-panel-search"
            placeholder={t("说明（可选）")}
            value={draft.description ?? ""}
            onChange={(event) => setDraft({ ...draft, description: event.target.value })}
          />
          <textarea
            className="snippet-body"
            placeholder={t("正文，用 ${1:占位} 标记可跳转位置")}
            value={draft.body}
            onChange={(event) => setDraft({ ...draft, body: event.target.value })}
          />
          <div className="snippet-editor-actions">
            <button className="btn btn-small" onClick={save}>
              {t("保存")}</button>
            <button className="btn btn-small" onClick={() => setEditing(false)}>
              {t("取消")}</button>
          </div>
        </div>
      ) : null}

      <div className="side-panel-list">
        <div className="snippet-group-title">{t("内置片段")}</div>
        {presets.map((snippet) => (
          <div key={snippet.id} className="snippet-item">
            <button
              className="snippet-main"
              onClick={() => onInsert(snippet.body)}
              title={snippet.body}
            >
              <span className="snippet-name">{snippet.name}</span>
              <span className="snippet-desc">{snippet.description}</span>
            </button>
          </div>
        ))}
        <div className="snippet-group-title">{t("我的片段")}</div>
        {users.length === 0 ? (
          <div className="side-panel-empty">{t("还没有自定义片段")}</div>
        ) : (
          users.map((snippet) => (
            <div key={snippet.id} className="snippet-item">
              <button
                className="snippet-main"
                onClick={() => onInsert(snippet.body)}
                title={snippet.body}
              >
                <span className="snippet-name">{snippet.name}</span>
                <span className="snippet-desc">{snippet.description}</span>
              </button>
              <button
                className="btn btn-small"
                onClick={() => {
                  setDraft(snippet);
                  setEditing(true);
                }}
              >
                {t("编辑")}</button>
              <button className="btn btn-small" onClick={() => remove(snippet.id)}>
                {t("删除")}</button>
            </div>
          ))
        )}
      </div>
    </div>
  );
}