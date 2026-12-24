//! Settings.
//!
//! - `Settings` is saved in %APPDATA%\RocketHUD\config.toml (created with defaults on
//!   the first run). The settings window edits it live.
//! - `Cli` holds the command-line flags. A flag overrides the file for this run only;
//!   the file itself is not changed by flags.

use std::path::{Path, PathBuf};

use clap::{Parser, ValueEnum};
use serde::{Deserialize, Serialize};

use crate::keys;
use crate::select::Rules;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum OverlayMode {
    /// Always visible (while Rocket League is in front, if "only inside Rocket League" is on).
    Always,
    /// Only while the scoreboard key is held down in Rocket League.
    Scoreboard,
}

/// Where the scoreboard binding comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum ScoreboardSource {
    /// Read from Rocket League's TAInput.ini (falls back to the manual keys if not found).
    Auto,
    /// Use scoreboard_key / scoreboard_button from these settings.
    Manual,
}

/// Which controller the controller overlay draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Controller {
    /// No controller overlay.
    Off,
    Xbox,
    /// DualShock 4
    Ps4,
    /// DualSense
    Ps5,
}

/// Colour of the drawn controller's body.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BodyColor {
    /// The usual one: black Xbox and PS4, white PS5.
    Default,
    White,
    Black,
    Red,
    Orange,
    Yellow,
    Green,
    Blue,
    Purple,
    Pink,
    /// `controller_custom_color`
    Custom,
}

/// Everything that is saved in config.toml. `#[serde(default)]` fills missing keys
/// with the defaults, so old or hand-edited files keep working.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    // --- measurement ---
    pub ping_interval_ms: u64,
    pub capture_sec: u64,
    pub safety_check_sec: u64,
    pub recheck_capture_sec: u64,
    pub min_packets: u32,
    pub min_rate: f64,
    pub min_share: f64,
    pub min_rate_ratio: f64,
    pub switch_ratio: f64,
    pub warn_ms: u32,
    pub bad_ms: u32,
    pub bad_loss_pct: f64,
    pub loss_window: u64,
    // --- your location ---
    pub my_lat: Option<f64>,
    pub my_lon: Option<f64>,
    pub my_label: Option<String>,
    pub use_windows_location: bool,
    // --- overlay ---
    /// false = terminal panel instead of the overlay.
    pub overlay: bool,
    pub overlay_x: i32,
    pub overlay_y: i32,
    pub overlay_font_size: u32,
    pub overlay_opacity: f64,
    pub overlay_backdrop: bool,
    pub overlay_mode: OverlayMode,
    pub only_in_rocket_league: bool,
    pub scoreboard_source: ScoreboardSource,
    /// Manual keyboard/mouse scoreboard key (also the fallback for Auto).
    pub scoreboard_key: String,
    /// Manual controller scoreboard button, e.g. "LB" (also the fallback for Auto).
    pub scoreboard_button: String,
    pub scoreboard_hide_delay_ms: u64,
    pub show_server_line: bool,
    pub show_location_line: bool,
    pub show_ping_line: bool,
    pub show_warning_line: bool,
    pub key_menu: String,
    pub key_hide: String,
    pub key_move: String,
    pub key_quit: String,
    // --- controller overlay ---
    pub controller: Controller,
    pub controller_color: BodyColor,
    /// Red, green, blue (0-255), used with the colour "custom".
    pub controller_custom_color: [u8; 3],
    /// None = bottom-left corner of the game.
    pub controller_x: Option<i32>,
    pub controller_y: Option<i32>,
    /// Size in percent.
    pub controller_size: u32,
    pub controller_opacity: f64,
}

pub const DEFAULT_OVERLAY_POS: (i32, i32) = (20, 20);

