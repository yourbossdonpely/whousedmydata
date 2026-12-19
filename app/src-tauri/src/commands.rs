//! Tauri commands: mock + real hybrid device list + helpers.

use crate::capture::{self, CaptureSample, NpcapStatus};
use crate::db::{Alert, DeviceRollups, ExportRow, HistoryPoint, Store, UsageTotals};
use crate::devices::{Band, Device, mock_devices};
use crate::net::hostnames::{HostnameEntry, HostnameSource};
use crate::net::{self, GatewayInfo, InterfaceInfo};
use crate::rates::{DeviceRate, InterfaceCounters, RateSampler, persist_rates};
use crate::starlink::{self, BlockCard, RouterProbe};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Process-wide 1 s rate sampler shared by the tick-exposing commands.
fn sampler() -> &'static Mutex<RateSampler> {
    static SAMPLER: OnceLock<Mutex<RateSampler>> = OnceLock::new();
    SAMPLER.get_or_init(|| Mutex::new(RateSampler::new()))
}

/// Cached router counters: positive polls refresh every 2 s (LAN RPCs are
/// milliseconds), negative polls back off for 30 s so blackholed routers
/// can't stall UI ticks.
fn remote_counters_cached() -> HashMap<String, InterfaceCounters> {
    static CACHE: OnceLock<Mutex<(Instant, HashMap<String, InterfaceCounters>)>> = OnceLock::new();
    let cache = CACHE
        .get_or_init(|| Mutex::new((Instant::now() - Duration::from_secs(3600), HashMap::new())));
    let Ok(mut guard) = cache.lock() else {
        return HashMap::new();
    };
    let age = guard.0.elapsed();
    let ttl = if guard.1.is_empty() {
        Duration::from_secs(30)
    } else {
        Duration::from_secs(2)
    };
    if age < ttl {
        return guard.1.clone();
    }
    let poll = starlink::poll_remote_counters();
    guard.0 = Instant::now();
    guard.1 = poll.counters.clone();
    poll.counters
}

/// MACs from the most recent `list_devices` scan: the live-tick set the
/// background ticker samples between full scans.
fn scan_macs() -> &'static Mutex<Vec<String>> {
    static MACS: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
    MACS.get_or_init(|| Mutex::new(Vec::new()))
}

/// Remember the latest scan's MACs for the background ticker.
pub fn remember_scan_macs(macs: Vec<String>) {
    if let Ok(mut guard) = scan_macs().lock() {
        *guard = macs;
    }
}

/// MACs the background ticker currently samples (empty before first scan).
pub fn tick_mac_set() -> Vec<String> {
    scan_macs().lock().map(|g| g.clone()).unwrap_or_default()
}

/// Process-wide presence episodes: joins/leaves fire once per transition.
/// Full scans feed this (see [`track_presence`]); steady scans stay silent.
fn presence_tracker() -> &'static Mutex<crate::net::arp::PresenceTracker> {
    static TRACKER: OnceLock<Mutex<crate::net::arp::PresenceTracker>> = OnceLock::new();
    TRACKER.get_or_init(|| Mutex::new(crate::net::arp::PresenceTracker::new()))
}

/// Presence payloads stashed by scans, drained by the ticker. `list_devices`
/// owns no `AppHandle`, so scans stash here and `emit_live_tick` emits them
/// (at most one tick late) alongside `rates-tick`.
fn pending_devices_changed(
) -> &'static Mutex<Vec<crate::rates::DevicesChangedPayload>> {
    static PENDING: OnceLock<Mutex<Vec<crate::rates::DevicesChangedPayload>>> =
        OnceLock::new();
    PENDING.get_or_init(|| Mutex::new(Vec::new()))
}

/// Feed one full scan's real-device `(mac, ip)` rows; returns the transition
/// diff and stashes a `devices-changed` payload when it is non-empty.
pub fn track_presence(
    rows: &[(String, String)],
    now_unix: i64,
) -> crate::net::arp::PresenceDiff {
    let diff = presence_tracker()
        .lock()
        .map(|mut tracker| tracker.update(rows, now_unix))
        .unwrap_or_default();
    if !diff.is_empty() {
        if let Ok(mut pending) = pending_devices_changed().lock() {
            pending.push(crate::rates::devices_changed_payload(
                &diff.joined,
                &diff.left,
                now_unix,
            ));
        }
    }
    diff
}

/// Drain stashed presence payloads (called by the background ticker).
pub fn take_pending_devices_changed() -> Vec<crate::rates::DevicesChangedPayload> {
    pending_devices_changed()
        .lock()
        .map(|mut pending| std::mem::take(&mut *pending))
        .unwrap_or_default()
}

