use sha1::{Digest, Sha1};
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const RELAY_MAGIC: u32 = 0x524C_5931; // "RLY1"
pub const RELAY_VERSION: u8 = 1;
pub const RELAY_HEADER_SIZE: usize = 28;

pub const RELAY_PKT_DATA: u8 = 0x01;
pub const RELAY_PKT_KEEPALIVE: u8 = 0x02;
pub const RELAY_PKT_KEEPALIVE_ACK: u8 = 0x03;

const DSCP_EF_TOS: u32 = 0xB8;
const DSCP_CS4_TOS: u32 = 0x80;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelayEndpoint {
    pub host: String,
    pub port: u16,
    pub token: String,
    pub is_relay: bool,
}

impl RelayEndpoint {
    /// Parses `"relay://host:port/token"`, `"relay://host:port"`, or `"host:port"`
    /// (including bracketed IPv6 literals like `"relay://[::1]:5570/tok"` or `"[::1]:5570"`).
    pub fn parse(spec: &str) -> Result<Self, String> {
        let trimmed = spec.trim();
        if trimmed.is_empty() {
            return Err("Empty relay endpoint".to_string());
        }

        let (is_relay, hp_part, token) = if let Some(rest) = trimmed.strip_prefix("relay://") {
            let (hp, tok) = match rest.split_once('/') {
                Some((hp, t)) => (hp.trim(), t.trim().to_string()),
                None => (rest.trim(), String::new()),
            };
            (true, hp, tok)
        } else {
            (false, trimmed, String::new())
        };

        let (host, port) = parse_host_and_port(hp_part)?;
        Ok(Self {
            host,
            port,
            token,
            is_relay,
        })
    }

    pub fn host_port_string(&self) -> String {
        if self.host.contains(':') {
            format!("[{}]:{}", self.host, self.port)
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }

    pub fn resolve_first(&self) -> io::Result<SocketAddr> {
        let hp = self.host_port_string();
        let mut addrs = hp.to_socket_addrs()?;
        addrs.next().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::AddrNotAvailable,
                format!("No socket address resolved for {hp}"),
            )
        })
    }

    /// Deterministic 32-bit routing session ID derived from the relay token (0 if empty).
    pub fn session_id(&self) -> u32 {
        if self.token.is_empty() {
            return 0;
        }
        let mut hasher = Sha1::new();
        hasher.update(b"omni-relay-sid:");
        hasher.update(self.token.as_bytes());
        let digest = hasher.finalize();
        u32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]])
    }

    /// Computes an 8-byte keyed SHA-1 authentication tag over the 20-byte header prefix and payload.
    pub fn compute_auth_tag(&self, header_prefix_20: &[u8], payload: &[u8]) -> [u8; 8] {
        if self.token.is_empty() {
            return [0u8; 8];
        }
        let mut hasher = Sha1::new();
        hasher.update(self.token.as_bytes());
        hasher.update(b":");
        hasher.update(header_prefix_20);
        hasher.update(payload);
        let digest = hasher.finalize();
        let mut tag = [0u8; 8];
        tag.copy_from_slice(&digest[..8]);
        tag
    }

    pub fn verify_auth_tag(&self, header_prefix_20: &[u8], payload: &[u8], tag: &[u8; 8]) -> bool {
        let expected = self.compute_auth_tag(header_prefix_20, payload);
        let mut diff = 0u8;
        for (a, b) in expected.iter().zip(tag.iter()) {
            diff |= a ^ b;
        }
        diff == 0
    }
}

fn parse_host_and_port(spec: &str) -> Result<(String, u16), String> {
    if spec.is_empty() {
        return Err("Missing host:port in relay endpoint".to_string());
    }
    if let Some(rest) = spec.strip_prefix('[') {
        let (host, after) = rest
            .split_once(']')
            .ok_or_else(|| format!("Unclosed IPv6 bracket in '{spec}'"))?;
        let port_str = after
            .strip_prefix(':')
            .ok_or_else(|| format!("Missing :port after IPv6 host in '{spec}'"))?;
        if host.trim().is_empty() {
            return Err(format!("Empty IPv6 host in '{spec}'"));
        }
        let port = parse_nonzero_port(port_str, spec)?;
        return Ok((host.trim().to_string(), port));
    }

    let (host, port_str) = spec
        .rsplit_once(':')
        .ok_or_else(|| format!("Missing :port in endpoint '{spec}'"))?;
    if host.contains(':') {
        return Err(format!(
            "IPv6 literal must be bracketed with port in '{spec}'"
        ));
    }
    let clean_host = host.trim();
    if clean_host.is_empty() {
        return Err(format!("Empty host in endpoint '{spec}'"));
    }
    let port = parse_nonzero_port(port_str, spec)?;
    Ok((clean_host.to_string(), port))
}

