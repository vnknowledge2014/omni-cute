use crate::adb_crypto::AdbCrypto;
use std::collections::{HashMap, VecDeque};
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const A_SYNC: u32 = 0x434e_5953;
pub const A_CNXN: u32 = 0x4e58_4e43;
pub const A_OPEN: u32 = 0x4e45_504f;
pub const A_OKAY: u32 = 0x5941_4b4f;
pub const A_CLSE: u32 = 0x4553_4c43;
pub const A_WRTE: u32 = 0x4554_5257;
pub const A_AUTH: u32 = 0x4854_5541;

pub const AUTH_TOKEN: u32 = 1;
pub const AUTH_SIGNATURE: u32 = 2;
pub const AUTH_RSAPUBLICKEY: u32 = 3;

pub const CONNECT_VERSION: u32 = 0x0100_0000;
pub const DEFAULT_MAXDATA: usize = 256 * 1024;
const SYNC_CHUNK_MAX: usize = 16 * 1024;

#[derive(Debug, Clone)]
pub struct RemoteFile {
    pub name: String,
    pub mode: u32,
    pub size: u32,
    pub mtime: u32,
    pub is_dir: bool,
}

struct AdbPacket {
    cmd: u32,
    arg0: u32,
    arg1: u32,
    data: Vec<u8>,
}

struct StreamFlow {
    remote_id: u32,
    open_done: bool,
    can_write: bool,
    closed: bool,
}

struct RxQueue {
    chunks: VecDeque<Vec<u8>>,
    eof: bool,
    cur: Option<Vec<u8>>,
    cur_off: usize,
}

pub struct AdbStream {
    local_id: u32,
    max_payload: usize,
    flow: Mutex<StreamFlow>,
    flow_cv: Condvar,
    rx: Mutex<RxQueue>,
    rx_cv: Condvar,
    client_closed: Arc<AtomicBool>,
    tx_sock: Arc<Mutex<TcpStream>>,
    streams: Arc<Mutex<HashMap<u32, Arc<AdbStream>>>>,
}

impl AdbStream {
    fn on_okay(&self, remote_stream_id: u32) {
        let mut f = self.flow.lock().unwrap();
        f.remote_id = remote_stream_id;
        f.open_done = true;
        f.can_write = true;
        self.flow_cv.notify_all();
    }

    fn on_write_received(&self, payload: Vec<u8>) {
        if payload.is_empty() {
            return;
        }
        let f = self.flow.lock().unwrap();
        if f.closed {
            return;
        }
        drop(f);
        let mut q = self.rx.lock().unwrap();
        if !q.eof {
            q.chunks.push_back(payload);
            self.rx_cv.notify_all();
        }
    }

    fn on_remote_closed(&self) {
        {
            let mut f = self.flow.lock().unwrap();
            f.closed = true;
            f.open_done = true;
            self.flow_cv.notify_all();
        }
        {
            let mut q = self.rx.lock().unwrap();
            q.eof = true;
            self.rx_cv.notify_all();
        }
    }

