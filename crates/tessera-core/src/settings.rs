//! 全局设置：编辑器、结果集、查询、外观、行为。
//!
//! 与连接配置（`profiles.json`）、AI 设置（`ai.json`）、查询库（`queries.json`）
//! 分开落盘，各管一摊。放在 `%APPDATA%\tessera\settings.json`。
//!
//! 所有字段都带 `#[serde(default)]`：旧版本缺的字段用默认值补齐，
//! 新版本加字段也不必写迁移代码。只有语义变化时才升 `version`。

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// 设置文件的当前版本。语义不兼容时加一。
pub const CURRENT_VERSION: u32 = 1;

/// 全部设置。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub version: u32,
    /// 界面语言：`system`（跟随系统，默认）/ `zh` / `en`。
    pub language: String,
    pub editor: EditorSettings,
    pub results: ResultSettings,
    pub query: QuerySettings,
    pub appearance: AppearanceSettings,
    pub behavior: BehaviorSettings,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: CURRENT_VERSION,
            language: String::from("system"),
            editor: EditorSettings::default(),
            results: ResultSettings::default(),
            query: QuerySettings::default(),
            appearance: AppearanceSettings::default(),
            behavior: BehaviorSettings::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EditorSettings {
    /// 字号（px）。
    pub font_size: u32,
    /// 字体族。
    pub font_family: String,
    /// Tab 宽度。
    pub tab_size: u32,
    /// 是否自动换行。
    pub word_wrap: bool,
    /// 是否显示行号。
    pub line_numbers: bool,
    /// 是否高亮当前行。
    pub highlight_active_line: bool,
    /// 补全延迟（ms）。
    pub completion_delay_ms: u32,
    /// 是否自动补全括号。
    pub auto_close_brackets: bool,
    /// 是否开启语法诊断。
    pub diagnostics: bool,
    /// 是否显示悬停信息。
    pub hover: bool,
    /// 表名补全时的别名方式：`none` / `plain` / `as`。
    pub table_alias_mode: String,
    /// SQL 格式化的关键字大小写：`upper` / `lower` / `preserve`。
    pub sql_keyword_case: String,
    /// 格式化时逗号位置：`after` / `before`。
    pub sql_comma_position: String,
    /// SELECT 列清单每项一行。
    pub sql_break_select_list: bool,
    /// 多条语句之间空一行。
    pub sql_blank_line_between_statements: bool,
}

