//! Key names <-> Windows virtual-key codes, for the hotkeys and the scoreboard key.
//!
//! Two kinds of keys:
//! - Hotkeys (hide / move / quit) are registered with RegisterHotKey, which takes the
//!   key away from every other program, including the game. So only keys a game
//!   rarely needs are allowed: F1-F24, the navigation block and the number pad.
//! - The scoreboard key is only *watched* (GetAsyncKeyState), never taken away, so
//!   ordinary game keys like Tab are fine there.

/// Keys allowed as hotkeys: (name, virtual-key code).
const HOTKEY_KEYS: &[(&str, u32)] = &[
    ("Insert", 0x2D),
    ("Delete", 0x2E),
    ("Home", 0x24),
    ("End", 0x23),
    ("PageUp", 0x21),
    ("PageDown", 0x22),
    ("Pause", 0x13),
    ("ScrollLock", 0x91),
    ("Multiply", 0x6A),
    ("Add", 0x6B),
    ("Subtract", 0x6D),
    ("Divide", 0x6F),
];

/// Extra keys allowed only for the (watched) scoreboard key.
const WATCH_ONLY_KEYS: &[(&str, u32)] = &[
    ("Tab", 0x09),
    ("CapsLock", 0x14),
    ("Space", 0x20),
    ("Shift", 0x10),
    ("Ctrl", 0x11),
    ("Alt", 0x12),
    ("Backquote", 0xC0),
    ("MouseMiddle", 0x04),
    ("Mouse4", 0x05),
    ("Mouse5", 0x06),
];

/// Virtual-key code for a name, if it is allowed as a hotkey.
pub fn hotkey_vk(name: &str) -> Option<u32> {
    let vk = vk_of(name)?;
    is_hotkey_allowed(vk).then_some(vk)
}

/// Virtual-key code for any known key name (scoreboard key).
pub fn vk_of(name: &str) -> Option<u32> {
    let n = name.trim().to_ascii_lowercase();
    if let Some(num) = n.strip_prefix('f').and_then(|d| d.parse::<u32>().ok()) {
        // VK_F1 = 0x70 ... VK_F24 = 0x87
        return (1..=24).contains(&num).then(|| 0x70 + num - 1);
    }
    if let Some(num) = n.strip_prefix("numpad").and_then(|d| d.parse::<u32>().ok()) {
        // VK_NUMPAD0 = 0x60 ... VK_NUMPAD9 = 0x69
        return (num <= 9).then(|| 0x60 + num);
    }
    // Single letter or digit: VK code equals the upper-case ASCII code.
    if n.len() == 1 {
        let c = n.as_bytes()[0].to_ascii_uppercase();
        if c.is_ascii_uppercase() || c.is_ascii_digit() {
            return Some(u32::from(c));
        }
    }
    HOTKEY_KEYS
        .iter()
        .chain(WATCH_ONLY_KEYS)
        .find(|(k, _)| k.eq_ignore_ascii_case(&n))
        .map(|(_, vk)| *vk)
}

/// Display/config name for a virtual-key code, if it is a key we support.
pub fn name_of(vk: u32) -> Option<String> {
    match vk {
        0x70..=0x87 => Some(format!("F{}", vk - 0x70 + 1)),
        0x60..=0x69 => Some(format!("NumPad{}", vk - 0x60)),
        0x41..=0x5A | 0x30..=0x39 => Some(char::from(vk as u8).to_string()),
        _ => HOTKEY_KEYS
            .iter()
            .chain(WATCH_ONLY_KEYS)
            .find(|(_, v)| *v == vk)
            .map(|(k, _)| k.to_string()),
    }
}

pub fn is_hotkey_allowed(vk: u32) -> bool {
    matches!(vk, 0x70..=0x87 | 0x60..=0x69) || HOTKEY_KEYS.iter().any(|(_, v)| *v == vk)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkeys() {
        assert_eq!(hotkey_vk("F7"), Some(0x76));
        assert_eq!(hotkey_vk("f10"), Some(0x79));
        assert_eq!(hotkey_vk("F24"), Some(0x87));
        assert_eq!(hotkey_vk("NumPad7"), Some(0x67));
        assert_eq!(hotkey_vk("Home"), Some(0x24));
        assert_eq!(hotkey_vk("F25"), None);
        assert_eq!(hotkey_vk("F0"), None);
        // game keys are not allowed as hotkeys
        assert_eq!(hotkey_vk("A"), None);
        assert_eq!(hotkey_vk("Tab"), None);
    }

    #[test]
    fn watched_keys_and_names() {
        assert_eq!(vk_of("Tab"), Some(0x09));
        assert_eq!(vk_of("a"), Some(0x41));
        assert_eq!(vk_of("Mouse4"), Some(0x05));
        assert_eq!(vk_of("nonsense"), None);
        for vk in [0x09, 0x41, 0x35, 0x76, 0x67, 0x24, 0x05] {
            assert_eq!(vk_of(&name_of(vk).unwrap()), Some(vk), "round trip {vk:#x}");
        }
        assert_eq!(name_of(0xFF), None);
    }
}
