//! Server selection: which remote `ip:port` is the match server? (pure, unit tested)
//!
//! A candidate must pass all of these:
//! - `min_packets`: enough packets in the capture at all;
//! - `min_rate`: packets per second, so 2 s and 6 s captures are judged alike;
//! - `min_share`: most of the game's UDP traffic to public addresses goes to it;
//! - once a match was seen, `min_rate_ratio` of the match traffic rate learned so far.
//!
//! The last rule fixes the "second port" problem seen in the first real test: the
//! match server also had a quiet side port (18.157.45.142:15026, 16 packets per check
//! against ~480 on the main port). When the match ends and the main port goes silent,
//! that side port is "the best" and passed the old 15-packet threshold, which would
//! have reported a false new match.

use std::net::SocketAddrV4;

/// Counts from one capture.
#[derive(Debug, Clone, Default)]
pub struct CaptureStats {
    /// Remote endpoints, highest count first.
    pub ranked: Vec<(SocketAddrV4, u32)>,
    /// Sum of all counts (game ports <-> public addresses).
    pub total: u32,
    /// How long the capture ran, in seconds.
    pub secs: f64,
}

impl CaptureStats {
    pub fn new(ranked: Vec<(SocketAddrV4, u32)>, secs: f64) -> Self {
        let total = ranked.iter().map(|(_, n)| n).sum();
        Self { ranked, total, secs }
    }
    pub fn count_of(&self, addr: SocketAddrV4) -> u32 {
        self.ranked.iter().find(|(a, _)| *a == addr).map_or(0, |(_, n)| *n)
    }
    /// Packets per second (note: pktmon logs each packet twice, so this is doubled).
    pub fn rate(&self, count: u32) -> f64 {
        if self.secs <= 0.0 { 0.0 } else { f64::from(count) / self.secs }
    }
    /// Fraction (0..1) of the game's public UDP traffic.
    pub fn share(&self, count: u32) -> f64 {
        if self.total == 0 { 0.0 } else { f64::from(count) / f64::from(self.total) }
    }
}

#[derive(Debug, Clone)]
pub struct Rules {
    pub min_packets: u32,
    pub min_rate: f64,
    pub min_share: f64,
    pub min_rate_ratio: f64,
    pub switch_ratio: f64,
}

/// Why a candidate was or was not accepted (shown by --verify and in the debug log).
#[derive(Debug, Clone, PartialEq)]
pub struct Check {
    pub packets_ok: bool,
    pub rate_ok: bool,
    pub share_ok: bool,
    /// None = no match traffic learned yet, so this rule does not apply.
    pub vs_reference_ok: Option<bool>,
}

impl Check {
    pub fn passed(&self) -> bool {
        self.packets_ok && self.rate_ok && self.share_ok && self.vs_reference_ok.unwrap_or(true)
    }
}

pub fn check(cap: &CaptureStats, count: u32, reference_rate: Option<f64>, rules: &Rules) -> Check {
    let rate = cap.rate(count);
    Check {
        packets_ok: count >= rules.min_packets,
        rate_ok: rate >= rules.min_rate,
        share_ok: cap.share(count) >= rules.min_share,
        vs_reference_ok: reference_rate.map(|r| rate >= r * rules.min_rate_ratio),
    }
}

/// What a capture result means for the current state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// No candidate looks like match traffic: no match right now.
    NoServer,
    /// Keep the current server.
    Keep,
    /// We were not in a match, now we are.
    Detected(SocketAddrV4),
    /// A different server IP took over.
    NewServerIp { old: SocketAddrV4, new: SocketAddrV4 },
    /// Same IP, different port (a new match on the same machine).
    NewPort { old: SocketAddrV4, new: SocketAddrV4 },
}

/// `reference_rate`: the match server's packet rate learned during matches so far
/// (None before the first match).
pub fn decide(
    cap: &CaptureStats,
    current: Option<SocketAddrV4>,
    in_match: bool,
    reference_rate: Option<f64>,
    rules: &Rules,
) -> Decision {
    let Some(&(best, best_n)) = cap.ranked.first() else {
        return Decision::NoServer;
    };
    // Never guess: if the strongest flow does not look like match traffic, there is no match.
    if !check(cap, best_n, reference_rate, rules).passed() {
        return Decision::NoServer;
    }
    let cur = match (in_match, current) {
        (true, Some(cur)) => cur,
        _ => return Decision::Detected(best),
    };
    if best == cur {
        return Decision::Keep;
    }
    // Hysteresis: only switch when the new server clearly dominates.
    if f64::from(best_n) > rules.switch_ratio * f64::from(cap.count_of(cur)) {
        if best.ip() == cur.ip() {
            Decision::NewPort { old: cur, new: best }
        } else {
            Decision::NewServerIp { old: cur, new: best }
        }
    } else {
        Decision::Keep
    }
}

