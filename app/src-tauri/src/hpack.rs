//! HPACK decoder (RFC 7541) for the std-only gRPC client in [`crate::grpc`].
//!
//! The Starlink dish/router gRPC servers HPACK-encode response headers with
//! Huffman-coded literals and incremental indexing (observed on the wire:
//! `content-type: application/grpc` arrives Huffman-coded). The decoder below
//! handles indexed fields (static + dynamic table), literals with/without
//! indexing, never-indexed literals, and dynamic-table size updates.
//!
//! The Huffman table was generated from `rfc-editor.org/rfc/rfc7541.txt`
//! Appendix B and verified by decoding the live dish capture bytes
//! `1d75d0620d263d4c4d6564` to `application/grpc` (see test).

/// RFC 7541 Appendix B Huffman codes: (code, bit length) per symbol 0..=255.
pub const HUFFMAN_CODES: [(u32, u8); 256] = [
    (0x00001ff8, 13), // 0
    (0x007fffd8, 23), // 1
    (0x0fffffe2, 28), // 2
    (0x0fffffe3, 28), // 3
    (0x0fffffe4, 28), // 4
    (0x0fffffe5, 28), // 5
    (0x0fffffe6, 28), // 6
    (0x0fffffe7, 28), // 7
    (0x0fffffe8, 28), // 8
    (0x00ffffea, 24), // 9
    (0x3ffffffc, 30), // 10
    (0x0fffffe9, 28), // 11
    (0x0fffffea, 28), // 12
    (0x3ffffffd, 30), // 13
    (0x0fffffeb, 28), // 14
    (0x0fffffec, 28), // 15
    (0x0fffffed, 28), // 16
    (0x0fffffee, 28), // 17
    (0x0fffffef, 28), // 18
    (0x0ffffff0, 28), // 19
    (0x0ffffff1, 28), // 20
    (0x0ffffff2, 28), // 21
    (0x3ffffffe, 30), // 22
    (0x0ffffff3, 28), // 23
    (0x0ffffff4, 28), // 24
    (0x0ffffff5, 28), // 25
    (0x0ffffff6, 28), // 26
    (0x0ffffff7, 28), // 27
    (0x0ffffff8, 28), // 28
    (0x0ffffff9, 28), // 29
    (0x0ffffffa, 28), // 30
    (0x0ffffffb, 28), // 31
    (0x00000014, 6),  // 32
    (0x000003f8, 10), // 33
    (0x000003f9, 10), // 34
    (0x00000ffa, 12), // 35
    (0x00001ff9, 13), // 36
    (0x00000015, 6),  // 37
    (0x000000f8, 8),  // 38
    (0x000007fa, 11), // 39
    (0x000003fa, 10), // 40
    (0x000003fb, 10), // 41
    (0x000000f9, 8),  // 42
    (0x000007fb, 11), // 43
    (0x000000fa, 8),  // 44
    (0x00000016, 6),  // 45
    (0x00000017, 6),  // 46
    (0x00000018, 6),  // 47
    (0x00000000, 5),  // 48
    (0x00000001, 5),  // 49
    (0x00000002, 5),  // 50
    (0x00000019, 6),  // 51
    (0x0000001a, 6),  // 52
    (0x0000001b, 6),  // 53
    (0x0000001c, 6),  // 54
    (0x0000001d, 6),  // 55
    (0x0000001e, 6),  // 56
    (0x0000001f, 6),  // 57
    (0x0000005c, 7),  // 58
    (0x000000fb, 8),  // 59
    (0x00007ffc, 15), // 60
    (0x00000020, 6),  // 61
    (0x00000ffb, 12), // 62
    (0x000003fc, 10), // 63
    (0x00001ffa, 13), // 64
    (0x00000021, 6),  // 65
    (0x0000005d, 7),  // 66
    (0x0000005e, 7),  // 67
    (0x0000005f, 7),  // 68
    (0x00000060, 7),  // 69
    (0x00000061, 7),  // 70
    (0x00000062, 7),  // 71
    (0x00000063, 7),  // 72
    (0x00000064, 7),  // 73
    (0x00000065, 7),  // 74
    (0x00000066, 7),  // 75
    (0x00000067, 7),  // 76
    (0x00000068, 7),  // 77
    (0x00000069, 7),  // 78
    (0x0000006a, 7),  // 79
    (0x0000006b, 7),  // 80
    (0x0000006c, 7),  // 81
    (0x0000006d, 7),  // 82
    (0x0000006e, 7),  // 83
    (0x0000006f, 7),  // 84
    (0x00000070, 7),  // 85
    (0x00000071, 7),  // 86
    (0x00000072, 7),  // 87
    (0x000000fc, 8),  // 88
    (0x00000073, 7),  // 89
    (0x000000fd, 8),  // 90
    (0x00001ffb, 13), // 91
    (0x0007fff0, 19), // 92
    (0x00001ffc, 13), // 93
    (0x00003ffc, 14), // 94
    (0x00000022, 6),  // 95
    (0x00007ffd, 15), // 96
    (0x00000003, 5),  // 97
    (0x00000023, 6),  // 98
    (0x00000004, 5),  // 99
    (0x00000024, 6),  // 100
    (0x00000005, 5),  // 101
    (0x00000025, 6),  // 102
    (0x00000026, 6),  // 103
    (0x00000027, 6),  // 104
    (0x00000006, 5),  // 105
    (0x00000074, 7),  // 106
    (0x00000075, 7),  // 107
    (0x00000028, 6),  // 108
    (0x00000029, 6),  // 109
    (0x0000002a, 6),  // 110
    (0x00000007, 5),  // 111
    (0x0000002b, 6),  // 112
    (0x00000076, 7),  // 113
    (0x0000002c, 6),  // 114
    (0x00000008, 5),  // 115
    (0x00000009, 5),  // 116
    (0x0000002d, 6),  // 117
    (0x00000077, 7),  // 118
    (0x00000078, 7),  // 119
    (0x00000079, 7),  // 120
    (0x0000007a, 7),  // 121
    (0x0000007b, 7),  // 122
    (0x00007ffe, 15), // 123
    (0x000007fc, 11), // 124
    (0x00003ffd, 14), // 125
    (0x00001ffd, 13), // 126
    (0x0ffffffc, 28), // 127
    (0x000fffe6, 20), // 128
    (0x003fffd2, 22), // 129
    (0x000fffe7, 20), // 130
    (0x000fffe8, 20), // 131
    (0x003fffd3, 22), // 132
    (0x003fffd4, 22), // 133
    (0x003fffd5, 22), // 134
    (0x007fffd9, 23), // 135
    (0x003fffd6, 22), // 136
    (0x007fffda, 23), // 137
    (0x007fffdb, 23), // 138
    (0x007fffdc, 23), // 139
    (0x007fffdd, 23), // 140
    (0x007fffde, 23), // 141
    (0x00ffffeb, 24), // 142
    (0x007fffdf, 23), // 143
    (0x00ffffec, 24), // 144
    (0x00ffffed, 24), // 145
    (0x003fffd7, 22), // 146
    (0x007fffe0, 23), // 147
    (0x00ffffee, 24), // 148
    (0x007fffe1, 23), // 149
    (0x007fffe2, 23), // 150
    (0x007fffe3, 23), // 151
    (0x007fffe4, 23), // 152
    (0x001fffdc, 21), // 153
    (0x003fffd8, 22), // 154
    (0x007fffe5, 23), // 155
    (0x003fffd9, 22), // 156
    (0x007fffe6, 23), // 157
    (0x007fffe7, 23), // 158
    (0x00ffffef, 24), // 159
    (0x003fffda, 22), // 160
    (0x001fffdd, 21), // 161
    (0x000fffe9, 20), // 162
    (0x003fffdb, 22), // 163
    (0x003fffdc, 22), // 164
    (0x007fffe8, 23), // 165
    (0x007fffe9, 23), // 166
    (0x001fffde, 21), // 167
    (0x007fffea, 23), // 168
    (0x003fffdd, 22), // 169
    (0x003fffde, 22), // 170
    (0x00fffff0, 24), // 171
    (0x001fffdf, 21), // 172
    (0x003fffdf, 22), // 173
    (0x007fffeb, 23), // 174
    (0x007fffec, 23), // 175
    (0x001fffe0, 21), // 176
    (0x001fffe1, 21), // 177
    (0x003fffe0, 22), // 178
    (0x001fffe2, 21), // 179
    (0x007fffed, 23), // 180
    (0x003fffe1, 22), // 181
    (0x007fffee, 23), // 182
    (0x007fffef, 23), // 183
    (0x000fffea, 20), // 184
    (0x003fffe2, 22), // 185
    (0x003fffe3, 22), // 186
    (0x003fffe4, 22), // 187
    (0x007ffff0, 23), // 188
    (0x003fffe5, 22), // 189
    (0x003fffe6, 22), // 190
    (0x007ffff1, 23), // 191
    (0x03ffffe0, 26), // 192
    (0x03ffffe1, 26), // 193
    (0x000fffeb, 20), // 194
    (0x0007fff1, 19), // 195
    (0x003fffe7, 22), // 196
    (0x007ffff2, 23), // 197
    (0x003fffe8, 22), // 198
    (0x01ffffec, 25), // 199
    (0x03ffffe2, 26), // 200
    (0x03ffffe3, 26), // 201
    (0x03ffffe4, 26), // 202
    (0x07ffffde, 27), // 203
    (0x07ffffdf, 27), // 204
    (0x03ffffe5, 26), // 205
    (0x00fffff1, 24), // 206
    (0x01ffffed, 25), // 207
    (0x0007fff2, 19), // 208
    (0x001fffe3, 21), // 209
    (0x03ffffe6, 26), // 210
    (0x07ffffe0, 27), // 211
    (0x07ffffe1, 27), // 212
    (0x03ffffe7, 26), // 213
    (0x07ffffe2, 27), // 214
    (0x00fffff2, 24), // 215
    (0x001fffe4, 21), // 216
    (0x001fffe5, 21), // 217
    (0x03ffffe8, 26), // 218
    (0x03ffffe9, 26), // 219
    (0x0ffffffd, 28), // 220
    (0x07ffffe3, 27), // 221
    (0x07ffffe4, 27), // 222
    (0x07ffffe5, 27), // 223
    (0x000fffec, 20), // 224
    (0x00fffff3, 24), // 225
    (0x000fffed, 20), // 226
    (0x001fffe6, 21), // 227
    (0x003fffe9, 22), // 228
    (0x001fffe7, 21), // 229
    (0x001fffe8, 21), // 230
    (0x007ffff3, 23), // 231
    (0x003fffea, 22), // 232
    (0x003fffeb, 22), // 233
    (0x01ffffee, 25), // 234
    (0x01ffffef, 25), // 235
    (0x00fffff4, 24), // 236
    (0x00fffff5, 24), // 237
    (0x03ffffea, 26), // 238
    (0x007ffff4, 23), // 239
    (0x03ffffeb, 26), // 240
    (0x07ffffe6, 27), // 241
    (0x03ffffec, 26), // 242
    (0x03ffffed, 26), // 243
    (0x07ffffe7, 27), // 244
    (0x07ffffe8, 27), // 245
    (0x07ffffe9, 27), // 246
    (0x07ffffea, 27), // 247
    (0x07ffffeb, 27), // 248
    (0x0ffffffe, 28), // 249
    (0x07ffffec, 27), // 250
    (0x07ffffed, 27), // 251
    (0x07ffffee, 27), // 252
    (0x07ffffef, 27), // 253
    (0x07fffff0, 27), // 254
    (0x03ffffee, 26), // 255
];

