//! Minimal protobuf encode/decode plus the Starlink `SpaceX.API.Device`
//! schema subset WhoUsedMyData needs. No `prost`: requests are tiny and
//! responses are parsed with a small wire-format walker.
//!
//! Field numbers below come from the dish's own gRPC reflection
//! FileDescriptorSet (dumped 2026-12-18 from 192.168.100.1:9200,
//! api_version 45), cross-checked against observed request bytes:
//! `get_status` encodes as `e2 3e 00` (field 1004) and `wifi_get_clients`
//! as `d2 bb 01 00` (field 3002).

use crate::rates::InterfaceCounters;

/// gRPC path for every Starlink device call.
pub const DEVICE_HANDLE_PATH: &str = "/SpaceX.API.Device.Device/Handle";

/// `Request` fields (empty request messages, so value is always zero-len).
pub const REQ_GET_STATUS: u32 = 1004;
pub const REQ_WIFI_GET_CLIENTS: u32 = 3002;

/// `Response` fields.
pub const RESP_API_VERSION: u32 = 3;
pub const RESP_DISH_GET_STATUS: u32 = 2004;
pub const RESP_WIFI_GET_CLIENTS: u32 = 3002;

/// `DishGetStatusResponse` float fields (whole-link, NOT per-device).
pub const DISH_DOWNLINK_BPS: u32 = 1007;
pub const DISH_UPLINK_BPS: u32 = 1008;

/// `WifiGetClientsResponse.clients` (repeated `WifiClient`).
pub const WC_CLIENTS: u32 = 1;
/// `WifiClient` identity fields.
pub const WC_NAME: u32 = 1;
pub const WC_MAC: u32 = 2;
pub const WC_IP: u32 = 3;
/// `WifiClient` stats sub-messages + validity gates.
pub const WC_RX_STATS: u32 = 5;
pub const WC_TX_STATS: u32 = 6;
pub const WC_RX_VALID: u32 = 60;
pub const WC_TX_VALID: u32 = 61;
/// Coarse MB totals (too coarse for 1 s rates; surfaced for context only).
pub const WC_UPLOAD_MB: u32 = 54;
pub const WC_DOWNLOAD_MB: u32 = 55;
/// `RxStats.bytes` / `TxStats.bytes` (uint64, field 1 in both).
pub const STATS_BYTES: u32 = 1;

const WIRE_VARINT: u32 = 0;
const WIRE_FIXED64: u32 = 1;
const WIRE_LEN: u32 = 2;
const WIRE_FIXED32: u32 = 5;

pub fn encode_varint(mut v: u64) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let mut b = (v & 0x7f) as u8;
        v >>= 7;
        if v != 0 {
            b |= 0x80;
        }
        out.push(b);
        if v == 0 {
            break;
        }
    }
    out
}

pub fn encode_tag(field: u32, wire: u32) -> Vec<u8> {
    encode_varint(((field << 3) | wire) as u64)
}

pub fn encode_varint_field(field: u32, v: u64) -> Vec<u8> {
    let mut out = encode_tag(field, WIRE_VARINT);
    out.extend(encode_varint(v));
    out
}

pub fn encode_f32_field(field: u32, v: f32) -> Vec<u8> {
    let mut out = encode_tag(field, WIRE_FIXED32);
    out.extend_from_slice(&v.to_le_bytes());
    out
}

pub fn encode_len_field(field: u32, bytes: &[u8]) -> Vec<u8> {
    let mut out = encode_tag(field, WIRE_LEN);
    out.extend(encode_varint(bytes.len() as u64));
    out.extend_from_slice(bytes);
    out
}

/// Build `Request { <field>: {} }` for empty Starlink request messages.
pub fn handle_request(field: u32) -> Vec<u8> {
    let mut out = encode_tag(field, WIRE_LEN);
    out.push(0x00);
    out
}

/// One decoded protobuf field.
#[derive(Debug, Clone, PartialEq)]
pub enum FieldValue {
    Varint(u64),
    Fixed64(u64),
    Bytes(Vec<u8>),
    Fixed32(u32),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub number: u32,
    pub value: FieldValue,
}

