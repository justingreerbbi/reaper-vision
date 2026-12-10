//! HTTP server: the dashboard, its JSON API, live MJPEG, events and recordings.

use std::collections::HashSet;
use std::convert::Infallible;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use bytes::Bytes;
use futures_util::stream::{self, Stream, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio_stream::wrappers::BroadcastStream;
use tower_http::services::ServeDir;

use crate::camera::{Camera, ControlError};
use crate::config::{CameraConfig, StorageConfig};
use crate::manager::Manager;

pub struct AppState {
    pub manager: Arc<Manager>,
    sessions: Mutex<HashSet<String>>,
    started: Instant,
    pub ffmpeg_version: Option<String>,
    pub bind: String,
    discovering: tokio::sync::Mutex<()>,
}

type Shared = State<Arc<AppState>>;

pub fn router(manager: Arc<Manager>, ffmpeg_version: Option<String>, bind: String) -> Router {
    let storage_root = manager.storage.root();
    let state = Arc::new(AppState {
        manager,
        sessions: Mutex::new(HashSet::new()),
        started: Instant::now(),
        ffmpeg_version,
        bind,
        discovering: tokio::sync::Mutex::new(()),
    });

    let api = Router::new()
        .route("/system", get(system))
        .route("/system/storage", axum::routing::put(update_storage))
        .route("/system/password", post(set_password))
        .route("/cameras", get(list_cameras).post(add_camera))
        .route("/cameras/test", post(test_camera))
        .route(
            "/cameras/{id}",
            get(get_camera).put(update_camera).delete(delete_camera),
        )
        .route("/cameras/{id}/live.mjpg", get(live))
        .route("/cameras/{id}/snapshot.jpg", get(snapshot))
        .route("/cameras/{id}/snapshot/save", post(save_snapshot))
        .route("/cameras/{id}/ptz", post(ptz))
        .route("/cameras/{id}/lens", post(lens))
        .route("/cameras/{id}/presets", get(presets).post(preset))
        .route("/cameras/{id}/floodlight", post(floodlight))
        .route("/cameras/{id}/siren", post(siren))
        .route("/cameras/{id}/reboot", post(reboot))
        .route("/cameras/{id}/record", post(record))
        .route("/cameras/{id}/led", get(led).post(set_led))
        .route("/cameras/{id}/services", get(services).post(set_services))
        .route("/cameras/{id}/native", get(native_all))
        .route("/cameras/{id}/native/sync-time", post(native_sync_time))
        .route(
            "/cameras/{id}/osd-position",
            get(osd_positions).post(set_osd_position),
        )
        .route(
            "/cameras/{id}/native/{group}",
            get(native_group).post(native_apply),
        )
        .route("/cameras/{id}/settings", get(settings))
        .route("/cameras/{id}/settings/apply", post(apply_setting))
        .route("/cameras/{id}/raw", post(raw_command))
        .route("/cameras/{id}/bc", post(bc_command))
        .route("/recordings", get(recordings))
        .route("/recordings/days", get(recording_days))
        .route("/recordings/delete", post(delete_recording))
        .route("/events", get(events))
        .route("/events/stream", get(event_stream))
        .route("/discover", post(discover));

    let protected = Router::new()
        .nest("/api", api)
        .nest_service(
            "/media",
            Router::new()
                .fallback_service(ServeDir::new(storage_root))
                .layer(middleware::from_fn(media_download)),
        )
        .layer(middleware::from_fn_with_state(
            Arc::clone(&state),
            require_login,
        ));

    Router::new()
        .route("/", get(index))
        .route(
            "/app.js",
            get(|| {
                asset(
                    "app.js",
                    "application/javascript",
                    include_str!("../assets/app.js"),
                )
            }),
        )
        .route(
            "/app.css",
            get(|| asset("app.css", "text/css", include_str!("../assets/app.css"))),
        )
        .route(
            "/logo.svg",
            get(|| {
                asset(
                    "logo.svg",
                    "image/svg+xml",
                    include_str!("../assets/logo.svg"),
                )
            }),
        )
        .route(
            "/favicon.svg",
            get(|| {
                asset(
                    "logo.svg",
                    "image/svg+xml",
                    include_str!("../assets/logo.svg"),
                )
            }),
        )
        .route("/api/session", get(session_info))
        .route("/api/login", post(login))
        .route("/api/logout", post(logout))
        .merge(protected)
        .with_state(state)
}

/// `/media/…?download=1` is sent as an attachment, so it is saved rather
/// than shown, the same way in a browser and in the app window.
async fn media_download(request: Request, next: Next) -> Response {
    let download = request.uri().query().is_some_and(|q| {
        q.split('&')
            .any(|p| p == "download=1" || p == "download=true")
    });
    let name = request
        .uri()
        .path()
        .rsplit('/')
        .next()
        .unwrap_or("recording")
        .replace(['"', '\\'], "");
    let mut response = next.run(request).await;
    if download
        && response.status().is_success()
        && let Ok(value) = HeaderValue::from_str(&format!("attachment; filename=\"{name}\""))
    {
        response
            .headers_mut()
            .insert(header::CONTENT_DISPOSITION, value);
    }
    response
}

async fn index() -> Response {
    asset(
        "index.html",
        "text/html; charset=utf-8",
        include_str!("../assets/index.html"),
    )
    .await
}

/// Embedded dashboard files. Set REAPER_ASSETS to a folder to serve them from
/// disk instead while working on the UI.
async fn asset(name: &'static str, kind: &'static str, body: &'static str) -> Response {
    let body = match std::env::var_os("REAPER_ASSETS") {
        Some(dir) => tokio::fs::read_to_string(std::path::Path::new(&dir).join(name))
            .await
            .unwrap_or_else(|_| body.to_string()),
        None => body.to_string(),
    };
    (
        [
            (header::CONTENT_TYPE, kind),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        body,
    )
        .into_response()
}

// ---- errors -------------------------------------------------------------

pub struct ApiError(StatusCode, String);

impl ApiError {
    fn bad(message: impl Into<String>) -> Self {
        Self(StatusCode::BAD_REQUEST, message.into())
    }
    fn not_found() -> Self {
        Self(StatusCode::NOT_FOUND, "No such camera".into())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}

impl From<ControlError> for ApiError {
    fn from(err: ControlError) -> Self {
        let status = match err {
            ControlError::Unavailable(_) => StatusCode::SERVICE_UNAVAILABLE,
            ControlError::Bad(_) => StatusCode::BAD_REQUEST,
            ControlError::Camera(_) => StatusCode::BAD_GATEWAY,
        };
        Self(status, err.to_string())
    }
}

type ApiResult<T = Json<Value>> = Result<T, ApiError>;

fn ok() -> ApiResult {
    Ok(Json(json!({ "ok": true })))
}

async fn camera(state: &AppState, id: &str) -> Result<Arc<Camera>, ApiError> {
    state.manager.get(id).await.ok_or_else(ApiError::not_found)
}

// ---- auth ---------------------------------------------------------------

const COOKIE: &str = "rv_session";

fn session_cookie(headers: &HeaderMap) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|pair| {
            pair.trim()
                .strip_prefix(&format!("{COOKIE}="))
                .map(str::to_string)
        })
}

async fn password_required(state: &AppState) -> bool {
    !state.manager.config.read().await.server.password.is_empty()
}

fn logged_in(state: &AppState, headers: &HeaderMap) -> bool {
    session_cookie(headers).is_some_and(|token| state.sessions.lock().unwrap().contains(&token))
}

async fn require_login(State(state): Shared, request: Request, next: Next) -> Response {
    if password_required(&state).await && !logged_in(&state, request.headers()) {
        return ApiError(StatusCode::UNAUTHORIZED, "Sign in first".into()).into_response();
    }
    next.run(request).await
}

async fn session_info(State(state): Shared, headers: HeaderMap) -> Json<Value> {
    let required = password_required(&state).await;
    Json(json!({
        "password_required": required,
        "logged_in": !required || logged_in(&state, &headers),
        "version": env!("CARGO_PKG_VERSION"),
    }))
}

#[derive(Deserialize)]
struct LoginRequest {
    password: String,
}

async fn login(State(state): Shared, Json(request): Json<LoginRequest>) -> Response {
    let expected = state.manager.config.read().await.server.password.clone();
    if expected.is_empty() || !constant_eq(expected.as_bytes(), request.password.as_bytes()) {
        tokio::time::sleep(Duration::from_millis(700)).await;
        return ApiError(StatusCode::UNAUTHORIZED, "Wrong password".into()).into_response();
    }
    let token: String = (0..32)
        .map(|_| format!("{:02x}", rand::random::<u8>()))
        .collect();
    state.sessions.lock().unwrap().insert(token.clone());
    let cookie = format!("{COOKIE}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age=2592000");
    let mut response = Json(json!({ "ok": true })).into_response();
    if let Ok(value) = HeaderValue::from_str(&cookie) {
        response.headers_mut().insert(header::SET_COOKIE, value);
    }
    response
}

async fn logout(State(state): Shared, headers: HeaderMap) -> Response {
    if let Some(token) = session_cookie(&headers) {
        state.sessions.lock().unwrap().remove(&token);
    }
    let mut response = Json(json!({ "ok": true })).into_response();
    response.headers_mut().insert(
        header::SET_COOKIE,
        HeaderValue::from_static("rv_session=; Path=/; Max-Age=0"),
    );
    response
}

fn constant_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[derive(Deserialize)]
struct PasswordRequest {
    password: String,
}

async fn set_password(
    State(state): Shared,
    headers: HeaderMap,
    Json(request): Json<PasswordRequest>,
) -> ApiResult<Response> {
    let password = request.password.trim().to_string();
    if !password.is_empty() && password.len() < 6 {
        return Err(ApiError::bad("Use at least 6 characters"));
    }
    state
        .manager
        .set_password(password.clone())
        .await
        .map_err(ApiError::bad)?;
    state.sessions.lock().unwrap().clear();
    if password.is_empty() {
        return Ok(Json(json!({ "ok": true })).into_response());
    }
    // Keep the person who set it signed in.
    let token: String = (0..32)
        .map(|_| format!("{:02x}", rand::random::<u8>()))
        .collect();
    state.sessions.lock().unwrap().insert(token.clone());
    let _ = headers;
    let mut response = Json(json!({ "ok": true })).into_response();
    if let Ok(value) = HeaderValue::from_str(&format!(
        "{COOKIE}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age=2592000"
    )) {
        response.headers_mut().insert(header::SET_COOKIE, value);
    }
    Ok(response)
}

// ---- system -------------------------------------------------------------

async fn system(State(state): Shared) -> Json<Value> {
    let config = state.manager.config.read().await.clone();
    let (total, per_camera) = state.manager.storage.usage().await;
    let root = state.manager.storage.root();
    let root_abs = std::fs::canonicalize(&root).unwrap_or(root);
    Json(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "uptime_secs": state.started.elapsed().as_secs(),
        "ffmpeg": state.ffmpeg_version,
        "bind": state.bind,
        "config_path": state.manager.config_path.display().to_string(),
        "password_set": !config.server.password.is_empty(),
        "storage": {
            "config": config.storage,
            "path_absolute": root_abs.display().to_string().trim_start_matches(r"\\?\").to_string(),
            "used_bytes": total,
            "per_camera": per_camera.into_iter().map(|(c, b)| json!({ "camera": c, "bytes": b })).collect::<Vec<_>>(),
        },
    }))
}

