//! ICMP echo via IcmpSendEcho (works without raw sockets), rolling statistics and
//! the ping worker thread.

use std::collections::VecDeque;
use std::ffi::c_void;
use std::net::Ipv4Addr;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{GetLastError, HANDLE};
use windows::Win32::NetworkManagement::IpHelper::{
    ICMP_ECHO_REPLY, IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho,
};

use crate::app::AppEvent;
use crate::log;

const PING_TIMEOUT_MS: u32 = 1000;
const IP_REQ_TIMED_OUT: u32 = 11010;

#[derive(Debug, Clone, PartialEq)]
pub enum PingOutcome {
    Reply(u32),
    Timeout,
    Failed(String),
}

/// Owns an ICMP handle. Not Send (HANDLE is a raw pointer), so it is created inside
/// the ping thread and never leaves it.
pub struct IcmpPinger {
    handle: HANDLE,
}

impl IcmpPinger {
    pub fn new() -> windows::core::Result<Self> {
        // SAFETY: no arguments; the handle is closed in Drop.
        let handle = unsafe { IcmpCreateFile()? };
        Ok(Self { handle })
    }

    pub fn ping(&self, ip: Ipv4Addr) -> PingOutcome {
        let data = *b"RocketHUD RocketHUD RocketHUD..."; // 32 bytes payload, like Windows ping
        // Reply buffer: one ICMP_ECHO_REPLY + payload + 8 bytes (documented minimum), with
        // room to spare. u64 elements keep it aligned for the struct cast below.
        let mut reply = [0u64; 64];
        // IPAddr is the address in network byte order, i.e. the octets as they appear in memory.
        let dest = u32::from_ne_bytes(ip.octets());
        // SAFETY: all pointers point to live local buffers with the sizes we pass.
        let n = unsafe {
            IcmpSendEcho(
                self.handle,
                dest,
                data.as_ptr() as *const c_void,
                data.len() as u16,
                None,
                reply.as_mut_ptr() as *mut c_void,
                std::mem::size_of_val(&reply) as u32,
                PING_TIMEOUT_MS,
            )
        };
        if n == 0 {
            // SAFETY: reads the calling thread's last error.
            let err = unsafe { GetLastError() }.0;
            return status_outcome(err);
        }
        // SAFETY: n > 0 means the buffer starts with a filled ICMP_ECHO_REPLY.
        let r = unsafe { &*(reply.as_ptr() as *const ICMP_ECHO_REPLY) };
        if r.Status == 0 {
            PingOutcome::Reply(r.RoundTripTime)
        } else {
            status_outcome(r.Status)
        }
    }
}

impl Drop for IcmpPinger {
    fn drop(&mut self) {
        // SAFETY: the handle came from IcmpCreateFile and is closed once.
        let _ = unsafe { IcmpCloseHandle(self.handle) };
    }
}

fn status_outcome(code: u32) -> PingOutcome {
    match code {
        IP_REQ_TIMED_OUT => PingOutcome::Timeout,
        11002 => PingOutcome::Failed("network unreachable".into()),
        11003 => PingOutcome::Failed("host unreachable".into()),
        11013 => PingOutcome::Failed("TTL expired".into()),
        11050 => PingOutcome::Failed("general failure".into()),
        other => PingOutcome::Failed(format!("error {other}")),
    }
}

/// Per-match statistics plus a rolling window for "recent" loss.
#[derive(Debug, Clone)]
pub struct Stats {
    pub sent: u32,
    pub lost: u32,
    pub ok: u32,
    sum: f64,
    min: u32,
    max: u32,
    prev: Option<u32>,
    jitter_sum: f64,
    jitter_n: u32,
    window: VecDeque<bool>, // true = lost
    window_size: usize,
}

impl Stats {
    pub fn new(window_size: usize) -> Self {
        Self {
            sent: 0,
            lost: 0,
            ok: 0,
            sum: 0.0,
            min: u32::MAX,
            max: 0,
            prev: None,
            jitter_sum: 0.0,
            jitter_n: 0,
            window: VecDeque::new(),
            window_size: window_size.max(1),
        }
    }

    /// `Some(ms)` for a reply, `None` for a lost ping.
    pub fn record(&mut self, rtt: Option<u32>) {
        self.sent += 1;
        match rtt {
            Some(ms) => {
                self.ok += 1;
                self.sum += f64::from(ms);
                self.min = self.min.min(ms);
                self.max = self.max.max(ms);
                // Jitter = mean absolute difference between consecutive successful RTTs.
                if let Some(p) = self.prev {
                    self.jitter_sum += f64::from(ms.abs_diff(p));
                    self.jitter_n += 1;
                }
                self.prev = Some(ms);
            }
            None => self.lost += 1,
        }
        self.window.push_back(rtt.is_none());
        while self.window.len() > self.window_size {
            self.window.pop_front();
        }
    }