/// Decode an HPACK integer with an `prefix_bits`-bit prefix starting at
/// `buf[pos]`. Returns `(value, next_pos)`.
pub fn decode_int(buf: &[u8], pos: usize, prefix_bits: u8) -> Result<(usize, usize), String> {
    if pos >= buf.len() {
        return Err("truncated HPACK integer".to_string());
    }
    let mask = (1usize << prefix_bits) - 1;
    let mut value = (buf[pos] as usize) & mask;
    let mut next = pos + 1;
    if value < mask {
        return Ok((value, next));
    }
    let mut shift = 0u32;
    loop {
        if next >= buf.len() {
            return Err("truncated HPACK integer continuation".to_string());
        }
        let byte = buf[next] as usize;
        next += 1;
        value = value.saturating_add((byte & 0x7f) << shift);
        if byte & 0x80 == 0 {
            return Ok((value, next));
        }
        shift += 7;
        if shift > 28 {
            return Err("HPACK integer overflow".to_string());
        }
    }
}

/// Decode one Huffman-coded string (RFC 7541 §5.2). The EOS symbol and a
/// non-0xFF... padding longer than 7 bits are rejected.
pub fn huffman_decode(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut code: u32 = 0;
    let mut len: u8 = 0;
    for &byte in data {
        for i in (0..8).rev() {
            let bit = ((byte >> i) & 1) as u32;
            code = (code << 1) | bit;
            len += 1;
            if len > 30 {
                return Err("Huffman code too long".to_string());
            }
            if let Some(sym) = HUFFMAN_CODES
                .iter()
                .position(|&(c, l)| l == len && c == code)
            {
                out.push(sym as u8);
                code = 0;
                len = 0;
            }
        }
    }
    // Remaining bits must be a prefix of the EOS code (all ones), ≤ 7 bits.
    if len > 7 {
        return Err("Huffman padding too long".to_string());
    }
    if len > 0 && code != (1u32 << len) - 1 {
        return Err("bad Huffman padding".to_string());
    }
    Ok(out)
}

