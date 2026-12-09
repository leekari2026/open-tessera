/**
 * 补全作用域：确定「光标所在的这条语句里，哪些表是可见的」。
 *
 * 先定位光标所在语句，再在该语句的 AST 里按字节区间找出
 * 光标命中的节点，只从该节点的表引用收集列。
 *
 * 这里不做完整 AST，但要做到「括号层级正确 + 语句类型正确」：
 * 1. 按偏移切出光标所在的那条语句；
 * 2. 从该语句里提取**当前作用域**的表引用（子查询/CTE 内部的不算外层）；
 * 3. 支持 SELECT / UPDATE / INSERT / DELETE / CTE。
 */

import {
  getBackendSpans,
  splitStatementsWithOffsets,
  stripNoise,
  type Dialect,
} from "./sqlLint";

/** 一个可见的表引用。 */
export type TableRef = {
  /** 表名（不含 schema）。 */
  table: string;
  /** schema / 库名；未写时为 null。 */
  schema: string | null;
  /** 别名；未写时为 null。 */
  alias: string | null;
  /** 该表引用在语句里的起始偏移（相对语句），用于判断光标是否在其中。 */
  at: number;
};

/** 光标所在语句的作用域。 */
export type StatementScope = {
  /** 该语句的完整文本。 */
  text: string;
  /** 该语句在全文中的起始偏移。 */
  from: number;
  /** 该语句在全文中的结束偏移（不含）。 */
  to: number;
  /** 光标相对语句起始的偏移。 */
  offset: number;
  /** 当前作用域可见的表引用，按出现顺序。 */
  tables: TableRef[];
  /** 语句是否声明了表（决定列候选要不要限定）。 */
  hasFrom: boolean;
  /** 光标是否处在语句的最开头（用于给语句级关键字）。 */
  atStatementStart: boolean;
  /** 光标前紧邻的 `.` 的父级限定符（如 `u` / `public.users`）。 */
  qualifier: string | null;
  /** 语句类别，用于决定候选种类。 */
  kind: "select" | "update" | "insert" | "delete" | "other";
};

/**
 * 结束「表位置」的关键字。
 *
 * 注意：`on` / `using` / `set` 在表列表里出现时，表列表已经结束；
 * 但 `set` 在 UPDATE 里是列位置的开头，需要单独处理。
 */
const TABLE_TERMINATORS = new Set([
  "where",
  "group",
  "order",
  "having",
  "limit",
  "offset",
  "union",
  "intersect",
  "except",
  "on",
  "using",
  "values",
  "returning",
  "window",
  "for",
  "lock",
  "into",
  "from",
  "join",
  "inner",
  "left",
  "right",
  "full",
  "cross",
  "natural",
  "outer",
  "straight_join",
  "as",
  // `UPDATE users SET ...` 的 SET：表位置到此结束。
  "set",
  // 常见子句起始词，避免被当成别名。
  "select",
  "insert",
  "update",
  "delete",
  "create",
  "drop",
  "alter",
  "table",
  "partition",
  "ignore",
  "use",
  "force",
  "index",
  "key",
  "procedure",
  "outfile",
  "dumpfile",
  "sql_calc_found_rows",
  "for",
]);

/** 不是表名的关键字。 */
const NON_TABLE_WORDS = new Set([
  "select",
  "lateral",
  "unnest",
  "values",
  "dual",
  "only",
  "with",
]);

/**
 * 出现在 `FROM` 之后、但其实是函数参数分隔的关键字。
 * 例如 `EXTRACT(YEAR FROM created_at)`、`TRIM(BOTH FROM name)`、
 * `SUBSTRING(x FROM 1 FOR 2)`。这些 `FROM` 在括号内且前面是函数名。
 */
const FUNCTION_FROM_PREFIX = new Set([
  "extract",
  "trim",
  "substring",
  "substr",
  "position",
  "overlay",
  "translate",
]);

type Token = {
  /** 小写文本（用于关键字比较）。 */
  lower: string;
  /** 原始文本（引号标识符已去掉引号）。 */
  text: string;
  /** 是否由引号包裹的标识符。 */
  quoted: boolean;
  kind: "word" | "punct";
  /** 相对语句起始的偏移。 */
  at: number;
  /** 结束偏移（不含）。 */
  end: number;
  /** 括号深度（该 token 所在层级）。 */
  depth: number;
};

