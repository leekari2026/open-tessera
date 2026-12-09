/**
 * 用 Rust 的语法树替代前端正则的作用域解析。
 *
 * 问题：CodeMirror 的补全源必须**同步**返回结果，而调后端是异步的。
 *
 * 做法：编辑时防抖预解析，把结果按「文档版本 + 光标位置」缓存；
 * 补全时同步读缓存。缓存没命中就退回旧的 `sqlScope.ts` 实现，
 * 用户不会看到空白候选。
 *
 * 这比「补全时现调 IPC」快得多：补全每敲一个字符触发一次，
 * 一次 IPC 往返（哪怕只有 5ms）也会让输入明显发涩。
 */

import { invoke } from "./platform/core";
import type { Dialect } from "./sqlLint";

/** 后端返回的作用域。字段名与 `ScopeDto` 对齐。 */
export type RustScope = {
  tables: {
    name: string;
    schema: string | null;
    alias: string | null;
    depth: number;
  }[];
  expectsTable: boolean;
  expectsColumn: boolean;
  qualifier: string | null;
  kind: "query" | "dml" | "ddl" | "unknown";
};

type CacheEntry = {
  /** 文档内容。用它判断缓存是否还有效。 */
  doc: string;
  /** 光标位置。 */
  pos: number;
  scope: RustScope | null;
};

/**
 * CodeMirror 的光标位置是 UTF-16 码元偏移，Rust 侧的 `offset` 是字节偏移。
 *
 * 文本里只要有非 ASCII 字符（中文注释、全角标点、`─` 这类框线字符），
 * 两者就会分叉，直接把 UTF-16 偏移传过去会切在多字节字符中间。
 * 这里逐码元累加编码长度换算成字节偏移。
 */
export function utf16ToByteOffset(doc: string, pos: number): number {
  // 纯 ASCII 时两者相等，省掉一次扫描。
  // eslint-disable-next-line no-control-regex
  if (!/[^\x00-\x7F]/.test(doc)) return pos;
  let bytes = 0;
  const end = Math.min(pos, doc.length);
  for (let i = 0; i < end; i += 1) {
    const code = doc.charCodeAt(i);
    if (code < 0x80) {
      bytes += 1;
    } else if (code < 0x800) {
      bytes += 2;
    } else if (code >= 0xd800 && code <= 0xdbff) {
      // 代理对：两个码元合起来是 4 字节的字符，这里算一次并跳过低位。
      const low = doc.charCodeAt(i + 1);
      if (low >= 0xdc00 && low <= 0xdfff) {
        bytes += 4;
        i += 1;
      } else {
        // 落单的高位代理：编码器会替换成 U+FFFD，3 字节。
        bytes += 3;
      }
    } else {
      bytes += 3;
    }
  }
  return bytes;
}

let cache: CacheEntry | null = null;
/** 正在进行的请求，避免重复发。 */
let inflight: Promise<void> | null = null;
/** 上一次请求的文档，用于跳过无变化的重算。 */
let lastRequested: { doc: string; pos: number } | null = null;

/**
 * 同步取缓存的作用域。
 *
 * `pos` 允许有小幅偏移：光标在同一个单词内移动时，作用域不会变，
 * 直接复用能省掉一次解析。
 */
export function cachedScope(doc: string, pos: number): RustScope | null {
  if (!cache) return null;
  if (cache.doc !== doc) return null;
  // 光标移动不超过 32 字节时认为作用域不变。
  if (Math.abs(cache.pos - pos) > 32) return null;
  return cache.scope;
}

/**
 * 触发一次后台解析。编辑后调用，防抖由调用方负责。
 *
 * 结果写进缓存，下次 `cachedScope` 就能取到。
 */
export async function refreshScope(
  connId: string,
  doc: string,
  pos: number,
): Promise<void> {
  if (inflight) {
    await inflight;
  }
  // 文档和光标都没变，不必重算。
  if (
    lastRequested &&
    lastRequested.doc === doc &&
    lastRequested.pos === pos
  ) {
    return;
  }
  lastRequested = { doc, pos };

  inflight = (async () => {
    try {
      const scope = await invoke<RustScope | null>("scope_at", {
        connId,
        sql: doc,
        offset: utf16ToByteOffset(doc, pos),
      });
      cache = { doc, pos, scope };
    } catch {
      // 后端不可用：清掉缓存，让调用方退回正则实现。
      cache = null;
    } finally {
      inflight = null;
    }
  })();

  await inflight;
}

/** 清空缓存（切换连接或标签页时调用）。 */
export function clearScopeCache(): void {
  cache = null;
  lastRequested = null;
}

/** 语法诊断。`start`/`end` 是 Rust 侧的字节偏移。 */
export type RustDiagnostic = {
  start: number;
  end: number;
  message: string;
};

/**
 * 字节偏移转回 UTF-16 码元偏移，给 CodeMirror 当位置用。
 *
 * 和 `utf16ToByteOffset` 互为反函数。后端报的区间是按字节算的，
 * 直接拿去当编辑器位置用，遇到中文注释就会整体偏移。
 */
export function byteToUtf16Offset(doc: string, bytePos: number): number {
  // eslint-disable-next-line no-control-regex
  if (!/[^\x00-\x7F]/.test(doc)) return Math.min(bytePos, doc.length);
  let bytes = 0;
  for (let i = 0; i < doc.length; i += 1) {
    const code = doc.charCodeAt(i);
    // 当前字符占几个字节、几个码元。
    let width = 1;
    let units = 1;
    if (code >= 0xd800 && code <= 0xdbff) {
      const low = doc.charCodeAt(i + 1);
      if (low >= 0xdc00 && low <= 0xdfff) {
        width = 4;
        units = 2;
      } else {
        // 落单的高位代理，编码时会替换成 U+FFFD，3 字节。
        width = 3;
      }
    } else if (code >= 0x800) {
      width = 3;
    } else if (code >= 0x80) {
      width = 2;
    }
    // 目标位置落在这个字符内部（或正好是它的起点）时，归到字符起点。
    if (bytePos < bytes + width) return i;
    bytes += width;
    if (bytePos === bytes) return i + units;
    i += units - 1;
  }
  return doc.length;
}

/** 调后端做一次语法诊断，返回的区间已换算成编辑器位置。 */
export async function fetchDiagnostics(
  connId: string,
  doc: string,
): Promise<RustDiagnostic[]> {
  try {
    const found = await invoke<RustDiagnostic[]>("diagnostics", {
      connId,
      sql: doc,
    });
    // 后端按字节报位置，这里换成 UTF-16，否则含中文的文档高亮会错位。
    return found.map((diag) => ({
      start: byteToUtf16Offset(doc, diag.start),
      end: byteToUtf16Offset(doc, diag.end),
      message: diag.message,
    }));
  } catch {
    return [];
  }
}

/** 把 Rust 作用域里的表转成前端补全用的形状。 */
export function toTableRefs(scope: RustScope): {
  table: string;
  schema: string | null;
  alias: string | null;
  at: number;
}[] {
  return scope.tables.map((table) => ({
    table: table.name,
    schema: table.schema,
    alias: table.alias,
    // Rust 侧不给偏移，这里填 0：调用方只用 table/schema/alias 做名字匹配。
    at: 0,
  }));
}

/** 诊断的方言类型，保留给调用方做类型检查。 */
export type { Dialect };
