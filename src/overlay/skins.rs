//! The controller drawings. All measures are design units: the picture is WIDTH x HEIGHT,
//! the controller itself about 400 x 270, with room below for the texts.
//!
//! The picture has two layers: `draw_base` is everything that never changes, `draw_live`
//! adds the sticks, the pressed buttons and the texts.

use super::canvas::{Argb, Canvas, Gdiplus, Path, fade};
use crate::binds::{self, Binds};
use crate::config::Controller;
use crate::pad::{self, ALL, PadButton, PadState};

pub const WIDTH: f32 = 400.0;
pub const HEIGHT: f32 = 330.0;
const MIDDLE: f32 = WIDTH / 2.0;

type Point = (f32, f32);
type Curve = [f32; 6];

/// The right half of a shape: start point and curves (see `Path::symmetric`).
#[derive(Clone, Copy)]
struct Outline(Point, &'static [Curve]);

#[derive(Clone, Copy)]
struct Skin {
    body: Outline,
    body_colors: (Argb, Argb),
    edge: Argb,
    /// Right shoulder button and trigger; the left ones are mirrored.
    bumper: Outline,
    bumper_label: Point,
    trigger: Outline,
    trigger_label: Point,
    shoulder: Argb,
    dpad: Point,
    left_stick: Point,
    right_stick: Point,
    stick_r: f32,
    /// Middle of the four face buttons, their distance from it, and their radius.
    face: Point,
    face_gap: f32,
    face_r: f32,
    back: Point,
    start: Point,
    guide: Point,
    guide_r: f32,
    touchpad: (Argb, Argb),
    button_edge: Argb,
    /// Unpressed buttons, and the letters / symbols on them (None = in their own colour).
    button: Argb,
    symbol: Option<Argb>,
    /// Face button colours in the order A B X Y.
    face_colors: [Argb; 4],
    /// Everything else lights up in this colour.
    accent: Argb,
}

static XBOX: Skin = Skin {
    body: Outline(
        (200.0, 62.0),
        &[
            [220.0, 62.0, 238.0, 61.0, 254.0, 59.0],
            [276.0, 56.0, 304.0, 59.0, 320.0, 76.0],
            [346.0, 106.0, 372.0, 176.0, 380.0, 222.0],
            [386.0, 258.0, 360.0, 272.0, 340.0, 256.0],
            [320.0, 240.0, 306.0, 216.0, 288.0, 207.0],
            [276.0, 201.0, 262.0, 200.0, 248.0, 200.0],
            [232.0, 200.0, 216.0, 200.0, 200.0, 200.0],
        ],
    ),
    body_colors: (0xFF34_373C, 0xFF17_181B),
    edge: 0xFF5A_5E66,
    bumper: Outline(
        (240.0, 64.0),
        &[
            [240.0, 52.0, 252.0, 46.0, 270.0, 45.0],
            [298.0, 43.0, 320.0, 52.0, 334.0, 82.0],
            [336.0, 92.0, 330.0, 96.0, 320.0, 90.0],
            [290.0, 70.0, 260.0, 66.0, 240.0, 64.0],
        ],
    ),
    bumper_label: (286.0, 51.5),
    trigger: Outline(
        (266.0, 50.0),
        &[
            [264.0, 24.0, 272.0, 7.0, 290.0, 6.0],
            [310.0, 5.0, 322.0, 24.0, 326.0, 62.0],
            [306.0, 60.0, 286.0, 54.0, 266.0, 50.0],
        ],
    ),
    trigger_label: (292.0, 26.0),
    shoulder: 0xFF2A_2C31,
    dpad: (153.0, 162.0),
    left_stick: (112.0, 112.0),
    right_stick: (247.0, 162.0),
    stick_r: 27.0,
    face: (288.0, 112.0),
    face_gap: 22.0,
    face_r: 12.5,
    back: (178.0, 112.0),
    start: (222.0, 112.0),
    guide: (200.0, 84.0),
    guide_r: 11.0,
    touchpad: (0, 0), // has none
    button_edge: 0xFF4A_4D55,
    button: 0xFF0F_1012,
    symbol: None,
    face_colors: [0xFF6C_C644, 0xFFEF_4B4B, 0xFF3D_9BF0, 0xFFF7_BE2A],
    accent: 0xFF6C_C644,
};

static PS4: Skin = Skin {
    body: Outline(
        (200.0, 60.0),
        &[
            [220.0, 60.0, 240.0, 60.0, 260.0, 60.0],
            [276.0, 53.0, 308.0, 52.0, 322.0, 68.0],
            [342.0, 94.0, 366.0, 170.0, 374.0, 220.0],
            [380.0, 262.0, 352.0, 276.0, 334.0, 254.0],
            [320.0, 236.0, 312.0, 208.0, 296.0, 198.0],
            [284.0, 191.0, 268.0, 192.0, 252.0, 192.0],
            [234.0, 192.0, 218.0, 192.0, 200.0, 192.0],
        ],
    ),
    body_colors: (0xFF31_343B, 0xFF14_1518),
    edge: 0xFF55_5963,
    bumper: Outline(
        (264.0, 66.0),
        &[
            [264.0, 50.0, 272.0, 44.0, 290.0, 44.0],
            [312.0, 44.0, 326.0, 54.0, 332.0, 78.0],
            [334.0, 88.0, 326.0, 88.0, 318.0, 80.0],
            [302.0, 66.0, 282.0, 66.0, 264.0, 66.0],
        ],
    ),
    bumper_label: (295.0, 49.5),
    trigger: Outline(
        (270.0, 50.0),
        &[
            [266.0, 24.0, 274.0, 7.0, 294.0, 6.0],
            [314.0, 5.0, 326.0, 22.0, 326.0, 60.0],
            [306.0, 56.0, 288.0, 52.0, 270.0, 50.0],
        ],
    ),
    trigger_label: (296.0, 25.0),
    shoulder: 0xFF2A_2C32,
    dpad: (102.0, 112.0),
    left_stick: (150.0, 162.0),
    right_stick: (250.0, 162.0),
    stick_r: 26.0,
    face: (298.0, 112.0),
    face_gap: 22.0,
    face_r: 12.0,
    back: (139.0, 80.0),
    start: (261.0, 80.0),
    guide: (200.0, 164.0),
    guide_r: 8.0,
    touchpad: (0xFF26_282E, 0xFF1C_1E22),
    button_edge: 0xFF4A_4D55,
    button: 0xFF0E_0F12,
    symbol: None,
    face_colors: [0xFF7E_A8F0, 0xFFF0_6A72, 0xFFE0_8CC8, 0xFF3F_CFA6],
    accent: 0xFF3D_8BFF,
};

static PS5: Skin = Skin {
    body: Outline(
        (200.0, 58.0),
        &[
            [222.0, 58.0, 244.0, 58.0, 264.0, 58.0],
            [288.0, 52.0, 314.0, 56.0, 328.0, 74.0],
            [352.0, 108.0, 376.0, 178.0, 382.0, 222.0],
            [387.0, 262.0, 358.0, 276.0, 338.0, 256.0],
            [320.0, 238.0, 308.0, 212.0, 290.0, 205.0],
            [276.0, 200.0, 262.0, 200.0, 248.0, 200.0],
            [232.0, 200.0, 216.0, 200.0, 200.0, 200.0],
        ],
    ),
    body_colors: (0xFFF6_F7F9, 0xFFCD_D1D8),
    edge: 0xFFFF_FFFF,
    bumper: Outline(
        (268.0, 64.0),
        &[
            [268.0, 50.0, 276.0, 44.0, 294.0, 44.0],
            [316.0, 44.0, 332.0, 56.0, 340.0, 82.0],
            [342.0, 92.0, 334.0, 92.0, 326.0, 84.0],
            [306.0, 66.0, 286.0, 64.0, 268.0, 64.0],
        ],
    ),
    bumper_label: (299.0, 49.5),
    trigger: Outline(
        (274.0, 50.0),
        &[
            [270.0, 24.0, 280.0, 7.0, 300.0, 6.0],
            [320.0, 5.0, 332.0, 24.0, 334.0, 62.0],
            [312.0, 58.0, 294.0, 52.0, 274.0, 50.0],
        ],
    ),
    trigger_label: (302.0, 26.0),
    shoulder: 0xFF2B_2D33,
    dpad: (98.0, 112.0),
    left_stick: (150.0, 164.0),
    right_stick: (250.0, 164.0),
    stick_r: 26.0,
    face: (302.0, 112.0),
    face_gap: 22.0,
    face_r: 12.0,
    back: (134.0, 78.0),
    start: (266.0, 78.0),
    guide: (200.0, 160.0),
    guide_r: 8.0,
    touchpad: (0xFFFF_FFFF, 0xFFE3_E6EB),
    button_edge: 0xFFB4_BAC4,
    button: 0xFFE4_E7EC,
    symbol: Some(0xFF7C_828E),
    face_colors: [0xFF4C_86F0, 0xFFE8_4F5A, 0xFFD8_6CB8, 0xFF22_B08A],
    accent: 0xFF2F_80FF,
};

fn skin(controller: Controller) -> &'static Skin {
    match controller {
        Controller::Off | Controller::Xbox => &XBOX,
        Controller::Ps4 => &PS4,
        Controller::Ps5 => &PS5,
    }
}

