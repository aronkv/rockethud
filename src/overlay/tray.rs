//! Notification-area (tray) icon with a right-click menu: Settings, Show/Hide, Quit.

use std::sync::OnceLock;

use anyhow::{Context, Result};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_LARGE_ICON, NIIF_USER, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow, GetCursorPos,
    HICON, IDI_APPLICATION, GetSystemMetrics, IMAGE_ICON, LR_SHARED, LoadIconW, LoadImageW, MF_SEPARATOR, MF_STRING, PostMessageW, RegisterClassW,
    RegisterWindowMessageW, SetForegroundWindow, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu,
    SM_CXICON, SM_CXSMICON, SYSTEM_METRICS_INDEX, WINDOW_EX_STYLE, WM_APP, WM_CONTEXTMENU, WM_ENDSESSION, WM_LBUTTONDBLCLK, WM_NULL, WM_RBUTTONUP, WNDCLASSW, WS_POPUP,
};
use windows::core::{PCWSTR, w};

use super::commands::{self, UiCmd};
use crate::{capture, log};

/// Message the shell sends us for tray icon events.
const WM_TRAY: u32 = WM_APP + 1;
const TRAY_ID: u32 = 1;

pub const MENU_SETTINGS: i32 = 1;
pub const MENU_SHOW_HIDE: i32 = 2;
pub const MENU_QUIT: i32 = 3;

/// "TaskbarCreated" is broadcast when Explorer restarts; its number is assigned at runtime.
static TASKBAR_CREATED: OnceLock<u32> = OnceLock::new();

extern "system" fn tray_wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_TRAY {
        // For this (old-style) callback, lparam holds the mouse message.
        match lparam.0 as u32 {
            WM_RBUTTONUP | WM_CONTEXTMENU => commands::push(UiCmd::TrayMenu),
            WM_LBUTTONDBLCLK => commands::push(UiCmd::OpenSettings),
            _ => {}
        }
        return LRESULT(0);
    }
    // Windows is signing out or shutting down: the main loop gets no time to finish.
    if msg == WM_ENDSESSION && wparam.0 != 0 {
        capture::emergency_cleanup();
        return LRESULT(0);
    }
    if Some(&msg) == TASKBAR_CREATED.get() {
        commands::push(UiCmd::ReAddTray);
    }
    // SAFETY: forwarding the unchanged message.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// Copy text into a fixed-size, zero-terminated UTF-16 field (cut if too long).
fn copy_text(field: &mut [u16], text: &str) {
    let max = field.len() - 1;
    for (slot, c) in field[..max].iter_mut().zip(text.encode_utf16()) {
        *slot = c;
    }
}

/// The program icon (embedded resource 1) in the size Windows wants for `metric`, so the
/// drawing made for that size is used instead of a scaled one.
fn load_icon(metric: SYSTEM_METRICS_INDEX) -> HICON {
    // SAFETY: plain calls. MAKEINTRESOURCE(1): resource ids are passed as small integers
    // in a pointer. LR_SHARED: Windows owns the icon, nothing to free.
    unsafe {
        let size = GetSystemMetrics(metric);
        GetModuleHandleW(None)
            .and_then(|exe| LoadImageW(exe, PCWSTR(std::ptr::without_provenance(1)), IMAGE_ICON, size, size, LR_SHARED))
            .map(|h| HICON(h.0))
            .or_else(|_| LoadIconW(None, IDI_APPLICATION))
            .unwrap_or_default()
    }
}

pub struct Tray {
    /// A hidden window that receives the tray icon's messages.
    hwnd: HWND,
    icon: HICON,
    /// The same picture, larger, for notifications.
    big_icon: HICON,
}

impl Tray {
    pub fn create() -> Result<Self> {
        // SAFETY: standard class registration and window creation with static strings.
        unsafe {
            let instance = GetModuleHandleW(None).context("GetModuleHandleW")?;
            let class = w!("RocketPingTray");
            let wc = WNDCLASSW {
                lpfnWndProc: Some(tray_wndproc),
                hInstance: instance.into(),
                lpszClassName: class,
                ..Default::default()
            };
            RegisterClassW(&wc);
            let _ = TASKBAR_CREATED.set(RegisterWindowMessageW(w!("TaskbarCreated")));
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                w!("RocketPing"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                instance,
                None,
            )
            .context("tray window")?;
            let icon = load_icon(SM_CXSMICON);
            let big_icon = load_icon(SM_CXICON);
            let tray = Self { hwnd, icon, big_icon };
            tray.add_icon()?;
            Ok(tray)
        }
    }

    fn data(&self) -> NOTIFYICONDATAW {
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: TRAY_ID,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: WM_TRAY,
            hIcon: self.icon,
            ..Default::default()
        };
        copy_text(&mut nid.szTip, "RocketPing (Rocket League server ping)");
        nid
    }

    pub fn add_icon(&self) -> Result<()> {
        // SAFETY: the struct is fully initialised and outlives the call.
        let ok = unsafe { Shell_NotifyIconW(NIM_ADD, &self.data()) }.as_bool();
        log::debug(&format!("tray icon added: {ok}"));
        if !ok {
            anyhow::bail!("Shell_NotifyIconW(NIM_ADD) failed");
        }
        Ok(())
    }

    /// A short Windows notification. Without a console this is how we tell the user
    /// something while the game is running (it never takes the focus).
    pub fn notify(&self, text: &str) {
        let mut nid = self.data();
        nid.uFlags |= NIF_INFO;
        nid.dwInfoFlags = NIIF_USER | NIIF_LARGE_ICON;
        nid.hBalloonIcon = self.big_icon;
        copy_text(&mut nid.szInfoTitle, "RocketPing");
        copy_text(&mut nid.szInfo, text);
        // SAFETY: the struct is fully initialised and outlives the call.
        let ok = unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) }.as_bool();
        log::debug(&format!("tray notification ({ok}): {text}"));
    }

    /// Show the menu at the mouse and return the chosen item (MENU_*), if any.
    pub fn show_menu(&self, overlay_hidden: bool) -> Option<i32> {
        // SAFETY: the menu is created, shown and destroyed here; the strings are static.
        unsafe {
            let menu = CreatePopupMenu().ok()?;
            let show_hide = if overlay_hidden { w!("Show overlay") } else { w!("Hide overlay") };
            let _ = AppendMenuW(menu, MF_STRING, MENU_SETTINGS as usize, w!("Settings..."));
            let _ = AppendMenuW(menu, MF_STRING, MENU_SHOW_HIDE as usize, show_hide);
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(menu, MF_STRING, MENU_QUIT as usize, w!("Quit RocketPing"));
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            // Documented requirement: without this the menu does not close when you
            // click elsewhere. The user just clicked the taskbar, so the game is not
            // in front at this moment anyway.
            let _ = SetForegroundWindow(self.hwnd);
            let chosen = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
                pt.x,
                pt.y,
                0,
                self.hwnd,
                None,
            );
            let _ = PostMessageW(self.hwnd, WM_NULL, WPARAM(0), LPARAM(0));
            let _ = DestroyMenu(menu);
            (chosen.0 != 0).then_some(chosen.0)
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        // SAFETY: removes the icon we added and destroys our hidden window.
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.data());
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Visual check of the tray icon and a notification (8 s):
    /// `cargo test show_sample_notification -- --ignored`
    #[test]
    #[ignore]
    fn show_sample_notification() {
        let tray = Tray::create().unwrap();
        tray.notify("Icon test.");
        std::thread::sleep(std::time::Duration::from_secs(8));
    }
}
