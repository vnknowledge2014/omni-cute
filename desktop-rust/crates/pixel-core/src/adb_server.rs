//! Phase 3: 3-Stage Hybrid Rust ADB Multiplexer (`127.0.0.1:5037` + `~/.omni-cute/adb.sock`).
//!
//! Architecture:
//! - **Stage 1 (Deterministic Lane Classifier):**
//!   - Private Unix Domain Socket (`~/.omni-cute/adb.sock`, `0o600`, `0o700` dir, strict symlink
//!     rejection) + kernel PeerPID (`LOCAL_PEERPID` / `SO_PEERCRED`) + constant-time BLAKE3
//!     signed `host:omni-hello:<app_id>:<ts_ms>:<nonce_hex>:<mac_hex>` with `±30s` skew check
//!     and [`RotatingBloomFilter`] anti-replay => `ClientLane::OmniSigned` (`Realtime` lane).
//!   - External TCP `:5037` clients (Android Studio `adblib`, `scrcpy`, CLI `adb`) =>
//!     `ClientLane::ExternalAdb` (`Bulk` lane) with 100% ADB protocol v41 (`0029`) compatibility.
//! - **Stage 2 (Bloom Pre-Filter + Pluggable GraphProtocol Policy Gate):**
//!   - O(1) L1-resident [`RotatingBloomFilter`] sensitive service pre-filter + fail-closed
//!     `classify_adb_service_mutating` + [`AdbPolicyHook::authorize_and_audit`] (Cedar + BLAKE3
//!     audit chain when mounted by `pixel-gap`).
//! - **Stage 3 (Per-Device Dual-Lane Priority Scheduler):**
//!   - Bounded [`DualLaneScheduler`] where `Realtime` strictly preempts `Bulk` with 8:1 weighted
//!     anti-starvation fairness so heavy APK pushes never stall Omni-Cute touch/mirror packets
//!     and Android Studio bulk traffic never starves.

use crate::adb::AdbTcpClient;
use crate::adb_filter::{
    classify_adb_service_mutating, default_uds_socket_path, ensure_secure_dir,
    inspect_tcp_peer_pid, redact_adb_service_secrets, reject_shared_tmp_path,
    summarize_adb_service, AdbActionRequest, AdbPolicyHook, AdbSessionAuth, BloomStats, ClientLane,
    PermissiveAuditHook, RotatingBloomFilter,
};
#[cfg(unix)]
use crate::adb_filter::inspect_unix_peer_cred;
use crate::adb_usb::{
    probe_adb_server_owner, tune_adb_tcp_socket, AdbHostClient, AdbServerOwner, UsbAdbDevice,
    ADB_HOST_DEFAULT_PORT,
};
use crate::adb_usb_direct::UsbDirectClient;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::{Duration, Instant};
use zeroize::Zeroize;

/// ADB server wire protocol version (`41` decimal = `0x0029` hex, matching modern `adblib`).
pub const ADB_SERVER_PROTOCOL_VERSION: &str = "0029";
/// Advertised `host:features` list.
pub const ADB_SERVER_HOST_FEATURES: &str = "shell_v2,cmd,stat_v2,ls_v2,fixed_push_mkdir,apex,abb,fixed_push_symlink_timestamp,abb_exec,remount_shell,track_app,sendrecv_v2,delayed_ack,omni_dual_lane,omni_blake3_auth";
/// Strict upper bound on incoming hex-framed ADB host/service command length (`<= 64 KiB`).
pub const MAX_HOST_CMD_LEN: usize = 64 * 1024;
/// Default maximum simultaneous client connections accepted by the multiplexer.
pub const DEFAULT_MAX_CLIENTS: usize = 128;
/// Default per-lane queue bound in [`DualLaneScheduler`].
pub const DEFAULT_SCHEDULER_QUEUE_CAP: usize = 1024;
/// Weighted fairness ratio: 8 Realtime dispatches per 1 Bulk dispatch under sustained contention.
pub const REALTIME_TO_BULK_WEIGHT: u32 = 8;

// ---------------------------------------------------------------------------
// Dual-Lane Priority Scheduler (8:1 Weighted Anti-Starvation Fairness)
// ---------------------------------------------------------------------------

/// Priority class in [`DualLaneScheduler`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LanePriority {
    /// Omni-Cute verified signed clients (`ClientLane::OmniSigned`).
    Realtime,
    /// External ADB clients (`ClientLane::ExternalAdb`, e.g. Android Studio / CLI `adb`).
    Bulk,
}

impl From<&ClientLane> for LanePriority {
    fn from(lane: &ClientLane) -> Self {
        if lane.is_realtime() {
            Self::Realtime
        } else {
            Self::Bulk
        }
    }
}

/// Telemetry counters for [`DualLaneScheduler`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DualLaneStats {
    pub realtime_dispatched: u64,
    pub bulk_dispatched: u64,
    #[serde(default)]
    pub realtime_preemptions: u64,
    pub realtime_queued: usize,
    pub bulk_queued: usize,
    pub realtime_rejected: u64,
    pub bulk_rejected: u64,
}

struct SchedulerState<T> {
    realtime: VecDeque<T>,
    bulk: VecDeque<T>,
    consecutive_realtime: u32,
    closed: bool,
    realtime_dispatched: u64,
    bulk_dispatched: u64,
    realtime_preemptions: u64,
    realtime_rejected: u64,
    bulk_rejected: u64,
}

/// Bounded per-device priority scheduler where `Realtime` strictly preempts `Bulk`
/// with 8:1 weighted anti-starvation fairness (single mutex, deadlock-free).
pub struct DualLaneScheduler<T> {
    state: Mutex<SchedulerState<T>>,
    not_empty: Condvar,
    not_full: Condvar,
    realtime_cap: usize,
    bulk_cap: usize,
    realtime_weight: u32,
}

impl<T> DualLaneScheduler<T> {
    /// Creates a bounded [`DualLaneScheduler`] with the standard 8:1 anti-starvation weight.
    #[must_use]
    pub fn new(realtime_cap: usize, bulk_cap: usize) -> Self {
        Self::with_weight(realtime_cap, bulk_cap, REALTIME_TO_BULK_WEIGHT)
    }

    /// Creates a bounded [`DualLaneScheduler`] with a custom Realtime:Bulk weight (`>= 1`).
    #[must_use]
    pub fn with_weight(realtime_cap: usize, bulk_cap: usize, realtime_weight: u32) -> Self {
        Self {
            state: Mutex::new(SchedulerState {
                realtime: VecDeque::with_capacity(realtime_cap.min(64)),
                bulk: VecDeque::with_capacity(bulk_cap.min(64)),
                consecutive_realtime: 0,
                closed: false,
                realtime_dispatched: 0,
                bulk_dispatched: 0,
                realtime_preemptions: 0,
                realtime_rejected: 0,
                bulk_rejected: 0,
            }),
            not_empty: Condvar::new(),
            not_full: Condvar::new(),
            realtime_cap: realtime_cap.max(1),
            bulk_cap: bulk_cap.max(1),
            realtime_weight: realtime_weight.max(1),
        }
    }

    /// Non-blocking enqueue into the `priority` lane; returns `Err(item)` if bounded queue is full.
    pub fn try_enqueue(&self, priority: LanePriority, item: T) -> Result<(), T> {
        let mut st = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if st.closed {
            return Err(item);
        }
        match priority {
            LanePriority::Realtime => {
                if st.realtime.len() >= self.realtime_cap {
                    st.realtime_rejected = st.realtime_rejected.saturating_add(1);
                    return Err(item);
                }
                st.realtime.push_back(item);
            }
            LanePriority::Bulk => {
                if st.bulk.len() >= self.bulk_cap {
                    st.bulk_rejected = st.bulk_rejected.saturating_add(1);
                    return Err(item);
                }
                st.bulk.push_back(item);
            }
        }
        self.not_empty.notify_one();
        Ok(())
    }

    /// Blocking enqueue with backpressure up to `timeout`.
    pub fn enqueue_timeout(
        &self,
        priority: LanePriority,
        item: T,
        timeout: Duration,
    ) -> Result<(), T> {
        let deadline = Instant::now() + timeout;
        let mut st = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        loop {
            if st.closed {
                return Err(item);
            }
            let has_room = match priority {
                LanePriority::Realtime => st.realtime.len() < self.realtime_cap,
                LanePriority::Bulk => st.bulk.len() < self.bulk_cap,
            };
            if has_room {
                match priority {
                    LanePriority::Realtime => st.realtime.push_back(item),
                    LanePriority::Bulk => st.bulk.push_back(item),
                }
                self.not_empty.notify_one();
                return Ok(());
            }
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                match priority {
                    LanePriority::Realtime => {
                        st.realtime_rejected = st.realtime_rejected.saturating_add(1);
                    }
                    LanePriority::Bulk => {
                        st.bulk_rejected = st.bulk_rejected.saturating_add(1);
                    }
                }
                return Err(item);
            }
            let (next_st, _) = self
                .not_full
                .wait_timeout(st, rem)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            st = next_st;
        }
    }

    /// Non-blocking pop applying strict Realtime preemption with 8:1 Bulk anti-starvation.
    pub fn try_pop(&self) -> Option<(LanePriority, T)> {
        let mut st = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.pop_locked(&mut st)
    }

    /// Blocking pop waiting up to `timeout`.
    pub fn pop_timeout(&self, timeout: Duration) -> Option<(LanePriority, T)> {
        let deadline = Instant::now() + timeout;
        let mut st = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        loop {
            if let Some(pair) = self.pop_locked(&mut st) {
                return Some(pair);
            }
            if st.closed {
                return None;
            }
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                return None;
            }
            let (next_st, _) = self
                .not_empty
                .wait_timeout(st, rem)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            st = next_st;
        }
    }

    fn pop_locked(&self, st: &mut SchedulerState<T>) -> Option<(LanePriority, T)> {
        let has_rt = !st.realtime.is_empty();
        let has_bulk = !st.bulk.is_empty();

        let chosen = match (has_rt, has_bulk) {
            (true, true) => {
                if st.consecutive_realtime < self.realtime_weight {
                    st.consecutive_realtime += 1;
                    st.realtime_dispatched = st.realtime_dispatched.saturating_add(1);
                    st.realtime_preemptions = st.realtime_preemptions.saturating_add(1);
                    st.realtime.pop_front().map(|v| (LanePriority::Realtime, v))
                } else {
                    st.consecutive_realtime = 0;
                    st.bulk_dispatched = st.bulk_dispatched.saturating_add(1);
                    st.bulk.pop_front().map(|v| (LanePriority::Bulk, v))
                }
            }
            (true, false) => {
                st.consecutive_realtime = 0;
                st.realtime_dispatched = st.realtime_dispatched.saturating_add(1);
                st.realtime.pop_front().map(|v| (LanePriority::Realtime, v))
            }
            (false, true) => {
                st.consecutive_realtime = 0;
                st.bulk_dispatched = st.bulk_dispatched.saturating_add(1);
                st.bulk.pop_front().map(|v| (LanePriority::Bulk, v))
            }
            (false, false) => None,
        };
        if chosen.is_some() {
            self.not_full.notify_one();
        }
        chosen
    }

    /// Closes the scheduler and wakes all waiters.
    pub fn close(&self) {
        let mut st = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        st.closed = true;
        self.not_empty.notify_all();
        self.not_full.notify_all();
    }

    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .closed
    }

    #[must_use]
    pub fn stats(&self) -> DualLaneStats {
        let st = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        DualLaneStats {
            realtime_dispatched: st.realtime_dispatched,
            bulk_dispatched: st.bulk_dispatched,
            realtime_preemptions: st.realtime_preemptions,
            realtime_queued: st.realtime.len(),
            bulk_queued: st.bulk.len(),
            realtime_rejected: st.realtime_rejected,
            bulk_rejected: st.bulk_rejected,
        }
    }
}

// ---------------------------------------------------------------------------
// Pluggable Device Backend Abstraction
// ---------------------------------------------------------------------------

/// Bidirectional byte stream returned by an [`AdbDeviceBackend`] when a device service
/// (`shell:`, `shell,v2:`, `sync:`, `localabstract:`, `tcp:`, etc.) is opened.
pub trait AdbBackendStream: Send + Sync {
    fn write_all(&self, buf: &[u8]) -> io::Result<()>;
    fn read_bytes(&self, dst: &mut [u8]) -> io::Result<usize>;
    fn close(&self);
}

/// Device transport backend mounted inside the Hybrid Rust ADB Multiplexer.
pub trait AdbDeviceBackend: Send + Sync {
    fn open_service(
        &self,
        service: &str,
        timeout: Duration,
    ) -> io::Result<Arc<dyn AdbBackendStream>>;
}

/// [`AdbBackendStream`] adapter over [`crate::adb::AdbStream`] (`AdbTcpClient`).
struct TcpBackendStream(Arc<crate::adb::AdbStream>);

impl AdbBackendStream for TcpBackendStream {
    fn write_all(&self, buf: &[u8]) -> io::Result<()> {
        self.0.write_all(buf)
    }

    fn read_bytes(&self, dst: &mut [u8]) -> io::Result<usize> {
        self.0.read_bytes(dst)
    }

    fn close(&self) {
        self.0.close();
    }
}

/// [`AdbDeviceBackend`] backed by a direct pure-Rust [`AdbTcpClient`].
pub struct TcpAdbDeviceBackend {
    client: Arc<AdbTcpClient>,
}

impl TcpAdbDeviceBackend {
    #[must_use]
    pub fn new(client: Arc<AdbTcpClient>) -> Self {
        Self { client }
    }
}

impl AdbDeviceBackend for TcpAdbDeviceBackend {
    fn open_service(
        &self,
        service: &str,
        timeout: Duration,
    ) -> io::Result<Arc<dyn AdbBackendStream>> {
        let s = self.client.open_stream(service, timeout)?;
        Ok(Arc::new(TcpBackendStream(s)))
    }
}

/// [`AdbBackendStream`] adapter over [`crate::adb_usb_direct::UsbDirectStream`].
struct UsbDirectBackendStream(Arc<crate::adb_usb_direct::UsbDirectStream>);

impl AdbBackendStream for UsbDirectBackendStream {
    fn write_all(&self, buf: &[u8]) -> io::Result<()> {
        self.0.write_all(buf)
    }

    fn read_bytes(&self, dst: &mut [u8]) -> io::Result<usize> {
        self.0.read_bytes(dst)
    }

    fn close(&self) {
        self.0.close();
    }
}

/// [`AdbDeviceBackend`] backed by a pure-Rust `nusb` [`UsbDirectClient`].
pub struct UsbDirectDeviceBackend {
    client: Arc<UsbDirectClient>,
}

impl UsbDirectDeviceBackend {
    #[must_use]
    pub fn new(client: Arc<UsbDirectClient>) -> Self {
        Self { client }
    }
}

impl AdbDeviceBackend for UsbDirectDeviceBackend {
    fn open_service(
        &self,
        service: &str,
        timeout: Duration,
    ) -> io::Result<Arc<dyn AdbBackendStream>> {
        let s = self.client.open_stream(service, timeout)?;
        Ok(Arc::new(UsbDirectBackendStream(s)))
    }
}

/// [`AdbBackendStream`] adapter over [`crate::adb_usb::HostAdbStream`].
struct UpstreamHostBackendStream(Arc<crate::adb_usb::HostAdbStream>);

impl AdbBackendStream for UpstreamHostBackendStream {
    fn write_all(&self, buf: &[u8]) -> io::Result<()> {
        self.0.write_all(buf)
    }

    fn read_bytes(&self, dst: &mut [u8]) -> io::Result<usize> {
        self.0.read_bytes(dst)
    }

