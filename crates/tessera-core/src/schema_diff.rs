//! 结构对比：两个 schema 的差异与迁移脚本。
//!
//! 复用 [`TableDiff`]：对比就是「把两个 `TableModel` 相减」，
//! 迁移脚本就是「把 diff 交给 `AlterApplier`」。
//!
//! **只在同方言之间对比**。`int(11) unsigned` 与 `integer` 无法可靠判断
//! 是否等价，跨方言对比会产出大量假差异，比不做更糟。

use serde::{Deserialize, Serialize};

use crate::alter::AlterApplier;
use crate::schema::{diff_models, TableDiff, TableModel};

/// 两个 schema 之间的差异。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SchemaDiff {
    /// 目标有、源没有的表。
    pub added_tables: Vec<TableModel>,
    /// 源有、目标没有的表。
    pub removed_tables: Vec<String>,
    /// 两边都有但结构不同的表。
    pub modified_tables: Vec<TableChange>,
}

impl SchemaDiff {
    /// 是否完全一致。
    pub fn is_empty(&self) -> bool {
        self.added_tables.is_empty()
            && self.removed_tables.is_empty()
            && self.modified_tables.is_empty()
    }

    /// 变更的表数量。
    pub fn changed_count(&self) -> usize {
        self.added_tables.len() + self.removed_tables.len() + self.modified_tables.len()
    }
}

/// 一张表的变化。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TableChange {
    pub table: String,
    pub diff: TableDiff,
}

/// 对比两个 schema。
///
/// `current` 是源（要改的那边），`target` 是目标（想变成的样子）。
pub fn diff_schemas(current: &[TableModel], target: &[TableModel]) -> SchemaDiff {
    let mut out = SchemaDiff::default();

    for table in target {
        match current.iter().find(|item| item.name == table.name) {
            None => out.added_tables.push(table.clone()),
            Some(existing) => {
                let diff = diff_models(existing, table);
                if !diff.is_empty() {
                    out.modified_tables.push(TableChange {
                        table: table.name.clone(),
                        diff,
                    });
                }
            }
        }
    }
    for table in current {
        if !target.iter().any(|item| item.name == table.name) {
            out.removed_tables.push(table.name.clone());
        }
    }
    out
}

/// 一条迁移语句。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlannedStatement {
    /// 所属的表（新增/删除表时为空）。
    pub table: Option<String>,
    /// 语句阶段，用于分组展示。
    pub phase: String,
    pub sql: String,
}

/// 迁移计划：按依赖顺序排好的语句。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrationPlan {
    pub statements: Vec<PlannedStatement>,
    /// 生成过程中遇到的问题（某张表的变更无法表达）。
    pub problems: Vec<String>,
}

impl MigrationPlan {
    pub fn is_empty(&self) -> bool {
        self.statements.is_empty()
    }
}

/// 把 schema diff 翻译成迁移脚本。
///
/// 顺序：建表 → 改表（含加索引）→ 加外键 → 删表。
/// 删表放最后，因为它可能被前面的外键引用。
pub fn plan_migration(diff: &SchemaDiff, applier: &dyn AlterApplier) -> MigrationPlan {
    let mut plan = MigrationPlan::default();

    // 1. 建表。SQLite 不支持建表后加外键，外键必须内联；
    //    其余方言先建表，最后统一加外键（避免跨表引用顺序问题）。
    let inline_foreign_keys = applier.dialect() == "sqlite";
    for table in &diff.added_tables {
        match crate::alter::create::create_table_statements(applier, table, inline_foreign_keys) {
            Ok(statements) => {
                for sql in statements {
                    plan.statements.push(PlannedStatement {
                        table: Some(table.name.clone()),
                        phase: String::from("建表"),
                        sql,
                    });
                }
            }
            Err(reason) => plan.problems.push(format!("{}：{reason}", table.name)),
        }
    }
    if applier.support().add_foreign_key {
        for table in &diff.added_tables {
            for fk in &table.foreign_keys {
                plan.statements.push(PlannedStatement {
                    table: Some(table.name.clone()),
                    phase: String::from("新增外键"),
                    sql: crate::alter::create::foreign_key_alter(
                        applier,
                        table.namespace.as_deref(),
                        &table.name,
                        fk,
                    ),
                });
            }
        }
    } else if !inline_foreign_keys {
        for table in &diff.added_tables {
            if !table.foreign_keys.is_empty() {
                plan.problems
                    .push(format!("{}：{} 不支持外键", table.name, applier.dialect()));
            }
        }
    }

    // 2. 改表。每张表内部按阶段排序，表之间按名字排（稳定输出）。
    let mut changes = diff.modified_tables.clone();
    changes.sort_by(|a, b| a.table.cmp(&b.table));
    for change in &changes {
        match applier.apply(&change.table, &change.diff) {
            Ok(statements) => {
                for statement in statements {
                    plan.statements.push(PlannedStatement {
                        table: Some(change.table.clone()),
                        phase: statement.phase.label().to_string(),
                        sql: statement.sql,
                    });
                }
            }
            Err(reason) => plan
                .problems
                .push(format!("{}：{reason}", change.table)),
        }
    }

    // 3. 删表放最后。
    for table in &diff.removed_tables {
        plan.statements.push(PlannedStatement {
            table: Some(table.clone()),
            phase: String::from("删除表"),
            sql: format!("DROP TABLE {}", applier.quote(table)),
        });
    }

    plan
}

