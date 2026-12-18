use crate::discovery::{local_ipv4_for_target, resolve_socket_addr, split_host_port};
use serde::{Deserialize, Serialize};
use socket2::SockRef;
use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, SocketAddrV4, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const LAN_RELAY_DEFAULT_PORT: u16 = 5571;
pub const CLOUD_RELAY_DEFAULT_PORT: u16 = 5579;
pub const MAGIC_ORLY: u32 = 0x4F52_4C59; // "ORLY"
pub const ORLY_VERSION: u8 = 1;
pub const ORLY_V2_VERSION: u8 = 2;
pub const REPLY_OK: u32 = 0x524F_4B31; // "ROK1"
pub const REPLY_ERR: u32 = 0x5245_5252; // "RERR"

pub const CMD_PING_TARGET: u8 = 1;
pub const CMD_TCP_TUNNEL: u8 = 2;
pub const CMD_UDP_BRIDGE: u8 = 3;
pub const CMD_REGISTER_AGENT: u8 = 4;
pub const CMD_LIST_AGENTS: u8 = 5;
pub const CMD_DIAL_AGENT: u8 = 6;
pub const CMD_ACCEPT_STREAM: u8 = 7;

pub const ORLY_AGENT_KEEPALIVE: u8 = 0x00;
pub const ORLY_AGENT_OPEN_STREAM: u8 = 0x01;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayAgentInfo {
    pub device_id: String,
    pub name: String,
    pub adb_port: u16,
    pub pxdr_port: u16,
    pub last_seen_ms: u64,
}

struct RegisteredAgent {
    info: RelayAgentInfo,
    ctl_tx: Arc<Mutex<TcpStream>>,
    conn_id: u64,
}

struct OrlyRegistry {
    agents: Mutex<HashMap<String, RegisteredAgent>>,
    pending: Mutex<HashMap<u64, mpsc::SyncSender<TcpStream>>>,
    next_session_id: AtomicU64,
    next_conn_id: AtomicU64,
    expected_token_hash: Option<[u8; 32]>,
}

impl OrlyRegistry {
    fn new(token: Option<&str>) -> Arc<Self> {
        let expected_token_hash = token
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(orly_v2_token_hash);
        Arc::new(Self {
            agents: Mutex::new(HashMap::new()),
            pending: Mutex::new(HashMap::new()),
            next_session_id: AtomicU64::new(1),
            next_conn_id: AtomicU64::new(1),
            expected_token_hash,
        })
    }

    fn verify_token(&self, provided: &[u8; 32]) -> bool {
        match self.expected_token_hash {
            Some(ref expected) => constant_time_eq_32(expected, provided),
            None => true,
        }
    }

    fn register_agent(
        &self,
        device_id: String,
        name: String,
        adb_port: u16,
        pxdr_port: u16,
        ctl_tx: Arc<Mutex<TcpStream>>,
    ) -> u64 {
        let conn_id = self.next_conn_id.fetch_add(1, Ordering::AcqRel);
        let now_ms = unix_millis_now();
        let mut guard = self.agents.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.insert(
            device_id.clone(),
            RegisteredAgent {
                info: RelayAgentInfo {
                    device_id,
                    name,
                    adb_port,
                    pxdr_port,
                    last_seen_ms: now_ms,
                },
                ctl_tx,
                conn_id,
            },
        );
        conn_id
    }

    fn touch_agent(&self, device_id: &str, conn_id: u64) {
        let mut guard = self.agents.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(entry) = guard.get_mut(device_id) {
            if entry.conn_id == conn_id {
                entry.info.last_seen_ms = unix_millis_now();
            }
        }
    }

    fn remove_if_conn(&self, device_id: &str, conn_id: u64) {
        let mut guard = self.agents.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.get(device_id).is_some_and(|e| e.conn_id == conn_id) {
            guard.remove(device_id);
        }
    }

    fn list_agents(&self) -> Vec<RelayAgentInfo> {
        let guard = self.agents.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut out: Vec<RelayAgentInfo> = guard.values().map(|v| v.info.clone()).collect();
        out.sort_by(|a, b| a.device_id.cmp(&b.device_id));
        out
    }
}

pub struct LanRelayServer {
    bound_port: u16,
    running: Arc<AtomicBool>,
}

pub struct UdpBridgeClient {
    _control: TcpStream,
    pub relay_ip: String,
    pub relay_video_port: u16,
    pub relay_audio_port: u16,
}

impl LanRelayServer {
    pub fn start(port: u16) -> io::Result<Self> {
        Self::start_inner("0.0.0.0", port, false, false, None)
    }

    pub fn start_for_test() -> io::Result<Self> {
        Self::start_inner("127.0.0.1", 0, true, false, None)
    }

    /// Starts an internet-routable `ORLY v2` Outbound Reverse Relay server.
    /// Public mode accepts connections from any IP while disabling arbitrary-IP `ORLY v1` proxying
    /// and enforcing `SHA-256("orly-v2-auth:" || token)` when `token` is configured.
    pub fn start_public(bind_addr: &str, token: Option<&str>) -> io::Result<Self> {
        let (host, port) = split_host_port(bind_addr, CLOUD_RELAY_DEFAULT_PORT);
        let bind_host = if host.is_empty() { "0.0.0.0".to_string() } else { host };
        Self::start_inner(&bind_host, port, true, true, token)
    }

