/**
 * 值查看器的纯函数部分：十六进制编解码、hex dump、图片格式识别、XML 格式化。
 *
 * 不依赖 DOM，便于在 `npm run check` 里自检。
 */

import type { Cell } from "./types";
import { t } from "./i18n";

/** hex dump 最多显示的字节数。再大的值看开头一段就够，另存为有完整内容。 */
export const HEX_DUMP_LIMIT = 256 * 1024;

/** 十六进制文本转字节；遇到不合法的字符就停在那里。 */
export function hexToBytes(hex: string): Uint8Array<ArrayBuffer> {
  const clean = hex.trim();
  const out = new Uint8Array(Math.floor(clean.length / 2));
  let length = 0;
  while (length < out.length) {
    const pair = clean.slice(length * 2, length * 2 + 2);
    if (!/^[0-9a-f]{2}$/i.test(pair)) break;
    out[length] = Number.parseInt(pair, 16);
    length += 1;
  }
  return out.subarray(0, length);
}

export function bytesToHex(bytes: Uint8Array): string {
  let out = "";
  for (const byte of bytes) out += byte.toString(16).padStart(2, "0");
  return out;
}

export type HexDump = {
  text: string;
  /** 实际显示的字节数；小于总长度说明被截断了。 */
  shownBytes: number;
};

/**
 * 经典 hex dump：偏移、16 字节的十六进制、ASCII 列。
 *
 * ```
 * 00000000  89 50 4e 47 0d 0a 1a 0a  00 00 00 0d 49 48 44 52 |.PNG....IHDR|
 * ```
 */
export function hexDumpBytes(bytes: Uint8Array, limit = HEX_DUMP_LIMIT): HexDump {
  const shown = Math.min(bytes.length, limit);
  const lines: string[] = [];
  for (let offset = 0; offset < shown; offset += 16) {
    const end = Math.min(offset + 16, shown);
    let hex = "";
    let ascii = "";
    for (let i = offset; i < end; i += 1) {
      const byte = bytes[i];
      hex += `${byte.toString(16).padStart(2, "0")} `;
      // 第 8 个字节后面多一个空格，两半更容易对照。
      if (i % 8 === 7) hex += " ";
      ascii += byte >= 0x20 && byte < 0x7f ? String.fromCharCode(byte) : "·";
    }
    lines.push(
      `${offset.toString(16).padStart(8, "0")}  ${hex.padEnd(49, " ")} |${ascii}|`,
    );
  }
  return { text: lines.join("\n"), shownBytes: shown };
}

export type ImageKind = { mime: string; ext: string };

/** 按文件头识别图片格式；识别不出来返回 `null`。 */
export function sniffImage(bytes: Uint8Array): ImageKind | null {
  const starts = (...signature: number[]) =>
    signature.every((byte, index) => bytes[index] === byte);
  const asciiAt = (offset: number, length: number) =>
    String.fromCharCode(...bytes.subarray(offset, offset + length));
  if (starts(0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a)) {
    return { mime: "image/png", ext: "png" };
  }
  if (starts(0xff, 0xd8, 0xff)) return { mime: "image/jpeg", ext: "jpg" };
  if (starts(0x47, 0x49, 0x46, 0x38)) return { mime: "image/gif", ext: "gif" };
  if (starts(0x42, 0x4d)) return { mime: "image/bmp", ext: "bmp" };
  if (starts(0x52, 0x49, 0x46, 0x46) && asciiAt(8, 4) === "WEBP") {
    return { mime: "image/webp", ext: "webp" };
  }
  if (starts(0x00, 0x00, 0x01, 0x00)) return { mime: "image/x-icon", ext: "ico" };
  return null;
}

/** 文本值是不是一张 SVG 图。 */
export function isSvgText(text: string): boolean {
  const trimmed = text.trimStart();
  if (/^<svg[\s/>]/i.test(trimmed)) return true;
  return /^<\?xml/i.test(trimmed) && /<svg[\s/>]/i.test(text);
}

