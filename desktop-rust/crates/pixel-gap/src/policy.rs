use std::collections::BTreeSet;
use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use gap_core::context::{Principal, PrincipalKind};
use gap_core::error::GapResult;
use gap_core::ids::TenantId;
use gap_core::snapshot::{SideEffectLevel, TrustTier};
use gap_sec::authz::{
    AuthzAction, AuthzContext, DEFAULT_CEDAR_SCHEMA, DecisionKind, PolicyStore, ResourceAttributes,
};
use pixel_core::adb_filter::{
    AdbActionRequest, AdbPolicyDecision, AdbPolicyHook, ClientLane, redact_adb_service_secrets,
};
use serde::{Deserialize, Serialize};

use crate::cua::detect_m20_adb_violation;

/// Safety profile governing both GAP Cedar policies and [`SensitiveActionGuard`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum GapSafetyProfile {
    /// Read-only device telemetry and non-secure UI inspection; mutations and `FLAG_SECURE`
    /// reads require explicit approval.
    Strict,
    /// Normal device automation permitted; `FLAG_SECURE` screens and financial/destructive UI
    /// labels are blocked unless explicitly approved.
    #[default]
    Standard,
    /// Operator-opted permissive mode allowing `FLAG_SECURE` screen reads and protected actions
    /// while preserving full BLAKE3-chained audit logging.
    AllowSecure,
}

impl GapSafetyProfile {
    /// Canonical variant label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Strict => "Strict",
            Self::Standard => "Standard",
            Self::AllowSecure => "AllowSecure",
        }
    }

    /// Case-insensitive parser accepting `"strict"`, `"standard"`, `"allow_secure"`, `"allowsecure"`,
    /// or `"allow-secure"`.
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "strict" => Ok(Self::Strict),
            "standard" => Ok(Self::Standard),
            "allowsecure" | "allow_secure" | "allow-secure" => Ok(Self::AllowSecure),
            other => Err(format!("unknown safety profile `{other}`")),
        }
    }

    /// Builds inline Cedar authorization policy text valid against [`DEFAULT_CEDAR_SCHEMA`]
    /// for `EmbeddedGatewayBuilder::with_cedar_policy(...)` (`INV-04`, `FED-013`).
    #[must_use]
    pub const fn cedar_policy(self) -> &'static str {
        match self {
            Self::Strict => STRICT_CEDAR_POLICY,
            Self::Standard => STANDARD_CEDAR_POLICY,
            Self::AllowSecure => ALLOW_SECURE_CEDAR_POLICY,
        }
    }

    /// Compiles a standalone [`PolicyStore`] for this profile against [`DEFAULT_CEDAR_SCHEMA`].
    pub fn compile_policy_store(self) -> GapResult<PolicyStore> {
        let compiled = gap_sec::authz::CompiledPolicySet::compile(
            DEFAULT_CEDAR_SCHEMA,
            &[self.cedar_policy()],
        )?;
        Ok(PolicyStore::new(compiled))
    }
}

impl fmt::Display for GapSafetyProfile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

const STRICT_CEDAR_POLICY: &str = r#"
@id("omni-strict-forbid-cross-tenant")
forbid (
    principal,
    action,
    resource
) when {
    principal.tenant != resource.tenant
        && !(principal.scopes.contains("admin:impersonate"))
};

@id("omni-strict-forbid-t2")
forbid (
    principal,
    action,
    resource
) when {
    resource has trust && resource.trust == "T2"
};

@id("omni-strict-forbid-unapproved-mutate")
forbid (
    principal,
    action == Action::"Mutate",
    resource
) when {
    !(context.approved && context.approverIsDifferent)
};

@id("omni-strict-permit-readonly")
permit (
    principal,
    action in [
        Action::"Discover",
        Action::"Execute",
        Action::"Traverse",
        Action::"SubmitTask",
        Action::"CancelTask"
    ],
    resource
) when {
    principal.tenant == resource.tenant
};

@id("omni-strict-permit-approved-mutate")
permit (
    principal,
    action == Action::"Mutate",
    resource
) when {
    principal.tenant == resource.tenant
        && context.approved
        && context.approverIsDifferent
};

