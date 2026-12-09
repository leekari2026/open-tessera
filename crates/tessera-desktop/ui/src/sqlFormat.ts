/**
 * SQL 格式化。
 *
 * 纯词法实现：不追求完美排版，只做「关键字大写 + 主子句换行 + 缩进」，
 * 保持字符串/注释/引号标识符原样。复杂排版交给后续的可选外部格式化器。
 *
 * 词法层的关键约束：多字符运算符必须整体成一个 token。`>=`、`:=`、`->>`、
 * `::`、`||` 一旦被拆成单字符，格式化结果就变成 `> =`、`: =` 这种语法错误，
 * 用户点一下「格式化」整段 SQL 就跑不了了。同理 MySQL 的 `@var` / `@@global.x`
 * 是变量名，不是「@ 运算符 + 标识符」。
 */

import { splitStatements, type Dialect } from "./sqlLint";

/** 需要独占一行的主子句关键字。 */
const CLAUSE_KEYWORDS = [
  "select",
  "from",
  "where",
  "group by",
  "having",
  "order by",
  "limit",
  "offset",
  "union all",
  "union",
  "insert into",
  "values",
  "update",
  "set",
  "delete from",
  "create table",
  "alter table",
  "drop table",
  "with",
  "returning",
  "on conflict",
  "on duplicate key update",
];

/** 需要换行但保持缩进的次子句。 */
const SUB_CLAUSE_KEYWORDS = ["left join", "right join", "inner join", "outer join", "join", "on", "and", "or"];

/** 保持大写的关键字集合（小写形式）。 */
const UPPER_KEYWORDS = new Set([
  ...CLAUSE_KEYWORDS,
  ...SUB_CLAUSE_KEYWORDS,
  "as",
  "distinct",
  "all",
  "case",
  "when",
  "then",
  "else",
  "end",
  "asc",
  "desc",
  "null",
  "not null",
  "is",
  "is not",
  "in",
  "not in",
  "exists",
  "not exists",
  "between",
  "like",
  "ilike",
  "create table",
  "alter table",
  "drop table",
  "primary key",
  "foreign key",
  "primary",
  "foreign",
  "unique",
  "constraint",
  "check",
  "not",
  "key",
  "references",
  "default",
  "count",
  "sum",
  "avg",
  "min",
  "max",
  "coalesce",
  "cast",
]);

/**
 * 多字符运算符，长的在前。
 *
 * 前五个是「紧贴」运算符（两侧不加空格）：类型转换 `::`、JSON 取值
 * `->` / `->>`、以及 PG 的 `#>` / `#>>`。其余按普通二元运算符处理。
 */
const OPERATORS = [
  "->>",
  "#>>",
  "<=>",
  "!~*",
  "::",
  ":=",
  ">=",
  "<=",
  "<>",
  "!=",
  "!<",
  "!>",
  "||",
  "&&",
  "<<",
  ">>",
  "@>",
  "<@",
  "?|",
  "?&",
  "~*",
  "!~",
  "->",
  "#>",
];

/** 两侧不留空格的运算符。 */
const TIGHT_OPERATORS = new Set(["::", "->", "->>", "#>", "#>>"]);

/** 后面紧跟 `(` 时仍要留一个空格的关键字（其余按函数调用处理）。 */
const SPACE_BEFORE_PAREN = new Set([
  "in",
  "values",
  "check",
  "exists",
  "not",
  "and",
  "or",
  "between",
  "when",
  "then",
  "else",
  "as",
  "on",
  "using",
  "select",
  "from",
  "where",
  "having",
  "by",
  "returning",
  "into",
  "join",
  "set",
  "update",
  "key",
  "unique",
  "constraint",
  "primary",
  "foreign",
  "union",
  "all",
  "any",
  "some",
  "over",
  "partition",
  "limit",
  "offset",
]);

/** 出现在这些词之后的一元正负号：`= -1`、`SELECT -1`。 */
const UNARY_CONTEXT_WORDS = new Set([
  "select",
  "and",
  "or",
  "not",
  "when",
  "then",
  "else",
  "where",
  "set",
  "values",
  "by",
  "returning",
  "between",
  "in",
  "like",
  "as",
]);