/**
 * 把一条语句切成 token，保留偏移与括号深度。
 *
 * 用 `stripNoise` 把注释/字符串抹成等长空格，再在原串上按同一偏移取词：
 * - 字符串（`'...'`）被抹成空白，不会成为表名；
 * - 引号标识符（`` `x` `` / `"x"` / `[x]`）保留为**带 quoted 标记的单词**。
 */
function tokenize(statement: string, dialect: Dialect): Token[] {
  const tokens: Token[] = [];
  const cleaned = stripNoise(statement, dialect);
  let i = 0;
  let depth = 0;

  while (i < statement.length) {
    const raw = statement[i];
    const masked = cleaned[i];

    if (masked === " ") {
      i += 1;
      continue;
    }
    if (/\s/.test(raw)) {
      i += 1;
      continue;
    }

    // 引号标识符：stripNoise 会保留它（不是字符串字面量）。
    if (raw === "`" || raw === '"' || raw === "[") {
      const close = raw === "[" ? "]" : raw;
      let j = i + 1;
      let inner = "";
      while (j < statement.length) {
        if (statement[j] === close) {
          if (statement[j + 1] === close && close !== "]") {
            inner += close;
            j += 2;
            continue;
          }
          break;
        }
        inner += statement[j];
        j += 1;
      }
      const end = Math.min(j + 1, statement.length);
      if (inner.length > 0) {
        tokens.push({
          lower: inner.toLowerCase(),
          text: inner,
          quoted: true,
          kind: "word",
          at: i,
          end,
          depth,
        });
      }
      i = end;
      continue;
    }

    if (/[A-Za-z_\u4e00-\u9fa5]/.test(masked)) {
      let j = i;
      while (j < statement.length && /[A-Za-z0-9_$\u4e00-\u9fa5]/.test(cleaned[j])) j += 1;
      tokens.push({
        lower: statement.slice(i, j).toLowerCase(),
        text: statement.slice(i, j),
        quoted: false,
        kind: "word",
        at: i,
        end: j,
        depth,
      });
      i = j;
      continue;
    }

    if (raw === "(") {
      tokens.push({
        lower: "(",
        text: "(",
        quoted: false,
        kind: "punct",
        at: i,
        end: i + 1,
        depth,
      });
      depth += 1;
      i += 1;
      continue;
    }
    if (raw === ")") {
      depth = Math.max(0, depth - 1);
      tokens.push({
        lower: ")",
        text: ")",
        quoted: false,
        kind: "punct",
        at: i,
        end: i + 1,
        depth,
      });
      i += 1;
      continue;
    }

    tokens.push({
      lower: masked,
      text: raw,
      quoted: false,
      kind: "punct",
      at: i,
      end: i + 1,
      depth,
    });
    i += 1;
  }
  return tokens;
}

/** 判断 token 是否是某个关键字（引号标识符不算关键字）。 */
function isKeyword(token: Token | undefined, ...words: string[]): boolean {
  if (!token || token.kind !== "word" || token.quoted) return false;
  return words.includes(token.lower);
}

/** 判断 token 是否是标点。 */
function isPunct(token: Token | undefined, ch: string): boolean {
  return Boolean(token && token.kind === "punct" && token.text === ch);
}

/**
 * 从 token 流里提取**当前作用域**的表引用。
 *
 * 规则：
 * - 只收 `depth === 0` 的表引用（子查询/函数调用里的不算外层）；
 * - `FROM` / `JOIN` / `INTO` / `UPDATE` / `DELETE FROM` 之后是表位置；
 * - `EXTRACT(... FROM ...)` 这类函数里的 `FROM` 不算（见 `FUNCTION_FROM_PREFIX`）；
 * - 引号标识符（`` `users` `` / `"users"`）是合法表名。
 */
