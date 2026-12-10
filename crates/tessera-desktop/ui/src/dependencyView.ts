// 信息窗格「使用 / 被使用」的纯展示逻辑。
//
// 后端返回的是 `pg_identify_object` 的类型原文（table / view / …）和依赖类型
// （n / a / i）；这里只做本地化与排序，不猜数据库语义。
import type { ObjectDependencies, ObjectDependency } from "./types";
import { t } from "./i18n";

/** `pg_identify_object` 的 type 原文 → 界面标签。 */
export function dependencyKindLabel(kind: string): string {
  switch (kind) {
    case "table":
      return t("表");
    case "view":
      return t("视图");
    case "materialized view":
      return t("物化视图");
    case "sequence":
      return t("序列");
    case "index":
      return t("索引");
    case "function":
      return t("函数");
    case "procedure":
      return t("存储过程");
    case "type":
      return t("类型");
    case "domain":
      return t("域");
    case "table constraint":
      return t("约束");
    case "table column default":
      return t("列默认值");
    case "trigger":
      return t("触发器");
    case "rule":
      return t("规则");
    case "schema":
      return t("模式");
    case "extension":
      return t("扩展");
    default:
      return kind;
  }
}

/** `pg_depend.deptype` → 界面标签。 */
export function dependencyTypeLabel(type: string): string {
  switch (type) {
    case "n":
      return t("普通");
    case "a":
      return t("自动");
    case "i":
      return t("内部");
    default:
      return type;
  }
}

/** 取某个方向的依赖；空列表由组件显示空状态。 */
export function dependencyRows(
  deps: ObjectDependencies | null,
  direction: "uses" | "usedBy",
): ObjectDependency[] {
  if (!deps) return [];
  return direction === "uses" ? deps.uses : deps.usedBy;
}

/** 依赖对象在列表里的显示名：模式限定时带上模式前缀。 */
export function dependencyDisplayName(dep: ObjectDependency): string {
  return dep.schema ? `${dep.schema}.${dep.name}` : dep.name;
}
