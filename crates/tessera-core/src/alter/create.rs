//! `CREATE TABLE` 生成。
//!
//! 与 [`crate::schema_diff::plan_migration`] 和「新建表」共用一份骨架：
//! 列定义复用 [`AlterApplier::column_definition`]，主键 / 唯一 / 外键内联，
//! 索引与表注释按方言拆成独立语句。

use crate::alter::{AlterApplier, ClickHouseApplier, MySqlApplier, PostgresApplier, SqliteApplier};
use crate::schema::{ForeignKey, TableModel};

/// 按驱动名取 applier。未知驱动返回 `None`。
pub fn applier_for(driver: &str) -> Option<Box<dyn AlterApplier>> {
    match driver {
        "mysql" => Some(Box::new(MySqlApplier)),
        "postgres" => Some(Box::new(PostgresApplier)),
        "sqlite" => Some(Box::new(SqliteApplier)),
        "clickhouse" => Some(Box::new(ClickHouseApplier)),
        _ => None,
    }
}

/// 表名（带命名空间）的引用形式。
pub fn qualified_table(applier: &dyn AlterApplier, namespace: Option<&str>, table: &str) -> String {
    match namespace.filter(|namespace| !namespace.is_empty()) {
        Some(namespace) => format!("{}.{}", applier.quote(namespace), applier.quote(table)),
        None => applier.quote(table),
    }
}

fn column_list(applier: &dyn AlterApplier, columns: &[String]) -> String {
    columns
        .iter()
        .map(|name| applier.quote(name))
        .collect::<Vec<_>>()
        .join(", ")
}

fn references(applier: &dyn AlterApplier, fk: &ForeignKey) -> String {
    let table = qualified_table(applier, fk.ref_namespace.as_deref(), &fk.ref_table);
    let mut text = format!(
        "REFERENCES {} ({})",
        table,
        column_list(applier, &fk.ref_columns)
    );
    if let Some(action) = fk.on_delete.sql() {
        text.push_str(&format!(" ON DELETE {action}"));
    }
    if let Some(action) = fk.on_update.sql() {
        text.push_str(&format!(" ON UPDATE {action}"));
    }
    if fk.deferrable {
        text.push_str(" DEFERRABLE INITIALLY DEFERRED");
    }
    text
}

fn foreign_key_clause(applier: &dyn AlterApplier, fk: &ForeignKey) -> String {
    let name = fk
        .name
        .as_deref()
        .map(|name| format!("CONSTRAINT {} ", applier.quote(name)))
        .unwrap_or_default();
    format!(
        "{name}FOREIGN KEY ({}) {}",
        column_list(applier, &fk.columns),
        references(applier, fk)
    )
}

/// 一条独立的加外键语句（建表后执行，照顾跨表引用）。
pub fn foreign_key_alter(
    applier: &dyn AlterApplier,
    namespace: Option<&str>,
    table: &str,
    fk: &ForeignKey,
) -> String {
    format!(
        "ALTER TABLE {} ADD {}",
        qualified_table(applier, namespace, table),
        foreign_key_clause(applier, fk)
    )
}

