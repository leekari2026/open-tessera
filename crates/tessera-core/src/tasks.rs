//! 计划任务：定时执行备份或 SQL。
//!
//! 与「自动运行」（Navicat 的 `Schedule`）对应。这里只做**本地调度**：
//! 应用运行时按计划触发，不做系统级服务。应用没开就不会跑——
//! 这与 Navicat 的行为一致，也避免装一个常驻服务。
//!
//! 调度精度到分钟。用 cron 表达式的简化子集：`分 时 日 月 周`，
//! 每项支持 `*`、数字、`*/N`、逗号列表、`a-b` 范围。

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// 任务类型。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
// 变体本身已按 kind 标签区分；字段名要与前端一致（`logResult`），
// 同时兼容旧版存盘文件里的 `log_result`。
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum TaskAction {
    /// 把整个库导出成 SQL 文件。
    Backup {
        /// 目标目录。
        directory: String,
        /// 文件名前缀；实际文件名会带时间戳。
        prefix: String,
    },
    /// 执行一段 SQL。
    Query {
        sql: String,
        /// 是否把结果写进日志。
        #[serde(alias = "log_result")]
        log_result: bool,
    },
    /// 按统一的 TransferSpec 导出文件（多表 → 目录 / 单文件）。
    Transfer {
        spec: crate::transfer_spec::TransferSpec,
    },
}

/// 一个计划任务。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledTask {
    pub id: String,
    pub name: String,
    /// 关联的连接。
    pub conn_id: String,
    /// 库 / 模式。
    pub namespace: Option<String>,
    /// cron 表达式：`分 时 日 月 周`。
    pub schedule: String,
    pub action: TaskAction,
    #[serde(default)]
    pub enabled: bool,
    /// 上次执行时间（Unix 毫秒）。
    #[serde(default)]
    pub last_run: Option<i64>,
    /// 上次执行结果。
    #[serde(default)]
    pub last_result: Option<String>,
    /// 最近 20 次运行记录（旧的在前，超出丢弃）。
    #[serde(default)]
    pub runs: Vec<TaskRun>,
}

/// 一次任务运行。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskRun {
    /// 开始时间（Unix 毫秒）。
    pub at: i64,
    pub duration_ms: u64,
    pub ok: bool,
    /// 输出摘要（成功详情或错误信息）。
    pub output: String,
}

impl ScheduledTask {
    pub fn new(
        name: impl Into<String>,
        conn_id: impl Into<String>,
        schedule: impl Into<String>,
        action: TaskAction,
    ) -> Self {
        Self {
            id: crate::profile::new_id(),
            name: name.into(),
            conn_id: conn_id.into(),
            namespace: None,
            schedule: schedule.into(),
            action,
            enabled: true,
            last_run: None,
            last_result: None,
            runs: Vec::new(),
        }
    }
}

/// 计划任务的存储。
pub struct TaskStore {
    path: PathBuf,
    tasks: Vec<ScheduledTask>,
}

impl TaskStore {
    pub fn default_path() -> PathBuf {
        if let Ok(dir) = std::env::var("TESSERA_DATA_DIR") {
            if !dir.trim().is_empty() {
                return PathBuf::from(dir).join("tasks.json");
            }
        }
        dirs::data_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("tessera")
            .join("tasks.json")
    }

    pub fn load() -> Self {
        Self::load_from(Self::default_path())
    }

    pub fn load_from(path: PathBuf) -> Self {
        let tasks: Vec<ScheduledTask> = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        Self { path, tasks }
    }

    pub fn list(&self) -> &[ScheduledTask] {
        &self.tasks
    }

    pub fn save(&mut self, task: ScheduledTask) -> crate::error::Result<ScheduledTask> {
        match self.tasks.iter_mut().find(|item| item.id == task.id) {
            Some(existing) => *existing = task.clone(),
            None => self.tasks.push(task.clone()),
        }
        self.persist()?;
        Ok(task)
    }

    pub fn delete(&mut self, id: &str) -> crate::error::Result<bool> {
        let before = self.tasks.len();
        self.tasks.retain(|task| task.id != id);
        if self.tasks.len() == before {
            return Ok(false);
        }
        self.persist()?;
        Ok(true)
    }

