//! What each controller button does in Rocket League, for the controller overlay (pure).
//!
//! The defaults are the game's own (GamepadBindings in TAInput.ini). Bindings changed in
//! the game are stored encrypted and not read, so those are set in our menu.

use std::collections::BTreeMap;

use crate::pad::PadButton;

/// Button -> text shown while it is held. Buttons without an entry show nothing.
pub type Binds = BTreeMap<PadButton, String>;

/// The choices in the menu; "" = show nothing. config.toml may contain any other text.
const ACTIONS: [&str; 20] = [
    "",
    "Drive",
    "Reverse",
    "Jump",
    "Boost",
    "Powerslide",
    "Air roll",
    "Powerslide + Air roll",
    "Air roll left",
    "Air roll right",
    "Ball cam",
    "Rear view",
    "Free look",
    "Scoreboard",
    "Use item",
    "Quick chat",
    "Voice chat",
    "Reset shot",
    "Menu",
    "Skip replay",
];

/// Longer texts (from a hand-edited file) would not fit.
const MAX_LEN: usize = 24;

pub fn defaults() -> Binds {
    [
        (PadButton::RT, "Drive"),
        (PadButton::LT, "Reverse"),
        (PadButton::A, "Jump"),
        (PadButton::B, "Boost"),
        (PadButton::X, "Powerslide"),
        (PadButton::Y, "Ball cam"),
        (PadButton::LB, "Scoreboard"),
        (PadButton::RB, "Reset shot"),
        (PadButton::LS, "Voice chat"),
        (PadButton::RS, "Rear view"),
        (PadButton::Start, "Menu"),
        (PadButton::DPadUp, "Quick chat"),
        (PadButton::DPadDown, "Quick chat"),
        (PadButton::DPadLeft, "Quick chat"),
        (PadButton::DPadRight, "Quick chat"),
    ]
    .into_iter()
    .map(|(b, text)| (b, text.to_string()))
    .collect()
}

pub fn text(binds: &Binds, button: PadButton) -> &str {
    binds.get(&button).map_or("", String::as_str)
}

/// The next (`dir` = 1) or previous (-1) choice for a button.
pub fn cycle(binds: &mut Binds, button: PadButton, dir: i32) {
    let n = ACTIONS.len() as i32;
    let now = text(binds, button);
    // A text that is not in the list counts as "nothing".
    let i = ACTIONS.iter().position(|a| *a == now).unwrap_or(0) as i32;
    let next = ACTIONS[(i + dir).rem_euclid(n) as usize];
    // "" is stored too: a missing entry and an empty one mean the same.
    binds.insert(button, next.to_string());
}

/// Cut texts that are too long for the overlay.
pub fn sanitize(binds: &mut Binds) {
    for text in binds.values_mut() {
        *text = text.chars().take(MAX_LEN).collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cycling_goes_through_every_action_and_back() {
        let mut b = defaults();
        for _ in 0..ACTIONS.len() {
            cycle(&mut b, PadButton::A, 1);
        }
        assert_eq!(text(&b, PadButton::A), "Jump");
        cycle(&mut b, PadButton::A, -1);
        assert_eq!(text(&b, PadButton::A), "Reverse");
        assert_eq!(text(&b, PadButton::Back), ""); // no default
        cycle(&mut b, PadButton::Back, 1);
        assert_eq!(text(&b, PadButton::Back), "Drive");
        b.insert(PadButton::Y, "my own text".into());
        cycle(&mut b, PadButton::Y, 1);
        assert_eq!(text(&b, PadButton::Y), "Drive");
    }

    #[test]
    fn defaults_are_choices_and_long_texts_are_cut() {
        assert!(defaults().values().all(|t| ACTIONS.contains(&t.as_str())));
        assert!(ACTIONS.iter().all(|a| a.len() <= MAX_LEN));
        let mut b = Binds::from([(PadButton::A, "é".repeat(40))]);
        sanitize(&mut b);
        assert_eq!(text(&b, PadButton::A).chars().count(), MAX_LEN);
    }
}