/// 生成建表语句：`CREATE TABLE` + 索引 + 表注释。
///
/// `inline_foreign_keys` 为 `true` 时外键写进表定义（新建单表）；
/// 结构对比要跨表引用，传 `false` 再用 [`foreign_key_alter`] 逐条补。
pub fn create_table_statements(
    applier: &dyn AlterApplier,
    model: &TableModel,
    inline_foreign_keys: bool,
) -> Result<Vec<String>, String> {
    let name = model.name.trim();
    if name.is_empty() {
        return Err(String::from("表名不能为空"));
    }
    if model.columns.is_empty() {
        return Err(String::from("表至少需要一列"));
    }
    for column in &model.columns {
        if column.name.trim().is_empty() {
            return Err(String::from("列名不能为空"));
        }
        if column.type_name.trim().is_empty() {
            return Err(format!("列 {} 缺少类型", column.name));
        }
    }

    let mut parts: Vec<String> = model
        .columns
        .iter()
        .map(|column| applier.column_definition(column))
        .collect();

    let primary_columns: Vec<String> = model
        .primary_key
        .as_ref()
        .map(|key| key.columns.clone())
        .unwrap_or_default();
    if !primary_columns.is_empty() {
        parts.push(format!(
            "PRIMARY KEY ({})",
            column_list(applier, &primary_columns)
        ));
    }

    if applier.support().add_unique {
        for unique in &model.uniques {
            let name = unique
                .name
                .as_deref()
                .map(|name| format!("CONSTRAINT {} ", applier.quote(name)))
                .unwrap_or_default();
            parts.push(format!(
                "{name}UNIQUE ({})",
                column_list(applier, &unique.columns)
            ));
        }
    }

    if inline_foreign_keys {
        for fk in &model.foreign_keys {
            parts.push(foreign_key_clause(applier, fk));
        }
    }

    if applier.support().add_check {
        for check in &model.checks {
            let name = check
                .name
                .as_deref()
                .map(|name| format!("CONSTRAINT {} ", applier.quote(name)))
                .unwrap_or_default();
            parts.push(format!("{name}CHECK ({})", check.expression));
        }
    }

    let mut statements = vec![format!(
        "CREATE TABLE {} ({}){}",
        qualified_table(applier, model.namespace.as_deref(), name),
        parts.join(", "),
        table_options(applier, model)
    )];

    // 索引：所有方言都支持独立的 CREATE INDEX；不支持索引的驱动跳过。
    if applier.support().add_index {
        for index in &model.indexes {
            statements.push(format!(
                "CREATE {}INDEX {} ON {} ({})",
                if index.unique { "UNIQUE " } else { "" },
                applier.quote(&index.name),
                qualified_table(applier, model.namespace.as_deref(), name),
                index
                    .columns
                    .iter()
                    .map(|column| applier.quote(&column.name))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }

    // 表注释：MySQL 内联，PostgreSQL 单独一条；SQLite 没有表注释。
    if matches!(applier.dialect(), "postgres") {
        if let Some(comment) = &model.comment {
            statements.push(format!(
                "COMMENT ON TABLE {} IS {}",
                qualified_table(applier, model.namespace.as_deref(), name),
                applier.string(comment)
            ));
        }
        // PostgreSQL 的列注释不能写在列定义里，必须单独发。
        for column in &model.columns {
            if let Some(comment) = &column.comment {
                statements.push(format!(
                    "COMMENT ON COLUMN {}.{} IS {}",
                    qualified_table(applier, model.namespace.as_deref(), name),
                    applier.quote(&column.name),
                    applier.string(comment)
                ));
            }
        }
    }

    Ok(statements)
}

/// 表选项后缀。只有 MySQL 把引擎 / 字符集 / 排序规则 / 注释写在表定义里。
fn table_options(applier: &dyn AlterApplier, model: &TableModel) -> String {
    if applier.dialect() != "mysql" {
        return String::new();
    }
    let mut options = Vec::new();
    if let Some(engine) = &model.options.engine {
        options.push(format!("ENGINE={engine}"));
    }
    if let Some(charset) = &model.options.charset {
        options.push(format!("DEFAULT CHARSET={charset}"));
    }
    if let Some(collation) = &model.options.collation {
        options.push(format!("COLLATE={collation}"));
    }
    if let Some(comment) = &model.comment {
        options.push(format!("COMMENT={}", applier.string(comment)));
    }
    if options.is_empty() {
        String::new()
    } else {
        format!(" {}", options.join(" "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{
        Column, Index, IndexColumn, KeyConstraint, TableOptions, UniqueConstraint,
    };

    fn simple_table() -> TableModel {
        TableModel {
            name: String::from("users"),
            columns: vec![
                Column {
                    name: String::from("id"),
                    type_name: String::from("int"),
                    not_null: true,
                    ..Column::new("id", "int")
                },
                Column {
                    name: String::from("name"),
                    type_name: String::from("varchar(50)"),
                    not_null: false,
                    default: Some(crate::schema::DefaultValue::Literal(String::from("x"))),
                    ..Column::new("name", "varchar(50)")
                },
            ],
            primary_key: Some(KeyConstraint {
                name: None,
                columns: vec![String::from("id")],
            }),
            ..TableModel::default()
        }
    }

    #[test]
    fn mysql_create_table_has_primary_key_and_options() {
        let mut model = simple_table();
        model.comment = Some(String::from("用户"));
        model.options = TableOptions {
            engine: Some(String::from("InnoDB")),
            charset: Some(String::from("utf8mb4")),
            ..TableOptions::default()
        };
        let statements = create_table_statements(&MySqlApplier, &model, true).unwrap();
        assert!(statements[0].contains("CREATE TABLE `users`"), "{}", statements[0]);
        assert!(statements[0].contains("PRIMARY KEY (`id`)"), "{}", statements[0]);
        assert!(statements[0].contains("DEFAULT 'x'"), "{}", statements[0]);
        assert!(statements[0].contains("ENGINE=InnoDB"), "{}", statements[0]);
        assert!(statements[0].contains("COMMENT='用户'"), "{}", statements[0]);
    }

    #[test]
    fn postgres_table_comment_is_separate() {
        let mut model = simple_table();
        model.comment = Some(String::from("用户"));
        let statements = create_table_statements(&PostgresApplier, &model, true).unwrap();
        assert!(statements[0].starts_with("CREATE TABLE \"users\""));
        assert!(statements[1].starts_with("COMMENT ON TABLE \"users\""));
    }

    #[test]
    fn namespace_qualifies_the_table() {
        let mut model = simple_table();
        model.namespace = Some(String::from("public"));
        let statements = create_table_statements(&PostgresApplier, &model, true).unwrap();
        assert!(statements[0].contains("\"public\".\"users\""), "{}", statements[0]);
    }

    #[test]
    fn indexes_and_uniques_are_emitted() {
        let mut model = simple_table();
        model.uniques.push(UniqueConstraint {
            name: Some(String::from("users_name_unique")),
            columns: vec![String::from("name")],
        });
        model.indexes.push(Index {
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
        let statements = create_table_statements(&MySqlApplier, &model, true).unwrap();
        assert!(statements[0].contains("UNIQUE (`name`)"), "{}", statements[0]);
        assert!(statements[1].contains("INDEX `users_name_idx`"), "{}", statements[1]);
    }

    #[test]
    fn foreign_key_is_inline_or_separate() {
        let mut model = simple_table();
        model.foreign_keys.push(ForeignKey {
            name: Some(String::from("users_org_fk")),
            columns: vec![String::from("id")],
            ref_table: String::from("orgs"),
            ref_namespace: None,
            ref_columns: vec![String::from("id")],
            on_delete: crate::schema::ReferentialAction::Cascade,
            on_update: crate::schema::ReferentialAction::NoAction,
            deferrable: false,
        });
        let inline = create_table_statements(&PostgresApplier, &model, true).unwrap();
        assert!(inline[0].contains("FOREIGN KEY (\"id\") REFERENCES \"orgs\""), "{}", inline[0]);
        let separate = create_table_statements(&PostgresApplier, &model, false).unwrap();
        assert!(!separate[0].contains("FOREIGN KEY"), "{}", separate[0]);
        let alter = foreign_key_alter(&PostgresApplier, None, "users", &model.foreign_keys[0]);
        assert!(alter.contains("ALTER TABLE \"users\" ADD"));
        assert!(alter.contains("ON DELETE CASCADE"));
    }

    #[test]
    fn empty_model_is_rejected() {
        let model = TableModel {
            name: String::from("t"),
            ..TableModel::default()
        };
        assert!(create_table_statements(&MySqlApplier, &model, true).is_err());
    }
}
