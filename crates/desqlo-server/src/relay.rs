use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::extract::ws::{CloseFrame, Message, Utf8Bytes, WebSocket, WebSocketUpgrade};
use axum::extract::{Path as AxumPath, State};
use axum::http::{HeaderValue, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64_STD;
use desqlo_proto::{
    BINARY_ENVELOPE_MAGIC, EncryptedEnvelope, RelayWireMsg, VerifyingKey, decode_binary_envelope,
    encode_binary_envelope, verify_challenge,
};
use futures_util::stream::SplitSink;
use futures_util::{SinkExt, StreamExt};
use rust_embed::RustEmbed;
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::{mpsc, oneshot, watch};
use uuid::Uuid;

use crate::auth::{
    AppState, AuthError, AuthenticatedSession, OnlineDeviceState, StepupStatus, build_auth_router,
    refresh_stepup_grant, stepup_required, stepup_status,
};
use crate::db::unix_now_secs;

const AGENT_AUTH_TIMEOUT: Duration = Duration::from_secs(15);
/// Upper bound on flushing a final notice and/or close frame to a peer being dropped.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(2);
/// Upper bound on delivering a deferred `SessionClosed` to an agent whose queue was full.
const AGENT_NOTICE_TIMEOUT: Duration = Duration::from_secs(10);
/// The binary envelope stores the session ID behind a `u8` length prefix.
const MAX_SESSION_ID_LEN: usize = 255;
/// Distinct sessions a single viewer connection may open (IDs are never reused).
const MAX_SESSIONS_PER_VIEWER: usize = 64;

const CLOSE_GOING_AWAY: u16 = 1001;
const CLOSE_POLICY: u16 = 1008;
const CLOSE_TRY_AGAIN_LATER: u16 = 1013;

#[derive(RustEmbed)]
#[folder = "../../web"]
struct WebAssets;

/// Out-of-band instruction to a viewer task. It travels separately from the bounded data
/// queue so that a full queue can never delay or block eviction.
#[derive(Debug)]
enum ViewerEviction {
    Takeover(String),
    Close {
        session_id: Option<String>,
        reason: String,
        code: u16,
    },
}

struct ActiveViewer {
    viewer_id: Uuid,
    tx: mpsc::Sender<RelayWireMsg>,
    evict_tx: oneshot::Sender<ViewerEviction>,
    session_id: Option<String>,
    /// Every session ID this connection has opened; IDs are never re-adopted.
    used_sessions: HashSet<String>,
}

impl ActiveViewer {
    fn evict(self, eviction: ViewerEviction) {
        let _ = self.evict_tx.send(eviction);
    }
}

/// Why a viewer connection must stop after one of its messages.
#[derive(Debug)]
enum ViewerFault {
    /// The viewer is no longer the active viewer (taken over or evicted).
    Inactive,
    /// The viewer violated the relay protocol.
    Policy(&'static str),
    /// The agent's inbound queue is full.
    AgentBusy,
    /// The agent connection is gone.
    AgentGone,
}

impl<T> From<TrySendError<T>> for ViewerFault {
    fn from(err: TrySendError<T>) -> Self {
        match err {
            TrySendError::Full(_) => Self::AgentBusy,
            TrySendError::Closed(_) => Self::AgentGone,
        }
    }
}

fn validate_session_id(session_id: &str) -> Result<(), ViewerFault> {
    if session_id.is_empty() || session_id.len() > MAX_SESSION_ID_LEN {
        return Err(ViewerFault::Policy("invalid session_id"));
    }
    Ok(())
}

fn wire_session_id(msg: &RelayWireMsg) -> Option<&str> {
    match msg {
        RelayWireMsg::OpenSession { session_id, .. }
        | RelayWireMsg::HandshakeAck { session_id, .. }
        | RelayWireMsg::RelayEnvelope { session_id, .. }
        | RelayWireMsg::SessionClosed { session_id, .. } => Some(session_id),
        _ => None,
    }
}

/// Live authenticated desktop agent connection tracked by `AppState::live_agents`.
///
/// All methods are non-blocking: relay loops never wait on another peer's queue.
pub struct AgentConnection {
    pub conn_id: Uuid,
    fingerprint: String,
    pub to_agent: mpsc::Sender<RelayWireMsg>,
    active_viewer: Mutex<Option<ActiveViewer>>,
    shutdown_tx: watch::Sender<bool>,
}

impl AgentConnection {
    fn new(conn_id: Uuid, fingerprint: String, to_agent: mpsc::Sender<RelayWireMsg>) -> Self {
        let (shutdown_tx, _) = watch::channel(false);
        Self {
            conn_id,
            fingerprint,
            to_agent,
            active_viewer: Mutex::new(None),
            shutdown_tx,
        }
    }

    fn subscribe_shutdown(&self) -> watch::Receiver<bool> {
        self.shutdown_tx.subscribe()
    }

    fn signal_shutdown(&self) {
        let _ = self.shutdown_tx.send(true);
    }

    fn lock_viewer(&self) -> std::sync::MutexGuard<'_, Option<ActiveViewer>> {
        self.active_viewer.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Registers a new viewer and returns the displaced one, if any.
    fn replace_viewer(
        &self,
        viewer_id: Uuid,
        tx: mpsc::Sender<RelayWireMsg>,
        evict_tx: oneshot::Sender<ViewerEviction>,
    ) -> Option<ActiveViewer> {
        let mut current = self.lock_viewer();
        if *self.shutdown_tx.borrow() {
            return None; // dropping evict_tx also terminates a racing upgrade
        }
        current.replace(ActiveViewer {
            viewer_id,
            tx,
            evict_tx,
            session_id: None,
            used_sessions: HashSet::new(),
        })
    }

    /// Queues `SessionClosed` for the agent without blocking the caller. If the agent queue is
    /// full, delivery is retried from a detached task for a bounded time.
    fn notify_agent_session_closed(&self, session_id: String, reason: &str) {
        let msg = RelayWireMsg::SessionClosed {
            session_id,
            reason: reason.to_string(),
        };
        if let Err(TrySendError::Full(msg)) = self.to_agent.try_send(msg) {
            let tx = self.to_agent.clone();
            tokio::spawn(async move {
                let _ = tokio::time::timeout(AGENT_NOTICE_TIMEOUT, tx.send(msg)).await;
            });
        }
    }

    /// Handles a viewer `OpenSession`. A previously open session is closed at the agent first,
    /// and session IDs may never be reused on the same viewer connection.
    fn open_viewer_session(
        &self,
        viewer_id: Uuid,
        session_id: String,
        viewer_eph_pk: [u8; 32],
        session_nonce: [u8; 16],
    ) -> Result<(), ViewerFault> {
        let mut guard = self.lock_viewer();
        let viewer = match guard.as_mut() {
            Some(v) if v.viewer_id == viewer_id => v,
            _ => return Err(ViewerFault::Inactive),
        };
        if viewer.used_sessions.contains(&session_id) {
            return Err(ViewerFault::Policy("session_id reused"));
        }
        if viewer.used_sessions.len() >= MAX_SESSIONS_PER_VIEWER {
            return Err(ViewerFault::Policy("too many sessions"));
        }

        if let Some(old) = viewer.session_id.take() {
            let closed = RelayWireMsg::SessionClosed {
                session_id: old.clone(),
                reason: "superseded by new session".to_string(),
            };
            if let Err(err) = self.to_agent.try_send(closed) {
                // Keep the old session recorded so disconnect cleanup still closes it.
                viewer.session_id = Some(old);
                return Err(err.into());
            }
        }

        viewer.used_sessions.insert(session_id.clone());
        viewer.session_id = Some(session_id.clone());
        self.to_agent.try_send(RelayWireMsg::OpenSession {
            session_id,
            viewer_eph_pk,
            session_nonce,
        })?;
        Ok(())
    }

    /// Forwards a viewer envelope only if it belongs to the viewer's currently open session.
    /// Envelopes for unopened, closed, superseded, or foreign sessions are dropped (they can
    /// legitimately race an agent-initiated close), and never re-adopt a session.
    fn forward_viewer_envelope(
        &self,
        viewer_id: Uuid,
        session_id: String,
        envelope: EncryptedEnvelope,
    ) -> Result<(), ViewerFault> {
        let guard = self.lock_viewer();
        let viewer = match guard.as_ref() {
            Some(v) if v.viewer_id == viewer_id => v,
            _ => return Err(ViewerFault::Inactive),
        };
        if viewer.session_id.as_deref() != Some(session_id.as_str()) {
            return Ok(());
        }
        self.to_agent.try_send(RelayWireMsg::RelayEnvelope {
            session_id,
            envelope,
        })?;
        Ok(())
    }

    /// Handles a viewer `SessionClosed` for its current session; other IDs are ignored.
    fn close_viewer_session(
        &self,
        viewer_id: Uuid,
        session_id: String,
        reason: String,
    ) -> Result<(), ViewerFault> {
        {
            let mut guard = self.lock_viewer();
            let viewer = match guard.as_mut() {
                Some(v) if v.viewer_id == viewer_id => v,
                _ => return Err(ViewerFault::Inactive),
            };
            if viewer.session_id.as_deref() != Some(session_id.as_str()) {
                return Ok(());
            }
            viewer.session_id = None;
        }
        self.notify_agent_session_closed(session_id, &reason);
        Ok(())
    }

    /// Removes the viewer if `viewer_id` is still active and returns its open `session_id`.
    fn remove_viewer_if_active(&self, viewer_id: Uuid) -> Option<String> {
        let mut guard = self.lock_viewer();
        if guard.as_ref().map(|v| v.viewer_id) == Some(viewer_id) {
            return guard.take().and_then(|v| v.session_id);
        }
        None
    }

    /// Routes an agent message to the viewer that owns its session (dropping it otherwise).
    /// Never waits: if the viewer's queue is full the viewer is evicted, and the session ID the
    /// agent must now consider closed is returned.
    fn forward_to_viewer(&self, msg: RelayWireMsg) -> Option<String> {
        let ends_session = matches!(msg, RelayWireMsg::SessionClosed { .. });
        let mut guard = self.lock_viewer();
        let viewer = guard.as_mut()?;
        let owned =
            wire_session_id(&msg).is_some_and(|sid| viewer.session_id.as_deref() == Some(sid));
        if !owned {
            return None;
        }
        let closed_by_agent = if ends_session {
            viewer.session_id.take()
        } else {
            None
        };

        match viewer.tx.try_send(msg) {
            Ok(()) | Err(TrySendError::Closed(_)) => None,
            Err(TrySendError::Full(_)) => {
                let evicted = guard.take()?;
                let still_open = evicted.session_id.clone();
                evicted.evict(ViewerEviction::Close {
                    session_id: still_open.clone().or(closed_by_agent),
                    reason: "viewer too slow".to_string(),
                    code: CLOSE_TRY_AGAIN_LATER,
                });
                still_open
            }
        }
    }

    fn close_active_viewer(&self, reason: &str) {
        let prev = self.lock_viewer().take();
        if let Some(viewer) = prev {
            let session_id = viewer.session_id.clone();
            viewer.evict(ViewerEviction::Close {
                session_id,
                reason: reason.to_string(),
                code: CLOSE_GOING_AWAY,
            });
        }
    }
}

/// Builds the WebSocket relay router (`/ws/agent` and `/ws/viewer/{device_id}`).
pub fn build_relay_router(state: AppState) -> Router {
    Router::new()
        .route("/ws/agent", get(ws_agent_handler))
        .route("/ws/viewer/{device_id}", get(ws_viewer_handler))
        .route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            crate::auth::check_origin,
        ))
        .with_state(state)
}

