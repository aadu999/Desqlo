//! Agent runtime: authenticated `/ws/agent` connection, per-viewer E2EE sessions, and the
//! `Screen` / `Input` / `Shell` / `Files` / `Control` channel multiplexer.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use desqlo_proto::{
    BINARY_ENVELOPE_MAGIC, Channel, DisplayInfo, EncryptedEnvelope, EphemeralSecret, FramePacket,
    RecvCipher, RelayWireMsg, SendCipher, SessionCipher, SigningKey, UnifiedKey, X25519PublicKey,
    decode_binary_envelope, encode_binary_envelope, packet_kind, sign_challenge, sign_handshake,
};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::json;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message;

use crate::capture::{CaptureBackend, DesktopBackends, DesktopEnv, capabilities};
use crate::config::AgentConfig;
use crate::enroll::{local_hostname, local_os};
use crate::files::FilesHandler;
use crate::input::{InputBackend, MouseButton};
use crate::shell::{ShellEvent, ShellManager};
use crate::tile_encoder::TileEncoder;

pub const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(25);
const AUTH_TIMEOUT: Duration = Duration::from_secs(15);
const OUTBOUND_CAPACITY: usize = 256;
const TILE_SIZE: u32 = 64;
const FRAME_INTERVAL: Duration = Duration::from_millis(66);
const MAX_FRAMES_IN_FLIGHT: usize = 2;
const ACK_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_TYPED_TEXT: usize = 64 * 1024;
const DESKTOP_REPROBE_INTERVAL: Duration = Duration::from_secs(60);

/// Desktop backends shared between the runtime and the active session.
#[derive(Clone)]
pub struct DesktopHandle {
    pub kind: &'static str,
    pub capture: Arc<Mutex<Box<dyn CaptureBackend>>>,
    pub input: Arc<dyn InputBackend>,
}

impl From<DesktopBackends> for DesktopHandle {
    fn from(b: DesktopBackends) -> Self {
        Self {
            kind: b.kind,
            capture: Arc::new(Mutex::new(b.capture)),
            input: b.input,
        }
    }
}

impl DesktopHandle {
    pub fn displays(&self) -> Vec<DisplayInfo> {
        self.capture
            .lock()
            .map(|c| c.displays())
            .unwrap_or_default()
    }
}

type SharedDesktop = Arc<Mutex<Option<DesktopHandle>>>;

fn current_desktop(shared: &SharedDesktop) -> Option<DesktopHandle> {
    shared.lock().ok().and_then(|d| d.clone())
}

/// Status of the GUI backend as advertised to the server.
fn status_of(shared: &SharedDesktop) -> (Vec<String>, Vec<DisplayInfo>) {
    match current_desktop(shared) {
        Some(d) => (capabilities(true), d.displays()),
        None => (capabilities(false), Vec::new()),
    }
}

/// Long-lived agent process state.
pub struct AgentRuntime {
    config: AgentConfig,
    config_path: PathBuf,
    signing_key: SigningKey,
    hostname: String,
    desktop: SharedDesktop,
    desktop_enabled: bool,
    status_tx: mpsc::UnboundedSender<()>,
    status_rx: mpsc::UnboundedReceiver<()>,
}

impl AgentRuntime {
    pub fn new(config: AgentConfig, config_path: PathBuf, desktop_enabled: bool) -> Result<Self> {
        let signing_key = config.signing_key()?;
        let (status_tx, status_rx) = mpsc::unbounded_channel();
        Ok(Self {
            config,
            config_path,
            signing_key,
            hostname: local_hostname(),
            desktop: Arc::new(Mutex::new(None)),
            desktop_enabled,
            status_tx,
            status_rx,
        })
    }

