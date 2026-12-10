//! Reaper Vision: an open-source local NVR and control portal for Reolink cameras.
#![cfg_attr(all(windows, feature = "desktop"), windows_subsystem = "windows")]

mod bc;
mod camera;
mod config;
#[cfg(feature = "desktop")]
mod desktop;
mod discovery;
mod events;
mod ffmpeg;
mod http_api;
mod hub;
mod live;
mod manager;
mod media;
mod native;
mod osd;
mod recorder;
mod source;
mod storage;
mod ts;
mod web;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use clap::{Parser, Subcommand};
use tracing_subscriber::EnvFilter;

use crate::config::{CameraConfig, Config, SourceKind};

#[derive(Parser)]
#[command(
    name = "reaper-vision",
    version,
    about = "Local NVR and control portal for Reolink cameras"
)]
struct Cli {
    /// Configuration file (created on first run).
    #[arg(
        long,
        short,
        env = "REAPER_CONFIG",
        default_value = "reaper-vision.toml",
        global = true
    )]
    config: PathBuf,
    /// Listen address for the dashboard, overriding the config file (e.g. 0.0.0.0:8787).
    #[arg(long, env = "REAPER_BIND", global = true)]
    bind: Option<String>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Run as a server only, with no window; open the dashboard in a browser.
    Serve,
    /// Scan the local network for cameras and exit.
    Discover,
    /// Log in to one camera and print what it reports.
    Probe {
        host: String,
        #[arg(long, default_value_t = 9000)]
        port: u16,
        #[arg(long, default_value = "admin")]
        user: String,
        #[arg(long, env = "REAPER_PASSWORD", default_value = "")]
        password: String,
        /// Also save a snapshot to this file.
        #[arg(long)]
        snapshot: Option<PathBuf>,
    },
}

fn main() -> anyhow::Result<()> {
    attach_console();
    #[cfg_attr(not(feature = "desktop"), allow(unused_mut))]
    let mut cli = Cli::parse();
    #[cfg(feature = "desktop")]
    if cli.command.is_none() {
        use_app_folder(&mut cli.config);
        init_logging(cli.config.parent().map(|dir| dir.join("reaper-vision.log")));
        return desktop::run(cli.config, cli.bind);
    }
    init_logging(None);
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(command(cli))
}

/// Started by double-click there is no console, so the app logs to a file
/// beside its config; otherwise logs go to the terminal.
fn init_logging(file: Option<PathBuf>) {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info,reaper_vision=info,ffmpeg=warn"));
    let builder = tracing_subscriber::fmt().with_env_filter(filter);
    match file.and_then(|path| std::fs::File::create(path).ok()) {
        Some(file) => builder
            .with_ansi(false)
            .with_writer(std::sync::Mutex::new(file))
            .init(),
        None => builder.init(),
    }
}

