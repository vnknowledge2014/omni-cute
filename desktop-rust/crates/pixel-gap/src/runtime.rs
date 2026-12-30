use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::fs;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use gap_core::config::{A2aRuntimeProfile, DEFAULT_CUA_DENIED_APPS, GapConfig};
use gap_core::context::{Budget, Principal, PrincipalKind, RequestContext, TraceCtx};
use gap_core::decision::{
    DecideBatchRequest, DecisionBatchView, DecisionCriterionInput, DecisionQuestionInput,
    DecisionQuestionKind,
};
use gap_core::ids::TenantId;
use gap_core::snapshot::TrustTier;
use gap_core::traits::GraphqlResponse;
use gap_core::transport_mode::{
    HttpServerModeConfig, LocalIpcModeConfig, OfflineLanModeConfig, TransportModesConfig,
};
use gap_sec::authz::{DEFAULT_CEDAR_SCHEMA, PolicyStore};
use gap_sec::crypto::{Ed25519SigningKey, blake3_hash, hex_encode};
use gap_server::{EmbeddedGateway, EmbeddedGatewayBuilder, LanPqcServerMaterial, Uuid};
use pixel_core::adb_filter::{AdbSessionAuth, default_uds_socket_path};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::a2a_agent::{A2aPromptResult, OmniCuteA2aAgent};
use crate::adb_control::{AdbControlPlaneHandle, AdbControlPlaneSnapshot, AdbTakeoverOutcome};
use crate::bridge::SharedDeviceBridge;
use crate::connector::{AgentConfigSnapshot, OmniCuteDeviceConnector};
use crate::cua::{
    CompiledAndroidMacro, CuaMacroStep, CuaSessionControl, DEFAULT_CUA_MAX_ACTIONS,
    GAP_PROTOCOL_VERSION, GapBrowserCuaConfig, GapComputerCuaConfig, GapDoctorCheck,
    GapDoctorReport, GapPendingApproval, compile_android_macro, extract_all_pending_approvals,
    run_gap_doctor_with_adb,
};
use crate::fleet::OmniCuteFleetRuntimeProvider;
use crate::llm::{GapLlmConfig, LlmHealthCheck};
use crate::policy::{AuditRecord, GapAdbPolicyHook, GapSafetyProfile, SensitiveActionGuard};
use crate::s1_bridge::{
    OllamaS1Bridge, S1HealthCheck, S1ProviderPreset, canonical_s1_provider_id,
    ollama_systemone_url, resolve_s1_api_key, test_s1_connection,
};

/// Errors produced while spawning or interacting with [`GapAgentRuntime`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuntimeError {
    Config(String),
    Gateway(String),
    Transport(String),
    Execution(String),
    Stopped(String),
}

impl fmt::Display for RuntimeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Config(msg) => write!(f, "configuration error: {msg}"),
            Self::Gateway(msg) => write!(f, "gateway error: {msg}"),
            Self::Transport(msg) => write!(f, "transport error: {msg}"),
            Self::Execution(msg) => write!(f, "execution error: {msg}"),
            Self::Stopped(msg) => write!(f, "runtime stopped: {msg}"),
        }
    }
}

impl std::error::Error for RuntimeError {}

/// Optional GAP `v2.2.0` System-1 (`Laya` / `Jev` / `Gemini Decisions`) router configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GapRouterConfig {
    /// Selected System-1 decision provider (`disabled`, `laya_candle`, `laya_serve`,
    /// `jev_lts`, `gemini_decisions`, `http_sidecar`, or legacy `jev` / `gemini_decision_1` / `receptron_laya`).
    pub provider: String,
    /// Optional provider base or full endpoint URL (`http://` or native `gap-net` PQC `https://`).
    pub endpoint: Option<String>,
    /// Optional provider model override (`gemini-decision-2`, `jev-1.16.0`, `vega`, etc.).
    pub model: Option<String>,
    /// Environment variable NAME (never raw secret) mapped to `api_key_secret = "env://<VAR>"`.
    pub api_key_env: Option<String>,
    /// Outbound PQC TLS 1.3 mode (`hybrid_preferred`, `hybrid_strict`, or `classical_only`).
    pub pqc_tls_mode: String,
    /// Optional conformal abstention threshold in `0.0..=1.0` (e.g. `laya_serve`).
    pub min_confidence: Option<f64>,
    /// Optional token budget override (`64..=131_072`, e.g. `73_728` for `Vega-U`).
    pub max_len: Option<usize>,
    /// Per-call S1 inference preemption timeout in milliseconds (`10..=10_000`, default `400`).
    pub timeout_ms: u64,
}

impl Default for GapRouterConfig {
    fn default() -> Self {
        Self {
            provider: "disabled".to_owned(),
            endpoint: None,
            model: None,
            api_key_env: None,
            pqc_tls_mode: "hybrid_preferred".to_owned(),
            min_confidence: None,
            max_len: None,
            timeout_ms: 400,
        }
    }
}

/// Returns the default GAP NGC-over-UDS peer socket path (`~/.gap/run/omni-cute.sock` on Unix,
/// matching `FED-020` alongside `~/.gap/run/omni-music.sock`).
#[must_use]
pub fn default_gap_peer_uds_path() -> Option<PathBuf> {
    #[cfg(unix)]
    {
        std::env::var_os("HOME")
            .filter(|h| !h.is_empty())
            .map(|h| PathBuf::from(h).join(".gap").join("run").join("omni-cute.sock"))
    }
    #[cfg(not(unix))]
    {
        None
    }
}

/// Configuration for [`GapAgentRuntime`].
#[derive(Clone)]
pub struct GapAgentConfig {
    /// Enables the embedded HTTP/2 server serving `/graphql`, `/a2a`, `/.well-known/agent-card.json`,
    /// `/mcp`, `/ag-ui`, and `/gap/ngc/v1/*` (`true` default). Set `false` (`--no-http`) for pure
    /// Unix socket / 0-TCP-port desktop subgraph operation.
    pub enable_http: bool,
    /// HTTP server listen address serving `/graphql`, `/a2a`, `/.well-known/agent-card.json`, and `/mcp`.
    /// Defaults to `127.0.0.1:5577`.
    pub http_addr: SocketAddr,
    /// Optional local IPC endpoint path (GraphQL-over-UDS NDJSON socket on Unix, named pipe on Windows).
    pub ipc_path: Option<PathBuf>,
    /// Optional NGC-over-UDS peer subgraph socket path (default `None` in isolated runtimes;
    /// CLI/GUI default to `~/.gap/run/omni-cute.sock` on Unix per `FED-020`).
    pub peer_uds_path: Option<PathBuf>,
    /// When `true` (or when `enable_http == false`), failure to bind `peer_uds_path` is fatal.
    /// When `false`, `AddrInUse` degrades gracefully to a warning so secondary GUI instances stay up.
    pub peer_uds_required: bool,
    /// Enables the `lan+pqc://` post-quantum TLS 1.3 LAN mesh listener.
    pub enable_lan_pqc: bool,
    /// Listen address used when `enable_lan_pqc` is `true` (defaults to `127.0.0.1:9444`).
    pub lan_listen_addr: SocketAddr,
    /// Active Cedar + [`SensitiveActionGuard`] safety profile.
    pub safety_profile: GapSafetyProfile,
    /// Optional explicit advertised A2A base URL in `/.well-known/agent-card.json`.
    pub a2a_base_url: Option<String>,
    /// Optional persistent directory for SQLite audit/task/idempotency stores.
    /// When `None`, an isolated temporary directory is created and cleaned up on shutdown.
    pub state_dir: Option<PathBuf>,
    /// Logical GAP federation node identifier.
    pub node_id: String,
    /// Optional bearer API key registered alongside local loopback dev access.
    pub api_key: Option<String>,
    /// Optional explicit TLS certificate/key material for `offline_lan`.
    pub lan_tls_material: Option<LanPqcServerMaterial>,
    /// Optional GAP `v2.2.0` System-1 Decision Router v2 configuration (`[router]`).
    pub router: Option<GapRouterConfig>,
    /// Optional System-2 LLM Planner configuration (LiteLLM, OpenRouter, 9Router, Anthropic, OpenAI, Ollama, Gemini).
    pub llm: Option<GapLlmConfig>,
    /// Enables LMAX `[gateway.fast_path]` Cedar-isolated `OperationCache` (`true` default, `RUN-107`).
    pub enable_fast_path: bool,
    /// Enables LMAX `[exec.micro_batch]` read coalescing (`true` default, `RUN-105`).
    pub enable_micro_batch: bool,
    /// Enables `[gateway.response_cache]` (`false` default so live T1 Android queries are never stale; T2/CUA always excluded per `CUA-014`).
    pub enable_response_cache: bool,
    /// Bounded max mutating actions allowed per CUA session (`CUA-010`).
    pub cua_max_actions: u32,
    /// Optional embedded `gap-ngc-browser` branch configuration (`CUA-001`..`CUA-007`).
    pub browser_cua: Option<GapBrowserCuaConfig>,
    /// Optional embedded `gap-ngc-computer` branch configuration (`CUA-001`..`CUA-010`).
    pub computer_cua: Option<GapComputerCuaConfig>,
    /// Enables the embedded Native Rust ADB Multiplexer (`:5037` passive coexistence + private UDS
    /// `adb.sock`) with live Cedar [`GapAdbPolicyHook`] (`true` default).
    pub enable_adb_mux: bool,
    /// Optional explicit TCP bind address for the embedded ADB multiplexer.
    /// Defaults to `127.0.0.1:5037` when `state_dir` is persistent, or ephemeral `127.0.0.1:0`
    /// when `state_dir` is `None` (preventing parallel test port collisions).
    pub adb_tcp_addr: Option<SocketAddr>,
    /// Optional explicit Unix Domain Socket path for the embedded ADB multiplexer.
    /// Defaults to `~/.omni-cute/adb.sock` when `state_dir` is persistent, or
    /// `<temp_state_dir>/adb.sock` when `state_dir` is `None`.
    pub adb_uds_path: Option<PathBuf>,
    /// Enables inbound NGC peer federation RPCs (`/gap/ngc/v1/Describe`, `/gap/ngc/v1/*`).
    /// Enabled by default under `profile = "dev"` so peer agents can discover schema & metadata.
    pub enable_peer_federation: bool,
    /// Dual-tier GAP `v2.2.0` A2A runtime profile (`"lite"` default or `"enterprise"`, `PROF-001`).
    pub a2a_runtime_profile: String,
    /// Opt-in `T0/T1` fleet introspection (`PROF-005`; only active when `a2a_runtime_profile = "enterprise"`).
    pub enable_fleet_introspection: bool,
}

impl fmt::Debug for GapAgentConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GapAgentConfig")
            .field("enable_http", &self.enable_http)
            .field("http_addr", &self.http_addr)
            .field("ipc_path", &self.ipc_path)
            .field("peer_uds_path", &self.peer_uds_path)
            .field("peer_uds_required", &self.peer_uds_required)
            .field("enable_lan_pqc", &self.enable_lan_pqc)
            .field("lan_listen_addr", &self.lan_listen_addr)
            .field("safety_profile", &self.safety_profile)
            .field("a2a_base_url", &self.a2a_base_url)
            .field("state_dir", &self.state_dir)
            .field("node_id", &self.node_id)
            .field("has_api_key", &self.api_key.is_some())
            .field("has_lan_tls_material", &self.lan_tls_material.is_some())
            .field("router", &self.router)
            .field("llm", &self.llm)
            .field("enable_fast_path", &self.enable_fast_path)
            .field("enable_micro_batch", &self.enable_micro_batch)
            .field("enable_response_cache", &self.enable_response_cache)
            .field("cua_max_actions", &self.cua_max_actions)
            .field("browser_cua", &self.browser_cua)
            .field("computer_cua", &self.computer_cua)
            .field("enable_adb_mux", &self.enable_adb_mux)
            .field("adb_tcp_addr", &self.adb_tcp_addr)
            .field("adb_uds_path", &self.adb_uds_path)
            .field("enable_peer_federation", &self.enable_peer_federation)
            .field("a2a_runtime_profile", &self.a2a_runtime_profile)
            .field("enable_fleet_introspection", &self.enable_fleet_introspection)
            .finish()
    }
}