/// Combines authentication/API routes, WebSocket relay routes, and embedded static web assets.
pub fn build_app_router(state: AppState) -> Router {
    Router::new()
        .merge(build_auth_router(state.clone()))
        .merge(build_relay_router(state))
        .fallback(serve_embedded_asset)
}

async fn ws_agent_handler(State(state): State<AppState>, ws: WebSocketUpgrade) -> Response {
    ws.on_upgrade(move |socket| handle_agent_socket(state, socket))
}

async fn ws_viewer_handler(
    State(state): State<AppState>,
    AxumPath(device_id): AxumPath<String>,
    session: AuthenticatedSession,
    ws: WebSocketUpgrade,
) -> Result<Response, AuthError> {
    let stepup = stepup_status(&state, &session.session_id).await;
    if stepup == StepupStatus::Missing {
        return Err(stepup_required());
    }

    match state.db.get_device(&device_id).await? {
        None => return Err(AuthError::NotFound("device not found".into())),
        Some(device) if device.quarantined => {
            return Err(AuthError::Forbidden("device quarantined".into()));
        }
        _ => {}
    }

    let agent_conn = state
        .live_agents
        .get(&device_id)
        .map(|entry| entry.value().clone())
        .ok_or_else(|| AuthError::ServiceUnavailable("device agent is offline".to_string()))?;

    // Sliding step-up: a viewer admitted under a valid grant extends it on connect and again
    // when the connection ends, so brief reconnects during long sessions don't re-prompt.
    let sid = session.session_id;
    let logouts = state.logouts.subscribe();
    // Close the gap between cookie extraction and subscribing to logout.
    if state
        .db
        .get_valid_session(&sid, unix_now_secs())
        .await?
        .is_none()
    {
        return Err(AuthError::Unauthorized("session expired".into()));
    }
    if stepup == StepupStatus::Granted {
        refresh_stepup_grant(&state, &sid).await;
    }

    Ok(ws
        .max_frame_size(1024 * 1024)
        .max_message_size(1024 * 1024)
        .on_upgrade(move |socket| async move {
            let revoked = wait_for_revocation(&state, &sid, logouts);
            handle_viewer_socket(
                agent_conn,
                socket,
                state.limits.viewer_queue_capacity,
                revoked,
            )
            .await;
            if stepup == StepupStatus::Granted {
                refresh_stepup_grant(&state, &sid).await;
            }
        }))
}

