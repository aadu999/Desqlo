use std::net::SocketAddr;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use base64::{Engine as _, engine::general_purpose::STANDARD as B64_STD};
use desqlo_proto::ed25519_fingerprint;
use desqlo_server::{
    AppState, Database, ServerConfig, build_auth_router, cli, verify_stepup_grant,
};
use ed25519_dalek::SigningKey;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tempfile::TempDir;
use tower::ServiceExt;

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock before unix epoch")
        .as_secs() as i64
}

fn test_config(db_path: std::path::PathBuf, rp_origin: &str, require_stepup: bool) -> ServerConfig {
    let rp_id = url::Url::parse(rp_origin)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_else(|| "localhost".to_string());
    ServerConfig {
        listen_addr: "127.0.0.1:0".parse::<SocketAddr>().unwrap(),
        db_path,
        rp_id,
        rp_origin: rp_origin.to_string(),
        require_stepup,
    }
}

fn extract_cookie_pair(set_cookie_header: &str) -> String {
    set_cookie_header
        .split(';')
        .next()
        .expect("cookie header must contain name=value")
        .trim()
        .to_string()
}

fn extract_session_id(cookie_pair: &str) -> String {
    cookie_pair
        .split_once('=')
        .expect("cookie pair must contain '='")
        .1
        .to_string()
}

#[tokio::test]
async fn test_auth_gating_and_optional_yubikey() {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("desqlo.db");
    let db = Database::open(&db_path).await.unwrap();
    cli::init_admin(&db, "admin", "correct-horse-battery-staple")
        .await
        .unwrap();

    let state = AppState::new(
        db.clone(),
        test_config(db_path.clone(), "http://localhost:8090", true),
    )
    .unwrap();
    let app = build_auth_router(state.clone());

    // 1. Unauthenticated GET /api/devices -> 401
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/devices")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

    // 2. Wrong password -> 401
    let bad_login = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/auth/login/password")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({ "username": "admin", "password": "wrong-password" }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad_login.status(), StatusCode::UNAUTHORIZED);

    // 3. Valid password with zero YubiKeys enrolled -> 200 + HttpOnly; SameSite=Strict cookie
    let login_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/auth/login/password")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "username": "admin",
                        "password": "correct-horse-battery-staple"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(login_res.status(), StatusCode::OK);

    let set_cookie = login_res
        .headers()
        .get(header::SET_COOKIE)
        .expect("missing Set-Cookie header")
        .to_str()
        .unwrap()
        .to_string();
    assert!(set_cookie.contains("HttpOnly"), "cookie={set_cookie}");
    assert!(
        set_cookie.contains("SameSite=Strict"),
        "cookie={set_cookie}"
    );
    assert!(
        !set_cookie.contains("Secure"),
        "http origin should not set Secure flag: {set_cookie}"
    );

    let cookie_pair = extract_cookie_pair(&set_cookie);
    let session_id = extract_session_id(&cookie_pair);

    // 4. Authenticated GET /api/devices -> 200
    let devices_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/devices")
                .header(header::COOKIE, &cookie_pair)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(devices_res.status(), StatusCode::OK);

    // 5. With require_stepup=true and 0 passkeys enrolled, verify_stepup_grant returns true
    assert!(verify_stepup_grant(&state, &session_id).await);

    // 6. Insert a passkey row into SQLite: now require_stepup=true & passkey exists -> false until step-up timestamp set
    db.insert_test_passkey("pk-1", "YubiKey 5C", "cred-id-1", "{}")
        .await
        .unwrap();
    assert!(!verify_stepup_grant(&state, &session_id).await);

    // 7. Set step-up timestamp to now -> valid for 300s -> returns true
    let now = now_secs();
    db.set_session_stepup_at(&session_id, Some(now))
        .await
        .unwrap();
    assert!(verify_stepup_grant(&state, &session_id).await);

    // 8. Expired step-up timestamp (> 300s old) -> returns false
    db.set_session_stepup_at(&session_id, Some(now - 301))
        .await
        .unwrap();
    assert!(!verify_stepup_grant(&state, &session_id).await);

    // 9. When require_stepup=false even with passkey enrolled -> returns true
    let state_no_stepup = AppState::new(
        db.clone(),
        test_config(db_path.clone(), "https://dv.adarsh.one", false),
    )
    .unwrap();
    assert!(verify_stepup_grant(&state_no_stepup, &session_id).await);

    // 10. HTTPS rp_origin sets Secure cookie flag
    let https_app = build_auth_router(state_no_stepup);
    let https_login = https_app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/auth/login/password")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "username": "admin",
                        "password": "correct-horse-battery-staple"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(https_login.status(), StatusCode::OK);
    let https_cookie = https_login
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap();
    assert!(https_cookie.contains("Secure"), "cookie={https_cookie}");
    assert!(https_cookie.contains("HttpOnly"), "cookie={https_cookie}");
    assert!(
        https_cookie.contains("SameSite=Strict"),
        "cookie={https_cookie}"
    );
}

