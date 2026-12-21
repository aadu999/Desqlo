use std::collections::HashMap;
use std::convert::Infallible;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use argon2::Argon2;
use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use axum::extract::{ConnectInfo, FromRequestParts, Path as AxumPath, State};
use axum::http::header::{COOKIE, SET_COOKIE};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD as B64_STD, URL_SAFE_NO_PAD as B64_URL};
use dashmap::DashMap;
use desqlo_proto::{DisplayInfo, VerifyingKey, ed25519_fingerprint};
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
    #[error("too many requests: {0}")]
    RateLimited(String),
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
            Self::RateLimited(_) => StatusCode::TOO_MANY_REQUESTS,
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

/// Resource limits for authentication and relay state. Defaults suit production; tests may
/// shrink them on a fresh `AppState` before building routers.
#[derive(Debug, Clone)]
pub struct RuntimeLimits {
    /// Maximum number of in-flight WebAuthn ceremonies across all clients.
    pub max_pending_ceremonies: usize,
    /// Failed password logins allowed per client IP within `login_failure_window`.
    pub login_max_failures: u32,
    pub login_failure_window: Duration,
    /// Queued agent→viewer messages before a viewer is evicted as too slow.
    pub viewer_queue_capacity: usize,
    /// Queued viewer→agent messages before the viewer is closed for overrunning the agent.
    pub agent_queue_capacity: usize,
}

impl Default for RuntimeLimits {
    fn default() -> Self {
        Self {
            max_pending_ceremonies: 256,
            login_max_failures: 10,
            login_failure_window: Duration::from_secs(60),
            // The agent sends one envelope per 64px tile with at most two frames in flight;
            // two full 5K keyframes are ~7.2k tiles, so this only trips on a stalled viewer.
            viewer_queue_capacity: 8192,
            agent_queue_capacity: 1024,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct FailureWindow {
    started: Instant,
    failures: u32,
}

/// Fixed-window counter of failed password logins keyed by client IP (`None` when the peer
/// address is unknown, e.g. when the router is not served with connect info).
#[derive(Debug, Default)]
pub struct LoginRateLimiter {
    windows: Mutex<HashMap<Option<IpAddr>, FailureWindow>>,
}

impl LoginRateLimiter {
    const PRUNE_THRESHOLD: usize = 1024;

    /// Reserves one attempt for `key`, counted as a failure until [`Self::refund`] is called.
    /// Counting up front bounds concurrent Argon2 work per key. Returns `false` when the key
    /// has exhausted its failures for the current window.
    fn try_begin_attempt(&self, key: Option<IpAddr>, limits: &RuntimeLimits) -> bool {
        let mut guard = self.windows.lock().unwrap_or_else(|e| e.into_inner());
        if guard.len() >= Self::PRUNE_THRESHOLD {
            guard.retain(|_, w| w.started.elapsed() < limits.login_failure_window);
        }
        let window = guard.entry(key).or_insert(FailureWindow {
            started: Instant::now(),
            failures: 0,
        });
        if window.started.elapsed() >= limits.login_failure_window {
            *window = FailureWindow {
                started: Instant::now(),
                failures: 0,
            };
        }
        if window.failures >= limits.login_max_failures {
            return false;
        }
        window.failures += 1;
        true
    }

    /// Returns the attempt reserved by [`Self::try_begin_attempt`] after a successful login.
    fn refund(&self, key: Option<IpAddr>) {
        let mut guard = self.windows.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(window) = guard.get_mut(&key) {
            window.failures = window.failures.saturating_sub(1);
        }
    }
}

#[derive(Clone)]
pub struct AppState {
    pub(crate) routing: Option<Arc<crate::routing::Policy>>,
    pub db: Database,
    pub config: ServerConfig,
    pub webauthn: Arc<Webauthn>,
    pub pending_ceremonies: Arc<DashMap<String, PendingCeremony>>,
    pub online_devices: Arc<DashMap<String, OnlineDeviceState>>,
    pub live_agents: Arc<DashMap<String, Arc<AgentConnection>>>,
    pub limits: RuntimeLimits,
    // Serialize publication of authenticated sockets with suspension and restoration.
    pub(crate) device_admission: Arc<tokio::sync::Mutex<()>>,
    pub(crate) logouts: tokio::sync::broadcast::Sender<String>,
    pub login_limiter: Arc<LoginRateLimiter>,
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
            routing: crate::routing::Policy::load()?.map(Arc::new),
            webauthn: Arc::new(webauthn),
            pending_ceremonies: Arc::new(DashMap::new()),
            online_devices: Arc::new(DashMap::new()),
            live_agents: Arc::new(DashMap::new()),
            limits: RuntimeLimits::default(),
            device_admission: Default::default(),
            logouts: tokio::sync::broadcast::channel(128).0,
            login_limiter: Arc::new(LoginRateLimiter::default()),
        })
    }

