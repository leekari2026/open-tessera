// 函数 / 存储过程：参数解析、调用语句、行号换算。都是纯函数，自检在 selfTest.ts。
import { quoteIdent } from "./grouping";
import type { Routine } from "./types";
import { t } from "./i18n";

export type RoutineArgument = {
  name: string;
  type: string;
  /** 声明了默认值：可以不填。 */
  hasDefault: boolean;
};

/** 按顶层逗号拆分，括号和引号里的逗号不算（`numeric(10,2)`、`'a,b'`）。 */
function splitTopLevel(text: string): string[] {
  const parts: string[] = [];
  let depth = 0;
  let quote: string | null = null;
  let current = "";
  for (let index = 0; index < text.length; index += 1) {
    const char = text[index];
    if (quote) {
      current += char;
      // 引号里的引号写成两个（'it''s'），不是反斜杠转义。
      if (char === quote && text[index + 1] === quote) {
        current += text[index + 1];
        index += 1;
      } else if (char === quote) {
        quote = null;
      }
      continue;
    }
    if (char === "'" || char === '"' || char === "`") {
      quote = char;
      current += char;
    } else if (char === "(") {
      depth += 1;
      current += char;
    } else if (char === ")") {
      depth = Math.max(0, depth - 1);
      current += char;
    } else if (char === "," && depth === 0) {
      parts.push(current.trim());
      current = "";
    } else {
      current += char;
    }
  }
  if (current.trim()) parts.push(current.trim());
  return parts;
}

/** 去掉参数名外侧的引用（`"my arg"` → `my arg`，里面的双写还原）。 */
function unquote(name: string): string {
  if (name.length >= 2 && name.startsWith('"') && name.endsWith('"')) {
    return name.slice(1, -1).replace(/""/g, '"');
  }
  return name;
}

/**
 * 把 PostgreSQL 的参数签名拆成参数：`a integer, b text DEFAULT 'x'`。
 *
 * 签名里的参数模式（`IN` / `INOUT` / `VARIADIC`）只用于展示，不参与调用。
 */
export function parseRoutineArguments(signature: string): RoutineArgument[] {
  return splitTopLevel(signature).map((part) => {
    const withoutMode = part.replace(/^(IN|INOUT|VARIADIC)\s+/i, "");
    const match = withoutMode.match(/^("[^"]*"|`[^`]*`|\S+)\s+(.*)$/s);
    if (!match) {
      // 只有类型没有名字（`integer`）：位置参数，名字用序号。
      return { name: "", type: withoutMode.trim(), hasDefault: false };
    }
    const rest = match[2];
    const defaultAt = rest.search(/\s(?:DEFAULT|=)\s/i);
    const type = (defaultAt >= 0 ? rest.slice(0, defaultAt) : rest).trim();
    return {
      name: unquote(match[1]),
      type,
      hasDefault: defaultAt >= 0,
    };
  });
}

/** 参数在对话框里的显示名：没有名字时按位置编号。 */
export function argumentLabel(argument: RoutineArgument, index: number): string {
  return argument.name || t("参数 {0}", { 0: index + 1 });
}

/**
 * 调用语句。函数用 `SELECT * FROM`（标量、返回集合、返回 void 都适用），
 * 存储过程用 `CALL`。值由用户以 SQL 表达式填写，原样拼接。
 */
export function buildRoutineCall(
  routine: Pick<Routine, "name" | "kind">,
  namespace: string | null,
  driver: string,
  values: string[],
): string {
  const args = values.map((value) => value.trim() || "NULL").join(", ");
  const name = namespace
    ? `${quoteIdent(namespace, driver)}.${quoteIdent(routine.name, driver)}`
    : quoteIdent(routine.name, driver);
  return routine.kind === "procedure"
    ? `CALL ${name}(${args})`
    : `SELECT * FROM ${name}(${args})`;
}

/**
 * 这一行的断点服务器多半不会接受：空行、纯注释、`BEGIN` / `END` / `DECLARE` 这类
 * 不是语句的行。只是给界面一个提示，最终以服务器的答复为准。
 */
export function isStatementLine(body: string, debugLine: number): boolean {
  const text = (body.split("\n")[debugLine - 1] ?? "").trim();
  if (!text || text.startsWith("--")) return false;
  const first = text.split(/\s+/)[0].replace(/;$/, "").toUpperCase();
  return !["BEGIN", "END", "DECLARE", "THEN", "ELSE", "LOOP", "/*"].includes(first);
}

/** 函数体的行数；末尾的换行不算一行。 */
export function bodyLineCount(body: string): number {
  const lines = body.split("\n");
  if (lines[lines.length - 1] === "") lines.pop();
  return lines.length;
}
