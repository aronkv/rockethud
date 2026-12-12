//! Is Rocket League the active (foreground) window? And is the scoreboard key held?
//!
//! Both are plain read-only queries to Windows: which process owns the foreground
//! window, and the up/down state of ONE configured key. Nothing is sent to the game,
//! nothing is hooked, no other keys are read or logged.

use windows::Win32::Foundation::{BOOL, HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GetClientRect, GetForegroundWindow, GetWindow, GetWindowThreadProcessId, IsWindowVisible,
    SetForegroundWindow,
};

use crate::{log, ports};

pub struct ForegroundWatch {
    game_pids: Vec<u32>,
    /// The last foreground process that was not the game.
    other_pid: u32,
    last: Option<bool>,
    /// The game's client area (where it draws) in screen coordinates, while in front.
    game_rect: Option<RECT>,
}

impl ForegroundWatch {
    pub fn new() -> Self {
        Self { game_pids: Vec::new(), other_pid: 0, last: None, game_rect: None }
    }

    pub fn game_in_front(&mut self) -> bool {
        // SAFETY: read-only queries; pid and the rectangle are local out-parameters.
        let (pid, rect) = unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.0.is_null() {
                (0, None)
            } else {
                let mut pid = 0u32;
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
                let mut r = RECT::default();
                let mut top_left = POINT::default();
                let ok = GetClientRect(hwnd, &mut r).is_ok() && ClientToScreen(hwnd, &mut top_left).as_bool();
                let rect = ok.then(|| RECT {
                    left: top_left.x,
                    top: top_left.y,
                    right: top_left.x + r.right,
                    bottom: top_left.y + r.bottom,
                });
                (pid, rect)
            }
        };
        // Listing all processes is slow, so only do it when an unknown one is in front.
        if pid != 0 && pid != self.other_pid && !self.game_pids.contains(&pid) {
            self.game_pids = ports::game_pids();
            self.other_pid = if self.game_pids.contains(&pid) { 0 } else { pid };
        }
        let in_front = pid != 0 && self.game_pids.contains(&pid);
        let rect = rect.filter(|_| in_front);
        if rect != self.game_rect && in_front {
            log::debug(&format!("Rocket League window area: {rect:?}"));
        }
        self.game_rect = rect;
        if self.last != Some(in_front) {
            log::debug(&format!("Rocket League in the foreground: {in_front}"));
            self.last = Some(in_front);
        }
        in_front
    }

    /// The game window's client area while the game is in front.
    pub fn game_rect(&self) -> Option<RECT> {
        self.game_rect
    }
}

/// Is this one key held down right now? (Only the configured scoreboard key is ever asked.)
pub fn key_down(vk: u32) -> bool {
    // SAFETY: read-only query. The high bit (negative value) means "down now".
    unsafe { GetAsyncKeyState(vk as i32) < 0 }
}

/// All keys held right now. Used ONLY while the menu shows "press a key..." for
/// rebinding, to see which key the user picks; nothing is stored or logged.
/// Left/right mouse buttons are skipped (they are for clicking the menu), and so
/// are the left/right variants of Shift/Ctrl/Alt (the plain codes cover them).
pub fn keys_down() -> Vec<u32> {
    (0x03..=0xFEu32)
        .filter(|vk| !(0xA0..=0xA5).contains(vk) && !matches!(vk, 0x5B | 0x5C))
        .filter(|&vk| key_down(vk))
        .collect()
}

/// The main window of Rocket League (visible, top-level), to bring it to the front
/// when the menu is opened from the tray. Only the window is activated; nothing is
/// sent to the game.
pub fn find_game_window() -> Option<HWND> {
    struct Search {
        pids: Vec<u32>,
        found: Option<HWND>,
    }
    extern "system" fn each(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: lparam is the &mut Search passed to EnumWindows below, alive during the call.
        let search = unsafe { &mut *(lparam.0 as *mut Search) };
        let mut pid = 0u32;
        // SAFETY: read-only queries on a window handle given to us by EnumWindows.
        let candidate = unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            IsWindowVisible(hwnd).as_bool() && GetWindow(hwnd, GW_OWNER).is_err()
        };
        if candidate && search.pids.contains(&pid) {
            search.found = Some(hwnd);
            return BOOL(0); // stop
        }
        BOOL(1)
    }
    let mut search = Search { pids: ports::game_pids(), found: None };
    // SAFETY: the callback only uses `search` while EnumWindows runs.
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&mut search as *mut Search as isize)) };
    search.found
}

pub fn bring_to_front(hwnd: HWND) -> bool {
    // SAFETY: plain window activation; allowed right after the user used our tray menu.
    unsafe { SetForegroundWindow(hwnd).as_bool() }
}
