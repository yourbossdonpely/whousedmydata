//! Tauri commands: mock + real hybrid device list + helpers.

use crate::db::{DeviceRollups, Store};
use crate::devices::{mock_devices, Device};
use crate::net::{self, GatewayInfo, InterfaceInfo};
use crate::rates::{DeviceRate, RateSampler, persist_rates};
use crate::starlink::{self, BlockCard};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

/// Process-wide 1 s rate sampler shared by the tick-exposing commands.
fn sampler() -> &'static Mutex<RateSampler> {
    static SAMPLER: OnceLock<Mutex<RateSampler>> = OnceLock::new();
    SAMPLER.get_or_init(|| Mutex::new(RateSampler::new()))
}

/// Run one sampler tick for `macs` and persist measured samples best-effort.
/// Returns the live rates (possibly cached when called faster than 1 Hz).
fn tick_rates(store: Option<&Store>, macs: &[String], now_unix: i64) -> Vec<DeviceRate> {
    let Ok(mut guard) = sampler().lock() else {
        return Vec::new();
    };
    let rates = guard.tick(Instant::now(), now_unix, macs);
    if let Some(db) = store {
        let _ = persist_rates(db, &rates);
    }
    rates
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
    let names = crate::net::hostnames::discover_mdns(&ips);

    // Persist sightings best-effort.
    let now = chrono::Utc::now().timestamp();
    let store = Store::open(&db_path()).ok();
    for entry in &arp {
        let Some(mac) = entry.mac.clone() else {
            continue;
        };
        let host = names.get(&entry.ip);
        let hostname = host.and_then(|h| h.hostname.as_deref());
        let source = host
            .map(|h| h.source)
            .unwrap_or(crate::net::hostnames::HostnameSource::Unknown);
        if let Some(db) = &store {
            let _ = db.upsert_device(&mac, hostname.unwrap_or(""), &entry.ip, now);
        }
        devices.push(Device::from_arp(&entry.ip, &mac, hostname, source));
    }

    // Tick the 1 s sampler for real devices (before mocks are merged so mock
    // traffic placeholders keep their static values), then fill live rates
    // plus lifetime totals from the store.
    let macs: Vec<String> = devices.iter().map(|d| d.mac.clone()).collect();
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
