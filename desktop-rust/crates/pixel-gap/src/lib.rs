//! Embedded Graph Agent Protocol (`GAP`) gateway, Android device NGC connector,
//! Cedar + BLAKE3 safety guard, and Vietnamese/English A2A agent for Omni-Cute.

pub mod a2a_agent;
pub mod bridge;
pub mod connector;
pub mod policy;
pub mod runtime;

pub use a2a_agent::{A2aPromptResult, A2aStepReport, OmniCuteA2aAgent};
pub use bridge::{
    ActionOutcome, BridgeAction, BridgeError, BridgeResult, DeviceBridge, DeviceSnapshot,
    MockDeviceBridge, OrientationMode, ScreenshotData, SecureUiTree, SharedDeviceBridge,
    TaintedNotification, UiNodeInfo, escape_untrusted_tags, wrap_untrusted_text,
};
pub use connector::{OMNI_CUTE_SCHEMA_SDL, OmniCuteDeviceConnector};
pub use policy::{
    AuditRecord, GapSafetyProfile, GuardDecision, GuardDenial, SENSITIVE_UI_KEYWORDS,
    SensitiveActionGuard, audit_genesis_hash, detect_sensitive_ui_label, verify_audit_chain,
};
pub use runtime::{
    GapAgentConfig, GapAgentRuntime, GapAgentStatus, GapRouterConfig, RuntimeError,
    validate_gap_config,
};
