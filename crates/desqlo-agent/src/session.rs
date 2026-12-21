//! Agent runtime: authenticated `/ws/agent` connection, per-viewer E2EE sessions, and the
//! `Screen` / `Input` / `Shell` / `Files` / `Control` channel multiplexer.

use crate::pacing::ScreenWindow;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow, bail};
use desqlo_proto::{
    BINARY_ENVELOPE_MAGIC, Channel, DisplayInfo, EncryptedEnvelope, EphemeralSecret, FramePacket,
    RecvCipher, RelayWireMsg, SendCipher, SessionCipher, SigningKey, UnifiedKey,
    VISUAL_CACHE_EXTENSION, X25519PublicKey, decode_binary_envelope, encode_binary_envelope,
    packet_kind, sign_challenge, sign_handshake,
};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::json;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message;

use crate::capture::{CaptureBackend, DesktopBackends, DesktopEnv, DesktopLost, capabilities};
use crate::config::AgentConfig;
use crate::enroll::{local_hostname, local_os};
use crate::files::FilesHandler;
use crate::input::{InputBackend, MouseButton};
use crate::shell::{ShellEvent, ShellManager};
use crate::tile_encoder::TileEncoder;

pub const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(25);
#[cfg(all(target_os = "macos", feature = "desktop"))]
mod clipboard;
#[cfg(all(target_os = "linux", feature = "desktop"))]
#[path = "session/linux_clipboard.rs"]
mod clipboard;

fn desktop_clipboard_available() -> bool {
    #[cfg(all(target_os = "linux", feature = "desktop"))]
    {
        clipboard::available()
    }
    #[cfg(not(all(target_os = "linux", feature = "desktop")))]
    {
        cfg!(all(target_os = "macos", feature = "desktop"))
    }
}
mod direct;
mod jobs;
mod mfa;
mod operator;
mod provision;
mod rtc;
mod stun;
mod udp;
mod workspace;

const AUTH_TIMEOUT: Duration = Duration::from_secs(15);
const OUTBOUND_CAPACITY: usize = 256;
const TILE_SIZE: u32 = 64;
const FRAME_INTERVAL: Duration = Duration::from_millis(66);
/// Active interaction burst cadence (~60 fps) while input or damage is active.
const ACTIVE_FRAME_INTERVAL: Duration = Duration::from_millis(16);
/// Keep 60 fps burst active this long after the last human input or scene change.
const ACTIVE_BURST_WINDOW: Duration = Duration::from_millis(400);
/// Maximum tiles upgraded per idle tick from motion JPEG to bit-exact lossless WebP.
const REFINE_BATCH_TILES: usize = 12;
const MAX_PENDING_PACKETS: usize = 128;
const MAX_VIEWER_PACKET_BYTES: usize = 512 * 1024;
const MAX_TYPED_TEXT: usize = 64 * 1024;
const DESKTOP_REPROBE_INTERVAL: Duration = Duration::from_secs(15);
const DESKTOP_HEALTH_INTERVAL: Duration = Duration::from_secs(5);
/// Consecutive capture failures after which the desktop backend is dropped and re-probed.
const MAX_CAPTURE_ERRORS: u32 = 50;
const CAPTURE_RETRY_DELAY: Duration = Duration::from_millis(100);
/// How long a closed session's dispatcher may wind down before it is aborted.
const DISPATCHER_GRACE: Duration = Duration::from_secs(3);

/// Notifications from session tasks to the connection loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RuntimeEvent {
    /// Capabilities or displays changed; resend `AgentStatusUpdate`.
    StatusChanged,
    /// The desktop backend was dropped; advertise that and re-probe in the background.
    DesktopLost,
}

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
fn status_of(shared: &SharedDesktop, profile: HostProfile) -> (Vec<String>, Vec<DisplayInfo>) {
    match current_desktop(shared) {
        Some(d) => (profile.capabilities(true), d.displays()),
        None => (profile.capabilities(false), Vec::new()),
    }
}

/// Local ceiling on every session, independent of relay-supplied metadata.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostProfile {
    Observer,
    PairedMfa,
    TrustedOperator,
}

impl HostProfile {
    fn local() -> Result<Self> {
        match std::env::var("DESQLO_HOST_PROFILE").as_deref() {
            Err(std::env::VarError::NotPresent) | Ok("observer") => Ok(Self::Observer),
            Ok("paired-mfa") => Ok(Self::PairedMfa),
            Ok("trusted-operator") => Ok(Self::TrustedOperator),
            _ => anyhow::bail!(
                "DESQLO_HOST_PROFILE must be observer, paired-mfa or trusted-operator"
            ),
        }
    }

    fn capabilities(self, desktop: bool) -> Vec<String> {
        let mut caps = capabilities(desktop);
        if self != Self::TrustedOperator {
            caps.retain(|cap| cap == "desktop");
            caps.push("observer".into());
            if self == Self::PairedMfa {
                caps.push("operator-mfa:v1".into());
            }
        }
        caps
    }

    fn permits(self, channel: Channel, kind: u8) -> bool {
        self == Self::TrustedOperator
            || match channel {
                Channel::Control | Channel::Screen | Channel::VisualCache | Channel::Semantic => {
                    true
                }
                Channel::Action => {
                    matches!(kind, packet_kind::ACTION_REQUEST | packet_kind::TASK_UPDATE)
                }
                Channel::Input | Channel::Files | Channel::Shell => false,
            }
    }
}

/// An absolute operator deadline also capped by elapsed time in this process.
/// A clock rollback cannot extend an active grant.
#[derive(Clone, Copy)]
struct OperatorDeadline {
    until: SystemTime,
    limit: Instant,
    unix_secs: u64,
}

impl OperatorDeadline {
    fn new(unix_secs: u64) -> Result<Self> {
        let until = UNIX_EPOCH
            .checked_add(Duration::from_secs(unix_secs))
            .context("operator deadline out of range")?;
        let remaining = until.duration_since(SystemTime::now()).unwrap_or_default();
        let limit = Instant::now()
            .checked_add(remaining)
            .context("operator deadline out of range")?;
        Ok(Self {
            until,
            limit,
            unix_secs,
        })
    }

    fn remaining(self) -> Duration {
        self.limit.saturating_duration_since(Instant::now()).min(
            self.until
                .duration_since(SystemTime::now())
                .unwrap_or_default(),
        )
    }

    async fn wait(self) {
        loop {
            let remaining = self.remaining();
            if remaining.is_zero() {
                return;
            }
            tokio::time::sleep(remaining.min(Duration::from_secs(1))).await;
        }
    }
}

pub struct AgentRuntime {
    jobs: jobs::Registry,
    profile: HostProfile,
    deadline: Option<OperatorDeadline>,
    config: AgentConfig,
    config_path: PathBuf,
    signing_key: SigningKey,
    hostname: String,
    desktop: SharedDesktop,
    desktop_enabled: bool,
    status_tx: mpsc::UnboundedSender<RuntimeEvent>,
    status_rx: mpsc::UnboundedReceiver<RuntimeEvent>,
    /// Background re-probe in flight; yields the (possibly rotated) portal restore token.
    reprobe: Option<JoinHandle<Option<String>>>,
}

impl AgentRuntime {
    pub fn new(config: AgentConfig, config_path: PathBuf, desktop_enabled: bool) -> Result<Self> {
        Self::with_profile(config, config_path, desktop_enabled, HostProfile::local()?)
    }

    pub fn with_profile(
        config: AgentConfig,
        config_path: PathBuf,
        desktop_enabled: bool,
        profile: HostProfile,
    ) -> Result<Self> {
        let signing_key = config.signing_key()?;
        let (status_tx, status_rx) = mpsc::unbounded_channel();
        Ok(Self {
            jobs: Default::default(),
            profile,
            deadline: None,
            config,
            config_path,
            signing_key,
            hostname: local_hostname(),
            desktop: Arc::new(Mutex::new(None)),
            desktop_enabled,
            status_tx,
            status_rx,
            reprobe: None,
        })
    }