@id("omni-strict-permit-decide-approval")
permit (
    principal,
    action == Action::"DecideApproval",
    resource
) when {
    principal.tenant == resource.tenant
        && principal.scopes.contains("tasks:decide")
};
"#;

const STANDARD_CEDAR_POLICY: &str = r#"
@id("omni-standard-forbid-cross-tenant")
forbid (
    principal,
    action,
    resource
) when {
    principal.tenant != resource.tenant
        && !(principal.scopes.contains("admin:impersonate"))
};

@id("omni-standard-forbid-t2-mutate")
forbid (
    principal,
    action == Action::"Mutate",
    resource
) when {
    resource has trust && resource.trust == "T2"
};

@id("forbid-mutate-irreversible-or-unknown-unapproved")
forbid (
    principal,
    action == Action::"Mutate",
    resource
) when {
    resource has sideEffect
        && (resource.sideEffect == "IRREVERSIBLE" || resource.sideEffect == "UNKNOWN")
        && !(resource has branch && resource.branch == "omni_cute" && resource has group && resource.group != "adb_transport" && resource.sideEffect == "IRREVERSIBLE")
        && !(context.approved && context.approverIsDifferent)
};

@id("forbid-mutate-tainted-dataflow")
forbid (
    principal,
    action == Action::"Mutate",
    resource
) when {
    context.taintedDataflow
        && !(context.approved && context.approverIsDifferent)
};

@id("omni-standard-permit-t0-t1")
permit (
    principal,
    action in [
        Action::"Discover",
        Action::"Execute",
        Action::"Traverse",
        Action::"Mutate",
        Action::"SubmitTask",
        Action::"CancelTask"
    ],
    resource
) when {
    principal.tenant == resource.tenant
};

@id("omni-standard-permit-decide-approval")
permit (
    principal,
    action == Action::"DecideApproval",
    resource
) when {
    principal.tenant == resource.tenant
        && principal.scopes.contains("tasks:decide")
};
"#;

const ALLOW_SECURE_CEDAR_POLICY: &str = r#"
@id("omni-allow-secure-forbid-cross-tenant")
forbid (
    principal,
    action,
    resource
) when {
    principal.tenant != resource.tenant
        && !(principal.scopes.contains("admin:impersonate"))
};

@id("omni-allow-secure-permit-all")
permit (
    principal,
    action in [
        Action::"Discover",
        Action::"Execute",
        Action::"Traverse",
        Action::"Mutate",
        Action::"SubmitTask",
        Action::"CancelTask",
        Action::"AdminSchema"
    ],
    resource
) when {
    principal.tenant == resource.tenant
};

@id("omni-allow-secure-permit-decide-approval")
permit (
    principal,
    action == Action::"DecideApproval",
    resource
) when {
    principal.tenant == resource.tenant
        && principal.scopes.contains("tasks:decide")
};
"#;

/// Sensitive financial and destructive UI labels blocked unless explicitly approved or
/// running under [`GapSafetyProfile::AllowSecure`].
pub const SENSITIVE_UI_KEYWORDS: &[&str] = &[
    "pay",
    "thanh toán",
    "thanh toan",
    "transfer",
    "chuyển tiền",
    "chuyen tien",
    "send money",
    "delete",
    "xóa",
    "xoa",
    "uninstall",
    "factory reset",
];

/// Guard verdict recorded in the BLAKE3 audit log.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum GuardDecision {
    Allow,
    Deny,
}

impl GuardDecision {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Allow => "ALLOW",
            Self::Deny => "DENY",
        }
    }
}

/// Immutable BLAKE3 hash-chained audit record for every allow/deny policy decision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditRecord {
    pub seq: u64,
    pub timestamp_ms: u64,
    pub profile: GapSafetyProfile,
    pub action: String,
    pub device_id: String,
    pub target: String,
    pub decision: GuardDecision,
    pub reason: String,
    pub prev_hash: String,
    pub chain_hash: String,
}