/// Check absolute expiry and out-of-process revocations even on idle sockets.
/// A missed logout event or unavailable database must fail closed.
async fn wait_for_revocation(
    state: &AppState,
    sid: &str,
    mut logouts: tokio::sync::broadcast::Receiver<String>,
) {
    let mut checks = tokio::time::interval(Duration::from_secs(1));
    loop {
        tokio::select! {
            result = logouts.recv() => match result {
                Ok(id) if id != sid => continue,
                _ => return,
            },
            _ = checks.tick() => {
                let valid = state.db.get_valid_session(sid, unix_now_secs());
                if !matches!(tokio::time::timeout(Duration::from_secs(1), valid).await, Ok(Ok(Some(_)))) {
                    return;
                }
            }
        }
    }
}

/// Serializes a relay message into a WebSocket frame, or `None` if it cannot be represented
/// (e.g. a `session_id` longer than the binary envelope allows).
fn encode_wire_msg(msg: &RelayWireMsg) -> Option<Message> {
    if let RelayWireMsg::RelayEnvelope {
        session_id,
        envelope,
    } = msg
    {
        let bytes = encode_binary_envelope(session_id, envelope).ok()?;
        return Some(Message::Binary(bytes.into()));
    }
    let json = serde_json::to_string(msg).ok()?;
    Some(Message::Text(json.into()))
}