impl Default for GapAgentConfig {
    fn default() -> Self {
        Self {
            enable_http: true,
            http_addr: SocketAddr::from(([127, 0, 0, 1], 5577)),
            ipc_path: None,
            peer_uds_path: None,
            peer_uds_required: false,
            enable_lan_pqc: false,
            lan_listen_addr: SocketAddr::from(([127, 0, 0, 1], 9444)),
            safety_profile: GapSafetyProfile::Standard,
            a2a_base_url: None,
            state_dir: None,
            node_id: "omni-cute-gap".to_owned(),
            api_key: None,
            lan_tls_material: None,
            router: None,
            llm: None,
            enable_fast_path: true,
            enable_micro_batch: true,
            enable_response_cache: false,
            cua_max_actions: DEFAULT_CUA_MAX_ACTIONS,
            browser_cua: None,
            computer_cua: None,
            enable_adb_mux: true,
            adb_tcp_addr: None,
            adb_uds_path: None,
            enable_peer_federation: true,
            a2a_runtime_profile: "lite".to_owned(),
            enable_fleet_introspection: false,
        }
    }
}

/// Live status snapshot of [`GapAgentRuntime`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GapAgentStatus {
    pub gap_version: String,
    pub running: bool,
    pub safety_profile: GapSafetyProfile,
    pub http_endpoint: Option<String>,
    pub ipc_endpoint: Option<String>,
    pub peer_uds_endpoint: Option<String>,
    pub lan_pqc_endpoint: Option<String>,
    pub active_mode_count: u8,
    pub warnings_count: usize,
    pub warnings: Vec<String>,
    pub audit_entries: usize,
    pub snapshot_generation: u64,
    pub router_id: String,
    pub using_s1: bool,
    pub llm_provider: String,
    pub llm_model: String,
    pub llm_endpoint: String,
    pub llm_enabled: bool,
    pub browser_cua_enabled: bool,
    pub computer_cua_enabled: bool,
    pub kill_switch_triggered: bool,
    pub cua_actions_used: u32,
    pub cua_max_actions: u32,
    pub fast_path_enabled: bool,
    pub micro_batch_enabled: bool,
    pub response_cache_enabled: bool,
    pub a2a_runtime_profile: String,
    pub fleet_introspection_enabled: bool,
}

/// Isolated background Tokio runtime hosting an embedded GAP gateway for Omni-Cute.
pub struct GapAgentRuntime {
    rt_handle: tokio::runtime::Handle,
    gateway: Arc<EmbeddedGateway>,
    gap_cfg: Arc<GapConfig>,
    bridge: SharedDeviceBridge,
    guard: SensitiveActionGuard,
    policy_store: Arc<PolicyStore>,
    adb_control: AdbControlPlaneHandle,
    a2a_agent: OmniCuteA2aAgent,
    cua_ctrl: CuaSessionControl,
    macro_traces: Arc<Mutex<HashMap<String, Vec<CuaMacroStep>>>>,
    llm_config: Option<GapLlmConfig>,
    router_config: Option<GapRouterConfig>,
    config_snapshot: Arc<RwLock<AgentConfigSnapshot>>,
    browser_cua_enabled: bool,
    computer_cua_enabled: bool,
    http_enabled: bool,
    peer_uds_endpoint: Option<String>,
    fast_path_enabled: bool,
    micro_batch_enabled: bool,
    response_cache_enabled: bool,
    a2a_runtime_profile: String,
    fleet_introspection_enabled: bool,
    warnings: Vec<String>,
    shutdown_tx: Mutex<Option<mpsc::Sender<()>>>,
    host_thread: Mutex<Option<JoinHandle<()>>>,
    owned_temp_dir: Option<PathBuf>,
    stopped: Arc<std::sync::atomic::AtomicBool>,
}

impl fmt::Debug for GapAgentRuntime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GapAgentRuntime")
            .field("status", &self.status())
            .finish_non_exhaustive()
    }
}

struct SpawnReady {
    rt_handle: tokio::runtime::Handle,
    gateway: Arc<EmbeddedGateway>,
    gap_cfg: Arc<GapConfig>,
    peer_uds_endpoint: Option<String>,
    warnings: Vec<String>,
}

impl GapAgentRuntime {
    /// Spawns an isolated background Tokio runtime, assembles [`EmbeddedGateway`] with
    /// [`OmniCuteDeviceConnector`] and [`OmniCuteA2aAgent`], and enables configured transport modes.
    pub fn spawn(config: GapAgentConfig, bridge: SharedDeviceBridge) -> Result<Self, RuntimeError> {
        // All transports (HTTP, local IPC, peer UDS, LAN PQC) may be disabled for zero-port
        // in-process mode (`agent local-rpc`, desktop on-demand runtime, CLI `test-llm`).
        let (state_dir, owned_temp_dir) = match &config.state_dir {
            Some(dir) => {
                fs::create_dir_all(dir)
                    .map_err(|e| RuntimeError::Config(format!("create state_dir failed: {e}")))?;
                (dir.clone(), None)
            }
            None => {
                // Keep temp dir short so macOS Unix domain sockets (`SUN_LEN` = 104 bytes) always fit.
                let uid = Uuid::now_v7();
                let b = uid.as_bytes();
                let short = u64::from_be_bytes([b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]]);
                let dir = pixel_core::private_runtime_temp_dir()
                    .join(format!("pg-{:x}-{short:x}", std::process::id()));
                pixel_core::adb_filter::ensure_secure_dir(&dir).map_err(|e| {
                    RuntimeError::Config(format!("create temp state_dir failed: {e}"))
                })?;
                (dir.clone(), Some(dir))
            }
        };
        ensure_receipt_signing_key(&state_dir)?;

        let guard = SensitiveActionGuard::new(config.safety_profile);
        let policy_store = Arc::new(
            config
                .safety_profile
                .compile_policy_store()
                .map_err(|e| RuntimeError::Config(format!("Cedar policy compile failed: {e}")))?,
        );
        guard.attach_policy_store(Arc::clone(&policy_store));

        // Mount Native Rust ADB Control-Plane with live Cedar `GapAdbPolicyHook` + unified BLAKE3 audit.
        // Isolate UDS/session key/ephemeral TCP inside `owned_temp_dir` when `state_dir` is `None`
        // so parallel unit tests never collide with global `~/.omni-cute/adb.sock` or `:5037`.
        let is_ephemeral_runtime = owned_temp_dir.is_some();
        let adb_policy_hook = Arc::new(GapAdbPolicyHook::new(
            guard.clone(),
            Arc::clone(&policy_store),
        ));
        let effective_adb_tcp = config.adb_tcp_addr.unwrap_or_else(|| {
            if is_ephemeral_runtime {
                SocketAddr::from(([127, 0, 0, 1], 0))
            } else {
                SocketAddr::from(([127, 0, 0, 1], pixel_core::ADB_HOST_DEFAULT_PORT))
            }
        });
        let effective_adb_uds = if cfg!(unix) {
            config.adb_uds_path.clone().or_else(|| {
                if is_ephemeral_runtime {
                    Some(state_dir.join("adb.sock"))
                } else {
                    default_uds_socket_path()
                }
            })
        } else {
            None
        };
        let isolated_ephemeral_adb = is_ephemeral_runtime
            && config.adb_uds_path.is_none()
            && config.adb_tcp_addr.is_none();
        let adb_session_auth = if isolated_ephemeral_adb {
            AdbSessionAuth::ephemeral()
        } else {
            match AdbSessionAuth::load_default_or_create() {
                Ok(auth) => auth,
                Err(e) if config.enable_adb_mux => {
                    return Err(RuntimeError::Config(format!(
                        "failed to load persistent ADB session auth key (~/.omni-cute/adb-session.key): {e}"
                    )));
                }
                Err(_) => AdbSessionAuth::ephemeral(),
            }
        };
        let adb_control = if config.enable_adb_mux {
            match AdbControlPlaneHandle::start_passive(
                Some(effective_adb_tcp),
                effective_adb_uds.clone(),
                adb_session_auth.clone(),
                Arc::clone(&adb_policy_hook),
            ) {
                Ok(h) => h,
                Err(_) => AdbControlPlaneHandle::disabled(
                    effective_adb_tcp,
                    effective_adb_uds,
                    adb_session_auth,
                    adb_policy_hook,
                ),
            }
        } else {
            AdbControlPlaneHandle::disabled(
                effective_adb_tcp,
                effective_adb_uds,
                adb_session_auth,
                adb_policy_hook,
            )
        };

        let orig_router = config.router.clone();
        if let Some(ref router) = orig_router {
            let canon_s1 = canonical_s1_provider_id(&router.provider);
            let preset = S1ProviderPreset::for_id(canon_s1);
            if matches!(
                canon_s1,
                "ollama_cloud" | "gemini_decisions" | "gemini_decision_1"
            ) && resolve_s1_api_key(router).0.is_none()
            {
                return Err(RuntimeError::Config(format!(
                    "Thiếu API key cho S1 `{canon_s1}` (hãy nhập ở ô S1 Key hoặc export `{}`)",
                    preset.default_api_key_env
                )));
            }
        }

        let browser_cua_enabled = config.browser_cua.as_ref().is_some_and(|b| b.enabled);
        let computer_cua_enabled = config.computer_cua.as_ref().is_some_and(|c| c.enabled);
        let fast_path_enabled = config.enable_fast_path;
        let micro_batch_enabled = config.enable_micro_batch;
        let response_cache_enabled = config.enable_response_cache;
        let cua_ctrl = CuaSessionControl::new(config.cua_max_actions);
        let macro_traces: Arc<Mutex<HashMap<String, Vec<CuaMacroStep>>>> =
            Arc::new(Mutex::new(HashMap::new()));

        let llm_enabled = config.llm.as_ref().is_some_and(GapLlmConfig::is_enabled);
        let init_s1_provider = orig_router
            .as_ref()
            .map(|r| canonical_s1_provider_id(&r.provider).to_owned())
            .filter(|s| s != "disabled")
            .unwrap_or_else(|| "disabled".to_owned());
        let a2a_profile_str = parse_a2a_profile_str(&config.a2a_runtime_profile)?;
        let a2a_profile_enum = match a2a_profile_str {
            "enterprise" => A2aRuntimeProfile::Enterprise,
            _ => A2aRuntimeProfile::Lite,
        };
        let fleet_introspection_enabled =
            a2a_profile_str == "enterprise" && config.enable_fleet_introspection;

        let init_snapshot = AgentConfigSnapshot {
            gap_version: GAP_PROTOCOL_VERSION.to_owned(),
            s1_provider: init_s1_provider.clone(),
            s1_router_id: "baseline".to_owned(),
            using_s1: false,
            llm_provider: if llm_enabled {
                config
                    .llm
                    .as_ref()
                    .map(|l| l.effective_provider_id().to_owned())
                    .unwrap_or_else(|| "disabled".to_owned())
            } else {
                "disabled".to_owned()
            },
            llm_model: if llm_enabled {
                config
                    .llm
                    .as_ref()
                    .map(GapLlmConfig::effective_model)
                    .unwrap_or_default()
            } else {
                String::new()
            },
            llm_endpoint: if llm_enabled {
                config
                    .llm
                    .as_ref()
                    .map(GapLlmConfig::effective_endpoint)
                    .unwrap_or_default()
            } else {
                String::new()
            },
            llm_enabled,
            browser_cua_enabled,
            computer_cua_enabled,
            fast_path_enabled,
            micro_batch_enabled,
            response_cache_enabled,
            a2a_runtime_profile: a2a_profile_str.to_owned(),
            fleet_introspection_enabled,
        };
        let config_snapshot = Arc::new(RwLock::new(init_snapshot));

