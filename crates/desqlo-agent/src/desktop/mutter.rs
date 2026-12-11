//! GNOME Wayland backend using Mutter's own `RemoteDesktop` / `ScreenCast` D-Bus APIs (the
//! same interfaces `gnome-remote-desktop` uses). Unlike the XDG portal it needs no consent
//! dialog, so it works unattended after login; GNOME shows its screen-sharing indicator
//! while a session is active.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use desqlo_proto::DisplayInfo;
use futures_util::StreamExt;
use tokio::sync::mpsc;
use zbus::{Connection, Proxy};
use zbus::{OwnedObjectPath, OwnedVariant, Variant};

use super::pipewire::{FrameSlot, PipeWireCapture, logical_size};
use crate::capture::DesktopBackends;
use crate::input::{HeldInputs, InputBackend, InputEvent};
use crate::keymap::{char_to_keysym, unified_to_keysym};

const RD_BUS: &str = "org.gnome.Mutter.RemoteDesktop";
const SC_BUS: &str = "org.gnome.Mutter.ScreenCast";
const DISPLAY_CONFIG_BUS: &str = "org.gnome.Mutter.DisplayConfig";
/// Mutter `cursor-mode`: 0 hidden, 1 embedded, 2 metadata.
const CURSOR_EMBEDDED: u32 = 1;
const STREAM_START_TIMEOUT: Duration = Duration::from_secs(10);

type Props = HashMap<String, OwnedVariant>;
type MonitorSpec = (String, String, String, String);
type MonitorMode = (String, i32, i32, f64, f64, Vec<f64>, Props);
type PhysicalMonitor = (MonitorSpec, Vec<MonitorMode>, Props);
type LogicalMonitor = (i32, i32, f64, u32, bool, Vec<MonitorSpec>, Props);

struct MonitorDesc {
    connector: String,
    name: String,
    x: i32,
    y: i32,
    primary: bool,
}

struct StreamTarget {
    /// Mutter stream object path, used as the `stream` argument for absolute motion.
    path: String,
    /// Logical stream size (input coordinate space); `None` when missing or zero, in which
    /// case the pointer maps 1:1 to frame pixels.
    logical: Option<(f64, f64)>,
    slot: Arc<FrameSlot>,
}

struct MutterInput {
    tx: mpsc::UnboundedSender<InputEvent>,
}

impl InputBackend for MutterInput {
    fn send(&self, event: InputEvent) {
        let _ = self.tx.send(event);
    }
}

/// True when Mutter refused the session because GNOME Shell inhibits remote access
/// (the lock screen is up). Mutter lifts the inhibit again on unlock.
pub fn is_inhibited(err: &anyhow::Error) -> bool {
    err.chain()
        .any(|cause| cause.to_string().contains("Session creation inhibited"))
}

/// True when the session bus exposes Mutter's remote-desktop API (GNOME Wayland).
pub async fn is_available() -> bool {
    let Ok(conn) = Connection::session().await else {
        return false;
    };
    let Ok(dbus) = zbus::fdo::DBusProxy::new(&conn).await else {
        return false;
    };
    match zbus::names::BusName::try_from(RD_BUS) {
        Ok(name) => dbus.name_has_owner(name).await.unwrap_or(false),
        Err(_) => false,
    }
}

