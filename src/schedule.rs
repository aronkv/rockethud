//! When is a packet capture needed? (pure, unit tested)
//!
//! A capture is by far the most expensive thing this program does. Rocket League opens a
//! new UDP socket for every match and closes it afterwards, and looking at the list of
//! sockets costs almost nothing. So we capture when that list changes:
//! - right away, to find the new server or to confirm that the match is over;
//! - again after 3, 6, 12... seconds while no match server is found (the socket can be
//!   open before the match traffic starts);
//! - once per `safety` interval otherwise, in case something changed on the same socket.

use std::time::{Duration, Instant};

const FIRST_RETRY: Duration = Duration::from_secs(3);

pub struct Schedule {
    ports: Vec<u16>,
    next: Instant,
    retry: Duration,
    safety: Duration,
}

impl Schedule {
    pub fn new(now: Instant, safety: Duration) -> Self {
        Self { ports: Vec::new(), next: now, retry: FIRST_RETRY, safety }
    }

    /// Call this often with the game's current UDP ports: is a capture needed now?
    pub fn due(&mut self, ports: &[u16], now: Instant) -> bool {
        if self.ports != ports {
            self.ports = ports.to_vec();
            self.retry = FIRST_RETRY;
            return true;
        }
        now >= self.next
    }

    /// Call this after each capture. `found`: it showed a match server.
    pub fn done(&mut self, found: bool, now: Instant) {
        let pause = if found { self.safety } else { self.retry.min(self.safety) };
        if !found {
            self.retry = (self.retry * 2).min(self.safety);
        }
        self.next = now + pause;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MENU: [u16; 1] = [55129];
    const MATCH: [u16; 2] = [55129, 64643];

    fn secs(s: u64) -> Duration {
        Duration::from_secs(s)
    }

    #[test]
    fn captures_at_once_when_the_ports_change() {
        let t = Instant::now();
        let mut s = Schedule::new(t, secs(60));
        assert!(s.due(&MENU, t)); // start
        s.done(false, t);
        assert!(!s.due(&MENU, t + secs(1)));
        assert!(s.due(&MATCH, t + secs(1))); // a match socket appeared
        s.done(true, t + secs(1));
        assert!(!s.due(&MATCH, t + secs(60))); // in the match: quiet...
        assert!(s.due(&MATCH, t + secs(61))); // ...until the safety check
        s.done(true, t + secs(61));
        assert!(s.due(&MENU, t + secs(62))); // the socket closed: the match is over
    }

    #[test]
    fn retries_get_rarer_while_nothing_is_found() {
        let mut t = Instant::now();
        let mut s = Schedule::new(t, secs(20));
        assert!(s.due(&MATCH, t));
        for wait in [3, 6, 12, 20, 20] {
            s.done(false, t);
            assert!(!s.due(&MATCH, t + secs(wait - 1)), "too early before {wait} s");
            t += secs(wait);
            assert!(s.due(&MATCH, t), "due after {wait} s");
        }
    }
}
