import { Fragment, useMemo, type ReactNode } from "react";
import { parseMarkdown, type MdBlock, type MdInline } from "../markdown";

type Props = {
  text: string;
  /**
   * 自定义代码块下方的内容，例如 SQL 块的「插入」按钮。
   * 不传时代码块只有内容。
   */
  renderCodeActions?: (lang: string, code: string) => ReactNode;
};

/**
 * 把模型回复的 Markdown 渲染成 React 元素。
 *
 * 只覆盖 `markdown.ts` 能解析的那些写法；解析不了的字符按原样显示，不会丢内容。
 */
export function Markdown({ text, renderCodeActions }: Props) {
  const blocks = useMemo(() => parseMarkdown(text), [text]);
  return (
    <div className="md">
      {blocks.map((block, index) => (
        <MdBlockView key={index} block={block} renderCodeActions={renderCodeActions} />
      ))}
    </div>
  );
}

function MdBlockView({
  block,
  renderCodeActions,
}: {
  block: MdBlock;
  renderCodeActions?: Props["renderCodeActions"];
}) {
  switch (block.type) {
    case "paragraph":
      return <p>{joinLines(block.lines)}</p>;
    case "heading": {
      // 面板里的一级标题不用太大：统一压到三、四级。
      const Tag = block.level <= 2 ? "h3" : "h4";
      return <Tag>{renderInlines(block.children)}</Tag>;
    }
    case "list": {
      const items = block.items.map((item, index) => (
        <li key={index}>{renderInlines(item)}</li>
      ));
      return block.ordered ? (
        <ol start={block.start}>{items}</ol>
      ) : (
        <ul>{items}</ul>
      );
    }
    case "code": {
      const actions = renderCodeActions
        ? renderCodeActions(block.lang, block.text)
        : null;
      return (
        <div className={`md-code${block.lang ? " lang-" + block.lang : ""}`}>
          {block.lang || actions ? (
            <div className="md-code-head">
              {block.lang ? <span className="md-code-lang">{block.lang}</span> : <span />}
              {actions ? <div className="md-code-actions">{actions}</div> : null}
            </div>
          ) : null}
          <pre>
            <code>{block.text}</code>
          </pre>
        </div>
      );
    }
    case "table":
      return (
        <div className="md-table-wrap">
          <table className="md-table">
            <thead>
              <tr>
                {block.header.map((cell, index) => (
                  <th key={index} style={{ textAlign: block.align[index] ?? "left" }}>
                    {renderInlines(cell)}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {block.rows.map((row, rowIndex) => (
                <tr key={rowIndex}>
                  {row.map((cell, columnIndex) => (
                    <td key={columnIndex} style={{ textAlign: block.align[columnIndex] ?? "left" }}>
                      {renderInlines(cell)}
                    </td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      );
    case "quote":
      return <blockquote>{joinLines(block.lines)}</blockquote>;
    case "hr":
      return <hr />;
  }
}

/** 同一段落里的多行之间换行显示：模型常用单个换行分行。 */
function joinLines(lines: MdInline[][]): ReactNode[] {
  const out: ReactNode[] = [];
  lines.forEach((line, index) => {
    if (index > 0) out.push(<br key={`br-${index}`} />);
    out.push(<Fragment key={index}>{renderInlines(line)}</Fragment>);
  });
  return out;
}

function renderInlines(inlines: MdInline[]): ReactNode[] {
  return inlines.map((inline, index) => {
    switch (inline.type) {
      case "text":
        return <Fragment key={index}>{inline.text}</Fragment>;
      case "code":
        return <code key={index}>{inline.text}</code>;
      case "strong":
        return <strong key={index}>{renderInlines(inline.children)}</strong>;
      case "em":
        return <em key={index}>{renderInlines(inline.children)}</em>;
      case "link":
        // 应用里没有打开外部链接的通道，所以只展示地址，不放一个点了没反应的链接。
        return (
          <span key={index} className="md-link" title={inline.href}>
            {inline.text}
          </span>
        );
    }
  });
}