/// `c` moved toward `other` (0.0 = c, 1.0 = other).
fn mix(c: [u8; 3], other: u8, amount: f32) -> Argb {
    let [r, g, b] = c.map(|v| (f32::from(v) + (f32::from(other) - f32::from(v)) * amount).round() as u32);
    0xFF00_0000 | (r << 16) | (g << 8) | b
}

impl Skin {
    /// The same controller with a body in this colour.
    fn colored(mut self, controller: Controller, c: [u8; 3]) -> Skin {
        const WHITE: u8 = 255;
        const BLACK: u8 = 0;
        self.body_colors = (mix(c, WHITE, 0.08), mix(c, BLACK, 0.2));
        self.edge = mix(c, WHITE, 0.4);
        // On the other two, touchpad and buttons are black whatever the body is.
        if controller == Controller::Ps5 {
            let light = u32::from(c[0]) * 3 + u32::from(c[1]) * 6 + u32::from(c[2]) > 1400;
            self.touchpad = (mix(c, WHITE, 0.25), mix(c, WHITE, 0.05));
            self.button = if light { mix(c, WHITE, 0.45) } else { mix(c, WHITE, 0.14) };
            self.button_edge = if light { mix(c, BLACK, 0.25) } else { mix(c, WHITE, 0.35) };
            self.symbol = Some(if light { mix(c, BLACK, 0.55) } else { mix(c, WHITE, 0.75) });
        }
        self
    }
}

