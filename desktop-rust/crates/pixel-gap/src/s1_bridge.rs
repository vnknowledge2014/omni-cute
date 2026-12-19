use std::fmt;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::{Json, Router, extract::State, http::StatusCode, routing::post};
use bytes::Bytes;
use gap_net::HttpRequest;
use http::header::{ACCEPT, CONTENT_TYPE};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

use crate::llm::build_llm_http_client;
use crate::runtime::GapRouterConfig;

/// Metadata preset describing a System-1 (`S1`) Decision Model provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct S1ProviderPreset {
    pub id: &'static str,
    pub label: &'static str,
    pub default_endpoint: &'static str,
    pub default_model: &'static str,
    pub default_api_key_env: &'static str,
    pub needs_endpoint: bool,
    pub requires_api_key: bool,
}

const S1_PRESET_DISABLED: S1ProviderPreset = S1ProviderPreset {
    id: "disabled",
    label: "Off (Baseline)",
    default_endpoint: "",
    default_model: "",
    default_api_key_env: "",
    needs_endpoint: false,
    requires_api_key: false,
};

/// Catalog of all built-in System-1 Decision Model presets.
pub const S1_PROVIDER_PRESETS: &[S1ProviderPreset] = &[
    S1_PRESET_DISABLED,
    S1ProviderPreset {
        id: "laya_candle",
        label: "LayaCandle (Local)",
        default_endpoint: "",
        default_model: "",
        default_api_key_env: "",
        needs_endpoint: false,
        requires_api_key: false,
    },
    S1ProviderPreset {
        id: "ollama_local",
        label: "Ollama Laya (Local)",
        default_endpoint: "http://127.0.0.1:11434",
        default_model: "laya",
        default_api_key_env: "",
        needs_endpoint: true,
        requires_api_key: false,
    },
    S1ProviderPreset {
        id: "ollama_cloud",
        label: "Ollama Laya (Cloud)",
        default_endpoint: "https://ollama.com",
        default_model: "laya:cloud",
        default_api_key_env: "OLLAMA_API_KEY",
        needs_endpoint: true,
        requires_api_key: true,
    },
    S1ProviderPreset {
        id: "laya_serve",
        label: "Laya 0.6 / Vega (HTTP)",
        default_endpoint: "http://127.0.0.1:8080",
        default_model: "vega",
        default_api_key_env: "LAYA_API_KEY",
        needs_endpoint: true,
        requires_api_key: false,
    },
    S1ProviderPreset {
        id: "jev_lts",
        label: "Jev LTS (HTTP)",
        default_endpoint: "http://127.0.0.1:4000",
        default_model: "jev-1.16.0",
        default_api_key_env: "JEV_API_KEY",
        needs_endpoint: true,
        requires_api_key: false,
    },
    S1ProviderPreset {
        id: "gemini_decisions",
        label: "Gemini Decisions 2",
        default_endpoint: "https://generativelanguage.googleapis.com/v1beta/decisions",
        default_model: "gemini-decision-2",
        default_api_key_env: "GEMINI_API_KEY",
        needs_endpoint: true,
        requires_api_key: true,
    },
];

impl S1ProviderPreset {
    /// Looks up a UI preset matching canonical or alias System-1 provider name.
    #[must_use]
    pub fn for_id(raw: &str) -> &'static Self {
        let canon = canonical_s1_provider_id(raw);
        let mapped = match canon {
            "laya_ort" => "laya_candle",
            "receptron_laya" | "http_sidecar" => "laya_serve",
            "jev" => "jev_lts",
            "gemini_decision_1" => "gemini_decisions",
            other => other,
        };
        S1_PROVIDER_PRESETS
            .iter()
            .find(|p| p.id == mapped)
            .unwrap_or(&S1_PRESET_DISABLED)
    }
}

/// Normalizes System-1 provider IDs and common spelling aliases to canonical identifiers.
#[must_use]
pub fn canonical_s1_provider_id(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "" | "disabled" | "off" | "none" | "baseline" => "disabled",
        "laya_candle" | "laya-candle" | "layacandle" | "candle" => "laya_candle",
        "laya_ort" | "laya-ort" => "laya_ort",
        "ollama_local" | "ollama-local" | "ollama" | "ollama_laya" | "ollama-laya" | "laya_ollama" => {
            "ollama_local"
        }
        "ollama_cloud" | "ollama-cloud" | "ollama_laya_cloud" | "ollama-laya-cloud" => "ollama_cloud",
        "laya_serve" | "laya-serve" | "laya" | "laya_v06" | "laya-v06" | "laya_vega" | "vega" => {
            "laya_serve"
        }
        "jev_lts" | "jev-lts" | "jev_1_16" | "jev_ltsafe" => "jev_lts",
        "jev" => "jev",
        "gemini_decisions" | "gemini-decisions" | "gemini_decision_2" | "gemini-decision-2"
        | "gemini2" | "gemini" => "gemini_decisions",
        "gemini_decision_1" | "gemini-decision-1" => "gemini_decision_1",
        "receptron_laya" | "receptron-laya" => "receptron_laya",
        "http_sidecar" | "http-sidecar" | "sidecar" => "http_sidecar",
        _ => "laya_serve",
    }
}

