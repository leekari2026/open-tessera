import { t } from "./i18n";
/**
 * 查询语言模型：同一个查询标签页，在不同数据库里是**不同的语言**。
 *
 * 编辑器按连接类型切换语言，不是所有连接都用 SQL：
 *
 * - SQL 驱动用各自的 SQL 方言（MySQL / PostgreSQL / SQLite / ClickHouse）；
 * - MongoDB 和 Redis 各用一套非 SQL 的命令语言。
 * - `libcc.dll` 里内置了按连接类型分组的提示表：Redis 部分是
 *   `REDIS_000001`…`REDIS_000601` 的片段记录，每条形如
 *   `"GET key"` + `"Get the value of key"`（命令语法 + 说明）；
 *   紧接着的 MongoDB 部分是 `$group` / `$match` 这类聚合阶段与操作符，
 *   每条形如 `"{ $match: ... }"` + 一句说明。
 * - `TDumpSQLREDISForm`（`FormTypeDumpSQLFile_REDIS`）说明 Redis 也有自己的
 *   导出形式，不能套用 SQL 的 `CREATE TABLE` / `INSERT`。
 *
 * 本模块把这三件事落成一张表：驱动 → 查询语言、提示内容、执行语义。
 * 编辑器、工具栏、空结果提示都从这里取，避免各处各写一套 if。
 */

/** 查询标签页的输入语言。 */
export type QueryLanguage = "sql" | "redis" | "mongo";

/** 一条命令提示，对应 `libcc.dll` 里 `命令语法` + `说明` 的成对记录。 */
export type CommandHint = {
  /** 语法骨架，例如 `ZADD key score member`。 */
  syntax: string;
  /** 一句说明，显示在补全项的 info 与语法提示条里。 */
  description: string;
  /** 分组标题，对应取证里的 `String Commands` / `Hash Commands`。 */
  group?: string;
};

/** 一个数据库的查询输入模型。 */
export type QueryLanguageModel = {
  language: QueryLanguage;
  /** 编辑器空文档时的占位提示（Monaco 的 placeholder 等价物）。 */
  placeholder: string;
  /** 运行按钮的提示语，例如「运行 SQL」/「运行命令」。 */
  runLabel: string;
  /** 空结果区的提示语。 */
  emptyHint: string;
  /** 格式化按钮是否可用（Redis/Mongo 的输入不是 SQL，格式化没有意义）。 */
  supportsFormat: boolean;
  /** 执行计划按钮是否可用。 */
  supportsExplain: boolean;
  /** 事务按钮是否可用。 */
  supportsTransaction: boolean;
  /** 代码大纲是否可用。 */
  supportsOutline: boolean;
  /** 代码片段是否可用。 */
  supportsSnippets: boolean;
  /** 语句分隔符；Redis/Mongo 一次一条，不分号拆分。 */
  statementSeparator: string;
};

const SQL_MODEL: QueryLanguageModel = {
  language: "sql",
  placeholder: "SELECT * FROM ...",
  runLabel: t("运行"),
  emptyHint: t("运行 SQL 后在这里查看结果"),
  supportsFormat: true,
  supportsExplain: true,
  supportsTransaction: true,
  supportsOutline: true,
  supportsSnippets: true,
  statementSeparator: ";",
};

const REDIS_MODEL: QueryLanguageModel = {
  language: "redis",
  placeholder: t("输入 Redis 命令，例如 GET foo / HGETALL user:1"),
  runLabel: t("运行命令"),
  emptyHint: t("运行 Redis 命令后在这里查看结果"),
  supportsFormat: false,
  supportsExplain: false,
  supportsTransaction: false,
  supportsOutline: false,
  supportsSnippets: true,
  statementSeparator: "\n",
};

const MONGO_MODEL: QueryLanguageModel = {
  language: "mongo",
  placeholder: t("输入 JSON 命令文档，例如 {\"find\":\"users\",\"limit\":20}"),
  runLabel: t("运行命令"),
  emptyHint: t("运行 MongoDB 命令后在这里查看结果"),
  supportsFormat: false,
  supportsExplain: false,
  supportsTransaction: false,
  supportsOutline: false,
  supportsSnippets: true,
  statementSeparator: "\n",
};

