//! Embedded Native Rust ADB Control-Plane lifecycle, telemetry snapshots, native SPAKE2+TLS1.3
//! pairing, and opt-in graceful `:5037` takeover for `pixel-gap`.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use pixel_core::adb_crypto::AdbCrypto;
use pixel_core::adb_filter::{AdbSessionAuth, BloomStats};
use pixel_core::adb_pair::adb_pair_native;
use pixel_core::adb_server::{
    ActiveLaneInfo, AdbServerConfig, AdbServerHandle, AdbServerMetrics, graceful_takeover_5037,
    query_adb_server_metrics,
};
use pixel_core::adb_usb::{AdbServerOwner, probe_adb_server_owner};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use zeroize::Zeroizing;

use crate::cua::AdbDoctorContext;
use crate::policy::{GapAdbPolicyHook, GuardDecision, SensitiveActionGuard};

/// Canonical CLI / GraphQL / Swift contract string for `:5037` owner.
#[must_use]
pub const fn owner_contract_str(owner: AdbServerOwner) -> &'static str {
    match owner {
        AdbServerOwner::OmniRustDaemon => "omni_rust",
        AdbServerOwner::ExternalGoogleAdb => "external_google_adb",
        AdbServerOwner::NotRunning => "none",
    }
}

/// Live telemetry snapshot of the Hybrid Native Rust ADB Control-Plane.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdbControlPlaneSnapshot {
    pub owner: String,
    pub mode: String,
    pub uds_active: bool,
    pub uds_path: String,
    pub tcp_5037_bound: bool,
    pub tcp_addr: String,
    pub active_devices: usize,
    pub omni_signed_count: u64,
    pub external_adb_count: u64,
    pub realtime_dispatched: u64,
    pub bulk_dispatched: u64,
    pub realtime_preemptions: u64,
    pub bloom_checks: u64,
    pub bloom_hits: u64,
    pub bloom_prefilter_hits: u64,
    pub bloom_replay_rejects: u64,
    pub bloom_rotations: u64,
    pub bloom_generation: u64,
    pub usb_direct_count: usize,
    pub tls_device_count: usize,
    pub blocked_by_policy: u64,
    pub total_connections: u64,
    pub cedar_profile: String,
    pub policy_hook_mounted: bool,
}

