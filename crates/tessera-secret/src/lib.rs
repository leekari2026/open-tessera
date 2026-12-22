//! 密码存储：Windows DPAPI / macOS Keychain / Linux Secret Service。
//!
//! 存进配置文件的是**凭据引用**，不是密文本身：
//!
//! - Windows：当前用户的 DPAPI 加密后内联，`dpapi:<hex>`；解密的密钥由系统
//!   按登录用户管理，复制走文件也解不开。
//! - macOS：写进登录钥匙串，配置里只留 `keychain:<account>`。
//! - Linux：写进 Secret Service（GNOME Keyring / KWallet），配置里只留
//!   `secret-service:<account>`。
//!
//! `account` 由 profile id + 用途拼成（主密码、SSH 密码、SSH 口令各占一项），
//! 删除连接或清空密码时用 `forget` 把钥匙串里的条目一起删掉。
//!
//! 密钥环不可用（无桌面会话、用户拒绝、系统没有钥匙串）时 `protect` 返回
//! `None`：调用方应当**不保存**密码，绝不退回明文或 XOR。XOR 只保留读回
//! 历史配置的能力（`xor_deobfuscate`），不再写入。

/// 钥匙串条目的服务名（macOS / Linux 共用）。
pub const SERVICE: &str = "com.tessera.desktop";

/// 密码用途：同一个连接最多三项。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    Password,
    SshPassword,
    SshPassphrase,
}

impl Slot {
    fn as_str(self) -> &'static str {
        match self {
            Slot::Password => "password",
            Slot::SshPassword => "ssh-password",
            Slot::SshPassphrase => "ssh-passphrase",
        }
    }
}

fn account(id: &str, slot: Slot) -> String {
    format!("{id}:{}", slot.as_str())
}

/// 把密码存进当前平台的密钥存储，返回写进配置的引用。
///
/// 空密码、空 id、平台没有可用密钥存储时返回 `None`。
pub fn protect(id: &str, slot: Slot, plain: &str) -> Option<String> {
    if id.is_empty() || plain.is_empty() {
        return None;
    }
    imp::protect(&account(id, slot), plain)
}

/// 按引用取回密码。引用必须与当前 id / 用途对得上，避免配置被拼接后
/// 读到别的连接的密码。
pub fn unprotect(id: &str, slot: Slot, stored: &str) -> Option<String> {
    if stored.is_empty() {
        return None;
    }
    imp::unprotect(&account(id, slot), stored)
}

/// 删除一个连接的三个槽位（删除连接时调用）。
pub fn forget(id: &str) {
    for slot in [Slot::Password, Slot::SshPassword, Slot::SshPassphrase] {
        imp::forget(&account(id, slot));
    }
}

/// 清空某个槽位（用户在对话框里清掉密码时调用）。
pub fn forget_slot(id: &str, slot: Slot) {
    imp::forget(&account(id, slot));
}

/// `stored` 是否是本模块或历史格式产出的受保护值（不是 XOR 混淆）。
pub fn is_protected(stored: &str) -> bool {
    stored.starts_with("dpapi:")
        || stored.starts_with(imp::PREFIX)
        // 另一平台写下的引用：本平台解不开，但也不是旧 XOR 格式，
        // 迁移时不该把它当成可升级的旧密码。
        || stored.starts_with("keychain:")
        || stored.starts_with("secret-service:")
}

/// 旧格式：逐字节 XOR 后十六进制编码。
///
/// 只用于读回历史配置；新写入的密码不会再用它。
pub fn xor_obfuscate(input: &str) -> String {
    input
        .as_bytes()
        .iter()
        .map(|b| format!("{:02x}", b ^ 0x5A))
        .collect()
}

pub fn xor_deobfuscate(input: &str) -> String {
    let bytes: Vec<u8> = input
        .as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .filter_map(|pair| {
            std::str::from_utf8(pair)
                .ok()
                .and_then(|s| u8::from_str_radix(s, 16).ok())
                .map(|b| b ^ 0x5A)
        })
        .collect();
    String::from_utf8_lossy(&bytes).to_string()
}

#[cfg(windows)]
fn to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

#[cfg(windows)]
fn from_hex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    let mut out = Vec::with_capacity(text.len() / 2);
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        let pair = std::str::from_utf8(&bytes[index..index + 2]).ok()?;
        out.push(u8::from_str_radix(pair, 16).ok()?);
        index += 2;
    }
    Some(out)
}

#[cfg(windows)]
mod imp {
    use core::ffi::c_void;
    use core::ptr;

    use crate::{from_hex, to_hex};

    pub const PREFIX: &str = "dpapi:";

    #[repr(C)]
    struct DataBlob {
        cb_data: u32,
        pb_data: *mut u8,
    }

    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;

