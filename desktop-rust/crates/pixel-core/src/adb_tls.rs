use crate::adb::{AdbStream, AdbTcpClient, RemoteFile, ADB_MAX_PAYLOAD};
use crate::adb_crypto::AdbCrypto;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{verify_tls12_signature, verify_tls13_signature, CryptoProvider};
use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, Error as TlsError, SignatureScheme};
use rustls_pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// ADB `A_STLS` packet command (`"STLS"` little-endian).
pub const A_STLS: u32 = 0x534c_5453;
/// Minimum supported ADB stream TLS version.
pub const STLS_VERSION_MIN: u32 = 0x0100_0000;
/// Current ADB stream TLS version.
pub const STLS_VERSION: u32 = 0x0100_0000;
/// Maximum ADB payload size (1 MiB, matching AOSP `MAX_PAYLOAD`).
pub const ADB_TLS_MAX_PAYLOAD: usize = ADB_MAX_PAYLOAD;
/// Modern ADB host feature banner matching AOSP `adb`.
pub const ADB_MODERN_BANNER: &str = "host::features=shell_v2,cmd,stat_v2,ls_v2,fixed_push_mkdir,apex,abb,fixed_push_symlink_timestamp,abb_exec,remount_shell,track_app,sendrecv_v2,delayed_ack";
/// Initial delayed-ack window (32 MiB, matching AOSP `INITIAL_DELAYED_ACK_BYTES`).
pub const ADB_INITIAL_DELAYED_ACK_BYTES: u32 = 32 * 1024 * 1024;

/// Custom `rustls` server certificate verifier for Android `adbd` over TLS 1.3.
///
/// Android `adbd` generates an ephemeral self-signed X.509 certificate per daemon boot, so
/// WebPKI CA-chain validation does not apply. This verifier accepts non-empty peer certificates
/// while **strictly verifying** all TLS 1.2/1.3 handshake signatures (`CertificateVerify`) using
/// the `ring` crypto provider.
#[derive(Debug)]
pub struct AdbServerCertVerifier {
    provider: Arc<CryptoProvider>,
}

impl AdbServerCertVerifier {
    pub fn new(provider: Arc<CryptoProvider>) -> Self {
        Self { provider }
    }
}

impl ServerCertVerifier for AdbServerCertVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, TlsError> {
        if end_entity.is_empty() {
            return Err(TlsError::InvalidCertificate(
                rustls::CertificateError::BadEncoding,
            ));
        }
        Ok(ServerCertVerified::assertion())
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

/// Builds a TLS 1.3 mutual-authentication `rustls::ClientConfig` using `AdbCrypto`'s
/// self-signed X.509v3 certificate and PKCS#8 private key, backed by `ring`.
pub fn build_adb_tls_client_config(crypto: &AdbCrypto) -> Result<Arc<ClientConfig>, String> {
    let (cert_der, mut pkcs8_raw) = crypto.generate_self_signed_x509_der()?;
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let verifier = Arc::new(AdbServerCertVerifier::new(Arc::clone(&provider)));

    let cert_chain = vec![CertificateDer::from(cert_der)];
    // Move PKCS#8 bytes directly out of Zeroizing into PrivatePkcs8KeyDer (which zeroizes on drop)
    // so no un-zeroized copy of the RSA private key is ever created.
    let priv_key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(std::mem::take(&mut *pkcs8_raw)));

    let config = ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| format!("TLS 1.3 version config failed: {e}"))?
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_client_auth_cert(cert_chain, priv_key)
        .map_err(|e| format!("Configure ADB TLS client cert failed: {e}"))?;

    Ok(Arc::new(config))
}

/// Returns an IP-based `ServerName` so `rustls` omits the SNI extension (matching BoringSSL).
pub(crate) fn tls_server_name_for_socket(sock: &TcpStream) -> ServerName<'static> {
    let ip = sock
        .peer_addr()
        .map(|a| a.ip())
        .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
    ServerName::IpAddress(ip.into())
}

/// Performs a blocking TLS 1.3 client handshake on `sock` with a hard wall-clock `deadline`.
pub(crate) fn complete_tls_client_handshake(
    conn: &mut ClientConnection,
    sock: &mut TcpStream,
    deadline: Instant,
) -> Result<(), String> {
    while conn.is_handshaking() {
        let rem = deadline.saturating_duration_since(Instant::now());
        if rem.is_zero() {
            return Err("ADB TLS 1.3 handshake timed out".to_string());
        }
        let step_timeout = rem.min(Duration::from_secs(5));
        let _ = sock.set_read_timeout(Some(step_timeout));
        let _ = sock.set_write_timeout(Some(step_timeout));

        while conn.wants_write() {
            conn.write_tls(sock)
                .map_err(|e| format!("ADB TLS handshake write failed: {e}"))?;
        }
        sock.flush()
            .map_err(|e| format!("ADB TLS handshake flush failed: {e}"))?;

        if !conn.is_handshaking() {
            break;
        }

        if conn.wants_read() {
            let n = match conn.read_tls(sock) {
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock || e.kind() == io::ErrorKind::TimedOut => {
                    if Instant::now() >= deadline {
                        return Err("ADB TLS 1.3 handshake timed out".to_string());
                    }
                    continue;
                }
                Err(e) => return Err(format!("ADB TLS handshake read failed: {e}")),
            };
            if n == 0 {
                return Err("ADB TLS peer closed socket during handshake".to_string());
            }
            conn.process_new_packets()
                .map_err(|e| format!("ADB TLS handshake protocol error: {e}"))?;
        }
    }
    while conn.wants_write() {
        conn.write_tls(sock)
            .map_err(|e| format!("ADB TLS handshake final write failed: {e}"))?;
    }
    sock.flush()
        .map_err(|e| format!("ADB TLS handshake final flush failed: {e}"))?;
    Ok(())
}

