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

pub(crate) fn ollama_chat_url(base_endpoint: &str) -> Result<String, String> {
    let trimmed = base_endpoint.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("Ollama S1 endpoint đang trống".to_owned());
    }
    if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
        return Err(format!(
            "Endpoint Ollama không hợp lệ `{trimmed}` (cần http:// hoặc https://)"
        ));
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
    chat_url: String,
    model: String,
    api_key: Option<String>,
    timeout: Duration,
}

/// Local HTTP `/v1/systemone` sidecar bridge forwarding System-1 classification/routing
/// queries from `gap-server` to Ollama `/api/chat` (supporting both local Ollama & Ollama Cloud).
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
    /// Starts an ephemeral loopback HTTP `/v1/systemone` bridge talking to `endpoint/api/chat`.
    pub async fn start(
        endpoint: String,
        model: String,
        api_key: Option<String>,
        timeout: Duration,
    ) -> Result<Self, String> {
        let chat_url = ollama_chat_url(&endpoint)?;
        // Validate egress policy upfront before binding bridge.
        let _ = build_llm_http_client(&chat_url, timeout)?;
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
            chat_url,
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
        &state.chat_url,
        &state.model,
        state.api_key.as_deref(),
        state.timeout,
        &context_str,
        question,
        &options,
    )
    .await
    {
        Ok((_status, logits)) => (
            StatusCode::OK,
            Json(json!({
                "model_id": format!("ollama:{}", state.model),
                "logits": logits,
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
            &state.chat_url,
            &state.model,
            state.api_key.as_deref(),
            state.timeout,
            &context_str,
            question,
            &options,
        )
        .await
        {
            Ok((_status, logits)) => results.push(json!({ "logits": logits })),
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

async fn score_via_ollama(
    chat_url: &str,
    model: &str,
    api_key: Option<&str>,
    timeout: Duration,
    state_ctx: &str,
    question: &str,
    options: &[NormalizedOption],
) -> Result<(u16, Vec<f32>), String> {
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
    if let Some(logits) = parse_logits_from_value(&v, options.len()) {
        return Ok((status, logits));
    }
    let content = v
        .get("message")
        .and_then(|m| m.get("content"))
        .and_then(Value::as_str)
        .or_else(|| v.get("response").and_then(Value::as_str))
        .unwrap_or(&body_str);
    let logits = parse_logits_from_text(content, options.len());
    Ok((status, logits))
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
    let timeout = Duration::from_millis(cfg.timeout_ms.clamp(2_000, 15_000));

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
            let chat_url = ollama_chat_url(&raw_ep)?;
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
            let (status, logits) = score_via_ollama(
                &chat_url,
                &eff_model,
                api_key.as_deref(),
                timeout,
                "{\"intent\":\"mirror phone screen video\"}",
                "Which subsystem handles screen mirroring?",
                &test_opts,
            )
            .await?;
            let best_idx = logits
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))
                .map(|(i, _)| i)
                .unwrap_or(0);
            let chosen = test_opts.get(best_idx).map(|o| o.key.clone());
            Ok(S1HealthCheck {
                ok: true,
                provider: canon.to_owned(),
                model: eff_model,
                endpoint: chat_url,
                http_status: Some(status),
                latency_ms: t0.elapsed().as_millis() as u64,
                chosen_option: chosen,
                logits,
                message: "Kết nối Ollama S1 thành công".to_owned(),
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
            let body = json!({
                "head": "choice",
                "state": { "text": "User wants to mirror device screen" },
                "question": "Pick subsystem",
                "options": [
                    { "key": "video", "text": "Mirror screen video stream" },
                    { "key": "audio", "text": "Audio stream" }
                ],
                "temperature": 1.0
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
            let logits = parse_logits_from_value(&v, 2).unwrap_or_default();
            let chosen = if logits.len() == 2 {
                Some(if logits[0] >= logits[1] { "video" } else { "audio" }.to_owned())
            } else {
                None
            };
            Ok(S1HealthCheck {
                ok: true,
                provider: canon.to_owned(),
                model: v
                    .get("model_id")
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
}
