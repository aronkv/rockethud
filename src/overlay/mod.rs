//! Overlay mode: the overlay window, the in-game settings menu and the tray icon,
//! all driven by one loop on the main thread. Each pass of the loop:
//!   1. handles window messages (hotkeys),
//!   2. handles what the window procedures queued (tray menu, mouse in the menu),
//!   3. applies worker events to the App,
//!   4. follows the foreground (only inside Rocket League), decides visibility and
//!      redraws the overlay and the menu when something visible changed.

mod canvas;
mod commands;
mod controller;
mod foreground;
mod menu;
mod render;
mod skins;
mod tray;
mod visibility;
mod window;

use std::sync::atomic::Ordering;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant, SystemTime};

use anyhow::Result;
use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetCursorPos, GetSystemMetrics, MSG, MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, PM_REMOVE, PeekMessageW, QS_ALLINPUT, SM_CXSCREEN, SM_CXVIRTUALSCREEN, SM_CYSCREEN,
    SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, TranslateMessage, WM_HOTKEY, WM_INPUT, WM_QUIT,
};

use crate::app::{App, AppEvent, LineKind, QUIT_REQUESTED, StopReason, Tone};
use crate::config::{self, Controller, DEFAULT_OVERLAY_POS, KeySlot, OverlayMode, ScoreboardSource, Settings};
use crate::pad::{PadButton, PadWatch};
use crate::rl_config::{self, ScoreboardBinding};
use crate::{binds, keys, log};
use commands::{MouseKind, UiCmd};
use controller::ControllerOverlay;
use foreground::ForegroundWatch;
use menu::{Action, Item, Page};
use render::{Rgb, tone_rgb};
use tray::Tray;
use visibility::{Inputs, Visibility};
use window::{Kind, Metrics, OverlayWindow, centred_in, clamp_into, set_drag_bounds};

const SAVE_DELAY: Duration = Duration::from_secs(1);
const MENU_FONT_PT: u32 = 12;
/// Space between the controller and the corner of the game, before it is moved.
const CONTROLLER_MARGIN: i32 = 20;

// Hotkey ids. The four user hotkeys, then the menu's navigation keys (only while
// the menu is open; RegisterHotKey, so no keyboard hook is needed).
const ID_HIDE: i32 = 1;
const ID_MOVE: i32 = 2;
const ID_QUIT: i32 = 3;
const ID_MENU: i32 = 4;
const ID_UP: i32 = 20;
const ID_DOWN: i32 = 21;
const ID_LEFT: i32 = 22;
const ID_RIGHT: i32 = 23;
const ID_ENTER: i32 = 24;
const ID_ESC: i32 = 25;
const VK_ESCAPE: u32 = 0x1B;
/// (id, virtual key, auto-repeat while held)
const NAV_KEYS: [(i32, u32, bool); 6] = [
    (ID_UP, 0x26, true),
    (ID_DOWN, 0x28, true),
    (ID_LEFT, 0x25, true),
    (ID_RIGHT, 0x27, true),
    (ID_ENTER, 0x0D, false),
    (ID_ESC, VK_ESCAPE, false),
];

fn hotkey_id(slot: KeySlot) -> i32 {
    match slot {
        KeySlot::Hide => ID_HIDE,
        KeySlot::Move => ID_MOVE,
        KeySlot::Quit => ID_QUIT,
        KeySlot::Menu => ID_MENU,
        KeySlot::Scoreboard => 0, // never registered, only watched
    }
}

/// What was last drawn in the overlay, so we only redraw on a change.
#[derive(PartialEq)]
struct Drawn {
    lines: Vec<(String, Rgb)>,
    alpha: u8,
    backdrop: bool,
    moving: bool,
}

/// Waiting for the user to press the new key / button (rebinding in the menu).
enum Capture {
    Key { slot: KeySlot, held_before: Vec<u32> },
    Pad { held_before: Vec<PadButton> },
}

/// Menu rows as drawn, plus the highlighted row.
type MenuFrame = (Vec<(String, Rgb)>, Option<usize>);

struct MenuState {
    win: OverlayWindow,
    page: Page,
    /// The selected row (kept by identity, so it survives rows appearing/disappearing).
    selected: Item,
    capture: Option<Capture>,
    message: Option<(String, bool)>,
    metrics: Metrics,
    /// Last drawn rows + highlighted index.
    drawn: Option<MenuFrame>,
    shown: bool,
    /// Where the pointer was at the last mouse move (screen coordinates).
    cursor: POINT,
    opened: Instant,
}

struct Gui<'a> {
    app: &'a mut App,
    /// Settings in use (file + command-line flags).
    settings: Settings,
    /// What is saved to config.toml (file values; flags are not written back).
    file: Settings,
    win: OverlayWindow,
    tray: Option<Tray>,
    menu: Option<MenuState>,
    user_hidden: bool,
    moving: bool,
    /// The controller overlay, while one is chosen in the settings.
    controller: Option<ControllerOverlay>,
    controller_visible: bool,
    /// Where the controller was when move mode started.
    controller_start: (i32, i32),
    /// When everything but the controller is looked at again.
    next_pass: Instant,
    visibility: Visibility,
    foreground: ForegroundWatch,
    game_in_front: bool,
    drawn: Option<Drawn>,
    force_redraw: bool,
    last_on_top: Instant,
    save_due: Option<Instant>,
    /// Hotkeys currently registered: (id, vk, repeat).
    registered: Vec<(i32, u32, bool)>,
    /// The last "key already used" warning, so it is shown once and not on every Alt+Tab.
    hotkey_warning: String,
    pad: PadWatch,
    /// Scoreboard binding read from Rocket League's TAInput.ini (Auto mode).
    binding: Option<ScoreboardBinding>,
    binding_mtime: Option<SystemTime>,
    binding_checked: Instant,
}

