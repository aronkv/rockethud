//! Where is the server, and where are you?
//!
//! - Reverse DNS gives the AWS region (e.g. `...eu-west-3.compute.amazonaws.com`),
//!   a reliable hint that needs no third-party service.
//! - ip-api.com (plain HTTP, same as the prototype; to be replaced in a later
//!   milestone) fills in city/region/country, provider and coordinates.
//! - Your own position: manual override, then Windows location, then ip-api.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde_json::Value;

use crate::app::AppEvent;
use crate::config::Settings;
use crate::{log, place};

pub struct AwsRegion {
    pub code: &'static str,
    pub city: &'static str,
    pub country: &'static str,
    pub lat: f64,
    pub lon: f64,
}

const fn region(code: &'static str, city: &'static str, country: &'static str, lat: f64, lon: f64) -> AwsRegion {
    AwsRegion { code, city, country, lat, lon }
}

/// Approximate city coordinates of AWS regions (data-centre cities, not exact sites).
pub const AWS_REGIONS: &[AwsRegion] = &[
    region("eu-central-1", "Frankfurt", "Germany", 50.11, 8.68),
    region("eu-central-2", "Zurich", "Switzerland", 47.37, 8.54),
    region("eu-west-1", "Dublin", "Ireland", 53.35, -6.26),
    region("eu-west-2", "London", "United Kingdom", 51.51, -0.13),
    region("eu-west-3", "Paris", "France", 48.86, 2.35),
    region("eu-north-1", "Stockholm", "Sweden", 59.33, 18.07),
    region("eu-south-1", "Milan", "Italy", 45.46, 9.19),
    region("eu-south-2", "Aragon", "Spain", 41.65, -0.88),
    region("us-east-1", "N. Virginia", "United States", 39.04, -77.49),
    region("us-east-2", "Ohio", "United States", 39.96, -83.00),
    region("us-west-1", "N. California", "United States", 37.77, -122.42),
    region("us-west-2", "Oregon", "United States", 45.84, -119.70),
    region("ca-central-1", "Montreal", "Canada", 45.50, -73.57),
    region("sa-east-1", "São Paulo", "Brazil", -23.55, -46.63),
    region("ap-northeast-1", "Tokyo", "Japan", 35.68, 139.69),
    region("ap-northeast-2", "Seoul", "South Korea", 37.57, 126.98),
    region("ap-southeast-1", "Singapore", "Singapore", 1.35, 103.82),
    region("ap-southeast-2", "Sydney", "Australia", -33.87, 151.21),
    region("ap-south-1", "Mumbai", "India", 19.08, 72.88),
    region("ap-east-1", "Hong Kong", "Hong Kong", 22.32, 114.17),
    region("me-south-1", "Bahrain", "Bahrain", 26.07, 50.56),
    region("af-south-1", "Cape Town", "South Africa", -33.92, 18.42),
];

/// AWS region code from an EC2 reverse-DNS name.
/// `ec2-13-38-79-204.eu-west-3.compute.amazonaws.com` -> `eu-west-3`;
/// us-east-1 uses the older form `ec2-...compute-1.amazonaws.com`.
pub fn aws_region_code(host: &str) -> Option<String> {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if host.ends_with(".compute-1.amazonaws.com") {
        return Some("us-east-1".into());
    }
    let before = host.strip_suffix(".compute.amazonaws.com")?;
    let code = before.rsplit('.').next()?;
    Some(code.to_string())
}

pub fn region_info(code: &str) -> Option<&'static AwsRegion> {
    AWS_REGIONS.iter().find(|r| r.code == code)
}

/// Great-circle distance in km (haversine, R = 6371 km).
pub fn haversine_km(a: (f64, f64), b: (f64, f64)) -> f64 {
    let (lat1, lon1) = (a.0.to_radians(), a.1.to_radians());
    let (lat2, lon2) = (b.0.to_radians(), b.1.to_radians());
    let dlat = lat2 - lat1;
    let dlon = lon2 - lon1;
    let h = (dlat / 2.0).sin().powi(2) + lat1.cos() * lat2.cos() * (dlon / 2.0).sin().powi(2);
    6371.0 * 2.0 * h.sqrt().atan2((1.0 - h).sqrt())
}

/// 1308 -> "1,308"
pub fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[derive(Debug, Clone, Default)]
pub struct ServerInfo {
    pub host: Option<String>,
    pub aws_region: Option<String>,
    /// "City, Region, Country", or None if nothing is known.
    pub location: Option<String>,
    pub provider: Option<String>,
    pub coords: Option<(f64, f64)>,
}

