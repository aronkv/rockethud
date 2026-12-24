//! A small drawing surface: anti-aliased shapes and text through GDI+ (part of Windows)
//! into a bitmap that can be shown in a layered window.

use std::ffi::c_void;

use anyhow::{Result, bail};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject,
    HBITMAP, HDC, HGDIOBJ, SelectObject,
};
use windows::Win32::Graphics::GdiPlus::*;
use windows::core::w;

/// Colour as 0xAARRGGBB (not premultiplied).
pub type Argb = u32;

/// PixelFormat32bppPARGB: premultiplied, what layered windows need.
const PREMULTIPLIED: i32 = 0x000E_200B;

/// `c` with its opacity multiplied by `f` (0.0..=1.0).
pub fn fade(c: Argb, f: f32) -> Argb {
    let a = ((c >> 24) as f32 * f).round() as u32;
    (a << 24) | (c & 0x00FF_FFFF)
}

/// An outline made of lines, curves and closed shapes.
pub struct Path(*mut GpPath);

// GDI+ calls below return a status. They only fail for lack of memory or bad handles, and
// then a shape is missing from the picture, so the status is not checked one by one.
impl Path {
    pub fn new() -> Self {
        let mut p = std::ptr::null_mut();
        // SAFETY: creates a path object, deleted in Drop.
        unsafe { GdipCreatePath(FillModeWinding, &mut p) };
        Self(p)
    }

    pub fn circle(cx: f32, cy: f32, r: f32) -> Self {
        let p = Self::new();
        // SAFETY: our own path.
        unsafe { GdipAddPathEllipse(p.0, cx - r, cy - r, 2.0 * r, 2.0 * r) };
        p
    }

    /// A rectangle with rounded corners.
    pub fn rounded(x: f32, y: f32, w: f32, h: f32, r: f32) -> Self {
        let p = Self::new();
        let d = 2.0 * r.min(w / 2.0).min(h / 2.0);
        // SAFETY: our own path; the four arcs are joined by straight lines.
        unsafe {
            GdipAddPathArc(p.0, x, y, d, d, 180.0, 90.0);
            GdipAddPathArc(p.0, x + w - d, y, d, d, 270.0, 90.0);
            GdipAddPathArc(p.0, x + w - d, y + h - d, d, d, 0.0, 90.0);
            GdipAddPathArc(p.0, x, y + h - d, d, d, 90.0, 90.0);
            GdipClosePathFigure(p.0);
        }
        p
    }

    /// Straight lines through the points, closed.
    pub fn polygon(points: &[(f32, f32)]) -> Self {
        let p = Self::new();
        let points: Vec<PointF> = points.iter().map(|&(x, y)| PointF { X: x, Y: y }).collect();
        // SAFETY: the pointer and length describe `points`.
        unsafe { GdipAddPathPolygon(p.0, points.as_ptr(), points.len() as i32) };
        p
    }

    /// Separate straight lines (for strokes).
    pub fn lines(lines: &[[f32; 4]]) -> Self {
        let p = Self::new();
        for &[x1, y1, x2, y2] in lines {
            // SAFETY: our own path.
            unsafe {
                GdipStartPathFigure(p.0);
                GdipAddPathLine(p.0, x1, y1, x2, y2);
            }
        }
        p
    }

    /// Bezier curves from `start`; each curve is [control 1, control 2, end]. Closed.
    /// `mirror`: flip left-right around x = `mirror`.
    pub fn curves(start: (f32, f32), curves: &[[f32; 6]], mirror: Option<f32>) -> Self {
        let p = Self::new();
        p.add_curves(start, curves, mirror);
        // SAFETY: our own path.
        unsafe { GdipClosePathFigure(p.0) };
        p
    }

    /// The curves are the right half of a shape, from its top middle to its bottom middle;
    /// the left half is their mirror image.
    pub fn symmetric(start: (f32, f32), right_half: &[[f32; 6]]) -> Self {
        let p = Self::new();
        p.add_curves(start, right_half, None);
        // Back up on the other side: the same curves in reverse order and direction.
        let mut points = vec![start];
        points.extend(right_half.iter().flat_map(|c| [(c[0], c[1]), (c[2], c[3]), (c[4], c[5])]));
        points.reverse();
        let back: Vec<[f32; 6]> =
            points[1..].as_chunks::<3>().0.iter().map(|[a, b, end]| [a.0, a.1, b.0, b.1, end.0, end.1]).collect();
        p.add_curves(points[0], &back, Some(start.0));
        // SAFETY: our own path.
        unsafe { GdipClosePathFigure(p.0) };
        p
    }

