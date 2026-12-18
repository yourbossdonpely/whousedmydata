//! Starlink block helper.
//!
//! There is NO public local API for blocking a client on a Starlink router,
//! so the MVP does not pretend to block programmatically. Instead it gives
//! the user everything the Starlink app needs (MAC + hostname + IP) with
//! one-click copy text, plus in-app steps. A router-polling probe note at
//! the bottom records what to investigate for future automation.

use serde::{Deserialize, Serialize};

/// Copy-ready block card for one device.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlockCard {
    pub device_name: String,
    pub mac: String,
    pub ip: String,
    /// Single-line text for the clipboard.
    pub copy_text: String,
    /// Steps to block this device in the official Starlink app.
    pub steps: Vec<String>,
}

/// Build the copy-ready block card for a device.
pub fn block_card(device_name: &str, mac: &str, ip: &str) -> BlockCard {
    let copy_text = format!("Block {device_name} — MAC {mac}, IP {ip}");
    let steps = vec![
        "Open the Starlink app on your phone (same Wi-Fi network).".to_string(),
        "Go to Settings → Network (or tap the network diagram people icon)."
            .to_string(),
        format!("Find “{device_name}” (MAC {mac}, IP {ip}) in the connected-devices list."),
        "Tap the device → Pause / Block (wording varies by app version)."
            .to_string(),
        "Return here and rescan: the device should show Offline.".to_string(),
    ];
    BlockCard {
        device_name: device_name.to_string(),
        mac: mac.to_string(),
        ip: ip.to_string(),
        copy_text,
        steps,
    }
}

/// Probe note: how a future version could poll the Starlink router itself.
/// Starlink routers expose an unauthenticated gRPC status service on
/// 192.168.1.1:9200 (see the `starlink-grpc-tools` community project). It
/// reports connected clients but offers no block/remove RPC, so even a full
/// integration would stay read-only for usage and rely on the app for
/// blocking. Next probe step: `grpcurl -plaintext 192.168.1.1:9200 list`.
pub fn router_probe_note() -> String {
    "Probe: Starlink router gRPC at 192.168.1.1:9200 (plaintext) exposes \
     dish/router status and client lists but no block RPC. Try \
     `grpcurl -plaintext 192.168.1.1:9200 list` on the LAN; if reachable, a \
     future release can poll per-client stats read-only. Blocking stays a \
     manual Starlink-app step until Starlink ships a local API."
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn card_contains_identifiers() {
        let card = block_card("Laptop", "aa:bb:cc:11:22:33", "192.168.1.20");
        assert!(card.copy_text.contains("aa:bb:cc:11:22:33"));
        assert!(card.steps.iter().any(|s| s.contains("Starlink app")));
    }
}
