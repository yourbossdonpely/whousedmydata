//! UPnP IGD discovery + WAN byte counters (aggregate, informational only).
//!
//! UPnP's `WANCommonInterfaceConfig` exposes whole-uplink totals
//! (`GetTotalBytesSent/Received`) and no per-host counters, so this module
//! can only corroborate link totals — it can never mark a device measured.
//! Silence is the common case on Starlink routers (no SSDP replies at all).

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::{ToSocketAddrs, UdpSocket};
use std::time::{Duration, Instant};

/// One SSDP reply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SsdpDevice {
    pub location: String,
    pub server: String,
    pub st: String,
    pub usn: String,
}

/// Parse an SSDP response / NOTIFY into lowercase-keyed headers.
pub fn parse_ssdp_headers(msg: &str) -> HashMap<String, String> {
    let mut headers = HashMap::new();
    for line in msg.lines().skip(1) {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_lowercase(), v.trim().to_string());
        }
    }
    headers
}

/// Build an [`SsdpDevice`] from a raw SSDP reply. `None` when LOCATION is
/// missing (unusable without the description URL).
pub fn parse_ssdp_response(msg: &str) -> Option<SsdpDevice> {
    let headers = parse_ssdp_headers(msg);
    Some(SsdpDevice {
        location: headers.get("location")?.clone(),
        server: headers.get("server").cloned().unwrap_or_default(),
        st: headers.get("st").cloned().unwrap_or_default(),
        usn: headers.get("usn").cloned().unwrap_or_default(),
    })
}

const SSDP_ADDR: &str = "239.255.255.250:1900";

/// M-SEARCH for `upnp:rootdevice`, collecting replies until `timeout`.
pub fn ssdp_discover(timeout: Duration) -> Vec<SsdpDevice> {
    let mut found = Vec::new();
    let Ok(sock) = UdpSocket::bind("0.0.0.0:0") else {
        return found;
    };
    let _ = sock.set_read_timeout(Some(Duration::from_millis(500)));
    let query = "M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\n\
        MAN: \"ns:01\"; ns=01\r\nMX: 2\r\nST: upnp:rootdevice\r\n\r\n";
    if sock.send_to(query.as_bytes(), SSDP_ADDR).is_err() {
        return found;
    }
    let deadline = Instant::now() + timeout;
    let mut buf = [0u8; 2048];
    while Instant::now() < deadline {
        match sock.recv_from(&mut buf) {
            Ok((n, _)) => {
                let msg = String::from_utf8_lossy(&buf[..n]);
                if let Some(dev) = parse_ssdp_response(&msg)
                    && !found
                        .iter()
                        .any(|d: &SsdpDevice| d.usn == dev.usn && !d.usn.is_empty())
                {
                    found.push(dev);
                }
            }
            Err(_) => continue,
        }
    }
    found
}

/// Minimal blocking HTTP GET for `http://` URLs (router description pages
/// and SOAP endpoints are plaintext LAN URLs; no TLS here).
pub fn http_get(url: &str, timeout: Duration) -> Result<String, String> {
    http_request("GET", url, None, timeout).map(|(_, body)| body)
}

fn split_http_url(url: &str) -> Result<(String, String), String> {
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| "only http:// URLs supported".to_string())?;
    let (host, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    Ok((host.to_string(), path.to_string()))
}