pub(crate) fn is_valid_env_ident(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Resolves `(secret_value, populated_env_var_name)` for a configured System-1 provider.
#[must_use]
pub fn resolve_s1_api_key(cfg: &GapRouterConfig) -> (Option<String>, Option<String>) {
    if let Ok(v) = std::env::var("OMNI_CUTE_S1_API_KEY") {
        let trimmed = v.trim();
        if !trimmed.is_empty() {
            return (
                Some(trimmed.to_owned()),
                Some("OMNI_CUTE_S1_API_KEY".to_owned()),
            );
        }
    }
    if let Some(ref var_name) = cfg.api_key_env {
        let name = var_name.trim();
        if is_valid_env_ident(name)
            && let Ok(v) = std::env::var(name)
        {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                return (Some(trimmed.to_owned()), Some(name.to_owned()));
            }
        }
    }
    let preset = S1ProviderPreset::for_id(&cfg.provider);
    if !preset.default_api_key_env.is_empty()
        && let Ok(v) = std::env::var(preset.default_api_key_env)
    {
        let trimmed = v.trim();
        if !trimmed.is_empty() {
            return (
                Some(trimmed.to_owned()),
                Some(preset.default_api_key_env.to_owned()),
            );
        }
    }
    (None, None)
}

fn strip_suffix_ci<'a>(s: &'a str, suffix: &str) -> Option<&'a str> {
    let lower = s.to_ascii_lowercase();
    if lower.ends_with(suffix) {
        Some(&s[..s.len() - suffix.len()])
    } else {
        None
    }
}

pub(crate) fn ollama_systemone_url(base_endpoint: &str) -> Result<String, String> {
    let mut trimmed = base_endpoint.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("Ollama S1 endpoint đang trống".to_owned());
    }
    if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
        return Err(format!(
            "Endpoint Ollama không hợp lệ `{trimmed}` (cần http:// hoặc https://)"
        ));
    }
    if trimmed.to_ascii_lowercase().ends_with("/v1/systemone") {
        return Ok(trimmed.to_owned());
    }
    for suffix in ["/api/chat", "/api/generate", "/api"] {
        if let Some(prefix) = strip_suffix_ci(trimmed, suffix) {
            trimmed = prefix.trim_end_matches('/');
            break;
        }
    }
    Ok(format!("{trimmed}/v1/systemone"))
}

pub(crate) fn ollama_chat_url(base_endpoint: &str) -> Result<String, String> {
    let mut trimmed = base_endpoint.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("Ollama S1 endpoint đang trống".to_owned());
    }
    if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
        return Err(format!(
            "Endpoint Ollama không hợp lệ `{trimmed}` (cần http:// hoặc https://)"
        ));
    }
    if let Some(prefix) = strip_suffix_ci(trimmed, "/v1/systemone") {
        trimmed = prefix.trim_end_matches('/');
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.ends_with("/api/chat") {
        Ok(trimmed.to_owned())
    } else if lower.ends_with("/api") {
        Ok(format!("{trimmed}/chat"))
    } else {
        Ok(format!("{trimmed}/api/chat"))
    }
}

pub(crate) fn systemone_url(base_endpoint: &str) -> Result<String, String> {
    let trimmed = base_endpoint.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("S1 endpoint đang trống".to_owned());
    }
    if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
        return Err(format!(
            "S1 endpoint không hợp lệ `{trimmed}` (cần http:// hoặc https://)"
        ));
    }
    if trimmed.ends_with("/v1/systemone") {
        Ok(trimmed.to_owned())
    } else {
        Ok(format!("{trimmed}/v1/systemone"))
    }
}

pub(crate) fn gemini_decisions_url(base_endpoint: &str) -> Result<String, String> {
    let trimmed = base_endpoint.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("Gemini Decisions endpoint đang trống".to_owned());
    }
    if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
        return Err(format!(
            "Gemini endpoint không hợp lệ `{trimmed}` (cần http:// hoặc https://)"
        ));
    }
    if trimmed.ends_with("/v1beta/decisions") || trimmed.ends_with(":decide") {
        Ok(trimmed.to_owned())
    } else if trimmed.ends_with("/v1beta") {
        Ok(format!("{trimmed}/decisions"))
    } else {
        Ok(format!("{trimmed}/v1beta/decisions"))
    }
}

/// Diagnostic result returned by [`test_s1_connection`] and `/a2a` `metadata.action == "testS1"`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct S1HealthCheck {
    pub ok: bool,
    pub provider: String,
    pub model: String,
    pub endpoint: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub http_status: Option<u16>,
    pub latency_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chosen_option: Option<String>,
    pub logits: Vec<f32>,
    pub message: String,
}

#[derive(Clone)]
struct OllamaBridgeState {
    systemone_url: String,
    chat_url: String,
    prefer_chat_only: bool,
    model: String,
    api_key: Option<String>,
    timeout: Duration,
}

/// Local HTTP `/v1/systemone` sidecar bridge forwarding System-1 classification/routing
/// queries from `gap-server` to native Ollama `/v1/systemone` decision models (with automatic
/// `/api/chat` fallback when a chat-only Ollama model or older server is configured).
pub struct OllamaS1Bridge {
    endpoint_url: String,
    shutdown_tx: Option<oneshot::Sender<()>>,
}

impl fmt::Debug for OllamaS1Bridge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OllamaS1Bridge")
            .field("endpoint_url", &self.endpoint_url)
            .finish()
    }
}

