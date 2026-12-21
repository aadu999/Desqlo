//! A single encrypted ICE exchange per session. Keep the relay active until
//! the data channel opens. After the fence, fallback needs a fresh session.
use super::*;
use tokio::sync::oneshot;

pub(super) struct Negotiation {
    host: Option<String>,
    answer: Option<oneshot::Sender<String>>,
}
impl Negotiation {
    pub fn new() -> Self {
        let host = std::env::var("DESQLO_ICE_SERVER")
            .ok()
            .filter(|h| !h.is_empty() && std::env::var_os("DESQLO_DIRECT_URL").is_none());
        Self { host, answer: None }
    }
    pub fn enabled(&self) -> bool {
        self.host.is_some()
    }
    pub fn signal(&mut self, sender: &SessionSender, packet: &FramePacket) {
        if !packet.payload.is_empty() {
            return;
        }
        match packet.kind {
            packet_kind::UDP_REQUEST if packet.meta_json.len() <= 64 => {
                let Some(host) = self.host.take() else { return };
                let (tx, rx) = oneshot::channel();
                self.answer = Some(tx);
                let sender = sender.clone();
                tokio::spawn(async move {
                    let mut closed = sender.closed.subscribe();
                    tokio::select! {
                        biased;
                        _=closed.wait_for(|c|*c)=>{},
                        _=connect(&sender,host,rx)=>{}
                    }
                });
            }
            packet_kind::UDP_ANSWER if packet.meta_json.len() <= 36 * 1024 => {
                if let Some(tx) = self.answer.take()
                    && let Ok(meta) = packet.parse_meta::<serde_json::Value>()
                    && let Some(sdp) = meta["sdp"].as_str()
                {
                    let _ = tx.send(sdp.to_owned());
                }
            }
            _ => {}
        }
    }
}
async fn connect(
    sender: &SessionSender,
    host: String,
    answer: oneshot::Receiver<String>,
) -> anyhow::Result<()> {
    use tokio::time::timeout;
    let server = timeout(
        Duration::from_secs(3),
        tokio::net::lookup_host((host.as_str(), 3478)),
    )
    .await??
    .find(|a| a.is_ipv4())
    .ok_or_else(|| anyhow::anyhow!("no IPv4 address"))?;
    let probe = tokio::net::UdpSocket::bind("0.0.0.0:0").await?;
    probe.connect(server).await?;
    let std::net::IpAddr::V4(local) = probe.local_addr()?.ip() else {
        return Ok(());
    };
    drop(probe);
    let (offer, offer_rx) = oneshot::channel::<String>();
    let (opened, opened_rx) = oneshot::channel();
    let (ready, ready_rx) = oneshot::channel();
    let (data, rx) = mpsc::channel(8);
    let stream = async {
        let mut frames = timeout(Duration::from_secs(15), async {
            let sdp = offer_rx.await?;
            anyhow::ensure!(
                sender
                    .send_json(Channel::Control, packet_kind::UDP_OFFER, json!({"sdp":sdp}))
                    .await,
                "session closed"
            );
            opened_rx.await?;
            direct::fence(sender)
                .await
                .ok_or_else(|| anyhow::anyhow!("route closed"))
        })
        .await??;
        timeout(Duration::from_secs(8), ready_rx).await??;
        let mut heartbeat = sender.heartbeat.subscribe();
        let lease = async {
            while matches!(
                timeout(Duration::from_secs(15), heartbeat.changed()).await,
                Ok(Ok(()))
            ) {}
        };
        let forward = async {
            while let Some(RelayWireMsg::RelayEnvelope {
                session_id,
                envelope,
            }) = frames.recv().await
            {
                let bytes = encode_binary_envelope(&session_id, &envelope)?;
                let mut parts = bytes.chunks(12288);
                while let Some(part) = parts.next() {
                    let mut chunk = Vec::with_capacity(part.len() + 1);
                    chunk.push(u8::from(parts.len() == 0));
                    chunk.extend_from_slice(part);
                    data.send(chunk).await?;
                }
            }
            Ok(())
        };
        tokio::select! {_=lease=>Ok(()),r=forward=>r}
    };
    tokio::select! {r=rtc::run(local,Some(server),offer,answer,opened,ready,rx)=>r,r=stream=>r}
}