/// Genesis hash anchoring sequence 1 of the BLAKE3 audit chain.
pub fn audit_genesis_hash() -> String {
    blake3::hash(b"pixel-gap-audit-genesis-v1")
        .to_hex()
        .to_string()
}

/// Computes the deterministic BLAKE3 chain hash for a single [`AuditRecord`] payload.
#[must_use]
pub fn compute_audit_chain_hash(
    prev_hash: &str,
    seq: u64,
    timestamp_ms: u64,
    profile: GapSafetyProfile,
    action: &str,
    device_id: &str,
    target: &str,
    decision: GuardDecision,
    reason: &str,
) -> String {
    let mut hasher = blake3::Hasher::new();
    let push_len_prefixed = |h: &mut blake3::Hasher, s: &str| {
        h.update(&(s.len() as u64).to_le_bytes());
        h.update(s.as_bytes());
    };
    push_len_prefixed(&mut hasher, prev_hash);
    hasher.update(&seq.to_le_bytes());
    hasher.update(&timestamp_ms.to_le_bytes());
    push_len_prefixed(&mut hasher, profile.as_str());
    push_len_prefixed(&mut hasher, action);
    push_len_prefixed(&mut hasher, device_id);
    push_len_prefixed(&mut hasher, target);
    push_len_prefixed(&mut hasher, decision.as_str());
    push_len_prefixed(&mut hasher, reason);
    hasher.finalize().to_hex().to_string()
}

/// Verifies that an entire slice of [`AuditRecord`] entries forms an unbroken BLAKE3 hash chain.
pub fn verify_audit_chain(records: &[AuditRecord]) -> Result<(), String> {
    let mut expected_prev = audit_genesis_hash();
    for (idx, rec) in records.iter().enumerate() {
        let expected_seq = (idx as u64) + 1;
        if rec.seq != expected_seq {
            return Err(format!(
                "audit sequence gap at index {idx}: expected {expected_seq}, got {}",
                rec.seq
            ));
        }
        if rec.prev_hash != expected_prev {
            return Err(format!(
                "audit prev_hash mismatch at seq {}: expected {expected_prev}, got {}",
                rec.seq, rec.prev_hash
            ));
        }
        let expected_hash = compute_audit_chain_hash(
            &rec.prev_hash,
            rec.seq,
            rec.timestamp_ms,
            rec.profile,
            &rec.action,
            &rec.device_id,
            &rec.target,
            rec.decision,
            &rec.reason,
        );
        if rec.chain_hash != expected_hash {
            return Err(format!(
                "audit chain_hash tamper detected at seq {}: expected {expected_hash}, got {}",
                rec.seq, rec.chain_hash
            ));
        }
        expected_prev = rec.chain_hash.clone();
    }
    Ok(())
}

/// Checks whether `label` contains any financial or destructive keyword at alphabetic boundaries
/// (so e.g. `"Xóa"` blocks `"Xóa ngay"` without false-matching `"xoay ngang"`).
#[must_use]
pub fn detect_sensitive_ui_label(label: &str) -> Option<&'static str> {
    let lower = label.trim().to_lowercase();
    if lower.is_empty() {
        return None;
    }
    for &kw in SENSITIVE_UI_KEYWORDS {
        if contains_word_bounded(&lower, kw) {
            return Some(kw);
        }
    }
    None
}

fn contains_word_bounded(haystack: &str, needle: &str) -> bool {
    let mut start = 0_usize;
    while let Some(rel) = haystack[start..].find(needle) {
        let idx = start + rel;
        let end = idx + needle.len();
        let left_ok = haystack[..idx]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_alphabetic());
        let right_ok = haystack[end..]
            .chars()
            .next()
            .is_none_or(|c| !c.is_alphabetic());
        if left_ok && right_ok {
            return true;
        }
        if let Some(ch) = haystack[idx..].chars().next() {
            start = idx + ch.len_utf8();
        } else {
            break;
        }
    }
    false
}

/// Denial returned when [`SensitiveActionGuard`] blocks an action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuardDenial {
    pub reason: String,
    pub audit_hash: String,
    pub profile: GapSafetyProfile,
}

