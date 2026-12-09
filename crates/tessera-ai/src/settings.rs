//! AI 设置：OpenAI 兼容端点、模型与 API Key。
//!
//! 与连接配置分开落盘（`ai.json`），Key 用与连接密码同一套 DPAPI 加密；
//! 非 Windows 或 DPAPI 不可用时退化为不落盘，只认环境变量。

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tessera_core::secret;

/// 常见的 OpenAI 兼容端点，用于设置页的下拉预填。
pub const PRESETS: &[(&str, &str, &str)] = &[
    ("OpenAI", "https://api.openai.com/v1", "gpt-4o-mini"),
    ("DeepSeek", "https://api.deepseek.com/v1", "deepseek-chat"),
    ("通义千问", "https://dashscope.aliyuncs.com/compatible-mode/v1", "qwen-plus"),
    ("Moonshot", "https://api.moonshot.cn/v1", "moonshot-v1-8k"),
    ("智谱 GLM", "https://open.bigmodel.cn/api/paas/v4", "glm-4-flash"),
    ("Ollama（本地）", "http://127.0.0.1:11434/v1", "qwen2.5-coder"),
    ("LM Studio（本地）", "http://127.0.0.1:1234/v1", "local-model"),
];

/// 落盘的设置。`api_key_obf` 是 `dpapi:<hex>`，空表示没有保存 Key。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiSettingsFile {
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub api_key_obf: String,
    /// 请求超时（秒）。本地模型可能很慢，给足余量。
    #[serde(default = "default_timeout")]
    pub timeout_secs: u64,
    /// 送进 prompt 的 schema 上下文 token 预算。
    #[serde(default = "default_context_tokens")]
    pub context_tokens: usize,
    /// 是否把表/列注释一起发给模型。
    #[serde(default = "default_true")]
    pub send_comments: bool,
    /// 是否发送列类型。
    #[serde(default = "default_true")]
    pub send_types: bool,
    /// 是否发送外键关系。
    #[serde(default = "default_true")]
    pub send_foreign_keys: bool,
    /// 是否发送索引。
    #[serde(default)]
    pub send_indexes: bool,
    /// AI 助手总开关。
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// 追加到系统提示词末尾的自定义指令。
    #[serde(default)]
    pub extra_instructions: String,
    /// 已经同意发送表结构的连接（连接配置 id）。
    #[serde(default)]
    pub schema_confirmed: Vec<String>,
    /// 多套模型配置。
    #[serde(default)]
    pub profiles: Vec<AiProfile>,
    /// 默认配置档 id。
    #[serde(default)]
    pub default_profile_id: String,
    /// 连接配置 id → 配置档 id。
    #[serde(default)]
    pub connection_profiles: std::collections::BTreeMap<String, String>,
}

/// 一套模型配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiProfile {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub api_key_obf: String,
    #[serde(default = "default_timeout")]
    pub timeout_secs: u64,
}

impl AiProfile {
    fn from_legacy(file: &AiSettingsFile) -> Self {
        Self {
            id: String::from("default"),
            name: String::from("默认"),
            base_url: file.base_url.clone(),
            model: file.model.clone(),
            api_key_obf: file.api_key_obf.clone(),
            timeout_secs: file.timeout_secs,
        }
    }

    pub fn api_key(&self) -> String {
        if !self.api_key_obf.is_empty() {
            // 每个配置档的 Key 落在以自身 id 为账号的钥匙串条目里。
            if let Some(plain) = secret::unprotect_for(&self.id, &self.api_key_obf) {
                return plain;
            }
        }
        std::env::var("TESSERA_AI_API_KEY").unwrap_or_default()
    }

    pub fn has_api_key(&self) -> bool {
        !self.api_key().trim().is_empty()
    }
}

/// 配置档的界面快照（不含明文 Key）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiProfileSnapshot {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub model: String,
    pub has_api_key: bool,
    pub timeout_secs: u64,
}

fn default_timeout() -> u64 {
    120
}

fn default_context_tokens() -> usize {
    6000
}

fn default_true() -> bool {
    true
}

impl Default for AiSettingsFile {
    fn default() -> Self {
        Self {
            base_url: String::from("https://api.openai.com/v1"),
            model: String::from("gpt-4o-mini"),
            api_key_obf: String::new(),
            timeout_secs: default_timeout(),
            context_tokens: default_context_tokens(),
            send_comments: true,
            send_types: true,
            send_foreign_keys: true,
            send_indexes: false,
            enabled: true,
            extra_instructions: String::new(),
            schema_confirmed: Vec::new(),
            profiles: Vec::new(),
            default_profile_id: String::new(),
            connection_profiles: std::collections::BTreeMap::new(),
        }
    }
}

