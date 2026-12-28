use serde::{Deserialize, Serialize};
use socket2::{Domain, Protocol, Socket, Type};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const CONTINUITY_DEFAULT_PORT: u16 = 5567;
pub const MAGIC_PXDR: u32 = 0x5058_4452; // "PXDR"
pub const MAGIC_OKAY: u32 = 0x4F4B_4159; // "OKAY"

pub const KIND_CLIP_TEXT: u8 = 1;
pub const KIND_FILE_PUSH: u8 = 2;
pub const KIND_PING: u8 = 3;
pub const KIND_CLIP_IMAGE: u8 = 4;
pub const KIND_URL_HANDOFF: u8 = 5;
pub const KIND_NOTIF_POST: u8 = 6;
pub const KIND_NOTIF_REMOVE: u8 = 7;
pub const KIND_NOTIF_ACTION: u8 = 8;
pub const KIND_GPS_FIX: u8 = 9;
pub const KIND_HAPTIC_EVENT: u8 = 10;
pub const KIND_SECURE_UI: u8 = 11;
pub const KIND_SECURE_UI_ACTION: u8 = 12;

pub const MAX_CLIP_IMAGE_BYTES: u64 = 12 * 1024 * 1024;
pub const MAX_NOTIF_ICON_BYTES: u64 = 131_072;
pub const MAX_SECURE_UI_LEN: u64 = 262_144;

const PEER_TTL_MS: u128 = 15_000;
const BEACON_INTERVAL_MS: u64 = 3_000;

fn default_true() -> bool {
    true
}