async fn update_storage(State(state): Shared, Json(storage): Json<StorageConfig>) -> ApiResult {
    state
        .manager
        .update_storage(storage)
        .await
        .map_err(ApiError::bad)?;
    ok()
}

// ---- cameras ------------------------------------------------------------

async fn list_cameras(State(state): Shared) -> Json<Value> {
    let cameras: Vec<Value> = state
        .manager
        .list()
        .await
        .iter()
        .map(|c| c.summary())
        .collect();
    Json(json!({ "cameras": cameras }))
}

async fn get_camera(State(state): Shared, Path(id): Path<String>) -> ApiResult {
    Ok(Json(camera(&state, &id).await?.summary()))
}

async fn add_camera(State(state): Shared, Json(config): Json<CameraConfig>) -> ApiResult {
    let cam = state.manager.add(config).await.map_err(ApiError::bad)?;
    Ok(Json(cam.summary()))
}

async fn update_camera(
    State(state): Shared,
    Path(id): Path<String>,
    Json(config): Json<CameraConfig>,
) -> ApiResult {
    state
        .manager
        .update(&id, config)
        .await
        .map_err(ApiError::bad)?;
    ok()
}

async fn delete_camera(State(state): Shared, Path(id): Path<String>) -> ApiResult {
    state.manager.remove(&id).await.map_err(ApiError::bad)?;
    ok()
}

