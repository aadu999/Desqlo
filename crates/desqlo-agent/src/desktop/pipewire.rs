//! PipeWire video capture shared by the Wayland backends: one stream per screen-cast node,
//! each keeping only its latest frame as packed RGBA.

use std::os::fd::OwnedFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use desqlo_proto::DisplayInfo;
use pipewire as pw;
use pw::spa;
use pw::spa::pod::Pod;

use crate::capture::{CaptureBackend, RawFrame};

/// Latest frame of one PipeWire stream, shared between the PipeWire thread and capture calls.
#[derive(Default)]
pub struct FrameSlot {
    frame: Mutex<Option<RawFrame>>,
    closed: AtomicBool,
}

impl FrameSlot {
    pub fn frame_size(&self) -> Option<(u32, u32)> {
        self.frame
            .lock()
            .ok()
            .and_then(|f| f.as_ref().map(|f| (f.width, f.height)))
    }

    /// Maps frame pixels to the stream's logical coordinate space (HiDPI scaling).
    pub fn to_logical(&self, x: i32, y: i32, logical: (f64, f64)) -> (f64, f64) {
        let (fw, fh) = self
            .frame_size()
            .unwrap_or((logical.0 as u32, logical.1 as u32));
        (
            f64::from(x) * logical.0 / f64::from(fw.max(1)),
            f64::from(y) * logical.1 / f64::from(fh.max(1)),
        )
    }

    pub fn mark_closed(&self) {
        self.closed.store(true, Ordering::Relaxed);
    }
}

/// [`CaptureBackend`] over a set of PipeWire screen-cast nodes (one per display).
pub struct PipeWireCapture {
    displays: Vec<DisplayInfo>,
    slots: Vec<Arc<FrameSlot>>,
    quit: pw::channel::Sender<()>,
}

impl PipeWireCapture {
    /// Connects to PipeWire (through `fd` from the portal, or the user's default daemon) and
    /// waits briefly for first frames so `displays` report real pixel sizes.
    pub async fn start(
        fd: Option<OwnedFd>,
        node_ids: &[u32],
        mut displays: Vec<DisplayInfo>,
    ) -> Result<Self> {
        let slots: Vec<Arc<FrameSlot>> = node_ids.iter().map(|_| Arc::default()).collect();
        let quit = spawn_pipewire(fd, node_ids, &slots)?;
        for _ in 0..50 {
            if slots.iter().all(|s| s.frame_size().is_some()) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        for (display, slot) in displays.iter_mut().zip(&slots) {
            if let Some((w, h)) = slot.frame_size() {
                display.width = w;
                display.height = h;
            }
        }
        Ok(Self {
            displays,
            slots,
            quit,
        })
    }

    pub fn slots(&self) -> Vec<Arc<FrameSlot>> {
        self.slots.clone()
    }
}

impl CaptureBackend for PipeWireCapture {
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

impl Drop for PipeWireCapture {
    fn drop(&mut self) {
        let _ = self.quit.send(());
    }
}

/// Runs a PipeWire main loop on a dedicated thread with one video stream per node.
fn spawn_pipewire(
    fd: Option<OwnedFd>,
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
                slot.mark_closed();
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
    fd: Option<OwnedFd>,
    node_ids: &[u32],
    slots: &[Arc<FrameSlot>],
    quit_rx: pw::channel::Receiver<()>,
    ready_tx: &std::sync::mpsc::Sender<Result<(), String>>,
) -> Result<()> {
    pw::init();
    let mainloop = pw::main_loop::MainLoopRc::new(None)?;
    let context = pw::context::ContextRc::new(&mainloop, None)?;
    let core = match fd {
        Some(fd) => context.connect_fd_rc(fd, None)?,
        None => context.connect_rc(None)?,
    };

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
                    data.slot.mark_closed();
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
