//! 界面语言：跟随系统（默认），或显式指定中文 / 英文。
//!
//! 系统语言取 Windows 的 UI 语言（`GetUserDefaultUILanguage`）：任何中文变体
//! （简体、繁体）都算中文，其余一律用英文。设置文件里的 `language` 可以覆盖它。

/// 系统界面语言：`zh` 或 `en`。
pub fn system_language() -> &'static str {
    if is_chinese_ui() {
        "zh"
    } else {
        "en"
    }
}

/// 设置值与系统语言的合力：`zh` / `en`。
///
/// 也认 `zh-CN` / `en-US` 这类带地区的写法。
pub fn resolve(setting: &str) -> &'static str {
    let value = setting.trim().to_ascii_lowercase();
    if value.starts_with("zh") {
        "zh"
    } else if value.starts_with("en") {
        "en"
    } else {
        system_language()
    }
}

#[cfg(windows)]
fn is_chinese_ui() -> bool {
    // LANGID 的低 10 位是主语言 id，0x04 是中文（含 zh-CN / zh-TW）。
    let langid = unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() };
    (langid & 0x3ff) == 0x04
}

#[cfg(not(windows))]
fn is_chinese_ui() -> bool {
    for key in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(value) = std::env::var(key) {
            let lower = value.to_ascii_lowercase();
            if lower.starts_with("zh") {
                return true;
            }
            if !lower.is_empty() {
                return false;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setting_overrides_the_system_language() {
        assert_eq!(resolve("zh"), "zh");
        assert_eq!(resolve("EN"), "en");
        assert_eq!(resolve("zh-CN"), "zh");
        // 未知值当作「跟随系统」。系统语言只有两种可能。
        assert!(matches!(resolve("system"), "zh" | "en"));
        assert!(matches!(resolve(""), "zh" | "en"));
    }

    #[test]
    fn system_language_is_one_of_the_two() {
        assert!(matches!(system_language(), "zh" | "en"));
    }
}