pub async fn probe() -> Result<DesktopBackends> {
    let conn = Connection::session()
        .await
        .context("connecting to session bus")?;
    let monitors = current_monitors(&conn).await?;
    if monitors.is_empty() {
        bail!("Mutter reports no active monitors");
    }

    let rd = Proxy::new(
        &conn,
        RD_BUS,
        "/org/gnome/Mutter/RemoteDesktop",
        "org.gnome.Mutter.RemoteDesktop",
    )
    .await?;
    let rd_path: OwnedObjectPath = rd
        .call("CreateSession", &())
        .await
        .context("Mutter RemoteDesktop.CreateSession")?;
    let rd_session = Proxy::new(
        &conn,
        RD_BUS,
        rd_path,
        "org.gnome.Mutter.RemoteDesktop.Session",
    )
    .await?;
    let session_id: String = rd_session.get_property("SessionId").await?;

    let sc = Proxy::new(
        &conn,
        SC_BUS,
        "/org/gnome/Mutter/ScreenCast",
        "org.gnome.Mutter.ScreenCast",
    )
    .await?;
    let mut sc_props: HashMap<&str, Variant<'_>> = HashMap::new();
    sc_props.insert(
        "remote-desktop-session-id",
        Variant::from(session_id.as_str()),
    );
    let sc_path: OwnedObjectPath = sc
        .call("CreateSession", &(sc_props,))
        .await
        .context("Mutter ScreenCast.CreateSession")?;
    let sc_session = Proxy::new(
        &conn,
        SC_BUS,
        sc_path,
        "org.gnome.Mutter.ScreenCast.Session",
    )
    .await?;

    let mut pending = Vec::with_capacity(monitors.len());
    for monitor in &monitors {
        let mut props: HashMap<&str, Variant<'_>> = HashMap::new();
        props.insert("cursor-mode", Variant::from(CURSOR_EMBEDDED));
        let stream_path: OwnedObjectPath = sc_session
            .call("RecordMonitor", &(monitor.connector.as_str(), props))
            .await
            .with_context(|| format!("recording monitor {}", monitor.connector))?;
        let stream = Proxy::new(
            &conn,
            SC_BUS,
            stream_path.clone(),
            "org.gnome.Mutter.ScreenCast.Stream",
        )
        .await?;
        let added = stream.receive_signal("PipeWireStreamAdded").await?;
        pending.push((stream_path, stream, added));
    }

    let mut closed = rd_session.receive_signal("Closed").await?;
    rd_session
        .call::<_, _, ()>("Start", &())
        .await
        .context("starting Mutter remote-desktop session")?;

    let mut node_ids = Vec::with_capacity(pending.len());
    let mut targets = Vec::with_capacity(pending.len());
    let mut displays = Vec::with_capacity(pending.len());
    for (i, ((stream_path, stream, mut added), monitor)) in
        pending.into_iter().zip(&monitors).enumerate()
    {
        let msg = tokio::time::timeout(STREAM_START_TIMEOUT, added.next())
            .await
            .map_err(|_| {
                anyhow!(
                    "timed out waiting for PipeWire stream of {}",
                    monitor.connector
                )
            })?
            .ok_or_else(|| anyhow!("screen-cast stream ended before starting"))?;
        let node_id: u32 = msg.body().deserialize()?;
        let params: Props = stream.get_property("Parameters").await.unwrap_or_default();
        let (w, h) = params
            .get("size")
            .and_then(|v| v.try_clone().ok())
            .and_then(|v| <(i32, i32)>::try_from(v).ok())
            .unwrap_or((0, 0));

        node_ids.push(node_id);
        targets.push(StreamTarget {
            path: stream_path.to_string(),
            logical: logical_size(w, h),
            slot: Arc::default(),
        });
        displays.push(DisplayInfo {
            index: i as u32,
            name: monitor.name.clone(),
            width: w.max(0) as u32,
            height: h.max(0) as u32,
            is_primary: monitor.primary,
        });
    }

    let capture = PipeWireCapture::start(None, &node_ids, displays).await?;
    for (target, slot) in targets.iter_mut().zip(capture.slots()) {
        target.slot = slot;
    }

    let slots = capture.slots();
    tokio::spawn(async move {
        if closed.next().await.is_some() {
            tracing::warn!("Mutter closed the remote-desktop session");
            for slot in &slots {
                slot.mark_closed();
            }
        }
    });

    let (tx, rx) = mpsc::unbounded_channel();
    tokio::spawn(input_worker(rd_session, sc_session, targets, rx));

    Ok(DesktopBackends {
        kind: "wayland-mutter",
        capture: Box::new(capture),
        input: Arc::new(MutterInput { tx }),
    })
}

