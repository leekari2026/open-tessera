//! ER 图需要的整库结构：每个表的列和主键，以及表之间的外键关系。
//!
//! 默认实现（[`Connection::schema_graph`]）取结构目录后逐表读外键。
//! 表很多时逐表查会很慢，MySQL 和 PostgreSQL 的驱动用一条查询覆盖了这部分。

use std::collections::HashSet;

use crate::driver::{ColumnInfo, TableCatalog, TableKind};
use crate::error::Result;

/// 整库结构。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SchemaGraph {
    pub tables: Vec<GraphTable>,
    pub foreign_keys: Vec<GraphForeignKey>,
    /// 表太多，只画了前面的 [`crate::driver::CATALOG_TABLE_LIMIT`] 张。
    pub truncated: bool,
}

/// 图里的一张表或视图。
#[derive(Debug, Clone, PartialEq)]
pub struct GraphTable {
    pub name: String,
    pub kind: TableKind,
    pub comment: Option<String>,
    pub columns: Vec<ColumnInfo>,
    /// 主键列，按定义顺序。
    pub primary_key: Vec<String>,
}

/// 一条外键关系：`table.columns[i]` 引用 `ref_table.ref_columns[i]`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphForeignKey {
    pub table: String,
    pub name: Option<String>,
    pub columns: Vec<String>,
    pub ref_table: String,
    pub ref_columns: Vec<String>,
}

/// 取整库结构：结构目录（表与列）加上逐表读到的外键。
///
/// 驱动的默认实现；表很多时是 2N+1 次查询。
pub fn schema_graph(
    connection: &mut (impl crate::driver::Connection + ?Sized),
    namespace: Option<&str>,
) -> Result<SchemaGraph> {
    let (catalog, truncated) = connection.catalog_in(namespace)?;
    let mut foreign_keys = Vec::new();
    for entry in &catalog {
        for fk in connection
            .foreign_keys(namespace, &entry.table.name)
            .unwrap_or_default()
        {
            foreign_keys.push((entry.table.name.clone(), fk));
        }
    }
    Ok(graph_from_catalog(catalog, truncated, foreign_keys))
}

/// 把结构目录和逐表外键拼成整库结构。
///
/// 两端都在目录里的外键才会保留：指向别的库或被截掉的表的关系画不出来，
/// 留着只会让界面去找不到的表。
pub fn graph_from_catalog(
    catalog: Vec<TableCatalog>,
    truncated: bool,
    foreign_keys: Vec<(String, crate::driver::ForeignKeyInfo)>,
) -> SchemaGraph {
    let tables: Vec<GraphTable> = catalog
        .into_iter()
        // 序列没有列与关系，画进 ER 图只会是一张空表。
        .filter(|entry| entry.table.kind != TableKind::Sequence)
        .map(|entry| {
            let primary_key = entry
                .columns
                .iter()
                .filter(|column| column.primary_key)
                .map(|column| column.name.clone())
                .collect();
            GraphTable {
                name: entry.table.name,
                kind: entry.table.kind,
                comment: entry.table.comment,
                columns: entry.columns,
                primary_key,
            }
        })
        .collect();
    let names: HashSet<String> = tables.iter().map(|table| table.name.clone()).collect();
    let foreign_keys = foreign_keys
        .into_iter()
        .filter(|(table, fk)| names.contains(table) && names.contains(&fk.ref_table))
        .map(|(table, fk)| GraphForeignKey {
            table,
            name: fk.name,
            columns: fk.columns,
            ref_table: fk.ref_table,
            ref_columns: fk.ref_columns,
        })
        .collect();
    SchemaGraph {
        tables,
        foreign_keys,
        truncated,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, primary: Option<&str>) -> TableCatalog {
        let mut columns = vec![ColumnInfo::new("id", Some(String::from("INT")))];
        columns[0].primary_key = primary == Some("id");
        columns.push(ColumnInfo::new("other_id", Some(String::from("INT"))));
        TableCatalog {
            table: crate::driver::TableInfo::new(name, TableKind::Table),
            columns,
        }
    }

    fn fk(table: &str, ref_table: &str) -> (String, crate::driver::ForeignKeyInfo) {
        (
            table.to_string(),
            crate::driver::ForeignKeyInfo {
                name: Some(String::from("fk")),
                columns: vec![String::from("other_id")],
                ref_table: ref_table.to_string(),
                ref_namespace: None,
                ref_columns: vec![String::from("id")],
            },
        )
    }

    #[test]
    fn graph_keeps_keys_and_drops_dangling_foreign_keys() {
        let graph = graph_from_catalog(
            vec![entry("orders", Some("id")), entry("users", Some("id"))],
            false,
            vec![fk("orders", "users"), fk("orders", "missing"), fk("missing", "users")],
        );
        assert_eq!(graph.tables.len(), 2);
        assert_eq!(graph.tables[0].primary_key, vec!["id"]);
        assert_eq!(graph.tables[0].columns.len(), 2);
        assert!(!graph.truncated);
        // 指向目录外（别的库，或被截掉的表）的关系不保留。
        assert_eq!(graph.foreign_keys.len(), 1);
        assert_eq!(graph.foreign_keys[0].table, "orders");
        assert_eq!(graph.foreign_keys[0].ref_table, "users");
        assert_eq!(graph.foreign_keys[0].columns, vec!["other_id"]);
        assert_eq!(graph.foreign_keys[0].ref_columns, vec!["id"]);
    }

    #[test]
    fn graph_without_keys_is_still_valid() {
        let graph = graph_from_catalog(vec![entry("solo", None)], true, Vec::new());
        assert!(graph.tables[0].primary_key.is_empty());
        assert!(graph.foreign_keys.is_empty());
        assert!(graph.truncated);
    }
}