fn default_png_mime() -> String {
    "image/png".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeerInfo {
    pub id: String,
    pub name: String,
    pub os: String,
    pub ip: String,
    #[serde(rename = "tcpPort")]
    pub tcp_port: u16,
    #[serde(default)]
    pub role: String,
    #[serde(default, rename = "adbPort")]
    pub adb_port: u16,
    #[serde(default, rename = "relayPort")]
    pub relay_port: u16,
    #[serde(default, rename = "appliancePort")]
    pub appliance_port: u16,
    #[serde(default, rename = "headlessPort")]
    pub headless_port: u16,
    #[serde(default, rename = "privilegeTier")]
    pub privilege_tier: String,
    #[serde(default)]
    pub codename: String,
    #[serde(default)]
    pub manual: bool,
    #[serde(skip)]
    pub last_seen_ms: u128,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct NotificationPayload {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub os: String,
    #[serde(default, rename = "notifKey")]
    pub notif_key: String,
    #[serde(default)]
    pub pkg: String,
    #[serde(default, rename = "appName")]
    pub app_name: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub text: String,
    #[serde(default, rename = "subText")]
    pub sub_text: String,
    #[serde(default, rename = "postTime")]
    pub post_time: u64,
    #[serde(default, rename = "canReply")]
    pub can_reply: bool,
    #[serde(default)]
    pub otp: String,
    #[serde(default = "default_true")]
    pub vibrate: bool,
    #[serde(default)]
    pub category: String,
    #[serde(default, rename = "adbHost")]
    pub adb_host: String,
    #[serde(default, rename = "adbPort")]
    pub adb_port: u16,
    #[serde(skip)]
    pub icon_png: Vec<u8>,
    #[serde(skip)]
    pub from_name: String,
    #[serde(skip)]
    pub from_ip: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct GpsFix {
    #[serde(default)]
    pub lat: f64,
    #[serde(default)]
    pub lon: f64,
    #[serde(default)]
    pub alt: f64,
    #[serde(default)]
    pub acc: f32,
    #[serde(default)]
    pub speed: f32,
    #[serde(default)]
    pub bearing: f32,
    #[serde(default)]
    pub enabled: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContinuityHaptic {
    #[serde(default)]
    pub kind: u8,
    #[serde(default, rename = "durationMs", alias = "duration_ms")]
    pub duration_ms: u16,
    #[serde(default)]
    pub intensity: u8,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecureUiNode {
    #[serde(default)]
    pub id: i32,
    #[serde(default)]
    pub k: String,
    #[serde(default)]
    pub t: String,
    #[serde(default)]
    pub h: String,
    #[serde(default)]
    pub r: String,
    #[serde(default)]
    pub f: bool,
    #[serde(default)]
    pub c: bool,
    #[serde(default)]
    pub e: bool,
    #[serde(default)]
    pub ck: bool,
    #[serde(default)]
    pub b: [i32; 4],
}

impl SecureUiNode {
    pub fn display_label(&self) -> String {
        if !self.t.is_empty() {
            return self.t.clone();
        }
        if !self.h.is_empty() {
            return self.h.clone();
        }
        if !self.r.is_empty() {
            return self.r.clone();
        }
        format!("#{}", self.id)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecureUiSnapshot {
    #[serde(default)]
    pub secure: bool,
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub pkg: String,
    #[serde(default)]
    pub title: String,
    #[serde(default = "default_disp_w")]
    pub w: i32,
    #[serde(default = "default_disp_h")]
    pub h: i32,
    #[serde(default)]
    pub seq: i64,
    #[serde(default)]
    pub nodes: Vec<SecureUiNode>,
}

fn default_disp_w() -> i32 {
    1440
}

fn default_disp_h() -> i32 {
    2960
}

#[derive(Debug, Clone)]
pub enum ContinuityEvent {
    PeersChanged(Vec<PeerInfo>),
    ClipboardReceived {
        from_name: String,
        text: String,
    },
    FileReceived {
        from_name: String,
        path: PathBuf,
        size: u64,
    },
    ImageClipboardReceived {
        from_name: String,
        mime: String,
        width: u32,
        height: u32,
        png_bytes: Vec<u8>,
    },
    UrlHandoffReceived {
        from_name: String,
        url: String,
        title: String,
        auto_open: bool,
    },
    NotifPosted(NotificationPayload),
    NotifRemoved {
        from_name: String,
        notif_key: String,
    },
    NotifActionReceived {
        from_name: String,
        notif_key: String,
        pkg: String,
        action: String,
        reply_text: String,
    },
    GpsFixReceived {
        from_name: String,
        fix: GpsFix,
    },
    HapticReceived {
        from_name: String,
        haptic: ContinuityHaptic,
    },
    SecureUiUpdated {
        from_name: String,
        from_ip: String,
        snapshot: SecureUiSnapshot,
    },
    Status(String),
}

#[derive(Debug, Deserialize, Default)]
#[allow(dead_code)]
struct FrameMeta {
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    os: String,
    #[serde(default)]
    filename: Option<String>,
    #[serde(default = "default_png_mime")]
    mime: String,
    #[serde(default)]
    width: u32,
    #[serde(default)]
    height: u32,
    #[serde(default)]
    title: String,
    #[serde(default, rename = "autoOpen", alias = "auto_open")]
    auto_open: bool,
    #[serde(default, rename = "notifKey")]
    notif_key: String,
    #[serde(default)]
    pkg: String,
    #[serde(default)]
    action: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct BeaconPacket {
    v: u32,
    id: String,
    name: String,
    os: String,
    #[serde(rename = "tcpPort")]
    tcp_port: u16,
    #[serde(default)]
    role: String,
    #[serde(default, rename = "adbPort")]
    adb_port: u16,
    #[serde(default, rename = "relayPort")]
    relay_port: u16,
    #[serde(default, rename = "appliancePort")]
    appliance_port: u16,
    #[serde(default, rename = "headlessPort")]
    headless_port: u16,
    #[serde(default, rename = "privilegeTier")]
    privilege_tier: String,
    #[serde(default)]
    codename: String,
}

pub struct ContinuityPeer {
    self_id: String,
    self_name: String,
    self_os: String,
    download_dir: PathBuf,
    configured_udp_port: u16,
    actual_tcp_port: u16,
    actual_udp_port: u16,
    running: Arc<AtomicBool>,
    peers: Arc<Mutex<HashMap<String, PeerInfo>>>,
    hint_ips: Arc<Mutex<HashSet<String>>>,
    last_clip: Arc<Mutex<String>>,
    last_image_hash: Arc<Mutex<u64>>,
    udp_tx: Option<Arc<UdpSocket>>,
    relay_port: Arc<AtomicU16>,
    on_event: Arc<dyn Fn(ContinuityEvent) + Send + Sync>,
}

impl ContinuityPeer {
    pub fn default_os_name() -> &'static str {
        if cfg!(target_os = "macos") {
            "darwin"
        } else if cfg!(target_os = "windows") {
            "windows"
        } else {
            "linux"
        }
    }

    pub fn default_download_dir() -> PathBuf {
        let base = dirs::download_dir()
            .or_else(|| dirs::home_dir().map(|h| h.join("Downloads")))
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("OmniDrop")
    }

    pub fn start(
        self_id: String,
        self_name: String,
        tcp_port: u16,
        udp_port: u16,
        download_dir: PathBuf,
        on_event: Arc<dyn Fn(ContinuityEvent) + Send + Sync>,
    ) -> io::Result<Self> {
        let _ = std::fs::create_dir_all(&download_dir);

        let tcp_listener = bind_tcp_resilient(tcp_port)?;
        let actual_tcp_port = tcp_listener.local_addr()?.port();

        let udp_sock = bind_udp_resilient(udp_port)?;
        udp_sock.set_read_timeout(Some(Duration::from_millis(900)))?;
        let actual_udp_port = udp_sock.local_addr()?.port();
        if udp_port != 0 && actual_udp_port != udp_port {
            on_event(ContinuityEvent::Status(format!(
                "Cảnh báo: UDP :{udp_port} đang bận, OmniDrop chuyển sang cổng tạm :{actual_udp_port} (tự dò LAN có thể bị hạn chế)"
            )));
        }

        let udp_rx = Arc::new(udp_sock);
        let udp_tx = Arc::clone(&udp_rx);
        let running = Arc::new(AtomicBool::new(true));
        let peers: Arc<Mutex<HashMap<String, PeerInfo>>> = Arc::new(Mutex::new(HashMap::new()));
        let hint_ips: Arc<Mutex<HashSet<String>>> = Arc::new(Mutex::new(HashSet::new()));
        let last_clip = Arc::new(Mutex::new(String::new()));
        let last_image_hash = Arc::new(Mutex::new(0u64));
        let relay_port = Arc::new(AtomicU16::new(0));

        let self_os = Self::default_os_name().to_string();

        // TCP accept loop
        {
            let run = Arc::clone(&running);
            let lc = Arc::clone(&last_clip);
            let lih = Arc::clone(&last_image_hash);
            let dl = download_dir.clone();
            let ev_cb = Arc::clone(&on_event);
            let _ = tcp_listener.set_nonblocking(false);
            std::thread::Builder::new()
                .name("pxdr-tcp-srv".into())
                .spawn(move || {
                    let _ = tcp_listener.set_nonblocking(true);
                    while run.load(Ordering::Relaxed) {
                        match tcp_listener.accept() {
                            Ok((stream, _)) => {
                                let _ = stream.set_nonblocking(false);
                                let lc2 = Arc::clone(&lc);
                                let lih2 = Arc::clone(&lih);
                                let dl2 = dl.clone();
                                let cb2 = Arc::clone(&ev_cb);
                                std::thread::spawn(move || {
                                    let _ = handle_incoming_tcp(stream, &lc2, &lih2, &dl2, &*cb2);
                                });
                            }
                            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                                std::thread::sleep(Duration::from_millis(35));
                            }
                            Err(_) => break,
                        }
                    }
                })
                .ok();
        }

        // UDP rx loop
        {
            let run = Arc::clone(&running);
            let sock = Arc::clone(&udp_rx);
            let sid = self_id.clone();
            let pm = Arc::clone(&peers);
            let cb = Arc::clone(&on_event);
            std::thread::Builder::new()
                .name("pxdr-udp-rx".into())
                .spawn(move || {
                    let mut buf = [0u8; 2048];
                    while run.load(Ordering::Relaxed) {
                        match sock.recv_from(&mut buf) {
                            Ok((n, src)) => {
                                if let Ok(beacon) = serde_json::from_slice::<BeaconPacket>(&buf[..n]) {
                                    if beacon.id.is_empty() || beacon.id == sid || beacon.tcp_port == 0 {
                                        continue;
                                    }
                                    if let IpAddr::V4(v4) = src.ip() {
                                        if v4.is_loopback() {
                                            continue;
                                        }
                                        let ip = v4.to_string();
                                        let now = now_ms();
                                        let mut guard = pm.lock().unwrap();
                                        let prev = guard.get(&beacon.id).cloned();
                                        let mut manual_removed = false;
                                        let dead_manuals: Vec<String> = guard
                                            .iter()
                                            .filter(|(k, v)| v.manual && v.ip == ip && *k != &beacon.id)
                                            .map(|(k, _)| k.clone())
                                            .collect();
                                        for k in dead_manuals {
                                            guard.remove(&k);
                                            manual_removed = true;
                                        }
                                        let next = PeerInfo {
                                            id: beacon.id.clone(),
                                            name: if beacon.name.is_empty() { ip.clone() } else { beacon.name },
                                            os: if beacon.os.is_empty() { "unknown".into() } else { beacon.os },
                                            ip,
                                            tcp_port: beacon.tcp_port,
                                            role: beacon.role,
                                            adb_port: beacon.adb_port,
                                            relay_port: beacon.relay_port,
                                            appliance_port: beacon.appliance_port,
                                            headless_port: beacon.headless_port,
                                            privilege_tier: beacon.privilege_tier,
                                            codename: beacon.codename,
                                            manual: false,
                                            last_seen_ms: now,
                                        };
                                        let changed = manual_removed
                                            || match prev {
                                                None => true,
                                                Some(p) => {
                                                    p.ip != next.ip
                                                        || p.tcp_port != next.tcp_port
                                                        || p.name != next.name
                                                        || p.role != next.role
                                                        || p.adb_port != next.adb_port
                                                        || p.relay_port != next.relay_port
                                                        || p.appliance_port != next.appliance_port
                                                        || p.headless_port != next.headless_port
                                                        || p.privilege_tier != next.privilege_tier
                                                        || p.codename != next.codename
                                                }
                                            };
                                        guard.insert(beacon.id, next);
                                        let snapshot = if changed { Some(sorted_peers(&guard)) } else { None };
                                        drop(guard);
                                        if let Some(list) = snapshot {
                                            cb(ContinuityEvent::PeersChanged(list));
                                        }
                                    }
                                }
                            }
                            Err(e) if e.kind() == io::ErrorKind::WouldBlock || e.kind() == io::ErrorKind::TimedOut => {
                                prune_expired(&pm, &*cb);
                            }
                            Err(_) => {
                                if !run.load(Ordering::Relaxed) {
                                    break;
                                }
                            }
                        }
                    }
                })
                .ok();
        }

        // UDP beacon loop
        {
            let run = Arc::clone(&running);
            let sock = Arc::clone(&udp_tx);
            let sid = self_id.clone();
            let sname = self_name.clone();
            let sos = self_os.clone();
            let pm = Arc::clone(&peers);
            let hints = Arc::clone(&hint_ips);
            let cb = Arc::clone(&on_event);
            let rp_tx = Arc::clone(&relay_port);
            let target_port = if udp_port == 0 { actual_udp_port } else { udp_port };
            std::thread::Builder::new()
                .name("pxdr-udp-tx".into())
                .spawn(move || {
                    while run.load(Ordering::Relaxed) {
                        send_beacon(
                            &sock,
                            target_port,
                            &sid,
                            &sname,
                            &sos,
                            actual_tcp_port,
                            rp_tx.load(Ordering::Relaxed),
                            &hints,
                        );
                        prune_expired(&pm, &*cb);
                        std::thread::sleep(Duration::from_millis(BEACON_INTERVAL_MS));
                    }
                })
                .ok();
        }

        Ok(Self {
            self_id,
            self_name,
            self_os,
            download_dir,
            configured_udp_port: if udp_port == 0 { actual_udp_port } else { udp_port },
            actual_tcp_port,
            actual_udp_port,
            running,
            peers,
            hint_ips,
            last_clip,
            last_image_hash,
            udp_tx: Some(udp_tx),
            relay_port,
            on_event,
        })
    }

    pub fn set_relay_port(&self, port: u16) {
        self.relay_port.store(port, Ordering::Relaxed);
    }

    pub fn bound_tcp_port(&self) -> u16 {
        self.actual_tcp_port
    }

    pub fn bound_udp_port(&self) -> u16 {
        self.actual_udp_port
    }

    pub fn add_hint_ip(&self, ip: &str) {
        if !ip.is_empty() && !ip.starts_with("127.") {
            self.hint_ips.lock().unwrap().insert(ip.to_string());
        }
    }

    pub fn announce_now(&self) {
        if let Some(sock) = &self.udp_tx {
            send_beacon(
                sock,
                self.configured_udp_port,
                &self.self_id,
                &self.self_name,
                &self.self_os,
                self.actual_tcp_port,
                self.relay_port.load(Ordering::Relaxed),
                &self.hint_ips,
            );
        }
    }

    pub fn get_peers(&self) -> Vec<PeerInfo> {
        let mut g = self.peers.lock().unwrap();
        let now = now_ms();
        g.retain(|_, v| v.manual || now.saturating_sub(v.last_seen_ms) <= PEER_TTL_MS);
        sorted_peers(&g)
    }

    pub fn add_manual_peer(&self, id: String, name: String, os: String, ip: String, tcp_port: u16) {
        if id == self.self_id || ip.is_empty() || tcp_port == 0 {
            return;
        }
        let snapshot = {
            let mut g = self.peers.lock().unwrap();
            g.insert(
                id.clone(),
                PeerInfo {
                    id,
                    name,
                    os,
                    ip,
                    tcp_port,
                    role: String::new(),
                    adb_port: 0,
                    relay_port: 0,
                    appliance_port: 0,
                    headless_port: 0,
                    privilege_tier: String::new(),
                    codename: String::new(),
                    manual: true,
                    last_seen_ms: now_ms(),
                },
            );
            sorted_peers(&g)
        };
        (self.on_event)(ContinuityEvent::PeersChanged(snapshot));
    }

    pub fn broadcast_clipboard(&self, text: &str) {
        self.broadcast_clipboard_excluding(text, "");
    }

    pub fn broadcast_clipboard_excluding(&self, text: &str, exclude_ip: &str) {
        if !self.running.load(Ordering::Relaxed) || text.is_empty() || text.len() > 1_048_576 {
            return;
        }
        {
            let mut lc = self.last_clip.lock().unwrap();
            if *lc == text {
                return;
            }
            *lc = text.to_string();
        }
        let peers = self.get_peers();
        for p in peers {
            if !exclude_ip.is_empty() && p.ip == exclude_ip {
                continue;
            }
            let sid = self.self_id.clone();
            let sname = self.self_name.clone();
            let sos = self.self_os.clone();
            let txt = text.as_bytes().to_vec();
            std::thread::spawn(move || {
                let _ = send_frame_raw(
                    &p.ip,
                    p.tcp_port,
                    KIND_CLIP_TEXT,
                    &sid,
                    &sname,
                    &sos,
                    None,
                    txt.len() as u64,
                    &mut &txt[..],
                );
            });
        }
    }

    pub fn send_clipboard_to(&self, ip: &str, port: u16, text: &str) -> io::Result<()> {
        if text.is_empty() {
            return Ok(());
        }
        *self.last_clip.lock().unwrap() = text.to_string();
        let bytes = text.as_bytes();
        send_frame_raw(
            ip,
            port,
            KIND_CLIP_TEXT,
            &self.self_id,
            &self.self_name,
            &self.self_os,
            None,
            bytes.len() as u64,
            &mut &bytes[..],
        )
    }

    pub fn send_file_path(&self, ip: &str, port: u16, file_path: &Path) -> io::Result<()> {
        let filename = file_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("shared.bin");
        let safe = sanitize_filename(filename);
        let mut f = File::open(file_path)?;
        let len = f.metadata()?.len();
        send_frame_raw(
            ip,
            port,
            KIND_FILE_PUSH,
            &self.self_id,
            &self.self_name,
            &self.self_os,
            Some(&safe),
            len,
            &mut f,
        )
    }

    pub fn send_bytes_as_file(&self, ip: &str, port: u16, filename: &str, data: &[u8]) -> io::Result<()> {
        let safe = sanitize_filename(filename);
        send_frame_raw(
            ip,
            port,
            KIND_FILE_PUSH,
            &self.self_id,
            &self.self_name,
            &self.self_os,
            Some(&safe),
            data.len() as u64,
            &mut &data[..],
        )
    }

    pub fn broadcast_image_clipboard(&self, png_bytes: &[u8], width: u32, height: u32) {
        if !self.running.load(Ordering::Relaxed)
            || png_bytes.is_empty()
            || (png_bytes.len() as u64) > MAX_CLIP_IMAGE_BYTES
        {
            return;
        }
        let h = fnv1a64(png_bytes);
        {
            let mut lh = self.last_image_hash.lock().unwrap();
            if *lh == h {
                return;
            }
            *lh = h;
        }
        let peers = self.get_peers();
        for p in peers {
            let sid = self.self_id.clone();
            let sname = self.self_name.clone();
            let sos = self.self_os.clone();
            let data = png_bytes.to_vec();
            std::thread::spawn(move || {
                let meta = serde_json::json!({
                    "id": sid,
                    "name": sname,
                    "os": sos,
                    "mime": "image/png",
                    "width": width,
                    "height": height,
                });
                let _ = send_frame_json(&p.ip, p.tcp_port, KIND_CLIP_IMAGE, &meta, data.len() as u64, &mut &data[..]);
            });
        }
    }

    pub fn send_image_clipboard(
        &self,
        ip: &str,
        port: u16,
        png_bytes: &[u8],
        width: u32,
        height: u32,
    ) -> io::Result<()> {
        if png_bytes.is_empty() || (png_bytes.len() as u64) > MAX_CLIP_IMAGE_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "PNG image clipboard empty or exceeds 12MB limit",
            ));
        }
        *self.last_image_hash.lock().unwrap() = fnv1a64(png_bytes);
        let meta = serde_json::json!({
            "id": self.self_id,
            "name": self.self_name,
            "os": self.self_os,
            "mime": "image/png",
            "width": width,
            "height": height,
        });
        send_frame_json(ip, port, KIND_CLIP_IMAGE, &meta, png_bytes.len() as u64, &mut &png_bytes[..])
    }

    pub fn record_local_image_hash(&self, png_bytes: &[u8]) {
        if !png_bytes.is_empty() {
            *self.last_image_hash.lock().unwrap() = fnv1a64(png_bytes);
        }
    }

    pub fn send_url_handoff(
        &self,
        ip: &str,
        port: u16,
        url: &str,
        title: &str,
        auto_open: bool,
    ) -> io::Result<()> {
        let bytes = url.as_bytes();
        let meta = serde_json::json!({
            "id": self.self_id,
            "name": self.self_name,
            "os": self.self_os,
            "title": title,
            "autoOpen": auto_open,
        });
        send_frame_json(ip, port, KIND_URL_HANDOFF, &meta, bytes.len() as u64, &mut &bytes[..])
    }

    pub fn send_notif_post(&self, ip: &str, port: u16, notif: &NotificationPayload) -> io::Result<()> {
        let mut n = notif.clone();
        if n.id.is_empty() {
            n.id = self.self_id.clone();
        }
        if n.name.is_empty() {
            n.name = self.self_name.clone();
        }
        if n.os.is_empty() {
            n.os = self.self_os.clone();
        }
        let meta = serde_json::to_value(&n)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        let icon = n.icon_png.as_slice();
        send_frame_json(ip, port, KIND_NOTIF_POST, &meta, icon.len() as u64, &mut &icon[..])
    }

    pub fn send_notif_remove(&self, ip: &str, port: u16, notif_key: &str) -> io::Result<()> {
        let meta = serde_json::json!({
            "id": self.self_id,
            "name": self.self_name,
            "os": self.self_os,
            "notifKey": notif_key,
        });
        send_frame_json(ip, port, KIND_NOTIF_REMOVE, &meta, 0, &mut io::empty())
    }

    pub fn broadcast_notif_remove(&self, notif_key: &str) {
        if !self.running.load(Ordering::Relaxed) || notif_key.is_empty() {
            return;
        }
        for p in self.get_peers() {
            let sid = self.self_id.clone();
            let sname = self.self_name.clone();
            let sos = self.self_os.clone();
            let key = notif_key.to_string();
            std::thread::spawn(move || {
                let meta = serde_json::json!({
                    "id": sid,
                    "name": sname,
                    "os": sos,
                    "notifKey": key,
                });
                let _ = send_frame_json(&p.ip, p.tcp_port, KIND_NOTIF_REMOVE, &meta, 0, &mut io::empty());
            });
        }
    }

    pub fn send_notif_action(
        &self,
        ip: &str,
        port: u16,
        notif_key: &str,
        pkg: &str,
        action: &str,
        reply_text: Option<&str>,
    ) -> io::Result<()> {
        let meta = serde_json::json!({
            "id": self.self_id,
            "name": self.self_name,
            "os": self.self_os,
            "notifKey": notif_key,
            "pkg": pkg,
            "action": action,
        });
        let payload = reply_text.unwrap_or("").as_bytes();
        send_frame_json(
            ip,
            port,
            KIND_NOTIF_ACTION,
            &meta,
            payload.len() as u64,
            &mut &payload[..],
        )
    }

    pub fn send_gps_fix(&self, ip: &str, port: u16, fix: GpsFix) -> io::Result<()> {
        let meta = serde_json::json!({
            "id": self.self_id,
            "name": self.self_name,
            "os": self.self_os,
            "lat": fix.lat,
            "lon": fix.lon,
            "alt": fix.alt,
            "acc": fix.acc,
            "speed": fix.speed,
            "bearing": fix.bearing,
            "enabled": fix.enabled,
        });
        send_frame_json(ip, port, KIND_GPS_FIX, &meta, 0, &mut io::empty())
    }

    pub fn send_haptic_event(
        &self,
        ip: &str,
        port: u16,
        kind: u8,
        duration_ms: u16,
        intensity: u8,
    ) -> io::Result<()> {
        let meta = serde_json::json!({
            "id": self.self_id,
            "name": self.self_name,
            "os": self.self_os,
            "kind": kind,
            "durationMs": duration_ms,
            "intensity": intensity,
        });
        send_frame_json(ip, port, KIND_HAPTIC_EVENT, &meta, 0, &mut io::empty())
    }

    pub fn send_ping(&self, ip: &str, port: u16) -> io::Result<()> {
        let meta = serde_json::json!({
            "id": self.self_id,
            "name": self.self_name,
            "os": self.self_os,
        });
        send_frame_json(ip, port, KIND_PING, &meta, 0, &mut io::empty())
    }

    pub fn send_secure_ui_action(
        &self,
        ip: &str,
        port: u16,
        action: &str,
        node_id: i32,
        nx: f64,
        ny: f64,
        submit: bool,
        global_action: i32,
        secret_text: &str,
    ) -> io::Result<()> {
        let payload = secret_text.as_bytes();
        let meta = serde_json::json!({
            "id": self.self_id,
            "name": self.self_name,
            "os": self.self_os,
            "tcpPort": self.actual_tcp_port,
            "action": action,
            "nodeId": node_id,
            "nx": nx,
            "ny": ny,
            "submit": submit,
            "globalAction": global_action,
        });
        send_frame_json(
            ip,
            port,
            KIND_SECURE_UI_ACTION,
            &meta,
            payload.len() as u64,
            &mut &payload[..],
        )
    }

    pub fn download_dir(&self) -> &Path {
        &self.download_dir
    }

    pub fn stop(&self) {
        self.running.store(false, Ordering::SeqCst);
    }
}

impl Drop for ContinuityPeer {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn send_frame_raw(
    ip: &str,
    port: u16,
    kind: u8,
    self_id: &str,
    self_name: &str,
    self_os: &str,
    filename: Option<&str>,
    data_len: u64,
    reader: &mut dyn Read,
) -> io::Result<()> {
    let mut meta_obj = serde_json::json!({
        "id": self_id,
        "name": self_name,
        "os": self_os,
    });
    if let Some(f) = filename {
        meta_obj["filename"] = serde_json::Value::String(f.to_string());
    }
    send_frame_json(ip, port, kind, &meta_obj, data_len, reader)
}

pub fn send_frame_json(
    ip: &str,
    port: u16,
    kind: u8,
    meta_obj: &serde_json::Value,
    data_len: u64,
    reader: &mut dyn Read,
) -> io::Result<()> {
    let host = if ip.contains(':') && !ip.starts_with('[') {
        format!("[{ip}]:{port}")
    } else {
        format!("{ip}:{port}")
    };
    let addr: SocketAddr = host
        .parse()
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, format!("Bad peer addr: {e}")))?;
    let mut sock = TcpStream::connect_timeout(&addr, Duration::from_secs(4))?;
    let _ = sock.set_nodelay(true);
    let _ = sock.set_read_timeout(Some(Duration::from_secs(30)));
    let _ = sock.set_write_timeout(Some(Duration::from_secs(30)));

    let meta_bytes = meta_obj.to_string().into_bytes();

    let mut hdr = Vec::with_capacity(9 + meta_bytes.len() + 8);
    hdr.extend_from_slice(&MAGIC_PXDR.to_be_bytes());
    hdr.push(kind);
    hdr.extend_from_slice(&(meta_bytes.len() as u32).to_be_bytes());
    hdr.extend_from_slice(&meta_bytes);
    hdr.extend_from_slice(&data_len.to_be_bytes());
    sock.write_all(&hdr)?;

    let mut buf = [0u8; 32 * 1024];
    let mut rem = data_len;
    while rem > 0 {
        let take = buf.len().min(rem as usize);
        let n = reader.read(&mut buf[..take])?;
        if n == 0 {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "EOF reading file payload"));
        }
        sock.write_all(&buf[..n])?;
        rem -= n as u64;
    }
    sock.flush()?;

    let mut ack = [0u8; 4];
    sock.read_exact(&mut ack)?;
    let reply = u32::from_be_bytes(ack);
    if reply != MAGIC_OKAY {
        return Err(io::Error::new(
            io::ErrorKind::Other,
            format!("Peer rejected transfer: 0x{reply:08x}"),
        ));
    }
    Ok(())
}

