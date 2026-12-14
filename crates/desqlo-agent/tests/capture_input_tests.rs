use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use desqlo_agent::config::generate_signing_key;
use desqlo_agent::input::HeldInputs;
use desqlo_agent::keymap::{self, evdev};
use desqlo_agent::{
    AgentConfig, DesktopEnv, EncodedTile, MouseButton, TileEncoder, capabilities,
    probe_desktop_backends_with,
};
use desqlo_proto::{TileEncoding, UnifiedKey};
use image::ImageFormat;

fn solid(w: u32, h: u32, px: [u8; 4]) -> Vec<u8> {
    px.repeat((w * h) as usize)
}

fn rects(tiles: &[EncodedTile]) -> Vec<(u32, u32, u32, u32)> {
    tiles
        .iter()
        .map(|t| (t.meta.x, t.meta.y, t.meta.width, t.meta.height))
        .collect()
}

fn set_px(buf: &mut [u8], w: u32, x: u32, y: u32, px: [u8; 4]) {
    let i = ((y * w + x) * 4) as usize;
    buf[i..i + 4].copy_from_slice(&px);
}

fn tile_pixels(buf: &[u8], w: u32, tile: &EncodedTile) -> Vec<u8> {
    let m = &tile.meta;
    let mut out = Vec::new();
    for y in m.y..m.y + m.height {
        let start = ((y * w + m.x) * 4) as usize;
        out.extend_from_slice(&buf[start..start + (m.width * 4) as usize]);
    }
    out
}

