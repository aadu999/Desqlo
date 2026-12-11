use std::net::SocketAddr;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use base64::{Engine as _, engine::general_purpose::STANDARD as B64_STD};
use desqlo_proto::{DisplayInfo, EncryptedEnvelope, RelayWireMsg, sign_challenge};
use desqlo_server::{AppState, Database, ServerConfig, build_app_router, cli};
use ed25519_dalek::SigningKey;
use futures_util::{SinkExt, StreamExt};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{Error as WsError, Message as WsMessage};
use tower::ServiceExt;

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock before unix epoch")
        .as_secs() as i64
}

fn test_config(db_path: std::path::PathBuf, require_stepup: bool) -> ServerConfig {
    ServerConfig {
        listen_addr: "127.0.0.1:0".parse::<SocketAddr>().unwrap(),
        db_path,
        rp_id: "localhost".to_string(),
        rp_origin: "http://localhost:8090".to_string(),
        require_stepup,
    }
}

async fn spawn_test_server(state: AppState) -> (SocketAddr, tokio::task::JoinHandle<()>) {
    let app = build_app_router(state);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (addr, handle)
}

async fn login_cookie(app: &axum::Router, username: &str, password: &str) -> String {
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/auth/login/password")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({ "username": username, "password": password }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let set_cookie = res
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap();
    set_cookie.split(';').next().unwrap().trim().to_string()
}

async fn enroll_device(app: &axum::Router, db: &Database, signing_key: &SigningKey) -> String {
    let token = db.create_enroll_token("workstation").await.unwrap();
    let pk_b64 = B64_STD.encode(signing_key.verifying_key().to_bytes());
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/agent/enroll")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "token": token,
                        "ed25519_pk_b64": pk_b64,
                        "hostname": "devbox",
                        "os": "linux"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let json: Value = serde_json::from_slice(&body).unwrap();
    json["device_id"].as_str().unwrap().to_string()
}

