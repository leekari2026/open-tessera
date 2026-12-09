// 执行方式的纯函数：计数包装、表达式执行。
//
// 只做 SQL 文本改写，不碰数据库；执行仍走正常的 `runSql` 通道，
// 危险语句确认、行数上限和事务策略都不变。

/** 去掉末尾的分号和空白；保留中间的分号（多语句交给后端拒绝）。 */
export function stripTrailingSemicolon(sql: string): string {
  return sql.trim().replace(/;+\s*$/, "");
}

/** 只对查询类语句做包装：DML/DDL 放进子查询会直接报语法错。 */
export function isQueryLike(sql: string): boolean {
  return /^\s*(select|with|values|table)\b/i.test(sql);
}

/**
 * 把当前查询包成 `SELECT COUNT(*)`。
 *
 * 不尝试删除 ORDER BY：不同方言对子查询里的 ORDER BY 容忍度不同，
 * 删错会改变语义；让用户在执行结果里看到真实报错更安全。
 */
export function countSql(sql: string): string {
  const body = stripTrailingSemicolon(sql);
  return `SELECT COUNT(*) FROM (\n${body}\n) AS tessera_count;`;
}

/** 把选中的表达式包成 `SELECT <expr>`。 */
export function expressionSql(selection: string): string {
  const body = stripTrailingSemicolon(selection);
  return `SELECT ${body};`;
}

/**
 * 结果页签的名字（Navicat 手册 p140）：语句开头的
 * `-- NAME:x`、`/*NAME:x*\/` 或 `// NAME:x`（Redis）注释。
 * 没有命名注释时返回 null，页签照旧叫「结果 N」。
 */
export function resultNameOf(sql: string): string | null {
  const line = /^\s*(?:--|\/\/)[^\S\r\n]*NAME:([^\r\n]*)/i.exec(sql);
  const block = /^\s*\/\*[^\S\r\n]*NAME:([^]*?)\*\//i.exec(sql);
  const raw = line?.[1] ?? block?.[1];
  const name = raw?.trim();
  return name ? name : null;
}

/**
 * 按后端切分的**字节**偏移取每条语句原文（结果命名要按语句下标回查）。
 * 直接用 `String.slice` 会把中文切坏，所以走 TextEncoder/TextDecoder。
 */
export function statementTextsOf(
  sql: string,
  spans: { start: number; end: number }[],
): string[] {
  const bytes = new TextEncoder().encode(sql);
  const decoder = new TextDecoder();
  return spans.map((span) => decoder.decode(bytes.slice(span.start, span.end)));
}
