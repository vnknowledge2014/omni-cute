use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex};

use pixel_core::{
    ControlClient, DeviceHealth, NotificationPayload, SavedDevice, SecureUiNode, SecureUiSnapshot,
    control::{
        ORIENT_FOLLOW_SOURCE, ORIENT_FORCE_LANDSCAPE, ORIENT_FORCE_PORTRAIT,
        ORIENT_FORCE_REV_LANDSCAPE, ORIENT_FORCE_REV_PORTRAIT, ORIENT_INDEPENDENT_REMOTE,
    },
};
use serde::{Deserialize, Serialize};

/// Result alias for device bridge snapshots and commands.
pub type BridgeResult<T> = Result<T, BridgeError>;

/// Errors returned by [`DeviceBridge`] implementations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BridgeError {
    /// Requested device serial/id or node/notification key was not found.
    NotFound(String),
    /// Invalid command parameters or unsupported mode.
    InvalidArgument(String),
    /// Device is offline or transport stream is unavailable.
    Unavailable(String),
    /// Access denied by device-level protection.
    PermissionDenied(String),
    /// Internal synchronization or state error.
    Internal(String),
}

impl fmt::Display for BridgeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound(msg) => write!(f, "not found: {msg}"),
            Self::InvalidArgument(msg) => write!(f, "invalid argument: {msg}"),
            Self::Unavailable(msg) => write!(f, "unavailable: {msg}"),
            Self::PermissionDenied(msg) => write!(f, "permission denied: {msg}"),
            Self::Internal(msg) => write!(f, "internal error: {msg}"),
        }
    }
}

impl std::error::Error for BridgeError {}

/// Snapshot of a known or connected Android device exposed to GAP.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceSnapshot {
    pub serial: String,
    pub name: String,
    pub model: String,
    pub ip: String,
    pub port: u16,
    pub online: bool,
    pub battery_pct: u8,
    pub temp_tenths_c: i16,
    pub free_ram_mb: u32,
    pub wifi_rssi: i8,
    pub keyguard_locked: bool,
    pub secure_screen: bool,
    pub codec: String,
    pub fps: u32,
    pub width: i32,
    pub height: i32,
}

impl Default for DeviceSnapshot {
    fn default() -> Self {
        Self {
            serial: String::new(),
            name: String::new(),
            model: "Android".to_owned(),
            ip: "127.0.0.1".to_owned(),
            port: 5555,
            online: false,
            battery_pct: 0,
            temp_tenths_c: 0,
            free_ram_mb: 0,
            wifi_rssi: -127,
            keyguard_locked: false,
            secure_screen: false,
            codec: "H264".to_owned(),
            fps: 60,
            width: 1440,
            height: 2960,
        }
    }
}

impl DeviceSnapshot {
    /// Constructs a [`DeviceSnapshot`] from a [`pixel_core::SavedDevice`].
    #[must_use]
    pub fn from_saved_device(saved: &SavedDevice) -> Self {
        let serial = if saved.serial.trim().is_empty() {
            saved.id.clone()
        } else {
            saved.serial.clone()
        };
        Self {
            serial,
            name: saved.name.clone(),
            model: if saved.android_version.is_empty() {
                "Android".to_owned()
            } else {
                format!("Android {}", saved.android_version)
            },
            ip: saved.ip.clone(),
            port: saved.port,
            online: saved.online,
            ..Self::default()
        }
    }

    /// Updates telemetry fields from a [`pixel_core::DeviceHealth`] report.
    pub fn apply_health(&mut self, health: DeviceHealth) {
        self.battery_pct = health.battery_pct;
        self.temp_tenths_c = health.battery_temp_tenths_c;
        self.free_ram_mb = health.free_ram_mb;
        self.wifi_rssi = health.wifi_rssi;
        self.keyguard_locked = health.keyguard_locked;
        self.secure_screen = health.secure_screen;
    }

    /// Converts into a JSON object map matching the GAP-QL `DeviceInfo` schema.
    #[must_use]
    pub fn to_graphql_map(&self) -> serde_json::Map<String, serde_json::Value> {
        let mut map = serde_json::Map::new();
        map.insert("serial".to_owned(), serde_json::json!(self.serial));
        map.insert("name".to_owned(), serde_json::json!(self.name));
        map.insert("model".to_owned(), serde_json::json!(self.model));
        map.insert("ip".to_owned(), serde_json::json!(self.ip));
        map.insert("port".to_owned(), serde_json::json!(i32::from(self.port)));
        map.insert("online".to_owned(), serde_json::json!(self.online));
        map.insert(
            "batteryPct".to_owned(),
            serde_json::json!(i32::from(self.battery_pct)),
        );
        map.insert(
            "tempTenthsC".to_owned(),
            serde_json::json!(i32::from(self.temp_tenths_c)),
        );
        map.insert(
            "freeRamMb".to_owned(),
            serde_json::json!(i32::try_from(self.free_ram_mb).unwrap_or(i32::MAX)),
        );
        map.insert(
            "wifiRssi".to_owned(),
            serde_json::json!(i32::from(self.wifi_rssi)),
        );
        map.insert(
            "keyguardLocked".to_owned(),
            serde_json::json!(self.keyguard_locked),
        );
        map.insert(
            "secureScreen".to_owned(),
            serde_json::json!(self.secure_screen),
        );
        map.insert("codec".to_owned(), serde_json::json!(self.codec));
        map.insert(
            "fps".to_owned(),
            serde_json::json!(i32::try_from(self.fps).unwrap_or(i32::MAX)),
        );
        map
    }
}

/// Normalized UI accessibility node mapped from [`pixel_core::SecureUiNode`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiNodeInfo {
    pub id: i32,
    pub kind: String,
    pub text: String,
    pub hint: String,
    pub desc: String,
    pub res_id: String,
    pub focused: bool,
    pub clickable: bool,
    pub editable: bool,
    pub checked: bool,
    pub bounds: [i32; 4],
}

impl From<&SecureUiNode> for UiNodeInfo {
    fn from(node: &SecureUiNode) -> Self {
        Self {
            id: node.id,
            kind: node.k.clone(),
            text: node.t.clone(),
            hint: node.h.clone(),
            desc: node.display_label(),
            res_id: node.r.clone(),
            focused: node.f,
            clickable: node.c,
            editable: node.e,
            checked: node.ck,
            bounds: node.b,
        }
    }
}

impl UiNodeInfo {
    /// Returns the center `(x, y)` coordinate of [`Self::bounds`].
    #[must_use]
    pub const fn center(&self) -> (i32, i32) {
        let cx = self.bounds[0].saturating_add(self.bounds[2]) / 2;
        let cy = self.bounds[1].saturating_add(self.bounds[3]) / 2;
        (cx, cy)
    }

    /// Returns all non-empty textual labels associated with this UI node.
    #[must_use]
    pub fn labels(&self) -> Vec<&str> {
        [
            self.text.as_str(),
            self.desc.as_str(),
            self.hint.as_str(),
            self.res_id.as_str(),
        ]
        .into_iter()
        .filter(|s| !s.trim().is_empty())
        .collect()
    }

    /// Returns `true` when this node represents a password, OTP, PIN, or secure secret field (`CUA-005`).
    #[must_use]
    pub fn is_sensitive(&self) -> bool {
        const SENSITIVE_MARKERS: &[&str] = &[
            "password",
            "passcode",
            "pin",
            "otp",
            "cvv",
            "secret",
            "securetextfield",
            "passwordbox",
            "axsecuretextfield",
        ];
        [
            self.kind.as_str(),
            self.res_id.as_str(),
            self.hint.as_str(),
            self.desc.as_str(),
        ]
        .into_iter()
        .any(|field| {
            let lower = field.to_ascii_lowercase();
            SENSITIVE_MARKERS.iter().any(|m| lower.contains(m))
        })
    }

    /// Returns bounds normalized to `[x, y, w, h]` inside `[0..=1000]` (`CUA-007`, `CUA-013`).
    #[must_use]
    pub fn normalized_bounds(&self, viewport_w: i32, viewport_h: i32) -> [i32; 4] {
        if viewport_w <= 0 || viewport_h <= 0 {
            return [0, 0, 0, 0];
        }
        let norm = |val: i32, max: i32| -> i32 {
            let clamped = i64::from(val).clamp(0, i64::from(max));
            ((clamped * 1000) / i64::from(max)).clamp(0, 1000) as i32
        };
        let x1 = norm(self.bounds[0], viewport_w);
        let y1 = norm(self.bounds[1], viewport_h);
        let x2 = norm(self.bounds[2], viewport_w).max(x1);
        let y2 = norm(self.bounds[3], viewport_h).max(y1);
        [x1, y1, (x2 - x1).min(1000 - x1), (y2 - y1).min(1000 - y1)]
    }

