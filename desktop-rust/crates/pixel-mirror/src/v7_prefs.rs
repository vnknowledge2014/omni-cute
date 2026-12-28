use pixel_core::{
    CODEC_FEATURE_IDLE_ZERO_VRR, CODEC_FEATURE_INTRA_REFRESH, CODEC_FEATURE_LOW_LATENCY,
    CODEC_FEATURE_RS_FEC, CODEC_FEATURE_THERMAL_ABR, VIDEO_CODEC_AUTO, VIDEO_CODEC_AV1,
    VIDEO_CODEC_H264, VIDEO_CODEC_HEVC,
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Sidecar v7.0 preferences persisted in `prefs_v7.json` inside the pixel-mirror config folder.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct V7Prefs {
    pub video_codec_mode: u8,
    pub rs_fec_enabled: bool,
    pub vrr_idle_enabled: bool,
    pub intra_refresh_enabled: bool,
    pub thermal_cap_tenths_c: u16,
    pub virtual_display_pkg: String,
    pub virtual_camera_mode: u8,
    pub gamepad_enabled: bool,
    pub relay_target: String,
    pub cloud_relay_url: String,
    pub fleet_grid_cols: u8,
    pub gap_safety_profile: String,
    pub gap_http_enabled: bool,
    pub gap_http_addr: String,
    pub gap_ipc_path: String,
    pub gap_peer_uds_path: String,
    pub gap_lan_pqc: bool,
    pub gap_auto_start: bool,
    pub gap_s1_provider: String,
    pub gap_s1_endpoint: String,
    pub gap_s1_model: String,
    pub gap_s1_api_key_env: String,
    pub gap_s1_pqc_tls_mode: String,
    pub gap_s1_min_confidence: f64,
    pub gap_s1_max_len: usize,
    pub gap_llm_provider: String,
    pub gap_llm_endpoint: String,
    pub gap_llm_model: String,
    pub gap_llm_api_key_env: String,
    pub gap_browser_cua_enabled: bool,
    pub gap_browser_cdp_endpoint: String,
    pub gap_browser_allowed_hosts: String,
    pub gap_browser_webmcp_enabled: bool,
    pub gap_computer_cua_enabled: bool,
    pub gap_computer_isolation: String,
    pub gap_computer_allowed_apps: String,
    pub gap_cua_allow_screenshots: bool,
    pub gap_cua_set_of_mark: bool,
    pub gap_cua_max_actions: u32,
    pub tray_enabled: bool,
    pub adb_auto_start_uds: bool,
    pub appliance_host: String,
    pub appliance_port: u16,
}

impl Default for V7Prefs {
    fn default() -> Self {
        Self {
            video_codec_mode: VIDEO_CODEC_AUTO as u8,
            rs_fec_enabled: true,
            vrr_idle_enabled: true,
            intra_refresh_enabled: true,
            thermal_cap_tenths_c: 400,
            virtual_display_pkg: String::new(),
            virtual_camera_mode: 0,
            gamepad_enabled: false,
            relay_target: String::new(),
            cloud_relay_url: String::new(),
            fleet_grid_cols: 2,
            gap_safety_profile: "standard".to_string(),
            gap_http_enabled: false,
            gap_http_addr: "127.0.0.1:5577".to_string(),
            gap_ipc_path: default_gap_ipc_path(),
            gap_peer_uds_path: default_gap_peer_uds_path_str(),
            gap_lan_pqc: false,
            gap_auto_start: false,
            gap_s1_provider: "disabled".to_string(),
            gap_s1_endpoint: String::new(),
            gap_s1_model: String::new(),
            gap_s1_api_key_env: String::new(),
            gap_s1_pqc_tls_mode: "hybrid_preferred".to_string(),
            gap_s1_min_confidence: 0.0,
            gap_s1_max_len: 0,
            gap_llm_provider: "disabled".to_string(),
            gap_llm_endpoint: String::new(),
            gap_llm_model: String::new(),
            gap_llm_api_key_env: String::new(),
            gap_browser_cua_enabled: false,
            gap_browser_cdp_endpoint: "ws://127.0.0.1:9222/devtools/browser".to_string(),
            gap_browser_allowed_hosts: String::new(),
            gap_browser_webmcp_enabled: true,
            gap_computer_cua_enabled: false,
            gap_computer_isolation: "sandboxed".to_string(),
            gap_computer_allowed_apps: "Notes".to_string(),
            gap_cua_allow_screenshots: false,
            gap_cua_set_of_mark: false,
            gap_cua_max_actions: 100,
            tray_enabled: true,
            adb_auto_start_uds: true,
            appliance_host: String::new(),
            appliance_port: pixel_core::DEFAULT_APPLIANCE_PORT,
        }
    }
}

/// Optional direct API keys shared with macOS Swift in POSIX `0o600` `~/.config/omni-cute/gap_secrets.json`.
/// Never stored in `prefs_v7.json` or `Debug`-printed.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GapSecrets {
    pub llm_api_key: String,
    pub s1_api_key: String,
    pub cloud_relay_token: String,
    pub appliance_token: String,
}