impl Default for Settings {
    fn default() -> Self {
        Self {
            ping_interval_ms: 1000,
            capture_sec: 6,
            safety_check_sec: 60,
            recheck_capture_sec: 2,
            min_packets: 15,
            min_rate: 20.0,
            min_share: 0.6,
            min_rate_ratio: 0.25,
            switch_ratio: 2.0,
            warn_ms: 50,
            bad_ms: 100,
            bad_loss_pct: 5.0,
            loss_window: 30,
            my_lat: None,
            my_lon: None,
            my_label: None,
            use_windows_location: true,
            overlay: true,
            overlay_x: DEFAULT_OVERLAY_POS.0,
            overlay_y: DEFAULT_OVERLAY_POS.1,
            overlay_font_size: 13,
            overlay_opacity: 0.95,
            overlay_backdrop: false,
            overlay_mode: OverlayMode::Always,
            only_in_rocket_league: true,
            scoreboard_source: ScoreboardSource::Auto,
            scoreboard_key: "Tab".into(),
            scoreboard_button: "LB".into(),
            scoreboard_hide_delay_ms: 0,
            show_server_line: true,
            show_location_line: true,
            show_ping_line: true,
            show_warning_line: true,
            key_menu: "F6".into(),
            key_hide: "F7".into(),
            key_move: "F9".into(),
            key_quit: "F10".into(),
            controller: Controller::Off,
            controller_color: BodyColor::Default,
            controller_custom_color: [0, 170, 200],
            controller_x: None,
            controller_y: None,
            controller_size: 100,
            controller_opacity: 0.9,
        }
    }
}

/// The four keys the user can rebind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeySlot {
    Menu,
    Hide,
    Move,
    Quit,
    Scoreboard,
}

impl KeySlot {
    pub const ALL: [KeySlot; 5] = [KeySlot::Menu, KeySlot::Hide, KeySlot::Move, KeySlot::Quit, KeySlot::Scoreboard];
    /// The slots registered as hotkeys (the scoreboard key is only watched).
    pub const HOTKEYS: [KeySlot; 4] = [KeySlot::Menu, KeySlot::Hide, KeySlot::Move, KeySlot::Quit];

    pub fn label(self) -> &'static str {
        match self {
            KeySlot::Menu => "settings menu",
            KeySlot::Hide => "hide/show",
            KeySlot::Move => "move",
            KeySlot::Quit => "quit",
            KeySlot::Scoreboard => "scoreboard",
        }
    }
}

impl Settings {
    pub fn rules(&self) -> Rules {
        Rules {
            min_packets: self.min_packets,
            min_rate: self.min_rate,
            min_share: self.min_share,
            min_rate_ratio: self.min_rate_ratio,
            switch_ratio: self.switch_ratio,
        }
    }

    /// The chosen body colour of the controller; None = its usual one.
    pub fn controller_rgb(&self) -> Option<[u8; 3]> {
        Some(match self.controller_color {
            BodyColor::Default => return None,
            BodyColor::White => [236, 238, 241],
            BodyColor::Black => [36, 38, 42],
            BodyColor::Red => [196, 36, 48],
            BodyColor::Orange => [232, 112, 32],
            BodyColor::Yellow => [236, 190, 44],
            BodyColor::Green => [42, 150, 84],
            BodyColor::Blue => [36, 98, 206],
            BodyColor::Purple => [118, 66, 190],
            BodyColor::Pink => [232, 118, 170],
            BodyColor::Custom => self.controller_custom_color,
        })
    }

    pub fn key(&self, slot: KeySlot) -> &str {
        match slot {
            KeySlot::Menu => &self.key_menu,
            KeySlot::Hide => &self.key_hide,
            KeySlot::Move => &self.key_move,
            KeySlot::Quit => &self.key_quit,
            KeySlot::Scoreboard => &self.scoreboard_key,
        }
    }