/// Try credentials without saving: log in, read the device version.
async fn test_camera(State(state): Shared, Json(config): Json<CameraConfig>) -> ApiResult {
    use crate::bc::conn::MSG_VERSION;
    use crate::config::SourceKind;
    match config.kind {
        SourceKind::Rtsp => {
            let url = if config.rtsp_main.is_empty() {
                &config.rtsp_sub
            } else {
                &config.rtsp_main
            };
            match crate::source::probe_rtsp(&state.manager.ffmpeg, url).await {
                Some(info) => Ok(Json(json!({ "ok": true, "info": info }))),
                None => Err(ApiError::bad("Could not open that RTSP stream")),
            }
        }
        SourceKind::Baichuan => {
            let conn = crate::bc::BcConnection::connect(
                &config.host,
                config.port,
                config.channel,
                &config.username,
                &config.password,
            )
            .await
            .map_err(|err| ApiError(StatusCode::BAD_GATEWAY, err.to_string()))?;
            let version = conn.request(MSG_VERSION, None, None).await.ok();
            let text = |tag: &str| {
                version
                    .as_ref()
                    .and_then(|v| crate::bc::xml::text(&v.xml, tag))
            };
            let mut http = Value::Null;
            if config.http_enabled {
                let api = crate::http_api::HttpApi::new(
                    &config.host,
                    config.http_port,
                    config.https,
                    &config.username,
                    &config.password,
                );
                http = match api.get("GetDevInfo", json!({})).await {
                    Ok(info) => json!({ "ok": true, "info": info["DevInfo"] }),
                    Err(err) => json!({ "ok": false, "error": err.to_string() }),
                };
                api.logout().await;
            }
            Ok(Json(json!({
                "ok": true,
                "name": text("name"),
                "model": text("type"),
                "firmware": text("firmwareVersion"),
                "serial": text("serialNumber"),
                "encryption": conn.login.encryption,
                "http": http,
            })))
        }
    }
}

