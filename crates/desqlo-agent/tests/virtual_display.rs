//! Run explicitly inside a fresh, private Xvfb display. Never inspect the user's display.
#![cfg(all(target_os = "linux", feature = "desktop"))]
use desqlo_agent::{CaptureBackend, desktop::x11::X11Capture};

#[test]
#[ignore = "requires scripts/test-virtual-display.sh"]
fn captures_private_virtual_display() {
    assert_eq!(std::env::var("DESQLO_TEST_XVFB").as_deref(), Ok("1"));
    let mut capture = X11Capture::connect(None).unwrap();
    let frame = capture.capture(0).unwrap();
    assert_eq!((frame.width, frame.height), (1280, 720));
    assert!(
        std::process::Command::new("xsetroot")
            .args(["-solid", "#225588"])
            .status()
            .unwrap()
            .success()
    );
    let changed = capture.capture(0).unwrap();
    assert_ne!(changed.rgba, frame.rgba);
    assert_eq!(&changed.rgba[..4], &[0x22, 0x55, 0x88, 255]);
}
