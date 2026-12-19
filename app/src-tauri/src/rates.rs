//! Per-device live up/down bps sampling at a 1 s cadence.
//!
//! # Honesty model
//!
//! - The local host is MEASURED. Interface identity (the default route's
//!   interface and MAC) comes from `default-net`; byte counters come from the
//!   OS via `sysinfo` (`GetIfTable2` on Windows, `getifaddrs`-style APIs
//!   elsewhere). `default-net` 0.22 exposes link speeds but no byte counters,
//!   which is why a second source is needed.
//! - Remote LAN devices are MEASURED only when the router serves valid
//!   per-device byte counters ([`crate::starlink::poll_remote_counters`]).
//!   Otherwise they report 0 bps with `estimated = true`. Estimated values
//!   are never presented as measured and are never persisted.
//! - Degradation is honest too: when local counters cannot be read, or cannot
//!   be matched to the default interface, the local entry also degrades to
//!   `estimated = true` with 0 bps instead of guessing.

use crate::db::Store;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Minimum time between real counter reads; faster callers get cached rates.
pub const SAMPLE_INTERVAL: Duration = Duration::from_secs(1);

/// Cumulative byte counters for one interface (or a host aggregate).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct InterfaceCounters {
    pub rx_bytes: u64,
    pub tx_bytes: u64,
}

/// One reading of the local host's traffic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalSample {
    /// Default-route interface MAC via `default-net`, if resolvable.
    pub mac: Option<String>,
    /// Byte counters, if readable.
    pub counters: Option<InterfaceCounters>,
    /// True only when `counters` were matched to the default interface.
    /// A host-wide aggregate fallback reports `exact = false`.
    pub exact: bool,
}

impl LocalSample {
    /// A total failure: no identity, no counters.
    pub fn missing() -> Self {
        Self {
            mac: None,
            counters: None,
            exact: false,
        }
    }
}

/// Live rate for one device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceRate {
    pub mac: String,
    pub down_bps: u64,
    pub up_bps: u64,
    /// Delta bytes in this sample window (what gets persisted).
    pub down_bytes: u64,
    pub up_bytes: u64,
    /// True when this value is NOT a live measurement (remote device without
    /// router polling, unreadable counters, or unattributed aggregate).
    pub estimated: bool,
    pub ts_unix: i64,
}

impl DeviceRate {
    pub fn estimated_zero(mac: &str, ts_unix: i64) -> Self {
        Self {
            mac: mac.to_string(),
            down_bps: 0,
            up_bps: 0,
            down_bytes: 0,
            up_bytes: 0,
            estimated: true,
            ts_unix,
        }
    }
}

/// Bits/sec between two cumulative counter readings. A counter reset or wrap
/// (`next < prev`) and empty windows yield 0 so the sampler rebases silently
/// instead of spiking.
pub fn bps_between(prev_bytes: u64, next_bytes: u64, elapsed: Duration) -> u64 {
    if next_bytes < prev_bytes {
        return 0;
    }
    let delta = next_bytes - prev_bytes;
    let ms = elapsed.as_millis();
    if ms == 0 || delta == 0 {
        return 0;
    }
    ((delta as u128 * 8000) / ms).min(u64::MAX as u128) as u64
}

/// 1 s live-rate sampler with per-device last-seen tracking.
#[derive(Debug, Default)]
pub struct RateSampler {
    last_tick_at: Option<Instant>,
    last_exact_at: Option<Instant>,
    last_key: Option<String>,
    last_counters: Option<InterfaceCounters>,
    /// Per-device router-counter baselines: mac -> (counters, sampled_at).
    remote_last: HashMap<String, (InterfaceCounters, Instant)>,
    last_seen: HashMap<String, i64>,
    cached: Vec<DeviceRate>,
}

impl RateSampler {
    pub fn new() -> Self {
        Self::default()
    }

    /// Last-seen unix time for a device MAC, if it was ticked before.
    pub fn last_seen(&self, mac: &str) -> Option<i64> {
        self.last_seen.get(mac).copied()
    }