    /// Probes GUI backends, persisting any new Wayland restore token.
    pub async fn probe_desktop(&mut self) -> bool {
        if !self.desktop_enabled {
            return false;
        }
        let env = DesktopEnv::detect();
        let before = self.config.wayland_restore_token.clone();
        let found = crate::capture::probe_desktop_backends_with(&env, &mut self.config).await;
        if self.config.wayland_restore_token != before
            && let Err(err) = self.config.save(&self.config_path)
        {
            tracing::warn!("failed to persist portal restore token: {err:#}");
        }
        let available = found.is_some();
        if let Some(b) = found {
            tracing::info!("desktop backend ready: {}", b.kind);
            *self.desktop.lock().unwrap_or_else(|e| e.into_inner()) = Some(b.into());
        } else {
            tracing::info!("no desktop session available; serving shell + files only");
        }
        available
    }

    /// Connects to the server forever, reconnecting with exponential backoff.
    pub async fn run_forever(mut self) -> Result<()> {
        self.probe_desktop().await;
        let mut backoff = Duration::from_secs(1);
        loop {
            let started = Instant::now();
            match self.connect_once().await {
                Ok(()) => tracing::info!("server connection closed"),
                Err(err) => tracing::warn!("server connection failed: {err:#}"),
            }
            if started.elapsed() > Duration::from_secs(60) {
                backoff = Duration::from_secs(1);
            }
            tracing::info!("reconnecting in {}s", backoff.as_secs());
            tokio::time::sleep(backoff).await;
            backoff = (backoff * 2).min(Duration::from_secs(30));
        }
    }