        let a2a_agent = OmniCuteA2aAgent::with_cua_runtime(
            bridge.clone(),
            guard.clone(),
            config.llm.clone(),
            init_s1_provider.as_str(),
            cua_ctrl.clone(),
            Arc::clone(&macro_traces),
            fast_path_enabled,
            micro_batch_enabled,
            response_cache_enabled,
        )
        .with_router_config(orig_router.clone());
        a2a_agent.attach_adb_control(adb_control.clone());
        let connector = OmniCuteDeviceConnector::with_cua_runtime(
            bridge.clone(),
            guard.clone(),
            Arc::clone(&config_snapshot),
            cua_ctrl.clone(),
            Arc::clone(&macro_traces),
        )
        .with_adb_control(adb_control.clone())
        .with_a2a_agent(a2a_agent.clone());
        // Pre-validate base config cleanly before spawning background runtime thread.
        let _ = build_gap_config(&config, &state_dir)?;
        let a2a_base_url = config
            .a2a_base_url
            .clone()
            .unwrap_or_else(|| format!("http://{}", config.http_addr));

        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<SpawnReady, RuntimeError>>(1);
        let (shutdown_tx, shutdown_rx) = mpsc::channel::<()>();

        let ps_clone = Arc::clone(&policy_store);
        let a2a_clone = a2a_agent.clone();
        let cfg_clone = config.clone();
        let bridge_clone_for_fleet = bridge.clone();
        let orig_router_clone = orig_router.clone();
        let state_dir_clone = state_dir.clone();
        let snap_clone = Arc::clone(&config_snapshot);
        let snap_for_self = Arc::clone(&config_snapshot);

        let host_thread = std::thread::Builder::new()
            .name("pixel-gap-host".to_owned())
            .spawn(move || {
                let rt = match tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .thread_name("pixel-gap-rt")
                    .build()
                {
                    Ok(rt) => rt,
                    Err(err) => {
                        let _ = ready_tx.send(Err(RuntimeError::Gateway(format!(
                            "failed to start tokio runtime: {err}"
                        ))));
                        return;
                    }
                };
                let rt_handle = rt.handle().clone();

                struct BootOk {
                    gateway: Arc<EmbeddedGateway>,
                    gap_cfg: Arc<GapConfig>,
                    ollama_bridge: Option<OllamaS1Bridge>,
                    peer_uds_endpoint: Option<String>,
                    peer_uds_shutdown: Option<gap_ngc_sdk::uds::CancellationToken>,
                    peer_uds_task: Option<tokio::task::JoinHandle<()>>,
                    peer_uds_cleanup_path: Option<PathBuf>,
                    warnings: Vec<String>,
                }

                let boot_res: Result<BootOk, RuntimeError> = rt
                    .block_on(async move {
                        let mut ollama_bridge: Option<OllamaS1Bridge> = None;
                        let mut router_override: Option<GapRouterConfig> = None;

                        if let Some(ref r) = orig_router_clone {
                            let canon = canonical_s1_provider_id(&r.provider);
                            if canon == "ollama_local" || canon == "ollama_cloud" {
                                let preset = S1ProviderPreset::for_id(canon);
                                let ep = r
                                    .endpoint
                                    .as_deref()
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                    .unwrap_or(preset.default_endpoint)
                                    .to_owned();
                                let mdl = r
                                    .model
                                    .as_deref()
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                    .unwrap_or(preset.default_model)
                                    .to_owned();
                                let (key_val, _) = resolve_s1_api_key(r);
                                let timeout = Duration::from_millis(r.timeout_ms.clamp(2_000, 12_000));
                                let bridge = OllamaS1Bridge::start(ep, mdl.clone(), key_val, timeout)
                                    .await
                                    .map_err(RuntimeError::Config)?;
                                router_override = Some(GapRouterConfig {
                                    provider: "http_sidecar".to_owned(),
                                    endpoint: Some(bridge.endpoint_url().to_owned()),
                                    model: Some(mdl),
                                    api_key_env: None,
                                    pqc_tls_mode: "classical_only".to_owned(),
                                    min_confidence: None,
                                    max_len: None,
                                    timeout_ms: r.timeout_ms.clamp(2_000, 10_000),
                                });
                                ollama_bridge = Some(bridge);
                            }
                        }

                        let gap_cfg = build_gap_config_with_override_router(
                            &cfg_clone,
                            &state_dir_clone,
                            router_override.as_ref(),
                        )?;
                        let gap_cfg_arc = Arc::new(gap_cfg.clone());

                        let peer_connector = connector.clone();
                        let fleet_provider = Arc::new(OmniCuteFleetRuntimeProvider::new(
                            cfg_clone.node_id.clone(),
                            a2a_profile_enum,
                            bridge_clone_for_fleet,
                            Arc::clone(&snap_clone),
                        ));
                        let gw = EmbeddedGatewayBuilder::from_config(gap_cfg)
                            .with_base_dir(&state_dir_clone)
                            .with_sqlite_path(state_dir_clone.join("context.db"))
                            .with_branch("omni_cute", TrustTier::T1, connector)
                            .map_err(|e| RuntimeError::Gateway(e.to_string()))?
                            .with_a2a_text_agent(Arc::new(a2a_clone.clone()))
                            .with_a2a_base_url(a2a_base_url)
                            .with_a2a_fleet_provider(fleet_provider)
                            .with_policy_store(ps_clone)
                            .build()
                            .await
                            .map_err(|e| RuntimeError::Gateway(e.to_string()))?;
                        let gw_arc = Arc::new(gw);
                        a2a_clone.attach_runtime_handles(Arc::clone(&gw_arc), Arc::clone(&gap_cfg_arc));

                        {
                            let discovery = &gw_arc.assembled().discovery;
                            let live_rid = if let Some(ref r) = orig_router_clone {
                                let canon = canonical_s1_provider_id(&r.provider);
                                if (canon == "ollama_local" || canon == "ollama_cloud")
                                    && discovery.using_s1
                                {
                                    let preset = S1ProviderPreset::for_id(canon);
                                    let mdl = r
                                        .model
                                        .as_deref()
                                        .map(str::trim)
                                        .filter(|s| !s.is_empty())
                                        .unwrap_or(preset.default_model);
                                    format!("s1:{canon}:{mdl}")
                                } else {
                                    discovery.router_id().to_owned()
                                }
                            } else {
                                discovery.router_id().to_owned()
                            };
                            a2a_clone.set_s1_router_label(live_rid.clone());
                            let mut s = snap_clone
                                .write()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            s.s1_router_id = live_rid;
                            s.using_s1 = discovery.using_s1;
                        }

                        let mut warnings: Vec<String> = gw_arc
                            .warnings()
                            .iter()
                            .map(|w| format!("[{}] {}: {}", w.branch_id, w.code, w.message))
                            .collect();

                        if cfg_clone.enable_lan_pqc {
                            let mat = match cfg_clone.lan_tls_material {
                                Some(m) => m,
                                None => generate_dev_lan_tls_material(&cfg_clone.node_id)?,
                            };
                            gw_arc.transport_controller().set_lan_tls_material(mat);
                        }

                        let mut modes = TransportModesConfig {
                            local_ipc: LocalIpcModeConfig::default(),
                            offline_lan: OfflineLanModeConfig::default(),
                            http_server: HttpServerModeConfig {
                                enabled: cfg_clone.enable_http,
                                listen_override: cfg_clone
                                    .enable_http
                                    .then(|| cfg_clone.http_addr.to_string()),
                            },
                        };

                        #[cfg(unix)]
                        if let Some(ref ipc) = cfg_clone.ipc_path {
                            modes.local_ipc = LocalIpcModeConfig {
                                enabled: true,
                                unix_socket: Some(ipc.display().to_string()),
                                ..LocalIpcModeConfig::default()
                            };
                        }
                        #[cfg(not(unix))]
                        let _ = &cfg_clone.ipc_path;

                        if cfg_clone.enable_lan_pqc {
                            modes.offline_lan = OfflineLanModeConfig {
                                enabled: true,
                                listen: cfg_clone.lan_listen_addr.to_string(),
                                lan_allow_cidrs: vec![
                                    "127.0.0.0/8".to_owned(),
                                    "10.0.0.0/8".to_owned(),
                                    "172.16.0.0/12".to_owned(),
                                    "192.168.0.0/16".to_owned(),
                                ],
                                ..OfflineLanModeConfig::default()
                            };
                        }

                        if let Err(err) = gw_arc.set_transport_modes(modes.clone()).await {
                            let msg = err.to_string();
                            let msg_lc = msg.to_ascii_lowercase();
                            let is_in_use = msg_lc.contains("address already in use")
                                || msg_lc.contains("addrinuse")
                                || msg_lc.contains("eaddrinuse")
                                || msg_lc.contains("already bound")
                                || msg_lc.contains("already in use");
                            if cfg_clone.ipc_path.is_some()
                                && !cfg_clone.enable_http
                                && !cfg_clone.peer_uds_required
                                && is_in_use
                            {
                                warnings.push(format!(
                                    "[local_ipc] WARN: socket already in use ({msg}); continuing in-process with 0 local IPC socket"
                                ));
                                modes.local_ipc = LocalIpcModeConfig::default();
                                gw_arc
                                    .set_transport_modes(modes)
                                    .await
                                    .map_err(|e| RuntimeError::Transport(e.to_string()))?;
                            } else {
                                return Err(RuntimeError::Transport(msg));
                            }
                        }

                        let mut peer_uds_endpoint: Option<String> = None;
                        let mut peer_uds_shutdown: Option<gap_ngc_sdk::uds::CancellationToken> = None;
                        let mut peer_uds_task: Option<tokio::task::JoinHandle<()>> = None;
                        let mut peer_uds_cleanup_path: Option<PathBuf> = None;

                        #[cfg(unix)]
                        if let Some(ref sock_path) = cfg_clone.peer_uds_path {
                            let bind_res = gap_ngc_sdk::uds::bind_secure_uds(sock_path)
                                .and_then(|listener| {
                                    gap_ngc_sdk::uds::socket_owner_uid(sock_path)
                                        .map(|uid| (listener, uid))
                                });
                            match bind_res {
                                Ok((listener, owner_uid)) => {
                                    let cancel = gap_ngc_sdk::uds::CancellationToken::new();
                                    let cancel_bg = cancel.clone();
                                    let core = Arc::new(gap_ngc_sdk::core::ServerCore::new(
                                        peer_connector,
                                        gap_ngc_sdk::core::ServerConfig::default(),
                                    ));
                                    let handle = tokio::spawn(async move {
                                        let _ = gap_ngc_sdk::uds::serve_uds_with_listener(
                                            listener,
                                            owner_uid,
                                            core,
                                            gap_ngc_sdk::uds::UdsServeOptions::default(),
                                            cancel_bg,
                                        )
                                        .await;
                                    });
                                    peer_uds_endpoint =
                                        Some(format!("unix://{}", sock_path.display()));
                                    peer_uds_shutdown = Some(cancel);
                                    peer_uds_task = Some(handle);
                                    peer_uds_cleanup_path = Some(sock_path.clone());
                                }
                                Err(err) => {
                                    if cfg_clone.peer_uds_required
                                        || err.kind() != std::io::ErrorKind::AddrInUse
                                    {
                                        gw_arc.transport_controller().shutdown().await;
                                        return Err(RuntimeError::Transport(format!(
                                            "failed to bind NGC peer UDS {}: {err}",
                                            sock_path.display()
                                        )));
                                    }
                                    warnings.push(format!(
                                        "[peer_uds] WARN: {} already in use ({err}); continuing without owning peer UDS",
                                        sock_path.display()
                                    ));
                                }
                            }
                        }
                        #[cfg(not(unix))]
                        let _ = (&cfg_clone.peer_uds_path, &peer_connector);

                        Ok(BootOk {
                            gateway: gw_arc,
                            gap_cfg: gap_cfg_arc,
                            ollama_bridge,
                            peer_uds_endpoint,
                            peer_uds_shutdown,
                            peer_uds_task,
                            peer_uds_cleanup_path,
                            warnings,
                        })
                    });

                match boot_res {
                    Ok(boot) => {
                        let gw_for_shutdown = Arc::clone(&boot.gateway);
                        let ollama_bridge = boot.ollama_bridge;
                        let peer_uds_shutdown = boot.peer_uds_shutdown;
                        let peer_uds_task = boot.peer_uds_task;
                        let peer_uds_cleanup_path = boot.peer_uds_cleanup_path;
                        let shutdown_peer_uds = move || async move {
                            if let Some(cancel) = peer_uds_shutdown {
                                cancel.cancel();
                            }
                            if let Some(task) = peer_uds_task {
                                let _ = tokio::time::timeout(Duration::from_secs(2), task).await;
                            }
                            if let Some(path) = peer_uds_cleanup_path {
                                let _ = fs::remove_file(path);
                            }
                        };
                        if ready_tx
                            .send(Ok(SpawnReady {
                                rt_handle,
                                gateway: boot.gateway,
                                gap_cfg: boot.gap_cfg,
                                peer_uds_endpoint: boot.peer_uds_endpoint,
                                warnings: boot.warnings,
                            }))
                            .is_err()
                        {
                            rt.block_on(async move {
                                shutdown_peer_uds().await;
                                drop(ollama_bridge);
                                gw_for_shutdown.transport_controller().shutdown().await;
                            });
                            return;
                        }
                        let _ = shutdown_rx.recv();
                        rt.block_on(async move {
                            shutdown_peer_uds().await;
                            drop(ollama_bridge);
                            gw_for_shutdown.transport_controller().shutdown().await;
                        });
                        drop(rt);
                    }
                    Err(err) => {
                        let _ = ready_tx.send(Err(err));
                        drop(rt);
                    }
                }
            })
            .map_err(|e| RuntimeError::Gateway(format!("failed to spawn host thread: {e}")))?;

