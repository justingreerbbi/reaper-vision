//! "BcMedia": the container Reolink wraps video and audio in inside Baichuan
//! preview packets. Records can span many network packets.

use crate::media::Codec;

#[derive(Debug, Clone, PartialEq)]
pub enum MediaRecord {
    Info {
        width: u32,
        height: u32,
        fps: u8,
    },
    Video {
        codec: Codec,
        keyframe: bool,
        microseconds: u32,
        data: Vec<u8>,
    },
    /// Audio is recognised and skipped for now.
    Audio,
}

#[derive(Default)]
pub struct MediaParser {
    buf: Vec<u8>,
}

const MAX_FRAME: usize = 8 * 1024 * 1024;

impl MediaParser {
    pub fn push(&mut self, data: &[u8]) -> Vec<MediaRecord> {
        self.buf.extend_from_slice(data);
        let mut out = Vec::new();
        let mut idx = 0;
        loop {
            match parse_one(&self.buf[idx..]) {
                Parsed::Record(record, used) => {
                    out.push(record);
                    idx += used;
                }
                Parsed::NeedMore => break,
                Parsed::Garbage => match find_magic(&self.buf[idx + 1..]) {
                    Some(rel) => idx += 1 + rel,
                    None => {
                        idx = self.buf.len().saturating_sub(3);
                        break;
                    }
                },
            }
        }
        self.buf.drain(..idx);
        if self.buf.len() > MAX_FRAME * 2 {
            self.buf.clear();
        }
        out
    }
}

enum Parsed {
    Record(MediaRecord, usize),
    NeedMore,
    Garbage,
}

fn pad8(len: usize) -> usize {
    (8 - (len % 8)) % 8
}

fn u32_at(buf: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([buf[at], buf[at + 1], buf[at + 2], buf[at + 3]])
}

fn u16_at(buf: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([buf[at], buf[at + 1]])
}

enum Kind {
    Info,
    IFrame,
    PFrame,
    Aac,
    Adpcm,
}

fn kind(magic: &[u8]) -> Option<Kind> {
    match magic {
        b"1001" | b"1002" => Some(Kind::Info),
        b"05wb" => Some(Kind::Aac),
        b"01wb" => Some(Kind::Adpcm),
        [channel, b'0', b'd', b'c'] if channel.is_ascii_digit() => Some(Kind::IFrame),
        [channel, b'1', b'd', b'c'] if channel.is_ascii_digit() => Some(Kind::PFrame),
        _ => None,
    }
}

fn parse_one(buf: &[u8]) -> Parsed {
    if buf.len() < 4 {
        return Parsed::NeedMore;
    }
    let Some(kind) = kind(&buf[..4]) else {
        return Parsed::Garbage;
    };
    match kind {
        Kind::Info => {
            if buf.len() < 32 {
                return Parsed::NeedMore;
            }
            if u32_at(buf, 4) != 32 {
                return Parsed::Garbage;
            }
            Parsed::Record(
                MediaRecord::Info {
                    width: u32_at(buf, 8),
                    height: u32_at(buf, 12),
                    fps: buf[17],
                },
                32,
            )
        }
        Kind::IFrame | Kind::PFrame => {
            if buf.len() < 24 {
                return Parsed::NeedMore;
            }
            let Some(codec) = Codec::from_tag(&buf[4..8]) else {
                return Parsed::Garbage;
            };
            let size = u32_at(buf, 8) as usize;
            let extra = u32_at(buf, 12) as usize;
            if size > MAX_FRAME || extra > 1024 {
                return Parsed::Garbage;
            }
            let start = 24 + extra;
            let end = start + size;
            let next = end + pad8(size);
            if buf.len() < next {
                return Parsed::NeedMore;
            }
            Parsed::Record(
                MediaRecord::Video {
                    codec,
                    keyframe: matches!(kind, Kind::IFrame),
                    microseconds: u32_at(buf, 16),
                    data: buf[start..end].to_vec(),
                },
                next,
            )
        }
        Kind::Aac | Kind::Adpcm => {
            if buf.len() < 8 {
                return Parsed::NeedMore;
            }
            let size = u16_at(buf, 4) as usize;
            if size != u16_at(buf, 6) as usize {
                return Parsed::Garbage;
            }
            let next = 8 + size + pad8(size);
            if buf.len() < next {
                return Parsed::NeedMore;
            }
            Parsed::Record(MediaRecord::Audio, next)
        }
    }
}

fn find_magic(data: &[u8]) -> Option<usize> {
    data.windows(4).position(|window| kind(window).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn iframe(payload: &[u8], micros: u32) -> Vec<u8> {
        let mut out = b"00dcH264".to_vec();
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(&4u32.to_le_bytes());
        out.extend_from_slice(&micros.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&1_700_000_000u32.to_le_bytes());
        out.extend_from_slice(payload);
        out.extend(std::iter::repeat_n(0, pad8(payload.len())));
        out
    }

    #[test]
    fn parses_frames_split_across_packets() {
        let mut info = b"1001".to_vec();
        info.extend_from_slice(&32u32.to_le_bytes());
        info.extend_from_slice(&640u32.to_le_bytes());
        info.extend_from_slice(&360u32.to_le_bytes());
        info.extend_from_slice(&[0, 15]);
        info.extend_from_slice(&[0; 14]);
        let mut stream = info;
        stream.extend(iframe(&[0, 0, 0, 1, 0x65, 1, 2, 3, 4], 1000));
        let mut p = b"01dcH265".to_vec();
        p.extend_from_slice(&3u32.to_le_bytes());
        p.extend_from_slice(&0u32.to_le_bytes());
        p.extend_from_slice(&2000u32.to_le_bytes());
        p.extend_from_slice(&0u32.to_le_bytes());
        p.extend_from_slice(&[7, 8, 9, 0, 0, 0, 0, 0]);
        stream.extend(p);

        let mut parser = MediaParser::default();
        let mut records = parser.push(&stream[..40]);
        records.extend(parser.push(&stream[40..]));
        assert_eq!(records.len(), 3);
        assert_eq!(
            records[0],
            MediaRecord::Info {
                width: 640,
                height: 360,
                fps: 15
            }
        );
        match &records[1] {
            MediaRecord::Video {
                keyframe,
                data,
                microseconds,
                codec,
            } => {
                assert!(keyframe);
                assert_eq!(*codec, Codec::H264);
                assert_eq!(*microseconds, 1000);
                assert_eq!(data.len(), 9);
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            &records[2],
            MediaRecord::Video {
                keyframe: false,
                codec: Codec::H265,
                ..
            }
        ));
    }

    #[test]
    fn skips_garbage() {
        let mut stream = vec![1, 2, 3, 4, 5];
        stream.extend(iframe(&[1, 2, 3], 5));
        let records = MediaParser::default().push(&stream);
        assert_eq!(records.len(), 1);
    }
}