impl fmt::Display for GuardDenial {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (profile={}, audit={})", self.reason, self.profile, self.audit_hash)
    }
}

impl std::error::Error for GuardDenial {}

#[derive(Debug)]
struct GuardState {
    profile: GapSafetyProfile,
    policy_store: Option<Arc<PolicyStore>>,
    records: Vec<AuditRecord>,
    last_hash: String,
}

/// Deterministic runtime safety guard blocking `FLAG_SECURE` screen/UI reads and financial or
/// destructive UI actions unless explicitly approved or permitted by [`GapSafetyProfile`],
/// maintaining an immutable BLAKE3 hash-chained audit log.
#[derive(Clone, Debug)]
pub struct SensitiveActionGuard {
    state: Arc<Mutex<GuardState>>,
}

impl Default for SensitiveActionGuard {
    fn default() -> Self {
        Self::new(GapSafetyProfile::Standard)
    }
}

impl SensitiveActionGuard {
    /// Creates a new [`SensitiveActionGuard`] configured with `profile`.
    #[must_use]
    pub fn new(profile: GapSafetyProfile) -> Self {
        Self {
            state: Arc::new(Mutex::new(GuardState {
                profile,
                policy_store: None,
                records: Vec::new(),
                last_hash: audit_genesis_hash(),
            })),
        }
    }

    /// Attaches a live Cedar [`PolicyStore`] so profile switches atomically reload Cedar rules.
    pub fn attach_policy_store(&self, store: Arc<PolicyStore>) {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.policy_store = Some(store);
    }

    /// Returns the active [`GapSafetyProfile`].
    #[must_use]
    pub fn profile(&self) -> GapSafetyProfile {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .profile
    }

    /// Atomically updates [`GapSafetyProfile`] and reloads any attached Cedar [`PolicyStore`].
    pub fn set_profile(&self, profile: GapSafetyProfile) -> GapResult<()> {
        let policy_store = {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.profile = profile;
            guard.policy_store.clone()
        };
        if let Some(store) = policy_store {
            store.reload(DEFAULT_CEDAR_SCHEMA, &[profile.cedar_policy()])?;
        }
        Ok(())
    }

    /// Atomically updates [`GapSafetyProfile`], reloads any attached Cedar [`PolicyStore`],
    /// and appends an immutable BLAKE3 audit record describing the policy transition.
    /// Returns `(previous_profile, audit_hash)`.
    pub fn set_profile_audited(
        &self,
        profile: GapSafetyProfile,
        source: &str,
    ) -> GapResult<(GapSafetyProfile, String)> {
        let prev = self.profile();
        self.set_profile(profile)?;
        let src = if source.trim().is_empty() {
            "operator"
        } else {
            source.trim()
        };
        let reason = format!("switched Cedar safety profile from `{prev}` to `{profile}`");
        let hash = self.record(
            profile,
            "setSafetyProfile",
            src,
            profile.as_str(),
            GuardDecision::Allow,
            &reason,
        );
        Ok((prev, hash))
    }

    /// Evaluates a read operation (such as `screenTree`, `screenshot`, or `clipboard`),
    /// blocking `FLAG_SECURE` reads unless explicitly approved or under `AllowSecure`.
    /// Returns the recorded BLAKE3 audit hash on allow.
    pub fn check_read(
        &self,
        action: &str,
        device_id: &str,
        target: &str,
        secure_screen: bool,
        approved: bool,
    ) -> Result<String, GuardDenial> {
        let profile = self.profile();
        if secure_screen && !approved && profile != GapSafetyProfile::AllowSecure {
            let reason = format!(
                "blocked `{action}` on `{device_id}`: FLAG_SECURE screen protection active under `{profile}` profile"
            );
            let hash = self.record(profile, action, device_id, target, GuardDecision::Deny, &reason);
            return Err(GuardDenial {
                reason,
                audit_hash: hash,
                profile,
            });
        }
        let reason = if secure_screen {
            if approved {
                format!("allowed FLAG_SECURE `{action}` via explicit approval")
            } else {
                format!("allowed FLAG_SECURE `{action}` under AllowSecure profile")
            }
        } else {
            format!("allowed read `{action}`")
        };
        let hash = self.record(profile, action, device_id, target, GuardDecision::Allow, &reason);
        Ok(hash)
    }