    /// Converts into a JSON object map matching the GAP-QL `UiNode` schema.
    #[must_use]
    pub fn to_graphql_map(&self) -> serde_json::Map<String, serde_json::Value> {
        self.to_graphql_map_with_viewport(1080, 1924, false)
    }

    /// Converts into a JSON object map including CUA `sensitive`, `masked`, and `normBounds` (`CUA-005`, `CUA-013`).
    #[must_use]
    pub fn to_graphql_map_with_viewport(
        &self,
        viewport_w: i32,
        viewport_h: i32,
        masked: bool,
    ) -> serde_json::Map<String, serde_json::Value> {
        let mut map = serde_json::Map::new();
        map.insert("id".to_owned(), serde_json::json!(self.id));
        map.insert("kind".to_owned(), serde_json::json!(self.kind));
        map.insert("text".to_owned(), serde_json::json!(self.text));
        map.insert("hint".to_owned(), serde_json::json!(self.hint));
        map.insert("desc".to_owned(), serde_json::json!(self.desc));
        map.insert("resId".to_owned(), serde_json::json!(self.res_id));
        map.insert("focused".to_owned(), serde_json::json!(self.focused));
        map.insert("clickable".to_owned(), serde_json::json!(self.clickable));
        map.insert("editable".to_owned(), serde_json::json!(self.editable));
        map.insert("checked".to_owned(), serde_json::json!(self.checked));
        map.insert("bounds".to_owned(), serde_json::json!(self.bounds));
        map.insert("sensitive".to_owned(), serde_json::json!(self.is_sensitive()));
        map.insert("masked".to_owned(), serde_json::json!(masked));
        map.insert(
            "normBounds".to_owned(),
            serde_json::json!(self.normalized_bounds(viewport_w, viewport_h)),
        );
        map
    }
}

/// Snapshot of the active Android accessibility UI hierarchy (`SecureUiTree`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecureUiTree {
    pub device_id: String,
    pub package_name: String,
    pub title: String,
    pub secure_screen: bool,
    pub keyguard_locked: bool,
    pub width: i32,
    pub height: i32,
    pub seq: i64,
    pub nodes: Vec<UiNodeInfo>,
}

impl SecureUiTree {
    /// Builds a [`SecureUiTree`] from a [`pixel_core::SecureUiSnapshot`].
    #[must_use]
    pub fn from_pixel_snapshot(device_id: impl Into<String>, snap: &SecureUiSnapshot) -> Self {
        Self {
            device_id: device_id.into(),
            package_name: snap.pkg.clone(),
            title: snap.title.clone(),
            secure_screen: snap.secure,
            keyguard_locked: snap.locked,
            width: snap.w,
            height: snap.h,
            seq: snap.seq,
            nodes: snap.nodes.iter().map(UiNodeInfo::from).collect(),
        }
    }

    /// Looks up a node by numeric ID.
    #[must_use]
    pub fn find_node_by_id(&self, node_id: i32) -> Option<&UiNodeInfo> {
        self.nodes.iter().find(|n| n.id == node_id)
    }

    /// Returns a tap coordinate inside `node_id` that avoids partially-overlapping interactive
    /// sibling nodes (for example Telegram's `EditText` overlapping the left half of `Send`).
    #[must_use]
    pub fn best_tap_point_for_node(&self, node_id: i32) -> Option<(i32, i32)> {
        let target = self.find_node_by_id(node_id)?;
        let tb = target.bounds;
        let (cx, cy) = target.center();
        if tb[2] <= tb[0] || tb[3] <= tb[1] {
            return Some((cx, cy));
        }

        let rect_contains = |outer: [i32; 4], inner: [i32; 4]| {
            outer[0] <= inner[0] && outer[1] <= inner[1] && outer[2] >= inner[2] && outer[3] >= inner[3]
        };
        let point_in_rect = |x: i32, y: i32, r: [i32; 4]| {
            x >= r[0] && x <= r[2] && y >= r[1] && y <= r[3]
        };
        let rect_area = |r: [i32; 4]| {
            let w = i64::from((r[2] - r[0]).max(0));
            let h = i64::from((r[3] - r[1]).max(0));
            w * h
        };

        let blockers: Vec<[i32; 4]> = self
            .nodes
            .iter()
            .filter(|other| {
                if other.id == target.id || !(other.editable || other.clickable) {
                    return false;
                }
                let ob = other.bounds;
                if ob[2] <= ob[0] || ob[3] <= ob[1] {
                    return false;
                }
                let inter_l = tb[0].max(ob[0]);
                let inter_t = tb[1].max(ob[1]);
                let inter_r = tb[2].min(ob[2]);
                let inter_b = tb[3].min(ob[3]);
                if inter_l >= inter_r || inter_t >= inter_b {
                    return false;
                }
                !rect_contains(tb, ob) && !rect_contains(ob, tb)
            })
            .map(|other| other.bounds)
            .collect();

        if !blockers.iter().any(|&ob| point_in_rect(cx, cy, ob)) {
            return Some((cx, cy));
        }

        let mut uncovered: Vec<[i32; 4]> = vec![tb];
        for ob in blockers {
            let mut next = Vec::with_capacity(uncovered.len().saturating_mul(2));
            for r in uncovered {
                let inter_l = r[0].max(ob[0]);
                let inter_t = r[1].max(ob[1]);
                let inter_r = r[2].min(ob[2]);
                let inter_b = r[3].min(ob[3]);
                if inter_l >= inter_r || inter_t >= inter_b {
                    next.push(r);
                    continue;
                }
                let candidates = [
                    [r[0], r[1], inter_l, r[3]],
                    [inter_r, r[1], r[2], r[3]],
                    [r[0], r[1], r[2], inter_t],
                    [r[0], inter_b, r[2], r[3]],
                ];
                for c in candidates {
                    if c[2] > c[0] && c[3] > c[1] {
                        next.push(c);
                    }
                }
            }
            if next.len() > 32 {
                next.sort_by_key(|&r| std::cmp::Reverse(rect_area(r)));
                next.truncate(32);
            }
            uncovered = next;
            if uncovered.is_empty() {
                break;
            }
        }

        let best = uncovered.into_iter().max_by_key(|&r| {
            let min_dim = (r[2] - r[0]).min(r[3] - r[1]);
            (min_dim >= 16, rect_area(r))
        });
        if let Some(b) = best {
            Some((b[0].saturating_add(b[2]) / 2, b[1].saturating_add(b[3]) / 2))
        } else {
            Some((cx, cy))
        }
    }

    /// Looks up the best matching node by label (`text`, `desc`, `hint`, or `res_id`),
    /// preferring clickable exact matches before substring matches.
    #[must_use]
    pub fn find_node_by_label(&self, query: &str) -> Option<&UiNodeInfo> {
        let needle = query.trim().to_lowercase();
        if needle.is_empty() {
            return None;
        }
        // 1. Exact case-insensitive match (clickable preferred).
        if let Some(node) = self.nodes.iter().find(|n| {
            n.clickable && n.labels().iter().any(|l| l.trim().to_lowercase() == needle)
        }) {
            return Some(node);
        }
        if let Some(node) = self
            .nodes
            .iter()
            .find(|n| n.labels().iter().any(|l| l.trim().to_lowercase() == needle))
        {
            return Some(node);
        }
        // 2. Substring match (clickable preferred).
        if let Some(node) = self.nodes.iter().find(|n| {
            n.clickable
                && n.labels()
                    .iter()
                    .any(|l| l.to_lowercase().contains(&needle))
        }) {
            return Some(node);
        }
        self.nodes.iter().find(|n| {
            n.labels()
                .iter()
                .any(|l| l.to_lowercase().contains(&needle))
        })
    }

    /// Returns a copy with sensitive field values replaced by `"[REDACTED_SECURE_FIELD]"` (`CUA-005`).
    #[must_use]
    pub fn sanitized_for_cua(&self, mask_sensitive: bool) -> Self {
        let mut copy = self.clone();
        if mask_sensitive {
            for node in &mut copy.nodes {
                if node.is_sensitive() && !node.text.is_empty() {
                    node.text = "[REDACTED_SECURE_FIELD]".to_owned();
                }
            }
        }
        copy
    }