/// The name of a button as printed on this controller.
pub fn button_name(controller: Controller, b: PadButton) -> &'static str {
    use PadButton::*;
    let playstation = matches!(controller, Controller::Ps4 | Controller::Ps5);
    match b {
        DPadUp => "D-pad up",
        DPadDown => "D-pad down",
        DPadLeft => "D-pad left",
        DPadRight => "D-pad right",
        Back if controller == Controller::Ps4 => "Share",
        Back if playstation => "Create",
        Back => "View",
        Start if playstation => "Options",
        Start => "Menu",
        _ if !playstation => b.name(),
        A => "Cross",
        B => "Circle",
        X => "Square",
        Y => "Triangle",
        LB => "L1",
        RB => "R1",
        LT => "L2",
        RT => "R2",
        LS => "L3",
        RS => "R3",
    }
}

/// What the picture shows. Coarser than the real input, so a resting stick's tiny
/// movements do not cause redraws.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct View {
    buttons: u16,
    held: u16,
    triggers: [u8; 2],
    sticks: [i8; 4],
}

impl View {
    pub fn new(s: &PadState) -> Self {
        let axis = |v: i16| (f32::from(v) / 32767.0 * 40.0).round() as i8;
        Self {
            buttons: s.buttons,
            held: ALL.iter().enumerate().filter(|(_, b)| b.is_down(s)).fold(0, |m, (i, _)| m | 1 << i),
            triggers: [s.lt, s.rt].map(|t| (f32::from(t) / 255.0 * 32.0).round() as u8),
            sticks: [axis(s.left.0), axis(s.left.1), axis(s.right.0), axis(s.right.1)],
        }
    }

