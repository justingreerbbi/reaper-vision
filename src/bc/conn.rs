//! A logged-in Baichuan connection. One TCP socket carries control requests,
//! any number of video streams and the camera's own pushes (motion, keepalive).
//! A reader task routes every reply by (msg_id, msg_num) or, for pushes, by msg_id.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::Duration;

use bytes::Bytes;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::sync::{Mutex, mpsc, watch};
use tokio::time::timeout;

use super::crypto::{Encryption, aes_decrypt, aes_encrypt, aes_key, bc_xor, md5_modern};
use super::packet::{CLASS_LEGACY, CLASS_MODERN_24, RawPacket, encode, pop_packet};
use super::xml;

pub const MSG_LOGIN: u32 = 1;
pub const MSG_VIDEO: u32 = 3;
pub const MSG_VIDEO_STOP: u32 = 4;
pub const MSG_PTZ: u32 = 18;
pub const MSG_PTZ_PRESET: u32 = 19;
pub const MSG_REBOOT: u32 = 23;
pub const MSG_MOTION_REQUEST: u32 = 31;
pub const MSG_SET_SERVICES: u32 = 36;
pub const MSG_GET_SERVICES: u32 = 37;
pub const MSG_MOTION: u32 = 33;
pub const MSG_VERSION: u32 = 80;
pub const MSG_PING: u32 = 93;
pub const MSG_SNAP: u32 = 109;
pub const MSG_GET_PTZ_PRESET: u32 = 190;
pub const MSG_GET_LED: u32 = 208;
pub const MSG_SET_LED: u32 = 209;
pub const MSG_UDP_KEEPALIVE: u32 = 234;
pub const MSG_SIREN: u32 = 263;
pub const MSG_FLOODLIGHT: u32 = 288;
pub const MSG_FLOODLIGHT_STATUS: u32 = 291;
pub const MSG_GET_ZOOM: u32 = 294;
pub const MSG_SET_ZOOM: u32 = 295;
pub const MSG_SIREN_STATUS: u32 = 547;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(8);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(6);

#[derive(Debug, thiserror::Error)]
pub enum BcError {
    #[error("cannot reach the camera: {0}")]
    Io(#[from] std::io::Error),
    #[error("the camera did not answer in time")]
    Timeout,
    #[error("the camera rejected the user name or password")]
    Auth,
    #[error("the camera answered with status {0}")]
    Status(u16),
    #[error("the connection to the camera closed")]
    Closed,
    #[error("unexpected reply from the camera: {0}")]
    Protocol(String),
}

pub type BcResult<T> = Result<T, BcError>;

/// A decrypted message.
#[derive(Clone, Debug)]
pub struct Message {
    pub msg_id: u32,
    pub msg_num: u16,
    pub response_code: u16,
    #[allow(dead_code)]
    pub extension: String,
    pub xml: String,
    pub binary: Option<Bytes>,
}

impl Message {
    pub fn ok(&self) -> bool {
        matches!(self.response_code, 0 | 200 | 201)
    }
}

#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct LoginInfo {
    pub encryption: String,
    pub device_xml_resolution: Option<String>,
}

type RouteMap = HashMap<(u32, u16), mpsc::UnboundedSender<Message>>;

struct Shared {
    writer: Mutex<OwnedWriteHalf>,
    routes: std::sync::Mutex<RouteMap>,
    pushes: std::sync::Mutex<HashMap<u32, mpsc::UnboundedSender<Message>>>,
    encryption: Encryption,
    key: [u8; 16],
    channel: u8,
    next_num: AtomicU16,
    closed: watch::Sender<bool>,
}

pub struct BcConnection {
    shared: Arc<Shared>,
    reader: tokio::task::JoinHandle<()>,
    pub login: LoginInfo,
}

impl Drop for BcConnection {
    fn drop(&mut self) {
        self.reader.abort();
        let _ = self.shared.closed.send(true);
    }
}

pub enum StreamKind {
    Main,
    Sub,
}

impl StreamKind {
    fn handle(&self) -> u32 {
        match self {
            StreamKind::Main => 0,
            StreamKind::Sub => 256,
        }
    }
    fn stream_type(&self) -> u8 {
        match self {
            StreamKind::Main => 0,
            StreamKind::Sub => 1,
        }
    }
    fn name(&self) -> &'static str {
        match self {
            StreamKind::Main => "mainStream",
            StreamKind::Sub => "subStream",
        }
    }
}

