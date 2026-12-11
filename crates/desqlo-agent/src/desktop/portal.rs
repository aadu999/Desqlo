//! Wayland desktop backend: XDG `RemoteDesktop` + `ScreenCast` portal session with PipeWire
//! frame capture and portal-based input injection (works on GNOME, KDE, and wlroots portals).

use std::os::fd::OwnedFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use ashpd::desktop::PersistMode;
use ashpd::desktop::Session;
use ashpd::desktop::remote_desktop::{
    Axis, DeviceType, KeyState, RemoteDesktop, SelectDevicesOptions,
};
use ashpd::desktop::screencast::{CursorMode, Screencast, SelectSourcesOptions, SourceType};
use desqlo_proto::DisplayInfo;
use pipewire as pw;
use pw::spa;
use pw::spa::pod::Pod;
use tokio::sync::mpsc;

use crate::capture::{CaptureBackend, DesktopBackends, RawFrame};
use crate::config::AgentConfig;
use crate::input::{HeldInputs, InputBackend, InputEvent};
use crate::keymap::{char_to_keysym, unified_to_keysym};

/// Time allowed for the user to answer the portal consent dialog.
const CONSENT_TIMEOUT: Duration = Duration::from_secs(120);

/// Latest frame of one PipeWire stream, shared between the PipeWire thread and capture calls.
#[derive(Default)]
struct FrameSlot {
    frame: Mutex<Option<RawFrame>>,
    closed: AtomicBool,
}

struct StreamTarget {
    node_id: u32,
    /// Logical stream size reported by the portal (input coordinate space).
    logical: (f64, f64),
    slot: Arc<FrameSlot>,
}

pub struct PortalCapture {
    displays: Vec<DisplayInfo>,
    slots: Vec<Arc<FrameSlot>>,
    _pw_quit: pw::channel::Sender<()>,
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
    let session = remote.create_session(Default::default()).await?;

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

    let cursor_mode = match screencast.available_cursor_modes().await {
        Ok(modes) if modes.contains(CursorMode::EMBEDDED) => CursorMode::EMBEDDED,
        _ => CursorMode::HIDDEN,
    };
    screencast
        .select_sources(
            &session,
            SelectSourcesOptions::default()
                .set_cursor_mode(cursor_mode)
                .set_sources(SourceType::MONITOR)
                .set_multiple(true),
        )
        .await?
        .response()?;

    let selected = remote
        .start(&session, None, Default::default())
        .await?
        .response()
        .context("screen sharing was not approved")?;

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
            logical: (f64::from(w.max(1)), f64::from(h.max(1))),
            slot: Arc::new(FrameSlot::default()),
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
    let slots: Vec<Arc<FrameSlot>> = targets.iter().map(|t| t.slot.clone()).collect();
    let pw_quit = spawn_pipewire(fd, &node_ids, &slots)?;

    // Wait briefly for first frames so DisplayInfo reports real pixel sizes.
    for _ in 0..50 {
        if slots
            .iter()
            .all(|s| s.frame.lock().map(|f| f.is_some()).unwrap_or(false))
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    for (display, slot) in displays.iter_mut().zip(&slots) {
        if let Ok(guard) = slot.frame.lock()
            && let Some(frame) = guard.as_ref()
        {
            display.width = frame.width;
            display.height = frame.height;
        }
    }

    let (tx, rx) = mpsc::unbounded_channel();
    tokio::spawn(input_worker(remote, session, targets, rx));

    Ok(DesktopBackends {
        kind: "wayland-portal",
        capture: Box::new(PortalCapture {
            displays,
            slots,
            _pw_quit: pw_quit,
        }),
        input: Arc::new(PortalInput { tx }),
    })
}

impl CaptureBackend for PortalCapture {
    fn displays(&self) -> Vec<DisplayInfo> {
        self.displays.clone()
    }