impl AdbControlPlaneSnapshot {
    /// Converts this snapshot into a GraphQL object map matching `AdbControlPlaneStatus`.
    #[must_use]
    pub fn to_graphql_map(&self) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("owner".to_owned(), json!(self.owner));
        m.insert("mode".to_owned(), json!(self.mode));
        m.insert("udsActive".to_owned(), json!(self.uds_active));
        m.insert("udsPath".to_owned(), json!(self.uds_path));
        m.insert("udsEndpoint".to_owned(), json!(self.uds_path));
        m.insert("tcp5037Bound".to_owned(), json!(self.tcp_5037_bound));
        m.insert("tcpAddr".to_owned(), json!(self.tcp_addr));
        m.insert("tcpEndpoint".to_owned(), json!(self.tcp_addr));
        m.insert(
            "activeDevices".to_owned(),
            json!(i32::try_from(self.active_devices).unwrap_or(i32::MAX)),
        );
        m.insert(
            "usbDirectCount".to_owned(),
            json!(i32::try_from(self.usb_direct_count).unwrap_or(i32::MAX)),
        );
        m.insert(
            "tlsDeviceCount".to_owned(),
            json!(i32::try_from(self.tls_device_count).unwrap_or(i32::MAX)),
        );
        m.insert(
            "omniSignedCount".to_owned(),
            json!(i32::try_from(self.omni_signed_count).unwrap_or(i32::MAX)),
        );
        m.insert(
            "externalAdbCount".to_owned(),
            json!(i32::try_from(self.external_adb_count).unwrap_or(i32::MAX)),
        );
        let rt_i32 = i32::try_from(self.realtime_dispatched).unwrap_or(i32::MAX);
        let bulk_i32 = i32::try_from(self.bulk_dispatched).unwrap_or(i32::MAX);
        m.insert("realtimeDispatched".to_owned(), json!(rt_i32));
        m.insert("bulkDispatched".to_owned(), json!(bulk_i32));
        m.insert("realtimePkts".to_owned(), json!(rt_i32));
        m.insert("bulkPkts".to_owned(), json!(bulk_i32));
        m.insert(
            "realtimePreemptions".to_owned(),
            json!(i32::try_from(self.realtime_preemptions).unwrap_or(i32::MAX)),
        );
        m.insert(
            "bloomChecks".to_owned(),
            json!(i32::try_from(self.bloom_checks).unwrap_or(i32::MAX)),
        );
        m.insert(
            "bloomHits".to_owned(),
            json!(i32::try_from(self.bloom_hits).unwrap_or(i32::MAX)),
        );
        m.insert(
            "bloomRotations".to_owned(),
            json!(i32::try_from(self.bloom_rotations).unwrap_or(i32::MAX)),
        );
        let bloom_snap = AdbBloomSnapshot {
            checks: self.bloom_checks,
            hits: self.bloom_hits,
            prefilter_hits: self.bloom_prefilter_hits,
            replay_rejects: self.bloom_replay_rejects,
            rotations: self.bloom_rotations,
            generation: self.bloom_generation,
        };
        m.insert("bloom".to_owned(), Value::Object(bloom_snap.to_graphql_map()));
        m.insert(
            "blockedByPolicy".to_owned(),
            json!(i32::try_from(self.blocked_by_policy).unwrap_or(i32::MAX)),
        );
        m.insert(
            "totalConnections".to_owned(),
            json!(i32::try_from(self.total_connections).unwrap_or(i32::MAX)),
        );
        m.insert("cedarProfile".to_owned(), json!(self.cedar_profile));
        m.insert("safetyProfile".to_owned(), json!(self.cedar_profile));
        m.insert(
            "policyHookMounted".to_owned(),
            json!(self.policy_hook_mounted),
        );
        m
    }
}

/// Dual-Lane Priority Scheduler telemetry snapshot exposed over GraphQL `adbLanes`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdbLaneSnapshot {
    pub omni_signed_count: u64,
    pub external_adb_count: u64,
    pub realtime_dispatched: u64,
    pub bulk_dispatched: u64,
    pub realtime_preemptions: u64,
    pub active_lanes: Vec<ActiveLaneInfo>,
}

impl AdbLaneSnapshot {
    /// Converts active lanes into per-row GraphQL `AdbLaneInfo` maps for `Query.adbLanes: [AdbLaneInfo!]!`.
    #[must_use]
    pub fn to_graphql_lane_rows(&self) -> Vec<Map<String, Value>> {
        self.active_lanes
            .iter()
            .map(|l| {
                let priority = if l.lane == "omni_signed" || l.via_uds {
                    "realtime"
                } else {
                    "bulk"
                };
                let mut m = Map::new();
                m.insert("laneId".to_owned(), json!(format!("lane-{}", l.conn_id)));
                m.insert("kind".to_owned(), json!(l.lane));
                m.insert("appId".to_owned(), json!(l.app_id));
                m.insert(
                    "peerPid".to_owned(),
                    json!(l.peer_pid.map(|p| i32::try_from(p).unwrap_or(i32::MAX))),
                );
                m.insert("viaUds".to_owned(), json!(l.via_uds));
                m.insert("priority".to_owned(), json!(priority));
                m.insert(
                    "packetsHandled".to_owned(),
                    json!(i32::try_from(l.packets_handled).unwrap_or(i32::MAX)),
                );
                m.insert(
                    "connId".to_owned(),
                    json!(i32::try_from(l.conn_id).unwrap_or(i32::MAX)),
                );
                m.insert("lane".to_owned(), json!(l.lane));
                m.insert("origin".to_owned(), json!(l.origin));
                m
            })
            .collect()
    }

