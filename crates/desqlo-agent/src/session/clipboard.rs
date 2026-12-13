//! One explicit operator gesture per transfer. Never poll the idle pasteboard.
use super::*;
use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString};
use objc2_foundation::NSString;

fn with_board<T>(f: impl FnOnce(&NSPasteboard) -> T) -> T {
    #[cfg(not(test))]
    let board = NSPasteboard::generalPasteboard();
    #[cfg(test)]
    let board = NSPasteboard::pasteboardWithName(&NSString::from_str(&format!(
        "desqlo-test-{}",
        std::process::id()
    )));
    f(&board)
}

#[cfg(test)]
pub(super) fn simulate_copy() {
    with_board(|board| assert!(write(board, "Mac selection 🧪")));
}

#[derive(Deserialize)]
struct Request {
    id: u32,
    op: String,
    text: Option<String>,
}

fn shortcut(input: &dyn InputBackend, letter: char) {
    input.release_all();
    input.key_event(UnifiedKey::Meta, true);
    input.key_event(UnifiedKey::Char(letter), true);
    input.key_event(UnifiedKey::Char(letter), false);
    input.key_event(UnifiedKey::Meta, false);
}

fn read(board: &NSPasteboard) -> Option<String> {
    // SAFETY: AppKit's immutable public text type is available on all supported macOS versions.
    let value = board.stringForType(unsafe { NSPasteboardTypeString })?;
    if value.length() > MAX_TYPED_TEXT {
        return None;
    }
    let text = value.to_string();
    (!text.is_empty() && text.len() <= MAX_TYPED_TEXT).then_some(text)
}

fn write(board: &NSPasteboard, text: &str) -> bool {
    if text.is_empty() || text.len() > MAX_TYPED_TEXT {
        return false;
    }
    board.clearContents();
    // SAFETY: See read().
    board.setString_forType(&NSString::from_str(text), unsafe { NSPasteboardTypeString })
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
    let mut reply = json!({"id":id});
    match op.as_str() {
        "paste" => {
            if with_board(|board| write(board, text.as_deref().unwrap_or_default())) {
                shortcut(input, 'v');
            } else {
                reply["error"] = json!("Could not set Mac clipboard. Use up to 64 KiB of text.");
            }
        }
        "copy" | "fetch" => {
            let before = with_board(|board| board.changeCount());
            if op == "copy" {
                shortcut(input, 'c');
            }
            // A failed Copy must never return the previous clipboard contents.
            for _ in 0..40 {
                if deadline.remaining().is_zero() || ctx.sender.is_closed() {
                    return;
                }
                if op == "fetch" || with_board(|board| board.changeCount()) != before {
                    if let Some(value) = with_board(read) {
                        reply["text"] = json!(value);
                        break;
                    }
                    if op == "fetch" {
                        break;
                    }
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            if reply.get("text").is_none() {
                reply["error"] = json!("No text copied. Select text up to 64 KiB and try again.");
            }
        }
        _ => return,
    }
    if !deadline.remaining().is_zero() {
        ctx.sender
            .send_json(Channel::Input, packet_kind::CLIPBOARD_TRANSFER, reply)
            .await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_pasteboard_round_trip() {
        let board = NSPasteboard::pasteboardWithUniqueName();
        let value = "  café 🧪\nline two  ";
        assert!(write(&board, value));
        assert_eq!(read(&board).as_deref(), Some(value));
        assert!(!write(&board, &"é".repeat(32769)));
        assert_eq!(read(&board).as_deref(), Some(value));
        board.clearContents();
    }
}