    fn held(&self) -> impl Iterator<Item = PadButton> + '_ {
        ALL.into_iter().enumerate().filter(|(i, _)| self.held & (1 << i) != 0).map(|(_, b)| b)
    }
}

fn plus(center: Point, half: f32, arm: f32) -> Path {
    let (x, y) = center;
    Path::polygon(&[
        (x - arm, y - half),
        (x + arm, y - half),
        (x + arm, y - arm),
        (x + half, y - arm),
        (x + half, y + arm),
        (x + arm, y + arm),
        (x + arm, y + half),
        (x - arm, y + half),
        (x - arm, y + arm),
        (x - half, y + arm),
        (x - half, y - arm),
        (x - arm, y - arm),
    ])
}

const DPAD_HALF: f32 = 25.0;
const DPAD_ARM: f32 = 8.0;

/// One arm of the D-pad. `toward`: (0, -1) = up, (1, 0) = right, ...
fn dpad_arm(center: Point, toward: Point) -> Path {
    let (x, y) = (center.0 + toward.0 * 16.0, center.1 + toward.1 * 16.0);
    let (w, h) = if toward.0 == 0.0 { (DPAD_ARM * 2.0, 18.0) } else { (18.0, DPAD_ARM * 2.0) };
    Path::rounded(x - w / 2.0, y - h / 2.0, w, h, 2.5)
}

fn arrow(center: Point, toward: Point, size: f32) -> Path {
    let (x, y) = center;
    let (dx, dy) = toward;
    let s = size;
    Path::polygon(&[
        (x + dx * s, y + dy * s),
        (x - dx * s * 0.6 + dy * s, y - dy * s * 0.6 + dx * s),
        (x - dx * s * 0.6 - dy * s, y - dy * s * 0.6 - dx * s),
    ])
}

const DPAD: [(PadButton, Point); 4] = [
    (PadButton::DPadUp, (0.0, -1.0)),
    (PadButton::DPadDown, (0.0, 1.0)),
    (PadButton::DPadLeft, (-1.0, 0.0)),
    (PadButton::DPadRight, (1.0, 0.0)),
];

/// Face buttons in the order A B X Y: their direction from the middle of the group.
const FACE: [(PadButton, Point); 4] =
    [(PadButton::A, (0.0, 1.0)), (PadButton::B, (1.0, 0.0)), (PadButton::X, (-1.0, 0.0)), (PadButton::Y, (0.0, -1.0))];

/// The letter (Xbox) or shape (PlayStation) of a face button. `r` = radius of the button.
fn face_symbol(c: &mut Canvas, g: &Gdiplus, controller: Controller, b: PadButton, at: Point, r: f32, color: Argb) {
    let (x, y) = at;
    if controller == Controller::Xbox {
        return c.fill(&g.text(b.name(), x, y, r * 1.2, true), color);
    }
    let s = r * 0.48;
    let shape = match b {
        PadButton::A => Path::lines(&[[x - s, y - s, x + s, y + s], [x - s, y + s, x + s, y - s]]),
        PadButton::B => Path::circle(x, y, s * 1.12),
        PadButton::X => Path::rounded(x - s, y - s, 2.0 * s, 2.0 * s, 0.5),
        _ => Path::polygon(&[(x, y - s * 1.25), (x + s * 1.2, y + s * 0.8), (x - s * 1.2, y + s * 0.8)]),
    };
    c.stroke(&shape, color, r * 0.15);
}

fn shoulder(o: &Outline, left: bool) -> Path {
    Path::curves(o.0, o.1, left.then_some(MIDDLE))
}

fn mirrored(p: Point, left: bool) -> Point {
    if left { (WIDTH - p.0, p.1) } else { p }
}

fn small_button(controller: Controller, at: Point) -> Path {
    match controller {
        Controller::Ps4 | Controller::Ps5 => Path::rounded(at.0 - 3.5, at.1 - 8.0, 7.0, 16.0, 3.5),
        _ => Path::circle(at.0, at.1, 7.0),
    }
}

