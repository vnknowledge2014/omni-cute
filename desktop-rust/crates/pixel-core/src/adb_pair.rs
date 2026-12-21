use crate::adb_crypto::AdbCrypto;
use crate::adb_tls::{
    build_adb_tls_client_config, complete_tls_client_handshake, tls_server_name_for_socket,
};
use curve25519_dalek::constants::ED25519_BASEPOINT_POINT;
use curve25519_dalek::edwards::{CompressedEdwardsY, EdwardsPoint};
use curve25519_dalek::scalar::Scalar;
use curve25519_dalek::traits::IsIdentity;
use rand::RngCore;
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_128_GCM};
use ring::digest::{Context as DigestContext, SHA512};
use ring::hkdf::{KeyType, Salt, HKDF_SHA256};
use rustls::ClientConnection;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};
use zeroize::{Zeroize, Zeroizing};

/// Pairing packet header version (`kCurrentKeyHeaderVersion` in AOSP `pairing_connection.cpp`).
pub const PAIRING_PACKET_VERSION: u8 = 1;
/// `PairingPacket::SPAKE2_MSG` (`pairing.proto`).
pub const PAIRING_PACKET_TYPE_SPAKE2_MSG: u8 = 0;
/// `PairingPacket::PEER_INFO` (`pairing.proto`).
pub const PAIRING_PACKET_TYPE_PEER_INFO: u8 = 1;
/// Wire size of packed `PairingPacketHeader`: `version(1) + type(1) + payload_len(4 BE)`.
pub const PAIRING_HEADER_SIZE: usize = 6;
/// Fixed size of `PeerInfo` struct in AOSP (`kMaxPeerInfoSize = 8192`).
pub const PEER_INFO_SIZE: usize = 8192;
/// Hard DoS bound on pairing packet payloads (`kMaxPayloadSize = kMaxPeerInfoSize * 2 = 16384`).
pub const MAX_PAIRING_PAYLOAD_SIZE: usize = PEER_INFO_SIZE * 2;

/// `PeerInfoType::ADB_RSA_PUB_KEY` (`pairing_connection.h`).
pub const PEER_INFO_TYPE_ADB_RSA_PUB_KEY: u8 = 0;
/// `PeerInfoType::ADB_DEVICE_GUID` (`pairing_connection.h`).
pub const PEER_INFO_TYPE_ADB_DEVICE_GUID: u8 = 1;

/// RFC 5705 TLS exporter label matching AOSP `tls_connection.cpp` (`sizeof("adb-label") == 10`, includes trailing NUL).
pub const ADB_EXPORTED_KEY_LABEL: &[u8] = b"adb-label\0";
/// RFC 5705 TLS exported keying material length (`kExportedKeySize = 64`).
pub const ADB_EXPORTED_KEY_SIZE: usize = 64;

/// SPAKE2 client identity matching AOSP `pairing_auth.cpp` (`sizeof("adb pair client") == 16`, includes trailing NUL).
pub const ADB_SPAKE2_CLIENT_NAME: &[u8] = b"adb pair client\0";
/// SPAKE2 server identity matching AOSP `pairing_auth.cpp` (`sizeof("adb pair server") == 16`, includes trailing NUL).
pub const ADB_SPAKE2_SERVER_NAME: &[u8] = b"adb pair server\0";

/// HKDF-SHA256 info string matching AOSP `aes_128_gcm.cpp` (`sizeof(info) - 1 == 32`, NO trailing NUL).
pub const ADB_PAIRING_HKDF_INFO: &[u8] = b"adb pairing_auth aes-128-gcm key";

/// BoringSSL `spake25519.cc` Ed25519 point `M` (compressed Edwards Y).
const BORINGSSL_SPAKE2_M_BYTES: [u8; 32] = [
    0x5a, 0xda, 0x7e, 0x4b, 0xf6, 0xdd, 0xd9, 0xad, 0xb6, 0x62, 0x6d, 0x32, 0x13, 0x1c, 0x6b, 0x5c,
    0x51, 0xa1, 0xe3, 0x47, 0xa3, 0x47, 0x8f, 0x53, 0xcf, 0xcf, 0x44, 0x1b, 0x88, 0xee, 0xd1, 0x2e,
];

/// BoringSSL `spake25519.cc` Ed25519 point `N` (compressed Edwards Y).
const BORINGSSL_SPAKE2_N_BYTES: [u8; 32] = [
    0x10, 0xe3, 0xdf, 0x0a, 0xe3, 0x7d, 0x8e, 0x7a, 0x99, 0xb5, 0xfe, 0x74, 0xb4, 0x46, 0x72, 0x10,
    0x3d, 0xbd, 0xdc, 0xbd, 0x06, 0xaf, 0x68, 0x0d, 0x71, 0x32, 0x9a, 0x11, 0x69, 0x3b, 0xc7, 0x78,
];

/// Result of a successful native Android 11–16 Wireless Debugging pairing exchange.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairingResult {
    /// Device mDNS service GUID (e.g. `"adb-8B2Y0SWD9-vJpVJf"`).
    pub device_guid: String,
    /// `PeerInfo.type` returned by Android (`PEER_INFO_TYPE_ADB_DEVICE_GUID == 1`).
    pub peer_info_type: u8,
    /// Target pairing socket address (`ip:port`).
    pub peer_addr: String,
}

/// 6-byte wire header (`PairingPacketHeader` in AOSP `pairing_connection.cpp`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PairingPacketHeader {
    pub version: u8,
    pub packet_type: u8,
    pub payload_len: u32,
}

impl PairingPacketHeader {
    pub fn encode(&self) -> [u8; PAIRING_HEADER_SIZE] {
        let mut out = [0u8; PAIRING_HEADER_SIZE];
        out[0] = self.version;
        out[1] = self.packet_type;
        out[2..6].copy_from_slice(&self.payload_len.to_be_bytes());
        out
    }

    pub fn decode(raw: &[u8; PAIRING_HEADER_SIZE]) -> Result<Self, String> {
        let version = raw[0];
        let packet_type = raw[1];
        let payload_len = u32::from_be_bytes(raw[2..6].try_into().unwrap());
        if version != PAIRING_PACKET_VERSION {
            return Err(format!(
                "Unsupported pairing packet version {version} (expected {PAIRING_PACKET_VERSION})"
            ));
        }
        if packet_type != PAIRING_PACKET_TYPE_SPAKE2_MSG
            && packet_type != PAIRING_PACKET_TYPE_PEER_INFO
        {
            return Err(format!("Unknown pairing packet type {packet_type}"));
        }
        if payload_len == 0 || (payload_len as usize) > MAX_PAIRING_PAYLOAD_SIZE {
            return Err(format!(
                "Invalid pairing payload length {payload_len} (must be 1..={MAX_PAIRING_PAYLOAD_SIZE})"
            ));
        }
        Ok(Self {
            version,
            packet_type,
            payload_len,
        })
    }
}

