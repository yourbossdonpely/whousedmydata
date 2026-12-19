//! ARP scan: build an IP -> MAC table of LAN neighbours.
//!
//! MVP strategy (no raw sockets, no admin rights): shell out to the OS ARP
//! table (`arp -a` on Windows/macOS/Linux) and parse it. Before reading, we
//! ping-sweep the local /24 in the background best-effort so the table is
//! warm; entries are marked static/dynamic where the OS reports it.

use serde::{Deserialize, Serialize};
use std::process::Command;

/// One ARP table row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArpEntry {
    pub ip: String,
    pub mac: Option<String>,
    /// "static" | "dynamic" | "unknown" (whatever the OS reports).
    pub kind: String,
    pub interface_ip: Option<String>,
}

/// Normalize a MAC to lowercase `aa:bb:cc:dd:ee:ff` form.
/// Accepts `aa-bb-cc-dd-ee-ff`, `aabb.ccdd.eeff`, `aabbccddeeff`.
pub fn normalize_mac(raw: &str) -> Option<String> {
    let hex: String = raw.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    if hex.len() != 12 {
        return None;
    }
    let lower = hex.to_lowercase();
    let parts: Vec<String> = (0..6)
        .map(|i| lower[i * 2..i * 2 + 2].to_string())
        .collect();
    Some(parts.join(":"))
}

fn is_broadcast_or_mcast(mac: &Option<String>) -> bool {
    matches!(
        mac.as_deref(),
        Some("ff:ff:ff:ff:ff:ff") | Some("01:00:5e:00:00:00") | None
    )
}

/// Parse `arp -a` output (Windows + Unix flavours) into entries.
pub fn parse_arp_output(output: &str) -> Vec<ArpEntry> {
    let mut entries = Vec::new();
    let mut current_iface: Option<String> = None;
    for line in output.lines() {
        let line = line.trim();
        // Windows prints "Interface: 192.168.1.10 --- 0x4" headers.
        if let Some(rest) = line.strip_prefix("Interface:") {
            current_iface = rest.split_whitespace().next().map(|s| s.to_string());
            continue;
        }
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 2 {
            continue;
        }
        // Windows row: "  192.168.1.1  aa-bb-cc-dd-ee-ff  dynamic"
        // Unix row:    "gateway (192.168.1.1) at aa:bb:cc:dd:ee:ff on en0 ..."
        let (ip, mac_raw, kind) = if cols[0].contains('(') && cols[0].starts_with('?')
            || (cols.len() >= 4 && cols[2] == "at")
        {
            let ip = cols[1].trim_matches(|c| c == '(' || c == ')');
            (ip, cols[3], "unknown")
        } else if cols[0].parse::<std::net::IpAddr>().is_ok() {
            let kind = if cols.len() >= 3 { cols[2] } else { "unknown" };
            (cols[0], cols[1], kind)
        } else {
            continue;
        };
        if ip.parse::<std::net::IpAddr>().is_err() {
            continue;
        }
        let mac = normalize_mac(mac_raw);
        if is_broadcast_or_mcast(&mac) {
            continue;
        }
        entries.push(ArpEntry {
            ip: ip.to_string(),
            mac,
            kind: kind.to_string(),
            interface_ip: current_iface.clone(),
        });
    }
    entries
}

/// Best-effort ping sweep of the local /24 to warm the ARP cache.
/// Spawns short-timeout pings and does not wait long; failures are ignored.
pub fn warm_arp_cache() {
    let Ok(gw) = default_net::get_default_gateway() else {
        return;
    };
    let octets = match gw.ip_addr {
        std::net::IpAddr::V4(v4) => v4.octets(),
        _ => return,
    };
    #[cfg(windows)]
    let (prog, count_flag, count, timeout_flag, timeout) =
        ("ping", "-n", "1", "-w", "200");
    #[cfg(not(windows))]
    let (prog, count_flag, count, timeout_flag, timeout) =
        ("ping", "-c", "1", "-W", "1");
    for host in 1..=254u8 {
        let target = format!("{}.{}.{}.{}", octets[0], octets[1], octets[2], host);
        let _ = Command::new(prog)
            .args([count_flag, count, timeout_flag, timeout, &target])
            .output();
    }
}