/** 文本值是不是可以直接交给 `<img>` 的地址（data URL / http / blob）。 */
export function isImageUrl(text: string): boolean {
  return /^(data:image\/|https?:\/\/|blob:)/i.test(text.trim());
}

/** 把 BLOB 当文本显示。不是合法 UTF-8 的字节会显示为替换字符。 */
export function bytesToText(bytes: Uint8Array): string {
  return new TextDecoder("utf-8").decode(bytes);
}

/** 去掉文件名里 Windows 不允许的字符，用作另存为的默认文件名。 */
export function safeFileStem(name: string): string {
  const cleaned = name.replace(/[\\/:*?"<>|\u0000-\u001f]/g, "_").trim();
  return cleaned || "value";
}

// ---------- XML ----------

/** 看起来是不是 XML（或 HTML）：以 `<` 开头、以 `>` 结尾。 */
export function looksLikeXml(text: string): boolean {
  return text.trimStart().startsWith("<") && text.trimEnd().endsWith(">");
}

type XmlToken =
  | { kind: "text"; value: string }
  | { kind: "open"; name: string; raw: string; selfClosing: boolean }
  | { kind: "close"; name: string; raw: string }
  | { kind: "other"; raw: string };

/** 找到标签的结束位置 `>`，跳过属性值里被引号包住的 `>`。 */
function findTagEnd(source: string, start: number): number {
  let quote: string | null = null;
  for (let i = start; i < source.length; i += 1) {
    const char = source[i];
    if (quote) {
      if (char === quote) quote = null;
    } else if (char === '"' || char === "'") {
      quote = char;
    } else if (char === ">") {
      return i;
    }
  }
  return -1;
}

/** 把 XML 拆成标签、文本、注释等片段；遇到认不出的结构返回 `null`。 */
function tokenizeXml(source: string): XmlToken[] | null {
  const tokens: XmlToken[] = [];
  let i = 0;
  while (i < source.length) {
    if (source[i] !== "<") {
      const next = source.indexOf("<", i);
      const end = next === -1 ? source.length : next;
      tokens.push({ kind: "text", value: source.slice(i, end) });
      i = end;
      continue;
    }
    const rest = source.slice(i);
    const closer = rest.startsWith("<!--")
      ? "-->"
      : rest.startsWith("<![CDATA[")
        ? "]]>"
        : rest.startsWith("<?")
          ? "?>"
          : null;
    if (closer) {
      const end = source.indexOf(closer, i);
      if (end === -1) return null;
      const stop = end + closer.length;
      tokens.push({ kind: "other", raw: source.slice(i, stop) });
      i = stop;
      continue;
    }
    const end = findTagEnd(source, i);
    if (end === -1) return null;
    const raw = source.slice(i, end + 1);
    // 属性值里可能有 `>`（v=">"），所以不能简单地排除尖括号：标签名之后的内容
    // 交给惰性匹配，由结尾的 `/>` 或 `>` 来定界。
    const match = /^<(\/?)([A-Za-z_][\w.:-]*)(?:\s.*?)?(\/?)>$/.exec(
      raw.replace(/\s+/g, " "),
    );
    if (!match) {
      // DOCTYPE 之类的声明按原样保留。
      if (raw.startsWith("<!")) {
        tokens.push({ kind: "other", raw });
        i = end + 1;
        continue;
      }
      return null;
    }
    if (match[1]) {
      tokens.push({ kind: "close", name: match[2], raw });
    } else {
      tokens.push({
        kind: "open",
        name: match[2],
        raw,
        selfClosing: match[3] === "/",
      });
    }
    i = end + 1;
  }
  return tokens;
}

export type XmlFormat = {
  text: string;
  /** 语法问题（标签不匹配、没有闭合等）；为 `null` 表示格式化成功。 */
  error: string | null;
};

/**
 * 缩进格式化 XML。
 *
 * 每个标签独占一行，文本内容缩进一层。发现标签不匹配或没有闭合时，
 * 返回原文并在 `error` 里说明问题，由界面提示。
 */
export function prettyXml(source: string): XmlFormat {
  if (!source.trim()) return { text: "", error: null };
  const tokens = tokenizeXml(source);
  if (!tokens) {
    return { text: source, error: t("无法识别的标签结构，已按原文显示") };
  }
  const pad = (depth: number) => "  ".repeat(Math.max(depth, 0));
  const lines: string[] = [];
  const stack: string[] = [];
  let depth = 0;
  // 上一行是不是刚开始的标签：是的话，闭合标签直接接在它后面（<a></a>）。
  let afterOpen = false;
  for (let index = 0; index < tokens.length; index += 1) {
    const token = tokens[index];
    // 只有一段内容的元素保持在一行：<item>x</item>、<item><![CDATA[…]]></item>。
    const next = tokens[index + 1];
    const afterNext = tokens[index + 2];
    const middle =
      next?.kind === "text"
        ? next.value.trim()
        : next?.kind === "other"
          ? next.raw
          : null;
    const inline =
      token.kind === "open" &&
      !token.selfClosing &&
      !!middle &&
      afterNext?.kind === "close" &&
      afterNext.name === token.name;
    if (inline && afterNext) {
      lines.push(`${pad(depth)}${token.raw}${middle}${afterNext.raw}`);
      index += 2;
      afterOpen = false;
      continue;
    }
    switch (token.kind) {
      case "text":
        if (!token.value.trim()) break;
        lines.push(`${pad(depth)}${token.value.trim()}`);
        afterOpen = false;
        break;
      case "open":
        lines.push(`${pad(depth)}${token.raw}`);
        if (token.selfClosing) {
          afterOpen = false;
        } else {
          stack.push(token.name);
          depth += 1;
          afterOpen = true;
        }
        break;
      case "close": {
        const expected = stack.pop();
        if (expected !== token.name) {
          return {
            text: source,
            error: `标签不匹配：期望 </${expected ?? t("(无)")}>，遇到 </${token.name}>`,
          };
        }
        depth -= 1;
        if (afterOpen && lines.length > 0) {
          lines[lines.length - 1] += token.raw;
        } else {
          lines.push(`${pad(depth)}${token.raw}`);
        }
        afterOpen = false;
        break;
      }
      default:
        lines.push(`${pad(depth)}${token.raw}`);
        afterOpen = false;
    }
  }
  if (stack.length > 0) {
    return {
      text: source,
      error: t("缺少闭合标签 </{0}>", { 0: stack[stack.length - 1] }),
    };
  }
  return { text: lines.join("\n"), error: null };
}

// ---------- 视图推断 ----------

export type ViewKind = "text" | "hex" | "json" | "xml" | "image";

/** 根据值与列类型推断可用的视图：文本 / Hex / 图片 / JSON / XML。 */
export function availableViews(value: Cell, typeName?: string | null): ViewKind[] {
  const views: ViewKind[] = ["text"];
  const type = (typeName ?? "").toLowerCase();
  const isBlob = typeof value === "object" && value !== null;
  if (isBlob || /blob|bytea|binary|varbinary|image/.test(type)) {
    views.push("hex", "image");
  }
  if (typeof value === "string") {
    const trimmed = value.trim();
    const looksJson =
      (trimmed.startsWith("{") && trimmed.endsWith("}")) ||
      (trimmed.startsWith("[") && trimmed.endsWith("]"));
    if (looksJson || /json/i.test(type)) views.push("json");
    if (looksLikeXml(value)) views.push("xml");
    // 文本列里存的图片地址或 SVG 也可以直接看图。
    if (isImageUrl(value) || isSvgText(value)) {
      if (!views.includes("image")) views.push("image");
    }
  }
  return views;
}