/// Full-duplex, lock-ordered sans-I/O TLS 1.3 transport over a single `TcpStream`.
///
/// Lock hierarchy (strictly acyclic — never deadlocks):
///   Level 1: `tx_sock` (`Mutex<TcpStream>`)
///   Level 2: `conn` (`Mutex<ClientConnection>`)
///
/// - The RX thread calls `rx_sock.read(...)` with **no locks held**, then briefly locks `conn`
///   solely for in-memory decryption (never doing socket I/O while holding `conn`).
/// - TX callers lock `tx_sock` first, then `conn` to encrypt and drain ciphertext in strict TLS
///   record sequence order, release `conn`, and then write ciphertext to `tx_sock`.
pub(crate) struct AdbTlsSession {
    tx_sock: Mutex<TcpStream>,
    conn: Mutex<ClientConnection>,
}

impl AdbTlsSession {
    /// Upgrades an already-connected TCP socket (right after `A_STLS` exchange) to mutual TLS 1.3.
    pub(crate) fn upgrade_tcp(
        mut sock: TcpStream,
        crypto: &AdbCrypto,
        timeout: Duration,
    ) -> Result<(Arc<Self>, TcpStream, VecDeque<u8>), String> {
        let config = build_adb_tls_client_config(crypto)?;
        let server_name = tls_server_name_for_socket(&sock);
        let mut conn = ClientConnection::new(config, server_name)
            .map_err(|e| format!("Create TLS ClientConnection failed: {e}"))?;

        let deadline = Instant::now() + timeout;
        complete_tls_client_handshake(&mut conn, &mut sock, deadline)?;

        // Drain any early application plaintext already decrypted during the final handshake flight.
        let mut leftover = VecDeque::new();
        let mut tmp = [0u8; 4096];
        loop {
            match conn.reader().read(&mut tmp) {
                Ok(0) => break,
                Ok(n) => leftover.extend(&tmp[..n]),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(_) => break,
            }
        }

        let rx_sock = sock
            .try_clone()
            .map_err(|e| format!("Clone TLS socket for RX failed: {e}"))?;
        let _ = sock.set_write_timeout(Some(Duration::from_secs(10)));

        let session = Arc::new(Self {
            tx_sock: Mutex::new(sock),
            conn: Mutex::new(conn),
        });
        Ok((session, rx_sock, leftover))
    }

    /// Reads raw ciphertext from `rx_sock` (without holding any mutex), decrypts via `conn`,
    /// flushes any pending TLS control records (e.g. KeyUpdate/alerts), and appends decrypted
    /// plaintext to `out`. Returns `Ok(0)` on clean EOF.
    pub(crate) fn read_decrypted_into(
        &self,
        rx_sock: &mut TcpStream,
        out: &mut Vec<u8>,
    ) -> io::Result<usize> {
        let mut raw_buf = [0u8; 16384];
        loop {
            let n = match rx_sock.read(&mut raw_buf) {
                Ok(0) => return Ok(0),
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            };

            let before = out.len();
            let mut needs_write = false;
            let mut peer_closed = false;

            {
                let mut conn = self.conn.lock().unwrap();
                let mut pos = 0usize;
                while pos < n {
                    let mut slice = &raw_buf[pos..n];
                    let consumed = conn.read_tls(&mut slice)?;
                    if consumed == 0 {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "TLS deframer stalled before consuming buffered ciphertext",
                        ));
                    }
                    pos += consumed;

                    let io_state = conn.process_new_packets().map_err(|tls_err| {
                        map_tls_error_to_io(tls_err)
                    })?;

                    if conn.wants_write() {
                        needs_write = true;
                    }

                    let mut plain = [0u8; 8192];
                    loop {
                        match conn.reader().read(&mut plain) {
                            Ok(0) => {
                                peer_closed = true;
                                break;
                            }
                            Ok(k) => out.extend_from_slice(&plain[..k]),
                            Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                            Err(e) => return Err(e),
                        }
                    }

                    if io_state.peer_has_closed() {
                        peer_closed = true;
                    }
                }
            }

            if needs_write {
                let _ = self.flush_pending_writes();
            }