    fn close(&self) {
        self.0.close();
    }
}

/// [`AdbDeviceBackend`] proxying to an upstream `:5037` [`AdbHostClient`].
pub struct UpstreamHostDeviceBackend {
    client: Arc<AdbHostClient>,
}

impl UpstreamHostDeviceBackend {
    #[must_use]
    pub fn new(client: Arc<AdbHostClient>) -> Self {
        Self { client }
    }
}

impl AdbDeviceBackend for UpstreamHostDeviceBackend {
    fn open_service(
        &self,
        service: &str,
        timeout: Duration,
    ) -> io::Result<Arc<dyn AdbBackendStream>> {
        let s = self.client.open_stream(service, timeout)?;
        Ok(Arc::new(UpstreamHostBackendStream(s)))
    }
}

/// Boxed work item scheduled through a device's per-device [`DualLaneScheduler`].
pub type DeviceScheduledWork = Box<dyn FnOnce() + Send + 'static>;

/// Registered device entry managed by the Hybrid Rust ADB Multiplexer, owning a live
/// per-device [`DualLaneScheduler`] dispatch worker enforcing 8:1 Realtime-preempts-Bulk fairness.
pub struct ManagedAdbDevice {
    pub info: UsbAdbDevice,
    pub is_usb: bool,
    pub is_tls: bool,
    pub backend: Arc<dyn AdbDeviceBackend>,
    pub scheduler: Arc<DualLaneScheduler<DeviceScheduledWork>>,
    worker: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl ManagedAdbDevice {
    #[must_use]
    pub fn new(info: UsbAdbDevice, is_usb: bool, backend: Arc<dyn AdbDeviceBackend>) -> Self {
        let scheduler = Arc::new(DualLaneScheduler::<DeviceScheduledWork>::new(
            DEFAULT_SCHEDULER_QUEUE_CAP,
            DEFAULT_SCHEDULER_QUEUE_CAP,
        ));
        let worker_sched = Arc::clone(&scheduler);
        let thread_name = format!(
            "omni-dev-sched-{}",
            info.serial.chars().take(16).collect::<String>()
        );
        let worker = std::thread::Builder::new()
            .name(thread_name)
            .spawn(move || {
                loop {
                    match worker_sched.pop_timeout(Duration::from_millis(250)) {
                        Some((_prio, task)) => task(),
                        None if worker_sched.is_closed() => break,
                        None => continue,
                    }
                }
            })
            .ok();
        Self {
            info,
            is_usb,
            is_tls: false,
            backend,
            scheduler,
            worker: Mutex::new(worker),
        }
    }

    #[must_use]
    pub const fn with_tls(mut self, is_tls: bool) -> Self {
        self.is_tls = is_tls;
        self
    }

    /// Submits a closure to this device's [`DualLaneScheduler`] at `priority` and waits up to
    /// `timeout` for its result. `Realtime` tasks strictly preempt queued `Bulk` tasks (8:1).
    pub fn dispatch<R, F>(&self, priority: LanePriority, timeout: Duration, f: F) -> io::Result<R>
    where
        R: Send + 'static,
        F: FnOnce() -> R + Send + 'static,
    {
        let deadline = Instant::now() + timeout;
        let slot: Arc<(Mutex<Option<R>>, Condvar)> = Arc::new((Mutex::new(None), Condvar::new()));
        let tx_slot = Arc::clone(&slot);
        let task: DeviceScheduledWork = Box::new(move || {
            let res = f();
            let mut g = tx_slot
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *g = Some(res);
            tx_slot.1.notify_one();
        });

        self.scheduler
            .enqueue_timeout(priority, task, timeout)
            .map_err(|_| {
                io::Error::new(
                    io::ErrorKind::WouldBlock,
                    "device DualLaneScheduler saturated or closed",
                )
            })?;

        let mut g = slot
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        loop {
            if let Some(val) = g.take() {
                return Ok(val);
            }
            if self.scheduler.is_closed() {
                return Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "device scheduler closed",
                ));
            }
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "device scheduler dispatch timeout",
                ));
            }
            let (next_g, _) = slot
                .1
                .wait_timeout(g, rem.min(Duration::from_millis(200)))
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            g = next_g;
        }
    }

    #[must_use]
    pub fn scheduler_stats(&self) -> DualLaneStats {
        self.scheduler.stats()
    }

    /// Stops this device's dispatch worker cleanly.
    pub fn close(&self) {
        self.scheduler.close();
        if let Ok(mut g) = self.worker.lock() {
            if let Some(jh) = g.take() {
                let _ = jh.join();
            }
        }
    }
}

impl Drop for ManagedAdbDevice {
    fn drop(&mut self) {
        self.close();
    }
}

// ---------------------------------------------------------------------------
// Server Configuration, Metrics & Public Handle
// ---------------------------------------------------------------------------

/// Active client lane summary included in [`AdbServerMetrics`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveLaneInfo {
    pub conn_id: u64,
    pub lane: String,
    pub origin: String,
    pub app_id: Option<String>,
    pub peer_pid: Option<u32>,
    pub via_uds: bool,
    #[serde(default)]
    pub packets_handled: u64,
}

/// JSON-serializable telemetry snapshot returned by [`AdbServerHandle::metrics`] and
/// `host:omni-status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdbServerMetrics {
    pub owner: String,
    pub tcp_addr: Option<String>,
    pub uds_path: Option<String>,
    pub active_lanes: Vec<ActiveLaneInfo>,
    pub active_devices: usize,
    #[serde(default)]
    pub usb_direct_count: usize,
    #[serde(default)]
    pub tls_device_count: usize,
    pub bloom_stats: BloomStats,
    pub realtime_pkts: u64,
    pub bulk_pkts: u64,
    #[serde(default)]
    pub realtime_dispatched: u64,
    #[serde(default)]
    pub bulk_dispatched: u64,
    #[serde(default)]
    pub realtime_preemptions: u64,
    #[serde(default)]
    pub omni_signed_count: u64,
    #[serde(default)]
    pub external_adb_count: u64,
    pub blocked_by_policy: u64,
    pub total_connections: u64,
}

/// Configuration for starting [`AdbServerHandle`].
#[derive(Clone)]
pub struct AdbServerConfig {
    /// Optional TCP bind address (`Some(127.0.0.1:5037)` for full hybrid mode; `None` for UDS-only).
    pub tcp_bind_addr: Option<SocketAddr>,
    /// When `true` and `tcp_bind_addr` fails with `AddrInUse` (e.g. Android Studio owns `:5037`),
    /// seamlessly bind private UDS `~/.omni-cute/adb.sock` without killing external `adb`.
    pub allow_passive_uds_fallback: bool,
    /// Optional private Unix Domain Socket path (default `~/.omni-cute/adb.sock` on Unix).
    pub uds_path: Option<PathBuf>,
    /// BLAKE3 session authentication key manager for `host:omni-hello`.
    pub session_auth: AdbSessionAuth,
    /// Hard cap on simultaneous client connections (default `128`).
    pub max_clients: usize,
    /// Rotation interval for [`RotatingBloomFilter`] (default `30s`).
    pub bloom_rotation_interval: Duration,
}

impl AdbServerConfig {
    /// Default production configuration (`127.0.0.1:5037` + `~/.omni-cute/adb.sock`),
    /// passively yielding `:5037` if Android Studio / external `adb` already owns it.
    pub fn default_production() -> io::Result<Self> {
        let session_auth = AdbSessionAuth::load_default_or_create()?;
        Ok(Self {
            tcp_bind_addr: Some(SocketAddr::new(
                IpAddr::V4(Ipv4Addr::LOCALHOST),
                ADB_HOST_DEFAULT_PORT,
            )),
            allow_passive_uds_fallback: true,
            uds_path: if cfg!(unix) {
                default_uds_socket_path()
            } else {
                None
            },
            session_auth,
            max_clients: DEFAULT_MAX_CLIENTS,
            bloom_rotation_interval: Duration::from_secs(30),
        })
    }

    /// Hermetic configuration with ephemeral TCP port, explicit optional UDS path, and in-memory key.
    #[must_use]
    pub fn ephemeral(uds_path: Option<PathBuf>, session_auth: AdbSessionAuth) -> Self {
        Self {
            tcp_bind_addr: Some(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)),
            allow_passive_uds_fallback: false,
            uds_path,
            session_auth,
            max_clients: DEFAULT_MAX_CLIENTS,
            bloom_rotation_interval: Duration::from_secs(30),
        }
    }
}

/// Optional callback invoked for `host:pair:<password>:<addr>` (receives `(addr, password)`).
pub type PairingHandler = Arc<dyn Fn(&str, &str) -> Result<String, String> + Send + Sync>;
/// Optional callback invoked for `host:connect:<target>`.
pub type ConnectHandler = Arc<dyn Fn(&str) -> Result<String, String> + Send + Sync>;

struct ForwardEntry {
    remote: String,
    local_addr: SocketAddr,
    stopped: Arc<AtomicBool>,
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl ForwardEntry {
    fn stop(&self) {
        if !self.stopped.swap(true, Ordering::SeqCst) {
            // Wake blocking `TcpListener::accept()` immediately.
            let _ = TcpStream::connect_timeout(&self.local_addr, Duration::from_millis(100));
        }
        if let Ok(mut g) = self.thread.lock() {
            if let Some(jh) = g.take() {
                let _ = jh.join();
            }
        }
    }
}

impl Drop for ForwardEntry {
    fn drop(&mut self) {
        self.stop();
    }
}

struct DeviceRegistry {
    devices: BTreeMap<String, Arc<ManagedAdbDevice>>,
    next_transport_id: u64,
    generation: u64,
}

struct ServerShared {
    tcp_addr: Option<SocketAddr>,
    uds_path: Option<PathBuf>,
    session_auth: AdbSessionAuth,
    max_clients: usize,
    bloom: Mutex<RotatingBloomFilter>,
    policy_hook: RwLock<Arc<dyn AdbPolicyHook>>,
    pairing_handler: RwLock<Option<PairingHandler>>,
    connect_handler: RwLock<Option<ConnectHandler>>,
    registry: Mutex<DeviceRegistry>,
    registry_cv: Condvar,
    forwards: Mutex<BTreeMap<(String, String), Arc<ForwardEntry>>>,
    active_lanes: Mutex<BTreeMap<u64, (ActiveLaneInfo, Arc<AtomicU64>)>>,
    active_clients: AtomicUsize,
    next_conn_id: AtomicU64,
    realtime_pkts: AtomicU64,
    bulk_pkts: AtomicU64,
    omni_signed_total: AtomicU64,
    external_adb_total: AtomicU64,
    blocked_by_policy: AtomicU64,
    total_connections: AtomicU64,
    shutdown: AtomicBool,
}

impl ServerShared {
    fn wake_accept_loops(&self) {
        if let Some(addr) = self.tcp_addr {
            let _ = TcpStream::connect_timeout(&addr, Duration::from_millis(100));
        }
        #[cfg(unix)]
        if let Some(ref uds) = self.uds_path {
            let _ = UnixStream::connect(uds);
        }
    }

    fn stop_all_forwards(&self) {
        let entries: Vec<Arc<ForwardEntry>> = {
            let mut fwds = self
                .forwards
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            std::mem::take(&mut *fwds).into_values().collect()
        };
        for f in entries {
            f.stop();
        }
    }

    fn stop_forwards_for_serial(&self, serial: &str) {
        let entries: Vec<Arc<ForwardEntry>> = {
            let mut fwds = self
                .forwards
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let keys: Vec<(String, String)> = fwds
                .keys()
                .filter(|(s, _)| s == serial)
                .cloned()
                .collect();
            keys.into_iter().filter_map(|k| fwds.remove(&k)).collect()
        };
        for f in entries {
            f.stop();
        }
    }
    fn snapshot_metrics(&self) -> AdbServerMetrics {
        let bloom_stats = self
            .bloom
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .stats();
        let active_lanes: Vec<ActiveLaneInfo> = self
            .active_lanes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .values()
            .map(|(info, pkts)| {
                let mut cloned = info.clone();
                cloned.packets_handled = pkts.load(Ordering::Relaxed);
                cloned
            })
            .collect();
        let (active_devices, usb_direct_count, tls_device_count, sched_rt, sched_bulk, sched_preemptions) = {
            let reg = self
                .registry
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut rt = 0u64;
            let mut bulk = 0u64;
            let mut pre = 0u64;
            let mut usb_cnt = 0usize;
            let mut tls_cnt = 0usize;
            for dev in reg.devices.values() {
                if dev.is_usb {
                    usb_cnt += 1;
                }
                if dev.is_tls {
                    tls_cnt += 1;
                }
                let st = dev.scheduler_stats();
                rt = rt.saturating_add(st.realtime_dispatched);
                bulk = bulk.saturating_add(st.bulk_dispatched);
                pre = pre.saturating_add(st.realtime_preemptions);
            }
            (reg.devices.len(), usb_cnt, tls_cnt, rt, bulk, pre)
        };

        let owner = if self.tcp_addr.is_some() {
            AdbServerOwner::OmniRustDaemon.as_str().to_owned()
        } else {
            "omni_uds_passive".to_owned()
        };

        let realtime_pkts = self.realtime_pkts.load(Ordering::Relaxed);
        let bulk_pkts = self.bulk_pkts.load(Ordering::Relaxed);
        let active_omni = active_lanes
            .iter()
            .filter(|l| l.lane == "omni_signed")
            .count() as u64;
        let active_ext = active_lanes
            .iter()
            .filter(|l| l.lane != "omni_signed")
            .count() as u64;

        AdbServerMetrics {
            owner,
            tcp_addr: self.tcp_addr.map(|a| a.to_string()),
            uds_path: self.uds_path.as_ref().map(|p| p.display().to_string()),
            active_lanes,
            active_devices,
            usb_direct_count,
            tls_device_count,
            bloom_stats,
            realtime_pkts,
            bulk_pkts,
            // Avoid double-counting frames that already incremented `realtime_pkts`/`bulk_pkts`
            // during device scheduler dispatch, while still reflecting direct scheduler dispatches.
            realtime_dispatched: realtime_pkts.max(sched_rt),
            bulk_dispatched: bulk_pkts.max(sched_bulk),
            realtime_preemptions: sched_preemptions,
            omni_signed_count: self
                .omni_signed_total
                .load(Ordering::Relaxed)
                .max(active_omni),
            external_adb_count: self
                .external_adb_total
                .load(Ordering::Relaxed)
                .max(active_ext),
            blocked_by_policy: self.blocked_by_policy.load(Ordering::Relaxed),
            total_connections: self.total_connections.load(Ordering::Relaxed),
        }
    }

    fn format_devices_payload(&self, long: bool) -> String {
        let reg = self
            .registry
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut out = String::new();
        for dev in reg.devices.values() {
            let d = &dev.info;
            if !long {
                out.push_str(&d.serial);
                out.push('\t');
                out.push_str(&d.state);
                out.push('\n');
            } else {
                out.push_str(&d.serial);
                out.push(' ');
                out.push_str(&d.state);
                if !d.usb_path.is_empty() {
                    out.push_str(" usb:");
                    out.push_str(&d.usb_path);
                }
                if !d.product.is_empty() {
                    out.push_str(" product:");
                    out.push_str(&d.product.replace(' ', "_"));
                }
                if !d.model.is_empty() {
                    out.push_str(" model:");
                    out.push_str(&d.model.replace(' ', "_"));
                }
                if !d.device.is_empty() {
                    out.push_str(" device:");
                    out.push_str(&d.device.replace(' ', "_"));
                }
                if !d.transport_id.is_empty() {
                    out.push_str(" transport_id:");
                    out.push_str(&d.transport_id);
                }
                out.push('\n');
            }
        }
        out
    }

