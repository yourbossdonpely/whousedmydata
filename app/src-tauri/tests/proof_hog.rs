//! Ask 8 proof: a fixture LAN with a known hog (X bytes down in Y minutes)
//! attributes exactly X to that MAC — even across a DHCP IP change — and
//! measured per-device sums reconcile against whole-link context within 1%.
//!
//! Also carries the rate-math unit tests owned by slice-tests: saturation,
//! sub-millisecond windows, same-instant gating, gap spanning, and the
//! measured-only persistence gate (`persist_rates`).
//!
//! Fixture: `app/tests/fixtures/hog-case.json` (read via CARGO_MANIFEST_DIR).

use app_lib::db::Store;
use app_lib::rates::{
    bps_between, persist_rates, DeviceRate, InterfaceCounters, LocalSample, RateSampler,
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn fixture(name: &str) -> serde_json::Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../tests/fixtures")
        .join(name);
    let text = std::fs::read_to_string(&path).unwrap();
    serde_json::from_str(&text).unwrap()
}

fn u64_at(v: &serde_json::Value, key: &str) -> u64 {
    v.get(key).and_then(|x| x.as_u64()).unwrap()
}

/// Router-style counter map for one poll: devices without counters (the
/// estimated leg) are absent, exactly as `poll_remote_counters` behaves.
fn remote_map(case: &serde_json::Value, key: &str) -> HashMap<String, InterfaceCounters> {
    let mut map = HashMap::new();
    let (rx_key, tx_key) = if key == "start" {
        ("rx_start", "tx_start")
    } else {
        ("rx_end", "tx_end")
    };
    for d in case["devices"].as_array().unwrap() {
        if d.get("estimated").and_then(|e| e.as_bool()).unwrap_or(false) {
            continue;
        }
        map.insert(
            d["mac"].as_str().unwrap().to_string(),
            InterfaceCounters {
                rx_bytes: u64_at(d, rx_key),
                tx_bytes: u64_at(d, tx_key),
            },
        );
    }
    map
}