fn touchpad(controller: Controller) -> Option<Path> {
    match controller {
        Controller::Ps4 => Some(Path::rounded(151.0, 64.0, 98.0, 52.0, 6.0)),
        Controller::Ps5 => Some(Path::symmetric(
            (200.0, 58.0),
            &[
                [220.0, 58.0, 238.0, 58.0, 257.0, 58.0],
                [256.0, 76.0, 254.0, 92.0, 251.0, 106.0],
                [249.0, 114.0, 245.0, 117.0, 236.0, 117.0],
                [224.0, 117.0, 212.0, 117.0, 200.0, 117.0],
            ],
        )),
        _ => None,
    }
}

/// The parts that never change. `body`: another colour for the body than usual.
pub fn draw_base(c: &mut Canvas, g: &Gdiplus, controller: Controller, body: Option<[u8; 3]>) {
    let s = body.map_or(*skin(controller), |rgb| skin(controller).colored(controller, rgb));
    const OUTLINE: Argb = 0xC000_0000;

    for left in [true, false] {
        for shape in [shoulder(&s.trigger, left), shoulder(&s.bumper, left)] {
            c.fill_gradient(&shape, s.shoulder, 0xFF16_171A);
            c.stroke(&shape, 0xFF4A_4D55, 1.2);
        }
    }

    let body = Path::symmetric(s.body.0, s.body.1);
    c.stroke(&body, OUTLINE, 4.0);
    c.fill_gradient(&body, s.body_colors.0, s.body_colors.1);

    if controller == Controller::Ps5 {
        // The black middle part, cut off at the edge of the body.
        let middle = Path::symmetric(
            (200.0, 110.0),
            &[
                [218.0, 110.0, 236.0, 110.0, 250.0, 110.0],
                [262.0, 112.0, 278.0, 134.0, 284.0, 162.0],
                [288.0, 182.0, 296.0, 200.0, 306.0, 222.0],
                [270.0, 230.0, 236.0, 230.0, 200.0, 230.0],
            ],
        );
        c.clipped(Some(&body), &[], |c| c.fill_gradient(&middle, 0xFF1C_1E22, 0xFF2A_2C32));
    }
    c.stroke(&body, s.edge, 1.3);

    if let Some(pad) = touchpad(controller) {
        c.fill_gradient(&pad, s.touchpad.0, s.touchpad.1);
        if controller == Controller::Ps4 {
            c.stroke(&pad, 0xFF4A_4E58, 1.0);
            // the light bar
            c.fill(&Path::rounded(160.0, 66.5, 80.0, 2.5, 1.2), s.accent);
        } else {
            c.stroke(&pad, s.accent, 1.6);
        }
    }

    // D-pad
    let (dx, dy) = s.dpad;
    if controller == Controller::Xbox {
        c.fill(&Path::circle(dx, dy, 29.0), 0xFF1B_1C20);
        let cross = plus(s.dpad, DPAD_HALF, DPAD_ARM);
        c.fill(&cross, s.button);
        c.stroke(&cross, 0xFF4A_4D55, 1.2);
    } else {
        for (_, toward) in DPAD {
            let arm = dpad_arm(s.dpad, toward);
            c.fill(&arm, s.button);
            c.stroke(&arm, s.button_edge, 1.0);
            let at = (dx + toward.0 * 18.0, dy + toward.1 * 18.0);
            c.fill(&arrow(at, toward, 3.0), s.symbol.unwrap_or(0xFF8A_8F9A));
        }
    }

    // Face buttons
    for (i, (b, toward)) in FACE.into_iter().enumerate() {
        let at = (s.face.0 + toward.0 * s.face_gap, s.face.1 + toward.1 * s.face_gap);
        let circle = Path::circle(at.0, at.1, s.face_r);
        c.fill(&circle, s.button);
        c.stroke(&circle, s.button_edge, 1.0);
        face_symbol(c, g, controller, b, at, s.face_r, s.symbol.unwrap_or(s.face_colors[i]));
    }

    // Small buttons in the middle
    for at in [s.back, s.start] {
        let button = small_button(controller, at);
        c.fill(&button, if controller == Controller::Xbox { s.button } else { 0xFF80_8590 });
        c.stroke(&button, 0xFF4A_4D55, 1.0);
    }
    if controller == Controller::Xbox {
        // two windows / three lines
        let (x, y) = s.back;
        c.stroke(&Path::rounded(x - 3.2, y - 2.8, 4.2, 3.6, 0.3), 0xFFC8_CCD4, 0.9);
        c.stroke(&Path::rounded(x - 0.8, y - 0.8, 4.2, 3.6, 0.3), 0xFFC8_CCD4, 0.9);
        let (x, y) = s.start;
        c.stroke(&Path::lines(&[-2.4, 0.0, 2.4].map(|d| [x - 3.0, y + d, x + 3.0, y + d])), 0xFFC8_CCD4, 1.0);
    }
    let guide = Path::circle(s.guide.0, s.guide.1, s.guide_r);
    c.fill(&guide, if controller == Controller::Xbox { 0xFFE8_EAEE } else { 0xFF0B_0C0E });
    c.stroke(&guide, 0xFF6A_6E78, 1.2);

    // Stick wells
    for (x, y) in [s.left_stick, s.right_stick] {
        let well = Path::circle(x, y, s.stick_r);
        c.fill_gradient(&well, 0xFF08_080A, 0xFF1E_2024);
        c.stroke(&well, 0xFF4A_4D55, 1.3);
    }
}