impl std::fmt::Debug for GapSecrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GapSecrets")
            .field("has_llm_api_key", &!self.llm_api_key.trim().is_empty())
            .field("has_s1_api_key", &!self.s1_api_key.trim().is_empty())
            .field(
                "has_cloud_relay_token",
                &!self.cloud_relay_token.trim().is_empty(),
            )
            .field(
                "has_appliance_token",
                &!self.appliance_token.trim().is_empty(),
            )
            .finish()
    }
}

pub fn shared_omni_config_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("APPDATA")
            .or_else(|| {
                std::env::var_os("USERPROFILE")
                    .map(|p| PathBuf::from(p).join("AppData").join("Roaming").into())
            })
            .map(|p| PathBuf::from(p).join("omni-cute"))
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config").join("omni-cute"))
    }
}

impl GapSecrets {
    pub fn secrets_path() -> Option<PathBuf> {
        shared_omni_config_dir().map(|d| d.join("gap_secrets.json"))
    }

    pub fn load_default() -> Self {
        let Some(path) = Self::secrets_path() else {
            return Self::default();
        };
        Self::load_from_path(&path)
    }

    pub fn load_from_path(path: &std::path::Path) -> Self {
        let Ok(raw) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    pub fn save_default(&self) {
        let Some(path) = Self::secrets_path() else {
            return;
        };
        let _ = self.save_to_path(&path);
    }

    pub fn save_to_path(&self, path: &std::path::Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
            }
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        #[cfg(unix)]
        {
            use std::io::Write;
            use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(path)?;
            file.write_all(json.as_bytes())?;
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        }
        #[cfg(not(unix))]
        {
            std::fs::write(path, json)?;
        }
        Ok(())
    }
}

#[cfg(not(windows))]
fn is_tmp_dir_path(p: &std::path::Path) -> bool {
    p.starts_with("/tmp") || p.starts_with("/private/tmp")
}

#[cfg(not(windows))]
fn gap_state_dir_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for var in ["XDG_STATE_HOME", "XDG_RUNTIME_DIR"] {
        if let Some(val) = std::env::var_os(var) {
            let p = PathBuf::from(val);
            if !p.as_os_str().is_empty() && p.is_absolute() && !is_tmp_dir_path(&p) {
                out.push(p.join("omni-cute"));
            }
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        let p = PathBuf::from(home);
        if !p.as_os_str().is_empty() && p.is_absolute() && !is_tmp_dir_path(&p) {
            out.push(p.join(".config").join("omni-cute"));
        }
    }
    out
}

#[cfg(not(windows))]
fn ensure_private_gap_dir(dir: &std::path::Path) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;

    if dir.as_os_str().is_empty() || is_tmp_dir_path(dir) {
        return None;
    }
    match std::fs::symlink_metadata(dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return None;
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            std::fs::create_dir_all(dir).ok()?;
        }
        Err(_) => return None,
    }
    let canon = std::fs::canonicalize(dir).ok()?;
    if is_tmp_dir_path(&canon) {
        return None;
    }
    let cmeta = std::fs::symlink_metadata(&canon).ok()?;
    if cmeta.file_type().is_symlink() || !cmeta.is_dir() {
        return None;
    }
    std::fs::set_permissions(&canon, std::fs::Permissions::from_mode(0o700)).ok()?;
    let verified = std::fs::symlink_metadata(&canon).ok()?;
    if verified.permissions().mode() & 0o777 != 0o700 {
        return None;
    }
    Some(canon)
}

