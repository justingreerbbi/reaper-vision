//! Find cameras on the local network.
//!
//! Three methods run together and their results are merged by IP address:
//! 1. Reolink's own UDP broadcast (send to :2000, answers on :3000),
//! 2. ONVIF WS-Discovery multicast,
//! 3. a TCP sweep of the local /24 for the Baichuan port, confirmed with a
//!    login handshake (no credentials are sent).

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket};
use tokio::sync::Semaphore;

use crate::bc::packet::{CLASS_LEGACY, encode, pop_packet};

#[derive(Clone, Debug, Default, Serialize)]
pub struct Found {
    pub ip: String,
    pub name: Option<String>,
    pub model: Option<String>,
    pub mac: Option<String>,
    pub uid: Option<String>,
    /// Baichuan answered the login handshake: a Reolink device.
    pub reolink: bool,
    pub ports: Vec<u16>,
    pub methods: Vec<String>,
}

pub async fn discover(port: u16) -> Vec<Found> {
    let (udp, onvif, sweep) = tokio::join!(reolink_broadcast(), onvif_probe(), sweep(port));
    let mut by_ip: BTreeMap<Ipv4Addr, Found> = BTreeMap::new();
    for found in udp.into_iter().chain(onvif).chain(sweep) {
        let Ok(ip) = found.ip.parse::<Ipv4Addr>() else {
            continue;
        };
        let entry = by_ip.entry(ip).or_insert_with(|| Found {
            ip: found.ip.clone(),
            ..Default::default()
        });
        entry.name = entry.name.take().or(found.name);
        entry.model = entry.model.take().or(found.model);
        entry.mac = entry.mac.take().or(found.mac);
        entry.uid = entry.uid.take().or(found.uid);
        entry.reolink |= found.reolink;
        for p in found.ports {
            if !entry.ports.contains(&p) {
                entry.ports.push(p);
            }
        }
        for m in found.methods {
            if !entry.methods.contains(&m) {
                entry.methods.push(m);
            }
        }
    }
    // Check the useful service ports on everything we found.
    let mut out: Vec<Found> = by_ip.into_values().collect();
    let checks = out.iter().map(|f| {
        let ip = f.ip.clone();
        async move {
            let mut open = Vec::new();
            for port in [80u16, 443, 554, 9000] {
                if tcp_open(&ip, port, Duration::from_millis(600)).await {
                    open.push(port);
                }
            }
            open
        }
    });
    let results = futures_util::future::join_all(checks).await;
    for (found, open) in out.iter_mut().zip(results) {
        for p in open {
            if !found.ports.contains(&p) {
                found.ports.push(p);
            }
        }
        found.ports.sort();
        if !found.reolink && found.ports.contains(&9000) {
            found.reolink = baichuan_hello(&found.ip, 9000).await;
        }
    }
    out.sort_by_key(|f| {
        (
            !f.reolink,
            f.ip.parse::<Ipv4Addr>().unwrap_or(Ipv4Addr::UNSPECIFIED),
        )
    });
    out
}

fn local_ipv4() -> Vec<(Ipv4Addr, Ipv4Addr)> {
    let Ok(ifaces) = if_addrs::get_if_addrs() else {
        return Vec::new();
    };
    ifaces
        .into_iter()
        .filter(|i| !i.is_loopback())
        .filter_map(|i| match i.addr {
            if_addrs::IfAddr::V4(v4) if v4.ip.is_private() => Some((v4.ip, v4.netmask)),
            _ => None,
        })
        .collect()
}

async fn reolink_broadcast() -> Vec<Found> {
    let mut found = Vec::new();
    let Ok(listener) = UdpSocket::bind("0.0.0.0:3000").await else {
        tracing::debug!("discovery: UDP 3000 busy, skipping Reolink broadcast");
        return found;
    };
    let Ok(sender) = UdpSocket::bind("0.0.0.0:0").await else {
        return found;
    };
    let _ = sender.set_broadcast(true);
    let ping = [0xAA, 0xAA, 0x00, 0x00];
    let mut targets = vec![Ipv4Addr::BROADCAST];
    for (ip, mask) in local_ipv4() {
        targets.push(Ipv4Addr::from(u32::from(ip) | !u32::from(mask)));
    }
    for target in targets {
        let _ = sender
            .send_to(&ping, SocketAddr::from((target, 2000)))
            .await;
    }
    let mut buf = [0u8; 1024];
    let deadline = tokio::time::Instant::now() + Duration::from_millis(2500);
    while let Ok(Ok((n, from))) =
        tokio::time::timeout_at(deadline, listener.recv_from(&mut buf)).await
    {
        if n != 388 || buf[104..108] != ping {
            continue;
        }
        let text = |range: std::ops::Range<usize>| {
            let raw = &buf[range];
            let end = raw.iter().position(|b| *b == 0).unwrap_or(raw.len());
            let s = String::from_utf8_lossy(&raw[..end]).trim().to_string();
            (!s.is_empty()).then_some(s)
        };
        let ip = text(108..128).unwrap_or_else(|| from.ip().to_string());
        found.push(Found {
            ip,
            name: text(132..164),
            model: text(58..76),
            mac: text(164..182),
            uid: text(228..260),
            reolink: true,
            methods: vec!["reolink-broadcast".into()],
            ..Default::default()
        });
    }
    found
}