    /// Evaluates a UI action (`tap`, `tapNode`, `launchApp`, `typeText`, `swipe`, etc.) against
    /// `FLAG_SECURE`, financial/destructive UI labels, and `Strict` mutation rules.
    /// Returns the recorded BLAKE3 audit hash on allow.
    pub fn check_action<'a, I>(
        &self,
        action: &str,
        device_id: &str,
        target: &str,
        ui_labels: I,
        secure_screen: bool,
        approved: bool,
    ) -> Result<String, GuardDenial>
    where
        I: IntoIterator<Item = &'a str>,
    {
        let profile = self.profile();
        let labels: Vec<&str> = ui_labels.into_iter().collect();

        if secure_screen && !approved && profile != GapSafetyProfile::AllowSecure {
            let reason = format!(
                "blocked `{action}` on `{device_id}`: FLAG_SECURE screen active under `{profile}` profile"
            );
            let hash = self.record(profile, action, device_id, target, GuardDecision::Deny, &reason);
            return Err(GuardDenial {
                reason,
                audit_hash: hash,
                profile,
            });
        }

        for candidate in std::iter::once(target).chain(labels.iter().copied()) {
            if let Some(matched) = detect_sensitive_ui_label(candidate)
                && !approved
                && profile != GapSafetyProfile::AllowSecure
            {
                let reason = format!(
                    "blocked `{action}` on `{device_id}`: sensitive financial/destructive UI label `{matched}` requires explicit approval"
                );
                let hash =
                    self.record(profile, action, device_id, candidate, GuardDecision::Deny, &reason);
                return Err(GuardDenial {
                    reason,
                    audit_hash: hash,
                    profile,
                });
            }
        }

        if profile == GapSafetyProfile::Strict && !approved {
            let reason = format!(
                "blocked `{action}` on `{device_id}`: Strict safety profile forbids unapproved mutating actions"
            );
            let hash = self.record(profile, action, device_id, target, GuardDecision::Deny, &reason);
            return Err(GuardDenial {
                reason,
                audit_hash: hash,
                profile,
            });
        }

        let reason = if approved {
            format!("allowed `{action}` via explicit approval")
        } else {
            format!("allowed `{action}` under `{profile}` profile")
        };
        let hash = self.record(profile, action, device_id, target, GuardDecision::Allow, &reason);
        Ok(hash)
    }

    /// Records an immutable BLAKE3 audit entry for control-plane events (`killSwitch`,
    /// `resetKillSwitch`, `typeSecret` reference checks). Never pass secret values here.
    pub fn record_control_audit(&self, action: &str, target: &str, reason: &str) -> String {
        let profile = self.profile();
        self.record(
            profile,
            action,
            "control-plane",
            target,
            GuardDecision::Allow,
            reason,
        )
    }

    /// Records an immutable BLAKE3 audit entry for Native Rust ADB transport/control-plane
    /// authorization decisions, defensively redacting any pairing codes or session MACs.
    pub fn record_adb_audit(
        &self,
        action: &str,
        device_id: &str,
        target: &str,
        decision: GuardDecision,
        reason: &str,
    ) -> String {
        let profile = self.profile();
        let safe_target = redact_adb_service_secrets(target);
        let safe_device = if device_id.trim().is_empty() {
            "adb-host"
        } else {
            device_id.trim()
        };
        self.record(profile, action, safe_device, &safe_target, decision, reason)
    }

    /// Returns a point-in-time snapshot of all BLAKE3-chained audit entries.
    #[must_use]
    pub fn audit_log(&self) -> Vec<AuditRecord> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .records
            .clone()
    }

    /// Verifies the internal BLAKE3 hash chain of all recorded decisions.
    pub fn verify_chain(&self) -> Result<(), String> {
        let records = self.audit_log();
        verify_audit_chain(&records)
    }

    fn record(
        &self,
        profile: GapSafetyProfile,
        action: &str,
        device_id: &str,
        target: &str,
        decision: GuardDecision,
        reason: &str,
    ) -> String {
        let timestamp_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let seq = (guard.records.len() as u64) + 1;
        let prev_hash = guard.last_hash.clone();
        let chain_hash = compute_audit_chain_hash(
            &prev_hash,
            seq,
            timestamp_ms,
            profile,
            action,
            device_id,
            target,
            decision,
            reason,
        );
        guard.last_hash.clone_from(&chain_hash);
        guard.records.push(AuditRecord {
            seq,
            timestamp_ms,
            profile,
            action: action.to_owned(),
            device_id: device_id.to_owned(),
            target: target.to_owned(),
            decision,
            reason: reason.to_owned(),
            prev_hash,
            chain_hash: chain_hash.clone(),
        });
        chain_hash
    }
}

