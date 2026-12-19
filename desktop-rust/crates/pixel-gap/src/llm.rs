use std::fmt;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::Bytes;
use gap_net::{HttpClient, HttpRequest, PqcTlsMode, TlsClientConfig, default_alpn_protocols};
use gap_sec::egress::{EgressPolicy, Scheme, parse_target_url};
use http::header::CONTENT_TYPE;
use rustls::RootCertStore;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Wire protocol family used to communicate with a System-2 LLM provider or gateway.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LlmWireProtocol {
    OpenAi,
    Anthropic,
    Ollama,
    Gemini,
}

impl LlmWireProtocol {
    /// Canonical lowercase label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::Anthropic => "anthropic",
            Self::Ollama => "ollama",
            Self::Gemini => "gemini",
        }
    }
}

/// Metadata preset describing a well-known local or cloud LLM provider / gateway.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LlmProviderPreset {
    pub id: &'static str,
    pub label: &'static str,
    pub protocol: LlmWireProtocol,
    pub default_endpoint: &'static str,
    pub default_model: &'static str,
    pub default_api_key_env: &'static str,
    pub requires_api_key: bool,
    pub is_openrouter: bool,
}

const PRESET_DISABLED: LlmProviderPreset = LlmProviderPreset {
    id: "disabled",
    label: "Off (Rule-only)",
    protocol: LlmWireProtocol::OpenAi,
    default_endpoint: "",
    default_model: "",
    default_api_key_env: "",
    requires_api_key: false,
    is_openrouter: false,
};

/// Catalog of all built-in System-2 LLM provider presets (Local + Gateways + Cloud).
pub const LLM_PROVIDER_PRESETS: &[LlmProviderPreset] = &[
    PRESET_DISABLED,
    LlmProviderPreset {
        id: "ollama_local",
        label: "Ollama (Local)",
        protocol: LlmWireProtocol::Ollama,
        default_endpoint: "http://127.0.0.1:11434",
        default_model: "qwen2.5:7b",
        default_api_key_env: "",
        requires_api_key: false,
        is_openrouter: false,
    },
    LlmProviderPreset {
        id: "ollama_cloud",
        label: "Ollama (Cloud)",
        protocol: LlmWireProtocol::Ollama,
        default_endpoint: "https://ollama.com",
        default_model: "kimi-k2.5:cloud",
        default_api_key_env: "OLLAMA_API_KEY",
        requires_api_key: true,
        is_openrouter: false,
    },
    LlmProviderPreset {
        id: "litellm",
        label: "LiteLLM Gateway",
        protocol: LlmWireProtocol::OpenAi,
        default_endpoint: "http://127.0.0.1:4000/v1",
        default_model: "gpt-4o-mini",
        default_api_key_env: "LITELLM_API_KEY",
        requires_api_key: false,
        is_openrouter: false,
    },
    LlmProviderPreset {
        id: "openrouter",
        label: "OpenRouter",
        protocol: LlmWireProtocol::OpenAi,
        default_endpoint: "https://openrouter.ai/api/v1",
        default_model: "anthropic/claude-3.5-sonnet",
        default_api_key_env: "OPENROUTER_API_KEY",
        requires_api_key: true,
        is_openrouter: true,
    },
    LlmProviderPreset {
        id: "9router",
        label: "9Router Gateway",
        protocol: LlmWireProtocol::OpenAi,
        default_endpoint: "http://127.0.0.1:20128/v1",
        default_model: "gpt-4o-mini",
        default_api_key_env: "NINEROUTER_API_KEY",
        requires_api_key: false,
        is_openrouter: false,
    },
    LlmProviderPreset {
        id: "openai",
        label: "OpenAI / Compatible",
        protocol: LlmWireProtocol::OpenAi,
        default_endpoint: "https://api.openai.com/v1",
        default_model: "gpt-4o-mini",
        default_api_key_env: "OPENAI_API_KEY",
        requires_api_key: true,
        is_openrouter: false,
    },
    LlmProviderPreset {
        id: "anthropic",
        label: "Anthropic (Claude)",
        protocol: LlmWireProtocol::Anthropic,
        default_endpoint: "https://api.anthropic.com",
        default_model: "claude-sonnet-4-20250514",
        default_api_key_env: "ANTHROPIC_API_KEY",
        requires_api_key: true,
        is_openrouter: false,
    },
    LlmProviderPreset {
        id: "gemini",
        label: "Google Gemini",
        protocol: LlmWireProtocol::Gemini,
        default_endpoint: "https://generativelanguage.googleapis.com",
        default_model: "gemini-2.5-flash",
        default_api_key_env: "GEMINI_API_KEY",
        requires_api_key: true,
        is_openrouter: false,
    },
];

