//! Baichuan ciphers: the legacy XOR "BCEncrypt" and AES-128-CFB.

use aes::Aes128;
use cfb_mode::cipher::{AsyncStreamCipher, KeyIvInit};
use md5::{Digest, Md5};

const XML_KEY: [u8; 8] = [0x1F, 0x2D, 0x3C, 0x4B, 0x5A, 0x69, 0x78, 0xFF];
const AES_IV: [u8; 16] = *b"0123456789abcdef";

/// The encryption the camera picked during login.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encryption {
    None,
    Bc,
    Aes,
    /// AES that also covers (part of) the binary media payload.
    FullAes,
}

impl Encryption {
    pub fn from_login_code(code: u16) -> Option<Self> {
        if code >> 8 != 0xdd {
            return None;
        }
        match code & 0xff {
            0x00 => Some(Self::None),
            0x01 => Some(Self::Bc),
            0x02 => Some(Self::Aes),
            0x12 => Some(Self::FullAes),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Bc => "xor",
            Self::Aes => "aes",
            Self::FullAes => "full-aes",
        }
    }
}

/// XOR cipher; symmetric. `offset` is the header's channel id.
pub fn bc_xor(data: &[u8], offset: u8) -> Vec<u8> {
    data.iter()
        .enumerate()
        .map(|(index, byte)| byte ^ XML_KEY[(offset as usize + index) % XML_KEY.len()] ^ offset)
        .collect()
}

pub fn aes_encrypt(data: &[u8], key: &[u8; 16]) -> Vec<u8> {
    let mut buf = data.to_vec();
    cfb_mode::Encryptor::<Aes128>::new(key.into(), &AES_IV.into()).encrypt(&mut buf);
    buf
}

pub fn aes_decrypt(data: &[u8], key: &[u8; 16]) -> Vec<u8> {
    let mut buf = data.to_vec();
    cfb_mode::Decryptor::<Aes128>::new(key.into(), &AES_IV.into()).decrypt(&mut buf);
    buf
}

/// Uppercase hex MD5, truncated to 31 characters as the camera expects.
pub fn md5_modern(value: &str) -> String {
    let digest = Md5::digest(value.as_bytes());
    let hex: String = digest.iter().map(|byte| format!("{byte:02X}")).collect();
    hex[..31].to_string()
}

/// AES key: the first 16 ASCII characters of uppercase-hex MD5("{nonce}-{password}").
pub fn aes_key(nonce: &str, password: &str) -> [u8; 16] {
    let material = md5_modern(&format!("{nonce}-{password}"));
    let mut key = [0u8; 16];
    key.copy_from_slice(&material.as_bytes()[..16]);
    key
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    #[test]
    fn modern_md5_drops_the_last_nibble() {
        assert_eq!(md5_modern("abc"), "900150983CD24FB0D6963F7D28E17F7");
    }

    #[test]
    fn aes_cfb_matches_the_camera_client() {
        let key = *b"0123456789abcdef";
        let cipher = aes_encrypt(b"hello world! this is my plaintext.", &key);
        assert_eq!(
            hex(&cipher),
            "1a1712e471fc8a6e72cb7c49597ddd0c5ce963a35259e028e02c5ee9250e2f391da4"
        );
        assert_eq!(
            aes_decrypt(&cipher, &key),
            b"hello world! this is my plaintext."
        );
    }

    #[test]
    fn xor_is_symmetric_and_opens_xml() {
        assert_eq!(bc_xor(&[0x23], 0), b"<");
        let text = b"<?xml version=\"1.0\"?>";
        assert_eq!(bc_xor(&bc_xor(text, 250), 250), text);
    }

    #[test]
    fn login_codes() {
        assert_eq!(
            Encryption::from_login_code(0xdd12),
            Some(Encryption::FullAes)
        );
        assert_eq!(Encryption::from_login_code(0xdd01), Some(Encryption::Bc));
        assert_eq!(Encryption::from_login_code(200), None);
    }
}