    #[must_use]
    pub fn to_graphql_map(&self) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert(
            "omniSignedCount".to_owned(),
            json!(i32::try_from(self.omni_signed_count).unwrap_or(i32::MAX)),
        );
        m.insert(
            "externalAdbCount".to_owned(),
            json!(i32::try_from(self.external_adb_count).unwrap_or(i32::MAX)),
        );
        m.insert(
            "realtimeDispatched".to_owned(),
            json!(i32::try_from(self.realtime_dispatched).unwrap_or(i32::MAX)),
        );
        m.insert(
            "bulkDispatched".to_owned(),
            json!(i32::try_from(self.bulk_dispatched).unwrap_or(i32::MAX)),
        );
        m.insert(
            "realtimePreemptions".to_owned(),
            json!(i32::try_from(self.realtime_preemptions).unwrap_or(i32::MAX)),
        );
        m.insert(
            "activeLanes".to_owned(),
            Value::Array(
                self.to_graphql_lane_rows()
                    .into_iter()
                    .map(Value::Object)
                    .collect(),
            ),
        );
        m
    }
}

/// Rotating Bloom Filter telemetry snapshot exposed over GraphQL `adbBloomStats`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdbBloomSnapshot {
    pub checks: u64,
    pub hits: u64,
    pub prefilter_hits: u64,
    pub replay_rejects: u64,
    pub rotations: u64,
    pub generation: u64,
}

impl From<BloomStats> for AdbBloomSnapshot {
    fn from(s: BloomStats) -> Self {
        Self {
            checks: s.checks,
            hits: s.prefilter_hits.saturating_add(s.replay_rejects),
            prefilter_hits: s.prefilter_hits,
            replay_rejects: s.replay_rejects,
            rotations: s.rotations,
            generation: s.generation,
        }
    }
}

impl AdbBloomSnapshot {
    #[must_use]
    pub fn to_graphql_map(&self) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert(
            "checks".to_owned(),
            json!(i32::try_from(self.checks).unwrap_or(i32::MAX)),
        );
        m.insert(
            "hits".to_owned(),
            json!(i32::try_from(self.hits).unwrap_or(i32::MAX)),
        );
        m.insert(
            "prefilterHits".to_owned(),
            json!(i32::try_from(self.prefilter_hits).unwrap_or(i32::MAX)),
        );
        m.insert(
            "replayRejects".to_owned(),
            json!(i32::try_from(self.replay_rejects).unwrap_or(i32::MAX)),
        );
        m.insert(
            "rotations".to_owned(),
            json!(i32::try_from(self.rotations).unwrap_or(i32::MAX)),
        );
        m.insert(
            "generation".to_owned(),
            json!(i32::try_from(self.generation).unwrap_or(i32::MAX)),
        );
        m
    }
}

/// Outcome returned by `adbPairNative` (never contains the pairing code).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdbPairOutcome {
    pub ok: bool,
    pub address: String,
    pub device_guid: Option<String>,
    pub latency_ms: u64,
    pub audit_hash: String,
    pub message: String,
}

impl AdbPairOutcome {
    #[must_use]
    pub fn to_graphql_map(&self) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("ok".to_owned(), json!(self.ok));
        m.insert("address".to_owned(), json!(self.address));
        m.insert("deviceGuid".to_owned(), json!(self.device_guid));
        m.insert(
            "latencyMs".to_owned(),
            json!(i32::try_from(self.latency_ms).unwrap_or(i32::MAX)),
        );
        m.insert("auditHash".to_owned(), json!(self.audit_hash));
        m.insert("message".to_owned(), json!(self.message));
        m
    }
}

/// Outcome returned by opt-in `adbTakeoverServer`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdbTakeoverOutcome {
    pub ok: bool,
    pub previous_owner: String,
    pub owner: String,
    pub tcp_5037_bound: bool,
    pub tcp_endpoint: String,
    pub uds_active: bool,
    pub uds_endpoint: String,
    pub audit_hash: String,
    pub message: String,
}

impl AdbTakeoverOutcome {
    #[must_use]
    pub fn to_graphql_map(&self) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("ok".to_owned(), json!(self.ok));
        m.insert("previousOwner".to_owned(), json!(self.previous_owner));
        m.insert("owner".to_owned(), json!(self.owner));
        m.insert("currentOwner".to_owned(), json!(self.owner));
        m.insert("tcp5037Bound".to_owned(), json!(self.tcp_5037_bound));
        m.insert("tcpEndpoint".to_owned(), json!(self.tcp_endpoint));
        m.insert("udsActive".to_owned(), json!(self.uds_active));
        m.insert("udsEndpoint".to_owned(), json!(self.uds_endpoint));
        m.insert("auditHash".to_owned(), json!(self.audit_hash));
        m.insert("message".to_owned(), json!(self.message));
        m
    }
}

