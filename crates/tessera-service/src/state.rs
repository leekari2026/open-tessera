//! 应用状态：连接配置存储 + 活动会话表。

use tessera_ai::AiSettingsStore;
use tessera_core::{
    ConnectionProfile, ProfileStore, QueryStore, SessionHandle, SettingsStore, TaskStore,
};
use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

pub struct Session {
    pub handle: SessionHandle,
    pub profile: ConnectionProfile,
}

pub struct AppState {
    profiles: Mutex<ProfileStore>,
    sessions: Mutex<HashMap<String, Session>>,
    ai: Mutex<AiSettingsStore>,
    /// 保存的查询 / 收藏夹。
    queries: Mutex<QueryStore>,
    /// 全局设置。
    settings: Mutex<SettingsStore>,
    /// 计划任务。
    tasks: Mutex<TaskStore>,
    /// SQL 语言服务：按文档缓存解析结果。
    language: Mutex<tessera_languageserver::LanguageServer>,
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

impl AppState {
    pub fn new() -> Self {
        let mut store = ProfileStore::load();
        if store.migrate_legacy_passwords() > 0 {
            let _ = store.save();
        }
        Self {
            profiles: Mutex::new(store),
            sessions: Mutex::new(HashMap::new()),
            ai: Mutex::new(AiSettingsStore::load()),
            queries: Mutex::new(QueryStore::load()),
            settings: Mutex::new(SettingsStore::load()),
            tasks: Mutex::new(TaskStore::load()),
            language: Mutex::new(tessera_languageserver::LanguageServer::new()),
        }
    }

    pub fn language(&self) -> Result<MutexGuard<'_, tessera_languageserver::LanguageServer>, String> {
        self.language
            .lock()
            .map_err(|_| String::from("语言服务状态锁定失败"))
    }

    pub fn settings(&self) -> Result<MutexGuard<'_, SettingsStore>, String> {
        self.settings
            .lock()
            .map_err(|_| String::from("设置存储锁定失败"))
    }

    pub fn tasks(&self) -> Result<MutexGuard<'_, TaskStore>, String> {
        self.tasks
            .lock()
            .map_err(|_| String::from("计划任务存储锁定失败"))
    }

    pub fn queries(&self) -> Result<MutexGuard<'_, QueryStore>, String> {
        self.queries
            .lock()
            .map_err(|_| String::from("查询库存储锁定失败"))
    }

    pub fn ai_settings(&self) -> Result<MutexGuard<'_, AiSettingsStore>, String> {
        self.ai
            .lock()
            .map_err(|_| String::from("AI 设置存储锁定失败"))
    }

    pub fn profiles(&self) -> Result<MutexGuard<'_, ProfileStore>, String> {
        self.profiles
            .lock()
            .map_err(|_| String::from("连接配置存储锁定失败"))
    }

    pub fn sessions(&self) -> Result<MutexGuard<'_, HashMap<String, Session>>, String> {
        self.sessions
            .lock()
            .map_err(|_| String::from("会话表锁定失败"))
    }

    pub fn profile(&self, id: &str) -> Result<ConnectionProfile, String> {
        self.profiles()?
            .get(id)
            .cloned()
            .ok_or_else(|| format!("连接不存在: {id}"))
    }

    pub fn with_session<T>(
        &self,
        conn_id: &str,
        f: impl FnOnce(&Session) -> T,
    ) -> Result<T, String> {
        let guard = self.sessions()?;
        let session = guard
            .get(conn_id)
            .ok_or_else(|| format!("连接未建立: {conn_id}"))?;
        Ok(f(session))
    }
}