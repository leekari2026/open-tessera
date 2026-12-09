use crate::error::Result;
use crate::profile::ConnectionProfile;
use crate::secret;
use std::path::{Path, PathBuf};

/// 连接配置的 JSON 存储。默认位于 %APPDATA%\tessera\profiles.json。
pub struct ProfileStore {
    path: PathBuf,
    profiles: Vec<ConnectionProfile>,
}

impl ProfileStore {
    pub fn default_path() -> PathBuf {
        // 便携模式：设置 TESSERA_DATA_DIR 后配置放在指定目录。
        if let Ok(dir) = std::env::var("TESSERA_DATA_DIR") {
            if !dir.trim().is_empty() {
                return PathBuf::from(dir).join("profiles.json");
            }
        }
        dirs::data_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("tessera")
            .join("profiles.json")
    }

    pub fn load() -> Self {
        let path = Self::default_path();
        Self::load_from(path)
    }

    pub fn load_from(path: PathBuf) -> Self {
        let mut profiles: Vec<ConnectionProfile> = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        // 旧配置没有 `auth`：按已存的用户名/密码补齐，避免凭据被当成 None 丢掉。
        for profile in &mut profiles {
            profile.normalize_auth();
        }
        Self { path, profiles }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn profiles(&self) -> &[ConnectionProfile] {
        &self.profiles
    }

    pub fn get(&self, id: &str) -> Option<&ConnectionProfile> {
        self.profiles.iter().find(|p| p.id == id)
    }

    pub fn add(&mut self, profile: ConnectionProfile) {
        self.profiles.push(profile);
    }

    pub fn update(&mut self, profile: ConnectionProfile) {
        if let Some(slot) = self.profiles.iter_mut().find(|p| p.id == profile.id) {
            *slot = profile;
        } else {
            self.profiles.push(profile);
        }
    }

    pub fn remove(&mut self, id: &str) {
        self.profiles.retain(|p| p.id != id);
    }

    /// 把旧 XOR 密码升级成当前平台的保护格式（DPAPI / 钥匙串引用）。
    /// 返回升级条数；密钥环不可用时保留旧值，下次启动再试。
    pub fn migrate_legacy_passwords(&mut self) -> usize {
        let mut changed = 0;
        for profile in &mut self.profiles {
            if !profile.has_legacy_password() {
                continue;
            }
            let legacy = profile.password_obf.clone();
            let plain = profile.password();
            profile.set_password(&plain);
            if secret::is_protected(&profile.password_obf) {
                changed += 1;
            } else {
                profile.password_obf = legacy;
            }
        }
        changed
    }

    pub fn save(&self) -> Result<()> {
        let json = serde_json::to_string_pretty(&self.profiles)?;
        crate::persist::write_atomic(&self.path, &json)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::ConnectionProfile;
    use crate::secret;

    #[test]
    fn migrates_legacy_passwords() {
        let mut path = std::env::temp_dir();
        path.push(format!(
            "tessera_store_test_{}_{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut profile = ConnectionProfile::new("sqlite", "legacy");
        profile.password_obf = secret::xor_obfuscate("legacy-pass");
        std::fs::write(&path, serde_json::to_string(&vec![profile]).unwrap()).unwrap();

        let mut store = ProfileStore::load_from(path.clone());
        assert!(store.profiles()[0].has_legacy_password());
        let changed = store.migrate_legacy_passwords();
        assert_eq!(store.profiles()[0].password(), "legacy-pass");
        if cfg!(windows) {
            assert_eq!(changed, 1);
            assert!(store.profiles()[0].password_obf.starts_with("dpapi:"));
            assert!(!store.profiles()[0].has_legacy_password());
        }
        let _ = std::fs::remove_file(&path);
    }

    /// 加 `auth` 之前保存的连接没有该字段，不能按「验证=None」把凭据丢掉。
    #[test]
    fn legacy_profiles_get_auth_backfilled() {
        let mut path = std::env::temp_dir();
        path.push(format!(
            "tessera_store_auth_{}_{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        // 模拟旧版落盘的 JSON：没有 auth 字段。
        let legacy = r#"[
          {"id":"1","name":"r1","driver":"redis","host":"h","port":6379,
           "user":"default","password_obf":"","database":"","options":{}},
          {"id":"2","name":"r2","driver":"redis","host":"h","port":6379,
           "user":"","password_obf":"00","database":"","options":{}},
          {"id":"3","name":"r3","driver":"redis","host":"h","port":6379,
           "user":"","password_obf":"","database":"","options":{}},
          {"id":"4","name":"m1","driver":"mongodb","host":"h","port":27017,
           "user":"demo_user","password_obf":"","database":"","options":{}},
          {"id":"5","name":"c1","driver":"clickhouse","host":"h","port":8123,
           "user":"","password_obf":"","database":"","options":{"ssl":"true"}}
        ]"#;
        std::fs::write(&path, legacy).unwrap();

        let store = ProfileStore::load_from(path.clone());
        let auths: Vec<&str> = store.profiles().iter().map(|p| p.auth.as_str()).collect();
        // 有用户名 → acl；只有密码 → password；都没有 → none。
        assert_eq!(auths, ["acl", "password", "none", "scram_sha_256", "https"]);
        let _ = std::fs::remove_file(&path);
    }
}
