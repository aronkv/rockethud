//! Turns a text coverage mask into the overlay's pixels (pure, unit tested).
//!
//! GDI draws the text in white on black; the brightness of each pixel is how much
//! of it is covered by text (anti-aliased edges are in between). From that mask we
//! build premultiplied BGRA pixels: optional backdrop, a 1-px dark shadow, the text
//! in each line's colour, and an optional frame (move mode).

use crate::app::Tone;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

/// Overlay colours (brighter than the console ones, to read well over the game).
pub fn tone_rgb(t: Tone) -> Rgb {
    match t {
        Tone::White => Rgb(255, 255, 255),
        Tone::Gray => Rgb(175, 175, 175),
        Tone::Cyan => Rgb(100, 220, 255),
        Tone::Green => Rgb(100, 235, 120),
        Tone::Yellow => Rgb(255, 215, 70),
        Tone::DarkYellow => Rgb(235, 165, 50),
        Tone::Red => Rgb(255, 80, 80),
        Tone::Magenta => Rgb(235, 130, 255),
    }
}

pub const MOVE_FRAME: Rgb = Rgb(255, 69, 0); // orange-red

pub struct Layout {
    pub width: usize,
    pub height: usize,
    pub pad: usize,
    pub line_h: usize,
}

/// One pixel while blending: premultiplied colour and alpha, 0.0..=1.0.
#[derive(Clone, Copy)]
struct Px {
    r: f32,
    g: f32,
    b: f32,
    a: f32,
}

impl Px {
    /// "Source over": put a colour with coverage `cov` on top of this pixel.
    fn over(self, c: Rgb, cov: f32) -> Px {
        let keep = 1.0 - cov;
        Px {
            r: f32::from(c.0) / 255.0 * cov + self.r * keep,
            g: f32::from(c.1) / 255.0 * cov + self.g * keep,
            b: f32::from(c.2) / 255.0 * cov + self.b * keep,
            a: cov + self.a * keep,
        }
    }

    /// Windows wants premultiplied BGRA in a u32: 0xAARRGGBB.
    fn pack(self) -> u32 {
        let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
        (byte(self.a) << 24) | (byte(self.r) << 16) | (byte(self.g) << 8) | byte(self.b)
    }
}

const CLEAR: Px = Px { r: 0.0, g: 0.0, b: 0.0, a: 0.0 };
const BACKDROP: Rgb = Rgb(18, 18, 24);
/// Backdrop opacity behind the overlay text, and the (almost solid) one of the menu.
pub const BACKDROP_ALPHA: f32 = 0.78;
pub const MENU_BACKDROP_ALPHA: f32 = 0.94;
const SHADOW_ALPHA: f32 = 0.9;
/// Selection bar in the menu.
const HIGHLIGHT: Rgb = Rgb(40, 90, 170);
const HIGHLIGHT_ALPHA: f32 = 0.9;

fn neighbour_max(mask: &[u8], w: usize, h: usize, x: usize, y: usize) -> u8 {
    let mut m = 0;
    for ny in y.saturating_sub(1)..=(y + 1).min(h - 1) {
        for nx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
            if (nx, ny) != (x, y) {
                m = m.max(mask[ny * w + nx]);
            }
        }
    }
    m
}

/// `mask` has one byte per pixel (0 = no text, 255 = full text), row by row.
/// `colors[i]` is the colour of text line i.
/// `highlight`: line index drawn with a selection bar behind it (the menu).
pub fn compose(
    mask: &[u8],
    l: &Layout,
    colors: &[Rgb],
    backdrop: f32, // opacity, 0 = none
    frame: Option<Rgb>,
    highlight: Option<usize>,
) -> Vec<u32> {
    let (w, h) = (l.width, l.height);
    let mut out = vec![0u32; w * h];
    let base = if backdrop > 0.0 { CLEAR.over(BACKDROP, backdrop) } else { CLEAR };
    let selected = base.over(HIGHLIGHT, HIGHLIGHT_ALPHA);
    let last_line = colors.len().saturating_sub(1);

    for y in 0..h {
        // Lines do not overlap, so the row tells us which line (and colour) it is.
        let line = (y.saturating_sub(l.pad) / l.line_h.max(1)).min(last_line);
        let color = colors.get(line).copied().unwrap_or(Rgb(255, 255, 255));
        let in_bar = highlight == Some(line) && y >= l.pad && y < l.pad + (line + 1) * l.line_h;
        for x in 0..w {
            let mut p = if in_bar && x >= l.pad / 2 && x + l.pad / 2 < w { selected } else { base };
            // Dark outline: the strongest text coverage among the 8 neighbours, in
            // black. Keeps the text readable on bright parts of the game.
            let s = f32::from(neighbour_max(mask, w, h, x, y)) / 255.0;
            p = p.over(Rgb(0, 0, 0), s * SHADOW_ALPHA);
            let cov = f32::from(mask[y * w + x]) / 255.0;
            p = p.over(color, cov);
            if let Some(f) = frame
                && (x < 2 || y < 2 || x + 2 >= w || y + 2 >= h)
            {
                p = p.over(f, 1.0);
            }
            out[y * w + x] = p.pack();
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(w: usize, h: usize) -> Layout {
        Layout { width: w, height: h, pad: 0, line_h: 2 }
    }

    #[test]
    fn empty_mask_is_fully_transparent() {
        let out = compose(&[0; 16], &layout(4, 4), &[Rgb(255, 0, 0)], 0.0, None, None);
        assert!(out.iter().all(|&p| p == 0));
    }

    #[test]
    fn full_text_pixel_has_line_colour() {
        let mut mask = [0u8; 16];
        mask[0] = 255; // top-left pixel, line 0
        mask[12] = 255; // bottom-left pixel, line 1
        let out = compose(&mask, &layout(4, 4), &[Rgb(255, 0, 0), Rgb(0, 0, 255)], 0.0, None, None);
        assert_eq!(out[0], 0xFFFF0000);
        assert_eq!(out[12], 0xFF0000FF);
        // the outline next to the first pixel is dark and mostly opaque
        for i in [1, 4, 5] {
            assert_eq!(out[i] & 0x00FF_FFFF, 0);
            assert!(out[i] >> 24 > 200);
        }
    }

    #[test]
    fn backdrop_and_frame() {
        let out = compose(&[0; 36], &layout(6, 6), &[Rgb(255, 255, 255)], BACKDROP_ALPHA, Some(MOVE_FRAME), None);
        assert_eq!(out[0], 0xFFFF4500); // frame corner, opaque
        let inner = out[2 * 6 + 2];
        assert!((inner >> 24) > 150 && (inner >> 24) < 255); // backdrop: semi-transparent
    }

    #[test]
    fn highlight_bar_only_on_the_selected_line() {
        // 2 lines of 2 px, no padding, no text: only line 1 gets the bar.
        let out = compose(&[0; 16], &layout(4, 4), &[Rgb(255, 255, 255); 2], 0.0, None, Some(1));
        assert_eq!(out[0], 0); // line 0: transparent
        assert!(out[2 * 4 + 1] >> 24 > 200); // line 1: opaque bar
    }
}