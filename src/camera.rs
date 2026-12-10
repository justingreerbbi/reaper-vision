//! One camera: its connection, streams, live views, motion state, recorder and
//! control commands.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytes::Bytes;
use chrono::{DateTime, Local};
use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::watch;
use tokio::task::JoinSet;

use crate::bc::bcmedia::{MediaParser, MediaRecord};
use crate::bc::conn::{
    MSG_FLOODLIGHT, MSG_FLOODLIGHT_STATUS, MSG_GET_LED, MSG_GET_PTZ_PRESET, MSG_GET_SERVICES,
    MSG_GET_ZOOM, MSG_MOTION, MSG_MOTION_REQUEST, MSG_PING, MSG_PTZ, MSG_PTZ_PRESET, MSG_REBOOT,
    MSG_SET_LED, MSG_SET_SERVICES, MSG_SET_ZOOM, MSG_SIREN, MSG_SIREN_STATUS, MSG_VERSION,
};
use crate::bc::{BcConnection, BcError, StreamKind, xml};
use crate::config::{CameraConfig, SourceKind, StorageConfig};
use crate::events::EventBus;
use crate::http_api::HttpApi;
use crate::hub::StreamHub;
use crate::live::LiveView;
use crate::media::{Timeline, VideoFrame};
use crate::native::{Features, probe_features};
use crate::recorder::{MotionState, Recorder, RecorderInputs};
use crate::source::{self, Spec};
use crate::storage::Storage;

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct DeviceDetails {
    pub model: Option<String>,
    pub name: Option<String>,
    pub firmware: Option<String>,
    pub hardware: Option<String>,
    pub serial: Option<String>,
    pub build: Option<String>,
    pub encryption: Option<String>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct CameraStatus {
    /// disabled | connecting | online | offline | auth
    pub state: String,
    pub message: String,
    pub since: DateTime<Local>,
    pub device: DeviceDetails,
}

#[derive(Debug, thiserror::Error)]
pub enum ControlError {
    #[error("{0}")]
    Unavailable(String),
    #[error("{0}")]
    Bad(String),
    #[error("{0}")]
    Camera(String),
}

impl From<BcError> for ControlError {
    fn from(err: BcError) -> Self {
        ControlError::Camera(err.to_string())
    }
}

impl From<crate::http_api::HttpError> for ControlError {
    fn from(err: crate::http_api::HttpError) -> Self {
        ControlError::Camera(err.to_string())
    }
}

pub type ControlResult<T> = Result<T, ControlError>;

pub struct Camera {
    pub id: String,
    pub config: watch::Sender<CameraConfig>,
    pub status: watch::Sender<CameraStatus>,
    pub main: Arc<StreamHub>,
    pub sub: Arc<StreamHub>,
    pub live_sub: Arc<LiveView>,
    pub live_main: Arc<LiveView>,
    pub motion: watch::Sender<MotionState>,
    pub recorder: Arc<Recorder>,
    pub floodlight: watch::Sender<Option<bool>>,
    pub siren: watch::Sender<bool>,
    pub features: watch::Sender<Features>,
    /// Settings are read-modify-write, so changes run one at a time.
    pub(crate) settings_lock: tokio::sync::Mutex<()>,
    conn: watch::Sender<Option<Arc<BcConnection>>>,
    http: Mutex<Option<(String, Arc<HttpApi>)>>,
    events: Arc<EventBus>,
    tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
}

impl Drop for Camera {
    fn drop(&mut self) {
        for task in self.tasks.lock().unwrap().drain(..) {
            task.abort();
        }
    }
}

impl Camera {
    pub fn start(
        config: CameraConfig,
        storage: Arc<Storage>,
        storage_config: watch::Receiver<StorageConfig>,
        events: Arc<EventBus>,
        ffmpeg: String,
    ) -> Arc<Self> {
        let id = config.id.clone();
        let main = StreamHub::new(format!("{id}/main"));
        let sub = StreamHub::new(format!("{id}/sub"));
        let config_tx = watch::channel(config).0;
        let motion = watch::channel(MotionState::default()).0;
        let recorder = Recorder::start(RecorderInputs {
            camera: id.clone(),
            config: config_tx.subscribe(),
            storage_config,
            main: Arc::clone(&main),
            sub: Arc::clone(&sub),
            motion: motion.subscribe(),
            storage,
            events: Arc::clone(&events),
        });
        let camera = Arc::new(Self {
            id: id.clone(),
            config: config_tx,
            status: watch::channel(CameraStatus {
                state: "connecting".into(),
                message: "Starting".into(),
                since: Local::now(),
                device: DeviceDetails::default(),
            })
            .0,
            live_sub: LiveView::start(Arc::clone(&sub), ffmpeg.clone(), 960, 7),
            live_main: LiveView::start(Arc::clone(&main), ffmpeg.clone(), 1920, 4),
            main,
            sub,
            motion,
            recorder,
            floodlight: watch::channel(None).0,
            siren: watch::channel(false).0,
            features: watch::channel(Features::default()).0,
            settings_lock: tokio::sync::Mutex::new(()),
            conn: watch::channel(None).0,
            http: Mutex::new(None),
            events,
            tasks: Mutex::new(Vec::new()),
        });
        let weak = Arc::downgrade(&camera);
        let session = tokio::spawn(async move { session(weak, ffmpeg).await });
        camera.tasks.lock().unwrap().push(session);
        camera
    }

    pub fn shutdown(&self) {
        for task in self.tasks.lock().unwrap().drain(..) {
            task.abort();
        }
        self.conn.send_replace(None);
        self.recorder.manual.send_replace(false);
        self.config.send_modify(|c| c.enabled = false);
    }

    fn set_status(&self, state: &str, message: impl Into<String>) {
        let message = message.into();
        let changed = {
            let current = self.status.borrow();
            current.state != state || current.message != message
        };
        if !changed {
            return;
        }
        let was = self.status.borrow().state.clone();
        self.status.send_modify(|s| {
            if s.state != state {
                s.since = Local::now();
            }
            s.state = state.into();
            s.message = message.clone();
        });
        if was != state {
            let text = match state {
                "online" => "Camera online".to_string(),
                "offline" => format!("Camera offline: {message}"),
                "auth" => format!("Login rejected: {message}"),
                "disabled" => "Camera disabled".to_string(),
                _ => message.clone(),
            };
            if state != "connecting" {
                self.events
                    .emit("camera", Some(&self.id), text, json!({ "state": state }));
            }
        }
        self.events.pulse(
            "status",
            Some(&self.id),
            json!({ "state": state, "message": message }),
        );
    }

    fn set_motion(&self, active: bool, kinds: Vec<String>) {
        let was = self.motion.borrow().active;
        let changed_kinds = self.motion.borrow().kinds != kinds;
        if was == active && !changed_kinds {
            if active {
                self.motion
                    .send_modify(|m| m.last_active = Some(Instant::now()));
            }
            return;
        }
        self.motion.send_modify(|m| {
            m.active = active;
            if active {
                m.kinds = kinds.clone();
                m.last_active = Some(Instant::now());
                m.last_seen = Some(Local::now());
            } else {
                m.kinds.clear();
            }
        });
        if active && !was {
            let what = if kinds.is_empty() {
                "motion".to_string()
            } else {
                kinds.join(", ")
            };
            self.events.emit(
                "motion",
                Some(&self.id),
                format!("Detected {what}"),
                json!({ "active": true, "kinds": kinds }),
            );
        } else if !active && was {
            self.events
                .pulse("motion", Some(&self.id), json!({ "active": false }));
        }
    }

    pub fn bc(&self) -> Option<Arc<BcConnection>> {
        self.conn.borrow().clone()
    }

    pub fn require_bc(&self) -> ControlResult<Arc<BcConnection>> {
        self.bc()
            .ok_or_else(|| ControlError::Unavailable("The camera is not connected".into()))
    }

    pub fn http(&self) -> Option<Arc<HttpApi>> {
        let config = self.config.borrow().clone();
        if !config.http_enabled || config.host.is_empty() {
            return None;
        }
        let key = format!(
            "{}|{}|{}|{}|{}",
            config.host, config.http_port, config.https, config.username, config.password
        );
        let mut cache = self.http.lock().unwrap();
        if let Some((cached_key, api)) = cache.as_ref()
            && *cached_key == key
        {
            return Some(Arc::clone(api));
        }
        let api = Arc::new(HttpApi::new(
            &config.host,
            config.http_port,
            config.https,
            &config.username,
            &config.password,
        ));
        *cache = Some((key, Arc::clone(&api)));
        Some(api)
    }

    pub fn require_http(&self) -> ControlResult<Arc<HttpApi>> {
        self.http().ok_or_else(|| {
            ControlError::Unavailable(
                "This needs the camera's HTTP API. Turn on HTTP in the Reolink app (Settings › Network › Advanced › Server Settings), then enable it for this camera in Reaper Vision.".into(),
            )
        })
    }

    fn kind(&self) -> SourceKind {
        self.config.borrow().kind
    }

    // ---- controls -------------------------------------------------------

    pub async fn ptz(&self, command: &str, speed: u8) -> ControlResult<()> {
        const COMMANDS: [&str; 9] = [
            "left",
            "right",
            "up",
            "down",
            "leftUp",
            "leftDown",
            "rightUp",
            "rightDown",
            "stop",
        ];
        if !COMMANDS.contains(&command) {
            return Err(ControlError::Bad(format!("Unknown PTZ command {command}")));
        }
        let speed = speed.clamp(1, 64);
        if let Some(conn) = self.bc() {
            let ext = conn.channel_ext();
            let body = xml::ptz(conn.channel(), command, speed as f32);
            match conn.request(MSG_PTZ, Some(&ext), Some(&body)).await {
                Ok(_) => return Ok(()),
                Err(err) if self.http().is_none() => return Err(err.into()),
                Err(_) => {}
            }
        }
        let http = self.require_http()?;
        let mut op = command.to_string();
        op[..1].make_ascii_uppercase();
        let channel = self.config.borrow().channel;
        http.set(
            "PtzCtrl",
            json!({ "channel": channel, "op": op, "speed": speed }),
        )
        .await?;
        Ok(())
    }

    /// Lens: `zoom` or `focus`, direction `in` / `out` / `stop`.
    pub async fn lens(&self, what: &str, direction: &str) -> ControlResult<()> {
        if let Some(http) = self.http() {
            let op = match (what, direction) {
                (_, "stop") => "Stop",
                ("zoom", "in") => "ZoomInc",
                ("zoom", "out") => "ZoomDec",
                ("focus", "in") => "FocusInc",
                ("focus", "out") => "FocusDec",
                _ => return Err(ControlError::Bad("Unknown lens command".into())),
            };
            let channel = self.config.borrow().channel;
            http.set(
                "PtzCtrl",
                json!({ "channel": channel, "op": op, "speed": 32 }),
            )
            .await?;
            return Ok(());
        }
        if what != "zoom" {
            return Err(ControlError::Unavailable(
                "Focus control needs the HTTP API".into(),
            ));
        }
        if direction == "stop" {
            return Ok(());
        }
        // Baichuan only knows absolute zoom: read the position and step it.
        let conn = self.require_bc()?;
        let ext = conn.channel_ext();
        let reply = conn.request(MSG_GET_ZOOM, Some(&ext), None).await?;
        let zoom = xml::all(&reply.xml, "zoom")
            .first()
            .map(|s| s.to_string())
            .unwrap_or_default();
        let read = |names: &[&str]| -> Option<i64> {
            names
                .iter()
                .find_map(|n| xml::text(&zoom, n).and_then(|v| v.parse().ok()))
        };
        let current = read(&["curPos", "pos"]).unwrap_or(0);
        let min = read(&["minPos", "min_pos"]).unwrap_or(0);
        let max = read(&["maxPos", "max_pos"]).unwrap_or(32);
        let step = ((max - min) / 8).max(1);
        let target = if direction == "in" {
            current + step
        } else {
            current - step
        }
        .clamp(min, max);
        let body = xml::zoom_to(conn.channel(), target as u32);
        conn.request(MSG_SET_ZOOM, Some(&ext), Some(&body)).await?;
        Ok(())
    }

    pub async fn presets(&self) -> ControlResult<Vec<Value>> {
        if let Some(conn) = self.bc() {
            let ext = conn.channel_ext();
            if let Ok(reply) = conn.request(MSG_GET_PTZ_PRESET, Some(&ext), None).await {
                let presets: Vec<Value> = xml::all(&reply.xml, "preset")
                    .into_iter()
                    .filter_map(|p| {
                        let id: u32 = xml::text(p, "id")?.parse().ok()?;
                        let name = xml::text(p, "name").unwrap_or_else(|| format!("Preset {id}"));
                        Some(json!({ "id": id, "name": name }))
                    })
                    .collect();
                return Ok(presets);
            }
        }
        let http = self.require_http()?;
        let channel = self.config.borrow().channel;
        let value = http
            .get("GetPtzPreset", json!({ "channel": channel }))
            .await?;
        Ok(value["PtzPreset"]
            .as_array()
            .map(|list| {
                list.iter()
                    .filter(|p| p["enable"].as_i64() == Some(1))
                    .map(|p| json!({ "id": p["id"], "name": p["name"] }))
                    .collect()
            })
            .unwrap_or_default())
    }

    pub async fn preset(&self, id: u8, save_as: Option<String>) -> ControlResult<()> {
        if let Some(conn) = self.bc() {
            let ext = conn.channel_ext();
            let body = match &save_as {
                Some(name) => xml::ptz_preset(conn.channel(), id, Some(name), "setPos"),
                None => xml::ptz_preset(conn.channel(), id, None, "toPos"),
            };
            match conn.request(MSG_PTZ_PRESET, Some(&ext), Some(&body)).await {
                Ok(_) => return Ok(()),
                Err(err) if self.http().is_none() => return Err(err.into()),
                Err(_) => {}
            }
        }
        let http = self.require_http()?;
        let channel = self.config.borrow().channel;
        match save_as {
            Some(name) => {
                http.set("SetPtzPreset", json!({ "PtzPreset": { "channel": channel, "enable": 1, "id": id, "name": name } }))
                    .await?
            }
            None => http.set("PtzCtrl", json!({ "channel": channel, "op": "ToPos", "id": id, "speed": 32 })).await?,
        }
        Ok(())
    }

    pub async fn set_floodlight(&self, on: bool, duration: u16) -> ControlResult<()> {
        let conn = self.require_bc()?;
        let ext = conn.channel_ext();
        let body = xml::floodlight(conn.channel(), on, duration);
        conn.request_lenient(MSG_FLOODLIGHT, Some(&ext), Some(&body))
            .await?;
        self.floodlight.send_replace(Some(on));
        Ok(())
    }

    /// Sound the siren until told to stop (`on`), or silence it.
    pub async fn siren(&self, on: bool) -> ControlResult<()> {
        if let Some(conn) = self.bc() {
            let ext = conn.channel_ext();
            let body = xml::siren(conn.channel(), on);
            conn.request_lenient(MSG_SIREN, Some(&ext), Some(&body))
                .await?;
            self.siren.send_replace(on);
            return Ok(());
        }
        let http = self.require_http()?;
        let channel = self.config.borrow().channel;
        let param = if on {
            json!({ "channel": channel, "alarm_mode": "times", "times": 1 })
        } else {
            json!({ "channel": channel, "alarm_mode": "manul", "manual_switch": 0 })
        };
        http.set("AudioAlarmPlay", param).await?;
        Ok(())
    }

    pub async fn reboot(&self) -> ControlResult<()> {
        if let Some(conn) = self.bc()
            && conn.request(MSG_REBOOT, None, None).await.is_ok()
        {
            self.events
                .emit("camera", Some(&self.id), "Reboot requested", Value::Null);
            return Ok(());
        }
        let http = self.require_http()?;
        http.set("Reboot", json!({})).await?;
        self.events
            .emit("camera", Some(&self.id), "Reboot requested", Value::Null);
        Ok(())
    }

    /// IR lights ("auto" / "open" / "close") and status LED ("open" / "close").
    /// The camera's network services (web API, RTSP, ONVIF...), read over Baichuan.
    pub async fn services(&self) -> ControlResult<Value> {
        let conn = self.require_bc()?;
        let reply = conn.request(MSG_GET_SERVICES, None, None).await?;
        Ok(parse_services(&reply.xml))
    }

    /// Switch network services on or off over Baichuan, so features that need
    /// the camera's web API work even when it was disabled in the Reolink app.
    pub async fn set_services(&self, changes: &[(&str, bool)]) -> ControlResult<Value> {
        if changes.is_empty() {
            return self.services().await;
        }
        for (name, _) in changes {
            if !xml::SERVICES.contains(name) {
                return Err(ControlError::Bad(format!("Unknown service {name}")));
            }
        }
        let conn = self.require_bc()?;
        let current = conn.request(MSG_GET_SERVICES, None, None).await?;
        let body = xml::server_port(&current.xml, changes).ok_or_else(|| {
            ControlError::Camera("This camera does not offer that service".into())
        })?;
        conn.request_lenient(MSG_SET_SERVICES, None, Some(&body))
            .await?;
        // Services restart on the camera; give them a moment before reading back.
        tokio::time::sleep(Duration::from_millis(1500)).await;
        self.services().await
    }

    pub async fn led(&self) -> ControlResult<Value> {
        let conn = self.require_bc()?;
        let ext = conn.channel_ext();
        let reply = conn.request(MSG_GET_LED, Some(&ext), None).await?;
        Ok(json!({
            "ir": xml::text(&reply.xml, "state"),
            "status_led": xml::text(&reply.xml, "lightState"),
        }))
    }

    pub async fn set_led(
        &self,
        ir: Option<String>,
        status_led: Option<String>,
    ) -> ControlResult<()> {
        let current = self.led().await?;
        let ir = ir
            .or_else(|| current["ir"].as_str().map(String::from))
            .unwrap_or_else(|| "auto".into());
        let light = status_led
            .or_else(|| current["status_led"].as_str().map(String::from))
            .unwrap_or_else(|| "open".into());
        for (value, allowed) in [
            (&ir, &["auto", "open", "close"][..]),
            (&light, &["open", "close"][..]),
        ] {
            if !allowed.contains(&value.as_str()) {
                return Err(ControlError::Bad(format!("Invalid LED value {value}")));
            }
        }
        let conn = self.require_bc()?;
        let ext = conn.channel_ext();
        let body = xml::led_state(conn.channel(), &ir, &light);
        conn.request_lenient(MSG_SET_LED, Some(&ext), Some(&body))
            .await?;
        Ok(())
    }

    /// A JPEG: `hd` asks the camera for a full-resolution still, otherwise the live view frame.
    pub async fn snapshot(&self, hd: bool) -> ControlResult<Bytes> {
        if hd && self.kind() == SourceKind::Baichuan {
            if let Some(conn) = self.bc()
                && let Ok(jpeg) = conn.snapshot().await
            {
                return Ok(jpeg);
            }
            if let Some(http) = self.http() {
                let channel = self.config.borrow().channel;
                if let Ok(jpeg) = http.snapshot(channel).await {
                    return Ok(jpeg);
                }
            }
        }
        let view = if hd { &self.live_main } else { &self.live_sub };
        view.latest(Duration::from_secs(8))
            .await
            .ok_or_else(|| ControlError::Unavailable("No picture from the camera yet".into()))
    }

    pub fn summary(&self) -> Value {
        let config = self.config.borrow().clone();
        let status = self.status.borrow().clone();
        let motion = self.motion.borrow().clone();
        let recorder = self.recorder.state.borrow().clone();
        json!({
            "id": self.id,
            "name": config.name,
            "config": public_config(&config),
            "status": status,
            "motion": motion,
            "recorder": recorder,
            "manual_record": *self.recorder.manual.borrow(),
            "floodlight": *self.floodlight.borrow(),
            "siren": *self.siren.borrow(),
            "streams": {
                "main": { "info": *self.main.info.borrow(), "stats": self.main.stats() },
                "sub": { "info": *self.sub.info.borrow(), "stats": self.sub.stats() },
            },
            "capabilities": self.features.borrow().clone(),
        })
    }
}

pub fn public_config(config: &CameraConfig) -> Value {
    let mut value = serde_json::to_value(config).unwrap_or(Value::Null);
    if let Some(map) = value.as_object_mut() {
        let has = !config.password.is_empty();
        map.remove("password");
        map.insert("has_password".into(), Value::Bool(has));
        for key in ["rtsp_main", "rtsp_sub"] {
            if let Some(Value::String(url)) = map.get_mut(key) {
                *url = redact_url(url);
            }
        }
    }
    value
}

fn redact_url(url: &str) -> String {
    match (url.find("://"), url.find('@')) {
        (Some(scheme), Some(at)) if at > scheme => {
            let creds = &url[scheme + 3..at];
            match creds.split_once(':') {
                Some((user, _)) => format!("{}{}:••••{}", &url[..scheme + 3], user, &url[at..]),
                None => url.to_string(),
            }
        }
        _ => url.to_string(),
    }
}

// ---- session ----------------------------------------------------------

async fn session(camera: std::sync::Weak<Camera>, ffmpeg: String) {
    let Some(cam) = camera.upgrade() else { return };
    let mut config_rx = cam.config.subscribe();
    drop(cam);
    let mut backoff = 2u64;
    loop {
        let Some(cam) = camera.upgrade() else { return };
        let config = config_rx.borrow_and_update().clone();
        if !config.enabled {
            cam.set_status("disabled", "Disabled");
            drop(cam);
            if config_rx.changed().await.is_err() {
                return;
            }
            continue;
        }
        let outcome = match config.kind {
            SourceKind::Baichuan => baichuan(&cam, &config, &mut config_rx).await,
            SourceKind::Rtsp => ffmpeg_session(&cam, &config, &ffmpeg, &mut config_rx).await,
        };
        cam.conn.send_replace(None);
        cam.main.set_running(false);
        cam.sub.set_running(false);
        cam.set_motion(false, Vec::new());
        match outcome {
            Outcome::ConfigChanged => {
                backoff = 2;
                continue;
            }
            Outcome::Failed {
                state,
                message,
                retry,
            } => {
                cam.set_status(&state, message);
                drop(cam);
                let wait = if retry { backoff } else { 60 };
                backoff = (backoff * 2).min(30);
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(wait)) => {}
                    r = config_rx.changed() => if r.is_err() { return } else { backoff = 2 },
                }
            }
        }
    }
}

