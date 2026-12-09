//! 脚本执行调度：错误策略、事务包裹、分批提交。
//!
//! 对应 DBeaver `SQLScriptProcessor`（`org.jkiss.dbeaver.model.sql.exec`）。
//! 它把「逐条执行」这件事从会话层抽出来，让策略成为数据而不是散落的 `if`。
//!
//! 三个决策维度（对齐 DBeaver 的枚举）：
//! - [`ErrorHandling`]：出错后回滚 / 提交 / 忽略
//! - [`CommitType`]：自动提交 / 不提交 / 每 N 条提交
//!
//! 会话层（[`crate::session`]）只负责把命令翻译成这里的调用，
//! 这样「编辑器执行」和「运行 SQL 文件」共享同一套语义。

use std::time::Instant;

use crate::driver::{Connection, QueryOptions, QueryResult};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// 出错后的处理方式。对应 DBeaver `SQLScriptErrorHandling`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ErrorHandling {
    /// 停止执行并回滚（DBeaver 默认）。
    #[default]
    StopRollback,
    /// 停止执行但提交已成功的部分。
    StopCommit,
    /// 忽略错误继续执行。
    Ignore,
    /// 出错时询问前端（编辑器执行）。没有人可以问时按「停止并回滚」处理。
    Ask,
}

/// 出错后用户的选择。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorChoice {
    /// 停止执行。
    Stop,
    /// 重新执行刚才失败的那条语句。
    Retry,
    /// 跳过这一条，继续后面的语句。
    Skip,
    /// 之后出错的语句都不再询问，直接跳过。
    IgnoreAll,
}

/// 提交策略。对应 DBeaver `SQLScriptCommitType`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CommitType {
    /// 每条语句自动提交（交给驱动/服务端的 autocommit）。
    #[default]
    Autocommit,
    /// 不提交：会话层在执行前先开事务，跑完后事务留给用户提交或回滚。
    /// 出错时按 [`ErrorHandling`] 回滚或提交已成功的部分。
    NoCommit,
    /// 每执行 N 条提交一次；结束时提交剩余。
    EveryLines(usize),
}

/// 一次脚本执行的选项。
#[derive(Debug, Clone, Copy)]
pub struct ExecOptions {
    pub error_handling: ErrorHandling,
    pub commit_type: CommitType,
    /// 单条语句最多取多少行。脚本执行通常不需要结果集，给 1 行足够判断类型。
    pub max_rows: usize,
    /// 单条语句的超时；`None` 表示不限制。只有具备原生取消能力的驱动能真正中断。
    pub statement_timeout: Option<Duration>,
}

impl Default for ExecOptions {
    fn default() -> Self {
        Self {
            error_handling: ErrorHandling::default(),
            commit_type: CommitType::default(),
            max_rows: 1,
            statement_timeout: None,
        }
    }
}

impl ExecOptions {
    /// 编辑器执行用的默认策略：遇错即停、不额外提交、最多取 1000 行。
    pub fn interactive(max_rows: usize) -> Self {
        Self {
            error_handling: ErrorHandling::StopRollback,
            commit_type: CommitType::Autocommit,
            max_rows,
            statement_timeout: None,
        }
    }
}

/// 单条语句失败的信息。
#[derive(Debug, Clone)]
pub struct Failure {
    /// 语句在批次里的下标（0 基）。
    pub index: usize,
    pub message: String,
}

/// 一条语句的执行结果。
#[derive(Debug)]
pub struct Executed {
    pub index: usize,
    pub result: QueryResult,
}

/// 脚本执行结果。
#[derive(Debug, Default)]
pub struct ExecOutcome {
    pub executed: usize,
    pub affected: u64,
    pub elapsed_ms: u128,
    pub cancelled: bool,
    pub failures: Vec<Failure>,
    /// 结束时是否提交了事务。
    pub committed: bool,
    /// 结束时是否回滚了事务。
    pub rolled_back: bool,
    /// 是否有语句因超时被中断。
    pub timed_out: bool,
}

/// 出错时的询问回调：语句下标、错误信息、后面还有没有语句 → 用户选择。
pub type ErrorResolver<'a> = Box<dyn FnMut(usize, &str, bool) -> ErrorChoice + 'a>;

/// 逐条执行器。
///
/// 不持有连接——每次执行都传入 `&mut dyn Connection`，
/// 让会话层保持「一个线程一个连接」的模型。
pub struct ScriptProcessor<'a> {
    connection: &'a mut dyn Connection,
    options: ExecOptions,
    /// 出错时询问用户；没设置时 `Ask` 退化为「停止并回滚」。
    ask: Option<ErrorResolver<'a>>,
}