/// Where your own position came from. It decides how the place is named.
#[derive(Debug, Clone, PartialEq)]
pub enum LocSource {
    /// --my-lat / --my-lon, with the optional --my-label.
    Manual { label: Option<String> },
    /// Windows location service.
    Windows,
    /// Lookup of your public IP; `label` is "City, Country" from that lookup.
    IpLookup { label: String },
}

#[derive(Debug, Clone)]
pub struct MyLocation {
    pub lat: f64,
    pub lon: f64,
    pub source: LocSource,
    /// Text after "straight line from".
    pub label: String,
    /// True when `label` came from OpenStreetMap (attribution is shown then).
    pub from_osm: bool,
}

impl MyLocation {
    fn new(lat: f64, lon: f64, source: LocSource) -> Self {
        let label = place_label(&source, None);
        Self { lat, lon, source, label, from_osm: false }
    }
}

/// Does this source need a reverse-geocoding lookup to get a place name?
/// A manual --my-label and the IP lookup already have a name.
pub fn needs_place_lookup(source: &LocSource) -> bool {
    matches!(source, LocSource::Manual { label: None } | LocSource::Windows)
}

/// The name shown in the distance row. `place` is the reverse-geocoded name, if the
/// lookup succeeded; otherwise the old generic label is used.
pub fn place_label(source: &LocSource, place: Option<&str>) -> String {
    match (source, place) {
        (LocSource::Manual { label: Some(l) }, _) => l.clone(),
        (LocSource::IpLookup { label }, _) => label.clone(),
        (LocSource::Manual { label: None } | LocSource::Windows, Some(p)) => p.to_string(),
        (LocSource::Manual { label: None }, None) => "your set coordinates".into(),
        (LocSource::Windows, None) => "your Windows location".into(),
    }
}

fn http_agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout(Duration::from_secs(8)).build()
}

fn get_json(url: &str) -> Result<Value, String> {
    let resp = http_agent().get(url).call().map_err(|e| e.to_string())?;
    resp.into_json::<Value>().map_err(|e| e.to_string())
}

fn reverse_dns(ip: Ipv4Addr) -> Option<String> {
    match dns_lookup::lookup_addr(&IpAddr::V4(ip)) {
        // Without a PTR record the call returns the IP itself.
        Ok(name) if name != ip.to_string() => Some(name),
        Ok(_) => {
            log::debug(&format!("no reverse DNS name for {ip}"));
            None
        }
        Err(e) => {
            log::debug(&format!("reverse DNS for {ip} failed: {e}"));
            None
        }
    }
}

/// Returns the info and whether the HTTP lookup succeeded (only then it is cached).
pub fn lookup_server(ip: Ipv4Addr) -> (ServerInfo, bool) {
    // Reverse DNS took ~4.5 s in the first real test, so run it in parallel with the
    // HTTP lookup. A scoped thread may borrow local data and is joined automatically.
    let url = format!("http://ip-api.com/json/{ip}?fields=status,message,country,regionName,city,isp,org,as,lat,lon");
    let (host, geo) = thread::scope(|s| {
        let dns = s.spawn(|| reverse_dns(ip));
        let geo = get_json(&url);
        (dns.join().unwrap_or(None), geo)
    });
    let mut info = ServerInfo { host, ..Default::default() };
    log::debug(&format!("reverse DNS {ip} -> {:?}", info.host));
    info.aws_region = info.host.as_deref().and_then(aws_region_code);

    let mut good = false;
    match geo {
        Ok(v) => {
            log::debug(&format!("geo response for {ip}: {v}"));
            if v["status"] == "success" {
                good = true;
                let city = v["city"].as_str().unwrap_or("");
                let reg = v["regionName"].as_str().unwrap_or("");
                let country = v["country"].as_str().unwrap_or("");
                let mut parts = vec![city];
                if reg != city {
                    parts.push(reg); // avoid "Stockholm, Stockholm, Sweden"
                }
                parts.push(country);
                let loc: Vec<&str> = parts.into_iter().filter(|p| !p.is_empty()).collect();
                if !loc.is_empty() {
                    info.location = Some(loc.join(", "));
                }
                let org = v["org"].as_str().unwrap_or("");
                let isp = v["isp"].as_str().unwrap_or("");
                let prov = if org.is_empty() { isp } else { org };
                if !prov.is_empty() {
                    info.provider = Some(prov.replace(['(', ')'], ""));
                }
                if let (Some(lat), Some(lon)) = (v["lat"].as_f64(), v["lon"].as_f64()) {
                    info.coords = Some((lat, lon));
                }
            }
        }
        Err(e) => log::debug(&format!("geo lookup for {ip} failed: {e}")),
    }

    // The reverse-DNS region is more trustworthy for the provider label, and a
    // fallback for location and coordinates when the HTTP lookup failed.
    if let Some(code) = &info.aws_region {
        info.provider = Some(format!("AWS EC2 ({code})"));
        if let Some(r) = region_info(code) {
            if info.location.is_none() {
                info.location = Some(format!("{}, {} (from the AWS region)", r.city, r.country));
            }
            match info.coords {
                None => info.coords = Some((r.lat, r.lon)),
                Some(c) => log::debug(&format!(
                    "geo vs AWS region {code} ({}): {:.0} km apart",
                    r.city,
                    haversine_km(c, (r.lat, r.lon))
                )),
            }
        } else {
            log::debug(&format!("AWS region {code} is not in the region table"));
        }
    }
    log::debug(&format!("server info {ip}: {info:?}"));
    (info, good)
}