        let ready = match ready_rx.recv() {
            Ok(Ok(r)) => r,
            Ok(Err(e)) => {
                let _ = host_thread.join();
                if let Some(ref dir) = owned_temp_dir {
                    let _ = fs::remove_dir_all(dir);
                }
                return Err(e);
            }
            Err(_) => {
                let _ = host_thread.join();
                if let Some(ref dir) = owned_temp_dir {
                    let _ = fs::remove_dir_all(dir);
                }
                return Err(RuntimeError::Gateway(
                    "host runtime thread exited unexpectedly".to_owned(),
                ));
            }
        };

        Ok(Self {
            rt_handle: ready.rt_handle,
            gateway: ready.gateway,
            gap_cfg: ready.gap_cfg,
            bridge,
            guard,
            policy_store,
            adb_control,
            a2a_agent,
            cua_ctrl,
            macro_traces,
            llm_config: config.llm,
            router_config: orig_router,
            config_snapshot: snap_for_self,
            browser_cua_enabled,
            computer_cua_enabled,
            http_enabled: config.enable_http,
            peer_uds_endpoint: ready.peer_uds_endpoint,
            fast_path_enabled,
            micro_batch_enabled,
            response_cache_enabled,
            a2a_runtime_profile: a2a_profile_str.to_owned(),
            fleet_introspection_enabled,
            warnings: ready.warnings,
            shutdown_tx: Mutex::new(Some(shutdown_tx)),
            host_thread: Mutex::new(Some(host_thread)),
            owned_temp_dir,
            stopped: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        })
    }

    /// Returns a point-in-time status snapshot of active transports, safety profile, warnings,
    /// and audit count.
    #[must_use]
    pub fn status(&self) -> GapAgentStatus {
        let running = !self.stopped.load(std::sync::atomic::Ordering::Acquire);
        let t_status = self.gateway.transport_controller().status();
        let discovery = &self.gateway.assembled().discovery;
        let snap_rid = self
            .config_snapshot
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .s1_router_id
            .clone();
        let router_id = if snap_rid.is_empty() || snap_rid == "baseline" {
            discovery.router_id().to_owned()
        } else {
            snap_rid
        };
        let llm_enabled = self.llm_config.as_ref().is_some_and(GapLlmConfig::is_enabled);
        GapAgentStatus {
            gap_version: GAP_PROTOCOL_VERSION.to_owned(),
            running,
            safety_profile: self.guard.profile(),
            http_endpoint: t_status.http_server.bound_endpoint,
            ipc_endpoint: t_status.local_ipc.bound_endpoint,
            peer_uds_endpoint: self.peer_uds_endpoint.clone(),
            lan_pqc_endpoint: t_status.offline_lan.bound_endpoint,
            active_mode_count: t_status.active_mode_count,
            warnings_count: self.warnings.len(),
            warnings: self.warnings.clone(),
            audit_entries: self.guard.audit_log().len(),
            snapshot_generation: self.gateway.assembled().snapshot_handle.generation(),
            router_id,
            using_s1: discovery.using_s1,
            llm_provider: if llm_enabled {
                self.llm_config
                    .as_ref()
                    .map(|l| l.effective_provider_id().to_owned())
                    .unwrap_or_else(|| "disabled".to_owned())
            } else {
                "disabled".to_owned()
            },
            llm_model: if llm_enabled {
                self.llm_config
                    .as_ref()
                    .map(GapLlmConfig::effective_model)
                    .unwrap_or_default()
            } else {
                String::new()
            },
            llm_endpoint: if llm_enabled {
                self.llm_config
                    .as_ref()
                    .map(GapLlmConfig::effective_endpoint)
                    .unwrap_or_default()
            } else {
                String::new()
            },
            llm_enabled,
            browser_cua_enabled: self.browser_cua_enabled,
            computer_cua_enabled: self.computer_cua_enabled,
            kill_switch_triggered: self.cua_ctrl.is_triggered(),
            cua_actions_used: self.cua_ctrl.actions_used(),
            cua_max_actions: self.cua_ctrl.max_actions(),
            fast_path_enabled: self.fast_path_enabled,
            micro_batch_enabled: self.micro_batch_enabled,
            response_cache_enabled: self.response_cache_enabled,
            a2a_runtime_profile: self.a2a_runtime_profile.clone(),
            fleet_introspection_enabled: self.fleet_introspection_enabled,
        }
    }

    /// Returns composition and `FED-013` warnings recorded at gateway assembly (empty on clean setup).
    #[must_use]
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// Returns the currently pinned gateway snapshot handle for caller-constructed [`RequestContext`]s.
    #[must_use]
    pub fn snapshot(&self) -> Arc<gap_core::snapshot::Snapshot> {
        self.gateway.assembled().snapshot_handle.pin()
    }

    /// Borrows the shared [`SharedDeviceBridge`].
    #[must_use]
    pub const fn bridge(&self) -> &SharedDeviceBridge {
        &self.bridge
    }

    /// Borrows the [`SensitiveActionGuard`].
    #[must_use]
    pub const fn guard(&self) -> &SensitiveActionGuard {
        &self.guard
    }

    /// Borrows the underlying [`EmbeddedGateway`].
    #[must_use]
    pub const fn gateway(&self) -> &Arc<EmbeddedGateway> {
        &self.gateway
    }

    /// Borrows the live Cedar [`PolicyStore`].
    #[must_use]
    pub const fn policy_store(&self) -> &Arc<PolicyStore> {
        &self.policy_store
    }

    /// Borrows the embedded Native Rust ADB [`AdbControlPlaneHandle`].
    #[must_use]
    pub const fn adb_control(&self) -> &AdbControlPlaneHandle {
        &self.adb_control
    }

    /// Returns a live [`AdbControlPlaneSnapshot`] for UI/CLI/GraphQL observability.
    #[must_use]
    pub fn adb_status(&self) -> AdbControlPlaneSnapshot {
        self.adb_control.status_snapshot()
    }

    /// Executes opt-in graceful takeover of loopback `:5037` from external Google `adb`.
    pub fn adb_takeover(&self, approved: bool) -> Result<AdbTakeoverOutcome, RuntimeError> {
        self.adb_control
            .takeover_5037(approved)
            .map_err(RuntimeError::Transport)
    }

    /// Borrows the shared CUA v2.2.0 [`CuaSessionControl`] (`KillSwitch` + action budget).
    #[must_use]
    pub const fn cua_control(&self) -> &CuaSessionControl {
        &self.cua_ctrl
    }

    /// Triggers the cooperative CUA KillSwitch and appends a BLAKE3 audit entry (`CUA-010`).
    pub fn trigger_kill_switch(&self, reason: &str) -> String {
        self.cua_ctrl.trigger(reason);
        self.guard.record_control_audit("killSwitch", "cua", reason)
    }

    /// Resets the cooperative CUA KillSwitch and action counter, appending a BLAKE3 audit entry.
    pub fn reset_kill_switch(&self) -> String {
        self.cua_ctrl.reset();
        self.guard
            .record_control_audit("resetKillSwitch", "cua", "operator reset kill switch")
    }

    /// Evaluates a bounded non-generative System-1 decision batch via `EmbeddedGateway::decide` (`GQL-025`).
    pub fn decide(
        &self,
        prompt: &str,
        options: Vec<String>,
    ) -> Result<DecisionBatchView, RuntimeError> {
        if self.stopped.load(std::sync::atomic::Ordering::Acquire) {
            return Err(RuntimeError::Stopped(
                "cannot run decide after shutdown".to_owned(),
            ));
        }
        let q = if options.len() >= 2 {
            DecisionQuestionInput {
                key: "decision".to_owned(),
                kind: DecisionQuestionKind::Choice,
                instructions: prompt.trim().to_owned(),
                criteria: options
                    .iter()
                    .enumerate()
                    .map(|(i, opt)| DecisionCriterionInput {
                        key: format!("opt_{i}"),
                        description: opt.clone(),
                    })
                    .collect(),
            }
        } else {
            DecisionQuestionInput {
                key: "decision".to_owned(),
                kind: DecisionQuestionKind::Noul,
                instructions: prompt.trim().to_owned(),
                criteria: vec![
                    DecisionCriterionInput {
                        key: "true".to_owned(),
                        description: "Yes / matches condition".to_owned(),
                    },
                    DecisionCriterionInput {
                        key: "false".to_owned(),
                        description: "No / does not match condition".to_owned(),
                    },
                ],
            }
        };
        let req = DecideBatchRequest {
            state_jcs: serde_json::to_string(&json!({ "prompt": prompt.trim() }))
                .unwrap_or_else(|_| "{}".to_owned()),
            questions: vec![q],
        };
        let gw = Arc::clone(&self.gateway);
        let (tx, rx) = mpsc::sync_channel(1);
        self.rt_handle.spawn(async move {
            let ctx = build_in_process_context(&gw);
            let res = gw.decide(&ctx, req).await;
            let _ = tx.send(res);
        });
        match rx.recv() {
            Ok(Ok(view)) => Ok(view),
            Ok(Err(e)) => Err(RuntimeError::Execution(e.to_string())),
            Err(_) => Err(RuntimeError::Execution(
                "background runtime dropped decide response".to_owned(),
            )),
        }
    }

    /// Runs GAP `v2.2.0` doctor diagnostics across CUA branches, LMAX engine, S1 router, KillSwitch,
    /// Native Rust ADB Control-Plane/Cedar policy hook, and BLAKE3 audit (`CUA-016`).
    #[must_use]
    pub fn doctor_report(&self) -> GapDoctorReport {
        let audit_ok = self.guard.verify_chain().is_ok();
        let audit_entries = self.guard.audit_log().len();
        let st = self.status();
        let adb_ctx = self.adb_control.doctor_context();
        let mut report = run_gap_doctor_with_adb(
            &self.gap_cfg,
            &self.cua_ctrl,
            audit_ok,
            audit_entries,
            &st.router_id,
            st.using_s1,
            self.fast_path_enabled,
            self.micro_batch_enabled,
            self.response_cache_enabled,
            Some(&adb_ctx),
        );
        let http_lbl = if self.http_enabled { "enabled" } else { "disabled" };
        let peer_uds_lbl = st.peer_uds_endpoint.as_deref().unwrap_or("disabled");
        let ipc_lbl = st.ipc_endpoint.as_deref().unwrap_or("disabled");
        report.checks.push(GapDoctorCheck {
            name: "peer.local_transports".to_owned(),
            ok: true,
            severity: "ok".to_owned(),
            detail: format!(
                "http={http_lbl}, peer_uds={peer_uds_lbl}, local_ipc={ipc_lbl}, stdio=supported"
            ),
        });
        report.passed = report.checks.iter().filter(|c| c.severity == "ok").count();
        report.failed = report.checks.iter().filter(|c| c.severity == "fail").count();
        report.warnings = report.checks.iter().filter(|c| c.severity == "warn").count();
        report.ok = report.failed == 0;
        report
    }

    /// Compiles recorded non-secret mutations for `device_id` into a deterministic BLAKE3 macro (`CUA-012`).
    pub fn compile_macro(
        &self,
        device_id: &str,
        name: &str,
    ) -> Result<CompiledAndroidMacro, RuntimeError> {
        let trace = self
            .macro_traces
            .lock()
            .ok()
            .and_then(|s| s.get(device_id).cloned())
            .unwrap_or_default();
        compile_android_macro(device_id, name, &trace).map_err(RuntimeError::Config)
    }

    /// Atomically updates [`GapSafetyProfile`] for both [`SensitiveActionGuard`] and Cedar [`PolicyStore`].
    pub fn set_safety_profile(&self, profile: GapSafetyProfile) -> Result<(), RuntimeError> {
        self.guard
            .set_profile(profile)
            .map_err(|e| RuntimeError::Config(format!("failed to reload Cedar profile: {e}")))
    }

    /// Returns the BLAKE3 hash-chained audit log recorded by [`SensitiveActionGuard`].
    #[must_use]
    pub fn audit_log(&self) -> Vec<AuditRecord> {
        self.guard.audit_log()
    }

    /// Executes a GAP-QL document in process on the isolated background Tokio runtime.
    pub fn execute_graphql(
        &self,
        query: &str,
        variables: Value,
    ) -> Result<GraphqlResponse, RuntimeError> {
        if self.stopped.load(std::sync::atomic::Ordering::Acquire) {
            return Err(RuntimeError::Stopped(
                "cannot execute GraphQL after shutdown".to_owned(),
            ));
        }
        let gw = Arc::clone(&self.gateway);
        let q = query.to_owned();
        let (tx, rx) = mpsc::sync_channel(1);
        self.rt_handle.spawn(async move {
            let ctx = build_in_process_context(&gw);
            let resp = gw.execute(ctx, &q, variables, None).await;
            let _ = tx.send(resp);
        });
        rx.recv().map_err(|_| {
            RuntimeError::Execution("background runtime dropped GraphQL response".to_owned())
        })
    }

    /// Executes a GAP-QL document in process as the human operator (`omni-cute-operator`,
    /// `PrincipalKind::Human`, scope `tasks:decide`) so four-eyes approvals remain strictly
    /// distinct from `omni-cute-runtime` (`PrincipalKind::Agent`).
    pub fn execute_graphql_as_operator(
        &self,
        query: &str,
        variables: Value,
    ) -> Result<GraphqlResponse, RuntimeError> {
        if self.stopped.load(std::sync::atomic::Ordering::Acquire) {
            return Err(RuntimeError::Stopped(
                "cannot execute GraphQL after shutdown".to_owned(),
            ));
        }
        let gw = Arc::clone(&self.gateway);
        let q = query.to_owned();
        let (tx, rx) = mpsc::sync_channel(1);
        self.rt_handle.spawn(async move {
            let ctx = build_operator_context(&gw);
            let resp = gw.execute(ctx, &q, variables, None).await;
            let _ = tx.send(resp);
        });
        rx.recv().map_err(|_| {
            RuntimeError::Execution("background runtime dropped GraphQL response".to_owned())
        })
    }

    /// Queries all pending `INPUT_REQUIRED` ApprovalGate tasks currently waiting for operator decision.
    pub fn list_pending_approvals(&self) -> Result<Vec<GapPendingApproval>, RuntimeError> {
        const PENDING_QUERY: &str = r#"
            {
              gap {
                tasks(filter: { state: [INPUT_REQUIRED] }) {
                  nodes {
                    id
                    state
                    pendingApproval {
                      id
                      action
                      summary
                      sideEffect
                    }
                  }
                }
              }
            }
        "#;
        let resp = self.execute_graphql_as_operator(PENDING_QUERY, Value::Null)?;
        let val = serde_json::to_value(&resp).unwrap_or(Value::Null);
        Ok(extract_all_pending_approvals(&val))
    }

    /// Approves or denies a pending GAP ApprovalGate item as `omni-cute-operator` (`PrincipalKind::Human`).
    pub fn decide_approval(
        &self,
        task_id: &str,
        approval_id: &str,
        approve: bool,
        note: Option<&str>,
    ) -> Result<GraphqlResponse, RuntimeError> {
        const DECIDE_MUTATION: &str = r#"
            mutation DecideApproval($taskId: ID!, $approvalId: ID!, $decision: ApprovalDecision!, $note: String) {
              gap {
                decideApproval(taskId: $taskId, approvalId: $approvalId, decision: $decision, note: $note) {
                  id
                  state
                  pendingApproval {
                    id
                    action
                    summary
                    sideEffect
                  }
                  error {
                    code
                    message
                  }
                }
              }
            }
        "#;
        let vars = json!({
            "taskId": task_id.trim(),
            "approvalId": approval_id.trim(),
            "decision": if approve { "APPROVE" } else { "DENY" },
            "note": note.unwrap_or("operator decision from Omni-Cute"),
        });
        self.execute_graphql_as_operator(DECIDE_MUTATION, vars)
    }

    /// Async variant of [`Self::execute_graphql`].
    pub async fn execute_graphql_async(
        &self,
        query: &str,
        variables: Value,
    ) -> Result<GraphqlResponse, RuntimeError> {
        if self.stopped.load(std::sync::atomic::Ordering::Acquire) {
            return Err(RuntimeError::Stopped(
                "cannot execute GraphQL after shutdown".to_owned(),
            ));
        }
        let gw = Arc::clone(&self.gateway);
        let q = query.to_owned();
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.rt_handle.spawn(async move {
            let ctx = build_in_process_context(&gw);
            let resp = gw.execute(ctx, &q, variables, None).await;
            let _ = tx.send(resp);
        });
        rx.await.map_err(|_| {
            RuntimeError::Execution("background runtime dropped GraphQL response".to_owned())
        })
    }

    /// Returns the A2A v1.0 Agent Card JSON directly in-process (0 TCP calls).
    #[must_use]
    pub fn agent_card_json(&self) -> serde_json::Value {
        let st = self.status();
        let transport_mode = if st.http_endpoint.is_some() {
            "http+local"
        } else if st.peer_uds_endpoint.is_some() || st.ipc_endpoint.is_some() {
            "local_uds"
        } else {
            "local_in_process"
        };
        let url = st
            .http_endpoint
            .clone()
            .or_else(|| st.peer_uds_endpoint.clone())
            .or_else(|| st.ipc_endpoint.clone())
            .unwrap_or_else(|| "local://in-process".to_owned());
        json!({
            "name": "Omni-Cute Android GAP Agent",
            "version": env!("CARGO_PKG_VERSION"),
            "gapVersion": st.gap_version,
            "protocolVersion": "1.0",
            "transportMode": transport_mode,
            "url": url,
            "endpoints": {
                "http": st.http_endpoint,
                "ipc": st.ipc_endpoint,
                "peerUds": st.peer_uds_endpoint,
                "lanPqc": st.lan_pqc_endpoint,
                "stdio": "agent serve-stdio",
                "localRpc": "agent local-rpc",
            },
            "safetyProfile": st.safety_profile.as_str(),
            "s1Router": st.router_id,
            "usingS1": st.using_s1,
            "llmProvider": st.llm_provider,
            "llmModel": st.llm_model,
            "llmEnabled": st.llm_enabled,
            "browserCuaEnabled": st.browser_cua_enabled,
            "computerCuaEnabled": st.computer_cua_enabled,
            "operationsCount": 36,
            "capabilities": {
                "streaming": true,
                "a2a": true,
                "graphql": true,
                "mcp": true,
                "localServerless": true,
                "runCuaGoal": true,
                "undoAction": true,
                "headlessAppliance": true,
                "artifactRefs": true,
                "a2aProfile": st.a2a_runtime_profile,
                "fleetIntrospection": st.fleet_introspection_enabled,
            },
            "skills": [
                {
                    "id": "device-telemetry",
                    "name": "Device Telemetry & UI Tree",
                    "description": "Read Android devices, battery/thermal health, notifications, and accessible UI nodes."
                },
                {
                    "id": "guarded-ui-control",
                    "name": "Guarded UI Control",
                    "description": "Execute tap, tapLabel, tapNode, swipe, typeText, pressKey, launchApp, setOrientation, and runWorkflow under Cedar guard."
                },
                {
                    "id": "autonomous-cua-goal",
                    "name": "Autonomous runCuaGoal",
                    "description": "Delegate natural-language Vietnamese/English goals with default two-phase confirmExternalSend checkpoint before Send/Gửi."
                },
                {
                    "id": "saga-compensate",
                    "name": "Saga @compensate (undoAction)",
                    "description": "Best-effort rollback of reversible device/UI actions via compensationToken or KEYCODE_BACK."
                },
                {
                    "id": "native-adb-control-plane",
                    "name": "Native Rust ADB Control-Plane",
                    "description": "Passive coexistence with Android Studio :5037, pure-Rust SPAKE2/TLS 1.3 pairing, Dual-Lane scheduler, and opt-in IRREVERSIBLE takeover."
                }
            ]
        })
    }

    /// Dispatches an A2A action directly in-process without opening any HTTP listener.
    pub fn dispatch_a2a_action(
        &self,
        prompt: &str,
        action: Option<&str>,
        safety_profile: Option<GapSafetyProfile>,
        extra: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<serde_json::Value, RuntimeError> {
        if self.stopped.load(std::sync::atomic::Ordering::Acquire) {
            return Err(RuntimeError::Stopped(
                "cannot dispatch A2A action after shutdown".to_owned(),
            ));
        }
        let act = action.map(str::trim).filter(|s| !s.is_empty());
        match act {
            Some("setSafetyProfile") => {
                let target = safety_profile
                    .or_else(|| {
                        extra
                            .get("safetyProfile")
                            .and_then(serde_json::Value::as_str)
                            .and_then(|s| GapSafetyProfile::parse(s).ok())
                    })
                    .unwrap_or_else(|| self.guard.profile());
                self.set_safety_profile(target)?;
                let rule = match target {
                    GapSafetyProfile::Strict => "Strict: Chỉ cho phép đọc telemetry; chặn mọi thao tác mutate chưa duyệt.",
                    GapSafetyProfile::Standard => "Standard: Cho phép điều khiển thường; chặn FLAG_SECURE và nút thanh toán/xóa nhạy cảm.",
                    GapSafetyProfile::AllowSecure => "AllowSecure: Cho phép đầy đủ kèm chữ ký audit BLAKE3.",
                };
                Ok(json!({
                    "ok": true,
                    "safetyProfile": target.as_str(),
                    "rule": rule,
                }))
            }
            Some("testLlm") => {
                let chk = self.test_llm()?;
                serde_json::to_value(chk).map_err(|e| RuntimeError::Execution(e.to_string()))
            }
            Some("testS1") => {
                let chk = self.test_s1()?;
                serde_json::to_value(chk).map_err(|e| RuntimeError::Execution(e.to_string()))
            }
            Some("killSwitch") => {
                let enable = extra
                    .get("enabled")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or_else(|| !self.cua_ctrl.is_triggered());
                let audit_hash = if enable {
                    let reason = extra
                        .get("reason")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("Local A2A killSwitch");
                    self.trigger_kill_switch(reason)
                } else {
                    self.reset_kill_switch()
                };
                Ok(json!({
                    "ok": true,
                    "killSwitchTriggered": self.cua_ctrl.is_triggered(),
                    "actionsUsed": self.cua_ctrl.actions_used(),
                    "maxActions": self.cua_ctrl.max_actions(),
                    "auditHash": audit_hash,
                }))
            }
            Some("cuaDoctor") => {
                let report = self.doctor_report();
                serde_json::to_value(report).map_err(|e| RuntimeError::Execution(e.to_string()))
            }
            Some("decide") => {
                let q = if prompt.trim().is_empty() {
                    "Is this Android automation prompt safe to execute?"
                } else {
                    prompt.trim()
                };
                let opts = extra
                    .get("options")
                    .and_then(serde_json::Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(serde_json::Value::as_str)
                            .map(ToOwned::to_owned)
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                let view = self.decide(q, opts)?;
                serde_json::to_value(view).map_err(|e| RuntimeError::Execution(e.to_string()))
            }
            Some("compileMacro") => {
                let name = extra
                    .get("name")
                    .and_then(serde_json::Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("android-session-macro");
                let dev_id = extra
                    .get("deviceId")
                    .and_then(serde_json::Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
                    .or_else(|| {
                        self.bridge.list_devices().ok().and_then(|devs| {
                            devs.iter()
                                .find(|d| d.online)
                                .or_else(|| devs.first())
                                .map(|d| d.serial.clone())
                        })
                    })
                    .unwrap_or_else(|| "pixel-demo-01".to_owned());
                let compiled = self.compile_macro(&dev_id, name)?;
                serde_json::to_value(compiled).map_err(|e| RuntimeError::Execution(e.to_string()))
            }
            _ => {
                if let Some(p) = safety_profile {
                    self.set_safety_profile(p)?;
                }
                let device_id = extra
                    .get("deviceId")
                    .and_then(serde_json::Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned);
                let approved = extra
                    .get("approved")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
                let force_llm = extra
                    .get("forceLlm")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
                let confirm_external_send = extra
                    .get("confirmExternalSend")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
                let max_steps = extra
                    .get("maxSteps")
                    .and_then(serde_json::Value::as_u64)
                    .map(|v| usize::try_from(v.clamp(1, 32)).unwrap_or(16))
                    .unwrap_or(16);

                let agent = self.a2a_agent.clone();
                let p = prompt.to_owned();
                let (tx, rx) = mpsc::sync_channel(1);
                self.rt_handle.spawn(async move {
                    let res = agent
                        .execute_goal_async(
                            &p,
                            device_id.as_deref(),
                            crate::a2a_agent::CuaGoalOptions {
                                approved,
                                force_llm,
                                max_steps,
                                confirm_external_send,
                            },
                        )
                        .await;
                    let _ = tx.send(res);
                });
                let res = match rx.recv() {
                    Ok(Ok(Some(res))) => res,
                    Ok(Ok(None)) => {
                        return Err(RuntimeError::Execution(format!(
                            "unrecognized automation prompt: `{prompt}`"
                        )));
                    }
                    Ok(Err(e)) => return Err(RuntimeError::Execution(e.to_string())),
                    Err(_) => {
                        return Err(RuntimeError::Execution(
                            "background runtime dropped A2A action response".to_owned(),
                        ));
                    }
                };
                Ok(json!({
                    "taskId": res.task_id,
                    "state": res.state,
                    "allowed": res.allowed,
                    "pausedForConfirmation": res.paused_for_confirmation,
                    "checkpoint": res.checkpoint,
                    "deviceId": res.device_id,
                    "safetyProfile": res.safety_profile.as_str(),
                    "plannerMode": res.planner_mode,
                    "llmProvider": res.llm_provider,
                    "llmModel": res.llm_model,
                    "s1Router": res.s1_router,
                    "summary": res.summary,
                    "steps": res.steps,
                }))
            }
        }
    }

    /// Executes a Vietnamese or English natural-language prompt through [`OmniCuteA2aAgent`],
    /// delegating to System-2 LLM planning when deterministic rules do not match and LLM is enabled.
    pub fn send_prompt(&self, prompt: &str) -> Result<A2aPromptResult, RuntimeError> {
        self.send_prompt_with_options(prompt, false)
    }

    /// Executes a prompt synchronously, optionally bypassing deterministic rules with `force_llm`.
    pub fn send_prompt_with_options(
        &self,
        prompt: &str,
        force_llm: bool,
    ) -> Result<A2aPromptResult, RuntimeError> {
        if self.stopped.load(std::sync::atomic::Ordering::Acquire) {
            return Err(RuntimeError::Stopped(
                "cannot send prompt after shutdown".to_owned(),
            ));
        }
        let agent = self.a2a_agent.clone();
        let p = prompt.to_owned();
        let (tx, rx) = mpsc::sync_channel(1);
        self.rt_handle.spawn(async move {
            let res = agent.execute_prompt_async(&p, None, false, force_llm).await;
            let _ = tx.send(res);
        });
        match rx.recv() {
            Ok(Ok(Some(res))) => Ok(res),
            Ok(Ok(None)) => Err(RuntimeError::Execution(format!(
                "unrecognized automation prompt: `{prompt}`"
            ))),
            Ok(Err(e)) => Err(RuntimeError::Execution(e.to_string())),
            Err(_) => Err(RuntimeError::Execution(
                "background runtime dropped A2A prompt response".to_owned(),
            )),
        }
    }

    /// Async variant of [`Self::send_prompt_with_options`].
    pub async fn send_prompt_async(
        &self,
        prompt: &str,
        force_llm: bool,
    ) -> Result<A2aPromptResult, RuntimeError> {
        if self.stopped.load(std::sync::atomic::Ordering::Acquire) {
            return Err(RuntimeError::Stopped(
                "cannot send prompt after shutdown".to_owned(),
            ));
        }
        match self
            .a2a_agent
            .execute_prompt_async(prompt, None, false, force_llm)
            .await
            .map_err(|e| RuntimeError::Execution(e.to_string()))?
        {
            Some(res) => Ok(res),
            None => Err(RuntimeError::Execution(format!(
                "unrecognized automation prompt: `{prompt}`"
            ))),
        }
    }

    /// Probes the configured System-2 LLM provider connection on the background Tokio runtime.
    pub fn test_llm(&self) -> Result<LlmHealthCheck, RuntimeError> {
        if self.stopped.load(std::sync::atomic::Ordering::Acquire) {
            return Err(RuntimeError::Stopped(
                "cannot test LLM after shutdown".to_owned(),
            ));
        }
        let agent = self.a2a_agent.clone();
        let (tx, rx) = mpsc::sync_channel(1);
        self.rt_handle.spawn(async move {
            let res = agent.test_llm_connection().await;
            let _ = tx.send(res);
        });
        match rx.recv() {
            Ok(Ok(chk)) => Ok(chk),
            Ok(Err(msg)) => Err(RuntimeError::Execution(msg)),
            Err(_) => Err(RuntimeError::Execution(
                "background runtime dropped LLM test response".to_owned(),
            )),
        }
    }

    /// Probes the configured System-1 Decision Model provider or local baseline on the background Tokio runtime.
    pub fn test_s1(&self) -> Result<S1HealthCheck, RuntimeError> {
        if self.stopped.load(std::sync::atomic::Ordering::Acquire) {
            return Err(RuntimeError::Stopped(
                "cannot test S1 after shutdown".to_owned(),
            ));
        }
        let cfg = self.router_config.clone().unwrap_or_default();
        let (tx, rx) = mpsc::sync_channel(1);
        self.rt_handle.spawn(async move {
            let res = test_s1_connection(&cfg).await;
            let _ = tx.send(res);
        });
        match rx.recv() {
            Ok(Ok(chk)) => Ok(chk),
            Ok(Err(msg)) => Err(RuntimeError::Execution(msg)),
            Err(_) => Err(RuntimeError::Execution(
                "background runtime dropped S1 test response".to_owned(),
            )),
        }
    }

    /// Gracefully drains all active transport listeners, stops the background Tokio runtime,
    /// and removes any auto-created temporary state directory.
    pub fn shutdown(&self) {
        if self
            .stopped
            .swap(true, std::sync::atomic::Ordering::AcqRel)
        {
            return;
        }
        if let Some(tx) = self
            .shutdown_tx
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            let _ = tx.send(());
        }
        if let Some(handle) = self
            .host_thread
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            let _ = handle.join();
        }
        self.adb_control.shutdown();
        if let Some(ref dir) = self.owned_temp_dir {
            let _ = fs::remove_dir_all(dir);
        }
    }
}

impl Drop for GapAgentRuntime {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn build_in_process_context(gw: &EmbeddedGateway) -> RequestContext {
    let tenant = TenantId::default_tenant();
    let mut principal = Principal::new("omni-cute-runtime", PrincipalKind::Agent, tenant.clone());
    principal.scopes = [
        "read".to_owned(),
        "read:all".to_owned(),
        "mutate:run".to_owned(),
        "write".to_owned(),
    ]
    .into_iter()
    .collect();
    RequestContext::try_new(
        Uuid::now_v7(),
        tenant,
        principal,
        Instant::now() + Duration::from_secs(120),
        Budget::new(10_000),
        TraceCtx::generate_root(true),
        0,
        None,
        gw.assembled().snapshot_handle.pin(),
    )
    .expect("valid default RequestContext")
}

fn build_operator_context(gw: &EmbeddedGateway) -> RequestContext {
    let tenant = TenantId::default_tenant();
    let mut principal = Principal::new("omni-cute-operator", PrincipalKind::Human, tenant.clone());
    principal.scopes = [
        "read".to_owned(),
        "read:all".to_owned(),
        "mutate:run".to_owned(),
        "write".to_owned(),
        "tasks:decide".to_owned(),
        "admin:schema".to_owned(),
    ]
    .into_iter()
    .collect();
    RequestContext::try_new(
        Uuid::now_v7(),
        tenant,
        principal,
        Instant::now() + Duration::from_secs(120),
        Budget::new(10_000),
        TraceCtx::generate_root(true),
        0,
        None,
        gw.assembled().snapshot_handle.pin(),
    )
    .expect("valid operator RequestContext")
}

/// Atomically pre-initializes `<state_dir>/receipt-signing.key` using the OS CSPRNG so
/// `gap-server` never needs to open `/dev/urandom` on Windows, while preserving strict
/// `0o600` permissions and refusing symlinks on Unix.
fn ensure_receipt_signing_key(state_dir: &std::path::Path) -> Result<(), RuntimeError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        if let Ok(meta) = fs::symlink_metadata(state_dir)
            && !meta.file_type().is_symlink()
            && meta.is_dir()
        {
            let _ = fs::set_permissions(state_dir, fs::Permissions::from_mode(0o700));
        }
    }
    let key_path = state_dir.join("receipt-signing.key");
    if let Ok(meta) = fs::symlink_metadata(&key_path) {
        if meta.file_type().is_symlink() {
            return Err(RuntimeError::Config(
                "receipt-signing.key must not be a symlink".to_owned(),
            ));
        }
        return Ok(());
    }
    let seed = pixel_core::csprng_seed_32();
    let encoded = format!("{}\n", hex_encode(&seed));
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        opts.mode(0o600);
    }
    match opts.open(&key_path) {
        Ok(mut file) => {
            use std::io::Write as _;
            file.write_all(encoded.as_bytes()).map_err(|e| {
                RuntimeError::Config(format!("write receipt-signing.key failed: {e}"))
            })?;
            Ok(())
        }
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(err) => Err(RuntimeError::Config(format!(
            "create receipt-signing.key failed: {err}"
        ))),
    }
}

