//! Optional debug log, enabled with `--debug`.
//!
//! When the log is not initialised, `debug()` does nothing, so the rest of the
//! program can call it freely without checking a flag first.

use std::fs::File;
use std::io::Write;
use std::net::Ipv4Addr;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use regex::Regex;

use crate::parse::is_public;

// A global is acceptable here: the log is written from several threads and is
// set up exactly once at startup. OnceLock + Mutex makes that safe.
static LOG: OnceLock<Mutex<File>> = OnceLock::new();

pub fn init(path: &Path) -> std::io::Result<()> {
    let file = File::create(path)?;
    let _ = LOG.set(Mutex::new(file));
    Ok(())
}

pub fn enabled() -> bool {
    LOG.get().is_some()
}

/// Write a (possibly multi-line) message. Each line gets a timestamp and the thread name.
pub fn debug(msg: &str) {
    let Some(lock) = LOG.get() else { return };
    let Ok(mut file) = lock.lock() else { return };
    let ts = chrono::Local::now().format("%H:%M:%S%.3f");
    let thread = std::thread::current();
    let name = thread.name().unwrap_or("?");
    for line in msg.lines() {
        let _ = writeln!(file, "{ts} [{name}] {line}");
    }
    let _ = file.flush();
}

/// Remove personal data from a capture sample line before it goes into the log.
/// The sample only exists to check the text format, so every address is replaced:
/// MACs are masked, private IPv4 -> 192.168.0.100, public IPv4 -> 203.0.113.10 (a
/// documentation range). The game server still appears in the candidate table.
pub fn sanitize(line: &str) -> String {
    static MAC: OnceLock<Regex> = OnceLock::new();
    static IP: OnceLock<Regex> = OnceLock::new();
    let mac = MAC.get_or_init(|| Regex::new(r"\b[0-9A-Fa-f]{2}(?:-[0-9A-Fa-f]{2}){5}\b").unwrap());
    let ip = IP.get_or_init(|| Regex::new(r"\d{1,3}(?:\.\d{1,3}){3}").unwrap());

    let no_mac = mac.replace_all(line, "XX-XX-XX-XX-XX-XX");
    ip.replace_all(&no_mac, |caps: &regex::Captures| {
        let text = &caps[0];
        match text.parse::<Ipv4Addr>() {
            // Keep valid addresses of the same kind so the line still parses like a real one.
            Ok(addr) if !is_public(addr) => "192.168.0.100".to_string(),
            Ok(_) => "203.0.113.10".to_string(),
            Err(_) => text.to_string(),
        }
    })
    .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_masks_mac_and_private_ip() {
        let line = "  12-34-56-78-9A-BC > BB-BB-BB-BB-BB-BB, length 106: 18.157.27.146.9061 > 10.1.2.3.61757: UDP";
        let out = sanitize(line);
        assert!(!out.contains("12-34-56"));
        assert!(!out.contains("10.1.2.3"));
        assert!(!out.contains("18.157.27.146"));
        assert!(out.contains("203.0.113.10.9061 > 192.168.0.100.61757"));
    }
}
