use super::*;
use std::ffi::{CStr, CString, c_char};
type Action = (i32, String, String);
struct Bridge {
    send: mpsc::Sender<Action>,
    receive: mpsc::Receiver<[String; 3]>,
}

// All widget calls and callbacks run on the main thread. The worker owns
// subprocesses and never receives a native pointer.
unsafe extern "C" {
    fn show_panel(data: *mut std::ffi::c_void, host: *const c_char, id: *const c_char);
    fn update_panel(status: *const c_char, url: *const c_char, detail: *const c_char);
}
#[unsafe(no_mangle)]
unsafe extern "C" fn perform(data: *mut Bridge, action: i32, a: *const c_char, b: *const c_char) {
    let text = |p| unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned();
    let _ = unsafe { &*data }.send.send((action, text(a), text(b)));
}
#[unsafe(no_mangle)]
unsafe extern "C" fn refresh(data: *mut Bridge) {
    for state in unsafe { &*data }.receive.try_iter() {
        let [status, url, message] = state.map(|s| CString::new(s).unwrap_or_default());
        unsafe { update_panel(status.as_ptr(), url.as_ptr(), message.as_ptr()) };
    }
}
pub fn run(mut panel: Panel) {
    let path = panel.folder.join("named-tunnel");
    let cfg = if private(&path, false) {
        fs::read_to_string(path).unwrap_or_default()
    } else {
        String::new()
    };
    let args: Vec<_> = env::args().skip(1).collect();
    let cfg = match args.as_slice() {
        [mode] if mode == "--quick" => String::new(),
        [mode, host, id] if mode == "--named" && named(host, id) => format!("{host}\n{id}"),
        _ => cfg,
    };
    let mut lines = cfg.lines();
    let (host, id) = (
        lines.next().unwrap_or_default(),
        lines.next().unwrap_or_default(),
    );
    let (host, id) = if named(host, id) {
        (host, id)
    } else {
        ("", "")
    };
    let (send, rx) = mpsc::channel::<Action>();
    let (tx, receive) = mpsc::channel();
    let mut bridge = Bridge { send, receive };
    if args == ["--local"] {
        let _ = bridge.send.send((1, String::new(), String::new()));
    }
    if args
        .first()
        .is_some_and(|m| m == "--quick" || m == "--named")
    {
        panel.message="Select Start tunnel to confirm HTTPS sharing. Open Agent separately to share the desktop.".into();
    }
    let host = CString::new(host).unwrap();
    let id = CString::new(id).unwrap();
    let worker = thread::spawn(move || {
        let mut last = panel.snapshot();
        let _ = tx.send(last.clone());
        loop {
            panel.tick();
            let state = panel.snapshot();
            if last != state {
                last = state.clone();
                let _ = tx.send(state);
            }
            match rx.recv_timeout(Duration::from_millis(if panel.tunnel.is_some() {
                15
            } else {
                350
            })) {
                Ok((n, a, b)) => {
                    if n == 0 {
                        break;
                    }
                    let _ = tx.send([last[0].clone(), last[1].clone(), "Working…".into()]);
                    panel.message = match panel.action(n, &a, &b) {
                        Ok(msg) => msg.into(),
                        Err(e) => e,
                    };
                    last = panel.snapshot();
                    let _ = tx.send(last.clone());
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
        panel.halt();
    });
    unsafe {
        show_panel(
            (&mut bridge as *mut Bridge).cast(),
            host.as_ptr(),
            id.as_ptr(),
        );
    }
    let _ = bridge.send.send((0, String::new(), String::new()));
    let _ = worker.join();
}