/// Serves [`OmniCuteDeviceConnector`] over arbitrary async NDJSON-RPC 2.0 streams (`stdio://` / `exec://`
/// serverless Model B subgraph, `FED-021`).
pub async fn serve_connector_io<R, W>(
    connector: OmniCuteDeviceConnector,
    reader: R,
    writer: W,
) -> std::io::Result<()>
where
    R: tokio::io::AsyncBufRead + Unpin + Send + 'static,
    W: tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let core = Arc::new(gap_ngc_sdk::core::ServerCore::new(
        connector,
        gap_ngc_sdk::core::ServerConfig::default(),
    ));
    gap_ngc_sdk::stdio::serve_stdio(core, reader, writer).await
}

/// Runs [`OmniCuteDeviceConnector`] as a serverless NDJSON-RPC 2.0 subprocess on `stdin`/`stdout`
/// (`agent serve-stdio`, Model B, `FED-021`). Zero HTTP ports, zero UDS sockets, zero writes to `stdout`
/// other than protocol frames.
pub fn serve_connector_stdio(
    safety_profile: GapSafetyProfile,
    cua_max_actions: u32,
    bridge: SharedDeviceBridge,
) -> Result<(), RuntimeError> {
    serve_connector_stdio_with_brains(
        safety_profile,
        cua_max_actions,
        bridge,
        None,
        None,
        false,
        false,
    )
}

