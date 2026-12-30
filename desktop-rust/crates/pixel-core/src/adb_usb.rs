use crate::adb::{
    stream_exec_shell, stream_sync_list_dir, stream_sync_pull_to, stream_sync_push, AdbStream,
    AdbTcpClient, RemoteFile,
};
use crate::adb_filter::{
    default_uds_socket_path, AdbSessionAuth,
};
#[cfg(unix)]
use crate::adb_filter::validate_secure_uds_socket;
use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpStream};
#[cfg(unix)]
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

pub const ADB_HOST_DEFAULT_PORT: u16 = 5037;
pub const ADB_TCP_BUF_SIZE: usize = 2 * 1024 * 1024;
const DEFAULT_OMNI_APP_ID: &str = "omni-cute-core";

/// Detected owner of an ADB host control endpoint (`127.0.0.1:5037` or `~/.omni-cute/adb.sock`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AdbServerOwner {
    NotRunning,
    OmniRustDaemon,
    ExternalGoogleAdb,
}

impl AdbServerOwner {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotRunning => "not_running",
            Self::OmniRustDaemon => "omni_rust_daemon",
            Self::ExternalGoogleAdb => "external_google_adb",
        }
    }
}

/// Internal transport backing [`HostAdbStream`] (private UDS `adb.sock` or TCP `:5037`).
pub(crate) enum HostSocket {
    Tcp(TcpStream),
    #[cfg(unix)]
    Unix(UnixStream),
}

impl HostSocket {
    fn try_clone(&self) -> io::Result<Self> {
        match self {
            Self::Tcp(s) => Ok(Self::Tcp(s.try_clone()?)),
            #[cfg(unix)]
            Self::Unix(s) => Ok(Self::Unix(s.try_clone()?)),
        }
    }

    pub(crate) fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        match self {
            Self::Tcp(s) => s.set_read_timeout(timeout),
            #[cfg(unix)]
            Self::Unix(s) => s.set_read_timeout(timeout),
        }
    }

    pub(crate) fn set_write_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        match self {
            Self::Tcp(s) => s.set_write_timeout(timeout),
            #[cfg(unix)]
            Self::Unix(s) => s.set_write_timeout(timeout),
        }
    }

    fn shutdown(&self, how: Shutdown) -> io::Result<()> {
        match self {
            Self::Tcp(s) => s.shutdown(how),
            #[cfg(unix)]
            Self::Unix(s) => s.shutdown(how),
        }
    }

    fn tune(&self) {
        if let Self::Tcp(s) = self {
            tune_adb_tcp_socket(s);
        }
    }
}

impl Read for HostSocket {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Tcp(s) => s.read(buf),
            #[cfg(unix)]
            Self::Unix(s) => s.read(buf),
        }
    }
}

impl Write for HostSocket {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Self::Tcp(s) => s.write(buf),
            #[cfg(unix)]
            Self::Unix(s) => s.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Tcp(s) => s.flush(),
            #[cfg(unix)]
            Self::Unix(s) => s.flush(),
        }
    }
}

pub(crate) fn tune_adb_tcp_socket(sock: &TcpStream) {
    let _ = sock.set_nodelay(true);
    let sock_ref = socket2::SockRef::from(sock);
    for sz in [ADB_TCP_BUF_SIZE, 1024 * 1024, 512 * 1024] {
        if sock_ref.set_recv_buffer_size(sz).is_ok() {
            break;
        }
    }
    for sz in [ADB_TCP_BUF_SIZE, 1024 * 1024, 512 * 1024] {
        if sock_ref.set_send_buffer_size(sz).is_ok() {
            break;
        }
    }
}

/// Filters `(iface_name, ipv4)` candidates for USB RNDIS/NCM/Apple USB Ethernet peers
/// (`usb0`, `rndis0`, `ncm0`, `enx*`, or `en*` on `172.20.x`, `192.168.42.x`, or USB link-local).
pub fn select_usb_direct_iface_ips_from(candidates: &[(&str, Ipv4Addr)]) -> Vec<String> {
    let mut ips = Vec::new();
    for &(name, ip) in candidates {
        if ip.is_loopback() || ip.is_unspecified() {
            continue;
        }
        let lower = name.trim().to_ascii_lowercase();
        if lower.starts_with("tun")
            || lower.starts_with("utun")
            || lower.starts_with("ppp")
            || lower.starts_with("wg")
            || lower.starts_with("awdl")
            || lower.starts_with("llw")
            || lower.starts_with("bridge")
            || lower.starts_with("docker")
            || lower.starts_with("veth")
            || lower == "lo"
            || lower.starts_with("lo0")
        {
            continue;
        }

        let octets = ip.octets();
        let is_usb_named = lower.starts_with("usb")
            || lower.starts_with("rndis")
            || lower.starts_with("ncm")
            || lower.starts_with("enx")
            || lower.contains("rndis")
            || lower.contains("ncm")
            || lower.contains("usb");
        let is_en_usb_subnet = lower.starts_with("en")
            && ((octets[0] == 172 && octets[1] == 20)
                || (octets[0] == 192 && octets[1] == 168 && octets[2] == 42)
                || (lower != "en0" && octets[0] == 169 && octets[1] == 254));

        if is_usb_named || is_en_usb_subnet {
            let ip_str = ip.to_string();
            if !ips.contains(&ip_str) {
                ips.push(ip_str);
            }
        }
    }
    ips
}

/// Scans local network interfaces (`if-addrs`) for active USB RNDIS/NCM/Apple USB Ethernet IPs
/// so callers can optionally bypass `adbd` framing over direct USB Ethernet links.
pub fn detect_usb_direct_iface_ips() -> Vec<String> {
    let Ok(ifaces) = if_addrs::get_if_addrs() else {
        return Vec::new();
    };
    let mut owned: Vec<(String, Ipv4Addr)> = Vec::new();
    for iface in ifaces {
        if iface.is_loopback() {
            continue;
        }
        if let IpAddr::V4(v4) = iface.ip() {
            owned.push((iface.name, v4));
        }
    }
    let refs: Vec<(&str, Ipv4Addr)> = owned.iter().map(|(n, ip)| (n.as_str(), *ip)).collect();
    select_usb_direct_iface_ips_from(&refs)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsbAdbDevice {
    pub serial: String,
    pub state: String,
    pub model: String,
    pub product: String,
    pub device: String,
    pub transport_id: String,
    pub usb_path: String,
}

impl UsbAdbDevice {
    pub fn is_ready(&self) -> bool {
        self.state == "device"
    }

    pub fn display_name(&self) -> String {
        if !self.model.is_empty() {
            self.model.clone()
        } else if !self.product.is_empty() {
            self.product.clone()
        } else {
            self.serial.clone()
        }
    }
}

pub struct HostAdbStream {
    rx_sock: Mutex<HostSocket>,
    tx_sock: Mutex<HostSocket>,
    shutdown_sock: HostSocket,
    closed: AtomicBool,
}

impl HostAdbStream {
    pub fn from_tcp(sock: TcpStream) -> io::Result<Arc<Self>> {
        Self::from_host_socket(HostSocket::Tcp(sock))
    }

    pub(crate) fn from_host_socket(sock: HostSocket) -> io::Result<Arc<Self>> {
        sock.tune();
        let _ = sock.set_read_timeout(None);
        let _ = sock.set_write_timeout(Some(Duration::from_secs(10)));
        let rx_sock = sock.try_clone()?;
        let shutdown_sock = sock.try_clone()?;
        Ok(Arc::new(Self {
            rx_sock: Mutex::new(rx_sock),
            tx_sock: Mutex::new(sock),
            shutdown_sock,
            closed: AtomicBool::new(false),
        }))
    }

    pub fn read_bytes(&self, dst: &mut [u8]) -> io::Result<usize> {
        if dst.is_empty() || self.closed.load(Ordering::SeqCst) {
            return Ok(0);
        }
        let mut guard = self.rx_sock.lock().unwrap();
        guard.read(dst)
    }

    pub fn read_exact(&self, mut dst: &mut [u8]) -> io::Result<()> {
        while !dst.is_empty() {
            let n = self.read_bytes(dst)?;
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "ADB host stream EOF",
                ));
            }
            dst = &mut dst[n..];
        }
        Ok(())
    }

    pub fn read_be_u32(&self) -> io::Result<u32> {
        let mut b = [0u8; 4];
        self.read_exact(&mut b)?;
        Ok(u32::from_be_bytes(b))
    }

    pub fn write_all(&self, buf: &[u8]) -> io::Result<()> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "ADB host stream closed",
            ));
        }
        let mut guard = self.tx_sock.lock().unwrap();
        guard.write_all(buf)?;
        guard.flush()
    }

    pub fn set_read_timeout(&self, timeout: Option<Duration>) {
        if let Ok(guard) = self.rx_sock.lock() {
            let _ = guard.set_read_timeout(timeout);
        }
    }

    pub fn close(&self) {
        if !self.closed.swap(true, Ordering::SeqCst) {
            let _ = self.shutdown_sock.shutdown(Shutdown::Both);
        }
    }
}