/// Minimal blocking HTTP request; returns (status_code, body).
pub fn http_request(
    method: &str,
    url: &str,
    body: Option<(&str, &str)>,
    timeout: Duration,
) -> Result<(u16, String), String> {
    use std::io::{Read, Write};
    use std::net::TcpStream;
    let (host, path) = split_http_url(url)?;
    let addr = if host.contains(':') {
        host.clone()
    } else {
        format!("{host}:80")
    };
    let sock = addr
        .to_socket_addrs()
        .map_err(|e| e.to_string())?
        .next()
        .ok_or_else(|| "DNS resolution failed".to_string())?;
    let mut stream = TcpStream::connect_timeout(&sock, timeout).map_err(|e| e.to_string())?;
    stream
        .set_read_timeout(Some(timeout))
        .map_err(|e| e.to_string())?;
    let mut req = format!("{method} {path} HTTP/1.0\r\nHost: {host}\r\nConnection: close\r\n");
    if let Some((content_type, payload)) = body {
        req.push_str(&format!(
            "Content-Type: {content_type}\r\nContent-Length: {}\r\n\r\n{payload}",
            payload.len()
        ));
    } else {
        req.push_str("\r\n");
    }
    stream
        .write_all(req.as_bytes())
        .map_err(|e| e.to_string())?;
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&raw).into_owned();
    let status: u16 = text
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|c| c.parse().ok())
        .unwrap_or(0);
    let body = match text.find("\r\n\r\n") {
        Some(i) => text[i + 4..].to_string(),
        None => match text.find("\n\n") {
            Some(i) => text[i + 2..].to_string(),
            None => String::new(),
        },
    };
    Ok((status, body))
}

/// Extract text between `<tag>` and `</tag>` (first occurrence).
fn tag_text(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    Some(xml[start..end].trim().to_string())
}

/// IGD WAN service endpoint found in a description document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IgdWanService {
    pub service_type: String,
    pub control_url: String,
}

/// Find the `WANCommonInterfaceConfig` (preferred) or first WAN connection
/// service in a device description, resolving a relative `controlURL`
/// against the description URL.
pub fn parse_igd_service(desc_xml: &str, desc_url: &str) -> Option<IgdWanService> {
    // Split on <service> blocks; each block holds serviceType + controlURL.
    let mut fallback: Option<IgdWanService> = None;
    for block in desc_xml.split("<service>") {
        let Some(end) = block.find("</service>") else {
            continue;
        };
        let block = &block[..end];
        let Some(service_type) = tag_text(block, "serviceType") else {
            continue;
        };
        if !service_type.contains("WANCommonInterfaceConfig")
            && !service_type.contains("WANIPConnection")
            && !service_type.contains("WANPPPConnection")
        {
            continue;
        }
        let Some(control) = tag_text(block, "controlURL") else {
            continue;
        };
        let control_url = resolve_url(desc_url, &control);
        let svc = IgdWanService {
            service_type: service_type.clone(),
            control_url,
        };
        if service_type.contains("WANCommonInterfaceConfig") {
            return Some(svc);
        }
        if fallback.is_none() {
            fallback = Some(svc);
        }
    }
    fallback
}

/// Resolve a possibly-relative UPnP URL against the description URL.
pub fn resolve_url(desc_url: &str, control: &str) -> String {
    if control.starts_with("http://") || control.starts_with("https://") {
        return control.to_string();
    }
    let base = desc_url
        .strip_prefix("http://")
        .or_else(|| desc_url.strip_prefix("https://"))
        .unwrap_or(desc_url);
    let scheme = if desc_url.starts_with("https://") {
        "https"
    } else {
        "http"
    };
    let host = base.split('/').next().unwrap_or(base);
    if control.starts_with('/') {
        format!("{scheme}://{host}{control}")
    } else {
        format!("{scheme}://{host}/{control}")
    }
}

/// Whole-uplink byte totals from the IGD (aggregate, not per-device).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct WanCounters {
    pub bytes_sent: u64,
    pub bytes_received: u64,
}

