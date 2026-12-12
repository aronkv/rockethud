//! Console and message boxes for a program without its own console.
//!
//! The release exe is a Windows-subsystem program: a double click shows no console.
//! `--tui`, `--debug`, `--verify` and `--help` need one, so we open our own window.
//! (Sharing the terminal it was started from does not work well: the shell does not
//! wait for such programs, so both would read the same keyboard.)

use std::fs::OpenOptions;
use std::io::{BufRead, Write};
use std::os::windows::io::IntoRawHandle;

use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{FILE_TYPE_DISK, FILE_TYPE_PIPE, GetFileType};
use windows::Win32::System::Console::{
    AllocConsole, GetConsoleWindow, GetStdHandle, STD_ERROR_HANDLE, STD_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
    SetConsoleOutputCP, SetStdHandle,
};
use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MessageBoxW};
use windows::core::{HSTRING, w};

fn has_window() -> bool {
    // SAFETY: plain query.
    !unsafe { GetConsoleWindow() }.0.is_null()
}

/// Output goes to a file or another program (`rocketping --verify > out.txt`).
fn redirected() -> bool {
    // SAFETY: plain queries; an invalid handle just gives "unknown type".
    let kind = unsafe { GetStdHandle(STD_OUTPUT_HANDLE).map(|h| GetFileType(h)) };
    kind.is_ok_and(|k| k == FILE_TYPE_DISK || k == FILE_TYPE_PIPE)
}

/// Point one standard handle at the new console ("CONIN$" / "CONOUT$").
fn connect(which: STD_HANDLE, device: &str) {
    if let Ok(file) = OpenOptions::new().read(true).write(true).open(device) {
        // The handle stays open until the program ends.
        // SAFETY: a valid handle we own and give away.
        let _ = unsafe { SetStdHandle(which, HANDLE(file.into_raw_handle())) };
    }
}

/// Make sure printed text is visible: keep an existing console or redirection, else
/// open a console window. Can be called more than once.
pub fn open() {
    if !has_window() && !redirected() {
        // SAFETY: plain call without pointers.
        if unsafe { AllocConsole() }.is_err() {
            return;
        }
        connect(STD_OUTPUT_HANDLE, "CONOUT$");
        connect(STD_ERROR_HANDLE, "CONOUT$");
        connect(STD_INPUT_HANDLE, "CONIN$");
    }
    // Location names contain accents (e.g. "Île-de-France"): switch to UTF-8.
    // SAFETY: plain call without pointers.
    let _ = unsafe { SetConsoleOutputCP(65001) };
}

/// Keep our console window open until the user has read it.
pub fn wait_for_enter() {
    if !has_window() || redirected() {
        return;
    }
    print!("\nPress Enter to exit");
    let _ = std::io::stdout().flush();
    let _ = std::io::stdin().lock().read_line(&mut String::new());
}

/// Show an error where the user can see it: in the console, or in a message box.
pub fn error(text: &str) {
    if has_window() || redirected() {
        eprintln!("\nERROR: {text}");
    } else {
        // SAFETY: the strings live during the call.
        unsafe { MessageBoxW(None, &HSTRING::from(text), w!("RocketPing"), MB_OK | MB_ICONERROR) };
    }
}

pub fn info(text: &str) {
    if has_window() || redirected() {
        println!("{text}");
    } else {
        // SAFETY: the strings live during the call.
        unsafe { MessageBoxW(None, &HSTRING::from(text), w!("RocketPing"), MB_OK | MB_ICONINFORMATION) };
    }
}
