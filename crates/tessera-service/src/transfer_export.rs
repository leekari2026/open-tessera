//! 统一导出执行器：producer（结果集 / 表）→ consumer（文件 / 目录）。
//!
//! 多表导出与「当前结果导出」共用这里的写文件逻辑。数据库方向的 consumer
//! 仍由已有的导入 / 传输实现处理，不在本模块。

use std::sync::mpsc;

use serde::Serialize;
use tessera_core::transfer_spec::{
    render_file_name, TransferConsumer, TransferCsvOptions, TransferFormat, TransferProducer,
    TransferSpec,
};
use tessera_core::{DateTimeParts, Value};

use crate::state::AppState;

/// 一个输出文件的结果。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferFileResult {
    /// 来源标签（表名 / `result`）。
    pub source: String,
    pub path: String,
    pub rows: usize,
    /// 达到行数上限，只导出了前 N 行。
    pub truncated: bool,
    pub error: Option<String>,
}

/// 一次导出的汇总。
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferExportOutcome {
    pub files: Vec<TransferFileResult>,
    pub rows: usize,
    pub failed: usize,
}

impl TransferExportOutcome {
    pub fn summary(&self) -> String {
        let ok = self
            .files
            .iter()
            .filter(|file| file.error.is_none())
            .count();
        let failed = self.failed;
        if failed == 0 {
            format!("已导出 {ok} 个文件，共 {} 行", self.rows)
        } else {
            format!("已导出 {ok} 个文件，{failed} 个失败，共 {} 行", self.rows)
        }
    }
}

/// 执行一次文件导出。
pub fn run_file_export(
    state: &AppState,
    conn_id: &str,
    spec: &TransferSpec,
) -> Result<TransferExportOutcome, String> {
    spec.validate()?;
    if !spec.is_file_output() {
        return Err(String::from("该执行器只支持导出到文件"));
    }

    let timestamp = timestamp();
    let max_rows = spec.max_rows();
    let mut outcome = TransferExportOutcome::default();

    for producer in &spec.producers {
        let source = producer.label().to_string();
        let path = match output_path(&spec.consumer, producer, &timestamp, spec) {
            Ok(path) => path,
            Err(error) => {
                outcome.failed += 1;
                outcome.files.push(TransferFileResult {
                    source,
                    path: String::new(),
                    rows: 0,
                    truncated: false,
                    error: Some(error),
                });
                continue;
            }
        };

        let materialized = match materialize(state, conn_id, producer, max_rows) {
            Ok(value) => value,
            Err(error) => {
                outcome.failed += 1;
                outcome.files.push(TransferFileResult {
                    source,
                    path: path.display().to_string(),
                    rows: 0,
                    truncated: false,
                    error: Some(error),
                });
                continue;
            }
        };

        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|e| format!("创建导出目录失败: {e}"))?;
            }
        }

        let format = consumer_format(&spec.consumer);
        let result = match format {
            TransferFormat::Csv => {
                let text = to_csv(&materialized.columns, &materialized.rows, &spec.csv);
                std::fs::write(&path, text).map_err(|e| format!("写入失败: {e}"))
            }
            TransferFormat::Xlsx => {
                let bytes =
                    crate::xlsx::to_xlsx(&source, &materialized.columns, &materialized.rows)?;
                std::fs::write(&path, bytes).map_err(|e| format!("写入失败: {e}"))
            }
        };

        match result {
            Ok(()) => {
                outcome.rows += materialized.rows.len();
                outcome.files.push(TransferFileResult {
                    source,
                    path: path.display().to_string(),
                    rows: materialized.rows.len(),
                    truncated: materialized.truncated,
                    error: None,
                });
            }
            Err(error) => {
                outcome.failed += 1;
                outcome.files.push(TransferFileResult {
                    source,
                    path: path.display().to_string(),
                    rows: 0,
                    truncated: materialized.truncated,
                    error: Some(error),
                });
            }
        }
    }

    Ok(outcome)
}

struct Materialized {
    columns: Vec<String>,
    rows: Vec<Vec<Value>>,
    truncated: bool,
}