fn soap_call(
    control_url: &str,
    service_type: &str,
    action: &str,
    timeout: Duration,
) -> Result<String, String> {
    let payload = format!(
        "<?xml version=\"1.0\"?><s:Envelope xmlns:s=\
         \"http://schemas.xmlsoap.org/soap/envelope/\" \
         s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\">\
         <s:Body><u:{action} xmlns:u=\"{service_type}\"/></s:Body></s:Envelope>"
    );
    // SOAPAction goes in its own header; reuse http_request with a marker.
    use std::io::{Read, Write};
    use std::net::TcpStream;
    let (host, path) = split_http_url(control_url)?;
    let addr = if host.contains(':') {
        host.clone()
    } else {
        format!("{host}:80")
    };
    let sock = addr
        .to_socket_addrs()
        .map_err(|e| e.to_string())?
        .next()
        .ok_or_else(|| "DNS resolution failed".to_string())?;
    let mut stream = TcpStream::connect_timeout(&sock, timeout).map_err(|e| e.to_string())?;
    stream
        .set_read_timeout(Some(timeout))
        .map_err(|e| e.to_string())?;
    let req = format!(
        "POST {path} HTTP/1.0\r\nHost: {host}\r\nConnection: close\r\n\
         Content-Type: text/xml; charset=\"utf-8\"\r\n\
         SOAPAction: \"{service_type}#{action}\"\r\n\
         Content-Length: {}\r\n\r\n{payload}",
        payload.len()
    );
    stream
        .write_all(req.as_bytes())
        .map_err(|e| e.to_string())?;
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&raw).into_owned())
}

/// Parse WAN totals out of the two SOAP replies. Pure so the honesty rule
/// (whole-uplink context only, never per-device) is unit-testable without a
/// router; `None` when either reply lacks its total.
pub fn parse_wan_totals(sent_xml: &str, recv_xml: &str) -> Option<WanCounters> {
    Some(WanCounters {
        bytes_sent: tag_text(sent_xml, "NewTotalBytesSent")?.parse().ok()?,
        bytes_received: tag_text(recv_xml, "NewTotalBytesReceived")?.parse().ok()?,
    })
}

/// Query `GetTotalBytesSent` + `GetTotalBytesReceived` on a WAN service.
pub fn wan_counters(svc: &IgdWanService, timeout: Duration) -> Result<WanCounters, String> {
    let sent_xml = soap_call(
        &svc.control_url,
        &svc.service_type,
        "GetTotalBytesSent",
        timeout,
    )?;
    let recv_xml = soap_call(
        &svc.control_url,
        &svc.service_type,
        "GetTotalBytesReceived",
        timeout,
    )?;
    parse_wan_totals(&sent_xml, &recv_xml)
        .ok_or_else(|| "WAN SOAP reply lacked byte totals".to_string())
}

/// Full UPnP probe outcome (serializable for the UI).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpnpProbe {
    pub devices_found: usize,
    pub igd_found: bool,
    pub wan_counters: Option<WanCounters>,
    pub note: String,
}

