use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use pixel_core::adb::AdbTcpClient;
use pixel_core::adb_crypto::AdbCrypto;
use pixel_core::adb_usb::{AdbByteStream, AdbHostClient, UsbAdbDevice, list_all_host_devices_at};
use pixel_core::continuity::NotificationPayload;
use pixel_core::discovery::{DeviceStore, SavedDevice, probe_tcp_port};
use serde_json::Value;

use crate::bridge::{
    ActionOutcome, BridgeError, BridgeResult, DeviceBridge, DeviceSnapshot, MockDeviceBridge,
    OrientationMode, ScreenshotData, SecureUiTree,
};

const DISCOVERY_TTL: Duration = Duration::from_secs(3);
const HEALTH_TTL: Duration = Duration::from_millis(2_500);
const NOTIFS_TTL: Duration = Duration::from_secs(3);
const APPS_TTL: Duration = Duration::from_secs(30);
const STREAM_HEALTH_GRACE: Duration = Duration::from_secs(5);
const SHELL_TIMEOUT: Duration = Duration::from_millis(3_500);
const SCREENCAP_TIMEOUT: Duration = Duration::from_secs(6);
const MAX_SCREENCAP_BYTES: usize = 16 * 1024 * 1024;
const DEFAULT_ADB_HOST_PORT: u16 = 5037;

const BATCH_HEALTH_CMD: &str = concat!(
    "echo '===BAT==='; dumpsys battery 2>/dev/null; ",
    "echo '===MEM==='; head -n 4 /proc/meminfo 2>/dev/null; ",
    "echo '===WIFI==='; (cmd wifi status 2>/dev/null | grep -m 3 -E 'RSSI:|WifiInfo') || ",
    "(dumpsys wifi 2>/dev/null | grep -m 2 'mWifiInfo'); ",
    "echo '===WIN==='; wm size 2>/dev/null; ",
    "echo '===KG==='; dumpsys window policy 2>/dev/null | grep -m 2 -E 'showing=|isStatusBarKeyguard|mShowingLockscreen'"
);

const NOTIFS_CMD: &str = concat!(
    "(dumpsys notification --noredact 2>/dev/null || dumpsys notification 2>/dev/null) ",
    "| grep -E 'NotificationRecord\\(|android\\.title=|android\\.text=|android\\.subText=' ",
    "| head -n 140"
);

/// Parsed Android telemetry extracted from batched ADB shell commands.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedAdbHealth {
    pub battery_pct: Option<u8>,
    pub temp_tenths_c: Option<i16>,
    pub free_ram_mb: Option<u32>,
    pub wifi_rssi: Option<i8>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub keyguard_locked: Option<bool>,
}

#[derive(Debug, Clone)]
enum AdbRouteKind {
    HostAdb {
        adb_serial: String,
        ip: String,
        port: u16,
    },
    DirectTcp {
        ip: String,
        port: u16,
    },
}

#[derive(Clone)]
struct AdbDeviceRoute {
    kind: AdbRouteKind,
    tcp_client: Option<Arc<AdbTcpClient>>,
    last_health_at: Option<Instant>,
    last_notifs_at: Option<Instant>,
    last_apps_at: Option<Instant>,
}

#[derive(Default)]
struct LiveAdbState {
    routes: BTreeMap<String, AdbDeviceRoute>,
    aliases: BTreeMap<String, String>,
    stream_health_at: BTreeMap<String, Instant>,
    last_discovery: Option<Instant>,
}

/// Live Android [`DeviceBridge`] combining cached mirror stream data ([`MockDeviceBridge`])
/// with automatic pure-Rust ADB discovery, real telemetry polling, notifications, screenshots,
/// and input/control dispatch over USB/Wi-Fi ADB.
#[derive(Clone)]
pub struct LiveAdbDeviceBridge {
    inner: MockDeviceBridge,
    state: Arc<Mutex<LiveAdbState>>,
    adb_host_addr: SocketAddr,
    enable_host_adb: bool,
    load_saved_stores: bool,
}

impl fmt::Debug for LiveAdbDeviceBridge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let route_count = self
            .state
            .lock()
            .map_or(0, |s| s.routes.len());
        f.debug_struct("LiveAdbDeviceBridge")
            .field("adb_host_addr", &self.adb_host_addr)
            .field("enable_host_adb", &self.enable_host_adb)
            .field("route_count", &route_count)
            .field("inner", &self.inner)
            .finish()
    }
}

impl Default for LiveAdbDeviceBridge {
    fn default() -> Self {
        Self::new_default()
    }
}

impl LiveAdbDeviceBridge {
    /// Creates a [`LiveAdbDeviceBridge`] reading default Rust & Swift saved-device stores and
    /// probing `127.0.0.1:5037` / direct TCP ADB endpoints lazily.
    #[must_use]
    pub fn new_default() -> Self {
        Self::with_inner(MockDeviceBridge::new())
    }