/// 设置存储：默认 `%APPDATA%\tessera\ai.json`，与 `TESSERA_DATA_DIR` 便携模式一致。
pub struct AiSettingsStore {
    path: PathBuf,
    file: AiSettingsFile,
}

impl AiSettingsStore {
    pub fn default_path() -> PathBuf {
        if let Ok(dir) = std::env::var("TESSERA_DATA_DIR") {
            if !dir.trim().is_empty() {
                return PathBuf::from(dir).join("ai.json");
            }
        }
        dirs::data_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("tessera")
            .join("ai.json")
    }

    pub fn load() -> Self {
        Self::load_from(Self::default_path())
    }

    pub fn load_from(path: PathBuf) -> Self {
        let mut file: AiSettingsFile = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        // 旧配置文件只有一套参数：迁移成「默认」配置档。
        if file.profiles.is_empty() {
            file.profiles.push(AiProfile::from_legacy(&file));
        }
        if file.default_profile_id.is_empty()
            || !file.profiles.iter().any(|profile| profile.id == file.default_profile_id)
        {
            file.default_profile_id = file.profiles[0].id.clone();
        }
        Self { path, file }
    }

    pub fn profiles(&self) -> &[AiProfile] {
        &self.file.profiles
    }

    pub fn profile(&self, id: &str) -> Option<&AiProfile> {
        self.file.profiles.iter().find(|profile| profile.id == id)
    }

    /// 某条连接使用的配置档：连接指定 → 默认。
    pub fn profile_for_connection(&self, conn_profile_id: &str) -> Option<&AiProfile> {
        self.file
            .connection_profiles
            .get(conn_profile_id)
            .and_then(|id| self.profile(id))
            .or_else(|| self.profile(&self.file.default_profile_id))
            .or_else(|| self.file.profiles.first())
    }