export function parseTableRefs(statement: string, dialect: Dialect = "generic"): TableRef[] {
  const tokens = tokenize(statement, dialect);
  const refs: TableRef[] = [];
  let expectTable = false;
  /** 是否正处在逗号分隔的表列表里。 */
  let inTableList = false;

  for (let i = 0; i < tokens.length; i += 1) {
    const token = tokens[i];

    if (token.kind === "punct") {
      if (isPunct(token, ",") && token.depth === 0 && inTableList) {
        expectTable = true;
      }
      continue;
    }

    // 只有顶层的关键字才影响状态。
    if (token.depth !== 0) continue;

    // 函数参数里的 FROM（`EXTRACT(YEAR FROM x)`）不算表位置。
    if (isKeyword(token, "from") && isFunctionFrom(tokens, i)) {
      expectTable = false;
      continue;
    }

    if (isKeyword(token, "from", "join", "into", "update")) {
      expectTable = true;
      inTableList = true;
      continue;
    }
    // `DELETE FROM` 里的 FROM 已覆盖；`REPLACE INTO` 的 INTO 也覆盖。
    if (TABLE_TERMINATORS.has(token.lower)) {
      expectTable = false;
      inTableList = false;
      continue;
    }
    if (!expectTable) continue;
    if (NON_TABLE_WORDS.has(token.lower)) {
      expectTable = false;
      continue;
    }

    // 读取 `a` / `a.b` / `a.b.c`（catalog.schema.table）。
    const parts: string[] = [token.text];
    let cursor = i + 1;
    while (
      cursor + 1 < tokens.length &&
      isPunct(tokens[cursor], ".") &&
      tokens[cursor].depth === 0 &&
      tokens[cursor + 1].kind === "word" &&
      tokens[cursor + 1].depth === 0
    ) {
      parts.push(tokens[cursor + 1].text);
      cursor += 2;
    }

    // 读别名：`AS alias` 或裸 alias。
    let alias: string | null = null;
    let after = cursor;
    if (isKeyword(tokens[after], "as") && tokens[after + 1]?.kind === "word") {
      alias = tokens[after + 1].text;
      after += 2;
    } else if (
      tokens[after]?.kind === "word" &&
      tokens[after].depth === 0 &&
      !TABLE_TERMINATORS.has(tokens[after].lower) &&
      !NON_TABLE_WORDS.has(tokens[after].lower) &&
      !tokens[after].quoted
    ) {
      alias = tokens[after].text;
      after += 1;
    }

    refs.push({
      table: parts[parts.length - 1],
      schema: parts.length > 1 ? parts[parts.length - 2] : null,
      alias,
      at: token.at,
    });

    expectTable = false;
    i = after - 1;
  }
  return refs;
}

/**
 * 判断位置 `index` 的 `FROM` 是否是函数参数里的分隔符。
 *
 * 判定：`FROM` 在括号内（depth > 0），且它前面最近的、同层的
 * 标识符是已知的带 `FROM` 语法的函数名（`EXTRACT` / `TRIM` / ...）。
 */
function isFunctionFrom(tokens: Token[], index: number): boolean {
  const token = tokens[index];
  if (token.depth === 0) return false;
  // 往前找同层的第一个 word（跳过 `(`）。
  for (let j = index - 1; j >= 0; j -= 1) {
    const previous = tokens[j];
    if (previous.kind === "punct") continue;
    if (previous.depth !== token.depth - 1 && previous.depth !== token.depth) {
      // 跳过嵌套括号；遇到更浅层说明函数名在更外层。
      if (previous.depth < token.depth - 1) break;
      continue;
    }
    return FUNCTION_FROM_PREFIX.has(previous.lower);
  }
  return false;
}

/**
 * 判断语句类别。
 *
 * 跳过 `WITH ... AS (...)` 的 CTE 定义，只看主查询的第一个动词。
 */
function statementKind(tokens: Token[]): StatementScope["kind"] {
  let i = 0;
  // 跳过 CTE 头部：`WITH [RECURSIVE] name [(cols)] AS ( ... ) [, ...]`。
  if (isKeyword(tokens[0], "with") && tokens[0].depth === 0) {
    i = 1;
    if (isKeyword(tokens[i], "recursive")) i += 1;
    while (i < tokens.length) {
      // 跳过 CTE 名字。
      if (tokens[i].kind !== "word") break;
      i += 1;
      // 可选的列名列表。
      if (isPunct(tokens[i], "(")) {
        let depth = 1;
        i += 1;
        while (i < tokens.length && depth > 0) {
          if (isPunct(tokens[i], "(")) depth += 1;
          else if (isPunct(tokens[i], ")")) depth -= 1;
          i += 1;
        }
      }
      if (!isKeyword(tokens[i], "as")) break;
      i += 1;
      // CTE 定义体。
      if (!isPunct(tokens[i], "(")) break;
      let depth = 1;
      i += 1;
      while (i < tokens.length && depth > 0) {
        if (isPunct(tokens[i], "(")) depth += 1;
        else if (isPunct(tokens[i], ")")) depth -= 1;
        i += 1;
      }
      // 还有下一个 CTE？
      if (!isPunct(tokens[i], ",")) break;
      i += 1;
    }
  }

  for (; i < tokens.length; i += 1) {
    const token = tokens[i];
    if (token.kind !== "word" || token.depth !== 0) continue;
    if (token.lower === "with") continue;
    if (token.lower === "select") return "select";
    if (token.lower === "update") return "update";
    if (token.lower === "insert" || token.lower === "replace") return "insert";
    if (token.lower === "delete") return "delete";
    return "other";
  }
  return "other";
}