    /// Menu / hide / move / quit back to F6 / F7 / F9 / F10. If the manual
    /// scoreboard key collides with one of them, it goes back to Tab as well.
    pub fn reset_hotkeys(&mut self) {
        let d = Settings::default();
        for slot in KeySlot::HOTKEYS {
            self.set_key(slot, d.key(slot).to_string());
        }
        let sb = crate::keys::vk_of(&self.scoreboard_key);
        if KeySlot::HOTKEYS.iter().any(|&s| crate::keys::vk_of(self.key(s)) == sb) {
            self.scoreboard_key = d.scoreboard_key;
        }
    }

    pub fn set_key(&mut self, slot: KeySlot, name: String) {
        match slot {
            KeySlot::Menu => self.key_menu = name,
            KeySlot::Hide => self.key_hide = name,
            KeySlot::Move => self.key_move = name,
            KeySlot::Quit => self.key_quit = name,
            KeySlot::Scoreboard => self.scoreboard_key = name,
        }
    }

    /// Can `vk` be used for `slot`? Returns the key's name, or a message for the user.
    /// (Whether another program already registered it is checked separately, by trying.)
    pub fn check_binding(&self, slot: KeySlot, vk: u32) -> Result<String, String> {
        let name = keys::name_of(vk).ok_or("This key is not supported.")?;
        if slot != KeySlot::Scoreboard && !keys::is_hotkey_allowed(vk) {
            return Err(format!(
                "{name} cannot be a hotkey: a hotkey is taken away from the game and every other app. \
                 Use F1-F24, Insert, Delete, Home, End, PageUp, PageDown, Pause, ScrollLock or the number pad."
            ));
        }
        for other in KeySlot::ALL {
            if other != slot && keys::vk_of(self.key(other)) == Some(vk) {
                return Err(format!("{name} is already used as the {} key.", other.label()));
            }
        }
        Ok(name)
    }

    /// Bring hand-edited values into sane ranges. Returns notes for the user.
    pub fn sanitize(&mut self) -> Vec<String> {
        let mut notes = Vec::new();
        let d = Settings::default();
        self.ping_interval_ms = self.ping_interval_ms.max(200);
        self.capture_sec = self.capture_sec.clamp(1, 60);
        self.safety_check_sec = self.safety_check_sec.clamp(10, 600);
        self.recheck_capture_sec = self.recheck_capture_sec.clamp(1, 30);
        self.loss_window = self.loss_window.clamp(1, 1000);
        self.overlay_font_size = self.overlay_font_size.clamp(6, 48);
        self.overlay_opacity = self.overlay_opacity.clamp(0.1, 1.0);
        self.scoreboard_hide_delay_ms = self.scoreboard_hide_delay_ms.min(5000);
        self.controller_size = self.controller_size.clamp(50, 250);
        self.controller_opacity = self.controller_opacity.clamp(0.1, 1.0);
        if crate::pad::PadButton::from_name(&self.scoreboard_button).is_none() {
            notes.push(format!("unknown controller button '{}'; using LB", self.scoreboard_button));
            self.scoreboard_button = d.scoreboard_button.clone();
        }
        if self.warn_ms >= self.bad_ms {
            notes.push(format!("warn_ms must be below bad_ms; using {} and {}", d.warn_ms, d.bad_ms));
            self.warn_ms = d.warn_ms;
            self.bad_ms = d.bad_ms;
        }
        // Keys: each must be valid for its slot, and all four must differ.
        let valid = KeySlot::ALL.iter().all(|&slot| {
            let vk = if slot == KeySlot::Scoreboard { keys::vk_of(self.key(slot)) } else { keys::hotkey_vk(self.key(slot)) };
            vk.is_some()
        });
        let mut vks: Vec<_> = KeySlot::ALL.iter().filter_map(|&s| keys::vk_of(self.key(s))).collect();
        vks.sort_unstable();
        vks.dedup();
        if !valid || vks.len() != KeySlot::ALL.len() {
            notes.push("invalid or duplicate keys in config.toml; using the default keys (F6, F7, F9, F10, Tab)".into());
            for slot in KeySlot::ALL {
                self.set_key(slot, d.key(slot).to_string());
            }
        }
        notes
    }
}

