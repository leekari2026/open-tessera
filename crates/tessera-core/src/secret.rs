//! 旧格式（XOR）工具、受保护值判定，以及 AI 设置的密钥入口。
//!
//! 平台密钥存储（DPAPI / Keychain / Secret Service）在 `tessera-secret`；
//! 这里保留读取历史配置需要的东西，并给 `tessera-ai` 提供按账号隔离的封装。

pub use tessera_secret::{forget, forget_slot, is_protected, xor_deobfuscate, xor_obfuscate, Slot};

/// AI 设置文件里那一个全局 Key 的账号 id（旧版只有一个 Key，没有配置档）。
pub const AI_GLOBAL_ACCOUNT: &str = "ai-settings";

/// 全局 AI Key：读/存都落在 `AI_GLOBAL_ACCOUNT` 这个账号上。
pub fn protect(plain: &str) -> Option<String> {
    tessera_secret::protect(AI_GLOBAL_ACCOUNT, Slot::Password, plain)
}

pub fn unprotect(stored: &str) -> Option<String> {
    tessera_secret::unprotect(AI_GLOBAL_ACCOUNT, Slot::Password, stored)
}

/// 带账号隔离的读/存：AI 配置档用各自的 id，避免互相覆盖钥匙串条目。
pub fn protect_for(account: &str, plain: &str) -> Option<String> {
    tessera_secret::protect(account, Slot::Password, plain)
}

pub fn unprotect_for(account: &str, stored: &str) -> Option<String> {
    tessera_secret::unprotect(account, Slot::Password, stored)
}

pub fn forget_for(account: &str) {
    tessera_secret::forget(account);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xor_roundtrip() {
        let secret = "p@ss 中文";
        assert_eq!(xor_deobfuscate(&xor_obfuscate(secret)), secret);
    }

    #[test]
    fn legacy_obfuscation_is_not_protected() {
        assert!(!is_protected(&xor_obfuscate("x")));
    }

    #[test]
    fn account_scoped_refs_do_not_cross_read() {
        // 别的账号的引用不能拿来当本账号的 Key。
        assert_eq!(unprotect_for("profile-a", "keychain:profile-b:password"), None);
        assert_eq!(unprotect("keychain:profile-b:password"), None);
    }
}
