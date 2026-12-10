//! A small XML tree for the camera's settings documents.
//!
//! Settings are changed the way Reolink's own clients do it: read the whole
//! document, change a few leaves, send the whole document back. This module
//! parses a document, exposes it as JSON for the dashboard, edits leaves by
//! path and writes the document back in the camera's own layout.

use serde_json::{Map, Value};

use super::xml::{escape, unescape};

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Node {
    pub name: String,
    /// Raw attribute text including the leading space, e.g. ` version="1.1"`.
    pub attrs: String,
    /// Raw (still escaped) text of a leaf.
    pub text: String,
    pub children: Vec<Node>,
    /// Written as `<name />` in the source.
    pub self_closed: bool,
}

/// Parse a document and return its `<body>` element (or a synthetic root when
/// the document has no body wrapper).
pub fn parse(xml: &str) -> Option<Node> {
    let mut stack: Vec<Node> = vec![Node {
        name: "#root".into(),
        ..Default::default()
    }];
    let mut rest = xml;
    while let Some(lt) = rest.find('<') {
        let text = &rest[..lt];
        if let Some(top) = stack.last_mut()
            && top.children.is_empty()
        {
            top.text.push_str(text.trim());
        }
        let gt = lt + rest[lt..].find('>')?;
        let tag = &rest[lt + 1..gt];
        rest = &rest[gt + 1..];
        if tag.starts_with('?') || tag.starts_with('!') {
            continue;
        }
        if let Some(name) = tag.strip_prefix('/') {
            let node = stack.pop()?;
            if node.name != name.trim() {
                return None;
            }
            stack.last_mut()?.children.push(node);
            continue;
        }
        let self_closed = tag.ends_with('/');
        let tag = tag.trim_end_matches('/');
        let split = tag.find(char::is_whitespace).unwrap_or(tag.len());
        let node = Node {
            name: tag[..split].to_string(),
            attrs: tag[split..].trim_end().to_string(),
            self_closed,
            ..Default::default()
        };
        if self_closed {
            stack.last_mut()?.children.push(node);
        } else {
            stack.push(node);
        }
    }
    if stack.len() != 1 {
        return None;
    }
    let mut root = stack.pop()?;
    root.text.clear();
    if root.children.len() == 1 && root.children[0].name == "body" {
        return root.children.pop();
    }
    Some(root)
}

impl Node {
    pub fn is_leaf(&self) -> bool {
        self.children.is_empty()
    }

    /// Leaves become strings, elements become objects, repeated names arrays.
    pub fn to_json(&self) -> Value {
        if self.is_leaf() {
            return Value::String(unescape(&self.text));
        }
        let mut map = Map::new();
        for child in &self.children {
            let value = child.to_json();
            match map.get_mut(&child.name) {
                None => {
                    map.insert(child.name.clone(), value);
                }
                Some(Value::Array(list)) if self.count(&child.name) > 1 => list.push(value),
                Some(existing) => {
                    let first = existing.take();
                    *existing = Value::Array(vec![first, value]);
                }
            }
        }
        Value::Object(map)
    }

    fn count(&self, name: &str) -> usize {
        self.children.iter().filter(|c| c.name == name).count()
    }

    /// Follow `A.b[2].c` below this node.
    pub fn find_mut(&mut self, path: &str) -> Option<&mut Node> {
        let mut node = self;
        for segment in path.split('.') {
            let (name, index) = match segment.split_once('[') {
                Some((name, rest)) => (name, rest.trim_end_matches(']').parse::<usize>().ok()?),
                None => (segment, 0),
            };
            node = node
                .children
                .iter_mut()
                .filter(|c| c.name == name)
                .nth(index)?;
        }
        Some(node)
    }

    /// Set the text of the leaf at `path`. False when there is no such leaf.
    pub fn set(&mut self, path: &str, value: &str) -> bool {
        match self.find_mut(path) {
            Some(node) if node.is_leaf() => {
                node.text = escape(value);
                node.self_closed = false;
                true
            }
            _ => false,
        }
    }

    #[cfg(test)]
    pub fn get(&mut self, path: &str) -> Option<String> {
        self.find_mut(path)
            .filter(|n| n.is_leaf())
            .map(|n| unescape(&n.text))
    }

    fn write(&self, out: &mut String) {
        if self.self_closed && self.is_leaf() && self.text.is_empty() {
            out.push_str(&format!("<{}{} />\n", self.name, self.attrs));
        } else if self.is_leaf() {
            out.push_str(&format!(
                "<{}{}>{}</{}>\n",
                self.name, self.attrs, self.text, self.name
            ));
        } else {
            out.push_str(&format!("<{}{}>\n", self.name, self.attrs));
            for child in &self.children {
                child.write(out);
            }
            out.push_str(&format!("</{}>\n", self.name));
        }
    }

    /// The full document, laid out like the camera's own.
    pub fn to_document(&self) -> String {
        let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\n<body>\n");
        for child in &self.children {
            child.write(&mut out);
        }
        out.push_str("</body>\n");
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\n<body>\n<OsdChannelName version=\"1.1\">\n<channelId>0</channelId>\n<name>Front &amp; back</name>\n<enWatermark>1</enWatermark>\n</OsdChannelName>\n<List version=\"1.1\">\n<item>\n<id>0</id>\n</item>\n<item>\n<id>1</id>\n</item>\n<empty />\n<blank></blank>\n</List>\n</body>\n";

    #[test]
    fn round_trips_the_camera_layout() {
        let tree = parse(DOC).unwrap();
        assert_eq!(tree.to_document(), DOC);
    }

    #[test]
    fn json_view() {
        let json = parse(DOC).unwrap().to_json();
        assert_eq!(json["OsdChannelName"]["name"], "Front & back");
        assert_eq!(json["List"]["item"][1]["id"], "1");
        assert_eq!(json["List"]["empty"], "");
    }

    #[test]
    fn edits_leaves_by_path() {
        let mut tree = parse(DOC).unwrap();
        assert!(tree.set("OsdChannelName.enWatermark", "0"));
        assert!(tree.set("OsdChannelName.name", "A<B"));
        assert!(tree.set("List.item[1].id", "7"));
        assert!(!tree.set("List.item", "x"));
        assert!(!tree.set("OsdChannelName.missing", "x"));
        let doc = tree.to_document();
        assert!(doc.contains("<enWatermark>0</enWatermark>"));
        assert!(doc.contains("<name>A&lt;B</name>"));
        assert!(doc.contains("<item>\n<id>7</id>\n</item>"));
        assert_eq!(tree.get("List.item[0].id").as_deref(), Some("0"));
    }
}
