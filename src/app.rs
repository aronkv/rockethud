//! The state machine. Workers send `AppEvent`s; `App::handle` updates the state and
//! the seven panel rows. The UI only reads `App::rows`.

use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use crate::config::Settings;
use crate::geo::{self, MyLocation, ServerInfo};
use crate::log;
use crate::select::{self, CaptureStats, Decision};
use crate::ping::{self, PingCmd, PingOutcome, Quality, Stats};

/// Messages from the worker threads.
pub enum AppEvent {
    CaptureDone { initial: bool, stats: CaptureStats },
    CaptureFailed { initial: bool, error: String },
    GameClosed,
    Ping { generation: u64, outcome: PingOutcome },
    PingUnavailable(String),
    ServerInfo { ip: Ipv4Addr, info: ServerInfo },
    MyLocation(Result<MyLocation, String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Listening,
    InMatch,
    Waiting,
}

/// What an overlay line shows (the settings can switch lines off).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    Status,
    Server,
    Location,
    Ping,
    Warning,
}

/// Colour of a row, independent of the UI library (the overlay will reuse it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    White,
    Gray,
    Cyan,
    Green,
    Yellow,
    DarkYellow,
    Red,
    Magenta,
}

#[derive(Debug, Clone)]
pub struct Row {
    pub text: String,
    pub tone: Tone,
}

// Row indexes.
pub const STATUS: usize = 0;
pub const SERVER: usize = 1;
pub const LOCATION: usize = 2;
pub const DISTANCE: usize = 3;
pub const PING: usize = 4;
pub const EVENT: usize = 5;
// Row 6 is the Info row; it is set once in App::new and never changes.
pub const ROW_COUNT: usize = 7;

const WAITING_TEXT: &str = "Waiting for a match (training / lobby / menu: no game server traffic)";
const ALERT_COOLDOWN: Duration = Duration::from_secs(10);

/// Set by the Ctrl+C / console-close handler; both UI loops check it and quit cleanly.
pub static QUIT_REQUESTED: AtomicBool = AtomicBool::new(false);

pub enum StopReason {
    UserQuit,
    GameClosed,
    Fatal(String),
}

/// Stats of one finished (or current) match, for the summary on quit.
pub struct MatchSummary {
    pub server: SocketAddrV4,
    pub stats: Stats,
}

pub struct App {
    cfg: Settings,
    pub phase: Phase,
    pub rows: [Row; ROW_COUNT],
    server: Option<SocketAddrV4>,
    info: Option<ServerInfo>,
    my_loc: Option<Result<MyLocation, String>>, // None = still looking
    stats: Stats,
    generation: u64,
    was_bad: bool,
    last_alert: Option<Instant>,
    noted_icmp: bool,
    /// Match server packet rate learned during matches (see select.rs).
    reference_rate: Option<f64>,
    /// Compact ping line for the overlay, set on every ping result.
    ping_compact: Option<(String, Tone)>,
    /// Warning text while the connection is bad (red overlay line).
    alert: Option<String>,
    pub finished: Vec<MatchSummary>,
    pub stop: Option<StopReason>,
    ping_tx: Sender<PingCmd>,
    geo_tx: Sender<Ipv4Addr>,
}

fn row(text: impl Into<String>, tone: Tone) -> Row {
    Row { text: text.into(), tone }
}

fn now_hms() -> String {
    chrono::Local::now().format("%H:%M:%S").to_string()
}

impl App {
    pub fn new(cfg: Settings, ping_tx: Sender<PingCmd>, geo_tx: Sender<Ipv4Addr>) -> Self {
        let info_text = format!(
            "Q = quit | ping every {} ms | ICMP ping can differ from in-game ping",
            cfg.ping_interval_ms
        );
        let stats = Stats::new(cfg.loss_window as usize);
        Self {
            phase: Phase::Listening,
            rows: [
                row("Listening to game traffic...", Tone::Cyan),
                row("-", Tone::Gray),
                row("-", Tone::Gray),
                row("looking up your location...", Tone::Gray),
                row("-", Tone::Gray),
                row("-", Tone::Gray),
                row(info_text, Tone::Gray),
            ],
            cfg,
            server: None,
            info: None,
            my_loc: None,
            stats,
            generation: 0,
            was_bad: false,
            last_alert: None,
            noted_icmp: false,
            reference_rate: None,
            ping_compact: None,
            alert: None,
            finished: Vec::new(),
            stop: None,
            ping_tx,
            geo_tx,
        }
    }

