use std::sync::Arc;

use anyhow::Result;
use desqlo_proto::DisplayInfo;

use crate::config::AgentConfig;
use crate::input::InputBackend;

/// A captured frame as tightly packed RGBA (`width * height * 4` bytes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Capture error meaning the backend is gone for good (e.g. the compositor closed the
/// screen-cast session). Return it wrapped in `anyhow::Error`; the session then reports the
/// desktop as lost immediately instead of retrying.
#[derive(Debug, thiserror::Error)]
#[error("desktop session lost: {0}")]
pub struct DesktopLost(pub String);

/// Screen capture over one or more monitors.
pub trait CaptureBackend: Send {
    fn displays(&self) -> Vec<DisplayInfo>;
    fn capture(&mut self, display_idx: u32) -> Result<RawFrame>;

    /// `false` once the compositor has permanently ended the capture session (e.g. the user
    /// stopped screen sharing), so the agent can advertise the loss without a viewer.
    fn is_alive(&self) -> bool {
        true
    }
}

/// Capture + input pair for an unlocked GUI session.
pub struct DesktopBackends {
    pub kind: &'static str,
    pub capture: Box<dyn CaptureBackend>,
    pub input: Arc<dyn InputBackend>,
}

/// The parts of the process environment that decide which desktop backend to use.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DesktopEnv {
    pub session_type: Option<String>,
    pub display: Option<String>,
    pub wayland_display: Option<String>,
}

impl DesktopEnv {
    pub fn from_process() -> Self {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
        Self {
            session_type: var("XDG_SESSION_TYPE"),
            display: var("DISPLAY"),
            wayland_display: var("WAYLAND_DISPLAY"),
        }
    }

    /// A fully headless environment (no X11 or Wayland display).
    pub fn headless() -> Self {
        Self::default()
    }

    pub fn has_wayland(&self) -> bool {
        self.wayland_display.is_some()
            || self
                .session_type
                .as_deref()
                .is_some_and(|t| t.eq_ignore_ascii_case("wayland"))
    }

    pub fn has_x11(&self) -> bool {
        self.display.is_some()
    }
}

/// Capabilities advertised to the server and viewers.
pub fn capabilities(desktop_available: bool) -> Vec<String> {
    let mut caps = Vec::with_capacity(3);
    if desktop_available {
        caps.push("desktop".to_string());
    }
    caps.push("shell".to_string());
    caps.push("files".to_string());
    caps
}

/// `DESQLO_WAYLAND_BACKEND=portal` skips the GNOME Mutter backend and uses the XDG portal.
#[cfg(all(feature = "wayland", target_os = "linux"))]
fn force_portal() -> bool {
    std::env::var("DESQLO_WAYLAND_BACKEND").is_ok_and(|v| v.eq_ignore_ascii_case("portal"))
}

/// Whether probing can succeed without a human answering a consent dialog, so the agent may
/// retry in the background.
pub async fn can_probe_unattended(env: &DesktopEnv, config: &AgentConfig) -> bool {
    #[cfg(all(feature = "desktop", target_os = "linux"))]
    {
        #[cfg(not(feature = "wayland"))]
        let _ = config;
        if env.has_wayland() {
            #[cfg(not(feature = "wayland"))]
            return false;
            #[cfg(feature = "wayland")]
            return config.wayland_restore_token.is_some()
                || (!force_portal() && crate::desktop::mutter::is_available().await);
        }
        env.has_x11()
    }
    #[cfg(all(feature = "desktop", target_os = "macos"))]
    {
        let _ = (env, config);
        true
    }
    #[cfg(not(any(
        all(feature = "desktop", target_os = "linux"),
        all(feature = "desktop", target_os = "macos")
    )))]
    {
        let _ = (env, config);
        false
    }
}

/// Probes desktop backends using the current process environment.
pub async fn probe_desktop_backends(config: &mut AgentConfig) -> Option<DesktopBackends> {
    probe_desktop_backends_with(&DesktopEnv::from_process(), config).await
}

/// Probes for a usable GUI capture/input backend. Returns `None` (never an error) when the
/// host is headless, locked, the user declines consent, or desktop support is compiled out,
/// so the agent keeps serving Shell + Files.
pub async fn probe_desktop_backends_with(
    env: &DesktopEnv,
    config: &mut AgentConfig,
) -> Option<DesktopBackends> {
    #[cfg(all(feature = "desktop", target_os = "linux"))]
    {
        #[cfg(not(feature = "wayland"))]
        {
            let _ = config;
            if env.has_wayland() {
                tracing::warn!(
                    "X11-only agent requires an Xorg session. XWayland cannot capture the desktop."
                );
                return None;
            }
        }
        #[cfg(feature = "wayland")]
        if env.has_wayland() {
            if !force_portal() && crate::desktop::mutter::is_available().await {
                match crate::desktop::mutter::probe().await {
                    Ok(backends) => return Some(backends),
                    // GNOME Shell inhibits remote access on the lock screen. The portal would be
                    // refused by the same compositor, so wait for unlock instead of trying it.
                    Err(err) if crate::desktop::mutter::is_inhibited(&err) => {
                        tracing::info!("GNOME remote desktop paused (screen locked); retrying");
                        return None;
                    }
                    Err(err) => tracing::warn!("GNOME Mutter desktop unavailable: {err:#}"),
                }
            }
            match crate::desktop::portal::probe(config).await {
                Ok(backends) => return Some(backends),
                Err(err) => tracing::warn!("Wayland portal desktop unavailable: {err:#}"),
            }
            // Under Wayland, Xwayland only exposes X11 clients, so don't fall back to it.
            return None;
        }
        if env.has_x11() {
            match crate::desktop::x11::probe(env.display.as_deref()) {
                Ok(backends) => return Some(backends),
                Err(err) => tracing::warn!("X11 desktop unavailable: {err:#}"),
            }
        }
        None
    }

    #[cfg(all(feature = "desktop", target_os = "macos"))]
    {
        let _ = (env, config);
        match crate::desktop::macos::probe() {
            Ok(backends) => Some(backends),
            Err(err) => {
                tracing::warn!("macOS desktop unavailable: {err:#}");
                None
            }
        }
    }

    #[cfg(not(all(feature = "desktop", any(target_os = "linux", target_os = "macos"))))]
    {
        let _ = (env, config);
        None
    }
}