/// Read the current OS ARP table (no sweep; fast).
pub fn arp_table() -> Vec<ArpEntry> {
    let output = Command::new("arp").arg("-a").output();
    match output {
        Ok(out) => parse_arp_output(&String::from_utf8_lossy(&out.stdout)),
        Err(_) => Vec::new(),
    }
}

/// Warm the cache, then read the table. Slow (up to ~1-2 min worst case on
/// Windows sequential ping); prefer calling from a background thread.
pub fn arp_scan() -> Vec<ArpEntry> {
    warm_arp_cache();
    arp_table()
}

/// Seconds after the last sighting before a device flips offline. Scans run
/// on a tens-of-seconds cadence, so one missed scan never flips a device.
pub const OFFLINE_AFTER_SECS: i64 = 180;

/// Join/leave transitions from one discovery scan, feeding `devices-changed`.
/// Episode-based: each transition fires once (join on appearance, leave on
/// first absence), so steady scans — present or long-gone — stay silent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PresenceDiff {
    /// MACs newly present this scan (first sighting or return).
    pub joined: Vec<String>,
    /// MACs whose absence started this scan.
    pub left: Vec<String>,
}

impl PresenceDiff {
    pub fn is_empty(&self) -> bool {
        self.joined.is_empty() && self.left.is_empty()
    }
}

/// MAC-keyed online/offline presence with last-seen tracking. Feed every
/// discovery scan (ARP + NDP rows); a MAC's absence fires `left` once and
/// keeps its last-seen time so the UI can show "Offline, seen 2m ago". IPs
/// are recorded display-only and never compared for identity.
#[derive(Debug, Default)]
pub struct PresenceTracker {
    last_seen: std::collections::HashMap<String, i64>,
    last_ip: std::collections::HashMap<String, String>,
    present: std::collections::HashSet<String>,
}