/// Up to version 0.1.0 the program was called RocketPing: take over its folders, once.
/// Returns notes for the user.
pub fn move_old_folders() -> Vec<String> {
    let folders = ["APPDATA", "LOCALAPPDATA"].into_iter().filter_map(std::env::var_os);
    folders.filter_map(|f| move_old_folder(Path::new(&f)).err()).collect()
}

fn move_old_folder(base: &Path) -> Result<(), String> {
    let (old, new) = (base.join("RocketPing"), base.join("RocketHUD"));
    if !old.is_dir() || new.exists() {
        return Ok(());
    }
    std::fs::rename(&old, &new).map_err(|e| format!("cannot rename {} to RocketHUD: {e}", old.display()))
}

/// %LOCALAPPDATA%\RocketHUD: caches (place names).
pub fn app_data_dir() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("RocketHUD"))
}

/// %APPDATA%\RocketHUD\config.toml
pub fn config_path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("RocketHUD").join("config.toml"))
}

const FILE_HEADER: &str = "# RocketHUD settings. Change them in the tray menu > Settings, or edit this file\n\
# while RocketHUD is closed. Delete the file to get the defaults back.\n\n";

/// Load the settings file; create it with defaults on the first run.
/// Returns the settings and notes for the user (problems found in the file).
pub fn load() -> (Settings, Vec<String>) {
    let mut notes = Vec::new();
    let Some(path) = config_path() else {
        notes.push("APPDATA is not set; settings will not be saved".into());
        return (Settings::default(), notes);
    };
    let mut settings = match std::fs::read_to_string(&path) {
        Ok(text) => match toml::from_str::<Settings>(&text) {
            Ok(s) => s,
            Err(e) => {
                // Do not overwrite a broken file: the user may want to fix it.
                notes.push(format!("{} has an error, using the defaults for now: {e}", path.display()));
                return (Settings::default(), notes);
            }
        },
        Err(_) => {
            let s = Settings::default();
            if let Err(e) = save(&s) {
                notes.push(e);
            }
            s
        }
    };
    notes.extend(settings.sanitize());
    (settings, notes)
}

pub fn save(s: &Settings) -> Result<(), String> {
    let path = config_path().ok_or("APPDATA is not set")?;
    let text = toml::to_string_pretty(s).map_err(|e| e.to_string())?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }
    std::fs::write(&path, format!("{FILE_HEADER}{text}")).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

/// Command-line flags. Every setting is optional here: only flags that are given
/// override the file.
#[derive(Parser, Debug, Clone)]
#[command(
    version,
    about = "Rocket League server locator and live ping. Passive observation only: reads your own network traffic, never touches the game.\nSettings are saved in %APPDATA%\\RocketHUD\\config.toml; flags override them for one run."
)]
pub struct Cli {
    /// Write a detailed log (rockethud-debug.log next to the exe) to send when something breaks.
    #[arg(long)]
    pub debug: bool,

    /// Print the evidence that the measurement is right (capture, location cross-check, ping vs physics) and exit.
    #[arg(long)]
    pub verify: bool,

    /// Show the terminal panel instead of the on-screen overlay.
    #[arg(long)]
    pub tui: bool,

    /// Time between pings in milliseconds (minimum 200).
    #[arg(long, value_parser = clap::value_parser!(u64).range(200..))]
    pub ping_interval_ms: Option<u64>,

    /// How long --verify listens to the game traffic (seconds).
    #[arg(long, value_parser = clap::value_parser!(u64).range(1..=60))]
    pub capture_sec: Option<u64>,

    /// Matches are noticed when the game opens or closes a connection. This is how often to
    /// check anyway (seconds).
    #[arg(long, value_parser = clap::value_parser!(u64).range(10..=600))]
    pub safety_check_sec: Option<u64>,

