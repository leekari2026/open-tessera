use super::{AlterApplier, AlterPhase, AlterStatement, AlterSupport};
use crate::schema::{
    Change, Column, ForeignKey, Index, TableDiff, Trigger, TriggerEvent, TriggerTiming,
    UniqueConstraint,
};

/// MySQL / MariaDB：能合并成一条 `ALTER TABLE`，但为了可读性与错误定位，
/// 仍然一条语句一个动作。
pub struct MySqlApplier;

impl AlterApplier for MySqlApplier {
    fn dialect(&self) -> &'static str {
        "mysql"
    }

    fn support(&self) -> AlterSupport {
        AlterSupport::MYSQL
    }

    fn quote(&self, name: &str) -> String {
        format!("`{}`", name.replace('`', "``"))
    }

    fn string(&self, text: &str) -> String {
        // MySQL 默认把反斜杠当转义符，这里同时转义反斜杠与单引号。
        format!("'{}'", text.replace('\\', "\\\\").replace('\'', "''"))
    }

    fn emit(&self, table: &str, diff: &TableDiff, out: &mut Vec<AlterStatement>) {
        if let Some(Change::Changed { .. } | Change::Removed(_)) = diff.primary_key {
            out.push(AlterStatement {
                phase: AlterPhase::DropConstraints,
                sql: self.alter(table, "DROP PRIMARY KEY"),
            });
        }
        for name in &diff.indexes.removed {
            out.push(AlterStatement {
                phase: AlterPhase::DropConstraints,
                sql: self.alter(table, &format!("DROP INDEX {}", self.quote(name))),
            });
        }
        for name in &diff.foreign_keys.removed {
            out.push(AlterStatement {
                phase: AlterPhase::DropConstraints,
                sql: self.alter(table, &format!("DROP FOREIGN KEY {}", self.quote(name))),
            });
        }
        for name in &diff.checks.removed {
            out.push(AlterStatement {
                phase: AlterPhase::DropConstraints,
                sql: self.alter(table, &format!("DROP CHECK {}", self.quote(name))),
            });
        }
        for name in &diff.uniques.removed {
            out.push(AlterStatement {
                phase: AlterPhase::DropConstraints,
                sql: self.alter(table, &format!("DROP INDEX {}", self.quote(name))),
            });
        }

        for name in &diff.columns.removed {
            out.push(AlterStatement {
                phase: AlterPhase::DropColumns,
                sql: self.alter(table, &format!("DROP COLUMN {}", self.quote(name))),
            });
        }

        // MySQL 的 MODIFY 要写完整列定义，所以要把改动合并回一列。
        for modification in &diff.columns.modified {
            // 优先以当前真实定义为底：只改一项时其它属性必须原样保留。
            let current = diff
                .current_columns
                .iter()
                .find(|column| column.name == modification.name);
            let column = merge_column(&modification.name, &modification.changes, current);
            out.push(AlterStatement {
                phase: AlterPhase::ModifyColumns,
                sql: self.alter(
                    table,
                    &format!("MODIFY COLUMN {}", self.column_definition(&column)),
                ),
            });
        }

        for column in &diff.columns.added {
            out.push(AlterStatement {
                phase: AlterPhase::AddColumns,
                sql: self.alter(
                    table,
                    &format!("ADD COLUMN {}", self.column_definition(column)),
                ),
            });
        }

        if let Some(Change::Added(pk) | Change::Changed { to: pk, .. }) = &diff.primary_key {
            out.push(AlterStatement {
                phase: AlterPhase::AddPrimaryKey,
                sql: self.alter(
                    table,
                    &format!("ADD PRIMARY KEY ({})", self.column_list(&pk.columns)),
                ),
            });
        }

        for index in &diff.indexes.added {
            out.push(AlterStatement {
                phase: AlterPhase::AddIndexes,
                sql: self.alter(table, &self.add_index_clause(index)),
            });
        }
        for unique in &diff.uniques.added {
            out.push(AlterStatement {
                phase: AlterPhase::AddIndexes,
                sql: self.alter(table, &self.add_unique_clause(unique)),
            });
        }

        for check in &diff.checks.added {
            let name = check
                .name
                .as_deref()
                .map(|n| format!("CONSTRAINT {} ", self.quote(n)))
                .unwrap_or_default();
            out.push(AlterStatement {
                phase: AlterPhase::AddChecks,
                sql: self.alter(table, &format!("ADD {name}CHECK ({})", check.expression)),
            });
        }

        for fk in &diff.foreign_keys.added {
            out.push(AlterStatement {
                phase: AlterPhase::AddForeignKeys,
                sql: self.alter(table, &self.add_foreign_key_clause(fk)),
            });
        }

        for trigger in &diff.triggers.added {
            out.push(AlterStatement {
                phase: AlterPhase::TableOptions,
                sql: self.trigger_sql(table, trigger),
            });
        }
        for name in &diff.triggers.removed {
            out.push(AlterStatement {
                phase: AlterPhase::TableOptions,
                sql: format!("DROP TRIGGER {}", self.quote(name)),
            });
        }

        match &diff.comment {
            Some(Change::Changed { to, .. } | Change::Added(to)) => out.push(AlterStatement {
                phase: AlterPhase::TableOptions,
                sql: self.alter(table, &format!("COMMENT = {}", self.string(to))),
            }),
            Some(Change::Removed(_)) => out.push(AlterStatement {
                phase: AlterPhase::TableOptions,
                sql: self.alter(table, "COMMENT = ''"),
            }),
            None => {}
        }
        if let Some(Change::Changed { to, .. } | Change::Added(to)) = &diff.options.engine {
            out.push(AlterStatement {
                phase: AlterPhase::TableOptions,
                sql: self.alter(table, &format!("ENGINE = {}", to)),
            });
        }
        if let Some(Change::Changed { to, .. } | Change::Added(to)) = &diff.options.charset {
            out.push(AlterStatement {
                phase: AlterPhase::TableOptions,
                sql: self.alter(table, &format!("DEFAULT CHARSET = {}", to)),
            });
        }
        if let Some(Change::Changed { to, .. } | Change::Added(to)) = &diff.options.collation {
            out.push(AlterStatement {
                phase: AlterPhase::TableOptions,
                sql: self.alter(table, &format!("COLLATE = {}", to)),
            });
        }
    }
}