            let produced = out.len() - before;
            if produced > 0 {
                return Ok(produced);
            }
            if peer_closed {
                return Ok(0);
            }
            // TLS record was a post-handshake NewSessionTicket / KeyUpdate with 0 app bytes;
            // loop to read the next record.
        }
    }

    /// Reads `dst.len()` decrypted bytes before `deadline` (used during initial post-TLS `A_CNXN`).
    pub(crate) fn read_exact_deadline(
        &self,
        rx_sock: &mut TcpStream,
        leftover: &mut VecDeque<u8>,
        dst: &mut [u8],
        deadline: Instant,
    ) -> io::Result<()> {
        let mut filled = 0usize;
        let mut scratch = Vec::new();
        while filled < dst.len() {
            while filled < dst.len() {
                if let Some(b) = leftover.pop_front() {
                    dst[filled] = b;
                    filled += 1;
                } else {
                    break;
                }
            }
            if filled == dst.len() {
                break;
            }
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "ADB TLS read timeout waiting for device CNXN",
                ));
            }
            let _ = rx_sock.set_read_timeout(Some(rem.min(Duration::from_secs(5))));
            scratch.clear();
            match self.read_decrypted_into(rx_sock, &mut scratch) {
                Ok(0) => {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "ADB TLS connection closed by device (client certificate may not be paired)",
                    ));
                }
                Ok(_) => leftover.extend(scratch.iter().copied()),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock || e.kind() == io::ErrorKind::TimedOut => {
                    if Instant::now() >= deadline {
                        return Err(io::Error::new(
                            io::ErrorKind::TimedOut,
                            "ADB TLS read timeout waiting for device CNXN",
                        ));
                    }
                }
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    /// Encrypts `plaintext` and transmits ciphertext in strict TLS record order.
    pub(crate) fn write_plaintext(&self, plaintext: &[u8]) -> io::Result<()> {
        let mut tx = self.tx_sock.lock().unwrap();
        let mut cipher = Vec::with_capacity(plaintext.len() + 128);
        {
            let mut conn = self.conn.lock().unwrap();
            conn.writer().write_all(plaintext)?;
            conn.writer().flush()?;
            while conn.wants_write() {
                conn.write_tls(&mut cipher)?;
            }
        }
        if !cipher.is_empty() {
            tx.write_all(&cipher)?;
            tx.flush()?;
        }
        Ok(())
    }

    /// Drains any pending TLS handshake/alert/key-update ciphertext to `tx_sock`.
    pub(crate) fn flush_pending_writes(&self) -> io::Result<()> {
        let mut tx = self.tx_sock.lock().unwrap();
        let mut cipher = Vec::new();
        {
            let mut conn = self.conn.lock().unwrap();
            while conn.wants_write() {
                conn.write_tls(&mut cipher)?;
            }
        }
        if !cipher.is_empty() {
            tx.write_all(&cipher)?;
            tx.flush()?;
        }
        Ok(())
    }

    /// Sends TLS `close_notify` (best-effort) and shuts down the underlying TCP socket.
    pub(crate) fn close(&self) {
        if let Ok(mut tx) = self.tx_sock.lock() {
            let mut cipher = Vec::new();
            if let Ok(mut conn) = self.conn.lock() {
                conn.send_close_notify();
                while conn.wants_write() {
                    if conn.write_tls(&mut cipher).is_err() {
                        break;
                    }
                }
            }
            if !cipher.is_empty() {
                let _ = tx.set_write_timeout(Some(Duration::from_millis(250)));
                let _ = tx.write_all(&cipher);
                let _ = tx.flush();
            }
            let _ = tx.shutdown(Shutdown::Both);
        }
    }
}

fn map_tls_error_to_io(err: TlsError) -> io::Error {
    match err {
        TlsError::AlertReceived(alert) => {
            use rustls::AlertDescription;
            match alert {
                AlertDescription::CertificateRequired
                | AlertDescription::BadCertificate
                | AlertDescription::UnknownCA
                | AlertDescription::AccessDenied
                | AlertDescription::CertificateUnknown => io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    format!(
                        "ADB TLS client certificate rejected by device ({alert:?}); pair this host first"
                    ),
                ),
                _ => io::Error::new(
                    io::ErrorKind::ConnectionAborted,
                    format!("ADB TLS alert received: {alert:?}"),
                ),
            }
        }
        other => io::Error::new(io::ErrorKind::InvalidData, format!("ADB TLS error: {other}")),
    }
}

/// Pure-Rust ADB-over-TLS 1.3 client supporting Android 11–16 Wireless Debugging (`A_STLS`)
/// as well as optional fallback to plain TCP (`:5555`).
pub struct AdbTlsClient {
    inner: AdbTcpClient,
}

impl AdbTlsClient {
    /// Connects to an Android Wireless Debugging TLS endpoint (`_adb-tls-connect._tcp`) and
    /// requires `A_STLS` mutual TLS 1.3 upgrade. Fails if the device refuses TLS.
    pub fn connect(
        host: &str,
        port: u16,
        crypto: &AdbCrypto,
        timeout: Duration,
    ) -> Result<Self, String> {
        let addr_str = crate::discovery::format_host_port(host, port);
        let addr = crate::discovery::resolve_socket_addr(host, port)
            .ok_or_else(|| format!("Invalid ADB TLS address {addr_str}"))?;
        let sock = TcpStream::connect_timeout(&addr, timeout.min(Duration::from_secs(5)))
            .map_err(|e| format!("TCP connect {addr_str} failed: {e}"))?;
        Self::connect_stream(sock, crypto, timeout, true, None)
    }

    /// Connects to an ADB TCP endpoint, automatically upgrading to mutual TLS 1.3 if the device
    /// replies `A_STLS`, or completing classic RSA auth if the device speaks plain ADB (`:5555`).
    pub fn connect_tls_or_plain(
        host: &str,
        port: u16,
        crypto: &AdbCrypto,
        timeout: Duration,
        on_waiting_auth: Option<&dyn Fn()>,
    ) -> Result<Self, String> {
        let inner = AdbTcpClient::connect_tls_or_plain(host, port, crypto, timeout, on_waiting_auth)?;
        Ok(Self { inner })
    }