enum Outcome {
    ConfigChanged,
    Failed {
        state: String,
        message: String,
        retry: bool,
    },
}

fn connection_fields(
    c: &CameraConfig,
) -> (
    String,
    u16,
    u8,
    String,
    String,
    SourceKind,
    bool,
    String,
    String,
) {
    (
        c.host.clone(),
        c.port,
        c.channel,
        c.username.clone(),
        c.password.clone(),
        c.kind,
        c.enabled,
        c.rtsp_main.clone(),
        c.rtsp_sub.clone(),
    )
}

async fn baichuan(
    cam: &Arc<Camera>,
    config: &CameraConfig,
    config_rx: &mut watch::Receiver<CameraConfig>,
) -> Outcome {
    cam.set_status(
        "connecting",
        format!("Connecting to {}:{}", config.host, config.port),
    );
    let connect = BcConnection::connect(
        &config.host,
        config.port,
        config.channel,
        &config.username,
        &config.password,
    );
    let conn = tokio::select! {
        result = connect => match result {
            Ok(conn) => Arc::new(conn),
            Err(BcError::Auth) => return Outcome::Failed {
                state: "auth".into(),
                message: "The camera rejected the user name or password".into(),
                retry: false,
            },
            Err(err) => return Outcome::Failed { state: "offline".into(), message: err.to_string(), retry: true },
        },
        _ = config_rx.changed() => return Outcome::ConfigChanged,
    };

    let mut device = DeviceDetails {
        encryption: Some(conn.login.encryption.clone()),
        ..Default::default()
    };
    if let Ok(reply) = conn.request(MSG_VERSION, None, None).await {
        device.name = xml::text(&reply.xml, "name");
        device.model = xml::text(&reply.xml, "type").filter(|s| !s.is_empty());
        device.serial = xml::text(&reply.xml, "serialNumber");
        device.build = xml::text(&reply.xml, "buildDay");
        device.hardware = xml::text(&reply.xml, "hardwareVersion");
        device.firmware = xml::text(&reply.xml, "firmwareVersion");
    }
    cam.status.send_modify(|s| s.device = device);
    cam.features.send_replace(probe_features(&conn).await);
    cam.conn.send_replace(Some(Arc::clone(&conn)));
    cam.set_status("online", "Connected");

    let mut motion_rx = conn.subscribe(MSG_MOTION);
    let mut flood_rx = conn.subscribe(MSG_FLOODLIGHT_STATUS);
    let mut siren_rx = conn.subscribe(MSG_SIREN_STATUS);
    let channel = conn.channel().to_string();
    if let Err(err) = conn.request(MSG_MOTION_REQUEST, None, None).await {
        tracing::warn!("{}: motion events unavailable: {err}", cam.id);
    }
    let mut streams = JoinSet::new();
    streams.spawn(drive_bc_stream(
        Arc::clone(&conn),
        StreamKind::Main,
        Arc::clone(&cam.main),
        cam.id.clone(),
    ));
    streams.spawn(drive_bc_stream(
        Arc::clone(&conn),
        StreamKind::Sub,
        Arc::clone(&cam.sub),
        cam.id.clone(),
    ));

    let mut closed = conn.closed();
    let mut ping = tokio::time::interval(Duration::from_secs(20));
    ping.tick().await;
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    let fields = connection_fields(config);
    let outcome = loop {
        tokio::select! {
            _ = wait_closed(&mut closed) => {
                break Outcome::Failed { state: "offline".into(), message: "Connection lost".into(), retry: true };
            }
            changed = config_rx.changed() => {
                if changed.is_err() || connection_fields(&config_rx.borrow()) != fields {
                    break Outcome::ConfigChanged;
                }
            }
            Some(message) = motion_rx.recv() => {
                let (active, kinds) = parse_motion(&message.xml);
                cam.set_motion(active, kinds);
            }
            Some(message) = flood_rx.recv() => {
                if let Some(status) = channel_status(&message.xml, "FloodlightStatus", &channel) {
                    cam.floodlight.send_replace(Some(status));
                }
            }
            Some(message) = siren_rx.recv() => {
                // An empty list means no siren is sounding.
                cam.siren.send_replace(channel_status(&message.xml, "SirenStatus", &channel).unwrap_or(false));
            }
            _ = ping.tick() => {
                match conn.request(MSG_PING, None, None).await {
                    Ok(_) | Err(BcError::Status(_)) => {}
                    Err(BcError::Timeout) => tracing::debug!("{}: ping timed out", cam.id),
                    Err(err) => break Outcome::Failed { state: "offline".into(), message: err.to_string(), retry: true },
                }
            }
            _ = tick.tick() => {
                // Safety net for cameras that never send the "motion ended" event.
                let stale = cam.motion.borrow().last_active.is_some_and(|t| t.elapsed() > Duration::from_secs(60));
                if cam.motion.borrow().active && stale {
                    cam.set_motion(false, Vec::new());
                }
            }
        }
    };
    streams.abort_all();
    outcome
}