    /// Derives deterministic Set-of-Mark overlays for interactive nodes sorted by `node_id` (`CUA-007`).
    #[must_use]
    pub fn derive_set_of_mark(&self) -> Vec<SetOfMarkEntry> {
        let mut interactive: Vec<&UiNodeInfo> = self
            .nodes
            .iter()
            .filter(|n| n.clickable || n.editable)
            .collect();
        interactive.sort_by_key(|n| n.id);
        interactive
            .into_iter()
            .enumerate()
            .map(|(idx, n)| SetOfMarkEntry {
                mark_id: u32::try_from(idx + 1).unwrap_or(u32::MAX),
                node_id: n.id,
                kind: n
                    .kind
                    .rsplit('.')
                    .next()
                    .unwrap_or(n.kind.as_str())
                    .to_owned(),
                label: if !n.desc.trim().is_empty() {
                    n.desc.trim().to_owned()
                } else if !n.text.trim().is_empty() {
                    n.text.trim().to_owned()
                } else {
                    n.hint.trim().to_owned()
                },
                norm_bounds: n.normalized_bounds(self.width, self.height),
            })
            .collect()
    }

    /// Converts into a JSON object map matching the GAP-QL `ScreenTree` schema.
    #[must_use]
    pub fn to_graphql_map(&self) -> serde_json::Map<String, serde_json::Value> {
        let mut map = serde_json::Map::new();
        map.insert("deviceId".to_owned(), serde_json::json!(self.device_id));
        map.insert(
            "packageName".to_owned(),
            serde_json::json!(self.package_name),
        );
        map.insert("title".to_owned(), serde_json::json!(self.title));
        map.insert(
            "secureScreen".to_owned(),
            serde_json::json!(self.secure_screen),
        );
        map.insert(
            "keyguardLocked".to_owned(),
            serde_json::json!(self.keyguard_locked),
        );
        map.insert("width".to_owned(), serde_json::json!(self.width));
        map.insert("height".to_owned(), serde_json::json!(self.height));
        let seq_i32 = i32::try_from(self.seq.clamp(0, i64::from(i32::MAX))).unwrap_or(i32::MAX);
        map.insert("seq".to_owned(), serde_json::json!(seq_i32));
        let nodes: Vec<serde_json::Value> = self
            .nodes
            .iter()
            .map(|n| {
                let masked = n.text == "[REDACTED_SECURE_FIELD]";
                serde_json::Value::Object(n.to_graphql_map_with_viewport(
                    self.width,
                    self.height,
                    masked,
                ))
            })
            .collect();
        map.insert("nodes".to_owned(), serde_json::Value::Array(nodes));
        map
    }
}

/// Deterministic Set-of-Mark overlay entry anchored to an interactive Android UI node (`CUA-007`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetOfMarkEntry {
    pub mark_id: u32,
    pub node_id: i32,
    pub kind: String,
    pub label: String,
    pub norm_bounds: [i32; 4],
}

impl SetOfMarkEntry {
    #[must_use]
    pub fn to_graphql_map(&self) -> serde_json::Map<String, serde_json::Value> {
        let mut m = serde_json::Map::new();
        m.insert("markId".to_owned(), serde_json::json!(i32::try_from(self.mark_id).unwrap_or(i32::MAX)));
        m.insert("nodeId".to_owned(), serde_json::json!(self.node_id));
        m.insert("kind".to_owned(), serde_json::json!(self.kind));
        m.insert("label".to_owned(), serde_json::json!(self.label));
        m.insert("normBounds".to_owned(), serde_json::json!(self.norm_bounds));
        m
    }
}

/// Compact incremental accessibility UI diff keyed by stable `node_id` (`CUA-013`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiTreeDiff {
    pub device_id: String,
    pub package_name: String,
    pub base_seq: i64,
    pub next_seq: i64,
    pub width: i32,
    pub height: i32,
    pub added: Vec<UiNodeInfo>,
    pub updated: Vec<UiNodeInfo>,
    pub removed: Vec<i32>,
}

impl UiTreeDiff {
    #[must_use]
    pub fn to_graphql_map(&self) -> serde_json::Map<String, serde_json::Value> {
        let mut m = serde_json::Map::new();
        m.insert("deviceId".to_owned(), serde_json::json!(self.device_id));
        m.insert("packageName".to_owned(), serde_json::json!(self.package_name));
        m.insert(
            "baseSeq".to_owned(),
            serde_json::json!(i32::try_from(self.base_seq.clamp(0, i64::from(i32::MAX))).unwrap_or(i32::MAX)),
        );
        m.insert(
            "nextSeq".to_owned(),
            serde_json::json!(i32::try_from(self.next_seq.clamp(0, i64::from(i32::MAX))).unwrap_or(i32::MAX)),
        );
        m.insert(
            "added".to_owned(),
            serde_json::Value::Array(
                self.added
                    .iter()
                    .map(|n| {
                        let masked = n.text == "[REDACTED_SECURE_FIELD]";
                        serde_json::Value::Object(n.to_graphql_map_with_viewport(
                            self.width,
                            self.height,
                            masked,
                        ))
                    })
                    .collect(),
            ),
        );
        m.insert(
            "updated".to_owned(),
            serde_json::Value::Array(
                self.updated
                    .iter()
                    .map(|n| {
                        let masked = n.text == "[REDACTED_SECURE_FIELD]";
                        serde_json::Value::Object(n.to_graphql_map_with_viewport(
                            self.width,
                            self.height,
                            masked,
                        ))
                    })
                    .collect(),
            ),
        );
        m.insert("removed".to_owned(), serde_json::json!(self.removed));
        m
    }
}

/// Computes an incremental diff between two sanitized [`SecureUiTree`] snapshots (`CUA-013`).
#[must_use]
pub fn compute_ui_tree_diff(prev: Option<&SecureUiTree>, next: &SecureUiTree) -> UiTreeDiff {
    let Some(prev) = prev else {
        return UiTreeDiff {
            device_id: next.device_id.clone(),
            package_name: next.package_name.clone(),
            base_seq: 0,
            next_seq: next.seq,
            width: next.width,
            height: next.height,
            added: next.nodes.clone(),
            updated: Vec::new(),
            removed: Vec::new(),
        };
    };
    let prev_map: BTreeMap<i32, &UiNodeInfo> = prev.nodes.iter().map(|n| (n.id, n)).collect();
    let next_map: BTreeMap<i32, &UiNodeInfo> = next.nodes.iter().map(|n| (n.id, n)).collect();
    let mut added = Vec::new();
    let mut updated = Vec::new();
    for (&id, &node) in &next_map {
        match prev_map.get(&id) {
            None => added.push(node.clone()),
            Some(&old) if old != node => updated.push(node.clone()),
            Some(_) => {}
        }
    }
    let removed = prev_map
        .keys()
        .filter(|id| !next_map.contains_key(id))
        .copied()
        .collect();
    UiTreeDiff {
        device_id: next.device_id.clone(),
        package_name: next.package_name.clone(),
        base_seq: prev.seq,
        next_seq: next.seq,
        width: next.width,
        height: next.height,
        added,
        updated,
        removed,
    }
}

/// Escapes any literal `<gap:untrusted` or `</gap:untrusted` delimiters (case-insensitive)
/// so untrusted Android content cannot escape its Rule-of-Two taint wrapper.
#[must_use]
pub fn escape_untrusted_tags(raw: &str) -> String {
    const OPEN: &[u8] = b"<gap:untrusted";
    const CLOSE: &[u8] = b"</gap:untrusted";

    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(raw.len());
    let mut i = 0_usize;
    let mut last_copied = 0_usize;

    while i < bytes.len() {
        let rest = &bytes[i..];
        let matched_open = rest.len() >= OPEN.len() && rest[..OPEN.len()].eq_ignore_ascii_case(OPEN);
        let matched_close =
            !matched_open && rest.len() >= CLOSE.len() && rest[..CLOSE.len()].eq_ignore_ascii_case(CLOSE);
        if matched_open || matched_close {
            out.push_str(&raw[last_copied..i]);
            out.push_str("&lt;");
            i += 1;
            last_copied = i;
        } else {
            let ch_len = raw[i..].chars().next().map_or(1, char::len_utf8);
            i += ch_len;
        }
    }
    out.push_str(&raw[last_copied..]);
    out
}

/// Wraps untrusted content in a GAP `<gap:untrusted source="...">...</gap:untrusted>` envelope.
#[must_use]
pub fn wrap_untrusted_text(source: &str, raw: &str) -> String {
    let safe_source = escape_untrusted_tags(source).replace('"', "&quot;");
    let safe_body = escape_untrusted_tags(raw);
    format!("<gap:untrusted source=\"{safe_source}\">{safe_body}</gap:untrusted>")
}

/// Notification view with Rule-of-Two `<gap:untrusted>` wrapping applied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaintedNotification {
    pub notif_key: String,
    pub pkg: String,
    pub app_name: String,
    pub title: String,
    pub text: String,
    pub sub_text: String,
    pub post_time: String,
    pub can_reply: bool,
    pub tainted_payload: String,
}