impl Drop for HostAdbStream {
    fn drop(&mut self) {
        self.close();
    }
}

#[derive(Clone)]
pub enum AdbByteStream {
    Tcp(Arc<AdbStream>),
    Host(Arc<HostAdbStream>),
    UsbDirect(Arc<crate::adb_usb_direct::UsbDirectStream>),
}

impl AdbByteStream {
    pub fn write_all(&self, buf: &[u8]) -> io::Result<()> {
        match self {
            Self::Tcp(s) => s.write_all(buf),
            Self::Host(s) => s.write_all(buf),
            Self::UsbDirect(s) => s.write_all(buf),
        }
    }

    pub fn read_bytes(&self, dst: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Tcp(s) => s.read_bytes(dst),
            Self::Host(s) => s.read_bytes(dst),
            Self::UsbDirect(s) => s.read_bytes(dst),
        }
    }

    pub fn read_exact(&self, dst: &mut [u8]) -> io::Result<()> {
        match self {
            Self::Tcp(s) => s.read_exact(dst),
            Self::Host(s) => s.read_exact(dst),
            Self::UsbDirect(s) => {
                let mut rem = dst;
                while !rem.is_empty() {
                    let n = s.read_bytes(rem)?;
                    if n == 0 {
                        return Err(io::Error::new(
                            io::ErrorKind::UnexpectedEof,
                            "USB direct ADB stream EOF",
                        ));
                    }
                    rem = &mut rem[n..];
                }
                Ok(())
            }
        }
    }

    pub fn read_be_u32(&self) -> io::Result<u32> {
        match self {
            Self::Tcp(s) => s.read_be_u32(),
            Self::Host(s) => s.read_be_u32(),
            Self::UsbDirect(_) => {
                let mut b = [0u8; 4];
                self.read_exact(&mut b)?;
                Ok(u32::from_be_bytes(b))
            }
        }
    }

    pub fn close(&self) {
        match self {
            Self::Tcp(s) => s.close(),
            Self::Host(s) => s.close(),
            Self::UsbDirect(s) => s.close(),
        }
    }
}

impl From<Arc<AdbStream>> for AdbByteStream {
    fn from(s: Arc<AdbStream>) -> Self {
        Self::Tcp(s)
    }
}

impl From<Arc<HostAdbStream>> for AdbByteStream {
    fn from(s: Arc<HostAdbStream>) -> Self {
        Self::Host(s)
    }
}

impl From<Arc<crate::adb_usb_direct::UsbDirectStream>> for AdbByteStream {
    fn from(s: Arc<crate::adb_usb_direct::UsbDirectStream>) -> Self {
        Self::UsbDirect(s)
    }
}

#[derive(Clone)]
pub enum AdbSession {
    Tcp(Arc<AdbTcpClient>),
    Usb(Arc<AdbHostClient>),
    UsbDirect(Arc<crate::adb_usb_direct::UsbDirectClient>),
}

impl AdbSession {
    pub fn is_usb(&self) -> bool {
        matches!(self, Self::Usb(_) | Self::UsbDirect(_))
    }

    pub fn open_stream(&self, destination: &str, timeout: Duration) -> io::Result<AdbByteStream> {
        match self {
            Self::Tcp(c) => c.open_stream(destination, timeout).map(AdbByteStream::Tcp),
            Self::Usb(c) => c.open_stream(destination, timeout).map(AdbByteStream::Host),
            Self::UsbDirect(c) => c
                .open_stream(destination, timeout)
                .map(AdbByteStream::UsbDirect),
        }
    }

    pub fn exec_shell(&self, command: &str, timeout: Duration) -> io::Result<String> {
        match self {
            Self::Tcp(c) => c.exec_shell(command, timeout),
            Self::Usb(c) => c.exec_shell(command, timeout),
            Self::UsbDirect(c) => c.exec_shell(command, timeout),
        }
    }

    pub fn push_file_sync(&self, data: &[u8], remote_path: &str, unix_mode: u32) -> io::Result<()> {
        match self {
            Self::Tcp(c) => c.push_file_sync(data, remote_path, unix_mode),
            Self::Usb(c) => c.push_file_sync(data, remote_path, unix_mode),
            Self::UsbDirect(c) => {
                let stream = AdbByteStream::UsbDirect(c.open_stream("sync:", Duration::from_secs(6))?);
                stream_sync_push(&stream, data, remote_path, unix_mode)
            }
        }
    }

    pub fn pull_file_sync(&self, remote_path: &str) -> io::Result<Vec<u8>> {
        match self {
            Self::Tcp(c) => c.pull_file_sync(remote_path),
            Self::Usb(c) => c.pull_file_sync(remote_path),
            Self::UsbDirect(_) => {
                let mut out = Vec::new();
                self.pull_file_sync_to(remote_path, &mut out)?;
                Ok(out)
            }
        }
    }

    pub fn pull_file_sync_to(&self, remote_path: &str, dst: &mut dyn Write) -> io::Result<()> {
        match self {
            Self::Tcp(c) => c.pull_file_sync_to(remote_path, dst),
            Self::Usb(c) => c.pull_file_sync_to(remote_path, dst),
            Self::UsbDirect(c) => {
                let stream = AdbByteStream::UsbDirect(c.open_stream("sync:", Duration::from_secs(6))?);
                stream_sync_pull_to(&stream, remote_path, dst)
            }
        }
    }

    pub fn list_dir_sync(&self, remote_dir: &str) -> io::Result<Vec<RemoteFile>> {
        match self {
            Self::Tcp(c) => c.list_dir_sync(remote_dir),
            Self::Usb(c) => c.list_dir_sync(remote_dir),
            Self::UsbDirect(c) => {
                let stream = AdbByteStream::UsbDirect(c.open_stream("sync:", Duration::from_secs(6))?);
                stream_sync_list_dir(&stream, remote_dir)
            }
        }
    }

    pub fn open_localabstract_with_retry(
        &self,
        socket_name: &str,
        timeout: Duration,
    ) -> io::Result<AdbByteStream> {
        match self {
            Self::Tcp(c) => c
                .open_localabstract_with_retry(socket_name, timeout)
                .map(AdbByteStream::Tcp),
            Self::Usb(c) => c
                .open_localabstract_with_retry(socket_name, timeout)
                .map(AdbByteStream::Host),
            Self::UsbDirect(c) => {
                let deadline = Instant::now() + timeout;
                let dest = format!("localabstract:{socket_name}");
                while Instant::now() < deadline {
                    let rem = deadline.saturating_duration_since(Instant::now());
                    if let Ok(s) = c.open_stream(&dest, rem.min(Duration::from_millis(1200))) {
                        let wrapped = AdbByteStream::UsbDirect(s);
                        if matches!(wrapped.read_be_u32(), Ok(0x5544_5041)) {
                            return Ok(wrapped);
                        }
                        wrapped.close();
                    }
                    std::thread::sleep(Duration::from_millis(90));
                }
                Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!("Timeout waiting for USB Direct {dest} UDPA handshake"),
                ))
            }
        }
    }

    pub fn open_localabstract_raw_with_retry(
        &self,
        socket_name: &str,
        timeout: Duration,
    ) -> io::Result<AdbByteStream> {
        match self {
            Self::Tcp(c) => c
                .open_localabstract_raw_with_retry(socket_name, timeout)
                .map(AdbByteStream::Tcp),
            Self::Usb(c) => c
                .open_localabstract_raw_with_retry(socket_name, timeout)
                .map(AdbByteStream::Host),
            Self::UsbDirect(c) => {
                let deadline = Instant::now() + timeout;
                let dest = format!("localabstract:{socket_name}");
                while Instant::now() < deadline {
                    if let Ok(s) = c.open_stream(&dest, Duration::from_millis(1200)) {
                        return Ok(AdbByteStream::UsbDirect(s));
                    }
                    std::thread::sleep(Duration::from_millis(70));
                }
                Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!("Timeout waiting for USB Direct {dest}"),
                ))
            }
        }
    }

    pub fn install_apk(&self, apk_bytes: &[u8]) -> io::Result<String> {
        match self {
            Self::Tcp(c) => c.install_apk(apk_bytes),
            Self::Usb(c) => c.install_apk(apk_bytes),
            Self::UsbDirect(_) => {
                static USB_APK_SEQ: std::sync::atomic::AtomicU64 =
                    std::sync::atomic::AtomicU64::new(1);
                let id = USB_APK_SEQ.fetch_add(1, Ordering::Relaxed);
                let remote = format!("/data/local/tmp/pixel_mirror_usb_install_{id}.apk");
                self.push_file_sync(apk_bytes, &remote, 0o644)?;
                self.exec_shell(
                    &format!("pm install -r '{remote}'; rm -f '{remote}'"),
                    Duration::from_secs(60),
                )
            }
        }
    }

    pub fn reset_display(&self) -> io::Result<String> {
        match self {
            Self::Tcp(c) => c.reset_display(),
            Self::Usb(c) => c.reset_display(),
            Self::UsbDirect(_) => self.exec_shell(
                "wm size reset; wm density reset; wm user-rotation free; cmd overlay disable com.android.internal.display.cutout.emulation.noCutout || true",
                Duration::from_secs(5),
            ),
        }
    }

    pub fn reboot(&self) -> io::Result<String> {
        match self {
            Self::Tcp(c) => c.reboot(),
            Self::Usb(c) => c.reboot(),
            Self::UsbDirect(_) => {
                self.exec_shell("svc power reboot || reboot", Duration::from_secs(4))
            }
        }
    }

    pub fn close(&self) {
        match self {
            Self::Tcp(c) => c.close(),
            Self::Usb(c) => c.close(),
            Self::UsbDirect(c) => c.close(),
        }
    }
}