pub fn default_gap_ipc_path() -> String {
    #[cfg(windows)]
    {
        r"\\.\pipe\omni-cute-gap".to_string()
    }
    #[cfg(not(windows))]
    {
        let candidates = gap_state_dir_candidates();
        for dir in &candidates {
            if let Some(safe_dir) = ensure_private_gap_dir(dir) {
                return safe_dir.join("gap-agent.sock").to_string_lossy().into_owned();
            }
        }
        // Fallback only if standard state/home directories cannot be created (e.g. read-only FS)
        if let Some(dir) = candidates.into_iter().next() {
            return dir.join("gap-agent.sock").to_string_lossy().into_owned();
        }
        let tmp = std::env::temp_dir().join("omni-cute");
        if let Some(safe_dir) = ensure_private_gap_dir(&tmp) {
            return safe_dir.join("gap-agent.sock").to_string_lossy().into_owned();
        }
        ".omni-cute/gap-agent.sock".to_string()
    }
}

pub fn default_gap_peer_uds_path_str() -> String {
    #[cfg(unix)]
    {
        #[cfg(feature = "gap-agent")]
        if let Some(p) = pixel_gap::default_gap_peer_uds_path() {
            return p.to_string_lossy().into_owned();
        }
        std::env::var_os("HOME")
            .filter(|h| !h.is_empty())
            .map(|h| {
                PathBuf::from(h)
                    .join(".gap")
                    .join("run")
                    .join("omni-cute.sock")
                    .to_string_lossy()
                    .into_owned()
            })
            .unwrap_or_default()
    }
    #[cfg(not(unix))]
    {
        String::new()
    }
}

pub fn resolve_effective_gap_peer_uds_path(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return default_gap_peer_uds_path_str();
    }
    trimmed.to_string()
}

pub fn resolve_effective_gap_ipc_path(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "/tmp/omni-cute-gap.sock" {
        return default_gap_ipc_path();
    }
    #[cfg(not(windows))]
    {
        let p = std::path::Path::new(trimmed);
        if let Some(parent) = p.parent() {
            let candidates = gap_state_dir_candidates();
            if candidates.iter().any(|c| c == parent) || parent.ends_with("omni-cute") {
                if let Some(safe_dir) = ensure_private_gap_dir(parent) {
                    if let Some(fname) = p.file_name() {
                        return safe_dir.join(fname).to_string_lossy().into_owned();
                    }
                }
            }
        }
    }
    trimmed.to_string()
}

