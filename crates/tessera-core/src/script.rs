//! 「运行 SQL 文件」：把磁盘上的脚本流式执行进目标库。
//!
//! 和「在查询窗口里执行」是两条路径：
//!
//! - 查询窗口：文本已在编辑器里，整段发给 [`crate::session::SessionCommand::Query`]，
//!   结果集要回传给界面渲染。
//! - 运行 SQL 文件：文件可能有几百 MB，**不能整份读进内存**（前端更不行，
//!   会把 webview 撑爆）。这里用 [`tessera_sqlparse::script::ScriptReader`]
//!   按块读、逐条执行、丢弃结果集，内存只和单条语句的大小有关。
//!
//! 进度按字节位置和已执行语句数上报；单条语句失败时可以继续
//! （对应「遇到错误继续」勾选项）。

use std::fs::File;
use std::io::{BufReader, Read};
use std::sync::atomic::{AtomicBool, Ordering};

use tessera_sqlparse::script::ScriptReader;
use tessera_sqlparse::{Dialect, StatementKind};

use crate::driver::{Connection, QueryOptions};
use crate::error::{TesseraError, Result};

/// 一次脚本执行的选项。
#[derive(Debug, Clone)]
pub struct ScriptOptions {
    /// 脚本文件路径。
    pub path: String,
    /// 目标库/模式；`None` 表示沿用连接当前上下文。
    pub namespace: Option<String>,
    /// 单条语句最多取多少行。脚本导入不渲染结果集，给 1 行足够判断
    /// 「这条是不是查询」而不必把整张表拉回来。
    pub max_rows: usize,
    /// 某条语句失败后是否继续执行后面的语句。
    ///
    /// 对应 DBeaver `SQLScriptErrorHandling`：
    /// - `false` → `StopRollback`（停止并回滚）
    /// - `true` → `Ignore`（忽略错误继续）
    pub continue_on_error: bool,
    /// 出错停止时是否提交已成功的部分（对应 DBeaver 的 `STOP_COMMIT`）。
    ///
    /// 仅在 `continue_on_error == false` 时有意义：
    /// `true` 提交已执行部分，`false` 回滚。
    pub commit_on_error: bool,
    /// 每执行 N 条提交一次；`0` 表示不分批提交（交给服务端 autocommit）。
    pub commit_every: usize,
    /// 切分语句用的方言。默认按驱动名推断（见 [`dialect_of`]）。
    pub dialect: Dialect,
}

impl ScriptOptions {
    pub fn new(path: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            namespace: None,
            max_rows: 1,
            continue_on_error: false,
            commit_on_error: false,
            commit_every: 0,
            dialect: Dialect::Generic,
        }
    }

    /// 按驱动名设好方言（`mysql` / `postgres` / `sqlite` / `mssql`）。
    pub fn for_driver(mut self, driver: &str) -> Self {
        self.dialect = dialect_of(driver);
        self
    }
}

/// 驱动名 → 语句切分方言。
pub fn dialect_of(driver: &str) -> Dialect {
    Dialect::from_driver(driver)
}

/// 一次脚本执行的统计。
#[derive(Debug, Clone, Default)]
pub struct ScriptStats {
    /// 成功执行的语句数。
    pub statements: usize,
    /// 受影响行数累计（DDL 通常为 0）。
    pub affected: u64,
    /// 失败的语句数。
    pub failed: usize,
}

/// 进度快照。
#[derive(Debug, Clone, Default)]
pub struct ScriptProgress {
    /// 已执行的语句数（含失败）。
    pub statements_done: usize,
    /// 已消费的字节数。
    pub bytes_done: u64,
    /// 文件总字节数；取不到大小时为 0。
    pub bytes_total: u64,
    /// 当前语句的起始行号。
    pub line: usize,
    /// 已失败的语句数。
    pub failed: usize,
}

