import { useMemo, useState } from "react";
import { t } from "../i18n";

/** 一个参数占位符，与后端 `SqlParamDto` 对齐。 */
export type SqlParam = {
  name: string;
  style: "colon" | "at" | "dollar";
  start: number;
  end: number;
};

type Props = {
  /** 原始 SQL，用于展示上下文。 */
  sql: string;
  params: SqlParam[];
  /** 确认后带着绑定结果执行。 */
  onRun: (boundSql: string) => void;
  onCancel: () => void;
};

/**
 * 参数绑定对话框。
 *
 * 用户填值，按类型加引号后替换占位符。空值 = NULL（显式勾选），
 * 不是「不填」。没填的必填参数会在执行前拦下。
 */
export function ParamDialog({ sql, params, onRun, onCancel }: Props) {
  // 去重，按首次出现顺序。
  const names = useMemo(() => {
    const seen = new Set<string>();
    const out: string[] = [];
    for (const param of params) {
      if (!seen.has(param.name)) {
        seen.add(param.name);
        out.push(param.name);
      }
    }
    return out;
  }, [params]);

  const [values, setValues] = useState<Record<string, string>>(() =>
    Object.fromEntries(names.map((name) => [name, ""])),
  );
  /** 勾选表示「这个参数绑定 NULL」。 */
  const [nulls, setNulls] = useState<Set<string>>(new Set());
  const [error, setError] = useState<string | null>(null);

  const bind = () => {
    for (const name of names) {
      if (!nulls.has(name) && values[name]?.trim() === "") {
        setError(t("参数 {0} 还没填值（要用 NULL 请勾选）", { 0: name }));
        return;
      }
    }

    // 从后往前替换，避免前面的替换改变后面参数的位置。
    let result = sql;
    const sorted = [...params].sort((a, b) => b.start - a.start);
    for (const param of sorted) {
      const literal = nulls.has(param.name)
        ? "NULL"
        : toLiteral(values[param.name] ?? "");
      result =
        result.slice(0, param.start) + literal + result.slice(param.end);
    }
    onRun(result);
  };

  return (
    <div className="modal-backdrop" onClick={onCancel}>
      <div
        className="modal param-modal"
        onClick={(event) => event.stopPropagation()}
      >
        <div className="modal-head">
          <strong>{t("参数绑定")}</strong>
          <button className="btn btn-small" onClick={onCancel}>
            {t("取消")}</button>
        </div>

        <div className="param-body">
          {error ? <div className="side-panel-error">{error}</div> : null}
          {names.map((name) => (
            <label key={name} className="settings-row">
              <span className="settings-label">
                {prefixOf(params, name)}
                {name}
              </span>
              <span className="settings-control param-control">
                <input
                  value={values[name] ?? ""}
                  autoFocus={name === names[0]}
                  disabled={nulls.has(name)}
                  placeholder={nulls.has(name) ? "NULL" : t("输入值")}
                  onChange={(event) =>
                    setValues((previous) => ({
                      ...previous,
                      [name]: event.target.value,
                    }))
                  }
                />
                <label className="param-null">
                  <input
                    type="checkbox"
                    checked={nulls.has(name)}
                    onChange={(event) =>
                      setNulls((previous) => {
                        const next = new Set(previous);
                        if (event.target.checked) next.add(name);
                        else next.delete(name);
                        return next;
                      })
                    }
                  />
                  NULL
                </label>
              </span>
            </label>
          ))}
        </div>

        <div className="param-foot">
          <span className="transfer-note">
            {t("文本会自动加引号；数字和函数原样写入。要写表达式请用")}<code>:</code>{" "}
            {t("前的值手动加引号。")}</span>
          <div className="param-actions">
            <button className="btn primary" onClick={bind}>
              {t("执行")}</button>
          </div>
        </div>
      </div>
    </div>
  );
}

/** 参数的原始前缀，用于在界面上显示成用户写的样子。 */
function prefixOf(params: SqlParam[], name: string): string {
  const found = params.find((param) => param.name === name);
  if (!found) return ":";
  return found.style === "at" ? "@" : found.style === "dollar" ? "$" : ":";
}

/**
 * 把用户输入转成 SQL 字面量。
 *
 * 判断依据是「看起来像不像数字」：数字不加引号，其余一律加引号并转义。
 * 这是保守选择——把字符串当数字会让 SQL 报错，而把数字当字符串
 * 大多数数据库会自动转换，代价更小。
 */
function toLiteral(input: string): string {
  const trimmed = input.trim();
  if (/^-?\d+(\.\d+)?$/.test(trimmed)) {
    return trimmed;
  }
  return `'${trimmed.replace(/'/g, "''")}'`;
}