/// One background live tick: sample the last scan's MACs, persist measured
/// rows best-effort, emit `rates-tick`, and drain stashed `devices-changed`
/// payloads from full scans. No-op before the first scan.
pub fn emit_live_tick(app: &tauri::AppHandle) {
    for pending in take_pending_devices_changed() {
        let _ = crate::rates::emit_devices_changed(app, &pending);
    }
    let macs = tick_mac_set();
    if macs.is_empty() {
        return;
    }
    let store = Store::open(&db_path()).ok();
    let now = chrono::Utc::now().timestamp();
    let rates = tick_rates(store.as_ref(), &macs, now);
    let payload = crate::rates::rates_tick_payload(&rates, now);
    let _ = crate::rates::emit_rates_tick(app, &payload);
}

/// Run one sampler tick for `macs` and persist measured samples best-effort.
/// Returns the live rates (possibly cached when called faster than 1 Hz).
fn tick_rates(store: Option<&Store>, macs: &[String], now_unix: i64) -> Vec<DeviceRate> {
    // Poll before locking: router RPCs must never hold the sampler lock.
    let remote = remote_counters_cached();
    let Ok(mut guard) = sampler().lock() else {
        return Vec::new();
    };
    let rates = guard.tick_remote(Instant::now(), now_unix, macs, &remote);
    if let Some(db) = store {
        let _ = persist_rates(db, &rates);
    }
    rates
}

/// Cached DHCP-lease + UPnP hostname legs (60 s TTL). Lease tables and
/// friendly names change slowly, while SSDP silence alone costs ~2 s per
/// uncached call — too slow to pay on every device tick.
fn aux_hostnames_cached(gateway: &std::net::IpAddr) -> HashMap<String, HostnameEntry> {
    static CACHE: OnceLock<Mutex<(Instant, HashMap<String, HostnameEntry>)>> = OnceLock::new();
    let cache = CACHE
        .get_or_init(|| Mutex::new((Instant::now() - Duration::from_secs(3600), HashMap::new())));
    let Ok(mut guard) = cache.lock() else {
        return HashMap::new();
    };
    if guard.0.elapsed() < Duration::from_secs(60) {
        return guard.1.clone();
    }
    let mut merged = crate::net::hostnames::discover_upnp(gateway);
    // DHCP client-hostnames outrank UPnP friendly names (model labels).
    for (ip, entry) in crate::net::hostnames::discover_dhcp_leases(gateway) {
        merged.insert(ip, entry);
    }
    guard.0 = Instant::now();
    guard.1 = merged.clone();
    merged
}

/// Band for a local interface kind: Wi-Fi follows the live association,
/// wired kinds are Ethernet. Remote devices never reach this helper — they
/// keep [`Band::Unknown`] with the reason in [`crate::net::wifi`].
fn band_for_kind(kind: net::InterfaceKind, wifi_band: Band) -> Band {
    match kind {
        net::InterfaceKind::Wifi => wifi_band,
        net::InterfaceKind::Ethernet | net::InterfaceKind::Starlink => Band::Ethernet,
        net::InterfaceKind::Other => Band::Unknown,
    }
}

/// Best-effort local hostname without new dependencies.
fn local_hostname() -> Option<String> {
    for var in ["COMPUTERNAME", "HOSTNAME"] {
        if let Ok(h) = std::env::var(var) {
            let h = h.trim().to_string();
            if !h.is_empty() {
                return Some(h);
            }
        }
    }
    std::process::Command::new("hostname")
        .output()
        .ok()
        .and_then(|o| {
            let h = String::from_utf8_lossy(&o.stdout).trim().to_string();
            (!h.is_empty()).then_some(h)
        })
}

/// DB file next to the executable's data dir (falls back to temp dir).
fn db_path() -> PathBuf {
    dirs_fallback()
}

fn dirs_fallback() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("whousedmydata.db")))
        .unwrap_or_else(|| std::env::temp_dir().join("whousedmydata.db"))
}

