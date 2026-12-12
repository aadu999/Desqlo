//! In-process end-to-end test: real `desqlo-server` router + real `desqlo-agent` runtime +
//! a Rust "viewer" speaking the browser side of the wire protocol (see `docs/protocol.md`).

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use desqlo_agent::{AgentConfig, AgentRuntime, enroll_agent};
use desqlo_proto::{
    BINARY_ENVELOPE_MAGIC, Channel, EncryptedEnvelope, EphemeralSecret, FramePacket,
    MAX_FILE_CHUNK_BYTES, RecvCipher, RelayWireMsg, SendCipher, SessionCipher, SigningKey,
    VerifyingKey, X25519PublicKey, decode_binary_envelope, ed25519_fingerprint,
    encode_binary_envelope, packet_kind, verify_handshake,
};
use desqlo_server::{AppState, Database, ServerConfig, build_app_router, cli};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

const WAIT: Duration = Duration::from_secs(15);
const QUIET: Duration = Duration::from_millis(1500);
const ADMIN_USER: &str = "admin";
const ADMIN_PASSWORD: &str = "e2e-relay-password";
const SHELL_MARKER: &str = "DESQLO_42_E2EE";
const SHELL_COMMAND: &[u8] = b"echo DESQLO_$((40+2))_E2EE\n";

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

fn init_tracing() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .with_test_writer()
        .try_init();
}

// ---------------------------------------------------------------------------------------------
// Server + HTTP helpers
// ---------------------------------------------------------------------------------------------

struct TestServer {
    addr: SocketAddr,
    handle: JoinHandle<()>,
    db: Database,
}

async fn start_server(dir: &Path) -> TestServer {
    let db_path = dir.join("desqlo.db");
    let db = Database::open(&db_path).await.expect("open db");
    cli::init_admin(&db, ADMIN_USER, ADMIN_PASSWORD)
        .await
        .expect("init admin");
    let config = ServerConfig {
        listen_addr: "127.0.0.1:0".parse().unwrap(),
        db_path,
        rp_id: "localhost".to_string(),
        rp_origin: "http://localhost:8090".to_string(),
        require_stepup: false,
    };
    let state = AppState::new(db.clone(), config).expect("app state");
    let app = build_app_router(state);
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        axum::serve(listener, app).await.expect("axum serve");
    });
    TestServer { addr, handle, db }
}

fn http_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into()
}

/// `POST /api/auth/login/password` → `desqlo_session=...` cookie pair.
async fn login_cookie(addr: SocketAddr) -> String {
    tokio::task::spawn_blocking(move || {
        let mut res = http_agent()
            .post(format!("http://{addr}/api/auth/login/password"))
            .send_json(json!({ "username": ADMIN_USER, "password": ADMIN_PASSWORD }))
            .expect("login request");
        assert_eq!(res.status().as_u16(), 200, "login failed");
        let cookie = res
            .headers()
            .get_all("set-cookie")
            .iter()
            .filter_map(|v| v.to_str().ok())
            .map(|v| v.split(';').next().unwrap_or("").trim().to_string())
            .find(|v| v.starts_with(&format!("{}=", desqlo_server::SESSION_COOKIE_NAME)))
            .expect("session cookie");
        let _ = res.body_mut().read_to_string();
        cookie
    })
    .await
    .unwrap()
}

/// `GET /api/devices` with the admin session cookie.
async fn list_devices(addr: SocketAddr, cookie: &str) -> Vec<Value> {
    let cookie = cookie.to_string();
    tokio::task::spawn_blocking(move || {
        let mut res = http_agent()
            .get(format!("http://{addr}/api/devices"))
            .header("Cookie", &cookie)
            .call()
            .expect("devices request");
        assert_eq!(res.status().as_u16(), 200, "GET /api/devices failed");
        res.body_mut()
            .read_json::<Vec<Value>>()
            .expect("devices json")
    })
    .await
    .unwrap()
}