pub struct AdbHostClient {
    addr: SocketAddr,
    uds_path: Option<PathBuf>,
    session_auth: Option<AdbSessionAuth>,
    app_id: String,
    pub serial: String,
    auto_spawn: bool,
    closed: AtomicBool,
}

impl AdbHostClient {
    pub fn new(serial: impl Into<String>) -> Self {
        Self {
            addr: default_adb_host_addr(),
            uds_path: default_uds_socket_path(),
            session_auth: AdbSessionAuth::load_default_or_create().ok(),
            app_id: DEFAULT_OMNI_APP_ID.to_owned(),
            serial: serial.into(),
            auto_spawn: true,
            closed: AtomicBool::new(false),
        }
    }

    pub fn with_addr(addr: SocketAddr, serial: impl Into<String>, auto_spawn: bool) -> Self {
        Self {
            addr,
            uds_path: None,
            session_auth: None,
            app_id: DEFAULT_OMNI_APP_ID.to_owned(),
            serial: serial.into(),
            auto_spawn,
            closed: AtomicBool::new(false),
        }
    }

    /// Creates an [`AdbHostClient`] preferring a private UDS (`~/.omni-cute/adb.sock`,
    /// validated for non-symlink + `0o600` + owner uid) before falling back to `addr`.
    pub fn with_uds_and_addr(
        uds_path: Option<PathBuf>,
        addr: SocketAddr,
        serial: impl Into<String>,
        session_auth: Option<AdbSessionAuth>,
        auto_spawn: bool,
    ) -> Self {
        Self {
            addr,
            uds_path,
            session_auth,
            app_id: DEFAULT_OMNI_APP_ID.to_owned(),
            serial: serial.into(),
            auto_spawn,
            closed: AtomicBool::new(false),
        }
    }

    pub fn connect(serial: &str) -> io::Result<Self> {
        let client = Self::new(serial);
        let _ = connect_preferred_adb_host(
            client.uds_path.as_deref(),
            client.addr,
            Duration::from_millis(500),
            client.session_auth.as_ref(),
            &client.app_id,
            client.auto_spawn,
        )?;
        Ok(client)
    }

    pub fn open_stream(&self, destination: &str, timeout: Duration) -> io::Result<Arc<HostAdbStream>> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "ADB host client is closed",
            ));
        }
        let (mut sock, via_uds) = connect_preferred_adb_host(
            self.uds_path.as_deref(),
            self.addr,
            timeout.min(Duration::from_secs(5)),
            self.session_auth.as_ref(),
            &self.app_id,
            self.auto_spawn,
        )?;
        sock.tune();
        let _ = sock.set_read_timeout(Some(timeout));
        let _ = sock.set_write_timeout(Some(timeout));

        let transport_cmd = format!("host:transport:{}", self.serial);
        let transport_res = send_host_cmd(&mut sock, &transport_cmd)
            .and_then(|()| read_host_status(&mut sock));
        if let Err(uds_err) = transport_res {
            if via_uds {
                // Hybrid Android Studio coexistence fallback: passive `~/.omni-cute/adb.sock`
                // may not hold USB/:5555 devices owned by external Google `adb` on `:5037`.
                let mut tcp = connect_adb_host(
                    self.addr,
                    timeout.min(Duration::from_secs(5)),
                    false,
                )?;
                tune_adb_tcp_socket(&tcp);
                let _ = tcp.set_read_timeout(Some(timeout));
                let _ = tcp.set_write_timeout(Some(timeout));
                if let Some(auth) = self.session_auth.as_ref() {
                    if let Ok(hello) = auth.build_omni_hello(&self.app_id) {
                        if !(send_host_cmd(&mut tcp, &hello).is_ok()
                            && read_host_status(&mut tcp).is_ok())
                        {
                            tcp = connect_adb_host(
                                self.addr,
                                timeout.min(Duration::from_secs(5)),
                                false,
                            )?;
                            tune_adb_tcp_socket(&tcp);
                            let _ = tcp.set_read_timeout(Some(timeout));
                            let _ = tcp.set_write_timeout(Some(timeout));
                        }
                    }
                }
                sock = HostSocket::Tcp(tcp);
                send_host_cmd(&mut sock, &transport_cmd)?;
                read_host_status(&mut sock)?;
            } else {
                return Err(uds_err);
            }
        }

        send_host_cmd(&mut sock, destination)?;
        read_host_status(&mut sock)?;

        HostAdbStream::from_host_socket(sock)
    }

    pub fn exec_shell(&self, command: &str, timeout: Duration) -> io::Result<String> {
        let stream = self.open_stream(&format!("shell:{command}"), timeout)?;
        stream.set_read_timeout(Some(timeout));
        let wrapped = AdbByteStream::Host(stream);
        stream_exec_shell(&wrapped)
    }

    pub fn open_localabstract_with_retry(
        &self,
        socket_name: &str,
        timeout: Duration,
    ) -> io::Result<Arc<HostAdbStream>> {
        let deadline = Instant::now() + timeout;
        let dest = format!("localabstract:{socket_name}");
        while Instant::now() < deadline && !self.closed.load(Ordering::SeqCst) {
            let rem = deadline.saturating_duration_since(Instant::now());
            let attempt = rem.min(Duration::from_millis(1200));
            if let Ok(stream) = self.open_stream(&dest, attempt) {
                stream.set_read_timeout(Some(attempt));
                match stream.read_be_u32() {
                    Ok(0x5544_5041) => {
                        stream.set_read_timeout(None);
                        return Ok(stream); // "UDPA"
                    }
                    _ => stream.close(),
                }
            }
            std::thread::sleep(Duration::from_millis(90));
        }
        Err(io::Error::new(
            io::ErrorKind::TimedOut,
            format!("Timeout waiting for USB {dest} UDPA handshake"),
        ))
    }

    pub fn open_localabstract_raw_with_retry(
        &self,
        socket_name: &str,
        timeout: Duration,
    ) -> io::Result<Arc<HostAdbStream>> {
        let deadline = Instant::now() + timeout;
        let dest = format!("localabstract:{socket_name}");
        while Instant::now() < deadline && !self.closed.load(Ordering::SeqCst) {
            if let Ok(stream) = self.open_stream(&dest, Duration::from_millis(1200)) {
                return Ok(stream);
            }
            std::thread::sleep(Duration::from_millis(70));
        }
        Err(io::Error::new(
            io::ErrorKind::TimedOut,
            format!("Timeout waiting for USB {dest}"),
        ))
    }

    pub fn push_file_sync(&self, data: &[u8], remote_path: &str, unix_mode: u32) -> io::Result<()> {
        let stream = AdbByteStream::Host(self.open_stream("sync:", Duration::from_secs(6))?);
        stream_sync_push(&stream, data, remote_path, unix_mode)
    }

    pub fn pull_file_sync(&self, remote_path: &str) -> io::Result<Vec<u8>> {
        let mut out = Vec::new();
        self.pull_file_sync_to(remote_path, &mut out)?;
        Ok(out)
    }

    pub fn pull_file_sync_to(&self, remote_path: &str, dst: &mut dyn Write) -> io::Result<()> {
        let stream = AdbByteStream::Host(self.open_stream("sync:", Duration::from_secs(6))?);
        stream_sync_pull_to(&stream, remote_path, dst)
    }

    pub fn list_dir_sync(&self, remote_dir: &str) -> io::Result<Vec<RemoteFile>> {
        let stream = AdbByteStream::Host(self.open_stream("sync:", Duration::from_secs(6))?);
        stream_sync_list_dir(&stream, remote_dir)
    }

    pub fn enable_tcpip_5555(&self) -> io::Result<String> {
        let stream = AdbByteStream::Host(self.open_stream("tcpip:5555", Duration::from_secs(8))?);
        stream_exec_shell(&stream)
    }

    pub fn install_apk(&self, apk_bytes: &[u8]) -> io::Result<String> {
        static APK_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let id = APK_SEQ.fetch_add(1, Ordering::Relaxed);
        let remote = format!("/data/local/tmp/pixel_mirror_install_{id}.apk");
        self.push_file_sync(apk_bytes, &remote, 0o644)?;
        self.exec_shell(
            &format!("pm install -r '{remote}'; rm -f '{remote}'"),
            Duration::from_secs(60),
        )
    }

    pub fn reset_display(&self) -> io::Result<String> {
        self.exec_shell(
            "wm size reset; wm density reset; wm user-rotation free; cmd overlay disable com.android.internal.display.cutout.emulation.noCutout || true",
            Duration::from_secs(5),
        )
    }

    pub fn reboot(&self) -> io::Result<String> {
        self.exec_shell("svc power reboot || reboot", Duration::from_secs(4))
    }

    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
    }
}

