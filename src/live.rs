//! Live view: decode a stream hub to MJPEG with ffmpeg while anyone is watching.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use bytes::Bytes;
use tokio::sync::{broadcast::error::RecvError, watch};

use crate::ffmpeg::{Pipe, Push, take_jpegs};
use crate::hub::{Demand, StreamHub};

#[derive(Clone)]
pub struct Jpeg {
    pub seq: u64,
    pub at: Instant,
    pub data: Bytes,
}

impl PartialEq for Jpeg {
    fn eq(&self, other: &Self) -> bool {
        self.seq == other.seq
    }
}

pub struct LiveView {
    pub demand: Arc<Demand>,
    pub frames: watch::Sender<Option<Jpeg>>,
    seq: Arc<AtomicU64>,
}

impl LiveView {
    /// `width` caps the output width; quality is ffmpeg's -q:v (2 best .. 31 worst).
    pub fn start(hub: Arc<StreamHub>, ffmpeg: String, width: u32, quality: u8) -> Arc<Self> {
        let view = Arc::new(Self {
            demand: Demand::new(),
            frames: watch::channel(None).0,
            seq: Arc::new(AtomicU64::new(0)),
        });
        let task_view = Arc::clone(&view);
        tokio::spawn(async move {
            loop {
                task_view.demand.wanted().await;
                tokio::select! {
                    _ = task_view.run(&hub, &ffmpeg, width, quality) => {
                        tokio::time::sleep(Duration::from_millis(500)).await;
                    }
                    _ = task_view.demand.idle_for(Duration::from_secs(8)) => {}
                }
            }
        });
        view
    }

    /// The most recent picture, waiting up to `wait` for one to be produced.
    pub async fn latest(&self, wait: Duration) -> Option<Bytes> {
        let fresh = |f: &Option<Jpeg>| {
            f.as_ref()
                .is_some_and(|f| f.at.elapsed() < Duration::from_secs(2))
        };
        if fresh(&self.frames.borrow()) {
            return self.frames.borrow().as_ref().map(|f| f.data.clone());
        }
        let _lease = self.demand.lease();
        let mut rx = self.frames.subscribe();
        tokio::time::timeout(wait, rx.wait_for(fresh))
            .await
            .ok()?
            .ok()?
            .as_ref()
            .map(|f| f.data.clone())
    }

    async fn run(&self, hub: &Arc<StreamHub>, ffmpeg: &str, width: u32, quality: u8) {
        let mut sub = hub.subscribe();
        let mut pending: Vec<crate::media::VideoFrame> = std::mem::take(&mut sub.backlog);
        // Wait for a first frame to learn the codec.
        let first = if let Some(first) = pending.first().cloned() {
            first
        } else {
            loop {
                match sub.rx.recv().await {
                    Ok(frame) if frame.keyframe => {
                        pending.push(frame.clone());
                        break frame;
                    }
                    Ok(_) | Err(RecvError::Lagged(_)) => continue,
                    Err(RecvError::Closed) => return,
                }
            }
        };
        let codec = first.codec;
        let fps = hub.info.borrow().fps.clamp(1, 60);
        let fps = if fps <= 1 { 15 } else { fps };
        let filter = format!("scale='min({width},iw)':-2");
        let args: Vec<String> = [
            "-hide_banner",
            "-loglevel",
            "warning",
            // Never add `nobuffer` here: with Reolink's raw bitstream ffmpeg's
            // parser then stalls after the first picture ("starting video").
            "-fflags",
            "+discardcorrupt",
            "-err_detect",
            "ignore_err",
            // Tuned on real camera footage for the least delay: no probing wait,
            // no frame reordering, and slice (not frame) threading, because frame
            // threads hold back one picture per thread.
            "-analyzeduration",
            "0",
            "-probesize",
            "32",
            "-flags",
            "low_delay",
            "-thread_type",
            "slice",
        ]
        .iter()
        .map(|s| s.to_string())
        .chain([
            "-framerate".into(),
            fps.to_string(),
            "-f".into(),
            codec.ffmpeg_format().into(),
            "-i".into(),
            "pipe:0".into(),
            "-an".into(),
            "-vf".into(),
            filter,
            "-q:v".into(),
            quality.to_string(),
            "-f".into(),
            "image2pipe".into(),
            "-vcodec".into(),
            "mjpeg".into(),
            "pipe:1".into(),
        ])
        .collect();

        let frames = self.frames.clone();
        let seq = Arc::clone(&self.seq);
        let mut jpeg_buf = Vec::new();
        let pipe = match Pipe::spawn(ffmpeg, &args, &hub.name, move |chunk| {
            jpeg_buf.extend_from_slice(chunk);
            for jpeg in take_jpegs(&mut jpeg_buf) {
                let seq = seq.fetch_add(1, Ordering::Relaxed) + 1;
                frames.send_replace(Some(Jpeg {
                    seq,
                    at: Instant::now(),
                    data: Bytes::from(jpeg),
                }));
            }
        }) {
            Ok(pipe) => pipe,
            Err(err) => {
                tracing::warn!("{}: could not start ffmpeg for live view: {err}", hub.name);
                tokio::time::sleep(Duration::from_secs(5)).await;
                return;
            }
        };
        let mut resync = false;
        for frame in pending {
            match pipe.push(delimited(&frame)) {
                Push::Queued => {}
                Push::Full => resync = true,
                Push::Gone => return,
            }
        }
        loop {
            match sub.rx.recv().await {
                Ok(frame) => {
                    if frame.codec != codec {
                        return; // camera switched codec: restart the decoder
                    }
                    // A dropped frame breaks every frame that references it, so
                    // after any drop skip ahead to the next keyframe.
                    if resync && !frame.keyframe {
                        continue;
                    }
                    match pipe.push(delimited(&frame)) {
                        Push::Queued => resync = false,
                        Push::Full => {
                            tracing::debug!("{}: live decoder behind, resyncing", hub.name);
                            resync = true;
                        }
                        Push::Gone => return,
                    }
                }
                Err(RecvError::Lagged(_)) => resync = true,
                Err(RecvError::Closed) => return,
            }
        }
    }
}

