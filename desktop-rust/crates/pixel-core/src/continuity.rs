use serde::{Deserialize, Serialize};
use socket2::{Domain, Protocol, Socket, Type};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const CONTINUITY_DEFAULT_PORT: u16 = 5567;
pub const MAGIC_PXDR: u32 = 0x5058_4452; // "PXDR"
pub const MAGIC_OKAY: u32 = 0x4F4B_4159; // "OKAY"

pub const KIND_CLIP_TEXT: u8 = 1;
pub const KIND_FILE_PUSH: u8 = 2;
pub const KIND_PING: u8 = 3;

const PEER_TTL_MS: u128 = 15_000;
const BEACON_INTERVAL_MS: u64 = 3_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeerInfo {
    pub id: String,
    pub name: String,
    pub os: String,
    pub ip: String,
    #[serde(rename = "tcpPort")]
    pub tcp_port: u16,
    #[serde(skip)]
    pub last_seen_ms: u128,
}

#[derive(Debug, Clone)]
pub enum ContinuityEvent {
    PeersChanged(Vec<PeerInfo>),
    ClipboardReceived { from_name: String, text: String },
    FileReceived { from_name: String, path: PathBuf, size: u64 },
}

#[derive(Debug, Deserialize)]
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
}

#[derive(Debug, Serialize, Deserialize)]
struct BeaconPacket {
    v: u32,
    id: String,
    name: String,
    os: String,
    #[serde(rename = "tcpPort")]
    tcp_port: u16,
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
    udp_tx: Option<Arc<UdpSocket>>,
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
        base.join("PixelDrop")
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

        let udp_rx = Arc::new(udp_sock);
        let udp_tx = Arc::clone(&udp_rx);
        let running = Arc::new(AtomicBool::new(true));
        let peers: Arc<Mutex<HashMap<String, PeerInfo>>> = Arc::new(Mutex::new(HashMap::new()));
        let hint_ips: Arc<Mutex<HashSet<String>>> = Arc::new(Mutex::new(HashSet::new()));
        let last_clip = Arc::new(Mutex::new(String::new()));

        let self_os = Self::default_os_name().to_string();

        // TCP accept loop
        {
            let run = Arc::clone(&running);
            let lc = Arc::clone(&last_clip);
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
                                let dl2 = dl.clone();
                                let cb2 = Arc::clone(&ev_cb);
                                std::thread::spawn(move || {
                                    let _ = handle_incoming_tcp(stream, &lc2, &dl2, &*cb2);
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
                                        let next = PeerInfo {
                                            id: beacon.id.clone(),
                                            name: if beacon.name.is_empty() { ip.clone() } else { beacon.name },
                                            os: if beacon.os.is_empty() { "unknown".into() } else { beacon.os },
                                            ip,
                                            tcp_port: beacon.tcp_port,
                                            last_seen_ms: now,
                                        };
                                        let changed = match prev {
                                            None => true,
                                            Some(p) => p.ip != next.ip || p.tcp_port != next.tcp_port || p.name != next.name,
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
            let target_port = if udp_port == 0 { actual_udp_port } else { udp_port };
            std::thread::Builder::new()
                .name("pxdr-udp-tx".into())
                .spawn(move || {
                    while run.load(Ordering::Relaxed) {
                        send_beacon(&sock, target_port, &sid, &sname, &sos, actual_tcp_port, &hints);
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
            udp_tx: Some(udp_tx),
            on_event,
        })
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
                &self.hint_ips,
            );
        }
    }

    pub fn get_peers(&self) -> Vec<PeerInfo> {
        let mut g = self.peers.lock().unwrap();
        let now = now_ms();
        g.retain(|_, v| now.saturating_sub(v.last_seen_ms) <= PEER_TTL_MS);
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
                    last_seen_ms: now_ms(),
                },
            );
            sorted_peers(&g)
        };
        (self.on_event)(ContinuityEvent::PeersChanged(snapshot));
    }

    pub fn broadcast_clipboard(&self, text: &str) {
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
    let addr: SocketAddr = format!("{ip}:{port}")
        .parse()
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, format!("Bad peer addr: {e}")))?;
    let mut sock = TcpStream::connect_timeout(&addr, Duration::from_secs(4))?;
    let _ = sock.set_nodelay(true);
    let _ = sock.set_read_timeout(Some(Duration::from_secs(30)));
    let _ = sock.set_write_timeout(Some(Duration::from_secs(30)));

    let mut meta_obj = serde_json::json!({
        "id": self_id,
        "name": self_name,
        "os": self_os,
    });
    if let Some(f) = filename {
        meta_obj["filename"] = serde_json::Value::String(f.to_string());
    }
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
    let meta: FrameMeta = serde_json::from_slice(&meta_bytes).unwrap_or(FrameMeta {
        id: String::new(),
        name: peer_ip.clone(),
        os: String::new(),
        filename: None,
    });
    let from_name = if meta.name.is_empty() { peer_ip } else { meta.name };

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
    }

    stream.write_all(&MAGIC_OKAY.to_be_bytes())?;
    stream.flush()?;
    Ok(())
}

fn send_beacon(
    sock: &UdpSocket,
    target_port: u16,
    sid: &str,
    sname: &str,
    sos: &str,
    tcp_port: u16,
    hints: &Mutex<HashSet<String>>,
) {
    let pkt = BeaconPacket {
        v: 1,
        id: sid.to_string(),
        name: sname.to_string(),
        os: sos.to_string(),
        tcp_port,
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
        g.retain(|_, v| now.saturating_sub(v.last_seen_ms) <= PEER_TTL_MS);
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
                ContinuityEvent::PeersChanged(_) => {}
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
        peer_a.broadcast_clipboard("Universal Clipboard OK 🎯");
        let (from, clip) = rx_clip.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(from, "MacHost");
        assert_eq!(clip, "Universal Clipboard OK 🎯");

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
}