    fn capture(&mut self, display_idx: u32) -> Result<RawFrame> {
        let slot = self
            .slots
            .get(display_idx as usize)
            .ok_or_else(|| anyhow!("no display {display_idx}"))?;
        if slot.closed.load(Ordering::Relaxed) {
            bail!("screen-cast stream closed");
        }
        let guard = slot
            .frame
            .lock()
            .map_err(|_| anyhow!("frame slot poisoned"))?;
        let frame = guard
            .as_ref()
            .ok_or_else(|| anyhow!("no frame received yet"))?;
        if let Some(info) = self.displays.get_mut(display_idx as usize) {
            info.width = frame.width;
            info.height = frame.height;
        }
        Ok(frame.clone())
    }
}

impl Drop for PortalCapture {
    fn drop(&mut self) {
        let _ = self._pw_quit.send(());
    }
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
                let (fw, fh) = t
                    .slot
                    .frame
                    .lock()
                    .ok()
                    .and_then(|f| f.as_ref().map(|f| (f.width, f.height)))
                    .unwrap_or((t.logical.0 as u32, t.logical.1 as u32));
                let lx = f64::from(x) * t.logical.0 / f64::from(fw.max(1));
                let ly = f64::from(y) * t.logical.1 / f64::from(fh.max(1));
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

/// Runs a PipeWire main loop on a dedicated thread with one video stream per portal node.
fn spawn_pipewire(
    fd: OwnedFd,
    node_ids: &[u32],
    slots: &[Arc<FrameSlot>],
) -> Result<pw::channel::Sender<()>> {
    let (quit_tx, quit_rx) = pw::channel::channel::<()>();
    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<(), String>>();
    let node_ids = node_ids.to_vec();
    let slots = slots.to_vec();

    thread::Builder::new()
        .name("desqlo-pipewire".into())
        .spawn(move || {
            if let Err(err) = run_pipewire(fd, &node_ids, &slots, quit_rx, &ready_tx) {
                let _ = ready_tx.send(Err(format!("{err:#}")));
            }
            for slot in &slots {
                slot.closed.store(true, Ordering::Relaxed);
            }
        })?;

    match ready_rx.recv_timeout(Duration::from_secs(10)) {
        Ok(Ok(())) => Ok(quit_tx),
        Ok(Err(e)) => Err(anyhow!("PipeWire setup failed: {e}")),
        Err(_) => Err(anyhow!("PipeWire setup timed out")),
    }
}

struct StreamData {
    format: spa::param::video::VideoInfoRaw,
    slot: Arc<FrameSlot>,
}

fn run_pipewire(
    fd: OwnedFd,
    node_ids: &[u32],
    slots: &[Arc<FrameSlot>],
    quit_rx: pw::channel::Receiver<()>,
    ready_tx: &std::sync::mpsc::Sender<Result<(), String>>,
) -> Result<()> {
    pw::init();
    let mainloop = pw::main_loop::MainLoopRc::new(None)?;
    let context = pw::context::ContextRc::new(&mainloop, None)?;
    let core = context.connect_fd_rc(fd, None)?;

    let ml = mainloop.clone();
    let _quit = quit_rx.attach(mainloop.loop_(), move |()| ml.quit());

    let mut keep_alive = Vec::new();
    for (node_id, slot) in node_ids.iter().zip(slots) {
        let stream = pw::stream::StreamBox::new(
            &core,
            "desqlo-capture",
            pw::properties::properties! {
                *pw::keys::MEDIA_TYPE => "Video",
                *pw::keys::MEDIA_CATEGORY => "Capture",
                *pw::keys::MEDIA_ROLE => "Screen",
            },
        )?;

        let listener = stream
            .add_local_listener_with_user_data(StreamData {
                format: Default::default(),
                slot: slot.clone(),
            })
            .state_changed(|_, data, _old, new| {
                if matches!(
                    new,
                    pw::stream::StreamState::Error(_) | pw::stream::StreamState::Unconnected
                ) {
                    data.slot.closed.store(true, Ordering::Relaxed);
                }
            })
            .param_changed(|_, data, id, param| {
                let Some(param) = param else { return };
                if id != spa::param::ParamType::Format.as_raw() {
                    return;
                }
                if let Ok((media_type, media_subtype)) =
                    spa::param::format_utils::parse_format(param)
                    && media_type == spa::param::format::MediaType::Video
                    && media_subtype == spa::param::format::MediaSubtype::Raw
                {
                    let _ = data.format.parse(param);
                }
            })
            .process(|stream, data| {
                let Some(mut buffer) = stream.dequeue_buffer() else {
                    return;
                };
                let width = data.format.size().width;
                let height = data.format.size().height;
                let format = data.format.format();
                let datas = buffer.datas_mut();
                let Some(d) = datas.first_mut() else { return };
                let chunk_offset = d.chunk().offset() as usize;
                let chunk_size = d.chunk().size() as usize;
                let stride = d.chunk().stride();
                let Some(bytes) = d.data() else { return };
                if let Some(frame) = convert_frame(
                    bytes,
                    chunk_offset,
                    chunk_size,
                    stride,
                    width,
                    height,
                    format,
                ) && let Ok(mut slot) = data.slot.frame.lock()
                {
                    *slot = Some(frame);
                }
            })
            .register()?;

        let format_bytes = video_format_pod()?;
        let mut params =
            [Pod::from_bytes(&format_bytes).ok_or_else(|| anyhow!("invalid format pod"))?];
        stream.connect(
            spa::utils::Direction::Input,
            Some(*node_id),
            pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS,
            &mut params,
        )?;
        keep_alive.push((stream, listener));
    }

    let _ = ready_tx.send(Ok(()));
    mainloop.run();
    drop(keep_alive);
    Ok(())
}

fn convert_frame(
    bytes: &[u8],
    offset: usize,
    size: usize,
    stride: i32,
    width: u32,
    height: u32,
    format: spa::param::video::VideoFormat,
) -> Option<RawFrame> {
    use spa::param::video::VideoFormat as F;
    let (w, h) = (width as usize, height as usize);
    if w == 0 || h == 0 {
        return None;
    }
    let stride = if stride > 0 { stride as usize } else { w * 4 };
    let end = offset.checked_add(size)?.min(bytes.len());
    let src = bytes.get(offset..end)?;
    if src.len() < stride * (h - 1) + w * 4 {
        return None;
    }
    let (r, g, b) = match format {
        F::BGRx | F::BGRA => (2, 1, 0),
        F::RGBx | F::RGBA => (0, 1, 2),
        F::xRGB | F::ARGB => (1, 2, 3),
        F::xBGR | F::ABGR => (3, 2, 1),
        _ => return None,
    };
    let mut rgba = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        let row = &src[y * stride..y * stride + w * 4];
        for px in row.as_chunks::<4>().0 {
            rgba.extend_from_slice(&[px[r], px[g], px[b], 0xff]);
        }
    }
    Some(RawFrame {
        width,
        height,
        rgba,
    })
}

fn video_format_pod() -> Result<Vec<u8>> {
    use spa::param::format::{FormatProperties, MediaSubtype, MediaType};
    use spa::param::video::VideoFormat;
    let obj = spa::pod::object!(
        spa::utils::SpaTypes::ObjectParamFormat,
        spa::param::ParamType::EnumFormat,
        spa::pod::property!(FormatProperties::MediaType, Id, MediaType::Video),
        spa::pod::property!(FormatProperties::MediaSubtype, Id, MediaSubtype::Raw),
        spa::pod::property!(
            FormatProperties::VideoFormat,
            Choice,
            Enum,
            Id,
            VideoFormat::BGRx,
            VideoFormat::BGRx,
            VideoFormat::BGRA,
            VideoFormat::RGBx,
            VideoFormat::RGBA,
            VideoFormat::xRGB,
            VideoFormat::xBGR
        ),
        spa::pod::property!(
            FormatProperties::VideoSize,
            Choice,
            Range,
            Rectangle,
            spa::utils::Rectangle {
                width: 1920,
                height: 1080
            },
            spa::utils::Rectangle {
                width: 1,
                height: 1
            },
            spa::utils::Rectangle {
                width: 8192,
                height: 8192
            }
        ),
        spa::pod::property!(
            FormatProperties::VideoFramerate,
            Choice,
            Range,
            Fraction,
            spa::utils::Fraction { num: 30, denom: 1 },
            spa::utils::Fraction { num: 0, denom: 1 },
            spa::utils::Fraction { num: 60, denom: 1 }
        ),
    );
    let bytes = spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &spa::pod::Value::Object(obj),
    )
    .map_err(|e| anyhow!("serializing format pod: {e:?}"))?
    .0
    .into_inner();
    Ok(bytes)
}