impl MySqlApplier {
    fn column_list(&self, columns: &[String]) -> String {
        columns
            .iter()
            .map(|name| self.quote(name))
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn add_index_clause(&self, index: &Index) -> String {
        format!(
            "ADD {}INDEX {} ({})",
            if index.unique { "UNIQUE " } else { "" },
            self.quote(&index.name),
            self.index_columns(index)
        )
    }

    fn add_unique_clause(&self, unique: &UniqueConstraint) -> String {
        let name = unique
            .name
            .as_deref()
            .map(|n| format!("{} ", self.quote(n)))
            .unwrap_or_default();
        format!(
            "ADD CONSTRAINT {name}UNIQUE ({})",
            self.column_list(&unique.columns)
        )
    }

    fn trigger_sql(&self, table: &str, trigger: &Trigger) -> String {
        format!(
            "CREATE TRIGGER {} {} {} ON {} FOR EACH ROW {}",
            self.quote(&trigger.name),
            trigger_timing(trigger.timing),
            trigger_event(trigger.event),
            self.quote(table),
            trigger.body
        )
    }

    fn add_foreign_key_clause(&self, fk: &ForeignKey) -> String {
        let name = fk
            .name
            .as_deref()
            .map(|n| format!("CONSTRAINT {} ", self.quote(n)))
            .unwrap_or_default();
        let ref_table = match &fk.ref_namespace {
            Some(ns) => format!("{}.{}", self.quote(ns), self.quote(&fk.ref_table)),
            None => self.quote(&fk.ref_table),
        };
        let mut clause = format!(
            "ADD {name}FOREIGN KEY ({}) REFERENCES {} ({})",
            self.column_list(&fk.columns),
            ref_table,
            self.column_list(&fk.ref_columns)
        );
        if let Some(action) = fk.on_delete.sql() {
            clause.push_str(&format!(" ON DELETE {action}"));
        }
        if let Some(action) = fk.on_update.sql() {
            clause.push_str(&format!(" ON UPDATE {action}"));
        }
        clause
    }
}

/// PostgreSQL：全部支持，但每条变更一条语句。
pub struct PostgresApplier;

impl AlterApplier for PostgresApplier {
    fn dialect(&self) -> &'static str {
        "postgres"
    }