fn cursor_pos() -> POINT {
    let mut p = POINT::default();
    // SAFETY: fills a local POINT.
    let _ = unsafe { GetCursorPos(&mut p) };
    p
}

/// Is a saved position on a screen? (A monitor may have been removed.)
fn on_screen(x: i32, y: i32) -> bool {
    // SAFETY: plain metric queries.
    let (vx, vy, vw, vh) = unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    };
    x >= vx && x <= vx + vw - 80 && y >= vy && y <= vy + vh - 50
}

fn main_screen() -> RECT {
    // SAFETY: plain metric queries.
    unsafe { RECT { left: 0, top: 0, right: GetSystemMetrics(SM_CXSCREEN), bottom: GetSystemMetrics(SM_CYSCREEN) } }
}

/// Run overlay mode until quit. An Err before the loop starts means the overlay could
/// not be created; the caller then falls back to the terminal panel.
pub fn run(app: &mut App, events: &Receiver<AppEvent>, settings: Settings, file: Settings) -> Result<()> {
    // Per-monitor DPI awareness: sharp text on scaled screens. Must come before the
    // first window. Fails harmlessly if already set (e.g. by a manifest).
    // SAFETY: plain call with a predefined constant.
    let dpi = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    log::debug(&format!("SetProcessDpiAwarenessContext(per-monitor v2): {dpi:?}"));

    let saved = (settings.overlay_x, settings.overlay_y);
    let (x, y) = if on_screen(saved.0, saved.1) { saved } else { DEFAULT_OVERLAY_POS };
    log::debug(&format!("overlay position: saved {saved:?}, used {:?}", (x, y)));
    let win = OverlayWindow::create(Kind::Overlay, x, y, settings.overlay_font_size)?;
    let tray = match Tray::create() {
        Ok(t) => Some(t),
        Err(e) => {
            log::debug(&format!("tray icon failed: {e:#}"));
            println!("WARNING: the tray icon could not be created ({e:#}).");
            None
        }
    };
    let mut gui = Gui {
        app,
        settings,
        file,
        win,
        tray,
        menu: None,
        user_hidden: false,
        moving: false,
        controller: None,
        controller_visible: false,
        controller_start: (0, 0),
        next_pass: Instant::now(),
        visibility: Visibility::default(),
        foreground: ForegroundWatch::new(),
        game_in_front: false,
        drawn: None,
        force_redraw: true,
        last_on_top: Instant::now(),
        save_due: None,
        registered: Vec::new(),
        hotkey_warning: String::new(),
        pad: PadWatch::new(),
        binding: rl_config::read_scoreboard_binding(),
        binding_mtime: rl_config::ini_modified(),
        binding_checked: Instant::now(),
    };
    gui.redraw();
    gui.win.show();
    gui.win.keep_on_top();
    // Outside the game the overlay is hidden, so say that the program is running.
    gui.notify(&format!(
        "Running. In Rocket League: {} = settings, {} = hide/show, {} = move, {} = quit. Or right click this icon.",
        gui.settings.key_menu, gui.settings.key_hide, gui.settings.key_move, gui.settings.key_quit
    ));

    loop {
        if gui.pump_messages() {
            break;
        }
        // Between two passes only the controller is drawn, many times per second.
        gui.update_controller();
        if Instant::now() < gui.next_pass {
            wait_for_message(gui.wait_time());
            continue;
        }
        gui.handle_commands();
        while let Ok(ev) = events.try_recv() {
            gui.app.handle(ev);
        }
        if QUIT_REQUESTED.load(Ordering::SeqCst) {
            gui.app.stop = Some(StopReason::UserQuit);
        }
        if gui.app.stop.is_some() {
            break;
        }
        gui.poll_capture();
        gui.redraw();
        gui.redraw_menu();
        // Re-pin on top only while visible: an invisible overlay has no business above other apps.
        let visible = gui.controller_visible || gui.drawn.as_ref().is_some_and(|d| d.alpha > 0);
        if visible && gui.last_on_top.elapsed() >= Duration::from_secs(2) {
            gui.win.keep_on_top();
            if let Some(c) = &gui.controller {
                c.win.keep_on_top();
            }
            if let Some(m) = &gui.menu {
                m.win.keep_on_top(); // the menu stays above the overlays
            }
            gui.last_on_top = Instant::now();
        }
        if gui.save_due.is_some_and(|t| Instant::now() >= t) {
            gui.save();
        }
        gui.next_pass = Instant::now() + gui.poll_interval();
    }
    gui.menu = None;
    if gui.save_due.is_some() {
        gui.save();
    }
    Ok(())
}