struct AdbControlPlaneInner {
    enabled: bool,
    configured_tcp_addr: SocketAddr,
    uds_path: Option<PathBuf>,
    session_auth: AdbSessionAuth,
    policy_hook: Arc<GapAdbPolicyHook>,
    guard: SensitiveActionGuard,
    server: Mutex<Option<AdbServerHandle>>,
}

/// Shared handle managing the embedded Native Rust ADB multiplexer (`:5037` + private `adb.sock`),
/// Cedar transport policy hook, native SPAKE2+TLS1.3 pairing, and opt-in `:5037` takeover.
#[derive(Clone)]
pub struct AdbControlPlaneHandle {
    inner: Arc<AdbControlPlaneInner>,
}

impl std::fmt::Debug for AdbControlPlaneHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AdbControlPlaneHandle")
            .field("enabled", &self.inner.enabled)
            .field("configured_tcp_addr", &self.inner.configured_tcp_addr)
            .field("uds_path", &self.inner.uds_path)
            .finish_non_exhaustive()
    }
}

impl AdbControlPlaneHandle {
    /// Starts the embedded Native Rust ADB server in **passive coexistence** mode:
    /// - Binds `tcp_addr` (e.g. `127.0.0.1:5037` or ephemeral `127.0.0.1:0`) if free.
    /// - If Android Studio / Google `adb` already owns `tcp_addr`, yields `:5037` cleanly and
    ///   binds private `uds_path` (`~/.omni-cute/adb.sock`, `0o600`) instead — NEVER auto-killing
    ///   external `adb`!
    /// - Mounts `policy_hook` (Cedar + M20 + unified BLAKE3 audit chain) from byte 0.
    pub fn start_passive(
        tcp_addr: Option<SocketAddr>,
        uds_path: Option<PathBuf>,
        session_auth: AdbSessionAuth,
        policy_hook: Arc<GapAdbPolicyHook>,
    ) -> Result<Self, String> {
        let configured_tcp_addr = tcp_addr.unwrap_or_else(|| {
            SocketAddr::from(([127, 0, 0, 1], pixel_core::ADB_HOST_DEFAULT_PORT))
        });
        let mut cfg = AdbServerConfig::ephemeral(uds_path.clone(), session_auth.clone());
        cfg.tcp_bind_addr = tcp_addr;
        cfg.allow_passive_uds_fallback = true;
        let handle = AdbServerHandle::start(cfg, policy_hook.clone())
            .map_err(|e| format!("failed to start passive native Rust ADB server: {e}"))?;
        let effective_tcp_addr = handle.tcp_addr().unwrap_or(configured_tcp_addr);
        let guard = policy_hook.guard().clone();
        Ok(Self {
            inner: Arc::new(AdbControlPlaneInner {
                enabled: true,
                configured_tcp_addr: effective_tcp_addr,
                uds_path,
                session_auth,
                policy_hook,
                guard,
                server: Mutex::new(Some(handle)),
            }),
        })
    }

    /// Creates a control-plane handle without spawning a local multiplexer listener
    /// (still supports live passive status probes, native pairing, and explicit takeover).
    #[must_use]
    pub fn disabled(
        tcp_addr: SocketAddr,
        uds_path: Option<PathBuf>,
        session_auth: AdbSessionAuth,
        policy_hook: Arc<GapAdbPolicyHook>,
    ) -> Self {
        let guard = policy_hook.guard().clone();
        Self {
            inner: Arc::new(AdbControlPlaneInner {
                enabled: false,
                configured_tcp_addr: tcp_addr,
                uds_path,
                session_auth,
                policy_hook,
                guard,
                server: Mutex::new(None),
            }),
        }
    }

    /// Returns the actual bound TCP address if the embedded server owns a TCP listener.
    #[must_use]
    pub fn bound_tcp_addr(&self) -> Option<SocketAddr> {
        self.inner
            .server
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .and_then(AdbServerHandle::tcp_addr)
    }

