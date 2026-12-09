//! 结构变更的 SQL 生成。
//!
//! 把 [`TableDiff`] 翻译成有序的语句列表。顺序不是随便定的：
//! 删约束必须在删列之前，否则数据库会拒绝；加外键必须在加表之后，
//! 否则引用的目标还不存在。
//!
//! 各方言的差异收在 [`AlterSupport`] 里，生成逻辑共用一份骨架，
//! 只有真正不同的地方才分叉。

pub mod create;
pub mod dialects;
pub mod sqlite_rebuild;

use crate::schema::{Column, DefaultValue, Index, ReferentialAction, TableDiff};

pub use dialects::{ClickHouseApplier, MySqlApplier, PostgresApplier, SqliteApplier};

/// 语句在变更序列里的阶段。顺序固定，见 [`AlterApplier::apply`]。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum AlterPhase {
    /// 删外键、索引、唯一、检查、主键。
    DropConstraints = 0,
    /// 删列。
    DropColumns = 1,
    /// 改列（类型 / 非空 / 默认值 / 注释 / 自增）。
    ModifyColumns = 2,
    /// 加列。
    AddColumns = 3,
    /// 加主键。
    AddPrimaryKey = 4,
    /// 加索引与唯一约束。
    AddIndexes = 5,
    /// 加检查约束。
    AddChecks = 6,
    /// 加外键。
    AddForeignKeys = 7,
    /// 表选项（注释、引擎、字符集）。
    TableOptions = 8,
    /// SQLite 重建表（临时表 → 搬数据 → 删旧表 → 重命名）。
    RebuildTable = 9,
}

impl AlterPhase {
    /// 给 UI 显示的中文阶段名。
    pub fn label(self) -> &'static str {
        match self {
            Self::DropConstraints => "删除约束",
            Self::DropColumns => "删除列",
            Self::ModifyColumns => "修改列",
            Self::AddColumns => "新增列",
            Self::AddPrimaryKey => "新增主键",
            Self::AddIndexes => "新增索引",
            Self::AddChecks => "新增检查约束",
            Self::AddForeignKeys => "新增外键",
            Self::TableOptions => "表选项",
            Self::RebuildTable => "重建表",
        }
    }
}

/// 一条待执行的语句。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlterStatement {
    pub phase: AlterPhase,
    pub sql: String,
}

/// 方言能力声明。设计器按它裁剪可编辑项，而不是让用户改完才报错。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AlterSupport {
    pub add_column: bool,
    pub modify_column_type: bool,
    pub modify_column_null: bool,
    pub modify_column_default: bool,
    pub drop_column: bool,
    pub rename_column: bool,
    pub add_index: bool,
    pub drop_index: bool,
    pub add_unique: bool,
    pub drop_unique: bool,
    pub add_foreign_key: bool,
    pub drop_foreign_key: bool,
    pub add_check: bool,
    pub drop_check: bool,
    pub modify_primary_key: bool,
    pub add_trigger: bool,
    pub column_comment: bool,
    /// 能否在一个 `ALTER TABLE` 里做多项（MySQL 可以，其余基本不行）。
    pub combine_statements: bool,
    /// 改类型是否需要 `USING` 子句（PostgreSQL）。
    pub type_change_needs_using: bool,
    /// 是否必须重建表才能完成大部分变更（SQLite）。
    pub requires_table_rebuild: bool,
}

impl AlterSupport {
    /// MySQL：全套支持，能合并成一条。
    pub const MYSQL: Self = Self {
        add_column: true,
        modify_column_type: true,
        modify_column_null: true,
        modify_column_default: true,
        drop_column: true,
        rename_column: true,
        add_index: true,
        drop_index: true,
        add_unique: true,
        drop_unique: true,
        add_foreign_key: true,
        drop_foreign_key: true,
        add_check: true,
        drop_check: true,
        modify_primary_key: true,
        add_trigger: true,
        column_comment: true,
        combine_statements: true,
        type_change_needs_using: false,
        requires_table_rebuild: false,
    };

    /// PostgreSQL：全部支持，但要拆成多条，改类型可带 `USING`。
    pub const POSTGRES: Self = Self {
        combine_statements: false,
        type_change_needs_using: true,
        ..Self::MYSQL
    };

