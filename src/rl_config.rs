//! Rocket League's scoreboard binding, read (read-only) from the game's own
//! TAInput.ini in Documents\My Games\Rocket League\TAGame\Config.
//!
//! Real format (checked on the owner's machine, Epic version):
//!   [ProjectX.ControlPreset_X]
//!   PCBindings=( Action="ToggleScoreboard",  Key="Tab" )
//!   GamepadBindings=( Action="ToggleScoreboard",    Key="XboxTypeS_LeftShoulder",  bRequired=true )
//! The file holds the default bindings of the control presets. Bindings you change
//! in the game appear to be stored in the encrypted SaveData files instead, which we
//! do not read; for those the manual setting is used.

use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::SystemTime;

use regex::Regex;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{FOLDERID_Documents, KF_FLAG_DEFAULT, SHGetKnownFolderPath};

use crate::log;
use crate::pad::PadButton;

/// The scoreboard binding found in the file, as our key / button names.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ScoreboardBinding {
    /// Keyboard/mouse key name as used in our settings (e.g. "Tab").
    pub key: Option<String>,
    pub button: Option<PadButton>,
    /// The raw names from the file (for the debug log and the menu).
    pub raw_key: Option<String>,
    pub raw_button: Option<String>,
}

/// The real Documents folder (it may be moved, e.g. to OneDrive).
fn documents_dir() -> Option<PathBuf> {
    // SAFETY: the returned string is freed with CoTaskMemFree as documented.
    unsafe {
        let p = SHGetKnownFolderPath(&FOLDERID_Documents, KF_FLAG_DEFAULT, None).ok()?;
        let path = p.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(p.0 as *const _));
        path
    }
}

pub fn ini_path() -> Option<PathBuf> {
    Some(documents_dir()?.join(r"My Games\Rocket League\TAGame\Config\TAInput.ini"))
}

/// Last change time of the file, to notice when the game rewrites it.
pub fn ini_modified() -> Option<SystemTime> {
    std::fs::metadata(ini_path()?).ok()?.modified().ok()
}

/// Read and parse the file. Errors are logged; the caller falls back to the manual setting.
pub fn read_scoreboard_binding() -> Option<ScoreboardBinding> {
    let path = ini_path()?;
    let text = match std::fs::read(&path) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(e) => {
            log::debug(&format!("cannot read {}: {e}", path.display()));
            return None;
        }
    };
    let b = parse_scoreboard_binding(&text);
    log::debug(&format!("scoreboard binding from {}: {b:?}", path.display()));
    (b.key.is_some() || b.button.is_some()).then_some(b)
}

/// Find the ToggleScoreboard bindings. The base preset section
/// [ProjectX.ControlPreset_X] wins; otherwise the first one found anywhere.
pub fn parse_scoreboard_binding(text: &str) -> ScoreboardBinding {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r#"^(PCBindings|GamepadBindings|SteamInputBindings)=\(\s*Action="ToggleScoreboard"\s*,\s*Key="([^"]+)""#)
            .unwrap()
    });
    let mut section = "";
    // (raw name, found in the preferred section?)
    let mut key: Option<(String, bool)> = None;
    let mut pad: Option<(String, bool)> = None;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            section = line;
            continue;
        }
        let Some(c) = re.captures(line) else { continue };
        let preferred = section == "[ProjectX.ControlPreset_X]";
        let slot = if &c[1] == "PCBindings" { &mut key } else { &mut pad };
        // Take the first match, but let the preferred section replace a non-preferred one.
        if slot.as_ref().is_none_or(|(_, was_preferred)| preferred && !was_preferred) {
            *slot = Some((c[2].to_string(), preferred));
        }
    }
    let raw_key = key.map(|(k, _)| k);
    let raw_button = pad.map(|(p, _)| p);
    ScoreboardBinding {
        key: raw_key.as_deref().and_then(ue_key_name),
        button: raw_button.as_deref().and_then(ue_pad_button),
        raw_key,
        raw_button,
    }
}