impl LlmProviderPreset {
    /// Looks up a preset by canonical ID or common alias (`llmlite`, `9routers`, `ollama`, `claude`, etc.).
    #[must_use]
    pub fn for_id(raw: &str) -> &'static Self {
        let norm = canonical_provider_id(raw);
        LLM_PROVIDER_PRESETS
            .iter()
            .find(|p| p.id == norm)
            .unwrap_or(&PRESET_DISABLED)
    }
}

/// Normalizes provider IDs and common spelling aliases to canonical preset IDs.
#[must_use]
pub fn canonical_provider_id(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "" | "disabled" | "off" | "none" => "disabled",
        "ollama_local" | "ollama-local" | "ollama" | "local" => "ollama_local",
        "ollama_cloud" | "ollama-cloud" => "ollama_cloud",
        "litellm" | "lite-llm" | "llmlite" | "lite_llm" => "litellm",
        "openrouter" | "open-router" | "open_router" => "openrouter",
        "9router" | "9routers" | "nine_router" | "nine-router" | "9-router" => "9router",
        "openai" | "openai_compatible" | "openai-compatible" | "openai_compat" | "vllm"
        | "lmstudio" | "lm-studio" | "llamacpp" | "llama.cpp" => "openai",
        "anthropic" | "claude" => "anthropic",
        "gemini" | "google" | "google_gemini" | "google-gemini" => "gemini",
        _ => "openai",
    }
}

/// System-2 LLM Planner configuration attached to [`crate::GapAgentConfig`].
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GapLlmConfig {
    pub provider: String,
    pub endpoint: Option<String>,
    pub model: Option<String>,
    pub api_key_env: Option<String>,
    #[serde(skip_serializing)]
    pub api_key: Option<String>,
    pub timeout_ms: u64,
    pub max_steps: usize,
}

impl Default for GapLlmConfig {
    fn default() -> Self {
        Self {
            provider: "disabled".to_owned(),
            endpoint: None,
            model: None,
            api_key_env: None,
            api_key: None,
            timeout_ms: 25_000,
            max_steps: 6,
        }
    }
}

impl fmt::Debug for GapLlmConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GapLlmConfig")
            .field("provider", &self.provider)
            .field("endpoint", &self.endpoint)
            .field("model", &self.model)
            .field("api_key_env", &self.api_key_env)
            .field(
                "has_api_key",
                &self.api_key.as_ref().is_some_and(|k| !k.trim().is_empty()),
            )
            .field("timeout_ms", &self.timeout_ms)
            .field("max_steps", &self.max_steps)
            .finish()
    }
}

impl GapLlmConfig {
    /// Returns the canonical preset ID for `self.provider`.
    #[must_use]
    pub fn effective_provider_id(&self) -> &'static str {
        let trimmed = self.provider.trim();
        if trimmed.is_empty() {
            "disabled"
        } else {
            canonical_provider_id(trimmed)
        }
    }

    /// Returns whether LLM planning is enabled (`provider != "disabled"`).
    #[must_use]
    pub fn is_enabled(&self) -> bool {
        self.effective_provider_id() != "disabled"
    }

    /// Returns the resolved preset entry.
    #[must_use]
    pub fn preset(&self) -> &'static LlmProviderPreset {
        LlmProviderPreset::for_id(self.effective_provider_id())
    }

    /// Returns the wire protocol for this provider.
    #[must_use]
    pub fn effective_protocol(&self) -> LlmWireProtocol {
        self.preset().protocol
    }

    /// Returns the effective base endpoint URL without trailing slash.
    #[must_use]
    pub fn effective_endpoint(&self) -> String {
        let preset = self.preset();
        let chosen = self
            .endpoint
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(preset.default_endpoint);
        chosen.trim_end_matches('/').to_owned()
    }

    /// Returns the effective model identifier.
    #[must_use]
    pub fn effective_model(&self) -> String {
        let preset = self.preset();
        self.model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(preset.default_model)
            .to_owned()
    }

    /// Returns clamped per-request HTTP timeout.
    #[must_use]
    pub fn effective_timeout(&self) -> Duration {
        Duration::from_millis(self.timeout_ms.clamp(2_000, 120_000))
    }

    /// Returns clamped max action steps accepted from a single LLM response (`1..=12`).
    #[must_use]
    pub fn effective_max_steps(&self) -> usize {
        self.max_steps.clamp(1, 12)
    }

    /// Resolves the runtime API key without serializing or logging secrets.
    #[must_use]
    pub fn resolve_api_key(&self) -> Option<String> {
        if let Some(ref direct) = self.api_key {
            let trimmed = direct.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_owned());
            }
        }
        if let Ok(env_direct) = std::env::var("OMNI_CUTE_LLM_API_KEY") {
            let trimmed = env_direct.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_owned());
            }
        }
        if let Some(ref var_name) = self.api_key_env {
            let name = var_name.trim();
            if !name.is_empty()
                && let Ok(val) = std::env::var(name)
            {
                let trimmed = val.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_owned());
                }
            }
        }
        let default_env = self.preset().default_api_key_env;
        if !default_env.is_empty()
            && let Ok(val) = std::env::var(default_env)
        {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_owned());
            }
        }
        None
    }

    /// Builds the normalized full chat/generation HTTP endpoint URL for this provider.
    pub fn chat_endpoint_url(&self) -> Result<String, String> {
        let base = self.effective_endpoint();
        if base.is_empty() {
            return Err("LLM provider is disabled or endpoint is empty".to_owned());
        }
        if !base.starts_with("http://") && !base.starts_with("https://") {
            return Err(format!(
                "invalid LLM endpoint URL `{base}` (expected http:// or https://)"
            ));
        }

        let lower = base.to_ascii_lowercase();
        let full = match self.effective_protocol() {
            LlmWireProtocol::OpenAi => {
                if lower.ends_with("/chat/completions") {
                    base
                } else if lower.ends_with("/v1")
                    || lower.ends_with("/v2")
                    || lower.ends_with("/v1beta")
                    || lower.ends_with("/openai")
                    || lower.ends_with("/v4")
                {
                    format!("{base}/chat/completions")
                } else {
                    format!("{base}/v1/chat/completions")
                }
            }
            LlmWireProtocol::Anthropic => {
                if lower.ends_with("/messages") {
                    base
                } else if lower.ends_with("/v1") {
                    format!("{base}/messages")
                } else {
                    format!("{base}/v1/messages")
                }
            }
            LlmWireProtocol::Ollama => {
                if lower.ends_with("/api/chat") {
                    base
                } else if lower.ends_with("/api") {
                    format!("{base}/chat")
                } else {
                    format!("{base}/api/chat")
                }
            }
            LlmWireProtocol::Gemini => {
                if lower.ends_with(":generatecontent") {
                    base
                } else {
                    let raw_model = self.effective_model();
                    let clean_model = raw_model.strip_prefix("models/").unwrap_or(&raw_model);
                    if lower.ends_with("/v1beta") || lower.ends_with("/v1") {
                        format!("{base}/models/{clean_model}:generateContent")
                    } else {
                        format!("{base}/v1beta/models/{clean_model}:generateContent")
                    }
                }
            }
        };
        Ok(full)
    }
}

