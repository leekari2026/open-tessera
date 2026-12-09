/**
 * 代码片段库。
 *
 * - 内置片段按方言分组；
 * - 用户片段与内置片段分开标记（`SnippetIsPreset`）；
 * - 片段正文支持 `${n:默认值}` 占位符，插入后按 Tab 跳转（`TEEPlaceholder`）。
 */

import type { CompletionItem, CompletionKind } from "./sqlSchema";
import { PRIORITY } from "./sqlSchema";
import { t } from "./i18n";

export type Snippet = {
  /** 唯一 id；内置片段用 `preset:` 前缀。 */
  id: string;
  /** 列表里显示的名字，也是补全时输入的触发词。 */
  name: string;
  /** 说明，显示在补全项的 info 里。 */
  description?: string;
  /** 片段正文，支持 `${1:name}` 占位符。 */
  body: string;
  /** 适用方言；空数组表示通用。 */
  dialects: string[];
  /** 是否为内置片段（对应 `SnippetIsPreset`）。 */
  preset: boolean;
};

/** 内置片段：通用。 */
const GENERAL: Snippet[] = [
  {
    id: "preset:sel",
    name: "sel",
    description: "SELECT ... FROM ... WHERE",
    body: "SELECT ${1:*}\nFROM ${2:table}\nWHERE ${3:condition};",
    dialects: [],
    preset: true,
  },
  {
    id: "preset:ins",
    name: "ins",
    description: "INSERT INTO ... VALUES",
    body: "INSERT INTO ${1:table} (${2:columns})\nVALUES (${3:values});",
    dialects: [],
    preset: true,
  },
  {
    id: "preset:upd",
    name: "upd",
    description: "UPDATE ... SET ... WHERE",
    body: "UPDATE ${1:table}\nSET ${2:column} = ${3:value}\nWHERE ${4:condition};",
    dialects: [],
    preset: true,
  },
  {
    id: "preset:del",
    name: "del",
    description: "DELETE FROM ... WHERE",
    body: "DELETE FROM ${1:table}\nWHERE ${2:condition};",
    dialects: [],
    preset: true,
  },
  {
    id: "preset:cte",
    name: "cte",
    description: t("WITH 公共表表达式"),
    body: "WITH ${1:cte} AS (\n  SELECT ${2:*}\n  FROM ${3:table}\n)\nSELECT *\nFROM ${1:cte};",
    dialects: [],
    preset: true,
  },
  {
    id: "preset:case",
    name: "case",
    description: t("CASE WHEN 表达式"),
    body: "CASE\n  WHEN ${1:condition} THEN ${2:result}\n  ELSE ${3:default}\nEND",
    dialects: [],
    preset: true,
  },
  {
    id: "preset:tab",
    name: "createtable",
    description: t("CREATE TABLE 骨架"),
    body:
      "CREATE TABLE ${1:table} (\n  ${2:id} INT NOT NULL,\n  PRIMARY KEY (${2:id})\n);",
    dialects: [],
    preset: true,
  },
];

/** 内置片段：方言专有。 */
const DIALECT_SNIPPETS: Snippet[] = [
  {
    id: "preset:mysql.limit",
    name: "limit",
    description: t("MySQL 分页 LIMIT"),
    body: "LIMIT ${1:offset}, ${2:count}",
    dialects: ["mysql"],
    preset: true,
  },
  {
    id: "preset:mysql.upsert",
    name: "upsert",
    description: "MySQL INSERT ... ON DUPLICATE KEY UPDATE",
    body:
      "INSERT INTO ${1:table} (${2:columns})\nVALUES (${3:values})\nON DUPLICATE KEY UPDATE ${4:column} = VALUES(${4:column});",
    dialects: ["mysql"],
    preset: true,
  },
  {
    id: "preset:pg.returning",
    name: "returning",
    description: "PostgreSQL INSERT ... RETURNING",
    body: "INSERT INTO ${1:table} (${2:columns})\nVALUES (${3:values})\nRETURNING ${4:*};",
    dialects: ["postgres"],
    preset: true,
  },
  {
    id: "preset:pg.upsert",
    name: "onconflict",
    description: "PostgreSQL ON CONFLICT DO UPDATE",
    body:
      "INSERT INTO ${1:table} (${2:columns})\nVALUES (${3:values})\nON CONFLICT (${4:key}) DO UPDATE\nSET ${5:column} = EXCLUDED.${5:column};",
    dialects: ["postgres"],
    preset: true,
  },
  {
    id: "preset:pg.dollar",
    name: "dollar",
    description: t("PostgreSQL dollar-quote 函数体"),
    body: "$$ ${1:body} $$",
    dialects: ["postgres"],
    preset: true,
  },
  {
    id: "preset:sqlite.rowid",
    name: "rowid",
    description: t("SQLite rowid 查询"),
    body: "SELECT rowid, ${1:*}\nFROM ${2:table}\nLIMIT ${3:100};",
    dialects: ["sqlite"],
    preset: true,
  },
  {
    id: "preset:ch.limit",
    name: "chlimit",
    description: "ClickHouse LIMIT n BY",
    body: "LIMIT ${1:count} BY ${2:column}",
    dialects: ["clickhouse"],
    preset: true,
  },
];

