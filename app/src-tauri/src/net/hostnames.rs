//! Hostname discovery from three LAN sources, merged by precedence.
//!
//! 1. mDNS: multicast PTR reverse-lookup per IP (std-only UDP to
//!    224.0.0.251:5353 with the QU bit, equivalent to an `mdns-sd` browse +
//!    resolve without the extra dependency), falling back to the OS resolver
//!    (`nslookup`, which answers mDNS on all three desktop platforms).
//! 2. DHCP leases: the local dnsmasq / ISC-dhcpd / macOS lease tables, when
//!    this host holds one.
//! 3. UPnP/SSDP: every responder's description `friendlyName`, keyed by the
//!    IP in its LOCATION URL (TVs, printers, routers).
//! 4. NetBIOS NBSTAT: UDP port 137 node-status query per IP (Windows hosts,
//!    printers, NAS boxes that answer nothing else).
//!
//! [`discover_all`] merges the four with precedence
//! mDNS > DHCP > NetBIOS > UPnP. Above that sit the user nickname (first)
//! and below it the bundled OUI vendor name, with an `Unknown-<MAC>`
//! fallback; see [`crate::devices::resolve_display_name`] for the full chain.
//! Pure parsers are exposed for tests; only `discover_*` touches the network.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::{IpAddr, UdpSocket};
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

/// How a hostname was discovered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HostnameSource {
    Mdns,
    Upnp,
    Dhcp,
    Netbios,
    /// Display name came from the bundled OUI vendor snapshot.
    Oui,
    /// Display name is a user nickname (MAC-keyed, persists across restart).
    Nickname,
    Manual,
    Unknown,
}

/// Hostname + provenance for one IP.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostnameEntry {
    pub ip: String,
    pub hostname: Option<String>,
    pub source: HostnameSource,
}

/// Reverse-resolve one IP via `nslookup` (available on Windows/macOS/Linux).
/// Returns the first plausible hostname, or None.
pub fn reverse_lookup(ip: &str) -> Option<String> {
    let out = Command::new("nslookup").arg(ip).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        let line = line.trim();
        // Windows: "Name:    laptop.local"; Unix: "1.1.168.192.in-addr.arpa\tname = laptop.local."
        if let Some(name) = line
            .strip_prefix("Name:")
            .or_else(|| line.strip_prefix("name ="))
        {
            let name = name.trim().trim_end_matches('.').to_string();
            if !name.is_empty() {
                return Some(name);
            }
        }
    }
    None
}

/// mDNS-flavoured discovery: reverse-lookup each IP; strip the `.local` /
/// `.lan` suffix handling is left to the UI. Pure function over an injected
/// resolver so tests don't touch the network.
pub fn discover_with<F>(ips: &[String], mut resolve: F) -> HashMap<String, HostnameEntry>
where
    F: FnMut(&str) -> Option<String>,
{
    ips.iter()
        .map(|ip| {
            let hostname = resolve(ip);
            let source = if hostname.is_some() {
                HostnameSource::Mdns
            } else {
                HostnameSource::Unknown
            };
            (
                ip.clone(),
                HostnameEntry {
                    ip: ip.clone(),
                    hostname,
                    source,
                },
            )
        })
        .collect()
}

// ---------------------------------------------------------------------------
// mDNS (std-only multicast DNS-SD browse/resolve)
// ---------------------------------------------------------------------------

const MDNS_ADDR: &str = "224.0.0.251:5353";

/// Reverse-map name for an IP: `*.in-addr.arpa` / `*.ip6.arpa`.
pub fn arpa_name(ip: &IpAddr) -> String {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            format!("{}.{}.{}.{}.in-addr.arpa", o[3], o[2], o[1], o[0])
        }
        IpAddr::V6(v6) => {
            let mut labels = Vec::with_capacity(32);
            for b in v6.octets().iter().rev() {
                labels.push(format!("{:x}", b & 0xf));
                labels.push(format!("{:x}", (b >> 4) & 0xf));
            }
            format!("{}.ip6.arpa", labels.join("."))
        }
    }
}

fn encode_name(name: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for label in name.trim_end_matches('.').split('.') {
        let bytes = label.as_bytes();
        let len = bytes.len().min(63);
        out.push(len as u8);
        out.extend_from_slice(&bytes[..len]);
    }
    out.push(0);
    out
}

/// Build an mDNS PTR query for `qname`. The QU bit (QCLASS 0x8001) asks for a
/// unicast reply, so the querier needs no privileged port: UDP 5353 is
/// usually owned by the OS responder.
pub fn build_ptr_query(qname: &str, txid: u16) -> Vec<u8> {
    let mut out = Vec::with_capacity(64);
    out.extend_from_slice(&txid.to_be_bytes());
    out.extend_from_slice(&[0x00, 0x00]); // flags: standard query
    out.extend_from_slice(&[0x00, 0x01]); // QDCOUNT = 1
    out.extend_from_slice(&[0x00, 0x00, 0x00, 0x00, 0x00, 0x00]); // AN/NS/AR
    out.extend_from_slice(&encode_name(qname));
    out.extend_from_slice(&12u16.to_be_bytes()); // QTYPE PTR
    out.extend_from_slice(&0x8001u16.to_be_bytes()); // QCLASS IN + QU
    out
}

