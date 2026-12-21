use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use pixel_core::adb::AdbTcpClient;
use pixel_core::adb_crypto::AdbCrypto;
use pixel_core::adb_filter::{AdbSessionAuth, default_uds_socket_path};
use pixel_core::adb_usb::{
    AdbByteStream, AdbHostClient, AdbServerOwner, AdbTrackDevicesWatcher, UsbAdbDevice,
    list_all_host_devices_hybrid, probe_adb_server_owner,
};
use pixel_core::adb_usb_direct::{
    UsbDirectClient, UsbDirectDeviceInfo, scan_usb_adb_devices, should_claim_usb_direct,
};
use pixel_core::continuity::NotificationPayload;
use pixel_core::discovery::{
    DeviceStore, SavedDevice, discover_adb_tls_mdns, probe_tcp_port,
};
use serde_json::Value;

use crate::bridge::{
    ActionOutcome, BridgeError, BridgeResult, DeviceBridge, DeviceSnapshot, MockDeviceBridge,
    OrientationMode, ScreenshotData, SecureUiTree, UiNodeInfo,
};

const DISCOVERY_TTL: Duration = Duration::from_secs(3);
const HEALTH_TTL: Duration = Duration::from_millis(2_500);
const NOTIFS_TTL: Duration = Duration::from_secs(3);
const APPS_TTL: Duration = Duration::from_secs(30);
const UI_TREE_TTL: Duration = Duration::from_millis(600);
const STREAM_HEALTH_GRACE: Duration = Duration::from_secs(5);
const SHELL_TIMEOUT: Duration = Duration::from_millis(3_500);
const UI_DUMP_TIMEOUT: Duration = Duration::from_secs(5);
const SCREENCAP_TIMEOUT: Duration = Duration::from_secs(6);
const MAX_SCREENCAP_BYTES: usize = 16 * 1024 * 1024;
const MAX_UI_NODES: usize = 120;
const PXDR_DEFAULT_PORT: u16 = 5567;
const DEFAULT_ADB_HOST_PORT: u16 = 5037;

const UI_DUMP_CMD: &str = concat!(
    "rm -f /data/local/tmp/omni_ui_dump.xml && ",
    "(uiautomator dump --compressed /data/local/tmp/omni_ui_dump.xml >/dev/null 2>&1 || ",
    "uiautomator dump /data/local/tmp/omni_ui_dump.xml >/dev/null 2>&1) && ",
    "cat /data/local/tmp/omni_ui_dump.xml 2>/dev/null"
);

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
    /// Tier 1: Private authenticated `~/.omni-cute/adb.sock` UDS lane (Realtime priority).
    OmniUds {
        adb_serial: String,
        ip: String,
        port: u16,
    },
    /// Tier 2: Direct pure-Rust `nusb` USB bulk + Delayed-ACK v2 (ONLY when external Google `adb` does NOT own `:5037`).
    NativeUsb {
        info: UsbDirectDeviceInfo,
    },
    /// Tier 3: Direct pure-Rust TLS 1.3 `A_STLS` wireless debugging (discovered via `_adb-tls-connect._tcp`).
    DirectTls {
        ip: String,
        port: u16,
    },
    /// Tier 4a: Passive loopback `:5037` daemon (Android Studio / Google `adb` coexistence, `auto_spawn=false`).
    HostAdb {
        adb_serial: String,
        ip: String,
        port: u16,
    },
    /// Tier 4b: Direct TCP / auto-TLS fallback (`connect_tls_or_plain`).
    DirectTcp {
        ip: String,
        port: u16,
    },
}

#[derive(Clone)]
struct AdbDeviceRoute {
    kind: AdbRouteKind,
    tcp_client: Option<Arc<AdbTcpClient>>,
    usb_client: Option<Arc<UsbDirectClient>>,
    last_health_at: Option<Instant>,
    last_notifs_at: Option<Instant>,
    last_apps_at: Option<Instant>,
    last_ui_at: Option<Instant>,
}

struct WatcherGuard {
    watcher: Mutex<Option<AdbTrackDevicesWatcher>>,
}

impl Drop for WatcherGuard {
    fn drop(&mut self) {
        if let Ok(mut slot) = self.watcher.lock()
            && let Some(w) = slot.take()
        {
            w.stop();
        }
    }
}

#[derive(Default)]
struct LiveAdbState {
    routes: BTreeMap<String, AdbDeviceRoute>,
    aliases: BTreeMap<String, String>,
    stream_health_at: BTreeMap<String, Instant>,
    last_discovery: Option<Instant>,
}

/// Live Android [`DeviceBridge`] combining cached mirror stream data ([`MockDeviceBridge`])
/// with 100% pure-Rust 4-tier ADB discovery (`OmniUds` -> guarded `nusb` USB -> TLS 1.3 `STLS`
/// -> passive `:5037` / TCP fallback, ZERO external `adb` binary calls), background
/// `host:track-devices` push pooling, real telemetry, notifications, screenshots, and control.
#[derive(Clone)]
pub struct LiveAdbDeviceBridge {
    inner: MockDeviceBridge,
    state: Arc<Mutex<LiveAdbState>>,
    adb_uds_path: Option<PathBuf>,
    adb_host_addr: SocketAddr,
    session_auth: Option<AdbSessionAuth>,
    enable_host_adb: bool,
    enable_native_usb: bool,
    enable_mdns_tls: bool,
    load_saved_stores: bool,
    watcher_guard: Arc<WatcherGuard>,
}