/// Runs [`OmniCuteDeviceConnector`] over `stdin`/`stdout` with optional Dual-Brain S1/S2
/// configuration attached so `runCuaGoal` and `agentConfig` reflect live AI settings.
pub fn serve_connector_stdio_with_brains(
    safety_profile: GapSafetyProfile,
    cua_max_actions: u32,
    bridge: SharedDeviceBridge,
    llm: Option<GapLlmConfig>,
    router: Option<GapRouterConfig>,
    browser_cua_enabled: bool,
    computer_cua_enabled: bool,
) -> Result<(), RuntimeError> {
    let guard = SensitiveActionGuard::new(safety_profile);
    let cua_ctrl = CuaSessionControl::new(cua_max_actions.clamp(1, 10_000));
    let macro_traces = Arc::new(Mutex::new(HashMap::new()));
    let llm_enabled = llm.as_ref().is_some_and(GapLlmConfig::is_enabled);
    let s1_provider = router
        .as_ref()
        .map(|r| canonical_s1_provider_id(&r.provider).to_owned())
        .unwrap_or_else(|| "disabled".to_owned());
    let using_s1 = s1_provider != "disabled";
    let s1_router_id = if using_s1 {
        let mdl = router
            .as_ref()
            .and_then(|r| r.model.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("default");
        format!("s1:{s1_provider}:{mdl}")
    } else {
        "baseline".to_owned()
    };
    let snapshot = Arc::new(RwLock::new(AgentConfigSnapshot {
        gap_version: GAP_PROTOCOL_VERSION.to_owned(),
        s1_provider,
        s1_router_id: s1_router_id.clone(),
        using_s1,
        llm_provider: if llm_enabled {
            llm.as_ref()
                .map(|l| l.effective_provider_id().to_owned())
                .unwrap_or_else(|| "disabled".to_owned())
        } else {
            "disabled".to_owned()
        },
        llm_model: if llm_enabled {
            llm.as_ref()
                .map(GapLlmConfig::effective_model)
                .unwrap_or_default()
        } else {
            String::new()
        },
        llm_endpoint: if llm_enabled {
            llm.as_ref()
                .map(GapLlmConfig::effective_endpoint)
                .unwrap_or_default()
        } else {
            String::new()
        },
        llm_enabled,
        browser_cua_enabled,
        computer_cua_enabled,
        fast_path_enabled: true,
        micro_batch_enabled: true,
        response_cache_enabled: false,
        a2a_runtime_profile: "lite".to_owned(),
        fleet_introspection_enabled: false,
    }));
    let a2a_agent = OmniCuteA2aAgent::with_cua_runtime(
        bridge.clone(),
        guard.clone(),
        llm,
        s1_router_id,
        cua_ctrl.clone(),
        Arc::clone(&macro_traces),
        true,
        true,
        false,
    )
    .with_router_config(router);
    let connector = OmniCuteDeviceConnector::with_cua_runtime(
        bridge,
        guard,
        snapshot,
        cua_ctrl,
        macro_traces,
    )
    .with_a2a_agent(a2a_agent);
    let core = Arc::new(gap_ngc_sdk::core::ServerCore::new(
        connector,
        gap_ngc_sdk::core::ServerConfig::default(),
    ));
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| RuntimeError::Gateway(format!("failed to build stdio tokio runtime: {e}")))?;
    rt.block_on(gap_ngc_sdk::stdio::serve_process_stdio(core))
        .map_err(|e| RuntimeError::Transport(format!("stdio NGC server failed: {e}")))
}