impl TaintedNotification {
    /// Wraps a [`pixel_core::NotificationPayload`] inside `<gap:untrusted>` taint envelopes.
    #[must_use]
    pub fn from_payload(notif: &NotificationPayload) -> Self {
        let source = if notif.pkg.trim().is_empty() {
            "android:notification".to_owned()
        } else {
            format!("android:notif:{}", notif.pkg.trim())
        };
        let combined = format!(
            "app={} | title={} | text={} | subText={}",
            notif.app_name, notif.title, notif.text, notif.sub_text
        );
        Self {
            notif_key: notif.notif_key.clone(),
            pkg: notif.pkg.clone(),
            app_name: wrap_untrusted_text(&source, &notif.app_name),
            title: wrap_untrusted_text(&source, &notif.title),
            text: wrap_untrusted_text(&source, &notif.text),
            sub_text: wrap_untrusted_text(&source, &notif.sub_text),
            post_time: notif.post_time.to_string(),
            can_reply: notif.can_reply,
            tainted_payload: wrap_untrusted_text(&source, &combined),
        }
    }

    /// Converts into a JSON object map matching the GAP-QL `DeviceNotification` schema.
    #[must_use]
    pub fn to_graphql_map(&self) -> serde_json::Map<String, serde_json::Value> {
        let mut map = serde_json::Map::new();
        map.insert("notifKey".to_owned(), serde_json::json!(self.notif_key));
        map.insert("pkg".to_owned(), serde_json::json!(self.pkg));
        map.insert("appName".to_owned(), serde_json::json!(self.app_name));
        map.insert("title".to_owned(), serde_json::json!(self.title));
        map.insert("text".to_owned(), serde_json::json!(self.text));
        map.insert("subText".to_owned(), serde_json::json!(self.sub_text));
        map.insert("postTime".to_owned(), serde_json::json!(self.post_time));
        map.insert("canReply".to_owned(), serde_json::json!(self.can_reply));
        map.insert(
            "taintedPayload".to_owned(),
            serde_json::json!(self.tainted_payload),
        );
        map
    }
}

/// Optional screenshot payload returned by [`DeviceBridge::screenshot`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreenshotData {
    pub device_id: String,
    pub mime_type: String,
    pub width: i32,
    pub height: i32,
    pub bytes: Vec<u8>,
    pub base64: String,
    pub secure_screen: bool,
    pub blake3_digest: String,
}

impl ScreenshotData {
    /// Builds a [`ScreenshotData`] from raw image bytes, computes BLAKE3 digest, and encodes base64 automatically.
    #[must_use]
    pub fn from_bytes(
        device_id: impl Into<String>,
        mime_type: impl Into<String>,
        width: i32,
        height: i32,
        bytes: Vec<u8>,
        secure_screen: bool,
    ) -> Self {
        let blake3_digest = blake3::hash(&bytes).to_hex().to_string();
        let base64 = encode_base64(&bytes);
        Self {
            device_id: device_id.into(),
            mime_type: mime_type.into(),
            width,
            height,
            bytes,
            base64,
            secure_screen,
            blake3_digest,
        }
    }

    /// Converts into a JSON object map matching the GAP-QL `ScreenshotResult` schema.
    #[must_use]
    pub fn to_graphql_map(&self) -> serde_json::Map<String, serde_json::Value> {
        self.to_graphql_map_with_marks(&[])
    }

    /// Converts into a JSON object map including CUA BLAKE3 digest, `no-store`, and Set-of-Mark overlays (`CUA-007`, `CUA-014`).
    #[must_use]
    pub fn to_graphql_map_with_marks(
        &self,
        marks: &[SetOfMarkEntry],
    ) -> serde_json::Map<String, serde_json::Value> {
        let mut map = serde_json::Map::new();
        map.insert("deviceId".to_owned(), serde_json::json!(self.device_id));
        map.insert("mimeType".to_owned(), serde_json::json!(self.mime_type));
        map.insert("width".to_owned(), serde_json::json!(self.width));
        map.insert("height".to_owned(), serde_json::json!(self.height));
        map.insert("base64".to_owned(), serde_json::json!(self.base64));
        map.insert(
            "byteLen".to_owned(),
            serde_json::json!(i32::try_from(self.bytes.len()).unwrap_or(i32::MAX)),
        );
        map.insert(
            "secureScreen".to_owned(),
            serde_json::json!(self.secure_screen),
        );
        map.insert(
            "blake3Digest".to_owned(),
            serde_json::json!(self.blake3_digest),
        );
        map.insert("coordSpaceMax".to_owned(), serde_json::json!(1000));
        map.insert("cacheable".to_owned(), serde_json::json!(false));
        map.insert("cacheControl".to_owned(), serde_json::json!("no-store"));
        map.insert(
            "marks".to_owned(),
            serde_json::Value::Array(
                marks
                    .iter()
                    .map(|m| serde_json::Value::Object(m.to_graphql_map()))
                    .collect(),
            ),
        );
        map
    }
}

/// Device orientation modes aligned with `pixel_core::control::CMD_SET_ORIENTATION`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrientationMode {
    Auto,
    Independent,
    Portrait,
    Landscape,
    ReversePortrait,
    ReverseLandscape,
}

impl OrientationMode {
    /// Parses orientation names in English, Vietnamese, or numeric wire form.
    pub fn parse(raw: &str) -> BridgeResult<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "0" | "auto" | "follow" | "follow_source" | "tu_dong" | "tự động" => Ok(Self::Auto),
            "1" | "independent" => Ok(Self::Independent),
            "2" | "portrait" | "vertical" | "doc" | "dọc" => Ok(Self::Portrait),
            "3" | "landscape" | "horizontal" | "ngang" => Ok(Self::Landscape),
            "4" | "reverse_portrait" | "rev_portrait" => Ok(Self::ReversePortrait),
            "5" | "reverse_landscape" | "rev_landscape" => Ok(Self::ReverseLandscape),
            other => Err(BridgeError::InvalidArgument(format!(
                "unsupported orientation mode `{other}`"
            ))),
        }
    }

    /// Maps to the `pixel-core` `CMD_SET_ORIENTATION` wire constant.
    #[must_use]
    pub const fn wire_code(self) -> i32 {
        match self {
            Self::Auto => ORIENT_FOLLOW_SOURCE,
            Self::Independent => ORIENT_INDEPENDENT_REMOTE,
            Self::Portrait => ORIENT_FORCE_PORTRAIT,
            Self::Landscape => ORIENT_FORCE_LANDSCAPE,
            Self::ReversePortrait => ORIENT_FORCE_REV_PORTRAIT,
            Self::ReverseLandscape => ORIENT_FORCE_REV_LANDSCAPE,
        }
    }

    /// Canonical lowercase label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Independent => "independent",
            Self::Portrait => "portrait",
            Self::Landscape => "landscape",
            Self::ReversePortrait => "reverse_portrait",
            Self::ReverseLandscape => "reverse_landscape",
        }
    }
}

/// Receipt emitted by [`DeviceBridge`] action execution hooks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionOutcome {
    pub ok: bool,
    pub device_id: String,
    pub action: String,
    pub message: String,
}

/// Thread-safe bridge between GAP and Omni-Cute Android device telemetry & control.
pub trait DeviceBridge: Send + Sync + fmt::Debug {
    fn list_devices(&self) -> BridgeResult<Vec<DeviceSnapshot>>;
    fn device_health(&self, device_id: &str) -> BridgeResult<DeviceSnapshot>;
    fn screen_tree(&self, device_id: &str) -> BridgeResult<SecureUiTree>;
    fn notifications(&self, device_id: &str) -> BridgeResult<Vec<NotificationPayload>>;
    fn installed_apps(&self, device_id: &str) -> BridgeResult<Vec<String>>;
    fn clipboard(&self, device_id: &str) -> BridgeResult<String>;
    fn screenshot(&self, device_id: &str) -> BridgeResult<ScreenshotData>;

    fn tap(&self, device_id: &str, x: i32, y: i32) -> BridgeResult<ActionOutcome>;
    fn tap_node(&self, device_id: &str, node_id: i32) -> BridgeResult<ActionOutcome>;
    fn swipe(
        &self,
        device_id: &str,
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
        duration_ms: u32,
    ) -> BridgeResult<ActionOutcome>;
    fn type_text(&self, device_id: &str, text: &str) -> BridgeResult<ActionOutcome>;
    fn press_key(&self, device_id: &str, keycode: i32) -> BridgeResult<ActionOutcome>;
    fn launch_app(&self, device_id: &str, pkg: &str) -> BridgeResult<ActionOutcome>;
    fn set_orientation(&self, device_id: &str, mode: OrientationMode)
    -> BridgeResult<ActionOutcome>;
    fn set_clipboard(&self, device_id: &str, text: &str) -> BridgeResult<ActionOutcome>;
    fn dismiss_notification(&self, device_id: &str, key: &str) -> BridgeResult<ActionOutcome>;
}