impl PresenceTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record one scan's observed `(mac, ip)` rows at `now_unix`.
    pub fn update(&mut self, observed: &[(String, String)], now_unix: i64) -> PresenceDiff {
        let mut diff = PresenceDiff::default();
        let mut seen_now = std::collections::HashSet::new();
        for (mac, ip) in observed {
            seen_now.insert(mac.clone());
            if !self.present.contains(mac) {
                diff.joined.push(mac.clone());
            }
            self.last_seen.insert(mac.clone(), now_unix);
            self.last_ip.insert(mac.clone(), ip.clone());
        }
        let gone: Vec<String> = self
            .present
            .iter()
            .filter(|mac| !seen_now.contains(*mac))
            .cloned()
            .collect();
        for mac in gone {
            self.present.remove(&mac);
            diff.left.push(mac);
        }
        self.present.extend(seen_now);
        diff.joined.sort();
        diff.left.sort();
        diff
    }

    /// Online when seen within [`OFFLINE_AFTER_SECS`]; unknown MACs are
    /// offline (never assume a device is present).
    pub fn is_online(&self, mac: &str, now_unix: i64) -> bool {
        self.last_seen
            .get(mac)
            .is_some_and(|seen| now_unix.saturating_sub(*seen) < OFFLINE_AFTER_SECS)
    }

    /// Last-seen unix time for a MAC, if ever observed.
    pub fn last_seen(&self, mac: &str) -> Option<i64> {
        self.last_seen.get(mac).copied()
    }

    /// Last observed IP (display-only).
    pub fn last_ip(&self, mac: &str) -> Option<&str> {
        self.last_ip.get(mac).map(String::as_str)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_mac_forms() {
        assert_eq!(
            normalize_mac("AA-BB-CC-DD-EE-FF").as_deref(),
            Some("aa:bb:cc:dd:ee:ff")
        );
        assert_eq!(
            normalize_mac("aabb.ccdd.eeff").as_deref(),
            Some("aa:bb:cc:dd:ee:ff")
        );
        assert_eq!(normalize_mac("incomplete"), None);
    }

    #[test]
    fn parses_windows_arp() {
        let out = "Interface: 192.168.1.10 --- 0x4\r\n  Internet Address      Physical Address      Type\r\n  192.168.1.1           aa-bb-cc-dd-ee-01     dynamic\r\n  192.168.1.255         ff-ff-ff-ff-ff-ff     static\r\n";
        let entries = parse_arp_output(out);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].ip, "192.168.1.1");
        assert_eq!(entries[0].mac.as_deref(), Some("aa:bb:cc:dd:ee:01"));
        assert_eq!(entries[0].kind, "dynamic");
        assert_eq!(entries[0].interface_ip.as_deref(), Some("192.168.1.10"));
    }

    #[test]
    fn parses_unix_arp() {
        let out = "? (192.168.1.1) at aa:bb:cc:dd:ee:01 on en0 ifscope [ethernet]\n";
        let entries = parse_arp_output(out);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].ip, "192.168.1.1");
    }

    fn row(mac: &str, ip: &str) -> (String, String) {
        (mac.to_string(), ip.to_string())
    }

    #[test]
    fn presence_first_scan_joins_all() {
        let mut tracker = PresenceTracker::new();
        let diff = tracker.update(&[row("aa:bb:cc:00:00:01", "192.168.1.20")], 1000);
        assert_eq!(diff.joined, vec!["aa:bb:cc:00:00:01".to_string()]);
        assert!(diff.left.is_empty());
        assert!(tracker.is_online("aa:bb:cc:00:00:01", 1000));
    }

    #[test]
    fn presence_join_and_leave_transitions() {
        let mut tracker = PresenceTracker::new();
        tracker.update(
            &[row("aa:bb:cc:00:00:01", "192.168.1.20")],
            1000,
        );
        // Second scan: .01 gone, .02 new. Steady state reports no dup joins.
        let diff = tracker.update(&[row("aa:bb:cc:00:00:02", "192.168.1.21")], 1060);
        assert_eq!(diff.joined, vec!["aa:bb:cc:00:00:02".to_string()]);
        assert_eq!(diff.left, vec!["aa:bb:cc:00:00:01".to_string()]);
        // Repeat scan: no transitions at all.
        let steady = tracker.update(&[row("aa:bb:cc:00:00:02", "192.168.1.21")], 1120);
        assert!(steady.is_empty());
    }

    #[test]
    fn presence_offline_flip_keeps_last_seen() {
        let mut tracker = PresenceTracker::new();
        tracker.update(&[row("aa:bb:cc:00:00:01", "192.168.1.20")], 1000);
        assert!(tracker.is_online("aa:bb:cc:00:00:01", 1000 + OFFLINE_AFTER_SECS - 1));
        assert!(!tracker.is_online("aa:bb:cc:00:00:01", 1000 + OFFLINE_AFTER_SECS));
        // Last-seen survives the offline flip for the "seen Xm ago" label.
        assert_eq!(tracker.last_seen("aa:bb:cc:00:00:01"), Some(1000));
        assert_eq!(tracker.last_ip("aa:bb:cc:00:00:01"), Some("192.168.1.20"));
        // Unknown MACs are offline, never assumed present.
        assert!(!tracker.is_online("aa:bb:cc:00:00:ff", 1000));
        assert_eq!(tracker.last_seen("aa:bb:cc:00:00:ff"), None);
    }

    #[test]
    fn presence_leave_fires_once_then_rejoin() {
        let mut tracker = PresenceTracker::new();
        tracker.update(&[row("aa:bb:cc:00:00:01", "192.168.1.20")], 1000);
        let left = tracker.update(&[], 1060);
        assert!(left.joined.is_empty());
        assert_eq!(left.left, vec!["aa:bb:cc:00:00:01".to_string()]);
        // Still gone: silent, no repeated leave spam.
        assert!(tracker.update(&[], 1120).is_empty());
        // Back: a fresh join episode.
        let back = tracker.update(&[row("aa:bb:cc:00:00:01", "192.168.1.20")], 1180);
        assert_eq!(back.joined, vec!["aa:bb:cc:00:00:01".to_string()]);
        assert!(back.left.is_empty());
    }

    #[test]
    fn presence_ip_churn_keeps_identity() {
        let mut tracker = PresenceTracker::new();
        tracker.update(&[row("aa:bb:cc:00:00:01", "192.168.1.20")], 1000);
        // Same MAC on a new DHCP lease: no join/leave, IP follows.
        let diff = tracker.update(&[row("aa:bb:cc:00:00:01", "192.168.1.99")], 1060);
        assert!(diff.is_empty());
        assert_eq!(tracker.last_ip("aa:bb:cc:00:00:01"), Some("192.168.1.99"));
        assert_eq!(tracker.last_seen("aa:bb:cc:00:00:01"), Some(1060));
    }
}
