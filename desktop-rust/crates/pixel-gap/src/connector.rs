use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use futures_util::stream;
use gap_core::artifact::ArtifactRef;
use gap_core::error::{NgcErrorCode, NgcErrorInfo};
use gap_core::snapshot::TrustTier;
use gap_ngc_sdk::connector::{BoxStream, CallScope, Connector, NgcResult};
use gap_ngc_sdk::error::{json_map_to_prost_struct, prost_struct_to_json_map_strict};
use gap_proto::NGC_WIRE_VERSION;
use gap_proto::ngc::v1::{
    Capabilities as ProtoCapabilities, Complete, ConnectorDescription, DescribeRequest,
    DescribeResponse, Example, HealthRequest, HealthResponse, Limits, MetaSummary, MutateRequest,
    MutateResponse, MutationOutcome, OpKind, OperationDescriptor, Protocol as ProtoProtocol,
    QueryRequest, QueryResponse, RowSetChunk, ServingStatus, SideEffectHint, query_response,
};
use serde_json::{Map, Value, json};
use zeroize::Zeroizing;

use crate::adb_control::{
    AdbBloomSnapshot, AdbControlPlaneHandle, AdbControlPlaneSnapshot, AdbLaneSnapshot,
    AdbPairOutcome,
};
use crate::bridge::{BridgeError, OrientationMode, SecureUiTree, SharedDeviceBridge, compute_ui_tree_diff};
use crate::cua::{
    CuaMacroStep, CuaSessionControl, DEFAULT_CUA_SCREENSHOT_BYTES, GAP_PROTOCOL_VERSION,
    compile_android_macro, resolve_secret_ref,
};
use crate::policy::{GuardDecision, SensitiveActionGuard};

/// GraphQL SDL exposed by [`OmniCuteDeviceConnector`] under branch `"omni_cute"`.
pub const OMNI_CUTE_SCHEMA_SDL: &str = r#"
"""Connected or discovered Android device telemetry and stream state."""
type DeviceInfo {
  serial: String!
  name: String!
  model: String!
  ip: String!
  port: Int!
  online: Boolean!
  batteryPct: Int!
  tempTenthsC: Int!
  freeRamMb: Int!
  wifiRssi: Int!
  keyguardLocked: Boolean!
  secureScreen: Boolean!
  codec: String!
  fps: Int!
}

"""Sanitized accessibility UI hierarchy node (sensitive inputs masked)."""
type UiNode {
  id: Int!
  kind: String!
  text: String!
  hint: String!
  desc: String!
  resId: String!
  focused: Boolean!
  clickable: Boolean!
  editable: Boolean!
  checked: Boolean!
  bounds: [Int!]!
  sensitive: Boolean!
  masked: Boolean!
  normBounds: [Int!]!
}

type SetOfMarkEntry {
  markId: Int!
  nodeId: Int!
  kind: String!
  label: String!
  normBounds: [Int!]!
}

type UiTreeDiff {
  deviceId: String!
  packageName: String!
  baseSeq: Int!
  nextSeq: Int!
  added: [UiNode!]!
  updated: [UiNode!]!
  removed: [Int!]!
}

type CuaStatusInfo {
  gapVersion: String!
  killSwitchTriggered: Boolean!
  reason: String!
  actionsUsed: Int!
  maxActions: Int!
}

type CompiledMacroStepInfo {
  action: String!
  target: String!
  value: String
}

type CompiledMacroInfo {
  macroId: String!
  name: String!
  deviceId: String!
  blake3Digest: String!
  stepCount: Int!
  secretFree: Boolean!
  steps: [CompiledMacroStepInfo!]!
}

type ScreenTree {
  deviceId: String!
  packageName: String!
  title: String!
  secureScreen: Boolean!
  keyguardLocked: Boolean!
  width: Int!
  height: Int!
  seq: Int!
  nodes: [UiNode!]!
}

type DeviceNotification {
  notifKey: String!
  pkg: String!
  appName: String!
  title: String!
  text: String!
  subText: String!
  postTime: String!
  canReply: Boolean!
  taintedPayload: String!
}

type ArtifactRefInfo {
  artifactId: String!
  uri: String!
  mimeType: String!
  byteSize: Int!
  blake3Digest: String!
  durationMs: Int
  width: Int
  height: Int
  fps: Float
  ttlSecs: Int!
  trustTier: String!
}

type ScreenshotResult {
  deviceId: String!
  mimeType: String!
  width: Int!
  height: Int!
  base64: String!
  byteLen: Int!
  secureScreen: Boolean!
  blake3Digest: String!
  coordSpaceMax: Int!
  cacheable: Boolean!
  cacheControl: String!
  marks: [SetOfMarkEntry!]!
  artifact: ArtifactRefInfo!
}

type ActionReceipt {
  ok: Boolean!
  deviceId: String!
  action: String!
  message: String!
  auditHash: String!
}

type WorkflowStepReceipt {
  stepIndex: Int!
  action: String!
  ok: Boolean!
  message: String!
  auditHash: String!
}

type WorkflowReceipt {
  ok: Boolean!
  deviceId: String!
  completedSteps: Int!
  totalSteps: Int!
  steps: [WorkflowStepReceipt!]!
}

type AgentConfigInfo {
  gapVersion: String!
  safetyProfile: String!
  s1Provider: String!
  s1RouterId: String!
  usingS1: Boolean!
  llmProvider: String!
  llmModel: String!
  llmEndpoint: String!
  llmEnabled: Boolean!
  browserCuaEnabled: Boolean!
  computerCuaEnabled: Boolean!
  killSwitchTriggered: Boolean!
  cuaActionsUsed: Int!
  cuaMaxActions: Int!
  fastPathEnabled: Boolean!
  microBatchEnabled: Boolean!
  responseCacheEnabled: Boolean!
  a2aRuntimeProfile: String!
  fleetIntrospectionEnabled: Boolean!
}

type AdbLaneInfo {
  laneId: String!
  kind: String!
  appId: String
  peerPid: Int
  viaUds: Boolean!
  priority: String!
  packetsHandled: Int!
  connId: Int!
  lane: String!
  origin: String!
}

type AdbBloomStats {
  checks: Int!
  hits: Int!
  prefilterHits: Int!
  replayRejects: Int!
  rotations: Int!
  generation: Int!
}

type AdbControlPlaneStatus {
  owner: String!
  mode: String!
  udsActive: Boolean!
  udsPath: String!
  udsEndpoint: String!
  tcp5037Bound: Boolean!
  tcpAddr: String!
  tcpEndpoint: String!
  activeDevices: Int!
  usbDirectCount: Int!
  tlsDeviceCount: Int!
  omniSignedCount: Int!
  externalAdbCount: Int!
  realtimeDispatched: Int!
  bulkDispatched: Int!
  realtimePkts: Int!
  bulkPkts: Int!
  realtimePreemptions: Int!
  bloomChecks: Int!
  bloomHits: Int!
  bloomRotations: Int!
  bloom: AdbBloomStats!
  blockedByPolicy: Int!
  totalConnections: Int!
  cedarProfile: String!
  safetyProfile: String!
  policyHookMounted: Boolean!
}

type AdbPairReceipt {
  ok: Boolean!
  address: String!
  deviceGuid: String
  latencyMs: Int!
  auditHash: String!
  message: String!
}

type AdbTakeoverReceipt {
  ok: Boolean!
  previousOwner: String!
  owner: String!
  currentOwner: String!
  tcp5037Bound: Boolean!
  tcpEndpoint: String!
  udsActive: Boolean!
  udsEndpoint: String!
  auditHash: String!
  message: String!
}

"""Single step in `runWorkflow`. Valid `action` values: `tap`, `tapNode`, `tapLabel`, `swipe`, `typeText`, `pressKey`, `launchApp`, `setOrientation`, `setClipboard`, `dismissNotification`."""
input WorkflowStepInput {
  """One of: `tap`, `tapNode`, `tapLabel`, `swipe`, `typeText`, `pressKey`, `launchApp`, `setOrientation`, `setClipboard`, `dismissNotification`."""
  action: String!
  """Start X coordinate in pixels (required for `tap` and `swipe`)."""
  x: Int
  """Start Y coordinate in pixels (required for `tap` and `swipe`)."""
  y: Int
  """End X coordinate in pixels (required for `swipe`)."""
  x2: Int
  """End Y coordinate in pixels (required for `swipe`)."""
  y2: Int
  """Swipe duration in ms (10..10000, default 280)."""
  durationMs: Int
  """UI node ID from `screenTree.nodes[].id` (for `tapNode`)."""
  nodeId: Int
  """Visible text or content description label (for `tapLabel` / `tapNode`)."""
  label: String
  """UTF-8 text payload (for `typeText` and `setClipboard`)."""
  text: String
  """Android keycode (for `pressKey`, e.g. 3=HOME, 4=BACK, 24=VOL_UP, 25=VOL_DOWN, 26=POWER, 66=ENTER, 187=RECENTS)."""
  keycode: Int
  """Android application package name (for `launchApp`, e.g. `com.android.settings`)."""
  pkg: String
  """Orientation mode for `setOrientation`: `auto` | `independent` | `portrait` | `landscape` | `reverse_portrait` | `reverse_landscape` (or `"0"`..`"5"`)."""
  mode: String
  """Notification key from `notifications.notifKey` (for `dismissNotification`)."""
  notifKey: String
  """Explicitly approve sensitive/FLAG_SECURE step when permitted by Cedar policy."""
  approved: Boolean
}

type Query {
  """List known and connected Android devices."""
  devices: [DeviceInfo!]! @cost(weight: 1)
  """Inspect Android device battery, thermal, RAM, Wi-Fi, and FLAG_SECURE state."""
  deviceHealth(deviceId: String!): DeviceInfo! @cost(weight: 1)
  """Read sanitized accessibility UI hierarchy (sensitive fields masked; blocked on FLAG_SECURE unless approved or AllowSecure)."""
  screenTree(deviceId: String!, approved: Boolean): ScreenTree! @cost(weight: 2)
  """Compute incremental UI tree diff keyed by node_id against last snapshot (CUA-013)."""
  screenTreeDiff(deviceId: String!, sinceSeq: Int, approved: Boolean): UiTreeDiff! @cost(weight: 2)
  """Read recent Android notifications wrapped in `<gap:untrusted>` Rule-of-Two envelopes."""
  notifications(deviceId: String!): [DeviceNotification!]! @cost(weight: 1)
  """List installed Android package identifiers."""
  installedApps(deviceId: String!): [String!]! @cost(weight: 1)
  """Read Android clipboard text (guarded on FLAG_SECURE)."""
  clipboard(deviceId: String!, approved: Boolean): String! @cost(weight: 1)
  """Capture bounded non-cacheable Android screenshot (<=2 MiB) with BLAKE3 digest, validated ArtifactRef, and optional Set-of-Mark overlays (CUA-007, MED-001..003). Set inlineBase64=false to omit inline base64 bytes."""
  screenshot(deviceId: String!, approved: Boolean, includeSetOfMark: Boolean, inlineBase64: Boolean): ScreenshotResult! @cost(weight: 3)
  """Inspect active GAP v2.2.0, A2A runtime profile, CUA, LMAX fast_path/micro_batch, S1 Decision Router, and S2 LLM configuration (zero secrets)."""
  agentConfig: AgentConfigInfo! @cost(weight: 1)
  """Inspect GAP v2.2.0 CUA KillSwitch and bounded session action counter (CUA-010)."""
  cuaStatus: CuaStatusInfo! @cost(weight: 1)
  """Inspect Hybrid Native Rust ADB Control-Plane owner, UDS/TCP status, Dual-Lane counts, Bloom metrics, and active Cedar profile."""
  adbControlPlaneStatus: AdbControlPlaneStatus! @cost(weight: 1)
  """Inspect active Native Rust ADB Dual-Lane Priority Scheduler lanes and preemption telemetry."""
  adbLanes: [AdbLaneInfo!]! @cost(weight: 1)
  """Inspect Rotating Bloom Filter anti-replay and prefilter metrics."""
  adbBloomStats: AdbBloomStats! @cost(weight: 1)
  """Inspect a Nexus/Pixel Zero-ADB or Headless Appliance (:5579) health, hardware profile, Google Wallet safety, and Camera2 status."""
  applianceStatus(host: String!, port: Int, token: String): ApplianceStatusInfo! @cost(weight: 1)
  """List recorded Camera2 photos and Vlog MP4 files on an Omni-Cute Appliance (:5579)."""
  applianceFiles(host: String!, port: Int, token: String): [ApplianceFileInfo!]! @cost(weight: 1)
}

type ApplianceStatusInfo {
  ok: Boolean!
  privilegeTier: String!
  model: String!
  codename: String!
  marketingName: String!
  hasRearFingerprint: Boolean!
  hasUsbCDpAltMode: Boolean!
  googleWalletSafe: Boolean!
  recording: Boolean!
  activeFile: String!
  batteryPct: Int!
  tempC: Float!
  freeStorageMb: Int!
}

type ApplianceFileInfo {
  name: String!
  sizeBytes: Int!
  modifiedMs: Int!
  contentType: String!
  artifact: ArtifactRefInfo!
}

type CuaGoalStep {
  stepIndex: Int!
  action: String!
  target: String!
  ok: Boolean!
  blocked: Boolean!
  message: String!
  auditHash: String!
}

type CuaGoalCheckpoint {
  action: String!
  nodeId: Int
  target: String!
  packageName: String!
  draftText: String!
  reason: String!
  resumeHint: String!
}

type CuaGoalResult {
  taskId: String!
  state: String!
  ok: Boolean!
  allowed: Boolean!
  pausedForConfirmation: Boolean!
  deviceId: String!
  safetyProfile: String!
  plannerMode: String!
  llmProvider: String!
  llmModel: String!
  s1Router: String!
  summary: String!
  stepsExecuted: Int!
  steps: [CuaGoalStep!]!
  checkpoint: CuaGoalCheckpoint
}

type Mutation {
  """Tap device screen coordinates (x, y). Blocked on sensitive/FLAG_SECURE UI unless approved."""
  tap(deviceId: String!, x: Int!, y: Int!, approved: Boolean): ActionReceipt! @cost(weight: 1) @sideEffect(level: REVERSIBLE) @compensate(with: "undoAction")
  """Tap a UI node by `nodeId` from `screenTree`. Blocked on sensitive payment/destructive labels unless approved."""
  tapNode(deviceId: String!, nodeId: Int!, approved: Boolean): ActionReceipt! @cost(weight: 1) @sideEffect(level: REVERSIBLE) @compensate(with: "undoAction")
  """Tap a UI node matching visible text or content-desc `label`. Blocked on sensitive payment/destructive labels unless approved."""
  tapLabel(deviceId: String!, label: String!, approved: Boolean): ActionReceipt! @cost(weight: 1) @sideEffect(level: REVERSIBLE) @compensate(with: "undoAction")
  """Swipe gesture from `(x1, y1)` to `(x2, y2)` with optional `durationMs` (10..10000, default 280)."""
  swipe(deviceId: String!, x1: Int!, y1: Int!, x2: Int!, y2: Int!, durationMs: Int): ActionReceipt! @cost(weight: 1) @sideEffect(level: REVERSIBLE) @compensate(with: "undoAction")
  """Commit UTF-8 text into the currently focused Android input field."""
  typeText(deviceId: String!, text: String!): ActionReceipt! @cost(weight: 1) @sideEffect(level: REVERSIBLE) @compensate(with: "undoAction")
  """Inject an `env://<VAR_NAME>` SecretRef into a sensitive field without echoing secret material (CUA-005, INV-15)."""
  typeSecret(deviceId: String!, nodeId: Int, secretRef: String!, approved: Boolean): ActionReceipt! @cost(weight: 1) @sideEffect(level: REVERSIBLE) @compensate(with: "undoAction")
  """Press Android hardware/navigation keycode (3=HOME, 4=BACK, 24=VOL_UP, 25=VOL_DOWN, 26=POWER, 66=ENTER, 187=RECENTS)."""
  pressKey(deviceId: String!, keycode: Int!): ActionReceipt! @cost(weight: 1) @sideEffect(level: REVERSIBLE) @compensate(with: "undoAction")
  """Launch an Android application package (e.g. `com.android.settings`, `org.telegram.messenger`)."""
  launchApp(deviceId: String!, pkg: String!): ActionReceipt! @cost(weight: 1) @sideEffect(level: REVERSIBLE) @compensate(with: "undoAction")
  """Set Android screen orientation. Valid `mode`: `auto` | `independent` | `portrait` | `landscape` | `reverse_portrait` | `reverse_landscape` (or `"0"`..`"5"`)."""
  setOrientation(deviceId: String!, mode: String!): ActionReceipt! @cost(weight: 1) @sideEffect(level: REVERSIBLE) @compensate(with: "undoAction")
  """Set Android clipboard text."""
  setClipboard(deviceId: String!, text: String!): ActionReceipt! @cost(weight: 1) @sideEffect(level: REVERSIBLE) @compensate(with: "undoAction")
  """Dismiss an Android notification by `notifKey` from `notifications`."""
  dismissNotification(deviceId: String!, notifKey: String!): ActionReceipt! @cost(weight: 1) @sideEffect(level: REVERSIBLE) @compensate(with: "undoAction")
  """Run a multi-step device automation sequence (`WorkflowStepInput.action`: `tap`, `tapNode`, `tapLabel`, `swipe`, `typeText`, `pressKey`, `launchApp`, `setOrientation`, `setClipboard`, `dismissNotification`)."""
  runWorkflow(deviceId: String!, steps: [WorkflowStepInput!]!, approved: Boolean): WorkflowReceipt! @cost(weight: 3) @sideEffect(level: REVERSIBLE) @compensate(with: "undoAction")
  """Delegate a natural-language Android goal to Omni-Cute's Dual-Brain S1/S2 agent (defaults `confirmExternalSend: true`, pausing before external Send/Gửi taps with a confirmation checkpoint)."""
  runCuaGoal(deviceId: String, prompt: String!, maxSteps: Int, approved: Boolean, confirmExternalSend: Boolean, forceLlm: Boolean): CuaGoalResult! @cost(weight: 5) @sideEffect(level: REVERSIBLE) @compensate(with: "undoAction")
  """Trigger cooperative CUA KillSwitch halting mutations (CUA-010). Compensated by `resetKillSwitch`."""
  triggerKillSwitch(reason: String): CuaStatusInfo! @cost(weight: 1) @sideEffect(level: REVERSIBLE) @compensate(with: "resetKillSwitch")
  """Reset cooperative CUA KillSwitch and session action counter (CUA-010). Compensates `triggerKillSwitch`."""
  resetKillSwitch: CuaStatusInfo! @cost(weight: 1) @sideEffect(level: REVERSIBLE) @compensate(with: "triggerKillSwitch")
  """Compile recorded non-secret Android actions into a deterministic BLAKE3 macro (CUA-012)."""
  compileMacro(deviceId: String!, name: String!): CompiledMacroInfo! @cost(weight: 1) @sideEffect(level: REVERSIBLE) @compensate(with: "undoAction")
  """Pair an Android 11-16 Wireless Debugging device natively via pure-Rust TLS 1.3 + SPAKE2/Ed25519 (pairing code zeroized, never logged)."""
  adbPairNative(address: String!, pairingCode: String!, approved: Boolean): AdbPairReceipt! @cost(weight: 2) @sideEffect(level: REVERSIBLE) @compensate(with: "undoAction")
  """Best-effort rollback/compensation for a previous reversible action using its `compensationToken` (or `KEYCODE_BACK` on `deviceId`). Used automatically by GraphProtocol Saga `@compensate` (`FLOW-011`)."""
  undoAction(compensationToken: String, deviceId: String): ActionReceipt! @cost(weight: 1) @sideEffect(level: REVERSIBLE) @compensate(with: "triggerKillSwitch")
  """Trigger Camera2 photo/record/haptic actions on a Zero-ADB or Headless Pixel Appliance (:5579). Actions: `photo` | `record_start` | `record_stop` | `haptic_locate`."""
  applianceCameraAction(host: String!, port: Int, token: String, action: String!, lens: String, width: Int, height: Int, fps: Int): ActionReceipt! @cost(weight: 2) @sideEffect(level: REVERSIBLE) @compensate(with: "undoAction")
  """Apply documented one-time headless provisioning over ADB (`adb_allowed_connection_time=0`, `WRITE_SECURE_SETTINGS`, optional `PROJECT_MEDIA` on A10..13, optional Desktop Mode)."""
  applianceProvisionHeadless(deviceId: String!, enableDesktopMode: Boolean, grantProjectMedia: Boolean): ActionReceipt! @cost(weight: 2) @sideEffect(level: REVERSIBLE) @compensate(with: "undoAction")
  """IRREVERSIBLE (ApprovalGate): Take over loopback `:5037` from external Google adb into the Native Rust ADB multiplexer. Requires human `decideApproval` (four-eyes) when enforced and `approved: true`."""
  adbTakeoverServer(approved: Boolean): AdbTakeoverReceipt! @cost(weight: 2) @sideEffect(level: IRREVERSIBLE)
}
"#;

