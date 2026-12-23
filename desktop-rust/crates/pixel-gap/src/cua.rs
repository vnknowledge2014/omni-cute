//! GraphProtocol GAP `v2.0.1` Semantic-First Computer Use (`CUA-001`..`CUA-016`) helpers:
//! - Browser (`gap-ngc-browser`) and Desktop (`gap-ngc-computer`) branch configuration
//! - Cooperative `CuaSessionControl` (`KillSwitch` + bounded action budget, `CUA-010`)
//! - Secret-free `env://` `SecretRef` resolution (`CUA-005`, `INV-15`)
//! - Deterministic macro distillation (`CUA-012`)
//! - `gap doctor` CUA & runtime diagnostics (`CUA-016`)

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use gap_core::config::{
    BranchProtocol, DEFAULT_CUA_DENIED_APPS, GapConfig, MAX_CUA_MAX_ACTIONS_PER_SESSION,
    MAX_CUA_MAX_SCREENSHOT_BYTES, Profile, has_forbidden_cua_scheme,
};
use serde::{Deserialize, Serialize};

/// Supported GraphProtocol GAP specification version targeted by Omni-Cute.
pub const GAP_PROTOCOL_VERSION: &str = "2.0.1";

/// Pending GAP ApprovalGate item extracted from GraphQL `errors[]`, `pendingApproval(s)`,
/// or `gap { tasks(filter: { state: [INPUT_REQUIRED] }) }` responses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GapPendingApproval {
    pub task_id: String,
    pub approval_id: String,
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub side_effect: String,
}

fn parse_approval_required_error_message(msg: &str) -> Option<(String, String, String)> {
    // Format from GAP v2.0.1 `direct_mutation.rs`:
    //   approval required for `<op>` (taskId=<tid>, approvalId=<aid>)
    let tid_marker = "taskId=";
    let aid_marker = "approvalId=";
    let tid_start = msg.find(tid_marker)? + tid_marker.len();
    let tid_rest = &msg[tid_start..];
    let tid_end = tid_rest
        .find([',', ')', ' ', '\n'])
        .unwrap_or(tid_rest.len());
    let task_id = tid_rest[..tid_end].trim().to_owned();

    let aid_start = msg.find(aid_marker)? + aid_marker.len();
    let aid_rest = &msg[aid_start..];
    let aid_end = aid_rest
        .find([',', ')', ' ', '\n'])
        .unwrap_or(aid_rest.len());
    let approval_id = aid_rest[..aid_end].trim().to_owned();

    if task_id.is_empty() || approval_id.is_empty() {
        return None;
    }

    let action = if let Some(first_bt) = msg.find('`') {
        let after = &msg[first_bt + 1..];
        after
            .find('`')
            .map(|end| after[..end].trim().to_owned())
            .unwrap_or_default()
    } else {
        String::new()
    };

    Some((task_id, approval_id, action))
}

fn push_unique_pending_approval(
    out: &mut Vec<GapPendingApproval>,
    seen: &mut BTreeSet<(String, String)>,
    item: GapPendingApproval,
) {
    if item.task_id.is_empty() || item.approval_id.is_empty() {
        return;
    }
    let key = (item.task_id.clone(), item.approval_id.clone());
    if seen.insert(key) {
        out.push(item);
    }
}

fn extract_approval_from_task_obj(
    task: &serde_json::Map<String, serde_json::Value>,
    out: &mut Vec<GapPendingApproval>,
    seen: &mut BTreeSet<(String, String)>,
) {
    let fallback_tid = task
        .get("id")
        .or_else(|| task.get("taskId"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or("")
        .trim();

    if let Some(pa) = task.get("pendingApproval").and_then(serde_json::Value::as_object) {
        let task_id = pa
            .get("taskId")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(fallback_tid)
            .to_owned();
        let approval_id = pa
            .get("approvalId")
            .or_else(|| pa.get("id"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .trim()
            .to_owned();
        push_unique_pending_approval(
            out,
            seen,
            GapPendingApproval {
                task_id,
                approval_id,
                action: pa
                    .get("action")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                summary: pa
                    .get("summary")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                side_effect: pa
                    .get("sideEffect")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("IRREVERSIBLE")
                    .to_owned(),
            },
        );
    }

    if let Some(arr) = task
        .get("pendingApprovals")
        .and_then(serde_json::Value::as_array)
    {
        for raw in arr {
            if let Some(pa) = raw.as_object() {
                let task_id = pa
                    .get("taskId")
                    .and_then(serde_json::Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(fallback_tid)
                    .to_owned();
                let approval_id = pa
                    .get("approvalId")
                    .or_else(|| pa.get("id"))
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_owned();
                push_unique_pending_approval(
                    out,
                    seen,
                    GapPendingApproval {
                        task_id,
                        approval_id,
                        action: pa
                            .get("action")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or("")
                            .to_owned(),
                        summary: pa
                            .get("summary")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or("")
                            .to_owned(),
                        side_effect: pa
                            .get("sideEffect")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or("IRREVERSIBLE")
                            .to_owned(),
                    },
                );
            }
        }
    }
}

/// Extracts **every** pending GAP ApprovalGate item from a GraphQL or A2A JSON payload
/// (`pendingApprovals[]`, `pendingApproval`, `data.gap.tasks.nodes[]`, `result.task`,
/// `artifacts[].parts[].data`, and **all** `errors[]` carrying `GAP_APPROVAL_REQUIRED`).
/// Deduplicates by `(task_id, approval_id)` and never drops items via `.first()`.
#[must_use]
pub fn extract_all_pending_approvals(payload: &serde_json::Value) -> Vec<GapPendingApproval> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    collect_pending_approvals_recursive(payload, &mut out, &mut seen);
    out
}

fn collect_pending_approvals_recursive(
    val: &serde_json::Value,
    out: &mut Vec<GapPendingApproval>,
    seen: &mut BTreeSet<(String, String)>,
) {
    let Some(obj) = val.as_object() else {
        return;
    };

    extract_approval_from_task_obj(obj, out, seen);

    if let Some(errs) = obj.get("errors").and_then(serde_json::Value::as_array) {
        for err in errs {
            let code = err
                .pointer("/extensions/code")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            let msg = err
                .get("message")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            if (code == "GAP_APPROVAL_REQUIRED"
                || code == "APPROVAL_REQUIRED"
                || msg.contains("approval required for"))
                && let Some((task_id, approval_id, action)) =
                    parse_approval_required_error_message(msg)
            {
                push_unique_pending_approval(
                    out,
                    seen,
                    GapPendingApproval {
                        task_id,
                        approval_id,
                        action,
                        summary: msg.to_owned(),
                        side_effect: "IRREVERSIBLE".to_owned(),
                    },
                );
            }
        }
    }

    if let Some(nodes) = val
        .pointer("/data/gap/tasks/nodes")
        .and_then(serde_json::Value::as_array)
    {
        for node in nodes {
            if let Some(t) = node.as_object() {
                extract_approval_from_task_obj(t, out, seen);
            }
        }
    }

    for ptr in [
        "/data/gap/task",
        "/data/gap/submitTask",
        "/data/gap/runPipeline",
        "/data/gap/decideApproval",
        "/result/task",
    ] {
        if let Some(sub) = val.pointer(ptr) {
            collect_pending_approvals_recursive(sub, out, seen);
        }
    }

    if let Some(artifacts) = obj.get("artifacts").and_then(serde_json::Value::as_array) {
        for art in artifacts {
            if let Some(parts) = art.get("parts").and_then(serde_json::Value::as_array) {
                for part in parts {
                    if let Some(data) = part.get("data") {
                        collect_pending_approvals_recursive(data, out, seen);
                    }
                }
            }
        }
    }
}

/// Checks whether a prompt string looks like a GraphQL / GAP-QL document
/// (stripping leading whitespace and `# ...` comments).
#[must_use]
pub fn looks_like_graphql_document(raw: &str) -> bool {
    let mut rest = raw.trim_start();
    loop {
        if let Some(after_hash) = rest.strip_prefix('#') {
            rest = after_hash
                .split_once('\n')
                .map_or("", |(_, tail)| tail)
                .trim_start();
            continue;
        }
        break;
    }
    if rest.starts_with('{') {
        return true;
    }
    for kw in ["query", "mutation", "subscription", "fragment"] {
        if let Some(after) = rest.strip_prefix(kw)
            && after
                .chars()
                .next()
                .is_some_and(|c| c.is_whitespace() || c == '{' || c == '(')
        {
            return true;
        }
    }
    false
}

/// Default bounded actions allowed per CUA session (`CUA-010`).
pub const DEFAULT_CUA_MAX_ACTIONS: u32 = 100;

/// Default maximum screenshot payload size (`2 MiB`, `CUA-007`).
pub const DEFAULT_CUA_SCREENSHOT_BYTES: u32 = 2 * 1024 * 1024;

/// Configuration for the optional embedded `gap-ngc-browser` branch (`CUA-001`..`CUA-007`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GapBrowserCuaConfig {
    pub enabled: bool,
    pub cdp_endpoint: String,
    pub allowed_hosts: Vec<String>,
    pub webmcp_enabled: bool,
    pub allow_screenshots: bool,
    pub allow_set_of_mark: bool,
    pub max_screenshot_bytes: u32,
    pub max_actions_per_session: u32,
    pub mask_sensitive_fields: bool,
    pub require_approval_for_destructive: bool,
    pub session_timeout_ms: u32,
}

impl Default for GapBrowserCuaConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            cdp_endpoint: "ws://127.0.0.1:9222/devtools/browser".to_owned(),
            allowed_hosts: Vec::new(),
            webmcp_enabled: true,
            allow_screenshots: false,
            allow_set_of_mark: false,
            max_screenshot_bytes: DEFAULT_CUA_SCREENSHOT_BYTES,
            max_actions_per_session: DEFAULT_CUA_MAX_ACTIONS,
            mask_sensitive_fields: true,
            require_approval_for_destructive: true,
            session_timeout_ms: 30_000,
        }
    }
}