    async fn connect_once(&mut self) -> Result<()> {
        let url = self.config.agent_ws_url()?;
        tracing::info!("connecting to {url}");
        let (ws, _) = tokio_tungstenite::connect_async(url.as_str())
            .await
            .with_context(|| format!("connecting to {url}"))?;
        let (mut ws_tx, mut ws_rx) = ws.split();

        let nonce = tokio::time::timeout(AUTH_TIMEOUT, async {
            loop {
                match next_wire(&mut ws_rx).await? {
                    Some(RelayWireMsg::AgentAuthChallenge { nonce }) => return Ok(nonce),
                    Some(_) => continue,
                    None => bail!("server closed before auth challenge"),
                }
            }
        })
        .await
        .map_err(|_| anyhow!("timed out waiting for auth challenge"))??;

        let (caps, displays) = status_of(&self.desktop);
        send_wire(
            &mut ws_tx,
            &RelayWireMsg::AgentAuthResponse {
                device_id: self.config.device_id.clone(),
                signature: sign_challenge(&self.signing_key, &nonce),
                capabilities: caps,
                hostname: self.hostname.clone(),
                os: local_os().to_string(),
                displays,
            },
        )
        .await?;
        tracing::info!("authenticated as device {}", self.config.device_id);

        let (out_tx, mut out_rx) = mpsc::channel::<RelayWireMsg>(OUTBOUND_CAPACITY);
        let mut active: Option<ActiveSession> = None;
        let mut keepalive = tokio::time::interval(KEEPALIVE_INTERVAL);
        keepalive.tick().await;
        let mut reprobe = tokio::time::interval(DESKTOP_REPROBE_INTERVAL);
        reprobe.tick().await;

        let result: Result<()> = loop {
            tokio::select! {
                inbound = next_wire(&mut ws_rx) => {
                    let msg = match inbound {
                        Ok(Some(msg)) => msg,
                        Ok(None) => break Ok(()),
                        Err(err) => break Err(err),
                    };
                    match msg {
                        RelayWireMsg::OpenSession { session_id, viewer_eph_pk, session_nonce } => {
                            if let Some(old) = active.take() {
                                old.shutdown();
                            }
                            match self.open_session(&session_id, &viewer_eph_pk, &session_nonce, out_tx.clone()) {
                                Ok((session, ack)) => {
                                    tracing::info!("viewer session {session_id} opened");
                                    active = Some(session);
                                    if let Err(err) = send_wire(&mut ws_tx, &ack).await {
                                        break Err(err);
                                    }
                                }
                                Err(err) => {
                                    tracing::warn!("rejecting session {session_id}: {err:#}");
                                    let closed = RelayWireMsg::SessionClosed {
                                        session_id,
                                        reason: "handshake failed".into(),
                                    };
                                    if let Err(err) = send_wire(&mut ws_tx, &closed).await {
                                        break Err(err);
                                    }
                                }
                            }
                        }
                        RelayWireMsg::RelayEnvelope { session_id, envelope } => {
                            let Some(session) = active.as_mut().filter(|s| *s.session_id == session_id) else {
                                continue;
                            };
                            if let Err(err) = session.deliver(&envelope) {
                                tracing::warn!("closing session {session_id}: {err:#}");
                                if let Some(s) = active.take() {
                                    s.shutdown();
                                }
                                let closed = RelayWireMsg::SessionClosed {
                                    session_id,
                                    reason: "protocol error".into(),
                                };
                                if let Err(err) = send_wire(&mut ws_tx, &closed).await {
                                    break Err(err);
                                }
                            }
                        }
                        RelayWireMsg::SessionClosed { session_id, reason } => {
                            if active.as_ref().is_some_and(|s| *s.session_id == session_id) {
                                tracing::info!("viewer session {session_id} closed: {reason}");
                                if let Some(s) = active.take() {
                                    s.shutdown();
                                }
                            }
                        }
                        RelayWireMsg::Ping => {
                            if let Err(err) = send_wire(&mut ws_tx, &RelayWireMsg::Pong).await {
                                break Err(err);
                            }
                        }
                        _ => {}
                    }
                }
                Some(out) = out_rx.recv() => {
                    // Drop stale frames from sessions that were already torn down.
                    if let RelayWireMsg::RelayEnvelope { session_id, .. } = &out
                        && !active.as_ref().is_some_and(|s| *s.session_id == **session_id)
                    {
                        continue;
                    }
                    if let Err(err) = send_wire(&mut ws_tx, &out).await {
                        break Err(err);
                    }
                }
                _ = keepalive.tick() => {
                    if let Err(err) = send_wire(&mut ws_tx, &RelayWireMsg::Ping).await {
                        break Err(err);
                    }
                }
                Some(()) = self.status_rx.recv() => {
                    let (capabilities, displays) = status_of(&self.desktop);
                    let update = RelayWireMsg::AgentStatusUpdate { capabilities, displays };
                    if let Err(err) = send_wire(&mut ws_tx, &update).await {
                        break Err(err);
                    }
                }
                _ = reprobe.tick() => {
                    if self.desktop_enabled && active.is_none() && current_desktop(&self.desktop).is_none() {
                        let env = DesktopEnv::detect();
                        let unattended_ok = (env.has_x11() && !env.has_wayland())
                            || (env.has_wayland() && self.config.wayland_restore_token.is_some());
                        if unattended_ok && self.probe_desktop().await {
                            let _ = self.status_tx.send(());
                        }
                    }
                }
            }
        };

        if let Some(session) = active.take() {
            session.shutdown();
        }
        let _ = ws_tx.close().await;
        result
    }