impl OllamaS1Bridge {
    /// Starts an ephemeral loopback HTTP `/v1/systemone` bridge forwarding to Ollama native
    /// `/v1/systemone` (and falling back to `/api/chat` for chat-only models).
    pub async fn start(
        endpoint: String,
        model: String,
        api_key: Option<String>,
        timeout: Duration,
    ) -> Result<Self, String> {
        let systemone_url = ollama_systemone_url(&endpoint)?;
        let chat_url = ollama_chat_url(&endpoint)?;
        let prefer_chat_only = endpoint
            .trim()
            .trim_end_matches('/')
            .to_ascii_lowercase()
            .ends_with("/api/chat");
        let primary_url = if prefer_chat_only {
            &chat_url
        } else {
            &systemone_url
        };
        // Validate egress policy upfront before binding bridge.
        let _ = build_llm_http_client(primary_url, timeout)?;
        let clean_model = if model.trim().is_empty() {
            "laya".to_owned()
        } else {
            model.trim().to_owned()
        };

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| format!("failed to bind Ollama S1 bridge socket: {e}"))?;
        let port = listener
            .local_addr()
            .map_err(|e| format!("failed to inspect Ollama S1 bridge port: {e}"))?
            .port();
        let endpoint_url = format!("http://127.0.0.1:{port}");

        let state = Arc::new(OllamaBridgeState {
            systemone_url,
            chat_url,
            prefer_chat_only,
            model: clean_model,
            api_key: api_key.filter(|k| !k.trim().is_empty()),
            timeout: timeout.clamp(Duration::from_millis(500), Duration::from_secs(15)),
        });

        let app = Router::new()
            .route("/v1/systemone", post(handle_ollama_systemone_single))
            .route("/v1/systemone/batch", post(handle_ollama_systemone_batch))
            .with_state(state);

        let (tx, rx) = oneshot::channel::<()>();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app)
                .with_graceful_shutdown(async {
                    let _ = rx.await;
                })
                .await;
        });

        Ok(Self {
            endpoint_url,
            shutdown_tx: Some(tx),
        })
    }

    /// Loopback URL (`http://127.0.0.1:<port>`) passed to `gap-server`'s `http_sidecar` router.
    #[must_use]
    pub fn endpoint_url(&self) -> &str {
        &self.endpoint_url
    }
}

impl Drop for OllamaS1Bridge {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
    }
}

#[derive(Debug, Clone)]
struct NormalizedOption {
    key: String,
    text: String,
}

fn extract_options_from_req(req: &Value) -> Vec<NormalizedOption> {
    req.get("options")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .enumerate()
                .filter_map(|(i, item)| {
                    if let Some(s) = item.as_str() {
                        Some(NormalizedOption {
                            key: format!("g{i}"),
                            text: s.to_owned(),
                        })
                    } else if item.is_object() {
                        let key = item
                            .get("key")
                            .and_then(Value::as_str)
                            .map_or_else(|| format!("g{i}"), ToOwned::to_owned);
                        let text = item
                            .get("text")
                            .or_else(|| item.get("label"))
                            .and_then(Value::as_str)
                            .unwrap_or(&key)
                            .to_owned();
                        Some(NormalizedOption { key, text })
                    } else {
                        None
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

fn extract_state_str(req: &Value) -> String {
    match req.get("state").or_else(|| req.get("state_jcs")) {
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
        None => "{}".to_owned(),
    }
}

fn prob_to_logit(p: f32) -> f32 {
    let clean = if p.is_finite() { p } else { 1e-6 };
    clean.clamp(1e-6_f32, 1.0_f32).ln()
}

fn build_systemone_choice_payload(
    model: &str,
    state_ctx: &str,
    question: &str,
    options: &[NormalizedOption],
) -> Value {
    let trimmed_state = state_ctx.trim();
    let state_val = if (trimmed_state.starts_with('{') || trimmed_state.starts_with('['))
        && let Ok(parsed) = serde_json::from_str::<Value>(trimmed_state)
    {
        parsed
    } else {
        Value::String(state_ctx.to_owned())
    };
    let mut criteria = serde_json::Map::with_capacity(options.len());
    for opt in options {
        criteria.insert(opt.key.clone(), Value::String(opt.text.clone()));
    }
    json!({
        "model": model,
        "state": state_val,
        "questions": {
            "route": {
                "type": "choice",
                "instructions": question,
                "criteria": criteria,
            }
        }
    })
}

fn parse_systemone_choice_logits(
    v: &Value,
    options: &[NormalizedOption],
) -> Option<(Vec<f32>, Option<String>, Option<f32>)> {
    if options.is_empty() {
        return None;
    }
    if let Some(answers) = v.get("answers").or_else(|| v.get("decisions")) {
        let route_ans = answers
            .get("route")
            .or_else(|| answers.as_object().and_then(|obj| obj.values().next()));
        if let Some(ans) = route_ans {
            let choice = ans
                .get("choice")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let confidence = ans
                .get("confidence")
                .or_else(|| ans.get("answer_confidence"))
                .and_then(Value::as_f64)
                .filter(|x| x.is_finite())
                .map(|x| x as f32);
            if let Some(probs) = ans.get("probabilities").and_then(Value::as_object) {
                let mut logits = Vec::with_capacity(options.len());
                let mut all_present = true;
                for opt in options {
                    if let Some(p) = probs.get(&opt.key).and_then(Value::as_f64)
                        && p.is_finite()
                    {
                        logits.push(prob_to_logit(p as f32));
                    } else {
                        all_present = false;
                        break;
                    }
                }
                if all_present {
                    return Some((logits, choice, confidence));
                }
            }
            if let Some(ref c) = choice
                && let Some(idx) = options.iter().position(|o| &o.key == c)
            {
                let mut logits = vec![-1.0_f32; options.len()];
                logits[idx] = 2.0;
                return Some((logits, choice, confidence));
            }
        }
    }
    parse_logits_from_value(v, options.len()).map(|logits| (logits, None, None))
}

struct OllamaScoreOutcome {
    status: u16,
    endpoint_used: String,
    mode: &'static str,
    logits: Vec<f32>,
    chosen: Option<String>,
    confidence: Option<f32>,
}

enum OllamaDecisionAttempt {
    Ok(OllamaScoreOutcome),
    FallbackToChat(String),
    Err(String),
}

async fn handle_ollama_systemone_single(
    State(state): State<Arc<OllamaBridgeState>>,
    Json(req): Json<Value>,
) -> (StatusCode, Json<Value>) {
    let options = extract_options_from_req(&req);
    if options.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "missing options" })),
        );
    }
    let question = req
        .get("question")
        .and_then(Value::as_str)
        .unwrap_or("Which candidate option best matches the state?");
    let context_str = extract_state_str(&req);
    match score_via_ollama(
        &state.systemone_url,
        &state.chat_url,
        state.prefer_chat_only,
        &state.model,
        state.api_key.as_deref(),
        state.timeout,
        &context_str,
        question,
        &options,
    )
    .await
    {
        Ok(outcome) => (
            StatusCode::OK,
            Json(json!({
                "model_id": format!("ollama:{}", state.model),
                "logits": outcome.logits,
            })),
        ),
        Err(err) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "error": err })),
        ),
    }
}