const MAX_REPLAY_CACHE: usize = 256;
const MAX_COMPENSATIONS: usize = 128;

#[derive(Debug, Clone)]
enum CompensationAction {
    RestoreOrientation {
        device_id: String,
        mode: String,
    },
    ClearClipboard {
        device_id: String,
    },
    NavigateBack {
        device_id: String,
        original_action: String,
    },
    ClearMacroTrace {
        device_id: String,
        name: String,
    },
    AuditRollback {
        device_id: String,
        original_action: String,
    },
}

type UiTreeCache = Arc<Mutex<HashMap<String, SecureUiTree>>>;
type MacroTraceStore = Arc<Mutex<HashMap<String, Vec<CuaMacroStep>>>>;

/// Read-only runtime metadata snapshot exposed safely over GraphQL `agentConfig` (no secrets).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentConfigSnapshot {
    pub gap_version: String,
    pub s1_provider: String,
    pub s1_router_id: String,
    pub using_s1: bool,
    pub llm_provider: String,
    pub llm_model: String,
    pub llm_endpoint: String,
    pub llm_enabled: bool,
    pub browser_cua_enabled: bool,
    pub computer_cua_enabled: bool,
    pub fast_path_enabled: bool,
    pub micro_batch_enabled: bool,
    pub response_cache_enabled: bool,
    pub a2a_runtime_profile: String,
    pub fleet_introspection_enabled: bool,
}

impl Default for AgentConfigSnapshot {
    fn default() -> Self {
        Self {
            gap_version: GAP_PROTOCOL_VERSION.to_owned(),
            s1_provider: "disabled".to_owned(),
            s1_router_id: "baseline".to_owned(),
            using_s1: false,
            llm_provider: "disabled".to_owned(),
            llm_model: String::new(),
            llm_endpoint: String::new(),
            llm_enabled: false,
            browser_cua_enabled: false,
            computer_cua_enabled: false,
            fast_path_enabled: true,
            micro_batch_enabled: true,
            response_cache_enabled: false,
            a2a_runtime_profile: "lite".to_owned(),
            fleet_introspection_enabled: false,
        }
    }
}