fn materialize(
    state: &AppState,
    conn_id: &str,
    producer: &TransferProducer,
    max_rows: usize,
) -> Result<Materialized, String> {
    match producer {
        TransferProducer::Rows { columns, rows, .. } => {
            let truncated = rows.len() > max_rows;
            let mut rows = rows.clone();
            if truncated {
                rows.truncate(max_rows);
            }
            Ok(Materialized {
                columns: columns.clone(),
                rows,
                truncated,
            })
        }
        TransferProducer::Table { namespace, table } => {
            let driver_name =
                state.with_session(conn_id, |session| session.profile.driver.clone())?;
            let registry = tessera_drivers::default_registry();
            let driver = registry
                .find(&driver_name)
                .ok_or_else(|| format!("未找到驱动: {driver_name}"))?;
            let sql = format!(
                "SELECT * FROM {}",
                driver.qualified(namespace.as_deref(), table)
            );

            let (tx, rx) = mpsc::channel();
            let sent = state.with_session(conn_id, |session| {
                session
                    .handle
                    .send(tessera_core::session::SessionCommand::ExportQuery {
                        sql,
                        namespace: namespace.clone(),
                        // 多取一行只用于判断是否被截断。
                        max_rows: max_rows.saturating_add(1),
                        reply: tx,
                    })
            })?;
            if !sent {
                return Err(String::from("连接已断开"));
            }
            let result = rx
                .recv_timeout(std::time::Duration::from_secs(300))
                .map_err(|_| format!("读取表 {table} 超时"))?
                .map_err(|e| e.to_string())?;

            let truncated = result.rows.len() > max_rows;
            let mut rows = result.rows;
            if truncated {
                rows.truncate(max_rows);
            }
            Ok(Materialized {
                columns: result
                    .columns
                    .into_iter()
                    .map(|column| column.name)
                    .collect(),
                rows,
                truncated,
            })
        }
        TransferProducer::CsvFile { .. } => {
            Err(String::from("CSV 文件是导入来源，不能用于文件导出"))
        }
    }
}

fn consumer_format(consumer: &TransferConsumer) -> TransferFormat {
    match consumer {
        TransferConsumer::Directory { format, .. } | TransferConsumer::File { format, .. } => {
            *format
        }
        TransferConsumer::Table { .. } | TransferConsumer::Tables { .. } => TransferFormat::Csv,
    }
}

fn output_path(
    consumer: &TransferConsumer,
    producer: &TransferProducer,
    timestamp: &str,
    spec: &TransferSpec,
) -> Result<std::path::PathBuf, String> {
    match consumer {
        TransferConsumer::File { path, .. } => Ok(std::path::PathBuf::from(path)),
        TransferConsumer::Directory {
            directory,
            format,
            file_template,
        } => {
            let name = render_file_name(
                file_template,
                producer.label(),
                producer.namespace(),
                timestamp,
                *format,
            );
            Ok(std::path::Path::new(directory).join(name))
        }
        TransferConsumer::Table { .. } | TransferConsumer::Tables { .. } => {
            let _ = spec;
            Err(String::from(
                "数据库目标是导入 / 传输方向，不能用于文件导出",
            ))
        }
    }
}

/// 时间戳：`20261210-143000`。
fn timestamp() -> String {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0);
    let parts = DateTimeParts::from_millis(millis);
    format!(
        "{:04}{:02}{:02}-{:02}{:02}00",
        parts.year, parts.month, parts.day, parts.hour, parts.minute
    )
}

/// CSV 编码：带引号转义、可选表头与 UTF-8 BOM。
pub fn to_csv(columns: &[String], rows: &[Vec<Value>], options: &TransferCsvOptions) -> String {
    let delimiter = options.delimiter.chars().next().unwrap_or(',');
    let mut out = String::new();
    if options.bom {
        out.push('\u{feff}');
    }
    if options.header {
        out.push_str(&csv_record(columns.iter().cloned(), delimiter));
        out.push('\n');
    }
    for row in rows {
        out.push_str(&csv_record(row.iter().map(csv_value), delimiter));
        out.push('\n');
    }
    out
}

fn csv_value(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        other => other.display(),
    }
}

fn csv_record(fields: impl Iterator<Item = String>, delimiter: char) -> String {
    fields
        .map(|field| csv_escape(&field, delimiter))
        .collect::<Vec<_>>()
        .join(&delimiter.to_string())
}

fn csv_escape(field: &str, delimiter: char) -> String {
    if field.contains(delimiter)
        || field.contains('"')
        || field.contains('\n')
        || field.contains('\r')
    {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_quotes_delimiters_quotes_and_newlines() {
        let columns = vec![String::from("a"), String::from("b")];
        let rows = vec![vec![
            Value::Text(String::from("x,y")),
            Value::Text(String::from("say \"hi\"\nnow")),
        ]];
        let csv = to_csv(&columns, &rows, &TransferCsvOptions::default());
        assert!(csv.starts_with('\u{feff}'));
        assert!(csv.contains("a,b"));
        assert!(csv.contains("\"x,y\",\"say \"\"hi\"\"\nnow\""));
    }

    #[test]
    fn null_is_empty_without_quotes() {
        let csv = to_csv(
            &[String::from("a")],
            &[vec![Value::Null]],
            &TransferCsvOptions {
                delimiter: String::from(","),
                header: false,
                bom: false,
            },
        );
        assert_eq!(csv, "\n");
    }

    #[test]
    fn custom_delimiter_is_used() {
        let csv = to_csv(
            &[String::from("a"), String::from("b")],
            &[vec![Value::Integer(1), Value::Integer(2)]],
            &TransferCsvOptions {
                delimiter: String::from("\t"),
                header: true,
                bom: false,
            },
        );
        assert_eq!(csv, "a\tb\n1\t2\n");
    }
}