#[test]
fn test_dirty_tile_encoder_minimal_diff() {
    let mut enc = TileEncoder::new(64);
    assert_eq!(enc.tile_size(), 64);
    let (w, h) = (256u32, 256u32);
    let base = solid(w, h, [30, 60, 90, 255]);

    // First frame is a keyframe: 4x4 tiles, all flat → lossless WebP.
    let tiles = enc.encode_diff(0, w, h, &base);
    assert_eq!(tiles.len(), 16);
    assert!(tiles.iter().all(|t| t.meta.encoding == TileEncoding::WebP));
    assert!(
        tiles
            .iter()
            .all(|t| t.meta.display_idx == 0 && !t.data.is_empty())
    );
    let mut expected = Vec::new();
    for ty in 0..4 {
        for tx in 0..4 {
            expected.push((tx * 64, ty * 64, 64, 64));
        }
    }
    assert_eq!(rects(&tiles), expected);

    // Identical frame → nothing to send.
    assert!(enc.encode_diff(0, w, h, &base).is_empty());

    // 10x10 change inside tile (col 1, row 2) → exactly that tile.
    let mut changed = base.clone();
    for y in 140..150 {
        for x in 70..80 {
            set_px(&mut changed, w, x, y, [255, 0, 0, 255]);
        }
    }
    let tiles = enc.encode_diff(0, w, h, &changed);
    assert_eq!(rects(&tiles), [(64, 128, 64, 64)]);
    let tile = &tiles[0];
    assert_eq!(tile.meta.encoding, TileEncoding::WebP);

    // Lossless WebP round-trips exactly.
    let decoded = image::load_from_memory_with_format(&tile.data, ImageFormat::WebP)
        .unwrap()
        .to_rgba8();
    assert_eq!(decoded.dimensions(), (64, 64));
    assert_eq!(decoded.into_raw(), tile_pixels(&changed, w, tile));

    // Change on an exact tile boundary pixel only affects its own tile.
    let mut boundary = changed.clone();
    set_px(&mut boundary, w, 191, 63, [0, 255, 0, 255]);
    assert_eq!(
        rects(&enc.encode_diff(0, w, h, &boundary)),
        [(128, 0, 64, 64)]
    );
    assert!(enc.encode_diff(0, w, h, &boundary).is_empty());

    // reset() forces a full keyframe.
    enc.reset();
    assert_eq!(enc.encode_diff(0, w, h, &boundary).len(), 16);
    assert!(enc.encode_diff(0, w, h, &boundary).is_empty());

    // Display index change → full frame for the new display.
    let tiles = enc.encode_diff(1, w, h, &boundary);
    assert_eq!(tiles.len(), 16);
    assert!(tiles.iter().all(|t| t.meta.display_idx == 1));
    assert!(enc.encode_diff(1, w, h, &boundary).is_empty());

    // Malformed buffers produce nothing and don't disturb the previous-frame state.
    assert!(
        enc.encode_diff(1, w, h, &boundary[..boundary.len() - 1])
            .is_empty()
    );
    assert!(enc.encode_diff(1, w, h, &[]).is_empty());
    assert!(enc.encode_diff(1, 0, h, &[]).is_empty());
    assert!(enc.encode_diff(1, w, 0, &[]).is_empty());
    assert!(enc.encode_diff(1, w, h, &boundary).is_empty());

    // Noisy tile → JPEG; flat neighbours → WebP.
    let mut noisy = boundary.clone();
    let mut noise = vec![0u8; 64 * 64 * 4];
    getrandom::fill(&mut noise).unwrap();
    for y in 0..64u32 {
        for x in 0..64u32 {
            let i = ((y * 64 + x) * 4) as usize;
            set_px(
                &mut noisy,
                w,
                192 + x,
                192 + y,
                [noise[i], noise[i + 1], noise[i + 2], 255],
            );
        }
    }
    let tiles = enc.encode_diff(1, w, h, &noisy);
    assert_eq!(rects(&tiles), [(192, 192, 64, 64)]);
    assert_eq!(tiles[0].meta.encoding, TileEncoding::Jpeg);
    let decoded = image::load_from_memory_with_format(&tiles[0].data, ImageFormat::Jpeg).unwrap();
    assert_eq!((decoded.width(), decoded.height()), (64, 64));

    // Keyframe of the noisy frame mixes both encodings.
    enc.reset();
    let tiles = enc.encode_diff(1, w, h, &noisy);
    assert_eq!(tiles.len(), 16);
    let jpeg: Vec<_> = tiles
        .iter()
        .filter(|t| t.meta.encoding == TileEncoding::Jpeg)
        .collect();
    assert_eq!(jpeg.len(), 1);
    assert_eq!((jpeg[0].meta.x, jpeg[0].meta.y), (192, 192));

    // Geometry change → full frame with clipped edge tiles.
    let (w2, h2) = (100u32, 70u32);
    let mut small = solid(w2, h2, [200, 200, 200, 255]);
    set_px(&mut small, w2, 99, 69, [1, 2, 3, 255]);
    let tiles = enc.encode_diff(1, w2, h2, &small);
    assert_eq!(
        rects(&tiles),
        [
            (0, 0, 64, 64),
            (64, 0, 36, 64),
            (0, 64, 64, 6),
            (64, 64, 36, 6)
        ]
    );
    for tile in &tiles {
        assert_eq!(tile.meta.encoding, TileEncoding::WebP);
        let img = image::load_from_memory_with_format(&tile.data, ImageFormat::WebP)
            .unwrap()
            .to_rgba8();
        assert_eq!(img.dimensions(), (tile.meta.width, tile.meta.height));
        assert_eq!(img.into_raw(), tile_pixels(&small, w2, tile));
    }
    assert!(enc.encode_diff(1, w2, h2, &small).is_empty());

    // Bottom-right edge pixel change → only the corner tile.
    set_px(&mut small, w2, 99, 69, [9, 9, 9, 255]);
    assert_eq!(
        rects(&enc.encode_diff(1, w2, h2, &small)),
        [(64, 64, 36, 6)]
    );

    // Tiny tile sizes are clamped.
    assert_eq!(TileEncoder::new(1).tile_size(), 8);
}

fn test_config() -> AgentConfig {
    let key = generate_signing_key().unwrap();
    AgentConfig {
        server_url: "http://127.0.0.1:1".into(),
        device_id: "dev-test".into(),
        ed25519_sk_b64: B64.encode(key.to_bytes()),
        ed25519_pk_b64: B64.encode(key.verifying_key().to_bytes()),
        wayland_restore_token: None,
    }
}