    /// Most recent full-sample rates.
    pub fn cached(&self) -> &[DeviceRate] {
        &self.cached
    }

    /// Production tick: reads real OS counters, gated to [`SAMPLE_INTERVAL`].
    /// Faster callers get the cached rates plus estimated zeros for new MACs.
    pub fn tick(&mut self, now: Instant, now_unix: i64, macs: &[String]) -> Vec<DeviceRate> {
        self.tick_with(now, now_unix, macs, read_local_sample())
    }

    /// Production tick with router-polled remote counters (empty when the
    /// router serves none; those devices stay estimated).
    pub fn tick_remote(
        &mut self,
        now: Instant,
        now_unix: i64,
        macs: &[String],
        remote: &HashMap<String, InterfaceCounters>,
    ) -> Vec<DeviceRate> {
        self.tick_with_remote(now, now_unix, macs, read_local_sample(), remote)
    }

    /// Tick with an injected local reading (tests / future counter sources).
    pub fn tick_with(
        &mut self,
        now: Instant,
        now_unix: i64,
        macs: &[String],
        local: LocalSample,
    ) -> Vec<DeviceRate> {
        self.tick_with_remote(now, now_unix, macs, local, &HashMap::new())
    }

    /// Tick with injected local + remote readings.
    pub fn tick_with_remote(
        &mut self,
        now: Instant,
        now_unix: i64,
        macs: &[String],
        local: LocalSample,
        remote: &HashMap<String, InterfaceCounters>,
    ) -> Vec<DeviceRate> {
        for mac in macs {
            self.last_seen.insert(mac.clone(), now_unix);
        }
        if let Some(last) = self.last_tick_at {
            let since = now.checked_duration_since(last).unwrap_or(Duration::ZERO);
            if since < SAMPLE_INTERVAL && !self.cached.is_empty() {
                return self.cached_for(macs, now_unix, local.mac.as_deref());
            }
        }
        // Rate windows span exact samples only, so estimated ticks in between
        // can neither inflate nor dilute the measured rate.
        let elapsed = self
            .last_exact_at
            .and_then(|exact| now.checked_duration_since(exact));
        let rates = self.compute(macs, now_unix, &local, elapsed, now, remote);
        self.last_tick_at = Some(now);
        if let (Some(mac), Some(counters)) = (local.mac.as_ref(), local.counters) {
            if local.exact {
                self.last_exact_at = Some(now);
                self.last_key = Some(mac.clone());
                self.last_counters = Some(counters);
            }
        }
        self.cached = rates.clone();
        rates
    }

    /// Cached rates for `macs`, with estimated zeros for unknown MACs.
    /// The cached local entry is always included so gated ticks keep the same
    /// shape as full samples.
    fn cached_for(
        &self,
        macs: &[String],
        now_unix: i64,
        local_mac: Option<&str>,
    ) -> Vec<DeviceRate> {
        let mut rates: Vec<DeviceRate> = macs
            .iter()
            .map(|mac| {
                self.cached
                    .iter()
                    .find(|r| &r.mac == mac)
                    .cloned()
                    .unwrap_or_else(|| DeviceRate::estimated_zero(mac, now_unix))
            })
            .collect();
        if let Some(local) = local_mac {
            if !rates.iter().any(|r| r.mac == local) {
                if let Some(entry) = self.cached.iter().find(|r| r.mac == local) {
                    rates.push(entry.clone());
                }
            }
        }
        rates
    }

