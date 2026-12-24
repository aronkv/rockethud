//! The in-game settings menu: which rows it has, what they show, and what a key
//! press or click does to the settings. Pure (no Windows calls), unit tested.
//!
//! The menu is drawn as text lines in a monospace font, so columns line up:
//!   Show overlay            <  Always  >
//!   Open this menu          [ F6 ]

use crate::app::Tone;
use super::skins::button_name;
use crate::binds;
use crate::config::{BodyColor, Controller, KeySlot, OverlayMode, ScoreboardSource, Settings};
use crate::pad::PadButton;

/// Width of the label column, in characters.
pub const LABEL_WIDTH: usize = 24;

/// The menu has two pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Main,
    /// What each controller button does (texts of the controller overlay).
    Binds,
}

/// A setting changed with Left/Right (or a click / the mouse wheel).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Visibility,
    ScoreboardSource,
    HideDelay,
    OnlyInGame,
    FontSize,
    Opacity,
    Backdrop,
    LineServer,
    LineLocation,
    LinePing,
    LineWarning,
    WarnMs,
    BadMs,
    Controller,
    ControllerColor,
    /// Custom colour: 0 = red, 1 = green, 2 = blue.
    ControllerRgb(usize),
    ControllerSize,
    ControllerOpacity,
    ControllerShowBinds,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    ResetHotkeys,
    ResetPosition,
    Close,
    OpenBinds,
    ResetBinds,
    Back,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Title(&'static str),
    Section(&'static str),
    /// Grey explanation line.
    Note(String),
    Field(Field),
    /// A keyboard key: press Enter / click, then the new key.
    Key(KeySlot),
    /// The manual scoreboard controller button.
    PadButton,
    /// What this controller button does; changed like a field.
    Bind(PadButton),
    Action(Action),
}

impl Item {
    pub fn selectable(&self) -> bool {
        matches!(self, Item::Field(_) | Item::Key(_) | Item::PadButton | Item::Bind(_) | Item::Action(_))
    }
}

/// Things the menu shows but does not own.
#[derive(Debug, Clone, Default)]
pub struct Context {
    /// "Tab / LB" when Rocket League's own binding was found (Auto mode).
    pub auto_binding: Option<String>,
    /// The row waiting for a key / button press, if any.
    pub capturing: Option<Item>,
}

/// The rows, depending on the current settings (scoreboard rows only when relevant).
pub fn items(s: &Settings, page: Page) -> Vec<Item> {
    match page {
        Page::Main => main_items(s),
        Page::Binds => binds_items(),
    }
}

/// The controller buttons in the order of the menu.
const BIND_ROWS: [PadButton; 16] = [
    PadButton::RT,
    PadButton::LT,
    PadButton::A,
    PadButton::B,
    PadButton::X,
    PadButton::Y,
    PadButton::RB,
    PadButton::LB,
    PadButton::RS,
    PadButton::LS,
    PadButton::Back,
    PadButton::Start,
    PadButton::DPadUp,
    PadButton::DPadDown,
    PadButton::DPadLeft,
    PadButton::DPadRight,
];

fn binds_items() -> Vec<Item> {
    let mut v = vec![
        Item::Title("ROCKETPING  -  CONTROLLER BINDS"),
        Item::Note("The text shown while you hold a button. Set it to what you use in the game.".into()),
        Item::Note("(The game keeps your own bindings encrypted, so they cannot be read from there.)".into()),
    ];
    v.extend(BIND_ROWS.map(Item::Bind));
    v.push(Item::Action(Action::ResetBinds));
    v.push(Item::Action(Action::Back));
    v.push(Item::Note("Up/Down: choose   Left/Right: change   Esc: back".into()));
    v
}

fn main_items(s: &Settings) -> Vec<Item> {
    let mut v = vec![Item::Title("ROCKETPING  -  SETTINGS"), Item::Field(Field::Visibility)];
    v.push(Item::Note(match s.overlay_mode {
        OverlayMode::Always if s.only_in_rocket_league => "Always visible while Rocket League is in front.".into(),
        OverlayMode::Always => "Always visible.".into(),
        OverlayMode::Scoreboard => "Visible while you hold the scoreboard key or button.".into(),
    }));
    if s.overlay_mode == OverlayMode::Scoreboard {
        v.push(Item::Field(Field::ScoreboardSource));
        if s.scoreboard_source == ScoreboardSource::Auto {
            v.push(Item::Note("Read from Rocket League's own default bindings. Changed it in the game? Use Manual.".into()));
        } else {
            v.push(Item::Key(KeySlot::Scoreboard));
            v.push(Item::PadButton);
        }
        v.push(Item::Field(Field::HideDelay));
    }
    v.push(Item::Field(Field::OnlyInGame));
    v.push(Item::Section("LOOK"));
    for f in [
        Field::FontSize,
        Field::Opacity,
        Field::Backdrop,
        Field::LineServer,
        Field::LineLocation,
        Field::LinePing,
        Field::LineWarning,
        Field::WarnMs,
        Field::BadMs,
    ] {
        v.push(Item::Field(f));
    }
    v.push(Item::Section("CONTROLLER"));
    v.push(Item::Field(Field::Controller));
    if s.controller != Controller::Off {
        v.push(Item::Field(Field::ControllerColor));
        if s.controller_color == BodyColor::Custom {
            v.extend((0..3).map(|i| Item::Field(Field::ControllerRgb(i))));
        }
        v.push(Item::Field(Field::ControllerSize));
        v.push(Item::Field(Field::ControllerOpacity));
        v.push(Item::Field(Field::ControllerShowBinds));
        if s.controller_show_binds {
            v.push(Item::Action(Action::OpenBinds));
        }
    }
    v.push(Item::Section("HOTKEYS"));
    for slot in KeySlot::HOTKEYS {
        v.push(Item::Key(slot));
    }
    v.push(Item::Action(Action::ResetHotkeys));
    v.push(Item::Action(Action::ResetPosition));
    v.push(Item::Action(Action::Close));
    v.push(Item::Note("Up/Down: choose   Left/Right: change   Enter: select   Esc: close".into()));
    v.push(Item::Note("Mouse: click / wheel (when Rocket League shows its cursor)".into()));
    v
}

fn on_off(b: bool) -> String {
    if b { "On".into() } else { "Off".into() }
}

pub fn field_label(f: Field) -> &'static str {
    match f {
        Field::Visibility => "Show overlay",
        Field::ScoreboardSource => "Scoreboard binding",
        Field::HideDelay => "Hide after release",
        Field::OnlyInGame => "Only inside the game",
        Field::FontSize => "Text size",
        Field::Opacity => "Opacity",
        Field::Backdrop => "Dark backdrop",
        Field::LineServer => "Line: server + distance",
        Field::LineLocation => "Line: location",
        Field::LinePing => "Line: ping",
        Field::LineWarning => "Line: warnings",
        Field::WarnMs => "Yellow from",
        Field::BadMs => "Red from",
        Field::Controller => "Show controller",
        Field::ControllerColor => "Controller color",
        Field::ControllerRgb(0) => "  Red",
        Field::ControllerRgb(1) => "  Green",
        Field::ControllerRgb(_) => "  Blue",
        Field::ControllerSize => "Controller size",
        Field::ControllerOpacity => "Controller opacity",
        Field::ControllerShowBinds => "Show binds",
    }
}

