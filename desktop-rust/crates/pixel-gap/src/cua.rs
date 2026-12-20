//! GraphProtocol GAP `v1.5.1` Semantic-First Computer Use (`CUA-001`..`CUA-016`) helpers:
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
pub const GAP_PROTOCOL_VERSION: &str = "1.5.1";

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