    /// 记录一次执行结果。
    pub fn record_run(
        &mut self,
        id: &str,
        at: i64,
        duration_ms: u64,
        ok: bool,
        result: &str,
    ) -> crate::error::Result<()> {
        if let Some(task) = self.tasks.iter_mut().find(|item| item.id == id) {
            task.last_run = Some(at);
            task.last_result = Some(result.to_string());
            task.runs.push(TaskRun {
                at,
                duration_ms,
                ok,
                output: result.to_string(),
            });
            if task.runs.len() > 20 {
                let excess = task.runs.len() - 20;
                task.runs.drain(0..excess);
            }
            self.persist()?;
        }
        Ok(())
    }

    fn persist(&self) -> crate::error::Result<()> {
        let text = serde_json::to_string_pretty(&self.tasks)?;
        crate::persist::write_atomic(&self.path, &text)
    }
}

/// 一个已解析的 cron 字段。
#[derive(Debug, Clone, PartialEq, Eq)]
struct Field {
    values: Vec<u32>,
    /// 字段写成 `*`。cron 的「日 / 周」都受限时才用 OR 组合。
    wildcard: bool,
}

impl Field {
    /// 解析一个字段。`min` / `max` 是该位置允许的范围。
    fn parse(text: &str, min: u32, max: u32) -> Option<Self> {
        let mut values = Vec::new();
        let mut wildcard = false;
        for part in text.split(',') {
            let part = part.trim();
            if part.is_empty() {
                return None;
            }
            if part == "*" {
                wildcard = true;
                values.extend(min..=max);
                continue;
            }
            // `*/N`
            if let Some(step) = part.strip_prefix("*/") {
                let step: u32 = step.parse().ok()?;
                if step == 0 {
                    return None;
                }
                let mut at = min;
                while at <= max {
                    values.push(at);
                    // 极端步长（u32::MAX）不能让加法调试溢出。
                    match at.checked_add(step) {
                        Some(next) => at = next,
                        None => break,
                    }
                }
                continue;
            }
            // `a-b`
            if let Some((from, to)) = part.split_once('-') {
                let from: u32 = from.parse().ok()?;
                let to: u32 = to.parse().ok()?;
                if from < min || to > max || from > to {
                    return None;
                }
                values.extend(from..=to);
                continue;
            }
            // 单个数字
            let value: u32 = part.parse().ok()?;
            if value < min || value > max {
                return None;
            }
            values.push(value);
        }
        values.sort_unstable();
        values.dedup();
        if values.is_empty() {
            None
        } else {
            Some(Self { values, wildcard })
        }
    }

    fn matches(&self, value: u32) -> bool {
        self.values.contains(&value)
    }

    /// 周日既可以写 0 也可以写 7（与 Vixie cron 一致）。
    fn normalize_weekday(&mut self) {
        self.values = self
            .values
            .iter()
            .map(|value| if *value == 7 { 0 } else { *value })
            .collect();
        self.values.sort_unstable();
        self.values.dedup();
    }
}

/// 解析后的 cron 表达式。
#[derive(Debug, Clone)]
pub struct CronSchedule {
    minute: Field,
    hour: Field,
    day: Field,
    month: Field,
    weekday: Field,
}

impl CronSchedule {
    /// 解析 `分 时 日 月 周`。
    ///
    /// 周用 0-6（0 = 周日），与 Unix cron 一致。
    pub fn parse(expression: &str) -> Option<Self> {
        let parts: Vec<&str> = expression.split_whitespace().collect();
        if parts.len() != 5 {
            return None;
        }
        Some(Self {
            minute: Field::parse(parts[0], 0, 59)?,
            hour: Field::parse(parts[1], 0, 23)?,
            day: Field::parse(parts[2], 1, 31)?,
            month: Field::parse(parts[3], 1, 12)?,
            weekday: {
                let mut weekday = Field::parse(parts[4], 0, 7)?;
                weekday.normalize_weekday();
                weekday
            },
        })
    }

    /// 这个时间点是否该触发。
    ///
    /// 时间分量用本地时间：用户写 `0 9 * * *` 想的是「早上 9 点」，
    /// 不是 UTC 9 点。
    pub fn matches(&self, at: &DateTimeParts) -> bool {
        // 标准 cron：日与周都受限时是 OR（「13 号或周五」），
        // 只有其中一个受限时才是普通的 AND。
        let date_ok = match (self.day.wildcard, self.weekday.wildcard) {
            (false, false) => self.day.matches(at.day) || self.weekday.matches(at.weekday),
            _ => self.day.matches(at.day) && self.weekday.matches(at.weekday),
        };
        self.minute.matches(at.minute)
            && self.hour.matches(at.hour)
            && self.month.matches(at.month)
            && date_ok
    }
}

