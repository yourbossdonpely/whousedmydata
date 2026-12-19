//! Device model: the unit the UI lists, graphs, and blocks.

use crate::net::hostnames::HostnameSource;
use serde::{Deserialize, Serialize};

/// Wi-Fi band / link type. Only the local host's own association is resolvable
/// (OS WLAN channel/frequency mapping in [`crate::net::wifi`]); remote devices
/// stay [`Band::Unknown`] because ARP carries no 802.11 metadata and the
/// router's `wifi_get_clients` exposes no band fields
/// (see [`crate::net::wifi::remote_band_unknown_reason`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Band {
    #[default]
    Unknown,
    #[serde(rename = "2.4ghz")]
    Ghz2_4,
    #[serde(rename = "5ghz")]
    Ghz5,
    #[serde(rename = "6ghz")]
    Ghz6,
    Ethernet,
}

/// One LAN device.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Device {
    /// Display name, resolved through [`resolve_display_name`]: nickname,
    /// network hostname, OUI vendor, or `Unknown-<MAC>`.
    pub name: String,
    pub mac: String,
    pub ip: String,
    pub band: Band,
    pub online: bool,
    /// Current downlink bits/sec (live via `RateSampler`; see `rate_estimated`).
    pub down_bps: u64,
    /// Current uplink bits/sec.
    pub up_bps: u64,
    /// True when `down_bps`/`up_bps` are NOT live measurements (remote device
    /// without router polling yet, or unreadable local counters).
    #[serde(default)]
    pub rate_estimated: bool,
    /// Lifetime totals (bytes) accumulated in SQLite.
    pub total_down_bytes: u64,
    pub total_up_bytes: u64,
    pub hostname_source: HostnameSource,
    /// OUI vendor from the bundled snapshot, when the MAC has a known OUI.
    #[serde(default)]
    pub vendor: Option<String>,
    /// User nickname (MAC-keyed), when one is set.
    #[serde(default)]
    pub nickname: Option<String>,
    /// Last-seen timestamp (RFC 3339).
    pub last_seen: String,
}

/// Fallback display name when no source names the device.
pub fn unknown_name(mac: &str) -> String {
    format!("Unknown-{mac}")
}

/// Resolve the display name through the full chain (ask 3):
/// nickname > network hostname (mDNS > DHCP > NetBIOS > UPnP, merged by the
/// caller) > OUI vendor > `Unknown-<MAC>`. Returns the name plus the
/// provenance source for `Device::hostname_source`.
pub fn resolve_display_name(
    nickname: Option<&str>,
    hostname: Option<&str>,
    network_source: HostnameSource,
    vendor: Option<&str>,
    mac: &str,
) -> (String, HostnameSource) {
    if let Some(nick) = nickname.map(str::trim).filter(|n| !n.is_empty()) {
        return (nick.to_string(), HostnameSource::Nickname);
    }
    if let Some(host) = hostname.map(str::trim).filter(|h| !h.is_empty()) {
        return (host.to_string(), network_source);
    }
    if let Some(v) = vendor.map(str::trim).filter(|v| !v.is_empty()) {
        return (v.to_string(), HostnameSource::Oui);
    }
    (unknown_name(mac), HostnameSource::Unknown)
}

impl Device {
    pub fn now_rfc3339() -> String {
        chrono::Utc::now().to_rfc3339()
    }

    /// Build from an ARP row + optional hostname.
    pub fn from_arp(
        ip: &str,
        mac: &str,
        hostname: Option<&str>,
        source: HostnameSource,
    ) -> Self {
        Self {
            name: hostname.unwrap_or("Unknown device").to_string(),
            mac: mac.to_string(),
            ip: ip.to_string(),
            band: Band::Unknown,
            online: true,
            down_bps: 0,
            up_bps: 0,
            // Placeholder zeros until the sampler tick fills live rates.
            rate_estimated: true,
            total_down_bytes: 0,
            total_up_bytes: 0,
            hostname_source: source,
            vendor: crate::oui::vendor_for_mac(mac),
            nickname: None,
            last_seen: Self::now_rfc3339(),
        }
    }

    /// Build from an ARP row with the full naming chain: nickname first,
    /// then the merged network hostname, then OUI vendor, then
    /// `Unknown-<MAC>`. Prefer this over [`Device::from_arp`] for rows the
    /// UI lists.
    pub fn from_arp_with_naming(
        ip: &str,
        mac: &str,
        nickname: Option<&str>,
        hostname: Option<&str>,
        network_source: HostnameSource,
    ) -> Self {
        let vendor = crate::oui::vendor_for_mac(mac);
        let (name, source) = resolve_display_name(
            nickname,
            hostname,
            network_source,
            vendor.as_deref(),
            mac,
        );
        Self {
            name,
            mac: mac.to_string(),
            ip: ip.to_string(),
            band: Band::Unknown,
            online: true,
            down_bps: 0,
            up_bps: 0,
            rate_estimated: true,
            total_down_bytes: 0,
            total_up_bytes: 0,
            hostname_source: source,
            vendor,
            nickname: nickname
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .map(str::to_string),
            last_seen: Self::now_rfc3339(),
        }
    }
}