/// `<status>` of the list entry for our channel in a status push.
fn channel_status(body: &str, item: &str, channel: &str) -> Option<bool> {
    xml::all(body, item)
        .into_iter()
        .find(|entry| {
            let id = xml::text(entry, "channel").or_else(|| xml::text(entry, "channelId"));
            id.is_none() || id.as_deref() == Some(channel)
        })
        .and_then(|entry| xml::text(entry, "status"))
        .map(|status| status != "0")
}

async fn wait_closed(rx: &mut watch::Receiver<bool>) {
    let _ = rx.wait_for(|closed| *closed).await;
}

fn parse_motion(body: &str) -> (bool, Vec<String>) {
    let mut active = false;
    let mut kinds = Vec::new();
    for event in xml::all(body, "AlarmEvent") {
        let status = xml::text(event, "status").unwrap_or_default();
        if !status.is_empty() && status != "none" {
            active = true;
            if status == "MD" && !kinds.contains(&"motion".to_string()) {
                kinds.push("motion".into());
            }
        }
        if let Some(ai) = xml::text(event, "AItype") {
            for kind in ai
                .split(',')
                .map(str::trim)
                .filter(|k| !k.is_empty() && *k != "none")
            {
                active = true;
                let label = match kind {
                    "dog_cat" => "animal",
                    other => other,
                };
                if !kinds.iter().any(|k| k == label) {
                    kinds.push(label.to_string());
                }
            }
        }
    }
    (active, kinds)
}