/**
 * 这些子句后面紧跟的是一个表名。
 *
 * `INSERT INTO users (a, b)` 的表名与列清单之间有空格，而 `count(*)` 的
 * 函数名与括号之间没有——只看前一个字符分不出来，得知道它是不是表名。
 */
const TABLE_CLAUSE_KEYWORDS = new Set([
  "create table",
  "alter table",
  "insert into",
  "delete from",
  "update",
  "from",
  "join",
  "left join",
  "right join",
  "inner join",
  "outer join",
]);

type BracketKind = "function" | "list" | "constraint" | "plain";

/** 括号前是这些词时，括号里是逗号分隔的列表（IN / VALUES / CHECK…）。 */
const LIST_PAREN_WORDS = new Set([
  "in",
  "values",
  "check",
  "using",
  "over",
  "partition",
  "any",
  "some",
  "all",
]);

/** 这些词后面的括号是分组 / 子查询，不是函数调用。 */
const RESERVED_NON_FUNCTION = new Set([
  ...CLAUSE_KEYWORDS,
  ...SUB_CLAUSE_KEYWORDS,
  "case",
  "when",
  "then",
  "else",
  "end",
  "as",
  "distinct",
  "all",
  "any",
  "some",
  "not",
  "exists",
  "not exists",
  "in",
  "between",
  "like",
  "ilike",
  "is",
  "is not",
  "null",
  "not null",
  "asc",
  "desc",
  "default",
  "references",
  "primary key",
  "foreign key",
  "unique",
  "constraint",
  "check",
  "by",
  "create table",
  "alter table",
  "drop table",
]);

function bracketKind(
  previous: string,
  prev: Token | null,
  prevIsTableName: boolean,
): BracketKind {
  if (prevIsTableName) return "constraint";
  if (LIST_PAREN_WORDS.has(previous)) return "list";
  if (previous.endsWith("key") || previous === "unique" || previous === "constraint") {
    return "constraint";
  }
  if (
    prev !== null &&
    prev.kind === "word" &&
    !RESERVED_NON_FUNCTION.has(previous) &&
    !previous.includes(" ")
  ) {
    return "function";
  }
  return "plain";
}

type Token = {
  kind: "word" | "space" | "punct" | "string" | "comment";
  text: string;
};

/** 从 `index` 起匹配最长的一个多字符运算符。 */
function matchOperator(sql: string, index: number): string | null {
  for (const operator of OPERATORS) {
    if (sql.startsWith(operator, index)) return operator;
  }
  return null;
}

