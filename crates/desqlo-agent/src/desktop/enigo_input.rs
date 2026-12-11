use std::sync::mpsc;
use std::thread;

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

/// Input backend that forwards events to a dedicated thread owning the `Enigo` handle
/// (which is not `Send` on every platform).
pub struct EnigoInput {
    tx: mpsc::Sender<InputEvent>,
}

impl EnigoInput {
    pub fn spawn(settings: Settings, geometry: Vec<DisplayGeometry>) -> Result<Self> {
        let (tx, rx) = mpsc::channel::<InputEvent>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();
        thread::Builder::new()
            .name("desqlo-input".into())
            .spawn(move || {
                let mut enigo = match Enigo::new(&settings) {
                    Ok(e) => {
                        let _ = ready_tx.send(Ok(()));
                        e
                    }
                    Err(err) => {
                        let _ = ready_tx.send(Err(err.to_string()));
                        return;
                    }
                };
                let mut held = HeldInputs::default();
                while let Ok(event) = rx.recv() {
                    if let Err(err) = apply(&mut enigo, &geometry, &mut held, event) {
                        tracing::debug!("input event failed: {err}");
                    }
                }
                release_all(&mut enigo, &mut held);
            })?;
        ready_rx
            .recv()
            .map_err(|_| anyhow!("input thread exited during startup"))?
            .map_err(|e| anyhow!("cannot initialize input injection: {e}"))?;
        Ok(Self { tx })
    }
}

impl InputBackend for EnigoInput {
    fn send(&self, event: InputEvent) {
        let _ = self.tx.send(event);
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
            let gx = g.origin_x + (f64::from(x) / g.scale).round() as i32;
            let gy = g.origin_y + (f64::from(y) / g.scale).round() as i32;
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
