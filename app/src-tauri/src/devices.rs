//! Device model: the unit the UI lists, graphs, and blocks.

use crate::net::hostnames::HostnameSource;
use serde::{Deserialize, Serialize};

/// Wi-Fi band / link type as reported (best-effort; ARP alone can't tell).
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
    /// Display name: mDNS hostname, DHCP name, or "Unknown device".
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
    /// Last-seen timestamp (RFC 3339).
    pub last_seen: String,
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
}
