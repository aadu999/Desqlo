//! Optional observer downlink. The relay remains the only application ingress.
use super::*;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{
        handshake::server::{Request, Response},
        protocol::WebSocketConfig,
    },
};

pub(super) struct Route {
    pub cipher: SendCipher,
    pub downlink: Option<mpsc::Sender<RelayWireMsg>>,
}

impl Route {
    pub fn new(cipher: SendCipher) -> Self {
        Self {
            cipher,
            downlink: None,
        }
    }
}

pub(super) async fn offer(
    sender: &SessionSender,
    profile: HostProfile,
) -> Option<serde_json::Value> {
    if profile != HostProfile::Observer {
        return None;
    }
    let url = std::env::var("DESQLO_DIRECT_URL").ok()?;
    let origin = std::env::var("DESQLO_VIEWER_ORIGIN").ok()?;
    let port = std::env::var("DESQLO_DIRECT_PORT")
        .ok()?
        .parse::<u16>()
        .ok()?;
    if port < 1024 || origin.is_empty() || url.len() > 300 {
        return None;
    }
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port))
        .await
        .ok()?;
    let mut random = [0; 32];
    getrandom::fill(&mut random).ok()?;
    let ticket = URL_SAFE_NO_PAD.encode(random);
    let offer = json!({"url":url, "ticket":ticket});
    tokio::spawn(serve(listener, sender.clone(), origin, ticket));
    Some(offer)
}

async fn accept(
    listener: TcpListener,
    origin: &str,
    ticket: &str,
) -> Result<WebSocketStream<TcpStream>> {
    let (stream, _) = listener.accept().await?;
    drop(listener);
    stream.set_nodelay(true)?;
    let config = WebSocketConfig::default()
        .max_frame_size(Some(128))
        .max_message_size(Some(128));
    let mut ws = tokio_tungstenite::accept_hdr_async_with_config(
        stream,
        |req: &Request, response: Response| {
            let mut origins = req.headers().get_all("origin").iter();
            if req.uri() == "/desqlo/downlink"
                && origins.next().is_some_and(|o| o == origin)
                && origins.next().is_none()
            {
                Ok(response)
            } else {
                Err(tokio_tungstenite::tungstenite::http::Response::builder()
                    .status(403)
                    .body(None)
                    .unwrap())
            }
        },
        Some(config),
    )
    .await?;
    anyhow::ensure!(
        matches!(ws.next().await, Some(Ok(Message::Text(t))) if t.as_str() == ticket),
        "invalid ticket"
    );
    Ok(ws)
}

async fn serve(listener: TcpListener, sender: SessionSender, origin: String, ticket: String) {
    let mut closed = sender.closed.subscribe();
    tokio::select! {
        biased;
        _ = closed.wait_for(|c| *c) => {}
        _ = forward(listener, &sender, &origin, &ticket) => {}
    }
}

pub(super) async fn fence(sender: &SessionSender) -> Option<mpsc::Receiver<RelayWireMsg>> {
    // The last relay packet is a fence in the same encryption sequence.
    // Do not release any direct bytes until the viewer has decrypted it.
    let (tx, rx) = mpsc::channel(8);
    {
        let mut route = sender.route.lock().await;
        if route.downlink.is_some() {
            return None;
        }
        let Ok(packet) = FramePacket::with_json(
            Channel::Control,
            packet_kind::DIRECT_BARRIER,
            &json!({}),
            Vec::new(),
        ) else {
            return None;
        };
        let Ok(envelope) = route.cipher.encrypt(&packet.encode_packet()) else {
            return None;
        };
        if sender
            .out
            .send(RelayWireMsg::RelayEnvelope {
                session_id: sender.session_id.to_string(),
                envelope,
            })
            .await
            .is_err()
        {
            return None;
        }
        route.downlink = Some(tx);
    }
    Some(rx)
}

async fn forward(listener: TcpListener, sender: &SessionSender, origin: &str, ticket: &str) {
    let Ok(Ok(mut ws)) =
        tokio::time::timeout(Duration::from_secs(10), accept(listener, origin, ticket)).await
    else {
        return;
    };
    let Some(mut rx) = fence(sender).await else {
        return;
    };
    if !matches!(tokio::time::timeout(Duration::from_secs(8), ws.next()).await,
                Ok(Some(Ok(Message::Text(t)))) if t == "ready")
    {
        return;
    }
    let mut heartbeat = sender.heartbeat.subscribe();
    let io = async {
        loop {
            tokio::select! {
                incoming = ws.next() => match incoming {
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                    _ => break,
                },
                Some(msg) = rx.recv() => {
                    if send_wire(&mut ws, &msg).await.is_err() {break;}
                }
            }
        }
    };
    let lease = async {
        while matches!(
            tokio::time::timeout(Duration::from_secs(15), heartbeat.changed()).await,
            Ok(Ok(()))
        ) {}
    };
    tokio::select! { _ = io => {}, _ = lease => {} }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;

    #[tokio::test]
    async fn downlink_requires_origin_path_and_session_ticket() {
        let expected = "https://fleet.example";
        for (origin, path, ticket, ok) in [
            ("https://wrong.example", "/desqlo/downlink", "one", false),
            (expected, "/other", "one", false),
            (expected, "/desqlo/downlink", "expired", false),
            (expected, "/desqlo/downlink", "one", true),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let mut req = format!("ws://{addr}{path}").into_client_request().unwrap();
            req.headers_mut().insert("origin", origin.parse().unwrap());
            let receiving = tokio::spawn(accept(listener, expected, "one"));
            if let Ok((mut ws, _)) = tokio_tungstenite::connect_async(req).await {
                ws.send(Message::Text(ticket.into())).await.unwrap();
            }
            assert_eq!(receiving.await.unwrap().is_ok(), ok);
        }
    }
}