    fn start_inner(
        bind_host: &str,
        port: u16,
        allow_loopback: bool,
        allow_public: bool,
        token: Option<&str>,
    ) -> io::Result<Self> {
        let listener = match TcpListener::bind((bind_host, port)) {
            Ok(l) => l,
            Err(e) if port != 0 && !allow_public => TcpListener::bind((bind_host, 0)).map_err(|_| e)?,
            Err(e) => return Err(e),
        };
        let bound_port = listener.local_addr()?.port();
        let _ = listener.set_nonblocking(true);

        let running = Arc::new(AtomicBool::new(true));
        let registry = OrlyRegistry::new(token);
        let run = Arc::clone(&running);
        std::thread::Builder::new()
            .name("orly-lan-relay".into())
            .spawn(move || {
                while run.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let _ = stream.set_nonblocking(false);
                            let run_c = Arc::clone(&run);
                            let reg_c = Arc::clone(&registry);
                            std::thread::Builder::new()
                                .name("orly-conn".into())
                                .spawn(move || {
                                    let _ = handle_client(
                                        stream,
                                        allow_loopback,
                                        allow_public,
                                        run_c,
                                        reg_c,
                                    );
                                })
                                .ok();
                        }
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(25));
                        }
                        Err(_) => break,
                    }
                }
            })
            .map_err(|e| io::Error::new(io::ErrorKind::Other, e))?;

        Ok(Self {
            bound_port,
            running,
        })
    }

    pub fn bound_port(&self) -> u16 {
        self.bound_port
    }

    pub fn stop(&self) {
        self.running.store(false, Ordering::SeqCst);
    }
}

/// Self-contained RFC 6234 SHA-256 implementation (zero extra crate dependencies).
pub fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
        0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = data.to_vec();
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0x00);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for block in padded.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, word) in block.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        let vals = [a, b, c, d, e, f, g, hh];
        for (dst, add) in h.iter_mut().zip(vals) {
            *dst = dst.wrapping_add(add);
        }
    }

    let mut out = [0u8; 32];
    for (i, v) in h.iter().enumerate() {
        out[i * 4..(i + 1) * 4].copy_from_slice(&v.to_be_bytes());
    }
    out
}

/// Computes the 32-byte `ORLY v2` authentication token digest (`[0; 32]` when empty, else `SHA-256("orly-v2-auth:" || token)`).
pub fn orly_v2_token_hash(token: &str) -> [u8; 32] {
    let trimmed = token.trim();
    if trimmed.is_empty() {
        return [0u8; 32];
    }
    let mut msg = Vec::with_capacity(13 + trimmed.len());
    msg.extend_from_slice(b"orly-v2-auth:");
    msg.extend_from_slice(trimmed.as_bytes());
    sha256_bytes(&msg)
}

fn constant_time_eq_32(a: &[u8; 32], b: &[u8; 32]) -> bool {
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn unix_millis_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

impl Drop for LanRelayServer {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn is_allowed_lan_ipv4(ip: Ipv4Addr, allow_loopback: bool) -> bool {
    if allow_loopback && ip.is_loopback() {
        return true;
    }
    let o = ip.octets();
    // Private RFC1918 + RFC3927 link-local only (reject 0.0.0.0, 127.*, multicast >= 224.*, public IPs)
    o[0] == 10
        || (o[0] == 172 && (16..=31).contains(&o[1]))
        || (o[0] == 192 && o[1] == 168)
        || (o[0] == 169 && o[1] == 254)
}

fn to_ipv4(ip: IpAddr) -> Option<Ipv4Addr> {
    match ip {
        IpAddr::V4(v4) => Some(v4),
        IpAddr::V6(v6) => v6.to_ipv4_mapped(),
    }
}

pub fn resolve_local_ipv4_for_target(source_ip: Ipv4Addr, allow_loopback: bool) -> String {
    if allow_loopback && source_ip.is_loopback() {
        return "127.0.0.1".to_string();
    }
    if let Ok(udp) = UdpSocket::bind("0.0.0.0:0") {
        if udp.connect(SocketAddrV4::new(source_ip, 5555)).is_ok() {
            if let Ok(SocketAddr::V4(local)) = udp.local_addr() {
                if !local.ip().is_unspecified() && !local.ip().is_loopback() {
                    return local.ip().to_string();
                }
            }
        }
    }
    local_ipv4_for_target(&source_ip.to_string())
}

fn set_keepalive_and_nodelay(stream: &TcpStream) {
    let _ = stream.set_nodelay(true);
    let sock_ref = SockRef::from(stream);
    let _ = sock_ref.set_keepalive(true);
}

fn tune_udp_socket(sock: &UdpSocket) {
    let sock_ref = SockRef::from(sock);
    let _ = sock_ref.set_recv_buffer_size(2 * 1024 * 1024);
    let _ = sock_ref.set_send_buffer_size(1024 * 1024);
    let _ = sock.set_read_timeout(Some(Duration::from_millis(350)));
}

fn write_reply(stream: &mut TcpStream, code: u32) {
    let _ = stream.write_all(&code.to_be_bytes());
    let _ = stream.flush();
}

fn read_u8(stream: &mut TcpStream) -> io::Result<u8> {
    let mut b = [0u8; 1];
    stream.read_exact(&mut b)?;
    Ok(b[0])
}

fn read_u16_be(stream: &mut TcpStream) -> io::Result<u16> {
    let mut b = [0u8; 2];
    stream.read_exact(&mut b)?;
    Ok(u16::from_be_bytes(b))
}

fn read_u64_be(stream: &mut TcpStream) -> io::Result<u64> {
    let mut b = [0u8; 8];
    stream.read_exact(&mut b)?;
    Ok(u64::from_be_bytes(b))
}

fn read_len_utf8(stream: &mut TcpStream, min_len: usize, max_len: usize) -> io::Result<String> {
    let len = read_u8(stream)? as usize;
    if len < min_len || len > max_len {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid field len"));
    }
    if len == 0 {
        return Ok(String::new());
    }
    let mut buf = vec![0u8; len];
    stream.read_exact(&mut buf)?;
    String::from_utf8(buf).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "bad utf8"))
}

fn read_ip_string(stream: &mut TcpStream, allow_loopback: bool) -> io::Result<Ipv4Addr> {
    let len = read_u8(stream)? as usize;
    if len == 0 || len > 64 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid ip length"));
    }
    let mut buf = vec![0u8; len];
    stream.read_exact(&mut buf)?;
    let s = std::str::from_utf8(&buf)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "bad utf8 ip"))?
        .trim();
    let v4: Ipv4Addr = s
        .parse()
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid ipv4"))?;
    if !is_allowed_lan_ipv4(v4, allow_loopback) {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "non-LAN target IP rejected"));
    }
    Ok(v4)
}