/// BoringSSL SPAKE2/Ed25519 participant role (`spake2_role_alice` = client, `spake2_role_bob` = server).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Spake2Role {
    Alice,
    Bob,
}

/// Pure-Rust implementation of BoringSSL's `SPAKE2` over Ed25519 (`crypto/curve25519/spake25519.cc`),
/// matching BoringSSL's cofactor-clearing `left_shift_3` ephemeral scalar, `password_scalar`
/// prime-order projection hack, `kMBytes`/`kNBytes` points, and SHA-512 length-prefixed transcript
/// byte-for-byte.
pub struct Spake25519 {
    role: Spake2Role,
    my_name: Vec<u8>,
    their_name: Vec<u8>,
    /// Unshifted reduced ephemeral scalar `x` (BoringSSL's `ctx->private_key` is `8 * x`).
    ephemeral_scalar: Scalar,
    /// Reduced password scalar `s = SHA512(password) mod l`.
    password_scalar: Scalar,
    /// Full 64-byte `SHA512(password)` included verbatim in the final transcript hash.
    password_hash: [u8; 64],
    /// Outgoing 32-byte compressed Edwards point `P*`.
    my_msg: [u8; 32],
    finished: bool,
}

impl Drop for Spake25519 {
    fn drop(&mut self) {
        self.ephemeral_scalar.zeroize();
        self.password_scalar.zeroize();
        self.password_hash.zeroize();
        self.my_msg.zeroize();
    }
}

/// Computes the prime-order component `P_prime = (8^-1 mod l) * (8 * P)` of a BoringSSL
/// Ed25519 generator (`M` or `N`).
///
/// In BoringSSL `spake25519.cc`, `password_scalar` is adjusted by adding multiples of the prime
/// order `l` until `s' ≡ 0 (mod 8)` while `s' ≡ s (mod l)`. For any Ed25519 point `P = P_prime + P_8`,
/// `s' * P = s * P_prime + 0 = s * ((8^-1 mod l) * (8 * P))` identically!
fn boringssl_prime_order_point(encoded: &[u8; 32]) -> EdwardsPoint {
    let pt = CompressedEdwardsY(*encoded)
        .decompress()
        .expect("BoringSSL SPAKE2 M/N constant must be a valid Ed25519 point");
    let inv_8 = Scalar::from(8u8).invert();
    inv_8 * pt.mul_by_cofactor()
}

impl Spake25519 {
    /// Starts a new BoringSSL-compatible SPAKE2/Ed25519 session using OS CSPRNG.
    pub fn start(
        role: Spake2Role,
        my_name: &[u8],
        their_name: &[u8],
        password: &[u8],
    ) -> Self {
        let mut wide_rand = Zeroizing::new([0u8; 64]);
        rand::rngs::OsRng.fill_bytes(&mut *wide_rand);
        Self::start_with_ephemeral_wide(role, my_name, their_name, password, &wide_rand)
    }

    /// Deterministic constructor (taking 64 wide ephemeral bytes) for exact vector testing.
    pub(crate) fn start_with_ephemeral_wide(
        role: Spake2Role,
        my_name: &[u8],
        their_name: &[u8],
        password: &[u8],
        ephemeral_wide: &[u8; 64],
    ) -> Self {
        let x = Scalar::from_bytes_mod_order_wide(ephemeral_wide);
        // P = (8 * x) * B (basepoint B has prime order l, so (8*x mod l)*B == (8*x)*B).
        let p_point = (Scalar::from(8u8) * x) * ED25519_BASEPOINT_POINT;

        let mut pw_ctx = DigestContext::new(&SHA512);
        pw_ctx.update(password);
        let pw_digest = pw_ctx.finish();
        let mut password_hash = [0u8; 64];
        password_hash.copy_from_slice(pw_digest.as_ref());

        let password_scalar = Scalar::from_bytes_mod_order_wide(&password_hash);

        let mask_base = match role {
            Spake2Role::Alice => boringssl_prime_order_point(&BORINGSSL_SPAKE2_M_BYTES),
            Spake2Role::Bob => boringssl_prime_order_point(&BORINGSSL_SPAKE2_N_BYTES),
        };
        let mask = password_scalar * mask_base;
        let p_star = p_point + mask;
        let my_msg = p_star.compress().to_bytes();

        Self {
            role,
            my_name: my_name.to_vec(),
            their_name: their_name.to_vec(),
            ephemeral_scalar: x,
            password_scalar,
            password_hash,
            my_msg,
            finished: false,
        }
    }

    /// Returns the 32-byte SPAKE2 message (`P*`) to send to the peer.
    pub fn my_msg(&self) -> &[u8; 32] {
        &self.my_msg
    }

    /// Processes the peer's 32-byte SPAKE2 message (`Q*`) and derives the 64-byte SHA-512
    /// shared key material matching BoringSSL `SPAKE2_process_msg`.
    pub fn process_msg(&mut self, their_msg: &[u8]) -> Result<Zeroizing<[u8; 64]>, String> {
        if self.finished {
            return Err("SPAKE2 session already finalized".to_string());
        }
        if their_msg.len() != 32 {
            return Err(format!(
                "Invalid SPAKE2 message length: {} (expected 32)",
                their_msg.len()
            ));
        }
        self.finished = true;

        let mut their_arr = [0u8; 32];
        their_arr.copy_from_slice(their_msg);
        let q_star = CompressedEdwardsY(their_arr)
            .decompress()
            .ok_or_else(|| "Peer SPAKE2 message is not a valid Ed25519 point".to_string())?;

        // Unmask peer's message: Q = Q* - password_scalar * (N for Alice, M for Bob).
        let peer_mask_base = match self.role {
            Spake2Role::Alice => boringssl_prime_order_point(&BORINGSSL_SPAKE2_N_BYTES),
            Spake2Role::Bob => boringssl_prime_order_point(&BORINGSSL_SPAKE2_M_BYTES),
        };
        let peer_mask = self.password_scalar * peer_mask_base;
        let q_ext = q_star - peer_mask;

        // Shared DH point: BoringSSL computes (8 * x) * Q_ext. Multiplying by cofactor 8 FIRST
        // clears any 8-torsion component (including from peers without the password_scalar hack),
        // then multiplying by `x` yields the exact same Ed25519 point!
        let dh_shared = self.ephemeral_scalar * q_ext.mul_by_cofactor();
        if dh_shared.is_identity() {
            return Err("Degenerate SPAKE2 shared point (identity element)".to_string());
        }
        let mut dh_encoded = Zeroizing::new(dh_shared.compress().to_bytes());

        // SHA-512 transcript (always Alice before Bob, each field prefixed with 8-byte LE length).
        let mut sha = DigestContext::new(&SHA512);
        match self.role {
            Spake2Role::Alice => {
                update_len_prefixed(&mut sha, &self.my_name);
                update_len_prefixed(&mut sha, &self.their_name);
                update_len_prefixed(&mut sha, &self.my_msg);
                update_len_prefixed(&mut sha, &their_arr);
            }
            Spake2Role::Bob => {
                update_len_prefixed(&mut sha, &self.their_name);
                update_len_prefixed(&mut sha, &self.my_name);
                update_len_prefixed(&mut sha, &their_arr);
                update_len_prefixed(&mut sha, &self.my_msg);
            }
        }
        update_len_prefixed(&mut sha, &*dh_encoded);
        update_len_prefixed(&mut sha, &self.password_hash);
        dh_encoded.zeroize();

        let digest = sha.finish();
        let mut out = Zeroizing::new([0u8; 64]);
        out.copy_from_slice(digest.as_ref());
        Ok(out)
    }
}

