//! Local-host Wi-Fi band detection (2.4 / 5 / 6 GHz).
//!
//! Only the local host's own association can be resolved: the OS WLAN APIs
//! report the channel/frequency the local radio is tuned to, which maps to a
//! band. Remote devices stay [`Band::Unknown`] — see
//! [`remote_band_unknown_reason`].
//!
//! Platform sources (all best-effort, all std-only):
//! - Windows: `netsh wlan show interfaces` (which itself reads Native WiFi).
//!   Needs Location services on; otherwise Windows denies the query and the
//!   band stays Unknown with that reason.
//! - macOS: the `airport -I` utility (CoreWLAN-backed) channel field.
//! - Linux: `iw dev <iface> link` frequency field (nl80211-backed).

use crate::devices::Band;

/// Map a centre frequency in MHz to a band (IEEE 802.11 frequency ranges).
pub fn frequency_to_band_mhz(mhz: u32) -> Band {
    match mhz {
        2400..=2500 => Band::Ghz2_4,
        5000..5925 => Band::Ghz5,
        5925..=7125 => Band::Ghz6,
        _ => Band::Unknown,
    }
}

/// Map a channel number to a band. Best-effort only: 6 GHz channel numbers
/// overlap the 2.4/5 GHz numbering, so prefer [`frequency_to_band_mhz`] when
/// a frequency is available (Linux `iw` reports one; Windows/macOS usually
/// report channel only).
pub fn channel_to_band(channel: u32) -> Band {
    match channel {
        1..=14 => Band::Ghz2_4,
        32..=177 => Band::Ghz5,
        _ => Band::Unknown,
    }
}

/// Map a Windows `Radio type` / PHY name to a band when no channel is known.
/// 802.11n/ax/be span bands, so they map to `None` (ambiguous).
pub fn radio_to_band(radio: &str) -> Option<Band> {
    let r = radio.to_lowercase();
    // Check longer / newer names first: "802.11ac" contains "802.11a".
    if r.contains("802.11be") || r.contains("802.11ax") || r.contains("802.11n") {
        return None;
    }
    if r.contains("802.11ac") || r.contains("802.11a") {
        return Some(Band::Ghz5);
    }
    if r.contains("802.11g") || r.contains("802.11b") {
        return Some(Band::Ghz2_4);
    }
    None
}

/// Band to display for one device row: the resolved local association for
/// the local host itself, [`Band::Unknown`] for every remote device (see
/// [`remote_band_unknown_reason`]). Centralizes the honesty rule so no call
/// site can guess a remote band.
pub fn band_for_device(is_local_host: bool, local: &WifiDetail) -> Band {
    if is_local_host {
        local.band
    } else {
        Band::Unknown
    }
}

/// Why remote devices keep [`Band::Unknown`].
pub fn remote_band_unknown_reason() -> &'static str {
    "Remote radio band is not observable from the host: ARP/NDP carry no \
     802.11 metadata, and the router's wifi_get_clients exposes per-client \
     byte counters only (no channel/frequency/band fields; UNIMPLEMENTED on \
     this LAN's dish, router :9200 filtered). Only the local host's own \
     association is resolvable via OS WLAN APIs."
}

/// One interface block from `netsh wlan show interfaces`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetshIface {
    pub name: String,
    pub connected: bool,
    pub band: Option<Band>,
    pub channel: Option<u32>,
    pub radio: Option<String>,
}

/// Parse `netsh wlan show interfaces` into per-interface blocks. Tolerates
/// missing `Band` lines (older Windows) and multiple adapters.
pub fn parse_netsh_interfaces(text: &str) -> Vec<NetshIface> {
    let mut ifaces = Vec::new();
    let mut cur: Option<NetshIface> = None;
    let push_cur = |cur: &mut Option<NetshIface>, ifaces: &mut Vec<NetshIface>| {
        if let Some(iface) = cur.take() {
            ifaces.push(iface);
        }
    };
    for line in text.lines() {
        let line = line.trim();
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim().to_lowercase();
        let value = value.trim();
        match key.as_str() {
            "name" => {
                push_cur(&mut cur, &mut ifaces);
                cur = Some(NetshIface {
                    name: value.to_string(),
                    connected: false,
                    band: None,
                    channel: None,
                    radio: None,
                });
            }
            "state" => {
                if let Some(c) = cur.as_mut() {
                    c.connected = value.eq_ignore_ascii_case("connected");
                }
            }
            "band" => {
                if let Some(c) = cur.as_mut() {
                    let v = value.to_lowercase();
                    c.band = if v.contains("2.4") {
                        Some(Band::Ghz2_4)
                    } else if v.contains('6') {
                        Some(Band::Ghz6)
                    } else if v.contains('5') {
                        Some(Band::Ghz5)
                    } else {
                        None
                    };
                }
            }
            "channel" => {
                if let Some(c) = cur.as_mut() {
                    c.channel = value.split_whitespace().next().and_then(|n| n.parse().ok());
                }
            }
            "radio type" => {
                if let Some(c) = cur.as_mut() {
                    c.radio = Some(value.to_string());
                }
            }
            _ => {}
        }
    }
    push_cur(&mut cur, &mut ifaces);
    ifaces
}

