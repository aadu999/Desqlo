use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path as AxumPath, State};
use axum::http::{HeaderValue, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64_STD;
use desqlo_proto::{
    BINARY_ENVELOPE_MAGIC, RelayWireMsg, VerifyingKey, decode_binary_envelope,
    encode_binary_envelope, verify_challenge,
};
use futures_util::stream::SplitSink;
use futures_util::{SinkExt, StreamExt};
use rust_embed::RustEmbed;
use tokio::sync::{mpsc, watch};
use uuid::Uuid;

use crate::auth::{
    AppState, AuthError, AuthenticatedSession, OnlineDeviceState, build_auth_router,
    verify_stepup_grant,
};
use crate::db::unix_now_secs;

const AGENT_AUTH_TIMEOUT: Duration = Duration::from_secs(15);
const CHANNEL_CAPACITY: usize = 512;

#[derive(RustEmbed)]
#[folder = "../../web"]
struct WebAssets;

#[derive(Debug)]
enum ViewerControlMsg {
    Wire(RelayWireMsg),
    Takeover(String),
    Close {
        session_id: Option<String>,
        reason: String,
    },
}

struct ActiveViewer {
    viewer_id: Uuid,
    tx: mpsc::Sender<ViewerControlMsg>,
    session_id: Option<String>,
}

/// Live authenticated desktop agent connection tracked by `AppState::live_agents`.
pub struct AgentConnection {
    pub conn_id: Uuid,
    pub to_agent: mpsc::Sender<RelayWireMsg>,
    active_viewer: Mutex<Option<ActiveViewer>>,
    shutdown_tx: watch::Sender<bool>,
}

impl AgentConnection {
    fn new(conn_id: Uuid, to_agent: mpsc::Sender<RelayWireMsg>) -> Self {
        let (shutdown_tx, _) = watch::channel(false);
        Self {
            conn_id,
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

    /// Registers a new viewer, returning any displaced viewer and its active `session_id`.
    fn replace_viewer(
        &self,
        viewer_id: Uuid,
        tx: mpsc::Sender<ViewerControlMsg>,
    ) -> Option<(mpsc::Sender<ViewerControlMsg>, Option<String>)> {
        let mut guard = self.active_viewer.lock().unwrap_or_else(|e| e.into_inner());
        let prev = guard.replace(ActiveViewer {
            viewer_id,
            tx,
            session_id: None,
        });
        prev.map(|p| (p.tx, p.session_id))
    }

    /// Records the viewer's current session ID if this viewer is still active.
    fn set_viewer_session(&self, viewer_id: Uuid, session_id: String) -> bool {
        let mut guard = self.active_viewer.lock().unwrap_or_else(|e| e.into_inner());
        match guard.as_mut() {
            Some(v) if v.viewer_id == viewer_id => {
                v.session_id = Some(session_id);
                true
            }
            _ => false,
        }
    }

    /// Ensures the active viewer has a recorded session ID when forwarding envelopes.
    fn ensure_viewer_session(&self, viewer_id: Uuid, session_id: &str) -> bool {
        let mut guard = self.active_viewer.lock().unwrap_or_else(|e| e.into_inner());
        match guard.as_mut() {
            Some(v) if v.viewer_id == viewer_id => {
                if v.session_id.is_none() {
                    v.session_id = Some(session_id.to_string());
                }
                true
            }
            _ => false,
        }
    }

    /// Clears the viewer's `session_id` when the viewer explicitly closes its session.
    fn clear_viewer_session(&self, viewer_id: Uuid, session_id: &str) -> bool {
        let mut guard = self.active_viewer.lock().unwrap_or_else(|e| e.into_inner());
        match guard.as_mut() {
            Some(v) if v.viewer_id == viewer_id => {
                if v.session_id.as_deref() == Some(session_id) {
                    v.session_id = None;
                }
                true
            }
            _ => false,
        }
    }

    /// Removes the viewer if `viewer_id` is still active and returns its open `session_id`.
    fn remove_viewer_if_active(&self, viewer_id: Uuid) -> Option<String> {
        let mut guard = self.active_viewer.lock().unwrap_or_else(|e| e.into_inner());
        if guard.as_ref().map(|v| v.viewer_id) == Some(viewer_id) {
            return guard.take().and_then(|v| v.session_id);
        }
        None
    }

    /// Returns a clone of the active viewer sender if `session_id` matches it, optionally
    /// clearing the tracked `session_id` (used when the agent closes the session).
    fn viewer_tx_for_session(
        &self,
        session_id: &str,
        clear_session: bool,
    ) -> Option<mpsc::Sender<ViewerControlMsg>> {
        let mut guard = self.active_viewer.lock().unwrap_or_else(|e| e.into_inner());
        let viewer = guard.as_mut()?;
        if viewer.session_id.as_deref() == Some(session_id) {
            if clear_session {
                viewer.session_id = None;
            }
            Some(viewer.tx.clone())
        } else {
            None
        }
    }

    async fn close_active_viewer(&self, reason: &str) {
        let prev = {
            let mut guard = self.active_viewer.lock().unwrap_or_else(|e| e.into_inner());
            guard.take()
        };
        if let Some(viewer) = prev {
            let msg = ViewerControlMsg::Close {
                session_id: viewer.session_id,
                reason: reason.to_string(),
            };
            if let Err(mpsc::error::TrySendError::Full(msg)) = viewer.tx.try_send(msg) {
                tokio::spawn(async move {
                    let _ = viewer.tx.send(msg).await;
                });
            }
        }
    }
}

/// Builds the WebSocket relay router (`/ws/agent` and `/ws/viewer/{device_id}`).
pub fn build_relay_router(state: AppState) -> Router {
    Router::new()
        .route("/ws/agent", get(ws_agent_handler))
        .route("/ws/viewer/{device_id}", get(ws_viewer_handler))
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
    if !verify_stepup_grant(&state, &session.session_id).await {
        return Err(AuthError::Forbidden(
            "WebAuthn step-up verification required".to_string(),
        ));
    }

    if state.db.get_device(&device_id).await?.is_none() {
        return Err(AuthError::NotFound("device not found".to_string()));
    }

    let agent_conn = state
        .live_agents
        .get(&device_id)
        .map(|entry| entry.value().clone())
        .ok_or_else(|| AuthError::ServiceUnavailable("device agent is offline".to_string()))?;

    Ok(ws.on_upgrade(move |socket| handle_viewer_socket(agent_conn, socket)))
}

async fn send_wire_msg(
    ws_tx: &mut SplitSink<WebSocket, Message>,
    msg: &RelayWireMsg,
) -> Result<(), ()> {
    if let RelayWireMsg::RelayEnvelope {
        session_id,
        envelope,
    } = msg
    {
        let bytes = encode_binary_envelope(session_id, envelope).map_err(|_| ())?;
        return ws_tx
            .send(Message::Binary(bytes.into()))
            .await
            .map_err(|_| ());
    }
    let json = serde_json::to_string(msg).map_err(|_| ())?;
    ws_tx.send(Message::Text(json.into())).await.map_err(|_| ())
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

async fn close_with_reason(
    ws_tx: &mut SplitSink<WebSocket, Message>,
    code: u16,
    reason: &'static str,
) {
    let _ = ws_tx
        .send(Message::Close(Some(CloseFrame {
            code,
            reason: reason.into(),
        })))
        .await;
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

async fn handle_agent_socket(state: AppState, socket: WebSocket) {
    let (mut ws_tx, mut ws_rx) = socket.split();

    let Some((device_id, initial_status)) =
        authenticate_agent(&state, &mut ws_tx, &mut ws_rx).await
    else {
        return;
    };

    let conn_id = Uuid::new_v4();
    let (to_agent_tx, mut to_agent_rx) = mpsc::channel::<RelayWireMsg>(CHANNEL_CAPACITY);
    let conn = Arc::new(AgentConnection::new(conn_id, to_agent_tx));
    let mut shutdown_rx = conn.subscribe_shutdown();

    if let Some(old_conn) = state.live_agents.insert(device_id.clone(), conn.clone()) {
        old_conn.close_active_viewer("agent reconnected").await;
        old_conn.signal_shutdown();
    }
    state
        .online_devices
        .insert(device_id.clone(), initial_status);

    loop {
        tokio::select! {
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    close_with_reason(&mut ws_tx, 4000, "superseded by newer agent connection").await;
                    break;
                }
            }
            outbound = to_agent_rx.recv() => {
                let Some(msg) = outbound else {
                    break;
                };
                if send_wire_msg(&mut ws_tx, &msg).await.is_err() {
                    break;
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
                            RelayWireMsg::AgentStatusUpdate { capabilities, displays } => {
                                state.online_devices.insert(
                                    device_id.clone(),
                                    OnlineDeviceState { capabilities, displays },
                                );
                                let _ = state.db.touch_device_seen(&device_id, unix_now_secs()).await;
                            }
                            RelayWireMsg::HandshakeAck { ref session_id, .. }
                            | RelayWireMsg::RelayEnvelope { ref session_id, .. } => {
                                if let Some(tx) = conn.viewer_tx_for_session(session_id, false) {
                                    let _ = tx.send(ViewerControlMsg::Wire(wire)).await;
                                }
                            }
                            RelayWireMsg::SessionClosed { ref session_id, .. } => {
                                if let Some(tx) = conn.viewer_tx_for_session(session_id, true) {
                                    let _ = tx.send(ViewerControlMsg::Wire(wire)).await;
                                }
                            }
                            RelayWireMsg::Ping => {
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

    let removed = state
        .live_agents
        .remove_if(&device_id, |_, current| current.conn_id == conn_id);
    if removed.is_some() {
        state.online_devices.remove(&device_id);
    }
    conn.close_active_viewer("agent disconnected").await;
}

async fn handle_viewer_socket(agent_conn: Arc<AgentConnection>, socket: WebSocket) {
    let (mut ws_tx, mut ws_rx) = socket.split();
    let viewer_id = Uuid::new_v4();
    let (to_viewer_tx, mut to_viewer_rx) = mpsc::channel::<ViewerControlMsg>(CHANNEL_CAPACITY);

    if let Some((prev_tx, prev_session_id)) = agent_conn.replace_viewer(viewer_id, to_viewer_tx) {
        let takeover_msg = ViewerControlMsg::Takeover("replaced by newer viewer".to_string());
        if let Err(mpsc::error::TrySendError::Full(msg)) = prev_tx.try_send(takeover_msg) {
            tokio::spawn(async move {
                let _ = prev_tx.send(msg).await;
            });
        }
        if let Some(old_sid) = prev_session_id {
            let _ = agent_conn
                .to_agent
                .send(RelayWireMsg::SessionClosed {
                    session_id: old_sid,
                    reason: "viewer replaced".to_string(),
                })
                .await;
        }
    }

    loop {
        tokio::select! {
            outbound = to_viewer_rx.recv() => {
                match outbound {
                    Some(ViewerControlMsg::Wire(msg)) => {
                        if send_wire_msg(&mut ws_tx, &msg).await.is_err() {
                            break;
                        }
                    }
                    Some(ViewerControlMsg::Takeover(reason)) => {
                        let _ = send_wire_msg(&mut ws_tx, &RelayWireMsg::TakeoverNotice { reason }).await;
                        close_with_reason(&mut ws_tx, 4000, "viewer replaced").await;
                        break;
                    }
                    Some(ViewerControlMsg::Close { session_id, reason }) => {
                        if let Some(sid) = session_id {
                            let _ = send_wire_msg(
                                &mut ws_tx,
                                &RelayWireMsg::SessionClosed {
                                    session_id: sid,
                                    reason: reason.clone(),
                                },
                            )
                            .await;
                        }
                        close_with_reason(&mut ws_tx, 1001, "agent disconnected").await;
                        break;
                    }
                    None => break,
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
                        match &wire {
                            RelayWireMsg::OpenSession { session_id, .. } => {
                                if !agent_conn.set_viewer_session(viewer_id, session_id.clone()) {
                                    break;
                                }
                                if agent_conn.to_agent.send(wire).await.is_err() {
                                    break;
                                }
                            }
                            RelayWireMsg::RelayEnvelope { session_id, .. } => {
                                if !agent_conn.ensure_viewer_session(viewer_id, session_id) {
                                    break;
                                }
                                if agent_conn.to_agent.send(wire).await.is_err() {
                                    break;
                                }
                            }
                            RelayWireMsg::SessionClosed { session_id, .. } => {
                                if !agent_conn.clear_viewer_session(viewer_id, session_id) {
                                    break;
                                }
                                if agent_conn.to_agent.send(wire).await.is_err() {
                                    break;
                                }
                            }
                            RelayWireMsg::Ping => {
                                if send_wire_msg(&mut ws_tx, &RelayWireMsg::Pong).await.is_err() {
                                    break;
                                }
                            }
                            RelayWireMsg::Pong
                            | RelayWireMsg::AgentAuthChallenge { .. }
                            | RelayWireMsg::AgentAuthResponse { .. }
                            | RelayWireMsg::AgentStatusUpdate { .. }
                            | RelayWireMsg::HandshakeAck { .. }
                            | RelayWireMsg::TakeoverNotice { .. } => {}
                        }
                    }
                    Some(Err(_)) | None => break,
                }
            }
        }
    }

    if let Some(open_sid) = agent_conn.remove_viewer_if_active(viewer_id) {
        let _ = agent_conn
            .to_agent
            .send(RelayWireMsg::SessionClosed {
                session_id: open_sid,
                reason: "viewer disconnected".to_string(),
            })
            .await;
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

fn asset_response(path: &str, bytes: Vec<u8>) -> Response {
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    let content_type = HeaderValue::from_str(mime.as_ref())
        .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream"));
    let mut response = (StatusCode::OK, bytes).into_response();
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, content_type);
    if path == "index.html" {
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    }
    response
}