impl<'a> ScriptProcessor<'a> {
    pub fn new(connection: &'a mut dyn Connection, options: ExecOptions) -> Self {
        Self {
            connection,
            options,
            ask: None,
        }
    }

    /// 设置出错时的询问回调（参数：语句下标、错误信息、后面还有没有语句）。
    pub fn set_error_resolver(
        &mut self,
        resolver: ErrorResolver<'a>,
    ) {
        self.ask = Some(resolver);
    }

    /// 执行一批语句。
    ///
    /// `cancel` 在每个语句之前检查；返回 `true` 表示已请求取消。
    /// `on_result` 在每条成功语句之后调用，用于把结果集推给前端。
    pub fn run<F, C>(&mut self, statements: &[String], mut on_result: F, cancel: C) -> ExecOutcome
    where
        F: FnMut(Executed),
        C: Fn() -> bool,
    {
        let started = Instant::now();
        let mut outcome = ExecOutcome::default();
        let total = statements.len();
        let mut timed_out_any = false;
        let mut stopped_by_user = false;
        let mut ignore_rest = false;
        // 「停止并提交」要保住失败语句之前的改动。PostgreSQL 在语句出错后
        // 会中止整个事务，COMMIT 实际变成 ROLLBACK；只有逐条 SAVEPOINT
        // 才能回退到失败前。其它策略不需要这层包装。
        let savepoints = self.options.error_handling == ErrorHandling::StopCommit
            && self.options.commit_type != CommitType::Autocommit
            && self.connection.supports_savepoints();

        'statements: for (index, sql) in statements.iter().enumerate() {
            if cancel() {
                outcome.cancelled = true;
                break;
            }
            let savepoint = if savepoints {
                let name = format!("tessera_sp_{index}");
                let _ = self
                    .connection
                    .query_with(&format!("SAVEPOINT {name}"), QueryOptions { max_rows: 1 });
                Some(name)
            } else {
                None
            };

            // 重试同一条语句时要重新计时，所以超时看门狗放在重试循环里。
            loop {
                // 语句超时：到点后在另一个线程里调用驱动的取消句柄。没有原生
                // 取消能力的驱动（ClickHouse / Redis / MongoDB）拿不到句柄，
                // 这里就不计时，避免「报超时但语句还在跑」的假象。
                let timed_out = Arc::new(AtomicBool::new(false));
                let finished = Arc::new(AtomicBool::new(false));
                if let Some(timeout) = self.options.statement_timeout {
                    if let Some(handle) = self.connection.cancel_handle() {
                        let flag = Arc::clone(&timed_out);
                        let done = Arc::clone(&finished);
                        std::thread::spawn(move || {
                            std::thread::sleep(timeout);
                            if done.load(Ordering::Relaxed) {
                                return;
                            }
                            flag.store(true, Ordering::Relaxed);
                            let _ = handle.cancel();
                        });
                    }
                }

                let result = self
                    .connection
                    .query_with(sql, QueryOptions { max_rows: self.options.max_rows });
                finished.store(true, Ordering::Relaxed);

                match result {
                    Ok(result) => {
                        outcome.executed += 1;
                        if !result.is_result_set() {
                            outcome.affected += result.affected_rows.unwrap_or(0);
                        }
                        if let Some(name) = &savepoint {
                            let _ = self.connection.query_with(
                                &format!("RELEASE SAVEPOINT {name}"),
                                QueryOptions { max_rows: 1 },
                            );
                        }
                        on_result(Executed { index, result });

                        // 分批提交：每 N 条提交一次。
                        if let CommitType::EveryLines(n) = self.options.commit_type {
                            if n > 0 && (index + 1) % n == 0 {
                                let _ = self.connection.commit();
                            }
                        }
                        break;
                    }
                    Err(err) => {
                        // 先退回到本条语句之前的保存点，让事务恢复可用；
                        // 否则 PostgreSQL 后续的 COMMIT 只会回滚。
                        if let Some(name) = &savepoint {
                            let _ = self.connection.query_with(
                                &format!("ROLLBACK TO SAVEPOINT {name}"),
                                QueryOptions { max_rows: 1 },
                            );
                            let _ = self.connection.query_with(
                                &format!("RELEASE SAVEPOINT {name}"),
                                QueryOptions { max_rows: 1 },
                            );
                        }
                        let hit = timed_out.load(Ordering::Relaxed);
                        let message = if hit {
                            let seconds = self
                                .options
                                .statement_timeout
                                .map(|timeout| timeout.as_secs())
                                .unwrap_or(0);
                            format!("语句超时（超过 {seconds} 秒）")
                        } else {
                            err.to_string()
                        };
                        outcome.failures.push(Failure {
                            index,
                            message: message.clone(),
                        });
                        if hit {
                            // 超时一律停止，并按回滚处理——继续跑剩余语句只会让
                            // 用户更难判断哪些改动已经生效。
                            timed_out_any = true;
                            break 'statements;
                        }
                        if ignore_rest {
                            break;
                        }
                        match self.options.error_handling {
                            ErrorHandling::Ignore => break,
                            ErrorHandling::Ask => {
                                let Some(ask) = self.ask.as_mut() else {
                                    // 没有可询问的前端（运行 SQL 文件 / 计划任务）：
                                    // 按「停止并回滚」处理。
                                    stopped_by_user = true;
                                    break 'statements;
                                };
                                match ask(index, &message, index + 1 < total) {
                                    ErrorChoice::Stop => {
                                        stopped_by_user = true;
                                        break 'statements;
                                    }
                                    ErrorChoice::Retry => continue,
                                    ErrorChoice::Skip => break,
                                    ErrorChoice::IgnoreAll => {
                                        ignore_rest = true;
                                        break;
                                    }
                                }
                            }
                            _ => break 'statements,
                        }
                    }
                }
            }
        }