/// Structured Android automation step parsed from an LLM response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum LlmPlannedAction {
    ListDevices,
    CheckHealth,
    ReadNotifications,
    ReadScreenTree,
    Screenshot,
    ReadClipboard,
    InstalledApps,
    LaunchApp { pkg: String },
    TapLabel { label: String },
    TapNodeId { node_id: i32 },
    TapCoords { x: i32, y: i32 },
    TypeText { text: String },
    TypeSecret {
        node_id: Option<i32>,
        secret_ref: String,
    },
    SetOrientation { mode: String },
    SetClipboard { text: String },
    PressKey { keycode: i32 },
    Swipe { direction: String },
    DismissNotification { notif_key: String },
    Wait { ms: u64 },
}

/// Parsed System-2 LLM planning response combining human explanation + ordered device actions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmPlanOutput {
    #[serde(default)]
    pub done: Option<bool>,
    pub reply: String,
    pub steps: Vec<LlmPlannedAction>,
}

/// Connection/inference diagnostic result for [`LlmClient::test_connection`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmHealthCheck {
    pub ok: bool,
    pub provider: String,
    pub protocol: LlmWireProtocol,
    pub endpoint: String,
    pub model: String,
    pub latency_ms: u64,
    pub reply_preview: String,
}

#[derive(Debug, Deserialize)]
struct RawLlmPlan {
    #[serde(default)]
    done: Option<bool>,
    #[serde(default)]
    reply: Option<String>,
    #[serde(default)]
    summary: Option<String>,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    steps: Vec<RawLlmStep>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawLlmStep {
    action: String,
    #[serde(default)]
    pkg: Option<String>,
    #[serde(default)]
    package: Option<String>,
    #[serde(default)]
    app: Option<String>,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    target: Option<String>,
    #[serde(default, alias = "node_id")]
    node_id: Option<i32>,
    #[serde(default)]
    x: Option<i32>,
    #[serde(default)]
    y: Option<i32>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    keycode: Option<i32>,
    #[serde(default)]
    key: Option<String>,
    #[serde(default)]
    direction: Option<String>,
    #[serde(default, alias = "notif_key")]
    notif_key: Option<String>,
    #[serde(default, alias = "secret_ref")]
    secret_ref: Option<String>,
    #[serde(default, alias = "duration_ms")]
    ms: Option<u64>,
}

impl RawLlmStep {
    fn first_non_empty(opts: &[Option<&str>]) -> Option<String> {
        opts.iter()
            .flatten()
            .map(|s| s.trim())
            .find(|s| !s.is_empty())
            .map(ToOwned::to_owned)
    }