async fn list_devices(app: &axum::Router, cookie: &str) -> Vec<Value> {
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/devices")
                .header(header::COOKIE, cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap()
}

fn decode_ws_wire(msg: WsMessage) -> RelayWireMsg {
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

fn encode_ws_wire(msg: &RelayWireMsg) -> WsMessage {
    WsMessage::Text(serde_json::to_string(msg).unwrap().into())
}

#[tokio::test]
async fn test_agent_auth_and_opaque_relay_and_takeover() {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("desqlo.db");
    let db = Database::open(&db_path).await.unwrap();
    cli::init_admin(&db, "admin", "relay-test-password")
        .await
        .unwrap();

    let mut state = AppState::new(db.clone(), test_config(db_path, false)).unwrap();
    state.limits.viewer_queue_capacity = 64;
    let app = build_app_router(state.clone());

    let mut sk_bytes = [0u8; 32];
    getrandom::fill(&mut sk_bytes).unwrap();
    let agent_sk = SigningKey::from_bytes(&sk_bytes);

    let mut wrong_sk_bytes = [0u8; 32];
    getrandom::fill(&mut wrong_sk_bytes).unwrap();
    let wrong_sk = SigningKey::from_bytes(&wrong_sk_bytes);

    let device_id = enroll_device(&app, &db, &agent_sk).await;
    let cookie = login_cookie(&app, "admin", "relay-test-password").await;

    let (addr, server_handle) = spawn_test_server(state.clone()).await;

    // 1. Wrong Ed25519 signature -> server rejects & closes agent socket; device remains offline.
    {
        let (mut bad_agent_ws, _) = connect_async(format!("ws://{addr}/ws/agent"))
            .await
            .unwrap();
        let msg = bad_agent_ws.next().await.unwrap().unwrap();
        let challenge = match decode_ws_wire(msg) {
            RelayWireMsg::AgentAuthChallenge { nonce } => nonce,
            other => panic!("expected AgentAuthChallenge, got {other:?}"),
        };
        let bad_sig = sign_challenge(&wrong_sk, &challenge);
        bad_agent_ws
            .send(encode_ws_wire(&RelayWireMsg::AgentAuthResponse {
                device_id: device_id.clone(),
                signature: bad_sig,
                capabilities: vec!["desktop".into()],
                hostname: "devbox".into(),
                os: "linux".into(),
                displays: vec![],
            }))
            .await
            .unwrap();

        let next = tokio::time::timeout(Duration::from_secs(2), bad_agent_ws.next())
            .await
            .expect("bad agent ws should close promptly");
        match next {
            None | Some(Ok(WsMessage::Close(_))) | Some(Err(_)) => {}
            Some(Ok(other)) => panic!("expected socket close on bad signature, got {other:?}"),
        }
    }

    let devices = list_devices(&app, &cookie).await;
    assert_eq!(devices.len(), 1);
    assert!(!devices[0]["online"].as_bool().unwrap());

    // 1b. Authenticated viewer to offline enrolled device -> 503; unknown device -> 404.
    {
        let mut offline_req = format!("ws://{addr}/ws/viewer/{device_id}")
            .into_client_request()
            .unwrap();
        offline_req
            .headers_mut()
            .insert(header::COOKIE, cookie.parse().unwrap());
        match connect_async(offline_req).await.unwrap_err() {
            WsError::Http(resp) => assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE),
            other => panic!("expected HTTP 503 for offline agent, got {other:?}"),
        }

        let mut missing_req = format!("ws://{addr}/ws/viewer/nonexistent-device")
            .into_client_request()
            .unwrap();
        missing_req
            .headers_mut()
            .insert(header::COOKIE, cookie.parse().unwrap());
        match connect_async(missing_req).await.unwrap_err() {
            WsError::Http(resp) => assert_eq!(resp.status(), StatusCode::NOT_FOUND),
            other => panic!("expected HTTP 404 for unknown device, got {other:?}"),
        }
    }

    // 2. Valid Ed25519 signature -> device appears online in GET /api/devices.
    let (mut agent_ws, _) = connect_async(format!("ws://{addr}/ws/agent"))
        .await
        .unwrap();
    let challenge = match decode_ws_wire(agent_ws.next().await.unwrap().unwrap()) {
        RelayWireMsg::AgentAuthChallenge { nonce } => nonce,
        other => panic!("expected AgentAuthChallenge, got {other:?}"),
    };
    let good_sig = sign_challenge(&agent_sk, &challenge);
    agent_ws
        .send(encode_ws_wire(&RelayWireMsg::AgentAuthResponse {
            device_id: device_id.clone(),
            signature: good_sig,
            capabilities: vec!["desktop".into(), "shell".into(), "files".into()],
            hostname: "devbox".into(),
            os: "linux".into(),
            displays: vec![DisplayInfo {
                index: 0,
                name: "eDP-1".into(),
                width: 1920,
                height: 1080,
                is_primary: true,
            }],
        }))
        .await
        .unwrap();

    // Poll briefly for online state registration.
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let devs = list_devices(&app, &cookie).await;
            if devs[0]["online"].as_bool() == Some(true) {
                assert_eq!(devs[0]["displays"].as_array().unwrap().len(), 1);
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("device should become online");

    // 3. Unauthenticated viewer to /ws/viewer/{id} -> HTTP 401.
    let err = connect_async(format!("ws://{addr}/ws/viewer/{device_id}"))
        .await
        .unwrap_err();
    match err {
        WsError::Http(resp) => assert_eq!(resp.status(), StatusCode::UNAUTHORIZED),
        other => panic!("expected HTTP 401 error, got {other:?}"),
    }

    // 4. Authenticated Viewer A connects, sends OpenSession + encrypted envelope (binary JSON frame),
    //    mock agent receives them untouched and echoes HandshakeAck + envelope back.
    let mut viewer_a_req = format!("ws://{addr}/ws/viewer/{device_id}")
        .into_client_request()
        .unwrap();
    viewer_a_req
        .headers_mut()
        .insert(header::COOKIE, cookie.parse().unwrap());
    let (mut viewer_a_ws, _) = connect_async(viewer_a_req).await.unwrap();

    let session_a = "sess-viewer-a".to_string();
    let open_a = RelayWireMsg::OpenSession {
        session_id: session_a.clone(),
        viewer_eph_pk: [0x11; 32],
        session_nonce: [0x22; 16],
    };
    viewer_a_ws.send(encode_ws_wire(&open_a)).await.unwrap();

    let agent_got_open = decode_ws_wire(
        tokio::time::timeout(Duration::from_secs(2), agent_ws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap(),
    );
    assert_eq!(agent_got_open, open_a);

    // Agent responds with HandshakeAck -> Viewer A receives it untouched.
    let ack_a = RelayWireMsg::HandshakeAck {
        session_id: session_a.clone(),
        agent_eph_pk: [0x55; 32],
        signature: vec![0x77; 64],
    };
    agent_ws.send(encode_ws_wire(&ack_a)).await.unwrap();
    let viewer_a_got_ack = decode_ws_wire(
        tokio::time::timeout(Duration::from_secs(2), viewer_a_ws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap(),
    );
    assert_eq!(viewer_a_got_ack, ack_a);

    let env_a = EncryptedEnvelope {
        seq: 0,
        ciphertext: vec![0xDE, 0xAD, 0xBE, 0xEF, 0x01, 0x02, 0x03],
    };
    let relay_msg_a = RelayWireMsg::RelayEnvelope {
        session_id: session_a.clone(),
        envelope: env_a.clone(),
    };
    // Test binary frame support on viewer->server path as well.
    viewer_a_ws
        .send(WsMessage::Binary(
            serde_json::to_vec(&relay_msg_a).unwrap().into(),
        ))
        .await
        .unwrap();

    let agent_got_env = decode_ws_wire(
        tokio::time::timeout(Duration::from_secs(2), agent_ws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap(),
    );
    assert_eq!(agent_got_env, relay_msg_a);

    // Agent echoes an envelope back to Viewer A untouched.
    let echo_env = RelayWireMsg::RelayEnvelope {
        session_id: session_a.clone(),
        envelope: EncryptedEnvelope {
            seq: 0,
            ciphertext: vec![0xCA, 0xFE, 0xBA, 0xBE],
        },
    };
    agent_ws.send(encode_ws_wire(&echo_env)).await.unwrap();

    let viewer_a_got_echo = decode_ws_wire(
        tokio::time::timeout(Duration::from_secs(2), viewer_a_ws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap(),
    );
    assert_eq!(viewer_a_got_echo, echo_env);

    // 5. Authenticated Viewer B connects to same device_id ->
    //    Viewer A receives TakeoverNotice and closes; agent receives SessionClosed for Viewer A.
    let mut viewer_b_req = format!("ws://{addr}/ws/viewer/{device_id}")
        .into_client_request()
        .unwrap();
    viewer_b_req
        .headers_mut()
        .insert(header::COOKIE, cookie.parse().unwrap());
    let (mut viewer_b_ws, _) = connect_async(viewer_b_req).await.unwrap();

    let takeover_msg = decode_ws_wire(
        tokio::time::timeout(Duration::from_secs(2), viewer_a_ws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap(),
    );
    assert!(
        matches!(takeover_msg, RelayWireMsg::TakeoverNotice { .. }),
        "expected TakeoverNotice, got {takeover_msg:?}"
    );

    let viewer_a_close = tokio::time::timeout(Duration::from_secs(2), viewer_a_ws.next())
        .await
        .expect("viewer A should close after TakeoverNotice");
    match viewer_a_close {
        None | Some(Ok(WsMessage::Close(_))) | Some(Err(_)) => {}
        Some(Ok(other)) => panic!("expected viewer A close, got {other:?}"),
    }

    // Agent receives SessionClosed for Viewer A's session (PTY/capture cleanup trigger).
    let agent_got_closed = decode_ws_wire(
        tokio::time::timeout(Duration::from_secs(2), agent_ws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap(),
    );
    match agent_got_closed {
        RelayWireMsg::SessionClosed { session_id, .. } => assert_eq!(session_id, session_a),
        other => panic!("expected SessionClosed for viewer A, got {other:?}"),
    }

    // Viewer B works cleanly with the agent.
    let open_b = RelayWireMsg::OpenSession {
        session_id: "sess-viewer-b".to_string(),
        viewer_eph_pk: [0x33; 32],
        session_nonce: [0x44; 16],
    };
    viewer_b_ws.send(encode_ws_wire(&open_b)).await.unwrap();
    let agent_got_open_b = decode_ws_wire(
        tokio::time::timeout(Duration::from_secs(2), agent_ws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap(),
    );
    assert_eq!(agent_got_open_b, open_b);

    // AgentStatusUpdate updates GET /api/devices dynamically.
    agent_ws
        .send(encode_ws_wire(&RelayWireMsg::AgentStatusUpdate {
            capabilities: vec!["shell".into(), "files".into()],
            displays: vec![],
        }))
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let devs = list_devices(&app, &cookie).await;
            if devs[0]["displays"].as_array().unwrap().is_empty() {
                assert_eq!(
                    devs[0]["capabilities"].as_array().unwrap(),
                    &vec![json!("shell"), json!("files")]
                );
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("AgentStatusUpdate should update GET /api/devices");

    // Viewer B closes cleanly -> agent receives SessionClosed for Viewer B's session.
    viewer_b_ws.close(None).await.unwrap();
    let agent_got_closed_b = decode_ws_wire(
        tokio::time::timeout(Duration::from_secs(2), agent_ws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap(),
    );
    match agent_got_closed_b {
        RelayWireMsg::SessionClosed { session_id, .. } => assert_eq!(session_id, "sess-viewer-b"),
        other => panic!("expected SessionClosed for viewer B, got {other:?}"),
    }

    // 6. Agent disconnects -> device returns offline.
    agent_ws.close(None).await.unwrap();
    drop(agent_ws);
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let devs = list_devices(&app, &cookie).await;
            if devs[0]["online"].as_bool() == Some(false) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("device should go offline after agent disconnects");

    server_handle.abort();
}

#[tokio::test]
async fn test_viewer_ws_requires_stepup_when_passkey_enrolled_and_serves_embedded_web() {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("desqlo.db");
    let db = Database::open(&db_path).await.unwrap();
    cli::init_admin(&db, "admin", "stepup-secret")
        .await
        .unwrap();

    let state = AppState::new(db.clone(), test_config(db_path, true)).unwrap();
    let app = build_app_router(state.clone());

    let mut sk_bytes = [0u8; 32];
    getrandom::fill(&mut sk_bytes).unwrap();
    let agent_sk = SigningKey::from_bytes(&sk_bytes);
    let device_id = enroll_device(&app, &db, &agent_sk).await;
    let cookie = login_cookie(&app, "admin", "stepup-secret").await;
    let session_id = cookie.split_once('=').unwrap().1.to_string();

    // Enroll a synthetic passkey so step-up is enforced.
    db.insert_test_passkey("pk-stepup", "YubiKey", "cred-stepup", "{}")
        .await
        .unwrap();

    let (addr, server_handle) = spawn_test_server(state.clone()).await;

    // Connect valid agent
    let (mut agent_ws, _) = connect_async(format!("ws://{addr}/ws/agent"))
        .await
        .unwrap();
    let challenge = match decode_ws_wire(agent_ws.next().await.unwrap().unwrap()) {
        RelayWireMsg::AgentAuthChallenge { nonce } => nonce,
        other => panic!("expected AgentAuthChallenge, got {other:?}"),
    };
    agent_ws
        .send(encode_ws_wire(&RelayWireMsg::AgentAuthResponse {
            device_id: device_id.clone(),
            signature: sign_challenge(&agent_sk, &challenge),
            capabilities: vec!["desktop".into()],
            hostname: "devbox".into(),
            os: "linux".into(),
            displays: vec![],
        }))
        .await
        .unwrap();

    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let devs = list_devices(&app, &cookie).await;
            if devs[0]["online"].as_bool() == Some(true) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();

    // Viewer without step-up grant -> 403 Forbidden
    let mut req_no_stepup = format!("ws://{addr}/ws/viewer/{device_id}")
        .into_client_request()
        .unwrap();
    req_no_stepup
        .headers_mut()
        .insert(header::COOKIE, cookie.parse().unwrap());
    let err = connect_async(req_no_stepup).await.unwrap_err();
    match err {
        WsError::Http(resp) => assert_eq!(resp.status(), StatusCode::FORBIDDEN),
        other => panic!("expected HTTP 403 error, got {other:?}"),
    }

    // Grant step-up near the end of the 300s window -> viewer WS connects and slides window forward
    let stale_ts = now_secs() - 250;
    db.set_session_stepup_at(&session_id, Some(stale_ts))
        .await
        .unwrap();
    let mut req_with_stepup = format!("ws://{addr}/ws/viewer/{device_id}")
        .into_client_request()
        .unwrap();
    req_with_stepup
        .headers_mut()
        .insert(header::COOKIE, cookie.parse().unwrap());
    let (mut viewer_ws, _) = connect_async(req_with_stepup).await.unwrap();
    let refreshed = db
        .get_valid_session(&session_id, now_secs())
        .await
        .unwrap()
        .unwrap();
    assert!(
        refreshed.stepup_verified_at.unwrap() > stale_ts,
        "expected sliding step-up refresh beyond {stale_ts}, got {:?}",
        refreshed.stepup_verified_at
    );
    viewer_ws.close(None).await.unwrap();

    // Embedded web placeholder served at GET /
    let index_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(index_res.status(), StatusCode::OK);
    let content_type = index_res
        .headers()
        .get(header::CONTENT_TYPE)
        .unwrap()
        .to_str()
        .unwrap();
    assert!(content_type.contains("text/html"), "ct={content_type}");

    // Unmatched /api/* path must return 404, not index.html
    let missing_api = app
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/does-not-exist")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(missing_api.status(), StatusCode::NOT_FOUND);

    server_handle.abort();
}

#[tokio::test]
async fn relay_hardening_session_id_bounds_mismatch_and_slow_viewer_eviction() {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("desqlo.db");
    let db = Database::open(&db_path).await.unwrap();
    cli::init_admin(&db, "admin", "relay-hardening-pw")
        .await
        .unwrap();

    let mut state = AppState::new(db.clone(), test_config(db_path, false)).unwrap();
    state.limits.viewer_queue_capacity = 64;
    let app = build_app_router(state.clone());

    let mut sk_bytes = [0u8; 32];
    getrandom::fill(&mut sk_bytes).unwrap();
    let agent_sk = SigningKey::from_bytes(&sk_bytes);
    let device_id = enroll_device(&app, &db, &agent_sk).await;
    let cookie = login_cookie(&app, "admin", "relay-hardening-pw").await;
    let (addr, server_handle) = spawn_test_server(state).await;

    let (mut agent_ws, _) = connect_async(format!("ws://{addr}/ws/agent"))
        .await
        .unwrap();
    let challenge = match decode_ws_wire(agent_ws.next().await.unwrap().unwrap()) {
        RelayWireMsg::AgentAuthChallenge { nonce } => nonce,
        other => panic!("expected challenge, got {other:?}"),
    };
    agent_ws
        .send(encode_ws_wire(&RelayWireMsg::AgentAuthResponse {
            device_id: device_id.clone(),
            signature: sign_challenge(&agent_sk, &challenge),
            capabilities: vec!["desktop".into()],
            hostname: "hardbox".into(),
            os: "linux".into(),
            displays: vec![],
        }))
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if list_devices(&app, &cookie).await[0]["online"].as_bool() == Some(true) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();

    let connect_viewer = || {
        let mut req = format!("ws://{addr}/ws/viewer/{device_id}")
            .into_client_request()
            .unwrap();
        req.headers_mut()
            .insert(header::COOKIE, cookie.parse().unwrap());
        connect_async(req)
    };

    // 1. Oversized session_id (>255) is rejected without killing the agent.
    {
        let (mut v_bad, _) = connect_viewer().await.unwrap();
        v_bad
            .send(encode_ws_wire(&RelayWireMsg::OpenSession {
                session_id: "a".repeat(256),
                viewer_eph_pk: [0x11; 32],
                session_nonce: [0x22; 16],
            }))
            .await
            .unwrap();
        let next = tokio::time::timeout(Duration::from_secs(2), v_bad.next())
            .await
            .expect("oversized session_id viewer should close");
        assert!(matches!(
            next,
            None | Some(Ok(WsMessage::Close(_))) | Some(Err(_))
        ));
    }

    // 2. Duplicate OpenSession closes prior session; mismatched RelayEnvelope closes viewer without killing agent.
    {
        let (mut v1, _) = connect_viewer().await.unwrap();
        v1.send(encode_ws_wire(&RelayWireMsg::OpenSession {
            session_id: "s1".into(),
            viewer_eph_pk: [0x11; 32],
            session_nonce: [0x22; 16],
        }))
        .await
        .unwrap();
        assert!(matches!(
            decode_ws_wire(tokio::time::timeout(Duration::from_secs(2), agent_ws.next()).await.unwrap().unwrap().unwrap()),
            RelayWireMsg::OpenSession { session_id, .. } if session_id == "s1"
        ));

        v1.send(encode_ws_wire(&RelayWireMsg::OpenSession {
            session_id: "s2".into(),
            viewer_eph_pk: [0x33; 32],
            session_nonce: [0x44; 16],
        }))
        .await
        .unwrap();
        assert!(matches!(
            decode_ws_wire(tokio::time::timeout(Duration::from_secs(2), agent_ws.next()).await.unwrap().unwrap().unwrap()),
            RelayWireMsg::SessionClosed { session_id, .. } if session_id == "s1"
        ));
        assert!(matches!(
            decode_ws_wire(tokio::time::timeout(Duration::from_secs(2), agent_ws.next()).await.unwrap().unwrap().unwrap()),
            RelayWireMsg::OpenSession { session_id, .. } if session_id == "s2"
        ));

        // Mismatched RelayEnvelope for prior/foreign session "s1" is dropped cleanly without reaching agent
        v1.send(encode_ws_wire(&RelayWireMsg::RelayEnvelope {
            session_id: "s1".into(),
            envelope: EncryptedEnvelope {
                seq: 0,
                ciphertext: vec![1, 2, 3],
            },
        }))
        .await
        .unwrap();
        if let Ok(unexpected) =
            tokio::time::timeout(Duration::from_millis(120), agent_ws.next()).await
        {
            panic!(
                "foreign session_id envelope must not be forwarded to agent, got {unexpected:?}"
            );
        }

        // Reusing a session_id ("s1") on the same viewer is rejected with policy close and closes "s2"
        v1.send(encode_ws_wire(&RelayWireMsg::OpenSession {
            session_id: "s1".into(),
            viewer_eph_pk: [0x55; 32],
            session_nonce: [0x66; 16],
        }))
        .await
        .unwrap();
        let next = tokio::time::timeout(Duration::from_secs(2), v1.next())
            .await
            .expect("reused session_id should close viewer");
        assert!(matches!(
            next,
            None | Some(Ok(WsMessage::Close(_))) | Some(Err(_))
        ));
        assert!(matches!(
            decode_ws_wire(tokio::time::timeout(Duration::from_secs(2), agent_ws.next()).await.unwrap().unwrap().unwrap()),
            RelayWireMsg::SessionClosed { session_id, .. } if session_id == "s2"
        ));
    }

    // 3. Stalled viewer does NOT block agent send loop; flooding triggers SessionClosed eviction.
    {
        let (mut v_slow, _) = connect_viewer().await.unwrap();
        v_slow
            .send(encode_ws_wire(&RelayWireMsg::OpenSession {
                session_id: "s-slow".into(),
                viewer_eph_pk: [0x55; 32],
                session_nonce: [0x66; 16],
            }))
            .await
            .unwrap();
        assert!(matches!(
            decode_ws_wire(tokio::time::timeout(Duration::from_secs(2), agent_ws.next()).await.unwrap().unwrap().unwrap()),
            RelayWireMsg::OpenSession { session_id, .. } if session_id == "s-slow"
        ));

        // Do not read from v_slow; flood large binary frames from agent until relay evicts slow viewer.
        let payload = vec![0xAA; 32 * 1024];
        let evicted = tokio::time::timeout(Duration::from_secs(3), async {
            for seq in 0..512u64 {
                let bin = desqlo_proto::encode_binary_envelope(
                    "s-slow",
                    &EncryptedEnvelope {
                        seq,
                        ciphertext: payload.clone(),
                    },
                )
                .unwrap();
                agent_ws.send(WsMessage::Binary(bin.into())).await.unwrap();
                while let Ok(Some(Ok(frame))) =
                    tokio::time::timeout(Duration::from_millis(1), agent_ws.next()).await
                {
                    if let RelayWireMsg::SessionClosed { session_id, .. } = decode_ws_wire(frame)
                        && session_id == "s-slow"
                    {
                        return true;
                    }
                }
            }
            loop {
                match agent_ws.next().await {
                    Some(Ok(frame)) => {
                        if let RelayWireMsg::SessionClosed { session_id, .. } =
                            decode_ws_wire(frame)
                            && session_id == "s-slow"
                        {
                            return true;
                        }
                    }
                    _ => return false,
                }
            }
        })
        .await;
        assert_eq!(
            evicted,
            Ok(true),
            "expected SessionClosed for evicted slow viewer without blocking agent"
        );
        let _ = v_slow.close(None).await;
    }

    server_handle.abort();
}
