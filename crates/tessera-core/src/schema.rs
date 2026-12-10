//! 表的完整结构模型与结构变更。
//!
//! 对应 DBeaver 的 `DBSEntity` 系列与 DataGrip 的 `DbEditorModel`。
//! 与旧的 [`crate::driver::TableAlter`] 的区别：那个只能表达列变更，
//! 这个把索引、外键、唯一、检查、触发器都建模了。
//!
//! 核心是三件事：
//! 1. [`TableModel`]：一张表的完整快照
//! 2. [`TableDiff`]：目标态与当前态的差
//! 3. [`AlterApplier`]：把 diff 翻译成有序 SQL
//!
//! 为什么不用「拼 ALTER 字符串」：每个方言的 ALTER 语法差异极大
//! （MySQL 能一条做完、PostgreSQL 要拆多条、SQLite 要重建表），
//! 拼字符串会让方言判断散落在各处。这里把差异收进 [`AlterSupport`]。

use serde::{Deserialize, Serialize};

/// 一张表的完整结构。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TableModel {
    pub name: String,
    pub namespace: Option<String>,
    pub comment: Option<String>,
    pub columns: Vec<Column>,
    pub primary_key: Option<KeyConstraint>,
    #[serde(default)]
    pub indexes: Vec<Index>,
    #[serde(default)]
    pub foreign_keys: Vec<ForeignKey>,
    #[serde(default)]
    pub uniques: Vec<UniqueConstraint>,
    #[serde(default)]
    pub checks: Vec<CheckConstraint>,
    #[serde(default)]
    pub triggers: Vec<Trigger>,
    #[serde(default)]
    pub options: TableOptions,
    /// 分区（MySQL `information_schema.partitions` / PostgreSQL `pg_inherits`）；
    /// 未分区时为空。
    #[serde(default)]
    pub partitions: Vec<Partition>,
}

/// 一个表分区。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Partition {
    pub name: String,
    /// RANGE / LIST / HASH / KEY。
    pub method: Option<String>,
    pub expression: Option<String>,
    /// `information_schema` 的估算行数。
    pub rows: Option<u64>,
    /// 数据与索引占用字节。
    pub data_bytes: Option<u64>,
}

/// 一列。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Column {
    pub name: String,
    /// 类型原文，例如 `varchar(255)` / `numeric(10,2)` / `Nullable(String)`。
    ///
    /// 不做类型解析：各方言类型系统差异太大，解析后再拼回去会失真
    /// （`int(11) unsigned` 这类），设计器的类型框本来就是自由文本。
    pub type_name: String,
    pub not_null: bool,
    pub default: Option<DefaultValue>,
    pub comment: Option<String>,
    #[serde(default)]
    pub auto_increment: bool,
    #[serde(default)]
    pub unsigned: bool,
    #[serde(default)]
    pub zerofill: bool,
    pub generated: Option<GeneratedColumn>,
    pub collation: Option<String>,
}

