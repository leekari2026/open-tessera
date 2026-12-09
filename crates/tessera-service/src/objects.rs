//! 长尾服务器对象（事件 / 表空间 / 扩展）的桌面端命令。
//!
//! 对应 Navicat 功能区「其它」与数据库右键「管理扩展」（手册 p50 / p68）。
//! 目录与定义都走会话 actor：连接正忙时排队，超时按错误返回，不阻塞 UI。

use std::sync::mpsc::channel;
use std::time::Duration;

use serde::Serialize;
use hostshim::State;
use tessera_core::server_object::{AvailableExtension, ServerObject, ServerObjectKind};
use tessera_core::session::SessionCommand;

use crate::state::AppState;

/// 目录里的一条长尾对象；`fields` 顺序与前端列头声明一致。
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ServerObjectDto {
    pub name: String,
    pub kind: String,
    pub fields: Vec<String>,
}

impl From<&ServerObject> for ServerObjectDto {
    fn from(object: &ServerObject) -> Self {
        Self {
            name: object.name.clone(),
            kind: object.kind.as_str().to_string(),
            fields: object.fields.clone(),
        }
    }
}

/// 可安装扩展（管理扩展对话框的左列表）。
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AvailableExtensionDto {
    pub name: String,
    pub default_version: String,
    pub installed_version: Option<String>,
    pub comment: Option<String>,
}

impl From<&AvailableExtension> for AvailableExtensionDto {
    fn from(extension: &AvailableExtension) -> Self {
        Self {
            name: extension.name.clone(),
            default_version: extension.default_version.clone(),
            installed_version: extension.installed_version.clone(),
            comment: extension.comment.clone(),
        }
    }
}

fn parse_kind(kind: &str) -> Result<ServerObjectKind, String> {
    ServerObjectKind::parse(kind).ok_or_else(|| format!("未知的对象类型: {kind}"))
}

/// 列出命名空间下的长尾对象。
#[hostshim::command(rename_all = "camelCase", async)]
pub fn server_objects(
    state: State<'_, AppState>,
    conn_id: String,
    namespace: Option<String>,
    kind: String,
) -> Result<Vec<ServerObjectDto>, String> {
    let kind = parse_kind(&kind)?;
    let (tx, rx) = channel();
    let sent = state.with_session(&conn_id, |session| {
        session.handle.send(SessionCommand::ServerObjects {
            namespace,
            kind,
            reply: tx,
        })
    })?;
    if !sent {
        return Err(format!("连接已断开: {conn_id}"));
    }
    let objects = rx
        .recv_timeout(Duration::from_secs(120))
        .map_err(|_| String::from("读取对象目录超时：连接可能正在执行其他语句"))?
        .map_err(|e| e.to_string())?;
    Ok(objects.iter().map(ServerObjectDto::from).collect())
}

/// 长尾对象的定义语句。
#[hostshim::command(rename_all = "camelCase", async)]
pub fn server_object_ddl(
    state: State<'_, AppState>,
    conn_id: String,
    namespace: Option<String>,
    kind: String,
    name: String,
) -> Result<String, String> {
    let kind = parse_kind(&kind)?;
    let (tx, rx) = channel();
    let sent = state.with_session(&conn_id, |session| {
        session.handle.send(SessionCommand::ServerObjectDdl {
            namespace,
            kind,
            name,
            reply: tx,
        })
    })?;
    if !sent {
        return Err(format!("连接已断开: {conn_id}"));
    }
    rx.recv_timeout(Duration::from_secs(120))
        .map_err(|_| String::from("读取对象定义超时：连接可能正在执行其他语句"))?
        .map_err(|e| e.to_string())
}

/// 可安装扩展清单（PostgreSQL）。
#[hostshim::command(rename_all = "camelCase", async)]
pub fn available_extensions(
    state: State<'_, AppState>,
    conn_id: String,
) -> Result<Vec<AvailableExtensionDto>, String> {
    let (tx, rx) = channel();
    let sent = state.with_session(&conn_id, |session| {
        session.handle.send(SessionCommand::AvailableExtensions { reply: tx })
    })?;
    if !sent {
        return Err(format!("连接已断开: {conn_id}"));
    }
    let extensions = rx
        .recv_timeout(Duration::from_secs(120))
        .map_err(|_| String::from("读取扩展清单超时：连接可能正在执行其他语句"))?
        .map_err(|e| e.to_string())?;
    Ok(extensions.iter().map(AvailableExtensionDto::from).collect())
}