/** 驱动 → 查询语言模型。 */
export function queryLanguageOf(driver: string): QueryLanguageModel {
  switch (driver) {
    case "redis":
      return REDIS_MODEL;
    case "mongodb":
      return MONGO_MODEL;
    default:
      return SQL_MODEL;
  }
}

/** 该驱动的查询标签页是否用 SQL（决定要不要加载表/列目录做补全）。 */
export function isSqlDriver(driver: string): boolean {
  return queryLanguageOf(driver).language === "sql";
}

/**
 * Redis 命令提示表。
 *
 * 条目、分组名与说明取自 `libcc.dll` 的内置片段区（见文件头注释），
 * 顺序保持原文的编号顺序（`REDIS_0000xx` → 字符串、`0001xx` → 列表、
 * `0002xx` → 集合、`0003xx` → 有序集合、`0004xx` → 哈希、
 * `0005xx` → 流、`0006xx` → 事务）。
 */
export const REDIS_COMMANDS: CommandHint[] = [
  { syntax: "GET key", description: "Get the value of key", group: "String Commands" },
  {
    syntax: "SET key value",
    description: "Set key to hold the string value with optional expiry",
    group: "String Commands",
  },
  {
    syntax: "RPUSH key element",
    description: "Append element to a list",
    group: "List Commands",
  },
  {
    syntax: "LSET key element",
    description: "Sets the list element at index to element",
    group: "List Commands",
  },
  {
    syntax: "LREM key count element",
    description: "Removes the first count occurrences of elements equal to element",
    group: "List Commands",
  },
  {
    syntax: "LRANGE key start stop",
    description:
      "Returns the specified elements of the list. With 0 being the first element of the list and -1 being the last element",
    group: "List Commands",
  },
  {
    syntax: "SADD key member",
    description: "Append element to a set",
    group: "Set Commands",
  },
  {
    syntax: "SISMEMBER key member",
    description: "Determines whether member belong to the set",
    group: "Set Commands",
  },
  {
    syntax: "SREM key member",
    description: "Remove the specified member from the set",
    group: "Set Commands",
  },
  {
    syntax: "SMEMBERS key",
    description: "Returns all members of a set",
    group: "Set Commands",
  },
  {
    syntax: "ZADD key score member",
    description: "Append elements to a sorted set",
    group: "Sorted Set Commands",
  },
  {
    syntax: "ZREM key member",
    description: "Remove the specified member from the sorted set",
    group: "Sorted Set Commands",
  },
  {
    syntax: "ZRANGE key start stop [WITHSCORES]",
    description:
      "Returns the specified elements of the sorted set. With 0 being the first element of the list and -1 being the last element",
    group: "Sorted Set Commands",
  },
  {
    syntax: "HSET key field value",
    description: "Sets the specified fields to their respective values in the hash",
    group: "Hash Commands",
  },
  {
    syntax: "HDEL key field",
    description: "Removes the specified fields from the hash",
    group: "Hash Commands",
  },
  {
    syntax: "HKEYS key",
    description: "Returns all field names in the hash",
    group: "Hash Commands",
  },
  {
    syntax: "HGET key field",
    description: "Returns the value associated with field in the hash",
    group: "Hash Commands",
  },
  {
    syntax: "HGETALL key",
    description: "Returns all fields and values of the hash",
    group: "Hash Commands",
  },
  {
    syntax: "XADD key id field value",
    description: "Appends the specified stream entry to the stream at the specified key",
    group: "Stream Commands",
  },
  {
    syntax: "XDEL key id",
    description: "Removes the specified entries from a stream",
    group: "Stream Commands",
  },
  {
    syntax: "XRANGE key start end",
    description:
      "Returns the stream entries matching a given range of IDs. The - and + special IDs mean respectively the minimum ID possible and the maximum ID possible",
    group: "Stream Commands",
  },
  {
    syntax: "WATCH key\nGET key\nMULTI\nSET key new_value\nEXEC",
    description: "Update key value with a transaction",
    group: "Transaction Commands",
  },
];

/**
 * MongoDB 聚合阶段与查询操作符提示。
 *
 * 条目来自 `libcc.dll` 内置提示区（`$group` / `$match` 这类阶段与表达式操作符，
 * 每条都是「语法骨架 + 一句说明」）。这里收录查询框里最常用的部分。
 */
