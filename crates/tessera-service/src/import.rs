//! CSV 文件导入：后端读取、解码、解析并分批执行 INSERT。
//!
//! 放在后端是为了两个原因：GBK 解码（Windows 代码页）与大批量文件
//! 不经过前端（100 MB 的文件不会变成 JS 字符串和上百万个对象）。

use std::time::Instant;

use tessera_core::Driver;

/// 重复键策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportStrategy {
    Error,
    Ignore,
    Update,
    /// MySQL `REPLACE INTO`：先删旧行再插入（触发器与级联会生效）。
    Replace,
}

#[derive(Debug, Clone)]
pub struct CsvImportOptions {
    pub path: String,
    pub delimiter: char,
    pub has_header: bool,
    pub table: String,
    pub namespace: Option<String>,
    pub strategy: ImportStrategy,
    /// 更新策略需要主键列。
    pub primary_key: Vec<String>,
    /// 每批多少行合成一条 INSERT。
    pub rows_per_statement: usize,
}

impl Default for CsvImportOptions {
    fn default() -> Self {
        Self {
            path: String::new(),
            delimiter: ',',
            has_header: true,
            table: String::new(),
            namespace: None,
            strategy: ImportStrategy::Error,
            primary_key: Vec::new(),
            rows_per_statement: 100,
        }
    }
}

#[derive(Debug, Default, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CsvImportStats {
    pub rows: usize,
    pub failed: usize,
    pub statements: usize,
    pub elapsed_ms: u64,
}

/// 解析 CSV 文本（RFC 4180）：引号字段、`""` 转义、字段内换行。
pub fn parse_csv(text: &str, delimiter: char) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut chars = text.chars().peekable();
    let mut quoted = false;
    let mut any = false;
    // 当前行是否出现过引号字段。`""` 是一个有意的空字符串，而完全空白的行
    // （常见于文件末尾的换行）应当跳过，两者靠这个标记区分。
    let mut quoted_field = false;
    while let Some(ch) = chars.next() {
        any = true;
        if quoted {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    quoted = false;
                }
            } else {
                field.push(ch);
            }
        } else if ch == '"' && field.is_empty() {
            quoted = true;
            quoted_field = true;
        } else if ch == delimiter {
            row.push(std::mem::take(&mut field));
        } else if ch == '\n' || ch == '\r' {
            if ch == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            row.push(std::mem::take(&mut field));
            push_row(&mut rows, std::mem::take(&mut row), quoted_field);
            quoted_field = false;
        } else {
            field.push(ch);
        }
    }
    if any && (!field.is_empty() || !row.is_empty()) {
        row.push(field);
        push_row(&mut rows, row, quoted_field);
    }
    rows
}

/// 收下一行；只有单个空字段、且没有引号的行视为空白行，直接丢掉。
fn push_row(rows: &mut Vec<Vec<String>>, row: Vec<String>, quoted_field: bool) {
    if !quoted_field && row.len() == 1 && row[0].is_empty() {
        return;
    }
    rows.push(row);
}

fn quote(driver: &dyn Driver, name: &str) -> String {
    driver.quote_ident(name)
}

fn literal(value: &str) -> String {
    // 所有值按字符串字面量发送，让数据库按列类型做转换。
    format!("'{}'", value.replace('\'', "''"))
}

fn qualified(driver: &dyn Driver, namespace: Option<&str>, table: &str) -> String {
    driver.qualified(namespace, table)
}

fn insert_prefix(driver: &dyn Driver, strategy: ImportStrategy) -> &'static str {
    match strategy {
        ImportStrategy::Ignore => match driver.name() {
            "mysql" => "INSERT IGNORE INTO",
            "sqlite" => "INSERT OR IGNORE INTO",
            _ => "INSERT INTO",
        },
        ImportStrategy::Replace => "REPLACE INTO",
        _ => "INSERT INTO",
    }
}