/// The picture's bytes followed by an access unit delimiter. ffmpeg's parser
/// only releases a picture once it sees the start of the next one; the
/// delimiter lets it release each picture at once instead of a frame late.
fn delimited(frame: &crate::media::VideoFrame) -> Vec<u8> {
    let aud: &[u8] = match frame.codec {
        crate::media::Codec::H264 => &[0, 0, 0, 1, 0x09, 0xF0],
        crate::media::Codec::H265 => &[0, 0, 0, 1, 0x46, 0x01, 0x50],
    };
    let mut out = Vec::with_capacity(frame.data.len() + aud.len());
    out.extend_from_slice(&frame.data);
    out.extend_from_slice(aud);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::{Codec, VideoFrame, is_keyframe};

    /// Split a raw Annex-B capture into access units (one per picture).
    fn access_units(codec: Codec, data: &[u8]) -> Vec<Vec<u8>> {
        let mut starts = Vec::new();
        let mut i = 0;
        while i + 3 < data.len() {
            if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
                let begin = if i > 0 && data[i - 1] == 0 { i - 1 } else { i };
                starts.push((begin, i + 3));
                i += 3;
            } else {
                i += 1;
            }
        }
        let mut units = Vec::new();
        let mut unit_start = 0usize;
        let mut seen_vcl = false;
        for &(begin, header) in &starts {
            let (vcl, first_slice) = match codec {
                Codec::H264 => {
                    let t = data[header] & 0x1F;
                    (
                        (1..=5).contains(&t),
                        data.get(header + 1).is_some_and(|b| b & 0x80 != 0),
                    )
                }
                Codec::H265 => {
                    let t = (data[header] >> 1) & 0x3F;
                    (t < 32, data.get(header + 2).is_some_and(|b| b & 0x80 != 0))
                }
            };
            if seen_vcl && (!vcl || first_slice) {
                units.push(data[unit_start..begin].to_vec());
                unit_start = begin;
                seen_vcl = false;
            }
            seen_vcl |= vcl;
        }
        units.push(data[unit_start..].to_vec());
        units
    }

    /// Feed a capture through the live transcoder in real time and report how
    /// far behind the pictures come out.
    /// RV_TEST_STREAM=cam.h264 RV_TEST_FPS=10 cargo test live_latency -- --ignored --nocapture
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn live_latency() {
        let path = std::env::var("RV_TEST_STREAM").expect("RV_TEST_STREAM");
        let fps: u32 = std::env::var("RV_TEST_FPS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(25);
        let codec = if path.ends_with(".hevc") {
            Codec::H265
        } else {
            Codec::H264
        };
        let units = access_units(codec, &std::fs::read(&path).unwrap());
        let total = units.len();
        let hub = StreamHub::new("test/main");
        hub.info.send_modify(|i| i.fps = fps);
        let view = LiveView::start(Arc::clone(&hub), "ffmpeg".into(), 1920, 4);
        let _lease = view.demand.lease();
        tokio::time::sleep(Duration::from_millis(300)).await;
        let arrivals = Arc::new(std::sync::Mutex::new(Vec::<(u64, Instant)>::new()));
        let watcher = {
            let arrivals = Arc::clone(&arrivals);
            let mut rx = view.frames.subscribe();
            tokio::spawn(async move {
                while rx.changed().await.is_ok() {
                    if let Some(f) = rx.borrow_and_update().as_ref() {
                        arrivals.lock().unwrap().push((f.seq, f.at));
                    }
                }
            })
        };
        let mut sent = Vec::new();
        let period = Duration::from_micros(1_000_000 / u64::from(fps));
        let start = Instant::now();
        for (n, unit) in units.into_iter().enumerate() {
            let keyframe = is_keyframe(codec, &unit);
            sent.push(Instant::now());
            hub.publish(VideoFrame {
                codec,
                keyframe,
                ts_us: n as u64 * period.as_micros() as u64,
                data: Bytes::from(unit),
            });
            tokio::time::sleep_until((start + period * (n as u32 + 1)).into()).await;
        }
        tokio::time::sleep(Duration::from_millis(1500)).await;
        watcher.abort();
        let arrivals = arrivals.lock().unwrap().clone();
        let last = view.frames.borrow().as_ref().map(|f| f.seq).unwrap_or(0);
        let mut lat: Vec<u128> = arrivals
            .iter()
            .filter(|(seq, _)| (*seq as usize) <= sent.len() && *seq > 30)
            .map(|(seq, at)| {
                at.saturating_duration_since(sent[*seq as usize - 1])
                    .as_millis()
            })
            .collect();
        lat.sort_unstable();
        let first = arrivals
            .first()
            .map(|(_, at)| at.duration_since(start).as_millis());
        println!(
            "frames {total} -> jpegs {last}; first picture after {first:?} ms; lag median {:?} ms, p90 {:?} ms",
            lat.get(lat.len() / 2),
            lat.get(lat.len() * 9 / 10)
        );
        assert!(last as usize > total / 2, "only {last} of {total} pictures");
    }
}
