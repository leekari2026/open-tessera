//! 查询库：保存的查询、收藏夹、最近执行记录。
//!
//! 与「查询历史」的区别：历史是自动记录的流水（前端 `history.ts`，最多 500 条），
//! 这里是用户**主动保存**的资产——命名、可分组、可收藏、可导出成 `.sql` 文件。
//!
//! 存储位置与 `profiles.json` 同目录：`%APPDATA%\tessera\queries.json`。

use crate::error::Result;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// 一条保存的查询。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedQuery {
    /// 唯一 id。
    pub id: String,
    /// 显示名。
    pub name: String,
    /// SQL 正文。
    pub sql: String,
    /// 所属文件夹；`None` 表示未分组。
    pub folder: Option<String>,
    /// 收藏标记。收藏的排在列表最前面。
    #[serde(default)]
    pub favorite: bool,
    /// 关联的连接 id（可选，用于提示「在哪个库跑的」）。
    #[serde(default)]
    pub conn_id: Option<String>,
    /// 关联的库/模式。
    #[serde(default)]
    pub namespace: Option<String>,
    /// 创建与修改时间（Unix 毫秒）。
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

impl SavedQuery {
    pub fn new(name: impl Into<String>, sql: impl Into<String>) -> Self {
        let now = now_millis();
        Self {
            id: crate::profile::new_id(),
            name: name.into(),
            sql: sql.into(),
            folder: None,
            favorite: false,
            conn_id: None,
            namespace: None,
            created_at: now,
            updated_at: now,
        }
    }
}

/// 查询库的 JSON 存储。
pub struct QueryStore {
    path: PathBuf,
    queries: Vec<SavedQuery>,
}

impl QueryStore {
    pub fn default_path() -> PathBuf {
        if let Ok(dir) = std::env::var("TESSERA_DATA_DIR") {
            if !dir.trim().is_empty() {
                return PathBuf::from(dir).join("queries.json");
            }
        }
        dirs::data_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("tessera")
            .join("queries.json")
    }

    pub fn load() -> Self {
        Self::load_from(Self::default_path())
    }

    pub fn load_from(path: PathBuf) -> Self {
        let queries: Vec<SavedQuery> = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        Self { path, queries }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 全部查询，按「收藏优先 + 更新时间倒序」排列。
    pub fn list(&self) -> Vec<SavedQuery> {
        let mut out = self.queries.clone();
        out.sort_by(|a, b| {
            b.favorite
                .cmp(&a.favorite)
                .then(b.updated_at.cmp(&a.updated_at))
        });
        out
    }

    pub fn get(&self, id: &str) -> Option<&SavedQuery> {
        self.queries.iter().find(|query| query.id == id)
    }

    /// 新增或覆盖一条查询。同名同文件夹视为同一条？
    /// 不合并——用户可能确实想要两条同名但内容不同的查询，
    /// 由 UI 在保存时提示重名。
    pub fn save(&mut self, mut query: SavedQuery) -> Result<SavedQuery> {
        query.updated_at = now_millis();
        if query.created_at == 0 {
            query.created_at = query.updated_at;
        }
        match self.queries.iter_mut().find(|item| item.id == query.id) {
            Some(existing) => {
                query.created_at = existing.created_at;
                *existing = query.clone();
            }
            None => self.queries.push(query.clone()),
        }
        self.persist()?;
        Ok(query)
    }

    pub fn delete(&mut self, id: &str) -> Result<bool> {
        let before = self.queries.len();
        self.queries.retain(|query| query.id != id);
        if self.queries.len() == before {
            return Ok(false);
        }
        self.persist()?;
        Ok(true)
    }

    /// 切换收藏状态。
    pub fn toggle_favorite(&mut self, id: &str) -> Result<Option<bool>> {
        let Some(query) = self.queries.iter_mut().find(|item| item.id == id) else {
            return Ok(None);
        };
        query.favorite = !query.favorite;
        query.updated_at = now_millis();
        let favorite = query.favorite;
        self.persist()?;
        Ok(Some(favorite))
    }

    /// 全部文件夹名，去重后按字典序。
    pub fn folders(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .queries
            .iter()
            .filter_map(|query| query.folder.clone())
            .collect();
        out.sort();
        out.dedup();
        out
    }

    /// 改名。返回是否找到。
    pub fn rename(&mut self, id: &str, name: impl Into<String>) -> Result<bool> {
        let Some(query) = self.queries.iter_mut().find(|item| item.id == id) else {
            return Ok(false);
        };
        query.name = name.into();
        query.updated_at = now_millis();
        self.persist()?;
        Ok(true)
    }

    /// 移动到文件夹；`None` 表示移出分组。
    pub fn move_to_folder(&mut self, id: &str, folder: Option<String>) -> Result<bool> {
        let Some(query) = self.queries.iter_mut().find(|item| item.id == id) else {
            return Ok(false);
        };
        query.folder = folder;
        query.updated_at = now_millis();
        self.persist()?;
        Ok(true)
    }

    fn persist(&self) -> Result<()> {
        let text = serde_json::to_string_pretty(&self.queries)?;
        crate::persist::write_atomic(&self.path, &text)
    }
}

fn now_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store(tag: &str) -> QueryStore {
        let dir = std::env::temp_dir().join(format!("tessera-query-store-{tag}"));
        let _ = std::fs::remove_dir_all(&dir);
        QueryStore::load_from(dir.join("queries.json"))
    }

