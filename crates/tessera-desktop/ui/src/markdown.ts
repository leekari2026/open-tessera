/**
 * 极简 Markdown 解析：只认模型回复里常见的写法。
 *
 * 支持：标题、无序 / 有序列表、围栏代码块、表格、引用、分隔线、段落；
 * 行内支持代码、粗体、斜体、链接。
 *
 * 流式输出时最后一个代码块往往还没闭合，这里照样把它当代码块，
 * 界面就不会在闭合标记到达时突然跳动。
 */

export type MdAlign = "left" | "center" | "right";

export type MdInline =
  | { type: "text"; text: string }
  | { type: "code"; text: string }
  | { type: "strong"; children: MdInline[] }
  | { type: "em"; children: MdInline[] }
  | { type: "link"; text: string; href: string };

export type MdBlock =
  | { type: "paragraph"; lines: MdInline[][] }
  | { type: "heading"; level: number; children: MdInline[] }
  | { type: "list"; ordered: boolean; start: number; items: MdInline[][] }
  | { type: "code"; lang: string; text: string }
  | { type: "table"; align: MdAlign[]; header: MdInline[][]; rows: MdInline[][][] }
  | { type: "quote"; lines: MdInline[][] }
  | { type: "hr" };

const FENCE_OPEN = /^ {0,3}```+\s*([\w+-]*)\s*$/;
const FENCE_CLOSE = /^ {0,3}```+\s*$/;
const HEADING = /^(#{1,6})\s+(.*?)\s*#*\s*$/;
const RULE = /^\s*([-*_])(\s*\1){2,}\s*$/;
const QUOTE = /^\s*>\s?/;
const LIST_ITEM = /^\s*(?:([-*+])|(\d{1,3})[.)])\s+(.*)$/;
// 分隔线里的横线一条就够（GFM 的要求），`:--`、`--:`、`:--:` 表示对齐方式。
const TABLE_SEPARATOR = /^\s*\|?\s*:?-+:?\s*(\|\s*:?-+:?\s*)*\|?\s*$/;

/** 把一行表格拆成单元格；`\|` 是转义的竖线。 */
function splitRow(line: string): string[] {
  let text = line.trim();
  if (text.startsWith("|")) text = text.slice(1);
  if (text.endsWith("|") && !text.endsWith("\\|")) text = text.slice(0, -1);
  const cells: string[] = [];
  let current = "";
  for (let i = 0; i < text.length; i += 1) {
    const ch = text[i];
    if (ch === "\\" && text[i + 1] === "|") {
      current += "|";
      i += 1;
    } else if (ch === "|") {
      cells.push(current.trim());
      current = "";
    } else {
      current += ch;
    }
  }
  cells.push(current.trim());
  return cells;
}

/** 表头下一行的分隔线：`---`、`:---:`、`---:` 分别表示左对齐、居中、右对齐。 */
function separatorAlign(line: string): MdAlign[] {
  return splitRow(line).map((cell) => {
    if (cell.startsWith(":") && cell.endsWith(":")) return "center";
    if (cell.endsWith(":")) return "right";
    return "left";
  });
}

/** 这一行会不会开启一个新的块（段落遇到它就结束）。 */
function startsBlock(line: string): boolean {
  return (
    FENCE_OPEN.test(line) ||
    HEADING.test(line) ||
    RULE.test(line) ||
    QUOTE.test(line) ||
    LIST_ITEM.test(line)
  );
}