/// Sends `msg`, dropping it if it cannot be encoded so one malformed message never tears down
/// the connection. Fails only when the socket itself fails.
async fn send_wire_msg(
    ws_tx: &mut SplitSink<WebSocket, Message>,
    msg: &RelayWireMsg,
) -> Result<(), ()> {
    match encode_wire_msg(msg) {
        Some(frame) => ws_tx.send(frame).await.map_err(|_| ()),
        None => Ok(()),
    }
}

fn decode_wire_msg(msg: Message) -> Result<Option<RelayWireMsg>, ()> {
    match msg {
        Message::Text(txt) => serde_json::from_str::<RelayWireMsg>(&txt)
            .map(Some)
            .map_err(|_| ()),
        Message::Binary(bin) if bin.first() == Some(&BINARY_ENVELOPE_MAGIC) => {
            let (session_id, envelope) = decode_binary_envelope(&bin).map_err(|_| ())?;
            Ok(Some(RelayWireMsg::RelayEnvelope {
                session_id,
                envelope,
            }))
        }
        Message::Binary(bin) => serde_json::from_slice::<RelayWireMsg>(&bin)
            .map(Some)
            .map_err(|_| ()),
        Message::Ping(_) | Message::Pong(_) => Ok(None),
        Message::Close(_) => Err(()),
    }
}

/// Sends a close frame, bounded so a stalled peer can't pin the calling task.
async fn close_with_reason(
    ws_tx: &mut SplitSink<WebSocket, Message>,
    code: u16,
    reason: impl Into<Utf8Bytes>,
) {
    let frame = Message::Close(Some(CloseFrame {
        code,
        reason: reason.into(),
    }));
    let _ = tokio::time::timeout(CLOSE_TIMEOUT, ws_tx.send(frame)).await;
}