        // 收尾：按错误策略决定提交还是回滚；超时按「停止并回滚」处理。
        let has_error = !outcome.failures.is_empty();
        let error_handling = if timed_out_any || stopped_by_user {
            ErrorHandling::StopRollback
        } else if self.options.error_handling == ErrorHandling::Ask {
            // 用户选择「跳过 / 全部忽略」：事务留给用户处理，不自动提交或回滚。
            ErrorHandling::Ignore
        } else {
            self.options.error_handling
        };
        match self.options.commit_type {
            CommitType::Autocommit => {}
            CommitType::NoCommit => {}
            CommitType::EveryLines(_) => {
                // 剩余未提交的部分：无错误则提交，有错误按策略处理。
                if !has_error {
                    if self.connection.commit().is_ok() {
                        outcome.committed = true;
                    }
                } else {
                    match error_handling {
                        ErrorHandling::StopCommit => {
                            if self.connection.commit().is_ok() {
                                outcome.committed = true;
                            }
                        }
                        ErrorHandling::StopRollback => {
                            if self.connection.rollback().is_ok() {
                                outcome.rolled_back = true;
                            }
                        }
                        ErrorHandling::Ignore => {}
                        ErrorHandling::Ask => {}
                    }
                }
            }
        }

        // 出错且策略要求回滚时，即便不是分批模式也要回滚。
        // 自动提交模式下不碰事务：那里即使有事务也是用户显式 Begin 出来的，
        // 不能因为一条语句失败就悄悄回滚掉。
        if has_error
            && self.options.commit_type != CommitType::Autocommit
            && error_handling == ErrorHandling::StopRollback
            && !outcome.rolled_back
            && self.connection.rollback().is_ok() {
                outcome.rolled_back = true;
            }

        // 手动提交模式下出错，策略是「停止并提交」：把已经成功的部分提交掉。
        // 没出错时不提交——事务留给用户在工具栏上决定，这正是 NoCommit 的含义。
        if has_error
            && self.options.commit_type == CommitType::NoCommit
            && error_handling == ErrorHandling::StopCommit
            && self.connection.commit().is_ok()
        {
            outcome.committed = true;
        }

        outcome.elapsed_ms = started.elapsed().as_millis();
        outcome.timed_out = timed_out_any;
        let _ = total;
        outcome
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::Column;
    use crate::error::Result;

    /// 记录调用序列的假连接。
    struct FakeConnection {
        fail_at: Option<usize>,
        calls: Vec<String>,
        committed: usize,
        rolled_back: usize,
        /// 模拟可以被取消的长语句：第一条语句睡眠一段时间，取消标志置位后返回错误。
        slow_cancel: Option<Arc<AtomicBool>>,
    }

    impl FakeConnection {
        fn new(fail_at: Option<usize>) -> Self {
            Self {
                fail_at,
                calls: Vec::new(),
                committed: 0,
                rolled_back: 0,
                slow_cancel: None,
            }
        }

        fn slow(cancel: Arc<AtomicBool>) -> Self {
            Self {
                slow_cancel: Some(cancel),
                ..Self::new(None)
            }
        }
    }

    struct FakeCancelHandle {
        flag: Arc<AtomicBool>,
    }