/// Connects to a Wi-Fi ADB target (`ip:port`), passively checking `~/.omni-cute/adb.sock` or an
/// already-running `:5037` daemon first (NEVER spawning external `adb`), and falling back directly
/// to native pure-Rust [`AdbTcpClient::connect_tls_or_plain`] (TLS 1.3 `A_STLS` or plaintext `:5555`).
pub fn connect_wifi_preferred(
    ip: &str,
    port: u16,
    tcp_fallback_timeout: Duration,
    on_waiting_auth: Option<&dyn Fn()>,
) -> Result<AdbSession, String> {
    let target = crate::discovery::format_host_port(ip, port);
    let auth = AdbSessionAuth::load_default_or_create().ok();
    let uds = default_uds_socket_path();
    let addr = default_adb_host_addr();
    let host_client = AdbHostClient::with_uds_and_addr(uds, addr, target.clone(), auth, false);
    if host_client
        .exec_shell("echo ok", Duration::from_secs(2))
        .map(|s| s.contains("ok"))
        .unwrap_or(false)
    {
        return Ok(AdbSession::Usb(Arc::new(host_client)));
    }
    host_client.close();

    let (crypto, _) = crate::adb_crypto::AdbCrypto::load_default_or_create()?;
    let c = AdbTcpClient::connect_tls_or_plain(
        ip,
        port,
        &crypto,
        tcp_fallback_timeout,
        on_waiting_auth,
    )?;
    Ok(AdbSession::Tcp(Arc::new(c)))
}

/// Connects an [`AdbSession`] through an `ORLY v2` Outbound Reverse Relay registered agent.
pub fn connect_via_relay_agent(
    relay_host: &str,
    relay_port: u16,
    token: Option<&str>,
    device_id: &str,
    target_port: u16,
    timeout: Duration,
    on_waiting_auth: Option<&dyn Fn()>,
) -> Result<AdbSession, String> {
    let sock = crate::lan_relay::dial_relay_agent(
        relay_host,
        relay_port,
        token,
        device_id,
        target_port,
        timeout,
    )
    .map_err(|e| format!("Relay v2 dial failed: {e}"))?;
    let (crypto, _) = crate::adb_crypto::AdbCrypto::load_default_or_create()?;
    let c = AdbTcpClient::connect_stream(sock, &crypto, timeout, on_waiting_auth)?;
    Ok(AdbSession::Tcp(Arc::new(c)))
}

pub fn list_usb_devices() -> io::Result<Vec<UsbAdbDevice>> {
    list_usb_devices_at(default_adb_host_addr(), true)
}

pub fn list_usb_devices_at(addr: SocketAddr, auto_spawn: bool) -> io::Result<Vec<UsbAdbDevice>> {
    let all = list_all_host_devices_at(addr, auto_spawn)?;
    Ok(all.into_iter().filter(is_usb_device_entry).collect())
}

pub fn list_adb_host_wireless_devices() -> io::Result<Vec<UsbAdbDevice>> {
    list_adb_host_wireless_devices_at(default_adb_host_addr(), true)
}

pub fn list_adb_host_wireless_devices_at(
    addr: SocketAddr,
    auto_spawn: bool,
) -> io::Result<Vec<UsbAdbDevice>> {
    let all = list_all_host_devices_at(addr, auto_spawn)?;
    Ok(all
        .into_iter()
        .filter(|d| !is_usb_device_entry(d))
        .collect())
}

pub fn list_all_host_devices_at(addr: SocketAddr, auto_spawn: bool) -> io::Result<Vec<UsbAdbDevice>> {
    let mut sock = connect_adb_host(addr, Duration::from_secs(2), auto_spawn)?;
    let _ = sock.set_nodelay(true);
    let _ = sock.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = sock.set_write_timeout(Some(Duration::from_secs(3)));

    send_host_cmd(&mut sock, "host:devices-l")?;
    read_host_status(&mut sock)?;
    let payload = read_host_string_payload(&mut sock)?;
    Ok(parse_all_devices_l(&payload))
}

pub fn adb_host_connect(target: &str) -> io::Result<String> {
    adb_host_connect_at(default_adb_host_addr(), target, true)
}

pub fn adb_host_connect_at(addr: SocketAddr, target: &str, auto_spawn: bool) -> io::Result<String> {
    let mut sock = connect_adb_host(addr, Duration::from_secs(3), auto_spawn)?;
    let _ = sock.set_nodelay(true);
    let _ = sock.set_read_timeout(Some(Duration::from_secs(8)));
    let _ = sock.set_write_timeout(Some(Duration::from_secs(5)));

    let cmd = format!("host:connect:{target}");
    send_host_cmd(&mut sock, &cmd)?;
    read_host_status(&mut sock)?;
    read_host_string_payload(&mut sock)
}

fn is_usb_device_entry(d: &UsbAdbDevice) -> bool {
    !d.usb_path.is_empty()
        || (!d.serial.contains(':')
            && !d.serial.starts_with("adb-")
            && !d.serial.contains("._adb"))
}

pub fn parse_devices_l(raw: &str) -> Vec<UsbAdbDevice> {
    parse_all_devices_l(raw)
        .into_iter()
        .filter(is_usb_device_entry)
        .collect()
}

pub fn parse_all_devices_l(raw: &str) -> Vec<UsbAdbDevice> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let parts: Vec<&str> = trimmed.split_whitespace().collect();
        if parts.len() < 2 {
            continue;
        }
        let serial = parts[0];
        let state = parts[1];
        let mut model = String::new();
        let mut product = String::new();
        let mut device = String::new();
        let mut transport_id = String::new();
        let mut usb_path = String::new();

        for tok in &parts[2..] {
            if let Some(v) = tok.strip_prefix("model:") {
                model = v.replace('_', " ");
            } else if let Some(v) = tok.strip_prefix("product:") {
                product = v.to_string();
            } else if let Some(v) = tok.strip_prefix("device:") {
                device = v.to_string();
            } else if let Some(v) = tok.strip_prefix("transport_id:") {
                transport_id = v.to_string();
            } else if let Some(v) = tok.strip_prefix("usb:") {
                usb_path = v.to_string();
            }
        }

        out.push(UsbAdbDevice {
            serial: serial.to_string(),
            state: state.to_string(),
            model,
            product,
            device,
            transport_id,
            usb_path,
        });
    }
    out
}

pub(crate) fn default_adb_host_addr() -> SocketAddr {
    SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), ADB_HOST_DEFAULT_PORT)
}

fn connect_adb_host(addr: SocketAddr, timeout: Duration, auto_spawn: bool) -> io::Result<TcpStream> {
    match TcpStream::connect_timeout(&addr, timeout) {
        Ok(s) => Ok(s),
        Err(e) if !auto_spawn => Err(e),
        Err(_) => {
            if let Some(adb_bin) = find_adb_executable() {
                let mut cmd = Command::new(&adb_bin);
                cmd.arg("start-server")
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null());
                #[cfg(target_os = "macos")]
                {
                    cmd.env("ADB_MDNS_OPENSCREEN", "0");
                }
                #[cfg(target_os = "windows")]
                {
                    use std::os::windows::process::CommandExt;
                    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                    cmd.creation_flags(CREATE_NO_WINDOW);
                }
                let _ = cmd.status();
            }
            TcpStream::connect_timeout(&addr, timeout)
        }
    }
}

pub fn find_adb_executable() -> Option<PathBuf> {
    let bin_name = if cfg!(windows) { "adb.exe" } else { "adb" };
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let p = dir.join(bin_name);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    for env_key in ["ANDROID_HOME", "ANDROID_SDK_ROOT"] {
        if let Some(root) = std::env::var_os(env_key) {
            let p = PathBuf::from(root).join("platform-tools").join(bin_name);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(home) = dirs::home_dir() {
        candidates.push(home.join(".local/bin").join(bin_name));
        candidates.push(home.join("Library/Android/sdk/platform-tools").join(bin_name));
        candidates.push(home.join("Android/Sdk/platform-tools").join(bin_name));
    }
    #[cfg(not(windows))]
    {
        candidates.push(PathBuf::from("/opt/homebrew/bin/adb"));
        candidates.push(PathBuf::from("/usr/local/bin/adb"));
        candidates.push(PathBuf::from("/usr/bin/adb"));
    }
    #[cfg(windows)]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            candidates.push(PathBuf::from(local).join("Android\\Sdk\\platform-tools\\adb.exe"));
        }
    }
    candidates.into_iter().find(|p| p.is_file())
}