/// Cloneable thread-safe handle to a [`DeviceBridge`].
#[derive(Clone, Debug)]
pub struct SharedDeviceBridge {
    inner: Arc<dyn DeviceBridge>,
}

impl SharedDeviceBridge {
    /// Wraps any [`DeviceBridge`] implementation.
    #[must_use]
    pub fn new<B: DeviceBridge + 'static>(bridge: B) -> Self {
        Self {
            inner: Arc::new(bridge),
        }
    }

    /// Wraps an `Arc<dyn DeviceBridge>`.
    #[must_use]
    pub fn from_arc(inner: Arc<dyn DeviceBridge>) -> Self {
        Self { inner }
    }

    /// Creates a [`SharedDeviceBridge`] backed by [`MockDeviceBridge::with_demo_device`].
    #[must_use]
    pub fn demo() -> Self {
        Self::new(MockDeviceBridge::with_demo_device())
    }

    /// Resolves the target device serial: uses `explicit` if non-empty, otherwise picks the
    /// first online device (or first registered device).
    pub fn resolve_device_id(&self, explicit: Option<&str>) -> BridgeResult<String> {
        if let Some(id) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
            return Ok(id.to_owned());
        }
        let devices = self.list_devices()?;
        if let Some(online) = devices.iter().find(|d| d.online) {
            return Ok(online.serial.clone());
        }
        devices
            .into_iter()
            .next()
            .map(|d| d.serial)
            .ok_or_else(|| BridgeError::Unavailable("no Android devices registered".to_owned()))
    }

    pub fn list_devices(&self) -> BridgeResult<Vec<DeviceSnapshot>> {
        self.inner.list_devices()
    }

    pub fn device_health(&self, device_id: &str) -> BridgeResult<DeviceSnapshot> {
        self.inner.device_health(device_id)
    }

    pub fn screen_tree(&self, device_id: &str) -> BridgeResult<SecureUiTree> {
        self.inner.screen_tree(device_id)
    }

    pub fn notifications(&self, device_id: &str) -> BridgeResult<Vec<NotificationPayload>> {
        self.inner.notifications(device_id)
    }

    pub fn notifications_tainted(&self, device_id: &str) -> BridgeResult<Vec<TaintedNotification>> {
        let raw = self.inner.notifications(device_id)?;
        Ok(raw.iter().map(TaintedNotification::from_payload).collect())
    }

    pub fn installed_apps(&self, device_id: &str) -> BridgeResult<Vec<String>> {
        self.inner.installed_apps(device_id)
    }

    pub fn clipboard(&self, device_id: &str) -> BridgeResult<String> {
        self.inner.clipboard(device_id)
    }

    pub fn screenshot(&self, device_id: &str) -> BridgeResult<ScreenshotData> {
        self.inner.screenshot(device_id)
    }

    pub fn tap(&self, device_id: &str, x: i32, y: i32) -> BridgeResult<ActionOutcome> {
        self.inner.tap(device_id, x, y)
    }

    pub fn tap_node(&self, device_id: &str, node_id: i32) -> BridgeResult<ActionOutcome> {
        self.inner.tap_node(device_id, node_id)
    }

    pub fn swipe(
        &self,
        device_id: &str,
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
        duration_ms: u32,
    ) -> BridgeResult<ActionOutcome> {
        self.inner
            .swipe(device_id, x1, y1, x2, y2, duration_ms)
    }

    pub fn type_text(&self, device_id: &str, text: &str) -> BridgeResult<ActionOutcome> {
        self.inner.type_text(device_id, text)
    }

    pub fn press_key(&self, device_id: &str, keycode: i32) -> BridgeResult<ActionOutcome> {
        self.inner.press_key(device_id, keycode)
    }

    pub fn launch_app(&self, device_id: &str, pkg: &str) -> BridgeResult<ActionOutcome> {
        self.inner.launch_app(device_id, pkg)
    }

    pub fn set_orientation(
        &self,
        device_id: &str,
        mode: OrientationMode,
    ) -> BridgeResult<ActionOutcome> {
        self.inner.set_orientation(device_id, mode)
    }

    pub fn set_clipboard(&self, device_id: &str, text: &str) -> BridgeResult<ActionOutcome> {
        self.inner.set_clipboard(device_id, text)
    }

    pub fn dismiss_notification(&self, device_id: &str, key: &str) -> BridgeResult<ActionOutcome> {
        self.inner.dismiss_notification(device_id, key)
    }
}

/// Recorded command invocation on [`MockDeviceBridge`] or [`LiveDeviceBridge`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum BridgeAction {
    Tap {
        device_id: String,
        x: i32,
        y: i32,
    },
    TapNode {
        device_id: String,
        node_id: i32,
    },
    Swipe {
        device_id: String,
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
        duration_ms: u32,
    },
    TypeText {
        device_id: String,
        text: String,
    },
    PressKey {
        device_id: String,
        keycode: i32,
    },
    LaunchApp {
        device_id: String,
        pkg: String,
    },
    SetOrientation {
        device_id: String,
        mode: OrientationMode,
    },
    SetClipboard {
        device_id: String,
        text: String,
    },
    DismissNotification {
        device_id: String,
        key: String,
    },
}

#[derive(Debug, Default)]
struct DeviceEntry {
    snapshot: DeviceSnapshot,
    screen_tree: SecureUiTree,
    notifications: Vec<NotificationPayload>,
    installed_apps: Vec<String>,
    clipboard: String,
    screenshot: Option<ScreenshotData>,
}

/// Stateful in-memory [`DeviceBridge`] test double and live snapshot store, optionally
/// forwarding control commands to attached [`pixel_core::ControlClient`] handles.
#[derive(Clone, Default)]
pub struct MockDeviceBridge {
    devices: Arc<Mutex<BTreeMap<String, DeviceEntry>>>,
    actions: Arc<Mutex<Vec<BridgeAction>>>,
    controls: Arc<Mutex<BTreeMap<String, Arc<ControlClient>>>>,
}

impl fmt::Debug for MockDeviceBridge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let device_count = self
            .devices
            .lock()
            .map_or(0, |g| g.len());
        let action_count = self
            .actions
            .lock()
            .map_or(0, |g| g.len());
        f.debug_struct("MockDeviceBridge")
            .field("device_count", &device_count)
            .field("action_count", &action_count)
            .finish_non_exhaustive()
    }
}