/// Resolve the band for one parsed `netsh` interface: explicit `Band` line
/// first, then channel mapping, then radio-type hint.
pub fn netsh_band(iface: &NetshIface) -> Band {
    if let Some(band) = iface.band {
        return band;
    }
    if let Some(ch) = iface.channel {
        let band = channel_to_band(ch);
        if band != Band::Unknown {
            return band;
        }
    }
    if let Some(radio) = &iface.radio
        && let Some(band) = radio_to_band(radio)
    {
        return band;
    }
    Band::Unknown
}

/// Parse the `channel:` line of macOS `airport -I` output
/// (e.g. `channel: 44,+1` or `channel: 6`). Returns the primary channel.
pub fn parse_airport_channel(text: &str) -> Option<u32> {
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line
            .strip_prefix("channel:")
            .or_else(|| line.strip_prefix("Channel:"))
        {
            let first = rest.split(',').next()?.trim();
            if let Ok(ch) = first.parse::<u32>() {
                return Some(ch);
            }
        }
    }
    None
}

/// Parse a frequency in MHz out of Linux `iw` output (`freq: 5180` from
/// `iw dev <iface> link`, or `channel 44 (5220 MHz)` from `iw dev info`).
pub fn parse_iw_freq_mhz(text: &str) -> Option<u32> {
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.split_once("freq:").map(|(_, v)| v)
            && let Some(mhz) = rest.split_whitespace().next().and_then(|n| n.parse().ok())
        {
            return Some(mhz);
        }
        // `channel 44 (5220 MHz)` fallback.
        if line.contains("channel") && line.contains("MHz") {
            let digits: String = line
                .split('(')
                .nth(1)
                .unwrap_or("")
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if let Ok(mhz) = digits.parse::<u32>() {
                return Some(mhz);
            }
        }
    }
    None
}

/// The local host's Wi-Fi association as a band, with evidence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WifiDetail {
    pub band: Band,
    pub channel: Option<u32>,
    pub frequency_mhz: Option<u32>,
    pub note: String,
}

fn unknown(note: String) -> WifiDetail {
    WifiDetail {
        band: Band::Unknown,
        channel: None,
        frequency_mhz: None,
        note,
    }
}

/// Detect the local host's Wi-Fi band via the platform WLAN source.
/// Never fails: failures yield `Band::Unknown` with the reason in `note`.
pub fn local_wifi_detail() -> WifiDetail {
    #[cfg(windows)]
    {
        windows_detail()
    }
    #[cfg(target_os = "macos")]
    {
        macos_detail()
    }
    #[cfg(target_os = "linux")]
    {
        linux_detail()
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        unknown("unsupported platform for WLAN band detection".to_string())
    }
}

#[cfg(windows)]
fn windows_detail() -> WifiDetail {
    let out = std::process::Command::new("netsh")
        .args(["wlan", "show", "interfaces"])
        .output();
    let out = match out {
        Ok(o) => o,
        Err(e) => return unknown(format!("netsh unavailable: {e}")),
    };
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    if combined.contains("Access is denied")
        || combined.to_lowercase().contains("location permission")
    {
        return unknown(
            "Windows denied the WLAN query (WlanQueryInterface access denied): \
             enable Location services for band detection."
                .to_string(),
        );
    }
    let ifaces = parse_netsh_interfaces(&combined);
    let connected: Vec<&NetshIface> = ifaces.iter().filter(|i| i.connected).collect();
    if connected.is_empty() {
        if ifaces.is_empty() {
            return unknown("no wireless interface found (netsh reports none)".to_string());
        }
        return unknown("Wi-Fi is disconnected: no association to map".to_string());
    }
    // Prefer the first connected interface that resolves to a known band.
    for iface in &connected {
        let band = netsh_band(iface);
        if band != Band::Unknown {
            return WifiDetail {
                band,
                channel: iface.channel,
                frequency_mhz: None,
                note: format!(
                    "netsh: {} on channel {}",
                    iface.name,
                    iface
                        .channel
                        .map(|c| c.to_string())
                        .unwrap_or_else(|| "?".to_string())
                ),
            };
        }
    }
    let iface = connected[0];
    unknown(format!(
        "netsh: {} connected but reports no usable band/channel",
        iface.name
    ))
}