    pub fn avg(&self) -> Option<f64> {
        (self.ok > 0).then(|| self.sum / f64::from(self.ok))
    }
    pub fn min(&self) -> Option<u32> {
        (self.ok > 0).then_some(self.min)
    }
    pub fn max(&self) -> Option<u32> {
        (self.ok > 0).then_some(self.max)
    }
    pub fn jitter(&self) -> f64 {
        if self.jitter_n == 0 { 0.0 } else { self.jitter_sum / f64::from(self.jitter_n) }
    }
    pub fn loss_pct(&self) -> f64 {
        if self.sent == 0 { 0.0 } else { 100.0 * f64::from(self.lost) / f64::from(self.sent) }
    }
    pub fn recent_loss_pct(&self) -> f64 {
        if self.window.is_empty() {
            return 0.0;
        }
        let lost = self.window.iter().filter(|l| **l).count();
        100.0 * lost as f64 / self.window.len() as f64
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Quality {
    Good,
    Warn,
    Bad,
}

/// Worst of the ping colour and the recent-loss colour. Pure timeouts do not count as
/// loss until at least one reply arrived in this match (the server may block ICMP).
pub fn quality(last_rtt: Option<u32>, stats: &Stats, warn_ms: u32, bad_ms: u32, bad_loss_pct: f64) -> Quality {
    let ping_q = match last_rtt {
        Some(ms) if ms >= bad_ms => Quality::Bad,
        Some(ms) if ms >= warn_ms => Quality::Warn,
        _ => Quality::Good,
    };
    let recent = stats.recent_loss_pct();
    let loss_q = if stats.ok == 0 {
        Quality::Good
    } else if recent >= bad_loss_pct {
        Quality::Bad
    } else if recent > 0.0 {
        Quality::Warn
    } else {
        Quality::Good
    };
    ping_q.max(loss_q)
}

pub enum PingCmd {
    /// New target (None = pause). The generation number lets the app ignore late
    /// results that belong to the previous match.
    Target(Option<Ipv4Addr>, u64),
    Stop,
}

pub fn spawn_worker(interval: Duration, rx: Receiver<PingCmd>, tx: Sender<AppEvent>) -> JoinHandle<()> {
    thread::Builder::new()
        .name("ping".into())
        .spawn(move || worker_loop(interval, rx, tx))
        .expect("failed to spawn ping thread")
}

fn worker_loop(interval: Duration, rx: Receiver<PingCmd>, tx: Sender<AppEvent>) {
    let pinger = match IcmpPinger::new() {
        Ok(p) => p,
        Err(e) => {
            log::debug(&format!("IcmpCreateFile failed: {e}"));
            let _ = tx.send(AppEvent::PingUnavailable(e.to_string()));
            return;
        }
    };
    crate::system::keep_thread_responsive();
    let mut target: Option<(Ipv4Addr, u64)> = None;
    loop {
        let started = Instant::now();
        if let Some((ip, generation)) = target {
            let outcome = pinger.ping(ip);
            log::debug(&format!("ping {ip}: {outcome:?}"));
            if tx.send(AppEvent::Ping { generation, outcome }).is_err() {
                return;
            }
        }
        // Wait for the rest of the interval, but react to commands at once.
        // With no target we just block until a command arrives.
        let wait = if target.is_some() {
            interval.saturating_sub(started.elapsed())
        } else {
            Duration::from_secs(3600)
        };
        match rx.recv_timeout(wait) {
            Ok(PingCmd::Target(ip, generation)) => {
                log::debug(&format!("ping target -> {ip:?} (generation {generation})"));
                target = ip.map(|ip| (ip, generation));
            }
            Ok(PingCmd::Stop) | Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stats_basic() {
        let mut s = Stats::new(30);
        for r in [Some(20), Some(22), None, Some(21)] {
            s.record(r);
        }
        assert_eq!((s.sent, s.lost, s.ok), (4, 1, 3));
        assert_eq!(s.min(), Some(20));
        assert_eq!(s.max(), Some(22));
        assert!((s.avg().unwrap() - 21.0).abs() < 1e-9);
        // diffs: |22-20| = 2, |21-22| = 1 -> 1.5
        assert!((s.jitter() - 1.5).abs() < 1e-9);
        assert!((s.recent_loss_pct() - 25.0).abs() < 1e-9);
    }

    #[test]
    fn window_rolls() {
        let mut s = Stats::new(2);
        s.record(None);
        s.record(Some(10));
        s.record(Some(10));
        assert_eq!(s.recent_loss_pct(), 0.0);
        assert_eq!(s.lost, 1);
    }

    #[test]
    fn quality_rules() {
        let mut s = Stats::new(30);
        // timeouts only: stay good (server may block ICMP)
        s.record(None);
        assert_eq!(quality(None, &s, 50, 100, 5.0), Quality::Good);
        s.record(Some(30));
        // 1 of 2 lost = 50% -> bad
        assert_eq!(quality(Some(30), &s, 50, 100, 5.0), Quality::Bad);
        let mut s = Stats::new(30);
        s.record(Some(60));
        assert_eq!(quality(Some(60), &s, 50, 100, 5.0), Quality::Warn);
        s.record(Some(120));
        assert_eq!(quality(Some(120), &s, 50, 100, 5.0), Quality::Bad);
    }
}
