//! Embedded Graph Agent Protocol (`GAP`) gateway, Android device NGC connector,
//! Cedar + BLAKE3 safety guard, and Vietnamese/English A2A agent for Omni-Cute.

pub mod a2a_agent;
pub mod bridge;
pub mod connector;
pub mod live_adb;
pub mod llm;
pub mod policy;
pub mod runtime;
pub mod s1_bridge;

pub use a2a_agent::{A2aPromptResult, A2aStepReport, OmniCuteA2aAgent};
pub use bridge::{
    ActionOutcome, BridgeAction, BridgeError, BridgeResult, DeviceBridge, DeviceSnapshot,
    MockDeviceBridge, OrientationMode, ScreenshotData, SecureUiTree, SharedDeviceBridge,
    TaintedNotification, UiNodeInfo, escape_untrusted_tags, wrap_untrusted_text,
};
pub use connector::{AgentConfigSnapshot, OMNI_CUTE_SCHEMA_SDL, OmniCuteDeviceConnector};
pub use live_adb::LiveAdbDeviceBridge;
pub use llm::{
    GapLlmConfig, LLM_PROVIDER_PRESETS, LlmClient, LlmHealthCheck, LlmPlanOutput, LlmPlannedAction,
    LlmProviderPreset, LlmWireProtocol, build_llm_http_client, canonical_provider_id,
    extract_assistant_text, parse_llm_plan_output,
};
pub use policy::{
    AuditRecord, GapSafetyProfile, GuardDecision, GuardDenial, SENSITIVE_UI_KEYWORDS,
    SensitiveActionGuard, audit_genesis_hash, detect_sensitive_ui_label, verify_audit_chain,
};
pub use runtime::{
    GapAgentConfig, GapAgentRuntime, GapAgentStatus, GapRouterConfig, RuntimeError,
    validate_gap_config,
};
pub use s1_bridge::{
    OllamaS1Bridge, S1_PROVIDER_PRESETS, S1HealthCheck, S1ProviderPreset,
    canonical_s1_provider_id, resolve_s1_api_key, test_s1_connection, test_s1_connection_blocking,
};