/// Configuration for the optional embedded `gap-ngc-computer` branch (`CUA-001`..`CUA-010`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GapComputerCuaConfig {
    pub enabled: bool,
    pub isolation: String,
    pub driver: String,
    pub allow_local_desktop: bool,
    pub allowed_apps: Vec<String>,
    pub denied_apps: Vec<String>,
    pub sandbox_endpoint: Option<String>,
    pub allow_screenshots: bool,
    pub allow_set_of_mark: bool,
    pub max_screenshot_bytes: u32,
    pub max_actions_per_session: u32,
    pub mask_sensitive_fields: bool,
    pub require_approval_for_destructive: bool,
    pub session_timeout_ms: u32,
}

impl Default for GapComputerCuaConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            isolation: "sandboxed".to_owned(),
            driver: "sandboxed".to_owned(),
            allow_local_desktop: false,
            allowed_apps: vec!["Notes".to_owned()],
            denied_apps: Vec::new(),
            sandbox_endpoint: None,
            allow_screenshots: false,
            allow_set_of_mark: false,
            max_screenshot_bytes: DEFAULT_CUA_SCREENSHOT_BYTES,
            max_actions_per_session: DEFAULT_CUA_MAX_ACTIONS,
            mask_sensitive_fields: true,
            require_approval_for_destructive: true,
            session_timeout_ms: 30_000,
        }
    }
}

/// Point-in-time snapshot of [`CuaSessionControl`] state exposed over GraphQL and `/a2a`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CuaStatusSnapshot {
    pub gap_version: String,
    pub kill_switch_triggered: bool,
    pub reason: String,
    pub actions_used: u32,
    pub max_actions: u32,
}

/// Shared cooperative kill switch and bounded session action counter (`CUA-010`, `INV-12`).
///
/// Wraps `gap_ngc_computer::KillSwitch` while supporting operator-initiated reset between runs.
#[derive(Clone, Debug)]
pub struct CuaSessionControl {
    kill_switch: Arc<Mutex<gap_ngc_computer::KillSwitch>>,
    triggered: Arc<AtomicBool>,
    kill_reason: Arc<Mutex<Option<String>>>,
    actions_used: Arc<AtomicU32>,
    max_actions: u32,
}

impl Default for CuaSessionControl {
    fn default() -> Self {
        Self::new(DEFAULT_CUA_MAX_ACTIONS)
    }
}

impl CuaSessionControl {
    /// Creates a new [`CuaSessionControl`] with `max_actions` clamped to GAP spec bounds (`1..=10_000`).
    #[must_use]
    pub fn new(max_actions: u32) -> Self {
        let bounded = max_actions.clamp(1, MAX_CUA_MAX_ACTIONS_PER_SESSION);
        Self {
            kill_switch: Arc::new(Mutex::new(gap_ngc_computer::KillSwitch::new())),
            triggered: Arc::new(AtomicBool::new(false)),
            kill_reason: Arc::new(Mutex::new(None)),
            actions_used: Arc::new(AtomicU32::new(0)),
            max_actions: bounded,
        }
    }

    /// Triggers the cooperative kill switch and latches any active `gap-ngc-computer` switch.
    pub fn trigger(&self, reason: &str) {
        let clean = reason.trim();
        let stored = if clean.is_empty() {
            "operator kill switch triggered".to_owned()
        } else {
            clean.to_owned()
        };
        if let Ok(mut slot) = self.kill_reason.lock() {
            *slot = Some(stored);
        }
        if let Ok(sw) = self.kill_switch.lock() {
            sw.trigger();
        }
        self.triggered.store(true, Ordering::Release);
    }

    /// Clears the kill switch, replaces the underlying latching `KillSwitch`, and resets the action counter.
    pub fn reset(&self) {
        self.triggered.store(false, Ordering::Release);
        if let Ok(mut slot) = self.kill_reason.lock() {
            *slot = None;
        }
        if let Ok(mut sw) = self.kill_switch.lock() {
            *sw = gap_ngc_computer::KillSwitch::new();
        }
        self.actions_used.store(0, Ordering::Release);
    }

