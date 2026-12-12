//! Should the overlay be visible right now? (pure, unit tested)

use std::time::{Duration, Instant};

use crate::config::OverlayMode;

/// Everything the decision depends on, sampled a few times per second.
#[derive(Debug, Clone, Copy)]
pub struct Inputs {
    pub mode: OverlayMode,
    pub only_in_rocket_league: bool,
    /// RocketLeague.exe owns the foreground window.
    pub game_in_front: bool,
    /// The scoreboard key is held down (only sampled in scoreboard mode).
    pub scoreboard_down: bool,
    /// Move mode (F9) is active.
    pub moving: bool,
    /// Hidden with the hide key or the tray menu.
    pub user_hidden: bool,
    pub hide_delay: Duration,
}

/// A quick tap of the scoreboard key still shows the overlay this long, so it can be read.
const MIN_SHOWN: Duration = Duration::from_millis(400);

/// Remembers the last press of the scoreboard key: when it began and was last seen down.
#[derive(Debug, Default)]
pub struct Visibility {
    held: bool,
    pressed_at: Option<Instant>,
    last_down: Option<Instant>,
}

impl Visibility {
    pub fn update(&mut self, i: &Inputs, now: Instant) -> bool {
        // "Only inside Rocket League" comes first: then nothing shows outside the game.
        if i.only_in_rocket_league && !i.game_in_front {
            *self = Self::default();
            return false;
        }
        // Move mode shows the overlay whatever the mode, so it can be placed.
        if i.moving {
            return true;
        }
        if i.user_hidden {
            return false;
        }
        match i.mode {
            OverlayMode::Always => i.game_in_front || !i.only_in_rocket_league,
            // The scoreboard is a game thing: only while the game is in front.
            OverlayMode::Scoreboard => {
                if !i.game_in_front {
                    *self = Self::default();
                    return false;
                }
                if i.scoreboard_down {
                    if !self.held {
                        self.pressed_at = Some(now);
                    }
                    self.held = true;
                    self.last_down = Some(now);
                    return true;
                }
                self.held = false;
                let within = |since: Option<Instant>, limit| since.is_some_and(|t| now.duration_since(t) < limit);
                within(self.last_down, i.hide_delay) || within(self.pressed_at, MIN_SHOWN)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inputs(mode: OverlayMode) -> Inputs {
        Inputs {
            mode,
            only_in_rocket_league: true,
            game_in_front: true,
            scoreboard_down: false,
            moving: false,
            user_hidden: false,
            hide_delay: Duration::from_millis(300),
        }
    }

    #[test]
    fn always_mode() {
        let mut v = Visibility::default();
        let now = Instant::now();
        let mut i = inputs(OverlayMode::Always);
        assert!(v.update(&i, now));
        i.game_in_front = false;
        assert!(!v.update(&i, now)); // only inside Rocket League
        i.only_in_rocket_league = false;
        assert!(v.update(&i, now)); // everywhere
        i.user_hidden = true;
        assert!(!v.update(&i, now));
    }

    #[test]
    fn scoreboard_mode_with_delay() {
        let mut v = Visibility::default();
        let t0 = Instant::now();
        let mut i = inputs(OverlayMode::Scoreboard);
        assert!(!v.update(&i, t0)); // key not held
        i.scoreboard_down = true;
        assert!(v.update(&i, t0));
        let released = t0 + Duration::from_secs(1);
        assert!(v.update(&i, released));
        i.scoreboard_down = false;
        assert!(v.update(&i, released + Duration::from_millis(200))); // within the delay
        assert!(!v.update(&i, released + Duration::from_millis(350))); // delay over
    }

    #[test]
    fn a_tap_stays_readable_but_a_long_press_hides_at_once() {
        let mut v = Visibility::default();
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        let mut i = inputs(OverlayMode::Scoreboard);
        i.hide_delay = Duration::ZERO;
        for (down, ms, visible) in [
            (true, 0, true), // tap
            (false, 80, true),
            (false, 390, true),
            (false, 410, false),
            (true, 1000, true), // long press
            (true, 2000, true),
            (false, 2040, false),
            (true, 3000, true), // a second tap starts the time again
            (false, 3080, true),
            (true, 3300, true),
            (false, 3380, true),
            (false, 3600, true),
            (false, 3710, false),
        ] {
            i.scoreboard_down = down;
            assert_eq!(v.update(&i, at(ms)), visible, "at {ms} ms");
        }
    }

    #[test]
    fn scoreboard_mode_needs_the_game_in_front() {
        let mut v = Visibility::default();
        let t0 = Instant::now();
        let mut i = inputs(OverlayMode::Scoreboard);
        i.scoreboard_down = true;
        i.game_in_front = false;
        assert!(!v.update(&i, t0));
        // even with "only inside Rocket League" off
        i.only_in_rocket_league = false;
        assert!(!v.update(&i, t0));
        // leaving the game cancels the hide delay
        i.game_in_front = true;
        assert!(v.update(&i, t0));
        i.scoreboard_down = false;
        i.game_in_front = false;
        assert!(!v.update(&i, t0 + Duration::from_millis(50)));
    }

    #[test]
    fn move_mode_visible_in_every_mode_but_only_inside_the_game() {
        let mut v = Visibility::default();
        let now = Instant::now();
        for mode in [OverlayMode::Always, OverlayMode::Scoreboard] {
            let mut i = inputs(mode);
            i.moving = true;
            i.user_hidden = true;
            assert!(v.update(&i, now)); // no scoreboard key needed, F7-hidden is overridden
            i.game_in_front = false;
            assert!(!v.update(&i, now)); // another app in front: nothing shows
            i.only_in_rocket_league = false;
            assert!(v.update(&i, now)); // unless the option is off
        }
    }
}