    /// Wraps an existing [`MockDeviceBridge`] so live mirror streams and ADB polling share state.
    #[must_use]
    pub fn with_inner(inner: MockDeviceBridge) -> Self {
        Self {
            inner,
            state: Arc::new(Mutex::new(LiveAdbState::default())),
            adb_host_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), DEFAULT_ADB_HOST_PORT),
            enable_host_adb: true,
            load_saved_stores: true,
        }
    }

    /// Creates a hermetic test instance bypassing local disk device stores and/or `host:5037`.
    #[cfg(test)]
    pub(crate) fn for_tests(
        inner: MockDeviceBridge,
        adb_host_addr: SocketAddr,
        enable_host_adb: bool,
        load_saved_stores: bool,
    ) -> Self {
        Self {
            inner,
            state: Arc::new(Mutex::new(LiveAdbState::default())),
            adb_host_addr,
            enable_host_adb,
            load_saved_stores,
        }
    }

    /// Borrows the underlying [`MockDeviceBridge`] store.
    #[must_use]
    pub const fn inner(&self) -> &MockDeviceBridge {
        &self.inner
    }

    /// Records that an active mirror control stream pushed fresh telemetry for `device_id`.
    pub fn note_stream_health(&self, device_id: &str) {
        let key = self.resolve_alias(device_id);
        let mut st = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        st.stream_health_at.insert(key, Instant::now());
    }

    fn resolve_alias(&self, device_id: &str) -> String {
        let trimmed = device_id.trim();
        if trimmed.is_empty() {
            return String::new();
        }
        let st = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        st.aliases
            .get(trimmed)
            .cloned()
            .unwrap_or_else(|| trimmed.to_owned())
    }

    fn stream_touched_recently(&self, canonical_id: &str) -> bool {
        let st = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        st.stream_health_at
            .get(canonical_id)
            .is_some_and(|t| t.elapsed() < STREAM_HEALTH_GRACE)
    }

    fn refresh_devices_if_stale(&self, force: bool) {
        let should_scan = {
            let st = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            force
                || st
                    .last_discovery
                    .is_none_or(|t| t.elapsed() >= DISCOVERY_TTL)
        };
        if !should_scan {
            return;
        }

        let saved_devices = if self.load_saved_stores {
            load_all_saved_devices()
        } else {
            Vec::new()
        };

        let host_devices: Vec<UsbAdbDevice> = if self.enable_host_adb {
            list_all_host_devices_at(self.adb_host_addr, false).unwrap_or_default()
        } else {
            Vec::new()
        };

        let mut seen_online = BTreeSet::<String>::new();
        let mut updated_routes = BTreeMap::<String, AdbDeviceRoute>::new();
        let mut new_aliases = Vec::<(String, String)>::new();

        // 1. Register ready devices reported by ADB host daemon (preferring USB over TCP when both exist).
        for hd in &host_devices {
            if !hd.is_ready() {
                continue;
            }
            let (hd_ip, hd_port) = split_adb_host_port(&hd.serial);
            let is_usb = hd_ip.is_empty();
            let matched_saved = match_saved_device(&saved_devices, &hd.serial, &hd_ip, hd_port);

            let canonical_id = matched_saved
                .as_ref()
                .and_then(|s| non_empty(&s.serial))
                .or_else(|| if is_usb { Some(hd.serial.clone()) } else { None })
                .unwrap_or_else(|| hd.serial.clone());

            let name = matched_saved
                .as_ref()
                .and_then(|s| friendly_name(&s.name))
                .or_else(|| friendly_name(&hd.model))
                .or_else(|| non_empty(&hd.product))
                .unwrap_or_else(|| canonical_id.clone());

            let model = matched_saved
                .as_ref()
                .and_then(|s| normalize_android_version(&s.android_version))
                .or_else(|| friendly_name(&hd.model))
                .unwrap_or_else(|| "Android".to_owned());

            let eff_ip = if !hd_ip.is_empty() {
                hd_ip.clone()
            } else {
                matched_saved.as_ref().map_or_else(String::new, |s| s.ip.clone())
            };
            let eff_port = if hd_port > 0 {
                hd_port
            } else {
                matched_saved.as_ref().map_or(5555, |s| s.port)
            };

            let snap = DeviceSnapshot {
                serial: canonical_id.clone(),
                name,
                model,
                ip: eff_ip.clone(),
                port: eff_port,
                online: true,
                ..DeviceSnapshot::default()
            };
            self.inner.upsert_device_metadata(snap);
            seen_online.insert(canonical_id.clone());

            new_aliases.push((canonical_id.clone(), canonical_id.clone()));
            new_aliases.push((hd.serial.clone(), canonical_id.clone()));
            if !eff_ip.is_empty() {
                new_aliases.push((eff_ip.clone(), canonical_id.clone()));
                if eff_port > 0 {
                    new_aliases.push((format_host_port(&eff_ip, eff_port), canonical_id.clone()));
                }
            }

            let replace_route = match updated_routes.get(&canonical_id) {
                None => true,
                Some(existing) => {
                    is_usb
                        && !matches!(
                            &existing.kind,
                            AdbRouteKind::HostAdb { adb_serial, .. } if !adb_serial.contains(':')
                        )
                }
            };
            if replace_route {
                updated_routes.insert(
                    canonical_id.clone(),
                    AdbDeviceRoute {
                        kind: AdbRouteKind::HostAdb {
                            adb_serial: hd.serial.clone(),
                            ip: eff_ip,
                            port: eff_port,
                        },
                        tcp_client: None,
                        last_health_at: None,
                        last_notifs_at: None,
                        last_apps_at: None,
                    },
                );
            }
        }

        // 2. Check saved devices not yet marked online: probe TCP endpoints concurrently (220ms).
        let mut offline_candidates: Vec<(String, SavedDevice)> = Vec::new();
        for s in &saved_devices {
            let cid = canonical_id_for_saved(s);
            if cid.is_empty() || seen_online.contains(&cid) {
                continue;
            }
            new_aliases.push((cid.clone(), cid.clone()));
            if !s.ip.trim().is_empty() && s.port > 0 {
                let hp = format_host_port(&s.ip, s.port);
                new_aliases.push((hp, cid.clone()));
                new_aliases.push((s.ip.trim().to_owned(), cid.clone()));
                if offline_candidates.len() < 8 {
                    offline_candidates.push((cid.clone(), s.clone()));
                }
            }
            let stream_online = self.stream_touched_recently(&cid);
            let mut snap = DeviceSnapshot::from_saved_device(s);
            snap.serial = cid;
            snap.online = stream_online;
            self.inner.upsert_device_metadata(snap);
        }

        let probed: Vec<(String, SavedDevice, bool)> = std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(offline_candidates.len());
            for (cid, s) in offline_candidates {
                handles.push(scope.spawn(move || {
                    let ok = probe_tcp_port(&s.ip, s.port, 220);
                    (cid, s, ok)
                }));
            }
            handles
                .into_iter()
                .filter_map(|h| h.join().ok())
                .collect()
        });

        for (cid, s, ok) in probed {
            if !ok {
                continue;
            }
            seen_online.insert(cid.clone());
            let mut snap = DeviceSnapshot::from_saved_device(&s);
            snap.serial = cid.clone();
            snap.online = true;
            self.inner.upsert_device_metadata(snap);
            updated_routes.insert(
                cid,
                AdbDeviceRoute {
                    kind: AdbRouteKind::DirectTcp {
                        ip: s.ip.clone(),
                        port: s.port,
                    },
                    tcp_client: None,
                    last_health_at: None,
                    last_notifs_at: None,
                    last_apps_at: None,
                },
            );
        }

        // 3. Reconcile routes & mark vanished ADB devices offline unless recently updated by stream.
        let mut vanished_ids = Vec::new();
        {
            let mut st = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            st.last_discovery = Some(Instant::now());
            for (k, v) in new_aliases {
                st.aliases.insert(k, v);
            }
            for (cid, mut route) in updated_routes {
                if let Some(prev) = st.routes.get(&cid) {
                    route.last_health_at = prev.last_health_at;
                    route.last_notifs_at = prev.last_notifs_at;
                    route.last_apps_at = prev.last_apps_at;
                    if matches!(
                        (&prev.kind, &route.kind),
                        (
                            AdbRouteKind::DirectTcp { ip: ip1, port: p1 },
                            AdbRouteKind::DirectTcp { ip: ip2, port: p2 }
                        ) if ip1 == ip2 && p1 == p2
                    ) {
                        route.tcp_client = prev.tcp_client.clone();
                    }
                }
                st.routes.insert(cid, route);
            }
            let tracked: Vec<String> = st.routes.keys().cloned().collect();
            for cid in tracked {
                if !seen_online.contains(&cid) {
                    st.routes.remove(&cid);
                    let keep_stream = st
                        .stream_health_at
                        .get(&cid)
                        .is_some_and(|t| t.elapsed() < STREAM_HEALTH_GRACE);
                    if !keep_stream {
                        vanished_ids.push(cid);
                    }
                }
            }
        }
        for cid in vanished_ids {
            self.inner.update_snapshot(&cid, |s| s.online = false);
        }
    }

    fn route_for(&self, canonical_id: &str) -> Option<AdbDeviceRoute> {
        let st = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        st.routes.get(canonical_id).cloned()
    }

    fn cache_tcp_client(&self, canonical_id: &str, client: Option<Arc<AdbTcpClient>>) {
        let mut st = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(route) = st.routes.get_mut(canonical_id) {
            route.tcp_client = client;
        }
    }

    fn exec_shell_direct_tcp(
        &self,
        canonical_id: &str,
        ip: &str,
        port: u16,
        cmd: &str,
        timeout: Duration,
    ) -> Result<String, String> {
        if let Some(cached) = self.route_for(canonical_id).and_then(|r| r.tcp_client) {
            if let Ok(out) = cached.exec_shell(cmd, timeout) {
                return Ok(out);
            }
            self.cache_tcp_client(canonical_id, None);
        }
        let (crypto, _) = AdbCrypto::load_default_or_create()
            .map_err(|e| format!("ADB crypto init failed: {e}"))?;
        let client = AdbTcpClient::connect(ip, port, &crypto, Duration::from_secs(3), None)
            .map_err(|e| format!("ADB TCP connect {ip}:{port} failed: {e}"))?;
        let arc = Arc::new(client);
        self.cache_tcp_client(canonical_id, Some(Arc::clone(&arc)));
        arc.exec_shell(cmd, timeout)
            .map_err(|e| format!("ADB TCP shell `{cmd}` failed: {e}"))
    }

    fn exec_shell_for(
        &self,
        canonical_id: &str,
        cmd: &str,
        timeout: Duration,
    ) -> Result<String, String> {
        let Some(route) = self.route_for(canonical_id) else {
            return Err(format!("device `{canonical_id}` has no active ADB route"));
        };
        match route.kind {
            AdbRouteKind::HostAdb {
                adb_serial,
                ip,
                port,
            } => {
                let host_client =
                    AdbHostClient::with_addr(self.adb_host_addr, adb_serial.clone(), false);
                match host_client.exec_shell(cmd, timeout) {
                    Ok(out) => Ok(out),
                    Err(host_err) => {
                        if !ip.is_empty() && port > 0 && port == 5555 {
                            self.exec_shell_direct_tcp(canonical_id, &ip, port, cmd, timeout)
                                .map_err(|tcp_err| format!("{host_err}; fallback TCP: {tcp_err}"))
                        } else {
                            Err(format!("ADB host shell failed on `{adb_serial}`: {host_err}"))
                        }
                    }
                }
            }
            AdbRouteKind::DirectTcp { ip, port } => {
                self.exec_shell_direct_tcp(canonical_id, &ip, port, cmd, timeout)
            }
        }
    }

    fn exec_raw_stream_for(
        &self,
        canonical_id: &str,
        destination: &str,
        timeout: Duration,
    ) -> Result<Vec<u8>, String> {
        let Some(route) = self.route_for(canonical_id) else {
            return Err(format!("device `{canonical_id}` has no active ADB route"));
        };
        let stream: AdbByteStream = match route.kind {
            AdbRouteKind::HostAdb { adb_serial, .. } => {
                let host_client = AdbHostClient::with_addr(self.adb_host_addr, adb_serial, false);
                let hs = host_client
                    .open_stream(destination, timeout)
                    .map_err(|e| format!("open `{destination}` failed: {e}"))?;
                hs.set_read_timeout(Some(timeout));
                AdbByteStream::Host(hs)
            }
            AdbRouteKind::DirectTcp { ip, port } => {
                let tcp_arc = if let Some(cached) = route.tcp_client {
                    cached
                } else {
                    let (crypto, _) = AdbCrypto::load_default_or_create()
                        .map_err(|e| format!("ADB crypto init failed: {e}"))?;
                    let c = Arc::new(
                        AdbTcpClient::connect(&ip, port, &crypto, Duration::from_secs(3), None)
                            .map_err(|e| format!("ADB TCP connect {ip}:{port} failed: {e}"))?,
                    );
                    self.cache_tcp_client(canonical_id, Some(Arc::clone(&c)));
                    c
                };
                let s = tcp_arc
                    .open_stream(destination, timeout)
                    .map_err(|e| format!("open `{destination}` failed: {e}"))?;
                AdbByteStream::Tcp(s)
            }
        };

        let deadline = Instant::now() + timeout;
        let mut out = Vec::with_capacity(64 * 1024);
        let mut chunk = [0u8; 16 * 1024];
        loop {
            let n = match &stream {
                AdbByteStream::Host(h) => h
                    .read_bytes(&mut chunk)
                    .map_err(|e| format!("read `{destination}` failed: {e}"))?,
                AdbByteStream::Tcp(t) => t
                    .read_bytes_timeout(&mut chunk, deadline)
                    .map_err(|e| format!("read `{destination}` timeout/failed: {e}"))?,
            };
            if n == 0 {
                break;
            }
            if out.len() + n > MAX_SCREENCAP_BYTES {
                stream.close();
                return Err(format!("stream `{destination}` exceeded {MAX_SCREENCAP_BYTES} bytes"));
            }
            out.extend_from_slice(&chunk[..n]);
        }
        stream.close();
        Ok(out)
    }

    fn refresh_health_if_stale(&self, canonical_id: &str, force: bool) {
        if !force && self.stream_touched_recently(canonical_id) {
            return;
        }
        let need_poll = {
            let st = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match st.routes.get(canonical_id) {
                None => false,
                Some(r) => {
                    force
                        || r.last_health_at
                            .is_none_or(|t| t.elapsed() >= HEALTH_TTL)
                }
            }
        };
        if !need_poll {
            return;
        }

        if let Ok(raw) = self.exec_shell_for(canonical_id, BATCH_HEALTH_CMD, SHELL_TIMEOUT) {
            let parsed = parse_adb_health_output(&raw);
            self.inner.update_snapshot(canonical_id, |snap| {
                snap.online = true;
                if let Some(b) = parsed.battery_pct {
                    snap.battery_pct = b;
                }
                if let Some(t) = parsed.temp_tenths_c {
                    snap.temp_tenths_c = t;
                }
                if let Some(r) = parsed.free_ram_mb {
                    snap.free_ram_mb = r;
                }
                if let Some(rssi) = parsed.wifi_rssi {
                    snap.wifi_rssi = rssi;
                }
                if let (Some(w), Some(h)) = (parsed.width, parsed.height) {
                    snap.width = w;
                    snap.height = h;
                }
                if let Some(kg) = parsed.keyguard_locked {
                    snap.keyguard_locked = kg;
                }
            });
            let mut st = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(route) = st.routes.get_mut(canonical_id) {
                route.last_health_at = Some(Instant::now());
            }
        }
    }

    fn refresh_notifications_if_stale(&self, canonical_id: &str) {
        let need_poll = {
            let st = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match st.routes.get(canonical_id) {
                None => false,
                Some(r) => r.last_notifs_at.is_none_or(|t| t.elapsed() >= NOTIFS_TTL),
            }
        };
        if !need_poll {
            return;
        }
        if let Ok(raw) = self.exec_shell_for(canonical_id, NOTIFS_CMD, SHELL_TIMEOUT) {
            let notifs = parse_adb_notifications_output(&raw);
            self.inner.set_notifications(canonical_id, notifs);
            let mut st = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(route) = st.routes.get_mut(canonical_id) {
                route.last_notifs_at = Some(Instant::now());
            }
        }
    }

    fn refresh_apps_if_stale(&self, canonical_id: &str) {
        let need_poll = {
            let st = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match st.routes.get(canonical_id) {
                None => false,
                Some(r) => r.last_apps_at.is_none_or(|t| t.elapsed() >= APPS_TTL),
            }
        };
        if !need_poll {
            return;
        }
        if let Ok(raw) = self.exec_shell_for(
            canonical_id,
            "pm list packages -3 2>/dev/null || pm list packages 2>/dev/null",
            SHELL_TIMEOUT,
        ) {
            let mut pkgs: Vec<String> = raw
                .lines()
                .filter_map(|l| l.trim().strip_prefix("package:").map(str::trim))
                .filter(|p| !p.is_empty())
                .map(str::to_owned)
                .collect();
            pkgs.sort();
            pkgs.dedup();
            self.inner.set_installed_apps(canonical_id, pkgs);
            let mut st = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(route) = st.routes.get_mut(canonical_id) {
                route.last_apps_at = Some(Instant::now());
            }
        }
    }
}