/// Sticks, pressed buttons and the texts below, on top of the base.
pub fn draw_live(c: &mut Canvas, g: &Gdiplus, controller: Controller, view: &View, texts: Option<&Binds>) {
    let s = skin(controller);
    let held = |b: PadButton| view.held().any(|h| h == b);
    const LIGHT: Argb = 0xFFFF_FFFF;

    // Triggers fill from the bottom, as far as they are pulled. The bumper lies in front of
    // the trigger and the body in front of both, so those are left out.
    let body = Path::symmetric(s.body.0, s.body.1);
    for (left, trigger, bumper, amount) in
        [(true, PadButton::LT, PadButton::LB, view.triggers[0]), (false, PadButton::RT, PadButton::RB, view.triggers[1])]
    {
        let trigger_shape = shoulder(&s.trigger, left);
        let bumper_shape = shoulder(&s.bumper, left);
        if amount > 0 {
            let (top, bottom) = (5.0, 46.0);
            let y = bottom - (bottom - top) * f32::from(amount) / 32.0;
            let level = Path::polygon(&[(0.0, y), (WIDTH, y), (WIDTH, 100.0), (0.0, 100.0)]);
            c.clipped(Some(&trigger_shape), &[&bumper_shape, &body], |c| c.fill(&level, s.accent));
            c.clipped(None, &[&bumper_shape, &body], |c| c.stroke(&trigger_shape, 0xFF9A_9EA8, 1.4));
        }
        let at = mirrored(s.trigger_label, left);
        c.fill(&g.text(button_name(controller, trigger), at.0, at.1, 12.0, true), LIGHT);
        if held(bumper) {
            c.clipped(None, &[&body], |c| {
                c.fill(&bumper_shape, s.accent);
                c.stroke(&bumper_shape, LIGHT, 1.4);
            });
        }
        let at = mirrored(s.bumper_label, left);
        c.fill(&g.text(button_name(controller, bumper), at.0, at.1, 8.5, true), LIGHT);
    }

    for (b, toward) in DPAD {
        if held(b) {
            let arm = dpad_arm(s.dpad, toward);
            c.fill(&arm, s.accent);
            c.stroke(&arm, LIGHT, 1.0); // the body may have the same colour
            c.fill(&arrow((s.dpad.0 + toward.0 * 18.0, s.dpad.1 + toward.1 * 18.0), toward, 3.6), LIGHT);
        }
    }
    for (i, (b, toward)) in FACE.into_iter().enumerate() {
        if held(b) {
            let at = (s.face.0 + toward.0 * s.face_gap, s.face.1 + toward.1 * s.face_gap);
            c.fill(&Path::circle(at.0, at.1, s.face_r + 4.0), fade(s.face_colors[i], 0.35));
            c.fill(&Path::circle(at.0, at.1, s.face_r), s.face_colors[i]);
            face_symbol(c, g, controller, b, at, s.face_r, LIGHT);
        }
    }
    for (b, at) in [(PadButton::Back, s.back), (PadButton::Start, s.start)] {
        if held(b) {
            c.stroke(&small_button(controller, at), fade(s.accent, 0.4), 6.0);
            c.fill(&small_button(controller, at), s.accent);
            c.stroke(&small_button(controller, at), LIGHT, 1.0);
        }
    }
    if view.buttons & pad::GUIDE != 0 {
        c.fill(&Path::circle(s.guide.0, s.guide.1, s.guide_r), s.accent);
    }
    if view.buttons & pad::TOUCHPAD != 0
        && let Some(pad) = touchpad(controller)
    {
        c.fill(&pad, fade(s.accent, 0.7));
    }

    for (b, (x, y), sx, sy) in [
        (PadButton::LS, s.left_stick, view.sticks[0], view.sticks[1]),
        (PadButton::RS, s.right_stick, view.sticks[2], view.sticks[3]),
    ] {
        let travel = s.stick_r * 0.42;
        let (cx, cy) = (x + f32::from(sx) / 40.0 * travel, y - f32::from(sy) / 40.0 * travel);
        let r = s.stick_r * 0.74;
        let moved = i32::from(sx).pow(2) + i32::from(sy).pow(2) > 6 * 6;
        let cap = Path::circle(cx, cy, r);
        if held(b) {
            c.fill(&cap, s.accent);
        } else {
            c.fill_gradient(&cap, 0xFF4A_4D55, 0xFF24_262B);
        }
        c.stroke(&cap, if moved || held(b) { s.accent } else { 0xFF6A_6E78 }, if moved { 2.2 } else { 1.3 });
        c.stroke(&Path::circle(cx, cy, r * 0.66), if held(b) { LIGHT } else { 0xFF5C_6069 }, 1.0);
    }

    if let Some(binds) = texts {
        draw_texts(c, g, controller, view, binds);
    }
}

