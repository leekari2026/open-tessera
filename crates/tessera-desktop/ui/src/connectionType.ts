import type { Profile } from "./types";
import { t } from "./i18n";

/** 一种连接类型的执行策略（用户可在设置里改）。 */
export type ConnectionTypePolicy = {
  id: string;
  label: string;
  color: string;
  autoCommit: boolean;
  confirmNonQuery: boolean;
  confirmSave: boolean;
};

const DEFAULT_POLICIES: ConnectionTypePolicy[] = [
  {
    id: "dev",
    label: t("开发"),
    color: "#2f6fd0",
    autoCommit: true,
    confirmNonQuery: false,
    confirmSave: false,
  },
  {
    id: "test",
    label: t("测试"),
    color: "#d97706",
    autoCommit: true,
    confirmNonQuery: false,
    confirmSave: false,
  },
  {
    id: "prod",
    label: t("生产"),
    color: "#b91c1c",
    autoCommit: true,
    confirmNonQuery: true,
    confirmSave: false,
  },
];

let policies: ConnectionTypePolicy[] = DEFAULT_POLICIES;

/** 设置加载 / 保存后调用。 */
export function setConnectionTypePolicies(next: ConnectionTypePolicy[]): void {
  policies = next.length > 0 ? next : DEFAULT_POLICIES;
}

/** 当前可用的连接类型（下拉框与设置页共用）。 */
export function connectionTypePolicies(): ConnectionTypePolicy[] {
  return policies;
}

export function connectionTypePolicy(
  type: string,
): ConnectionTypePolicy | undefined {
  return policies.find((entry) => entry.id === type);
}

const HEX_COLOR = /^#[0-9a-fA-F]{6}$/;

/** 配置里的连接类型；无法识别的值按开发处理。 */
export function connectionTypeOf(profile: Pick<Profile, "connectionType">): string {
  return policies.some((entry) => entry.id === profile.connectionType)
    ? profile.connectionType
    : policies[0].id;
}

export function connectionTypeLabel(type: string): string {
  return (
    policies.find((entry) => entry.id === type)?.label ?? policies[0].label
  );
}

/**
 * 界面上实际使用的连接颜色：合法的自定义颜色优先，否则是连接类型的默认色。
 * 非法的自定义颜色（配置文件被手改）不会进入样式表。
 */
export function connectionColor(
  profile: Pick<Profile, "connectionType" | "color">,
): string {
  const custom = (profile.color ?? "").trim();
  if (HEX_COLOR.test(custom)) return custom;
  return (
    policies.find((entry) => entry.id === profile.connectionType)?.color ??
    policies[0].color
  );
}

/** 生产连接：危险语句的确认始终开启，不受全局开关影响。 */
export function isProductionConnection(
  profile: Pick<Profile, "connectionType"> | null | undefined,
): boolean {
  return !!profile && connectionTypeOf(profile) === "prod";
}

/** 自定义颜色只接受 `#rrggbb`（与 `<input type="color">` 的取值一致）。 */
const HEX_COLOR_ONLY = /^#[0-9a-fA-F]{6}$/;

/**
 * 连接对话框提交前整理连接类型与颜色：无法识别的类型按第一个类型处理，
 * 颜色允许留空（跟随类型默认色），填了就必须是 `#rrggbb`。
 */
export function normalizeConnectionAppearance(
  connectionType: string,
  color: string,
): { connectionType: string; color: string } | { error: string } {
  const type = policies.some((entry) => entry.id === connectionType)
    ? connectionType
    : policies[0].id;
  const trimmed = color.trim();
  if (trimmed && !HEX_COLOR_ONLY.test(trimmed)) {
    return { error: t("连接颜色必须是 #rrggbb 格式") };
  }
  return { connectionType: type, color: trimmed };
}