/// Scan the LAN (fast path: current ARP table + reverse lookups) and merge
/// with mock devices. Real entries win on MAC collisions.
#[tauri::command]
pub fn list_devices(include_mock: bool) -> Vec<Device> {
    let mut devices: Vec<Device> = Vec::new();

    let arp = crate::net::arp::arp_table();
    let ips: Vec<String> = arp.iter().map(|e| e.ip.clone()).collect();
    // Fresh mDNS multicast (~600 ms) + NetBIOS NBSTAT (~400 ms) in parallel
    // over the cached DHCP/UPnP legs; merged mDNS > DHCP > NetBIOS > UPnP.
    let gw_hint: std::net::IpAddr = net::default_gateway()
        .and_then(|g| g.ip.parse().ok())
        .unwrap_or_else(|| "192.168.1.1".parse().unwrap());
    let (mdns, aux, netbios) = std::thread::scope(|s| {
        let mdns_h = s.spawn(|| crate::net::hostnames::discover_mdns(&ips));
        let aux_h = s.spawn(|| aux_hostnames_cached(&gw_hint));
        let nb_h = s.spawn(|| crate::net::hostnames::discover_netbios(&ips));
        (
            mdns_h.join().unwrap_or_default(),
            aux_h.join().unwrap_or_default(),
            nb_h.join().unwrap_or_default(),
        )
    });
    let names: HashMap<String, HostnameEntry> = ips
        .iter()
        .map(|ip| {
            let entry = mdns
                .get(ip)
                .filter(|e| e.hostname.is_some())
                .or_else(|| {
                    aux.get(ip).filter(|e| {
                        e.source == HostnameSource::Dhcp && e.hostname.is_some()
                    })
                })
                .or_else(|| netbios.get(ip).filter(|e| e.hostname.is_some()))
                .or_else(|| aux.get(ip).filter(|e| e.hostname.is_some()))
                .cloned()
                .unwrap_or(HostnameEntry {
                    ip: ip.clone(),
                    hostname: None,
                    source: HostnameSource::Unknown,
                });
            (ip.clone(), entry)
        })
        .collect();

    let ifaces = net::list_interfaces();
    let wifi = net::wifi::local_wifi_detail();
    let local_kind: HashMap<String, net::InterfaceKind> = ifaces
        .iter()
        .filter_map(|i| i.mac.as_ref().map(|m| (m.to_lowercase(), i.kind)))
        .collect();

    // Persist sightings best-effort. Join alerts fire for first-seen MACs
    // only once a baseline exists (so the very first scan stays quiet).
    let now = chrono::Utc::now().timestamp();
    let store = Store::open(&db_path()).ok();
    let baseline = store
        .as_ref()
        .and_then(|db| db.device_count().ok())
        .unwrap_or(0)
        > 0;
    // IPv6 NDP leg: neighbors whose MAC the ARP table missed (v6-only or
    // stale-v4 rows) join the same MAC-keyed table; v6 IPs are display-only.
    // NDP MACs share ARP's normalization, compared case-insensitively.
    let ndp_extra: Vec<(String, String)> = {
        let arp_macs: std::collections::HashSet<String> = arp
            .iter()
            .filter_map(|e| e.mac.clone())
            .map(|m| m.to_lowercase())
            .collect();
        crate::net::ndp::ndp_table()
            .into_iter()
            .filter_map(|n| n.mac.map(|m| (m, n.ip)))
            .filter(|(m, _)| !arp_macs.contains(&m.to_lowercase()))
            .collect()
    };
    let all_macs: Vec<String> = arp
        .iter()
        .filter_map(|e| e.mac.clone())
        .chain(ndp_extra.iter().map(|(m, _)| m.clone()))
        .chain(ifaces.iter().filter_map(|i| i.mac.clone()))
        .collect();
    let nicknames: HashMap<String, String> = store
        .as_ref()
        .and_then(|db| db.nicknames_for(&all_macs).ok())
        .unwrap_or_default();
    for entry in &arp {
        let Some(mac) = entry.mac.clone() else {
            continue;
        };
        let host = names.get(&entry.ip);
        let hostname = host.and_then(|h| h.hostname.as_deref());
        let source = host.map(|h| h.source).unwrap_or(HostnameSource::Unknown);
        if let Some(db) = &store {
            let first_seen = db.has_device(&mac).map(|known| !known).unwrap_or(false);
            let _ = db.upsert_device(&mac, hostname.unwrap_or(""), &entry.ip, now);
            if first_seen && baseline {
                let label = hostname.unwrap_or("Unknown device");
                let _ = db.record_alert(
                    now,
                    "device-join",
                    &mac,
                    &format!("New device {label} ({mac}) joined the LAN"),
                );
            }
        }
        let mut dev = Device::from_arp_with_naming(
            &entry.ip,
            &mac,
            nicknames.get(&mac).map(String::as_str),
            hostname,
            source,
        );
        // A local MAC seen in ARP (bridges, VMs) gets the local band;
        // anything else is remote and keeps Band::Unknown by design.
        if let Some(kind) = local_kind.get(&mac.to_lowercase()) {
            dev.band = band_for_kind(*kind, wifi.band);
        }
        devices.push(dev);
    }

    // NDP-only rows: same sighting persistence, join alerts, naming, and
    // local-band treatment as ARP rows. Hostname legs only ran for ARP IPs,
    // so these resolve through nickname/OUI/Unknown until a later scan.
    for (mac, ip) in &ndp_extra {
        if let Some(db) = &store {
            let first_seen = db.has_device(mac).map(|known| !known).unwrap_or(false);
            let _ = db.upsert_device(mac, "", ip, now);
            if first_seen && baseline {
                let _ = db.record_alert(
                    now,
                    "device-join",
                    mac,
                    &format!("New device Unknown device ({mac}) joined the LAN"),
                );
            }
        }
        let mut dev = Device::from_arp_with_naming(
            ip,
            mac,
            nicknames.get(mac).map(String::as_str),
            None,
            HostnameSource::Unknown,
        );
        if let Some(kind) = local_kind.get(&mac.to_lowercase()) {
            dev.band = band_for_kind(*kind, wifi.band);
        }
        devices.push(dev);
    }

    // The local host never appears in its own ARP table, so synthesize one
    // entry per local interface ahead of the sampler tick: the local device
    // then gets measured rates plus a resolved band (Ethernet, or the live
    // Wi-Fi association).
    {
        let have: std::collections::HashSet<String> =
            devices.iter().map(|d| d.mac.to_lowercase()).collect();
        let hostname = local_hostname();
        let source = if hostname.is_some() {
            HostnameSource::Manual
        } else {
            HostnameSource::Unknown
        };
        let name = hostname.as_deref().unwrap_or("This device");
        for iface in &ifaces {
            if iface.is_loopback || !iface.is_up {
                continue;
            }
            let (Some(mac), Some(ip)) = (iface.mac.clone(), iface.ipv4.first().cloned()) else {
                continue;
            };
            if have.contains(&mac.to_lowercase()) {
                continue;
            }
            if let Some(db) = &store {
                let first_seen = db.has_device(&mac).map(|known| !known).unwrap_or(false);
                let _ = db.upsert_device(&mac, hostname.as_deref().unwrap_or(""), &ip, now);
                if first_seen && baseline {
                    let _ = db.record_alert(
                        now,
                        "device-join",
                        &mac,
                        &format!("New device {name} ({mac}) joined the LAN"),
                    );
                }
            }
            let mut dev = Device::from_arp_with_naming(
                &ip,
                &mac,
                nicknames.get(&mac).map(String::as_str),
                Some(name),
                source,
            );
            dev.band = band_for_kind(iface.kind, wifi.band);
            devices.push(dev);
        }
    }

    // Tick the 1 s sampler for real devices (before mocks are merged so mock
    // traffic placeholders keep their static values), then fill live rates
    // plus lifetime totals from the store.
    let macs: Vec<String> = devices.iter().map(|d| d.mac.clone()).collect();
    remember_scan_macs(macs.clone());
    // Presence episodes over real devices only (mocks merge below): the
    // transition stashes here and the ticker emits `devices-changed`.
    let rows: Vec<(String, String)> = devices
        .iter()
        .map(|d| (d.mac.clone(), d.ip.clone()))
        .collect();
    track_presence(&rows, now);
    let rates = tick_rates(store.as_ref(), &macs, now);
    let by_mac: std::collections::HashMap<&str, &DeviceRate> =
        rates.iter().map(|r| (r.mac.as_str(), r)).collect();
    for device in &mut devices {
        if let Some(rate) = by_mac.get(device.mac.as_str()) {
            device.down_bps = rate.down_bps;
            device.up_bps = rate.up_bps;
            device.rate_estimated = rate.estimated;
        }
        if let Some(db) = &store {
            if let Ok(totals) = db.totals_since(&device.mac, 0) {
                device.total_down_bytes = totals.down_bytes;
                device.total_up_bytes = totals.up_bytes;
            }
        }
    }

    if include_mock {
        let real_macs: std::collections::HashSet<String> =
            devices.iter().map(|d| d.mac.clone()).collect();
        devices.extend(
            mock_devices()
                .into_iter()
                .filter(|m| !real_macs.contains(m.mac.as_str())),
        );
    }
    devices
}