/// A running preview. Dropping it stops routing; call `stop` to tell the camera.
pub struct StreamHandle {
    pub msg_num: u16,
    /// The acknowledgement, when it already carried media.
    pub first: Option<Message>,
    pub packets: mpsc::UnboundedReceiver<Message>,
    handle: u32,
    stream_type: u8,
}

impl BcConnection {
    pub async fn connect(
        host: &str,
        port: u16,
        channel: u8,
        user: &str,
        password: &str,
    ) -> BcResult<Self> {
        let address = format!("{host}:{port}");
        let stream = timeout(CONNECT_TIMEOUT, TcpStream::connect(&address))
            .await
            .map_err(|_| BcError::Timeout)??;
        stream.set_nodelay(true)?;
        let (mut read, mut write) = stream.into_split();
        let mut buf = Vec::new();

        // 1. Ask for a nonce, offering up to full AES.
        let msg_num = 0u16;
        let hello = encode(
            MSG_LOGIN,
            channel,
            0,
            msg_num,
            0xdc12,
            CLASS_LEGACY,
            &[],
            &[],
        );
        write_all(&mut write, &hello).await?;
        let reply = read_packet(&mut read, &mut buf).await?;
        let encryption =
            Encryption::from_login_code(reply.header.response_code).ok_or_else(|| {
                BcError::Protocol(format!(
                    "login challenge had code {:#06x}",
                    reply.header.response_code
                ))
            })?;
        let challenge = login_plain(&reply, encryption, channel);
        let nonce = xml::text(&challenge, "nonce")
            .ok_or_else(|| BcError::Protocol("no nonce in the login challenge".into()))?;

        // 2. Modern login: hashed credentials, always XOR-encrypted.
        let body = xml::login(
            &md5_modern(&format!("{user}{nonce}")),
            &md5_modern(&format!("{password}{nonce}")),
        );
        let body = if encryption == Encryption::None {
            body.into_bytes()
        } else {
            bc_xor(body.as_bytes(), channel)
        };
        let login = encode(
            MSG_LOGIN,
            channel,
            0,
            msg_num,
            0,
            CLASS_MODERN_24,
            &[],
            &body,
        );
        write_all(&mut write, &login).await?;
        let reply = loop {
            let packet = read_packet(&mut read, &mut buf).await?;
            if packet.header.msg_id == MSG_LOGIN {
                break packet;
            }
        };
        if reply.extension.is_empty() && reply.payload.is_empty() {
            return Err(BcError::Auth);
        }
        if !matches!(reply.header.response_code, 200 | 0) {
            return Err(if reply.header.response_code == 400 {
                BcError::Auth
            } else {
                BcError::Status(reply.header.response_code)
            });
        }
        let device = login_plain(&reply, encryption, channel);
        if !device.contains("DeviceInfo") {
            return Err(BcError::Auth);
        }
        let resolution = xml::text(&device, "resolutionName");

        let (closed, _) = watch::channel(false);
        let shared = Arc::new(Shared {
            writer: Mutex::new(write),
            routes: Default::default(),
            pushes: Default::default(),
            encryption,
            key: aes_key(&nonce, password),
            channel,
            next_num: AtomicU16::new(1),
            closed,
        });
        let reader = tokio::spawn(reader_task(Arc::clone(&shared), read, buf));
        Ok(Self {
            shared,
            reader,
            login: LoginInfo {
                encryption: encryption.label().into(),
                device_xml_resolution: resolution,
            },
        })
    }

    pub fn channel(&self) -> u8 {
        self.shared.channel
    }

    pub fn closed(&self) -> watch::Receiver<bool> {
        self.shared.closed.subscribe()
    }

    pub fn is_closed(&self) -> bool {
        *self.shared.closed.borrow()
    }

    /// Receive every message the camera pushes with `msg_id` (motion, floodlight...).
    pub fn subscribe(&self, msg_id: u32) -> mpsc::UnboundedReceiver<Message> {
        let (tx, rx) = mpsc::unbounded_channel();
        self.shared.pushes.lock().unwrap().insert(msg_id, tx);
        rx
    }

    fn next_num(&self) -> u16 {
        self.shared.next_num.fetch_add(1, Ordering::Relaxed)
    }