fn sanitize_artifact_segment(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(64));
    for ch in raw.chars() {
        if out.len() >= 64 {
            break;
        }
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.') {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    let cleaned = out.replace("..", "_");
    let trimmed = cleaned.trim_matches(|c| c == '.' || c == '_');
    if trimmed.is_empty() {
        "device".to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn build_validated_artifact_ref(
    artifact_id: String,
    uri: String,
    mime_type: String,
    byte_size: u64,
    blake3_digest: String,
    width: Option<u32>,
    height: Option<u32>,
    ttl_secs: u64,
    trust_tier: TrustTier,
) -> NgcResult<ArtifactRef> {
    let art = ArtifactRef {
        artifact_id,
        uri,
        mime_type,
        byte_size,
        blake3_digest,
        duration_ms: None,
        width,
        height,
        fps: None,
        ttl_secs,
        trust_tier,
    };
    art.validate()
        .map_err(|e| NgcErrorInfo::new(NgcErrorCode::Internal, format!("invalid ArtifactRef: {e}")))?;
    Ok(art)
}

fn artifact_ref_to_graphql_map(art: &ArtifactRef) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("artifactId".to_owned(), Value::String(art.artifact_id.clone()));
    m.insert("uri".to_owned(), Value::String(art.uri.clone()));
    m.insert("mimeType".to_owned(), Value::String(art.mime_type.clone()));
    m.insert(
        "byteSize".to_owned(),
        json!(i32::try_from(art.byte_size).unwrap_or(i32::MAX)),
    );
    m.insert(
        "blake3Digest".to_owned(),
        Value::String(art.blake3_digest.clone()),
    );
    m.insert(
        "durationMs".to_owned(),
        art.duration_ms
            .map(|d| json!(i32::try_from(d).unwrap_or(i32::MAX)))
            .unwrap_or(Value::Null),
    );
    m.insert(
        "width".to_owned(),
        art.width
            .map(|w| json!(i32::try_from(w).unwrap_or(i32::MAX)))
            .unwrap_or(Value::Null),
    );
    m.insert(
        "height".to_owned(),
        art.height
            .map(|h| json!(i32::try_from(h).unwrap_or(i32::MAX)))
            .unwrap_or(Value::Null),
    );
    m.insert(
        "fps".to_owned(),
        art.fps.map(|f| json!(f)).unwrap_or(Value::Null),
    );
    m.insert(
        "ttlSecs".to_owned(),
        json!(i32::try_from(art.ttl_secs).unwrap_or(i32::MAX)),
    );
    let tier = match art.trust_tier {
        TrustTier::T0 => "T0",
        TrustTier::T1 => "T1",
        TrustTier::T2 => "T2",
    };
    m.insert("trustTier".to_owned(), Value::String(tier.to_owned()));
    m
}

/// Native Graph Connector (`gap_ngc_sdk::connector::Connector`) exposing Omni-Cute Android
/// device telemetry, Rule-of-Two tainted notifications, and guarded device mutations.
#[derive(Clone, Debug)]
pub struct OmniCuteDeviceConnector {
    bridge: SharedDeviceBridge,
    guard: SensitiveActionGuard,
    spec_hash: String,
    replay_cache: Arc<Mutex<ReplayCache>>,
    config_snapshot: Arc<RwLock<AgentConfigSnapshot>>,
    cua_ctrl: CuaSessionControl,
    last_trees: UiTreeCache,
    macro_traces: MacroTraceStore,
    compensations: Arc<Mutex<VecDeque<(String, CompensationAction)>>>,
    comp_seq: Arc<AtomicU64>,
    adb_control: Option<AdbControlPlaneHandle>,
    a2a_agent: Option<crate::a2a_agent::OmniCuteA2aAgent>,
}

#[derive(Debug, Default)]
struct ReplayCache {
    order: VecDeque<String>,
    entries: HashMap<String, Map<String, Value>>,
}

impl ReplayCache {
    fn get(&self, key: &str) -> Option<&Map<String, Value>> {
        self.entries.get(key)
    }

    fn insert(&mut self, key: String, result: Map<String, Value>) {
        if self.entries.contains_key(&key) {
            return;
        }
        if self.order.len() >= MAX_REPLAY_CACHE
            && let Some(evicted) = self.order.pop_front()
        {
            self.entries.remove(&evicted);
        }
        self.order.push_back(key.clone());
        self.entries.insert(key, result);
    }
}

impl OmniCuteDeviceConnector {
    /// Creates a new [`OmniCuteDeviceConnector`] backed by `bridge` and protected by `guard`.
    #[must_use]
    pub fn new(bridge: SharedDeviceBridge, guard: SensitiveActionGuard) -> Self {
        Self::with_config_snapshot(
            bridge,
            guard,
            Arc::new(RwLock::new(AgentConfigSnapshot::default())),
        )
    }

    /// Creates a new [`OmniCuteDeviceConnector`] sharing live model configuration metadata.
    #[must_use]
    pub fn with_config_snapshot(
        bridge: SharedDeviceBridge,
        guard: SensitiveActionGuard,
        config_snapshot: Arc<RwLock<AgentConfigSnapshot>>,
    ) -> Self {
        Self::with_cua_runtime(
            bridge,
            guard,
            config_snapshot,
            CuaSessionControl::default(),
            Arc::new(Mutex::new(HashMap::new())),
        )
    }

    /// Creates a new [`OmniCuteDeviceConnector`] sharing CUA kill switch, action budget, and macro traces.
    #[must_use]
    pub fn with_cua_runtime(
        bridge: SharedDeviceBridge,
        guard: SensitiveActionGuard,
        config_snapshot: Arc<RwLock<AgentConfigSnapshot>>,
        cua_ctrl: CuaSessionControl,
        macro_traces: Arc<Mutex<HashMap<String, Vec<CuaMacroStep>>>>,
    ) -> Self {
        let spec_hash = blake3::hash(OMNI_CUTE_SCHEMA_SDL.as_bytes())
            .to_hex()
            .to_string();
        Self {
            bridge,
            guard,
            spec_hash,
            replay_cache: Arc::new(Mutex::new(ReplayCache::default())),
            config_snapshot,
            cua_ctrl,
            last_trees: Arc::new(Mutex::new(HashMap::new())),
            macro_traces,
            compensations: Arc::new(Mutex::new(VecDeque::new())),
            comp_seq: Arc::new(AtomicU64::new(1)),
            adb_control: None,
            a2a_agent: None,
        }
    }

    fn record_compensation(&self, action: CompensationAction) -> String {
        let seq = self.comp_seq.fetch_add(1, Ordering::Relaxed);
        let token = format!("comp-{seq}");
        let mut reg = self
            .compensations
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if reg.len() >= MAX_COMPENSATIONS {
            reg.pop_front();
        }
        reg.push_back((token.clone(), action));
        token
    }

    fn take_compensation(&self, token: &str) -> Option<CompensationAction> {
        let mut reg = self
            .compensations
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let pos = reg.iter().position(|(t, _)| t == token)?;
        reg.remove(pos).map(|(_, a)| a)
    }

    /// Attaches a live [`AdbControlPlaneHandle`] so GraphQL exposes `adbControlPlaneStatus`,
    /// `adbLanes`, `adbBloomStats`, `adbPairNative`, and opt-in `adbTakeoverServer`.
    #[must_use]
    pub fn with_adb_control(mut self, adb_control: AdbControlPlaneHandle) -> Self {
        self.adb_control = Some(adb_control);
        self
    }

    /// Attaches the Dual-Brain [`OmniCuteA2aAgent`] so GraphQL/NGC `runCuaGoal` delegates
    /// autonomous natural-language goals over the same runtime and Cedar guard.
    #[must_use]
    pub fn with_a2a_agent(mut self, agent: crate::a2a_agent::OmniCuteA2aAgent) -> Self {
        self.a2a_agent = Some(agent);
        self
    }

    fn record_macro_step(&self, device_id: &str, action: &str, target: &str, value: Option<&str>) {
        if let Ok(mut store) = self.macro_traces.lock() {
            let list = store.entry(device_id.to_owned()).or_default();
            if list.len() >= 128 {
                list.remove(0);
            }
            list.push(CuaMacroStep {
                action: action.to_owned(),
                target: target.to_owned(),
                value: value.map(ToOwned::to_owned),
            });
        }
    }

    /// Borrows the underlying [`SharedDeviceBridge`].
    #[must_use]
    pub const fn bridge(&self) -> &SharedDeviceBridge {
        &self.bridge
    }

    /// Borrows the attached [`SensitiveActionGuard`].
    #[must_use]
    pub const fn guard(&self) -> &SensitiveActionGuard {
        &self.guard
    }

    fn map_bridge_err(err: BridgeError) -> NgcErrorInfo {
        match err {
            BridgeError::NotFound(m) => NgcErrorInfo::new(NgcErrorCode::NotFound, m),
            BridgeError::InvalidArgument(m) => NgcErrorInfo::new(NgcErrorCode::InvalidArgument, m),
            BridgeError::Unavailable(m) => NgcErrorInfo::new(NgcErrorCode::Unavailable, m),
            BridgeError::PermissionDenied(m) => {
                NgcErrorInfo::new(NgcErrorCode::PermissionDenied, m)
            }
            BridgeError::Internal(m) => NgcErrorInfo::new(NgcErrorCode::Internal, m),
        }
    }

    fn execute_single_query(
        &self,
        operation: &str,
        args: &Map<String, Value>,
    ) -> NgcResult<Vec<Map<String, Value>>> {
        let op = operation.strip_prefix("omni_cute.").unwrap_or(operation);
        match op {
            "devices" => {
                let devices = self
                    .bridge
                    .list_devices()
                    .map_err(Self::map_bridge_err)?;
                Ok(devices.iter().map(|d| d.to_graphql_map()).collect())
            }
            "deviceHealth" => {
                let device_id = required_str(args, "deviceId")?;
                let dev = self
                    .bridge
                    .device_health(device_id)
                    .map_err(Self::map_bridge_err)?;
                Ok(vec![dev.to_graphql_map()])
            }
            "screenTree" => {
                let device_id = required_str(args, "deviceId")?;
                let approved = optional_bool(args, "approved").unwrap_or(false);
                let tree = self
                    .bridge
                    .screen_tree(device_id)
                    .map_err(Self::map_bridge_err)?;
                let device_secure = self
                    .bridge
                    .device_health(device_id)
                    .map(|d| d.secure_screen)
                    .unwrap_or(false);
                let secure = tree.secure_screen || device_secure;
                self.guard
                    .check_read("screenTree", device_id, &tree.package_name, secure, approved)
                    .map_err(|d| NgcErrorInfo::new(NgcErrorCode::PermissionDenied, d.reason))?;
                let sanitized = tree.sanitized_for_cua(true);
                if let Ok(mut cache) = self.last_trees.lock() {
                    cache.insert(device_id.to_owned(), sanitized.clone());
                }
                Ok(vec![sanitized.to_graphql_map()])
            }
            "screenTreeDiff" => {
                let device_id = required_str(args, "deviceId")?;
                let approved = optional_bool(args, "approved").unwrap_or(false);
                let tree = self
                    .bridge
                    .screen_tree(device_id)
                    .map_err(Self::map_bridge_err)?;
                let device_secure = self
                    .bridge
                    .device_health(device_id)
                    .map(|d| d.secure_screen)
                    .unwrap_or(false);
                let secure = tree.secure_screen || device_secure;
                self.guard
                    .check_read(
                        "screenTreeDiff",
                        device_id,
                        &tree.package_name,
                        secure,
                        approved,
                    )
                    .map_err(|d| NgcErrorInfo::new(NgcErrorCode::PermissionDenied, d.reason))?;
                let sanitized = tree.sanitized_for_cua(true);
                let prev = self
                    .last_trees
                    .lock()
                    .ok()
                    .and_then(|c| c.get(device_id).cloned());
                let diff = compute_ui_tree_diff(prev.as_ref(), &sanitized);
                if let Ok(mut cache) = self.last_trees.lock() {
                    cache.insert(device_id.to_owned(), sanitized);
                }
                Ok(vec![diff.to_graphql_map()])
            }
            "notifications" => {
                let device_id = required_str(args, "deviceId")?;
                let notifs = self
                    .bridge
                    .notifications_tainted(device_id)
                    .map_err(Self::map_bridge_err)?;
                Ok(notifs.iter().map(|n| n.to_graphql_map()).collect())
            }
            "installedApps" => {
                let device_id = required_str(args, "deviceId")?;
                let apps = self
                    .bridge
                    .installed_apps(device_id)
                    .map_err(Self::map_bridge_err)?;
                Ok(apps
                    .into_iter()
                    .map(|pkg| {
                        let mut m = Map::new();
                        m.insert("value".to_owned(), Value::String(pkg));
                        m
                    })
                    .collect())
            }
            "clipboard" => {
                let device_id = required_str(args, "deviceId")?;
                let approved = optional_bool(args, "approved").unwrap_or(false);
                let device_secure = self
                    .bridge
                    .device_health(device_id)
                    .map(|d| d.secure_screen)
                    .unwrap_or(false);
                self.guard
                    .check_read("clipboard", device_id, "clipboard", device_secure, approved)
                    .map_err(|d| NgcErrorInfo::new(NgcErrorCode::PermissionDenied, d.reason))?;
                let clip = self
                    .bridge
                    .clipboard(device_id)
                    .map_err(Self::map_bridge_err)?;
                let mut m = Map::new();
                m.insert("value".to_owned(), Value::String(clip));
                Ok(vec![m])
            }
            "screenshot" => {
                let device_id = required_str(args, "deviceId")?;
                let approved = optional_bool(args, "approved").unwrap_or(false);
                let include_som = optional_bool(args, "includeSetOfMark").unwrap_or(false);
                let inline_base64 = optional_bool(args, "inlineBase64").unwrap_or(true);
                let shot = self
                    .bridge
                    .screenshot(device_id)
                    .map_err(Self::map_bridge_err)?;
                let device_secure = self
                    .bridge
                    .device_health(device_id)
                    .map(|d| d.secure_screen)
                    .unwrap_or(false);
                let secure = shot.secure_screen || device_secure;
                self.guard
                    .check_read("screenshot", device_id, "screenshot", secure, approved)
                    .map_err(|d| NgcErrorInfo::new(NgcErrorCode::PermissionDenied, d.reason))?;
                if shot.bytes.len() > DEFAULT_CUA_SCREENSHOT_BYTES as usize {
                    return Err(NgcErrorInfo::new(
                        NgcErrorCode::ResourceExhausted,
                        format!(
                            "screenshot size ({} bytes) exceeds CUA cap ({DEFAULT_CUA_SCREENSHOT_BYTES} bytes, CUA-007)",
                            shot.bytes.len()
                        ),
                    ));
                }
                let marks = if include_som {
                    self.bridge
                        .screen_tree(device_id)
                        .ok()
                        .map(|t| t.sanitized_for_cua(true).derive_set_of_mark())
                        .unwrap_or_default()
                } else {
                    Vec::new()
                };
                let digest_lc = if shot.blake3_digest.len() == 64
                    && shot.blake3_digest.bytes().all(|b| b.is_ascii_hexdigit())
                {
                    shot.blake3_digest.to_ascii_lowercase()
                } else {
                    blake3::hash(&shot.bytes).to_hex().to_string()
                };
                let short_digest = &digest_lc[..16];
                let mime_lc = shot.mime_type.to_ascii_lowercase();
                let ext = if mime_lc.contains("png") {
                    "png"
                } else if mime_lc.contains("jpeg") || mime_lc.contains("jpg") {
                    "jpg"
                } else {
                    "bin"
                };
                let art = build_validated_artifact_ref(
                    format!("shot-{short_digest}"),
                    format!(
                        "artifact://omni-cute/screenshots/{}/{short_digest}.{ext}",
                        sanitize_artifact_segment(device_id)
                    ),
                    shot.mime_type.clone(),
                    shot.bytes.len() as u64,
                    digest_lc,
                    (shot.width > 0).then_some(shot.width as u32),
                    (shot.height > 0).then_some(shot.height as u32),
                    300,
                    TrustTier::T1,
                )?;
                let mut map = shot.to_graphql_map_with_marks(&marks);
                if !inline_base64 {
                    map.insert("base64".to_owned(), Value::String(String::new()));
                }
                map.insert(
                    "artifact".to_owned(),
                    Value::Object(artifact_ref_to_graphql_map(&art)),
                );
                Ok(vec![map])
            }
            "cuaStatus" => Ok(vec![cua_status_map(&self.cua_ctrl)]),
            "adbControlPlaneStatus" => {
                let snap = if let Some(ref ctl) = self.adb_control {
                    ctl.status_snapshot()
                } else {
                    AdbControlPlaneSnapshot {
                        owner: "none".to_owned(),
                        mode: "rust_uds_only".to_owned(),
                        uds_active: false,
                        uds_path: String::new(),
                        tcp_5037_bound: false,
                        tcp_addr: format!("127.0.0.1:{}", pixel_core::ADB_HOST_DEFAULT_PORT),
                        active_devices: 0,
                        omni_signed_count: 0,
                        external_adb_count: 0,
                        realtime_dispatched: 0,
                        bulk_dispatched: 0,
                        realtime_preemptions: 0,
                        bloom_checks: 0,
                        bloom_hits: 0,
                        bloom_prefilter_hits: 0,
                        bloom_replay_rejects: 0,
                        bloom_rotations: 0,
                        bloom_generation: 0,
                        usb_direct_count: 0,
                        tls_device_count: 0,
                        blocked_by_policy: 0,
                        total_connections: 0,
                        cedar_profile: self.guard.profile().as_str().to_owned(),
                        policy_hook_mounted: false,
                    }
                };
                Ok(vec![snap.to_graphql_map()])
            }
            "adbLanes" => {
                let snap = if let Some(ref ctl) = self.adb_control {
                    ctl.lanes_snapshot()
                } else {
                    AdbLaneSnapshot {
                        omni_signed_count: 0,
                        external_adb_count: 0,
                        realtime_dispatched: 0,
                        bulk_dispatched: 0,
                        realtime_preemptions: 0,
                        active_lanes: Vec::new(),
                    }
                };
                Ok(snap.to_graphql_lane_rows())
            }
            "adbBloomStats" => {
                let snap = if let Some(ref ctl) = self.adb_control {
                    ctl.bloom_snapshot()
                } else {
                    AdbBloomSnapshot {
                        checks: 0,
                        hits: 0,
                        prefilter_hits: 0,
                        replay_rejects: 0,
                        rotations: 0,
                        generation: 0,
                    }
                };
                Ok(vec![snap.to_graphql_map()])
            }
            "agentConfig" => {
                let snap = self
                    .config_snapshot
                    .read()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .clone();
                let mut m = Map::new();
                m.insert(
                    "gapVersion".to_owned(),
                    Value::String(if snap.gap_version.is_empty() {
                        GAP_PROTOCOL_VERSION.to_owned()
                    } else {
                        snap.gap_version
                    }),
                );
                m.insert(
                    "safetyProfile".to_owned(),
                    Value::String(self.guard.profile().as_str().to_owned()),
                );
                m.insert(
                    "s1Provider".to_owned(),
                    Value::String(if snap.s1_provider.is_empty() {
                        "disabled".to_owned()
                    } else {
                        snap.s1_provider
                    }),
                );
                m.insert(
                    "s1RouterId".to_owned(),
                    Value::String(if snap.s1_router_id.is_empty() {
                        "baseline".to_owned()
                    } else {
                        snap.s1_router_id
                    }),
                );
                m.insert("usingS1".to_owned(), Value::Bool(snap.using_s1));
                m.insert(
                    "llmProvider".to_owned(),
                    Value::String(if snap.llm_provider.is_empty() {
                        "disabled".to_owned()
                    } else {
                        snap.llm_provider
                    }),
                );
                m.insert("llmModel".to_owned(), Value::String(snap.llm_model));
                m.insert("llmEndpoint".to_owned(), Value::String(snap.llm_endpoint));
                m.insert("llmEnabled".to_owned(), Value::Bool(snap.llm_enabled));
                m.insert(
                    "browserCuaEnabled".to_owned(),
                    Value::Bool(snap.browser_cua_enabled),
                );
                m.insert(
                    "computerCuaEnabled".to_owned(),
                    Value::Bool(snap.computer_cua_enabled),
                );
                m.insert(
                    "killSwitchTriggered".to_owned(),
                    Value::Bool(self.cua_ctrl.is_triggered()),
                );
                m.insert(
                    "cuaActionsUsed".to_owned(),
                    json!(i32::try_from(self.cua_ctrl.actions_used()).unwrap_or(i32::MAX)),
                );
                m.insert(
                    "cuaMaxActions".to_owned(),
                    json!(i32::try_from(self.cua_ctrl.max_actions()).unwrap_or(i32::MAX)),
                );
                m.insert(
                    "fastPathEnabled".to_owned(),
                    Value::Bool(snap.fast_path_enabled),
                );
                m.insert(
                    "microBatchEnabled".to_owned(),
                    Value::Bool(snap.micro_batch_enabled),
                );
                m.insert(
                    "responseCacheEnabled".to_owned(),
                    Value::Bool(snap.response_cache_enabled),
                );
                m.insert(
                    "a2aRuntimeProfile".to_owned(),
                    Value::String(if snap.a2a_runtime_profile.is_empty() {
                        "lite".to_owned()
                    } else {
                        snap.a2a_runtime_profile
                    }),
                );
                m.insert(
                    "fleetIntrospectionEnabled".to_owned(),
                    Value::Bool(snap.fleet_introspection_enabled),
                );
                Ok(vec![m])
            }
            "applianceStatus" => {
                let host = required_str(&args, "host")?.to_owned();
                let port = optional_i32(&args, "port")
                    .map(|p| p.clamp(1, 65535) as u16)
                    .unwrap_or(pixel_core::DEFAULT_APPLIANCE_PORT);
                let token = args
                    .get("token")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let client = pixel_core::ApplianceClient::new(host, port, token);
                let h = client
                    .health()
                    .map_err(|e| NgcErrorInfo::new(NgcErrorCode::Unavailable, e))?;
                let prof = h
                    .profile
                    .unwrap_or_else(|| pixel_core::lookup_pixel_profile(""));
                let mut m = Map::new();
                m.insert("ok".to_owned(), Value::Bool(h.ok));
                m.insert("privilegeTier".to_owned(), Value::String(h.privilege_tier));
                m.insert("model".to_owned(), Value::String(h.model));
                m.insert("codename".to_owned(), Value::String(prof.codename));
                m.insert("marketingName".to_owned(), Value::String(prof.marketing_name));
                m.insert("hasRearFingerprint".to_owned(), Value::Bool(prof.has_rear_fingerprint));
                m.insert("hasUsbCDpAltMode".to_owned(), Value::Bool(prof.has_usb_c_dp_alt_mode));
                m.insert("googleWalletSafe".to_owned(), Value::Bool(h.google_wallet_safe));
                m.insert("recording".to_owned(), Value::Bool(h.recording));
                m.insert("activeFile".to_owned(), Value::String(h.active_file));
                m.insert("batteryPct".to_owned(), json!(h.battery_pct));
                m.insert("tempC".to_owned(), json!(h.temp_c));
                m.insert("freeStorageMb".to_owned(), json!(h.free_storage_mb));
                Ok(vec![m])
            }
            "applianceFiles" => {
                let host = required_str(&args, "host")?.to_owned();
                let port = optional_i32(&args, "port")
                    .map(|p| p.clamp(1, 65535) as u16)
                    .unwrap_or(pixel_core::DEFAULT_APPLIANCE_PORT);
                let token = args
                    .get("token")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let client = pixel_core::ApplianceClient::new(host.clone(), port, token);
                let files = client
                    .list_files()
                    .map_err(|e| NgcErrorInfo::new(NgcErrorCode::Unavailable, e))?;
                let host_seg = sanitize_artifact_segment(&host);
                let mut rows = Vec::with_capacity(files.len());
                for f in files {
                    if !pixel_core::is_safe_media_filename(&f.name) {
                        return Err(NgcErrorInfo::new(
                            NgcErrorCode::PermissionDenied,
                            format!("unsafe appliance media filename rejected: {}", f.name),
                        ));
                    }
                    let mut hasher = blake3::Hasher::new();
                    hasher.update(b"omni-cute:appliance-file:v1\0");
                    hasher.update(host.as_bytes());
                    hasher.update(b":");
                    hasher.update(port.to_string().as_bytes());
                    hasher.update(b"/");
                    hasher.update(f.name.as_bytes());
                    hasher.update(b":");
                    hasher.update(f.size_bytes.to_string().as_bytes());
                    hasher.update(b":");
                    hasher.update(f.modified_ms.to_string().as_bytes());
                    let digest = hasher.finalize().to_hex().to_string();
                    let mime = if f.content_type.contains('/') {
                        f.content_type.clone()
                    } else {
                        "application/octet-stream".to_owned()
                    };
                    let art = build_validated_artifact_ref(
                        format!("vlog-{}", &digest[..16]),
                        format!("artifact://omni-cute/appliance/{host_seg}_{port}/{}", f.name),
                        mime,
                        f.size_bytes,
                        digest,
                        None,
                        None,
                        3600,
                        TrustTier::T1,
                    )?;
                    let mut m = Map::new();
                    m.insert("name".to_owned(), Value::String(f.name));
                    m.insert("sizeBytes".to_owned(), json!(f.size_bytes));
                    m.insert("modifiedMs".to_owned(), json!(f.modified_ms));
                    m.insert("contentType".to_owned(), Value::String(f.content_type));
                    m.insert(
                        "artifact".to_owned(),
                        Value::Object(artifact_ref_to_graphql_map(&art)),
                    );
                    rows.push(m);
                }
                Ok(rows)
            }
            other => Err(NgcErrorInfo::new(
                NgcErrorCode::NotFound,
                format!("unknown query operation `{other}`"),
            )),
        }
    }

    fn precheck_workflow(
        &self,
        device_id: &str,
        steps: &[ParsedWorkflowStep],
        global_approved: bool,
    ) -> NgcResult<()> {
        let device_secure = self
            .bridge
            .device_health(device_id)
            .map_err(Self::map_bridge_err)?
            .secure_screen;
        let tree = self.bridge.screen_tree(device_id).ok();
        let tree_secure = tree.as_ref().is_some_and(|t| t.secure_screen);
        let screen_secure = device_secure || tree_secure;

        for step in steps {
            let approved = step.approved || global_approved;
            match step.action.as_str() {
                "tap" => {
                    let (Some(x), Some(y)) = (step.x, step.y) else {
                        return Err(NgcErrorInfo::new(
                            NgcErrorCode::InvalidArgument,
                            "workflow `tap` step requires `x` and `y`",
                        ));
                    };
                    let hit_labels = collect_hit_labels(tree.as_ref(), x, y);
                    let refs: Vec<&str> = hit_labels.iter().map(String::as_str).collect();
                    let target = format!("({x},{y})");
                    self.guard
                        .check_action("workflow:tap", device_id, &target, refs, screen_secure, approved)
                        .map_err(|d| NgcErrorInfo::new(NgcErrorCode::PermissionDenied, d.reason))?;
                }
                "tapNode" | "tapLabel" => {
                    let mut labels = Vec::new();
                    let target = if let Some(node_id) = step.node_id {
                        if let Some(node) = tree.as_ref().and_then(|t| t.find_node_by_id(node_id)) {
                            labels = node.labels().into_iter().map(str::to_owned).collect();
                        }
                        format!("node#{node_id}")
                    } else if let Some(ref lbl) = step.label {
                        if let Some(node) = tree.as_ref().and_then(|t| t.find_node_by_label(lbl)) {
                            labels = node.labels().into_iter().map(str::to_owned).collect();
                        }
                        lbl.clone()
                    } else {
                        return Err(NgcErrorInfo::new(
                            NgcErrorCode::InvalidArgument,
                            "workflow `tapNode` step requires `nodeId` or `label`",
                        ));
                    };
                    let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
                    self.guard
                        .check_action(
                            "workflow:tapNode",
                            device_id,
                            &target,
                            refs,
                            screen_secure,
                            approved,
                        )
                        .map_err(|d| NgcErrorInfo::new(NgcErrorCode::PermissionDenied, d.reason))?;
                }
                "swipe" => {
                    if step.x.is_none() || step.y.is_none() || step.x2.is_none() || step.y2.is_none()
                    {
                        return Err(NgcErrorInfo::new(
                            NgcErrorCode::InvalidArgument,
                            "workflow `swipe` step requires `x`, `y`, `x2`, `y2`",
                        ));
                    }
                    self.guard
                        .check_action(
                            "workflow:swipe",
                            device_id,
                            "swipe",
                            std::iter::empty::<&str>(),
                            screen_secure,
                            approved,
                        )
                        .map_err(|d| NgcErrorInfo::new(NgcErrorCode::PermissionDenied, d.reason))?;
                }
                "typeText" => {
                    let Some(ref text) = step.text else {
                        return Err(NgcErrorInfo::new(
                            NgcErrorCode::InvalidArgument,
                            "workflow `typeText` step requires `text`",
                        ));
                    };
                    self.guard
                        .check_action(
                            "workflow:typeText",
                            device_id,
                            text,
                            std::iter::empty::<&str>(),
                            screen_secure,
                            approved,
                        )
                        .map_err(|d| NgcErrorInfo::new(NgcErrorCode::PermissionDenied, d.reason))?;
                }
                "pressKey" => {
                    if step.keycode.is_none() {
                        return Err(NgcErrorInfo::new(
                            NgcErrorCode::InvalidArgument,
                            "workflow `pressKey` step requires `keycode`",
                        ));
                    }
                    self.guard
                        .check_action(
                            "workflow:pressKey",
                            device_id,
                            "keycode",
                            std::iter::empty::<&str>(),
                            false,
                            approved,
                        )
                        .map_err(|d| NgcErrorInfo::new(NgcErrorCode::PermissionDenied, d.reason))?;
                }
                "launchApp" => {
                    let Some(ref pkg) = step.pkg else {
                        return Err(NgcErrorInfo::new(
                            NgcErrorCode::InvalidArgument,
                            "workflow `launchApp` step requires `pkg`",
                        ));
                    };
                    self.guard
                        .check_action(
                            "workflow:launchApp",
                            device_id,
                            pkg,
                            std::iter::empty::<&str>(),
                            false,
                            approved,
                        )
                        .map_err(|d| NgcErrorInfo::new(NgcErrorCode::PermissionDenied, d.reason))?;
                }
                "setOrientation" => {
                    let Some(ref mode) = step.mode else {
                        return Err(NgcErrorInfo::new(
                            NgcErrorCode::InvalidArgument,
                            "workflow `setOrientation` step requires `mode`",
                        ));
                    };
                    OrientationMode::parse(mode).map_err(Self::map_bridge_err)?;
                    self.guard
                        .check_action(
                            "workflow:setOrientation",
                            device_id,
                            mode,
                            std::iter::empty::<&str>(),
                            false,
                            approved,
                        )
                        .map_err(|d| NgcErrorInfo::new(NgcErrorCode::PermissionDenied, d.reason))?;
                }
                "setClipboard" => {
                    let Some(ref text) = step.text else {
                        return Err(NgcErrorInfo::new(
                            NgcErrorCode::InvalidArgument,
                            "workflow `setClipboard` step requires `text`",
                        ));
                    };
                    self.guard
                        .check_action(
                            "workflow:setClipboard",
                            device_id,
                            text,
                            std::iter::empty::<&str>(),
                            screen_secure,
                            approved,
                        )
                        .map_err(|d| NgcErrorInfo::new(NgcErrorCode::PermissionDenied, d.reason))?;
                }
                "dismissNotification" => {
                    let Some(ref key) = step.notif_key else {
                        return Err(NgcErrorInfo::new(
                            NgcErrorCode::InvalidArgument,
                            "workflow `dismissNotification` step requires `notifKey`",
                        ));
                    };
                    self.guard
                        .check_action(
                            "workflow:dismissNotification",
                            device_id,
                            key,
                            std::iter::empty::<&str>(),
                            false,
                            approved,
                        )
                        .map_err(|d| NgcErrorInfo::new(NgcErrorCode::PermissionDenied, d.reason))?;
                }
                other => {
                    return Err(NgcErrorInfo::new(
                        NgcErrorCode::InvalidArgument,
                        format!("unsupported workflow step action `{other}`"),
                    ));
                }
            }
        }
        Ok(())
    }
}

impl Connector for OmniCuteDeviceConnector {
    async fn describe(
        &self,
        request: DescribeRequest,
        _scope: CallScope,
    ) -> NgcResult<DescribeResponse> {
        if !request.known_spec_hash.is_empty() && request.known_spec_hash == self.spec_hash {
            return Ok(DescribeResponse {
                not_modified: true,
                description: None,
            });
        }
        let desc = ConnectorDescription {
            connector_id: "omni_cute".to_owned(),
            connector_version: env!("CARGO_PKG_VERSION").to_owned(),
            ngc_version: NGC_WIRE_VERSION.to_owned(),
            protocol: ProtoProtocol::Mcp as i32,
            spec_hash: self.spec_hash.clone(),
            capabilities: Some(ProtoCapabilities {
                foreach_batch: true,
                idempotency: true,
                dry_run: true,
                ..ProtoCapabilities::default()
            }),
            limits: Some(Limits {
                max_batch_size: 32,
                max_in_flight: 64,
                max_page_size: 200,
                default_timeout_ms: 15_000,
                max_response_bytes: 8 * 1024 * 1024,
            }),
            schema_sdl: OMNI_CUTE_SCHEMA_SDL.to_owned(),
            operations: build_operation_descriptors(),
            meta: Some(MetaSummary {
                node_categories: vec![
                    "AndroidDevice".to_owned(),
                    "UiNode".to_owned(),
                    "Notification".to_owned(),
                ],
                edge_predicates: vec!["HAS_UI_NODE".to_owned(), "HAS_NOTIFICATION".to_owned()],
                synopsis_hint: "Omni-Cute Android device mirroring, UI tree, notifications, native Rust ADB control-plane, and Dual-Brain S1/S2 automation. Prefer `runCuaGoal(prompt, confirmExternalSend: true)` for multi-step goals (pauses before Send/Gửi with a `checkpoint` draft); use `tapLabel` / `tapNode` / `runWorkflow` for direct UI steps. All UI/agent mutations are `@sideEffect(level: REVERSIBLE)` with `@compensate(with: \"undoAction\")` (allowed over `hub.sock`); `triggerKillSwitch` <-> `resetKillSwitch` are symmetric; `adbTakeoverServer` is `IRREVERSIBLE` (requires ApprovalGate). Valid `setOrientation.mode`: auto|independent|portrait|landscape|reverse_portrait|reverse_landscape. Valid `WorkflowStepInput.action`: tap|tapNode|tapLabel|swipe|typeText|pressKey|launchApp|setOrientation|setClipboard|dismissNotification."
                    .to_owned(),
            }),
            auth: None,
        };
        Ok(DescribeResponse {
            not_modified: false,
            description: Some(desc),
        })
    }

    async fn query(
        &self,
        request: QueryRequest,
        scope: CallScope,
    ) -> NgcResult<BoxStream<QueryResponse>> {
        if scope.cancel.is_cancelled() {
            return Err(NgcErrorInfo::new(
                NgcErrorCode::Cancelled,
                "query cancelled before execution",
            ));
        }

        let base_args = match request.arguments.as_ref() {
            Some(st) => prost_struct_to_json_map_strict(st)?,
            None => Map::new(),
        };

        let mut chunks = Vec::new();
        let mut total_rows = 0_u64;

        if request.foreach.is_empty() {
            let rows = self.execute_single_query(&request.operation, &base_args)?;
            total_rows = rows.len() as u64;
            let proto_rows = rows.iter().map(json_map_to_prost_struct).collect();
            chunks.push(Ok(QueryResponse {
                chunk: Some(query_response::Chunk::Rows(RowSetChunk {
                    foreach_index: 0,
                    rows: proto_rows,
                    last_for_index: true,
                    error: None,
                })),
            }));
        } else {
            for vs in &request.foreach {
                let mut merged = base_args.clone();
                if let Some(ref vals) = vs.values {
                    let extra = prost_struct_to_json_map_strict(vals)?;
                    for (k, v) in extra {
                        merged.insert(k, v);
                    }
                }
                match self.execute_single_query(&request.operation, &merged) {
                    Ok(rows) => {
                        total_rows += rows.len() as u64;
                        let proto_rows = rows.iter().map(json_map_to_prost_struct).collect();
                        chunks.push(Ok(QueryResponse {
                            chunk: Some(query_response::Chunk::Rows(RowSetChunk {
                                foreach_index: vs.index,
                                rows: proto_rows,
                                last_for_index: true,
                                error: None,
                            })),
                        }));
                    }
                    Err(err) => {
                        chunks.push(Ok(QueryResponse {
                            chunk: Some(query_response::Chunk::Rows(RowSetChunk {
                                foreach_index: vs.index,
                                rows: Vec::new(),
                                last_for_index: true,
                                error: Some(gap_ngc_sdk::error::ngc_error_to_proto(&err)),
                            })),
                        }));
                    }
                }
            }
        }

        chunks.push(Ok(QueryResponse {
            chunk: Some(query_response::Chunk::Complete(Complete {
                next_cursor: String::new(),
                truncated: false,
                rows_total: total_rows,
                upstream_calls: 1,
                latency_us: 100,
            })),
        }));

        Ok(Box::pin(stream::iter(chunks)))
    }

    async fn mutate(
        &self,
        request: MutateRequest,
        scope: CallScope,
    ) -> NgcResult<MutateResponse> {
        if scope.cancel.is_cancelled() {
            return Err(NgcErrorInfo::new(
                NgcErrorCode::Cancelled,
                "mutation cancelled before execution",
            ));
        }

        let idem_key = request
            .ctx
            .as_ref()
            .map(|c| c.idempotency_key.trim().to_owned())
            .filter(|k| !k.is_empty());

        if !request.dry_run
            && let Some(ref key) = idem_key
            && let Some(cached) = self
                .replay_cache
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get(key)
                .cloned()
        {
            return Ok(MutateResponse {
                result: Some(json_map_to_prost_struct(&cached)),
                outcome: MutationOutcome::OutcomeApplied as i32,
                was_replayed: true,
                compensation_token: String::new(),
                error: None,
                dry_run_report: None,
            });
        }

        let args = match request.arguments.as_ref() {
            Some(st) => prost_struct_to_json_map_strict(st)?,
            None => Map::new(),
        };
        let op = request
            .operation
            .strip_prefix("omni_cute.")
            .unwrap_or(request.operation.as_str());

        if op == "triggerKillSwitch" {
            let reason = args
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or("GraphQL triggerKillSwitch");
            self.cua_ctrl.trigger(reason);
            let _ = self
                .guard
                .record_control_audit("killSwitch", "cua", reason);
            let map = cua_status_map(&self.cua_ctrl);
            return Ok(MutateResponse {
                result: Some(json_map_to_prost_struct(&map)),
                outcome: MutationOutcome::OutcomeApplied as i32,
                was_replayed: false,
                compensation_token: String::new(),
                error: None,
                dry_run_report: None,
            });
        }
        if op == "resetKillSwitch" {
            self.cua_ctrl.reset();
            let _ = self.guard.record_control_audit(
                "resetKillSwitch",
                "cua",
                "operator reset kill switch",
            );
            let map = cua_status_map(&self.cua_ctrl);
            return Ok(MutateResponse {
                result: Some(json_map_to_prost_struct(&map)),
                outcome: MutationOutcome::OutcomeApplied as i32,
                was_replayed: false,
                compensation_token: String::new(),
                error: None,
                dry_run_report: None,
            });
        }
        if op == "adbPairNative" {
            let address = required_str(&args, "address")?;
            let pairing_code = Zeroizing::new(required_str(&args, "pairingCode")?.to_owned());
            let approved = optional_bool(&args, "approved").unwrap_or(false);
            let redacted_target = format!("host:pair:<REDACTED>:{address}");
            if !request.dry_run {
                self.cua_ctrl
                    .consume_action()
                    .map_err(|e| NgcErrorInfo::new(NgcErrorCode::Cancelled, e))?;
            }
            let audit_hash = self
                .guard
                .check_action(
                    "adbPairNative",
                    address,
                    &redacted_target,
                    std::iter::empty::<&str>(),
                    false,
                    approved,
                )
                .map_err(|d| NgcErrorInfo::new(NgcErrorCode::PermissionDenied, d.reason))?;
            if request.dry_run {
                drop(pairing_code);
                return Ok(dry_run_response("adbPairNative", address, &audit_hash));
            }
            let outcome = if let Some(ref ctl) = self.adb_control {
                ctl.pair_native(address, pairing_code, Duration::from_secs(15))
                    .map_err(|e| NgcErrorInfo::new(NgcErrorCode::InvalidArgument, e))?
            } else {
                let started = std::time::Instant::now();
                let (crypto, _) = pixel_core::adb_crypto::AdbCrypto::load_default_or_create()
                    .map_err(|e| {
                        NgcErrorInfo::new(
                            NgcErrorCode::Internal,
                            pixel_core::scrub_secret_text(&e, pairing_code.as_str()),
                        )
                    })?;
                let res = pixel_core::adb_pair::adb_pair_native(
                    address,
                    pairing_code.trim(),
                    &crypto,
                    Duration::from_secs(15),
                )
                .map_err(|e| pixel_core::scrub_secret_text(&e, pairing_code.as_str()));
                drop(pairing_code);
                let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
                match res {
                    Ok(p) => AdbPairOutcome {
                        ok: true,
                        address: p.peer_addr,
                        device_guid: Some(p.device_guid),
                        latency_ms,
                        audit_hash,
                        message: "Paired natively via Rust SPAKE2+TLS1.3".to_owned(),
                    },
                    Err(err) => AdbPairOutcome {
                        ok: false,
                        address: address.to_owned(),
                        device_guid: None,
                        latency_ms,
                        audit_hash,
                        message: err,
                    },
                }
            };
            let comp_token = if outcome.ok {
                self.record_compensation(CompensationAction::AuditRollback {
                    device_id: address.to_owned(),
                    original_action: "adbPairNative".to_owned(),
                })
            } else {
                String::new()
            };
            let map = outcome.to_graphql_map();
            if let Some(key) = idem_key {
                self.replay_cache
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .insert(key, map.clone());
            }
            return Ok(MutateResponse {
                result: Some(json_map_to_prost_struct(&map)),
                outcome: MutationOutcome::OutcomeApplied as i32,
                was_replayed: false,
                compensation_token: comp_token,
                error: None,
                dry_run_report: None,
            });
        }
        if op == "applianceCameraAction" {
            let host = required_str(&args, "host")?.to_owned();
            let port = optional_i32(&args, "port")
                .map(|p| p.clamp(1, 65535) as u16)
                .unwrap_or(pixel_core::DEFAULT_APPLIANCE_PORT);
            let token = args
                .get("token")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let action = required_str(&args, "action")?.to_owned();
            let lens = args
                .get("lens")
                .and_then(Value::as_str)
                .unwrap_or("back")
                .to_owned();
            let width = optional_i32(&args, "width").unwrap_or(1920).clamp(640, 3840) as u32;
            let height = optional_i32(&args, "height").unwrap_or(1080).clamp(360, 2160) as u32;
            let fps = optional_i32(&args, "fps").unwrap_or(30).clamp(24, 60) as u32;
            let target = format!("{host}:{port}");
            if !request.dry_run {
                self.cua_ctrl
                    .consume_action()
                    .map_err(|e| NgcErrorInfo::new(NgcErrorCode::Cancelled, e))?;
            }
            let audit_hash = self
                .guard
                .check_action(
                    "applianceCameraAction",
                    &target,
                    &action,
                    std::iter::empty::<&str>(),
                    false,
                    true,
                )
                .map_err(|d| NgcErrorInfo::new(NgcErrorCode::PermissionDenied, d.reason))?;
            if request.dry_run {
                return Ok(dry_run_response("applianceCameraAction", &target, &audit_hash));
            }
            let client = pixel_core::ApplianceClient::new(host, port, token);
            let res = match action.trim().to_ascii_lowercase().as_str() {
                "photo" => client.camera_photo(&lens, false),
                "record_start" => client.camera_record_start(&lens, width, height, fps, 16, true, 0, 1.0, false),
                "record_stop" => client.camera_record_stop(),
                "haptic_locate" => client.haptic("locate"),
                other => {
                    return Err(NgcErrorInfo::new(
                        NgcErrorCode::InvalidArgument,
                        format!("unsupported applianceCameraAction `{other}` (expected photo|record_start|record_stop|haptic_locate)"),
                    ));
                }
            }
            .map_err(|e| NgcErrorInfo::new(NgcErrorCode::Unavailable, e))?;
            let msg = if res.raw.trim().is_empty() {
                format!("applianceCameraAction `{action}` completed")
            } else {
                res.raw.clone()
            };
            let map = receipt_map(res.ok, &target, "applianceCameraAction", &msg, &audit_hash);
            let comp_token = self.record_compensation(CompensationAction::AuditRollback {
                device_id: target,
                original_action: "applianceCameraAction".to_owned(),
            });
            return Ok(MutateResponse {
                result: Some(json_map_to_prost_struct(&map)),
                outcome: MutationOutcome::OutcomeApplied as i32,
                was_replayed: false,
                compensation_token: comp_token,
                error: None,
                dry_run_report: None,
            });
        }
        if op == "applianceProvisionHeadless" {
            let device_id = required_str(&args, "deviceId")?.to_owned();
            let enable_dm = optional_bool(&args, "enableDesktopMode").unwrap_or(false);
            let grant_pm = optional_bool(&args, "grantProjectMedia").unwrap_or(false);
            if !request.dry_run {
                self.cua_ctrl
                    .consume_action()
                    .map_err(|e| NgcErrorInfo::new(NgcErrorCode::Cancelled, e))?;
            }
            let audit_hash = self
                .guard
                .check_action(
                    "applianceProvisionHeadless",
                    &device_id,
                    "headless-provision",
                    std::iter::empty::<&str>(),
                    false,
                    true,
                )
                .map_err(|d| NgcErrorInfo::new(NgcErrorCode::PermissionDenied, d.reason))?;
            if request.dry_run {
                return Ok(dry_run_response("applianceProvisionHeadless", &device_id, &audit_hash));
            }
            let rep = pixel_core::provision_device_over_native_adb(&device_id, grant_pm, enable_dm)
                .map_err(|e| NgcErrorInfo::new(NgcErrorCode::Unavailable, e))?;
            let msg = serde_json::to_string(&rep).unwrap_or_else(|_| "provision complete".to_owned());
            let map = receipt_map(rep.ok, &device_id, "applianceProvisionHeadless", &msg, &audit_hash);
            let comp_token = self.record_compensation(CompensationAction::AuditRollback {
                device_id,
                original_action: "applianceProvisionHeadless".to_owned(),
            });
            return Ok(MutateResponse {
                result: Some(json_map_to_prost_struct(&map)),
                outcome: MutationOutcome::OutcomeApplied as i32,
                was_replayed: false,
                compensation_token: comp_token,
                error: None,
                dry_run_report: None,
            });
        }
        if op == "adbTakeoverServer" {
            let approved = optional_bool(&args, "approved").unwrap_or(false);
            if !approved {
                let reason =
                    "adbTakeoverServer requires explicit approved=true (passive Android Studio coexistence)"
                        .to_owned();
                let _ = self.guard.record_adb_audit(
                    "adbTakeoverServer",
                    "127.0.0.1:5037",
                    "adb-server:takeover",
                    GuardDecision::Deny,
                    &reason,
                );
                return Err(NgcErrorInfo::new(NgcErrorCode::PermissionDenied, reason));
            }
            if !request.dry_run {
                self.cua_ctrl
                    .consume_action()
                    .map_err(|e| NgcErrorInfo::new(NgcErrorCode::Cancelled, e))?;
            }
            let audit_hash = self
                .guard
                .check_action(
                    "adbTakeoverServer",
                    "127.0.0.1:5037",
                    "adb-server:takeover",
                    std::iter::empty::<&str>(),
                    false,
                    true,
                )
                .map_err(|d| NgcErrorInfo::new(NgcErrorCode::PermissionDenied, d.reason))?;
            if request.dry_run {
                return Ok(dry_run_response(
                    "adbTakeoverServer",
                    "127.0.0.1:5037",
                    &audit_hash,
                ));
            }
            let Some(ref ctl) = self.adb_control else {
                return Err(NgcErrorInfo::new(
                    NgcErrorCode::Unavailable,
                    "AdbControlPlaneHandle is not attached to connector",
                ));
            };
            let outcome = ctl
                .takeover_5037(true)
                .map_err(|e| NgcErrorInfo::new(NgcErrorCode::Unavailable, e))?;
            let map = outcome.to_graphql_map();
            if let Some(key) = idem_key {
                self.replay_cache
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .insert(key, map.clone());
            }
            return Ok(MutateResponse {
                result: Some(json_map_to_prost_struct(&map)),
                outcome: MutationOutcome::OutcomeApplied as i32,
                was_replayed: false,
                compensation_token: String::new(),
                error: None,
                dry_run_report: None,
            });
        }

        if op == "undoAction" {
            let token = args
                .get("compensationToken")
                .or_else(|| args.get("compensation_token"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let fallback_device = args
                .get("deviceId")
                .or_else(|| {
                    args.get("originalArguments")
                        .and_then(|o| o.get("deviceId"))
                })
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());

            if request.dry_run {
                let mut report = Map::new();
                report.insert("dryRun".to_owned(), json!(true));
                report.insert("action".to_owned(), json!("undoAction"));
                report.insert(
                    "deviceId".to_owned(),
                    json!(fallback_device.unwrap_or("")),
                );
                report.insert("hasToken".to_owned(), json!(token.is_some()));
                return Ok(MutateResponse {
                    result: None,
                    outcome: MutationOutcome::OutcomeDryRun as i32,
                    was_replayed: false,
                    compensation_token: String::new(),
                    error: None,
                    dry_run_report: Some(json_map_to_prost_struct(&report)),
                });
            }

            let action_opt = token.and_then(|t| self.take_compensation(t));
            let (ok, dev, msg) = match action_opt {
                Some(CompensationAction::RestoreOrientation { device_id, mode }) => {
                    let parsed = OrientationMode::parse(&mode).unwrap_or(OrientationMode::Auto);
                    let out = self
                        .bridge
                        .set_orientation(&device_id, parsed)
                        .map_err(Self::map_bridge_err)?;
                    (
                        out.ok,
                        device_id,
                        format!("Restored orientation to `{}`", parsed.as_str()),
                    )
                }
                Some(CompensationAction::ClearClipboard { device_id }) => {
                    let out = self
                        .bridge
                        .set_clipboard(&device_id, "")
                        .map_err(Self::map_bridge_err)?;
                    (out.ok, device_id, "Cleared clipboard content".to_owned())
                }
                Some(CompensationAction::NavigateBack {
                    device_id,
                    original_action,
                }) => {
                    let out = self
                        .bridge
                        .press_key(&device_id, 4)
                        .map_err(Self::map_bridge_err)?;
                    (
                        out.ok,
                        device_id,
                        format!("Best-effort BACK (keycode 4) rollback for `{original_action}`"),
                    )
                }
                Some(CompensationAction::ClearMacroTrace { device_id, name }) => {
                    if let Ok(mut store) = self.macro_traces.lock() {
                        store.remove(&device_id);
                    }
                    (
                        true,
                        device_id,
                        format!("Cleared recorded macro trace after `{name}`"),
                    )
                }
                Some(CompensationAction::AuditRollback {
                    device_id,
                    original_action,
                }) => (
                    true,
                    device_id,
                    format!("Best-effort audit rollback recorded for `{original_action}`"),
                ),
                None => {
                    if let Some(device_id) = fallback_device {
                        self.bridge
                            .device_health(device_id)
                            .map_err(Self::map_bridge_err)?;
                        let audit_hash = self
                            .guard
                            .check_action(
                                "undoAction",
                                device_id,
                                "KEYCODE_BACK",
                                std::iter::empty::<&str>(),
                                false,
                                false,
                            )
                            .map_err(|d| {
                                NgcErrorInfo::new(NgcErrorCode::PermissionDenied, d.reason)
                            })?;
                        let out = self
                            .bridge
                            .press_key(device_id, 4)
                            .map_err(Self::map_bridge_err)?;
                        let map = receipt_map(
                            out.ok,
                            &out.device_id,
                            "undoAction",
                            "Best-effort BACK (keycode 4) rollback",
                            &audit_hash,
                        );
                        if let Some(key) = idem_key {
                            self.replay_cache
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .insert(key, map.clone());
                        }
                        return Ok(MutateResponse {
                            result: Some(json_map_to_prost_struct(&map)),
                            outcome: MutationOutcome::OutcomeApplied as i32,
                            was_replayed: false,
                            compensation_token: String::new(),
                            error: None,
                            dry_run_report: None,
                        });
                    }
                    (
                        true,
                        String::new(),
                        match token {
                            Some(t) => format!(
                                "No active compensation entry for `{t}`; audit rollback recorded"
                            ),
                            None => "Audit rollback recorded (no token or deviceId)".to_owned(),
                        },
                    )
                }
            };
            let target = if dev.is_empty() {
                token.unwrap_or("none")
            } else {
                dev.as_str()
            };
            let audit_hash = self.guard.record_control_audit("undoAction", target, &msg);
            let map = receipt_map(ok, &dev, "undoAction", &msg, &audit_hash);
            if let Some(key) = idem_key {
                self.replay_cache
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .insert(key, map.clone());
            }
            return Ok(MutateResponse {
                result: Some(json_map_to_prost_struct(&map)),
                outcome: MutationOutcome::OutcomeApplied as i32,
                was_replayed: false,
                compensation_token: String::new(),
                error: None,
                dry_run_report: None,
            });
        }

        if op == "runCuaGoal" {
            let prompt = required_str(&args, "prompt")?;
            let device_id_opt = args
                .get("deviceId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let max_steps = usize::try_from(optional_i32(&args, "maxSteps").unwrap_or(16).clamp(1, 32))
                .unwrap_or(16);
            let approved = optional_bool(&args, "approved").unwrap_or(false);
            let confirm_external_send = optional_bool(&args, "confirmExternalSend").unwrap_or(true);
            let force_llm = optional_bool(&args, "forceLlm").unwrap_or(false);

            if request.dry_run {
                let mut report = Map::new();
                report.insert("dryRun".to_owned(), json!(true));
                report.insert("action".to_owned(), json!("runCuaGoal"));
                report.insert("deviceId".to_owned(), json!(device_id_opt.unwrap_or("auto")));
                report.insert("prompt".to_owned(), json!(prompt));
                report.insert("maxSteps".to_owned(), json!(max_steps));
                report.insert("confirmExternalSend".to_owned(), json!(confirm_external_send));
                report.insert("forceLlm".to_owned(), json!(force_llm));
                return Ok(MutateResponse {
                    result: None,
                    outcome: MutationOutcome::OutcomeDryRun as i32,
                    was_replayed: false,
                    compensation_token: String::new(),
                    error: None,
                    dry_run_report: Some(json_map_to_prost_struct(&report)),
                });
            }

            let agent = if let Some(ref attached) = self.a2a_agent {
                attached.clone()
            } else {
                let snap = self
                    .config_snapshot
                    .read()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .clone();
                crate::a2a_agent::OmniCuteA2aAgent::with_cua_runtime(
                    self.bridge.clone(),
                    self.guard.clone(),
                    None,
                    snap.s1_router_id,
                    self.cua_ctrl.clone(),
                    Arc::clone(&self.macro_traces),
                    snap.fast_path_enabled,
                    snap.micro_batch_enabled,
                    snap.response_cache_enabled,
                )
            };

            let goal_res = agent
                .execute_goal_async(
                    prompt,
                    device_id_opt,
                    crate::a2a_agent::CuaGoalOptions {
                        approved,
                        force_llm,
                        max_steps,
                        confirm_external_send,
                    },
                )
                .await
                .map_err(|e| NgcErrorInfo::new(NgcErrorCode::Unavailable, e.to_string()))?;

            let map = match goal_res {
                Some(res) => {
                    let ok = res.state == "TASK_STATE_COMPLETED"
                        || res.state == "TASK_STATE_INPUT_REQUIRED";
                    let steps_json: Vec<Value> = res
                        .steps
                        .iter()
                        .map(|s| {
                            json!({
                                "stepIndex": i32::try_from(s.step_index).unwrap_or(i32::MAX),
                                "action": s.action,
                                "target": s.target,
                                "ok": s.ok,
                                "blocked": s.blocked,
                                "message": s.message,
                                "auditHash": s.audit_hash,
                            })
                        })
                        .collect();
                    let checkpoint_val = match res.checkpoint {
                        Some(cp) => json!({
                            "action": cp.action,
                            "nodeId": cp.node_id,
                            "target": cp.target,
                            "packageName": cp.package_name,
                            "draftText": cp.draft_text,
                            "reason": cp.reason,
                            "resumeHint": cp.resume_hint,
                        }),
                        None => Value::Null,
                    };
                    let mut m = Map::new();
                    m.insert("taskId".to_owned(), json!(res.task_id));
                    m.insert("state".to_owned(), json!(res.state));
                    m.insert("ok".to_owned(), json!(ok));
                    m.insert("allowed".to_owned(), json!(res.allowed));
                    m.insert(
                        "pausedForConfirmation".to_owned(),
                        json!(res.paused_for_confirmation),
                    );
                    m.insert("deviceId".to_owned(), json!(res.device_id));
                    m.insert("safetyProfile".to_owned(), json!(res.safety_profile.as_str()));
                    m.insert(
                        "plannerMode".to_owned(),
                        json!(res.planner_mode.unwrap_or_else(|| "deterministic".to_owned())),
                    );
                    m.insert(
                        "llmProvider".to_owned(),
                        json!(res.llm_provider.unwrap_or_else(|| "disabled".to_owned())),
                    );
                    m.insert("llmModel".to_owned(), json!(res.llm_model.unwrap_or_default()));
                    m.insert(
                        "s1Router".to_owned(),
                        json!(res.s1_router.unwrap_or_else(|| "baseline".to_owned())),
                    );
                    m.insert("summary".to_owned(), json!(res.summary));
                    m.insert(
                        "stepsExecuted".to_owned(),
                        json!(i32::try_from(steps_json.len()).unwrap_or(i32::MAX)),
                    );
                    m.insert("steps".to_owned(), Value::Array(steps_json));
                    m.insert("checkpoint".to_owned(), checkpoint_val);
                    m
                }
                None => {
                    let snap = self
                        .config_snapshot
                        .read()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .clone();
                    let msg = if snap.llm_enabled {
                        "Prompt did not match deterministic rules and LLM returned no plan."
                            .to_owned()
                    } else {
                        "Prompt did not match built-in rules and S2 LLM planner is disabled (enable LLM in Omni-Cute settings or pass explicit UI mutations)."
                            .to_owned()
                    };
                    let mut m = Map::new();
                    m.insert("taskId".to_owned(), json!("omni-cute-goal-none"));
                    m.insert("state".to_owned(), json!("TASK_STATE_FAILED"));
                    m.insert("ok".to_owned(), json!(false));
                    m.insert("allowed".to_owned(), json!(true));
                    m.insert("pausedForConfirmation".to_owned(), json!(false));
                    m.insert(
                        "deviceId".to_owned(),
                        json!(device_id_opt.unwrap_or_default()),
                    );
                    m.insert(
                        "safetyProfile".to_owned(),
                        json!(self.guard.profile().as_str()),
                    );
                    m.insert("plannerMode".to_owned(), json!("deterministic"));
                    m.insert(
                        "llmProvider".to_owned(),
                        json!(if snap.llm_provider.is_empty() {
                            "disabled"
                        } else {
                            snap.llm_provider.as_str()
                        }),
                    );
                    m.insert("llmModel".to_owned(), json!(snap.llm_model));
                    m.insert("s1Router".to_owned(), json!(snap.s1_router_id));
                    m.insert("summary".to_owned(), json!(msg));
                    m.insert("stepsExecuted".to_owned(), json!(0));
                    m.insert("steps".to_owned(), Value::Array(Vec::new()));
                    m.insert("checkpoint".to_owned(), Value::Null);
                    m
                }
            };
            let comp_token = if map.get("ok").and_then(Value::as_bool) == Some(true)
                && map.get("pausedForConfirmation").and_then(Value::as_bool) != Some(true)
                && map
                    .get("stepsExecuted")
                    .and_then(Value::as_i64)
                    .unwrap_or(0)
                    > 0
            {
                let dev = map
                    .get("deviceId")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                if dev.is_empty() {
                    String::new()
                } else {
                    self.record_compensation(CompensationAction::NavigateBack {
                        device_id: dev,
                        original_action: "runCuaGoal".to_owned(),
                    })
                }
            } else {
                String::new()
            };
            if let Some(key) = idem_key {
                self.replay_cache
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .insert(key, map.clone());
            }
            return Ok(MutateResponse {
                result: Some(json_map_to_prost_struct(&map)),
                outcome: MutationOutcome::OutcomeApplied as i32,
                was_replayed: false,
                compensation_token: comp_token,
                error: None,
                dry_run_report: None,
            });
        }

        let device_id = required_str(&args, "deviceId")?;

        if op == "compileMacro" {
            let name = required_str(&args, "name")?;
            let trace = self
                .macro_traces
                .lock()
                .ok()
                .and_then(|s| s.get(device_id).cloned())
                .unwrap_or_default();
            let compiled = compile_android_macro(device_id, name, &trace)
                .map_err(|e| NgcErrorInfo::new(NgcErrorCode::InvalidArgument, e))?;
            let comp_token = self.record_compensation(CompensationAction::ClearMacroTrace {
                device_id: device_id.to_owned(),
                name: name.to_owned(),
            });
            let map = compiled_macro_map(&compiled);
            return Ok(MutateResponse {
                result: Some(json_map_to_prost_struct(&map)),
                outcome: MutationOutcome::OutcomeApplied as i32,
                was_replayed: false,
                compensation_token: comp_token,
                error: None,
                dry_run_report: None,
            });
        }

        if !request.dry_run {
            self.cua_ctrl.consume_action().map_err(|e| {
                NgcErrorInfo::new(NgcErrorCode::Cancelled, e)
            })?;
        }

        let (result_map, comp_action) = match op {
            "tap" => {
                let x = required_i32(&args, "x")?;
                let y = required_i32(&args, "y")?;
                let approved = optional_bool(&args, "approved").unwrap_or(false);
                let device_secure = self
                    .bridge
                    .device_health(device_id)
                    .map_err(Self::map_bridge_err)?
                    .secure_screen;
                let tree = self.bridge.screen_tree(device_id).ok();
                let secure = device_secure || tree.as_ref().is_some_and(|t| t.secure_screen);
                let hit_labels = collect_hit_labels(tree.as_ref(), x, y);
                let label_refs: Vec<&str> = hit_labels.iter().map(String::as_str).collect();
                let audit_hash = self
                    .guard
                    .check_action(
                        "tap",
                        device_id,
                        &format!("({x},{y})"),
                        label_refs,
                        secure,
                        approved,
                    )
                    .map_err(|d| NgcErrorInfo::new(NgcErrorCode::PermissionDenied, d.reason))?;
                if request.dry_run {
                    return Ok(dry_run_response("tap", device_id, &audit_hash));
                }
                let out = self
                    .bridge
                    .tap(device_id, x, y)
                    .map_err(Self::map_bridge_err)?;
                self.record_macro_step(device_id, "tap", &format!("({x},{y})"), None);
                (
                    receipt_map(out.ok, &out.device_id, &out.action, &out.message, &audit_hash),
                    CompensationAction::NavigateBack {
                        device_id: device_id.to_owned(),
                        original_action: "tap".to_owned(),
                    },
                )
            }
            "tapNode" => {
                let node_id = required_i32(&args, "nodeId")?;
                let approved = optional_bool(&args, "approved").unwrap_or(false);
                let device_secure = self
                    .bridge
                    .device_health(device_id)
                    .map_err(Self::map_bridge_err)?
                    .secure_screen;
                let tree = self
                    .bridge
                    .screen_tree(device_id)
                    .map_err(Self::map_bridge_err)?;
                let node = tree.find_node_by_id(node_id).ok_or_else(|| {
                    NgcErrorInfo::new(NgcErrorCode::NotFound, format!("ui node `{node_id}`"))
                })?;
                let secure = device_secure || tree.secure_screen;
                let target = node
                    .labels()
                    .into_iter()
                    .next()
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("node#{node_id}"));
                let audit_hash = self
                    .guard
                    .check_action(
                        "tapNode",
                        device_id,
                        &target,
                        node.labels(),
                        secure,
                        approved,
                    )
                    .map_err(|d| NgcErrorInfo::new(NgcErrorCode::PermissionDenied, d.reason))?;
                if request.dry_run {
                    return Ok(dry_run_response("tapNode", device_id, &audit_hash));
                }
                let out = self
                    .bridge
                    .tap_node(device_id, node_id)
                    .map_err(Self::map_bridge_err)?;
                self.record_macro_step(device_id, "tapNode", &target, None);
                (
                    receipt_map(out.ok, &out.device_id, &out.action, &out.message, &audit_hash),
                    CompensationAction::NavigateBack {
                        device_id: device_id.to_owned(),
                        original_action: "tapNode".to_owned(),
                    },
                )
            }
            "tapLabel" => {
                let label = required_str(&args, "label")?;
                let approved = optional_bool(&args, "approved").unwrap_or(false);
                let device_secure = self
                    .bridge
                    .device_health(device_id)
                    .map_err(Self::map_bridge_err)?
                    .secure_screen;
                let tree = self
                    .bridge
                    .screen_tree(device_id)
                    .map_err(Self::map_bridge_err)?;
                let node = tree.find_node_by_label(label).ok_or_else(|| {
                    NgcErrorInfo::new(NgcErrorCode::NotFound, format!("ui label `{label}`"))
                })?;
                let secure = device_secure || tree.secure_screen;
                let audit_hash = self
                    .guard
                    .check_action(
                        "tapLabel",
                        device_id,
                        label,
                        node.labels(),
                        secure,
                        approved,
                    )
                    .map_err(|d| NgcErrorInfo::new(NgcErrorCode::PermissionDenied, d.reason))?;
                if request.dry_run {
                    return Ok(dry_run_response("tapLabel", device_id, &audit_hash));
                }
                let out = self
                    .bridge
                    .tap_node(device_id, node.id)
                    .map_err(Self::map_bridge_err)?;
                self.record_macro_step(device_id, "tapLabel", label, None);
                (
                    receipt_map(out.ok, &out.device_id, "tapLabel", &out.message, &audit_hash),
                    CompensationAction::NavigateBack {
                        device_id: device_id.to_owned(),
                        original_action: "tapLabel".to_owned(),
                    },
                )
            }
            "swipe" => {
                let x1 = required_i32(&args, "x1")?;
                let y1 = required_i32(&args, "y1")?;
                let x2 = required_i32(&args, "x2")?;
                let y2 = required_i32(&args, "y2")?;
                let duration_ms = optional_i32(&args, "durationMs")
                    .unwrap_or(280)
                    .clamp(10, 10_000) as u32;
                let device_secure = self
                    .bridge
                    .device_health(device_id)
                    .map_err(Self::map_bridge_err)?
                    .secure_screen;
                let tree_secure = self
                    .bridge
                    .screen_tree(device_id)
                    .map(|t| t.secure_screen)
                    .unwrap_or(false);
                let audit_hash = self
                    .guard
                    .check_action(
                        "swipe",
                        device_id,
                        &format!("({x1},{y1})->({x2},{y2})"),
                        std::iter::empty::<&str>(),
                        device_secure || tree_secure,
                        false,
                    )
                    .map_err(|d| NgcErrorInfo::new(NgcErrorCode::PermissionDenied, d.reason))?;
                if request.dry_run {
                    return Ok(dry_run_response("swipe", device_id, &audit_hash));
                }
                let out = self
                    .bridge
                    .swipe(device_id, x1, y1, x2, y2, duration_ms)
                    .map_err(Self::map_bridge_err)?;
                (
                    receipt_map(out.ok, &out.device_id, &out.action, &out.message, &audit_hash),
                    CompensationAction::NavigateBack {
                        device_id: device_id.to_owned(),
                        original_action: "swipe".to_owned(),
                    },
                )
            }
            "typeText" => {
                let text = required_str(&args, "text")?;
                let device_secure = self
                    .bridge
                    .device_health(device_id)
                    .map_err(Self::map_bridge_err)?
                    .secure_screen;
                let tree_secure = self
                    .bridge
                    .screen_tree(device_id)
                    .map(|t| t.secure_screen)
                    .unwrap_or(false);
                let audit_hash = self
                    .guard
                    .check_action(
                        "typeText",
                        device_id,
                        text,
                        std::iter::empty::<&str>(),
                        device_secure || tree_secure,
                        false,
                    )
                    .map_err(|d| NgcErrorInfo::new(NgcErrorCode::PermissionDenied, d.reason))?;
                if request.dry_run {
                    return Ok(dry_run_response("typeText", device_id, &audit_hash));
                }
                let out = self
                    .bridge
                    .type_text(device_id, text)
                    .map_err(Self::map_bridge_err)?;
                self.record_macro_step(device_id, "typeText", "focused", Some(text));
                (
                    receipt_map(out.ok, &out.device_id, &out.action, &out.message, &audit_hash),
                    CompensationAction::NavigateBack {
                        device_id: device_id.to_owned(),
                        original_action: "typeText".to_owned(),
                    },
                )
            }
            "typeSecret" => {
                let secret_ref = required_str(&args, "secretRef")?;
                let node_id = optional_i32(&args, "nodeId");
                let approved = optional_bool(&args, "approved").unwrap_or(false);
                let (var_name, secret_val) = resolve_secret_ref(secret_ref)
                    .map_err(|e| NgcErrorInfo::new(NgcErrorCode::InvalidArgument, e))?;
                let ref_label = format!("env://{var_name}");
                let device_secure = self
                    .bridge
                    .device_health(device_id)
                    .map_err(Self::map_bridge_err)?
                    .secure_screen;
                let tree_secure = self
                    .bridge
                    .screen_tree(device_id)
                    .map(|t| t.secure_screen)
                    .unwrap_or(false);
                let audit_hash = self
                    .guard
                    .check_action(
                        "typeSecret",
                        device_id,
                        &ref_label,
                        std::iter::empty::<&str>(),
                        device_secure || tree_secure,
                        approved,
                    )
                    .map_err(|d| NgcErrorInfo::new(NgcErrorCode::PermissionDenied, d.reason))?;
                if request.dry_run {
                    return Ok(dry_run_response("typeSecret", device_id, &audit_hash));
                }
                if let Some(nid) = node_id {
                    self.bridge
                        .tap_node(device_id, nid)
                        .map_err(Self::map_bridge_err)?;
                }
                let out = self
                    .bridge
                    .type_text(device_id, &secret_val)
                    .map_err(Self::map_bridge_err)?;
                let safe_msg = format!("Injected secret from {ref_label} on `{device_id}`");
                (
                    receipt_map(out.ok, &out.device_id, "typeSecret", &safe_msg, &audit_hash),
                    CompensationAction::NavigateBack {
                        device_id: device_id.to_owned(),
                        original_action: "typeSecret".to_owned(),
                    },
                )
            }
            "pressKey" => {
                let keycode = required_i32(&args, "keycode")?;
                self.bridge
                    .device_health(device_id)
                    .map_err(Self::map_bridge_err)?;
                let audit_hash = self
                    .guard
                    .check_action(
                        "pressKey",
                        device_id,
                        &keycode.to_string(),
                        std::iter::empty::<&str>(),
                        false,
                        false,
                    )
                    .map_err(|d| NgcErrorInfo::new(NgcErrorCode::PermissionDenied, d.reason))?;
                if request.dry_run {
                    return Ok(dry_run_response("pressKey", device_id, &audit_hash));
                }
                let out = self
                    .bridge
                    .press_key(device_id, keycode)
                    .map_err(Self::map_bridge_err)?;
                (
                    receipt_map(out.ok, &out.device_id, &out.action, &out.message, &audit_hash),
                    CompensationAction::NavigateBack {
                        device_id: device_id.to_owned(),
                        original_action: "pressKey".to_owned(),
                    },
                )
            }
            "launchApp" => {
                let pkg = required_str(&args, "pkg")?;
                self.bridge
                    .device_health(device_id)
                    .map_err(Self::map_bridge_err)?;
                let audit_hash = self
                    .guard
                    .check_action(
                        "launchApp",
                        device_id,
                        pkg,
                        std::iter::empty::<&str>(),
                        false,
                        false,
                    )
                    .map_err(|d| NgcErrorInfo::new(NgcErrorCode::PermissionDenied, d.reason))?;
                if request.dry_run {
                    return Ok(dry_run_response("launchApp", device_id, &audit_hash));
                }
                let out = self
                    .bridge
                    .launch_app(device_id, pkg)
                    .map_err(Self::map_bridge_err)?;
                self.record_macro_step(device_id, "launchApp", pkg, None);
                (
                    receipt_map(out.ok, &out.device_id, &out.action, &out.message, &audit_hash),
                    CompensationAction::NavigateBack {
                        device_id: device_id.to_owned(),
                        original_action: "launchApp".to_owned(),
                    },
                )
            }
            "setOrientation" => {
                let mode_raw = required_str(&args, "mode")?;
                let mode = OrientationMode::parse(mode_raw).map_err(Self::map_bridge_err)?;
                self.bridge
                    .device_health(device_id)
                    .map_err(Self::map_bridge_err)?;
                let audit_hash = self
                    .guard
                    .check_action(
                        "setOrientation",
                        device_id,
                        mode.as_str(),
                        std::iter::empty::<&str>(),
                        false,
                        false,
                    )
                    .map_err(|d| NgcErrorInfo::new(NgcErrorCode::PermissionDenied, d.reason))?;
                if request.dry_run {
                    return Ok(dry_run_response("setOrientation", device_id, &audit_hash));
                }
                let out = self
                    .bridge
                    .set_orientation(device_id, mode)
                    .map_err(Self::map_bridge_err)?;
                self.record_macro_step(device_id, "setOrientation", mode.as_str(), None);
                (
                    receipt_map(out.ok, &out.device_id, &out.action, &out.message, &audit_hash),
                    CompensationAction::RestoreOrientation {
                        device_id: device_id.to_owned(),
                        mode: "auto".to_owned(),
                    },
                )
            }
            "setClipboard" => {
                let text = required_str(&args, "text")?;
                let device_secure = self
                    .bridge
                    .device_health(device_id)
                    .map_err(Self::map_bridge_err)?
                    .secure_screen;
                let audit_hash = self
                    .guard
                    .check_action(
                        "setClipboard",
                        device_id,
                        text,
                        std::iter::empty::<&str>(),
                        device_secure,
                        false,
                    )
                    .map_err(|d| NgcErrorInfo::new(NgcErrorCode::PermissionDenied, d.reason))?;
                if request.dry_run {
                    return Ok(dry_run_response("setClipboard", device_id, &audit_hash));
                }
                let out = self
                    .bridge
                    .set_clipboard(device_id, text)
                    .map_err(Self::map_bridge_err)?;
                (
                    receipt_map(out.ok, &out.device_id, &out.action, &out.message, &audit_hash),
                    CompensationAction::ClearClipboard {
                        device_id: device_id.to_owned(),
                    },
                )
            }
            "dismissNotification" => {
                let notif_key = required_str(&args, "notifKey")?;
                self.bridge
                    .device_health(device_id)
                    .map_err(Self::map_bridge_err)?;
                let audit_hash = self
                    .guard
                    .check_action(
                        "dismissNotification",
                        device_id,
                        notif_key,
                        std::iter::empty::<&str>(),
                        false,
                        false,
                    )
                    .map_err(|d| NgcErrorInfo::new(NgcErrorCode::PermissionDenied, d.reason))?;
                if request.dry_run {
                    return Ok(dry_run_response(
                        "dismissNotification",
                        device_id,
                        &audit_hash,
                    ));
                }
                let out = self
                    .bridge
                    .dismiss_notification(device_id, notif_key)
                    .map_err(Self::map_bridge_err)?;
                (
                    receipt_map(out.ok, &out.device_id, &out.action, &out.message, &audit_hash),
                    CompensationAction::AuditRollback {
                        device_id: device_id.to_owned(),
                        original_action: "dismissNotification".to_owned(),
                    },
                )
            }
            "runWorkflow" => {
                let global_approved = optional_bool(&args, "approved").unwrap_or(false);
                let steps = parse_workflow_steps(&args)?;
                self.precheck_workflow(device_id, &steps, global_approved)?;
                if request.dry_run {
                    let mut report = Map::new();
                    report.insert("dryRun".to_owned(), json!(true));
                    report.insert("deviceId".to_owned(), json!(device_id));
                    report.insert("stepCount".to_owned(), json!(steps.len()));
                    return Ok(MutateResponse {
                        result: None,
                        outcome: MutationOutcome::OutcomeDryRun as i32,
                        was_replayed: false,
                        compensation_token: String::new(),
                        error: None,
                        dry_run_report: Some(json_map_to_prost_struct(&report)),
                    });
                }
                let mut step_receipts = Vec::with_capacity(steps.len());
                for (idx, step) in steps.iter().enumerate() {
                    let approved = step.approved || global_approved;
                    let (outcome, audit_hash) = match step.action.as_str() {
                        "tap" => {
                            let (x, y) = (step.x.unwrap_or(0), step.y.unwrap_or(0));
                            let hash = self
                                .guard
                                .check_action(
                                    "workflow:exec:tap",
                                    device_id,
                                    &format!("({x},{y})"),
                                    std::iter::empty::<&str>(),
                                    false,
                                    true,
                                )
                                .map_err(|d| {
                                    NgcErrorInfo::new(NgcErrorCode::PermissionDenied, d.reason)
                                })?;
                            let o = self
                                .bridge
                                .tap(device_id, x, y)
                                .map_err(Self::map_bridge_err)?;
                            (o, hash)
                        }
                        "tapNode" | "tapLabel" => {
                            let resolved_id = if let Some(nid) = step.node_id {
                                nid
                            } else {
                                let lbl = step.label.as_deref().unwrap_or("");
                                let tree = self
                                    .bridge
                                    .screen_tree(device_id)
                                    .map_err(Self::map_bridge_err)?;
                                tree.find_node_by_label(lbl)
                                    .ok_or_else(|| {
                                        NgcErrorInfo::new(
                                            NgcErrorCode::NotFound,
                                            format!("ui node `{lbl}`"),
                                        )
                                    })?
                                    .id
                            };
                            let hash = self
                                .guard
                                .check_action(
                                    "workflow:exec:tapNode",
                                    device_id,
                                    &format!("node#{resolved_id}"),
                                    std::iter::empty::<&str>(),
                                    false,
                                    approved || true,
                                )
                                .map_err(|d| {
                                    NgcErrorInfo::new(NgcErrorCode::PermissionDenied, d.reason)
                                })?;
                            let o = self
                                .bridge
                                .tap_node(device_id, resolved_id)
                                .map_err(Self::map_bridge_err)?;
                            (o, hash)
                        }
                        "swipe" => {
                            let (x1, y1) = (step.x.unwrap_or(0), step.y.unwrap_or(0));
                            let (x2, y2) = (step.x2.unwrap_or(0), step.y2.unwrap_or(0));
                            let dur = step.duration_ms.unwrap_or(280).clamp(10, 10_000) as u32;
                            let hash = self
                                .guard
                                .check_action(
                                    "workflow:exec:swipe",
                                    device_id,
                                    "swipe",
                                    std::iter::empty::<&str>(),
                                    false,
                                    true,
                                )
                                .map_err(|d| {
                                    NgcErrorInfo::new(NgcErrorCode::PermissionDenied, d.reason)
                                })?;
                            let o = self
                                .bridge
                                .swipe(device_id, x1, y1, x2, y2, dur)
                                .map_err(Self::map_bridge_err)?;
                            (o, hash)
                        }
                        "typeText" => {
                            let txt = step.text.as_deref().unwrap_or("");
                            let hash = self
                                .guard
                                .check_action(
                                    "workflow:exec:typeText",
                                    device_id,
                                    txt,
                                    std::iter::empty::<&str>(),
                                    false,
                                    true,
                                )
                                .map_err(|d| {
                                    NgcErrorInfo::new(NgcErrorCode::PermissionDenied, d.reason)
                                })?;
                            let o = self
                                .bridge
                                .type_text(device_id, txt)
                                .map_err(Self::map_bridge_err)?;
                            (o, hash)
                        }
                        "pressKey" => {
                            let kc = step.keycode.unwrap_or(0);
                            let hash = self
                                .guard
                                .check_action(
                                    "workflow:exec:pressKey",
                                    device_id,
                                    &kc.to_string(),
                                    std::iter::empty::<&str>(),
                                    false,
                                    true,
                                )
                                .map_err(|d| {
                                    NgcErrorInfo::new(NgcErrorCode::PermissionDenied, d.reason)
                                })?;
                            let o = self
                                .bridge
                                .press_key(device_id, kc)
                                .map_err(Self::map_bridge_err)?;
                            (o, hash)
                        }
                        "launchApp" => {
                            let pkg = step.pkg.as_deref().unwrap_or("");
                            let hash = self
                                .guard
                                .check_action(
                                    "workflow:exec:launchApp",
                                    device_id,
                                    pkg,
                                    std::iter::empty::<&str>(),
                                    false,
                                    true,
                                )
                                .map_err(|d| {
                                    NgcErrorInfo::new(NgcErrorCode::PermissionDenied, d.reason)
                                })?;
                            let o = self
                                .bridge
                                .launch_app(device_id, pkg)
                                .map_err(Self::map_bridge_err)?;
                            (o, hash)
                        }
                        "setOrientation" => {
                            let mode =
                                OrientationMode::parse(step.mode.as_deref().unwrap_or("auto"))
                                    .map_err(Self::map_bridge_err)?;
                            let hash = self
                                .guard
                                .check_action(
                                    "workflow:exec:setOrientation",
                                    device_id,
                                    mode.as_str(),
                                    std::iter::empty::<&str>(),
                                    false,
                                    true,
                                )
                                .map_err(|d| {
                                    NgcErrorInfo::new(NgcErrorCode::PermissionDenied, d.reason)
                                })?;
                            let o = self
                                .bridge
                                .set_orientation(device_id, mode)
                                .map_err(Self::map_bridge_err)?;
                            (o, hash)
                        }
                        "setClipboard" => {
                            let txt = step.text.as_deref().unwrap_or("");
                            let hash = self
                                .guard
                                .check_action(
                                    "workflow:exec:setClipboard",
                                    device_id,
                                    txt,
                                    std::iter::empty::<&str>(),
                                    false,
                                    true,
                                )
                                .map_err(|d| {
                                    NgcErrorInfo::new(NgcErrorCode::PermissionDenied, d.reason)
                                })?;
                            let o = self
                                .bridge
                                .set_clipboard(device_id, txt)
                                .map_err(Self::map_bridge_err)?;
                            (o, hash)
                        }
                        "dismissNotification" => {
                            let key = step.notif_key.as_deref().unwrap_or("");
                            let hash = self
                                .guard
                                .check_action(
                                    "workflow:exec:dismissNotification",
                                    device_id,
                                    key,
                                    std::iter::empty::<&str>(),
                                    false,
                                    true,
                                )
                                .map_err(|d| {
                                    NgcErrorInfo::new(NgcErrorCode::PermissionDenied, d.reason)
                                })?;
                            let o = self
                                .bridge
                                .dismiss_notification(device_id, key)
                                .map_err(Self::map_bridge_err)?;
                            (o, hash)
                        }
                        other => {
                            return Err(NgcErrorInfo::new(
                                NgcErrorCode::InvalidArgument,
                                format!("unsupported workflow step `{other}`"),
                            ));
                        }
                    };
                    step_receipts.push(json!({
                        "stepIndex": i32::try_from(idx).unwrap_or(i32::MAX),
                        "action": outcome.action,
                        "ok": outcome.ok,
                        "message": outcome.message,
                        "auditHash": audit_hash,
                    }));
                }
                let mut map = Map::new();
                map.insert("ok".to_owned(), json!(true));
                map.insert("deviceId".to_owned(), json!(device_id));
                map.insert(
                    "completedSteps".to_owned(),
                    json!(i32::try_from(step_receipts.len()).unwrap_or(i32::MAX)),
                );
                map.insert(
                    "totalSteps".to_owned(),
                    json!(i32::try_from(steps.len()).unwrap_or(i32::MAX)),
                );
                map.insert("steps".to_owned(), Value::Array(step_receipts));
                (
                    map,
                    CompensationAction::NavigateBack {
                        device_id: device_id.to_owned(),
                        original_action: "runWorkflow".to_owned(),
                    },
                )
            }
            other => {
                return Err(NgcErrorInfo::new(
                    NgcErrorCode::NotFound,
                    format!("unknown mutation operation `{other}`"),
                ));
            }
        };

        let compensation_token = self.record_compensation(comp_action);
        if let Some(key) = idem_key {
            self.replay_cache
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(key, result_map.clone());
        }

        Ok(MutateResponse {
            result: Some(json_map_to_prost_struct(&result_map)),
            outcome: MutationOutcome::OutcomeApplied as i32,
            was_replayed: false,
            compensation_token,
            error: None,
            dry_run_report: None,
        })
    }

    async fn health(
        &self,
        _request: HealthRequest,
        _scope: CallScope,
    ) -> NgcResult<HealthResponse> {
        let mut details = Map::new();
        let dev_count = self.bridge.list_devices().map_or(0, |v| v.len());
        details.insert("deviceCount".to_owned(), json!(dev_count));
        details.insert(
            "safetyProfile".to_owned(),
            json!(self.guard.profile().as_str()),
        );
        Ok(HealthResponse {
            status: ServingStatus::Serving as i32,
            version: NGC_WIRE_VERSION.to_owned(),
            details: Some(json_map_to_prost_struct(&details)),
        })
    }
}

struct ParsedWorkflowStep {
    action: String,
    x: Option<i32>,
    y: Option<i32>,
    x2: Option<i32>,
    y2: Option<i32>,
    duration_ms: Option<i32>,
    node_id: Option<i32>,
    label: Option<String>,
    text: Option<String>,
    keycode: Option<i32>,
    pkg: Option<String>,
    mode: Option<String>,
    notif_key: Option<String>,
    approved: bool,
}

fn parse_workflow_steps(args: &Map<String, Value>) -> NgcResult<Vec<ParsedWorkflowStep>> {
    let raw_steps = args
        .get("steps")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            NgcErrorInfo::new(
                NgcErrorCode::InvalidArgument,
                "`runWorkflow` requires non-empty `steps` array",
            )
        })?;
    if raw_steps.is_empty() {
        return Err(NgcErrorInfo::new(
            NgcErrorCode::InvalidArgument,
            "`runWorkflow` requires at least 1 step",
        ));
    }
    let mut parsed = Vec::with_capacity(raw_steps.len());
    for (idx, item) in raw_steps.iter().enumerate() {
        let obj = item.as_object().ok_or_else(|| {
            NgcErrorInfo::new(
                NgcErrorCode::InvalidArgument,
                format!("workflow step {idx} must be an object"),
            )
        })?;
        let action = obj
            .get("action")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                NgcErrorInfo::new(
                    NgcErrorCode::InvalidArgument,
                    format!("workflow step {idx} missing `action`"),
                )
            })?
            .to_owned();
        parsed.push(ParsedWorkflowStep {
            action,
            x: optional_i32(obj, "x"),
            y: optional_i32(obj, "y"),
            x2: optional_i32(obj, "x2"),
            y2: optional_i32(obj, "y2"),
            duration_ms: optional_i32(obj, "durationMs"),
            node_id: optional_i32(obj, "nodeId"),
            label: obj.get("label").and_then(Value::as_str).map(str::to_owned),
            text: obj.get("text").and_then(Value::as_str).map(str::to_owned),
            keycode: optional_i32(obj, "keycode"),
            pkg: obj.get("pkg").and_then(Value::as_str).map(str::to_owned),
            mode: obj.get("mode").and_then(Value::as_str).map(str::to_owned),
            notif_key: obj
                .get("notifKey")
                .and_then(Value::as_str)
                .map(str::to_owned),
            approved: optional_bool(obj, "approved").unwrap_or(false),
        });
    }
    Ok(parsed)
}