/// Decode a (possibly compressed) domain name at `*pos`, advancing past it.
/// Returns None on truncation or pointer loops.
fn decode_name(buf: &[u8], pos: &mut usize) -> Option<String> {
    let mut labels = Vec::new();
    let mut jumped = false;
    let mut jump_back = 0usize;
    let mut steps = 0usize;
    loop {
        if steps > 64 || *pos >= buf.len() {
            return None;
        }
        steps += 1;
        let len = buf[*pos];
        if len & 0xC0 == 0xC0 {
            if *pos + 1 >= buf.len() {
                return None;
            }
            let ptr = (((len & 0x3F) as usize) << 8) | buf[*pos + 1] as usize;
            if ptr >= buf.len() {
                return None;
            }
            if !jumped {
                jump_back = *pos + 2;
            }
            *pos = ptr;
            jumped = true;
        } else if len == 0 {
            *pos += 1;
            break;
        } else {
            let len = len as usize;
            *pos += 1;
            if *pos + len > buf.len() {
                return None;
            }
            labels.push(String::from_utf8_lossy(&buf[*pos..*pos + len]).into_owned());
            *pos += len;
        }
    }
    if jumped {
        *pos = jump_back;
    }
    Some(labels.join("."))
}

/// Collect PTR targets for `want_name` from one mDNS response. The TXID is
/// deliberately ignored: multicast replies use TXID 0, so ownership is
/// checked by matching the answer name instead.
pub fn parse_mdns_ptr_response(resp: &[u8], want_name: &str) -> Vec<String> {
    let mut out = Vec::new();
    if resp.len() < 12 {
        return out;
    }
    let qd = u16::from_be_bytes([resp[4], resp[5]]) as usize;
    let an = u16::from_be_bytes([resp[6], resp[7]]) as usize;
    let ns = u16::from_be_bytes([resp[8], resp[9]]) as usize;
    let ar = u16::from_be_bytes([resp[10], resp[11]]) as usize;
    let mut pos = 12;
    for _ in 0..qd {
        if decode_name(resp, &mut pos).is_none() {
            return out;
        }
        if pos + 4 > resp.len() {
            return out;
        }
        pos += 4; // QTYPE + QCLASS
    }
    let want = want_name.trim_end_matches('.').to_lowercase();
    for _ in 0..(an + ns + ar) {
        let name = match decode_name(resp, &mut pos) {
            Some(n) => n,
            None => return out,
        };
        if pos + 10 > resp.len() {
            return out;
        }
        let rtype = u16::from_be_bytes([resp[pos], resp[pos + 1]]);
        let rdlen = u16::from_be_bytes([resp[pos + 8], resp[pos + 9]]) as usize;
        pos += 10;
        if pos + rdlen > resp.len() {
            return out;
        }
        if rtype == 12 && name.trim_end_matches('.').to_lowercase() == want {
            let mut rpos = pos;
            if let Some(target) = decode_name(resp, &mut rpos) {
                let target = target.trim_end_matches('.').to_string();
                if !target.is_empty() && !out.contains(&target) {
                    out.push(target);
                }
            }
        }
        pos += rdlen;
    }
    out
}

/// Query `qname` (a service like `_http._tcp.local` or an `*.arpa` name) over
/// mDNS multicast and collect every PTR target seen before `timeout`.
pub fn mdns_query_ptr(qname: &str, timeout: Duration) -> Vec<String> {
    use std::time::Instant;
    let mut found = Vec::new();
    let txid = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0x1234) as u16;
    let query = build_ptr_query(qname, txid);
    let Ok(sock) = UdpSocket::bind("0.0.0.0:0") else {
        return found;
    };
    let _ = sock.set_read_timeout(Some(Duration::from_millis(200)));
    let _ = sock.set_multicast_ttl_v4(255);
    if sock.send_to(&query, MDNS_ADDR).is_err() {
        return found;
    }
    let deadline = Instant::now() + timeout;
    let mut buf = [0u8; 2048];
    while Instant::now() < deadline {
        match sock.recv_from(&mut buf) {
            Ok((n, _)) => {
                for target in parse_mdns_ptr_response(&buf[..n], qname) {
                    if !found.contains(&target) {
                        found.push(target);
                    }
                }
            }
            Err(_) => continue,
        }
    }
    found
}

/// Reverse-resolve one IP via mDNS multicast (no OS resolver involved).
pub fn mdns_reverse_lookup(ip: &str, timeout: Duration) -> Option<String> {
    let addr: IpAddr = ip.parse().ok()?;
    mdns_query_ptr(&arpa_name(&addr), timeout)
        .into_iter()
        .next()
}

/// Discover hostnames for a list of IPs: mDNS multicast first, OS resolver
/// (`nslookup`) as fallback. Queries run in parallel so one slow host can't
/// stall the sweep; each host gets ~600 ms of multicast wait.
pub fn discover_mdns(ips: &[String]) -> HashMap<String, HostnameEntry> {
    let per_host = Duration::from_millis(600);
    std::thread::scope(|s| {
        let mut handles = Vec::with_capacity(ips.len());
        for ip in ips {
            handles.push((
                ip.clone(),
                s.spawn(|| mdns_reverse_lookup(ip, per_host).or_else(|| reverse_lookup(ip))),
            ));
        }
        handles
            .into_iter()
            .map(|(ip, h)| {
                let hostname = h.join().ok().flatten();
                let source = if hostname.is_some() {
                    HostnameSource::Mdns
                } else {
                    HostnameSource::Unknown
                };
                (
                    ip.clone(),
                    HostnameEntry {
                        ip,
                        hostname,
                        source,
                    },
                )
            })
            .collect()
    })
}

// ---------------------------------------------------------------------------
// UPnP / SSDP device names
// ---------------------------------------------------------------------------

/// First `<tag>…</tag>` body, tolerating attributes on the open tag.
fn xml_tag(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}");
    let start = xml.find(&open)? + open.len();
    let rest = &xml[start..];
    let body_start = rest.find('>')? + 1;
    let body = &rest[body_start..];
    let close = format!("</{tag}>");
    let end = body.find(&close)?;
    Some(body[..end].trim().to_string())
}