/// Polls until the device is online with the expected capabilities; returns its record.
async fn wait_device_online(addr: SocketAddr, cookie: &str, device_id: &str) -> Value {
    tokio::time::timeout(WAIT, async {
        loop {
            let devices = list_devices(addr, cookie).await;
            if let Some(dev) = devices.into_iter().find(|d| d["id"] == device_id)
                && dev["online"] == json!(true)
            {
                return dev;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("agent never came online")
}

// ---------------------------------------------------------------------------------------------
// Viewer helpers (browser side of the protocol)
// ---------------------------------------------------------------------------------------------

async fn connect_viewer(addr: SocketAddr, device_id: &str, cookie: &str) -> Ws {
    let mut req = format!("ws://{addr}/ws/viewer/{device_id}")
        .into_client_request()
        .unwrap();
    req.headers_mut()
        .insert("Cookie", cookie.parse().expect("cookie header"));
    let (ws, _) = tokio::time::timeout(WAIT, connect_async(req))
        .await
        .expect("viewer connect timed out")
        .expect("viewer connect");
    ws
}

/// Next relay message, `Ok(None)` when the socket closed, `Err(())` on timeout.
async fn recv_wire_within(ws: &mut Ws, dur: Duration) -> Result<Option<RelayWireMsg>, ()> {
    let deadline = tokio::time::Instant::now() + dur;
    loop {
        let item = match tokio::time::timeout_at(deadline, ws.next()).await {
            Ok(item) => item,
            Err(_) => return Err(()),
        };
        let msg = match item {
            None | Some(Err(_)) => return Ok(None),
            Some(Ok(msg)) => msg,
        };
        return Ok(Some(match msg {
            Message::Text(txt) => serde_json::from_str(&txt).expect("relay JSON"),
            Message::Binary(bin) if bin.first() == Some(&BINARY_ENVELOPE_MAGIC) => {
                let (session_id, envelope) = decode_binary_envelope(&bin).expect("binary envelope");
                RelayWireMsg::RelayEnvelope {
                    session_id,
                    envelope,
                }
            }
            Message::Binary(bin) => serde_json::from_slice(&bin).expect("relay JSON (binary)"),
            Message::Close(_) => return Ok(None),
            Message::Ping(_) | Message::Pong(_) | Message::Frame(_) => continue,
        }));
    }
}

async fn recv_wire(ws: &mut Ws) -> RelayWireMsg {
    match recv_wire_within(ws, WAIT).await {
        Ok(Some(msg)) => msg,
        Ok(None) => panic!("viewer socket closed unexpectedly"),
        Err(()) => panic!("timed out waiting for relay message"),
    }
}

async fn send_wire(ws: &mut Ws, msg: &RelayWireMsg) {
    let frame = match msg {
        RelayWireMsg::RelayEnvelope {
            session_id,
            envelope,
        } => Message::Binary(encode_binary_envelope(session_id, envelope).unwrap().into()),
        other => Message::Text(serde_json::to_string(other).unwrap().into()),
    };
    ws.send(frame).await.expect("viewer send");
}

struct E2eeSession {
    session_id: String,
    send: SendCipher,
    recv: RecvCipher,
}

struct HandshakeRecord {
    session_id: String,
    viewer_eph_pk: [u8; 32],
    agent_eph_pk: [u8; 32],
    session_nonce: [u8; 16],
    signature: Vec<u8>,
}

fn random_bytes<const N: usize>() -> [u8; N] {
    let mut out = [0u8; N];
    getrandom::fill(&mut out).expect("entropy");
    out
}

fn new_session_id(tag: &str) -> String {
    format!("{tag}-{}", uuid::Uuid::new_v4())
}

/// Sends `OpenSession`, verifies the signed `HandshakeAck` against the pinned key and derives
/// the directional AES-GCM ciphers.
async fn handshake(
    ws: &mut Ws,
    session_id: &str,
    pinned: &VerifyingKey,
) -> (E2eeSession, HandshakeRecord) {
    let viewer_sk = EphemeralSecret::random();
    let viewer_eph_pk = X25519PublicKey::from(&viewer_sk).to_bytes();
    let session_nonce: [u8; 16] = random_bytes();
    send_wire(
        ws,
        &RelayWireMsg::OpenSession {
            session_id: session_id.to_string(),
            viewer_eph_pk,
            session_nonce,
        },
    )
    .await;

    let (agent_eph_pk, signature) = loop {
        match recv_wire(ws).await {
            RelayWireMsg::HandshakeAck {
                session_id: sid,
                agent_eph_pk,
                signature,
            } => {
                assert_eq!(sid, session_id, "HandshakeAck for wrong session");
                break (agent_eph_pk, signature);
            }
            RelayWireMsg::Pong => continue,
            other => panic!("expected HandshakeAck, got {other:?}"),
        }
    };
    assert_eq!(signature.len(), 64);
    verify_handshake(
        pinned,
        session_id,
        &viewer_eph_pk,
        &agent_eph_pk,
        &session_nonce,
        &signature,
    )
    .expect("HandshakeAck signature must verify against the pinned device key");

    let cipher = SessionCipher::new_initiator(viewer_sk, &agent_eph_pk, &session_nonce)
        .expect("derive session keys");
    let (send, recv) = cipher.split();
    (
        E2eeSession {
            session_id: session_id.to_string(),
            send,
            recv,
        },
        HandshakeRecord {
            session_id: session_id.to_string(),
            viewer_eph_pk,
            agent_eph_pk,
            session_nonce,
            signature,
        },
    )
}

async fn send_packet(ws: &mut Ws, sess: &mut E2eeSession, packet: &FramePacket) {
    let envelope = sess.send.encrypt(&packet.encode_packet()).expect("encrypt");
    send_wire(
        ws,
        &RelayWireMsg::RelayEnvelope {
            session_id: sess.session_id.clone(),
            envelope,
        },
    )
    .await;
}

async fn send_json(
    ws: &mut Ws,
    sess: &mut E2eeSession,
    channel: Channel,
    kind: u8,
    meta: Value,
    payload: Vec<u8>,
) {
    let packet = FramePacket::with_json(channel, kind, &meta, payload).unwrap();
    send_packet(ws, sess, &packet).await;
}

/// Next decrypted application packet for `sess` (panics on anything unexpected).
async fn recv_packet(ws: &mut Ws, sess: &mut E2eeSession) -> FramePacket {
    loop {
        match recv_wire(ws).await {
            RelayWireMsg::RelayEnvelope {
                session_id,
                envelope,
            } => {
                assert_eq!(session_id, sess.session_id, "envelope for foreign session");
                let plain = sess
                    .recv
                    .decrypt(&envelope)
                    .expect("agent envelope must decrypt");
                return FramePacket::decode_packet(&plain).expect("valid packet");
            }
            RelayWireMsg::Pong => continue,
            other => panic!("expected RelayEnvelope, got {other:?}"),
        }
    }
}

/// Receives packets until `pred` matches, skipping unrelated ones (e.g. shell prompt output).
async fn recv_packet_where(
    ws: &mut Ws,
    sess: &mut E2eeSession,
    what: &str,
    mut pred: impl FnMut(&FramePacket) -> bool,
) -> FramePacket {
    tokio::time::timeout(WAIT, async {
        loop {
            let packet = recv_packet(ws, sess).await;
            if pred(&packet) {
                return packet;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {what}"))
}

fn meta(packet: &FramePacket) -> Value {
    serde_json::from_slice(&packet.meta_json).expect("meta JSON")
}

fn is_files_reply(packet: &FramePacket, req_id: u64) -> bool {
    packet.channel == Channel::Files
        && (packet.kind == packet_kind::FILE_RESPONSE || packet.kind == packet_kind::FILE_ERROR)
        && meta(packet)["req_id"] == json!(req_id)
}

async fn expect_session_info(ws: &mut Ws, sess: &mut E2eeSession) {
    let first = recv_packet(ws, sess).await;
    assert_eq!(
        first.channel,
        Channel::Control,
        "first packet must be Control"
    );
    assert_eq!(
        first.kind,
        packet_kind::SESSION_INFO,
        "first packet must be SESSION_INFO"
    );
    let info = meta(&first);
    assert_eq!(info["capabilities"], json!(["shell", "files"]));
    assert_eq!(info["displays"], json!([]));
    assert_eq!(info["os"], json!(std::env::consts::OS));
    assert!(info["hostname"].as_str().is_some_and(|h| !h.is_empty()));
}

async fn ping_pong(ws: &mut Ws, sess: &mut E2eeSession, t: u64) {
    send_json(
        ws,
        sess,
        Channel::Control,
        packet_kind::KEEPALIVE_PING,
        json!({ "t": t }),
        Vec::new(),
    )
    .await;
    let pong = recv_packet_where(ws, sess, "KEEPALIVE_PONG", |p| {
        p.channel == Channel::Control && p.kind == packet_kind::KEEPALIVE_PONG
    })
    .await;
    assert_eq!(meta(&pong), json!({ "t": t }), "PONG must echo meta");
}

/// Opens a PTY shell, runs the marker command and waits for its evaluated output.
async fn run_shell_marker(ws: &mut Ws, sess: &mut E2eeSession, shell_id: &str) {
    send_json(
        ws,
        sess,
        Channel::Shell,
        packet_kind::SHELL_OPEN,
        json!({ "shell_id": shell_id, "cols": 120, "rows": 40 }),
        Vec::new(),
    )
    .await;
    send_json(
        ws,
        sess,
        Channel::Shell,
        packet_kind::SHELL_DATA,
        json!({ "shell_id": shell_id }),
        SHELL_COMMAND.to_vec(),
    )
    .await;

    let mut output = Vec::new();
    let shell_id_json = json!(shell_id);
    recv_packet_where(ws, sess, "shell output containing the marker", |p| {
        if p.channel == Channel::Shell
            && p.kind == packet_kind::SHELL_EXIT
            && meta(p)["shell_id"] == shell_id_json
        {
            panic!(
                "shell exited early; output so far: {:?}",
                String::from_utf8_lossy(&output)
            );
        }
        if p.channel == Channel::Shell
            && p.kind == packet_kind::SHELL_DATA
            && meta(p)["shell_id"] == shell_id_json
        {
            output.extend_from_slice(&p.payload);
        }
        String::from_utf8_lossy(&output).contains(SHELL_MARKER)
    })
    .await;
}

// ---------------------------------------------------------------------------------------------
// The test
// ---------------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_e2e_agent_server_viewer() {
    init_tracing();
    let dir = TempDir::new().unwrap();

    // 1. Server with admin + enrollment token.
    let server = start_server(dir.path()).await;
    let addr = server.addr;
    let token = cli::add_device(&server.db, "e2e-device")
        .await
        .expect("add_device");

    // 2. Enroll the real agent over HTTP (blocking ureq).
    let base = format!("http://{addr}");
    let enrollment =
        tokio::task::spawn_blocking(move || enroll_agent(&base, &token, Some("e2e-host")))
            .await
            .unwrap()
            .expect("enrollment");
    let config: AgentConfig = enrollment.config.clone();
    let config_path: PathBuf = dir.path().join("agent").join("config.json");
    config.save(&config_path).expect("save agent config");
    assert_eq!(AgentConfig::load(&config_path).unwrap(), config);
    let device_id = config.device_id.clone();

    // 3. Run the agent (desktop disabled) and wait until it is online.
    let runtime = AgentRuntime::with_profile(
        config.clone(),
        config_path,
        false,
        desqlo_agent::session::HostProfile::TrustedOperator,
    )
    .expect("runtime");
    let agent_task = tokio::spawn(async move {
        let _ = runtime.run_forever().await;
    });

    let cookie = login_cookie(addr).await;
    let device = wait_device_online(addr, &cookie, &device_id).await;
    assert_eq!(device["capabilities"], json!(["shell", "files"]));
    assert_eq!(device["displays"], json!([]));
    assert_eq!(device["hostname"], json!("e2e-host"));
    let pk_b64 = device["ed25519_pk_b64"].as_str().expect("pk").to_string();
    assert_eq!(
        pk_b64, config.ed25519_pk_b64,
        "server pinned a different key"
    );
    let pk_bytes: [u8; 32] = B64
        .decode(&pk_b64)
        .expect("pk base64")
        .try_into()
        .expect("32-byte pk");
    assert_eq!(device["fingerprint"], json!(ed25519_fingerprint(&pk_bytes)));
    assert_eq!(enrollment.fingerprint, ed25519_fingerprint(&pk_bytes));
    let pinned = VerifyingKey::from_bytes(&pk_bytes).expect("valid ed25519 pk");

    // 4. Viewer A: handshake on session S1.
    let mut viewer_a = connect_viewer(addr, &device_id, &cookie).await;
    let s1 = new_session_id("s1");
    let (mut sess1, record1) = handshake(&mut viewer_a, &s1, &pinned).await;

    // 5a. First packet is SESSION_INFO; keepalive echoes meta.
    expect_session_info(&mut viewer_a, &mut sess1).await;
    ping_pong(&mut viewer_a, &mut sess1, 1_234_567).await;

    // 5b. Shell round trip through a real PTY.
    run_shell_marker(&mut viewer_a, &mut sess1, "sh-a1").await;

    // 5c. Files: write, read back, list, oversize chunk errors.
    let files_dir = TempDir::new().unwrap();
    let file_path = files_dir.path().join("hello-e2e.bin");
    let file_path_str = file_path.to_string_lossy().into_owned();
    let contents: Vec<u8> = (0..5000u32).map(|i| (i % 251) as u8).collect();

    send_json(
        &mut viewer_a,
        &mut sess1,
        Channel::Files,
        packet_kind::FILE_WRITE_CHUNK,
        json!({ "req_id": 1, "path": file_path_str, "offset": 0, "truncate": true }),
        contents.clone(),
    )
    .await;
    let reply = recv_packet_where(&mut viewer_a, &mut sess1, "WRITE_CHUNK reply", |p| {
        is_files_reply(p, 1)
    })
    .await;
    assert_eq!(
        reply.kind,
        packet_kind::FILE_RESPONSE,
        "write failed: {}",
        meta(&reply)
    );
    assert_eq!(meta(&reply)["written"], json!(contents.len()));
    assert_eq!(meta(&reply)["size"], json!(contents.len()));
    assert_eq!(std::fs::read(&file_path).unwrap(), contents);

    send_json(
        &mut viewer_a,
        &mut sess1,
        Channel::Files,
        packet_kind::FILE_READ_CHUNK,
        json!({ "req_id": 2, "path": file_path_str, "offset": 0, "len": 65536 }),
        Vec::new(),
    )
    .await;
    let reply = recv_packet_where(&mut viewer_a, &mut sess1, "READ_CHUNK reply", |p| {
        is_files_reply(p, 2)
    })
    .await;
    assert_eq!(
        reply.kind,
        packet_kind::FILE_RESPONSE,
        "read failed: {}",
        meta(&reply)
    );
    assert_eq!(reply.payload, contents);
    assert_eq!(meta(&reply)["eof"], json!(true));
    assert_eq!(meta(&reply)["size"], json!(contents.len()));

    send_json(
        &mut viewer_a,
        &mut sess1,
        Channel::Files,
        packet_kind::FILE_LIST_DIR,
        json!({ "req_id": 3, "path": files_dir.path().to_string_lossy() }),
        Vec::new(),
    )
    .await;
    let reply = recv_packet_where(&mut viewer_a, &mut sess1, "LIST_DIR reply", |p| {
        is_files_reply(p, 3)
    })
    .await;
    assert_eq!(
        reply.kind,
        packet_kind::FILE_RESPONSE,
        "list failed: {}",
        meta(&reply)
    );
    let listing = meta(&reply);
    let entry = listing["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .find(|e| e["name"] == json!("hello-e2e.bin"))
        .unwrap_or_else(|| panic!("written file missing from listing: {listing}"))
        .clone();
    assert_eq!(entry["is_dir"], json!(false));
    assert_eq!(entry["size"], json!(contents.len()));

    send_json(
        &mut viewer_a,
        &mut sess1,
        Channel::Files,
        packet_kind::FILE_WRITE_CHUNK,
        json!({ "req_id": 4, "path": file_path_str, "offset": 0, "truncate": false }),
        vec![0xAB; MAX_FILE_CHUNK_BYTES + 1],
    )
    .await;
    let reply = recv_packet_where(
        &mut viewer_a,
        &mut sess1,
        "oversize WRITE_CHUNK reply",
        |p| is_files_reply(p, 4),
    )
    .await;
    assert_eq!(reply.kind, packet_kind::FILE_ERROR);
    assert_eq!(meta(&reply)["code"], json!("chunk_too_large"));
    assert_eq!(
        std::fs::read(&file_path).unwrap(),
        contents,
        "oversize write touched file"
    );

    send_json(
        &mut viewer_a,
        &mut sess1,
        Channel::Files,
        packet_kind::FILE_READ_CHUNK,
        json!({ "req_id": 5, "path": file_path_str, "offset": 0, "len": MAX_FILE_CHUNK_BYTES + 1 }),
        Vec::new(),
    )
    .await;
    let reply = recv_packet_where(
        &mut viewer_a,
        &mut sess1,
        "oversize READ_CHUNK reply",
        |p| is_files_reply(p, 5),
    )
    .await;
    assert_eq!(reply.kind, packet_kind::FILE_ERROR);
    assert_eq!(meta(&reply)["code"], json!("chunk_too_large"));

    // 6. Tampering: flipped ciphertext byte → agent closes the session.
    let tampered_plain = FramePacket::with_json(
        Channel::Control,
        packet_kind::KEEPALIVE_PING,
        &json!({ "t": 1 }),
        Vec::new(),
    )
    .unwrap()
    .encode_packet();
    let mut tampered: EncryptedEnvelope = sess1.send.encrypt(&tampered_plain).unwrap();
    tampered.ciphertext[0] ^= 0x01;
    send_wire(
        &mut viewer_a,
        &RelayWireMsg::RelayEnvelope {
            session_id: s1.clone(),
            envelope: tampered,
        },
    )
    .await;
    let closed = tokio::time::timeout(WAIT, async {
        loop {
            match recv_wire(&mut viewer_a).await {
                RelayWireMsg::SessionClosed { session_id, reason } => break (session_id, reason),
                // Late shell output from S1 may still be in flight before the close.
                RelayWireMsg::RelayEnvelope { session_id, .. } if session_id == s1 => continue,
                RelayWireMsg::Pong => continue,
                other => panic!("expected SessionClosed after tampering, got {other:?}"),
            }
        }
    })
    .await
    .expect("agent did not close the tampered session");
    assert_eq!(closed.0, s1);
    assert!(!closed.1.is_empty());

    // A correctly encrypted PING (next seq) on the dead session gets no answer.
    send_json(
        &mut viewer_a,
        &mut sess1,
        Channel::Control,
        packet_kind::KEEPALIVE_PING,
        json!({ "t": 2 }),
        Vec::new(),
    )
    .await;
    match recv_wire_within(&mut viewer_a, QUIET).await {
        Err(()) => {}
        Ok(Some(msg)) => panic!("agent kept responding on a closed session: {msg:?}"),
        Ok(None) => panic!("viewer socket closed after tampering"),
    }

    // The same viewer socket can establish a fresh session S2 afterwards.
    let s2 = new_session_id("s2");
    let (mut sess2, _) = handshake(&mut viewer_a, &s2, &pinned).await;
    expect_session_info(&mut viewer_a, &mut sess2).await;
    ping_pong(&mut viewer_a, &mut sess2, 42).await;
    send_json(
        &mut viewer_a,
        &mut sess2,
        Channel::Shell,
        packet_kind::SHELL_OPEN,
        json!({ "shell_id": "sh-a2", "cols": 80, "rows": 24 }),
        Vec::new(),
    )
    .await;

    // 7. Takeover: viewer B displaces viewer A.
    let mut viewer_b = connect_viewer(addr, &device_id, &cookie).await;
    let reason = tokio::time::timeout(WAIT, async {
        loop {
            match recv_wire(&mut viewer_a).await {
                RelayWireMsg::TakeoverNotice { reason } => break reason,
                RelayWireMsg::RelayEnvelope { session_id, .. } if session_id == s2 => continue,
                RelayWireMsg::Pong => continue,
                other => panic!("expected TakeoverNotice, got {other:?}"),
            }
        }
    })
    .await
    .expect("viewer A never received TakeoverNotice");
    assert!(!reason.is_empty());
    let close = tokio::time::timeout(WAIT, viewer_a.next())
        .await
        .expect("viewer A should be closed after takeover");
    match close {
        Some(Ok(Message::Close(Some(frame)))) => assert_eq!(u16::from(frame.code), 4000),
        None | Some(Ok(Message::Close(None))) | Some(Err(_)) => {}
        Some(Ok(other)) => panic!("expected close after TakeoverNotice, got {other:?}"),
    }

    let s3 = new_session_id("s3");
    let (mut sess3, _) = handshake(&mut viewer_b, &s3, &pinned).await;
    expect_session_info(&mut viewer_b, &mut sess3).await;
    ping_pong(&mut viewer_b, &mut sess3, 7).await;
    run_shell_marker(&mut viewer_b, &mut sess3, "sh-b1").await;

    // Graceful shell exit is reported.
    send_json(
        &mut viewer_b,
        &mut sess3,
        Channel::Shell,
        packet_kind::SHELL_DATA,
        json!({ "shell_id": "sh-b1" }),
        b"exit 0\n".to_vec(),
    )
    .await;
    let exit = recv_packet_where(&mut viewer_b, &mut sess3, "SHELL_EXIT", |p| {
        p.channel == Channel::Shell && p.kind == packet_kind::SHELL_EXIT
    })
    .await;
    assert_eq!(meta(&exit)["shell_id"], json!("sh-b1"));
    assert_eq!(meta(&exit)["code"], json!(0));

    // 8. Wrong pinned key: the genuine ack must not verify under a different Ed25519 key,
    //    nor under the right key with a mismatched transcript.
    let wrong_key = SigningKey::from_bytes(&random_bytes::<32>()).verifying_key();
    assert_ne!(wrong_key, pinned);
    assert!(
        verify_handshake(
            &wrong_key,
            &record1.session_id,
            &record1.viewer_eph_pk,
            &record1.agent_eph_pk,
            &record1.session_nonce,
            &record1.signature,
        )
        .is_err(),
        "handshake signature verified under the wrong pinned key"
    );
    assert!(
        verify_handshake(
            &pinned,
            &s2,
            &record1.viewer_eph_pk,
            &record1.agent_eph_pk,
            &record1.session_nonce,
            &record1.signature,
        )
        .is_err(),
        "handshake signature verified for a different session_id"
    );
    verify_handshake(
        &pinned,
        &record1.session_id,
        &record1.viewer_eph_pk,
        &record1.agent_eph_pk,
        &record1.session_nonce,
        &record1.signature,
    )
    .expect("genuine handshake must verify under the pinned key");

    // Teardown: closing viewer B ends S3 on the agent; device stays online.
    viewer_b.close(None).await.ok();
    let devices = list_devices(addr, &cookie).await;
    assert!(
        devices
            .iter()
            .any(|d| d["id"] == json!(device_id) && d["online"] == json!(true))
    );

    agent_task.abort();
    let _ = agent_task.await;
    server.handle.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn operator_deadline_ends_live_session_and_reconnects_as_observer() {
    use std::time::{SystemTime, UNIX_EPOCH};
    let dir = TempDir::new().unwrap();
    let server = start_server(dir.path()).await;
    let addr = server.addr;
    let cookie = login_cookie(addr).await;
    let token = cli::add_device(&server.db, "temporary").await.unwrap();
    let config = tokio::task::spawn_blocking(move || {
        enroll_agent(&format!("http://{addr}"), &token, Some("temp-host"))
    })
    .await
    .unwrap()
    .unwrap()
    .config;
    let id = config.device_id.clone();
    let pinned = config.signing_key().unwrap().verifying_key();
    let until = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 5;
    let runtime = AgentRuntime::with_profile(
        config,
        dir.path().join("agent.json"),
        false,
        desqlo_agent::session::HostProfile::TrustedOperator,
    )
    .unwrap()
    .with_operator_deadline(until)
    .unwrap();
    let agent = tokio::spawn(runtime.run_forever());
    wait_device_online(addr, &cookie, &id).await;
    let mut ws = connect_viewer(addr, &id, &cookie).await;
    let (mut session, _) = handshake(&mut ws, &new_session_id("temporary"), &pinned).await;
    let info = meta(&recv_packet(&mut ws, &mut session).await);
    assert_eq!(info["operator_until"], until);
    assert_eq!(info["capabilities"], json!(["shell", "files"]));
    tokio::time::timeout(WAIT, async {
        while recv_wire_within(&mut ws, WAIT).await.unwrap().is_some() {}
        loop {
            let device = wait_device_online(addr, &cookie, &id).await;
            if device["capabilities"] == json!(["observer"]) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("operator session did not end");
    let mut ws = connect_viewer(addr, &id, &cookie).await;
    let (mut session, _) = handshake(&mut ws, &new_session_id("restricted"), &pinned).await;
    let info = meta(&recv_packet(&mut ws, &mut session).await);
    assert!(info["operator_until"].is_null());
    assert_eq!(info["capabilities"], json!(["observer"]));
    agent.abort();
    server.handle.abort();
}