async fn authenticate_agent(
    state: &AppState,
    ws_tx: &mut SplitSink<WebSocket, Message>,
    ws_rx: &mut futures_util::stream::SplitStream<WebSocket>,
) -> Option<(String, OnlineDeviceState)> {
    let mut nonce = [0u8; 32];
    if getrandom::fill(&mut nonce).is_err() {
        close_with_reason(ws_tx, 1011, "entropy failure").await;
        return None;
    }

    if send_wire_msg(ws_tx, &RelayWireMsg::AgentAuthChallenge { nonce })
        .await
        .is_err()
    {
        return None;
    }

    let auth_msg = tokio::time::timeout(AGENT_AUTH_TIMEOUT, async {
        while let Some(item) = ws_rx.next().await {
            match item {
                Ok(Message::Ping(payload)) => {
                    if ws_tx.send(Message::Pong(payload)).await.is_err() {
                        return None;
                    }
                }
                Ok(Message::Pong(_)) => {}
                Ok(msg) => match decode_wire_msg(msg) {
                    Ok(Some(wire)) => return Some(wire),
                    Ok(None) => {}
                    Err(()) => return None,
                },
                Err(_) => return None,
            }
        }
        None
    })
    .await
    .ok()
    .flatten();

    let Some(RelayWireMsg::AgentAuthResponse {
        device_id,
        signature,
        capabilities,
        hostname: _,
        os: _,
        displays,
    }) = auth_msg
    else {
        close_with_reason(ws_tx, 4001, "expected AgentAuthResponse").await;
        return None;
    };

    let Ok(Some(device)) = state.db.get_device(&device_id).await else {
        close_with_reason(ws_tx, 4001, "unknown device").await;
        return None;
    };

    let Ok(pk_vec) = B64_STD.decode(device.ed25519_pk_b64.trim()) else {
        close_with_reason(ws_tx, 1011, "corrupt device public key").await;
        return None;
    };
    let Ok(pk_bytes) = <[u8; 32]>::try_from(pk_vec) else {
        close_with_reason(ws_tx, 1011, "invalid device public key length").await;
        return None;
    };
    let Ok(verifying_key) = VerifyingKey::from_bytes(&pk_bytes) else {
        close_with_reason(ws_tx, 1011, "invalid Ed25519 public key").await;
        return None;
    };

    if verify_challenge(&verifying_key, &nonce, &signature).is_err() {
        close_with_reason(ws_tx, 4001, "invalid challenge signature").await;
        return None;
    }

    let _ = state
        .db
        .touch_device_seen(&device_id, unix_now_secs())
        .await;

    Some((
        device_id,
        OnlineDeviceState {
            capabilities,
            displays,
        },
    ))
}

pub(crate) fn quarantine_key(state: &AppState, fingerprint: &str) {
    let ids: Vec<_> = state
        .live_agents
        .iter()
        .filter(|entry| entry.fingerprint == fingerprint)
        .map(|entry| entry.key().clone())
        .collect();
    for id in ids {
        if let Some((_, conn)) = state.live_agents.remove(&id) {
            conn.signal_shutdown();
            conn.close_active_viewer("device quarantined");
            state.online_devices.remove(&id);
        }
    }
}