    fn encrypt(&self, data: &[u8]) -> Vec<u8> {
        encrypt_with(
            self.shared.encryption,
            &self.shared.key,
            self.shared.channel,
            data,
        )
    }

    async fn send_raw(
        &self,
        msg_id: u32,
        stream_type: u8,
        msg_num: u16,
        extension: Option<&str>,
        body: Option<&str>,
    ) -> BcResult<()> {
        let ext = extension
            .map(|e| self.encrypt(e.as_bytes()))
            .unwrap_or_default();
        let payload = body.map(|b| self.encrypt(b.as_bytes())).unwrap_or_default();
        let packet = encode(
            msg_id,
            self.shared.channel,
            stream_type,
            msg_num,
            0,
            CLASS_MODERN_24,
            &ext,
            &payload,
        );
        let mut writer = self.shared.writer.lock().await;
        write_all(&mut writer, &packet).await
    }

    /// Send a request and wait for the camera's first answer to it.
    pub async fn request(
        &self,
        msg_id: u32,
        extension: Option<&str>,
        body: Option<&str>,
    ) -> BcResult<Message> {
        self.request_with(msg_id, 0, extension, body, REQUEST_TIMEOUT)
            .await
    }

    pub async fn request_with(
        &self,
        msg_id: u32,
        stream_type: u8,
        extension: Option<&str>,
        body: Option<&str>,
        wait: Duration,
    ) -> BcResult<Message> {
        if self.is_closed() {
            return Err(BcError::Closed);
        }
        let msg_num = self.next_num();
        let (tx, mut rx) = mpsc::unbounded_channel();
        self.shared
            .routes
            .lock()
            .unwrap()
            .insert((msg_id, msg_num), tx);
        let result = async {
            self.send_raw(msg_id, stream_type, msg_num, extension, body)
                .await?;
            let reply = timeout(wait, rx.recv())
                .await
                .map_err(|_| BcError::Timeout)?
                .ok_or(BcError::Closed)?;
            if reply.ok() {
                Ok(reply)
            } else {
                Err(BcError::Status(reply.response_code))
            }
        }
        .await;
        self.shared
            .routes
            .lock()
            .unwrap()
            .remove(&(msg_id, msg_num));
        result
    }

    /// For commands some firmware never acknowledges: silence counts as success.
    pub async fn request_lenient(
        &self,
        msg_id: u32,
        extension: Option<&str>,
        body: Option<&str>,
    ) -> BcResult<()> {
        match self
            .request_with(msg_id, 0, extension, body, Duration::from_millis(1500))
            .await
        {
            Ok(_) | Err(BcError::Timeout) => Ok(()),
            Err(err) => Err(err),
        }
    }

    pub fn channel_ext(&self) -> String {
        xml::channel_extension(self.shared.channel)
    }

    pub async fn start_stream(&self, kind: StreamKind) -> BcResult<StreamHandle> {
        let msg_num = self.next_num();
        let (tx, mut rx) = mpsc::unbounded_channel();
        self.shared
            .routes
            .lock()
            .unwrap()
            .insert((MSG_VIDEO, msg_num), tx);
        let body = xml::preview(self.shared.channel, kind.handle(), kind.name());
        let started = async {
            self.send_raw(MSG_VIDEO, kind.stream_type(), msg_num, None, Some(&body))
                .await?;
            let first = timeout(REQUEST_TIMEOUT, rx.recv())
                .await
                .map_err(|_| BcError::Timeout)?
                .ok_or(BcError::Closed)?;
            if !first.ok() {
                return Err(BcError::Status(first.response_code));
            }
            Ok(first)
        }
        .await;
        let first = match started {
            Ok(first) => first,
            Err(err) => {
                self.shared
                    .routes
                    .lock()
                    .unwrap()
                    .remove(&(MSG_VIDEO, msg_num));
                return Err(err);
            }
        };
        Ok(StreamHandle {
            msg_num,
            first: first.binary.is_some().then_some(first),
            packets: rx,
            handle: kind.handle(),
            stream_type: kind.stream_type(),
        })
    }