fn decode_varint_at(buf: &[u8], mut pos: usize) -> Result<(u64, usize), String> {
    let mut value: u64 = 0;
    let mut shift = 0u32;
    loop {
        if pos >= buf.len() {
            return Err("truncated varint".to_string());
        }
        let b = buf[pos] as u64;
        pos += 1;
        if shift < 64 {
            value |= (b & 0x7f) << shift;
        } else if b & 0x7f != 0 {
            return Err("varint overflow".to_string());
        }
        if b & 0x80 == 0 {
            return Ok((value, pos));
        }
        shift += 7;
        if shift > 70 {
            return Err("varint overflow".to_string());
        }
    }
}

/// Walk a protobuf message into fields. Unknown fields are kept (callers
/// pick what they need); groups are rejected (the Starlink schema has none).
pub fn parse_message(buf: &[u8]) -> Result<Vec<Field>, String> {
    let mut fields = Vec::new();
    let mut pos = 0;
    while pos < buf.len() {
        let (key, next) = decode_varint_at(buf, pos)?;
        pos = next;
        let number = (key >> 3) as u32;
        let wire = (key & 0x07) as u32;
        match wire {
            WIRE_VARINT => {
                let (v, next) = decode_varint_at(buf, pos)?;
                pos = next;
                fields.push(Field {
                    number,
                    value: FieldValue::Varint(v),
                });
            }
            WIRE_FIXED64 => {
                if pos + 8 > buf.len() {
                    return Err("truncated fixed64".to_string());
                }
                let v = u64::from_le_bytes(buf[pos..pos + 8].try_into().unwrap());
                pos += 8;
                fields.push(Field {
                    number,
                    value: FieldValue::Fixed64(v),
                });
            }
            WIRE_LEN => {
                let (len, next) = decode_varint_at(buf, pos)?;
                pos = next;
                let len = len as usize;
                if pos + len > buf.len() {
                    return Err("truncated length-delimited field".to_string());
                }
                fields.push(Field {
                    number,
                    value: FieldValue::Bytes(buf[pos..pos + len].to_vec()),
                });
                pos += len;
            }
            WIRE_FIXED32 => {
                if pos + 4 > buf.len() {
                    return Err("truncated fixed32".to_string());
                }
                let v = u32::from_le_bytes(buf[pos..pos + 4].try_into().unwrap());
                pos += 4;
                fields.push(Field {
                    number,
                    value: FieldValue::Fixed32(v),
                });
            }
            _ => return Err(format!("unsupported wire type {wire}")),
        }
    }
    Ok(fields)
}

pub fn find_varint(fields: &[Field], number: u32) -> Option<u64> {
    fields
        .iter()
        .find_map(|f| match (&f.value, f.number == number) {
            (FieldValue::Varint(v), true) => Some(*v),
            _ => None,
        })
}

pub fn find_f32(fields: &[Field], number: u32) -> Option<f32> {
    fields
        .iter()
        .find_map(|f| match (&f.value, f.number == number) {
            (FieldValue::Fixed32(v), true) => Some(f32::from_bits(*v)),
            _ => None,
        })
}

pub fn find_bytes(fields: &[Field], number: u32) -> Option<&[u8]> {
    fields
        .iter()
        .find_map(|f| match (&f.value, f.number == number) {
            (FieldValue::Bytes(b), true) => Some(b.as_slice()),
            _ => None,
        })
}

pub fn find_all_bytes(fields: &[Field], number: u32) -> Vec<&[u8]> {
    fields
        .iter()
        .filter_map(|f| match (&f.value, f.number == number) {
            (FieldValue::Bytes(b), true) => Some(b.as_slice()),
            _ => None,
        })
        .collect()
}

fn find_string(fields: &[Field], number: u32) -> Option<String> {
    find_bytes(fields, number).map(|b| String::from_utf8_lossy(b).into_owned())
}

/// Whole-link status from the dish (aggregate; never attributed per-device).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LinkStatus {
    pub api_version: u64,
    pub down_bps: f32,
    pub up_bps: f32,
}

/// Extract the peer's `api_version` from any `Response` body. Used for
/// diagnostics (dish vs router capability checks); `None` on garbage.
pub fn api_version(body: &[u8]) -> Option<u64> {
    let fields = parse_message(body).ok()?;
    find_varint(&fields, RESP_API_VERSION)
}

