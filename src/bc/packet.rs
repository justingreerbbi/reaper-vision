//! Baichuan wire framing.
//!
//! ```text
//! 0  u32 magic 0x0abcdef0
//! 4  u32 msg_id
//! 8  u32 body_len        (extension + payload)
//! 12 u8  channel_id
//! 13 u8  stream_type
//! 14 u16 msg_num
//! 16 u16 response_code
//! 18 u16 class           0x6514 / 0x6614 => 20-byte header
//! 20 u32 payload_offset  only for class 0x6414 / 0x0000 (24-byte header)
//! ```

pub const MAGIC: u32 = 0x0abc_def0;
pub const MAGIC_REV: u32 = 0x0fed_cba0;

pub const CLASS_LEGACY: u16 = 0x6514;
pub const CLASS_MODERN_20: u16 = 0x6614;
pub const CLASS_MODERN_24: u16 = 0x6414;
pub const CLASS_MODERN_ZERO: u16 = 0x0000;

const MAX_BODY: usize = 16 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Header {
    pub msg_id: u32,
    pub body_len: u32,
    pub channel_id: u8,
    pub stream_type: u8,
    pub msg_num: u16,
    pub response_code: u16,
    pub class: u16,
    pub payload_offset: Option<u32>,
}

/// A packet as it came off the wire; extension and payload are still encrypted.
#[derive(Clone, Debug)]
pub struct RawPacket {
    pub header: Header,
    pub extension: Vec<u8>,
    pub payload: Vec<u8>,
}

fn class_has_offset(class: u16) -> Option<bool> {
    match class {
        CLASS_LEGACY | CLASS_MODERN_20 => Some(false),
        CLASS_MODERN_24 | CLASS_MODERN_ZERO => Some(true),
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
pub fn encode(
    msg_id: u32,
    channel_id: u8,
    stream_type: u8,
    msg_num: u16,
    response_code: u16,
    class: u16,
    extension: &[u8],
    payload: &[u8],
) -> Vec<u8> {
    let has_offset = class_has_offset(class).unwrap_or(true);
    let body_len = extension.len() + payload.len();
    let mut out = Vec::with_capacity(24 + body_len);
    out.extend_from_slice(&MAGIC.to_le_bytes());
    out.extend_from_slice(&msg_id.to_le_bytes());
    out.extend_from_slice(&(body_len as u32).to_le_bytes());
    out.push(channel_id);
    out.push(stream_type);
    out.extend_from_slice(&msg_num.to_le_bytes());
    out.extend_from_slice(&response_code.to_le_bytes());
    out.extend_from_slice(&class.to_le_bytes());
    if has_offset {
        out.extend_from_slice(&(extension.len() as u32).to_le_bytes());
    }
    out.extend_from_slice(extension);
    out.extend_from_slice(payload);
    out
}

/// Remove and return the first complete packet in `buf`, resynchronising on
/// the magic if the stream is corrupt. Returns `None` when more bytes are needed.
pub fn pop_packet(buf: &mut Vec<u8>) -> Option<RawPacket> {
    loop {
        if buf.len() < 4 {
            return None;
        }
        let magic_at = buf.windows(4).position(|w| {
            let value = u32::from_le_bytes([w[0], w[1], w[2], w[3]]);
            value == MAGIC || value == MAGIC_REV
        });
        let Some(magic_at) = magic_at else {
            let keep = 3.min(buf.len());
            buf.drain(..buf.len() - keep);
            return None;
        };
        if magic_at > 0 {
            buf.drain(..magic_at);
        }
        if buf.len() < 20 {
            return None;
        }
        let class = u16_le(&buf[18..20]);
        let Some(has_offset) = class_has_offset(class) else {
            buf.drain(..1);
            continue;
        };
        let header_len = if has_offset { 24 } else { 20 };
        if buf.len() < header_len {
            return None;
        }
        let body_len = u32_le(&buf[8..12]) as usize;
        if body_len > MAX_BODY {
            buf.drain(..1);
            continue;
        }
        if buf.len() < header_len + body_len {
            return None;
        }
        let payload_offset = has_offset.then(|| u32_le(&buf[20..24]));
        let header = Header {
            msg_id: u32_le(&buf[4..8]),
            body_len: body_len as u32,
            channel_id: buf[12],
            stream_type: buf[13],
            msg_num: u16_le(&buf[14..16]),
            response_code: u16_le(&buf[16..18]),
            class,
            payload_offset,
        };
        let body = &buf[header_len..header_len + body_len];
        let split = match payload_offset {
            Some(offset) if (offset as usize) <= body.len() => offset as usize,
            _ => 0,
        };
        let packet = RawPacket {
            header,
            extension: body[..split].to_vec(),
            payload: body[split..].to_vec(),
        };
        buf.drain(..header_len + body_len);
        return Some(packet);
    }
}

pub fn u32_le(bytes: &[u8]) -> u32 {
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

pub fn u16_le(bytes: &[u8]) -> u16 {
    u16::from_le_bytes([bytes[0], bytes[1]])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_login_request_layout() {
        let packet = encode(1, 0, 0, 0, 0xdc12, CLASS_LEGACY, &[], &[]);
        assert_eq!(
            packet,
            [
                0xF0, 0xDE, 0xBC, 0x0A, 0x01, 0, 0, 0, 0, 0, 0, 0, 0x00, 0x00, 0x00, 0x00, 0x12,
                0xDC, 0x14, 0x65,
            ]
        );
    }

    #[test]
    fn round_trip_modern_packet() {
        let wire = encode(18, 0, 0, 513, 0, CLASS_MODERN_24, b"ext", b"payload!");
        let mut buf = vec![1, 2, 3];
        buf.extend_from_slice(&wire);
        buf.extend_from_slice(&[0xF0, 0xDE]);
        let packet = pop_packet(&mut buf).unwrap();
        assert_eq!(packet.header.msg_id, 18);
        assert_eq!(packet.header.msg_num, 513);
        assert_eq!(packet.extension, b"ext");
        assert_eq!(packet.payload, b"payload!");
        assert_eq!(buf, [0xF0, 0xDE]);
    }

    #[test]
    fn waits_for_partial_packets() {
        let wire = encode(3, 0, 1, 7, 0, CLASS_MODERN_ZERO, &[], &[9; 100]);
        let mut buf = wire[..50].to_vec();
        assert!(pop_packet(&mut buf).is_none());
        buf.extend_from_slice(&wire[50..]);
        assert_eq!(pop_packet(&mut buf).unwrap().payload.len(), 100);
    }
}