async fn drive_bc_stream(
    conn: Arc<BcConnection>,
    kind: StreamKind,
    hub: Arc<StreamHub>,
    id: String,
) {
    let kind_name = match kind {
        StreamKind::Main => "main",
        StreamKind::Sub => "sub",
    };
    loop {
        hub.demand.wanted().await;
        let mut handle = match conn
            .start_stream(match kind {
                StreamKind::Main => StreamKind::Main,
                StreamKind::Sub => StreamKind::Sub,
            })
            .await
        {
            Ok(handle) => handle,
            Err(BcError::Closed) => return,
            Err(err) => {
                tracing::warn!("{id}: could not start the {kind_name} stream: {err}");
                tokio::time::sleep(Duration::from_secs(5)).await;
                continue;
            }
        };
        tracing::info!("{id}: {kind_name} stream started");
        let mut parser = MediaParser::default();
        let mut timeline = Timeline::default();
        let mut publish = |message: crate::bc::Message| {
            let Some(binary) = message.binary else { return };
            for record in parser.push(&binary) {
                match record {
                    MediaRecord::Info { width, height, fps } => {
                        hub.info.send_modify(|info| {
                            info.width = width;
                            info.height = height;
                            info.fps = fps as u32;
                        });
                    }
                    MediaRecord::Video {
                        codec,
                        keyframe,
                        microseconds,
                        data,
                    } => {
                        hub.set_running(true);
                        hub.publish(VideoFrame {
                            codec,
                            keyframe,
                            ts_us: timeline.push_wrapping_us(microseconds),
                            data: Bytes::from(data),
                        });
                    }
                    MediaRecord::Audio => {}
                }
            }
        };
        if let Some(first) = handle.first.take() {
            publish(first);
        }
        let idle = hub.demand.idle_for(Duration::from_secs(20));
        tokio::pin!(idle);
        let mut closed = false;
        loop {
            tokio::select! {
                message = tokio::time::timeout(Duration::from_secs(12), handle.packets.recv()) => {
                    match message {
                        Ok(Some(message)) => publish(message),
                        Ok(None) => { closed = true; break; }
                        Err(_) => {
                            tracing::warn!("{id}: {kind_name} stream stalled, restarting it");
                            break;
                        }
                    }
                }
                _ = &mut idle => {
                    tracing::info!("{id}: {kind_name} stream idle, stopping it");
                    break;
                }
            }
        }
        hub.set_running(false);
        if closed {
            return;
        }
        conn.stop_stream(handle).await;
    }
}