    /// Connects over an already-established `TcpStream`. When `require_tls` is true, rejects
    /// non-`A_STLS` peers so callers cannot silently downgrade to plaintext.
    pub fn connect_stream(
        sock: TcpStream,
        crypto: &AdbCrypto,
        timeout: Duration,
        require_tls: bool,
        on_waiting_auth: Option<&dyn Fn()>,
    ) -> Result<Self, String> {
        let inner = AdbTcpClient::connect_stream_with_options(
            sock,
            crypto,
            timeout,
            require_tls,
            on_waiting_auth,
        )?;
        Ok(Self { inner })
    }

    pub fn is_tls(&self) -> bool {
        self.inner.is_tls()
    }

    pub fn device_banner(&self) -> &str {
        &self.inner.device_banner
    }

    pub fn max_payload(&self) -> usize {
        self.inner.max_payload()
    }

    pub fn supports_delayed_ack(&self) -> bool {
        self.inner.supports_delayed_ack()
    }

    pub fn as_tcp_client(&self) -> &AdbTcpClient {
        &self.inner
    }

    pub fn into_tcp_client(self) -> AdbTcpClient {
        self.inner
    }

    pub fn open_stream(&self, destination: &str, timeout: Duration) -> io::Result<Arc<AdbStream>> {
        self.inner.open_stream(destination, timeout)
    }

    pub fn exec_shell(&self, command: &str, timeout: Duration) -> io::Result<String> {
        self.inner.exec_shell(command, timeout)
    }

    pub fn push_file(&self, data: &[u8], remote_path: &str, unix_mode: u32) -> io::Result<()> {
        self.inner.push_file_sync(data, remote_path, unix_mode)
    }

    pub fn push_file_sync(&self, data: &[u8], remote_path: &str, unix_mode: u32) -> io::Result<()> {
        self.inner.push_file_sync(data, remote_path, unix_mode)
    }

    pub fn pull_file(&self, remote_path: &str) -> io::Result<Vec<u8>> {
        self.inner.pull_file_sync(remote_path)
    }

    pub fn pull_file_sync(&self, remote_path: &str) -> io::Result<Vec<u8>> {
        self.inner.pull_file_sync(remote_path)
    }

    pub fn pull_file_sync_to(&self, remote_path: &str, dst: &mut dyn Write) -> io::Result<()> {
        self.inner.pull_file_sync_to(remote_path, dst)
    }

    pub fn list_dir(&self, remote_dir: &str) -> io::Result<Vec<RemoteFile>> {
        self.inner.list_dir_sync(remote_dir)
    }

    pub fn list_dir_sync(&self, remote_dir: &str) -> io::Result<Vec<RemoteFile>> {
        self.inner.list_dir_sync(remote_dir)
    }

    pub fn enable_tcpip_5555(&self) -> io::Result<String> {
        self.inner.enable_tcpip_5555()
    }

    pub fn open_localabstract_with_retry(
        &self,
        socket_name: &str,
        timeout: Duration,
    ) -> io::Result<Arc<AdbStream>> {
        self.inner
            .open_localabstract_with_retry(socket_name, timeout)
    }

    pub fn open_localabstract_raw_with_retry(
        &self,
        socket_name: &str,
        timeout: Duration,
    ) -> io::Result<Arc<AdbStream>> {
        self.inner
            .open_localabstract_raw_with_retry(socket_name, timeout)
    }

    pub fn install_apk(&self, apk_bytes: &[u8]) -> io::Result<String> {
        self.inner.install_apk(apk_bytes)
    }