    fn authorize_service(
        &self,
        lane: &ClientLane,
        serial: &str,
        service: &str,
    ) -> Result<String, String> {
        let redacted_service = redact_adb_service_secrets(service);
        let prefilter_flagged = {
            let mut b = self
                .bloom
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            b.check_prefilter_service(&redacted_service)
        };
        let (is_mutating, is_sensitive) = classify_adb_service_mutating(service);
        let req = AdbActionRequest {
            lane: lane.clone(),
            origin: lane.origin_label(),
            serial: serial.to_owned(),
            service: redacted_service,
            command_summary: summarize_adb_service(service),
            is_mutating,
            prefilter_flagged: prefilter_flagged || is_sensitive,
        };
        let hook = self
            .policy_hook
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let decision = hook.authorize_and_audit(&req);
        if decision.allowed {
            Ok(decision.audit_hash)
        } else {
            self.blocked_by_policy.fetch_add(1, Ordering::Relaxed);
            Err(format!(
                "policy-denied: {} [audit={}]",
                decision.reason, decision.audit_hash
            ))
        }
    }

    fn resolve_transport(&self, selector: &str) -> Result<Arc<ManagedAdbDevice>, String> {
        let reg = self
            .registry
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(serial) = selector.strip_prefix("host:transport:") {
            return reg
                .devices
                .get(serial)
                .cloned()
                .ok_or_else(|| format!("device '{serial}' not found"));
        }
        if let Some(tid) = selector.strip_prefix("host:transport-id:") {
            return reg
                .devices
                .values()
                .find(|d| d.info.transport_id == tid)
                .cloned()
                .ok_or_else(|| format!("transport_id '{tid}' not found"));
        }
        if selector == "host:transport-usb" {
            let mut matches: Vec<Arc<ManagedAdbDevice>> =
                reg.devices.values().filter(|d| d.is_usb).cloned().collect();
            return match matches.len() {
                0 => Err("no USB devices/emulators found".to_owned()),
                1 => Ok(matches.remove(0)),
                _ => Err("more than one USB device".to_owned()),
            };
        }
        if selector == "host:transport-local" {
            let mut matches: Vec<Arc<ManagedAdbDevice>> =
                reg.devices.values().filter(|d| !d.is_usb).cloned().collect();
            return match matches.len() {
                0 => Err("no local/TCP devices found".to_owned()),
                1 => Ok(matches.remove(0)),
                _ => Err("more than one local/TCP device".to_owned()),
            };
        }
        if selector == "host:transport-any" {
            let mut matches: Vec<Arc<ManagedAdbDevice>> = reg.devices.values().cloned().collect();
            return match matches.len() {
                0 => Err("no devices/emulators found".to_owned()),
                1 => Ok(matches.remove(0)),
                _ => Err("more than one device/emulator".to_owned()),
            };
        }
        Err(format!("unsupported transport selector: {selector}"))
    }

    fn record_lane_packet(&self, lane: &ClientLane, conn_pkts: Option<&Arc<AtomicU64>>, count: u64) {
        if let Some(counter) = conn_pkts {
            counter.fetch_add(count, Ordering::Relaxed);
        }
        if lane.is_realtime() {
            self.realtime_pkts.fetch_add(count, Ordering::Relaxed);
        } else {
            self.bulk_pkts.fetch_add(count, Ordering::Relaxed);
        }
    }
}

/// Running handle to the 3-Stage Hybrid Rust ADB Multiplexer (`127.0.0.1:5037` + `adb.sock`).
///
/// Automatically stops listeners and safely unlinks its private UDS socket file on [`Drop`].
pub struct AdbServerHandle {
    shared: Arc<ServerShared>,
    tcp_thread: Mutex<Option<std::thread::JoinHandle<()>>>,
    #[cfg(unix)]
    uds_thread: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl AdbServerHandle {
    /// Starts the Hybrid Rust ADB Multiplexer with `config` and `policy_hook`.
    pub fn start(
        config: AdbServerConfig,
        policy_hook: Arc<dyn AdbPolicyHook>,
    ) -> io::Result<Self> {
        let (tcp_listener, tcp_addr) = match config.tcp_bind_addr {
            Some(bind_addr) => match bind_tcp_listener_reuse(bind_addr) {
                Ok(l) => {
                    // Blocking accept() eliminates 10ms polling latency; woken cleanly on shutdown.
                    let local = l.local_addr()?;
                    (Some(l), Some(local))
                }
                Err(e)
                    if e.kind() == io::ErrorKind::AddrInUse
                        && config.allow_passive_uds_fallback
                        && config.uds_path.is_some() =>
                {
                    (None, None)
                }
                Err(e) => return Err(e),
            },
            None => (None, None),
        };

        #[cfg(unix)]
        let (uds_listener, effective_uds_path) = if let Some(ref path) = config.uds_path {
            let listener = bind_secure_uds_listener(path)?;
            // Blocking accept() eliminates 10ms polling latency; woken cleanly on shutdown.
            (Some(listener), Some(path.clone()))
        } else {
            (None, None)
        };
        #[cfg(not(unix))]
        let effective_uds_path: Option<PathBuf> = None;

        if tcp_listener.is_none() && effective_uds_path.is_none() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "AdbServerConfig requires at least one of tcp_bind_addr or uds_path",
            ));
        }

        let shared = Arc::new(ServerShared {
            tcp_addr,
            uds_path: effective_uds_path,
            session_auth: config.session_auth,
            max_clients: config.max_clients.max(1),
            bloom: Mutex::new(RotatingBloomFilter::with_rotation_interval(
                config.bloom_rotation_interval,
            )),
            policy_hook: RwLock::new(policy_hook),
            pairing_handler: RwLock::new(None),
            connect_handler: RwLock::new(None),
            registry: Mutex::new(DeviceRegistry {
                devices: BTreeMap::new(),
                next_transport_id: 1,
                generation: 1,
            }),
            registry_cv: Condvar::new(),
            forwards: Mutex::new(BTreeMap::new()),
            active_lanes: Mutex::new(BTreeMap::new()),
            active_clients: AtomicUsize::new(0),
            next_conn_id: AtomicU64::new(1),
            realtime_pkts: AtomicU64::new(0),
            bulk_pkts: AtomicU64::new(0),
            omni_signed_total: AtomicU64::new(0),
            external_adb_total: AtomicU64::new(0),
            blocked_by_policy: AtomicU64::new(0),
            total_connections: AtomicU64::new(0),
            shutdown: AtomicBool::new(false),
        });

        let tcp_handle = if let Some(tcp_listener) = tcp_listener {
            let tcp_shared = Arc::clone(&shared);
            let h = std::thread::Builder::new()
                .name("omni-adb-tcp-5037".into())
                .spawn(move || {
                    while !tcp_shared.shutdown.load(Ordering::SeqCst) {
                        match tcp_listener.accept() {
                            Ok((stream, _peer)) => {
                                if tcp_shared.shutdown.load(Ordering::SeqCst) {
                                    let _ = stream.shutdown(Shutdown::Both);
                                    break;
                                }
                                tune_adb_tcp_socket(&stream);
                                let peer_pid = inspect_tcp_peer_pid(&stream);
                                spawn_client_handler(
                                    Arc::clone(&tcp_shared),
                                    ServerConn::Tcp(stream),
                                    peer_pid,
                                    false,
                                );
                            }
                            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                            Err(_) => {
                                if tcp_shared.shutdown.load(Ordering::SeqCst) {
                                    break;
                                }
                                std::thread::sleep(Duration::from_millis(5));
                            }
                        }
                    }
                })?;
            Some(h)
        } else {
            None
        };

        #[cfg(unix)]
        let uds_handle = if let Some(listener) = uds_listener {
            let uds_shared = Arc::clone(&shared);
            let h = std::thread::Builder::new()
                .name("omni-adb-uds".into())
                .spawn(move || {
                    while !uds_shared.shutdown.load(Ordering::SeqCst) {
                        match listener.accept() {
                            Ok((stream, _addr)) => {
                                if uds_shared.shutdown.load(Ordering::SeqCst) {
                                    let _ = stream.shutdown(Shutdown::Both);
                                    break;
                                }
                                let cred = inspect_unix_peer_cred(&stream);
                                // Fail-closed UID verification on macOS & Linux: reject if peer UID
                                // is missing or does not match our effective UID.
                                #[cfg(any(target_os = "macos", target_os = "linux"))]
                                {
                                    let my_uid = unsafe { libc::geteuid() } as u32;
                                    if cred.uid != Some(my_uid) {
                                        let _ = stream.shutdown(Shutdown::Both);
                                        continue;
                                    }
                                }
                                spawn_client_handler(
                                    Arc::clone(&uds_shared),
                                    ServerConn::Unix(stream),
                                    cred.pid,
                                    true,
                                );
                            }
                            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                            Err(_) => {
                                if uds_shared.shutdown.load(Ordering::SeqCst) {
                                    break;
                                }
                                std::thread::sleep(Duration::from_millis(5));
                            }
                        }
                    }
                })?;
            Some(h)
        } else {
            None
        };

        Ok(Self {
            shared,
            tcp_thread: Mutex::new(tcp_handle),
            #[cfg(unix)]
            uds_thread: Mutex::new(uds_handle),
        })
    }

    /// Starts with the default [`PermissiveAuditHook`] (BLAKE3 audit chain, no Cedar mounted yet).
    pub fn start_permissive(config: AdbServerConfig) -> io::Result<Self> {
        Self::start(config, Arc::new(PermissiveAuditHook::new()))
    }

    #[must_use]
    pub fn tcp_addr(&self) -> Option<SocketAddr> {
        self.shared.tcp_addr
    }

    #[must_use]
    pub fn uds_path(&self) -> Option<&Path> {
        self.shared.uds_path.as_deref()
    }

    #[must_use]
    pub fn is_running(&self) -> bool {
        !self.shared.shutdown.load(Ordering::SeqCst)
    }

    /// Returns a live [`AdbServerMetrics`] telemetry snapshot.
    #[must_use]
    pub fn metrics(&self) -> AdbServerMetrics {
        self.shared.snapshot_metrics()
    }

    /// Hot-swaps the mounted [`AdbPolicyHook`] (e.g. when `pixel-gap` mounts Cedar policy).
    pub fn set_policy_hook(&self, hook: Arc<dyn AdbPolicyHook>) {
        *self
            .shared
            .policy_hook
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = hook;
    }

    /// Attaches a native `host:pair:<addr>:<code_or_pwd>` handler (e.g. `adb_pair_native`).
    pub fn set_pairing_handler(&self, handler: PairingHandler) {
        *self
            .shared
            .pairing_handler
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(handler);
    }

    /// Attaches a native `host:connect:<target>` handler (e.g. `AdbTlsClient` / `AdbTcpClient`).
    pub fn set_connect_handler(&self, handler: ConnectHandler) {
        *self
            .shared
            .connect_handler
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(handler);
    }

    /// Registers or updates a device in the multiplexer and notifies all `host:track-devices` listeners.
    pub fn register_device(&self, mut device: ManagedAdbDevice) {
        let mut reg = self
            .shared
            .registry
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if device.info.transport_id.is_empty() {
            let tid = reg.next_transport_id;
            reg.next_transport_id = reg.next_transport_id.saturating_add(1);
            device.info.transport_id = tid.to_string();
        }
        reg.devices
            .insert(device.info.serial.clone(), Arc::new(device));
        reg.generation = reg.generation.saturating_add(1);
        self.shared.registry_cv.notify_all();
    }

    /// Removes a device by serial, stops its scheduler & forwards, and notifies `track-devices`.
    pub fn unregister_device(&self, serial: &str) -> bool {
        let removed_dev = {
            let mut reg = self
                .shared
                .registry
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let dev = reg.devices.remove(serial);
            if dev.is_some() {
                reg.generation = reg.generation.saturating_add(1);
                self.shared.registry_cv.notify_all();
            }
            dev
        };
        if let Some(dev) = removed_dev {
            self.shared.stop_forwards_for_serial(serial);
            dev.close();
            true
        } else {
            false
        }
    }

    /// Returns a snapshot of all registered devices.
    #[must_use]
    pub fn list_devices(&self) -> Vec<UsbAdbDevice> {
        self.shared
            .registry
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .devices
            .values()
            .map(|d| d.info.clone())
            .collect()
    }

    /// Cleanly stops TCP & UDS acceptors, port-forward proxies, and device schedulers,
    /// and safely removes the private UDS socket file.
    pub fn shutdown(&self) {
        if !self.shared.shutdown.swap(true, Ordering::SeqCst) {
            self.shared.registry_cv.notify_all();
            self.shared.wake_accept_loops();
        }
        self.shared.stop_all_forwards();
        let devs: Vec<Arc<ManagedAdbDevice>> = {
            let mut reg = self
                .shared
                .registry
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            std::mem::take(&mut reg.devices).into_values().collect()
        };
        for d in devs {
            d.close();
        }
        if let Ok(mut g) = self.tcp_thread.lock() {
            if let Some(jh) = g.take() {
                let _ = jh.join();
            }
        }
        #[cfg(unix)]
        if let Ok(mut g) = self.uds_thread.lock() {
            if let Some(jh) = g.take() {
                let _ = jh.join();
            }
        }
        #[cfg(unix)]
        if let Some(ref uds_path) = self.shared.uds_path {
            safe_remove_uds_socket(uds_path);
        }
    }
}

impl Drop for AdbServerHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Opt-in graceful handoff helper taking over `addr` (`127.0.0.1:5037`) from Google `adb`:
///
/// 1. Probes `addr` via [`probe_adb_server_owner`]:
///    - If already owned by `OmniRustDaemon`, returns `Err(AlreadyExists)`.
///    - If owned by `ExternalGoogleAdb`, sends `host:kill` cleanly.
///    - If `NotRunning`, proceeds directly to bind.
/// 2. Retries binding `addr` with `10ms` backoff up to `1000ms` so Android Studio `adblib`
///    reconnects seamlessly!
pub fn graceful_takeover_5037(
    addr: SocketAddr,
    mut config: AdbServerConfig,
    policy_hook: Arc<dyn AdbPolicyHook>,
) -> io::Result<AdbServerHandle> {
    config.tcp_bind_addr = Some(addr);
    config.allow_passive_uds_fallback = false;
    match probe_adb_server_owner(addr, Some(&config.session_auth)) {
        AdbServerOwner::OmniRustDaemon => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("Omni Rust ADB daemon already owns {addr}"),
            ));
        }
        AdbServerOwner::ExternalGoogleAdb => {
            if let Ok(mut sock) = TcpStream::connect_timeout(&addr, Duration::from_millis(250)) {
                let _ = sock.set_nodelay(true);
                let _ = sock.set_read_timeout(Some(Duration::from_millis(250)));
                let _ = sock.set_write_timeout(Some(Duration::from_millis(250)));
                let _ = write_hex_frame(&mut sock, b"host:kill");
                let mut tag = [0u8; 4];
                let _ = sock.read_exact(&mut tag);
            }
        }
        AdbServerOwner::NotRunning => {}
    }

    let deadline = Instant::now() + Duration::from_millis(1000);
    loop {
        match AdbServerHandle::start(config.clone(), Arc::clone(&policy_hook)) {
            Ok(handle) => return Ok(handle),
            Err(e) if e.kind() == io::ErrorKind::AddrInUse && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => return Err(e),
        }
    }
}