fn collect_hit_labels(tree: Option<&crate::bridge::SecureUiTree>, x: i32, y: i32) -> Vec<String> {
    let Some(tree) = tree else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for node in &tree.nodes {
        let [l, t, r, b] = node.bounds;
        if x >= l && x <= r && y >= t && y <= b {
            for lbl in node.labels() {
                out.push(lbl.to_owned());
            }
        }
    }
    out
}

fn required_str<'a>(args: &'a Map<String, Value>, key: &str) -> NgcResult<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            NgcErrorInfo::new(
                NgcErrorCode::InvalidArgument,
                format!("missing required string argument `{key}`"),
            )
        })
}

fn required_i32(args: &Map<String, Value>, key: &str) -> NgcResult<i32> {
    optional_i32(args, key).ok_or_else(|| {
        NgcErrorInfo::new(
            NgcErrorCode::InvalidArgument,
            format!("missing or invalid integer argument `{key}`"),
        )
    })
}

fn optional_i32(args: &Map<String, Value>, key: &str) -> Option<i32> {
    let val = args.get(key)?;
    if let Some(i) = val.as_i64() {
        return i32::try_from(i).ok();
    }
    if let Some(f) = val.as_f64()
        && f.is_finite()
        && f.fract() == 0.0
        && f >= f64::from(i32::MIN)
        && f <= f64::from(i32::MAX)
    {
        #[allow(clippy::cast_possible_truncation)]
        return Some(f as i32);
    }
    None
}

