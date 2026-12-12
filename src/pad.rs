//! Controller buttons via XInput (read-only).
//!
//! XInput is the Windows API for Xbox-style controllers. Reading the pad state does
//! not change anything for the game: several programs can read the same controller.
//! What works:
//! - Xbox 360 / One / Series controllers (wired, wireless adapter, Bluetooth): yes.
//! - Controllers that a driver turns into a virtual Xbox pad (e.g. DS4Windows for
//!   PlayStation pads): yes, through that virtual pad.
//! - PlayStation, Switch and other controllers used directly or through Steam Input:
//!   no. Steam Input's virtual pad exists only inside the game it serves, so other
//!   programs cannot see it.

use std::time::{Duration, Instant};

use windows::Win32::UI::Input::XboxController::{XINPUT_STATE, XInputGetState};

use crate::log;

/// A controller button, named like on an Xbox pad.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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

const ALL: [PadButton; 16] = [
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

    /// Is this button pressed in a raw XInput state (buttons bit mask + triggers)?
    pub fn is_down(self, buttons: u16, left_trigger: u8, right_trigger: u8) -> bool {
        let mask: u16 = match self {
            // Bit values from XInput.h (XINPUT_GAMEPAD_*).
            PadButton::DPadUp => 0x0001,
            PadButton::DPadDown => 0x0002,
            PadButton::DPadLeft => 0x0004,
            PadButton::DPadRight => 0x0008,
            PadButton::Start => 0x0010,
            PadButton::Back => 0x0020,
            PadButton::LS => 0x0040,
            PadButton::RS => 0x0080,
            PadButton::LB => 0x0100,
            PadButton::RB => 0x0200,
            PadButton::A => 0x1000,
            PadButton::B => 0x2000,
            PadButton::X => 0x4000,
            PadButton::Y => 0x8000,
            PadButton::LT => return left_trigger > TRIGGER_THRESHOLD,
            PadButton::RT => return right_trigger > TRIGGER_THRESHOLD,
        };
        buttons & mask != 0
    }
}

/// Polls the connected controllers.
pub struct PadWatch {
    connected: [bool; 4],
    scanned: Option<Instant>,
}

impl PadWatch {
    pub fn new() -> Self {
        Self { connected: [false; 4], scanned: None }
    }

    fn state(slot: u32) -> Option<XINPUT_STATE> {
        let mut st = XINPUT_STATE::default();
        // SAFETY: read-only query into a local struct. 0 = ERROR_SUCCESS.
        (unsafe { XInputGetState(slot, &mut st) } == 0).then_some(st)
    }

    /// Asking an empty slot is slow (it can take milliseconds), so find out which of
    /// the 4 slots have a controller only every 2 seconds.
    fn rescan(&mut self) {
        if self.scanned.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
            return;
        }
        let now: [bool; 4] = std::array::from_fn(|i| Self::state(i as u32).is_some());
        if now != self.connected {
            log::debug(&format!("XInput controllers connected (slots 0-3): {now:?}"));
        }
        self.connected = now;
        self.scanned = Some(Instant::now());
    }

    /// All buttons held on any connected controller. Used only while the menu waits
    /// for "press a button..." (rebinding).
    pub fn buttons_down(&mut self) -> Vec<PadButton> {
        ALL.into_iter().filter(|b| self.is_down(*b)).collect()
    }

    /// Is `button` held on any connected controller?
    pub fn is_down(&mut self, button: PadButton) -> bool {
        self.rescan();
        (0..4u32).filter(|i| self.connected[*i as usize]).any(|i| {
            Self::state(i).is_some_and(|st| {
                let g = st.Gamepad;
                button.is_down(g.wButtons.0, g.bLeftTrigger, g.bRightTrigger)
            })
        })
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
        assert!(PadButton::LB.is_down(0x0100, 0, 0));
        assert!(!PadButton::LB.is_down(0x0200, 0, 0));
        assert!(PadButton::LT.is_down(0, 200, 0));
        assert!(!PadButton::LT.is_down(0, 10, 0));
        assert!(PadButton::Y.is_down(0x8000, 0, 0));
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