/// "(B) Boost   [RT] Drive": what the held buttons do, centred below the controller.
fn draw_texts(c: &mut Canvas, g: &Gdiplus, controller: Controller, view: &View, binds: &Binds) {
    const TOP: f32 = 280.0;
    const ROW: f32 = 25.0;
    const PILL: f32 = 21.0;
    const GAP: f32 = 5.0;
    let s = skin(controller);

    /// One pill with its measured widths.
    struct Pill {
        button: PadButton,
        icon_w: f32,
        width: f32,
        text: String,
    }
    let pills: Vec<Pill> = view
        .held()
        .filter(|b| !binds::text(binds, *b).is_empty())
        .map(|button| {
            let text = binds::text(binds, button).to_string();
            let round = FACE.iter().chain(&DPAD).any(|(b, _)| *b == button);
            let icon_w = if round { 15.0 } else { g.text(button_name(controller, button), 0.0, 0.0, 9.0, false).width() + 8.0 };
            let width = 3.0 + icon_w + 5.0 + g.text(&text, 0.0, 0.0, 12.0, false).width() + 8.0;
            Pill { button, icon_w, width, text }
        })
        .collect();

    // Fill two rows; more does not fit (and hardly anyone holds that many buttons).
    let mut rows: [(f32, Vec<Pill>); 2] = Default::default();
    let mut row = 0;
    for pill in pills {
        if !rows[row].1.is_empty() && rows[row].0 + GAP + pill.width > WIDTH {
            row += 1;
        }
        let Some((width, list)) = rows.get_mut(row) else { break };
        *width += pill.width + if list.is_empty() { 0.0 } else { GAP };
        list.push(pill);
    }

    for (i, (width, list)) in rows.iter().enumerate() {
        let y = TOP + ROW * i as f32;
        let cy = y + PILL / 2.0;
        let mut x = MIDDLE - width / 2.0;
        for Pill { button, icon_w, width, text } in list {
            c.fill(&Path::rounded(x, y, *width, PILL, PILL / 2.0), 0xD014_161A);
            let icon = (x + 3.0 + icon_w / 2.0, cy);
            let face = FACE.iter().position(|(b, _)| b == button);
            let arm = DPAD.iter().find(|(b, _)| b == button);
            if let Some(i) = face {
                c.fill(&Path::circle(icon.0, icon.1, 7.5), s.face_colors[i]);
                face_symbol(c, g, controller, *button, icon, 7.5, 0xFFFF_FFFF);
            } else if let Some((_, toward)) = arm {
                c.fill(&Path::circle(icon.0, icon.1, 7.5), s.accent);
                c.fill(&arrow(icon, *toward, 4.0), 0xFFFF_FFFF);
            } else {
                c.fill(&Path::rounded(x + 3.0, cy - 7.5, *icon_w, 15.0, 7.5), s.accent);
                c.fill(&g.text(button_name(controller, *button), icon.0, icon.1, 9.0, true), 0xFFFF_FFFF);
            }
            c.fill(&g.text(text, x + 3.0 + icon_w + 5.0, cy, 12.0, false), 0xFFFF_FFFF);
            x += width + GAP;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{BodyColor, Settings};

    #[test]
    fn a_resting_stick_does_not_change_the_picture() {
        let still = View::new(&PadState::default());
        assert_eq!(View::new(&PadState { left: (300, -250), rt: 2, ..PadState::default() }), still);
        assert_ne!(View::new(&PadState { left: (9000, 0), ..PadState::default() }), still);
        assert_ne!(View::new(&PadState { rt: 60, ..PadState::default() }), still);
        let v = View::new(&PadState { buttons: pad::A | pad::RB, rt: 255, ..PadState::default() });
        assert_eq!(v.held().collect::<Vec<_>>(), [PadButton::A, PadButton::RB, PadButton::RT]);
    }

    /// The same for the body colours.
    #[test]
    #[ignore]
    fn controller_colors() {
        let g = Gdiplus::start().unwrap();
        let held = PadState { buttons: pad::A | pad::UP | pad::START | pad::RB, lt: 160, ..PadState::default() };
        for controller in [Controller::Xbox, Controller::Ps4, Controller::Ps5] {
            for color in [BodyColor::White, BodyColor::Black, BodyColor::Red, BodyColor::Yellow, BodyColor::Blue, BodyColor::Custom] {
                let rgb = Settings { controller_color: color, ..Settings::default() }.controller_rgb();
                let mut c = Canvas::new(WIDTH as i32, HEIGHT as i32, 1.0).unwrap();
                draw_base(&mut c, &g, controller, rgb);
                draw_live(&mut c, &g, controller, &View::new(&held), Some(&binds::defaults()));
                c.save_png(&std::env::temp_dir().join(format!("rocketping-color-{controller:?}-{color:?}.png")));
            }
        }
    }

    /// Draws every controller, idle and in use, into PNG files in the temp folder:
    /// `cargo test controller_pictures -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn controller_pictures() {
        let g = Gdiplus::start().unwrap();
        let scale = 1.6;
        let binds = binds::defaults();
        let turning = PadState { buttons: pad::B | pad::X, rt: 255, left: (30000, 9000), ..PadState::default() };
        let everything = PadState { buttons: 0xFFFF, lt: 255, rt: 120, left: (-32768, 0), right: (0, 32767) };
        for controller in [Controller::Xbox, Controller::Ps4, Controller::Ps5] {
            for (name, state) in [("idle", PadState::default()), ("playing", turning), ("all", everything)] {
                let mut c = Canvas::new((WIDTH * scale) as i32, (HEIGHT * scale) as i32, scale).unwrap();
                draw_base(&mut c, &g, controller, None);
                let start = std::time::Instant::now();
                draw_live(&mut c, &g, controller, &View::new(&state), Some(&binds));
                let time = start.elapsed();
                let path = std::env::temp_dir().join(format!("rocketping-{controller:?}-{name}.png"));
                c.save_png(&path);
                println!("{} (live layer: {time:?})", path.display());
            }
        }
    }
}
