use mdns_sd::{ServiceDaemon, ServiceEvent};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedDevice {
    pub id: String,
    pub name: String,
    pub ip: String,
    pub port: u16,
    #[serde(default)]
    pub serial: String,
    #[serde(default)]
    pub android_version: String,
    #[serde(default)]
    pub last_seen_ms: u128,
    #[serde(skip)]
    pub online: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamPrefs {
    #[serde(default = "default_true")]
    pub turn_screen_off: bool,
    #[serde(default = "default_true")]
    pub auto_sync_clipboard: bool,
    #[serde(default)]
    pub fit_vm_display: bool,
    #[serde(default = "default_max_size")]
    pub max_size: i32,
    #[serde(default = "default_bitrate")]
    pub bitrate_bps: i32,
    #[serde(default = "default_gpu_pref")]
    pub gpu_preference: String,
    #[serde(default = "default_connection_mode")]
    pub connection_mode: String,
    #[serde(default = "default_media_audio_mode")]
    pub media_audio_mode: u8,
    #[serde(default)]
    pub call_audio_mode: u8,
    #[serde(default = "default_sync_delay_ms")]
    pub audio_sync_delay_ms: i32,
    #[serde(default)]
    pub mic_uplink_enabled: bool,
    #[serde(default)]
    pub prefer_bt_hfp: bool,
    #[serde(default)]
    pub orientation_mode: u8,
    #[serde(default = "default_orient_true")]
    pub force_ignore_app_orient: bool,
    #[serde(default)]
    pub remote_local_rot: u8,
    #[serde(default)]
    pub use_scrcpy_fallback: bool,
    #[serde(default = "default_true")]
    pub adaptive_bitrate: bool,
    #[serde(default)]
    pub multicast_enabled: bool,
    #[serde(default = "default_multicast_group")]
    pub multicast_group: String,
    #[serde(default = "default_multicast_video_port")]
    pub multicast_video_port: u16,
    #[serde(default = "default_multicast_audio_port")]
    pub multicast_audio_port: u16,
    #[serde(default)]
    pub keep_system_audio_on_source: bool,
    #[serde(default = "default_true")]
    pub auto_copy_otp: bool,
    #[serde(default)]
    pub auto_open_handoff_url: bool,
    #[serde(default = "default_true")]
    pub native_notifications: bool,
    #[serde(default = "default_true")]
    pub always_on_top: bool,
    #[serde(default = "default_true")]
    pub smooth_mode: bool,
}

fn default_true() -> bool {
    true
}
fn default_max_size() -> i32 {
    0
}
fn default_bitrate() -> i32 {
    12_000_000
}
fn default_gpu_pref() -> String {
    "auto".to_string()
}
fn default_connection_mode() -> String {
    "udp".to_string()
}
fn default_sync_delay_ms() -> i32 {
    25
}
fn default_multicast_group() -> String {
    crate::video::DEFAULT_MULTICAST_GROUP.to_string()
}
fn default_multicast_video_port() -> u16 {
    crate::video::DEFAULT_MULTICAST_VIDEO_PORT
}
fn default_multicast_audio_port() -> u16 {
    crate::video::DEFAULT_MULTICAST_AUDIO_PORT
}
fn default_media_audio_mode() -> u8 {
    2
}
fn default_orient_true() -> bool {
    true
}

impl Default for StreamPrefs {
    fn default() -> Self {
        Self {
            turn_screen_off: true,
            auto_sync_clipboard: true,
            fit_vm_display: false,
            max_size: 0,
            bitrate_bps: 12_000_000,
            gpu_preference: "auto".to_string(),
            connection_mode: "udp".to_string(),
            media_audio_mode: 2,
            call_audio_mode: 0,
            audio_sync_delay_ms: 25,
            mic_uplink_enabled: false,
            prefer_bt_hfp: false,
            orientation_mode: 0,
            force_ignore_app_orient: true,
            remote_local_rot: 0,
            use_scrcpy_fallback: false,
            adaptive_bitrate: true,
            multicast_enabled: false,
            multicast_group: default_multicast_group(),
            multicast_video_port: default_multicast_video_port(),
            multicast_audio_port: default_multicast_audio_port(),
            keep_system_audio_on_source: false,
            auto_copy_otp: true,
            auto_open_handoff_url: false,
            native_notifications: true,
            always_on_top: true,
            smooth_mode: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct StoredState {
    devices: Vec<SavedDevice>,
    prefs: StreamPrefs,
    #[serde(default)]
    node_id: String,
}

pub struct DeviceStore {
    path: PathBuf,
}

impl DeviceStore {
    pub fn open_at(path: PathBuf) -> Self {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        Self { path }
    }

    pub fn open_default() -> Self {
        let dir = dirs::config_dir()
            .unwrap_or_else(|| dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")))
            .join("pixel-mirror");
        Self::open_at(dir.join("devices.json"))
    }

    fn endpoint_priority(d: &SavedDevice) -> (u8, u8, u128) {
        let clean_ip = strip_ip_brackets(&d.ip);
        let is_ipv4 = !clean_ip.is_empty() && !clean_ip.contains(':');
        let is_5555 = d.port == 5555;
        (if is_ipv4 { 1 } else { 0 }, if is_5555 { 1 } else { 0 }, d.last_seen_ms)
    }

    fn is_link_local_ipv6(ip: &str) -> bool {
        let lower = strip_ip_brackets(ip).to_ascii_lowercase();
        lower.starts_with("fe80:")
    }

    fn is_anonymous_ipv6_junk(ip: &str, name: &str, serial: &str) -> bool {
        let clean = strip_ip_brackets(ip);
        clean.contains(':')
            && serial.trim().is_empty()
            && (name.trim().is_empty() || name.trim().starts_with("Android ("))
    }

    fn merge_device_entry(existing: &mut SavedDevice, dev: SavedDevice) {
        let take_new = Self::endpoint_priority(&dev) > Self::endpoint_priority(existing);
        if take_new {
            let fallback_name = existing.name.clone();
            let fallback_ver = existing.android_version.clone();
            let fallback_serial = existing.serial.clone();
            let prev_seen = existing.last_seen_ms;
            *existing = dev;
            if existing.serial.is_empty() && !fallback_serial.is_empty() {
                existing.serial = fallback_serial;
            }
            if (existing.name.is_empty() || existing.name.starts_with("Android ("))
                && !fallback_name.is_empty()
                && !fallback_name.starts_with("Android (")
            {
                existing.name = fallback_name;
            }
            if existing.android_version.is_empty() && !fallback_ver.is_empty() {
                existing.android_version = fallback_ver;
            }
            existing.last_seen_ms = existing.last_seen_ms.max(prev_seen);
        } else {
            if existing.serial.is_empty() && !dev.serial.is_empty() {
                existing.serial = dev.serial;
            }
            if (existing.name.is_empty() || existing.name.starts_with("Android ("))
                && !dev.name.is_empty()
                && !dev.name.starts_with("Android (")
            {
                existing.name = dev.name;
            }
            if existing.android_version.is_empty() && !dev.android_version.is_empty() {
                existing.android_version = dev.android_version;
            }
            existing.last_seen_ms = existing.last_seen_ms.max(dev.last_seen_ms);
        }
    }

    pub fn sanitize_devices(devices: &mut Vec<SavedDevice>) -> bool {
        let before_len = devices.len();
        let mut changed = false;

        devices.retain(|d| {
            let clean = strip_ip_brackets(&d.ip);
            let ephemeral_ipv6_no_serial =
                clean.contains(':') && d.serial.trim().is_empty() && d.port != 5555;
            let keep = !clean.is_empty()
                && !Self::is_link_local_ipv6(&d.ip)
                && !Self::is_anonymous_ipv6_junk(&d.ip, &d.name, &d.serial)
                && !ephemeral_ipv6_no_serial;
            if !keep {
                changed = true;
            }
            keep
        });

        let mut deduped: Vec<SavedDevice> = Vec::with_capacity(devices.len());
        for dev in devices.drain(..) {
            if !dev.serial.trim().is_empty() {
                if let Some(existing) = deduped.iter_mut().find(|x| x.serial == dev.serial) {
                    changed = true;
                    Self::merge_device_entry(existing, dev);
                    continue;
                }
            }
            let clean_ip = strip_ip_brackets(&dev.ip);
            if let Some(existing) = deduped
                .iter_mut()
                .find(|x| strip_ip_brackets(&x.ip) == clean_ip)
            {
                changed = true;
                Self::merge_device_entry(existing, dev);
                continue;
            }
            deduped.push(dev);
        }

        // If an IPv4 entry already represents the same named device, drop redundant
        // no-serial IPv6 entries even if they sit on :5555.
        let ipv4_names: Vec<String> = deduped
            .iter()
            .filter(|d| !strip_ip_brackets(&d.ip).contains(':'))
            .map(|d| d.name.trim())
            .filter(|n| !n.is_empty() && !n.starts_with("Android ("))
            .map(|n| n.to_ascii_lowercase())
            .collect();
        let before_v6_prune = deduped.len();
        deduped.retain(|d| {
            let is_v6 = strip_ip_brackets(&d.ip).contains(':');
            if is_v6 && d.serial.trim().is_empty() {
                let n = d.name.trim().to_ascii_lowercase();
                if !n.is_empty() && ipv4_names.iter().any(|vn| vn == &n) {
                    return false;
                }
            }
            true
        });
        if deduped.len() != before_v6_prune {
            changed = true;
        }

        *devices = deduped;
        changed || devices.len() != before_len
    }

    fn load_state(&self) -> StoredState {
        if let Ok(raw) = fs::read_to_string(&self.path) {
            if let Ok(mut st) = serde_json::from_str::<StoredState>(&raw) {
                let mut dirty = false;
                if st.node_id.is_empty() {
                    st.node_id = gen_node_id();
                    dirty = true;
                }
                if Self::sanitize_devices(&mut st.devices) {
                    dirty = true;
                }
                if st.prefs.max_size == 1920 && st.prefs.bitrate_bps == 5_000_000 {
                    st.prefs.max_size = 0;
                    st.prefs.bitrate_bps = 12_000_000;
                    dirty = true;
                }
                if dirty {
                    let _ = self.save_state(&st);
                }
                return st;
            }
        }
        let mut st = StoredState::default();
        st.node_id = gen_node_id();
        let _ = self.save_state(&st);
        st
    }

    fn save_state(&self, st: &StoredState) -> Result<(), String> {
        if let Some(parent) = self.path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let s = serde_json::to_string_pretty(st).map_err(|e| format!("JSON serialize error: {e}"))?;
        fs::write(&self.path, s).map_err(|e| format!("Write {} failed: {e}", self.path.display()))
    }

    pub fn node_id(&self) -> String {
        self.load_state().node_id
    }

    pub fn load_devices(&self) -> Vec<SavedDevice> {
        self.load_state().devices
    }

    pub fn load_prefs(&self) -> StreamPrefs {
        self.load_state().prefs
    }

    pub fn save_prefs(&self, prefs: &StreamPrefs) {
        let mut st = self.load_state();
        st.prefs = prefs.clone();
        let _ = self.save_state(&st);
    }

    pub fn upsert_device(&self, name: &str, ip: &str, port: u16, android_ver: &str) {
        self.upsert_device_with_serial(name, ip, port, android_ver, "");
    }

    pub fn upsert_device_with_serial(
        &self,
        name: &str,
        ip: &str,
        port: u16,
        android_ver: &str,
        serial: &str,
    ) {
        let clean_ip = strip_ip_brackets(ip);
        if clean_ip.is_empty() || Self::is_link_local_ipv6(&clean_ip) {
            return;
        }
        let clean_serial = serial.trim();
        if Self::is_anonymous_ipv6_junk(&clean_ip, name, clean_serial)
            || (clean_ip.contains(':') && clean_serial.is_empty() && port != 5555)
        {
            return;
        }
        let mut st = self.load_state();
        let now = now_ms();
        let id = format_host_port(&clean_ip, port);

        let existing_idx = if !clean_serial.is_empty() {
            st.devices
                .iter()
                .position(|d| d.serial == clean_serial)
                .or_else(|| st.devices.iter().position(|d| strip_ip_brackets(&d.ip) == clean_ip))
        } else {
            st.devices
                .iter()
                .position(|d| strip_ip_brackets(&d.ip) == clean_ip)
        };

        if let Some(idx) = existing_idx {
            let dev = &mut st.devices[idx];
            let cur_prio = Self::endpoint_priority(dev);
            let new_prio = (
                if !clean_ip.contains(':') { 1u8 } else { 0u8 },
                if port == 5555 { 1u8 } else { 0u8 },
                now,
            );
            if dev.ip.is_empty() || new_prio >= cur_prio {
                dev.id = id;
                dev.ip = clean_ip.clone();
                if port > 0 {
                    dev.port = port;
                }
            }
            if !clean_serial.is_empty() {
                dev.serial = clean_serial.to_string();
            }
            if !name.is_empty()
                && (!name.starts_with("Android (") || dev.name.is_empty() || dev.name.starts_with("Android ("))
            {
                dev.name = name.to_string();
            }
            if !android_ver.is_empty() {
                dev.android_version = normalize_android_ver(android_ver);
            }
            dev.last_seen_ms = now;
            Self::sanitize_devices(&mut st.devices);
        } else {
            st.devices.insert(
                0,
                SavedDevice {
                    id,
                    name: if name.is_empty() {
                        format!("Android ({clean_ip})")
                    } else {
                        name.to_string()
                    },
                    ip: clean_ip,
                    port,
                    serial: clean_serial.to_string(),
                    android_version: normalize_android_ver(android_ver),
                    last_seen_ms: now,
                    online: false,
                },
            );
            Self::sanitize_devices(&mut st.devices);
        }
        let _ = self.save_state(&st);
    }

    pub fn remove_device(&self, id: &str) {
        let mut st = self.load_state();
        st.devices.retain(|d| d.id != id);
        let _ = self.save_state(&st);
    }
}

fn normalize_android_ver(raw: &str) -> String {
    let t = raw.trim();
    if t.is_empty() {
        return String::new();
    }
    if t.to_lowercase().starts_with("android") {
        t.to_string()
    } else {
        format!("Android {t}")
    }
}

fn gen_node_id() -> String {
    let os = crate::continuity::ContinuityPeer::default_os_name();
    format!("{}_{:x}", os, now_ms())
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

pub fn local_ipv4_for_target(target_ip: &str) -> String {
    let target_prefix = prefix24(target_ip);
    let mut prefix_match: Option<String> = None;
    let mut lan_match: Option<String> = None;

    if let Ok(ifaces) = if_addrs::get_if_addrs() {
        for iface in ifaces {
            if iface.is_loopback() {
                continue;
            }
            let n = iface.name.as_str();
            if n.starts_with("tun")
                || n.starts_with("utun")
                || n.starts_with("ppp")
                || n.starts_with("wg")
                || n.starts_with("awdl")
                || n.starts_with("llw")
                || n.starts_with("bridge")
            {
                continue;
            }
            if let IpAddr::V4(v4) = iface.ip() {
                let s = v4.to_string();
                if s.starts_with("127.") || s.starts_with("169.254.") {
                    continue;
                }
                if !target_prefix.is_empty() && prefix24(&s) == target_prefix {
                    prefix_match = Some(s);
                    break;
                }
                if lan_match.is_none() && (v4.is_private()) {
                    lan_match = Some(s);
                }
            }
        }
    }
    prefix_match
        .or(lan_match)
        .unwrap_or_else(|| "0.0.0.0".to_string())
}

pub fn strip_ip_brackets(ip: &str) -> String {
    let t = ip.trim();
    if let Some(inner) = t.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        inner.to_string()
    } else {
        t.to_string()
    }
}

pub fn format_host_port(ip: &str, port: u16) -> String {
    let clean = strip_ip_brackets(ip);
    if clean.contains(':') {
        format!("[{clean}]:{port}")
    } else {
        format!("{clean}:{port}")
    }
}

pub fn split_host_port(spec: &str, default_port: u16) -> (String, u16) {
    let t = spec.trim();
    if let Some(rest) = t.strip_prefix('[') {
        if let Some((host, after)) = rest.split_once(']') {
            if let Some(port_str) = after.strip_prefix(':') {
                if let Ok(p) = port_str.parse::<u16>() {
                    return (host.to_string(), p);
                }
            }
            return (host.to_string(), default_port);
        }
    }
    if let Some((h, p)) = t.rsplit_once(':') {
        // Only treat trailing :PORT as a port if host has no colons (not bare IPv6)
        if !h.contains(':') {
            if let Ok(port) = p.parse::<u16>() {
                return (h.to_string(), port);
            }
        }
    }
    (t.to_string(), default_port)
}

pub fn extract_serial_from_mdns(name: &str) -> Option<String> {
    let head = name.split('.').next().unwrap_or(name).trim();
    let rest = head.strip_prefix("adb-")?;
    if let Some((serial, suffix)) = rest.rsplit_once('-') {
        if !serial.is_empty() && !suffix.is_empty() {
            return Some(serial.to_string());
        }
    }
    if !rest.is_empty() {
        Some(rest.to_string())
    } else {
        None
    }
}

pub fn resolve_socket_addr(ip: &str, port: u16) -> Option<SocketAddr> {
    let clean = strip_ip_brackets(ip);
    if clean.is_empty() {
        return None;
    }
    let formatted = format_host_port(&clean, port);
    if let Ok(addr) = formatted.parse::<SocketAddr>() {
        return Some(addr);
    }
    formatted.to_socket_addrs().ok()?.next()
}

pub fn probe_tcp_port(ip: &str, port: u16, timeout_ms: u64) -> bool {
    let Some(addr) = resolve_socket_addr(ip, port) else {
        return false;
    };
    let timeout = Duration::from_millis(timeout_ms);
    for _ in 0..2 {
        if TcpStream::connect_timeout(&addr, timeout).is_ok() {
            return true;
        }
    }
    false
}

pub fn scan_local_subnet_5555(local_ip: &str) -> Vec<String> {
    let p24 = prefix24(local_ip);
    if p24.is_empty() {
        return Vec::new();
    }
    let mut found = Vec::new();
    let timeout = Duration::from_millis(260);

    // Parallel chunks of 64 threads so scan finishes in ~1.2s total
    let candidates: Vec<String> = (1..=254)
        .map(|i| format!("{p24}{i}"))
        .filter(|c| c != local_ip)
        .collect();

    for chunk in candidates.chunks(64) {
        let mut handles = Vec::with_capacity(chunk.len());
        for c in chunk {
            let ip = c.clone();
            handles.push(std::thread::spawn(move || {
                let ok = ip
                    .parse::<Ipv4Addr>()
                    .ok()
                    .and_then(|v4| {
                        TcpStream::connect_timeout(&SocketAddr::from((v4, 5555)), timeout).ok()
                    })
                    .is_some();
                if ok { Some(ip) } else { None }
            }));
        }
        for h in handles {
            if let Ok(Some(ip)) = h.join() {
                found.push(ip);
            }
        }
    }
    found
}

pub struct MdnsHandle {
    running: Arc<AtomicBool>,
    daemon: Option<ServiceDaemon>,
}

impl MdnsHandle {
    pub fn stop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
        if let Some(d) = self.daemon.take() {
            let _ = d.shutdown();
        }
    }
}

impl Drop for MdnsHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn start_mdns_discovery(on_found: Arc<dyn Fn(String, String, u16) + Send + Sync>) -> Option<MdnsHandle> {
    let daemon = ServiceDaemon::new().ok()?;
    let running = Arc::new(AtomicBool::new(true));

    for svc_type in ["_adb._tcp.local.", "_adb-tls-connect._tcp.local."] {
        if let Ok(rx) = daemon.browse(svc_type) {
            let run = Arc::clone(&running);
            let cb = Arc::clone(&on_found);
            std::thread::Builder::new()
                .name("adb-mdns".into())
                .spawn(move || {
                    while run.load(Ordering::Relaxed) {
                        match rx.recv_timeout(Duration::from_millis(500)) {
                            Ok(ServiceEvent::ServiceResolved(info)) => {
                                let port = info.get_port();
                                let raw_name = info.get_fullname().to_string();
                                let mut v4_pref: Option<String> = None;
                                let mut v6_global: Option<String> = None;
                                for ip in info.get_addresses() {
                                    if ip.is_loopback() || ip.is_multicast() {
                                        continue;
                                    }
                                    match ip {
                                        IpAddr::V4(v4) => {
                                            let s = v4.to_string();
                                            if !s.starts_with("169.254.") {
                                                v4_pref = Some(s);
                                                break;
                                            }
                                            if v4_pref.is_none() {
                                                v4_pref = Some(s);
                                            }
                                        }
                                        IpAddr::V6(v6) => {
                                            let s = v6.to_string();
                                            let lower = s.to_ascii_lowercase();
                                            if !lower.starts_with("fe80:") && v6_global.is_none() {
                                                v6_global = Some(s);
                                            }
                                        }
                                    }
                                }
                                if let Some(best_ip) = v4_pref.or(v6_global) {
                                    cb(raw_name, best_ip, port);
                                }
                            }
                            Ok(_) => {}
                            Err(flume_or_mpsc) => {
                                let _ = flume_or_mpsc;
                            }
                        }
                    }
                })
                .ok();
        }
    }

    Some(MdnsHandle {
        running,
        daemon: Some(daemon),
    })
}

const MDNS_PORT: u16 = 5353;
const MDNS_MCAST_ADDR_V4: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 251);
const DNS_TYPE_A: u16 = 1;
const DNS_TYPE_PTR: u16 = 12;
const DNS_TYPE_AAAA: u16 = 28;
const DNS_TYPE_SRV: u16 = 33;
const DNS_CLASS_IN: u16 = 1;

fn dns_fqdn_service(service_type: &str) -> String {
    let trimmed = service_type.trim().trim_end_matches('.');
    if trimmed.to_ascii_lowercase().ends_with(".local") {
        trimmed.to_string()
    } else {
        format!("{trimmed}.local")
    }
}

fn encode_dns_name(buf: &mut Vec<u8>, name: &str) {
    for label in name.trim().trim_matches('.').split('.') {
        let bytes = label.as_bytes();
        if bytes.is_empty() || bytes.len() > 63 {
            continue;
        }
        buf.push(bytes.len() as u8);
        buf.extend_from_slice(bytes);
    }
    buf.push(0);
}

/// Builds an RFC 6762 §6.7 DNS-SD query packet (QCLASS=IN, QU=0) meant to be sent from
/// an ephemeral UDP source port so responders reply directly via UDP Unicast.
pub fn build_dns_query(tx_id: u16, qname: &str, qtype: u16) -> Vec<u8> {
    let mut pkt = Vec::with_capacity(64);
    pkt.extend_from_slice(&tx_id.to_be_bytes());
    pkt.extend_from_slice(&0u16.to_be_bytes()); // standard query
    pkt.extend_from_slice(&1u16.to_be_bytes()); // QDCOUNT = 1
    pkt.extend_from_slice(&0u16.to_be_bytes()); // ANCOUNT = 0
    pkt.extend_from_slice(&0u16.to_be_bytes()); // NSCOUNT = 0
    pkt.extend_from_slice(&0u16.to_be_bytes()); // ARCOUNT = 0
    encode_dns_name(&mut pkt, qname);
    pkt.extend_from_slice(&qtype.to_be_bytes());
    pkt.extend_from_slice(&DNS_CLASS_IN.to_be_bytes());
    pkt
}

/// Parses an RFC 1035 DNS name with compression pointer (`0xC0xx`) handling and cycle/bounds guards.
pub fn parse_dns_name(buf: &[u8], mut offset: usize) -> Option<(String, usize)> {
    let mut labels = Vec::new();
    let mut jumped = false;
    let mut next_offset = offset;
    let mut jumps = 0u8;

    loop {
        if offset >= buf.len() {
            return None;
        }
        let len = buf[offset];
        if len == 0 {
            if !jumped {
                next_offset = offset + 1;
            }
            break;
        }
        if (len & 0xC0) == 0xC0 {
            if offset + 1 >= buf.len() {
                return None;
            }
            jumps = jumps.checked_add(1)?;
            if jumps > 32 {
                return None;
            }
            let ptr = (((len & 0x3F) as usize) << 8) | (buf[offset + 1] as usize);
            if ptr >= buf.len() {
                return None;
            }
            if !jumped {
                next_offset = offset + 2;
                jumped = true;
            }
            offset = ptr;
        } else if (len & 0xC0) != 0 {
            return None;
        } else {
            let l = len as usize;
            let start = offset + 1;
            let end = start.checked_add(l)?;
            if end > buf.len() {
                return None;
            }
            labels.push(String::from_utf8_lossy(&buf[start..end]).into_owned());
            offset = end;
        }
    }
    Some((labels.join("."), next_offset))
}

fn instance_from_fqdn(fqdn: &str, svc_fqdn: &str) -> String {
    let clean = fqdn.trim().trim_end_matches('.');
    let lower = clean.to_ascii_lowercase();
    let suffix = format!(".{}", svc_fqdn.to_ascii_lowercase());
    if lower.ends_with(&suffix) && clean.len() > suffix.len() {
        clean[..clean.len() - suffix.len()].to_string()
    } else {
        clean.to_string()
    }
}

/// Parses a DNS-SD response packet for `service_type` (e.g. `_adb-tls-pairing._tcp`).
/// Returns `(resolved_entries, missing_srv_instance_fqdns)` where each resolved entry is
/// `(instance_name, ip, port)` with `sender_ip` prioritized first to defeat `Android.local.` collisions.
pub fn parse_dns_sd_response(
    buf: &[u8],
    service_type: &str,
    sender_ip: Option<Ipv4Addr>,
) -> (Vec<(String, String, u16)>, Vec<String>) {
    if buf.len() < 12 {
        return (Vec::new(), Vec::new());
    }
    let flags = u16::from_be_bytes([buf[2], buf[3]]);
    if (flags & 0x8000) == 0 || (flags & 0x000F) != 0 {
        return (Vec::new(), Vec::new());
    }
    let qdcount = u16::from_be_bytes([buf[4], buf[5]]) as usize;
    let ancount = u16::from_be_bytes([buf[6], buf[7]]) as usize;
    let nscount = u16::from_be_bytes([buf[8], buf[9]]) as usize;
    let arcount = u16::from_be_bytes([buf[10], buf[11]]) as usize;

    let svc_fqdn = dns_fqdn_service(service_type);
    let svc_lower = svc_fqdn.to_ascii_lowercase();
    let svc_suffix = format!(".{svc_lower}");

    let mut off = 12usize;
    for _ in 0..qdcount {
        let Some((_, next)) = parse_dns_name(buf, off) else {
            return (Vec::new(), Vec::new());
        };
        if next + 4 > buf.len() {
            return (Vec::new(), Vec::new());
        }
        off = next + 4;
    }

    let mut ptr_targets: Vec<String> = Vec::new();
    let mut ptr_seen: HashSet<String> = HashSet::new();
    let mut srv_map: HashMap<String, (String, String, u16)> = HashMap::new();
    let mut a_map: HashMap<String, Vec<String>> = HashMap::new();
    let mut aaaa_map: HashMap<String, Vec<String>> = HashMap::new();

    let total_rr = ancount.saturating_add(nscount).saturating_add(arcount).min(256);
    for _ in 0..total_rr {
        let Some((rr_name, after_name)) = parse_dns_name(buf, off) else {
            break;
        };
        if after_name + 10 > buf.len() {
            break;
        }
        let rr_type = u16::from_be_bytes([buf[after_name], buf[after_name + 1]]);
        let rdlen = u16::from_be_bytes([buf[after_name + 8], buf[after_name + 9]]) as usize;
        let rdata_start = after_name + 10;
        let Some(rdata_end) = rdata_start.checked_add(rdlen) else {
            break;
        };
        if rdata_end > buf.len() {
            break;
        }
        let rr_lower = rr_name.trim_end_matches('.').to_ascii_lowercase();
        match rr_type {
            DNS_TYPE_PTR => {
                if let Some((target, _)) = parse_dns_name(buf, rdata_start) {
                    let t_clean = target.trim_end_matches('.').to_string();
                    let t_lower = t_clean.to_ascii_lowercase();
                    if (rr_lower == svc_lower || t_lower.ends_with(&svc_suffix))
                        && t_lower.ends_with(&svc_suffix)
                        && ptr_seen.insert(t_lower)
                    {
                        ptr_targets.push(t_clean);
                    }
                }
            }
            DNS_TYPE_SRV if rdlen >= 7 => {
                let port = u16::from_be_bytes([buf[rdata_start + 4], buf[rdata_start + 5]]);
                if port > 0 {
                    if let Some((target_host, _)) = parse_dns_name(buf, rdata_start + 6) {
                        let th = target_host.trim_end_matches('.').to_string();
                        if rr_lower.ends_with(&svc_suffix) {
                            srv_map.insert(rr_lower.clone(), (rr_name.trim_end_matches('.').to_string(), th, port));
                            if ptr_seen.insert(rr_lower) {
                                ptr_targets.push(rr_name.trim_end_matches('.').to_string());
                            }
                        }
                    }
                }
            }
            DNS_TYPE_A if rdlen == 4 => {
                let ip = Ipv4Addr::new(
                    buf[rdata_start],
                    buf[rdata_start + 1],
                    buf[rdata_start + 2],
                    buf[rdata_start + 3],
                );
                if !ip.is_loopback() && !ip.is_unspecified() && !ip.is_multicast() {
                    a_map.entry(rr_lower).or_default().push(ip.to_string());
                }
            }
            DNS_TYPE_AAAA if rdlen == 16 => {
                let mut octs = [0u8; 16];
                octs.copy_from_slice(&buf[rdata_start..rdata_end]);
                let ip = std::net::Ipv6Addr::from(octs);
                if !ip.is_loopback() && !ip.is_unspecified() && !ip.is_multicast() {
                    aaaa_map.entry(rr_lower).or_default().push(ip.to_string());
                }
            }
            _ => {}
        }
        off = rdata_end;
    }

    let mut entries: Vec<(String, String, u16)> = Vec::new();
    let mut missing_srv: Vec<String> = Vec::new();

    for target_fqdn in ptr_targets {
        let key = target_fqdn.to_ascii_lowercase();
        let Some((srv_fqdn, srv_host, port)) = srv_map.get(&key) else {
            missing_srv.push(target_fqdn);
            continue;
        };
        let instance = instance_from_fqdn(srv_fqdn, &svc_fqdn);
        if instance.is_empty() {
            continue;
        }
        let host_key = srv_host.to_ascii_lowercase();
        let mut v4s: Vec<String> = Vec::new();
        let mut v6_globals: Vec<String> = Vec::new();
        let mut v6_links: Vec<String> = Vec::new();
        let mut seen_ips: HashSet<String> = HashSet::new();

        // Prioritize the actual UDP responder IPv4 first to defeat `Android.local.` collisions.
        if let Some(sip) = sender_ip {
            if !sip.is_unspecified() && !sip.is_multicast() && (!sip.is_loopback() || a_map.is_empty()) {
                let s = sip.to_string();
                if seen_ips.insert(s.clone()) {
                    v4s.push(s);
                }
            }
        }
        if let Some(ips) = a_map.get(&host_key) {
            for ip in ips {
                if seen_ips.insert(ip.clone()) {
                    v4s.push(ip.clone());
                }
            }
        }
        if let Some(ips) = aaaa_map.get(&host_key) {
            for ip in ips {
                let lower = ip.to_ascii_lowercase();
                if lower.starts_with("fe80:") {
                    #[cfg(target_os = "macos")]
                    let scoped = if lower.contains('%') { lower } else { format!("{lower}%en0") };
                    #[cfg(not(target_os = "macos"))]
                    let scoped = lower;
                    if seen_ips.insert(scoped.clone()) {
                        v6_links.push(scoped);
                    }
                } else if seen_ips.insert(lower.clone()) {
                    v6_globals.push(lower);
                }
            }
        }
        for ip in v4s.into_iter().chain(v6_globals).chain(v6_links) {
            entries.push((instance.clone(), ip, *port));
        }
    }

    (entries, missing_srv)
}

fn local_active_ipv4_ifaces() -> Vec<Ipv4Addr> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    if let Ok(ifaces) = if_addrs::get_if_addrs() {
        for iface in ifaces {
            if iface.is_loopback() {
                continue;
            }
            let n = iface.name.as_str();
            if n.starts_with("tun")
                || n.starts_with("utun")
                || n.starts_with("ppp")
                || n.starts_with("wg")
                || n.starts_with("awdl")
                || n.starts_with("llw")
                || n.starts_with("bridge")
            {
                continue;
            }
            if let IpAddr::V4(v4) = iface.ip() {
                let o = v4.octets();
                if !v4.is_loopback() && !v4.is_unspecified() && !(o[0] == 169 && o[1] == 254) && seen.insert(v4) {
                    out.push(v4);
                }
            }
        }
    }
    out
}

fn collect_lan_mdns_hint_ips(extra_hints: &[String]) -> Vec<Ipv4Addr> {
    let local_ips: HashSet<Ipv4Addr> = local_active_ipv4_ifaces().into_iter().collect();
    let mut out: Vec<Ipv4Addr> = Vec::new();
    let mut seen: HashSet<Ipv4Addr> = HashSet::new();

    let mut try_push = |raw: &str| {
        if out.len() >= 24 {
            return;
        }
        let clean = strip_ip_brackets(raw);
        let Ok(v4) = clean.parse::<Ipv4Addr>() else {
            return;
        };
        let o = v4.octets();
        if v4.is_loopback()
            || v4.is_unspecified()
            || v4.is_multicast()
            || v4.is_broadcast()
            || o[3] == 255
            || o[3] == 0
            || local_ips.contains(&v4)
        {
            return;
        }
        if v4.is_private() && seen.insert(v4) {
            out.push(v4);
        }
    };

    for h in extra_hints {
        try_push(h);
    }

    #[cfg(target_os = "macos")]
    {
        if let Ok(arp) = std::process::Command::new("/usr/sbin/arp")
            .arg("-an")
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
        {
            let text = String::from_utf8_lossy(&arp.stdout);
            for line in text.lines() {
                if let (Some(l), Some(r)) = (line.find('('), line.find(')')) {
                    if r > l + 1 {
                        try_push(&line[l + 1..r]);
                    }
                }
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        if let Ok(arp) = fs::read_to_string("/proc/net/arp") {
            for line in arp.lines().skip(1) {
                if let Some(ip_tok) = line.split_whitespace().next() {
                    try_push(ip_tok);
                }
            }
        }
    }

    out
}

fn instance_matches_expected(found: &str, expected: &str) -> bool {
    let a = found.trim().trim_end_matches('.').to_ascii_lowercase();
    let b = expected.trim().trim_end_matches('.').to_ascii_lowercase();
    !a.is_empty() && !b.is_empty() && (a == b || a.starts_with(&format!("{b}.")))
}

fn discover_adb_service_unicast_mdns_on_port(
    service_type: &str,
    expected_instance: Option<&str>,
    hint_ips: &[String],
    mdns_port: u16,
    send_multicast: bool,
    timeout_ms: u64,
    require_adb_prefix: bool,
    probe_tcp: bool,
) -> Vec<(String, String, u16)> {
    let svc_fqdn = dns_fqdn_service(service_type);
    let mut queries = vec![build_dns_query(0x5151, &svc_fqdn, DNS_TYPE_PTR)];
    if let Some(inst) = expected_instance {
        let clean = inst.trim().trim_end_matches('.');
        if !clean.is_empty() {
            let inst_fqdn = if clean.to_ascii_lowercase().ends_with(".local") {
                clean.to_string()
            } else {
                format!("{clean}.{svc_fqdn}")
            };
            queries.push(build_dns_query(0x5152, &inst_fqdn, DNS_TYPE_SRV));
        }
    }

    let ifaces = if send_multicast {
        local_active_ipv4_ifaces()
    } else {
        Vec::new()
    };

    let mut sockets: Vec<UdpSocket> = Vec::new();
    for iface_ip in &ifaces {
        if let Ok(sock) = UdpSocket::bind(SocketAddr::from((*iface_ip, 0))) {
            let _ = sock.set_multicast_ttl_v4(255);
            let _ = sock.set_read_timeout(Some(Duration::from_millis(60)));
            let sock_ref = socket2::SockRef::from(&sock);
            let _ = sock_ref.set_multicast_if_v4(iface_ip);
            sockets.push(sock);
        }
    }
    if sockets.is_empty() {
        if let Ok(sock) = UdpSocket::bind(SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0))) {
            let _ = sock.set_multicast_ttl_v4(255);
            let _ = sock.set_read_timeout(Some(Duration::from_millis(60)));
            sockets.push(sock);
        } else {
            return Vec::new();
        }
    }

    let mcast_dst = SocketAddr::from((MDNS_MCAST_ADDR_V4, mdns_port));
    let targets: Vec<SocketAddr> = if send_multicast {
        collect_lan_mdns_hint_ips(hint_ips)
            .into_iter()
            .map(|ip| SocketAddr::from((ip, mdns_port)))
            .collect()
    } else {
        hint_ips
            .iter()
            .filter_map(|raw| strip_ip_brackets(raw).parse::<Ipv4Addr>().ok())
            .map(|ip| SocketAddr::from((ip, mdns_port)))
            .collect()
    };

    for sock in &sockets {
        for q in &queries {
            if send_multicast {
                let _ = sock.send_to(q, mcast_dst);
            }
            for dst in &targets {
                let _ = sock.send_to(q, dst);
            }
        }
    }

    let deadline = Instant::now() + Duration::from_millis(timeout_ms.max(80));
    let mut buf = [0u8; 4096];
    let mut out: Vec<(String, String, u16)> = Vec::new();
    let mut seen: HashSet<(String, String, u16)> = HashSet::new();
    let mut queried_srv: HashSet<(IpAddr, String)> = HashSet::new();

    while Instant::now() < deadline {
        let mut got_any = false;
        for sock in &sockets {
            while Instant::now() < deadline {
                match sock.recv_from(&mut buf) {
                    Ok((n, src)) => {
                        got_any = true;
                        let sender_v4 = match src.ip() {
                            IpAddr::V4(v4) => Some(v4),
                            IpAddr::V6(_) => None,
                        };
                        let (entries, missing_srv) =
                            parse_dns_sd_response(&buf[..n], service_type, sender_v4);
                        for fqdn in missing_srv {
                            let key = (src.ip(), fqdn.to_ascii_lowercase());
                            if queried_srv.insert(key) {
                                let srv_q = build_dns_query(0x5153, &fqdn, DNS_TYPE_SRV);
                                let _ = sock.send_to(&srv_q, src);
                            }
                        }
                        let mut matched_expected = false;
                        for (inst, ip, port) in entries {
                            if require_adb_prefix && !inst.starts_with("adb-") {
                                continue;
                            }
                            if let Some(exp) = expected_instance {
                                if !instance_matches_expected(&inst, exp) {
                                    continue;
                                }
                            }
                            let key = (inst.clone(), ip.clone(), port);
                            if !seen.insert(key) {
                                continue;
                            }
                            // NEVER TCP-probe `_adb-tls-pairing._tcp`: Android 12's single-shot
                            // SPAKE2 PairingServer stalls or closes on raw probe sockets.
                            if probe_tcp && !probe_tcp_port(&ip, port, 220) {
                                continue;
                            }
                            out.push((inst, ip, port));
                            if expected_instance.is_some() {
                                matched_expected = true;
                            }
                        }
                        if matched_expected {
                            return out;
                        }
                    }
                    Err(ref e)
                        if e.kind() == std::io::ErrorKind::WouldBlock
                            || e.kind() == std::io::ErrorKind::TimedOut =>
                    {
                        break;
                    }
                    Err(_) => break,
                }
            }
        }
        if !got_any && Instant::now() >= deadline {
            break;
        }
    }

    out
}

/// Discovers `_adb-tls-pairing._tcp` endpoints using RFC 6762 §6.7 unicast-reply DNS-SD queries
/// first (works even when Wi-Fi Mesh drops multicast replies), falling back to macOS `dns-sd`.
/// NEVER TCP-probes the pairing port!
pub fn discover_adb_pairing_mdns(
    expected_instance: Option<&str>,
    hint_ips: &[String],
) -> Vec<(String, String, u16)> {
    let found = discover_adb_service_unicast_mdns_on_port(
        "_adb-tls-pairing._tcp",
        expected_instance,
        hint_ips,
        MDNS_PORT,
        true,
        700,
        false,
        false,
    );
    if !found.is_empty() {
        return found;
    }
    #[cfg(target_os = "macos")]
    {
        return discover_adb_pairing_bonjour();
    }
    #[cfg(not(target_os = "macos"))]
    {
        Vec::new()
    }
}

/// Discovers `_adb-tls-connect._tcp` endpoints via RFC 6762 §6.7 unicast-reply DNS-SD queries
/// first, falling back to macOS `dns-sd` when empty.
pub fn discover_adb_tls_mdns(hint_ips: &[String]) -> Vec<(String, String, u16)> {
    let found = discover_adb_service_unicast_mdns_on_port(
        "_adb-tls-connect._tcp",
        None,
        hint_ips,
        MDNS_PORT,
        true,
        450,
        true,
        true,
    );
    if !found.is_empty() {
        return found;
    }
    #[cfg(target_os = "macos")]
    {
        return discover_adb_tls_bonjour_native();
    }
    #[cfg(not(target_os = "macos"))]
    {
        Vec::new()
    }
}

/// Discovers `_adb._tcp` endpoints via RFC 6762 §6.7 unicast-reply DNS-SD queries.
pub fn discover_adb_tcp_mdns(hint_ips: &[String]) -> Vec<(String, String, u16)> {
    discover_adb_service_unicast_mdns_on_port(
        "_adb._tcp",
        None,
        hint_ips,
        MDNS_PORT,
        true,
        450,
        true,
        true,
    )
}

/// Discovers active `_adb-tls-connect._tcp` endpoints, preferring RFC 6762 §6.7 unicast-reply
/// DNS-SD queries (handles Wi-Fi Mesh multicast drops and `Android.local.` collisions), with
/// macOS Bonjour (`dns-sd`) fallback.
pub fn discover_adb_tls_bonjour() -> Vec<(String, String, u16)> {
    discover_adb_tls_mdns(&[])
}

#[cfg(target_os = "macos")]
fn discover_adb_tls_bonjour_native() -> Vec<(String, String, u16)> {
    discover_adb_service_bonjour("_adb-tls-connect._tcp", true)
}

#[cfg(target_os = "macos")]
pub fn discover_adb_pairing_bonjour() -> Vec<(String, String, u16)> {
    discover_adb_service_bonjour("_adb-tls-pairing._tcp", false)
}

#[cfg(any(target_os = "macos", test))]
fn select_bonjour_candidates(
    v4s: Vec<String>,
    v6_globals: Vec<String>,
    v6_links: Vec<String>,
    srv_port: u16,
    probe_tcp: bool,
) -> Vec<(String, u16)> {
    let mut picked = Vec::new();
    for candidate in v4s.into_iter().chain(v6_globals).chain(v6_links) {
        if !probe_tcp {
            picked.push((candidate, srv_port));
        } else if probe_tcp_port(&candidate, srv_port, 220) {
            picked.push((candidate, srv_port));
            break;
        }
    }
    picked
}

#[cfg(target_os = "macos")]
fn discover_adb_service_bonjour(service_type: &str, require_adb_prefix: bool) -> Vec<(String, String, u16)> {
    let is_pairing = service_type == "_adb-tls-pairing._tcp";
    let browse_timeout = if is_pairing { 1400 } else { 650 };
    let lookup_timeout = if is_pairing { 1000 } else { 450 };
    let query_timeout = if is_pairing { 700 } else { 350 };

    let browse_type = service_type;
    let browse_dot = format!("{service_type}.");
    let browse_out = run_bounded_cmd("/usr/bin/dns-sd", &["-B", browse_type, "local."], browse_timeout);
    let mut seen_names = HashSet::new();
    let mut service_names = Vec::new();
    for line in browse_out.lines() {
        let s = line.trim();
        if !s.contains(&browse_dot) {
            continue;
        }
        let fields: Vec<&str> = s.split_whitespace().collect();
        if !fields.contains(&"Add") {
            continue;
        }
        if let Some(last) = fields.last() {
            if (!require_adb_prefix || last.starts_with("adb-")) && seen_names.insert((*last).to_string()) {
                service_names.push((*last).to_string());
            }
        }
    }
    if service_names.is_empty() {
        return Vec::new();
    }

    let mut out = Vec::new();
    for svc in service_names {
        let lookup = run_bounded_cmd(
            "/usr/bin/dns-sd",
            &["-L", &svc, browse_type, "local."],
            lookup_timeout,
        );
        let mut srv_host = String::new();
        let mut srv_port = 0u16;
        for line in lookup.lines() {
            if let Some(idx) = line.find("can be reached at ") {
                let rest = &line[idx + "can be reached at ".len()..];
                let token = rest.split_whitespace().next().unwrap_or("");
                if let Some((h, p_str)) = token.rsplit_once(':') {
                    if let Ok(p) = p_str.parse::<u16>() {
                        if p > 0 {
                            srv_host = h.to_string();
                            srv_port = p;
                            break;
                        }
                    }
                }
            }
        }
        if srv_host.is_empty() || srv_port == 0 {
            continue;
        }

        let qa = run_bounded_cmd("/usr/bin/dns-sd", &["-Q", &srv_host, "A"], query_timeout);
        let qaaaa = run_bounded_cmd("/usr/bin/dns-sd", &["-Q", &srv_host, "AAAA"], query_timeout);

        let mut v4s = Vec::new();
        let mut v6_globals = Vec::new();
        let mut v6_links = Vec::new();
        let mut seen_ips = HashSet::new();

        for line in qa.lines() {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.len() >= 6 && fields[1] == "Add" {
                if let Some(ip) = fields.last() {
                    if !ip.starts_with("127.") && ip.parse::<Ipv4Addr>().is_ok() && seen_ips.insert((*ip).to_string()) {
                        v4s.push((*ip).to_string());
                    }
                }
            }
        }
        for line in qaaaa.lines() {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.len() >= 6 && fields[1] == "Add" {
                if let Some(ip) = fields.last() {
                    let lower = ip.to_ascii_lowercase();
                    if lower.contains(':') && !lower.starts_with("ff") {
                        if lower.starts_with("fe80:") {
                            let scoped = if lower.contains('%') {
                                lower
                            } else {
                                format!("{lower}%en0")
                            };
                            if seen_ips.insert(scoped.clone()) {
                                v6_links.push(scoped);
                            }
                        } else if seen_ips.insert(lower.clone()) {
                            v6_globals.push(lower);
                        }
                    }
                }
            }
        }

        // Never TCP-probe `_adb-tls-pairing._tcp`: Android 12's single-shot SPAKE2
        // PairingServer stalls or closes when a raw socket connects and drops before `adb pair`.
        for (candidate, port) in select_bonjour_candidates(v4s, v6_globals, v6_links, srv_port, !is_pairing) {
            out.push((svc.clone(), candidate, port));
        }
    }
    out
}

#[cfg(target_os = "macos")]
fn run_bounded_cmd(bin: &str, args: &[&str], timeout_ms: u64) -> String {
    use std::io::Read;
    use std::process::{Command, Stdio};

    let mut child = match Command::new(bin)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(c) => c,
        Err(_) => return String::new(),
    };

    let stdout = child.stdout.take();
    let reader_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut s) = stdout {
            let _ = s.read_to_end(&mut buf);
        }
        buf
    });

    std::thread::sleep(Duration::from_millis(timeout_ms));
    let _ = child.kill();
    let _ = child.wait();
    let bytes = reader_handle.join().unwrap_or_default();
    String::from_utf8_lossy(&bytes).to_string()
}