#[cfg(target_os = "macos")]
fn macos_detail() -> WifiDetail {
    const AIRPORT: &str =
        "/System/Library/PrivateFrameworks/Apple80211.framework/Versions/Current/Resources/airport";
    let out = std::process::Command::new(AIRPORT).arg("-I").output();
    let out = match out {
        Ok(o) => o,
        Err(e) => {
            return unknown(format!(
                "airport utility unavailable ({e}); CoreWLAN channel unknown"
            ));
        }
    };
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    if text.contains("AirPort: Off") {
        return unknown("Wi-Fi is off (AirPort: Off)".to_string());
    }
    match parse_airport_channel(&text) {
        Some(ch) => WifiDetail {
            band: channel_to_band(ch),
            channel: Some(ch),
            frequency_mhz: None,
            note: format!("airport -I channel {ch}"),
        },
        None => unknown("airport -I reports no channel (disconnected?)".to_string()),
    }
}

#[cfg(target_os = "linux")]
fn linux_detail() -> WifiDetail {
    let wifi_ifaces: Vec<String> = default_net::get_interfaces()
        .into_iter()
        .filter(|i| {
            crate::net::classify_interface(&i.name, i.is_loopback())
                == crate::net::InterfaceKind::Wifi
        })
        .map(|i| i.name)
        .collect();
    if wifi_ifaces.is_empty() {
        return unknown("no Wi-Fi interface found".to_string());
    }
    for name in &wifi_ifaces {
        let out = std::process::Command::new("iw")
            .args(["dev", name, "link"])
            .output();
        let out = match out {
            Ok(o) => o,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return unknown("`iw` not installed: cannot read nl80211 association".to_string());
            }
            Err(_) => continue,
        };
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        if text.contains("Not connected") {
            continue;
        }
        if let Some(mhz) = parse_iw_freq_mhz(&text) {
            return WifiDetail {
                band: frequency_to_band_mhz(mhz),
                channel: None,
                frequency_mhz: Some(mhz),
                note: format!("iw dev {name} link freq {mhz} MHz"),
            };
        }
    }
    unknown("no Wi-Fi interface is associated".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frequency_ranges_map() {
        assert_eq!(frequency_to_band_mhz(2412), Band::Ghz2_4);
        assert_eq!(frequency_to_band_mhz(2484), Band::Ghz2_4);
        assert_eq!(frequency_to_band_mhz(5180), Band::Ghz5);
        assert_eq!(frequency_to_band_mhz(5825), Band::Ghz5);
        assert_eq!(frequency_to_band_mhz(5955), Band::Ghz6);
        assert_eq!(frequency_to_band_mhz(6115), Band::Ghz6);
        assert_eq!(frequency_to_band_mhz(0), Band::Unknown);
        assert_eq!(frequency_to_band_mhz(900), Band::Unknown);
    }

    #[test]
    fn channels_map() {
        assert_eq!(channel_to_band(1), Band::Ghz2_4);
        assert_eq!(channel_to_band(11), Band::Ghz2_4);
        assert_eq!(channel_to_band(36), Band::Ghz5);
        assert_eq!(channel_to_band(149), Band::Ghz5);
        assert_eq!(channel_to_band(0), Band::Unknown);
    }

    #[test]
    fn radios_map() {
        assert_eq!(radio_to_band("802.11b"), Some(Band::Ghz2_4));
        assert_eq!(radio_to_band("802.11g"), Some(Band::Ghz2_4));
        assert_eq!(radio_to_band("802.11a"), Some(Band::Ghz5));
        assert_eq!(radio_to_band("802.11ac"), Some(Band::Ghz5));
        assert_eq!(radio_to_band("802.11n"), None);
        assert_eq!(radio_to_band("802.11ax"), None);
        assert_eq!(radio_to_band("802.11be"), None);
        assert_eq!(radio_to_band("Bluetooth"), None);
    }

    const NETSH_CONNECTED: &str = "There is 1 interface on the system:\r\n\
        \r\n    Name                   : Wi-Fi\r\n    State                  : connected\r\n\
        \x20   SSID                   : HomeNet\r\n    Radio type             : 802.11ac\r\n\
        \x20   Band                   : 5 GHz\r\n    Channel                : 44\r\n";

    const NETSH_LEGACY_NO_BAND: &str = "    Name                   : Wi-Fi\r\n\
        \x20   State                  : connected\r\n    Radio type             : 802.11n\r\n\
        \x20   Channel                : 6\r\n";

    #[test]
    fn parses_netsh_connected() {
        let ifaces = parse_netsh_interfaces(NETSH_CONNECTED);
        assert_eq!(ifaces.len(), 1);
        assert_eq!(ifaces[0].name, "Wi-Fi");
        assert!(ifaces[0].connected);
        assert_eq!(ifaces[0].band, Some(Band::Ghz5));
        assert_eq!(ifaces[0].channel, Some(44));
        assert_eq!(netsh_band(&ifaces[0]), Band::Ghz5);
    }

    #[test]
    fn netsh_falls_back_to_channel_then_radio() {
        let ifaces = parse_netsh_interfaces(NETSH_LEGACY_NO_BAND);
        assert_eq!(ifaces.len(), 1);
        // No Band line; channel 6 resolves.
        assert_eq!(netsh_band(&ifaces[0]), Band::Ghz2_4);
        let radio_only = NetshIface {
            name: "Wi-Fi".into(),
            connected: true,
            band: None,
            channel: None,
            radio: Some("802.11a".into()),
        };
        assert_eq!(netsh_band(&radio_only), Band::Ghz5);
        let ambiguous = NetshIface {
            radio: Some("802.11ax".into()),
            ..radio_only.clone()
        };
        assert_eq!(netsh_band(&ambiguous), Band::Unknown);
    }

    #[test]
    fn netsh_disconnected_is_not_connected() {
        let ifaces = parse_netsh_interfaces(
            "    Name                   : Wi-Fi\r\n    State : disconnected\r\n",
        );
        assert_eq!(ifaces.len(), 1);
        assert!(!ifaces[0].connected);
    }

    const AIRPORT: &str = "     agrCtlRSSI: -58\n     state: running\n     channel: 44,+1\n";
    const AIRPORT_24: &str = "     state: running\n     channel: 6\n";

    #[test]
    fn parses_airport_channels() {
        assert_eq!(parse_airport_channel(AIRPORT), Some(44));
        assert_eq!(parse_airport_channel(AIRPORT_24), Some(6));
        assert_eq!(parse_airport_channel("state: init\n"), None);
        assert_eq!(
            channel_to_band(parse_airport_channel(AIRPORT).unwrap()),
            Band::Ghz5
        );
    }

    const IW_LINK: &str =
        "Connected to aa:bb:cc:dd:ee:ff (on wlan0)\n\tSSID: HomeNet\n\tfreq: 5180\n";
    const IW_INFO: &str = "wdev 0x1\n\tchannel 6 (2437 MHz), width: 20 MHz\n";

    #[test]
    fn parses_iw_frequencies() {
        assert_eq!(parse_iw_freq_mhz(IW_LINK), Some(5180));
        assert_eq!(parse_iw_freq_mhz(IW_INFO), Some(2437));
        assert_eq!(parse_iw_freq_mhz("Not connected.\n"), None);
        assert_eq!(
            frequency_to_band_mhz(parse_iw_freq_mhz(IW_LINK).unwrap()),
            Band::Ghz5
        );
    }

    #[test]
    fn remote_reason_is_documented() {
        let r = remote_band_unknown_reason();
        assert!(r.contains("ARP"));
        assert!(r.contains("wifi_get_clients"));
    }

    #[test]
    fn band_for_device_keeps_remote_unknown() {
        let local = WifiDetail {
            band: Band::Ghz5,
            channel: Some(44),
            frequency_mhz: None,
            note: "test".into(),
        };
        assert_eq!(band_for_device(true, &local), Band::Ghz5);
        assert_eq!(band_for_device(false, &local), Band::Unknown);
        let unknown = WifiDetail {
            band: Band::Unknown,
            channel: None,
            frequency_mhz: None,
            note: "test".into(),
        };
        assert_eq!(band_for_device(true, &unknown), Band::Unknown);
        assert_eq!(band_for_device(false, &unknown), Band::Unknown);
    }

    #[test]
    fn local_detail_never_panics() {
        // Live call: on any platform returns Unknown-or-better with a note.
        let d = local_wifi_detail();
        assert!(!d.note.is_empty());
    }
}