    /// Returns the configured target TCP address (`127.0.0.1:5037` or ephemeral test port).
    #[must_use]
    pub fn configured_tcp_addr(&self) -> SocketAddr {
        self.inner.configured_tcp_addr
    }

    /// Returns the private UDS path if configured (`~/.omni-cute/adb.sock`).
    #[must_use]
    pub fn uds_path(&self) -> Option<&Path> {
        self.inner.uds_path.as_deref()
    }

    /// Returns a clone of the session authenticator (`AdbSessionAuth`).
    #[must_use]
    pub fn session_auth(&self) -> AdbSessionAuth {
        self.inner.session_auth.clone()
    }

    /// Returns `true` when the embedded ADB multiplexer handle is active.
    #[must_use]
    pub fn is_running(&self) -> bool {
        self.inner
            .server
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some()
    }

    fn raw_metrics(&self) -> Option<AdbServerMetrics> {
        if let Some(ref srv) = *self
            .inner
            .server
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
        {
            return Some(srv.metrics());
        }
        // Fallback: query an external Omni Rust daemon over UDS or TCP if one is running.
        query_adb_server_metrics(
            self.inner.uds_path.as_deref(),
            self.inner.configured_tcp_addr,
            Some(&self.inner.session_auth),
        )
        .ok()
    }