    fn wait_for_open(&self, timeout: Duration) -> io::Result<bool> {
        let deadline = Instant::now() + timeout;
        let mut f = self.flow.lock().unwrap();
        while !f.open_done && !f.closed && !self.client_closed.load(Ordering::SeqCst) {
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "ADB stream open timeout"));
            }
            let res = self.flow_cv.wait_timeout(f, rem).unwrap();
            f = res.0;
        }
        Ok(!f.closed && f.remote_id != 0 && !self.client_closed.load(Ordering::SeqCst))
    }

    pub fn write_all(&self, buf: &[u8]) -> io::Result<()> {
        let mut pos = 0usize;
        while pos < buf.len() {
            let rid = {
                let mut f = self.flow.lock().unwrap();
                while !f.can_write && !f.closed && !self.client_closed.load(Ordering::SeqCst) {
                    let res = self.flow_cv.wait_timeout(f, Duration::from_millis(250)).unwrap();
                    f = res.0;
                }
                if f.closed || self.client_closed.load(Ordering::SeqCst) || f.remote_id == 0 {
                    return Err(io::Error::new(io::ErrorKind::BrokenPipe, "ADB stream closed during write"));
                }
                f.can_write = false;
                f.remote_id
            };
            let take = self.max_payload.min(buf.len() - pos);
            send_packet_locked(&self.tx_sock, A_WRTE, self.local_id, rid, &buf[pos..pos + take])?;
            pos += take;
        }
        Ok(())
    }

    pub fn read_bytes(&self, dst: &mut [u8]) -> io::Result<usize> {
        self.read_bytes_inner(dst, None)
    }

    pub fn read_bytes_timeout(&self, dst: &mut [u8], deadline: Instant) -> io::Result<usize> {
        self.read_bytes_inner(dst, Some(deadline))
    }

    fn read_bytes_inner(&self, dst: &mut [u8], deadline: Option<Instant>) -> io::Result<usize> {
        if dst.is_empty() {
            return Ok(0);
        }
        let mut q = self.rx.lock().unwrap();
        loop {
            let exhausted = match &q.cur {
                Some(c) => q.cur_off >= c.len(),
                None => true,
            };
            if !exhausted {
                break;
            }
            if let Some(next) = q.chunks.pop_front() {
                q.cur = Some(next);
                q.cur_off = 0;
                break;
            }
            if q.eof || self.client_closed.load(Ordering::SeqCst) {
                return Ok(0);
            }
            let wait_for = match deadline {
                Some(dl) => {
                    let rem = dl.saturating_duration_since(Instant::now());
                    if rem.is_zero() {
                        return Err(io::Error::new(
                            io::ErrorKind::TimedOut,
                            "ADB stream read timeout",
                        ));
                    }
                    rem.min(Duration::from_millis(250))
                }
                None => Duration::from_millis(400),
            };
            let res = self.rx_cv.wait_timeout(q, wait_for).unwrap();
            q = res.0;
        }
        let cur = q.cur.as_ref().unwrap();
        let avail = cur.len() - q.cur_off;
        let take = avail.min(dst.len());
        dst[..take].copy_from_slice(&cur[q.cur_off..q.cur_off + take]);
        q.cur_off += take;
        Ok(take)
    }

    pub fn read_exact(&self, mut dst: &mut [u8]) -> io::Result<()> {
        while !dst.is_empty() {
            let n = self.read_bytes(dst)?;
            if n == 0 {
                return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "ADB stream EOF"));
            }
            dst = &mut dst[n..];
        }
        Ok(())
    }

    pub fn read_exact_timeout(&self, mut dst: &mut [u8], deadline: Instant) -> io::Result<()> {
        while !dst.is_empty() {
            let n = self.read_bytes_timeout(dst, deadline)?;
            if n == 0 {
                return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "ADB stream EOF"));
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

    pub fn read_be_u32_timeout(&self, timeout: Duration) -> io::Result<u32> {
        let mut b = [0u8; 4];
        self.read_exact_timeout(&mut b, Instant::now() + timeout)?;
        Ok(u32::from_be_bytes(b))
    }

    pub fn close(&self) {
        let (send_close, rid) = {
            let mut f = self.flow.lock().unwrap();
            let sc = !f.closed;
            f.closed = true;
            f.open_done = true;
            let r = f.remote_id;
            self.flow_cv.notify_all();
            (sc, r)
        };
        {
            let mut q = self.rx.lock().unwrap();
            q.eof = true;
            self.rx_cv.notify_all();
        }
        self.streams.lock().unwrap().remove(&self.local_id);
        if send_close && rid != 0 && !self.client_closed.load(Ordering::SeqCst) {
            let _ = send_packet_locked(&self.tx_sock, A_CLSE, self.local_id, rid, &[]);
        }
    }
}

impl Drop for AdbStream {
    fn drop(&mut self) {
        self.close();
    }
}

pub struct AdbTcpClient {
    tx_sock: Arc<Mutex<TcpStream>>,
    next_local_id: AtomicU32,
    streams: Arc<Mutex<HashMap<u32, Arc<AdbStream>>>>,
    closed: Arc<AtomicBool>,
    max_payload: usize,
    pub device_banner: String,
}

impl AdbTcpClient {
    pub fn connect(
        host: &str,
        port: u16,
        crypto: &AdbCrypto,
        auth_timeout: Duration,
        on_waiting_auth: Option<&dyn Fn()>,
    ) -> Result<Self, String> {
        let addr_str = crate::discovery::format_host_port(host, port);
        let addr = crate::discovery::resolve_socket_addr(host, port)
            .ok_or_else(|| format!("Invalid ADB address {addr_str}"))?;
        let sock = TcpStream::connect_timeout(&addr, Duration::from_secs(5))
            .map_err(|e| format!("TCP connect {addr_str} failed: {e}"))?;
        Self::connect_stream(sock, crypto, auth_timeout, on_waiting_auth)
    }