    /// SQLite：只能加列、删列、改名；其余要重建表。
    pub const SQLITE: Self = Self {
        add_column: true,
        modify_column_type: false,
        modify_column_null: false,
        modify_column_default: false,
        drop_column: true,
        rename_column: true,
        add_index: true,
        drop_index: true,
        add_unique: true,
        drop_unique: true,
        add_foreign_key: false,
        drop_foreign_key: false,
        add_check: false,
        drop_check: false,
        modify_primary_key: false,
        add_trigger: true,
        column_comment: false,
        combine_statements: false,
        type_change_needs_using: false,
        requires_table_rebuild: true,
    };

    /// ClickHouse：能加改删列，不能改主键。
    pub const CLICKHOUSE: Self = Self {
        add_column: true,
        modify_column_type: true,
        modify_column_null: true,
        modify_column_default: true,
        drop_column: true,
        rename_column: true,
        add_index: false,
        drop_index: false,
        add_unique: false,
        drop_unique: false,
        add_foreign_key: false,
        drop_foreign_key: false,
        add_check: true,
        drop_check: true,
        modify_primary_key: false,
        add_trigger: false,
        column_comment: true,
        combine_statements: false,
        type_change_needs_using: false,
        requires_table_rebuild: false,
    };

    /// 这项变更该不该拒绝。
    pub fn check(&self, diff: &TableDiff) -> Result<(), Vec<UnsupportedChange>> {
        let mut unsupported = Vec::new();
        let mut push = |item: &str, reason: &str| {
            unsupported.push(UnsupportedChange {
                item: item.to_string(),
                reason: reason.to_string(),
            });
        };

        if !self.add_column && !diff.columns.added.is_empty() {
            push("新增列", "该方言不支持新增列");
        }
        if !self.drop_column && !diff.columns.removed.is_empty() {
            push("删除列", "该方言不支持删除列");
        }
        for modification in &diff.columns.modified {
            let c = &modification.changes;
            if c.type_name.is_some() && !self.modify_column_type {
                push(&format!("列 {} 的类型", modification.name), "该方言不支持修改列类型");
            }
            if c.not_null.is_some() && !self.modify_column_null {
                push(&format!("列 {} 的非空约束", modification.name), "该方言不支持修改非空约束");
            }
            if c.default.is_some() && !self.modify_column_default {
                push(&format!("列 {} 的默认值", modification.name), "该方言不支持修改默认值");
            }
            if c.comment.is_some() && !self.column_comment {
                push(&format!("列 {} 的注释", modification.name), "该方言不支持列注释");
            }
        }
        if !self.add_index && !diff.indexes.added.is_empty() {
            push("新增索引", "该方言不支持新增索引");
        }
        if !self.drop_index && !diff.indexes.removed.is_empty() {
            push("删除索引", "该方言不支持删除索引");
        }
        if !self.add_unique && !diff.uniques.added.is_empty() {
            push("新增唯一约束", "该方言不支持唯一约束");
        }
        if !self.drop_unique && !diff.uniques.removed.is_empty() {
            push("删除唯一约束", "该方言不支持删除唯一约束");
        }
        if !self.add_foreign_key && !diff.foreign_keys.added.is_empty() {
            push("新增外键", "该方言不支持新增外键");
        }
        if !self.drop_foreign_key && !diff.foreign_keys.removed.is_empty() {
            push("删除外键", "该方言不支持删除外键");
        }
        if !self.add_check && !diff.checks.added.is_empty() {
            push("新增检查约束", "该方言不支持检查约束");
        }
        if !self.modify_primary_key && diff.primary_key.is_some() {
            push("主键", "该方言不支持修改主键");
        }
        if !self.add_trigger && !diff.triggers.added.is_empty() {
            push("新增触发器", "该方言不支持新增触发器");
        }
        // 原地修改这些对象在各驱动里都要「删旧 + 建新」，生成器目前只处理
        // added/removed。宁可明确报错，也不能让「保存成功但什么都没改」发生。
        for (name, _) in &diff.indexes.modified {
            push(
                &format!("索引 {name}"),
                "暂不支持原地修改，请先删除再新建",
            );
        }
        for (name, _) in &diff.uniques.modified {
            push(
                &format!("唯一约束 {name}"),
                "暂不支持原地修改，请先删除再新建",
            );
        }
        for (name, _) in &diff.foreign_keys.modified {
            push(
                &format!("外键 {name}"),
                "暂不支持原地修改，请先删除再新建",
            );
        }
        for (name, _) in &diff.checks.modified {
            push(
                &format!("检查约束 {name}"),
                "暂不支持原地修改，请先删除再新建",
            );
        }
        for (name, _) in &diff.triggers.modified {
            push(
                &format!("触发器 {name}"),
                "暂不支持原地修改，请先删除再新建",
            );
        }

        if unsupported.is_empty() {
            Ok(())
        } else {
            Err(unsupported)
        }
    }
}