async fn onvif_probe() -> Vec<Found> {
    let mut found = Vec::new();
    let Ok(socket) = UdpSocket::bind("0.0.0.0:0").await else {
        return found;
    };
    let id: u128 = rand::random();
    let probe = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><e:Envelope xmlns:e="http://www.w3.org/2003/05/soap-envelope" xmlns:w="http://schemas.xmlsoap.org/ws/2004/08/addressing" xmlns:d="http://schemas.xmlsoap.org/ws/2005/04/discovery" xmlns:dn="http://www.onvif.org/ver10/network/wsdl"><e:Header><w:MessageID>uuid:{:032x}</w:MessageID><w:To e:mustUnderstand="true">urn:schemas-xmlsoap-org:ws:2005:04:discovery</w:To><w:Action e:mustUnderstand="true">http://schemas.xmlsoap.org/ws/2005/04/discovery/Probe</w:Action></e:Header><e:Body><d:Probe><d:Types>dn:NetworkVideoTransmitter</d:Types></d:Probe></e:Body></e:Envelope>"#,
        id
    );
    let _ = socket
        .send_to(probe.as_bytes(), "239.255.255.250:3702")
        .await;
    let mut buf = vec![0u8; 16_384];
    let deadline = tokio::time::Instant::now() + Duration::from_millis(2500);
    while let Ok(Ok((n, from))) =
        tokio::time::timeout_at(deadline, socket.recv_from(&mut buf)).await
    {
        let text = String::from_utf8_lossy(&buf[..n]);
        let scope = |key: &str| {
            text.split_whitespace()
                .find_map(|token| token.split(&format!("onvif://www.onvif.org/{key}/")).nth(1))
                .map(|v| v.split('<').next().unwrap_or(v).replace("%20", " "))
        };
        let IpAddr::V4(ip) = from.ip() else { continue };
        found.push(Found {
            ip: ip.to_string(),
            name: scope("name"),
            model: scope("hardware"),
            methods: vec!["onvif".into()],
            ..Default::default()
        });
    }
    found
}

async fn sweep(port: u16) -> Vec<Found> {
    let mut hosts = Vec::new();
    for (ip, _) in local_ipv4() {
        let base = u32::from(ip) & 0xFFFF_FF00;
        for host in 1..255u32 {
            let candidate = Ipv4Addr::from(base | host);
            if candidate != ip && !hosts.contains(&candidate) {
                hosts.push(candidate);
            }
        }
    }
    let permits = Arc::new(Semaphore::new(96));
    let tasks = hosts.into_iter().map(|ip| {
        let permits = Arc::clone(&permits);
        async move {
            let _permit = permits.acquire().await.ok()?;
            let ip = ip.to_string();
            if !tcp_open(&ip, port, Duration::from_millis(700)).await {
                return None;
            }
            let reolink = baichuan_hello(&ip, port).await;
            Some(Found {
                ip,
                reolink,
                ports: vec![port],
                methods: vec!["port-scan".into()],
                ..Default::default()
            })
        }
    });
    futures_util::future::join_all(tasks)
        .await
        .into_iter()
        .flatten()
        .collect()
}

async fn tcp_open(ip: &str, port: u16, wait: Duration) -> bool {
    matches!(
        tokio::time::timeout(wait, TcpStream::connect((ip, port))).await,
        Ok(Ok(_))
    )
}

/// Send the first half of a Baichuan login and see whether a nonce comes back.
pub async fn baichuan_hello(ip: &str, port: u16) -> bool {
    let attempt = async {
        let mut stream = TcpStream::connect((ip, port)).await.ok()?;
        let hello = encode(1, 0, 0, 0, 0xdc12, CLASS_LEGACY, &[], &[]);
        stream.write_all(&hello).await.ok()?;
        let mut buf = Vec::new();
        let mut tmp = [0u8; 4096];
        loop {
            let n = stream.read(&mut tmp).await.ok()?;
            if n == 0 {
                return None;
            }
            buf.extend_from_slice(&tmp[..n]);
            if let Some(packet) = pop_packet(&mut buf) {
                return Some(packet.header.msg_id == 1 && packet.header.response_code >> 8 == 0xdd);
            }
        }
    };
    matches!(
        tokio::time::timeout(Duration::from_secs(3), attempt).await,
        Ok(Some(true))
    )
}