/** 把 SQL 切成词、空白、标点、字符串与注释（字符串与注释原样保留）。 */
function tokenize(sql: string, dialect: Dialect): Token[] {
  const tokens: Token[] = [];
  const mysql = dialect === "mysql";
  let i = 0;
  while (i < sql.length) {
    const ch = sql[i];
    const next = sql[i + 1];

    if (ch === "-" && next === "-") {
      const end = sql.indexOf("\n", i);
      const stop = end === -1 ? sql.length : end;
      tokens.push({ kind: "comment", text: sql.slice(i, stop) });
      i = stop;
      continue;
    }
    // `#` 只有 MySQL 是行注释；其他方言里它是运算符。
    if (ch === "#" && mysql) {
      const end = sql.indexOf("\n", i);
      const stop = end === -1 ? sql.length : end;
      tokens.push({ kind: "comment", text: sql.slice(i, stop) });
      i = stop;
      continue;
    }
    if (ch === "/" && next === "*") {
      const end = sql.indexOf("*/", i + 2);
      const stop = end === -1 ? sql.length : end + 2;
      tokens.push({ kind: "comment", text: sql.slice(i, stop) });
      i = stop;
      continue;
    }
    // PG dollar-quote：`$$...$$` 或 `$tag$...$tag$` 整段是字符串，
    // 里面的分号与关键字都不能参与排版。
    if (ch === "$" && dialect === "postgres") {
      const match = /^\$([A-Za-z_][A-Za-z0-9_]*)?\$/.exec(sql.slice(i));
      if (match) {
        const tag = match[0];
        const bodyStart = i + tag.length;
        const end = sql.indexOf(tag, bodyStart);
        const stop = end === -1 ? sql.length : end + tag.length;
        tokens.push({ kind: "string", text: sql.slice(i, stop) });
        i = stop;
        continue;
      }
    }
    if (ch === "'" || ch === '"' || ch === "`" || ch === "[") {
      const close = ch === "[" ? "]" : ch;
      let j = i + 1;
      while (j < sql.length) {
        // MySQL 的字符串支持反斜杠转义；反引号与方括号标识符不支持。
        if (sql[j] === "\\" && mysql && ch !== "`" && ch !== "[") {
          j += 2;
          continue;
        }
        if (sql[j] === close) {
          if (sql[j + 1] === close && close !== "]") {
            j += 2;
            continue;
          }
          j += 1;
          break;
        }
        j += 1;
      }
      tokens.push({ kind: "string", text: sql.slice(i, j) });
      i = j;
      continue;
    }
    if (/\s/.test(ch)) {
      let j = i;
      while (j < sql.length && /\s/.test(sql[j])) j += 1;
      tokens.push({ kind: "space", text: sql.slice(i, j) });
      i = j;
      continue;
    }
    // MySQL 用户变量 `@x` / 系统变量 `@@global.max_connections`：
    // 整串是一个名字，不能拆成 `@` + `x`，更不能拆成 `@ @ global`。
    if (ch === "@" && !(next === ">")) {
      let j = i + 1;
      if (sql[j] === "@") j += 1;
      while (j < sql.length && /[A-Za-z0-9_$.\u4e00-\u9fa5]/.test(sql[j])) j += 1;
      tokens.push({ kind: "word", text: sql.slice(i, j) });
      i = j;
      continue;
    }
    if (/[A-Za-z_\u4e00-\u9fa5]/.test(ch)) {
      let j = i;
      while (j < sql.length && /[A-Za-z0-9_$\u4e00-\u9fa5]/.test(sql[j])) j += 1;
      tokens.push({ kind: "word", text: sql.slice(i, j) });
      i = j;
      continue;
    }
    // 数字（含小数与指数）：必须整体成一个 token，否则 `10` 会被拆成 `1` `0`。
    if (/[0-9]/.test(ch)) {
      let j = i;
      while (j < sql.length && /[0-9]/.test(sql[j])) j += 1;
      if (sql[j] === "." && /[0-9]/.test(sql[j + 1] ?? "")) {
        j += 1;
        while (j < sql.length && /[0-9]/.test(sql[j])) j += 1;
      }
      if (/[eE]/.test(sql[j] ?? "")) {
        const sign = /[+-]/.test(sql[j + 1] ?? "") ? 2 : 1;
        if (/[0-9]/.test(sql[j + sign] ?? "")) {
          j += sign;
          while (j < sql.length && /[0-9]/.test(sql[j])) j += 1;
        }
      }
      tokens.push({ kind: "word", text: sql.slice(i, j) });
      i = j;
      continue;
    }
    const operator = matchOperator(sql, i);
    if (operator) {
      tokens.push({ kind: "punct", text: operator });
      i += operator.length;
      continue;
    }
    tokens.push({ kind: "punct", text: ch });
    i += 1;
  }
  return tokens;
}

/** 检查从 `index` 起的连续单词是否拼成某个多词关键字。 */
function matchPhrase(
  tokens: Token[],
  index: number,
  phrases: string[],
): { phrase: string; consumed: number } | null {
  const words: { text: string; at: number }[] = [];
  let cursor = index;
  while (cursor < tokens.length && words.length < 4) {
    const token = tokens[cursor];
    if (token.kind === "space") {
      cursor += 1;
      continue;
    }
    if (token.kind !== "word") break;
    words.push({ text: token.text.toLowerCase(), at: cursor });
    cursor += 1;
  }
  for (const phrase of phrases) {
    const parts = phrase.split(" ");
    if (parts.length > words.length) continue;
    if (parts.every((part, offset) => words[offset].text === part)) {
      return { phrase, consumed: words[parts.length - 1].at };
    }
  }
  return null;
}

