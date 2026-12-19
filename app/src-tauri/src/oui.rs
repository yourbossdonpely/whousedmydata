//! Bundled OUI vendor lookup (local-first, no network).
//!
//! The vendor snapshot in [`OUI_CSV`] ships with the app and is parsed once
//! into a process-wide map. Locally-administered (randomized) MACs never
//! resolve — there is no OUI to look up when the U/L bit is set.

use std::collections::HashMap;
use std::sync::OnceLock;

/// Raw snapshot text, compiled into the binary.
const OUI_CSV: &str = include_str!("oui.csv");

fn table() -> &'static HashMap<String, String> {
    static TABLE: OnceLock<HashMap<String, String>> = OnceLock::new();
    TABLE.get_or_init(|| parse_snapshot(OUI_CSV))
}

/// Parse snapshot text into OUI -> vendor. Skips blanks, `#` comments, and
/// malformed rows so one bad line can't break the whole table.
pub fn parse_snapshot(text: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (oui, vendor) = match line.split_once(',') {
            Some(pair) => pair,
            None => continue,
        };
        let oui = oui.trim().to_uppercase();
        let vendor = vendor.trim().to_string();
        if oui.len() != 6
            || !oui.bytes().all(|b| b.is_ascii_hexdigit())
            || vendor.is_empty()
        {
            continue;
        }
        out.entry(oui).or_insert(vendor);
    }
    out
}

/// Normalize a MAC to its 6-hex-digit OUI prefix, or None when the MAC is
/// malformed or locally administered (U/L bit set: randomized, no OUI).
pub fn oui_prefix(mac: &str) -> Option<String> {
    let hex: String = mac
        .bytes()
        .filter(u8::is_ascii_hexdigit)
        .map(|b| b as char)
        .collect();
    if hex.len() < 6 {
        return None;
    }
    let prefix = hex[..6].to_uppercase();
    // U/L bit: bit 1 of the first octet (second hex digit's low bit).
    let second = u8::from_str_radix(&prefix[1..2], 16).ok()?;
    if second & 0x2 != 0 {
        return None;
    }
    Some(prefix)
}

/// Vendor display name for a MAC, or None when unknown / randomized.
pub fn vendor_for_mac(mac: &str) -> Option<String> {
    table().get(oui_prefix(mac)?.as_str()).cloned()
}

/// Number of OUI rows in the bundled snapshot (for diagnostics/tests).
pub fn snapshot_len() -> usize {
    table().len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_ouis_resolve() {
        assert_eq!(
            vendor_for_mac("B8:27:EB:12:34:56").as_deref(),
            Some("Raspberry Pi Foundation")
        );
        assert_eq!(
            vendor_for_mac("00:17:88:aa:bb:cc").as_deref(),
            Some("Signify (Philips Hue)")
        );
    }

    #[test]
    fn separators_and_case_insensitive() {
        assert_eq!(
            vendor_for_mac("b8-27-eb-12-34-56"),
            vendor_for_mac("B8:27:EB:12:34:56")
        );
        assert_eq!(
            vendor_for_mac("b827.eb1234"),
            vendor_for_mac("B8:27:EB:12:34:56")
        );
    }

    #[test]
    fn unknown_and_randomized_yield_none() {
        assert_eq!(vendor_for_mac("00:00:00:00:00:00"), None);
        assert_eq!(vendor_for_mac("not-a-mac"), None);
        assert_eq!(vendor_for_mac(""), None);
        // Locally administered (second hex digit has bit 1 set).
        assert_eq!(vendor_for_mac("02:00:00:11:22:33"), None);
        assert_eq!(vendor_for_mac("B6:27:EB:12:34:56"), None);
    }

    #[test]
    fn snapshot_parses_with_comments_and_bad_rows() {
        let t = parse_snapshot("# c\n\nABCDEF,Acme\nbad-row\n12,G\nABCDEF,Other\n");
        assert_eq!(t.len(), 1);
        assert_eq!(t["ABCDEF"], "Acme");
    }

    #[test]
    fn bundled_snapshot_is_nontrivial() {
        assert!(snapshot_len() >= 100, "snapshot has {} rows", snapshot_len());
    }
}
