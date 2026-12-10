//! 统一的数据搬运描述：producer → consumer。
//!
//! 目的不是再造一个传输引擎，而是让「导出当前结果」「多表导出」「CSV 导入」
//! 「库到库传输」共用同一份配置模型与文件命名规则。当前执行器只覆盖
//! 「producer → 文件」；数据库方向仍复用旧的导入 / 传输实现，但配置已经从
//! 这里生成，后续替换执行器时不需要再改调用方。

use serde::{Deserialize, Serialize};

use crate::Value;

/// 每个 producer 默认最多读取的行数。超过时标记 truncated，不静默截断。
pub const DEFAULT_MAX_ROWS: usize = 100_000;

/// 数据来源。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum TransferProducer {
    /// 已经加载在内存里的结果集（当前结果导出）。
    Rows {
        /// 列名。
        columns: Vec<String>,
        /// 行数据。
        rows: Vec<Vec<Value>>,
        /// 显示名 / XLSX 工作表名；缺省为 `result`。
        #[serde(default)]
        label: Option<String>,
    },
    /// 从连接里整表读取。
    Table {
        namespace: Option<String>,
        table: String,
    },
    /// CSV 文件（导入方向）。
    CsvFile {
        path: String,
        delimiter: String,
        has_header: bool,
    },
}

impl TransferProducer {
    /// 文件名模板里用的标签；Rows 没有表名。
    pub fn label(&self) -> &str {
        match self {
            Self::Rows { label, .. } => label.as_deref().unwrap_or("result"),
            Self::Table { table, .. } => table,
            Self::CsvFile { path, .. } => path
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or(path)
                .trim_end_matches(".csv"),
        }
    }

    pub fn namespace(&self) -> Option<&str> {
        match self {
            Self::Table { namespace, .. } => namespace.as_deref(),
            Self::Rows { .. } | Self::CsvFile { .. } => None,
        }
    }
}

/// 输出去向。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum TransferConsumer {
    /// 目录：每个 producer 一个文件，文件名用模板生成。
    Directory {
        directory: String,
        format: TransferFormat,
        /// 支持 `{table}` / `{namespace}` / `{timestamp}`。
        file_template: String,
    },
    /// 单个文件（当前结果导出 / 单表导出）。
    File {
        path: String,
        format: TransferFormat,
    },
    /// 写入数据库表（导入 / 库到库传输）。
    Table {
        conn_id: String,
        namespace: Option<String>,
        table: String,
        mode: TransferWriteMode,
    },
    /// 写入数据库的多张同名表（库到库传输；空 producers 表示源库全部表）。
    Tables {
        conn_id: String,
        namespace: Option<String>,
        mode: TransferWriteMode,
        #[serde(default)]
        drop_target: bool,
        #[serde(default)]
        clear_target: bool,
        #[serde(default)]
        ignore_errors: bool,
    },
}

/// 文件格式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TransferFormat {
    Csv,
    Xlsx,
}

impl TransferFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Xlsx => "xlsx",
        }
    }
}

/// 写入目标表时遇到重复键的策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TransferWriteMode {
    Error,
    Ignore,
    Update,
    Replace,
}

impl TransferWriteMode {
    pub fn parse(text: &str) -> Self {
        match text {
            "ignore" => Self::Ignore,
            "update" => Self::Update,
            "replace" => Self::Replace,
            _ => Self::Error,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Ignore => "ignore",
            Self::Update => "update",
            Self::Replace => "replace",
        }
    }
}

/// CSV 选项。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferCsvOptions {
    /// 分隔符，取第一个字符；空则用逗号。
    #[serde(default = "default_delimiter")]
    pub delimiter: String,
    #[serde(default = "default_true")]
    pub header: bool,
    /// 开头写 UTF-8 BOM：Excel 打开中文 CSV 不乱码。
    #[serde(default = "default_true")]
    pub bom: bool,
}

impl Default for TransferCsvOptions {
    fn default() -> Self {
        Self {
            delimiter: default_delimiter(),
            header: true,
            bom: true,
        }
    }
}

fn default_delimiter() -> String {
    String::from(",")
}

fn default_true() -> bool {
    true
}

/// 一次数据搬运的完整描述。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferSpec {
    pub producers: Vec<TransferProducer>,
    pub consumer: TransferConsumer,
    /// 每个 producer 的行数上限；None 用 [`DEFAULT_MAX_ROWS`]。
    #[serde(default)]
    pub max_rows: Option<usize>,
    #[serde(default)]
    pub csv: TransferCsvOptions,
}

impl TransferSpec {
    pub fn max_rows(&self) -> usize {
        self.max_rows.unwrap_or(DEFAULT_MAX_ROWS)
    }