/// Full (slow) rescan: ping-sweep to warm the ARP cache, then list.
/// Runs on a blocking thread so the UI stays responsive.
#[tauri::command]
pub async fn rescan_devices(include_mock: bool) -> Vec<Device> {
    tauri::async_runtime::spawn_blocking(|| {
        crate::net::arp::warm_arp_cache();
    })
    .await
    .ok();
    list_devices(include_mock)
}

#[tauri::command]
pub fn list_interfaces() -> Vec<InterfaceInfo> {
    net::list_interfaces()
}

#[tauri::command]
pub fn get_gateway() -> Option<GatewayInfo> {
    net::default_gateway()
}

#[tauri::command]
pub fn device_rollups(mac: String) -> Option<DeviceRollups> {
    let db = Store::open(&db_path()).ok()?;
    let now = chrono::Utc::now().timestamp();
    // Tick first so a fresh measured sample lands before reading rollups.
    tick_rates(Some(&db), std::slice::from_ref(&mac), now);
    db.rollups(&mac, now).ok()
}

#[tauri::command]
pub fn block_card(device_name: String, mac: String, ip: String) -> BlockCard {
    starlink::block_card(&device_name, &mac, &ip)
}

#[tauri::command]
pub fn router_probe_note() -> String {
    starlink::router_probe_note()
}