    fn open_session(
        &self,
        session_id: &str,
        viewer_eph_pk: &[u8; 32],
        session_nonce: &[u8; 16],
        out: mpsc::Sender<RelayWireMsg>,
    ) -> Result<(ActiveSession, RelayWireMsg)> {
        if session_id.is_empty() || session_id.len() > 255 {
            bail!("invalid session_id");
        }
        let agent_eph_sk = EphemeralSecret::random();
        let agent_eph_pk = X25519PublicKey::from(&agent_eph_sk).to_bytes();
        let signature = sign_handshake(
            &self.signing_key,
            session_id,
            viewer_eph_pk,
            &agent_eph_pk,
            session_nonce,
        );
        let cipher = SessionCipher::new_responder(agent_eph_sk, viewer_eph_pk, session_nonce)?;
        let (send, recv) = cipher.split();

        let sender = SessionSender {
            session_id: Arc::from(session_id),
            cipher: Arc::new(tokio::sync::Mutex::new(send)),
            out,
            closed: Arc::new(AtomicBool::new(false)),
        };
        let (inbound_tx, inbound_rx) = mpsc::unbounded_channel();
        let ctx = SessionContext {
            sender: sender.clone(),
            desktop: self.desktop.clone(),
            hostname: self.hostname.clone(),
            status_tx: self.status_tx.clone(),
        };
        let dispatcher = tokio::spawn(run_dispatcher(ctx, inbound_rx));

        let ack = RelayWireMsg::HandshakeAck {
            session_id: session_id.to_string(),
            agent_eph_pk,
            signature,
        };
        Ok((
            ActiveSession {
                session_id: sender.session_id.clone(),
                recv,
                inbound: Some(inbound_tx),
                sender,
                dispatcher: Some(dispatcher),
            },
            ack,
        ))
    }
}

impl DesktopEnv {
    /// Process environment, filled in on Linux from the `systemd --user` manager environment
    /// (which GNOME/KDE update on login) so a service started before login can find the GUI.
    pub fn detect() -> Self {
        #[allow(unused_mut)]
        let mut env = Self::from_process();
        #[cfg(target_os = "linux")]
        if env.display.is_none()
            && env.wayland_display.is_none()
            && let Ok(out) = std::process::Command::new("systemctl")
                .args(["--user", "show-environment"])
                .output()
            && out.status.success()
        {
            for line in String::from_utf8_lossy(&out.stdout).lines() {
                let Some((k, v)) = line.split_once('=') else {
                    continue;
                };
                let v = Some(v.to_string()).filter(|v| !v.is_empty());
                match k {
                    "DISPLAY" => env.display = v,
                    "WAYLAND_DISPLAY" => env.wayland_display = v,
                    "XDG_SESSION_TYPE" => env.session_type = v,
                    _ => {}
                }
            }
        }
        env
    }
}

/// Encrypts and queues packets for one E2EE session in strict `seq` order.
#[derive(Clone)]
pub struct SessionSender {
    session_id: Arc<str>,
    cipher: Arc<tokio::sync::Mutex<SendCipher>>,
    out: mpsc::Sender<RelayWireMsg>,
    closed: Arc<AtomicBool>,
}

impl SessionSender {
    /// Returns `false` once the session is closed or the connection is gone.
    pub async fn send(&self, packet: &FramePacket) -> bool {
        if self.closed.load(Ordering::Relaxed) {
            return false;
        }
        let mut cipher = self.cipher.lock().await;
        let Ok(envelope) = cipher.encrypt(&packet.encode_packet()) else {
            return false;
        };
        self.out
            .send(RelayWireMsg::RelayEnvelope {
                session_id: self.session_id.to_string(),
                envelope,
            })
            .await
            .is_ok()
    }

    pub async fn send_json(&self, channel: Channel, kind: u8, meta: serde_json::Value) -> bool {
        match FramePacket::with_json(channel, kind, &meta, Vec::new()) {
            Ok(p) => self.send(&p).await,
            Err(_) => false,
        }
    }

    fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Relaxed)
    }
}

struct ActiveSession {
    session_id: Arc<str>,
    recv: RecvCipher,
    inbound: Option<mpsc::UnboundedSender<FramePacket>>,
    sender: SessionSender,
    dispatcher: Option<JoinHandle<()>>,
}

impl ActiveSession {
    fn deliver(&mut self, envelope: &EncryptedEnvelope) -> Result<()> {
        let plaintext = self.recv.decrypt(envelope)?;
        let packet = FramePacket::decode_packet(&plaintext)?;
        if let Some(tx) = &self.inbound {
            let _ = tx.send(packet);
        }
        Ok(())
    }

