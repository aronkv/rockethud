//! Small Windows helpers: starting system tools and the "only one copy" check.

use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;

use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows::Win32::System::Threading::{
    BELOW_NORMAL_PRIORITY_CLASS, CreateMutexW, GetCurrentProcess, GetCurrentThread, SetPriorityClass,
    SetThreadPriority, THREAD_PRIORITY_HIGHEST,
};
use windows::core::w;

/// Start command-line tools without any console. Otherwise a console window would flash
/// (and could take the focus from the game), or Windows would start a hidden console
/// process for each of them.
const DETACHED_PROCESS: u32 = 0x0000_0008;

/// A command-line tool from System32, e.g. "pktmon.exe". The full path matters: by
/// name alone, Windows could start a file of that name lying next to our exe, and we
/// run as administrator.
pub fn system_command(exe: &str) -> Command {
    let mut buf = [0u16; 260];
    // SAFETY: the buffer's length is passed along with it.
    let len = unsafe { GetSystemDirectoryW(Some(&mut buf)) } as usize;
    let dir = match buf.get(..len) {
        Some(d) if len > 0 => PathBuf::from(String::from_utf16_lossy(d)),
        _ => PathBuf::from(r"C:\Windows\System32"),
    };
    let mut cmd = Command::new(dir.join(exe));
    cmd.creation_flags(DETACHED_PROCESS);
    cmd
}

/// Run below normal priority: when the CPU is busy, the game always goes first. The
/// pktmon processes we start inherit this.
pub fn yield_to_the_game() {
    // SAFETY: plain calls on our own process.
    let _ = unsafe { SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS) };
}

/// For the ping thread: back to normal priority, so a busy CPU does not distort the times.
pub fn keep_thread_responsive() {
    // SAFETY: plain calls on our own thread.
    let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) };
}

/// Held while RocketHUD runs. Two copies would stop each other's pktmon capture. The name is
/// from version 0.1.0, when it was called RocketPing: that one must not run next to it either.
pub struct SingleInstance(HANDLE);

impl SingleInstance {
    /// None if another copy is already running.
    pub fn acquire() -> Option<Self> {
        // SAFETY: a named mutex, only used to see whether the name already exists.
        unsafe {
            let handle = CreateMutexW(None, false, w!("Local\\rocketping-single-instance")).ok()?;
            let exists = GetLastError() == ERROR_ALREADY_EXISTS;
            let guard = Self(handle);
            (!exists).then_some(guard)
        }
    }
}

impl Drop for SingleInstance {
    fn drop(&mut self) {
        // SAFETY: our own handle, closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_copy_is_detected() {
        let first = SingleInstance::acquire();
        assert!(first.is_some());
        assert!(SingleInstance::acquire().is_none());
        drop(first);
        assert!(SingleInstance::acquire().is_some());
    }

    #[test]
    fn tools_come_from_system32() {
        let cmd = system_command("pktmon.exe");
        let path = cmd.get_program().to_string_lossy().to_lowercase();
        assert!(path.ends_with(r"\system32\pktmon.exe"), "{path}");
    }
}