/// 按驱动名取对应的 ALTER 生成器。
pub fn applier_for(driver: &str) -> Option<Box<dyn AlterApplier>> {
    match driver {
        "mysql" => Some(Box::new(dialects::MySqlApplier)),
        "postgres" => Some(Box::new(dialects::PostgresApplier)),
        "sqlite" => Some(Box::new(dialects::SqliteApplier)),
        "clickhouse" => Some(Box::new(dialects::ClickHouseApplier)),
        _ => None,
    }
}

/// 一项无法表达的变更。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnsupportedChange {
    pub item: String,
    pub reason: String,
}

/// 把 diff 翻译成 SQL。
pub trait AlterApplier {
    /// 方言名，用于诊断与测试。
    fn dialect(&self) -> &'static str;

    /// 能力声明。
    fn support(&self) -> AlterSupport;

    /// 引号包裹标识符。
    fn quote(&self, name: &str) -> String;

    /// 生成语句，按 [`AlterPhase`] 排序。
    fn apply(&self, table: &str, diff: &TableDiff) -> Result<Vec<AlterStatement>, String> {
        self.support()
            .check(diff)
            .map_err(|list| {
                let detail = list
                    .iter()
                    .map(|item| format!("{}：{}", item.item, item.reason))
                    .collect::<Vec<_>>()
                    .join("；");
                format!("{} 无法完成这些变更：{detail}", self.dialect())
            })?;

        let mut out = Vec::new();
        self.emit(table, diff, &mut out);
        out.sort_by_key(|statement| statement.phase);
        Ok(out)
    }

    /// 各方言自己往 `out` 里塞语句。顺序由 `apply` 统一排。
    fn emit(&self, table: &str, diff: &TableDiff, out: &mut Vec<AlterStatement>);

    // ---- 各方言共用的小工具 ----

    /// `ALTER TABLE <t> <clause>`
    fn alter(&self, table: &str, clause: &str) -> String {
        format!("ALTER TABLE {} {}", self.quote(table), clause)
    }

    /// 列的完整定义，用于 `ADD COLUMN` 与 MySQL 的 `MODIFY COLUMN`。
    fn column_definition(&self, column: &Column) -> String {
        let dialect = self.dialect();
        // SQLite 的自增必须写 `INTEGER PRIMARY KEY AUTOINCREMENT`，通用路径
        // 输出 `AUTO_INCREMENT` 是语法错误；这里退化成 INTEGER 主键（rowid 自增）。
        let mut type_name = column.type_name.clone();
        if dialect == "sqlite" && column.auto_increment {
            type_name = String::from("INTEGER");
        }
        // ClickHouse 没有 `NULL` 子句，可空性写在类型里。
        if dialect == "clickhouse"
            && !column.not_null
            && !type_name.to_ascii_lowercase().contains("nullable(")
        {
            type_name = format!("Nullable({type_name})");
        }
        let mut parts = vec![format!("{} {}", self.quote(&column.name), type_name)];
        if column.unsigned {
            parts.push(String::from("UNSIGNED"));
        }
        if column.zerofill {
            parts.push(String::from("ZEROFILL"));
        }
        if let Some(collation) = &column.collation {
            parts.push(format!("COLLATE {collation}"));
        }
        if column.not_null {
            parts.push(String::from("NOT NULL"));
        } else if self.support().modify_column_null && dialect != "clickhouse" {
            parts.push(String::from("NULL"));
        }
        if let Some(default) = &column.default {
            parts.push(format!("DEFAULT {}", self.default_sql(default)));
        }
        if column.auto_increment && dialect != "sqlite" {
            parts.push(String::from("AUTO_INCREMENT"));
        }
        if let Some(generated) = &column.generated {
            parts.push(format!(
                "GENERATED ALWAYS AS ({}) {}",
                generated.expression,
                if generated.stored { "STORED" } else { "VIRTUAL" }
            ));
        }
        // 只有 MySQL / ClickHouse 把注释写在列定义里；PostgreSQL 用
        // 独立的 COMMENT ON COLUMN，SQLite 没有列注释。
        if self.support().column_comment
            && matches!(dialect, "mysql" | "clickhouse")
        {
            if let Some(comment) = &column.comment {
                parts.push(format!("COMMENT {}", self.string(comment)));
            }
        }
        parts.join(" ")
    }