fn optional_bool(args: &Map<String, Value>, key: &str) -> Option<bool> {
    args.get(key).and_then(Value::as_bool)
}

fn receipt_map(
    ok: bool,
    device_id: &str,
    action: &str,
    message: &str,
    audit_hash: &str,
) -> Map<String, Value> {
    let mut map = Map::new();
    map.insert("ok".to_owned(), json!(ok));
    map.insert("deviceId".to_owned(), json!(device_id));
    map.insert("action".to_owned(), json!(action));
    map.insert("message".to_owned(), json!(message));
    map.insert("auditHash".to_owned(), json!(audit_hash));
    map
}

fn dry_run_response(action: &str, device_id: &str, audit_hash: &str) -> MutateResponse {
    let mut report = Map::new();
    report.insert("dryRun".to_owned(), json!(true));
    report.insert("action".to_owned(), json!(action));
    report.insert("deviceId".to_owned(), json!(device_id));
    report.insert("auditHash".to_owned(), json!(audit_hash));
    MutateResponse {
        result: None,
        outcome: MutationOutcome::OutcomeDryRun as i32,
        was_replayed: false,
        compensation_token: String::new(),
        error: None,
        dry_run_report: Some(json_map_to_prost_struct(&report)),
    }
}

fn cua_status_map(ctrl: &CuaSessionControl) -> Map<String, Value> {
    let snap = ctrl.status_snapshot();
    let mut map = Map::new();
    map.insert("gapVersion".to_owned(), json!(snap.gap_version));
    map.insert(
        "killSwitchTriggered".to_owned(),
        json!(snap.kill_switch_triggered),
    );
    map.insert("reason".to_owned(), json!(snap.reason));
    map.insert(
        "actionsUsed".to_owned(),
        json!(i32::try_from(snap.actions_used).unwrap_or(i32::MAX)),
    );
    map.insert(
        "maxActions".to_owned(),
        json!(i32::try_from(snap.max_actions).unwrap_or(i32::MAX)),
    );
    map
}