    /// Captures a live [`AdbControlPlaneSnapshot`] combining embedded/remote Rust metrics,
    /// passive `:5037` owner probe, Bloom stats, Dual-Lane counts, and active Cedar profile.
    #[must_use]
    pub fn status_snapshot(&self) -> AdbControlPlaneSnapshot {
        let local_metrics = self
            .inner
            .server
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .map(AdbServerHandle::metrics);
        let cedar_profile = self.inner.guard.profile().as_str().to_owned();
        let uds_path_str = self
            .inner
            .uds_path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default();

        if let Some(m) = local_metrics {
            let tcp_bound = m.tcp_addr.is_some();
            let uds_active = m.uds_path.is_some();
            let tcp_addr = m
                .tcp_addr
                .clone()
                .unwrap_or_else(|| self.inner.configured_tcp_addr.to_string());
            let (owner, mode) = if tcp_bound {
                ("omni_rust".to_owned(), "rust_native".to_owned())
            } else {
                let tcp_owner = probe_adb_server_owner(
                    self.inner.configured_tcp_addr,
                    Some(&self.inner.session_auth),
                );
                match tcp_owner {
                    AdbServerOwner::ExternalGoogleAdb => (
                        "external_google_adb".to_owned(),
                        "hybrid_android_studio".to_owned(),
                    ),
                    AdbServerOwner::OmniRustDaemon => {
                        ("omni_rust".to_owned(), "rust_native".to_owned())
                    }
                    AdbServerOwner::NotRunning => (
                        if uds_active { "omni_rust" } else { "none" }.to_owned(),
                        "rust_uds_only".to_owned(),
                    ),
                }
            };
            return AdbControlPlaneSnapshot {
                owner,
                mode,
                uds_active,
                uds_path: m.uds_path.unwrap_or(uds_path_str),
                tcp_5037_bound: tcp_bound,
                tcp_addr,
                active_devices: m.active_devices,
                omni_signed_count: m.omni_signed_count,
                external_adb_count: m.external_adb_count,
                realtime_dispatched: m.realtime_dispatched,
                bulk_dispatched: m.bulk_dispatched,
                realtime_preemptions: m.realtime_preemptions,
                bloom_checks: m.bloom_stats.checks,
                bloom_hits: m
                    .bloom_stats
                    .prefilter_hits
                    .saturating_add(m.bloom_stats.replay_rejects),
                bloom_prefilter_hits: m.bloom_stats.prefilter_hits,
                bloom_replay_rejects: m.bloom_stats.replay_rejects,
                bloom_rotations: m.bloom_stats.rotations,
                bloom_generation: m.bloom_stats.generation,
                usb_direct_count: m.usb_direct_count,
                tls_device_count: m.tls_device_count,
                blocked_by_policy: m.blocked_by_policy,
                total_connections: m.total_connections,
                cedar_profile,
                policy_hook_mounted: true,
            };
        }

        // No embedded server in this handle — probe external daemon passively.
        let tcp_owner = probe_adb_server_owner(
            self.inner.configured_tcp_addr,
            Some(&self.inner.session_auth),
        );
        #[cfg(unix)]
        let uds_active = self.inner.uds_path.as_deref().is_some_and(|p| {
            pixel_core::adb_usb::probe_adb_uds_owner(p, Some(&self.inner.session_auth))
                == AdbServerOwner::OmniRustDaemon
        });
        #[cfg(not(unix))]
        let uds_active = false;

        let remote_metrics = self.raw_metrics();
        let tcp_5037_bound = tcp_owner == AdbServerOwner::OmniRustDaemon;
        let (owner, mode) = match tcp_owner {
            AdbServerOwner::OmniRustDaemon => ("omni_rust".to_owned(), "rust_native".to_owned()),
            AdbServerOwner::ExternalGoogleAdb => (
                "external_google_adb".to_owned(),
                "hybrid_android_studio".to_owned(),
            ),
            AdbServerOwner::NotRunning => (
                if uds_active { "omni_rust" } else { "none" }.to_owned(),
                "rust_uds_only".to_owned(),
            ),
        };

        let m = remote_metrics;
        AdbControlPlaneSnapshot {
            owner,
            mode,
            uds_active,
            uds_path: uds_path_str,
            tcp_5037_bound,
            tcp_addr: self.inner.configured_tcp_addr.to_string(),
            active_devices: m.as_ref().map_or(0, |x| x.active_devices),
            omni_signed_count: m.as_ref().map_or(0, |x| x.omni_signed_count),
            external_adb_count: m.as_ref().map_or(0, |x| x.external_adb_count),
            realtime_dispatched: m.as_ref().map_or(0, |x| x.realtime_dispatched),
            bulk_dispatched: m.as_ref().map_or(0, |x| x.bulk_dispatched),
            realtime_preemptions: m.as_ref().map_or(0, |x| x.realtime_preemptions),
            bloom_checks: m.as_ref().map_or(0, |x| x.bloom_stats.checks),
            bloom_hits: m.as_ref().map_or(0, |x| {
                x.bloom_stats
                    .prefilter_hits
                    .saturating_add(x.bloom_stats.replay_rejects)
            }),
            bloom_prefilter_hits: m.as_ref().map_or(0, |x| x.bloom_stats.prefilter_hits),
            bloom_replay_rejects: m.as_ref().map_or(0, |x| x.bloom_stats.replay_rejects),
            bloom_rotations: m.as_ref().map_or(0, |x| x.bloom_stats.rotations),
            bloom_generation: m.as_ref().map_or(0, |x| x.bloom_stats.generation),
            usb_direct_count: m.as_ref().map_or(0, |x| x.usb_direct_count),
            tls_device_count: m.as_ref().map_or(0, |x| x.tls_device_count),
            blocked_by_policy: m.as_ref().map_or(0, |x| x.blocked_by_policy),
            total_connections: m.as_ref().map_or(0, |x| x.total_connections),
            cedar_profile,
            policy_hook_mounted: true,
        }
    }

    /// Returns Dual-Lane Priority Scheduler telemetry snapshot.
    #[must_use]
    pub fn lanes_snapshot(&self) -> AdbLaneSnapshot {
        match self.raw_metrics() {
            Some(m) => AdbLaneSnapshot {
                omni_signed_count: m.omni_signed_count,
                external_adb_count: m.external_adb_count,
                realtime_dispatched: m.realtime_dispatched,
                bulk_dispatched: m.bulk_dispatched,
                realtime_preemptions: m.realtime_preemptions,
                active_lanes: m.active_lanes,
            },
            None => AdbLaneSnapshot {
                omni_signed_count: 0,
                external_adb_count: 0,
                realtime_dispatched: 0,
                bulk_dispatched: 0,
                realtime_preemptions: 0,
                active_lanes: Vec::new(),
            },
        }
    }

