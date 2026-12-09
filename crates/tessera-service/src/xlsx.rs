//! 导出 XLSX。
//!
//! 为什么放后端：`.xlsx` 是 zip 里包着一堆 XML 的二进制格式，前端要么引一个
//! 几百 KB 的库，要么手写 zip。后端已经有 Rust，`rust_xlsxwriter` 是纯 Rust
//! 实现，不依赖 Office 或外部进程。
//!
//! 类型映射：数值写成数字单元格（Excel 里能直接求和），其余写文本。
//! 布尔、日期这些在结果集里本来就是文本或数字，不做猜测。

use rust_xlsxwriter::{Format, Workbook, Worksheet};
use tessera_core::Value;

/// 把结果集写成 XLSX 字节。
pub fn to_xlsx(
    sheet_name: &str,
    columns: &[String],
    rows: &[Vec<Value>],
) -> Result<Vec<u8>, String> {
    let mut workbook = Workbook::new();
    let sheet = workbook.add_worksheet();
    sheet
        .set_name(sanitize_sheet_name(sheet_name))
        .map_err(|e| e.to_string())?;

    // 表头加粗 + 冻结首行，长表滚动时列名不跑掉。
    let header = Format::new().set_bold();
    for (col, name) in columns.iter().enumerate() {
        sheet
            .write_string_with_format(0, col as u16, name, &header)
            .map_err(|e| e.to_string())?;
    }
    sheet.set_freeze_panes(1, 0).map_err(|e| e.to_string())?;

    for (row_index, row) in rows.iter().enumerate() {
        // 表头占第 0 行。
        let at = (row_index + 1) as u32;
        for (col_index, value) in row.iter().enumerate() {
            write_cell(sheet, at, col_index as u16, value)?;
        }
    }

    // 列宽按前 100 行的内容粗估：中文按两个字符宽算。
    for (col, name) in columns.iter().enumerate() {
        let mut width = display_width(name);
        for row in rows.iter().take(100) {
            if let Some(value) = row.get(col) {
                width = width.max(display_width(&value.display()));
            }
        }
        // 夹在 8 到 60 之间：太窄看不清，太宽浪费屏幕。
        sheet
            .set_column_width(col as u16, (width as f64).clamp(8.0, 60.0))
            .map_err(|e| e.to_string())?;
    }

    workbook.save_to_buffer().map_err(|e| e.to_string())
}

fn write_cell(
    sheet: &mut Worksheet,
    row: u32,
    col: u16,
    value: &Value,
) -> Result<(), String> {
    match value {
        Value::Null => {
            // 空单元格：不写任何东西，Excel 里就是空白。
        }
        Value::Integer(number) => {
            sheet
                .write_number(row, col, *number as f64)
                .map_err(|e| e.to_string())?;
        }
        Value::Real(number) => {
            // NaN / Inf 写不进数字单元格，退成文本。
            if number.is_finite() {
                sheet
                    .write_number(row, col, *number)
                    .map_err(|e| e.to_string())?;
            } else {
                sheet
                    .write_string(row, col, number.to_string())
                    .map_err(|e| e.to_string())?;
            }
        }
        Value::Text(text) => {
            sheet
                .write_string(row, col, clamp_cell_text(text).as_str())
                .map_err(|e| e.to_string())?;
        }
        Value::Blob(bytes) => {
            sheet
                .write_string(row, col, format!("<BLOB {} bytes>", bytes.len()))
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// Excel 单元格文本上限：32767 个字符。超长文本会让 rust_xlsxwriter
/// 直接报错，导出整份结果失败；这里截断并加省略号，保证其余单元格正常导出。
fn clamp_cell_text(text: &str) -> String {
    const LIMIT: usize = 32767;
    if text.chars().count() <= LIMIT {
        return text.to_string();
    }
    let mut out: String = text.chars().take(LIMIT - 1).collect();
    out.push('…');
    out
}

/// Excel 的工作表名限制：不超过 31 字符，且不能含 `[]:*?/\`。
fn sanitize_sheet_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '[' | ']' | ':' | '*' | '?' | '/' | '\\' => '_',
            other => other,
        })
        .take(31)
        .collect();
    // 工作表名不能以单引号开头或结尾。
    let cleaned = cleaned.trim_matches('\'').to_string();
    if cleaned.trim().is_empty() {
        String::from("Sheet1")
    } else {
        cleaned
    }
}

/// 估算显示宽度：ASCII 算 1，其余（中文等）算 2。
fn display_width(text: &str) -> usize {
    text.chars()
        .map(|c| if c.is_ascii() { 1 } else { 2 })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_a_workbook() {
        let columns = vec![String::from("id"), String::from("name")];
        let rows = vec![
            vec![Value::Integer(1), Value::Text(String::from("张三"))],
            vec![Value::Integer(2), Value::Null],
        ];
        let bytes = to_xlsx("users", &columns, &rows).unwrap();
        // zip 魔数：PK\x03\x04
        assert_eq!(&bytes[..4], b"PK\x03\x04");
        assert!(bytes.len() > 1000, "空文件不会这么大");
    }

    #[test]
    fn sheet_name_is_sanitized() {
        assert_eq!(sanitize_sheet_name("a/b:c"), "a_b_c");
        assert_eq!(sanitize_sheet_name(""), "Sheet1");
        // 首尾单引号 Excel 不允许。
        assert_eq!(sanitize_sheet_name("'quoted'"), "quoted");
        // 超长截断到 31
        let long = "x".repeat(50);
        assert_eq!(sanitize_sheet_name(&long).chars().count(), 31);
    }

    #[test]
    fn oversized_cell_text_is_clamped_instead_of_failing_export() {
        let columns = vec![String::from("body")];
        let rows = vec![vec![Value::Text("长".repeat(40000))]];
        let bytes = to_xlsx("t", &columns, &rows).expect("超长文本不应让整份导出失败");
        assert_eq!(&bytes[..4], b"PK\x03\x04");
        assert_eq!(clamp_cell_text("short"), "short");
        assert_eq!(clamp_cell_text(&"x".repeat(40000)).chars().count(), 32767);
    }

    #[test]
    fn display_width_counts_cjk_as_two() {
        assert_eq!(display_width("abc"), 3);
        assert_eq!(display_width("中文"), 4);
        assert_eq!(display_width("a中"), 3);
    }

    #[test]
    fn non_finite_numbers_become_text() {
        let columns = vec![String::from("v")];
        let rows = vec![vec![Value::Real(f64::NAN)]];
        let bytes = to_xlsx("t", &columns, &rows).unwrap();
        assert_eq!(&bytes[..4], b"PK\x03\x04");
    }
}