async fn current_monitors(conn: &Connection) -> Result<Vec<MonitorDesc>> {
    let display_config = Proxy::new(
        conn,
        DISPLAY_CONFIG_BUS,
        "/org/gnome/Mutter/DisplayConfig",
        "org.gnome.Mutter.DisplayConfig",
    )
    .await?;
    let (_serial, physical, logical, _props): (
        u32,
        Vec<PhysicalMonitor>,
        Vec<LogicalMonitor>,
        Props,
    ) = display_config
        .call("GetCurrentState", &())
        .await
        .context("Mutter DisplayConfig.GetCurrentState")?;

    let display_name = |spec: &MonitorSpec| -> String {
        physical
            .iter()
            .find(|(s, _, _)| s.0 == spec.0)
            .and_then(|(_, _, props)| props.get("display-name"))
            .and_then(|v| String::try_from(v.try_clone().ok()?).ok())
            .map(|n| format!("{n} ({})", spec.0))
            .unwrap_or_else(|| spec.0.clone())
    };

    let mut monitors: Vec<MonitorDesc> = logical
        .iter()
        .filter_map(|(x, y, _scale, _transform, primary, specs, _)| {
            let spec = specs.first()?;
            Some(MonitorDesc {
                connector: spec.0.clone(),
                name: display_name(spec),
                x: *x,
                y: *y,
                primary: *primary,
            })
        })
        .collect();
    monitors.sort_by_key(|m| (m.x, m.y));
    Ok(monitors)
}

async fn input_worker(
    session: Proxy<'static>,
    // Holding the screen-cast session keeps its streams alive for absolute motion.
    _screencast: Proxy<'static>,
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
                session
                    .call::<_, _, ()>("NotifyPointerMotionAbsolute", &(t.path.as_str(), lx, ly))
                    .await
            }
            InputEvent::MouseButton { button, down } => {
                held.button(button, down);
                session
                    .call::<_, _, ()>("NotifyPointerButton", &(button.evdev_code(), down))
                    .await
            }
            InputEvent::MouseWheel { dx, dy } => {
                let mut r = Ok(());
                if dy != 0 {
                    r = session
                        .call::<_, _, ()>("NotifyPointerAxisDiscrete", &(0u32, dy))
                        .await;
                }
                if dx != 0 && r.is_ok() {
                    r = session
                        .call::<_, _, ()>("NotifyPointerAxisDiscrete", &(1u32, dx))
                        .await;
                }
                r
            }
            InputEvent::Key { key, down } => {
                let Some(sym) = unified_to_keysym(key) else {
                    continue;
                };
                held.key(key, down);
                session
                    .call::<_, _, ()>("NotifyKeyboardKeysym", &(sym, down))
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
                        r = session
                            .call::<_, _, ()>("NotifyKeyboardKeysym", &(sym, down))
                            .await;
                    }
                }
                r
            }
            InputEvent::ReleaseAll => {
                let (keys, buttons) = held.drain();
                for key in keys {
                    if let Some(sym) = unified_to_keysym(key) {
                        let _ = session
                            .call::<_, _, ()>("NotifyKeyboardKeysym", &(sym, false))
                            .await;
                    }
                }
                for button in buttons {
                    let _ = session
                        .call::<_, _, ()>("NotifyPointerButton", &(button.evdev_code(), false))
                        .await;
                }
                Ok(())
            }
        };
        if let Err(err) = result {
            tracing::debug!("mutter input failed: {err}");
        }
    }
    let _ = session.call::<_, _, ()>("Stop", &()).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_inhibited_matches_wrapped_dbus_error() {
        let err = anyhow!(
            "org.freedesktop.DBus.Error.Failed: Session creation inhibited: org.freedesktop.DBus.Error.Failed: Session creation inhibited"
        )
        .context("Mutter RemoteDesktop.CreateSession");
        assert!(is_inhibited(&err));
        assert!(!is_inhibited(&anyhow!("Mutter reports no active monitors")));
    }
}
