//! Wayland desktop backend: XDG `RemoteDesktop` + `ScreenCast` portal session with PipeWire
//! frame capture and portal-based input injection (works on GNOME, KDE, and wlroots portals).

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use ashpd::desktop::PersistMode;
use ashpd::desktop::Session;
use ashpd::desktop::remote_desktop::{
    Axis, DeviceType, KeyState, RemoteDesktop, SelectDevicesOptions,
};
use ashpd::desktop::screencast::{CursorMode, Screencast, SelectSourcesOptions, SourceType};
use desqlo_proto::DisplayInfo;
use tokio::sync::mpsc;

use super::pipewire::{FrameSlot, PipeWireCapture, logical_size};
use crate::capture::DesktopBackends;
use crate::config::AgentConfig;
use crate::input::{HeldInputs, InputBackend, InputEvent};
use crate::keymap::{char_to_keysym, unified_to_keysym};

/// Time allowed for the user to answer the portal consent dialog.
const CONSENT_TIMEOUT: Duration = Duration::from_secs(120);

struct StreamTarget {
    node_id: u32,
    /// Logical stream size reported by the portal (input coordinate space); `None` when
    /// missing or zero, in which case the pointer maps 1:1 to frame pixels.
    logical: Option<(f64, f64)>,
    slot: Arc<FrameSlot>,
}

pub struct PortalInput {
    tx: mpsc::UnboundedSender<InputEvent>,
}

impl InputBackend for PortalInput {
    fn send(&self, event: InputEvent) {
        let _ = self.tx.send(event);
    }
}

/// Starts a portal session (prompting for consent unless a valid restore token is stored),
/// opens PipeWire streams for every shared monitor, and stores the new restore token.
pub async fn probe(config: &mut AgentConfig) -> Result<DesktopBackends> {
    tokio::time::timeout(CONSENT_TIMEOUT, start_session(config))
        .await
        .map_err(|_| anyhow!("timed out waiting for screen-sharing consent"))?
}

async fn start_session(config: &mut AgentConfig) -> Result<DesktopBackends> {
    let remote = RemoteDesktop::new()
        .await
        .context("RemoteDesktop portal unavailable")?;
    let screencast = Screencast::new()
        .await
        .context("ScreenCast portal unavailable")?;
    tracing::debug!(
        "portal: RemoteDesktop v{}, ScreenCast v{}",
        remote.version(),
        screencast.version()
    );
    let session = remote.create_session(Default::default()).await?;
    tracing::debug!("portal: session created; selecting devices");

    remote
        .select_devices(
            &session,
            SelectDevicesOptions::default()
                .set_devices(DeviceType::KEYBOARD | DeviceType::POINTER)
                .set_persist_mode(PersistMode::ExplicitlyRevoked)
                .set_restore_token(config.wayland_restore_token.as_deref()),
        )
        .await?
        .response()?;

    tracing::debug!("portal: devices selected; selecting sources");
    // Prefer a cursor drawn into the frames so the viewer sees it; only request modes the
    // compositor advertises (requesting an unavailable one is an InvalidArgument error).
    let cursor_mode = match screencast.available_cursor_modes().await {
        Ok(modes) => {
            tracing::debug!("portal: available cursor modes {modes:?}");
            [
                CursorMode::EMBEDDED,
                CursorMode::METADATA,
                CursorMode::HIDDEN,
            ]
            .into_iter()
            .find(|m| modes.contains(*m))
        }
        Err(err) => {
            tracing::debug!("portal: cannot query cursor modes: {err}");
            None
        }
    };
    let mut sources = SelectSourcesOptions::default()
        .set_sources(SourceType::MONITOR)
        .set_multiple(true);
    if let Some(mode) = cursor_mode {
        sources = sources.set_cursor_mode(mode);
    }
    screencast
        .select_sources(&session, sources)
        .await?
        .response()?;

    tracing::info!("portal: waiting for the user to approve screen sharing");
    let selected = remote
        .start(&session, None, Default::default())
        .await?
        .response()
        .context("screen sharing was not approved")?;

    tracing::info!(
        "portal: approved ({} stream(s), restore token: {})",
        selected.streams().len(),
        selected.restore_token().is_some()
    );
    if !selected
        .devices()
        .contains(DeviceType::KEYBOARD | DeviceType::POINTER)
    {
        tracing::warn!("portal did not grant keyboard+pointer control; input may be limited");
    }
    if let Some(token) = selected.restore_token() {
        config.wayland_restore_token = Some(token.to_string());
    }

    let mut streams: Vec<_> = selected.streams().to_vec();
    if streams.is_empty() {
        bail!("portal returned no screen streams");
    }
    streams.sort_by_key(|s| s.position().unwrap_or((0, 0)));

    let fd = screencast
        .open_pipe_wire_remote(&session, Default::default())
        .await
        .context("opening PipeWire remote")?;

    let mut targets = Vec::with_capacity(streams.len());
    let mut displays = Vec::with_capacity(streams.len());
    for (i, stream) in streams.iter().enumerate() {
        let (w, h) = stream.size().unwrap_or((0, 0));
        targets.push(StreamTarget {
            node_id: stream.pipe_wire_node_id(),
            logical: logical_size(w, h),
            slot: Arc::default(),
        });
        displays.push(DisplayInfo {
            index: i as u32,
            name: stream
                .id()
                .map(|id| format!("Monitor {}", id))
                .unwrap_or_else(|| format!("Monitor {}", i + 1)),
            width: w.max(0) as u32,
            height: h.max(0) as u32,
            is_primary: i == 0,
        });
    }

    let node_ids: Vec<u32> = targets.iter().map(|t| t.node_id).collect();
    let capture = PipeWireCapture::start(Some(fd), &node_ids, displays).await?;
    for (target, slot) in targets.iter_mut().zip(capture.slots()) {
        target.slot = slot;
    }

    let (tx, rx) = mpsc::unbounded_channel();
    tokio::spawn(input_worker(remote, session, targets, rx));

    Ok(DesktopBackends {
        kind: "wayland-portal",
        capture: Box::new(capture),
        input: Arc::new(PortalInput { tx }),
    })
}