    fn into_planned_action(self) -> Option<LlmPlannedAction> {
        let act = self.action.trim().to_ascii_lowercase().replace('-', "_");
        match act.as_str() {
            "list_devices" | "listdevices" | "devices" => Some(LlmPlannedAction::ListDevices),
            "check_health" | "checkhealth" | "device_health" | "devicehealth" | "health"
            | "battery" => Some(LlmPlannedAction::CheckHealth),
            "read_notifications" | "readnotifications" | "notifications" | "get_notifications" => {
                Some(LlmPlannedAction::ReadNotifications)
            }
            "read_screen_tree" | "readscreentree" | "screen_tree" | "screentree" | "ui_tree" => {
                Some(LlmPlannedAction::ReadScreenTree)
            }
            "screenshot" | "capture_screen" => Some(LlmPlannedAction::Screenshot),
            "read_clipboard" | "readclipboard" | "clipboard" | "get_clipboard" => {
                Some(LlmPlannedAction::ReadClipboard)
            }
            "installed_apps" | "installedapps" | "list_apps" => {
                Some(LlmPlannedAction::InstalledApps)
            }
            "launch_app" | "launchapp" | "open_app" | "open" => {
                let pkg = Self::first_non_empty(&[
                    self.pkg.as_deref(),
                    self.package.as_deref(),
                    self.app.as_deref(),
                    self.target.as_deref(),
                ])?;
                Some(LlmPlannedAction::LaunchApp { pkg })
            }
            "tap_node" | "tapnode" => {
                if let Some(id) = self.node_id {
                    Some(LlmPlannedAction::TapNodeId { node_id: id })
                } else {
                    let label = Self::first_non_empty(&[
                        self.label.as_deref(),
                        self.target.as_deref(),
                        self.text.as_deref(),
                    ])?;
                    Some(LlmPlannedAction::TapLabel { label })
                }
            }
            "tap_label" | "taplabel" | "click_label" => {
                let label = Self::first_non_empty(&[
                    self.label.as_deref(),
                    self.target.as_deref(),
                    self.text.as_deref(),
                ])?;
                Some(LlmPlannedAction::TapLabel { label })
            }
            "tap_coords" | "tapcoords" => Some(LlmPlannedAction::TapCoords {
                x: self.x?,
                y: self.y?,
            }),
            "tap" | "click" => {
                if let Some(id) = self.node_id {
                    Some(LlmPlannedAction::TapNodeId { node_id: id })
                } else if let (Some(x), Some(y)) = (self.x, self.y) {
                    Some(LlmPlannedAction::TapCoords { x, y })
                } else {
                    let label = Self::first_non_empty(&[
                        self.label.as_deref(),
                        self.target.as_deref(),
                        self.text.as_deref(),
                    ])?;
                    Some(LlmPlannedAction::TapLabel { label })
                }
            }
            "type_text" | "typetext" | "input_text" | "type" => {
                let text = Self::first_non_empty(&[self.text.as_deref(), self.target.as_deref()])?;
                Some(LlmPlannedAction::TypeText { text })
            }
            "type_secret" | "typesecret" => {
                let secret_ref = Self::first_non_empty(&[
                    self.secret_ref.as_deref(),
                    self.target.as_deref(),
                ])?;
                Some(LlmPlannedAction::TypeSecret {
                    node_id: self.node_id,
                    secret_ref,
                })
            }
            "set_orientation" | "setorientation" | "rotate" => {
                let mode = Self::first_non_empty(&[self.mode.as_deref(), self.target.as_deref()])?;
                Some(LlmPlannedAction::SetOrientation { mode })
            }
            "set_clipboard" | "setclipboard" => {
                let text = Self::first_non_empty(&[self.text.as_deref(), self.target.as_deref()])?;
                Some(LlmPlannedAction::SetClipboard { text })
            }
            "press_key" | "presskey" | "key" => {
                if let Some(kc) = self.keycode {
                    return Some(LlmPlannedAction::PressKey { keycode: kc });
                }
                let raw_key =
                    Self::first_non_empty(&[self.key.as_deref(), self.target.as_deref()])?;
                let kc = if let Ok(num) = raw_key.parse::<i32>() {
                    num
                } else {
                    match raw_key.to_ascii_lowercase().as_str() {
                        "home" => 3,
                        "back" => 4,
                        "power" => 26,
                        "enter" => 66,
                        "volume_up" | "vol_up" => 24,
                        "volume_down" | "vol_down" => 25,
                        "recents" | "overview" | "app_switch" => 187,
                        _ => return None,
                    }
                };
                Some(LlmPlannedAction::PressKey { keycode: kc })
            }
            "swipe" => {
                let direction =
                    Self::first_non_empty(&[self.direction.as_deref(), self.target.as_deref()])?;
                Some(LlmPlannedAction::Swipe { direction })
            }
            "dismiss_notification" | "dismissnotification" => {
                let notif_key = Self::first_non_empty(&[
                    self.notif_key.as_deref(),
                    self.key.as_deref(),
                    self.target.as_deref(),
                ])?;
                Some(LlmPlannedAction::DismissNotification { notif_key })
            }
            "wait" | "sleep" | "delay" => Some(LlmPlannedAction::Wait {
                ms: self.ms.unwrap_or(800).clamp(100, 5_000),
            }),
            _ => None,
        }
    }
}

/// Outbound async LLM HTTP client backed by `gap_net::HttpClient` (`EgressGuard` + `rustls` PQC).
#[derive(Debug, Clone, Default)]
pub struct LlmClient;

impl LlmClient {
    /// Sends the planning prompt to the configured LLM provider/gateway and parses [`LlmPlanOutput`].
    pub async fn complete_plan(
        &self,
        cfg: &GapLlmConfig,
        system_prompt: &str,
        user_prompt: &str,
    ) -> Result<LlmPlanOutput, String> {
        let req = build_provider_request(cfg, system_prompt, user_prompt)?;
        let url = req.url.clone();
        let client = build_llm_http_client(&url, cfg.effective_timeout())?;
        let resp = client
            .send(req)
            .await
            .map_err(|e| format!("LLM HTTP error ({}): {e}", cfg.effective_provider_id()))?;
        let status = resp.status.as_u16();
        let body_str = String::from_utf8_lossy(&resp.body).into_owned();
        if !(200..300).contains(&status) {
            let preview: String = body_str.chars().take(400).collect();
            return Err(format!(
                "LLM provider `{}` returned HTTP {status}: {preview}",
                cfg.effective_provider_id()
            ));
        }
        let content = extract_assistant_text(cfg.effective_protocol(), &body_str)?;
        parse_llm_plan_output(&content, cfg.effective_max_steps())
    }