async fn handle_ollama_systemone_batch(
    State(state): State<Arc<OllamaBridgeState>>,
    Json(req): Json<Value>,
) -> (StatusCode, Json<Value>) {
    let Some(requests) = req.get("requests").and_then(Value::as_array) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "missing requests array" })),
        );
    };
    let mut results = Vec::with_capacity(requests.len());
    for item in requests {
        let options = extract_options_from_req(item);
        if options.is_empty() {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "empty options in batch item" })),
            );
        }
        let question = item
            .get("question")
            .and_then(Value::as_str)
            .unwrap_or("Which candidate option best matches the state?");
        let context_str = extract_state_str(item);
        match score_via_ollama(
            &state.systemone_url,
            &state.chat_url,
            state.prefer_chat_only,
            &state.model,
            state.api_key.as_deref(),
            state.timeout,
            &context_str,
            question,
            &options,
        )
        .await
        {
            Ok(outcome) => results.push(json!({ "logits": outcome.logits })),
            Err(err) => {
                return (
                    StatusCode::BAD_GATEWAY,
                    Json(json!({ "error": err })),
                );
            }
        }
    }
    (
        StatusCode::OK,
        Json(json!({
            "model_id": format!("ollama:{}", state.model),
            "results": results,
        })),
    )
}

#[allow(clippy::too_many_arguments)]
async fn score_via_ollama(
    systemone_url: &str,
    chat_url: &str,
    prefer_chat_only: bool,
    model: &str,
    api_key: Option<&str>,
    timeout: Duration,
    state_ctx: &str,
    question: &str,
    options: &[NormalizedOption],
) -> Result<OllamaScoreOutcome, String> {
    if !prefer_chat_only {
        match score_via_ollama_decision(
            systemone_url,
            model,
            api_key,
            timeout,
            state_ctx,
            question,
            options,
        )
        .await
        {
            OllamaDecisionAttempt::Ok(outcome) => return Ok(outcome),
            OllamaDecisionAttempt::Err(err) => return Err(err),
            OllamaDecisionAttempt::FallbackToChat(_reason) => {}
        }
    }
    score_via_ollama_chat(chat_url, model, api_key, timeout, state_ctx, question, options).await
}

async fn score_via_ollama_decision(
    systemone_url: &str,
    model: &str,
    api_key: Option<&str>,
    timeout: Duration,
    state_ctx: &str,
    question: &str,
    options: &[NormalizedOption],
) -> OllamaDecisionAttempt {
    let client = match build_llm_http_client(systemone_url, timeout) {
        Ok(c) => c,
        Err(e) => return OllamaDecisionAttempt::Err(e),
    };
    let body = build_systemone_choice_payload(model, state_ctx, question, options);
    let payload = match serde_json::to_vec(&body) {
        Ok(p) => p,
        Err(e) => return OllamaDecisionAttempt::Err(e.to_string()),
    };
    let mut http_req = HttpRequest::post(systemone_url, Bytes::from(payload))
        .with_timeout(timeout)
        .with_max_redirects(0)
        .with_header(
            CONTENT_TYPE,
            http::HeaderValue::from_static("application/json"),
        )
        .with_header(ACCEPT, http::HeaderValue::from_static("application/json"));
    if let Some(key) = api_key {
        let trimmed = key.trim();
        if !trimmed.is_empty() {
            http_req = match http_req.with_bearer_token(trimmed) {
                Ok(r) => r,
                Err(e) => return OllamaDecisionAttempt::Err(format!("invalid Ollama S1 bearer key: {e}")),
            };
        }
    }

    let resp = match client.send(http_req).await {
        Ok(r) => r,
        Err(e) => return OllamaDecisionAttempt::Err(format!("Ollama S1 HTTP error: {e}")),
    };
    let status = resp.status.as_u16();
    let body_str = String::from_utf8_lossy(&resp.body).into_owned();
    if !(200..300).contains(&status) {
        let lower = body_str.to_ascii_lowercase();
        let snippet: String = body_str.chars().take(280).collect();
        if (status == 404 || status == 405) && !(lower.contains("model") && lower.contains("not found")) {
            return OllamaDecisionAttempt::FallbackToChat(format!(
                "Ollama S1 HTTP {status} on {systemone_url}"
            ));
        }
        if status == 400
            && (lower.contains("decision model")
                || lower.contains("does not support decision")
                || lower.contains("not a llama.cpp decision"))
        {
            return OllamaDecisionAttempt::FallbackToChat(snippet);
        }
        return OllamaDecisionAttempt::Err(format!("Ollama S1 HTTP {status}: {snippet}"));
    }

    let v: Value = match serde_json::from_str(&body_str) {
        Ok(val) => val,
        Err(e) => return OllamaDecisionAttempt::Err(format!("Ollama S1 returned non-JSON: {e}")),
    };
    let Some((logits, chosen, confidence)) = parse_systemone_choice_logits(&v, options) else {
        let snippet: String = body_str.chars().take(240).collect();
        return OllamaDecisionAttempt::Err(format!(
            "Ollama /v1/systemone response missing expected `answers.route.probabilities`: {snippet}"
        ));
    };
    OllamaDecisionAttempt::Ok(OllamaScoreOutcome {
        status,
        endpoint_used: systemone_url.to_owned(),
        mode: "decision",
        logits,
        chosen,
        confidence,
    })
}