/// Smoothed match traffic rate: start with the first value, then move 30 % towards each new one.
pub fn update_reference(reference: Option<f64>, rate: f64) -> f64 {
    match reference {
        None => rate,
        Some(r) => r * 0.7 + rate * 0.3,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addr(s: &str) -> SocketAddrV4 {
        s.parse().unwrap()
    }

    fn rules() -> Rules {
        Rules { min_packets: 15, min_rate: 20.0, min_share: 0.6, min_rate_ratio: 0.25, switch_ratio: 2.0 }
    }

    fn cap(list: &[(&str, u32)], secs: f64) -> CaptureStats {
        CaptureStats::new(list.iter().map(|(a, n)| (addr(a), *n)).collect(), secs)
    }

    const MAIN: &str = "18.157.45.142:9026";
    const SIDE: &str = "18.157.45.142:15026";

    #[test]
    fn basic_rules() {
        let a = addr(MAIN);
        let b = addr("13.38.79.204:9090");
        let r = rules();
        assert_eq!(decide(&cap(&[], 2.0), Some(a), true, None, &r), Decision::NoServer);
        // too few packets / too low rate
        assert_eq!(decide(&cap(&[(MAIN, 14)], 0.5), None, false, None, &r), Decision::NoServer);
        assert_eq!(decide(&cap(&[(MAIN, 30)], 2.0), None, false, None, &r), Decision::NoServer);
        // waiting -> detected
        assert_eq!(decide(&cap(&[(MAIN, 480)], 3.0), Some(a), false, None, &r), Decision::Detected(a));
        // same server -> keep
        assert_eq!(decide(&cap(&[(MAIN, 480), (SIDE, 16)], 3.0), Some(a), true, Some(150.0), &r), Decision::Keep);
        // switch needs more than 2x
        let c = cap(&[("13.38.79.204:9090", 400), (MAIN, 200)], 3.0);
        assert_eq!(decide(&c, Some(a), true, Some(150.0), &r), Decision::Keep);
        let c = cap(&[("13.38.79.204:9090", 450), (MAIN, 50)], 3.0);
        assert_eq!(decide(&c, Some(a), true, Some(150.0), &r), Decision::NewServerIp { old: a, new: b });
    }

    #[test]
    fn quiet_main_port_with_active_side_port_is_not_a_new_match() {
        let r = rules();
        let main = addr(MAIN);
        // The real numbers from the first test: ~480 on the main port, 16 on the side port.
        let in_match = cap(&[(MAIN, 480), (SIDE, 16)], 3.2);
        let reference = update_reference(None, in_match.rate(480)); // ~150/s
        assert_eq!(decide(&in_match, Some(main), true, Some(reference), &r), Decision::Keep);

        // Match ends: the main port is silent, the side port keeps going (100 % share!).
        let after = cap(&[(SIDE, 16)], 3.2);
        assert_eq!(decide(&after, Some(main), true, Some(reference), &r), Decision::NoServer);
        // ...and it must not be "detected" as a match while waiting either.
        assert_eq!(decide(&after, Some(main), false, Some(reference), &r), Decision::NoServer);
        // Even if the tool starts right then, with nothing learned: the rate is too low.
        assert_eq!(decide(&after, None, false, None, &r), Decision::NoServer);

        // A real new match on another port of the same IP is still recognised.
        let next = cap(&[("18.157.45.142:9031", 470), (SIDE, 16)], 3.2);
        assert_eq!(
            decide(&next, Some(main), true, Some(reference), &r),
            Decision::NewPort { old: main, new: addr("18.157.45.142:9031") }
        );
    }

    #[test]
    fn share_rule() {
        // Two equally busy remotes on the game ports: neither is clearly the match server.
        let c = cap(&[("18.157.45.142:9026", 300), ("3.120.1.1:443", 300)], 3.0);
        assert!(!check(&c, 300, None, &rules()).share_ok);
        assert_eq!(decide(&c, None, false, None, &rules()), Decision::NoServer);
    }
}
