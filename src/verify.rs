//! `--verify`: one run that prints the evidence that the measurement is right, then a
//! verdict. Same building blocks as the live mode (capture, selection, geo, ICMP),
//! but run once, in order, with every intermediate number printed.

use std::net::SocketAddrV4;
use std::time::{Duration, Instant};

use anyhow::Result;

use crate::capture::{self, CaptureSource, PktmonCapture};
use crate::config::Settings;
use crate::geo::{self, LocationSettings};
use crate::ping::{IcmpPinger, PingOutcome, Stats};
use crate::select::{self, Decision};
use crate::log;

const VERIFY_PINGS: u32 = 20;
const VERIFY_PING_GAP: Duration = Duration::from_millis(250);
/// ip-api and the AWS region are both "data-centre city" level; more apart than this
/// means one of them is wrong.
const MAX_GEO_DISAGREEMENT_KM: f64 = 300.0;
/// Light in optical fibre travels at about 200,000 km/s, i.e. 200 km per ms.
const FIBRE_KM_PER_MS: f64 = 200.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    Pass,
    Warn,
    Fail,
}

impl Status {
    fn tag(self) -> &'static str {
        match self {
            Status::Pass => "PASS",
            Status::Warn => "WARN",
            Status::Fail => "FAIL",
        }
    }
}

/// Lowest possible round-trip time over a straight line of `km` (there and back).
pub fn physical_min_rtt_ms(km: f64) -> f64 {
    2.0 * km / FIBRE_KM_PER_MS
}

/// A measured minimum RTT below the physical limit means the server is closer than
/// the location says. Both positions are approximate (city level), so allow 10 % + 1 ms.
pub fn physics_status(min_rtt_ms: f64, km: f64) -> Status {
    if min_rtt_ms + 1.0 < physical_min_rtt_ms(km) * 0.9 { Status::Fail } else { Status::Pass }
}

pub fn geo_agreement_status(apart_km: Option<f64>) -> Status {
    match apart_km {
        Some(d) if d <= MAX_GEO_DISAGREEMENT_KM => Status::Pass,
        _ => Status::Warn,
    }
}

pub fn share_status(share: f64) -> Status {
    if share >= 0.9 { Status::Pass } else { Status::Warn }
}

pub fn verdict(statuses: &[Status]) -> &'static str {
    match statuses.iter().max() {
        Some(Status::Fail) => "FAILED - at least one check contradicts the measurement",
        Some(Status::Warn) => "PLAUSIBLE - no contradiction, but see the warnings",
        _ => "VERIFIED - all checks agree",
    }
}

fn yes_no(ok: bool) -> &'static str {
    if ok { "yes" } else { "NO" }
}