/// Windows location service (WinRT Geolocator). Returns (lat, lon, accuracy in m).
fn windows_location() -> Result<(f64, f64, f64), String> {
    use windows::Devices::Geolocation::{GeolocationAccessStatus, Geolocator};
    let access = Geolocator::RequestAccessAsync()
        .and_then(|op| op.get())
        .map_err(|e| format!("access request failed: {e}"))?;
    if access != GeolocationAccessStatus::Allowed {
        return Err(format!("access not allowed ({access:?}); turn on Location for desktop apps in Windows settings"));
    }
    let locator = Geolocator::new().map_err(|e| e.to_string())?;
    let pos = locator
        .GetGeopositionAsync()
        .and_then(|op| op.get())
        .map_err(|e| format!("position request failed: {e}"))?;
    let coord = pos.Coordinate().map_err(|e| e.to_string())?;
    let accuracy = coord.Accuracy().map_err(|e| e.to_string())?;
    let p = coord.Point().and_then(|pt| pt.Position()).map_err(|e| e.to_string())?;
    Ok((p.Latitude, p.Longitude, accuracy))
}

/// Run the Windows location query with a timeout (the API can hang for a long time
/// when no source is available). A timed-out thread is simply left behind.
fn windows_location_with_timeout(timeout: Duration) -> Result<(f64, f64, f64), String> {
    let (tx, rx) = mpsc::channel();
    thread::Builder::new()
        .name("winloc".into())
        .spawn(move || {
            let _ = tx.send(windows_location());
        })
        .map_err(|e| e.to_string())?;
    rx.recv_timeout(timeout).unwrap_or_else(|_| Err(format!("no answer within {} s", timeout.as_secs())))
}

const MAX_WINDOWS_ACCURACY_M: f64 = 50_000.0;

fn my_location(cfg: &LocationSettings) -> Result<MyLocation, String> {
    if let (Some(lat), Some(lon)) = (cfg.my_lat, cfg.my_lon) {
        let source = LocSource::Manual { label: cfg.my_label.clone() };
        return Ok(MyLocation::new(lat, lon, source));
    }
    let mut reasons = Vec::new();

    if cfg.use_windows_location {
        match windows_location_with_timeout(Duration::from_secs(6)) {
            Ok((lat, lon, acc)) => {
                // Do not log the exact coordinates, only whether they were usable.
                log::debug(&format!("Windows location: accuracy {acc:.0} m"));
                if acc <= MAX_WINDOWS_ACCURACY_M {
                    return Ok(MyLocation::new(lat, lon, LocSource::Windows));
                }
                reasons.push(format!("Windows location too inaccurate ({:.0} km)", acc / 1000.0));
            }
            Err(e) => {
                log::debug(&format!("Windows location: {e}"));
                reasons.push(format!("Windows location: {e}"));
            }
        }
    }

    // No IP in the URL: ip-api answers with the caller's own approximate location.
    match get_json("http://ip-api.com/json/?fields=status,message,country,city,lat,lon") {
        Ok(v) => {
            log::debug(&format!(
                "own location (IP lookup): status={} city={} country={}",
                v["status"], v["city"], v["country"]
            ));
            if v["status"] == "success"
                && let (Some(lat), Some(lon)) = (v["lat"].as_f64(), v["lon"].as_f64())
            {
                let label = format!("{}, {}", v["city"].as_str().unwrap_or("?"), v["country"].as_str().unwrap_or("?"));
                return Ok(MyLocation::new(lat, lon, LocSource::IpLookup { label }));
            }
            reasons.push(format!("IP lookup: {}", v["message"].as_str().unwrap_or("no coordinates")));
        }
        Err(e) => reasons.push(format!("IP lookup: {e}")),
    }
    Err(reasons.join("; "))
}

/// Your location with the place name already resolved (blocking; used by --verify).
pub fn my_location_named(settings: &LocationSettings) -> Result<MyLocation, String> {
    let me = my_location(settings)?;
    if needs_place_lookup(&me.source) {
        match place::place_name(me.lat, me.lon) {
            Ok(name) => {
                let label = place_label(&me.source, Some(&name));
                return Ok(MyLocation { label, from_osm: true, ..me });
            }
            Err(e) => log::debug(&format!("place name lookup failed, keeping the generic label: {e}")),
        }
    }
    Ok(me)
}

