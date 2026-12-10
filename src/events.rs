//! Event bus: camera status, motion, recording and system messages. Streamed to
//! the dashboard over Server-Sent Events and appended to `events.jsonl`.

use std::collections::VecDeque;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::broadcast;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Event {
    pub id: u64,
    pub time: DateTime<Local>,
    /// camera | motion | recording | system | snapshot
    pub kind: String,
    pub camera: Option<String>,
    pub message: String,
    #[serde(default)]
    pub data: Value,
}

pub struct EventBus {
    tx: broadcast::Sender<Event>,
    recent: Mutex<VecDeque<Event>>,
    next: AtomicU64,
    log: Option<PathBuf>,
}

const KEEP: usize = 1000;

impl EventBus {
    pub fn new(log: Option<PathBuf>) -> Self {
        let mut recent = VecDeque::new();
        let mut next = 1;
        if let Some(path) = &log
            && let Ok(text) = std::fs::read_to_string(path)
        {
            for line in text
                .lines()
                .rev()
                .take(KEEP)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
            {
                if let Ok(event) = serde_json::from_str::<Event>(line) {
                    next = next.max(event.id + 1);
                    recent.push_back(event);
                }
            }
            // Keep the log from growing forever.
            if text.lines().count() > KEEP * 20 {
                let tail: Vec<&str> = text.lines().rev().take(KEEP * 5).collect();
                let tail: Vec<&str> = tail.into_iter().rev().collect();
                let _ = std::fs::write(path, tail.join("\n") + "\n");
            }
        }
        Self {
            tx: broadcast::channel(256).0,
            recent: Mutex::new(recent),
            next: AtomicU64::new(next),
            log,
        }
    }

    pub fn emit(&self, kind: &str, camera: Option<&str>, message: impl Into<String>, data: Value) {
        let event = Event {
            id: self.next.fetch_add(1, Ordering::Relaxed),
            time: Local::now(),
            kind: kind.into(),
            camera: camera.map(str::to_string),
            message: message.into(),
            data,
        };
        tracing::info!(kind, camera = camera.unwrap_or("-"), "{}", event.message);
        if let Some(path) = &self.log
            && let Ok(mut file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
            && let Ok(line) = serde_json::to_string(&event)
        {
            let _ = writeln!(file, "{line}");
        }
        {
            let mut recent = self.recent.lock().unwrap();
            recent.push_back(event.clone());
            while recent.len() > KEEP {
                recent.pop_front();
            }
        }
        let _ = self.tx.send(event);
    }

    /// Broadcast without persisting (frequent state refreshes).
    pub fn pulse(&self, kind: &str, camera: Option<&str>, data: Value) {
        let event = Event {
            id: 0,
            time: Local::now(),
            kind: kind.into(),
            camera: camera.map(str::to_string),
            message: String::new(),
            data,
        };
        let _ = self.tx.send(event);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.tx.subscribe()
    }

    pub fn recent(&self, camera: Option<&str>, kind: Option<&str>, limit: usize) -> Vec<Event> {
        let recent = self.recent.lock().unwrap();
        recent
            .iter()
            .rev()
            .filter(|e| camera.is_none_or(|c| e.camera.as_deref() == Some(c)))
            .filter(|e| kind.is_none_or(|k| e.kind == k))
            .take(limit)
            .cloned()
            .collect()
    }
}
