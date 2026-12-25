//! Process-wide log sink.
//!
//! The TUI owns the terminal, so nothing may write to stdout/stderr while it is
//! running. Code without a `tui_tx` handle logs through here instead.

use crate::types::{BotEvent, LogLevel};
use std::sync::OnceLock;
use tokio::sync::mpsc::UnboundedSender;

static SINK: OnceLock<UnboundedSender<BotEvent>> = OnceLock::new();

pub fn init(tx: UnboundedSender<BotEvent>) {
    let _ = SINK.set(tx);
}

fn send(level: LogLevel, msg: String) {
    if let Some(tx) = SINK.get() {
        let _ = tx.send(BotEvent::Log(level, msg));
    }
}

pub fn warn(msg: impl Into<String>) {
    send(LogLevel::Warn, msg.into());
}

pub fn error(msg: impl Into<String>) {
    send(LogLevel::Error, msg.into());
}
