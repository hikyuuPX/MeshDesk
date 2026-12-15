//! 剪贴板自动同步：定时轮询本机剪贴板，变化时推给当前对端链路。
//!
//! 只做「变化检测」不做内容解释：文本与上次已知值不同就推送一次。
//! 本地写入（IPC、CLI）和对端推送写入都会更新已知值，因此不会来回回环。

use std::time::Duration;

use meshdesk_core::protocol::PeerMessage;
use tokio::time::{self, MissedTickBehavior};

use crate::state::AppState;

/// 轮询间隔。剪贴板是尽力而为的同步，不需要更细的粒度。
const POLL_INTERVAL: Duration = Duration::from_millis(400);

/// 启动后台轮询任务；当前剪贴板内容只作为基准，不会在启动时推送。
pub fn spawn(state: AppState) {
    tokio::spawn(async move {
        if let Err(err) = state.clipboard_prime() {
            tracing::warn!(error = %err, "读取初始剪贴板失败，自动同步仍会继续");
        }
        let mut ticker = time::interval(POLL_INTERVAL);
        ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
        loop {
            ticker.tick().await;
            match state.clipboard_poll() {
                Ok(Some(text)) => {
                    if state.send_to_peer(PeerMessage::clipboard(text)) {
                        tracing::debug!("剪贴板变化已推送到对端");
                    }
                }
                Ok(None) => {}
                Err(err) => tracing::debug!(error = %err, "轮询剪贴板失败"),
            }
        }
    });
}