impl fmt::Debug for LiveAdbDeviceBridge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let route_count = self
            .state
            .lock()
            .map_or(0, |s| s.routes.len());
        f.debug_struct("LiveAdbDeviceBridge")
            .field("adb_uds_path", &self.adb_uds_path)
            .field("adb_host_addr", &self.adb_host_addr)
            .field("enable_host_adb", &self.enable_host_adb)
            .field("enable_native_usb", &self.enable_native_usb)
            .field("enable_mdns_tls", &self.enable_mdns_tls)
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
    /// routing natively through `~/.omni-cute/adb.sock`, guarded `nusb` USB, `_adb-tls-connect._tcp`,
    /// and passive `127.0.0.1:5037` / `connect_tls_or_plain` without ever spawning external `adb`.
    #[must_use]
    pub fn new_default() -> Self {
        Self::with_inner(MockDeviceBridge::new())
    }

    /// Wraps an existing [`MockDeviceBridge`] so live mirror streams and native ADB polling share state.
    #[must_use]
    pub fn with_inner(inner: MockDeviceBridge) -> Self {
        Self {
            inner,
            state: Arc::new(Mutex::new(LiveAdbState::default())),
            adb_uds_path: default_uds_socket_path(),
            adb_host_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), DEFAULT_ADB_HOST_PORT),
            session_auth: AdbSessionAuth::load_default_or_create().ok(),
            enable_host_adb: true,
            enable_native_usb: true,
            enable_mdns_tls: true,
            load_saved_stores: true,
            watcher_guard: Arc::new(WatcherGuard {
                watcher: Mutex::new(None),
            }),
        }
    }

    /// Overrides the preferred UDS path, `:5037` TCP address, and session authenticator
    /// (for wiring directly to an embedded [`crate::adb_control::AdbControlPlaneHandle`]).
    #[must_use]
    pub fn with_adb_endpoints(
        mut self,
        uds_path: Option<PathBuf>,
        tcp_addr: SocketAddr,
        session_auth: Option<AdbSessionAuth>,
    ) -> Self {
        self.adb_uds_path = uds_path;
        self.adb_host_addr = tcp_addr;
        self.session_auth = session_auth;
        self
    }

    /// Creates a hermetic test instance bypassing local disk device stores, USB, mDNS, and/or `host:5037`.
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
            adb_uds_path: None,
            adb_host_addr,
            session_auth: None,
            enable_host_adb,
            enable_native_usb: false,
            enable_mdns_tls: false,
            load_saved_stores,
            watcher_guard: Arc::new(WatcherGuard {
                watcher: Mutex::new(None),
            }),
        }
    }

    fn ensure_track_watcher_started(&self) {
        if !self.enable_host_adb {
            return;
        }
        let mut slot = self
            .watcher_guard
            .watcher
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if slot.is_none() {
            *slot = Some(AdbTrackDevicesWatcher::start(
                self.adb_uds_path.clone(),
                self.adb_host_addr,
                self.session_auth.clone(),
                true,
                None,
            ));
        }
    }

    fn uds_is_active(&self) -> bool {
        #[cfg(unix)]
        {
            self.adb_uds_path.as_deref().is_some_and(|p| {
                pixel_core::adb_usb::probe_adb_uds_owner(p, self.session_auth.as_ref())
                    == AdbServerOwner::OmniRustDaemon
            })
        }
        #[cfg(not(unix))]
        {
            false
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

        let uds_active = self.enable_host_adb && self.uds_is_active();
        let host_owner = if self.enable_host_adb {
            probe_adb_server_owner(self.adb_host_addr, self.session_auth.as_ref())
        } else {
            AdbServerOwner::NotRunning
        };
        let host_devices: Vec<(UsbAdbDevice, bool)> = if self.enable_host_adb {
            self.ensure_track_watcher_started();
            let tracked = self
                .watcher_guard
                .watcher
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .as_ref()
                .map(AdbTrackDevicesWatcher::snapshot)
                .unwrap_or_default();
            let mut merged: Vec<(UsbAdbDevice, bool)> = Vec::new();
            let mut seen_serials: BTreeSet<String> = BTreeSet::new();
            for d in tracked {
                if seen_serials.insert(d.serial.clone()) {
                    merged.push((d, uds_active));
                }
            }
            // In Hybrid Android Studio coexistence mode (passive UDS + external Google adb on :5037)
            // or whenever tracker snapshot is empty, merge BOTH UDS and passive :5037 devices!
            if merged.is_empty()
                || (uds_active && host_owner == AdbServerOwner::ExternalGoogleAdb)
            {
                if let Ok(hybrid) = list_all_host_devices_hybrid(
                    self.adb_uds_path.as_deref(),
                    self.adb_host_addr,
                    self.session_auth.as_ref(),
                    false,
                ) {
                    for (d, from_uds) in hybrid {
                        if seen_serials.insert(d.serial.clone()) {
                            merged.push((d, from_uds));
                        }
                    }
                }
            }
            merged
        } else {
            Vec::new()
        };

        let mut seen_online = BTreeSet::<String>::new();
        let mut updated_routes = BTreeMap::<String, AdbDeviceRoute>::new();
        let mut new_aliases = Vec::<(String, String)>::new();

        // 1. Tier 1 / Tier 4a: Register ready devices reported by OmniUds or passive :5037 daemon
        //    (preferring USB over TCP when both exist; NEVER auto-spawning external `adb`).
        for (hd, from_uds) in &host_devices {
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
                            AdbRouteKind::OmniUds { adb_serial, .. }
                                | AdbRouteKind::HostAdb { adb_serial, .. }
                                if !adb_serial.contains(':')
                        )
                }
            };
            if replace_route {
                let kind = if *from_uds {
                    AdbRouteKind::OmniUds {
                        adb_serial: hd.serial.clone(),
                        ip: eff_ip,
                        port: eff_port,
                    }
                } else {
                    AdbRouteKind::HostAdb {
                        adb_serial: hd.serial.clone(),
                        ip: eff_ip,
                        port: eff_port,
                    }
                };
                updated_routes.insert(
                    canonical_id.clone(),
                    AdbDeviceRoute {
                        kind,
                        tcp_client: None,
                        usb_client: None,
                        last_health_at: None,
                        last_notifs_at: None,
                        last_apps_at: None,
                        last_ui_at: None,
                    },
                );
            }
        }

        // 2. Tier 2: Pure-Rust `nusb` USB direct enumeration — STRICTLY gated by
        //    `should_claim_usb_direct(owner)` so we NEVER steal USB interfaces from Android Studio!
        if self.enable_native_usb {
            let owner = if self.enable_host_adb {
                host_owner
            } else {
                probe_adb_server_owner(self.adb_host_addr, self.session_auth.as_ref())
            };
            if should_claim_usb_direct(owner)
                && let Ok(usb_devs) = scan_usb_adb_devices()
            {
                for info in usb_devs {
                    let serial = info.serial.trim().to_owned();
                    if serial.is_empty() || seen_online.contains(&serial) {
                        continue;
                    }
                    let matched_saved = match_saved_device(&saved_devices, &serial, "", 0);
                    let name = matched_saved
                        .as_ref()
                        .and_then(|s| friendly_name(&s.name))
                        .unwrap_or_else(|| info.display_name());
                    let model = matched_saved
                        .as_ref()
                        .and_then(|s| normalize_android_version(&s.android_version))
                        .or_else(|| info.product.clone())
                        .unwrap_or_else(|| "Android USB".to_owned());
                    let eff_ip = matched_saved
                        .as_ref()
                        .map_or_else(String::new, |s| s.ip.clone());
                    let eff_port = matched_saved.as_ref().map_or(5555, |s| s.port);

                    let snap = DeviceSnapshot {
                        serial: serial.clone(),
                        name,
                        model,
                        ip: eff_ip,
                        port: eff_port,
                        online: true,
                        ..DeviceSnapshot::default()
                    };
                    self.inner.upsert_device_metadata(snap);
                    seen_online.insert(serial.clone());
                    new_aliases.push((serial.clone(), serial.clone()));
                    updated_routes.insert(
                        serial,
                        AdbDeviceRoute {
                            kind: AdbRouteKind::NativeUsb { info },
                            tcp_client: None,
                            usb_client: None,
                            last_health_at: None,
                            last_notifs_at: None,
                            last_apps_at: None,
                            last_ui_at: None,
                        },
                    );
                }
            }
        }

        // 3. Tier 3: Pure-Rust mDNS `_adb-tls-connect._tcp` Wireless Debugging discovery
        //    (NEVER probes `_adb-tls-pairing._tcp`!).
        if self.enable_mdns_tls {
            let hint_ips: Vec<String> = saved_devices
                .iter()
                .map(|s| s.ip.trim().to_owned())
                .filter(|ip| !ip.is_empty())
                .collect();
            for (svc_name, ip, port) in discover_adb_tls_mdns(&hint_ips) {
                if ip.trim().is_empty() || port == 0 {
                    continue;
                }
                let matched_saved = match_saved_device(&saved_devices, &svc_name, &ip, port);
                let cid = matched_saved
                    .as_ref()
                    .and_then(|s| non_empty(&s.serial))
                    .unwrap_or_else(|| format_host_port(&ip, port));
                if seen_online.contains(&cid) {
                    continue;
                }
                let name = matched_saved
                    .as_ref()
                    .and_then(|s| friendly_name(&s.name))
                    .unwrap_or_else(|| format!("Android TLS ({ip})"));
                let model = matched_saved
                    .as_ref()
                    .and_then(|s| normalize_android_version(&s.android_version))
                    .unwrap_or_else(|| "Android TLS".to_owned());
                let snap = DeviceSnapshot {
                    serial: cid.clone(),
                    name,
                    model,
                    ip: ip.clone(),
                    port,
                    online: true,
                    ..DeviceSnapshot::default()
                };
                self.inner.upsert_device_metadata(snap);
                seen_online.insert(cid.clone());
                new_aliases.push((cid.clone(), cid.clone()));
                new_aliases.push((ip.clone(), cid.clone()));
                new_aliases.push((format_host_port(&ip, port), cid.clone()));
                updated_routes.insert(
                    cid,
                    AdbDeviceRoute {
                        kind: AdbRouteKind::DirectTls { ip, port },
                        tcp_client: None,
                        usb_client: None,
                        last_health_at: None,
                        last_notifs_at: None,
                        last_apps_at: None,
                        last_ui_at: None,
                    },
                );
            }
        }

        // 4. Tier 4b: Check saved devices not yet marked online: probe TCP endpoints concurrently (220ms).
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
            let kind = if s.port == 5555 {
                AdbRouteKind::DirectTcp {
                    ip: s.ip.clone(),
                    port: s.port,
                }
            } else {
                AdbRouteKind::DirectTls {
                    ip: s.ip.clone(),
                    port: s.port,
                }
            };
            updated_routes.insert(
                cid,
                AdbDeviceRoute {
                    kind,
                    tcp_client: None,
                    usb_client: None,
                    last_health_at: None,
                    last_notifs_at: None,
                    last_apps_at: None,
                    last_ui_at: None,
                },
            );
        }

        // 5. Reconcile routes & mark vanished ADB devices offline unless recently updated by stream.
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
                            AdbRouteKind::DirectTcp { ip: ip1, port: p1 }
                                | AdbRouteKind::DirectTls { ip: ip1, port: p1 },
                            AdbRouteKind::DirectTcp { ip: ip2, port: p2 }
                                | AdbRouteKind::DirectTls { ip: ip2, port: p2 }
                        ) if ip1 == ip2 && p1 == p2
                    ) {
                        route.tcp_client = prev.tcp_client.clone();
                    }
                    if matches!(
                        (&prev.kind, &route.kind),
                        (
                            AdbRouteKind::NativeUsb { info: i1 },
                            AdbRouteKind::NativeUsb { info: i2 }
                        ) if i1.serial == i2.serial
                    ) {
                        route.usb_client = prev.usb_client.clone();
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

    fn cache_usb_client(&self, canonical_id: &str, client: Option<Arc<UsbDirectClient>>) {
        let mut st = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(route) = st.routes.get_mut(canonical_id) {
            route.usb_client = client;
        }
    }

    fn get_or_connect_tcp(
        &self,
        canonical_id: &str,
        ip: &str,
        port: u16,
    ) -> Result<Arc<AdbTcpClient>, String> {
        if let Some(cached) = self.route_for(canonical_id).and_then(|r| r.tcp_client) {
            return Ok(cached);
        }
        let (crypto, _) = AdbCrypto::load_default_or_create()
            .map_err(|e| format!("ADB crypto init failed: {e}"))?;
        let client = AdbTcpClient::connect_tls_or_plain(
            ip,
            port,
            &crypto,
            Duration::from_secs(4),
            None,
        )
        .map_err(|e| format!("ADB native TLS/TCP connect {ip}:{port} failed: {e}"))?;
        let arc = Arc::new(client);
        self.cache_tcp_client(canonical_id, Some(Arc::clone(&arc)));
        Ok(arc)
    }

    fn get_or_connect_usb(
        &self,
        canonical_id: &str,
        info: &UsbDirectDeviceInfo,
    ) -> Result<Arc<UsbDirectClient>, String> {
        if let Some(cached) = self.route_for(canonical_id).and_then(|r| r.usb_client) {
            return Ok(cached);
        }
        let (crypto, _) = AdbCrypto::load_default_or_create()
            .map_err(|e| format!("ADB crypto init failed: {e}"))?;
        let client = UsbDirectClient::connect_device_guarded(
            info,
            self.adb_host_addr,
            self.session_auth.as_ref(),
            &crypto,
            Duration::from_secs(4),
            None,
        )?;
        let arc = Arc::new(client);
        self.cache_usb_client(canonical_id, Some(Arc::clone(&arc)));
        Ok(arc)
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
        let arc = self.get_or_connect_tcp(canonical_id, ip, port)?;
        arc.exec_shell(cmd, timeout)
            .map_err(|e| format!("ADB native TLS/TCP shell `{cmd}` failed: {e}"))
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
            AdbRouteKind::OmniUds {
                adb_serial,
                ip,
                port,
            } => {
                let host_client = AdbHostClient::with_uds_and_addr(
                    self.adb_uds_path.clone(),
                    self.adb_host_addr,
                    adb_serial.clone(),
                    self.session_auth.clone(),
                    false,
                );
                match host_client.exec_shell(cmd, timeout) {
                    Ok(out) => Ok(out),
                    Err(host_err) => {
                        if !ip.is_empty() && port > 0 {
                            self.exec_shell_direct_tcp(canonical_id, &ip, port, cmd, timeout)
                                .map_err(|tcp_err| {
                                    format!("{host_err}; native TLS/TCP fallback: {tcp_err}")
                                })
                        } else {
                            Err(format!("ADB UDS/host shell failed on `{adb_serial}`: {host_err}"))
                        }
                    }
                }
            }
            AdbRouteKind::HostAdb {
                adb_serial,
                ip,
                port,
            } => {
                // Device was discovered on passive TCP `:5037` (e.g. Android Studio Google adb);
                // connect straight to `adb_host_addr` without going through passive UDS.
                let host_client = AdbHostClient::with_uds_and_addr(
                    None,
                    self.adb_host_addr,
                    adb_serial.clone(),
                    self.session_auth.clone(),
                    false,
                );
                match host_client.exec_shell(cmd, timeout) {
                    Ok(out) => Ok(out),
                    Err(host_err) => {
                        if !ip.is_empty() && port > 0 {
                            self.exec_shell_direct_tcp(canonical_id, &ip, port, cmd, timeout)
                                .map_err(|tcp_err| {
                                    format!("{host_err}; native TLS/TCP fallback: {tcp_err}")
                                })
                        } else {
                            Err(format!("ADB host shell failed on `{adb_serial}`: {host_err}"))
                        }
                    }
                }
            }
            AdbRouteKind::NativeUsb { info } => {
                if let Some(cached) = route.usb_client {
                    if let Ok(out) = cached.exec_shell(cmd, timeout) {
                        return Ok(out);
                    }
                    self.cache_usb_client(canonical_id, None);
                }
                let usb = self.get_or_connect_usb(canonical_id, &info)?;
                usb.exec_shell(cmd, timeout)
                    .map_err(|e| format!("ADB nusb USB shell `{cmd}` failed: {e}"))
            }
            AdbRouteKind::DirectTls { ip, port } | AdbRouteKind::DirectTcp { ip, port } => {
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
            AdbRouteKind::OmniUds { adb_serial, .. } => {
                let host_client = AdbHostClient::with_uds_and_addr(
                    self.adb_uds_path.clone(),
                    self.adb_host_addr,
                    adb_serial,
                    self.session_auth.clone(),
                    false,
                );
                let hs = host_client
                    .open_stream(destination, timeout)
                    .map_err(|e| format!("open `{destination}` failed: {e}"))?;
                hs.set_read_timeout(Some(timeout));
                AdbByteStream::Host(hs)
            }
            AdbRouteKind::HostAdb { adb_serial, .. } => {
                let host_client = AdbHostClient::with_uds_and_addr(
                    None,
                    self.adb_host_addr,
                    adb_serial,
                    self.session_auth.clone(),
                    false,
                );
                let hs = host_client
                    .open_stream(destination, timeout)
                    .map_err(|e| format!("open `{destination}` failed: {e}"))?;
                hs.set_read_timeout(Some(timeout));
                AdbByteStream::Host(hs)
            }
            AdbRouteKind::NativeUsb { info } => {
                let usb = self.get_or_connect_usb(canonical_id, &info)?;
                let s = usb
                    .open_stream(destination, timeout)
                    .map_err(|e| format!("open USB `{destination}` failed: {e}"))?;
                AdbByteStream::UsbDirect(s)
            }
            AdbRouteKind::DirectTls { ip, port } | AdbRouteKind::DirectTcp { ip, port } => {
                let tcp_arc = self.get_or_connect_tcp(canonical_id, &ip, port)?;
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
                AdbByteStream::UsbDirect(u) => u
                    .read_bytes_timeout(&mut chunk, deadline)
                    .map_err(|e| format!("read USB `{destination}` timeout/failed: {e}"))?,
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
    fn invalidate_ui_cache(&self, canonical_id: &str) {
        let mut st = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(route) = st.routes.get_mut(canonical_id) {
            route.last_ui_at = None;
        }
    }

    fn device_ip_for(&self, canonical_id: &str) -> Option<String> {
        if let Some(route) = self.route_for(canonical_id) {
            let ip = match route.kind {
                AdbRouteKind::OmniUds { ip, .. }
                | AdbRouteKind::HostAdb { ip, .. }
                | AdbRouteKind::DirectTls { ip, .. }
                | AdbRouteKind::DirectTcp { ip, .. } => ip,
                AdbRouteKind::NativeUsb { .. } => String::new(),
            };
            let trimmed = ip.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_owned());
            }
        }
        self.inner
            .device_health(canonical_id)
            .ok()
            .map(|d| d.ip.trim().to_owned())
            .filter(|s| !s.is_empty())
    }

    fn refresh_screen_tree_if_stale(&self, canonical_id: &str, force: bool) {
        if !force
            && self.stream_touched_recently(canonical_id)
            && self
                .inner
                .screen_tree(canonical_id)
                .is_ok_and(|t| !t.nodes.is_empty())
        {
            return;
        }
        let need_poll = if force {
            self.route_for(canonical_id).is_some()
        } else {
            let st = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match st.routes.get(canonical_id) {
                None => false,
                Some(r) => r.last_ui_at.is_none_or(|t| t.elapsed() >= UI_TREE_TTL),
            }
        };
        if !need_poll {
            return;
        }
        let mut raw_xml = self
            .exec_shell_for(canonical_id, UI_DUMP_CMD, UI_DUMP_TIMEOUT)
            .unwrap_or_default();
        if !raw_xml.contains("<node") {
            std::thread::sleep(Duration::from_millis(220));
            raw_xml = self
                .exec_shell_for(canonical_id, UI_DUMP_CMD, UI_DUMP_TIMEOUT)
                .unwrap_or_default();
        }
        if let Some(mut tree) = parse_uiautomator_xml(canonical_id, &raw_xml) {
            let prev_seq = self
                .inner
                .screen_tree(canonical_id)
                .map(|t| t.seq)
                .unwrap_or(0);
            if let Ok(dev) = self.inner.device_health(canonical_id) {
                tree.secure_screen = tree.secure_screen || dev.secure_screen;
                tree.keyguard_locked = tree.keyguard_locked || dev.keyguard_locked;
                if tree.width <= 0 {
                    tree.width = dev.width;
                }
                if tree.height <= 0 {
                    tree.height = dev.height;
                }
            }
            tree.seq = prev_seq + 1;
            self.inner.set_screen_tree(canonical_id, tree);
            let mut st = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(route) = st.routes.get_mut(canonical_id) {
                route.last_ui_at = Some(Instant::now());
            }
        }
    }

    fn send_pxdr_set_text(&self, ip: &str, text: &str) -> Result<(), String> {
        let payload = text.as_bytes();
        let meta = serde_json::json!({
            "id": "omni-cute-gap",
            "name": "Omni-Cute GAP",
            "os": "desktop",
            "tcpPort": PXDR_DEFAULT_PORT,
            "action": "set_text",
            "nodeId": -1,
            "nx": -1.0,
            "ny": -1.0,
            "submit": false,
            "globalAction": 0,
        });
        pixel_core::continuity::send_frame_json(
            ip,
            PXDR_DEFAULT_PORT,
            pixel_core::KIND_SECURE_UI_ACTION,
            &meta,
            payload.len() as u64,
            &mut &payload[..],
        )
        .map_err(|e| format!("PXDR set_text failed on {ip}:{PXDR_DEFAULT_PORT}: {e}"))
    }

    fn send_pxdr_clip_text(&self, ip: &str, text: &str) -> Result<(), String> {
        let payload = text.as_bytes();
        let meta = serde_json::json!({
            "id": "omni-cute-gap",
            "name": "Omni-Cute GAP",
            "os": "desktop",
            "tcpPort": PXDR_DEFAULT_PORT,
        });
        pixel_core::continuity::send_frame_json(
            ip,
            PXDR_DEFAULT_PORT,
            pixel_core::KIND_CLIP_TEXT,
            &meta,
            payload.len() as u64,
            &mut &payload[..],
        )
        .map_err(|e| format!("PXDR clip_text failed on {ip}:{PXDR_DEFAULT_PORT}: {e}"))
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
        self.refresh_screen_tree_if_stale(&canonical, false);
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
            self.invalidate_ui_cache(&canonical);
        }
        self.inner.tap(&canonical, x, y)
    }

    fn tap_node(&self, device_id: &str, node_id: i32) -> BridgeResult<ActionOutcome> {
        self.refresh_devices_if_stale(false);
        let canonical = self.resolve_alias(device_id);
        if !self.inner.has_control_client(&canonical) && self.route_for(&canonical).is_some() {
            self.refresh_screen_tree_if_stale(&canonical, false);
            let tree = self.inner.screen_tree(&canonical)?;
            let node = tree
                .find_node_by_id(node_id)
                .ok_or_else(|| BridgeError::NotFound(format!("ui node `{node_id}`")))?;
            let (cx, cy) = tree
                .best_tap_point_for_node(node_id)
                .unwrap_or_else(|| node.center());
            let cmd = format!("input tap {} {}", cx.max(0), cy.max(0));
            self.exec_shell_for(&canonical, &cmd, SHELL_TIMEOUT)
                .map_err(BridgeError::Unavailable)?;
            self.invalidate_ui_cache(&canonical);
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
            self.invalidate_ui_cache(&canonical);
        }
        self.inner.swipe(&canonical, x1, y1, x2, y2, duration_ms)
    }

    fn type_text(&self, device_id: &str, text: &str) -> BridgeResult<ActionOutcome> {
        self.refresh_devices_if_stale(false);
        let canonical = self.resolve_alias(device_id);
        if !self.inner.has_control_client(&canonical) && self.route_for(&canonical).is_some() {
            let maybe_tree = self
                .inner
                .screen_tree(&canonical)
                .ok()
                .filter(|t| !t.nodes.is_empty())
                .or_else(|| {
                    self.refresh_screen_tree_if_stale(&canonical, false);
                    self.inner.screen_tree(&canonical).ok()
                });
            if let Some(tree) = maybe_tree {
                let has_focused_editable = tree.nodes.iter().any(|n| n.editable && n.focused);
                if !has_focused_editable
                    && let Some(edit_node) = tree.nodes.iter().find(|n| n.editable)
                {
                    let (cx, cy) = tree
                        .best_tap_point_for_node(edit_node.id)
                        .unwrap_or_else(|| edit_node.center());
                    if cx > 0 && cy > 0 {
                        let _ = self.exec_shell_for(
                            &canonical,
                            &format!("input tap {cx} {cy}"),
                            SHELL_TIMEOUT,
                        );
                        std::thread::sleep(Duration::from_millis(180));
                    }
                }
            }

            let mut injected = false;
            if needs_unicode_text_bridge(text)
                && let Some(ip) = self.device_ip_for(&canonical)
            {
                if self.send_pxdr_set_text(&ip, text).is_ok() {
                    std::thread::sleep(Duration::from_millis(120));
                    injected = true;
                } else if self.send_pxdr_clip_text(&ip, text).is_ok() {
                    std::thread::sleep(Duration::from_millis(120));
                    if self
                        .exec_shell_for(&canonical, "input keyevent 279", SHELL_TIMEOUT)
                        .is_ok()
                    {
                        std::thread::sleep(Duration::from_millis(100));
                        injected = true;
                    }
                }
            }
            if !injected {
                let cmd = format!("input text {}", escape_adb_input_text(text));
                self.exec_shell_for(&canonical, &cmd, SHELL_TIMEOUT)
                    .map_err(BridgeError::Unavailable)?;
            }
            self.invalidate_ui_cache(&canonical);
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
            self.invalidate_ui_cache(&canonical);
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
            self.invalidate_ui_cache(&canonical);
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
            self.invalidate_ui_cache(&canonical);
        }
        self.inner.set_orientation(&canonical, mode)
    }

    fn set_clipboard(&self, device_id: &str, text: &str) -> BridgeResult<ActionOutcome> {
        self.refresh_devices_if_stale(false);
        let canonical = self.resolve_alias(device_id);
        if !self.inner.has_control_client(&canonical)
            && let Some(ip) = self.device_ip_for(&canonical)
        {
            let _ = self.send_pxdr_clip_text(&ip, text);
        }
        self.inner.set_clipboard(&canonical, text)
    }

    fn dismiss_notification(&self, device_id: &str, key: &str) -> BridgeResult<ActionOutcome> {
        self.refresh_devices_if_stale(false);
        let canonical = self.resolve_alias(device_id);
        self.invalidate_ui_cache(&canonical);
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

/// Returns `true` when `text` contains non-ASCII Unicode or shell metacharacters that
/// Android `adb shell input text` would drop or misinterpret.
#[must_use]
pub fn needs_unicode_text_bridge(text: &str) -> bool {
    !text.is_ascii()
        || text.contains([';', '"', '\'', '&', '|', '(', ')', '<', '>', '$', '`', '\\'])
}

/// Parses raw `uiautomator dump` XML into a compact [`SecureUiTree`] with 1-based node IDs.
#[must_use]
pub fn parse_uiautomator_xml(device_id: &str, raw_xml: &str) -> Option<SecureUiTree> {
    let mut found_any_tag = false;
    let mut width: i32 = 0;
    let mut height: i32 = 0;
    let mut first_pkg = String::new();
    let mut app_pkg = String::new();
    let mut raw_nodes: Vec<(String, String, String, String, bool, bool, bool, bool, [i32; 4])> =
        Vec::new();

    let mut pos = 0_usize;
    while let Some(rel) = raw_xml[pos..].find("<node") {
        let tag_start = pos + rel + 5;
        let next_b = raw_xml.as_bytes().get(tag_start).copied();
        if !matches!(next_b, Some(b' ' | b'\t' | b'\r' | b'\n')) {
            pos = tag_start;
            continue;
        }
        let mut cursor = tag_start;
        let mut in_quote: Option<u8> = None;
        let bytes = raw_xml.as_bytes();
        let mut tag_end = None;
        while cursor < bytes.len() {
            let b = bytes[cursor];
            if let Some(q) = in_quote {
                if b == q {
                    in_quote = None;
                }
            } else if b == b'"' || b == b'\'' {
                in_quote = Some(b);
            } else if b == b'>' {
                tag_end = Some(cursor);
                break;
            }
            cursor += 1;
        }
        let Some(end_idx) = tag_end else { break };
        found_any_tag = true;
        let attrs = parse_xml_attrs(&raw_xml[tag_start..end_idx]);
        pos = end_idx + 1;

        let text = xml_attr(&attrs, "text");
        let desc = xml_attr(&attrs, "content-desc");
        let res_id = xml_attr(&attrs, "resource-id");
        let cls = xml_attr(&attrs, "class");
        let pkg = xml_attr(&attrs, "package");
        let clickable = xml_attr_bool(&attrs, "clickable");
        let focused = xml_attr_bool(&attrs, "focused");
        let checked = xml_attr_bool(&attrs, "checked");
        let password = xml_attr_bool(&attrs, "password");
        let bounds = match parse_xml_bounds(&xml_attr(&attrs, "bounds")) {
            Some(b) => b,
            None => continue,
        };

        if !pkg.is_empty() {
            if first_pkg.is_empty() {
                first_pkg = pkg.clone();
            }
            if app_pkg.is_empty() && pkg != "com.android.systemui" {
                app_pkg = pkg;
            }
        }
        width = width.max(bounds[2]);
        height = height.max(bounds[3]);

        let [l, t, r, b] = bounds;
        if r <= l || b <= t {
            continue;
        }
        let cls_lower = cls.to_ascii_lowercase();
        let editable = password
            || cls_lower.contains("edittext")
            || cls_lower.contains("autocompletetextview")
            || cls_lower.contains("textinput");
        raw_nodes.push((cls, text, desc, res_id, focused, clickable, editable, checked, bounds));
    }

    if !found_any_tag {
        return None;
    }

    let mut nodes = Vec::with_capacity(MAX_UI_NODES.min(raw_nodes.len()));
    for (cls, text, desc, res_id, focused, clickable, editable, checked, bounds) in raw_nodes {
        if nodes.len() >= MAX_UI_NODES {
            break;
        }
        let [l, t, r, b] = bounds;
        let non_full_clickable =
            clickable && (!res_id.is_empty() || (r - l) < width || (b - t) < height);
        let informative =
            !text.is_empty() || !desc.is_empty() || editable || focused || non_full_clickable;
        if !informative {
            continue;
        }
        let id = (nodes.len() as i32) + 1;
        nodes.push(UiNodeInfo {
            id,
            kind: cls,
            text,
            hint: String::new(),
            desc,
            res_id,
            focused,
            clickable,
            editable,
            checked,
            bounds,
        });
    }

    Some(SecureUiTree {
        device_id: device_id.to_owned(),
        package_name: if app_pkg.is_empty() { first_pkg } else { app_pkg },
        title: String::new(),
        secure_screen: false,
        keyguard_locked: false,
        width,
        height,
        seq: 0,
        nodes,
    })
}

fn parse_xml_attrs(segment: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let bytes = segment.as_bytes();
    let mut i = 0_usize;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] == b'/' {
            break;
        }
        let name_start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'/'
        {
            i += 1;
        }
        let name = segment[name_start..i].to_owned();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || (bytes[i] != b'"' && bytes[i] != b'\'') {
            continue;
        }
        let quote = bytes[i];
        i += 1;
        let val_start = i;
        while i < bytes.len() && bytes[i] != quote {
            i += 1;
        }
        let val = xml_unescape(&segment[val_start..i]);
        if i < bytes.len() {
            i += 1;
        }
        if !name.is_empty() {
            out.push((name, val));
        }
    }
    out
}