    pub async fn stop_stream(&self, stream: StreamHandle) {
        self.shared
            .routes
            .lock()
            .unwrap()
            .remove(&(MSG_VIDEO, stream.msg_num));
        let body = xml::preview_stop(self.shared.channel, stream.handle);
        let _ = self
            .request_with(
                MSG_VIDEO_STOP,
                stream.stream_type,
                None,
                Some(&body),
                Duration::from_secs(2),
            )
            .await;
    }

    /// Ask for a JPEG. The picture arrives as later msg 109 packets with a new msg_num.
    pub async fn snapshot(&self) -> BcResult<Bytes> {
        let mut data_rx = self.subscribe(MSG_SNAP);
        let ext = self.channel_ext();
        let body = xml::snap(self.shared.channel, "main");
        let reply = self.request(MSG_SNAP, Some(&ext), Some(&body)).await?;
        let size: usize = xml::text(&reply.xml, "pictureSize")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let mut jpeg = Vec::with_capacity(size);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            let message = tokio::time::timeout_at(deadline, data_rx.recv())
                .await
                .map_err(|_| BcError::Timeout)?
                .ok_or(BcError::Closed)?;
            if let Some(bin) = &message.binary {
                jpeg.extend_from_slice(bin);
            }
            if message.response_code == 201 || (size > 0 && jpeg.len() >= size) {
                break;
            }
        }
        self.shared.pushes.lock().unwrap().remove(&MSG_SNAP);
        if jpeg.is_empty() {
            return Err(BcError::Protocol("empty snapshot".into()));
        }
        Ok(Bytes::from(jpeg))
    }
}

fn encrypt_with(enc: Encryption, key: &[u8; 16], channel: u8, data: &[u8]) -> Vec<u8> {
    if data.is_empty() {
        return Vec::new();
    }
    match enc {
        Encryption::None => data.to_vec(),
        Encryption::Bc => bc_xor(data, channel),
        Encryption::Aes | Encryption::FullAes => aes_encrypt(data, key),
    }
}

fn decrypt_xml(enc: Encryption, key: &[u8; 16], channel: u8, data: &[u8]) -> String {
    if data.is_empty() {
        return String::new();
    }
    let primary = match enc {
        Encryption::None => data.to_vec(),
        Encryption::Bc => bc_xor(data, channel),
        Encryption::Aes | Encryption::FullAes => aes_decrypt(data, key),
    };
    if looks_like_xml(&primary) {
        return String::from_utf8_lossy(&primary).into_owned();
    }
    // Some firmware answers individual messages with the other cipher.
    for alt in [bc_xor(data, channel), aes_decrypt(data, key), data.to_vec()] {
        if looks_like_xml(&alt) {
            return String::from_utf8_lossy(&alt).into_owned();
        }
    }
    String::new()
}

fn looks_like_xml(data: &[u8]) -> bool {
    let start = data
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(data.len());
    let data = &data[start..];
    data.starts_with(b"<?xml") || data.starts_with(b"<body") || data.starts_with(b"<Extension")
}

fn login_plain(packet: &RawPacket, enc: Encryption, channel: u8) -> String {
    let data = if packet.payload.is_empty() {
        &packet.extension
    } else {
        &packet.payload
    };
    let plain = if enc == Encryption::None
        || (packet.header.response_code >> 8 == 0xdd && packet.header.response_code & 0xff == 0)
    {
        data.to_vec()
    } else {
        bc_xor(data, channel)
    };
    if looks_like_xml(&plain) {
        String::from_utf8_lossy(&plain).into_owned()
    } else if looks_like_xml(data) {
        String::from_utf8_lossy(data).into_owned()
    } else {
        String::new()
    }
}

async fn write_all(write: &mut OwnedWriteHalf, data: &[u8]) -> BcResult<()> {
    timeout(Duration::from_secs(5), write.write_all(data))
        .await
        .map_err(|_| BcError::Timeout)??;
    Ok(())
}

async fn read_packet(read: &mut OwnedReadHalf, buf: &mut Vec<u8>) -> BcResult<RawPacket> {
    let mut tmp = vec![0u8; 65_536];
    loop {
        if let Some(packet) = pop_packet(buf) {
            return Ok(packet);
        }
        let n = timeout(REQUEST_TIMEOUT, read.read(&mut tmp))
            .await
            .map_err(|_| BcError::Timeout)??;
        if n == 0 {
            return Err(BcError::Closed);
        }
        buf.extend_from_slice(&tmp[..n]);
    }
}