/// Extract aggregate link throughput from a `Response` body.
pub fn extract_link_status(body: &[u8]) -> Option<LinkStatus> {
    let fields = parse_message(body).ok()?;
    let api_version = find_varint(&fields, RESP_API_VERSION)?;
    let status_bytes = find_bytes(&fields, RESP_DISH_GET_STATUS)?;
    let status = parse_message(status_bytes).ok()?;
    Some(LinkStatus {
        api_version,
        down_bps: find_f32(&status, DISH_DOWNLINK_BPS)?,
        up_bps: find_f32(&status, DISH_UPLINK_BPS)?,
    })
}

/// One Wi-Fi client as reported by the ROUTER's `wifi_get_clients`.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct WifiClientStats {
    pub mac: String,
    pub ip: String,
    pub name: String,
    /// AP-side counters: bytes the AP received FROM / transmitted TO the
    /// client. `Some` only when the matching `*_valid` flag is true.
    pub rx_bytes: Option<u64>,
    pub tx_bytes: Option<u64>,
    pub upload_mb: Option<u32>,
    pub download_mb: Option<u32>,
}

fn stats_bytes(client: &[Field], stats_field: u32, valid_field: u32) -> Option<u64> {
    if find_varint(client, valid_field) != Some(1) {
        return None;
    }
    let stats = parse_message(find_bytes(client, stats_field)?).ok()?;
    find_varint(&stats, STATS_BYTES)
}

/// Extract the client list from a `Response` body. Clients without a MAC
/// are dropped (MAC is the join key into the device table).
pub fn extract_wifi_clients(body: &[u8]) -> Vec<WifiClientStats> {
    let mut out = Vec::new();
    let Ok(fields) = parse_message(body) else {
        return out;
    };
    let Some(list_bytes) = find_bytes(&fields, RESP_WIFI_GET_CLIENTS) else {
        return out;
    };
    let Ok(list) = parse_message(list_bytes) else {
        return out;
    };
    for raw in find_all_bytes(&list, WC_CLIENTS) {
        let Ok(client) = parse_message(raw) else {
            continue;
        };
        let Some(mac) = find_string(&client, WC_MAC) else {
            continue;
        };
        if mac.is_empty() {
            continue;
        }
        out.push(WifiClientStats {
            mac: mac.to_lowercase(),
            ip: find_string(&client, WC_IP).unwrap_or_default(),
            name: find_string(&client, WC_NAME).unwrap_or_default(),
            rx_bytes: stats_bytes(&client, WC_RX_STATS, WC_RX_VALID),
            tx_bytes: stats_bytes(&client, WC_TX_STATS, WC_TX_VALID),
            upload_mb: find_varint(&client, WC_UPLOAD_MB).map(|v| v as u32),
            download_mb: find_varint(&client, WC_DOWNLOAD_MB).map(|v| v as u32),
        });
    }
    out
}

