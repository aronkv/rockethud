//! Packet capture behind a small trait, plus the capture worker thread.
//!
//! `PktmonCapture` drives the built-in Windows `pktmon.exe`. The rest of the program
//! only sees `CaptureSource`, so another backend (Npcap, ETW) can replace it later.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};

use crate::app::AppEvent;
use crate::parse::{self, Flow};
use crate::schedule::Schedule;
use crate::select::{self, CaptureStats, Rules};
use crate::system::system_command;
use crate::{log, ports};

pub trait CaptureSource {
    /// Start capturing UDP packets of these local ports (returns immediately).
    fn start(&mut self, ports: &[u16]) -> Result<()>;
    /// Stop capturing and return the packets seen since `start`.
    fn stop_and_read(&mut self) -> Result<Vec<Flow>>;
}

/// Set once pktmon was started by us, so the emergency cleanup does not stop a
/// pktmon session of another tool when we never used it.
static PKTMON_USED: AtomicBool = AtomicBool::new(false);

/// Our own temp folder, unique per process so two copies cannot clash. pktmon runs in it:
/// in memory mode it ignores `--file-name` and always writes PktMon.etl to the current folder.
fn temp_folder() -> PathBuf {
    std::env::temp_dir().join(format!("rocketping-{}", std::process::id()))
}

fn remove_temp_files() {
    let _ = std::fs::remove_dir_all(temp_folder());
}

fn pktmon(args: &[&str]) -> Result<(i32, String)> {
    let folder = temp_folder();
    std::fs::create_dir_all(&folder).with_context(|| format!("cannot create {}", folder.display()))?;
    run(system_command("pktmon.exe").args(args).current_dir(folder))
}
/// Called from the Ctrl+C handler, the panic hook and at exit: stop pktmon and delete
/// the temp files. Safe to call more than once.
pub fn emergency_cleanup() {
    if PKTMON_USED.swap(false, Ordering::SeqCst) {
        let _ = pktmon(&["stop"]);
        let _ = pktmon(&["filter", "remove"]);
    }
    remove_temp_files();
}

/// Run a command, log it with exit code and output, return (exit code, output).
fn run(cmd: &mut Command) -> Result<(i32, String)> {
    let shown = format!("{cmd:?}");
    let out = cmd.output().with_context(|| format!("could not run {shown}"))?;
    let code = out.status.code().unwrap_or(-1);
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    log::debug(&format!("> {shown}  (exit {code})\n{}", text.trim_end()));
    Ok((code, text))
}

/// Keep the recording small: in memory (written to the file on stop), at most 8 MB, only
/// the packet events, and of each packet only the headers. Measured on a 20-thread CPU:
/// 7 MB of RAM instead of 640 MB, with the same packets. (A small `--file-size` without
/// memory mode loses most of them.)
const SMALL: [&str; 8] =
    ["--log-mode", "memory", "--file-size", "8", "--pkt-size", "64", "--flags", "0x010"];
/// pktmon accepts up to 32 filters.
const MAX_FILTERS: usize = 32;

pub struct PktmonCapture {
    running: bool,
    /// Ports pktmon currently filters on (filters stay set between captures).
    /// None = we have not cleaned up leftovers of an earlier run yet.
    filtered: Option<Vec<u16>>,
    logged_sample: bool,
}

impl PktmonCapture {
    pub fn new() -> Self {
        Self { running: false, filtered: None, logged_sample: false }
    }

    /// Let pktmon report only UDP packets of the game's ports, not the whole PC's traffic.
    fn set_filters(&mut self, ports: &[u16]) -> Result<()> {
        if self.filtered.as_deref() == Some(ports) {
            return Ok(());
        }
        if self.filtered.is_none() {
            pktmon(&["stop"])?; // leftover of a crashed run
        }
        pktmon(&["filter", "remove"])?;
        if ports.len() <= MAX_FILTERS {
            for port in ports {
                pktmon(&["filter", "add", "RocketPing", "-t", "UDP", "-p", &port.to_string()])?;
            }
        }
        self.filtered = Some(ports.to_vec());
        Ok(())
    }
}

impl CaptureSource for PktmonCapture {
    fn start(&mut self, ports: &[u16]) -> Result<()> {
        PKTMON_USED.store(true, Ordering::SeqCst);
        remove_temp_files();
        self.set_filters(ports)?;
        let (mut code, _) = pktmon(&[&["start", "--capture", "--comp", "nics"], &SMALL[..]].concat())?;
        if code != 0 {
            log::debug("pktmon start with our options failed, retrying with the defaults");
            self.filtered = None; // start clean next time
            (code, _) = pktmon(&["start", "--capture"])?;
        }
        if code != 0 {
            bail!("pktmon failed to start (exit {code}). It needs Windows 10 1809+ and admin rights. Run with --debug for details.");
        }
        self.running = true;
        Ok(())
    }