impl MockDeviceBridge {
    /// Creates an empty [`MockDeviceBridge`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a [`MockDeviceBridge`] pre-seeded with a demo online Android device (`pixel-demo-01`),
    /// sample UI nodes, sample notification, clipboard, installed apps, and screenshot bytes.
    #[must_use]
    pub fn with_demo_device() -> Self {
        let bridge = Self::new();
        let dev = DeviceSnapshot {
            serial: "pixel-demo-01".to_owned(),
            name: "Pixel 9 Pro".to_owned(),
            model: "Pixel 9 Pro (Android 15)".to_owned(),
            ip: "192.168.1.42".to_owned(),
            port: 5555,
            online: true,
            battery_pct: 84,
            temp_tenths_c: 315,
            free_ram_mb: 6144,
            wifi_rssi: -52,
            keyguard_locked: false,
            secure_screen: false,
            codec: "HEVC".to_owned(),
            fps: 60,
            width: 1440,
            height: 2960,
        };
        bridge.upsert_device(dev);
        bridge.set_screen_tree(
            "pixel-demo-01",
            SecureUiTree {
                device_id: "pixel-demo-01".to_owned(),
                package_name: "com.android.launcher3".to_owned(),
                title: "Home".to_owned(),
                secure_screen: false,
                keyguard_locked: false,
                width: 1440,
                height: 2960,
                seq: 1,
                nodes: vec![
                    UiNodeInfo {
                        id: 1,
                        kind: "android.widget.Button".to_owned(),
                        text: "Settings".to_owned(),
                        hint: "Open Settings".to_owned(),
                        desc: "Settings".to_owned(),
                        res_id: "com.android.launcher3:id/btn_settings".to_owned(),
                        focused: false,
                        clickable: true,
                        editable: false,
                        checked: false,
                        bounds: [120, 420, 420, 540],
                    },
                    UiNodeInfo {
                        id: 2,
                        kind: "android.widget.EditText".to_owned(),
                        text: String::new(),
                        hint: "Search apps".to_owned(),
                        desc: "Search".to_owned(),
                        res_id: "com.android.launcher3:id/search_box".to_owned(),
                        focused: true,
                        clickable: true,
                        editable: true,
                        checked: false,
                        bounds: [80, 180, 1360, 290],
                    },
                    UiNodeInfo {
                        id: 3,
                        kind: "android.widget.Button".to_owned(),
                        text: "OK".to_owned(),
                        hint: String::new(),
                        desc: "OK".to_owned(),
                        res_id: "android:id/button1".to_owned(),
                        focused: false,
                        clickable: true,
                        editable: false,
                        checked: false,
                        bounds: [900, 2200, 1280, 2320],
                    },
                ],
            },
        );
        bridge.push_notification(
            "pixel-demo-01",
            NotificationPayload {
                notif_key: "0|com.example.chat|101".to_owned(),
                pkg: "com.example.chat".to_owned(),
                app_name: "ChatApp".to_owned(),
                title: "Alice".to_owned(),
                text: "Meeting at 15:00".to_owned(),
                sub_text: "General".to_owned(),
                post_time: 1_760_000_123_000,
                can_reply: true,
                ..NotificationPayload::default()
            },
        );
        bridge.set_installed_apps(
            "pixel-demo-01",
            vec![
                "com.android.settings".to_owned(),
                "com.android.chrome".to_owned(),
                "com.google.android.youtube".to_owned(),
                "com.example.chat".to_owned(),
            ],
        );
        bridge.set_clipboard_text("pixel-demo-01", "omni-cute-clipboard");
        bridge.set_screenshot_bytes(
            "pixel-demo-01",
            "image/png",
            1440,
            2960,
            vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A],
        );
        bridge
    }

    /// Inserts or updates a device snapshot while preserving existing live telemetry
    /// if the incoming snapshot has zeroed default telemetry (`battery_pct=0, free_ram_mb=0`).
    pub fn upsert_device_metadata(&self, mut snapshot: DeviceSnapshot) {
        let serial = snapshot.serial.clone();
        let mut guard = self
            .devices
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let entry = guard.entry(serial.clone()).or_default();
        let incoming_empty_telemetry = snapshot.battery_pct == 0
            && snapshot.free_ram_mb == 0
            && snapshot.wifi_rssi <= -127
            && snapshot.temp_tenths_c == 0;
        let existing_has_telemetry = entry.snapshot.battery_pct > 0
            || entry.snapshot.free_ram_mb > 0
            || entry.snapshot.wifi_rssi > -127
            || entry.snapshot.temp_tenths_c != 0;
        if incoming_empty_telemetry && existing_has_telemetry {
            snapshot.battery_pct = entry.snapshot.battery_pct;
            snapshot.temp_tenths_c = entry.snapshot.temp_tenths_c;
            snapshot.free_ram_mb = entry.snapshot.free_ram_mb;
            snapshot.wifi_rssi = entry.snapshot.wifi_rssi;
            snapshot.keyguard_locked = entry.snapshot.keyguard_locked;
            snapshot.secure_screen = entry.snapshot.secure_screen;
            snapshot.codec = entry.snapshot.codec.clone();
            snapshot.fps = entry.snapshot.fps;
            snapshot.width = entry.snapshot.width;
            snapshot.height = entry.snapshot.height;
        }
        entry.snapshot = snapshot;
        if entry.screen_tree.device_id.is_empty() {
            entry.screen_tree.device_id = serial;
        }
    }

    /// Updates a device snapshot in place if it exists.
    pub fn update_snapshot(&self, device_id: &str, f: impl FnOnce(&mut DeviceSnapshot)) {
        let mut guard = self
            .devices
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(entry) = guard.get_mut(device_id) {
            f(&mut entry.snapshot);
        }
    }

    /// Returns true if a real-time [`ControlClient`] is currently attached for `device_id`.
    #[must_use]
    pub fn has_control_client(&self, device_id: &str) -> bool {
        self.control_for(device_id).is_some()
    }

    /// Replaces cached notifications for `device_id`.
    pub fn set_notifications(&self, device_id: &str, notifs: Vec<NotificationPayload>) {
        let mut guard = self
            .devices
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let entry = guard.entry(device_id.to_owned()).or_default();
        entry.notifications = notifs;
    }

    /// Returns number of cached notifications for `device_id`.
    #[must_use]
    pub fn notification_count(&self, device_id: &str) -> usize {
        self.devices
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(device_id)
            .map_or(0, |e| e.notifications.len())
    }

    /// Inserts or updates a device snapshot.
    pub fn upsert_device(&self, snapshot: DeviceSnapshot) {
        let serial = snapshot.serial.clone();
        let mut guard = self
            .devices
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let entry = guard.entry(serial.clone()).or_default();
        entry.snapshot = snapshot;
        if entry.screen_tree.device_id.is_empty() {
            entry.screen_tree.device_id = serial;
        }
    }

    /// Attaches a live [`pixel_core::ControlClient`] so bridge actions are also dispatched over ADB/UDP.
    pub fn attach_control_client(&self, device_id: impl Into<String>, client: Arc<ControlClient>) {
        let mut guard = self
            .controls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.insert(device_id.into(), client);
    }

    /// Updates `secure_screen` (`FLAG_SECURE`) on both the device snapshot and latest UI tree.
    pub fn set_secure_screen(&self, device_id: &str, secure: bool) {
        let mut guard = self
            .devices
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(entry) = guard.get_mut(device_id) {
            entry.snapshot.secure_screen = secure;
            entry.screen_tree.secure_screen = secure;
            if let Some(ref mut ss) = entry.screenshot {
                ss.secure_screen = secure;
            }
        }
    }

    /// Sets the latest [`SecureUiTree`] for `device_id`.
    pub fn set_screen_tree(&self, device_id: &str, mut tree: SecureUiTree) {
        tree.device_id = device_id.to_owned();
        let mut guard = self
            .devices
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let entry = guard.entry(device_id.to_owned()).or_default();
        if entry.snapshot.serial.is_empty() {
            entry.snapshot.serial = device_id.to_owned();
        }
        entry.snapshot.secure_screen = tree.secure_screen;
        entry.snapshot.keyguard_locked = tree.keyguard_locked;
        entry.snapshot.width = tree.width;
        entry.snapshot.height = tree.height;
        entry.screen_tree = tree;
    }

    /// Pushes a notification onto `device_id`.
    pub fn push_notification(&self, device_id: &str, notif: NotificationPayload) {
        let mut guard = self
            .devices
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let entry = guard.entry(device_id.to_owned()).or_default();
        entry.notifications.push(notif);
    }

    /// Replaces the installed app package list for `device_id`.
    pub fn set_installed_apps(&self, device_id: &str, apps: Vec<String>) {
        let mut guard = self
            .devices
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let entry = guard.entry(device_id.to_owned()).or_default();
        entry.installed_apps = apps;
    }

    /// Replaces clipboard text for `device_id`.
    pub fn set_clipboard_text(&self, device_id: &str, text: impl Into<String>) {
        let mut guard = self
            .devices
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let entry = guard.entry(device_id.to_owned()).or_default();
        entry.clipboard = text.into();
    }

    /// Sets raw screenshot bytes for `device_id`.
    pub fn set_screenshot_bytes(
        &self,
        device_id: &str,
        mime_type: impl Into<String>,
        width: i32,
        height: i32,
        bytes: Vec<u8>,
    ) {
        let mut guard = self
            .devices
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let entry = guard.entry(device_id.to_owned()).or_default();
        let secure = entry.snapshot.secure_screen || entry.screen_tree.secure_screen;
        entry.screenshot = Some(ScreenshotData::from_bytes(
            device_id, mime_type, width, height, bytes, secure,
        ));
    }

    /// Returns a snapshot of all recorded actions.
    #[must_use]
    pub fn recorded_actions(&self) -> Vec<BridgeAction> {
        self.actions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Clears recorded actions.
    pub fn clear_actions(&self) {
        self.actions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
    }

    fn record_action(&self, action: BridgeAction) {
        self.actions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(action);
    }

    fn control_for(&self, device_id: &str) -> Option<Arc<ControlClient>> {
        self.controls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(device_id)
            .cloned()
    }
}

impl DeviceBridge for MockDeviceBridge {
    fn list_devices(&self) -> BridgeResult<Vec<DeviceSnapshot>> {
        let guard = self
            .devices
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut list: Vec<DeviceSnapshot> = guard.values().map(|e| e.snapshot.clone()).collect();
        list.sort_by(|a, b| b.online.cmp(&a.online).then_with(|| a.serial.cmp(&b.serial)));
        Ok(list)
    }

    fn device_health(&self, device_id: &str) -> BridgeResult<DeviceSnapshot> {
        let guard = self
            .devices
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard
            .get(device_id)
            .map(|e| e.snapshot.clone())
            .ok_or_else(|| BridgeError::NotFound(format!("device `{device_id}`")))
    }

    fn screen_tree(&self, device_id: &str) -> BridgeResult<SecureUiTree> {
        let guard = self
            .devices
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard
            .get(device_id)
            .map(|e| e.screen_tree.clone())
            .ok_or_else(|| BridgeError::NotFound(format!("device `{device_id}`")))
    }