fn splice_bidirectional(stream: TcpStream, target: TcpStream) -> io::Result<()> {
    set_keepalive_and_nodelay(&stream);
    set_keepalive_and_nodelay(&target);
    let _ = stream.set_read_timeout(None);
    let _ = stream.set_write_timeout(None);
    let _ = target.set_read_timeout(None);
    let _ = target.set_write_timeout(None);

    let mut c_in = stream.try_clone()?;
    let mut t_out = target.try_clone()?;
    let t1 = std::thread::Builder::new()
        .name("orly-c2t".into())
        .spawn(move || {
            let mut buf = [0u8; 32 * 1024];
            loop {
                match c_in.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if t_out.write_all(&buf[..n]).is_err() {
                            break;
                        }
                    }
                }
            }
            let _ = t_out.shutdown(Shutdown::Write);
            let _ = c_in.shutdown(Shutdown::Read);
        })
        .ok();

    let mut t_in = target;
    let mut c_out = stream;
    let mut buf = [0u8; 32 * 1024];
    loop {
        match t_in.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if c_out.write_all(&buf[..n]).is_err() {
                    break;
                }
            }
        }
    }
    let _ = c_out.shutdown(Shutdown::Both);
    let _ = t_in.shutdown(Shutdown::Both);
    if let Some(h) = t1 {
        let _ = h.join();
    }
    Ok(())
}