impl DeviceBridge for LiveAdbDeviceBridge {
    fn list_devices(&self) -> BridgeResult<Vec<DeviceSnapshot>> {
        self.refresh_devices_if_stale(false);
        let online_ids: Vec<String> = self
            .inner
            .list_devices()?
            .into_iter()
            .filter(|d| d.online)
            .map(|d| d.serial)
            .collect();
        for cid in online_ids {
            self.refresh_health_if_stale(&cid, false);
        }
        self.inner.list_devices()
    }

    fn device_health(&self, device_id: &str) -> BridgeResult<DeviceSnapshot> {
        self.refresh_devices_if_stale(false);
        let canonical = self.resolve_alias(device_id);
        self.refresh_health_if_stale(&canonical, false);
        self.inner.device_health(&canonical)
    }

    fn screen_tree(&self, device_id: &str) -> BridgeResult<SecureUiTree> {
        self.refresh_devices_if_stale(false);
        let canonical = self.resolve_alias(device_id);
        self.inner.screen_tree(&canonical)
    }

    fn notifications(&self, device_id: &str) -> BridgeResult<Vec<NotificationPayload>> {
        self.refresh_devices_if_stale(false);
        let canonical = self.resolve_alias(device_id);
        // Mirror stream populates Continuity notifications in real time; use ADB only if empty or stale from ADB poll.
        if self.inner.notification_count(&canonical) == 0 || !self.stream_touched_recently(&canonical)
        {
            self.refresh_notifications_if_stale(&canonical);
        }
        self.inner.notifications(&canonical)
    }

