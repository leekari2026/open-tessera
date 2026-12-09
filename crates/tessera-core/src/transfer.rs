//! 库到库数据传输。
//!
//! 做法是「转储成 SQL 再执行」：复用 [`crate::dump`] 生成脚本，
//! 用 [`crate::script`] 在目标库逐条跑。这样跨驱动也能工作
//! （MySQL → SQLite 之类），代价是数据类型按目标方言重新解释。
//!
//! 为什么不做行级流式搬运：那要处理「源列 → 目标列」的类型映射、
//! 批量大小、失败重试，是一整套独立的传输引擎。转储 + 执行已经能覆盖
//! 绝大多数场景，而且生成的脚本用户可以检查、可以改。

use std::sync::atomic::{AtomicBool, Ordering};

use crate::driver::Connection;
use crate::dump::{dump_sql, DumpOptions};
use crate::script::{run_script, ScriptOptions, ScriptProgress};

/// 一次传输的配置。
#[derive(Debug, Clone)]
pub struct TransferOptions {
    /// 源库/模式。
    pub source_namespace: Option<String>,
    /// 目标库/模式。
    pub target_namespace: Option<String>,
    /// 要传的表；空表示全部。
    pub tables: Vec<String>,
    /// 目标表已存在时先删。
    pub drop_target: bool,
    /// 传输完成后是否提交（脚本执行本身按 `ScriptOptions` 控制）。
    pub commit: bool,
    /// 传输前清空目标表（与 `drop_target` 二选一；目标表结构保留）。
    pub clear_target: bool,
    /// 出错后继续执行（跳过失败语句）。
    pub ignore_errors: bool,
    /// 重复键策略：`error` / `ignore`。
    pub insert_strategy: String,
}

impl Default for TransferOptions {
    fn default() -> Self {
        Self {
            source_namespace: None,
            target_namespace: None,
            tables: Vec::new(),
            drop_target: true,
            commit: true,
            clear_target: false,
            ignore_errors: false,
            insert_strategy: String::from("error"),
        }
    }
}

/// 传输进度。
#[derive(Debug, Clone, Default)]
pub struct TransferProgress {
    /// 已生成的脚本字节数（转储阶段）。
    pub dumped_bytes: usize,
    /// 已执行的语句数。
    pub statements_done: usize,
    /// 已影响的行数。
    pub rows_done: u64,
    /// 失败的语句数。
    pub failed: usize,
    /// 当前在做什么（给 UI 显示）。
    pub stage: TransferStage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TransferStage {
    /// 正在读源库生成脚本。
    #[default]
    Dumping,
    /// 正在目标库执行。
    Executing,
    /// 完成。
    Done,
}

impl TransferStage {
    pub fn label(self) -> &'static str {
        match self {
            Self::Dumping => "读取源库",
            Self::Executing => "写入目标库",
            Self::Done => "完成",
        }
    }
}

/// 传输结果。
#[derive(Debug, Clone, Default)]
pub struct TransferStats {
    /// 生成并执行的脚本字节数。
    pub script_bytes: usize,
    pub statements: usize,
    pub affected: u64,
    pub failed: usize,
    pub elapsed_ms: u128,
}

