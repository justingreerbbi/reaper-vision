//! The desktop app: the dashboard in its own window, with the server running
//! inside the same process. Closing the window stops everything cleanly.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::window::WindowBuilder;
use wry::{WebContext, WebViewBuilder};

pub fn run(config: PathBuf, bind: Option<String>) -> anyhow::Result<()> {
    let (ready_tx, ready_rx) = mpsc::channel::<String>();
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let (done_tx, done_rx) = mpsc::channel::<Option<String>>();
    std::thread::Builder::new()
        .name("server".into())
        .spawn(move || {
            let result = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .map_err(anyhow::Error::from)
                .and_then(|rt| {
                    rt.block_on(crate::serve(config, bind, Some(ready_tx), Some(stop_rx)))
                });
            if let Err(err) = &result {
                tracing::error!("server stopped: {err:#}");
            }
            let _ = done_tx.send(result.err().map(|e| format!("{e:#}")));
        })?;

    // Wait for the server to listen, or to fail.
    let page = loop {
        if let Ok(bind) = ready_rx.recv_timeout(Duration::from_millis(100)) {
            break Page::Url(local_url(&bind));
        }
        if let Ok(error) = done_rx.try_recv() {
            break Page::Error(error.unwrap_or_else(|| "The server stopped.".into()));
        }
    };

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let builder = WindowBuilder::new()
        .with_title("Reaper Vision")
        .with_inner_size(LogicalSize::new(1440.0, 900.0))
        .with_min_inner_size(LogicalSize::new(420.0, 520.0));
    #[cfg(windows)]
    let builder = {
        use tao::platform::windows::IconExtWindows;
        builder.with_window_icon(tao::window::Icon::from_resource(1, None).ok())
    };
    let window = builder.build(&event_loop)?;

    let mut context = WebContext::new(data_dir());
    let webview = WebViewBuilder::new_with_web_context(&mut context)
        .with_background_color((5, 5, 5, 255))
        .with_devtools(cfg!(debug_assertions));
    let downloads = Downloads::default();
    let webview = downloads.attach(webview, proxy);
    let webview = match &page {
        Page::Url(url) => webview.with_url(url),
        Page::Error(error) => webview.with_html(error_page(error)),
    };
    #[cfg(not(target_os = "linux"))]
    let webview = webview.build(&window)?;
    #[cfg(target_os = "linux")]
    let webview = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        webview.build_gtk(window.gtk_window())?
    };

    let mut stop = Some(stop_tx);
    event_loop.run(move |event, _, control_flow| {
        let _keep = (&webview, &window);
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                window.set_visible(false);
                *control_flow = ControlFlow::Exit;
            }
            Event::UserEvent(UserEvent::Download(report)) => {
                let script = format!(
                    "window.rvDownloaded && window.rvDownloaded({})",
                    serde_json::to_string(&report).unwrap_or_else(|_| "{}".into())
                );
                let _ = webview.evaluate_script(&script);
            }
            Event::LoopDestroyed => {
                // Let recordings close cleanly before the process ends.
                if let Some(stop) = stop.take() {
                    let _ = stop.send(());
                    let _ = done_rx.recv_timeout(Duration::from_secs(4));
                }
            }
            _ => {}
        }
    })
}

enum UserEvent {
    Download(serde_json::Value),
}

/// Files the window saves: snapshots and recordings go to the Downloads
/// folder, and the page hears when each one is done so it can say where.
#[derive(Clone, Default)]
struct Downloads {
    /// Where each download in progress is being written, by URL.
    pending: Arc<Mutex<HashMap<String, PathBuf>>>,
}

impl Downloads {
    fn attach<'a>(
        &self,
        builder: WebViewBuilder<'a>,
        proxy: tao::event_loop::EventLoopProxy<UserEvent>,
    ) -> WebViewBuilder<'a> {
        let started = self.clone();
        let done = self.clone();
        builder
            .with_download_started_handler(move |url, path| {
                started.pending.lock().unwrap().insert(url, path.clone());
                true
            })
            .with_download_completed_handler(move |url, path, ok| {
                let path = path.or_else(|| done.pending.lock().unwrap().remove(&url));
                let report = match path {
                    Some(path) if ok => {
                        serde_json::json!({
                            "ok": true,
                            "name": path.file_name().map(|n| n.to_string_lossy().into_owned()),
                            "path": path.display().to_string(),
                        })
                    }
                    _ => serde_json::json!({ "ok": false }),
                };
                let _ = proxy.send_event(UserEvent::Download(report));
            })
            .with_ipc_handler(move |request| {
                let Ok(message) = serde_json::from_str::<serde_json::Value>(request.body()) else {
                    return;
                };
                if let Some(path) = message.get("reveal").and_then(|p| p.as_str()) {
                    // Only selects the file in a file manager window: it is never opened.
                    let path = PathBuf::from(path);
                    if path.is_absolute() && path.exists() {
                        show_in_file_manager(&path);
                    }
                }
            })
    }
}

/// Open the file manager with the file selected.
fn show_in_file_manager(path: &Path) {
    #[cfg(target_os = "macos")]
    let result = std::process::Command::new("open")
        .arg("-R")
        .arg(path)
        .spawn();
    #[cfg(windows)]
    let result = std::process::Command::new("explorer")
        .arg(format!("/select,{}", path.display()))
        .spawn();
    #[cfg(not(any(target_os = "macos", windows)))]
    let result = std::process::Command::new("xdg-open")
        .arg(path.parent().unwrap_or(path))
        .spawn();
    if let Err(err) = result {
        tracing::warn!("could not open the file manager: {err}");
    }
}

enum Page {
    Url(String),
    Error(String),
}

/// The address the window opens: always this computer, whatever the server
/// listens on for the rest of the network.
fn local_url(bind: &str) -> String {
    let port = bind.rsplit(':').next().unwrap_or("8787");
    format!("http://127.0.0.1:{port}")
}

/// Where the built-in browser engine keeps its cache and login cookie.
fn data_dir() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("XDG_DATA_HOME"))
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))?;
    Some(base.join("ReaperVision").join("webview"))
}

fn error_page(error: &str) -> String {
    let error = error
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    format!(
        "<!doctype html><meta charset=utf-8><body style=\"background:#050505;color:#e8e8e8;\
         font:16px system-ui;display:grid;place-items:center;height:100vh;margin:0\">\
         <div style=\"max-width:520px;padding:24px\"><h2 style=\"color:#B2DDA3\">Reaper Vision could not start</h2>\
         <p>{error}</p><p style=\"color:#888\">If Reaper Vision is already open, close the other copy first.</p></div>"
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn window_always_opens_this_computer() {
        assert_eq!(super::local_url("0.0.0.0:8787"), "http://127.0.0.1:8787");
        assert_eq!(super::local_url("[::]:9001"), "http://127.0.0.1:9001");
    }
}