    fn notifications(&self, device_id: &str) -> BridgeResult<Vec<NotificationPayload>> {
        let guard = self
            .devices
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard
            .get(device_id)
            .map(|e| e.notifications.clone())
            .ok_or_else(|| BridgeError::NotFound(format!("device `{device_id}`")))
    }

    fn installed_apps(&self, device_id: &str) -> BridgeResult<Vec<String>> {
        let guard = self
            .devices
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard
            .get(device_id)
            .map(|e| e.installed_apps.clone())
            .ok_or_else(|| BridgeError::NotFound(format!("device `{device_id}`")))
    }

    fn clipboard(&self, device_id: &str) -> BridgeResult<String> {
        let guard = self
            .devices
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard
            .get(device_id)
            .map(|e| e.clipboard.clone())
            .ok_or_else(|| BridgeError::NotFound(format!("device `{device_id}`")))
    }

    fn screenshot(&self, device_id: &str) -> BridgeResult<ScreenshotData> {
        let guard = self
            .devices
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let entry = guard
            .get(device_id)
            .ok_or_else(|| BridgeError::NotFound(format!("device `{device_id}`")))?;
        entry
            .screenshot
            .clone()
            .ok_or_else(|| BridgeError::Unavailable(format!("no screenshot cached for `{device_id}`")))
    }

    fn tap(&self, device_id: &str, x: i32, y: i32) -> BridgeResult<ActionOutcome> {
        let (w, h) = {
            let guard = self
                .devices
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let entry = guard
                .get(device_id)
                .ok_or_else(|| BridgeError::NotFound(format!("device `{device_id}`")))?;
            (entry.snapshot.width.max(1), entry.snapshot.height.max(1))
        };
        if let Some(ctrl) = self.control_for(device_id) {
            let nx = ((i64::from(x.max(0)) * 65535) / i64::from(w)).clamp(0, 65535) as i32;
            let ny = ((i64::from(y.max(0)) * 65535) / i64::from(h)).clamp(0, 65535) as i32;
            ctrl.send_touch(pixel_core::control::CMD_DOWN, nx, ny);
            ctrl.send_touch(pixel_core::control::CMD_UP, nx, ny);
        }
        self.record_action(BridgeAction::Tap {
            device_id: device_id.to_owned(),
            x,
            y,
        });
        Ok(ActionOutcome {
            ok: true,
            device_id: device_id.to_owned(),
            action: "tap".to_owned(),
            message: format!("tapped ({x}, {y}) on `{device_id}`"),
        })
    }

    fn tap_node(&self, device_id: &str, node_id: i32) -> BridgeResult<ActionOutcome> {
        let (label, cx, cy, w, h) = {
            let guard = self
                .devices
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let entry = guard
                .get(device_id)
                .ok_or_else(|| BridgeError::NotFound(format!("device `{device_id}`")))?;
            let node = entry
                .screen_tree
                .find_node_by_id(node_id)
                .ok_or_else(|| BridgeError::NotFound(format!("ui node `{node_id}`")))?;
            let (cx, cy) = node.center();
            let label = node
                .labels()
                .into_iter()
                .next()
                .unwrap_or("node")
                .to_owned();
            (
                label,
                cx,
                cy,
                entry.snapshot.width.max(1),
                entry.snapshot.height.max(1),
            )
        };
        if let Some(ctrl) = self.control_for(device_id) {
            let nx = ((i64::from(cx.max(0)) * 65535) / i64::from(w)).clamp(0, 65535) as i32;
            let ny = ((i64::from(cy.max(0)) * 65535) / i64::from(h)).clamp(0, 65535) as i32;
            ctrl.send_touch(pixel_core::control::CMD_DOWN, nx, ny);
            ctrl.send_touch(pixel_core::control::CMD_UP, nx, ny);
        }
        self.record_action(BridgeAction::TapNode {
            device_id: device_id.to_owned(),
            node_id,
        });
        Ok(ActionOutcome {
            ok: true,
            device_id: device_id.to_owned(),
            action: "tapNode".to_owned(),
            message: format!("tapped UI node #{node_id} (`{label}`) at ({cx}, {cy}) on `{device_id}`"),
        })
    }

    fn swipe(
        &self,
        device_id: &str,
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
        duration_ms: u32,
    ) -> BridgeResult<ActionOutcome> {
        let (w, h) = {
            let guard = self
                .devices
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let entry = guard
                .get(device_id)
                .ok_or_else(|| BridgeError::NotFound(format!("device `{device_id}`")))?;
            (entry.snapshot.width.max(1), entry.snapshot.height.max(1))
        };
        if let Some(ctrl) = self.control_for(device_id) {
            let nx1 = ((i64::from(x1.max(0)) * 65535) / i64::from(w)).clamp(0, 65535) as i32;
            let ny1 = ((i64::from(y1.max(0)) * 65535) / i64::from(h)).clamp(0, 65535) as i32;
            let nx2 = ((i64::from(x2.max(0)) * 65535) / i64::from(w)).clamp(0, 65535) as i32;
            let ny2 = ((i64::from(y2.max(0)) * 65535) / i64::from(h)).clamp(0, 65535) as i32;
            ctrl.send_touch(pixel_core::control::CMD_DOWN, nx1, ny1);
            ctrl.send_touch(pixel_core::control::CMD_MOVE, nx2, ny2);
            ctrl.send_touch(pixel_core::control::CMD_UP, nx2, ny2);
        }
        self.record_action(BridgeAction::Swipe {
            device_id: device_id.to_owned(),
            x1,
            y1,
            x2,
            y2,
            duration_ms,
        });
        Ok(ActionOutcome {
            ok: true,
            device_id: device_id.to_owned(),
            action: "swipe".to_owned(),
            message: format!("swiped ({x1},{y1}) -> ({x2},{y2}) in {duration_ms}ms on `{device_id}`"),
        })
    }

    fn type_text(&self, device_id: &str, text: &str) -> BridgeResult<ActionOutcome> {
        {
            let guard = self
                .devices
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if !guard.contains_key(device_id) {
                return Err(BridgeError::NotFound(format!("device `{device_id}`")));
            }
        }
        if let Some(ctrl) = self.control_for(device_id) {
            ctrl.send_commit_text(text);
        }
        self.record_action(BridgeAction::TypeText {
            device_id: device_id.to_owned(),
            text: text.to_owned(),
        });
        Ok(ActionOutcome {
            ok: true,
            device_id: device_id.to_owned(),
            action: "typeText".to_owned(),
            message: format!("typed {} chars on `{device_id}`", text.chars().count()),
        })
    }

    fn press_key(&self, device_id: &str, keycode: i32) -> BridgeResult<ActionOutcome> {
        {
            let guard = self
                .devices
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if !guard.contains_key(device_id) {
                return Err(BridgeError::NotFound(format!("device `{device_id}`")));
            }
        }
        if let Some(ctrl) = self.control_for(device_id) {
            ctrl.send_key_tap(keycode);
        }
        self.record_action(BridgeAction::PressKey {
            device_id: device_id.to_owned(),
            keycode,
        });
        Ok(ActionOutcome {
            ok: true,
            device_id: device_id.to_owned(),
            action: "pressKey".to_owned(),
            message: format!("pressed keycode {keycode} on `{device_id}`"),
        })
    }

    fn launch_app(&self, device_id: &str, pkg: &str) -> BridgeResult<ActionOutcome> {
        let pkg = pkg.trim();
        if pkg.is_empty() {
            return Err(BridgeError::InvalidArgument(
                "package name cannot be empty".to_owned(),
            ));
        }
        {
            let mut guard = self
                .devices
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let entry = guard
                .get_mut(device_id)
                .ok_or_else(|| BridgeError::NotFound(format!("device `{device_id}`")))?;
            entry.screen_tree.package_name = pkg.to_owned();
        }
        if let Some(ctrl) = self.control_for(device_id) {
            ctrl.send_launch_package(pkg, None);
        }
        self.record_action(BridgeAction::LaunchApp {
            device_id: device_id.to_owned(),
            pkg: pkg.to_owned(),
        });
        Ok(ActionOutcome {
            ok: true,
            device_id: device_id.to_owned(),
            action: "launchApp".to_owned(),
            message: format!("launched `{pkg}` on `{device_id}`"),
        })
    }