    /// Returns Rotating Bloom Filter telemetry snapshot.
    #[must_use]
    pub fn bloom_snapshot(&self) -> AdbBloomSnapshot {
        match self.raw_metrics() {
            Some(m) => AdbBloomSnapshot::from(m.bloom_stats),
            None => AdbBloomSnapshot {
                checks: 0,
                hits: 0,
                prefilter_hits: 0,
                replay_rejects: 0,
                rotations: 0,
                generation: 0,
            },
        }
    }

    /// Builds an [`AdbDoctorContext`] for GAP `v1.5.1` doctor reporting (`CUA-016`).
    #[must_use]
    pub fn doctor_context(&self) -> AdbDoctorContext {
        let s = self.status_snapshot();
        AdbDoctorContext {
            enabled: self.inner.enabled,
            owner: s.owner,
            mode: s.mode,
            uds_active: s.uds_active,
            tcp_5037_bound: s.tcp_5037_bound,
            policy_hook_mounted: s.policy_hook_mounted,
            cedar_profile: s.cedar_profile,
            bloom_checks: s.bloom_checks,
            bloom_hits: s.bloom_hits,
            bloom_rotations: s.bloom_rotations,
            blocked_by_policy: s.blocked_by_policy,
        }
    }

    /// Executes 100% pure-Rust Android 11–16 Wireless Debugging pairing (TLS 1.3 + SPAKE2/Ed25519
    /// + AES-128-GCM) using a [`Zeroizing<String>`] pairing code.
    ///
    /// Never writes the pairing code to logs, errors, or the BLAKE3 audit chain.
    pub fn pair_native(
        &self,
        address: &str,
        pairing_code: Zeroizing<String>,
        timeout: Duration,
    ) -> Result<AdbPairOutcome, String> {
        let clean_addr = address.trim();
        if clean_addr.is_empty() {
            return Err("pairing `address` must not be empty".to_owned());
        }
        if pairing_code.trim().is_empty() {
            return Err("pairing code must not be empty".to_owned());
        }
        let started = Instant::now();
        let (crypto, _) = AdbCrypto::load_default_or_create()
            .map_err(|e| pixel_core::scrub_secret_text(&e, pairing_code.as_str()))?;
        let res = adb_pair_native(clean_addr, pairing_code.trim(), &crypto, timeout)
            .map_err(|e| pixel_core::scrub_secret_text(&e, pairing_code.as_str()));
        // Drop pairing_code immediately after handshake + defensive error scrubbing to zeroize memory ASAP.
        drop(pairing_code);
        let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let redacted_target = format!("host:pair:<REDACTED>:{clean_addr}");

        match res {
            Ok(paired) => {
                let msg = format!(
                    "Paired natively with {} (guid={})",
                    paired.peer_addr, paired.device_guid
                );
                let audit_hash = self.inner.guard.record_adb_audit(
                    "adbPairNative",
                    clean_addr,
                    &redacted_target,
                    GuardDecision::Allow,
                    &msg,
                );
                Ok(AdbPairOutcome {
                    ok: true,
                    address: paired.peer_addr,
                    device_guid: Some(paired.device_guid),
                    latency_ms,
                    audit_hash,
                    message: msg,
                })
            }
            Err(err) => {
                let audit_hash = self.inner.guard.record_adb_audit(
                    "adbPairNative",
                    clean_addr,
                    &redacted_target,
                    GuardDecision::Deny,
                    &format!("native pairing failed: {err}"),
                );
                Ok(AdbPairOutcome {
                    ok: false,
                    address: clean_addr.to_owned(),
                    device_guid: None,
                    latency_ms,
                    audit_hash,
                    message: err,
                })
            }
        }
    }