    /// Stops all session work without blocking the connection loop: the dispatcher gets a
    /// grace period to kill shells and release input, then is aborted.
    fn shutdown(mut self) {
        self.sender.closed.store(true, Ordering::Relaxed);
        self.inbound.take();
        if let Some(handle) = self.dispatcher.take() {
            tokio::spawn(async move {
                let abort = handle.abort_handle();
                if tokio::time::timeout(Duration::from_secs(3), handle)
                    .await
                    .is_err()
                {
                    abort.abort();
                }
            });
        }
    }
}

struct SessionContext {
    sender: SessionSender,
    desktop: SharedDesktop,
    hostname: String,
    status_tx: mpsc::UnboundedSender<()>,
}

#[derive(Deserialize)]
struct ShellOpenMeta {
    shell_id: String,
    cols: u16,
    rows: u16,
}

#[derive(Deserialize)]
struct ShellIdMeta {
    shell_id: String,
}

#[derive(Deserialize)]
struct MouseMoveMeta {
    display_idx: u32,
    x: i32,
    y: i32,
}

#[derive(Deserialize)]
struct MouseButtonMeta {
    button: MouseButton,
    down: bool,
}

#[derive(Deserialize)]
struct WheelMeta {
    #[serde(default)]
    dx: i32,
    #[serde(default)]
    dy: i32,
}

#[derive(Deserialize)]
struct KeyMeta {
    key: UnifiedKey,
    down: bool,
}

#[derive(Deserialize)]
struct TextMeta {
    text: String,
}

#[derive(Deserialize)]
struct SelectDisplayMeta {
    display_idx: u32,
}

#[derive(Deserialize)]
struct FrameAckMeta {
    frame_id: u64,
}

async fn run_dispatcher(ctx: SessionContext, mut inbound: mpsc::UnboundedReceiver<FramePacket>) {
    let (shell_tx, mut shell_rx) = mpsc::unbounded_channel();
    let mut shells = ShellManager::new(shell_tx);
    let files = FilesHandler::default();
    let desktop = current_desktop(&ctx.desktop);
    let (caps, displays) = status_of(&ctx.desktop);

    ctx.sender
        .send_json(
            Channel::Control,
            packet_kind::SESSION_INFO,
            json!({
                "hostname": ctx.hostname,
                "os": local_os(),
                "capabilities": caps,
                "displays": displays,
            }),
        )
        .await;

    let (screen_tx, screen_rx) = mpsc::unbounded_channel();
    let streamer = desktop.as_ref().map(|d| {
        tokio::spawn(run_screen_streamer(
            ctx.sender.clone(),
            d.clone(),
            ctx.desktop.clone(),
            ctx.status_tx.clone(),
            screen_rx,
        ))
    });

    loop {
        tokio::select! {
            packet = inbound.recv() => {
                let Some(packet) = packet else { break };
                handle_packet(&ctx, &mut shells, &files, desktop.as_ref(), &screen_tx, packet).await;
            }
            Some(event) = shell_rx.recv() => {
                let packet = match event {
                    ShellEvent::Data { shell_id, data } => FramePacket::with_json(
                        Channel::Shell, packet_kind::SHELL_DATA, &json!({ "shell_id": shell_id }), data),
                    ShellEvent::Exit { shell_id, code } => FramePacket::with_json(
                        Channel::Shell, packet_kind::SHELL_EXIT, &json!({ "shell_id": shell_id, "code": code }), Vec::new()),
                };
                if let Ok(p) = packet {
                    ctx.sender.send(&p).await;
                }
            }
        }
    }

    if let Some(handle) = streamer {
        handle.abort();
    }
    if let Some(d) = &desktop {
        d.input.release_all();
    }
    let _ = tokio::task::spawn_blocking(move || shells.close_all()).await;
}