    /// Runs a lightweight round-trip connectivity & authentication probe against the configured LLM.
    pub async fn test_connection(&self, cfg: &GapLlmConfig) -> Result<LlmHealthCheck, String> {
        let provider = cfg.effective_provider_id().to_owned();
        let protocol = cfg.effective_protocol();
        let endpoint = cfg.chat_endpoint_url()?;
        let model = cfg.effective_model();
        let started = Instant::now();
        let out = self
            .complete_plan(
                cfg,
                "You are an Android automation connectivity probe. Respond with compact JSON: {\"reply\":\"ready\",\"steps\":[]}.",
                "Confirm readiness with JSON {\"reply\":\"ready\",\"steps\":[]}.",
            )
            .await?;
        let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        Ok(LlmHealthCheck {
            ok: true,
            provider,
            protocol,
            endpoint,
            model,
            latency_ms,
            reply_preview: out.reply.chars().take(180).collect(),
        })
    }

    /// Blocking wrapper around [`Self::test_connection`] for synchronous UI/CLI callers.
    pub fn test_connection_blocking(&self, cfg: &GapLlmConfig) -> Result<LlmHealthCheck, String> {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("Tokio runtime init failed: {e}"))?;
        rt.block_on(self.test_connection(cfg))
    }
}

/// Builds an outbound `gap_net::HttpRequest` tailored to the selected provider/protocol.
pub fn build_provider_request(
    cfg: &GapLlmConfig,
    system_prompt: &str,
    user_prompt: &str,
) -> Result<HttpRequest, String> {
    if !cfg.is_enabled() {
        return Err("LLM planner is disabled (`provider = disabled`)".to_owned());
    }
    let preset = cfg.preset();
    let url = cfg.chat_endpoint_url()?;
    let model = cfg.effective_model();
    let api_key = cfg.resolve_api_key();

    if preset.requires_api_key && api_key.is_none() {
        let env_hint = cfg
            .api_key_env
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(preset.default_api_key_env);
        return Err(format!(
            "Thiếu API key cho provider `{}` — đặt env `{}` hoặc nhập API Key trong bảng GAP",
            preset.id, env_hint
        ));
    }

    let body_json = match cfg.effective_protocol() {
        LlmWireProtocol::OpenAi => json!({
            "model": model,
            "temperature": 0.1,
            "messages": [
                { "role": "system", "content": system_prompt },
                { "role": "user", "content": user_prompt }
            ]
        }),
        LlmWireProtocol::Anthropic => json!({
            "model": model,
            "max_tokens": 1024,
            "temperature": 0.1,
            "system": system_prompt,
            "messages": [
                { "role": "user", "content": user_prompt }
            ]
        }),
        LlmWireProtocol::Ollama => json!({
            "model": model,
            "stream": false,
            "format": "json",
            "options": { "temperature": 0.1 },
            "messages": [
                { "role": "system", "content": system_prompt },
                { "role": "user", "content": user_prompt }
            ]
        }),
        LlmWireProtocol::Gemini => json!({
            "systemInstruction": {
                "parts": [{ "text": system_prompt }]
            },
            "contents": [{
                "role": "user",
                "parts": [{ "text": user_prompt }]
            }],
            "generationConfig": {
                "temperature": 0.1,
                "responseMimeType": "application/json"
            }
        }),
    };

    let payload = serde_json::to_vec(&body_json)
        .map_err(|e| format!("failed to serialize LLM request JSON: {e}"))?;
    let mut req = HttpRequest::post(url, Bytes::from(payload))
        .with_timeout(cfg.effective_timeout())
        .with_max_redirects(0)
        .with_header(
            CONTENT_TYPE,
            http::HeaderValue::from_static("application/json"),
        );

    match cfg.effective_protocol() {
        LlmWireProtocol::OpenAi | LlmWireProtocol::Ollama => {
            if let Some(ref key) = api_key {
                req = req
                    .with_bearer_token(key)
                    .map_err(|e| format!("invalid Bearer token: {e}"))?;
            }
            if preset.is_openrouter {
                req = req
                    .with_header_str("HTTP-Referer", "https://github.com/vnknowledge2014/omni-cute")
                    .and_then(|r| r.with_header_str("X-Title", "Omni-Cute GAP"))
                    .map_err(|e| format!("invalid OpenRouter header: {e}"))?;
            }
        }
        LlmWireProtocol::Anthropic => {
            if let Some(ref key) = api_key {
                req = req
                    .with_header_str("x-api-key", key)
                    .map_err(|e| format!("invalid Anthropic API key header: {e}"))?;
            }
            req = req
                .with_header_str("anthropic-version", "2023-06-01")
                .map_err(|e| format!("invalid anthropic-version header: {e}"))?;
        }
        LlmWireProtocol::Gemini => {
            if let Some(ref key) = api_key {
                req = req
                    .with_header_str("x-goog-api-key", key)
                    .map_err(|e| format!("invalid Gemini API key header: {e}"))?;
            }
        }
    }

    Ok(req)
}