    fn installed_apps(&self, device_id: &str) -> BridgeResult<Vec<String>> {
        self.refresh_devices_if_stale(false);
        let canonical = self.resolve_alias(device_id);
        self.refresh_apps_if_stale(&canonical);
        self.inner.installed_apps(&canonical)
    }

    fn clipboard(&self, device_id: &str) -> BridgeResult<String> {
        self.refresh_devices_if_stale(false);
        let canonical = self.resolve_alias(device_id);
        self.inner.clipboard(&canonical)
    }

    fn screenshot(&self, device_id: &str) -> BridgeResult<ScreenshotData> {
        self.refresh_devices_if_stale(false);
        let canonical = self.resolve_alias(device_id);
        if let Ok(cached) = self.inner.screenshot(&canonical) {
            return Ok(cached);
        }
        let dev = self.inner.device_health(&canonical)?;
        if dev.secure_screen {
            return Err(BridgeError::PermissionDenied(format!(
                "device `{canonical}` has FLAG_SECURE active"
            )));
        }
        if self.route_for(&canonical).is_some()
            && let Ok(png) =
                self.exec_raw_stream_for(&canonical, "exec:screencap -p", SCREENCAP_TIMEOUT)
            && png.starts_with(b"\x89PNG\r\n\x1a\n")
        {
            self.inner
                .set_screenshot_bytes(&canonical, "image/png", dev.width, dev.height, png);
            return self.inner.screenshot(&canonical);
        }
        self.inner.screenshot(&canonical)
    }

    fn tap(&self, device_id: &str, x: i32, y: i32) -> BridgeResult<ActionOutcome> {
        self.refresh_devices_if_stale(false);
        let canonical = self.resolve_alias(device_id);
        if !self.inner.has_control_client(&canonical) && self.route_for(&canonical).is_some() {
            let sx = x.max(0);
            let sy = y.max(0);
            let cmd = format!("input tap {sx} {sy}");
            self.exec_shell_for(&canonical, &cmd, SHELL_TIMEOUT)
                .map_err(BridgeError::Unavailable)?;
        }
        self.inner.tap(&canonical, x, y)
    }