async fn handle_packet(
    ctx: &SessionContext,
    shells: &mut ShellManager,
    files: &FilesHandler,
    desktop: Option<&DesktopHandle>,
    screen_tx: &mpsc::UnboundedSender<ScreenCmd>,
    packet: FramePacket,
) {
    match packet.channel {
        Channel::Control => {
            if packet.kind == packet_kind::KEEPALIVE_PING {
                let pong = FramePacket {
                    channel: Channel::Control,
                    kind: packet_kind::KEEPALIVE_PONG,
                    meta_json: packet.meta_json,
                    payload: Vec::new(),
                };
                ctx.sender.send(&pong).await;
            }
        }
        Channel::Shell => handle_shell(ctx, shells, packet).await,
        Channel::Files => {
            let files = files.clone();
            let response = tokio::task::spawn_blocking(move || files.handle(&packet)).await;
            if let Ok(response) = response {
                ctx.sender.send(&response).await;
            }
        }
        Channel::Input => {
            if let Some(d) = desktop {
                handle_input(d.input.as_ref(), &packet);
            }
        }
        Channel::Screen => {
            let cmd = match packet.kind {
                packet_kind::SELECT_DISPLAY => packet
                    .parse_meta::<SelectDisplayMeta>()
                    .ok()
                    .map(|m| ScreenCmd::Select(m.display_idx)),
                packet_kind::REQUEST_KEYFRAME => Some(ScreenCmd::Keyframe),
                packet_kind::STREAM_STOP => Some(ScreenCmd::Stop),
                packet_kind::FRAME_ACK => packet
                    .parse_meta::<FrameAckMeta>()
                    .ok()
                    .map(|m| ScreenCmd::Ack(m.frame_id)),
                _ => None,
            };
            if let Some(cmd) = cmd {
                let _ = screen_tx.send(cmd);
            }
        }
    }
}

async fn handle_shell(ctx: &SessionContext, shells: &mut ShellManager, packet: FramePacket) {
    let result = match packet.kind {
        packet_kind::SHELL_OPEN => match packet.parse_meta::<ShellOpenMeta>() {
            Ok(m) => shells
                .open(&m.shell_id, m.cols, m.rows)
                .map_err(|e| (m.shell_id, e)),
            Err(_) => return,
        },
        packet_kind::SHELL_DATA => match packet.parse_meta::<ShellIdMeta>() {
            Ok(m) => shells
                .write(&m.shell_id, &packet.payload)
                .map_err(|e| (m.shell_id, e)),
            Err(_) => return,
        },
        packet_kind::SHELL_RESIZE => match packet.parse_meta::<ShellOpenMeta>() {
            Ok(m) => shells
                .resize(&m.shell_id, m.cols, m.rows)
                .map_err(|e| (m.shell_id, e)),
            Err(_) => return,
        },
        packet_kind::SHELL_CLOSE => {
            if let Ok(m) = packet.parse_meta::<ShellIdMeta>() {
                shells.close(&m.shell_id);
            }
            Ok(())
        }
        _ => Ok(()),
    };
    if let Err((shell_id, err)) = result {
        tracing::debug!("shell {shell_id}: {err:#}");
        let msg = format!("\r\n[desqlo: {err}]\r\n").into_bytes();
        if let Ok(p) = FramePacket::with_json(
            Channel::Shell,
            packet_kind::SHELL_DATA,
            &json!({ "shell_id": shell_id }),
            msg,
        ) {
            ctx.sender.send(&p).await;
        }
    }
}