fn is_rfc1918_or_ula(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, _, _] = v4.octets();
            a == 10 || (a == 172 && (16..=31).contains(&b)) || (a == 192 && b == 168)
        }
        IpAddr::V6(v6) => (v6.segments()[0] & 0xfe00) == 0xfc00,
    }
}

/// Builds an `EgressGuard`-pinned [`HttpClient`] with WebPKI roots + safe local/LAN allowances.
pub fn build_llm_http_client(target_url: &str, timeout: Duration) -> Result<HttpClient, String> {
    let parsed =
        parse_target_url(target_url).map_err(|e| format!("URL egress validation failed: {e}"))?;

    let mut extra_rules = Vec::new();
    if let Some(ip) = parsed.literal_ip
        && is_rfc1918_or_ula(ip)
    {
        let cidr = match ip {
            IpAddr::V4(v4) => format!("{v4}/32"),
            IpAddr::V6(v6) => format!("{v6}/128"),
        };
        extra_rules.push(cidr);
    }

    let allow_insecure = parsed.scheme == Scheme::Http;
    let policy = EgressPolicy::for_branch(target_url, allow_insecure, extra_rules)
        .map_err(|e| format!("egress policy build failed: {e}"))?;

    let mut roots = RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let tls = TlsClientConfig::from_root_store_with_pqc(
        Arc::new(roots),
        None,
        default_alpn_protocols(),
        None,
        PqcTlsMode::HybridPreferred,
    )
    .map_err(|e| format!("TLS root store initialization failed: {e}"))?;

    Ok(HttpClient::new(policy)
        .with_tls(tls)
        .with_timeout(timeout)
        .with_max_redirects(0))
}