fn update_len_prefixed(sha: &mut DigestContext, data: &[u8]) {
    sha.update(&(data.len() as u64).to_le_bytes());
    sha.update(data);
}

struct HkdfAes128Len;

impl KeyType for HkdfAes128Len {
    fn len(&self) -> usize {
        16
    }
}

/// AES-128-GCM cipher matching AOSP `packages/modules/adb/pairing_auth/aes_128_gcm.cpp`.
///
/// - Key derivation: HKDF-SHA256 with empty salt, IKM = 64-byte SPAKE2 key,
///   info = `"adb pairing_auth aes-128-gcm key"` (32 bytes, no NUL), output = 16 bytes.
/// - Nonce: 12 bytes = `u64_le(sequence) || [0, 0, 0, 0]` (`enc_sequence` & `dec_sequence`
///   increment independently starting from 0).
/// - AAD: empty `&[]`.
pub struct PairingAes128Gcm {
    key: LessSafeKey,
    enc_seq: u64,
    dec_seq: u64,
}

impl PairingAes128Gcm {
    pub fn new(key_material: &[u8]) -> Result<Self, String> {
        if key_material.is_empty() {
            return Err("Empty SPAKE2 key material".to_string());
        }
        let salt = Salt::new(HKDF_SHA256, &[]);
        let prk = salt.extract(key_material);
        let okm = prk
            .expand(&[ADB_PAIRING_HKDF_INFO], HkdfAes128Len)
            .map_err(|_| "HKDF-SHA256 expand failed".to_string())?;
        let mut raw_key = Zeroizing::new([0u8; 16]);
        okm.fill(&mut *raw_key)
            .map_err(|_| "HKDF-SHA256 fill failed".to_string())?;

        let unbound = UnboundKey::new(&AES_128_GCM, &*raw_key)
            .map_err(|_| "AES-128-GCM key init failed".to_string())?;
        Ok(Self {
            key: LessSafeKey::new(unbound),
            enc_seq: 0,
            dec_seq: 0,
        })
    }

    pub fn encrypt(&mut self, plaintext: &[u8]) -> Result<Vec<u8>, String> {
        // Reserve and advance the sequence BEFORE sealing so a failed seal or u64::MAX
        // boundary can never reuse a nonce under the same key.
        if self.enc_seq == u64::MAX {
            return Err("AES-128-GCM encrypt sequence exhausted".to_string());
        }
        let seq = self.enc_seq;
        self.enc_seq += 1;
        let mut nonce_bytes = [0u8; 12];
        nonce_bytes[0..8].copy_from_slice(&seq.to_le_bytes());
        let nonce = Nonce::assume_unique_for_key(nonce_bytes);
        let mut in_out = Vec::with_capacity(plaintext.len() + AES_128_GCM.tag_len());
        in_out.extend_from_slice(plaintext);
        self.key
            .seal_in_place_append_tag(nonce, Aad::empty(), &mut in_out)
            .map_err(|_| "AES-128-GCM seal failed".to_string())?;
        Ok(in_out)
    }

    pub fn decrypt(&mut self, ciphertext: &[u8]) -> Result<Vec<u8>, String> {
        if ciphertext.len() < AES_128_GCM.tag_len() {
            return Err("AES-128-GCM ciphertext shorter than authentication tag".to_string());
        }
        if self.dec_seq == u64::MAX {
            return Err("AES-128-GCM decrypt sequence exhausted".to_string());
        }
        let seq = self.dec_seq;
        self.dec_seq += 1;
        let mut nonce_bytes = [0u8; 12];
        nonce_bytes[0..8].copy_from_slice(&seq.to_le_bytes());
        let nonce = Nonce::assume_unique_for_key(nonce_bytes);
        let mut in_out = ciphertext.to_vec();
        let plain_len = self
            .key
            .open_in_place(nonce, Aad::empty(), &mut in_out)
            .map_err(|_| {
                "Pairing authentication failed (wrong pairing code or tampered packet)".to_string()
            })?
            .len();
        in_out.truncate(plain_len);
        Ok(in_out)
    }
}

/// Builds the 8192-byte `PeerInfo` payload containing our `ADB_RSA_PUB_KEY` null-padded to 8192 bytes.
pub fn encode_rsa_pubkey_peer_info(
    crypto: &AdbCrypto,
    user_host: &str,
) -> Result<[u8; PEER_INFO_SIZE], String> {
    let pub_payload = crypto
        .encode_adb_public_key_payload(user_host)
        .map_err(|e| format!("Encode ADB RSA public key failed: {e}"))?;
    if pub_payload.len() > PEER_INFO_SIZE - 1 {
        return Err(format!(
            "ADB RSA public key payload too large ({} > {})",
            pub_payload.len(),
            PEER_INFO_SIZE - 1
        ));
    }
    let mut peer_info = [0u8; PEER_INFO_SIZE];
    peer_info[0] = PEER_INFO_TYPE_ADB_RSA_PUB_KEY;
    peer_info[1..1 + pub_payload.len()].copy_from_slice(&pub_payload);
    Ok(peer_info)
}

/// Parses a decrypted 8192-byte `PeerInfo` payload returned by Android `adbd`.
pub fn decode_device_guid_peer_info(peer_info: &[u8]) -> Result<(u8, String), String> {
    if peer_info.len() != PEER_INFO_SIZE {
        return Err(format!(
            "Invalid decrypted PeerInfo size: {} (expected {PEER_INFO_SIZE})",
            peer_info.len()
        ));
    }
    let kind = peer_info[0];
    if kind != PEER_INFO_TYPE_ADB_DEVICE_GUID {
        return Err(format!(
            "Unexpected PeerInfo type {kind} from Android device (expected ADB_DEVICE_GUID={PEER_INFO_TYPE_ADB_DEVICE_GUID})"
        ));
    }
    let data = &peer_info[1..];
    let end = data.iter().position(|&b| b == 0).unwrap_or(data.len());
    let guid = std::str::from_utf8(&data[..end])
        .map_err(|e| format!("Invalid UTF-8 in device GUID: {e}"))?
        .trim()
        .to_string();
    if guid.is_empty() {
        return Err("Android device returned empty ADB_DEVICE_GUID".to_string());
    }
    Ok((kind, guid))
}

