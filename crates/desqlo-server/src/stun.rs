//! RFC 8489 IPv4 Binding only. No TURN, alternate destination or ICE credentials.
//! A request gets at most one fixed 32-byte response, always to its source.
use std::{
    collections::HashMap,
    io,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    time::{Duration, Instant},
};
use tokio::net::UdpSocket;

const COOKIE: u32 = 0x2112_a442;
const MAX_REQUEST: usize = 512;
const GLOBAL: usize = 256;
const PER_IP: usize = 24;

#[derive(Default)]
struct Budget {
    start: Option<Instant>,
    total: usize,
    counts: HashMap<Ipv4Addr, usize>,
}

impl Budget {
    fn allow(&mut self, ip: Ipv4Addr, now: Instant) -> bool {
        if self
            .start
            .is_none_or(|t| now.duration_since(t) >= Duration::from_secs(1))
        {
            self.counts.clear();
            self.total = 0;
            self.start = Some(now);
        }
        if self.total >= GLOBAL {
            return false;
        }
        let n = self.counts.entry(ip).or_default();
        if *n >= PER_IP {
            return false;
        }
        *n += 1;
        self.total += 1;
        true
    }
}

// Optional STUN FINGERPRINT (CRC-32, not authentication).
fn fingerprint(input: &[u8]) -> [u8; 4] {
    let mut crc = u32::MAX;
    for &byte in input {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ if crc & 1 == 1 { 0xedb8_8320 } else { 0 };
        }
    }
    (!crc ^ 0x5354_554e).to_be_bytes()
}

fn reply(packet: &[u8], peer: SocketAddrV4) -> Option<[u8; 32]> {
    if !(20..=MAX_REQUEST).contains(&packet.len())
        || packet[..2] != [0, 1]
        || packet[4..8] != COOKIE.to_be_bytes()
        || usize::from(u16::from_be_bytes([packet[2], packet[3]])) != packet.len() - 20
        || peer.port() == 0
        || peer.ip().is_unspecified()
        || peer.ip().is_multicast()
        || peer.ip().is_broadcast()
    {
        return None;
    }
    let mut attrs = &packet[20..];
    while !attrs.is_empty() {
        let [a, b, c, d, ..] = *attrs else {
            return None;
        };
        let kind = u16::from_be_bytes([a, b]);
        let len = usize::from(u16::from_be_bytes([c, d]));
        // Only discovery requests. Never answer peer connectivity checks.
        if kind < 0x8000 && kind != 0x0026 {
            return None;
        }
        if kind == 0x8028
            && (len != 4
                || attrs.len() != 8
                || attrs[4..] != fingerprint(&packet[..packet.len() - 8]))
        {
            return None;
        }
        attrs = attrs.get(4 + len.next_multiple_of(4)..)?;
    }
    let mut response = [0; 32];
    response[..4].copy_from_slice(&[1, 1, 0, 12]);
    response[4..20].copy_from_slice(&packet[4..20]);
    response[20..26].copy_from_slice(&[0, 0x20, 0, 8, 0, 1]);
    response[26..28].copy_from_slice(&(peer.port() ^ (COOKIE >> 16) as u16).to_be_bytes());
    response[28..].copy_from_slice(&(u32::from(*peer.ip()) ^ COOKIE).to_be_bytes());
    Some(response)
}

pub async fn run(addr: SocketAddr) -> io::Result<()> {
    if !addr.is_ipv4() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let socket = UdpSocket::bind(addr).await?;
    let mut buf = [0; MAX_REQUEST + 1];
    let mut budget = Budget::default();
    loop {
        let (n, from) = socket.recv_from(&mut buf).await?;
        let SocketAddr::V4(peer) = from else { continue };
        if let Some(response) = reply(&buf[..n], peer)
            && budget.allow(*peer.ip(), Instant::now())
        {
            // Never queue a datagram backlog on a congested relay.
            let _ = socket.send_to(&response, peer).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn binding_vector_and_limits() {
        let peer = "192.0.2.1:32853".parse().unwrap();
        let mut req = [
            0, 1, 0, 0, 0x21, 0x12, 0xa4, 0x42, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12,
        ];
        let answer = reply(&req, peer).unwrap();
        assert_eq!(&answer[4..20], &req[4..]);
        assert_eq!(&answer[26..], &[0xa1, 0x47, 0xe1, 0x12, 0xa6, 0x43]);
        for n in 0..20 {
            assert!(reply(&req[..n], peer).is_none());
        }
        req[3] = 8;
        assert!(reply(&req, peer).is_none());
        let mut full = req.to_vec();
        full.extend([0x80, 0x28, 0, 4]);
        full.extend(fingerprint(&req));
        assert_eq!(reply(&full, peer), Some(answer));
        full[27] ^= 1;
        assert!(reply(&full, peer).is_none());
        full[20] = 0;
        assert!(reply(&full, peer).is_none());
        req[3] = 0;
        req[1] = 3;
        assert!(reply(&req, peer).is_none());
    }

    #[test]
    fn bounded_sources_and_expiry() {
        let mut budget = Budget::default();
        let t = Instant::now();
        for _ in 0..PER_IP {
            assert!(budget.allow(Ipv4Addr::LOCALHOST, t));
        }
        assert!(!budget.allow(Ipv4Addr::LOCALHOST, t));
        for i in 0..GLOBAL as u32 {
            budget.allow(Ipv4Addr::from(i), t);
        }
        assert_eq!(budget.total, GLOBAL);
        assert!(!budget.allow(Ipv4Addr::from(999), t));
        assert!(budget.counts.len() <= GLOBAL);
        assert!(budget.allow(Ipv4Addr::LOCALHOST, t + Duration::from_secs(1)));
    }
}
