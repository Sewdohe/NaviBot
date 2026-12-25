//! Fans log lines out to everyone watching: the TUI, web panel tabs, or stdout.

use crate::types::LogLevel;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::broadcast;

const KEEP: usize = 500;

#[derive(Clone, Debug, serde::Serialize)]
pub struct LogLine {
    pub id: u64,
    /// Unix time in milliseconds
    pub time: u64,
    pub level: LogLevel,
    pub text: String,
}

#[derive(Clone)]
pub struct LogHub {
    recent: Arc<Mutex<VecDeque<LogLine>>>,
    live: broadcast::Sender<LogLine>,
}

impl Default for LogHub {
    fn default() -> Self {
        Self { recent: Default::default(), live: broadcast::channel(256).0 }
    }
}

impl LogHub {
    pub fn push(&self, level: LogLevel, text: String) {
        let mut recent = self.recent.lock().unwrap();
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or_default();
        // IDs start from the clock so they keep rising across restarts and a
        // browser that reconnects never skips new lines.
        let id = recent.back().map_or(time, |l| l.id + 1);
        let line = LogLine { id, time, level, text };
        recent.push_back(line.clone());
        if recent.len() > KEEP {
            recent.pop_front();
        }
        let _ = self.live.send(line);
    }

    /// Everything after `last_id`, plus a feed of new lines with no gap between.
    pub fn subscribe(&self, last_id: u64) -> (Vec<LogLine>, broadcast::Receiver<LogLine>) {
        let recent = self.recent.lock().unwrap();
        let backlog = recent.iter().filter(|l| l.id > last_id).cloned().collect();
        (backlog, self.live.subscribe())
    }
}