fn compiled_macro_map(m: &crate::cua::CompiledAndroidMacro) -> Map<String, Value> {
    let mut map = Map::new();
    map.insert("macroId".to_owned(), json!(m.macro_id));
    map.insert("name".to_owned(), json!(m.name));
    map.insert("deviceId".to_owned(), json!(m.device_id));
    map.insert("blake3Digest".to_owned(), json!(m.blake3_digest));
    map.insert(
        "stepCount".to_owned(),
        json!(i32::try_from(m.step_count).unwrap_or(i32::MAX)),
    );
    map.insert("secretFree".to_owned(), json!(m.secret_free));
    map.insert(
        "steps".to_owned(),
        Value::Array(
            m.steps
                .iter()
                .map(|s| {
                    json!({
                        "action": s.action,
                        "target": s.target,
                        "value": s.value,
                    })
                })
                .collect(),
        ),
    );
    map
}

#[allow(clippy::too_many_arguments)]
fn mk_op_spec(
    name: &str,
    kind: OpKind,
    description: &str,
    cost_weight: u32,
    idempotent_hint: bool,
    side_effect_hint: SideEffectHint,
    compensation_operation: &str,
    input_schema: Value,
    examples: Vec<(&str, &str)>,
    cacheable: bool,
    untrusted_content: bool,
    approval_gate: Option<&str>,
) -> OperationDescriptor {
    let mut annotations = HashMap::new();
    annotations.insert(
        "gap.cacheable".to_owned(),
        if cacheable { "true" } else { "false" }.to_owned(),
    );
    if untrusted_content {
        annotations.insert("gap.untrustedContent".to_owned(), "true".to_owned());
    }
    if let Some(gate) = approval_gate {
        annotations.insert("gap.requiresApproval".to_owned(), "true".to_owned());
        annotations.insert("gap.approvalGate".to_owned(), gate.to_owned());
    }
    let input_schema_struct = input_schema.as_object().map(json_map_to_prost_struct);
    OperationDescriptor {
        name: name.to_owned(),
        kind: kind as i32,
        description: description.to_owned(),
        side_effect_hint: side_effect_hint as i32,
        idempotent_hint,
        supports_dry_run: kind == OpKind::Mutation,
        compensation_operation: compensation_operation.to_owned(),
        input_schema: input_schema_struct,
        cost_weight,
        annotations,
        examples: examples
            .into_iter()
            .map(|(intent, gapql)| Example {
                intent: intent.to_owned(),
                gapql: gapql.to_owned(),
                negative: false,
            })
            .collect(),
        ..OperationDescriptor::default()
    }
}