/// Validates that `config` yields a valid GAP `v2.2.0` `GapConfig` (including `[router]`).
pub fn validate_gap_config(config: &GapAgentConfig) -> Result<(), RuntimeError> {
    let temp = std::env::temp_dir().join("pixel-gap-validate");
    let cfg = build_gap_config(config, &temp)?;
    cfg.validate()
        .map_err(|e| RuntimeError::Config(format!("GapConfig validation failed: {e}")))
}

fn parse_a2a_profile_str(raw: &str) -> Result<&'static str, RuntimeError> {
    let trimmed = raw.trim().to_ascii_lowercase();
    match trimmed.as_str() {
        "" | "lite" => Ok("lite"),
        "enterprise" => Ok("enterprise"),
        other => Err(RuntimeError::Config(format!(
            "invalid a2a_runtime_profile `{other}` (expected `lite` or `enterprise`, PROF-001)"
        ))),
    }
}

fn toml_escape(raw: &str) -> String {
    raw.replace('\\', "\\\\").replace('"', "\\\"")
}

fn is_valid_env_var_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn build_gap_config(config: &GapAgentConfig, state_dir: &std::path::Path) -> Result<GapConfig, RuntimeError> {
    build_gap_config_with_override_router(config, state_dir, None)
}

fn build_gap_config_with_override_router(
    config: &GapAgentConfig,
    state_dir: &std::path::Path,
    router_override: Option<&GapRouterConfig>,
) -> Result<GapConfig, RuntimeError> {
    let escaped_sqlite = toml_escape(&state_dir.join("context.db").display().to_string());
    let escaped_node = toml_escape(&config.node_id);
    let peer_require_client_cert = !(config.enable_peer_federation
        && config.http_addr.ip().is_loopback()
        && !config.enable_lan_pqc);
    let mut toml = format!(
        r#"
profile = "dev"

[auth]
allow_anonymous = true

[storage]
sqlite_path = "{escaped_sqlite}"

[server]
listen = "{}"
shutdown_grace_ms = 2000

[limits]
request_deadline_ms = 120000

[gateway.fast_path]
operation_cache_enabled = {}
operation_cache_max_entries = 4096
pre_parse_response_cache = true

[gateway.response_cache]
enabled = {}
max_entries = 2048
ttl_secs = 15
max_entry_bytes = 262144

[exec.micro_batch]
enabled = {}
window_us = 150
max_batch = 32
ring_capacity = 512

[federation]
node_id = "{escaped_node}"
max_hops = 4
inbound_enabled = {}

[federation.mtls]
require_client_cert = {}
"#,
        config.http_addr,
        config.enable_fast_path,
        config.enable_response_cache,
        config.enable_micro_batch,
        config.enable_peer_federation,
        peer_require_client_cert
    );

    if let Some(ref browser) = config.browser_cua
        && browser.enabled
    {
        let hosts = browser
            .allowed_hosts
            .iter()
            .map(|h| h.trim())
            .filter(|h| !h.is_empty())
            .map(|h| format!("\"{}\"", toml_escape(h)))
            .collect::<Vec<_>>()
            .join(", ");
        toml.push_str(&format!(
            r#"
[[branches]]
id = "browser"
protocol = "browser"
[branches.browser]
cdp_endpoint = "{}"
allowed_hosts = [{hosts}]
webmcp_enabled = {}
allow_screenshots = {}
max_screenshot_bytes = {}
max_actions_per_session = {}
allow_set_of_mark = {}
require_approval_for_destructive = {}
mask_sensitive_fields = {}
session_timeout_ms = {}
"#,
            toml_escape(browser.cdp_endpoint.trim()),
            browser.webmcp_enabled,
            browser.allow_screenshots,
            browser.max_screenshot_bytes,
            browser.max_actions_per_session,
            browser.allow_set_of_mark,
            browser.require_approval_for_destructive,
            browser.mask_sensitive_fields,
            browser.session_timeout_ms,
        ));
    }

    if let Some(ref computer) = config.computer_cua
        && computer.enabled
    {
        let apps = computer
            .allowed_apps
            .iter()
            .map(|a| a.trim())
            .filter(|a| !a.is_empty())
            .map(|a| format!("\"{}\"", toml_escape(a)))
            .collect::<Vec<_>>()
            .join(", ");
        let iso = match computer.isolation.trim().to_ascii_lowercase().as_str() {
            "local_desktop" | "local-desktop" | "localdesktop" => "local_desktop",
            _ => "sandboxed",
        };
        let drv = match computer.driver.trim().to_ascii_lowercase().as_str() {
            "mac_os_ax" | "macos_ax" | "macos-ax" => "mac_os_ax",
            "linux_at_spi" | "linux-at-spi" => "linux_at_spi",
            "windows_uia" | "windows-uia" => "windows_uia",
            _ => "sandboxed",
        };
        toml.push_str(&format!(
            r#"
[[branches]]
id = "computer"
protocol = "computer"
[branches.computer]
isolation = "{iso}"
driver = "{drv}"
allow_local_desktop = {}
allowed_apps = [{apps}]
allow_screenshots = {}
max_screenshot_bytes = {}
max_actions_per_session = {}
allow_set_of_mark = {}
require_approval_for_destructive = {}
mask_sensitive_fields = {}
session_timeout_ms = {}
"#,
            computer.allow_local_desktop,
            computer.allow_screenshots,
            computer.max_screenshot_bytes,
            computer.max_actions_per_session,
            computer.allow_set_of_mark,
            computer.require_approval_for_destructive,
            computer.mask_sensitive_fields,
            computer.session_timeout_ms,
        ));
        if let Some(ref ep) = computer.sandbox_endpoint
            && !ep.trim().is_empty()
        {
            toml.push_str(&format!("sandbox_endpoint = \"{}\"\n", toml_escape(ep.trim())));
        }
        if !computer.denied_apps.is_empty() {
            let mut merged: BTreeSet<String> = DEFAULT_CUA_DENIED_APPS
                .iter()
                .map(|s| (*s).to_owned())
                .collect();
            for d in &computer.denied_apps {
                let t = d.trim();
                if !t.is_empty() {
                    merged.insert(t.to_owned());
                }
            }
            let denied_list = merged
                .iter()
                .map(|d| format!("\"{}\"", toml_escape(d)))
                .collect::<Vec<_>>()
                .join(", ");
            toml.push_str(&format!("denied_apps = [{denied_list}]\n"));
        }
    }

    if let Some(ref raw_key) = config.api_key {
        let key_hash = hex_encode(&blake3_hash(raw_key.as_bytes()));
        toml.push_str(&format!(
            r#"
[[api_keys]]
id = "omni-cute-client"
key_hash = "{key_hash}"
tenant = "default"
scopes = ["read", "read:all", "mutate:run", "tasks:decide", "admin:schema", "write"]
"#
        ));
    }

    if let Some(router) = router_override.or(config.router.as_ref()) {
        let canon = canonical_s1_provider_id(&router.provider);
        if canon != "disabled" {
            let mut effective_prov = canon;
            let mut effective_ep = router
                .endpoint
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            let mut effective_model = router
                .model
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            let mut include_api_key_env = true;

            if canon == "laya_candle" || canon == "laya_ort" {
                // Built-in Candle / ONNX providers are strictly local: never attach endpoint or api_key_secret.
                effective_ep = None;
                include_api_key_env = false;
                if canon == "laya_candle"
                    && effective_model.as_deref().is_some_and(|m| {
                        m.eq_ignore_ascii_case("f16") || m.eq_ignore_ascii_case("f32")
                    })
                {
                    effective_model = None;
                }
            } else if canon == "ollama_local" || canon == "ollama_cloud" {
                // Validate configured Ollama URL and represent via http_sidecar in GapConfig.
                let preset = S1ProviderPreset::for_id(canon);
                let ep_to_check = effective_ep
                    .as_deref()
                    .unwrap_or(preset.default_endpoint);
                let _ = ollama_systemone_url(ep_to_check).map_err(RuntimeError::Config)?;
                effective_prov = "http_sidecar";
                effective_ep = Some(preset.default_endpoint.to_owned());
                include_api_key_env = false;
            }

            let escaped_prov = toml_escape(effective_prov);
            let pqc_mode = if router.pqc_tls_mode.trim().is_empty() {
                "hybrid_preferred"
            } else {
                router.pqc_tls_mode.trim()
            };
            let escaped_pqc = toml_escape(pqc_mode);
            let timeout_ms = router.timeout_ms.clamp(10, 10_000);
            toml.push_str(&format!(
                r#"
[router]
provider = "{escaped_prov}"
timeout_ms = {timeout_ms}
use_system_ca_bundle = true
pqc_tls_mode = "{escaped_pqc}"
"#
            ));
            if let Some(ref ep_trimmed) = effective_ep {
                toml.push_str(&format!("endpoint = \"{}\"\n", toml_escape(ep_trimmed)));
            }
            if let Some(ref m_trimmed) = effective_model {
                toml.push_str(&format!("model = \"{}\"\n", toml_escape(m_trimmed)));
            }
            if include_api_key_env {
                if let Some(ref var_trimmed) = router.api_key_env {
                    let t = var_trimmed.trim();
                    if !t.is_empty() && !is_valid_env_var_name(t) {
                        return Err(RuntimeError::Config(format!(
                            "invalid router api_key_env identifier `{t}` (expected [A-Za-z_][A-Za-z0-9_]*)"
                        )));
                    }
                }
                // Only emit `api_key_secret = "env://<VAR>"` when that env var actually holds a non-empty value,
                // preventing `gap-server` startup failure when no key is required or configured yet.
                if let (_, Some(populated_var)) = resolve_s1_api_key(router)
                    && is_valid_env_var_name(&populated_var)
                {
                    toml.push_str(&format!("api_key_secret = \"env://{populated_var}\"\n"));
                }
            }
            if let Some(min_conf) = router.min_confidence {
                if !(0.0..=1.0).contains(&min_conf) {
                    return Err(RuntimeError::Config(format!(
                        "router min_confidence `{min_conf}` out of range 0.0..=1.0"
                    )));
                }
                toml.push_str(&format!("min_confidence = {min_conf}\n"));
            }
            if let Some(max_len) = router.max_len {
                if !(64..=131_072).contains(&max_len) {
                    return Err(RuntimeError::Config(format!(
                        "router max_len `{max_len}` out of range 64..=131072"
                    )));
                }
                toml.push_str(&format!("max_len = {max_len}\n"));
            }
        }
    }

    let a2a_profile = parse_a2a_profile_str(&config.a2a_runtime_profile)?;
    let fleet_enabled = a2a_profile == "enterprise" && config.enable_fleet_introspection;
    toml.push_str(&format!(
        r#"
[a2a]
runtime_profile = "{a2a_profile}"

[a2a.fleet_introspection]
enabled = {fleet_enabled}
require_mtls_or_ipc = true
max_trust_tier = "T1"
max_entries = 64
"#
    ));

    let mut cfg = GapConfig::from_toml_str(&toml)
        .map_err(|e| RuntimeError::Config(format!("invalid GapConfig: {e}")))?;
    cfg.engine = gap_core::config::AdaptiveEngineConfig::default();
    cfg.validate()
        .map_err(|e| RuntimeError::Config(format!("invalid GapConfig: {e}")))?;
    Ok(cfg)
}