async fn reader_task(shared: Arc<Shared>, mut read: OwnedReadHalf, mut buf: Vec<u8>) {
    let mut binary_nums: HashSet<u16> = HashSet::new();
    let mut tmp = vec![0u8; 131_072];
    let idle = Duration::from_secs(90);
    'outer: loop {
        while let Some(packet) = pop_packet(&mut buf) {
            let header = &packet.header;
            let extension = decrypt_xml(
                shared.encryption,
                &shared.key,
                header.channel_id,
                &packet.extension,
            );
            match xml::text(&extension, "binaryData").as_deref() {
                Some("1") => {
                    binary_nums.insert(header.msg_num);
                }
                Some("0") => {
                    binary_nums.remove(&header.msg_num);
                }
                _ => {}
            }
            let is_binary = binary_nums.contains(&header.msg_num);
            let (xml_body, binary) = if is_binary {
                let data = open_binary(shared.encryption, &shared.key, &extension, &packet.payload);
                (String::new(), Some(Bytes::from(data)))
            } else {
                (
                    decrypt_xml(
                        shared.encryption,
                        &shared.key,
                        header.channel_id,
                        &packet.payload,
                    ),
                    None,
                )
            };
            let message = Message {
                msg_id: header.msg_id,
                msg_num: header.msg_num,
                response_code: header.response_code,
                extension,
                xml: xml_body,
                binary,
            };

            if message.msg_id == MSG_UDP_KEEPALIVE {
                let reply = encode(
                    MSG_UDP_KEEPALIVE,
                    header.channel_id,
                    header.stream_type,
                    header.msg_num,
                    200,
                    CLASS_MODERN_24,
                    &[],
                    &[],
                );
                let mut writer = shared.writer.lock().await;
                if write_all(&mut writer, &reply).await.is_err() {
                    break 'outer;
                }
                continue;
            }

            let routed = {
                let routes = shared.routes.lock().unwrap();
                routes
                    .get(&(message.msg_id, message.msg_num))
                    .map(|tx| tx.send(message.clone()).is_ok())
            };
            if routed == Some(true) {
                continue;
            }
            let pushed = {
                let pushes = shared.pushes.lock().unwrap();
                pushes
                    .get(&message.msg_id)
                    .map(|tx| tx.send(message.clone()).is_ok())
            };
            if pushed != Some(true) {
                tracing::trace!(
                    msg_id = message.msg_id,
                    code = message.response_code,
                    "unrouted message"
                );
            }
        }
        match timeout(idle, read.read(&mut tmp)).await {
            Ok(Ok(0)) | Ok(Err(_)) | Err(_) => break,
            Ok(Ok(n)) => buf.extend_from_slice(&tmp[..n]),
        }
    }
    let _ = shared.closed.send(true);
    shared.routes.lock().unwrap().clear();
    shared.pushes.lock().unwrap().clear();
}