fn config_dir_path() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME").map(|h| {
            PathBuf::from(h)
                .join("Library")
                .join("Application Support")
                .join("pixel-mirror")
        })
    }
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("APPDATA")
            .or_else(|| {
                std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join("AppData").join("Roaming").into())
            })
            .map(|p| PathBuf::from(p).join("pixel-mirror"))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
            if !xdg.is_empty() {
                return Some(PathBuf::from(xdg).join("pixel-mirror"));
            }
        }
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config").join("pixel-mirror"))
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct SwiftDevicesFileOverlay {
    preferences: Option<SwiftDevicesPreferencesOverlay>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct SwiftDevicesPreferencesOverlay {
    gap_http_enabled: Option<bool>,
    gap_safety_profile: Option<String>,
    gap_s1_provider: Option<String>,
    gap_s1_endpoint: Option<String>,
    gap_s1_model: Option<String>,
    gap_s1_api_key_env: Option<String>,
    gap_llm_provider: Option<String>,
    gap_llm_endpoint: Option<String>,
    gap_llm_model: Option<String>,
    gap_llm_api_key_env: Option<String>,
    gap_browser_cua_enabled: Option<bool>,
    gap_browser_cdp_endpoint: Option<String>,
    gap_browser_allowed_hosts: Option<String>,
    gap_browser_webmcp_enabled: Option<bool>,
    gap_computer_cua_enabled: Option<bool>,
    gap_computer_isolation: Option<String>,
    gap_computer_allowed_apps: Option<String>,
    gap_cua_allow_screenshots: Option<bool>,
    gap_cua_set_of_mark: Option<bool>,
    gap_cua_max_actions: Option<u32>,
    appliance_host: Option<String>,
    appliance_port: Option<u16>,
}

impl SwiftDevicesPreferencesOverlay {
    fn has_enabled_ai_or_cua(&self) -> bool {
        let non_disabled = |s: &Option<String>| {
            s.as_deref()
                .map(str::trim)
                .is_some_and(|v| !v.is_empty() && !v.eq_ignore_ascii_case("disabled"))
        };
        non_disabled(&self.gap_llm_provider)
            || non_disabled(&self.gap_s1_provider)
            || self.gap_browser_cua_enabled == Some(true)
            || self.gap_computer_cua_enabled == Some(true)
            || self.gap_cua_allow_screenshots == Some(true)
    }

    fn apply_into(&self, dst: &mut V7Prefs) {
        if let Some(v) = self.gap_http_enabled {
            dst.gap_http_enabled = v;
        }
        if let Some(ref v) = self.appliance_host {
            let t = v.trim();
            if !t.is_empty() {
                dst.appliance_host = t.to_string();
            }
        }
        if let Some(v) = self.appliance_port {
            if v > 0 {
                dst.appliance_port = v;
            }
        }
        if let Some(ref v) = self.gap_safety_profile {
            let t = v.trim();
            if !t.is_empty() {
                dst.gap_safety_profile = t.to_string();
            }
        }
        if let Some(ref v) = self.gap_s1_provider {
            let t = v.trim();
            if !t.is_empty() {
                dst.gap_s1_provider = t.to_string();
            }
        }
        if let Some(ref v) = self.gap_s1_endpoint {
            dst.gap_s1_endpoint = v.trim().to_string();
        }
        if let Some(ref v) = self.gap_s1_model {
            dst.gap_s1_model = v.trim().to_string();
        }
        if let Some(ref v) = self.gap_s1_api_key_env {
            dst.gap_s1_api_key_env = v.trim().to_string();
        }
        if let Some(ref v) = self.gap_llm_provider {
            let t = v.trim();
            if !t.is_empty() {
                dst.gap_llm_provider = t.to_string();
            }
        }
        if let Some(ref v) = self.gap_llm_endpoint {
            dst.gap_llm_endpoint = v.trim().to_string();
        }
        if let Some(ref v) = self.gap_llm_model {
            dst.gap_llm_model = v.trim().to_string();
        }
        if let Some(ref v) = self.gap_llm_api_key_env {
            dst.gap_llm_api_key_env = v.trim().to_string();
        }
        if let Some(v) = self.gap_browser_cua_enabled {
            dst.gap_browser_cua_enabled = v;
        }
        if let Some(ref v) = self.gap_browser_cdp_endpoint {
            let t = v.trim();
            if !t.is_empty() {
                dst.gap_browser_cdp_endpoint = t.to_string();
            }
        }
        if let Some(ref v) = self.gap_browser_allowed_hosts {
            dst.gap_browser_allowed_hosts = v.trim().to_string();
        }
        if let Some(v) = self.gap_browser_webmcp_enabled {
            dst.gap_browser_webmcp_enabled = v;
        }
        if let Some(v) = self.gap_computer_cua_enabled {
            dst.gap_computer_cua_enabled = v;
        }
        if let Some(ref v) = self.gap_computer_isolation {
            let t = v.trim();
            if !t.is_empty() {
                dst.gap_computer_isolation = t.to_string();
            }
        }
        if let Some(ref v) = self.gap_computer_allowed_apps {
            let t = v.trim();
            if !t.is_empty() {
                dst.gap_computer_allowed_apps = t.to_string();
            }
        }
        if let Some(v) = self.gap_cua_allow_screenshots {
            dst.gap_cua_allow_screenshots = v;
        }
        if let Some(v) = self.gap_cua_set_of_mark {
            dst.gap_cua_set_of_mark = v;
        }
        if let Some(v) = self.gap_cua_max_actions {
            dst.gap_cua_max_actions = v.clamp(1, 10_000);
        }
    }
}

impl V7Prefs {
    pub fn prefs_path() -> Option<PathBuf> {
        config_dir_path().map(|d| d.join("prefs_v7.json"))
    }

    /// Path to macOS Swift's shared history/preferences store (`~/.config/pixel3-mirror/devices.json`).
    pub fn swift_history_prefs_path() -> Option<PathBuf> {
        #[cfg(not(windows))]
        {
            std::env::var_os("HOME")
                .filter(|h| !h.is_empty())
                .map(|h| {
                    PathBuf::from(h)
                        .join(".config")
                        .join("pixel3-mirror")
                        .join("devices.json")
                })
        }
        #[cfg(windows)]
        {
            None
        }
    }

    pub fn normalize_gap_ipc_path(&mut self) {
        self.gap_ipc_path = resolve_effective_gap_ipc_path(&self.gap_ipc_path);
    }

    pub fn load_default() -> Self {
        Self::load_from_paths(
            Self::prefs_path().as_deref(),
            Self::swift_history_prefs_path().as_deref(),
        )
    }

    pub fn load_from_paths(
        v7_path: Option<&std::path::Path>,
        swift_devices_path: Option<&std::path::Path>,
    ) -> Self {
        let mut prefs = Self::default();
        let mut v7_existed = false;
        let mut v7_mtime = None;
        if let Some(path) = v7_path {
            if let Ok(raw) = std::fs::read_to_string(path) {
                v7_existed = true;
                v7_mtime = std::fs::metadata(path).and_then(|m| m.modified()).ok();
                prefs = serde_json::from_str(&raw).unwrap_or_default();
            }
        }

        if let Some(sw_path) = swift_devices_path {
            if let Ok(sw_raw) = std::fs::read_to_string(sw_path) {
                if let Ok(parsed) = serde_json::from_str::<SwiftDevicesFileOverlay>(&sw_raw) {
                    if let Some(ref overlay) = parsed.preferences {
                        if overlay.has_enabled_ai_or_cua() {
                            let both_disabled = (prefs.gap_llm_provider.trim().is_empty()
                                || prefs.gap_llm_provider.eq_ignore_ascii_case("disabled"))
                                && (prefs.gap_s1_provider.trim().is_empty()
                                    || prefs.gap_s1_provider.eq_ignore_ascii_case("disabled"));
                            let sw_mtime =
                                std::fs::metadata(sw_path).and_then(|m| m.modified()).ok();
                            let swift_is_newer = match (sw_mtime, v7_mtime) {
                                (Some(sw_t), Some(v7_t)) => sw_t > v7_t,
                                (Some(_), None) => true,
                                _ => false,
                            };
                            if !v7_existed || both_disabled || swift_is_newer {
                                overlay.apply_into(&mut prefs);
                            }
                        }
                    }
                }
            }
        }

        prefs.normalize_gap_ipc_path();
        prefs
    }

    pub fn save_default(&self) {
        let Some(path) = Self::prefs_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(path, json);
        }
    }

    pub fn codec_arg(&self) -> &'static str {
        match self.video_codec_mode as i32 {
            VIDEO_CODEC_H264 => "h264",
            VIDEO_CODEC_HEVC => "hevc",
            VIDEO_CODEC_AV1 => "av1",
            _ => "auto",
        }
    }

    #[cfg(test)]
    pub fn codec_label(&self) -> &'static str {
        match self.video_codec_mode as i32 {
            VIDEO_CODEC_H264 => "H.264",
            VIDEO_CODEC_HEVC => "HEVC",
            VIDEO_CODEC_AV1 => "AV1",
            _ => "Auto HEVC",
        }
    }

    #[allow(dead_code)]
    pub fn thermal_label(&self) -> String {
        match self.thermal_cap_tenths_c {
            0 => "Off".to_string(),
            t => format!("{}C", t / 10),
        }
    }

    pub fn feature_mask(&self) -> u32 {
        let mut mask = CODEC_FEATURE_LOW_LATENCY;
        if self.intra_refresh_enabled {
            mask |= CODEC_FEATURE_INTRA_REFRESH;
        }
        if self.vrr_idle_enabled {
            mask |= CODEC_FEATURE_IDLE_ZERO_VRR;
        }
        if self.thermal_cap_tenths_c > 0 {
            mask |= CODEC_FEATURE_THERMAL_ABR;
        }
        if self.rs_fec_enabled {
            mask |= CODEC_FEATURE_RS_FEC;
        }
        mask
    }

    pub fn server_launch_args(&self) -> Vec<String> {
        vec![
            format!("codec={}", self.codec_arg()),
            format!("fec_mode={}", if self.rs_fec_enabled { "rs" } else { "xor" }),
            format!("vrr={}", if self.vrr_idle_enabled { 1 } else { 0 }),
            format!("intra_refresh={}", if self.intra_refresh_enabled { 1 } else { 0 }),
            format!("thermal_cap={}", self.thermal_cap_tenths_c),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v7_prefs_defaults_and_args() {
        let prefs = V7Prefs::default();
        assert_eq!(prefs.codec_arg(), "auto");
        assert_eq!(prefs.codec_label(), "Auto HEVC");
        assert_eq!(
            prefs.server_launch_args(),
            vec![
                "codec=auto",
                "fec_mode=rs",
                "vrr=1",
                "intra_refresh=1",
                "thermal_cap=400",
            ]
        );
        let mask = prefs.feature_mask();
        assert_ne!(mask & CODEC_FEATURE_RS_FEC, 0);
        assert_ne!(mask & CODEC_FEATURE_IDLE_ZERO_VRR, 0);
        assert_ne!(mask & CODEC_FEATURE_THERMAL_ABR, 0);

        let json = serde_json::to_string(&prefs).unwrap();
        let decoded: V7Prefs = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded.thermal_cap_tenths_c, 400);
        assert!(decoded.rs_fec_enabled);
    }

    #[test]
    fn default_gap_ipc_path_is_private_and_not_under_tmp() {
        let sock = default_gap_ipc_path();
        assert!(!sock.is_empty());
        #[cfg(not(windows))]
        {
            assert!(
                !sock.starts_with("/tmp/") && !sock.starts_with("/private/tmp/") && sock != "/tmp",
                "default GAP UDS path must not live under /tmp: {sock}"
            );
            assert!(
                sock.ends_with("/omni-cute/gap-agent.sock"),
                "unexpected default GAP socket filename: {sock}"
            );
            let parent = std::path::Path::new(&sock).parent().expect("socket parent dir");
            let meta = std::fs::symlink_metadata(parent).expect("parent dir metadata");
            assert!(!meta.file_type().is_symlink(), "parent dir must not be a symlink");
            assert!(meta.is_dir(), "parent must be a directory");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(
                    meta.permissions().mode() & 0o777,
                    0o700,
                    "parent dir must have 0700 permissions"
                );
            }
        }
    }

    #[test]
    fn legacy_tmp_gap_ipc_path_migrates_to_safe_default() {
        let mut legacy: V7Prefs =
            serde_json::from_str(r#"{"gap_ipc_path":"/tmp/omni-cute-gap.sock"}"#).unwrap();
        legacy.normalize_gap_ipc_path();
        assert_eq!(legacy.gap_ipc_path, default_gap_ipc_path());
        #[cfg(not(windows))]
        assert!(!legacy.gap_ipc_path.starts_with("/tmp/"));
        assert_eq!(resolve_effective_gap_ipc_path(""), default_gap_ipc_path());
    }

    #[test]
    fn gap_secrets_redacted_debug_and_round_trip() {
        let temp_dir = std::env::temp_dir().join(format!(
            "omni-cute-secrets-test-{}",
            std::process::id()
        ));
        let path = temp_dir.join("gap_secrets.json");
        let secrets = GapSecrets {
            llm_api_key: "sk-secret-llm-123".to_string(),
            s1_api_key: "sk-secret-s1-456".to_string(),
            cloud_relay_token: "relay-tok-789".to_string(),
            appliance_token: "ap-tok-000".to_string(),
        };
        let dbg = format!("{secrets:?}");
        assert!(dbg.contains("has_llm_api_key: true"));
        assert!(!dbg.contains("sk-secret-llm-123"));
        assert!(!dbg.contains("sk-secret-s1-456"));
        assert!(!dbg.contains("relay-tok-789"));
        assert!(!dbg.contains("ap-tok-000"));

        secrets.save_to_path(&path).expect("save secrets");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let meta = std::fs::metadata(&path).expect("secrets metadata");
            assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        }
        let loaded = GapSecrets::load_from_path(&path);
        assert_eq!(loaded, secrets);
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn v7_prefs_overlays_swift_ai_settings_appropriately() {
        let tmp = std::env::temp_dir().join(format!(
            "omni-cute-swift-sync-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let v7_path = tmp.join("prefs_v7.json");
        let sw_path = tmp.join("devices.json");
        let swift_json = r#"{
            "devices": [],
            "preferences": {
                "gapSafetyProfile": "AllowSecure",
                "gapLlmProvider": "ollama_local",
                "gapLlmEndpoint": "http://127.0.0.1:11434",
                "gapLlmModel": "gemma4:31b-cloud",
                "gapS1Provider": "ollama_local",
                "gapS1Endpoint": "http://127.0.0.1:11434",
                "gapS1Model": "laya:322m-multilingual-bf16",
                "gapBrowserCuaEnabled": true,
                "gapComputerCuaEnabled": true,
                "gapCuaAllowScreenshots": true,
                "gapCuaMaxActions": 100
            }
        }"#;
        std::fs::write(&sw_path, swift_json).unwrap();

        // Case 1: missing prefs_v7.json inherits Swift AI/CUA settings.
        let p1 = V7Prefs::load_from_paths(Some(&v7_path), Some(&sw_path));
        assert_eq!(p1.gap_llm_provider, "ollama_local");
        assert_eq!(p1.gap_llm_model, "gemma4:31b-cloud");
        assert_eq!(p1.gap_s1_provider, "ollama_local");
        assert_eq!(p1.gap_s1_model, "laya:322m-multilingual-bf16");
        assert!(p1.gap_browser_cua_enabled);
        assert!(p1.gap_computer_cua_enabled);
        assert_eq!(p1.gap_cua_max_actions, 100);

        // Case 2: prefs_v7.json exists with both LLM/S1 disabled -> still inherits Swift AI config.
        std::fs::write(
            &v7_path,
            r#"{"gap_llm_provider":"disabled","gap_s1_provider":"disabled","gap_cua_max_actions":50}"#,
        )
        .unwrap();
        let p2 = V7Prefs::load_from_paths(Some(&v7_path), Some(&sw_path));
        assert_eq!(p2.gap_llm_provider, "ollama_local");
        assert_eq!(p2.gap_s1_model, "laya:322m-multilingual-bf16");

        // Case 3: newer prefs_v7.json with explicit LLM config wins over older Swift devices.json.
        std::thread::sleep(std::time::Duration::from_millis(25));
        std::fs::write(
            &v7_path,
            r#"{"gap_llm_provider":"openai","gap_llm_model":"gpt-5.4","gap_s1_provider":"disabled"}"#,
        )
        .unwrap();
        let p3 = V7Prefs::load_from_paths(Some(&v7_path), Some(&sw_path));
        assert_eq!(p3.gap_llm_provider, "openai");
        assert_eq!(p3.gap_llm_model, "gpt-5.4");
        assert_eq!(p3.gap_s1_provider, "disabled");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn gap_http_enabled_defaults_false_and_swift_overlay_applies() {
        let def = V7Prefs::default();
        assert!(!def.gap_http_enabled, "HTTP :5577 must be opt-in (false) by default");

        let tmp = std::env::temp_dir().join(format!(
            "omni-cute-v7-http-overlay-{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&tmp);
        let v7_path = tmp.join("prefs_v7.json");
        let sw_path = tmp.join("devices.json");
        std::fs::write(
            &sw_path,
            r#"{"preferences":{"gapHttpEnabled":true,"gapLlmProvider":"ollama_local","gapLlmModel":"gemma4:31b-cloud"}}"#,
        )
        .unwrap();
        let loaded = V7Prefs::load_from_paths(Some(&v7_path), Some(&sw_path));
        assert!(loaded.gap_http_enabled);
        assert_eq!(loaded.gap_llm_provider, "ollama_local");
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