export type FormatOptions = {
  /** 关键字大写（默认 true）；`keywordCase` 优先。 */
  upperCaseKeywords?: boolean;
  /** 关键字大小写：upper / lower / preserve。 */
  keywordCase?: "upper" | "lower" | "preserve";
  /** 逗号位置：after（默认）或 before（换行时逗号在行首）。 */
  commaPosition?: "after" | "before";
  /** SELECT 列清单每项一行（默认 false，保持单行）。 */
  breakSelectList?: boolean;
  /** 多条语句之间空一行（默认 true）。 */
  blankLineBetweenStatements?: boolean;
  /** 每个缩进层级的空格数（默认 2）。 */
  indent?: number;
  /**
   * 方言。决定 `#` 是否算注释、`$$` 是否算字符串。
   * 默认 `generic`，与 `sqlLint.splitStatements` 一致。
   */
  dialect?: Dialect;
};

/**
 * 格式化一段 SQL。语句之间保留一个空行。
 * 格式化失败（例如极端输入）时返回原文，不抛异常。
 */
export function formatSql(sql: string, options: FormatOptions = {}): string {
  const keywordCase =
    options.keywordCase ??
    (options.upperCaseKeywords === false ? "preserve" : "upper");
  const commaPosition = options.commaPosition ?? "after";
  const breakSelectList = options.breakSelectList ?? false;
  const blankLine = options.blankLineBetweenStatements ?? true;
  const indentWidth = options.indent ?? 2;
  const dialect = options.dialect ?? "generic";
  try {
    // 客户端指令 `DELIMITER` 与存储过程/函数/触发器体里都有自己的分号，
    // 前端切分器不认块结构，硬排会把这些语句切碎。原样返回比改坏安全。
    if (/^[ \t]*DELIMITER\b/im.test(sql)) return sql;
    if (
      /\b(?:create|alter)\s+(?:or\s+replace\s+)?(?:procedure|function|trigger)\b/i.test(
        sql,
      )
    ) {
      return sql;
    }
    const statements = splitStatements(sql, dialect);
    if (statements.length === 0) return sql;
    // splitStatements 按分号切分，所以除最后一条外每条都以分号结尾；
    // 最后一条是否带分号取决于原文。恢复分号，保证格式化可重复执行。
    const trailingSemicolon = /;\s*$/.test(sql);
    const formatted = statements
      .map((statement, index) => {
        const text = formatOne(
          statement,
          keywordCase,
          commaPosition,
          breakSelectList,
          indentWidth,
          dialect,
        );
        if (text.trim().length === 0) return "";
        const needsSemicolon =
          index < statements.length - 1 || trailingSemicolon;
        return needsSemicolon ? `${text};` : text;
      })
      .filter((text) => text.length > 0);
    return formatted.join(blankLine ? "\n\n" : "\n");
  } catch {
    return sql;
  }
}

