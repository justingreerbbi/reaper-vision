//! Camera settings over the native protocol: no HTTP API needed.
//!
//! Each group is one get/set message pair. A change reads the group's current
//! document, edits the requested leaves and sends the document back.

use std::collections::BTreeMap;
use std::time::Duration;

use chrono::{Datelike, Local, Offset, Timelike};
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::bc::{BcConnection, BcError, tree, xml};
use crate::camera::{Camera, ControlError, ControlResult};

pub struct Group {
    pub key: &'static str,
    pub get: u32,
    pub set: Option<u32>,
    /// Addressed to one channel (extension carries `channelId`).
    pub channel: bool,
}

const fn group(key: &'static str, get: u32, set: Option<u32>, channel: bool) -> Group {
    Group {
        key,
        get,
        set,
        channel,
    }
}

/// Message ids from captures in the neolink dissector and the reolink_aio
/// library. Note the alarm-action groups read with the higher id.
pub const GROUPS: [Group; 20] = [
    group("image", 26, Some(25), true),
    group("osd", 44, Some(45), true),
    group("encoder", 56, Some(57), true),
    group("led", 208, Some(209), true),
    group("floodlight", 289, Some(290), true),
    group("audio", 264, Some(265), true),
    group("daynight", 296, Some(297), true),
    group("motion", 46, Some(47), true),
    group("ai", 299, Some(300), true),
    group("general", 104, Some(105), false),
    // The camera's own SD-card recording.
    group("recordcfg", 54, Some(55), true),
    group("record", 81, Some(82), true),
    // PIR motion sensor (battery and some floodlight models).
    group("pir", 212, Some(213), true),
    // What the camera itself does on an alarm.
    group("push", 219, Some(218), true),
    group("email", 217, Some(216), true),
    group("ftp", 70, Some(71), true),
    group("alarmsound", 232, Some(231), true),
    group("network", 76, None, false),
    group("streams", 146, None, false),
    group("support", 199, None, false),
];

/// What this camera can do, probed once per connection.
#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct Features {
    pub ptz: bool,
    pub zoom: bool,
    pub presets: bool,
    pub floodlight: bool,
    pub siren: bool,
    pub led: bool,
    pub tracking: bool,
    pub settings: bool,
}

fn find(key: &str) -> ControlResult<&'static Group> {
    GROUPS
        .iter()
        .find(|g| g.key == key)
        .ok_or_else(|| ControlError::Bad(format!("Unknown settings group {key}")))
}

async fn read(conn: &BcConnection, group: &Group) -> Result<tree::Node, BcError> {
    let ext = group.channel.then(|| conn.channel_ext());
    let reply = conn.request(group.get, ext.as_deref(), None).await?;
    let node =
        tree::parse(&reply.xml).ok_or_else(|| BcError::Protocol("unreadable settings".into()))?;
    if node.children.is_empty() {
        return Err(BcError::Status(404));
    }
    Ok(node)
}

fn leaf_text(value: &Value) -> Option<String> {
    match value {
        Value::Bool(b) => Some(if *b { "1" } else { "0" }.to_string()),
        Value::Number(n) => Some(n.to_string()),
        Value::String(s) => Some(s.clone()),
        _ => None,
    }
}

pub async fn probe_features(conn: &BcConnection) -> Features {
    let channel = conn.channel().to_string();
    let ext = conn.channel_ext();
    let ok = |id: u32| {
        let ext = ext.clone();
        async move {
            conn.request(id, Some(&ext), None)
                .await
                .is_ok_and(|r| r.xml.contains("version="))
        }
    };
    let mut features = Features {
        settings: true,
        ..Default::default()
    };
    if let Ok(reply) = conn.request(199, None, None).await {
        let items = xml::all(&reply.xml, "item");
        let mine = items
            .iter()
            .find(|item| xml::text(item, "chnID").as_deref() == Some(&channel))
            .copied()
            .unwrap_or("");
        let number = |tag: &str| {
            xml::text(mine, tag)
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or(0)
        };
        features.ptz = number("ptzType") > 0 || number("ptzControl") > 0;
        features.presets = number("ptzPreset") > 0;
        features.siren = xml::text(&reply.xml, "audioAlarm").is_some_and(|v| v != "0")
            && xml::text(mine, "noAudio").as_deref() != Some("1");
    } else {
        // Older firmware: assume the basics and let each control report errors.
        features.ptz = true;
        features.presets = true;
    }
    features.zoom = ok(294).await;
    features.floodlight = ok(289).await;
    features.led = ok(208).await;
    if features.ptz
        && let Ok(reply) = conn.request(299, Some(&ext), None).await
    {
        features.tracking = xml::text(&reply.xml, "smartTrack").is_some();
    }
    features
}