fn handle_incoming_tcp(
    mut stream: TcpStream,
    last_clip: &Mutex<String>,
    last_image_hash: &Mutex<u64>,
    download_dir: &Path,
    on_event: &(dyn Fn(ContinuityEvent) + Send + Sync),
) -> io::Result<()> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let peer_ip = stream.peer_addr().map(|a| a.ip().to_string()).unwrap_or_default();

    let mut hdr = [0u8; 9];
    stream.read_exact(&mut hdr)?;
    let magic = u32::from_be_bytes(hdr[0..4].try_into().unwrap());
    if magic != MAGIC_PXDR {
        return Ok(());
    }
    let kind = hdr[4];
    let meta_len = u32::from_be_bytes(hdr[5..9].try_into().unwrap()) as usize;
    if meta_len > 65536 {
        return Ok(());
    }
    let mut meta_bytes = vec![0u8; meta_len];
    if meta_len > 0 {
        stream.read_exact(&mut meta_bytes)?;
    }
    let meta: FrameMeta = serde_json::from_slice(&meta_bytes).unwrap_or_default();
    let from_name = if meta.name.is_empty() {
        peer_ip.clone()
    } else {
        meta.name.clone()
    };

    let mut len_bytes = [0u8; 8];
    stream.read_exact(&mut len_bytes)?;
    let data_len = u64::from_be_bytes(len_bytes);

    if kind == KIND_CLIP_TEXT {
        if data_len <= 1_048_576 {
            let mut body = vec![0u8; data_len as usize];
            if !body.is_empty() {
                stream.read_exact(&mut body)?;
            }
            let text = String::from_utf8_lossy(&body).to_string();
            let emit = {
                let mut lc = last_clip.lock().unwrap();
                if !text.is_empty() && *lc != text {
                    *lc = text.clone();
                    true
                } else {
                    false
                }
            };
            if emit {
                on_event(ContinuityEvent::ClipboardReceived {
                    from_name,
                    text,
                });
            }
        }
    } else if kind == KIND_FILE_PUSH {
        let _ = std::fs::create_dir_all(download_dir);
        let safe_name = sanitize_filename(meta.filename.as_deref().unwrap_or("shared.bin"));
        let dst_path = unique_target_path(download_dir, &safe_name);
        let mut out_file = File::create(&dst_path)?;
        let mut buf = [0u8; 32 * 1024];
        let mut rem = data_len;
        while rem > 0 {
            let take = buf.len().min(rem as usize);
            let n = stream.read(&mut buf[..take])?;
            if n == 0 {
                return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "EOF receiving Continuity file"));
            }
            out_file.write_all(&buf[..n])?;
            rem -= n as u64;
        }
        out_file.flush()?;
        on_event(ContinuityEvent::FileReceived {
            from_name,
            path: dst_path,
            size: data_len,
        });
    } else if kind == KIND_CLIP_IMAGE {
        if data_len > 0 && data_len <= MAX_CLIP_IMAGE_BYTES {
            let mut body = vec![0u8; data_len as usize];
            stream.read_exact(&mut body)?;
            let h = fnv1a64(&body);
            let emit = {
                let mut lh = last_image_hash.lock().unwrap();
                if *lh != h {
                    *lh = h;
                    true
                } else {
                    false
                }
            };
            if emit {
                on_event(ContinuityEvent::ImageClipboardReceived {
                    from_name,
                    mime: if meta.mime.is_empty() {
                        "image/png".to_string()
                    } else {
                        meta.mime
                    },
                    width: meta.width,
                    height: meta.height,
                    png_bytes: body,
                });
            }
        }
    } else if kind == KIND_URL_HANDOFF {
        if data_len <= 65_536 {
            let mut body = vec![0u8; data_len as usize];
            if !body.is_empty() {
                stream.read_exact(&mut body)?;
            }
            let url = String::from_utf8_lossy(&body).trim().to_string();
            if !url.is_empty() {
                on_event(ContinuityEvent::UrlHandoffReceived {
                    from_name,
                    url,
                    title: meta.title,
                    auto_open: meta.auto_open,
                });
            }
        }
    } else if kind == KIND_NOTIF_POST {
        let mut notif: NotificationPayload = serde_json::from_slice(&meta_bytes).unwrap_or_default();
        notif.from_name = from_name;
        notif.from_ip = peer_ip;
        if data_len > 0 && data_len <= MAX_NOTIF_ICON_BYTES {
            let mut icon = vec![0u8; data_len as usize];
            stream.read_exact(&mut icon)?;
            notif.icon_png = icon;
        } else if data_len > 0 {
            drain_stream(&mut stream, data_len.min(1_048_576))?;
        }
        on_event(ContinuityEvent::NotifPosted(notif));
    } else if kind == KIND_NOTIF_REMOVE {
        if data_len > 0 && data_len <= 65_536 {
            drain_stream(&mut stream, data_len)?;
        }
        if !meta.notif_key.is_empty() {
            on_event(ContinuityEvent::NotifRemoved {
                from_name,
                notif_key: meta.notif_key,
            });
        }
    } else if kind == KIND_NOTIF_ACTION {
        let mut reply_text = String::new();
        if data_len > 0 && data_len <= 65_536 {
            let mut body = vec![0u8; data_len as usize];
            stream.read_exact(&mut body)?;
            reply_text = String::from_utf8_lossy(&body).to_string();
        }
        on_event(ContinuityEvent::NotifActionReceived {
            from_name,
            notif_key: meta.notif_key,
            pkg: meta.pkg,
            action: meta.action,
            reply_text,
        });
    } else if kind == KIND_GPS_FIX {
        if data_len > 0 && data_len <= 65_536 {
            drain_stream(&mut stream, data_len)?;
        }
        let fix: GpsFix = serde_json::from_slice(&meta_bytes).unwrap_or_default();
        on_event(ContinuityEvent::GpsFixReceived { from_name, fix });
    } else if kind == KIND_HAPTIC_EVENT {
        if data_len > 0 && data_len <= 65_536 {
            drain_stream(&mut stream, data_len)?;
        }
        let haptic: ContinuityHaptic = serde_json::from_slice(&meta_bytes).unwrap_or_default();
        on_event(ContinuityEvent::HapticReceived { from_name, haptic });
    } else if kind == KIND_SECURE_UI {
        if data_len > 0 && data_len <= MAX_SECURE_UI_LEN {
            let mut body = vec![0u8; data_len as usize];
            stream.read_exact(&mut body)?;
            if let Ok(mut snapshot) = serde_json::from_slice::<SecureUiSnapshot>(&body) {
                if snapshot.w <= 0 {
                    snapshot.w = 1440;
                }
                if snapshot.h <= 0 {
                    snapshot.h = 2960;
                }
                on_event(ContinuityEvent::SecureUiUpdated {
                    from_name,
                    from_ip: peer_ip,
                    snapshot,
                });
            }
        } else if data_len > 0 {
            drain_stream(&mut stream, data_len.min(1_048_576))?;
        }
    } else if data_len > 0 && data_len <= 65_536 {
        drain_stream(&mut stream, data_len)?;
    }

    stream.write_all(&MAGIC_OKAY.to_be_bytes())?;
    stream.flush()?;
    Ok(())
}