    fn compute(
        &mut self,
        macs: &[String],
        now_unix: i64,
        local: &LocalSample,
        elapsed: Option<Duration>,
        now: Instant,
        remote: &HashMap<String, InterfaceCounters>,
    ) -> Vec<DeviceRate> {
        let mut rates = Vec::with_capacity(macs.len() + 1);
        let local_mac = local.mac.clone().unwrap_or_default();
        let have_local = !local_mac.is_empty();

        // Local host entry: measured when counters matched the default
        // interface with a prior baseline on the same key, else estimated.
        if have_local {
            let measured = local.exact
                && local.counters.is_some()
                && self.last_key.as_deref() == Some(local_mac.as_str())
                && self.last_counters.is_some()
                && elapsed.is_some();
            if measured {
                let prev = self.last_counters.unwrap_or_default();
                let next = local.counters.unwrap_or_default();
                let window = elapsed.unwrap_or(Duration::ZERO);
                rates.push(DeviceRate {
                    mac: local_mac.clone(),
                    down_bps: bps_between(prev.rx_bytes, next.rx_bytes, window),
                    up_bps: bps_between(prev.tx_bytes, next.tx_bytes, window),
                    down_bytes: next.rx_bytes.saturating_sub(prev.rx_bytes),
                    up_bytes: next.tx_bytes.saturating_sub(prev.tx_bytes),
                    estimated: false,
                    ts_unix: now_unix,
                });
            } else if local.exact && local.counters.is_some() {
                // First sample (or interface change): baseline only, measured zero.
                rates.push(DeviceRate {
                    mac: local_mac.clone(),
                    down_bps: 0,
                    up_bps: 0,
                    down_bytes: 0,
                    up_bytes: 0,
                    estimated: false,
                    ts_unix: now_unix,
                });
            } else {
                rates.push(DeviceRate::estimated_zero(&local_mac, now_unix));
            }
        }

        // Remote LAN devices: measured from router counters when served,
        // else honest estimated zeros.
        for mac in macs {
            if rates.iter().any(|r| &r.mac == mac) {
                continue;
            }
            let baseline = self.remote_last.get(mac).copied();
            match (remote.get(mac).copied(), baseline) {
                (Some(cur), Some((prev, at))) => {
                    let window = now.checked_duration_since(at).unwrap_or(Duration::ZERO);
                    rates.push(DeviceRate {
                        mac: mac.clone(),
                        down_bps: bps_between(prev.rx_bytes, cur.rx_bytes, window),
                        up_bps: bps_between(prev.tx_bytes, cur.tx_bytes, window),
                        down_bytes: cur.rx_bytes.saturating_sub(prev.rx_bytes),
                        up_bytes: cur.tx_bytes.saturating_sub(prev.tx_bytes),
                        estimated: false,
                        ts_unix: now_unix,
                    });
                    self.remote_last.insert(mac.clone(), (cur, now));
                }
                (Some(cur), None) => {
                    // First sighting: baseline only, measured zero.
                    rates.push(DeviceRate {
                        mac: mac.clone(),
                        down_bps: 0,
                        up_bps: 0,
                        down_bytes: 0,
                        up_bytes: 0,
                        estimated: false,
                        ts_unix: now_unix,
                    });
                    self.remote_last.insert(mac.clone(), (cur, now));
                }
                _ => {
                    // No counters this tick: estimated zero. The old baseline
                    // (if any) is kept so the next served tick spans the gap
                    // instead of spiking.
                    rates.push(DeviceRate::estimated_zero(mac, now_unix));
                }
            }
        }
        rates
    }
}

/// Tauri event names produced by the live-rate pipeline. The frontend
/// subscribes to both and keeps its poll loop as fallback.
pub const RATES_TICK_EVENT: &str = "rates-tick";
pub const DEVICES_CHANGED_EVENT: &str = "devices-changed";

/// One `rates-tick` payload: the sampler's per-device rows plus network
/// totals. Totals sum the rows (estimated rows are always 0 bps, so they
/// contribute nothing); `estimated_count` tells the UI how many rows show
/// `~` instead of a measurement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RatesTickPayload {
    pub rates: Vec<DeviceRate>,
    pub total_down_bps: u64,
    pub total_up_bps: u64,
    pub estimated_count: usize,
    pub ts_unix: i64,
}

/// Build the `rates-tick` payload for one sampler tick.
pub fn rates_tick_payload(rates: &[DeviceRate], ts_unix: i64) -> RatesTickPayload {
    RatesTickPayload {
        rates: rates.to_vec(),
        total_down_bps: rates.iter().map(|r| r.down_bps).sum(),
        total_up_bps: rates.iter().map(|r| r.up_bps).sum(),
        estimated_count: rates.iter().filter(|r| r.estimated).count(),
        ts_unix,
    }
}

