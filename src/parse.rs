//! Pure functions: pktmon text -> flows, private-range filter, server selection.
//! Nothing here touches the network or the OS, so all of it is unit tested.

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::OnceLock;

use regex::Regex;

/// One packet seen in the capture: who sent it to whom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Flow {
    pub src: SocketAddrV4,
    pub dst: SocketAddrV4,
}

/// pktmon writes IPv4 endpoints as `a.b.c.d.port` (port as a fifth dot-separated part).
const IP4: &str = r"(\d{1,3}(?:\.\d{1,3}){3})[.:](\d+)";

fn udp_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(&format!(r"{IP4} > {IP4}:? UDP")).unwrap())
}

fn any_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(&format!(r"{IP4} > {IP4}")).unwrap())
}

/// UDP packets only (the normal case).
pub fn parse_udp_flows(text: &str) -> Vec<Flow> {
    parse_with(text, udp_regex())
}

/// Any protocol. Only used as a fallback when the UDP pattern finds nothing at all,
/// which would mean the text format changed. Still restricted to the game's ports later.
pub fn parse_any_flows(text: &str) -> Vec<Flow> {
    parse_with(text, any_regex())
}

fn parse_with(text: &str, re: &Regex) -> Vec<Flow> {
    re.captures_iter(text)
        .filter_map(|c| {
            let src = endpoint(&c[1], &c[2])?;
            let dst = endpoint(&c[3], &c[4])?;
            Some(Flow { src, dst })
        })
        .collect()
}

fn endpoint(ip: &str, port: &str) -> Option<SocketAddrV4> {
    // parse() rejects octets above 255 and ports above 65535, so bad matches are dropped.
    Some(SocketAddrV4::new(ip.parse().ok()?, port.parse().ok()?))
}

/// False for private, loopback, link-local, CGNAT, multicast and reserved ranges.
pub fn is_public(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    let private = o[0] == 0
        || o[0] == 10
        || o[0] == 127
        || (o[0] == 169 && o[1] == 254)
        || (o[0] == 172 && (16..=31).contains(&o[1]))
        || (o[0] == 192 && o[1] == 168)
        || (o[0] == 100 && (64..=127).contains(&o[1]))
        || o[0] >= 224;
    !private
}

/// Count packets per remote `ip:port`, using only packets between one of the game's
/// local UDP ports (on a private address) and a public address.
pub fn count_remotes(flows: &[Flow], game_ports: &[u16]) -> HashMap<SocketAddrV4, u32> {
    let mut counts = HashMap::new();
    for f in flows {
        let src_pub = is_public(*f.src.ip());
        let dst_pub = is_public(*f.dst.ip());
        let remote = if dst_pub && !src_pub && game_ports.contains(&f.src.port()) {
            Some(f.dst)
        } else if src_pub && !dst_pub && game_ports.contains(&f.dst.port()) {
            Some(f.src)
        } else {
            None
        };
        if let Some(r) = remote {
            *counts.entry(r).or_insert(0) += 1;
        }
    }
    counts
}

/// Packets on a game port where both sides are public (no NAT, e.g. a directly
/// connected PC). They are not counted yet; this number goes into the debug log so
/// we can see whether such a setup exists.
pub fn count_both_public_on_game_port(flows: &[Flow], game_ports: &[u16]) -> usize {
    flows
        .iter()
        .filter(|f| is_public(*f.src.ip()) && is_public(*f.dst.ip()))
        .filter(|f| game_ports.contains(&f.src.port()) || game_ports.contains(&f.dst.port()))
        .count()
}

/// Highest count first; ties sorted by address so the result is deterministic.
pub fn rank(counts: &HashMap<SocketAddrV4, u32>) -> Vec<(SocketAddrV4, u32)> {
    let mut v: Vec<_> = counts.iter().map(|(a, n)| (*a, *n)).collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    v
}


/// `pktmon etl2txt` output may be UTF-8 or UTF-16 (with or without BOM); we have only
/// seen it read through PowerShell, which auto-detects. Returns the text and the
/// encoding name (for the debug log).
pub fn decode_text(bytes: &[u8]) -> (String, &'static str) {
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        (utf16le(rest), "UTF-16LE (BOM)")
    } else if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        (String::from_utf8_lossy(rest).into_owned(), "UTF-8 (BOM)")
    } else if bytes.len() >= 4 && bytes[1] == 0 && bytes[3] == 0 {
        (utf16le(bytes), "UTF-16LE (no BOM, guessed)")
    } else {
        (String::from_utf8_lossy(bytes).into_owned(), "UTF-8 / ASCII")
    }
}

fn utf16le(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .as_chunks::<2>().0.iter()
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    String::from_utf16_lossy(&units)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Real pktmon output (addresses anonymised).
    const SAMPLE: &str = "[11]0004.04F4::2026-11-14 16:27:58.089839800 [Microsoft-Windows-PktMon] PktGroupId 3096224743817226, PktNumber 1, Appearance 0, Direction Rx , Type Ethernet , Component 137, Edge 1, Filter 0, OriginalSize 106, LoggedSize 106
  AA-AA-AA-AA-AA-AA > BB-BB-BB-BB-BB-BB, ethertype IPv4 (0x0800), length 106: 18.157.27.146.9061 > 192.168.0.100.61757: UDP, length 64
";

    fn addr(s: &str) -> SocketAddrV4 {
        s.parse().unwrap()
    }

    #[test]
    fn parses_sample_line() {
        let flows = parse_udp_flows(SAMPLE);
        assert_eq!(
            flows,
            vec![Flow { src: addr("18.157.27.146:9061"), dst: addr("192.168.0.100:61757") }]
        );
    }

    #[test]
    fn private_ranges() {
        for ip in ["10.0.0.1", "192.168.0.100", "172.16.5.5", "172.31.0.1", "100.64.0.1", "127.0.0.1", "169.254.1.1", "224.0.0.251", "0.0.0.0"] {
            assert!(!is_public(ip.parse().unwrap()), "{ip} should be private");
        }
        for ip in ["18.157.27.146", "172.32.0.1", "100.128.0.1", "8.8.8.8"] {
            assert!(is_public(ip.parse().unwrap()), "{ip} should be public");
        }
    }

    #[test]
    fn counts_only_game_ports() {
        let flows = parse_udp_flows(SAMPLE);
        assert_eq!(count_remotes(&flows, &[61757]).get(&addr("18.157.27.146:9061")), Some(&1));
        assert!(count_remotes(&flows, &[12345]).is_empty());
    }

    #[test]
    fn decodes_utf16() {
        let mut bytes = vec![0xFF, 0xFE];
        for u in "ab".encode_utf16() {
            bytes.extend_from_slice(&u.to_le_bytes());
        }
        assert_eq!(decode_text(&bytes).0, "ab");
    }
}