async fn handle_agent_socket(state: AppState, socket: WebSocket) {
    let (mut ws_tx, mut ws_rx) = socket.split();

    let Some((device_id, initial_status)) =
        authenticate_agent(&state, &mut ws_tx, &mut ws_rx).await
    else {
        return;
    };

    let conn_id = Uuid::new_v4();
    let (to_agent_tx, mut to_agent_rx) =
        mpsc::channel::<RelayWireMsg>(state.limits.agent_queue_capacity);
    let admission = state.device_admission.lock().await;
    let Ok(Some(device)) = state.db.get_device(&device_id).await else {
        return;
    };
    if device.quarantined {
        drop(admission);
        close_with_reason(&mut ws_tx, CLOSE_POLICY, "device quarantined").await;
        return;
    }
    let conn = Arc::new(AgentConnection::new(
        conn_id,
        device.fingerprint,
        to_agent_tx,
    ));
    let mut shutdown_rx = conn.subscribe_shutdown();

    if let Some(old_conn) = state.live_agents.insert(device_id.clone(), conn.clone()) {
        old_conn.close_active_viewer("agent reconnected");
        old_conn.signal_shutdown();
    }
    state
        .online_devices
        .insert(device_id.clone(), initial_status);
    drop(admission);
    let mut last_report: Option<std::time::Instant> = None;
    let mut seen = std::time::Instant::now();

    loop {
        tokio::select! {
            biased;
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    close_with_reason(&mut ws_tx, 4000, "device access ended").await;
                    break;
                }
            }
            outbound = to_agent_rx.recv() => {
                let Some(msg) = outbound else {
                    break;
                };
                tokio::select! {
                    biased;
                    _ = shutdown_rx.changed() => break,
                    result = send_wire_msg(&mut ws_tx, &msg) => if result.is_err() {break;}
                }
            }
            inbound = ws_rx.next() => {
                match inbound {
                    Some(Ok(Message::Ping(payload))) => {
                        if ws_tx.send(Message::Pong(payload)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Pong(_))) => {}
                    Some(Ok(msg)) => {
                        let wire = match decode_wire_msg(msg) {
                            Ok(Some(w)) => w,
                            Ok(None) => continue,
                            Err(()) => break,
                        };
                        match wire {
                            RelayWireMsg::TestReport { summary } => {
                                if last_report.is_some_and(|at| at.elapsed() < Duration::from_secs(4)) {
                                    continue;
                                }
                                last_report = Some(std::time::Instant::now());
                                let Some(runs) = desqlo_proto::monitor::parse_runs(&summary) else { continue };
                                if runs.iter().any(|r| r.finished_at > unix_now_secs()+300) { continue; }
                                let _guard = state.device_admission.lock().await;
                                if !state.live_agents.get(&device_id).is_some_and(|c| c.conn_id == conn_id) {
                                    break;
                                }
                                if sqlx::query("INSERT INTO test_reports(device_id,summary) VALUES (?,?) ON CONFLICT(device_id) DO UPDATE SET summary=excluded.summary")
                                    .bind(&device_id).bind(summary).execute(state.db.pool()).await.is_err() {
                                    eprintln!("Failed to save test report");
                                    break;
                                }
                            }
                            RelayWireMsg::AgentStatusUpdate { capabilities, displays } => {
                                if state
                                    .live_agents
                                    .get(&device_id)
                                    .is_some_and(|c| c.conn_id == conn_id)
                                {
                                    state.online_devices.insert(
                                        device_id.clone(),
                                        OnlineDeviceState { capabilities, displays },
                                    );
                                    let _ = state.db.touch_device_seen(&device_id, unix_now_secs()).await;
                                }
                            }
                            RelayWireMsg::HandshakeAck { .. }
                            | RelayWireMsg::RelayEnvelope { .. }
                            | RelayWireMsg::SessionClosed { .. } => {
                                if let Some(evicted_sid) = conn.forward_to_viewer(wire) {
                                    let closed = RelayWireMsg::SessionClosed {
                                        session_id: evicted_sid,
                                        reason: "viewer too slow".to_string(),
                                    };
                                    if send_wire_msg(&mut ws_tx, &closed).await.is_err() {
                                        break;
                                    }
                                }
                            }
                            RelayWireMsg::Ping => {
                                if seen.elapsed() >= Duration::from_secs(10) {
                                    let _ = state.db.touch_device_seen(&device_id,unix_now_secs()).await;
                                    seen = std::time::Instant::now();
                                }
                                if send_wire_msg(&mut ws_tx, &RelayWireMsg::Pong).await.is_err() {
                                    break;
                                }
                            }
                            RelayWireMsg::Pong => {
                                let _ = state.db.touch_device_seen(&device_id, unix_now_secs()).await;
                            }
                            RelayWireMsg::AgentAuthChallenge { .. }
                            | RelayWireMsg::AgentAuthResponse { .. }
                            | RelayWireMsg::OpenSession { .. }
                            | RelayWireMsg::TakeoverNotice { .. } => {}
                        }
                    }
                    Some(Err(_)) | None => break,
                }
            }
        }
    }

    let _admission = state.device_admission.lock().await;
    let removed = state
        .live_agents
        .remove_if(&device_id, |_, current| current.conn_id == conn_id);
    if removed.is_some() {
        state.online_devices.remove(&device_id);
    }
    conn.close_active_viewer("agent disconnected");
}

/// Applies one viewer message to the relay. Returns a direct reply for the viewer, if any.
fn handle_viewer_wire(
    conn: &AgentConnection,
    viewer_id: Uuid,
    wire: RelayWireMsg,
) -> Result<Option<RelayWireMsg>, ViewerFault> {
    match wire {
        RelayWireMsg::OpenSession {
            session_id,
            viewer_eph_pk,
            session_nonce,
        } => {
            validate_session_id(&session_id)?;
            conn.open_viewer_session(viewer_id, session_id, viewer_eph_pk, session_nonce)?;
        }
        RelayWireMsg::RelayEnvelope {
            session_id,
            envelope,
        } => {
            validate_session_id(&session_id)?;
            conn.forward_viewer_envelope(viewer_id, session_id, envelope)?;
        }
        RelayWireMsg::SessionClosed { session_id, reason } => {
            validate_session_id(&session_id)?;
            conn.close_viewer_session(viewer_id, session_id, reason)?;
        }
        RelayWireMsg::Ping => return Ok(Some(RelayWireMsg::Pong)),
        RelayWireMsg::Pong
        | RelayWireMsg::AgentAuthChallenge { .. }
        | RelayWireMsg::AgentAuthResponse { .. }
        | RelayWireMsg::TestReport { .. }
        | RelayWireMsg::AgentStatusUpdate { .. }
        | RelayWireMsg::HandshakeAck { .. }
        | RelayWireMsg::TakeoverNotice { .. } => {}
    }
    Ok(None)
}