    pub fn close(&self) {
        self.inner.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adb::{
        A_CLSE, A_CNXN, A_OKAY, A_OPEN, A_WRTE, CONNECT_VERSION_SKIP_CHECKSUM,
    };
    use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
    use rustls::{DistinguishedName, ServerConfig, ServerConnection, StreamOwned};
    use std::net::TcpListener;
    use std::sync::mpsc;

    /// Mock Android `adbd` client cert verifier that checks exact DER equality (or accepts any).
    #[derive(Debug)]
    struct MockAdbdClientVerifier {
        provider: Arc<CryptoProvider>,
        expected_client_pubkey_der: Option<Vec<u8>>,
    }

    impl ClientCertVerifier for MockAdbdClientVerifier {
        fn root_hint_subjects(&self) -> &[DistinguishedName] {
            &[]
        }

        fn verify_client_cert(
            &self,
            end_entity: &CertificateDer<'_>,
            _intermediates: &[CertificateDer<'_>],
            _now: UnixTime,
        ) -> Result<ClientCertVerified, TlsError> {
            if let Some(expected) = &self.expected_client_pubkey_der {
                let (_, parsed) = x509_parser::parse_x509_certificate(end_entity.as_ref())
                    .map_err(|_| TlsError::InvalidCertificate(rustls::CertificateError::BadEncoding))?;
                if parsed.public_key().subject_public_key.data.as_ref() != expected.as_slice() {
                    return Err(TlsError::InvalidCertificate(
                        rustls::CertificateError::UnknownIssuer,
                    ));
                }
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

    fn build_mock_adbd_server_config(
        server_crypto: &AdbCrypto,
        expected_client_pubkey_der: Option<Vec<u8>>,
    ) -> Arc<ServerConfig> {
        let (cert_der, mut pkcs8_der) = server_crypto.generate_self_signed_x509_der().unwrap();
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let verifier = Arc::new(MockAdbdClientVerifier {
            provider: Arc::clone(&provider),
            expected_client_pubkey_der,
        });
        let cfg = ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .with_client_cert_verifier(verifier)
            .with_single_cert(
                vec![CertificateDer::from(cert_der)],
                PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(std::mem::take(&mut *pkcs8_der))),
            )
            .unwrap();
        Arc::new(cfg)
    }

    fn write_adb_pkt(w: &mut dyn Write, cmd: u32, arg0: u32, arg1: u32, data: &[u8]) -> io::Result<()> {
        let mut hdr = [0u8; 24];
        hdr[0..4].copy_from_slice(&cmd.to_le_bytes());
        hdr[4..8].copy_from_slice(&arg0.to_le_bytes());
        hdr[8..12].copy_from_slice(&arg1.to_le_bytes());
        hdr[12..16].copy_from_slice(&(data.len() as u32).to_le_bytes());
        hdr[16..20].copy_from_slice(&0u32.to_le_bytes());
        hdr[20..24].copy_from_slice(&(!cmd).to_le_bytes());
        w.write_all(&hdr)?;
        if !data.is_empty() {
            w.write_all(data)?;
        }
        w.flush()
    }

    fn read_adb_pkt(r: &mut dyn Read) -> io::Result<(u32, u32, u32, Vec<u8>)> {
        let mut hdr = [0u8; 24];
        r.read_exact(&mut hdr)?;
        let cmd = u32::from_le_bytes(hdr[0..4].try_into().unwrap());
        let arg0 = u32::from_le_bytes(hdr[4..8].try_into().unwrap());
        let arg1 = u32::from_le_bytes(hdr[8..12].try_into().unwrap());
        let len = u32::from_le_bytes(hdr[12..16].try_into().unwrap()) as usize;
        let magic = u32::from_le_bytes(hdr[20..24].try_into().unwrap());
        assert_eq!(magic, !cmd);
        let mut data = vec![0u8; len];
        if len > 0 {
            r.read_exact(&mut data)?;
        }
        Ok((cmd, arg0, arg1, data))
    }

    #[test]
    fn mock_stls_cnxn_tls13_shell_sync_tcpip_and_delayed_ack_roundtrip() {
        let client_crypto = AdbCrypto::generate_ephemeral().unwrap();
        let server_crypto = AdbCrypto::generate_ephemeral().unwrap();
        let (client_cert_der, _) = client_crypto.generate_self_signed_x509_der().unwrap();
        let (_, parsed_client) = x509_parser::parse_x509_certificate(&client_cert_der).unwrap();
        let expected_pub = parsed_client.public_key().subject_public_key.data.to_vec();
        let srv_cfg = build_mock_adbd_server_config(&server_crypto, Some(expected_pub));

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (done_tx, done_rx) = mpsc::channel();
        let payload_to_push: Vec<u8> = (0..24_576).map(|i| ((i * 31 + 7) & 0xff) as u8).collect();
        let expected_push = payload_to_push.clone();

        std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            // 1. Plaintext CNXN -> STLS -> client STLS
            let (cmd, ver, maxdata, banner) = read_adb_pkt(&mut sock).unwrap();
            assert_eq!(cmd, A_CNXN);
            assert_eq!(ver, CONNECT_VERSION_SKIP_CHECKSUM);
            assert_eq!(maxdata as usize, ADB_TLS_MAX_PAYLOAD);
            assert!(String::from_utf8_lossy(&banner).contains("delayed_ack"));

            write_adb_pkt(&mut sock, A_STLS, STLS_VERSION, 0, &[]).unwrap();
            let (cmd2, stls_ver, arg1, data2) = read_adb_pkt(&mut sock).unwrap();
            assert_eq!(cmd2, A_STLS);
            assert_eq!(stls_ver, STLS_VERSION);
            assert_eq!(arg1, 0);
            assert!(data2.is_empty());

            // 2. Upgrade SAME TCP socket to mutual TLS 1.3
            let conn = ServerConnection::new(srv_cfg).unwrap();
            let mut tls = StreamOwned::new(conn, sock);
            // Send encrypted CNXN with delayed_ack feature
            write_adb_pkt(
                &mut tls,
                A_CNXN,
                CONNECT_VERSION_SKIP_CHECKSUM,
                ADB_TLS_MAX_PAYLOAD as u32,
                b"device::ro.product.model=Pixel_3_XL;features=shell_v2,cmd,stat_v2,delayed_ack",
            )
            .unwrap();

            let mut pushed = Vec::new();
            let mut sync_buf = Vec::new();
            let mut sync_lid = 0u32;
            let mut saw_tcpip = false;

            while let Ok((c, a0, a1, data)) = read_adb_pkt(&mut tls) {
                match c {
                    A_OPEN => {
                        // delayed_ack negotiated => client MUST send non-zero initial ack window
                        assert_eq!(a1, ADB_INITIAL_DELAYED_ACK_BYTES);
                        let dest = String::from_utf8_lossy(&data)
                            .trim_end_matches('\0')
                            .to_string();
                        if dest == "shell:getprop ro.product.model" {
                            let ack = ADB_INITIAL_DELAYED_ACK_BYTES.to_le_bytes();
                            write_adb_pkt(&mut tls, A_OKAY, 10, a0, &ack).unwrap();
                            write_adb_pkt(&mut tls, A_WRTE, 10, a0, b"Pixel 3 XL\n").unwrap();
                            write_adb_pkt(&mut tls, A_CLSE, 10, a0, &[]).unwrap();
                        } else if dest == "tcpip:5555" {
                            saw_tcpip = true;
                            let ack = ADB_INITIAL_DELAYED_ACK_BYTES.to_le_bytes();
                            write_adb_pkt(&mut tls, A_OKAY, 11, a0, &ack).unwrap();
                            write_adb_pkt(
                                &mut tls,
                                A_WRTE,
                                11,
                                a0,
                                b"restarting in TCP mode port: 5555\n",
                            )
                            .unwrap();
                            write_adb_pkt(&mut tls, A_CLSE, 11, a0, &[]).unwrap();
                        } else if dest == "sync:" {
                            sync_lid = a0;
                            sync_buf.clear();
                            let ack = ADB_INITIAL_DELAYED_ACK_BYTES.to_le_bytes();
                            write_adb_pkt(&mut tls, A_OKAY, 12, a0, &ack).unwrap();
                        } else if dest == "localabstract:test_sock" {
                            let ack = ADB_INITIAL_DELAYED_ACK_BYTES.to_le_bytes();
                            write_adb_pkt(&mut tls, A_OKAY, 13, a0, &ack).unwrap();
                            write_adb_pkt(&mut tls, A_WRTE, 13, a0, b"UDPA").unwrap();
                        }
                    }
                    A_WRTE if a1 == 12 => {
                        let ack = (data.len() as u32).to_le_bytes();
                        write_adb_pkt(&mut tls, A_OKAY, 12, sync_lid, &ack).unwrap();
                        sync_buf.extend_from_slice(&data);
                        let mut pos = 0usize;
                        let mut tmp = Vec::new();
                        let mut got_done = false;
                        let mut got_recv = false;
                        let mut got_list = false;
                        let mut got_quit = false;
                        while pos + 8 <= sync_buf.len() {
                            let tag = &sync_buf[pos..pos + 4];
                            let val = u32::from_le_bytes(
                                sync_buf[pos + 4..pos + 8].try_into().unwrap(),
                            ) as usize;
                            pos += 8;
                            if tag == b"SEND" || tag == b"DATA" {
                                if pos + val > sync_buf.len() {
                                    break;
                                }
                                if tag == b"DATA" {
                                    tmp.extend_from_slice(&sync_buf[pos..pos + val]);
                                }
                                pos += val;
                            } else if tag == b"RECV" {
                                if pos + val > sync_buf.len() {
                                    break;
                                }
                                pos += val;
                                got_recv = true;
                            } else if tag == b"LIST" {
                                if pos + val > sync_buf.len() {
                                    break;
                                }
                                pos += val;
                                got_list = true;
                            } else if tag == b"DONE" {
                                got_done = true;
                            } else if tag == b"QUIT" {
                                got_quit = true;
                            }
                        }
                        if got_done && !tmp.is_empty() && pushed.is_empty() {
                            pushed = tmp;
                            write_adb_pkt(&mut tls, A_WRTE, 12, sync_lid, b"OKAY\0\0\0\0").unwrap();
                        }
                        if got_recv {
                            let mut rep = Vec::new();
                            let body = b"tls_pull_verified";
                            rep.extend_from_slice(b"DATA");
                            rep.extend_from_slice(&(body.len() as u32).to_le_bytes());
                            rep.extend_from_slice(body);
                            rep.extend_from_slice(b"DONE\0\0\0\0");
                            write_adb_pkt(&mut tls, A_WRTE, 12, sync_lid, &rep).unwrap();
                            sync_buf.clear();
                        }
                        if got_list {
                            let mut rep = Vec::new();
                            let name = b"tls_entry.bin";
                            rep.extend_from_slice(b"DENT");
                            rep.extend_from_slice(&0x81A4u32.to_le_bytes());
                            rep.extend_from_slice(&123u32.to_le_bytes());
                            rep.extend_from_slice(&1_700_000_000u32.to_le_bytes());
                            rep.extend_from_slice(&(name.len() as u32).to_le_bytes());
                            rep.extend_from_slice(name);
                            rep.extend_from_slice(b"DONE\0\0\0\0");
                            write_adb_pkt(&mut tls, A_WRTE, 12, sync_lid, &rep).unwrap();
                            sync_buf.clear();
                        }
                        if got_quit {
                            sync_buf.clear();
                            write_adb_pkt(&mut tls, A_CLSE, 12, sync_lid, &[]).unwrap();
                        }
                    }
                    _ => {}
                }
            }
            let _ = done_tx.send((pushed, saw_tcpip));
        });

        let client =
            AdbTlsClient::connect("127.0.0.1", port, &client_crypto, Duration::from_secs(5))
                .expect("TLS STLS connect must succeed");
        assert!(client.is_tls());
        assert!(client.supports_delayed_ack());
        assert!(client.device_banner().contains("Pixel_3_XL"));

        let model = client
            .exec_shell("getprop ro.product.model", Duration::from_secs(3))
            .unwrap();
        assert_eq!(model.trim(), "Pixel 3 XL");

        client
            .push_file(&payload_to_push, "/data/local/tmp/test.bin", 0o644)
            .unwrap();
        let pulled = client.pull_file("/data/local/tmp/test.bin").unwrap();
        assert_eq!(pulled, b"tls_pull_verified");

        let entries = client.list_dir("/data/local/tmp").unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "tls_entry.bin");

        let tcpip = client.enable_tcpip_5555().unwrap();
        assert!(tcpip.contains("5555"));

        let la = client
            .open_localabstract_with_retry("test_sock", Duration::from_secs(3))
            .unwrap();
        la.close();

        client.close();
        let (got_pushed, saw_tcpip) = done_rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(got_pushed, expected_push);
        assert!(saw_tcpip);
    }

    #[test]
    fn mock_stls_rejects_unpaired_client_certificate() {
        let client_crypto = AdbCrypto::generate_ephemeral().unwrap();
        let other_crypto = AdbCrypto::generate_ephemeral().unwrap();
        let server_crypto = AdbCrypto::generate_ephemeral().unwrap();

        let (other_cert_der, _) = other_crypto.generate_self_signed_x509_der().unwrap();
        let (_, parsed_other) = x509_parser::parse_x509_certificate(&other_cert_der).unwrap();
        let expected_pub = parsed_other.public_key().subject_public_key.data.to_vec();
        let srv_cfg = build_mock_adbd_server_config(&server_crypto, Some(expected_pub));

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let _ = read_adb_pkt(&mut sock);
            let _ = write_adb_pkt(&mut sock, A_STLS, STLS_VERSION, 0, &[]);
            let _ = read_adb_pkt(&mut sock);
            let conn = ServerConnection::new(srv_cfg).unwrap();
            let mut tls = StreamOwned::new(conn, sock);
            let mut buf = [0u8; 16];
            let _ = tls.read(&mut buf);
        });