#[tokio::test]
async fn test_headless_fallback_capabilities() {
    let cfg = test_config();
    assert!(cfg.signing_key().is_ok());
    assert!(cfg.fingerprint().is_ok());

    let headless = DesktopEnv::headless();
    assert_eq!(headless, DesktopEnv::default());
    assert!(!headless.has_wayland());
    assert!(!headless.has_x11());

    #[cfg(target_os = "linux")]
    {
        let mut cfg = cfg;
        let before = cfg.clone();
        assert!(
            probe_desktop_backends_with(&headless, &mut cfg)
                .await
                .is_none()
        );
        assert_eq!(cfg, before, "headless probe must not touch the config");
    }
    #[cfg(not(target_os = "linux"))]
    let _ = probe_desktop_backends_with;

    assert_eq!(capabilities(false), ["shell", "files"]);
    assert_eq!(capabilities(true), ["desktop", "shell", "files"]);

    let env = |session: Option<&str>, display: Option<&str>, wayland: Option<&str>| DesktopEnv {
        session_type: session.map(str::to_string),
        display: display.map(str::to_string),
        wayland_display: wayland.map(str::to_string),
    };
    let wl = env(None, None, Some("wayland-0"));
    assert!(wl.has_wayland() && !wl.has_x11());
    let wl_session = env(Some("Wayland"), None, None);
    assert!(wl_session.has_wayland());
    let x = env(Some("x11"), Some(":0"), None);
    assert!(x.has_x11() && !x.has_wayland());
    let xwayland = env(Some("wayland"), Some(":0"), Some("wayland-0"));
    assert!(xwayland.has_wayland() && xwayland.has_x11());
    let tty = env(Some("tty"), None, None);
    assert!(!tty.has_wayland() && !tty.has_x11());
}

const ALL_KEYS: [UnifiedKey; 38] = {
    use UnifiedKey::*;
    [
        Return,
        NumpadEnter,
        Space,
        Tab,
        Backspace,
        Escape,
        Delete,
        Insert,
        Home,
        End,
        PageUp,
        PageDown,
        UpArrow,
        DownArrow,
        LeftArrow,
        RightArrow,
        CapsLock,
        Apps,
        F1,
        F2,
        F3,
        F4,
        F5,
        F6,
        F7,
        F8,
        F9,
        F10,
        F11,
        F12,
        Control,
        RControl,
        Shift,
        RShift,
        Alt,
        RAlt,
        Meta,
        RWin,
    ]
};

/// Compile-time exhaustiveness guard: adding a `UnifiedKey` variant breaks this match,
/// prompting an update to `ALL_KEYS`.
fn _exhaustive(key: UnifiedKey) {
    use UnifiedKey::*;
    match key {
        Return | NumpadEnter | Space | Tab | Backspace | Escape | Delete | Insert | Home | End
        | PageUp | PageDown | UpArrow | DownArrow | LeftArrow | RightArrow | CapsLock | Apps
        | F1 | F2 | F3 | F4 | F5 | F6 | F7 | F8 | F9 | F10 | F11 | F12 | Control | RControl
        | Shift | RShift | Alt | RAlt | Meta | RWin | Char(_) => {}
    }
}

