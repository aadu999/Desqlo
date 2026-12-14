//! Regression tests for the adversarial-review server findings (HIGH-1, HIGH-3, MEDIUM-1,
//! MEDIUM-2, LOW-3) and the deferred Task 2 ledger items.

use std::net::SocketAddr;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode, header};
use base64::{Engine as _, engine::general_purpose::STANDARD as B64_STD};
use desqlo_proto::{EncryptedEnvelope, RelayWireMsg, encode_binary_envelope, sign_challenge};
use desqlo_server::{AppState, Database, DbError, ServerConfig, build_app_router, cli};
use ed25519_dalek::{SigningKey, VerifyingKey};
use futures_util::{SinkExt, StreamExt};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{Error as WsError, Message as WsMessage};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};
use tower::ServiceExt;

type Ws = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

const PASSWORD: &str = "hardening-secret";
const STEP: Duration = Duration::from_secs(3);

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

fn test_config(db_path: std::path::PathBuf, require_stepup: bool) -> ServerConfig {
    ServerConfig {
        listen_addr: "127.0.0.1:0".parse().unwrap(),
        db_path,
        rp_id: "localhost".to_string(),
        rp_origin: "http://localhost:8090".to_string(),
        require_stepup,
    }
}

async fn fresh_state(require_stepup: bool) -> (TempDir, Database, AppState) {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("desqlo.db");
    let db = Database::open(&db_path).await.unwrap();
    cli::init_admin(&db, "admin", PASSWORD).await.unwrap();
    let state = AppState::new(db.clone(), test_config(db_path, require_stepup)).unwrap();
    (dir, db, state)
}

fn login_request(password: &str, peer: Option<SocketAddr>) -> Request<Body> {
    let mut builder = Request::builder()
        .method("POST")
        .uri("/api/auth/login/password")
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(peer) = peer {
        builder = builder.extension(ConnectInfo(peer));
    }
    builder
        .body(Body::from(
            json!({ "username": "admin", "password": password }).to_string(),
        ))
        .unwrap()
}

async fn login_cookie(app: &axum::Router) -> String {
    let res = app
        .clone()
        .oneshot(login_request(PASSWORD, None))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let set_cookie = res.headers().get(header::SET_COOKIE).unwrap();
    set_cookie
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string()
}

fn session_id_of(cookie: &str) -> String {
    cookie.split_once('=').unwrap().1.to_string()
}

async fn send(app: &axum::Router, req: Request<Body>) -> (StatusCode, Value) {
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn post_json(uri: &str, cookie: Option<&str>, body: Value) -> Request<Body> {
    let mut builder = Request::builder()
        .method("POST")
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, cookie);
    }
    builder.body(Body::from(body.to_string())).unwrap()
}

fn random_signing_key() -> SigningKey {
    let mut sk = [0u8; 32];
    getrandom::fill(&mut sk).unwrap();
    SigningKey::from_bytes(&sk)
}

async fn enroll(app: &axum::Router, db: &Database, pk: [u8; 32]) -> (StatusCode, Value, String) {
    let token = db.create_enroll_token("box").await.unwrap();
    let (status, body) = send(
        app,
        post_json(
            "/api/agent/enroll",
            None,
            json!({ "token": token, "ed25519_pk_b64": B64_STD.encode(pk) }),
        ),
    )
    .await;
    (status, body, token)
}

async fn spawn_server(state: AppState) -> (SocketAddr, tokio::task::JoinHandle<()>) {
    let app = build_app_router(state);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });
    (addr, handle)
}

fn decode(msg: WsMessage) -> RelayWireMsg {
    match msg {
        WsMessage::Text(txt) => serde_json::from_str(&txt).unwrap(),
        WsMessage::Binary(bin) if bin.first() == Some(&desqlo_proto::BINARY_ENVELOPE_MAGIC) => {
            let (session_id, envelope) = desqlo_proto::decode_binary_envelope(&bin).unwrap();
            RelayWireMsg::RelayEnvelope {
                session_id,
                envelope,
            }
        }
        WsMessage::Binary(bin) => serde_json::from_slice(&bin).unwrap(),
        other => panic!("unexpected ws message: {other:?}"),
    }
}