pub fn run(cfg: &Settings, game_ports: &[u16]) -> Result<()> {
    let rules = cfg.rules();
    let mut results: Vec<(Status, String)> = Vec::new();

    println!("\n[1] Game traffic");
    println!("    Local UDP ports owned by RocketLeague.exe: {game_ports:?}");
    println!("    Capturing for {} s - be in an online match (not training or a menu)...", cfg.capture_sec);
    let mut cap = PktmonCapture::new();
    cap.start(game_ports)?;
    let started = Instant::now();
    std::thread::sleep(Duration::from_secs(cfg.capture_sec));
    let secs = started.elapsed().as_secs_f64();
    let flows = cap.stop_and_read()?;
    let stats = capture::capture_stats(&flows, game_ports, secs);
    println!(
        "    {} packets between the game's ports and public addresses in {secs:.1} s (pktmon logs each packet twice).",
        stats.total
    );
    println!("    {:<22} {:>8} {:>9} {:>7}", "remote", "packets", "per sec", "share");
    for (addr, n) in stats.ranked.iter().take(10) {
        println!(
            "    {:<22} {n:>8} {:>9.1} {:>6.1}%",
            addr.to_string(),
            stats.rate(*n),
            stats.share(*n) * 100.0
        );
    }

    let server: SocketAddrV4 = match select::decide(&stats, None, false, None, &rules) {
        Decision::Detected(s) => s,
        _ => {
            if let Some(&(a, n)) = stats.ranked.first() {
                let c = select::check(&stats, n, None, &rules);
                println!(
                    "    Strongest flow {a}: packets >= {}: {} | rate >= {}/s: {} | share >= {:.0}%: {}",
                    rules.min_packets,
                    yes_no(c.packets_ok),
                    rules.min_rate,
                    yes_no(c.rate_ok),
                    rules.min_share * 100.0,
                    yes_no(c.share_ok)
                );
            }
            println!("\nVERDICT: INCONCLUSIVE - no match server traffic. Start an online match and run --verify again.");
            return Ok(());
        }
    };
    let n = stats.count_of(server);
    let share = stats.share(n);
    println!(
        "    Chosen server: {server}  ({n} packets, {:.0}/s, {:.1}% of the game's traffic)",
        stats.rate(n),
        share * 100.0
    );
    results.push((share_status(share), format!("{:.1}% of the game's UDP traffic goes to {server}", share * 100.0)));

    println!("\n[2] Server location");
    let ip = *server.ip();
    let (info, _) = geo::lookup_server(ip);
    println!("    Reverse DNS : {}", info.host.as_deref().unwrap_or("(none)"));
    let region = info.aws_region.as_deref().and_then(geo::region_info);
    match (&info.aws_region, region) {
        (Some(code), Some(r)) => println!("    AWS region  : {code} = {}, {} ({:.2}, {:.2})", r.city, r.country, r.lat, r.lon),
        (Some(code), None) => println!("    AWS region  : {code} (not in the region table)"),
        _ => println!("    AWS region  : unknown (no EC2 hostname)"),
    }
    println!("    ip-api      : {}", info.location.as_deref().unwrap_or("lookup failed"));
    let apart = match (info.coords, region) {
        (Some(c), Some(r)) => {
            let d = geo::haversine_km(c, (r.lat, r.lon));
            println!("    ip-api position vs AWS region city: {d:.0} km apart");
            Some(d)
        }
        _ => None,
    };
    results.push((
        geo_agreement_status(apart),
        match apart {
            Some(d) => format!("reverse-DNS region and IP geolocation agree within {d:.0} km"),
            None => "could not cross-check the location (no AWS region or no ip-api position)".into(),
        },
    ));

    println!("\n[3] Your location and distance");
    let me = geo::my_location_named(&LocationSettings::from_settings(cfg));
    let distance = match (&me, info.coords) {
        (Ok(me), Some(c)) => {
            let km = geo::haversine_km((me.lat, me.lon), c);
            println!("    From {} : ~{} km straight line", me.label, geo::thousands(km.round() as u64));
            Some(km)
        }
        (Err(e), _) => {
            println!("    Your location is unknown: {e}");
            None
        }
        (_, None) => {
            println!("    Server position unknown");
            None
        }
    };

    println!("\n[4] ICMP ping ({VERIFY_PINGS} pings)");
    let pinger = IcmpPinger::new()?;
    let mut ping_stats = Stats::new(VERIFY_PINGS as usize);
    for _ in 0..VERIFY_PINGS {
        let t = Instant::now();
        let outcome = pinger.ping(ip);
        log::debug(&format!("verify ping {ip}: {outcome:?}"));
        ping_stats.record(match outcome {
            PingOutcome::Reply(ms) => Some(ms),
            _ => None,
        });
        std::thread::sleep(VERIFY_PING_GAP.saturating_sub(t.elapsed()));
    }
    match (ping_stats.min(), ping_stats.avg(), ping_stats.max()) {
        (Some(min), Some(avg), Some(max)) => {
            println!(
                "    RTT min {min} / avg {avg:.1} / max {max} ms, jitter {:.1}, lost {}/{}",
                ping_stats.jitter(),
                ping_stats.lost,
                ping_stats.sent
            );
            results.push((Status::Pass, format!("ICMP replies from {ip} ({} of {})", ping_stats.ok, ping_stats.sent)));
            if let Some(km) = distance {
                let phys = physical_min_rtt_ms(km);
                println!(
                    "    Physical minimum for ~{} km (light in fibre, there and back): {phys:.1} ms",
                    geo::thousands(km.round() as u64)
                );
                let st = physics_status(f64::from(min), km);
                let text = if st == Status::Pass {
                    format!("min RTT {min} ms >= physical minimum {phys:.1} ms (real routes are longer than a straight line)")
                } else {
                    format!("min RTT {min} ms is BELOW the physical minimum {phys:.1} ms: the server must be closer than its location says")
                };
                results.push((st, text));
            } else {
                results.push((Status::Warn, "no distance, so no physics check".into()));
            }
        }
        _ => {
            println!("    No replies: the server may block ICMP (IP and location are still valid).");
            results.push((Status::Warn, "no ICMP replies, so no ping or physics check".into()));
        }
    }

    println!("\n[5] Checks");
    for (st, text) in &results {
        println!("    {}  {text}", st.tag());
    }
    let statuses: Vec<Status> = results.iter().map(|(s, _)| *s).collect();
    let v = verdict(&statuses);
    println!("\nVERDICT: {v}");
    println!("Note: ICMP ping can differ a little from the in-game ping, which the game measures over UDP.");
    log::debug(&format!("verify verdict: {v}"));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn physics() {
        // ~830 km -> 8.3 ms minimum round trip
        assert!((physical_min_rtt_ms(830.0) - 8.3).abs() < 1e-9);
        assert_eq!(physics_status(16.0, 830.0), Status::Pass);
        // 2 ms to a server "1,300 km away" is impossible
        assert_eq!(physics_status(2.0, 1300.0), Status::Fail);
        // borderline values inside the tolerance pass
        assert_eq!(physics_status(7.0, 830.0), Status::Pass);
    }

    #[test]
    fn verdicts() {
        assert!(verdict(&[Status::Pass, Status::Pass]).starts_with("VERIFIED"));
        assert!(verdict(&[Status::Pass, Status::Warn]).starts_with("PLAUSIBLE"));
        assert!(verdict(&[Status::Warn, Status::Fail]).starts_with("FAILED"));
        assert_eq!(geo_agreement_status(Some(1.0)), Status::Pass);
        assert_eq!(geo_agreement_status(Some(900.0)), Status::Warn);
        assert_eq!(geo_agreement_status(None), Status::Warn);
        assert_eq!(share_status(0.97), Status::Pass);
        assert_eq!(share_status(0.7), Status::Warn);
    }
}