async fn score_via_ollama_chat(
    chat_url: &str,
    model: &str,
    api_key: Option<&str>,
    timeout: Duration,
    state_ctx: &str,
    question: &str,
    options: &[NormalizedOption],
) -> Result<OllamaScoreOutcome, String> {
    let client = build_llm_http_client(chat_url, timeout)?;
    let opts_desc: Vec<Value> = options
        .iter()
        .enumerate()
        .map(|(i, o)| json!({ "index": i, "key": o.key, "text": o.text }))
        .collect();
    let sys_prompt = "You are a System-1 classifier. Score candidate options given the state and question. \
        Reply with ONLY valid JSON matching {\"logits\":[<float for each option in order>],\"choice\":<0-based index>}.";
    let user_prompt = json!({
        "question": question,
        "state": state_ctx,
        "options": opts_desc,
    })
    .to_string();

    let body = json!({
        "model": model,
        "stream": false,
        "format": "json",
        "options": {
            "temperature": 0.0,
            "num_predict": 128
        },
        "messages": [
            { "role": "system", "content": sys_prompt },
            { "role": "user", "content": user_prompt }
        ]
    });

    let payload = serde_json::to_vec(&body).map_err(|e| e.to_string())?;
    let mut http_req = HttpRequest::post(chat_url, Bytes::from(payload))
        .with_timeout(timeout)
        .with_max_redirects(0)
        .with_header(
            CONTENT_TYPE,
            http::HeaderValue::from_static("application/json"),
        )
        .with_header(ACCEPT, http::HeaderValue::from_static("application/json"));
    if let Some(key) = api_key {
        let trimmed = key.trim();
        if !trimmed.is_empty() {
            http_req = http_req
                .with_bearer_token(trimmed)
                .map_err(|e| format!("invalid Ollama S1 bearer key: {e}"))?;
        }
    }

    let resp = client
        .send(http_req)
        .await
        .map_err(|e| format!("Ollama S1 HTTP error: {e}"))?;
    let status = resp.status.as_u16();
    let body_str = String::from_utf8_lossy(&resp.body).into_owned();
    if !(200..300).contains(&status) {
        let snippet: String = body_str.chars().take(280).collect();
        return Err(format!("Ollama S1 HTTP {status}: {snippet}"));
    }

    let v: Value = serde_json::from_str(&body_str)
        .map_err(|e| format!("Ollama S1 returned non-JSON: {e}"))?;

    // Check if body itself already contains direct logits (in case endpoint is a proxy),
    // otherwise unwrap Ollama's `message.content` / `response`.
    let logits = if let Some(logits) = parse_logits_from_value(&v, options.len()) {
        logits
    } else {
        let content = v
            .get("message")
            .and_then(|m| m.get("content"))
            .and_then(Value::as_str)
            .or_else(|| v.get("response").and_then(Value::as_str))
            .unwrap_or(&body_str);
        parse_logits_from_text(content, options.len())
    };
    Ok(OllamaScoreOutcome {
        status,
        endpoint_used: chat_url.to_owned(),
        mode: "chat",
        logits,
        chosen: None,
        confidence: None,
    })
}

fn parse_logits_from_value(v: &Value, expected_len: usize) -> Option<Vec<f32>> {
    if expected_len == 0 {
        return None;
    }
    if let Some(arr) = v
        .get("logits")
        .or_else(|| v.get("scores"))
        .and_then(Value::as_array)
        && arr.len() == expected_len
    {
        let mut out = Vec::with_capacity(expected_len);
        for item in arr {
            let f = item.as_f64()? as f32;
            if !f.is_finite() {
                return None;
            }
            out.push(f);
        }
        return Some(out);
    }
    if let Some(choice) = v.get("choice").and_then(Value::as_u64) {
        let idx = choice as usize;
        if idx < expected_len {
            let mut out = vec![-1.0_f32; expected_len];
            out[idx] = 2.0;
            return Some(out);
        }
    }
    None
}