pub fn field_value(f: Field, s: &Settings, ctx: &Context) -> String {
    match f {
        Field::Visibility => match s.overlay_mode {
            OverlayMode::Always => "Always".into(),
            OverlayMode::Scoreboard => "While scoreboard held".into(),
        },
        Field::ScoreboardSource => match (s.scoreboard_source, &ctx.auto_binding) {
            (ScoreboardSource::Auto, Some(b)) => format!("Auto ({b})"),
            (ScoreboardSource::Auto, None) => "Auto (not found)".into(),
            (ScoreboardSource::Manual, _) => "Manual".into(),
        },
        Field::HideDelay => format!("{} ms", s.scoreboard_hide_delay_ms),
        Field::OnlyInGame => on_off(s.only_in_rocket_league),
        Field::FontSize => format!("{} pt", s.overlay_font_size),
        Field::Opacity => format!("{}%", (s.overlay_opacity * 100.0).round()),
        Field::Backdrop => on_off(s.overlay_backdrop),
        Field::LineServer => on_off(s.show_server_line),
        Field::LineLocation => on_off(s.show_location_line),
        Field::LinePing => on_off(s.show_ping_line),
        Field::LineWarning => on_off(s.show_warning_line),
        Field::WarnMs => format!("{} ms", s.warn_ms),
        Field::BadMs => format!("{} ms", s.bad_ms),
        Field::Controller => match s.controller {
            Controller::Off => "Off",
            Controller::Xbox => "Xbox",
            Controller::Ps4 => "PS4",
            Controller::Ps5 => "PS5",
        }
        .into(),
        Field::ControllerColor => match s.controller_color {
            BodyColor::Default => "Default".into(),
            BodyColor::Custom => {
                let [r, g, b] = s.controller_custom_color;
                format!("Custom #{r:02X}{g:02X}{b:02X}")
            }
            color => format!("{color:?}"),
        },
        Field::ControllerRgb(i) => s.controller_custom_color[i].to_string(),
        Field::ControllerSize => format!("{}%", s.controller_size),
        Field::ControllerOpacity => format!("{}%", (s.controller_opacity * 100.0).round()),
        Field::ControllerShowBinds => on_off(s.controller_show_binds),
    }
}

