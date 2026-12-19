//! Ask 9 proof: empty or offline capture yields no rows — the UI renders
//! the empty state with a clear message, never stale rows — and an offline
//! run exits clean.
//!
//! Also carries the naming-chain unit tests owned by slice-tests: merge
//! precedence (mDNS > DHCP > UPnP), the Unknown fallback, and the DHCP/UPnP
//! parsers. The nickname-first, NetBIOS, and OUI-vendor legs belong to
//! slice-backend-store (see `oui.rs`); they get inline tests there.
//!
//! Fixtures: `app/tests/fixtures/{empty,offline}.json` (via CARGO_MANIFEST_DIR).

use app_lib::db::Store;
use app_lib::devices::Device;
use app_lib::net::hostnames::{
    merge_sources, parse_device_name, parse_dnsmasq_leases, parse_isc_dhcpd_leases,
    upnp_entry_for, HostnameEntry, HostnameSource,
};
use app_lib::rates::{persist_rates, LocalSample, RateSampler};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

fn fixture(name: &str) -> serde_json::Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../tests/fixtures")
        .join(name);
    let text = std::fs::read_to_string(&path).unwrap();
    serde_json::from_str(&text).unwrap()
}

#[test]
fn empty_capture_yields_no_rows() {
    let case = fixture("empty.json");
    assert!(case["devices"].as_array().unwrap().is_empty());

    // Backend contract for "scan ran, saw nothing": a tick over zero MACs
    // with no local sample produces zero rate rows.
    let mut sampler = RateSampler::new();
    let rates = sampler.tick_with(Instant::now(), 1_800_000_000, &[], LocalSample::missing());
    assert!(rates.is_empty());

    // And nothing is persisted for a run with no rows.
    let store = Store::open_in_memory().unwrap();
    assert_eq!(persist_rates(&store, &rates).unwrap(), 0);
}

#[test]
fn offline_run_exits_clean_with_no_rows() {
    let case = fixture("offline.json");
    assert_eq!(case["capture_available"], false);
    assert!(case["devices"].as_array().unwrap().is_empty());

    // No capture source, no local identity, no MACs: the tick must return
    // (not panic, not block on the network) with zero rows. This test
    // completing IS the clean exit.
    let mut sampler = RateSampler::new();
    let rates = sampler.tick_with(Instant::now(), 1_800_000_000, &[], LocalSample::missing());
    assert!(rates.is_empty());

    // Unknown MACs aggregate to honest zeros, never an error.
    let store = Store::open_in_memory().unwrap();
    let totals = store.totals_since("00:00:00:00:00:00", 0).unwrap();
    assert_eq!(totals.down_bytes, 0);
    assert_eq!(totals.up_bytes, 0);
    assert_eq!(totals.sample_count, 0);
}

#[test]
fn offline_never_shows_stale_rows() {
    // Last run's samples stay in SQLite, but an offline tick still yields
    // zero rows — so the UI (which renders the tick/list result, pinned by
    // `DeviceTable.test.tsx`) shows the empty state, never last run's rows.
    let store = Store::open_in_memory().unwrap();
    store
        .upsert_device("aa:bb:cc:00:00:09", "Old Row", "192.168.1.9", 1_799_000_000)
        .unwrap();
    store
        .record_sample("aa:bb:cc:00:00:09", 1_799_000_000, 5000, 100)
        .unwrap();

    let mut sampler = RateSampler::new();
    let rates = sampler.tick_with(Instant::now(), 1_800_000_000, &[], LocalSample::missing());
    assert!(rates.is_empty());
    assert!(sampler.cached().is_empty());
}

// --- Naming-chain unit tests (slice-tests owned) ---

fn entry(ip: &str, hostname: Option<&str>, source: HostnameSource) -> HostnameEntry {
    HostnameEntry {
        ip: ip.to_string(),
        hostname: hostname.map(|s| s.to_string()),
        source,
    }
}

#[test]
fn naming_precedence_mdns_over_dhcp_over_upnp() {
    let ips = vec!["192.168.1.2".to_string(), "192.168.1.3".to_string(), "192.168.1.4".to_string()];
    let mdns: HashMap<String, HostnameEntry> = HashMap::from([(
        ips[0].clone(),
        entry(&ips[0], Some("laptop.local"), HostnameSource::Mdns),
    )]);
    let dhcp: HashMap<String, HostnameEntry> = HashMap::from([
        (ips[0].clone(), entry(&ips[0], Some("dhcp-name"), HostnameSource::Dhcp)),
        (ips[1].clone(), entry(&ips[1], Some("lease-name"), HostnameSource::Dhcp)),
    ]);
    let upnp: HashMap<String, HostnameEntry> = HashMap::from([
        (ips[0].clone(), entry(&ips[0], Some("TV"), HostnameSource::Upnp)),
        (ips[1].clone(), entry(&ips[1], Some("TV"), HostnameSource::Upnp)),
        (ips[2].clone(), entry(&ips[2], Some("Printer"), HostnameSource::Upnp)),
    ]);
    let merged = merge_sources(&ips, &mdns, &dhcp, &upnp);
    assert_eq!(merged[&ips[0]].hostname.as_deref(), Some("laptop.local"));
    assert_eq!(merged[&ips[0]].source, HostnameSource::Mdns);
    assert_eq!(merged[&ips[1]].hostname.as_deref(), Some("lease-name"));
    assert_eq!(merged[&ips[1]].source, HostnameSource::Dhcp);
    assert_eq!(merged[&ips[2]].hostname.as_deref(), Some("Printer"));
    assert_eq!(merged[&ips[2]].source, HostnameSource::Upnp);
}