fn handle_input(input: &dyn InputBackend, packet: &FramePacket) {
    match packet.kind {
        packet_kind::MOUSE_MOVE => {
            if let Ok(m) = packet.parse_meta::<MouseMoveMeta>() {
                input.move_mouse(m.display_idx, m.x, m.y);
            }
        }
        packet_kind::MOUSE_BUTTON => {
            if let Ok(m) = packet.parse_meta::<MouseButtonMeta>() {
                input.mouse_button(m.button, m.down);
            }
        }
        packet_kind::MOUSE_WHEEL => {
            if let Ok(m) = packet.parse_meta::<WheelMeta>() {
                input.mouse_wheel(m.dx.clamp(-50, 50), m.dy.clamp(-50, 50));
            }
        }
        packet_kind::KEY_EVENT => {
            if let Ok(m) = packet.parse_meta::<KeyMeta>() {
                input.key_event(m.key, m.down);
            }
        }
        packet_kind::CLIPBOARD_SET => {
            if let Ok(m) = packet.parse_meta::<TextMeta>()
                && m.text.len() <= MAX_TYPED_TEXT
            {
                input.type_text(&m.text);
            }
        }
        _ => {}
    }
}

#[derive(Debug)]
enum ScreenCmd {
    Select(u32),
    Keyframe,
    Stop,
    Ack(u64),
}