#[derive(Deserialize)]
struct LiveQuery {
    stream: Option<String>,
}

async fn live(
    State(state): Shared,
    Path(id): Path<String>,
    Query(q): Query<LiveQuery>,
) -> ApiResult<Response> {
    let cam = camera(&state, &id).await?;
    let view = if q.stream.as_deref() == Some("main") {
        Arc::clone(&cam.live_main)
    } else {
        Arc::clone(&cam.live_sub)
    };
    let lease = view.demand.lease();
    let mut frames = view.frames.subscribe();
    let first = frames.borrow_and_update().clone();
    let body = stream::unfold(
        (frames, lease, first),
        |(mut frames, lease, pending)| async move {
            if let Some(frame) = pending {
                return Some((
                    Ok::<Bytes, Infallible>(mjpeg_part(&frame.data)),
                    (frames, lease, None),
                ));
            }
            loop {
                if frames.changed().await.is_err() {
                    return None;
                }
                let part = frames
                    .borrow_and_update()
                    .as_ref()
                    .map(|f| mjpeg_part(&f.data));
                if let Some(part) = part {
                    return Some((Ok(part), (frames, lease, None)));
                }
            }
        },
    );
    Ok(Response::builder()
        .header(
            header::CONTENT_TYPE,
            "multipart/x-mixed-replace; boundary=frame",
        )
        .header(header::CACHE_CONTROL, "no-store, no-cache, must-revalidate")
        .header("X-Accel-Buffering", "no")
        .body(Body::from_stream(body))
        .unwrap())
}