fn empty_obj_schema() -> Value {
    json!({
        "type": "object",
        "properties": {},
        "additionalProperties": false
    })
}

fn device_id_prop() -> Value {
    json!({
        "type": "string",
        "minLength": 1,
        "description": "Device serial or IP:port identifier from `devices`."
    })
}

fn approved_prop() -> Value {
    json!({
        "type": "boolean",
        "default": false,
        "description": "Explicit approval flag for FLAG_SECURE or sensitive UI operations when policy allows."
    })
}

fn build_operation_descriptors() -> Vec<OperationDescriptor> {
    let device_only_schema = || {
        json!({
            "type": "object",
            "required": ["deviceId"],
            "properties": { "deviceId": device_id_prop() }
        })
    };
    let device_approved_schema = || {
        json!({
            "type": "object",
            "required": ["deviceId"],
            "properties": {
                "deviceId": device_id_prop(),
                "approved": approved_prop()
            }
        })
    };
    let orientation_enum = json!([
        "auto",
        "independent",
        "portrait",
        "landscape",
        "reverse_portrait",
        "reverse_landscape",
        "0",
        "1",
        "2",
        "3",
        "4",
        "5"
    ]);
    let workflow_action_enum = json!([
        "tap",
        "tapNode",
        "tapLabel",
        "swipe",
        "typeText",
        "pressKey",
        "launchApp",
        "setOrientation",
        "setClipboard",
        "dismissNotification"
    ]);

    vec![
        mk_op_spec(
            "devices",
            OpKind::Query,
            "List known and connected Android devices",
            1,
            true,
            SideEffectHint::SeNone,
            "",
            empty_obj_schema(),
            vec![
                ("list android devices", "{ devices { serial name online batteryPct } }"),
                ("discover device IP and stream codec", "{ devices { serial ip port codec fps secureScreen } }"),
            ],
            false,
            false,
            None,
        ),
        mk_op_spec(
            "deviceHealth",
            OpKind::Query,
            "Inspect Android device battery, thermal, RAM, Wi-Fi, and FLAG_SECURE state",
            1,
            true,
            SideEffectHint::SeNone,
            "",
            device_only_schema(),
            vec![
                ("check device battery and health", "{ deviceHealth(deviceId: \"pixel-demo-01\") { serial batteryPct tempTenthsC freeRamMb secureScreen } }"),
                ("check keyguard lock state", "{ deviceHealth(deviceId: \"pixel-demo-01\") { online keyguardLocked secureScreen wifiRssi } }"),
            ],
            false,
            false,
            None,
        ),
        mk_op_spec(
            "screenTree",
            OpKind::Query,
            "Read latest sanitized accessibility UI hierarchy (sensitive fields masked, blocked on FLAG_SECURE unless allowed)",
            2,
            true,
            SideEffectHint::SeNone,
            "",
            device_approved_schema(),
            vec![
                ("inspect active screen ui nodes", "{ screenTree(deviceId: \"pixel-demo-01\") { packageName secureScreen nodes { id text sensitive masked normBounds } } }"),
                ("read ui tree with approval on secure screen", "{ screenTree(deviceId: \"pixel-demo-01\", approved: true) { seq packageName nodes { id kind text desc clickable editable } } }"),
            ],
            false,
            true,
            None,
        ),
        mk_op_spec(
            "screenTreeDiff",
            OpKind::Query,
            "Compute incremental UI tree diff keyed by node_id against last snapshot (CUA-013)",
            2,
            true,
            SideEffectHint::SeNone,
            "",
            json!({
                "type": "object",
                "required": ["deviceId"],
                "properties": {
                    "deviceId": device_id_prop(),
                    "sinceSeq": { "type": "integer", "description": "Optional base sequence number." },
                    "approved": approved_prop()
                }
            }),
            vec![
                ("diff active android ui tree", "{ screenTreeDiff(deviceId: \"pixel-demo-01\") { baseSeq nextSeq added { id text } updated { id text } removed } }"),
                ("incremental ui delta since seq", "{ screenTreeDiff(deviceId: \"pixel-demo-01\", sinceSeq: 1) { nextSeq added { id text } removed } }"),
            ],
            false,
            true,
            None,
        ),
        mk_op_spec(
            "notifications",
            OpKind::Query,
            "Read recent Android notifications wrapped in <gap:untrusted> Rule-of-Two envelopes",
            1,
            true,
            SideEffectHint::SeNone,
            "",
            device_only_schema(),
            vec![
                ("read android notifications", "{ notifications(deviceId: \"pixel-demo-01\") { notifKey pkg title text taintedPayload } }"),
                ("list dismissible notification keys", "{ notifications(deviceId: \"pixel-demo-01\") { notifKey appName canReply postTime } }"),
            ],
            false,
            true,
            None,
        ),
        mk_op_spec(
            "installedApps",
            OpKind::Query,
            "List installed Android package identifiers",
            1,
            true,
            SideEffectHint::SeNone,
            "",
            device_only_schema(),
            vec![
                ("list installed android apps", "{ installedApps(deviceId: \"pixel-demo-01\") }"),
            ],
            false,
            false,
            None,
        ),
        mk_op_spec(
            "clipboard",
            OpKind::Query,
            "Read Android clipboard text (guarded on FLAG_SECURE)",
            1,
            true,
            SideEffectHint::SeNone,
            "",
            device_approved_schema(),
            vec![
                ("read device clipboard", "{ clipboard(deviceId: \"pixel-demo-01\") }"),
                ("read clipboard with explicit approval", "{ clipboard(deviceId: \"pixel-demo-01\", approved: true) }"),
            ],
            false,
            false,
            None,
        ),
        mk_op_spec(
            "screenshot",
            OpKind::Query,
            "Capture bounded non-cacheable Android screenshot (<=2 MiB) with BLAKE3 digest, validated ArtifactRef, and optional Set-of-Mark overlays (CUA-007, MED-001..003)",
            3,
            true,
            SideEffectHint::SeNone,
            "",
            json!({
                "type": "object",
                "required": ["deviceId"],
                "properties": {
                    "deviceId": device_id_prop(),
                    "approved": approved_prop(),
                    "includeSetOfMark": { "type": "boolean", "default": false, "description": "Overlay Set-of-Mark clickable element bounds." },
                    "inlineBase64": { "type": "boolean", "default": true, "description": "Include base64 bytes inline (set false for zero-blob ArtifactRef mode per MED-002)." }
                }
            }),
            vec![
                ("take android screenshot as ArtifactRef only", "{ screenshot(deviceId: \"pixel-demo-01\", inlineBase64: false, includeSetOfMark: true) { mimeType width height byteLen blake3Digest artifact { artifactId uri mimeType byteSize blake3Digest ttlSecs trustTier } marks { markId nodeId normBounds } } }"),
                ("take plain screenshot with inline base64", "{ screenshot(deviceId: \"pixel-demo-01\") { mimeType width height byteLen base64 artifact { artifactId uri } } }"),
            ],
            false,
            true,
            None,
        ),
        mk_op_spec(
            "agentConfig",
            OpKind::Query,
            "Inspect active GAP v2.2.0, A2A runtime profile, CUA, LMAX fast_path/micro_batch, S1 Decision Router, and S2 LLM configuration (redacted, zero secrets)",
            1,
            true,
            SideEffectHint::SeNone,
            "",
            empty_obj_schema(),
            vec![
                ("inspect agent model config", "{ agentConfig { gapVersion safetyProfile a2aRuntimeProfile fleetIntrospectionEnabled s1Provider s1RouterId usingS1 llmProvider llmModel browserCuaEnabled computerCuaEnabled killSwitchTriggered cuaActionsUsed cuaMaxActions fastPathEnabled microBatchEnabled } }"),
            ],
            false,
            false,
            None,
        ),
        mk_op_spec(
            "cuaStatus",
            OpKind::Query,
            "Inspect GAP v2.2.0 CUA KillSwitch and bounded action counter (CUA-010)",
            1,
            true,
            SideEffectHint::SeNone,
            "",
            empty_obj_schema(),
            vec![
                ("check cua kill switch status", "{ cuaStatus { gapVersion killSwitchTriggered reason actionsUsed maxActions } }"),
            ],
            false,
            false,
            None,
        ),
        mk_op_spec(
            "adbControlPlaneStatus",
            OpKind::Query,
            "Inspect Hybrid Native Rust ADB Control-Plane owner, UDS/TCP status, Dual-Lane counts, Bloom metrics, and active Cedar profile",
            1,
            true,
            SideEffectHint::SeNone,
            "",
            empty_obj_schema(),
            vec![
                ("check native rust adb control plane status", "{ adbControlPlaneStatus { owner mode udsActive tcp5037Bound omniSignedCount externalAdbCount realtimePreemptions bloomChecks cedarProfile policyHookMounted } }"),
            ],
            false,
            false,
            None,
        ),
        mk_op_spec(
            "adbLanes",
            OpKind::Query,
            "Inspect active Native Rust ADB Dual-Lane Priority Scheduler lanes and preemption telemetry",
            1,
            true,
            SideEffectHint::SeNone,
            "",
            empty_obj_schema(),
            vec![
                ("inspect adb priority lanes", "{ adbLanes { laneId kind appId peerPid viaUds priority packetsHandled } }"),
            ],
            false,
            false,
            None,
        ),
        mk_op_spec(
            "adbBloomStats",
            OpKind::Query,
            "Inspect Rotating Bloom Filter anti-replay and prefilter metrics",
            1,
            true,
            SideEffectHint::SeNone,
            "",
            empty_obj_schema(),
            vec![
                ("inspect adb bloom filter metrics", "{ adbBloomStats { checks hits prefilterHits replayRejects rotations generation } }"),
            ],
            false,
            false,
            None,
        ),
        mk_op_spec(
            "applianceStatus",
            OpKind::Query,
            "Inspect a Nexus/Pixel Zero-ADB or Headless Appliance (:5579) health, hardware profile, Google Wallet safety, and Camera2 status",
            1,
            true,
            SideEffectHint::SeNone,
            "",
            json!({
                "type": "object",
                "required": ["host"],
                "properties": {
                    "host": { "type": "string", "description": "Appliance LAN IP or hostname." },
                    "port": { "type": "integer", "description": "Appliance HTTP port (default 5579)." },
                    "token": { "type": "string", "description": "Optional owner Bearer token." }
                }
            }),
            vec![
                ("check zero-adb pixel appliance status", "{ applianceStatus(host: \"192.168.1.196\", port: 5579) { ok privilegeTier marketingName hasRearFingerprint hasUsbCDpAltMode googleWalletSafe recording batteryPct } }"),
            ],
            false,
            false,
            None,
        ),
        mk_op_spec(
            "applianceFiles",
            OpKind::Query,
            "List recorded Camera2 photos and Vlog MP4 files on an Omni-Cute Appliance (:5579) with validated ArtifactRef envelopes (MED-001..003)",
            1,
            true,
            SideEffectHint::SeNone,
            "",
            json!({
                "type": "object",
                "required": ["host"],
                "properties": {
                    "host": { "type": "string", "description": "Appliance LAN IP or hostname." },
                    "port": { "type": "integer", "description": "Appliance HTTP port (default 5579)." },
                    "token": { "type": "string", "description": "Owner Bearer token." }
                }
            }),
            vec![
                ("list recorded vlog files", "{ applianceFiles(host: \"192.168.1.196\", port: 5579, token: \"...\") { name sizeBytes contentType artifact { artifactId uri mimeType byteSize blake3Digest ttlSecs trustTier } } }"),
            ],
            false,
            false,
            None,
        ),
        mk_op_spec(
            "tap",
            OpKind::Mutation,
            "Tap device screen coordinates (x, y)",
            1,
            false,
            SideEffectHint::SeReversible,
            "undoAction",
            json!({
                "type": "object",
                "required": ["deviceId", "x", "y"],
                "properties": {
                    "deviceId": device_id_prop(),
                    "x": { "type": "integer", "minimum": 0, "description": "Horizontal pixel coordinate." },
                    "y": { "type": "integer", "minimum": 0, "description": "Vertical pixel coordinate." },
                    "approved": approved_prop()
                }
            }),
            vec![
                ("tap screen coordinates", "mutation { tap(deviceId: \"pixel-demo-01\", x: 200, y: 400) { ok message auditHash } }"),
                ("tap with explicit approval", "mutation { tap(deviceId: \"pixel-demo-01\", x: 540, y: 1200, approved: true) { ok action auditHash } }"),
            ],
            false,
            false,
            None,
        ),
        mk_op_spec(
            "tapNode",
            OpKind::Mutation,
            "Tap a UI node by nodeId (blocked on sensitive payment/destructive labels unless approved)",
            1,
            false,
            SideEffectHint::SeReversible,
            "undoAction",
            json!({
                "type": "object",
                "required": ["deviceId", "nodeId"],
                "properties": {
                    "deviceId": device_id_prop(),
                    "nodeId": { "type": "integer", "description": "Node ID from `screenTree.nodes[].id`." },
                    "approved": approved_prop()
                }
            }),
            vec![
                ("tap ui button node", "mutation { tapNode(deviceId: \"pixel-demo-01\", nodeId: 1) { ok message auditHash } }"),
                ("tap sensitive node with explicit approval", "mutation { tapNode(deviceId: \"pixel-demo-01\", nodeId: 12, approved: true) { ok message auditHash } }"),
            ],
            false,
            false,
            None,
        ),
        mk_op_spec(
            "tapLabel",
            OpKind::Mutation,
            "Tap a UI node matching visible text or content-desc label (blocked on sensitive payment/destructive labels unless approved)",
            1,
            false,
            SideEffectHint::SeReversible,
            "undoAction",
            json!({
                "type": "object",
                "required": ["deviceId", "label"],
                "properties": {
                    "deviceId": device_id_prop(),
                    "label": { "type": "string", "minLength": 1, "description": "Visible text or content-desc label to tap." },
                    "approved": approved_prop()
                }
            }),
            vec![
                ("tap button by visible label", "mutation { tapLabel(deviceId: \"pixel-demo-01\", label: \"Search\") { ok message auditHash } }"),
            ],
            false,
            false,
            None,
        ),
        mk_op_spec(
            "swipe",
            OpKind::Mutation,
            "Swipe gesture from (x1, y1) to (x2, y2)",
            1,
            false,
            SideEffectHint::SeReversible,
            "undoAction",
            json!({
                "type": "object",
                "required": ["deviceId", "x1", "y1", "x2", "y2"],
                "properties": {
                    "deviceId": device_id_prop(),
                    "x1": { "type": "integer" },
                    "y1": { "type": "integer" },
                    "x2": { "type": "integer" },
                    "y2": { "type": "integer" },
                    "durationMs": { "type": "integer", "minimum": 10, "maximum": 10000, "default": 280 }
                }
            }),
            vec![
                ("scroll down on android screen", "mutation { swipe(deviceId: \"pixel-demo-01\", x1: 500, y1: 1800, x2: 500, y2: 600) { ok message } }"),
                ("slow swipe gesture", "mutation { swipe(deviceId: \"pixel-demo-01\", x1: 100, y1: 1000, x2: 900, y2: 1000, durationMs: 450) { ok message auditHash } }"),
            ],
            false,
            false,
            None,
        ),
        mk_op_spec(
            "typeText",
            OpKind::Mutation,
            "Commit UTF-8 text into focused Android input field",
            1,
            false,
            SideEffectHint::SeReversible,
            "undoAction",
            json!({
                "type": "object",
                "required": ["deviceId", "text"],
                "properties": {
                    "deviceId": device_id_prop(),
                    "text": { "type": "string", "description": "UTF-8 text to input." }
                }
            }),
            vec![
                ("type text on device", "mutation { typeText(deviceId: \"pixel-demo-01\", text: \"hello\") { ok message } }"),
                ("type Vietnamese UTF-8 text", "mutation { typeText(deviceId: \"pixel-demo-01\", text: \"Xin chào!\") { ok message auditHash } }"),
            ],
            false,
            false,
            None,
        ),
        mk_op_spec(
            "typeSecret",
            OpKind::Mutation,
            "Inject an env://<VAR> SecretRef into a sensitive Android field without echoing secret material (CUA-005)",
            1,
            false,
            SideEffectHint::SeReversible,
            "undoAction",
            json!({
                "type": "object",
                "required": ["deviceId", "secretRef"],
                "properties": {
                    "deviceId": device_id_prop(),
                    "nodeId": { "type": "integer", "description": "Optional target password field nodeId." },
                    "secretRef": { "type": "string", "pattern": "^env://[A-Za-z_][A-Za-z0-9_]*$", "description": "Environment variable reference only (raw plaintext forbidden)." },
                    "approved": approved_prop()
                }
            }),
            vec![
                ("type secret reference into password field", "mutation { typeSecret(deviceId: \"pixel-demo-01\", nodeId: 1, secretRef: \"env://MY_SECRET\") { ok message auditHash } }"),
                ("inject env secret with approval", "mutation { typeSecret(deviceId: \"pixel-demo-01\", secretRef: \"env://APP_PASSWORD\", approved: true) { ok message auditHash } }"),
            ],
            false,
            false,
            None,
        ),
        mk_op_spec(
            "pressKey",
            OpKind::Mutation,
            "Press Android hardware/navigation keycode (3=HOME, 4=BACK, 24=VOL_UP, 25=VOL_DOWN, 26=POWER, 66=ENTER, 187=RECENTS)",
            1,
            false,
            SideEffectHint::SeReversible,
            "undoAction",
            json!({
                "type": "object",
                "required": ["deviceId", "keycode"],
                "properties": {
                    "deviceId": device_id_prop(),
                    "keycode": { "type": "integer", "description": "Android KeyEvent code (3=HOME, 4=BACK, 24=VOL_UP, 25=VOL_DOWN, 26=POWER, 66=ENTER, 187=RECENTS)." }
                }
            }),
            vec![
                ("press android back button", "mutation { pressKey(deviceId: \"pixel-demo-01\", keycode: 4) { ok message } }"),
                ("press android home button", "mutation { pressKey(deviceId: \"pixel-demo-01\", keycode: 3) { ok message auditHash } }"),
            ],
            false,
            false,
            None,
        ),
        mk_op_spec(
            "launchApp",
            OpKind::Mutation,
            "Launch an Android application package",
            1,
            true,
            SideEffectHint::SeReversible,
            "undoAction",
            json!({
                "type": "object",
                "required": ["deviceId", "pkg"],
                "properties": {
                    "deviceId": device_id_prop(),
                    "pkg": { "type": "string", "minLength": 1, "description": "Android package name (e.g. `com.android.settings`)." }
                }
            }),
            vec![
                ("launch android settings", "mutation { launchApp(deviceId: \"pixel-demo-01\", pkg: \"com.android.settings\") { ok message } }"),
                ("launch telegram", "mutation { launchApp(deviceId: \"pixel-demo-01\", pkg: \"org.telegram.messenger\") { ok message auditHash } }"),
            ],
            false,
            false,
            None,
        ),
        mk_op_spec(
            "setOrientation",
            OpKind::Mutation,
            "Set Android screen orientation mode (auto|independent|portrait|landscape|reverse_portrait|reverse_landscape or 0..5)",
            1,
            true,
            SideEffectHint::SeReversible,
            "undoAction",
            json!({
                "type": "object",
                "required": ["deviceId", "mode"],
                "properties": {
                    "deviceId": device_id_prop(),
                    "mode": { "type": "string", "enum": orientation_enum, "description": "Orientation mode." }
                }
            }),
            vec![
                ("rotate android screen landscape", "mutation { setOrientation(deviceId: \"pixel-demo-01\", mode: \"landscape\") { ok message } }"),
                ("restore auto rotation", "mutation { setOrientation(deviceId: \"pixel-demo-01\", mode: \"auto\") { ok message auditHash } }"),
            ],
            false,
            false,
            None,
        ),
        mk_op_spec(
            "setClipboard",
            OpKind::Mutation,
            "Set Android clipboard text",
            1,
            true,
            SideEffectHint::SeReversible,
            "undoAction",
            json!({
                "type": "object",
                "required": ["deviceId", "text"],
                "properties": {
                    "deviceId": device_id_prop(),
                    "text": { "type": "string", "description": "Text to copy to Android clipboard." }
                }
            }),
            vec![
                ("set device clipboard", "mutation { setClipboard(deviceId: \"pixel-demo-01\", text: \"copied\") { ok message } }"),
            ],
            false,
            false,
            None,
        ),
        mk_op_spec(
            "dismissNotification",
            OpKind::Mutation,
            "Dismiss an Android notification by notifKey",
            1,
            true,
            SideEffectHint::SeReversible,
            "undoAction",
            json!({
                "type": "object",
                "required": ["deviceId", "notifKey"],
                "properties": {
                    "deviceId": device_id_prop(),
                    "notifKey": { "type": "string", "minLength": 1, "description": "Notification key returned by `notifications`." }
                }
            }),
            vec![
                ("dismiss notification", "mutation { dismissNotification(deviceId: \"pixel-demo-01\", notifKey: \"k1\") { ok message } }"),
            ],
            false,
            false,
            None,
        ),
        mk_op_spec(
            "runWorkflow",
            OpKind::Mutation,
            "Run a multi-step device automation sequence with pre-checks and step receipts",
            3,
            false,
            SideEffectHint::SeReversible,
            "undoAction",
            json!({
                "type": "object",
                "required": ["deviceId", "steps"],
                "properties": {
                    "deviceId": device_id_prop(),
                    "approved": approved_prop(),
                    "steps": {
                        "type": "array",
                        "minItems": 1,
                        "items": {
                            "type": "object",
                            "required": ["action"],
                            "properties": {
                                "action": { "type": "string", "enum": workflow_action_enum },
                                "x": { "type": "integer" },
                                "y": { "type": "integer" },
                                "x2": { "type": "integer" },
                                "y2": { "type": "integer" },
                                "durationMs": { "type": "integer", "minimum": 10, "maximum": 10000 },
                                "nodeId": { "type": "integer" },
                                "label": { "type": "string" },
                                "text": { "type": "string" },
                                "keycode": { "type": "integer" },
                                "pkg": { "type": "string" },
                                "mode": { "type": "string", "enum": orientation_enum },
                                "notifKey": { "type": "string" },
                                "approved": approved_prop()
                            }
                        }
                    }
                }
            }),
            vec![
                ("launch app and press home", "mutation { runWorkflow(deviceId: \"pixel-demo-01\", steps: [{ action: \"launchApp\", pkg: \"com.android.settings\" }, { action: \"pressKey\", keycode: 3 }]) { ok completedSteps totalSteps } }"),
                ("tap label and type text", "mutation { runWorkflow(deviceId: \"pixel-demo-01\", steps: [{ action: \"tapLabel\", label: \"Search\" }, { action: \"typeText\", text: \"wifi\" }]) { ok completedSteps steps { stepIndex action ok message } } }"),
            ],
            false,
            false,
            None,
        ),
        mk_op_spec(
            "runCuaGoal",
            OpKind::Mutation,
            "Delegate a natural-language Android goal to Omni-Cute's Dual-Brain S1/S2 agent (defaults confirmExternalSend: true, pausing before external Send/Gửi taps with a checkpoint containing draftText)",
            5,
            false,
            SideEffectHint::SeReversible,
            "undoAction",
            json!({
                "type": "object",
                "required": ["prompt"],
                "properties": {
                    "deviceId": { "type": "string", "description": "Optional device serial or IP:port (auto-selects online device if omitted)." },
                    "prompt": { "type": "string", "minLength": 1, "description": "Natural-language Vietnamese or English Android task." },
                    "maxSteps": { "type": "integer", "minimum": 1, "maximum": 32, "default": 16, "description": "Max total steps executed in this goal." },
                    "approved": approved_prop(),
                    "confirmExternalSend": { "type": "boolean", "default": true, "description": "Pause before external Send/Gửi triggers and return TASK_STATE_INPUT_REQUIRED with checkpoint." },
                    "forceLlm": { "type": "boolean", "default": false, "description": "Skip deterministic rule parser and invoke S2 LLM planner directly." }
                }
            }),
            vec![
                ("check battery via natural language goal", "mutation { runCuaGoal(prompt: \"Kiểm tra pin\") { taskId state ok summary stepsExecuted plannerMode llmModel s1Router } }"),
                ("draft message and pause before Send", "mutation { runCuaGoal(prompt: \"Mở Telegram nhắn cho Anna nội dung Xin chào rồi gửi\", confirmExternalSend: true) { state ok pausedForConfirmation summary checkpoint { action nodeId target packageName draftText resumeHint } } }"),
            ],
            false,
            false,
            None,
        ),
        mk_op_spec(
            "triggerKillSwitch",
            OpKind::Mutation,
            "Trigger cooperative CUA KillSwitch halting mutations (CUA-010); compensated by resetKillSwitch",
            1,
            true,
            SideEffectHint::SeReversible,
            "resetKillSwitch",
            json!({
                "type": "object",
                "properties": {
                    "reason": { "type": "string", "description": "Optional reason recorded in BLAKE3 audit." }
                }
            }),
            vec![
                ("trigger cua kill switch", "mutation { triggerKillSwitch(reason: \"manual stop\") { killSwitchTriggered reason } }"),
            ],
            false,
            false,
            None,
        ),
        mk_op_spec(
            "resetKillSwitch",
            OpKind::Mutation,
            "Reset cooperative CUA KillSwitch and action counter (CUA-010); compensates triggerKillSwitch",
            1,
            true,
            SideEffectHint::SeReversible,
            "triggerKillSwitch",
            empty_obj_schema(),
            vec![
                ("reset cua kill switch", "mutation { resetKillSwitch { killSwitchTriggered actionsUsed maxActions } }"),
            ],
            false,
            false,
            None,
        ),
        mk_op_spec(
            "compileMacro",
            OpKind::Mutation,
            "Compile recorded non-secret Android actions into a deterministic BLAKE3 macro (CUA-012)",
            1,
            true,
            SideEffectHint::SeReversible,
            "undoAction",
            json!({
                "type": "object",
                "required": ["deviceId", "name"],
                "properties": {
                    "deviceId": device_id_prop(),
                    "name": { "type": "string", "minLength": 1, "description": "Macro identifier name." }
                }
            }),
            vec![
                ("compile android macro", "mutation { compileMacro(deviceId: \"pixel-demo-01\", name: \"login-flow\") { macroId blake3Digest stepCount secretFree } }"),
            ],
            false,
            false,
            None,
        ),
        mk_op_spec(
            "adbPairNative",
            OpKind::Mutation,
            "Pair an Android 11-16 Wireless Debugging device natively via pure-Rust TLS 1.3 + SPAKE2/Ed25519 + AES-128-GCM (zero external adb; pairing code zeroized and never logged)",
            2,
            false,
            SideEffectHint::SeReversible,
            "undoAction",
            json!({
                "type": "object",
                "required": ["address", "pairingCode"],
                "properties": {
                    "address": { "type": "string", "description": "Device Wireless Debugging pairing host:port (e.g. `192.168.1.196:37123`)." },
                    "pairingCode": { "type": "string", "pattern": "^[0-9]{6}$", "description": "6-digit pairing code (zeroized immediately)." },
                    "approved": approved_prop()
                }
            }),
            vec![
                ("pair android wireless debugging natively", "mutation { adbPairNative(address: \"192.168.1.196:37123\", pairingCode: \"123456\") { ok address deviceGuid latencyMs auditHash message } }"),
            ],
            false,
            false,
            None,
        ),
        mk_op_spec(
            "undoAction",
            OpKind::Mutation,
            "Best-effort rollback/compensation for a previous reversible action using its compensationToken (or KEYCODE_BACK on deviceId). Used automatically by GraphProtocol Saga @compensate (FLOW-011).",
            1,
            false,
            SideEffectHint::SeReversible,
            "triggerKillSwitch",
            json!({
                "type": "object",
                "properties": {
                    "compensationToken": { "type": "string", "description": "Optional token returned by a prior reversible mutation." },
                    "deviceId": { "type": "string", "description": "Optional fallback deviceId when no token is provided." }
                }
            }),
            vec![
                ("rollback prior reversible action by token", "mutation { undoAction(compensationToken: \"comp-1\") { ok action message auditHash } }"),
                ("best-effort back rollback on device", "mutation { undoAction(deviceId: \"pixel-demo-01\") { ok action message auditHash } }"),
            ],
            false,
            false,
            None,
        ),
        mk_op_spec(
            "applianceCameraAction",
            OpKind::Mutation,
            "Trigger Camera2 photo, record_start, record_stop, or haptic_locate on a Zero-ADB or Headless Pixel Appliance (:5579)",
            2,
            false,
            SideEffectHint::SeReversible,
            "undoAction",
            json!({
                "type": "object",
                "required": ["host", "action"],
                "properties": {
                    "host": { "type": "string" },
                    "port": { "type": "integer" },
                    "token": { "type": "string" },
                    "action": { "type": "string", "enum": ["photo", "record_start", "record_stop", "haptic_locate"] },
                    "lens": { "type": "string", "enum": ["back", "front", "wide", "tele"] },
                    "width": { "type": "integer" },
                    "height": { "type": "integer" },
                    "fps": { "type": "integer" }
                }
            }),
            vec![
                ("take photo on headless pixel", "mutation { applianceCameraAction(host: \"192.168.1.196\", token: \"...\", action: \"photo\", lens: \"back\") { ok action message auditHash } }"),
            ],
            false,
            false,
            None,
        ),
        mk_op_spec(
            "applianceProvisionHeadless",
            OpKind::Mutation,
            "Apply documented one-time headless provisioning over ADB (adb_allowed_connection_time=0, WRITE_SECURE_SETTINGS, optional PROJECT_MEDIA A10..13, optional Desktop Mode)",
            2,
            false,
            SideEffectHint::SeReversible,
            "undoAction",
            json!({
                "type": "object",
                "required": ["deviceId"],
                "properties": {
                    "deviceId": device_id_prop(),
                    "enableDesktopMode": { "type": "boolean" },
                    "grantProjectMedia": { "type": "boolean" }
                }
            }),
            vec![
                ("provision pixel 3 xl headless over adb", "mutation { applianceProvisionHeadless(deviceId: \"8B2Y0SWD9\", enableDesktopMode: true, grantProjectMedia: true) { ok action message auditHash } }"),
            ],
            false,
            false,
            None,
        ),
        mk_op_spec(
            "adbTakeoverServer",
            OpKind::Mutation,
            "IRREVERSIBLE (ApprovalGate): Explicit operator opt-in graceful handoff taking over loopback :5037 from external Google adb into the Native Rust ADB multiplexer (requires human decideApproval and approved: true)",
            2,
            true,
            SideEffectHint::SeIrreversible,
            "",
            json!({
                "type": "object",
                "required": ["approved"],
                "properties": {
                    "approved": { "type": "boolean", "const": true, "description": "Must be true; also guarded by GAP ApprovalGate (IRREVERSIBLE)." }
                }
            }),
            vec![
                ("take over adb server port 5037 natively", "mutation { adbTakeoverServer(approved: true) { ok previousOwner owner tcp5037Bound udsActive auditHash message } }"),
            ],
            false,
            false,
            Some("IRREVERSIBLE"),
        ),
    ]
}