    /// 新建 / 更新一套配置档；`api_key` 为 None 表示不改。
    #[allow(clippy::too_many_arguments)]
    pub fn save_profile(
        &mut self,
        id: Option<String>,
        name: String,
        base_url: String,
        model: String,
        api_key: Option<String>,
        timeout_secs: u64,
    ) -> crate::Result<AiProfileSnapshot> {
        let profile = match id.as_deref().and_then(|id| self.file.profiles.iter_mut().find(|profile| profile.id == id)) {
            Some(profile) => profile,
            None => {
                let id = format!("profile_{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0));
                self.file.profiles.push(AiProfile {
                    id: id.clone(),
                    name: name.trim().to_string(),
                    base_url: base_url.trim().trim_end_matches('/').to_string(),
                    model: model.trim().to_string(),
                    api_key_obf: String::new(),
                    timeout_secs: timeout_secs.clamp(5, 600),
                });
                self.file.profiles.last_mut().expect("刚插入")
            }
        };
        profile.name = name.trim().to_string();
        profile.base_url = base_url.trim().trim_end_matches('/').to_string();
        profile.model = model.trim().to_string();
        profile.timeout_secs = timeout_secs.clamp(5, 600);
        if let Some(key) = api_key {
            if key.is_empty() {
                profile.api_key_obf.clear();
                secret::forget_for(&profile.id);
            } else {
                match secret::protect_for(&profile.id, &key) {
                    Some(obf) => profile.api_key_obf = obf,
                    None => {
                        return Err(crate::AiError::Request(String::from(
                            "当前平台无法加密保存 API Key；请改用环境变量 TESSERA_AI_API_KEY",
                        )))
                    }
                }
            }
        }
        let snapshot = profile_snapshot(profile);
        self.persist()?;
        Ok(snapshot)
    }

    pub fn delete_profile(&mut self, id: &str) -> crate::Result<bool> {
        let before = self.file.profiles.len();
        self.file.profiles.retain(|profile| profile.id != id);
        if self.file.profiles.len() == before {
            return Ok(false);
        }
        // 配置档删掉后，钥匙串里它自己的 Key 也要清理。
        secret::forget_for(id);
        self.file
            .connection_profiles
            .retain(|_, profile_id| profile_id != id);
        if self.file.default_profile_id == id {
            self.file.default_profile_id = self
                .file
                .profiles
                .first()
                .map(|profile| profile.id.clone())
                .unwrap_or_default();
        }
        self.persist()?;
        Ok(true)
    }

    pub fn set_default_profile(&mut self, id: &str) -> crate::Result<()> {
        if self.profile(id).is_some() {
            self.file.default_profile_id = id.to_string();
            self.persist()?;
        }
        Ok(())
    }

    /// 给连接指定配置档；`None` 表示跟随默认。
    pub fn assign_profile(
        &mut self,
        conn_profile_id: &str,
        profile_id: Option<&str>,
    ) -> crate::Result<()> {
        match profile_id {
            Some(id) if self.profile(id).is_some() => {
                self.file
                    .connection_profiles
                    .insert(conn_profile_id.to_string(), id.to_string());
            }
            _ => {
                self.file.connection_profiles.remove(conn_profile_id);
            }
        }
        self.persist()
    }

    pub fn path(&self) -> &std::path::Path {
        &self.path
    }

    pub fn file(&self) -> &AiSettingsFile {
        &self.file
    }

    /// 明文 API Key。优先读落盘的 DPAPI 密文，读不到再看环境变量。
    ///
    /// 环境变量是为了「不想把 Key 写进配置文件」的用户，以及
    /// DPAPI 不可用的非 Windows 平台。
    pub fn api_key(&self) -> String {
        if !self.file.api_key_obf.is_empty() {
            if let Some(plain) = secret::unprotect(&self.file.api_key_obf) {
                return plain;
            }
        }
        std::env::var("TESSERA_AI_API_KEY").unwrap_or_default()
    }

    pub fn has_api_key(&self) -> bool {
        !self.api_key().trim().is_empty()
    }

    /// 记住某个连接已同意发送表结构。
    pub fn confirm_schema(&mut self, conn_profile_id: &str) -> crate::Result<()> {
        if !self
            .file
            .schema_confirmed
            .iter()
            .any(|id| id == conn_profile_id)
        {
            self.file.schema_confirmed.push(conn_profile_id.to_string());
            self.persist()?;
        }
        Ok(())
    }

    /// 保存设置；`api_key` 为 `Some` 时替换 Key（空串表示清除）。
    #[allow(clippy::too_many_arguments)]
    pub fn save(
        &mut self,
        base_url: String,
        model: String,
        api_key: Option<String>,
        timeout_secs: u64,
        context_tokens: usize,
        send_comments: bool,
        send_types: bool,
        send_foreign_keys: bool,
        send_indexes: bool,
        enabled: bool,
        extra_instructions: String,
    ) -> crate::Result<()> {
        self.file.base_url = base_url.trim().trim_end_matches('/').to_string();
        self.file.model = model.trim().to_string();
        self.file.timeout_secs = timeout_secs.clamp(5, 600);
        self.file.context_tokens = context_tokens.clamp(500, 200_000);
        self.file.send_comments = send_comments;
        self.file.send_types = send_types;
        self.file.send_foreign_keys = send_foreign_keys;
        self.file.send_indexes = send_indexes;
        self.file.enabled = enabled;
        self.file.extra_instructions = extra_instructions.trim().to_string();
        if let Some(key) = api_key {
            if key.is_empty() {
                self.file.api_key_obf.clear();
                secret::forget(secret::AI_GLOBAL_ACCOUNT);
            } else {
                // DPAPI 不可用时宁可不落盘：明文 Key 写进 JSON 比丢掉更糟。
                match secret::protect(&key) {
                    Some(obf) => self.file.api_key_obf = obf,
                    None => {
                        self.file.api_key_obf.clear();
                        return Err(crate::AiError::Request(String::from(
                            "当前平台无法加密保存 API Key；请改用环境变量 TESSERA_AI_API_KEY",
                        )));
                    }
                }
            }
        }
        self.persist()
    }

    fn persist(&self) -> crate::Result<()> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let json = serde_json::to_string_pretty(&self.file)?;
        std::fs::write(&self.path, json)?;
        Ok(())
    }

