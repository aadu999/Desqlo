use std::sync::Arc;

use anyhow::{Context, Result, anyhow, bail};
use desqlo_proto::DisplayInfo;
use xcap::Monitor;

use super::enigo_input::{DisplayGeometry, EnigoInput};
use crate::capture::{CaptureBackend, DesktopBackends, RawFrame};

/// CoreGraphics capture via `xcap`. Requires the Screen Recording permission; input requires
/// Accessibility (macOS prompts on first use).
pub struct MacCapture {
    monitor_ids: Vec<u32>,
    displays: Vec<DisplayInfo>,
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
        let scale = if logical_w > 0 {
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
        geometry.push(DisplayGeometry {
            origin_x: m.x()?,
            origin_y: m.y()?,
            scale,
        });
    }
    let input = EnigoInput::spawn(enigo::Settings::default(), geometry)?;
    Ok(DesktopBackends {
        kind: "macos",
        capture: Box::new(MacCapture {
            monitor_ids: ids,
            displays,
        }),
        input: Arc::new(input),
    })
}

impl CaptureBackend for MacCapture {
    fn displays(&self) -> Vec<DisplayInfo> {
        self.displays.clone()
    }

    fn capture(&mut self, display_idx: u32) -> Result<RawFrame> {
        let id = *self
            .monitor_ids
            .get(display_idx as usize)
            .ok_or_else(|| anyhow!("no display {display_idx}"))?;
        let monitor = Monitor::all()?
            .into_iter()
            .find(|m| m.id().ok() == Some(id))
            .ok_or_else(|| anyhow!("display {display_idx} disconnected"))?;
        let img = monitor.capture_image()?;
        Ok(RawFrame {
            width: img.width(),
            height: img.height(),
            rgba: img.into_raw(),
        })
    }
}