    pub fn connect_stream(
        sock: TcpStream,
        crypto: &AdbCrypto,
        auth_timeout: Duration,
        on_waiting_auth: Option<&dyn Fn()>,
    ) -> Result<Self, String> {
        crate::adb_usb::tune_adb_tcp_socket(&sock);
        let _ = sock.set_read_timeout(Some(auth_timeout));
        let _ = sock.set_write_timeout(Some(Duration::from_secs(10)));

        let mut rx_sock = sock.try_clone().map_err(|e| format!("Socket clone failed: {e}"))?;
        let mut tx_raw = sock;
        write_packet_raw(&mut tx_raw, A_CNXN, CONNECT_VERSION, DEFAULT_MAXDATA as u32, b"host::\0")
            .map_err(|e| format!("Send CNXN failed: {e}"))?;

        let mut sent_pubkey = false;
        let (max_payload, banner) = loop {
            let pkt = read_packet_raw(&mut rx_sock).map_err(|e| format!("ADB handshake failed: {e}"))?;
            if pkt.cmd == A_CNXN {
                let max_p = (pkt.arg1 as usize).clamp(4096, DEFAULT_MAXDATA);
                let banner = String::from_utf8_lossy(&pkt.data).to_string();
                break (max_p, banner);
            } else if pkt.cmd == A_AUTH && pkt.arg0 == AUTH_TOKEN {
                if !sent_pubkey {
                    sent_pubkey = true;
                    let sig = crypto.sign_token(&pkt.data)?;
                    write_packet_raw(&mut tx_raw, A_AUTH, AUTH_SIGNATURE, 0, &sig)
                        .map_err(|e| format!("Send AUTH_SIGNATURE failed: {e}"))?;
                } else {
                    if let Some(cb) = on_waiting_auth {
                        cb();
                    }
                    let pub_payload = crypto
                        .encode_adb_public_key_payload("pixel-mirror")
                        .map_err(|e| format!("Encode ADB pubkey failed: {e}"))?;
                    write_packet_raw(&mut tx_raw, A_AUTH, AUTH_RSAPUBLICKEY, 0, &pub_payload)
                        .map_err(|e| format!("Send AUTH_RSAPUBLICKEY failed: {e}"))?;
                }
            } else {
                return Err(format!("Unexpected ADB handshake cmd: 0x{:08x}", pkt.cmd));
            }
        };

        let _ = rx_sock.set_read_timeout(None);
        let closed = Arc::new(AtomicBool::new(false));
        let streams: Arc<Mutex<HashMap<u32, Arc<AdbStream>>>> = Arc::new(Mutex::new(HashMap::new()));
        let tx_sock = Arc::new(Mutex::new(tx_raw));

        let rx_closed = Arc::clone(&closed);
        let rx_streams = Arc::clone(&streams);
        let rx_tx_sock = Arc::clone(&tx_sock);
        std::thread::Builder::new()
            .name("adb-rx".into())
            .spawn(move || {
                while !rx_closed.load(Ordering::SeqCst) {
                    let pkt = match read_packet_raw(&mut rx_sock) {
                        Ok(p) => p,
                        Err(_) => break,
                    };
                    let lid = pkt.arg1;
                    let stream = rx_streams.lock().unwrap().get(&lid).cloned();
                    match pkt.cmd {
                        A_OKAY => {
                            if let Some(s) = stream {
                                s.on_okay(pkt.arg0);
                            }
                        }
                        A_WRTE => {
                            if let Some(s) = stream {
                                s.on_write_received(pkt.data);
                                let _ = send_packet_locked(&rx_tx_sock, A_OKAY, lid, pkt.arg0, &[]);
                            }
                        }
                        A_CLSE => {
                            if let Some(s) = stream {
                                rx_streams.lock().unwrap().remove(&lid);
                                s.on_remote_closed();
                                let _ = send_packet_locked(&rx_tx_sock, A_CLSE, lid, pkt.arg0, &[]);
                            }
                        }
                        _ => {}
                    }
                }
                rx_closed.store(true, Ordering::SeqCst);
                let all: Vec<Arc<AdbStream>> = rx_streams.lock().unwrap().drain().map(|(_, v)| v).collect();
                for s in all {
                    s.on_remote_closed();
                }
            })
            .ok();

        Ok(Self {
            tx_sock,
            next_local_id: AtomicU32::new(1),
            streams,
            closed,
            max_payload,
            device_banner: banner,
        })
    }

