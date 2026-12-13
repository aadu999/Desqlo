//! Host accessibility and window observation backend for Desqlo Aether.
//!
//! On Linux desktop builds (`feature = "desktop"`), queries AT-SPI (`org.a11y.Bus`)
//! under a 350 ms wall-clock budget and bounds app/child enumeration so slow accessibility
//! trees never stall the encrypted session dispatcher. Falls back cleanly to
//! `Provenance::Degraded` on headless hosts or timed-out sessions. Mac operator desktops use native APIs.

use std::future::Future;
use std::pin::Pin;

use aether_state::{Provenance, SemanticNode, WindowInfo};

/// Snapshot produced by a host semantic observer pass.
#[derive(Debug, Clone)]
pub struct ObservedEnvironment {
    pub active_app: Option<String>,
    pub focused_window_id: Option<String>,
    pub windows: Vec<WindowInfo>,
    pub nodes: Vec<SemanticNode>,
    pub provenance: Provenance,
}

impl ObservedEnvironment {
    pub fn degraded() -> Self {
        Self {
            active_app: None,
            focused_window_id: None,
            windows: Vec::new(),
            nodes: Vec::new(),
            provenance: Provenance::Degraded,
        }
    }
}

pub trait SemanticObserver: Send + Sync {
    /// Only the operator desktop implementation supplies a process inventory.
    fn processes(&self) -> Pin<Box<dyn Future<Output = Option<serde_json::Value>> + Send + '_>> {
        Box::pin(async { None })
    }

    fn observe(&self) -> Pin<Box<dyn Future<Output = ObservedEnvironment> + Send + '_>>;
}

/// Default host semantic observer. On Linux desktop builds, queries `org.a11y.Bus` via `zbus`
/// with a tight timeout and degrades gracefully when AT-SPI is unavailable.
#[derive(Debug, Default)]
pub struct SystemSemanticObserver;

impl SemanticObserver for SystemSemanticObserver {
    fn observe(&self) -> Pin<Box<dyn Future<Output = ObservedEnvironment> + Send + '_>> {
        Box::pin(async {
            #[cfg(all(feature = "desktop", target_os = "linux"))]
            {
                match tokio::time::timeout(
                    std::time::Duration::from_millis(350),
                    linux_atspi::observe_linux_atspi(),
                )
                .await
                {
                    Ok(Ok(obs)) => obs,
                    _ => ObservedEnvironment::degraded(),
                }
            }
            #[cfg(not(all(feature = "desktop", target_os = "linux")))]
            {
                ObservedEnvironment::degraded()
            }
        })
    }
}

#[cfg(all(feature = "desktop", target_os = "linux"))]
mod linux_atspi {
    use super::ObservedEnvironment;
    use aether_state::{Provenance, Rect, SemanticNode, WindowInfo};
    use anyhow::{Context, Result};
    use zbus::{Connection, OwnedObjectPath, Proxy};

    const MAX_APPS: usize = 12;
    const MAX_CHILDREN_PER_WIN: usize = 24;
    const MAX_TOTAL_NODES: usize = 192;