/// Unreal Engine 3 key name -> our key name (see keys.rs).
pub fn ue_key_name(ue: &str) -> Option<String> {
    let digits = ["Zero", "One", "Two", "Three", "Four", "Five", "Six", "Seven", "Eight", "Nine"];
    if let Some(i) = digits.iter().position(|d| d.eq_ignore_ascii_case(ue)) {
        return Some(i.to_string());
    }
    if let Some(rest) = ue.strip_prefix("NumPad")
        && let Some(i) = digits.iter().position(|d| d.eq_ignore_ascii_case(rest))
    {
        return Some(format!("NumPad{i}"));
    }
    let name = match ue.to_ascii_lowercase().as_str() {
        "spacebar" => "Space",
        "leftshift" | "rightshift" => "Shift",
        "leftcontrol" | "rightcontrol" => "Ctrl",
        "leftalt" | "rightalt" => "Alt",
        "tilde" => "Backquote",
        "middlemousebutton" => "MouseMiddle",
        "thumbmousebutton" => "Mouse4",
        "thumbmousebutton2" => "Mouse5",
        // Same name in both (Tab, CapsLock, letters, F-keys, Home, ...).
        _ => return crate::keys::vk_of(ue).and_then(crate::keys::name_of),
    };
    Some(name.to_string())
}

/// Unreal Engine 3 Xbox button name -> our controller button.
pub fn ue_pad_button(ue: &str) -> Option<PadButton> {
    let rest = ue.strip_prefix("XboxTypeS_")?;
    let b = match rest.to_ascii_lowercase().as_str() {
        "a" => PadButton::A,
        "b" => PadButton::B,
        "x" => PadButton::X,
        "y" => PadButton::Y,
        "leftshoulder" => PadButton::LB,
        "rightshoulder" => PadButton::RB,
        "lefttrigger" => PadButton::LT,
        "righttrigger" => PadButton::RT,
        "back" => PadButton::Back,
        "start" => PadButton::Start,
        "leftthumbstick" => PadButton::LS,
        "rightthumbstick" => PadButton::RS,
        "dpad_up" => PadButton::DPadUp,
        "dpad_down" => PadButton::DPadDown,
        "dpad_left" => PadButton::DPadLeft,
        "dpad_right" => PadButton::DPadRight,
        _ => return None,
    };
    Some(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Lines as they are in the real file (tabs included).
    const SAMPLE: &str = "[Engine.PlayerInput]\n\
        [ProjectX.ControlPreset_X]\n\
        PCBindings=( Action=\"ToggleScoreView\",\t\tKey=\"MiddleMouseButton\" )\n\
        PCBindings=( Action=\"ToggleScoreboard\",\tKey=\"Tab\" )\n\
        GamepadBindings=( Action=\"ToggleScoreboard\",\t\tKey=\"XboxTypeS_LeftShoulder\",\tbRequired=true )\n\
        [Standard ControlPreset_X]\n\
        PCBindings=( Action=\"ToggleScoreboard\",\tKey=\"Q\" )\n";

    #[test]
    fn parses_the_real_format() {
        let b = parse_scoreboard_binding(SAMPLE);
        assert_eq!(b.key.as_deref(), Some("Tab"));
        assert_eq!(b.button, Some(PadButton::LB));
        assert_eq!(b.raw_button.as_deref(), Some("XboxTypeS_LeftShoulder"));
    }

    #[test]
    fn preferred_section_wins() {
        let text = "[Standard ControlPreset_X]\nPCBindings=( Action=\"ToggleScoreboard\", Key=\"Q\" )\n\
                    [ProjectX.ControlPreset_X]\nPCBindings=( Action=\"ToggleScoreboard\", Key=\"Tab\" )\n";
        assert_eq!(parse_scoreboard_binding(text).key.as_deref(), Some("Tab"));
        assert_eq!(parse_scoreboard_binding("nothing here"), ScoreboardBinding::default());
    }

    #[test]
    fn name_mapping() {
        assert_eq!(ue_key_name("Tab").as_deref(), Some("Tab"));
        assert_eq!(ue_key_name("SpaceBar").as_deref(), Some("Space"));
        assert_eq!(ue_key_name("One").as_deref(), Some("1"));
        assert_eq!(ue_key_name("q").as_deref(), Some("Q"));
        assert_eq!(ue_key_name("ThumbMouseButton").as_deref(), Some("Mouse4"));
        assert_eq!(ue_pad_button("XboxTypeS_RightTrigger"), Some(PadButton::RT));
        assert_eq!(ue_pad_button("XboxTypeS_DPad_Up"), Some(PadButton::DPadUp));
        assert_eq!(ue_pad_button("Gamepad_Whatever"), None);
    }
}

#[cfg(test)]
mod live_tests {
    /// Reads the real file on this machine: `cargo test real_ini -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_ini() {
        println!("path: {:?}", super::ini_path());
        println!("binding: {:?}", super::read_scoreboard_binding());
    }
}