    fn add_curves(&self, start: (f32, f32), curves: &[[f32; 6]], mirror: Option<f32>) {
        let fx = |x: f32| mirror.map_or(x, |m| 2.0 * m - x);
        let mut at = start;
        for c in curves {
            // SAFETY: our own path.
            unsafe { GdipAddPathBezier(self.0, fx(at.0), at.1, fx(c[0]), c[1], fx(c[2]), c[3], fx(c[4]), c[5]) };
            at = (c[4], c[5]);
        }
    }

    fn bounds(&self) -> RectF {
        let mut r = RectF::default();
        // SAFETY: fills a local struct; no matrix, no pen.
        unsafe { GdipGetPathWorldBounds(self.0, &mut r, std::ptr::null(), std::ptr::null()) };
        r
    }
}

impl Drop for Path {
    fn drop(&mut self) {
        // SAFETY: created in new(), deleted once.
        unsafe { GdipDeletePath(self.0) };
    }
}

/// GDI+ itself plus the font. Must outlive every `Canvas` and `Path`.
pub struct Gdiplus {
    token: usize,
    font: *mut GpFontFamily,
}

impl Gdiplus {
    pub fn start() -> Result<Self> {
        let input = GdiplusStartupInput { GdiplusVersion: 1, ..Default::default() };
        let mut token = 0;
        // SAFETY: documented start-up; the output struct is only needed without the background thread.
        let status = unsafe { GdiplusStartup(&mut token, &input, std::ptr::null_mut()) };
        if status != Ok {
            bail!("GdiplusStartup failed: {status:?}");
        }
        let mut font = std::ptr::null_mut();
        // SAFETY: a system font from the installed fonts (null collection).
        let status = unsafe { GdipCreateFontFamilyFromName(w!("Segoe UI"), std::ptr::null_mut(), &mut font) };
        let started = Self { token, font };
        if status != Ok {
            bail!("the font Segoe UI is missing: {status:?}");
        }
        Result::Ok(started)
    }

    /// Bold text as an outline. `x` is the left edge, or the middle if `centred`; `cy` is
    /// the middle of the capital letters.
    pub fn text(&self, text: &str, x: f32, cy: f32, size: f32, centred: bool) -> Path {
        let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
        let outline = |x: f32| {
            let p = Path::new();
            // Segoe UI: the middle of the capitals is 0.73 em below the top of the line.
            let area = RectF { X: x, Y: cy - 0.73 * size, Width: 0.0, Height: 0.0 };
            // SAFETY: zero-terminated text and our own font; null = default format.
            unsafe {
                GdipAddPathString(p.0, windows::core::PCWSTR(wide.as_ptr()), -1, self.font, FontStyleBold.0, size, &area, std::ptr::null());
            }
            p
        };
        // GDI+ leaves some room before the first letter, so measure where it really starts.
        let b = outline(0.0).bounds();
        outline(x - b.X - if centred { b.Width / 2.0 } else { 0.0 })
    }
}

impl Path {
    pub fn width(&self) -> f32 {
        self.bounds().Width
    }
}

impl Drop for Gdiplus {
    fn drop(&mut self) {
        // SAFETY: created in start(), released once, after all canvases are gone.
        unsafe {
            if !self.font.is_null() {
                GdipDeleteFontFamily(self.font);
            }
            GdiplusShutdown(self.token);
        }
    }
}

/// The bitmap. Shapes are given in design units, `scale` pixels each.
pub struct Canvas {
    pub width: i32,
    pub height: i32,
    dc: HDC,
    dib: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
    image: *mut GpBitmap,
    graphics: *mut GpGraphics,
}