    pub fn open_stream(&self, destination: &str, timeout: Duration) -> io::Result<Arc<AdbStream>> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(io::Error::new(io::ErrorKind::NotConnected, "ADB client is closed"));
        }
        let lid = self.next_local_id.fetch_add(1, Ordering::SeqCst);
        let stream = Arc::new(AdbStream {
            local_id: lid,
            max_payload: self.max_payload,
            flow: Mutex::new(StreamFlow {
                remote_id: 0,
                open_done: false,
                can_write: false,
                closed: false,
            }),
            flow_cv: Condvar::new(),
            rx: Mutex::new(RxQueue {
                chunks: VecDeque::new(),
                eof: false,
                cur: None,
                cur_off: 0,
            }),
            rx_cv: Condvar::new(),
            client_closed: Arc::clone(&self.closed),
            tx_sock: Arc::clone(&self.tx_sock),
            streams: Arc::clone(&self.streams),
        });
        self.streams.lock().unwrap().insert(lid, Arc::clone(&stream));
        let mut dest = destination.as_bytes().to_vec();
        dest.push(0);
        if let Err(e) = send_packet_locked(&self.tx_sock, A_OPEN, lid, 0, &dest) {
            self.streams.lock().unwrap().remove(&lid);
            stream.close();
            return Err(e);
        }
        match stream.wait_for_open(timeout) {
            Ok(true) => Ok(stream),
            Ok(false) => {
                self.streams.lock().unwrap().remove(&lid);
                stream.close();
                Err(io::Error::new(io::ErrorKind::ConnectionRefused, format!("Stream rejected: {destination}")))
            }
            Err(e) => {
                self.streams.lock().unwrap().remove(&lid);
                stream.close();
                Err(e)
            }
        }
    }

    pub fn exec_shell(&self, command: &str, timeout: Duration) -> io::Result<String> {
        let stream = self.open_stream(&format!("shell:{command}"), timeout)?;
        stream_exec_shell_tcp_timeout(&stream, timeout)
    }

    pub fn open_localabstract_with_retry(&self, socket_name: &str, timeout: Duration) -> io::Result<Arc<AdbStream>> {
        let deadline = Instant::now() + timeout;
        let dest = format!("localabstract:{socket_name}");
        while Instant::now() < deadline && !self.closed.load(Ordering::SeqCst) {
            let rem = deadline.saturating_duration_since(Instant::now());
            let attempt = rem.min(Duration::from_millis(1200));
            if let Ok(stream) = self.open_stream(&dest, attempt) {
                match stream.read_be_u32_timeout(attempt) {
                    Ok(0x5544_5041) => return Ok(stream), // "UDPA"
                    _ => stream.close(),
                }
            }
            std::thread::sleep(Duration::from_millis(90));
        }
        Err(io::Error::new(
            io::ErrorKind::TimedOut,
            format!("Timeout waiting for {dest} UDPA handshake"),
        ))
    }

    pub fn open_localabstract_raw_with_retry(&self, socket_name: &str, timeout: Duration) -> io::Result<Arc<AdbStream>> {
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
            format!("Timeout waiting for {dest}"),
        ))
    }

    pub fn push_file_sync(&self, data: &[u8], remote_path: &str, unix_mode: u32) -> io::Result<()> {
        let stream = crate::adb_usb::AdbByteStream::Tcp(self.open_stream("sync:", Duration::from_secs(6))?);
        stream_sync_push(&stream, data, remote_path, unix_mode)
    }

    pub fn pull_file_sync(&self, remote_path: &str) -> io::Result<Vec<u8>> {
        let mut out = Vec::new();
        self.pull_file_sync_to(remote_path, &mut out)?;
        Ok(out)
    }

    pub fn pull_file_sync_to(&self, remote_path: &str, dst: &mut dyn Write) -> io::Result<()> {
        let stream = crate::adb_usb::AdbByteStream::Tcp(self.open_stream("sync:", Duration::from_secs(6))?);
        stream_sync_pull_to(&stream, remote_path, dst)
    }

    pub fn list_dir_sync(&self, remote_dir: &str) -> io::Result<Vec<RemoteFile>> {
        let stream = crate::adb_usb::AdbByteStream::Tcp(self.open_stream("sync:", Duration::from_secs(6))?);
        stream_sync_list_dir(&stream, remote_dir)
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
        if self.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        let all: Vec<Arc<AdbStream>> = self.streams.lock().unwrap().drain().map(|(_, v)| v).collect();
        for s in all {
            s.on_remote_closed();
        }
        if let Ok(sock) = self.tx_sock.lock() {
            let _ = sock.shutdown(std::net::Shutdown::Both);
        }
    }
}

impl Drop for AdbTcpClient {
    fn drop(&mut self) {
        self.close();
    }
}

pub(crate) fn stream_exec_shell_tcp_timeout(stream: &AdbStream, timeout: Duration) -> io::Result<String> {
    let deadline = Instant::now() + timeout;
    let mut out = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        match stream.read_bytes_timeout(&mut buf, deadline) {
            Ok(0) => break,
            Ok(n) => out.extend_from_slice(&buf[..n]),
            Err(e) if e.kind() == io::ErrorKind::TimedOut => {
                stream.close();
                return Err(e);
            }
            Err(e) => {
                stream.close();
                return Err(e);
            }
        }
    }
    stream.close();
    Ok(String::from_utf8_lossy(&out).to_string())
}

