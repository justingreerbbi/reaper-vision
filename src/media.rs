//! Video frame types shared by every source (Baichuan, RTSP) and every
//! consumer (live view, recorder), plus Annex-B helpers.

use bytes::Bytes;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Codec {
    H264,
    H265,
}

impl Codec {
    /// The raw elementary-stream format name ffmpeg expects on `-f`.
    pub fn ffmpeg_format(self) -> &'static str {
        match self {
            Codec::H264 => "h264",
            Codec::H265 => "hevc",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Codec::H264 => "H.264",
            Codec::H265 => "H.265",
        }
    }

    pub fn from_tag(tag: &[u8]) -> Option<Self> {
        match tag {
            b"H264" | b"h264" => Some(Codec::H264),
            b"H265" | b"h265" | b"HEVC" | b"hevc" => Some(Codec::H265),
            _ => None,
        }
    }
}

/// One complete encoded picture in Annex-B form (start codes included).
#[derive(Clone, Debug)]
pub struct VideoFrame {
    pub codec: Codec,
    pub keyframe: bool,
    /// Presentation time in microseconds on a monotonic per-stream clock.
    pub ts_us: u64,
    pub data: Bytes,
}

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct StreamInfo {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub codec: Option<Codec>,
}

/// Turn wrapping 32-bit camera timestamps (or arrival times) into a smooth
/// monotonic 64-bit clock.
#[derive(Default)]
pub struct Timeline {
    last_raw: Option<u32>,
    base: u64,
    last_out: u64,
}

impl Timeline {
    pub fn push_wrapping_us(&mut self, raw: u32) -> u64 {
        if let Some(prev) = self.last_raw {
            let delta = raw.wrapping_sub(prev) as u64;
            // A jump larger than ten seconds is a camera clock reset, not elapsed time.
            let step = if delta > 10_000_000 { 66_666 } else { delta };
            self.base += step;
        }
        self.last_raw = Some(raw);
        self.last_out = self.base.max(self.last_out);
        self.last_out
    }
}

/// Iterate the NAL units inside an Annex-B buffer, yielding the bytes after each start code.
pub fn nal_units(data: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= data.len() {
        if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            starts.push(i + 3);
            i += 3;
        } else {
            i += 1;
        }
    }
    let mut out = Vec::with_capacity(starts.len());
    for (n, &start) in starts.iter().enumerate() {
        let mut end = starts.get(n + 1).map(|next| next - 3).unwrap_or(data.len());
        // A four-byte start code leaves one extra zero on the previous unit.
        while end > start && data[end - 1] == 0 && starts.get(n + 1).is_some() {
            end -= 1;
        }
        out.push(&data[start..end]);
    }
    out.into_iter()
}

/// True when the access unit contains an IDR / IRAP picture.
pub fn is_keyframe(codec: Codec, data: &[u8]) -> bool {
    nal_units(data).any(|nal| match (codec, nal.first()) {
        (Codec::H264, Some(byte)) => byte & 0x1F == 5,
        (Codec::H265, Some(byte)) => (16..=21).contains(&((byte >> 1) & 0x3F)),
        _ => false,
    })
}

/// Split a raw Annex-B byte stream into access units on access-unit-delimiter NALs.
/// The producer must insert AUDs (`-bsf:v h264_metadata=aud=insert`).
#[derive(Default)]
pub struct AudSplitter {
    buf: Vec<u8>,
}

impl AudSplitter {
    pub fn push(&mut self, codec: Codec, chunk: &[u8]) -> Vec<Vec<u8>> {
        self.buf.extend_from_slice(chunk);
        let mut positions = Vec::new();
        let mut i = 0;
        while i + 4 < self.buf.len() {
            if self.buf[i] == 0 && self.buf[i + 1] == 0 && self.buf[i + 2] == 1 {
                let header = self.buf[i + 3];
                let is_aud = match codec {
                    Codec::H264 => header & 0x1F == 9,
                    Codec::H265 => (header >> 1) & 0x3F == 35,
                };
                if is_aud {
                    let start = if i > 0 && self.buf[i - 1] == 0 {
                        i - 1
                    } else {
                        i
                    };
                    positions.push(start);
                }
                i += 3;
            } else {
                i += 1;
            }
        }
        let mut units = Vec::new();
        for pair in positions.windows(2) {
            units.push(self.buf[pair[0]..pair[1]].to_vec());
        }
        if let Some(&last) = positions.last() {
            self.buf.drain(..last);
        }
        if self.buf.len() > 8_000_000 {
            self.buf.clear();
        }
        units
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_h264_idr() {
        let frame = [
            0, 0, 0, 1, 0x67, 1, 2, 0, 0, 0, 1, 0x68, 3, 0, 0, 1, 0x65, 9, 9,
        ];
        assert!(is_keyframe(Codec::H264, &frame));
        let p = [0, 0, 0, 1, 0x41, 9, 9];
        assert!(!is_keyframe(Codec::H264, &p));
    }

    #[test]
    fn finds_h265_irap() {
        // NAL type 19 (IDR_W_RADL) => header byte 0x26
        let frame = [0, 0, 0, 1, 0x40, 1, 0, 0, 1, 0x26, 1, 7];
        assert!(is_keyframe(Codec::H265, &frame));
        let p = [0, 0, 0, 1, 0x02, 1, 7];
        assert!(!is_keyframe(Codec::H265, &p));
    }

    #[test]
    fn timeline_wraps() {
        let mut t = Timeline::default();
        assert_eq!(t.push_wrapping_us(u32::MAX - 10), 0);
        assert_eq!(t.push_wrapping_us(5), 16);
    }

    #[test]
    fn aud_splitter_cuts_units() {
        let mut s = AudSplitter::default();
        let stream = [
            0, 0, 0, 1, 0x09, 0xF0, 0, 0, 0, 1, 0x65, 1, 0, 0, 0, 1, 0x09, 0xF0, 0, 0, 0, 1, 0x41,
            2, 0, 0, 0, 1, 0x09, 0xF0,
        ];
        let units = s.push(Codec::H264, &stream);
        assert_eq!(units.len(), 2);
        assert!(is_keyframe(Codec::H264, &units[0]));
        assert!(!is_keyframe(Codec::H264, &units[1]));
    }
}
