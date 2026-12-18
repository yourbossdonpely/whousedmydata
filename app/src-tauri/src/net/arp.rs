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
}