#[test]
fn naming_empty_mdns_hostname_falls_through() {
    // An mDNS entry with no hostname must not shadow DHCP (the merge filters
    // `None` hostnames on the mDNS leg only).
    let ips = vec!["192.168.1.5".to_string()];
    let mdns: HashMap<String, HostnameEntry> =
        HashMap::from([(ips[0].clone(), entry(&ips[0], None, HostnameSource::Unknown))]);
    let dhcp: HashMap<String, HostnameEntry> = HashMap::from([(
        ips[0].clone(),
        entry(&ips[0], Some("lease-name"), HostnameSource::Dhcp),
    )]);
    let merged = merge_sources(&ips, &mdns, &dhcp, &HashMap::new());
    assert_eq!(merged[&ips[0]].hostname.as_deref(), Some("lease-name"));
    assert_eq!(merged[&ips[0]].source, HostnameSource::Dhcp);
}

#[test]
fn naming_unknown_fallback_when_all_sources_empty() {
    let ips = vec!["192.168.1.6".to_string()];
    let merged = merge_sources(&ips, &HashMap::new(), &HashMap::new(), &HashMap::new());
    assert_eq!(merged[&ips[0]].hostname, None);
    assert_eq!(merged[&ips[0]].source, HostnameSource::Unknown);

    // The device model renders that as an Unknown row (the `Unknown-<MAC>`
    // suffix leg belongs to slice-backend-store).
    let d = Device::from_arp(&ips[0], "aa:bb:cc:00:00:06", None, HostnameSource::Unknown);
    assert_eq!(d.name, "Unknown device");
    assert!(d.rate_estimated);
}

#[test]
fn dnsmasq_star_means_no_hostname_and_bad_lines_skip() {
    let leases = parse_dnsmasq_leases(
        "1700000000 aa:bb:cc:dd:ee:01 192.168.1.10 laptop\n\
         1700000000 aa:bb:cc:dd:ee:02 192.168.1.11 *\n\
         # a comment\n\
         \n\
         garbage line here\n\
         1700000000 notamac 192.168.1.12 badmac\n",
    );
    assert_eq!(leases.len(), 2);
    assert_eq!(leases[0].hostname.as_deref(), Some("laptop"));
    assert_eq!(leases[0].mac.as_deref(), Some("aa:bb:cc:dd:ee:01"));
    assert_eq!(leases[1].hostname, None);
}

#[test]
fn isc_last_block_per_ip_wins() {
    let leases = parse_isc_dhcpd_leases(
        "lease 192.168.1.20 {\n hardware ethernet AA:BB:CC:DD:EE:20;\n client-hostname \"old\";\n}\n\
         lease 192.168.1.20 {\n hardware ethernet aa:bb:cc:dd:ee:20;\n client-hostname \"new\";\n}\n",
    );
    assert_eq!(leases.len(), 1);
    assert_eq!(leases[0].hostname.as_deref(), Some("new"));
    assert_eq!(leases[0].mac.as_deref(), Some("aa:bb:cc:dd:ee:20"));
}

#[test]
fn upnp_prefers_friendly_name_and_parses_location_hosts() {
    let with_both = "<root><device><friendlyName>Living TV</friendlyName>\
        <modelName>TV-1000</modelName></device></root>";
    assert_eq!(parse_device_name(with_both).as_deref(), Some("Living TV"));
    let model_only = "<root><device><modelName>TV-1000</modelName></device></root>";
    assert_eq!(parse_device_name(model_only).as_deref(), Some("TV-1000"));
    assert_eq!(parse_device_name("<root></root>"), None);

    let e = upnp_entry_for("http://192.168.1.21:1400/xml/device_description.xml", with_both).unwrap();
    assert_eq!(e.ip, "192.168.1.21");
    assert_eq!(e.hostname.as_deref(), Some("Living TV"));
    assert_eq!(e.source, HostnameSource::Upnp);
    // Userinfo + port + path are stripped to the host.
    let e2 = upnp_entry_for("http://user:pass@192.168.1.22:80/desc.xml", with_both).unwrap();
    assert_eq!(e2.ip, "192.168.1.22");
    assert!(upnp_entry_for("not a url", with_both).is_none());
}