/**
 * CTE 定义里的表引用不该算进主查询作用域。
 *
 * 做法：把 `WITH name AS ( ... )` 的括号内容整体排除，
 * 但保留 CTE 名字本身作为「表」（这样 `WITH x AS (...) SELECT * FROM x`
 * 里 `x.` 能解析到，只是拿不到列信息）。
 */
function cteNames(tokens: Token[]): { names: string[]; spans: [number, number][] } {
  const names: string[] = [];
  const spans: [number, number][] = [];
  for (let i = 0; i < tokens.length; i += 1) {
    if (!isKeyword(tokens[i], "with") || tokens[i].depth !== 0) continue;
    let cursor = i + 1;
    // 跳过 RECURSIVE。
    if (isKeyword(tokens[cursor], "recursive")) cursor += 1;
    while (cursor < tokens.length) {
      const name = tokens[cursor];
      if (name.kind !== "word") break;
      names.push(name.text);
      cursor += 1;
      // 可选的列名列表：`name (a, b) AS (...)`。
      if (isPunct(tokens[cursor], "(")) {
        while (cursor < tokens.length && !isPunct(tokens[cursor], ")")) cursor += 1;
        cursor += 1;
      }
      if (!isKeyword(tokens[cursor], "as")) break;
      cursor += 1;
      if (!isPunct(tokens[cursor], "(")) break;
      const start = tokens[cursor].at;
      let depth = 1;
      cursor += 1;
      while (cursor < tokens.length && depth > 0) {
        if (isPunct(tokens[cursor], "(")) depth += 1;
        else if (isPunct(tokens[cursor], ")")) depth -= 1;
        cursor += 1;
      }
      const end = cursor > 0 ? tokens[cursor - 1].end : start;
      spans.push([start, end]);
      if (!isPunct(tokens[cursor], ",")) break;
      cursor += 1;
    }
  }
  return { names, spans };
}

/**
 * 找到包含指定偏移的语句。
 *
 * 优先用后端切分结果（由 `cacheBackendSpans` 写入），因为它理解
 * `BEGIN...END` 块与 `DELIMITER`；后端结果未就绪时退回本地简化切分，
 * 保证不阻塞输入。
 */
export function statementAt(
  sql: string,
  offset: number,
  dialect: Dialect = "generic",
  connId?: string,
): { text: string; from: number; to: number } | null {
  const statements =
    (connId ? getBackendSpans(connId, sql) : null) ??
    splitStatementsWithOffsets(sql, dialect);
  for (const statement of statements) {
    if (offset >= statement.from && offset <= statement.to) {
      return statement;
    }
  }
  // 偏移正好落在语句之间的空白：归到前一条。
  let previous: { text: string; from: number; to: number } | null = null;
  for (const statement of statements) {
    if (statement.to <= offset) previous = statement;
  }
  return previous;
}

/**
 * 计算光标处的作用域。
 *
 * 返回 null 表示光标不在任何语句里（空文档），调用方按「语句开头」处理。
 */
