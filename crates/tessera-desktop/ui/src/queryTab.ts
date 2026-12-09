/**
 * 查询标签页的「上下文」：连的是哪个连接、哪个库。
 *
 * 起因是一个真实缺陷：查询标签页原来只记 `connId`，标题是「查询 N」，
 * 库是从连接的 `currentDatabase` 推出来的。结果是
 * 1. 多个窗口/标签页的标题完全相同，分不清谁是谁；
 * 2. 在侧边栏切库会把**所有**查询标签页的补全上下文一起改掉，
 *    已经写好的 SQL 指向的库也跟着变。
 *
 * 做法：查询窗口自带库/模式下拉和切换回调，
 * 即**每个查询窗口各自持有 catalog/schema**，与连接树的当前节点解耦。
 * 这里用 `Tab.queryNamespace` 落同一个语义：标签页自己钉住目标库，
 * 没有钉住（`null`）时才跟随连接的当前库。
 */

import type { Conn, Tab } from "./types";
import { namespaceLabel } from "./types";
import { t } from "./i18n";

/**
 * 该查询标签页实际生效的命名空间。
 *
 * 顺序：标签页自己钉住的库 → 连接当前库 → 驱动默认（PG 的 public / SQLite 的 main）。
 */
export function tabNamespace(
  conn: Conn,
  tab: Tab,
  initialDatabase: string,
): string | null {
  if (tab.queryNamespace !== undefined && tab.queryNamespace !== null) {
    return tab.queryNamespace;
  }
  return defaultNamespaceOf(conn, initialDatabase);
}

/** 连接层面的默认命名空间（不考虑标签页钉住的库）。 */
export function defaultNamespaceOf(
  conn: Conn,
  initialDatabase: string,
): string | null {
  switch (conn.driver) {
    case "postgres":
      // PG 连的是库，库下还有 schema；查询默认落在 public。
      if (conn.namespaces.includes("public")) return "public";
      return conn.namespaces[0] ?? null;
    case "mysql":
      return conn.currentDatabase || initialDatabase || null;
    case "sqlite":
      return "main";
    case "clickhouse":
      return conn.currentDatabase || initialDatabase || null;
    case "mongodb":
      // Mongo 的 namespace 就是数据库名。
      return conn.currentDatabase || initialDatabase || null;
    case "redis":
      // Redis 的 namespace 是 DB 编号（"0"…"15"）。
      return conn.currentDatabase || initialDatabase || "0";
    default:
      return null;
  }
}

/**
 * 该连接支持切换的库列表。
 *
 * - PG：`namespaces`（schema；查询上下文是 `search_path`，不是库）；
 * - MySQL / ClickHouse / Mongo / Redis：`namespaces`；
 * - SQLite：`PRAGMA database_list`（main / temp / attach 的库）。
 */
export function switchableNamespaces(conn: Conn): string[] {
  switch (conn.driver) {
    case "postgres":
      // PG 的一个连接钉死在一个库里，查询上下文是 schema。
      // 下拉列库名会让「切库」实际执行 `SET search_path TO <库名>`，必然失败。
      return conn.namespaces;
    default:
      return conn.namespaces;
  }
}

/** 下拉前面的标签：Redis 是 DB 编号，PG 是 schema，其余是库。 */
export function namespaceKindLabel(conn: Conn): string {
  if (conn.driver === "redis") return "DB";
  if (conn.driver === "postgres") return t("模式");
  return t("数据库");
}

/**
 * 新建查询窗口时的默认库。
 *
 * 顺序：**连接树里最近点过/操作过的库** → 连接默认库 → `null`（跟随连接）。
 *
 * 之前的实现直接取 `defaultNamespaceOf()`，对 MySQL 常常是 `null`
 * （`currentDatabase` 只有 PG 切库时才会写），于是下拉框显示列表第一项、
 * 实际却没钉库——用户看到「默认选了第一个库」，执行时却不在那个库里。
 * 这里宁可返回 `null`（下拉显示「默认」）也不假装选了第一项。
 */