fn parse_nonzero_port(port_str: &str, full_spec: &str) -> Result<u16, String> {
    let port: u16 = port_str
        .trim()
        .parse()
        .map_err(|_| format!("Invalid port '{port_str}' in '{full_spec}'"))?;
    if port == 0 {
        return Err(format!("Port 0 is not allowed in '{full_spec}'"));
    }
    Ok(port)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RelayHeader {
    pub version: u8,
    pub kind: u8,
    pub channel_id: u16,
    pub seq: u32,
    pub timestamp_ms: u32,
    pub session_id: u32,
    pub auth_tag: [u8; 8],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RelayPacket<'a> {
    Data {
        header: RelayHeader,
        payload: &'a [u8],
    },
    Keepalive {
        header: RelayHeader,
    },
    KeepaliveAck {
        header: RelayHeader,
    },
    Raw {
        payload: &'a [u8],
    },
}

pub fn encode_relay_packet(
    endpoint: &RelayEndpoint,
    kind: u8,
    channel_id: u16,
    seq: u32,
    timestamp_ms: u32,
    payload: &[u8],
    out: &mut Vec<u8>,
) {
    out.clear();
    out.reserve(RELAY_HEADER_SIZE + payload.len());
    out.extend_from_slice(&RELAY_MAGIC.to_be_bytes());
    out.push(RELAY_VERSION);
    out.push(kind);
    out.extend_from_slice(&channel_id.to_be_bytes());
    out.extend_from_slice(&seq.to_be_bytes());
    out.extend_from_slice(&timestamp_ms.to_be_bytes());
    out.extend_from_slice(&endpoint.session_id().to_be_bytes());
    let tag = endpoint.compute_auth_tag(&out[..20], payload);
    out.extend_from_slice(&tag);
    out.extend_from_slice(payload);
}

pub fn encode_keepalive_packet(
    endpoint: &RelayEndpoint,
    seq: u32,
    timestamp_ms: u32,
    out: &mut Vec<u8>,
) {
    encode_relay_packet(endpoint, RELAY_PKT_KEEPALIVE, 0, seq, timestamp_ms, &[], out);
}

pub fn decode_relay_packet<'a>(
    endpoint: &RelayEndpoint,
    buf: &'a [u8],
) -> Result<RelayPacket<'a>, String> {
    if buf.len() < RELAY_HEADER_SIZE {
        return Err(format!(
            "Relay packet too short ({} < {RELAY_HEADER_SIZE})",
            buf.len()
        ));
    }
    let magic = u32::from_be_bytes(buf[0..4].try_into().unwrap());
    if magic != RELAY_MAGIC {
        return Err(format!("Bad relay magic 0x{magic:08x}"));
    }
    let version = buf[4];
    if version != RELAY_VERSION {
        return Err(format!("Unsupported relay version {version}"));
    }
    let kind = buf[5];
    let channel_id = u16::from_be_bytes(buf[6..8].try_into().unwrap());
    let seq = u32::from_be_bytes(buf[8..12].try_into().unwrap());
    let timestamp_ms = u32::from_be_bytes(buf[12..16].try_into().unwrap());
    let session_id = u32::from_be_bytes(buf[16..20].try_into().unwrap());
    let mut auth_tag = [0u8; 8];
    auth_tag.copy_from_slice(&buf[20..28]);
    let payload = &buf[RELAY_HEADER_SIZE..];

    let expected_sid = endpoint.session_id();
    if expected_sid != 0 && session_id != expected_sid {
        return Err(format!(
            "Relay session mismatch: got 0x{session_id:08x}, expected 0x{expected_sid:08x}"
        ));
    }
    if !endpoint.verify_auth_tag(&buf[..20], payload, &auth_tag) {
        return Err("Relay auth tag verification failed".to_string());
    }

    let header = RelayHeader {
        version,
        kind,
        channel_id,
        seq,
        timestamp_ms,
        session_id,
        auth_tag,
    };

    match kind {
        RELAY_PKT_DATA => Ok(RelayPacket::Data { header, payload }),
        RELAY_PKT_KEEPALIVE => Ok(RelayPacket::Keepalive { header }),
        RELAY_PKT_KEEPALIVE_ACK => Ok(RelayPacket::KeepaliveAck { header }),
        _ => Err(format!("Unknown relay packet kind {kind}")),
    }
}