impl Default for EditorSettings {
    fn default() -> Self {
        Self {
            font_size: 13,
            font_family: String::from("JetBrains Mono, Consolas, monospace"),
            tab_size: 2,
            word_wrap: false,
            line_numbers: true,
            highlight_active_line: true,
            completion_delay_ms: 75,
            auto_close_brackets: true,
            diagnostics: true,
            hover: true,
            table_alias_mode: String::from("plain"),
            sql_keyword_case: String::from("upper"),
            sql_comma_position: String::from("after"),
            sql_break_select_list: false,
            sql_blank_line_between_statements: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ResultSettings {
    /// 每次查询默认取多少行。查询工具栏上的「行数上限」改的就是这个值。
    pub max_rows: u32,
    /// NULL 的显示文本（只影响屏幕显示，复制与导出仍写 `NULL`）。
    pub null_display: String,
    /// 是否显示行号列。
    pub show_row_numbers: bool,
    /// 布尔值用勾选框符号显示。
    pub boolean_checkbox: bool,
    /// 数字右对齐。
    pub right_align_numbers: bool,
    /// 日期时间右对齐。
    pub right_align_dates: bool,
    /// 把空格 / 制表 / 换行显示成可见符号（只影响屏幕显示）。
    pub show_whitespace: bool,
}

impl Default for ResultSettings {
    fn default() -> Self {
        Self {
            max_rows: 5000,
            null_display: String::from("NULL"),
            show_row_numbers: true,
            boolean_checkbox: false,
            right_align_numbers: true,
            right_align_dates: true,
            show_whitespace: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct QuerySettings {
    /// 执行危险语句（`DROP` / `TRUNCATE` / 不带 `WHERE` 的 `UPDATE`、`DELETE`）前是否二次确认。
    pub confirm_destructive: bool,
    /// 提交策略：`autocommit` / `noCommit`。
    pub commit_mode: String,
    /// 出错处理：`stopRollback` / `stopCommit` / `ignore`。
    pub error_handling: String,
    /// 单条语句的超时（秒）；0 表示不限制。只作用于编辑器的执行。
    pub statement_timeout_sec: u32,
    /// 保存表数据更改前先显示将要执行的 SQL。
    pub preview_table_changes: bool,
}

impl Default for QuerySettings {
    fn default() -> Self {
        Self {
            confirm_destructive: true,
            commit_mode: String::from("autocommit"),
            error_handling: String::from("ask"),
            statement_timeout_sec: 0,
            preview_table_changes: true,
        }
    }
}

impl QuerySettings {
    /// 换算成会话执行用的选项；`max_rows` 由会话层按标签页填。
    /// 无法识别的取值（配置文件被手改）退回默认值。
    pub fn exec_options(&self) -> crate::exec::ExecOptions {
        use crate::exec::{CommitType, ErrorHandling, ExecOptions};
        let commit_type = match self.commit_mode.as_str() {
            "noCommit" => CommitType::NoCommit,
            _ => CommitType::Autocommit,
        };
        let error_handling = match self.error_handling.as_str() {
            "stopCommit" => ErrorHandling::StopCommit,
            "ignore" => ErrorHandling::Ignore,
            "ask" => ErrorHandling::Ask,
            _ => ErrorHandling::StopRollback,
        };
        ExecOptions {
            error_handling,
            commit_type,
            max_rows: 0,
            statement_timeout: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AppearanceSettings {
    /// 主题：`light` / `dark`。
    pub theme: String,
    /// 密度：`comfortable` / `compact`。
    pub density: String,
    /// 强调色（`#rrggbb`）。默认值与 `styles.css` 里 `--accent` 的设计值一致。
    pub accent_color: String,
}

impl Default for AppearanceSettings {
    fn default() -> Self {
        Self {
            theme: String::from("light"),
            density: String::from("comfortable"),
            accent_color: String::from("#2f6fd0"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BehaviorSettings {
    /// 双击对象列表里的表：`openData` / `openDesign` / `none`。
    pub double_click_action: String,
    /// 连接类型与各自的执行策略。
    #[serde(default = "default_connection_types")]
    pub connection_types: Vec<ConnectionTypeSettings>,
    /// 用户勾选过「不再提示」的确认项。
    #[serde(default)]
    pub dismissed_confirmations: Vec<String>,
    /// 对象列表显示表大小/行数（对应 DBeaver 导航器统计）。
    #[serde(default = "default_true")]
    pub show_table_stats: bool,
}

/// 一种连接类型的执行策略。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionTypeSettings {
    pub id: String,
    pub label: String,
    pub color: String,
    /// 新建连接时默认自动提交。
    #[serde(default = "default_true")]
    pub auto_commit: bool,
    /// 执行非查询语句前确认。
    #[serde(default)]
    pub confirm_non_query: bool,
    /// 保存数据修改前确认。
    #[serde(default)]
    pub confirm_save: bool,
}

fn default_true() -> bool {
    true
}

fn default_connection_types() -> Vec<ConnectionTypeSettings> {
    vec![
        ConnectionTypeSettings {
            id: String::from("dev"),
            label: String::from("开发"),
            color: String::from("#2f6fd0"),
            auto_commit: true,
            confirm_non_query: false,
            confirm_save: false,
        },
        ConnectionTypeSettings {
            id: String::from("test"),
            label: String::from("测试"),
            color: String::from("#d97706"),
            auto_commit: true,
            confirm_non_query: false,
            confirm_save: false,
        },
        ConnectionTypeSettings {
            id: String::from("prod"),
            label: String::from("生产"),
            color: String::from("#b91c1c"),
            auto_commit: true,
            confirm_non_query: true,
            confirm_save: false,
        },
    ]
}

impl Default for BehaviorSettings {
    fn default() -> Self {
        Self {
            double_click_action: String::from("openData"),
            connection_types: default_connection_types(),
            dismissed_confirmations: Vec::new(),
            show_table_stats: true,
        }
    }
}

/// 部分更新：只改传入的字段，其余保持。
///
/// 用 `Option<Option<T>>` 区分「不改」与「改成 null」，
/// 目前没有可空字段，简单用 `Option<T>` 即可。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SettingsPatch {
    pub language: Option<String>,
    pub editor: Option<EditorSettings>,
    pub results: Option<ResultSettings>,
    pub query: Option<QuerySettings>,
    pub appearance: Option<AppearanceSettings>,
    pub behavior: Option<BehaviorSettings>,
}

impl Settings {
    /// 应用一次部分更新。
    pub fn apply(&mut self, patch: SettingsPatch) {
        if let Some(language) = patch.language {
            self.language = language;
        }
        if let Some(editor) = patch.editor {
            self.editor = editor;
        }
        if let Some(results) = patch.results {
            self.results = results;
        }
        if let Some(query) = patch.query {
            self.query = query;
        }
        if let Some(appearance) = patch.appearance {
            self.appearance = appearance;
        }
        if let Some(behavior) = patch.behavior {
            self.behavior = behavior;
        }
    }
}

/// 设置的 JSON 存储。
pub struct SettingsStore {
    path: PathBuf,
    current: Settings,
}

impl SettingsStore {
    pub fn default_path() -> PathBuf {
        if let Ok(dir) = std::env::var("TESSERA_DATA_DIR") {
            if !dir.trim().is_empty() {
                return PathBuf::from(dir).join("settings.json");
            }
        }
        dirs::data_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("tessera")
            .join("settings.json")
    }

    pub fn load() -> Self {
        Self::load_from(Self::default_path())
    }

    pub fn load_from(path: PathBuf) -> Self {
        let current: Settings = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        Self { path, current }
    }

    pub fn get(&self) -> &Settings {
        &self.current
    }

    pub fn path(&self) -> &std::path::Path {
        &self.path
    }

    /// 应用部分更新并落盘。
    pub fn update(&mut self, patch: SettingsPatch) -> crate::error::Result<Settings> {
        self.current.apply(patch);
        self.current.version = CURRENT_VERSION;
        self.persist()?;
        Ok(self.current.clone())
    }

    /// 恢复默认并落盘。
    pub fn reset(&mut self) -> crate::error::Result<Settings> {
        self.current = Settings::default();
        self.persist()?;
        Ok(self.current.clone())
    }

    fn persist(&self) -> crate::error::Result<()> {
        let text = serde_json::to_string_pretty(&self.current)?;
        crate::persist::write_atomic(&self.path, &text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tessera-settings-{tag}"));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("settings.json")
    }

    #[test]
    fn defaults_are_sane() {
        let settings = Settings::default();
        assert_eq!(settings.editor.font_size, 13);
        assert_eq!(settings.results.max_rows, 5000);
        assert_eq!(settings.appearance.theme, "light");
        assert_eq!(settings.version, CURRENT_VERSION);
    }

    #[test]
    fn legacy_fields_are_ignored() {
        // 旧版本写过的字段（没有对应的实现，已删除）不能让整份配置读不出来。
        let json = r#"{"results":{"truncateCellAt":256,"defaultExportFormat":"csv"},
            "behavior":{"reopenLastTabs":false,"confirmOnClose":false}}"#;
        let settings: Settings = serde_json::from_str(json).unwrap();
        assert_eq!(settings.behavior.double_click_action, "openData");
        assert_eq!(settings.results.max_rows, 5000);
    }

    #[test]
    fn query_settings_map_to_exec_options() {
        use crate::exec::{CommitType, ErrorHandling};
        let defaults = QuerySettings::default().exec_options();
        assert_eq!(defaults.commit_type, CommitType::Autocommit);
        assert_eq!(
            defaults.error_handling,
            ErrorHandling::Ask,
            "编辑器执行默认每次询问"
        );

        let ask: QuerySettings =
            serde_json::from_str(r#"{"errorHandling":"ask"}"#).unwrap();
        assert_eq!(ask.exec_options().error_handling, ErrorHandling::Ask);

        let manual: QuerySettings = serde_json::from_str(
            r#"{"commitMode":"noCommit","errorHandling":"stopCommit"}"#,
        )
        .unwrap();
        let options = manual.exec_options();
        assert_eq!(options.commit_type, CommitType::NoCommit);
        assert_eq!(options.error_handling, ErrorHandling::StopCommit);

        // 配置被手改成不认识的值：退回默认，而不是让执行行为变得不可预测。
        let bogus: QuerySettings = serde_json::from_str(
            r#"{"commitMode":"yolo","errorHandling":"whatever"}"#,
        )
        .unwrap();
        let options = bogus.exec_options();
        assert_eq!(options.commit_type, CommitType::Autocommit);
        assert_eq!(options.error_handling, ErrorHandling::StopRollback);
    }

    #[test]
    fn missing_fields_fall_back_to_defaults() {
        // 只有部分字段的旧配置
        let json = r#"{"editor":{"fontSize":16}}"#;
        let settings: Settings = serde_json::from_str(json).unwrap();
        assert_eq!(settings.editor.font_size, 16);
        // 未写的字段用默认值
        assert_eq!(settings.editor.tab_size, 2);
        assert_eq!(settings.results.max_rows, 5000);
    }

    #[test]
    fn patch_updates_only_given_sections() {
        let mut settings = Settings::default();
        let patch: SettingsPatch = serde_json::from_str(
            r#"{"appearance":{"theme":"dark"}}"#,
        )
        .unwrap();
        settings.apply(patch);
        assert_eq!(settings.appearance.theme, "dark");
        // 其他段保持原样
        assert_eq!(settings.editor.font_size, 13);
    }

    #[test]
    fn persists_across_reload() {
        let path = temp_path("reload");
        {
            let mut store = SettingsStore::load_from(path.clone());
            let patch: SettingsPatch =
                serde_json::from_str(r#"{"editor":{"fontSize":15}}"#).unwrap();
            store.update(patch).unwrap();
        }
        let reloaded = SettingsStore::load_from(path);
        assert_eq!(reloaded.get().editor.font_size, 15);
    }

    #[test]
    fn reset_restores_defaults() {
        let path = temp_path("reset");
        let mut store = SettingsStore::load_from(path);
        let patch: SettingsPatch =
            serde_json::from_str(r#"{"appearance":{"theme":"dark"}}"#).unwrap();
        store.update(patch).unwrap();
        assert_eq!(store.get().appearance.theme, "dark");
        store.reset().unwrap();
        assert_eq!(store.get().appearance.theme, "light");
    }
}
