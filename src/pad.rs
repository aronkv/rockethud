//! Controller input (read-only): Xbox-style pads via XInput, PlayStation pads via sony.rs.
//!
//! XInput is the Windows API for Xbox-style controllers. Reading the pad state does
//! not change anything for the game: several programs can read the same controller.
//! What works:
//! - Xbox 360 / One / Series controllers (wired, wireless adapter, Bluetooth): yes.
//! - Controllers that a driver turns into a virtual Xbox pad (e.g. DS4Windows for
//!   PlayStation pads): yes, through that virtual pad.
//! - DualShock 4 and DualSense used directly: not through XInput, see sony.rs.
//! - Switch and other controllers used directly or through Steam Input: no. Steam
//!   Input's virtual pad exists only inside the game it serves, so other programs
//!   cannot see it.

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::UI::Input::XboxController::{XINPUT_STATE, XInputGetState};

use crate::log;
use crate::sony::SonyWatch;

// Button bits, from XInput.h (XINPUT_GAMEPAD_*). XInput does not use the last two.
pub const UP: u16 = 0x0001;
pub const DOWN: u16 = 0x0002;
pub const LEFT: u16 = 0x0004;
pub const RIGHT: u16 = 0x0008;
pub const START: u16 = 0x0010;
pub const BACK: u16 = 0x0020;
pub const LS: u16 = 0x0040;
pub const RS: u16 = 0x0080;
pub const LB: u16 = 0x0100;
pub const RB: u16 = 0x0200;
pub const A: u16 = 0x1000;
pub const B: u16 = 0x2000;
pub const X: u16 = 0x4000;
pub const Y: u16 = 0x8000;
/// The PS button.
pub const GUIDE: u16 = 0x0400;
/// The PlayStation touchpad, pressed down.
pub const TOUCHPAD: u16 = 0x0800;

/// What a controller reports, in XInput's units.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PadState {
    /// The button bits above.
    pub buttons: u16,
    pub lt: u8,
    pub rt: u8,
    /// Sticks: (x, y), right and up are positive.
    pub left: (i16, i16),
    pub right: (i16, i16),
}

impl PadState {
    /// Is the player touching this controller? (Resting sticks are never exactly 0.)
    fn in_use(&self) -> bool {
        const RESTING: u16 = 8000;
        self.buttons != 0
            || self.lt.max(self.rt) > TRIGGER_THRESHOLD
            || [self.left.0, self.left.1, self.right.0, self.right.1].iter().any(|v| v.unsigned_abs() > RESTING)
    }
}

/// A controller button, named like on an Xbox pad.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum PadButton {
    A,
    B,
    X,
    Y,
    LB,
    RB,
    LT,
    RT,
    Back,
    Start,
    LS,
    RS,
    DPadUp,
    DPadDown,
    DPadLeft,
    DPadRight,
}

pub const ALL: [PadButton; 16] = [
    PadButton::A,
    PadButton::B,
    PadButton::X,
    PadButton::Y,
    PadButton::LB,
    PadButton::RB,
    PadButton::LT,
    PadButton::RT,
    PadButton::Back,
    PadButton::Start,
    PadButton::LS,
    PadButton::RS,
    PadButton::DPadUp,
    PadButton::DPadDown,
    PadButton::DPadLeft,
    PadButton::DPadRight,
];

/// Triggers are analogue (0..255); this is XInput's own "pressed" threshold.
const TRIGGER_THRESHOLD: u8 = 30;

impl PadButton {
    pub fn name(self) -> &'static str {
        match self {
            PadButton::A => "A",
            PadButton::B => "B",
            PadButton::X => "X",
            PadButton::Y => "Y",
            PadButton::LB => "LB",
            PadButton::RB => "RB",
            PadButton::LT => "LT",
            PadButton::RT => "RT",
            PadButton::Back => "Back",
            PadButton::Start => "Start",
            PadButton::LS => "LS",
            PadButton::RS => "RS",
            PadButton::DPadUp => "DPadUp",
            PadButton::DPadDown => "DPadDown",
            PadButton::DPadLeft => "DPadLeft",
            PadButton::DPadRight => "DPadRight",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        ALL.into_iter().find(|b| b.name().eq_ignore_ascii_case(name.trim()))
    }

    pub fn is_down(self, state: &PadState) -> bool {
        let mask = match self {
            PadButton::DPadUp => UP,
            PadButton::DPadDown => DOWN,
            PadButton::DPadLeft => LEFT,
            PadButton::DPadRight => RIGHT,
            PadButton::Start => START,
            PadButton::Back => BACK,
            PadButton::LS => LS,
            PadButton::RS => RS,
            PadButton::LB => LB,
            PadButton::RB => RB,
            PadButton::A => A,
            PadButton::B => B,
            PadButton::X => X,
            PadButton::Y => Y,
            PadButton::LT => return state.lt > TRIGGER_THRESHOLD,
            PadButton::RT => return state.rt > TRIGGER_THRESHOLD,
        };
        state.buttons & mask != 0
    }
}

/// Number of XInput slots; PlayStation input comes after them in `PadWatch::states`.
const SLOTS: usize = 4;

