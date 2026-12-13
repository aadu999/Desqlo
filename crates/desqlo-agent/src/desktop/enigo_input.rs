use anyhow::{Result, anyhow};
use enigo::{Axis, Button, Coordinate, Direction, Enigo, Keyboard, Mouse, Settings};

use crate::input::{HeldInputs, InputBackend, InputEvent, MouseButton};
use crate::keymap::unified_to_enigo;

/// Maps captured-frame pixels of one display to global input coordinates.
#[derive(Debug, Clone, Copy)]
pub struct DisplayGeometry {
    pub origin_x: i32,
    pub origin_y: i32,
    /// Captured pixels per input coordinate unit (2.0 on a Retina display).
    pub scale: f64,
}

impl DisplayGeometry {
    /// Builds a geometry, replacing a zero, negative, or non-finite `scale` with `1.0`.
    pub fn new(origin_x: i32, origin_y: i32, scale: f64) -> Self {
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        Self {
            origin_x,
            origin_y,
            scale,
        }
    }

    /// Global input coordinates of captured-frame pixel `(x, y)`.
    pub fn to_global(self, x: i32, y: i32) -> (i32, i32) {
        let scale = if self.scale.is_finite() && self.scale > 0.0 {
            self.scale
        } else {
            1.0
        };
        (
            self.origin_x
                .saturating_add((f64::from(x) / scale).round() as i32),
            self.origin_y
                .saturating_add((f64::from(y) / scale).round() as i32),
        )
    }
}

/// Owns the `Enigo` handle (not `Send` on every platform) and replays events into it.
struct Worker {
    enigo: Enigo,
    geometry: Vec<DisplayGeometry>,
    held: HeldInputs,
    #[cfg(target_os = "macos")]
    pending_move: Option<((i32, i32), std::time::Instant)>,
}

impl Worker {
    fn new(settings: &Settings, geometry: Vec<DisplayGeometry>) -> Result<Self, String> {
        let enigo = Enigo::new(settings).map_err(|e| e.to_string())?;
        Ok(Self {
            enigo,
            geometry,
            held: HeldInputs::default(),
            #[cfg(target_os = "macos")]
            pending_move: None,
        })
    }

    fn handle(&mut self, event: InputEvent) {
        // macOS posts motion asynchronously. Enigo constructs button events from
        // the current system cursor, which may still be at the previous point.
        #[cfg(target_os = "macos")]
        match &event {
            InputEvent::MouseMove { display_idx, x, y } => {
                self.pending_move = self
                    .geometry
                    .get(*display_idx as usize)
                    .map(|g| (g.to_global(*x, *y), std::time::Instant::now()));
            }
            InputEvent::MouseButton { .. } => {
                if let Some((target, sent)) = self.pending_move.take() {
                    while sent.elapsed() < std::time::Duration::from_millis(16) {
                        if self.enigo.location().ok() == Some(target) {
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(1));
                    }
                }
            }
            InputEvent::ReleaseAll => self.pending_move = None,
            _ => {}
        }
        if let Err(err) = apply(&mut self.enigo, &self.geometry, &mut self.held, event) {
            tracing::debug!("input event failed: {err}");
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        release_all(&mut self.enigo, &mut self.held);
    }
}

/// Input backend that forwards events to the worker owning the `Enigo` handle: a dedicated
/// thread on Linux/X11, the process main thread on macOS (see [`crate::main_thread`]).
pub struct EnigoInput {
    #[cfg(not(target_os = "macos"))]
    tx: std::sync::mpsc::Sender<InputEvent>,
    #[cfg(target_os = "macos")]
    id: u64,
}

#[cfg(not(target_os = "macos"))]
impl EnigoInput {
    pub fn spawn(settings: Settings, geometry: Vec<DisplayGeometry>) -> Result<Self> {
        use std::sync::mpsc;
        let (tx, rx) = mpsc::channel::<InputEvent>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();
        std::thread::Builder::new()
            .name("desqlo-input".into())
            .spawn(move || {
                let mut worker = match Worker::new(&settings, geometry) {
                    Ok(w) => {
                        let _ = ready_tx.send(Ok(()));
                        w
                    }
                    Err(err) => {
                        let _ = ready_tx.send(Err(err));
                        return;
                    }
                };
                while let Ok(event) = rx.recv() {
                    worker.handle(event);
                }
                // Dropping the worker releases anything still held.
            })?;
        ready_rx
            .recv()
            .map_err(|_| anyhow!("input thread exited during startup"))?
            .map_err(|e| anyhow!("cannot initialize input injection: {e}"))?;
        Ok(Self { tx })
    }
}

#[cfg(not(target_os = "macos"))]
impl InputBackend for EnigoInput {
    fn send(&self, event: InputEvent) {
        let _ = self.tx.send(event);
    }
}

#[cfg(target_os = "macos")]
mod main_thread_workers {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::Worker;

    thread_local! {
        /// Workers keyed by `EnigoInput::id`; only ever touched from the main-thread executor.
        pub(super) static WORKERS: RefCell<HashMap<u64, Worker>> = RefCell::new(HashMap::new());
    }

    static NEXT_ID: AtomicU64 = AtomicU64::new(1);

