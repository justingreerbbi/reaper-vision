//! The set of cameras, backed by the config file.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::json;
use tokio::sync::RwLock;

use crate::camera::Camera;
use crate::config::{self, CameraConfig, Config, StorageConfig};
use crate::events::EventBus;
use crate::storage::Storage;

pub struct Manager {
    pub config_path: PathBuf,
    pub config: RwLock<Config>,
    cameras: RwLock<BTreeMap<String, Arc<Camera>>>,
    pub storage: Arc<Storage>,
    pub events: Arc<EventBus>,
    pub ffmpeg: String,
}

impl Manager {
    pub fn new(config_path: PathBuf, config: Config, events: Arc<EventBus>) -> Arc<Self> {
        let ffmpeg = config.server.ffmpeg.clone();
        let storage = Storage::new(config.storage.clone(), ffmpeg.clone());
        let manager = Arc::new(Self {
            config_path,
            config: RwLock::new(config.clone()),
            cameras: RwLock::new(BTreeMap::new()),
            storage,
            events,
            ffmpeg,
        });
        let mut cameras = BTreeMap::new();
        for camera in config.cameras {
            cameras.insert(camera.id.clone(), manager.spawn(camera));
        }
        if let Ok(mut guard) = manager.cameras.try_write() {
            *guard = cameras;
        }
        manager
    }

    fn spawn(&self, config: CameraConfig) -> Arc<Camera> {
        Camera::start(
            config,
            Arc::clone(&self.storage),
            self.storage.config.subscribe(),
            Arc::clone(&self.events),
            self.ffmpeg.clone(),
        )
    }

    pub async fn list(&self) -> Vec<Arc<Camera>> {
        self.cameras.read().await.values().cloned().collect()
    }

    pub async fn get(&self, id: &str) -> Option<Arc<Camera>> {
        self.cameras.read().await.get(id).cloned()
    }

    async fn persist(&self) -> anyhow::Result<()> {
        let config = self.config.read().await.clone();
        let path = self.config_path.clone();
        tokio::task::spawn_blocking(move || config::save(&path, &config)).await??;
        Ok(())
    }

    pub async fn add(&self, mut camera: CameraConfig) -> Result<Arc<Camera>, String> {
        camera.validate()?;
        let mut config = self.config.write().await;
        let taken: Vec<String> = config.cameras.iter().map(|c| c.id.clone()).collect();
        camera.id = config::make_id(&camera.name, &taken);
        config.cameras.push(camera.clone());
        drop(config);
        self.persist().await.map_err(|e| e.to_string())?;
        let handle = self.spawn(camera.clone());
        self.cameras
            .write()
            .await
            .insert(camera.id.clone(), Arc::clone(&handle));
        self.events.emit(
            "system",
            Some(&camera.id),
            format!("Added camera {}", camera.name),
            json!({}),
        );
        Ok(handle)
    }

    /// Replace a camera's settings. Blank password and redacted URLs keep their old values.
    pub async fn update(&self, id: &str, mut camera: CameraConfig) -> Result<(), String> {
        let mut config = self.config.write().await;
        let Some(existing) = config.cameras.iter_mut().find(|c| c.id == id) else {
            return Err("No such camera".into());
        };
        camera.id = id.to_string();
        if camera.password.is_empty() {
            camera.password = existing.password.clone();
        }
        if camera.rtsp_main.contains('•') {
            camera.rtsp_main = existing.rtsp_main.clone();
        }
        if camera.rtsp_sub.contains('•') {
            camera.rtsp_sub = existing.rtsp_sub.clone();
        }
        camera.validate()?;
        *existing = camera.clone();
        drop(config);
        self.persist().await.map_err(|e| e.to_string())?;
        if let Some(handle) = self.get(id).await {
            handle.config.send_replace(camera);
        }
        Ok(())
    }

    pub async fn remove(&self, id: &str) -> Result<(), String> {
        let mut config = self.config.write().await;
        let before = config.cameras.len();
        config.cameras.retain(|c| c.id != id);
        if config.cameras.len() == before {
            return Err("No such camera".into());
        }
        drop(config);
        self.persist().await.map_err(|e| e.to_string())?;
        if let Some(camera) = self.cameras.write().await.remove(id) {
            camera.shutdown();
        }
        self.events
            .emit("system", Some(id), "Camera removed", json!({}));
        Ok(())
    }

    pub async fn update_storage(&self, storage: StorageConfig) -> Result<(), String> {
        if storage.path.as_os_str().is_empty() {
            return Err("Choose a folder for recordings".into());
        }
        std::fs::create_dir_all(&storage.path)
            .map_err(|e| format!("Cannot use that folder: {e}"))?;
        self.config.write().await.storage = storage.clone();
        self.persist().await.map_err(|e| e.to_string())?;
        self.storage.config.send_replace(storage);
        Ok(())
    }

    pub async fn set_password(&self, password: String) -> Result<(), String> {
        self.config.write().await.server.password = password;
        self.persist().await.map_err(|e| e.to_string())
    }

    pub async fn active_segments(&self) -> Vec<PathBuf> {
        self.list()
            .await
            .iter()
            .filter_map(|c| c.recorder.state.borrow().path.clone())
            .collect()
    }
}