/// 拆开的时间分量，避免为了几个数字引入 chrono。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DateTimeParts {
    pub minute: u32,
    pub hour: u32,
    pub day: u32,
    pub month: u32,
    pub year: i64,
    /// 0 = 周日。
    pub weekday: u32,
}

impl DateTimeParts {
    /// 从 Unix 毫秒拆出时间分量（按 UTC）。
    ///
    /// 需要本地时间时用 [`from_local_millis`](Self::from_local_millis)。
    /// 差几个小时比 panic 好。
    pub fn from_millis(millis: i64) -> Self {
        let seconds = millis.div_euclid(1000);
        let days = seconds.div_euclid(86_400);
        let mut rest = seconds.rem_euclid(86_400);
        let hour = (rest / 3600) as u32;
        rest %= 3600;
        let minute = (rest / 60) as u32;

        // 1970-01-01 是周四（weekday = 4，0 = 周日）。
        let weekday = ((days + 4).rem_euclid(7)) as u32;

        // 从 1970 起算年月日。用朴素的逐月累加，几百年内都够快。
        let (year, month, day) = civil_from_days(days);

        Self {
            minute,
            hour,
            day,
            month,
            year,
            weekday,
        }
    }

    /// 从 Unix 毫秒拆出**本地**时间分量。
    ///
    /// cron 表达式里的「9 点」是用户所在时区的 9 点，不是 UTC。
    /// 时区偏移由平台自己算：Windows 查时区信息，Unix 用 `localtime_r` 的等价物。
    pub fn from_local_millis(millis: i64) -> Self {
        Self::from_millis(millis + local_offset_seconds() * 1000)
    }
}

/// 本地时区相对 UTC 的偏移（秒）。
///
/// Windows 用系统时区 API（`date` 在原生 Windows 上是 cmd 内建命令，
/// 不是可执行文件，`Command::new("date")` 必然失败，整台机器的定时任务
/// 都会按 UTC 跑）。Unix 用 `date +%z`。拿不到时返回 0。
#[cfg(windows)]
fn local_offset_seconds() -> i64 {
    use windows_sys::Win32::System::Time::{
        GetTimeZoneInformation, TIME_ZONE_ID_INVALID, TIME_ZONE_INFORMATION,
    };
    // windows-sys 只生成了 INVALID；这两个是 Win32 的稳定枚举值。
    const TIME_ZONE_ID_DAYLIGHT: u32 = 2;
    // SAFETY: TIME_ZONE_INFORMATION 是 POD；API 只写这个结构。
    let mut info: TIME_ZONE_INFORMATION = unsafe { std::mem::zeroed() };
    let id = unsafe { GetTimeZoneInformation(&mut info) };
    if id == TIME_ZONE_ID_INVALID {
        return 0;
    }
    let bias = info.Bias
        + if id == TIME_ZONE_ID_DAYLIGHT {
            info.DaylightBias
        } else {
            info.StandardBias
        };
    // Windows 的 Bias 是「UTC - 本地」的分钟数，方向与 Unix 相反。
    -(bias as i64) * 60
}

#[cfg(not(windows))]
fn local_offset_seconds() -> i64 {
    let output = std::process::Command::new("date").arg("+%z").output();
    let Ok(output) = output else { return 0 };
    let text = String::from_utf8_lossy(&output.stdout);
    parse_offset(&text)
}

/// 解析 `+0800` / `-0530` 形式的时区偏移，返回秒。
///
/// Windows 走系统 API，不走这段；保留给 Unix 与测试用。
#[cfg_attr(windows, allow(dead_code))]
fn parse_offset(text: &str) -> i64 {
    let text = text.trim();
    let bytes = text.as_bytes();
    if bytes.len() != 5 {
        return 0;
    }
    let sign = match bytes[0] {
        b'+' => 1,
        b'-' => -1,
        _ => return 0,
    };
    // 直接在字节上解析，不切 `str`：长度是 5 不代表前 3 字节是合法字符边界
    // （`+aÄb` 这种也能凑够 5 字节），切下去会 panic。
    let digit = |index: usize| -> Option<i64> {
        let byte = *bytes.get(index)?;
        if byte.is_ascii_digit() {
            Some((byte - b'0') as i64)
        } else {
            None
        }
    };
    let hours = match (digit(1), digit(2)) {
        (Some(high), Some(low)) => high * 10 + low,
        _ => return 0,
    };
    let minutes = match (digit(3), digit(4)) {
        (Some(high), Some(low)) => high * 10 + low,
        _ => return 0,
    };
    sign * (hours * 3600 + minutes * 60)
}