    fn tap_node(&self, device_id: &str, node_id: i32) -> BridgeResult<ActionOutcome> {
        self.refresh_devices_if_stale(false);
        let canonical = self.resolve_alias(device_id);
        if !self.inner.has_control_client(&canonical) && self.route_for(&canonical).is_some() {
            let tree = self.inner.screen_tree(&canonical)?;
            let node = tree
                .find_node_by_id(node_id)
                .ok_or_else(|| BridgeError::NotFound(format!("ui node `{node_id}`")))?;
            let (cx, cy) = node.center();
            let cmd = format!("input tap {} {}", cx.max(0), cy.max(0));
            self.exec_shell_for(&canonical, &cmd, SHELL_TIMEOUT)
                .map_err(BridgeError::Unavailable)?;
        }
        self.inner.tap_node(&canonical, node_id)
    }

    fn swipe(
        &self,
        device_id: &str,
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
        duration_ms: u32,
    ) -> BridgeResult<ActionOutcome> {
        self.refresh_devices_if_stale(false);
        let canonical = self.resolve_alias(device_id);
        if !self.inner.has_control_client(&canonical) && self.route_for(&canonical).is_some() {
            let cmd = format!(
                "input swipe {} {} {} {} {}",
                x1.max(0),
                y1.max(0),
                x2.max(0),
                y2.max(0),
                duration_ms.clamp(50, 10_000)
            );
            self.exec_shell_for(&canonical, &cmd, SHELL_TIMEOUT)
                .map_err(BridgeError::Unavailable)?;
        }
        self.inner.swipe(&canonical, x1, y1, x2, y2, duration_ms)
    }

    fn type_text(&self, device_id: &str, text: &str) -> BridgeResult<ActionOutcome> {
        self.refresh_devices_if_stale(false);
        let canonical = self.resolve_alias(device_id);
        if !self.inner.has_control_client(&canonical) && self.route_for(&canonical).is_some() {
            let cmd = format!("input text {}", escape_adb_input_text(text));
            self.exec_shell_for(&canonical, &cmd, SHELL_TIMEOUT)
                .map_err(BridgeError::Unavailable)?;
        }
        self.inner.type_text(&canonical, text)
    }

    fn press_key(&self, device_id: &str, keycode: i32) -> BridgeResult<ActionOutcome> {
        self.refresh_devices_if_stale(false);
        let canonical = self.resolve_alias(device_id);
        if !self.inner.has_control_client(&canonical) && self.route_for(&canonical).is_some() {
            let kc = keycode.clamp(0, 1000);
            let cmd = format!("input keyevent {kc}");
            self.exec_shell_for(&canonical, &cmd, SHELL_TIMEOUT)
                .map_err(BridgeError::Unavailable)?;
        }
        self.inner.press_key(&canonical, keycode)
    }

    fn launch_app(&self, device_id: &str, pkg: &str) -> BridgeResult<ActionOutcome> {
        let clean_pkg = pkg.trim();
        validate_package_name(clean_pkg)?;
        self.refresh_devices_if_stale(false);
        let canonical = self.resolve_alias(device_id);
        if !self.inner.has_control_client(&canonical) && self.route_for(&canonical).is_some() {
            let cmd = if clean_pkg == "com.android.settings" {
                "am start -a android.settings.SETTINGS >/dev/null 2>&1 || monkey -p com.android.settings -c android.intent.category.LAUNCHER 1 >/dev/null 2>&1".to_owned()
            } else {
                format!(
                    "monkey -p '{clean_pkg}' -c android.intent.category.LAUNCHER 1 >/dev/null 2>&1 || am start -a android.intent.action.MAIN -p '{clean_pkg}' >/dev/null 2>&1"
                )
            };
            self.exec_shell_for(&canonical, &cmd, SHELL_TIMEOUT)
                .map_err(BridgeError::Unavailable)?;
        }
        self.inner.launch_app(&canonical, clean_pkg)
    }

    fn set_orientation(
        &self,
        device_id: &str,
        mode: OrientationMode,
    ) -> BridgeResult<ActionOutcome> {
        self.refresh_devices_if_stale(false);
        let canonical = self.resolve_alias(device_id);
        if !self.inner.has_control_client(&canonical) && self.route_for(&canonical).is_some() {
            let cmd = match mode {
                OrientationMode::Auto | OrientationMode::Independent => {
                    "settings put system accelerometer_rotation 1".to_owned()
                }
                OrientationMode::Portrait => {
                    "settings put system accelerometer_rotation 0; settings put system user_rotation 0"
                        .to_owned()
                }
                OrientationMode::Landscape => {
                    "settings put system accelerometer_rotation 0; settings put system user_rotation 1"
                        .to_owned()
                }
                OrientationMode::ReversePortrait => {
                    "settings put system accelerometer_rotation 0; settings put system user_rotation 2"
                        .to_owned()
                }
                OrientationMode::ReverseLandscape => {
                    "settings put system accelerometer_rotation 0; settings put system user_rotation 3"
                        .to_owned()
                }
            };
            self.exec_shell_for(&canonical, &cmd, SHELL_TIMEOUT)
                .map_err(BridgeError::Unavailable)?;
        }
        self.inner.set_orientation(&canonical, mode)
    }

    fn set_clipboard(&self, device_id: &str, text: &str) -> BridgeResult<ActionOutcome> {
        self.refresh_devices_if_stale(false);
        let canonical = self.resolve_alias(device_id);
        self.inner.set_clipboard(&canonical, text)
    }

    fn dismiss_notification(&self, device_id: &str, key: &str) -> BridgeResult<ActionOutcome> {
        self.refresh_devices_if_stale(false);
        let canonical = self.resolve_alias(device_id);
        self.inner.dismiss_notification(&canonical, key)
    }
}

/// Validates an Android application package identifier before interpolating into shell commands.
pub fn validate_package_name(pkg: &str) -> BridgeResult<()> {
    let trimmed = pkg.trim();
    if trimmed.is_empty()
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return Err(BridgeError::InvalidArgument(format!(
            "invalid Android package identifier `{pkg}`"
        )));
    }
    Ok(())
}

