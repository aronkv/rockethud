//! Reverse geocoding: your coordinates -> "City, Country", via OpenStreetMap Nominatim.
//!
//! Nominatim usage policy (https://operations.osmfoundation.org/policies/nominatim/):
//! max 1 request per second, an identifying User-Agent, cache the results, show
//! attribution. We send at most one request per run, only when the place is not in
//! the disk cache yet, and the panel shows "© OpenStreetMap contributors".
//!
//! Privacy: coordinates are rounded to 2 decimals (about 1 km, city level) before
//! they leave the machine, and the same rounded value is the cache key.

use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Map, Value};

use crate::config::app_data_dir;
use crate::log;

const USER_AGENT: &str = concat!("RocketPing/", env!("CARGO_PKG_VERSION"), " (Rocket League server ping tool)");

/// Rounded "lat,lon" with 2 decimals: the cache key and what is sent.
pub fn rounded_key(lat: f64, lon: f64) -> String {
    format!("{lat:.2},{lon:.2}")
}

/// Place name for the coordinates, from the disk cache or from Nominatim.
pub fn place_name(lat: f64, lon: f64) -> Result<String, String> {
    let key = rounded_key(lat, lon);
    if let Some(name) = cache_get(&key) {
        log::debug(&format!("place name: cache hit -> {name}"));
        return Ok(name);
    }
    let (rlat, rlon) = key.split_once(',').ok_or("bad key")?;
    let name = fetch_place_name(rlat, rlon)?;
    cache_put(&key, &name);
    Ok(name)
}

/// One Nominatim request for already rounded coordinates (no cache involved).
fn fetch_place_name(rlat: &str, rlon: &str) -> Result<String, String> {
    // zoom=10 = city level; layer=address skips points of interest.
    let url = format!(
        "https://nominatim.openstreetmap.org/reverse?format=jsonv2&lat={rlat}&lon={rlon}&zoom=10&layer=address&addressdetails=1&accept-language=en"
    );
    log::debug("place name: cache miss, asking nominatim.openstreetmap.org (coordinates rounded to 2 decimals)");
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(8)).build();
    let resp = agent
        .get(&url)
        .set("User-Agent", USER_AGENT)
        .call()
        .map_err(|e| format!("request failed: {e}"))?;
    log::debug(&format!("place name: HTTP {}", resp.status()));
    let v: Value = resp.into_json().map_err(|e| format!("bad JSON: {e}"))?;
    // Log only the address part, not the full response.
    log::debug(&format!("place name: address = {}", v.get("address").unwrap_or(&Value::Null)));
    let name = label_from_nominatim(&v)?;
    log::debug(&format!("place name: -> {name}"));
    Ok(name)
}

/// Longest "City, Country" we show; longer names drop the country.
const MAX_LABEL: usize = 40;

/// Pick a place name from a Nominatim jsonv2 response.
pub fn label_from_nominatim(v: &Value) -> Result<String, String> {
    // No OSM data at the point: Nominatim answers {"error": "..."}.
    if let Some(e) = v.get("error") {
        return Err(format!("Nominatim: {}", e.as_str().unwrap_or("error")));
    }
    let addr = v.get("address").and_then(Value::as_object).ok_or("no address in the response")?;
    // The most specific settlement name that exists, from city down to state.
    const KEYS: [&str; 9] =
        ["city", "town", "village", "municipality", "hamlet", "suburb", "county", "state_district", "state"];
    let text = |k: &str| addr.get(k).and_then(Value::as_str).filter(|s| !s.is_empty());
    let place = KEYS.iter().find_map(|k| text(k));
    let country = text("country");
    match (place, country) {
        (Some(p), Some(c)) if p.chars().count() + c.chars().count() + 2 <= MAX_LABEL => Ok(format!("{p}, {c}")),
        (Some(p), _) => Ok(p.to_string()),
        (None, Some(c)) => Ok(c.to_string()),
        (None, None) => Err("no place name in the response".into()),
    }
}

fn cache_path() -> Option<PathBuf> {
    Some(app_data_dir()?.join("places.json"))
}

fn read_cache() -> Map<String, Value> {
    let Some(path) = cache_path() else { return Map::new() };
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
}

fn cache_get(key: &str) -> Option<String> {
    read_cache().get(key)?.as_str().map(str::to_string)
}

fn cache_put(key: &str, name: &str) {
    let Some(path) = cache_path() else { return };
    let mut map = read_cache();
    map.insert(key.to_string(), Value::String(name.to_string()));
    let result = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&path, Value::Object(map).to_string()));
    match result {
        Ok(()) => log::debug(&format!("place name cached in {}", path.display())),
        Err(e) => log::debug(&format!("could not write {}: {e}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rounds_to_two_decimals() {
        assert_eq!(rounded_key(47.497_912, 19.040_235), "47.50,19.04");
        assert_eq!(rounded_key(-33.868_8, 151.209_3), "-33.87,151.21");
    }

    #[test]
    fn picks_city_and_country() {
        let v = json!({"address": {"city": "Budapest", "state": "Central Hungary", "country": "Hungary"}});
        assert_eq!(label_from_nominatim(&v).unwrap(), "Budapest, Hungary");
        // no city: fall back to town / village
        let v = json!({"address": {"village": "Tihany", "county": "Veszprém County", "country": "Hungary"}});
        assert_eq!(label_from_nominatim(&v).unwrap(), "Tihany, Hungary");
        // too long together: drop the country
        let v = json!({"address": {"city": "Llanfairpwllgwyngyllgogerychwyrndrobwll", "country": "United Kingdom"}});
        assert_eq!(label_from_nominatim(&v).unwrap(), "Llanfairpwllgwyngyllgogerychwyrndrobwll");
    }

    /// One real request with neutral coordinates (central Paris), no cache:
    /// `cargo test live_nominatim -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_nominatim() {
        let name = fetch_place_name("48.86", "2.35").unwrap();
        println!("live result: {name}");
        assert!(name.contains("Paris"));
    }

    #[test]
    fn errors_are_reported() {
        assert!(label_from_nominatim(&json!({"error": "Unable to geocode"})).is_err());
        assert!(label_from_nominatim(&json!({"foo": 1})).is_err());
        assert!(label_from_nominatim(&json!({"address": {}})).is_err());
    }
}