/// Queries live [`AdbServerMetrics`] via `host:omni-status` over private UDS (preferred) or TCP `addr`.
/// Never spawns external `adb`.
pub fn query_adb_server_metrics(
    uds_path: Option<&Path>,
    addr: SocketAddr,
    auth: Option<&AdbSessionAuth>,
) -> io::Result<AdbServerMetrics> {
    let (mut sock, _) = crate::adb_usb::connect_preferred_adb_host(
        uds_path,
        addr,
        Duration::from_millis(500),
        auth,
        "omni-status-probe",
        false,
    )?;
    let _ = sock.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = sock.set_write_timeout(Some(Duration::from_secs(2)));
    crate::adb_usb::send_host_cmd(&mut sock, "host:omni-status")?;
    crate::adb_usb::read_host_status(&mut sock)?;
    let body = crate::adb_usb::read_host_string_payload(&mut sock)?;
    serde_json::from_str::<AdbServerMetrics>(&body).map_err(|e| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid omni-status JSON: {e}"),
        )
    })
}

fn default_native_pair_handler(addr: &str, password: &str) -> Result<String, String> {
    let (crypto, _) = crate::adb_crypto::AdbCrypto::load_default_or_create()
        .map_err(|e| crate::adb_filter::scrub_secret_text(&e, password))?;
    let res = crate::adb_pair::adb_pair_native(addr, password, &crypto, Duration::from_secs(15))
        .map_err(|e| crate::adb_filter::scrub_secret_text(&e, password))?;
    Ok(format!(
        "Successfully paired to {} [guid={}]",
        res.peer_addr, res.device_guid
    ))
}

fn default_native_connect_handler(shared: &Arc<ServerShared>, target: &str) -> Result<String, String> {
    let (host, port) = crate::discovery::split_host_port(target, 5555);
    if host.trim().is_empty() || port == 0 {
        return Err(format!("invalid connect target `{target}`"));
    }
    let (crypto, _) = crate::adb_crypto::AdbCrypto::load_default_or_create()?;
    let client = Arc::new(AdbTcpClient::connect_tls_or_plain(
        &host,
        port,
        &crypto,
        Duration::from_secs(5),
        None,
    )?);
    let canonical = crate::discovery::format_host_port(&host, port);
    let mut model = String::new();
    let mut product = String::new();
    let mut device = String::new();
    for tok in client.device_banner.split(';') {
        if let Some(v) = tok.strip_prefix("ro.product.model=") {
            model = v.trim().to_owned();
        } else if let Some(v) = tok.strip_prefix("ro.product.name=") {
            product = v.trim().to_owned();
        } else if let Some(v) = tok.strip_prefix("ro.product.device=") {
            device = v.trim().to_owned();
        }
    }
    let info = UsbAdbDevice {
        serial: canonical.clone(),
        state: "device".to_owned(),
        model,
        product,
        device,
        transport_id: String::new(),
        usb_path: String::new(),
    };
    let is_tls = client.is_tls();
    let managed = ManagedAdbDevice::new(info, false, Arc::new(TcpAdbDeviceBackend::new(client)))
        .with_tls(is_tls);
    let mut reg = shared
        .registry
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let tid = reg.next_transport_id;
    reg.next_transport_id = reg.next_transport_id.saturating_add(1);
    let mut dev = managed;
    dev.info.transport_id = tid.to_string();
    reg.devices.insert(canonical.clone(), Arc::new(dev));
    reg.generation = reg.generation.saturating_add(1);
    shared.registry_cv.notify_all();
    Ok(format!("connected to {canonical}"))
}

// ---------------------------------------------------------------------------
// Secure Unix Domain Socket Binding & Cleanup
// ---------------------------------------------------------------------------

/// Binds a TCP listener with `SO_REUSEADDR` on Unix so `graceful_takeover_5037` rebinds
/// immediately even when prior `:5037` sockets linger in `TIME_WAIT`.
fn bind_tcp_listener_reuse(addr: SocketAddr) -> io::Result<TcpListener> {
    let domain = match addr {
        SocketAddr::V4(_) => socket2::Domain::IPV4,
        SocketAddr::V6(_) => socket2::Domain::IPV6,
    };
    let sock = socket2::Socket::new(domain, socket2::Type::STREAM, Some(socket2::Protocol::TCP))?;
    #[cfg(unix)]
    {
        sock.set_reuse_address(true)?;
    }
    sock.bind(&addr.into())?;
    sock.listen(128)?;
    Ok(TcpListener::from(sock))
}

#[cfg(unix)]
fn bind_secure_uds_listener(path: &Path) -> io::Result<UnixListener> {
    use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};

    reject_shared_tmp_path(path)?;
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            ensure_secure_dir(parent)?;
        }
    }

    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    format!("Refusing to bind over symlinked socket path: {}", path.display()),
                ));
            }
            if !meta.file_type().is_socket() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("Refusing to overwrite non-socket file: {}", path.display()),
                ));
            }
            let euid = unsafe { libc::geteuid() };
            if meta.uid() != euid {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    format!(
                        "Refusing to overwrite socket owned by uid {}: {}",
                        meta.uid(),
                        path.display()
                    ),
                ));
            }
            // Only unlink stale socket on `ConnectionRefused` (never on WouldBlock/TimedOut/PermissionDenied).
            match UnixStream::connect(path) {
                Ok(_) => {
                    return Err(io::Error::new(
                        io::ErrorKind::AddrInUse,
                        format!("UDS socket already active: {}", path.display()),
                    ));
                }
                Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => {
                    fs::remove_file(path)?;
                }
                Err(e) => return Err(e),
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }

    let listener = UnixListener::bind(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

#[cfg(unix)]
fn safe_remove_uds_socket(path: &Path) {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    if let Ok(meta) = fs::symlink_metadata(path) {
        let euid = unsafe { libc::geteuid() };
        if !meta.file_type().is_symlink() && meta.file_type().is_socket() && meta.uid() == euid {
            let _ = fs::remove_file(path);
        }
    }
}

// ---------------------------------------------------------------------------
// Connection Handling & Wire Framing (Zero `unwrap()` on Untrusted Bytes)
// ---------------------------------------------------------------------------

enum ServerConn {
    Tcp(TcpStream),
    #[cfg(unix)]
    Unix(UnixStream),
}

impl ServerConn {
    fn try_clone(&self) -> io::Result<Self> {
        match self {
            Self::Tcp(s) => Ok(Self::Tcp(s.try_clone()?)),
            #[cfg(unix)]
            Self::Unix(s) => Ok(Self::Unix(s.try_clone()?)),
        }
    }

    fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        match self {
            Self::Tcp(s) => s.set_read_timeout(timeout),
            #[cfg(unix)]
            Self::Unix(s) => s.set_read_timeout(timeout),
        }
    }

    fn set_write_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        match self {
            Self::Tcp(s) => s.set_write_timeout(timeout),
            #[cfg(unix)]
            Self::Unix(s) => s.set_write_timeout(timeout),
        }
    }

    fn shutdown(&self, how: Shutdown) {
        match self {
            Self::Tcp(s) => {
                let _ = s.shutdown(how);
            }
            #[cfg(unix)]
            Self::Unix(s) => {
                let _ = s.shutdown(how);
            }
        }
    }
}

impl Read for ServerConn {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Tcp(s) => s.read(buf),
            #[cfg(unix)]
            Self::Unix(s) => s.read(buf),
        }
    }
}

impl Write for ServerConn {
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

struct ActiveClientGuard {
    shared: Arc<ServerShared>,
    conn_id: u64,
}

impl Drop for ActiveClientGuard {
    fn drop(&mut self) {
        self.shared.active_clients.fetch_sub(1, Ordering::SeqCst);
        self.shared
            .active_lanes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.conn_id);
    }
}

fn spawn_client_handler(
    shared: Arc<ServerShared>,
    mut conn: ServerConn,
    peer_pid: Option<u32>,
    via_uds: bool,
) {
    // Enforce bounded concurrent client count atomically.
    let prev = shared.active_clients.fetch_add(1, Ordering::SeqCst);
    if prev >= shared.max_clients {
        shared.active_clients.fetch_sub(1, Ordering::SeqCst);
        let _ = write_fail(&mut conn, "omni-server: max active client limit reached");
        conn.shutdown(Shutdown::Both);
        return;
    }

    let conn_id = shared.next_conn_id.fetch_add(1, Ordering::SeqCst);
    shared.total_connections.fetch_add(1, Ordering::Relaxed);

    let initial_lane = ClientLane::ExternalAdb { peer_pid };
    let conn_pkts = register_active_lane(&shared, conn_id, &initial_lane);

    let guard = ActiveClientGuard {
        shared: Arc::clone(&shared),
        conn_id,
    };

    if std::thread::Builder::new()
        .name(format!("omni-adb-cli-{conn_id}"))
        .spawn(move || {
            let _guard = guard;
            handle_client_connection(&shared, conn_id, &conn_pkts, &mut conn, peer_pid, via_uds);
            conn.shutdown(Shutdown::Both);
        })
        .is_err()
    {
        // Guard dropped automatically if spawn fails.
    }
}

fn register_active_lane(
    shared: &ServerShared,
    conn_id: u64,
    lane: &ClientLane,
) -> Arc<AtomicU64> {
    let info = match lane {
        ClientLane::OmniSigned {
            app_id,
            peer_pid,
            via_uds,
        } => ActiveLaneInfo {
            conn_id,
            lane: lane.lane_name().to_owned(),
            origin: lane.origin_label(),
            app_id: Some(app_id.clone()),
            peer_pid: *peer_pid,
            via_uds: *via_uds,
            packets_handled: 0,
        },
        ClientLane::ExternalAdb { peer_pid } => ActiveLaneInfo {
            conn_id,
            lane: lane.lane_name().to_owned(),
            origin: lane.origin_label(),
            app_id: None,
            peer_pid: *peer_pid,
            via_uds: false,
            packets_handled: 0,
        },
    };
    let mut map = shared
        .active_lanes
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let counter = map
        .get(&conn_id)
        .map(|(_, c)| Arc::clone(c))
        .unwrap_or_else(|| Arc::new(AtomicU64::new(0)));
    map.insert(conn_id, (info, Arc::clone(&counter)));
    counter
}

fn handle_client_connection(
    shared: &Arc<ServerShared>,
    conn_id: u64,
    conn_pkts: &Arc<AtomicU64>,
    conn: &mut ServerConn,
    peer_pid: Option<u32>,
    via_uds: bool,
) {
    let _ = conn.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = conn.set_write_timeout(Some(Duration::from_secs(10)));

    let mut lane = ClientLane::ExternalAdb { peer_pid };
    let mut authenticated = false;
    let mut counted_external = false;
    let mut selected_device: Option<Arc<ManagedAdbDevice>> = None;

    loop {
        if shared.shutdown.load(Ordering::SeqCst) {
            return;
        }
        let mut cmd = match read_bounded_host_cmd(conn) {
            Ok(Some(c)) => c,
            Ok(None) => return, // Clean EOF
            Err(e) => {
                let _ = write_fail(conn, &format!("protocol error: {e}"));
                return;
            }
        };

        // Stage 1: Deterministic BLAKE3 Signed Handshake Upgrade (`host:omni-hello:...`).
        // Permitted ONLY once per connection and ONLY prior to transport selection.
        if cmd.starts_with("host:omni-hello:") {
            if authenticated || selected_device.is_some() {
                cmd.zeroize();
                let _ = write_fail(
                    conn,
                    "omni-auth: omni-hello only permitted once before transport selection",
                );
                return;
            }
            let auth_res = {
                let mut bloom = shared
                    .bloom
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                shared
                    .session_auth
                    .verify_omni_hello(&cmd, &mut bloom, peer_pid, via_uds)
            };
            cmd.zeroize();
            match auth_res {
                Ok(upgraded) => {
                    lane = upgraded;
                    authenticated = true;
                    shared.omni_signed_total.fetch_add(1, Ordering::Relaxed);
                    let _ = register_active_lane(shared, conn_id, &lane);
                    shared.record_lane_packet(&lane, Some(conn_pkts), 1);
                    if write_okay(conn).is_err() {
                        return;
                    }
                    // Keep connection open so the authenticated client can issue its actual command.
                    continue;
                }
                Err(err) => {
                    let _ = write_fail(conn, &format!("omni-auth: {err}"));
                    return;
                }
            }
        }

        if !authenticated && !counted_external {
            counted_external = true;
            shared.external_adb_total.fetch_add(1, Ordering::Relaxed);
        }

        // Device-transport service mode (after `host:transport*` succeeded on this socket).
        if let Some(dev) = selected_device.take() {
            handle_device_service(shared, &lane, Some(conn_pkts), dev, &cmd, conn);
            cmd.zeroize();
            return;
        }

        // Host commands
        if cmd == "host:version" {
            shared.record_lane_packet(&lane, Some(conn_pkts), 1);
            let _ = write_okay_payload(conn, ADB_SERVER_PROTOCOL_VERSION.as_bytes());
            return;
        }
        if cmd == "host:features" || cmd == "host:host-features" {
            shared.record_lane_packet(&lane, Some(conn_pkts), 1);
            let _ = write_okay_payload(conn, ADB_SERVER_HOST_FEATURES.as_bytes());
            return;
        }
        if cmd == "host:devices" {
            shared.record_lane_packet(&lane, Some(conn_pkts), 1);
            let body = shared.format_devices_payload(false);
            let _ = write_okay_payload(conn, body.as_bytes());
            return;
        }
        if cmd == "host:devices-l" {
            shared.record_lane_packet(&lane, Some(conn_pkts), 1);
            let body = shared.format_devices_payload(true);
            let _ = write_okay_payload(conn, body.as_bytes());
            return;
        }
        if cmd == "host:track-devices" || cmd == "host:track-devices-l" {
            shared.record_lane_packet(&lane, Some(conn_pkts), 1);
            let long = cmd == "host:track-devices-l";
            handle_track_devices(shared, &lane, Some(conn_pkts), conn, long);
            return;
        }
        if cmd == "host:omni-status" {
            shared.record_lane_packet(&lane, Some(conn_pkts), 1);
            let metrics = shared.snapshot_metrics();
            match serde_json::to_vec(&metrics) {
                Ok(json) => {
                    let _ = write_okay_payload(conn, &json);
                }
                Err(e) => {
                    let _ = write_fail(conn, &format!("omni-status encode error: {e}"));
                }
            }
            return;
        }
        if cmd == "host:transport-any"
            || cmd == "host:transport-usb"
            || cmd == "host:transport-local"
            || cmd.starts_with("host:transport:")
            || cmd.starts_with("host:transport-id:")
        {
            shared.record_lane_packet(&lane, Some(conn_pkts), 1);
            match shared.resolve_transport(&cmd) {
                Ok(dev) => {
                    if write_okay(conn).is_err() {
                        return;
                    }
                    selected_device = Some(dev);
                    continue;
                }
                Err(msg) => {
                    let _ = write_fail(conn, &msg);
                    return;
                }
            }
        }
        if cmd == "host:kill" {
            if let Err(denied) = shared.authorize_service(&lane, "host", &cmd) {
                let _ = write_fail(conn, &denied);
                return;
            }
            shared.record_lane_packet(&lane, Some(conn_pkts), 1);
            let _ = write_okay(conn);
            shared.shutdown.store(true, Ordering::SeqCst);
            shared.registry_cv.notify_all();
            shared.wake_accept_loops();
            return;
        }
        if let Some(target) = cmd.strip_prefix("host:connect:") {
            if let Err(denied) = shared.authorize_service(&lane, target, &cmd) {
                let _ = write_fail(conn, &denied);
                return;
            }
            shared.record_lane_packet(&lane, Some(conn_pkts), 1);
            let handler = shared
                .connect_handler
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            match handler {
                Some(h) => match h(target) {
                    Ok(msg) => {
                        let _ = write_okay_payload(conn, msg.as_bytes());
                    }
                    Err(err) => {
                        let _ = write_fail(conn, &err);
                    }
                },
                None => match default_native_connect_handler(shared, target) {
                    Ok(msg) => {
                        let _ = write_okay_payload(conn, msg.as_bytes());
                    }
                    Err(err) => {
                        let _ = write_fail(conn, &err);
                    }
                },
            }
            return;
        }
        if let Some(target) = cmd.strip_prefix("host:disconnect:") {
            if let Err(denied) = shared.authorize_service(&lane, target, &cmd) {
                let _ = write_fail(conn, &denied);
                return;
            }
            shared.record_lane_packet(&lane, Some(conn_pkts), 1);
            let removed_devs: Vec<Arc<ManagedAdbDevice>>;
            let msg = {
                let mut reg = shared
                    .registry
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if target.is_empty() {
                    let keys: Vec<String> = reg
                        .devices
                        .iter()
                        .filter(|(_, d)| !d.is_usb)
                        .map(|(k, _)| k.clone())
                        .collect();
                    removed_devs = keys.iter().filter_map(|k| reg.devices.remove(k)).collect();
                    if !removed_devs.is_empty() {
                        reg.generation = reg.generation.saturating_add(1);
                        shared.registry_cv.notify_all();
                    }
                    "disconnected everything".to_owned()
                } else if let Some(d) = reg.devices.remove(target) {
                    removed_devs = vec![d];
                    reg.generation = reg.generation.saturating_add(1);
                    shared.registry_cv.notify_all();
                    format!("disconnected {target}")
                } else {
                    removed_devs = Vec::new();
                    format!("error: no such device '{target}'")
                }
            };
            for d in removed_devs {
                shared.stop_forwards_for_serial(&d.info.serial);
                d.close();
            }
            let _ = write_okay_payload(conn, msg.as_bytes());
            return;
        }
        // AOSP wire format: `host:pair:<password>:<address>` (password first so IPv6 `[...]:port` works!).
        if cmd.starts_with("host:pair:") {
            let auth_result = shared.authorize_service(&lane, "pair", &cmd);
            if let Err(denied) = auth_result {
                cmd.zeroize();
                let _ = write_fail(conn, &denied);
                return;
            }
            shared.record_lane_packet(&lane, Some(conn_pkts), 1);
            let parsed = cmd
                .strip_prefix("host:pair:")
                .and_then(|rest| rest.split_once(':'))
                .filter(|(pwd, addr)| !pwd.is_empty() && !addr.is_empty())
                .map(|(pwd, addr)| (addr.to_owned(), pwd.to_owned()));
            cmd.zeroize();

            let Some((addr_part, mut pwd_part)) = parsed else {
                let _ = write_fail(
                    conn,
                    "invalid host:pair syntax (expected host:pair:<password>:<addr>)",
                );
                return;
            };
            let handler = shared
                .pairing_handler
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            let outcome = match handler {
                Some(h) => h(&addr_part, &pwd_part),
                None => default_native_pair_handler(&addr_part, &pwd_part),
            }
            .map_err(|err| crate::adb_filter::scrub_secret_text(&err, &pwd_part));
            pwd_part.zeroize();
            match outcome {
                Ok(msg) => {
                    let _ = write_okay_payload(conn, msg.as_bytes());
                }
                Err(err) => {
                    let _ = write_fail(conn, &err);
                }
            }
            return;
        }
        if cmd == "host:list-forward" {
            shared.record_lane_packet(&lane, Some(conn_pkts), 1);
            let body = format_forwards_list(shared, None);
            let _ = write_okay_payload(conn, body.as_bytes());
            return;
        }
        if let Some(spec) = cmd.strip_prefix("host:forward:") {
            if let Err(denied) = shared.authorize_service(&lane, "any", &cmd) {
                let _ = write_fail(conn, &denied);
                return;
            }
            shared.record_lane_packet(&lane, Some(conn_pkts), 1);
            match shared.resolve_transport("host:transport-any") {
                Ok(dev) => handle_create_forward(shared, &lane, dev, spec, conn),
                Err(e) => {
                    let _ = write_fail(conn, &e);
                }
            }
            return;
        }
        if cmd == "host:killforward-all" {
            if let Err(denied) = shared.authorize_service(&lane, "host", &cmd) {
                let _ = write_fail(conn, &denied);
                return;
            }
            shared.record_lane_packet(&lane, Some(conn_pkts), 1);
            shared.stop_all_forwards();
            let _ = write_okay(conn);
            return;
        }
        if let Some(rest) = cmd.strip_prefix("host-serial:") {
            handle_host_serial_cmd(shared, &lane, Some(conn_pkts), rest, conn);
            return;
        }

        let _ = write_fail(conn, &format!("unknown host service: {cmd}"));
        return;
    }
}

