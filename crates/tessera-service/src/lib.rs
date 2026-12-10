//! Tessera 的无界面命令层。
//!
//! 命令实现曾经挂在桌面壳里。为了让 Electron 壳和未来的 CLI/远程模式
//! 复用同一份实现，这里把它们抽出来；命令的签名和行为保持不变，
//! `State` / `AppHandle` 由 `tessera-host-shim` 提供，不依赖 GUI 框架。

pub mod ai;
pub mod commands;
pub mod debug;
pub mod dto;
pub mod encoding;
pub mod i18n;
pub mod import;
pub mod logging;
pub mod memory;
pub mod objects;
pub mod state;
pub mod transfer_export;
pub mod xlsx;