    /// Length of each traffic capture (seconds). Pinging continues meanwhile.
    #[arg(long, value_parser = clap::value_parser!(u64).range(1..=30))]
    pub recheck_capture_sec: Option<u64>,

    /// Minimum packets in a capture for a remote address to count as the match server.
    #[arg(long)]
    pub min_packets: Option<u32>,

    /// Minimum packets per second for the match server (pktmon counts each packet twice).
    #[arg(long)]
    pub min_rate: Option<f64>,

    /// Minimum share (0..1) of the game's UDP traffic that must go to the match server.
    #[arg(long)]
    pub min_share: Option<f64>,

    /// Once a match was seen: a candidate needs at least this fraction of the learned match traffic rate.
    #[arg(long)]
    pub min_rate_ratio: Option<f64>,

    /// Switch to another server only if it has more than this many times the packets of the current one.
    #[arg(long)]
    pub switch_ratio: Option<f64>,

    /// Ping at or above this (ms) is yellow.
    #[arg(long)]
    pub warn_ms: Option<u32>,

    /// Ping at or above this (ms) is red.
    #[arg(long)]
    pub bad_ms: Option<u32>,

    /// Recent packet loss at or above this percent is red (any loss is yellow).
    #[arg(long)]
    pub bad_loss_pct: Option<f64>,

    /// How many of the latest pings count as "recent" for the loss percent.
    #[arg(long, value_parser = clap::value_parser!(u64).range(1..=1000))]
    pub loss_window: Option<u64>,

    /// Your latitude (manual override for the distance row). Use together with --my-lon.
    #[arg(long, requires = "my_lon", allow_hyphen_values = true)]
    pub my_lat: Option<f64>,

    /// Your longitude (manual override for the distance row). Use together with --my-lat.
    #[arg(long, requires = "my_lat", allow_hyphen_values = true)]
    pub my_lon: Option<f64>,

    /// Optional name for your manual location, shown in the distance row (no place-name lookup then).
    #[arg(long)]
    pub my_label: Option<String>,

    /// Do not ask the Windows location service for your position.
    #[arg(long)]
    pub no_windows_location: bool,

    /// Overlay position: pixels from the left of the main screen.
    #[arg(long, allow_hyphen_values = true)]
    pub overlay_x: Option<i32>,

    /// Overlay position: pixels from the top of the main screen.
    #[arg(long, allow_hyphen_values = true)]
    pub overlay_y: Option<i32>,

    /// Overlay text size in points.
    #[arg(long, value_parser = clap::value_parser!(u32).range(6..=48))]
    pub overlay_font_size: Option<u32>,

    /// Overlay opacity, 0.1 to 1.0 (1.0 = solid text).
    #[arg(long)]
    pub overlay_opacity: Option<f64>,

    /// Dark semi-transparent box behind the overlay text (easier to read).
    #[arg(long)]
    pub overlay_backdrop: bool,

    /// When the overlay is visible: always, or only while the scoreboard key is held.
    #[arg(long, value_enum)]
    pub overlay_mode: Option<OverlayMode>,

    /// Show the overlay and accept its hotkeys only while Rocket League is the active window.
    #[arg(long)]
    pub only_in_rocket_league: Option<bool>,

    /// Scoreboard binding: auto (read from Rocket League's TAInput.ini) or manual.
    #[arg(long, value_enum)]
    pub scoreboard_source: Option<ScoreboardSource>,

    /// Manual scoreboard key (keyboard/mouse), e.g. Tab.
    #[arg(long)]
    pub scoreboard_key: Option<String>,

    /// Manual scoreboard controller button: A B X Y LB RB LT RT Back Start LS RS DPadUp DPadDown DPadLeft DPadRight.
    #[arg(long)]
    pub scoreboard_button: Option<String>,

