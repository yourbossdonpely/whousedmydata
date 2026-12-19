//! Starlink block helper + read-only router polling.
//!
//! There is NO public local API for blocking a client on a Starlink router,
//! so the MVP does not pretend to block programmatically. Instead it gives
//! the user everything the Starlink app needs (MAC + hostname + IP) with
//! one-click copy text, plus in-app steps.
//!
//! Read-only polling IS possible and is implemented below with the std-only
//! gRPC client ([`crate::grpc`]) and schema ([`crate::proto`]):
//!
//! - The ROUTER (default gateway, usually 192.168.1.1) may serve
//!   `wifi_get_clients` on TCP :9200 with per-client `rx_stats.bytes` /
//!   `tx_stats.bytes` when the `*_valid` flags are set. Those counters are
//!   the only source that can mark a remote device measured.
//! - The DISH (fixed 192.168.100.1:9200) serves `getStatus` with whole-link
//!   throughput only — aggregate context, never per-device attribution.
//!
//! Observed 2026-12-18 on this LAN: router :9200 closed (gRPC
//! DEADLINE_EXCEEDED), dish :9200 serving api_version 45 with aggregate
//! downlink/uplink only, dish answering UNIMPLEMENTED to `wifi_get_clients`
//! and `get_network_interfaces`, no SSDP replies (no UPnP IGD), and a
//! static 5305-byte Starlink page on router :80 with no API surface. So on
//! this network the router exposes no per-device counters and remote
//! devices stay `estimated=true` — honestly, with the evidence attached.

use crate::grpc::{GrpcError, grpc_unary};
use crate::net::upnp;
use crate::proto::{
    self, DEVICE_HANDLE_PATH, LinkStatus, REQ_GET_STATUS, REQ_WIFI_GET_CLIENTS, WifiClientStats,
};
use crate::rates::InterfaceCounters;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::time::Duration;

/// Starlink gRPC port (dish and, where served, router).
pub const GRPC_PORT: u16 = 9200;
/// Dish address is fixed by Starlink; reachable through the router.
pub const DISH_ADDR: &str = "192.168.100.1";
/// Per-RPC timeout: LAN calls answer in milliseconds; anything slower is
/// treated as absent so UI ticks never stall.
pub const POLL_TIMEOUT: Duration = Duration::from_millis(900);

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

/// Router gRPC candidates: the default gateway first, then Starlink's
/// default router address (deduped).
pub fn router_candidates() -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(gw) = default_net::get_default_gateway() {
        let ip = gw.ip_addr.to_string();
        if !out.contains(&ip) {
            out.push(ip);
        }
    }
    for fallback in ["192.168.1.1", "192.168.0.1"] {
        if !out.iter().any(|ip: &String| ip == fallback) {
            out.push(fallback.to_string());
        }
    }
    out
}

/// Read-only `getStatus` against one host (dish or router).
pub fn poll_link_status(host: &str) -> Result<LinkStatus, GrpcError> {
    let resp = grpc_unary(
        host,
        GRPC_PORT,
        DEVICE_HANDLE_PATH,
        &proto::handle_request(REQ_GET_STATUS),
        POLL_TIMEOUT,
    )?;
    proto::extract_link_status(&resp.body)
        .ok_or_else(|| GrpcError::Http2("getStatus reply had no link status".to_string()))
}

/// Read-only `wifi_get_clients` against one host. Only routers implement
/// it; the dish answers UNIMPLEMENTED (gRPC status 12).
pub fn poll_wifi_clients(host: &str) -> Result<Vec<WifiClientStats>, GrpcError> {
    let resp = grpc_unary(
        host,
        GRPC_PORT,
        DEVICE_HANDLE_PATH,
        &proto::handle_request(REQ_WIFI_GET_CLIENTS),
        POLL_TIMEOUT,
    )?;
    Ok(proto::extract_wifi_clients(&resp.body))
}

/// Fold one `wifi_get_clients` reply into MAC-keyed cumulative counters.
/// Only entries with valid byte counters in BOTH directions are included;
/// half-valid or counter-less clients stay out so their devices keep
/// `estimated=true`.
pub fn counters_from_clients(
    clients: &[WifiClientStats],
) -> HashMap<String, InterfaceCounters> {
    let mut counters = HashMap::new();
    for client in clients {
        if let Some(c) = proto::client_counters(client) {
            counters.insert(client.mac.clone(), c);
        }
    }
    counters
}

