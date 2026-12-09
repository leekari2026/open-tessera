//! tessera-drivers：数据库驱动实现与注册。
//!
//! 这里用 Cargo feature 决定编入哪些驱动，后续可替换为基于 `libloading`
//! 的 C ABI 插件（见 docs/ARCHITECTURE.md 的 Roadmap）。

#[cfg(feature = "clickhouse")]
pub mod clickhouse;
#[cfg(feature = "mongodb")]
pub mod mongodb;
#[cfg(feature = "mysql")]
pub mod mysql;
#[cfg(feature = "postgres")]
pub mod pg_debug;
#[cfg(feature = "postgres")]
pub mod postgres;
#[cfg(feature = "redis")]
pub mod redis;
#[cfg(feature = "sqlite")]
pub mod sqlite;

pub mod http_tunnel;
pub mod ssh;
pub mod tls;

use tessera_core::DriverRegistry;

/// 注册当前编译启用的全部驱动。
pub fn default_registry() -> DriverRegistry {
    let mut registry = DriverRegistry::new();
    #[cfg(feature = "sqlite")]
    registry.register(Box::new(sqlite::SqliteDriver));
    #[cfg(feature = "mysql")]
    registry.register(Box::new(mysql::MySqlDriver));
    #[cfg(feature = "postgres")]
    registry.register(Box::new(postgres::PostgresDriver));
    #[cfg(feature = "clickhouse")]
    registry.register(Box::new(clickhouse::ClickHouseDriver));
    #[cfg(feature = "redis")]
    registry.register(Box::new(redis::RedisDriver));
    #[cfg(feature = "mongodb")]
    registry.register(Box::new(mongodb::MongoDriver));
    registry
}