fn handle_client(
    mut stream: TcpStream,
    allow_loopback: bool,
    allow_public: bool,
    running: Arc<AtomicBool>,
    registry: Arc<OrlyRegistry>,
) -> io::Result<()> {
    let client_ip_opt = stream.peer_addr().ok().and_then(|a| to_ipv4(a.ip()));
    if !allow_public {
        let client_ip = client_ip_opt
            .ok_or_else(|| io::Error::new(io::ErrorKind::PermissionDenied, "non-IPv4 client rejected"))?;
        if !is_allowed_lan_ipv4(client_ip, true) {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "non-LAN client rejected"));
        }
    }

    set_keepalive_and_nodelay(&stream);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

    let mut hdr = [0u8; 6];
    stream.read_exact(&mut hdr)?;
    let magic = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]);
    let ver = hdr[4];
    let cmd = hdr[5];
    if magic != MAGIC_ORLY {
        write_reply(&mut stream, REPLY_ERR);
        return Ok(());
    }

    if ver == ORLY_V2_VERSION {
        return handle_v2_client(stream, cmd, running, registry);
    }
    if ver != ORLY_VERSION || allow_public {
        write_reply(&mut stream, REPLY_ERR);
        return Ok(());
    }
    let client_ip = client_ip_opt.ok_or_else(|| {
        io::Error::new(io::ErrorKind::PermissionDenied, "v1 requires IPv4 client")
    })?;

    match cmd {
        CMD_PING_TARGET => {
            let Ok(target_ip) = read_ip_string(&mut stream, allow_loopback) else {
                write_reply(&mut stream, REPLY_ERR);
                return Ok(());
            };
            let target_port = read_u16_be(&mut stream)?;
            let timeout_ms = read_u16_be(&mut stream)?.clamp(200, 5000);
            if target_port < 1024 {
                write_reply(&mut stream, REPLY_ERR);
                return Ok(());
            }
            let addr = SocketAddr::V4(SocketAddrV4::new(target_ip, target_port));
            match TcpStream::connect_timeout(&addr, Duration::from_millis(timeout_ms as u64)) {
                Ok(s) => {
                    let _ = s.shutdown(Shutdown::Both);
                    write_reply(&mut stream, REPLY_OK);
                }
                Err(_) => write_reply(&mut stream, REPLY_ERR),
            }
        }
        CMD_TCP_TUNNEL => {
            let Ok(target_ip) = read_ip_string(&mut stream, allow_loopback) else {
                write_reply(&mut stream, REPLY_ERR);
                return Ok(());
            };
            let target_port = read_u16_be(&mut stream)?;
            if target_port < 1024 {
                write_reply(&mut stream, REPLY_ERR);
                return Ok(());
            }
            let addr = SocketAddr::V4(SocketAddrV4::new(target_ip, target_port));
            let target = match TcpStream::connect_timeout(&addr, Duration::from_secs(4)) {
                Ok(s) => s,
                Err(_) => {
                    write_reply(&mut stream, REPLY_ERR);
                    return Ok(());
                }
            };
            write_reply(&mut stream, REPLY_OK);
            splice_bidirectional(stream, target)?;
        }
        CMD_UDP_BRIDGE => {
            let client_video_port = read_u16_be(&mut stream)?;
            let client_audio_port = read_u16_be(&mut stream)?;
            let Ok(source_ip) = read_ip_string(&mut stream, allow_loopback) else {
                write_reply(&mut stream, REPLY_ERR);
                return Ok(());
            };
            if (client_video_port == 0 && client_audio_port == 0)
                || (client_video_port != 0 && client_video_port < 1024)
                || (client_audio_port != 0 && client_audio_port < 1024)
            {
                write_reply(&mut stream, REPLY_ERR);
                return Ok(());
            }

            let bind_host = if allow_loopback && source_ip.is_loopback() {
                "127.0.0.1"
            } else {
                "0.0.0.0"
            };
            let Ok(video_sock) = UdpSocket::bind((bind_host, 0)) else {
                write_reply(&mut stream, REPLY_ERR);
                return Ok(());
            };
            let Ok(audio_sock) = UdpSocket::bind((bind_host, 0)) else {
                write_reply(&mut stream, REPLY_ERR);
                return Ok(());
            };
            tune_udp_socket(&video_sock);
            tune_udp_socket(&audio_sock);

            let rv_port = video_sock.local_addr()?.port();
            let ra_port = audio_sock.local_addr()?.port();
            let relay_ip_str = resolve_local_ipv4_for_target(source_ip, allow_loopback);
            let relay_ip_bytes = relay_ip_str.as_bytes();
            if relay_ip_bytes.is_empty() || relay_ip_bytes.len() > 64 {
                write_reply(&mut stream, REPLY_ERR);
                return Ok(());
            }

            let mut resp = Vec::with_capacity(4 + 1 + relay_ip_bytes.len() + 4);
            resp.extend_from_slice(&REPLY_OK.to_be_bytes());
            resp.push(relay_ip_bytes.len() as u8);
            resp.extend_from_slice(relay_ip_bytes);
            resp.extend_from_slice(&rv_port.to_be_bytes());
            resp.extend_from_slice(&ra_port.to_be_bytes());
            stream.write_all(&resp)?;
            stream.flush()?;

            let bridge_alive = Arc::new(AtomicBool::new(true));
            let ba_v = Arc::clone(&bridge_alive);
            let run_v = Arc::clone(&running);
            let vh = std::thread::Builder::new()
                .name("orly-udp-v".into())
                .spawn(move || {
                    let mut buf = [0u8; 65536];
                    let client_dst = SocketAddr::V4(SocketAddrV4::new(client_ip, client_video_port));
                    while ba_v.load(Ordering::Relaxed) && run_v.load(Ordering::Relaxed) {
                        match video_sock.recv_from(&mut buf) {
                            Ok((n, src)) if n > 0 && client_video_port > 0 => {
                                if to_ipv4(src.ip()) == Some(source_ip) {
                                    let _ = video_sock.send_to(&buf[..n], client_dst);
                                }
                            }
                            Ok(_) => {}
                            Err(e) if e.kind() == io::ErrorKind::WouldBlock || e.kind() == io::ErrorKind::TimedOut => {}
                            Err(_) => break,
                        }
                    }
                })
                .ok();

            let ba_a = Arc::clone(&bridge_alive);
            let run_a = Arc::clone(&running);
            let ah = std::thread::Builder::new()
                .name("orly-udp-a".into())
                .spawn(move || {
                    let mut buf = [0u8; 16384];
                    let client_dst = SocketAddr::V4(SocketAddrV4::new(client_ip, client_audio_port));
                    let src_audio_port = AtomicU16::new(0);
                    while ba_a.load(Ordering::Relaxed) && run_a.load(Ordering::Relaxed) {
                        match audio_sock.recv_from(&mut buf) {
                            Ok((n, src)) if n > 0 => {
                                if let Some(sip) = to_ipv4(src.ip()) {
                                    if sip == client_ip && (sip != source_ip || src.port() == client_audio_port) {
                                        let target_a = src_audio_port.load(Ordering::Relaxed);
                                        if target_a > 0 {
                                            let _ = audio_sock.send_to(
                                                &buf[..n],
                                                SocketAddr::V4(SocketAddrV4::new(source_ip, target_a)),
                                            );
                                        }
                                    } else if sip == source_ip && client_audio_port > 0 {
                                        src_audio_port.store(src.port(), Ordering::Relaxed);
                                        let _ = audio_sock.send_to(&buf[..n], client_dst);
                                    }
                                }
                            }
                            Ok(_) => {}
                            Err(e) if e.kind() == io::ErrorKind::WouldBlock || e.kind() == io::ErrorKind::TimedOut => {}
                            Err(_) => break,
                        }
                    }
                })
                .ok();

            let _ = stream.set_read_timeout(Some(Duration::from_millis(350)));
            let mut ctl_buf = [0u8; 16];
            while bridge_alive.load(Ordering::Relaxed) && running.load(Ordering::Relaxed) {
                match stream.read(&mut ctl_buf) {
                    Ok(0) => break,
                    Ok(_) => {}
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock || e.kind() == io::ErrorKind::TimedOut => {}
                    Err(_) => break,
                }
            }
            bridge_alive.store(false, Ordering::SeqCst);
            if let Some(h) = vh {
                let _ = h.join();
            }
            if let Some(h) = ah {
                let _ = h.join();
            }
        }
        _ => write_reply(&mut stream, REPLY_ERR),
    }
    Ok(())
}

pub fn ping_target(relay_ip: &str, relay_port: u16, target_ip: &str, target_port: u16, timeout_ms: u16) -> bool {
    let Ok(addr) = format!("{relay_ip}:{relay_port}").parse::<SocketAddr>() else {
        return false;
    };
    let Ok(mut s) = TcpStream::connect_timeout(&addr, Duration::from_secs(3)) else {
        return false;
    };
    let _ = s.set_nodelay(true);
    let _ = s.set_read_timeout(Some(Duration::from_millis(timeout_ms as u64 + 1500)));
    let tb = target_ip.as_bytes();
    if tb.is_empty() || tb.len() > 64 {
        return false;
    }
    let mut req = Vec::with_capacity(6 + 1 + tb.len() + 4);
    req.extend_from_slice(&MAGIC_ORLY.to_be_bytes());
    req.push(ORLY_VERSION);
    req.push(CMD_PING_TARGET);
    req.push(tb.len() as u8);
    req.extend_from_slice(tb);
    req.extend_from_slice(&target_port.to_be_bytes());
    req.extend_from_slice(&timeout_ms.to_be_bytes());
    if s.write_all(&req).is_err() || s.flush().is_err() {
        return false;
    }
    let mut rep = [0u8; 4];
    s.read_exact(&mut rep).is_ok() && u32::from_be_bytes(rep) == REPLY_OK
}

