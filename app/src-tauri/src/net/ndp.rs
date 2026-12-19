//! IPv6 neighbor discovery (NDP) scan leg: IP -> MAC for v6 neighbours.
//!
//! Cross-platform without raw sockets or admin rights: parse the OS neighbor
//! cache. Entries feed the same MAC-keyed device table as ARP; IPv6 addresses
//! are display-only, exactly like IPv4.
//!
//! Sources (all best-effort, std-only):
//! - Linux: `ip -6 neigh show`
//! - Windows: `netsh interface ipv6 show neighbors`
//! - macOS: `ndp -an`

use serde::{Deserialize, Serialize};
use std::process::Command;

/// One IPv6 neighbor cache row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NdpEntry {
    pub ip: String,
    pub mac: Option<String>,
    /// Reachability state as reported by the OS
    /// (`REACHABLE`, `STALE`, `Reachable`, ...).
    pub state: String,
    pub interface: Option<String>,
}

/// Parse Linux `ip -6 neigh show` output.
///
/// ```text
/// fe80::1 dev eth0 lladdr aa:bb:cc:dd:ee:ff router REACHABLE
/// 2001:db8::5 dev eth0 lladdr 11:22:33:44:55:66 STALE
/// 2001:db8::9 dev eth0  INCOMPLETE
/// ```
///
/// Lines without an `lladdr` (INCOMPLETE/FAILED probes) carry no MAC and are
/// skipped: there is nothing attributable to a device row.
pub fn parse_ip_neigh(text: &str) -> Vec<NdpEntry> {
    let mut entries = Vec::new();
    for line in text.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.is_empty() {
            continue;
        }
        let ip = cols[0].trim().to_string();
        if ip.parse::<std::net::IpAddr>().is_err() {
            continue;
        }
        let mut iface: Option<String> = None;
        let mut mac: Option<String> = None;
        let mut state = "unknown".to_string();
        let mut i = 1;
        while i < cols.len() {
            match cols[i] {
                "dev" if i + 1 < cols.len() => {
                    iface = Some(cols[i + 1].to_string());
                    i += 2;
                }
                "lladdr" if i + 1 < cols.len() => {
                    mac = super::arp::normalize_mac(cols[i + 1]);
                    i += 2;
                }
                other if i == cols.len() - 1 => {
                    state = other.to_string();
                    i += 1;
                }
                _ => i += 1,
            }
        }
        let Some(mac) = mac else { continue };
        if mac == "00:00:00:00:00:00" {
            continue;
        }
        entries.push(NdpEntry {
            ip,
            mac: Some(mac),
            state,
            interface: iface,
        });
    }
    entries
}

/// Parse Windows `netsh interface ipv6 show neighbors` output.
///
/// ```text
/// Interface 1: Loopback Pseudo-Interface 1
/// Internet Address                              Physical Address   Type
/// --------------------------------------------  -----------------  -----------
/// fe80::1                                       aa-bb-cc-dd-ee-ff  Reachable
/// ```
pub fn parse_netsh_ndp(text: &str) -> Vec<NdpEntry> {
    let mut entries = Vec::new();
    let mut current_iface: Option<String> = None;
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("Interface ") {
            current_iface = Some(rest.trim().to_string());
            continue;
        }
        let cols: Vec<&str> = trimmed.split_whitespace().collect();
        if cols.len() < 3 {
            continue;
        }
        if cols[0].parse::<std::net::IpAddr>().is_err() {
            continue; // header / separator / blank lines
        }
        let Some(mac) = super::arp::normalize_mac(cols[1]) else {
            continue;
        };
        if mac == "00:00:00:00:00:00" {
            continue;
        }
        entries.push(NdpEntry {
            ip: cols[0].to_string(),
            mac: Some(mac),
            state: cols[2].to_string(),
            interface: current_iface.clone(),
        });
    }
    entries
}

/// Parse macOS `ndp -an` output.
///
/// ```text
/// Neighbor                        Linklayer Address   Netif Expire    S Flags
/// fe80::1%en0                     aa:bb:cc:dd:ee:ff   en0   permanent R
/// ```
pub fn parse_ndp_an(text: &str) -> Vec<NdpEntry> {
    let mut entries = Vec::new();
    for line in text.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 3 {
            continue;
        }
        // Strip the %scope suffix; the Netif column carries the interface.
        let ip_raw = cols[0].split('%').next().unwrap_or(cols[0]);
        if ip_raw.parse::<std::net::IpAddr>().is_err() {
            continue; // header line
        }
        if cols[1].eq_ignore_ascii_case("(incomplete)") {
            continue;
        }
        let Some(mac) = super::arp::normalize_mac(cols[1]) else {
            continue;
        };
        if mac == "00:00:00:00:00:00" {
            continue;
        }
        entries.push(NdpEntry {
            ip: ip_raw.to_string(),
            mac: Some(mac),
            state: cols.get(4).unwrap_or(&"unknown").to_string(),
            interface: Some(cols[2].to_string()),
        });
    }
    entries
}