    fn prune_expired_ceremonies(&self) {
        self.pending_ceremonies.retain(|_, v| !v.is_expired());
    }

    fn has_ceremony_capacity(&self, is_unauth: bool) -> bool {
        self.prune_expired_ceremonies();
        let count = self
            .pending_ceremonies
            .iter()
            .filter(|entry| {
                matches!(entry.value(), PendingCeremony::Authenticate { .. }) == is_unauth
            })
            .count();
        count < self.limits.max_pending_ceremonies
    }

    /// Stores a pending ceremony under a fresh ID, partitioning unauthenticated login
    /// ceremonies from authenticated register/step-up ceremonies so unauthenticated traffic
    /// cannot exhaust authenticated ceremony capacity.
    fn insert_ceremony(&self, ceremony: PendingCeremony) -> Result<String, AuthError> {
        let is_unauth = matches!(ceremony, PendingCeremony::Authenticate { .. });
        if !self.has_ceremony_capacity(is_unauth) {
            return Err(AuthError::ServiceUnavailable(
                "too many pending WebAuthn ceremonies; try again later".to_string(),
            ));
        }
        let ceremony_id = Uuid::new_v4().to_string();
        self.pending_ceremonies
            .insert(ceremony_id.clone(), ceremony);
        Ok(ceremony_id)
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

/// An [`AuthenticatedSession`] that also satisfies the WebAuthn step-up policy
/// ([`verify_stepup_grant`]); rejects with 403 otherwise.
#[derive(Debug, Clone)]
pub struct SteppedUpSession(pub AuthenticatedSession);

impl FromRequestParts<AppState> for SteppedUpSession {
    type Rejection = AuthError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let session = require_session(state, &parts.headers).await?;
        if !verify_stepup_grant(state, &session.session_id).await {
            return Err(stepup_required());
        }
        Ok(Self(session))
    }
}

pub(crate) fn stepup_required() -> AuthError {
    AuthError::Forbidden("WebAuthn step-up verification required".to_string())
}

/// Outcome of evaluating the step-up policy for a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepupStatus {
    /// Step-up is disabled or no security keys are enrolled.
    NotRequired,
    /// The session holds an unexpired step-up grant.
    Granted,
    /// Step-up is required and the session has no valid grant.
    Missing,
}

pub async fn stepup_status(state: &AppState, session_id: &str) -> StepupStatus {
    if !state.config.require_stepup {
        return StepupStatus::NotRequired;
    }

    let passkey_count = match state.db.count_passkeys().await {
        Ok(c) => c,
        Err(_) => return StepupStatus::Missing,
    };
    if passkey_count == 0 {
        return StepupStatus::NotRequired;
    }

    let now = unix_now_secs();
    let Ok(Some(session)) = state.db.get_valid_session(session_id, now).await else {
        return StepupStatus::Missing;
    };

    match session.stepup_verified_at {
        Some(ts) if now >= ts && now.saturating_sub(ts) <= STEPUP_WINDOW_SECS => {
            StepupStatus::Granted
        }
        _ => StepupStatus::Missing,
    }
}

/// Returns `true` if step-up is disabled, zero passkeys are enrolled, or the session has a
/// WebAuthn step-up verification timestamp within the last 300 seconds.
pub async fn verify_stepup_grant(state: &AppState, session_id: &str) -> bool {
    stepup_status(state, session_id).await != StepupStatus::Missing
}