/// Transport-layer Cedar [`AdbPolicyHook`] mounted onto `pixel_core::adb_server::AdbServerHandle`.
///
/// Evaluates every ADB wire frame on `:5037` and `~/.omni-cute/adb.sock` against:
/// 1. Unconditional M20 path-segment + multi-suffix hygiene ([`detect_m20_adb_violation`])
/// 2. Live lock-free pinned Cedar policy (`PolicyStore::pin().evaluate_single(...)`) that
///    atomically hot-reloads whenever [`SensitiveActionGuard::set_profile`] switches between
///    `Strict`, `Standard`, and `AllowSecure`
/// 3. Unified tamper-evident BLAKE3 hash-chained audit logging ([`SensitiveActionGuard::record_adb_audit`])
#[derive(Clone, Debug)]
pub struct GapAdbPolicyHook {
    guard: SensitiveActionGuard,
    policy_store: Arc<PolicyStore>,
}

impl GapAdbPolicyHook {
    /// Creates a new [`GapAdbPolicyHook`] backed by `guard` and live Cedar `policy_store`.
    #[must_use]
    pub fn new(guard: SensitiveActionGuard, policy_store: Arc<PolicyStore>) -> Self {
        Self {
            guard,
            policy_store,
        }
    }

    /// Borrows the underlying [`SensitiveActionGuard`].
    #[must_use]
    pub const fn guard(&self) -> &SensitiveActionGuard {
        &self.guard
    }

    /// Borrows the live Cedar [`PolicyStore`].
    #[must_use]
    pub const fn policy_store(&self) -> &Arc<PolicyStore> {
        &self.policy_store
    }
}

fn has_unbalanced_quotes(s: &str) -> bool {
    let mut in_single = false;
    let mut in_double = false;
    for ch in s.chars() {
        if ch == '\'' && !in_double {
            in_single = !in_single;
        } else if ch == '"' && !in_single {
            in_double = !in_double;
        }
    }
    in_single || in_double
}

fn has_single_background_ampersand(s: &str) -> bool {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'&' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'&' {
                i += 2;
                continue;
            }
            return true;
        }
        i += 1;
    }
    false
}

fn is_single_clause_reversible_adb_mutation(clause: &str) -> bool {
    let raw_tokens: Vec<&str> = clause.split_whitespace().collect();
    if raw_tokens.is_empty() {
        return true;
    }
    let tokens: Vec<String> = raw_tokens
        .iter()
        .map(|t| {
            t.trim_matches(|c: char| matches!(c, '\'' | '"'))
                .to_ascii_lowercase()
        })
        .collect();
    let cmd = tokens[0].rsplit('/').next().unwrap_or(tokens[0].as_str());
    match cmd {
        "input" | "monkey" | "wm" | "screencap" | "uiautomator" | "run-as" | "getprop"
        | "dumpsys" | "logcat" | "echo" | "cat" | "ls" | "stat" | "mkdir" | "chmod" | "rm" => {
            true
        }
        "am" => matches!(
            tokens.get(1).map(String::as_str),
            Some("start" | "start-activity" | "startservice" | "force-stop" | "kill" | "broadcast")
        ),
        "pm" => {
            let sub = tokens
                .iter()
                .skip(1)
                .find(|t| !t.starts_with('-'))
                .map(String::as_str);
            matches!(sub, Some("install" | "list" | "path"))
        }
        "settings" => {
            let non_flags: Vec<&str> = tokens
                .iter()
                .skip(1)
                .filter(|t| !t.starts_with('-'))
                .map(String::as_str)
                .collect();
            matches!(non_flags.first().copied(), Some("get" | "list"))
                || (non_flags.first().copied() == Some("put")
                    && non_flags.get(1).copied() == Some("system"))
        }
        "cmd" => match tokens.get(1).map(String::as_str) {
            Some(
                "wifi" | "overlay" | "activity" | "window" | "statusbar" | "notification"
                | "clipboard" | "deviceidle" | "power" | "display" | "audio" | "media_session"
                | "shortcut" | "input_method",
            ) => true,
            Some("package") => {
                let sub = tokens
                    .iter()
                    .skip(2)
                    .find(|t| !t.starts_with('-'))
                    .map(String::as_str);
                matches!(sub, Some("install" | "list" | "path"))
            }
            _ => false,
        },
        _ => false,
    }
}