#[tokio::test]
async fn test_device_enrollment_token_single_use() {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("desqlo.db");
    let db = Database::open(&db_path).await.unwrap();
    cli::init_admin(&db, "admin", "secret-pass").await.unwrap();

    let state = AppState::new(
        db.clone(),
        test_config(db_path, "http://localhost:8090", false),
    )
    .unwrap();
    let app = build_auth_router(state);

    let token = db.create_enroll_token("laptop").await.unwrap();
    assert!(token.starts_with("DESQLO_ENROLL_"));

    let mut sk_bytes = [0u8; 32];
    getrandom::fill(&mut sk_bytes).unwrap();
    let signing_key = SigningKey::from_bytes(&sk_bytes);
    let pk_bytes = signing_key.verifying_key().to_bytes();
    let expected_fp = ed25519_fingerprint(&pk_bytes);
    let pk_b64 = B64_STD.encode(pk_bytes);

    // First enrollment succeeds and returns device_id + fingerprint
    let enroll_res = app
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
                        "hostname": "thinkpad",
                        "os": "linux"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(enroll_res.status(), StatusCode::OK);
    let body_bytes = enroll_res.into_body().collect().await.unwrap().to_bytes();
    let enroll_json: Value = serde_json::from_slice(&body_bytes).unwrap();
    let device_id = enroll_json["device_id"].as_str().unwrap().to_string();
    assert!(!device_id.is_empty());
    assert_eq!(enroll_json["fingerprint"].as_str().unwrap(), expected_fp);
    assert_eq!(enroll_json["label"].as_str().unwrap(), "laptop");

    // Reusing the same token must fail with 401 or 400
    let reuse_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/agent/enroll")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "token": token,
                        "ed25519_pk_b64": pk_b64
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(
        reuse_res.status() == StatusCode::UNAUTHORIZED
            || reuse_res.status() == StatusCode::BAD_REQUEST,
        "unexpected status on token reuse: {}",
        reuse_res.status()
    );

    // Log in and verify GET /api/devices lists the enrolled device
    let login_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/auth/login/password")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({ "username": "admin", "password": "secret-pass" }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let cookie_pair = extract_cookie_pair(
        login_res
            .headers()
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap(),
    );

    let devices_res = app
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/devices")
                .header(header::COOKIE, &cookie_pair)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(devices_res.status(), StatusCode::OK);
    let devices_bytes = devices_res.into_body().collect().await.unwrap().to_bytes();
    let devices_json: Value = serde_json::from_slice(&devices_bytes).unwrap();
    let devices = devices_json.as_array().unwrap();
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0]["id"].as_str().unwrap(), device_id);
    assert_eq!(devices[0]["label"].as_str().unwrap(), "laptop");
    assert_eq!(devices[0]["fingerprint"].as_str().unwrap(), expected_fp);
    assert!(!devices[0]["online"].as_bool().unwrap());
}