/// 从 1970-01-01 起的天数还原成（年，月，日）。
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let mut remaining = days;
    let mut year = 1970i64;
    loop {
        let length = if is_leap(year) { 366 } else { 365 };
        if remaining < length {
            break;
        }
        remaining -= length;
        year += 1;
    }
    let lengths = month_lengths(year);
    let mut month = 0usize;
    while month < 12 && remaining >= lengths[month] as i64 {
        remaining -= lengths[month] as i64;
        month += 1;
    }
    (year, (month + 1) as u32, (remaining + 1) as u32)
}

fn is_leap(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn month_lengths(year: i64) -> [u32; 12] {
    let feb = if is_leap(year) { 29 } else { 28 };
    [31, feb, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(minute: u32, hour: u32, day: u32, month: u32, weekday: u32) -> DateTimeParts {
        DateTimeParts {
            minute,
            hour,
            day,
            month,
            year: 2026,
            weekday,
        }
    }

    #[test]
    fn parses_every_minute() {
        let cron = CronSchedule::parse("* * * * *").unwrap();
        assert!(cron.matches(&at(0, 0, 1, 1, 0)));
        assert!(cron.matches(&at(59, 23, 31, 12, 6)));
    }

    #[test]
    fn parses_fixed_time() {
        let cron = CronSchedule::parse("30 9 * * *").unwrap();
        assert!(cron.matches(&at(30, 9, 15, 6, 3)));
        assert!(!cron.matches(&at(31, 9, 15, 6, 3)));
        assert!(!cron.matches(&at(30, 10, 15, 6, 3)));
    }

    #[test]
    fn parses_step() {
        let cron = CronSchedule::parse("*/15 * * * *").unwrap();
        assert!(cron.matches(&at(0, 5, 1, 1, 0)));
        assert!(cron.matches(&at(15, 5, 1, 1, 0)));
        assert!(cron.matches(&at(45, 5, 1, 1, 0)));
        assert!(!cron.matches(&at(10, 5, 1, 1, 0)));
    }

    #[test]
    fn parses_range_and_list() {
        let cron = CronSchedule::parse("0 9-11,14 * * *").unwrap();
        assert!(cron.matches(&at(0, 9, 1, 1, 0)));
        assert!(cron.matches(&at(0, 10, 1, 1, 0)));
        assert!(cron.matches(&at(0, 14, 1, 1, 0)));
        assert!(!cron.matches(&at(0, 12, 1, 1, 0)));
    }

    #[test]
    fn day_and_weekday_are_ored_when_both_restricted() {
        // 标准 cron：`13 号` 或 `周五`，不是「13 号的周五」。
        let cron = CronSchedule::parse("0 0 13 * 5").unwrap();
        assert!(cron.matches(&at(0, 0, 13, 6, 2)), "13 号要触发");
        assert!(cron.matches(&at(0, 0, 10, 6, 5)), "周五要触发");
        assert!(!cron.matches(&at(0, 0, 10, 6, 2)));
        // 只限制日期时仍是普通的 AND。
        let cron = CronSchedule::parse("0 0 13 * *").unwrap();
        assert!(cron.matches(&at(0, 0, 13, 6, 2)));
        assert!(!cron.matches(&at(0, 0, 14, 6, 2)));
    }

    #[test]
    fn weekday_seven_is_sunday_and_extreme_steps_do_not_overflow() {
        let cron = CronSchedule::parse("0 0 * * 7").unwrap();
        assert!(cron.matches(&at(0, 0, 5, 6, 0)));
        assert!(!cron.matches(&at(0, 0, 5, 6, 1)));
        // u32::MAX 的步长不能让 `at += step` 在调试构建里溢出。
        assert!(CronSchedule::parse("*/4294967295 * * * *").is_some());
    }

    #[test]
    fn rejects_malformed() {
        assert!(CronSchedule::parse("* * * *").is_none(), "少一个字段");
        assert!(CronSchedule::parse("* * * * * *").is_none(), "多一个字段");
        assert!(CronSchedule::parse("60 * * * *").is_none(), "分钟越界");
        assert!(CronSchedule::parse("*/0 * * * *").is_none(), "步长为 0");
        assert!(CronSchedule::parse("5-1 * * * *").is_none(), "范围倒置");
    }

    #[test]
    fn weekday_zero_is_sunday() {
        // 2026-11-08 是周日。
        let millis = 1_794_096_000_000i64; // 2026-11-08 00:00 UTC
        let parts = DateTimeParts::from_millis(millis);
        assert_eq!(parts.weekday, 0, "{parts:?}");
    }

    #[test]
    fn splits_date_correctly() {
        // 1970-01-01 00:00
        let parts = DateTimeParts::from_millis(0);
        assert_eq!((parts.month, parts.day, parts.hour, parts.minute), (1, 1, 0, 0));

        // 2000-03-01（闰年后的 2 月末）
        let millis = 951_868_800_000i64; // 2000-03-01 00:00 UTC
        let parts = DateTimeParts::from_millis(millis);
        assert_eq!((parts.month, parts.day), (3, 1), "{parts:?}");
    }

    #[test]
    fn task_store_roundtrip() {
        let dir = std::env::temp_dir().join(format!(
            "tessera-tasks-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let path = dir.join("tasks.json");
        {
            let mut store = TaskStore::load_from(path.clone());
            store
                .save(ScheduledTask::new(
                    "每日备份",
                    "conn-1",
                    "0 2 * * *",
                    TaskAction::Backup {
                        directory: String::from("/backup"),
                        prefix: String::from("daily"),
                    },
                ))
                .unwrap();
        }
        let reloaded = TaskStore::load_from(path);
        assert_eq!(reloaded.list().len(), 1);
        assert_eq!(reloaded.list()[0].name, "每日备份");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
#[cfg(test)]
mod offset_tests {
    use super::*;

    #[test]
    fn parses_positive_offset() {
        assert_eq!(parse_offset("+0800"), 8 * 3600);
    }

    #[test]
    fn parses_negative_offset() {
        assert_eq!(parse_offset("-0530"), -(5 * 3600 + 30 * 60));
    }

    #[test]
    fn parses_utc() {
        assert_eq!(parse_offset("+0000"), 0);
    }

    #[test]
    fn rejects_malformed() {
        assert_eq!(parse_offset(""), 0);
        assert_eq!(parse_offset("abc"), 0);
        assert_eq!(parse_offset("0800"), 0, "缺少正负号");
    }
}

#[cfg(test)]
mod run_history_tests {
    use super::*;

    #[test]
    fn keeps_the_latest_twenty_runs() {
        let dir = std::env::temp_dir().join(format!(
            "tessera-task-runs-{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("tasks.json");
        let mut store = TaskStore::load_from(path);
        let task = store
            .save(ScheduledTask::new(
                "t",
                "conn",
                "0 * * * *",
                TaskAction::Query {
                    sql: String::from("SELECT 1"),
                    log_result: false,
                },
            ))
            .expect("save");
        for index in 0..25 {
            store
                .record_run(&task.id, index as i64, 5, true, "ok")
                .expect("record");
        }
        let saved = &store.list()[0];
        assert_eq!(saved.runs.len(), 20);
        assert_eq!(saved.runs.first().map(|run| run.at), Some(5));
        assert_eq!(saved.runs.last().map(|run| run.at), Some(24));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 查询动作的字段名与前端一致（`logResult`），旧存盘文件的
    /// `log_result` 也要能读回来，否则升级后已有任务会被静默丢弃。
    #[test]
    fn query_action_accepts_camel_case_and_legacy_snake_case() {
        let camel: TaskAction =
            serde_json::from_str(r#"{"kind":"query","sql":"select 1","logResult":true}"#)
                .expect("camelCase");
        let legacy: TaskAction =
            serde_json::from_str(r#"{"kind":"query","sql":"select 1","log_result":true}"#)
                .expect("legacy snake_case");
        assert_eq!(camel, legacy);
        assert!(matches!(camel, TaskAction::Query { log_result: true, .. }));

        let json = serde_json::to_string(&camel).unwrap();
        assert!(json.contains("logResult"), "序列化应当用 camelCase：{json}");
        assert!(!json.contains("log_result"), "不应再写出 snake_case：{json}");
    }
}