fn mjpeg_part(jpeg: &Bytes) -> Bytes {
    let header = format!(
        "--frame\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\n\r\n",
        jpeg.len()
    );
    let mut part = Vec::with_capacity(header.len() + jpeg.len() + 2);
    part.extend_from_slice(header.as_bytes());
    part.extend_from_slice(jpeg);
    part.extend_from_slice(b"\r\n");
    Bytes::from(part)
}

#[derive(Deserialize)]
struct SnapQuery {
    hd: Option<bool>,
    download: Option<bool>,
}

async fn snapshot(
    State(state): Shared,
    Path(id): Path<String>,
    Query(q): Query<SnapQuery>,
) -> ApiResult<Response> {
    let cam = camera(&state, &id).await?;
    let jpeg = cam.snapshot(q.hd.unwrap_or(false)).await?;
    let mut response = Response::builder()
        .header(header::CONTENT_TYPE, "image/jpeg")
        .header(header::CACHE_CONTROL, "no-store");
    if q.download.unwrap_or(false) {
        let name = format!(
            "{}-{}.jpg",
            id,
            chrono::Local::now().format("%Y%m%d-%H%M%S")
        );
        response = response.header(
            header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"{name}\""),
        );
    }
    Ok(response.body(Body::from(jpeg)).unwrap())
}

