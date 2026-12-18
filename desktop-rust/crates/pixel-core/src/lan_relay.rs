use crate::discovery::local_ipv4_for_target;
use socket2::SockRef;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, SocketAddrV4, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::Arc;
use std::time::Duration;

pub const LAN_RELAY_DEFAULT_PORT: u16 = 5571;
pub const MAGIC_ORLY: u32 = 0x4F52_4C59; // "ORLY"
pub const ORLY_VERSION: u8 = 1;
pub const REPLY_OK: u32 = 0x524F_4B31; // "ROK1"
pub const REPLY_ERR: u32 = 0x5245_5252; // "RERR"

pub const CMD_PING_TARGET: u8 = 1;
pub const CMD_TCP_TUNNEL: u8 = 2;
pub const CMD_UDP_BRIDGE: u8 = 3;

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
        Self::start_inner(port, false)
    }

    pub fn start_for_test() -> io::Result<Self> {
        Self::start_inner(0, true)
    }

    fn start_inner(port: u16, allow_loopback: bool) -> io::Result<Self> {
        let bind_host = if allow_loopback { "127.0.0.1" } else { "0.0.0.0" };
        let listener = match TcpListener::bind((bind_host, port)) {
            Ok(l) => l,
            Err(e) if port != 0 => TcpListener::bind((bind_host, 0)).map_err(|_| e)?,
            Err(e) => return Err(e),
        };
        let bound_port = listener.local_addr()?.port();
        let _ = listener.set_nonblocking(true);

        let running = Arc::new(AtomicBool::new(true));
        let run = Arc::clone(&running);
        std::thread::Builder::new()
            .name("orly-lan-relay".into())
            .spawn(move || {
                while run.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let _ = stream.set_nonblocking(false);
                            let run_c = Arc::clone(&run);
                            std::thread::Builder::new()
                                .name("orly-conn".into())
                                .spawn(move || {
                                    let _ = handle_client(stream, allow_loopback, run_c);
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

fn handle_client(mut stream: TcpStream, allow_loopback: bool, running: Arc<AtomicBool>) -> io::Result<()> {
    let client_ip = stream
        .peer_addr()
        .ok()
        .and_then(|a| to_ipv4(a.ip()))
        .ok_or_else(|| io::Error::new(io::ErrorKind::PermissionDenied, "non-IPv4 client rejected"))?;
    if !is_allowed_lan_ipv4(client_ip, allow_loopback) {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "non-LAN client rejected"));
    }

    set_keepalive_and_nodelay(&stream);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

    let mut hdr = [0u8; 6];
    stream.read_exact(&mut hdr)?;
    let magic = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]);
    let ver = hdr[4];
    let cmd = hdr[5];
    if magic != MAGIC_ORLY || ver != ORLY_VERSION {
        write_reply(&mut stream, REPLY_ERR);
        return Ok(());
    }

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
            set_keepalive_and_nodelay(&target);
            let _ = stream.set_read_timeout(None);
            let _ = stream.set_write_timeout(None);
            let _ = target.set_read_timeout(None);
            let _ = target.set_write_timeout(None);
            write_reply(&mut stream, REPLY_OK);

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

#[cfg(test)]
mod tests {
    use super::*;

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