/// Streams dirty tiles of the selected display with at most [`MAX_FRAMES_IN_FLIGHT`]
/// un-acknowledged frames (viewer-paced backpressure).
async fn run_screen_streamer(
    sender: SessionSender,
    desktop: DesktopHandle,
    shared: SharedDesktop,
    status_tx: mpsc::UnboundedSender<()>,
    mut cmds: mpsc::UnboundedReceiver<ScreenCmd>,
) {
    let mut encoder = Some(TileEncoder::new(TILE_SIZE));
    let mut active: Option<u32> = None;
    let mut in_flight: VecDeque<(u64, Instant)> = VecDeque::new();
    let mut next_frame_id: u64 = 1;
    let mut last_dims: Option<(u32, u32, u32)> = None;
    let mut consecutive_errors = 0u32;

    loop {
        if sender.is_closed() {
            return;
        }

        // Block for a command while idle or saturated; otherwise just drain pending ones.
        let saturated = in_flight.len() >= MAX_FRAMES_IN_FLIGHT;
        if active.is_none() || saturated {
            let wait = if active.is_none() {
                Duration::from_secs(3600)
            } else {
                Duration::from_millis(100)
            };
            match tokio::time::timeout(wait, cmds.recv()).await {
                Ok(Some(cmd)) => apply_cmd(
                    cmd,
                    &mut active,
                    &mut encoder,
                    &mut in_flight,
                    &mut last_dims,
                ),
                Ok(None) => return,
                Err(_) => {}
            }
        }
        while let Ok(cmd) = cmds.try_recv() {
            apply_cmd(
                cmd,
                &mut active,
                &mut encoder,
                &mut in_flight,
                &mut last_dims,
            );
        }
        if in_flight
            .front()
            .is_some_and(|(_, t)| t.elapsed() > ACK_TIMEOUT)
        {
            in_flight.clear();
        }
        let Some(display_idx) = active else { continue };
        if in_flight.len() >= MAX_FRAMES_IN_FLIGHT {
            continue;
        }

        let started = Instant::now();
        let capture = desktop.capture.clone();
        let frame = tokio::task::spawn_blocking(move || {
            capture
                .lock()
                .map_err(|_| anyhow!("capture lock poisoned"))
                .and_then(|mut c| c.capture(display_idx))
        })
        .await;

        let frame = match frame {
            Ok(Ok(frame)) => {
                consecutive_errors = 0;
                frame
            }
            Ok(Err(err)) => {
                consecutive_errors += 1;
                tracing::debug!("capture failed: {err:#}");
                if consecutive_errors >= 50 {
                    tracing::warn!("desktop capture lost: {err:#}");
                    if let Ok(mut d) = shared.lock() {
                        *d = None;
                    }
                    let _ = status_tx.send(());
                    return;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
            Err(_) => return,
        };

        let dims = (display_idx, frame.width, frame.height);
        if last_dims != Some(dims) {
            last_dims = Some(dims);
            if let Some(enc) = encoder.as_mut() {
                enc.reset();
            }
            let ok = sender
                .send_json(
                    Channel::Screen,
                    packet_kind::DISPLAY_LIST,
                    json!({ "displays": desktop.displays(), "active": display_idx }),
                )
                .await;
            if !ok {
                return;
            }
        }

        let Some(mut enc) = encoder.take() else {
            return;
        };
        let encoded = tokio::task::spawn_blocking(move || {
            let tiles = enc.encode_diff(display_idx, frame.width, frame.height, &frame.rgba);
            (enc, tiles, frame.width, frame.height)
        })
        .await;
        let Ok((enc, tiles, width, height)) = encoded else {
            return;
        };
        encoder = Some(enc);

        if !tiles.is_empty() {
            for tile in tiles {
                let Ok(packet) = FramePacket::with_json(
                    Channel::Screen,
                    packet_kind::TILE_UPDATE,
                    &tile.meta,
                    tile.data,
                ) else {
                    continue;
                };
                if !sender.send(&packet).await {
                    return;
                }
            }
            let frame_id = next_frame_id;
            next_frame_id += 1;
            let ok = sender
                .send_json(
                    Channel::Screen,
                    packet_kind::FRAME_END,
                    json!({ "frame_id": frame_id, "display_idx": display_idx, "width": width, "height": height }),
                )
                .await;
            if !ok {
                return;
            }
            in_flight.push_back((frame_id, Instant::now()));
        }

        let elapsed = started.elapsed();
        if elapsed < FRAME_INTERVAL {
            tokio::time::sleep(FRAME_INTERVAL - elapsed).await;
        }
    }
}

fn apply_cmd(
    cmd: ScreenCmd,
    active: &mut Option<u32>,
    encoder: &mut Option<TileEncoder>,
    in_flight: &mut VecDeque<(u64, Instant)>,
    last_dims: &mut Option<(u32, u32, u32)>,
) {
    match cmd {
        ScreenCmd::Select(idx) => {
            *active = Some(idx);
            *last_dims = None;
            in_flight.clear();
            if let Some(e) = encoder.as_mut() {
                e.reset();
            }
        }
        ScreenCmd::Keyframe => {
            if let Some(e) = encoder.as_mut() {
                e.reset();
            }
        }
        ScreenCmd::Stop => {
            *active = None;
            in_flight.clear();
        }
        ScreenCmd::Ack(frame_id) => {
            while in_flight.front().is_some_and(|(id, _)| *id <= frame_id) {
                in_flight.pop_front();
            }
        }
    }
}

async fn send_wire<S>(ws_tx: &mut S, msg: &RelayWireMsg) -> Result<()>
where
    S: SinkExt<Message> + Unpin,
    S::Error: std::error::Error + Send + Sync + 'static,
{
    let frame = match msg {
        RelayWireMsg::RelayEnvelope {
            session_id,
            envelope,
        } => Message::Binary(encode_binary_envelope(session_id, envelope)?.into()),
        other => Message::Text(serde_json::to_string(other)?.into()),
    };
    ws_tx.send(frame).await.context("websocket send")?;
    Ok(())
}

async fn next_wire<S>(ws_rx: &mut S) -> Result<Option<RelayWireMsg>>
where
    S: StreamExt<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    loop {
        let Some(item) = ws_rx.next().await else {
            return Ok(None);
        };
        match item.context("websocket receive")? {
            Message::Text(txt) => return Ok(Some(serde_json::from_str(&txt)?)),
            Message::Binary(bin) if bin.first() == Some(&BINARY_ENVELOPE_MAGIC) => {
                let (session_id, envelope) = decode_binary_envelope(&bin)?;
                return Ok(Some(RelayWireMsg::RelayEnvelope {
                    session_id,
                    envelope,
                }));
            }
            Message::Binary(bin) => return Ok(Some(serde_json::from_slice(&bin)?)),
            Message::Close(_) => return Ok(None),
            Message::Ping(_) | Message::Pong(_) | Message::Frame(_) => {}
        }
    }
}