fn is_reversible_adb_mutation(redacted_service: &str) -> bool {
    let svc = redacted_service.trim();
    let lower = svc.to_ascii_lowercase();

    // Standard host & device stream/tunnel/sync/pairing mutations (normal Omni-Cute & Android Studio ops).
    if lower.starts_with("host:pair:")
        || lower.starts_with("host:connect:")
        || lower.starts_with("host:disconnect:")
        || lower.starts_with("host:forward:")
        || lower.starts_with("host:killforward")
        || lower.starts_with("tcpip:")
        || lower.starts_with("usb:")
        || lower.starts_with("forward:")
        || lower.starts_with("reverse:")
        || lower.starts_with("localabstract:")
        || lower.starts_with("localreserved:")
        || lower.starts_with("localfilesystem:")
        || lower.starts_with("tcp:")
        || lower.starts_with("jdwp:")
        || lower == "sync:"
        || lower == "sync"
        || lower.starts_with("sync:")
    {
        return true;
    }

    // Extract shell body if shell/exec/abb service.
    let shell_body = if let Some(rest) = lower.strip_prefix("shell:") {
        Some(rest.trim())
    } else if let Some(rest) = lower.strip_prefix("shell,") {
        rest.split_once(':').map(|(_, b)| b.trim())
    } else if let Some(rest) = lower.strip_prefix("exec:") {
        Some(rest.trim())
    } else if let Some(rest) = lower.strip_prefix("abb:") {
        Some(rest.trim())
    } else if let Some(rest) = lower.strip_prefix("abb_exec:") {
        Some(rest.trim())
    } else {
        None
    };

    if let Some(body) = shell_body {
        // Reject shell metacharacters that can smuggle hidden commands/redirections/background jobs:
        // command substitution `$(` / `` ` ``, redirections `>` / `<`, backslash escapes `\`,
        // single background `&`, or unbalanced quotes.
        if body.is_empty()
            || body.contains("$(")
            || body.contains('`')
            || body.contains('>')
            || body.contains('<')
            || body.contains('\\')
            || has_single_background_ampersand(body)
            || has_unbalanced_quotes(body)
        {
            return false;
        }

        // Split ALL clauses across `;`, `&&`, `||`, `|`, `\n`, `\r` and require EVERY clause
        // to satisfy the strict reversible allowlist.
        let mut saw_clause = false;
        for clause in body
            .split([';', '|', '\n', '\r'])
            .flat_map(|c| c.split("&&"))
        {
            let trimmed = clause.trim();
            if trimmed.is_empty() {
                continue;
            }
            saw_clause = true;
            if !is_single_clause_reversible_adb_mutation(trimmed) {
                return false;
            }
        }
        return saw_clause;
    }

    false
}

