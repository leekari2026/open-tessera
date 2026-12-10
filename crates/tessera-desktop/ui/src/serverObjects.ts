// 长尾服务器对象（事件 / 表空间 / 扩展）的列头与 SQL 生成。
//
// 列头顺序与驱动填的 `fields` 一一对应（core::server_object::ServerObject）。
// 管理扩展的安装 / 卸载语句在这里生成，走正常的执行通道（确认、事务策略不变）。
import { quoteIdentifier } from "./sqlGenerator";
import { t } from "./i18n";
import type { ServerObjectKind } from "./types";

/** 列表的附加列头（名称列之外）。 */
export function serverObjectColumns(kind: ServerObjectKind): string[] {
  switch (kind) {
    case "event":
      return [
        t("定义者"),
        t("状态"),
        t("类型"),
        t("调度"),
        t("开始"),
        t("结束"),
      ];
    case "tablespace":
      return [t("类型"), t("状态"), t("文件大小")];
    case "extension":
      return [t("版本"), t("模式"), t("注释")];
    case "type":
      return [t("类别"), t("值"), t("注释")];
  }
}

/** 分类在对象树 / 页签上的名字。 */
export function serverObjectLabel(kind: ServerObjectKind): string {
  switch (kind) {
    case "event":
      return t("事件");
    case "tablespace":
      return t("表空间");
    case "extension":
      return t("扩展");
    case "type":
      return t("类型");
  }
}

/** 安装扩展（Navicat 管理扩展：可用 → 已安装）。 */
export function extensionInstallSql(
  name: string,
  options: { schema?: string | null; version?: string | null } = {},
): string {
  let sql = `CREATE EXTENSION IF NOT EXISTS ${quoteIdentifier(name, "postgres")}`;
  if (options.schema) {
    sql += ` WITH SCHEMA ${quoteIdentifier(options.schema, "postgres")}`;
  }
  if (options.version) {
    sql += ` VERSION '${options.version.replace(/'/g, "''")}'`;
  }
  return `${sql};`;
}

/** 卸载扩展；CASCADE 会连带删掉依赖它的对象，对话框里单独确认。 */
export function extensionDropSql(name: string, cascade: boolean): string {
  return `DROP EXTENSION ${quoteIdentifier(name, "postgres")}${cascade ? " CASCADE" : ""};`;
}