fn prefix24(ip: &str) -> &str {
    match ip.rfind('.') {
        Some(idx) if idx > 0 => &ip[..=idx],
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_prefs_v4_json_deserializes_with_v5_defaults() {
        let old_json = r#"{"turn_screen_off":false,"max_size":1440}"#;
        let prefs: StreamPrefs = serde_json::from_str(old_json).unwrap();
        assert!(!prefs.turn_screen_off);
        assert_eq!(prefs.max_size, 1440);
        assert!(prefs.adaptive_bitrate);
        assert!(!prefs.multicast_enabled);
        assert_eq!(prefs.multicast_group, "239.255.42.1");
        assert_eq!(prefs.multicast_video_port, 5600);
        assert_eq!(prefs.multicast_audio_port, 5601);
        assert!(!prefs.keep_system_audio_on_source);
        assert!(prefs.auto_copy_otp);
        assert!(!prefs.auto_open_handoff_url);
        assert!(prefs.native_notifications);
        assert_eq!(prefs.media_audio_mode, 2);
        assert!(prefs.force_ignore_app_orient);
    }

    #[test]
    fn host_port_ipv6_mdns_and_serial_dedup() {
        assert_eq!(format_host_port("192.0.2.10", 5555), "192.0.2.10:5555");
        assert_eq!(format_host_port("2001:db8::1", 40523), "[2001:db8::1]:40523");
        assert_eq!(format_host_port("[2001:db8::1]", 40523), "[2001:db8::1]:40523");

        assert_eq!(
            split_host_port("[2001:db8::1]:40523", 5555),
            ("2001:db8::1".to_string(), 40523)
        );
        assert_eq!(
            split_host_port("2001:db8::1", 5555),
            ("2001:db8::1".to_string(), 5555)
        );
        assert_eq!(
            split_host_port("192.0.2.10:5555", 5555),
            ("192.0.2.10".to_string(), 5555)
        );

        assert_eq!(
            extract_serial_from_mdns("adb-TESTSER123-abcxyz._adb-tls-connect._tcp.local."),
            Some("TESTSER123".to_string())
        );

        let tmp = std::env::temp_dir().join(format!("pm_store_test_{}.json", std::process::id()));
        let _ = fs::remove_file(&tmp);
        let store = DeviceStore::open_at(tmp.clone());
        store.upsert_device_with_serial("Pixel 3 XL", "2001:db8::1", 40523, "12", "TESTSER123");
        store.upsert_device_with_serial("Pixel 3 XL", "2001:db8::1", 41859, "12", "TESTSER123");
        store.upsert_device_with_serial("Pixel 3 XL", "192.0.2.50", 5555, "12", "TESTSER123");
        let list = store.load_devices();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].ip, "192.0.2.50");
        assert_eq!(list[0].port, 5555);
        assert_eq!(list[0].serial, "TESTSER123");

        // Subsequent IPv6/ephemeral updates must not overwrite an existing IPv4 :5555 endpoint,
        // and anonymous IPv6 / link-local fe80:: entries must be rejected/pruned.
        store.upsert_device_with_serial("Pixel 3 XL", "2001:db8::9", 40999, "12", "TESTSER123");
        store.upsert_device("", "fe80::1", 5555, "");
        store.upsert_device("", "2001:db8::dead:beef", 5555, "");
        let list_after = store.load_devices();
        assert_eq!(list_after.len(), 1);
        assert_eq!(list_after[0].ip, "192.0.2.50");
        assert_eq!(list_after[0].port, 5555);
        let _ = fs::remove_file(&tmp);

        // Exact observed pollution pattern: named no-serial IPv6 :40621 + same-IP IPv4 :40621 + IPv4 :5555
        let tmp2 = std::env::temp_dir().join(format!("pm_store_test2_{}.json", std::process::id()));
        let _ = fs::remove_file(&tmp2);
        let store2 = DeviceStore::open_at(tmp2.clone());
        let mut dirty_list = vec![
            SavedDevice {
                id: "[2001:db8::1]:40621".into(),
                name: "Pixel 3 XL".into(),
                ip: "2001:db8::1".into(),
                port: 40621,
                serial: String::new(),
                android_version: String::new(),
                last_seen_ms: 10,
                online: false,
            },
            SavedDevice {
                id: "[2001:db8::2]:40621".into(),
                name: "Pixel 3 XL".into(),
                ip: "2001:db8::2".into(),
                port: 40621,
                serial: String::new(),
                android_version: String::new(),
                last_seen_ms: 11,
                online: false,
            },
            SavedDevice {
                id: "192.0.2.206:40621".into(),
                name: "Pixel 3 XL".into(),
                ip: "192.0.2.206".into(),
                port: 40621,
                serial: String::new(),
                android_version: String::new(),
                last_seen_ms: 12,
                online: false,
            },
            SavedDevice {
                id: "192.0.2.206:5555".into(),
                name: "Pixel 3 XL".into(),
                ip: "192.0.2.206".into(),
                port: 5555,
                serial: "TESTSER9".into(),
                android_version: "Android 12".into(),
                last_seen_ms: 13,
                online: false,
            },
        ];
        assert!(DeviceStore::sanitize_devices(&mut dirty_list));
        assert_eq!(dirty_list.len(), 1);
        assert_eq!(dirty_list[0].ip, "192.0.2.206");
        assert_eq!(dirty_list[0].port, 5555);
        assert_eq!(dirty_list[0].serial, "TESTSER9");
        let _ = store2;
        let _ = fs::remove_file(&tmp2);
    }

    #[test]
    fn select_bonjour_candidates_orders_v4_first_and_skips_probe_for_pairing() {
        let cands = select_bonjour_candidates(
            vec!["192.0.2.55".into()],
            vec!["2001:db8::1".into()],
            vec!["fe80::1%en0".into()],
            37679,
            false,
        );
        assert_eq!(
            cands,
            vec![
                ("192.0.2.55".into(), 37679),
                ("2001:db8::1".into(), 37679),
                ("fe80::1%en0".into(), 37679),
            ]
        );
    }

    fn build_mock_compressed_sd_reply(
        tx_id: u16,
        svc_type: &str,
        instance: &str,
        host: &str,
        port: u16,
        ipv4: [u8; 4],
    ) -> Vec<u8> {
        let svc_fqdn = dns_fqdn_service(svc_type);
        let mut buf = Vec::with_capacity(256);
        buf.extend_from_slice(&tx_id.to_be_bytes());
        buf.extend_from_slice(&0x8400u16.to_be_bytes()); // QR=1, AA=1
        buf.extend_from_slice(&1u16.to_be_bytes()); // QDCOUNT=1
        buf.extend_from_slice(&1u16.to_be_bytes()); // ANCOUNT=1 (PTR)
        buf.extend_from_slice(&0u16.to_be_bytes()); // NSCOUNT=0
        buf.extend_from_slice(&4u16.to_be_bytes()); // ARCOUNT=4 (SRV + TXT + A + AAAA)

        let svc_off = buf.len() as u16;
        encode_dns_name(&mut buf, &svc_fqdn);
        buf.extend_from_slice(&DNS_TYPE_PTR.to_be_bytes());
        buf.extend_from_slice(&DNS_CLASS_IN.to_be_bytes());

        // AN PTR <svc_off> -> <instance>.<svc_off>
        buf.extend_from_slice(&(0xC000u16 | svc_off).to_be_bytes());
        buf.extend_from_slice(&DNS_TYPE_PTR.to_be_bytes());
        buf.extend_from_slice(&DNS_CLASS_IN.to_be_bytes());
        buf.extend_from_slice(&120u32.to_be_bytes());
        let rdlen_pos = buf.len();
        buf.extend_from_slice(&0u16.to_be_bytes());
        let inst_off = buf.len() as u16;
        buf.push(instance.len() as u8);
        buf.extend_from_slice(instance.as_bytes());
        buf.extend_from_slice(&(0xC000u16 | svc_off).to_be_bytes());
        let ptr_rdlen = (buf.len() - (rdlen_pos + 2)) as u16;
        buf[rdlen_pos..rdlen_pos + 2].copy_from_slice(&ptr_rdlen.to_be_bytes());

        // AR SRV <inst_off> -> host:port
        buf.extend_from_slice(&(0xC000u16 | inst_off).to_be_bytes());
        buf.extend_from_slice(&DNS_TYPE_SRV.to_be_bytes());
        buf.extend_from_slice(&DNS_CLASS_IN.to_be_bytes());
        buf.extend_from_slice(&120u32.to_be_bytes());
        let srv_rdlen_pos = buf.len();
        buf.extend_from_slice(&0u16.to_be_bytes());
        buf.extend_from_slice(&0u16.to_be_bytes()); // prio
        buf.extend_from_slice(&0u16.to_be_bytes()); // weight
        buf.extend_from_slice(&port.to_be_bytes());
        let host_off = buf.len() as u16;
        encode_dns_name(&mut buf, host);
        let srv_rdlen = (buf.len() - (srv_rdlen_pos + 2)) as u16;
        buf[srv_rdlen_pos..srv_rdlen_pos + 2].copy_from_slice(&srv_rdlen.to_be_bytes());

        // AR TXT <inst_off>
        buf.extend_from_slice(&(0xC000u16 | inst_off).to_be_bytes());
        buf.extend_from_slice(&16u16.to_be_bytes());
        buf.extend_from_slice(&DNS_CLASS_IN.to_be_bytes());
        buf.extend_from_slice(&120u32.to_be_bytes());
        buf.extend_from_slice(&4u16.to_be_bytes());
        buf.extend_from_slice(&[3, b'v', b'=', b'1']);

        // AR A <host_off>
        buf.extend_from_slice(&(0xC000u16 | host_off).to_be_bytes());
        buf.extend_from_slice(&DNS_TYPE_A.to_be_bytes());
        buf.extend_from_slice(&DNS_CLASS_IN.to_be_bytes());
        buf.extend_from_slice(&120u32.to_be_bytes());
        buf.extend_from_slice(&4u16.to_be_bytes());
        buf.extend_from_slice(&ipv4);

        // AR AAAA <host_off>
        buf.extend_from_slice(&(0xC000u16 | host_off).to_be_bytes());
        buf.extend_from_slice(&DNS_TYPE_AAAA.to_be_bytes());
        buf.extend_from_slice(&DNS_CLASS_IN.to_be_bytes());
        buf.extend_from_slice(&120u32.to_be_bytes());
        buf.extend_from_slice(&16u16.to_be_bytes());
        buf.extend_from_slice(&[
            0x20, 0x01, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x42,
        ]);
        buf
    }

    #[test]
    fn mdns_unicast_query_and_compressed_response_parse() {
        let q = build_dns_query(0x5151, "_adb-tls-connect._tcp.local.", DNS_TYPE_PTR);
        assert_eq!(&q[0..2], &[0x51, 0x51]);
        assert_eq!(&q[4..6], &[0x00, 0x01]);
        assert_eq!(&q[q.len() - 4..], &[0x00, 12, 0x00, 1]);

        let pkt = build_mock_compressed_sd_reply(
            0x5151,
            "_adb-tls-connect._tcp",
            "adb-8B2Y0SWD9-vJpVJf",
            "Android.local.",
            42131,
            [192, 0, 2, 199],
        );
        let sender = Ipv4Addr::new(192, 168, 1, 196);
        let (entries, missing) = parse_dns_sd_response(&pkt, "_adb-tls-connect._tcp", Some(sender));
        assert!(missing.is_empty());
        assert_eq!(entries[0], ("adb-8B2Y0SWD9-vJpVJf".into(), "192.168.1.196".into(), 42131));
        assert!(entries.iter().any(|e| e.1 == "192.0.2.199" && e.2 == 42131));
        assert!(entries.iter().any(|e| e.1 == "2001:db8::42" && e.2 == 42131));

        // Malformed cyclic compression pointer and truncated packets must not panic or loop.
        let mut cyclic = vec![0u8; 20];
        cyclic[2] = 0x84; // QR=1
        cyclic[7] = 1; // ANCOUNT=1
        cyclic[12] = 0xC0;
        cyclic[13] = 12; // self-loop
        let (bad_entries, bad_missing) = parse_dns_sd_response(&cyclic, "_adb-tls-pairing._tcp", None);
        assert!(bad_entries.is_empty() && bad_missing.is_empty());
        assert!(parse_dns_sd_response(&[0, 1, 2], "_adb._tcp", None).0.is_empty());
    }

    #[test]
    fn mdns_unicast_loopback_roundtrip() {
        let server = UdpSocket::bind("127.0.0.1:0").expect("bind mock mdns");
        let port = server.local_addr().unwrap().port();
        server.set_read_timeout(Some(Duration::from_millis(800))).unwrap();
        let reply = build_mock_compressed_sd_reply(
            0x5151,
            "_adb-tls-pairing._tcp",
            "studio-test999",
            "Android.local.",
            39871,
            [127, 0, 0, 1],
        );
        let handle = std::thread::spawn(move || {
            let mut buf = [0u8; 1024];
            if let Ok((_, peer)) = server.recv_from(&mut buf) {
                let _ = server.send_to(&reply, peer);
            }
        });
        let hits = discover_adb_service_unicast_mdns_on_port(
            "_adb-tls-pairing._tcp",
            Some("studio-test999"),
            &["127.0.0.1".into()],
            port,
            false,
            700,
            false,
            false,
        );
        let _ = handle.join();
        assert_eq!(hits[0], ("studio-test999".into(), "127.0.0.1".into(), 39871));
        assert!(hits.contains(&("studio-test999".into(), "2001:db8::42".into(), 39871)));
    }
}
