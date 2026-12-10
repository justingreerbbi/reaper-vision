//! Where the camera name and the date/time sit on the picture.
//!
//! The native protocol (message 44 to read, 45 to write) stores each position
//! as two packed numbers, `topLeftX` and `topLeftY`. Each axis uses one of
//! three values: 1 for the left or top edge, 65536 for the right or bottom
//! edge, and 65537 for the centre. This was worked out on an E1 Outdoor SE PoE
//! (firmware v3.1.0.5223) by setting each named position through the HTTP API
//! and reading the pair back. It agrees with public captures from other models.
//!
//! A change is written over the native protocol. If the camera does not keep
//! it, the change goes through the camera's HTTP API instead, which names the
//! six positions. HTTP is switched on just for that change and off again.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::{Value, json};

use crate::bc::xml;
use crate::camera::{Camera, ControlError, ControlResult};
use crate::http_api::HttpApi;

const START: i64 = 1;
const END: i64 = 65536;
const CENTER: i64 = 65537;

/// The six positions, as the HTTP API names them, with their native pairs.
pub const POSITIONS: [(&str, (i64, i64)); 6] = [
    ("Upper Left", (START, START)),
    ("Top Center", (CENTER, START)),
    ("Upper Right", (END, START)),
    ("Lower Left", (START, END)),
    ("Bottom Center", (CENTER, END)),
    ("Lower Right", (END, END)),
];

const MSG_GET_OSD: u32 = 44;

/// Which overlay: the camera name or the date and time.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Overlay {
    Name,
    Time,
}

impl Overlay {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "name" => Some(Self::Name),
            "time" => Some(Self::Time),
            _ => None,
        }
    }
    fn native_tag(self) -> &'static str {
        match self {
            Self::Name => "OsdChannelName",
            Self::Time => "OsdDatetime",
        }
    }
    fn http_key(self) -> &'static str {
        match self {
            Self::Name => "osdChannel",
            Self::Time => "osdTime",
        }
    }
}

fn pair_of(position: &str) -> Option<(i64, i64)> {
    POSITIONS
        .iter()
        .find(|(name, _)| *name == position)
        .map(|(_, pair)| *pair)
}

fn name_of(pair: (i64, i64)) -> Option<&'static str> {
    POSITIONS
        .iter()
        .find(|(_, p)| *p == pair)
        .map(|(name, _)| *name)
}

/// The packed pair of one overlay in a message 44 reply.
fn native_pair(doc: &str, overlay: Overlay) -> Option<(i64, i64)> {
    let block = xml::all(doc, overlay.native_tag()).into_iter().next()?;
    let x = xml::text(block, "topLeftX")?.parse().ok()?;
    let y = xml::text(block, "topLeftY")?.parse().ok()?;
    Some((x, y))
}

impl Camera {
    async fn osd_native(&self) -> ControlResult<String> {
        let conn = self.require_bc()?;
        let ext = conn.channel_ext();
        Ok(conn.request(MSG_GET_OSD, Some(&ext), None).await?.xml)
    }

    /// Current positions: `{"name": {"position": "Lower Right" | null, …}, "time": …, "positions": […]}`.
    /// `null` is a custom position set elsewhere.
    pub async fn osd_positions(&self) -> ControlResult<Value> {
        let doc = self.osd_native().await?;
        let mut out = serde_json::Map::new();
        for (label, overlay) in [("name", Overlay::Name), ("time", Overlay::Time)] {
            let pair = native_pair(&doc, overlay);
            out.insert(
                label.into(),
                json!({
                    "position": pair.and_then(name_of),
                    "native": pair.map(|(x, y)| format!("{x},{y}")),
                    "present": pair.is_some(),
                }),
            );
        }
        out.insert(
            "positions".into(),
            json!(POSITIONS.iter().map(|(name, _)| *name).collect::<Vec<_>>()),
        );
        Ok(Value::Object(out))
    }