    impl crate::driver::CancelHandle for FakeCancelHandle {
        fn cancel(&self) -> Result<bool> {
            self.flag.store(true, Ordering::Relaxed);
            Ok(true)
        }
    }

    impl Connection for FakeConnection {
        fn query_with(&mut self, sql: &str, _options: QueryOptions) -> Result<QueryResult> {
            let index = self.calls.len();
            self.calls.push(sql.to_string());
            if let Some(flag) = self.slow_cancel.clone() {
                if index == 0 {
                    std::thread::sleep(Duration::from_millis(300));
                    if flag.load(Ordering::Relaxed) {
                        return Err(crate::error::TesseraError::Driver(String::from(
                            "canceling statement due to user request",
                        )));
                    }
                }
            }
            if self.fail_at == Some(index) {
                return Err(crate::error::TesseraError::Driver(String::from("boom")));
            }
            Ok(QueryResult {
                columns: Vec::<Column>::new(),
                rows: Vec::new(),
                affected_rows: Some(1),
                truncated: false,
                elapsed_ms: 0,
            })
        }

        fn schema_in(&mut self, _namespace: Option<&str>) -> Result<Vec<crate::driver::TableInfo>> {
            Ok(Vec::new())
        }

        fn columns_in(
            &mut self,
            _namespace: Option<&str>,
            _table: &str,
        ) -> Result<Vec<crate::driver::ColumnInfo>> {
            Ok(Vec::new())
        }

        fn begin(&mut self) -> Result<()> {
            Ok(())
        }

        fn commit(&mut self) -> Result<()> {
            self.committed += 1;
            Ok(())
        }

        fn rollback(&mut self) -> Result<()> {
            self.rolled_back += 1;
            Ok(())
        }

        fn ping(&mut self) -> Result<()> {
            Ok(())
        }

        fn close(&mut self) {}

        fn cancel_handle(&self) -> Option<Box<dyn crate::driver::CancelHandle>> {
            self.slow_cancel.as_ref().map(|flag| {
                Box::new(FakeCancelHandle {
                    flag: Arc::clone(flag),
                }) as Box<dyn crate::driver::CancelHandle>
            })
        }
    }

    fn statements(count: usize) -> Vec<String> {
        (0..count).map(|i| format!("SELECT {i}")).collect()
    }


    #[test]
    fn statement_timeout_interrupts_and_stops() {
        let flag = Arc::new(AtomicBool::new(false));
        let mut connection = FakeConnection::slow(Arc::clone(&flag));
        let options = ExecOptions {
            error_handling: ErrorHandling::Ignore,
            commit_type: CommitType::EveryLines(10),
            max_rows: 1,
            statement_timeout: Some(Duration::from_millis(50)),
        };
        let outcome = ScriptProcessor::new(&mut connection, options)
            .run(&statements(3), |_| {}, || false);

        assert!(outcome.timed_out, "应标记为超时");
        assert_eq!(outcome.executed, 0, "超时的语句不算执行成功");
        assert_eq!(outcome.failures.len(), 1);
        assert!(
            outcome.failures[0].message.contains("语句超时"),
            "失败原因应写明超时：{}",
            outcome.failures[0].message
        );
        assert_eq!(connection.calls.len(), 1, "超时后不再执行后续语句");
        assert!(outcome.rolled_back, "超时按回滚处理");
    }

    #[test]
    fn stop_rollback_halts_and_rolls_back() {
        let mut connection = FakeConnection::new(Some(1));
        let options = ExecOptions {
            error_handling: ErrorHandling::StopRollback,
            commit_type: CommitType::EveryLines(10),
            max_rows: 1,
            statement_timeout: None,
        };
        let outcome = ScriptProcessor::new(&mut connection, options)
            .run(&statements(3), |_| {}, || false);

        assert_eq!(outcome.executed, 1, "第二条失败后应停止");
        assert_eq!(outcome.failures.len(), 1);
        assert!(outcome.rolled_back, "StopRollback 应回滚");
        assert_eq!(connection.calls.len(), 2, "第三条不应执行");
    }

    #[test]
    fn stop_commit_halts_but_commits() {
        let mut connection = FakeConnection::new(Some(1));
        let options = ExecOptions {
            error_handling: ErrorHandling::StopCommit,
            commit_type: CommitType::EveryLines(10),
            max_rows: 1,
            statement_timeout: None,
        };
        let outcome = ScriptProcessor::new(&mut connection, options)
            .run(&statements(3), |_| {}, || false);

        assert_eq!(outcome.executed, 1);
        assert!(outcome.committed, "StopCommit 应提交");
        assert!(!outcome.rolled_back);
    }