    #[link(name = "crypt32")]
    extern "system" {
        fn CryptProtectData(
            data_in: *const DataBlob,
            data_descr: *const u16,
            optional_entropy: *const DataBlob,
            reserved: *const c_void,
            prompt_struct: *const c_void,
            flags: u32,
            data_out: *mut DataBlob,
        ) -> i32;

        fn CryptUnprotectData(
            data_in: *const DataBlob,
            data_descr: *mut *mut u16,
            optional_entropy: *const DataBlob,
            reserved: *const c_void,
            prompt_struct: *const c_void,
            flags: u32,
            data_out: *mut DataBlob,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn LocalFree(h_mem: isize) -> isize;
    }

    fn dpapi(protect: bool, input: &[u8]) -> std::io::Result<Vec<u8>> {
        unsafe {
            let data_in = DataBlob {
                cb_data: input.len() as u32,
                pb_data: input.as_ptr() as *mut u8,
            };
            let mut data_out = DataBlob {
                cb_data: 0,
                pb_data: ptr::null_mut(),
            };
            let ok = if protect {
                CryptProtectData(
                    &data_in,
                    ptr::null(),
                    ptr::null(),
                    ptr::null(),
                    ptr::null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut data_out,
                )
            } else {
                CryptUnprotectData(
                    &data_in,
                    ptr::null_mut(),
                    ptr::null(),
                    ptr::null(),
                    ptr::null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut data_out,
                )
            };
            if ok == 0 {
                return Err(std::io::Error::last_os_error());
            }
            let bytes = std::slice::from_raw_parts(data_out.pb_data, data_out.cb_data as usize).to_vec();
            LocalFree(data_out.pb_data as isize);
            Ok(bytes)
        }
    }

    pub fn protect(_account: &str, plain: &str) -> Option<String> {
        dpapi(true, plain.as_bytes())
            .ok()
            .map(|bytes| format!("{PREFIX}{}", to_hex(&bytes)))
    }

    pub fn unprotect(_account: &str, stored: &str) -> Option<String> {
        let hex = stored.strip_prefix(PREFIX)?;
        let bytes = from_hex(hex)?;
        let plain = dpapi(false, &bytes).ok()?;
        String::from_utf8(plain).ok()
    }

    /// DPAPI 的密文就写在引用里，清掉引用即失效。
    pub fn forget(_account: &str) {}
}

#[cfg(target_os = "macos")]
mod imp {
    use security_framework::passwords::{
        delete_generic_password, get_generic_password, set_generic_password,
    };

    use crate::SERVICE;

    pub const PREFIX: &str = "keychain:";

    pub fn protect(account: &str, plain: &str) -> Option<String> {
        set_generic_password(SERVICE, account, plain.as_bytes()).ok()?;
        Some(format!("{PREFIX}{account}"))
    }

    pub fn unprotect(account: &str, stored: &str) -> Option<String> {
        if stored.strip_prefix(PREFIX)? != account {
            return None;
        }
        let bytes = get_generic_password(SERVICE, account).ok()?;
        String::from_utf8(bytes).ok()
    }

    pub fn forget(account: &str) {
        // 条目不存在时 delete 会报 errSecItemNotFound，忽略即可。
        let _ = delete_generic_password(SERVICE, account);
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use keyring::Entry;

    use crate::SERVICE;

    pub const PREFIX: &str = "secret-service:";

    fn entry(account: &str) -> Option<Entry> {
        Entry::new(SERVICE, account).ok()
    }

    pub fn protect(account: &str, plain: &str) -> Option<String> {
        entry(account)?.set_password(plain).ok()?;
        Some(format!("{PREFIX}{account}"))
    }

    pub fn unprotect(account: &str, stored: &str) -> Option<String> {
        if stored.strip_prefix(PREFIX)? != account {
            return None;
        }
        entry(account)?.get_password().ok()
    }

    pub fn forget(account: &str) {
        if let Some(entry) = entry(account) {
            let _ = entry.delete_credential();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_values_are_never_stored() {
        assert_eq!(protect("", Slot::Password, "secret"), None);
        assert_eq!(protect("id", Slot::Password, ""), None);
    }

    #[test]
    fn unknown_prefix_is_not_a_protected_value() {
        assert!(!is_protected("5a5b"));
        assert_eq!(unprotect("id", Slot::Password, "5a5b"), None);
        assert!(is_protected("dpapi:00"));
        assert!(is_protected("keychain:x"));
        assert!(is_protected("secret-service:x"));
    }

    #[test]
    fn reference_must_match_the_requested_account() {
        // 别的连接的引用不能拿来解密。
        assert_eq!(
            unprotect("other", Slot::Password, "keychain:mine:password"),
            None
        );
        assert_eq!(
            unprotect("mine", Slot::SshPassword, "keychain:mine:password"),
            None
        );
    }

    #[test]
    fn xor_roundtrip() {
        let secret = "p@ss 中文";
        assert_eq!(xor_deobfuscate(&xor_obfuscate(secret)), secret);
    }

    #[cfg(windows)]
    #[test]
    fn dpapi_roundtrip() {
        let secret = "p@ss w0rd 中文";
        let stored = protect("profile-1", Slot::Password, secret).expect("DPAPI 在此环境不可用");
        assert!(stored.starts_with("dpapi:"));
        assert_eq!(unprotect("profile-1", Slot::Password, &stored).as_deref(), Some(secret));
    }

    /// 有密钥环的环境（macOS 桌面 / 带 dbus 的 Linux）验证真实往返；
    /// 无头环境里 `protect` 返回 None 也算通过——策略是「不保存」。
    #[cfg(unix)]
    #[test]
    fn keyring_roundtrip_or_unavailable() {
        let secret = "tessera-secret-test-中文";
        match protect("tessera-test", Slot::SshPassword, secret) {
            Some(stored) => {
                assert!(stored.starts_with(imp::PREFIX));
                assert_eq!(
                    unprotect("tessera-test", Slot::SshPassword, &stored).as_deref(),
                    Some(secret)
                );
                forget_slot("tessera-test", Slot::SshPassword);
            }
            None => {
                // 没有 Secret Service / Keychain：按设计不保存。
            }
        }
    }
}
