//! Passive LAN capture path (Npcap, Windows): header-only frames with
//! per-MAC byte accounting.
//!
//! # Honesty model
//!
//! Passive capture on a SWITCHED network observes the capturing host's own
//! traffic plus broadcast/multicast — never other devices' unicast (that
//! would require ARP spoofing, which this app will not do). Capture-derived
//! bytes are therefore real measurements of *observed* traffic, but they are
//! a lower bound for any remote device and MUST NOT flip `estimated` to
//! `false`. The router poller ([`crate::starlink`]) is the only path that
//! can mark a remote device measured.
//!
//! # Mechanics
//!
//! - `wpcap.dll` is loaded at runtime (no link-time dependency), first from
//!   `System32\Npcap` (Npcap's default layout), then legacy locations.
//! - Snaplen is 128 bytes: Ethernet + VLAN + IP + TCP/UDP headers for
//!   accounting, payload never stored. Byte totals use the on-wire length
//!   from the pcap header, not the truncated capture length.
//! - A BPF filter (`ip or ip6 or arp`) keeps link chatter (STP/LLDP) out of
//!   the totals; the filter compiles through `pcap_compile` like any BPF.
//! - Capture needs an elevated process; [`npcap_status`] reports all of
//!   this so the UI can explain why capture is unavailable.

use crate::rates::InterfaceCounters;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::time::Duration;

/// Header-only snaplen: full L2/L3/L4 headers, no payload.
pub const SNAPLEN_HEADER_ONLY: i32 = 128;
/// BPF program for the live path: device traffic, minus link chatter.
pub const BPF_PROGRAM: &str = "ip or ip6 or arp";
/// Upper bound on a one-shot blocking sample.
pub const MAX_SAMPLE_SECS: u64 = 5;

/// Parsed Ethernet header (802.1Q / QinQ aware).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EthernetFrame {
    pub dst: [u8; 6],
    pub src: [u8; 6],
    pub ethertype: u16,
    /// Offset where the EtherType payload starts.
    pub payload_offset: usize,
}

/// Parse an Ethernet header. Returns `None` when fewer than 14 bytes are
/// available or VLAN tags run past the buffer.
pub fn parse_ethernet_frame(buf: &[u8]) -> Option<EthernetFrame> {
    if buf.len() < 14 {
        return None;
    }
    let mut dst = [0u8; 6];
    let mut src = [0u8; 6];
    dst.copy_from_slice(&buf[0..6]);
    src.copy_from_slice(&buf[6..12]);
    let mut ethertype = u16::from_be_bytes([buf[12], buf[13]]);
    let mut offset = 14;
    // Peel up to two VLAN tags (0x8100 / 0x88a8).
    for _ in 0..2 {
        if ethertype == 0x8100 || ethertype == 0x88a8 {
            if buf.len() < offset + 4 {
                return None;
            }
            ethertype = u16::from_be_bytes([buf[offset + 2], buf[offset + 3]]);
            offset += 4;
        } else {
            break;
        }
    }
    Some(EthernetFrame {
        dst,
        src,
        ethertype,
        payload_offset: offset,
    })
}

/// Lowercase colon MAC, matching the rest of the backend.
pub fn mac_to_string(mac: &[u8; 6]) -> String {
    format!(
        "{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
        mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]
    )
}

/// Broadcast or multicast destination (group bit set).
pub fn is_group_address(mac: &[u8; 6]) -> bool {
    mac[0] & 0x01 != 0
}

/// Per-MAC cumulative byte accounting fed by captured frames.
#[derive(Debug, Default)]
pub struct MacAccountant {
    totals: HashMap<String, InterfaceCounters>,
    last_delta: HashMap<String, InterfaceCounters>,
    pub frames: u64,
    pub bytes: u64,
}

impl MacAccountant {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record one frame of `wire_len` on-wire bytes. The source MAC always
    /// earns `wire_len` transmitted bytes; the destination earns received
    /// bytes only for unicast (crediting every host with broadcast traffic
    /// would inflate per-device totals).
    pub fn record_frame(&mut self, src: &[u8; 6], dst: &[u8; 6], wire_len: u32) {
        let wire_len = wire_len as u64;
        self.frames += 1;
        self.bytes += wire_len;
        let src_key = mac_to_string(src);
        self.totals.entry(src_key).or_default().tx_bytes += wire_len;
        if !is_group_address(dst) {
            let dst_key = mac_to_string(dst);
            self.totals.entry(dst_key).or_default().rx_bytes += wire_len;
        }
    }

