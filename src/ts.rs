//! Minimal MPEG transport stream muxer for one H.264/H.265 video track.
//!
//! Recording straight to `.ts` keeps every byte safe if the process or power
//! dies mid-file; finished segments are remuxed to MP4 for browser playback.

use crate::media::Codec;

const PACKET: usize = 188;
const PID_PMT: u16 = 0x1000;
const PID_VIDEO: u16 = 0x0100;

pub struct TsMuxer {
    codec: Codec,
    cc_pat: u8,
    cc_pmt: u8,
    cc_video: u8,
    first_ts: Option<u64>,
}

impl TsMuxer {
    pub fn new(codec: Codec) -> Self {
        Self {
            codec,
            cc_pat: 0,
            cc_pmt: 0,
            cc_video: 0,
            first_ts: None,
        }
    }

    /// Mux one access unit (Annex-B). `ts_us` is the frame's microsecond clock.
    pub fn frame(&mut self, data: &[u8], ts_us: u64, keyframe: bool) -> Vec<u8> {
        let base = *self.first_ts.get_or_insert(ts_us);
        // Start at 1 s so the decoder has headroom; 90 kHz clock.
        let pts = (ts_us.saturating_sub(base)) * 9 / 100 + 90_000;
        let mut out = Vec::with_capacity(data.len() + data.len() / 180 * 4 + 3 * PACKET);
        if keyframe {
            out.extend(self.pat());
            out.extend(self.pmt());
        }

        let mut pes = Vec::with_capacity(data.len() + 32);
        pes.extend_from_slice(&[0x00, 0x00, 0x01, 0xE0, 0x00, 0x00]); // unbounded length
        pes.extend_from_slice(&[0x80, 0x80, 0x05]); // PTS only
        pes.extend_from_slice(&encode_pts(0x2, pts));
        // H.264 decoders like an access unit delimiter in front of every picture.
        let has_aud = match self.codec {
            Codec::H264 => crate::media::nal_units(data)
                .next()
                .is_some_and(|n| n.first().is_some_and(|b| b & 0x1F == 9)),
            Codec::H265 => crate::media::nal_units(data)
                .next()
                .is_some_and(|n| n.first().is_some_and(|b| (b >> 1) & 0x3F == 35)),
        };
        if !has_aud {
            match self.codec {
                Codec::H264 => pes.extend_from_slice(&[0, 0, 0, 1, 0x09, 0xF0]),
                Codec::H265 => pes.extend_from_slice(&[0, 0, 0, 1, 0x46, 0x01, 0x50]),
            }
        }
        pes.extend_from_slice(data);

        let mut offset = 0;
        let mut first = true;
        while offset < pes.len() {
            // Adaptation field contents after its length byte; None = no field.
            let mut af: Option<Vec<u8>> = None;
            if first {
                let flags = 0x10 | if keyframe { 0x40 } else { 0 };
                let mut fields = vec![flags];
                fields.extend_from_slice(&encode_pcr(pts.saturating_sub(9000)));
                af = Some(fields);
            }
            let af_total = af.as_ref().map_or(0, |f| 1 + f.len());
            let remaining = pes.len() - offset;
            let space = PACKET - 4 - af_total;
            if remaining < space {
                let stuff = space - remaining;
                match af.as_mut() {
                    Some(fields) => fields.extend(std::iter::repeat_n(0xFF, stuff)),
                    None if stuff == 1 => af = Some(Vec::new()),
                    None => {
                        let mut fields = vec![0x00];
                        fields.extend(std::iter::repeat_n(0xFF, stuff - 2));
                        af = Some(fields);
                    }
                }
            }
            let mut packet = Vec::with_capacity(PACKET);
            packet.push(0x47);
            packet.push((if first { 0x40 } else { 0 }) | ((PID_VIDEO >> 8) as u8 & 0x1F));
            packet.push(PID_VIDEO as u8);
            let control = if af.is_some() { 0x30 } else { 0x10 };
            packet.push(control | (self.cc_video & 0x0F));
            if let Some(fields) = &af {
                packet.push(fields.len() as u8);
                packet.extend_from_slice(fields);
            }
            let take = (PACKET - packet.len()).min(remaining);
            packet.extend_from_slice(&pes[offset..offset + take]);
            offset += take;
            debug_assert_eq!(packet.len(), PACKET);
            self.cc_video = (self.cc_video + 1) & 0x0F;
            out.extend_from_slice(&packet);
            first = false;
        }
        out
    }