    fn stop_and_read(&mut self) -> Result<Vec<Flow>> {
        pktmon(&["stop"])?;
        self.running = false;

        let started = Instant::now();
        pktmon(&["etl2txt", "PktMon.etl", "-o", "PktMon.txt"])?;
        let bytes = std::fs::read(temp_folder().join("PktMon.txt")).context("pktmon etl2txt produced no text file")?;
        remove_temp_files();

        let (text, encoding) = parse::decode_text(&bytes);
        let udp = parse::parse_udp_flows(&text);
        log::debug(&format!(
            "capture text: {} bytes, {} chars, encoding {encoding}, etl2txt took {} ms, UDP matches: {}",
            bytes.len(),
            text.len(),
            started.elapsed().as_millis(),
            udp.len()
        ));

        if log::enabled() && !self.logged_sample {
            self.logged_sample = true;
            let mut sample = String::from("--- first 30 lines of the capture (MACs and private IPs masked) ---\n");
            for line in text.lines().take(30) {
                sample.push_str(&log::sanitize(line));
                sample.push('\n');
            }
            log::debug(&sample);
        }

        if udp.is_empty() {
            let any = parse::parse_any_flows(&text);
            log::debug(&format!("no UDP matches, any-protocol matches: {}", any.len()));
            return Ok(any);
        }
        Ok(udp)
    }
}

impl Drop for PktmonCapture {
    // Cleanup guard: never leave pktmon running when the capture object goes away.
    fn drop(&mut self) {
        if self.running {
            let _ = pktmon(&["stop"]);
        }
        remove_temp_files();
    }
}

pub struct CaptureTiming {
    pub recheck_capture_sec: u64,
    pub safety_check_sec: u64,
}

/// How often the list of the game's sockets is checked (cheap).
const PORT_POLL: Duration = Duration::from_secs(1);

/// Background thread: captures when the game's sockets change (see schedule.rs) and sends
/// the results to the app as events; the ping loop never waits on this.
/// To stop it, set `shutdown` and unpark the thread.
pub fn spawn_worker(
    timing: CaptureTiming,
    rules: Rules,
    tx: Sender<AppEvent>,
    shutdown: Arc<AtomicBool>,
) -> JoinHandle<()> {
    thread::Builder::new()
        .name("capture".into())
        .spawn(move || worker_loop(timing, rules, tx, shutdown))
        .expect("failed to spawn capture thread")
}

fn worker_loop(timing: CaptureTiming, rules: Rules, tx: Sender<AppEvent>, shutdown: Arc<AtomicBool>) {
    let mut capture = PktmonCapture::new();
    let mut schedule = Schedule::new(Instant::now(), Duration::from_secs(timing.safety_check_sec));
    let mut initial = true;
    let mut pids = ports::game_pids();
    let mut ports = Vec::new();
    loop {
        if !initial && !sleep_unless_shutdown(PORT_POLL, &shutdown) {
            return;
        }
        let fresh = ports::game_udp_ports(&pids);
        if fresh.is_empty() {
            // No sockets at all: was the game closed? (Listing all processes is slower, so
            // only then.) If it still runs, keep the old port list.
            pids = ports::game_pids();
            if pids.is_empty() {
                log::debug("game process not found");
                let _ = tx.send(AppEvent::GameClosed);
                return;
            }
        } else {
            ports = fresh;
        }
        if !schedule.due(&ports, Instant::now()) {
            continue;
        }
        log::debug(&format!("game pids {pids:?}, UDP ports {ports:?}"));

        if let Err(e) = capture.start(&ports) {
            let _ = tx.send(AppEvent::CaptureFailed { initial, error: format!("{e:#}") });
            schedule.done(false, Instant::now());
            initial = false;
            continue;
        }
        let started = Instant::now();
        // Returning here drops `capture`, whose Drop stops pktmon.
        if !sleep_unless_shutdown(Duration::from_secs(timing.recheck_capture_sec), &shutdown) {
            return;
        }
        // Capture length = from a running pktmon until we ask it to stop.
        let capture_secs = started.elapsed().as_secs_f64();

        let mut found = false;
        let event = match capture.stop_and_read() {
            Ok(flows) => {
                let stats = capture_stats(&flows, &ports, capture_secs);
                let mut table = format!(
                    "candidates ({} flows parsed, {:.1} s, {} packets on game ports):",
                    flows.len(),
                    stats.secs,
                    stats.total
                );
                for (addr, n) in stats.ranked.iter().take(8) {
                    table.push_str(&format!(
                        "\n  {:<22} {n:>6} packets  {:>6.1}/s  {:>5.1}%",
                        addr.to_string(),
                        stats.rate(*n),
                        stats.share(*n) * 100.0
                    ));
                }
                let both_pub = parse::count_both_public_on_game_port(&flows, &ports);
                if both_pub > 0 {
                    table.push_str(&format!("\n  note: {both_pub} packets on a game port with both sides public (not counted)"));
                }
                log::debug(&table);
                found = stats.ranked.first().is_some_and(|&(_, n)| select::check(&stats, n, None, &rules).passed());
                AppEvent::CaptureDone { initial, stats }
            }
            Err(e) => AppEvent::CaptureFailed { initial, error: format!("{e:#}") },
        };
        if tx.send(event).is_err() {
            return; // app is gone
        }
        schedule.done(found, Instant::now());
        initial = false;
    }
}

/// Count, rank and summarise the flows of one capture.
pub fn capture_stats(flows: &[Flow], ports: &[u16], secs: f64) -> CaptureStats {
    let counts = parse::count_remotes(flows, ports);
    CaptureStats::new(parse::rank(&counts), secs)
}

/// Sleep until the time is over or the thread is unparked for shutdown. Returns false if
/// shutdown was requested.
fn sleep_unless_shutdown(total: Duration, shutdown: &AtomicBool) -> bool {
    let end = Instant::now() + total;
    while !shutdown.load(Ordering::SeqCst) {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return true;
        }
        thread::park_timeout(left);
    }
    false
}