    /// Cumulative totals per MAC.
    pub fn totals(&self) -> &HashMap<String, InterfaceCounters> {
        &self.totals
    }

    /// Per-MAC bytes accumulated since the previous `drain_delta` call.
    /// Totals only grow inside the process, so deltas saturate at zero.
    pub fn drain_delta(&mut self) -> HashMap<String, InterfaceCounters> {
        let mut delta = HashMap::new();
        for (mac, total) in &self.totals {
            let prev = self.last_delta.get(mac).copied().unwrap_or_default();
            delta.insert(
                mac.clone(),
                InterfaceCounters {
                    rx_bytes: total.rx_bytes.saturating_sub(prev.rx_bytes),
                    tx_bytes: total.tx_bytes.saturating_sub(prev.tx_bytes),
                },
            );
        }
        self.last_delta = self.totals.clone();
        delta
    }
}

/// Ordered `wpcap.dll` search locations (Npcap's default layout first).
pub fn wpcap_candidates() -> Vec<String> {
    let sys32 = std::env::var("SystemRoot")
        .map(|r| format!("{r}\\System32"))
        .unwrap_or_else(|_| "C:\\Windows\\System32".to_string());
    let syswow = std::env::var("SystemRoot")
        .map(|r| format!("{r}\\SysWOW64"))
        .unwrap_or_else(|_| "C:\\Windows\\SysWOW64".to_string());
    vec![
        format!("{sys32}\\Npcap\\wpcap.dll"),
        format!("{sys32}\\wpcap.dll"),
        format!("{syswow}\\Npcap\\wpcap.dll"),
        "wpcap.dll".to_string(),
    ]
}