fn current_timestamp_ms_u32() -> u32 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| (d.as_millis() & 0xFFFF_FFFF) as u32)
        .unwrap_or(0)
}

pub struct P2pRelaySocket {
    socket: UdpSocket,
    endpoint: RelayEndpoint,
    target_addr: SocketAddr,
    next_seq: AtomicU32,
    tx_scratch: Mutex<Vec<u8>>,
}

impl P2pRelaySocket {
    pub fn bind(local_addr: SocketAddr, endpoint: RelayEndpoint) -> io::Result<Self> {
        let target_addr = endpoint.resolve_first()?;
        let domain = match local_addr {
            SocketAddr::V4(_) => socket2::Domain::IPV4,
            SocketAddr::V6(_) => socket2::Domain::IPV6,
        };
        let sock = socket2::Socket::new(domain, socket2::Type::DGRAM, Some(socket2::Protocol::UDP))?;
        let _ = sock.set_reuse_address(true);
        for sz in [2 * 1024 * 1024, 1024 * 1024, 512 * 1024] {
            if sock.set_recv_buffer_size(sz).is_ok() {
                break;
            }
        }
        for sz in [2 * 1024 * 1024, 1024 * 1024, 512 * 1024] {
            if sock.set_send_buffer_size(sz).is_ok() {
                break;
            }
        }
        if local_addr.is_ipv4() && sock.set_tos(DSCP_EF_TOS).is_err() {
            let _ = sock.set_tos(DSCP_CS4_TOS);
        }
        sock.bind(&socket2::SockAddr::from(local_addr))?;
        let std_sock: UdpSocket = sock.into();
        let _ = std_sock.set_read_timeout(Some(Duration::from_millis(50)));

        Ok(Self {
            socket: std_sock,
            endpoint,
            target_addr,
            next_seq: AtomicU32::new(1),
            tx_scratch: Mutex::new(Vec::with_capacity(2048)),
        })
    }