/// Change a row one step, if it is one that Left/Right can change.
pub fn change(item: &Item, s: &mut Settings, dir: i32) {
    match item {
        Item::Field(f) => adjust(*f, s, dir),
        Item::Bind(b) => binds::cycle(&mut s.controller_binds, *b, dir),
        _ => {}
    }
}

/// Change a field one step. `dir` is -1 or +1; on/off and two-way choices just flip.
pub fn adjust(f: Field, s: &mut Settings, dir: i32) {
    let step = |v: i64, by: i64, lo: i64, hi: i64| (v + by * i64::from(dir)).clamp(lo, hi);
    match f {
        Field::Visibility => {
            s.overlay_mode = match s.overlay_mode {
                OverlayMode::Always => OverlayMode::Scoreboard,
                OverlayMode::Scoreboard => OverlayMode::Always,
            }
        }
        Field::ScoreboardSource => {
            s.scoreboard_source = match s.scoreboard_source {
                ScoreboardSource::Auto => ScoreboardSource::Manual,
                ScoreboardSource::Manual => ScoreboardSource::Auto,
            }
        }
        Field::HideDelay => s.scoreboard_hide_delay_ms = step(s.scoreboard_hide_delay_ms as i64, 50, 0, 2000) as u64,
        Field::OnlyInGame => s.only_in_rocket_league = !s.only_in_rocket_league,
        Field::FontSize => s.overlay_font_size = step(i64::from(s.overlay_font_size), 1, 8, 32) as u32,
        Field::Opacity => {
            let pct = step((s.overlay_opacity * 100.0).round() as i64, 5, 20, 100);
            s.overlay_opacity = pct as f64 / 100.0;
        }
        Field::Backdrop => s.overlay_backdrop = !s.overlay_backdrop,
        Field::LineServer => s.show_server_line = !s.show_server_line,
        Field::LineLocation => s.show_location_line = !s.show_location_line,
        Field::LinePing => s.show_ping_line = !s.show_ping_line,
        Field::LineWarning => s.show_warning_line = !s.show_warning_line,
        // Yellow must stay below red.
        Field::WarnMs => s.warn_ms = step(i64::from(s.warn_ms), 5, 5, i64::from(s.bad_ms) - 5) as u32,
        Field::BadMs => s.bad_ms = step(i64::from(s.bad_ms), 5, i64::from(s.warn_ms) + 5, 500) as u32,
        Field::Controller => {
            const ORDER: [Controller; 4] = [Controller::Off, Controller::Xbox, Controller::Ps4, Controller::Ps5];
            let i = ORDER.iter().position(|c| *c == s.controller).unwrap_or(0) as i32;
            s.controller = ORDER[(i + dir).rem_euclid(ORDER.len() as i32) as usize];
        }
        Field::ControllerColor => {
            use BodyColor::*;
            const ORDER: [BodyColor; 11] = [Default, White, Black, Red, Orange, Yellow, Green, Blue, Purple, Pink, Custom];
            let i = ORDER.iter().position(|c| *c == s.controller_color).unwrap_or(0) as i32;
            s.controller_color = ORDER[(i + dir).rem_euclid(ORDER.len() as i32) as usize];
        }
        Field::ControllerRgb(i) => {
            let v = &mut s.controller_custom_color[i];
            *v = step(i64::from(*v), 5, 0, 255) as u8;
        }
        Field::ControllerSize => s.controller_size = step(i64::from(s.controller_size), 10, 50, 250) as u32,
        Field::ControllerOpacity => {
            let pct = step((s.controller_opacity * 100.0).round() as i64, 5, 20, 100);
            s.controller_opacity = pct as f64 / 100.0;
        }
        Field::ControllerShowBinds => s.controller_show_binds = !s.controller_show_binds,
    }
}

