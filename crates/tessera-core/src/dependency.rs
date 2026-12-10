//! 对象依赖：DROP / 重建某个对象时，哪些对象会被牵连。
//!
//! 目前只有 PostgreSQL 实现（`pg_depend` + `pg_identify_object`），但类型放在
//! core，后续 MySQL（`information_schema` 外键）可以复用同一份 DTO。

use serde::{Deserialize, Serialize};

/// 一条依赖关系里的对象。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ObjectDependency {
    /// `pg_identify_object` 的类型原文：table / view / sequence / index /
    /// function / type / table constraint / table column default / rule …
    pub kind: String,
    pub schema: Option<String>,
    pub name: String,
    /// 完整标识，例如 `public.orders.id` 或 `orders_user_fk on orders`。
    pub identity: String,
    /// 依赖类型：n 普通 / a 自动 / i 内部。
    pub dependency_type: String,
    /// 当前对象内部产生依赖的部分（列名），没有则为空。
    pub detail: Option<String>,
}

/// 一个对象的双向依赖。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ObjectDependencies {
    /// 当前对象需要的对象（它依赖谁）。
    pub uses: Vec<ObjectDependency>,
    /// 依赖当前对象的对象（谁依赖它，DROP 时会被牵连）。
    pub used_by: Vec<ObjectDependency>,
}
