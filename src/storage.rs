//! Recording files on disk.
//!
//! Layout: `<root>/<camera>/<YYYY-MM-DD>/<HHMMSS>-<reason>.{ts,mp4,jpg,json}`.
//! A segment is written as `.ts` while recording and remuxed to `.mp4` with a
//! thumbnail and a JSON sidecar when it closes.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{DateTime, Local, NaiveDateTime, TimeZone};
use serde::{Deserialize, Serialize};
use tokio::sync::{Semaphore, watch};

use crate::config::StorageConfig;
use crate::media::Codec;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SegmentMeta {
    pub camera: String,
    pub start: DateTime<Local>,
    pub end: DateTime<Local>,
    pub reason: String,
    pub codec: Option<Codec>,
    pub width: u32,
    pub height: u32,
    pub frames: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Recording {
    /// Path relative to the storage root, without extension. Used as the id.
    pub id: String,
    pub camera: String,
    pub start: DateTime<Local>,
    pub end: Option<DateTime<Local>>,
    pub duration_secs: Option<i64>,
    pub reason: String,
    pub size: u64,
    /// recording | processing | ready | raw
    pub status: String,
    pub video: Option<String>,
    pub thumb: Option<String>,
    pub codec: Option<Codec>,
}

pub struct Storage {
    pub config: watch::Sender<StorageConfig>,
    ffmpeg: String,
    remux_slots: Semaphore,
}

impl Storage {
    pub fn new(config: StorageConfig, ffmpeg: String) -> Arc<Self> {
        let _ = std::fs::create_dir_all(&config.path);
        Arc::new(Self {
            config: watch::channel(config).0,
            ffmpeg,
            remux_slots: Semaphore::new(2),
        })
    }

    pub fn root(&self) -> PathBuf {
        self.config.borrow().path.clone()
    }

    pub fn new_segment_path(&self, camera: &str, start: DateTime<Local>, reason: &str) -> PathBuf {
        let dir = self
            .root()
            .join(camera)
            .join(start.format("%Y-%m-%d").to_string());
        let _ = std::fs::create_dir_all(&dir);
        let mut path = dir.join(format!("{}-{reason}.ts", start.format("%H%M%S")));
        let mut n = 2;
        while path.exists() {
            path = dir.join(format!("{}-{reason}-{n}.ts", start.format("%H%M%S")));
            n += 1;
        }
        path
    }

    pub fn snapshot_path(&self, camera: &str) -> PathBuf {
        let now = Local::now();
        let dir = self.root().join(camera).join("snapshots");
        let _ = std::fs::create_dir_all(&dir);
        dir.join(format!("{}.jpg", now.format("%Y%m%d-%H%M%S")))
    }

    /// Turn a closed `.ts` segment into `.mp4` + thumbnail + sidecar.
    pub async fn finalize(self: &Arc<Self>, ts: PathBuf, meta: Option<SegmentMeta>) {
        let _slot = self.remux_slots.acquire().await;
        let mp4 = ts.with_extension("mp4");
        let jpg = ts.with_extension("jpg");
        let json = ts.with_extension("json");
        if let Some(meta) = &meta
            && let Ok(text) = serde_json::to_string_pretty(meta)
        {
            let _ = tokio::fs::write(&json, text).await;
        }
        let size = tokio::fs::metadata(&ts).await.map(|m| m.len()).unwrap_or(0);
        if size < 1024 {
            let _ = tokio::fs::remove_file(&ts).await;
            let _ = tokio::fs::remove_file(&json).await;
            return;
        }
        let hevc = meta.as_ref().and_then(|m| m.codec) == Some(Codec::H265);
        let mut args = crate::ffmpeg::args(&[
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-fflags",
            "+genpts+discardcorrupt",
            "-i",
        ]);
        args.push(ts.to_string_lossy().into_owned());
        args.extend(crate::ffmpeg::args(&[
            "-map",
            "0:v:0",
            "-c",
            "copy",
            "-movflags",
            "+faststart",
        ]));
        if hevc {
            args.extend(crate::ffmpeg::args(&["-tag:v", "hvc1"]));
        }
        args.push(mp4.to_string_lossy().into_owned());
        match crate::ffmpeg::run(&self.ffmpeg, args).await {
            Ok(()) => {
                let _ = tokio::fs::remove_file(&ts).await;
                let mut thumb = crate::ffmpeg::args(&[
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-y",
                    "-ss",
                    "1",
                    "-i",
                ]);
                thumb.push(mp4.to_string_lossy().into_owned());
                thumb.extend(crate::ffmpeg::args(&[
                    "-frames:v",
                    "1",
                    "-vf",
                    "scale=360:-2",
                    "-q:v",
                    "5",
                ]));
                thumb.push(jpg.to_string_lossy().into_owned());
                if crate::ffmpeg::run(&self.ffmpeg, thumb.clone())
                    .await
                    .is_err()
                {
                    // Very short clips: take the first frame instead.
                    let thumb: Vec<String> = thumb
                        .into_iter()
                        .filter(|a| a != "-ss" && a != "1")
                        .collect();
                    let _ = crate::ffmpeg::run(&self.ffmpeg, thumb).await;
                }
            }
            Err(err) => {
                tracing::warn!(
                    "could not remux {}: {err}; keeping the .ts file",
                    ts.display()
                );
            }
        }
    }

    /// Finalize `.ts` files left behind by a crash or power cut.
    pub async fn recover(self: &Arc<Self>) {
        let root = self.root();
        let leftovers = tokio::task::spawn_blocking(move || {
            let mut found = Vec::new();
            walk(&root, &mut |path| {
                if path.extension().is_some_and(|e| e == "ts")
                    && !path.with_extension("mp4").exists()
                {
                    found.push(path.to_path_buf());
                }
            });
            found
        })
        .await
        .unwrap_or_default();
        for ts in leftovers {
            tracing::info!("recovering interrupted recording {}", ts.display());
            let meta = read_meta(&ts.with_extension("json"));
            self.finalize(ts, meta).await;
        }
    }

    pub async fn list(
        &self,
        camera: Option<String>,
        date: Option<String>,
        active: Vec<PathBuf>,
    ) -> Vec<Recording> {
        let root = self.root();
        tokio::task::spawn_blocking(move || list_blocking(&root, camera, date, &active))
            .await
            .unwrap_or_default()
    }

    pub async fn days(&self, camera: Option<String>) -> Vec<String> {
        let root = self.root();
        tokio::task::spawn_blocking(move || {
            let mut days = std::collections::BTreeSet::new();
            for cam in read_dirs(&root) {
                if camera
                    .as_deref()
                    .is_some_and(|c| cam.file_name().is_none_or(|n| n != c))
                {
                    continue;
                }
                for day in read_dirs(&cam) {
                    let name = day
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                    if name.len() == 10 && name.as_bytes()[4] == b'-' {
                        days.insert(name);
                    }
                }
            }
            days.into_iter().rev().collect()
        })
        .await
        .unwrap_or_default()
    }

    pub fn delete(&self, id: &str) -> std::io::Result<()> {
        let base = self
            .resolve(id)
            .ok_or_else(|| std::io::Error::other("bad id"))?;
        let mut removed = false;
        for ext in ["mp4", "ts", "jpg", "json"] {
            if std::fs::remove_file(base.with_extension(ext)).is_ok() {
                removed = true;
            }
        }
        if removed {
            Ok(())
        } else {
            Err(std::io::Error::other("not found"))
        }
    }

    /// Map an id back to a path, refusing anything that escapes the root.
    pub fn resolve(&self, id: &str) -> Option<PathBuf> {
        if id.contains("..") || id.contains('\\') || id.starts_with('/') || id.contains(':') {
            return None;
        }
        Some(self.root().join(id))
    }

    pub async fn usage(&self) -> (u64, Vec<(String, u64)>) {
        let root = self.root();
        tokio::task::spawn_blocking(move || {
            let mut total = 0;
            let mut per = Vec::new();
            for cam in read_dirs(&root) {
                let mut size = 0;
                walk(&cam, &mut |path| {
                    size += std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
                });
                total += size;
                per.push((
                    cam.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                    size,
                ));
            }
            (total, per)
        })
        .await
        .unwrap_or_default()
    }

    /// Delete recordings past the retention age or over the size cap, oldest first.
    pub async fn enforce_retention(&self, active: Vec<PathBuf>) -> usize {
        let config = self.config.borrow().clone();
        let root = config.path.clone();
        tokio::task::spawn_blocking(move || {
            let mut files: Vec<(std::time::SystemTime, PathBuf, u64)> = Vec::new();
            walk(&root, &mut |path| {
                if let Ok(meta) = std::fs::metadata(path) {
                    files.push((
                        meta.modified().unwrap_or(std::time::UNIX_EPOCH),
                        path.to_path_buf(),
                        meta.len(),
                    ));
                }
            });
            files.sort();
            let mut total: u64 = files.iter().map(|f| f.2).sum();
            let cap = (config.max_gb * 1024.0 * 1024.0 * 1024.0) as u64;
            let cutoff = (config.retention_days > 0).then(|| {
                std::time::SystemTime::now()
                    - std::time::Duration::from_secs(config.retention_days as u64 * 86_400)
            });
            let mut deleted = 0;
            for (modified, path, size) in files {
                let too_old = cutoff.is_some_and(|c| modified < c);
                let too_big = cap > 0 && total > cap;
                if !too_old && !too_big {
                    continue;
                }
                if active
                    .iter()
                    .any(|a| a.with_extension("") == path.with_extension(""))
                {
                    continue;
                }
                if std::fs::remove_file(&path).is_ok() {
                    total = total.saturating_sub(size);
                    deleted += 1;
                }
            }
            // Tidy empty day folders.
            for cam in read_dirs(&root) {
                for day in read_dirs(&cam) {
                    let _ = std::fs::remove_dir(&day);
                }
            }
            deleted
        })
        .await
        .unwrap_or(0)
    }
}

fn read_dirs(path: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(path)
        .map(|entries| {
            entries
                .flatten()
                .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                .map(|e| e.path())
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

fn walk(path: &Path, visit: &mut dyn FnMut(&Path)) {
    let Ok(entries) = std::fs::read_dir(path) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        match entry.file_type() {
            Ok(t) if t.is_dir() => walk(&path, visit),
            Ok(t) if t.is_file() => visit(&path),
            _ => {}
        }
    }
}

fn read_meta(path: &Path) -> Option<SegmentMeta> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

fn rel(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn list_blocking(
    root: &Path,
    camera: Option<String>,
    date: Option<String>,
    active: &[PathBuf],
) -> Vec<Recording> {
    let mut out = Vec::new();
    for cam_dir in read_dirs(root) {
        let cam = cam_dir
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        if camera.as_deref().is_some_and(|c| c != cam) {
            continue;
        }
        for day_dir in read_dirs(&cam_dir) {
            let day = day_dir
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            if date.as_deref().is_some_and(|d| d != day) || day == "snapshots" {
                continue;
            }
            let Ok(entries) = std::fs::read_dir(&day_dir) else {
                continue;
            };
            let mut stems = std::collections::BTreeSet::new();
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().is_some_and(|e| e == "mp4" || e == "ts") {
                    stems.insert(path.with_extension(""));
                }
            }
            for stem in stems {
                let name = stem
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let mut parts = name.splitn(2, '-');
                let hms = parts.next().unwrap_or_default();
                let reason = parts
                    .next()
                    .unwrap_or("recording")
                    .split('-')
                    .next()
                    .unwrap_or("recording")
                    .to_string();
                let meta = read_meta(&stem.with_extension("json"));
                let start = meta.as_ref().map(|m| m.start).or_else(|| {
                    NaiveDateTime::parse_from_str(&format!("{day} {hms}"), "%Y-%m-%d %H%M%S")
                        .ok()
                        .and_then(|n| Local.from_local_datetime(&n).single())
                });
                let Some(start) = start else { continue };
                let mp4 = stem.with_extension("mp4");
                let ts = stem.with_extension("ts");
                let jpg = stem.with_extension("jpg");
                let is_active = active.iter().any(|a| a.with_extension("") == stem);
                let (status, video_path) = if is_active {
                    ("recording", None)
                } else if mp4.exists() {
                    ("ready", Some(mp4.clone()))
                } else if ts.exists() {
                    ("raw", Some(ts.clone()))
                } else {
                    continue;
                };
                let size = [&mp4, &ts]
                    .iter()
                    .filter_map(|p| std::fs::metadata(p).ok())
                    .map(|m| m.len())
                    .sum();
                out.push(Recording {
                    id: rel(root, &stem),
                    camera: cam.clone(),
                    start,
                    end: meta.as_ref().map(|m| m.end),
                    duration_secs: meta.as_ref().map(|m| (m.end - m.start).num_seconds()),
                    reason,
                    size,
                    status: status.into(),
                    video: video_path.map(|p| format!("/media/{}", rel(root, &p))),
                    thumb: jpg.exists().then(|| format!("/media/{}", rel(root, &jpg))),
                    codec: meta.as_ref().and_then(|m| m.codec),
                });
            }
        }
    }
    out.sort_by_key(|r| std::cmp::Reverse(r.start));
    out
}