fn key_label(slot: KeySlot) -> &'static str {
    match slot {
        KeySlot::Menu => "Open this menu",
        KeySlot::Hide => "Hide / show overlay",
        KeySlot::Move => "Move overlay",
        KeySlot::Quit => "Quit RocketPing",
        KeySlot::Scoreboard => "Scoreboard key",
    }
}

/// The text and colour of one row.
pub fn row(item: &Item, s: &Settings, ctx: &Context) -> (String, Tone) {
    let waiting = ctx.capturing.as_ref() == Some(item);
    match item {
        Item::Title(t) => (t.to_string(), Tone::Cyan),
        Item::Section(t) => (format!("-- {t} --"), Tone::Cyan),
        Item::Note(t) => (format!("  {t}"), Tone::Gray),
        Item::Field(f) => (format!("{:<LABEL_WIDTH$}<  {}  >", field_label(*f), field_value(*f, s, ctx)), Tone::White),
        Item::Key(slot) => {
            let value = if waiting { "press a key... (Esc cancels)".to_string() } else { s.key(*slot).to_string() };
            let tone = if waiting { Tone::Yellow } else { Tone::White };
            (format!("{:<LABEL_WIDTH$}[ {value} ]", key_label(*slot)), tone)
        }
        Item::PadButton => {
            let value = if waiting { "press a button... (Esc cancels)".to_string() } else { s.scoreboard_button.clone() };
            let tone = if waiting { Tone::Yellow } else { Tone::White };
            (format!("{:<LABEL_WIDTH$}[ {value} ]", "Scoreboard button"), tone)
        }
        Item::Bind(b) => {
            let text = match binds::text(&s.controller_binds, *b) {
                "" => "-",
                text => text,
            };
            (format!("{:<LABEL_WIDTH$}<  {text}  >", button_name(s.controller, *b)), Tone::White)
        }
        Item::Action(a) => {
            let text = match a {
                Action::ResetHotkeys => "> Reset hotkeys to defaults (F6 F7 F9 F10)",
                Action::ResetPosition => "> Reset overlay position",
                Action::Close => "> Close",
                Action::OpenBinds => "> Controller binds...",
                Action::ResetBinds => "> Reset to Rocket League's default bindings",
                Action::Back => "> Back",
            };
            (text.to_string(), Tone::White)
        }
    }
}

/// The next selectable row from `from` in direction `dir` (wraps around).
pub fn next_selectable(items: &[Item], from: usize, dir: i32) -> usize {
    let n = items.len() as i32;
    if n == 0 {
        return 0;
    }
    let mut i = from as i32;
    for _ in 0..n {
        i = (i + dir).rem_euclid(n);
        if items[i as usize].selectable() {
            return i as usize;
        }
    }
    from
}