async fn input_worker(
    remote: RemoteDesktop,
    session: Session<RemoteDesktop>,
    targets: Vec<StreamTarget>,
    mut rx: mpsc::UnboundedReceiver<InputEvent>,
) {
    let mut held = HeldInputs::default();
    while let Some(event) = rx.recv().await {
        let result = match event {
            InputEvent::MouseMove { display_idx, x, y } => {
                let Some(t) = targets.get(display_idx as usize) else {
                    continue;
                };
                let (lx, ly) = t.slot.to_logical(x, y, t.logical);
                remote
                    .notify_pointer_motion_absolute(&session, t.node_id, lx, ly, Default::default())
                    .await
            }
            InputEvent::MouseButton { button, down } => {
                held.button(button, down);
                remote
                    .notify_pointer_button(
                        &session,
                        button.evdev_code(),
                        key_state(down),
                        Default::default(),
                    )
                    .await
            }
            InputEvent::MouseWheel { dx, dy } => {
                let mut r = Ok(());
                if dy != 0 {
                    r = remote
                        .notify_pointer_axis_discrete(
                            &session,
                            Axis::Vertical,
                            dy,
                            Default::default(),
                        )
                        .await;
                }
                if dx != 0 && r.is_ok() {
                    r = remote
                        .notify_pointer_axis_discrete(
                            &session,
                            Axis::Horizontal,
                            dx,
                            Default::default(),
                        )
                        .await;
                }
                r
            }
            InputEvent::Key { key, down } => {
                let Some(sym) = unified_to_keysym(key) else {
                    continue;
                };
                held.key(key, down);
                remote
                    .notify_keyboard_keysym(
                        &session,
                        sym as i32,
                        key_state(down),
                        Default::default(),
                    )
                    .await
            }
            InputEvent::Text(text) => {
                let mut r = Ok(());
                for c in text.chars() {
                    let sym = match c {
                        '\n' | '\r' => 0xff0d,
                        '\t' => 0xff09,
                        c => match char_to_keysym(c) {
                            Some(s) => s,
                            None => continue,
                        },
                    };
                    for down in [true, false] {
                        r = remote
                            .notify_keyboard_keysym(
                                &session,
                                sym as i32,
                                key_state(down),
                                Default::default(),
                            )
                            .await;
                    }
                }
                r
            }
            InputEvent::ReleaseAll => {
                let (keys, buttons) = held.drain();
                for key in keys {
                    if let Some(sym) = unified_to_keysym(key) {
                        let _ = remote
                            .notify_keyboard_keysym(
                                &session,
                                sym as i32,
                                KeyState::Released,
                                Default::default(),
                            )
                            .await;
                    }
                }
                for button in buttons {
                    let _ = remote
                        .notify_pointer_button(
                            &session,
                            button.evdev_code(),
                            KeyState::Released,
                            Default::default(),
                        )
                        .await;
                }
                Ok(())
            }
        };
        if let Err(err) = result {
            tracing::debug!("portal input failed: {err}");
        }
    }
    let _ = session.close().await;
}

fn key_state(down: bool) -> KeyState {
    if down {
        KeyState::Pressed
    } else {
        KeyState::Released
    }
}