/// Parses `"host:port"` or `"[ipv6]:port"` into a `SocketAddr`.
fn resolve_pairing_addr(addr: &str) -> Result<SocketAddr, String> {
    if let Ok(sa) = addr.parse::<SocketAddr>() {
        return Ok(sa);
    }
    addr.to_socket_addrs()
        .map_err(|e| format!("Invalid pairing address '{addr}': {e}"))?
        .next()
        .ok_or_else(|| format!("Could not resolve pairing address '{addr}'"))
}

/// Writes all `data` over `conn` + `sock`, enforcing the hard wall-clock `deadline` on every step.
fn tls_write_all_deadline(
    conn: &mut ClientConnection,
    sock: &mut TcpStream,
    data: &[u8],
    deadline: Instant,
) -> Result<(), String> {
    conn.writer()
        .write_all(data)
        .map_err(|e| format!("TLS encrypt pairing payload failed: {e}"))?;
    conn.writer()
        .flush()
        .map_err(|e| format!("TLS flush pairing payload failed: {e}"))?;
    while conn.wants_write() {
        let rem = deadline.saturating_duration_since(Instant::now());
        if rem.is_zero() {
            return Err("Pairing TLS write timed out".to_string());
        }
        let _ = sock.set_write_timeout(Some(rem));
        match conn.write_tls(sock) {
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e)
                if e.kind() == io::ErrorKind::WouldBlock
                    || e.kind() == io::ErrorKind::TimedOut =>
            {
                if Instant::now() >= deadline {
                    return Err("Pairing TLS write timed out".to_string());
                }
            }
            Err(e) => return Err(format!("Pairing TLS write failed: {e}")),
        }
    }
    sock.flush()
        .map_err(|e| format!("Pairing socket flush failed: {e}"))?;
    Ok(())
}

/// Reads exactly `dst.len()` plaintext bytes over `conn` + `sock`, updating the TCP socket timeout
/// to the remaining wall-clock budget before every read so a slowloris trickle cannot bypass `deadline`.
fn tls_read_exact_deadline(
    conn: &mut ClientConnection,
    sock: &mut TcpStream,
    mut dst: &mut [u8],
    deadline: Instant,
) -> Result<(), String> {
    while !dst.is_empty() {
        match conn.reader().read(dst) {
            Ok(0) => {
                return Err("Pairing peer closed connection unexpectedly".to_string());
            }
            Ok(n) => {
                dst = &mut dst[n..];
                continue;
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
            Err(e) => return Err(format!("Pairing TLS read error: {e}")),
        }

        // Flush any TLS control packets before blocking for more ciphertext.
        while conn.wants_write() {
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                return Err("Pairing TLS read timed out".to_string());
            }
            let _ = sock.set_write_timeout(Some(rem));
            let _ = conn.write_tls(sock);
        }

        let rem = deadline.saturating_duration_since(Instant::now());
        if rem.is_zero() {
            return Err("Pairing TLS read timed out".to_string());
        }
        let _ = sock.set_read_timeout(Some(rem));
        match conn.read_tls(sock) {
            Ok(0) => {
                return Err("Pairing peer closed connection unexpectedly".to_string());
            }
            Ok(_) => {
                conn.process_new_packets()
                    .map_err(|e| format!("Pairing TLS record error: {e}"))?;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e)
                if e.kind() == io::ErrorKind::WouldBlock
                    || e.kind() == io::ErrorKind::TimedOut =>
            {
                if Instant::now() >= deadline {
                    return Err("Pairing TLS read timed out".to_string());
                }
            }
            Err(e) => return Err(format!("Pairing TLS read failed: {e}")),
        }
    }
    Ok(())
}

fn write_pairing_packet_deadline(
    conn: &mut ClientConnection,
    sock: &mut TcpStream,
    packet_type: u8,
    payload: &[u8],
    deadline: Instant,
) -> Result<(), String> {
    if payload.is_empty() || payload.len() > MAX_PAIRING_PAYLOAD_SIZE {
        return Err(format!(
            "Refusing to send pairing payload of invalid size {}",
            payload.len()
        ));
    }
    let hdr = PairingPacketHeader {
        version: PAIRING_PACKET_VERSION,
        packet_type,
        payload_len: payload.len() as u32,
    };
    let mut frame = Vec::with_capacity(PAIRING_HEADER_SIZE + payload.len());
    frame.extend_from_slice(&hdr.encode());
    frame.extend_from_slice(payload);
    tls_write_all_deadline(conn, sock, &frame, deadline)
}

fn read_pairing_packet_deadline(
    conn: &mut ClientConnection,
    sock: &mut TcpStream,
    expected_type: u8,
    deadline: Instant,
) -> Result<Vec<u8>, String> {
    let mut raw_hdr = [0u8; PAIRING_HEADER_SIZE];
    tls_read_exact_deadline(conn, sock, &mut raw_hdr, deadline)?;
    let hdr = PairingPacketHeader::decode(&raw_hdr)?;
    if hdr.packet_type != expected_type {
        return Err(format!(
            "Unexpected pairing packet type {} (expected {expected_type})",
            hdr.packet_type
        ));
    }
    let mut payload = vec![0u8; hdr.payload_len as usize];
    tls_read_exact_deadline(conn, sock, &mut payload, deadline)?;
    Ok(payload)
}

/// Pairs natively with an Android 11–16 device advertising `_adb-tls-pairing._tcp`
/// using pure-Rust mutual TLS 1.3 + RFC 5705 EKM + BoringSSL Ed25519 SPAKE2 + HKDF-SHA256
/// + AES-128-GCM `PeerInfo` exchange (zero external `adb` binary required!).
pub fn adb_pair_native(
    addr: &str,
    password: &str,
    crypto: &AdbCrypto,
    timeout: Duration,
) -> Result<PairingResult, String> {
    if password.is_empty() {
        return Err("Pairing code/password must not be empty".to_string());
    }
    let sock_addr = resolve_pairing_addr(addr)?;
    let sock = TcpStream::connect_timeout(&sock_addr, timeout.min(Duration::from_secs(10)))
        .map_err(|e| format!("TCP connect to pairing endpoint {addr} failed: {e}"))?;
    adb_pair_over_stream(sock, addr, password, crypto, timeout)
}