    #[test]
    fn ignore_continues_through_errors() {
        let mut connection = FakeConnection::new(Some(1));
        let options = ExecOptions {
            error_handling: ErrorHandling::Ignore,
            commit_type: CommitType::Autocommit,
            max_rows: 1,
            statement_timeout: None,
        };
        let outcome = ScriptProcessor::new(&mut connection, options)
            .run(&statements(3), |_| {}, || false);

        assert_eq!(outcome.executed, 2, "忽略错误后继续执行剩余语句");
        assert_eq!(outcome.failures.len(), 1);
        assert_eq!(connection.calls.len(), 3);
    }

    #[test]
    fn every_lines_commits_in_batches() {
        let mut connection = FakeConnection::new(None);
        let options = ExecOptions {
            error_handling: ErrorHandling::StopRollback,
            commit_type: CommitType::EveryLines(2),
            max_rows: 1,
            statement_timeout: None,
        };
        let outcome = ScriptProcessor::new(&mut connection, options)
            .run(&statements(5), |_| {}, || false);

        assert_eq!(outcome.executed, 5);
        // 2 条提交一次 → 第 2、4 条后各一次，收尾一次 = 3 次。
        assert_eq!(connection.committed, 3, "分批提交次数不对");
        assert!(outcome.committed);
    }

    #[test]
    fn cancel_stops_before_next_statement() {
        let mut connection = FakeConnection::new(None);
        let outcome = ScriptProcessor::new(&mut connection, ExecOptions::default())
            .run(&statements(5), |_| {}, || true);

        assert!(outcome.cancelled);
        assert_eq!(outcome.executed, 0);
        assert_eq!(connection.calls.len(), 0);
    }

    #[test]
    fn results_are_streamed_in_order() {
        let mut connection = FakeConnection::new(None);
        let mut seen = Vec::new();
        ScriptProcessor::new(&mut connection, ExecOptions::default())
            .run(&statements(3), |executed| seen.push(executed.index), || false);

        assert_eq!(seen, vec![0, 1, 2]);
    }

    #[test]
    fn no_commit_never_commits() {
        let mut connection = FakeConnection::new(None);
        let options = ExecOptions {
            error_handling: ErrorHandling::StopRollback,
            commit_type: CommitType::NoCommit,
            max_rows: 1,
            statement_timeout: None,
        };
        let outcome = ScriptProcessor::new(&mut connection, options)
            .run(&statements(3), |_| {}, || false);

        assert_eq!(connection.committed, 0);
        assert!(!outcome.committed);
    }

    #[test]
    fn no_commit_rolls_back_everything_on_error() {
        // 手动提交模式下第二条失败：整批都在同一个事务里，应整体回滚。
        let mut connection = FakeConnection::new(Some(1));
        let options = ExecOptions {
            error_handling: ErrorHandling::StopRollback,
            commit_type: CommitType::NoCommit,
            max_rows: 1,
            statement_timeout: None,
        };
        let outcome = ScriptProcessor::new(&mut connection, options)
            .run(&statements(3), |_| {}, || false);

        assert_eq!(outcome.executed, 1);
        assert!(outcome.rolled_back, "StopRollback 应回滚已成功的部分");
        assert_eq!(connection.committed, 0);
    }

    #[test]
    fn no_commit_commits_successful_part_on_stop_commit() {
        let mut connection = FakeConnection::new(Some(1));
        let options = ExecOptions {
            error_handling: ErrorHandling::StopCommit,
            commit_type: CommitType::NoCommit,
            max_rows: 1,
            statement_timeout: None,
        };
        let outcome = ScriptProcessor::new(&mut connection, options)
            .run(&statements(3), |_| {}, || false);

        assert_eq!(outcome.executed, 1);
        assert!(outcome.committed, "StopCommit 应提交出错前已成功的语句");
        assert!(!outcome.rolled_back);
    }

    #[test]
    fn autocommit_never_commits_or_rolls_back_on_error() {
        // 自动提交模式下每条语句执行完就已生效，「出错处理」不应该再动事务。
        let mut connection = FakeConnection::new(Some(1));
        let options = ExecOptions {
            error_handling: ErrorHandling::StopCommit,
            commit_type: CommitType::Autocommit,
            max_rows: 1,
            statement_timeout: None,
        };
        let outcome = ScriptProcessor::new(&mut connection, options)
            .run(&statements(3), |_| {}, || false);

        assert_eq!(connection.committed, 0);
        assert_eq!(connection.rolled_back, 0);
        assert!(!outcome.committed);
    }
}