/// Decode an HPACK string (Huffman or raw) starting at `buf[pos]`.
fn decode_string(buf: &[u8], pos: usize) -> Result<(Vec<u8>, usize), String> {
    if pos >= buf.len() {
        return Err("truncated HPACK string".to_string());
    }
    let huffman = buf[pos] & 0x80 != 0;
    let (len, mut next) = decode_int(buf, pos, 7)?;
    if next + len > buf.len() {
        return Err("truncated HPACK string bytes".to_string());
    }
    let raw = &buf[next..next + len];
    next += len;
    if huffman {
        Ok((huffman_decode(raw)?, next))
    } else {
        Ok((raw.to_vec(), next))
    }
}

/// RFC 7541 Appendix A static table (1-based; index 0 is invalid).
pub const STATIC_TABLE: [(&str, &str); 61] = [
    (":authority", ""),
    (":method", "GET"),
    (":method", "POST"),
    (":path", "/"),
    (":path", "/index.html"),
    (":scheme", "http"),
    (":scheme", "https"),
    (":status", "200"),
    (":status", "204"),
    (":status", "206"),
    (":status", "304"),
    (":status", "400"),
    (":status", "404"),
    (":status", "500"),
    ("accept-charset", ""),
    ("accept-encoding", "gzip, deflate"),
    ("accept-language", ""),
    ("accept-ranges", ""),
    ("accept", ""),
    ("access-control-allow-origin", ""),
    ("age", ""),
    ("allow", ""),
    ("authorization", ""),
    ("cache-control", ""),
    ("content-disposition", ""),
    ("content-encoding", ""),
    ("content-language", ""),
    ("content-length", ""),
    ("content-location", ""),
    ("content-range", ""),
    ("content-type", ""),
    ("cookie", ""),
    ("date", ""),
    ("etag", ""),
    ("expect", ""),
    ("expires", ""),
    ("from", ""),
    ("host", ""),
    ("if-match", ""),
    ("if-modified-since", ""),
    ("if-none-match", ""),
    ("if-range", ""),
    ("if-unmodified-since", ""),
    ("last-modified", ""),
    ("link", ""),
    ("location", ""),
    ("max-forwards", ""),
    ("proxy-authenticate", ""),
    ("proxy-authorization", ""),
    ("range", ""),
    ("referer", ""),
    ("refresh", ""),
    ("retry-after", ""),
    ("server", ""),
    ("set-cookie", ""),
    ("strict-transport-security", ""),
    ("transfer-encoding", ""),
    ("user-agent", ""),
    ("vary", ""),
    ("via", ""),
    ("www-authenticate", ""),
];