/// Sends the eviction notice and close frame, bounded so a stalled viewer can't pin the task.
async fn deliver_eviction(ws_tx: &mut SplitSink<WebSocket, Message>, eviction: ViewerEviction) {
    let _ = tokio::time::timeout(CLOSE_TIMEOUT, async {
        match eviction {
            ViewerEviction::Takeover(reason) => {
                let _ = send_wire_msg(ws_tx, &RelayWireMsg::TakeoverNotice { reason }).await;
                close_with_reason(ws_tx, 4000, "viewer replaced").await;
            }
            ViewerEviction::Close {
                session_id,
                reason,
                code,
            } => {
                if let Some(sid) = session_id {
                    let closed = RelayWireMsg::SessionClosed {
                        session_id: sid,
                        reason: reason.clone(),
                    };
                    let _ = send_wire_msg(ws_tx, &closed).await;
                }
                close_with_reason(ws_tx, code, reason).await;
            }
        }
    })
    .await;
}

enum ViewerStep {
    Evicted(Option<ViewerEviction>),
    Outbound(Option<RelayWireMsg>),
    Inbound(Option<Result<Message, axum::Error>>),
}

async fn handle_viewer_socket(
    agent_conn: Arc<AgentConnection>,
    socket: WebSocket,
    queue_capacity: usize,
    revoked: impl Future<Output = ()>,
) {
    let (mut ws_tx, mut ws_rx) = socket.split();
    let viewer_id = Uuid::new_v4();
    let (to_viewer_tx, mut to_viewer_rx) = mpsc::channel::<RelayWireMsg>(queue_capacity);
    let (evict_tx, mut evict_rx) = oneshot::channel::<ViewerEviction>();

    if let Some(prev) = agent_conn.replace_viewer(viewer_id, to_viewer_tx, evict_tx) {
        let prev_session_id = prev.session_id.clone();
        prev.evict(ViewerEviction::Takeover(
            "replaced by newer viewer".to_string(),
        ));
        if let Some(old_sid) = prev_session_id {
            agent_conn.notify_agent_session_closed(old_sid, "viewer replaced");
        }
    }

    // Race the entire pump so a stalled send cannot delay session teardown.
    let pump = async {
        loop {
            // `evict_rx` is polled at most until it first completes; every path that observes it
            // breaks out of the loop.
            let step = tokio::select! {
                biased;
                eviction = &mut evict_rx => ViewerStep::Evicted(eviction.ok()),
                outbound = to_viewer_rx.recv() => ViewerStep::Outbound(outbound),
                inbound = ws_rx.next() => ViewerStep::Inbound(inbound),
            };

            match step {
                ViewerStep::Evicted(eviction) => {
                    if let Some(eviction) = eviction {
                        deliver_eviction(&mut ws_tx, eviction).await;
                    }
                    break;
                }
                ViewerStep::Outbound(None) => break,
                ViewerStep::Outbound(Some(msg)) => {
                    // A stalled viewer socket must still observe eviction promptly.
                    let interrupted = tokio::select! {
                        biased;
                        eviction = &mut evict_rx => Some(eviction.ok()),
                        sent = send_wire_msg(&mut ws_tx, &msg) => {
                            if sent.is_err() {
                                break;
                            }
                            None
                        }
                    };
                    if let Some(eviction) = interrupted {
                        if let Some(eviction) = eviction {
                            deliver_eviction(&mut ws_tx, eviction).await;
                        }
                        break;
                    }
                }
                ViewerStep::Inbound(inbound) => match inbound {
                    Some(Ok(Message::Ping(payload))) => {
                        if ws_tx.send(Message::Pong(payload)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Pong(_))) => {}
                    Some(Ok(msg)) => {
                        let wire = match decode_wire_msg(msg) {
                            Ok(Some(w)) => w,
                            Ok(None) => continue,
                            Err(()) => break,
                        };
                        match handle_viewer_wire(&agent_conn, viewer_id, wire) {
                            Ok(None) => {}
                            Ok(Some(reply)) => {
                                if send_wire_msg(&mut ws_tx, &reply).await.is_err() {
                                    break;
                                }
                            }
                            Err(ViewerFault::Inactive) => {
                                if let Ok(eviction) = evict_rx.try_recv() {
                                    deliver_eviction(&mut ws_tx, eviction).await;
                                }
                                break;
                            }
                            Err(ViewerFault::Policy(reason)) => {
                                close_with_reason(&mut ws_tx, CLOSE_POLICY, reason).await;
                                break;
                            }
                            Err(ViewerFault::AgentBusy) => {
                                close_with_reason(&mut ws_tx, CLOSE_TRY_AGAIN_LATER, "agent busy")
                                    .await;
                                break;
                            }
                            Err(ViewerFault::AgentGone) => {
                                close_with_reason(
                                    &mut ws_tx,
                                    CLOSE_GOING_AWAY,
                                    "agent disconnected",
                                )
                                .await;
                                break;
                            }
                        }
                    }
                    Some(Err(_)) | None => break,
                },
            }
        }
    };
    let invalid = tokio::select! {
        biased;
        _ = revoked => true,
        _ = pump => false,
    };

    if let Some(open_sid) = agent_conn.remove_viewer_if_active(viewer_id) {
        agent_conn.notify_agent_session_closed(open_sid, "viewer disconnected");
    }
    if invalid {
        close_with_reason(&mut ws_tx, CLOSE_POLICY, "session ended").await;
    }
}