/// Safely quotes arbitrary text for Android `input text` shell invocation without shell expansion.
#[must_use]
pub fn escape_adb_input_text(raw: &str) -> String {
    let sanitized: String = raw
        .chars()
        .map(|c| match c {
            '\r' | '\n' | '\t' => ' ',
            other => other,
        })
        .collect();
    let encoded = sanitized.replace(' ', "%s").replace('\'', "'\\''");
    format!("'{encoded}'")
}

/// Parses batched `===BAT===` / `===MEM===` / `===WIFI===` / `===WIN===` / `===KG===` telemetry.
#[must_use]
pub fn parse_adb_health_output(raw: &str) -> ParsedAdbHealth {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Section {
        None,
        Battery,
        Mem,
        Wifi,
        Win,
        Keyguard,
    }

    let mut sec = Section::None;
    let mut bat_level: Option<i32> = None;
    let mut bat_scale: i32 = 100;
    let mut temp_tenths: Option<i16> = None;
    let mut mem_avail_kb: Option<u64> = None;
    let mut mem_free_kb: Option<u64> = None;
    let mut wifi_rssi: Option<i8> = None;
    let mut override_size: Option<(i32, i32)> = None;
    let mut physical_size: Option<(i32, i32)> = None;
    let mut keyguard_locked: Option<bool> = None;

    for line in raw.lines() {
        let t = line.trim();
        match t {
            "===BAT===" => {
                sec = Section::Battery;
                continue;
            }
            "===MEM===" => {
                sec = Section::Mem;
                continue;
            }
            "===WIFI===" => {
                sec = Section::Wifi;
                continue;
            }
            "===WIN===" => {
                sec = Section::Win;
                continue;
            }
            "===KG===" => {
                sec = Section::Keyguard;
                continue;
            }
            _ => {}
        }

        match sec {
            Section::Battery => {
                if let Some(rest) = t.strip_prefix("level:") {
                    if let Ok(v) = rest.trim().parse::<i32>() {
                        bat_level = Some(v);
                    }
                } else if let Some(rest) = t.strip_prefix("scale:") {
                    if let Ok(v) = rest.trim().parse::<i32>()
                        && v > 0
                    {
                        bat_scale = v;
                    }
                } else if let Some(rest) = t.strip_prefix("temperature:")
                    && let Ok(v) = rest.trim().parse::<i32>()
                {
                    temp_tenths = Some(v.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16);
                }
            }
            Section::Mem => {
                if let Some(rest) = t.strip_prefix("MemAvailable:") {
                    if let Some(kb) = parse_leading_u64(rest) {
                        mem_avail_kb = Some(kb);
                    }
                } else if let Some(rest) = t.strip_prefix("MemFree:")
                    && let Some(kb) = parse_leading_u64(rest)
                {
                    mem_free_kb = Some(kb);
                }
            }
            Section::Wifi => {
                if wifi_rssi.is_none()
                    && let Some(idx) = t.find("RSSI:")
                {
                    let after = &t[idx + "RSSI:".len()..];
                    if let Some(rssi) = parse_leading_i32(after)
                        && (-120..=0).contains(&rssi)
                    {
                        wifi_rssi = Some(rssi as i8);
                    }
                }
            }
            Section::Win => {
                if let Some(rest) = t.strip_prefix("Override size:") {
                    override_size = parse_wxh(rest);
                } else if let Some(rest) = t.strip_prefix("Physical size:") {
                    physical_size = parse_wxh(rest);
                }
            }
            Section::Keyguard => {
                if t.contains("showing=true")
                    || t.contains("mShowingLockscreen=true")
                    || t.contains("isStatusBarKeyguard=true")
                {
                    keyguard_locked = Some(true);
                } else if keyguard_locked.is_none()
                    && (t.contains("showing=false")
                        || t.contains("mShowingLockscreen=false")
                        || t.contains("isStatusBarKeyguard=false"))
                {
                    keyguard_locked = Some(false);
                }
            }
            Section::None => {}
        }
    }

    let battery_pct = bat_level.map(|lvl| ((lvl.saturating_mul(100)) / bat_scale.max(1)).clamp(0, 100) as u8);
    let free_ram_mb = mem_avail_kb
        .or(mem_free_kb)
        .map(|kb| u32::try_from(kb / 1024).unwrap_or(u32::MAX));
    let (width, height) = match override_size.or(physical_size) {
        Some((w, h)) => (Some(w), Some(h)),
        None => (None, None),
    };

    ParsedAdbHealth {
        battery_pct,
        temp_tenths_c: temp_tenths,
        free_ram_mb,
        wifi_rssi,
        width,
        height,
        keyguard_locked,
    }
}

/// Parses filtered `dumpsys notification` lines into [`NotificationPayload`] items.
#[must_use]
pub fn parse_adb_notifications_output(raw: &str) -> Vec<NotificationPayload> {
    let mut out = Vec::new();
    let mut current: Option<NotificationPayload> = None;

    let flush = |cur: Option<NotificationPayload>, acc: &mut Vec<NotificationPayload>| {
        if let Some(n) = cur
            && (!n.title.trim().is_empty() || !n.text.trim().is_empty())
            && acc.len() < 25
        {
            acc.push(n);
        }
    };

    for line in raw.lines() {
        let t = line.trim();
        if t.contains("NotificationRecord(") {
            flush(current.take(), &mut out);
            let pkg = extract_token_after(t, "pkg=").unwrap_or_default();
            let key = extract_token_after(t, "key=")
                .map(|k| k.trim_end_matches(':').to_owned())
                .unwrap_or_else(|| format!("0|{pkg}|{}", out.len()));
            let can_reply = t.contains("actions=") && !t.contains("actions=0");
            current = Some(NotificationPayload {
                notif_key: key,
                pkg: pkg.clone(),
                app_name: derive_app_name(&pkg),
                title: String::new(),
                text: String::new(),
                sub_text: String::new(),
                post_time: 0,
                can_reply,
                ..NotificationPayload::default()
            });
        } else if let Some(ref mut cur) = current {
            if let Some(val) = extract_notif_field(t, "android.title=") {
                if cur.title.is_empty() {
                    cur.title = val;
                }
            } else if let Some(val) = extract_notif_field(t, "android.text=") {
                if cur.text.is_empty() {
                    cur.text = val;
                }
            } else if let Some(val) = extract_notif_field(t, "android.subText=")
                && cur.sub_text.is_empty()
            {
                cur.sub_text = val;
            }
        }
    }
    flush(current, &mut out);
    out
}