export function scopeAtCursor(
  sql: string,
  cursor: number,
  dialect: Dialect = "generic",
  connId?: string,
): StatementScope | null {
  const statement = statementAt(sql, cursor, dialect, connId);
  if (!statement) return null;

  const offset = Math.max(0, Math.min(cursor - statement.from, statement.text.length));
  const before = statement.text.slice(0, offset);
  const tokens = tokenize(statement.text, dialect);
  const kind = statementKind(tokens);

  // 排除 CTE 定义体里的表引用。
  const { names: cteList, spans } = cteNames(tokens);
  const outsideCte = (ref: TableRef) =>
    !spans.some(([start, end]) => ref.at >= start && ref.at < end);

  let tables = parseTableRefs(statement.text, dialect).filter(outsideCte);

  // `INSERT INTO t` 在 MySQL 里也可能写作 `INSERT t`。
  if (kind === "insert" && tables.length === 0) {
    const insertRef = insertTarget(tokens);
    if (insertRef) tables = [insertRef];
  }

  // 光标前紧邻的限定符：`u` / `public.users`。
  const cleanedBefore = stripNoise(before, dialect);
  const qualifierMatch =
    /([A-Za-z_][A-Za-z0-9_$]*(?:\.[A-Za-z_][A-Za-z0-9_$]*)*)\.\s*$/.exec(cleanedBefore);
  let qualifier = qualifierMatch ? qualifierMatch[1] : null;
  // 引号限定符：`` `u`. `` / `"u".`
  if (!qualifier) {
    const quotedMatch = /(?:`([^`]+)`|"([^"]+)")\.\s*$/.exec(cleanedBefore);
    if (quotedMatch) qualifier = quotedMatch[1] ?? quotedMatch[2] ?? null;
  }

  // 语句开头：允许前导空白、注释，以及「正在输入的第一个词」。
  const withoutTrailingWord = cleanedBefore.replace(/[A-Za-z_][A-Za-z0-9_$]*\s*$/, "");
  const atStatementStart = withoutTrailingWord.trim().length === 0;

  // CTE 名字可以作为限定符（拿不到列，但能给出正确父级）。
  const tablesWithCte: TableRef[] = [...tables];
  for (const name of cteList) {
    if (!tablesWithCte.some((ref) => ref.table.toLowerCase() === name.toLowerCase())) {
      tablesWithCte.push({ table: name, schema: null, alias: null, at: 0 });
    }
  }

  return {
    text: statement.text,
    from: statement.from,
    to: statement.to,
    offset,
    tables: tablesWithCte,
    hasFrom: tablesWithCte.length > 0,
    atStatementStart,
    qualifier,
    kind,
  };
}

/** 取 `INSERT INTO <table>` 的目标表（处理 MySQL 的 `INSERT t` 写法）。 */
function insertTarget(tokens: Token[]): TableRef | null {
  for (let i = 0; i < tokens.length; i += 1) {
    if (tokens[i].depth !== 0) continue;
    if (!isKeyword(tokens[i], "insert", "replace")) continue;
    let cursor = i + 1;
    // 跳过修饰词。
    while (
      isKeyword(tokens[cursor], "ignore", "low_priority", "high_priority", "delayed", "into")
    ) {
      cursor += 1;
    }
    const name = tokens[cursor];
    if (!name || name.kind !== "word") return null;
    const parts = [name.text];
    let next = cursor + 1;
    while (isPunct(tokens[next], ".") && tokens[next + 1]?.kind === "word") {
      parts.push(tokens[next + 1].text);
      next += 2;
    }
    return {
      table: parts[parts.length - 1],
      schema: parts.length > 1 ? parts[parts.length - 2] : null,
      alias: null,
      at: name.at,
    };
  }
  return null;
}

/**
 * 按限定符解析到具体表。
 *
 * `u.` 走别名，`users.` 走表名，`public.users.` 走 schema+表名。
 * 解析不到时返回 null（调用方应给出空候选，而不是全量列）。
 */
export function resolveQualifier(
  scope: StatementScope,
  qualifier: string,
): TableRef | null {
  const lowered = qualifier.toLowerCase();
  // 先按别名匹配（别名优先，SQL 里别名会遮蔽表名）。
  for (const ref of scope.tables) {
    if (ref.alias && ref.alias.toLowerCase() === lowered) return ref;
  }
  // 再按 `schema.table` 或 `table` 匹配。
  for (const ref of scope.tables) {
    const qualified = ref.schema ? `${ref.schema}.${ref.table}` : ref.table;
    if (qualified.toLowerCase() === lowered) return ref;
  }
  for (const ref of scope.tables) {
    if (ref.table.toLowerCase() === lowered) return ref;
  }
  return null;
}
