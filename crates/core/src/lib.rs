//! MeshDesk 核心类型。
//!
//! 本 crate 不依赖 tokio、不调用平台 API，只描述「协议长什么样」，
//! 以便守护进程、UI 桥、未来的 CLI 共用同一套语义。

pub mod config;
pub mod discovery;
pub mod protocol;

/// 守护进程版本，用于 `/healthz` 与事件流。
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