    /// Returns `true` when the kill switch is active.
    #[must_use]
    pub fn is_triggered(&self) -> bool {
        self.triggered.load(Ordering::Acquire)
    }

    /// Returns the human-readable trigger reason if active.
    #[must_use]
    pub fn reason(&self) -> Option<String> {
        self.kill_reason
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Returns the current number of mutating actions consumed in this session.
    #[must_use]
    pub fn actions_used(&self) -> u32 {
        self.actions_used.load(Ordering::Acquire)
    }

    /// Returns the configured maximum mutating actions per session.
    #[must_use]
    pub const fn max_actions(&self) -> u32 {
        self.max_actions
    }

    /// Checks kill switch & budget and atomically consumes one action slot (`CUA-010`).
    pub fn consume_action(&self) -> Result<u32, String> {
        if self.is_triggered() {
            let reason = self
                .reason()
                .unwrap_or_else(|| "operator kill switch active".to_owned());
            return Err(format!("KillSwitch active: {reason} (CUA-010)"));
        }
        loop {
            let cur = self.actions_used.load(Ordering::Acquire);
            if cur >= self.max_actions {
                return Err(format!(
                    "CUA session action budget exhausted ({cur}/{}) (CUA-010)",
                    self.max_actions
                ));
            }
            if self
                .actions_used
                .compare_exchange_weak(cur, cur + 1, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                return Ok(cur + 1);
            }
        }
    }

    /// Captures a JSON-serializable status snapshot.
    #[must_use]
    pub fn status_snapshot(&self) -> CuaStatusSnapshot {
        CuaStatusSnapshot {
            gap_version: GAP_PROTOCOL_VERSION.to_owned(),
            kill_switch_triggered: self.is_triggered(),
            reason: self.reason().unwrap_or_default(),
            actions_used: self.actions_used(),
            max_actions: self.max_actions,
        }
    }
}

/// Strictly resolves an `env://<VAR>` secret reference (`CUA-005`, `INV-15`).
///
/// Rejects raw plaintext values, non-`env://` schemes, and invalid variable identifiers.
/// Returns `(var_name, secret_value)` and never echoes secret material in error messages.
pub fn resolve_secret_ref(secret_ref: &str) -> Result<(String, String), String> {
    let trimmed = secret_ref.trim();
    let Some(var_name) = trimmed.strip_prefix("env://") else {
        return Err(
            "secretRef must use `env://<VAR_NAME>` format; raw plaintext secrets are forbidden (CUA-005, INV-15)"
                .to_owned(),
        );
    };
    let mut chars = var_name.chars();
    let Some(first) = chars.next() else {
        return Err("secretRef `env://` variable name must not be empty (CUA-005)".to_owned());
    };
    if !(first.is_ascii_alphabetic() || first == '_')
        || !chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return Err(format!(
            "secretRef variable name `{var_name}` contains invalid characters (CUA-005)"
        ));
    }
    let val = std::env::var(var_name).map_err(|_| {
        format!("secretRef environment variable `{var_name}` is not set (CUA-005)")
    })?;
    if val.is_empty() {
        return Err(format!(
            "secretRef environment variable `{var_name}` is empty (CUA-005)"
        ));
    }
    Ok((var_name.to_owned(), val))
}

/// Single deterministic, secret-free step recorded for macro distillation (`CUA-012`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CuaMacroStep {
    pub action: String,
    pub target: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
}

/// Replayable deterministic macro compiled from verified Android automation steps (`CUA-012`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompiledAndroidMacro {
    pub macro_id: String,
    pub name: String,
    pub device_id: String,
    pub blake3_digest: String,
    pub step_count: usize,
    pub steps: Vec<CuaMacroStep>,
    pub secret_free: bool,
}

fn is_secret_action_or_target(step: &CuaMacroStep) -> bool {
    let act = step.action.to_ascii_lowercase();
    if act.contains("secret") || act.contains("password") || act.contains("killswitch") {
        return true;
    }
    if let Some(val) = step.value.as_deref() {
        let lower = val.to_ascii_lowercase();
        if lower.starts_with("env://") {
            return true;
        }
    }
    false
}

/// Distills a sequence of recorded Android steps into a deterministic, secret-free macro (`CUA-012`).
pub fn compile_android_macro(
    device_id: &str,
    name: &str,
    trace: &[CuaMacroStep],
) -> Result<CompiledAndroidMacro, String> {
    let clean_name = name.trim();
    if clean_name.is_empty() {
        return Err("macro `name` must not be empty (CUA-012)".to_owned());
    }
    let clean_steps: Vec<CuaMacroStep> = trace
        .iter()
        .filter(|step| !is_secret_action_or_target(step))
        .cloned()
        .collect();
    let canonical = serde_json::json!({
        "version": GAP_PROTOCOL_VERSION,
        "deviceId": device_id,
        "name": clean_name,
        "steps": &clean_steps,
    });
    let canonical_bytes = serde_json::to_vec(&canonical).map_err(|e| e.to_string())?;
    let digest = blake3::hash(&canonical_bytes).to_hex().to_string();
    let macro_id = format!("macro-{}", &digest[..12]);
    Ok(CompiledAndroidMacro {
        macro_id,
        name: clean_name.to_owned(),
        device_id: device_id.to_owned(),
        blake3_digest: digest,
        step_count: clean_steps.len(),
        steps: clean_steps,
        secret_free: true,
    })
}

/// Single diagnostic entry emitted by [`run_gap_doctor`] (`CUA-016`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GapDoctorCheck {
    pub name: String,
    pub ok: bool,
    pub severity: String,
    pub detail: String,
}

/// Optional live Native Rust ADB Control-Plane diagnostics attached to [`run_gap_doctor_with_adb`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AdbDoctorContext {
    pub enabled: bool,
    pub owner: String,
    pub mode: String,
    pub uds_active: bool,
    pub tcp_5037_bound: bool,
    pub policy_hook_mounted: bool,
    pub cedar_profile: String,
    pub bloom_checks: u64,
    pub bloom_hits: u64,
    pub bloom_rotations: u64,
    pub blocked_by_policy: u64,
}

/// Aggregated GAP `v1.5.1` doctor report mirroring `gap doctor` (`CUA-016`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GapDoctorReport {
    pub gap_version: String,
    pub ok: bool,
    pub passed: usize,
    pub failed: usize,
    pub warnings: usize,
    pub checks: Vec<GapDoctorCheck>,
}

const APP_SUFFIXES: &[&str] = &[".app", ".exe", ".com", ".bat", ".cmd", ".sh"];

fn strip_app_suffixes(mut token: &str) -> &str {
    loop {
        let mut stripped_any = false;
        for suffix in APP_SUFFIXES {
            if let Some(rest) = token.strip_suffix(suffix) {
                token = rest;
                stripped_any = true;
                break;
            }
        }
        if !stripped_any {
            return token;
        }
    }
}

fn normalize_app_token(raw: &str) -> String {
    let trimmed = raw.trim().to_ascii_lowercase();
    let cleaned = trimmed.trim_end_matches(['/', '\\']);
    let base = cleaned.rsplit(['/', '\\']).next().unwrap_or(cleaned);
    strip_app_suffixes(base).to_owned()
}