fn json_frame(msg: &RelayWireMsg) -> WsMessage {
    WsMessage::Text(serde_json::to_string(msg).unwrap().into())
}

fn open_session(session_id: &str) -> WsMessage {
    json_frame(&RelayWireMsg::OpenSession {
        session_id: session_id.to_string(),
        viewer_eph_pk: [0x11; 32],
        session_nonce: [0x22; 16],
    })
}

fn envelope(session_id: &str, seq: u64) -> RelayWireMsg {
    RelayWireMsg::RelayEnvelope {
        session_id: session_id.to_string(),
        envelope: EncryptedEnvelope {
            seq,
            ciphertext: vec![0xAB; 8],
        },
    }
}

async fn next_wire(ws: &mut Ws) -> RelayWireMsg {
    loop {
        let frame = tokio::time::timeout(STEP, ws.next())
            .await
            .expect("timed out waiting for frame")
            .expect("stream ended")
            .expect("ws error");
        if matches!(frame, WsMessage::Ping(_) | WsMessage::Pong(_)) {
            continue;
        }
        return decode(frame);
    }
}

/// Waits for the server to close `ws`, returning the close code if a close frame arrived.
async fn expect_closed(ws: &mut Ws) -> Option<u16> {
    let deadline = tokio::time::Instant::now() + STEP;
    loop {
        match tokio::time::timeout_at(deadline, ws.next())
            .await
            .expect("viewer should be closed by the server")
        {
            Some(Ok(WsMessage::Close(frame))) => return frame.map(|f| u16::from(f.code)),
            Some(Ok(_)) => continue,
            None | Some(Err(_)) => return None,
        }
    }
}

/// Asserts the agent receives nothing for a short while, then proves it is still alive.
async fn assert_agent_quiet_and_alive(agent: &mut Ws) {
    agent.send(json_frame(&RelayWireMsg::Ping)).await.unwrap();
    assert_eq!(next_wire(agent).await, RelayWireMsg::Pong);
}

async fn authenticate_socket(addr: SocketAddr, device_id: &str, sk: &SigningKey) -> Ws {
    let (mut ws, _) = connect_async(format!("ws://{addr}/ws/agent"))
        .await
        .unwrap();
    let RelayWireMsg::AgentAuthChallenge { nonce } = next_wire(&mut ws).await else {
        panic!("expected challenge");
    };
    ws.send(json_frame(&RelayWireMsg::AgentAuthResponse {
        device_id: device_id.to_string(),
        signature: sign_challenge(sk, &nonce),
        capabilities: vec!["desktop".into()],
        hostname: "box".into(),
        os: "linux".into(),
        displays: vec![],
    }))
    .await
    .unwrap();
    ws
}

async fn connect_agent(addr: SocketAddr, device_id: &str, sk: &SigningKey) -> Ws {
    let mut ws = authenticate_socket(addr, device_id, sk).await;
    // Ping/Pong round trip guarantees the agent is registered before viewers connect.
    ws.send(json_frame(&RelayWireMsg::Ping)).await.unwrap();
    assert_eq!(next_wire(&mut ws).await, RelayWireMsg::Pong);
    ws
}

async fn connect_viewer(addr: SocketAddr, device_id: &str, cookie: &str) -> Result<Ws, WsError> {
    let mut req = format!("ws://{addr}/ws/viewer/{device_id}")
        .into_client_request()
        .unwrap();
    req.headers_mut()
        .insert(header::COOKIE, cookie.parse().unwrap());
    connect_async(req).await.map(|(ws, _)| ws)
}

