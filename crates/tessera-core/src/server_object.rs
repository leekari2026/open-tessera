//! 长尾服务器对象：事件 / 表空间 / 扩展。
//!
//! Navicat 把这些放在功能区「其它」或数据库右键「管理扩展」里（手册 p50 / p68），
//! 不占主对象分组。Tessera 用同一份目录类型承载三类对象：`fields` 的顺序
//! 与前端按 kind 声明的列头一一对应，驱动只负责填值。

/// 长尾对象的种类。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServerObjectKind {
    /// MySQL / MariaDB 的计划事件（`information_schema.EVENTS`）。
    Event,
    /// MySQL InnoDB 表空间（`information_schema.INNODB_TABLESPACES`）。
    Tablespace,
    /// PostgreSQL 已安装扩展（`pg_extension`）。
    Extension,
}

impl ServerObjectKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Event => "event",
            Self::Tablespace => "tablespace",
            Self::Extension => "extension",
        }
    }

    /// 前端 / 命令层传字符串；不认识的名字返回 None，由调用方报错。
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "event" => Some(Self::Event),
            "tablespace" => Some(Self::Tablespace),
            "extension" => Some(Self::Extension),
            _ => None,
        }
    }
}

/// 目录里的一条长尾对象。
#[derive(Debug, Clone, PartialEq)]
pub struct ServerObject {
    pub name: String,
    pub kind: ServerObjectKind,
    /// 附加列的值，顺序见前端 `serverObjectColumns(kind)`。
    pub fields: Vec<String>,
}

/// PostgreSQL 可安装扩展（`pg_available_extensions`），管理扩展对话框的左列表。
#[derive(Debug, Clone, PartialEq)]
pub struct AvailableExtension {
    pub name: String,
    pub default_version: String,
    /// 已安装时为当前版本，否则 None。
    pub installed_version: Option<String>,
    pub comment: Option<String>,
}