/// Per-device counters polled from the first router candidate that serves
/// valid client byte counters. Empty when no candidate serves them (the
/// common case: remote devices stay estimated).
#[derive(Debug, Clone, Default)]
pub struct RemotePoll {
    pub counters: HashMap<String, InterfaceCounters>,
    pub clients_seen: usize,
    pub source_host: Option<String>,
    pub note: String,
}

pub fn poll_remote_counters() -> RemotePoll {
    // Candidates race in parallel so one blackholed router can't multiply
    // the timeout; candidate order breaks ties.
    let hosts = router_candidates();
    let mut results: Vec<(String, Result<Vec<WifiClientStats>, GrpcError>)> =
        Vec::with_capacity(hosts.len());
    std::thread::scope(|s| {
        let mut handles = Vec::with_capacity(hosts.len());
        for host in &hosts {
            handles.push((host.clone(), s.spawn(|| poll_wifi_clients(host))));
        }
        for (host, handle) in handles {
            match handle.join() {
                Ok(r) => results.push((host, r)),
                Err(_) => results.push((
                    host,
                    Err(GrpcError::Http2("poll thread panicked".to_string())),
                )),
            }
        }
    });
    let mut clients_seen = 0usize;
    let mut errors: Vec<String> = Vec::new();
    for (host, result) in &results {
        match result {
            Ok(clients) => {
                clients_seen = clients_seen.max(clients.len());
                let counters = counters_from_clients(clients);
                if !counters.is_empty() {
                    return RemotePoll {
                        counters,
                        clients_seen,
                        source_host: Some(host.clone()),
                        note: format!("measured via router {host} wifi_get_clients"),
                    };
                }
                errors.push(format!(
                    "{host}: {} client(s), no valid byte counters",
                    clients.len()
                ));
            }
            Err(e) => errors.push(format!("{host}: {e}")),
        }
    }
    RemotePoll {
        counters: HashMap::new(),
        clients_seen,
        source_host: None,
        note: if errors.is_empty() {
            "no router candidates".to_string()
        } else {
            format!("no per-device counters ({})", errors.join("; "))
        },
    }
}

/// What the router's HTTP root serves (title + API-surface sniff).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HttpRootInfo {
    pub url: String,
    pub status: u16,
    pub title: String,
    pub body_len: usize,
    pub has_api_refs: bool,
}

fn extract_title(body: &str) -> String {
    let lower = body.to_lowercase();
    let (Some(start), Some(end)) = (lower.find("<title>"), lower.find("</title>")) else {
        return String::new();
    };
    let start = start + "<title>".len();
    if end <= start {
        return String::new();
    }
    body[start..end].trim().to_string()
}

/// Fetch `http://host/` and sniff for a usable status/lease API.
pub fn fetch_http_root(host: &str) -> HttpRootInfo {
    let url = format!("http://{host}/");
    let (status, body) = upnp::http_request("GET", &url, None, Duration::from_millis(800))
        .unwrap_or((0, String::new()));
    let lower = body.to_lowercase();
    let has_api_refs = [
        "fetch(",
        "xmlhttprequest",
        "/api/",
        ".json",
        "getclients",
        "lease",
    ]
    .iter()
    .any(|needle| lower.contains(needle));
    HttpRootInfo {
        url,
        status,
        title: extract_title(&body),
        body_len: body.len(),
        has_api_refs,
    }
}

/// Full structured router probe for the UI / diagnostics.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RouterProbe {
    pub dish_link: Option<LinkStatus>,
    pub dish_error: Option<String>,
    pub router_host: Option<String>,
    pub clients_seen: usize,
    pub counters_found: usize,
    pub router_error: String,
    pub http_root: HttpRootInfo,
    pub upnp: upnp::UpnpProbe,
    pub summary: String,
}

