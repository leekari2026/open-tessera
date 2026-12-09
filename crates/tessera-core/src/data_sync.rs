//! 数据同步：比较两张表的行，生成 INSERT / UPDATE / DELETE。
//!
//! 对应 DBeaver 的「数据比较」与 Navicat 的「数据同步」。
//!
//! 前提是**两边都有主键**：没有主键无法可靠配对行，
//! 强行按顺序比对会在行顺序不同的表上产生大量假差异。
//!
//! 只生成 SQL，不执行。用户先看差异、再决定要不要跑。

use serde::{Deserialize, Serialize};

/// 一行差异。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum RowChange {
    /// 目标有、源没有：需要 INSERT。
    Insert {
        /// 主键的展示文本（用于列表）。
        key: String,
        /// 完整的插入语句。
        sql: String,
    },
    /// 两边都有但内容不同：需要 UPDATE。
    Update {
        key: String,
        /// 哪些列不同。
        columns: Vec<String>,
        sql: String,
    },
    /// 源有、目标没有：需要 DELETE。
    Delete {
        key: String,
        sql: String,
    },
}

impl RowChange {
    pub fn kind_label(&self) -> &'static str {
        match self {
            Self::Insert { .. } => "新增",
            Self::Update { .. } => "修改",
            Self::Delete { .. } => "删除",
        }
    }

    pub fn sql(&self) -> &str {
        match self {
            Self::Insert { sql, .. } | Self::Update { sql, .. } | Self::Delete { sql, .. } => sql,
        }
    }

    pub fn key(&self) -> &str {
        match self {
            Self::Insert { key, .. } | Self::Update { key, .. } | Self::Delete { key, .. } => key,
        }
    }
}

/// 一次同步的完整结果。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncPlan {
    pub changes: Vec<RowChange>,
    /// 无法比较的原因（没主键、列不匹配等）。
    pub problems: Vec<String>,
}

impl SyncPlan {
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    /// 按类型计数。
    pub fn counts(&self) -> (usize, usize, usize) {
        let mut insert = 0;
        let mut update = 0;
        let mut delete = 0;
        for change in &self.changes {
            match change {
                RowChange::Insert { .. } => insert += 1,
                RowChange::Update { .. } => update += 1,
                RowChange::Delete { .. } => delete += 1,
            }
        }
        (insert, update, delete)
    }
}

/// 比较两张表的行，生成同步计划。
///
/// `source` 是「想变成的样子」，`target` 是要被改的表。
/// - source 有、target 没有 → INSERT
/// - 两边都有但值不同 → UPDATE
/// - target 有、source 没有 → DELETE
pub fn diff_rows(
    driver: &dyn crate::driver::Driver,
    target_table: &str,
    columns: &[String],
    primary_key: &[String],
    source: &[Vec<crate::value::Value>],
    target: &[Vec<crate::value::Value>],
) -> SyncPlan {
    let mut plan = SyncPlan::default();

    if primary_key.is_empty() {
        plan.problems.push(String::from(
            "表没有主键，无法可靠配对行。请先加主键再做数据同步。",
        ));
        return plan;
    }
    if columns.is_empty() {
        plan.problems.push(String::from("表没有列"));
        return plan;
    }

    // 主键列的下标。
    let key_indexes: Vec<usize> = primary_key
        .iter()
        .filter_map(|name| columns.iter().position(|column| column == name))
        .collect();
    if key_indexes.len() != primary_key.len() {
        plan.problems
            .push(String::from("主键列在列清单里找不到，无法配对"));
        return plan;
    }

    let key_of = |row: &[crate::value::Value]| -> String {
        key_indexes
            .iter()
            .map(|index| row.get(*index).map(|v| v.display()).unwrap_or_default())
            .collect::<Vec<_>>()
            .join("\u{1}")
    };
    let display_key = |row: &[crate::value::Value]| -> String {
        key_indexes
            .iter()
            .map(|index| row.get(*index).map(|v| v.display()).unwrap_or_default())
            .collect::<Vec<_>>()
            .join(", ")
    };

    let target_by_key: std::collections::HashMap<String, &Vec<crate::value::Value>> = target
        .iter()
        .map(|row| (key_of(row), row))
        .collect();
    let source_keys: std::collections::HashSet<String> =
        source.iter().map(|row| key_of(row)).collect();

    // INSERT 与 UPDATE
    for row in source {
        let key = key_of(row);
        match target_by_key.get(&key) {
            None => plan.changes.push(RowChange::Insert {
                key: display_key(row),
                sql: insert_sql(driver, target_table, columns, row),
            }),
            Some(existing) => {
                let changed: Vec<String> = columns
                    .iter()
                    .enumerate()
                    .filter(|(index, name)| {
                        // 主键列不算「改」：两边主键相同才能配上。
                        !primary_key.contains(name)
                            && row.get(*index) != existing.get(*index)
                    })
                    .map(|(_, name)| name.clone())
                    .collect();
                if !changed.is_empty() {
                    plan.changes.push(RowChange::Update {
                        key: display_key(row),
                        columns: changed,
                        sql: update_sql(driver, target_table, columns, primary_key, row),
                    });
                }
            }
        }
    }

    // DELETE：target 有、source 没有
    for row in target {
        if !source_keys.contains(&key_of(row)) {
            plan.changes.push(RowChange::Delete {
                key: display_key(row),
                sql: delete_sql(driver, target_table, columns, primary_key, row),
            });
        }
    }

    plan
}

