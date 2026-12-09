/**
 * 导入向导与表设计器的纯逻辑，抽出来便于自检。
 * 组件里只做渲染，解析与 diff 都在这里。
 */

/** 解析 CSV / TSV：支持双引号包裹、转义的双引号、CRLF、UTF-8 BOM。 */
export function parseDelimited(text: string, delimiter: string): string[][] {
  // 去掉 UTF-8 BOM，否则第一列名会带上不可见字符。
  const source = text.charCodeAt(0) === 0xfeff ? text.slice(1) : text;
  const rows: string[][] = [];
  let row: string[] = [];
  let field = "";
  let quoted = false;
  for (let i = 0; i < source.length; i += 1) {
    const ch = source[i];
    if (quoted) {
      if (ch === '"') {
        if (source[i + 1] === '"') {
          field += '"';
          i += 1;
        } else {
          quoted = false;
        }
      } else {
        field += ch;
      }
      continue;
    }
    if (ch === '"') {
      quoted = true;
      continue;
    }
    if (ch === delimiter) {
      row.push(field);
      field = "";
      continue;
    }
    if (ch === "\n") {
      row.push(field.replace(/\r$/, ""));
      rows.push(row);
      row = [];
      field = "";
      continue;
    }
    field += ch;
  }
  if (field.length > 0 || row.length > 0) {
    row.push(field.replace(/\r$/, ""));
    rows.push(row);
  }
  return rows.filter((item) => item.some((cell) => cell.trim().length > 0));
}

/** 解析 JSON：数组对象取并集列；单个对象视为一行。 */
export function parseJson(
  text: string,
): { columns: string[]; rows: Record<string, unknown>[] } {
  const parsed: unknown = JSON.parse(text);
  const list = Array.isArray(parsed) ? parsed : [parsed];
  const columns: string[] = [];
  const rows: Record<string, unknown>[] = [];
  for (const item of list) {
    if (typeof item !== "object" || item === null) continue;
    const record = item as Record<string, unknown>;
    rows.push(record);
    for (const key of Object.keys(record)) {
      if (!columns.includes(key)) columns.push(key);
    }
  }
  return { columns, rows };
}

/** CSV 矩阵 → 行对象（首行作列名可选）。 */
export function matrixToRows(
  matrix: string[][],
  hasHeader: boolean,
): { sourceColumns: string[]; rows: Record<string, string | null>[] } {
  if (matrix.length === 0) return { sourceColumns: [], rows: [] };
  const header = hasHeader
    ? matrix[0].map((name, index) => name.trim() || `col${index + 1}`)
    : matrix[0].map((_, index) => `col${index + 1}`);
  const body = hasHeader ? matrix.slice(1) : matrix;
  const rows = body.map((line) => {
    const out: Record<string, string | null> = {};
    header.forEach((name, index) => {
      const value = line[index];
      out[name] = value === undefined || value === "" ? null : value;
    });
    return out;
  });
  return { sourceColumns: header, rows };
}

/** 严格的十进制数字字面量：不带指数、不带千分位。 */
const NUMERIC_LITERAL = /^-?(?:\d+(?:\.\d*)?|\.\d+)$/;

const NUMERIC_TYPES = [
  "int", "integer", "bigint", "smallint", "tinyint", "mediumint",
  "int2", "int4", "int8", "serial", "bigserial", "smallserial",
  "decimal", "dec", "numeric", "number", "money", "double", "real",
];

function typeBase(typeName: string | null): string {
  return (typeName ?? "").trim().toLowerCase().split(/[(\s]/)[0] ?? "";
}

/** 只看类型名的主词，避免 `interval`、`point` 之类被当成数值。 */
function isNumericType(typeName: string | null): boolean {
  const base = typeBase(typeName);
  return NUMERIC_TYPES.includes(base) || base.startsWith("uint") || base.startsWith("float");
}

/**
 * 把指数写法展开成纯十进制，保留全部有效数字。
 *
 * 直接引用 `'1e5'` 再写进整数列时，MySQL 会截断成 1；而用 `Number`
 * 展开又会丢掉大数精度。这里按小数点位置移动字符串，两种问题都避开。
 */
function expandExponent(text: string): string | null {
  const match = /^(-?)(\d*)(?:\.(\d*))?[eE]([+-]?\d+)$/.exec(text);
  if (!match) return null;
  const sign = match[1];
  const intPart = match[2] || "0";
  const fracPart = match[3] ?? "";
  const exponent = Number.parseInt(match[4], 10);
  const digits = intPart + fracPart;
  const point = intPart.length + exponent;
  if (point <= 0) {
    return `${sign}0.${"0".repeat(-point)}${digits}`;
  }
  if (point >= digits.length) {
    return `${sign}${digits}${"0".repeat(point - digits.length)}`;
  }
  return `${sign}${digits.slice(0, point)}.${digits.slice(point)}`;
}

/** 按目标列类型把文本值渲染成 SQL 字面量。 */
export function sqlLiteral(value: string | null, typeName: string | null): string {
  if (value === null) return "NULL";
  const trimmed = value.trim();
  if (trimmed === "") return "''";
  const quoted = `'${value.replace(/'/g, "''")}'`;
  if (!isNumericType(typeName)) return quoted;
  // 十进制字面量原样使用，不经过 Number：BIGINT / NUMERIC 超出
  // IEEE-754 精度时转换会改掉数值（9007199254740993 → 9007199254740992），
  // 过滤 / 分组条件就会指向另一行。
  if (NUMERIC_LITERAL.test(trimmed)) return trimmed;
  const hex = /^(-?)0x([0-9a-f]+)$/i.exec(trimmed);
  if (hex) {
    const magnitude = BigInt(`0x${hex[2]}`);
    return (hex[1] ? -magnitude : magnitude).toString();
  }
  const expanded = expandExponent(trimmed);
  if (expanded !== null) return expanded;
  return quoted;
}