pub(crate) fn stream_exec_shell(stream: &crate::adb_usb::AdbByteStream) -> io::Result<String> {
    let mut out = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let n = stream.read_bytes(&mut buf)?;
        if n == 0 {
            break;
        }
        out.extend_from_slice(&buf[..n]);
    }
    stream.close();
    Ok(String::from_utf8_lossy(&out).to_string())
}

pub(crate) fn stream_sync_push(
    stream: &crate::adb_usb::AdbByteStream,
    data: &[u8],
    remote_path: &str,
    unix_mode: u32,
) -> io::Result<()> {
    let spec = format!("{remote_path},{unix_mode}");
    let mut send_hdr = Vec::with_capacity(8 + spec.len());
    send_hdr.extend_from_slice(b"SEND");
    send_hdr.extend_from_slice(&(spec.len() as u32).to_le_bytes());
    send_hdr.extend_from_slice(spec.as_bytes());
    stream.write_all(&send_hdr)?;

    let mut pos = 0usize;
    let mut pkt = Vec::with_capacity(8 + SYNC_CHUNK_MAX);
    while pos < data.len() {
        let chunk = SYNC_CHUNK_MAX.min(data.len() - pos);
        pkt.clear();
        pkt.extend_from_slice(b"DATA");
        pkt.extend_from_slice(&(chunk as u32).to_le_bytes());
        pkt.extend_from_slice(&data[pos..pos + chunk]);
        stream.write_all(&pkt)?;
        pos += chunk;
    }

    let mtime = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as u32)
        .unwrap_or(0);
    let mut done_pkt = [0u8; 8];
    done_pkt[0..4].copy_from_slice(b"DONE");
    done_pkt[4..8].copy_from_slice(&mtime.to_le_bytes());
    stream.write_all(&done_pkt)?;

    let mut resp = [0u8; 8];
    stream.read_exact(&mut resp)?;
    let tag = &resp[0..4];
    if tag == b"FAIL" {
        let msg_len = u32::from_le_bytes(resp[4..8].try_into().unwrap()).min(1024) as usize;
        let mut msg = vec![0u8; msg_len];
        if msg_len > 0 {
            stream.read_exact(&mut msg)?;
        }
        stream.close();
        return Err(io::Error::new(
            io::ErrorKind::Other,
            format!("ADB sync FAIL: {}", String::from_utf8_lossy(&msg)),
        ));
    }
    if tag != b"OKAY" {
        stream.close();
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("ADB sync unexpected tag: {:?}", String::from_utf8_lossy(tag)),
        ));
    }
    let _ = stream.write_all(b"QUIT\0\0\0\0");
    stream.close();
    Ok(())
}

pub(crate) fn stream_sync_pull_to(
    stream: &crate::adb_usb::AdbByteStream,
    remote_path: &str,
    dst: &mut dyn Write,
) -> io::Result<()> {
    let path_bytes = remote_path.as_bytes();
    let mut req = Vec::with_capacity(8 + path_bytes.len());
    req.extend_from_slice(b"RECV");
    req.extend_from_slice(&(path_bytes.len() as u32).to_le_bytes());
    req.extend_from_slice(path_bytes);
    stream.write_all(&req)?;

    let mut hdr = [0u8; 8];
    let mut buf = [0u8; 16384];
    loop {
        stream.read_exact(&mut hdr)?;
        let tag = &hdr[0..4];
        let val = u32::from_le_bytes(hdr[4..8].try_into().unwrap()) as usize;
        if tag == b"DATA" {
            if val > 4 * 1024 * 1024 {
                stream.close();
                return Err(io::Error::new(io::ErrorKind::InvalidData, format!("ADB pull bad chunk {val}")));
            }
            let mut rem = val;
            while rem > 0 {
                let take = buf.len().min(rem);
                let n = stream.read_bytes(&mut buf[..take])?;
                if n == 0 {
                    stream.close();
                    return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "ADB pull EOF during DATA"));
                }
                dst.write_all(&buf[..n])?;
                rem -= n;
            }
        } else if tag == b"DONE" {
            dst.flush()?;
            break;
        } else if tag == b"FAIL" {
            let msg_len = val.min(1024);
            let mut msg = vec![0u8; msg_len];
            if msg_len > 0 {
                stream.read_exact(&mut msg)?;
            }
            stream.close();
            return Err(io::Error::new(
                io::ErrorKind::Other,
                format!("ADB pull FAIL: {}", String::from_utf8_lossy(&msg)),
            ));
        } else {
            stream.close();
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("ADB pull unexpected tag: {:?}", String::from_utf8_lossy(tag)),
            ));
        }
    }
    let _ = stream.write_all(b"QUIT\0\0\0\0");
    stream.close();
    Ok(())
}