    #[test]
    fn saves_and_lists() {
        let mut store = temp_store("basic");
        let saved = store.save(SavedQuery::new("日报", "SELECT 1")).unwrap();
        assert_eq!(store.list().len(), 1);
        assert_eq!(store.get(&saved.id).unwrap().name, "日报");
    }

    #[test]
    fn favorites_sort_first() {
        let mut store = temp_store("fav");
        let a = store.save(SavedQuery::new("a", "SELECT 1")).unwrap();
        store.save(SavedQuery::new("b", "SELECT 2")).unwrap();
        store.toggle_favorite(&a.id).unwrap();
        assert_eq!(store.list()[0].name, "a");
    }

    #[test]
    fn delete_removes_entry() {
        let mut store = temp_store("del");
        let saved = store.save(SavedQuery::new("x", "SELECT 1")).unwrap();
        assert!(store.delete(&saved.id).unwrap());
        assert!(!store.delete(&saved.id).unwrap());
        assert!(store.list().is_empty());
    }

    #[test]
    fn persists_across_reload() {
        let dir = std::env::temp_dir().join("tessera-query-store-reload");
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("queries.json");
        {
            let mut store = QueryStore::load_from(path.clone());
            store.save(SavedQuery::new("持久化", "SELECT 42")).unwrap();
        }
        let reloaded = QueryStore::load_from(path);
        assert_eq!(reloaded.list().len(), 1);
        assert_eq!(reloaded.list()[0].name, "持久化");
    }

    #[test]
    fn folders_are_deduped() {
        let mut store = temp_store("folders");
        let a = store.save(SavedQuery::new("a", "SELECT 1")).unwrap();
        let b = store.save(SavedQuery::new("b", "SELECT 2")).unwrap();
        store.move_to_folder(&a.id, Some(String::from("报表"))).unwrap();
        store.move_to_folder(&b.id, Some(String::from("报表"))).unwrap();
        assert_eq!(store.folders(), vec![String::from("报表")]);
    }

    #[test]
    fn rename_updates_name() {
        let mut store = temp_store("rename");
        let saved = store.save(SavedQuery::new("旧名", "SELECT 1")).unwrap();
        assert!(store.rename(&saved.id, "新名").unwrap());
        assert_eq!(store.get(&saved.id).unwrap().name, "新名");
    }
}
