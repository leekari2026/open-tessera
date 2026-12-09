// 表 / 库维护语句生成。
//
// 覆盖 MySQL 的 ANALYZE / CHECK / OPTIMIZE / REPAIR / TRUNCATE / 获取行的总数，
// PostgreSQL 的 VACUUM / ANALYZE / TRUNCATE / REINDEX / 刷新物化视图 / 触发器启停，
// SQLite 的 ANALYZE / VACUUM / REINDEX / 获取行的总数。
// 操作清单与 Navicat 18 的「维护」菜单对齐（手册 p53 / p67 / p76）：
// MySQL 没有库级维护，PostgreSQL / SQLite 有；「清空表」是 DELETE 全表、
// 不重置自增，与 TRUNCATE 分开（手册 p51）。
import { quoteIdentifier } from "./sqlGenerator";
import { t } from "./i18n";

export type MaintenanceOp =
  | "analyze"
  | "check"
  | "optimize"
  | "repair"
  | "vacuum"
  | "reindex"
  | "truncate"
  | "deleteAll"
  | "rowCount"
  | "refreshMv"
  | "enableTrigger"
  | "disableTrigger";

/** 维护作用域：单表，或整库（Navicat 的数据库右键「维护」）。 */
export type MaintenanceScope = "table" | "database";

export type MaintenanceOptions = {
  full?: boolean;
  verbose?: boolean;
  /** PostgreSQL VACUUM 选项。 */
  freeze?: boolean;
  analyze?: boolean;
  skipLocked?: boolean;
  indexCleanup?: boolean;
  /** PostgreSQL TRUNCATE 选项。 */
  restartIdentity?: boolean;
  cascade?: boolean;
  /** REFRESH MATERIALIZED VIEW CONCURRENTLY。 */
  concurrently?: boolean;
  /** false 时写 WITH NO DATA；默认 WITH DATA。 */
  withData?: boolean;
  /** 触发器：true = ALL，false = USER。 */
  triggerAll?: boolean;
};

/**
 * 该驱动可用的维护操作；`kind` 用于只在物化视图上显示刷新，
 * `scope` 区分表级与库级菜单。
 */
export function maintenanceOps(
  driver: string,
  kind?: string | null,
  scope: MaintenanceScope = "table",
): { value: MaintenanceOp; label: string }[] {
  if (scope === "database") {
    // Navicat：MySQL 的数据库右键没有维护项；PG / SQLite 有整库三件套。
    if (driver === "postgres" || driver === "sqlite") {
      return [
        { value: "analyze", label: "ANALYZE" },
        { value: "vacuum", label: "VACUUM" },
        { value: "reindex", label: "REINDEX" },
      ];
    }
    return [];
  }
  if (driver === "mysql") {
    return [
      { value: "analyze", label: "ANALYZE" },
      { value: "check", label: "CHECK" },
      { value: "optimize", label: "OPTIMIZE" },
      { value: "repair", label: "REPAIR" },
      { value: "truncate", label: "TRUNCATE" },
      { value: "rowCount", label: t("获取行的总数") },
    ];
  }
  if (driver === "sqlite") {
    // SQLite 的 VACUUM 只能整库，表级菜单里不出现（手册 p76）。
    return [
      { value: "analyze", label: "ANALYZE" },
      { value: "reindex", label: "REINDEX" },
      { value: "rowCount", label: t("获取行的总数") },
    ];
  }
  if (driver === "postgres") {
    // 物化视图只能刷新/分析；TRUNCATE 和触发器启停不适用于它。
    if (kind === "matview") {
      return [
        { value: "refreshMv", label: "REFRESH MATERIALIZED VIEW" },
        { value: "analyze", label: "ANALYZE" },
      ];
    }
    return [
      { value: "vacuum", label: "VACUUM" },
      { value: "analyze", label: "ANALYZE" },
      { value: "reindex", label: "REINDEX" },
      { value: "truncate", label: "TRUNCATE" },
      { value: "enableTrigger", label: t("启用触发器") },
      { value: "disableTrigger", label: t("禁用触发器") },
    ];
  }
  return [];
}

function qualified(driver: string, namespace: string | null, table: string): string {
  const name = quoteIdentifier(table, driver);
  return namespace ? `${quoteIdentifier(namespace, driver)}.${name}` : name;
}

/**
 * 生成维护语句。`table` 为空串表示库级作用域；PostgreSQL 的库级 REINDEX
 * 需要库名（`database`），因为它的 namespace 是 schema 而不是库。
 */
export function maintenanceSql(
  driver: string,
  namespace: string | null,
  table: string,
  op: MaintenanceOp,
  options: MaintenanceOptions = {},
  database?: string | null,
): string {
  const dbScope = table === "";
  const target = qualified(driver, namespace, table);
  if (op === "rowCount") {
    return `SELECT COUNT(*) AS row_count FROM ${target};`;
  }
  if (op === "deleteAll") {
    return `DELETE FROM ${target};`;
  }
  if (driver === "postgres") {
    if (op === "vacuum") {
      const flags = [
        options.full ? "FULL" : null,
        options.freeze ? "FREEZE" : null,
        options.analyze ? "ANALYZE" : null,
        options.skipLocked ? "SKIP_LOCKED" : null,
        options.indexCleanup ? "INDEX_CLEANUP" : null,
        options.verbose ? "VERBOSE" : null,
      ]
        .filter(Boolean)
        .join(", ");
      const head = flags ? `VACUUM (${flags})` : "VACUUM";
      return dbScope ? `${head};` : `${head} ${target};`;
    }
    if (op === "reindex") {
      return dbScope
        ? `REINDEX DATABASE ${quoteIdentifier(database ?? "postgres", driver)};`
        : `REINDEX TABLE ${target};`;
    }
    if (op === "analyze" && dbScope) {
      return `ANALYZE${options.verbose ? " VERBOSE" : ""};`;
    }
    if (op === "truncate") {
      const flags = [
        options.restartIdentity ? "RESTART IDENTITY" : null,
        options.cascade ? "CASCADE" : null,
      ]
        .filter(Boolean)
        .join(" ");
      return `TRUNCATE TABLE ${target}${flags ? ` ${flags}` : ""};`;
    }
    if (op === "refreshMv") {
      const concurrently = options.concurrently ? " CONCURRENTLY" : "";
      const withData = options.withData === false ? " WITH NO DATA" : "";
      return `REFRESH MATERIALIZED VIEW${concurrently} ${target}${withData};`;
    }
    if (op === "enableTrigger" || op === "disableTrigger") {
      const keyword = op === "enableTrigger" ? "ENABLE" : "DISABLE";
      const scope = options.triggerAll === false ? "USER" : "ALL";
      return `ALTER TABLE ${target} ${keyword} TRIGGER ${scope};`;
    }
    return `ANALYZE ${target};`;
  }
  if (driver === "sqlite") {
    const ns = quoteIdentifier(namespace ?? "main", driver);
    if (op === "vacuum") {
      // VACUUM 不能带表名，也不能在事务里跑；整库重建文件。
      return `VACUUM ${ns};`;
    }
    if (op === "reindex") {
      return dbScope ? `REINDEX ${ns};` : `REINDEX ${target};`;
    }
    return dbScope ? `ANALYZE ${ns};` : `ANALYZE ${target};`;
  }
  if (op === "truncate") {
    return `TRUNCATE TABLE ${target};`;
  }
  const keyword = op.toUpperCase();
  return `${keyword} TABLE ${target};`;
}