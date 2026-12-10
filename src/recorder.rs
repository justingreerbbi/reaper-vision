//! Per-camera recorder: continuous, motion-triggered (with pre-roll) or manual.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, Local};
use serde::Serialize;
use serde_json::json;
use tokio::io::AsyncWriteExt;
use tokio::sync::{broadcast::error::RecvError, watch};

use crate::config::{CameraConfig, RecordMode, StorageConfig, StreamChoice};
use crate::events::EventBus;
use crate::hub::StreamHub;
use crate::media::VideoFrame;
use crate::storage::{SegmentMeta, Storage};
use crate::ts::TsMuxer;

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct RecorderState {
    pub armed: bool,
    pub recording: bool,
    pub reason: Option<String>,
    pub since: Option<DateTime<Local>>,
    pub file: Option<String>,
    #[serde(skip)]
    pub path: Option<PathBuf>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct MotionState {
    pub active: bool,
    /// e.g. ["motion", "people"]
    pub kinds: Vec<String>,
    #[serde(skip)]
    pub last_active: Option<Instant>,
    pub last_seen: Option<DateTime<Local>>,
}

pub struct Recorder {
    pub state: watch::Sender<RecorderState>,
    pub manual: watch::Sender<bool>,
}

pub struct RecorderInputs {
    pub camera: String,
    pub config: watch::Receiver<CameraConfig>,
    pub storage_config: watch::Receiver<StorageConfig>,
    pub main: Arc<StreamHub>,
    pub sub: Arc<StreamHub>,
    pub motion: watch::Receiver<MotionState>,
    pub storage: Arc<Storage>,
    pub events: Arc<EventBus>,
}

struct Segment {
    file: tokio::io::BufWriter<tokio::fs::File>,
    path: PathBuf,
    mux: TsMuxer,
    started: Instant,
    meta: SegmentMeta,
    last_frame: Instant,
}

const MAX_PREROLL_BYTES: usize = 96 * 1024 * 1024;

impl Recorder {
    pub fn start(inputs: RecorderInputs) -> Arc<Self> {
        let recorder = Arc::new(Self {
            state: watch::channel(RecorderState::default()).0,
            manual: watch::channel(false).0,
        });
        let task = Arc::clone(&recorder);
        tokio::spawn(async move { task.run(inputs).await });
        recorder
    }

    fn armed(config: &CameraConfig, manual: bool) -> bool {
        config.enabled && (manual || config.record_mode != RecordMode::Off)
    }

    async fn run(self: Arc<Self>, mut inputs: RecorderInputs) {
        let mut manual_rx = self.manual.subscribe();
        loop {
            let armed = Self::armed(&inputs.config.borrow(), *manual_rx.borrow());
            if !armed {
                self.state.send_modify(|s| {
                    *s = RecorderState::default();
                });
                tokio::select! {
                    r = inputs.config.changed() => if r.is_err() { return },
                    _ = manual_rx.changed() => {}
                }
                continue;
            }
            self.state.send_modify(|s| s.armed = true);
            self.armed_loop(&mut inputs, &mut manual_rx).await;
        }
    }

    async fn armed_loop(&self, inputs: &mut RecorderInputs, manual_rx: &mut watch::Receiver<bool>) {
        let stream_choice = inputs.config.borrow().record_stream;
        let hub = match stream_choice {
            StreamChoice::Main => Arc::clone(&inputs.main),
            StreamChoice::Sub => Arc::clone(&inputs.sub),
        };
        let mut sub = hub.subscribe();
        let mut gops: VecDeque<Vec<VideoFrame>> = VecDeque::new();
        for frame in std::mem::take(&mut sub.backlog) {
            push_preroll(&mut gops, frame);
        }
        let mut segment: Option<Segment> = None;
        let mut resync = false;
        let mut tick = tokio::time::interval(Duration::from_secs(1));

        loop {
            let config = inputs.config.borrow().clone();
            let manual = *manual_rx.borrow();
            if !Self::armed(&config, manual) || config.record_stream != stream_choice {
                break;
            }
            tokio::select! {
                frame = sub.rx.recv() => {
                    let frame = match frame {
                        Ok(frame) => frame,
                        Err(RecvError::Lagged(n)) => {
                            tracing::warn!("{}: recorder fell behind by {n} frames", inputs.camera);
                            resync = true;
                            continue;
                        }
                        Err(RecvError::Closed) => break,
                    };
                    if resync && !frame.keyframe {
                        continue;
                    }
                    resync = false;
                    let want = self.should_record(&config, manual, &inputs.motion.borrow());
                    if let Some(seg) = segment.as_mut() {
                        let seg_len = Duration::from_secs(inputs.storage_config.borrow().segment_minutes.max(1) as u64 * 60);
                        if frame.keyframe && (seg.started.elapsed() >= seg_len || seg.meta.codec != Some(frame.codec)) {
                            let reason = seg.meta.reason.clone();
                            self.close(segment.take(), inputs).await;
                            if want.is_some() {
                                segment = self.open(inputs, &reason, &hub, Vec::new()).await;
                            }
                        }
                    }
                    if let Some(seg) = segment.as_mut() {
                        if let Err(err) = write_frame(seg, &frame).await {
                            self.fail(inputs, format!("write failed: {err}"));
                            self.close(segment.take(), inputs).await;
                        }
                        continue;
                    }
                    push_preroll(&mut gops, frame);
                    trim_preroll(&mut gops, config.pre_roll_secs);
                    if let Some(reason) = want
                        && gops.front().is_some_and(|g| g.first().is_some_and(|f| f.keyframe)) {
                            let backlog: Vec<VideoFrame> = gops.drain(..).flatten().collect();
                            segment = self.open(inputs, &reason, &hub, backlog).await;
                        }
                }
                _ = tick.tick() => {
                    let want = self.should_record(&config, manual, &inputs.motion.borrow());
                    if let Some(seg) = segment.as_ref() {
                        let stalled = seg.last_frame.elapsed() > Duration::from_secs(15);
                        if want.is_none() || stalled {
                            if stalled {
                                tracing::warn!("{}: no video for 15 s, closing segment", inputs.camera);
                            }
                            self.close(segment.take(), inputs).await;
                        }
                    }
                }
                r = inputs.config.changed() => if r.is_err() { break },
                _ = manual_rx.changed() => {}
                _ = inputs.motion.changed() => {}
            }
        }
        self.close(segment.take(), inputs).await;
    }

    fn should_record(
        &self,
        config: &CameraConfig,
        manual: bool,
        motion: &MotionState,
    ) -> Option<String> {
        if manual {
            return Some("manual".into());
        }
        match config.record_mode {
            RecordMode::Off => None,
            RecordMode::Continuous => Some("continuous".into()),
            RecordMode::Motion => {
                let recent = motion.active
                    || motion.last_active.is_some_and(|at| {
                        at.elapsed() < Duration::from_secs(config.post_roll_secs as u64)
                    });
                recent.then(|| "motion".into())
            }
        }
    }

    async fn open(
        &self,
        inputs: &RecorderInputs,
        reason: &str,
        hub: &Arc<StreamHub>,
        backlog: Vec<VideoFrame>,
    ) -> Option<Segment> {
        let start = Local::now()
            - chrono::Duration::microseconds(match (backlog.first(), backlog.last()) {
                (Some(a), Some(b)) => b.ts_us.saturating_sub(a.ts_us) as i64,
                _ => 0,
            });
        let path = inputs
            .storage
            .new_segment_path(&inputs.camera, start, reason);
        let file = match tokio::fs::File::create(&path).await {
            Ok(file) => file,
            Err(err) => {
                self.fail(inputs, format!("cannot create {}: {err}", path.display()));
                return None;
            }
        };
        let info = hub.info.borrow().clone();
        let codec = backlog.first().map(|f| f.codec).or(info.codec)?;
        let mut seg = Segment {
            file: tokio::io::BufWriter::with_capacity(1 << 20, file),
            path: path.clone(),
            mux: TsMuxer::new(codec),
            started: Instant::now(),
            meta: SegmentMeta {
                camera: inputs.camera.clone(),
                start,
                end: start,
                reason: reason.into(),
                codec: Some(codec),
                width: info.width,
                height: info.height,
                frames: 0,
            },
            last_frame: Instant::now(),
        };
        for frame in &backlog {
            if write_frame(&mut seg, frame).await.is_err() {
                break;
            }
        }
        let rel = path
            .strip_prefix(inputs.storage.root())
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        self.state.send_modify(|s| {
            s.recording = true;
            s.reason = Some(reason.into());
            s.since = Some(start);
            s.file = Some(rel.clone());
            s.path = Some(path.clone());
            s.error = None;
        });
        inputs.events.emit(
            "recording",
            Some(&inputs.camera),
            format!("Recording started ({reason})"),
            json!({ "active": true, "reason": reason, "file": rel }),
        );
        Some(seg)
    }

    async fn close(&self, segment: Option<Segment>, inputs: &RecorderInputs) {
        let Some(mut seg) = segment else { return };
        let _ = seg.file.flush().await;
        drop(seg.file);
        seg.meta.end = Local::now();
        let secs = (seg.meta.end - seg.meta.start).num_seconds();
        self.state.send_modify(|s| {
            s.recording = false;
            s.reason = None;
            s.since = None;
            s.file = None;
            s.path = None;
        });
        inputs.events.emit(
            "recording",
            Some(&inputs.camera),
            format!("Recording saved ({}, {}s)", seg.meta.reason, secs),
            json!({ "active": false, "reason": seg.meta.reason, "seconds": secs }),
        );
        let storage = Arc::clone(&inputs.storage);
        tokio::spawn(async move { storage.finalize(seg.path, Some(seg.meta)).await });
    }

    fn fail(&self, inputs: &RecorderInputs, message: String) {
        tracing::error!("{}: {message}", inputs.camera);
        self.state.send_modify(|s| s.error = Some(message.clone()));
        inputs.events.emit(
            "recording",
            Some(&inputs.camera),
            format!("Recording error: {message}"),
            json!({ "error": true }),
        );
    }
}

async fn write_frame(seg: &mut Segment, frame: &VideoFrame) -> std::io::Result<()> {
    if seg.meta.codec != Some(frame.codec) {
        return Ok(());
    }
    let bytes = seg.mux.frame(&frame.data, frame.ts_us, frame.keyframe);
    seg.file.write_all(&bytes).await?;
    seg.meta.frames += 1;
    seg.last_frame = Instant::now();
    Ok(())
}

fn push_preroll(gops: &mut VecDeque<Vec<VideoFrame>>, frame: VideoFrame) {
    if frame.keyframe {
        gops.push_back(vec![frame]);
    } else if let Some(gop) = gops.back_mut() {
        gop.push(frame);
    }
}

/// Keep just enough whole GOPs to cover `secs` of pre-roll.
fn trim_preroll(gops: &mut VecDeque<Vec<VideoFrame>>, secs: u32) {
    let newest = gops
        .back()
        .and_then(|g| g.last())
        .map(|f| f.ts_us)
        .unwrap_or(0);
    let window = secs as u64 * 1_000_000;
    while gops.len() > 1 {
        let second_start = gops[1].first().map(|f| f.ts_us).unwrap_or(0);
        if newest.saturating_sub(second_start) >= window {
            gops.pop_front();
        } else {
            break;
        }
    }
    let mut bytes: usize = gops.iter().flatten().map(|f| f.data.len()).sum();
    while bytes > MAX_PREROLL_BYTES && gops.len() > 1 {
        if let Some(gop) = gops.pop_front() {
            bytes -= gop.iter().map(|f| f.data.len()).sum::<usize>();
        }
    }
    if secs == 0 {
        while gops.len() > 1 {
            gops.pop_front();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::Codec;
    use bytes::Bytes;

    fn frame(ts_secs: f64, keyframe: bool) -> VideoFrame {
        VideoFrame {
            codec: Codec::H264,
            keyframe,
            ts_us: (ts_secs * 1e6) as u64,
            data: Bytes::from_static(&[0; 10]),
        }
    }

    #[test]
    fn preroll_keeps_whole_gops_covering_window() {
        let mut gops = VecDeque::new();
        for i in 0..40 {
            let t = i as f64 * 0.5;
            push_preroll(&mut gops, frame(t, i % 4 == 0));
            trim_preroll(&mut gops, 5);
        }
        // newest frame at 19.5 s; GOPs start every 2 s. Need a GOP starting at or before 14.5 s.
        let start = gops.front().unwrap()[0].ts_us as f64 / 1e6;
        assert!((12.0..=14.5).contains(&start), "start {start}");
        assert!(gops.front().unwrap()[0].keyframe);
    }
}