/// Full structured router probe (dish gRPC, router gRPC, HTTP root, UPnP).
/// Runs on a blocking thread: SSDP silence alone takes ~2.5 s.
#[tauri::command]
pub async fn router_probe() -> RouterProbe {
    tauri::async_runtime::spawn_blocking(starlink::probe_router)
        .await
        .unwrap_or(RouterProbe {
            dish_link: None,
            dish_error: Some("probe task failed".to_string()),
            router_host: None,
            clients_seen: 0,
            counters_found: 0,
            router_error: "probe task failed".to_string(),
            http_root: starlink::HttpRootInfo {
                url: String::new(),
                status: 0,
                title: String::new(),
                body_len: 0,
                has_api_refs: false,
            },
            upnp: crate::net::upnp::UpnpProbe {
                devices_found: 0,
                igd_found: false,
                wan_counters: None,
                note: "probe task failed".to_string(),
            },
            summary: "router probe task failed".to_string(),
        })
}

/// Npcap availability + elevation report (fast, no capture).
#[tauri::command]
pub fn capture_status() -> NpcapStatus {
    capture::npcap_status()
}

/// One blocking capture sample (clamped to 5 s). Observed bytes are lower
/// bounds for remote devices; they never flip `estimated` to false.
#[tauri::command]
pub async fn capture_sample(secs: u64) -> Result<CaptureSample, String> {
    tauri::async_runtime::spawn_blocking(move || {
        capture::capture_sample(None, Duration::from_secs(secs))
    })
    .await
    .map_err(|e| e.to_string())?
}

// ---------------------------------------------------------------------------
// Store-backed commands: naming, totals, history, block info, export,
// settings, alerts (asks 3, 5–7 backend halves).
// ---------------------------------------------------------------------------

/// Find a device by MAC (case-insensitive) in a scanned list.
pub fn find_device_by_mac(devices: &[Device], mac: &str) -> Option<usize> {
    devices
        .iter()
        .position(|d| d.mac.eq_ignore_ascii_case(mac.trim()))
}

/// One device by MAC: fresh scan first, last-known store row as an offline
/// fallback (so nicknames and block info work for offline devices too).
fn device_for_mac(mac: &str) -> Option<Device> {
    let devices = list_devices(false);
    if let Some(i) = find_device_by_mac(&devices, mac) {
        return Some(devices[i].clone());
    }
    offline_device_for_mac(mac)
}

/// Last-known store row for `mac` as an offline [`Device`].
fn offline_device_for_mac(mac: &str) -> Option<Device> {
    let db = Store::open(&db_path()).ok()?;
    let row = db.device_row(mac).ok()??;
    let nick = db.nickname_for(mac).ok().flatten();
    let mut dev = Device::from_arp_with_naming(
        &row.ip,
        &row.mac,
        nick.as_deref(),
        (!row.name.is_empty()).then_some(row.name.as_str()),
        // Stored names lose their original provenance; Unknown is honest.
        HostnameSource::Unknown,
    );
    dev.online = false;
    dev.last_seen = chrono::DateTime::from_timestamp(row.last_seen_unix, 0)
        .map(|t| t.to_rfc3339())
        .unwrap_or_else(Device::now_rfc3339);
    if let Ok(totals) = db.totals_since(&row.mac, 0) {
        dev.total_down_bytes = totals.down_bytes;
        dev.total_up_bytes = totals.up_bytes;
    }
    Some(dev)
}

/// One device by MAC address (case-insensitive). Returns None for a MAC
/// never seen on this LAN.
#[tauri::command]
pub fn get_device(mac: String) -> Option<Device> {
    let devices = list_devices(false);
    find_device_by_mac(&devices, &mac).map(|i| devices[i].clone())
}

/// Set (or, with a blank nickname, clear) the user nickname for `mac`.
/// Persists in SQLite, keyed by MAC, so it survives restart; returns the
/// updated device (offline fallback included).
#[tauri::command]
pub fn set_nickname(mac: String, nickname: String) -> Result<Device, String> {
    if mac.trim().is_empty() {
        return Err("mac is required".to_string());
    }
    {
        let db = Store::open(&db_path()).map_err(|e| e.to_string())?;
        let now = chrono::Utc::now().timestamp();
        db.set_nickname(&mac, &nickname, now)
            .map_err(|e| e.to_string())?;
        // Identity row so offline nicknames resolve through the fallback.
        if !db.has_device(&mac).unwrap_or(true) {
            let _ = db.upsert_device(mac.trim(), "", "", now);
        }
    }
    // Fresh scan so the returned row carries live rates; falls back to the
    // offline store row (which now exists) when the device is away.
    device_for_mac(&mac).ok_or_else(|| "device not found".to_string())
}

