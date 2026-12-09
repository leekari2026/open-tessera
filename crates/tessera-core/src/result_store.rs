//! 结果集存储：查询结果不随事件走，而是按 id 存起来由前端分块拉取。
//!
//! 为什么这么做：`SessionEvent` 走的是整包 JSON。十万行结果序列化一次要几百毫秒，
//! 反序列化再来一遍，内存峰值是结果集本身的好几倍。改成「事件只带元数据 +
//! 前端按需拉行」之后，首屏只取一屏的数据，滚动到哪取到哪。
//!
//! 淘汰策略是 LRU：结果集总量超过预算时，从最久没被访问的开始丢。
//! 被丢掉的结果再拉会得到 [`RowsError::Expired`]，前端提示「请重新执行」。

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use crate::driver::{Column, QueryResult};
use crate::value::Value;

/// 一次拉取最多返回的行数。前端按虚拟滚动的可视区间加缓冲来请求，
/// 这个值只是兜底上限，防止调用方一次要一百万行。
pub const MAX_ROWS_PER_CHUNK: u32 = 5000;

/// 结果集存储的默认内存预算：物理内存的 5%。
///
/// 与编辑器文档预算取同一个比例（见 `tessera-service/src/memory.rs`），
/// 理由是两者都是「用户打开就占着」的内存，加起来不该超过可用内存的一成。
pub const DEFAULT_BUDGET_PERCENT: u64 = 5;

/// 预算下限 64 MB：再小连一张中等表都放不下，淘汰会过于频繁。
const MIN_BUDGET: usize = 64 * 1024 * 1024;

/// 预算上限 4 GB：超过这个量级说明该走「导出到文件」而不是在网格里看。
const MAX_BUDGET: usize = 4 * 1024 * 1024 * 1024;

/// 一个结果集的元数据。不含行数据。
#[derive(Debug, Clone)]
pub struct ResultMeta {
    pub id: u64,
    pub columns: Vec<Column>,
    pub row_count: u64,
    pub truncated: bool,
    pub elapsed_ms: u128,
}

/// 拉取到的一段行。
#[derive(Debug, Clone)]
pub struct RowsChunk {
    pub rows: Vec<Vec<Value>>,
    /// 本次实际返回的行数。
    pub count: u32,
    /// 是否还有更多行。
    pub has_more: bool,
    /// 结果集总行数，前端据此知道滚动条该多长。
    pub total: u64,
}

/// 拉取失败的原因。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowsError {
    /// 结果集不存在，或已被 LRU 淘汰。
    Expired,
    /// 偏移越界（超过总行数）。
    OutOfRange,
}

impl std::fmt::Display for RowsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Expired => write!(f, "结果集已释放，请重新执行查询"),
            Self::OutOfRange => write!(f, "请求的行区间超出结果集范围"),
        }
    }
}

/// 存起来的一个结果集。
struct StoredResult {
    meta: ResultMeta,
    rows: Vec<Vec<Value>>,
    /// 估算的字节数，用于预算控制。
    size: usize,
    /// 单调递增的访问序号，LRU 用它比较先后。
    last_used: u64,
}

/// 按 id 存结果集，带 LRU 淘汰。
pub struct ResultStore {
    inner: Mutex<Inner>,
}

struct Inner {
    results: HashMap<u64, StoredResult>,
    next_id: u64,
    /// 访问计数器，每次访问加一。
    clock: u64,
    used: usize,
    budget: usize,
}

impl ResultStore {
    pub fn new(budget: usize) -> Self {
        Self {
            inner: Mutex::new(Inner {
                results: HashMap::new(),
                next_id: 1,
                clock: 0,
                used: 0,
                budget: budget.clamp(MIN_BUDGET, MAX_BUDGET),
            }),
        }
    }

    /// 按物理内存总量算预算。取不到物理内存时退回下限。
    pub fn with_memory_budget(total_bytes: u64) -> Self {
        let share = total_bytes
            .saturating_mul(DEFAULT_BUDGET_PERCENT)
            .saturating_add(99)
            / 100;
        Self::new(share as usize)
    }