pub(crate) fn send_host_cmd<W: Write>(sock: &mut W, cmd: &str) -> io::Result<()> {
    let bytes = cmd.as_bytes();
    if bytes.len() > 0xFFFF {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("ADB host command too large: {} bytes", bytes.len()),
        ));
    }
    let header = format!("{:04x}", bytes.len());
    sock.write_all(header.as_bytes())?;
    sock.write_all(bytes)?;
    sock.flush()
}

pub(crate) fn read_host_status<R: Read>(sock: &mut R) -> io::Result<()> {
    let mut tag = [0u8; 4];
    sock.read_exact(&mut tag)?;
    if &tag == b"OKAY" {
        return Ok(());
    }
    if &tag == b"FAIL" {
        let msg = read_host_string_payload(sock).unwrap_or_else(|_| "unknown FAIL".into());
        return Err(io::Error::new(
            io::ErrorKind::Other,
            format!("ADB host FAIL: {msg}"),
        ));
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidData,
        format!(
            "Unexpected ADB host status: {:?}",
            String::from_utf8_lossy(&tag)
        ),
    ))
}

pub(crate) fn read_host_string_payload<R: Read>(sock: &mut R) -> io::Result<String> {
    let mut len_hex = [0u8; 4];
    sock.read_exact(&mut len_hex)?;
    let len_str = std::str::from_utf8(&len_hex)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "Invalid ADB host length hex"))?;
    let len = usize::from_str_radix(len_str, 16)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "Bad ADB host hex length"))?;
    if len > 8 * 1024 * 1024 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("ADB host payload too large: {len}"),
        ));
    }
    let mut buf = vec![0u8; len];
    if len > 0 {
        sock.read_exact(&mut buf)?;
    }
    Ok(String::from_utf8_lossy(&buf).to_string())
}

/// Connects to a private Unix Domain Socket (`~/.omni-cute/adb.sock`) ONLY after verifying
/// non-symlink, socket file type, current-user ownership, and `0o600` permissions.
#[cfg(unix)]
pub fn connect_uds_adb_secure(uds_path: &Path, timeout: Duration) -> io::Result<UnixStream> {
    validate_secure_uds_socket(uds_path)?;
    let sock = UnixStream::connect(uds_path)?;
    let _ = sock.set_read_timeout(Some(timeout));
    let _ = sock.set_write_timeout(Some(timeout));
    Ok(sock)
}

/// Attempts UDS `~/.omni-cute/adb.sock` first (on Unix, with strict symlink + `0o600` owner
/// verification), sending a signed `host:omni-hello` upgrade when `auth` is provided, and
/// falls back cleanly to TCP `addr` if UDS is absent or unreachable.
pub(crate) fn connect_preferred_adb_host(
    uds_path: Option<&Path>,
    addr: SocketAddr,
    timeout: Duration,
    auth: Option<&AdbSessionAuth>,
    app_id: &str,
    auto_spawn: bool,
) -> io::Result<(HostSocket, bool)> {
    #[cfg(unix)]
    if let Some(p) = uds_path {
        if std::fs::symlink_metadata(p).is_ok() {
            // If path exists on disk, validate strictly (rejecting symlinks, unsafe perms,
            // or non-owner parent dir) rather than silently trusting an attacker-planted socket!
            match connect_uds_adb_secure(p, timeout) {
                Ok(mut uds) => {
                    if let Some(a) = auth {
                        let hello = a.build_omni_hello(app_id).map_err(|e| {
                            io::Error::new(
                                io::ErrorKind::InvalidInput,
                                format!("omni-hello build failed: {e}"),
                            )
                        })?;
                        // Never ignore auth send/status errors on UDS (would return a dead/rejected socket!).
                        send_host_cmd(&mut uds, &hello)?;
                        read_host_status(&mut uds)?;
                    }
                    return Ok((HostSocket::Unix(uds), true));
                }
                Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                    // Never connect through an insecure/symlinked UDS; fall back to loopback TCP.
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::ConnectionRefused | io::ErrorKind::NotFound
                    ) =>
                {
                    // Stale socket file without listener -> fall back to TCP :5037.
                }
                Err(_) => {
                    // Other transient UDS error -> fall back to TCP :5037.
                }
            }
        }
    }
    #[cfg(not(unix))]
    let _ = uds_path;

    let mut tcp = connect_adb_host(addr, timeout, auto_spawn)?;
    tune_adb_tcp_socket(&tcp);
    let _ = tcp.set_read_timeout(Some(timeout));
    let _ = tcp.set_write_timeout(Some(timeout));

    // Opportunistically upgrade lane on Omni Rust daemon; if external Google adb replies FAIL
    // to `host:omni-hello`, reconnect cleanly for the actual ADB command without failing.
    if let Some(a) = auth {
        if let Ok(hello) = a.build_omni_hello(app_id) {
            if send_host_cmd(&mut tcp, &hello).is_ok() && read_host_status(&mut tcp).is_ok() {
                return Ok((HostSocket::Tcp(tcp), false));
            }
            // Google adb closes after FAIL; reconnect plain TCP stream.
            tcp = connect_adb_host(addr, timeout, false)?;
            tune_adb_tcp_socket(&tcp);
            let _ = tcp.set_read_timeout(Some(timeout));
            let _ = tcp.set_write_timeout(Some(timeout));
        }
    }
    Ok((HostSocket::Tcp(tcp), false))
}

/// Lists all ADB devices preferring private UDS (`~/.omni-cute/adb.sock`) before TCP `addr`.
pub fn list_all_host_devices_preferred(
    uds_path: Option<&Path>,
    addr: SocketAddr,
    auth: Option<&AdbSessionAuth>,
    auto_spawn: bool,
) -> io::Result<Vec<UsbAdbDevice>> {
    let (mut sock, _) = connect_preferred_adb_host(
        uds_path,
        addr,
        Duration::from_secs(2),
        auth,
        DEFAULT_OMNI_APP_ID,
        auto_spawn,
    )?;
    let _ = sock.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = sock.set_write_timeout(Some(Duration::from_secs(3)));
    send_host_cmd(&mut sock, "host:devices-l")?;
    read_host_status(&mut sock)?;
    let payload = read_host_string_payload(&mut sock)?;
    Ok(parse_all_devices_l(&payload))
}

/// Hybrid device listing that merges devices from BOTH private UDS (`~/.omni-cute/adb.sock`)
/// and passive TCP `addr` (`127.0.0.1:5037`) when Android Studio / external Google `adb` owns
/// `:5037` alongside a passive Rust UDS daemon.
///
/// Returns `(device, from_uds)` tuples deduplicated by `serial` (UDS entries take precedence).
pub fn list_all_host_devices_hybrid(
    uds_path: Option<&Path>,
    addr: SocketAddr,
    auth: Option<&AdbSessionAuth>,
    auto_spawn: bool,
) -> io::Result<Vec<(UsbAdbDevice, bool)>> {
    let mut merged: Vec<(UsbAdbDevice, bool)> = Vec::new();
    let mut seen: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut any_ok = false;
    let mut last_err: Option<io::Error> = None;

    // 1. Query private UDS directly if available.
    #[cfg(unix)]
    let mut uds_queried = false;
    #[cfg(not(unix))]
    let uds_queried = false;

    #[cfg(unix)]
    if let Some(p) = uds_path {
        if let Ok(mut uds) = connect_uds_adb_secure(p, Duration::from_millis(500)) {
            let auth_ok = match auth {
                Some(a) => match a.build_omni_hello(DEFAULT_OMNI_APP_ID) {
                    Ok(hello) => {
                        send_host_cmd(&mut uds, &hello).is_ok() && read_host_status(&mut uds).is_ok()
                    }
                    Err(_) => false,
                },
                None => true,
            };
            if auth_ok {
                let _ = uds.set_read_timeout(Some(Duration::from_secs(2)));
                let _ = uds.set_write_timeout(Some(Duration::from_secs(2)));
                let res = send_host_cmd(&mut uds, "host:devices-l")
                    .and_then(|()| read_host_status(&mut uds))
                    .and_then(|()| read_host_string_payload(&mut uds));
                match res {
                    Ok(payload) => {
                        any_ok = true;
                        uds_queried = true;
                        for d in parse_all_devices_l(&payload) {
                            if seen.insert(d.serial.clone()) {
                                merged.push((d, true));
                            }
                        }
                    }
                    Err(e) => last_err = Some(e),
                }
            }
        }
    }

    // 2. Also query TCP `addr` when UDS was not active OR when external Google `adb` owns `:5037`
    //    (passive Hybrid coexistence so Android Studio USB/`:5555` devices never disappear!).
    let need_tcp = !uds_queried
        || probe_adb_server_owner(addr, auth) == AdbServerOwner::ExternalGoogleAdb;
    if need_tcp {
        match list_all_host_devices_at(addr, auto_spawn) {
            Ok(devs) => {
                any_ok = true;
                for d in devs {
                    if seen.insert(d.serial.clone()) {
                        merged.push((d, false));
                    }
                }
            }
            Err(e) => {
                if !any_ok {
                    last_err = Some(e);
                }
            }
        }
    }

    if any_ok {
        Ok(merged)
    } else {
        Err(last_err.unwrap_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotConnected,
                "no ADB host server reachable over UDS or TCP",
            )
        }))
    }
}