impl Column {
    pub fn new(name: impl Into<String>, type_name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            type_name: type_name.into(),
            not_null: false,
            default: None,
            comment: None,
            auto_increment: false,
            unsigned: false,
            zerofill: false,
            generated: None,
            collation: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DefaultValue {
    /// 字面量，按原文写进 SQL（字符串需调用方自己加引号）。
    Literal(String),
    /// 表达式（`CURRENT_TIMESTAMP` / `now()`），不加引号。
    Expression(String),
    /// 显式 NULL。
    Null,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GeneratedColumn {
    pub expression: String,
    pub stored: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyConstraint {
    pub name: Option<String>,
    pub columns: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Index {
    pub name: String,
    #[serde(default)]
    pub unique: bool,
    pub columns: Vec<IndexColumn>,
    pub method: Option<String>,
    pub predicate: Option<String>,
    pub comment: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexColumn {
    pub name: String,
    /// 排序方向；`None` 表示方言默认。
    pub descending: Option<bool>,
    /// 前缀长度（MySQL `col(10)`）。
    pub prefix_len: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForeignKey {
    pub name: Option<String>,
    pub columns: Vec<String>,
    pub ref_table: String,
    pub ref_namespace: Option<String>,
    pub ref_columns: Vec<String>,
    #[serde(default)]
    pub on_delete: ReferentialAction,
    #[serde(default)]
    pub on_update: ReferentialAction,
    #[serde(default)]
    pub deferrable: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ReferentialAction {
    #[default]
    NoAction,
    Restrict,
    Cascade,
    SetNull,
    SetDefault,
}

impl ReferentialAction {
    /// SQL 子句文本。`NoAction` 不写。
    pub fn sql(self) -> Option<&'static str> {
        match self {
            Self::NoAction => None,
            Self::Restrict => Some("RESTRICT"),
            Self::Cascade => Some("CASCADE"),
            Self::SetNull => Some("SET NULL"),
            Self::SetDefault => Some("SET DEFAULT"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UniqueConstraint {
    pub name: Option<String>,
    pub columns: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckConstraint {
    pub name: Option<String>,
    pub expression: String,
    #[serde(default = "default_true")]
    pub enforced: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Trigger {
    pub name: String,
    pub timing: TriggerTiming,
    pub event: TriggerEvent,
    pub body: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TriggerTiming {
    Before,
    After,
    InsteadOf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TriggerEvent {
    Insert,
    Update,
    Delete,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TableOptions {
    pub engine: Option<String>,
    pub charset: Option<String>,
    pub collation: Option<String>,
    #[serde(default)]
    pub extra: Vec<(String, String)>,
}

// ---------------------------------------------------------------- diff

/// 目标态与当前态的差。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TableDiff {
    pub columns: ColumnsDiff,
    /// 变更前的完整列定义。MySQL 的 `MODIFY COLUMN` 必须重写整列，
    /// 只凭 diff 里的改动字段会把未改的属性（默认值、NOT NULL、自增…）丢掉。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub current_columns: Vec<Column>,
    pub primary_key: Option<Change<KeyConstraint>>,
    pub indexes: ListDiff<Index>,
    pub foreign_keys: ListDiff<ForeignKey>,
    pub uniques: ListDiff<UniqueConstraint>,
    pub checks: ListDiff<CheckConstraint>,
    pub triggers: ListDiff<Trigger>,
    pub comment: Option<Change<String>>,
    pub options: TableOptionsDiff,
}

impl TableDiff {
    /// 是否没有任何变更。
    pub fn is_empty(&self) -> bool {
        self.columns.is_empty()
            && self.primary_key.is_none()
            && self.indexes.is_empty()
            && self.foreign_keys.is_empty()
            && self.uniques.is_empty()
            && self.checks.is_empty()
            && self.triggers.is_empty()
            && self.comment.is_none()
            && self.options.is_empty()
    }
}

/// 两个值之间的变化。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Change<T> {
    /// 从无到有。
    Added(T),
    /// 从有到无。
    Removed(T),
    /// 两者都有但不同。
    Changed { from: T, to: T },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ColumnsDiff {
    pub added: Vec<Column>,
    pub removed: Vec<String>,
    pub modified: Vec<ColumnModification>,
}

impl ColumnsDiff {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty() && self.modified.is_empty()
    }
}

/// 列修改按「改了哪些字段」记录，不是整个新列。
///
/// 为什么：MySQL 的 `MODIFY COLUMN` 必须写完整定义，但 PostgreSQL 的
/// `ALTER COLUMN ... TYPE` / `SET NOT NULL` / `SET DEFAULT` 是三条独立语句。
/// 只有知道改了什么，才能生成最小变更。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ColumnModification {
    pub name: String,
    pub changes: ColumnChanges,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ColumnChanges {
    pub type_name: Option<String>,
    pub not_null: Option<bool>,
    pub default: Option<Change<DefaultValue>>,
    pub comment: Option<Change<String>>,
    pub auto_increment: Option<bool>,
    pub collation: Option<Change<String>>,
}

impl ColumnChanges {
    pub fn is_empty(&self) -> bool {
        self.type_name.is_none()
            && self.not_null.is_none()
            && self.default.is_none()
            && self.comment.is_none()
            && self.auto_increment.is_none()
            && self.collation.is_none()
    }
}

/// 按名字匹配的列表 diff。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListDiff<T> {
    pub added: Vec<T>,
    pub removed: Vec<String>,
    pub modified: Vec<(String, T)>,
}

impl<T> Default for ListDiff<T> {
    fn default() -> Self {
        Self {
            added: Vec::new(),
            removed: Vec::new(),
            modified: Vec::new(),
        }
    }
}

impl<T> ListDiff<T> {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty() && self.modified.is_empty()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TableOptionsDiff {
    pub engine: Option<Change<String>>,
    pub charset: Option<Change<String>>,
    pub collation: Option<Change<String>>,
}

impl TableOptionsDiff {
    pub fn is_empty(&self) -> bool {
        self.engine.is_none() && self.charset.is_none() && self.collation.is_none()
    }
}

/// 把差应用到当前模型，得到目标模型。
///
/// SQLite 重建表需要完整的「目标态」：`TableDiff` 只记录改了什么，
/// 重建语句却要把没改的列一并写进新的 `CREATE TABLE`。
pub fn apply_diff_to_model(current: &TableModel, diff: &TableDiff) -> TableModel {
    fn apply_list<T: Clone>(
        items: &mut Vec<T>,
        list: &ListDiff<T>,
        id: impl Fn(&T) -> Option<String>,
    ) {
        items.retain(|item| match id(item) {
            Some(name) => !list.removed.contains(&name),
            None => true,
        });
        for (name, value) in &list.modified {
            if let Some(slot) = items
                .iter_mut()
                .find(|item| id(item).as_deref() == Some(name.as_str()))
            {
                *slot = value.clone();
            } else {
                items.push(value.clone());
            }
        }
        items.extend(list.added.iter().cloned());
    }

    let mut model = current.clone();

    model
        .columns
        .retain(|column| !diff.columns.removed.contains(&column.name));
    for modification in &diff.columns.modified {
        let Some(column) = model
            .columns
            .iter_mut()
            .find(|column| column.name == modification.name)
        else {
            continue;
        };
        let changes = &modification.changes;
        if let Some(type_name) = &changes.type_name {
            column.type_name = type_name.clone();
        }
        if let Some(not_null) = changes.not_null {
            column.not_null = not_null;
        }
        if let Some(auto_increment) = changes.auto_increment {
            column.auto_increment = auto_increment;
        }
        if let Some(default) = &changes.default {
            column.default = match default {
                Change::Added(value) | Change::Changed { to: value, .. } => {
                    Some(value.clone())
                }
                Change::Removed(_) => None,
            };
        }
        if let Some(comment) = &changes.comment {
            column.comment = match comment {
                Change::Added(value) | Change::Changed { to: value, .. } => {
                    Some(value.clone())
                }
                Change::Removed(_) => None,
            };
        }
        if let Some(collation) = &changes.collation {
            column.collation = match collation {
                Change::Added(value) | Change::Changed { to: value, .. } => {
                    Some(value.clone())
                }
                Change::Removed(_) => None,
            };
        }
    }
    model.columns.extend(diff.columns.added.iter().cloned());

    if let Some(change) = &diff.primary_key {
        model.primary_key = match change {
            Change::Added(key) | Change::Changed { to: key, .. } => Some(key.clone()),
            Change::Removed(_) => None,
        };
    }
    apply_list(&mut model.indexes, &diff.indexes, |index| {
        Some(index.name.clone())
    });
    apply_list(&mut model.foreign_keys, &diff.foreign_keys, |key| {
        key.name.clone()
    });
    apply_list(&mut model.uniques, &diff.uniques, |unique| {
        unique.name.clone()
    });
    apply_list(&mut model.checks, &diff.checks, |check| check.name.clone());
    apply_list(&mut model.triggers, &diff.triggers, |trigger| {
        Some(trigger.name.clone())
    });

    if let Some(change) = &diff.comment {
        model.comment = match change {
            Change::Added(value) | Change::Changed { to: value, .. } => {
                Some(value.clone())
            }
            Change::Removed(_) => None,
        };
    }
    if let Some(engine) = &diff.options.engine {
        model.options.engine = match engine {
            Change::Added(value) | Change::Changed { to: value, .. } => {
                Some(value.clone())
            }
            Change::Removed(_) => None,
        };
    }
    if let Some(charset) = &diff.options.charset {
        model.options.charset = match charset {
            Change::Added(value) | Change::Changed { to: value, .. } => {
                Some(value.clone())
            }
            Change::Removed(_) => None,
        };
    }
    if let Some(collation) = &diff.options.collation {
        model.options.collation = match collation {
            Change::Added(value) | Change::Changed { to: value, .. } => {
                Some(value.clone())
            }
            Change::Removed(_) => None,
        };
    }
    model
}

/// 计算两个模型之间的差。
pub fn diff_models(current: &TableModel, target: &TableModel) -> TableDiff {
    TableDiff {
        columns: diff_columns(&current.columns, &target.columns),
        current_columns: current.columns.clone(),
        primary_key: diff_option(&current.primary_key, &target.primary_key),
        indexes: diff_list(&current.indexes, &target.indexes, |index| {
            index.name.clone()
        }),
        foreign_keys: diff_list(&current.foreign_keys, &target.foreign_keys, |fk| {
            // 外键可能没有名字，用「本表列 + 引用表」当身份。
            fk.name
                .clone()
                .unwrap_or_else(|| format!("{}-{}", fk.columns.join(","), fk.ref_table))
        }),
        uniques: diff_list(&current.uniques, &target.uniques, |unique| {
            unique
                .name
                .clone()
                .unwrap_or_else(|| unique.columns.join(","))
        }),
        checks: diff_list(&current.checks, &target.checks, |check| {
            check
                .name
                .clone()
                .unwrap_or_else(|| check.expression.clone())
        }),
        triggers: diff_list(&current.triggers, &target.triggers, |trigger| {
            trigger.name.clone()
        }),
        comment: diff_option(&current.comment, &target.comment),
        options: TableOptionsDiff {
            engine: diff_option(&current.options.engine, &target.options.engine),
            charset: diff_option(&current.options.charset, &target.options.charset),
            collation: diff_option(&current.options.collation, &target.options.collation),
        },
    }
}

fn diff_columns(current: &[Column], target: &[Column]) -> ColumnsDiff {
    let mut out = ColumnsDiff::default();
    for column in target {
        match current.iter().find(|item| item.name == column.name) {
            None => out.added.push(column.clone()),
            Some(existing) => {
                let changes = diff_column(existing, column);
                if !changes.is_empty() {
                    out.modified.push(ColumnModification {
                        name: column.name.clone(),
                        changes,
                    });
                }
            }
        }
    }
    for column in current {
        if !target.iter().any(|item| item.name == column.name) {
            out.removed.push(column.name.clone());
        }
    }
    out
}

fn diff_column(current: &Column, target: &Column) -> ColumnChanges {
    ColumnChanges {
        type_name: (current.type_name != target.type_name).then(|| target.type_name.clone()),
        not_null: (current.not_null != target.not_null).then_some(target.not_null),
        default: diff_option(&current.default, &target.default),
        comment: diff_option(&current.comment, &target.comment),
        auto_increment: (current.auto_increment != target.auto_increment)
            .then_some(target.auto_increment),
        collation: diff_option(&current.collation, &target.collation),
    }
}

fn diff_option<T: Clone + PartialEq>(current: &Option<T>, target: &Option<T>) -> Option<Change<T>> {
    match (current, target) {
        (None, None) => None,
        (None, Some(to)) => Some(Change::Added(to.clone())),
        (Some(from), None) => Some(Change::Removed(from.clone())),
        (Some(from), Some(to)) if from == to => None,
        (Some(from), Some(to)) => Some(Change::Changed {
            from: from.clone(),
            to: to.clone(),
        }),
    }
}

fn diff_list<T, F>(current: &[T], target: &[T], key: F) -> ListDiff<T>
where
    T: Clone + PartialEq,
    F: Fn(&T) -> String,
{
    let mut out = ListDiff::default();
    for item in target {
        let id = key(item);
        match current.iter().find(|existing| key(existing) == id) {
            None => out.added.push(item.clone()),
            Some(existing) if existing != item => out.modified.push((id, item.clone())),
            Some(_) => {}
        }
    }
    for item in current {
        let id = key(item);
        if !target.iter().any(|candidate| key(candidate) == id) {
            out.removed.push(id);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> TableModel {
        TableModel {
            name: String::from("users"),
            columns: vec![
                Column::new("id", "int"),
                Column::new("name", "varchar(50)"),
            ],
            primary_key: Some(KeyConstraint {
                name: None,
                columns: vec![String::from("id")],
            }),
            ..TableModel::default()
        }
    }

    #[test]
    fn identical_models_have_empty_diff() {
        let model = base();
        assert!(diff_models(&model, &model).is_empty());
    }

    #[test]
    fn added_column_is_detected() {
        let current = base();
        let mut target = base();
        target.columns.push(Column::new("email", "varchar(255)"));
        let diff = diff_models(&current, &target);
        assert_eq!(diff.columns.added.len(), 1);
        assert_eq!(diff.columns.added[0].name, "email");
        assert!(diff.columns.removed.is_empty());
    }

    #[test]
    fn removed_column_is_detected() {
        let current = base();
        let mut target = base();
        target.columns.retain(|column| column.name != "name");
        let diff = diff_models(&current, &target);
        assert_eq!(diff.columns.removed, vec![String::from("name")]);
    }

    #[test]
    fn modified_column_records_only_changed_fields() {
        let current = base();
        let mut target = base();
        target.columns[1].type_name = String::from("varchar(255)");
        let diff = diff_models(&current, &target);
        assert_eq!(diff.columns.modified.len(), 1);
        let changes = &diff.columns.modified[0].changes;
        assert_eq!(changes.type_name.as_deref(), Some("varchar(255)"));
        // 没改的字段不该出现
        assert!(changes.not_null.is_none());
        assert!(changes.default.is_none());
    }

    #[test]
    fn added_index_is_detected() {
        let current = base();
        let mut target = base();
        target.indexes.push(Index {
            name: String::from("idx_name"),
            unique: false,
            columns: vec![IndexColumn {
                name: String::from("name"),
                descending: None,
                prefix_len: None,
            }],
            method: None,
            predicate: None,
            comment: None,
        });
        let diff = diff_models(&current, &target);
        assert_eq!(diff.indexes.added.len(), 1);
    }

    #[test]
    fn primary_key_change_is_detected() {
        let current = base();
        let mut target = base();
        target.primary_key = Some(KeyConstraint {
            name: None,
            columns: vec![String::from("id"), String::from("name")],
        });
        let diff = diff_models(&current, &target);
        assert!(matches!(diff.primary_key, Some(Change::Changed { .. })));
    }

    #[test]
    fn removing_primary_key_is_a_removal() {
        let current = base();
        let mut target = base();
        target.primary_key = None;
        let diff = diff_models(&current, &target);
        assert!(matches!(diff.primary_key, Some(Change::Removed(_))));
    }

    #[test]
    fn foreign_key_identity_falls_back_to_columns() {
        let current = base();
        let mut target = base();
        target.foreign_keys.push(ForeignKey {
            name: None,
            columns: vec![String::from("owner_id")],
            ref_table: String::from("users"),
            ref_namespace: None,
            ref_columns: vec![String::from("id")],
            on_delete: ReferentialAction::Cascade,
            on_update: ReferentialAction::NoAction,
            deferrable: false,
        });
        let diff = diff_models(&current, &target);
        assert_eq!(diff.foreign_keys.added.len(), 1);
    }

    #[test]
    fn empty_diff_reports_empty() {
        assert!(TableDiff::default().is_empty());
    }
}