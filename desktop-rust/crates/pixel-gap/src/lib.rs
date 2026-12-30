//! Embedded Graph Agent Protocol (`GAP`) gateway, Android device NGC connector,
//! Cedar + BLAKE3 safety guard, and Vietnamese/English A2A agent for Omni-Cute.

pub mod a2a_agent;
pub mod adb_control;
pub mod bridge;
pub mod connector;
pub mod cua;
pub mod fleet;
pub mod live_adb;
pub mod llm;
pub mod policy;
pub mod runtime;
pub mod s1_bridge;

pub use a2a_agent::{
    A2aPromptResult, A2aStepReport, CuaGoalCheckpoint, CuaGoalOptions, OmniCuteA2aAgent,
};
pub use adb_control::{
    AdbBloomSnapshot, AdbControlPlaneHandle, AdbControlPlaneSnapshot, AdbLaneSnapshot,
    AdbPairOutcome, AdbTakeoverOutcome, owner_contract_str,
};
pub use bridge::{
    ActionOutcome, BridgeAction, BridgeError, BridgeResult, DeviceBridge, DeviceSnapshot,
    MockDeviceBridge, OrientationMode, ScreenshotData, SecureUiTree, SetOfMarkEntry,
    SharedDeviceBridge, TaintedNotification, UiNodeInfo, UiTreeDiff, compute_ui_tree_diff,
    escape_untrusted_tags, wrap_untrusted_text,
};
pub use connector::{AgentConfigSnapshot, OMNI_CUTE_SCHEMA_SDL, OmniCuteDeviceConnector};
pub use cua::{
    AdbDoctorContext, CompiledAndroidMacro, CuaMacroStep, CuaSessionControl, CuaStatusSnapshot,
    DEFAULT_CUA_MAX_ACTIONS, DEFAULT_CUA_SCREENSHOT_BYTES, GAP_PROTOCOL_VERSION,
    GapBrowserCuaConfig, GapComputerCuaConfig, GapDoctorCheck, GapDoctorReport,
    GapPendingApproval, compile_android_macro, detect_m20_adb_violation,
    extract_all_pending_approvals, looks_like_graphql_document, resolve_secret_ref,
    run_gap_doctor, run_gap_doctor_with_adb,
};
pub use fleet::OmniCuteFleetRuntimeProvider;
pub use live_adb::LiveAdbDeviceBridge;
pub use llm::{
    GapLlmConfig, LLM_PROVIDER_PRESETS, LlmClient, LlmHealthCheck, LlmPlanOutput, LlmPlannedAction,
    LlmProviderPreset, LlmWireProtocol, build_llm_http_client, canonical_provider_id,
    extract_assistant_text, parse_llm_plan_output,
};
pub use policy::{
    AuditRecord, GapAdbPolicyHook, GapSafetyProfile, GuardDecision, GuardDenial,
    SENSITIVE_UI_KEYWORDS, SensitiveActionGuard, audit_genesis_hash, detect_sensitive_ui_label,
    verify_audit_chain,
};
pub use runtime::{
    GapAgentConfig, GapAgentRuntime, GapAgentStatus, GapRouterConfig, RuntimeError,
    default_gap_peer_uds_path, serve_connector_io, serve_connector_stdio,
    serve_connector_stdio_with_brains, validate_gap_config,
};
pub use s1_bridge::{
    OllamaS1Bridge, S1_PROVIDER_PRESETS, S1HealthCheck, S1ProviderPreset,
    canonical_s1_provider_id, resolve_s1_api_key, test_s1_connection, test_s1_connection_blocking,
};