        let err = AdbTlsClient::connect("127.0.0.1", port, &client_crypto, Duration::from_secs(5))
            .err()
            .expect("Unpaired client certificate must be rejected");
        assert!(
            err.contains("rejected")
                || err.contains("closed")
                || err.contains("alert")
                || err.contains("TLS"),
            "Unexpected error message: {err}"
        );
    }

    #[test]
    fn mock_stls_rejects_oversized_payload_packet() {
        let client_crypto = AdbCrypto::generate_ephemeral().unwrap();
        let server_crypto = AdbCrypto::generate_ephemeral().unwrap();
        let srv_cfg = build_mock_adbd_server_config(&server_crypto, None);

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let _ = read_adb_pkt(&mut sock);
            let _ = write_adb_pkt(&mut sock, A_STLS, STLS_VERSION, 0, &[]);
            let _ = read_adb_pkt(&mut sock);
            let conn = ServerConnection::new(srv_cfg).unwrap();
            let mut tls = StreamOwned::new(conn, sock);
            // Send header claiming payload size > ADB_TLS_MAX_PAYLOAD (1_048_576 + 1)
            let mut hdr = [0u8; 24];
            hdr[0..4].copy_from_slice(&A_CNXN.to_le_bytes());
            hdr[4..8].copy_from_slice(&CONNECT_VERSION_SKIP_CHECKSUM.to_le_bytes());
            hdr[8..12].copy_from_slice(&(ADB_TLS_MAX_PAYLOAD as u32).to_le_bytes());
            hdr[12..16].copy_from_slice(&((ADB_TLS_MAX_PAYLOAD as u32) + 1).to_le_bytes());
            hdr[16..20].copy_from_slice(&0u32.to_le_bytes());
            hdr[20..24].copy_from_slice(&(!A_CNXN).to_le_bytes());
            let _ = tls.write_all(&hdr);
            let _ = tls.flush();
        });

        let err = AdbTlsClient::connect("127.0.0.1", port, &client_crypto, Duration::from_secs(5))
            .err()
            .expect("Oversized ADB payload must be rejected");
        assert!(
            err.contains("too big") || err.contains("Payload"),
            "Unexpected error: {err}"
        );
    }

    #[test]
    fn mock_stls_rejects_tls12_downgrade() {
        let client_crypto = AdbCrypto::generate_ephemeral().unwrap();
        let server_crypto = AdbCrypto::generate_ephemeral().unwrap();
        let (cert_der, mut pkcs8_der) = server_crypto.generate_self_signed_x509_der().unwrap();
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let verifier = Arc::new(MockAdbdClientVerifier {
            provider: Arc::clone(&provider),
            expected_client_pubkey_der: None,
        });
        // Server pinned strictly to TLS 1.2 must be rejected by TLS 1.3-only AdbTlsClient.
        let srv_cfg = Arc::new(
            ServerConfig::builder_with_provider(provider)
                .with_protocol_versions(&[&rustls::version::TLS12])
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

        std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let _ = read_adb_pkt(&mut sock);
            let _ = write_adb_pkt(&mut sock, A_STLS, STLS_VERSION, 0, &[]);
            let _ = read_adb_pkt(&mut sock);
            let conn = ServerConnection::new(srv_cfg).unwrap();
            let mut tls = StreamOwned::new(conn, sock);
            let mut buf = [0u8; 8];
            let _ = tls.read(&mut buf);
        });

        let err = AdbTlsClient::connect("127.0.0.1", port, &client_crypto, Duration::from_secs(5))
            .err()
            .expect("TLS 1.2-only server must be rejected by TLS 1.3-only AdbTlsClient");
        assert!(
            err.contains("TLS") || err.contains("handshake") || err.contains("ProtocolVersion"),
            "Unexpected error: {err}"
        );
    }

    #[test]
    fn mock_stls_rejects_malformed_delayed_ack_okay() {
        let client_crypto = AdbCrypto::generate_ephemeral().unwrap();
        let server_crypto = AdbCrypto::generate_ephemeral().unwrap();
        let srv_cfg_base = build_mock_adbd_server_config(&server_crypto, None);

        for bad_payload in [
            Vec::<u8>::new(),
            0i32.to_le_bytes().to_vec(),
            (-1i32).to_le_bytes().to_vec(),
        ] {
            let srv_cfg = Arc::clone(&srv_cfg_base);

            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let bad = bad_payload.clone();

            std::thread::spawn(move || {
                let (mut sock, _) = listener.accept().unwrap();
                let _ = read_adb_pkt(&mut sock);
                let _ = write_adb_pkt(&mut sock, A_STLS, STLS_VERSION, 0, &[]);
                let _ = read_adb_pkt(&mut sock);
                let conn = ServerConnection::new(srv_cfg).unwrap();
                let mut tls = StreamOwned::new(conn, sock);
                let _ = write_adb_pkt(
                    &mut tls,
                    A_CNXN,
                    CONNECT_VERSION_SKIP_CHECKSUM,
                    ADB_TLS_MAX_PAYLOAD as u32,
                    b"device::ro.product.model=Mock;features=delayed_ack",
                );
                if let Ok((A_OPEN, lid, _, _)) = read_adb_pkt(&mut tls) {
                    let _ = write_adb_pkt(&mut tls, A_OKAY, 55, lid, &bad);
                    // Wait for client's A_CLSE
                    let _ = read_adb_pkt(&mut tls);
                }
            });

            let client =
                AdbTlsClient::connect("127.0.0.1", port, &client_crypto, Duration::from_secs(5))
                    .unwrap();
            assert!(client.supports_delayed_ack());
            let err = client
                .open_stream("shell:echo hi", Duration::from_secs(2))
                .err()
                .expect("Malformed delayed_ack A_OKAY must fail open_stream cleanly");
            assert_eq!(err.kind(), io::ErrorKind::ConnectionRefused);
            client.close();
        }
    }

    #[test]
    fn mock_stls_closes_stream_on_rx_window_overflow() {
        let client_crypto = AdbCrypto::generate_ephemeral().unwrap();
        let server_crypto = AdbCrypto::generate_ephemeral().unwrap();
        let srv_cfg = build_mock_adbd_server_config(&server_crypto, None);

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (closed_tx, closed_rx) = mpsc::channel();

        std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let _ = read_adb_pkt(&mut sock);
            let _ = write_adb_pkt(&mut sock, A_STLS, STLS_VERSION, 0, &[]);
            let _ = read_adb_pkt(&mut sock);
            let conn = ServerConnection::new(srv_cfg).unwrap();
            let mut tls = StreamOwned::new(conn, sock);
            let _ = write_adb_pkt(
                &mut tls,
                A_CNXN,
                CONNECT_VERSION_SKIP_CHECKSUM,
                ADB_TLS_MAX_PAYLOAD as u32,
                b"device::ro.product.model=Mock;features=delayed_ack",
            );
            if let Ok((A_OPEN, lid, _, _)) = read_adb_pkt(&mut tls) {
                let ack = ADB_INITIAL_DELAYED_ACK_BYTES.to_le_bytes();
                let _ = write_adb_pkt(&mut tls, A_OKAY, 77, lid, &ack);
                // Rogue peer ignores flow control and blasts 33 x 1 MiB > 32 MiB cap without waiting
                let chunk = vec![0xAAu8; ADB_TLS_MAX_PAYLOAD];
                for _ in 0..33 {
                    if write_adb_pkt(&mut tls, A_WRTE, 77, lid, &chunk).is_err() {
                        break;
                    }
                }
                // Client must send A_CLSE when RX window is exceeded
                let mut saw_clse = false;
                while let Ok((cmd, _, _, _)) = read_adb_pkt(&mut tls) {
                    if cmd == A_CLSE {
                        saw_clse = true;
                        break;
                    }
                }
                let _ = closed_tx.send(saw_clse);
            }
        });

        let client =
            AdbTlsClient::connect("127.0.0.1", port, &client_crypto, Duration::from_secs(5))
                .unwrap();
        let stream = client
            .open_stream("shell:flood", Duration::from_secs(3))
            .unwrap();
        // Do NOT read from stream so buffer fills and overflows window!
        let saw_clse = closed_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("Client must send A_CLSE when rogue peer overflows RX window");
        assert!(saw_clse);
        // Subsequent write/read sees closed stream cleanly (no OOM).
        assert!(stream.write_all(b"ping").is_err());
        client.close();
    }

    #[test]
    #[ignore = "Live Pixel 3 XL wireless TLS test (requires LAN device on 192.168.1.196)"]
    fn live_pixel_3_xl_adb_tls_connect_getprop() {
        let hint = std::env::var("PIXEL_TLS_HINT_IP").unwrap_or_else(|_| "192.168.1.196".into());
        let endpoints = crate::discovery::discover_adb_tls_mdns(&[hint.clone()]);
        assert!(
            !endpoints.is_empty(),
            "No _adb-tls-connect._tcp endpoint discovered for hint {hint}"
        );
        let (name, ip, port) = endpoints
            .iter()
            .find(|(_, ip, _)| ip == &hint)
            .cloned()
            .unwrap_or_else(|| endpoints[0].clone());
        let (crypto, key_path) = AdbCrypto::load_default_or_create().unwrap();
        println!("Connecting natively via ADB TLS 1.3 to {name} at {ip}:{port} using {}", key_path.display());
        let client = AdbTlsClient::connect(&ip, port, &crypto, Duration::from_secs(8))
            .expect("Native Rust ADB TLS 1.3 connection to Pixel 3 XL failed");
        assert!(client.is_tls());
        println!("Device banner: {}", client.device_banner());
        let model = client
            .exec_shell("getprop ro.product.model", Duration::from_secs(5))
            .expect("exec_shell over native ADB TLS 1.3 failed");
        println!("ro.product.model = {}", model.trim());
        assert_eq!(model.trim(), "Pixel 3 XL");
        client.close();
    }
}
