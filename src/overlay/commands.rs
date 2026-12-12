//! A small queue between the window procedures and the main loop.
//!
//! Windows calls a window procedure from inside DispatchMessage, where we cannot
//! reach the app state. So the window procedures only record *what happened* here,
//! and the main loop handles it right after dispatching.

use std::cell::RefCell;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseKind {
    Move,
    Left,
    Right,
    /// Wheel distance (positive = away from the user).
    Wheel(i16),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiCmd {
    /// Right click on the tray icon.
    TrayMenu,
    /// Double click on the tray icon.
    OpenSettings,
    /// Explorer restarted: the tray icon must be added again.
    ReAddTray,
    /// Mouse over / click in the menu window (client coordinates).
    MenuMouse { x: i32, y: i32, kind: MouseKind },
}

thread_local! {
    // All our windows live on the main thread, so a thread-local queue is enough.
    static QUEUE: RefCell<Vec<UiCmd>> = const { RefCell::new(Vec::new()) };
}

pub fn push(cmd: UiCmd) {
    QUEUE.with_borrow_mut(|q| q.push(cmd));
}

pub fn take() -> Vec<UiCmd> {
    QUEUE.with_borrow_mut(std::mem::take)
}
