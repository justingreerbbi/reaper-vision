//! Video sources that come through ffmpeg as raw Annex-B (RTSP cameras).
//! Baichuan streams are driven from `camera.rs`.

use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::Bytes;
use tokio::sync::mpsc;

use crate::ffmpeg::Pipe;
use crate::hub::StreamHub;
use crate::media::{AudSplitter, Codec, StreamInfo, VideoFrame, is_keyframe};

pub enum Spec {
    Rtsp { url: String },
}

/// Ask ffprobe what an RTSP stream carries.
pub async fn probe_rtsp(ffmpeg: &str, url: &str) -> Option<StreamInfo> {
    let ffprobe = sibling_ffprobe(ffmpeg);
    let mut args = crate::ffmpeg::args(&["-v", "error"]);
    args.extend(transport_args(url));
    args.extend(crate::ffmpeg::args(&[
        "-select_streams",
        "v:0",
        "-show_entries",
        "stream=codec_name,width,height,avg_frame_rate",
        "-of",
        "json",
        url,
    ]));
    let output =
        tokio::task::spawn_blocking(move || crate::ffmpeg::command(&ffprobe).args(&args).output())
            .await
            .ok()?
            .ok()?;
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).ok()?;
    let stream = value["streams"].get(0)?;
    let codec = match stream["codec_name"].as_str()? {
        "h264" => Codec::H264,
        "hevc" => Codec::H265,
        _ => return None,
    };
    let fps = stream["avg_frame_rate"]
        .as_str()
        .and_then(|r| {
            let (a, b) = r.split_once('/')?;
            let (a, b): (f64, f64) = (a.parse().ok()?, b.parse().ok()?);
            (b > 0.0).then(|| (a / b).round() as u32)
        })
        .unwrap_or(15);
    Some(StreamInfo {
        width: stream["width"].as_u64().unwrap_or(0) as u32,
        height: stream["height"].as_u64().unwrap_or(0) as u32,
        fps,
        codec: Some(codec),
    })
}

/// RTSP over TCP is the reliable choice; ffmpeg refuses the option for any
/// other kind of URL (HTTP, UDP, RTMP), which can then be used as-is.
fn transport_args(url: &str) -> Vec<String> {
    let lower = url.trim_start().to_ascii_lowercase();
    if lower.starts_with("rtsp://") || lower.starts_with("rtsps://") {
        crate::ffmpeg::args(&["-rtsp_transport", "tcp"])
    } else {
        Vec::new()
    }
}

fn sibling_ffprobe(ffmpeg: &str) -> String {
    let lower = ffmpeg.to_lowercase();
    if let Some(pos) = lower.rfind("ffmpeg") {
        let mut s = ffmpeg.to_string();
        s.replace_range(pos..pos + 6, "ffprobe");
        s
    } else {
        "ffprobe".into()
    }
}

/// Run one ffmpeg source into `hub` until it fails or `stop` fires.
/// Returns an error message when the source could not run.
pub async fn run(ffmpeg: &str, spec: &Spec, hub: &Arc<StreamHub>) -> Result<(), String> {
    let (codec, info, args) = match spec {
        Spec::Rtsp { url } => {
            let info = probe_rtsp(ffmpeg, url).await.ok_or_else(|| {
                "could not open the RTSP stream (check the URL and that RTSP is enabled)"
                    .to_string()
            })?;
            let codec = info.codec.unwrap_or(Codec::H264);
            let bsf = match codec {
                Codec::H264 => "h264_mp4toannexb,h264_metadata=aud=insert",
                Codec::H265 => "hevc_mp4toannexb,hevc_metadata=aud=insert",
            };
            let mut args = crate::ffmpeg::args(&["-hide_banner", "-loglevel", "error"]);
            args.extend(transport_args(url));
            args.push("-i".into());
            args.push(url.clone());
            args.extend(crate::ffmpeg::args(&[
                "-an",
                "-c:v",
                "copy",
                "-bsf:v",
                bsf,
                "-f",
                codec.ffmpeg_format(),
                "pipe:1",
            ]));
            (codec, info, args)
        }
    };
    hub.info.send_replace(info);

    let (tx, mut rx) = mpsc::unbounded_channel::<Vec<u8>>();
    let mut splitter = AudSplitter::default();
    let mut pipe = Pipe::spawn(ffmpeg, &args, &hub.name, move |chunk| {
        for unit in splitter.push(codec, chunk) {
            let _ = tx.send(unit);
        }
    })
    .map_err(|err| format!("could not start ffmpeg: {err}"))?;

    let started = Instant::now();
    let mut announced = false;
    loop {
        match tokio::time::timeout(Duration::from_secs(12), rx.recv()).await {
            Ok(Some(unit)) => {
                if !announced {
                    hub.set_running(true);
                    announced = true;
                }
                let keyframe = is_keyframe(codec, &unit);
                hub.publish(VideoFrame {
                    codec,
                    keyframe,
                    ts_us: started.elapsed().as_micros() as u64,
                    data: Bytes::from(unit),
                });
            }
            Ok(None) => break,
            Err(_) => {
                hub.set_running(false);
                return Err("the stream stopped sending video".into());
            }
        }
        if !pipe.alive() && rx.is_empty() {
            break;
        }
    }
    hub.set_running(false);
    Err("the video source ended".into())
}
