//! Hostname discovery: mDNS now, UPnP / DHCP hooks for later.
//!
//! MVP: resolve `.local` names via reverse-DNS lookup best-effort (the OS
//! resolver answers mDNS on all three desktop platforms), plus hooks where
//! UPnP (IGD `GetHosts`-style) and DHCP-lease-table providers can plug in.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::IpAddr;
use std::process::Command;

/// How a hostname was discovered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HostnameSource {
    Mdns,
    Upnp,
    Dhcp,
    Manual,
    Unknown,
}

/// Hostname + provenance for one IP.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostnameEntry {
    pub ip: String,
    pub hostname: Option<String>,
    pub source: HostnameSource,
}

/// Reverse-resolve one IP via `nslookup` (available on Windows/macOS/Linux).
/// Returns the first plausible hostname, or None.
pub fn reverse_lookup(ip: &str) -> Option<String> {
    let out = Command::new("nslookup").arg(ip).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        let line = line.trim();
        // Windows: "Name:    laptop.local"; Unix: "1.1.168.192.in-addr.arpa\tname = laptop.local."
        if let Some(name) = line
            .strip_prefix("Name:")
            .or_else(|| line.strip_prefix("name ="))
        {
            let name = name.trim().trim_end_matches('.').to_string();
            if !name.is_empty() {
                return Some(name);
            }
        }
    }
    None
}

/// mDNS-flavoured discovery: reverse-lookup each IP; strip the `.local` /
/// `.lan` suffix handling is left to the UI. Pure function over an injected
/// resolver so tests don't touch the network.
pub fn discover_with<F>(ips: &[String], mut resolve: F) -> HashMap<String, HostnameEntry>
where
    F: FnMut(&str) -> Option<String>,
{
    ips.iter()
        .map(|ip| {
            let hostname = resolve(ip);
            let source = if hostname.is_some() {
                HostnameSource::Mdns
            } else {
                HostnameSource::Unknown
            };
            (
                ip.clone(),
                HostnameEntry {
                    ip: ip.clone(),
                    hostname,
                    source,
                },
            )
        })
        .collect()
}

/// Discover hostnames for a list of IPs using the OS resolver.
pub fn discover_mdns(ips: &[String]) -> HashMap<String, HostnameEntry> {
    discover_with(ips, reverse_lookup)
}

/// HOOK: UPnP discovery (InternetGatewayDevice / hosts table).
/// Not implemented in the MVP — Starlink routers don't expose UPnP host
/// lists; kept as a seam for third-party routers that do.
pub fn discover_upnp(_gateway: &IpAddr) -> HashMap<String, HostnameEntry> {
    HashMap::new()
}

/// HOOK: DHCP lease-table discovery (router admin page / SNMP).
/// Not implemented in the MVP; kept as a seam.
pub fn discover_dhcp_leases(_gateway: &IpAddr) -> HashMap<String, HostnameEntry> {
    HashMap::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discover_marks_source() {
        let ips = vec!["192.168.1.2".to_string(), "192.168.1.3".to_string()];
        let map = discover_with(&ips, |ip| {
            (ip == "192.168.1.2").then(|| "laptop.local".to_string())
        });
        assert_eq!(map["192.168.1.2"].source, HostnameSource::Mdns);
        assert_eq!(map["192.168.1.3"].source, HostnameSource::Unknown);
    }

    #[test]
    fn hooks_return_empty_for_now() {
        let gw: IpAddr = "192.168.1.1".parse().unwrap();
        assert!(discover_upnp(&gw).is_empty());
        assert!(discover_dhcp_leases(&gw).is_empty());
    }
}