/// Run every read-only router probe (dish gRPC, router gRPC, HTTP root,
/// UPnP). Takes a few seconds on SSDP silence; call off the UI thread.
pub fn probe_router() -> RouterProbe {
    let (dish_link, dish_error) = match poll_link_status(DISH_ADDR) {
        Ok(link) => (Some(link), None),
        Err(e) => (None, Some(e.to_string())),
    };
    let remote = poll_remote_counters();
    let gateway = default_net::get_default_gateway()
        .map(|g| g.ip_addr.to_string())
        .unwrap_or_else(|_| "192.168.1.1".to_string());
    let http_root = fetch_http_root(&gateway);
    let upnp = upnp::probe_upnp();
    let summary = if remote.counters.is_empty() {
        format!(
            "Remote rates stay estimated: {}. Dish link: {}. UPnP: {}.",
            remote.note,
            dish_link
                .as_ref()
                .map(|l| format!(
                    "{:.1}/{:.1} Mbps down/up (aggregate)",
                    l.down_bps / 1e6,
                    l.up_bps / 1e6
                ))
                .or(dish_error.clone())
                .unwrap_or_else(|| "unknown".to_string()),
            upnp.note
        )
    } else {
        format!(
            "Remote rates measured for {} device(s) via {}.",
            remote.counters.len(),
            remote.source_host.clone().unwrap_or_default()
        )
    };
    RouterProbe {
        dish_link,
        dish_error,
        router_host: remote.source_host,
        clients_seen: remote.clients_seen,
        counters_found: remote.counters.len(),
        router_error: remote.note,
        http_root,
        upnp,
        summary,
    }
}

/// Probe note: what the app polls read-only, plus the live fast-check
/// outcome (TCP reachability of router/dish gRPC).
pub fn router_probe_note() -> String {
    use std::net::{TcpStream, ToSocketAddrs};
    fn tcp_open(host: &str, port: u16) -> bool {
        let addr = format!("{host}:{port}");
        addr.to_socket_addrs()
            .ok()
            .and_then(|mut it| it.next())
            .and_then(|sock| TcpStream::connect_timeout(&sock, Duration::from_millis(350)).ok())
            .is_some()
    }
    let mut live = Vec::new();
    for host in router_candidates() {
        live.push(format!(
            "router {host}:9200 {}",
            if tcp_open(&host, GRPC_PORT) {
                "reachable"
            } else {
                "closed"
            }
        ));
    }
    live.push(format!(
        "dish {DISH_ADDR}:9200 {}",
        if tcp_open(DISH_ADDR, GRPC_PORT) {
            "reachable"
        } else {
            "closed"
        }
    ));
    format!(
        "Read-only polling: router wifi_get_clients on :9200 (per-client \
         bytes when served) + dish getStatus on 192.168.100.1:9200 \
         (aggregate link only). Live check — {}. Blocking stays a manual \
         Starlink-app step: no local block API exists.",
        live.join(", ")
    )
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

    #[test]
    fn candidates_cover_starlink_defaults() {
        let cands = router_candidates();
        assert!(cands.contains(&"192.168.1.1".to_string()));
        assert!(cands.contains(&"192.168.0.1".to_string()));
        let mut sorted = cands.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), cands.len());
    }

    #[test]
    fn title_extraction() {
        assert_eq!(
            extract_title("<html><head><title>Starlink</title></head>"),
            "Starlink"
        );
        assert_eq!(extract_title("no title here"), "");
        assert_eq!(extract_title("<title>unclosed"), "");
    }

    #[test]
    fn counters_keep_valid_clients_only() {
        let clients = vec![
            WifiClientStats {
                mac: "aa:bb:cc:00:00:01".to_string(),
                rx_bytes: Some(100),
                tx_bytes: Some(800),
                ..Default::default()
            },
            WifiClientStats {
                mac: "aa:bb:cc:00:00:02".to_string(),
                rx_bytes: None, // half-valid: stays estimated
                tx_bytes: Some(50),
                ..Default::default()
            },
            WifiClientStats {
                mac: "aa:bb:cc:00:00:03".to_string(),
                ..Default::default()
            },
        ];
        let counters = counters_from_clients(&clients);
        assert_eq!(counters.len(), 1);
        assert_eq!(
            counters["aa:bb:cc:00:00:01"],
            InterfaceCounters {
                rx_bytes: 800,
                tx_bytes: 100
            }
        );
    }

    #[test]
    fn empty_poll_is_honest() {
        // The no-counters shape the sampler sees on most networks.
        let poll = RemotePoll::default();
        assert!(poll.counters.is_empty());
        assert!(poll.source_host.is_none());
    }
}