struct Harness {
    _dir: TempDir,
    db: Database,
    addr: SocketAddr,
    server: tokio::task::JoinHandle<()>,
    cookie: String,
    device_id: String,
    agent_sk: SigningKey,
}

async fn harness(require_stepup: bool, tweak: impl FnOnce(&mut AppState)) -> Harness {
    let (dir, db, mut state) = fresh_state(require_stepup).await;
    tweak(&mut state);
    let app = build_app_router(state.clone());
    let agent_sk = random_signing_key();
    let (status, body, _) = enroll(&app, &db, agent_sk.verifying_key().to_bytes()).await;
    assert_eq!(status, StatusCode::OK);
    let device_id = body["device_id"].as_str().unwrap().to_string();
    let cookie = login_cookie(&app).await;
    let (addr, server) = spawn_server(state).await;
    Harness {
        _dir: dir,
        db,
        addr,
        server,
        cookie,
        device_id,
        agent_sk,
    }
}

// ---------------------------------------------------------------------------------------------
// HIGH-1: passkey management requires step-up once a passkey exists.
// ---------------------------------------------------------------------------------------------

#[tokio::test]
async fn register_finish_requires_stepup_but_initial_enrollment_does_not() {
    let (_dir, db, state) = fresh_state(true).await;
    let app = build_app_router(state);
    let cookie = login_cookie(&app).await;
    let bogus_finish = || {
        post_json(
            "/api/auth/webauthn/register/finish",
            Some(&cookie),
            json!({ "ceremony_id": "nope", "credential": {} }),
        )
    };

    // Zero passkeys: enrollment endpoints are reachable (body is rejected, but not with 403).
    let (status, _) = send(&app, bogus_finish()).await;
    assert_ne!(status, StatusCode::FORBIDDEN);
    let (status, _) = send(
        &app,
        post_json(
            "/api/auth/webauthn/register/start",
            Some(&cookie),
            json!({}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // With a passkey enrolled and no step-up grant, finish is refused before body parsing.
    db.insert_test_passkey("pk", "Key", "cred", "{}")
        .await
        .unwrap();
    let (status, _) = send(&app, bogus_finish()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // An expired grant is not enough either.
    db.set_session_stepup_at(&session_id_of(&cookie), Some(now_secs() - 301))
        .await
        .unwrap();
    let (status, _) = send(&app, bogus_finish()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Deleting the last passkey also needs step-up.
    let del = Request::builder()
        .method("DELETE")
        .uri("/api/passkeys/pk")
        .header(header::COOKIE, &cookie)
        .body(Body::empty())
        .unwrap();
    let (status, _) = send(&app, del).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(db.count_passkeys().await.unwrap(), 1);
}

// ---------------------------------------------------------------------------------------------
// MEDIUM-2: password login rate limiting.
// ---------------------------------------------------------------------------------------------

#[tokio::test]
async fn password_login_is_rate_limited_per_client_ip() {
    let (_dir, _db, mut state) = fresh_state(false).await;
    state.limits.login_max_failures = 2;
    let app = build_app_router(state);
    let attacker: SocketAddr = "203.0.113.7:4000".parse().unwrap();
    let owner: SocketAddr = "198.51.100.9:5000".parse().unwrap();

    for _ in 0..2 {
        let (status, _) = send(&app, login_request("wrong", Some(attacker))).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }
    // Budget exhausted: even the correct password is refused without being checked.
    let (status, _) = send(&app, login_request(PASSWORD, Some(attacker))).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);

    // Other clients are unaffected, and successful logins don't consume the budget.
    for _ in 0..3 {
        let (status, _) = send(&app, login_request(PASSWORD, Some(owner))).await;
        assert_eq!(status, StatusCode::OK);
    }
}

#[tokio::test]
async fn unknown_username_counts_as_failure() {
    let (_dir, _db, mut state) = fresh_state(false).await;
    state.limits.login_max_failures = 1;
    let app = build_app_router(state);
    let peer: SocketAddr = "203.0.113.8:4000".parse().unwrap();
    let req = |user: &str| {
        Request::builder()
            .method("POST")
            .uri("/api/auth/login/password")
            .header(header::CONTENT_TYPE, "application/json")
            .extension(ConnectInfo(peer))
            .body(Body::from(
                json!({ "username": user, "password": PASSWORD }).to_string(),
            ))
            .unwrap()
    };
    assert_eq!(send(&app, req("nobody")).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(
        send(&app, req("admin")).await.0,
        StatusCode::TOO_MANY_REQUESTS
    );
}

// ---------------------------------------------------------------------------------------------
// Deferred ledger items.
// ---------------------------------------------------------------------------------------------

#[tokio::test]
async fn enroll_rejects_invalid_and_weak_ed25519_keys_without_consuming_token() {
    let (_dir, db, state) = fresh_state(false).await;
    let app = build_app_router(state);

    let invalid_point = (0u8..=255)
        .map(|b| [b; 32])
        .find(|bytes| VerifyingKey::from_bytes(bytes).is_err())
        .expect("some repeated-byte encoding is not a curve point");
    let (status, body, token) = enroll(&app, &db, invalid_point).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    // The identity point decodes but has small order.
    let mut identity = [0u8; 32];
    identity[0] = 1;
    let (status, body, _) = enroll(&app, &db, identity).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body={body}");

    // Rejected attempts must not burn the token.
    let good = random_signing_key().verifying_key().to_bytes();
    let (status, _) = send(
        &app,
        post_json(
            "/api/agent/enroll",
            None,
            json!({ "token": token, "ed25519_pk_b64": B64_STD.encode(good) }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn database_path_with_url_metacharacters_is_opened_literally() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("we?ird#dir%20x").join("desqlo.db");
    let db = Database::open(&path).await.unwrap();
    cli::init_admin(&db, "admin", PASSWORD).await.unwrap();
    assert!(
        path.exists(),
        "expected database file at {}",
        path.display()
    );
}

#[tokio::test]
async fn upsert_admin_enforces_single_owner() {
    let (_dir, db, _state) = fresh_state(false).await;
    let original = db.get_admin_by_username("admin").await.unwrap().unwrap();

    let session = db
        .create_session(&original.id, 600, Some(now_secs()))
        .await
        .unwrap();
    assert!(
        db.get_valid_session(&session.id, now_secs())
            .await
            .unwrap()
            .is_some()
    );
    cli::init_admin(&db, "admin", "rotated-password")
        .await
        .unwrap();
    let rotated = db.get_admin_by_username("admin").await.unwrap().unwrap();
    assert_eq!(rotated.id, original.id);
    assert!(
        db.get_valid_session(&session.id, now_secs())
            .await
            .unwrap()
            .is_none()
    );
    assert_ne!(rotated.password_hash, original.password_hash);

    // A second, differently named admin is refused.
    let err = db.upsert_admin("mallory", "hash").await.unwrap_err();
    assert!(
        matches!(err, DbError::AdminExists(ref u) if u == "admin"),
        "{err}"
    );
    assert!(cli::init_admin(&db, "mallory", "pw").await.is_err());
    assert!(db.get_admin_by_username("mallory").await.unwrap().is_none());
}

// ---------------------------------------------------------------------------------------------
// LOW-3: sliding step-up window.
// ---------------------------------------------------------------------------------------------

async fn stepup_ts(db: &Database, cookie: &str) -> Option<i64> {
    db.get_valid_session(&session_id_of(cookie), now_secs())
        .await
        .unwrap()
        .unwrap()
        .stepup_verified_at
}

#[tokio::test]
async fn viewer_connections_slide_valid_stepup_grant_but_never_revive_expired_one() {
    let h = harness(true, |_| {}).await;
    let _agent = connect_agent(h.addr, &h.device_id, &h.agent_sk).await;
    h.db.insert_test_passkey("pk", "Key", "cred", "{}")
        .await
        .unwrap();
    let sid = session_id_of(&h.cookie);

    // Expired grant: refused and left untouched.
    let expired = now_secs() - 400;
    h.db.set_session_stepup_at(&sid, Some(expired))
        .await
        .unwrap();
    match connect_viewer(h.addr, &h.device_id, &h.cookie).await {
        Err(WsError::Http(resp)) => assert_eq!(resp.status(), StatusCode::FORBIDDEN),
        other => panic!("expected 403, got {:?}", other.map(|_| ())),
    }
    assert_eq!(stepup_ts(&h.db, &h.cookie).await, Some(expired));

    // Valid grant: refreshed on connect...
    h.db.set_session_stepup_at(&sid, Some(now_secs() - 250))
        .await
        .unwrap();
    let mut viewer = connect_viewer(h.addr, &h.device_id, &h.cookie)
        .await
        .unwrap();
    assert!(stepup_ts(&h.db, &h.cookie).await.unwrap() >= now_secs() - 5);

    // ...and again when a long-lived viewer disconnects, so a quick reconnect still works.
    h.db.set_session_stepup_at(&sid, Some(now_secs() - 290))
        .await
        .unwrap();
    viewer.close(None).await.unwrap();
    tokio::time::timeout(STEP, async {
        while stepup_ts(&h.db, &h.cookie).await.unwrap() < now_secs() - 5 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("viewer disconnect should slide the step-up grant");
    connect_viewer(h.addr, &h.device_id, &h.cookie)
        .await
        .expect("reconnect within the slid window");
    h.server.abort();
}

// ---------------------------------------------------------------------------------------------
// MEDIUM-1: relay session hygiene.
// ---------------------------------------------------------------------------------------------

#[tokio::test]
async fn viewer_with_empty_or_oversized_session_id_is_policy_closed_and_agent_survives() {
    let h = harness(false, |_| {}).await;
    let mut agent = connect_agent(h.addr, &h.device_id, &h.agent_sk).await;

    for bad in [String::new(), "x".repeat(256)] {
        let mut viewer = connect_viewer(h.addr, &h.device_id, &h.cookie)
            .await
            .unwrap();
        viewer.send(open_session(&bad)).await.unwrap();
        assert_eq!(expect_closed(&mut viewer).await, Some(1008));
        assert_agent_quiet_and_alive(&mut agent).await;
    }

    // Empty session_id on a binary envelope (sid_len = 0) and on SessionClosed.
    let mut viewer = connect_viewer(h.addr, &h.device_id, &h.cookie)
        .await
        .unwrap();
    let bin = encode_binary_envelope(
        "",
        &EncryptedEnvelope {
            seq: 0,
            ciphertext: vec![1],
        },
    )
    .unwrap();
    viewer.send(WsMessage::Binary(bin.into())).await.unwrap();
    assert_eq!(expect_closed(&mut viewer).await, Some(1008));

    let mut viewer = connect_viewer(h.addr, &h.device_id, &h.cookie)
        .await
        .unwrap();
    viewer
        .send(json_frame(&RelayWireMsg::SessionClosed {
            session_id: "y".repeat(300),
            reason: "bye".into(),
        }))
        .await
        .unwrap();
    assert_eq!(expect_closed(&mut viewer).await, Some(1008));
    assert_agent_quiet_and_alive(&mut agent).await;

    // An agent message with an unencodable session_id is dropped, not fatal to the agent.
    agent
        .send(json_frame(&envelope(&"z".repeat(300), 0)))
        .await
        .unwrap();
    assert_agent_quiet_and_alive(&mut agent).await;
    h.server.abort();
}

#[tokio::test]
async fn envelopes_require_open_session_and_agent_closed_sessions_are_never_readopted() {
    let h = harness(false, |_| {}).await;
    let mut agent = connect_agent(h.addr, &h.device_id, &h.agent_sk).await;
    let mut viewer = connect_viewer(h.addr, &h.device_id, &h.cookie)
        .await
        .unwrap();

    // Ordering notes: viewer→agent traffic shares one FIFO queue, so a later "marker" message
    // proves earlier ones were dropped. Agent→viewer: an agent Ping/Pong round trip proves the
    // agent loop handled earlier frames, and the viewer loop drains its queue before reading
    // the socket, so a viewer Ping answered by Pong proves nothing was routed to it.
    async fn assert_nothing_routed_to_viewer(agent: &mut Ws, viewer: &mut Ws) {
        assert_agent_quiet_and_alive(agent).await;
        viewer.send(json_frame(&RelayWireMsg::Ping)).await.unwrap();
        assert_eq!(next_wire(viewer).await, RelayWireMsg::Pong);
    }

    // RelayEnvelope before OpenSession is not forwarded and does not adopt the session.
    viewer.send(json_frame(&envelope("s1", 0))).await.unwrap();
    agent.send(json_frame(&envelope("s1", 0))).await.unwrap();
    assert_nothing_routed_to_viewer(&mut agent, &mut viewer).await;

    viewer.send(open_session("s1")).await.unwrap();
    assert!(matches!(
        next_wire(&mut agent).await,
        RelayWireMsg::OpenSession { session_id, .. } if session_id == "s1"
    ));
    viewer.send(json_frame(&envelope("s1", 1))).await.unwrap();
    assert_eq!(next_wire(&mut agent).await, envelope("s1", 1));

    // Agent closes s1: the viewer is told, and later s1 traffic is not routed either way.
    agent
        .send(json_frame(&RelayWireMsg::SessionClosed {
            session_id: "s1".into(),
            reason: "handshake failed".into(),
        }))
        .await
        .unwrap();
    assert!(matches!(
        next_wire(&mut viewer).await,
        RelayWireMsg::SessionClosed { session_id, .. } if session_id == "s1"
    ));
    viewer.send(json_frame(&envelope("s1", 2))).await.unwrap();
    viewer.send(open_session("s2")).await.unwrap();
    assert!(matches!(
        next_wire(&mut agent).await,
        RelayWireMsg::OpenSession { session_id, .. } if session_id == "s2"
    ));
    agent.send(json_frame(&envelope("s1", 3))).await.unwrap();
    assert_nothing_routed_to_viewer(&mut agent, &mut viewer).await;

    // Re-opening the agent-closed ID is a policy violation; the agent only hears that the
    // viewer's live session (s2) ended.
    viewer.send(open_session("s1")).await.unwrap();
    assert_eq!(expect_closed(&mut viewer).await, Some(1008));
    assert!(matches!(
        next_wire(&mut agent).await,
        RelayWireMsg::SessionClosed { session_id, .. } if session_id == "s2"
    ));
    h.server.abort();
}

// ---------------------------------------------------------------------------------------------
// HIGH-3: no head-of-line blocking in either direction.
// ---------------------------------------------------------------------------------------------

#[tokio::test]
async fn viewer_overrunning_a_stalled_agent_is_closed_instead_of_blocking() {
    let h = harness(false, |s| s.limits.agent_queue_capacity = 4).await;
    let agent = connect_agent(h.addr, &h.device_id, &h.agent_sk).await;
    let viewer = connect_viewer(h.addr, &h.device_id, &h.cookie)
        .await
        .unwrap();
    let (mut viewer_tx, mut viewer_rx) = viewer.split();
    viewer_tx.send(open_session("flood")).await.unwrap();

    // The agent never reads, so the server's agent socket and then its queue fill up.
    let payload = vec![0x5A; 256 * 1024];
    let flood = tokio::spawn(async move {
        for seq in 0..400u64 {
            let bin = encode_binary_envelope(
                "flood",
                &EncryptedEnvelope {
                    seq,
                    ciphertext: payload.clone(),
                },
            )
            .unwrap();
            if viewer_tx.send(WsMessage::Binary(bin.into())).await.is_err() {
                break;
            }
        }
    });

    let code = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            match viewer_rx.next().await {
                Some(Ok(WsMessage::Close(frame))) => return frame.map(|f| u16::from(f.code)),
                Some(Ok(_)) => continue,
                None | Some(Err(_)) => return None,
            }
        }
    })
    .await
    .expect("viewer must be closed once the agent queue is full");
    assert_eq!(code, Some(1013));
    flood.abort();
    drop(agent);
    h.server.abort();
}

#[tokio::test]
async fn browser_origin_and_live_logout() {
    let (dir, db, state) = fresh_state(false).await;
    let app = build_app_router(state.clone());
    let key = random_signing_key();
    let (_, info, _) = enroll(&app, &db, key.verifying_key().to_bytes()).await;
    let device = info["device_id"].as_str().unwrap();
    let cookie = login_cookie(&app).await;
    let other = login_cookie(&app).await;
    let (addr, server) = spawn_server(state).await;
    let mut agent = connect_agent(addr, device, &key).await;
    let upgrade = |origin: &str| {
        let mut req = format!("ws://{addr}/ws/viewer/{device}")
            .into_client_request()
            .unwrap();
        req.headers_mut()
            .insert(header::COOKIE, cookie.parse().unwrap());
        req.headers_mut()
            .insert(header::ORIGIN, origin.parse().unwrap());
        req
    };
    for origin in [
        "null",
        "https://localhost:8090",
        "http://localhost:8091",
        "http://localhost.example:8090",
    ] {
        assert!(
            matches!(connect_async(upgrade(origin)).await, Err(WsError::Http(r)) if r.status() == StatusCode::FORBIDDEN)
        );
    }
    let mut viewer = connect_async(upgrade("http://localhost:8090"))
        .await
        .unwrap()
        .0;
    viewer.send(open_session("live")).await.unwrap();
    assert!(matches!(
        next_wire(&mut agent).await,
        RelayWireMsg::OpenSession { .. }
    ));
    let logout = |cookie: &str| post_json("/api/auth/logout", Some(cookie), json!({}));
    let mut cross = logout(&cookie);
    cross
        .headers_mut()
        .insert(header::ORIGIN, "https://other.example".parse().unwrap());
    assert_eq!(send(&app, cross).await.0, StatusCode::FORBIDDEN);
    assert_eq!(send(&app, logout(&other)).await.0, StatusCode::OK);
    viewer.send(json_frame(&RelayWireMsg::Ping)).await.unwrap();
    assert_eq!(next_wire(&mut viewer).await, RelayWireMsg::Pong);
    assert_eq!(send(&app, logout(&cookie)).await.0, StatusCode::OK);
    assert_eq!(expect_closed(&mut viewer).await, Some(1008));
    assert!(
        matches!(next_wire(&mut agent).await, RelayWireMsg::SessionClosed {session_id, ..} if session_id == "live")
    );
    server.abort();
    drop(dir);
}

#[tokio::test]
async fn idle_viewer_observes_external_revocation() {
    let h = harness(false, |_| {}).await;
    let _agent = connect_agent(h.addr, &h.device_id, &h.agent_sk).await;
    let mut viewer = connect_viewer(h.addr, &h.device_id, &h.cookie)
        .await
        .unwrap();
    viewer.send(json_frame(&RelayWireMsg::Ping)).await.unwrap();
    assert_eq!(next_wire(&mut viewer).await, RelayWireMsg::Pong);
    h.db.delete_session(&session_id_of(&h.cookie))
        .await
        .unwrap();
    assert_eq!(expect_closed(&mut viewer).await, Some(1008));
    h.server.abort();
}

#[tokio::test]
async fn client_security_headers_cover_spa_routes() {
    let (_dir, _db, state) = fresh_state(false).await;
    let app = build_app_router(state);
    for path in ["/", "/workspace", "/app.js"] {
        let res = app
            .clone()
            .oneshot(Request::get(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let headers = res.headers();
        assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        let csp = headers[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
        for directive in [
            "script-src 'self'",
            "frame-ancestors 'none'",
            "require-trusted-types-for 'script'",
        ] {
            assert!(csp.contains(directive));
        }
        assert!(!csp.contains("unsafe-"));
    }
}

#[tokio::test]
async fn quarantine_is_key_scoped_durable_and_revision_checked() {
    let (_dir, db, state) = fresh_state(true).await;
    let path = state.config.db_path.clone();
    let app = build_app_router(state.clone());
    let key = random_signing_key();
    let (_, info, _) = enroll(&app, &db, key.verifying_key().to_bytes()).await;
    let (_, alias, _) = enroll(&app, &db, key.verifying_key().to_bytes()).await;
    let other = random_signing_key();
    let (_, separate, _) = enroll(&app, &db, other.verifying_key().to_bytes()).await;
    let id = info["device_id"].as_str().unwrap();
    let cookie = login_cookie(&app).await;
    let (addr, server) = spawn_server(state).await;
    let mut agent = connect_agent(addr, id, &key).await;
    let mut independent =
        connect_agent(addr, separate["device_id"].as_str().unwrap(), &other).await;
    let mut viewer = connect_viewer(addr, id, &cookie).await.unwrap();
    viewer.send(open_session("quarantine")).await.unwrap();
    assert!(matches!(
        next_wire(&mut agent).await,
        RelayWireMsg::OpenSession { .. }
    ));
    let endpoint = format!("/api/devices/{id}/quarantine");
    let change = |rev: i64, blocked: bool| {
        post_json(
            &endpoint,
            Some(&cookie),
            json!({
                "fingerprint":info["fingerprint"], "access_revision":rev, "quarantined": blocked
            }),
        )
    };
    assert_eq!(
        send(&app, post_json(&endpoint, None, json!({}))).await.0,
        StatusCode::UNAUTHORIZED
    );
    db.insert_test_passkey("pk", "Key", "cred", "{}")
        .await
        .unwrap();
    assert_eq!(send(&app, change(0, true)).await.0, StatusCode::FORBIDDEN);
    db.set_session_stepup_at(&session_id_of(&cookie), Some(now_secs()))
        .await
        .unwrap();
    assert_eq!(
        send(
            &app,
            post_json(
                &endpoint,
                Some(&cookie),
                json!({
                    "fingerprint":separate["fingerprint"],"access_revision":0,"quarantined":true
                })
            )
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert_eq!(send(&app, change(0, true)).await.0, StatusCode::NO_CONTENT);
    expect_closed(&mut viewer).await;
    expect_closed(&mut agent).await;
    assert_agent_quiet_and_alive(&mut independent).await;
    let reopened = Database::open(&path).await.unwrap();
    assert!(reopened.get_device(id).await.unwrap().unwrap().quarantined);
    let alias_id = alias["device_id"].as_str().unwrap();
    let mut blocked = authenticate_socket(addr, alias_id, &key).await;
    assert_eq!(expect_closed(&mut blocked).await, Some(1008));
    assert!(
        matches!(connect_viewer(addr,id,&cookie).await,Err(WsError::Http(r)) if r.status()==StatusCode::FORBIDDEN)
    );
    assert_eq!(send(&app, change(0, false)).await.0, StatusCode::CONFLICT);
    assert_eq!(send(&app, change(1, false)).await.0, StatusCode::NO_CONTENT);
    assert_eq!(send(&app, change(0, true)).await.0, StatusCode::CONFLICT);
    let _restored = connect_agent(addr, id, &key).await;
    let _viewer = connect_viewer(addr, id, &cookie).await.unwrap();
    server.abort();
}