export function defaultQueryNamespace(
  conn: Conn,
  initialDatabase: string,
): string | null {
  const options = switchableNamespaces(conn);
  const recent = conn.activeNamespace;
  if (typeof recent === "string") {
    if (recent === "") return null;
    if (options.length === 0 || options.includes(recent)) return recent;
    // 记住的库已经不在了（被删掉/换库后 schema 变了）：退回默认值。
  }
  const fallback = defaultNamespaceOf(conn, initialDatabase);
  if (fallback !== null && (options.length === 0 || options.includes(fallback))) {
    return fallback;
  }
  // 都没有就留空：下拉显示「默认」，而不是替用户挑一个（MySQL 的
  // `SHOW DATABASES` 第一项往往是 information_schema，绝不能拿来当默认库）。
  return null;
}

/**
 * 查询窗口库/模式下拉的选项。
 *
 * 一定要包含「当前生效值」，否则 `<select>` 找不到匹配项时会静默显示第一项，
 * 看起来像默认选了别的库（这正是本缺陷的表面现象）。
 */
export function queryNamespaceOptions(
  conn: Conn,
  current: string | null,
): string[] {
  const options = switchableNamespaces(conn).slice();
  const value = current ?? "";
  if (value === "") {
    // `null` 表示跟随连接：补一个显式选项，别让下拉替我们挑一个。
    return options.includes("") ? options : ["", ...options];
  }
  if (!options.includes(value)) options.unshift(value);
  return options;
}

/** 下拉项的显示文案；空值项要写明「跟随哪个库」，不能只写「默认」。 */
export function queryNamespaceOptionLabel(
  conn: Conn,
  name: string,
  initialDatabase: string,
): string {
  if (name !== "") return namespaceLabel(name);
  const fallback = defaultNamespaceOf(conn, initialDatabase);
  return fallback ? t("默认（{0}）", { 0: namespaceLabel(fallback) }) : t("默认");
}

/** 标签页标题：带上库名，多个窗口才分得清。 */
export function queryTabTitle(
  base: string,
  conn: Conn,
  namespace: string | null,
): string {
  if (!namespace) return base;
  // Redis 的 namespace 是 DB 编号，裸数字当后缀看不出含义。
  const label =
    conn.driver === "redis" ? `DB ${namespace}` : namespaceLabel(namespace);
  return `${base} · ${label}`;
}

/** 标签页副标题（鼠标悬停 / 工具栏显示用）：连接名 / 驱动 / 库。 */
export function queryTabContext(
  conn: Conn,
  namespace: string | null,
): string {
  const parts = [conn.name, conn.driver];
  if (namespace) {
    parts.push(
      conn.driver === "redis" ? `DB ${namespace}` : namespaceLabel(namespace),
    );
  }
  return parts.join(" / ");
}

/** 标题里的库后缀分隔符。 */
const TITLE_SEPARATOR = " · ";

/** 去掉标题里的库后缀，得到「查询 N」这样的基础标题。 */
export function baseQueryTitle(title: string): string {
  const index = title.indexOf(TITLE_SEPARATOR);
  return index < 0 ? title : title.slice(0, index);
}

/**
 * 标签页里的 SQL 是否需要先切库。
 *
 * MySQL 的库在连接上是「当前库」，标签页钉住的库和连接当前库不一致时，
 * 执行前要先 `USE`；PG 的库必须重连，Redis 是 `SELECT`，都由驱动实现。
 * 返回 `null` 表示不需要切换。
 */
export function namespaceToSwitch(
  conn: Conn,
  tab: Tab,
  initialDatabase: string,
): string | null {
  if (tab.kind !== "query") return null;
  const target = tabNamespace(conn, tab, initialDatabase);
  if (target === null) return null;
  const current = defaultNamespaceOf(conn, initialDatabase);
  if (current === null) return target;
  return current === target ? null : target;
}

/**
 * 批量删除的确认文案。
 *
 * 单表和多表走同一条路径：多表时把全部表名列出来，用户能核对再点确定，
 * 而不是一个接一个弹框。
 */
export function dropConfirmMessage(tables: string[]): {
  title: string;
  message: string;
} {
  if (tables.length === 1) {
    return {
      title: t("删除表"),
      message: t("确定要删除表「{0}」吗？\n\n表结构和数据都会被永久删除，无法撤销。", { 0: tables[0] }),
    };
  }
  const list = tables.map((name) => `  · ${name}`).join("\n");
  return {
    title: t("删除 {0} 个对象", { 0: tables.length }),
    message: t("确定要删除 {0} 个对象吗？\n\n{1}\n\n表结构和数据都会被永久删除，无法撤销。", { 0: tables.length, 1: list }),
  };
}