/// The app is built without a console window. When it is started from a
/// terminal, write there anyway so the command-line tools keep working.
fn attach_console() {
    #[cfg(all(windows, feature = "desktop"))]
    unsafe {
        use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

/// A double-clicked app can start in any folder. Unless the config file is
/// right here, keep it (and recordings) beside the program.
#[cfg(feature = "desktop")]
fn use_app_folder(config: &mut PathBuf) {
    if config.is_relative()
        && !config.exists()
        && let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
        && std::env::set_current_dir(dir).is_ok()
    {
        tracing::debug!("working in {}", dir.display());
    }
    if let Ok(full) = std::path::absolute(&*config) {
        *config = full;
    }
    // Relative paths in the config (such as `recordings`) are beside it,
    // also when the config was named with a full path from another folder.
    if let Some(dir) = config.parent()
        && std::env::set_current_dir(dir).is_ok()
    {
        tracing::debug!("working in {}", dir.display());
    }
}

async fn command(cli: Cli) -> anyhow::Result<()> {
    match cli.command.unwrap_or(Command::Serve) {
        Command::Serve => serve(cli.config, cli.bind, None, None).await,
        Command::Discover => {
            println!("Scanning the local network…");
            let found = discovery::discover(9000).await;
            if found.is_empty() {
                println!("No cameras found.");
            }
            for f in found {
                println!(
                    "{:<16} {:<8} {:<24} {:<20} ports {:?} via {}",
                    f.ip,
                    if f.reolink { "Reolink" } else { "device" },
                    f.name.unwrap_or_default(),
                    f.model.unwrap_or_default(),
                    f.ports,
                    f.methods.join(", ")
                );
            }
            Ok(())
        }
        Command::Probe {
            host,
            port,
            user,
            password,
            snapshot,
        } => probe(&host, port, &user, &password, snapshot).await,
    }
}

async fn probe(
    host: &str,
    port: u16,
    user: &str,
    password: &str,
    snapshot: Option<PathBuf>,
) -> anyhow::Result<()> {
    use crate::bc::conn::{MSG_VERSION, StreamKind};
    println!("Connecting to {host}:{port} as {user}…");
    let conn = bc::BcConnection::connect(host, port, 0, user, password).await?;
    println!("Logged in. Encryption: {}", conn.login.encryption);
    if let Ok(reply) = conn.request(MSG_VERSION, None, None).await {
        for tag in [
            "name",
            "type",
            "serialNumber",
            "firmwareVersion",
            "hardwareVersion",
            "buildDay",
        ] {
            if let Some(v) = bc::xml::text(&reply.xml, tag) {
                println!("  {tag:<16} {v}");
            }
        }
    }
    let mut stream = conn.start_stream(StreamKind::Sub).await?;
    let mut parser = bc::bcmedia::MediaParser::default();
    let mut frames = 0;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    if let Some(first) = stream.first.take()
        && let Some(b) = first.binary
    {
        frames += parser.push(&b).len();
    }
    while let Ok(Some(message)) = tokio::time::timeout_at(deadline, stream.packets.recv()).await {
        if let Some(binary) = message.binary {
            for record in parser.push(&binary) {
                match record {
                    bc::bcmedia::MediaRecord::Info { width, height, fps } => {
                        println!("  sub stream       {width}x{height} @ {fps} fps")
                    }
                    bc::bcmedia::MediaRecord::Video { codec, .. } => {
                        if frames == 0 {
                            println!("  codec            {}", codec.label());
                        }
                        frames += 1;
                    }
                    _ => {}
                }
            }
        }
    }
    println!("  video frames     {frames} in 5 s");
    conn.stop_stream(stream).await;
    if let Some(path) = snapshot {
        let jpeg = conn.snapshot().await?;
        std::fs::write(&path, &jpeg)?;
        println!("Snapshot saved to {}", path.display());
    }
    Ok(())
}

async fn serve(
    config_path: PathBuf,
    bind_override: Option<String>,
    ready: Option<std::sync::mpsc::Sender<String>>,
    stop: Option<tokio::sync::oneshot::Receiver<()>>,
) -> anyhow::Result<()> {
    let mut config = config::load(&config_path)?;
    let first_run = !config_path.exists();
    migrate_legacy_env(&mut config);
    if first_run || config.cameras.iter().any(|c| c.id.is_empty()) {
        let mut taken = Vec::new();
        for camera in &mut config.cameras {
            if camera.id.is_empty() {
                camera.id = config::make_id(&camera.name, &taken);
            }
            taken.push(camera.id.clone());
        }
        config::save(&config_path, &config).context("writing the config file")?;
    }
    let bind = bind_override.unwrap_or_else(|| config.server.bind.clone());

    let ffmpeg_version = ffmpeg::version(&config.server.ffmpeg);
    match &ffmpeg_version {
        Some(v) => tracing::info!("{v}"),
        None => tracing::warn!(
            "ffmpeg was not found ('{}'). Live view and recording need it: install ffmpeg and restart.",
            config.server.ffmpeg
        ),
    }

    let events_path = config_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.join("events.jsonl"))
        .unwrap_or_else(|| PathBuf::from("events.jsonl"));
    let events = Arc::new(events::EventBus::new(Some(events_path)));
    let manager = manager::Manager::new(config_path.clone(), config.clone(), Arc::clone(&events));
    events.emit(
        "system",
        None,
        format!("Reaper Vision {} started", env!("CARGO_PKG_VERSION")),
        serde_json::Value::Null,
    );

    // Housekeeping: recover interrupted recordings, then enforce retention hourly.
    {
        let manager = Arc::clone(&manager);
        tokio::spawn(async move {
            manager.storage.recover().await;
            loop {
                let active = manager.active_segments().await;
                let deleted = manager.storage.enforce_retention(active).await;
                if deleted > 0 {
                    manager.events.emit(
                        "system",
                        None,
                        format!("Retention removed {deleted} old files"),
                        serde_json::Value::Null,
                    );
                }
                tokio::time::sleep(Duration::from_secs(3600)).await;
            }
        });
    }
    // Pulse camera stats to the dashboard every two seconds.
    {
        let manager = Arc::clone(&manager);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(2)).await;
                let cameras: Vec<serde_json::Value> =
                    manager.list().await.iter().map(|c| c.summary()).collect();
                manager
                    .events
                    .pulse("cameras", None, serde_json::json!({ "cameras": cameras }));
            }
        });
    }

    let app = web::router(Arc::clone(&manager), ffmpeg_version, bind.clone());
    let listener = tokio::net::TcpListener::bind(&bind)
        .await
        .with_context(|| format!("could not listen on {bind}"))?;
    let local_only = bind.starts_with("127.") || bind.starts_with("localhost");
    println!();
    println!("  ▲ Reaper Vision {}", env!("CARGO_PKG_VERSION"));
    println!(
        "    Dashboard  http://{}",
        bind.replace("0.0.0.0", "localhost")
    );
    println!("    Config     {}", config_path.display());
    println!("    Cameras    {}", config.cameras.len());
    if !local_only && config.server.password.is_empty() {
        println!(
            "    Warning    listening on the network without a dashboard password; set one in Settings."
        );
    }
    println!();

    if let Some(ready) = ready {
        let _ = ready.send(bind.clone());
    }
    let serving = axum::serve(listener, app).with_graceful_shutdown(async {
        let _ = tokio::signal::ctrl_c().await;
    });
    match stop {
        // The app window closed: stop at once, open video connections included.
        Some(stop) => tokio::select! {
            result = serving => result?,
            _ = stop => {}
        },
        None => serving.await?,
    }
    // Let recordings close cleanly.
    for camera in manager.list().await {
        camera.shutdown();
    }
    tokio::time::sleep(Duration::from_millis(800)).await;
    Ok(())
}

/// The first version was configured with REAPER_* environment variables.
/// Carry such a camera into the config file so nothing is lost.
fn migrate_legacy_env(config: &mut Config) {
    let Ok(host) = std::env::var("REAPER_HOST") else {
        return;
    };
    if host.is_empty() || config.cameras.iter().any(|c| c.host == host) {
        return;
    }
    let camera = CameraConfig {
        name: std::env::var("REAPER_NAME").unwrap_or_else(|_| "Camera".into()),
        kind: SourceKind::Baichuan,
        host,
        port: std::env::var("REAPER_CAMERA_PORT")
            .ok()
            .and_then(|p| p.parse().ok())
            .unwrap_or(9000),
        username: std::env::var("REAPER_USER").unwrap_or_else(|_| "admin".into()),
        password: std::env::var("REAPER_PASSWORD").unwrap_or_default(),
        ..Default::default()
    };
    tracing::info!("imported camera {} from REAPER_HOST", camera.host);
    config.cameras.push(camera);
}