async fn save_snapshot(State(state): Shared, Path(id): Path<String>) -> ApiResult {
    let cam = camera(&state, &id).await?;
    let jpeg = cam.snapshot(true).await?;
    let path = state.manager.storage.snapshot_path(&id);
    tokio::fs::write(&path, &jpeg)
        .await
        .map_err(|err| ApiError(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?;
    let rel = path
        .strip_prefix(state.manager.storage.root())
        .unwrap_or(&path)
        .to_string_lossy()
        .replace('\\', "/");
    state.manager.events.emit(
        "snapshot",
        Some(&id),
        "Snapshot saved",
        json!({ "file": format!("/media/{rel}") }),
    );
    let absolute = std::fs::canonicalize(&path).unwrap_or(path);
    Ok(Json(json!({
        "ok": true,
        "file": format!("/media/{rel}"),
        "path": absolute.display().to_string().trim_start_matches(r"\\?\").to_string(),
    })))
}

#[derive(Deserialize)]
struct PtzRequest {
    command: String,
    speed: Option<u8>,
}

async fn ptz(State(state): Shared, Path(id): Path<String>, Json(r): Json<PtzRequest>) -> ApiResult {
    camera(&state, &id)
        .await?
        .ptz(&r.command, r.speed.unwrap_or(32))
        .await?;
    ok()
}

#[derive(Deserialize)]
struct LensRequest {
    what: String,
    direction: String,
}

async fn lens(
    State(state): Shared,
    Path(id): Path<String>,
    Json(r): Json<LensRequest>,
) -> ApiResult {
    camera(&state, &id)
        .await?
        .lens(&r.what, &r.direction)
        .await?;
    ok()
}

async fn presets(State(state): Shared, Path(id): Path<String>) -> ApiResult {
    let list = camera(&state, &id).await?.presets().await?;
    Ok(Json(json!({ "presets": list })))
}

#[derive(Deserialize)]
struct PresetRequest {
    id: u8,
    save_as: Option<String>,
}

async fn preset(
    State(state): Shared,
    Path(id): Path<String>,
    Json(r): Json<PresetRequest>,
) -> ApiResult {
    camera(&state, &id).await?.preset(r.id, r.save_as).await?;
    ok()
}

#[derive(Deserialize)]
struct OnOff {
    on: bool,
    duration: Option<u16>,
}

async fn floodlight(
    State(state): Shared,
    Path(id): Path<String>,
    Json(r): Json<OnOff>,
) -> ApiResult {
    camera(&state, &id)
        .await?
        .set_floodlight(r.on, r.duration.unwrap_or(180))
        .await?;
    ok()
}

async fn siren(State(state): Shared, Path(id): Path<String>, Json(r): Json<OnOff>) -> ApiResult {
    camera(&state, &id).await?.siren(r.on).await?;
    ok()
}

async fn reboot(State(state): Shared, Path(id): Path<String>) -> ApiResult {
    camera(&state, &id).await?.reboot().await?;
    ok()
}

async fn record(State(state): Shared, Path(id): Path<String>, Json(r): Json<OnOff>) -> ApiResult {
    let cam = camera(&state, &id).await?;
    cam.recorder.manual.send_replace(r.on);
    state.manager.events.emit(
        "recording",
        Some(&id),
        if r.on {
            "Manual recording on"
        } else {
            "Manual recording off"
        },
        json!({}),
    );
    ok()
}

async fn services(State(state): Shared, Path(id): Path<String>) -> ApiResult {
    Ok(Json(camera(&state, &id).await?.services().await?))
}

/// Body: `{"rtsp": true, "onvif": false, ...}`.
async fn set_services(
    State(state): Shared,
    Path(id): Path<String>,
    Json(changes): Json<std::collections::BTreeMap<String, bool>>,
) -> ApiResult {
    let cam = camera(&state, &id).await?;
    let list: Vec<(&str, bool)> = changes.iter().map(|(k, v)| (k.as_str(), *v)).collect();
    let result = cam.set_services(&list).await?;
    state.manager.events.emit(
        "settings",
        Some(&id),
        format!("Network services changed: {}", describe(&changes)),
        json!({}),
    );
    Ok(Json(result))
}

fn describe(changes: &std::collections::BTreeMap<String, bool>) -> String {
    changes
        .iter()
        .map(|(k, v)| format!("{k} {}", if *v { "on" } else { "off" }))
        .collect::<Vec<_>>()
        .join(", ")
}

async fn led(State(state): Shared, Path(id): Path<String>) -> ApiResult {
    Ok(Json(camera(&state, &id).await?.led().await?))
}

#[derive(Deserialize)]
struct LedRequest {
    ir: Option<String>,
    status_led: Option<String>,
}

async fn set_led(
    State(state): Shared,
    Path(id): Path<String>,
    Json(r): Json<LedRequest>,
) -> ApiResult {
    camera(&state, &id)
        .await?
        .set_led(r.ir, r.status_led)
        .await?;
    ok()
}

// ---- settings over the native protocol -----------------------------------

async fn native_all(State(state): Shared, Path(id): Path<String>) -> ApiResult {
    Ok(Json(camera(&state, &id).await?.settings_all().await?))
}

async fn native_group(
    State(state): Shared,
    Path((id, group)): Path<(String, String)>,
) -> ApiResult {
    Ok(Json(
        camera(&state, &id).await?.settings_group(&group).await?,
    ))
}

/// Body: a map of leaf paths to new values, e.g. `{"InputAdvanceCfg.flip": 1}`.
async fn native_apply(
    State(state): Shared,
    Path((id, group)): Path<(String, String)>,
    Json(changes): Json<std::collections::BTreeMap<String, Value>>,
) -> ApiResult {
    let cam = camera(&state, &id).await?;
    Ok(Json(cam.settings_apply(&group, &changes).await?))
}

async fn native_sync_time(State(state): Shared, Path(id): Path<String>) -> ApiResult {
    Ok(Json(camera(&state, &id).await?.sync_time().await?))
}

async fn osd_positions(State(state): Shared, Path(id): Path<String>) -> ApiResult {
    Ok(Json(camera(&state, &id).await?.osd_positions().await?))
}

#[derive(Deserialize)]
struct OsdPositionRequest {
    /// "name" or "time".
    overlay: String,
    /// One of `osd::POSITIONS`.
    position: String,
}

async fn set_osd_position(
    State(state): Shared,
    Path(id): Path<String>,
    Json(r): Json<OsdPositionRequest>,
) -> ApiResult {
    let overlay = crate::osd::Overlay::parse(&r.overlay)
        .ok_or_else(|| ApiError::bad(format!("Unknown overlay {}", r.overlay)))?;
    let cam = camera(&state, &id).await?;
    let result = cam.set_osd_position(overlay, &r.position).await?;
    state.manager.events.emit(
        "settings",
        Some(&id),
        format!(
            "{} moved to {}",
            if r.overlay == "name" {
                "Camera name"
            } else {
                "Date and time"
            },
            r.position
        ),
        json!({}),
    );
    Ok(Json(result))
}

// ---- settings over the HTTP API (optional, legacy) ------------------------

/// Read the common settings over the HTTP API in one go. Each entry is either
/// `{value, range}` or `{error}` so unsupported features simply drop out.
async fn settings(State(state): Shared, Path(id): Path<String>) -> ApiResult {
    let cam = camera(&state, &id).await?;
    let http = cam.require_http()?;
    let channel = cam.config.borrow().channel;
    let ch = json!({ "channel": channel });
    let commands: Vec<(&str, Value)> = vec![
        ("GetDevInfo", json!({})),
        ("GetImage", ch.clone()),
        ("GetIsp", ch.clone()),
        ("GetIrLights", ch.clone()),
        ("GetWhiteLed", ch.clone()),
        ("GetPowerLed", ch.clone()),
        ("GetOsd", ch.clone()),
        ("GetEnc", ch.clone()),
        ("GetTime", json!({})),
        ("GetNetPort", json!({})),
        ("GetHddInfo", json!({})),
        ("GetMdAlarm", ch.clone()),
        ("GetAudioCfg", ch.clone()),
    ];
    let mut out = serde_json::Map::new();
    for (cmd, param) in commands {
        let entry = match http.get_full(cmd, param).await {
            Ok(v) => v,
            Err(crate::http_api::HttpError::Network(e)) => {
                return Err(ApiError(StatusCode::BAD_GATEWAY, e));
            }
            Err(crate::http_api::HttpError::Auth(e)) => {
                return Err(ApiError(
                    StatusCode::BAD_GATEWAY,
                    format!("HTTP login failed: {e}"),
                ));
            }
            Err(err) => json!({ "error": err.to_string() }),
        };
        out.insert(cmd.trim_start_matches("Get").to_string(), entry);
    }
    Ok(Json(Value::Object(out)))
}

#[derive(Deserialize)]
struct ApplyRequest {
    cmd: String,
    param: Value,
}

const ALLOWED_SET: &[&str] = &[
    "SetImage",
    "SetIsp",
    "SetIrLights",
    "SetWhiteLed",
    "SetPowerLed",
    "SetOsd",
    "SetEnc",
    "SetTime",
    "SetMdAlarm",
    "SetAudioCfg",
    "SetNtp",
    "SetNetPort",
    "SetPtzPreset",
    "SetAutoFocus",
];

async fn apply_setting(
    State(state): Shared,
    Path(id): Path<String>,
    Json(r): Json<ApplyRequest>,
) -> ApiResult {
    if !ALLOWED_SET.contains(&r.cmd.as_str()) {
        return Err(ApiError::bad(format!(
            "{} is not a settings command; use the API console",
            r.cmd
        )));
    }
    let cam = camera(&state, &id).await?;
    let http = cam.require_http()?;
    http.set(&r.cmd, r.param)
        .await
        .map_err(ControlError::from)?;
    state.manager.events.emit(
        "camera",
        Some(&id),
        format!("Settings changed ({})", r.cmd),
        json!({}),
    );
    ok()
}

#[derive(Deserialize)]
struct BcRequest {
    msg_id: u32,
    /// XML body, without the `<?xml ?><body>` wrapper being required.
    body: Option<String>,
    /// "channel" (default) sends the channel extension, "none" sends none.
    ext: Option<String>,
}

/// Native-protocol console: send one Baichuan message, return the XML reply.
async fn bc_command(
    State(state): Shared,
    Path(id): Path<String>,
    Json(r): Json<BcRequest>,
) -> ApiResult {
    let cam = camera(&state, &id).await?;
    let conn = cam.require_bc()?;
    let ext = match r.ext.as_deref() {
        Some("none") => None,
        Some("channel") | None => Some(conn.channel_ext()),
        Some(other) => Some(other.to_string()),
    };
    let body = r.body.filter(|b| !b.trim().is_empty());
    match conn
        .request_with(
            r.msg_id,
            0,
            ext.as_deref(),
            body.as_deref(),
            Duration::from_secs(5),
        )
        .await
    {
        Ok(reply) => Ok(Json(
            json!({ "code": reply.response_code, "extension": reply.extension, "xml": reply.xml }),
        )),
        Err(crate::bc::BcError::Status(code)) => Ok(Json(json!({ "code": code, "xml": "" }))),
        Err(crate::bc::BcError::Timeout) => {
            Ok(Json(json!({ "code": 0, "xml": "", "timeout": true })))
        }
        Err(err) => Err(ControlError::from(err).into()),
    }
}

#[derive(Deserialize)]
struct RawRequest {
    cmd: String,
    action: Option<u8>,
    param: Option<Value>,
}

async fn raw_command(
    State(state): Shared,
    Path(id): Path<String>,
    Json(r): Json<RawRequest>,
) -> ApiResult {
    let cam = camera(&state, &id).await?;
    let http = cam.require_http()?;
    let reply = http
        .cmd(
            &r.cmd,
            r.action.unwrap_or(0),
            r.param.unwrap_or_else(|| json!({})),
        )
        .await
        .map_err(ControlError::from)?;
    Ok(Json(reply))
}

// ---- recordings & events --------------------------------------------------

#[derive(Deserialize)]
struct RecordingQuery {
    camera: Option<String>,
    date: Option<String>,
}

async fn recordings(State(state): Shared, Query(q): Query<RecordingQuery>) -> Json<Value> {
    let active = state.manager.active_segments().await;
    let list = state
        .manager
        .storage
        .list(
            q.camera.filter(|c| !c.is_empty()),
            q.date.filter(|d| !d.is_empty()),
            active,
        )
        .await;
    Json(json!({ "recordings": list }))
}

async fn recording_days(State(state): Shared, Query(q): Query<RecordingQuery>) -> Json<Value> {
    let days = state
        .manager
        .storage
        .days(q.camera.filter(|c| !c.is_empty()))
        .await;
    Json(json!({ "days": days }))
}

#[derive(Deserialize)]
struct DeleteRequest {
    ids: Vec<String>,
}

async fn delete_recording(State(state): Shared, Json(r): Json<DeleteRequest>) -> ApiResult {
    let active = state.manager.active_segments().await;
    let mut deleted = 0;
    for id in &r.ids {
        let Some(path) = state.manager.storage.resolve(id) else {
            continue;
        };
        if active.iter().any(|a| a.with_extension("") == path) {
            continue;
        }
        if state.manager.storage.delete(id).is_ok() {
            deleted += 1;
        }
    }
    Ok(Json(json!({ "ok": true, "deleted": deleted })))
}

#[derive(Deserialize)]
struct EventQuery {
    camera: Option<String>,
    kind: Option<String>,
    limit: Option<usize>,
}

async fn events(State(state): Shared, Query(q): Query<EventQuery>) -> Json<Value> {
    let list = state.manager.events.recent(
        q.camera.as_deref(),
        q.kind.as_deref(),
        q.limit.unwrap_or(200).min(1000),
    );
    Json(json!({ "events": list }))
}

async fn event_stream(
    State(state): Shared,
) -> Sse<impl Stream<Item = Result<SseEvent, Infallible>>> {
    let rx = state.manager.events.subscribe();
    let stream = BroadcastStream::new(rx).filter_map(|item| async move {
        let event = item.ok()?;
        SseEvent::default().json_data(&event).ok().map(Ok)
    });
    Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
}

async fn discover(State(state): Shared) -> ApiResult {
    let _guard = state
        .discovering
        .try_lock()
        .map_err(|_| ApiError(StatusCode::CONFLICT, "A scan is already running".into()))?;
    let found = crate::discovery::discover(9000).await;
    let cameras = state.manager.list().await;
    let known: Vec<(String, String)> = cameras
        .iter()
        .map(|c| (c.config.borrow().host.clone(), c.id.clone()))
        .collect();
    let list: Vec<Value> = found
        .into_iter()
        .map(|f| {
            let added = known
                .iter()
                .find(|(host, _)| *host == f.ip)
                .map(|(_, id)| id.clone());
            let mut v = serde_json::to_value(&f).unwrap_or(Value::Null);
            v["added"] = json!(added);
            v
        })
        .collect();
    Ok(Json(json!({ "devices": list })))
}