    fn support(&self) -> AlterSupport {
        AlterSupport::POSTGRES
    }

    fn quote(&self, name: &str) -> String {
        format!("\"{}\"", name.replace('"', "\"\""))
    }

    fn emit(&self, table: &str, diff: &TableDiff, out: &mut Vec<AlterStatement>) {
        // 删主键按约束名。读不到名字时按 PG 的默认命名 `<表>_pkey`。
        if let Some(Change::Changed { from, .. } | Change::Removed(from)) = &diff.primary_key {
            let constraint = from.name.clone().unwrap_or_else(|| format!("{table}_pkey"));
            out.push(AlterStatement {
                phase: AlterPhase::DropConstraints,
                sql: self.alter(
                    table,
                    &format!("DROP CONSTRAINT {}", self.quote(&constraint)),
                ),
            });
        }
        for name in &diff.indexes.removed {
            out.push(AlterStatement {
                phase: AlterPhase::DropConstraints,
                sql: format!("DROP INDEX {}", self.quote(name)),
            });
        }
        for name in &diff.foreign_keys.removed {
            out.push(AlterStatement {
                phase: AlterPhase::DropConstraints,
                sql: self.alter(table, &format!("DROP CONSTRAINT {}", self.quote(name))),
            });
        }
        for name in &diff.checks.removed {
            out.push(AlterStatement {
                phase: AlterPhase::DropConstraints,
                sql: self.alter(table, &format!("DROP CONSTRAINT {}", self.quote(name))),
            });
        }
        for name in &diff.uniques.removed {
            out.push(AlterStatement {
                phase: AlterPhase::DropConstraints,
                sql: self.alter(table, &format!("DROP CONSTRAINT {}", self.quote(name))),
            });
        }

        for name in &diff.columns.removed {
            out.push(AlterStatement {
                phase: AlterPhase::DropColumns,
                sql: self.alter(table, &format!("DROP COLUMN {}", self.quote(name))),
            });
        }

        // PG 每项变更一条语句：类型、非空、默认值、注释各走各的。
        for modification in &diff.columns.modified {
            let column = self.quote(&modification.name);
            let changes = &modification.changes;
            if let Some(type_name) = &changes.type_name {
                out.push(AlterStatement {
                    phase: AlterPhase::ModifyColumns,
                    sql: self.alter(table, &format!("ALTER COLUMN {column} TYPE {type_name}")),
                });
            }
            if let Some(not_null) = changes.not_null {
                let clause = if not_null {
                    format!("ALTER COLUMN {column} SET NOT NULL")
                } else {
                    format!("ALTER COLUMN {column} DROP NOT NULL")
                };
                out.push(AlterStatement {
                    phase: AlterPhase::ModifyColumns,
                    sql: self.alter(table, &clause),
                });
            }
            match &changes.default {
                Some(Change::Changed { to, .. }) | Some(Change::Added(to)) => {
                    out.push(AlterStatement {
                        phase: AlterPhase::ModifyColumns,
                        sql: self.alter(
                            table,
                            &format!("ALTER COLUMN {column} SET DEFAULT {}", self.default_sql(to)),
                        ),
                    });
                }
                Some(Change::Removed(_)) => {
                    out.push(AlterStatement {
                        phase: AlterPhase::ModifyColumns,
                        sql: self.alter(table, &format!("ALTER COLUMN {column} DROP DEFAULT")),
                    });
                }
                None => {}
            }
            if let Some(Change::Changed { to, .. } | Change::Added(to)) = &changes.comment {
                out.push(AlterStatement {
                    phase: AlterPhase::ModifyColumns,
                    sql: format!(
                        "COMMENT ON COLUMN {}.{column} IS {}",
                        self.quote(table),
                        self.string(to)
                    ),
                });
            }
        }

        for column in &diff.columns.added {
            out.push(AlterStatement {
                phase: AlterPhase::AddColumns,
                sql: self.alter(
                    table,
                    &format!("ADD COLUMN {}", self.column_definition(column)),
                ),
            });
        }

        if let Some(Change::Added(pk) | Change::Changed { to: pk, .. }) = &diff.primary_key {
            out.push(AlterStatement {
                phase: AlterPhase::AddPrimaryKey,
                sql: self.alter(
                    table,
                    &format!("ADD PRIMARY KEY ({})", self.column_list(&pk.columns)),
                ),
            });
        }

        // PG 的 CREATE INDEX 是独立语句，不挂在 ALTER 上。
        for index in &diff.indexes.added {
            out.push(AlterStatement {
                phase: AlterPhase::AddIndexes,
                sql: format!(
                    "CREATE {}INDEX {} ON {} ({})",
                    if index.unique { "UNIQUE " } else { "" },
                    self.quote(&index.name),
                    self.quote(table),
                    self.index_columns(index)
                ),
            });
        }
        for unique in &diff.uniques.added {
            let name = unique
                .name
                .as_deref()
                .map(|n| format!("CONSTRAINT {} ", self.quote(n)))
                .unwrap_or_default();
            out.push(AlterStatement {
                phase: AlterPhase::AddIndexes,
                sql: self.alter(
                    table,
                    &format!("ADD {name}UNIQUE ({})", self.column_list(&unique.columns)),
                ),
            });
        }

        for check in &diff.checks.added {
            let name = check
                .name
                .as_deref()
                .map(|n| format!("CONSTRAINT {} ", self.quote(n)))
                .unwrap_or_default();
            out.push(AlterStatement {
                phase: AlterPhase::AddChecks,
                sql: self.alter(table, &format!("ADD {name}CHECK ({})", check.expression)),
            });
        }

        for fk in &diff.foreign_keys.added {
            out.push(AlterStatement {
                phase: AlterPhase::AddForeignKeys,
                sql: self.alter(table, &self.add_foreign_key_clause(fk)),
            });
        }

        for trigger in &diff.triggers.added {
            out.push(AlterStatement {
                phase: AlterPhase::TableOptions,
                sql: self.trigger_sql(table, trigger),
            });
        }
        for name in &diff.triggers.removed {
            out.push(AlterStatement {
                phase: AlterPhase::TableOptions,
                // PostgreSQL 的 DROP TRIGGER 必须带 ON <表>。
                sql: format!(
                    "DROP TRIGGER {} ON {}",
                    self.quote(name),
                    self.quote(table)
                ),
            });
        }

        match &diff.comment {
            Some(Change::Changed { to, .. } | Change::Added(to)) => out.push(AlterStatement {
                phase: AlterPhase::TableOptions,
                sql: format!("COMMENT ON TABLE {} IS {}", self.quote(table), self.string(to)),
            }),
            Some(Change::Removed(_)) => out.push(AlterStatement {
                phase: AlterPhase::TableOptions,
                sql: format!("COMMENT ON TABLE {} IS NULL", self.quote(table)),
            }),
            None => {}
        }
    }
}