pub fn open_tcp_tunnel(relay_ip: &str, relay_port: u16, target_ip: &str, target_port: u16) -> io::Result<TcpStream> {
    let addr: SocketAddr = format!("{relay_ip}:{relay_port}")
        .parse()
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, format!("Bad relay addr: {e}")))?;
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(4))?;
    set_keepalive_and_nodelay(&s);
    let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
    let tb = target_ip.as_bytes();
    if tb.is_empty() || tb.len() > 64 {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "bad target ip"));
    }
    let mut req = Vec::with_capacity(6 + 1 + tb.len() + 2);
    req.extend_from_slice(&MAGIC_ORLY.to_be_bytes());
    req.push(ORLY_VERSION);
    req.push(CMD_TCP_TUNNEL);
    req.push(tb.len() as u8);
    req.extend_from_slice(tb);
    req.extend_from_slice(&target_port.to_be_bytes());
    s.write_all(&req)?;
    s.flush()?;
    let mut rep = [0u8; 4];
    s.read_exact(&mut rep)?;
    if u32::from_be_bytes(rep) != REPLY_OK {
        return Err(io::Error::new(io::ErrorKind::ConnectionRefused, "ORLY tunnel rejected"));
    }
    let _ = s.set_read_timeout(None);
    Ok(s)
}

pub fn open_udp_bridge(
    relay_ip: &str,
    relay_port: u16,
    client_video_port: u16,
    client_audio_port: u16,
    source_ip: &str,
) -> io::Result<UdpBridgeClient> {
    let addr: SocketAddr = format!("{relay_ip}:{relay_port}")
        .parse()
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, format!("Bad relay addr: {e}")))?;
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(4))?;
    set_keepalive_and_nodelay(&s);
    let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
    let sb = source_ip.as_bytes();
    if sb.is_empty() || sb.len() > 64 {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "bad source ip"));
    }
    let mut req = Vec::with_capacity(6 + 5 + sb.len());
    req.extend_from_slice(&MAGIC_ORLY.to_be_bytes());
    req.push(ORLY_VERSION);
    req.push(CMD_UDP_BRIDGE);
    req.extend_from_slice(&client_video_port.to_be_bytes());
    req.extend_from_slice(&client_audio_port.to_be_bytes());
    req.push(sb.len() as u8);
    req.extend_from_slice(sb);
    s.write_all(&req)?;
    s.flush()?;

    let mut rep = [0u8; 4];
    s.read_exact(&mut rep)?;
    if u32::from_be_bytes(rep) != REPLY_OK {
        return Err(io::Error::new(io::ErrorKind::ConnectionRefused, "ORLY UDP bridge rejected"));
    }
    let ip_len = read_u8(&mut s)? as usize;
    if ip_len == 0 || ip_len > 64 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid relay ip len"));
    }
    let mut ip_buf = vec![0u8; ip_len];
    s.read_exact(&mut ip_buf)?;
    let out_ip = String::from_utf8(ip_buf)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "bad relay ip utf8"))?;
    let rv = read_u16_be(&mut s)?;
    let ra = read_u16_be(&mut s)?;
    let _ = s.set_read_timeout(None);
    Ok(UdpBridgeClient {
        _control: s,
        relay_ip: out_ip,
        relay_video_port: rv,
        relay_audio_port: ra,
    })
}