impl ScriptProgress {
    /// 0.0 ~ 1.0 的完成比例。总数未知时按 0 处理，避免除零。
    pub fn fraction(&self) -> f32 {
        if self.bytes_total == 0 {
            return 0.0;
        }
        (self.bytes_done as f32 / self.bytes_total as f32).clamp(0.0, 1.0)
    }
}

/// 单条语句失败的记录。
#[derive(Debug, Clone)]
pub struct ScriptFailure {
    /// 语句起始行号（1 基）。
    pub line: usize,
    /// 语句前 200 个字符，便于用户在日志里定位。
    pub preview: String,
    pub message: String,
}

/// 执行一个 SQL 脚本文件。
///
/// - `cancel` 在语句之间检查，置位后停止并返回已执行的统计。
/// - `on_progress` 每条语句后调用一次（调用方负责节流）。
/// - `on_failure` 在 `continue_on_error` 时逐条上报错误；
///   不继续时错误直接作为 `Err` 返回。
pub fn run_script(
    connection: &mut dyn Connection,
    options: &ScriptOptions,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(&ScriptProgress),
    mut on_failure: impl FnMut(&ScriptFailure),
) -> Result<ScriptStats> {
    let file = File::open(&options.path)
        .map_err(|err| TesseraError::Connection(format!("打开脚本失败: {err}")))?;
    let bytes_total = file.metadata().map(|meta| meta.len()).unwrap_or(0);
    let reader = BufReader::with_capacity(64 * 1024, file);

    // 脚本里的库上下文由目标库决定，先切一次，后续语句都在这个上下文里跑。
    connection.use_namespace(options.namespace.as_deref())?;

    let mut script = ScriptReader::new(reader, options.dialect);
    let mut stats = ScriptStats::default();
    let mut progress = ScriptProgress {
        bytes_total,
        ..ScriptProgress::default()
    };
    let query_options = QueryOptions {
        max_rows: options.max_rows.max(1),
    };

    while let Some(item) = script.next_statement() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let statement = match item {
            Ok(statement) => statement,
            // 切分本身出错（比如单条语句超过上限）说明脚本有问题，
            // 继续跑下去只会把后面的内容也拆错。
            Err(message) => return Err(TesseraError::Sql(message)),
        };
        progress.statements_done += 1;
        progress.line = statement.start_line;
        progress.bytes_done = script.position();

        let outcome = connection.query_with(&statement.sql, query_options);
        match outcome {
            Ok(result) => {
                stats.statements += 1;
                stats.affected += result.affected_rows.unwrap_or(0);
                // 查询语句在导入里没有展示价值，只统计条数。
                if statement.kind == StatementKind::Query {
                    stats.affected += 0;
                }
                // 分批提交：每 N 条落盘一次，避免长事务撑爆日志。
                if options.commit_every > 0 && stats.statements % options.commit_every == 0 {
                    connection.commit()?;
                }
            }
            Err(err) => {
                stats.failed += 1;
                progress.failed = stats.failed;
                let failure = ScriptFailure {
                    line: statement.start_line,
                    preview: preview_of(&statement.sql),
                    message: err.to_string(),
                };
                if options.continue_on_error {
                    on_failure(&failure);
                } else {
                    // 出错停止：按 `commit_on_error` 决定提交还是回滚已执行部分。
                    if options.commit_on_error {
                        let _ = connection.commit();
                    } else {
                        let _ = connection.rollback();
                    }
                    on_progress(&progress);
                    return Err(TesseraError::Sql(format!(
                        "第 {} 行执行失败：{}",
                        failure.line, failure.message
                    )));
                }
            }
        }
        on_progress(&progress);
    }

    // 正常结束：分批模式下提交剩余部分。
    if options.commit_every > 0 {
        connection.commit()?;
    }

    // 只有读完了整个文件才把进度补满。取消时文件还剩一截，
    // 补满会让用户以为脚本已经全部跑完。
    if !cancel.load(Ordering::Relaxed) {
        progress.bytes_done = if bytes_total > 0 {
            bytes_total
        } else {
            progress.bytes_done
        };
    }
    on_progress(&progress);
    Ok(stats)
}