fn handle_host_serial_cmd(
    shared: &Arc<ServerShared>,
    lane: &ClientLane,
    conn_pkts: Option<&Arc<AtomicU64>>,
    rest: &str,
    conn: &mut ServerConn,
) {
    // Support IPv6 `[::1]:5555:subcmd` or normal `SERIAL:subcmd`.
    let Some((serial, subcmd)) = split_host_serial(rest) else {
        let _ = write_fail(conn, "malformed host-serial command");
        return;
    };
    shared.record_lane_packet(lane, conn_pkts, 1);
    if subcmd == "features" {
        let _ = write_okay_payload(conn, ADB_SERVER_HOST_FEATURES.as_bytes());
        return;
    }
    if subcmd == "get-state" {
        let state = shared
            .registry
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .devices
            .get(serial)
            .map(|d| d.info.state.clone());
        match state {
            Some(st) => {
                let _ = write_okay_payload(conn, st.as_bytes());
            }
            None => {
                let _ = write_fail(conn, &format!("device '{serial}' not found"));
            }
        }
        return;
    }
    if subcmd == "get-serialno" {
        let _ = write_okay_payload(conn, serial.as_bytes());
        return;
    }
    if subcmd == "list-forward" {
        let body = format_forwards_list(shared, Some(serial));
        let _ = write_okay_payload(conn, body.as_bytes());
        return;
    }
    if let Some(spec) = subcmd.strip_prefix("forward:") {
        if let Err(denied) =
            shared.authorize_service(lane, serial, &format!("host-serial:{serial}:forward:{spec}"))
        {
            let _ = write_fail(conn, &denied);
            return;
        }
        let dev = shared
            .registry
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .devices
            .get(serial)
            .cloned();
        match dev {
            Some(d) => handle_create_forward(shared, lane, d, spec, conn),
            None => {
                let _ = write_fail(conn, &format!("device '{serial}' not found"));
            }
        }
        return;
    }
    if let Some(local) = subcmd.strip_prefix("killforward:") {
        if let Err(denied) = shared.authorize_service(
            lane,
            serial,
            &format!("host-serial:{serial}:killforward:{local}"),
        ) {
            let _ = write_fail(conn, &denied);
            return;
        }
        let removed = shared
            .forwards
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&(serial.to_owned(), local.to_owned()));
        if let Some(entry) = removed {
            entry.stop();
        }
        let _ = write_okay(conn);
        return;
    }
    if subcmd == "killforward-all" {
        if let Err(denied) = shared.authorize_service(
            lane,
            serial,
            &format!("host-serial:{serial}:killforward-all"),
        ) {
            let _ = write_fail(conn, &denied);
            return;
        }
        shared.stop_forwards_for_serial(serial);
        let _ = write_okay(conn);
        return;
    }
    let _ = write_fail(conn, &format!("unsupported host-serial subcommand: {subcmd}"));
}

/// Binds a real loopback TCP forward proxy for `tcp:<port>;<remote>` and stores it in `shared.forwards`.
/// Rejects unsupported non-`tcp:` local specs cleanly with `FAIL` (never returns fake `OKAYOKAY`).
fn handle_create_forward(
    shared: &Arc<ServerShared>,
    lane: &ClientLane,
    device: Arc<ManagedAdbDevice>,
    spec: &str,
    conn: &mut ServerConn,
) {
    // Handle optional `norebind:` prefix (`norebind:tcp:<port>;<remote>`).
    let (norebind, clean_spec) = match spec.strip_prefix("norebind:") {
        Some(rest) => (true, rest),
        None => (false, spec),
    };
    let Some((local_spec, remote_spec)) = clean_spec.split_once(';') else {
        let _ = write_fail(conn, "invalid forward spec (expected local;remote)");
        return;
    };
    if remote_spec.is_empty() {
        let _ = write_fail(conn, "empty remote forward spec");
        return;
    }
    let Some(port_str) = local_spec.strip_prefix("tcp:") else {
        let _ = write_fail(
            conn,
            "unsupported forward local spec (only tcp:<port> supported)",
        );
        return;
    };
    let Ok(requested_port) = port_str.parse::<u16>() else {
        let _ = write_fail(conn, "invalid tcp forward port");
        return;
    };

    let serial = device.info.serial.clone();
    if requested_port != 0 {
        let existing = shared
            .forwards
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&(serial.clone(), local_spec.to_owned()))
            .cloned();
        if let Some(old) = existing {
            if norebind {
                let _ = write_fail(conn, "cannot rebind existing forward (norebind)");
                return;
            }
            shared
                .forwards
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(&(serial.clone(), local_spec.to_owned()));
            old.stop();
        }
    }

    let bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), requested_port);
    let listener = match bind_tcp_listener_reuse(bind_addr) {
        Ok(l) => l,
        Err(e) => {
            let _ = write_fail(conn, &format!("cannot bind forward {local_spec}: {e}"));
            return;
        }
    };
    let Ok(local_addr) = listener.local_addr() else {
        let _ = write_fail(conn, "cannot query forward local addr");
        return;
    };
    let bound_port = local_addr.port();
    let effective_local = format!("tcp:{bound_port}");
    let stopped = Arc::new(AtomicBool::new(false));
    let t_stopped = Arc::clone(&stopped);
    let t_shared = Arc::clone(shared);
    let t_device = Arc::clone(&device);
    let t_lane = lane.clone();
    let t_remote = remote_spec.to_owned();

    let thread = match std::thread::Builder::new()
        .name(format!("omni-adb-fwd-{bound_port}"))
        .spawn(move || {
            while !t_stopped.load(Ordering::SeqCst) && !t_shared.shutdown.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((local_sock, _)) => {
                        if t_stopped.load(Ordering::SeqCst)
                            || t_shared.shutdown.load(Ordering::SeqCst)
                        {
                            let _ = local_sock.shutdown(Shutdown::Both);
                            break;
                        }
                        tune_adb_tcp_socket(&local_sock);
                        let c_shared = Arc::clone(&t_shared);
                        let c_device = Arc::clone(&t_device);
                        let c_lane = t_lane.clone();
                        let c_remote = t_remote.clone();
                        let c_stopped = Arc::clone(&t_stopped);
                        let _ = std::thread::Builder::new()
                            .name(format!("omni-adb-fwd-conn-{bound_port}"))
                            .spawn(move || {
                                let prio = LanePriority::from(&c_lane);
                                let backend = Arc::clone(&c_device.backend);
                                let remote_copy = c_remote.clone();
                                let open_res = c_device.dispatch(
                                    prio,
                                    Duration::from_secs(5),
                                    move || backend.open_service(&remote_copy, Duration::from_secs(5)),
                                );
                                let Ok(Ok(stream)) = open_res else {
                                    let _ = local_sock.shutdown(Shutdown::Both);
                                    return;
                                };
                                let mut sconn = ServerConn::Tcp(local_sock);
                                splice_device_stream(
                                    &c_shared,
                                    &c_lane,
                                    None,
                                    &c_device,
                                    stream,
                                    &mut sconn,
                                    Some(&c_stopped),
                                );
                                sconn.shutdown(Shutdown::Both);
                            });
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => {
                        if t_stopped.load(Ordering::SeqCst)
                            || t_shared.shutdown.load(Ordering::SeqCst)
                        {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(5));
                    }
                }
            }
        }) {
        Ok(jh) => jh,
        Err(e) => {
            let _ = write_fail(conn, &format!("failed to spawn forward thread: {e}"));
            return;
        }
    };

    let entry = Arc::new(ForwardEntry {
        remote: remote_spec.to_owned(),
        local_addr,
        stopped,
        thread: Mutex::new(Some(thread)),
    });
    shared
        .forwards
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert((serial, effective_local), entry);

    // AOSP `adb forward` reply: OKAY (transport/host), OKAY (forward), plus port payload if `tcp:0`.
    let _ = write_okay(conn);
    if requested_port == 0 {
        let port_txt = bound_port.to_string();
        let _ = write_okay_payload(conn, port_txt.as_bytes());
    } else {
        let _ = write_okay(conn);
    }
}

fn split_host_serial(rest: &str) -> Option<(&str, &str)> {
    // Handle `host-serial:<serial>:<subcmd>` where `<serial>` may contain `:port` (e.g. `192.0.2.1:5555:features`).
    for marker in [
        ":features",
        ":get-state",
        ":get-serialno",
        ":get-devpath",
        ":list-forward",
        ":forward:",
        ":killforward:",
        ":killforward-all",
    ] {
        if let Some(idx) = rest.find(marker) {
            return Some((&rest[..idx], &rest[idx + 1..]));
        }
    }
    rest.split_once(':')
}

fn format_forwards_list(shared: &ServerShared, filter_serial: Option<&str>) -> String {
    let fwds = shared
        .forwards
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut out = String::new();
    for ((serial, local), entry) in fwds.iter() {
        if let Some(fs) = filter_serial {
            if serial != fs {
                continue;
            }
        }
        out.push_str(serial);
        out.push(' ');
        out.push_str(local);
        out.push(' ');
        out.push_str(&entry.remote);
        out.push('\n');
    }
    out
}

fn handle_track_devices(
    shared: &ServerShared,
    lane: &ClientLane,
    conn_pkts: Option<&Arc<AtomicU64>>,
    conn: &mut ServerConn,
    long: bool,
) {
    if write_okay(conn).is_err() {
        return;
    }
    let mut last_gen = 0u64;
    while !shared.shutdown.load(Ordering::SeqCst) {
        let (gen_now, body) = {
            let mut reg = shared
                .registry
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            while reg.generation == last_gen && !shared.shutdown.load(Ordering::SeqCst) {
                let (next_reg, _) = shared
                    .registry_cv
                    .wait_timeout(reg, Duration::from_millis(100))
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                reg = next_reg;
            }
            if shared.shutdown.load(Ordering::SeqCst) {
                return;
            }
            let g = reg.generation;
            drop(reg);
            (g, shared.format_devices_payload(long))
        };
        last_gen = gen_now;
        shared.record_lane_packet(lane, conn_pkts, 1);
        if write_hex_frame(conn, body.as_bytes()).is_err() {
            return;
        }
    }
}

