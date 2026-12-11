use serde::{Deserialize, Serialize};

/// Cross-platform logical key representation shared between browser client and agents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum UnifiedKey {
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
    Char(char),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_unified_key_serde_roundtrip() {
        let keys = [
            UnifiedKey::Return,
            UnifiedKey::NumpadEnter,
            UnifiedKey::Space,
            UnifiedKey::Tab,
            UnifiedKey::Backspace,
            UnifiedKey::Escape,
            UnifiedKey::Delete,
            UnifiedKey::Insert,
            UnifiedKey::Home,
            UnifiedKey::End,
            UnifiedKey::PageUp,
            UnifiedKey::PageDown,
            UnifiedKey::UpArrow,
            UnifiedKey::DownArrow,
            UnifiedKey::LeftArrow,
            UnifiedKey::RightArrow,
            UnifiedKey::CapsLock,
            UnifiedKey::Apps,
            UnifiedKey::F1,
            UnifiedKey::F12,
            UnifiedKey::Control,
            UnifiedKey::RControl,
            UnifiedKey::Shift,
            UnifiedKey::RShift,
            UnifiedKey::Alt,
            UnifiedKey::RAlt,
            UnifiedKey::Meta,
            UnifiedKey::RWin,
            UnifiedKey::Char('a'),
            UnifiedKey::Char('Ω'),
        ];

        assert_eq!(
            serde_json::to_string(&UnifiedKey::Return).unwrap(),
            "\"Return\""
        );
        assert_eq!(
            serde_json::to_string(&UnifiedKey::Char('a')).unwrap(),
            "{\"Char\":\"a\"}"
        );

        for key in keys {
            let json = serde_json::to_string(&key).unwrap();
            let decoded: UnifiedKey = serde_json::from_str(&json).unwrap();
            assert_eq!(decoded, key);
        }
    }
}
