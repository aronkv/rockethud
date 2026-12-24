//! The overlay window: a separate, frameless, always-on-top, click-through layered
//! window. It never takes focus and has nothing to do with the game's own window.

use std::cell::Cell;
use std::ffi::c_void;

use anyhow::{Context, Result, bail};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CLIP_DEFAULT_PRECIS, CreateCompatibleDC, CreateDIBSection, CreateFontW, DEFAULT_CHARSET, DIB_RGB_COLORS,
    DeleteDC, DeleteObject, FF_MODERN, FIXED_PITCH, FW_BOLD, GdiFlush, GetDC, GetTextExtentPoint32W,
    GetTextMetricsW, HDC, HFONT, OUT_DEFAULT_PRECIS, ReleaseDC, SelectObject, SetBkMode, SetTextColor, TEXTMETRICW,
    TRANSPARENT, TextOutW,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{HOT_KEY_MODIFIERS, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GWL_EXSTYLE, GetWindowLongPtrW, GetWindowRect, HTCAPTION,
    HWND_TOPMOST, IDC_HAND, IDC_SIZEALL, LoadCursorW, MA_NOACTIVATE, RegisterClassW, SW_SHOWNOACTIVATE,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetWindowLongPtrW, SetWindowPos, ShowWindow, ULW_ALPHA,
    UpdateLayeredWindow, WINDOW_EX_STYLE, WM_LBUTTONDOWN, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_MOVING,
    WM_NCHITTEST, WM_RBUTTONDOWN, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::w;

use super::commands::{self, MouseKind, UiCmd};
use super::render::{self, Layout, Rgb};
use crate::log;

type WndProc = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;

thread_local! {
    // The window procedure is a plain callback without access to our structs, so
    // the one flag it needs lives here (the window belongs to this thread only).
    static MOVE_MODE: Cell<bool> = const { Cell::new(false) };
    // While dragging: the area the window must stay inside (the game window), if any.
    static DRAG_BOUNDS: Cell<Option<RECT>> = const { Cell::new(None) };
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        // In move mode the whole window acts like a title bar, so it can be dragged.
        WM_NCHITTEST if MOVE_MODE.get() => LRESULT(HTCAPTION as isize),
        // Clicking it (move mode) must never take the focus away from the game.
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        // During a drag Windows proposes the new rectangle; shift it back inside the bounds.
        WM_MOVING => {
            if let Some(bounds) = DRAG_BOUNDS.get() {
                // SAFETY: for WM_MOVING, lparam points to the proposed window RECT.
                let r = unsafe { &mut *(lparam.0 as *mut RECT) };
                let (x, y) = clamp_into(r, &bounds);
                let (w, h) = (r.right - r.left, r.bottom - r.top);
                *r = RECT { left: x, top: y, right: x + w, bottom: y + h };
            }
            LRESULT(1)
        }
        // SAFETY: forwarding the unchanged message to the default handler.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// The menu window: like the overlay, but it receives the mouse. It still never
/// takes the focus away from the game (MA_NOACTIVATE). Mouse events are queued for
/// the main loop.
extern "system" fn menu_wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // Client coordinates are two signed 16-bit values in lparam.
    let x = i32::from((lparam.0 & 0xFFFF) as u16 as i16);
    let y = i32::from(((lparam.0 >> 16) & 0xFFFF) as u16 as i16);
    let mouse = |kind| commands::push(UiCmd::MenuMouse { x, y, kind });
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE => {
            mouse(MouseKind::Move);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            mouse(MouseKind::Left);
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            mouse(MouseKind::Right);
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            // High word of wparam: wheel distance, positive = away from the user.
            let delta = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16;
            commands::push(UiCmd::MenuMouse { x: 0, y: 0, kind: MouseKind::Wheel(delta) });
            LRESULT(0)
        }
        // SAFETY: forwarding the unchanged message to the default handler.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Which of the two layered windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Click-through text above the game.
    Overlay,
    /// The settings menu: receives the mouse, never the focus.
    Menu,
}

/// Size information from a render, for mouse hit-testing in the menu.
#[derive(Debug, Clone, Copy, Default)]
pub struct Metrics {
    pub pad: i32,
    pub line_h: i32,
    pub char_w: i32,
}

/// Top-left position that keeps the rectangle `r` inside `bounds` (as far as it fits).
pub fn clamp_into(r: &RECT, bounds: &RECT) -> (i32, i32) {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    let x = r.left.min(bounds.right - w).max(bounds.left);
    let y = r.top.min(bounds.bottom - h).max(bounds.top);
    (x, y)
}

/// Top-left position that centres `r` in `area`. If it is larger than the area, its
/// top-left corner stays visible.
pub fn centred_in(r: &RECT, area: &RECT) -> (i32, i32) {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    let x = area.left + (area.right - area.left - w) / 2;
    let y = area.top + (area.bottom - area.top - h) / 2;
    (x.max(area.left), y.max(area.top))
}

/// Set (or clear) the area a drag must stay inside.
pub fn set_drag_bounds(bounds: Option<RECT>) {
    DRAG_BOUNDS.set(bounds);
}

pub struct OverlayWindow {
    hwnd: HWND,
    font: HFONT,
    font_pt: u32,
    dpi: u32,
    hotkeys: Vec<i32>,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn create_font(font_pt: u32, dpi: u32) -> HFONT {
    // Points -> pixels at this DPI; a negative height means "character height".
    let px = (font_pt * dpi).div_ceil(72) as i32;
    // SAFETY: plain GDI call; the font is deleted in Drop / when replaced.
    unsafe {
        CreateFontW(
            -px,
            0,
            0,
            0,
            FW_BOLD.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET.0 as u32,
            OUT_DEFAULT_PRECIS.0 as u32,
            CLIP_DEFAULT_PRECIS.0 as u32,
            // Greyscale anti-aliasing (not ClearType): we use the brightness as alpha.
            ANTIALIASED_QUALITY.0 as u32,
            (FIXED_PITCH.0 as u32) | (FF_MODERN.0 as u32),
            w!("Consolas"),
        )
    }
}

impl OverlayWindow {
    pub fn create(kind: Kind, x: i32, y: i32, font_pt: u32) -> Result<Self> {
        // SAFETY: standard window class registration and creation; all strings are
        // static wide strings from w!().
        unsafe {
            let instance = GetModuleHandleW(None).context("GetModuleHandleW")?;
            let (class, proc_, cursor, click_through) = match kind {
                Kind::Overlay => (w!("RocketPingOverlay"), wndproc as WndProc, IDC_SIZEALL, WS_EX_TRANSPARENT),
                Kind::Menu => (w!("RocketPingMenu"), menu_wndproc as WndProc, IDC_HAND, WINDOW_EX_STYLE(0)),
            };
            let wc = WNDCLASSW {
                lpfnWndProc: Some(proc_),
                hInstance: instance.into(),
                lpszClassName: class,
                hCursor: LoadCursorW(None, cursor).unwrap_or_default(),
                ..Default::default()
            };
            // Fails harmlessly when the class is already registered (menu opened again).
            RegisterClassW(&wc);
            let ex = WS_EX_LAYERED | click_through | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            let hwnd = CreateWindowExW(
                ex,
                class,
                w!("RocketPing overlay"),
                WS_POPUP,
                x,
                y,
                10,
                10,
                None,
                None,
                instance,
                None,
            )
            .context("CreateWindowExW")?;
            let dpi = GetDpiForWindow(hwnd).max(96);
            log::debug(&format!("{kind:?} window created at {x},{y}, DPI {dpi}"));
            Ok(Self { hwnd, font: create_font(font_pt, dpi), font_pt, dpi, hotkeys: Vec::new() })
        }
    }

    pub fn show(&self) {
        // SAFETY: valid window handle; SW_SHOWNOACTIVATE does not steal focus.
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
    }

    /// The window moved to a monitor with another scale? Then make a new font.
    /// Returns true if the DPI changed (the caller re-renders).
    pub fn update_dpi(&mut self) -> bool {
        // SAFETY: valid window handle.
        let dpi = unsafe { GetDpiForWindow(self.hwnd) }.max(96);
        if dpi == self.dpi {
            return false;
        }
        log::debug(&format!("overlay DPI {} -> {dpi}", self.dpi));
        let new_font = create_font(self.font_pt, dpi);
        // SAFETY: the old font is not selected into any DC between renders.
        unsafe {
            let _ = DeleteObject(self.font);
        }
        self.font = new_font;
        self.dpi = dpi;
        true
    }

    /// `repeat`: send repeated WM_HOTKEY while the key is held (wanted for the
    /// menu's arrow keys, not for the toggles).
    pub fn register_hotkey(&mut self, id: i32, vk: u32, repeat: bool) -> Result<()> {
        let mods = if repeat { HOT_KEY_MODIFIERS(0) } else { MOD_NOREPEAT };
        // SAFETY: valid window handle; the hot key is unregistered in Drop.
        unsafe { RegisterHotKey(self.hwnd, id, mods, vk) }?;
        self.hotkeys.push(id);
        Ok(())
    }

    /// Can `vk` be registered as a hotkey right now? (Registers it briefly.)
    pub fn hotkey_available(&self, vk: u32) -> bool {
        const TEST_ID: i32 = 0x7FFF;
        // SAFETY: registers and immediately releases a test hotkey on our window.
        unsafe {
            let ok = RegisterHotKey(self.hwnd, TEST_ID, MOD_NOREPEAT, vk).is_ok();
            if ok {
                let _ = UnregisterHotKey(self.hwnd, TEST_ID);
            }
            ok
        }
    }

    /// New text size from the settings window. Returns true if it changed.
    pub fn set_font_pt(&mut self, font_pt: u32) -> bool {
        if font_pt == self.font_pt {
            return false;
        }
        let new_font = create_font(font_pt, self.dpi);
        // SAFETY: the old font is not selected into any DC between renders.
        unsafe {
            let _ = DeleteObject(self.font);
        }
        self.font = new_font;
        self.font_pt = font_pt;
        true
    }

    pub fn unregister_hotkeys(&mut self) {
        for id in self.hotkeys.drain(..) {
            // SAFETY: ids we registered on our own window.
            let _ = unsafe { UnregisterHotKey(self.hwnd, id) };
        }
    }

    pub fn move_to(&self, x: i32, y: i32) {
        // SAFETY: valid window handle; no resize, no z-order change, no activation.
        unsafe {
            let _ = SetWindowPos(self.hwnd, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }

    /// Locked: clicks go through to the game. Unlocked (move mode): draggable.
    pub fn set_move_mode(&self, moving: bool) {
        MOVE_MODE.set(moving);
        // SAFETY: valid window handle; only the WS_EX_TRANSPARENT bit is changed.
        unsafe {
            let mut ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            if moving {
                ex &= !(WS_EX_TRANSPARENT.0 as isize);
            } else {
                ex |= WS_EX_TRANSPARENT.0 as isize;
            }
            SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, ex);
        }
        log::debug(&format!("overlay move mode: {moving}"));
    }

    /// Re-assert "always on top" (a borderless game window can push itself above it).
    pub fn keep_on_top(&self) {
        // SAFETY: valid window handle; no move, no resize, no activation.
        unsafe {
            let _ = SetWindowPos(self.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }

    pub fn rect(&self) -> RECT {
        let mut r = RECT::default();
        // SAFETY: valid window handle and a local RECT to fill.
        let _ = unsafe { GetWindowRect(self.hwnd, &mut r) };
        r
    }

    pub fn position(&self) -> (i32, i32) {
        let mut r = RECT::default();
        // SAFETY: valid window handle and a local RECT to fill.
        let _ = unsafe { GetWindowRect(self.hwnd, &mut r) };
        (r.left, r.top)
    }

    /// Show the bitmap selected into `dc` (premultiplied BGRA, w x h) as the window's
    /// content, with the given overall alpha. The window takes this size and stays in place.
    pub fn present(&self, dc: HDC, w: i32, h: i32, alpha: u8) -> Result<()> {
        let size = SIZE { cx: w, cy: h };
        let src = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: alpha,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        // SAFETY: valid window and DC; the structs are local. pptDst = None keeps the position.
        unsafe {
            UpdateLayeredWindow(self.hwnd, None, None, Some(&size), dc, Some(&src), COLORREF(0), Some(&blend), ULW_ALPHA)
        }
        .context("UpdateLayeredWindow")
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub fn dpi(&self) -> u32 {
        self.dpi
    }

    /// Draw the lines and show them with the given overall alpha (0 = hidden).
    /// `highlight`: a line drawn with a selection bar (menu).
    pub fn render(
        &self,
        lines: &[(String, Rgb)],
        backdrop: f32,
        frame: Option<Rgb>,
        highlight: Option<usize>,
        alpha: u8,
    ) -> Result<Metrics> {
        let texts: Vec<Vec<u16>> = lines.iter().map(|(t, _)| wide(t)).collect();
        let colors: Vec<Rgb> = lines.iter().map(|(_, c)| *c).collect();
        let scale = |v: i32| v * self.dpi as i32 / 96;

        // SAFETY: GDI objects are created, used and released in this block; the DIB
        // pixel pointer is only used while the bitmap exists, with its exact size.
        unsafe {
            let screen = GetDC(None);
            let mem = CreateCompatibleDC(screen);
            let old_font = SelectObject(mem, self.font);

            // Measure the text to size the window.
            let mut tm = TEXTMETRICW::default();
            let _ = GetTextMetricsW(mem, &mut tm);
            let line_h = tm.tmHeight + scale(2);
            let mut text_w = 60;
            for t in &texts {
                let mut size = SIZE::default();
                let _ = GetTextExtentPoint32W(mem, t, &mut size);
                text_w = text_w.max(size.cx);
            }
            let pad = scale(8);
            let w = text_w + 2 * pad + 2;
            let h = line_h * texts.len().max(1) as i32 + 2 * pad;

            // A 32-bit top-down DIB we can write pixels into directly.
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h, // negative = rows from top to bottom
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut c_void = std::ptr::null_mut();
            let dib = CreateDIBSection(mem, &bmi, DIB_RGB_COLORS, &mut bits, None, 0);
            let dib = match dib {
                Ok(d) if !bits.is_null() => d,
                _ => {
                    SelectObject(mem, old_font);
                    let _ = DeleteDC(mem);
                    ReleaseDC(None, screen);
                    bail!("CreateDIBSection failed ({w}x{h})");
                }
            };
            let old_bmp = SelectObject(mem, dib);
            let pixels = std::slice::from_raw_parts_mut(bits as *mut u32, (w * h) as usize);
            pixels.fill(0);

            // 1) white text on black -> coverage mask
            SetBkMode(mem, TRANSPARENT);
            SetTextColor(mem, COLORREF(0x00FF_FFFF));
            for (i, t) in texts.iter().enumerate() {
                let _ = TextOutW(mem, pad, pad + i as i32 * line_h, t);
            }
            let _ = GdiFlush();
            let mask: Vec<u8> = pixels
                .iter()
                .map(|p| ((p >> 16) & 0xFF).max((p >> 8) & 0xFF).max(p & 0xFF) as u8)
                .collect();

            // 2) colour, shadow, backdrop, frame
            let layout = Layout { width: w as usize, height: h as usize, pad: pad as usize, line_h: line_h as usize };
            pixels.copy_from_slice(&render::compose(&mask, &layout, &colors, backdrop, frame, highlight));

            // 3) hand the pixels to Windows
            let result = self.present(mem, w, h, alpha);

            SelectObject(mem, old_bmp);
            SelectObject(mem, old_font);
            let _ = DeleteObject(dib);
            let _ = DeleteDC(mem);
            ReleaseDC(None, screen);
            result?;
            Ok(Metrics { pad, line_h, char_w: tm.tmAveCharWidth })
        }
    }
}

impl Drop for OverlayWindow {
    fn drop(&mut self) {
        // SAFETY: handles created by this struct, released exactly once.
        unsafe {
            for id in &self.hotkeys {
                let _ = UnregisterHotKey(self.hwnd, *id);
            }
            let _ = DestroyWindow(self.hwnd);
            let _ = DeleteObject(self.font);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centred_when_the_height_changes() {
        let game = RECT { left: 100, top: 50, right: 1100, bottom: 850 };
        let small = RECT { left: 0, top: 0, right: 600, bottom: 400 };
        let tall = RECT { bottom: 500, ..small };
        assert_eq!(centred_in(&small, &game), (300, 250));
        assert_eq!(centred_in(&tall, &game), (300, 200));
        let huge = RECT { bottom: 2000, ..small };
        assert_eq!(centred_in(&huge, &game), (300, 50)); // top row stays visible
    }
}
