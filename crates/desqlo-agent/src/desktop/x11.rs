use std::sync::Arc;

use anyhow::{Context, Result, anyhow, bail};
use desqlo_proto::DisplayInfo;
use x11rb::connection::Connection;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xproto::{ConnectionExt as _, ImageFormat, Window};
use x11rb::rust_connection::RustConnection;

use super::enigo_input::{DisplayGeometry, EnigoInput};
use crate::capture::{CaptureBackend, DesktopBackends, RawFrame};

struct Monitor {
    info: DisplayInfo,
    x: i16,
    y: i16,
}

/// X11 capture via `GetImage` on the root window, one region per RandR monitor.
pub struct X11Capture {
    conn: RustConnection,
    root: Window,
    monitors: Vec<Monitor>,
}

pub fn probe(display: Option<&str>) -> Result<DesktopBackends> {
    let capture = X11Capture::connect(display)?;
    let geometry = capture
        .monitors
        .iter()
        .map(|m| DisplayGeometry {
            origin_x: i32::from(m.x),
            origin_y: i32::from(m.y),
            scale: 1.0,
        })
        .collect();
    let settings = enigo::Settings {
        x11_display: display.map(str::to_string),
        ..Default::default()
    };
    let input = EnigoInput::spawn(settings, geometry)?;
    Ok(DesktopBackends {
        kind: "x11",
        capture: Box::new(capture),
        input: Arc::new(input),
    })
}

impl X11Capture {
    pub fn connect(display: Option<&str>) -> Result<Self> {
        let (conn, screen_num) = x11rb::connect(display).context("connecting to X11 display")?;
        let screen = conn
            .setup()
            .roots
            .get(screen_num)
            .ok_or_else(|| anyhow!("X11 screen {screen_num} missing"))?;
        let root = screen.root;
        if screen.root_depth < 24 {
            bail!("unsupported X11 root depth {}", screen.root_depth);
        }
        let (sw, sh) = (screen.width_in_pixels, screen.height_in_pixels);

        let mut monitors = Vec::new();
        if let Ok(Ok(reply)) = conn.randr_get_monitors(root, true).map(|c| c.reply()) {
            for (i, m) in reply.monitors.iter().enumerate() {
                let name = conn
                    .get_atom_name(m.name)
                    .ok()
                    .and_then(|c| c.reply().ok())
                    .map(|r| String::from_utf8_lossy(&r.name).into_owned())
                    .unwrap_or_else(|| format!("Monitor {}", i + 1));
                monitors.push(Monitor {
                    info: DisplayInfo {
                        index: i as u32,
                        name,
                        width: u32::from(m.width),
                        height: u32::from(m.height),
                        is_primary: m.primary,
                    },
                    x: m.x,
                    y: m.y,
                });
            }
        }
        if monitors.is_empty() {
            monitors.push(Monitor {
                info: DisplayInfo {
                    index: 0,
                    name: "Screen".to_string(),
                    width: u32::from(sw),
                    height: u32::from(sh),
                    is_primary: true,
                },
                x: 0,
                y: 0,
            });
        }
        if !monitors.iter().any(|m| m.info.is_primary) {
            monitors[0].info.is_primary = true;
        }

        let mut capture = Self {
            conn,
            root,
            monitors,
        };
        // Fail the probe early if GetImage is not permitted.
        capture.capture(0)?;
        Ok(capture)
    }
}

impl CaptureBackend for X11Capture {
    fn displays(&self) -> Vec<DisplayInfo> {
        self.monitors.iter().map(|m| m.info.clone()).collect()
    }

    fn capture(&mut self, display_idx: u32) -> Result<RawFrame> {
        let m = self
            .monitors
            .get(display_idx as usize)
            .ok_or_else(|| anyhow!("no display {display_idx}"))?;
        let (w, h) = (m.info.width, m.info.height);
        let reply = self
            .conn
            .get_image(
                ImageFormat::Z_PIXMAP,
                self.root,
                m.x,
                m.y,
                w as u16,
                h as u16,
                u32::MAX,
            )?
            .reply()
            .context("X11 GetImage")?;
        let pixels = (w as usize) * (h as usize);
        if reply.data.len() < pixels * 4 {
            bail!("unexpected X11 image size ({} bytes)", reply.data.len());
        }
        // 24/32-bit ZPixmap on little-endian servers is BGRX.
        let mut rgba = Vec::with_capacity(pixels * 4);
        for px in reply.data[..pixels * 4].as_chunks::<4>().0 {
            rgba.extend_from_slice(&[px[2], px[1], px[0], 0xff]);
        }
        Ok(RawFrame {
            width: w,
            height: h,
            rgba,
        })
    }
}