/// Whether this process is elevated. Windows: `net session` succeeds only
/// for admins. Elsewhere: conservative `false` (live capture is
/// Windows/Npcap-only in this build anyway).
pub fn is_elevated() -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW so the probe never flashes a console.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::process::Command::new("net")
            .args(["session"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Npcap availability report for the UI.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NpcapStatus {
    pub available: bool,
    pub dll_path: Option<String>,
    pub version: Option<String>,
    pub elevated: bool,
    pub reason: String,
}

/// One Npcap capture device.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaptureDevice {
    pub name: String,
    pub description: String,
}

/// List capture devices (empty when Npcap is unavailable).
pub fn capture_devices() -> Vec<CaptureDevice> {
    #[cfg(windows)]
    {
        live::device_list()
            .into_iter()
            .map(|(name, description)| CaptureDevice { name, description })
            .collect()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

/// Score a device for the default pick: physical adapters first, virtual /
/// tunnel / loopback last. Pure so it can be unit-tested.
pub fn device_score(name: &str, description: &str) -> i32 {
    let low = format!("{name} {description}").to_lowercase();
    let mut score = 0;
    for kw in [
        "loopback",
        " lo0",
        "tailscale",
        "vethernet",
        "hyper-v",
        "wsl",
        "vpn",
        "vmware",
        "virtual",
        "docker",
        " tap",
        "tun",
        "teredo",
        "isatap",
    ] {
        if low.contains(kw) {
            score -= 10;
        }
    }
    for kw in [
        "ethernet", "wi-fi", "wifi", "wlan", "realtek", "intel", "802.11",
    ] {
        if low.contains(kw) {
            score += 2;
        }
    }
    score
}

/// Convert per-MAC observed byte deltas into `(down_bps, up_bps)` over
/// `window` using the same math as the live sampler. These are LOWER BOUNDS
/// on a switched LAN (only own + broadcast/multicast traffic is visible), so
/// callers must surface them as observed context and MUST NOT use them to
/// clear any device's `estimated` flag — only router counters do that.
pub fn sample_bps(
    deltas: &HashMap<String, InterfaceCounters>,
    window: Duration,
) -> HashMap<String, (u64, u64)> {
    deltas
        .iter()
        .map(|(mac, c)| {
            (
                mac.clone(),
                (
                    crate::rates::bps_between(0, c.rx_bytes, window),
                    crate::rates::bps_between(0, c.tx_bytes, window),
                ),
            )
        })
        .collect()
}

/// One blocking capture sample.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaptureSample {
    pub interface: String,
    pub frames: u64,
    pub bytes: u64,
    /// Per-MAC observed bytes (lower bounds for remote devices).
    pub per_mac: HashMap<String, InterfaceCounters>,
}

#[cfg(windows)]
mod live {
    use super::*;
    use std::ffi::{CStr, CString};
    use std::os::raw::{c_char, c_int, c_uchar, c_uint, c_ushort};

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryExW(
            name: *const u16,
            file: *mut std::ffi::c_void,
            flags: u32,
        ) -> *mut std::ffi::c_void;
        fn GetProcAddress(
            module: *mut std::ffi::c_void,
            name: *const c_char,
        ) -> *mut std::ffi::c_void;
        fn FreeLibrary(module: *mut std::ffi::c_void) -> c_int;
    }

    /// Search the loaded DLL's own directory for ITS dependencies
    /// (`wpcap.dll` needs the adjacent `Packet.dll`).
    const LOAD_WITH_ALTERED_SEARCH_PATH: u32 = 0x0000_0008;

    const PCAP_ERRBUF_SIZE: usize = 256;

    #[repr(C)]
    struct PcapIf {
        next: *mut PcapIf,
        name: *mut c_char,
        description: *mut c_char,
        addresses: *mut std::ffi::c_void,
        flags: u32,
    }

    /// Windows `pcap_pkthdr`: timeval is two 32-bit longs, then caplen + len.
    #[repr(C)]
    struct PcapPkthdr {
        ts_sec: i32,
        ts_usec: i32,
        caplen: u32,
        len: u32,
    }

    #[repr(C)]
    struct BpfInsn {
        code: c_ushort,
        jt: c_uchar,
        jf: c_uchar,
        k: u32,
    }

    #[repr(C)]
    struct BpfProgram {
        bf_len: c_uint,
        bf_insns: *mut BpfInsn,
    }

    type PcapT = std::ffi::c_void;

    struct Npcap {
        #[allow(dead_code)]
        module: *mut std::ffi::c_void,
        findalldevs: unsafe extern "C" fn(*mut *mut PcapIf, *mut c_char) -> c_int,
        freealldevs: unsafe extern "C" fn(*mut PcapIf),
        open_live:
            unsafe extern "C" fn(*const c_char, c_int, c_int, c_int, *mut c_char) -> *mut PcapT,
        close: unsafe extern "C" fn(*mut PcapT),
        next_ex:
            unsafe extern "C" fn(*mut PcapT, *mut *mut PcapPkthdr, *mut *const c_uchar) -> c_int,
        compile:
            unsafe extern "C" fn(*mut PcapT, *mut BpfProgram, *const c_char, c_int, u32) -> c_int,
        setfilter: unsafe extern "C" fn(*mut PcapT, *mut BpfProgram) -> c_int,
        freecode: unsafe extern "C" fn(*mut BpfProgram),
        lib_version: unsafe extern "C" fn() -> *const c_char,
        datalink: unsafe extern "C" fn(*mut PcapT) -> c_int,
    }

    // wpcap handles are used from one thread at a time; the sampler owns them.
    unsafe impl Send for Npcap {}

    macro_rules! load_fn {
        ($module:expr, $name:literal, $ty:ty) => {{
            let cname = CString::new($name).unwrap();
            let addr = GetProcAddress($module, cname.as_ptr());
            if addr.is_null() {
                return Err(format!("wpcap.dll lacks {name}", name = $name));
            }
            std::mem::transmute::<*mut std::ffi::c_void, $ty>(addr)
        }};
    }

    fn wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    impl Npcap {
        /// Load from the first candidate path that works.
        fn load() -> Result<(Self, String), String> {
            for candidate in wpcap_candidates() {
                let wide = wide_null(&candidate);
                // SAFETY: null-terminated wide path, reserved handle is null.
                let module = unsafe {
                    LoadLibraryExW(
                        wide.as_ptr(),
                        std::ptr::null_mut(),
                        LOAD_WITH_ALTERED_SEARCH_PATH,
                    )
                };
                if module.is_null() {
                    continue;
                }
                // SAFETY: signatures match wpcap's cdecl ABI.
                let lib = unsafe {
                    Self {
                        module,
                        findalldevs: load_fn!(
                            module,
                            "pcap_findalldevs",
                            unsafe extern "C" fn(*mut *mut PcapIf, *mut c_char) -> c_int
                        ),
                        freealldevs: load_fn!(
                            module,
                            "pcap_freealldevs",
                            unsafe extern "C" fn(*mut PcapIf)
                        ),
                        open_live: load_fn!(
                            module,
                            "pcap_open_live",
                            unsafe extern "C" fn(
                                *const c_char,
                                c_int,
                                c_int,
                                c_int,
                                *mut c_char,
                            ) -> *mut PcapT
                        ),
                        close: load_fn!(module, "pcap_close", unsafe extern "C" fn(*mut PcapT)),
                        next_ex: load_fn!(
                            module,
                            "pcap_next_ex",
                            unsafe extern "C" fn(
                                *mut PcapT,
                                *mut *mut PcapPkthdr,
                                *mut *const c_uchar,
                            ) -> c_int
                        ),
                        compile: load_fn!(
                            module,
                            "pcap_compile",
                            unsafe extern "C" fn(
                                *mut PcapT,
                                *mut BpfProgram,
                                *const c_char,
                                c_int,
                                u32,
                            ) -> c_int
                        ),
                        setfilter: load_fn!(
                            module,
                            "pcap_setfilter",
                            unsafe extern "C" fn(*mut PcapT, *mut BpfProgram) -> c_int
                        ),
                        freecode: load_fn!(
                            module,
                            "pcap_freecode",
                            unsafe extern "C" fn(*mut BpfProgram)
                        ),
                        lib_version: load_fn!(
                            module,
                            "pcap_lib_version",
                            unsafe extern "C" fn() -> *const c_char
                        ),
                        datalink: load_fn!(
                            module,
                            "pcap_datalink",
                            unsafe extern "C" fn(*mut PcapT) -> c_int
                        ),
                    }
                };
                return Ok((lib, candidate));
            }
            Err("wpcap.dll not found (Npcap not installed?)".to_string())
        }

        fn version(&self) -> String {
            // SAFETY: pcap_lib_version returns a static string.
            unsafe {
                CStr::from_ptr((self.lib_version)())
                    .to_string_lossy()
                    .into_owned()
            }
        }

        fn devices(&self) -> Vec<(String, String)> {
            let mut errbuf = [0 as c_char; PCAP_ERRBUF_SIZE];
            let mut head: *mut PcapIf = std::ptr::null_mut();
            // SAFETY: errbuf is PCAP_ERRBUF_SIZE as required.
            let rc = unsafe { (self.findalldevs)(&mut head, errbuf.as_mut_ptr()) };
            if rc != 0 || head.is_null() {
                return Vec::new();
            }
            let mut out = Vec::new();
            let mut cur = head;
            // SAFETY: walking the list pcap built; strings may be null.
            unsafe {
                while !cur.is_null() {
                    let name = if (*cur).name.is_null() {
                        String::new()
                    } else {
                        CStr::from_ptr((*cur).name).to_string_lossy().into_owned()
                    };
                    let desc = if (*cur).description.is_null() {
                        String::new()
                    } else {
                        CStr::from_ptr((*cur).description)
                            .to_string_lossy()
                            .into_owned()
                    };
                    if !name.is_empty() {
                        out.push((name, desc));
                    }
                    cur = (*cur).next;
                }
                (self.freealldevs)(head);
            }
            out
        }
    }

    impl Drop for Npcap {
        fn drop(&mut self) {
            // SAFETY: module came from LoadLibraryW.
            unsafe {
                FreeLibrary(self.module);
            }
        }
    }

    pub fn device_list() -> Vec<(String, String)> {
        Npcap::load()
            .map(|(lib, _)| lib.devices())
            .unwrap_or_default()
    }

    /// Pick a capture device: the named one, else the highest-scoring
    /// adapter (physical first; datalink checked at open).
    fn pick_device(lib: &Npcap, wanted: Option<&str>) -> Result<String, String> {
        let devices = lib.devices();
        if devices.is_empty() {
            return Err("Npcap found no capture devices".to_string());
        }
        if let Some(name) = wanted {
            if devices.iter().any(|(n, _)| n == name) {
                return Ok(name.to_string());
            }
            return Err(format!("capture device not found: {name}"));
        }
        Ok(devices
            .iter()
            .max_by_key(|(n, d)| device_score(n, d))
            .map(|(n, _)| n.clone())
            .unwrap())
    }

    pub fn status() -> NpcapStatus {
        let elevated = is_elevated();
        let (lib, dll_path) = match Npcap::load() {
            Ok(v) => v,
            Err(e) => {
                return NpcapStatus {
                    available: false,
                    dll_path: None,
                    version: None,
                    elevated,
                    reason: e,
                };
            }
        };
        let version = lib.version();
        let devices = lib.devices();
        if devices.is_empty() {
            return NpcapStatus {
                available: false,
                dll_path: Some(dll_path),
                version: Some(version),
                elevated,
                reason: "Npcap loaded but reports no capture devices".to_string(),
            };
        }
        if !elevated {
            return NpcapStatus {
                available: false,
                dll_path: Some(dll_path),
                version: Some(version),
                elevated,
                reason: "Npcap is installed but the app is not elevated; \
                    restart as administrator to capture."
                    .to_string(),
            };
        }
        NpcapStatus {
            available: true,
            dll_path: Some(dll_path),
            version: Some(version),
            elevated,
            reason: format!("ready ({} devices)", devices.len()),
        }
    }

    /// Capture for `duration` (clamped to [`MAX_SAMPLE_SECS`]) and account
    /// per-MAC bytes. Non-promiscuous: own + broadcast/multicast traffic.
    pub fn sample(interface: Option<&str>, duration: Duration) -> Result<CaptureSample, String> {
        let st = status();
        if !st.available {
            return Err(st.reason);
        }
        let (lib, _) = Npcap::load()?;
        let device = pick_device(&lib, interface)?;
        let cname = CString::new(device.clone()).map_err(|e| e.to_string())?;
        let mut errbuf = [0 as c_char; PCAP_ERRBUF_SIZE];
        // SAFETY: snaplen/timeout/errbuf per pcap_open_live contract.
        let handle = unsafe {
            (lib.open_live)(
                cname.as_ptr(),
                SNAPLEN_HEADER_ONLY,
                0,
                100,
                errbuf.as_mut_ptr(),
            )
        };
        if handle.is_null() {
            let msg = unsafe { CStr::from_ptr(errbuf.as_ptr()) }.to_string_lossy();
            return Err(format!("pcap_open_live failed: {msg}"));
        }
        struct Guard<'a> {
            lib: &'a Npcap,
            handle: *mut PcapT,
        }
        impl Drop for Guard<'_> {
            fn drop(&mut self) {
                // SAFETY: handle came from pcap_open_live.
                unsafe { (self.lib.close)(self.handle) };
            }
        }
        let _guard = Guard { lib: &lib, handle };

        // Ethernet only (datalink 1); Wi-Fi monitor headers would misparse.
        // SAFETY: valid open handle.
        if unsafe { (lib.datalink)(handle) } != 1 {
            return Err("capture device is not Ethernet; skipping".to_string());
        }
        // Compile + install the BPF filter.
        let filter = CString::new(BPF_PROGRAM).unwrap();
        let mut prog = BpfProgram {
            bf_len: 0,
            bf_insns: std::ptr::null_mut(),
        };
        // SAFETY: prog is a valid out-pointer; netmask unknown (0) is allowed.
        let rc = unsafe { (lib.compile)(handle, &mut prog, filter.as_ptr(), 1, 0) };
        if rc != 0 {
            return Err("BPF filter failed to compile".to_string());
        }
        // SAFETY: prog was just compiled.
        let rc = unsafe { (lib.setfilter)(handle, &mut prog) };
        unsafe { (lib.freecode)(&mut prog) };
        if rc != 0 {
            return Err("BPF filter failed to install".to_string());
        }

        let duration = duration.min(Duration::from_secs(MAX_SAMPLE_SECS));
        let deadline = std::time::Instant::now() + duration;
        let mut acct = MacAccountant::new();
        while std::time::Instant::now() < deadline {
            let mut hdr: *mut PcapPkthdr = std::ptr::null_mut();
            let mut bytes: *const c_uchar = std::ptr::null();
            // SAFETY: out-pointers; packet memory valid until the next call.
            let rc = unsafe { (lib.next_ex)(handle, &mut hdr, &mut bytes) };
            if rc == 1 && !hdr.is_null() && !bytes.is_null() {
                let (caplen, wire_len) = unsafe { ((*hdr).caplen, (*hdr).len) };
                let take = caplen.min(SNAPLEN_HEADER_ONLY as u32) as usize;
                let slice = unsafe { std::slice::from_raw_parts(bytes, take) };
                if let Some(frame) = parse_ethernet_frame(slice) {
                    acct.record_frame(&frame.src, &frame.dst, wire_len);
                }
            } else if rc == -1 || rc == -2 {
                break; // error or EOF on offline handles; stop the sample
            }
            // rc == 0: read timeout; keep waiting until the deadline.
        }
        Ok(CaptureSample {
            interface: device,
            frames: acct.frames,
            bytes: acct.bytes,
            per_mac: acct.totals.clone(),
        })
    }
}