export const PRESET_SNIPPETS: Snippet[] = [...GENERAL, ...DIALECT_SNIPPETS];

const STORAGE_KEY = "tessera.snippets";

/** 读取用户片段。存储损坏时返回空数组，不影响编辑器可用性。 */
export function loadUserSnippets(): Snippet[] {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return [];
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    return parsed
      .filter((item): item is Snippet => {
        if (typeof item !== "object" || item === null) return false;
        const candidate = item as Partial<Snippet>;
        return (
          typeof candidate.id === "string" &&
          typeof candidate.name === "string" &&
          typeof candidate.body === "string"
        );
      })
      .map((item) => ({
        ...item,
        dialects: Array.isArray(item.dialects) ? item.dialects : [],
        preset: false,
      }));
  } catch {
    return [];
  }
}

export function saveUserSnippets(snippets: Snippet[]): void {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(snippets));
  } catch {
    // 存储配额或隐私模式：片段只在本次会话可用，不阻断编辑。
  }
}

/**
 * 当前方言可用的片段，对应 `FShowDiffConnTypeSnippets`：
 * `dialects` 为空表示通用；否则必须包含当前驱动。
 */
export function snippetsFor(snippets: Snippet[], driver: string): Snippet[] {
  return snippets.filter(
    (snippet) => snippet.dialects.length === 0 || snippet.dialects.includes(driver),
  );
}

/** 片段 → 补全项。用户片段优先级略高于内置片段。 */
export function snippetItem(snippet: Snippet): CompletionItem {
  const kind: CompletionKind = "snippet";
  return {
    label: snippet.name,
    kind,
    boost: PRIORITY.snippet + (snippet.preset ? 0 : 20),
    detail: snippet.preset ? t("内置片段") : t("我的片段"),
    comment: snippet.description,
  };
}

/** 一个占位符在片段正文里的位置。 */
export type PlaceholderRange = {
  /** 在插入文本里的起始偏移。 */
  from: number;
  /** 在插入文本里的结束偏移（不含）。 */
  to: number;
  /** 占位符序号，决定 Tab 跳转顺序。 */
  index: number;
};

export type ExpandedSnippet = {
  /** 去掉 `${}` 语法后的实际插入文本。 */
  text: string;
  /** 按序号排序的占位符区间。 */
  placeholders: PlaceholderRange[];
};

/**
 * 展开片段正文：`${1:name}` → `name`，并记录每个占位符的位置。
 * 对应 `SetupTextAndPlaceholders`。
 */
export function expandSnippet(body: string): ExpandedSnippet {
  const text: string[] = [];
  const placeholders: PlaceholderRange[] = [];
  let cursor = 0;
  let outLength = 0;
  let autoIndex = 1;

  while (cursor < body.length) {
    const open = body.indexOf("${", cursor);
    if (open === -1) {
      const rest = body.slice(cursor);
      text.push(rest);
      outLength += rest.length;
      break;
    }
    const head = body.slice(cursor, open);
    text.push(head);
    outLength += head.length;

    const close = body.indexOf("}", open + 2);
    if (close === -1) {
      // 语法不完整：原样保留，避免吞掉用户内容。
      const rest = body.slice(open);
      text.push(rest);
      outLength += rest.length;
      break;
    }

    const inner = body.slice(open + 2, close);
    const colon = inner.indexOf(":");
    const indexText = colon === -1 ? inner : inner.slice(0, colon);
    const defaultValue = colon === -1 ? "" : inner.slice(colon + 1);
    const parsed = Number.parseInt(indexText, 10);
    // `${0}` 是 CodeMirror 约定的「最后停靠点」，必须保留为 0。
    // 无编号或非法编号按出现顺序自动编号（从 1 开始）。
    let index: number;
    if (Number.isFinite(parsed) && parsed >= 0) {
      index = parsed;
    } else {
      index = autoIndex;
      autoIndex += 1;
    }

    placeholders.push({
      from: outLength,
      to: outLength + defaultValue.length,
      index,
    });
    text.push(defaultValue);
    outLength += defaultValue.length;
    cursor = close + 1;
  }

  placeholders.sort((left, right) => left.index - right.index || left.from - right.from);
  return { text: text.join(""), placeholders };
}