fn insert_sql(
    driver: &dyn crate::driver::Driver,
    table: &str,
    columns: &[String],
    row: &[crate::value::Value],
) -> String {
    let names = columns
        .iter()
        .map(|name| driver.quote_ident(name))
        .collect::<Vec<_>>()
        .join(", ");
    let values = (0..columns.len())
        .map(|index| {
            row.get(index)
                .map(|value| driver.literal(value))
                .unwrap_or_else(|| String::from("NULL"))
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!("INSERT INTO {} ({names}) VALUES ({values})", driver.quote_ident(table))
}

fn update_sql(
    driver: &dyn crate::driver::Driver,
    table: &str,
    columns: &[String],
    primary_key: &[String],
    row: &[crate::value::Value],
) -> String {
    let assignments = columns
        .iter()
        .enumerate()
        .filter(|(_, name)| !primary_key.contains(name))
        .filter_map(|(index, name)| {
            row.get(index)
                .map(|value| format!("{} = {}", driver.quote_ident(name), driver.literal(value)))
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "UPDATE {} SET {assignments} WHERE {}",
        driver.quote_ident(table),
        where_clause(driver, columns, primary_key, row)
    )
}

fn delete_sql(
    driver: &dyn crate::driver::Driver,
    table: &str,
    columns: &[String],
    primary_key: &[String],
    row: &[crate::value::Value],
) -> String {
    format!(
        "DELETE FROM {} WHERE {}",
        driver.quote_ident(table),
        where_clause(driver, columns, primary_key, row)
    )
}

fn where_clause(
    driver: &dyn crate::driver::Driver,
    columns: &[String],
    primary_key: &[String],
    row: &[crate::value::Value],
) -> String {
    primary_key
        .iter()
        .filter_map(|name| {
            let index = columns.iter().position(|column| column == name)?;
            let value = row.get(index)?;
            Some(format!(
                "{} = {}",
                driver.quote_ident(name),
                driver.literal(value)
            ))
        })
        .collect::<Vec<_>>()
        .join(" AND ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::Value;

    struct Stub;
    impl crate::driver::Driver for Stub {
        fn name(&self) -> &'static str {
            "stub"
        }
        fn display_name(&self) -> &'static str {
            "Stub"
        }
        fn connect(
            &self,
            _profile: &crate::profile::ConnectionProfile,
        ) -> crate::error::Result<Box<dyn crate::driver::Connection>> {
            Err(crate::error::TesseraError::Unsupported(String::from("stub")))
        }
    }

    fn columns() -> Vec<String> {
        vec![String::from("id"), String::from("name")]
    }

    fn row(id: i64, name: &str) -> Vec<Value> {
        vec![Value::Integer(id), Value::Text(name.to_string())]
    }

    #[test]
    fn detects_insert() {
        let source = vec![row(1, "a"), row(2, "b")];
        let target = vec![row(1, "a")];
        let plan = diff_rows(&Stub, "t", &columns(), &[String::from("id")], &source, &target);
        assert_eq!(plan.counts(), (1, 0, 0));
        assert!(matches!(plan.changes[0], RowChange::Insert { .. }));
        assert!(plan.changes[0].sql().starts_with("INSERT INTO"));
    }

    #[test]
    fn detects_update() {
        let source = vec![row(1, "changed")];
        let target = vec![row(1, "original")];
        let plan = diff_rows(&Stub, "t", &columns(), &[String::from("id")], &source, &target);
        assert_eq!(plan.counts(), (0, 1, 0));
        match &plan.changes[0] {
            RowChange::Update { columns, .. } => {
                assert_eq!(columns, &vec![String::from("name")], "只有 name 变了");
            }
            other => panic!("期望 Update，实际 {other:?}"),
        }
    }

    #[test]
    fn detects_delete() {
        let source = vec![row(1, "a")];
        let target = vec![row(1, "a"), row(2, "gone")];
        let plan = diff_rows(&Stub, "t", &columns(), &[String::from("id")], &source, &target);
        assert_eq!(plan.counts(), (0, 0, 1));
        assert!(matches!(plan.changes[0], RowChange::Delete { .. }));
    }

    #[test]
    fn identical_tables_produce_no_changes() {
        let rows = vec![row(1, "a"), row(2, "b")];
        let plan = diff_rows(&Stub, "t", &columns(), &[String::from("id")], &rows, &rows);
        assert!(plan.is_empty(), "{:?}", plan.changes);
    }

    #[test]
    fn row_order_does_not_matter() {
        let source = vec![row(1, "a"), row(2, "b")];
        let target = vec![row(2, "b"), row(1, "a")];
        let plan = diff_rows(&Stub, "t", &columns(), &[String::from("id")], &source, &target);
        assert!(plan.is_empty(), "顺序不同不该算差异");
    }

    #[test]
    fn no_primary_key_is_reported() {
        let plan = diff_rows(&Stub, "t", &columns(), &[], &[], &[]);
        assert!(!plan.problems.is_empty());
        assert!(plan.problems[0].contains("主键"));
        assert!(plan.changes.is_empty());
    }

    #[test]
    fn update_sql_has_where_on_primary_key() {
        let source = vec![row(1, "x")];
        let target = vec![row(1, "y")];
        let plan = diff_rows(&Stub, "t", &columns(), &[String::from("id")], &source, &target);
        let sql = plan.changes[0].sql();
        assert!(sql.contains("WHERE \"id\" = 1"), "{sql}");
        assert!(!sql.contains("SET \"id\""), "主键不该出现在 SET 里: {sql}");
    }
}