    /// 给前端看的快照：不返回明文 Key，只说明有没有。
    pub fn snapshot(&self) -> AiSettingsSnapshot {
        AiSettingsSnapshot {
            base_url: self.file.base_url.clone(),
            model: self.file.model.clone(),
            has_api_key: self.has_api_key(),
            key_from_env: self.file.api_key_obf.is_empty()
                && !std::env::var("TESSERA_AI_API_KEY").unwrap_or_default().is_empty(),
            timeout_secs: self.file.timeout_secs,
            context_tokens: self.file.context_tokens,
            send_comments: self.file.send_comments,
            send_types: self.file.send_types,
            send_foreign_keys: self.file.send_foreign_keys,
            send_indexes: self.file.send_indexes,
            enabled: self.file.enabled,
            extra_instructions: self.file.extra_instructions.clone(),
            schema_confirmed: self.file.schema_confirmed.clone(),
            profiles: self.file.profiles.iter().map(profile_snapshot).collect(),
            default_profile_id: self.file.default_profile_id.clone(),
            connection_profiles: self.file.connection_profiles.clone(),
            path: self.path.to_string_lossy().to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiSettingsSnapshot {
    pub base_url: String,
    pub model: String,
    pub has_api_key: bool,
    /// Key 来自环境变量而非配置文件。
    pub key_from_env: bool,
    pub timeout_secs: u64,
    pub context_tokens: usize,
    pub send_comments: bool,
    pub send_types: bool,
    pub send_foreign_keys: bool,
    pub send_indexes: bool,
    pub enabled: bool,
    pub extra_instructions: String,
    pub schema_confirmed: Vec<String>,
    pub profiles: Vec<AiProfileSnapshot>,
    pub default_profile_id: String,
    pub connection_profiles: std::collections::BTreeMap<String, String>,
    pub path: String,
}

fn profile_snapshot(profile: &AiProfile) -> AiProfileSnapshot {
    AiProfileSnapshot {
        id: profile.id.clone(),
        name: profile.name.clone(),
        base_url: profile.base_url.clone(),
        model: profile.model.clone(),
        has_api_key: profile.has_api_key(),
        timeout_secs: profile.timeout_secs,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(name: &str) -> PathBuf {
        let mut path = std::env::temp_dir();
        path.push(format!(
            "tessera_ai_{name}_{}_{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        path
    }

    #[test]
    fn defaults_are_openai_compatible() {
        let store = AiSettingsStore::load_from(temp_path("defaults"));
        assert_eq!(store.file().base_url, "https://api.openai.com/v1");
        assert_eq!(store.file().context_tokens, 6000);
    }

    #[test]
    fn base_url_trailing_slash_is_stripped() {
        let path = temp_path("slash");
        let mut store = AiSettingsStore::load_from(path.clone());
        store
            .save(
                String::from("https://example.com/v1/"),
                String::from("m"),
                None,
                30,
                1000,
                true,
                true,
                true,
                false,
                true,
                String::new(),
            )
            .unwrap();
        assert_eq!(store.file().base_url, "https://example.com/v1");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn empty_key_clears_stored_key() {
        let path = temp_path("clear");
        let mut store = AiSettingsStore::load_from(path.clone());
        store
            .save(
                String::from("https://example.com/v1"),
                String::from("m"),
                Some(String::from("sk-test")),
                30,
                1000,
                true,
                true,
                true,
                false,
                true,
                String::new(),
            )
            .unwrap();
        store
            .save(
                String::from("https://example.com/v1"),
                String::from("m"),
                Some(String::new()),
                30,
                1000,
                true,
                true,
                true,
                false,
                true,
                String::new(),
            )
            .unwrap();
        assert!(store.file().api_key_obf.is_empty());
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(test)]
mod profile_tests {
    use super::*;

    #[test]
    fn connection_uses_assigned_profile_and_falls_back_after_delete() {
        let dir = std::env::temp_dir().join(format!("tessera-ai-profiles-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("ai.json");
        let mut store = AiSettingsStore::load_from(path);
        let default_id = store.file().default_profile_id.clone();
        assert!(!default_id.is_empty(), "旧配置迁移出默认配置档");
        let second = store
            .save_profile(None, String::from("第二套"), String::from("https://b/v1"), String::from("m2"), None, 30)
            .expect("save");
        store.assign_profile("conn-1", Some(&second.id)).expect("assign");
        assert_eq!(
            store.profile_for_connection("conn-1").map(|profile| profile.model.as_str()),
            Some("m2")
        );
        // 没指定的连接跟随默认。
        assert_eq!(
            store.profile_for_connection("conn-2").map(|profile| profile.id.as_str()),
            Some(default_id.as_str())
        );
        store.delete_profile(&second.id).expect("delete");
        assert_eq!(
            store.profile_for_connection("conn-1").map(|profile| profile.id.as_str()),
            Some(default_id.as_str())
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod schema_confirm_tests {
    use super::*;

    #[test]
    fn schema_confirmation_is_per_connection_and_idempotent() {
        let dir = std::env::temp_dir().join(format!("tessera-ai-confirm-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("ai.json");
        let mut store = AiSettingsStore::load_from(path);
        store.confirm_schema("profile-1").expect("confirm");
        store.confirm_schema("profile-1").expect("again");
        store.confirm_schema("profile-2").expect("second");
        assert_eq!(
            store.file().schema_confirmed,
            vec![String::from("profile-1"), String::from("profile-2")]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