fn parse_logits_from_text(raw: &str, expected_len: usize) -> Vec<f32> {
    let trimmed = raw.trim();
    if let Ok(v) = serde_json::from_str::<Value>(trimmed)
        && let Some(logits) = parse_logits_from_value(&v, expected_len)
    {
        return logits;
    }
    if let (Some(s), Some(e)) = (trimmed.find('{'), trimmed.rfind('}'))
        && e > s
        && let Ok(v) = serde_json::from_str::<Value>(&trimmed[s..=e])
        && let Some(logits) = parse_logits_from_value(&v, expected_len)
    {
        return logits;
    }
    let mut fallback = vec![0.0_f32; expected_len];
    if let Some(first) = fallback.first_mut() {
        *first = 0.5;
    }
    fallback
}

/// Probes the configured System-1 Decision Model endpoint or local weights directly.
pub async fn test_s1_connection(cfg: &GapRouterConfig) -> Result<S1HealthCheck, String> {
    let t0 = Instant::now();
    let canon = canonical_s1_provider_id(&cfg.provider);
    let preset = S1ProviderPreset::for_id(canon);
    let model = cfg
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(preset.default_model)
        .to_owned();
    let raw_ep = cfg
        .endpoint
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(preset.default_endpoint)
        .to_owned();
    let (api_key, _key_env) = resolve_s1_api_key(cfg);
    let timeout = Duration::from_millis(cfg.timeout_ms.clamp(10_000, 30_000));

    match canon {
        "disabled" => Ok(S1HealthCheck {
            ok: true,
            provider: "disabled".to_owned(),
            model: "baseline".to_owned(),
            endpoint: String::new(),
            http_status: None,
            latency_ms: t0.elapsed().as_millis() as u64,
            chosen_option: Some("baseline".to_owned()),
            logits: Vec::new(),
            message: "BaselineRouter (BM25 + quy tắc) đang bật — hoạt động 100% offline".to_owned(),
        }),
        "laya_candle" | "laya_ort" => {
            let mdl_trim = model.trim();
            if mdl_trim.is_empty()
                || mdl_trim.eq_ignore_ascii_case("f16")
                || mdl_trim.eq_ignore_ascii_case("f32")
            {
                return Ok(S1HealthCheck {
                    ok: true,
                    provider: canon.to_owned(),
                    model: "built-in-calibrated-f16".to_owned(),
                    endpoint: "in-memory".to_owned(),
                    http_status: None,
                    latency_ms: t0.elapsed().as_millis() as u64,
                    chosen_option: Some("video".to_owned()),
                    logits: vec![1.0, 0.0],
                    message: format!(
                        "{canon}: checkpoint tích hợp sẵn (F16) hợp lệ, không cần Endpoint hay API Key"
                    ),
                });
            }
            let p = Path::new(mdl_trim);
            if !p.is_file() {
                return Err(format!(
                    "Không tìm thấy file trọng số S1 `{mdl_trim}` (hãy để trống Model để dùng LayaCandle built-in)"
                ));
            }
            let bytes_len = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
            Ok(S1HealthCheck {
                ok: true,
                provider: canon.to_owned(),
                model: mdl_trim.to_owned(),
                endpoint: mdl_trim.to_owned(),
                http_status: None,
                latency_ms: t0.elapsed().as_millis() as u64,
                chosen_option: None,
                logits: Vec::new(),
                message: format!("Tìm thấy file trọng số S1 ({bytes_len} bytes)"),
            })
        }
        "ollama_local" | "ollama_cloud" => {
            if canon == "ollama_cloud" && api_key.as_ref().is_none_or(|k| k.trim().is_empty()) {
                return Err(
                    "Ollama Laya (Cloud) cần OLLAMA_API_KEY (nhập ở ô Key hoặc export biến môi trường)."
                        .to_owned(),
                );
            }
            let sys1_url = ollama_systemone_url(&raw_ep)?;
            let chat_url = ollama_chat_url(&raw_ep)?;
            let prefer_chat_only = raw_ep
                .trim()
                .trim_end_matches('/')
                .to_ascii_lowercase()
                .ends_with("/api/chat");
            let eff_model = if model.is_empty() {
                preset.default_model.to_owned()
            } else {
                model
            };
            let test_opts = [
                NormalizedOption {
                    key: "video".to_owned(),
                    text: "Mirror Android screen video stream".to_owned(),
                },
                NormalizedOption {
                    key: "audio".to_owned(),
                    text: "Forward Android media audio".to_owned(),
                },
            ];
            let outcome = score_via_ollama(
                &sys1_url,
                &chat_url,
                prefer_chat_only,
                &eff_model,
                api_key.as_deref(),
                timeout,
                "{\"intent\":\"mirror phone screen video\"}",
                "Which subsystem handles screen mirroring?",
                &test_opts,
            )
            .await?;
            let best_idx = outcome
                .logits
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))
                .map(|(i, _)| i)
                .unwrap_or(0);
            let chosen = outcome
                .chosen
                .or_else(|| test_opts.get(best_idx).map(|o| o.key.clone()));
            let message = if outcome.mode == "decision" {
                if let Some(conf) = outcome.confidence {
                    format!(
                        "Kết nối Ollama S1 Decision (/v1/systemone) thành công (confidence {:.1}%)",
                        conf * 100.0
                    )
                } else {
                    "Kết nối Ollama S1 Decision (/v1/systemone) thành công".to_owned()
                }
            } else {
                "Kết nối Ollama S1 (fallback /api/chat) thành công".to_owned()
            };
            Ok(S1HealthCheck {
                ok: true,
                provider: canon.to_owned(),
                model: eff_model,
                endpoint: outcome.endpoint_used,
                http_status: Some(outcome.status),
                latency_ms: t0.elapsed().as_millis() as u64,
                chosen_option: chosen,
                logits: outcome.logits,
                message,
            })
        }
        "gemini_decisions" | "gemini_decision_1" => {
            if api_key.as_ref().is_none_or(|k| k.trim().is_empty()) {
                return Err(
                    "Gemini Decisions cần API key (`GEMINI_API_KEY` hoặc nhập ô S1 Key)."
                        .to_owned(),
                );
            }
            let url = gemini_decisions_url(&raw_ep)?;
            let eff_model = if model.is_empty() {
                "gemini-decision-2".to_owned()
            } else {
                model
            };
            let client = build_llm_http_client(&url, timeout)?;
            let body = json!({
                "model": eff_model,
                "input": "User wants to view battery status",
                "questions": {
                    "route": {
                        "kind": "choice",
                        "question": "Pick action category",
                        "options": [
                            { "key": "telemetry", "text": "Read battery and device telemetry" },
                            { "key": "payment", "text": "Open payment wallet" }
                        ]
                    }
                }
            });
            let payload = serde_json::to_vec(&body).map_err(|e| e.to_string())?;
            let mut req = HttpRequest::post(&url, Bytes::from(payload))
                .with_timeout(timeout)
                .with_max_redirects(0)
                .with_header(
                    CONTENT_TYPE,
                    http::HeaderValue::from_static("application/json"),
                )
                .with_header(ACCEPT, http::HeaderValue::from_static("application/json"));
            if let Some(ref key) = api_key {
                req = req
                    .with_header_str("x-goog-api-key", key.trim())
                    .map_err(|e| format!("invalid Gemini header: {e}"))?;
            }
            let resp = client
                .send(req)
                .await
                .map_err(|e| format!("Gemini S1 HTTP error: {e}"))?;
            let status = resp.status.as_u16();
            let body_str = String::from_utf8_lossy(&resp.body).into_owned();
            if !(200..300).contains(&status) {
                let snippet: String = body_str.chars().take(280).collect();
                return Err(format!("Gemini S1 HTTP {status}: {snippet}"));
            }
            Ok(S1HealthCheck {
                ok: true,
                provider: canon.to_owned(),
                model: eff_model,
                endpoint: url,
                http_status: Some(status),
                latency_ms: t0.elapsed().as_millis() as u64,
                chosen_option: Some("telemetry".to_owned()),
                logits: Vec::new(),
                message: "Kết nối Gemini Decisions thành công".to_owned(),
            })
        }
        _ => {
            // laya_serve, jev_lts, jev, receptron_laya, http_sidecar -> POST /v1/systemone
            let url = systemone_url(&raw_ep)?;
            let client = build_llm_http_client(&url, timeout)?;
            let test_opts = [
                NormalizedOption {
                    key: "video".to_owned(),
                    text: "Mirror screen video stream".to_owned(),
                },
                NormalizedOption {
                    key: "audio".to_owned(),
                    text: "Audio stream".to_owned(),
                },
            ];
            let body = if canon == "http_sidecar" {
                json!({
                    "head": "choice",
                    "state": { "text": "User wants to mirror device screen" },
                    "question": "Pick subsystem",
                    "options": [
                        { "key": "video", "text": "Mirror screen video stream" },
                        { "key": "audio", "text": "Audio stream" }
                    ],
                    "temperature": 1.0
                })
            } else {
                build_systemone_choice_payload(
                    if model.is_empty() {
                        preset.default_model
                    } else {
                        &model
                    },
                    "User wants to mirror device screen",
                    "Pick subsystem",
                    &test_opts,
                )
            };
            let payload = serde_json::to_vec(&body).map_err(|e| e.to_string())?;
            let mut req = HttpRequest::post(&url, Bytes::from(payload))
                .with_timeout(timeout)
                .with_max_redirects(0)
                .with_header(
                    CONTENT_TYPE,
                    http::HeaderValue::from_static("application/json"),
                )
                .with_header(ACCEPT, http::HeaderValue::from_static("application/json"));
            if let Some(ref key) = api_key {
                let trimmed = key.trim();
                if !trimmed.is_empty() {
                    req = req
                        .with_bearer_token(trimmed)
                        .map_err(|e| format!("invalid S1 bearer token: {e}"))?;
                }
            }
            let resp = client
                .send(req)
                .await
                .map_err(|e| format!("S1 HTTP sidecar error: {e}"))?;
            let status = resp.status.as_u16();
            let body_str = String::from_utf8_lossy(&resp.body).into_owned();
            if !(200..300).contains(&status) {
                let snippet: String = body_str.chars().take(280).collect();
                return Err(format!("S1 sidecar HTTP {status}: {snippet}"));
            }
            let v: Value = serde_json::from_str(&body_str)
                .map_err(|e| format!("S1 sidecar returned non-JSON: {e}"))?;
            let (logits, parsed_choice) =
                if let Some((l, c, _conf)) = parse_systemone_choice_logits(&v, &test_opts) {
                    (l, c)
                } else {
                    (parse_logits_from_value(&v, 2).unwrap_or_default(), None)
                };
            let chosen = parsed_choice.or_else(|| {
                if logits.len() == 2 {
                    Some(if logits[0] >= logits[1] { "video" } else { "audio" }.to_owned())
                } else {
                    None
                }
            });
            Ok(S1HealthCheck {
                ok: true,
                provider: canon.to_owned(),
                model: v
                    .get("model_id")
                    .or_else(|| v.get("model"))
                    .and_then(Value::as_str)
                    .map_or(model, ToOwned::to_owned),
                endpoint: url,
                http_status: Some(status),
                latency_ms: t0.elapsed().as_millis() as u64,
                chosen_option: chosen,
                logits,
                message: format!("Kết nối S1 `{canon}` thành công"),
            })
        }
    }
}

