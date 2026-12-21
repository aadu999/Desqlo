//! Per-session WebRTC downlink. The relay still owns authorization, encrypted
//! signaling and application ingress. Never let SDP select a LAN destination.
use anyhow::{Context, Result, bail, ensure};
use std::net::{Ipv4Addr, SocketAddr};
use std::time::Instant;
use str0m::{
    Candidate, Event, IceConnectionState, Input, Output, Rtc,
    change::SdpAnswer,
    net::{Protocol, Receive},
};
use tokio::net::UdpSocket;
use tokio::sync::{mpsc, oneshot};

fn public(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !ip.is_private()
        && !ip.is_documentation()
        && !ip.is_link_local()
        && !matches!(a, 0 | 127 | 224..=255)
        && !matches!(
            (a, b, c),
            (100, 64..=127, _) | (192, 0, 0) | (192, 88, 99) | (198, 18..=19, _)
        )
}

fn allowed(addr: SocketAddr, fixture: bool) -> bool {
    let SocketAddr::V4(v4) = addr else {
        return false;
    };
    v4.port() >= 1024
        && if fixture {
            *v4.ip() == Ipv4Addr::LOCALHOST
        } else {
            public(*v4.ip())
        }
}

fn filter_sdp(input: &str, fixture: bool) -> Result<String> {
    ensure!(input.len() <= 32768 && input.is_ascii(), "invalid SDP");
    let mut media = 0;
    let mut count = 0;
    let mut sdp = String::new();
    for (i, line) in input.lines().enumerate() {
        ensure!(
            i < 128 && line.len() <= 2048 && !line.bytes().any(|b| b.is_ascii_control()),
            "invalid SDP line"
        );
        if line.starts_with("c=") {
            sdp.push_str("c=IN IP4 0.0.0.0\r\n");
            continue;
        }
        if line.starts_with("m=") {
            ensure!(
                line.starts_with("m=application ") && media == 0,
                "unexpected media"
            );
            media += 1;
        }
        if let Some(raw) = line.strip_prefix("a=candidate:") {
            let fields: Vec<_> = raw.split_ascii_whitespace().collect();
            if fields.len() < 8
                || fields[1] != "1"
                || !fields[2].eq_ignore_ascii_case("udp")
                || fields[6] != "typ"
                || !matches!(fields[7], "host" | "srflx")
            {
                continue;
            }
            let (Ok(ip), Ok(port)) = (fields[4].parse::<Ipv4Addr>(), fields[5].parse::<u16>())
            else {
                continue;
            };
            if !allowed(SocketAddr::new(ip.into(), port), fixture) {
                continue;
            }
            count += 1;
            ensure!(count <= 8, "too many candidates");
        }
        sdp.push_str(line);
        sdp.push_str("\r\n");
    }
    ensure!(media == 1, "missing data channel");
    // mDNS-only answers can still establish a peer-reflexive pair via ICE.
    Ok(sdp)
}