#[cfg(windows)]
pub fn npcap_status() -> NpcapStatus {
    live::status()
}

#[cfg(windows)]
pub fn capture_sample(
    interface: Option<&str>,
    duration: Duration,
) -> Result<CaptureSample, String> {
    live::sample(interface, duration)
}

#[cfg(not(windows))]
pub fn npcap_status() -> NpcapStatus {
    NpcapStatus {
        available: false,
        dll_path: None,
        version: None,
        elevated: false,
        reason: "live capture is Windows/Npcap-only in this build".to_string(),
    }
}

#[cfg(not(windows))]
pub fn capture_sample(
    _interface: Option<&str>,
    _duration: Duration,
) -> Result<CaptureSample, String> {
    Err("live capture is Windows/Npcap-only in this build".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(dst: [u8; 6], src: [u8; 6], ethertype: u16) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(&dst);
        v.extend_from_slice(&src);
        v.extend_from_slice(&ethertype.to_be_bytes());
        v.extend_from_slice(&[0u8; 40]);
        v
    }

    #[test]
    fn parses_plain_ethernet() {
        let src = [0xaa, 0xbb, 0xcc, 0x11, 0x22, 0x33];
        let dst = [0x02, 0x00, 0x00, 0x00, 0x00, 0x01];
        let f = parse_ethernet_frame(&frame(dst, src, 0x0800)).unwrap();
        assert_eq!(f.src, src);
        assert_eq!(f.dst, dst);
        assert_eq!(f.ethertype, 0x0800);
        assert_eq!(f.payload_offset, 14);
        assert_eq!(mac_to_string(&src), "aa:bb:cc:11:22:33");
    }

    #[test]
    fn peels_vlan_tags() {
        let src = [1, 2, 3, 4, 5, 6];
        let dst = [6, 5, 4, 3, 2, 1];
        let mut v = Vec::new();
        v.extend_from_slice(&dst);
        v.extend_from_slice(&src);
        v.extend_from_slice(&[0x81, 0x00, 0x00, 0x0a]); // VLAN 10
        v.extend_from_slice(&[0x08, 0x00]); // IPv4
        v.extend_from_slice(&[0u8; 40]);
        let f = parse_ethernet_frame(&v).unwrap();
        assert_eq!(f.ethertype, 0x0800);
        assert_eq!(f.payload_offset, 18);
    }

    #[test]
    fn rejects_truncated() {
        assert!(parse_ethernet_frame(&[]).is_none());
        assert!(parse_ethernet_frame(&[0u8; 13]).is_none());
        // VLAN tag claims 4 bytes that are not there.
        let mut v = vec![0u8; 14];
        v[12] = 0x81;
        v[13] = 0x00;
        assert!(parse_ethernet_frame(&v).is_none());
    }

    #[test]
    fn group_address_detection() {
        assert!(is_group_address(&[0xff, 0xff, 0xff, 0xff, 0xff, 0xff]));
        assert!(is_group_address(&[0x01, 0x00, 0x5e, 0x00, 0x00, 0xfb]));
        assert!(!is_group_address(&[0xaa, 0xbb, 0xcc, 0x11, 0x22, 0x33]));
    }

    #[test]
    fn accountant_attributes_unicast_both_sides() {
        let mut acct = MacAccountant::new();
        let a = [0xaa, 0xbb, 0xcc, 0x11, 0x22, 0x33];
        let b = [0x02, 0x00, 0x00, 0x00, 0x00, 0x01];
        acct.record_frame(&a, &b, 1500);
        let totals = acct.totals();
        assert_eq!(totals["aa:bb:cc:11:22:33"].tx_bytes, 1500);
        assert_eq!(totals["02:00:00:00:00:01"].rx_bytes, 1500);
        assert_eq!(acct.frames, 1);
        assert_eq!(acct.bytes, 1500);
    }

    #[test]
    fn accountant_skips_broadcast_rx() {
        let mut acct = MacAccountant::new();
        let a = [0xaa, 0xbb, 0xcc, 0x11, 0x22, 0x33];
        let bcast = [0xff, 0xff, 0xff, 0xff, 0xff, 0xff];
        acct.record_frame(&a, &bcast, 100);
        assert_eq!(acct.totals().len(), 1);
        assert_eq!(acct.totals()["aa:bb:cc:11:22:33"].tx_bytes, 100);
    }

    #[test]
    fn deltas_are_monotonic_windows() {
        let mut acct = MacAccountant::new();
        let a = [0xaa, 0, 0, 0, 0, 0x01];
        let b = [0xaa, 0, 0, 0, 0, 0x02];
        acct.record_frame(&a, &b, 100);
        let d1 = acct.drain_delta();
        assert_eq!(d1["aa:00:00:00:00:01"].tx_bytes, 100);
        acct.record_frame(&a, &b, 50);
        let d2 = acct.drain_delta();
        assert_eq!(d2["aa:00:00:00:00:01"].tx_bytes, 50);
        assert_eq!(d2["aa:00:00:00:00:02"].rx_bytes, 50);
        // No new traffic: zero deltas, not repeated totals.
        let d3 = acct.drain_delta();
        assert!(d3.values().all(|c| c.rx_bytes == 0 && c.tx_bytes == 0));
    }

    #[test]
    fn dll_search_prefers_npcap_layout() {
        let cands = wpcap_candidates();
        assert!(cands[0].ends_with("System32\\Npcap\\wpcap.dll"));
        assert_eq!(cands.len(), 4);
    }

    #[test]
    fn device_scoring_prefers_physical() {
        let eth = device_score("\\Device\\NPF_x", "Realtek PCIe GbE Ethernet");
        let wifi = device_score("\\Device\\NPF_w", "Killer Wi-Fi 7 Adapter");
        let tailscale = device_score("\\Device\\NPF_y", "Tailscale Tunnel");
        let veth = device_score("\\Device\\NPF_v", "Hyper-V Virtual Ethernet Adapter");
        let loopback = device_score("\\Device\\NPF_z", "MS LoopBack Driver");
        assert!(eth > tailscale);
        assert!(eth > veth);
        assert!(eth > loopback);
        assert!(wifi > tailscale);
        assert!(wifi > loopback);
    }

    #[test]
    fn sample_bps_scales_like_sampler() {
        let mut deltas = HashMap::new();
        deltas.insert(
            "aa:bb:cc:11:22:33".to_string(),
            InterfaceCounters {
                rx_bytes: 125_000,
                tx_bytes: 62_500,
            },
        );
        let bps = sample_bps(&deltas, Duration::from_secs(1));
        assert_eq!(bps["aa:bb:cc:11:22:33"], (1_000_000, 500_000));
        // Empty window: 0, never a spike.
        let zero = sample_bps(&deltas, Duration::ZERO);
        assert_eq!(zero["aa:bb:cc:11:22:33"], (0, 0));
    }

    #[test]
    fn status_report_is_shaped() {
        // Must hold with or without Npcap installed.
        let st = npcap_status();
        if !st.available {
            assert!(!st.reason.is_empty());
        } else {
            assert!(st.dll_path.is_some());
        }
    }
}