    /// Settings changed in the settings window (thresholds apply from the next ping).
    pub fn apply_settings(&mut self, s: &Settings) {
        self.cfg = s.clone();
    }

    /// True when a shown place name came from OpenStreetMap (needs attribution).
    pub fn uses_osm(&self) -> bool {
        matches!(&self.my_loc, Some(Ok(me)) if me.from_osm)
    }

    /// Straight-line distance to the current server, if both positions are known.
    fn distance_km(&self) -> Option<f64> {
        let me = self.my_loc.as_ref()?.as_ref().ok()?;
        let server = self.info.as_ref()?.coords?;
        Some(geo::haversine_km((me.lat, me.lon), server))
    }

    /// The compact lines for the overlay (same colour rules as the panel):
    /// in a match ip:port  ~N km, location, ping line, and a red warning line
    /// only while the connection is bad; otherwise one grey status line.
    pub fn overlay_lines(&self) -> Vec<(LineKind, String, Tone)> {
        match (self.phase, self.server) {
            (Phase::InMatch, Some(server)) => {
                let mut lines = Vec::new();
                let first = match self.distance_km() {
                    Some(km) => format!("{server}   ~{} km", geo::thousands(km.round() as u64)),
                    None => server.to_string(),
                };
                lines.push((LineKind::Server, first, Tone::White));
                if let Some(loc) = self.info.as_ref().and_then(|i| i.location.clone()) {
                    lines.push((LineKind::Location, loc, Tone::White));
                }
                let (ping, tone) =
                    self.ping_compact.clone().unwrap_or_else(|| ("ping: waiting for the first reply...".into(), Tone::Gray));
                lines.push((LineKind::Ping, ping, tone));
                if let Some(a) = &self.alert {
                    lines.push((LineKind::Warning, a.clone(), Tone::Red));
                }
                lines
            }
            (Phase::Listening, _) => {
                vec![(LineKind::Status, "RocketPing: listening for game traffic...".into(), Tone::Gray)]
            }
            _ => vec![(LineKind::Status, "RocketPing: waiting for a match".into(), Tone::Gray)],
        }
    }

    fn set(&mut self, i: usize, text: impl Into<String>, tone: Tone) {
        self.rows[i] = row(text, tone);
    }

    fn event(&mut self, text: &str, tone: Tone) {
        log::debug(&format!("EVENT: {text}"));
        self.set(EVENT, format!("{}  {text}", now_hms()), tone);
    }

    pub fn handle(&mut self, ev: AppEvent) {
        match ev {
            AppEvent::CaptureDone { initial, stats } => self.on_capture(initial, &stats),
            AppEvent::CaptureFailed { initial, error } => {
                log::debug(&format!("capture failed (initial={initial}): {error}"));
                if initial {
                    self.stop = Some(StopReason::Fatal(error));
                } else {
                    self.event(&format!("Match check failed, will retry: {error}"), Tone::Yellow);
                }
            }
            AppEvent::GameClosed => {
                self.set(STATUS, "Rocket League was closed - stopping.", Tone::Yellow);
                self.stop = Some(StopReason::GameClosed);
            }
            AppEvent::Ping { generation, outcome } => self.on_ping(generation, outcome),
            AppEvent::PingUnavailable(e) => self.event(&format!("ICMP ping is unavailable: {e}"), Tone::Red),
            AppEvent::ServerInfo { ip, info } => {
                if self.server.map(|s| *s.ip()) == Some(ip) {
                    self.info = Some(info);
                    self.refresh_server_rows();
                }
            }
            AppEvent::MyLocation(r) => {
                self.my_loc = Some(r);
                self.refresh_server_rows();
            }
        }
    }

