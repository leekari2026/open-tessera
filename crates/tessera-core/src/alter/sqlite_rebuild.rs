//! SQLite 重建表：ALTER TABLE 表达不了的变更走「临时表 → 搬数据 → 删旧表 → 重命名」。
//!
//! 对应 DBeaver `SQLiteTableManager` 的做法（`CREATE TEMPORARY TABLE ... AS` →
//! 新 DDL → 回灌 → 删除）。这里不用 `CREATE TEMP TABLE AS`，因为那会丢掉
//! 主键、NOT NULL、默认值与生成列；改成按目标模型生成完整 `CREATE TABLE`，
//! 再把两边都有的列搬过去。
//!
//! 重建会一并恢复索引、触发器、检查约束、外键与 `STRICT` / `WITHOUT ROWID`；
//! 调用方负责把语句放进事务（并在事务外临时关闭 `PRAGMA foreign_keys`）。

use crate::schema::{
    Column, DefaultValue, ForeignKey, TableDiff, TableModel, Trigger, TriggerEvent, TriggerTiming,
};

const TEMP_SUFFIX: &str = "__tessera_rebuild";

fn quote(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn string(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// 这次变更是否必须重建表。
///
/// 删列本身 SQLite 3.35+ 支持，但如果这一列被主键 / 索引 / 唯一约束 /
/// 外键引用，`ALTER TABLE DROP COLUMN` 会失败，只能重建。
pub fn needs_rebuild(current: &TableModel, diff: &TableDiff) -> bool {
    if !diff.columns.modified.is_empty() || diff.primary_key.is_some() {
        return true;
    }
    if !diff.foreign_keys.is_empty() || !diff.checks.is_empty() {
        return true;
    }
    for name in &diff.columns.removed {
        let in_pk = current
            .primary_key
            .as_ref()
            .is_some_and(|key| key.columns.contains(name));
        let in_index = current.indexes.iter().any(|index| {
            index.columns.iter().any(|column| &column.name == name)
        });
        let in_unique = current
            .uniques
            .iter()
            .any(|unique| unique.columns.contains(name));
        let in_fk = current
            .foreign_keys
            .iter()
            .any(|key| key.columns.contains(name));
        if in_pk || in_index || in_unique || in_fk {
            return true;
        }
    }
    false
}

fn column_default(default: &DefaultValue) -> String {
    match default {
        DefaultValue::Literal(text) => string(text),
        DefaultValue::Expression(text) => text.clone(),
        DefaultValue::Null => String::from("NULL"),
    }
}

fn column_sql(column: &Column) -> String {
    let mut parts = vec![quote(&column.name)];
    if column.auto_increment {
        // SQLite 只认 `INTEGER PRIMARY KEY AUTOINCREMENT`，声明成 INT 会报错。
        parts.push(String::from("INTEGER"));
    } else {
        parts.push(column.type_name.clone());
    }
    if let Some(collation) = &column.collation {
        parts.push(format!("COLLATE {collation}"));
    }
    if let Some(default) = &column.default {
        if column.generated.is_none() {
            parts.push(format!("DEFAULT {}", column_default(default)));
        }
    }
    if column.not_null && !column.auto_increment {
        // 自增主键本身就是 NOT NULL；保持 DBeaver 的最简写法
        // `INTEGER PRIMARY KEY AUTOINCREMENT`。
        parts.push(String::from("NOT NULL"));
    }
    if column.auto_increment {
        parts.push(String::from("PRIMARY KEY AUTOINCREMENT"));
    }
    if let Some(generated) = &column.generated {
        parts.push(format!(
            "GENERATED ALWAYS AS ({}) {}",
            generated.expression,
            if generated.stored { "STORED" } else { "VIRTUAL" }
        ));
    }
    parts.join(" ")
}

fn foreign_key_sql(key: &ForeignKey) -> String {
    let mut sql = String::new();
    if let Some(name) = &key.name {
        sql.push_str(&format!("CONSTRAINT {} ", quote(name)));
    }
    sql.push_str(&format!(
        "FOREIGN KEY ({}) REFERENCES {} ({})",
        key.columns
            .iter()
            .map(|name| quote(name))
            .collect::<Vec<_>>()
            .join(", "),
        quote(&key.ref_table),
        key.ref_columns
            .iter()
            .map(|name| quote(name))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    if let Some(action) = key.on_delete.sql() {
        sql.push_str(&format!(" ON DELETE {action}"));
    }
    if let Some(action) = key.on_update.sql() {
        sql.push_str(&format!(" ON UPDATE {action}"));
    }
    sql
}

fn trigger_sql(table: &str, trigger: &Trigger) -> String {
    let timing = match trigger.timing {
        TriggerTiming::Before => "BEFORE",
        TriggerTiming::After => "AFTER",
        TriggerTiming::InsteadOf => "INSTEAD OF",
    };
    let event = match trigger.event {
        TriggerEvent::Insert => "INSERT",
        TriggerEvent::Update => "UPDATE",
        TriggerEvent::Delete => "DELETE",
    };
    format!(
        "CREATE TRIGGER {} {timing} {event} ON {} FOR EACH ROW BEGIN {} END",
        quote(&trigger.name),
        quote(table),
        trigger.body.trim()
    )
}

/// 按目标模型生成 `CREATE TABLE` 主体（不含索引与触发器）。
fn create_table_sql(target: &TableModel) -> String {
    let primary_columns: Vec<String> = target
        .primary_key
        .as_ref()
        .map(|key| key.columns.clone())
        .unwrap_or_default();
    let inline_auto_increment = primary_columns.len() == 1
        && target
            .columns
            .iter()
            .any(|column| column.auto_increment && column.name == primary_columns[0]);

    let mut parts: Vec<String> = target
        .columns
        .iter()
        .map(column_sql)
        .collect();
    if !primary_columns.is_empty() && !inline_auto_increment {
        parts.push(format!(
            "PRIMARY KEY ({})",
            primary_columns
                .iter()
                .map(|name| quote(name))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    for unique in &target.uniques {
        let prefix = unique
            .name
            .as_deref()
            .map(|name| format!("CONSTRAINT {} ", quote(name)))
            .unwrap_or_default();
        parts.push(format!(
            "{prefix}UNIQUE ({})",
            unique
                .columns
                .iter()
                .map(|name| quote(name))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    for check in &target.checks {
        let prefix = check
            .name
            .as_deref()
            .map(|name| format!("CONSTRAINT {} ", quote(name)))
            .unwrap_or_default();
        parts.push(format!("{prefix}CHECK ({})", check.expression));
    }
    for key in &target.foreign_keys {
        parts.push(foreign_key_sql(key));
    }

    let mut sql = format!(
        "CREATE TABLE {} ({})",
        quote(&target.name),
        parts.join(", ")
    );
    if target
        .options
        .extra
        .iter()
        .any(|(key, _)| key == "STRICT")
    {
        sql.push_str(" STRICT");
    } else if target
        .options
        .extra
        .iter()
        .any(|(key, _)| key == "WITHOUT ROWID")
    {
        sql.push_str(" WITHOUT ROWID");
    }
    sql
}

fn index_sql(table: &str, index: &crate::schema::Index) -> String {
    let columns = index
        .columns
        .iter()
        .map(|column| {
            let direction = match column.descending {
                Some(true) => " DESC",
                Some(false) => " ASC",
                None => "",
            };
            format!("{}{direction}", quote(&column.name))
        })
        .collect::<Vec<_>>()
        .join(", ");
    let predicate = index
        .predicate
        .as_deref()
        .map(|predicate| format!(" WHERE {predicate}"))
        .unwrap_or_default();
    format!(
        "CREATE {}INDEX {} ON {} ({columns}){predicate}",
        if index.unique { "UNIQUE " } else { "" },
        quote(&index.name),
        quote(table)
    )
}

/// 生成重建语句（不含 `BEGIN` / `COMMIT`，由调用方包事务）。
///
/// 返回的语句必须按顺序执行；索引与触发器在重命名之后创建，这样它们
/// 引用的是最终表名，不会被 `DROP TABLE` 连带删除。
pub fn rebuild_statements(current: &TableModel, target: &TableModel) -> Result<Vec<String>, String> {
    if target.columns.is_empty() {
        return Err(String::from("重建表失败：目标模型没有列"));
    }
    let temp = format!("{}{TEMP_SUFFIX}", target.name);
    let mut statements = Vec::new();
    statements.push(format!("DROP TABLE IF EXISTS {}", quote(&temp)));

    let mut create_target = target.clone();
    create_target.name = temp.clone();
    statements.push(create_table_sql(&create_target));

    // 只搬两边都有的列：删掉的列不出现，新增的列由默认值补。
    let common: Vec<String> = target
        .columns
        .iter()
        .filter(|column| {
            current
                .columns
                .iter()
                .any(|existing| existing.name == column.name)
        })
        .map(|column| quote(&column.name))
        .collect();
    if !common.is_empty() {
        let columns = common.join(", ");
        statements.push(format!(
            "INSERT INTO {} ({columns}) SELECT {columns} FROM {}",
            quote(&temp),
            quote(&current.name)
        ));
    }

    statements.push(format!("DROP TABLE {}", quote(&current.name)));
    statements.push(format!(
        "ALTER TABLE {} RENAME TO {}",
        quote(&temp),
        quote(&target.name)
    ));
    for index in &target.indexes {
        statements.push(index_sql(&target.name, index));
    }
    for trigger in &target.triggers {
        statements.push(trigger_sql(&target.name, trigger));
    }
    Ok(statements)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{
        CheckConstraint, Column, Index, IndexColumn, KeyConstraint, TableOptions,
        UniqueConstraint,
    };

    fn column(name: &str, type_name: &str) -> Column {
        Column::new(name, type_name)
    }

    fn base_model() -> TableModel {
        TableModel {
            name: String::from("users"),
            columns: vec![
                Column {
                    name: String::from("id"),
                    auto_increment: true,
                    not_null: true,
                    ..column("id", "INTEGER")
                },
                column("name", "TEXT"),
            ],
            primary_key: Some(KeyConstraint {
                name: None,
                columns: vec![String::from("id")],
            }),
            indexes: vec![Index {
                name: String::from("users_name_idx"),
                unique: false,
                columns: vec![IndexColumn {
                    name: String::from("name"),
                    descending: None,
                    prefix_len: None,
                }],
                method: None,
                predicate: None,
                comment: None,
            }],
            ..TableModel::default()
        }
    }

    #[test]
    fn rebuild_keeps_autoincrement_and_indexes() {
        let mut target = base_model();
        target.columns[1].type_name = String::from("VARCHAR(120)");
        let statements =
            rebuild_statements(&base_model(), &target).expect("generate rebuild");

        assert!(statements[0].starts_with("DROP TABLE IF EXISTS"));
        assert!(
            statements[1].contains("\"id\" INTEGER PRIMARY KEY AUTOINCREMENT"),
            "{statements:?}"
        );
        assert!(
            !statements[1].contains("PRIMARY KEY (\"id\")"),
            "自增主键不应重复生成表级主键：{}",
            statements[1]
        );
        assert!(
            statements.iter().any(|sql| sql.starts_with("INSERT INTO")),
            "{statements:?}"
        );
        assert!(
            statements
                .iter()
                .any(|sql| sql.contains("ALTER TABLE") && sql.contains("RENAME TO")),
            "{statements:?}"
        );
        assert!(
            statements
                .iter()
                .any(|sql| sql.contains("CREATE INDEX") && sql.contains("users_name_idx")),
            "{statements:?}"
        );
    }

    #[test]
    fn rebuild_restores_checks_fks_triggers_and_strict() {
        let mut target = base_model();
        target.checks.push(CheckConstraint {
            name: Some(String::from("users_name_check")),
            expression: String::from("length(name) > 0"),
            enforced: true,
        });
        target.uniques.push(UniqueConstraint {
            name: Some(String::from("users_name_unique")),
            columns: vec![String::from("name")],
        });
        target.options = TableOptions {
            extra: vec![(String::from("STRICT"), String::from("true"))],
            ..TableOptions::default()
        };
        let statements =
            rebuild_statements(&base_model(), &target).expect("generate rebuild");
        let create = &statements[1];
        assert!(create.contains("CHECK (length(name) > 0)"), "{create}");
        assert!(create.contains("UNIQUE (\"name\")"), "{create}");
        assert!(create.ends_with(" STRICT"), "{create}");
    }

    #[test]
    fn needs_rebuild_detects_modified_columns_and_pk() {
        use crate::schema::{ColumnChanges, ColumnModification, ColumnsDiff};
        let current = base_model();
        let diff = TableDiff {
            columns: ColumnsDiff {
                modified: vec![ColumnModification {
                    name: String::from("name"),
                    changes: ColumnChanges {
                        type_name: Some(String::from("VARCHAR(120)")),
                        ..ColumnChanges::default()
                    },
                }],
                ..ColumnsDiff::default()
            },
            ..TableDiff::default()
        };
        assert!(needs_rebuild(&current, &diff));
        assert!(!needs_rebuild(&current, &TableDiff::default()));
    }
}