/// Fast (< 0.2ms on loopback) probe identifying whether `addr` (`127.0.0.1:5037`) is
/// unowned (`NotRunning`), owned by Omni-Cute's native Rust daemon (`OmniRustDaemon`),
/// or owned by Android Studio / Google `adb` (`ExternalGoogleAdb`).
pub fn probe_adb_server_owner(
    addr: SocketAddr,
    auth: Option<&AdbSessionAuth>,
) -> AdbServerOwner {
    let timeout = Duration::from_millis(150);
    let Ok(mut sock) = TcpStream::connect_timeout(&addr, timeout) else {
        return AdbServerOwner::NotRunning;
    };
    let _ = sock.set_nodelay(true);
    let _ = sock.set_read_timeout(Some(timeout));
    let _ = sock.set_write_timeout(Some(timeout));

    let probe_cmd = match auth.and_then(|a| a.build_omni_hello("omni-probe").ok()) {
        Some(hello) => hello,
        None => "host:omni-status".to_owned(),
    };

    if send_host_cmd(&mut sock, &probe_cmd).is_err() {
        return AdbServerOwner::NotRunning;
    }

    let mut tag = [0u8; 4];
    if sock.read_exact(&mut tag).is_err() {
        return AdbServerOwner::NotRunning;
    }
    if &tag == b"OKAY" {
        return AdbServerOwner::OmniRustDaemon;
    }
    if &tag == b"FAIL" {
        let reason = read_host_string_payload(&mut sock).unwrap_or_default();
        if reason.starts_with("omni-auth:") || reason.starts_with("omni-server:") {
            return AdbServerOwner::OmniRustDaemon;
        }
        // Google adb immediately returns FAIL ("unknown host service") for `omni-hello`.
        // Verify `host:version` on a fast second connection to confirm it is an ADB server.
        if probe_host_version(addr, timeout).is_some() {
            return AdbServerOwner::ExternalGoogleAdb;
        }
    }
    AdbServerOwner::NotRunning
}

/// Fast probe for a private Unix Domain Socket (`~/.omni-cute/adb.sock`).
#[cfg(unix)]
pub fn probe_adb_uds_owner(
    uds_path: &Path,
    auth: Option<&AdbSessionAuth>,
) -> AdbServerOwner {
    let timeout = Duration::from_millis(150);
    let Ok(mut sock) = connect_uds_adb_secure(uds_path, timeout) else {
        return AdbServerOwner::NotRunning;
    };
    let probe_cmd = match auth.and_then(|a| a.build_omni_hello("omni-probe").ok()) {
        Some(hello) => hello,
        None => "host:omni-status".to_owned(),
    };
    if send_host_cmd(&mut sock, &probe_cmd).is_err() {
        return AdbServerOwner::NotRunning;
    }
    let mut tag = [0u8; 4];
    if sock.read_exact(&mut tag).is_err() {
        return AdbServerOwner::NotRunning;
    }
    if &tag == b"OKAY" {
        return AdbServerOwner::OmniRustDaemon;
    }
    if &tag == b"FAIL" {
        let reason = read_host_string_payload(&mut sock).unwrap_or_default();
        if reason.starts_with("omni-auth:") || reason.starts_with("omni-server:") {
            return AdbServerOwner::OmniRustDaemon;
        }
    }
    AdbServerOwner::NotRunning
}

fn probe_host_version(addr: SocketAddr, timeout: Duration) -> Option<String> {
    let mut sock = TcpStream::connect_timeout(&addr, timeout).ok()?;
    let _ = sock.set_nodelay(true);
    let _ = sock.set_read_timeout(Some(timeout));
    let _ = sock.set_write_timeout(Some(timeout));
    send_host_cmd(&mut sock, "host:version").ok()?;
    read_host_status(&mut sock).ok()?;
    let ver = read_host_string_payload(&mut sock).ok()?;
    if ver.len() == 4 && ver.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(ver)
    } else {
        None
    }
}

/// Persistent background `host:track-devices` push watcher eliminating polling of `adb devices`.
///
/// Connects via private UDS (`~/.omni-cute/adb.sock`) first when available, falling back to
/// `127.0.0.1:5037` (works seamlessly against both Omni Rust daemon and external Google `adb`).
pub struct AdbTrackDevicesWatcher {
    devices: Arc<Mutex<Vec<UsbAdbDevice>>>,
    seq: Arc<AtomicU64>,
    changed_cv: Arc<(Mutex<u64>, Condvar)>,
    stopped: Arc<AtomicBool>,
    active_shutdown: Arc<Mutex<Option<HostSocket>>>,
    worker: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl AdbTrackDevicesWatcher {
    /// Starts a background `host:track-devices` watcher against `uds_path` (preferred) / `addr`.
    pub fn start(
        uds_path: Option<PathBuf>,
        addr: SocketAddr,
        auth: Option<AdbSessionAuth>,
        use_long_format: bool,
        on_update: Option<Arc<dyn Fn(&[UsbAdbDevice]) + Send + Sync>>,
    ) -> Self {
        let devices = Arc::new(Mutex::new(Vec::new()));
        let seq = Arc::new(AtomicU64::new(0));
        let changed_cv = Arc::new((Mutex::new(0u64), Condvar::new()));
        let stopped = Arc::new(AtomicBool::new(false));
        let active_shutdown: Arc<Mutex<Option<HostSocket>>> = Arc::new(Mutex::new(None));

        let t_devices = Arc::clone(&devices);
        let t_seq = Arc::clone(&seq);
        let t_cv = Arc::clone(&changed_cv);
        let t_stopped = Arc::clone(&stopped);
        let t_shutdown = Arc::clone(&active_shutdown);

        let track_cmd = if use_long_format {
            "host:track-devices-l"
        } else {
            "host:track-devices"
        };

        let handle = std::thread::Builder::new()
            .name("adb-track-devices".into())
            .spawn(move || {
                let mut backoff_ms = 50u64;
                while !t_stopped.load(Ordering::SeqCst) {
                    let conn = connect_preferred_adb_host(
                        uds_path.as_deref(),
                        addr,
                        Duration::from_secs(2),
                        auth.as_ref(),
                        "omni-track-watcher",
                        false,
                    );
                    let Ok((mut sock, _via_uds)) = conn else {
                        sleep_interruptible(&t_stopped, Duration::from_millis(backoff_ms));
                        backoff_ms = (backoff_ms * 2).min(1000);
                        continue;
                    };

                    if let Ok(clone_for_stop) = sock.try_clone() {
                        *t_shutdown
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner) =
                            Some(clone_for_stop);
                    }
                    let _ = sock.set_write_timeout(Some(Duration::from_secs(2)));
                    let _ = sock.set_read_timeout(Some(Duration::from_secs(2)));

                    let ok = send_host_cmd(&mut sock, track_cmd).is_ok()
                        && read_host_status(&mut sock).is_ok();
                    if !ok {
                        // Some older Google adb versions don't support `host:track-devices-l`;
                        // retry plain `host:track-devices` next iteration or backoff cleanly.
                        *t_shutdown
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
                        sleep_interruptible(&t_stopped, Duration::from_millis(backoff_ms));
                        backoff_ms = (backoff_ms * 2).min(1000);
                        continue;
                    }

                    // Connected and streaming! Use short read timeout on frame byte 0 so `stop()` wakes cleanly,
                    // then switch to a 5s timeout for the rest of the frame to prevent partial-read desync.
                    backoff_ms = 50;

                    while !t_stopped.load(Ordering::SeqCst) {
                        let _ = sock.set_read_timeout(Some(Duration::from_millis(250)));
                        let mut len_hex = [0u8; 4];
                        match sock.read(&mut len_hex[0..1]) {
                            Ok(0) => break,
                            Ok(_) => {}
                            Err(e)
                                if matches!(
                                    e.kind(),
                                    io::ErrorKind::WouldBlock
                                        | io::ErrorKind::TimedOut
                                        | io::ErrorKind::Interrupted
                                ) =>
                            {
                                continue;
                            }
                            Err(_) => break,
                        }
                        let _ = sock.set_read_timeout(Some(Duration::from_secs(5)));
                        if sock.read_exact(&mut len_hex[1..4]).is_err() {
                            break;
                        }
                        let Ok(len_str) = std::str::from_utf8(&len_hex) else {
                            break;
                        };
                        let Ok(len) = usize::from_str_radix(len_str, 16) else {
                            break;
                        };
                        if len > 8 * 1024 * 1024 {
                            break;
                        }
                        let mut buf = vec![0u8; len];
                        if len > 0 && sock.read_exact(&mut buf).is_err() {
                            break;
                        }
                        let payload = String::from_utf8_lossy(&buf).to_string();
                        let parsed = parse_all_devices_l(&payload);
                        *t_devices
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner) =
                            parsed.clone();
                        let next_seq = t_seq.fetch_add(1, Ordering::SeqCst) + 1;
                        {
                            let mut g = t_cv
                                .0
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            *g = next_seq;
                            t_cv.1.notify_all();
                        }
                        if let Some(cb) = &on_update {
                            cb(&parsed);
                        }
                    }

                    *t_shutdown
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
                }
            })
            .ok();