async fn ffmpeg_session(
    cam: &Arc<Camera>,
    config: &CameraConfig,
    ffmpeg: &str,
    config_rx: &mut watch::Receiver<CameraConfig>,
) -> Outcome {
    let main = if config.rtsp_main.is_empty() {
        config.rtsp_sub.clone()
    } else {
        config.rtsp_main.clone()
    };
    let sub = if config.rtsp_sub.is_empty() {
        config.rtsp_main.clone()
    } else {
        config.rtsp_sub.clone()
    };
    let (main_spec, sub_spec) = (Spec::Rtsp { url: main }, Spec::Rtsp { url: sub.clone() });
    cam.set_status("connecting", "Opening the RTSP stream");
    let probe = tokio::select! {
        p = source::probe_rtsp(ffmpeg, &sub) => p,
        _ = config_rx.changed() => return Outcome::ConfigChanged,
    };
    if probe.is_none() {
        return Outcome::Failed {
            state: "offline".into(),
            message: "Could not open the RTSP stream. Check the URL, credentials and that RTSP is enabled.".into(),
            retry: true,
        };
    }
    cam.set_status("online", "RTSP");

    let mut tasks = JoinSet::new();
    for (spec, hub) in [
        (main_spec, Arc::clone(&cam.main)),
        (sub_spec, Arc::clone(&cam.sub)),
    ] {
        let ffmpeg = ffmpeg.to_string();
        let id = cam.id.clone();
        tasks.spawn(async move {
            loop {
                hub.demand.wanted().await;
                tokio::select! {
                    result = source::run(&ffmpeg, &spec, &hub) => {
                        if let Err(err) = result {
                            tracing::warn!("{id}: {err}");
                        }
                        tokio::time::sleep(Duration::from_secs(3)).await;
                    }
                    _ = hub.demand.idle_for(Duration::from_secs(20)) => {}
                }
                hub.set_running(false);
            }
        });
    }
    let fields = connection_fields(config);
    loop {
        if config_rx.changed().await.is_err() || connection_fields(&config_rx.borrow()) != fields {
            tasks.abort_all();
            return Outcome::ConfigChanged;
        }
    }
}

