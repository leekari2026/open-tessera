import { useEffect, useRef, useState } from "react";
import {
  closeSearchPanel,
  findNext,
  findPrevious,
  replaceAll,
  replaceNext,
  search,
  searchPanelOpen,
  setSearchQuery,
  SearchQuery,
} from "@codemirror/search";
import type { EditorView } from "@codemirror/view";
import { t } from "../i18n";

type Props = {
  /** 当前编辑器实例；由 SqlEditor 通过回调暴露。 */
  getView: () => EditorView | null;
  onClose: () => void;
};

/**
 * 查找替换面板。
 *
 * 底层用 `@codemirror/search` 的 SearchQuery，所以正则、大小写、
 * 全词匹配都由 CodeMirror 处理；这里只做界面。
 */
export function FindPanel({ getView, onClose }: Props) {
  const [searchText, setSearchText] = useState("");
  const [replaceText, setReplaceText] = useState("");
  const [regexp, setRegexp] = useState(false);
  const [caseSensitive, setCaseSensitive] = useState(false);
  const [wholeWord, setWholeWord] = useState(false);
  const [status, setStatus] = useState<string | null>(null);
  const searchRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    searchRef.current?.focus();
    searchRef.current?.select();
  }, []);

  /** 把面板上的选项同步给编辑器。 */
  function apply() {
    const view = getView();
    if (!view) {
      setStatus(t("编辑器未就绪"));
      return null;
    }
    view.dispatch({
      effects: setSearchQuery.of(
        new SearchQuery({
          search: searchText,
          replace: replaceText,
          regexp,
          caseSensitive,
          wholeWord,
        }),
      ),
    });
    return view;
  }

  function step(forward: boolean) {
    const view = apply();
    if (!view || !searchText) return;
    if (forward) findNext(view);
    else findPrevious(view);
  }

  function replaceOne() {
    const view = apply();
    if (!view) return;
    replaceNext(view);
  }

  function replaceEvery() {
    const view = getView();
    if (!view) return;
    if (!searchText) {
      setStatus(t("请输入查找内容"));
      return;
    }
    // 先同步查询到编辑器状态，再执行替换；两者必须在同一次 dispatch 之后。
    view.dispatch({
      effects: setSearchQuery.of(
        new SearchQuery({
          search: searchText,
          replace: replaceText,
          regexp,
          caseSensitive,
          wholeWord,
        }),
      ),
    });
    const ok = replaceAll(view);
    setStatus(ok ? t("已全部替换") : t("没有匹配项"));
  }

  return (
    <div className="find-panel">
      <div className="find-row">
        <label className="find-label">{t("查找")}</label>
        <input
          ref={searchRef}
          className="find-input"
          value={searchText}
          onChange={(event) => setSearchText(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === "Enter") {
              event.preventDefault();
              step(!event.shiftKey);
            } else if (event.key === "Escape") {
              event.preventDefault();
              onClose();
            }
          }}
        />
        <button className="btn btn-small" onClick={() => step(true)}>
          {t("下一个")}</button>
        <button className="btn btn-small" onClick={() => step(false)}>
          {t("上一个")}</button>
      </div>
      <div className="find-row">
        <label className="find-label">{t("替换")}</label>
        <input
          className="find-input"
          value={replaceText}
          onChange={(event) => setReplaceText(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === "Escape") {
              event.preventDefault();
              onClose();
            }
          }}
        />
        <button className="btn btn-small" onClick={replaceOne}>
          {t("替换")}</button>
        <button className="btn btn-small" onClick={replaceEvery}>
          {t("全部替换")}</button>
      </div>
      <div className="find-row find-options">
        <label className="import-check">
          <input
            type="checkbox"
            checked={caseSensitive}
            onChange={(event) => setCaseSensitive(event.target.checked)}
          />
          {t("区分大小写")}</label>
        <label className="import-check">
          <input
            type="checkbox"
            checked={wholeWord}
            onChange={(event) => setWholeWord(event.target.checked)}
          />
          {t("全词匹配")}</label>
        <label className="import-check">
          <input
            type="checkbox"
            checked={regexp}
            onChange={(event) => setRegexp(event.target.checked)}
          />
          {t("正则表达式")}</label>
        {status ? <span className="find-status">{status}</span> : null}
        <span className="spacer" />
        <button className="btn btn-small" onClick={onClose}>
          {t("关闭")}</button>
      </div>
    </div>
  );
}

export { closeSearchPanel, search, searchPanelOpen };