/// Read the current OS IPv6 neighbor cache (fast, no sweep). Returns an
/// empty vec on unsupported platforms or command failure.
pub fn ndp_table() -> Vec<NdpEntry> {
    #[cfg(target_os = "linux")]
    {
        match Command::new("ip").args(["-6", "neigh", "show"]).output() {
            Ok(out) => parse_ip_neigh(&String::from_utf8_lossy(&out.stdout)),
            Err(_) => Vec::new(),
        }
    }
    #[cfg(windows)]
    {
        match Command::new("netsh")
            .args(["interface", "ipv6", "show", "neighbors"])
            .output()
        {
            Ok(out) => parse_netsh_ndp(&String::from_utf8_lossy(&out.stdout)),
            Err(_) => Vec::new(),
        }
    }
    #[cfg(target_os = "macos")]
    {
        match Command::new("ndp").arg("-an").output() {
            Ok(out) => parse_ndp_an(&String::from_utf8_lossy(&out.stdout)),
            Err(_) => Vec::new(),
        }
    }
    #[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
    {
        Vec::new()
    }
}

/// Full NDP scan leg. The neighbor cache warms through normal traffic, so
/// this is currently a direct read; kept as a separate fn so a future
/// solicitation step has one call site.
pub fn ndp_scan() -> Vec<NdpEntry> {
    ndp_table()
}

#[cfg(test)]
mod tests {
    use super::*;

    const IP_NEIGH: &str = "fe80::1 dev eth0 lladdr aa:bb:cc:dd:ee:ff router REACHABLE\n\
         2001:db8::5 dev eth0 lladdr 11:22:33:44:55:66 STALE\n\
         2001:db8::9 dev eth0  INCOMPLETE\n";

    #[test]
    fn ndp_parses_linux_ip_neigh() {
        let entries = parse_ip_neigh(IP_NEIGH);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].ip, "fe80::1");
        assert_eq!(entries[0].mac.as_deref(), Some("aa:bb:cc:dd:ee:ff"));
        assert_eq!(entries[0].state, "REACHABLE");
        assert_eq!(entries[0].interface.as_deref(), Some("eth0"));
        assert_eq!(entries[1].state, "STALE");
    }

    #[test]
    fn ndp_skips_incomplete_probes() {
        let entries = parse_ip_neigh("2001:db8::9 dev eth0  INCOMPLETE\n");
        assert!(entries.is_empty());
        let entries = parse_ip_neigh("2001:db8::9 dev eth0 lladdr 00:00:00:00:00:00 FAILED\n");
        assert!(entries.is_empty());
    }

    const NETSH: &str = "Interface 1: Loopback Pseudo-Interface 1\r\n\
         Internet Address                              Physical Address   Type\r\n\
         --------------------------------------------  -----------------  -----------\r\n\
         fe80::1                                       aa-bb-cc-dd-ee-ff  Reachable\r\n\
         ff02::1                                       33-33-00-00-00-01  Permanent\r\n";

    #[test]
    fn ndp_parses_windows_netsh() {
        let entries = parse_netsh_ndp(NETSH);
        assert_eq!(entries.len(), 2);
        // Dash form normalized to the backend's colon form.
        assert_eq!(entries[0].mac.as_deref(), Some("aa:bb:cc:dd:ee:ff"));
        assert_eq!(entries[0].state, "Reachable");
        assert!(entries[0].interface.as_deref().unwrap().contains("Interface 1"));
    }

    const NDP_AN: &str = "Neighbor                        Linklayer Address   Netif Expire    S Flags\n\
         fe80::1%en0                     aa:bb:cc:dd:ee:ff   en0   permanent R\n\
         2001:db8::7%en0                 (incomplete)        en0   0         -\n";

    #[test]
    fn ndp_parses_macos_ndp_an() {
        let entries = parse_ndp_an(NDP_AN);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].ip, "fe80::1");
        assert_eq!(entries[0].mac.as_deref(), Some("aa:bb:cc:dd:ee:ff"));
        assert_eq!(entries[0].interface.as_deref(), Some("en0"));
    }

    #[test]
    fn ndp_live_read_never_panics() {
        // Returns rows or an empty vec; never errors.
        let _ = ndp_table();
    }
}