#[tokio::test]
async fn test_auth_me_logout_passkeys_and_webauthn_challenges() {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("desqlo.db");
    let db = Database::open(&db_path).await.unwrap();
    cli::init_admin(&db, "admin", "secret-pass").await.unwrap();

    let state = AppState::new(
        db.clone(),
        test_config(db_path, "http://localhost:8090", true),
    )
    .unwrap();
    let app = build_auth_router(state.clone());

    // Log in via password
    let login_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/auth/login/password")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({ "username": "admin", "password": "secret-pass" }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(login_res.status(), StatusCode::OK);
    let cookie_pair = extract_cookie_pair(
        login_res
            .headers()
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap(),
    );

    // GET /api/auth/me reports 0 passkeys and stepup_ok=true
    let me_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/auth/me")
                .header(header::COOKIE, &cookie_pair)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(me_res.status(), StatusCode::OK);
    let me_json: Value =
        serde_json::from_slice(&me_res.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(me_json["username"].as_str().unwrap(), "admin");
    assert_eq!(me_json["passkey_count"].as_i64().unwrap(), 0);
    assert!(me_json["stepup_ok"].as_bool().unwrap());

    // WebAuthn login/start with 0 enrolled passkeys -> 400
    let no_keys_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/auth/webauthn/login/start")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(no_keys_res.status(), StatusCode::BAD_REQUEST);

    // WebAuthn register/start succeeds and returns Preferred UV policy challenge
    let reg_start = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/auth/webauthn/register/start")
                .header(header::COOKIE, &cookie_pair)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({ "label": "My YubiKey" }).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(reg_start.status(), StatusCode::OK);
    let reg_json: Value =
        serde_json::from_slice(&reg_start.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert!(!reg_json["ceremony_id"].as_str().unwrap().is_empty());
    assert_eq!(
        reg_json["options"]["publicKey"]["authenticatorSelection"]["userVerification"]
            .as_str()
            .unwrap(),
        "preferred"
    );

    // Insert a passkey and list via /api/passkeys
    db.insert_test_passkey("pk-del", "Backup Key", "cred-del", "{}")
        .await
        .unwrap();
    let list_pk = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/passkeys")
                .header(header::COOKIE, &cookie_pair)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(list_pk.status(), StatusCode::OK);
    let pk_arr: Value =
        serde_json::from_slice(&list_pk.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(pk_arr.as_array().unwrap().len(), 1);
    assert!(pk_arr[0].get("cred_json").is_none());

    // Once >=1 passkey exists and require_stepup=true, passkey management endpoints require step-up
    let blocked_reg_start = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/auth/webauthn/register/start")
                .header(header::COOKIE, &cookie_pair)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({ "label": "Second Key" }).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(blocked_reg_start.status(), StatusCode::FORBIDDEN);

    let blocked_del = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/passkeys/pk-del")
                .header(header::COOKIE, &cookie_pair)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(blocked_del.status(), StatusCode::FORBIDDEN);
    assert_eq!(db.count_passkeys().await.unwrap(), 1);

    // Grant step-up and retry passkey delete (then register/start with 0 passkeys)
    let sid = extract_session_id(&cookie_pair);
    db.set_session_stepup_at(&sid, Some(now_secs()))
        .await
        .unwrap();

    let del_pk = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/passkeys/pk-del")
                .header(header::COOKIE, &cookie_pair)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(del_pk.status(), StatusCode::OK);
    assert_eq!(db.count_passkeys().await.unwrap(), 0);

    let allowed_reg_start = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/auth/webauthn/register/start")
                .header(header::COOKIE, &cookie_pair)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({ "label": "Second Key" }).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(allowed_reg_start.status(), StatusCode::OK);

    // Malformed agent enrollment key -> 400
    let tok = cli::add_device(&db, "bad-key-device").await.unwrap();
    let bad_enroll = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/agent/enroll")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({ "token": tok, "ed25519_pk_b64": B64_STD.encode([1u8; 16]) })
                        .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad_enroll.status(), StatusCode::BAD_REQUEST);

    // Logout invalidates session cookie
    let logout_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/auth/logout")
                .header(header::COOKIE, &cookie_pair)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(logout_res.status(), StatusCode::OK);
    let logout_cookie = logout_res
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap();
    assert!(
        logout_cookie.contains("Max-Age=0"),
        "cookie={logout_cookie}"
    );

    let post_logout_devices = app
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/devices")
                .header(header::COOKIE, &cookie_pair)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(post_logout_devices.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn test_https_cookie_case_insensitive_and_ceremony_cap() {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("desqlo.db");
    let db = Database::open(&db_path).await.unwrap();
    cli::init_admin(&db, "admin", "secret-pass").await.unwrap();

    let state = AppState::new(
        db.clone(),
        test_config(db_path, "HTTPS://dv.adarsh.one", false),
    )
    .unwrap();
    let max_ceremonies = state.limits.max_pending_ceremonies;
    let app = build_auth_router(state);

    let login_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/auth/login/password")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({ "username": "admin", "password": "secret-pass" }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(login_res.status(), StatusCode::OK);
    let set_cookie = login_res
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap();
    assert!(set_cookie.contains("; Secure"), "cookie={set_cookie}");
    let cookie_pair = extract_cookie_pair(set_cookie);

    for i in 0..max_ceremonies {
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/auth/webauthn/register/start")
                    .header(header::COOKIE, &cookie_pair)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        json!({ "label": format!("Key {i}") }).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK, "failed at ceremony #{i}");
    }

    let overflow = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/auth/webauthn/register/start")
                .header(header::COOKIE, &cookie_pair)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({ "label": "Overflow" }).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(overflow.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn delegation_without_devices_is_scoped_and_replay_safe() {
    use desqlo_server::tasks::{issue, revoke};
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("queue.db");
    let db = Database::open(&path).await.unwrap();
    cli::init_admin(&db, "admin", "synthetic").await.unwrap();
    let owner = db.get_admin_by_username("admin").await.unwrap().unwrap();
    let session = db.create_session(&owner.id, 600, None).await.unwrap();
    let state =
        AppState::new(db.clone(), test_config(path, "http://localhost:8090", true)).unwrap();
    let app = build_auth_router(state);
    let first = issue(&db, "freehand").await.unwrap();
    let other = issue(&db, "reviewer").await.unwrap();
    let call = |route: &str, who: &str, body: Value| {
        let mut req = Request::builder()
            .uri(route)
            .header("Content-Type", "application/json");
        if who == "owner" {
            req = req.header("Cookie", format!("desqlo_session={}", session.id))
        } else if !who.is_empty() {
            req = req.header("Authorization", format!("Bearer {who}"))
        }
        let request = if body.is_null() {
            req.body(Body::empty())
        } else {
            req.method("POST").body(Body::from(body.to_string()))
        }
        .unwrap();
        let app = app.clone();
        async move {
            let response = app.oneshot(request).await.unwrap();
            let status = response.status().as_u16();
            let bytes = response.into_body().collect().await.unwrap().to_bytes();
            let content: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
            (status, content)
        }
    };
    let new = json!({"title":"Review","instructions":"Check tests"});
    assert_eq!(call("/api/tasks", "", new.clone()).await.0, 401);
    assert_eq!(call("/api/tasks", &first, new.clone()).await.0, 401);
    assert_eq!(call("/api/delegate", "owner", Value::Null).await.0, 401);
    let (status, draft) = call("/api/tasks", "owner", new.clone()).await;
    assert_eq!(status, 200);
    assert_eq!(draft["status"], "draft");
    let id = draft["id"].as_str().unwrap();
    let edit = format!("/api/tasks/{id}");
    let work = format!("/api/delegate/{id}");
    let assign = json!({"action":"assign","assignee":"freehand","revision":0});
    assert_eq!(call(&edit, "owner", assign.clone()).await.0, 204);
    assert_eq!(call(&edit, "owner", assign).await.0, 409);
    assert_eq!(
        call("/api/delegate", &other, Value::Null).await.1["tasks"],
        json!([])
    );
    assert_eq!(
        call("/api/delegate", &first, Value::Null).await.1["tasks"][0]["id"],
        id
    );
    let claim = json!({"status":"running","revision":1});
    assert_eq!(call(&work, &other, claim.clone()).await.0, 409);
    let (a, b) = tokio::join!(
        call(&work, &first, claim.clone()),
        call(&work, &first, claim)
    );
    assert!(matches!((a.0, b.0), (409, 200) | (200, 409)));
    let finish = json!({"status":"completed","revision":2,"result":"Verified"});
    assert_eq!(call(&work, &first, finish.clone()).await.0, 200);
    assert_eq!(call(&work, &first, finish).await.0, 409);
    assert_eq!(
        call("/api/tasks", "owner", Value::Null).await.1["tasks"][0]["result"],
        "Verified"
    );
    let (_, queued) = call(
        "/api/tasks",
        "owner",
        json!({"title":"Second","instructions":"Review","assignee":"freehand"}),
    )
    .await;
    let id = queued["id"].as_str().unwrap();
    let work = format!("/api/delegate/{id}");
    assert_eq!(
        call(&work, &first, json!({"status":"running","revision":0}))
            .await
            .0,
        200
    );
    assert_eq!(
        call(
            &format!("/api/tasks/{id}"),
            "owner",
            json!({"action":"cancel","revision":1})
        )
        .await
        .0,
        204
    );
    assert_eq!(
        call(
            &work,
            &first,
            json!({"status":"completed","revision":1,"result":"late"})
        )
        .await
        .0,
        409
    );
    let image = format!("sha256:{}", "a".repeat(64));
    let job = json!({"title":"Test","instructions":"Offline","image":image});
    let ping = json!({"image":image});
    assert_eq!(call("/api/tasks", "owner", job.clone()).await.0, 409);
    assert_eq!(
        call("/api/delegate/heartbeat", "owner", ping.clone())
            .await
            .0,
        401
    );
    assert_eq!(
        call("/api/delegate/heartbeat", &first, ping.clone())
            .await
            .0,
        200
    );
    let (_, run) = call("/api/tasks", "owner", job.clone()).await;
    assert_eq!(run["assignee"], "freehand");
    assert_eq!(run["image"], image);
    assert_eq!(call("/api/tasks", "owner", job.clone()).await.0, 409);
    let work = format!("/api/delegate/{}", run["id"].as_str().unwrap());
    assert_eq!(
        call(&work, &first, json!({"status":"running","revision":0}))
            .await
            .0,
        409
    );
    assert_eq!(
        call(
            &work,
            &first,
            json!({"status":"running","revision":0,"image":image})
        )
        .await
        .0,
        200
    );
    assert_eq!(
        call(
            &work,
            &first,
            json!({"status":"completed","revision":1,"result":"ok","image":image})
        )
        .await
        .0,
        200
    );
    sqlx::query("UPDATE worker_presence SET seen=0")
        .execute(db.pool())
        .await
        .unwrap();
    assert_eq!(call("/api/tasks", "owner", job.clone()).await.0, 409);
    assert_eq!(call("/api/delegate/heartbeat", &first, ping).await.0, 200);
    revoke(&db, "freehand").await.unwrap();
    assert_eq!(call("/api/tasks", "owner", job).await.0, 409);
    assert_eq!(call("/api/delegate", &first, Value::Null).await.0, 401);
    use desqlo_server::tasks::issue_role;
    let a = issue_role(&db, "alpha", Some("analysis")).await.unwrap();
    let b = issue_role(&db, "beta", Some("analysis")).await.unwrap();
    let r = issue_role(&db, "judge", Some("review")).await.unwrap();
    assert!(issue(&db, "alpha").await.is_err());
    let pull = json!({"role":"analysis"});
    let review = json!({"role":"review"});
    assert_eq!(call("/api/delegate/next", &a, review.clone()).await.0, 401);
    assert_eq!(
        call("/api/delegate/next", &other, pull.clone()).await.0,
        401
    );
    assert_eq!(call("/api/delegate", &a, Value::Null).await.0, 401);
    let mission_id = uuid::Uuid::new_v4().to_string();
    let mut mission = json!({"id":mission_id,"title":"Launch","goal":"Review evidence","analysts":["alpha","beta"],"reviewer":"judge","max_claims":2});
    let missions = "/api/missions";
    assert_eq!(call(missions, &a, mission.clone()).await.0, 401);
    assert_eq!(call(missions, "owner", mission.clone()).await.0, 400);
    mission["max_claims"] = json!(3);
    mission["reviewer"] = json!("missing");
    assert_eq!(call(missions, "owner", mission.clone()).await.0, 409);
    assert!(call("/api/delegate/next", &a, pull.clone()).await.1["task"].is_null());
    mission["reviewer"] = json!("judge");
    let (code, launched) = call(missions, "owner", mission.clone()).await;
    assert_eq!(code, 200);
    assert_eq!(call(missions, "owner", mission).await.0, 409);
    assert_eq!(launched["tasks"].as_array().unwrap().len(), 3);
    let first_id = launched["tasks"][0].as_str().unwrap();
    assert_eq!(
        call("/api/delegate/next", &a, pull.clone()).await.1["task"]["id"],
        first_id
    );
    sqlx::query("UPDATE work_items SET updated=0 WHERE id=?")
        .bind(first_id)
        .execute(db.pool())
        .await
        .unwrap();
    assert_eq!(
        call(
            &format!("/api/tasks/{first_id}"),
            "owner",
            json!({"action":"requeue","revision":1})
        )
        .await
        .0,
        409
    );
    let snapshot = call("/api/tasks", "owner", Value::Null).await.1;
    assert_eq!(snapshot["risks"][first_id], "stalled");
    assert_eq!(snapshot["usage"][0]["claims"], 1);
    let stop = format!("/api/missions/{mission_id}/stop");
    assert_eq!(call(&stop, &a, json!({})).await.0, 401);
    assert_eq!(call(&stop, "owner", json!({})).await.0, 204);
    assert_eq!(call(&stop, "owner", json!({})).await.0, 409);
    let stopped = call("/api/tasks", "owner", Value::Null).await.1;
    assert_eq!(stopped["risks"], json!({}));
    assert_eq!(stopped["usage"], snapshot["usage"]);
    assert_eq!(
        stopped["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|t| t["mission"] == mission_id && t["status"] == "cancelled")
            .count(),
        3
    );
    assert_eq!(
        call(
            &format!("/api/delegate/{first_id}"),
            &a,
            json!({"status":"completed","revision":1,"result":"late"})
        )
        .await
        .0,
        409
    );
    let job = json!({"title":"Plan","instructions":"Explain","role":"analysis"});
    let (_, one) = call("/api/tasks", "owner", job.clone()).await;
    let (_, two) = call("/api/tasks", "owner", job).await;
    let gate = json!({"title":"Check","instructions":"Compare","role":"review","depends_on":[one["id"],two["id"]]});
    assert_eq!(call("/api/tasks", "owner", gate).await.0, 200);
    let (x, y) = tokio::join!(
        call("/api/delegate/next", &a, pull.clone()),
        call("/api/delegate/next", &b, pull.clone())
    );
    assert_eq!((x.0, y.0), (200, 200));
    assert_ne!(x.1["task"]["id"], y.1["task"]["id"]);
    assert_eq!(
        call("/api/delegate/next", &a, pull.clone()).await.1["task"],
        Value::Null
    );
    let usage = call("/api/tasks", "owner", Value::Null).await.1;
    assert_eq!(usage["usage"][0]["claims"], 3);
    for (who, item) in [(&a, x.1), (&b, y.1)] {
        assert_eq!(
            call("/api/delegate/next", &r, review.clone()).await.1["task"],
            Value::Null
        );
        let path = format!("/api/delegate/{}", item["task"]["id"].as_str().unwrap());
        let note = json!({"status":"progress","result":"Working","revision":1});
        assert_eq!(call(&path, &r, note.clone()).await.0, 409);
        assert_eq!(call(&path, who, note.clone()).await.0, 200);
        assert_eq!(call(&path, who, note).await.0, 409);
        assert_eq!(
            call(
                &path,
                who,
                json!({"status":"completed","result":"Done","revision":2})
            )
            .await
            .0,
            200
        );
    }
    let feedback = format!("/api/tasks/{}", one["id"].as_str().unwrap());
    let rating = json!({"action":"rate","revision":3,"useful":true});
    assert_eq!(call(&feedback, &a, rating.clone()).await.0, 401);
    assert_eq!(call(&feedback, "owner", rating.clone()).await.0, 204);
    assert_eq!(call(&feedback, "owner", rating).await.0, 409);
    let board = call("/api/tasks", "owner", Value::Null).await.1;
    assert_eq!(
        board["models"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["helpful"] == 1 && m["rated"] == 1)
            .count(),
        1
    );
    assert_eq!(
        call(&feedback, "owner", json!({"action":"unrate","revision":4}))
            .await
            .0,
        204
    );
    let (_, claimed) = call("/api/delegate/next", &r, review).await;
    assert_eq!(claimed["task"]["inputs"].as_array().unwrap().len(), 2);
    let review_id = claimed["task"]["id"].as_str().unwrap();
    let after = json!({"role":"analysis","depends_on":[review_id],"title":"Later","instructions":"Follow-up"});
    assert_eq!(call("/api/tasks", "owner", after).await.0, 200);
    assert_eq!(
        call(
            &format!("/api/delegate/{review_id}"),
            &r,
            json!({"status":"failed","result":"Incomplete","revision":1})
        )
        .await
        .0,
        200
    );
    assert_eq!(
        call("/api/delegate/next", &b, pull).await.1["task"],
        Value::Null
    );
    let board = call("/api/tasks", "owner", Value::Null).await.1;
    assert!(
        board["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["title"] == "Later" && t["blocked"] == true)
    );
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let mut scheduled = json!({"title":"Scheduled","instructions":"Check","role":"analysis","assignee":"alpha","not_before":now+3600});
    let (code, run) = call("/api/tasks", "owner", scheduled.clone()).await;
    assert_eq!(code, 200);
    assert_eq!(run["scheduled"], true);
    scheduled["not_before"] = json!(now + 31 * 86400);
    assert_eq!(call("/api/tasks", "owner", scheduled).await.0, 400);
    let next = "/api/delegate/next";
    assert!(call(next, &a, json!({"role":"analysis"})).await.1["task"].is_null());
    let board = call("/api/tasks", "owner", Value::Null).await.1;
    assert_eq!(board["models"][0]["state"], "Recently polled");
    assert_eq!(board["tasks"][0]["scheduled"], true);
    sqlx::query("UPDATE model_schedule SET due=0")
        .execute(db.pool())
        .await
        .unwrap();
    assert!(call(next, &b, json!({"role":"analysis"})).await.1["task"].is_null());
    let (_, claim) = call(next, &a, json!({"role":"analysis"})).await;
    assert_eq!(claim["task"]["id"], run["id"]);
    let id = run["id"].as_str().unwrap();
    let edit = format!("/api/tasks/{id}");
    let retry = json!({"action":"requeue","revision":1});
    assert_eq!(call(&edit, "owner", retry.clone()).await.0, 409);
    sqlx::query("UPDATE work_items SET updated=0 WHERE id=?")
        .bind(id)
        .execute(db.pool())
        .await
        .unwrap();
    let board = call("/api/tasks", "owner", Value::Null).await.1;
    assert_eq!(board["models"][0]["state"], "Stalled");
    assert!(
        board["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == id && t["stalled"] == true)
    );
    assert_eq!(call(&edit, &a, retry.clone()).await.0, 401);
    assert_eq!(call(&edit, "owner", retry.clone()).await.0, 204);
    assert_eq!(call(&edit, "owner", retry).await.0, 409);
    assert!(call(next, &b, json!({"role":"analysis"})).await.1["task"].is_null());
    assert_eq!(
        call(next, &a, json!({"role":"analysis"})).await.1["task"]["revision"],
        3
    );
    assert_eq!(
        call(
            &format!("/api/delegate/{id}"),
            &a,
            json!({"status":"completed","revision":1,"result":"late"})
        )
        .await
        .0,
        409
    );
    let judge_task = format!("/api/tasks/{review_id}");
    assert_eq!(
        call(
            &judge_task,
            "owner",
            json!({"action":"rate","revision":2,"useful":false})
        )
        .await
        .0,
        204
    );
    revoke(&db, "judge").await.unwrap();
    issue_role(&db, "judge", Some("review")).await.unwrap();
    assert_eq!(
        call(
            &judge_task,
            "owner",
            json!({"action":"rate","revision":3,"useful":true})
        )
        .await
        .0,
        409
    );
    let board = call("/api/tasks", "owner", Value::Null).await.1;
    assert!(
        board["models"]
            .as_array()
            .unwrap()
            .iter()
            .all(|m| m["rated"] == 0)
    );
    db.insert_test_passkey("key", "synthetic", "mock", "{}")
        .await
        .unwrap();
    assert_eq!(call("/api/tasks", "owner", new).await.0, 403);
}

#[tokio::test]
async fn recovery_requires_owner_and_a_fresh_matching_rerun() {
    use desqlo_server::tasks::issue;
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("queue.db");
    let db = Database::open(&path).await.unwrap();
    cli::init_admin(&db, "admin", "synthetic").await.unwrap();
    let owner = db.get_admin_by_username("admin").await.unwrap().unwrap();
    let session = db.create_session(&owner.id, 600, None).await.unwrap();
    let state =
        AppState::new(db.clone(), test_config(path, "http://localhost:8090", true)).unwrap();
    let app = build_auth_router(state);
    let first = issue(&db, "freehand").await.unwrap();

    let call = |route: &str, who: &str, body: Value| {
        let mut req = Request::builder()
            .uri(route)
            .header("Content-Type", "application/json");
        if who == "owner" {
            req = req.header("Cookie", format!("desqlo_session={}", session.id))
        } else if !who.is_empty() {
            req = req.header("Authorization", format!("Bearer {who}"))
        }
        let request = if body.is_null() {
            req.body(Body::empty())
        } else {
            req.method("POST").body(Body::from(body.to_string()))
        }
        .unwrap();
        let app = app.clone();
        async move {
            let response = app.oneshot(request).await.unwrap();
            let status = response.status().as_u16();
            let bytes = response.into_body().collect().await.unwrap().to_bytes();
            let content: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
            (status, content)
        }
    };
    let now = now_secs();
    let hash = "a".repeat(40);
    let failed = json!({"suite":"unit","revision":hash,"passed":4,"failed":1,"skipped":0,"finished_at":now-100});
    sqlx::query("INSERT INTO devices(id,label,ed25519_pk_b64,fingerprint,created_at) VALUES('lab','Lab','synthetic','fp',0)").execute(db.pool()).await.unwrap();
    sqlx::query("INSERT INTO fleet_incidents VALUES('lab',?,10,NULL)")
        .bind(json!({"failed":"unit"}).to_string())
        .execute(db.pool())
        .await
        .unwrap();
    desqlo_server::evidence::ingest(
        &db,
        "lab",
        &[serde_json::from_value(failed.clone()).unwrap()],
        now - 95,
    )
    .await
    .unwrap();
    sqlx::query("INSERT INTO work_items(id,title,instructions,status,created,updated) VALUES('job','Diagnose','Test','completed',0,0)").execute(db.pool()).await.unwrap();
    let route = "/api/recoveries";
    let record = json!({"action":"record","device":"lab","opened":10,"suite":"unit","note":"Changed fixture","task":"job","baseline":failed,"expected":hash});
    assert_eq!(call(route, &first, Value::Null).await.0, 401);
    assert_eq!(call(route, &first, record.clone()).await.0, 401);
    let mut stale = record.clone();
    stale["baseline"]["passed"] = json!(5);
    assert_eq!(call(route, "owner", stale).await.0, 409);
    let (code, item) = call(route, "owner", record.clone()).await;
    assert_eq!(code, 200);
    assert_eq!(call(route, "owner", record).await.0, 409);
    let check = json!({"action":"check","id":item["id"]});
    sqlx::query("UPDATE recovery_cases SET created=?")
        .bind(now - 30)
        .execute(db.pool())
        .await
        .unwrap();
    let good = json!({"suite":"unit","revision":hash,"passed":5,"failed":0,"skipped":0,"finished_at":now-1});
    for (key, val) in [
        ("revision", json!("b".repeat(40))),
        ("suite", json!("other")),
        ("passed", json!(4)),
        ("skipped", json!(1)),
        ("failed", json!(1)),
        ("finished_at", json!(now - 31)),
        ("finished_at", json!(now + 300)),
    ] {
        let mut bad = good.clone();
        bad[key] = val;
        sqlx::query("UPDATE test_reports SET summary=?")
            .bind(json!([bad]).to_string())
            .execute(db.pool())
            .await
            .unwrap();
        assert_eq!(call(route, "owner", check.clone()).await.0, 409);
    }
    sqlx::query("UPDATE test_reports SET summary=?")
        .bind(json!([good, good]).to_string())
        .execute(db.pool())
        .await
        .unwrap();
    assert_eq!(call(route, "owner", check.clone()).await.0, 409);
    let run: desqlo_proto::monitor::TestRun = serde_json::from_value(good.clone()).unwrap();
    desqlo_server::evidence::ingest(&db, "lab", &[run.clone(), run], now)
        .await
        .unwrap();
    sqlx::query("INSERT INTO device_access VALUES('fp',1,1)")
        .execute(db.pool())
        .await
        .unwrap();
    assert_eq!(call(route, "owner", check.clone()).await.0, 409);
    sqlx::query("UPDATE device_access SET quarantined=0")
        .execute(db.pool())
        .await
        .unwrap();
    assert_eq!(call(route, "owner", check.clone()).await.0, 200);
    assert_eq!(call(route, "owner", check).await.0, 409);
    let history = call(route, "owner", Value::Null).await.1;
    assert_eq!(history[0]["passed_at"], now - 1);
    assert_eq!(history[0]["source"]["run"], failed);
    assert_eq!(history[0]["rerun"]["run"], good);
    assert_ne!(
        history[0]["source"]["report_id"],
        history[0]["rerun"]["report_id"]
    );
    assert_eq!(history[0]["outcome"], "matched");
    let devices = call("/api/devices", "owner", Value::Null).await.1;
    assert_eq!(devices[0]["reports"][0], history[0]["rerun"]);
    db.pool().close().await;
    let reopened = Database::open(&dir.path().join("queue.db")).await.unwrap();
    let (source, rerun): (String, String) =
        sqlx::query_as("SELECT source,rerun FROM recovery_evidence")
            .fetch_one(reopened.pool())
            .await
            .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&source).unwrap(),
        history[0]["source"]
    );
    assert_eq!(
        serde_json::from_str::<Value>(&rerun).unwrap(),
        history[0]["rerun"]
    );
    assert_eq!(history[0]["title"], "Diagnose");
}

#[tokio::test]
async fn supervision_waits_for_schedules_and_inputs() {
    use desqlo_server::tasks::supervision;
    let dir = tempfile::tempdir().unwrap();
    let db = Database::open(&dir.path().join("tasks.db")).await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO work_items(id,title,instructions,status,created,updated) VALUES
        ('plan','Plan','','waiting',0,0),('review','Review','','waiting',0,0);
        INSERT INTO model_jobs VALUES('plan','analysis',NULL),('review','review',NULL);
        INSERT INTO job_inputs VALUES('review','plan');
        INSERT INTO model_schedule VALUES('plan',100);",
    )
    .execute(db.pool())
    .await
    .unwrap();
    assert!(supervision(&db, 159).await.unwrap().is_empty());
    let warnings = supervision(&db, 160).await.unwrap();
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings["plan"], "unavailable");
    sqlx::query("UPDATE work_items SET status='failed' WHERE id='plan'")
        .execute(db.pool())
        .await
        .unwrap();
    assert_eq!(supervision(&db, 161).await.unwrap()["review"], "blocked");
    sqlx::query("UPDATE work_items SET status='completed',updated=162 WHERE id='plan'")
        .execute(db.pool())
        .await
        .unwrap();
    assert!(supervision(&db, 221).await.unwrap().is_empty());
    assert_eq!(
        supervision(&db, 222).await.unwrap()["review"],
        "unavailable"
    );
}
