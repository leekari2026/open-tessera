/**
 * 结果网格的显示策略（纯函数）。
 *
 * 设置项来自「结果」页；这里不碰 DOM，方便自检。
 */

export type ResultDisplay = {
  /** 布尔值用勾选框符号显示。 */
  booleanCheckbox: boolean;
  /** 数字右对齐。 */
  rightAlignNumbers: boolean;
  /** 日期时间右对齐。 */
  rightAlignDates: boolean;
  /** 把空格 / 制表 / 换行显示成可见符号。 */
  showWhitespace: boolean;
};

const defaults: ResultDisplay = {
  booleanCheckbox: false,
  rightAlignNumbers: true,
  rightAlignDates: true,
  showWhitespace: false,
};

let current: ResultDisplay = { ...defaults };

export function setResultDisplay(next: Partial<ResultDisplay>): void {
  current = { ...current, ...next };
}

export function resultDisplay(): ResultDisplay {
  return current;
}

/** 把不可见字符换成可见占位符；只用于屏幕显示，复制仍用原值。 */
export function visualizeWhitespace(text: string): string {
  return text
    .replace(/ /g, "·")
    .replace(/\t/g, "⇥")
    .replace(/\r/g, "␍")
    .replace(/\n/g, "↵");
}

/** 日期/时间类型：用于右对齐判断。 */
export function isDateLikeType(typeName: string | null | undefined): boolean {
  const text = (typeName ?? "").toLowerCase();
  return /^(date|time|timestamp|datetime|smalldatetime|datetime2|datetimeoffset)/.test(
    text,
  );
}

/** 类型名是否表示布尔值。 */
export function isBooleanType(typeName: string | null | undefined): boolean {
  return /^(bool|boolean|bit\(1\)|tinyint\(1\))/i.test(typeName ?? "");
}

/** 布尔值的显示符号；只对真正的布尔类型调用。 */
export function booleanGlyph(value: unknown): string {
  const truthy =
    value === true ||
    value === 1 ||
    value === "1" ||
    (typeof value === "string" && /^(t|true|y|yes)$/i.test(value.trim()));
  return truthy ? "☑" : "☐";
}

/**
 * 两个单元格值是否相同（用于同值高亮）。
 *
 * NULL 不参与：一片 NULL 全亮没有意义，也不能和其它值比较。
 * BLOB（对象）不参与：比较的是引用，不是内容。
 */
export function sameCellValue(left: unknown, right: unknown): boolean {
  if (left === null || right === null || left === undefined || right === undefined) {
    return false;
  }
  if (typeof left === "object" || typeof right === "object") return false;
  return left === right;
}