/// Sleep until Windows has a message for us (hotkey, mouse, tray), at most `timeout`.
fn wait_for_message(timeout: Duration) {
    // SAFETY: waits on no handles, only on this thread's message queue.
    unsafe { MsgWaitForMultipleObjectsEx(None, timeout.as_millis() as u32, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
}

impl Gui<'_> {
    /// How long the loop may sleep. Hotkeys and the mouse wake it at once; the rest
    /// (held keys, the foreground window, new ping results) has to be looked at.
    fn poll_interval(&self) -> Duration {
        let watching_keys = self.settings.overlay_mode == OverlayMode::Scoreboard && self.game_in_front;
        let ms = if self.menu.is_some() || self.moving || watching_keys { 40 } else { 250 };
        Duration::from_millis(ms)
    }

    /// Until the next pass, or the next picture of the controller.
    fn wait_time(&self) -> Duration {
        let pass = self.next_pass.saturating_duration_since(Instant::now());
        // Rounded up to a whole millisecond, otherwise the last bit would be a busy loop.
        let pass = pass + Duration::from_micros(999);
        if self.controller_visible { pass.min(controller::FRAME) } else { pass }
    }

    /// Returns true when the program should end (WM_QUIT).
    fn pump_messages(&mut self) -> bool {
        let mut msg = MSG::default();
        // SAFETY: standard message pump on the thread that owns all our windows.
        while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
            if msg.message == WM_QUIT {
                return true;
            }
            if msg.message == WM_INPUT {
                self.pad.on_raw_input(msg.lParam); // a PlayStation controller, very often
            } else {
                self.next_pass = Instant::now(); // react at once
            }
            if msg.message == WM_HOTKEY {
                self.on_hotkey(msg.wParam.0 as i32);
                continue;
            }
            // SAFETY: as above.
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        false
    }

    fn on_hotkey(&mut self, id: i32) {
        // While waiting for a new key, only Esc is registered: it cancels.
        if self.menu.as_ref().is_some_and(|m| m.capture.is_some()) {
            if id == ID_ESC {
                self.end_capture("Cancelled.", false);
            }
            return;
        }
        match id {
            ID_QUIT => {
                log::debug("hotkey: quit");
                self.app.stop = Some(StopReason::UserQuit);
            }
            ID_HIDE => {
                self.user_hidden = !self.user_hidden;
                log::debug(&format!("hotkey: hidden = {}", self.user_hidden));
            }
            ID_MOVE => self.toggle_move_mode(),
            ID_MENU => {
                if self.menu.is_some() {
                    self.close_menu();
                } else {
                    self.open_menu();
                }
            }
            ID_ESC if self.menu.as_ref().is_some_and(|m| m.page == Page::Binds) => self.show_page(Page::Main),
            ID_ESC => self.close_menu(),
            ID_UP | ID_DOWN => self.move_selection(if id == ID_UP { -1 } else { 1 }),
            ID_LEFT | ID_RIGHT => {
                if let Some(item) = self.menu.as_ref().map(|m| m.selected.clone()) {
                    self.edit(|s| menu::change(&item, s, if id == ID_LEFT { -1 } else { 1 }));
                }
            }
            ID_ENTER => {
                if let Some(item) = self.menu.as_ref().map(|m| m.selected.clone()) {
                    self.activate(item, 1);
                }
            }
            _ => {}
        }
    }

    /// Tell the user something outside the overlay (and in the console, if there is one).
    fn notify(&self, text: &str) {
        println!("{text}");
        if let Some(t) = &self.tray {
            t.notify(text);
        }
    }

    fn toggle_move_mode(&mut self) {
        self.moving = !self.moving;
        self.win.set_move_mode(self.moving);
        let controller = self.controller.as_ref().map(|c| {
            c.win.set_move_mode(self.moving);
            c.win.position()
        });
        if self.moving {
            self.controller_start = controller.unwrap_or_default();
        } else {
            // Locked: remember the position in config.toml.
            let (x, y) = self.win.position();
            // Not dragged: it stays in its corner, also when the size or the game window changes.
            let controller = controller.filter(|pos| *pos != self.controller_start);
            self.edit(|s| {
                s.overlay_x = x;
                s.overlay_y = y;
                if let Some((x, y)) = controller {
                    s.controller_x = Some(x);
                    s.controller_y = Some(y);
                }
            });
            self.save();
        }
        self.force_redraw = true;
    }

    /// Which hotkeys should be registered right now.
    fn wanted_hotkeys(&self) -> Vec<(i32, u32, bool)> {
        if self.settings.only_in_rocket_league && !self.game_in_front {
            return Vec::new(); // the keys belong to whatever app is in front
        }
        if self.menu.as_ref().is_some_and(|m| m.capture.is_some()) {
            // Waiting for a new key: everything else is released so it can be pressed.
            return vec![(ID_ESC, VK_ESCAPE, false)];
        }
        let mut v: Vec<_> = KeySlot::HOTKEYS
            .iter()
            .filter_map(|&slot| Some((hotkey_id(slot), keys::hotkey_vk(self.settings.key(slot))?, false)))
            .collect();
        if self.menu.is_some() {
            v.extend(NAV_KEYS);
        }
        v
    }

    /// Register / release hotkeys when the wanted set changes.
    fn sync_hotkeys(&mut self) {
        let wanted = self.wanted_hotkeys();
        if wanted == self.registered {
            return;
        }
        self.win.unregister_hotkeys();
        let mut failed = Vec::new();
        for &(id, vk, repeat) in &wanted {
            if let Err(e) = self.win.register_hotkey(id, vk, repeat) {
                let name = keys::name_of(vk).unwrap_or_else(|| format!("{vk:#x}"));
                log::debug(&format!("hotkey {name} (id {id}) FAILED: {e}"));
                failed.push(name);
            }
        }
        log::debug(&format!("hotkeys registered: {} of {}", wanted.len() - failed.len(), wanted.len()));
        if !failed.is_empty() {
            let text = format!("Already used by another program: {}. Choose other keys in the settings.", failed.join(", "));
            if self.hotkey_warning != text {
                self.notify(&text);
                self.hotkey_warning = text.clone();
            }
            self.set_message(&text, true);
        }
        self.registered = wanted;
    }

    fn handle_commands(&mut self) {
        for cmd in commands::take() {
            match cmd {
                UiCmd::TrayMenu => {
                    let chosen = self.tray.as_ref().and_then(|t| t.show_menu(self.user_hidden));
                    match chosen {
                        Some(tray::MENU_SETTINGS) => self.open_menu_from_tray(),
                        Some(tray::MENU_SHOW_HIDE) => self.user_hidden = !self.user_hidden,
                        Some(tray::MENU_QUIT) => {
                            log::debug("tray: quit");
                            self.app.stop = Some(StopReason::UserQuit);
                        }
                        _ => {}
                    }
                }
                UiCmd::OpenSettings => self.open_menu_from_tray(),
                UiCmd::ReAddTray => {
                    if let Some(t) = &self.tray {
                        let _ = t.add_icon();
                    }
                }
                UiCmd::MenuMouse { x, y, kind } => self.on_menu_mouse(x, y, kind),
            }
        }
    }

    // ---------------------------------------------------------------- menu

    /// From the tray the game is not in front (the taskbar was clicked). With
    /// "only inside Rocket League" the menu shows only in the game, so bring the
    /// game's window back to the front first. Nothing is sent to the game.
    fn open_menu_from_tray(&mut self) {
        if self.settings.only_in_rocket_league {
            match foreground::find_game_window() {
                Some(hwnd) => {
                    let ok = foreground::bring_to_front(hwnd);
                    log::debug(&format!("tray: bring Rocket League to the front: {ok}"));
                }
                None => {
                    self.notify("Rocket League's window was not found. Start the game first.");
                    return;
                }
            }
        }
        self.open_menu();
    }

    fn open_menu(&mut self) {
        if self.menu.is_some() {
            return;
        }
        match OverlayWindow::create(Kind::Menu, 0, 0, MENU_FONT_PT) {
            Ok(win) => {
                log::debug("menu opened");
                self.menu = Some(MenuState {
                    win,
                    page: Page::Main,
                    selected: Item::Field(menu::Field::Visibility),
                    capture: None,
                    message: None,
                    metrics: Metrics::default(),
                    drawn: None,
                    shown: false,
                    cursor: cursor_pos(),
                    opened: Instant::now(),
                });
                self.force_redraw = true; // the overlay previews changes while the menu is open
            }
            Err(e) => log::debug(&format!("menu window failed: {e:#}")),
        }
    }

    fn close_menu(&mut self) {
        if self.menu.take().is_some() {
            log::debug("menu closed");
            self.force_redraw = true;
            if self.save_due.is_some() {
                self.save();
            }
        }
    }

    fn set_message(&mut self, text: &str, is_error: bool) {
        if let Some(m) = &mut self.menu {
            m.message = Some((text.to_string(), is_error));
        }
    }

    fn show_page(&mut self, page: Page) {
        if let Some(m) = &mut self.menu {
            m.page = page;
            m.message = None;
            // From the binds page back to the row that opened it.
            m.selected = match page {
                Page::Main => Item::Action(Action::OpenBinds),
                Page::Binds => Item::Bind(PadButton::RT),
            };
        }
    }

    fn move_selection(&mut self, dir: i32) {
        if let Some(m) = &mut self.menu {
            let items = menu::items(&self.settings, m.page);
            let from = items.iter().position(|i| *i == m.selected).unwrap_or(0);
            m.selected = items[menu::next_selectable(&items, from, dir)].clone();
        }
    }

    /// Enter / click on a row. `dir` matters only for fields (click on "<" = back).
    fn activate(&mut self, item: Item, dir: i32) {
        match item {
            Item::Field(_) | Item::Bind(_) => self.edit(|s| menu::change(&item, s, dir)),
            Item::Key(slot) => self.start_capture(Capture::Key { slot, held_before: foreground::keys_down() }),
            Item::PadButton => {
                let held_before = self.pad.buttons_down();
                self.start_capture(Capture::Pad { held_before });
            }
            Item::Action(Action::ResetHotkeys) => {
                self.edit(Settings::reset_hotkeys);
                self.set_message("Hotkeys reset to F6 / F7 / F9 / F10.", false);
                log::debug("hotkeys reset to defaults");
            }
            Item::Action(Action::ResetPosition) => {
                let (x, y) = DEFAULT_OVERLAY_POS;
                self.win.move_to(x, y);
                self.edit(|s| {
                    s.overlay_x = x;
                    s.overlay_y = y;
                    s.controller_x = None;
                    s.controller_y = None;
                });
                self.set_message("Moved back: ping top left, controller bottom left.", false);
            }
            Item::Action(Action::OpenBinds) => self.show_page(Page::Binds),
            Item::Action(Action::Back) => self.show_page(Page::Main),
            Item::Action(Action::ResetBinds) => {
                self.edit(|s| s.controller_binds = binds::defaults());
                self.set_message("Reset to the default bindings.", false);
            }
            Item::Action(Action::Close) => self.close_menu(),
            _ => {}
        }
    }

    fn on_menu_mouse(&mut self, x: i32, y: i32, kind: MouseKind) {
        let Some(m) = &self.menu else { return };
        if m.capture.is_some() {
            return;
        }
        let items = menu::items(&self.settings, m.page);
        let row = (y - m.metrics.pad).checked_div(m.metrics.line_h).unwrap_or(-1);
        let hit = usize::try_from(row).ok().and_then(|r| items.get(r)).filter(|i| i.selectable()).cloned();
        let column = usize::try_from((x - m.metrics.pad).checked_div(m.metrics.char_w).unwrap_or(0)).unwrap_or(0);
        match kind {
            MouseKind::Move => {
                // Windows also sends a "move" when the menu itself moves under a still
                // pointer (re-centring). Only a real move may change the selection.
                let now = cursor_pos();
                if let Some(m) = &mut self.menu
                    && m.cursor != now
                {
                    m.cursor = now;
                    if let Some(item) = hit {
                        m.selected = item;
                    }
                }
            }
            MouseKind::Left => {
                if let Some(item) = hit {
                    if let Some(m) = &mut self.menu {
                        m.selected = item.clone();
                    }
                    self.activate(item, menu::click_direction(column));
                }
            }
            MouseKind::Right => {
                if let Some(item) = hit {
                    self.edit(|s| menu::change(&item, s, -1));
                }
            }
            MouseKind::Wheel(delta) => {
                let item = m.selected.clone();
                self.edit(|s| menu::change(&item, s, if delta > 0 { 1 } else { -1 }));
            }
        }
    }

    fn start_capture(&mut self, capture: Capture) {
        if let Some(m) = &mut self.menu {
            log::debug("menu: waiting for a key / button (rebinding)");
            m.capture = Some(capture);
            m.message = None;
        }
    }

    fn end_capture(&mut self, text: &str, is_error: bool) {
        if let Some(m) = &mut self.menu {
            m.capture = None;
        }
        self.set_message(text, is_error);
    }

    /// While rebinding: look for a key / button that was not already held when the
    /// capture started. Nothing is logged except the chosen key.
    fn poll_capture(&mut self) {
        let Some(m) = &mut self.menu else { return };
        let mut picked_key = None;
        let mut picked_button = None;
        match &mut m.capture {
            Some(Capture::Key { slot, held_before }) => {
                let now = foreground::keys_down();
                let new = now.iter().copied().find(|vk| !held_before.contains(vk) && *vk != VK_ESCAPE);
                *held_before = now; // a key released and pressed again counts as new
                picked_key = new.map(|vk| (*slot, vk));
            }
            Some(Capture::Pad { held_before }) => {
                let now = self.pad.buttons_down();
                picked_button = now.iter().copied().find(|b| !held_before.contains(b));
                *held_before = now;
            }
            None => return,
        }
        if let Some((slot, vk)) = picked_key {
            self.finish_key_capture(slot, vk);
        }
        if let Some(button) = picked_button {
            self.edit(|s| s.scoreboard_button = button.name().to_string());
            log::debug(&format!("scoreboard controller button set to {}", button.name()));
            self.end_capture(&format!("Scoreboard button is now {}.", button.name()), false);
        }
    }

    fn finish_key_capture(&mut self, slot: KeySlot, vk: u32) {
        let name = match self.settings.check_binding(slot, vk) {
            Ok(name) => name,
            Err(msg) => return self.end_capture(&msg, true),
        };
        // During the capture our own hotkeys are released, so this only fails when
        // another program has the key.
        if slot != KeySlot::Scoreboard && self.settings.key(slot) != name && !self.win.hotkey_available(vk) {
            return self.end_capture(&format!("{name} is already registered by another program. Choose another key."), true);
        }
        let new = name.clone();
        self.edit(|s| s.set_key(slot, new.clone()));
        log::debug(&format!("{} key set to {name}", slot.label()));
        self.end_capture(&format!("The {} key is now {name}.", slot.label()), false);
    }

    /// Change a setting in use AND in the file copy, then apply it everywhere.
    fn edit(&mut self, f: impl Fn(&mut Settings)) {
        f(&mut self.settings);
        f(&mut self.file);
        self.app.apply_settings(&self.settings);
        if self.win.set_font_pt(self.settings.overlay_font_size) {
            log::debug(&format!("overlay font size -> {}", self.settings.overlay_font_size));
        }
        self.force_redraw = true;
        if let Some(c) = &mut self.controller {
            c.invalidate();
        }
        self.save_due = Some(Instant::now() + SAVE_DELAY);
    }

    fn save(&mut self) {
        self.save_due = None;
        match config::save(&self.file) {
            Ok(()) => log::debug("settings saved"),
            Err(e) => {
                log::debug(&format!("settings NOT saved: {e}"));
                self.set_message(&format!("Could not save the settings: {e}"), true);
            }
        }
    }

    // ------------------------------------------------- foreground + drawing

    /// "Only inside Rocket League": hotkeys only while the game is in front, move
    /// mode and the menu end when it leaves, and the overlay stays inside the game window.
    fn follow_foreground(&mut self) {
        let inside_only = self.settings.only_in_rocket_league;
        if inside_only && !self.game_in_front {
            if self.moving {
                log::debug("game left the foreground: move mode ends");
                self.toggle_move_mode();
            }
            // Opened from the tray, the game needs a moment to come to the front.
            let grace = self.menu.as_ref().is_some_and(|m| m.opened.elapsed() < Duration::from_secs(2));
            if self.menu.is_some() && !grace {
                log::debug("game left the foreground: menu closes");
                self.close_menu();
            }
        }
        self.sync_hotkeys();
        let bounds = if inside_only { self.foreground.game_rect() } else { None };
        set_drag_bounds(bounds);
        if let Some(b) = bounds {
            let r = self.win.rect();
            let (x, y) = clamp_into(&r, &b);
            if (x, y) != (r.left, r.top) {
                log::debug(&format!("overlay moved inside the game window: {},{} -> {x},{y}", r.left, r.top));
                self.win.move_to(x, y);
            }
        }
    }

    /// Create / remove the controller window, decide its visibility and place it.
    fn follow_controller(&mut self) {
        let s = &self.settings;
        let on = s.controller != Controller::Off;
        // PlayStation pads can also be the scoreboard button.
        self.pad.watch_sony(self.win.hwnd(), on || s.overlay_mode == OverlayMode::Scoreboard);
        let allowed_here = self.game_in_front || !s.only_in_rocket_league;
        let wanted_now = !self.user_hidden || self.moving || self.menu.is_some();
        self.controller_visible = on && allowed_here && wanted_now;
        if !on {
            self.controller = None;
            return;
        }
        if self.controller.is_none() {
            // Only when it is needed: before that it costs nothing.
            if !self.controller_visible {
                return;
            }
            match ControllerOverlay::create() {
                Ok(c) => {
                    c.win.set_move_mode(self.moving);
                    self.controller = Some(c);
                    self.update_controller(); // gives the window its size
                }
                Err(e) => {
                    log::debug(&format!("controller overlay failed: {e:#}"));
                    self.notify(&format!("The controller overlay could not be shown: {e:#}"));
                    self.settings.controller = Controller::Off; // for this run only
                    return;
                }
            }
        }
        let (Some(c), false) = (&mut self.controller, self.moving) else { return };
        let s = &self.settings;
        let r = c.win.rect();
        let bounds = if s.only_in_rocket_league { self.foreground.game_rect() } else { None };
        let area = bounds.unwrap_or_else(main_screen);
        let saved = s.controller_x.zip(s.controller_y).filter(|p| on_screen(p.0, p.1));
        let (x, y) = saved.unwrap_or((area.left + CONTROLLER_MARGIN, area.bottom - CONTROLLER_MARGIN - (r.bottom - r.top)));
        let target = RECT { left: x, top: y, right: x + r.right - r.left, bottom: y + r.bottom - r.top };
        let (x, y) = bounds.map_or((x, y), |b| clamp_into(&target, &b));
        // While hidden the game window is unknown, so leave it where it was.
        if self.controller_visible && (x, y) != (r.left, r.top) {
            log::debug(&format!("controller placed at {x},{y}"));
            c.win.move_to(x, y);
        }
        c.show();
    }

    /// Read the controller and draw it if something changed.
    fn update_controller(&mut self) {
        let Some(c) = &mut self.controller else { return };
        let state = if self.controller_visible { self.pad.current().unwrap_or_default() } else { Default::default() };
        if let Err(e) = c.update(&self.settings, &state, self.controller_visible, self.moving) {
            log::debug(&format!("controller render failed: {e:#}"));
        }
    }

    /// The keyboard key and controller button that open the scoreboard.
    /// Auto: from Rocket League's TAInput.ini (re-read when the file changes);
    /// anything not found there falls back to the manual settings.
    fn scoreboard_binding(&mut self) -> (Option<String>, Option<PadButton>) {
        let manual_key = Some(self.settings.scoreboard_key.clone());
        let manual_button = PadButton::from_name(&self.settings.scoreboard_button);
        if self.settings.scoreboard_source == ScoreboardSource::Manual {
            return (manual_key, manual_button);
        }
        if self.binding_checked.elapsed() >= Duration::from_secs(5) {
            self.binding_checked = Instant::now();
            let mtime = rl_config::ini_modified();
            if mtime != self.binding_mtime {
                log::debug("TAInput.ini changed, reading the scoreboard binding again");
                self.binding = rl_config::read_scoreboard_binding();
                self.binding_mtime = mtime;
            }
        }
        match &self.binding {
            Some(b) => (b.key.clone().or(manual_key), b.button.or(manual_button)),
            None => (manual_key, manual_button),
        }
    }

    fn scoreboard_down(&mut self) -> bool {
        let (key, button) = self.scoreboard_binding();
        // Only these two inputs are ever looked at.
        key.and_then(|k| keys::vk_of(&k)).is_some_and(foreground::key_down)
            || button.is_some_and(|b| self.pad.is_down(b))
    }

    /// "Tab / LB" for the menu when Auto found Rocket League's binding.
    fn auto_binding_text(&self) -> Option<String> {
        let b = self.binding.as_ref()?;
        let parts: Vec<String> =
            [b.key.clone(), b.button.map(|p| p.name().to_string())].into_iter().flatten().collect();
        (!parts.is_empty()).then(|| parts.join(" / "))
    }

    /// Overlay: visibility + lines -> redraw if anything visible changed.
    fn redraw(&mut self) {
        self.game_in_front = self.foreground.game_in_front();
        self.follow_foreground();
        self.follow_controller();
        let game_in_front = self.game_in_front;
        // The scoreboard binding is only looked at in scoreboard mode, while the game is in front.
        let scoreboard_down =
            self.settings.overlay_mode == OverlayMode::Scoreboard && game_in_front && self.scoreboard_down();
        let s = &self.settings;
        let inputs = Inputs {
            mode: s.overlay_mode,
            only_in_rocket_league: s.only_in_rocket_league,
            game_in_front,
            scoreboard_down,
            // While the menu is open the overlay is shown too, as a live preview.
            moving: self.moving || self.menu.is_some(),
            user_hidden: self.user_hidden,
            hide_delay: Duration::from_millis(s.scoreboard_hide_delay_ms),
        };
        let visible = self.visibility.update(&inputs, Instant::now());

        let mut lines: Vec<(String, Rgb)> = self
            .app
            .overlay_lines()
            .into_iter()
            .filter(|(kind, _, _)| match kind {
                LineKind::Status => true,
                LineKind::Server => s.show_server_line,
                LineKind::Location => s.show_location_line,
                LineKind::Ping => s.show_ping_line,
                LineKind::Warning => s.show_warning_line,
            })
            .map(|(_, text, tone)| (text, tone_rgb(tone)))
            .collect();
        if self.moving {
            let what = if self.controller.is_some() { "drag me or the controller" } else { "drag me" };
            lines.push((format!("MOVE MODE: {what}, then press {} again", s.key_move), tone_rgb(Tone::DarkYellow)));
        }
        let alpha = if visible && !lines.is_empty() { (s.overlay_opacity * 255.0).round() as u8 } else { 0 };
        let now = Drawn { lines, alpha, backdrop: s.overlay_backdrop || self.moving, moving: self.moving };

        let dpi_changed = self.win.update_dpi();
        if !dpi_changed && !self.force_redraw && self.drawn.as_ref() == Some(&now) {
            return;
        }
        if self.drawn.as_ref().map(|d| d.alpha > 0) != Some(now.alpha > 0) {
            log::debug(&format!("overlay visible: {}", now.alpha > 0));
        }
        // Move mode always gets the backdrop: a layered window only receives the
        // mouse where its pixels are not fully transparent.
        let frame = now.moving.then_some(render::MOVE_FRAME);
        let backdrop = if now.backdrop { render::BACKDROP_ALPHA } else { 0.0 };
        if let Err(e) = self.win.render(&now.lines, backdrop, frame, None, now.alpha) {
            log::debug(&format!("overlay render failed: {e:#}"));
        }
        self.drawn = Some(now);
        self.force_redraw = false;
    }

    /// Menu: rows from the settings; redraw when they or the selection changed.
    fn redraw_menu(&mut self) {
        let auto = self.auto_binding_text();
        let in_front = self.game_in_front || !self.settings.only_in_rocket_league;
        let game_rect = self.foreground.game_rect();
        let s = &self.settings;
        let Some(m) = &mut self.menu else { return };
        let items = menu::items(s, m.page);

        // Keep the selection on a row that exists (rows come and go with the settings).
        if !items.contains(&m.selected) {
            m.selected = items[menu::next_selectable(&items, 0, 1)].clone();
        }
        let capturing = match &m.capture {
            Some(Capture::Key { slot, .. }) => Some(Item::Key(*slot)),
            Some(Capture::Pad { .. }) => Some(Item::PadButton),
            None => None,
        };
        let ctx = menu::Context { auto_binding: auto, capturing };
        let mut lines: Vec<(String, Rgb)> = items
            .iter()
            .map(|item| {
                let (text, tone) = menu::row(item, s, &ctx);
                (text, tone_rgb(tone))
            })
            .collect();
        if let Some((text, is_error)) = &m.message {
            let tone = if *is_error { Tone::Red } else { Tone::Green };
            lines.push((format!("  {text}"), tone_rgb(tone)));
        }
        // Hidden (alpha 0) while another app is in front, e.g. just after opening from the tray.
        let alpha = if in_front { 245 } else { 0 };
        let key = (lines, items.iter().position(|i| *i == m.selected).filter(|_| alpha > 0));
        if m.drawn.as_ref() != Some(&key) {
            match m.win.render(&key.0, render::MENU_BACKDROP_ALPHA, None, key.1, alpha) {
                Ok(metrics) => m.metrics = metrics,
                Err(e) => log::debug(&format!("menu render failed: {e:#}")),
            }
            m.drawn = Some(key);
        }
        if alpha == 0 {
            return;
        }
        // Keep it in the middle of the game window (or the main screen). Checked every
        // pass, because the menu's size changes with its rows and the game window can move.
        let area = game_rect.unwrap_or_else(main_screen);
        let r = m.win.rect();
        let (x, y) = centred_in(&r, &area);
        if (x, y) != (r.left, r.top) {
            m.win.move_to(x, y);
            log::debug(&format!("menu centred at {x},{y} ({}x{})", r.right - r.left, r.bottom - r.top));
        }
        if !m.shown {
            m.win.show();
            m.win.keep_on_top();
            m.shown = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Visual check of the menu (4 s): `cargo test show_sample_menu -- --ignored`
    #[test]
    #[ignore]
    fn show_sample_menu() {
        // SAFETY: as in run().
        let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let s = Settings { overlay_mode: OverlayMode::Scoreboard, ..Settings::default() };
        let items = menu::items(&s, Page::Main);
        let ctx = menu::Context { auto_binding: Some("Tab / LB".into()), capturing: None };
        let mut lines: Vec<(String, Rgb)> = items
            .iter()
            .map(|i| {
                let (t, tone) = menu::row(i, &s, &ctx);
                (t, tone_rgb(tone))
            })
            .collect();
        lines.push(("  The hide/show key is now F5.".into(), tone_rgb(Tone::Green)));
        let win = OverlayWindow::create(Kind::Menu, 300, 120, MENU_FONT_PT).unwrap();
        win.render(&lines, render::MENU_BACKDROP_ALPHA, None, Some(3), 245).unwrap();
        win.show();
        win.keep_on_top();
        let r = win.rect();
        let path = std::env::temp_dir().join("rocketping-menu-rect.txt");
        std::fs::write(path, format!("{},{},{},{}", r.left, r.top, r.right - r.left, r.bottom - r.top)).unwrap();
        std::thread::sleep(Duration::from_secs(4));
    }

    /// Runs the real loop for a few seconds and presses the hotkeys by itself: menu, next
    /// controller, binds page, move mode, quit. Needs no game and leaves the real settings
    /// alone. `cargo test overlay_walk_through -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn overlay_walk_through() {
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::System::Threading::GetCurrentThreadId;
        use windows::Win32::UI::WindowsAndMessaging::PostThreadMessageW;

        let dir = std::env::temp_dir().join("rocketping-walk-through");
        // SAFETY: only this test runs (it is ignored by default) and no thread reads it yet.
        unsafe { std::env::set_var("APPDATA", &dir) };
        let _ = std::fs::remove_file(config::config_path().unwrap());
        let s = Settings { only_in_rocket_league: false, controller: Controller::Xbox, ..Settings::default() };

        // SAFETY: plain query.
        let ui_thread = unsafe { GetCurrentThreadId() };
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(1500));
            let up_from_first_row = [ID_UP; 3]; // Close, reset position, reset hotkeys
            let hotkeys = [ID_UP; 4];
            let steps = [ID_MENU]
                .into_iter()
                .chain(up_from_first_row)
                .chain(hotkeys)
                .chain([ID_UP, ID_ENTER]) // "Controller binds..."
                .chain([ID_DOWN, ID_DOWN, ID_RIGHT, ID_ESC]) // button A: Jump -> Boost
                .chain([ID_UP, ID_UP, ID_UP, ID_UP, ID_RIGHT]) // colour: Default -> White
                .chain([ID_UP, ID_RIGHT]) // Xbox -> PS4
                .chain([ID_ESC, ID_MOVE, ID_MOVE, ID_QUIT]);
            for id in steps {
                // SAFETY: posts a message to the thread that runs the loop.
                unsafe { PostThreadMessageW(ui_thread, WM_HOTKEY, WPARAM(id as usize), LPARAM(0)) }.unwrap();
                std::thread::sleep(Duration::from_millis(120));
            }
        });

        let (ping_tx, _ping_rx) = std::sync::mpsc::channel();
        let (geo_tx, _geo_rx) = std::sync::mpsc::channel();
        let (_event_tx, event_rx) = std::sync::mpsc::channel();
        let mut app = App::new(s.clone(), ping_tx, geo_tx);
        run(&mut app, &event_rx, s.clone(), s).unwrap();

        let (saved, notes) = config::load();
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!((saved.controller, saved.controller_color), (Controller::Ps4, config::BodyColor::White));
        assert_eq!(binds::text(&saved.controller_binds, PadButton::A), "Boost");
        assert_eq!(saved.controller_x, None); // move mode without dragging
    }

    /// Visual check of the controller overlay with the connected controller (6 s):
    /// `cargo test show_controller -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn show_controller() {
        // SAFETY: as in run().
        let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let s = Settings { controller: Controller::Xbox, ..Settings::default() };
        let position = |name: &str| std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(200);
        let mut pad = PadWatch::new();
        let mut c = ControllerOverlay::create().unwrap();
        c.win.move_to(position("SHOW_X"), position("SHOW_Y"));
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(6) {
            pad.watch_sony(c.win.hwnd(), true);
            c.update(&s, &pad.current().unwrap_or_default(), true, false).unwrap();
            c.show();
            wait_for_message(controller::FRAME);
            let mut msg = MSG::default();
            // SAFETY: as in pump_messages().
            while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
                if msg.message == WM_INPUT {
                    pad.on_raw_input(msg.lParam);
                }
                // SAFETY: as above.
                unsafe { DispatchMessageW(&msg) };
            }
        }
        println!("last input: {:?}", pad.current());
    }

    /// Visual check: shows sample lines for 4 s, then move mode for 3 s.
    /// `cargo test show_sample_overlay -- --ignored`
    #[test]
    #[ignore]
    fn show_sample_overlay() {
        // SAFETY: as in run().
        let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let win = OverlayWindow::create(Kind::Overlay, 200, 200, 13).unwrap();
        let lines: Vec<(String, Rgb)> = [
            ("18.157.45.142:9026   ~830 km", Tone::White),
            ("Frankfurt, Hesse, Germany", Tone::White),
            ("18 ms   avg 18   jitter 1.9   loss 0%", Tone::Green),
            ("WARNING: ping 120 ms, recent loss 0%", Tone::Red),
        ]
        .iter()
        .map(|(t, tone)| (t.to_string(), tone_rgb(*tone)))
        .collect();
        win.render(&lines, 0.0, None, None, 242).unwrap();
        win.show();
        win.keep_on_top();
        std::thread::sleep(Duration::from_secs(4));
        let mut moving = lines.clone();
        moving.push(("MOVE MODE: drag me, then press F9 again".into(), Rgb(255, 165, 0)));
        win.render(&moving, render::BACKDROP_ALPHA, Some(render::MOVE_FRAME), None, 242).unwrap();
        std::thread::sleep(Duration::from_secs(3));
    }
}