/// Best display name from a UPnP description document.
pub fn parse_device_name(desc_xml: &str) -> Option<String> {
    xml_tag(desc_xml, "friendlyName")
        .filter(|n| !n.is_empty())
        .or_else(|| xml_tag(desc_xml, "modelName").filter(|n| !n.is_empty()))
}

/// Host (IP or DNS name, no port) from an SSDP LOCATION URL.
pub fn location_ip(location: &str) -> Option<String> {
    let rest = location
        .strip_prefix("http://")
        .or_else(|| location.strip_prefix("https://"))?;
    let host = rest.split('/').next()?;
    let host = host.rsplit('@').next().unwrap_or(host); // strip userinfo
    if let Some(inner) = host.strip_prefix('[') {
        return inner.split(']').next().map(|s| s.to_string());
    }
    // A single colon is host:port; bare IPv6 holds several — keep it whole.
    if host.matches(':').count() == 1 {
        return host.split(':').next().map(|s| s.to_string());
    }
    if host.is_empty() {
        return None;
    }
    Some(host.to_string())
}

/// Pure step of UPnP discovery: LOCATION + description XML -> entry.
pub fn upnp_entry_for(location: &str, desc_xml: &str) -> Option<HostnameEntry> {
    let ip = location_ip(location)?;
    let hostname = parse_device_name(desc_xml)?;
    if hostname.is_empty() {
        return None;
    }
    Some(HostnameEntry {
        ip,
        hostname: Some(hostname),
        source: HostnameSource::Upnp,
    })
}

/// Discover UPnP hosts: SSDP M-SEARCH, then fetch each LOCATION description
/// and read its `friendlyName`. `gateway` is kept as an API hint for symmetry
/// with [`discover_dhcp_leases`]; discovery is LAN-multicast so it covers the
/// gateway and every other responder (TVs, printers, NAS). Empty on networks
/// with no SSDP answers (e.g. Starlink routers stay silent).
pub fn discover_upnp(_gateway: &IpAddr) -> HashMap<String, HostnameEntry> {
    let mut out = HashMap::new();
    let devices = crate::net::upnp::ssdp_discover(Duration::from_millis(2000));
    for dev in &devices {
        let Ok(desc) = crate::net::upnp::http_get(&dev.location, Duration::from_millis(800)) else {
            continue;
        };
        if let Some(entry) = upnp_entry_for(&dev.location, &desc) {
            out.entry(entry.ip.clone()).or_insert(entry);
        }
    }
    out
}

// ---------------------------------------------------------------------------
// DHCP lease tables
// ---------------------------------------------------------------------------

/// One parsed DHCP lease row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DhcpLease {
    pub ip: String,
    pub mac: Option<String>,
    pub hostname: Option<String>,
}

/// Parse dnsmasq leases (`<expiry> <mac> <ip> <hostname> [client-id]`).
/// A `*` hostname means "none".
pub fn parse_dnsmasq_leases(text: &str) -> Vec<DhcpLease> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 4 || !parts[1].contains(':') || parts[2].parse::<IpAddr>().is_err() {
            continue;
        }
        out.push(DhcpLease {
            ip: parts[2].to_string(),
            mac: Some(parts[1].to_lowercase()),
            hostname: (parts[3] != "*").then(|| parts[3].to_string()),
        });
    }
    out
}

/// Parse ISC dhcpd leases (`lease 192.168.1.5 { … hardware ethernet …;
/// client-hostname "…"; … }`). The file appends over time, so the last block
/// per IP wins.
pub fn parse_isc_dhcpd_leases(text: &str) -> Vec<DhcpLease> {
    let mut by_ip: HashMap<String, DhcpLease> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    for chunk in text.split("lease ") {
        let Some(brace) = chunk.find('{') else {
            continue;
        };
        let ip = chunk[..brace].trim();
        if ip.parse::<IpAddr>().is_err() {
            continue;
        }
        let Some(end) = chunk.find('}') else {
            continue;
        };
        let body = &chunk[brace + 1..end];
        let mut mac = None;
        let mut hostname = None;
        for stmt in body.split(';') {
            let stmt = stmt.trim();
            if let Some(rest) = stmt.strip_prefix("hardware ethernet") {
                mac = Some(rest.trim().to_lowercase());
            } else if let Some(rest) = stmt.strip_prefix("client-hostname") {
                hostname = Some(rest.trim().trim_matches('"').to_string());
            }
        }
        if !by_ip.contains_key(ip) {
            order.push(ip.to_string());
        }
        by_ip.insert(
            ip.to_string(),
            DhcpLease {
                ip: ip.to_string(),
                mac,
                hostname,
            },
        );
    }
    order
        .into_iter()
        .filter_map(|ip| by_ip.remove(&ip))
        .collect()
}

fn plist_string(dict: &str, key: &str) -> Option<String> {
    let needle = format!("<key>{key}</key>");
    let start = dict.find(&needle)? + needle.len();
    let rest = dict[start..].trim_start();
    let value = rest.strip_prefix("<string>")?.split("</string>").next()?;
    (!value.is_empty()).then(|| value.to_string())
}

/// Parse macOS `/var/db/dhcpd_leases` (XML plist of dicts with `ip_address`
/// and `name` keys). Best-effort string scan — no plist dependency.
pub fn parse_macos_dhcpd_leases(text: &str) -> Vec<DhcpLease> {
    let mut out = Vec::new();
    for dict in text.split("<dict>") {
        let end = dict.find("</dict>");
        let dict = &dict[..end.unwrap_or(dict.len())];
        let Some(ip) = plist_string(dict, "ip_address") else {
            continue;
        };
        if ip.parse::<IpAddr>().is_err() {
            continue;
        }
        out.push(DhcpLease {
            ip,
            mac: None,
            hostname: plist_string(dict, "name"),
        });
    }
    out
}