function formatOne(
  sql: string,
  keywordCase: "upper" | "lower" | "preserve",
  commaPosition: "after" | "before",
  breakSelectList: boolean,
  indentWidth: number,
  dialect: Dialect,
): string {
  const tokens = tokenize(sql.trim(), dialect);
  const lines: string[] = [];
  let current = "";
  let depth = 0;
  /** 当前行开始时的括号深度；缩进按它算，`(` 与 `)` 不会把行首推歪。 */
  let lineDepth = 0;
  /** 上一个非空白 token，用于判断该不该补空格。 */
  let prev: Token | null = null;
  /** 刚输出过紧贴运算符或一元符号：紧随的 token 不加空格。 */
  let tightNext = false;
  /** 还没配对的 `BETWEEN` 个数：它后面的第一个 `AND` 不是子句断行点。 */
  let pendingBetween = 0;
  /** 刚输出过子句关键字，下一个词是表名（`INSERT INTO users (a)` 的括号要留空格）。 */
  let expectTableName = false;
  /** 上一个词是表名：紧随的 `(` 按列清单处理，不加空格。 */
  let prevIsTableName = false;
  /** 括号类型栈：函数 / 列清单或 IN 列表 / 约束 / 普通分组。 */
  const brackets: { kind: BracketKind; multiline: boolean }[] = [];
  /** 当前在 SELECT 的列清单里：逗号要换行。 */
  let inSelectList = false;
  /** 换行后的额外缩进（SELECT 列清单续行）。 */
  let extraIndent = 0;

  const keyword = (text: string): string =>
    keywordCase === "upper"
      ? text.toUpperCase()
      : keywordCase === "lower"
        ? text.toLowerCase()
        : text;

  const append = (text: string, space: boolean) => {
    if (current.length === 0) {
      lineDepth = depth;
    } else if (space && !current.endsWith(" ")) {
      current += " ";
    }
    current += text;
  };

  const flush = () => {
    const text = current.trimEnd();
    if (text.length > 0) {
      lines.push(
        " ".repeat(lineDepth * indentWidth + extraIndent) + text,
      );
    }
    current = "";
    prev = null;
    tightNext = false;
    extraIndent = 0;
    // 记住这个括号里已经断过行：关闭时要把 `)` 放到独立一行，
    // 否则 CTE / 子查询会以 `... '7 days')` 收尾。
    if (brackets.length > 0) brackets[brackets.length - 1].multiline = true;
  };

  const spaceBefore = (token: Token): boolean => {
    if (tightNext || prev === null) return false;
    // 括号与限定名后面不加空格：`f(a)`、`t.a`。
    return prev.text !== "(" && prev.text !== ".";
  };

  for (let i = 0; i < tokens.length; i += 1) {
    const token = tokens[i];
    if (token.kind === "space") continue;

    if (token.kind === "string") {
      append(token.text, spaceBefore(token));
      tightNext = false;
      prev = token;
      prevIsTableName = false;
      expectTableName = false;
      continue;
    }
    if (token.kind === "comment") {
      append(token.text, spaceBefore(token));
      tightNext = false;
      prev = token;
      prevIsTableName = false;
      expectTableName = false;
      // 行注释吃掉它后面的整行，必须换行；块注释可以留在行内。
      if (token.text.startsWith("--") || token.text.startsWith("#")) flush();
      continue;
    }

    if (token.kind === "punct") {
      const text = token.text;
      if (text === "(") {
        const previous = prev?.text.toLowerCase() ?? "";
        const tight =
          prev !== null &&
          (prev.kind === "word" || prev.kind === "string") &&
          !prevIsTableName &&
          !SPACE_BEFORE_PAREN.has(previous);
        brackets.push({
          kind: bracketKind(previous, prev, prevIsTableName),
          multiline: false,
        });
        append("(", !tight && spaceBefore(token));
        depth += 1;
        tightNext = false;
        prev = token;
        prevIsTableName = false;
        expectTableName = false;
        continue;
      }
      if (text === ")") {
        const bracket = brackets.pop();
        depth = Math.max(0, depth - 1);
        // 普通分组（CTE / 子查询）跨行时，右括号单独一行并对齐到开头；
        // 函数参数、IN 列表与约束括号始终贴着最后一个参数。
        if (bracket?.kind === "plain" && bracket.multiline) {
          flush();
          lineDepth = depth;
          current = " ".repeat(depth * indentWidth) + ")";
        } else {
          current = current.trimEnd() + ")";
        }
        tightNext = false;
        prev = token;
        continue;
      }
      if (text === ",") {
        if (breakSelectList && inSelectList && depth === 0) {
          if (commaPosition === "before") {
            flush();
            extraIndent = indentWidth;
            append(",", false);
          } else {
            current = current.trimEnd() + ",";
            flush();
            extraIndent = indentWidth;
          }
        } else {
          current = current.trimEnd() + ", ";
        }
        tightNext = false;
        prev = token;
        continue;
      }
      if (text === ";") {
        current = current.trimEnd() + ";";
        flush();
        continue;
      }
      if (text === ".") {
        current = current.trimEnd() + ".";
        tightNext = true;
        prev = token;
        continue;
      }
      if (TIGHT_OPERATORS.has(text)) {
        current = current.trimEnd() + text;
        tightNext = true;
        prev = token;
        continue;
      }
      // `COUNT(*)`：括号后的星号是通配符，不是乘号。
      if (text === "*" && prev !== null && prev.text === "(") {
        current += "*";
        tightNext = false;
        prev = token;
        continue;
      }
      // 一元正负号：前一个 token 不是值，就当作符号而不是减号。
      if (text === "-" || text === "+") {
        const prevIsValue =
          prev !== null &&
          (prev.kind === "string" ||
            prev.text === ")" ||
            (prev.kind === "word" &&
              !UNARY_CONTEXT_WORDS.has(prev.text.toLowerCase())));
        if (!prevIsValue) {
          append(text, spaceBefore(token));
          tightNext = true;
          prev = token;
          continue;
        }
      }
      append(text, spaceBefore(token));
      tightNext = false;
      prev = token;
      continue;
    }

    // word
    const clause = matchPhrase(tokens, i, CLAUSE_KEYWORDS);
    if (clause) {
      // 函数参数 / IN 列表 / 窗口定义里的子句关键字不换行：
      // `row_number() over (partition by x ORDER BY y)` 应保持一行。
      const inline = brackets.length > 0 && brackets[brackets.length - 1].kind !== "plain";
      if (!inline) flush();
      const text = keyword(clause.phrase);
      append(text, inline ? spaceBefore(token) : false);
      i = clause.consumed;
      prev = { kind: "word", text };
      if (depth === 0) inSelectList = clause.phrase === "select";
      expectTableName = TABLE_CLAUSE_KEYWORDS.has(clause.phrase);
      prevIsTableName = false;
      continue;
    }
    const sub = matchPhrase(tokens, i, SUB_CLAUSE_KEYWORDS);
    if (sub) {
      // `BETWEEN a AND b` 里的 AND 属于表达式，不是子句分隔。
      if (sub.phrase === "and" && pendingBetween > 0) {
        pendingBetween -= 1;
        const text = keyword("and");
        append(text, spaceBefore(token));
        i = sub.consumed;
        tightNext = false;
        prev = { kind: "word", text };
        continue;
      }
      // 函数参数、列清单、约束里的 AND / OR 是表达式的一部分，不是子句。
      if (
        (sub.phrase === "and" || sub.phrase === "or") &&
        brackets.length > 0 &&
        brackets[brackets.length - 1].kind !== "plain"
      ) {
        const text = keyword(sub.phrase);
        append(text, spaceBefore(token));
        i = sub.consumed;
        tightNext = false;
        prev = { kind: "word", text };
        continue;
      }
      flush();
      const isJoin = sub.phrase.includes("join");
      const text = keyword(sub.phrase);
      append(isJoin ? text : " ".repeat(indentWidth) + text, false);
      i = sub.consumed;
      tightNext = false;
      prev = { kind: "word", text };
      continue;
    }
    const lower = token.text.toLowerCase();
    if (lower === "between") pendingBetween += 1;
    const word = UPPER_KEYWORDS.has(lower) ? keyword(token.text) : token.text;
    append(word, spaceBefore(token));
    tightNext = false;
    prev = token;
    prevIsTableName = expectTableName;
    expectTableName = false;
  }
  flush();
  return lines.join("\n");
}

/** 单行压缩：把连续空白折成一个空格，去掉子句换行。 */
export function minifySql(sql: string, dialect: Dialect = "generic"): string {
  const tokens = tokenize(sql, dialect);
  let out = "";
  for (const token of tokens) {
    if (token.kind === "space") {
      if (out.length > 0 && !out.endsWith(" ")) out += " ";
      continue;
    }
    out += token.text;
  }
  return out.replace(/\s*([,;])\s*/g, "$1 ").replace(/\s+/g, " ").trim();
}