fn normalized_app_segments(raw: &str) -> Vec<String> {
    let trimmed = raw.trim().to_ascii_lowercase();
    let cleaned = trimmed.trim_end_matches(['/', '\\']);
    cleaned
        .split(['/', '\\'])
        .map(strip_app_suffixes)
        .filter(|seg| !seg.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

/// Allowed Android `/system/bin/cmd <service>` subcommands (distinct from Windows `cmd.exe`).
const ALLOWED_ANDROID_CMD_SERVICES: &[&str] = &[
    "wifi",
    "overlay",
    "package",
    "activity",
    "window",
    "statusbar",
    "notification",
    "clipboard",
    "deviceidle",
    "power",
    "appops",
    "settings",
    "shortcut",
    "input_method",
    "display",
    "audio",
    "media_session",
];

/// Additional secret-manager / vault identifiers blocked unconditionally under M20 ADB hygiene.
const EXTRA_DENIED_SECRET_MANAGERS: &[&str] = &[
    "onepassword",
    "agilebits",
    "authenticator",
    "authy",
    "protonpass",
    "nordpass",
    "enpass",
    "roboform",
    "vaultwarden",
];

fn strip_adb_service_prefix(svc: &str) -> &str {
    let s = svc.trim();
    if let Some(rest) = s.strip_prefix("shell:") {
        return rest.trim();
    }
    if let Some(rest) = s.strip_prefix("shell,") {
        if let Some((_, body)) = rest.split_once(':') {
            return body.trim();
        }
    }
    if let Some(rest) = s.strip_prefix("exec:") {
        return rest.trim();
    }
    if let Some(rest) = s.strip_prefix("abb:") {
        return rest.trim();
    }
    if let Some(rest) = s.strip_prefix("abb_exec:") {
        return rest.trim();
    }
    s
}

fn deescape_posix_shell_token(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            if let Some(next) = chars.next() {
                out.push(next);
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn clean_shell_token(raw: &str) -> String {
    let trimmed = raw
        .trim_matches(|c: char| {
            matches!(
                c,
                '\'' | '"' | '`' | '(' | ')' | '{' | '}' | ';' | ',' | '$'
            )
        })
        .to_ascii_lowercase();
    deescape_posix_shell_token(&trimmed)
}

/// Normalizes a Unix path by collapsing repeated `//`, removing `/./` segments, and resolving `..`.
fn normalize_unix_path(raw: &str) -> String {
    let unescaped = deescape_posix_shell_token(
        raw.trim_matches(|c: char| matches!(c, '\'' | '"' | ';' | ',' | ')' | '(')),
    )
    .to_ascii_lowercase();
    let absolute = unescaped.starts_with('/');
    let mut stack: Vec<&str> = Vec::new();
    for part in unescaped.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                let _ = stack.pop();
            }
            seg => stack.push(seg),
        }
    }
    if absolute {
        format!("/{}", stack.join("/"))
    } else {
        stack.join("/")
    }
}

/// Extracts and normalizes all Unix path-like substrings (including `of=/dev/mmcblk0`,
/// `sync:SEND:/data/./data/...`, and quoted/escaped arguments) for canonical M20 prefix checks.
fn extract_normalized_unix_paths(text: &str) -> Vec<String> {
    let mut paths = Vec::new();
    for piece in text.split(|c: char| {
        c.is_whitespace() || matches!(c, ';' | '|' | '&' | '\n' | '\r' | '`' | '\'' | '"')
    }) {
        let p = piece.trim();
        if p.is_empty() {
            continue;
        }
        // Check whole token and any suffix after `=` (e.g., `of=/dev/mmcblk0`) or `:` (e.g., `sync:SEND:/data/./data/x`).
        if p.contains('/') {
            paths.push(normalize_unix_path(p));
        }
        if let Some((_, rhs)) = p.split_once('=')
            && rhs.contains('/')
        {
            paths.push(normalize_unix_path(rhs));
        }
        if let Some(idx) = p.find('/') {
            paths.push(normalize_unix_path(&p[idx..]));
        }
    }
    paths
}

fn token_basename(tok: &str) -> &str {
    tok.rsplit(['/', '\\']).next().unwrap_or(tok)
}

fn contains_shell_token_pair(tokens: &[String], first: &str, second: &str) -> bool {
    tokens
        .windows(2)
        .any(|w| token_basename(&w[0]) == first && w[1] == second)
}

/// Checks whether `cmd` appears in `tokens` followed (possibly after flags like `--user 0` or `-k`)
/// by any subcommand in `forbidden_subs`.
fn contains_cmd_with_flagged_subcommand(
    tokens: &[String],
    cmd: &str,
    forbidden_subs: &[&str],
) -> bool {
    for (idx, tok) in tokens.iter().enumerate() {
        if token_basename(tok) == cmd {
            for arg in &tokens[idx + 1..] {
                if forbidden_subs.contains(&arg.as_str()) {
                    return true;
                }
            }
        }
    }
    false
}

/// M20 ADB transport & shell hygiene detector shared by [`crate::policy::GapAdbPolicyHook`].
///
/// Unconditionally rejects:
/// - Privileged/irreversible wire ADB services (`root:`, `remount`, `disable-verity`,
///   `reboot:bootloader`, `reboot:recovery`, `sideload:`, `backup:`, `restore:`, `flashing:`)
/// - Destructive Android shell primitives (`pm [--user N] uninstall|clear|disable|hide`,
///   `cmd package [--user N] uninstall|clear|disable|hide`, `cmd lock_settings`,
///   `cmd device_policy`, `reboot bootloader`/`recovery`, `locksettings`, `dpm`,
///   `settings [--user N] put global`/`secure`, `settings delete`, `su`, `magisk`,
///   `factory reset`, `master_clear` / `android.intent.action.MASTER_CLEAR`,
///   `android.intent.action.FACTORY_RESET`, recursive `rm -rf` or `rm` targeting outside
///   `/data/local/tmp/` or containing `..`), including backslash-escape (`p\m`), single-`&`,
///   `\r`, `$(...)`, and backtick smuggling attempts
/// - Sensitive system/ADB credential paths & raw block devices (canonicalized to defeat `//` and
///   `/./` tricks: `/data/system`, `/data/misc/adb`, `adb_keys`, `/dev/block`, `/dev/mmcblk`,
///   `/system/priv-app`, `/system/xbin`, `/vendor/bin`, `/etc/hosts`) in shell or `sync:`
/// - M20 path-segment & multi-suffix bypasses referencing denied secret managers / desktop shells
///   from [`DEFAULT_CUA_DENIED_APPS`] (e.g. `/Applications/1Password.app/Contents/MacOS/helper`,
///   `terminal.exe.bat`, `bitwarden`, `keepassxc`) while preserving benign Android `cmd <service>`
///   and Studio/Omni-Cute automation (`input`, `am start`, `pm install`, `rm -f /data/local/tmp/...`).
#[must_use]
pub fn detect_m20_adb_violation(service: &str, command_summary: &str) -> Option<String> {
    let svc_trim = service.trim();
    let svc_lower = svc_trim.to_ascii_lowercase();
    let sum_lower = command_summary.trim().to_ascii_lowercase();

    // 1. Privileged / irreversible wire ADB services.
    for forbidden_wire in [
        "root:",
        "unroot:",
        "remount:",
        "remount",
        "disable-verity:",
        "disable-verity",
        "enable-verity:",
        "reboot:bootloader",
        "reboot:recovery",
        "reboot:fastboot",
        "reboot:sideload",
        "reboot:edl",
        "sideload:",
        "backup:",
        "restore:",
        "flashing:",
    ] {
        let exact_or_prefix = if forbidden_wire.ends_with(':') {
            svc_lower.starts_with(forbidden_wire)
        } else {
            svc_lower == forbidden_wire || svc_lower.starts_with(&format!("{forbidden_wire}:"))
        };
        if exact_or_prefix {
            return Some(format!(
                "M20-ADB: privileged/irreversible ADB service `{forbidden_wire}` denied"
            ));
        }
    }

    // 2. Inspect both wire service body and command summary (including canonicalized paths) for
    //    sensitive system/ADB paths, raw block devices, and factory-reset broadcast actions.
    let body = strip_adb_service_prefix(svc_trim);
    let body_lower = body.to_ascii_lowercase();
    let combined = if sum_lower.is_empty() || sum_lower == svc_lower {
        body_lower.clone()
    } else {
        format!("{body_lower} {sum_lower}")
    };
    let deescaped_combined = deescape_posix_shell_token(&combined);
    let mut norm_paths = extract_normalized_unix_paths(svc_trim);
    norm_paths.extend(extract_normalized_unix_paths(&combined));

    for factory_action in [
        "android.intent.action.master_clear",
        "android.intent.action.factory_reset",
    ] {
        if svc_lower.contains(factory_action) || deescaped_combined.contains(factory_action) {
            return Some(format!(
                "M20-ADB: destructive broadcast action `{factory_action}` denied"
            ));
        }
    }

    for sensitive_path in [
        "/data/system",
        "/data/misc/adb",
        "adb_keys",
        "/dev/block",
        "/dev/mmcblk",
        "/system/priv-app",
        "/system/xbin",
        "/vendor/bin",
        "/etc/hosts",
    ] {
        if svc_lower.contains(sensitive_path)
            || combined.contains(sensitive_path)
            || deescaped_combined.contains(sensitive_path)
            || norm_paths.iter().any(|p| p.contains(sensitive_path))
        {
            return Some(format!(
                "M20-ADB: access to protected system/credential path `{sensitive_path}` denied"
            ));
        }
    }

    // `sync:SEND` targeting system/vendor/data partitions outside `/data/local/tmp/` (with canonicalized paths).
    if svc_lower.starts_with("sync:send") || svc_lower.starts_with("sync:snd2") {
        if svc_lower.contains("..") || combined.contains("..") {
            return Some("M20-ADB: path traversal `..` in sync write denied".to_owned());
        }
        for bad_prefix in [
            "/system",
            "/vendor",
            "/product",
            "/apex",
            "/data/data",
            "/data/user",
        ] {
            let bad_slash = format!("{bad_prefix}/");
            if svc_lower.contains(&bad_slash)
                || combined.contains(&bad_slash)
                || norm_paths
                    .iter()
                    .any(|p| p == bad_prefix || p.starts_with(&bad_slash))
            {
                return Some(format!(
                    "M20-ADB: sync write to protected partition `{bad_slash}` denied"
                ));
            }
        }
    }

    // 3. Tokenize shell segments across `;`, `&&`, `&`, `||`, `|`, `\n`, `\r`, `` ` ``, `$(`
    //    to inspect every subcommand cleanly (including single-`&` without spaces!).
    let mut denied_apps: BTreeSet<String> = DEFAULT_CUA_DENIED_APPS
        .iter()
        .map(|s| normalize_app_token(s))
        .collect();
    for extra in EXTRA_DENIED_SECRET_MANAGERS {
        denied_apps.insert((*extra).to_owned());
    }

    for clause in body
        .split([';', '|', '&', '\n', '\r', '`'])
        .flat_map(|c| c.split("$("))
    {
        let raw_tokens: Vec<&str> = clause.split_whitespace().collect();
        if raw_tokens.is_empty() {
            continue;
        }
        let tokens: Vec<String> = raw_tokens.iter().map(|t| clean_shell_token(t)).collect();
        let basenames: Vec<&str> = tokens.iter().map(|t| token_basename(t)).collect();

        // Check destructive `pm` subcommands (flag-tolerant: catches `pm --user 0 uninstall`, `p\m uninstall`, `/system/bin/pm clear`).
        if contains_cmd_with_flagged_subcommand(
            &tokens,
            "pm",
            &["uninstall", "clear", "disable", "disable-user", "hide"],
        ) {
            return Some(format!(
                "M20-ADB: destructive package manager command `{}` denied",
                tokens.iter().take(3).cloned().collect::<Vec<_>>().join(" ")
            ));
        }

        // Check destructive `cmd` binder invocations (`cmd lock_settings`, `cmd device_policy`,
        // `cmd package [--user 0] uninstall|clear|disable|hide`, `cmd settings ...`).
        for (idx, b) in basenames.iter().enumerate() {
            if *b == "cmd" {
                let rest = &tokens[idx + 1..];
                let svc_arg = rest.first().map(String::as_str);
                if matches!(svc_arg, Some("lock_settings" | "device_policy")) {
                    return Some(format!(
                        "M20-ADB: privileged binder service `cmd {}` denied",
                        svc_arg.unwrap_or("")
                    ));
                }
                if svc_arg == Some("package")
                    && rest.iter().skip(1).any(|a| {
                        matches!(
                            a.as_str(),
                            "uninstall" | "clear" | "disable" | "disable-user" | "hide"
                        )
                    })
                {
                    return Some("M20-ADB: destructive `cmd package` mutation denied".to_owned());
                }
                if svc_arg == Some("settings") {
                    let has_put = rest.iter().skip(1).any(|a| a == "put");
                    let has_sens = rest
                        .iter()
                        .skip(1)
                        .any(|a| matches!(a.as_str(), "global" | "secure"));
                    let has_del = rest.iter().skip(1).any(|a| a == "delete");
                    if (has_put && has_sens) || has_del {
                        return Some(
                            "M20-ADB: sensitive `cmd settings` mutation denied".to_owned(),
                        );
                    }
                }
            }
        }

        if contains_shell_token_pair(&tokens, "reboot", "bootloader")
            || contains_shell_token_pair(&tokens, "reboot", "recovery")
            || contains_shell_token_pair(&tokens, "reboot", "fastboot")
            || contains_shell_token_pair(&tokens, "reboot", "edl")
            || basenames.iter().any(|b| *b == "reboot-bootloader")
        {
            return Some("M20-ADB: bootloader/recovery reboot denied".to_owned());
        }
        if basenames.iter().any(|b| {
            matches!(
                *b,
                "locksettings"
                    | "dpm"
                    | "su"
                    | "magisk"
                    | "supersu"
                    | "disable-verity"
                    | "remount"
                    | "master_clear"
                    | "wipe_data"
            )
        }) {
            return Some(format!(
                "M20-ADB: privileged/destructive shell primitive in `{}` denied",
                tokens[0]
            ));
        }

        // Flag-tolerant `settings` check (catches `settings --user 0 put global ...` and `settings --user 0 delete ...`).
        for (idx, b) in basenames.iter().enumerate() {
            if *b == "settings" {
                let rest = &tokens[idx + 1..];
                let has_put = rest.iter().any(|a| a == "put");
                let has_sens = rest
                    .iter()
                    .any(|a| matches!(a.as_str(), "global" | "secure"));
                let has_del = rest.iter().any(|a| a == "delete");
                if (has_put && has_sens) || has_del {
                    return Some("M20-ADB: sensitive Android settings mutation denied".to_owned());
                }
            }
        }

        if contains_shell_token_pair(&tokens, "factory", "reset") {
            return Some("M20-ADB: factory reset command denied".to_owned());
        }

        // Strict `rm` hygiene: allow ONLY non-recursive `rm` inside `/data/local/tmp/` with no `..`
        // (normalized to defeat `/data//local/tmp/../../system` or `/data/./local/...`).
        if let Some(rm_pos) = basenames.iter().position(|b| *b == "rm") {
            let rm_args = &tokens[rm_pos + 1..];
            let mut saw_path = false;
            for arg in rm_args {
                if arg.starts_with('-') {
                    if arg == "--recursive"
                        || (!arg.starts_with("--") && (arg.contains('r') || arg.contains('R')))
                    {
                        return Some("M20-ADB: recursive `rm -r/-rf` denied".to_owned());
                    }
                    continue;
                }
                saw_path = true;
                let norm = normalize_unix_path(arg);
                if arg.contains("..") || !norm.starts_with("/data/local/tmp/") {
                    return Some(format!(
                        "M20-ADB: `rm` target `{arg}` outside `/data/local/tmp/` denied"
                    ));
                }
            }
            if !saw_path {
                return Some("M20-ADB: `rm` without explicit `/data/local/tmp/` path denied".to_owned());
            }
        }

        // M20 path-segment + multi-suffix hygiene across every token (checking BOTH raw token for
        // Windows `\` path segments AND de-escaped token for POSIX `\` obfuscation!).
        for (idx, raw_tok) in raw_tokens.iter().enumerate() {
            let raw_trimmed = raw_tok
                .trim_matches(|c: char| {
                    matches!(
                        c,
                        '\'' | '"' | '`' | '(' | ')' | '{' | '}' | ';' | ',' | '$'
                    )
                })
                .to_ascii_lowercase();
            let cleaned = clean_shell_token(raw_tok);
            if cleaned.is_empty() {
                continue;
            }
            // Allow benign Android binder `cmd <allowed_service>` (NOT `cmd.exe` / `cmd.bat` / `/bin/cmd`).
            if idx == 0
                && cleaned == "cmd"
                && raw_trimmed == "cmd"
                && tokens
                    .get(1)
                    .is_some_and(|sub| ALLOWED_ANDROID_CMD_SERVICES.contains(&sub.as_str()))
            {
                continue;
            }
            // Allow bare POSIX `sh` only if it isn't a multi-suffix/desktop bypass like `sh.exe` or `bash`,
            // while still checking all subsequent arguments of that clause.
            if cleaned == "sh" && raw_trimmed == "sh" {
                continue;
            }
            // Inspect BOTH raw path segments (preserving `\` for Windows paths) AND de-escaped segments.
            let mut path_segs = normalized_app_segments(&raw_trimmed);
            for s in normalized_app_segments(&cleaned) {
                if !path_segs.contains(&s) {
                    path_segs.push(s);
                }
            }
            for seg in path_segs {
                if seg == "cmd" || seg == "sh" {
                    let has_exec_suffix = APP_SUFFIXES
                        .iter()
                        .any(|sfx| raw_trimmed.ends_with(sfx) || cleaned.ends_with(sfx));
                    let has_path_sep = raw_trimmed.contains('/')
                        || raw_trimmed.contains('\\')
                        || cleaned.contains('/');
                    if !has_exec_suffix && !has_path_sep {
                        continue;
                    }
                }
                if denied_apps.contains(seg.as_str()) {
                    return Some(format!(
                        "M20-ADB: unconditionally denied app/shell token `{seg}` detected"
                    ));
                }
                for dot_part in seg.split('.') {
                    let stripped = strip_app_suffixes(dot_part);
                    if matches!(
                        stripped,
                        "1password"
                            | "onepassword"
                            | "agilebits"
                            | "bitwarden"
                            | "keepass"
                            | "keepassxc"
                            | "dashlane"
                            | "lastpass"
                            | "keychain"
                            | "vaultwarden"
                    ) {
                        return Some(format!(
                            "M20-ADB: unconditionally denied secret-manager package `{stripped}` detected"
                        ));
                    }
                }
            }
        }
    }

    None
}

/// Evaluates `CUA-016` branch hygiene plus LMAX, deadline, S1, KillSwitch, and BLAKE3 audit checks.
#[allow(clippy::too_many_arguments)]
#[must_use]
pub fn run_gap_doctor(
    gap_cfg: &GapConfig,
    cua_ctrl: &CuaSessionControl,
    audit_ok: bool,
    audit_entries: usize,
    router_id: &str,
    using_s1: bool,
    fast_path_enabled: bool,
    micro_batch_enabled: bool,
    response_cache_enabled: bool,
) -> GapDoctorReport {
    run_gap_doctor_with_adb(
        gap_cfg,
        cua_ctrl,
        audit_ok,
        audit_entries,
        router_id,
        using_s1,
        fast_path_enabled,
        micro_batch_enabled,
        response_cache_enabled,
        None,
    )
}

/// Extended GAP `v2.0.1` doctor report including Native Rust ADB Control-Plane and Cedar transport
/// policy hook diagnostics.
#[allow(clippy::too_many_arguments)]
#[must_use]
pub fn run_gap_doctor_with_adb(
    gap_cfg: &GapConfig,
    cua_ctrl: &CuaSessionControl,
    audit_ok: bool,
    audit_entries: usize,
    router_id: &str,
    using_s1: bool,
    fast_path_enabled: bool,
    micro_batch_enabled: bool,
    response_cache_enabled: bool,
    adb_ctx: Option<&AdbDoctorContext>,
) -> GapDoctorReport {
    let mut checks = Vec::new();
    let mut push = |name: &str, ok: bool, severity: &str, detail: String| {
        checks.push(GapDoctorCheck {
            name: name.to_owned(),
            ok,
            severity: severity.to_owned(),
            detail,
        });
    };

    // 1. GAP deadline check
    let deadline_ms = gap_cfg.limits.request_deadline_ms;
    push(
        "limits.request_deadline_ms",
        deadline_ms >= 30_000,
        if deadline_ms >= 30_000 { "ok" } else { "warn" },
        format!("{deadline_ms} ms"),
    );

    // 2. LMAX v1.4/v1.5 fast_path & micro_batch engine checks
    push(
        "gateway.fast_path",
        fast_path_enabled,
        if fast_path_enabled { "ok" } else { "warn" },
        format!(
            "operation_cache_enabled={}, pre_parse_response_cache={}",
            gap_cfg.gateway.fast_path.operation_cache_enabled,
            gap_cfg.gateway.fast_path.pre_parse_response_cache
        ),
    );
    push(
        "exec.micro_batch",
        micro_batch_enabled,
        if micro_batch_enabled { "ok" } else { "warn" },
        format!(
            "enabled={}, window_us={}, max_batch={}",
            gap_cfg.exec.micro_batch.enabled,
            gap_cfg.exec.micro_batch.window_us,
            gap_cfg.exec.micro_batch.max_batch
        ),
    );
    push(
        "gateway.response_cache",
        true,
        if response_cache_enabled { "warn" } else { "ok" },
        if response_cache_enabled {
            "enabled=true (T2/CUA branches automatically excluded per CUA-014)".to_owned()
        } else {
            "enabled=false (live Android T1 queries always fresh)".to_owned()
        },
    );

    // 3. System-1 Router status
    push(
        "s1.router",
        true,
        "ok",
        format!("router_id={router_id}, using_s1={using_s1}"),
    );

    // 4. Cooperative KillSwitch & session budget (CUA-010)
    let ks_active = cua_ctrl.is_triggered();
    push(
        "cua.kill_switch",
        !ks_active,
        if ks_active { "warn" } else { "ok" },
        format!(
            "triggered={ks_active}, actions={}/{}",
            cua_ctrl.actions_used(),
            cua_ctrl.max_actions()
        ),
    );

    // 5. BLAKE3 Audit Hash Chain integrity
    push(
        "audit.blake3_chain",
        audit_ok,
        if audit_ok { "ok" } else { "fail" },
        if audit_ok {
            format!("intact ({audit_entries} records)")
        } else {
            "audit hash chain verification failed".to_owned()
        },
    );

    // 6. CUA-016 `check_cua_branches` validation over mounted `browser` & `computer` branches
    let mut cua_branch_count = 0usize;
    let denied_builtin: BTreeSet<&str> = DEFAULT_CUA_DENIED_APPS.iter().copied().collect();
    for branch in &gap_cfg.branches {
        match branch.protocol {
            BranchProtocol::Browser => {
                cua_branch_count += 1;
                if let Some(ref b) = branch.browser {
                    let bad_scheme = has_forbidden_cua_scheme(&b.cdp_endpoint);
                    let bad_shot = b.max_screenshot_bytes == 0
                        || b.max_screenshot_bytes > MAX_CUA_MAX_SCREENSHOT_BYTES;
                    let ok = !bad_scheme && !bad_shot;
                    let detail = if bad_scheme {
                        format!(
                            "branch `{}` uses forbidden URL scheme in cdp_endpoint (CUA-003)",
                            branch.id
                        )
                    } else if bad_shot {
                        format!(
                            "branch `{}` has invalid max_screenshot_bytes={} (CUA-007)",
                            branch.id, b.max_screenshot_bytes
                        )
                    } else {
                        format!(
                            "trust={:?}, webmcp={}, mask_sensitive={}, shots={}, som={}",
                            branch.trust_tier(),
                            b.webmcp_enabled,
                            b.mask_sensitive_fields,
                            b.allow_screenshots,
                            b.allow_set_of_mark
                        )
                    };
                    push(
                        &format!("cua.browser.{}", branch.id),
                        ok,
                        if ok { "ok" } else { "fail" },
                        detail,
                    );
                }
            }
            BranchProtocol::Computer => {
                cua_branch_count += 1;
                if let Some(ref c) = branch.computer {
                    let empty_apps = c.allowed_apps.is_empty();
                    let mut denied: BTreeSet<String> = denied_builtin
                        .iter()
                        .map(|s| normalize_app_token(s))
                        .collect();
                    for app in &c.denied_apps {
                        let norm = normalize_app_token(app);
                        if !norm.is_empty() {
                            denied.insert(norm);
                        }
                    }
                    let bad_app = c.allowed_apps.iter().find_map(|app| {
                        let segs = normalized_app_segments(app);
                        if segs.is_empty() {
                            return Some(app.clone());
                        }
                        segs.into_iter().find(|seg| denied.contains(seg.as_str()))
                    });
                    let prod_local = gap_cfg.profile == Profile::Prod
                        && (c.allow_local_desktop
                            || c.isolation == gap_core::config::CuaIsolationMode::LocalDesktop);
                    let bad_shot = c.max_screenshot_bytes == 0
                        || c.max_screenshot_bytes > MAX_CUA_MAX_SCREENSHOT_BYTES;
                    let ok = !empty_apps && bad_app.is_none() && !prod_local && !bad_shot;
                    let detail = if empty_apps {
                        format!("branch `{}` has empty allowed_apps (CUA-008)", branch.id)
                    } else if let Some(app) = bad_app {
                        format!(
                            "branch `{}` allows unconditionally denied app `{app}` (CUA-008)",
                            branch.id
                        )
                    } else if prod_local {
                        format!(
                            "branch `{}` forbids local_desktop in profile=prod (CUA-008)",
                            branch.id
                        )
                    } else if bad_shot {
                        format!(
                            "branch `{}` has invalid max_screenshot_bytes={} (CUA-007)",
                            branch.id, c.max_screenshot_bytes
                        )
                    } else {
                        format!(
                            "trust={:?}, isolation={:?}, driver={:?}, apps={}, mask_sensitive={}",
                            branch.trust_tier(),
                            c.isolation,
                            c.driver,
                            c.allowed_apps.join(","),
                            c.mask_sensitive_fields
                        )
                    };
                    push(
                        &format!("cua.computer.{}", branch.id),
                        ok,
                        if ok { "ok" } else { "fail" },
                        detail,
                    );
                }
            }
            _ => {}
        }
    }
    if cua_branch_count == 0 {
        push(
            "cua.branches",
            true,
            "ok",
            "0 optional browser/computer branches mounted (Android omni_cute CUA active)".to_owned(),
        );
    }

    // 7. M21 Adaptive Engine profile & probabilistic acceleration checks (GAP v2.0.1)
    let hw = gap_core::hw_profile::HardwareProfile::detect();
    let eng = &gap_cfg.engine;
    let eng_valid = eng.validate().is_ok();
    push(
        "engine.adaptive",
        eng_valid,
        if eng_valid { "ok" } else { "fail" },
        format!(
            "simd_tier={:?}, cores={}, cache_line={}B, hot_shards={}, bloom_semi_join={}, idempotency_shield={}, redactor_automaton={}, cedar_bitset_eval={}, slot_pool_ring={}",
            hw.simd_tier,
            hw.logical_cores,
            hw.cache_line_bytes,
            hw.recommended_hot_shards,
            eng.bloom_semi_join,
            eng.idempotency_shield,
            eng.redactor_automaton,
            eng.cedar_bitset_eval,
            eng.slot_pool_ring,
        ),
    );

    // 8. Native Rust ADB Control-Plane & Cedar transport policy hook checks
    if let Some(adb) = adb_ctx {
        let cp_ok = !adb.enabled || adb.uds_active || adb.tcp_5037_bound;
        push(
            "adb.control_plane",
            cp_ok,
            if cp_ok { "ok" } else { "warn" },
            format!(
                "enabled={}, owner={}, mode={}, uds_active={}, tcp5037_bound={}, bloom(checks={}, hits={}, rotations={})",
                adb.enabled,
                adb.owner,
                adb.mode,
                adb.uds_active,
                adb.tcp_5037_bound,
                adb.bloom_checks,
                adb.bloom_hits,
                adb.bloom_rotations
            ),
        );
        push(
            "adb.policy_hook",
            adb.policy_hook_mounted,
            if adb.policy_hook_mounted { "ok" } else { "fail" },
            format!(
                "mounted={}, cedar_profile={}, blocked_by_policy={}, m20_hygiene=active",
                adb.policy_hook_mounted, adb.cedar_profile, adb.blocked_by_policy
            ),
        );
    }

    let passed = checks.iter().filter(|c| c.severity == "ok").count();
    let failed = checks.iter().filter(|c| c.severity == "fail").count();
    let warnings = checks.iter().filter(|c| c.severity == "warn").count();

    GapDoctorReport {
        gap_version: GAP_PROTOCOL_VERSION.to_owned(),
        ok: failed == 0,
        passed,
        failed,
        warnings,
        checks,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_secret_ref_enforces_env_scheme_only() {
        assert!(resolve_secret_ref("plaintext-secret").is_err());
        assert!(resolve_secret_ref("file:///etc/passwd").is_err());
        assert!(resolve_secret_ref("env://").is_err());
        assert!(resolve_secret_ref("env://BAD-NAME").is_err());
        assert!(resolve_secret_ref("env://OMNI_CUTE_DEFINITELY_UNSET_9911").is_err());
    }

    #[test]
    fn compile_android_macro_strips_secret_steps_and_is_deterministic() {
        let trace = vec![
            CuaMacroStep {
                action: "launchApp".to_owned(),
                target: "com.android.settings".to_owned(),
                value: None,
            },
            CuaMacroStep {
                action: "typeSecret".to_owned(),
                target: "env://MY_PASS".to_owned(),
                value: Some("env://MY_PASS".to_owned()),
            },
            CuaMacroStep {
                action: "tapNode".to_owned(),
                target: "node#7".to_owned(),
                value: None,
            },
        ];
        let m1 = compile_android_macro("pixel-demo-01", "open-settings", &trace).unwrap();
        let m2 = compile_android_macro("pixel-demo-01", "open-settings", &trace).unwrap();
        assert_eq!(m1.blake3_digest, m2.blake3_digest);
        assert_eq!(m1.step_count, 2);
        assert!(m1.secret_free);
        assert!(m1.steps.iter().all(|s| s.action != "typeSecret"));
    }

    #[test]
    fn cua_session_control_kill_switch_budget_and_reset() {
        let ctrl = CuaSessionControl::new(2);
        assert_eq!(ctrl.consume_action().unwrap(), 1);
        assert_eq!(ctrl.consume_action().unwrap(), 2);
        assert!(ctrl.consume_action().is_err());
        ctrl.trigger("manual stop");
        assert!(ctrl.is_triggered());
        assert_eq!(ctrl.reason().as_deref(), Some("manual stop"));
        ctrl.reset();
        assert!(!ctrl.is_triggered());
        assert_eq!(ctrl.actions_used(), 0);
        assert_eq!(ctrl.consume_action().unwrap(), 1);
    }

    #[test]
    fn extract_all_pending_approvals_handles_multi_errors_and_arrays_without_dropping() {
        let payload = serde_json::json!({
            "data": { "a": null, "b": null },
            "errors": [
                {
                    "message": "approval required for `omni_cute.adbTakeoverServer` (taskId=t-1, approvalId=ap-1)",
                    "extensions": { "code": "GAP_APPROVAL_REQUIRED" }
                },
                {
                    "message": "approval required for `omni_cute.adbTakeoverServer` (taskId=t-2, approvalId=ap-2)",
                    "extensions": { "code": "GAP_APPROVAL_REQUIRED" }
                },
                {
                    "message": "approval required for `omni_cute.adbTakeoverServer` (taskId=t-1, approvalId=ap-1)",
                    "extensions": { "code": "GAP_APPROVAL_REQUIRED" }
                }
            ],
            "pendingApprovals": [
                {
                    "taskId": "t-3",
                    "approvalId": "ap-3",
                    "action": "deleteBatch",
                    "summary": "Delete 2 items",
                    "sideEffect": "IRREVERSIBLE"
                }
            ]
        });
        let found = extract_all_pending_approvals(&payload);
        assert_eq!(found.len(), 3, "must retain ALL unique approvals: {found:?}");
        assert_eq!(found[0].task_id, "t-3");
        assert_eq!(found[1].task_id, "t-1");
        assert_eq!(found[2].task_id, "t-2");
        assert_eq!(found[1].action, "omni_cute.adbTakeoverServer");
    }

    #[test]
    fn looks_like_graphql_document_distinguishes_queries_from_natural_language() {
        assert!(looks_like_graphql_document("{ devices { serial } }"));
        assert!(looks_like_graphql_document("  # comment\nquery { devices { serial } }"));
        assert!(looks_like_graphql_document("mutation($x: Int!) { tap(deviceId: \"d\", x: $x, y: 1) { ok } }"));
        assert!(looks_like_graphql_document("subscription { gapTaskEvents(taskId: \"t1\") { seq } }"));
        assert!(!looks_like_graphql_document("Mở telegram nhắn cho Anna"));
        assert!(!looks_like_graphql_document("querying battery status now"));
        assert!(!looks_like_graphql_document(""));
    }

    #[test]
    fn cua_doctor_rejects_m20_path_segment_and_multi_suffix_denied_apps() {
        let ctrl = CuaSessionControl::new(10);
        for bad in [
            "/Applications/1Password.app/Contents/MacOS/helper",
            "terminal.exe.bat",
            "/opt/bitwarden/launcher",
        ] {
            let mut cfg = GapConfig::default();
            let branch: gap_core::config::BranchSpec = serde_json::from_value(serde_json::json!({
                "id": "computer",
                "protocol": "computer",
                "computer": {
                    "allowed_apps": [bad]
                }
            }))
            .expect("deserialize BranchSpec for doctor bypass test");
            cfg.branches.push(branch);
            let report = run_gap_doctor(&cfg, &ctrl, true, 0, "none", false, true, true, false);
            assert!(
                !report.ok,
                "expected M20 doctor to reject bypassed denied app `{bad}`: {:?}",
                report.checks
            );
        }
    }
}
