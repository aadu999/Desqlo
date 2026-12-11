use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use argon2::Argon2;
use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use axum::extract::{FromRequestParts, Path as AxumPath, State};
use axum::http::header::{COOKIE, SET_COOKIE};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD as B64_STD, URL_SAFE_NO_PAD as B64_URL};
use dashmap::DashMap;
use desqlo_proto::{DisplayInfo, ed25519_fingerprint};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use url::Url;
use uuid::Uuid;
use webauthn_rs::prelude::*;

use crate::db::{Database, DbError, PasskeyRecord, unix_now_secs};
use crate::relay::AgentConnection;

pub const SESSION_COOKIE_NAME: &str = "desqlo_session";
pub const SESSION_TTL_SECS: i64 = 7 * 24 * 3600;
pub const STEPUP_WINDOW_SECS: i64 = 300;
const CEREMONY_TTL_SECS: u64 = 300;

#[derive(Debug, Error)]
pub enum AuthError {
    #[error("unauthorized: {0}")]
    Unauthorized(String),
    #[error("forbidden: {0}")]
    Forbidden(String),
    #[error("bad request: {0}")]
    BadRequest(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("conflict: {0}")]
    Conflict(String),
    #[error("service unavailable: {0}")]
    ServiceUnavailable(String),
    #[error("configuration error: {0}")]
    Config(String),
    #[error("database error: {0}")]
    Db(#[from] DbError),
    #[error("webauthn error: {0}")]
    Webauthn(#[from] WebauthnError),
    #[error("internal error: {0}")]
    Internal(String),
}

impl IntoResponse for AuthError {
    fn into_response(self) -> Response {
        let status = match &self {
            Self::Unauthorized(_) => StatusCode::UNAUTHORIZED,
            Self::Forbidden(_) => StatusCode::FORBIDDEN,
            Self::BadRequest(_) => StatusCode::BAD_REQUEST,
            Self::NotFound(_) => StatusCode::NOT_FOUND,
            Self::Conflict(_) => StatusCode::CONFLICT,
            Self::ServiceUnavailable(_) => StatusCode::SERVICE_UNAVAILABLE,
            Self::Config(_) | Self::Db(_) | Self::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
            Self::Webauthn(_) => StatusCode::BAD_REQUEST,
        };
        let body = serde_json::json!({ "error": self.to_string() });
        (status, Json(body)).into_response()
    }
}

#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub listen_addr: SocketAddr,
    pub db_path: PathBuf,
    pub rp_id: String,
    pub rp_origin: String,
    pub require_stepup: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct OnlineDeviceState {
    pub capabilities: Vec<String>,
    pub displays: Vec<DisplayInfo>,
}

#[derive(Debug, Clone)]
pub enum PendingCeremony {
    Register {
        state: SecurityKeyRegistration,
        user_id: String,
        label: String,
        created_at: Instant,
    },
    Authenticate {
        state: SecurityKeyAuthentication,
        user_id: String,
        created_at: Instant,
    },
    Stepup {
        state: SecurityKeyAuthentication,
        session_id: String,
        created_at: Instant,
    },
}

impl PendingCeremony {
    fn created_at(&self) -> Instant {
        match self {
            Self::Register { created_at, .. }
            | Self::Authenticate { created_at, .. }
            | Self::Stepup { created_at, .. } => *created_at,
        }
    }

    fn is_expired(&self) -> bool {
        self.created_at().elapsed() > Duration::from_secs(CEREMONY_TTL_SECS)
    }
}

#[derive(Clone)]
pub struct AppState {
    pub db: Database,
    pub config: ServerConfig,
    pub webauthn: Arc<Webauthn>,
    pub pending_ceremonies: Arc<DashMap<String, PendingCeremony>>,
    pub online_devices: Arc<DashMap<String, OnlineDeviceState>>,
    pub live_agents: Arc<DashMap<String, Arc<AgentConnection>>>,
}

impl AppState {
    pub fn new(db: Database, config: ServerConfig) -> Result<Self, AuthError> {
        let origin_url = Url::parse(&config.rp_origin).map_err(|e| {
            AuthError::Config(format!("invalid rp_origin '{}': {e}", config.rp_origin))
        })?;
        let webauthn = WebauthnBuilder::new(&config.rp_id, &origin_url)
            .map_err(|e| AuthError::Config(format!("invalid webauthn config: {e}")))?
            .rp_name("Desqlo")
            .build()
            .map_err(|e| AuthError::Config(format!("failed to build webauthn: {e}")))?;

        Ok(Self {
            db,
            config,
            webauthn: Arc::new(webauthn),
            pending_ceremonies: Arc::new(DashMap::new()),
            online_devices: Arc::new(DashMap::new()),
            live_agents: Arc::new(DashMap::new()),
        })
    }

    fn prune_expired_ceremonies(&self) {
        self.pending_ceremonies.retain(|_, v| !v.is_expired());
    }

    fn take_valid_ceremony(&self, ceremony_id: &str) -> Result<PendingCeremony, AuthError> {
        let (_, ceremony) = self
            .pending_ceremonies
            .remove(ceremony_id)
            .ok_or_else(|| AuthError::BadRequest("unknown or expired ceremony".to_string()))?;
        if ceremony.is_expired() {
            return Err(AuthError::BadRequest(
                "webauthn ceremony expired".to_string(),
            ));
        }
        Ok(ceremony)
    }
}

#[derive(Debug, Clone)]
pub struct AuthenticatedSession {
    pub session_id: String,
    pub user_id: String,
    pub username: String,
    pub stepup_verified_at: Option<i64>,
}

impl FromRequestParts<AppState> for AuthenticatedSession {
    type Rejection = AuthError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        require_session(state, &parts.headers).await
    }
}

/// Extracts and validates the `desqlo_session` cookie against SQLite.
pub async fn require_session(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<AuthenticatedSession, AuthError> {
    let session_id = extract_cookie(headers, SESSION_COOKIE_NAME)
        .ok_or_else(|| AuthError::Unauthorized("missing session cookie".to_string()))?;

    let now = unix_now_secs();
    let session = state
        .db
        .get_valid_session(&session_id, now)
        .await?
        .ok_or_else(|| AuthError::Unauthorized("invalid or expired session".to_string()))?;

    let admin = state
        .db
        .get_admin_by_id(&session.user_id)
        .await?
        .ok_or_else(|| AuthError::Unauthorized("session user no longer exists".to_string()))?;

    Ok(AuthenticatedSession {
        session_id: session.id,
        user_id: admin.id,
        username: admin.username,
        stepup_verified_at: session.stepup_verified_at,
    })
}

/// Returns `true` if step-up is disabled, zero passkeys are enrolled, or the session has a
/// WebAuthn step-up verification timestamp within the last 300 seconds.
pub async fn verify_stepup_grant(state: &AppState, session_id: &str) -> bool {
    if !state.config.require_stepup {
        return true;
    }

    let passkey_count = match state.db.count_passkeys().await {
        Ok(c) => c,
        Err(_) => return false,
    };
    if passkey_count == 0 {
        return true;
    }

    let now = unix_now_secs();
    let Ok(Some(session)) = state.db.get_valid_session(session_id, now).await else {
        return false;
    };

    match session.stepup_verified_at {
        Some(ts) => {
            let elapsed = now.saturating_sub(ts);
            now >= ts && elapsed <= STEPUP_WINDOW_SECS
        }
        None => false,
    }
}

pub fn hash_password(password: &str) -> Result<String, AuthError> {
    if password.is_empty() {
        return Err(AuthError::BadRequest(
            "password must not be empty".to_string(),
        ));
    }
    Argon2::default()
        .hash_password(password.as_bytes())
        .map(|h| h.to_string())
        .map_err(|e| AuthError::Internal(format!("password hashing failed: {e}")))
}

pub fn verify_password(password: &str, hash: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(hash) else {
        return false;
    };
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

fn extract_cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    for value in headers.get_all(COOKIE) {
        let Ok(raw) = value.to_str() else {
            continue;
        };
        for pair in raw.split(';') {
            let trimmed = pair.trim();
            if let Some((k, v)) = trimmed.split_once('=')
                && k.trim() == name
                && !v.trim().is_empty()
            {
                return Some(v.trim().to_string());
            }
        }
    }
    None
}

fn build_session_cookie(
    rp_origin: &str,
    value: &str,
    max_age: i64,
) -> Result<HeaderValue, AuthError> {
    let secure = if rp_origin.starts_with("https://") {
        "; Secure"
    } else {
        ""
    };
    let header_str = format!(
        "{SESSION_COOKIE_NAME}={value}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max_age}{secure}"
    );
    HeaderValue::from_str(&header_str)
        .map_err(|e| AuthError::Internal(format!("invalid cookie header: {e}")))
}

pub fn build_auth_router(state: AppState) -> Router {
    Router::new()
        .route("/api/auth/login/password", post(login_password))
        .route("/api/auth/webauthn/login/start", post(webauthn_login_start))
        .route(
            "/api/auth/webauthn/login/finish",
            post(webauthn_login_finish),
        )
        .route(
            "/api/auth/webauthn/register/start",
            post(webauthn_register_start),
        )
        .route(
            "/api/auth/webauthn/register/finish",
            post(webauthn_register_finish),
        )
        .route("/api/auth/stepup/start", post(stepup_start))
        .route("/api/auth/stepup/finish", post(stepup_finish))
        .route("/api/auth/me", get(auth_me))
        .route("/api/auth/logout", post(logout))
        .route("/api/passkeys", get(list_passkeys))
        .route("/api/passkeys/{id}", delete(delete_passkey))
        .route("/api/agent/enroll", post(enroll_agent))
        .route("/api/devices", get(list_devices))
        .with_state(state)
}

#[derive(Deserialize)]
struct PasswordLoginRequest {
    username: String,
    password: String,
}

#[derive(Serialize)]
struct LoginResponse {
    username: String,
    authenticated: bool,
}

async fn login_password(
    State(state): State<AppState>,
    Json(req): Json<PasswordLoginRequest>,
) -> Result<Response, AuthError> {
    let user = state
        .db
        .get_admin_by_username(&req.username)
        .await?
        .ok_or_else(|| AuthError::Unauthorized("invalid credentials".to_string()))?;

    if !verify_password(&req.password, &user.password_hash) {
        return Err(AuthError::Unauthorized("invalid credentials".to_string()));
    }

    let session = state
        .db
        .create_session(&user.id, SESSION_TTL_SECS, None)
        .await?;
    let cookie = build_session_cookie(&state.config.rp_origin, &session.id, SESSION_TTL_SECS)?;

    let mut response = Json(LoginResponse {
        username: user.username,
        authenticated: true,
    })
    .into_response();
    response.headers_mut().insert(SET_COOKIE, cookie);
    Ok(response)
}

#[derive(Deserialize, Default)]
struct WebauthnLoginStartRequest {
    username: Option<String>,
}

#[derive(Serialize)]
struct CeremonyStartResponse<T> {
    ceremony_id: String,
    options: T,
}

fn load_security_keys(records: &[PasskeyRecord]) -> Result<Vec<(String, SecurityKey)>, AuthError> {
    let mut keys = Vec::with_capacity(records.len());
    for rec in records {
        let sk: SecurityKey = serde_json::from_str(&rec.cred_json).map_err(|e| {
            AuthError::Internal(format!("corrupt stored passkey '{}': {e}", rec.id))
        })?;
        keys.push((rec.id.clone(), sk));
    }
    Ok(keys)
}

async fn load_enrolled_security_keys(db: &Database) -> Result<Vec<SecurityKey>, AuthError> {
    let records = db.list_passkeys().await?;
    if records.is_empty() {
        return Err(AuthError::BadRequest(
            "no security keys or passkeys enrolled".to_string(),
        ));
    }
    Ok(load_security_keys(&records)?
        .into_iter()
        .map(|(_, sk)| sk)
        .collect())
}

async fn webauthn_login_start(
    State(state): State<AppState>,
    req: Option<Json<WebauthnLoginStartRequest>>,
) -> Result<Json<CeremonyStartResponse<RequestChallengeResponse>>, AuthError> {
    state.prune_expired_ceremonies();

    let user = match req.and_then(|Json(r)| r.username) {
        Some(username) => state.db.get_admin_by_username(&username).await?,
        None => state.db.get_primary_admin().await?,
    }
    .ok_or_else(|| AuthError::Unauthorized("admin user not initialized".to_string()))?;

    let keys = load_enrolled_security_keys(&state.db).await?;

    let (rcr, auth_state) = state.webauthn.start_securitykey_authentication(&keys)?;
    let ceremony_id = Uuid::new_v4().to_string();
    state.pending_ceremonies.insert(
        ceremony_id.clone(),
        PendingCeremony::Authenticate {
            state: auth_state,
            user_id: user.id,
            created_at: Instant::now(),
        },
    );

    Ok(Json(CeremonyStartResponse {
        ceremony_id,
        options: rcr,
    }))
}

#[derive(Deserialize)]
struct WebauthnFinishAssertionRequest {
    ceremony_id: String,
    credential: PublicKeyCredential,
}

async fn persist_updated_credential(
    db: &Database,
    auth_result: &AuthenticationResult,
) -> Result<(), AuthError> {
    let records = db.list_passkeys().await?;
    let keys = load_security_keys(&records)?;
    let now = unix_now_secs();
    for (id, mut sk) in keys {
        if sk.cred_id() == auth_result.cred_id() {
            let updated_json =
                if auth_result.needs_update() && sk.update_credential(auth_result) == Some(true) {
                    Some(
                        serde_json::to_string(&sk)
                            .map_err(|e| AuthError::Internal(format!("serialize passkey: {e}")))?,
                    )
                } else {
                    None
                };
            db.update_passkey_usage(&id, updated_json.as_deref(), now)
                .await?;
            break;
        }
    }
    Ok(())
}

async fn webauthn_login_finish(
    State(state): State<AppState>,
    Json(req): Json<WebauthnFinishAssertionRequest>,
) -> Result<Response, AuthError> {
    let PendingCeremony::Authenticate {
        state: auth_state,
        user_id,
        ..
    } = state.take_valid_ceremony(&req.ceremony_id)?
    else {
        return Err(AuthError::BadRequest("ceremony type mismatch".to_string()));
    };

    let auth_result = state
        .webauthn
        .finish_securitykey_authentication(&req.credential, &auth_state)?;
    persist_updated_credential(&state.db, &auth_result).await?;

    let user = state
        .db
        .get_admin_by_id(&user_id)
        .await?
        .ok_or_else(|| AuthError::Unauthorized("admin user not found".to_string()))?;

    let now = unix_now_secs();
    let session = state
        .db
        .create_session(&user.id, SESSION_TTL_SECS, Some(now))
        .await?;
    let cookie = build_session_cookie(&state.config.rp_origin, &session.id, SESSION_TTL_SECS)?;

    let mut response = Json(LoginResponse {
        username: user.username,
        authenticated: true,
    })
    .into_response();
    response.headers_mut().insert(SET_COOKIE, cookie);
    Ok(response)
}

#[derive(Deserialize, Default)]
struct RegisterStartRequest {
    label: Option<String>,
}

async fn webauthn_register_start(
    State(state): State<AppState>,
    session: AuthenticatedSession,
    req: Option<Json<RegisterStartRequest>>,
) -> Result<Json<CeremonyStartResponse<CreationChallengeResponse>>, AuthError> {
    state.prune_expired_ceremonies();

    let user_uuid = Uuid::parse_str(&session.user_id)
        .map_err(|e| AuthError::Internal(format!("invalid user uuid: {e}")))?;

    let existing = state.db.list_passkeys().await?;
    let exclude_ids: Vec<CredentialID> = load_security_keys(&existing)?
        .into_iter()
        .map(|(_, sk)| sk.cred_id().clone())
        .collect();
    let exclude = (!exclude_ids.is_empty()).then_some(exclude_ids);

    let (ccr, reg_state) = state.webauthn.start_securitykey_registration(
        user_uuid,
        &session.username,
        &session.username,
        exclude,
        None,
        None,
    )?;

    let label = req
        .and_then(|Json(r)| r.label)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Security Key".to_string());

    let ceremony_id = Uuid::new_v4().to_string();
    state.pending_ceremonies.insert(
        ceremony_id.clone(),
        PendingCeremony::Register {
            state: reg_state,
            user_id: session.user_id,
            label,
            created_at: Instant::now(),
        },
    );

    Ok(Json(CeremonyStartResponse {
        ceremony_id,
        options: ccr,
    }))
}

#[derive(Deserialize)]
struct RegisterFinishRequest {
    ceremony_id: String,
    label: Option<String>,
    credential: RegisterPublicKeyCredential,
}

#[derive(Serialize)]
struct PasskeySummary {
    id: String,
    label: String,
    cred_id: String,
    created_at: i64,
}

async fn webauthn_register_finish(
    State(state): State<AppState>,
    session: AuthenticatedSession,
    Json(req): Json<RegisterFinishRequest>,
) -> Result<Json<PasskeySummary>, AuthError> {
    let PendingCeremony::Register {
        state: reg_state,
        user_id,
        label: start_label,
        ..
    } = state.take_valid_ceremony(&req.ceremony_id)?
    else {
        return Err(AuthError::BadRequest("ceremony type mismatch".to_string()));
    };

    if user_id != session.user_id {
        return Err(AuthError::Unauthorized(
            "ceremony does not belong to current session".to_string(),
        ));
    }

    let sk = state
        .webauthn
        .finish_securitykey_registration(&req.credential, &reg_state)?;

    let cred_id_bytes: &[u8] = sk.cred_id().as_ref();
    let cred_id_b64 = B64_URL.encode(cred_id_bytes);
    if state
        .db
        .list_passkeys()
        .await?
        .iter()
        .any(|p| p.cred_id == cred_id_b64)
    {
        return Err(AuthError::Conflict(
            "security key is already registered".to_string(),
        ));
    }
    let cred_json = serde_json::to_string(&sk)
        .map_err(|e| AuthError::Internal(format!("serialize passkey: {e}")))?;

    let final_label = req
        .label
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or(start_label);

    let id = Uuid::new_v4().to_string();
    state
        .db
        .insert_passkey(&id, &final_label, &cred_id_b64, &cred_json)
        .await?;

    let now = unix_now_secs();
    state
        .db
        .set_session_stepup_at(&session.session_id, Some(now))
        .await?;

    Ok(Json(PasskeySummary {
        id,
        label: final_label,
        cred_id: cred_id_b64,
        created_at: now,
    }))
}

async fn stepup_start(
    State(state): State<AppState>,
    session: AuthenticatedSession,
) -> Result<Json<CeremonyStartResponse<RequestChallengeResponse>>, AuthError> {
    state.prune_expired_ceremonies();

    let keys = load_enrolled_security_keys(&state.db).await?;

    let (rcr, auth_state) = state.webauthn.start_securitykey_authentication(&keys)?;
    let ceremony_id = Uuid::new_v4().to_string();
    state.pending_ceremonies.insert(
        ceremony_id.clone(),
        PendingCeremony::Stepup {
            state: auth_state,
            session_id: session.session_id,
            created_at: Instant::now(),
        },
    );

    Ok(Json(CeremonyStartResponse {
        ceremony_id,
        options: rcr,
    }))
}

#[derive(Serialize)]
struct StepupFinishResponse {
    stepup_ok: bool,
    valid_for_secs: i64,
}

async fn stepup_finish(
    State(state): State<AppState>,
    session: AuthenticatedSession,
    Json(req): Json<WebauthnFinishAssertionRequest>,
) -> Result<Json<StepupFinishResponse>, AuthError> {
    let PendingCeremony::Stepup {
        state: auth_state,
        session_id,
        ..
    } = state.take_valid_ceremony(&req.ceremony_id)?
    else {
        return Err(AuthError::BadRequest("ceremony type mismatch".to_string()));
    };

    if session_id != session.session_id {
        return Err(AuthError::Unauthorized(
            "ceremony does not belong to current session".to_string(),
        ));
    }

    let auth_result = state
        .webauthn
        .finish_securitykey_authentication(&req.credential, &auth_state)?;
    persist_updated_credential(&state.db, &auth_result).await?;

    let now = unix_now_secs();
    state
        .db
        .set_session_stepup_at(&session.session_id, Some(now))
        .await?;

    Ok(Json(StepupFinishResponse {
        stepup_ok: true,
        valid_for_secs: STEPUP_WINDOW_SECS,
    }))
}

#[derive(Serialize)]
struct AuthMeResponse {
    username: String,
    require_stepup: bool,
    passkey_count: i64,
    stepup_ok: bool,
}

async fn auth_me(
    State(state): State<AppState>,
    session: AuthenticatedSession,
) -> Result<Json<AuthMeResponse>, AuthError> {
    let passkey_count = state.db.count_passkeys().await?;
    let stepup_ok = verify_stepup_grant(&state, &session.session_id).await;

    Ok(Json(AuthMeResponse {
        username: session.username,
        require_stepup: state.config.require_stepup,
        passkey_count,
        stepup_ok,
    }))
}

async fn logout(State(state): State<AppState>, headers: HeaderMap) -> Result<Response, AuthError> {
    if let Some(session_id) = extract_cookie(&headers, SESSION_COOKIE_NAME) {
        state.db.delete_session(&session_id).await?;
    }
    let cookie = build_session_cookie(&state.config.rp_origin, "", 0)?;
    let mut response = Json(serde_json::json!({ "ok": true })).into_response();
    response.headers_mut().insert(SET_COOKIE, cookie);
    Ok(response)
}

async fn list_passkeys(
    State(state): State<AppState>,
    _session: AuthenticatedSession,
) -> Result<Json<Vec<PasskeyRecord>>, AuthError> {
    let rows = state.db.list_passkeys().await?;
    Ok(Json(rows))
}

async fn delete_passkey(
    State(state): State<AppState>,
    _session: AuthenticatedSession,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<serde_json::Value>, AuthError> {
    let deleted = state.db.delete_passkey(&id).await?;
    if !deleted {
        return Err(AuthError::NotFound("passkey not found".to_string()));
    }
    Ok(Json(serde_json::json!({ "deleted": true })))
}

#[derive(Deserialize)]
struct EnrollAgentRequest {
    token: String,
    ed25519_pk_b64: String,
    hostname: Option<String>,
    os: Option<String>,
}

#[derive(Serialize)]
struct EnrollAgentResponse {
    device_id: String,
    label: String,
    fingerprint: String,
}

async fn enroll_agent(
    State(state): State<AppState>,
    Json(req): Json<EnrollAgentRequest>,
) -> Result<Json<EnrollAgentResponse>, AuthError> {
    let pk_vec = B64_STD
        .decode(req.ed25519_pk_b64.trim())
        .map_err(|e| AuthError::BadRequest(format!("invalid base64 public key: {e}")))?;
    let pk_bytes: [u8; 32] = pk_vec.try_into().map_err(|v: Vec<u8>| {
        AuthError::BadRequest(format!(
            "ed25519 public key must be 32 bytes, got {}",
            v.len()
        ))
    })?;
    let fingerprint = ed25519_fingerprint(&pk_bytes);

    let hostname = req.hostname.unwrap_or_default();
    let os = req.os.unwrap_or_default();

    let device = state
        .db
        .consume_enroll_token_and_create_device(
            req.token.trim(),
            req.ed25519_pk_b64.trim(),
            &fingerprint,
            &hostname,
            &os,
        )
        .await?
        .ok_or_else(|| {
            AuthError::Unauthorized("invalid, expired, or already used token".to_string())
        })?;

    Ok(Json(EnrollAgentResponse {
        device_id: device.id,
        label: device.label,
        fingerprint: device.fingerprint,
    }))
}

#[derive(Serialize)]
struct DeviceListItem {
    id: String,
    label: String,
    ed25519_pk_b64: String,
    fingerprint: String,
    hostname: String,
    os: String,
    created_at: i64,
    last_seen_at: Option<i64>,
    online: bool,
    capabilities: Vec<String>,
    displays: Vec<DisplayInfo>,
}

async fn list_devices(
    State(state): State<AppState>,
    _session: AuthenticatedSession,
) -> Result<Json<Vec<DeviceListItem>>, AuthError> {
    let rows = state.db.list_devices().await?;
    let items = rows
        .into_iter()
        .map(|dev| {
            let runtime = state.online_devices.get(&dev.id);
            let (online, capabilities, displays) = match runtime {
                Some(entry) => (true, entry.capabilities.clone(), entry.displays.clone()),
                None => (false, Vec::new(), Vec::new()),
            };
            DeviceListItem {
                id: dev.id,
                label: dev.label,
                ed25519_pk_b64: dev.ed25519_pk_b64,
                fingerprint: dev.fingerprint,
                hostname: dev.hostname,
                os: dev.os,
                created_at: dev.created_at,
                last_seen_at: dev.last_seen_at,
                online,
                capabilities,
                displays,
            }
        })
        .collect();
    Ok(Json(items))
}
