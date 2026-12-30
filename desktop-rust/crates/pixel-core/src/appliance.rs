use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream, ToSocketAddrs};
use std::path::Path;
use std::time::Duration;

pub const DEFAULT_APPLIANCE_PORT: u16 = 5579;
pub const DEFAULT_HEADLESS_PORT: u16 = 5580;
pub const MAX_MEDIA_FILENAME_LEN: usize = 160;
const MAX_HTTP_RESPONSE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DevicePrivilegeTier {
    #[serde(rename = "HEADLESS_ROOT")]
    HeadlessRoot,
    #[serde(rename = "ADB_SHELL")]
    AdbShell,
    #[serde(rename = "DEVICE_OWNER_ZERO_ADB")]
    DeviceOwnerZeroAdb,
    #[serde(rename = "STANDARD_ZERO_ADB")]
    StandardZeroAdb,
}

impl DevicePrivilegeTier {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::HeadlessRoot => "HEADLESS_ROOT",
            Self::AdbShell => "ADB_SHELL",
            Self::DeviceOwnerZeroAdb => "DEVICE_OWNER_ZERO_ADB",
            Self::StandardZeroAdb => "STANDARD_ZERO_ADB",
        }
    }

    pub fn detect(has_root_daemon: bool, adb_enabled: bool, is_device_owner: bool) -> Self {
        if has_root_daemon {
            Self::HeadlessRoot
        } else if adb_enabled {
            Self::AdbShell
        } else if is_device_owner {
            Self::DeviceOwnerZeroAdb
        } else {
            Self::StandardZeroAdb
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_uppercase().as_str() {
            "HEADLESS_ROOT" => Self::HeadlessRoot,
            "ADB_SHELL" => Self::AdbShell,
            "DEVICE_OWNER_ZERO_ADB" => Self::DeviceOwnerZeroAdb,
            _ => Self::StandardZeroAdb,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PixelHardwareProfile {
    pub codename: String,
    pub marketing_name: String,
    pub generation: String,
    pub has_rear_fingerprint: bool,
    pub has_usb_c_dp_alt_mode: bool,
    pub supports_project_media_on_a10_to_13: bool,
    pub external_display_mode: String,
    pub bootloader_note: String,
    pub nfc_hardware_note: String,
    pub bms_battery_note: String,
}

pub fn known_pixel_profiles() -> Vec<PixelHardwareProfile> {
    let rows: &[(&str, &str, &str, bool, bool, bool, &str, &str, &str)] = &[
        // Nexus lineup
        ("hammerhead", "Nexus 5", "nexus", false, false, false, "Unlockable via fastboot oem unlock (no Titan M).", "Rear coil; place ferrite sheet between NFC coil and custom cell.", "Retain original BMS/NTC board; solder 1S high-capacity cell onto B+/B-."),
        ("shamu", "Nexus 6", "nexus", false, false, false, "Unlockable via fastboot oem unlock (no Titan M).", "Rear NFC coil attached to midframe/back cover.", "Retain original BMS/NTC board; supports parallel 21700 packs."),
        ("bullhead", "Nexus 5X", "nexus", true, false, true, "Unlockable; rear fingerprint survives OLED removal.", "Rear NFC coil near camera; mount outside 3D case away from metal cell.", "Retain original BMS/NTC; watch thermistor impedance."),
        ("angler", "Nexus 6P", "nexus", true, false, true, "Unlockable; rear fingerprint survives OLED removal.", "Top glass visor houses NFC window; keep 3D shell plastic over antenna.", "Retain original BMS/NTC; avoid metal over NFC window."),
        // Pixel 1..5a
        ("sailfish", "Pixel", "pixel-1", true, false, true, "Google/unlocked unlockable; Verizon locked.", "Top glass window NFC; ferrite spacer required above custom cell.", "Retain original BMS/NTC board for accurate fuel gauge."),
        ("marlin", "Pixel XL", "pixel-1", true, false, true, "Google/unlocked unlockable; Verizon locked.", "Top glass window NFC; keep plastic clearance in 3D case.", "Retain original BMS/NTC; fastboot oem off-mode-charge 0 supported."),
        ("walleye", "Pixel 2", "pixel-2", true, false, true, "Google/unlocked unlockable; carrier variants may lock OEM unlock.", "NFC coil on rear window; keep clear of metal battery wrap.", "Retain original BMS/NTC board."),
        ("taimen", "Pixel 2 XL", "pixel-2", true, false, true, "Google/unlocked unlockable; carrier variants may lock OEM unlock.", "NFC coil on rear window; mount ferrite sheet over custom cell.", "Retain original BMS/NTC board."),
        ("blueline", "Pixel 3", "pixel-3", true, false, true, "Titan M present; lock bootloader to keep Google Wallet Strong Integrity.", "Rear NFC coil around Qi pad; place against outer 3D shell.", "Retain original BMS/NTC; 2-cell parallel 1S works well with ferrite shield."),
        ("crosshatch", "Pixel 3 XL", "pixel-3", true, false, true, "Titan M present; rear fingerprint works without OLED; lock BL for Google Wallet.", "Rear NFC coil integrated with Qi sheet; place outside custom battery + ferrite.", "Retain original BMS/NTC board; ideal headless vlog/wallet reference device."),
        ("sargo", "Pixel 3a", "pixel-3a", true, false, true, "Titan M present; rear fingerprint works without OLED.", "NFC coil mounted on rear housing; keep outer plastic thin (<2mm).", "Retain original BMS/NTC board."),
        ("bonito", "Pixel 3a XL", "pixel-3a", true, false, true, "Titan M present; rear fingerprint works without OLED.", "NFC coil mounted on rear housing; add ferrite barrier over custom cell.", "Retain original BMS/NTC board."),
        ("flame", "Pixel 4", "pixel-4", false, false, true, "Titan M present; no rear fingerprint (Face/Soli only — use BT HID PIN).", "Rear NFC/Qi coil under glass; relocate outside battery pack with ferrite.", "Retain original BMS/NTC board."),
        ("coral", "Pixel 4 XL", "pixel-4", false, false, true, "Titan M present; no rear fingerprint (use BT HID PIN for Wallet).", "Rear NFC/Qi coil under glass; keep ferrite shield over custom cell.", "Retain original BMS/NTC board."),
        ("sunfish", "Pixel 4a", "pixel-4a", true, false, true, "Titan M present; rear fingerprint survives OLED removal.", "Rear NFC coil on midframe/shell; keep clear of metal.", "Retain original BMS/NTC board."),
        ("bramble", "Pixel 4a (5G)", "pixel-4a5g", true, false, true, "Titan M present; rear fingerprint survives OLED removal.", "Rear NFC coil on plastic back; thin 3D wall keeps POS tap fast.", "Retain original BMS/NTC board."),
        ("redfin", "Pixel 5", "pixel-5", true, false, true, "Titan M present; rear fingerprint survives OLED removal.", "Rear NFC/Qi coil through cutout in aluminum frame; mount on outer 3D case.", "Retain original BMS/NTC board."),
        ("barbet", "Pixel 5a (5G)", "pixel-5a", true, false, true, "Titan M present; rear fingerprint survives OLED removal.", "Rear NFC coil; avoid metal backplate covering antenna window.", "Retain original BMS/NTC board."),
        // Pixel 6..7a + Fold
        ("oriole", "Pixel 6", "pixel-6", false, false, true, "Titan M2; in-display FP lost without OLED — use BT HID PIN for Wallet.", "Rear NFC/Qi coil; relocate outside custom cell with ferrite sheet.", "Retain original BMS/NTC; supports KernelSU (GKI 5.10+) if unlocked."),
        ("raven", "Pixel 6 Pro", "pixel-6", false, false, true, "Titan M2; in-display FP lost without OLED — use BT HID PIN for Wallet.", "Rear NFC/Qi coil; relocate outside custom cell with ferrite sheet.", "Retain original BMS/NTC; supports KernelSU (GKI 5.10+) if unlocked."),
        ("bluejay", "Pixel 6a", "pixel-6a", false, false, true, "Titan M2; in-display FP lost without OLED — use BT HID PIN for Wallet.", "Rear NFC coil on back cover; keep ferrite sheet above cell.", "Retain original BMS/NTC; supports KernelSU (GKI 5.10+) if unlocked."),
        ("panther", "Pixel 7", "pixel-7", false, false, true, "Titan M2; in-display FP lost without OLED; A14+ single-use MediaProjection.", "Rear NFC/Qi coil; ferrite spacer required over custom battery.", "Retain original BMS/NTC; KernelSU supported when unlocked."),
        ("cheetah", "Pixel 7 Pro", "pixel-7", false, false, true, "Titan M2; in-display FP lost without OLED; A14+ single-use MediaProjection.", "Rear NFC/Qi coil; ferrite spacer required over custom battery.", "Retain original BMS/NTC; KernelSU supported when unlocked."),
        ("lynx", "Pixel 7a", "pixel-7a", false, false, true, "Titan M2; in-display FP lost without OLED; A14+ single-use MediaProjection.", "Rear NFC/Qi coil; ferrite spacer required over custom battery.", "Retain original BMS/NTC; KernelSU supported when unlocked."),
        ("felix", "Pixel Fold", "pixel-fold", false, false, true, "Titan M2; power-button FP survives OLED removal if flex stays intact!", "Rear NFC/Qi coil on non-screen half; keep ferrite sheet over custom cell.", "Retain BOTH original BMS/NTC boards (dual-cell chassis)."),
        // Pixel 8..10 (USB-C DP Alt Mode DeX!)
        ("shiba", "Pixel 8", "pixel-8", false, true, false, "Titan M2; A14+ native USB-C DP Alt Mode Desktop Mode (DeX-like).", "Rear NFC/Qi coil; keep outer 3D case plastic + ferrite over cell.", "Retain original BMS/NTC; USB-C HDMI capture dongle shows lockscreen without ADB."),
        ("husky", "Pixel 8 Pro", "pixel-8", false, true, false, "Titan M2; A14+ native USB-C DP Alt Mode Desktop Mode (DeX-like).", "Rear NFC/Qi coil; keep outer 3D case plastic + ferrite over cell.", "Retain original BMS/NTC; supports KernelSU + charge limit sysfs when rooted."),
        ("akita", "Pixel 8a", "pixel-8a", false, true, false, "Titan M2; USB-C DP Alt Mode enabled in Android 14 QPR3+/15+.", "Rear NFC/Qi coil; keep ferrite sheet between coil and custom battery.", "Retain original BMS/NTC; great low-cost DeX/vlog chassis."),
        ("tokay", "Pixel 9", "pixel-9", false, true, false, "Titan M2; native USB-C DP Alt Mode Desktop Mode + BT HID.", "Rear NFC/Qi coil; relocate outside custom cell with ferrite sheet.", "Retain original BMS/NTC; pair with USB-C hub for PD + HDMI."),
        ("caiman", "Pixel 9 Pro", "pixel-9", false, true, false, "Titan M2; native USB-C DP Alt Mode Desktop Mode + BT HID.", "Rear NFC/Qi coil; relocate outside custom cell with ferrite sheet.", "Retain original BMS/NTC; pair with USB-C hub for PD + HDMI."),
        ("komodo", "Pixel 9 Pro XL", "pixel-9", false, true, false, "Titan M2; native USB-C DP Alt Mode Desktop Mode + BT HID.", "Rear NFC/Qi coil; relocate outside custom cell with ferrite sheet.", "Retain original BMS/NTC; pair with USB-C hub for PD + HDMI."),
        ("comet", "Pixel 9 Pro Fold", "pixel-9-fold", false, true, false, "Titan M2; power-button FP + native USB-C DP Alt Mode Desktop Mode.", "Rear NFC/Qi coil; keep ferrite sheet between coil and custom cell.", "Retain original dual-cell BMS/NTC boards."),
        ("frankel", "Pixel 10", "pixel-10", false, true, false, "Titan M2; native USB-C DP Alt Mode Desktop Mode + BT HID.", "Rear Qi2/NFC coil; align magnet/ferrite clearance carefully in 3D case.", "Retain original BMS/NTC; pair with USB-C hub for PD + HDMI."),
        ("blazer", "Pixel 10 Pro", "pixel-10", false, true, false, "Titan M2; native USB-C DP Alt Mode Desktop Mode + BT HID.", "Rear Qi2/NFC coil; align magnet/ferrite clearance carefully in 3D case.", "Retain original BMS/NTC; pair with USB-C hub for PD + HDMI."),
        ("mustang", "Pixel 10 Pro XL", "pixel-10", false, true, false, "Titan M2; native USB-C DP Alt Mode Desktop Mode + BT HID.", "Rear Qi2/NFC coil; align magnet/ferrite clearance carefully in 3D case.", "Retain original BMS/NTC; pair with USB-C hub for PD + HDMI."),
        ("rango", "Pixel 10 Pro Fold", "pixel-10-fold", false, true, false, "Titan M2; power-button FP + native USB-C DP Alt Mode Desktop Mode.", "Rear Qi2/NFC coil; keep ferrite shield between coil and custom cell.", "Retain original dual-cell BMS/NTC boards."),
    ];
    rows.iter()
        .map(|&(code, name, gen, rear_fp, dp, proj, bl, nfc, bms)| PixelHardwareProfile {
            codename: code.to_string(),
            marketing_name: name.to_string(),
            generation: gen.to_string(),
            has_rear_fingerprint: rear_fp,
            has_usb_c_dp_alt_mode: dp,
            supports_project_media_on_a10_to_13: proj,
            external_display_mode: if dp {
                "usb_c_dp_dex".to_string()
            } else {
                "virtual_display_or_displaylink".to_string()
            },
            bootloader_note: bl.to_string(),
            nfc_hardware_note: nfc.to_string(),
            bms_battery_note: bms.to_string(),
        })
        .collect()
}

pub fn lookup_pixel_profile(raw_codename: &str) -> PixelHardwareProfile {
    let key = raw_codename.trim().to_ascii_lowercase();
    if let Some(found) = known_pixel_profiles().into_iter().find(|p| p.codename == key) {
        return found;
    }
    PixelHardwareProfile {
        codename: if key.is_empty() { "generic".to_string() } else { key.clone() },
        marketing_name: if key.is_empty() {
            "Android Device".to_string()
        } else {
            format!("Android ({key})")
        },
        generation: "generic".to_string(),
        has_rear_fingerprint: false,
        has_usb_c_dp_alt_mode: false,
        supports_project_media_on_a10_to_13: true,
        external_display_mode: "virtual_display_or_displaylink".to_string(),
        bootloader_note: "Check OEM unlock availability for root module; Zero-ADB Appliance works on all Android 8+.".to_string(),
        nfc_hardware_note: "If device has rear NFC, keep ferrite sheet between NFC coil and custom cell.".to_string(),
        bms_battery_note: "Retain original BMS/NTC protection circuit when replacing lithium cell.".to_string(),
    }
}

pub fn is_safe_media_filename(name: &str) -> bool {
    if name.is_empty() || name.len() > MAX_MEDIA_FILENAME_LEN {
        return false;
    }
    if name.starts_with('.') || name.contains("..") || name.contains('/') || name.contains('\\') {
        return false;
    }
    name.chars().all(|c| {
        c >= ' ' && c != '\x7f' && !matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|')
    })
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ApplianceHealth {
    pub ok: bool,
    pub version: String,
    pub privilege_tier: String,
    pub headless_root_daemon: bool,
    pub headless_port: u16,
    pub appliance_port: u16,
    pub adb_enabled: bool,
    pub device_owner: bool,
    pub accessibility_connected: bool,
    pub google_wallet_safe: bool,
    pub volume_trigger_enabled: bool,
    pub android_sdk: i32,
    pub model: String,
    pub battery_pct: i32,
    pub temp_c: f64,
    pub free_storage_mb: i64,
    pub recording: bool,
    pub active_lens: String,
    pub active_file: String,
    pub record_duration_ms: i64,
    pub torch: bool,
    pub zoom: f64,
    pub ev: i32,
    pub camera_permission: bool,
    pub audio_permission: bool,
    pub profile: Option<PixelHardwareProfile>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ApplianceFileEntry {
    pub name: String,
    pub size_bytes: u64,
    pub modified_ms: u64,
    pub content_type: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ApplianceActionResult {
    pub ok: bool,
    pub status_code: u16,
    pub body: serde_json::Value,
    pub raw: String,
}

#[derive(Clone)]
pub struct ApplianceClient {
    pub host: String,
    pub port: u16,
    pub token: String,
    pub timeout: Duration,
}

impl std::fmt::Debug for ApplianceClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApplianceClient")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("has_token", &!self.token.trim().is_empty())
            .finish()
    }
}

impl ApplianceClient {
    pub fn new(host: impl Into<String>, port: u16, token: impl Into<String>) -> Self {
        Self {
            host: host.into().trim().to_string(),
            port: if port == 0 { DEFAULT_APPLIANCE_PORT } else { port },
            token: token.into().trim().to_string(),
            timeout: Duration::from_secs(15),
        }
    }

    pub fn health(&self) -> Result<ApplianceHealth, String> {
        let (code, _, body) = self.http_request("GET", "/api/v1/health", None, false)?;
        let text = String::from_utf8_lossy(&body);
        if code != 200 {
            return Err(format!("HTTP {code}: {}", text.trim()));
        }
        serde_json::from_slice(&body).map_err(|e| format!("Invalid health JSON: {e}"))
    }

    pub fn camera_preview_jpeg(&self, lens: &str, max_width: u32) -> Result<Vec<u8>, String> {
        let path = format!("/api/v1/camera/preview.jpg?lens={}&w={}", encode_query(lens), max_width.clamp(320, 1920));
        let (code, _, body) = self.http_request("GET", &path, None, true)?;
        if code != 200 {
            return Err(format!("HTTP {code}: {}", String::from_utf8_lossy(&body).trim()));
        }
        Ok(body)
    }

    pub fn camera_photo(&self, lens: &str, torch: bool) -> Result<ApplianceActionResult, String> {
        let payload = serde_json::json!({ "lens": lens, "torch": torch }).to_string();
        self.json_post("/api/v1/camera/photo", &payload)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn camera_record_start(
        &self,
        lens: &str,
        width: u32,
        height: u32,
        fps: u32,
        bitrate_mbps: u32,
        audio: bool,
        ev: i32,
        zoom: f64,
        torch: bool,
    ) -> Result<ApplianceActionResult, String> {
        let payload = serde_json::json!({
            "lens": lens,
            "width": width,
            "height": height,
            "fps": fps,
            "bitrateMbps": bitrate_mbps,
            "audio": audio,
            "ev": ev,
            "zoom": zoom,
            "torch": torch,
        })
        .to_string();
        self.json_post("/api/v1/camera/record/start", &payload)
    }

    pub fn camera_record_stop(&self) -> Result<ApplianceActionResult, String> {
        self.json_post("/api/v1/camera/record/stop", "{}")
    }

    pub fn camera_config(
        &self,
        lens: &str,
        zoom: f64,
        ev: i32,
        torch: bool,
    ) -> Result<ApplianceActionResult, String> {
        let payload = serde_json::json!({
            "lens": lens,
            "zoom": zoom,
            "ev": ev,
            "torch": torch,
        })
        .to_string();
        self.json_post("/api/v1/camera/config", &payload)
    }

    pub fn list_files(&self) -> Result<Vec<ApplianceFileEntry>, String> {
        let (code, _, body) = self.http_request("GET", "/api/v1/files", None, true)?;
        let text = String::from_utf8_lossy(&body);
        if code != 200 {
            return Err(format!("HTTP {code}: {}", text.trim()));
        }
        let val: serde_json::Value =
            serde_json::from_slice(&body).map_err(|e| format!("Invalid files JSON: {e}"))?;
        let arr = val
            .get("files")
            .and_then(serde_json::Value::as_array)
            .cloned()
            .unwrap_or_default();
        Ok(arr
            .into_iter()
            .filter_map(|v| serde_json::from_value::<ApplianceFileEntry>(v).ok())
            .collect())
    }

    pub fn download_file(&self, name: &str, dest_dir: &Path) -> Result<std::path::PathBuf, String> {
        if !is_safe_media_filename(name) {
            return Err(format!("Unsafe media filename rejected: {name}"));
        }
        let path = format!("/api/v1/files/{}", encode_query(name));
        let (code, _, body) = self.http_request("GET", &path, None, true)?;
        if code != 200 {
            return Err(format!("HTTP {code}: {}", String::from_utf8_lossy(&body).trim()));
        }
        std::fs::create_dir_all(dest_dir)
            .map_err(|e| format!("Failed creating download dir {}: {e}", dest_dir.display()))?;
        let dest = dest_dir.join(name);
        let mut f = File::create(&dest).map_err(|e| format!("Failed creating {}: {e}", dest.display()))?;
        f.write_all(&body)
            .map_err(|e| format!("Failed writing {}: {e}", dest.display()))?;
        Ok(dest)
    }

    pub fn delete_file(&self, name: &str) -> Result<ApplianceActionResult, String> {
        if !is_safe_media_filename(name) {
            return Err(format!("Unsafe media filename rejected: {name}"));
        }
        let path = format!("/api/v1/files/{}", encode_query(name));
        let (code, _, body) = self.http_request("DELETE", &path, None, true)?;
        let raw = String::from_utf8_lossy(&body).to_string();
        let val = serde_json::from_str(&raw).unwrap_or(serde_json::Value::Null);
        Ok(ApplianceActionResult {
            ok: code == 200,
            status_code: code,
            body: val,
            raw,
        })
    }

    pub fn haptic(&self, pattern: &str) -> Result<ApplianceActionResult, String> {
        let payload = serde_json::json!({ "pattern": pattern }).to_string();
        self.json_post("/api/v1/system/haptic", &payload)
    }

    pub fn reboot(&self) -> Result<ApplianceActionResult, String> {
        self.json_post("/api/v1/system/reboot", "{}")
    }

    pub fn wifi_suggest(&self, ssid: &str, password: &str) -> Result<ApplianceActionResult, String> {
        let payload = serde_json::json!({ "ssid": ssid, "password": password }).to_string();
        self.json_post("/api/v1/system/wifi", &payload)
    }

    pub fn a11y_tree(&self) -> Result<ApplianceActionResult, String> {
        let (code, _, body) = self.http_request("GET", "/api/v1/a11y/tree", None, true)?;
        let raw = String::from_utf8_lossy(&body).to_string();
        let val = serde_json::from_str(&raw).unwrap_or(serde_json::Value::Null);
        Ok(ApplianceActionResult {
            ok: code == 200,
            status_code: code,
            body: val,
            raw,
        })
    }

    pub fn a11y_action(
        &self,
        action: &str,
        label: &str,
        keycode: i32,
    ) -> Result<ApplianceActionResult, String> {
        let payload = serde_json::json!({
            "action": action,
            "label": label,
            "keycode": keycode,
        })
        .to_string();
        self.json_post("/api/v1/a11y/action", &payload)
    }

    fn json_post(&self, path: &str, body: &str) -> Result<ApplianceActionResult, String> {
        let (code, _, resp) = self.http_request("POST", path, Some(body.as_bytes()), true)?;
        let raw = String::from_utf8_lossy(&resp).to_string();
        let val = serde_json::from_str(&raw).unwrap_or(serde_json::Value::Null);
        Ok(ApplianceActionResult {
            ok: code == 200 && val.get("ok").and_then(|v| v.as_bool()).unwrap_or(true),
            status_code: code,
            body: val,
            raw,
        })
    }

    fn http_request(
        &self,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
        with_auth: bool,
    ) -> Result<(u16, String, Vec<u8>), String> {
        if self.host.is_empty() {
            return Err("Appliance host is empty".to_string());
        }
        let target = format!("{}:{}", self.host, self.port);
        let addr: SocketAddr = target
            .to_socket_addrs()
            .map_err(|e| format!("Resolve {target} failed: {e}"))?
            .next()
            .ok_or_else(|| format!("No address for {target}"))?;
        let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(5))
            .map_err(|e| format!("Connect {target} failed: {e}"))?;
        let _ = stream.set_read_timeout(Some(self.timeout));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(8)));

        let body_bytes = body.unwrap_or(&[]);
        let mut req = format!(
            "{method} {path} HTTP/1.1\r\nHost: {target}\r\nConnection: close\r\nContent-Length: {}\r\n",
            body_bytes.len()
        );
        if with_auth && !self.token.is_empty() {
            req.push_str(&format!("Authorization: Bearer {}\r\n", self.token));
        }
        if !body_bytes.is_empty() {
            req.push_str("Content-Type: application/json; charset=utf-8\r\n");
        }
        req.push_str("\r\n");

        stream
            .write_all(req.as_bytes())
            .map_err(|e| format!("Write request headers failed: {e}"))?;
        if !body_bytes.is_empty() {
            stream
                .write_all(body_bytes)
                .map_err(|e| format!("Write request body failed: {e}"))?;
        }
        let _ = stream.flush();
        let _ = stream.shutdown(Shutdown::Write);

        let mut buf = Vec::with_capacity(4096);
        let mut tmp = [0u8; 8192];
        loop {
            match stream.read(&mut tmp) {
                Ok(0) => break,
                Ok(n) => {
                    if buf.len() + n > MAX_HTTP_RESPONSE_BYTES {
                        return Err("Appliance response exceeded 16 MiB limit".to_string());
                    }
                    buf.extend_from_slice(&tmp[..n]);
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock || e.kind() == io::ErrorKind::TimedOut => {
                    return Err("Timed out waiting for appliance HTTP response".to_string());
                }
                Err(e) => return Err(format!("Read appliance response failed: {e}")),
            }
        }

        let sep = buf
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .ok_or_else(|| "Malformed HTTP response from appliance".to_string())?;
        let hdr_text = String::from_utf8_lossy(&buf[..sep]).to_string();
        let status = hdr_text
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|c| c.parse::<u16>().ok())
            .unwrap_or(0);
        let resp_body = buf[sep + 4..].to_vec();
        Ok((status, hdr_text, resp_body))
    }
}

fn encode_query(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for b in raw.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeadlessProvisionReport {
    pub ok: bool,
    pub serial: String,
    pub codename: String,
    pub android_sdk: i32,
    pub bootloader_locked: Option<bool>,
    pub google_wallet_strong_integrity_likely: bool,
    pub adb_timeout_disabled: bool,
    pub write_secure_settings_granted: bool,
    pub project_media_granted: bool,
    pub desktop_mode_enabled: bool,
    pub profile: PixelHardwareProfile,
    pub steps: Vec<String>,
    pub fastboot_tip: String,
}

/// Applies documented one-time headless provisioning commands over an existing ADB connection
/// (Native Rust `AdbHostClient`/`AdbSession`):
/// - Disables 7-day ADB RSA expiry (`adb_allowed_connection_time 0`)
/// - Grants `WRITE_SECURE_SETTINGS` to Omni-Cute (`local.mike.pixel3controller`)
/// - Optionally grants `appops PROJECT_MEDIA allow` (effective on Android 10..13)
/// - Optionally enables external display Desktop Mode (`force_desktop_mode_on_external_displays`)
pub fn provision_device_over_adb<F>(
    serial: &str,
    grant_project_media: bool,
    enable_desktop_mode: bool,
    mut exec_shell: F,
) -> Result<HeadlessProvisionReport, String>
where
    F: FnMut(&str) -> Result<String, String>,
{
    let mut steps = Vec::new();
    let codename = exec_shell("getprop ro.product.device")
        .unwrap_or_default()
        .trim()
        .to_string();
    let sdk: i32 = exec_shell("getprop ro.build.version.sdk")
        .unwrap_or_default()
        .trim()
        .parse()
        .unwrap_or(0);
    let flash_locked_raw = exec_shell("getprop ro.boot.flash.locked")
        .unwrap_or_default()
        .trim()
        .to_string();
    let bootloader_locked = match flash_locked_raw.as_str() {
        "1" => Some(true),
        "0" => Some(false),
        _ => None,
    };
    let profile = lookup_pixel_profile(&codename);

    let r1 = exec_shell("settings put global adb_allowed_connection_time 0");
    let adb_timeout_disabled = r1.is_ok();
    steps.push(format!(
        "adb_allowed_connection_time=0: {}",
        if adb_timeout_disabled { "OK" } else { "FAILED" }
    ));

    let r2 = exec_shell(
        "pm grant local.mike.pixel3controller android.permission.WRITE_SECURE_SETTINGS",
    );
    let write_secure_settings_granted = r2.is_ok();
    steps.push(format!(
        "WRITE_SECURE_SETTINGS: {}",
        if write_secure_settings_granted { "OK" } else { "FAILED" }
    ));

    let mut project_media_granted = false;
    if grant_project_media {
        if sdk > 0 && sdk <= 33 {
            let r3 = exec_shell("appops set local.mike.pixel3controller PROJECT_MEDIA allow");
            project_media_granted = r3.is_ok();
            steps.push(format!(
                "PROJECT_MEDIA allow (SDK {sdk}): {}",
                if project_media_granted { "OK" } else { "FAILED" }
            ));
        } else {
            steps.push(format!(
                "PROJECT_MEDIA skipped (SDK {sdk} >= 34 enforces single-use MediaProjection; use Camera2 Appliance or USB-C DP Alt Mode / HDMI capture)"
            ));
        }
    }

    let mut desktop_mode_enabled = false;
    if enable_desktop_mode {
        let ra = exec_shell("settings put global enable_freeform_support 1");
        let rb = exec_shell("settings put global force_desktop_mode_on_external_displays 1");
        desktop_mode_enabled = ra.is_ok() && rb.is_ok();
        steps.push(format!(
            "Desktop Mode (external display): {}",
            if desktop_mode_enabled { "OK" } else { "FAILED" }
        ));
    }

    Ok(HeadlessProvisionReport {
        ok: adb_timeout_disabled && write_secure_settings_granted,
        serial: serial.to_string(),
        codename,
        android_sdk: sdk,
        bootloader_locked,
        google_wallet_strong_integrity_likely: bootloader_locked.unwrap_or(true),
        adb_timeout_disabled,
        write_secure_settings_granted,
        project_media_granted,
        desktop_mode_enabled,
        profile,
        steps,
        fastboot_tip: "Optional power-on on USB: `fastboot oem off-mode-charge 0` (when bootloader permits). Keep original BMS/NTC board and ferrite sheet under NFC coil.".to_string(),
    })
}

/// Returns `true` when `serial` targets a network ADB endpoint (`ip:port`, `[ipv6]:port`, or IP)
/// rather than a raw USB hardware serial such as `8B2Y0SWD9`.
pub fn is_network_adb_target(serial: &str) -> bool {
    let trimmed = serial.trim();
    if trimmed.is_empty() {
        return false;
    }
    trimmed.contains(':') || trimmed.parse::<std::net::IpAddr>().is_ok() || trimmed.contains('.')
}

/// Applies one-time headless provisioning commands preferring direct Native Rust ADB sessions
/// (TLS/plain TCP for network targets, hybrid UDS/host `:5037` for USB hardware serials).
pub fn provision_device_over_native_adb(
    serial: &str,
    grant_project_media: bool,
    enable_desktop_mode: bool,
) -> Result<HeadlessProvisionReport, String> {
    let target = serial.trim();
    if target.is_empty() {
        return Err("ADB serial/target is empty".to_string());
    }
    if is_network_adb_target(target) {
        let (ip, port) = crate::discovery::split_host_port(target, 5555);
        let session = crate::adb_usb::connect_wifi_preferred(
            &ip,
            port,
            Duration::from_secs(10),
            None,
        )?;
        provision_device_over_adb(target, grant_project_media, enable_desktop_mode, |cmd| {
            session
                .exec_shell(cmd, Duration::from_secs(6))
                .map_err(|e| e.to_string())
        })
    } else {
        let auth = crate::adb_filter::AdbSessionAuth::load_default_or_create().ok();
        let host_client = crate::adb_usb::AdbHostClient::with_uds_and_addr(
            crate::adb_filter::default_uds_socket_path(),
            crate::adb_usb::default_adb_host_addr(),
            target.to_string(),
            auth,
            false,
        );
        let rep = provision_device_over_adb(target, grant_project_media, enable_desktop_mode, |cmd| {
            host_client
                .exec_shell(cmd, Duration::from_secs(6))
                .map_err(|e| e.to_string())
        });
        host_client.close();
        rep
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn pixel_hardware_matrix_and_tiers() {
        let n5x = lookup_pixel_profile("bullhead");
        assert_eq!(n5x.marketing_name, "Nexus 5X");
        assert!(n5x.has_rear_fingerprint);
        assert!(!n5x.has_usb_c_dp_alt_mode);

        let p3xl = lookup_pixel_profile("crosshatch");
        assert_eq!(p3xl.marketing_name, "Pixel 3 XL");
        assert!(p3xl.has_rear_fingerprint);
        assert!(p3xl.supports_project_media_on_a10_to_13);

        let p8 = lookup_pixel_profile("shiba");
        assert_eq!(p8.marketing_name, "Pixel 8");
        assert!(p8.has_usb_c_dp_alt_mode);
        assert_eq!(p8.external_display_mode, "usb_c_dp_dex");

        let p10 = lookup_pixel_profile("frankel");
        assert_eq!(p10.marketing_name, "Pixel 10");
        assert!(p10.has_usb_c_dp_alt_mode);

        assert_eq!(
            DevicePrivilegeTier::detect(true, true, true),
            DevicePrivilegeTier::HeadlessRoot
        );
        assert_eq!(
            DevicePrivilegeTier::detect(false, true, true),
            DevicePrivilegeTier::AdbShell
        );
        assert_eq!(
            DevicePrivilegeTier::detect(false, false, true),
            DevicePrivilegeTier::DeviceOwnerZeroAdb
        );
        assert_eq!(
            DevicePrivilegeTier::detect(false, false, false),
            DevicePrivilegeTier::StandardZeroAdb
        );
    }

    #[test]
    fn safe_filename_validation() {
        assert!(is_safe_media_filename("VID_20261229_010000.mp4"));
        assert!(!is_safe_media_filename("../secret.txt"));
        assert!(!is_safe_media_filename("dir/file.mp4"));
        assert!(!is_safe_media_filename(".hidden"));
        assert!(!is_safe_media_filename(""));
    }

    #[test]
    fn appliance_client_loopback_http_round_trip() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock appliance");
        let port = listener.local_addr().unwrap().port();
        let expected = "secret-owner-tok-123";
        let handle = std::thread::spawn(move || {
            for _ in 0..4 {
                let (mut s, _) = listener.accept().unwrap();
                let _ = s.set_read_timeout(Some(Duration::from_secs(3)));
                let mut req = String::new();
                let _ = s.read_to_string(&mut req);
                let (code, body) = if req.starts_with("GET /api/v1/health ") {
                    (200, r#"{"ok":true,"version":"8.2.0","privilegeTier":"STANDARD_ZERO_ADB","model":"Pixel 3 XL","batteryPct":91}"#)
                } else if !req.contains(&format!("Authorization: Bearer {expected}")) {
                    (401, r#"{"ok":false,"error":"unauthorized"}"#)
                } else if req.starts_with("GET /api/v1/files ") {
                    (200, r#"{"ok":true,"files":[{"name":"VID_1.mp4","sizeBytes":1024,"modifiedMs":1,"contentType":"video/mp4"}]}"#)
                } else if req.starts_with("POST /api/v1/camera/photo ") {
                    (200, r#"{"ok":true,"name":"IMG_1.jpg","sizeBytes":2048}"#)
                } else {
                    (404, r#"{"ok":false,"error":"not found"}"#)
                };
                let resp = format!(
                    "HTTP/1.1 {code} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes());
                let _ = s.flush();
            }
        });

        let client = ApplianceClient::new("127.0.0.1", port, expected);
        let health = client.health().expect("health ok");
        assert!(health.ok);
        assert_eq!(health.privilege_tier, "STANDARD_ZERO_ADB");
        assert_eq!(health.battery_pct, 91);

        let files = client.list_files().expect("files ok");
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].name, "VID_1.mp4");

        let photo = client.camera_photo("back", false).expect("photo ok");
        assert!(photo.ok);
        assert_eq!(photo.body["name"], "IMG_1.jpg");

        let bad = ApplianceClient::new("127.0.0.1", port, "wrong-token");
        let err = bad.list_files().expect_err("wrong token must fail");
        assert!(err.contains("401"));

        handle.join().unwrap();
    }

    #[test]
    fn provision_device_over_adb_logic() {
        let mut cmds = Vec::new();
        let rep = provision_device_over_adb("8B2Y0SWD9", true, true, |cmd| {
            cmds.push(cmd.to_string());
            match cmd {
                "getprop ro.product.device" => Ok("crosshatch\n".to_string()),
                "getprop ro.build.version.sdk" => Ok("32\n".to_string()),
                "getprop ro.boot.flash.locked" => Ok("1\n".to_string()),
                _ => Ok(String::new()),
            }
        })
        .expect("provision report");
        assert!(rep.ok);
        assert_eq!(rep.profile.marketing_name, "Pixel 3 XL");
        assert!(rep.google_wallet_strong_integrity_likely);
        assert!(rep.project_media_granted);
        assert!(rep.desktop_mode_enabled);
        assert!(cmds.iter().any(|c| c.contains("adb_allowed_connection_time 0")));
        assert!(cmds.iter().any(|c| c.contains("PROJECT_MEDIA allow")));
    }

    #[test]
    fn network_adb_target_classification() {
        assert!(is_network_adb_target("192.168.1.196:39651"));
        assert!(is_network_adb_target("[::1]:5555"));
        assert!(is_network_adb_target("192.168.1.196"));
        assert!(!is_network_adb_target("8B2Y0SWD9"));
        assert!(!is_network_adb_target(""));
    }
}