impl Canvas {
    pub fn new(width: i32, height: i32, scale: f32) -> Result<Self> {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height, // negative = rows from top to bottom
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: the GDI+ bitmap draws straight into the DIB's pixels, so the DIB must live
        // longer; Drop releases them in that order.
        unsafe {
            let dc = CreateCompatibleDC(None);
            let mut bits: *mut c_void = std::ptr::null_mut();
            let dib = match CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
                Result::Ok(d) if !bits.is_null() => d,
                _ => {
                    let _ = DeleteDC(dc);
                    bail!("CreateDIBSection failed ({width}x{height})");
                }
            };
            let old = SelectObject(dc, dib);
            let mut canvas = Self {
                width,
                height,
                dc,
                dib,
                old,
                bits: bits.cast(),
                image: std::ptr::null_mut(),
                graphics: std::ptr::null_mut(),
            };
            GdipCreateBitmapFromScan0(width, height, width * 4, PREMULTIPLIED, Some(bits.cast::<u8>().cast_const()), &mut canvas.image);
            let status = GdipGetImageGraphicsContext(canvas.image.cast(), &mut canvas.graphics);
            if status != Ok {
                bail!("GDI+ bitmap failed: {status:?}"); // Drop cleans up
            }
            GdipSetSmoothingMode(canvas.graphics, SmoothingModeAntiAlias);
            GdipSetPixelOffsetMode(canvas.graphics, PixelOffsetModeHalf);
            GdipScaleWorldTransform(canvas.graphics, scale, scale, MatrixOrderPrepend);
            Result::Ok(canvas)
        }
    }

    pub fn dc(&self) -> HDC {
        self.dc
    }

    pub fn pixels(&mut self) -> &mut [u32] {
        // SAFETY: the DIB has exactly width x height pixels and lives as long as self. The
        // flush makes GDI+ finish its drawing first.
        unsafe {
            GdipFlush(self.graphics, FlushIntentionSync);
            std::slice::from_raw_parts_mut(self.bits, (self.width * self.height) as usize)
        }
    }

    pub fn fill(&mut self, path: &Path, color: Argb) {
        let mut brush = std::ptr::null_mut();
        // SAFETY: the brush is created, used and deleted here.
        unsafe {
            GdipCreateSolidFill(color, &mut brush);
            GdipFillPath(self.graphics, brush.cast(), path.0);
            GdipDeleteBrush(brush.cast());
        }
    }

    /// Fill with a colour that changes from the top of the shape to its bottom.
    pub fn fill_gradient(&mut self, path: &Path, top: Argb, bottom: Argb) {
        let b = path.bounds();
        // One unit larger: at its exact edge the gradient would start over.
        let area = RectF { X: b.X - 1.0, Y: b.Y - 1.0, Width: b.Width + 2.0, Height: b.Height + 2.0 };
        let mut brush = std::ptr::null_mut();
        // SAFETY: as in fill().
        unsafe {
            GdipCreateLineBrushFromRect(&area, top, bottom, LinearGradientModeVertical, WrapModeTileFlipXY, &mut brush);
            GdipFillPath(self.graphics, brush.cast(), path.0);
            GdipDeleteBrush(brush.cast());
        }
    }

    pub fn stroke(&mut self, path: &Path, color: Argb, width: f32) {
        let mut pen = std::ptr::null_mut();
        // SAFETY: the pen is created, used and deleted here.
        unsafe {
            GdipCreatePen1(color, width, UnitWorld, &mut pen);
            GdipSetPenLineJoin(pen, LineJoinRound);
            GdipSetPenStartCap(pen, LineCapRound);
            GdipSetPenEndCap(pen, LineCapRound);
            GdipDrawPath(self.graphics, pen, path.0);
            GdipDeletePen(pen);
        }
    }

    /// Run `draw` so that it only touches what is inside `inside` (None = everywhere) and
    /// outside all of `outside`.
    pub fn clipped(&mut self, inside: Option<&Path>, outside: &[&Path], draw: impl FnOnce(&mut Self)) {
        // SAFETY: our own graphics and paths.
        unsafe {
            if let Some(p) = inside {
                GdipSetClipPath(self.graphics, p.0, CombineModeReplace);
            }
            for p in outside {
                GdipSetClipPath(self.graphics, p.0, CombineModeExclude);
            }
        }
        draw(self);
        // SAFETY: as above.
        unsafe { GdipResetClip(self.graphics) };
    }

    /// Save as a PNG file (to look at the drawings).
    #[cfg(test)]
    pub fn save_png(&mut self, path: &std::path::Path) {
        let png = windows::core::GUID::from_u128(0x557cf406_1a04_11d3_9a73_0000f81ef32e);
        let name = windows::core::HSTRING::from(path);
        // SAFETY: zero-terminated name, documented encoder id, no parameters.
        let status = unsafe { GdipSaveImageToFile(self.image.cast(), &name, &png, std::ptr::null()) };
        assert_eq!(status, Ok, "{}", path.display());
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: created in new(), released once; GDI+ objects before the DIB they draw into.
        unsafe {
            if !self.graphics.is_null() {
                GdipDeleteGraphics(self.graphics);
            }
            if !self.image.is_null() {
                GdipDisposeImage(self.image.cast());
            }
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.dib);
            let _ = DeleteDC(self.dc);
        }
    }
}