async fn serve_embedded_asset(uri: Uri) -> Response {
    let raw_path = uri.path().trim_start_matches('/');
    if raw_path == "api"
        || raw_path.starts_with("api/")
        || raw_path == "ws"
        || raw_path.starts_with("ws/")
    {
        return StatusCode::NOT_FOUND.into_response();
    }

    let requested = if raw_path.is_empty() {
        "index.html"
    } else {
        raw_path
    };

    if let Some(asset) = WebAssets::get(requested) {
        return asset_response(requested, asset.data.into_owned());
    }

    // SPA fallback for client-side routes without a file extension.
    if !requested.contains('.')
        && let Some(index) = WebAssets::get("index.html")
    {
        return asset_response("index.html", index.data.into_owned());
    }

    StatusCode::NOT_FOUND.into_response()
}

// Restrict the optional CSP exception to one canonical WebSocket endpoint.
// No wildcards, credentials, query strings, fragments or arbitrary paths.
fn downlink_url(raw: &str) -> Option<&str> {
    let url = url::Url::parse(raw).ok()?;
    if raw.len() > 300
        || url.as_str() != raw
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.path() != "/desqlo/downlink"
        || !url
            .host_str()?
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-'))
        || !(url.scheme() == "wss" || (url.scheme() == "ws" && url.host_str() == Some("127.0.0.1")))
    {
        return None;
    }
    Some(raw)
}

#[test]
fn strict_downlink_destination() {
    for origin in ["wss://studio.example", "ws://127.0.0.1:9191"] {
        assert!(downlink_url(&format!("{origin}/desqlo/downlink")).is_some());
    }
    for origin in [
        "ws://studio.example",
        "wss://*.example",
        "wss://user@studio.example",
        "wss://studio.example?x=",
        "wss://example; script-src *",
        "https://studio.example",
    ] {
        assert!(downlink_url(&format!("{origin}/desqlo/downlink")).is_none());
    }
}

fn asset_response(path: &str, mut bytes: Vec<u8>) -> Response {
    let configured = std::env::var("DESQLO_DIRECT_URL").unwrap_or_default();
    let direct = (path == "index.html")
        .then(|| downlink_url(&configured))
        .flatten();
    if let Some(url) = direct {
        bytes = String::from_utf8_lossy(&bytes)
            .replace(
                "</head>",
                &format!(r#"<meta name="desqlo-downlink" content="{url}"></head>"#),
            )
            .into_bytes();
    }
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    let content_type = HeaderValue::from_str(mime.as_ref())
        .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream"));
    let mut response = (StatusCode::OK, bytes).into_response();
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, content_type);
    let headers = response.headers_mut();
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    let policy = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' blob:; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'; object-src 'none'; require-trusted-types-for 'script'; trusted-types 'none'";
    let csp = match direct {
        Some(url) => HeaderValue::from_str(
            &policy.replace("connect-src 'self'", &format!("connect-src 'self' {url}")),
        )
        .expect("validated endpoint"),
        None => HeaderValue::from_static(policy),
    };
    headers.insert(header::CONTENT_SECURITY_POLICY, csp);
    if path == "index.html" {
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    }
    response
}