    fn set_orientation(
        &self,
        device_id: &str,
        mode: OrientationMode,
    ) -> BridgeResult<ActionOutcome> {
        {
            let mut guard = self
                .devices
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let entry = guard
                .get_mut(device_id)
                .ok_or_else(|| BridgeError::NotFound(format!("device `{device_id}`")))?;
            let (w, h) = (entry.snapshot.width, entry.snapshot.height);
            match mode {
                OrientationMode::Landscape | OrientationMode::ReverseLandscape if w < h => {
                    entry.snapshot.width = h;
                    entry.snapshot.height = w;
                    entry.screen_tree.width = h;
                    entry.screen_tree.height = w;
                }
                OrientationMode::Portrait | OrientationMode::ReversePortrait if w > h => {
                    entry.snapshot.width = h;
                    entry.snapshot.height = w;
                    entry.screen_tree.width = h;
                    entry.screen_tree.height = w;
                }
                _ => {}
            }
        }
        if let Some(ctrl) = self.control_for(device_id) {
            ctrl.send_orientation(mode.wire_code(), true);
        }
        self.record_action(BridgeAction::SetOrientation {
            device_id: device_id.to_owned(),
            mode,
        });
        Ok(ActionOutcome {
            ok: true,
            device_id: device_id.to_owned(),
            action: "setOrientation".to_owned(),
            message: format!("set orientation to `{}` on `{device_id}`", mode.as_str()),
        })
    }

    fn set_clipboard(&self, device_id: &str, text: &str) -> BridgeResult<ActionOutcome> {
        {
            let mut guard = self
                .devices
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let entry = guard
                .get_mut(device_id)
                .ok_or_else(|| BridgeError::NotFound(format!("device `{device_id}`")))?;
            entry.clipboard = text.to_owned();
        }
        if let Some(ctrl) = self.control_for(device_id) {
            ctrl.send_set_clipboard(text);
        }
        self.record_action(BridgeAction::SetClipboard {
            device_id: device_id.to_owned(),
            text: text.to_owned(),
        });
        Ok(ActionOutcome {
            ok: true,
            device_id: device_id.to_owned(),
            action: "setClipboard".to_owned(),
            message: format!("updated clipboard ({} bytes) on `{device_id}`", text.len()),
        })
    }

    fn dismiss_notification(&self, device_id: &str, key: &str) -> BridgeResult<ActionOutcome> {
        let removed = {
            let mut guard = self
                .devices
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let entry = guard
                .get_mut(device_id)
                .ok_or_else(|| BridgeError::NotFound(format!("device `{device_id}`")))?;
            let before = entry.notifications.len();
            entry.notifications.retain(|n| n.notif_key != key);
            entry.notifications.len() < before
        };
        if let Some(ctrl) = self.control_for(device_id) {
            ctrl.send_dismiss_notif(key);
        }
        self.record_action(BridgeAction::DismissNotification {
            device_id: device_id.to_owned(),
            key: key.to_owned(),
        });
        Ok(ActionOutcome {
            ok: true,
            device_id: device_id.to_owned(),
            action: "dismissNotification".to_owned(),
            message: if removed {
                format!("dismissed notification `{key}` on `{device_id}`")
            } else {
                format!("dispatched dismiss for notification `{key}` on `{device_id}`")
            },
        })
    }
}

/// Pure-Rust RFC 4648 standard base64 encoder.
#[must_use]
pub fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(*chunk.get(1).unwrap_or(&0));
        let b2 = u32::from(*chunk.get(2).unwrap_or(&0));
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(char::from(TABLE[((triple >> 18) & 0x3F) as usize]));
        out.push(char::from(TABLE[((triple >> 12) & 0x3F) as usize]));
        if chunk.len() > 1 {
            out.push(char::from(TABLE[((triple >> 6) & 0x3F) as usize]));
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(char::from(TABLE[(triple & 0x3F) as usize]));
        } else {
            out.push('=');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn best_tap_point_avoids_overlapping_telegram_edittext() {
        let tree = SecureUiTree {
            device_id: "192.168.1.196:5555".to_owned(),
            package_name: "org.telegram.messenger".to_owned(),
            title: "Anna".to_owned(),
            secure_screen: false,
            keyguard_locked: false,
            width: 1080,
            height: 1924,
            seq: 1,
            nodes: vec![
                UiNodeInfo {
                    id: 9,
                    kind: "android.widget.EditText".to_owned(),
                    text: "Đúng zậy...".to_owned(),
                    hint: String::new(),
                    desc: String::new(),
                    res_id: String::new(),
                    focused: true,
                    clickable: true,
                    editable: true,
                    checked: false,
                    bounds: [151, 819, 939, 1150],
                },
                UiNodeInfo {
                    id: 12,
                    kind: "android.view.View".to_owned(),
                    text: String::new(),
                    hint: String::new(),
                    desc: "Send".to_owned(),
                    res_id: String::new(),
                    focused: false,
                    clickable: true,
                    editable: false,
                    checked: false,
                    bounds: [798, 1038, 1061, 1154],
                },
                // Contained child inside clickable container must not shift container center.
                UiNodeInfo {
                    id: 20,
                    kind: "android.widget.FrameLayout".to_owned(),
                    text: String::new(),
                    hint: String::new(),
                    desc: "Button Container".to_owned(),
                    res_id: String::new(),
                    focused: false,
                    clickable: true,
                    editable: false,
                    checked: false,
                    bounds: [100, 200, 500, 400],
                },
                UiNodeInfo {
                    id: 21,
                    kind: "android.widget.TextView".to_owned(),
                    text: "OK".to_owned(),
                    hint: String::new(),
                    desc: String::new(),
                    res_id: String::new(),
                    focused: false,
                    clickable: true,
                    editable: false,
                    checked: false,
                    bounds: [220, 260, 380, 340],
                },
            ],
        };

        // Naive center (929, 1096) would hit EditText (x <= 939); uncovered right strip [939,1038,1061,1154] centers at (1000, 1096).
        assert_eq!(tree.best_tap_point_for_node(12), Some((1000, 1096)));
        assert_eq!(tree.best_tap_point_for_node(9), Some((545, 984)));
        assert_eq!(tree.best_tap_point_for_node(20), Some((300, 300)));
    }

    #[test]
    fn cua_masking_diff_som_and_screenshot_metadata() {
        let mut tree = SecureUiTree {
            device_id: "pixel-demo-01".to_owned(),
            package_name: "com.example.login".to_owned(),
            title: "Login".to_owned(),
            secure_screen: false,
            keyguard_locked: false,
            width: 1080,
            height: 2000,
            seq: 1,
            nodes: vec![
                UiNodeInfo {
                    id: 1,
                    kind: "android.widget.EditText".to_owned(),
                    text: "SuperSecret!".to_owned(),
                    hint: "Password".to_owned(),
                    desc: String::new(),
                    res_id: "com.example.login:id/password".to_owned(),
                    focused: true,
                    clickable: true,
                    editable: true,
                    checked: false,
                    bounds: [108, 400, 972, 600],
                },
                UiNodeInfo {
                    id: 2,
                    kind: "android.widget.Button".to_owned(),
                    text: "Sign In".to_owned(),
                    hint: String::new(),
                    desc: String::new(),
                    res_id: String::new(),
                    focused: false,
                    clickable: true,
                    editable: false,
                    checked: false,
                    bounds: [270, 800, 810, 900],
                },
            ],
        };
        assert!(tree.nodes[0].is_sensitive());
        assert!(!tree.nodes[1].is_sensitive());
        assert_eq!(tree.nodes[0].normalized_bounds(1080, 2000), [100, 200, 800, 100]);

        let san = tree.sanitized_for_cua(true);
        assert_eq!(san.nodes[0].text, "[REDACTED_SECURE_FIELD]");
        let marks = san.derive_set_of_mark();
        assert_eq!(marks.len(), 2);
        assert_eq!(marks[0].mark_id, 1);
        assert_eq!(marks[0].node_id, 1);
        assert_eq!(marks[1].mark_id, 2);
        assert_eq!(marks[1].node_id, 2);

        let mut next = san.clone();
        next.seq = 2;
        next.nodes[1].text = "Continue".to_owned();
        let diff = compute_ui_tree_diff(Some(&san), &next);
        assert_eq!(diff.base_seq, 1);
        assert_eq!(diff.next_seq, 2);
        assert!(diff.added.is_empty());
        assert_eq!(diff.updated.len(), 1);
        assert_eq!(diff.updated[0].id, 2);
        assert!(diff.removed.is_empty());

        let shot = ScreenshotData::from_bytes(
            "pixel-demo-01",
            "image/png",
            1080,
            2000,
            b"png-bytes".to_vec(),
            false,
        );
        assert_eq!(shot.blake3_digest.len(), 64);
        let map = shot.to_graphql_map_with_marks(&marks);
        assert_eq!(map["cacheable"], serde_json::json!(false));
        assert_eq!(map["cacheControl"], serde_json::json!("no-store"));
        assert_eq!(map["coordSpaceMax"], serde_json::json!(1000));
        assert_eq!(map["marks"].as_array().unwrap().len(), 2);
        tree.nodes.clear();
    }
}