/// 把迁移计划渲染成可直接执行的脚本。
pub fn render_script(plan: &MigrationPlan) -> String {
    let mut out = String::new();
    if !plan.problems.is_empty() {
        out.push_str("-- 以下变更无法自动生成，需要手工处理：\n");
        for problem in &plan.problems {
            out.push_str(&format!("--   {problem}\n"));
        }
        out.push('\n');
    }
    let mut last_table: Option<&str> = None;
    for statement in &plan.statements {
        let table = statement.table.as_deref();
        if table != last_table {
            if let Some(name) = table {
                out.push_str(&format!("\n-- {name}\n"));
            }
            last_table = table;
        }
        out.push_str(&format!("{};\n", statement.sql));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alter::MySqlApplier;
    use crate::schema::{Column, Index, IndexColumn};

    fn table(name: &str, columns: Vec<Column>) -> TableModel {
        TableModel {
            name: name.to_string(),
            columns,
            ..TableModel::default()
        }
    }

    #[test]
    fn identical_schemas_have_no_diff() {
        let a = vec![table("users", vec![Column::new("id", "int")])];
        let diff = diff_schemas(&a, &a);
        assert!(diff.is_empty());
    }

    #[test]
    fn detects_added_table() {
        let current = vec![table("users", vec![Column::new("id", "int")])];
        let target = vec![
            table("users", vec![Column::new("id", "int")]),
            table("orders", vec![Column::new("id", "int")]),
        ];
        let diff = diff_schemas(&current, &target);
        assert_eq!(diff.added_tables.len(), 1);
        assert_eq!(diff.added_tables[0].name, "orders");
    }

    #[test]
    fn detects_removed_table() {
        let current = vec![
            table("users", vec![Column::new("id", "int")]),
            table("legacy", vec![Column::new("id", "int")]),
        ];
        let target = vec![table("users", vec![Column::new("id", "int")])];
        let diff = diff_schemas(&current, &target);
        assert_eq!(diff.removed_tables, vec![String::from("legacy")]);
    }

    #[test]
    fn detects_column_change() {
        let current = vec![table("users", vec![Column::new("name", "varchar(50)")])];
        let target = vec![table("users", vec![Column::new("name", "varchar(255)")])];
        let diff = diff_schemas(&current, &target);
        assert_eq!(diff.modified_tables.len(), 1);
        assert_eq!(diff.modified_tables[0].diff.columns.modified.len(), 1);
    }

    #[test]
    fn migration_plan_orders_create_before_drop() {
        let current = vec![table("old_table", vec![Column::new("id", "int")])];
        let target = vec![table("new_table", vec![Column::new("id", "int")])];
        let diff = diff_schemas(&current, &target);
        let plan = plan_migration(&diff, &MySqlApplier);

        assert_eq!(plan.statements.len(), 2);
        assert!(plan.statements[0].sql.starts_with("CREATE TABLE"));
        assert!(plan.statements[1].sql.starts_with("DROP TABLE"));
    }

    #[test]
    fn migration_plan_includes_index_changes() {
        let current = vec![table("users", vec![Column::new("name", "varchar(50)")])];
        let mut target_table = table("users", vec![Column::new("name", "varchar(50)")]);
        target_table.indexes.push(Index {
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
        let diff = diff_schemas(&current, &[target_table]);
        let plan = plan_migration(&diff, &MySqlApplier);
        assert!(plan
            .statements
            .iter()
            .any(|statement| statement.sql.contains("idx_name")));
    }

    #[test]
    fn render_script_groups_by_table() {
        let current = vec![table("a", vec![Column::new("x", "int")])];
        let target = vec![table("a", vec![Column::new("x", "bigint")])];
        let diff = diff_schemas(&current, &target);
        let plan = plan_migration(&diff, &MySqlApplier);
        let script = render_script(&plan);
        assert!(script.contains("-- a"), "{script}");
        assert!(script.contains("ALTER TABLE"), "{script}");
    }

    #[test]
    fn unsupported_changes_become_problems() {
        use crate::alter::SqliteApplier;
        use crate::schema::{ColumnChanges, ColumnModification, ColumnsDiff};
        let current = vec![table("t", vec![Column::new("a", "int")])];
        let mut target = vec![table("t", vec![Column::new("a", "bigint")])];
        // 显式构造一个 SQLite 不支持的列类型变更
        target[0].columns[0].type_name = String::from("bigint");
        let diff = diff_schemas(&current, &target);
        let plan = plan_migration(&diff, &SqliteApplier);
        assert!(!plan.problems.is_empty(), "{:?}", plan.statements);
        let _ = (ColumnChanges::default(), ColumnModification {
            name: String::new(),
            changes: ColumnChanges::default(),
        }, ColumnsDiff::default());
    }

    #[test]
    fn migration_create_table_includes_keys_defaults_and_indexes() {
        use crate::schema::{DefaultValue, KeyConstraint};
        let mut target = table(
            "users",
            vec![
                Column {
                    name: String::from("id"),
                    type_name: String::from("int"),
                    not_null: true,
                    ..Column::new("id", "int")
                },
                Column {
                    name: String::from("name"),
                    type_name: String::from("varchar(50)"),
                    default: Some(DefaultValue::Literal(String::from("x"))),
                    ..Column::new("name", "varchar(50)")
                },
            ],
        );
        target.primary_key = Some(KeyConstraint {
            name: None,
            columns: vec![String::from("id")],
        });
        target.indexes.push(Index {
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
        });
        let diff = diff_schemas(&[], &[target]);
        let plan = plan_migration(&diff, &MySqlApplier);
        let script = render_script(&plan);
        assert!(script.contains("PRIMARY KEY"), "{script}");
        assert!(script.contains("DEFAULT 'x'"), "{script}");
        assert!(script.contains("users_name_idx"), "{script}");
    }

    #[test]
    fn sqlite_inlines_foreign_keys_into_create_table() {
        use crate::alter::SqliteApplier;
        use crate::schema::ForeignKey;
        let mut target = table("orders", vec![Column::new("user_id", "int")]);
        target.foreign_keys.push(ForeignKey {
            name: Some(String::from("orders_user_fk")),
            columns: vec![String::from("user_id")],
            ref_table: String::from("users"),
            ref_namespace: None,
            ref_columns: vec![String::from("id")],
            on_delete: crate::schema::ReferentialAction::Cascade,
            on_update: crate::schema::ReferentialAction::NoAction,
            deferrable: false,
        });
        let diff = diff_schemas(&[], &[target]);
        let plan = plan_migration(&diff, &SqliteApplier);
        let script = render_script(&plan);
        assert!(script.contains("FOREIGN KEY (\"user_id\")"), "{script}");
        assert!(!script.contains("ALTER TABLE"), "{script}");
    }

    #[test]
    fn empty_plan_renders_empty_script() {
        let plan = MigrationPlan::default();
        assert!(render_script(&plan).is_empty());
    }
}