    fn pat(&mut self) -> Vec<u8> {
        let section = [
            0x00,
            0xB0,
            0x0D,
            0x00,
            0x01,
            0xC1,
            0x00,
            0x00,
            0x00,
            0x01,
            0xE0 | (PID_PMT >> 8) as u8,
            PID_PMT as u8,
        ];
        let cc = self.cc_pat;
        self.cc_pat = (self.cc_pat + 1) & 0x0F;
        psi_packet(0x0000, cc, &section)
    }

    fn pmt(&mut self) -> Vec<u8> {
        let stream_type = match self.codec {
            Codec::H264 => 0x1B,
            Codec::H265 => 0x24,
        };
        let section = [
            0x02,
            0xB0,
            0x12,
            0x00,
            0x01,
            0xC1,
            0x00,
            0x00,
            0xE0 | (PID_VIDEO >> 8) as u8,
            PID_VIDEO as u8, // PCR PID
            0xF0,
            0x00,
            stream_type,
            0xE0 | (PID_VIDEO >> 8) as u8,
            PID_VIDEO as u8,
            0xF0,
            0x00,
        ];
        let cc = self.cc_pmt;
        self.cc_pmt = (self.cc_pmt + 1) & 0x0F;
        psi_packet(PID_PMT, cc, &section)
    }
}

fn psi_packet(pid: u16, cc: u8, section: &[u8]) -> Vec<u8> {
    let mut packet = vec![0xFFu8; PACKET];
    packet[0] = 0x47;
    packet[1] = 0x40 | ((pid >> 8) as u8 & 0x1F);
    packet[2] = pid as u8;
    packet[3] = 0x10 | (cc & 0x0F);
    packet[4] = 0; // pointer field
    packet[5..5 + section.len()].copy_from_slice(section);
    let crc = crc32_mpeg(section);
    packet[5 + section.len()..9 + section.len()].copy_from_slice(&crc.to_be_bytes());
    packet
}

fn encode_pts(prefix: u8, pts: u64) -> [u8; 5] {
    let pts = pts & 0x1_FFFF_FFFF;
    [
        (prefix << 4) | (((pts >> 30) as u8 & 0x07) << 1) | 1,
        (pts >> 22) as u8,
        (((pts >> 15) as u8 & 0x7F) << 1) | 1,
        (pts >> 7) as u8,
        ((pts as u8 & 0x7F) << 1) | 1,
    ]
}

fn encode_pcr(pcr: u64) -> [u8; 6] {
    let base = pcr & 0x1_FFFF_FFFF;
    [
        (base >> 25) as u8,
        (base >> 17) as u8,
        (base >> 9) as u8,
        (base >> 1) as u8,
        (((base & 1) as u8) << 7) | 0x7E,
        0x00,
    ]
}

fn crc32_mpeg(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= (byte as u32) << 24;
        for _ in 0..8 {
            crc = if crc & 0x8000_0000 != 0 {
                (crc << 1) ^ 0x04C1_1DB7
            } else {
                crc << 1
            };
        }
    }
    crc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc_matches_known_pat() {
        // Standard single-program PAT with PMT on PID 0x1000 => CRC 0x2AB104B2
        let section = [
            0x00, 0xB0, 0x0D, 0x00, 0x01, 0xC1, 0x00, 0x00, 0x00, 0x01, 0xF0, 0x00,
        ];
        assert_eq!(crc32_mpeg(&section), 0x2AB1_04B2);
    }

    #[test]
    fn packets_are_aligned_for_all_sizes() {
        for size in [
            1usize, 100, 160, 170, 171, 172, 173, 175, 176, 177, 178, 182, 183, 184, 400, 5000,
        ] {
            let mut mux = TsMuxer::new(Codec::H264);
            let mut data = vec![0, 0, 0, 1, 0x65];
            data.resize(size.max(5), 0xAB);
            for keyframe in [true, false] {
                let out = mux.frame(&data, 1000, keyframe);
                assert_eq!(out.len() % PACKET, 0, "size {size}");
                for chunk in out.chunks(PACKET) {
                    assert_eq!(chunk[0], 0x47);
                }
                // The payload must survive intact.
                let joined: Vec<u8> = out
                    .chunks(PACKET)
                    .filter(|p| u16::from_be_bytes([p[1] & 0x1F, p[2]]) == PID_VIDEO)
                    .flat_map(|p| {
                        let start = if p[3] & 0x20 != 0 {
                            5 + p[4] as usize
                        } else {
                            4
                        };
                        p[start..].to_vec()
                    })
                    .collect();
                assert!(joined.ends_with(&data), "size {size}");
            }
        }
    }
}