impl AdbPolicyHook for GapAdbPolicyHook {
    fn authorize_and_audit(&self, req: &AdbActionRequest) -> AdbPolicyDecision {
        let safe_service = redact_adb_service_secrets(&req.service);
        let safe_summary = redact_adb_service_secrets(&req.command_summary);
        let action_label = format!("adb:{}", req.lane.lane_name());
        let target_label = if safe_summary.is_empty() {
            safe_service.clone()
        } else {
            safe_summary.clone()
        };

        // 1. Unconditional M20 ADB path-segment + multi-suffix hygiene (cannot be bypassed in any profile).
        if let Some(m20_reason) = detect_m20_adb_violation(&safe_service, &safe_summary) {
            let audit_hash = self.guard.record_adb_audit(
                &action_label,
                &req.serial,
                &target_label,
                GuardDecision::Deny,
                &m20_reason,
            );
            return AdbPolicyDecision {
                allowed: false,
                audit_hash,
                reason: m20_reason,
            };
        }

        // 2. Pin active Cedar policy lock-free and evaluate Principal/Action/Resource/Context.
        let tenant = TenantId::default_tenant();
        let principal_id = format!("adb:{}:{}", req.lane.lane_name(), req.origin);
        let mut principal = Principal::new(principal_id, PrincipalKind::Agent, tenant.clone());
        let mut scopes = BTreeSet::new();
        scopes.insert("read".to_owned());
        scopes.insert("mutate:run".to_owned());
        scopes.insert("adb:transport".to_owned());
        if matches!(req.lane, ClientLane::OmniSigned { .. }) {
            scopes.insert("adb:omni_signed".to_owned());
        }
        principal.scopes = scopes.clone();

        let (authz_action, trust, side_effect) = if !req.is_mutating {
            let trust = if req.prefilter_flagged {
                TrustTier::T2
            } else {
                TrustTier::T1
            };
            (AuthzAction::Execute, trust, SideEffectLevel::None)
        } else if req.prefilter_flagged {
            // Rotating Bloom prefilter-flagged mutations MUST NEVER downgrade to T1/Reversible!
            (
                AuthzAction::Mutate,
                TrustTier::T2,
                SideEffectLevel::Irreversible,
            )
        } else if is_reversible_adb_mutation(&safe_service) {
            (
                AuthzAction::Mutate,
                TrustTier::T1,
                SideEffectLevel::Reversible,
            )
        } else {
            (
                AuthzAction::Mutate,
                TrustTier::T2,
                SideEffectLevel::Irreversible,
            )
        };

        let mut resource = ResourceAttributes::operation(
            format!("adb.{}", safe_service.chars().take(64).collect::<String>()),
            tenant.clone(),
            "omni_cute",
            trust,
            side_effect,
        );
        resource.group = "adb_transport".to_owned();
        if req.prefilter_flagged {
            resource.classification = "confidential".to_owned();
        }

        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0_i64, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
        let mut ctx = AuthzContext::minimal(tenant);
        ctx.time = now_ms;
        ctx.scopes = scopes;

        let compiled = self.policy_store.pin();
        let eval = compiled.evaluate_single(&principal, authz_action, &resource, &ctx);
        let profile = self.guard.profile();
        let policy_ids = if eval.determining_policies.is_empty() {
            "default-deny".to_owned()
        } else {
            eval.determining_policies.join(",")
        };

        match eval.decision {
            DecisionKind::Allow => {
                let reason = format!(
                    "cedar-allow profile={profile} action={authz_action} trust={trust:?} sideEffect={side_effect:?} policies=[{policy_ids}] origin={}",
                    req.origin
                );
                let audit_hash = self.guard.record_adb_audit(
                    &action_label,
                    &req.serial,
                    &target_label,
                    GuardDecision::Allow,
                    &reason,
                );
                AdbPolicyDecision {
                    allowed: true,
                    audit_hash,
                    reason,
                }
            }
            DecisionKind::Deny => {
                let reason = format!(
                    "cedar-deny profile={profile} action={authz_action} trust={trust:?} sideEffect={side_effect:?} policies=[{policy_ids}] origin={}",
                    req.origin
                );
                let audit_hash = self.guard.record_adb_audit(
                    &action_label,
                    &req.serial,
                    &target_label,
                    GuardDecision::Deny,
                    &reason,
                );
                AdbPolicyDecision {
                    allowed: false,
                    audit_hash,
                    reason,
                }
            }
        }
    }
}
