use super::*;
use std::ffi::{CStr, CString, c_char, c_void};
type Action = (i32, Vec<String>);
enum Event {
    Status([String; 3]),
    Qr(String, String, bool),
}
struct Bridge {
    send: mpsc::Sender<Action>,
    receive: mpsc::Receiver<Event>,
}
unsafe extern "C" {
    fn show_panel(
        ctx: *mut c_void,
        agent: i32,
        host: *const c_char,
        id: *const c_char,
        port: *const c_char,
        initial: *const c_char,
    );
    fn update_panel(status: *const c_char, url: *const c_char, detail: *const c_char);
    fn show_qr(
        value: *const c_char,
        description: *const c_char,
        pixels: *const u8,
        size: i32,
        verify: i32,
    );
}
fn string(s: &str) -> CString {
    CString::new(s).unwrap_or_default()
}
#[unsafe(no_mangle)]
unsafe extern "C" fn perform(data: *mut Bridge, n: i32, values: *const *const c_char) {
    let f = unsafe { std::slice::from_raw_parts(values, 5) }
        .iter()
        .map(|p| unsafe { CStr::from_ptr(*p) }.to_string_lossy().into_owned())
        .collect();
    let _ = unsafe { &*data }.send.send((n, f));
}
#[unsafe(no_mangle)]
unsafe extern "C" fn refresh(data: *mut Bridge) {
    for event in unsafe { &*data }.receive.try_iter() {
        match event {
            Event::Status([s, u, d]) => unsafe {
                update_panel(
                    string(&s).as_ptr(),
                    string(&u).as_ptr(),
                    string(&d).as_ptr(),
                )
            },
            Event::Qr(value, desc, verify) => {
                let Ok(code) = qrcode::QrCode::new(value.as_bytes()) else {
                    continue;
                };
                let size = code.width() + 8;
                let mut pixels = vec![255u8; size * size];
                for y in 0..code.width() {
                    for x in 0..code.width() {
                        if code[(x, y)] == qrcode::Color::Dark {
                            pixels[(y + 4) * size + x + 4] = 0;
                        }
                    }
                }
                unsafe {
                    show_qr(
                        string(&value).as_ptr(),
                        string(&desc).as_ptr(),
                        pixels.as_ptr(),
                        size as i32,
                        verify as i32,
                    );
                }
            }
        }
    }
}
pub fn run(panel: Panel) {
    let agent = panel
        .exe
        .file_name()
        .is_some_and(|v| v == "desqlo-agent-setup")
        || panel
            .exe
            .ancestors()
            .any(|p| p.file_name().is_some_and(|v| v == "Desqlo Agent.app"))
        || env::args().any(|a| a == "--agent" || a == "--setup" || a == "--advanced-host");
    let path = panel.folder.join("named-tunnel");
    let cfg = if private(&path, false) {
        fs::read_to_string(path).unwrap_or_default()
    } else {
        String::new()
    };
    let args: Vec<_> = env::args().skip(1).collect();
    let cfg = match args.as_slice() {
        [mode] if mode == "--quick" => String::new(),
        [mode, h, id] if mode == "--named" && named(h, id) => format!("{h}\n{id}"),
        _ => cfg,
    };
    let mut fields = cfg.lines();
    let (host, id) = (
        fields.next().unwrap_or_default(),
        fields.next().unwrap_or_default(),
    );
    let (host, id) = if named(host, id) {
        (host, id)
    } else {
        ("", "")
    };
    let port = panel.port.to_string();
    let (send, rx) = mpsc::channel::<Action>();
    let (tx, receive) = mpsc::channel();
    let mut bridge = Bridge { send, receive };
    if args == ["--local"] && !agent {
        let _ = bridge
            .send
            .send((1, vec![port.clone(), String::new(), String::new()]));
    }
    let initial = if args == ["--advanced-host"] {
        "Tools"
    } else if agent {
        if config(&panel.home).exists() {
            "Session"
        } else {
            "Enroll"
        }
    } else if !panel.db().exists() {
        "Account"
    } else {
        match args.first().map(String::as_str) {
            Some("--anywhere") => "Anywhere",
            None if panel.has_relay() => "Anywhere",
            Some("--direct-https") => "Direct HTTPS",
            Some("--quick" | "--named") => "Cloudflare",
            Some("--local") => "This computer",
            _ => "This computer",
        }
    };
    let worker = thread::spawn(move || {
        let mut app = desktop::App::new(panel, agent);
        if agent {
            app.panel.message =
                "Use View only for your first connection. Stop sharing before pairing a browser."
                    .into();
        } else if !private(&app.panel.db(), false) {
            app.panel.message =
                "Create an admin password, then choose This computer to start sharing.".into();
        } else if initial == "Anywhere" {
            app.panel.message = if app.panel.has_relay() {
                "Your relay is saved. Choose Share this PC to reconnect."
            } else {
                "Choose the private setup file created by relay-init on your Desqlo relay."
            }
            .into();
        } else if args == ["--direct-https"] {
            app.panel.message =
                "Choose Share this PC for view-only access or Start gateway for a dashboard only."
                    .into();
        } else if args
            .first()
            .is_some_and(|m| m == "--quick" || m == "--named")
        {
            app.panel.message =
                "Open Cloudflare and select Start tunnel to confirm public sharing.".into();
        }
        let mut last = app.snapshot();
        let _ = tx.send(Event::Status(last.clone()));
        loop {
            app.tick();
            let state = app.snapshot();
            if state != last {
                last = state;
                let _ = tx.send(Event::Status(last.clone()));
            }
            match rx.recv_timeout(Duration::from_millis(
                if app.panel.tunnel.is_some() || app.panel.proxy.is_some() {
                    15
                } else {
                    350
                },
            )) {
                Ok((0, _)) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Ok((n, values)) => {
                    let _ = tx.send(Event::Status([
                        last[0].clone(),
                        last[1].clone(),
                        "Working…".into(),
                    ]));
                    let outcome = app.act(n, &values);
                    let name = match n {
                        1 => "Start gateway",
                        2 => "Stop gateway",
                        3 => "Start tunnel",
                        4 => "Stop tunnel",
                        5 => "Restart tunnel",
                        6 => "End test",
                        7 => "Reset password",
                        8 => "Dashboard",
                        9 => "Create account",
                        10 => "Issue pairing code",
                        11..=13 => "Provider settings",
                        14 | 55 => "Direct HTTPS",
                        15 | 17 => "HTTPS",
                        56..=58 => "Anywhere",
                        20 => "Enroll agent",
                        21 => "Fingerprint",
                        22 => "View only",
                        23 => "Start with MFA",
                        24 => "Stop sharing",
                        25..=28 => "Browser pairing",
                        29 => "Stop login service",
                        30..=36 => "Engineering tools",
                        40..=43 => "Workspace",
                        48 => "Share with MFA",
                        54 => "Advanced controls",
                        51..=53 => "Reverse proxy",
                        45 => "Share this computer",
                        46 => "Stop local sharing",
                        47 => "Local fingerprint",
                        _ => "Activity",
                    };
                    if n != 19 {
                        let mut tm = unsafe { std::mem::zeroed::<libc::tm>() };
                        unsafe {
                            libc::localtime_r(&(now() as libc::time_t), &mut tm);
                        }
                        app.events.insert(
                            0,
                            format!(
                                "{:02}:{:02}:{:02}   {name}   ·   {}",
                                tm.tm_hour,
                                tm.tm_min,
                                tm.tm_sec,
                                if outcome.is_ok() { "OK" } else { "Failed" }
                            ),
                        );
                        app.events.truncate(80);
                    }
                    app.panel.message = outcome.unwrap_or_else(|e| format!("Unavailable · {e}"));
                    last = app.snapshot();
                    let _ = tx.send(Event::Status(last.clone()));
                    if let Some((value, desc, verify)) = app.qr.take() {
                        let _ = tx.send(Event::Qr(value, desc, verify));
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
        app.panel.halt();
    });
    unsafe {
        show_panel(
            (&mut bridge as *mut Bridge).cast(),
            agent as i32,
            string(host).as_ptr(),
            string(id).as_ptr(),
            string(&port).as_ptr(),
            string(initial).as_ptr(),
        );
    }
    let _ = bridge.send.send((0, vec![]));
    let _ = worker.join();
}