fn drain_stream(stream: &mut TcpStream, mut rem: u64) -> io::Result<()> {
    let mut buf = [0u8; 4096];
    while rem > 0 {
        let take = buf.len().min(rem as usize);
        let n = stream.read(&mut buf[..take])?;
        if n == 0 {
            break;
        }
        rem -= n as u64;
    }
    Ok(())
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

fn send_beacon(
    sock: &UdpSocket,
    target_port: u16,
    sid: &str,
    sname: &str,
    sos: &str,
    tcp_port: u16,
    relay_port: u16,
    hints: &Mutex<HashSet<String>>,
) {
    let pkt = BeaconPacket {
        v: 2,
        id: sid.to_string(),
        name: sname.to_string(),
        os: sos.to_string(),
        tcp_port,
        role: "desktop".to_string(),
        adb_port: 0,
        relay_port,
        appliance_port: 0,
        headless_port: 0,
        privilege_tier: String::new(),
        codename: String::new(),
    };
    let Ok(bytes) = serde_json::to_vec(&pkt) else {
        return;
    };

    let mut targets: HashSet<Ipv4Addr> = HashSet::new();
    targets.insert(Ipv4Addr::BROADCAST);

    if let Ok(ifaces) = if_addrs::get_if_addrs() {
        for iface in ifaces {
            if iface.is_loopback() {
                continue;
            }
            let n = iface.name.as_str();
            if n.starts_with("tun") || n.starts_with("utun") || n.starts_with("ppp") || n.starts_with("wg") {
                continue;
            }
            if let if_addrs::IfAddr::V4(v4) = iface.addr {
                if let Some(bcast) = v4.broadcast {
                    targets.insert(bcast);
                } else {
                    let ip_u32 = u32::from(v4.ip);
                    let mask_u32 = u32::from(v4.netmask);
                    targets.insert(Ipv4Addr::from(ip_u32 | !mask_u32));
                }
            }
        }
    }

    for h in hints.lock().unwrap().iter() {
        if let Ok(ip) = h.parse::<Ipv4Addr>() {
            targets.insert(ip);
        }
    }

    for ip in targets {
        let _ = sock.send_to(&bytes, SocketAddr::from((ip, target_port)));
    }
}

fn prune_expired(peers: &Mutex<HashMap<String, PeerInfo>>, cb: &(dyn Fn(ContinuityEvent) + Send + Sync)) {
    let now = now_ms();
    let changed = {
        let mut g = peers.lock().unwrap();
        let before = g.len();
        g.retain(|_, v| v.manual || now.saturating_sub(v.last_seen_ms) <= PEER_TTL_MS);
        if g.len() != before {
            Some(sorted_peers(&g))
        } else {
            None
        }
    };
    if let Some(list) = changed {
        cb(ContinuityEvent::PeersChanged(list));
    }
}

fn sorted_peers(map: &HashMap<String, PeerInfo>) -> Vec<PeerInfo> {
    let mut out: Vec<PeerInfo> = map.values().cloned().collect();
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

fn unique_target_path(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let stem = Path::new(name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let ext = Path::new(name).extension().and_then(|s| s.to_str());
    for i in 1..1000 {
        let cand_name = match ext {
            Some(e) => format!("{stem}_{i}.{e}"),
            None => format!("{stem}_{i}"),
        };
        let p = dir.join(cand_name);
        if !p.exists() {
            return p;
        }
    }
    dir.join(format!("{}_{}", now_ms(), name))
}

pub fn sanitize_filename(raw: &str) -> String {
    let normalized = raw.replace('\\', "/");
    let base = normalized.rsplit('/').next().unwrap_or("shared.bin");
    let clean: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ' ') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = clean.trim().to_string();
    if trimmed.is_empty() {
        format!("shared_{}.bin", now_ms())
    } else {
        trimmed
    }
}

fn bind_tcp_resilient(port: u16) -> io::Result<TcpListener> {
    let make = |p: u16| -> io::Result<TcpListener> {
        let s = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP))?;
        s.set_reuse_address(true)?;
        s.bind(&SocketAddr::from(([0, 0, 0, 0], p)).into())?;
        s.listen(16)?;
        Ok(s.into())
    };
    match make(port) {
        Ok(l) => Ok(l),
        Err(e) if port != 0 && e.kind() == io::ErrorKind::AddrInUse => make(0),
        Err(e) => Err(e),
    }
}

