import { useEffect, useRef } from "react";
import { EditorState } from "@codemirror/state";
import {
  EditorView,
  highlightSpecialChars,
  lineNumbers,
} from "@codemirror/view";
import {
  MySQL,
  PostgreSQL,
  SQLite,
  StandardSQL,
  sql,
} from "@codemirror/lang-sql";
import {
  bracketMatching,
  defaultHighlightStyle,
  syntaxHighlighting,
} from "@codemirror/language";

type Props = {
  value: string;
  driver: string;
};

function dialectOf(driver: string) {
  switch (driver) {
    case "mysql":
      return MySQL;
    case "postgres":
      return PostgreSQL;
    case "sqlite":
      return SQLite;
    default:
      return StandardSQL;
  }
}

/** 只读 SQL 编辑器：语法高亮 + 行号，用于 DDL 查看。 */
export function ReadOnlySql({ value, driver }: Props) {
  const host = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const parent = host.current;
    if (!parent) return;
    const view = new EditorView({
      parent,
      state: EditorState.create({
        doc: value,
        extensions: [
          lineNumbers(),
          highlightSpecialChars(),
          bracketMatching(),
          syntaxHighlighting(defaultHighlightStyle),
          sql({ dialect: dialectOf(driver) }),
          EditorState.readOnly.of(true),
          EditorView.editable.of(false),
          EditorView.theme({
            "&": {
              height: "100%",
              fontSize: "13px",
              backgroundColor: "var(--bg)",
              color: "var(--text)",
            },
            ".cm-content": {
              fontFamily: "var(--font-mono, ui-monospace, monospace)",
              padding: "8px 4px",
            },
            ".cm-gutters": {
              backgroundColor: "var(--bg-alt, var(--bg))",
              color: "var(--text-dim)",
              borderRight: "1px solid var(--border)",
            },
            "&.cm-focused": { outline: "none" },
          }),
        ],
      }),
    });
    return () => view.destroy();
  }, [value, driver]);

  return <div className="readonly-sql" ref={host} />;
}