/// Totals over a trailing window plus the previous window (for deltas).
/// `mac=None` aggregates the whole network.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TotalsResponse {
    pub mac: Option<String>,
    pub window_days: u32,
    pub down_bytes: u64,
    pub up_bytes: u64,
    pub prev_down_bytes: u64,
    pub prev_up_bytes: u64,
    pub sample_count: u64,
}

/// Split "since previous-window start" sums into current + previous windows.
/// Pure so the delta math is unit-testable.
pub fn totals_response(
    mac: Option<String>,
    days: u32,
    cur: &UsageTotals,
    since_prev_start: &UsageTotals,
) -> TotalsResponse {
    TotalsResponse {
        mac,
        window_days: days,
        down_bytes: cur.down_bytes,
        up_bytes: cur.up_bytes,
        prev_down_bytes: since_prev_start.down_bytes.saturating_sub(cur.down_bytes),
        prev_up_bytes: since_prev_start.up_bytes.saturating_sub(cur.up_bytes),
        sample_count: cur.sample_count,
    }
}

fn zero_totals(mac: &str) -> UsageTotals {
    UsageTotals {
        mac: mac.to_string(),
        down_bytes: 0,
        up_bytes: 0,
        sample_count: 0,
    }
}

/// Per-device (`mac=Some`) or network (`mac=None`) totals over the trailing
/// `days` (0 means the 7-day default, max 365), with previous-window sums
/// for period deltas.
#[tauri::command]
pub fn get_totals(mac: Option<String>, days: u32) -> TotalsResponse {
    let days = if days == 0 { 7 } else { days.min(365) };
    const DAY: i64 = 86_400;
    let now = chrono::Utc::now().timestamp();
    let start = now - days as i64 * DAY;
    let prev_start = start - days as i64 * DAY;
    let (cur, full) = match Store::open(&db_path()) {
        Ok(db) => match mac.as_deref() {
            Some(m) => (
                db.totals_since(m, start).unwrap_or_else(|_| zero_totals(m)),
                db.totals_since(m, prev_start).unwrap_or_else(|_| zero_totals(m)),
            ),
            None => (
                db.network_totals_since(start).unwrap_or_else(|_| zero_totals("network")),
                db.network_totals_since(prev_start)
                    .unwrap_or_else(|_| zero_totals("network")),
            ),
        },
        Err(_) => (
            zero_totals(mac.as_deref().unwrap_or("network")),
            zero_totals(mac.as_deref().unwrap_or("network")),
        ),
    };
    totals_response(mac, days, &cur, &full)
}

/// Clamp `get_history` params: bucket floor 60 s, at most ~2000 points
/// (bucket grows to fit). None when the window is empty.
pub fn clamp_history_params(
    bucket_secs: u64,
    since_unix: i64,
    until_unix: i64,
) -> Option<(i64, i64, i64)> {
    if until_unix <= since_unix {
        return None;
    }
    let mut bucket = (bucket_secs as i64).max(60);
    let span = until_unix.saturating_sub(since_unix);
    while span / bucket > 2000 {
        bucket = bucket.saturating_mul(2);
    }
    Some((bucket, since_unix, until_unix))
}

/// Bucketed history series over `[since_unix, until_unix)`. `mac=None`
/// sums the whole network. Empty windows yield no points (the UI renders
/// the empty state); only measured samples are ever stored, so estimated
/// devices contribute nothing.
#[tauri::command]
pub fn get_history(
    mac: Option<String>,
    bucket_secs: u64,
    since_unix: i64,
    until_unix: i64,
) -> Vec<HistoryPoint> {
    let Some((bucket, since, until)) = clamp_history_params(bucket_secs, since_unix, until_unix)
    else {
        return Vec::new();
    };
    Store::open(&db_path())
        .ok()
        .and_then(|db| {
            db.history_series(mac.as_deref(), bucket, since, until)
                .ok()
        })
        .unwrap_or_default()
}

/// Identity card + Starlink-app blocking guidance for one device, enriched
/// with OUI vendor and SQLite usage. Enforcement stays in the Starlink app
/// (there is no local block API); None for a MAC never seen.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlockInfo {
    pub device_name: String,
    pub vendor: Option<String>,
    pub mac: String,
    pub ip: String,
    pub total_down_bytes: u64,
    pub total_up_bytes: u64,
    pub weekly_down_bytes: u64,
    pub weekly_up_bytes: u64,
    pub copy_text: String,
    pub steps: Vec<String>,
}

