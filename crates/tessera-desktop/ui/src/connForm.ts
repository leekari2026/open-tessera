import type { AuthOption, ConnectionForm, FormField } from "./types";
import { t } from "./i18n";

/** 当前「验证」方式；空值或未知值回退到驱动的默认项。 */
export function activeAuth(form: ConnectionForm, auth: string): AuthOption | null {
  if (form.authOptions.length === 0) return null;
  const wanted = auth.trim() || form.defaultAuth;
  return (
    form.authOptions.find((option) => option.value === wanted) ??
    form.authOptions.find((option) => option.value === form.defaultAuth) ??
    form.authOptions[0]
  );
}

/**
 * 常规页最终要显示的字段。
 *
 * 驱动声明的字段顺序是基准；用户名/密码还要看「验证」方式：
 * Redis / MongoDB 选 None 时这两项根本不该出现，而不是显示成可留空。
 */
export function visibleFields(
  form: ConnectionForm,
  auth: string,
): FormField[] {
  const option = activeAuth(form, auth);
  return form.fields.filter((field) => {
    if (field.key === "user") return option ? option.needsUser : true;
    if (field.key === "password") return option ? option.needsPassword : true;
    return true;
  });
}

/** 保存/测试前的必填校验；返回第一条提示，全部通过时返回 null。 */
export function firstMissing(
  form: ConnectionForm,
  auth: string,
  values: Record<string, string>,
): string | null {
  for (const field of visibleFields(form, auth)) {
    if (!field.required) continue;
    const text = (values[field.key] ?? "").trim();
    // 端口填 0 等于没填：不会有服务监听 0 端口。
    if (field.key === "port" ? !text || Number(text) === 0 : !text) {
      return t("请先填写{0}", { 0: field.label });
    }
  }
  return null;
}

/** 切换驱动时把认证方式重置成该驱动的默认值。 */
export function defaultAuthOf(form: ConnectionForm): string {
  return form.defaultAuth;
}

/**
 * 驱动对应的 HTTP 隧道脚本名。
 *
 * 只有 MySQL / PostgreSQL / SQLite 有可部署的服务端脚本，其余驱动
 * （ClickHouse / Redis / MongoDB）不支持 HTTP 隧道。
 */
export function httpTunnelScript(driver: string): string | null {
  switch (driver) {
    case "mysql":
      return "ntunnel_mysql.php";
    case "postgres":
      return "ntunnel_pgsql.php";
    case "sqlite":
      return "ntunnel_sqlite.php";
    default:
      return null;
  }
}

/** 隧道地址必须是非空 http(s) URL；返回错误提示或 null。 */
export function httpTunnelError(driver: string, url: string): string | null {
  if (!httpTunnelScript(driver)) {
    return t("当前驱动不支持 HTTP 隧道");
  }
  const text = url.trim();
  if (!text) return t("请先填写 HTTP 隧道地址");
  if (!/^https?:\/\//i.test(text)) {
    return t("HTTP 隧道地址必须以 http:// 或 https:// 开头");
  }
  return null;
}