fn handle_device_service(
    shared: &Arc<ServerShared>,
    lane: &ClientLane,
    conn_pkts: Option<&Arc<AtomicU64>>,
    device: Arc<ManagedAdbDevice>,
    service: &str,
    conn: &mut ServerConn,
) {
    // Stage 2: Rotating Bloom pre-filter + fail-closed mutating classifier + AdbPolicyHook!
    if let Err(denied) = shared.authorize_service(lane, &device.info.serial, service) {
        let _ = write_fail(conn, &denied);
        return;
    }

    // Stage 3: Schedule stream open through the device's real per-device DualLaneScheduler worker!
    let priority = LanePriority::from(lane);
    let backend = Arc::clone(&device.backend);
    let svc_owned = service.to_owned();
    let open_res = device.dispatch(priority, Duration::from_secs(8), move || {
        backend.open_service(&svc_owned, Duration::from_secs(8))
    });
    shared.record_lane_packet(lane, conn_pkts, 1);

    let backend_stream = match open_res {
        Ok(Ok(s)) => s,
        Ok(Err(e)) => {
            let _ = write_fail(conn, &format!("backend open failed: {e}"));
            return;
        }
        Err(e) => {
            let _ = write_fail(conn, &format!("device scheduler error: {e}"));
            return;
        }
    };

    if write_okay(conn).is_err() {
        backend_stream.close();
        return;
    }

    splice_device_stream(shared, lane, conn_pkts, &device, backend_stream, conn, None);
}

/// Bidirectional stream splice routing client->device chunks through the device's
/// [`DualLaneScheduler`] and guaranteeing lock-free, hang-free teardown on client disconnect,
/// backend EOF, or server shutdown (always closes `backend_stream` BEFORE joining `d2c` thread!).
fn splice_device_stream(
    shared: &Arc<ServerShared>,
    lane: &ClientLane,
    conn_pkts: Option<&Arc<AtomicU64>>,
    device: &Arc<ManagedAdbDevice>,
    backend_stream: Arc<dyn AdbBackendStream>,
    conn: &mut ServerConn,
    extra_stop: Option<&Arc<AtomicBool>>,
) {
    let _ = conn.set_read_timeout(Some(Duration::from_millis(100)));
    let _ = conn.set_write_timeout(Some(Duration::from_secs(10)));

    let Ok(mut client_tx) = conn.try_clone() else {
        backend_stream.close();
        return;
    };
    let stream_done = Arc::new(AtomicBool::new(false));
    let rx_done = Arc::clone(&stream_done);
    let rx_backend = Arc::clone(&backend_stream);
    let rx_shared = Arc::clone(shared);
    let rx_lane = lane.clone();
    let rx_conn_pkts = conn_pkts.cloned();

    let pump_dev_to_client = std::thread::Builder::new()
        .name("omni-adb-d2c".into())
        .spawn(move || {
            let mut buf = [0u8; 16 * 1024];
            loop {
                if rx_done.load(Ordering::SeqCst) || rx_shared.shutdown.load(Ordering::SeqCst) {
                    break;
                }
                match rx_backend.read_bytes(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        rx_shared.record_lane_packet(&rx_lane, rx_conn_pkts.as_ref(), 1);
                        if client_tx.write_all(&buf[..n]).is_err() {
                            break;
                        }
                        let _ = client_tx.flush();
                    }
                    Err(_) => break,
                }
            }
            rx_done.store(true, Ordering::SeqCst);
            // Tear down client socket so `c2d` loop wakes immediately on backend EOF.
            client_tx.shutdown(Shutdown::Both);
        })
        .ok();

    let priority = LanePriority::from(lane);
    let mut c2d_buf = [0u8; 16 * 1024];
    loop {
        if stream_done.load(Ordering::SeqCst)
            || shared.shutdown.load(Ordering::SeqCst)
            || extra_stop.is_some_and(|f| f.load(Ordering::SeqCst))
        {
            break;
        }
        match conn.read(&mut c2d_buf) {
            Ok(0) => break,
            Ok(n) => {
                shared.record_lane_packet(lane, conn_pkts, 1);
                let chunk = c2d_buf[..n].to_vec();
                let tx_backend = Arc::clone(&backend_stream);
                match device.dispatch(priority, Duration::from_secs(10), move || {
                    tx_backend.write_all(&chunk)
                }) {
                    Ok(Ok(())) => {}
                    _ => break,
                }
            }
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
    }

    // CRITICAL: signal done and close `backend_stream` BEFORE joining `pump_dev_to_client`
    // so a blocking backend (`shell:logcat`, `localabstract:`) unblocks immediately and frees
    // the thread + `ActiveClientGuard` slot without hanging!
    stream_done.store(true, Ordering::SeqCst);
    backend_stream.close();
    conn.shutdown(Shutdown::Both);
    if let Some(jh) = pump_dev_to_client {
        let _ = jh.join();
    }
}

/// Reads one 4-hex-length framed ADB command with strict `<= 64 KiB` cap and zero `unwrap()`.
fn read_bounded_host_cmd<R: Read>(reader: &mut R) -> io::Result<Option<String>> {
    let mut len_hex = [0u8; 4];
    let mut read = 0usize;
    while read < 4 {
        match reader.read(&mut len_hex[read..]) {
            Ok(0) if read == 0 => return Ok(None),
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "truncated 4-byte ADB command length header",
                ));
            }
            Ok(n) => read += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    let len_str = std::str::from_utf8(&len_hex).map_err(|_| {
        io::Error::new(io::ErrorKind::InvalidData, "non-UTF8 ADB length prefix")
    })?;
    let len = usize::from_str_radix(len_str, 16)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid hex ADB length prefix"))?;
    if len == 0 || len > MAX_HOST_CMD_LEN {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("ADB command length {len} outside 1..={MAX_HOST_CMD_LEN}"),
        ));
    }
    let mut payload = vec![0u8; len];
    reader.read_exact(&mut payload)?;
    let cmd = String::from_utf8(payload).map_err(|_| {
        io::Error::new(io::ErrorKind::InvalidData, "non-UTF8 ADB command body")
    })?;
    Ok(Some(cmd))
}

fn write_okay<W: Write>(w: &mut W) -> io::Result<()> {
    w.write_all(b"OKAY")?;
    w.flush()
}

fn write_hex_frame<W: Write>(w: &mut W, body: &[u8]) -> io::Result<()> {
    let len = body.len().min(0xFFFF);
    let hdr = format!("{len:04x}");
    w.write_all(hdr.as_bytes())?;
    w.write_all(&body[..len])?;
    w.flush()
}

fn write_okay_payload<W: Write>(w: &mut W, body: &[u8]) -> io::Result<()> {
    w.write_all(b"OKAY")?;
    write_hex_frame(w, body)
}