fn parse_services(doc: &str) -> Value {
    let mut out = serde_json::Map::new();
    for name in xml::SERVICES {
        let enabled = xml::text(doc, &format!("{name}Enable"));
        let port = xml::text(doc, &format!("{name}Port")).and_then(|p| p.parse::<u16>().ok());
        if enabled.is_some() || port.is_some() {
            out.insert(
                name.to_string(),
                json!({ "enabled": enabled.as_deref() == Some("1"), "port": port }),
            );
        }
    }
    if let Some(port) = xml::text(doc, "mediaPort").and_then(|p| p.parse::<u16>().ok()) {
        out.insert("media".into(), json!({ "enabled": true, "port": port }));
    }
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn motion_parsing() {
        let xml = "<body><AlarmEventList version=\"1.1\"><AlarmEvent version=\"1.1\"><channelId>0</channelId><status>MD</status><AItype>people,dog_cat</AItype><recording>0</recording></AlarmEvent></AlarmEventList></body>";
        let (active, kinds) = parse_motion(xml);
        assert!(active);
        assert_eq!(kinds, vec!["motion", "people", "animal"]);
        let idle = "<AlarmEvent><status>none</status><AItype>none</AItype></AlarmEvent>";
        assert_eq!(parse_motion(idle), (false, vec![]));
    }

    #[test]
    fn redacts_rtsp_password() {
        assert_eq!(
            redact_url("rtsp://admin:secret@10.0.0.2:554/x"),
            "rtsp://admin:••••@10.0.0.2:554/x"
        );
        assert_eq!(redact_url("rtsp://10.0.0.2/x"), "rtsp://10.0.0.2/x");
    }
}
