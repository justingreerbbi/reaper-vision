//! Small XML helpers and the request bodies Reaper Vision sends.
//! The camera's XML is flat and predictable, so a tag scanner is enough.

const DECL: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\n";

pub fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

pub fn unescape(value: &str) -> String {
    value
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// Text of the first `<tag>` (attributes allowed) in `xml`.
pub fn text(xml: &str, tag: &str) -> Option<String> {
    let (_, inner) = element(xml, tag)?;
    Some(unescape(inner.trim()))
}

/// Find the first element named `tag`; returns (index after it, inner text).
fn element<'a>(xml: &'a str, tag: &str) -> Option<(usize, &'a str)> {
    let mut from = 0;
    loop {
        let rel = xml[from..].find(&format!("<{tag}"))?;
        let open = from + rel;
        let after_name = open + 1 + tag.len();
        let next = xml[after_name..].chars().next()?;
        if next != '>' && next != ' ' && next != '/' {
            from = after_name;
            continue;
        }
        let gt = after_name + xml[after_name..].find('>')?;
        if xml[..gt].ends_with('/') {
            return Some((gt + 1, ""));
        }
        let close = format!("</{tag}>");
        let end = gt + 1 + xml[gt + 1..].find(&close)?;
        return Some((end + close.len(), &xml[gt + 1..end]));
    }
}

/// Inner XML of every `<tag>` element, in order.
pub fn all<'a>(xml: &'a str, tag: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some((used, inner)) = element(rest, tag) {
        out.push(inner);
        rest = &rest[used..];
    }
    out
}

pub fn extension(fields: &[(&str, String)]) -> String {
    let mut body = String::from(DECL);
    body.push_str("<Extension version=\"1.1\">\n");
    for (name, value) in fields {
        body.push_str(&format!("<{name}>{}</{name}>\n", escape(value)));
    }
    body.push_str("</Extension>\n");
    body
}

pub fn channel_extension(channel: u8) -> String {
    extension(&[("channelId", channel.to_string())])
}

fn wrap(inner: &str) -> String {
    format!("{DECL}<body>\n{inner}</body>\n")
}

pub fn login(user_hash: &str, pass_hash: &str) -> String {
    wrap(&format!(
        "<LoginUser version=\"1.1\">\n<userName>{user_hash}</userName>\n<password>{pass_hash}</password>\n<userVer>1</userVer>\n</LoginUser>\n<LoginNet version=\"1.1\">\n<type>LAN</type>\n<udpPort>0</udpPort>\n</LoginNet>\n"
    ))
}

pub fn preview(channel: u8, handle: u32, stream: &str) -> String {
    wrap(&format!(
        "<Preview version=\"1.1\">\n<channelId>{channel}</channelId>\n<handle>{handle}</handle>\n<streamType>{stream}</streamType>\n</Preview>\n"
    ))
}

pub fn preview_stop(channel: u8, handle: u32) -> String {
    wrap(&format!(
        "<Preview version=\"1.1\">\n<channelId>{channel}</channelId>\n<handle>{handle}</handle>\n</Preview>\n"
    ))
}

pub fn ptz(channel: u8, command: &str, speed: f32) -> String {
    wrap(&format!(
        "<PtzControl version=\"1.1\">\n<channelId>{channel}</channelId>\n<speed>{speed}</speed>\n<command>{command}</command>\n</PtzControl>\n"
    ))
}

pub fn ptz_preset(channel: u8, id: u8, name: Option<&str>, command: &str) -> String {
    let name = name
        .map(|name| format!("<name>{}</name>\n", escape(name)))
        .unwrap_or_default();
    wrap(&format!(
        "<PtzPreset version=\"1.1\">\n<channelId>{channel}</channelId>\n<presetList>\n<preset>\n<id>{id}</id>\n{name}<command>{command}</command>\n</preset>\n</presetList>\n</PtzPreset>\n"
    ))
}

pub fn floodlight(channel: u8, on: bool, duration: u16) -> String {
    let status = u8::from(on);
    wrap(&format!(
        "<FloodlightManual version=\"1\">\n<channelId>{channel}</channelId>\n<status>{status}</status>\n<duration>{duration}</duration>\n</FloodlightManual>\n"
    ))
}

/// Manual siren: sounds until switched off.
pub fn siren(channel: u8, on: bool) -> String {
    let on = u8::from(on);
    wrap(&format!(
        "<audioPlayInfo version=\"1.1\">
<channelId>{channel}</channelId>
<playMode>2</playMode>
<playDuration>0</playDuration>
<playTimes>1</playTimes>
<onOff>{on}</onOff>
</audioPlayInfo>
"
    ))
}

pub fn snap(channel: u8, stream: &str) -> String {
    wrap(&format!(
        "<Snap version=\"1.1\">\n<channelId>{channel}</channelId>\n<logicChannel>{channel}</logicChannel>\n<time>0</time>\n<fullFrame>0</fullFrame>\n<streamType>{stream}</streamType>\n</Snap>\n"
    ))
}

pub fn zoom_to(channel: u8, position: u32) -> String {
    wrap(&format!(
        "<StartZoomFocus version=\"1.1\">\n<channelId>{channel}</channelId>\n<command>zoomPos</command>\n<movePos>{position}</movePos>\n</StartZoomFocus>\n"
    ))
}

/// Network services a camera can switch on (Baichuan `ServerPort`).
pub const SERVICES: [&str; 5] = ["http", "https", "rtsp", "rtmp", "onvif"];

/// The per-service block newer firmware uses, e.g. `<HttpPort>` holding
/// `<httpPort>80</httpPort><enable>0</enable>`.
pub fn service_block(name: &str) -> String {
    let mut chars = name.chars();
    let first = chars
        .next()
        .map(|c| c.to_ascii_uppercase())
        .unwrap_or_default();
    format!("{first}{}Port", chars.as_str())
}

