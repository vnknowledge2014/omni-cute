use mdns_sd::{ServiceDaemon, ServiceEvent};
use serde::{Deserialize, Serialize};
use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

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
    #[serde(default)]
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
    #[serde(default)]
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
}

fn default_true() -> bool {
    true
}
fn default_max_size() -> i32 {
    1920
}
fn default_bitrate() -> i32 {
    5_000_000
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

impl Default for StreamPrefs {
    fn default() -> Self {
        Self {
            turn_screen_off: true,
            auto_sync_clipboard: true,
            fit_vm_display: false,
            max_size: 1920,
            bitrate_bps: 5_000_000,
            gpu_preference: "auto".to_string(),
            connection_mode: "udp".to_string(),
            media_audio_mode: 0,
            call_audio_mode: 0,
            audio_sync_delay_ms: 25,
            mic_uplink_enabled: false,
            prefer_bt_hfp: false,
            orientation_mode: 0,
            force_ignore_app_orient: false,
            remote_local_rot: 0,
            use_scrcpy_fallback: false,
            adaptive_bitrate: true,
            multicast_enabled: false,
            multicast_group: default_multicast_group(),
            multicast_video_port: default_multicast_video_port(),
            multicast_audio_port: default_multicast_audio_port(),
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
    pub fn open_default() -> Self {
        let dir = dirs::config_dir()
            .unwrap_or_else(|| dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")))
            .join("pixel-mirror");
        let _ = fs::create_dir_all(&dir);
        Self {
            path: dir.join("devices.json"),
        }
    }

    fn load_state(&self) -> StoredState {
        if let Ok(raw) = fs::read_to_string(&self.path) {
            if let Ok(mut st) = serde_json::from_str::<StoredState>(&raw) {
                if st.node_id.is_empty() {
                    st.node_id = gen_node_id();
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
        if ip.is_empty() {
            return;
        }
        let mut st = self.load_state();
        let now = now_ms();
        let id = format!("{ip}:{port}");
        if let Some(dev) = st.devices.iter_mut().find(|d| d.ip == ip && d.port == port) {
            if !name.is_empty() && (!name.starts_with("Android (") || dev.name.is_empty()) {
                dev.name = name.to_string();
            }
            if !android_ver.is_empty() {
                dev.android_version = normalize_android_ver(android_ver);
            }
            dev.last_seen_ms = now;
        } else {
            st.devices.insert(
                0,
                SavedDevice {
                    id,
                    name: if name.is_empty() {
                        format!("Android ({ip})")
                    } else {
                        name.to_string()
                    },
                    ip: ip.to_string(),
                    port,
                    serial: String::new(),
                    android_version: normalize_android_ver(android_ver),
                    last_seen_ms: now,
                    online: false,
                },
            );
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

pub fn probe_tcp_port(ip: &str, port: u16, timeout_ms: u64) -> bool {
    let Ok(addr) = format!("{ip}:{port}").parse::<SocketAddr>() else {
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
                                for v4 in info.get_addresses_v4() {
                                    if !v4.is_loopback() {
                                        cb(raw_name.clone(), v4.to_string(), port);
                                    }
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
    }
}
