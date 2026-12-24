//! The controller overlay: a second click-through window that shows the controller, what
//! is pressed on it and what that does in the game.

use std::time::{Duration, Instant};

use anyhow::Result;

use super::canvas::{Canvas, Gdiplus, Path};
use super::skins::{self, HEIGHT, View, WIDTH};
use super::window::{Kind, OverlayWindow};
use crate::config::{Controller, Settings};
use crate::pad::PadState;

/// Shortest time between two pictures. Windows usually rounds the wait up to its 15.6 ms
/// timer, which makes about 64 pictures per second.
pub const FRAME: Duration = Duration::from_millis(8);

/// Pixels per design unit at 100% size and 96 DPI: the controller is about 300 pixels wide.
const SCALE: f32 = 0.75;

/// What the bitmap was made for: controller, body colour, size in percent, DPI.
type Format = (Controller, Option<[u8; 3]>, u32, u32);

struct Picture {
    format: Format,
    canvas: Canvas,
    /// The pixels of the part that never changes.
    base: Vec<u32>,
}

pub struct ControllerOverlay {
    pub win: OverlayWindow,
    picture: Option<Picture>,
    /// After `picture`: fields are dropped in this order, and GDI+ must go last.
    gdiplus: Gdiplus,
    drawn: Option<(View, u8, bool)>,
    drawn_at: Option<Instant>,
    shown: bool,
}

impl ControllerOverlay {
    pub fn create() -> Result<Self> {
        let gdiplus = Gdiplus::start()?;
        let win = OverlayWindow::create(Kind::Overlay, 0, 0, 10)?;
        Ok(Self { win, picture: None, gdiplus, drawn: None, drawn_at: None, shown: false })
    }

    /// Show the window, once it has its size and place.
    pub fn show(&mut self) {
        if !self.shown {
            self.win.show();
            self.win.keep_on_top();
            self.shown = true;
        }
    }

    /// The settings changed: draw again even if the input did not.
    pub fn invalidate(&mut self) {
        self.drawn = None;
    }

    /// Redraw if something visible changed.
    pub fn update(&mut self, s: &Settings, pad: &PadState, visible: bool, moving: bool) -> Result<()> {
        if visible && self.drawn_at.is_some_and(|t| t.elapsed() < FRAME) {
            return Ok(());
        }
        let alpha = if visible { (s.controller_opacity * 255.0).round() as u8 } else { 0 };
        let now = (View::new(pad), alpha, moving);
        self.win.update_dpi();
        let format = (s.controller, s.controller_rgb(), s.controller_size, self.win.dpi());
        let same_format = self.picture.as_ref().is_some_and(|p| p.format == format);
        if same_format && self.drawn == Some(now) {
            return Ok(());
        }
        if !same_format {
            self.picture = None;
        }
        let picture = match &mut self.picture {
            Some(p) => p,
            none => none.insert(new_picture(&self.gdiplus, format)?),
        };
        let c = &mut picture.canvas;
        if alpha > 0 {
            c.pixels().copy_from_slice(&picture.base);
            if moving {
                // A layered window only receives the mouse where it is not fully transparent.
                let area = Path::rounded(1.0, 1.0, WIDTH - 2.0, HEIGHT - 2.0, 8.0);
                c.fill(&area, 0x5000_0000);
                c.stroke(&area, 0xFFFF_4500, 2.0);
            }
            let texts = s.controller_show_binds.then_some(&s.controller_binds);
            skins::draw_live(c, &self.gdiplus, s.controller, &now.0, texts);
            c.pixels(); // finish drawing before Windows reads the bitmap
        }
        self.win.present(c.dc(), c.width, c.height, alpha)?;
        self.drawn = Some(now);
        self.drawn_at = Some(Instant::now());
        Ok(())
    }
}

fn new_picture(g: &Gdiplus, format: Format) -> Result<Picture> {
    let (controller, color, size, dpi) = format;
    let scale = SCALE * size as f32 / 100.0 * dpi as f32 / 96.0;
    let mut canvas = Canvas::new((WIDTH * scale).ceil() as i32, (HEIGHT * scale).ceil() as i32, scale)?;
    skins::draw_base(&mut canvas, g, controller, color);
    let base = canvas.pixels().to_vec();
    Ok(Picture { format, canvas, base })
}