    /// Starts a background re-probe when the desktop is gone and probing needs no consent
    /// dialog. Never blocks the connection loop.
    fn maybe_spawn_reprobe(&mut self) {
        if !self.desktop_enabled
            || self.reprobe.is_some()
            || current_desktop(&self.desktop).is_some()
        {
            return;
        }
        let mut config = self.config.clone();
        let config_path = self.config_path.clone();
        let shared = self.desktop.clone();
        let status_tx = self.status_tx.clone();
        self.reprobe = Some(tokio::spawn(async move {
            let env = tokio::task::spawn_blocking(DesktopEnv::detect)
                .await
                .unwrap_or_else(|_| DesktopEnv::from_process());
            if !crate::capture::can_probe_unattended(&env, &config).await {
                return config.wayland_restore_token;
            }
            let before = config.wayland_restore_token.clone();
            let found = crate::capture::probe_desktop_backends_with(&env, &mut config).await;
            if config.wayland_restore_token != before
                && let Err(err) = config.save(&config_path)
            {
                tracing::warn!("failed to persist portal restore token: {err:#}");
            }
            if let Some(b) = found {
                tracing::info!("desktop backend recovered: {}", b.kind);
                *shared.lock().unwrap_or_else(|e| e.into_inner()) = Some(b.into());
                let _ = status_tx.send(RuntimeEvent::StatusChanged);
            }
            config.wayland_restore_token
        }));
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
            tracing::info!(
                "no desktop session available; retaining profile-limited headless access"
            );
        }
        available
    }

    /// Set an absolute UTC cutoff. This can only restrict a locally granted operator profile.
    pub fn with_operator_deadline(mut self, unix_secs: u64) -> Result<Self> {
        if self.profile != HostProfile::TrustedOperator {
            bail!("operator deadline requires DESQLO_HOST_PROFILE=trusted-operator");
        }
        self.deadline = Some(OperatorDeadline::new(unix_secs)?);
        Ok(self)
    }

    /// Connects to the server forever, reconnecting with exponential backoff.
    pub async fn run_forever(mut self) -> Result<()> {
        self.probe_desktop().await;
        if let Some(deadline) = self.deadline {
            // Cancel the whole connection, including stalled sends or reconnect sleeps.
            // ActiveSession::drop closes the dispatcher and releases session resources.
            tokio::select! {
                biased;
                _ = deadline.wait() => {}
                result = self.run_connections() => return result,
            }
            self.profile = HostProfile::Observer;
            self.deadline = None;
            tracing::info!("operator deadline reached, switching to observer access");
        }
        self.run_connections().await
    }

    async fn run_connections(&mut self) -> Result<()> {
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

        let mut inventory = tokio::task::spawn_blocking(crate::discovery::inventory).await?;
        let (mut caps, displays) = status_of(&self.desktop, self.profile);
        caps.extend(inventory.clone());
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
        let report_path = std::env::var_os("DESQLO_TEST_REPORT").map(std::path::PathBuf::from);
        let mut reports = tokio::time::interval(Duration::from_secs(10));
        reports.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut last_summary = None;
        let mut discovery = tokio::time::interval(Duration::from_secs(60));
        discovery.tick().await;
        let mut keepalive = tokio::time::interval(KEEPALIVE_INTERVAL);
        keepalive.tick().await;
        let mut reprobe = tokio::time::interval(DESKTOP_REPROBE_INTERVAL);
        reprobe.tick().await;
        let mut health = tokio::time::interval(DESKTOP_HEALTH_INTERVAL);
        health.tick().await;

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
                _ = reports.tick(), if report_path.is_some() => {
                    let path = report_path.clone().unwrap();
                    if let Ok(Some(summary)) = tokio::task::spawn_blocking(move || crate::monitor::read_summary(&path)).await
                        && last_summary.as_ref() != Some(&summary)
                    {
                        last_summary = Some(summary.clone());
                        if let Err(err) = send_wire(&mut ws_tx, &RelayWireMsg::TestReport {summary}).await {
                            break Err(err);
                        }
                    }
                }
                _ = discovery.tick(), if !inventory.is_empty() => {
                    if let Ok(next) = tokio::task::spawn_blocking(crate::discovery::inventory).await
                        && next != inventory {
                        inventory = next;
                        let (mut capabilities, displays) = status_of(&self.desktop, self.profile);
                        capabilities.extend(inventory.clone());
                        if let Err(err) = send_wire(&mut ws_tx, &RelayWireMsg::AgentStatusUpdate { capabilities, displays }).await {
                            break Err(err);
                        }
                    }
                }
                _ = keepalive.tick() => {
                    if let Err(err) = send_wire(&mut ws_tx, &RelayWireMsg::Ping).await {
                        break Err(err);
                    }
                }
                Some(event) = self.status_rx.recv() => {
                    if event == RuntimeEvent::DesktopLost {
                        self.maybe_spawn_reprobe();
                    }
                    let (mut capabilities, displays) = status_of(&self.desktop, self.profile);
                    capabilities.extend(inventory.clone());
                    let update = RelayWireMsg::AgentStatusUpdate { capabilities, displays };
                    if let Err(err) = send_wire(&mut ws_tx, &update).await {
                        break Err(err);
                    }
                }
                _ = reprobe.tick() => self.maybe_spawn_reprobe(),
                _ = health.tick() => {
                    if let Some(desktop) = current_desktop(&self.desktop)
                        && !desktop.capture.lock().map(|c| c.is_alive()).unwrap_or(false)
                    {
                        tracing::warn!("desktop capture session ended; reverting to profile-limited headless access");
                        report_desktop_lost(&desktop, &self.desktop, &self.status_tx);
                    }
                }
                token = join_reprobe(&mut self.reprobe) => {
                    if let Some(token) = token {
                        self.config.wayland_restore_token = token;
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

        let sender = SessionSender::new(session_id, send, out);
        let (inbound_tx, inbound_rx) = mpsc::channel(MAX_PENDING_PACKETS);
        let ctx = SessionContext {
            provision: None,
            workspace: None,
            jobs: self.jobs.clone(),
            owner: None,
            deadline: self.deadline,
            profile: self.profile,
            sender: sender.clone(),
            desktop: self.desktop.clone(),
            hostname: self.hostname.clone(),
            status_tx: self.status_tx.clone(),
        };
        let dispatcher = tokio::spawn(operator::dispatch(
            ctx,
            inbound_rx,
            self.signing_key.verifying_key().to_bytes(),
            signature.clone(),
            std::env::var_os("DESQLO_OPERATOR_KEY_FILE").map(PathBuf::from),
        ));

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
///
/// The cipher lock is held across the queue send so envelopes enter the outbound channel in
/// `seq` order. That cannot deadlock (the connection loop draining the channel never takes
/// the lock) and cannot hang teardown: a pending send is abandoned as soon as the session is
/// closed, and fails once the connection loop has dropped the receiver.
#[derive(Clone)]
pub struct SessionSender {
    session_id: Arc<str>,
    route: Arc<tokio::sync::Mutex<direct::Route>>,
    heartbeat: watch::Sender<Instant>,
    out: mpsc::Sender<RelayWireMsg>,
    closed: Arc<watch::Sender<bool>>,
}

impl SessionSender {
    fn new(session_id: &str, cipher: SendCipher, out: mpsc::Sender<RelayWireMsg>) -> Self {
        Self {
            session_id: Arc::from(session_id),
            route: Arc::new(tokio::sync::Mutex::new(direct::Route::new(cipher))),
            heartbeat: watch::channel(Instant::now()).0,
            out,
            closed: Arc::new(watch::Sender::new(false)),
        }
    }

    /// Returns `false` once the session is closed or the connection is gone.
    pub async fn send(&self, packet: &FramePacket) -> bool {
        if self.is_closed() {
            return false;
        }
        let mut closed = self.closed.subscribe();
        let send = async {
            let mut route = self.route.lock().await;
            if self.is_closed() {
                return false;
            }
            let Ok(envelope) = route.cipher.encrypt(&packet.encode_packet()) else {
                return false;
            };
            route
                .downlink
                .as_ref()
                .unwrap_or(&self.out)
                .send(RelayWireMsg::RelayEnvelope {
                    session_id: self.session_id.to_string(),
                    envelope,
                })
                .await
                .is_ok()
        };
        tokio::select! {
            sent = send => sent,
            _ = closed.wait_for(|c| *c) => false,
        }
    }

    pub async fn send_json(&self, channel: Channel, kind: u8, meta: serde_json::Value) -> bool {
        match FramePacket::with_json(channel, kind, &meta, Vec::new()) {
            Ok(p) => self.send(&p).await,
            Err(_) => false,
        }
    }

    /// Marks the session closed, failing pending and future sends.
    fn close(&self) {
        self.closed.send_replace(true);
    }

    fn is_closed(&self) -> bool {
        *self.closed.borrow()
    }
}

struct ActiveSession {
    session_id: Arc<str>,
    recv: RecvCipher,
    inbound: Option<mpsc::Sender<FramePacket>>,
    sender: SessionSender,
    dispatcher: Option<JoinHandle<()>>,
}

impl ActiveSession {
    fn deliver(&mut self, envelope: &EncryptedEnvelope) -> Result<()> {
        let plaintext = self.recv.decrypt(envelope)?;
        if plaintext.len() > MAX_VIEWER_PACKET_BYTES {
            bail!("viewer packet exceeds size limit");
        }
        let packet = FramePacket::decode_packet(&plaintext)?;
        if let Some(tx) = &self.inbound {
            // Disconnect on overload instead of dropping ordered input or blocking revocation.
            tx.try_send(packet)
                .map_err(|_| anyhow!("session queue full or closed"))?;
        }
        Ok(())
    }

    /// Stops all session work without blocking the connection loop (see `Drop`).
    fn shutdown(self) {
        drop(self);
    }
}

impl Drop for ActiveSession {
    /// Closes the sender and the dispatcher's inbound queue so it winds down on its own; it
    /// is aborted after [`DISPATCHER_GRACE`]. Either way its [`SessionResources`] guard kills
    /// shells, releases held input, and stops the screen streamer.
    fn drop(&mut self) {
        self.sender.close();
        self.inbound.take();
        let Some(handle) = self.dispatcher.take() else {
            return;
        };
        match tokio::runtime::Handle::try_current() {
            Ok(rt) => {
                rt.spawn(async move {
                    let abort = handle.abort_handle();
                    if tokio::time::timeout(DISPATCHER_GRACE, handle)
                        .await
                        .is_err()
                    {
                        abort.abort();
                    }
                });
            }
            Err(_) => handle.abort(),
        }
    }
}

struct SessionContext {
    jobs: jobs::Registry,
    owner: Option<operator::Owner>,
    provision: Option<mpsc::Sender<serde_json::Value>>,
    workspace: Option<workspace::Workspace>,
    deadline: Option<OperatorDeadline>,
    profile: HostProfile,
    sender: SessionSender,
    desktop: SharedDesktop,
    hostname: String,
    status_tx: mpsc::UnboundedSender<RuntimeEvent>,
}

type SharedVisualCaps =
    Arc<Mutex<Option<(crate::visual::VisualCaps, aether_visual::VisualEncoder)>>>;

/// Per-session resources, released when the dispatcher task ends **or is aborted/dropped**.
/// Nothing here blocks, so it is safe to drop on an async worker thread.
struct SessionResources {
    udp: udp::Negotiation,
    last_inventory: Option<Instant>,
    shells: ShellManager,
    input: Option<Arc<dyn InputBackend>>,
    streamer: Option<JoinHandle<()>>,
    visual: SharedVisualCaps,
    input_focus: Arc<InputFocus>,
}

impl Drop for SessionResources {
    fn drop(&mut self) {
        if let Some(streamer) = self.streamer.take() {
            streamer.abort();
        }
        if let Some(input) = self.input.take() {
            input.release_all();
        }
        self.shells.close_all_detached();
    }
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

async fn run_dispatcher(ctx: SessionContext, mut inbound: mpsc::Receiver<FramePacket>) {
    // PTY readers run on dedicated threads. Backpressure caps buffered output at 2 MiB.
    let (shell_tx, mut shell_rx) = mpsc::channel(64);
    let desktop = current_desktop(&ctx.desktop);
    let visual: SharedVisualCaps = Arc::new(Mutex::new(None));
    let input_focus = Arc::new(InputFocus::new());
    // Created before the first await so cleanup also runs if this task is aborted early.
    let mut res = SessionResources {
        udp: udp::Negotiation::new(),
        last_inventory: None,
        shells: ShellManager::new(shell_tx),
        input: desktop.as_ref().map(|d| d.input.clone()),
        streamer: None,
        visual: visual.clone(),
        input_focus: input_focus.clone(),
    };
    let files = FilesHandler::default();
    let mut aether = crate::aether::AetherRuntime::new(crate::semantic::session_observer(
        desktop.is_some() && ctx.profile == HostProfile::TrustedOperator,
    ));
    if ctx.profile == HostProfile::Observer {
        use aether_state::ActionCapability::{DesktopObserve, SemanticObserve};
        aether.set_policy(aether_state::ExecutionPolicy {
            allowed_capabilities: vec![DesktopObserve, SemanticObserve],
            ..Default::default()
        });
    }
    let caps = ctx.profile.capabilities(desktop.is_some());
    let displays = desktop.as_ref().map(|d| d.displays()).unwrap_or_default();

    let (screen_tx, screen_rx) = mpsc::channel(64);
    res.streamer = desktop.as_ref().map(|d| {
        tokio::spawn(run_screen_streamer(
            ctx.sender.clone(),
            d.clone(),
            ctx.desktop.clone(),
            ctx.status_tx.clone(),
            visual.clone(),
            input_focus.clone(),
            screen_rx,
        ))
    });

    let show_inventory =
        crate::discovery::shared() || ctx.workspace.is_some() || ctx.provision.is_some();
    let detected = if show_inventory {
        crate::discovery::session_inventory().await
    } else {
        serde_json::Value::Null
    };
    let approved = ctx
        .workspace
        .as_ref()
        .map(workspace::Workspace::tools)
        .unwrap_or_default();
    let offer = direct::offer(&ctx.sender, ctx.profile).await;
    ctx.sender
        .send_json(
            Channel::Control,
            packet_kind::SESSION_INFO,
            json!({
                "hostname": ctx.hostname,
                "direct": offer,
 "udp": res.udp.enabled(),
                "environment":ctx.provision.is_some(),
                "text_clipboard": desktop_clipboard_available() && desktop.is_some() && ctx.deadline.is_some()
                    && ctx.profile.permits(Channel::Input, packet_kind::CLIPBOARD_TRANSFER),
                "mac_clipboard": cfg!(all(target_os = "macos", feature = "desktop"))
                    && desktop.is_some() && ctx.deadline.is_some() && ctx.profile.permits(Channel::Input, packet_kind::CLIPBOARD_TRANSFER),
                "codex_tasks": approved.contains(&"codex"),
                "persistent_tasks": ctx.owner.is_some() && !approved.is_empty(),
                "task_tools": approved,
                "agent_tools": approved,
                "inventory_enabled": show_inventory,
                "detected_tools": detected,
                "operator_until": ctx.deadline.map(|deadline| deadline.unix_secs),
                "os": local_os(),
                "capabilities": caps,
                "extensions": [
                    "aether.semantic.v1",
                    "aether.action.v1",
                    VISUAL_CACHE_EXTENSION,
                ],
                "displays": displays,
            }),
        )
        .await;

    let mut closed = ctx.sender.closed.subscribe();
    if ctx.sender.is_closed() {
        return;
    }
    loop {
        tokio::select! {
            biased;
            _ = closed.changed() => break,
            packet = inbound.recv() => {
                let Some(packet) = packet else { break };
                tokio::select! {
                    biased;
                    _ = closed.changed() => break,
                    _ = handle_packet(&ctx, &mut res, &files, &mut aether, desktop.as_ref(), &screen_tx, packet) => {}
                }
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
    // `res` is dropped here: streamer aborted, input released, shells reaped off-thread.
}

async fn handle_packet(
    ctx: &SessionContext,
    res: &mut SessionResources,
    files: &FilesHandler,
    aether: &mut crate::aether::AetherRuntime,
    desktop: Option<&DesktopHandle>,
    screen_tx: &mpsc::Sender<ScreenCmd>,
    packet: FramePacket,
) {
    if ctx
        .deadline
        .is_some_and(|deadline| deadline.remaining().is_zero())
        || !ctx.profile.permits(packet.channel, packet.kind)
    {
        return;
    }
    match packet.channel {
        Channel::Control => {
            if matches!(
                packet.kind,
                packet_kind::UDP_REQUEST | packet_kind::UDP_ANSWER
            ) {
                res.udp.signal(&ctx.sender, &packet);
            } else if packet.kind == packet_kind::AGENT_INVENTORY {
                if packet.payload.is_empty()
                    && packet.meta_json.len() <= 64
                    && (crate::discovery::shared()
                        || ctx.workspace.is_some()
                        || ctx.provision.is_some())
                    && res
                        .last_inventory
                        .is_none_or(|t| t.elapsed() >= Duration::from_secs(3))
                {
                    res.last_inventory = Some(Instant::now());
                    let tools = crate::discovery::session_inventory().await;
                    ctx.sender
                        .send_json(
                            Channel::Control,
                            packet_kind::AGENT_INVENTORY,
                            json!({"detected_tools":tools}),
                        )
                        .await;
                }
            } else if packet.kind == packet_kind::DIRECT_HEARTBEAT {
                ctx.sender.heartbeat.send_replace(Instant::now());
            } else if packet.kind == packet_kind::KEEPALIVE_PING {
                let pong = FramePacket {
                    channel: Channel::Control,
                    kind: packet_kind::KEEPALIVE_PONG,
                    meta_json: packet.meta_json,
                    payload: Vec::new(),
                };
                ctx.sender.send(&pong).await;
            }
        }
        Channel::Shell if packet.kind == packet_kind::ENVIRONMENT => {
            if let Some(tx) = &ctx.provision
                && packet.payload.is_empty()
                && packet.meta_json.len() <= 2048
                && let Ok(request) = packet.parse_meta::<serde_json::Value>()
                && tx.try_send(request).is_err()
            {
                provision::error(
                    &ctx.sender,
                    "Setup busy or unavailable. Reconnect and check host settings.",
                )
                .await;
            }
        }
        Channel::Shell
            if (packet_kind::JOB_START..=packet_kind::JOB_STOP).contains(&packet.kind) =>
        {
            jobs::handle(ctx, packet).await
        }
        Channel::Shell => handle_shell(ctx, &mut res.shells, packet).await,
        Channel::Files => {
            let files = files.clone();
            let response = tokio::task::spawn_blocking(move || files.handle(&packet)).await;
            if let Ok(response) = response {
                ctx.sender.send(&response).await;
            }
        }
        Channel::Input => {
            aether.on_human_input();
            let focus = if packet.kind == packet_kind::MOUSE_MOVE {
                packet
                    .parse_meta::<MouseMoveMeta>()
                    .ok()
                    .map(|m| (m.display_idx, m.x.max(0) as u32, m.y.max(0) as u32))
            } else {
                None
            };
            res.input_focus.note_input(focus);
            if let Some(d) = desktop {
                #[cfg(all(any(target_os = "linux", target_os = "macos"), feature = "desktop"))]
                if packet.kind == packet_kind::CLIPBOARD_TRANSFER {
                    if let Some(deadline) = ctx.deadline {
                        clipboard::transfer(ctx, deadline, d.input.as_ref(), &packet).await;
                    }
                    return;
                }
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
                    .map(|m| ScreenCmd::Ack(m.frame_id, Instant::now())),
                _ => None,
            };
            if let Some(cmd) = cmd {
                let _ = screen_tx.send(cmd).await;
            }
        }
        Channel::Semantic | Channel::Action => {
            aether
                .handle_packet(&ctx.sender, &mut res.shells, desktop, packet)
                .await;
        }
        Channel::VisualCache => {
            handle_visual_cache(ctx, &res.visual, desktop, packet).await;
        }
    }
}

/// Handles `Channel::VisualCache` packets: `CACHE_CAPS` negotiation and
/// `VISUAL_REPAIR_REQUEST` selective recovery.
async fn handle_visual_cache(
    ctx: &SessionContext,
    shared: &SharedVisualCaps,
    desktop: Option<&DesktopHandle>,
    packet: FramePacket,
) {
    match packet.kind {
        packet_kind::CACHE_CAPS => {
            let Some(caps) = crate::visual::VisualCaps::from_packet(&packet) else {
                return;
            };
            tracing::info!(
                "visual cache negotiated: {} entries, {} bytes",
                caps.limits.max_entries,
                caps.limits.max_bytes
            );
            if let Some(ack) = caps.ack_packet() {
                ctx.sender.send(&ack).await;
            }
            if let Ok(mut guard) = shared.lock() {
                *guard = Some((caps, caps.encoder()));
            }
        }
        packet_kind::VISUAL_REPAIR_REQUEST => {
            let Some(repair) = crate::visual::VisualRepair::from_packet(&packet) else {
                return;
            };
            let do_reset = repair.reset;
            let packets = {
                let Ok(mut guard) = shared.lock() else {
                    return;
                };
                let Some((_, encoder)) = guard.as_mut() else {
                    return;
                };
                if do_reset {
                    encoder.reset();
                    None
                } else if repair.requests.is_empty() {
                    return;
                } else {
                    match encoder.repair(&repair.requests) {
                        Ok(frame) if !frame.ops.is_empty() => crate::visual::batch_packets(
                            &frame,
                            crate::visual::BatchInfo {
                                frame_id: frame.seq,
                                display_idx: 0,
                                width: 0,
                                height: 0,
                                repair: true,
                            },
                        )
                        .ok(),
                        Err(err) => {
                            tracing::debug!("visual repair encode failed: {err}");
                            return;
                        }
                        _ => return,
                    }
                }
            };
            // Guard is dropped; safe to await.
            if do_reset {
                if let Some(d) = desktop {
                    emit_visual_keyframe(ctx, shared, d).await;
                }
            } else if let Some(pkts) = packets {
                for p in pkts {
                    if !ctx.sender.send(&p).await {
                        break;
                    }
                }
            }
        }
        _ => {}
    }
}

async fn emit_visual_keyframe(
    ctx: &SessionContext,
    shared: &SharedVisualCaps,
    desktop: &DesktopHandle,
) {
    let capture = desktop.capture.clone();
    let frame = tokio::task::spawn_blocking(move || {
        capture
            .lock()
            .map_err(|_| anyhow!("capture lock poisoned"))
            .and_then(|mut c| c.capture(0))
    })
    .await;
    let Ok(Ok(raw)) = frame else { return };
    let Ok(aframe) = aether_visual::Frame::from_rgba(raw.width, raw.height, raw.rgba) else {
        return;
    };
    let packets = {
        let Ok(mut guard) = shared.lock() else { return };
        let Some((_, encoder)) = guard.as_mut() else {
            return;
        };
        encoder.reset();
        let ef = match encoder.encode(&aframe) {
            Ok(ef) if !ef.ops.is_empty() => ef,
            _ => return,
        };
        crate::visual::batch_packets(
            &ef,
            crate::visual::BatchInfo {
                frame_id: ef.seq,
                display_idx: 0,
                width: raw.width,
                height: raw.height,
                repair: false,
            },
        )
    };
    if let Ok(pkts) = packets {
        for p in pkts {
            if !ctx.sender.send(&p).await {
                break;
            }
        }
    }
}

async fn handle_shell(ctx: &SessionContext, shells: &mut ShellManager, packet: FramePacket) {
    let result = match packet.kind {
        packet_kind::AGENT_OPEN if !packet.payload.is_empty() || packet.meta_json.len() > 32768 => {
            return;
        }
        packet_kind::AGENT_OPEN => match packet.parse_meta::<workspace::Open>() {
            Ok(m) => workspace::launch(ctx, shells, &m).map_err(|e| (m.shell_id, e)),
            Err(_) => return,
        },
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
        if packet.kind == packet_kind::AGENT_OPEN {
            ctx.sender
                .send_json(
                    Channel::Shell,
                    packet_kind::SHELL_EXIT,
                    json!({"shell_id":shell_id,"code":null}),
                )
                .await;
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
    Ack(u64, Instant),
}

/// The display to stream for a viewer request: `requested` if it exists, otherwise the
/// primary (or first) display, or `None` when there are no displays at all.
fn resolve_display(requested: u32, displays: &[DisplayInfo]) -> Option<u32> {
    if (requested as usize) < displays.len() {
        return Some(requested);
    }
    let fallback = displays.iter().position(|d| d.is_primary).unwrap_or(0);
    (!displays.is_empty()).then_some(fallback as u32)
}

/// Streaming state of one session's screen streamer.
struct StreamState {
    encoder: Option<TileEncoder>,
    active: Option<u32>,
    in_flight: ScreenWindow,
    /// `(display_idx, width, height)` last announced with `DISPLAY_LIST`.
    last_dims: Option<(u32, u32, u32)>,
}

impl StreamState {
    fn new() -> Self {
        Self {
            encoder: Some(TileEncoder::new(TILE_SIZE)),
            active: None,
            in_flight: ScreenWindow::new(),
            last_dims: None,
        }
    }

    /// Switches display; forces a keyframe and a fresh `DISPLAY_LIST` on the next frame.
    fn select(&mut self, display_idx: u32) {
        self.active = Some(display_idx);
        self.last_dims = None;
        self.in_flight = ScreenWindow::new();
        if let Some(e) = self.encoder.as_mut() {
            e.reset();
        }
    }

    fn apply(&mut self, cmd: ScreenCmd, desktop: &DesktopHandle) {
        match cmd {
            ScreenCmd::Select(idx) => {
                let displays = desktop.displays();
                match resolve_display(idx, &displays) {
                    Some(resolved) => {
                        if resolved != idx {
                            tracing::debug!(
                                "viewer selected unknown display {idx}; using {resolved}"
                            );
                        }
                        self.select(resolved);
                    }
                    None => tracing::debug!("viewer selected display {idx} but none exist"),
                }
            }
            ScreenCmd::Keyframe => {
                if let Some(e) = self.encoder.as_mut() {
                    e.reset();
                }
            }
            ScreenCmd::Stop => {
                self.active = None;
                self.in_flight = ScreenWindow::new();
            }
            ScreenCmd::Ack(frame_id, received) => self.in_flight.ack(frame_id, received),
        }
    }
}

#[derive(Clone, Copy)]
struct FocusSnapshot {
    last_activity: Instant,
    pointer: Option<(u32, u32, u32)>,
}

/// Tracks recent human input so the screen streamer wakes immediately into an
/// active 60 fps burst and prioritizes tiles around the latest pointer coordinates.
struct InputFocus {
    state: Mutex<FocusSnapshot>,
    wake: tokio::sync::Notify,
}

impl InputFocus {
    fn new() -> Self {
        Self {
            state: Mutex::new(FocusSnapshot {
                last_activity: Instant::now() - ACTIVE_BURST_WINDOW,
                pointer: None,
            }),
            wake: tokio::sync::Notify::new(),
        }
    }

    fn note_input(&self, pointer: Option<(u32, u32, u32)>) {
        if let Ok(mut g) = self.state.lock() {
            g.last_activity = Instant::now();
            if pointer.is_some() {
                g.pointer = pointer;
            }
        }
        self.wake.notify_one();
    }

    fn note_damage(&self) {
        if let Ok(mut g) = self.state.lock() {
            g.last_activity = Instant::now();
        }
    }

    fn snapshot(&self) -> (Instant, Option<(u32, u32, u32)>) {
        self.state
            .lock()
            .map(|g| (g.last_activity, g.pointer))
            .unwrap_or_else(|_| (Instant::now() - ACTIVE_BURST_WINDOW, None))
    }
}

/// Drops `desktop` from the shared slot (unless a newer backend already replaced it) and
/// tells the runtime to advertise the loss and re-probe.
fn report_desktop_lost(
    desktop: &DesktopHandle,
    shared: &SharedDesktop,
    status_tx: &mpsc::UnboundedSender<RuntimeEvent>,
) {
    if let Ok(mut d) = shared.lock()
        && d.as_ref()
            .is_some_and(|cur| Arc::ptr_eq(&cur.capture, &desktop.capture))
    {
        *d = None;
    }
    let _ = status_tx.send(RuntimeEvent::DesktopLost);
}

/// Streams dirty tiles of the selected display with an adaptive byte budget and at most three
/// un-acknowledged frames (viewer-paced backpressure).
///
/// Capture failures are retried; after [`MAX_CAPTURE_ERRORS`] in a row (or immediately for
/// [`DesktopLost`]) the backend is dropped and the runtime re-probes in the background.
async fn run_screen_streamer(
    sender: SessionSender,
    desktop: DesktopHandle,
    shared: SharedDesktop,
    status_tx: mpsc::UnboundedSender<RuntimeEvent>,
    visual: SharedVisualCaps,
    input_focus: Arc<InputFocus>,
    mut cmds: mpsc::Receiver<ScreenCmd>,
) {
    let mut state = StreamState::new();
    let mut next_frame_id: u64 = 1;
    let mut consecutive_errors = 0u32;

    loop {
        if sender.is_closed() {
            return;
        }

        // Block for a command while idle or saturated; otherwise just drain pending ones.
        let saturated = state.in_flight.full();
        if state.active.is_none() || saturated {
            let wait = if state.active.is_none() {
                Duration::from_secs(3600)
            } else {
                Duration::from_millis(100)
            };
            match tokio::time::timeout(wait, cmds.recv()).await {
                Ok(Some(cmd)) => {
                    if matches!(cmd, ScreenCmd::Keyframe | ScreenCmd::Select(_))
                        && let Ok(mut vg) = visual.lock()
                        && let Some((_, ve)) = vg.as_mut()
                    {
                        ve.reset();
                    }
                    state.apply(cmd, &desktop);
                }
                Ok(None) => return,
                Err(_) => {}
            }
        }
        while let Ok(cmd) = cmds.try_recv() {
            if matches!(cmd, ScreenCmd::Keyframe | ScreenCmd::Select(_))
                && let Ok(mut vg) = visual.lock()
                && let Some((_, ve)) = vg.as_mut()
            {
                ve.reset();
            }
            state.apply(cmd, &desktop);
        }
        state.in_flight.expire(Instant::now());
        let Some(display_idx) = state.active else {
            continue;
        };
        if state.in_flight.full() {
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
                if err.downcast_ref::<DesktopLost>().is_some() {
                    tracing::warn!("desktop capture lost: {err:#}");
                    report_desktop_lost(&desktop, &shared, &status_tx);
                    return;
                }
                // The display set shrank under us: switch displays, not a capture failure.
                let displays = desktop.displays();
                if (display_idx as usize) >= displays.len() {
                    match resolve_display(display_idx, &displays) {
                        Some(idx) => state.select(idx),
                        None => state.active = None,
                    }
                    continue;
                }
                consecutive_errors += 1;
                tracing::debug!("capture failed ({consecutive_errors}): {err:#}");
                if consecutive_errors >= MAX_CAPTURE_ERRORS {
                    tracing::warn!("desktop capture failing persistently, re-probing: {err:#}");
                    report_desktop_lost(&desktop, &shared, &status_tx);
                    return;
                }
                tokio::time::sleep(CAPTURE_RETRY_DELAY).await;
                continue;
            }
            Err(_) => return,
        };

        let dims = (display_idx, frame.width, frame.height);
        if state.last_dims != Some(dims) {
            state.last_dims = Some(dims);
            if let Some(enc) = state.encoder.as_mut() {
                enc.reset();
            }
            if let Ok(mut vg) = visual.lock()
                && let Some((_, ve)) = vg.as_mut()
            {
                ve.reset();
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

        // Visual cache path: use VisualEncoder when negotiated.
        let visual_active = visual.lock().map(|g| g.is_some()).unwrap_or(false);
        if visual_active {
            let visual_clone = visual.clone();
            let rgba = frame.rgba.clone();
            let (w, h) = (frame.width, frame.height);
            let fid = next_frame_id;
            let (_, focus) = input_focus.snapshot();
            let result = tokio::task::spawn_blocking(move || {
                let Ok(mut guard) = visual_clone.lock() else {
                    return None;
                };
                let (_, encoder) = guard.as_mut()?;
                if let Some((f_disp, fx, fy)) = focus
                    && f_disp == display_idx
                {
                    encoder.set_focus(Some((fx, fy)));
                }
                let aframe = aether_visual::Frame::from_rgba(w, h, rgba).ok()?;
                let mut ef = encoder.encode(&aframe).ok()?;
                let mut active_damage = !ef.ops.is_empty();
                if ef.ops.is_empty()
                    && encoder.has_pending_refinement()
                    && let Some(rf) = encoder.refine_settled(REFINE_BATCH_TILES).ok().flatten()
                {
                    ef = rf;
                    active_damage = false;
                }
                if ef.ops.is_empty() {
                    return Some((Vec::new(), false));
                }
                let info = crate::visual::BatchInfo {
                    frame_id: fid,
                    display_idx,
                    width: w,
                    height: h,
                    repair: false,
                };
                let pkts = crate::visual::batch_packets(&ef, info).ok()?;
                Some((pkts, active_damage))
            })
            .await;
            if let Ok(Some((pkts, active_damage))) = result
                && !pkts.is_empty()
            {
                if active_damage {
                    input_focus.note_damage();
                }
                next_frame_id += 1;
                let queued = Instant::now();
                let mut bytes = 0;
                for p in pkts {
                    bytes += 6 + p.meta_json.len() + p.payload.len();
                    if !sender.send(&p).await {
                        return;
                    }
                }
                state.in_flight.sent(fid, bytes, queued);
            }
        } else {
            // Baseline Screen channel path.
            let Some(mut enc) = state.encoder.take() else {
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
            state.encoder = Some(enc);

            if !tiles.is_empty() {
                input_focus.note_damage();
                let queued = Instant::now();
                let mut bytes = 0;
                for tile in tiles {
                    let Ok(packet) = FramePacket::with_json(
                        Channel::Screen,
                        packet_kind::TILE_UPDATE,
                        &tile.meta,
                        tile.data,
                    ) else {
                        continue;
                    };
                    bytes += 6 + packet.meta_json.len() + packet.payload.len();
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
                state.in_flight.sent(frame_id, bytes, queued);
            }
        }

        let elapsed = started.elapsed();
        let (last_act, _) = input_focus.snapshot();
        let interval = if last_act.elapsed() < ACTIVE_BURST_WINDOW {
            ACTIVE_FRAME_INTERVAL
        } else {
            FRAME_INTERVAL
        };
        if let Some(remaining) = interval.checked_sub(elapsed) {
            tokio::select! {
                _ = tokio::time::sleep(remaining) => {},
                _ = input_focus.wake.notified() => {},
            }
        }
    }
}

/// Resolves when the background re-probe finishes (never, if none is running) with its
/// restore token, or `None` if the task failed.
async fn join_reprobe(task: &mut Option<JoinHandle<Option<String>>>) -> Option<Option<String>> {
    let Some(handle) = task.as_mut() else {
        return std::future::pending().await;
    };
    let result = handle.await.ok();
    *task = None;
    result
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

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

    use desqlo_proto::SessionRole;

    use super::*;

    #[test]
    fn observer_denies_privileged_channels() {
        let profile = HostProfile::Observer;
        for channel in [Channel::Shell, Channel::Files, Channel::Input] {
            assert!(!profile.permits(channel, 0));
            assert!(HostProfile::TrustedOperator.permits(channel, 0));
        }
        assert!(!profile.permits(Channel::Action, packet_kind::APPROVAL_DECISION));
        assert!(profile.permits(Channel::Semantic, packet_kind::SEMANTIC_QUERY));
        assert_eq!(profile.capabilities(false), ["observer"]);
    }
    use crate::capture::RawFrame;
    use crate::input::InputEvent;

    const WAIT: Duration = Duration::from_secs(10);

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Mode {
        Ok,
        Transient,
        Lost,
    }

    struct FakeCapture {
        displays: Vec<DisplayInfo>,
        mode: Arc<Mutex<Mode>>,
        /// Fail with a transient error for this many calls first.
        fail_first: u32,
        calls: Arc<AtomicUsize>,
        max_idx: Arc<AtomicU32>,
    }

    impl CaptureBackend for FakeCapture {
        fn displays(&self) -> Vec<DisplayInfo> {
            self.displays.clone()
        }

        fn capture(&mut self, display_idx: u32) -> Result<RawFrame> {
            let n = self.calls.fetch_add(1, Ordering::SeqCst) as u32;
            self.max_idx.fetch_max(display_idx, Ordering::SeqCst);
            if display_idx as usize >= self.displays.len() {
                bail!("no display {display_idx}");
            }
            if n < self.fail_first {
                bail!("BadMatch (transient)");
            }
            match *self.mode.lock().unwrap() {
                Mode::Ok => Ok(RawFrame {
                    width: 64,
                    height: 32,
                    rgba: vec![(n % 251) as u8; 64 * 32 * 4],
                }),
                Mode::Transient => bail!("BadMatch (transient)"),
                Mode::Lost => Err(DesktopLost("stream closed".into()).into()),
            }
        }
    }

    #[derive(Default)]
    struct FakeInput {
        events: Mutex<Vec<InputEvent>>,
    }

    impl InputBackend for FakeInput {
        fn send(&self, event: InputEvent) {
            self.events.lock().unwrap().push(event);
        }
    }

    // Used only by the encrypted browser fixture. No live desktop or general clipboard.
    #[cfg(all(target_os = "macos", feature = "desktop"))]
    #[tokio::test]
    #[ignore = "requires a disposable loopback test gateway"]
    async fn clipboard_browser_fixture() {
        struct Pad;
        impl InputBackend for Pad {
            fn send(&self, event: InputEvent) {
                if let InputEvent::Key {
                    key: UnifiedKey::Char('c'),
                    down: true,
                } = event
                {
                    clipboard::simulate_copy();
                }
            }
        }
        let path = PathBuf::from(std::env::var_os("DESQLO_FIXTURE_CONFIG").unwrap());
        let config = AgentConfig::load(&path).unwrap();
        assert!(
            config
                .server_url
                .strip_prefix("http://127.0.0.1:")
                .unwrap()
                .parse::<u16>()
                .is_ok()
        );
        assert!(std::env::var_os("DESQLO_OPERATOR_KEY_FILE").is_some());
        let mut agent = AgentRuntime::new(config, path, false).unwrap();
        let mut handle = fixture(Mode::Ok, 0).handle;
        handle.input = Arc::new(Pad);
        agent.desktop = Arc::new(Mutex::new(Some(handle)));
        agent.deadline = Some(
            OperatorDeadline::new(
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_secs()
                    + 90,
            )
            .unwrap(),
        );
        agent.run_forever().await.unwrap();
    }

    struct Fixture {
        handle: DesktopHandle,
        shared: SharedDesktop,
        mode: Arc<Mutex<Mode>>,
        calls: Arc<AtomicUsize>,
        max_idx: Arc<AtomicU32>,
        input: Arc<FakeInput>,
    }

    fn fixture(mode: Mode, fail_first: u32) -> Fixture {
        let mode = Arc::new(Mutex::new(mode));
        let calls = Arc::new(AtomicUsize::new(0));
        let max_idx = Arc::new(AtomicU32::new(0));
        let input = Arc::new(FakeInput::default());
        let display = |index: u32, is_primary: bool| DisplayInfo {
            index,
            name: format!("D{index}"),
            width: 64,
            height: 32,
            is_primary,
        };
        let handle = DesktopHandle::from(DesktopBackends {
            kind: "fake",
            capture: Box::new(FakeCapture {
                displays: vec![display(0, false), display(1, true)],
                mode: mode.clone(),
                fail_first,
                calls: calls.clone(),
                max_idx: max_idx.clone(),
            }),
            input: input.clone(),
        });
        let shared = Arc::new(Mutex::new(Some(handle.clone())));
        Fixture {
            handle,
            shared,
            mode,
            calls,
            max_idx,
            input,
        }
    }

    /// An agent-side sender plus the viewer-side cipher that can read what it sends.
    fn test_sender(capacity: usize) -> (SessionSender, mpsc::Receiver<RelayWireMsg>, RecvCipher) {
        let secret = [7u8; 32];
        let nonce = [9u8; 16];
        let (send, _) = SessionCipher::from_shared_secret(&secret, &nonce, SessionRole::Responder)
            .unwrap()
            .split();
        let (_, recv) = SessionCipher::from_shared_secret(&secret, &nonce, SessionRole::Initiator)
            .unwrap()
            .split();
        let (out, rx) = mpsc::channel(capacity);
        (SessionSender::new("test-session", send, out), rx, recv)
    }

    async fn next_packet(
        rx: &mut mpsc::Receiver<RelayWireMsg>,
        recv: &mut RecvCipher,
    ) -> Option<FramePacket> {
        let msg = tokio::time::timeout(WAIT, rx.recv()).await.ok()??;
        let RelayWireMsg::RelayEnvelope { envelope, .. } = msg else {
            panic!("unexpected wire message {msg:?}");
        };
        Some(FramePacket::decode_packet(&recv.decrypt(&envelope).unwrap()).unwrap())
    }

    async fn next_packet_where(
        rx: &mut mpsc::Receiver<RelayWireMsg>,
        recv: &mut RecvCipher,
        what: &str,
        pred: impl Fn(&FramePacket) -> bool,
    ) -> FramePacket {
        loop {
            let p = next_packet(rx, recv)
                .await
                .unwrap_or_else(|| panic!("no {what} packet"));
            if pred(&p) {
                return p;
            }
        }
    }

    fn meta(p: &FramePacket) -> serde_json::Value {
        p.parse_meta().unwrap()
    }

    fn screen_packet(kind: u8, meta: serde_json::Value) -> FramePacket {
        FramePacket::with_json(Channel::Screen, kind, &meta, Vec::new()).unwrap()
    }

    #[test]
    fn test_resolve_display() {
        let d = |index, is_primary| DisplayInfo {
            index,
            name: String::new(),
            width: 1,
            height: 1,
            is_primary,
        };
        let displays = vec![d(0, false), d(1, true), d(2, false)];
        assert_eq!(resolve_display(2, &displays), Some(2));
        assert_eq!(resolve_display(3, &displays), Some(1));
        assert_eq!(resolve_display(u32::MAX, &displays), Some(1));
        assert_eq!(resolve_display(5, &displays[..1]), Some(0));
        assert_eq!(resolve_display(0, &[]), None);
    }

    #[tokio::test]
    async fn test_send_never_hangs_after_close_or_disconnect() {
        let (sender, rx, _) = test_sender(1);
        assert!(sender.send_json(Channel::Control, 1, json!({})).await);
        // The outbound queue is full and nobody drains it: the next send parks...
        let pending = tokio::spawn({
            let sender = sender.clone();
            async move { sender.send_json(Channel::Control, 1, json!({})).await }
        });
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!pending.is_finished());
        // ...until the session is closed, which fails it promptly.
        sender.close();
        let sent = tokio::time::timeout(Duration::from_secs(2), pending)
            .await
            .expect("send hung after close")
            .unwrap();
        assert!(!sent);
        assert!(!sender.send_json(Channel::Control, 1, json!({})).await);
        drop(rx);

        // A parked send also fails once the connection loop drops the receiver.
        let (sender, rx, _) = test_sender(1);
        assert!(sender.send_json(Channel::Control, 1, json!({})).await);
        let pending = tokio::spawn({
            let sender = sender.clone();
            async move { sender.send_json(Channel::Control, 1, json!({})).await }
        });
        tokio::time::sleep(Duration::from_millis(100)).await;
        drop(rx);
        let sent = tokio::time::timeout(Duration::from_secs(2), pending)
            .await
            .expect("send hung after disconnect")
            .unwrap();
        assert!(!sent);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn test_invalid_display_selection_is_clamped() {
        let f = fixture(Mode::Ok, 0);
        let (sender, mut rx, mut recv) = test_sender(256);
        let (status_tx, mut status_rx) = mpsc::unbounded_channel();
        let (cmd_tx, cmd_rx) = mpsc::channel(64);
        let streamer = tokio::spawn(run_screen_streamer(
            sender.clone(),
            f.handle.clone(),
            f.shared.clone(),
            status_tx,
            Arc::new(Mutex::new(None)),
            Arc::new(InputFocus::new()),
            cmd_rx,
        ));

        cmd_tx.try_send(ScreenCmd::Select(99)).unwrap();
        let list = next_packet(&mut rx, &mut recv).await.expect("DISPLAY_LIST");
        assert_eq!(list.kind, packet_kind::DISPLAY_LIST);
        assert_eq!(
            meta(&list)["active"],
            json!(1),
            "falls back to the primary display"
        );
        assert_eq!(meta(&list)["displays"].as_array().unwrap().len(), 2);
        let end = next_packet_where(&mut rx, &mut recv, "FRAME_END", |p| {
            p.kind == packet_kind::FRAME_END
        })
        .await;
        assert_eq!(meta(&end)["display_idx"], json!(1));
        assert!(
            f.max_idx.load(Ordering::SeqCst) <= 1,
            "captured a bogus display"
        );

        // Switching to a valid display works normally.
        cmd_tx.try_send(ScreenCmd::Select(0)).unwrap();
        let list = next_packet_where(&mut rx, &mut recv, "DISPLAY_LIST", |p| {
            p.kind == packet_kind::DISPLAY_LIST
        })
        .await;
        assert_eq!(meta(&list)["active"], json!(0));

        assert!(current_desktop(&f.shared).is_some());
        assert!(status_rx.try_recv().is_err());
        sender.close();
        streamer.abort();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn test_transient_capture_errors_keep_desktop() {
        let f = fixture(Mode::Ok, MAX_CAPTURE_ERRORS - 5);
        let (sender, mut rx, mut recv) = test_sender(256);
        let (status_tx, mut status_rx) = mpsc::unbounded_channel();
        let (cmd_tx, cmd_rx) = mpsc::channel(64);
        let streamer = tokio::spawn(run_screen_streamer(
            sender.clone(),
            f.handle.clone(),
            f.shared.clone(),
            status_tx,
            Arc::new(Mutex::new(None)),
            Arc::new(InputFocus::new()),
            cmd_rx,
        ));
        cmd_tx.try_send(ScreenCmd::Select(0)).unwrap();
        next_packet_where(&mut rx, &mut recv, "FRAME_END", |p| {
            p.kind == packet_kind::FRAME_END
        })
        .await;
        assert!(current_desktop(&f.shared).is_some());
        assert!(status_rx.try_recv().is_err());
        sender.close();
        streamer.abort();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn test_persistent_capture_errors_drop_desktop_and_request_reprobe() {
        let f = fixture(Mode::Transient, 0);
        let (sender, _rx, _) = test_sender(256);
        let (status_tx, mut status_rx) = mpsc::unbounded_channel();
        let (cmd_tx, cmd_rx) = mpsc::channel(64);
        let streamer = tokio::spawn(run_screen_streamer(
            sender,
            f.handle.clone(),
            f.shared.clone(),
            status_tx,
            Arc::new(Mutex::new(None)),
            Arc::new(InputFocus::new()),
            cmd_rx,
        ));
        cmd_tx.try_send(ScreenCmd::Select(0)).unwrap();
        let event = tokio::time::timeout(Duration::from_secs(20), status_rx.recv())
            .await
            .expect("desktop never reported lost");
        assert_eq!(event, Some(RuntimeEvent::DesktopLost));
        assert!(current_desktop(&f.shared).is_none());
        assert!(f.calls.load(Ordering::SeqCst) >= MAX_CAPTURE_ERRORS as usize);
        tokio::time::timeout(WAIT, streamer).await.unwrap().unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn test_closed_capture_session_is_lost_immediately() {
        let f = fixture(Mode::Ok, 0);
        // A newer backend already replaced this one: losing the old one must not clear it.
        let newer = fixture(Mode::Ok, 0);
        *f.shared.lock().unwrap() = Some(newer.handle.clone());

        let (sender, mut rx, mut recv) = test_sender(256);
        let (status_tx, mut status_rx) = mpsc::unbounded_channel();
        let (cmd_tx, cmd_rx) = mpsc::channel(64);
        let streamer = tokio::spawn(run_screen_streamer(
            sender,
            f.handle.clone(),
            f.shared.clone(),
            status_tx,
            Arc::new(Mutex::new(None)),
            Arc::new(InputFocus::new()),
            cmd_rx,
        ));
        cmd_tx.try_send(ScreenCmd::Select(0)).unwrap();
        next_packet_where(&mut rx, &mut recv, "FRAME_END", |p| {
            p.kind == packet_kind::FRAME_END
        })
        .await;

        let before = f.calls.load(Ordering::SeqCst);
        *f.mode.lock().unwrap() = Mode::Lost;
        cmd_tx.try_send(ScreenCmd::Ack(1, Instant::now())).unwrap();
        let event = tokio::time::timeout(Duration::from_secs(2), status_rx.recv())
            .await
            .expect("closed session not reported promptly");
        assert_eq!(event, Some(RuntimeEvent::DesktopLost));
        assert!(
            f.calls.load(Ordering::SeqCst) - before < 5,
            "retried a closed session"
        );
        tokio::time::timeout(WAIT, streamer).await.unwrap().unwrap();
        let current = current_desktop(&f.shared).expect("newer backend was cleared");
        assert!(Arc::ptr_eq(&current.capture, &newer.handle.capture));

        // When it is the current backend, it is cleared.
        let f = fixture(Mode::Lost, 0);
        let (sender, _rx, _) = test_sender(256);
        let (status_tx, mut status_rx) = mpsc::unbounded_channel();
        let (cmd_tx, cmd_rx) = mpsc::channel(64);
        let _streamer = tokio::spawn(run_screen_streamer(
            sender,
            f.handle.clone(),
            f.shared.clone(),
            status_tx,
            Arc::new(Mutex::new(None)),
            Arc::new(InputFocus::new()),
            cmd_rx,
        ));
        cmd_tx.try_send(ScreenCmd::Select(1)).unwrap();
        let event = tokio::time::timeout(Duration::from_secs(2), status_rx.recv())
            .await
            .expect("closed session not reported promptly");
        assert_eq!(event, Some(RuntimeEvent::DesktopLost));
        assert!(current_desktop(&f.shared).is_none());
    }

    #[cfg(unix)]
    fn process_gone(pid: i32) -> bool {
        let deadline = Instant::now() + WAIT;
        while Instant::now() < deadline {
            if unsafe { libc::kill(pid, 0) } != 0 {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn test_aborted_dispatcher_still_cleans_up() {
        let f = fixture(Mode::Ok, 0);
        let (sender, mut rx, mut recv) = test_sender(256);
        let (status_tx, _status_rx) = mpsc::unbounded_channel();
        let ctx = SessionContext {
            provision: None,
            workspace: None,
            jobs: Default::default(),
            owner: None,
            deadline: None,
            profile: HostProfile::TrustedOperator,
            sender: sender.clone(),
            desktop: f.shared.clone(),
            hostname: "test".into(),
            status_tx,
        };
        let (inbound_tx, inbound_rx) = mpsc::channel(MAX_PENDING_PACKETS);
        let dispatcher = tokio::spawn(run_dispatcher(ctx, inbound_rx));

        let info = next_packet(&mut rx, &mut recv).await.expect("SESSION_INFO");
        assert_eq!(info.kind, packet_kind::SESSION_INFO);

        // A live shell that reports its PID.
        let shell = |kind, payload: &[u8]| {
            FramePacket::with_json(
                Channel::Shell,
                kind,
                &json!({ "shell_id": "s1", "cols": 80, "rows": 24 }),
                payload.to_vec(),
            )
            .unwrap()
        };
        inbound_tx
            .try_send(shell(packet_kind::SHELL_OPEN, b""))
            .unwrap();
        inbound_tx
            .try_send(shell(packet_kind::SHELL_DATA, b"echo DESQLO_PID=$$\n"))
            .unwrap();
        // Streaming, and a held key.
        inbound_tx
            .try_send(screen_packet(
                packet_kind::SELECT_DISPLAY,
                json!({ "display_idx": 0 }),
            ))
            .unwrap();
        inbound_tx
            .try_send(
                FramePacket::with_json(
                    Channel::Input,
                    packet_kind::KEY_EVENT,
                    &json!({ "key": "Shift", "down": true }),
                    Vec::new(),
                )
                .unwrap(),
            )
            .unwrap();

        let mut output = String::new();
        let mut frame_seen = false;
        let pid = loop {
            let p = next_packet(&mut rx, &mut recv)
                .await
                .unwrap_or_else(|| panic!("no shell PID; output so far: {output:?}"));
            if p.kind == packet_kind::FRAME_END && p.channel == Channel::Screen {
                frame_seen = true;
                cmd_ack(&inbound_tx, &p);
            }
            if p.channel == Channel::Shell && p.kind == packet_kind::SHELL_DATA {
                output.push_str(&String::from_utf8_lossy(&p.payload));
            }
            let parsed = output.split("DESQLO_PID=").skip(1).find_map(|rest| {
                let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
                // A PTY packet can end in the middle of a PID.
                if !rest[digits.len()..].starts_with(['\r', '\n']) {
                    return None;
                }
                digits.parse::<i32>().ok()
            });
            if let (Some(pid), true) = (parsed, frame_seen) {
                break pid;
            }
        };
        assert!(
            unsafe { libc::kill(pid, 0) } == 0,
            "shell {pid} not running"
        );

        // Abort without closing the session first: the guard must still clean up.
        let started = Instant::now();
        dispatcher.abort();
        let _ = dispatcher.await;
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "abort blocked on cleanup"
        );

        assert!(process_gone(pid), "shell {pid} survived dispatcher abort");
        let events = f.input.events.lock().unwrap().clone();
        assert!(
            events.contains(&InputEvent::ReleaseAll),
            "held input not released: {events:?}"
        );
        // The streamer was aborted too: captures stop.
        tokio::time::sleep(Duration::from_millis(300)).await;
        let calls = f.calls.load(Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(
            f.calls.load(Ordering::SeqCst),
            calls,
            "streamer still capturing"
        );
    }

    fn cmd_ack(inbound: &mpsc::Sender<FramePacket>, frame_end: &FramePacket) {
        let id = meta(frame_end)["frame_id"].clone();
        let _ = inbound.try_send(screen_packet(
            packet_kind::FRAME_ACK,
            json!({ "frame_id": id }),
        ));
    }

    #[tokio::test]
    async fn inbound_limits_reject_overload_without_waiting() {
        let (sender, _rx, recv) = test_sender(4);
        let (tx, mut packets) = mpsc::channel(1);
        let (mut cipher, _) =
            SessionCipher::from_shared_secret(&[7; 32], &[9; 16], SessionRole::Responder)
                .unwrap()
                .split();
        let mut session = ActiveSession {
            session_id: Arc::from("s"),
            recv,
            inbound: Some(tx),
            sender,
            dispatcher: None,
        };
        let data = screen_packet(packet_kind::FRAME_ACK, json!({})).encode_packet();
        session.deliver(&cipher.encrypt(&data).unwrap()).unwrap();
        assert!(session.deliver(&cipher.encrypt(&data).unwrap()).is_err());
        assert!(packets.try_recv().is_ok());
        let mut large = data;
        large.resize(MAX_VIEWER_PACKET_BYTES + 1, 0);
        assert!(session.deliver(&cipher.encrypt(&large).unwrap()).is_err());
        assert!(packets.try_recv().is_err());
    }

    #[tokio::test]
    async fn test_dropping_active_session_closes_sender() {
        let (sender, _rx, _) = test_sender(4);
        let (inbound_tx, mut inbound_rx) = mpsc::channel::<FramePacket>(MAX_PENDING_PACKETS);
        let dispatcher = tokio::spawn(async move { while inbound_rx.recv().await.is_some() {} });
        let (_, recv) =
            SessionCipher::from_shared_secret(&[1; 32], &[2; 16], SessionRole::Responder)
                .unwrap()
                .split();
        let session = ActiveSession {
            session_id: Arc::from("s"),
            recv,
            inbound: Some(inbound_tx),
            sender: sender.clone(),
            dispatcher: Some(dispatcher),
        };
        drop(session);
        assert!(sender.is_closed());
        assert!(!sender.send_json(Channel::Control, 1, json!({})).await);
    }
}
