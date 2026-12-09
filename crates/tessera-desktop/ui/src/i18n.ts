// 界面语言：跟随系统（默认），或由设置指定中文 / 英文。
//
// 英文词典以**中文原文**为键：界面代码里写 `t("新建查询")`，中文模式下原样返回，
// 英文模式下查表。这样中文文案就是源码本身，翻译不会和代码脱节；缺译时退回中文，
// 不会出现空白或键名。语言切换后整页重载，组件不需要订阅。
import { invoke } from "./platform/core";
import EN from "./i18n-en.json";

export type Language = "zh" | "en";

type UiLanguage = {
  /** 设置里选的：`system` / `zh` / `en`。 */
  setting: string;
  /** 实际生效：`zh` / `en`。 */
  language: string;
  /** 系统语言。 */
  system: string;
};

const DICTIONARY: Record<string, string> = EN;

let language: Language = "zh";
let systemLanguage: Language = "zh";

/** 当前界面语言。 */
export function currentLanguage(): Language {
  return language;
}

/** 系统界面语言（设置页显示「跟随系统（中文 / English）」用）。 */
export function systemUiLanguage(): Language {
  return systemLanguage;
}

function apply(dto: UiLanguage): void {
  language = dto.language === "en" ? "en" : "zh";
  systemLanguage = dto.system === "en" ? "en" : "zh";
  document.documentElement.lang = language === "en" ? "en" : "zh-CN";
  document.documentElement.dataset.lang = language;
}

/** 启动时读一次语言。失败时按中文处理（界面文案本来就是中文）。 */
export async function initI18n(): Promise<void> {
  try {
    apply(await invoke<UiLanguage>("ui_language"));
  } catch {
    // 前后端还没接通：保持默认。
  }
}

/**
 * 立即切换语言并重载页面。
 *
 * 重载是刻意的：文案散落在上百个组件里，重新渲染整棵组件树比让每个组件
 * 订阅语言状态简单可靠，也不会漏掉非 React 渲染的部分（提示、工具提示等）。
 */
export function switchLanguage(setting: "system" | "zh" | "en"): Promise<void> {
  return invoke<void>("settings_update", { patch: { language: setting } })
    .then(() => {
      window.location.reload();
    })
    .catch(() => undefined);
}

/** 替换 `{name}` 占位符。 */
function interpolate(
  text: string,
  params?: Record<string, string | number>,
): string {
  if (!params) return text;
  return text.replace(/\{(\w+)\}/g, (match, key: string) =>
    key in params ? String(params[key]) : match,
  );
}

/** 翻译一段界面文案。中文原文就是键。 */
export function t(
  zh: string,
  params?: Record<string, string | number>,
): string {
  if (language !== "en") return interpolate(zh, params);
  return interpolate(DICTIONARY[zh] ?? zh, params);
}

/** 语言的中文 / 英文名称。 */
export function languageName(value: Language): string {
  return value === "zh" ? "中文" : "English";
}

/** 词典里有没有这条（自检用）。 */
export function hasTranslation(zh: string): boolean {
  return zh in DICTIONARY;
}