    /// 只能写文件的 spec：consumer 必须是 Directory / File。
    pub fn is_file_output(&self) -> bool {
        matches!(
            self.consumer,
            TransferConsumer::Directory { .. } | TransferConsumer::File { .. }
        )
    }

    /// 基本校验；执行器还会按具体方向再检查。
    pub fn validate(&self) -> Result<(), String> {
        // 库到库传输允许空 producers（表示源库全部表）；文件输出必须有来源。
        if self.producers.is_empty() && !matches!(self.consumer, TransferConsumer::Tables { .. }) {
            return Err(String::from("至少需要一个数据来源"));
        }
        if matches!(self.max_rows, Some(0)) {
            return Err(String::from("行数上限必须大于 0"));
        }
        match &self.consumer {
            TransferConsumer::File { path, .. } => {
                if path.trim().is_empty() {
                    return Err(String::from("导出文件路径不能为空"));
                }
                if self.producers.len() != 1 {
                    return Err(String::from("单文件输出只能有一个数据来源"));
                }
            }
            TransferConsumer::Directory { directory, .. } => {
                if directory.trim().is_empty() {
                    return Err(String::from("导出目录不能为空"));
                }
            }
            TransferConsumer::Table { conn_id, table, .. } => {
                if conn_id.trim().is_empty() || table.trim().is_empty() {
                    return Err(String::from("目标连接和表名不能为空"));
                }
            }
            TransferConsumer::Tables { conn_id, .. } => {
                if conn_id.trim().is_empty() {
                    return Err(String::from("目标连接不能为空"));
                }
            }
        }
        Ok(())
    }
}

/// 文件扩展名（不含点）。
pub fn format_extension(format: TransferFormat) -> &'static str {
    format.extension()
}

/// 去掉文件名里的非法字符；空名回退到 `export`。
pub fn sanitize_file_stem(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|ch| match ch {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            ch if ch.is_control() => '_',
            ch => ch,
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        String::from("export")
    } else {
        trimmed.to_string()
    }
}

/// 按模板生成文件名（含扩展名）。
///
/// 模板支持 `{table}` / `{namespace}` / `{timestamp}`；不写扩展名时自动补上。
/// 已经是目标扩展名时不再重复追加。
pub fn render_file_name(
    template: &str,
    table: &str,
    namespace: Option<&str>,
    timestamp: &str,
    format: TransferFormat,
) -> String {
    let template = if template.trim().is_empty() {
        "{table}"
    } else {
        template.trim()
    };
    let rendered = template
        .replace("{table}", table)
        .replace("{namespace}", namespace.unwrap_or(""))
        .replace("{timestamp}", timestamp);
    let rendered = sanitize_file_stem(&rendered);
    let extension = format.extension();
    if rendered
        .to_ascii_lowercase()
        .ends_with(&format!(".{extension}"))
    {
        rendered
    } else {
        format!("{rendered}.{extension}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_replaces_placeholders_and_adds_extension() {
        assert_eq!(
            render_file_name(
                "{namespace}_{table}-{timestamp}",
                "orders",
                Some("shop"),
                "20261210-120000",
                TransferFormat::Csv
            ),
            "shop_orders-20261210-120000.csv"
        );
    }

    #[test]
    fn explicit_extension_is_not_duplicated() {
        assert_eq!(
            render_file_name("{table}.XLSX", "orders", None, "", TransferFormat::Xlsx),
            "orders.XLSX"
        );
    }

    #[test]
    fn empty_template_falls_back_to_table_name() {
        assert_eq!(
            render_file_name("   ", "users", None, "", TransferFormat::Csv),
            "users.csv"
        );
    }

    #[test]
    fn illegal_characters_are_replaced() {
        assert_eq!(
            render_file_name("{table}", "a/b:c*?\"<>|", None, "", TransferFormat::Csv),
            "a_b_c______.csv"
        );
    }

    #[test]
    fn empty_table_name_falls_back() {
        assert_eq!(sanitize_file_stem("..."), "export");
    }

    #[test]
    fn single_file_output_requires_one_producer() {
        let spec = TransferSpec {
            producers: vec![
                TransferProducer::Table {
                    namespace: None,
                    table: String::from("a"),
                },
                TransferProducer::Table {
                    namespace: None,
                    table: String::from("b"),
                },
            ],
            consumer: TransferConsumer::File {
                path: String::from("out.csv"),
                format: TransferFormat::Csv,
            },
            max_rows: None,
            csv: TransferCsvOptions::default(),
        };
        assert!(spec.validate().is_err());
    }
}