/// Lease-table locations this host might hold. Empty on typical clients —
/// only DHCP servers (or dnsmasq-style routers mirrored locally) have them.
pub fn dhcp_lease_paths() -> Vec<PathBuf> {
    // `mut` is used only by the macOS-only push below.
    #[allow(unused_mut)]
    let mut paths = vec![
        "/var/lib/misc/dnsmasq.leases",
        "/tmp/dnsmasq.leases",
        "/var/lib/dnsmasq/dnsmasq.leases",
        "/var/lib/dhcp/dhcpd.leases",
        "/var/lib/dhcp/dhcpd6.leases",
        "/var/db/dhcpd.leases",
    ];
    #[cfg(target_os = "macos")]
    paths.push("/var/db/dhcpd_leases");
    paths.into_iter().map(PathBuf::from).collect()
}

/// Parse one lease file in whichever of the three formats it holds.
pub fn parse_lease_file(text: &str) -> Vec<DhcpLease> {
    if text.contains("<dict>") && text.contains("ip_address") {
        return parse_macos_dhcpd_leases(text);
    }
    if text.contains("lease ") && text.contains('{') {
        return parse_isc_dhcpd_leases(text);
    }
    parse_dnsmasq_leases(text)
}

/// Discover DHCP leases from the local lease tables. `gateway` is the router
/// whose LAN the tables describe (kept for a future router-scrape seam; the
/// current source is local files only). Returns empty when this host holds no
/// lease table — the normal case for clients.
pub fn discover_dhcp_leases(_gateway: &IpAddr) -> HashMap<String, HostnameEntry> {
    let mut out = HashMap::new();
    for path in dhcp_lease_paths() {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        for lease in parse_lease_file(&text) {
            let Some(hostname) = lease.hostname else {
                continue;
            };
            out.entry(lease.ip.clone()).or_insert(HostnameEntry {
                ip: lease.ip,
                hostname: Some(hostname),
                source: HostnameSource::Dhcp,
            });
        }
    }
    out
}

// ---------------------------------------------------------------------------
// NetBIOS NBSTAT (UDP 137 node status)
// ---------------------------------------------------------------------------

/// NetBIOS name-service port.
pub const NETBIOS_PORT: u16 = 137;
/// NBSTAT question type.
const NBSTAT_QTYPE: u16 = 0x0021;

/// Encode one NetBIOS name (max 15 chars + 1 suffix byte) per RFC 1002 §4.2:
/// each byte becomes two ASCII bytes in `A`..`P` (high nibble + `A`, then
/// low nibble + `A`). Returns the 32 encoded bytes (no length prefix).
pub fn encode_nbname(name: &str, suffix: u8) -> [u8; 32] {
    let mut raw = [b' '; 16];
    let bytes = name.as_bytes();
    let n = bytes.len().min(15);
    raw[..n].copy_from_slice(&bytes[..n]);
    raw[15] = suffix;
    let mut out = [0u8; 32];
    for (i, b) in raw.iter().enumerate() {
        out[2 * i] = b'A' + (b >> 4);
        out[2 * i + 1] = b'A' + (b & 0x0F);
    }
    out
}

/// Build an NBSTAT query for the wildcard name `*` (node status of whoever
/// answers at `ip`). Header mirrors the mDNS query builder above.
pub fn build_nbstat_query(txid: u16) -> Vec<u8> {
    let mut out = Vec::with_capacity(50);
    out.extend_from_slice(&txid.to_be_bytes());
    out.extend_from_slice(&[0x00, 0x00]); // flags: query
    out.extend_from_slice(&[0x00, 0x01]); // QDCOUNT = 1
    out.extend_from_slice(&[0x00, 0x00, 0x00, 0x00, 0x00, 0x00]); // AN/NS/AR
    out.push(0x20); // length 32
    out.extend_from_slice(&encode_nbname("*", 0x00));
    out.push(0x00); // root
    out.extend_from_slice(&NBSTAT_QTYPE.to_be_bytes());
    out.extend_from_slice(&0x0001u16.to_be_bytes()); // QCLASS IN
    out
}

/// Decode the registered-name list from one NBSTAT response. Returns unique
/// non-empty names in registration order (the machine name is usually
/// first). Pure: TXID is checked by the caller when it matters.
pub fn parse_nbstat_names(resp: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    if resp.len() < 12 {
        return out;
    }
    let an = u16::from_be_bytes([resp[6], resp[7]]) as usize;
    if an == 0 {
        return out;
    }
    // Skip the question section: length-prefixed name + QTYPE + QCLASS.
    let mut pos = 12usize;
    if pos >= resp.len() || resp[pos] != 0x20 {
        // Compressed or unexpected question; scan for the first NBSTAT RR
        // by falling back to a linear search below.
    } else {
        pos += 1 + 0x20 + 1 + 4;
    }
    // Walk answer RRs. Question names in NBSTAT replies are usually a
    // compression pointer (2 bytes), otherwise a full encoded name.
    let mut scanned = 0usize;
    while scanned < an && pos + 10 <= resp.len() {
        if resp[pos] & 0xC0 == 0xC0 {
            pos += 2;
        } else if resp[pos] == 0x20 && pos + 1 + 0x20 + 1 <= resp.len() {
            pos += 1 + 0x20 + 1;
        } else {
            // Unknown label shape; give up rather than misparse.
            return out;
        }
        if pos + 10 > resp.len() {
            return out;
        }
        let rtype = u16::from_be_bytes([resp[pos], resp[pos + 1]]);
        let rdlen = u16::from_be_bytes([resp[pos + 8], resp[pos + 9]]) as usize;
        pos += 10;
        if pos + rdlen > resp.len() {
            return out;
        }
        if rtype == NBSTAT_QTYPE && rdlen >= 1 {
            let count = resp[pos] as usize;
            let mut rpos = pos + 1;
            for _ in 0..count {
                if rpos + 18 > pos + rdlen {
                    break;
                }
                let raw = &resp[rpos..rpos + 15];
                let name = String::from_utf8_lossy(raw)
                    .trim_end_matches([' ', '\0'])
                    .trim()
                    .to_string();
                if !name.is_empty() && !out.contains(&name) {
                    out.push(name);
                }
                rpos += 18;
            }
        }
        pos += rdlen;
        scanned += 1;
    }
    out
}