/// Parses Swift `~/.config/pixel3-mirror/devices.json` into [`SavedDevice`] records.
#[must_use]
pub fn parse_swift_history_devices_json(raw: &str) -> Vec<SavedDevice> {
    let Ok(val) = serde_json::from_str::<Value>(raw) else {
        return Vec::new();
    };
    let Some(arr) = val.get("devices").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let serial = item
            .get("serial")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_owned();
        let ip = item
            .get("lastIP")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_owned();
        let port = item
            .get("lastPort")
            .and_then(Value::as_u64)
            .and_then(|p| u16::try_from(p).ok())
            .unwrap_or(5555);
        let name = item
            .get("model")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_owned();
        let android_version = item
            .get("androidVersion")
            .and_then(Value::as_str)
            .and_then(normalize_android_version)
            .unwrap_or_default();
        if serial.is_empty() && ip.is_empty() {
            continue;
        }
        let id = if !ip.is_empty() && port > 0 {
            format_host_port(&ip, port)
        } else {
            serial.clone()
        };
        out.push(SavedDevice {
            id,
            name: if name.is_empty() { serial.clone() } else { name },
            ip,
            port,
            serial,
            android_version,
            last_seen_ms: 0,
            online: false,
        });
    }
    out
}

fn load_all_saved_devices() -> Vec<SavedDevice> {
    let rust_saved = DeviceStore::open_default().load_devices();
    let mut merged: Vec<SavedDevice> = Vec::with_capacity(rust_saved.len() + 4);
    for mut d in rust_saved {
        if let Some(norm_ver) = normalize_android_version(&d.android_version) {
            d.android_version = norm_ver;
        }
        merged.push(d);
    }

    if let Some(swift_path) = swift_devices_json_path()
        && let Ok(raw) = std::fs::read_to_string(&swift_path)
    {
        for s in parse_swift_history_devices_json(&raw) {
            merge_saved_device(&mut merged, s);
        }
    }
    merged
}

fn swift_devices_json_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))?;
    let path = Path::new(&home)
        .join(".config")
        .join("pixel3-mirror")
        .join("devices.json");
    if path.is_file() { Some(path) } else { None }
}

fn merge_saved_device(list: &mut Vec<SavedDevice>, incoming: SavedDevice) {
    let idx_opt = list.iter().position(|existing| {
        (!incoming.serial.trim().is_empty()
            && !existing.serial.trim().is_empty()
            && existing.serial.trim() == incoming.serial.trim())
            || (!incoming.ip.trim().is_empty()
                && !existing.ip.trim().is_empty()
                && existing.ip.trim() == incoming.ip.trim()
                && existing.port == incoming.port)
    });
    match idx_opt {
        Some(idx) => {
            let ex = &mut list[idx];
            if ex.serial.trim().is_empty() && !incoming.serial.trim().is_empty() {
                ex.serial = incoming.serial;
            }
            if friendly_name(&ex.name).is_none()
                && let Some(n) = friendly_name(&incoming.name)
            {
                ex.name = n;
            }
            if ex.android_version.trim().is_empty() && !incoming.android_version.trim().is_empty() {
                ex.android_version = incoming.android_version;
            }
            if ex.ip.trim().is_empty() && !incoming.ip.trim().is_empty() {
                ex.ip = incoming.ip;
                ex.port = incoming.port;
            }
        }
        None => list.push(incoming),
    }
}

fn match_saved_device(
    saved: &[SavedDevice],
    adb_serial: &str,
    ip: &str,
    port: u16,
) -> Option<SavedDevice> {
    saved
        .iter()
        .find(|s| {
            (!s.serial.trim().is_empty() && s.serial.trim() == adb_serial)
                || (!ip.is_empty() && s.ip.trim() == ip && s.port == port)
                || (!ip.is_empty() && s.ip.trim() == ip && port == 5555)
        })
        .cloned()
}

fn canonical_id_for_saved(s: &SavedDevice) -> String {
    if !s.serial.trim().is_empty() {
        s.serial.trim().to_owned()
    } else if !s.id.trim().is_empty() {
        s.id.trim().to_owned()
    } else if !s.ip.trim().is_empty() && s.port > 0 {
        format_host_port(&s.ip, s.port)
    } else {
        String::new()
    }
}

fn split_adb_host_port(serial: &str) -> (String, u16) {
    let trimmed = serial.trim();
    if let Some((h, p_str)) = trimmed.rsplit_once(':')
        && let Ok(p) = p_str.parse::<u16>()
        && (!h.contains(':') || h.starts_with('['))
    {
        let clean_h = h.trim_start_matches('[').trim_end_matches(']').to_owned();
        return (clean_h, p);
    }
    (String::new(), 0)
}

fn format_host_port(ip: &str, port: u16) -> String {
    let clean = ip.trim().trim_start_matches('[').trim_end_matches(']');
    if clean.contains(':') {
        format!("[{clean}]:{port}")
    } else {
        format!("{clean}:{port}")
    }
}

fn non_empty(s: &str) -> Option<String> {
    let t = s.trim();
    if t.is_empty() { None } else { Some(t.to_owned()) }
}

fn friendly_name(s: &str) -> Option<String> {
    let t = s.trim();
    if t.is_empty() || t.starts_with("Android (") {
        None
    } else {
        Some(t.to_owned())
    }
}

fn normalize_android_version(raw: &str) -> Option<String> {
    let t = raw.trim();
    if t.is_empty() {
        return None;
    }
    if t.to_ascii_lowercase().starts_with("android") {
        Some(t.to_owned())
    } else {
        Some(format!("Android {t}"))
    }
}

fn parse_leading_u64(s: &str) -> Option<u64> {
    let tok = s.split_whitespace().next()?;
    tok.parse::<u64>().ok()
}

fn parse_leading_i32(s: &str) -> Option<i32> {
    let tok = s.split(|c: char| c.is_whitespace() || c == ',' || c == ')').find(|p| !p.is_empty())?;
    tok.parse::<i32>().ok()
}

fn parse_wxh(s: &str) -> Option<(i32, i32)> {
    let tok = s.split_whitespace().next()?;
    let (w, h) = tok.split_once('x')?;
    let wi = w.parse::<i32>().ok()?;
    let hi = h.parse::<i32>().ok()?;
    if wi > 0 && hi > 0 { Some((wi, hi)) } else { None }
}

fn extract_token_after(line: &str, prefix: &str) -> Option<String> {
    let idx = line.find(prefix)?;
    let rest = &line[idx + prefix.len()..];
    let tok = rest.split_whitespace().next()?;
    if tok.is_empty() { None } else { Some(tok.to_owned()) }
}