/// The subset of Config the geo worker needs (so the thread owns plain data).
pub struct LocationSettings {
    pub my_lat: Option<f64>,
    pub my_lon: Option<f64>,
    pub my_label: Option<String>,
    pub use_windows_location: bool,
}

impl LocationSettings {
    pub fn from_settings(s: &Settings) -> Self {
        Self {
            my_lat: s.my_lat,
            my_lon: s.my_lon,
            my_label: s.my_label.clone(),
            use_windows_location: s.use_windows_location,
        }
    }
}

/// Geo worker: first finds your own location, then answers server lookups.
/// Lookups are slow (network), so they never run on the UI or ping thread.
pub fn spawn_worker(settings: LocationSettings, rx: Receiver<Ipv4Addr>, tx: Sender<AppEvent>) -> JoinHandle<()> {
    thread::Builder::new()
        .name("geo".into())
        .spawn(move || {
            let mine = my_location(&settings);
            if let Err(e) = &mine {
                log::debug(&format!("own location unknown: {e}"));
            }
            // Send the generic label at once; the place name (if any) follows.
            if tx.send(AppEvent::MyLocation(mine.clone())).is_err() {
                return;
            }
            if let Ok(me) = mine
                && needs_place_lookup(&me.source)
            {
                match place::place_name(me.lat, me.lon) {
                    Ok(name) => {
                        let label = place_label(&me.source, Some(&name));
                        let named = MyLocation { label, from_osm: true, ..me };
                        if tx.send(AppEvent::MyLocation(Ok(named))).is_err() {
                            return;
                        }
                    }
                    Err(e) => log::debug(&format!("place name lookup failed, keeping the generic label: {e}")),
                }
            }
            let mut cache: HashMap<Ipv4Addr, ServerInfo> = HashMap::new();
            while let Ok(ip) = rx.recv() {
                let info = match cache.get(&ip) {
                    Some(i) => i.clone(),
                    None => {
                        let (info, good) = lookup_server(ip);
                        if good {
                            cache.insert(ip, info.clone());
                        }
                        info
                    }
                };
                if tx.send(AppEvent::ServerInfo { ip, info }).is_err() {
                    return;
                }
            }
        })
        .expect("failed to spawn geo thread")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn region_from_hostname() {
        assert_eq!(aws_region_code("ec2-13-38-79-204.eu-west-3.compute.amazonaws.com").as_deref(), Some("eu-west-3"));
        assert_eq!(aws_region_code("ec2-18-157-27-146.eu-central-1.compute.amazonaws.com.").as_deref(), Some("eu-central-1"));
        assert_eq!(aws_region_code("ec2-3-80-1-1.compute-1.amazonaws.com").as_deref(), Some("us-east-1"));
        assert_eq!(aws_region_code("example.com"), None);
    }

    #[test]
    fn label_fallbacks() {
        let manual = LocSource::Manual { label: None };
        let manual_named = LocSource::Manual { label: Some("Home".into()) };
        let ip = LocSource::IpLookup { label: "Szeged, Hungary".into() };

        // a place name replaces the generic labels...
        assert_eq!(place_label(&LocSource::Windows, Some("Debrecen, Hungary")), "Debrecen, Hungary");
        assert_eq!(place_label(&manual, Some("Debrecen, Hungary")), "Debrecen, Hungary");
        // ...and without one (lookup failed / offline) the old generic labels stay
        assert_eq!(place_label(&LocSource::Windows, None), "your Windows location");
        assert_eq!(place_label(&manual, None), "your set coordinates");
        // --my-label always wins; the IP lookup keeps its own city
        assert_eq!(place_label(&manual_named, Some("Debrecen, Hungary")), "Home");
        assert_eq!(place_label(&ip, Some("Debrecen, Hungary")), "Szeged, Hungary");

        assert!(needs_place_lookup(&LocSource::Windows));
        assert!(needs_place_lookup(&manual));
        assert!(!needs_place_lookup(&manual_named));
        assert!(!needs_place_lookup(&ip));
    }

    #[test]
    fn distance_paris_london() {
        let d = haversine_km((48.8566, 2.3522), (51.5074, -0.1278));
        assert!((d - 344.0).abs() < 5.0, "{d}");
    }

    #[test]
    fn thousands_separator() {
        assert_eq!(thousands(5), "5");
        assert_eq!(thousands(885), "885");
        assert_eq!(thousands(1308), "1,308");
        assert_eq!(thousands(1234567), "1,234,567");
    }
}