/// Query one IP for its NetBIOS node status. Single attempt, short timeout;
/// most hosts refuse or time out, which is a normal None.
pub fn nbstat_query(ip: &str, timeout: Duration) -> Option<String> {
    let target: IpAddr = ip.parse().ok()?;
    if target.is_loopback() {
        return None;
    }
    let txid = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0x4321) as u16;
    let query = build_nbstat_query(txid);
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    let _ = sock.set_read_timeout(Some(timeout));
    sock.send_to(&query, (target, NETBIOS_PORT)).ok()?;
    let mut buf = [0u8; 2048];
    let (n, _) = sock.recv_from(&mut buf).ok()?;
    if n < 12 || u16::from_be_bytes([buf[0], buf[1]]) != txid {
        return None;
    }
    parse_nbstat_names(&buf[..n]).into_iter().next()
}

/// Discover NetBIOS names for a list of IPs in parallel (~400 ms each).
pub fn discover_netbios(ips: &[String]) -> HashMap<String, HostnameEntry> {
    let per_host = Duration::from_millis(400);
    std::thread::scope(|s| {
        let mut handles = Vec::with_capacity(ips.len());
        for ip in ips {
            handles.push((ip.clone(), s.spawn(|| nbstat_query(ip, per_host))));
        }
        handles
            .into_iter()
            .map(|(ip, h)| {
                let hostname = h.join().ok().flatten();
                let source = if hostname.is_some() {
                    HostnameSource::Netbios
                } else {
                    HostnameSource::Unknown
                };
                (
                    ip.clone(),
                    HostnameEntry {
                        ip,
                        hostname,
                        source,
                    },
                )
            })
            .collect()
    })
}

// ---------------------------------------------------------------------------
// Merge
// ---------------------------------------------------------------------------

/// Merge per-source maps for `ips` with precedence mDNS > DHCP > UPnP.
/// Pure so tests can pin the precedence without network access.
pub fn merge_sources(
    ips: &[String],
    mdns: &HashMap<String, HostnameEntry>,
    dhcp: &HashMap<String, HostnameEntry>,
    upnp: &HashMap<String, HostnameEntry>,
) -> HashMap<String, HostnameEntry> {
    ips.iter()
        .map(|ip| {
            let entry = mdns
                .get(ip)
                .filter(|e| e.hostname.is_some())
                .or_else(|| dhcp.get(ip))
                .or_else(|| upnp.get(ip))
                .cloned()
                .unwrap_or(HostnameEntry {
                    ip: ip.clone(),
                    hostname: None,
                    source: HostnameSource::Unknown,
                });
            (ip.clone(), entry)
        })
        .collect()
}

/// Merge per-source maps for `ips` with the full network precedence
/// mDNS > DHCP > NetBIOS > UPnP. Pure so tests can pin the precedence
/// without network access.
pub fn merge_sources_full(
    ips: &[String],
    mdns: &HashMap<String, HostnameEntry>,
    dhcp: &HashMap<String, HostnameEntry>,
    netbios: &HashMap<String, HostnameEntry>,
    upnp: &HashMap<String, HostnameEntry>,
) -> HashMap<String, HostnameEntry> {
    ips.iter()
        .map(|ip| {
            let entry = mdns
                .get(ip)
                .filter(|e| e.hostname.is_some())
                .or_else(|| dhcp.get(ip).filter(|e| e.hostname.is_some()))
                .or_else(|| netbios.get(ip).filter(|e| e.hostname.is_some()))
                .or_else(|| upnp.get(ip).filter(|e| e.hostname.is_some()))
                .cloned()
                .unwrap_or(HostnameEntry {
                    ip: ip.clone(),
                    hostname: None,
                    source: HostnameSource::Unknown,
                });
            (ip.clone(), entry)
        })
        .collect()
}