    pub(super) fn next_id() -> u64 {
        NEXT_ID.fetch_add(1, Ordering::Relaxed)
    }
}

#[cfg(target_os = "macos")]
impl EnigoInput {
    pub fn spawn(settings: Settings, geometry: Vec<DisplayGeometry>) -> Result<Self> {
        use std::sync::mpsc;
        use std::time::Duration;

        use main_thread_workers::{WORKERS, next_id};

        let id = next_id();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();
        let queued = crate::main_thread::run_on_main(Box::new(move || {
            let result = Worker::new(&settings, geometry).map(|worker| {
                WORKERS.with(|w| w.borrow_mut().insert(id, worker));
            });
            let _ = ready_tx.send(result);
        }));
        if !queued {
            return Err(anyhow!(
                "macOS input injection needs the main-thread executor (`desqlo-agent run`)"
            ));
        }
        // Generous: the first `Enigo::new` may show the Accessibility permission prompt.
        let ready = ready_rx
            .recv_timeout(Duration::from_secs(30))
            .map_err(|_| {
                // If the job still runs later, discard the worker it registers.
                crate::main_thread::run_on_main(Box::new(move || {
                    let worker = WORKERS.with(|w| w.borrow_mut().remove(&id));
                    drop(worker);
                }));
                anyhow!("main thread did not initialize input injection")
            })?;
        ready.map_err(|e| anyhow!("cannot initialize input injection: {e}"))?;
        Ok(Self { id })
    }
}

#[cfg(target_os = "macos")]
impl InputBackend for EnigoInput {
    fn send(&self, event: InputEvent) {
        let id = self.id;
        crate::main_thread::run_on_main(Box::new(move || {
            main_thread_workers::WORKERS.with(|w| {
                if let Some(worker) = w.borrow_mut().get_mut(&id) {
                    worker.handle(event);
                }
            });
        }));
    }
}

#[cfg(target_os = "macos")]
impl Drop for EnigoInput {
    fn drop(&mut self) {
        let id = self.id;
        crate::main_thread::run_on_main(Box::new(move || {
            let worker = main_thread_workers::WORKERS.with(|w| w.borrow_mut().remove(&id));
            // Dropped outside the `RefCell` borrow; releases anything still held.
            drop(worker);
        }));
    }
}

fn to_button(b: MouseButton) -> Button {
    match b {
        MouseButton::Left => Button::Left,
        MouseButton::Right => Button::Right,
        MouseButton::Middle => Button::Middle,
        MouseButton::Back => Button::Back,
        MouseButton::Forward => Button::Forward,
    }
}

fn dir(down: bool) -> Direction {
    if down {
        Direction::Press
    } else {
        Direction::Release
    }
}

fn apply(
    enigo: &mut Enigo,
    geometry: &[DisplayGeometry],
    held: &mut HeldInputs,
    event: InputEvent,
) -> Result<(), enigo::InputError> {
    match event {
        InputEvent::MouseMove { display_idx, x, y } => {
            let Some(g) = geometry.get(display_idx as usize) else {
                return Ok(());
            };
            let (gx, gy) = g.to_global(x, y);
            enigo.move_mouse(gx, gy, Coordinate::Abs)
        }
        InputEvent::MouseButton { button, down } => {
            held.button(button, down);
            enigo.button(to_button(button), dir(down))
        }
        InputEvent::MouseWheel { dx, dy } => {
            if dy != 0 {
                enigo.scroll(dy, Axis::Vertical)?;
            }
            if dx != 0 {
                enigo.scroll(dx, Axis::Horizontal)?;
            }
            Ok(())
        }
        InputEvent::Key { key, down } => {
            let Some(k) = unified_to_enigo(key) else {
                return Ok(());
            };
            held.key(key, down);
            enigo.key(k, dir(down))
        }
        InputEvent::Text(text) => enigo.text(&text),
        InputEvent::ReleaseAll => {
            release_all(enigo, held);
            Ok(())
        }
    }
}

fn release_all(enigo: &mut Enigo, held: &mut HeldInputs) {
    let (keys, buttons) = held.drain();
    for key in keys {
        if let Some(k) = unified_to_enigo(key) {
            let _ = enigo.key(k, Direction::Release);
        }
    }
    for button in buttons {
        let _ = enigo.button(to_button(button), Direction::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::DisplayGeometry;

    #[test]
    fn test_display_geometry_scale_is_sanitized() {
        for bad in [0.0, -2.0, f64::NAN, f64::INFINITY] {
            let g = DisplayGeometry::new(100, 50, bad);
            assert_eq!(g.scale, 1.0, "scale {bad}");
            assert_eq!(g.to_global(10, 20), (110, 70));
        }
        // Even a hand-built geometry with a zero scale never divides by zero.
        let raw = DisplayGeometry {
            origin_x: 0,
            origin_y: 0,
            scale: 0.0,
        };
        assert_eq!(raw.to_global(7, 9), (7, 9));

        let retina = DisplayGeometry::new(-1440, 0, 2.0);
        assert_eq!(retina.to_global(2880, 1800), (0, 900));
        assert_eq!(retina.to_global(3, 3), (-1438, 2));
    }
}