/// Runs the Android 11–16 Wireless Debugging pairing protocol over an already-connected `TcpStream`.
pub fn adb_pair_over_stream(
    mut sock: TcpStream,
    peer_label: &str,
    password: &str,
    crypto: &AdbCrypto,
    timeout: Duration,
) -> Result<PairingResult, String> {
    if password.is_empty() {
        return Err("Pairing code/password must not be empty".to_string());
    }

    let _ = sock.set_nodelay(true);
    let deadline = Instant::now() + timeout;

    // 1. Mutual TLS 1.3 handshake with self-signed X.509v3 cert wrapping AdbCrypto.
    let tls_cfg = build_adb_tls_client_config(crypto)?;
    let server_name = tls_server_name_for_socket(&sock);
    let mut conn = ClientConnection::new(tls_cfg, server_name)
        .map_err(|e| format!("Create pairing TLS client failed: {e}"))?;

    complete_tls_client_handshake(&mut conn, &mut sock, deadline)?;

    // 2. RFC 5705 export_keying_material with label b"adb-label\0" (64 bytes, no context),
    //    concatenated as `password || exported_key[0..64]` (matching AOSP pairing_connection.cpp:192-199).
    let mut exported_key = Zeroizing::new([0u8; ADB_EXPORTED_KEY_SIZE]);
    conn.export_keying_material(&mut *exported_key, ADB_EXPORTED_KEY_LABEL, None)
        .map_err(|e| format!("TLS export_keying_material failed: {e}"))?;

    let mut pake_password =
        Zeroizing::new(Vec::with_capacity(password.len() + ADB_EXPORTED_KEY_SIZE));
    pake_password.extend_from_slice(password.as_bytes());
    pake_password.extend_from_slice(&*exported_key);

    // 3. BoringSSL Ed25519 SPAKE2 (Alice = "adb pair client\0", Bob = "adb pair server\0").
    let mut spake2 = Spake25519::start(
        Spake2Role::Alice,
        ADB_SPAKE2_CLIENT_NAME,
        ADB_SPAKE2_SERVER_NAME,
        &pake_password,
    );

    // 4. Exchange SPAKE2_MSG packets with strict wall-clock deadline enforcement.
    write_pairing_packet_deadline(
        &mut conn,
        &mut sock,
        PAIRING_PACKET_TYPE_SPAKE2_MSG,
        spake2.my_msg(),
        deadline,
    )?;
    let their_spake2_msg = read_pairing_packet_deadline(
        &mut conn,
        &mut sock,
        PAIRING_PACKET_TYPE_SPAKE2_MSG,
        deadline,
    )?;
    let shared_key = spake2.process_msg(&their_spake2_msg)?;

    // 5. Derive AES-128-GCM cipher via HKDF-SHA256 and exchange encrypted 8192-byte PeerInfo.
    let mut cipher = PairingAes128Gcm::new(&*shared_key)?;
    let our_peer_info = encode_rsa_pubkey_peer_info(crypto, "pixel-mirror")?;
    let encrypted_peer_info = cipher.encrypt(&our_peer_info)?;

    write_pairing_packet_deadline(
        &mut conn,
        &mut sock,
        PAIRING_PACKET_TYPE_PEER_INFO,
        &encrypted_peer_info,
        deadline,
    )?;

    let their_encrypted_peer_info = read_pairing_packet_deadline(
        &mut conn,
        &mut sock,
        PAIRING_PACKET_TYPE_PEER_INFO,
        deadline,
    )?;
    let their_peer_info = cipher.decrypt(&their_encrypted_peer_info)?;
    let (peer_info_type, device_guid) = decode_device_guid_peer_info(&their_peer_info)?;

    // Best-effort clean TLS close_notify.
    conn.send_close_notify();
    let _ = sock.set_write_timeout(Some(Duration::from_millis(250)));
    let _ = conn.write_tls(&mut sock);
    let _ = sock.flush();

    Ok(PairingResult {
        device_guid,
        peer_info_type,
        peer_addr: peer_label.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustls::client::danger::HandshakeSignatureValid;
    use rustls::crypto::{verify_tls12_signature, verify_tls13_signature, CryptoProvider};
    use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
    use rustls::{
        DigitallySignedStruct, DistinguishedName, Error as TlsError, ServerConfig,
        ServerConnection, SignatureScheme, Stream as TlsStream,
    };
    use rustls_pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, UnixTime};
    use std::net::TcpListener;
    use std::sync::{mpsc, Arc};

    fn hex_to_bytes(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn spake2_matches_boringssl_exact_deterministic_vector() {
        let mut pw = Vec::from(&b"123456"[..]);
        pw.extend(0u8..64u8);
        let xa = [0x11u8; 64];
        let xb = [0x22u8; 64];

        let mut alice = Spake25519::start_with_ephemeral_wide(
            Spake2Role::Alice,
            ADB_SPAKE2_CLIENT_NAME,
            ADB_SPAKE2_SERVER_NAME,
            &pw,
            &xa,
        );
        let mut bob = Spake25519::start_with_ephemeral_wide(
            Spake2Role::Bob,
            ADB_SPAKE2_SERVER_NAME,
            ADB_SPAKE2_CLIENT_NAME,
            &pw,
            &xb,
        );

        let expected_pa =
            hex_to_bytes("e24a22e895375f3449ee318faf0a57b6cbdc7e2cac90354f2e988316099c6615");
        let expected_pb =
            hex_to_bytes("e972fae2cb51943c37f0f2f1ad744fa092ea8802051e338df70f70a91f1e967b");
        let expected_key = hex_to_bytes(
            "e64b8c8a760d86d048bcf7dfa0c8140eb81948ff49524cc8eba15950cb73ff7d69a068d424db0bfa9487bb887759275f1e1bd496277b00fc204739eb1dedd9e0",
        );

        assert_eq!(alice.my_msg().as_slice(), expected_pa.as_slice());
        assert_eq!(bob.my_msg().as_slice(), expected_pb.as_slice());

        let alice_key = alice.process_msg(bob.my_msg()).unwrap();
        let bob_key = bob.process_msg(alice.my_msg()).unwrap();
        use subtle::ConstantTimeEq;
        assert!(bool::from(alice_key.as_slice().ct_eq(expected_key.as_slice())));
        assert!(bool::from(bob_key.as_slice().ct_eq(expected_key.as_slice())));

        // Verify cofactor clearing compatibility with a legacy peer lacking password_scalar hack
        // (matching BoringSSL's `SPAKE25519Test.OldBob`).
        let mut pw_ctx = DigestContext::new(&SHA512);
        pw_ctx.update(&pw);
        let pw_digest = pw_ctx.finish();
        let mut pw_hash = [0u8; 64];
        pw_hash.copy_from_slice(pw_digest.as_ref());
        let pw_s = Scalar::from_bytes_mod_order_wide(&pw_hash);
        let xb_s = Scalar::from_bytes_mod_order_wide(&xb);
        let raw_n = CompressedEdwardsY(BORINGSSL_SPAKE2_N_BYTES)
            .decompress()
            .unwrap();
        // Legacy Bob multiplies unprojected N (which has 8-torsion!) directly by pw_s
        let pb_old = ((Scalar::from(8u8) * xb_s) * ED25519_BASEPOINT_POINT + pw_s * raw_n)
            .compress()
            .to_bytes();
        // Alice must still unmask and clear cofactor to derive the exact same DH shared point!
        let mut alice2 = Spake25519::start_with_ephemeral_wide(
            Spake2Role::Alice,
            ADB_SPAKE2_CLIENT_NAME,
            ADB_SPAKE2_SERVER_NAME,
            &pw,
            &xa,
        );
        let mut bob_old_dh_check = DigestContext::new(&SHA512);
        update_len_prefixed(&mut bob_old_dh_check, ADB_SPAKE2_CLIENT_NAME);
        update_len_prefixed(&mut bob_old_dh_check, ADB_SPAKE2_SERVER_NAME);
        update_len_prefixed(&mut bob_old_dh_check, alice2.my_msg());
        update_len_prefixed(&mut bob_old_dh_check, &pb_old);
        let expected_dh =
            hex_to_bytes("2918ef5b8c8f989190a7de8e8a328dcbd579e4364e0132a50b5e0f5cbf06b639");
        update_len_prefixed(&mut bob_old_dh_check, &expected_dh);
        update_len_prefixed(&mut bob_old_dh_check, &pw_hash);
        let expected_old_key = bob_old_dh_check.finish();

        let alice2_key = alice2.process_msg(&pb_old).unwrap();
        assert!(bool::from(
            alice2_key.as_slice().ct_eq(expected_old_key.as_ref())
        ));
    }

    #[test]
    fn spake2_alice_bob_roundtrip_wrong_password_and_invalid_points() {
        for _ in 0..16 {
            let mut alice = Spake25519::start(
                Spake2Role::Alice,
                ADB_SPAKE2_CLIENT_NAME,
                ADB_SPAKE2_SERVER_NAME,
                b"482913-shared-secret",
            );
            let mut bob = Spake25519::start(
                Spake2Role::Bob,
                ADB_SPAKE2_SERVER_NAME,
                ADB_SPAKE2_CLIENT_NAME,
                b"482913-shared-secret",
            );
            let ka = alice.process_msg(bob.my_msg()).unwrap();
            let kb = bob.process_msg(alice.my_msg()).unwrap();
            assert_eq!(&*ka, &*kb);
        }

        // Wrong password must derive mismatched keys (and fail AES-128-GCM decryption).
        let mut alice = Spake25519::start(
            Spake2Role::Alice,
            ADB_SPAKE2_CLIENT_NAME,
            ADB_SPAKE2_SERVER_NAME,
            b"123456",
        );
        let mut bob = Spake25519::start(
            Spake2Role::Bob,
            ADB_SPAKE2_SERVER_NAME,
            ADB_SPAKE2_CLIENT_NAME,
            b"654321",
        );
        let ka = alice.process_msg(bob.my_msg()).unwrap();
        let kb = bob.process_msg(alice.my_msg()).unwrap();
        assert_ne!(&*ka, &*kb);

        let mut c_alice = PairingAes128Gcm::new(&*ka).unwrap();
        let mut c_bob = PairingAes128Gcm::new(&*kb).unwrap();
        let ct = c_alice.encrypt(b"hello peer").unwrap();
        assert!(c_bob.decrypt(&ct).is_err());

        // Truncated / oversized SPAKE2 messages must be rejected.
        let mut a2 = Spake25519::start(
            Spake2Role::Alice,
            ADB_SPAKE2_CLIENT_NAME,
            ADB_SPAKE2_SERVER_NAME,
            b"123456",
        );
        assert!(a2.process_msg(&[0u8; 31]).is_err());
        assert!(a2.process_msg(&[0u8; 33]).is_err());
    }

    #[test]
    fn pairing_header_validation_and_dos_guards() {
        // Valid header
        let valid = PairingPacketHeader {
            version: PAIRING_PACKET_VERSION,
            packet_type: PAIRING_PACKET_TYPE_PEER_INFO,
            payload_len: 8208,
        };
        assert_eq!(PairingPacketHeader::decode(&valid.encode()).unwrap(), valid);

        // Zero payload rejected
        let zero = PairingPacketHeader {
            version: 1,
            packet_type: 0,
            payload_len: 0,
        };
        assert!(PairingPacketHeader::decode(&zero.encode()).is_err());

        // Oversized payload (> 16384) rejected
        let oversized = PairingPacketHeader {
            version: 1,
            packet_type: 1,
            payload_len: (MAX_PAIRING_PAYLOAD_SIZE as u32) + 1,
        };
        assert!(PairingPacketHeader::decode(&oversized.encode()).is_err());

        // Bad version rejected
        let bad_ver = PairingPacketHeader {
            version: 2,
            packet_type: 0,
            payload_len: 32,
        };
        assert!(PairingPacketHeader::decode(&bad_ver.encode()).is_err());

        // Unknown type rejected
        let bad_type = PairingPacketHeader {
            version: 1,
            packet_type: 9,
            payload_len: 32,
        };
        assert!(PairingPacketHeader::decode(&bad_type.encode()).is_err());
    }

    #[derive(Debug)]
    struct AcceptAnyClientCertVerifier {
        provider: Arc<CryptoProvider>,
    }

    impl ClientCertVerifier for AcceptAnyClientCertVerifier {
        fn root_hint_subjects(&self) -> &[DistinguishedName] {
            &[]
        }

        fn verify_client_cert(
            &self,
            end_entity: &CertificateDer<'_>,
            _intermediates: &[CertificateDer<'_>],
            _now: UnixTime,
        ) -> Result<ClientCertVerified, TlsError> {
            if end_entity.is_empty() {
                return Err(TlsError::InvalidCertificate(
                    rustls::CertificateError::BadEncoding,
                ));
            }
            Ok(ClientCertVerified::assertion())
        }

        fn verify_tls12_signature(
            &self,
            message: &[u8],
            cert: &CertificateDer<'_>,
            dss: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, TlsError> {
            verify_tls12_signature(
                message,
                cert,
                dss,
                &self.provider.signature_verification_algorithms,
            )
        }

        fn verify_tls13_signature(
            &self,
            message: &[u8],
            cert: &CertificateDer<'_>,
            dss: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, TlsError> {
            verify_tls13_signature(
                message,
                cert,
                dss,
                &self.provider.signature_verification_algorithms,
            )
        }

        fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
            self.provider
                .signature_verification_algorithms
                .supported_schemes()
        }
    }

    fn write_test_pairing_packet(
        stream: &mut dyn Write,
        packet_type: u8,
        payload: &[u8],
    ) -> Result<(), String> {
        let hdr = PairingPacketHeader {
            version: PAIRING_PACKET_VERSION,
            packet_type,
            payload_len: payload.len() as u32,
        };
        stream.write_all(&hdr.encode()).map_err(|e| e.to_string())?;
        stream.write_all(payload).map_err(|e| e.to_string())?;
        stream.flush().map_err(|e| e.to_string())
    }

    fn read_test_pairing_packet(
        stream: &mut dyn Read,
        expected_type: u8,
    ) -> Result<Vec<u8>, String> {
        let mut raw_hdr = [0u8; PAIRING_HEADER_SIZE];
        stream.read_exact(&mut raw_hdr).map_err(|e| e.to_string())?;
        let hdr = PairingPacketHeader::decode(&raw_hdr)?;
        if hdr.packet_type != expected_type {
            return Err(format!("Unexpected type {}", hdr.packet_type));
        }
        let mut payload = vec![0u8; hdr.payload_len as usize];
        stream.read_exact(&mut payload).map_err(|e| e.to_string())?;
        Ok(payload)
    }

    fn spawn_mock_pairing_server(
        server_password: &'static str,
        server_guid: &'static str,
    ) -> (u16, mpsc::Receiver<Result<String, String>>) {
        let server_crypto = AdbCrypto::generate_ephemeral().unwrap();
        let (cert_der, mut pkcs8_der) = server_crypto.generate_self_signed_x509_der().unwrap();
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let verifier = Arc::new(AcceptAnyClientCertVerifier {
            provider: Arc::clone(&provider),
        });
        let srv_cfg = Arc::new(
            ServerConfig::builder_with_provider(provider)
                .with_protocol_versions(&[&rustls::version::TLS13])
                .unwrap()
                .with_client_cert_verifier(verifier)
                .with_single_cert(
                    vec![CertificateDer::from(cert_der)],
                    PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(std::mem::take(&mut *pkcs8_der))),
                )
                .unwrap(),
        );

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, rx) = mpsc::channel();

        std::thread::spawn(move || {
            let res = (|| -> Result<String, String> {
                let (mut sock, _) = listener.accept().map_err(|e| e.to_string())?;
                let _ = sock.set_read_timeout(Some(Duration::from_secs(5)));
                let _ = sock.set_write_timeout(Some(Duration::from_secs(5)));
                let mut conn = ServerConnection::new(srv_cfg).map_err(|e| e.to_string())?;
                while conn.is_handshaking() {
                    conn.complete_io(&mut sock).map_err(|e| e.to_string())?;
                }

                let mut ekm = [0u8; ADB_EXPORTED_KEY_SIZE];
                conn.export_keying_material(&mut ekm, ADB_EXPORTED_KEY_LABEL, None)
                    .map_err(|e| e.to_string())?;
                let mut pw = Vec::with_capacity(server_password.len() + ADB_EXPORTED_KEY_SIZE);
                pw.extend_from_slice(server_password.as_bytes());
                pw.extend_from_slice(&ekm);

                let mut spake = Spake25519::start(
                    Spake2Role::Bob,
                    ADB_SPAKE2_SERVER_NAME,
                    ADB_SPAKE2_CLIENT_NAME,
                    &pw,
                );
                let mut stream = TlsStream::new(&mut conn, &mut sock);

                // Read client SPAKE2_MSG, write server SPAKE2_MSG
                let client_msg =
                    read_test_pairing_packet(&mut stream, PAIRING_PACKET_TYPE_SPAKE2_MSG)?;
                write_test_pairing_packet(
                    &mut stream,
                    PAIRING_PACKET_TYPE_SPAKE2_MSG,
                    spake.my_msg(),
                )?;

                let shared = spake.process_msg(&client_msg)?;
                let mut cipher = PairingAes128Gcm::new(&*shared)?;

                // Read & decrypt client PeerInfo (ADB_RSA_PUB_KEY)
                let enc_client_info =
                    read_test_pairing_packet(&mut stream, PAIRING_PACKET_TYPE_PEER_INFO)?;
                let client_info = cipher.decrypt(&enc_client_info)?;
                if client_info.len() != PEER_INFO_SIZE
                    || client_info[0] != PEER_INFO_TYPE_ADB_RSA_PUB_KEY
                {
                    return Err("Invalid client PeerInfo".to_string());
                }
                let data = &client_info[1..];
                let end = data.iter().position(|&b| b == 0).unwrap_or(data.len());
                let client_pubkey_str = String::from_utf8_lossy(&data[..end]).to_string();

                // Encrypt & send server PeerInfo (ADB_DEVICE_GUID)
                let mut srv_info = [0u8; PEER_INFO_SIZE];
                srv_info[0] = PEER_INFO_TYPE_ADB_DEVICE_GUID;
                srv_info[1..1 + server_guid.len()].copy_from_slice(server_guid.as_bytes());
                let enc_srv_info = cipher.encrypt(&srv_info)?;
                write_test_pairing_packet(
                    &mut stream,
                    PAIRING_PACKET_TYPE_PEER_INFO,
                    &enc_srv_info,
                )?;

                Ok(client_pubkey_str)
            })();
            let _ = tx.send(res);
        });

        (port, rx)
    }

    #[test]
    fn mock_pairing_server_full_tls13_spake2_aes_gcm_roundtrip() {
        let (port, srv_rx) = spawn_mock_pairing_server("492817", "adb-MOCK3XL-9xK2pQ");
        let client_crypto = AdbCrypto::generate_ephemeral().unwrap();

        let result = adb_pair_native(
            &format!("127.0.0.1:{port}"),
            "492817",
            &client_crypto,
            Duration::from_secs(5),
        )
        .expect("Full native pairing round-trip must succeed");

        assert_eq!(result.device_guid, "adb-MOCK3XL-9xK2pQ");
        assert_eq!(result.peer_info_type, PEER_INFO_TYPE_ADB_DEVICE_GUID);

        let received_pubkey = srv_rx
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .expect("Server must decrypt client RSA pubkey");
        let expected_pubkey = String::from_utf8(
            client_crypto
                .encode_adb_public_key_payload("pixel-mirror")
                .unwrap(),
        )
        .unwrap();
        assert_eq!(received_pubkey, expected_pubkey.trim_end_matches('\0'));
    }

    #[test]
    fn mock_pairing_server_wrong_password_fails_cleanly() {
        let (port, srv_rx) = spawn_mock_pairing_server("111222", "adb-MOCK3XL-fail");
        let client_crypto = AdbCrypto::generate_ephemeral().unwrap();

        let err = adb_pair_native(
            &format!("127.0.0.1:{port}"),
            "999888",
            &client_crypto,
            Duration::from_secs(5),
        )
        .err()
        .expect("Wrong password must fail pairing");
        assert!(!err.is_empty());

        let srv_res = srv_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(srv_res.is_err(), "Server must also reject wrong password");
    }

    #[test]
    fn mock_pairing_server_rejects_oversized_and_truncated_packets() {
        let server_crypto = AdbCrypto::generate_ephemeral().unwrap();
        let (cert_der, mut pkcs8_der) = server_crypto.generate_self_signed_x509_der().unwrap();
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let verifier = Arc::new(AcceptAnyClientCertVerifier {
            provider: Arc::clone(&provider),
        });
        let srv_cfg = Arc::new(
            ServerConfig::builder_with_provider(provider)
                .with_protocol_versions(&[&rustls::version::TLS13])
                .unwrap()
                .with_client_cert_verifier(verifier)
                .with_single_cert(
                    vec![CertificateDer::from(cert_der)],
                    PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(std::mem::take(&mut *pkcs8_der))),
                )
                .unwrap(),
        );

        // Case 1: Server sends oversized SPAKE2 payload_len (> 16384)
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let cfg1 = Arc::clone(&srv_cfg);
        std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut conn = ServerConnection::new(cfg1).unwrap();
            while conn.is_handshaking() {
                conn.complete_io(&mut sock).unwrap();
            }
            let mut stream = TlsStream::new(&mut conn, &mut sock);
            let _ = read_test_pairing_packet(&mut stream, PAIRING_PACKET_TYPE_SPAKE2_MSG);
            let bad_hdr = PairingPacketHeader {
                version: PAIRING_PACKET_VERSION,
                packet_type: PAIRING_PACKET_TYPE_SPAKE2_MSG,
                payload_len: (MAX_PAIRING_PAYLOAD_SIZE as u32) + 100,
            };
            let _ = stream.write_all(&bad_hdr.encode());
            let _ = stream.flush();
        });

        let client_crypto = AdbCrypto::generate_ephemeral().unwrap();
        let err = adb_pair_native(
            &format!("127.0.0.1:{port}"),
            "123456",
            &client_crypto,
            Duration::from_secs(5),
        )
        .err()
        .expect("Oversized pairing packet must fail");
        assert!(err.contains("Invalid pairing payload length"), "Got: {err}");

        // Case 2: Server sends truncated SPAKE2 payload and closes socket
        let listener2 = TcpListener::bind("127.0.0.1:0").unwrap();
        let port2 = listener2.local_addr().unwrap().port();
        let cfg2 = Arc::clone(&srv_cfg);
        std::thread::spawn(move || {
            let (mut sock, _) = listener2.accept().unwrap();
            let mut conn = ServerConnection::new(cfg2).unwrap();
            while conn.is_handshaking() {
                conn.complete_io(&mut sock).unwrap();
            }
            let mut stream = TlsStream::new(&mut conn, &mut sock);
            let _ = read_test_pairing_packet(&mut stream, PAIRING_PACKET_TYPE_SPAKE2_MSG);
            let trunc_hdr = PairingPacketHeader {
                version: PAIRING_PACKET_VERSION,
                packet_type: PAIRING_PACKET_TYPE_SPAKE2_MSG,
                payload_len: 32,
            };
            let _ = stream.write_all(&trunc_hdr.encode());
            let _ = stream.write_all(&[0x42u8; 10]); // truncated!
            let _ = stream.flush();
        });

        let err2 = adb_pair_native(
            &format!("127.0.0.1:{port2}"),
            "123456",
            &client_crypto,
            Duration::from_secs(5),
        )
        .err()
        .expect("Truncated pairing packet must fail");
        assert!(
            err2.contains("failed") || err2.contains("closed") || err2.contains("unexpected"),
            "Got: {err2}"
        );

        // Case 3: Slowloris trickle (1 byte every 70ms) must respect total wall-clock deadline!
        let listener3 = TcpListener::bind("127.0.0.1:0").unwrap();
        let port3 = listener3.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (mut sock, _) = listener3.accept().unwrap();
            let mut conn = ServerConnection::new(srv_cfg).unwrap();
            while conn.is_handshaking() {
                if conn.complete_io(&mut sock).is_err() {
                    return;
                }
            }
            let mut stream = TlsStream::new(&mut conn, &mut sock);
            let _ = read_test_pairing_packet(&mut stream, PAIRING_PACKET_TYPE_SPAKE2_MSG);
            let hdr = PairingPacketHeader {
                version: PAIRING_PACKET_VERSION,
                packet_type: PAIRING_PACKET_TYPE_SPAKE2_MSG,
                payload_len: 32,
            };
            let _ = stream.write_all(&hdr.encode());
            let _ = stream.flush();
            for _ in 0..32 {
                std::thread::sleep(Duration::from_millis(70));
                if stream.write_all(&[0x55u8]).is_err() || stream.flush().is_err() {
                    break;
                }
            }
        });

        let t0 = Instant::now();
        let err3 = adb_pair_native(
            &format!("127.0.0.1:{port3}"),
            "123456",
            &client_crypto,
            Duration::from_millis(320),
        )
        .err()
        .expect("Slowloris trickle must time out within deadline");
        let elapsed = t0.elapsed();
        assert!(
            elapsed < Duration::from_millis(900),
            "Slowloris bypassed deadline! elapsed={elapsed:?}, err={err3}"
        );
    }

    #[test]
    fn spake2_rejects_degenerate_identity_shared_point_and_aes_seq_exhaustion() {
        // Construct Q* = password_scalar * N_prime so Q_ext = Q* - password_scalar * N_prime = identity!
        let pw = b"123456";
        let mut alice = Spake25519::start(
            Spake2Role::Alice,
            ADB_SPAKE2_CLIENT_NAME,
            ADB_SPAKE2_SERVER_NAME,
            pw,
        );
        let mut pw_ctx = DigestContext::new(&SHA512);
        pw_ctx.update(pw);
        let pw_digest = pw_ctx.finish();
        let mut pw_hash = [0u8; 64];
        pw_hash.copy_from_slice(pw_digest.as_ref());
        let pw_s = Scalar::from_bytes_mod_order_wide(&pw_hash);
        let degenerate_q_star = (pw_s * boringssl_prime_order_point(&BORINGSSL_SPAKE2_N_BYTES))
            .compress()
            .to_bytes();
        let err = alice
            .process_msg(&degenerate_q_star)
            .err()
            .expect("Degenerate identity DH shared point must be rejected");
        assert!(err.contains("identity"), "Got: {err}");

        // Verify PairingAes128Gcm refuses encryption/decryption at u64::MAX without nonce reuse.
        let mut cipher = PairingAes128Gcm::new(&[0x42u8; 64]).unwrap();
        cipher.enc_seq = u64::MAX;
        assert!(cipher.encrypt(b"test").is_err());
        cipher.dec_seq = u64::MAX;
        assert!(cipher.decrypt(&[0u8; 32]).is_err());
    }

    #[test]
    #[ignore = "Live Pixel 3 XL wireless pairing test (set PIXEL_PAIR_ADDR and PIXEL_PAIR_CODE)"]
    fn live_pixel_3_xl_adb_pair_native() {
        let addr = std::env::var("PIXEL_PAIR_ADDR")
            .expect("Set PIXEL_PAIR_ADDR=ip:port from Pixel Wireless Debugging dialog");
        let code = std::env::var("PIXEL_PAIR_CODE")
            .expect("Set PIXEL_PAIR_CODE=6digit from Pixel Wireless Debugging dialog");
        let (crypto, key_path) = AdbCrypto::load_default_or_create().unwrap();
        println!(
            "Pairing natively in Rust to {addr} using {}",
            key_path.display()
        );
        let result = adb_pair_native(&addr, &code, &crypto, Duration::from_secs(10))
            .expect("Native Rust ADB pairing with Pixel 3 XL failed");
        println!("Paired successfully: {:?}", result);
        assert!(result.device_guid.starts_with("adb-"));
        assert_eq!(result.peer_info_type, PEER_INFO_TYPE_ADB_DEVICE_GUID);
    }
}