    /// 按给定预算构造，不做上下限裁剪。
    ///
    /// 只给测试用。生产路径走 [`new`](Self::new)，那里会把预算夹到
    /// [`MIN_BUDGET`] 与 [`MAX_BUDGET`] 之间，避免配置失误把内存打满。
    #[cfg(test)]
    fn with_raw_budget(budget: usize) -> Self {
        Self {
            inner: Mutex::new(Inner {
                results: HashMap::new(),
                next_id: 1,
                clock: 0,
                used: 0,
                budget,
            }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        // 结果集存储不该因为某次 panic 就整体不可用，锁中毒时取回内部数据继续。
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 存入一个结果集，返回它的 id。
    pub fn insert(&self, result: QueryResult) -> ResultMeta {
        let size = estimate_result(&result);
        let mut inner = self.lock();

        let id = inner.next_id;
        inner.next_id += 1;
        inner.clock += 1;
        let last_used = inner.clock;

        let meta = ResultMeta {
            id,
            columns: result.columns.clone(),
            row_count: result.rows.len() as u64,
            truncated: result.truncated,
            elapsed_ms: result.elapsed_ms,
        };

        inner.used += size;
        inner.results.insert(
            id,
            StoredResult {
                meta: meta.clone(),
                rows: result.rows,
                size,
                last_used,
            },
        );
        evict(&mut inner);
        meta
    }

    /// 取元数据。会刷新 LRU 时间戳。
    pub fn meta(&self, id: u64) -> Option<ResultMeta> {
        let mut inner = self.lock();
        inner.clock += 1;
        let clock = inner.clock;
        let entry = inner.results.get_mut(&id)?;
        entry.last_used = clock;
        Some(entry.meta.clone())
    }

    /// 拉取一段行。
    pub fn rows(&self, id: u64, offset: u64, limit: u32) -> Result<RowsChunk, RowsError> {
        let mut inner = self.lock();
        inner.clock += 1;
        let clock = inner.clock;
        let entry = inner.results.get_mut(&id).ok_or(RowsError::Expired)?;
        entry.last_used = clock;

        let total = entry.rows.len() as u64;
        if offset > total {
            return Err(RowsError::OutOfRange);
        }
        let limit = limit.clamp(1, MAX_ROWS_PER_CHUNK) as usize;
        let start = offset as usize;
        let end = (start + limit).min(entry.rows.len());

        // 克隆这一段。行数据是 `Value`，克隆一个文本会复制字符串，
        // 但每次只复制一屏的量，比整体序列化便宜得多。
        let rows = entry.rows[start..end].to_vec();
        Ok(RowsChunk {
            count: rows.len() as u32,
            has_more: (end as u64) < total,
            total,
            rows,
        })
    }

    /// 主动释放一个结果集（标签页关闭时调用，不必等 LRU）。
    pub fn release(&self, id: u64) {
        let mut inner = self.lock();
        if let Some(entry) = inner.results.remove(&id) {
            inner.used = inner.used.saturating_sub(entry.size);
        }
    }

    /// 取一个单元格的完整值。
    ///
    /// 结果事件里的 BLOB 只带前几十字节的预览；值查看器要看图片、完整 Hex
    /// 或另存为文件时，凭结果 id 回到这里取原始字节。
    pub fn cell(&self, id: u64, row: u64, column: usize) -> Result<Value, RowsError> {
        let mut inner = self.lock();
        inner.clock += 1;
        let clock = inner.clock;
        let entry = inner.results.get_mut(&id).ok_or(RowsError::Expired)?;
        // 查看 BLOB / 长文本也算一次访问：不刷新时间戳，用户正在看的
        // 结果可能被并发插入的大结果按 LRU 淘汰掉。
        entry.last_used = clock;
        entry
            .rows
            .get(row as usize)
            .and_then(|cells| cells.get(column))
            .cloned()
            .ok_or(RowsError::OutOfRange)
    }

    /// 清空全部结果（连接断开时调用）。
    pub fn clear(&self) {
        let mut inner = self.lock();
        inner.results.clear();
        inner.used = 0;
    }

    /// 当前占用与预算，供诊断用。
    pub fn usage(&self) -> (usize, usize) {
        let inner = self.lock();
        (inner.used, inner.budget)
    }
}

impl Default for ResultStore {
    fn default() -> Self {
        Self::new(MIN_BUDGET)
    }
}

/// 超预算时按 LRU 淘汰，直到回到预算内。
///
/// 至少保留一个结果：如果单个结果集本身就超过预算，全丢掉会让用户
/// 刚查完就看不到数据。留一个，下次插入时再淘汰。
fn evict(inner: &mut Inner) {
    while inner.used > inner.budget && inner.results.len() > 1 {
        let Some(victim) = inner
            .results
            .iter()
            .min_by_key(|(_, entry)| entry.last_used)
            .map(|(id, _)| *id)
        else {
            break;
        };
        if let Some(entry) = inner.results.remove(&victim) {
            inner.used = inner.used.saturating_sub(entry.size);
        }
    }
}

/// 估算一个结果集占多少字节。
///
/// 只算堆上的实际数据，不算 `Vec` 结构体本身的开销，误差在可接受范围内。
/// 除了给 LRU 算预算，`session` 也用它判断结果能不能一次性塞进事件。
pub(crate) fn estimate_result(result: &QueryResult) -> usize {
    let mut total = 0usize;
    for row in &result.rows {
        for value in row {
            total += estimate_value(value);
        }
        // 每行的 `Vec` 头部
        total += 24;
    }
    // 列定义
    for column in &result.columns {
        total += 48 + column.name.len() + column.type_name.as_ref().map_or(0, |t| t.len());
    }
    total
}

fn estimate_value(value: &Value) -> usize {
    match value {
        Value::Null => 0,
        Value::Integer(_) | Value::Real(_) => 8,
        Value::Text(text) => 24 + text.len(),
        Value::Blob(bytes) => 24 + bytes.len(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result_with(rows: usize) -> QueryResult {
        QueryResult {
            columns: vec![Column {
                name: String::from("id"),
                type_name: Some(String::from("INTEGER")),
            }],
            rows: (0..rows)
                .map(|i| vec![Value::Integer(i as i64)])
                .collect(),
            affected_rows: None,
            truncated: false,
            elapsed_ms: 1,
        }
    }

    #[test]
    fn cell_returns_the_whole_value_and_reports_bad_positions() {
        let store = ResultStore::new(MIN_BUDGET);
        let blob: Vec<u8> = (0..=255u8).cycle().take(70_000).collect();
        let meta = store.insert(QueryResult {
            columns: vec![Column {
                name: String::from("data"),
                type_name: Some(String::from("BLOB")),
            }],
            rows: vec![
                vec![Value::Blob(blob.clone())],
                vec![Value::Text(String::from("hello"))],
            ],
            affected_rows: None,
            truncated: false,
            elapsed_ms: 1,
        });

        // 完整字节，不是事件里那几十字节的预览。
        assert_eq!(store.cell(meta.id, 0, 0), Ok(Value::Blob(blob)));
        assert_eq!(store.cell(meta.id, 1, 0), Ok(Value::Text(String::from("hello"))));
        assert_eq!(store.cell(meta.id, 2, 0), Err(RowsError::OutOfRange));
        assert_eq!(store.cell(meta.id, 0, 1), Err(RowsError::OutOfRange));

        store.release(meta.id);
        assert_eq!(store.cell(meta.id, 0, 0), Err(RowsError::Expired));
    }

    #[test]
    fn insert_and_read_back() {
        let store = ResultStore::new(MIN_BUDGET);
        let meta = store.insert(result_with(10));
        assert_eq!(meta.row_count, 10);

        let chunk = store.rows(meta.id, 0, 4).unwrap();
        assert_eq!(chunk.count, 4);
        assert!(chunk.has_more);
        assert_eq!(chunk.total, 10);
        assert_eq!(chunk.rows[0], vec![Value::Integer(0)]);

        let tail = store.rows(meta.id, 8, 4).unwrap();
        assert_eq!(tail.count, 2);
        assert!(!tail.has_more);
    }

    #[test]
    fn reading_past_the_end_reports_out_of_range() {
        let store = ResultStore::new(MIN_BUDGET);
        let meta = store.insert(result_with(3));
        assert_eq!(
            store.rows(meta.id, 99, 10).unwrap_err(),
            RowsError::OutOfRange
        );
    }

    #[test]
    fn released_result_is_expired() {
        let store = ResultStore::new(MIN_BUDGET);
        let meta = store.insert(result_with(3));
        store.release(meta.id);
        assert_eq!(store.rows(meta.id, 0, 10).unwrap_err(), RowsError::Expired);
    }

    #[test]
    fn limit_is_clamped_to_the_maximum() {
        let store = ResultStore::new(MIN_BUDGET);
        let meta = store.insert(result_with(100));
        let chunk = store.rows(meta.id, 0, u32::MAX).unwrap();
        assert!(chunk.count <= MAX_ROWS_PER_CHUNK);
    }

    #[test]
    fn zero_limit_still_returns_one_row() {
        let store = ResultStore::new(MIN_BUDGET);
        let meta = store.insert(result_with(5));
        let chunk = store.rows(meta.id, 0, 0).unwrap();
        assert_eq!(chunk.count, 1);
    }

    /// 一个 10 行结果的大小，用来按「几个结果」设定测试预算。
    fn unit_size() -> usize {
        estimate_result(&result_with(10))
    }

    #[test]
    fn lru_evicts_the_least_recently_used() {
        // 预算只放得下两个结果，插第三个时该丢掉最久没碰的那个。
        let store = ResultStore::with_raw_budget(unit_size() * 2 + unit_size() / 2);
        let a = store.insert(result_with(10)).id;
        let b = store.insert(result_with(10)).id;
        let c = store.insert(result_with(10)).id;

        assert!(store.meta(c).is_some(), "最新插入的必须在");
        assert!(store.meta(b).is_some(), "次新的必须在");
        assert!(store.meta(a).is_none(), "最久没用的应该被淘汰");
    }

    #[test]
    fn touching_a_result_keeps_it_alive() {
        let store = ResultStore::with_raw_budget(unit_size() * 2 + unit_size() / 2);
        let a = store.insert(result_with(10)).id;
        let _b = store.insert(result_with(10)).id;
        // 碰一下 a，它变成最近使用的。
        assert!(store.meta(a).is_some());
        // 再插一个，这次该淘汰 b。
        let _c = store.insert(result_with(10)).id;
        assert!(store.meta(a).is_some(), "碰过的结果不该被淘汰");
    }

    #[test]
    fn a_single_oversized_result_is_kept() {
        // 单个结果就超预算时，仍然留着它，否则用户刚查完就看不到数据。
        let store = ResultStore::with_raw_budget(1);
        let meta = store.insert(result_with(10));
        assert!(store.meta(meta.id).is_some());
    }

    #[test]
    fn budget_is_clamped_into_range() {
        let tiny = ResultStore::new(1);
        assert_eq!(tiny.usage().1, MIN_BUDGET);
        let huge = ResultStore::new(usize::MAX);
        assert_eq!(huge.usage().1, MAX_BUDGET);
    }
}