/// 把源库的表结构与数据传到目标库。
///
/// `cancel` 为真时在两个阶段之间停下；脚本执行内部的取消由 `ScriptOptions`
/// 的取消标志处理。
pub fn transfer(
    source: &mut dyn Connection,
    source_driver: &dyn crate::driver::Driver,
    target: &mut dyn Connection,
    target_driver: &dyn crate::driver::Driver,
    options: &TransferOptions,
    cancel: &AtomicBool,
    mut progress: impl FnMut(&TransferProgress),
) -> Result<TransferStats, String> {
    let started = std::time::Instant::now();
    let mut report = TransferProgress::default();

    // 阶段一：转储。
    let dump_options = DumpOptions {
        namespace: options.source_namespace.clone(),
        tables: options.tables.clone(),
        include_structure: true,
        include_data: true,
        add_drop: options.drop_target,
        // 完整插入：跨驱动时列名对上才不会错位。
        complete_inserts: true,
        extended_inserts: true,
        rows_per_insert: 100,
        // 在生成 SQL 时处理重复键策略，不能事后替换字符串：
        // 数据值里出现 `INSERT INTO` 也会被改掉。
        ignore_duplicates: options.insert_strategy == "ignore",
        ..DumpOptions::default()
    };

    let (script, dump_stats) =
        dump_sql(source, source_driver, &dump_options, |_| {}).map_err(|e| e.to_string())?;

    if !dump_stats.truncated_tables.is_empty() {
        // 转储单表最多 100 万行；静默只传一半会让目标库看起来「成功」，
        // 但数据是残缺的。
        return Err(format!(
            "这些表超过单表转储上限（100 万行），未能完整传输：{}",
            dump_stats.truncated_tables.join("、")
        ));
    }

    if options.insert_strategy == "ignore" && target_driver.name() == "clickhouse" {
        return Err(String::from("ClickHouse 不支持忽略重复键"));
    }

    if options.clear_target && !options.drop_target {
        // 空列表表示「全部表」：从源库目录补全，不能什么都不清。
        let tables = if options.tables.is_empty() {
            source
                .schema_in(options.source_namespace.as_deref())
                .map_err(|e| e.to_string())?
                .into_iter()
                .filter(|table| table.kind == crate::driver::TableKind::Table)
                .map(|table| table.name)
                .collect::<Vec<_>>()
        } else {
            options.tables.clone()
        };
        for table in tables {
            let sql = format!(
                "DELETE FROM {}",
                target_driver.qualified(options.target_namespace.as_deref(), &table)
            );
            target
                .query(&sql)
                .map_err(|e| format!("清空目标表 {table} 失败：{e}"))?;
        }
    }
    report.dumped_bytes = script.len();
    progress(&report);

    if cancel.load(Ordering::Relaxed) {
        return Err(String::from("已取消"));
    }

    // 阶段二：在目标库执行。
    report.stage = TransferStage::Executing;
    progress(&report);

    // `run_script` 从文件读（它要按字节报进度、支持 200 MB 脚本），
    // 所以把生成的脚本先落到临时文件。
    let temp = write_temp_script(&script)?;
    let mut script_options =
        ScriptOptions::new(temp.to_string_lossy().into_owned())
            .for_driver(target_driver.name());
    script_options.namespace = options.target_namespace.clone();
    if options.ignore_errors {
        script_options.continue_on_error = true;
        script_options.commit_on_error = true;
    }

    // 转储脚本自带事务包装（SQLite 的 BEGIN TRANSACTION/COMMIT 等），
    // 这里不能再开一层事务，否则会 `cannot start a transaction within a
    // transaction`。脚本没提交的（中途取消/失败）由下面回滚。

    let outcome = run_script(
        target,
        &script_options,
        cancel,
        |p: &ScriptProgress| {
            report.statements_done = p.statements_done;
            report.rows_done = p.bytes_done;
            report.failed = p.failed;
            progress(&report);
        },
        |_failure| {},
    );
    // 临时文件用完就删，不管成功失败。
    let _ = std::fs::remove_file(&temp);

    let stats = match outcome {
        Ok(stats) => stats,
        Err(err) => {
            if target.in_transaction() {
                let _ = target.rollback();
            }
            return Err(err.to_string());
        }
    };

    // `run_script` 在取消时返回 Ok（统计已完成的部分）：不能把它当成
    // 成功上报，否则界面显示「完成」而目标库只有半份数据。
    if cancel.load(Ordering::Relaxed) {
        if target.in_transaction() {
            let _ = target.rollback();
        }
        return Err(String::from("已取消"));
    }

    // 脚本没带事务包装的驱动（MySQL/PG/ClickHouse）在服务端 autocommit 下
    // 已经落盘；只有还处在事务里时才需要提交。
    if options.commit && target.in_transaction() {
        target.commit().map_err(|e| e.to_string())?;
    }

    report.stage = TransferStage::Done;
    progress(&report);

    Ok(TransferStats {
        script_bytes: script.len(),
        statements: stats.statements,
        affected: stats.affected,
        failed: stats.failed,
        elapsed_ms: started.elapsed().as_millis(),
    })
}

/// 把脚本写进临时文件，返回路径。
///
/// 文件名带进程 id 与时间戳，避免多个传输同时进行时互相覆盖。
fn write_temp_script(script: &str) -> Result<std::path::PathBuf, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let path = std::env::temp_dir().join(format!(
        "tessera-transfer-{}-{stamp}.sql",
        std::process::id()
    ));
    std::fs::write(&path, script).map_err(|e| format!("写临时脚本失败: {e}"))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_labels() {
        assert_eq!(TransferStage::Dumping.label(), "读取源库");
        assert_eq!(TransferStage::Executing.label(), "写入目标库");
        assert_eq!(TransferStage::Done.label(), "完成");
    }

    #[test]
    fn default_options_drop_target() {
        let options = TransferOptions::default();
        assert!(options.drop_target);
        assert!(options.commit);
        assert!(options.tables.is_empty());
    }
}