fn handle_v2_client(
    mut stream: TcpStream,
    cmd: u8,
    running: Arc<AtomicBool>,
    registry: Arc<OrlyRegistry>,
) -> io::Result<()> {
    let mut token_hash = [0u8; 32];
    stream.read_exact(&mut token_hash)?;
    if !registry.verify_token(&token_hash) {
        write_reply(&mut stream, REPLY_ERR);
        return Ok(());
    }

    match cmd {
        CMD_REGISTER_AGENT => {
            let Ok(device_id) = read_len_utf8(&mut stream, 1, 64) else {
                write_reply(&mut stream, REPLY_ERR);
                return Ok(());
            };
            let Ok(name) = read_len_utf8(&mut stream, 0, 64) else {
                write_reply(&mut stream, REPLY_ERR);
                return Ok(());
            };
            let adb_port = read_u16_be(&mut stream)?;
            let pxdr_port = read_u16_be(&mut stream)?;
            let ctl_tx = Arc::new(Mutex::new(stream.try_clone()?));
            let conn_id = registry.register_agent(
                device_id.clone(),
                if name.is_empty() { device_id.clone() } else { name },
                adb_port,
                pxdr_port,
                Arc::clone(&ctl_tx),
            );
            write_reply(&mut stream, REPLY_OK);

            let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
            let mut last_ka_sent = Instant::now();
            let mut last_rx = Instant::now();
            let mut buf = [0u8; 16];
            while running.load(Ordering::Relaxed) {
                match stream.read(&mut buf) {
                    Ok(0) => break,
                    Ok(_) => {
                        last_rx = Instant::now();
                        registry.touch_agent(&device_id, conn_id);
                    }
                    Err(e)
                        if e.kind() == io::ErrorKind::WouldBlock
                            || e.kind() == io::ErrorKind::TimedOut =>
                    {
                        if last_rx.elapsed() >= Duration::from_secs(45) {
                            break;
                        }
                        if last_ka_sent.elapsed() >= Duration::from_secs(15) {
                            last_ka_sent = Instant::now();
                            let mut tx_guard = ctl_tx
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            if tx_guard.write_all(&[ORLY_AGENT_KEEPALIVE]).is_err()
                                || tx_guard.flush().is_err()
                            {
                                break;
                            }
                        }
                    }
                    Err(_) => break,
                }
            }
            registry.remove_if_conn(&device_id, conn_id);
        }
        CMD_LIST_AGENTS => {
            let agents = registry.list_agents();
            let mut resp = Vec::with_capacity(6 + agents.len() * 48);
            resp.extend_from_slice(&REPLY_OK.to_be_bytes());
            let capped = agents.len().min(u16::MAX as usize);
            resp.extend_from_slice(&(capped as u16).to_be_bytes());
            for a in agents.iter().take(capped) {
                let id_b = a.device_id.as_bytes();
                let id_len = id_b.len().min(64);
                let nm_b = a.name.as_bytes();
                let nm_len = nm_b.len().min(64);
                resp.push(id_len as u8);
                resp.extend_from_slice(&id_b[..id_len]);
                resp.push(nm_len as u8);
                resp.extend_from_slice(&nm_b[..nm_len]);
                resp.extend_from_slice(&a.adb_port.to_be_bytes());
                resp.extend_from_slice(&a.pxdr_port.to_be_bytes());
            }
            stream.write_all(&resp)?;
            stream.flush()?;
        }
        CMD_DIAL_AGENT => {
            let Ok(device_id) = read_len_utf8(&mut stream, 1, 64) else {
                write_reply(&mut stream, REPLY_ERR);
                return Ok(());
            };
            let target_port = read_u16_be(&mut stream)?;
            if target_port < 1024 {
                write_reply(&mut stream, REPLY_ERR);
                return Ok(());
            }
            let ctl_tx = {
                let guard = registry
                    .agents
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                guard.get(&device_id).map(|a| Arc::clone(&a.ctl_tx))
            };
            let Some(ctl_tx) = ctl_tx else {
                write_reply(&mut stream, REPLY_ERR);
                return Ok(());
            };

            let session_id = registry.next_session_id.fetch_add(1, Ordering::AcqRel);
            let (tx, rx) = mpsc::sync_channel::<TcpStream>(1);
            {
                let mut p_guard = registry
                    .pending
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                p_guard.insert(session_id, tx);
            }

            let mut cmd_buf = [0u8; 11];
            cmd_buf[0] = ORLY_AGENT_OPEN_STREAM;
            cmd_buf[1..9].copy_from_slice(&session_id.to_be_bytes());
            cmd_buf[9..11].copy_from_slice(&target_port.to_be_bytes());
            let send_ok = {
                let mut guard = ctl_tx
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                guard.write_all(&cmd_buf).is_ok() && guard.flush().is_ok()
            };
            if !send_ok {
                let mut p_guard = registry
                    .pending
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                p_guard.remove(&session_id);
                write_reply(&mut stream, REPLY_ERR);
                return Ok(());
            }

            match rx.recv_timeout(Duration::from_secs(8)) {
                Ok(agent_stream) => {
                    write_reply(&mut stream, REPLY_OK);
                    splice_bidirectional(stream, agent_stream)?;
                }
                Err(_) => {
                    let mut p_guard = registry
                        .pending
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    p_guard.remove(&session_id);
                    write_reply(&mut stream, REPLY_ERR);
                }
            }
        }
        CMD_ACCEPT_STREAM => {
            let session_id = read_u64_be(&mut stream)?;
            let sender = {
                let mut p_guard = registry
                    .pending
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                p_guard.remove(&session_id)
            };
            let Some(tx) = sender else {
                write_reply(&mut stream, REPLY_ERR);
                return Ok(());
            };
            set_keepalive_and_nodelay(&stream);
            let _ = stream.set_read_timeout(None);
            let _ = stream.set_write_timeout(None);
            write_reply(&mut stream, REPLY_OK);
            let _ = tx.send(stream);
        }
        _ => write_reply(&mut stream, REPLY_ERR),
    }
    Ok(())
}

/// Resolves an `ORLY` relay `host[:port]` string with fallback default port.
pub fn resolve_relay_addr(spec: &str, default_port: u16) -> io::Result<SocketAddr> {
    let (host, port) = split_host_port(spec, default_port);
    resolve_socket_addr(&host, port).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("Cannot resolve relay address `{spec}`"),
        )
    })
}

/// Lists Android agents currently registered via `ORLY v2` outbound reverse tunnel.
pub fn list_relay_agents(
    relay_host: &str,
    relay_port: u16,
    token: Option<&str>,
    timeout: Duration,
) -> io::Result<Vec<RelayAgentInfo>> {
    let addr = resolve_socket_addr(relay_host, relay_port).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("Bad relay addr {relay_host}:{relay_port}"),
        )
    })?;
    let mut s = TcpStream::connect_timeout(&addr, timeout)?;
    set_keepalive_and_nodelay(&s);
    let _ = s.set_read_timeout(Some(timeout));
    let _ = s.set_write_timeout(Some(timeout));

    let th = token.map(orly_v2_token_hash).unwrap_or([0u8; 32]);
    let mut req = Vec::with_capacity(6 + 32);
    req.extend_from_slice(&MAGIC_ORLY.to_be_bytes());
    req.push(ORLY_V2_VERSION);
    req.push(CMD_LIST_AGENTS);
    req.extend_from_slice(&th);
    s.write_all(&req)?;
    s.flush()?;

    let mut rep = [0u8; 4];
    s.read_exact(&mut rep)?;
    if u32::from_be_bytes(rep) != REPLY_OK {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "ORLY v2 list_agents rejected (check token)",
        ));
    }
    let count = read_u16_be(&mut s)? as usize;
    let mut out = Vec::with_capacity(count.min(256));
    let now_ms = unix_millis_now();
    for _ in 0..count {
        let device_id = read_len_utf8(&mut s, 0, 64)?;
        let name = read_len_utf8(&mut s, 0, 64)?;
        let adb_port = read_u16_be(&mut s)?;
        let pxdr_port = read_u16_be(&mut s)?;
        out.push(RelayAgentInfo {
            device_id,
            name,
            adb_port,
            pxdr_port,
            last_seen_ms: now_ms,
        });
    }
    Ok(out)
}