fn extract_notif_field(line: &str, key_eq: &str) -> Option<String> {
    let idx = line.find(key_eq)?;
    let rest = line[idx + key_eq.len()..].trim();
    if rest.eq_ignore_ascii_case("null") {
        return None;
    }
    for prefix in ["String (", "CharSequence (", "SpannableString ("] {
        if let Some(after) = rest.strip_prefix(prefix) {
            let clean = after.strip_suffix(')').unwrap_or(after).trim();
            return if clean.is_empty() { None } else { Some(clean.to_owned()) };
        }
    }
    let clean = rest.trim();
    if clean.is_empty() { None } else { Some(clean.to_owned()) }
}

fn derive_app_name(pkg: &str) -> String {
    let seg = pkg
        .split('.')
        .rfind(|s| !s.is_empty() && !matches!(*s, "android" | "app" | "mobile"))
        .or_else(|| pkg.split('.').next_back())
        .unwrap_or("Android");
    let mut chars = seg.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
        None => "Android".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_adb_health_extracts_pixel_3_xl_telemetry_and_ignores_disconnected_wifi() {
        let sample = "\
===BAT===
Current Battery Service state:
  AC powered: false
  status: 3
  level: 96
  scale: 100
  temperature: 258
===MEM===
MemTotal:        3665332 kB
MemFree:           89500 kB
MemAvailable:     708660 kB
===WIFI===
mWifiInfo SSID: \"Cosmos_Station_5G\", BSSID: 22:be:b4:9b:33:7c, RSSI: -49, Link speed: 351Mbps
mWifiInfo SSID: <unknown ssid>, BSSID: <none>, RSSI: -127, Link speed: -1Mbps
===WIN===
Physical size: 1440x2960
===KG===
      showing=true
";
        let parsed = parse_adb_health_output(sample);
        assert_eq!(parsed.battery_pct, Some(96));
        assert_eq!(parsed.temp_tenths_c, Some(258));
        assert_eq!(parsed.free_ram_mb, Some(708_660 / 1024));
        assert_eq!(parsed.wifi_rssi, Some(-49));
        assert_eq!(parsed.width, Some(1440));
        assert_eq!(parsed.height, Some(2960));
        assert_eq!(parsed.keyguard_locked, Some(true));
    }

    #[test]
    fn parse_adb_notifications_extracts_records() {
        let sample = "\
    NotificationRecord(0x0e311ce9: pkg=org.telegram.messenger user=UserHandle{0} id=1 key=0|org.telegram.messenger|1|null|10221: Notification(actions=1))
                android.title=String (Telegram)
                android.text=String (515 new messages from 9 chats)
    NotificationRecord(0x01c166d2: pkg=org.telegram.messenger user=UserHandle{0} id=-10 key=0|org.telegram.messenger|-10|null|10221: Notification(defaults=0x0))
                android.title=String (Brut Security)
                android.text=String (Test alert
";
        let list = parse_adb_notifications_output(sample);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].pkg, "org.telegram.messenger");
        assert_eq!(list[0].title, "Telegram");
        assert_eq!(list[0].text, "515 new messages from 9 chats");
        assert!(list[0].can_reply);
        assert_eq!(list[1].title, "Brut Security");
        assert_eq!(list[1].text, "Test alert");
    }

    #[test]
    fn parse_swift_history_devices_json_normalizes_pixel_entry() {
        let raw = r#"{
          "devices": [
            {
              "androidVersion": "12",
              "lastIP": "192.168.1.196",
              "lastPort": 5555,
              "model": "Pixel 3 XL",
              "serial": "8B2Y0SWD9"
            }
          ]
        }"#;
        let devs = parse_swift_history_devices_json(raw);
        assert_eq!(devs.len(), 1);
        assert_eq!(devs[0].serial, "8B2Y0SWD9");
        assert_eq!(devs[0].name, "Pixel 3 XL");
        assert_eq!(devs[0].android_version, "Android 12");
        assert_eq!(devs[0].ip, "192.168.1.196");
        assert_eq!(devs[0].port, 5555);
    }

    #[test]
    fn validate_package_name_blocks_shell_injection() {
        assert!(validate_package_name("com.android.settings").is_ok());
        assert!(validate_package_name("org.telegram.messenger").is_ok());
        assert!(validate_package_name("").is_err());
        assert!(validate_package_name("com.foo; rm -rf /").is_err());
        assert!(validate_package_name("com.foo$(id)").is_err());
    }

    #[test]
    fn escape_adb_input_text_quotes_safely() {
        assert_eq!(escape_adb_input_text("hello world"), "'hello%sworld'");
        assert_eq!(escape_adb_input_text("don't;reboot"), "'don'\\''t;reboot'");
    }

    #[test]
    fn bridge_sorts_online_above_stale_offline_and_preserves_telemetry() {
        let mock = MockDeviceBridge::new();
        mock.upsert_device_metadata(DeviceSnapshot {
            serial: "192.168.1.128:5555".to_owned(),
            name: "Android (192.168.1.128)".to_owned(),
            online: false,
            ..DeviceSnapshot::default()
        });
        mock.upsert_device_metadata(DeviceSnapshot {
            serial: "8B2Y0SWD9".to_owned(),
            name: "Pixel 3 XL".to_owned(),
            ip: "192.168.1.196".to_owned(),
            port: 5555,
            online: true,
            battery_pct: 96,
            temp_tenths_c: 258,
            free_ram_mb: 692,
            wifi_rssi: -49,
            ..DeviceSnapshot::default()
        });
        // Metadata refresh with default zeroed telemetry must NOT clobber 96% battery!
        mock.upsert_device_metadata(DeviceSnapshot {
            serial: "8B2Y0SWD9".to_owned(),
            name: "Pixel 3 XL".to_owned(),
            ip: "192.168.1.196".to_owned(),
            port: 5555,
            online: true,
            ..DeviceSnapshot::default()
        });

        let bridge = LiveAdbDeviceBridge::for_tests(
            mock,
            SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            false,
            false,
        );
        let shared = crate::bridge::SharedDeviceBridge::new(bridge);
        let resolved = shared.resolve_device_id(None).expect("resolve online Pixel 3 XL");
        assert_eq!(resolved, "8B2Y0SWD9");
        let health = shared.device_health(&resolved).expect("health");
        assert_eq!(health.battery_pct, 96);
        assert_eq!(health.free_ram_mb, 692);
        assert_eq!(health.wifi_rssi, -49);
    }
}