impl Camera {
    /// One settings group as JSON.
    pub async fn settings_group(&self, key: &str) -> ControlResult<Value> {
        let group = find(key)?;
        let conn = self.require_bc()?;
        Ok(read(&conn, group).await?.to_json())
    }

    /// Every group the camera answers; groups it lacks are simply absent.
    pub async fn settings_all(&self) -> ControlResult<Value> {
        let conn = self.require_bc()?;
        let mut groups = Map::new();
        // Ask for every group at once: a camera that lacks one may be slow to say so.
        let replies =
            futures_util::future::join_all(GROUPS.iter().map(|group| read(&conn, group))).await;
        for (group, reply) in GROUPS.iter().zip(replies) {
            match reply {
                Ok(node) => {
                    groups.insert(group.key.to_string(), node.to_json());
                }
                Err(BcError::Closed) => return Err(BcError::Closed.into()),
                Err(_) => {}
            }
        }
        Ok(json!({ "groups": groups }))
    }

    /// Change leaves of one group, e.g. `{"InputAdvanceCfg.flip": 1}`.
    /// Returns the group as the camera reports it afterwards.
    pub async fn settings_apply(
        &self,
        key: &str,
        changes: &BTreeMap<String, Value>,
    ) -> ControlResult<Value> {
        let group = find(key)?;
        let set = group
            .set
            .ok_or_else(|| ControlError::Bad(format!("{key} is read-only")))?;
        let conn = self.require_bc()?;
        let _one_at_a_time = self.settings_lock.lock().await;
        let mut doc = read(&conn, group).await?;
        for (path, value) in changes {
            let text = leaf_text(value).ok_or_else(|| {
                ControlError::Bad(format!("{path}: value must be text or a number"))
            })?;
            if !doc.set(path, &text) {
                return Err(ControlError::Bad(format!(
                    "This camera has no setting {path}"
                )));
            }
        }
        let ext = group.channel.then(|| conn.channel_ext());
        let body = doc.to_document();
        match conn
            .request_with(set, 0, ext.as_deref(), Some(&body), Duration::from_secs(6))
            .await
        {
            Ok(_) | Err(BcError::Timeout) => {}
            Err(BcError::Status(code)) => {
                return Err(ControlError::Camera(format!(
                    "The camera refused that setting (code {code})"
                )));
            }
            Err(err) => return Err(err.into()),
        }
        Ok(read(&conn, group).await?.to_json())
    }

    /// Set the camera's clock and time zone from this computer.
    pub async fn sync_time(&self) -> ControlResult<Value> {
        let now = Local::now();
        let offset = now.offset().fix().local_minus_utc();
        let mut changes = BTreeMap::new();
        for (path, value) in [
            ("SystemGeneral.timeZone", i64::from(-offset)),
            ("SystemGeneral.year", i64::from(now.year())),
            ("SystemGeneral.month", i64::from(now.month())),
            ("SystemGeneral.day", i64::from(now.day())),
            ("SystemGeneral.hour", i64::from(now.hour())),
            ("SystemGeneral.minute", i64::from(now.minute())),
            ("SystemGeneral.second", i64::from(now.second())),
        ] {
            changes.insert(path.to_string(), json!(value));
        }
        self.settings_apply("general", &changes).await
    }
}
