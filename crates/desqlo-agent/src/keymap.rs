use desqlo_proto::UnifiedKey;

/// Maps a [`UnifiedKey`] to an X11 keysym (used by X11 and the XDG RemoteDesktop portal).
pub fn unified_to_keysym(key: UnifiedKey) -> Option<u32> {
    use UnifiedKey::*;
    Some(match key {
        Return => 0xff0d,
        NumpadEnter => 0xff8d,
        Space => 0x0020,
        Tab => 0xff09,
        Backspace => 0xff08,
        Escape => 0xff1b,
        Delete => 0xffff,
        Insert => 0xff63,
        Home => 0xff50,
        End => 0xff57,
        PageUp => 0xff55,
        PageDown => 0xff56,
        UpArrow => 0xff52,
        DownArrow => 0xff54,
        LeftArrow => 0xff51,
        RightArrow => 0xff53,
        CapsLock => 0xffe5,
        Apps => 0xff67,
        F1 => 0xffbe,
        F2 => 0xffbf,
        F3 => 0xffc0,
        F4 => 0xffc1,
        F5 => 0xffc2,
        F6 => 0xffc3,
        F7 => 0xffc4,
        F8 => 0xffc5,
        F9 => 0xffc6,
        F10 => 0xffc7,
        F11 => 0xffc8,
        F12 => 0xffc9,
        Control => 0xffe3,
        RControl => 0xffe4,
        Shift => 0xffe1,
        RShift => 0xffe2,
        Alt => 0xffe9,
        RAlt => 0xffea,
        Meta => 0xffeb,
        RWin => 0xffec,
        Char(c) => return char_to_keysym(c),
    })
}

/// Maps a printable character to its X11 keysym (Latin-1 directly, otherwise Unicode keysym).
pub fn char_to_keysym(c: char) -> Option<u32> {
    let cp = c as u32;
    match cp {
        0x20..=0x7e | 0xa0..=0xff => Some(cp),
        _ if c.is_control() => None,
        _ => Some(0x0100_0000 | cp),
    }
}

/// Linux evdev button codes (`BTN_LEFT` .. `BTN_EXTRA`).
pub mod evdev {
    pub const BTN_LEFT: i32 = 0x110;
    pub const BTN_RIGHT: i32 = 0x111;
    pub const BTN_MIDDLE: i32 = 0x112;
    pub const BTN_SIDE: i32 = 0x113;
    pub const BTN_EXTRA: i32 = 0x114;
}

#[cfg(all(feature = "desktop", any(target_os = "linux", target_os = "macos")))]
pub use enigo_map::unified_to_enigo;

#[cfg(all(feature = "desktop", any(target_os = "linux", target_os = "macos")))]
mod enigo_map {
    use desqlo_proto::UnifiedKey;
    use enigo::Key;

    /// Maps a [`UnifiedKey`] to an `enigo` key for the X11 and macOS input backends.
    pub fn unified_to_enigo(key: UnifiedKey) -> Option<Key> {
        use UnifiedKey::*;
        Some(match key {
            Return => Key::Return,
            NumpadEnter => numpad_enter(),
            Space => Key::Space,
            Tab => Key::Tab,
            Backspace => Key::Backspace,
            Escape => Key::Escape,
            Delete => Key::Delete,
            Insert => insert(),
            Home => Key::Home,
            End => Key::End,
            PageUp => Key::PageUp,
            PageDown => Key::PageDown,
            UpArrow => Key::UpArrow,
            DownArrow => Key::DownArrow,
            LeftArrow => Key::LeftArrow,
            RightArrow => Key::RightArrow,
            CapsLock => Key::CapsLock,
            Apps => apps()?,
            F1 => Key::F1,
            F2 => Key::F2,
            F3 => Key::F3,
            F4 => Key::F4,
            F5 => Key::F5,
            F6 => Key::F6,
            F7 => Key::F7,
            F8 => Key::F8,
            F9 => Key::F9,
            F10 => Key::F10,
            F11 => Key::F11,
            F12 => Key::F12,
            Control => Key::Control,
            RControl => Key::RControl,
            Shift => Key::Shift,
            RShift => Key::RShift,
            Alt => Key::Alt,
            RAlt => ralt(),
            Meta => Key::Meta,
            RWin => rwin(),
            Char(c) if c.is_control() => return None,
            Char(c) => Key::Unicode(c),
        })
    }

    #[cfg(target_os = "linux")]
    fn numpad_enter() -> Key {
        Key::Other(0xff8d)
    }
    #[cfg(target_os = "macos")]
    fn numpad_enter() -> Key {
        // kVK_ANSI_KeypadEnter
        Key::Other(0x4c)
    }

    #[cfg(target_os = "linux")]
    fn insert() -> Key {
        Key::Insert
    }
    #[cfg(target_os = "macos")]
    fn insert() -> Key {
        Key::Help
    }

    #[cfg(target_os = "linux")]
    fn apps() -> Option<Key> {
        Some(Key::Other(0xff67))
    }
    #[cfg(target_os = "macos")]
    fn apps() -> Option<Key> {
        None
    }

    #[cfg(target_os = "linux")]
    fn ralt() -> Key {
        Key::Other(0xffea)
    }
    #[cfg(target_os = "macos")]
    fn ralt() -> Key {
        Key::ROption
    }

    #[cfg(target_os = "linux")]
    fn rwin() -> Key {
        Key::Other(0xffec)
    }
    #[cfg(target_os = "macos")]
    fn rwin() -> Key {
        Key::RCommand
    }
}