pub(crate) fn stream_sync_list_dir(
    stream: &crate::adb_usb::AdbByteStream,
    remote_dir: &str,
) -> io::Result<Vec<RemoteFile>> {
    let dir_bytes = remote_dir.as_bytes();
    let mut req = Vec::with_capacity(8 + dir_bytes.len());
    req.extend_from_slice(b"LIST");
    req.extend_from_slice(&(dir_bytes.len() as u32).to_le_bytes());
    req.extend_from_slice(dir_bytes);
    stream.write_all(&req)?;

    let mut files = Vec::new();
    let mut tag = [0u8; 4];
    let mut dent = [0u8; 16];
    loop {
        stream.read_exact(&mut tag)?;
        if &tag == b"DENT" {
            stream.read_exact(&mut dent)?;
            let mode = u32::from_le_bytes(dent[0..4].try_into().unwrap());
            let size = u32::from_le_bytes(dent[4..8].try_into().unwrap());
            let mtime = u32::from_le_bytes(dent[8..12].try_into().unwrap());
            let name_len = u32::from_le_bytes(dent[12..16].try_into().unwrap()) as usize;
            if name_len > 4096 {
                stream.close();
                return Err(io::Error::new(io::ErrorKind::InvalidData, format!("Bad DENT name len {name_len}")));
            }
            let mut nb = vec![0u8; name_len];
            if name_len > 0 {
                stream.read_exact(&mut nb)?;
            }
            let name = String::from_utf8_lossy(&nb).to_string();
            if !name.is_empty() && name != "." && name != ".." {
                files.push(RemoteFile {
                    name,
                    mode,
                    size,
                    mtime,
                    is_dir: (mode & 0xF000) == 0x4000,
                });
            }
        } else if &tag == b"DONE" {
            break;
        } else if &tag == b"FAIL" {
            let mut lb = [0u8; 4];
            stream.read_exact(&mut lb)?;
            let mlen = u32::from_le_bytes(lb).min(1024) as usize;
            let mut msg = vec![0u8; mlen];
            if mlen > 0 {
                stream.read_exact(&mut msg)?;
            }
            stream.close();
            return Err(io::Error::new(
                io::ErrorKind::Other,
                format!("ADB LIST FAIL: {}", String::from_utf8_lossy(&msg)),
            ));
        } else {
            stream.close();
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("ADB LIST unexpected tag: {:?}", String::from_utf8_lossy(&tag)),
            ));
        }
    }
    let _ = stream.write_all(b"QUIT\0\0\0\0");
    stream.close();

    files.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| b.mtime.cmp(&a.mtime))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(files)
}

fn send_packet_locked(
    tx_sock: &Mutex<TcpStream>,
    cmd: u32,
    arg0: u32,
    arg1: u32,
    data: &[u8],
) -> io::Result<()> {
    let mut guard = tx_sock.lock().unwrap();
    write_packet_raw(&mut *guard, cmd, arg0, arg1, data)
}

fn write_packet_raw(sock: &mut TcpStream, cmd: u32, arg0: u32, arg1: u32, data: &[u8]) -> io::Result<()> {
    let sum: u32 = data.iter().fold(0u32, |acc, &b| acc.wrapping_add(b as u32));
    let mut hdr = [0u8; 24];
    hdr[0..4].copy_from_slice(&cmd.to_le_bytes());
    hdr[4..8].copy_from_slice(&arg0.to_le_bytes());
    hdr[8..12].copy_from_slice(&arg1.to_le_bytes());
    hdr[12..16].copy_from_slice(&(data.len() as u32).to_le_bytes());
    hdr[16..20].copy_from_slice(&sum.to_le_bytes());
    hdr[20..24].copy_from_slice(&(!cmd).to_le_bytes());
    sock.write_all(&hdr)?;
    if !data.is_empty() {
        sock.write_all(data)?;
    }
    sock.flush()?;
    Ok(())
}