#[tauri::command]
pub fn get_block_info(mac: String) -> Option<BlockInfo> {
    let dev = device_for_mac(&mac)?;
    let now = chrono::Utc::now().timestamp();
    let (total_down, total_up, weekly_down, weekly_up) = Store::open(&db_path())
        .ok()
        .map(|db| {
            let t = db.totals_since(&dev.mac, 0).unwrap_or_else(|_| zero_totals(&dev.mac));
            let r = db.rollups(&dev.mac, now).ok();
            (
                t.down_bytes,
                t.up_bytes,
                r.as_ref().map(|r| r.weekly.down_bytes).unwrap_or(0),
                r.as_ref().map(|r| r.weekly.up_bytes).unwrap_or(0),
            )
        })
        .unwrap_or((dev.total_down_bytes, dev.total_up_bytes, 0, 0));
    Some(block_info_for_device(
        &dev,
        (total_down, total_up, weekly_down, weekly_up),
    ))
}

/// Pure BlockInfo assembly (identity card + Starlink-app steps) for tests;
/// [`get_block_info`] supplies the live device and SQLite totals.
pub fn block_info_for_device(dev: &Device, totals: (u64, u64, u64, u64)) -> BlockInfo {
    let card = starlink::block_card(&dev.name, &dev.mac, &dev.ip);
    BlockInfo {
        device_name: dev.name.clone(),
        vendor: dev.vendor.clone(),
        mac: dev.mac.clone(),
        ip: dev.ip.clone(),
        total_down_bytes: totals.0,
        total_up_bytes: totals.1,
        weekly_down_bytes: totals.2,
        weekly_up_bytes: totals.3,
        copy_text: card.copy_text,
        steps: card.steps,
    }
}

/// Escape one CSV field (RFC 4180: quote when it holds `,` `"` or newline).
pub fn csv_escape(field: &str) -> String {
    if field.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_string()
    }
}

/// Build the usage-export CSV. Schema (v1): header
/// `mac,ip,name,down_bytes,up_bytes`, one row per MAC with measured samples
/// in the window, ordered by down+up bytes desc. Pure for tests.
pub fn build_export_csv(rows: &[ExportRow]) -> String {
    let mut out = String::from("mac,ip,name,down_bytes,up_bytes\n");
    for r in rows {
        out.push_str(&format!(
            "{},{},{},{},{}\n",
            csv_escape(&r.mac),
            csv_escape(&r.ip),
            csv_escape(&r.name),
            r.down_bytes,
            r.up_bytes
        ));
    }
    out
}

/// Export per-device measured usage over `[since_unix, until_unix)` as CSV
/// text (schema v1, see [`build_export_csv`]); the frontend saves it to a
/// file. Errors on an empty window or store failure.
#[tauri::command]
pub fn export_usage(since_unix: i64, until_unix: i64) -> Result<String, String> {
    if until_unix <= since_unix {
        return Err("empty window: until_unix must exceed since_unix".to_string());
    }
    let db = Store::open(&db_path()).map_err(|e| e.to_string())?;
    let rows = db.export_rows(since_unix, until_unix).map_err(|e| e.to_string())?;
    Ok(build_export_csv(&rows))
}

/// All settings as key -> value (empty when none are set or the store is
/// unavailable).
#[tauri::command]
pub fn get_settings() -> HashMap<String, String> {
    Store::open(&db_path())
        .ok()
        .and_then(|db| db.all_settings().ok())
        .unwrap_or_default()
}

/// Upsert a batch of settings; blank keys are ignored. Returns the full map
/// after the write so the UI can sync in one round trip.
#[tauri::command]
pub fn set_settings(settings: HashMap<String, String>) -> Result<HashMap<String, String>, String> {
    let db = Store::open(&db_path()).map_err(|e| e.to_string())?;
    for (key, value) in &settings {
        if key.trim().is_empty() {
            continue;
        }
        db.set_setting(key, value).map_err(|e| e.to_string())?;
    }
    db.all_settings().map_err(|e| e.to_string())
}