/// Entry overhead in the dynamic table (RFC 7541 §4.1).
const DYN_OVERHEAD: usize = 32;

/// Decoded header block: (name, value) byte pairs.
pub type HeaderFields = Vec<(Vec<u8>, Vec<u8>)>;

/// Stateful HPACK decoder with a dynamic table.
#[derive(Debug, Default)]
pub struct HpackDecoder {
    /// Newest-first entries.
    dynamic: std::collections::VecDeque<(Vec<u8>, Vec<u8>)>,
    dynamic_size: usize,
    max_size: usize,
}

impl HpackDecoder {
    pub fn new() -> Self {
        Self {
            dynamic: std::collections::VecDeque::new(),
            dynamic_size: 0,
            max_size: 4096,
        }
    }

    fn table_get(&self, index: usize) -> Result<(Vec<u8>, Vec<u8>), String> {
        if index == 0 {
            return Err("HPACK index 0 is invalid".to_string());
        }
        if index <= STATIC_TABLE.len() {
            let (n, v) = STATIC_TABLE[index - 1];
            return Ok((n.as_bytes().to_vec(), v.as_bytes().to_vec()));
        }
        let dyn_index = index - STATIC_TABLE.len() - 1;
        self.dynamic
            .get(dyn_index)
            .cloned()
            .ok_or_else(|| format!("HPACK dynamic index {index} out of range"))
    }