/// Slides an existing step-up grant forward to now. Callers must only use this for a session
/// that was just verified as [`StepupStatus::Granted`] (or was admitted under such a grant).
pub(crate) async fn refresh_stepup_grant(state: &AppState, session_id: &str) {
    let now = unix_now_secs();
    if let Ok(Some(session)) = state.db.get_valid_session(session_id, now).await
        && session
            .stepup_verified_at
            .is_some_and(|ts| now >= ts && now.saturating_sub(ts) <= STEPUP_WINDOW_SECS)
    {
        let _ = state.db.set_session_stepup_at(session_id, Some(now)).await;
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

/// Precomputed hash used to spend equal Argon2 time on unknown usernames.
fn dummy_password_hash() -> &'static str {
    static DUMMY: OnceLock<String> = OnceLock::new();
    DUMMY.get_or_init(|| hash_password("desqlo-timing-equalizer").unwrap_or_default())
}

/// Runs Argon2 verification on the blocking pool. With `hash == None` a dummy hash is verified
/// so unknown usernames take as long as wrong passwords; the result is then always `false`.
async fn verify_password_off_runtime(password: String, hash: Option<String>) -> bool {
    tokio::task::spawn_blocking(move || match hash {
        Some(h) => verify_password(&password, &h),
        None => {
            let _ = verify_password(&password, dummy_password_hash());
            false
        }
    })
    .await
    .unwrap_or(false)
}

/// Peer IP from `ConnectInfo`, when the server is run with
/// `into_make_service_with_connect_info`.
struct ClientIp(Option<IpAddr>);

impl<S: Send + Sync> FromRequestParts<S> for ClientIp {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Ok(Self(
            parts
                .extensions
                .get::<ConnectInfo<SocketAddr>>()
                .map(|ci| ci.0.ip()),
        ))
    }
}