/// Newest-first alerts (`device-join` today; 0 means the 50-row default).
#[tauri::command]
pub fn list_alerts(limit: u64) -> Vec<Alert> {
    Store::open(&db_path())
        .ok()
        .and_then(|db| db.list_alerts(limit.min(i64::MAX as u64) as i64).ok())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{ExportRow, UsageTotals};

    #[test]
    fn block_info_carries_identity_and_usage() {
        let mut dev = Device::from_arp(
            "192.168.1.20",
            "aa:bb:cc:00:11:22",
            None,
            HostnameSource::Unknown,
        );
        dev.name = "Kid iPad".to_string();
        dev.vendor = Some("Apple".to_string());
        let info = block_info_for_device(&dev, (4_500_000_000, 500_000_000, 1_000_000_000, 100_000_000));
        assert_eq!(info.device_name, "Kid iPad");
        assert_eq!(info.vendor.as_deref(), Some("Apple"));
        assert_eq!(info.mac, "aa:bb:cc:00:11:22");
        assert_eq!(info.ip, "192.168.1.20");
        assert_eq!(info.total_down_bytes, 4_500_000_000);
        assert_eq!(info.total_up_bytes, 500_000_000);
        assert_eq!(info.weekly_down_bytes, 1_000_000_000);
        assert_eq!(info.weekly_up_bytes, 100_000_000);
        assert!(info.copy_text.contains("aa:bb:cc:00:11:22"));
        assert!(!info.steps.is_empty());
    }

    #[test]
    fn presence_transitions_stash_for_ticker_and_steady_stays_silent() {
        // Drain leftovers so full-suite runs stay hermetic.
        take_pending_devices_changed();
        let rows = vec![("de:ad:be:ef:00:01".to_string(), "192.168.1.99".to_string())];
        let first = track_presence(&rows, 1000);
        assert!(!first.is_empty());
        let drained = take_pending_devices_changed();
        assert_eq!(drained.len(), 1);
        assert_eq!(drained[0].joined, vec!["de:ad:be:ef:00:01".to_string()]);
        assert!(drained[0].left.is_empty());
        // Steady re-scan: silent, nothing stashed.
        let steady = track_presence(&rows, 1060);
        assert!(steady.is_empty());
        assert!(take_pending_devices_changed().is_empty());
    }

    #[test]
    fn tick_mac_set_remembers_latest_scan() {
        remember_scan_macs(vec!["aa:bb".to_string(), "cc:dd".to_string()]);
        assert_eq!(tick_mac_set(), vec!["aa:bb".to_string(), "cc:dd".to_string()]);
        remember_scan_macs(Vec::new());
        assert!(tick_mac_set().is_empty());
    }

    #[test]
    fn find_by_mac_ignores_case_and_space() {
        let devices = vec![
            Device::from_arp("192.168.1.2", "aa:bb:cc:00:11:22", None, HostnameSource::Unknown),
            Device::from_arp("192.168.1.3", "11:22:33:44:55:66", None, HostnameSource::Unknown),
        ];
        assert_eq!(find_device_by_mac(&devices, "AA:BB:CC:00:11:22"), Some(0));
        assert_eq!(
            find_device_by_mac(&devices, "  11:22:33:44:55:66 "),
            Some(1)
        );
        assert_eq!(find_device_by_mac(&devices, "00:00:00:00:00:00"), None);
    }

    #[test]
    fn totals_response_splits_windows() {
        let cur = UsageTotals {
            mac: "aa".into(),
            down_bytes: 100,
            up_bytes: 10,
            sample_count: 2,
        };
        let full = UsageTotals {
            mac: "aa".into(),
            down_bytes: 350,
            up_bytes: 35,
            sample_count: 5,
        };
        let r = totals_response(Some("aa".into()), 7, &cur, &full);
        assert_eq!(r.down_bytes, 100);
        assert_eq!(r.prev_down_bytes, 250);
        assert_eq!(r.prev_up_bytes, 25);
        assert_eq!(r.sample_count, 2);
        assert_eq!(r.window_days, 7);
        // Never underflows when windows are equal.
        let r = totals_response(None, 7, &cur, &cur);
        assert_eq!(r.prev_down_bytes, 0);
    }

    #[test]
    fn history_params_clamp_and_reject_empty() {
        assert_eq!(clamp_history_params(60, 100, 100), None);
        assert_eq!(clamp_history_params(60, 200, 100), None);
        assert_eq!(clamp_history_params(0, 0, 3600), Some((60, 0, 3600)));
        assert_eq!(clamp_history_params(30, 0, 3600), Some((60, 0, 3600)));
        // 30 days at 60 s buckets would be 43k points: bucket grows.
        let (bucket, _, _) = clamp_history_params(60, 0, 30 * 86_400).unwrap();
        assert!(30 * 86_400 / bucket <= 2000, "bucket={bucket}");
        assert_eq!(bucket % 60, 0);
    }

    #[test]
    fn export_csv_schema_and_escaping() {
        let rows = vec![
            ExportRow {
                mac: "aa:bb".into(),
                ip: "192.168.1.2".into(),
                name: "Laptop, \"dev\"".into(),
                down_bytes: 100,
                up_bytes: 10,
            },
            ExportRow {
                mac: "cc:dd".into(),
                ip: "".into(),
                name: "".into(),
                down_bytes: 0,
                up_bytes: 0,
            },
        ];
        let csv = build_export_csv(&rows);
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(lines[0], "mac,ip,name,down_bytes,up_bytes");
        assert_eq!(lines[1], "aa:bb,192.168.1.2,\"Laptop, \"\"dev\"\"\",100,10");
        assert_eq!(lines[2], "cc:dd,,,0,0");
        assert_eq!(build_export_csv(&[]), "mac,ip,name,down_bytes,up_bytes\n");
    }
}