    fn table_insert(&mut self, name: Vec<u8>, value: Vec<u8>) {
        let size = name.len() + value.len() + DYN_OVERHEAD;
        if size > self.max_size {
            self.dynamic.clear();
            self.dynamic_size = 0;
            return;
        }
        while self.dynamic_size + size > self.max_size {
            if let Some((n, v)) = self.dynamic.pop_back() {
                self.dynamic_size -= n.len() + v.len() + DYN_OVERHEAD;
            } else {
                break;
            }
        }
        self.dynamic.push_front((name, value));
        self.dynamic_size += size;
    }

    fn set_max_size(&mut self, max: usize) {
        self.max_size = max;
        while self.dynamic_size > self.max_size {
            if let Some((n, v)) = self.dynamic.pop_back() {
                self.dynamic_size -= n.len() + v.len() + DYN_OVERHEAD;
            } else {
                break;
            }
        }
    }

    /// Decode one header block into (name, value) byte pairs.
    pub fn decode(&mut self, buf: &[u8]) -> Result<HeaderFields, String> {
        let mut out = Vec::new();
        let mut pos = 0;
        while pos < buf.len() {
            let byte = buf[pos];
            if byte & 0x80 != 0 {
                // Indexed header field (§6.1).
                let (index, next) = decode_int(buf, pos, 7)?;
                pos = next;
                out.push(self.table_get(index)?);
            } else if byte & 0x40 != 0 {
                // Literal with incremental indexing (§6.2.1).
                let (index, next) = decode_int(buf, pos, 6)?;
                pos = next;
                let name = if index == 0 {
                    let (n, next) = decode_string(buf, pos)?;
                    pos = next;
                    n
                } else {
                    self.table_get(index)?.0
                };
                let (value, next) = decode_string(buf, pos)?;
                pos = next;
                self.table_insert(name.clone(), value.clone());
                out.push((name, value));
            } else if byte & 0x20 != 0 {
                // Dynamic table size update (§6.3).
                let (max, next) = decode_int(buf, pos, 5)?;
                pos = next;
                self.set_max_size(max);
            } else {
                // Literal without indexing (§6.2.2) or never-indexed (§6.2.3);
                // both are emitted, neither is inserted.
                let (index, next) = decode_int(buf, pos, 4)?;
                pos = next;
                let name = if index == 0 {
                    let (n, next) = decode_string(buf, pos)?;
                    pos = next;
                    n
                } else {
                    self.table_get(index)?.0
                };
                let (value, next) = decode_string(buf, pos)?;
                pos = next;
                out.push((name, value));
            }
        }
        Ok(out)
    }
}