/// One `devices-changed` payload: MAC-keyed join/leave transitions from a
/// discovery scan (see [`crate::net::arp::PresenceTracker`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DevicesChangedPayload {
    pub joined: Vec<String>,
    pub left: Vec<String>,
    pub ts_unix: i64,
}

/// Build the `devices-changed` payload. Callers skip the emit when both
/// lists are empty (no transition, no event).
pub fn devices_changed_payload(
    joined: &[String],
    left: &[String],
    ts_unix: i64,
) -> DevicesChangedPayload {
    DevicesChangedPayload {
        joined: joined.to_vec(),
        left: left.to_vec(),
        ts_unix,
    }
}

/// Emit `rates-tick` to all windows. The emission site lives here (rates
/// slice); the background ticker calling it is wired by the store slice.
pub fn emit_rates_tick(
    app: &tauri::AppHandle,
    payload: &RatesTickPayload,
) -> Result<(), String> {
    use tauri::Emitter;
    app.emit(RATES_TICK_EVENT, payload).map_err(|e| e.to_string())
}

/// Emit `devices-changed` to all windows.
pub fn emit_devices_changed(
    app: &tauri::AppHandle,
    payload: &DevicesChangedPayload,
) -> Result<(), String> {
    use tauri::Emitter;
    app.emit(DEVICES_CHANGED_EVENT, payload)
        .map_err(|e| e.to_string())
}

/// Persist measured samples to the store. Estimated entries are never
/// persisted (nothing was measured) and zero-byte windows are skipped to
/// avoid row bloat; totals are unaffected since they sum bytes.
pub fn persist_rates(store: &Store, rates: &[DeviceRate]) -> rusqlite::Result<usize> {
    let mut written = 0;
    for rate in rates {
        if rate.estimated || (rate.down_bytes == 0 && rate.up_bytes == 0) {
            continue;
        }
        store.record_sample(&rate.mac, rate.ts_unix, rate.down_bytes, rate.up_bytes)?;
        written += 1;
    }
    Ok(written)
}

/// Default-route interface identity via `default-net`: (mac, candidate names).
/// Names are tried in order (friendly name first on Windows, where `name` is
/// a GUID-style adapter name).
pub fn local_identity() -> Option<(String, Vec<String>)> {
    let iface = default_net::get_default_interface().ok()?;
    let mac = iface.mac_addr.map(|m| m.to_string())?.to_lowercase();
    if mac == "00:00:00:00:00:00" {
        return None;
    }
    let mut names = Vec::with_capacity(2);
    if let Some(friendly) = iface.friendly_name {
        if !friendly.is_empty() {
            names.push(friendly);
        }
    }
    if !iface.name.is_empty() {
        names.push(iface.name);
    }
    Some((mac, names))
}

