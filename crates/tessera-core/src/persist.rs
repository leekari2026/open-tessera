//! 配置文件落盘。
//!
//! 连接、设置、查询库、任务这些都存成单个 JSON 文件。直接 `fs::write`
//! 在写到一半时断电或崩溃，会把原文件截断成非法 JSON，下次启动所有配置
//! 都被当成空。这里统一改成「写临时文件 → 原子替换」：要么是旧内容，
//! 要么是新内容，不会出现半份文件。

use std::path::Path;

use crate::error::Result;

/// 原子地把 `text` 写到 `path`。父目录不存在时先创建。
pub(crate) fn write_atomic(path: &Path, text: &str) -> Result<()> {
    if let Some(dir) = path.parent() {
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir)?;
        }
    }
    let mut temp = path.as_os_str().to_owned();
    temp.push(".tmp");
    let temp = std::path::PathBuf::from(temp);
    std::fs::write(&temp, text)?;
    // Windows 上 `rename` 会覆盖已存在的目标（MoveFileEx + REPLACE_EXISTING）。
    std::fs::rename(&temp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_existing_file_and_creates_directories() {
        let dir = std::env::temp_dir().join(format!(
            "tessera-persist-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let path = dir.join("nested").join("config.json");
        write_atomic(&path, "{\"a\":1}").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{\"a\":1}");
        write_atomic(&path, "{\"a\":2}").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{\"a\":2}");
        assert!(!path.with_extension("json.tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