fn origin_is_https(rp_origin: &str) -> bool {
    match Url::parse(rp_origin.trim()) {
        Ok(url) => url.scheme() == "https",
        Err(_) => rp_origin
            .trim()
            .get(..8)
            .is_some_and(|p| p.eq_ignore_ascii_case("https://")),
    }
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
    let secure = if origin_is_https(rp_origin) {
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

/// Browser requests must use the configured public origin. Native clients do
/// not send Origin or Fetch Metadata and still need normal authentication.
pub(crate) async fn check_origin(
    State(state): State<AppState>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Result<Response, AuthError> {
    let headers = request.headers();
    let mut origins = headers.get_all(axum::http::header::ORIGIN).iter();
    let allowed = match origins.next() {
        Some(value) => {
            origins.next().is_none()
                && Url::parse(&state.config.rp_origin).is_ok_and(|url| {
                    value.as_bytes() == url.origin().ascii_serialization().as_bytes()
                })
        }
        None => {
            !headers.contains_key("sec-fetch-site")
                || (request.method() == axum::http::Method::GET
                    && request.uri().path().starts_with("/api/")
                    && headers["sec-fetch-site"] == "same-origin")
        }
    };
    if !allowed {
        return Err(AuthError::Forbidden("request origin denied".into()));
    }
    Ok(next.run(request).await)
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
        .merge(crate::tasks::routes())
        .route("/api/devices/{id}/quarantine", post(set_quarantine))
        .route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            check_origin,
        ))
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
    ClientIp(client_ip): ClientIp,
    Json(req): Json<PasswordLoginRequest>,
) -> Result<Response, AuthError> {
    if !state
        .login_limiter
        .try_begin_attempt(client_ip, &state.limits)
    {
        return Err(AuthError::RateLimited(
            "too many failed login attempts; try again later".to_string(),
        ));
    }

    let user = state.db.get_admin_by_username(&req.username).await?;
    let stored_hash = user.as_ref().map(|u| u.password_hash.clone());
    let password_ok = verify_password_off_runtime(req.password, stored_hash).await;

    let Some(user) = user.filter(|_| password_ok) else {
        return Err(AuthError::Unauthorized("invalid credentials".to_string()));
    };
    state.login_limiter.refund(client_ip);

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
    let user = match req.and_then(|Json(r)| r.username) {
        Some(username) => state.db.get_admin_by_username(&username).await?,
        None => state.db.get_primary_admin().await?,
    }
    .ok_or_else(|| AuthError::Unauthorized("admin user not initialized".to_string()))?;

    let keys = load_enrolled_security_keys(&state.db).await?;

    let (rcr, auth_state) = state.webauthn.start_securitykey_authentication(&keys)?;
    let ceremony_id = state.insert_ceremony(PendingCeremony::Authenticate {
        state: auth_state,
        user_id: user.id,
        created_at: Instant::now(),
    })?;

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
    SteppedUpSession(session): SteppedUpSession,
    req: Option<Json<RegisterStartRequest>>,
) -> Result<Json<CeremonyStartResponse<CreationChallengeResponse>>, AuthError> {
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

    let ceremony_id = state.insert_ceremony(PendingCeremony::Register {
        state: reg_state,
        user_id: session.user_id,
        label,
        created_at: Instant::now(),
    })?;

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
    SteppedUpSession(session): SteppedUpSession,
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
    let keys = load_enrolled_security_keys(&state.db).await?;

    let (rcr, auth_state) = state.webauthn.start_securitykey_authentication(&keys)?;
    let ceremony_id = state.insert_ceremony(PendingCeremony::Stepup {
        state: auth_state,
        session_id: session.session_id,
        created_at: Instant::now(),
    })?;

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
    if let Some(session_id) = extract_cookie(&headers, SESSION_COOKIE_NAME)
        && state.db.delete_session(&session_id).await?
    {
        let _ = state.logouts.send(session_id);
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
    _session: SteppedUpSession,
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
    let verifying_key = VerifyingKey::from_bytes(&pk_bytes)
        .map_err(|_| AuthError::BadRequest("invalid Ed25519 public key".to_string()))?;
    if verifying_key.is_weak() {
        return Err(AuthError::BadRequest(
            "weak (small-order) Ed25519 public key".to_string(),
        ));
    }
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
    #[serde(skip_serializing_if = "Option::is_none")]
    direct_url: Option<String>,
    reports: Vec<crate::evidence::Evidence>,
    incidents: Vec<serde_json::Value>,
    alerts: Vec<desqlo_proto::monitor::Alert>,
    test_runs: Vec<desqlo_proto::monitor::TestRun>,
    id: String,
    label: String,
    ed25519_pk_b64: String,
    fingerprint: String,
    hostname: String,
    os: String,
    created_at: i64,
    last_seen_at: Option<i64>,
    quarantined: bool,
    access_revision: i64,
    online: bool,
    capabilities: Vec<String>,
    displays: Vec<DisplayInfo>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct QuarantineChange {
    fingerprint: String,
    access_revision: i64,
    quarantined: bool,
}

async fn set_quarantine(
    State(state): State<AppState>,
    _owner: SteppedUpSession,
    AxumPath(id): AxumPath<String>,
    Json(change): Json<QuarantineChange>,
) -> Result<StatusCode, AuthError> {
    let _admission = state.device_admission.lock().await;
    if !state
        .db
        .set_quarantine(
            &id,
            &change.fingerprint,
            change.access_revision,
            change.quarantined,
        )
        .await?
    {
        return Err(AuthError::Conflict(
            "Device key or access changed. Refresh and verify again.".into(),
        ));
    }
    if change.quarantined {
        crate::relay::quarantine_key(&state, &change.fingerprint);
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn list_devices(
    State(state): State<AppState>,
    _session: AuthenticatedSession,
) -> Result<Json<Vec<DeviceListItem>>, AuthError> {
    let rows = state.db.list_devices().await?;
    let cleared_ids = crate::evidence::cleared_failures(&state.db)
        .await
        .map_err(DbError::from)?;
    let receipts: Vec<(String, Option<i64>)> =
        sqlx::query_as("SELECT report_id,received FROM report_receipts WHERE current=1")
            .fetch_all(state.db.pool())
            .await
            .map_err(DbError::from)?;
    let receipts: HashMap<_, _> = receipts.into_iter().collect();
    let history = sqlx::query_as::<_,(String,String,i64,Option<i64>,Option<String>)>(
        "SELECT i.device_id,i.alert,i.opened,i.cleared,s.failure FROM fleet_incidents i LEFT JOIN incident_sources s ON (s.device,s.alert,s.opened)=(i.device_id,i.alert,i.opened) ORDER BY i.opened DESC,i.rowid DESC"
    ).fetch_all(state.db.pool()).await.map_err(DbError::from)?;
    let mut incidents = HashMap::<String, Vec<_>>::new();
    for (device, raw, opened, cleared, failure) in history {
        let failure =
            failure.and_then(|s| serde_json::from_str::<crate::evidence::Evidence>(&s).ok());
        if let Ok(alert) = serde_json::from_str::<desqlo_proto::monitor::Alert>(&raw) {
            incidents
                .entry(device)
                .or_default()
                .push(serde_json::json!({"alert":alert,"opened":opened,"cleared":cleared,"failure":failure}));
        }
    }
    let items = rows
        .into_iter()
        .map(|dev| {
            let runtime = state.online_devices.get(&dev.id);
            let (online, capabilities, displays) = match runtime {
                Some(entry) => (true, entry.capabilities.clone(), entry.displays.clone()),
                None => (false, Vec::new(), Vec::new()),
            };
            let test_runs = dev
                .summary
                .as_deref()
                .and_then(desqlo_proto::monitor::parse_runs)
                .unwrap_or_default();
            let alerts = desqlo_proto::monitor::evaluate(
                online,
                dev.quarantined,
                dev.last_seen_at,
                &test_runs,
                unix_now_secs(),
            );
            DeviceListItem {
                direct_url: if online
                    && !dev.quarantined
                    && capabilities.iter().any(|c| c == "observer")
                {
                    crate::downlinks::configured()
                        .by_key
                        .get(&dev.fingerprint)
                        .cloned()
                } else {
                    None
                },
                reports: test_runs
                    .iter()
                    .map(|run| {
                        let report_id = crate::evidence::identify(&dev.id, run);
                        crate::evidence::Evidence {
                            received_at: receipts.get(&report_id).copied().flatten(),
                            report_id,
                            run: run.clone(),
                        }
                    })
                    .collect(),
                incidents: incidents.remove(&dev.id).unwrap_or_default(),
                alerts: crate::evidence::current_alerts(&dev.id, &test_runs, &cleared_ids, alerts),
                test_runs,
                id: dev.id,
                label: dev.label,
                ed25519_pk_b64: dev.ed25519_pk_b64,
                fingerprint: dev.fingerprint,
                hostname: dev.hostname,
                os: dev.os,
                created_at: dev.created_at,
                last_seen_at: dev.last_seen_at,
                quarantined: dev.quarantined,
                access_revision: dev.access_revision,
                online: online && !dev.quarantined,
                capabilities,
                displays,
            }
        })
        .collect();
    Ok(Json(items))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::SocketAddr;
    use tempfile::TempDir;

    #[tokio::test]
    async fn unauth_login_ceremonies_do_not_starve_authenticated_ceremonies() {
        let dir = TempDir::new().unwrap();
        let db = Database::open(&dir.path().join("desqlo.db")).await.unwrap();
        let mut state = AppState::new(
            db,
            ServerConfig {
                listen_addr: "127.0.0.1:0".parse::<SocketAddr>().unwrap(),
                db_path: dir.path().join("desqlo.db"),
                rp_id: "localhost".to_string(),
                rp_origin: "http://localhost:8090".to_string(),
                require_stepup: true,
            },
        )
        .unwrap();
        state.limits.max_pending_ceremonies = 2;

        let uid = Uuid::new_v4();
        for i in 0..2 {
            let (_, reg_state) = state
                .webauthn
                .start_securitykey_registration(uid, "admin", "admin", None, None, None)
                .unwrap();
            state
                .insert_ceremony(PendingCeremony::Register {
                    state: reg_state,
                    user_id: uid.to_string(),
                    label: format!("Key {i}"),
                    created_at: Instant::now(),
                })
                .unwrap();
        }

        // Authenticated quota is now full, while unauthenticated login quota remains available.
        assert!(!state.has_ceremony_capacity(false));
        assert!(state.has_ceremony_capacity(true));

        let (_, overflow) = state
            .webauthn
            .start_securitykey_registration(uid, "admin", "admin", None, None, None)
            .unwrap();
        let err = state
            .insert_ceremony(PendingCeremony::Register {
                state: overflow,
                user_id: uid.to_string(),
                label: "Overflow".to_string(),
                created_at: Instant::now(),
            })
            .unwrap_err();
        assert!(matches!(err, AuthError::ServiceUnavailable(_)), "{err}");
    }
}