    /// Keep the overlay this long (ms) after the scoreboard key is released.
    #[arg(long, value_parser = clap::value_parser!(u64).range(0..=5000))]
    pub scoreboard_hide_delay_ms: Option<u64>,

    /// Also show a controller with the buttons you press.
    #[arg(long, value_enum)]
    pub controller: Option<Controller>,

    /// Hotkey: open / close the in-game settings menu.
    #[arg(long)]
    pub key_menu: Option<String>,

    /// Hotkey: hide / show the overlay (F1-F24, Insert, Home, End, PageUp, PageDown, NumPad0-9, ...).
    #[arg(long)]
    pub key_hide: Option<String>,

    /// Hotkey: move mode (drag the overlay, press again to lock and save the position).
    #[arg(long)]
    pub key_move: Option<String>,

    /// Hotkey: quit.
    #[arg(long)]
    pub key_quit: Option<String>,
}

/// Copy a flag into the settings only if it was given.
fn set<T: Clone>(target: &mut T, flag: &Option<T>) {
    if let Some(v) = flag {
        *target = v.clone();
    }
}

impl Cli {
    /// The settings for this run: the file's values with the given flags on top.
    pub fn apply(&self, s: &mut Settings) {
        set(&mut s.ping_interval_ms, &self.ping_interval_ms);
        set(&mut s.capture_sec, &self.capture_sec);
        set(&mut s.safety_check_sec, &self.safety_check_sec);
        set(&mut s.recheck_capture_sec, &self.recheck_capture_sec);
        set(&mut s.min_packets, &self.min_packets);
        set(&mut s.min_rate, &self.min_rate);
        set(&mut s.min_share, &self.min_share);
        set(&mut s.min_rate_ratio, &self.min_rate_ratio);
        set(&mut s.switch_ratio, &self.switch_ratio);
        set(&mut s.warn_ms, &self.warn_ms);
        set(&mut s.bad_ms, &self.bad_ms);
        set(&mut s.bad_loss_pct, &self.bad_loss_pct);
        set(&mut s.loss_window, &self.loss_window);
        if self.my_lat.is_some() {
            s.my_lat = self.my_lat;
            s.my_lon = self.my_lon;
        }
        if self.my_label.is_some() {
            s.my_label = self.my_label.clone();
        }
        if self.no_windows_location {
            s.use_windows_location = false;
        }
        if self.tui {
            s.overlay = false;
        }
        set(&mut s.overlay_x, &self.overlay_x);
        set(&mut s.overlay_y, &self.overlay_y);
        set(&mut s.overlay_font_size, &self.overlay_font_size);
        set(&mut s.overlay_opacity, &self.overlay_opacity);
        if self.overlay_backdrop {
            s.overlay_backdrop = true;
        }
        set(&mut s.overlay_mode, &self.overlay_mode);
        set(&mut s.only_in_rocket_league, &self.only_in_rocket_league);
        set(&mut s.scoreboard_source, &self.scoreboard_source);
        set(&mut s.scoreboard_key, &self.scoreboard_key);
        set(&mut s.scoreboard_button, &self.scoreboard_button);
        set(&mut s.scoreboard_hide_delay_ms, &self.scoreboard_hide_delay_ms);
        set(&mut s.controller, &self.controller);
        set(&mut s.key_menu, &self.key_menu);
        set(&mut s.key_hide, &self.key_hide);
        set(&mut s.key_move, &self.key_move);
        set(&mut s.key_quit, &self.key_quit);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toml_round_trip_and_missing_keys() {
        let s = Settings::default();
        let text = toml::to_string_pretty(&s).unwrap();
        assert_eq!(toml::from_str::<Settings>(&text).unwrap(), s);
        // a file with only one key still loads, the rest are defaults
        let partial: Settings = toml::from_str("warn_ms = 40\noverlay_mode = \"scoreboard\"").unwrap();
        assert_eq!(partial.warn_ms, 40);
        assert_eq!(partial.overlay_mode, OverlayMode::Scoreboard);
        assert_eq!(partial.bad_ms, 100);
        assert_eq!(partial.controller, Controller::Off); // files from version 0.1
    }

    #[test]
    fn controller_settings_in_the_file() {
        let text = "controller = \"ps5\"\ncontroller_color = \"custom\"\ncontroller_custom_color = [1, 2, 255]\ncontroller_x = -900\ncontroller_y = 40\n";
        let s: Settings = toml::from_str(text).unwrap();
        assert_eq!((s.controller, s.controller_x), (Controller::Ps5, Some(-900)));
        assert_eq!(s.controller_rgb(), Some([1, 2, 255]));
        assert_eq!(toml::from_str::<Settings>(&toml::to_string_pretty(&s).unwrap()).unwrap(), s);
    }

    #[test]
    fn flags_override_only_when_given() {
        let cli = Cli::parse_from(["RocketHUD", "--warn-ms", "40", "--overlay-mode", "scoreboard", "--tui"]);
        let mut s = Settings { bad_ms: 120, ..Settings::default() };
        cli.apply(&mut s);
        assert_eq!(s.warn_ms, 40);
        assert_eq!(s.bad_ms, 120); // not given -> file value kept
        assert_eq!(s.overlay_mode, OverlayMode::Scoreboard);
        assert!(!s.overlay);
    }

    #[test]
    fn old_folder_is_taken_over_once() {
        let base = std::env::temp_dir().join(format!("rockethud-move-{}", std::process::id()));
        let (old, new) = (base.join("RocketPing"), base.join("RocketHUD").join("config.toml"));
        let write_old = |text| {
            std::fs::create_dir_all(&old).unwrap();
            std::fs::write(old.join("config.toml"), text).unwrap();
        };
        write_old("first");
        move_old_folder(&base).unwrap();
        assert!(!old.exists());
        write_old("second");
        move_old_folder(&base).unwrap(); // the new settings win
        assert_eq!(std::fs::read_to_string(&new).unwrap(), "first");
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn binding_checks() {
        let s = Settings::default();
        assert_eq!(s.check_binding(KeySlot::Hide, 0x74), Ok("F5".into()));
        assert!(s.check_binding(KeySlot::Hide, 0x75).unwrap_err().contains("settings menu"));
        // conflicts with another slot
        assert!(s.check_binding(KeySlot::Hide, 0x78).unwrap_err().contains("move"));
        assert!(s.check_binding(KeySlot::Scoreboard, 0x76).unwrap_err().contains("hide/show"));
        // game keys cannot be hotkeys, but can be the scoreboard key
        assert!(s.check_binding(KeySlot::Quit, 0x09).is_err());
        assert_eq!(s.check_binding(KeySlot::Scoreboard, 0x51), Ok("Q".into()));
        // rebinding a slot to its own key is fine
        assert_eq!(s.check_binding(KeySlot::Hide, 0x76), Ok("F7".into()));
    }

    #[test]
    fn reset_hotkeys_restores_defaults() {
        let mut s = Settings {
            key_menu: "F1".into(),
            key_quit: "F2".into(),
            scoreboard_key: "F7".into(),
            ..Settings::default()
        };
        s.reset_hotkeys();
        assert_eq!((s.key_menu.as_str(), s.key_quit.as_str()), ("F6", "F10"));
        assert_eq!(s.scoreboard_key, "Tab"); // collided with F7
    }

    #[test]
    fn sanitize_fixes_bad_values() {
        let mut s = Settings { overlay_opacity: 5.0, key_hide: "F9".into(), warn_ms: 200, ..Settings::default() };
        let notes = s.sanitize();
        assert_eq!(s.overlay_opacity, 1.0);
        assert_eq!(s.key_hide, "F7"); // duplicate of key_move -> defaults
        assert_eq!((s.warn_ms, s.bad_ms), (50, 100));
        assert_eq!(notes.len(), 2);
    }
}