impl PostgresApplier {
    fn column_list(&self, columns: &[String]) -> String {
        columns
            .iter()
            .map(|name| self.quote(name))
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn trigger_sql(&self, table: &str, trigger: &Trigger) -> String {
        format!(
            "CREATE TRIGGER {} {} {} ON {} FOR EACH ROW {}",
            self.quote(&trigger.name),
            trigger_timing(trigger.timing),
            trigger_event(trigger.event),
            self.quote(table),
            trigger.body
        )
    }

    fn add_foreign_key_clause(&self, fk: &ForeignKey) -> String {
        let name = fk
            .name
            .as_deref()
            .map(|n| format!("CONSTRAINT {} ", self.quote(n)))
            .unwrap_or_default();
        let ref_table = match &fk.ref_namespace {
            Some(ns) => format!("{}.{}", self.quote(ns), self.quote(&fk.ref_table)),
            None => self.quote(&fk.ref_table),
        };
        let mut clause = format!(
            "ADD {name}FOREIGN KEY ({}) REFERENCES {} ({})",
            self.column_list(&fk.columns),
            ref_table,
            self.column_list(&fk.ref_columns)
        );
        if let Some(action) = fk.on_delete.sql() {
            clause.push_str(&format!(" ON DELETE {action}"));
        }
        if let Some(action) = fk.on_update.sql() {
            clause.push_str(&format!(" ON UPDATE {action}"));
        }
        if fk.deferrable {
            clause.push_str(" DEFERRABLE INITIALLY DEFERRED");
        }
        clause
    }
}

/// SQLite：只能加列、删列、索引、触发器；其余由 `check` 拦下。
pub struct SqliteApplier;

impl AlterApplier for SqliteApplier {
    fn dialect(&self) -> &'static str {
        "sqlite"
    }