    /// Move the name or date/time to one of the six named positions.
    pub async fn set_osd_position(&self, overlay: Overlay, position: &str) -> ControlResult<Value> {
        let (x, y) = pair_of(position)
            .ok_or_else(|| ControlError::Bad(format!("Unknown position {position}")))?;
        let tag = overlay.native_tag();
        let changes = BTreeMap::from([
            (format!("{tag}.topLeftX"), json!(x)),
            (format!("{tag}.topLeftY"), json!(y)),
        ]);
        let native = self.settings_apply("osd", &changes).await;
        let kept = match &native {
            Ok(_) => native_pair(&self.osd_native().await?, overlay) == Some((x, y)),
            Err(_) => false,
        };
        if !kept {
            if let Err(err) = &native {
                tracing::info!(
                    "{}: native OSD position refused ({err}); trying HTTP",
                    self.id
                );
            }
            let before = self.osd_native().await?;
            self.set_osd_position_http(overlay, position).await?;
            // SetOsd can switch an overlay on as a side effect: put the
            // on/off switches back as they were.
            let mut restore = BTreeMap::new();
            if let Ok(after) = self.osd_native().await {
                for other in [Overlay::Name, Overlay::Time] {
                    let tag = other.native_tag();
                    let flag = |doc: &str| {
                        xml::all(doc, tag)
                            .into_iter()
                            .next()
                            .and_then(|block| xml::text(block, "enable"))
                    };
                    if let (Some(was), Some(now)) = (flag(&before), flag(&after))
                        && was != now
                    {
                        restore.insert(format!("{tag}.enable"), json!(was));
                    }
                }
            }
            if !restore.is_empty() {
                self.settings_apply("osd", &restore).await?;
            }
        }
        self.osd_positions().await
    }

    /// The same change through the HTTP API, switched on for the moment if it is off.
    async fn set_osd_position_http(&self, overlay: Overlay, position: &str) -> ControlResult<()> {
        let _one_at_a_time = self.settings_lock.lock().await;
        let mut switched_on = false;
        let http = match self.http() {
            Some(http) => http,
            None => {
                let services = self.services().await?;
                let https =
                    services["http"]["enabled"] != true && services["https"]["enabled"] == true;
                if services["http"]["enabled"] != true && !https {
                    if services.get("http").is_none() {
                        return Err(ControlError::Unavailable(
                            "This camera cannot move its on-screen text.".into(),
                        ));
                    }
                    self.set_services(&[("http", true)]).await?;
                    switched_on = true;
                }
                let service = if https { "https" } else { "http" };
                let port =
                    services[service]["port"]
                        .as_u64()
                        .unwrap_or(if https { 443 } else { 80 }) as u16;
                let config = self.config.borrow().clone();
                Arc::new(HttpApi::new(
                    &config.host,
                    port,
                    https,
                    &config.username,
                    &config.password,
                ))
            }
        };

        let channel = self.config.borrow().channel;
        let result = async {
            let mut osd = http.get("GetOsd", json!({ "channel": channel })).await?["Osd"].clone();
            if !osd[overlay.http_key()].is_object() {
                return Err(ControlError::Camera(
                    "The camera did not report its on-screen text settings.".into(),
                ));
            }
            osd[overlay.http_key()]["pos"] = json!(position);
            http.set("SetOsd", json!({ "Osd": osd })).await?;
            Ok(())
        }
        .await;

        if switched_on {
            http.logout().await;
            if let Err(err) = self.set_services(&[("http", false)]).await {
                tracing::warn!("{}: could not switch HTTP back off: {err}", self.id);
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPLY: &str = "<body><OsdChannelName version=\"1.1\"><channelId>0</channelId><name>Cammy02</name><enable>1</enable><topLeftX>65536</topLeftX><topLeftY>65536</topLeftY><enWatermark>0</enWatermark><enBgcolor>0</enBgcolor></OsdChannelName><OsdDatetime version=\"1.1\"><channelId>0</channelId><enable>1</enable><topLeftX>65537</topLeftX><topLeftY>1</topLeftY><width>0</width><height>0</height><language>Chinese</language></OsdDatetime></body>";

    #[test]
    fn reads_native_pairs() {
        assert_eq!(native_pair(REPLY, Overlay::Name), Some((65536, 65536)));
        assert_eq!(native_pair(REPLY, Overlay::Time), Some((65537, 1)));
    }

    #[test]
    fn names_every_position() {
        assert_eq!(name_of((65536, 65536)), Some("Lower Right"));
        assert_eq!(name_of((65537, 1)), Some("Top Center"));
        assert_eq!(name_of((1, 65536)), Some("Lower Left"));
        assert_eq!(name_of((300, 40)), None);
        for (name, pair) in POSITIONS {
            assert_eq!(pair_of(name), Some(pair));
        }
    }
}