/// Discover UPnP devices and, when an IGD answers, read WAN totals.
pub fn probe_upnp() -> UpnpProbe {
    let per_call = Duration::from_millis(800);
    let devices = ssdp_discover(Duration::from_millis(2500));
    if devices.is_empty() {
        return UpnpProbe {
            devices_found: 0,
            igd_found: false,
            wan_counters: None,
            note: "No UPnP devices answered SSDP M-SEARCH; no IGD counters available.".to_string(),
        };
    }
    for dev in &devices {
        let Ok(desc) = http_get(&dev.location, per_call) else {
            continue;
        };
        let Some(svc) = parse_igd_service(&desc, &dev.location) else {
            continue;
        };
        match wan_counters(&svc, per_call) {
            Ok(counters) => {
                return UpnpProbe {
                    devices_found: devices.len(),
                    igd_found: true,
                    wan_counters: Some(counters),
                    note: format!(
                        "IGD WAN totals: {} sent / {} received (whole uplink, not per-device).",
                        counters.bytes_sent, counters.bytes_received
                    ),
                };
            }
            Err(e) => {
                return UpnpProbe {
                    devices_found: devices.len(),
                    igd_found: true,
                    wan_counters: None,
                    note: format!("IGD found but WAN counter query failed: {e}"),
                };
            }
        }
    }
    UpnpProbe {
        devices_found: devices.len(),
        igd_found: false,
        wan_counters: None,
        note: "UPnP devices answered but none exposed an IGD WAN service.".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SSDP_REPLY: &str = "HTTP/1.1 200 OK\r\nCACHE-CONTROL: max-age=1800\r\n\
        LOCATION: http://192.168.1.1:5000/rootDesc.xml\r\nSERVER: Linux/3.0 UPnP/1.0\r\n\
        ST: upnp:rootdevice\r\nUSN: uuid:abc::upnp:rootdevice\r\n\r\n";

    #[test]
    fn parses_ssdp_reply() {
        let dev = parse_ssdp_response(SSDP_REPLY).unwrap();
        assert_eq!(dev.location, "http://192.168.1.1:5000/rootDesc.xml");
        assert_eq!(dev.server, "Linux/3.0 UPnP/1.0");
        assert_eq!(dev.st, "upnp:rootdevice");
        assert!(parse_ssdp_response("HTTP/1.1 200 OK\r\nSERVER: x\r\n").is_none());
    }

    const DESC_XML: &str = r#"<?xml version="1.0"?><root><device>
        <serviceList><service>
        <serviceType>urn:schemas-upnp-org:service:WANCommonInterfaceConfig:1</serviceType>
        <controlURL>/ctl/CmnIfCfg</controlURL>
        </service><service>
        <serviceType>urn:schemas-upnp-org:service:WANIPConnection:1</serviceType>
        <controlURL>/ctl/IPConn</controlURL>
        </service></serviceList></device></root>"#;

    #[test]
    fn prefers_common_interface_config() {
        let svc = parse_igd_service(DESC_XML, "http://192.168.1.1:5000/rootDesc.xml").unwrap();
        assert!(svc.service_type.contains("WANCommonInterfaceConfig"));
        assert_eq!(svc.control_url, "http://192.168.1.1:5000/ctl/CmnIfCfg");
    }

    #[test]
    fn falls_back_to_ip_connection() {
        let xml = DESC_XML.replace("WANCommonInterfaceConfig", "Layer3Forwarding");
        let svc = parse_igd_service(&xml, "http://192.168.1.1/d.xml").unwrap();
        assert!(svc.service_type.contains("WANIPConnection"));
    }

    #[test]
    fn no_wan_service_is_none() {
        assert!(parse_igd_service("<root></root>", "http://h/d.xml").is_none());
    }

    #[test]
    fn resolves_relative_control_urls() {
        assert_eq!(
            resolve_url("http://192.168.1.1:5000/rootDesc.xml", "/ctl/x"),
            "http://192.168.1.1:5000/ctl/x"
        );
        assert_eq!(resolve_url("http://h/d.xml", "ctl/x"), "http://h/ctl/x");
        assert_eq!(
            resolve_url("http://h/d.xml", "http://other/ctl"),
            "http://other/ctl"
        );
    }

    #[test]
    fn parses_wan_totals_pair() {
        let sent = "<NewTotalBytesSent>123456</NewTotalBytesSent>";
        let recv = "<NewTotalBytesReceived>789</NewTotalBytesReceived>";
        assert_eq!(
            parse_wan_totals(sent, recv),
            Some(WanCounters {
                bytes_sent: 123456,
                bytes_received: 789,
            })
        );
        // Either half missing: no totals, not a half guess.
        assert_eq!(parse_wan_totals(sent, "<empty/>"), None);
        assert_eq!(parse_wan_totals("<empty/>", recv), None);
        assert_eq!(parse_wan_totals(sent, "<NewTotalBytesReceived>abc</...>"), None);
    }

    #[test]
    fn extracts_soap_totals() {
        let sent = "<NewTotalBytesSent>123456</NewTotalBytesSent>";
        let recv = "<NewTotalBytesReceived>789</NewTotalBytesReceived>";
        assert_eq!(tag_text(sent, "NewTotalBytesSent").unwrap(), "123456");
        assert_eq!(tag_text(recv, "NewTotalBytesReceived").unwrap(), "789");
        assert!(tag_text(sent, "Missing").is_none());
    }
}