    fn support(&self) -> AlterSupport {
        AlterSupport::SQLITE
    }

    fn quote(&self, name: &str) -> String {
        format!("\"{}\"", name.replace('"', "\"\""))
    }

    fn emit(&self, table: &str, diff: &TableDiff, out: &mut Vec<AlterStatement>) {
        for name in &diff.indexes.removed {
            out.push(AlterStatement {
                phase: AlterPhase::DropConstraints,
                sql: format!("DROP INDEX IF EXISTS {}", self.quote(name)),
            });
        }
        for name in &diff.columns.removed {
            out.push(AlterStatement {
                phase: AlterPhase::DropColumns,
                sql: self.alter(table, &format!("DROP COLUMN {}", self.quote(name))),
            });
        }
        for column in &diff.columns.added {
            out.push(AlterStatement {
                phase: AlterPhase::AddColumns,
                sql: self.alter(
                    table,
                    &format!("ADD COLUMN {}", self.column_definition(column)),
                ),
            });
        }
        for index in &diff.indexes.added {
            out.push(AlterStatement {
                phase: AlterPhase::AddIndexes,
                sql: format!(
                    "CREATE {}INDEX {} ON {} ({})",
                    if index.unique { "UNIQUE " } else { "" },
                    self.quote(&index.name),
                    self.quote(table),
                    self.index_columns(index)
                ),
            });
        }
        // SQLite 的 UNIQUE 约束是唯一索引：ALTER 不支持 ADD CONSTRAINT。
        for unique in &diff.uniques.added {
            let name = unique
                .name
                .clone()
                .unwrap_or_else(|| format!("{}_{}_unique", table, unique.columns.join("_")));
            out.push(AlterStatement {
                phase: AlterPhase::AddIndexes,
                sql: format!(
                    "CREATE UNIQUE INDEX {} ON {} ({})",
                    self.quote(&name),
                    self.quote(table),
                    self.column_list(&unique.columns)
                ),
            });
        }
        for name in &diff.uniques.removed {
            out.push(AlterStatement {
                phase: AlterPhase::DropConstraints,
                sql: format!("DROP INDEX IF EXISTS {}", self.quote(name)),
            });
        }
        for trigger in &diff.triggers.added {
            out.push(AlterStatement {
                phase: AlterPhase::TableOptions,
                sql: self.trigger_sql(table, trigger),
            });
        }
        for name in &diff.triggers.removed {
            out.push(AlterStatement {
                phase: AlterPhase::TableOptions,
                sql: format!("DROP TRIGGER IF EXISTS {}", self.quote(name)),
            });
        }
    }
}

impl SqliteApplier {
    fn column_list(&self, columns: &[String]) -> String {
        columns
            .iter()
            .map(|name| self.quote(name))
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn trigger_sql(&self, table: &str, trigger: &Trigger) -> String {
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
            self.quote(&trigger.name),
            self.quote(table),
            trigger.body
        )
    }
}

/// ClickHouse：能加改删列，不能改主键。
pub struct ClickHouseApplier;