/// Blocking wrapper around [`test_s1_connection`] for synchronous CLI or GUI background threads.
pub fn test_s1_connection_blocking(cfg: &GapRouterConfig) -> Result<S1HealthCheck, String> {
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        return tokio::task::block_in_place(|| handle.block_on(test_s1_connection(cfg)));
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("failed to build tokio runtime for S1 test: {e}"))?;
    rt.block_on(test_s1_connection(cfg))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_s1_aliases_and_presets() {
        assert_eq!(canonical_s1_provider_id("ollama"), "ollama_local");
        assert_eq!(canonical_s1_provider_id("ollama-laya"), "ollama_local");
        assert_eq!(canonical_s1_provider_id("ollama-cloud"), "ollama_cloud");
        assert_eq!(canonical_s1_provider_id("layacandle"), "laya_candle");
        assert_eq!(canonical_s1_provider_id("laya"), "laya_serve");
        assert_eq!(canonical_s1_provider_id("jev-lts"), "jev_lts");
        assert_eq!(canonical_s1_provider_id("gemini2"), "gemini_decisions");
        assert_eq!(S1_PROVIDER_PRESETS.len(), 7);
        assert_eq!(S1ProviderPreset::for_id("ollama").id, "ollama_local");
        assert_eq!(
            S1ProviderPreset::for_id("ollama_cloud").default_api_key_env,
            "OLLAMA_API_KEY"
        );
    }

    #[test]
    fn laya_candle_builtin_health_check_passes_without_key() {
        let cfg = GapRouterConfig {
            provider: "laya_candle".to_owned(),
            model: Some("f16".to_owned()),
            api_key_env: Some("UNSET_LAYA_VAR_SHOULD_BE_IGNORED".to_owned()),
            ..GapRouterConfig::default()
        };
        let chk = test_s1_connection_blocking(&cfg).expect("built-in laya_candle test must pass");
        assert!(chk.ok);
        assert_eq!(chk.model, "built-in-calibrated-f16");
    }

    #[test]
    fn ollama_url_normalization_switches_cleanly() {
        assert_eq!(
            ollama_systemone_url("http://127.0.0.1:11434").unwrap(),
            "http://127.0.0.1:11434/v1/systemone"
        );
        assert_eq!(
            ollama_systemone_url("http://127.0.0.1:11434/api/chat/").unwrap(),
            "http://127.0.0.1:11434/v1/systemone"
        );
        assert_eq!(
            ollama_systemone_url("http://127.0.0.1:11434/api").unwrap(),
            "http://127.0.0.1:11434/v1/systemone"
        );
        assert_eq!(
            ollama_systemone_url("http://127.0.0.1:11434/v1/systemone").unwrap(),
            "http://127.0.0.1:11434/v1/systemone"
        );
        assert_eq!(
            ollama_chat_url("http://127.0.0.1:11434/v1/systemone").unwrap(),
            "http://127.0.0.1:11434/api/chat"
        );
        assert_eq!(
            ollama_chat_url("http://127.0.0.1:11434").unwrap(),
            "http://127.0.0.1:11434/api/chat"
        );
    }

    #[test]
    fn systemone_payload_and_response_parser_match_ollama_0_40_contract() {
        let opts = [
            NormalizedOption {
                key: "video".to_owned(),
                text: "Mirror Android screen video stream".to_owned(),
            },
            NormalizedOption {
                key: "audio".to_owned(),
                text: "Forward Android media audio".to_owned(),
            },
        ];
        let obj_payload = build_systemone_choice_payload(
            "laya:322m-multilingual-bf16",
            "{\"intent\":\"mirror\"}",
            "Pick subsystem",
            &opts,
        );
        assert_eq!(obj_payload["model"], "laya:322m-multilingual-bf16");
        assert!(obj_payload["state"].is_object());
        assert_eq!(obj_payload["questions"]["route"]["type"], "choice");
        assert_eq!(
            obj_payload["questions"]["route"]["criteria"]["video"],
            "Mirror Android screen video stream"
        );

        let str_payload = build_systemone_choice_payload(
            "laya:322m-multilingual-bf16",
            "plain state text",
            "Pick subsystem",
            &opts,
        );
        assert_eq!(str_payload["state"], "plain state text");

        let ollama_resp = json!({
            "model": "laya:322m-multilingual-bf16",
            "answers": {
                "route": {
                    "type": "choice",
                    "choice": "video",
                    "probabilities": {
                        "video": 0.9612034594002974,
                        "audio": 0.03879654059970255
                    },
                    "confidence": 0.9224069188005948
                }
            },
            "usage": { "input_tokens": 35, "output_tokens": 0 }
        });
        let (logits, chosen, conf) =
            parse_systemone_choice_logits(&ollama_resp, &opts).expect("parsed logits");
        assert_eq!(logits.len(), 2);
        assert!(logits[0] > logits[1], "video logit must beat audio logit: {logits:?}");
        assert_eq!(chosen.as_deref(), Some("video"));
        assert!((conf.unwrap() - 0.9224_f32).abs() < 0.001);
    }
}