fn bind_udp_resilient(port: u16) -> io::Result<UdpSocket> {
    let make = |p: u16| -> io::Result<UdpSocket> {
        let s = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
        s.set_reuse_address(true)?;
        #[cfg(unix)]
        {
            let _ = s.set_reuse_port(true);
        }
        s.set_broadcast(true)?;
        s.bind(&SocketAddr::from(([0, 0, 0, 0], p)).into())?;
        Ok(s.into())
    };
    match make(port) {
        Ok(u) => Ok(u),
        Err(e) if port != 0 && e.kind() == io::ErrorKind::AddrInUse => make(0),
        Err(e) => Err(e),
    }
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn continuity_clip_and_file_roundtrip() {
        let tmp = std::env::temp_dir().join(format!("pxdr-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let (tx_clip, rx_clip) = mpsc::channel();
        let (tx_file, rx_file) = mpsc::channel();

        let peer_b = ContinuityPeer::start(
            "node_b".into(),
            "LinuxHost".into(),
            0,
            0,
            tmp.clone(),
            Arc::new(move |ev| match ev {
                ContinuityEvent::ClipboardReceived { from_name, text } => {
                    let _ = tx_clip.send((from_name, text));
                }
                ContinuityEvent::FileReceived { from_name, path, size } => {
                    let _ = tx_file.send((from_name, path, size));
                }
                _ => {}
            }),
        )
        .unwrap();

        let peer_a = ContinuityPeer::start(
            "node_a".into(),
            "MacHost".into(),
            0,
            0,
            tmp.join("a"),
            Arc::new(|_| {}),
        )
        .unwrap();

        peer_a.add_manual_peer(
            "node_b".into(),
            "LinuxHost".into(),
            "linux".into(),
            "127.0.0.1".into(),
            peer_b.bound_tcp_port(),
        );
        peer_a.broadcast_clipboard("Universal Clipboard OK");
        let (from, clip) = rx_clip.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(from, "MacHost");
        assert_eq!(clip, "Universal Clipboard OK");

        let payload: Vec<u8> = (0..32768).map(|i| ((i * 19 + 3) & 0xFF) as u8).collect();
        peer_a
            .send_bytes_as_file("127.0.0.1", peer_b.bound_tcp_port(), "../../etc/photo.png", &payload)
            .unwrap();
        let (f_from, path, size) = rx_file.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(f_from, "MacHost");
        assert_eq!(size, payload.len() as u64);
        assert_eq!(path.file_name().unwrap().to_str().unwrap(), "photo.png");
        assert_eq!(std::fs::read(&path).unwrap(), payload);

        peer_a.stop();
        peer_b.stop();
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn continuity_pxdr_v2_all_kinds_roundtrip() {
        let tmp = std::env::temp_dir().join(format!("pxdr-v2-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let (tx, rx) = mpsc::channel::<ContinuityEvent>();

        let peer_b = ContinuityPeer::start(
            "node_b_v2".into(),
            "DesktopB".into(),
            0,
            0,
            tmp.clone(),
            Arc::new(move |ev| {
                let _ = tx.send(ev);
            }),
        )
        .unwrap();

        let peer_a = ContinuityPeer::start(
            "node_a_v2".into(),
            "AgentPhone".into(),
            0,
            0,
            tmp.join("a"),
            Arc::new(|_| {}),
        )
        .unwrap();

        let b_port = peer_b.bound_tcp_port();

        // Verify beacon camelCase JSON schema
        let beacon_json = serde_json::to_string(&BeaconPacket {
            v: 2,
            id: "agent-1".into(),
            name: "AndroidPhone".into(),
            os: "android".into(),
            tcp_port: 5567,
            role: "agent".into(),
            adb_port: 5555,
            relay_port: 0,
            appliance_port: 0,
            headless_port: 0,
            privilege_tier: String::new(),
            codename: String::new(),
        })
        .unwrap();
        assert!(beacon_json.contains("\"tcpPort\":5567"));
        assert!(beacon_json.contains("\"adbPort\":5555"));
        assert!(beacon_json.contains("\"role\":\"agent\""));

        // 1. KIND_PING
        peer_a.send_ping("127.0.0.1", b_port).unwrap();

        // 2. KIND_CLIP_IMAGE
        let fake_png = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3, 4];
        peer_a.send_image_clipboard("127.0.0.1", b_port, &fake_png, 128, 64).unwrap();
        // Loop guard: identical image sent again should be deduplicated on peer_b
        peer_a.send_image_clipboard("127.0.0.1", b_port, &fake_png, 128, 64).unwrap();

        match rx.recv_timeout(Duration::from_secs(2)).unwrap() {
            ContinuityEvent::ImageClipboardReceived { from_name, mime, width, height, png_bytes } => {
                assert_eq!(from_name, "AgentPhone");
                assert_eq!(mime, "image/png");
                assert_eq!(width, 128);
                assert_eq!(height, 64);
                assert_eq!(png_bytes, fake_png);
            }
            other => panic!("Expected ImageClipboardReceived, got {other:?}"),
        }

        // 3. KIND_URL_HANDOFF (plus snake_case alias check)
        peer_a
            .send_url_handoff("127.0.0.1", b_port, "https://example.org/docs", "Docs", true)
            .unwrap();
        match rx.recv_timeout(Duration::from_secs(2)).unwrap() {
            ContinuityEvent::UrlHandoffReceived { from_name, url, title, auto_open } => {
                assert_eq!(from_name, "AgentPhone");
                assert_eq!(url, "https://example.org/docs");
                assert_eq!(title, "Docs");
                assert!(auto_open);
            }
            other => panic!("Expected UrlHandoffReceived, got {other:?}"),
        }
        let alias_meta: FrameMeta = serde_json::from_str(r#"{"title":"Alias","auto_open":true}"#).unwrap();
        assert!(alias_meta.auto_open);

        // 4. KIND_NOTIF_POST (with camelCase fields & 48x48 PNG icon bytes)
        let notif = NotificationPayload {
            notif_key: "0|com.msg|101".into(),
            pkg: "com.msg".into(),
            app_name: "Messages".into(),
            title: "OTP Verification".into(),
            text: "Your code is 482910".into(),
            sub_text: "SMS".into(),
            post_time: 1_700_000_123_000,
            can_reply: true,
            otp: "482910".into(),
            vibrate: true,
            category: "msg".into(),
            adb_host: "192.0.2.77".into(),
            adb_port: 5555,
            icon_png: fake_png.clone(),
            ..Default::default()
        };
        let serialized_notif = serde_json::to_string(&notif).unwrap();
        for key in ["notifKey", "appName", "subText", "postTime", "canReply", "adbHost", "adbPort"] {
            assert!(serialized_notif.contains(key), "missing camelCase key {key} in {serialized_notif}");
        }
        peer_a.send_notif_post("127.0.0.1", b_port, &notif).unwrap();
        match rx.recv_timeout(Duration::from_secs(2)).unwrap() {
            ContinuityEvent::NotifPosted(got) => {
                assert_eq!(got.from_name, "AgentPhone");
                assert_eq!(got.notif_key, "0|com.msg|101");
                assert_eq!(got.pkg, "com.msg");
                assert_eq!(got.app_name, "Messages");
                assert_eq!(got.sub_text, "SMS");
                assert_eq!(got.post_time, 1_700_000_123_000);
                assert!(got.can_reply);
                assert_eq!(got.otp, "482910");
                assert_eq!(got.adb_host, "192.0.2.77");
                assert_eq!(got.adb_port, 5555);
                assert_eq!(got.icon_png, fake_png);
            }
            other => panic!("Expected NotifPosted, got {other:?}"),
        }

        // 5. KIND_NOTIF_REMOVE
        peer_a.send_notif_remove("127.0.0.1", b_port, "0|com.msg|101").unwrap();
        match rx.recv_timeout(Duration::from_secs(2)).unwrap() {
            ContinuityEvent::NotifRemoved { from_name, notif_key } => {
                assert_eq!(from_name, "AgentPhone");
                assert_eq!(notif_key, "0|com.msg|101");
            }
            other => panic!("Expected NotifRemoved, got {other:?}"),
        }

        // 6. KIND_NOTIF_ACTION ("reply" and "open")
        peer_a
            .send_notif_action("127.0.0.1", b_port, "0|com.msg|101", "com.msg", "reply", Some("Đang tới nhé!"))
            .unwrap();
        match rx.recv_timeout(Duration::from_secs(2)).unwrap() {
            ContinuityEvent::NotifActionReceived { from_name, notif_key, pkg, action, reply_text } => {
                assert_eq!(from_name, "AgentPhone");
                assert_eq!(notif_key, "0|com.msg|101");
                assert_eq!(pkg, "com.msg");
                assert_eq!(action, "reply");
                assert_eq!(reply_text, "Đang tới nhé!");
            }
            other => panic!("Expected NotifActionReceived, got {other:?}"),
        }

        peer_a
            .send_notif_action("127.0.0.1", b_port, "0|com.msg|101", "com.msg", "open", None)
            .unwrap();
        match rx.recv_timeout(Duration::from_secs(2)).unwrap() {
            ContinuityEvent::NotifActionReceived { action, reply_text, .. } => {
                assert_eq!(action, "open");
                assert!(reply_text.is_empty());
            }
            other => panic!("Expected NotifActionReceived(open), got {other:?}"),
        }

        // 7. KIND_GPS_FIX
        let fix = GpsFix {
            lat: 10.776889,
            lon: 106.700806,
            alt: 12.5,
            acc: 4.5,
            speed: 1.2,
            bearing: 180.0,
            enabled: true,
        };
        peer_a.send_gps_fix("127.0.0.1", b_port, fix).unwrap();
        match rx.recv_timeout(Duration::from_secs(2)).unwrap() {
            ContinuityEvent::GpsFixReceived { from_name, fix: got } => {
                assert_eq!(from_name, "AgentPhone");
                assert!((got.lat - 10.776889).abs() < 1e-6);
                assert!((got.lon - 106.700806).abs() < 1e-6);
                assert!(got.enabled);
            }
            other => panic!("Expected GpsFixReceived, got {other:?}"),
        }

        // 8. KIND_HAPTIC_EVENT
        peer_a.send_haptic_event("127.0.0.1", b_port, 2, 40, 200).unwrap();
        match rx.recv_timeout(Duration::from_secs(2)).unwrap() {
            ContinuityEvent::HapticReceived { from_name, haptic } => {
                assert_eq!(from_name, "AgentPhone");
                assert_eq!(haptic.kind, 2);
                assert_eq!(haptic.duration_ms, 40);
                assert_eq!(haptic.intensity, 200);
            }
            other => panic!("Expected HapticReceived, got {other:?}"),
        }

        // 9. KIND_SECURE_UI inbound + KIND_SECURE_UI_ACTION outbound wire verification
        let ui_snap = SecureUiSnapshot {
            secure: true,
            locked: true,
            pkg: "com.android.systemui".into(),
            title: "Keyguard".into(),
            w: 1440,
            h: 2960,
            seq: 9,
            nodes: vec![SecureUiNode {
                id: 0,
                k: "password".into(),
                t: "".into(),
                h: "Enter PIN".into(),
                r: "pinEntry".into(),
                f: true,
                c: true,
                e: true,
                ck: false,
                b: [120, 400, 1320, 520],
            }],
        };
        let ui_bytes = serde_json::to_vec(&ui_snap).unwrap();
        let ui_meta = serde_json::json!({
            "id": "agent_1",
            "name": "Pixel 3 XL",
            "os": "android",
        });
        send_frame_json(
            "127.0.0.1",
            b_port,
            KIND_SECURE_UI,
            &ui_meta,
            ui_bytes.len() as u64,
            &mut &ui_bytes[..],
        )
        .unwrap();
        match rx.recv_timeout(Duration::from_secs(2)).unwrap() {
            ContinuityEvent::SecureUiUpdated {
                from_name,
                snapshot,
                ..
            } => {
                assert_eq!(from_name, "Pixel 3 XL");
                assert_eq!(snapshot, ui_snap);
            }
            other => panic!("Expected SecureUiUpdated, got {other:?}"),
        }
        peer_a
            .send_secure_ui_action("127.0.0.1", b_port, "set_text", 0, 0.5, 0.25, true, 0, "4321")
            .unwrap();

        // Confirm duplicate image was filtered and no stray events remain
        assert!(rx.try_recv().is_err());

        peer_a.stop();
        peer_b.stop();
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
