//! 内存预算：按机器物理内存的比例算「编辑器能容纳多大的 SQL」。
//!
//! 编辑器里的大文档会在渲染进程里同时存在几份副本（CodeMirror 的 rope、
//! 回传给全局 state 的字符串、React 树里的引用）。硬编码一个阈值，
//! 在 8 GB 的机器上会把进程撑爆，在 64 GB 的机器上又过于保守。
//!
//! 所以按物理内存取一个比例（默认 5%，向上取整），并在上下限之间夹住：
//! 太小会让正常脚本都被降级，太大则失去保护意义。

/// 默认占用比例：5%。
pub const DEFAULT_PERCENT: u64 = 5;

/// 预算下限 64 MB：低于这个值连正常的多表脚本都会被降级，没有意义。
const MIN_BUDGET: u64 = 64 * 1024 * 1024;

/// 预算上限 8 GB：再大就不是「编辑器里手写的 SQL」了，应该走「运行 SQL 文件」。
const MAX_BUDGET: u64 = 8 * 1024 * 1024 * 1024;

/// 物理内存总量（字节）。取不到时返回 `None`，由调用方退到保守默认值。
pub fn total_memory() -> Option<u64> {
    platform_total_memory()
}

/// 按物理内存算编辑器可用的字符预算。
///
/// 返回的是**字符数**：渲染进程里一个字符按 UTF-16 算 2 字节，
/// 再留出 4 倍余量给副本（rope + 回传字符串 + React 引用）。
pub fn editor_char_budget(total_bytes: u64, percent: u64) -> usize {
    let percent = percent.clamp(1, 100);
    // 向上取整：(total * percent + 99) / 100。
    let share = total_bytes
        .saturating_mul(percent)
        .saturating_add(99)
        / 100;
    let clamped = share.clamp(MIN_BUDGET, MAX_BUDGET);
    // 2 字节/字符 × 4 份副本 = 8 字节/字符。
    (clamped / 8) as usize
}

#[cfg(windows)]
fn platform_total_memory() -> Option<u64> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: `MEMORYSTATUSEX` 是纯 POD，长度字段按 API 要求先填好；
    // 调用期间没有别名引用。
    unsafe {
        let mut status: MEMORYSTATUSEX = std::mem::zeroed();
        status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if GlobalMemoryStatusEx(&mut status) == 0 {
            return None;
        }
        Some(status.ullTotalPhys)
    }
}

#[cfg(target_os = "linux")]
fn platform_total_memory() -> Option<u64> {
    let text = std::fs::read_to_string("/proc/meminfo").ok()?;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            let kb: u64 = rest.split_whitespace().next()?.parse().ok()?;
            return Some(kb * 1024);
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn platform_total_memory() -> Option<u64> {
    let output = std::process::Command::new("sysctl")
        .args(["-n", "hw.memsize"])
        .output()
        .ok()?;
    String::from_utf8(output.stdout).ok()?.trim().parse().ok()
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn platform_total_memory() -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn budget_is_five_percent_by_default() {
        let total = 16 * 1024 * 1024 * 1024u64; // 16 GB
        // 5% = 819.2 MB，夹在上下限内 → /8 得到字符数。
        let expected = (total * 5 / 100 / 8) as usize;
        assert_eq!(editor_char_budget(total, DEFAULT_PERCENT), expected);
    }

    #[test]
    fn budget_rounds_up() {
        // 1000 字节的 5% = 50，向上取整不应小于 50。
        let budget = editor_char_budget(1000, 5);
        // 落到下限 64MB，所以这里验证的是「不会算成 0」。
        assert!(budget > 0);
    }

    #[test]
    fn tiny_memory_falls_back_to_floor() {
        // 512 MB 机器的 5% = 25 MB，低于下限 → 取 64 MB / 8。
        let budget = editor_char_budget(512 * 1024 * 1024, 5);
        assert_eq!(budget, (MIN_BUDGET / 8) as usize);
    }

    #[test]
    fn huge_memory_is_capped() {
        // 1 TB 机器的 5% = 51 GB，会被上限 8 GB 夹住。
        let budget = editor_char_budget(1024 * 1024 * 1024 * 1024, 5);
        assert_eq!(budget, (MAX_BUDGET / 8) as usize);
    }

    #[test]
    fn percent_is_clamped() {
        let total = 16 * 1024 * 1024 * 1024u64;
        // 0% 会被抬到 1%，不会算出 0。
        assert!(editor_char_budget(total, 0) > 0);
        // 超过 100% 按 100% 算，但最终仍受上限约束。
        assert_eq!(
            editor_char_budget(total, 500),
            editor_char_budget(total, 100)
        );
    }

    #[test]
    fn reports_some_total_on_this_machine() {
        // 实际机器上应当能读到物理内存（测试机不支持时跳过）。
        if let Some(total) = total_memory() {
            assert!(total > 256 * 1024 * 1024, "物理内存读数异常: {total}");
        }
    }
}