/// Dials a registered `ORLY v2` Android agent (`device_id`) on `target_port` and returns the spliced raw TCP stream.
pub fn dial_relay_agent(
    relay_host: &str,
    relay_port: u16,
    token: Option<&str>,
    device_id: &str,
    target_port: u16,
    timeout: Duration,
) -> io::Result<TcpStream> {
    let addr = resolve_socket_addr(relay_host, relay_port).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("Bad relay addr {relay_host}:{relay_port}"),
        )
    })?;
    let id_bytes = device_id.trim().as_bytes();
    if id_bytes.is_empty() || id_bytes.len() > 64 {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "invalid device_id"));
    }
    let mut s = TcpStream::connect_timeout(&addr, timeout)?;
    set_keepalive_and_nodelay(&s);
    let _ = s.set_read_timeout(Some(timeout.max(Duration::from_secs(9))));
    let _ = s.set_write_timeout(Some(timeout));

    let th = token.map(orly_v2_token_hash).unwrap_or([0u8; 32]);
    let mut req = Vec::with_capacity(6 + 32 + 1 + id_bytes.len() + 2);
    req.extend_from_slice(&MAGIC_ORLY.to_be_bytes());
    req.push(ORLY_V2_VERSION);
    req.push(CMD_DIAL_AGENT);
    req.extend_from_slice(&th);
    req.push(id_bytes.len() as u8);
    req.extend_from_slice(id_bytes);
    req.extend_from_slice(&target_port.to_be_bytes());
    s.write_all(&req)?;
    s.flush()?;

    let mut rep = [0u8; 4];
    s.read_exact(&mut rep)?;
    if u32::from_be_bytes(rep) != REPLY_OK {
        return Err(io::Error::new(
            io::ErrorKind::ConnectionRefused,
            format!("ORLY v2 dial rejected for {device_id}:{target_port}"),
        ));
    }
    let _ = s.set_read_timeout(None);
    let _ = s.set_write_timeout(None);
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_rfc6234_and_orly_v2_token_hash_vectors() {
        let abc = sha256_bytes(b"abc");
        let hex_abc: String = abc.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            hex_abc,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(orly_v2_token_hash(""), [0u8; 32]);
        assert_ne!(orly_v2_token_hash("secret123"), [0u8; 32]);
        assert_eq!(orly_v2_token_hash(" secret123 "), orly_v2_token_hash("secret123"));
    }

    #[test]
    fn orly_v2_outbound_register_list_dial_accept_and_auth() {
        let relay = LanRelayServer::start_public("127.0.0.1:0", Some("top-secret-42"))
            .expect("start public relay");
        let rport = relay.bound_port();

        // 1. Public server rejects ORLY v1 arbitrary IP tunnel & rejects wrong token on v2
        assert!(open_tcp_tunnel("127.0.0.1", rport, "127.0.0.1", 5555).is_err());
        assert!(list_relay_agents("127.0.0.1", rport, Some("wrong-token"), Duration::from_secs(2)).is_err());
        assert!(
            list_relay_agents("127.0.0.1", rport, Some("top-secret-42"), Duration::from_secs(2))
                .expect("empty agent list")
                .is_empty()
        );

        // 2. Local service (echo server) on agent side
        let local_svc = TcpListener::bind("127.0.0.1:0").unwrap();
        let svc_port = local_svc.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for conn in local_svc.incoming().flatten() {
                std::thread::spawn(move || {
                    let mut s = conn;
                    let mut buf = [0u8; 128];
                    while let Ok(n) = s.read(&mut buf) {
                        if n == 0 || s.write_all(&buf[..n]).is_err() {
                            break;
                        }
                    }
                });
            }
        });

        // 3. Simulated Android Agent registers outbound + spawns stream handler
        let token_hash = orly_v2_token_hash("top-secret-42");
        let mut agent_ctl = TcpStream::connect(("127.0.0.1", rport)).unwrap();
        let dev_id = b"pixel-3xl-v2";
        let dev_name = b"Pixel 3 XL";
        let mut reg = Vec::new();
        reg.extend_from_slice(&MAGIC_ORLY.to_be_bytes());
        reg.push(ORLY_V2_VERSION);
        reg.push(CMD_REGISTER_AGENT);
        reg.extend_from_slice(&token_hash);
        reg.push(dev_id.len() as u8);
        reg.extend_from_slice(dev_id);
        reg.push(dev_name.len() as u8);
        reg.extend_from_slice(dev_name);
        reg.extend_from_slice(&svc_port.to_be_bytes());
        reg.extend_from_slice(&5567u16.to_be_bytes());
        agent_ctl.write_all(&reg).unwrap();
        let mut rep = [0u8; 4];
        agent_ctl.read_exact(&mut rep).unwrap();
        assert_eq!(u32::from_be_bytes(rep), REPLY_OK);

        let listed = list_relay_agents("127.0.0.1", rport, Some("top-secret-42"), Duration::from_secs(2))
            .expect("listed registered agent");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].device_id, "pixel-3xl-v2");
        assert_eq!(listed[0].name, "Pixel 3 XL");
        assert_eq!(listed[0].adb_port, svc_port);
        assert_eq!(listed[0].pxdr_port, 5567);

        let mut agent_ctl_reader = agent_ctl.try_clone().unwrap();
        let agent_thread = std::thread::spawn(move || {
            let mut cmd_tag = [0u8; 1];
            while agent_ctl_reader.read_exact(&mut cmd_tag).is_ok() {
                if cmd_tag[0] == ORLY_AGENT_KEEPALIVE {
                    let _ = agent_ctl_reader.write_all(&[ORLY_AGENT_KEEPALIVE]);
                    continue;
                }
                if cmd_tag[0] == ORLY_AGENT_OPEN_STREAM {
                    let mut p = [0u8; 10];
                    if agent_ctl_reader.read_exact(&mut p).is_err() {
                        break;
                    }
                    let session_id = u64::from_be_bytes(p[0..8].try_into().unwrap());
                    let target_port = u16::from_be_bytes([p[8], p[9]]);
                    std::thread::spawn(move || {
                        let Ok(local_s) = TcpStream::connect(("127.0.0.1", target_port)) else {
                            return;
                        };
                        let Ok(mut relay_s) = TcpStream::connect(("127.0.0.1", rport)) else {
                            return;
                        };
                        let mut acc = Vec::new();
                        acc.extend_from_slice(&MAGIC_ORLY.to_be_bytes());
                        acc.push(ORLY_V2_VERSION);
                        acc.push(CMD_ACCEPT_STREAM);
                        acc.extend_from_slice(&token_hash);
                        acc.extend_from_slice(&session_id.to_be_bytes());
                        relay_s.write_all(&acc).unwrap();
                        let mut acc_rep = [0u8; 4];
                        relay_s.read_exact(&mut acc_rep).unwrap();
                        assert_eq!(u32::from_be_bytes(acc_rep), REPLY_OK);
                        let _ = splice_bidirectional(relay_s, local_s);
                    });
                }
            }
        });

        // 4. Controller dials registered agent via Relay and echoes payload
        let mut tun = dial_relay_agent(
            "127.0.0.1",
            rport,
            Some("top-secret-42"),
            "pixel-3xl-v2",
            svc_port,
            Duration::from_secs(3),
        )
        .expect("dial agent via ORLY v2");
        tun.write_all(b"ORLY_V2_TUNNEL_OK").unwrap();
        let mut rx = [0u8; 17];
        tun.read_exact(&mut rx).unwrap();
        assert_eq!(&rx, b"ORLY_V2_TUNNEL_OK");
        drop(tun);

        // 5. Disconnect agent control socket -> agent removed cleanly
        let _ = agent_ctl.shutdown(Shutdown::Both);
        drop(agent_ctl);
        let _ = agent_thread.join();
        std::thread::sleep(Duration::from_millis(80));
        let listed_after = list_relay_agents("127.0.0.1", rport, Some("top-secret-42"), Duration::from_secs(2))
            .expect("empty after disconnect");
        assert!(listed_after.is_empty());
    }

    #[test]
    fn lan_relay_validation_and_roundtrip_all_cmds() {
        assert!(is_allowed_lan_ipv4(Ipv4Addr::new(192, 168, 1, 196), false));
        assert!(is_allowed_lan_ipv4(Ipv4Addr::new(10, 0, 0, 5), false));
        assert!(is_allowed_lan_ipv4(Ipv4Addr::new(172, 16, 5, 1), false));
        assert!(!is_allowed_lan_ipv4(Ipv4Addr::new(8, 8, 8, 8), false));
        assert!(!is_allowed_lan_ipv4(Ipv4Addr::new(127, 0, 0, 1), false));
        assert!(!is_allowed_lan_ipv4(Ipv4Addr::new(239, 255, 42, 1), false));

        // 1. Verify production relay server rejects public IP & privileged port even on test socket
        let prod_like = LanRelayServer::start_for_test().unwrap();
        let port = prod_like.bound_port();
        assert!(!ping_target("127.0.0.1", port, "8.8.8.8", 5555, 400));
        assert!(open_tcp_tunnel("127.0.0.1", port, "127.0.0.1", 22).is_err());

        // 2. Ping reachable + unreachable loopback ports
        let echo_srv = TcpListener::bind("127.0.0.1:0").unwrap();
        let echo_port = echo_srv.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for conn in echo_srv.incoming().flatten() {
                std::thread::spawn(move || {
                    let mut s = conn;
                    let mut buf = [0u8; 256];
                    while let Ok(n) = s.read(&mut buf) {
                        if n == 0 || s.write_all(&buf[..n]).is_err() {
                            break;
                        }
                    }
                });
            }
        });
        assert!(ping_target("127.0.0.1", port, "127.0.0.1", echo_port, 1000));
        let dead = TcpListener::bind("127.0.0.1:0").unwrap();
        let dead_port = dead.local_addr().unwrap().port();
        drop(dead);
        assert!(!ping_target("127.0.0.1", port, "127.0.0.1", dead_port, 600));

        // 3. TCP tunnel bidirectional echo
        let mut tun = open_tcp_tunnel("127.0.0.1", port, "127.0.0.1", echo_port).unwrap();
        tun.write_all(b"CNXN_RELAY_OK").unwrap();
        let mut rx = [0u8; 13];
        tun.read_exact(&mut rx).unwrap();
        assert_eq!(&rx, b"CNXN_RELAY_OK");
        drop(tun);

        // 4. UDP bridge: video forward + audio forward + reverse mic uplink
        let client_v = UdpSocket::bind("127.0.0.1:0").unwrap();
        client_v.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let client_a = UdpSocket::bind("127.0.0.1:0").unwrap();
        client_a.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let src_v = UdpSocket::bind("127.0.0.1:0").unwrap();
        let src_a = UdpSocket::bind("127.0.0.1:0").unwrap();
        src_a.set_read_timeout(Some(Duration::from_secs(2))).unwrap();

        let bridge = open_udp_bridge(
            "127.0.0.1",
            port,
            client_v.local_addr().unwrap().port(),
            client_a.local_addr().unwrap().port(),
            "127.0.0.1",
        )
        .unwrap();

        src_v
            .send_to(b"UDPV_FRAME_1", (bridge.relay_ip.as_str(), bridge.relay_video_port))
            .unwrap();
        let mut vbuf = [0u8; 64];
        let (vn, _) = client_v.recv_from(&mut vbuf).unwrap();
        assert_eq!(&vbuf[..vn], b"UDPV_FRAME_1");

        src_a
            .send_to(b"AUDS_FRAME_1", (bridge.relay_ip.as_str(), bridge.relay_audio_port))
            .unwrap();
        let mut abuf = [0u8; 64];
        let (an, _) = client_a.recv_from(&mut abuf).unwrap();
        assert_eq!(&abuf[..an], b"AUDS_FRAME_1");

        client_a
            .send_to(b"AUDU_MIC_1", (bridge.relay_ip.as_str(), bridge.relay_audio_port))
            .unwrap();
        let mut mbuf = [0u8; 64];
        let (mn, _) = src_a.recv_from(&mut mbuf).unwrap();
        assert_eq!(&mbuf[..mn], b"AUDU_MIC_1");
    }
}
