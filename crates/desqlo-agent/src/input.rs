use desqlo_proto::UnifiedKey;
use serde::Deserialize;

/// Mouse buttons accepted on the `Input` channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

impl MouseButton {
    pub fn evdev_code(self) -> i32 {
        use crate::keymap::evdev::*;
        match self {
            Self::Left => BTN_LEFT,
            Self::Right => BTN_RIGHT,
            Self::Middle => BTN_MIDDLE,
            Self::Back => BTN_SIDE,
            Self::Forward => BTN_EXTRA,
        }
    }
}

/// A single input action, delivered to a backend worker in order.
#[derive(Debug, Clone, PartialEq)]
pub enum InputEvent {
    /// Absolute position in captured-frame pixels of `display_idx`.
    MouseMove {
        display_idx: u32,
        x: i32,
        y: i32,
    },
    MouseButton {
        button: MouseButton,
        down: bool,
    },
    /// Wheel notches; positive `dy` scrolls down, positive `dx` scrolls right.
    MouseWheel {
        dx: i32,
        dy: i32,
    },
    Key {
        key: UnifiedKey,
        down: bool,
    },
    Text(String),
    /// Releases every key and button still held (viewer left or lost focus).
    ReleaseAll,
}

/// Injects keyboard and mouse input into the desktop session.
///
/// Implementations queue events to a dedicated worker, so calls never block the caller.
pub trait InputBackend: Send + Sync {
    fn send(&self, event: InputEvent);

    fn move_mouse(&self, display_idx: u32, x: i32, y: i32) {
        self.send(InputEvent::MouseMove { display_idx, x, y });
    }

    fn mouse_button(&self, button: MouseButton, down: bool) {
        self.send(InputEvent::MouseButton { button, down });
    }

    fn mouse_wheel(&self, dx: i32, dy: i32) {
        self.send(InputEvent::MouseWheel { dx, dy });
    }

    fn key_event(&self, key: UnifiedKey, down: bool) {
        self.send(InputEvent::Key { key, down });
    }

    fn type_text(&self, text: &str) {
        self.send(InputEvent::Text(text.to_string()));
    }

    fn release_all(&self) {
        self.send(InputEvent::ReleaseAll);
    }
}

/// Tracks held keys/buttons so a worker can release them on [`InputEvent::ReleaseAll`].
#[derive(Debug, Default)]
pub struct HeldInputs {
    keys: Vec<UnifiedKey>,
    buttons: Vec<MouseButton>,
}

impl HeldInputs {
    pub fn key(&mut self, key: UnifiedKey, down: bool) {
        self.keys.retain(|k| *k != key);
        if down {
            self.keys.push(key);
        }
    }

    pub fn button(&mut self, button: MouseButton, down: bool) {
        self.buttons.retain(|b| *b != button);
        if down {
            self.buttons.push(button);
        }
    }

    /// Returns and clears everything currently held (most recent first).
    pub fn drain(&mut self) -> (Vec<UnifiedKey>, Vec<MouseButton>) {
        let mut keys = std::mem::take(&mut self.keys);
        let mut buttons = std::mem::take(&mut self.buttons);
        keys.reverse();
        buttons.reverse();
        (keys, buttons)
    }
}