impl AlterApplier for ClickHouseApplier {
    fn dialect(&self) -> &'static str {
        "clickhouse"
    }

    fn support(&self) -> AlterSupport {
        AlterSupport::CLICKHOUSE
    }

    fn quote(&self, name: &str) -> String {
        format!("`{}`", name.replace('`', "``"))
    }

    fn emit(&self, table: &str, diff: &TableDiff, out: &mut Vec<AlterStatement>) {
        for name in &diff.columns.removed {
            out.push(AlterStatement {
                phase: AlterPhase::DropColumns,
                sql: self.alter(table, &format!("DROP COLUMN {}", self.quote(name))),
            });
        }
        for modification in &diff.columns.modified {
            // ClickHouse 的 MODIFY COLUMN 也要重写完整定义，只写类型会丢
            // DEFAULT / COMMENT 等属性。
            let current = diff
                .current_columns
                .iter()
                .find(|column| column.name == modification.name);
            let column = merge_column(&modification.name, &modification.changes, current);
            out.push(AlterStatement {
                phase: AlterPhase::ModifyColumns,
                sql: self.alter(
                    table,
                    &format!("MODIFY COLUMN {}", self.column_definition(&column)),
                ),
            });
        }
        for column in &diff.columns.added {
            out.push(AlterStatement {
                phase: AlterPhase::AddColumns,
                sql: self.alter(
                    table,
                    &format!("ADD COLUMN {}", self.column_definition(column)),
                ),
            });
        }
        for check in &diff.checks.added {
            out.push(AlterStatement {
                phase: AlterPhase::AddChecks,
                sql: self.alter(table, &format!("ADD CONSTRAINT CHECK {}", check.expression)),
            });
        }
        for name in &diff.checks.removed {
            out.push(AlterStatement {
                phase: AlterPhase::DropConstraints,
                sql: self.alter(table, &format!("DROP CONSTRAINT {}", self.quote(name))),
            });
        }
        if let Some(Change::Changed { to, .. } | Change::Added(to)) = &diff.comment {
            out.push(AlterStatement {
                phase: AlterPhase::TableOptions,
                sql: self.alter(table, &format!("COMMENT {}", self.string(to))),
            });
        }
    }
}

fn trigger_timing(timing: TriggerTiming) -> &'static str {
    match timing {
        TriggerTiming::Before => "BEFORE",
        TriggerTiming::After => "AFTER",
        TriggerTiming::InsteadOf => "INSTEAD OF",
    }
}

fn trigger_event(event: TriggerEvent) -> &'static str {
    match event {
        TriggerEvent::Insert => "INSERT",
        TriggerEvent::Update => "UPDATE",
        TriggerEvent::Delete => "DELETE",
    }
}

/// 把 `ColumnChanges` 合并成一个完整列定义。
///
/// MySQL 的 `MODIFY COLUMN` 要求写全，而 diff 只记录改了什么。有变更前的
/// 真实定义时以它为底（未改的属性原样保留）；没有时退回保守默认值。
fn merge_column(
    name: &str,
    changes: &crate::schema::ColumnChanges,
    current: Option<&Column>,
) -> Column {
    let mut column = current.cloned().unwrap_or_else(|| Column {
        name: name.to_string(),
        type_name: String::from("VARCHAR(255)"),
        not_null: false,
        default: None,
        comment: None,
        auto_increment: false,
        unsigned: false,
        zerofill: false,
        generated: None,
        collation: None,
    });
    column.name = name.to_string();
    if let Some(type_name) = &changes.type_name {
        column.type_name = type_name.clone();
    }
    if let Some(not_null) = changes.not_null {
        column.not_null = not_null;
    }
    if changes.default.is_some() {
        column.default = match &changes.default {
            Some(Change::Changed { to, .. }) | Some(Change::Added(to)) => Some(to.clone()),
            _ => None,
        };
    }
    if changes.comment.is_some() {
        column.comment = match &changes.comment {
            Some(Change::Changed { to, .. }) | Some(Change::Added(to)) => Some(to.clone()),
            _ => None,
        };
    }
    if let Some(auto_increment) = changes.auto_increment {
        column.auto_increment = auto_increment;
    }
    if changes.collation.is_some() {
        column.collation = match &changes.collation {
            Some(Change::Changed { to, .. }) | Some(Change::Added(to)) => Some(to.clone()),
            _ => None,
        };
    }
    column
}