    pub async fn observe_linux_atspi() -> Result<ObservedEnvironment> {
        let session_bus = Connection::session().await?;
        let bus_proxy = Proxy::new(
            &session_bus,
            "org.a11y.Bus",
            "/org/a11y/bus",
            "org.a11y.Bus",
        )
        .await?;
        let addr: String = bus_proxy
            .call("GetAddress", &())
            .await
            .context("AT-SPI GetAddress")?;
        if addr.trim().is_empty() {
            anyhow::bail!("empty AT-SPI address");
        }

        let a11y_conn = zbus::connection::Builder::address(addr.as_str())
            .build()
            .await?;

        let root = Proxy::new(
            &a11y_conn,
            "org.a11y.atspi.Registry",
            "/org/a11y/atspi/accessible/root",
            "org.a11y.atspi.Accessible",
        )
        .await?;
        let app_count: i32 = root.get_property("ChildCount").await.unwrap_or(0);

        let mut windows = Vec::new();
        let mut nodes = Vec::new();
        let mut active_app = None;
        let mut focused_window_id = None;

        for app_idx in 0..app_count.clamp(0, MAX_APPS as i32) {
            let Ok((app_bus, app_path)) = root
                .call::<_, _, (String, OwnedObjectPath)>("GetChildAtIndex", &(app_idx,))
                .await
            else {
                continue;
            };
            if app_bus.is_empty() {
                continue;
            }
            let Ok(app_proxy) = Proxy::new(
                &a11y_conn,
                app_bus.as_str(),
                app_path.as_str(),
                "org.a11y.atspi.Accessible",
            )
            .await
            else {
                continue;
            };
            let app_name: String = app_proxy.get_property("Name").await.unwrap_or_default();
            let win_count: i32 = app_proxy.get_property("ChildCount").await.unwrap_or(0);

            for win_idx in 0..win_count.clamp(0, 6) {
                let Ok((w_bus, w_path)) = app_proxy
                    .call::<_, _, (String, OwnedObjectPath)>("GetChildAtIndex", &(win_idx,))
                    .await
                else {
                    continue;
                };
                let Ok(win_proxy) = Proxy::new(
                    &a11y_conn,
                    w_bus.as_str(),
                    w_path.as_str(),
                    "org.a11y.atspi.Accessible",
                )
                .await
                else {
                    continue;
                };
                let title: String = win_proxy.get_property("Name").await.unwrap_or_default();
                let states: Vec<u32> = win_proxy.call("GetState", &()).await.unwrap_or_default();
                // ATSPI_STATE_ACTIVE = 1, ATSPI_STATE_FOCUSED = 12 in bitsets? Check bit 1 (active).
                let is_focused = states.first().is_some_and(|word| (word & (1 << 1)) != 0);
                let win_id = format!("{w_bus}:{}", w_path.as_str());
                if is_focused {
                    active_app = Some(app_name.clone());
                    focused_window_id = Some(win_id.clone());
                }
                windows.push(WindowInfo {
                    id: win_id.clone(),
                    app_id: app_name.clone(),
                    title,
                    bounds: Rect {
                        x: 0,
                        y: 0,
                        width: 0,
                        height: 0,
                    },
                    focused: is_focused,
                    pid: None,
                    display_idx: None,
                });

                let child_count: i32 = win_proxy.get_property("ChildCount").await.unwrap_or(0);
                for c_idx in 0..child_count.clamp(0, MAX_CHILDREN_PER_WIN as i32) {
                    if nodes.len() >= MAX_TOTAL_NODES {
                        break;
                    }
                    let Ok((c_bus, c_path)) = win_proxy
                        .call::<_, _, (String, OwnedObjectPath)>("GetChildAtIndex", &(c_idx,))
                        .await
                    else {
                        continue;
                    };
                    let Ok(c_proxy) = Proxy::new(
                        &a11y_conn,
                        c_bus.as_str(),
                        c_path.as_str(),
                        "org.a11y.atspi.Accessible",
                    )
                    .await
                    else {
                        continue;
                    };
                    let name: String = c_proxy.get_property("Name").await.unwrap_or_default();
                    let role: String = c_proxy
                        .call("GetRoleName", &())
                        .await
                        .unwrap_or_else(|_| "unknown".to_string());
                    let c_states: Vec<u32> =
                        c_proxy.call("GetState", &()).await.unwrap_or_default();
                    let enabled = c_states.first().is_some_and(|w| (w & (1 << 8)) != 0);
                    let focused = c_states.first().is_some_and(|w| (w & (1 << 12)) != 0);
                    nodes.push(SemanticNode {
                        id: format!("{c_bus}:{}", c_path.as_str()),
                        window_id: win_id.clone(),
                        role,
                        name,
                        value: None,
                        bounds: None,
                        focused,
                        enabled,
                        actions: Vec::new(),
                        parent_id: Some(win_id.clone()),
                    });
                }
            }
        }

        Ok(ObservedEnvironment {
            active_app,
            focused_window_id,
            windows,
            nodes,
            provenance: Provenance::Accessibility,
        })
    }
}

#[cfg(all(feature = "desktop", target_os = "macos"))]
mod macos;

#[cfg(all(feature = "desktop", any(target_os = "macos", target_os = "linux")))]
mod processes;

/// Keep native window labels on Mac and process inventory on both platforms scoped to operators.
pub(crate) fn session_observer(_operator_desktop: bool) -> std::sync::Arc<dyn SemanticObserver> {
    #[cfg(all(feature = "desktop", any(target_os = "macos", target_os = "linux")))]
    if _operator_desktop {
        #[cfg(target_os = "macos")]
        let observer = macos::MacObserver;
        #[cfg(target_os = "linux")]
        let observer = SystemSemanticObserver;
        return std::sync::Arc::new(processes::OperatorObserver(observer));
    }
    std::sync::Arc::new(SystemSemanticObserver)
}
