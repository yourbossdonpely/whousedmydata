//! Minimal gRPC unary client over plaintext HTTP/2 (h2c), std only.
//!
//! Speaks just enough HTTP/2 for one unary call per connection: client
//! preface, empty SETTINGS, HEADERS (plain HPACK literals), DATA with the
//! 5-byte gRPC prefix, then response HEADERS / DATA / trailers. Window
//! updates are sent as DATA arrives so large responses (e.g. dish history)
//! never stall on flow control.
//!
//! Verified against a live Starlink dish at 192.168.100.1:9200 (getStatus)
//! and against a scripted mock server in the tests below.

use crate::hpack::{HpackDecoder, encode_headers_literal};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

const PREFACE: &[u8] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";
const F_DATA: u8 = 0x0;
const F_HEADERS: u8 = 0x1;
const F_RST: u8 = 0x3;
const F_SETTINGS: u8 = 0x4;
const F_PING: u8 = 0x6;
const F_GOAWAY: u8 = 0x7;
const F_WINDOW_UPDATE: u8 = 0x8;
const F_CONTINUATION: u8 = 0x9;
const FLAG_END_STREAM: u8 = 0x1;
const FLAG_END_HEADERS: u8 = 0x4;
const FLAG_ACK: u8 = 0x1;

/// Upper bound on a single gRPC response body (dish history is ~170 KB).
const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;

/// One unary gRPC response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrpcResponse {
    pub headers: Vec<(String, String)>,
    /// First gRPC message payload (uncompressed).
    pub body: Vec<u8>,
    pub trailers: Vec<(String, String)>,
}

/// gRPC transport / protocol failures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GrpcError {
    Connect(String),
    Io(String),
    Http2(String),
    Hpack(String),
    /// Server completed the RPC with a non-zero status.
    Status(i32, String),
    TooLarge,
}

impl GrpcError {
    /// True for gRPC status 12 (UNIMPLEMENTED): the method does not exist on
    /// this peer — e.g. the dish answering `wifi_get_clients`, which only
    /// routers implement. Callers use this to distinguish "wrong peer" from
    /// "peer down".
    pub fn is_unimplemented(&self) -> bool {
        matches!(self, Self::Status(12, _))
    }
}

impl std::fmt::Display for GrpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Connect(e) => write!(f, "connect: {e}"),
            Self::Io(e) => write!(f, "io: {e}"),
            Self::Http2(e) => write!(f, "http2: {e}"),
            Self::Hpack(e) => write!(f, "hpack: {e}"),
            Self::Status(code, msg) => write!(f, "grpc status {code}: {msg}"),
            Self::TooLarge => write!(f, "response exceeded receive limit"),
        }
    }
}

fn send_frame(stream: &mut TcpStream, ftype: u8, flags: u8, id: u32, payload: &[u8]) {
    let len = payload.len() as u32;
    let mut hdr = [0u8; 9];
    hdr[0..3].copy_from_slice(&len.to_be_bytes()[1..]);
    hdr[3] = ftype;
    hdr[4] = flags;
    hdr[5..9].copy_from_slice(&id.to_be_bytes());
    let _ = stream.write_all(&hdr);
    let _ = stream.write_all(payload);
}

struct Frame {
    ftype: u8,
    flags: u8,
    stream: u32,
    payload: Vec<u8>,
}

fn read_frame(stream: &mut TcpStream) -> Result<Frame, GrpcError> {
    let mut hdr = [0u8; 9];
    stream
        .read_exact(&mut hdr)
        .map_err(|e| GrpcError::Io(e.to_string()))?;
    let len = u32::from_be_bytes([0, hdr[0], hdr[1], hdr[2]]) as usize;
    if len > MAX_BODY_BYTES {
        return Err(GrpcError::TooLarge);
    }
    let mut payload = vec![0u8; len];
    if len > 0 {
        stream
            .read_exact(&mut payload)
            .map_err(|e| GrpcError::Io(e.to_string()))?;
    }
    Ok(Frame {
        ftype: hdr[3],
        flags: hdr[4],
        stream: u32::from_be_bytes([hdr[5], hdr[6], hdr[7], hdr[8]]) & 0x7fff_ffff,
        payload,
    })
}

fn header_str(pair: &(Vec<u8>, Vec<u8>)) -> (String, String) {
    (
        String::from_utf8_lossy(&pair.0).into_owned(),
        String::from_utf8_lossy(&pair.1).into_owned(),
    )
}

