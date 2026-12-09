import { useEffect, useMemo, useState } from "react";
import { dialectOf, outlineOf } from "../sqlLint";
import { lineStartOffset, symbolsFor, type LspSymbol } from "../languageClient";
import { t } from "../i18n";

type Props = {
  sql: string;
  driver: string;
  /** 语言服务的文档 URI；没有时只用前端的大纲解析。 */
  uri?: string;
  /** 点击大纲项时把光标移到对应语句。 */
  onJump: (offset: number) => void;
};

/** 代码大纲。语言服务可用时用它给的符号，否则退回前端解析。 */
export function OutlinePanel({ sql, driver, uri, onJump }: Props) {
  const [symbols, setSymbols] = useState<LspSymbol[] | null>(null);

  // 文档刚改完就重新生成大纲会拖慢输入：等停手 200ms 再问语言服务。
  useEffect(() => {
    if (!uri) {
      setSymbols(null);
      return;
    }
    let cancelled = false;
    const timer = window.setTimeout(() => {
      void symbolsFor(uri).then((found) => {
        if (!cancelled && found && found.length > 0) setSymbols(found);
      });
    }, 200);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [uri, sql, driver]);

  const entries = useMemo(() => {
    if (symbols && symbols.length > 0) {
      return symbols.map((symbol) => ({
        action: symbol.action,
        objectKind: symbol.objectKind,
        name: symbol.name,
        from: lineStartOffset(sql, symbol.startLine),
        preview: symbol.preview,
      }));
    }
    return outlineOf(sql, dialectOf(driver));
  }, [symbols, sql, driver]);

  return (
    <div className="outline-panel">
      <div className="outline-head">{t("大纲")}</div>
      <div className="outline-list">
        {entries.length === 0 ? (
          <div className="side-panel-empty">{t("暂无语句")}</div>
        ) : (
          entries.map((entry, index) => {
            const label = entry.name
              ? `${entry.action} ${entry.objectKind} ${entry.name}`.replace(/\s+/g, " ")
              : entry.preview;
            return (
              <button
                key={`${entry.from}-${index}`}
                className="outline-item"
                onClick={() => onJump(entry.from)}
                title={entry.preview}
              >
                <span className="outline-action">{entry.action}</span>
                <span className="outline-label">{label}</span>
              </button>
            );
          })
        )}
      </div>
    </div>
  );
}