/// Binary media: plain, except under full AES when the extension carries
/// `encryptLen`. Then the whole payload is ciphertext (padded by the camera) and
/// `encryptLen` is the real length after decryption, as neolink does it.
fn open_binary(enc: Encryption, key: &[u8; 16], extension: &str, payload: &[u8]) -> Vec<u8> {
    if enc != Encryption::FullAes {
        return payload.to_vec();
    }
    let Some(len) = xml::text(extension, "encryptLen").and_then(|v| v.parse::<usize>().ok()) else {
        return payload.to_vec();
    };
    let mut out = aes_decrypt(payload, key);
    out.truncate(len.min(out.len()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bc::bcmedia::{MediaParser, MediaRecord};
    use crate::bc::packet::CLASS_MODERN_20;
    use tokio::net::TcpListener;

    const NONCE: &str = "6b19a60f-TestNonce";
    const PASSWORD: &str = "hunter2";

    fn bcmedia_iframe(payload: &[u8]) -> Vec<u8> {
        let mut out = b"00dcH264".to_vec();
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&40_000u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(payload);
        out.extend(std::iter::repeat_n(0, (8 - payload.len() % 8) % 8));
        out
    }

    /// A fake camera speaking full-AES Baichuan, enough for one session.
    async fn mock_camera(listener: TcpListener) {
        let (mut sock, _) = listener.accept().await.unwrap();
        let key = aes_key(NONCE, PASSWORD);
        let mut buf = Vec::new();
        let mut tmp = vec![0u8; 65536];
        let next = |buf: &mut Vec<u8>| pop_packet(buf);
        macro_rules! read_one {
            () => {
                loop {
                    if let Some(p) = next(&mut buf) {
                        break p;
                    }
                    let n = sock.read(&mut tmp).await.unwrap();
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                }
            };
        }
        let hello = read_one!();
        assert_eq!(hello.header.class, CLASS_LEGACY);
        let challenge = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\n<body>\n<Encryption version=\"1.1\">\n<type>md5</type>\n<nonce>{NONCE}</nonce>\n</Encryption>\n</body>\n"
        );
        let reply = encode(
            1,
            0,
            0,
            hello.header.msg_num,
            0xdd12,
            CLASS_MODERN_20,
            &[],
            &bc_xor(challenge.as_bytes(), 0),
        );
        sock.write_all(&reply).await.unwrap();

        let login = read_one!();
        let body = String::from_utf8(bc_xor(&login.payload, 0)).unwrap();
        assert!(body.contains(&md5_modern(&format!("admin{NONCE}"))));
        assert!(body.contains(&md5_modern(&format!("{PASSWORD}{NONCE}"))));
        let device = "<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\n<body>\n<DeviceInfo version=\"1.1\">\n<resolution>\n<resolutionName>3840*2160</resolutionName>\n</resolution>\n</DeviceInfo>\n</body>\n";
        let reply = encode(
            1,
            0,
            0,
            login.header.msg_num,
            200,
            CLASS_MODERN_ZERO_TEST,
            &[],
            &bc_xor(device.as_bytes(), 0),
        );
        sock.write_all(&reply).await.unwrap();

        loop {
            let packet = read_one!();
            let h = &packet.header;
            match h.msg_id {
                MSG_VERSION => {
                    let xml = "<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\n<body>\n<VersionInfo version=\"1.1\">\n<name>Gate</name>\n<type>E1 Outdoor SE PoE</type>\n<firmwareVersion>v3.1.0</firmwareVersion>\n</VersionInfo>\n</body>\n";
                    let reply = encode(
                        h.msg_id,
                        0,
                        0,
                        h.msg_num,
                        200,
                        CLASS_MODERN_ZERO_TEST,
                        &[],
                        &aes_encrypt(xml.as_bytes(), &key),
                    );
                    sock.write_all(&reply).await.unwrap();
                }
                MSG_VIDEO => {
                    let body = String::from_utf8(aes_decrypt(&packet.payload, &key)).unwrap();
                    assert!(body.contains("<streamType>subStream</streamType>"));
                    assert!(body.contains("<handle>256</handle>"));
                    assert_eq!(h.stream_type, 1);
                    let ext = xml::extension(&[("binaryData", "1".into())]);
                    let ack = encode(
                        3,
                        0,
                        1,
                        h.msg_num,
                        200,
                        CLASS_MODERN_ZERO_TEST,
                        &aes_encrypt(ext.as_bytes(), &key),
                        &[],
                    );
                    sock.write_all(&ack).await.unwrap();
                    // One I-frame, split over two packets; the first is full-AES with padding.
                    let media = bcmedia_iframe(&[0, 0, 0, 1, 0x65, 0xAA, 0xBB, 0xCC, 0xDD]);
                    let (a, b) = media.split_at(20);
                    let mut padded = a.to_vec();
                    padded.resize(32, 0x55);
                    let ext = xml::extension(&[
                        ("binaryData", "1".into()),
                        ("encryptLen", a.len().to_string()),
                    ]);
                    let p1 = encode(
                        3,
                        0,
                        1,
                        h.msg_num,
                        200,
                        CLASS_MODERN_ZERO_TEST,
                        &aes_encrypt(ext.as_bytes(), &key),
                        &aes_encrypt(&padded, &key),
                    );
                    let p2 = encode(3, 0, 1, h.msg_num, 200, CLASS_MODERN_ZERO_TEST, &[], b);
                    sock.write_all(&p1).await.unwrap();
                    sock.write_all(&p2).await.unwrap();
                }
                MSG_MOTION_REQUEST => {
                    let ack = encode(
                        h.msg_id,
                        0,
                        0,
                        h.msg_num,
                        200,
                        CLASS_MODERN_ZERO_TEST,
                        &[],
                        &[],
                    );
                    sock.write_all(&ack).await.unwrap();
                    let xml = "<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\n<body>\n<AlarmEventList version=\"1.1\">\n<AlarmEvent version=\"1.1\">\n<channelId>0</channelId>\n<status>MD</status>\n<AItype>people</AItype>\n</AlarmEvent>\n</AlarmEventList>\n</body>\n";
                    let push = encode(
                        MSG_MOTION,
                        0,
                        0,
                        999,
                        200,
                        CLASS_MODERN_ZERO_TEST,
                        &[],
                        &aes_encrypt(xml.as_bytes(), &key),
                    );
                    sock.write_all(&push).await.unwrap();
                }
                _ => {
                    let ack = encode(
                        h.msg_id,
                        0,
                        0,
                        h.msg_num,
                        400,
                        CLASS_MODERN_ZERO_TEST,
                        &[],
                        &[],
                    );
                    sock.write_all(&ack).await.unwrap();
                }
            }
        }
    }

    const CLASS_MODERN_ZERO_TEST: u16 = crate::bc::packet::CLASS_MODERN_ZERO;

    #[tokio::test]
    async fn full_session_against_mock_camera() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(mock_camera(listener));

        let conn = BcConnection::connect("127.0.0.1", port, 0, "admin", PASSWORD)
            .await
            .unwrap();
        assert_eq!(conn.login.encryption, "full-aes");
        assert_eq!(
            conn.login.device_xml_resolution.as_deref(),
            Some("3840*2160")
        );

        let version = conn.request(MSG_VERSION, None, None).await.unwrap();
        assert_eq!(
            xml::text(&version.xml, "type").as_deref(),
            Some("E1 Outdoor SE PoE")
        );

        let mut motion = conn.subscribe(MSG_MOTION);
        conn.request(MSG_MOTION_REQUEST, None, None).await.unwrap();
        let push = tokio::time::timeout(Duration::from_secs(2), motion.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(xml::text(&push.xml, "AItype").as_deref(), Some("people"));

        let mut stream = conn.start_stream(StreamKind::Sub).await.unwrap();
        let mut parser = MediaParser::default();
        let mut frames = Vec::new();
        while frames.is_empty() {
            let message = tokio::time::timeout(Duration::from_secs(2), stream.packets.recv())
                .await
                .unwrap()
                .unwrap();
            frames.extend(parser.push(message.binary.as_deref().unwrap_or_default()));
        }
        match &frames[0] {
            MediaRecord::Video { keyframe, data, .. } => {
                assert!(keyframe);
                assert_eq!(data, &[0, 0, 0, 1, 0x65, 0xAA, 0xBB, 0xCC, 0xDD]);
            }
            other => panic!("unexpected {other:?}"),
        }

        // Unsupported command: the camera's 400 surfaces as a status error.
        assert!(matches!(
            conn.request(MSG_REBOOT, None, None).await,
            Err(BcError::Status(400))
        ));
    }

    #[tokio::test]
    async fn wrong_password_is_auth_error() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = Vec::new();
            let mut tmp = [0u8; 4096];
            let mut seen = 0;
            loop {
                let n = sock.read(&mut tmp).await.unwrap();
                if n == 0 {
                    return;
                }
                buf.extend_from_slice(&tmp[..n]);
                while let Some(p) = pop_packet(&mut buf) {
                    seen += 1;
                    let reply = if seen == 1 {
                        let c = format!(
                            "<?xml version=\"1.0\" ?><body><Encryption><nonce>{NONCE}</nonce></Encryption></body>"
                        );
                        encode(
                            1,
                            0,
                            0,
                            p.header.msg_num,
                            0xdd01,
                            CLASS_MODERN_20,
                            &[],
                            &bc_xor(c.as_bytes(), 0),
                        )
                    } else {
                        encode(
                            1,
                            0,
                            0,
                            p.header.msg_num,
                            400,
                            CLASS_MODERN_ZERO_TEST,
                            &[],
                            &[],
                        )
                    };
                    sock.write_all(&reply).await.unwrap();
                }
            }
        });
        let result = BcConnection::connect("127.0.0.1", port, 0, "admin", "wrong").await;
        assert!(matches!(result, Err(BcError::Auth)));
    }
}