#[test]
fn test_unified_key_mapping() {
    use keymap::unified_to_keysym as ks;
    use std::collections::HashSet;

    assert_eq!(ks(UnifiedKey::Return), Some(0xff0d));
    assert_eq!(ks(UnifiedKey::UpArrow), Some(0xff52));
    assert_eq!(ks(UnifiedKey::Space), Some(0x20));
    assert_eq!(ks(UnifiedKey::NumpadEnter), Some(0xff8d));
    assert_eq!(ks(UnifiedKey::RControl), Some(0xffe4));
    assert_eq!(ks(UnifiedKey::F1), Some(0xffbe));
    assert_eq!(ks(UnifiedKey::F12), Some(0xffc9));
    assert_eq!(ks(UnifiedKey::Char('a')), Some(0x61));
    assert_eq!(ks(UnifiedKey::Char('A')), Some(0x41));
    assert_eq!(ks(UnifiedKey::Char('~')), Some(0x7e));
    assert_eq!(ks(UnifiedKey::Char('é')), Some(0xe9));
    assert_eq!(ks(UnifiedKey::Char('Ω')), Some(0x0100_03a9));
    assert_eq!(ks(UnifiedKey::Char('😀')), Some(0x0101_f600));
    for c in ['\n', '\r', '\t', '\0', '\u{7f}', '\u{85}'] {
        assert_eq!(ks(UnifiedKey::Char(c)), None, "control char {c:?}");
        assert_eq!(keymap::char_to_keysym(c), None);
    }

    let mut seen = HashSet::new();
    for key in ALL_KEYS {
        let sym = ks(key).unwrap_or_else(|| panic!("{key:?} has no keysym"));
        assert!(seen.insert(sym), "{key:?} keysym {sym:#x} is not unique");
    }

    #[cfg(all(feature = "desktop", target_os = "linux"))]
    {
        use enigo::Key;
        use keymap::unified_to_enigo as ek;
        for key in ALL_KEYS {
            assert!(ek(key).is_some(), "{key:?} has no enigo mapping");
        }
        assert_eq!(ek(UnifiedKey::Return), Some(Key::Return));
        assert_eq!(ek(UnifiedKey::UpArrow), Some(Key::UpArrow));
        assert_eq!(ek(UnifiedKey::Space), Some(Key::Space));
        assert_eq!(ek(UnifiedKey::RControl), Some(Key::RControl));
        assert_eq!(ek(UnifiedKey::NumpadEnter), Some(Key::Other(0xff8d)));
        assert_eq!(ek(UnifiedKey::Apps), Some(Key::Other(0xff67)));
        assert_eq!(ek(UnifiedKey::RAlt), Some(Key::Other(0xffea)));
        assert_eq!(ek(UnifiedKey::RWin), Some(Key::Other(0xffec)));
        assert_eq!(ek(UnifiedKey::Char('a')), Some(Key::Unicode('a')));
        assert_eq!(ek(UnifiedKey::Char('Ω')), Some(Key::Unicode('Ω')));
        assert_eq!(ek(UnifiedKey::Char('\n')), None);
    }

    // MouseButton wire names and evdev codes.
    let buttons = [
        ("left", MouseButton::Left, evdev::BTN_LEFT, 0x110),
        ("right", MouseButton::Right, evdev::BTN_RIGHT, 0x111),
        ("middle", MouseButton::Middle, evdev::BTN_MIDDLE, 0x112),
        ("back", MouseButton::Back, evdev::BTN_SIDE, 0x113),
        ("forward", MouseButton::Forward, evdev::BTN_EXTRA, 0x114),
    ];
    for (name, button, code, raw) in buttons {
        let parsed: MouseButton = serde_json::from_str(&format!("\"{name}\"")).unwrap();
        assert_eq!(parsed, button);
        assert_eq!(button.evdev_code(), code);
        assert_eq!(code, raw);
    }
    assert!(serde_json::from_str::<MouseButton>("\"Left\"").is_err());
    assert!(serde_json::from_str::<MouseButton>("\"wheel\"").is_err());

    // HeldInputs tracks the current down-set and drains most-recent first.
    let mut held = HeldInputs::default();
    held.key(UnifiedKey::Shift, true);
    held.key(UnifiedKey::Char('a'), true);
    held.key(UnifiedKey::Control, true);
    held.key(UnifiedKey::Char('a'), false);
    held.key(UnifiedKey::Shift, true); // auto-repeat moves it to most recent, no duplicate
    held.key(UnifiedKey::Escape, false); // release of a never-pressed key is harmless
    held.button(MouseButton::Left, true);
    held.button(MouseButton::Right, true);
    held.button(MouseButton::Left, false);
    held.button(MouseButton::Middle, true);
    let (keys, buttons) = held.drain();
    assert_eq!(keys, [UnifiedKey::Shift, UnifiedKey::Control]);
    assert_eq!(buttons, [MouseButton::Middle, MouseButton::Right]);
    let (keys, buttons) = held.drain();
    assert!(keys.is_empty() && buttons.is_empty());
}
