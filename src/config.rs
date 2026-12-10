//! Configuration: one TOML file holding the server, storage and camera list.
//! The dashboard edits it; changes are written back atomically.

use std::path::{Path, PathBuf};

use anyhow::Context;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
#[derive(Default)]
pub struct Config {
    pub server: ServerConfig,
    pub storage: StorageConfig,
    #[serde(rename = "camera")]
    pub cameras: Vec<CameraConfig>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerConfig {
    /// Address the dashboard listens on. Use 0.0.0.0:8787 to reach it from other devices.
    pub bind: String,
    /// Optional dashboard password. Strongly recommended when not bound to localhost.
    pub password: String,
    /// Path or name of the ffmpeg executable.
    pub ffmpeg: String,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            bind: "127.0.0.1:8787".into(),
            password: String::new(),
            ffmpeg: "ffmpeg".into(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct StorageConfig {
    pub path: PathBuf,
    /// Delete recordings older than this many days (0 keeps forever).
    pub retention_days: u32,
    /// Delete the oldest recordings once the folder grows past this many GB (0 = no cap).
    pub max_gb: f64,
    /// Length of each recording file in minutes.
    pub segment_minutes: u32,
}

impl Default for StorageConfig {
    fn default() -> Self {
        Self {
            path: PathBuf::from("recordings"),
            retention_days: 14,
            max_gb: 0.0,
            segment_minutes: 10,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceKind {
    /// Native Reolink protocol on TCP 9000.
    #[default]
    Baichuan,
    /// Any RTSP camera (Reolink or not) through ffmpeg.
    Rtsp,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RecordMode {
    #[default]
    Off,
    Continuous,
    Motion,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StreamChoice {
    #[default]
    Main,
    Sub,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct CameraConfig {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub kind: SourceKind,
    pub host: String,
    /// Baichuan port.
    pub port: u16,
    pub channel: u8,
    pub username: String,
    pub password: String,
    /// Reolink HTTP API, used for settings. Off by default on new firmware.
    pub http_enabled: bool,
    pub http_port: u16,
    pub https: bool,
    /// Main / sub stream RTSP URLs for `kind = "rtsp"`.
    pub rtsp_main: String,
    pub rtsp_sub: String,
    pub record_mode: RecordMode,
    pub record_stream: StreamChoice,
    pub pre_roll_secs: u32,
    pub post_roll_secs: u32,
}

impl Default for CameraConfig {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: "Camera".into(),
            enabled: true,
            kind: SourceKind::Baichuan,
            host: String::new(),
            port: 9000,
            channel: 0,
            username: "admin".into(),
            password: String::new(),
            http_enabled: false,
            http_port: 80,
            https: false,
            rtsp_main: String::new(),
            rtsp_sub: String::new(),
            record_mode: RecordMode::Off,
            record_stream: StreamChoice::Main,
            pre_roll_secs: 5,
            post_roll_secs: 20,
        }
    }
}

impl CameraConfig {
    pub fn validate(&self) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err("Give the camera a name".into());
        }
        match self.kind {
            SourceKind::Baichuan if self.host.trim().is_empty() => {
                Err("Enter the camera's IP address".into())
            }
            SourceKind::Rtsp
                if self.rtsp_main.trim().is_empty() && self.rtsp_sub.trim().is_empty() =>
            {
                Err("Enter at least one RTSP URL".into())
            }
            _ => Ok(()),
        }
    }
}

/// Turn a camera name into a stable, URL-safe id that is unique in `taken`.
pub fn make_id(name: &str, taken: &[String]) -> String {
    let mut base: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    while base.contains("--") {
        base = base.replace("--", "-");
    }
    let base = base.trim_matches('-');
    let base = if base.is_empty() { "camera" } else { base };
    let base: String = base.chars().take(40).collect();
    let mut id = base.clone();
    let mut n = 2;
    while taken.iter().any(|t| t == &id) {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

pub fn load(path: &Path) -> anyhow::Result<Config> {
    if !path.exists() {
        return Ok(Config::default());
    }
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let mut doc: toml::Table =
        toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
    // Earlier versions had a built-in demo camera; drop any left in old configs.
    if let Some(toml::Value::Array(cameras)) = doc.get_mut("camera") {
        cameras.retain(|c| {
            let demo = c.get("kind").and_then(|k| k.as_str()) == Some("demo");
            if demo {
                tracing::info!("removing demo camera from configuration");
            }
            !demo
        });
    }
    let config: Config = doc
        .try_into()
        .with_context(|| format!("parsing {}", path.display()))?;
    Ok(config)
}

pub fn save(path: &Path, config: &Config) -> anyhow::Result<()> {
    let mut text = String::from(
        "# Reaper Vision configuration. Edited by the dashboard; safe to edit by hand while it is stopped.\n\n",
    );
    text.push_str(&toml::to_string_pretty(config)?);
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_slugs_and_unique() {
        assert_eq!(make_id("Front Door!", &[]), "front-door");
        assert_eq!(
            make_id("Front Door", &["front-door".into()]),
            "front-door-2"
        );
        assert_eq!(make_id("***", &[]), "camera");
    }

    #[test]
    fn config_round_trips() {
        let mut config = Config::default();
        config.cameras.push(CameraConfig {
            id: "a".into(),
            host: "10.0.0.2".into(),
            record_mode: RecordMode::Motion,
            ..Default::default()
        });
        let text = toml::to_string_pretty(&config).unwrap();
        let back: Config = toml::from_str(&text).unwrap();
        assert_eq!(back.cameras[0].record_mode, RecordMode::Motion);
        assert_eq!(back.cameras[0].port, 9000);
    }
}