/// Polls the connected controllers.
pub struct PadWatch {
    connected: [bool; SLOTS],
    scanned: Option<Instant>,
    sony: SonyWatch,
    /// Index (see `states`) of the controller that was used last.
    active: usize,
}

impl PadWatch {
    pub fn new() -> Self {
        Self { connected: [false; SLOTS], scanned: None, sony: SonyWatch::default(), active: 0 }
    }

    /// Follow PlayStation controllers too (their input arrives as messages to `hwnd`).
    pub fn watch_sony(&mut self, hwnd: HWND, wanted: bool) {
        self.sony.update(hwnd, wanted);
    }

    /// Handle WM_INPUT.
    pub fn on_raw_input(&mut self, lparam: LPARAM) {
        self.sony.on_input(lparam);
    }

    fn slot_state(slot: usize) -> Option<PadState> {
        let mut st = XINPUT_STATE::default();
        // SAFETY: read-only query into a local struct. 0 = ERROR_SUCCESS.
        if unsafe { XInputGetState(slot as u32, &mut st) } != 0 {
            return None;
        }
        let g = st.Gamepad;
        Some(PadState {
            buttons: g.wButtons.0,
            lt: g.bLeftTrigger,
            rt: g.bRightTrigger,
            left: (g.sThumbLX, g.sThumbLY),
            right: (g.sThumbRX, g.sThumbRY),
        })
    }

    /// Asking an empty slot is slow (it can take milliseconds), so find out which of
    /// the 4 slots have a controller only every 2 seconds.
    fn rescan(&mut self) {
        if self.scanned.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
            return;
        }
        let now: [bool; SLOTS] = std::array::from_fn(|i| Self::slot_state(i).is_some());
        if now != self.connected {
            log::debug(&format!("XInput controllers connected (slots 0-3): {now:?}"));
        }
        self.connected = now;
        self.scanned = Some(Instant::now());
    }

    /// The state of every connected controller: the XInput slots, then PlayStation.
    fn states(&mut self) -> [Option<PadState>; SLOTS + 1] {
        self.rescan();
        std::array::from_fn(|i| {
            if i == SLOTS {
                self.sony.state()
            } else if self.connected[i] {
                Self::slot_state(i)
            } else {
                None
            }
        })
    }

    /// The controller being played with (the one used last), if any is connected.
    pub fn current(&mut self) -> Option<PadState> {
        let states = self.states();
        self.active = pick_active(&states, self.active);
        states[self.active]
    }

    /// All buttons held on any connected controller. Used only while the menu waits
    /// for "press a button..." (rebinding).
    pub fn buttons_down(&mut self) -> Vec<PadButton> {
        let states = self.states();
        ALL.into_iter().filter(|b| states.iter().flatten().any(|s| b.is_down(s))).collect()
    }

    /// Is `button` held on any connected controller?
    pub fn is_down(&mut self, button: PadButton) -> bool {
        self.states().iter().flatten().any(|s| button.is_down(s))
    }
}

/// Stay with the active controller until it is unplugged, or left alone while another
/// one is used.
fn pick_active(states: &[Option<PadState>], active: usize) -> usize {
    let in_use = |s: &Option<PadState>| s.is_some_and(|s| s.in_use());
    if in_use(&states[active]) {
        return active;
    }
    let other = states.iter().position(in_use);
    match states[active] {
        Some(_) => other.unwrap_or(active),
        None => other.or_else(|| states.iter().position(Option::is_some)).unwrap_or(active),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip() {
        for b in ALL {
            assert_eq!(PadButton::from_name(b.name()), Some(b));
        }
        assert_eq!(PadButton::from_name("lb"), Some(PadButton::LB));
        assert_eq!(PadButton::from_name("Z"), None);
    }

    #[test]
    fn button_bits() {
        let state = |buttons, lt| PadState { buttons, lt, ..PadState::default() };
        assert!(PadButton::LB.is_down(&state(0x0100, 0)));
        assert!(!PadButton::LB.is_down(&state(0x0200, 0)));
        assert!(PadButton::LT.is_down(&state(0, 200)));
        assert!(!PadButton::LT.is_down(&state(0, 10)));
        assert!(PadButton::Y.is_down(&state(0x8000, 0)));
    }

    #[test]
    fn the_controller_in_use_is_active() {
        let idle = Some(PadState { left: (900, -1200), ..PadState::default() }); // stick drift
        let used = Some(PadState { buttons: A, ..PadState::default() });
        assert_eq!(pick_active(&[idle, None, idle], 0), 0);
        assert_eq!(pick_active(&[idle, None, used], 0), 2); // the other one is used
        assert_eq!(pick_active(&[used, None, used], 2), 2); // both: no jumping around
        assert_eq!(pick_active(&[idle, None, idle], 2), 2); // stays after the last press
        assert_eq!(pick_active(&[None, idle, None], 0), 1); // unplugged
        assert_eq!(pick_active(&[None, None, None], 1), 1);
    }
}

#[cfg(test)]
mod live_tests {
    /// Which XInput slots have a controller, and is LB held: `cargo test xinput_slots -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn xinput_slots() {
        let mut w = super::PadWatch::new();
        let lb = w.is_down(super::PadButton::LB);
        println!("connected: {:?}, LB down: {lb}", w.connected);
    }
}