    fn on_capture(&mut self, initial: bool, cap: &CaptureStats) {
        let in_match = self.phase == Phase::InMatch;
        let rules = self.cfg.rules();
        let decision = select::decide(cap, self.server, in_match, self.reference_rate, &rules);
        let best = cap.ranked.first().map(|&(a, n)| (a, n, select::check(cap, n, self.reference_rate, &rules)));
        log::debug(&format!(
            "check: phase={:?} current={:?} reference={:?}/s best={best:?} -> {decision:?}",
            self.phase, self.server, self.reference_rate.map(|r| r.round())
        ));
        // Learn the match traffic rate from the server we are (or will be) in a match with.
        let matched = match decision {
            Decision::Keep => self.server,
            Decision::Detected(s) | Decision::NewServerIp { new: s, .. } | Decision::NewPort { new: s, .. } => Some(s),
            Decision::NoServer => None,
        };
        if let Some(s) = matched {
            self.reference_rate = Some(select::update_reference(self.reference_rate, cap.rate(cap.count_of(s))));
        }
        match decision {
            Decision::NoServer => {
                if in_match {
                    self.enter_waiting(Some("Match ended - ping paused until the next match"));
                } else if initial || self.phase == Phase::Listening {
                    self.enter_waiting(None);
                }
            }
            Decision::Keep => {}
            Decision::Detected(s) => self.start_match(s, format!("Match detected: {s}")),
            Decision::NewServerIp { old, new } => {
                self.start_match(new, format!("New match on a different server: {old} -> {new}"))
            }
            Decision::NewPort { old, new } => self.start_match(
                new,
                format!("New match on the same server IP (port {} -> {})", old.port(), new.port()),
            ),
        }
    }

    /// Push the current match's stats to the summary list and reset them.
    pub fn finish_current_match(&mut self) {
        let fresh = Stats::new(self.cfg.loss_window as usize);
        let old = std::mem::replace(&mut self.stats, fresh);
        if let (Some(server), true) = (self.server, old.sent > 0) {
            self.finished.push(MatchSummary { server, stats: old });
        }
        self.was_bad = false;
        self.noted_icmp = false;
        self.ping_compact = None;
        self.alert = None;
    }

    fn start_match(&mut self, server: SocketAddrV4, message: String) {
        log::debug(&format!("STATE {:?} -> InMatch ({server})", self.phase));
        self.finish_current_match();
        let ip_changed = self.server.map(|s| *s.ip()) != Some(*server.ip());
        self.server = Some(server);
        self.phase = Phase::InMatch;
        self.generation += 1;
        let _ = self.ping_tx.send(PingCmd::Target(Some(*server.ip()), self.generation));

        self.set(STATUS, "In match", Tone::Green);
        self.set(PING, "waiting for the first reply...", Tone::Gray);
        self.event(&message, Tone::Magenta);
        if ip_changed {
            self.info = None;
        }
        // The geo worker answers from its cache if the IP was looked up before.
        let _ = self.geo_tx.send(*server.ip());
        self.refresh_server_rows();
    }

    fn enter_waiting(&mut self, message: Option<&str>) {
        log::debug(&format!("STATE {:?} -> Waiting", self.phase));
        self.finish_current_match();
        self.phase = Phase::Waiting;
        self.generation += 1;
        let _ = self.ping_tx.send(PingCmd::Target(None, self.generation));
        self.set(STATUS, WAITING_TEXT, Tone::Gray);
        self.set(PING, "paused", Tone::Gray);
        if let Some(m) = message {
            self.event(m, Tone::Gray);
        }
        // The last server stays visible, dimmed.
        self.refresh_server_rows();
    }

    /// Server, Location and Distance rows. Dimmed when not in a match.
    fn refresh_server_rows(&mut self) {
        let Some(server) = self.server else {
            // No server yet: only the distance row can say something useful.
            if let Some(Err(_)) = &self.my_loc {
                self.set(DISTANCE, "unknown: could not detect your location (use --my-lat / --my-lon)", Tone::Gray);
            } else if self.my_loc.is_some() {
                self.set(DISTANCE, "-", Tone::Gray);
            }
            return;
        };
        let tone = if self.phase == Phase::InMatch { Tone::White } else { Tone::Gray };

        let server_text = match self.info.as_ref().and_then(|i| i.host.as_ref()) {
            Some(host) => format!("{server}   ({host})"),
            None => server.to_string(),
        };
        self.set(SERVER, server_text, tone);

        let Some(info) = self.info.clone() else {
            self.set(LOCATION, "looking up location...", Tone::Gray);
            self.set(DISTANCE, "-", Tone::Gray);
            return;
        };
        let mut loc = info.location.clone().unwrap_or_else(|| "lookup failed".into());
        if let Some(p) = &info.provider {
            loc = format!("{loc}   |   {p}");
        }
        self.set(LOCATION, loc, tone);

        let (text, dtone) = match (&self.my_loc, info.coords) {
            (None, _) => ("looking up your location...".to_string(), Tone::Gray),
            (Some(Err(_)), _) => (
                "unknown: could not detect your location (use --my-lat / --my-lon)".to_string(),
                Tone::Gray,
            ),
            (Some(Ok(_)), None) => ("unknown: server location lookup failed".to_string(), Tone::Gray),
            (Some(Ok(me)), Some(c)) => {
                let km = geo::haversine_km((me.lat, me.lon), c);
                (
                    format!("~{} km straight line from {}", geo::thousands(km.round() as u64), me.label),
                    tone,
                )
            }
        };
        self.set(DISTANCE, text, dtone);
    }