fn read_packet_raw(sock: &mut TcpStream) -> io::Result<AdbPacket> {
    let mut hdr = [0u8; 24];
    sock.read_exact(&mut hdr)?;
    let cmd = u32::from_le_bytes(hdr[0..4].try_into().unwrap());
    let arg0 = u32::from_le_bytes(hdr[4..8].try_into().unwrap());
    let arg1 = u32::from_le_bytes(hdr[8..12].try_into().unwrap());
    let len = u32::from_le_bytes(hdr[12..16].try_into().unwrap()) as usize;
    let magic = u32::from_le_bytes(hdr[20..24].try_into().unwrap());
    if magic != !cmd {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Bad ADB packet magic for cmd=0x{cmd:08x}"),
        ));
    }
    if len > 4 * 1024 * 1024 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, format!("Payload too big: {len}")));
    }
    let mut data = vec![0u8; len];
    if len > 0 {
        sock.read_exact(&mut data)?;
    }
    Ok(AdbPacket { cmd, arg0, arg1, data })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::{ControlClient, ControlListener, CMD_GET_CLIPBOARD, CMD_PING, CMD_STOP, CTRL_MAGIC, REPLY_CLIPBOARD, REPLY_PONG};
    use std::net::TcpListener;
    use std::sync::mpsc;

    fn write_sync_tag(dst: &mut Vec<u8>, tag: &[u8; 4], val: u32) {
        dst.extend_from_slice(tag);
        dst.extend_from_slice(&val.to_le_bytes());
    }

    #[test]
    fn mock_adbd_auth_sync_send_recv_list_and_control() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let test_jar: Vec<u8> = (0..18432).map(|i| ((i * 13 + 5) & 0xFF) as u8).collect();
        let (done_tx, done_rx) = mpsc::channel();
        let expected_jar = test_jar.clone();

        std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let p0 = read_packet_raw(&mut s).unwrap();
            assert_eq!(p0.cmd, A_CNXN);
            let token: Vec<u8> = (10u8..30u8).collect();
            write_packet_raw(&mut s, A_AUTH, AUTH_TOKEN, 0, &token).unwrap();
            let p1 = read_packet_raw(&mut s).unwrap();
            assert_eq!(p1.cmd, A_AUTH);
            assert_eq!(p1.arg0, AUTH_SIGNATURE);
            write_packet_raw(&mut s, A_AUTH, AUTH_TOKEN, 0, &token).unwrap();
            let p2 = read_packet_raw(&mut s).unwrap();
            assert_eq!(p2.cmd, A_AUTH);
            assert_eq!(p2.arg0, AUTH_RSAPUBLICKEY);
            write_packet_raw(&mut s, A_CNXN, CONNECT_VERSION, 65536, b"device::ro.product.model=Pixel_3_XL;\0").unwrap();

            let mut sync_buf = Vec::new();
            let mut recv_jar = Vec::new();
            let mut sent_jar_ok = false;
            let mut saw_stop = false;
            let mut sync_cid = 0u32;
            let mut ctrl_cid = 0u32;
            let mut ctrl_buf = Vec::new();

            while let Ok(pkt) = read_packet_raw(&mut s) {
                match pkt.cmd {
                    A_OPEN => {
                        let dest = String::from_utf8_lossy(&pkt.data).trim_end_matches('\0').to_string();
                        if dest == "sync:" {
                            sync_cid = pkt.arg0;
                            sync_buf.clear();
                            write_packet_raw(&mut s, A_OKAY, 100, sync_cid, &[]).unwrap();
                        } else if dest.starts_with("localabstract:") {
                            ctrl_cid = pkt.arg0;
                            write_packet_raw(&mut s, A_OKAY, 200, ctrl_cid, &[]).unwrap();
                            write_packet_raw(&mut s, A_WRTE, 200, ctrl_cid, b"UDPA").unwrap();
                        }
                    }
                    A_WRTE if pkt.arg1 == 100 => {
                        write_packet_raw(&mut s, A_OKAY, 100, sync_cid, &[]).unwrap();
                        sync_buf.extend_from_slice(&pkt.data);
                        let mut pos = 0usize;
                        let mut tmp_data = Vec::new();
                        let mut got_done = false;
                        let mut got_quit = false;
                        let mut got_list = false;
                        let mut got_recv = false;
                        while pos + 8 <= sync_buf.len() {
                            let tag = &sync_buf[pos..pos + 4];
                            let val = u32::from_le_bytes(sync_buf[pos + 4..pos + 8].try_into().unwrap()) as usize;
                            pos += 8;
                            if tag == b"SEND" || tag == b"DATA" {
                                if pos + val > sync_buf.len() {
                                    break;
                                }
                                if tag == b"DATA" {
                                    tmp_data.extend_from_slice(&sync_buf[pos..pos + val]);
                                }
                                pos += val;
                            } else if tag == b"LIST" {
                                if pos + val > sync_buf.len() {
                                    break;
                                }
                                pos += val;
                                got_list = true;
                            } else if tag == b"RECV" {
                                if pos + val > sync_buf.len() {
                                    break;
                                }
                                pos += val;
                                got_recv = true;
                            } else if tag == b"DONE" {
                                got_done = true;
                            } else if tag == b"QUIT" {
                                got_quit = true;
                            }
                        }
                        if got_list {
                            let mut rep = Vec::new();
                            let name = b"hello.txt";
                            write_sync_tag(&mut rep, b"DENT", 0x81A4);
                            rep.extend_from_slice(&5u32.to_le_bytes());
                            rep.extend_from_slice(&1700000000u32.to_le_bytes());
                            rep.extend_from_slice(&(name.len() as u32).to_le_bytes());
                            rep.extend_from_slice(name);
                            write_sync_tag(&mut rep, b"DONE", 0);
                            write_packet_raw(&mut s, A_WRTE, 100, sync_cid, &rep).unwrap();
                            sync_buf.clear();
                        }
                        if got_recv {
                            let mut rep = Vec::new();
                            let body = b"rust_pull_ok";
                            write_sync_tag(&mut rep, b"DATA", body.len() as u32);
                            rep.extend_from_slice(body);
                            write_sync_tag(&mut rep, b"DONE", 0);
                            write_packet_raw(&mut s, A_WRTE, 100, sync_cid, &rep).unwrap();
                            sync_buf.clear();
                        }
                        if got_done && !sent_jar_ok && !tmp_data.is_empty() {
                            recv_jar = tmp_data;
                            sent_jar_ok = true;
                            write_packet_raw(&mut s, A_WRTE, 100, sync_cid, b"OKAY\0\0\0\0").unwrap();
                        }
                        if got_quit {
                            sync_buf.clear();
                            write_packet_raw(&mut s, A_CLSE, 100, sync_cid, &[]).unwrap();
                        }
                    }
                    A_WRTE if pkt.arg1 == 200 => {
                        write_packet_raw(&mut s, A_OKAY, 200, ctrl_cid, &[]).unwrap();
                        ctrl_buf.extend_from_slice(&pkt.data);
                        let mut off = 0usize;
                        while off + 24 <= ctrl_buf.len() {
                            let magic = u32::from_be_bytes(ctrl_buf[off..off + 4].try_into().unwrap());
                            let seq = i32::from_be_bytes(ctrl_buf[off + 4..off + 8].try_into().unwrap());
                            let cmd = i32::from_be_bytes(ctrl_buf[off + 8..off + 12].try_into().unwrap());
                            if magic != CTRL_MAGIC {
                                break;
                            }
                            if cmd == CMD_PING {
                                let mut rep = Vec::new();
                                rep.extend_from_slice(&REPLY_PONG.to_be_bytes());
                                rep.extend_from_slice(&seq.to_be_bytes());
                                write_packet_raw(&mut s, A_WRTE, 200, ctrl_cid, &rep).unwrap();
                            } else if cmd == CMD_GET_CLIPBOARD {
                                let txt = b"rust_clip_ok";
                                let mut rep = Vec::new();
                                rep.extend_from_slice(&REPLY_CLIPBOARD.to_be_bytes());
                                rep.extend_from_slice(&(txt.len() as i32).to_be_bytes());
                                rep.extend_from_slice(txt);
                                write_packet_raw(&mut s, A_WRTE, 200, ctrl_cid, &rep).unwrap();
                            } else if cmd == CMD_STOP {
                                saw_stop = true;
                            }
                            off += 24;
                        }
                        if off > 0 {
                            ctrl_buf.drain(..off);
                        }
                    }
                    _ => {}
                }
            }
            let _ = done_tx.send((recv_jar, saw_stop));
        });

        let crypto = AdbCrypto::generate_ephemeral().unwrap();
        let client = AdbTcpClient::connect("127.0.0.1", port, &crypto, Duration::from_secs(5), None).unwrap();
        client.push_file_sync(&test_jar, "/data/local/tmp/udp-mirror-server.jar", 0o644).unwrap();
        let entries = client.list_dir_sync("/sdcard/Download").unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "hello.txt");
        let pulled = client.pull_file_sync("/sdcard/Download/hello.txt").unwrap();
        assert_eq!(pulled, b"rust_pull_ok");

        struct CL {
            pong_tx: mpsc::Sender<i32>,
            clip_tx: mpsc::Sender<String>,
        }
        impl ControlListener for CL {
            fn on_clipboard(&self, text: String) {
                let _ = self.clip_tx.send(text);
            }
            fn on_pong(&self, seq: i32) {
                let _ = self.pong_tx.send(seq);
            }
            fn on_disconnected(&self) {}
        }

        let (pong_tx, pong_rx) = mpsc::channel();
        let (clip_tx, clip_rx) = mpsc::channel();
        let stream = client.open_localabstract_with_retry("udpmirror_test", Duration::from_secs(3)).unwrap();
        let cc = ControlClient::start(stream, Some(Arc::new(CL { pong_tx, clip_tx })));
        let seq = cc.send_ping();
        cc.send_get_clipboard();
        assert_eq!(pong_rx.recv_timeout(Duration::from_secs(3)).unwrap(), seq);
        assert_eq!(clip_rx.recv_timeout(Duration::from_secs(3)).unwrap(), "rust_clip_ok");
        cc.send_stop_and_close();
        client.close();

        let (got_jar, saw_stop) = done_rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(got_jar, expected_jar);
        assert!(saw_stop);
    }
}
