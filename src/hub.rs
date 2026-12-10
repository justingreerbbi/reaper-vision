//! On-demand fan-out of a camera stream.
//!
//! A source only runs while somebody holds a [`Lease`] on the hub's demand.
//! Each new subscriber first receives the cached group-of-pictures so decoding
//! starts instantly at a keyframe.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use tokio::sync::{broadcast, watch};

use crate::media::{StreamInfo, VideoFrame};

/// Reference-counted interest in something that is expensive to keep running.
pub struct Demand {
    count: watch::Sender<usize>,
}

impl Demand {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            count: watch::channel(0).0,
        })
    }

    pub fn lease(self: &Arc<Self>) -> Lease {
        self.count.send_modify(|count| *count += 1);
        Lease(Arc::clone(self))
    }

    pub fn watch(&self) -> watch::Receiver<usize> {
        self.count.subscribe()
    }

    /// Wait until somebody wants this.
    pub async fn wanted(&self) {
        let mut rx = self.watch();
        let _ = rx.wait_for(|count| *count > 0).await;
    }

    /// Wait until nobody has wanted this for `linger`.
    pub async fn idle_for(&self, linger: Duration) {
        let mut rx = self.watch();
        loop {
            let _ = rx.wait_for(|count| *count == 0).await;
            let woke = tokio::time::timeout(linger, rx.wait_for(|count| *count > 0)).await;
            if woke.is_err() {
                return;
            }
        }
    }
}

pub struct Lease(Arc<Demand>);

impl Drop for Lease {
    fn drop(&mut self) {
        self.0
            .count
            .send_modify(|count| *count = count.saturating_sub(1));
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct HubStats {
    pub running: bool,
    pub fps: f32,
    pub kbps: u32,
    pub frames: u64,
}

pub struct StreamHub {
    pub name: String,
    pub demand: Arc<Demand>,
    tx: broadcast::Sender<VideoFrame>,
    gop: Mutex<Vec<VideoFrame>>,
    pub info: watch::Sender<StreamInfo>,
    window: Mutex<VecDeque<(Instant, usize)>>,
    frames: std::sync::atomic::AtomicU64,
    running: watch::Sender<bool>,
}

pub struct Subscription {
    pub _lease: Lease,
    pub backlog: Vec<VideoFrame>,
    pub rx: broadcast::Receiver<VideoFrame>,
}

const MAX_GOP_FRAMES: usize = 600;

impl StreamHub {
    pub fn new(name: impl Into<String>) -> Arc<Self> {
        Arc::new(Self {
            name: name.into(),
            demand: Demand::new(),
            tx: broadcast::channel(512).0,
            gop: Mutex::new(Vec::new()),
            info: watch::channel(StreamInfo::default()).0,
            window: Mutex::new(VecDeque::new()),
            frames: Default::default(),
            running: watch::channel(false).0,
        })
    }

    pub fn publish(&self, frame: VideoFrame) {
        {
            let mut gop = self.gop.lock().unwrap();
            if frame.keyframe {
                gop.clear();
            }
            if gop.len() < MAX_GOP_FRAMES && (frame.keyframe || !gop.is_empty()) {
                gop.push(frame.clone());
            }
        }
        {
            let now = Instant::now();
            let mut window = self.window.lock().unwrap();
            window.push_back((now, frame.data.len()));
            while window
                .front()
                .is_some_and(|(at, _)| now - *at > Duration::from_secs(3))
            {
                window.pop_front();
            }
        }
        self.frames
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if let Some(codec) = Some(frame.codec) {
            self.info.send_if_modified(|info| {
                if info.codec != Some(codec) {
                    info.codec = Some(codec);
                    true
                } else {
                    false
                }
            });
        }
        let _ = self.tx.send(frame);
    }

    pub fn subscribe(&self) -> Subscription {
        let lease = self.demand.lease();
        let gop = self.gop.lock().unwrap();
        // Subscribe while holding the GOP lock so no frame falls between the two.
        let rx = self.tx.subscribe();
        Subscription {
            _lease: lease,
            backlog: gop.clone(),
            rx,
        }
    }

    pub fn set_running(&self, running: bool) {
        self.running.send_if_modified(|current| {
            let changed = *current != running;
            *current = running;
            changed
        });
        if !running {
            self.gop.lock().unwrap().clear();
            self.window.lock().unwrap().clear();
        }
    }

    pub fn stats(&self) -> HubStats {
        let window = self.window.lock().unwrap();
        let (fps, kbps) = match (window.front(), window.back()) {
            (Some(first), Some(last)) if window.len() > 1 => {
                let secs = (last.0 - first.0).as_secs_f32().max(0.001);
                let bytes: usize = window.iter().skip(1).map(|(_, n)| n).sum();
                (
                    (window.len() - 1) as f32 / secs,
                    (bytes as f32 * 8.0 / secs / 1000.0) as u32,
                )
            }
            _ => (0.0, 0),
        };
        HubStats {
            running: *self.running.borrow(),
            fps: (fps * 10.0).round() / 10.0,
            kbps,
            frames: self.frames.load(std::sync::atomic::Ordering::Relaxed),
        }
    }
}