fn insert_suffix(
    driver: &dyn Driver,
    strategy: ImportStrategy,
    columns: &[String],
    primary_key: &[String],
) -> String {
    match strategy {
        ImportStrategy::Error => String::new(),
        ImportStrategy::Ignore => match driver.name() {
            "postgres" => String::from(" ON CONFLICT DO NOTHING"),
            _ => String::new(),
        },
        ImportStrategy::Replace => String::new(),
        ImportStrategy::Update => {
            let updates: Vec<&String> = columns
                .iter()
                .filter(|name| {
                    !primary_key
                        .iter()
                        .any(|key| key.eq_ignore_ascii_case(name))
                })
                .collect();
            if updates.is_empty() {
                return String::new();
            }
            match driver.name() {
                "mysql" => format!(
                    " ON DUPLICATE KEY UPDATE {}",
                    updates
                        .iter()
                        .map(|name| {
                            format!(
                                "{} = VALUES({})",
                                quote(driver, name),
                                quote(driver, name)
                            )
                        })
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                "postgres" | "sqlite" if !primary_key.is_empty() => format!(
                    " ON CONFLICT ({}) DO UPDATE SET {}",
                    primary_key
                        .iter()
                        .map(|name| quote(driver, name))
                        .collect::<Vec<_>>()
                        .join(", "),
                    updates
                        .iter()
                        .map(|name| format!(
                            "{} = EXCLUDED.{}",
                            quote(driver, name),
                            quote(driver, name)
                        ))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                _ => String::new(),
            }
        }
    }
}

/// 执行导入：读文件 → 解析 → 分批 INSERT。
pub fn import_csv(
    conn: &mut dyn tessera_core::Connection,
    driver: &dyn Driver,
    options: &CsvImportOptions,
) -> Result<CsvImportStats, String> {
    let started = Instant::now();
    let bytes = std::fs::read(&options.path).map_err(|e| format!("读取文件失败：{e}"))?;
    let text = super::encoding::decode(&bytes).text;
    let mut rows = parse_csv(&text, options.delimiter);
    if rows.is_empty() {
        return Err(String::from("文件里没有数据"));
    }
    let header: Vec<String> = if options.has_header {
        rows.remove(0)
    } else {
        (1..=rows.first().map(Vec::len).unwrap_or(0))
            .map(|index| format!("column_{index}"))
            .collect()
    };
    if header.is_empty() {
        return Err(String::from("没有可导入的列"));
    }
    let columns: Vec<String> = header
        .iter()
        .enumerate()
        .map(|(index, name)| {
            if name.trim().is_empty() {
                format!("column_{}", index + 1)
            } else {
                name.trim().to_string()
            }
        })
        .collect();

    let table = qualified(driver, options.namespace.as_deref(), &options.table);
    let column_sql = columns
        .iter()
        .map(|name| quote(driver, name))
        .collect::<Vec<_>>()
        .join(", ");
    let prefix = insert_prefix(driver, options.strategy);
    let suffix = insert_suffix(driver, options.strategy, &columns, &options.primary_key);
    let batch = options.rows_per_statement.max(1);
    let mut stats = CsvImportStats::default();

    // PostgreSQL：没有「忽略/更新」需求时走 COPY，比逐行 INSERT 快一个量级。
    // COPY 失败（权限、触发器要求等）时回退到下面的 INSERT 路径。
    if driver.name() == "postgres" && options.strategy == ImportStrategy::Error {
        let data: Vec<Vec<String>> = rows
            .iter()
            .map(|row| {
                (0..columns.len())
                    .map(|index| row.get(index).cloned().unwrap_or_default())
                    .collect()
            })
            .collect();
        if let Ok(copied) =
            conn.copy_in(options.namespace.as_deref(), &options.table, &columns, &data)
        {
            stats.rows = copied as usize;
            stats.statements = 1;
            stats.elapsed_ms = started.elapsed().as_millis() as u64;
            return Ok(stats);
        }
    }

    for chunk in rows.chunks(batch) {
        let tuples = chunk
            .iter()
            .map(|row| {
                let values = (0..columns.len())
                    .map(|index| {
                        row.get(index)
                            .filter(|value| !value.is_empty())
                            .map(|value| literal(value))
                            .unwrap_or_else(|| String::from("NULL"))
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("({values})")
            })
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!("{prefix} {table} ({column_sql}) VALUES {tuples}{suffix}");
        match conn.query(&sql) {
            Ok(_) => {
                stats.rows += chunk.len();
                stats.statements += 1;
            }
            Err(_error) if options.strategy == ImportStrategy::Ignore => {
                // 整批失败时逐行重试，跳过重复键，其余错误继续算失败。
                for row in chunk {
                    let values = (0..columns.len())
                        .map(|index| {
                            row.get(index)
                                .filter(|value| !value.is_empty())
                                .map(|value| literal(value))
                                .unwrap_or_else(|| String::from("NULL"))
                        })
                        .collect::<Vec<_>>()
                        .join(", ");
                    let sql =
                        format!("{prefix} {table} ({column_sql}) VALUES ({values}){suffix}");
                    match conn.query(&sql) {
                        Ok(_) => stats.rows += 1,
                        Err(_) => stats.failed += 1,
                    }
                    stats.statements += 1;
                }
            }
            Err(error) => {
                return Err(format!("导入失败：{error}"));
            }
        }
    }
    stats.elapsed_ms = started.elapsed().as_millis() as u64;
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_quoted_fields_and_newlines() {
        let rows = parse_csv("id,name,note\n1,\"a,b\",\"line1\nline2\"\n2,\"say \"\"hi\"\"\",", ',');
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1][1], "a,b");
        assert_eq!(rows[1][2], "line1\nline2");
        assert_eq!(rows[2][1], "say \"hi\"");
    }

    #[test]
    fn parses_crlf() {
        let rows = parse_csv("a,b\r\n1,2\r\n", ',');
        assert_eq!(rows, vec![vec!["a", "b"], vec!["1", "2"]]);
    }

    #[test]
    fn skips_trailing_newline() {
        let rows = parse_csv("a\n1\n", ',');
        assert_eq!(rows.len(), 2);
    }

    #[test]
    fn skips_blank_lines_but_keeps_quoted_empty_fields() {
        let rows = parse_csv("a,b\n1,2\n\n3,4\n\n", ',');
        assert_eq!(
            rows,
            vec![vec!["a", "b"], vec!["1", "2"], vec!["3", "4"]],
            "空白行不应该变成一整行 NULL"
        );
        // 单列 CSV 里，`\"\"` 是有意的空字符串，不能当成空白行丢掉。
        let rows = parse_csv("v\n\"\"\n", ',');
        assert_eq!(rows, vec![vec!["v"], vec![""]]);
        // `,,` 是三列空值，同样保留。
        let rows = parse_csv("a,b,c\n,,\n", ',');
        assert_eq!(rows, vec![vec!["a", "b", "c"], vec!["", "", ""]]);
    }
}