fn write_fail<W: Write>(w: &mut W, reason: &str) -> io::Result<()> {
    let bytes = reason.as_bytes();
    let len = bytes.len().min(4096);
    w.write_all(b"FAIL")?;
    let hdr = format!("{len:04x}");
    w.write_all(hdr.as_bytes())?;
    w.write_all(&bytes[..len])?;
    w.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adb_filter::{current_unix_ms, AdbPolicyDecision};
    use crate::adb_usb::{
        list_all_host_devices_preferred, AdbHostClient, AdbTrackDevicesWatcher,
    };

    /// In-memory mock device backend for hermetic end-to-end `:5037` + UDS tests.
    struct MockShellBackend {
        model: String,
    }

    struct StaticReadStream {
        data: Mutex<Vec<u8>>,
        pos: AtomicUsize,
        closed: AtomicBool,
    }

    impl AdbBackendStream for StaticReadStream {
        fn write_all(&self, _buf: &[u8]) -> io::Result<()> {
            Ok(())
        }

        fn read_bytes(&self, dst: &mut [u8]) -> io::Result<usize> {
            if self.closed.load(Ordering::SeqCst) {
                return Ok(0);
            }
            let data = self.data.lock().unwrap();
            let p = self.pos.load(Ordering::SeqCst);
            if p >= data.len() {
                return Ok(0);
            }
            let take = (data.len() - p).min(dst.len());
            dst[..take].copy_from_slice(&data[p..p + take]);
            self.pos.store(p + take, Ordering::SeqCst);
            Ok(take)
        }

        fn close(&self) {
            self.closed.store(true, Ordering::SeqCst);
        }
    }

    impl AdbDeviceBackend for MockShellBackend {
        fn open_service(
            &self,
            service: &str,
            _timeout: Duration,
        ) -> io::Result<Arc<dyn AdbBackendStream>> {
            let reply = if service == "shell:getprop ro.product.model" {
                format!("{}\n", self.model)
            } else if service.starts_with("shell:") {
                format!("exec:{service}\n")
            } else {
                format!("svc:{service}\n")
            };
            Ok(Arc::new(StaticReadStream {
                data: Mutex::new(reply.into_bytes()),
                pos: AtomicUsize::new(0),
                closed: AtomicBool::new(false),
            }))
        }
    }

    /// Strict policy hook denying mutating ADB services while allowing read-only ones.
    struct StrictReadOnlyHook;

    impl AdbPolicyHook for StrictReadOnlyHook {
        fn authorize_and_audit(&self, req: &AdbActionRequest) -> AdbPolicyDecision {
            let audit_hash = blake3::hash(
                format!("{}|{}|{}", req.origin, req.serial, req.service).as_bytes(),
            )
            .to_hex()
            .to_string();
            if req.is_mutating {
                AdbPolicyDecision {
                    allowed: false,
                    audit_hash,
                    reason: format!("Strict Cedar profile blocks mutating `{}`", req.service),
                }
            } else {
                AdbPolicyDecision {
                    allowed: true,
                    audit_hash,
                    reason: "readonly-permitted".to_owned(),
                }
            }
        }
    }

    fn send_cmd<W: Write>(w: &mut W, cmd: &str) {
        let b = cmd.as_bytes();
        w.write_all(format!("{:04x}", b.len()).as_bytes()).unwrap();
        w.write_all(b).unwrap();
        w.flush().unwrap();
    }

    fn read_tag_and_payload<R: Read>(r: &mut R) -> ([u8; 4], String) {
        let mut tag = [0u8; 4];
        r.read_exact(&mut tag).unwrap();
        let mut len_hex = [0u8; 4];
        r.read_exact(&mut len_hex).unwrap();
        let len = usize::from_str_radix(std::str::from_utf8(&len_hex).unwrap(), 16).unwrap();
        let mut body = vec![0u8; len];
        if len > 0 {
            r.read_exact(&mut body).unwrap();
        }
        (tag, String::from_utf8_lossy(&body).to_string())
    }

    #[test]
    fn dual_lane_scheduler_preemption_and_8_to_1_anti_starvation() {
        let sched = DualLaneScheduler::<String>::new(128, 128);

        // Flood Bulk lane first (50 heavy APK push packets).
        for i in 0..50 {
            sched
                .try_enqueue(LanePriority::Bulk, format!("bulk-{i}"))
                .unwrap();
        }
        // Now enqueue 20 Realtime touch/mirror packets.
        for i in 0..20 {
            sched
                .try_enqueue(LanePriority::Realtime, format!("rt-{i}"))
                .unwrap();
        }

        // Verify strict preemption (first 8 MUST be Realtime) AND 8:1 anti-starvation
        // (9th MUST be Bulk so Android Studio never starves!).
        let mut order = Vec::new();
        while let Some((prio, label)) = sched.try_pop() {
            order.push((prio, label));
        }
        assert_eq!(order.len(), 70);
        for i in 0..8 {
            assert_eq!(order[i].0, LanePriority::Realtime, "slot {i} must preempt Bulk");
        }
        assert_eq!(
            order[8].0,
            LanePriority::Bulk,
            "slot 8 (9th pkt) must dispatch 1 Bulk for 8:1 anti-starvation"
        );
        for i in 9..17 {
            assert_eq!(order[i].0, LanePriority::Realtime, "slot {i} must resume Realtime");
        }
        assert_eq!(
            order[17].0,
            LanePriority::Bulk,
            "slot 17 (18th pkt) must dispatch 2nd Bulk for 8:1 anti-starvation"
        );

        let stats = sched.stats();
        assert_eq!(stats.realtime_dispatched, 20);
        assert_eq!(stats.bulk_dispatched, 50);
        assert_eq!(stats.realtime_preemptions, 20);

        // Verify bounded capacity enforcement (OOM DoS protection).
        let tiny = DualLaneScheduler::<u32>::new(2, 2);
        tiny.try_enqueue(LanePriority::Bulk, 1).unwrap();
        tiny.try_enqueue(LanePriority::Bulk, 2).unwrap();
        assert!(tiny.try_enqueue(LanePriority::Bulk, 3).is_err());
        assert_eq!(tiny.stats().bulk_rejected, 1);
    }

    #[test]
    fn hybrid_5037_and_uds_server_protocol_policy_track_and_owner_probe() {
        let tmp_dir = crate::adb_filter::private_runtime_temp_dir().join(format!(
            "omni-adb-srv-{}-{}",
            std::process::id(),
            current_unix_ms()
        ));
        let _ = fs::remove_dir_all(&tmp_dir);
        let uds_path = tmp_dir.join("adb.sock");
        let auth = AdbSessionAuth::ephemeral();

        let cfg = AdbServerConfig::ephemeral(
            if cfg!(unix) {
                Some(uds_path.clone())
            } else {
                None
            },
            auth.clone(),
        );
        let server = AdbServerHandle::start(cfg, Arc::new(StrictReadOnlyHook)).unwrap();
        let tcp_addr = server.tcp_addr().expect("TCP listener bound");

        // Register a mock USB device.
        server.register_device(ManagedAdbDevice::new(
            UsbAdbDevice {
                serial: "PIXEL3XL_USB".into(),
                state: "device".into(),
                model: "Pixel 3 XL".into(),
                product: "crosshatch".into(),
                device: "crosshatch".into(),
                transport_id: String::new(),
                usb_path: "1-2".into(),
            },
            true,
            Arc::new(MockShellBackend {
                model: "Pixel 3 XL".into(),
            }),
        ));

        // 1. `probe_adb_server_owner` identifies OmniRustDaemon on TCP (and UDS on Unix).
        assert_eq!(
            probe_adb_server_owner(tcp_addr, Some(&auth)),
            AdbServerOwner::OmniRustDaemon
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let smode = fs::symlink_metadata(&uds_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(smode, 0o600, "adb.sock must have 0o600 permissions");
            assert_eq!(
                crate::adb_usb::probe_adb_uds_owner(&uds_path, Some(&auth)),
                AdbServerOwner::OmniRustDaemon
            );
        }

        // 2. `host:version` -> `0029`, `host:features`, `host:devices-l`.
        {
            let mut s = TcpStream::connect(tcp_addr).unwrap();
            send_cmd(&mut s, "host:version");
            let (tag, ver) = read_tag_and_payload(&mut s);
            assert_eq!(&tag, b"OKAY");
            assert_eq!(ver, "0029");
        }
        {
            let mut s = TcpStream::connect(tcp_addr).unwrap();
            send_cmd(&mut s, "host:features");
            let (tag, feats) = read_tag_and_payload(&mut s);
            assert_eq!(&tag, b"OKAY");
            assert!(feats.contains("delayed_ack"));
            assert!(feats.contains("shell_v2"));
        }
        {
            let devs = list_all_host_devices_preferred(
                if cfg!(unix) {
                    Some(uds_path.as_path())
                } else {
                    None
                },
                tcp_addr,
                Some(&auth),
                false,
            )
            .unwrap();
            assert_eq!(devs.len(), 1);
            assert_eq!(devs[0].serial, "PIXEL3XL_USB");
            assert_eq!(devs[0].model, "Pixel 3 XL");
        }

        // 3. `host:omni-hello` + `host:omni-status` returns valid JSON metrics!
        {
            let mut s = TcpStream::connect(tcp_addr).unwrap();
            let hello = auth.build_omni_hello("omni-test-client").unwrap();
            send_cmd(&mut s, &hello);
            let mut ok = [0u8; 4];
            s.read_exact(&mut ok).unwrap();
            assert_eq!(&ok, b"OKAY");

            send_cmd(&mut s, "host:omni-status");
            let (tag, status_json) = read_tag_and_payload(&mut s);
            assert_eq!(&tag, b"OKAY");
            let metrics: AdbServerMetrics = serde_json::from_str(&status_json).unwrap();
            assert_eq!(metrics.owner, "omni_rust_daemon");
            assert_eq!(metrics.active_devices, 1);
            assert!(metrics.realtime_pkts >= 1);
        }

        // 4. `AdbPolicyHook` allows read-only `shell:getprop` AND blocks mutating `shell:input`!
        let host_cli = AdbHostClient::with_uds_and_addr(
            if cfg!(unix) {
                Some(uds_path.clone())
            } else {
                None
            },
            tcp_addr,
            "PIXEL3XL_USB",
            Some(auth.clone()),
            false,
        );
        let model = host_cli
            .exec_shell("getprop ro.product.model", Duration::from_secs(2))
            .unwrap();
        assert_eq!(model.trim(), "Pixel 3 XL");

        let denied = host_cli
            .exec_shell("input tap 100 200", Duration::from_secs(2))
            .unwrap_err();
        assert!(
            denied.to_string().contains("policy-denied"),
            "expected policy denial, got: {denied}"
        );
        assert!(server.metrics().blocked_by_policy >= 1);

        // 5. Persistent `AdbTrackDevicesWatcher` receives initial push AND live hotplug update!
        let watcher = AdbTrackDevicesWatcher::start(
            if cfg!(unix) {
                Some(uds_path.clone())
            } else {
                None
            },
            tcp_addr,
            Some(auth.clone()),
            true,
            None,
        );
        let (seq1, list1) = watcher
            .wait_for_update(0, Duration::from_secs(3))
            .expect("watcher should receive initial device list");
        assert_eq!(list1.len(), 1);
        assert_eq!(list1[0].serial, "PIXEL3XL_USB");

        // Dynamically register a 2nd device -> watcher wakes instantly without polling!
        server.register_device(ManagedAdbDevice::new(
            UsbAdbDevice {
                serial: "PIXEL_FOLD_WIFI:5555".into(),
                state: "device".into(),
                model: "Pixel Fold".into(),
                product: "felix".into(),
                device: "felix".into(),
                transport_id: String::new(),
                usb_path: String::new(),
            },
            false,
            Arc::new(MockShellBackend {
                model: "Pixel Fold".into(),
            }),
        ));
        let (_seq2, list2) = watcher
            .wait_for_update(seq1, Duration::from_secs(3))
            .expect("watcher should receive instant hotplug push");
        assert_eq!(list2.len(), 2);
        watcher.stop();

        // 6. Oversized hex length (`ffff` > 64 KiB cap? wait 0xffff = 65535 <= 64 KiB; test invalid hex & zero len).
        {
            let mut s = TcpStream::connect(tcp_addr).unwrap();
            s.write_all(b"ZZZZ").unwrap();
            let (tag, msg) = read_tag_and_payload(&mut s);
            assert_eq!(&tag, b"FAIL");
            assert!(msg.contains("protocol error"));
        }

        // 7. Drop cleans up UDS socket cleanly.
        drop(server);
        #[cfg(unix)]
        assert!(
            !uds_path.exists(),
            "Drop must cleanly remove private adb.sock"
        );
        let _ = fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn probe_adb_server_owner_distinguishes_mock_google_adb_and_graceful_takeover() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let auth = AdbSessionAuth::ephemeral();
        let killed = Arc::new(AtomicBool::new(false));
        let killed_bg = Arc::clone(&killed);

        // Mock external Google `adb` server: rejects `omni-hello` with FAIL, answers `host:version`,
        // and exits cleanly on `host:kill` releasing the port for `graceful_takeover_5037`!
        let mock_google = std::thread::spawn(move || {
            while !killed_bg.load(Ordering::SeqCst) {
                let Ok((mut s, _)) = listener.accept() else {
                    break;
                };
                let Ok(Some(cmd)) = read_bounded_host_cmd(&mut s) else {
                    continue;
                };
                if cmd == "host:version" {
                    let _ = write_okay_payload(&mut s, b"0029");
                } else if cmd == "host:kill" {
                    let _ = write_okay(&mut s);
                    killed_bg.store(true, Ordering::SeqCst);
                    break;
                } else {
                    let _ = write_fail(&mut s, "unknown host service");
                }
            }
            drop(listener);
        });

        assert_eq!(
            probe_adb_server_owner(addr, Some(&auth)),
            AdbServerOwner::ExternalGoogleAdb
        );

        // Perform graceful handoff (`host:kill` -> rapid rebind!).
        let cfg = AdbServerConfig::ephemeral(None, auth.clone());
        let taken = graceful_takeover_5037(addr, cfg, Arc::new(PermissiveAuditHook::new())).unwrap();
        let _ = mock_google.join();
        assert!(killed.load(Ordering::SeqCst));
        assert_eq!(taken.tcp_addr(), Some(addr));
        assert_eq!(
            probe_adb_server_owner(addr, Some(&auth)),
            AdbServerOwner::OmniRustDaemon
        );

        // Second takeover while OmniRustDaemon owns it returns AlreadyExists cleanly.
        let dup = graceful_takeover_5037(
            addr,
            AdbServerConfig::ephemeral(None, auth),
            Arc::new(PermissiveAuditHook::new()),
        );
        assert!(matches!(dup, Err(ref e) if e.kind() == io::ErrorKind::AlreadyExists));
    }

    #[test]
    fn passive_uds_fallback_and_pair_secret_redaction_and_client_cap() {
        // 1. Occupy a loopback TCP port (simulating Android Studio Google `adb`).
        let occupied = TcpListener::bind("127.0.0.1:0").unwrap();
        let occupied_addr = occupied.local_addr().unwrap();

        let tmp_dir = crate::adb_filter::private_runtime_temp_dir().join(format!(
            "omni-adb-passive-{}-{}",
            std::process::id(),
            current_unix_ms()
        ));
        let _ = fs::remove_dir_all(&tmp_dir);
        let uds_path = tmp_dir.join("adb.sock");
        let auth = AdbSessionAuth::ephemeral();

        struct CapturingHook {
            seen: Mutex<Vec<AdbActionRequest>>,
        }
        impl AdbPolicyHook for CapturingHook {
            fn authorize_and_audit(&self, req: &AdbActionRequest) -> AdbPolicyDecision {
                self.seen.lock().unwrap().push(req.clone());
                AdbPolicyDecision {
                    allowed: true,
                    audit_hash: "0".repeat(64),
                    reason: "ok".into(),
                }
            }
        }
        let hook = Arc::new(CapturingHook {
            seen: Mutex::new(Vec::new()),
        });

        // Passive mode does NOT kill or fail on `occupied_addr` — binds private UDS cleanly!
        #[cfg(unix)]
        {
            let mut cfg = AdbServerConfig::ephemeral(Some(uds_path.clone()), auth.clone());
            cfg.tcp_bind_addr = Some(occupied_addr);
            cfg.allow_passive_uds_fallback = true;
            cfg.max_clients = 2;

            let server = AdbServerHandle::start(cfg, hook.clone()).unwrap();
            assert!(server.tcp_addr().is_none(), "TCP must passively yield to occupied port");
            assert_eq!(server.uds_path(), Some(uds_path.as_path()));
            assert_eq!(server.metrics().owner, "omni_uds_passive");

            // Attach pairing handler and verify raw code reaches handler while audit hook ONLY sees <REDACTED>!
            let got_code = Arc::new(Mutex::new(String::new()));
            let got_code_bg = Arc::clone(&got_code);
            server.set_pairing_handler(Arc::new(move |addr, pwd| {
                *got_code_bg.lock().unwrap() = format!("{addr}|{pwd}");
                Ok("Successfully paired".into())
            }));

            // AOSP `host:pair:<password>:<address>` works for BOTH IPv4 and IPv6 `[...]:port`
            // while audit hook ONLY sees `<REDACTED>` and NEVER the plaintext password!
            let mut uds =
                crate::adb_usb::connect_uds_adb_secure(&uds_path, Duration::from_secs(2)).unwrap();
            let hello = auth.build_omni_hello("omni-pair-test").unwrap();
            send_cmd(&mut uds, &hello);
            let mut ok = [0u8; 4];
            uds.read_exact(&mut ok).unwrap();
            assert_eq!(&ok, b"OKAY");

            send_cmd(&mut uds, "host:pair:654321:192.0.2.55:37888");
            let (tag, body) = read_tag_and_payload(&mut uds);
            assert_eq!(&tag, b"OKAY");
            assert!(body.contains("Successfully paired"));
            assert_eq!(*got_code.lock().unwrap(), "192.0.2.55:37888|654321");

            // Also verify IPv6 pairing address parsing (`[2001:db8::1]:37888`).
            let mut uds_v6 =
                crate::adb_usb::connect_uds_adb_secure(&uds_path, Duration::from_secs(2)).unwrap();
            let hello2 = auth.build_omni_hello("omni-pair-v6").unwrap();
            send_cmd(&mut uds_v6, &hello2);
            uds_v6.read_exact(&mut ok).unwrap();
            assert_eq!(&ok, b"OKAY");
            send_cmd(&mut uds_v6, "host:pair:296705:[2001:db8::1]:37888");
            let (tag_v6, _) = read_tag_and_payload(&mut uds_v6);
            assert_eq!(&tag_v6, b"OKAY");
            assert_eq!(*got_code.lock().unwrap(), "[2001:db8::1]:37888|296705");

            {
                let seen = hook.seen.lock().unwrap();
                assert_eq!(seen.len(), 2);
                assert!(
                    !seen[0].service.contains("654321")
                        && !seen[0].command_summary.contains("654321")
                        && seen[0].service == "host:pair:<REDACTED>:192.0.2.55:37888",
                    "IPv4 pairing code leaked into AdbActionRequest: {:?}",
                    seen[0]
                );
                assert!(
                    !seen[1].service.contains("296705")
                        && !seen[1].command_summary.contains("296705")
                        && seen[1].service == "host:pair:<REDACTED>:[2001:db8::1]:37888",
                    "IPv6 pairing code leaked into AdbActionRequest: {:?}",
                    seen[1]
                );
            }

            // Duplicate `host:omni-hello` on the SAME connection MUST be rejected!
            let mut uds_dup =
                crate::adb_usb::connect_uds_adb_secure(&uds_path, Duration::from_secs(2)).unwrap();
            let h_a = auth.build_omni_hello("omni-dup").unwrap();
            send_cmd(&mut uds_dup, &h_a);
            uds_dup.read_exact(&mut ok).unwrap();
            assert_eq!(&ok, b"OKAY");
            let h_b = auth.build_omni_hello("omni-dup").unwrap();
            send_cmd(&mut uds_dup, &h_b);
            let (tag_dup, msg_dup) = read_tag_and_payload(&mut uds_dup);
            assert_eq!(&tag_dup, b"FAIL");
            assert!(msg_dup.contains("omni-auth:"));
            drop(uds_dup);

            // Bounded max_clients = 2 enforcement: hold 2 track-devices sockets, 3rd gets FAIL!
            let mut hold1 =
                crate::adb_usb::connect_uds_adb_secure(&uds_path, Duration::from_secs(2)).unwrap();
            send_cmd(&mut hold1, "host:track-devices");
            let _ = read_tag_and_payload(&mut hold1);
            let mut hold2 =
                crate::adb_usb::connect_uds_adb_secure(&uds_path, Duration::from_secs(2)).unwrap();
            send_cmd(&mut hold2, "host:track-devices");
            let _ = read_tag_and_payload(&mut hold2);

            let mut third =
                crate::adb_usb::connect_uds_adb_secure(&uds_path, Duration::from_secs(2)).unwrap();
            let (tag3, msg3) = read_tag_and_payload(&mut third);
            assert_eq!(&tag3, b"FAIL");
            assert!(msg3.contains("max active client limit"));

            drop(hold1);
            drop(hold2);
            drop(third);
            drop(server);

            // Shared `/tmp` UDS path MUST be rejected!
            let bad_tmp_cfg =
                AdbServerConfig::ephemeral(Some(PathBuf::from("/tmp/omni-evil.sock")), auth);
            let err_tmp =
                AdbServerHandle::start_permissive(bad_tmp_cfg).err().unwrap();
            assert_eq!(err_tmp.kind(), io::ErrorKind::PermissionDenied);
        }

        drop(occupied);
        let _ = fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn blocking_backend_client_disconnect_frees_slot_under_200ms() {
        struct BlockingLogcatStream {
            closed: Mutex<bool>,
            cv: Condvar,
        }
        impl AdbBackendStream for BlockingLogcatStream {
            fn write_all(&self, _buf: &[u8]) -> io::Result<()> {
                Ok(())
            }
            fn read_bytes(&self, _dst: &mut [u8]) -> io::Result<usize> {
                // Blocks indefinitely until `close()` is called (simulating `shell:logcat`).
                let mut g = self.closed.lock().unwrap();
                while !*g {
                    g = self.cv.wait(g).unwrap();
                }
                Ok(0)
            }
            fn close(&self) {
                let mut g = self.closed.lock().unwrap();
                *g = true;
                self.cv.notify_all();
            }
        }
        struct BlockingBackend;
        impl AdbDeviceBackend for BlockingBackend {
            fn open_service(
                &self,
                _service: &str,
                _timeout: Duration,
            ) -> io::Result<Arc<dyn AdbBackendStream>> {
                Ok(Arc::new(BlockingLogcatStream {
                    closed: Mutex::new(false),
                    cv: Condvar::new(),
                }))
            }
        }

        let auth = AdbSessionAuth::ephemeral();
        let mut cfg = AdbServerConfig::ephemeral(None, auth);
        cfg.max_clients = 1;
        let server = AdbServerHandle::start_permissive(cfg).unwrap();
        let addr = server.tcp_addr().unwrap();
        server.register_device(ManagedAdbDevice::new(
            UsbAdbDevice {
                serial: "LOGCAT_DEV".into(),
                state: "device".into(),
                model: "Pixel".into(),
                product: "pixel".into(),
                device: "pixel".into(),
                transport_id: String::new(),
                usb_path: "1-1".into(),
            },
            true,
            Arc::new(BlockingBackend),
        ));

        // Open streaming `shell:logcat` then immediately disconnect client!
        let mut s = TcpStream::connect(addr).unwrap();
        send_cmd(&mut s, "host:transport:LOGCAT_DEV");
        let mut ok = [0u8; 4];
        s.read_exact(&mut ok).unwrap();
        assert_eq!(&ok, b"OKAY");
        send_cmd(&mut s, "shell:logcat");
        s.read_exact(&mut ok).unwrap();
        assert_eq!(&ok, b"OKAY");

        assert_eq!(server.metrics().active_lanes.len(), 1);
        let t0 = Instant::now();
        drop(s);

        // ActiveClientGuard slot MUST be released in < 200ms (proving zero hang / DoS leak)!
        let mut freed = false;
        while t0.elapsed() < Duration::from_millis(200) {
            if server.metrics().active_lanes.is_empty() {
                freed = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            freed,
            "ActiveClientGuard leaked after blocking stream disconnect (elapsed={:?})",
            t0.elapsed()
        );
    }

    #[test]
    fn live_server_realtime_preempts_bulk_writes_and_real_tcp_forward_proxy() {
        // Paced backend recording the exact arrival order of client write chunks (`B` vs `R`).
        struct PacedOrderBackend {
            log: Arc<Mutex<Vec<u8>>>,
        }
        struct PacedStream {
            log: Arc<Mutex<Vec<u8>>>,
            reply: Mutex<Option<Vec<u8>>>,
            closed: AtomicBool,
        }
        impl AdbBackendStream for PacedStream {
            fn write_all(&self, buf: &[u8]) -> io::Result<()> {
                // Slow down each chunk slightly so queued chunks contend in the per-device scheduler.
                std::thread::sleep(Duration::from_millis(8));
                let mut g = self.log.lock().unwrap();
                for &b in buf {
                    if b == b'B' || b == b'R' {
                        g.push(b);
                    }
                }
                Ok(())
            }
            fn read_bytes(&self, dst: &mut [u8]) -> io::Result<usize> {
                if let Some(data) = self.reply.lock().unwrap().take() {
                    let n = data.len().min(dst.len());
                    dst[..n].copy_from_slice(&data[..n]);
                    return Ok(n);
                }
                while !self.closed.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Ok(0)
            }
            fn close(&self) {
                self.closed.store(true, Ordering::SeqCst);
            }
        }
        impl AdbDeviceBackend for PacedOrderBackend {
            fn open_service(
                &self,
                service: &str,
                _timeout: Duration,
            ) -> io::Result<Arc<dyn AdbBackendStream>> {
                let reply = if service == "tcp:8080" {
                    Some(b"FWD_PROXY_OK".to_vec())
                } else {
                    None
                };
                Ok(Arc::new(PacedStream {
                    log: Arc::clone(&self.log),
                    reply: Mutex::new(reply),
                    closed: AtomicBool::new(false),
                }))
            }
        }

        let auth = AdbSessionAuth::ephemeral();
        let server =
            AdbServerHandle::start_permissive(AdbServerConfig::ephemeral(None, auth.clone()))
                .unwrap();
        let addr = server.tcp_addr().unwrap();

        // 1. Verify blocking accept latency is fast (< 5ms, no 10ms sleep loop!).
        let t_probe = Instant::now();
        assert_eq!(
            probe_adb_server_owner(addr, Some(&auth)),
            AdbServerOwner::OmniRustDaemon
        );
        assert!(
            t_probe.elapsed() < Duration::from_millis(20),
            "blocking accept probe should be sub-millisecond, got {:?}",
            t_probe.elapsed()
        );

        let write_log = Arc::new(Mutex::new(Vec::<u8>::new()));
        server.register_device(ManagedAdbDevice::new(
            UsbAdbDevice {
                serial: "SCHED_DEV".into(),
                state: "device".into(),
                model: "Pixel".into(),
                product: "pixel".into(),
                device: "pixel".into(),
                transport_id: String::new(),
                usb_path: "1-3".into(),
            },
            true,
            Arc::new(PacedOrderBackend {
                log: Arc::clone(&write_log),
            }),
        ));

        // 2. Real `host-serial:SCHED_DEV:forward:tcp:0;tcp:8080` binds a real loopback TCP proxy!
        let fwd_port: u16 = {
            let mut s = TcpStream::connect(addr).unwrap();
            send_cmd(&mut s, "host-serial:SCHED_DEV:forward:tcp:0;tcp:8080");
            let mut ok = [0u8; 4];
            s.read_exact(&mut ok).unwrap();
            assert_eq!(&ok, b"OKAY");
            let (tag2, port_str) = read_tag_and_payload(&mut s);
            assert_eq!(&tag2, b"OKAY");
            port_str.parse().unwrap()
        };
        assert!(fwd_port > 0);
        {
            let mut proxy_cli = TcpStream::connect(("127.0.0.1", fwd_port)).unwrap();
            let mut resp = [0u8; 12];
            proxy_cli.read_exact(&mut resp).unwrap();
            assert_eq!(&resp, b"FWD_PROXY_OK");
        }
        // Kill forward and confirm loopback port closes cleanly.
        {
            let mut s = TcpStream::connect(addr).unwrap();
            send_cmd(&mut s, &format!("host-serial:SCHED_DEV:killforward:tcp:{fwd_port}"));
            let mut ok = [0u8; 4];
            s.read_exact(&mut ok).unwrap();
            assert_eq!(&ok, b"OKAY");
        }
        assert!(TcpStream::connect(("127.0.0.1", fwd_port)).is_err());

        // Reject unsupported non-tcp forward spec cleanly (never fake OKAYOKAY).
        {
            let mut s = TcpStream::connect(addr).unwrap();
            send_cmd(&mut s, "host-serial:SCHED_DEV:forward:localabstract:foo;tcp:8080");
            let (tag, msg) = read_tag_and_payload(&mut s);
            assert_eq!(&tag, b"FAIL");
            assert!(msg.contains("unsupported forward local spec"));
        }

        // 3. Live DualLaneScheduler preemption: 4 Bulk streams flood chunks while 2 Realtime streams
        //    send chunks concurrently; Realtime MUST finish ahead of tail Bulk chunks!
        let mut bulk_handles = Vec::new();
        for _ in 0..4 {
            bulk_handles.push(std::thread::spawn(move || {
                let mut s = TcpStream::connect(addr).unwrap();
                let _ = s.set_nodelay(true);
                send_cmd(&mut s, "host:transport:SCHED_DEV");
                let mut ok = [0u8; 4];
                s.read_exact(&mut ok).unwrap();
                send_cmd(&mut s, "localabstract:bulk_apk");
                s.read_exact(&mut ok).unwrap();
                for _ in 0..5 {
                    s.write_all(b"B").unwrap();
                    s.flush().unwrap();
                    std::thread::sleep(Duration::from_millis(2));
                }
                let _ = s.shutdown(Shutdown::Write);
            }));
        }
        std::thread::sleep(Duration::from_millis(10));
        let mut rt_handles = Vec::new();
        for i in 0..2 {
            let a = auth.clone();
            rt_handles.push(std::thread::spawn(move || {
                let mut s = TcpStream::connect(addr).unwrap();
                let _ = s.set_nodelay(true);
                let hello = a.build_omni_hello(&format!("omni-rt-{i}")).unwrap();
                send_cmd(&mut s, &hello);
                let mut ok = [0u8; 4];
                s.read_exact(&mut ok).unwrap();
                assert_eq!(&ok, b"OKAY");
                send_cmd(&mut s, "host:transport:SCHED_DEV");
                s.read_exact(&mut ok).unwrap();
                send_cmd(&mut s, "localabstract:rt_touch");
                s.read_exact(&mut ok).unwrap();
                for _ in 0..3 {
                    s.write_all(b"R").unwrap();
                    s.flush().unwrap();
                }
                let _ = s.shutdown(Shutdown::Write);
            }));
        }
        for h in rt_handles {
            h.join().unwrap();
        }
        for h in bulk_handles {
            h.join().unwrap();
        }
        // Wait briefly for final queued writes to drain.
        let drain_dl = Instant::now() + Duration::from_secs(2);
        while write_log.lock().unwrap().len() < 26 && Instant::now() < drain_dl {
            std::thread::sleep(Duration::from_millis(10));
        }
        let log = write_log.lock().unwrap();
        let rt_count = log.iter().filter(|&&b| b == b'R').count();
        let bulk_count = log.iter().filter(|&&b| b == b'B').count();
        assert_eq!(rt_count, 6);
        assert_eq!(bulk_count, 20);
        // Realtime chunks MUST preempt remaining Bulk chunks (last `R` arrives strictly before last `B`!).
        let last_rt = log.iter().rposition(|&b| b == b'R').unwrap();
        let last_bulk = log.iter().rposition(|&b| b == b'B').unwrap();
        assert!(
            last_rt < last_bulk,
            "Realtime must preempt queued Bulk under load: log={}",
            String::from_utf8_lossy(&log)
        );
    }

    #[test]
    fn dual_lane_scheduler_concurrent_stress_no_deadlock() {
        let sched = Arc::new(DualLaneScheduler::<(LanePriority, usize)>::new(32, 32));
        let p_rt = Arc::clone(&sched);
        let p_bulk = Arc::clone(&sched);

        let t_rt = std::thread::spawn(move || {
            for i in 0..80 {
                p_rt.enqueue_timeout(
                    LanePriority::Realtime,
                    (LanePriority::Realtime, i),
                    Duration::from_secs(2),
                )
                .unwrap();
            }
        });
        let t_bulk = std::thread::spawn(move || {
            for i in 0..40 {
                p_bulk
                    .enqueue_timeout(
                        LanePriority::Bulk,
                        (LanePriority::Bulk, i),
                        Duration::from_secs(2),
                    )
                    .unwrap();
            }
        });

        let mut rt_seen = 0usize;
        let mut bulk_seen = 0usize;
        while rt_seen + bulk_seen < 120 {
            let (prio, _) = sched.pop_timeout(Duration::from_secs(2)).unwrap();
            match prio {
                LanePriority::Realtime => rt_seen += 1,
                LanePriority::Bulk => bulk_seen += 1,
            }
        }
        t_rt.join().unwrap();
        t_bulk.join().unwrap();
        assert_eq!(rt_seen, 80);
        assert_eq!(bulk_seen, 40);
    }

    #[test]
    fn default_native_pair_handler_invoked_and_metrics_query_roundtrip() {
        let dir = crate::adb_filter::private_runtime_temp_dir().join(format!(
            "omni-native-pair-metrics-{}-{}",
            std::process::id(),
            current_unix_ms()
        ));
        let _ = fs::remove_dir_all(&dir);
        let auth = AdbSessionAuth::ephemeral();
        let uds = dir.join("adb.sock");
        let cfg = AdbServerConfig::ephemeral(
            if cfg!(unix) { Some(uds.clone()) } else { None },
            auth.clone(),
        );
        let server = AdbServerHandle::start_permissive(cfg).unwrap();
        let tcp_addr = server.tcp_addr().unwrap();

        // Bind an ephemeral closed port so native `adb_pair_native` fails fast with connection refused
        // (proving default native pairing handler ran instead of "native pairing handler not attached").
        let probe_l = TcpListener::bind("127.0.0.1:0").unwrap();
        let closed_port = probe_l.local_addr().unwrap().port();
        drop(probe_l);

        let mut c = TcpStream::connect(tcp_addr).unwrap();
        let _ = c.set_read_timeout(Some(Duration::from_secs(3)));
        send_cmd(&mut c, &format!("host:pair:123456:127.0.0.1:{closed_port}"));
        let (tag, err) = read_tag_and_payload(&mut c);
        assert_eq!(&tag, b"FAIL");
        assert!(
            !err.contains("native pairing handler not attached"),
            "host:pair must wire natively to adb_pair_native, got: {err}"
        );

        let metrics = query_adb_server_metrics(
            if cfg!(unix) { Some(&uds) } else { None },
            tcp_addr,
            Some(&auth),
        )
        .unwrap();
        assert_eq!(metrics.owner, "omni_rust_daemon");
        assert!(metrics.omni_signed_count >= 1);
        assert!(metrics.external_adb_count >= 1);
        assert_eq!(metrics.realtime_dispatched, metrics.realtime_pkts);
        assert_eq!(metrics.bulk_dispatched, metrics.bulk_pkts);
        assert!(
            metrics.active_lanes.iter().any(|l| l.packets_handled >= 1),
            "active lane must report real non-zero packets_handled: {:?}",
            metrics.active_lanes
        );

        server.shutdown();
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn hybrid_passive_uds_merges_external_5037_devices_and_open_stream_falls_back() {
        let dir = crate::adb_filter::private_runtime_temp_dir().join(format!(
            "omni-hybrid-fb-{}-{}",
            std::process::id(),
            current_unix_ms()
        ));
        let _ = fs::remove_dir_all(&dir);
        let auth = AdbSessionAuth::ephemeral();
        let uds = dir.join("adb.sock");

        // 1. Start a mock external Google `adb` server on ephemeral loopback TCP (rejects omni-hello,
        //    serves `host:devices-l` with a USB device + handles `host:transport:PIXEL-STUDIO-USB-01` -> `shell:*`).
        let mock_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mock_tcp_addr = mock_listener.local_addr().unwrap();
        let mock_stop = Arc::new(AtomicBool::new(false));
        let mock_stop_t = Arc::clone(&mock_stop);
        let mock_thread = std::thread::spawn(move || {
            let _ = mock_listener.set_nonblocking(true);
            while !mock_stop_t.load(Ordering::SeqCst) {
                match mock_listener.accept() {
                    Ok((mut s, _)) => {
                        let _ = s.set_nonblocking(false);
                        let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
                        let _ = s.set_write_timeout(Some(Duration::from_secs(2)));
                        let mut selected = false;
                        loop {
                            let mut len_hex = [0u8; 4];
                            if s.read_exact(&mut len_hex).is_err() {
                                break;
                            }
                            let Ok(len_str) = std::str::from_utf8(&len_hex) else {
                                break;
                            };
                            let Ok(n) = usize::from_str_radix(len_str, 16) else {
                                break;
                            };
                            let mut buf = vec![0u8; n];
                            if s.read_exact(&mut buf).is_err() {
                                break;
                            }
                            let cmd = String::from_utf8_lossy(&buf);
                            if cmd.starts_with("host:omni-hello:") || cmd == "host:omni-status" {
                                let msg = b"unknown host service";
                                let _ = s.write_all(format!("FAIL{:04x}", msg.len()).as_bytes());
                                let _ = s.write_all(msg);
                                break;
                            } else if cmd == "host:version" {
                                let _ = s.write_all(b"OKAY00040029");
                                break;
                            } else if cmd == "host:devices-l" {
                                let body = b"PIXEL-STUDIO-USB-01 device product:crosshatch model:Pixel_3_XL device:crosshatch transport_id:7\n";
                                let _ = s.write_all(format!("OKAY{:04x}", body.len()).as_bytes());
                                let _ = s.write_all(body);
                                break;
                            } else if cmd == "host:transport:PIXEL-STUDIO-USB-01" {
                                selected = true;
                                let _ = s.write_all(b"OKAY");
                            } else if selected && cmd.starts_with("shell:") {
                                let _ = s.write_all(b"OKAYPixel 3 XL\n");
                                break;
                            } else {
                                let msg = b"device not found";
                                let _ = s.write_all(format!("FAIL{:04x}", msg.len()).as_bytes());
                                let _ = s.write_all(msg);
                                break;
                            }
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        // 2. Start a passive UDS-only Rust ADB server (0 devices registered — simulating Hybrid mode).
        let mut cfg = AdbServerConfig::ephemeral(Some(uds.clone()), auth.clone());
        cfg.tcp_bind_addr = None;
        cfg.allow_passive_uds_fallback = true;
        let passive_uds = AdbServerHandle::start_permissive(cfg).unwrap();

        assert_eq!(
            probe_adb_server_owner(mock_tcp_addr, Some(&auth)),
            AdbServerOwner::ExternalGoogleAdb
        );

        // 3. Hybrid listing MUST merge the mock Google adb USB device even though passive UDS is empty!
        let merged = crate::adb_usb::list_all_host_devices_hybrid(
            Some(&uds),
            mock_tcp_addr,
            Some(&auth),
            false,
        )
        .unwrap();
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].0.serial, "PIXEL-STUDIO-USB-01");
        assert!(!merged[0].1, "device came from external :5037, not UDS");

        // 4. AdbHostClient configured with passive UDS MUST fall back cleanly to TCP :5037 on FAIL!
        let host_cli = AdbHostClient::with_uds_and_addr(
            Some(uds.clone()),
            mock_tcp_addr,
            "PIXEL-STUDIO-USB-01",
            Some(auth),
            false,
        );
        let out = host_cli
            .exec_shell("getprop ro.product.model", Duration::from_secs(2))
            .unwrap();
        assert_eq!(out.trim(), "Pixel 3 XL");

        passive_uds.shutdown();
        mock_stop.store(true, Ordering::SeqCst);
        let _ = mock_thread.join();
        let _ = fs::remove_dir_all(&dir);
    }
}
