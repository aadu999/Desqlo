//! Gesture-only plain text transfers via the display session's clipboard tools.
use super::*;
use std::process::Stdio;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    time::{sleep, timeout},
};

#[derive(Clone, Copy)]
enum Display {
    Wayland,
    X11,
}

fn display() -> Option<Display> {
    let installed = |path: &str| std::path::Path::new(path).is_file();
    let connected = |name| std::env::var_os(name).is_some_and(|v| !v.is_empty());
    if connected("WAYLAND_DISPLAY") {
        (installed("/usr/bin/wl-paste") && installed("/usr/bin/wl-copy"))
            .then_some(Display::Wayland)
    } else {
        (connected("DISPLAY") && installed("/usr/bin/xclip")).then_some(Display::X11)
    }
}

pub(super) fn available() -> bool {
    display().is_some()
}

impl Display {
    fn command(self, write: bool) -> Command {
        let mut cmd = match self {
            Self::X11 => {
                let mut cmd = Command::new("/usr/bin/xclip");
                cmd.args([
                    "-selection",
                    "clipboard",
                    if write { "-in" } else { "-out" },
                ]);
                cmd
            }
            Self::Wayland if write => {
                let mut cmd = Command::new("/usr/bin/wl-copy");
                cmd.args(["--type", "text/plain;charset=utf-8"]);
                cmd
            }
            Self::Wayland => {
                let mut cmd = Command::new("/usr/bin/wl-paste");
                cmd.args(["--no-newline", "--type", "text"]);
                cmd
            }
        };
        cmd.kill_on_drop(true).stderr(Stdio::null());
        cmd
    }

    // None denotes a timeout or failed transport. Empty strings denote no text.
    async fn read(self) -> Option<String> {
        timeout(Duration::from_millis(500), async {
            let mut child = self
                .command(false)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .spawn()
                .ok()?;
            let mut bytes = Vec::new();
            child
                .stdout
                .take()?
                .take((MAX_TYPED_TEXT + 1) as u64)
                .read_to_end(&mut bytes)
                .await
                .ok()?;
            if bytes.len() > MAX_TYPED_TEXT {
                return None;
            }
            if !child.wait().await.ok()?.success() {
                return Some(String::new());
            }
            String::from_utf8(bytes).ok()
        })
        .await
        .ok()
        .flatten()
    }

    async fn write(self, text: &str) -> Option<()> {
        if text.is_empty() || text.len() > MAX_TYPED_TEXT {
            return None;
        }
        timeout(Duration::from_secs(1), async {
            let mut child = self
                .command(true)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .spawn()
                .ok()?;
            child.stdin.take()?.write_all(text.as_bytes()).await.ok()?;
            child.wait().await.ok()?.success().then_some(())
        })
        .await
        .ok()
        .flatten()
    }
}

fn shortcut(input: &dyn InputBackend, letter: char) {
    input.release_all();
    input.key_event(UnifiedKey::Control, true);
    input.key_event(UnifiedKey::Char(letter), true);
    input.key_event(UnifiedKey::Char(letter), false);
    input.key_event(UnifiedKey::Control, false);
}

#[derive(Deserialize)]
struct Request {
    id: u32,
    op: String,
    text: Option<String>,
}

pub(super) async fn transfer(
    ctx: &SessionContext,
    deadline: OperatorDeadline,
    input: &dyn InputBackend,
    packet: &FramePacket,
) {
    let Ok(Request { id, op, text }) = packet.parse_meta::<Request>() else {
        return;
    };
    let live = || !deadline.remaining().is_zero() && !ctx.sender.is_closed();
    let mut reply = json!({"id":id,"error":"Clipboard unavailable. Check xclip or wl-clipboard and select up to 64 KiB of text."});
    if let Some(board) = display() {
        match op.as_str() {
            "paste" => {
                if board
                    .write(text.as_deref().unwrap_or_default())
                    .await
                    .is_some()
                    && live()
                {
                    shortcut(input, 'v');
                    reply = json!({"id":id});
                }
            }
            "copy" | "fetch" => {
                let before = board.read().await;
                if op == "fetch" {
                    if let Some(value) = before.filter(|v| !v.is_empty()) {
                        reply = json!({"id":id,"text":value});
                    }
                } else if let Some(previous) = before
                    && live()
                {
                    shortcut(input, 'c');
                    // Never send the previous clipboard when an application ignores Ctrl+C.
                    let start = Instant::now();
                    while start.elapsed() < Duration::from_millis(850) && live() {
                        sleep(Duration::from_millis(60)).await;
                        let Some(value) = board.read().await else {
                            break;
                        };
                        if !value.is_empty() && value != previous {
                            reply = json!({"id":id,"text":value});
                            break;
                        }
                    }
                    if reply.get("error").is_some() {
                        reply["error"] =
                            json!("No new text detected. Use Get Linux text for an existing copy.");
                    }
                }
            }
            _ => return,
        }
    }
    if live() {
        ctx.sender
            .send_json(Channel::Input, packet_kind::CLIPBOARD_TRANSFER, reply)
            .await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    #[ignore = "run only on a disposable Xvfb display"]
    async fn x11_clipboard_round_trip() {
        round_trip(Display::X11).await;
    }

    #[tokio::test]
    #[ignore = "run only on a disposable Wayland display"]
    async fn wayland_clipboard_round_trip() {
        round_trip(Display::Wayland).await;
    }

    async fn round_trip(board: Display) {
        let sample = "  café 🧪\nsecond line  ";
        board.write(sample).await.unwrap();
        assert_eq!(board.read().await.as_deref(), Some(sample));
        assert!(board.write(&"x".repeat(MAX_TYPED_TEXT + 1)).await.is_none());
        assert_eq!(board.read().await.as_deref(), Some(sample));
    }
}