        Self {
            devices,
            seq,
            changed_cv,
            stopped,
            active_shutdown,
            worker: Mutex::new(handle),
        }
    }

    /// Returns the latest pushed device list snapshot (zero I/O, zero polling).
    #[must_use]
    pub fn snapshot(&self) -> Vec<UsbAdbDevice> {
        self.devices
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Monotonic update sequence number incremented on every `track-devices` push.
    #[must_use]
    pub fn update_seq(&self) -> u64 {
        self.seq.load(Ordering::SeqCst)
    }

    /// Blocks up to `timeout` waiting for `update_seq() > since_seq`, returning the new
    /// `(seq, devices)` snapshot if an update arrived.
    pub fn wait_for_update(
        &self,
        since_seq: u64,
        timeout: Duration,
    ) -> Option<(u64, Vec<UsbAdbDevice>)> {
        let deadline = Instant::now() + timeout;
        let mut g = self
            .changed_cv
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        while *g <= since_seq && !self.stopped.load(Ordering::SeqCst) {
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                return None;
            }
            let (next_g, _) = self
                .changed_cv
                .1
                .wait_timeout(g, rem)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            g = next_g;
        }
        let cur_seq = *g;
        drop(g);
        if cur_seq > since_seq {
            Some((cur_seq, self.snapshot()))
        } else {
            None
        }
    }

    /// Stops the background watcher and shuts down its persistent socket immediately.
    pub fn stop(&self) {
        if self.stopped.swap(true, Ordering::SeqCst) {
            return;
        }
        if let Some(s) = self
            .active_shutdown
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            let _ = s.shutdown(Shutdown::Both);
        }
        self.changed_cv.1.notify_all();
        if let Ok(mut guard) = self.worker.lock() {
            if let Some(jh) = guard.take() {
                let _ = jh.join();
            }
        }
    }
}

impl Drop for AdbTrackDevicesWatcher {
    fn drop(&mut self) {
        self.stop();
    }
}