    fn on_ping(&mut self, generation: u64, outcome: PingOutcome) {
        // Late result from a previous match or from before a pause: ignore.
        if generation != self.generation || self.phase != Phase::InMatch {
            return;
        }
        let rtt = match &outcome {
            PingOutcome::Reply(ms) => Some(*ms),
            _ => None,
        };
        self.stats.record(rtt);
        let s = &self.stats;
        let q = ping::quality(rtt, s, self.cfg.warn_ms, self.cfg.bad_ms, self.cfg.bad_loss_pct);
        let recent = s.recent_loss_pct();

        match rtt {
            Some(ms) => {
                let text = format!(
                    "{ms:>4} ms | avg {:>6.1} | min {:>3} | max {:>4} | jitter {:>5.1} | lost {}/{} | recent loss {:.0}%",
                    s.avg().unwrap_or(0.0),
                    s.min().unwrap_or(0),
                    s.max().unwrap_or(0),
                    s.jitter(),
                    s.lost,
                    s.sent,
                    recent
                );
                let compact =
                    format!("{ms} ms   avg {:.0}   jitter {:.1}   loss {recent:.0}%", s.avg().unwrap_or(0.0), s.jitter());
                self.set(PING, text, quality_tone(q));
                self.ping_compact = Some((compact, quality_tone(q)));
            }
            None => {
                let why = match &outcome {
                    PingOutcome::Failed(e) => e.clone(),
                    _ => "timed out".into(),
                };
                let text = format!("timeout ({why}) | lost {}/{} | recent loss {recent:.0}%", s.lost, s.sent);
                let tone = if q == Quality::Bad { Tone::Red } else { Tone::DarkYellow };
                self.set(PING, text, tone);
                self.ping_compact = Some((format!("timeout   loss {recent:.0}%"), tone));
                if !self.noted_icmp && self.stats.ok == 0 && self.stats.sent >= 5 {
                    self.noted_icmp = true;
                    self.event(
                        "No ping replies yet - the game server may block ICMP; IP and location are still valid",
                        Tone::Yellow,
                    );
                }
            }
        }
        self.update_alert(q, rtt, recent);
    }

    /// WARNING / recovery message in the Event row, at most one every 10 s.
    fn update_alert(&mut self, q: Quality, rtt: Option<u32>, recent: f64) {
        let is_bad = q == Quality::Bad;
        let cooled = self.last_alert.is_none_or(|t| t.elapsed() >= ALERT_COOLDOWN);
        if is_bad && !self.was_bad && cooled {
            let what = match rtt {
                Some(ms) => format!("ping {ms} ms, recent loss {recent:.0}%"),
                None => format!("timeouts, recent loss {recent:.0}%"),
            };
            self.event(&format!("WARNING: {what}"), Tone::Red);
            self.alert = Some(format!("WARNING: {what}"));
            self.was_bad = true;
            self.last_alert = Some(Instant::now());
        } else if !is_bad && self.was_bad && cooled {
            self.event("Connection quality is back to normal", Tone::Green);
            self.alert = None;
            self.was_bad = false;
            self.last_alert = Some(Instant::now());
        }
    }
}

fn quality_tone(q: Quality) -> Tone {
    match q {
        Quality::Good => Tone::Green,
        Quality::Warn => Tone::Yellow,
        Quality::Bad => Tone::Red,
    }
}
