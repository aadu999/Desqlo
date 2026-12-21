//! Discover the public IPv4 mapping of the actual ICE socket. Only the minimal
//! fixed-size XOR-MAPPED-ADDRESS response from the Desqlo relay is accepted.
use std::net::{Ipv4Addr, SocketAddr};
use tokio::{
    net::UdpSocket,
    time::{Duration, timeout},
};

const COOKIE: u32 = 0x2112_a442;

fn parse(packet: &[u8], request: &[u8; 20]) -> Option<SocketAddr> {
    if packet.len() != 32
        || packet[..4] != [1, 1, 0, 12]
        || packet[4..20] != request[4..]
        || packet[20..26] != [0, 0x20, 0, 8, 0, 1]
    {
        return None;
    }
    let port = u16::from_be_bytes([packet[26], packet[27]]) ^ (COOKIE >> 16) as u16;
    let ip = Ipv4Addr::from(u32::from_be_bytes(packet[28..32].try_into().ok()?) ^ COOKIE);
    if port == 0 || ip.is_unspecified() || ip.is_multicast() || ip.is_broadcast() {
        return None;
    }
    Some(SocketAddr::new(ip.into(), port))
}

pub(super) async fn discover(socket: &UdpSocket, server: SocketAddr) -> Option<SocketAddr> {
    if !server.is_ipv4() || server.port() == 0 {
        return None;
    }
    let mut request = [0; 20];
    request[1] = 1;
    request[4..8].copy_from_slice(&COOKIE.to_be_bytes());
    getrandom::fill(&mut request[8..]).ok()?;
    let mut buf = [0; 33];
    for _ in 0..2 {
        let result = timeout(Duration::from_millis(500), async {
            socket.send_to(&request, server).await.ok()?;
            loop {
                let (n, from) = socket.recv_from(&mut buf).await.ok()?;
                if from == server
                    && let Some(addr) = parse(&buf[..n], &request)
                {
                    return Some(addr);
                }
            }
        })
        .await;
        if let Ok(answer) = result {
            return answer;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn ignore_wrong_source_and_transaction() {
        let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let relay = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let other = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let addr = relay.local_addr().unwrap();
        let fixture = async {
            let mut response = [0; 32];
            let (n, source) = relay.recv_from(&mut response).await.unwrap();
            assert_eq!(source, udp.local_addr().unwrap());
            assert_eq!(n, 20);
            assert_eq!(response[..8], [0, 1, 0, 0, 0x21, 0x12, 0xa4, 0x42]);
            response[..4].copy_from_slice(&[1, 1, 0, 12]);
            response[20..]
                .copy_from_slice(&[0, 0x20, 0, 8, 0, 1, 0xa1, 0x47, 0xe1, 0x12, 0xa6, 0x44]);
            other.send_to(&response, source).await.unwrap();
            response[8] ^= 1;
            relay.send_to(&response, source).await.unwrap();
            response[8] ^= 1;
            response[31] = 0x43;
            relay.send_to(&response, source).await.unwrap();
        };
        let (actual, ()) = tokio::join!(discover(&udp, addr), fixture);
        assert_eq!(actual, Some("192.0.2.1:32853".parse().unwrap()));
    }
}