/// Deterministic mock devices for UI development / hybrid fill.
pub fn mock_devices() -> Vec<Device> {
    vec![
        Device {
            name: "Laptop (mock)".into(),
            mac: "aa:bb:cc:11:22:33".into(),
            ip: "192.168.1.20".into(),
            band: Band::Ghz5,
            online: true,
            down_bps: 12_500_000,
            up_bps: 1_200_000,
            rate_estimated: true,
            total_down_bytes: 48_000_000_000,
            total_up_bytes: 3_100_000_000,
            hostname_source: HostnameSource::Manual,
            vendor: None,
            nickname: None,
            last_seen: Device::now_rfc3339(),
        },
        Device {
            name: "Phone (mock)".into(),
            mac: "aa:bb:cc:44:55:66".into(),
            ip: "192.168.1.21".into(),
            band: Band::Ghz5,
            online: true,
            down_bps: 800_000,
            up_bps: 300_000,
            rate_estimated: true,
            total_down_bytes: 9_400_000_000,
            total_up_bytes: 900_000_000,
            hostname_source: HostnameSource::Manual,
            vendor: None,
            nickname: None,
            last_seen: Device::now_rfc3339(),
        },
        Device {
            name: "Smart TV (mock)".into(),
            mac: "aa:bb:cc:77:88:99".into(),
            ip: "192.168.1.22".into(),
            band: Band::Ghz2_4,
            online: false,
            down_bps: 0,
            up_bps: 0,
            rate_estimated: true,
            total_down_bytes: 120_000_000_000,
            total_up_bytes: 1_200_000_000,
            hostname_source: HostnameSource::Manual,
            vendor: None,
            nickname: None,
            last_seen: Device::now_rfc3339(),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_arp_defaults() {
        let d = Device::from_arp("192.168.1.5", "aa:bb:cc:00:11:22", None, HostnameSource::Unknown);
        assert_eq!(d.name, "Unknown device");
        assert!(d.online);
        assert_eq!(d.band, Band::Unknown);
    }

    #[test]
    fn mocks_have_unique_macs() {
        let mocks = mock_devices();
        let mut macs: Vec<_> = mocks.iter().map(|d| &d.mac).collect();
        macs.sort();
        macs.dedup();
        assert_eq!(macs.len(), mocks.len());
    }

    #[test]
    fn naming_chain_nickname_first() {
        let (name, source) = resolve_display_name(
            Some("Kid iPad"),
            Some("laptop.local"),
            HostnameSource::Mdns,
            Some("Apple"),
            "aa:bb:cc:00:11:22",
        );
        assert_eq!(name, "Kid iPad");
        assert_eq!(source, HostnameSource::Nickname);
        // Blank nicknames don't win.
        let (name, source) = resolve_display_name(
            Some("  "),
            Some("laptop.local"),
            HostnameSource::Mdns,
            Some("Apple"),
            "aa:bb:cc:00:11:22",
        );
        assert_eq!(name, "laptop.local");
        assert_eq!(source, HostnameSource::Mdns);
    }

    #[test]
    fn naming_chain_falls_back_to_vendor_then_unknown_mac() {
        let (name, source) = resolve_display_name(
            None,
            None,
            HostnameSource::Unknown,
            Some("Raspberry Pi Foundation"),
            "b8:27:eb:00:11:22",
        );
        assert_eq!(name, "Raspberry Pi Foundation");
        assert_eq!(source, HostnameSource::Oui);
        let (name, source) =
            resolve_display_name(None, None, HostnameSource::Unknown, None, "aa:bb:cc:00:11:22");
        assert_eq!(name, "Unknown-aa:bb:cc:00:11:22");
        assert_eq!(source, HostnameSource::Unknown);
    }

    #[test]
    fn from_arp_with_naming_applies_chain_and_vendor() {
        let d = Device::from_arp_with_naming(
            "192.168.1.30",
            "b8:27:eb:12:34:56",
            None,
            None,
            HostnameSource::Unknown,
        );
        assert_eq!(d.name, "Raspberry Pi Foundation");
        assert_eq!(d.hostname_source, HostnameSource::Oui);
        assert_eq!(d.vendor.as_deref(), Some("Raspberry Pi Foundation"));
        let d = Device::from_arp_with_naming(
            "192.168.1.31",
            "aa:bb:cc:00:11:22",
            Some("Shop PC"),
            Some("shop.local"),
            HostnameSource::Mdns,
        );
        assert_eq!(d.name, "Shop PC");
        assert_eq!(d.hostname_source, HostnameSource::Nickname);
        assert_eq!(d.nickname.as_deref(), Some("Shop PC"));
        let d = Device::from_arp_with_naming(
            "192.168.1.32",
            "aa:bb:cc:00:11:99",
            None,
            None,
            HostnameSource::Unknown,
        );
        assert_eq!(d.name, "Unknown-aa:bb:cc:00:11:99");
    }

    #[test]
    fn from_arp_still_fills_vendor_without_changing_name() {
        let d = Device::from_arp(
            "192.168.1.5",
            "b8:27:eb:12:34:56",
            None,
            HostnameSource::Unknown,
        );
        assert_eq!(d.name, "Unknown device");
        assert_eq!(d.vendor.as_deref(), Some("Raspberry Pi Foundation"));
    }
}
