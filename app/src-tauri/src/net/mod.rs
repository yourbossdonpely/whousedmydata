//! Network interface + gateway discovery for the WhoUsedMyData MVP.
//!
//! Uses the `default-net` crate (cross-platform) to enumerate interfaces and
//! resolve the default gateway. `InterfaceKind` is a coarse, UI-friendly
//! classification derived from interface names/flags.

pub mod arp;
pub mod hostnames;
pub mod ndp;
pub mod upnp;
pub mod wifi;

use serde::{Deserialize, Serialize};

/// Coarse interface classification for the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InterfaceKind {
    /// Wired Ethernet.
    Ethernet,
    /// 802.11 wireless.
    Wifi,
    /// Starlink router LAN (heuristic: gateway in 192.168.1.0/24 on a
    /// non-virtual interface, matching Starlink's default 192.168.1.1).
    Starlink,
    /// Loopback / virtual / tunnel / anything unclassified.
    Other,
}

/// One local network interface with its addresses.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InterfaceInfo {
    pub name: String,
    pub index: u32,
    pub kind: InterfaceKind,
    pub mac: Option<String>,
    pub ipv4: Vec<String>,
    pub ipv6: Vec<String>,
    pub is_up: bool,
    pub is_loopback: bool,
}

/// Default gateway info.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GatewayInfo {
    pub ip: String,
    pub mac: Option<String>,
    pub interface_name: String,
}

/// Classify an interface by OS-provided name. Best-effort heuristics:
/// Windows uses "Wi-Fi"/"Ethernet", macOS "en0/en1", Linux "wlan*/eth*".
pub fn classify_interface(name: &str, is_loopback: bool) -> InterfaceKind {
    if is_loopback {
        return InterfaceKind::Other;
    }
    let lower = name.to_lowercase();
    if lower.contains("loopback")
        || lower.contains("virtual")
        || lower.contains("vmware")
        || lower.contains("vethernet")
        || lower.contains("tailscale")
        || lower.contains("tun")
        || lower.contains("docker")
    {
        return InterfaceKind::Other;
    }
    if lower.contains("wi-fi")
        || lower.contains("wifi")
        || lower.contains("wlan")
        || lower.contains("wireless")
        || lower.contains("airport")
    {
        return InterfaceKind::Wifi;
    }
    InterfaceKind::Ethernet
}

/// List all local interfaces.
pub fn list_interfaces() -> Vec<InterfaceInfo> {
    default_net::get_interfaces()
        .into_iter()
        .map(|iface| {
            let (mut v4, mut v6) = (Vec::new(), Vec::new());
            for addr in &iface.ipv4 {
                v4.push(addr.addr.to_string());
            }
            for addr in &iface.ipv6 {
                v6.push(addr.addr.to_string());
            }
            let loopback = iface.is_loopback();
            let is_up = iface.is_up();
            InterfaceInfo {
                kind: classify_interface(&iface.name, loopback),
                name: iface.name,
                index: iface.index,
                mac: iface.mac_addr.map(|m| m.to_string()),
                ipv4: v4,
                ipv6: v6,
                is_up,
                is_loopback: loopback,
            }
        })
        .collect()
}

/// Resolve the default gateway, plus its MAC from the ARP table when known.
pub fn default_gateway() -> Option<GatewayInfo> {
    let gw = default_net::get_default_gateway().ok()?;
    let mac = if gw.mac_addr == default_net::mac::MacAddr::zero() {
        arp::arp_table()
            .iter()
            .find(|e| e.ip == gw.ip_addr.to_string())
            .and_then(|e| e.mac.clone())
    } else {
        Some(gw.mac_addr.to_string())
    };
    let interface_name = default_net::get_default_interface()
        .map(|i| i.name)
        .unwrap_or_default();
    Some(GatewayInfo {
        ip: gw.ip_addr.to_string(),
        mac,
        interface_name,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_common_names() {
        assert_eq!(classify_interface("Wi-Fi", false), InterfaceKind::Wifi);
        assert_eq!(classify_interface("wlan0", false), InterfaceKind::Wifi);
        assert_eq!(classify_interface("Ethernet", false), InterfaceKind::Ethernet);
        assert_eq!(classify_interface("eth0", false), InterfaceKind::Ethernet);
        assert_eq!(
            classify_interface("vEthernet (WSL)", false),
            InterfaceKind::Other
        );
        assert_eq!(
            classify_interface("Loopback Pseudo-Interface 1", true),
            InterfaceKind::Other
        );
    }

    #[test]
    fn lists_at_least_loopback() {
        // Every host has at least one interface.
        assert!(!list_interfaces().is_empty());
    }
}