    /// Explicit operator opt-in graceful takeover of TCP `:5037` from external Google `adb`.
    ///
    /// Refuses unless `approved == true` (enforcing passive Android Studio coexistence by default).
    pub fn takeover_5037(&self, approved: bool) -> Result<AdbTakeoverOutcome, String> {
        let target_addr = self.inner.configured_tcp_addr;
        if !approved {
            let reason =
                "adbTakeoverServer denied: requires explicit approved=true (passive Android Studio coexistence)"
                    .to_owned();
            let _ = self.inner.guard.record_adb_audit(
                "adbTakeoverServer",
                &target_addr.to_string(),
                "adb-server:takeover",
                GuardDecision::Deny,
                &reason,
            );
            return Err(reason);
        }

        let mut slot = self
            .inner
            .server
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        if let Some(ref srv) = *slot
            && srv.tcp_addr().is_some()
        {
            let msg = format!("Native Rust ADB server already owns {target_addr}");
            let audit_hash = self.inner.guard.record_adb_audit(
                "adbTakeoverServer",
                &target_addr.to_string(),
                "adb-server:takeover",
                GuardDecision::Allow,
                &msg,
            );
            return Ok(AdbTakeoverOutcome {
                ok: true,
                previous_owner: "omni_rust".to_owned(),
                owner: "omni_rust".to_owned(),
                tcp_5037_bound: true,
                tcp_endpoint: srv
                    .tcp_addr()
                    .map(|a| a.to_string())
                    .unwrap_or_else(|| target_addr.to_string()),
                uds_active: srv.uds_path().is_some(),
                uds_endpoint: srv
                    .uds_path()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default(),
                audit_hash,
                message: msg,
            });
        }

        let prev_owner = probe_adb_server_owner(target_addr, Some(&self.inner.session_auth));
        let previous_owner_str = owner_contract_str(prev_owner).to_owned();

        // Shut down our passive UDS-only handle first so takeover can cleanly re-bind both TCP + UDS.
        if let Some(old) = slot.take() {
            old.shutdown();
        }

        let mut cfg = AdbServerConfig::ephemeral(
            self.inner.uds_path.clone(),
            self.inner.session_auth.clone(),
        );
        cfg.tcp_bind_addr = Some(target_addr);
        cfg.allow_passive_uds_fallback = false;

        match graceful_takeover_5037(target_addr, cfg, self.inner.policy_hook.clone()) {
            Ok(new_srv) => {
                let tcp_bound = new_srv.tcp_addr().is_some();
                let tcp_endpoint = new_srv
                    .tcp_addr()
                    .map(|a| a.to_string())
                    .unwrap_or_else(|| target_addr.to_string());
                let uds_active = new_srv.uds_path().is_some();
                let uds_endpoint = new_srv
                    .uds_path()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default();
                *slot = Some(new_srv);
                let msg = format!(
                    "Gracefully took over {target_addr} from `{previous_owner_str}` (owner=omni_rust)"
                );
                let audit_hash = self.inner.guard.record_adb_audit(
                    "adbTakeoverServer",
                    &target_addr.to_string(),
                    "adb-server:takeover",
                    GuardDecision::Allow,
                    &msg,
                );
                Ok(AdbTakeoverOutcome {
                    ok: true,
                    previous_owner: previous_owner_str,
                    owner: "omni_rust".to_owned(),
                    tcp_5037_bound: tcp_bound,
                    tcp_endpoint,
                    uds_active,
                    uds_endpoint,
                    audit_hash,
                    message: msg,
                })
            }
            Err(err) => {
                // Restore passive UDS fallback so local clients keep working even if takeover failed.
                let mut fallback_cfg = AdbServerConfig::ephemeral(
                    self.inner.uds_path.clone(),
                    self.inner.session_auth.clone(),
                );
                fallback_cfg.tcp_bind_addr = None;
                fallback_cfg.allow_passive_uds_fallback = true;
                if let Ok(restored) =
                    AdbServerHandle::start(fallback_cfg, self.inner.policy_hook.clone())
                {
                    *slot = Some(restored);
                }
                let msg = format!("Takeover of {target_addr} failed: {err}");
                let _ = self.inner.guard.record_adb_audit(
                    "adbTakeoverServer",
                    &target_addr.to_string(),
                    "adb-server:takeover",
                    GuardDecision::Deny,
                    &msg,
                );
                Err(msg)
            }
        }
    }

    /// Gracefully shuts down the embedded Native Rust ADB server (if owned).
    pub fn shutdown(&self) {
        if let Some(srv) = self
            .inner
            .server
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            srv.shutdown();
        }
    }
}