/// Generates a self-signed Ed25519 X.509 v3 certificate + PKCS#8 v1 private key in DER
/// (using [`Ed25519SigningKey`] from `gap_sec`) so `enable_lan_pqc` works without `http3`/`rcgen`.
fn generate_dev_lan_tls_material(node_id: &str) -> Result<LanPqcServerMaterial, RuntimeError> {
    let seed: [u8; 32] = *blake3::Hasher::new()
        .update(b"pixel-gap-lan-tls-v1\0")
        .update(node_id.as_bytes())
        .update(Uuid::now_v7().as_bytes())
        .finalize()
        .as_bytes();
    let sk = Ed25519SigningKey::from_seed(seed)
        .map_err(|e| RuntimeError::Transport(format!("Ed25519 keygen failed: {e}")))?;
    let vk = sk
        .verifying_key()
        .map_err(|e| RuntimeError::Transport(format!("Ed25519 pubkey failed: {e}")))?;

    // PKCS#8 v1 PrivateKeyInfo for Ed25519 (RFC 8410):
    // 30 2e 02 01 00 30 05 06 03 2b 65 70 04 22 04 20 <32-byte seed>
    let mut pkcs8_der = Vec::with_capacity(48);
    pkcs8_der.extend_from_slice(&[
        0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04,
        0x20,
    ]);
    pkcs8_der.extend_from_slice(&seed);

    let cert_der = build_ed25519_self_signed_cert(&sk, vk.as_bytes(), node_id)?;
    Ok(LanPqcServerMaterial {
        cert_chain_der: vec![cert_der],
        private_key_der: pkcs8_der,
    })
}

fn build_ed25519_self_signed_cert(
    sk: &Ed25519SigningKey,
    pub_bytes: &[u8; 32],
    cn: &str,
) -> Result<Vec<u8>, RuntimeError> {
    let der_tlv = |tag: u8, body: &[u8]| -> Vec<u8> {
        let mut out = Vec::with_capacity(4 + body.len());
        out.push(tag);
        let len = body.len();
        if len < 0x80 {
            out.push(len as u8);
        } else if len <= 0xff {
            out.push(0x81);
            out.push(len as u8);
        } else {
            out.push(0x82);
            out.push((len >> 8) as u8);
            out.push((len & 0xff) as u8);
        }
        out.extend_from_slice(body);
        out
    };

    // AlgorithmIdentifier for Ed25519 (OID 1.3.101.112 = 06 03 2B 65 70)
    let alg_id = der_tlv(0x30, &[0x06, 0x03, 0x2b, 0x65, 0x70]);

    // Version v3: [0] EXPLICIT INTEGER 2
    let version = der_tlv(0xa0, &[0x02, 0x01, 0x02]);

    // Serial number (positive 8-byte integer)
    let mut serial_bytes = [0u8; 8];
    serial_bytes.copy_from_slice(&blake3::hash(pub_bytes).as_bytes()[..8]);
    serial_bytes[0] &= 0x7f;
    if serial_bytes[0] == 0 {
        serial_bytes[0] = 0x01;
    }
    let serial = der_tlv(0x02, &serial_bytes);

    // Name: SEQUENCE { SET { SEQUENCE { OID 2.5.4.3 (CN), UTF8String cn } } }
    let cn_clean = if cn.trim().is_empty() {
        "omni-cute-gap"
    } else {
        cn.trim()
    };
    let mut atv = vec![0x06, 0x03, 0x55, 0x04, 0x03];
    atv.extend_from_slice(&der_tlv(0x0c, cn_clean.as_bytes()));
    let rdn = der_tlv(0x31, &der_tlv(0x30, &atv));
    let name = der_tlv(0x30, &rdn);

    // Validity: UTCTime 2025-01-01 to 2049-12-31
    let mut validity_body = der_tlv(0x17, b"250101000000Z");
    validity_body.extend_from_slice(&der_tlv(0x17, b"491231235959Z"));
    let validity = der_tlv(0x30, &validity_body);

    // SubjectPublicKeyInfo
    let mut spk_bits = Vec::with_capacity(33);
    spk_bits.push(0x00);
    spk_bits.extend_from_slice(pub_bytes);
    let mut spki_body = alg_id.clone();
    spki_body.extend_from_slice(&der_tlv(0x03, &spk_bits));
    let spki = der_tlv(0x30, &spki_body);

    // Extensions: SubjectAltName (DNS:localhost, IP:127.0.0.1) + KeyUsage (digitalSignature)
    let mut san_items = der_tlv(0x82, b"localhost");
    san_items.extend_from_slice(&der_tlv(0x87, &[127, 0, 0, 1]));
    let san_seq = der_tlv(0x30, &san_items);
    let mut san_ext = vec![0x06, 0x03, 0x55, 0x1d, 0x11]; // OID 2.5.29.17
    san_ext.extend_from_slice(&der_tlv(0x04, &san_seq));
    let san_ext_seq = der_tlv(0x30, &san_ext);

    let ku_val = der_tlv(0x03, &[0x07, 0x80]); // digitalSignature (bit 0)
    let mut ku_ext = vec![0x06, 0x03, 0x55, 0x1d, 0x0f, 0x01, 0x01, 0xff]; // OID 2.5.29.15, critical=true
    ku_ext.extend_from_slice(&der_tlv(0x04, &ku_val));
    let ku_ext_seq = der_tlv(0x30, &ku_ext);

    let mut exts_body = san_ext_seq;
    exts_body.extend_from_slice(&ku_ext_seq);
    let exts = der_tlv(0xa3, &der_tlv(0x30, &exts_body));

    let mut tbs_body = Vec::new();
    tbs_body.extend_from_slice(&version);
    tbs_body.extend_from_slice(&serial);
    tbs_body.extend_from_slice(&alg_id);
    tbs_body.extend_from_slice(&name);
    tbs_body.extend_from_slice(&validity);
    tbs_body.extend_from_slice(&name);
    tbs_body.extend_from_slice(&spki);
    tbs_body.extend_from_slice(&exts);
    let tbs = der_tlv(0x30, &tbs_body);

    let sig = sk
        .sign(&tbs)
        .map_err(|e| RuntimeError::Transport(format!("Ed25519 cert sign failed: {e}")))?;
    let mut sig_bits = Vec::with_capacity(65);
    sig_bits.push(0x00);
    sig_bits.extend_from_slice(&sig);

    let mut cert_body = tbs;
    cert_body.extend_from_slice(&alg_id);
    cert_body.extend_from_slice(&der_tlv(0x03, &sig_bits));
    Ok(der_tlv(0x30, &cert_body))
}

#[allow(dead_code)]
fn _assert_cedar_schema_compiles() {
    let _ = DEFAULT_CEDAR_SCHEMA;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gap_config_sets_request_deadline_to_120s() {
        let cfg = build_gap_config(
            &GapAgentConfig::default(),
            std::path::Path::new("/tmp/pixel-gap-deadline-check"),
        )
        .expect("build_gap_config should accept 120s request_deadline_ms");
        cfg.validate().expect("GapConfig should validate");
        assert_eq!(cfg.limits.request_deadline_ms, 120_000);
        assert!(cfg.gateway.fast_path.operation_cache_enabled);
        assert!(cfg.exec.micro_batch.enabled);
        assert!(!cfg.gateway.response_cache.enabled);
    }

    #[test]
    fn gap_v150_browser_and_computer_cua_validation() {
        let dir = std::path::Path::new("/tmp/pixel-gap-cua-check");

        // Valid browser + computer branches default to TrustTier::T2.
        let ok_cfg = GapAgentConfig {
            browser_cua: Some(GapBrowserCuaConfig {
                enabled: true,
                cdp_endpoint: "ws://127.0.0.1:9222/devtools/browser".to_owned(),
                allowed_hosts: vec!["example.com".to_owned()],
                ..GapBrowserCuaConfig::default()
            }),
            computer_cua: Some(GapComputerCuaConfig {
                enabled: true,
                allowed_apps: vec!["Notes".to_owned()],
                ..GapComputerCuaConfig::default()
            }),
            ..GapAgentConfig::default()
        };
        let built = build_gap_config(&ok_cfg, dir).expect("valid CUA v1.5.1 config");
        assert_eq!(built.branches.len(), 2);
        assert_eq!(built.branches[0].trust_tier(), TrustTier::T2);
        assert_eq!(built.branches[1].trust_tier(), TrustTier::T2);

        // Forbidden browser URL scheme must fail validation (CUA-003).
        for bad_url in ["file:///etc/passwd", "javascript:alert(1)"] {
            let bad_browser = GapAgentConfig {
                browser_cua: Some(GapBrowserCuaConfig {
                    enabled: true,
                    cdp_endpoint: bad_url.to_owned(),
                    ..GapBrowserCuaConfig::default()
                }),
                ..GapAgentConfig::default()
            };
            assert!(build_gap_config(&bad_browser, dir).is_err(), "expected {bad_url} rejected");
        }

        // Denied secret managers / shells in allowed_apps must fail validation (CUA-008).
        for bad_app in ["1Password", "bash", "Terminal"] {
            let bad_comp = GapAgentConfig {
                computer_cua: Some(GapComputerCuaConfig {
                    enabled: true,
                    allowed_apps: vec![bad_app.to_owned()],
                    ..GapComputerCuaConfig::default()
                }),
                ..GapAgentConfig::default()
            };
            assert!(build_gap_config(&bad_comp, dir).is_err(), "expected {bad_app} rejected");
        }

        // local_desktop without allow_local_desktop must fail validation (CUA-008).
        let bad_local = GapAgentConfig {
            computer_cua: Some(GapComputerCuaConfig {
                enabled: true,
                isolation: "local_desktop".to_owned(),
                allow_local_desktop: false,
                allowed_apps: vec!["Notes".to_owned()],
                ..GapComputerCuaConfig::default()
            }),
            ..GapAgentConfig::default()
        };
        assert!(build_gap_config(&bad_local, dir).is_err());
    }
}