/// Per-device cumulative counters from one client entry, or `None` when the
/// router did not report valid byte counters for it.
///
/// Direction follows the AP-side convention: the AP's `tx_stats` (bytes the
/// AP transmitted TO the client) is the client's download, and `rx_stats`
/// is the client's upload. Both must be valid; a half-valid entry stays
/// `None` so the device keeps `estimated=true` instead of showing a
/// half-measured rate.
pub fn client_counters(client: &WifiClientStats) -> Option<InterfaceCounters> {
    Some(InterfaceCounters {
        rx_bytes: client.tx_bytes?,
        tx_bytes: client.rx_bytes?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client_fixture(mac: &str, ip: &str, rx: Option<u64>, tx: Option<u64>) -> Vec<u8> {
        let mut c = encode_len_field(WC_NAME, b"Phone");
        c.extend(encode_len_field(WC_MAC, mac.as_bytes()));
        c.extend(encode_len_field(WC_IP, ip.as_bytes()));
        if let Some(rx) = rx {
            c.extend(encode_len_field(
                WC_RX_STATS,
                &encode_varint_field(STATS_BYTES, rx),
            ));
            c.extend(encode_varint_field(WC_RX_VALID, 1));
        }
        if let Some(tx) = tx {
            c.extend(encode_len_field(
                WC_TX_STATS,
                &encode_varint_field(STATS_BYTES, tx),
            ));
            c.extend(encode_varint_field(WC_TX_VALID, 1));
        }
        c.extend(encode_varint_field(WC_DOWNLOAD_MB, 12));
        c
    }

    #[test]
    fn handle_request_matches_observed_bytes() {
        // Captured from the reflection client against the real dish.
        assert_eq!(handle_request(REQ_GET_STATUS), vec![0xe2, 0x3e, 0x00]);
        assert_eq!(
            handle_request(REQ_WIFI_GET_CLIENTS),
            vec![0xd2, 0xbb, 0x01, 0x00]
        );
    }

    #[test]
    fn walker_round_trips_nested() {
        let mut inner = encode_varint_field(1, 300);
        inner.extend(encode_f32_field(2, 1.5));
        let mut outer = encode_varint_field(3, 45);
        outer.extend(encode_len_field(2004, &inner));
        let fields = parse_message(&outer).unwrap();
        assert_eq!(find_varint(&fields, 3), Some(45));
        let nested = parse_message(find_bytes(&fields, 2004).unwrap()).unwrap();
        assert_eq!(find_varint(&nested, 1), Some(300));
        assert_eq!(find_f32(&nested, 2), Some(1.5));
    }

    #[test]
    fn walker_rejects_truncated() {
        assert!(parse_message(&[0x08]).is_err()); // tag without value
        assert!(parse_message(&[0x12, 0x05, 0x01]).is_err()); // short LEN
        assert!(parse_message(&[0x1d, 0x01, 0x02]).is_err()); // short fixed32
    }

    #[test]
    fn extracts_link_status() {
        // Mirrors the observed dish values (5.72 / 6.16 Mbps aggregate).
        let mut status = encode_f32_field(DISH_DOWNLINK_BPS, 5_720_603.0);
        status.extend(encode_f32_field(DISH_UPLINK_BPS, 6_156_189.5));
        let mut body = encode_varint_field(RESP_API_VERSION, 45);
        body.extend(encode_len_field(RESP_DISH_GET_STATUS, &status));
        let link = extract_link_status(&body).unwrap();
        assert_eq!(link.api_version, 45);
        assert_eq!(link.down_bps, 5_720_603.0);
        assert_eq!(link.up_bps, 6_156_189.5);
        // Missing status block: no link data, not a guess.
        assert!(extract_link_status(&[0x18, 0x2d]).is_none());
    }

    #[test]
    fn extracts_wifi_clients() {
        let c1 = client_fixture("AA:BB:CC:DD:EE:01", "192.168.1.20", Some(1000), Some(9000));
        let c2 = client_fixture("aa:bb:cc:dd:ee:02", "192.168.1.21", None, Some(50));
        let mut list = encode_len_field(WC_CLIENTS, &c1);
        list.extend(encode_len_field(WC_CLIENTS, &c2));
        // MAC-less entry is dropped.
        list.extend(encode_len_field(
            WC_CLIENTS,
            &encode_len_field(WC_IP, b"1.2.3.4"),
        ));
        let body = encode_len_field(RESP_WIFI_GET_CLIENTS, &list);
        let clients = extract_wifi_clients(&body);
        assert_eq!(clients.len(), 2);
        assert_eq!(clients[0].mac, "aa:bb:cc:dd:ee:01");
        assert_eq!(clients[0].ip, "192.168.1.20");
        assert_eq!(clients[0].rx_bytes, Some(1000));
        assert_eq!(clients[0].tx_bytes, Some(9000));
        assert_eq!(clients[0].download_mb, Some(12));
        // Second client lacks valid rx stats.
        assert_eq!(clients[1].rx_bytes, None);
    }

    #[test]
    fn counters_need_both_directions() {
        let full = WifiClientStats {
            rx_bytes: Some(100),
            tx_bytes: Some(800),
            ..Default::default()
        };
        // AP tx -> client download (rx), AP rx -> client upload (tx).
        assert_eq!(
            client_counters(&full),
            Some(InterfaceCounters {
                rx_bytes: 800,
                tx_bytes: 100
            })
        );
        let half = WifiClientStats {
            rx_bytes: None,
            tx_bytes: Some(800),
            ..Default::default()
        };
        assert_eq!(client_counters(&half), None);
    }

    #[test]
    fn api_version_extracts_or_none() {
        let body = encode_varint_field(RESP_API_VERSION, 45);
        assert_eq!(api_version(&body), Some(45));
        assert_eq!(api_version(&[]), None);
        assert_eq!(api_version(&[0xff, 0xff, 0xff]), None);
    }

    #[test]
    fn garbage_response_yields_no_clients() {
        assert!(extract_wifi_clients(&[]).is_empty());
        assert!(extract_wifi_clients(&[0xff, 0xff, 0xff]).is_empty());
    }
}