/// Discover hostnames from every source (mDNS + DHCP leases + NetBIOS +
/// UPnP). SSDP silence dominates the runtime (~2 s) on quiet networks;
/// callers that tick often should cache the DHCP/UPnP legs (see
/// `commands.rs`) and call [`discover_mdns`] fresh.
pub fn discover_all(ips: &[String], gateway: &IpAddr) -> HashMap<String, HostnameEntry> {
    let mdns = discover_mdns(ips);
    let dhcp = discover_dhcp_leases(gateway);
    let netbios = discover_netbios(ips);
    let upnp = discover_upnp(gateway);
    merge_sources_full(ips, &mdns, &dhcp, &netbios, &upnp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discover_marks_source() {
        let ips = vec!["192.168.1.2".to_string(), "192.168.1.3".to_string()];
        let map = discover_with(&ips, |ip| {
            (ip == "192.168.1.2").then(|| "laptop.local".to_string())
        });
        assert_eq!(map["192.168.1.2"].source, HostnameSource::Mdns);
        assert_eq!(map["192.168.1.3"].source, HostnameSource::Unknown);
    }

    #[test]
    fn arpa_names() {
        let v4: IpAddr = "192.168.1.20".parse().unwrap();
        assert_eq!(arpa_name(&v4), "20.1.168.192.in-addr.arpa");
        let v6: IpAddr = "::1".parse().unwrap();
        assert_eq!(
            arpa_name(&v6),
            "1.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.ip6.arpa"
        );
    }

    #[test]
    fn ptr_query_shape() {
        let q = build_ptr_query("20.1.168.192.in-addr.arpa", 0xBEEF);
        // Header: txid + flags(0) + QDCOUNT(1).
        assert_eq!(&q[..6], &[0xBE, 0xEF, 0x00, 0x00, 0x00, 0x01]);
        // Tail: QTYPE PTR + QCLASS IN|QU.
        assert_eq!(&q[q.len() - 4..], &[0x00, 0x0C, 0x80, 0x01]);
        // QNAME starts with label-length 2 ("20").
        assert_eq!(q[12], 2);
        assert_eq!(&q[13..15], b"20");
    }

    /// Build a synthetic mDNS response (TXID 0, multicast style) with PTR
    /// answers for `qname`, owner names compressed as pointers to the question.
    fn build_ptr_response(qname: &str, targets: &[&str]) -> Vec<u8> {
        let mut out = vec![0x00, 0x00, 0x84, 0x00, 0x00, 0x01];
        out.extend_from_slice(&(targets.len() as u16).to_be_bytes());
        out.extend_from_slice(&[0x00, 0x00, 0x00, 0x00]);
        let qname_bytes = encode_name(qname);
        out.extend_from_slice(&qname_bytes);
        out.extend_from_slice(&[0x00, 0x0C, 0x00, 0x01]);
        for t in targets {
            out.extend_from_slice(&[0xC0, 0x0C]); // pointer to qname
            out.extend_from_slice(&[0x00, 0x0C, 0x00, 0x01]); // PTR IN
            out.extend_from_slice(&120u32.to_be_bytes()); // TTL
            let rdata = encode_name(t);
            out.extend_from_slice(&(rdata.len() as u16).to_be_bytes());
            out.extend_from_slice(&rdata);
        }
        out
    }

    #[test]
    fn ptr_response_parses_targets() {
        let qname = "20.1.168.192.in-addr.arpa";
        let resp = build_ptr_response(qname, &["laptop.local", "laptop.lan"]);
        let targets = parse_mdns_ptr_response(&resp, qname);
        assert_eq!(targets, vec!["laptop.local", "laptop.lan"]);
    }

    #[test]
    fn ptr_response_ignores_other_names_and_garbage() {
        let resp = build_ptr_response("20.1.168.192.in-addr.arpa", &["laptop.local"]);
        assert!(parse_mdns_ptr_response(&resp, "21.1.168.192.in-addr.arpa").is_empty());
        assert!(parse_mdns_ptr_response(&[], "x").is_empty());
        assert!(parse_mdns_ptr_response(&[0u8; 12], "x").is_empty());
        // Truncated answer section.
        assert!(
            parse_mdns_ptr_response(&resp[..resp.len() - 3], "20.1.168.192.in-addr.arpa")
                .is_empty()
        );
    }

    #[test]
    fn decode_name_handles_pointers_and_loops() {
        // "a.local" at offset 12, pointer loop at 20 -> 21 -> 20.
        let mut buf = vec![0u8; 12];
        buf.extend_from_slice(&[1, b'a', 5, b'l', b'o', b'c', b'a', b'l', 0]);
        let mut pos = 12;
        assert_eq!(decode_name(&buf, &mut pos).as_deref(), Some("a.local"));
        buf.extend_from_slice(&[0xC0, 0x0C]);
        let mut pos = 21;
        assert_eq!(decode_name(&buf, &mut pos).as_deref(), Some("a.local"));
        buf.extend_from_slice(&[0xC0, 0x16, 0xC0, 0x15]);
        let mut pos = 23;
        assert_eq!(decode_name(&buf, &mut pos), None);
    }

    #[test]
    fn upnp_parsers() {
        let desc = r#"<?xml version="1.0"?><root><device>
            <friendlyName>Living Room TV</friendlyName>
            <modelName>TV-Model</modelName></device></root>"#;
        assert_eq!(parse_device_name(desc).as_deref(), Some("Living Room TV"));
        assert_eq!(
            parse_device_name("<root><modelName>Only Model</modelName></root>").as_deref(),
            Some("Only Model")
        );
        assert_eq!(parse_device_name("<root></root>"), None);
        // Attributes on the open tag are tolerated.
        assert_eq!(
            parse_device_name(r#"<root><friendlyName xml:lang="en">Hi</friendlyName></root>"#)
                .as_deref(),
            Some("Hi")
        );
        assert_eq!(
            location_ip("http://192.168.1.10:5000/rootDesc.xml").as_deref(),
            Some("192.168.1.10")
        );
        assert_eq!(
            location_ip("http://printer.local/desc.xml").as_deref(),
            Some("printer.local")
        );
        assert_eq!(
            location_ip("http://[fe80::1]:5000/d.xml").as_deref(),
            Some("fe80::1")
        );
        assert_eq!(location_ip("not a url"), None);
        let entry = upnp_entry_for("http://192.168.1.10:5000/d.xml", desc).unwrap();
        assert_eq!(entry.ip, "192.168.1.10");
        assert_eq!(entry.hostname.as_deref(), Some("Living Room TV"));
        assert_eq!(entry.source, HostnameSource::Upnp);
        assert!(upnp_entry_for("http://h/d.xml", "<root></root>").is_none());
    }

    #[test]
    fn dnsmasq_parses() {
        let text = "# comment\n1700000000 aa:bb:cc:11:22:33 192.168.1.20 laptop\n\
             1700000001 11:22:33:44:55:66 192.168.1.21 *\nmalformed line\n";
        let leases = parse_dnsmasq_leases(text);
        assert_eq!(leases.len(), 2);
        assert_eq!(leases[0].ip, "192.168.1.20");
        assert_eq!(leases[0].hostname.as_deref(), Some("laptop"));
        assert_eq!(leases[1].hostname, None);
    }

    const ISC_SAMPLE: &str = r#"lease 192.168.1.20 {
  starts 5 2026/12/18 10:00:00;
  hardware ethernet aa:bb:cc:11:22:33;
  client-hostname "phone";
}
lease 192.168.1.20 {
  starts 5 2026/12/18 11:00:00;
  hardware ethernet aa:bb:cc:11:22:33;
  client-hostname "phone-new";
}
lease 192.168.1.22 {
  hardware ethernet 00:11:22:33:44:55;
}
"#;

    #[test]
    fn isc_last_block_wins() {
        let leases = parse_isc_dhcpd_leases(ISC_SAMPLE);
        assert_eq!(leases.len(), 2);
        let first = leases.iter().find(|l| l.ip == "192.168.1.20").unwrap();
        assert_eq!(first.hostname.as_deref(), Some("phone-new"));
        assert_eq!(first.mac.as_deref(), Some("aa:bb:cc:11:22:33"));
        let second = leases.iter().find(|l| l.ip == "192.168.1.22").unwrap();
        assert_eq!(second.hostname, None);
    }

    const MACOS_SAMPLE: &str = r#"<?xml version="1.0"?><plist><array><dict>
        <key>ip_address</key><string>192.168.2.2</string>
        <key>name</key><string>kid-ipad</string>
        </dict><dict>
        <key>ip_address</key><string>192.168.2.3</string>
        </dict></array></plist>"#;

    #[test]
    fn macos_plist_parses() {
        let leases = parse_macos_dhcpd_leases(MACOS_SAMPLE);
        assert_eq!(leases.len(), 2);
        assert_eq!(leases[0].hostname.as_deref(), Some("kid-ipad"));
        assert_eq!(leases[1].hostname, None);
    }

    #[test]
    fn lease_file_dispatch() {
        assert_eq!(parse_lease_file("").len(), 0);
        assert_eq!(parse_lease_file(ISC_SAMPLE).len(), 2);
        assert_eq!(parse_lease_file(MACOS_SAMPLE).len(), 2);
        assert_eq!(
            parse_lease_file("1 aa:bb:cc:dd:ee:ff 10.0.0.2 box\n").len(),
            1
        );
    }

    fn entry(ip: &str, host: &str, source: HostnameSource) -> HostnameEntry {
        HostnameEntry {
            ip: ip.to_string(),
            hostname: Some(host.to_string()),
            source,
        }
    }

    #[test]
    fn merge_precedence_is_mdns_dhcp_upnp() {
        let ips = vec![
            "10.0.0.2".to_string(),
            "10.0.0.3".to_string(),
            "10.0.0.4".to_string(),
        ];
        let mdns: HashMap<_, _> = [(
            "10.0.0.2".to_string(),
            entry("10.0.0.2", "m", HostnameSource::Mdns),
        )]
        .into_iter()
        .collect();
        let dhcp: HashMap<_, _> = [
            (
                "10.0.0.2".to_string(),
                entry("10.0.0.2", "d", HostnameSource::Dhcp),
            ),
            (
                "10.0.0.3".to_string(),
                entry("10.0.0.3", "d", HostnameSource::Dhcp),
            ),
        ]
        .into_iter()
        .collect();
        let upnp: HashMap<_, _> = [
            (
                "10.0.0.2".to_string(),
                entry("10.0.0.2", "u", HostnameSource::Upnp),
            ),
            (
                "10.0.0.3".to_string(),
                entry("10.0.0.3", "u", HostnameSource::Upnp),
            ),
            (
                "10.0.0.4".to_string(),
                entry("10.0.0.4", "u", HostnameSource::Upnp),
            ),
        ]
        .into_iter()
        .collect();
        let merged = merge_sources(&ips, &mdns, &dhcp, &upnp);
        assert_eq!(merged["10.0.0.2"].hostname.as_deref(), Some("m"));
        assert_eq!(merged["10.0.0.3"].hostname.as_deref(), Some("d"));
        assert_eq!(merged["10.0.0.4"].hostname.as_deref(), Some("u"));
        // Unknown IP not in any map → Unknown entry.
        let merged = merge_sources(&["10.0.0.9".to_string()], &mdns, &dhcp, &upnp);
        assert_eq!(merged["10.0.0.9"].source, HostnameSource::Unknown);
    }

    #[test]
    fn dhcp_discovery_returns_valid_shapes() {
        // Live call: must not panic; on clients it is usually empty.
        let gw: IpAddr = "192.168.1.1".parse().unwrap();
        for entry in discover_dhcp_leases(&gw).values() {
            assert_eq!(entry.source, HostnameSource::Dhcp);
            assert!(entry.hostname.is_some());
        }
    }

    #[test]
    fn nbname_encoding_matches_rfc1002() {
        // '*' (0x2A) -> 'C','K'; padding spaces (0x20) -> 'C','A'.
        let enc = encode_nbname("*", 0x00);
        assert_eq!(&enc[..2], b"CK");
        assert_eq!(&enc[2..4], b"CA");
        assert_eq!(&enc[30..32], b"AA"); // suffix 0x00 -> 'A','A'
        let enc = encode_nbname("AB", 0x20);
        assert_eq!(&enc[..4], b"EBEC"); // 0x41->EB, 0x42->EC
    }

    #[test]
    fn nbstat_query_shape() {
        let q = build_nbstat_query(0x1234);
        assert_eq!(&q[..6], &[0x12, 0x34, 0x00, 0x00, 0x00, 0x01]);
        assert_eq!(q[12], 0x20);
        assert_eq!(&q[13..15], b"CK"); // '*' encoded
        let tail = &q[q.len() - 4..];
        assert_eq!(tail, &[0x00, 0x21, 0x00, 0x01]); // NBSTAT + IN
    }

    /// Synthetic NBSTAT reply: question echo + one NBSTAT RR whose RDATA
    /// registers `names` (18 bytes each: 15-char name + suffix + flags).
    fn build_nbstat_response(txid: u16, names: &[&str]) -> Vec<u8> {
        let mut out = vec![(txid >> 8) as u8, txid as u8, 0x84, 0x00, 0x00, 0x01];
        out.extend_from_slice(&[0x00, 0x01, 0x00, 0x00, 0x00, 0x00]);
        out.push(0x20);
        out.extend_from_slice(&encode_nbname("*", 0x00));
        out.push(0x00);
        out.extend_from_slice(&[0x00, 0x21, 0x00, 0x01]);
        out.extend_from_slice(&[0xC0, 0x0C]); // pointer to question name
        out.extend_from_slice(&[0x00, 0x21, 0x00, 0x01]); // NBSTAT IN
        out.extend_from_slice(&60u32.to_be_bytes()); // TTL
        let mut rdata = vec![names.len() as u8];
        for n in names {
            let mut rec = [b' '; 15];
            let bytes = n.as_bytes();
            rec[..bytes.len().min(15)].copy_from_slice(&bytes[..bytes.len().min(15)]);
            rdata.extend_from_slice(&rec);
            rdata.extend_from_slice(&[0x00, 0x04, 0x00]); // suffix + flags
        }
        rdata.extend_from_slice(&[0u8; 6]); // unit id
        out.extend_from_slice(&(rdata.len() as u16).to_be_bytes());
        out.extend_from_slice(&rdata);
        out
    }

    #[test]
    fn nbstat_response_parses_names() {
        let resp = build_nbstat_response(0x1234, &["DESKTOP-7X2A", "WORKGROUP"]);
        assert_eq!(
            parse_nbstat_names(&resp),
            vec!["DESKTOP-7X2A", "WORKGROUP"]
        );
    }

    #[test]
    fn nbstat_response_rejects_garbage() {
        assert!(parse_nbstat_names(&[]).is_empty());
        assert!(parse_nbstat_names(&[0u8; 12]).is_empty());
        let resp = build_nbstat_response(0x1234, &["HOST"]);
        assert!(parse_nbstat_names(&resp[..resp.len() - 5]).is_empty());
        // No answers.
        let mut no_an = resp.clone();
        no_an[6] = 0;
        no_an[7] = 0;
        assert!(parse_nbstat_names(&no_an).is_empty());
    }

    #[test]
    fn nbstat_query_rejects_bad_input() {
        // Loopback and unparsable IPs never send a packet.
        assert_eq!(
            nbstat_query("127.0.0.1", Duration::from_millis(10)),
            None
        );
        assert_eq!(
            nbstat_query("not-an-ip", Duration::from_millis(10)),
            None
        );
    }

    #[test]
    fn merge_full_precedence_is_mdns_dhcp_netbios_upnp() {
        let ips = vec![
            "10.0.0.2".to_string(),
            "10.0.0.3".to_string(),
            "10.0.0.4".to_string(),
            "10.0.0.5".to_string(),
        ];
        let one = |ip: &str, host: &str, s: HostnameSource| {
            (ip.to_string(), entry(ip, host, s))
        };
        let mdns: HashMap<_, _> = [one("10.0.0.2", "m", HostnameSource::Mdns)]
            .into_iter()
            .collect();
        let dhcp: HashMap<_, _> = [
            one("10.0.0.2", "d", HostnameSource::Dhcp),
            one("10.0.0.3", "d", HostnameSource::Dhcp),
        ]
        .into_iter()
        .collect();
        let netbios: HashMap<_, _> = [
            one("10.0.0.2", "n", HostnameSource::Netbios),
            one("10.0.0.3", "n", HostnameSource::Netbios),
            one("10.0.0.4", "n", HostnameSource::Netbios),
        ]
        .into_iter()
        .collect();
        let upnp: HashMap<_, _> = [
            one("10.0.0.2", "u", HostnameSource::Upnp),
            one("10.0.0.3", "u", HostnameSource::Upnp),
            one("10.0.0.4", "u", HostnameSource::Upnp),
            one("10.0.0.5", "u", HostnameSource::Upnp),
        ]
        .into_iter()
        .collect();
        let merged = merge_sources_full(&ips, &mdns, &dhcp, &netbios, &upnp);
        assert_eq!(merged["10.0.0.2"].hostname.as_deref(), Some("m"));
        assert_eq!(merged["10.0.0.3"].hostname.as_deref(), Some("d"));
        assert_eq!(merged["10.0.0.4"].hostname.as_deref(), Some("n"));
        assert_eq!(merged["10.0.0.5"].hostname.as_deref(), Some("u"));
        assert_eq!(merged["10.0.0.4"].source, HostnameSource::Netbios);
    }
}
