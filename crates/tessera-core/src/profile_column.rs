//! 数据剖析：列级统计。
//!
//! 对应 DBeaver 的「计算列统计」与 DataGrip 的列分析。
//!
//! 只生成 SQL，不执行——执行走会话。这样统计逻辑是纯函数，可单测，
//! 也便于用户在预览里看到实际会跑什么。

use serde::{Deserialize, Serialize};

/// 要算哪些统计。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileOptions {
    /// 总行数、非空数、空值数。
    #[serde(default = "default_true")]
    pub counts: bool,
    /// 唯一值数量。
    #[serde(default = "default_true")]
    pub distinct: bool,
    /// 数值列的 min / max / avg / sum。
    #[serde(default = "default_true")]
    pub numeric: bool,
    /// 最常见的值（Top N）。
    #[serde(default = "default_true")]
    pub top_values: bool,
    /// Top N 取几个。
    #[serde(default = "default_top")]
    pub top_n: usize,
}

fn default_true() -> bool {
    true
}

fn default_top() -> usize {
    10
}

impl Default for ProfileOptions {
    fn default() -> Self {
        Self {
            counts: true,
            distinct: true,
            numeric: true,
            top_values: true,
            top_n: default_top(),
        }
    }
}

/// 一列的剖析结果。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ColumnProfile {
    pub column: String,
    pub type_name: Option<String>,
    pub total: u64,
    pub non_null: u64,
    pub nulls: u64,
    pub distinct: Option<u64>,
    pub min: Option<String>,
    pub max: Option<String>,
    pub avg: Option<String>,
    /// 最常见的值及次数。
    pub top: Vec<(String, u64)>,
}

/// 生成一列的统计 SQL。
///
/// 一次查询算完所有统计，而不是每项一条：往返次数少一个量级。
pub fn profile_sql(
    driver: &dyn crate::driver::Driver,
    namespace: Option<&str>,
    table: &str,
    column: &crate::driver::ColumnInfo,
    options: ProfileOptions,
) -> String {
    let quoted = driver.quote_ident(&column.name);
    let target = driver.qualified(namespace, table);
    let mut parts = vec![String::from("COUNT(*)")];

    if options.counts {
        parts.push(format!("COUNT({quoted})"));
    }
    if options.distinct {
        parts.push(format!("COUNT(DISTINCT {quoted})"));
    }
    if options.numeric && is_numeric(column.type_name.as_deref()) {
        parts.push(format!("MIN({quoted})"));
        parts.push(format!("MAX({quoted})"));
        parts.push(format!("AVG({quoted})"));
    } else if options.numeric {
        // 非数值列也能算 min/max：字符串的字典序有意义，日期同理。
        parts.push(format!("MIN({quoted})"));
        parts.push(format!("MAX({quoted})"));
    }

    format!("SELECT {} FROM {target}", parts.join(", "))
}

/// 生成 Top N 值的 SQL。
pub fn top_values_sql(
    driver: &dyn crate::driver::Driver,
    namespace: Option<&str>,
    table: &str,
    column: &crate::driver::ColumnInfo,
    limit: usize,
) -> String {
    let quoted = driver.quote_ident(&column.name);
    format!(
        "SELECT {quoted}, COUNT(*) AS cnt FROM {} \
         WHERE {quoted} IS NOT NULL \
         GROUP BY {quoted} ORDER BY cnt DESC LIMIT {limit}",
        driver.qualified(namespace, table)
    )
}

/// 类型看起来是数值吗。
///
/// 只看类型名的主词，不能让 `interval`、`point` 这类名字里带 `int` 的类型
/// 被当成数值——对它们算 `AVG()` 会直接报错。
fn is_numeric(type_name: Option<&str>) -> bool {
    let Some(type_name) = type_name else {
        return false;
    };
    let lower = type_name.trim().to_ascii_lowercase();
    let base = lower
        .split(|c: char| c == '(' || c.is_whitespace())
        .next()
        .unwrap_or("");
    matches!(
        base,
        "int"
            | "int2"
            | "int4"
            | "int8"
            | "integer"
            | "bigint"
            | "smallint"
            | "tinyint"
            | "mediumint"
            | "smallserial"
            | "bigserial"
            | "serial"
            | "decimal"
            | "dec"
            | "numeric"
            | "number"
            | "float"
            | "double"
            | "real"
            | "money"
    ) || base.starts_with("uint")
        || base.starts_with("float")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::ColumnInfo;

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

    fn numeric_column() -> ColumnInfo {
        ColumnInfo::new("amount", Some(String::from("decimal(10,2)")))
    }

    fn text_column() -> ColumnInfo {
        ColumnInfo::new("name", Some(String::from("varchar(50)")))
    }

    #[test]
    fn numeric_column_gets_avg() {
        let sql = profile_sql(&Stub, None, "orders", &numeric_column(), ProfileOptions::default());
        assert!(sql.contains("AVG("), "{sql}");
        assert!(sql.contains("MIN("), "{sql}");
        assert!(sql.contains("MAX("), "{sql}");
    }

    #[test]
    fn text_column_has_no_avg() {
        let sql = profile_sql(&Stub, None, "users", &text_column(), ProfileOptions::default());
        assert!(!sql.contains("AVG("), "文本列不该算平均值: {sql}");
        assert!(sql.contains("MIN("), "但字典序的最小值有意义: {sql}");
    }

    #[test]
    fn distinct_can_be_disabled() {
        let options = ProfileOptions {
            distinct: false,
            ..ProfileOptions::default()
        };
        let sql = profile_sql(&Stub, None, "t", &text_column(), options);
        assert!(!sql.contains("DISTINCT"), "{sql}");
    }

    #[test]
    fn top_values_sql_has_group_by() {
        let sql = top_values_sql(&Stub, None, "users", &text_column(), 5);
        assert!(sql.contains("GROUP BY"), "{sql}");
        assert!(sql.contains("ORDER BY cnt DESC"), "{sql}");
        assert!(sql.contains("LIMIT 5"), "{sql}");
        assert!(sql.contains("IS NOT NULL"), "空值不该进统计: {sql}");
    }

    #[test]
    fn numeric_detection() {
        assert!(is_numeric(Some("int")));
        assert!(is_numeric(Some("BIGINT UNSIGNED")));
        assert!(is_numeric(Some("decimal(10,2)")));
        assert!(is_numeric(Some("double precision")));
        assert!(!is_numeric(Some("varchar(50)")));
        assert!(!is_numeric(Some("text")));
        assert!(!is_numeric(None));
        // 名字里带 int 但不是数值的类型。
        assert!(!is_numeric(Some("interval")));
        assert!(!is_numeric(Some("point")));
        assert!(!is_numeric(Some("bigint[]")), "数组列不该直接 AVG");
    }
}