/// Extracts the assistant message text payload across OpenAI / Anthropic / Ollama / Gemini formats.
pub fn extract_assistant_text(protocol: LlmWireProtocol, body_str: &str) -> Result<String, String> {
    let v: Value =
        serde_json::from_str(body_str).map_err(|e| format!("invalid LLM JSON response: {e}"))?;
    let text = match protocol {
        LlmWireProtocol::OpenAi => v
            .get("choices")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
            .and_then(|c| c.get("message"))
            .and_then(|m| m.get("content"))
            .and_then(|c| {
                c.as_str().map(ToOwned::to_owned).or_else(|| {
                    c.as_array().map(|parts| {
                        parts
                            .iter()
                            .filter_map(|p| p.get("text").and_then(Value::as_str))
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                })
            }),
        LlmWireProtocol::Anthropic => v
            .get("content")
            .and_then(Value::as_array)
            .map(|blocks| {
                blocks
                    .iter()
                    .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
                    .filter_map(|b| b.get("text").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .filter(|s| !s.is_empty()),
        LlmWireProtocol::Ollama => v
            .get("message")
            .and_then(|m| m.get("content"))
            .and_then(Value::as_str)
            .map(ToOwned::to_owned)
            .or_else(|| v.get("response").and_then(Value::as_str).map(ToOwned::to_owned)),
        LlmWireProtocol::Gemini => v
            .get("candidates")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
            .and_then(|c| c.get("content"))
            .and_then(|c| c.get("parts"))
            .and_then(Value::as_array)
            .map(|parts| {
                parts
                    .iter()
                    .filter_map(|p| p.get("text").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .filter(|s| !s.is_empty()),
    };

    text.filter(|s| !s.trim().is_empty())
        .ok_or_else(|| format!("LLM response contained no assistant text content: {body_str}"))
}

/// Extracts outermost JSON object (stripping optional markdown fences) and converts steps.
/// Falls back cleanly to plain-text `reply` with `steps: []` when non-JSON prose is returned.
pub fn parse_llm_plan_output(raw_text: &str, max_steps: usize) -> Result<LlmPlanOutput, String> {
    let stripped = strip_markdown_fences(raw_text);
    if let Some(json_slice) = find_outermost_json_object(stripped)
        && let Ok(parsed) = serde_json::from_str::<RawLlmPlan>(json_slice)
    {
        let reply = parsed
            .reply
            .or(parsed.summary)
            .or(parsed.message)
            .unwrap_or_default()
            .trim()
            .to_owned();
        let steps: Vec<LlmPlannedAction> = parsed
            .steps
            .into_iter()
            .filter_map(RawLlmStep::into_planned_action)
            .take(max_steps.clamp(1, 12))
            .collect();
        return Ok(LlmPlanOutput {
            done: parsed.done,
            reply,
            steps,
        });
    }
    Ok(LlmPlanOutput {
        done: Some(true),
        reply: raw_text.trim().to_owned(),
        steps: Vec::new(),
    })
}

fn strip_markdown_fences(raw: &str) -> &str {
    let t = raw.trim();
    if let Some(after_open) = t.strip_prefix("```") {
        let after_lang = match after_open.find('\n') {
            Some(nl) => &after_open[nl + 1..],
            None => after_open,
        };
        if let Some(before_close) = after_lang.rfind("```") {
            return after_lang[..before_close].trim();
        }
    }
    t
}

fn find_outermost_json_object(s: &str) -> Option<&str> {
    let start = s.find('{')?;
    let mut depth = 0_usize;
    let mut in_string = false;
    let mut escape = false;
    for (offset, ch) in s[start..].char_indices() {
        if in_string {
            if escape {
                escape = false;
            } else if ch == '\\' {
                escape = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '{' => depth += 1,
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(&s[start..start + offset + ch.len_utf8()]);
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_presets_cover_all_9_providers_and_aliases() {
        assert_eq!(LLM_PROVIDER_PRESETS.len(), 9);
        assert_eq!(LlmProviderPreset::for_id("llmlite").id, "litellm");
        assert_eq!(LlmProviderPreset::for_id("9routers").id, "9router");
        assert_eq!(LlmProviderPreset::for_id("ollama").id, "ollama_local");
        assert_eq!(LlmProviderPreset::for_id("claude").id, "anthropic");
        assert_eq!(LlmProviderPreset::for_id("google").id, "gemini");
        assert_eq!(LlmProviderPreset::for_id("OpenRouter").id, "openrouter");
        assert_eq!(LlmProviderPreset::for_id("ollama_cloud").id, "ollama_cloud");
        assert_eq!(LlmProviderPreset::for_id("openai").id, "openai");
        assert_eq!(LlmProviderPreset::for_id("disabled").id, "disabled");
    }

    #[test]
    fn endpoint_normalization_avoids_duplicate_paths() {
        let mut cfg = GapLlmConfig {
            provider: "litellm".to_owned(),
            endpoint: Some("http://127.0.0.1:4000/".to_owned()),
            ..GapLlmConfig::default()
        };
        assert_eq!(
            cfg.chat_endpoint_url().unwrap(),
            "http://127.0.0.1:4000/v1/chat/completions"
        );
        cfg.endpoint = Some("http://127.0.0.1:4000/v1/".to_owned());
        assert_eq!(
            cfg.chat_endpoint_url().unwrap(),
            "http://127.0.0.1:4000/v1/chat/completions"
        );
        cfg.endpoint = Some("http://127.0.0.1:4000/v1/chat/completions".to_owned());
        assert_eq!(
            cfg.chat_endpoint_url().unwrap(),
            "http://127.0.0.1:4000/v1/chat/completions"
        );

        let ant = GapLlmConfig {
            provider: "anthropic".to_owned(),
            endpoint: Some("https://api.anthropic.com".to_owned()),
            api_key: Some("sk-ant-test".to_owned()),
            ..GapLlmConfig::default()
        };
        assert_eq!(
            ant.chat_endpoint_url().unwrap(),
            "https://api.anthropic.com/v1/messages"
        );

        let gem = GapLlmConfig {
            provider: "gemini".to_owned(),
            model: Some("gemini-2.5-flash".to_owned()),
            api_key: Some("gk-test".to_owned()),
            ..GapLlmConfig::default()
        };
        assert_eq!(
            gem.chat_endpoint_url().unwrap(),
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash:generateContent"
        );
    }

    #[test]
    fn provider_headers_and_redacted_debug() {
        let cfg = GapLlmConfig {
            provider: "openrouter".to_owned(),
            api_key: Some("sk-or-secret-xyz".to_owned()),
            ..GapLlmConfig::default()
        };
        let dbg = format!("{cfg:?}");
        assert!(dbg.contains("has_api_key: true"));
        assert!(!dbg.contains("sk-or-secret-xyz"));
        assert!(!serde_json::to_string(&cfg).unwrap().contains("sk-or-secret-xyz"));

        let req = build_provider_request(&cfg, "sys", "usr").expect("openrouter request");
        assert_eq!(
            req.headers
                .get("authorization")
                .and_then(|v| v.to_str().ok()),
            Some("Bearer sk-or-secret-xyz")
        );
        assert_eq!(
            req.headers.get("http-referer").and_then(|v| v.to_str().ok()),
            Some("https://github.com/vnknowledge2014/omni-cute")
        );

        let ant_cfg = GapLlmConfig {
            provider: "anthropic".to_owned(),
            api_key: Some("ant-key".to_owned()),
            ..GapLlmConfig::default()
        };
        let ant_req = build_provider_request(&ant_cfg, "sys", "usr").expect("anthropic request");
        assert_eq!(
            ant_req.headers.get("x-api-key").and_then(|v| v.to_str().ok()),
            Some("ant-key")
        );
        assert_eq!(
            ant_req
                .headers
                .get("anthropic-version")
                .and_then(|v| v.to_str().ok()),
            Some("2023-06-01")
        );

        let gem_cfg = GapLlmConfig {
            provider: "gemini".to_owned(),
            api_key: Some("gem-key".to_owned()),
            ..GapLlmConfig::default()
        };
        let gem_req = build_provider_request(&gem_cfg, "sys", "usr").expect("gemini request");
        assert_eq!(
            gem_req
                .headers
                .get("x-goog-api-key")
                .and_then(|v| v.to_str().ok()),
            Some("gem-key")
        );
    }

    #[test]
    fn parse_fenced_json_plan_and_plain_text_fallback() {
        let fenced = r#"
Here is the plan:
```json
{
  "reply": "Opening settings and tapping Wi-Fi",
  "steps": [
    {"action": "launch_app", "pkg": "com.android.settings"},
    {"action": "tap", "label": "Wi-Fi"},
    {"action": "press_key", "key": "home"}
  ]
}
```
"#;
        let out = parse_llm_plan_output(fenced, 6).expect("fenced plan");
        assert_eq!(out.reply, "Opening settings and tapping Wi-Fi");
        assert_eq!(
            out.steps,
            vec![
                LlmPlannedAction::LaunchApp {
                    pkg: "com.android.settings".to_owned()
                },
                LlmPlannedAction::TapLabel {
                    label: "Wi-Fi".to_owned()
                },
                LlmPlannedAction::PressKey { keycode: 3 }
            ]
        );

        let prose = parse_llm_plan_output("Pin còn 84% nhé.", 6).expect("prose fallback");
        assert_eq!(prose.reply, "Pin còn 84% nhé.");
        assert!(prose.steps.is_empty());
    }

    #[test]
    fn egress_client_allows_loopback_and_blocks_cloud_metadata() {
        assert!(build_llm_http_client("http://127.0.0.1:11434/api/chat", Duration::from_secs(5)).is_ok());
        assert!(build_llm_http_client("http://192.168.1.50:4000/v1/chat/completions", Duration::from_secs(5)).is_ok());
        // Cloud metadata endpoint must be rejected unless explicitly bypassed (never bypassed)
        let meta = build_llm_http_client("http://169.254.169.254/latest/meta-data", Duration::from_secs(5))
            .expect("client constructs");
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let err = rt
            .block_on(meta.send(HttpRequest::get("http://169.254.169.254/latest/meta-data")))
            .expect_err("metadata egress must fail");
        assert!(err.to_string().contains("169.254") || err.to_string().to_lowercase().contains("egress") || err.to_string().to_lowercase().contains("denied") || err.to_string().to_lowercase().contains("blocked"));
    }

    #[test]
    fn parse_llm_plan_output_supports_done_tap_node_and_wait() {
        let raw = r#"{"done":false,"reply":"Mở chat Anna","steps":[{"action":"tap_node","node_id":42},{"action":"wait","duration_ms":600}]}"#;
        let out = parse_llm_plan_output(raw, 8).expect("react plan");
        assert_eq!(out.done, Some(false));
        assert_eq!(out.reply, "Mở chat Anna");
        assert_eq!(
            out.steps,
            vec![
                LlmPlannedAction::TapNodeId { node_id: 42 },
                LlmPlannedAction::Wait { ms: 600 },
            ]
        );
    }
}