export function parseMarkdown(text: string): MdBlock[] {
  const lines = text.replace(/\r\n?/g, "\n").split("\n");
  const blocks: MdBlock[] = [];
  let i = 0;
  while (i < lines.length) {
    const line = lines[i];
    const fence = FENCE_OPEN.exec(line);
    if (fence) {
      const lang = fence[1].toLowerCase();
      const body: string[] = [];
      i += 1;
      while (i < lines.length && !FENCE_CLOSE.test(lines[i])) {
        body.push(lines[i]);
        i += 1;
      }
      // 跳过闭合行；没有闭合时已经读到末尾。
      i += 1;
      blocks.push({ type: "code", lang, text: body.join("\n") });
      continue;
    }
    if (!line.trim()) {
      i += 1;
      continue;
    }
    const heading = HEADING.exec(line);
    if (heading) {
      blocks.push({
        type: "heading",
        level: heading[1].length,
        children: parseInline(heading[2]),
      });
      i += 1;
      continue;
    }
    if (RULE.test(line)) {
      blocks.push({ type: "hr" });
      i += 1;
      continue;
    }
    if (QUOTE.test(line)) {
      const quoted: string[] = [];
      while (i < lines.length && QUOTE.test(lines[i])) {
        quoted.push(lines[i].replace(QUOTE, ""));
        i += 1;
      }
      blocks.push({
        type: "quote",
        lines: quoted.filter((item) => item.trim()).map(parseInline),
      });
      continue;
    }
    const first = LIST_ITEM.exec(line);
    if (first) {
      const ordered = first[2] !== undefined;
      const items: MdInline[][] = [];
      while (i < lines.length) {
        const item = LIST_ITEM.exec(lines[i]);
        if (item) {
          items.push(parseInline(item[3]));
          i += 1;
          continue;
        }
        // 缩进的续行并入上一项。
        if (items.length > 0 && /^\s{2,}\S/.test(lines[i])) {
          const last = items[items.length - 1];
          last.push({ type: "text", text: " " }, ...parseInline(lines[i].trim()));
          i += 1;
          continue;
        }
        break;
      }
      blocks.push({
        type: "list",
        ordered,
        start: ordered ? Number.parseInt(first[2], 10) : 1,
        items,
      });
      continue;
    }
    if (i + 1 < lines.length && line.includes("|") && TABLE_SEPARATOR.test(lines[i + 1])) {
      const align = separatorAlign(lines[i + 1]);
      const header = splitRow(line).map(parseInline);
      const rows: MdInline[][][] = [];
      i += 2;
      while (i < lines.length && lines[i].trim() && lines[i].includes("|")) {
        rows.push(splitRow(lines[i]).map(parseInline));
        i += 1;
      }
      blocks.push({ type: "table", align, header, rows });
      continue;
    }
    const paragraph: string[] = [line];
    i += 1;
    while (
      i < lines.length &&
      lines[i].trim() &&
      !startsBlock(lines[i]) &&
      // 表格前面常常不空行。
      !(i + 1 < lines.length && lines[i].includes("|") && TABLE_SEPARATOR.test(lines[i + 1]))
    ) {
      paragraph.push(lines[i]);
      i += 1;
    }
    blocks.push({ type: "paragraph", lines: paragraph.map(parseInline) });
  }
  return blocks;
}

/** 强调符的起始位置是否有效：前面是开头、空白或标点，后面不是空白。 */
function canOpenEmphasis(text: string, at: number, marker: string): boolean {
  if (/\s/.test(text[at + 1] ?? " ")) return false;
  if (marker.length === 2 && marker === "**") return true;
  const before = at === 0 ? "" : text[at - 1];
  return !/[A-Za-z0-9]/.test(before);
}

/** 找与 `marker` 配对的结束位置；结束符前面不能是空白。 */
function findClosing(text: string, from: number, marker: string): number {
  let at = text.indexOf(marker, from);
  while (at > 0) {
    if (!/\s/.test(text[at - 1])) return at;
    at = text.indexOf(marker, at + marker.length);
  }
  return -1;
}

export function parseInline(text: string): MdInline[] {
  const out: MdInline[] = [];
  let buffer = "";
  const flush = () => {
    if (buffer) {
      out.push({ type: "text", text: buffer });
      buffer = "";
    }
  };
  let i = 0;
  while (i < text.length) {
    const ch = text[i];
    if (ch === "`") {
      let run = 1;
      while (text[i + run] === "`") run += 1;
      const marker = "`".repeat(run);
      const close = text.indexOf(marker, i + run);
      if (close >= 0) {
        flush();
        out.push({ type: "code", text: text.slice(i + run, close) });
        i = close + run;
        continue;
      }
    }
    // 反斜杠转义：`\*` 不当成强调。
    if (ch === "\\" && /[\\`*_#[\]|~.-]/.test(text[i + 1] ?? "")) {
      buffer += text[i + 1];
      i += 2;
      continue;
    }
    const bold = text.startsWith("**", i) ? "**" : text.startsWith("__", i) ? "__" : null;
    if (bold && canOpenEmphasis(text, i, bold)) {
      const close = findClosing(text, i + 2, bold);
      if (close > 0) {
        flush();
        out.push({ type: "strong", children: parseInline(text.slice(i + 2, close)) });
        i = close + 2;
        continue;
      }
    }
    if ((ch === "*" || ch === "_") && canOpenEmphasis(text, i, ch)) {
      const close = findClosing(text, i + 1, ch);
      if (close > 0) {
        flush();
        out.push({ type: "em", children: parseInline(text.slice(i + 1, close)) });
        i = close + 1;
        continue;
      }
    }
    if (ch === "[") {
      const label = text.indexOf("](", i + 1);
      const end = label > 0 ? text.indexOf(")", label + 2) : -1;
      if (label > 0 && end > label) {
        flush();
        out.push({
          type: "link",
          text: text.slice(i + 1, label),
          href: text.slice(label + 2, end),
        });
        i = end + 1;
        continue;
      }
    }
    buffer += ch;
    i += 1;
  }
  flush();
  return out;
}