export const MONGO_OPERATORS: CommandHint[] = [
  {
    syntax: '{"find": "collection", "filter": {...}, "limit": 20}',
    description: t("查询集合文档（等价于 db.collection.find）"),
    group: "Commands",
  },
  {
    syntax: '{"count": "collection"}',
    description: t("统计集合文档数"),
    group: "Commands",
  },
  {
    syntax: '{"aggregate": "collection", "pipeline": [...], "cursor": {}}',
    description: t("执行聚合管道"),
    group: "Commands",
  },
  {
    syntax: '{"insert": "collection", "documents": [{...}]}',
    description: t("插入文档"),
    group: "Commands",
  },
  {
    syntax: '{"update": "collection", "updates": [{"q": {...}, "u": {...}}]}',
    description: t("更新文档"),
    group: "Commands",
  },
  {
    syntax: '{"delete": "collection", "deletes": [{"q": {...}, "limit": 1}]}',
    description: t("删除文档"),
    group: "Commands",
  },
  {
    syntax: '{ $match: { field: value } }',
    description: t("过滤文档，只把匹配的文档传给下一阶段"),
    group: "Aggregation Stages",
  },
  {
    syntax: "{ $group: { _id: expression, field: accumulator } }",
    description: t("按表达式分组并计算累加值"),
    group: "Aggregation Stages",
  },
  {
    syntax: "{ $project: { field: 1, computed: expression } }",
    description: t("选择或计算输出字段"),
    group: "Aggregation Stages",
  },
  {
    syntax: "{ $sort: { field: 1/-1 } }",
    description: t("按字段排序（1 升序，-1 降序）"),
    group: "Aggregation Stages",
  },
  {
    syntax: "{ $limit: number }",
    description: t("只输出前 n 个文档"),
    group: "Aggregation Stages",
  },
  {
    syntax: "{ $unwind: field }",
    description: t("把数组字段拆成多条文档"),
    group: "Aggregation Stages",
  },
  {
    syntax: "{ $lookup: { from: collection, localField: f, foreignField: f, as: alias } }",
    description: t("与另一个集合做左外连接"),
    group: "Aggregation Stages",
  },
  {
    syntax: '{ field: { $gt: value } }',
    description: t("大于比较（另有 $gte / $lt / $lte / $ne）"),
    group: "Query Operators",
  },
  {
    syntax: '{ field: { $in: [v1, v2] } }',
    description: t("字段值在给定数组中"),
    group: "Query Operators",
  },
  {
    syntax: "{ $and: [ condition1, condition2 ] }",
    description: t("所有条件都成立时返回 true"),
    group: "Query Operators",
  },
  {
    syntax: "{ $or: [ condition1, condition2 ] }",
    description: t("任一条件成立时返回 true"),
    group: "Query Operators",
  },
  {
    syntax: "{ $regex: pattern }",
    description: t("正则匹配"),
    group: "Query Operators",
  },
];

/** 取该语言的提示条目。SQL 走 `sqlKeywords`，这里只处理命令式驱动。 */
export function hintsFor(driver: string): CommandHint[] {
  switch (queryLanguageOf(driver).language) {
    case "redis":
      return REDIS_COMMANDS;
    case "mongo":
      return MONGO_OPERATORS;
    default:
      return [];
  }
}

/** 命令语法骨架里的首个词，就是补全时要匹配的命令名。 */
export function commandName(hint: CommandHint): string {
  const first = hint.syntax.split(/\s+/)[0] ?? "";
  // JSON 骨架（`{"find": ...}`）取引号里的命令名。
  const json = /^\{\s*"([A-Za-z_$][A-Za-z0-9_$]*)"/.exec(hint.syntax);
  if (json) return json[1];
  return first;
}

/** 当前行已经输入的首个 token（用于命令式补全的匹配）。 */
export function currentCommandToken(textBefore: string): string {
  const line = textBefore.slice(textBefore.lastIndexOf("\n") + 1);
  const match = /^\s*([A-Za-z_$][A-Za-z0-9_$]*)?$/.exec(line);
  return match?.[1] ?? "";
}