/// Read the local host's byte counters: exact match by MAC, then by interface
/// name, else a host-wide aggregate over non-loopback interfaces flagged
/// `exact = false` so callers report it as estimated, never measured.
pub fn read_local_sample() -> LocalSample {
    let Some((mac, names)) = local_identity() else {
        return LocalSample::missing();
    };
    let networks = match sysinfo::Networks::new_with_refreshed_list() {
        Ok(n) => n,
        Err(_) => {
            return LocalSample {
                mac: Some(mac),
                counters: None,
                exact: false,
            };
        }
    };
    for data in networks.values() {
        let candidate = data.mac_address();
        if !candidate.is_unspecified() && candidate.to_string().eq_ignore_ascii_case(&mac) {
            return LocalSample {
                mac: Some(mac),
                counters: Some(InterfaceCounters {
                    rx_bytes: data.total_received(),
                    tx_bytes: data.total_transmitted(),
                }),
                exact: true,
            };
        }
    }
    for name in &names {
        if let Some((_, data)) = networks
            .iter()
            .find(|(key, _)| key.to_string_lossy().eq_ignore_ascii_case(name))
        {
            return LocalSample {
                mac: Some(mac),
                counters: Some(InterfaceCounters {
                    rx_bytes: data.total_received(),
                    tx_bytes: data.total_transmitted(),
                }),
                exact: true,
            };
        }
    }
    let mut agg = InterfaceCounters::default();
    for (name, data) in &networks {
        let lowered = name.to_string_lossy().to_lowercase();
        if lowered == "lo" || lowered.contains("loopback") {
            continue;
        }
        agg.rx_bytes = agg.rx_bytes.saturating_add(data.total_received());
        agg.tx_bytes = agg.tx_bytes.saturating_add(data.total_transmitted());
    }
    LocalSample {
        mac: Some(mac),
        counters: Some(agg),
        exact: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exact(mac: &str, rx: u64, tx: u64) -> LocalSample {
        LocalSample {
            mac: Some(mac.to_string()),
            counters: Some(InterfaceCounters {
                rx_bytes: rx,
                tx_bytes: tx,
            }),
            exact: true,
        }
    }

    #[test]
    fn bps_math_scales_and_rebases() {
        assert_eq!(bps_between(0, 125_000, Duration::from_secs(1)), 1_000_000);
        assert_eq!(bps_between(0, 1_250, Duration::from_millis(100)), 100_000);
        assert_eq!(bps_between(100, 100, Duration::from_secs(1)), 0);
        assert_eq!(bps_between(0, 1000, Duration::ZERO), 0);
        // Counter reset/wrap rebases to 0, never negative or huge.
        assert_eq!(bps_between(5000, 100, Duration::from_secs(1)), 0);
    }

    #[test]
    fn first_sample_baselines_without_spike() {
        let mut sampler = RateSampler::new();
        let rates = sampler.tick_with(
            Instant::now(),
            1000,
            &[],
            exact("aa:bb:cc:dd:ee:01", 1_000_000, 500_000),
        );
        assert_eq!(rates.len(), 1);
        assert_eq!(rates[0].down_bps, 0);
        assert_eq!(rates[0].up_bps, 0);
        // Measured zero (counters read fine, no window yet), not a guess.
        assert!(!rates[0].estimated);
    }

    #[test]
    fn second_sample_measures_local_and_estimates_remote() {
        let mut sampler = RateSampler::new();
        let t0 = Instant::now();
        sampler.tick_with(t0, 1000, &[], exact("aa:bb:cc:dd:ee:01", 0, 0));
        let remote = "11:22:33:44:55:66".to_string();
        let rates = sampler.tick_with(
            t0 + Duration::from_secs(2),
            1002,
            std::slice::from_ref(&remote),
            exact("aa:bb:cc:dd:ee:01", 250_000, 125_000),
        );
        let local = rates.iter().find(|r| r.mac == "aa:bb:cc:dd:ee:01").unwrap();
        assert!(!local.estimated);
        assert_eq!(local.down_bps, 1_000_000); // 250_000 B * 8 / 2 s
        assert_eq!(local.up_bps, 500_000);
        assert_eq!(local.down_bytes, 250_000);
        assert_eq!(local.up_bytes, 125_000);
        // Remote device: honest estimated zero, never fabricated.
        let peer = rates.iter().find(|r| r.mac == remote).unwrap();
        assert!(peer.estimated);
        assert_eq!(peer.down_bps, 0);
        assert_eq!(peer.up_bps, 0);
    }

    #[test]
    fn fast_callers_get_cached_rates() {
        let mut sampler = RateSampler::new();
        let t0 = Instant::now();
        sampler.tick_with(t0, 1000, &[], exact("m", 0, 0));
        let first = sampler.tick_with(
            t0 + Duration::from_secs(1),
            1001,
            &[],
            exact("m", 125_000, 0),
        );
        assert_eq!(first[0].down_bps, 1_000_000);
        // 500 ms later: gated, identical cache despite wildly different counters.
        let gated = sampler.tick_with(
            t0 + Duration::from_millis(1500),
            1001,
            &[],
            exact("m", 999_999_999, 0),
        );
        assert_eq!(first, gated);
    }

    #[test]
    fn counter_reset_rebases_then_measures() {
        let mut sampler = RateSampler::new();
        let t0 = Instant::now();
        sampler.tick_with(t0, 1000, &[], exact("m", 10_000, 0));
        let reset = sampler.tick_with(t0 + Duration::from_secs(1), 1001, &[], exact("m", 50, 0));
        assert_eq!(reset[0].down_bps, 0);
        assert!(!reset[0].estimated);
        let next = sampler.tick_with(
            t0 + Duration::from_secs(2),
            1002,
            &[],
            exact("m", 125_050, 0),
        );
        assert_eq!(next[0].down_bps, 1_000_000);
    }

    #[test]
    fn interface_change_rebaselines_without_spike() {
        let mut sampler = RateSampler::new();
        let t0 = Instant::now();
        sampler.tick_with(t0, 1000, &[], exact("old", 1000, 1000));
        let rates = sampler.tick_with(
            t0 + Duration::from_secs(2),
            1002,
            &[],
            exact("new", 999_999, 999_999),
        );
        let local = rates.iter().find(|r| r.mac == "new").unwrap();
        assert_eq!(local.down_bps, 0);
        assert!(!local.estimated);
    }

    #[test]
    fn missing_counters_degrade_to_estimated() {
        let mut sampler = RateSampler::new();
        let t0 = Instant::now();
        // No identity at all: no local entry, remote still estimated.
        let rates = sampler.tick_with(t0, 1000, &["r".to_string()], LocalSample::missing());
        assert_eq!(rates.len(), 1);
        assert!(rates[0].estimated);
        // Identity without counters: local entry present but estimated.
        let mut sampler = RateSampler::new();
        let rates = sampler.tick_with(
            t0,
            1000,
            &[],
            LocalSample {
                mac: Some("m".to_string()),
                counters: None,
                exact: false,
            },
        );
        assert_eq!(rates.len(), 1);
        assert!(rates[0].estimated);
        assert_eq!(rates[0].down_bps, 0);
    }

    #[test]
    fn nonexact_aggregate_is_never_measured() {
        let mut sampler = RateSampler::new();
        let t0 = Instant::now();
        let agg = || LocalSample {
            mac: Some("m".to_string()),
            counters: Some(InterfaceCounters {
                rx_bytes: 100,
                tx_bytes: 100,
            }),
            exact: false,
        };
        let first = sampler.tick_with(t0, 1000, &[], agg());
        let second = sampler.tick_with(t0 + Duration::from_secs(1), 1001, &[], agg());
        assert!(first[0].estimated);
        assert!(second[0].estimated);
    }

    #[test]
    fn estimated_gap_does_not_inflate_measured_rate() {
        let mut sampler = RateSampler::new();
        let t0 = Instant::now();
        sampler.tick_with(t0, 1000, &[], exact("m", 0, 0));
        // An estimated tick 4 s later must not shrink the next measured window.
        sampler.tick_with(
            t0 + Duration::from_secs(4),
            1004,
            &[],
            LocalSample::missing(),
        );
        let rates = sampler.tick_with(
            t0 + Duration::from_secs(5),
            1005,
            &[],
            exact("m", 625_000, 0),
        );
        let local = rates.iter().find(|r| r.mac == "m").unwrap();
        assert!(!local.estimated);
        assert_eq!(local.down_bps, 1_000_000); // 625_000 B * 8 / 5 s
    }

    #[test]
    fn tracks_last_seen_per_device() {
        let mut sampler = RateSampler::new();
        assert_eq!(sampler.last_seen("a"), None);
        sampler.tick_with(
            Instant::now(),
            4242,
            &["a".to_string(), "b".to_string()],
            LocalSample::missing(),
        );
        assert_eq!(sampler.last_seen("a"), Some(4242));
        assert_eq!(sampler.last_seen("b"), Some(4242));
    }

    #[test]
    fn persist_writes_measured_nonzero_only() {
        let db = Store::open_in_memory().unwrap();
        let rates = vec![
            DeviceRate {
                mac: "m".to_string(),
                down_bps: 80,
                up_bps: 160,
                down_bytes: 10,
                up_bytes: 20,
                estimated: false,
                ts_unix: 100,
            },
            DeviceRate {
                mac: "m".to_string(),
                down_bps: 0,
                up_bps: 0,
                down_bytes: 0,
                up_bytes: 0,
                estimated: false,
                ts_unix: 101,
            },
            DeviceRate::estimated_zero("r", 100),
        ];
        assert_eq!(persist_rates(&db, &rates).unwrap(), 1);
        let totals = db.totals_since("m", 0).unwrap();
        assert_eq!(totals.down_bytes, 10);
        assert_eq!(totals.up_bytes, 20);
        assert_eq!(totals.sample_count, 1);
        // Estimated remote samples leave no rows.
        assert_eq!(db.totals_since("r", 0).unwrap().sample_count, 0);
    }

    fn remote_map(entries: &[(&str, u64, u64)]) -> HashMap<String, InterfaceCounters> {
        entries
            .iter()
            .map(|(mac, rx, tx)| {
                (
                    mac.to_string(),
                    InterfaceCounters {
                        rx_bytes: *rx,
                        tx_bytes: *tx,
                    },
                )
            })
            .collect()
    }

    #[test]
    fn remote_counters_measure_across_ticks() {
        let mut sampler = RateSampler::new();
        let t0 = Instant::now();
        let macs = vec!["r1".to_string()];
        // First sighting: baseline only, measured zero.
        let first = sampler.tick_with_remote(
            t0,
            1000,
            &macs,
            LocalSample::missing(),
            &remote_map(&[("r1", 1_000_000, 500_000)]),
        );
        assert_eq!(first.len(), 1);
        assert!(!first[0].estimated);
        assert_eq!(first[0].down_bps, 0);
        // Second tick 2 s later: measured rates.
        let second = sampler.tick_with_remote(
            t0 + Duration::from_secs(2),
            1002,
            &macs,
            LocalSample::missing(),
            &remote_map(&[("r1", 1_250_000, 625_000)]),
        );
        let r = &second[0];
        assert!(!r.estimated);
        assert_eq!(r.down_bps, 1_000_000); // 250_000 B * 8 / 2 s
        assert_eq!(r.up_bps, 500_000);
        assert_eq!(r.down_bytes, 250_000);
        assert_eq!(r.up_bytes, 125_000);
    }

    #[test]
    fn remote_reset_rebases() {
        let mut sampler = RateSampler::new();
        let t0 = Instant::now();
        let macs = vec!["r1".to_string()];
        sampler.tick_with_remote(
            t0,
            1000,
            &macs,
            LocalSample::missing(),
            &remote_map(&[("r1", 10_000, 0)]),
        );
        let reset = sampler.tick_with_remote(
            t0 + Duration::from_secs(1),
            1001,
            &macs,
            LocalSample::missing(),
            &remote_map(&[("r1", 50, 0)]),
        );
        assert_eq!(reset[0].down_bps, 0);
        assert!(!reset[0].estimated);
    }

    #[test]
    fn remote_gap_extends_window() {
        let mut sampler = RateSampler::new();
        let t0 = Instant::now();
        let macs = vec!["r1".to_string()];
        sampler.tick_with_remote(
            t0,
            1000,
            &macs,
            LocalSample::missing(),
            &remote_map(&[("r1", 0, 0)]),
        );
        // Unserved tick 4 s later: estimated, baseline kept.
        let gap = sampler.tick_with_remote(
            t0 + Duration::from_secs(4),
            1004,
            &macs,
            LocalSample::missing(),
            &HashMap::new(),
        );
        assert!(gap[0].estimated);
        // Served again at 5 s: window spans the gap.
        let next = sampler.tick_with_remote(
            t0 + Duration::from_secs(5),
            1005,
            &macs,
            LocalSample::missing(),
            &remote_map(&[("r1", 625_000, 0)]),
        );
        assert!(!next[0].estimated);
        assert_eq!(next[0].down_bps, 1_000_000); // 625_000 B * 8 / 5 s
    }

    #[test]
    fn remote_and_local_coexist() {
        let mut sampler = RateSampler::new();
        let t0 = Instant::now();
        sampler.tick_with_remote(
            t0,
            1000,
            &["r1".to_string()],
            exact("local", 0, 0),
            &remote_map(&[("r1", 0, 0)]),
        );
        let rates = sampler.tick_with_remote(
            t0 + Duration::from_secs(1),
            1001,
            &["r1".to_string()],
            exact("local", 125_000, 0),
            &remote_map(&[("r1", 250_000, 0)]),
        );
        let local = rates.iter().find(|r| r.mac == "local").unwrap();
        let remote = rates.iter().find(|r| r.mac == "r1").unwrap();
        assert!(!local.estimated);
        assert!(!remote.estimated);
        assert_eq!(local.down_bps, 1_000_000);
        assert_eq!(remote.down_bps, 2_000_000);
    }

    #[test]
    fn rates_dt_zero_gate_yields_zero() {
        // Empty windows (dt == 0) yield 0 bps, never a divide-by-zero spike.
        assert_eq!(bps_between(0, u64::MAX, Duration::ZERO), 0);
        assert_eq!(bps_between(0, 8000, Duration::from_nanos(999_999)), 0);
        // Sub-second windows still scale: 1000 B in 0.5 s = 16_000 bps.
        assert_eq!(bps_between(0, 1000, Duration::from_millis(500)), 16_000);
    }

    #[test]
    fn emit_event_names_match_contract() {
        assert_eq!(RATES_TICK_EVENT, "rates-tick");
        assert_eq!(DEVICES_CHANGED_EVENT, "devices-changed");
    }

    #[test]
    fn emit_rates_tick_payload_sums_rows() {
        let rates = vec![
            DeviceRate {
                mac: "m".to_string(),
                down_bps: 1_000_000,
                up_bps: 500_000,
                down_bytes: 125_000,
                up_bytes: 62_500,
                estimated: false,
                ts_unix: 100,
            },
            DeviceRate::estimated_zero("r", 100),
        ];
        let payload = rates_tick_payload(&rates, 100);
        // Estimated rows contribute nothing to the totals.
        assert_eq!(payload.total_down_bps, 1_000_000);
        assert_eq!(payload.total_up_bps, 500_000);
        assert_eq!(payload.estimated_count, 1);
        assert_eq!(payload.ts_unix, 100);
        assert_eq!(payload.rates.len(), 2);
    }

    #[test]
    fn emit_rates_tick_payload_serializes_for_frontend() {
        let payload = rates_tick_payload(&[DeviceRate::estimated_zero("r", 7)], 7);
        let json = serde_json::to_string(&payload).unwrap();
        assert!(json.contains("\"total_down_bps\":0"));
        assert!(json.contains("\"estimated_count\":1"));
        let back: RatesTickPayload = serde_json::from_str(&json).unwrap();
        assert_eq!(back, payload);
    }

    #[test]
    fn emit_devices_changed_payload_shape() {
        let payload = devices_changed_payload(
            &["aa:bb:cc:00:00:02".to_string()],
            &["aa:bb:cc:00:00:01".to_string()],
            1060,
        );
        assert_eq!(payload.joined.len(), 1);
        assert_eq!(payload.left.len(), 1);
        assert_eq!(payload.ts_unix, 1060);
        let json = serde_json::to_string(&payload).unwrap();
        assert!(json.contains("devices") || json.contains("joined"));
        let back: DevicesChangedPayload = serde_json::from_str(&json).unwrap();
        assert_eq!(back, payload);
    }

    #[test]
    fn production_tick_is_honest() {
        let mut sampler = RateSampler::new();
        let remote = "aa:bb:cc:00:00:01".to_string();
        let rates = sampler.tick(Instant::now(), 1000, std::slice::from_ref(&remote));
        for rate in &rates {
            if rate.estimated {
                assert_eq!(rate.down_bps, 0);
                assert_eq!(rate.up_bps, 0);
                assert_eq!(rate.down_bytes, 0);
                assert_eq!(rate.up_bytes, 0);
            }
        }
        assert!(rates.iter().any(|r| r.mac == remote));
    }
}