/// POST one unary call to `path` on `host:port` (h2c prior knowledge).
pub fn grpc_unary(
    host: &str,
    port: u16,
    path: &str,
    request_body: &[u8],
    timeout: Duration,
) -> Result<GrpcResponse, GrpcError> {
    let addr = format!("{host}:{port}");
    let sock = addr
        .to_socket_addrs()
        .map_err(|e| GrpcError::Connect(e.to_string()))?
        .next()
        .ok_or_else(|| GrpcError::Connect("DNS resolution failed".to_string()))?;
    let mut stream = TcpStream::connect_timeout(&sock, timeout)
        .map_err(|e| GrpcError::Connect(e.to_string()))?;
    stream
        .set_read_timeout(Some(timeout))
        .map_err(|e| GrpcError::Io(e.to_string()))?;
    stream
        .set_write_timeout(Some(timeout))
        .map_err(|e| GrpcError::Io(e.to_string()))?;

    stream
        .write_all(PREFACE)
        .map_err(|e| GrpcError::Io(e.to_string()))?;
    send_frame(&mut stream, F_SETTINGS, 0, 0, &[]);

    let authority = addr.clone();
    let headers = encode_headers_literal(&[
        (":method", "POST"),
        (":scheme", "http"),
        (":authority", &authority),
        (":path", path),
        ("content-type", "application/grpc"),
        ("te", "trailers"),
    ]);
    send_frame(&mut stream, F_HEADERS, FLAG_END_HEADERS, 1, &headers);
    let mut msg = Vec::with_capacity(request_body.len() + 5);
    msg.push(0); // no compression
    msg.extend_from_slice(&(request_body.len() as u32).to_be_bytes());
    msg.extend_from_slice(request_body);
    send_frame(&mut stream, F_DATA, FLAG_END_STREAM, 1, &msg);
    stream.flush().map_err(|e| GrpcError::Io(e.to_string()))?;

    let mut hpack = HpackDecoder::new();
    let mut resp_headers: Vec<(String, String)> = Vec::new();
    let mut trailers: Vec<(String, String)> = Vec::new();
    let mut data = Vec::new();
    let mut header_block = Vec::new();
    let mut in_headers = false;
    let mut got_response_headers = false;
    let mut stream_ended = false;

    while !stream_ended {
        let frame = read_frame(&mut stream)?;
        match frame.ftype {
            F_SETTINGS if frame.flags & FLAG_ACK == 0 => {
                send_frame(&mut stream, F_SETTINGS, FLAG_ACK, 0, &[]);
            }
            F_SETTINGS => {}
            F_PING if frame.flags & FLAG_ACK == 0 => {
                send_frame(&mut stream, F_PING, FLAG_ACK, 0, &frame.payload);
            }
            F_PING => {}
            F_WINDOW_UPDATE => {}
            F_HEADERS if frame.stream == 1 => {
                header_block.extend_from_slice(&frame.payload);
                in_headers = true;
                if frame.flags & FLAG_END_HEADERS != 0 {
                    let fields = hpack.decode(&header_block).map_err(GrpcError::Hpack)?;
                    let fields: Vec<(String, String)> = fields.iter().map(header_str).collect();
                    if got_response_headers {
                        trailers = fields;
                    } else {
                        resp_headers = fields;
                        got_response_headers = true;
                    }
                    header_block.clear();
                    in_headers = false;
                }
                if frame.flags & FLAG_END_STREAM != 0 {
                    stream_ended = true;
                }
            }
            F_CONTINUATION if frame.stream == 1 && in_headers => {
                header_block.extend_from_slice(&frame.payload);
                if frame.flags & FLAG_END_HEADERS != 0 {
                    let fields = hpack.decode(&header_block).map_err(GrpcError::Hpack)?;
                    let fields: Vec<(String, String)> = fields.iter().map(header_str).collect();
                    if got_response_headers {
                        trailers = fields;
                    } else {
                        resp_headers = fields;
                        got_response_headers = true;
                    }
                    header_block.clear();
                    in_headers = false;
                }
                if frame.flags & FLAG_END_STREAM != 0 {
                    stream_ended = true;
                }
            }
            F_DATA if frame.stream == 1 => {
                // Top up flow-control windows so large bodies never stall.
                let inc = (frame.payload.len() as u32).to_be_bytes();
                send_frame(&mut stream, F_WINDOW_UPDATE, 0, 1, &inc);
                send_frame(&mut stream, F_WINDOW_UPDATE, 0, 0, &inc);
                if data.len() + frame.payload.len() > MAX_BODY_BYTES {
                    return Err(GrpcError::TooLarge);
                }
                data.extend_from_slice(&frame.payload);
                if frame.flags & FLAG_END_STREAM != 0 {
                    stream_ended = true;
                }
            }
            F_RST if frame.stream == 1 => {
                return Err(GrpcError::Http2("stream reset by server".to_string()));
            }
            F_GOAWAY => {
                return Err(GrpcError::Http2("server sent GOAWAY".to_string()));
            }
            _ => {}
        }
    }

    // gRPC status lives in trailers (or headers for immediate errors).
    let status = trailers
        .iter()
        .chain(resp_headers.iter())
        .find(|(n, _)| n == "grpc-status")
        .map(|(_, v)| v.clone())
        .unwrap_or_else(|| "0".to_string());
    let code: i32 = status.parse().unwrap_or(-1);
    if code != 0 {
        let message = trailers
            .iter()
            .chain(resp_headers.iter())
            .find(|(n, _)| n == "grpc-message")
            .map(|(_, v)| v.clone())
            .unwrap_or_default();
        return Err(GrpcError::Status(code, message));
    }

    if data.len() < 5 {
        return Err(GrpcError::Http2("missing gRPC message prefix".to_string()));
    }
    if data[0] != 0 {
        return Err(GrpcError::Http2(
            "compressed responses unsupported".to_string(),
        ));
    }
    let body_len = u32::from_be_bytes([data[1], data[2], data[3], data[4]]) as usize;
    if data.len() < 5 + body_len {
        return Err(GrpcError::Http2("truncated gRPC message".to_string()));
    }
    Ok(GrpcResponse {
        headers: resp_headers,
        body: data[5..5 + body_len].to_vec(),
        trailers,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn write_frame(stream: &mut TcpStream, ftype: u8, flags: u8, id: u32, payload: &[u8]) {
        let len = payload.len() as u32;
        let mut hdr = [0u8; 9];
        hdr[0..3].copy_from_slice(&len.to_be_bytes()[1..]);
        hdr[3] = ftype;
        hdr[4] = flags;
        hdr[5..9].copy_from_slice(&id.to_be_bytes());
        stream.write_all(&hdr).unwrap();
        stream.write_all(payload).unwrap();
    }

    /// Scripted mock: preface+SETTINGS+HEADERS+DATA in, canned response out.
    fn mock_server(body: Vec<u8>, grpc_status: &str) -> (u16, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let status = grpc_status.to_string();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut pre = [0u8; 24];
            stream.read_exact(&mut pre).unwrap();
            assert_eq!(&pre, PREFACE);
            // Read frames until request DATA with END_STREAM.
            loop {
                let mut hdr = [0u8; 9];
                stream.read_exact(&mut hdr).unwrap();
                let len = u32::from_be_bytes([0, hdr[0], hdr[1], hdr[2]]) as usize;
                let mut payload = vec![0u8; len];
                if len > 0 {
                    stream.read_exact(&mut payload).unwrap();
                }
                if hdr[3] == F_DATA && hdr[4] & FLAG_END_STREAM != 0 {
                    break;
                }
            }
            write_frame(&mut stream, F_SETTINGS, 0, 0, &[]);
            let resp =
                encode_headers_literal(&[(":status", "200"), ("content-type", "application/grpc")]);
            write_frame(&mut stream, F_HEADERS, FLAG_END_HEADERS, 1, &resp);
            let mut msg = vec![0u8];
            msg.extend_from_slice(&(body.len() as u32).to_be_bytes());
            msg.extend_from_slice(&body);
            write_frame(&mut stream, F_DATA, 0, 1, &msg);
            let trailers = encode_headers_literal(&[("grpc-status", &status)]);
            write_frame(
                &mut stream,
                F_HEADERS,
                FLAG_END_HEADERS | FLAG_END_STREAM,
                1,
                &trailers,
            );
            // Drain client acks/updates before closing; dropping the socket
            // with unread bytes provokes an RST that races the client read.
            let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
            let mut drain = [0u8; 64];
            while stream.read(&mut drain).is_ok_and(|n| n > 0) {}
        });
        (port, handle)
    }

    #[test]
    fn unary_round_trip_against_mock() {
        let (port, handle) = mock_server(vec![0x18, 0x2d], "0"); // api_version = 45
        let resp = grpc_unary(
            "127.0.0.1",
            port,
            "/SpaceX.API.Device.Device/Handle",
            &[0xe2, 0x3e, 0x00],
            Duration::from_secs(5),
        )
        .unwrap();
        assert_eq!(resp.body, vec![0x18, 0x2d]);
        assert!(
            resp.headers
                .iter()
                .any(|(n, v)| n == ":status" && v == "200")
        );
        handle.join().unwrap();
    }

    #[test]
    fn nonzero_status_is_an_error() {
        let (port, handle) = mock_server(Vec::new(), "12");
        let err = grpc_unary(
            "127.0.0.1",
            port,
            "/SpaceX.API.Device.Device/Handle",
            &[0xe2, 0x3e, 0x00],
            Duration::from_secs(5),
        )
        .unwrap_err();
        assert_eq!(err, GrpcError::Status(12, String::new()));
        handle.join().unwrap();
    }

    #[test]
    fn unimplemented_status_detected() {
        // The dish's answer to wifi_get_clients (router-only method).
        let (port, handle) = mock_server(Vec::new(), "12");
        let err = grpc_unary(
            "127.0.0.1",
            port,
            "/SpaceX.API.Device.Device/Handle",
            &[0xd2, 0xbb, 0x01, 0x00],
            Duration::from_secs(5),
        )
        .unwrap_err();
        assert!(err.is_unimplemented());
        assert!(!GrpcError::Status(4, String::new()).is_unimplemented());
        assert!(!GrpcError::TooLarge.is_unimplemented());
        handle.join().unwrap();
    }

    #[test]
    fn refused_port_is_connect_error() {
        // Port 1 on loopback is (practically) never bound.
        let err = grpc_unary("127.0.0.1", 1, "/x", &[], Duration::from_millis(500)).unwrap_err();
        assert!(matches!(err, GrpcError::Connect(_)));
    }
}