fn xml_attr(attrs: &[(String, String)], key: &str) -> String {
    attrs
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.clone())
        .unwrap_or_default()
}

fn xml_attr_bool(attrs: &[(String, String)], key: &str) -> bool {
    attrs
        .iter()
        .find(|(k, _)| k == key)
        .is_some_and(|(_, v)| v.eq_ignore_ascii_case("true"))
}

fn xml_unescape(raw: &str) -> String {
    if !raw.contains('&') {
        return raw.to_owned();
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        if let Some(semi) = after.find(';') {
            let ent = &after[..semi];
            let decoded = match ent {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ if let Some(hex) = ent.strip_prefix("#x").or_else(|| ent.strip_prefix("#X")) => {
                    u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
                }
                _ if let Some(dec) = ent.strip_prefix('#') => {
                    dec.parse::<u32>().ok().and_then(char::from_u32)
                }
                _ => None,
            };
            if let Some(ch) = decoded {
                out.push(ch);
                rest = &after[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    out
}

fn parse_xml_bounds(raw: &str) -> Option<[i32; 4]> {
    let inner = raw.trim().strip_prefix('[')?;
    let (p1, p2) = inner.split_once("][")?;
    let p2 = p2.strip_suffix(']')?;
    let (l, t) = p1.split_once(',')?;
    let (r, b) = p2.split_once(',')?;
    Some([
        l.trim().parse().ok()?,
        t.trim().parse().ok()?,
        r.trim().parse().ok()?,
        b.trim().parse().ok()?,
    ])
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

    #[test]
    fn parse_uiautomator_xml_extracts_telegram_nodes_and_bounds() {
        let xml = r#"<?xml version='1.0' encoding='UTF-8' standalone='yes' ?>
<hierarchy rotation="0">
  <node index="0" text="" resource-id="" class="android.widget.FrameLayout" package="com.android.systemui" content-desc="" clickable="false" focused="false" checked="false" password="false" bounds="[0,0][1080,1924]" />
  <node index="1" text="" resource-id="" class="android.view.ViewGroup" package="org.telegram.messenger" content-desc="Anna. Online. Received at 6:33 PM. Rửa &amp; mở &quot;ok&quot;" clickable="false" focused="false" checked="false" password="false" bounds="[0,523][1080,708]" />
  <node index="2" text="" resource-id="" class="android.view.ViewGroup" package="org.telegram.messenger" content-desc="" clickable="false" focused="false" checked="false" password="false" bounds="[0,0][0,0]" />
  <node index="3" text="" resource-id="org.telegram.messenger:id/msg_input" class="android.widget.EditText" package="org.telegram.messenger" content-desc="Message" clickable="true" focused="true" checked="false" password="false" bounds="[140,1750][920,1890]" />
  <node index="4" text="" resource-id="" class="android.widget.ImageButton" package="org.telegram.messenger" content-desc="More options" clickable="true" focused="false" checked="false" password="false" bounds="[940,98][1066,245]" />
</hierarchy>"#;
        let tree = parse_uiautomator_xml("192.168.1.196:5555", xml).expect("parsed tree");
        assert_eq!(tree.package_name, "org.telegram.messenger");
        assert_eq!(tree.width, 1080);
        assert_eq!(tree.height, 1924);
        assert_eq!(tree.nodes.len(), 3);
        let anna = tree.find_node_by_label("Anna").expect("find Anna node");
        assert_eq!(anna.bounds, [0, 523, 1080, 708]);
        assert!(anna.desc.contains("Rửa & mở \"ok\""));
        assert!(tree.nodes.iter().any(|n| n.editable && n.focused));
    }

    #[test]
    fn needs_unicode_text_bridge_detects_vietnamese_and_shell_punctuation() {
        assert!(!needs_unicode_text_bridge("hello world 123"));
        assert!(needs_unicode_text_bridge("Đúng zậy, hơi bùn vì lạnh"));
        assert!(needs_unicode_text_bridge("ok ;)) =))"));
        assert!(needs_unicode_text_bridge("say \"hi\""));
    }
}
