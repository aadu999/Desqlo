use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use desqlo_proto::DisplayInfo;
use xcap::Monitor;

use super::enigo_input::{DisplayGeometry, EnigoInput};
use crate::capture::{CaptureBackend, DesktopBackends, RawFrame};

/// Minimum time between monitor re-enumerations after a capture failure.
const MONITOR_REFRESH_INTERVAL: Duration = Duration::from_secs(1);

/// CoreGraphics capture via `xcap`. Requires the Screen Recording permission; input requires
/// Accessibility (macOS prompts on first use).
///
/// `xcap::Monitor` on macOS is just a `CGDirectDisplayID`, so the handles are cached and only
/// re-enumerated (at most once per [`MONITOR_REFRESH_INTERVAL`]) when a capture fails.
pub struct MacCapture {
    monitor_ids: Vec<u32>,
    monitors: Vec<Option<Monitor>>,
    displays: Vec<DisplayInfo>,
    last_refresh: Instant,
}

pub fn probe() -> Result<DesktopBackends> {
    let monitors = Monitor::all().context("enumerating monitors")?;
    if monitors.is_empty() {
        bail!("no monitors found");
    }
    let mut ids = Vec::new();
    let mut displays = Vec::new();
    let mut geometry = Vec::new();
    for (i, m) in monitors.iter().enumerate() {
        let logical_w = m.width()?;
        let frame = m
            .capture_image()
            .context("capturing screen (grant Screen Recording permission)")?;
        let scale = if logical_w > 0 && frame.width() > 0 {
            f64::from(frame.width()) / f64::from(logical_w)
        } else {
            1.0
        };
        ids.push(m.id()?);
        displays.push(DisplayInfo {
            index: i as u32,
            name: m.name().unwrap_or_else(|_| format!("Display {}", i + 1)),
            width: frame.width(),
            height: frame.height(),
            is_primary: m.is_primary().unwrap_or(i == 0),
        });
        geometry.push(DisplayGeometry::new(m.x()?, m.y()?, scale));
    }
    let input = EnigoInput::spawn(enigo::Settings::default(), geometry)?;
    Ok(DesktopBackends {
        kind: "macos",
        capture: Box::new(MacCapture {
            monitor_ids: ids,
            monitors: monitors.into_iter().map(Some).collect(),
            displays,
            last_refresh: Instant::now(),
        }),
        input: Arc::new(input),
    })
}

impl MacCapture {
    /// Re-resolves the cached monitor handles by display ID.
    fn refresh(&mut self) -> Result<()> {
        self.last_refresh = Instant::now();
        let all = Monitor::all().context("enumerating monitors")?;
        self.monitors = self
            .monitor_ids
            .iter()
            .map(|id| all.iter().find(|m| m.id().ok() == Some(*id)).cloned())
            .collect();
        Ok(())
    }

    fn capture_cached(&self, idx: usize) -> Result<xcap::image::RgbaImage> {
        let monitor = self
            .monitors
            .get(idx)
            .and_then(Option::as_ref)
            .ok_or_else(|| anyhow!("display {idx} disconnected"))?;
        Ok(monitor.capture_image()?)
    }
}

impl CaptureBackend for MacCapture {
    fn displays(&self) -> Vec<DisplayInfo> {
        self.displays.clone()
    }

    fn capture(&mut self, display_idx: u32) -> Result<RawFrame> {
        let idx = display_idx as usize;
        if idx >= self.monitor_ids.len() {
            bail!("no display {display_idx}");
        }
        let img = match self.capture_cached(idx) {
            Ok(img) => img,
            Err(err) => {
                if self.last_refresh.elapsed() < MONITOR_REFRESH_INTERVAL {
                    return Err(err);
                }
                self.refresh()?;
                self.capture_cached(idx)?
            }
        };
        if img.width() == 0 || img.height() == 0 {
            bail!("display {display_idx} returned an empty image");
        }
        if let Some(info) = self.displays.get_mut(idx) {
            info.width = img.width();
            info.height = img.height();
        }
        Ok(RawFrame {
            width: img.width(),
            height: img.height(),
            rgba: img.into_raw(),
        })
    }
}