/// Whether a service is on, and its port, in either document layout.
pub fn service_state(doc: &str, name: &str) -> (Option<bool>, Option<u16>) {
    let port = text(doc, &format!("{name}Port")).and_then(|p| p.parse().ok());
    if let Some(block) = all(doc, &service_block(name)).into_iter().next() {
        return (text(block, "enable").map(|v| v == "1"), port);
    }
    (text(doc, &format!("{name}Enable")).map(|v| v == "1"), port)
}

/// Copy the services document, switching the services given on or off.
/// Unknown fields are carried over untouched so the camera keeps its ports.
///
/// Older firmware keeps `<httpEnable>`-style flags inside `<ServerPort>`;
/// newer firmware (v3.1, 2025) has one block per service with an `<enable>`.
pub fn server_port(current: &str, changes: &[(&str, bool)]) -> Option<String> {
    if changes
        .iter()
        .all(|(name, _)| current.contains(&format!("<{}", service_block(name))))
    {
        let start = current.find("<body>")? + "<body>".len();
        let end = current.rfind("</body>")?;
        let mut doc = current[start..end].trim_start_matches('\n').to_string();
        for (name, on) in changes {
            let block = service_block(name);
            let a = doc.find(&format!("<{block}"))?;
            let b = a + doc[a..].find(&format!("</{block}>"))?;
            let rel = doc[a..b].find("<enable>")? + "<enable>".len();
            let value_start = a + rel;
            let value_end = value_start + doc[value_start..b].find("</enable>")?;
            doc.replace_range(value_start..value_end, if *on { "1" } else { "0" });
        }
        return Some(wrap(&doc));
    }
    let start = current.find("<ServerPort")?;
    let end = current.find("</ServerPort>")? + "</ServerPort>".len();
    let mut doc = current[start..end].to_string();
    for (name, on) in changes {
        let tag = format!("{name}Enable");
        let open = format!("<{tag}>");
        let close = format!("</{tag}>");
        let value = if *on { "1" } else { "0" };
        match (doc.find(&open), doc.find(&close)) {
            (Some(a), Some(b)) if b > a => doc.replace_range(a + open.len()..b, value),
            _ => return None,
        }
    }
    Some(wrap(&format!(
        "{doc}
"
    )))
}

/// Rebuild a LedState document for a write: same fields, minus `ledVersion`.
pub fn led_state(channel: u8, ir_state: &str, light_state: &str) -> String {
    wrap(&format!(
        "<LedState version=\"1.1\">\n<channelId>{channel}</channelId>\n<state>{}</state>\n<lightState>{}</lightState>\n</LedState>\n",
        escape(ir_state),
        escape(light_state)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_port_flips_only_requested_flags() {
        let xml = "<?xml version=\"1.0\" encoding=\"UTF-8\" ?>
<body>
<ServerPort version=\"1.1\">
<mediaPort>9000</mediaPort>
<httpEnable>0</httpEnable>
<httpPort>80</httpPort>
<rtspEnable>0</rtspEnable>
<rtspPort>554</rtspPort>
</ServerPort>
</body>
";
        let out = server_port(xml, &[("http", true)]).unwrap();
        assert!(out.contains("<httpEnable>1</httpEnable>"));
        assert!(out.contains("<rtspEnable>0</rtspEnable>"));
        assert!(out.contains("<httpPort>80</httpPort>"));
        assert!(out.contains("<mediaPort>9000</mediaPort>"));
        assert!(server_port(xml, &[("onvif", true)]).is_none());
    }

    #[test]
    fn per_service_blocks() {
        let xml = "<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\n<body>\n<ServerPort version=\"1.1\">\n<serverPort>9000</serverPort>\n<enable>1</enable>\n</ServerPort>\n<HttpPort version=\"1.1\">\n<httpPort>80</httpPort>\n<enable>0</enable>\n</HttpPort>\n<RtspPort version=\"1.1\">\n<rtspPort>554</rtspPort>\n<enable>1</enable>\n</RtspPort>\n</body>\n";
        assert_eq!(service_state(xml, "http"), (Some(false), Some(80)));
        assert_eq!(service_state(xml, "rtsp"), (Some(true), Some(554)));
        let out = server_port(xml, &[("http", true)]).unwrap();
        assert_eq!(service_state(&out, "http"), (Some(true), Some(80)));
        assert_eq!(service_state(&out, "rtsp"), (Some(true), Some(554)));
        // The Baichuan port block is untouched.
        assert!(out.contains("<serverPort>9000</serverPort>\n<enable>1</enable>"));
    }

    #[test]
    fn reads_text_with_attributes_and_prefix_names() {
        let xml = "<body><AlarmEventList version=\"1.1\"><AlarmEvent version=\"1.1\"><channelId>0</channelId><status>MD</status><AItype>people</AItype></AlarmEvent></AlarmEventList></body>";
        assert_eq!(text(xml, "status").as_deref(), Some("MD"));
        assert_eq!(text(xml, "AItype").as_deref(), Some("people"));
        assert_eq!(all(xml, "AlarmEvent").len(), 1);
    }

    #[test]
    fn handles_lists() {
        let xml = "<presetList><preset><id>1</id><name>Gate</name></preset><preset><id>2</id><name>A &amp; B</name></preset></presetList>";
        let presets = all(xml, "preset");
        assert_eq!(presets.len(), 2);
        assert_eq!(text(presets[1], "name").as_deref(), Some("A & B"));
        // <presetList> must not be mistaken for <preset>
        assert_eq!(all(xml, "presetList").len(), 1);
    }
}