    fn default_sql(&self, value: &DefaultValue) -> String {
        match value {
            DefaultValue::Literal(text) => self.string(text),
            DefaultValue::Expression(text) => text.clone(),
            DefaultValue::Null => String::from("NULL"),
        }
    }

    /// 字符串字面量转义。默认按 SQL 标准双写单引号。
    fn string(&self, text: &str) -> String {
        format!("'{}'", text.replace('\'', "''"))
    }

    fn index_columns(&self, index: &Index) -> String {
        index
            .columns
            .iter()
            .map(|column| {
                let mut text = self.quote(&column.name);
                if let Some(len) = column.prefix_len {
                    text.push_str(&format!("({len})"));
                }
                match column.descending {
                    Some(true) => text.push_str(" DESC"),
                    Some(false) => text.push_str(" ASC"),
                    None => {}
                }
                text
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn referential(&self, action: ReferentialAction) -> String {
        action.sql().map(|text| format!(" ON DELETE {text}")).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alter::AlterApplier;
    use crate::schema::{
        Change, CheckConstraint, Column, ColumnsDiff, Index, IndexColumn, KeyConstraint,
    };

    fn added_column_diff() -> TableDiff {
        TableDiff {
            columns: ColumnsDiff {
                added: vec![Column::new("email", "varchar(255)")],
                ..ColumnsDiff::default()
            },
            ..TableDiff::default()
        }
    }

    #[test]
    fn mysql_add_column() {
        let statements = MySqlApplier.apply("users", &added_column_diff()).unwrap();
        assert_eq!(statements.len(), 1);
        assert_eq!(
            statements[0].sql,
            "ALTER TABLE `users` ADD COLUMN `email` varchar(255) NULL"
        );
    }

    #[test]
    fn postgres_add_column() {
        let statements = PostgresApplier.apply("users", &added_column_diff()).unwrap();
        assert_eq!(
            statements[0].sql,
            "ALTER TABLE \"users\" ADD COLUMN \"email\" varchar(255) NULL"
        );
    }

    #[test]
    fn sqlite_add_column() {
        let statements = SqliteApplier.apply("users", &added_column_diff()).unwrap();
        // SQLite 的列定义不写 NULL：它的类型系统里「可空」是默认，
        // 写 NULL 反而可能被某些客户端拒。
        assert_eq!(
            statements[0].sql,
            "ALTER TABLE \"users\" ADD COLUMN \"email\" varchar(255)"
        );
    }

    #[test]
    fn clickhouse_add_column() {
        let statements = ClickHouseApplier.apply("users", &added_column_diff()).unwrap();
        assert_eq!(
            statements[0].sql,
            "ALTER TABLE `users` ADD COLUMN `email` Nullable(varchar(255))"
        );
    }

    #[test]
    fn drop_column_comes_before_add_column() {
        let diff = TableDiff {
            columns: ColumnsDiff {
                added: vec![Column::new("new_col", "int")],
                removed: vec![String::from("old_col")],
                ..ColumnsDiff::default()
            },
            ..TableDiff::default()
        };
        let statements = MySqlApplier.apply("t", &diff).unwrap();
        assert_eq!(statements[0].phase, AlterPhase::DropColumns);
        assert_eq!(statements[1].phase, AlterPhase::AddColumns);
    }

    #[test]
    fn mysql_modify_keeps_attributes_that_were_not_changed() {
        use crate::schema::{ColumnChanges, ColumnModification, DefaultValue};
        let mut current = Column::new("created_at", "timestamp");
        current.not_null = true;
        current.default = Some(DefaultValue::Expression(String::from(
            "CURRENT_TIMESTAMP",
        )));
        current.auto_increment = true;
        let diff = TableDiff {
            columns: ColumnsDiff {
                modified: vec![ColumnModification {
                    name: String::from("created_at"),
                    changes: ColumnChanges {
                        comment: Some(Change::Added(String::from("创建时间"))),
                        ..ColumnChanges::default()
                    },
                }],
                ..ColumnsDiff::default()
            },
            current_columns: vec![current],
            ..TableDiff::default()
        };
        let statements = MySqlApplier.apply("t", &diff).unwrap();
        let sql = &statements[0].sql;
        assert!(sql.contains("`created_at` timestamp"), "{sql}");
        assert!(sql.contains("NOT NULL"), "未改的 NOT NULL 不能丢: {sql}");
        assert!(
            sql.contains("DEFAULT CURRENT_TIMESTAMP"),
            "未改的默认值不能丢: {sql}"
        );
        assert!(sql.contains("AUTO_INCREMENT"), "未改的自增不能丢: {sql}");
        assert!(sql.contains("COMMENT '创建时间'"), "{sql}");
    }

    #[test]
    fn postgres_index_is_standalone_statement() {
        let diff = TableDiff {
            indexes: crate::schema::ListDiff {
                added: vec![Index {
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
                }],
                ..crate::schema::ListDiff::default()
            },
            ..TableDiff::default()
        };
        let statements = PostgresApplier.apply("users", &diff).unwrap();
        assert_eq!(
            statements[0].sql,
            "CREATE INDEX \"idx_name\" ON \"users\" (\"name\")"
        );
    }

    #[test]
    fn mysql_index_is_alter_clause() {
        let diff = TableDiff {
            indexes: crate::schema::ListDiff {
                added: vec![Index {
                    name: String::from("idx_name"),
                    unique: true,
                    columns: vec![IndexColumn {
                        name: String::from("name"),
                        descending: None,
                        prefix_len: None,
                    }],
                    method: None,
                    predicate: None,
                    comment: None,
                }],
                ..crate::schema::ListDiff::default()
            },
            ..TableDiff::default()
        };
        let statements = MySqlApplier.apply("users", &diff).unwrap();
        assert_eq!(
            statements[0].sql,
            "ALTER TABLE `users` ADD UNIQUE INDEX `idx_name` (`name`)"
        );
    }

    #[test]
    fn sqlite_rejects_type_change() {
        use crate::schema::{ColumnChanges, ColumnModification};
        let diff = TableDiff {
            columns: ColumnsDiff {
                modified: vec![ColumnModification {
                    name: String::from("a"),
                    changes: ColumnChanges {
                        type_name: Some(String::from("bigint")),
                        ..ColumnChanges::default()
                    },
                }],
                ..ColumnsDiff::default()
            },
            ..TableDiff::default()
        };
        let err = SqliteApplier.apply("t", &diff).unwrap_err();
        assert!(err.contains("修改列类型"), "{err}");
    }

    #[test]
    fn mysql_primary_key_add() {
        let diff = TableDiff {
            primary_key: Some(Change::Added(KeyConstraint {
                name: None,
                columns: vec![String::from("id")],
            })),
            ..TableDiff::default()
        };
        let statements = MySqlApplier.apply("t", &diff).unwrap();
        assert_eq!(statements[0].sql, "ALTER TABLE `t` ADD PRIMARY KEY (`id`)");
    }

    #[test]
    fn mysql_check_constraint() {
        let diff = TableDiff {
            checks: crate::schema::ListDiff {
                added: vec![CheckConstraint {
                    name: Some(String::from("chk_age")),
                    expression: String::from("age >= 0"),
                    enforced: true,
                }],
                ..crate::schema::ListDiff::default()
            },
            ..TableDiff::default()
        };
        let statements = MySqlApplier.apply("t", &diff).unwrap();
        assert_eq!(
            statements[0].sql,
            "ALTER TABLE `t` ADD CONSTRAINT `chk_age` CHECK (age >= 0)"
        );
    }

    #[test]
    fn empty_diff_yields_no_statements() {
        for applier in [
            &MySqlApplier as &dyn AlterApplier,
            &PostgresApplier,
            &SqliteApplier,
            &ClickHouseApplier,
        ] {
            let statements = applier.apply("t", &TableDiff::default()).unwrap();
            assert!(statements.is_empty(), "{}", applier.dialect());
        }
    }
}