fn sleep_interruptible(stopped: &AtomicBool, dur: Duration) {
    let deadline = Instant::now() + dur;
    while !stopped.load(Ordering::SeqCst) && Instant::now() < deadline {
        let rem = deadline.saturating_duration_since(Instant::now());
        std::thread::sleep(rem.min(Duration::from_millis(25)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::{
        AudioStatus, ControlClient, ControlListener, CMD_PING, CMD_SET_AUDIO_CONFIG, CMD_STOP,
        CTRL_MAGIC, REPLY_AUDIO_STATUS, REPLY_PONG,
    };
    use std::net::TcpListener;
    use std::sync::mpsc;

    fn read_host_req(sock: &mut TcpStream) -> io::Result<String> {
        let mut lbuf = [0u8; 4];
        sock.read_exact(&mut lbuf)?;
        let len = usize::from_str_radix(std::str::from_utf8(&lbuf).unwrap(), 16).unwrap();
        let mut data = vec![0u8; len];
        sock.read_exact(&mut data)?;
        Ok(String::from_utf8(data).unwrap())
    }

    fn write_host_payload(sock: &mut TcpStream, body: &[u8]) {
        sock.write_all(b"OKAY").unwrap();
        sock.write_all(format!("{:04x}", body.len()).as_bytes())
            .unwrap();
        sock.write_all(body).unwrap();
        sock.flush().unwrap();
    }

    #[test]
    fn mock_5037_usb_discovery_sync_shell_tcpip_and_duplex_control() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let test_payload: Vec<u8> = (0..20480).map(|i| ((i * 7 + 11) & 0xFF) as u8).collect();
        let expected_push = test_payload.clone();

        let (srv_tx, srv_rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut pushed_bytes = Vec::new();
            let mut saw_tcpip = false;
            let mut saw_audio_cfg = false;
            let mut saw_stop = false;

            loop {
                let (mut s, _) = match listener.accept() {
                    Ok(v) => v,
                    Err(_) => break,
                };
                let req = match read_host_req(&mut s) {
                    Ok(r) => r,
                    Err(_) => break,
                };
                if req == "host:devices-l" {
                    let list = b"USB123456 device usb:1-1.2 product:crosshatch model:Pixel_3_XL transport_id:1\n\
                                 192.0.2.40:5555 device product:felix model:Pixel_Fold transport_id:2\n\
                                 USB999999 unauthorized usb:1-1.3 transport_id:3\n";
                    write_host_payload(&mut s, list);
                    continue;
                }
                if req == "host:transport:USB123456" {
                    s.write_all(b"OKAY").unwrap();
                    let svc = read_host_req(&mut s).unwrap();
                    if svc == "shell:getprop ro.product.model" {
                        s.write_all(b"OKAY").unwrap();
                        s.write_all(b"Pixel 3 XL\n").unwrap();
                        let _ = s.shutdown(Shutdown::Both);
                    } else if svc == "tcpip:5555" {
                        s.write_all(b"OKAY").unwrap();
                        s.write_all(b"restarting in TCP mode port: 5555\n").unwrap();
                        saw_tcpip = true;
                        let _ = s.shutdown(Shutdown::Both);
                    } else if svc == "sync:" {
                        s.write_all(b"OKAY").unwrap();
                        let mut buf = Vec::new();
                        let mut tmp = [0u8; 8192];
                        while let Ok(n) = s.read(&mut tmp) {
                            if n == 0 {
                                break;
                            }
                            buf.extend_from_slice(&tmp[..n]);
                            if buf.starts_with(b"SEND") {
                                if let Some(pos) = buf.windows(4).position(|w| w == b"DONE") {
                                    // Parse SEND + DATA chunks
                                    let mut p = 4usize;
                                    let slen = u32::from_le_bytes(buf[p..p + 4].try_into().unwrap()) as usize;
                                    p += 4 + slen;
                                    while p < pos {
                                        assert_eq!(&buf[p..p + 4], b"DATA");
                                        let dlen = u32::from_le_bytes(buf[p + 4..p + 8].try_into().unwrap()) as usize;
                                        p += 8;
                                        pushed_bytes.extend_from_slice(&buf[p..p + dlen]);
                                        p += dlen;
                                    }
                                    s.write_all(b"OKAY\0\0\0\0").unwrap();
                                    s.flush().unwrap();
                                    break;
                                }
                            } else if buf.starts_with(b"LIST") && buf.len() >= 8 {
                                let name = b"usb_ok.bin";
                                let mut rep = Vec::new();
                                rep.extend_from_slice(b"DENT");
                                rep.extend_from_slice(&0x81A4u32.to_le_bytes());
                                rep.extend_from_slice(&12u32.to_le_bytes());
                                rep.extend_from_slice(&1700000000u32.to_le_bytes());
                                rep.extend_from_slice(&(name.len() as u32).to_le_bytes());
                                rep.extend_from_slice(name);
                                rep.extend_from_slice(b"DONE\0\0\0\0");
                                s.write_all(&rep).unwrap();
                                break;
                            } else if buf.starts_with(b"RECV") && buf.len() >= 8 {
                                let body = b"usb_pull_ok";
                                let mut rep = Vec::new();
                                rep.extend_from_slice(b"DATA");
                                rep.extend_from_slice(&(body.len() as u32).to_le_bytes());
                                rep.extend_from_slice(body);
                                rep.extend_from_slice(b"DONE\0\0\0\0");
                                s.write_all(&rep).unwrap();
                                break;
                            }
                        }
                    } else if svc == "localabstract:udpmirror_usb_test" {
                        s.write_all(b"OKAY").unwrap();
                        s.write_all(b"UDPA").unwrap();
                        // Send initial UDPE status proactively (tests full-duplex non-deadlock)
                        let mut udpe = Vec::with_capacity(20);
                        udpe.extend_from_slice(&REPLY_AUDIO_STATUS.to_be_bytes());
                        let w0: u32 = 1 | (2 << 8) | (1 << 16) | (2 << 24);
                        let w1: u32 = 0 | (2 << 8) | (35 << 16);
                        udpe.extend_from_slice(&w0.to_be_bytes());
                        udpe.extend_from_slice(&w1.to_be_bytes());
                        udpe.extend_from_slice(&3u32.to_be_bytes());
                        udpe.extend_from_slice(&0u32.to_be_bytes());
                        s.write_all(&udpe).unwrap();
                        s.flush().unwrap();

                        let mut cbuf = [0u8; 24];
                        while s.read_exact(&mut cbuf).is_ok() {
                            let magic = u32::from_be_bytes(cbuf[0..4].try_into().unwrap());
                            let seq = i32::from_be_bytes(cbuf[4..8].try_into().unwrap());
                            let cmd = i32::from_be_bytes(cbuf[8..12].try_into().unwrap());
                            assert_eq!(magic, CTRL_MAGIC);
                            if cmd == CMD_PING {
                                s.write_all(&REPLY_PONG.to_be_bytes()).unwrap();
                                s.write_all(&seq.to_be_bytes()).unwrap();
                                s.flush().unwrap();
                            } else if cmd == CMD_SET_AUDIO_CONFIG {
                                saw_audio_cfg = true;
                            } else if cmd == CMD_STOP {
                                saw_stop = true;
                                break;
                            }
                        }
                        break;
                    }
                }
            }
            let _ = srv_tx.send((pushed_bytes, saw_tcpip, saw_audio_cfg, saw_stop));
        });

        let devs = list_usb_devices_at(addr, false).unwrap();
        assert_eq!(devs.len(), 2); // TCP 192.0.2.40:5555 filtered out
        assert_eq!(devs[0].serial, "USB123456");
        assert!(devs[0].is_ready());
        assert_eq!(devs[0].model, "Pixel 3 XL");
        assert_eq!(devs[1].serial, "USB999999");
        assert!(!devs[1].is_ready());

        let client = AdbHostClient::with_addr(addr, "USB123456", false);
        let model = client
            .exec_shell("getprop ro.product.model", Duration::from_secs(2))
            .unwrap();
        assert_eq!(model.trim(), "Pixel 3 XL");

        client
            .push_file_sync(&test_payload, "/data/local/tmp/test.jar", 0o644)
            .unwrap();
        let files = client.list_dir_sync("/sdcard/Download").unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].name, "usb_ok.bin");
        let pulled = client.pull_file_sync("/sdcard/Download/usb_ok.bin").unwrap();
        assert_eq!(pulled, b"usb_pull_ok");

        let tcpip_out = client.enable_tcpip_5555().unwrap();
        assert!(tcpip_out.contains("5555"));

        struct CL {
            pong_tx: mpsc::Sender<i32>,
            aud_tx: mpsc::Sender<AudioStatus>,
        }
        impl ControlListener for CL {
            fn on_clipboard(&self, _text: String) {}
            fn on_pong(&self, seq: i32) {
                let _ = self.pong_tx.send(seq);
            }
            fn on_disconnected(&self) {}
            fn on_audio_status(&self, status: AudioStatus) {
                let _ = self.aud_tx.send(status);
            }
        }
        let (pong_tx, pong_rx) = mpsc::channel();
        let (aud_tx, aud_rx) = mpsc::channel();
        let stream = client
            .open_localabstract_with_retry("udpmirror_usb_test", Duration::from_secs(2))
            .unwrap();
        let cc = ControlClient::start(
            stream,
            Some(Arc::new(CL { pong_tx, aud_tx })),
        );
        let aud = aud_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(aud.media_mode, 1);
        assert_eq!(aud.call_mode, 2);
        assert!(aud.in_call);
        assert_eq!(aud.mic_uplink_state, 2);
        assert_eq!(aud.capture_backend, 2);
        assert_eq!(aud.sync_delay_ms, 35);
        assert_eq!(aud.source_rotation, 3);

        let pseq = cc.send_ping();
        assert_eq!(pong_rx.recv_timeout(Duration::from_secs(2)).unwrap(), pseq);
        cc.send_audio_config(1, 2, 35, true, true, true, false, false);
        std::thread::sleep(Duration::from_millis(50));
        cc.send_stop_and_close();

        let (pushed, saw_tcpip, saw_audio_cfg, saw_stop) =
            srv_rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(pushed, expected_push);
        assert!(saw_tcpip && saw_audio_cfg && saw_stop);
    }

    #[test]
    fn mock_5037_wireless_connect_and_ipv6_list() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        std::thread::spawn(move || {
            for _ in 0..2 {
                let Ok((mut s, _)) = listener.accept() else { break };
                let Ok(req) = read_host_req(&mut s) else { break };
                if req == "host:connect:[2001:db8::1]:40523" {
                    write_host_payload(&mut s, b"connected to [2001:db8::1]:40523");
                } else if req == "host:devices-l" {
                    let list = b"USB111 device usb:1-1 product:blueline model:Pixel_3 transport_id:1\n\
                                 [2001:db8::1]:40523 device product:crosshatch model:Pixel_3_XL transport_id:2\n\
                                 adb-TEST99-xyz._adb-tls-connect._tcp device model:Pixel_Fold transport_id:3\n";
                    write_host_payload(&mut s, list);
                }
            }
        });

        let msg = adb_host_connect_at(addr, "[2001:db8::1]:40523", false).unwrap();
        assert!(msg.contains("connected"));

        let wireless = list_adb_host_wireless_devices_at(addr, false).unwrap();
        assert_eq!(wireless.len(), 2);
        assert_eq!(wireless[0].serial, "[2001:db8::1]:40523");
        assert_eq!(wireless[1].serial, "adb-TEST99-xyz._adb-tls-connect._tcp");
    }

    #[test]
    fn usb_direct_iface_detection_and_tcp_buffer_tuning() {
        let candidates = vec![
            ("lo0", Ipv4Addr::new(127, 0, 0, 1)),
            ("en0", Ipv4Addr::new(192, 168, 1, 55)),
            ("en0", Ipv4Addr::new(169, 254, 1, 2)),
            ("utun4", Ipv4Addr::new(172, 20, 99, 1)),
            ("usb0", Ipv4Addr::new(192, 168, 42, 129)),
            ("rndis0", Ipv4Addr::new(192, 168, 42, 130)),
            ("ncm0", Ipv4Addr::new(169, 254, 10, 2)),
            ("en5", Ipv4Addr::new(172, 20, 10, 2)),
            ("en6", Ipv4Addr::new(169, 254, 77, 88)),
            ("enx021122334455", Ipv4Addr::new(10, 42, 0, 1)),
            ("usb0", Ipv4Addr::new(192, 168, 42, 129)), // duplicate dedup
        ];
        let detected = select_usb_direct_iface_ips_from(&candidates);
        assert_eq!(
            detected,
            vec![
                "192.168.42.129".to_string(),
                "192.168.42.130".to_string(),
                "169.254.10.2".to_string(),
                "172.20.10.2".to_string(),
                "169.254.77.88".to_string(),
                "10.42.0.1".to_string(),
            ]
        );
        let _ = detect_usb_direct_iface_ips();

        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let a = l.local_addr().unwrap();
        let c = TcpStream::connect(a).unwrap();
        let (_s, _) = l.accept().unwrap();
        tune_adb_tcp_socket(&c);
        assert_eq!(c.nodelay().unwrap(), true);
        let sref = socket2::SockRef::from(&c);
        assert!(sref.recv_buffer_size().unwrap() >= 512 * 1024);
        assert!(sref.send_buffer_size().unwrap() >= 512 * 1024);
    }

    #[cfg(unix)]
    #[test]
    fn uds_connect_rejects_symlink_and_unsafe_permissions() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        use std::os::unix::net::UnixListener;

        let base = crate::adb_filter::private_runtime_temp_dir().join(format!(
            "omni-uds-sec-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        std::fs::set_permissions(&base, std::fs::Permissions::from_mode(0o700)).unwrap();

        let real_sock = base.join("real.sock");
        let _listener = UnixListener::bind(&real_sock).unwrap();
        std::fs::set_permissions(&real_sock, std::fs::Permissions::from_mode(0o600)).unwrap();

        // Valid 0o600 socket owned by current user succeeds.
        assert!(connect_uds_adb_secure(&real_sock, Duration::from_millis(200)).is_ok());

        // Symlink to socket MUST be rejected!
        let evil_link = base.join("evil.sock");
        symlink(&real_sock, &evil_link).unwrap();
        let err_sym = connect_uds_adb_secure(&evil_link, Duration::from_millis(200)).unwrap_err();
        assert_eq!(err_sym.kind(), io::ErrorKind::PermissionDenied);

        // Group/world-accessible socket (0o644) MUST be rejected!
        std::fs::set_permissions(&real_sock, std::fs::Permissions::from_mode(0o644)).unwrap();
        let err_perm = connect_uds_adb_secure(&real_sock, Duration::from_millis(200)).unwrap_err();
        assert_eq!(err_perm.kind(), io::ErrorKind::PermissionDenied);

        // Restore 0o600 on socket, loosen parent dir to 0o755 -> MUST be rejected!
        std::fs::set_permissions(&real_sock, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::set_permissions(&base, std::fs::Permissions::from_mode(0o755)).unwrap();
        let err_parent =
            connect_uds_adb_secure(&real_sock, Duration::from_millis(200)).unwrap_err();
        assert_eq!(err_parent.kind(), io::ErrorKind::PermissionDenied);
        std::fs::set_permissions(&base, std::fs::Permissions::from_mode(0o700)).unwrap();

        drop(_listener);
        let _ = std::fs::remove_dir_all(&base);
    }
}