fn all_macs(case: &serde_json::Value) -> Vec<String> {
    case["devices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["mac"].as_str().unwrap().to_string())
        .collect()
}

/// Drive the sampler through the fixture window: baseline poll, then the end
/// poll `window_minutes` later. Local counters are absent on purpose — this
/// proof is about router-measured remotes, not the local host leg.
fn run_window(case: &serde_json::Value) -> Vec<DeviceRate> {
    let mut sampler = RateSampler::new();
    let macs = all_macs(case);
    let window = Duration::from_secs(u64_at(case, "window_minutes") * 60);
    let t0 = Instant::now();
    sampler.tick_with_remote(
        t0,
        1_800_000_000,
        &macs,
        LocalSample::missing(),
        &remote_map(case, "start"),
    );
    sampler.tick_with_remote(
        t0 + window,
        1_800_000_000 + window.as_secs() as i64,
        &macs,
        LocalSample::missing(),
        &remote_map(case, "end"),
    )
}

#[test]
fn hog_attributes_exactly_x_to_its_mac() {
    let case = fixture("hog-case.json");
    let rates = run_window(&case);
    let hog_mac = case["hog_mac"].as_str().unwrap();
    let expected = u64_at(&case, "hog_down_bytes");

    let hog = rates.iter().find(|r| r.mac == hog_mac).unwrap();
    assert!(!hog.estimated, "hog must be router-measured, not estimated");
    assert_eq!(hog.down_bytes, expected);
    // Rate sanity: exactly X bytes over exactly the window.
    let window = Duration::from_secs(u64_at(&case, "window_minutes") * 60);
    assert_eq!(hog.down_bps, bps_between(0, expected, window));

    // Every other measured device attributes its own exact delta; the
    // estimated leg reports honest zeros.
    for d in case["devices"].as_array().unwrap() {
        let mac = d["mac"].as_str().unwrap();
        if mac == hog_mac {
            continue;
        }
        let rate = rates.iter().find(|r| r.mac == mac).unwrap();
        if d.get("estimated").and_then(|e| e.as_bool()).unwrap_or(false) {
            assert!(rate.estimated);
            assert_eq!((rate.down_bps, rate.up_bps), (0, 0));
            assert_eq!((rate.down_bytes, rate.up_bytes), (0, 0));
        } else {
            assert!(!rate.estimated);
            assert_eq!(rate.down_bytes, u64_at(d, "rx_end") - u64_at(d, "rx_start"));
            assert_eq!(rate.up_bytes, u64_at(d, "tx_end") - u64_at(d, "tx_start"));
        }
    }
}

#[test]
fn hog_attribution_survives_dhcp_churn() {
    // Pinning test for "wrong-device attribution": history is MAC-keyed, so
    // an IP change mid-window must not move a single byte.
    let case = fixture("hog-case.json");
    let rates = run_window(&case);
    let hog = case["devices"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["mac"].as_str().unwrap() == case["hog_mac"].as_str().unwrap())
        .unwrap();
    let mac = hog["mac"].as_str().unwrap();
    let expected = u64_at(&case, "hog_down_bytes");

    let store = Store::open_in_memory().unwrap();
    store
        .upsert_device(mac, "Hog", hog["ip_before"].as_str().unwrap(), 1_800_000_000)
        .unwrap();
    let written = persist_rates(&store, &rates).unwrap();
    assert_eq!(written, 4, "4 measured devices persist; estimated never does");
    // DHCP churn: same MAC, new IP.
    store
        .upsert_device(mac, "Hog", hog["ip_after"].as_str().unwrap(), 1_800_001_000)
        .unwrap();

    let totals = store.totals_since(mac, 0).unwrap();
    assert_eq!(totals.down_bytes, expected);
    assert_eq!(totals.sample_count, 1);
    // No other MAC received the hog's bytes.
    for d in case["devices"].as_array().unwrap() {
        let other = d["mac"].as_str().unwrap();
        if other == mac {
            continue;
        }
        let t = store.totals_since(other, 0).unwrap();
        if d.get("estimated").and_then(|e| e.as_bool()).unwrap_or(false) {
            assert_eq!(t.sample_count, 0);
        } else {
            assert_eq!(t.down_bytes, u64_at(d, "rx_end") - u64_at(d, "rx_start"));
        }
    }
}

#[test]
fn measured_sums_reconcile_within_one_percent() {
    let case = fixture("hog-case.json");
    let rates = run_window(&case);
    let measured: Vec<&DeviceRate> = rates.iter().filter(|r| !r.estimated).collect();
    let sum_down: u64 = measured.iter().map(|r| r.down_bytes).sum();
    let sum_up: u64 = measured.iter().map(|r| r.up_bytes).sum();
    let whole_down = u64_at(&case["whole_link"], "down_bytes");
    let whole_up = u64_at(&case["whole_link"], "up_bytes");

    // Measured per-device sums never exceed whole-link context …
    assert!(sum_down <= whole_down, "fabricated bytes: {sum_down} > {whole_down}");
    assert!(sum_up <= whole_up, "fabricated bytes: {sum_up} > {whole_up}");
    // … and reconcile within 1%.
    for (sum, whole) in [(sum_down, whole_down), (sum_up, whole_up)] {
        let gap = whole - sum;
        assert!(
            gap as u128 * 100 <= whole as u128,
            "reconciliation gap {gap}/{whole} exceeds 1%"
        );
    }
}

#[test]
fn estimated_rows_are_never_persisted() {
    let store = Store::open_in_memory().unwrap();
    let rates = vec![
        DeviceRate::estimated_zero("aa:bb:cc:00:00:01", 1000),
        DeviceRate {
            mac: "aa:bb:cc:00:00:02".to_string(),
            down_bps: 8000,
            up_bps: 0,
            down_bytes: 1000,
            up_bytes: 0,
            estimated: false,
            ts_unix: 1000,
        },
    ];
    assert_eq!(persist_rates(&store, &rates).unwrap(), 1);
    let est = store.totals_since("aa:bb:cc:00:00:01", 0).unwrap();
    assert_eq!((est.down_bytes, est.sample_count), (0, 0));
    let meas = store.totals_since("aa:bb:cc:00:00:02", 0).unwrap();
    assert_eq!((meas.down_bytes, meas.sample_count), (1000, 1));
}

// --- Rate-math unit tests (slice-tests owned) ---

#[test]
fn bps_math_saturates_instead_of_wrapping() {
    // Absurd-but-possible 64-bit deltas clamp to u64::MAX, never wrap.
    assert_eq!(bps_between(0, u64::MAX, Duration::from_millis(1)), u64::MAX);
    assert_eq!(bps_between(0, u64::MAX, Duration::from_secs(8)), u64::MAX);
    assert_eq!(bps_between(0, u64::MAX, Duration::from_secs(16)), u64::MAX / 2);
}

#[test]
fn bps_math_submillis_window_is_zero() {
    // `dt > 0` gate at millisecond resolution: no divide-by-zero, no spike.
    assert_eq!(bps_between(0, 1_000_000, Duration::from_micros(999)), 0);
    assert_eq!(bps_between(0, 1_000_000, Duration::ZERO), 0);
}

#[test]
fn same_instant_retick_never_spikes() {
    let mut sampler = RateSampler::new();
    let t0 = Instant::now();
    let macs = vec!["m".to_string()];
    let first = sampler.tick_with(
        t0,
        1000,
        &macs,
        LocalSample {
            mac: Some("m".to_string()),
            counters: Some(InterfaceCounters { rx_bytes: 0, tx_bytes: 0 }),
            exact: true,
        },
    );
    // Same instant, wildly different counters: gated to the cache.
    let gated = sampler.tick_with(
        t0,
        1000,
        &macs,
        LocalSample {
            mac: Some("m".to_string()),
            counters: Some(InterfaceCounters {
                rx_bytes: u64::MAX / 2,
                tx_bytes: 0,
            }),
            exact: true,
        },
    );
    assert_eq!(first, gated);
}

#[test]
fn remote_gap_spans_without_spike() {
    // Baseline, one unserved tick (estimated, baseline kept), then served:
    // bytes span the gap exactly and the rate dilutes over the full window.
    let mut sampler = RateSampler::new();
    let t0 = Instant::now();
    let mac = "11:22:33:44:55:66".to_string();
    let macs = std::slice::from_ref(&mac);
    let c0 = InterfaceCounters { rx_bytes: 1000, tx_bytes: 0 };
    let mut remote = HashMap::new();
    remote.insert(mac.clone(), c0);
    sampler.tick_with_remote(t0, 1000, macs, LocalSample::missing(), &remote);
    let gap = sampler.tick_with_remote(
        t0 + Duration::from_secs(1),
        1001,
        macs,
        LocalSample::missing(),
        &HashMap::new(),
    );
    assert!(gap[0].estimated);
    assert_eq!(gap[0].down_bytes, 0);
    let c1 = InterfaceCounters { rx_bytes: 126_000, tx_bytes: 0 };
    remote.insert(mac.clone(), c1);
    let back = sampler.tick_with_remote(
        t0 + Duration::from_secs(2),
        1002,
        macs,
        LocalSample::missing(),
        &remote,
    );
    assert!(!back[0].estimated);
    assert_eq!(back[0].down_bytes, 125_000);
    assert_eq!(back[0].down_bps, 500_000); // 125_000 B * 8 / 2 s
}

#[test]
fn persist_skips_zero_byte_windows() {
    // Measured zeros (idle link, fresh baseline) skip the write: no row
    // bloat, and totals are unaffected since they sum bytes.
    let store = Store::open_in_memory().unwrap();
    let rates = vec![DeviceRate {
        mac: "aa:bb:cc:00:00:03".to_string(),
        down_bps: 0,
        up_bps: 0,
        down_bytes: 0,
        up_bytes: 0,
        estimated: false,
        ts_unix: 1000,
    }];
    assert_eq!(persist_rates(&store, &rates).unwrap(), 0);
    let t = store.totals_since("aa:bb:cc:00:00:03", 0).unwrap();
    assert_eq!(t.sample_count, 0);
}