    pub fn connect_ephemeral(endpoint: RelayEndpoint) -> io::Result<Self> {
        let target_addr = endpoint.resolve_first()?;
        let bind_ip = match target_addr {
            SocketAddr::V4(_) => IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            SocketAddr::V6(_) => IpAddr::V6(Ipv6Addr::UNSPECIFIED),
        };
        Self::bind(SocketAddr::new(bind_ip, 0), endpoint)
    }

    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.socket.local_addr()
    }

    pub fn target_addr(&self) -> SocketAddr {
        self.target_addr
    }

    pub fn endpoint(&self) -> &RelayEndpoint {
        &self.endpoint
    }

    pub fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        self.socket.set_read_timeout(timeout)
    }

    pub fn try_clone_socket(&self) -> io::Result<UdpSocket> {
        self.socket.try_clone()
    }

    pub fn send_data(&self, channel_id: u16, payload: &[u8]) -> io::Result<u32> {
        let seq = self.next_seq.fetch_add(1, Ordering::Relaxed);
        if self.endpoint.is_relay || !self.endpoint.token.is_empty() {
            let ts = current_timestamp_ms_u32();
            let mut buf = self.tx_scratch.lock().unwrap();
            encode_relay_packet(
                &self.endpoint,
                RELAY_PKT_DATA,
                channel_id,
                seq,
                ts,
                payload,
                &mut buf,
            );
            self.socket.send_to(&buf, self.target_addr)?;
        } else {
            self.socket.send_to(payload, self.target_addr)?;
        }
        Ok(seq)
    }

    pub fn send_framed_data(&self, channel_id: u16, payload: &[u8]) -> io::Result<u32> {
        let seq = self.next_seq.fetch_add(1, Ordering::Relaxed);
        let ts = current_timestamp_ms_u32();
        let mut buf = self.tx_scratch.lock().unwrap();
        encode_relay_packet(
            &self.endpoint,
            RELAY_PKT_DATA,
            channel_id,
            seq,
            ts,
            payload,
            &mut buf,
        );
        self.socket.send_to(&buf, self.target_addr)?;
        Ok(seq)
    }

    pub fn send_keepalive(&self) -> io::Result<u32> {
        let seq = self.next_seq.fetch_add(1, Ordering::Relaxed);
        let ts = current_timestamp_ms_u32();
        let mut buf = self.tx_scratch.lock().unwrap();
        encode_keepalive_packet(&self.endpoint, seq, ts, &mut buf);
        self.socket.send_to(&buf, self.target_addr)?;
        Ok(seq)
    }

    pub fn send_keepalive_ack(
        &self,
        peer: SocketAddr,
        seq: u32,
        echo_timestamp_ms: u32,
    ) -> io::Result<usize> {
        let mut buf = self.tx_scratch.lock().unwrap();
        encode_relay_packet(
            &self.endpoint,
            RELAY_PKT_KEEPALIVE_ACK,
            0,
            seq,
            echo_timestamp_ms,
            &[],
            &mut buf,
        );
        self.socket.send_to(&buf, peer)
    }

    pub fn recv_packet<'a>(&self, scratch: &'a mut [u8]) -> io::Result<(SocketAddr, RelayPacket<'a>)> {
        let (n, src) = self.socket.recv_from(scratch)?;
        let pkt = &scratch[..n];
        if self.endpoint.is_relay || !self.endpoint.token.is_empty() {
            let parsed = decode_relay_packet(&self.endpoint, pkt)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
            Ok((src, parsed))
        } else if pkt.len() >= RELAY_HEADER_SIZE
            && u32::from_be_bytes(pkt[0..4].try_into().unwrap()) == RELAY_MAGIC
        {
            let parsed = decode_relay_packet(&self.endpoint, pkt)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
            Ok((src, parsed))
        } else {
            Ok((src, RelayPacket::Raw { payload: pkt }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relay_endpoint_parse_variants() {
        let ep1 = RelayEndpoint::parse("relay://relay.example.com:5570/my-secret-token").unwrap();
        assert_eq!(ep1.host, "relay.example.com");
        assert_eq!(ep1.port, 5570);
        assert_eq!(ep1.token, "my-secret-token");
        assert!(ep1.is_relay);
        assert_eq!(ep1.host_port_string(), "relay.example.com:5570");
        assert_ne!(ep1.session_id(), 0);

        let ep2 = RelayEndpoint::parse("192.168.1.45:5600").unwrap();
        assert_eq!(ep2.host, "192.168.1.45");
        assert_eq!(ep2.port, 5600);
        assert_eq!(ep2.token, "");
        assert!(!ep2.is_relay);
        assert_eq!(ep2.session_id(), 0);

        let ep3 = RelayEndpoint::parse("relay://[::1]:5571/v6tok").unwrap();
        assert_eq!(ep3.host, "::1");
        assert_eq!(ep3.port, 5571);
        assert_eq!(ep3.token, "v6tok");
        assert!(ep3.is_relay);
        assert_eq!(ep3.host_port_string(), "[::1]:5571");

        let ep4 = RelayEndpoint::parse("relay://127.0.0.1:5580").unwrap();
        assert!(ep4.is_relay);
        assert_eq!(ep4.token, "");

        let ep5 = RelayEndpoint::parse("[2001:db8::1]:5600").unwrap();
        assert_eq!(ep5.host, "2001:db8::1");
        assert_eq!(ep5.port, 5600);
        assert!(!ep5.is_relay);

        assert!(RelayEndpoint::parse("").is_err());
        assert!(RelayEndpoint::parse("relay://").is_err());
        assert!(RelayEndpoint::parse("relay://host-no-port/tok").is_err());
        assert!(RelayEndpoint::parse("host-no-port").is_err());
        assert!(RelayEndpoint::parse("relay://127.0.0.1:0/tok").is_err());
        assert!(RelayEndpoint::parse("2001:db8::1").is_err());
    }

    #[test]
    fn authenticated_relay_framing_and_tamper_rejection() {
        let ep = RelayEndpoint::parse("relay://127.0.0.1:5570/omni-v7-secret").unwrap();
        let wrong_ep = RelayEndpoint::parse("relay://127.0.0.1:5570/wrong-secret").unwrap();

        let mut buf = Vec::new();
        let body = b"UDPM-video-chunk-payload";
        encode_relay_packet(&ep, RELAY_PKT_DATA, 1, 42, 12345, body, &mut buf);
        assert_eq!(buf.len(), RELAY_HEADER_SIZE + body.len());

        match decode_relay_packet(&ep, &buf).unwrap() {
            RelayPacket::Data { header, payload } => {
                assert_eq!(header.kind, RELAY_PKT_DATA);
                assert_eq!(header.channel_id, 1);
                assert_eq!(header.seq, 42);
                assert_eq!(header.timestamp_ms, 12345);
                assert_eq!(header.session_id, ep.session_id());
                assert_eq!(payload, body);
            }
            other => panic!("unexpected packet: {other:?}"),
        }

        // Wrong token must fail
        assert!(decode_relay_packet(&wrong_ep, &buf).is_err());

        // Single-bit payload tamper must fail auth tag
        let mut tampered = buf.clone();
        tampered[RELAY_HEADER_SIZE] ^= 0x01;
        assert!(decode_relay_packet(&ep, &tampered).is_err());

        // Keepalive encode/decode
        encode_keepalive_packet(&ep, 77, 9999, &mut buf);
        assert_eq!(buf.len(), RELAY_HEADER_SIZE);
        match decode_relay_packet(&ep, &buf).unwrap() {
            RelayPacket::Keepalive { header } => {
                assert_eq!(header.seq, 77);
                assert_eq!(header.timestamp_ms, 9999);
            }
            other => panic!("unexpected keepalive packet: {other:?}"),
        }
    }

    #[test]
    fn p2p_relay_socket_loopback_data_keepalive_and_direct_mode() {
        // Reserve two loopback ports by binding first, then constructing matching endpoints.
        let srv_ep_placeholder = RelayEndpoint::parse("relay://127.0.0.1:1/loop-tok").unwrap();
        let srv = P2pRelaySocket::bind(
            SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            srv_ep_placeholder,
        )
        .unwrap();
        let srv_port = srv.local_addr().unwrap().port();

        let cli_ep = RelayEndpoint::parse(&format!("relay://127.0.0.1:{srv_port}/loop-tok")).unwrap();
        let cli = P2pRelaySocket::bind(
            SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            cli_ep.clone(),
        )
        .unwrap();
        cli.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        srv.set_read_timeout(Some(Duration::from_secs(2))).unwrap();

        // 1. Keepalive -> ACK roundtrip
        let ka_seq = cli.send_keepalive().unwrap();
        let mut rx_buf = [0u8; 2048];
        let (peer_addr, pkt) = srv.recv_packet(&mut rx_buf).unwrap();
        match pkt {
            RelayPacket::Keepalive { header } => {
                assert_eq!(header.seq, ka_seq);
                srv.send_keepalive_ack(peer_addr, header.seq, header.timestamp_ms)
                    .unwrap();
            }
            other => panic!("expected Keepalive, got {other:?}"),
        }
        let (_, ack_pkt) = cli.recv_packet(&mut rx_buf).unwrap();
        match ack_pkt {
            RelayPacket::KeepaliveAck { header } => {
                assert_eq!(header.seq, ka_seq);
            }
            other => panic!("expected KeepaliveAck, got {other:?}"),
        }

        // 2. Authenticated data packet roundtrip
        let data = b"hello-omni-relay-v7";
        let d_seq = cli.send_data(2, data).unwrap();
        let (_, data_pkt) = srv.recv_packet(&mut rx_buf).unwrap();
        match data_pkt {
            RelayPacket::Data { header, payload } => {
                assert_eq!(header.seq, d_seq);
                assert_eq!(header.channel_id, 2);
                assert_eq!(payload, data);
            }
            other => panic!("expected Data, got {other:?}"),
        }

        // 3. Rogue packet with wrong token fails recv_packet authentication
        let rogue_ep = RelayEndpoint::parse(&format!("relay://127.0.0.1:{srv_port}/rogue")).unwrap();
        let rogue = P2pRelaySocket::connect_ephemeral(rogue_ep).unwrap();
        rogue.send_data(1, b"spoofed").unwrap();
        let rogue_res = srv.recv_packet(&mut rx_buf);
        assert!(rogue_res.is_err());

        // 4. Direct host:port mode (no relay://, no token)
        let direct_rx_ep = RelayEndpoint::parse("127.0.0.1:1").unwrap();
        let direct_rx = P2pRelaySocket::bind(
            SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            direct_rx_ep,
        )
        .unwrap();
        let direct_port = direct_rx.local_addr().unwrap().port();
        let direct_tx = P2pRelaySocket::connect_ephemeral(
            RelayEndpoint::parse(&format!("127.0.0.1:{direct_port}")).unwrap(),
        )
        .unwrap();
        direct_tx.send_data(0, b"raw-udp-payload").unwrap();
        let (_, raw_pkt) = direct_rx.recv_packet(&mut rx_buf).unwrap();
        match raw_pkt {
            RelayPacket::Raw { payload } => assert_eq!(payload, b"raw-udp-payload"),
            other => panic!("expected Raw, got {other:?}"),
        }
    }
}
