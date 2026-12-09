// SQL 语言服务的前端适配层。
//
// 服务在 Rust 侧（`tessera-languageserver`），按语言服务协议的形状工作：
// 打开 / 变更文档，然后请求补全、悬停、诊断、文档符号。
// 这里只负责三件事：文档同步（didOpen / didChange）、请求转发、把返回的
// 字节偏移换算成编辑器用的 UTF-16 偏移。
import { invoke } from "./platform/core";
import type { Completion } from "@codemirror/autocomplete";
import { byteToUtf16Offset, utf16ToByteOffset } from "./rustScope";
import { PRIORITY, toCompletion, type CompletionKind } from "./sqlSchema";
import type { TableCatalog } from "./types";

export type LspCompletionKind =
  | "column"
  | "table"
  | "view"
  | "alias"
  | "keyword"
  | "function"
  | "join";

export type LspCompletionItem = {
  label: string;
  kind: LspCompletionKind;
  detail: string | null;
  documentation: string | null;
  /** 0 = 列，1 = 表，2 = 别名 / 函数，3 = 关键字。 */
  sort: number;
  /** 需要按不同文本插入时（表带别名、函数带括号、JOIN 带 ON）。 */
  insertText: string | null;
};

/** 外键关系（JOIN 候选与连接条件用）。 */
export type LspForeignKey = {
  table: string;
  columns: string[];
  refTable: string;
  refColumns: string[];
};

/** 函数 / 存储过程（补全与跳转定义用）。 */
export type LspRoutine = {
  name: string;
  kind: string;
  arguments: string;
  returnType: string | null;
};

/** 跳转到定义的目标。 */
export type LspDefinitionTarget = {
  kind: "table" | "view" | "routine";
  name: string;
  namespace: string | null;
};

export type LspHover = { text: string; start: number; end: number };
export type LspDiagnostic = { start: number; end: number; message: string };
export type LspSymbol = {
  action: string;
  objectKind: string;
  name: string;
  /** 从 1 数的行号。 */
  startLine: number;
  preview: string;
};

type LanguageResponse =
  | { kind: "initialized"; capabilities: string[] }
  | { kind: "completion"; items: LspCompletionItem[] }
  | { kind: "hover"; hover: LspHover | null }
  | { kind: "diagnostics"; diagnostics: LspDiagnostic[] }
  | { kind: "documentSymbols"; symbols: LspSymbol[] }
  | { kind: "definition"; target: LspDefinitionTarget | null }
  | { kind: "none"; reason: string };

type DocumentState = {
  dialect: string;
  namespace: string | null;
  /** 目录指纹：变了要重新打开文档（服务按打开时的目录出候选）。 */
  signature: string;
  catalog: TableCatalog[];
  text: string;
  version: number;
};

const documents = new Map<string, DocumentState>();

function catalogSignature(catalog: TableCatalog[]): string {
  let signature = "";
  for (const table of catalog) {
    signature += `${table.name}#${table.columns.length};`;
  }
  return signature;
}

async function send(request: Record<string, unknown>): Promise<LanguageResponse | null> {
  try {
    return await invoke<LanguageResponse>("language_request", { request });
  } catch {
    // 服务不可用不该影响编辑：调用方按「没有结果」处理。
    return null;
  }
}

export type SyncDocumentInput = {
  uri: string;
  /** 驱动的名字（`postgres` / `mysql` …）。 */
  dialect: string;
  namespace: string | null;
  catalog: TableCatalog[];
  text: string;
  /** 表名补全时怎么带别名：none / plain / as。 */
  tableAliasMode?: string;
  foreignKeys?: LspForeignKey[];
  routines?: LspRoutine[];
};

/** 除目录与文本之外的上下文指纹：变了也要重新打开文档。 */
function contextSignature(input: SyncDocumentInput): string {
  const mode = input.tableAliasMode ?? "plain";
  let signature = mode;
  for (const fk of input.foreignKeys ?? []) {
    signature += `|${fk.table}.${fk.columns.join(",")}>${fk.refTable}.${fk.refColumns.join(",")}`;
  }
  for (const routine of input.routines ?? []) {
    signature += `|${routine.kind}:${routine.name}(${routine.arguments})`;
  }
  return signature;
}

/**
 * 把编辑器里的文档同步给语言服务：第一次是打开，之后只发变更。
 * 目录变了要重新打开（关掉再开），服务才知道新的表结构。
 */