/// Encode request headers as literals without indexing (new names, no
/// Huffman). Servers MUST accept this; it keeps the client encoder trivial.
pub fn encode_headers_literal(headers: &[(&str, &str)]) -> Vec<u8> {
    fn push_string(out: &mut Vec<u8>, s: &str) {
        let bytes = s.as_bytes();
        // Lengths here are always < 127, so a single byte suffices.
        assert!(bytes.len() < 127, "header too long for simple encoding");
        out.push(bytes.len() as u8);
        out.extend_from_slice(bytes);
    }
    let mut out = Vec::new();
    for (name, value) in headers {
        out.push(0x00);
        push_string(&mut out, name);
        push_string(&mut out, value);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    /// Test-only Huffman encoder from the same table (validates round-trips;
    /// RFC correctness comes from the live-capture vector below).
    fn huffman_encode(s: &[u8]) -> Vec<u8> {
        let mut bits: Vec<u8> = Vec::new();
        for &b in s {
            let (code, len) = HUFFMAN_CODES[b as usize];
            for i in (0..len).rev() {
                bits.push(((code >> i) & 1) as u8);
            }
        }
        while !bits.len().is_multiple_of(8) {
            bits.push(1);
        }
        bits.chunks(8)
            .map(|c| c.iter().fold(0u8, |a, &b| (a << 1) | b))
            .collect()
    }

    #[test]
    fn huffman_decodes_live_dish_capture() {
        // content-type value bytes from the real dish HEADERS frame.
        let raw = hex("1d75d0620d263d4c4d6564");
        assert_eq!(huffman_decode(&raw).unwrap(), b"application/grpc");
    }

    #[test]
    fn huffman_round_trips() {
        for s in ["grpc-status", "0", "application/grpc", "trailers", "200"] {
            let enc = huffman_encode(s.as_bytes());
            assert_eq!(huffman_decode(&enc).unwrap(), s.as_bytes());
        }
    }

    #[test]
    fn huffman_rejects_bad_padding() {
        // '0' (code 0, 5 bits) followed by 000 padding instead of 111.
        assert!(huffman_decode(&[0x00]).is_err());
    }

    #[test]
    fn decodes_indexed_status() {
        let mut dec = HpackDecoder::new();
        let fields = dec.decode(&[0x88]).unwrap();
        assert_eq!(fields, vec![(b":status".to_vec(), b"200".to_vec())]);
    }

    #[test]
    fn decodes_literal_without_indexing() {
        let mut dec = HpackDecoder::new();
        // 0x00 + name + value, both raw (what our encoder emits).
        let block = encode_headers_literal(&[("grpc-status", "0")]);
        let fields = dec.decode(&block).unwrap();
        assert_eq!(fields, vec![(b"grpc-status".to_vec(), b"0".to_vec())]);
        // Not inserted: dynamic table still empty.
        assert!(dec.decode(&[0xbe]).is_err()); // index 62, nothing stored
    }

    #[test]
    fn incremental_indexing_then_indexed_ref() {
        let mut dec = HpackDecoder::new();
        // Literal with incremental indexing, new name, raw value:
        // 0x40 + name + value.
        let mut block = vec![0x40, 12];
        block.extend_from_slice(b"content-type");
        block.push(16);
        block.extend_from_slice(b"application/grpc");
        let fields = dec.decode(&block).unwrap();
        assert_eq!(fields.len(), 1);
        // Dynamic index 62 now hits the inserted entry.
        let again = dec.decode(&[0xbe]).unwrap();
        assert_eq!(again, fields);
    }

    #[test]
    fn decodes_huffman_literal_with_indexed_name() {
        let mut dec = HpackDecoder::new();
        // Literal with indexing, name index 31 (content-type),
        // Huffman value. 0x40|31 = 0x5f.
        let mut block = vec![0x5f];
        let enc = huffman_encode(b"application/grpc");
        block.push(0x80 | enc.len() as u8);
        block.extend_from_slice(&enc);
        let fields = dec.decode(&block).unwrap();
        assert_eq!(
            fields,
            vec![(b"content-type".to_vec(), b"application/grpc".to_vec())]
        );
    }

    #[test]
    fn table_size_update_evicts() {
        let mut dec = HpackDecoder::new();
        let mut block = vec![0x40, 1, b'a', 1, b'b'];
        dec.decode(&block).unwrap();
        assert!(dec.decode(&[0xbe]).is_ok());
        // Shrink to 0: entries evicted.
        block = vec![0x20];
        dec.decode(&block).unwrap();
        assert!(dec.decode(&[0xbe]).is_err());
    }
}