/// A click on a Field or Bind row: on the "<" goes back one step, anywhere else forward.
pub fn click_direction(column: usize) -> i32 {
    if (LABEL_WIDTH..LABEL_WIDTH + 2).contains(&column) { -1 } else { 1 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scoreboard_rows_only_when_relevant() {
        let mut s = Settings::default();
        assert!(!items(&s, Page::Main).contains(&Item::Field(Field::ScoreboardSource)));
        s.overlay_mode = OverlayMode::Scoreboard;
        let v = items(&s, Page::Main);
        assert!(v.contains(&Item::Field(Field::ScoreboardSource)));
        assert!(!v.contains(&Item::PadButton)); // Auto: no manual rows
        s.scoreboard_source = ScoreboardSource::Manual;
        let v = items(&s, Page::Main);
        assert!(v.contains(&Item::Key(KeySlot::Scoreboard)) && v.contains(&Item::PadButton));
    }

    #[test]
    fn adjust_steps_and_limits() {
        let mut s = Settings::default();
        adjust(Field::Visibility, &mut s, 1);
        assert_eq!(s.overlay_mode, OverlayMode::Scoreboard);
        adjust(Field::Visibility, &mut s, -1); // two-way choice: flips either way
        assert_eq!(s.overlay_mode, OverlayMode::Always);
        adjust(Field::Opacity, &mut s, 1);
        assert_eq!(s.overlay_opacity, 1.0); // 95 -> 100, capped
        adjust(Field::Opacity, &mut s, 1);
        assert_eq!(s.overlay_opacity, 1.0);
        for _ in 0..30 {
            adjust(Field::WarnMs, &mut s, 1);
        }
        assert_eq!(s.warn_ms, s.bad_ms - 5); // yellow stays below red
        for _ in 0..100 {
            adjust(Field::BadMs, &mut s, -1);
        }
        assert_eq!(s.bad_ms, s.warn_ms + 5);
    }

    #[test]
    fn navigation_skips_notes_and_wraps() {
        let v = items(&Settings::default(), Page::Main);
        // row 0 is the title, row 1 the first field
        assert_eq!(next_selectable(&v, 0, 1), 1);
        assert_eq!(next_selectable(&v, 1, 1), 3); // row 2 is a note
        let last = v.iter().rposition(Item::selectable).unwrap();
        assert_eq!(next_selectable(&v, last, 1), 1); // wraps to the top
        assert_eq!(next_selectable(&v, 1, -1), last);
    }

    #[test]
    fn controller_rows_and_binds_page() {
        let mut s = Settings::default();
        let size = Item::Field(Field::ControllerSize);
        assert!(!items(&s, Page::Main).contains(&size)); // off: only the choice itself
        adjust(Field::Controller, &mut s, -1); // wraps around
        assert_eq!(s.controller, Controller::Ps5);
        assert!(items(&s, Page::Main).contains(&size));

        let v = items(&s, Page::Binds);
        assert!(crate::pad::ALL.iter().all(|b| v.contains(&Item::Bind(*b))));
        let (jump, ctx) = (Item::Bind(PadButton::A), Context::default());
        assert_eq!(row(&jump, &s, &ctx).0.replace(' ', ""), "Cross<Jump>");
        change(&jump, &mut s, 1);
        assert_eq!(row(&jump, &s, &ctx).0.replace(' ', ""), "Cross<Boost>");
        assert_eq!(row(&jump, &s, &ctx).0.find('<'), Some(LABEL_WIDTH));
    }

    #[test]
    fn controller_colors() {
        let mut s = Settings { controller: Controller::Xbox, ..Settings::default() };
        let red = Item::Field(Field::ControllerRgb(0));
        assert_eq!(s.controller_rgb(), None);
        assert!(!items(&s, Page::Main).contains(&red));
        adjust(Field::ControllerColor, &mut s, -1); // wraps around to the last one
        assert_eq!(s.controller_color, BodyColor::Custom);
        assert!(items(&s, Page::Main).contains(&red)); // the three sliders appear
        s.controller_custom_color = [2, 0, 253];
        change(&red, &mut s, -1);
        adjust(Field::ControllerRgb(2), &mut s, 1);
        assert_eq!(s.controller_rgb(), Some([0, 0, 255])); // stays in range
        assert_eq!(field_value(Field::ControllerColor, &s, &Context::default()), "Custom #0000FF");
    }

    #[test]
    fn rows_line_up() {
        let s = Settings::default();
        let ctx = Context::default();
        let (field, _) = row(&Item::Field(Field::FontSize), &s, &ctx);
        let (key, _) = row(&Item::Key(KeySlot::Menu), &s, &ctx);
        assert_eq!(field.find('<'), Some(LABEL_WIDTH));
        assert_eq!(key.find('['), Some(LABEL_WIDTH));
        assert_eq!(click_direction(LABEL_WIDTH), -1);
        assert_eq!(click_direction(LABEL_WIDTH + 8), 1);
        let waiting = Context { capturing: Some(Item::Key(KeySlot::Menu)), ..Context::default() };
        assert!(row(&Item::Key(KeySlot::Menu), &s, &waiting).0.contains("press a key"));
    }
}