export async function syncDocument(input: SyncDocumentInput): Promise<void> {
  const signature = `${catalogSignature(input.catalog)}||${contextSignature(input)}`;
  const state = documents.get(input.uri);
  if (!state || state.dialect !== input.dialect || state.signature !== signature) {
    if (state) {
      await send({ kind: "didClose", uri: input.uri });
    }
    const version = (state?.version ?? 0) + 1;
    documents.set(input.uri, {
      dialect: input.dialect,
      namespace: input.namespace,
      signature,
      catalog: input.catalog,
      text: input.text,
      version,
    });
    await send({
      kind: "didOpen",
      uri: input.uri,
      version,
      dialect: input.dialect,
      namespace: input.namespace,
      text: input.text,
      catalog: input.catalog,
      // 目录被截断时只是少做一项语义检查；补全不受影响。
      catalogTruncated: false,
      tableAliasMode: input.tableAliasMode ?? "plain",
      foreignKeys: input.foreignKeys ?? [],
      routines: input.routines ?? [],
    });
    return;
  }
  if (state.text === input.text) return;
  state.text = input.text;
  state.version += 1;
  await send({ kind: "didChange", uri: input.uri, version: state.version, text: input.text });
}

export function closeDocument(uri: string): void {
  if (!documents.delete(uri)) return;
  void send({ kind: "didClose", uri });
}

function isOpen(uri: string): boolean {
  return documents.has(uri);
}

/** 补全候选。文档没打开时返回 null（调用方退回本地解析）。 */
export async function completionAt(
  uri: string,
  doc: string,
  utf16Pos: number,
): Promise<LspCompletionItem[] | null> {
  if (!isOpen(uri)) return null;
  const response = await send({
    kind: "completion",
    uri,
    offset: utf16ToByteOffset(doc, utf16Pos),
  });
  return response?.kind === "completion" ? response.items : null;
}

/** 跳转到定义：光标处的表 / 视图 / 函数。 */
export async function definitionAt(
  uri: string,
  doc: string,
  utf16Pos: number,
): Promise<LspDefinitionTarget | null> {
  if (!isOpen(uri)) return null;
  const response = await send({
    kind: "definition",
    uri,
    offset: utf16ToByteOffset(doc, utf16Pos),
  });
  return response?.kind === "definition" ? response.target : null;
}

/** 悬停信息；偏移已换算成 UTF-16。 */
export async function hoverAt(
  uri: string,
  doc: string,
  utf16Pos: number,
): Promise<{ text: string; from: number; to: number } | null> {
  if (!isOpen(uri)) return null;
  const response = await send({
    kind: "hover",
    uri,
    offset: utf16ToByteOffset(doc, utf16Pos),
  });
  if (response?.kind !== "hover" || !response.hover) return null;
  return {
    text: response.hover.text,
    from: byteToUtf16Offset(doc, response.hover.start),
    to: byteToUtf16Offset(doc, response.hover.end),
  };
}

/** 诊断（语法错误 + 「别名.列」不存在）。 */
export async function diagnosticsFor(
  uri: string,
  doc: string,
): Promise<{ from: number; to: number; message: string }[] | null> {
  if (!isOpen(uri)) return null;
  const response = await send({ kind: "diagnostics", uri });
  if (response?.kind !== "diagnostics") return null;
  return response.diagnostics.map((diagnostic) => ({
    from: byteToUtf16Offset(doc, diagnostic.start),
    to: byteToUtf16Offset(doc, diagnostic.end),
    message: diagnostic.message,
  }));
}

/** 文档符号（代码大纲）。 */
export async function symbolsFor(uri: string): Promise<LspSymbol[] | null> {
  if (!isOpen(uri)) return null;
  const response = await send({ kind: "documentSymbols", uri });
  return response?.kind === "documentSymbols" ? response.symbols : null;
}

/** 服务声明的能力；界面上暂时只用于诊断/补全的可用性判断。 */
export async function capabilities(): Promise<string[]> {
  const response = await send({ kind: "initialize" });
  return response?.kind === "initialized" ? response.capabilities : [];
}

/** 语言服务返回的候选 → 编辑器的补全项。 */
export function toCodeMirrorCompletion(item: LspCompletionItem): Completion {
  const kind = item.kind as CompletionKind;
  const completion = toCompletion({
    label: item.label,
    kind,
    boost: PRIORITY[kind] ?? PRIORITY.column,
    detail: item.detail ?? undefined,
    comment: item.documentation ?? undefined,
  });
  if (item.kind === "function") {
    // 函数补完把光标放进括号里，省一次左方向键。
    const insert = item.insertText ?? `${item.label}()`;
    const open = insert.indexOf("(");
    completion.apply = (view, _completion, from, to) => {
      view.dispatch({
        changes: { from, to, insert },
        selection: { anchor: open >= 0 ? from + open + 1 : from + insert.length },
      });
    };
  } else if (item.insertText) {
    completion.apply = item.insertText;
  }
  return completion;
}

/**
 * 第 `line`（从 1 数）行行首在文档里的 UTF-16 偏移。
 * 文档符号只给行号，跳转需要偏移。
 */
export function lineStartOffset(doc: string, line: number): number {
  if (line <= 1) return 0;
  let offset = 0;
  for (let index = 1; index < line; index += 1) {
    const next = doc.indexOf("\n", offset);
    if (next < 0) return doc.length;
    offset = next + 1;
  }
  return offset;
}