/// 语句摘要：压成一行，最多 200 个字符。
fn preview_of(sql: &str) -> String {
    let flat: String = sql
        .chars()
        .map(|ch| if ch == '\n' || ch == '\r' { ' ' } else { ch })
        .collect();
    let trimmed = flat.trim();
    if trimmed.chars().count() <= 200 {
        return trimmed.to_string();
    }
    let cut: String = trimmed.chars().take(200).collect();
    format!("{cut}…")
}

/// 统计文件大小，用于在开始前给进度条定标。
pub fn script_size(path: &str) -> u64 {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(_) => return 0,
    };
    let mut buffer = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => total += n as u64,
            Err(_) => break,
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::{ColumnInfo, QueryResult, TableInfo};
    use std::io::Write;

    /// 记录执行过的语句；`fail_on` 里的语句返回错误。
    struct RecordingConnection {
        executed: Vec<String>,
        fail_on: Option<String>,
        in_tx: bool,
    }

    impl Connection for RecordingConnection {
        fn query_with(&mut self, sql: &str, _options: QueryOptions) -> Result<QueryResult> {
            self.executed.push(sql.to_string());
            if self.fail_on.as_deref() == Some(sql) {
                return Err(TesseraError::Sql(String::from("模拟失败")));
            }
            Ok(QueryResult {
                columns: Vec::new(),
                rows: Vec::new(),
                affected_rows: Some(1),
                truncated: false,
                elapsed_ms: 0,
            })
        }
        fn schema_in(&mut self, _namespace: Option<&str>) -> Result<Vec<TableInfo>> {
            Ok(Vec::new())
        }
        fn columns_in(
            &mut self,
            _namespace: Option<&str>,
            _table: &str,
        ) -> Result<Vec<ColumnInfo>> {
            Ok(Vec::new())
        }
        fn begin(&mut self) -> Result<()> {
            self.in_tx = true;
            Ok(())
        }
        fn ping(&mut self) -> Result<()> {
            Ok(())
        }
        fn commit(&mut self) -> Result<()> {
            self.in_tx = false;
            Ok(())
        }
        fn rollback(&mut self) -> Result<()> {
            self.in_tx = false;
            Ok(())
        }
        fn close(&mut self) {}
    }

    fn temp_script(name: &str, contents: &str) -> String {
        let mut path = std::env::temp_dir();
        path.push(format!("tessera-script-{name}.sql"));
        let mut file = File::create(&path).expect("建临时脚本");
        file.write_all(contents.as_bytes()).expect("写临时脚本");
        path.to_string_lossy().to_string()
    }

    fn run(contents: &str, fail_on: Option<&str>, continue_on_error: bool) -> (ScriptStats, Vec<String>) {
        let path = temp_script("run", contents);
        let mut connection = RecordingConnection {
            executed: Vec::new(),
            fail_on: fail_on.map(|value| value.to_string()),
            in_tx: false,
        };
        let options = ScriptOptions {
            continue_on_error,
            ..ScriptOptions::new(path).for_driver("mysql")
        };
        let stats = run_script(
            &mut connection,
            &options,
            &AtomicBool::new(false),
            |_| {},
            |_| {},
        )
        .expect("脚本应执行成功");
        let executed = connection.executed.clone();
        (stats, executed)
    }

    #[test]
    fn executes_every_statement_in_order() {
        let (stats, executed) = run("CREATE TABLE t(a int);\nINSERT INTO t VALUES (1);\n", None, false);
        assert_eq!(stats.statements, 2);
        assert_eq!(executed.len(), 2);
        assert!(executed[0].starts_with("CREATE TABLE"));
        assert!(executed[1].starts_with("INSERT INTO"));
    }

    #[test]
    fn stops_at_first_error_by_default() {
        let path = temp_script("stop", "SELECT 1;\nBOOM;\nSELECT 3;");
        let mut connection = RecordingConnection {
            executed: Vec::new(),
            fail_on: Some(String::from("BOOM")),
            in_tx: false,
        };
        let result = run_script(
            &mut connection,
            &ScriptOptions::new(path).for_driver("mysql"),
            &AtomicBool::new(false),
            |_| {},
            |_| {},
        );
        assert!(result.is_err(), "默认应在出错处停止");
        assert_eq!(connection.executed, vec!["SELECT 1", "BOOM"]);
    }

    #[test]
    fn continues_past_errors_when_asked() {
        let path = temp_script("continue", "SELECT 1;\nBOOM;\nSELECT 3;");
        let mut connection = RecordingConnection {
            executed: Vec::new(),
            fail_on: Some(String::from("BOOM")),
            in_tx: false,
        };
        let mut failures = Vec::new();
        let stats = run_script(
            &mut connection,
            &ScriptOptions {
                continue_on_error: true,
                ..ScriptOptions::new(path).for_driver("mysql")
            },
            &AtomicBool::new(false),
            |_| {},
            |failure| failures.push(failure.line),
        )
        .expect("勾选继续时不应整体失败");
        assert_eq!(stats.statements, 2);
        assert_eq!(stats.failed, 1);
        assert_eq!(failures, vec![2]);
        assert_eq!(connection.executed.len(), 3);
    }

    #[test]
    fn stops_when_cancelled() {
        let path = temp_script("cancel", "SELECT 1;\nSELECT 2;\nSELECT 3;");
        let mut connection = RecordingConnection {
            executed: Vec::new(),
            fail_on: None,
            in_tx: false,
        };
        let cancel = AtomicBool::new(true);
        let stats = run_script(
            &mut connection,
            &ScriptOptions::new(path).for_driver("mysql"),
            &cancel,
            |_| {},
            |_| {},
        )
        .expect("取消不算失败");
        assert_eq!(stats.statements, 0);
        assert!(connection.executed.is_empty());
    }

    #[test]
    fn reports_progress_reaching_full_size() {
        let path = temp_script("progress", "SELECT 1;\nSELECT 2;\n");
        let mut connection = RecordingConnection {
            executed: Vec::new(),
            fail_on: None,
            in_tx: false,
        };
        let mut last = ScriptProgress::default();
        run_script(
            &mut connection,
            &ScriptOptions::new(path).for_driver("mysql"),
            &AtomicBool::new(false),
            |progress| last = progress.clone(),
            |_| {},
        )
        .expect("脚本应执行成功");
        assert_eq!(last.statements_done, 2);
        assert!(last.bytes_total > 0);
        assert_eq!(last.bytes_done, last.bytes_total);
        assert!((last.fraction() - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn cancelled_run_does_not_report_full_size() {
        let path = temp_script("cancel-progress", "SELECT 1;\nSELECT 2;\nSELECT 3;");
        let mut connection = RecordingConnection {
            executed: Vec::new(),
            fail_on: None,
            in_tx: false,
        };
        let cancel = AtomicBool::new(false);
        let mut last = ScriptProgress::default();
        run_script(
            &mut connection,
            &ScriptOptions::new(path).for_driver("mysql"),
            &cancel,
            |progress| {
                // 跑完第一条就取消：剩下的语句不会再执行。
                if progress.statements_done >= 1 {
                    cancel.store(true, Ordering::Relaxed);
                }
                last = progress.clone();
            },
            |_| {},
        )
        .expect("取消不算失败");
        assert_eq!(last.statements_done, 1);
        assert!(last.bytes_total > 0);
        assert!(
            last.bytes_done < last.bytes_total,
            "取消时文件还没读完，进度不应被补成 100%（实际 {} / {}）",
            last.bytes_done,
            last.bytes_total
        );
    }

    #[test]
    fn preview_is_single_line_and_bounded() {
        let long = format!("SELECT\n{}\nFROM t", "x".repeat(400));
        let preview = preview_of(&long);
        assert!(!preview.contains('\n'));
        assert!(preview.chars().count() <= 201);
    }
}