pub(super) async fn run(
    local: Ipv4Addr,
    stun: Option<SocketAddr>,
    offer: oneshot::Sender<String>,
    answer: oneshot::Receiver<String>,
    opened: oneshot::Sender<()>,
    ready: oneshot::Sender<()>,
    mut data: mpsc::Receiver<Vec<u8>>,
) -> Result<()> {
    ensure!(!local.is_unspecified(), "missing interface");
    let fixture = local == Ipv4Addr::LOCALHOST;
    let socket = UdpSocket::bind((local, 0)).await?;
    let addr = socket.local_addr()?;
    let mut rtc = Rtc::builder()
        .set_sctp_max_buffered_amount(512 * 1024)
        .set_sctp_max_message_size(16384)
        .build(Instant::now());
    rtc.add_local_candidate(Candidate::host(addr, "udp")?)
        .context("invalid interface")?;
    if let Some(server) = stun
        && let Some(mapped) = super::stun::discover(&socket, server).await
        && allowed(mapped, fixture)
        && mapped != addr
    {
        rtc.add_local_candidate(Candidate::server_reflexive(mapped, addr, "udp")?);
    }
    let mut changes = rtc.sdp_api();
    let id = changes.add_channel("desqlo".into());
    let (sdp, pending) = changes.apply().context("missing SDP offer")?;
    ensure!(
        offer
            .send(filter_sdp(&sdp.to_sdp_string(), fixture)?)
            .is_ok(),
        "offer cancelled"
    );
    let sdp = filter_sdp(&answer.await?, fixture)?;
    let answer = SdpAnswer::from_sdp_string(&sdp).map_err(|_| anyhow::anyhow!("invalid answer"))?;
    rtc.sdp_api().accept_answer(pending, answer)?;
    let mut opened = Some(opened);
    let mut ready = Some(ready);
    let mut buf = vec![0u8; 65536];
    while rtc.is_alive() {
        let deadline = match rtc.poll_output()? {
            Output::Timeout(at) => at,
            Output::Transmit(tx) => {
                // Recheck every transmission, including peer-reflexive checks.
                if allowed(tx.destination, fixture) {
                    socket.send_to(&tx.contents, tx.destination).await?;
                }
                continue;
            }
            Output::Event(event) => {
                match event {
                    Event::ChannelOpen(cid, label) => {
                        ensure!(cid == id && label == "desqlo", "wrong channel");
                        ensure!(
                            opened.take().context("duplicate open")?.send(()).is_ok(),
                            "open cancelled"
                        );
                    }
                    Event::ChannelData(msg) => {
                        ensure!(
                            msg.id == id && opened.is_none() && !msg.binary && msg.data == b"ready",
                            "unexpected channel message"
                        );
                        ensure!(
                            ready.take().context("duplicate ready")?.send(()).is_ok(),
                            "cancelled"
                        );
                    }
                    Event::ChannelClose(_)
                    | Event::IceConnectionStateChange(IceConnectionState::Disconnected) => {
                        bail!("peer disconnected")
                    }
                    _ => {}
                }
                continue;
            }
        };
        // Drain SCTP before accepting another application chunk. The bounded
        // upstream channel provides backpressure while waiting for acks.
        let writable = ready.is_none()
            && rtc
                .channel(id)
                .is_some_and(|mut ch| ch.buffered_amount() < 256 * 1024);
        tokio::select! {
            _ = tokio::time::sleep_until(deadline.into()) => rtc.handle_input(Input::Timeout(Instant::now()))?,
            packet = socket.recv_from(&mut buf) => {
                let (n,source)=packet?;
                if !allowed(source,fixture) {continue}
                let Ok(contents)=buf[..n].try_into() else {continue};
                let packet=Input::Receive(Instant::now(),Receive{proto:Protocol::Udp,source,destination:addr,contents});
                if rtc.accepts(&packet) { rtc.handle_input(packet)?; }
            }
            chunk = data.recv(), if writable => {
                let Some(chunk)=chunk else {return Ok(())};
                ensure!(!chunk.is_empty() && chunk.len()<=16384,"invalid peer chunk");
                ensure!(rtc.channel(id).context("channel closed")?.write(true,&chunk)?,"peer buffer full");
            }
        }
    }
    bail!("peer terminated")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ice_address_scope() {
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "192.168.1.8",
            "169.254.169.254",
            "100.64.0.1",
            "172.16.1.1",
            "192.0.2.20",
            "198.19.2.3",
            "224.1.1.1",
            "255.255.255.255",
        ] {
            assert!(!public(ip.parse().unwrap()));
        }
        assert!(allowed("127.0.0.1:30000".parse().unwrap(), true));
        assert!(!allowed("8.8.8.8:30000".parse().unwrap(), true));
        assert!(!allowed("8.8.8.8:53".parse().unwrap(), false));
    }

    #[test]
    fn only_public_udp_candidates_survive() {
        let input = "m=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\na=candidate:1 1 UDP 1 8.8.8.8 54321 typ srflx\r\na=candidate:2 1 UDP 1 10.1.1.2 54321 typ host\r\na=candidate:3 1 UDP 1 peer.local 54321 typ host\r\n";
        let filtered = filter_sdp(input, false).unwrap();
        assert_eq!(filtered.matches("candidate:").count(), 1);
        assert!(filtered.contains("8.8.8.8"));
        assert!(filter_sdp(&input.repeat(2), false).is_err());
    }
}
