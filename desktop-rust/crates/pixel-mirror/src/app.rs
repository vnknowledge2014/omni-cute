use crate::audio::{AudioPlayer, MicCapture};
use crate::decoder::{video_codec_label, GpuPreference, H264Decoder, PixelFormat};
use crate::fonts::{configure_vietnamese_fonts, font_semibold};
use crate::gamepad::GamepadState;
#[cfg(feature = "gap-agent")]
use crate::gap_host::GapHost;
use crate::gpu_video::GpuAdapterSummary;
use crate::icons::{self, ACCENT_BLUE, BG_CANVAS, BG_CARD, BG_WELL, BORDER_BTN, BORDER_SUBTLE};
use crate::macos_native;
use crate::notifications;
use crate::tray::{SystemTray, TrayAction, TrayDeviceEntry, TraySnapshot};
use crate::v7_prefs::{GapSecrets, V7Prefs};
use crate::{GuiLaunchArgs, EMBEDDED_SERVER_JAR};
use eframe::egui;
use pixel_core::adb::RemoteFile;
use pixel_core::adb_usb::{
    adb_host_connect, connect_wifi_preferred, detect_usb_direct_iface_ips,
    list_adb_host_wireless_devices, list_usb_devices, AdbByteStream, AdbHostClient, AdbSession,
    UsbAdbDevice,
};
use pixel_core::audio_proto::{
    AudioHeader, AudioListener, StreamAudioReceiver, UdpAudioReceiver,
};
use pixel_core::continuity::{
    ContinuityEvent, ContinuityPeer, NotificationPayload, PeerInfo, SecureUiSnapshot,
    CONTINUITY_DEFAULT_PORT,
};
use pixel_core::control::{
    parse_ipv4_be, AudioStatus, ControlClient, ControlListener, DeviceHealth, HapticEvent,
    TransportStats, AUDIO_FLAG_AUTO_CALL_DETECT, AUDIO_FLAG_KEEP_SYSTEM_ON_SOURCE,
    AUDIO_FLAG_MIC_UPLINK, AUDIO_FLAG_PREFER_BT_HFP, AUDIO_FLAG_PREFER_PCM, HAPTIC_OFF,
    ORIENT_FORCE_LANDSCAPE, ORIENT_FORCE_PORTRAIT, ORIENT_FORCE_REV_LANDSCAPE,
    ORIENT_FORCE_REV_PORTRAIT, ORIENT_INDEPENDENT_REMOTE,
};
use pixel_core::discovery::{
    discover_adb_pairing_mdns, discover_adb_tls_bonjour, discover_adb_tls_mdns,
    extract_serial_from_mdns, format_host_port, local_ipv4_for_target, probe_tcp_port,
    scan_local_subnet_5555, split_host_port, start_mdns_discovery, DeviceStore, MdnsHandle,
    SavedDevice, StreamPrefs,
};
use pixel_core::qr::{build_adb_qr_payload, generate_qr_matrix};
use pixel_core::lan_relay::{LanRelayServer, LAN_RELAY_DEFAULT_PORT};
use pixel_core::tunnel::RelayEndpoint;
use pixel_core::video::{
    StreamVideoReceiver, UdpVideoReceiver, VideoCodec, VideoListener, VideoTelemetry,
    DEFAULT_MULTICAST_AUDIO_PORT, DEFAULT_MULTICAST_GROUP, DEFAULT_MULTICAST_VIDEO_PORT,
};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::File;
use std::io::Cursor;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub fn encode_rgba_to_png(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    if width == 0 || height == 0 {
        return Err("Empty image dimensions".into());
    }
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| "Image size overflow".to_string())?;
    if rgba.len() != expected {
        return Err(format!(
            "RGBA buffer mismatch: expected {expected} bytes, got {}",
            rgba.len()
        ));
    }
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|e| format!("PNG write_header: {e}"))?;
        writer
            .write_image_data(rgba)
            .map_err(|e| format!("PNG write_image_data: {e}"))?;
    }
    Ok(out)
}

pub fn decode_png_to_rgba(png_bytes: &[u8]) -> Result<(Vec<u8>, u32, u32), String> {
    let mut decoder = png::Decoder::new(Cursor::new(png_bytes));
    decoder.set_transformations(
        png::Transformations::EXPAND | png::Transformations::STRIP_16 | png::Transformations::ALPHA,
    );
    let mut reader = decoder
        .read_info()
        .map_err(|e| format!("PNG read_info: {e}"))?;
    let buf_size = reader
        .output_buffer_size()
        .ok_or_else(|| "PNG buffer size overflow".to_string())?;
    if buf_size > 64 * 1024 * 1024 {
        return Err("PNG image exceeds 64MB decoded limit".into());
    }
    let mut buf = vec![0u8; buf_size];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|e| format!("PNG next_frame: {e}"))?;
    let src = &buf[..info.buffer_size()];
    let rgba = match info.color_type {
        png::ColorType::Rgba => src.to_vec(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity((src.len() / 3) * 4);
            for px in src.chunks_exact(3) {
                out.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
            out
        }
        png::ColorType::Grayscale => {
            let mut out = Vec::with_capacity(src.len() * 4);
            for &g in src {
                out.extend_from_slice(&[g, g, g, 255]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            let mut out = Vec::with_capacity(src.len() * 2);
            for px in src.chunks_exact(2) {
                out.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
            }
            out
        }
        other => return Err(format!("Unsupported PNG color type after transform: {other:?}")),
    };
    Ok((rgba, info.width, info.height))
}

fn hash_rgba(width: usize, height: usize, bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for v in (width as u64).to_le_bytes() {
        h ^= v as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    for v in (height as u64).to_le_bytes() {
        h ^= v as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

fn png_to_egui_texture(
    ctx: &egui::Context,
    tex_id: &str,
    png_bytes: &[u8],
) -> Option<egui::TextureHandle> {
    if png_bytes.is_empty() {
        return None;
    }
    let (rgba, w, h) = decode_png_to_rgba(png_bytes).ok()?;
    if w == 0 || h == 0 || w > 4096 || h > 4096 {
        return None;
    }
    let color_img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
    Some(ctx.load_texture(tex_id, color_img, egui::TextureOptions::LINEAR))
}

static BRIDGED_TLS_TARGETS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
static BRIDGED_TLS_COOLDOWN: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
const TLS_BRIDGE_COOLDOWN: Duration = Duration::from_secs(120);

fn can_attempt_tls_bridge_cooldown(
    map: &mut HashMap<String, Instant>,
    key: &str,
    now: Instant,
    cooldown: Duration,
) -> bool {
    if key.is_empty() {
        return false;
    }
    if let Some(last) = map.get(key) {
        if now.saturating_duration_since(*last) < cooldown {
            return false;
        }
    }
    if map.len() > 256 {
        map.retain(|_, ts| now.saturating_duration_since(*ts) < cooldown);
    }
    map.insert(key.to_string(), now);
    true
}

fn mark_tls_bridge_device_once(key: &str) -> bool {
    let map = BRIDGED_TLS_COOLDOWN.get_or_init(|| Mutex::new(HashMap::new()));
    let mut g = map.lock().unwrap();
    can_attempt_tls_bridge_cooldown(&mut g, key, Instant::now(), TLS_BRIDGE_COOLDOWN)
}

fn mark_tls_target_once(target: &str) -> bool {
    let set = BRIDGED_TLS_TARGETS.get_or_init(|| Mutex::new(HashSet::new()));
    let mut g = set.lock().unwrap();
    if g.len() > 256 {
        g.clear();
    }
    g.insert(target.to_string())
}

fn try_auto_bridge_tls(name_hint: &str, ip: &str, port: u16) -> bool {
    if ip.is_empty() || port == 0 {
        return false;
    }
    let lower_ip = ip.trim().to_ascii_lowercase();
    if lower_ip.starts_with("fe80:") || lower_ip.starts_with("[fe80:") {
        return false;
    }
    if !probe_tcp_port(ip, port, 300) {
        return false;
    }
    let target = format_host_port(ip, port);
    if !mark_tls_target_once(&target) {
        return false;
    }

    let store = DeviceStore::open_default();
    let mdns_serial = extract_serial_from_mdns(name_hint).unwrap_or_default();
    let friendly_hint = if !name_hint.is_empty() && !name_hint.starts_with("adb-") {
        name_hint.to_string()
    } else {
        String::new()
    };

    if port == 5555 {
        store.upsert_device_with_serial(&friendly_hint, ip, 5555, "", &mdns_serial);
        return true;
    }

    // 100% Native Pure-Rust TLS 1.3 `A_STLS` / TCP connect (ZERO external `adb` binary!)
    let Ok((crypto, _)) = pixel_core::adb_crypto::AdbCrypto::load_default_or_create() else {
        return false;
    };
    let Ok(client) = pixel_core::adb::AdbTcpClient::connect_tls_or_plain(
        ip,
        port,
        &crypto,
        Duration::from_secs(4),
        None,
    ) else {
        return false;
    };
    let serial = client
        .exec_shell("getprop ro.serialno", Duration::from_secs(2))
        .unwrap_or_default()
        .trim()
        .to_string();
    let serial = if serial.is_empty() { mdns_serial } else { serial };
    let model = client
        .exec_shell("getprop ro.product.model", Duration::from_secs(2))
        .unwrap_or_default()
        .trim()
        .to_string();
    let model = if model.is_empty() { friendly_hint } else { model };
    let release = client
        .exec_shell("getprop ro.build.version.release", Duration::from_secs(2))
        .unwrap_or_default()
        .trim()
        .to_string();
    let wlan_ip = client
        .exec_shell(
            "ip -f inet addr show wlan0 2>/dev/null | awk '/inet / {sub(/\\/.*/, \"\", $2); print $2; exit}'",
            Duration::from_secs(2),
        )
        .unwrap_or_default()
        .trim()
        .to_string();

    if !wlan_ip.is_empty() && probe_tcp_port(&wlan_ip, 5555, 250) {
        store.upsert_device_with_serial(&model, &wlan_ip, 5555, &release, &serial);
        client.close();
        return true;
    }
    if !ip.contains(':') && probe_tcp_port(ip, 5555, 250) {
        store.upsert_device_with_serial(&model, ip, 5555, &release, &serial);
        client.close();
        return true;
    }
    let cooldown_key = if !serial.is_empty() {
        serial.as_str()
    } else {
        ip
    };
    if mark_tls_bridge_device_once(cooldown_key) && client.enable_tcpip_5555().is_ok() {
        std::thread::sleep(Duration::from_millis(1300));
        let chosen = if !wlan_ip.is_empty() && probe_tcp_port(&wlan_ip, 5555, 400) {
            Some(wlan_ip.as_str())
        } else if !ip.contains(':') && probe_tcp_port(ip, 5555, 400) {
            Some(ip)
        } else {
            None
        };
        if let Some(host5555) = chosen {
            store.upsert_device_with_serial(&model, host5555, 5555, &release, &serial);
            client.close();
            return true;
        }
    }
    client.close();
    if !ip.contains(':') || (!serial.is_empty() && !model.is_empty() && !model.starts_with("Android (")) {
        store.upsert_device_with_serial(&model, ip, port, &release, &serial);
    }
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ConnectionMode {
    Usb,
    WifiSmooth,
    WifiFull,
}

impl ConnectionMode {
    pub(crate) fn from_pref(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "usb" => Self::Usb,
            "tcp" | "tcp_reliable" | "scrcpy" | "full" => Self::WifiFull,
            _ => Self::WifiSmooth,
        }
    }

    pub(crate) fn as_pref(self) -> &'static str {
        match self {
            Self::Usb => "usb",
            Self::WifiSmooth => "udp",
            Self::WifiFull => "tcp",
        }
    }

    pub(crate) fn label_vi(self) -> &'static str {
        match self {
            Self::Usb => "Có dây (USB)",
            Self::WifiSmooth => "Wi-Fi Mượt",
            Self::WifiFull => "Wi-Fi Đầy đủ",
        }
    }

    pub(crate) fn desc_vi(self) -> &'static str {
        match self {
            Self::Usb => "Cắm cáp USB-C (Native LMAX 28 Mbps 2K) — độ trễ ≈ 0, âm thanh PCM 3 chế độ & xoay độc lập.",
            Self::WifiSmooth => "Không dây Omni-Cute v8.0 (Native Rust ADB + HEVC + Cauchy RS-FEC + VRR + Thermal ABR + Gamepad + Multicast 1→N) — tự ẩn thanh trên, kéo thả 2 chiều.",
            Self::WifiFull => "Không dây sắc nét (Native TCP 16 Mbps) — video không mất gói, âm thanh 3 chế độ & xoay độc lập.",
        }
    }
}

#[derive(Clone)]
pub(crate) struct UnifiedDevice {
    pub(crate) id: String,
    pub(crate) serial: String,
    pub(crate) name: String,
    pub(crate) ip: String,
    pub(crate) port: u16,
    pub(crate) android_version: String,
    pub(crate) last_seen_ms: u128,
    pub(crate) wifi_online: bool,
    pub(crate) is_saved: bool,
    pub(crate) usb: Option<UsbAdbDevice>,
}

impl UnifiedDevice {
    pub(crate) fn as_saved(&self) -> SavedDevice {
        SavedDevice {
            id: self.id.clone(),
            name: self.name.clone(),
            ip: self.ip.clone(),
            port: self.port,
            serial: self.serial.clone(),
            android_version: self.android_version.clone(),
            last_seen_ms: self.last_seen_ms,
            online: self.wifi_online,
        }
    }
}

pub(crate) fn format_relative_time_vi(last_seen_ms: u128) -> String {
    if last_seen_ms == 0 {
        return String::new();
    }
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    if now_ms <= last_seen_ms {
        return "Vừa xong".into();
    }
    let secs = (now_ms - last_seen_ms) / 1000;
    if secs < 60 {
        "Vừa xong".into()
    } else if secs < 3600 {
        format!("{} phút trước", secs / 60)
    } else if secs < 86400 {
        format!("{} giờ trước", secs / 3600)
    } else {
        format!("{} ngày trước", secs / 86400)
    }
}

#[allow(dead_code)]
pub(crate) fn ascii_key_to_android(key: egui::Key) -> Option<i32> {
    use egui::Key::*;
    let code = match key {
        Space => 62,
        Enter => 66,
        Backspace => 67,
        Delete => 112,
        Tab => 61,
        Escape => 4,
        Home => 122,
        End => 123,
        PageUp => 92,
        PageDown => 93,
        ArrowUp => 19,
        ArrowDown => 20,
        ArrowLeft => 21,
        ArrowRight => 22,
        A => 29, B => 30, C => 31, D => 32, E => 33, F => 34, G => 35,
        H => 36, I => 37, J => 38, K => 39, L => 40, M => 41, N => 42,
        O => 43, P => 44, Q => 45, R => 46, S => 47, T => 48, U => 49,
        V => 50, W => 51, X => 52, Y => 53, Z => 54,
        Num0 => 7, Num1 => 8, Num2 => 9, Num3 => 10, Num4 => 11,
        Num5 => 12, Num6 => 13, Num7 => 14, Num8 => 15, Num9 => 16,
        Minus => 69, Plus => 70, Comma => 55, Period => 56, Slash => 76,
        Semicolon => 74, Backslash => 73,
        _ => return None,
    };
    Some(code)
}

fn mdns_service_name_matches(found: &str, expected: &str) -> bool {
    let a = found.trim().trim_end_matches('.').to_ascii_lowercase();
    let b = expected.trim().trim_end_matches('.').to_ascii_lowercase();
    !a.is_empty() && !b.is_empty() && (a == b || a.starts_with(&format!("{b}.")))
}

fn run_adb_pair_native_with_timeout(
    addr: &str,
    pass: &str,
    timeout: Duration,
) -> (bool, String) {
    let secret = zeroize::Zeroizing::new(pass.trim().to_string());
    let (crypto, _) = match pixel_core::adb_crypto::AdbCrypto::load_default_or_create() {
        Ok(v) => v,
        Err(e) => {
            let safe = pixel_core::scrub_secret_text(&e, secret.as_str());
            drop(secret);
            return (false, format!("ADB key init failed: {safe}"));
        }
    };
    let res = pixel_core::adb_pair::adb_pair_native(addr, secret.as_str(), &crypto, timeout)
        .map_err(|e| pixel_core::scrub_secret_text(&e, secret.as_str()));
    drop(secret);
    match res {
        Ok(paired) => (
            true,
            format!("Paired {} [guid={}]", paired.peer_addr, paired.device_guid),
        ),
        Err(e) => (false, e),
    }
}

fn complete_qr_connect_and_record(
    paired_ip: &str,
    sid: u64,
    events: &Arc<Mutex<VecDeque<UiEvent>>>,
    ctx: Option<&egui::Context>,
) {
    events.lock().unwrap().push_back(UiEvent::QrPairStatus {
        session_id: sid,
        busy: true,
        ok: false,
        msg: "Ghép nối thành công! Đang kết nối TLS 1.3 ADB...".into(),
        auto_close: false,
    });
    if let Some(c) = ctx {
        c.request_repaint();
    }

    let mut connect_target = String::new();
    let connect_hints: Vec<String> = if paired_ip.is_empty() {
        Vec::new()
    } else {
        vec![paired_ip.to_string()]
    };
    for _ in 0..8 {
        let mut fallback_target = String::new();
        for (_, bip, bport) in discover_adb_tls_mdns(&connect_hints) {
            let formatted = format_host_port(&bip, bport);
            if paired_ip.is_empty() || bip == paired_ip {
                connect_target = formatted;
                break;
            } else if fallback_target.is_empty() {
                fallback_target = formatted;
            }
        }
        if connect_target.is_empty() && !fallback_target.is_empty() {
            connect_target = fallback_target;
        }
        if !connect_target.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(350));
    }

    if connect_target.is_empty() && !paired_ip.is_empty() && probe_tcp_port(paired_ip, 5555, 350) {
        connect_target = format_host_port(paired_ip, 5555);
    }

    let (ip, port) = if connect_target.is_empty() {
        (paired_ip.to_string(), 5555)
    } else {
        split_host_port(&connect_target, 5555)
    };

    if !ip.is_empty() {
        let native_conn = pixel_core::adb_crypto::AdbCrypto::load_default_or_create()
            .ok()
            .and_then(|(crypto, _)| {
                pixel_core::adb::AdbTcpClient::connect_tls_or_plain(
                    &ip,
                    port,
                    &crypto,
                    Duration::from_secs(6),
                    None,
                )
                .ok()
            });
        if let Some(cli) = native_conn {
            let model = cli
                .exec_shell("getprop ro.product.model", Duration::from_secs(2))
                .unwrap_or_default()
                .trim()
                .to_string();
            let serial = cli
                .exec_shell("getprop ro.serialno", Duration::from_secs(2))
                .unwrap_or_default()
                .trim()
                .to_string();
            let rel = cli
                .exec_shell("getprop ro.build.version.release", Duration::from_secs(2))
                .unwrap_or_default()
                .trim()
                .to_string();
            let mut final_port = port;
            if port != 5555
                && !probe_tcp_port(&ip, 5555, 250)
                && cli.enable_tcpip_5555().is_ok()
            {
                std::thread::sleep(Duration::from_millis(1400));
                if probe_tcp_port(&ip, 5555, 600) {
                    final_port = 5555;
                }
            }
            cli.close();
            DeviceStore::open_default().upsert_device_with_serial(&model, &ip, final_port, &rel, &serial);
        } else {
            DeviceStore::open_default().upsert_device("", &ip, port, "");
        }
    }

    events.lock().unwrap().push_back(UiEvent::QrPairStatus {
        session_id: sid,
        busy: false,
        ok: true,
        msg: "Ghép nối thành công (Native Rust TLS 1.3)! Đã lưu thiết bị.".into(),
        auto_close: true,
    });
    if let Some(c) = ctx {
        c.request_repaint();
    }
}

pub(crate) enum LaunchTarget {
    Usb(UsbAdbDevice),
    Wifi {
        device: SavedDevice,
        reliable_tcp: bool,
    },
}

pub(crate) enum VideoRxHandle {
    Udp(UdpVideoReceiver),
    Stream(StreamVideoReceiver),
}

impl VideoRxHandle {
    pub(crate) fn stop(&self) {
        match self {
            Self::Udp(r) => r.stop(),
            Self::Stream(r) => r.stop(),
        }
    }
}

#[derive(Clone)]
pub(crate) enum AudioRxHandle {
    Udp(Arc<UdpAudioReceiver>),
    Stream(Arc<StreamAudioReceiver>),
}

impl AudioRxHandle {
    pub(crate) fn send_uplink(
        &self,
        seq: u32,
        pts_ms: u32,
        pcm_i16: &[i16],
        sample_rate: u32,
        channels: u8,
        use_adpcm: bool,
    ) {
        match self {
            Self::Udp(r) => {
                let _ = r.send_uplink(seq, pts_ms, pcm_i16, sample_rate, channels, use_adpcm);
            }
            Self::Stream(r) => {
                let _ = r.send_uplink(seq, pts_ms, pcm_i16, sample_rate, channels, use_adpcm);
            }
        }
    }

    pub(crate) fn stop(&self) {
        match self {
            Self::Udp(r) => r.stop(),
            Self::Stream(r) => r.stop(),
        }
    }
}

pub(crate) enum UiEvent {
    Status(String),
    SessionConnected {
        connect_gen: u64,
        adb: AdbSession,
        ctrl: Arc<ControlClient>,
        video_rx: Option<VideoRxHandle>,
        audio_rx: Option<AudioRxHandle>,
        shell_stream: AdbByteStream,
        model: String,
        release: String,
    },
    SessionError {
        connect_gen: u64,
        msg: String,
    },
    QrPairStatus {
        session_id: u64,
        busy: bool,
        ok: bool,
        msg: String,
        auto_close: bool,
    },
    AwdlStatus(bool),
    Telemetry(VideoTelemetry),
    TransportStatsUpdated(TransportStats),
    RttUpdated { rtt_ms: u16, manual_seq: Option<i32> },
    AudioStatusUpdated(AudioStatus),
    SourceRotationUpdated(u8),
    DeviceHealthUpdated(DeviceHealth),
    HapticTriggered(HapticEvent),
    NotifReplyResult { notif_key: String, ok: bool, msg: String },
    SecureUiUpdated { from_ip: String, snapshot: SecureUiSnapshot },
    VmFiles { dir: String, files: Vec<RemoteFile> },
    VmApps(Vec<String>),
    RemoteClipboard(String),
    ContinuityPeers(Vec<PeerInfo>),
    ContinuityClipboard { from: String, text: String },
    ContinuityImageClipboard {
        from: String,
        width: u32,
        height: u32,
        png_bytes: Vec<u8>,
    },
    ContinuityFileSaved { from: String, path: PathBuf, size: u64 },
    ContinuityUrlHandoff {
        from: String,
        url: String,
        title: String,
        auto_open: bool,
    },
    ContinuityNotifPosted(NotificationPayload),
    ContinuityNotifRemoved { notif_key: String },
    DevicesRefreshed(Vec<SavedDevice>, Vec<UsbAdbDevice>, String),
    UsbDirectIps(Vec<String>),
    GapScreenshotReady { device_id: String, width: i32, height: i32, png_bytes: Vec<u8> },
    ApplianceHealth(Result<pixel_core::ApplianceHealth, String>),
    AppliancePreview(Result<Vec<u8>, String>),
    ApplianceFiles(Result<Vec<pixel_core::ApplianceFileEntry>, String>),
    ApplianceLog(String),
    ScrcpyExited { label: String, err: Option<String> },
}

pub(crate) struct MirroredNotif {
    pub(crate) payload: NotificationPayload,
    pub(crate) received_at: Instant,
    pub(crate) icon_tex: Option<egui::TextureHandle>,
    pub(crate) reply_draft: String,
    pub(crate) reply_open: bool,
    pub(crate) banner_dismissed: bool,
}

pub(crate) enum OmniDropKind {
    File {
        path: PathBuf,
        size: u64,
        thumb: Option<egui::TextureHandle>,
    },
    ImageClip {
        width: u32,
        height: u32,
        png_bytes: Vec<u8>,
        saved_path: Option<PathBuf>,
        thumb: Option<egui::TextureHandle>,
    },
    Url {
        url: String,
        title: String,
    },
}

pub(crate) struct OmniDropCard {
    pub(crate) id: u64,
    pub(crate) from_name: String,
    pub(crate) received_at: Instant,
    pub(crate) kind: OmniDropKind,
}

#[derive(Default)]
pub(crate) struct PingTracker {
    pub(crate) pending: VecDeque<(i32, Instant, bool)>,
}

impl PingTracker {
    pub(crate) fn record(&mut self, seq: i32, is_manual: bool) {
        if self.pending.len() >= 32 {
            self.pending.pop_front();
        }
        self.pending.push_back((seq, Instant::now(), is_manual));
    }

    pub(crate) fn complete(&mut self, seq: i32) -> Option<(u16, bool)> {
        let pos = self.pending.iter().position(|(s, _, _)| *s == seq)?;
        let (_, sent_at, is_manual) = self.pending.remove(pos)?;
        let rtt = sent_at.elapsed().as_millis().clamp(0, 65535) as u16;
        Some((rtt, is_manual))
    }
}

pub(crate) struct ActiveMirror {
    pub(crate) connect_gen: u64,
    pub(crate) device: SavedDevice,
    pub(crate) mode: ConnectionMode,
    pub(crate) watch_only_multicast: bool,
    pub(crate) prefer_pcm: bool,
    pub(crate) status: String,
    pub(crate) connected: bool,
    pub(crate) adb: Option<AdbSession>,
    pub(crate) ctrl: Option<Arc<ControlClient>>,
    pub(crate) video_rx: Option<VideoRxHandle>,
    pub(crate) audio_rx: Option<AudioRxHandle>,
    pub(crate) video_listener: Option<Arc<dyn VideoListener>>,
    pub(crate) audio_listener: Option<Arc<dyn AudioListener>>,
    pub(crate) unicast_vid_port: u16,
    pub(crate) unicast_aud_port: u16,
    pub(crate) multicast_active_local: bool,
    pub(crate) audio_player_slot: Arc<Mutex<Option<Arc<AudioPlayer>>>>,
    pub(crate) mic_capture: Option<MicCapture>,
    pub(crate) shell_stream: Option<AdbByteStream>,
    pub(crate) decoder: Arc<H264Decoder>,
    pub(crate) video_w: i32,
    pub(crate) video_h: i32,
    pub(crate) source_rotation: u8,
    pub(crate) telemetry: VideoTelemetry,
    pub(crate) transport_stats: TransportStats,
    pub(crate) audio_status: AudioStatus,
    pub(crate) device_health: Option<DeviceHealth>,
    pub(crate) last_haptic: Option<(HapticEvent, Instant)>,
    pub(crate) last_haptic_trigger: Instant,
    pub(crate) secure_ui: Option<SecureUiSnapshot>,
    pub(crate) secure_ui_pinned: bool,
    pub(crate) secure_ui_dismissed: bool,
    pub(crate) last_health_sensitive: bool,
    pub(crate) secure_secret_draft: String,
    pub(crate) secure_target_node: i32,
    pub(crate) rtt_ms: u16,
    pub(crate) abr_enabled_atomic: Arc<AtomicBool>,
    pub(crate) ping_tracker: Arc<Mutex<PingTracker>>,
    pub(crate) pixel_screen_on: bool,
    pub(crate) show_audio_popover: bool,
    pub(crate) show_orient_popover: bool,
    pub(crate) show_settings_popover: bool,
    pub(crate) show_files_modal: bool,
    pub(crate) files_tab_apps: bool,
    pub(crate) app_search: String,
    pub(crate) pending_uninstall_pkg: Option<String>,
    pub(crate) is_fullscreen: bool,
    pub(crate) restore_pin_after_fs: bool,
    pub(crate) last_os_fullscreen: Option<bool>,
    pub(crate) last_toolbar_reveal: Instant,
    pub(crate) toolbar_alpha: f32,
    pub(crate) pending_launch_pkg: Option<(String, String)>,
    pub(crate) quick_text_draft: String,
    pub(crate) current_dir: String,
    pub(crate) remote_files: Vec<RemoteFile>,
    pub(crate) vm_apps: Vec<String>,
    pub(crate) pointer_down: bool,
    pub(crate) last_touch_nx: i32,
    pub(crate) last_touch_ny: i32,
    pub(crate) pinch_active: bool,
    pub(crate) last_pinch_dist: f32,
    pub(crate) pinch_dots: Option<((f32, f32), (f32, f32))>,
    pub(crate) pinch_idle_frames: u8,
    pub(crate) pinch_last_zoom_at: Option<Instant>,
    pub(crate) last_keepalive: Instant,
    pub(crate) last_ping: Instant,
    pub(crate) last_sent_vm_dims: (i32, i32),
    pub(crate) last_resize_check: Instant,
    pub(crate) last_fitted_aspect: f32,
    pub(crate) virtual_display_active: bool,
    pub(crate) active_camera_mode: u8,
    pub(crate) active_video_codec: VideoCodec,
    pub(crate) gamepad: GamepadState,
    pub(crate) last_gap_shot_sync: Instant,
}

impl Drop for ActiveMirror {
    fn drop(&mut self) {
        self.mic_capture.take();
        if let Some(cc) = self.ctrl.take() {
            cc.send_stop_and_close();
        }
        if let Some(vr) = self.video_rx.take() {
            vr.stop();
        }
        if let Some(ar) = self.audio_rx.take() {
            ar.stop();
        }
        self.audio_player_slot.lock().unwrap().take();
        if let Some(sh) = self.shell_stream.take() {
            sh.close();
        }
        if let Some(adb) = self.adb.take() {
            adb.close();
        }
    }
}

pub struct PixelMirrorApp {
    pub(crate) store: DeviceStore,
    pub(crate) prefs: StreamPrefs,
    pub(crate) devices: Vec<SavedDevice>,
    pub(crate) usb_devices: Vec<UsbAdbDevice>,
    pub(crate) local_ip: String,
    pub(crate) scrcpy_path: Option<PathBuf>,
    pub(crate) continuity: Option<Arc<ContinuityPeer>>,
    pub(crate) _lan_relay: Option<Arc<LanRelayServer>>,
    pub(crate) continuity_peers: Vec<PeerInfo>,
    pub(crate) _mdns: Option<MdnsHandle>,

    pub(crate) events: Arc<Mutex<VecDeque<UiEvent>>>,
    pub(crate) ctx_ref: Option<egui::Context>,

    pub(crate) clipboard: Option<arboard::Clipboard>,
    pub(crate) last_pb_change_count: Option<i64>,
    pub(crate) last_synced_clip: String,
    pub(crate) last_synced_image_hash: u64,
    pub(crate) last_clip_poll: Instant,
    pub(crate) last_device_probe: Instant,
    pub(crate) probing_in_flight: Arc<AtomicBool>,
    pub(crate) scanning: Arc<AtomicBool>,

    pub(crate) active: Option<ActiveMirror>,
    pub(crate) connect_gen: u64,
    pub(crate) toast: Option<(String, Instant)>,
    pub(crate) status_msg: String,
    pub(crate) status_is_error: bool,

    pub(crate) notifications: VecDeque<MirroredNotif>,
    pub(crate) omnidrop_cards: VecDeque<OmniDropCard>,
    pub(crate) next_card_id: u64,
    pub(crate) show_notif_hub: bool,
    pub(crate) show_oem_guide: bool,
    pub(crate) show_headless_modal: bool,
    pub(crate) headless_busy: bool,
    pub(crate) headless_health: Option<pixel_core::ApplianceHealth>,
    pub(crate) headless_files: Vec<pixel_core::ApplianceFileEntry>,
    pub(crate) headless_preview_tex: Option<egui::TextureHandle>,
    pub(crate) headless_log: String,
    pub(crate) headless_lens: String,
    pub(crate) headless_grant_pm: bool,
    pub(crate) headless_enable_dm: bool,
    pub(crate) headless_torch: bool,
    pub(crate) oem_tab: usize,
    pub(crate) show_advanced_settings: bool,
    pub(crate) awdl_active: Arc<AtomicBool>,

    pub(crate) gpu_adapters: Vec<GpuAdapterSummary>,
    pub(crate) active_gpu_label: String,
    pub(crate) wgpu_target_format: wgpu::TextureFormat,

    // Modals
    pub(crate) show_add_dialog: bool,
    pub(crate) add_name: String,
    pub(crate) add_ip: String,
    pub(crate) add_port: String,

    pub(crate) show_qr_modal: bool,
    pub(crate) qr_matrix: Vec<Vec<bool>>,
    pub(crate) qr_payload: String,
    pub(crate) qr_session_id: u64,
    pub(crate) qr_service_name: String,
    pub(crate) qr_password: String,
    pub(crate) qr_status: String,
    pub(crate) qr_busy: bool,
    pub(crate) qr_paired_ok: bool,
    pub(crate) qr_poll_active: Arc<AtomicBool>,
    pub(crate) show_manual_code_modal: bool,
    pub(crate) manual_pair_code: String,
    pub(crate) manual_pair_addr: String,

    pub(crate) show_peer_ip_modal: bool,
    pub(crate) manual_peer_ip: String,

    pub(crate) mcast_vid_port_edit: String,
    pub(crate) mcast_aud_port_edit: String,
    pub(crate) launch_args: GuiLaunchArgs,
    pub(crate) pending_auto_connect: Option<String>,
    pub(crate) qa_panel_pending: Option<String>,
    pub(crate) last_applied_window_top: Option<bool>,
    pub(crate) app_icon_tex: Option<egui::TextureHandle>,
    pub(crate) retired_textures: Vec<(egui::TextureHandle, u8)>,
    pub(crate) v7_prefs: V7Prefs,
    pub(crate) fleet_grid_mode: bool,
    pub(crate) usb_direct_ips: Vec<String>,
    pub(crate) add_relay_spec: String,
    pub(crate) tray: Option<SystemTray>,
    pub(crate) force_quit: bool,
    pub(crate) show_gap_modal: bool,
    pub(crate) gap_prompt_draft: String,
    pub(crate) gap_split_ratio: f32,
    pub(crate) gap_console_expanded: bool,
    #[cfg(feature = "gap-agent")]
    pub(crate) gap_host: GapHost,
    pub(crate) gap_secrets: GapSecrets,
}

impl PixelMirrorApp {
    #[allow(dead_code)]
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        Self::new_with_args(cc, GuiLaunchArgs::default())
    }

    #[allow(dead_code)]
    pub fn new_with_connect(
        cc: &eframe::CreationContext<'_>,
        auto_connect: Option<String>,
    ) -> Self {
        Self::new_with_args(
            cc,
            GuiLaunchArgs {
                connect: auto_connect,
                mode: None,
                qa_panel: None,
            },
        )
    }

    pub fn new_with_args(
        cc: &eframe::CreationContext<'_>,
        launch_args: GuiLaunchArgs,
    ) -> Self {
        configure_vietnamese_fonts(&cc.egui_ctx);
        let mut style = (*cc.egui_ctx.style()).clone();
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(10.0, 5.0);
        style.spacing.scroll = egui::style::ScrollStyle::floating();
        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = BG_CANVAS;
        visuals.window_fill = BG_CARD;
        visuals.extreme_bg_color = BG_WELL;
        visuals.window_rounding = egui::Rounding::same(12.0);
        visuals.window_stroke = egui::Stroke::new(1.0_f32, BORDER_SUBTLE);
        visuals.widgets.noninteractive.bg_fill = BG_CARD;
        visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, BORDER_SUBTLE);
        visuals.widgets.noninteractive.rounding = egui::Rounding::same(8.0);
        visuals.widgets.inactive.bg_fill = icons::BG_BTN;
        visuals.widgets.inactive.weak_bg_fill = icons::BG_BTN;
        visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, BORDER_BTN);
        visuals.widgets.inactive.rounding = egui::Rounding::same(6.5);
        visuals.widgets.hovered.bg_fill = icons::BG_BTN_HOVER;
        visuals.widgets.hovered.weak_bg_fill = icons::BG_BTN_HOVER;
        visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0_f32, egui::Color32::from_white_alpha(48));
        visuals.widgets.hovered.rounding = egui::Rounding::same(6.5);
        visuals.widgets.active.bg_fill = ACCENT_BLUE;
        visuals.widgets.active.weak_bg_fill = ACCENT_BLUE;
        visuals.widgets.active.rounding = egui::Rounding::same(6.5);
        visuals.selection.bg_fill = ACCENT_BLUE;
        style.visuals = visuals;
        cc.egui_ctx.set_style(style);

        let app_icon_tex = {
            const ICON_PNG: &[u8] = include_bytes!("../../../assets/omni-cute-icon-256.png");
            decode_png_to_rgba(ICON_PNG).ok().map(|(rgba, w, h)| {
                let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
                cc.egui_ctx
                    .load_texture("omni_cute_app_icon", img, egui::TextureOptions::LINEAR)
            })
        };

        let store = DeviceStore::open_default();
        let mut prefs = store.load_prefs();
        if let Some(ref m) = launch_args.mode {
            match m.to_ascii_lowercase().as_str() {
                "usb" => prefs.connection_mode = "usb".into(),
                "tcp" | "wifi-full" | "wififull" | "scrcpy" => prefs.connection_mode = "tcp".into(),
                "udp" | "wifi-smooth" | "wifismooth" => prefs.connection_mode = "udp".into(),
                _ => {}
            }
        }
        let devices = store.load_devices();
        let usb_devices = list_usb_devices().unwrap_or_default();
        let sample_ip = devices.first().map(|d| d.ip.as_str()).unwrap_or("");
        let local_ip = local_ipv4_for_target(sample_ip);

        let events = Arc::new(Mutex::new(VecDeque::new()));
        let ev_clone = Arc::clone(&events);
        let ctx_c = cc.egui_ctx.clone();

        let self_name = std::env::var("HOSTNAME")
            .or_else(|_| std::env::var("COMPUTERNAME"))
            .unwrap_or_else(|_| {
                if cfg!(target_os = "macos") {
                    "MacBook".into()
                } else if cfg!(target_os = "windows") {
                    "WindowsPC".into()
                } else {
                    "LinuxHost".into()
                }
            });

        let continuity = ContinuityPeer::start(
            store.node_id(),
            self_name,
            CONTINUITY_DEFAULT_PORT,
            CONTINUITY_DEFAULT_PORT,
            ContinuityPeer::default_download_dir(),
            Arc::new(move |ev| {
                let mut g = ev_clone.lock().unwrap();
                match ev {
                    ContinuityEvent::PeersChanged(list) => g.push_back(UiEvent::ContinuityPeers(list)),
                    ContinuityEvent::ClipboardReceived { from_name, text } => {
                        g.push_back(UiEvent::ContinuityClipboard {
                            from: from_name,
                            text,
                        });
                    }
                    ContinuityEvent::FileReceived { from_name, path, size } => {
                        g.push_back(UiEvent::ContinuityFileSaved {
                            from: from_name,
                            path,
                            size,
                        });
                    }
                    ContinuityEvent::ImageClipboardReceived { from_name, width, height, png_bytes, .. } => {
                        g.push_back(UiEvent::ContinuityImageClipboard {
                            from: from_name,
                            width,
                            height,
                            png_bytes,
                        });
                    }
                    ContinuityEvent::UrlHandoffReceived { from_name, url, title, auto_open } => {
                        g.push_back(UiEvent::ContinuityUrlHandoff {
                            from: from_name,
                            url,
                            title,
                            auto_open,
                        });
                    }
                    ContinuityEvent::NotifPosted(payload) => {
                        g.push_back(UiEvent::ContinuityNotifPosted(payload));
                    }
                    ContinuityEvent::NotifRemoved { notif_key, .. } => {
                        g.push_back(UiEvent::ContinuityNotifRemoved { notif_key });
                    }
                    ContinuityEvent::HapticReceived { haptic, .. } => {
                        g.push_back(UiEvent::HapticTriggered(HapticEvent {
                            kind: haptic.kind,
                            duration_ms: haptic.duration_ms,
                            intensity: haptic.intensity,
                        }));
                    }
                    ContinuityEvent::NotifActionReceived { .. }
                    | ContinuityEvent::GpsFixReceived { .. } => {}
                    ContinuityEvent::SecureUiUpdated { from_ip, snapshot, .. } => {
                        g.push_back(UiEvent::SecureUiUpdated { from_ip, snapshot });
                    }
                    ContinuityEvent::Status(msg) => {
                        g.push_back(UiEvent::Status(msg));
                    }
                }
                ctx_c.request_repaint();
            }),
        )
        .ok()
        .map(Arc::new);

        let lan_relay = LanRelayServer::start(LAN_RELAY_DEFAULT_PORT).ok().map(Arc::new);
        if let (Some(cp), Some(relay)) = (&continuity, &lan_relay) {
            cp.set_relay_port(relay.bound_port());
            cp.announce_now();
        }
        if let Some(cp) = &continuity {
            for d in &devices {
                cp.add_hint_ip(&d.ip);
            }
        }

        let mdns_events = Arc::clone(&events);
        let mdns_ctx = cc.egui_ctx.clone();
        let mdns = start_mdns_discovery(Arc::new(move |name, ip, port| {
            let events_t = Arc::clone(&mdns_events);
            let ctx_t = mdns_ctx.clone();
            std::thread::spawn(move || {
                if try_auto_bridge_tls(&name, &ip, port) {
                    let st = DeviceStore::open_default();
                    let mut devs = st.load_devices();
                    for d in &mut devs {
                        d.online = probe_tcp_port(&d.ip, d.port, 350);
                    }
                    let usbs = list_usb_devices().unwrap_or_default();
                    let lip = local_ipv4_for_target(&ip);
                    events_t
                        .lock()
                        .unwrap()
                        .push_back(UiEvent::DevicesRefreshed(devs, usbs, lip));
                    ctx_t.request_repaint();
                }
            });
        }));

        let clipboard = arboard::Clipboard::new().ok();

        let mut gpu_adapters: Vec<GpuAdapterSummary> = Vec::new();
        let mut active_gpu_label = "wgpu Hardware GPU".to_string();
        let mut wgpu_target_format = wgpu::TextureFormat::Bgra8Unorm;
        if let Some(rs) = cc.wgpu_render_state.as_ref() {
            let info = rs.adapter.get_info();
            let tag = match info.device_type {
                wgpu::DeviceType::DiscreteGpu => "dGPU",
                wgpu::DeviceType::IntegratedGpu => "iGPU",
                wgpu::DeviceType::VirtualGpu => "vGPU",
                wgpu::DeviceType::Cpu => "CPU",
                wgpu::DeviceType::Other => "GPU",
            };
            active_gpu_label = format!("{:?}: {} [{}]", info.backend, info.name, tag);
            wgpu_target_format = rs.target_format;
            #[cfg(not(target_arch = "wasm32"))]
            {
                gpu_adapters = rs
                    .available_adapters
                    .iter()
                    .map(|a| {
                        let ai = a.get_info();
                        let (dtype, is_discrete, is_integrated) = match ai.device_type {
                            wgpu::DeviceType::DiscreteGpu => ("Discrete GPU (dGPU)".to_string(), true, false),
                            wgpu::DeviceType::IntegratedGpu => ("Integrated GPU (iGPU)".to_string(), false, true),
                            wgpu::DeviceType::VirtualGpu => ("Virtual GPU".to_string(), false, false),
                            wgpu::DeviceType::Cpu => ("Software / CPU".to_string(), false, false),
                            wgpu::DeviceType::Other => ("GPU".to_string(), false, false),
                        };
                        GpuAdapterSummary {
                            name: ai.name,
                            backend: format!("{:?}", ai.backend),
                            device_type: dtype,
                            is_discrete,
                            is_integrated,
                        }
                    })
                    .collect();
            }
        }

        let mcast_vid_port_edit = prefs.multicast_video_port.to_string();
        let mcast_aud_port_edit = prefs.multicast_audio_port.to_string();
        let v7_prefs = V7Prefs::load_default();
        let gap_secrets = GapSecrets::load_default();
        let usb_direct_ips = detect_usb_direct_iface_ips();
        let pending_auto_connect = launch_args.connect.clone();
        let mut qa_panel_pending = launch_args.qa_panel.clone();
        let mut show_oem_guide = false;
        let mut fleet_grid_mode = false;
        let mut show_gap_modal = false;
        if pending_auto_connect.is_none() {
            match qa_panel_pending.as_deref() {
                Some("modes-usb") => {
                    prefs.connection_mode = "usb".into();
                    qa_panel_pending = None;
                }
                Some("modes-tcp") => {
                    prefs.connection_mode = "tcp".into();
                    qa_panel_pending = None;
                }
                Some("oem") => {
                    show_oem_guide = true;
                    qa_panel_pending = None;
                }
                Some("fleet") => {
                    fleet_grid_mode = true;
                    qa_panel_pending = None;
                }
                Some("agent") => {
                    show_gap_modal = true;
                    qa_panel_pending = None;
                }
                _ => {}
            }
        }

        // System tray MUST stay disabled in headless `--qa-panel` automation mode.
        let tray = if launch_args.qa_panel.is_none() && v7_prefs.tray_enabled {
            let ctx_tray = cc.egui_ctx.clone();
            Some(SystemTray::new(Some(Arc::new(move || ctx_tray.request_repaint()))))
        } else {
            None
        };

        #[cfg(feature = "gap-agent")]
        let mut gap_host = GapHost::new();
        #[cfg(feature = "gap-agent")]
        {
            gap_host.sync_devices(&devices);
            if v7_prefs.gap_auto_start && launch_args.qa_panel.is_none() {
                let _ = gap_host.start_with_secrets(&v7_prefs, &gap_secrets);
            }
        }

        let awdl_active = Arc::new(AtomicBool::new(macos_native::is_awdl_active()));

        let mut app = Self {
            store,
            prefs,
            devices,
            usb_devices,
            local_ip,
            scrcpy_path: find_scrcpy_executable(),
            continuity,
            _lan_relay: lan_relay,
            continuity_peers: Vec::new(),
            _mdns: mdns,
            events,
            ctx_ref: Some(cc.egui_ctx.clone()),
            clipboard,
            last_pb_change_count: macos_native::pasteboard_change_count(),
            last_synced_clip: String::new(),
            last_synced_image_hash: 0,
            last_clip_poll: Instant::now(),
            last_device_probe: Instant::now(),
            probing_in_flight: Arc::new(AtomicBool::new(false)),
            scanning: Arc::new(AtomicBool::new(false)),
            active: None,
            connect_gen: 0,
            toast: None,
            status_msg: "Sẵn sàng. Bấm vào thiết bị để điều khiển.".into(),
            status_is_error: false,
            notifications: VecDeque::new(),
            omnidrop_cards: VecDeque::new(),
            next_card_id: 1,
            show_notif_hub: false,
            show_oem_guide,
            show_headless_modal: false,
            headless_busy: false,
            headless_health: None,
            headless_files: Vec::new(),
            headless_preview_tex: None,
            headless_log: "Sẵn sàng kết nối máy Pixel Zero-ADB (:5579) hoặc Provision qua ADB.".into(),
            headless_lens: "back".into(),
            headless_grant_pm: true,
            headless_enable_dm: true,
            headless_torch: false,
            oem_tab: 0,
            show_advanced_settings: false,
            awdl_active,
            gpu_adapters,
            active_gpu_label,
            wgpu_target_format,
            show_add_dialog: false,
            add_name: "Android Device".into(),
            add_ip: String::new(),
            add_port: "5555".into(),
            show_qr_modal: false,
            qr_matrix: Vec::new(),
            qr_payload: String::new(),
            qr_session_id: 0,
            qr_service_name: String::new(),
            qr_password: String::new(),
            qr_status: "Đang chờ thiết bị quét mã...".into(),
            qr_busy: false,
            qr_paired_ok: false,
            qr_poll_active: Arc::new(AtomicBool::new(false)),
            show_manual_code_modal: false,
            manual_pair_code: String::new(),
            manual_pair_addr: String::new(),
            show_peer_ip_modal: false,
            manual_peer_ip: String::new(),
            mcast_vid_port_edit,
            mcast_aud_port_edit,
            launch_args,
            pending_auto_connect,
            qa_panel_pending,
            last_applied_window_top: None,
            app_icon_tex,
            retired_textures: Vec::new(),
            add_relay_spec: v7_prefs.relay_target.clone(),
            v7_prefs,
            fleet_grid_mode,
            usb_direct_ips,
            tray,
            force_quit: false,
            show_gap_modal,
            gap_prompt_draft: String::new(),
            gap_split_ratio: 0.58,
            gap_console_expanded: false,
            #[cfg(feature = "gap-agent")]
            gap_host,
            gap_secrets,
        };
        if app.pending_auto_connect.is_none() && app.qa_panel_pending.as_deref() == Some("qr") {
            app.qa_panel_pending = None;
            app.start_qr_pairing_session();
        }
        app.trigger_device_probe(false);
        app
    }

    pub(crate) fn close_dashboard_modals(&mut self) {
        self.show_qr_modal = false;
        self.qr_poll_active.store(false, Ordering::SeqCst);
        self.show_manual_code_modal = false;
        self.show_peer_ip_modal = false;
        self.show_add_dialog = false;
        self.show_oem_guide = false;
        self.show_headless_modal = false;
        self.show_advanced_settings = false;
        self.show_notif_hub = false;
        self.show_gap_modal = false;
        #[cfg(feature = "gap-agent")]
        {
            self.gap_host.show_adb_takeover_confirm = false;
        }
    }

    #[allow(dead_code)]
    pub(crate) fn set_status(&mut self, msg: impl Into<String>, is_error: bool) {
        let s = single_line_capped(&msg.into(), 160);
        self.status_msg = s;
        self.status_is_error = is_error;
    }

    pub(crate) fn set_toast(&mut self, msg: impl Into<String>) {
        let s = single_line_capped(&msg.into(), 140);
        self.status_msg = s.clone();
        self.status_is_error = s.starts_with("Lỗi") || s.contains("Không ");
        self.toast = Some((s, Instant::now()));
    }

    pub(crate) fn refresh_pb_change_count(&mut self) {
        self.last_pb_change_count = macos_native::pasteboard_change_count();
    }

    pub(crate) fn apply_window_level(&mut self, ctx: &egui::Context, pinned: bool) {
        if self.last_applied_window_top == Some(pinned) {
            return;
        }
        self.last_applied_window_top = Some(pinned);
        ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(if pinned {
            egui::WindowLevel::AlwaysOnTop
        } else {
            egui::WindowLevel::Normal
        }));
    }

    pub(crate) fn build_unified_devices(&self) -> Vec<UnifiedDevice> {
        let mut list: Vec<UnifiedDevice> = Vec::new();
        let mut usb_by_serial: std::collections::HashMap<String, UsbAdbDevice> =
            std::collections::HashMap::new();
        for u in &self.usb_devices {
            if !u.serial.is_empty() {
                usb_by_serial.insert(u.serial.clone(), u.clone());
            }
        }
        let mut used_usb_serials: HashSet<String> = HashSet::new();
        for d in &self.devices {
            let usb_match = if !d.serial.is_empty() {
                usb_by_serial.get(&d.serial).cloned()
            } else {
                None
            };
            if let Some(ref u) = usb_match {
                used_usb_serials.insert(u.serial.clone());
            }
            list.push(UnifiedDevice {
                id: d.id.clone(),
                serial: d.serial.clone(),
                name: d.name.clone(),
                ip: d.ip.clone(),
                port: d.port,
                android_version: d.android_version.clone(),
                last_seen_ms: d.last_seen_ms,
                wifi_online: d.online,
                is_saved: true,
                usb: usb_match,
            });
        }
        for u in &self.usb_devices {
            if used_usb_serials.contains(&u.serial) {
                continue;
            }
            list.push(UnifiedDevice {
                id: u.serial.clone(),
                serial: u.serial.clone(),
                name: u.display_name(),
                ip: String::new(),
                port: 0,
                android_version: String::new(),
                last_seen_ms: 0,
                wifi_online: false,
                is_saved: false,
                usb: Some(u.clone()),
            });
        }
        list.sort_by(|a, b| {
            let a_on = a.wifi_online || a.usb.as_ref().map(|u| u.is_ready()).unwrap_or(false);
            let b_on = b.wifi_online || b.usb.as_ref().map(|u| u.is_ready()).unwrap_or(false);
            b_on.cmp(&a_on).then_with(|| a.name.cmp(&b.name))
        });
        list
    }

    pub(crate) fn trigger_device_probe(&self, scan_subnet: bool) {
        if self.probing_in_flight.swap(true, Ordering::SeqCst) {
            return;
        }
        if scan_subnet {
            self.scanning.store(true, Ordering::SeqCst);
        }
        let events = Arc::clone(&self.events);
        let ctx = self.ctx_ref.clone();
        let probing = Arc::clone(&self.probing_in_flight);
        let scanning = Arc::clone(&self.scanning);
        let peers_snap = self.continuity_peers.clone();
        std::thread::spawn(move || {
            let store = DeviceStore::open_default();
            let mut devs = store.load_devices();
            let usb_devs = list_usb_devices().unwrap_or_default();
            let sample = devs.first().map(|d| d.ip.clone()).unwrap_or_default();
            let lip = local_ipv4_for_target(&sample);

            for p in &peers_snap {
                if !p.role.eq_ignore_ascii_case("agent") || p.ip.is_empty() {
                    continue;
                }
                let matched_saved = devs.iter().find(|d| {
                    d.ip == p.ip || (!p.name.is_empty() && d.name.eq_ignore_ascii_case(&p.name))
                });
                if let Some(saved) = matched_saved.cloned() {
                    let cand_port = if p.adb_port > 0 { p.adb_port } else { 5555 };
                    if (saved.ip != p.ip || saved.port != cand_port)
                        && probe_tcp_port(&p.ip, cand_port, 280)
                    {
                        store.upsert_device_with_serial(
                            &saved.name,
                            &p.ip,
                            cand_port,
                            &saved.android_version.replace("Android ", ""),
                            &saved.serial,
                        );
                    }
                }
            }

            if scan_subnet {
                if let Ok(wireless) = list_adb_host_wireless_devices() {
                    for w in wireless {
                        if !w.is_ready() {
                            continue;
                        }
                        if w.serial.contains(':') {
                            let (wip, wport) = split_host_port(&w.serial, 5555);
                            if wip.contains(':') {
                                continue;
                            }
                            if wport == 5555 || !devs.iter().any(|d| d.ip == wip && d.port == 5555) {
                                store.upsert_device(&w.display_name(), &wip, wport, "");
                            }
                        }
                    }
                }
                for (svc_name, bip, bport) in discover_adb_tls_bonjour() {
                    let _ = try_auto_bridge_tls(&svc_name, &bip, bport);
                }
                if lip != "0.0.0.0" {
                    let hits = scan_local_subnet_5555(&lip);
                    for ip in hits {
                        store.upsert_device("", &ip, 5555, "");
                    }
                }
                devs = store.load_devices();
            } else {
                for (svc_name, bip, bport) in discover_adb_tls_bonjour() {
                    let _ = try_auto_bridge_tls(&svc_name, &bip, bport);
                }
                devs = store.load_devices();
            }
            for d in &mut devs {
                d.online = probe_tcp_port(&d.ip, d.port, 500);
            }
            scanning.store(false, Ordering::SeqCst);
            probing.store(false, Ordering::SeqCst);
            let awdl_on = macos_native::is_awdl_active();
            let usb_direct = detect_usb_direct_iface_ips();
            {
                let mut g = events.lock().unwrap();
                g.push_back(UiEvent::AwdlStatus(awdl_on));
                g.push_back(UiEvent::UsbDirectIps(usb_direct));
                g.push_back(UiEvent::DevicesRefreshed(devs, usb_devs, lip));
            }
            if let Some(c) = ctx {
                c.request_repaint();
            }
        });
    }

    pub(crate) fn start_qr_pairing_session(&mut self) {
        self.qr_session_id = self.qr_session_id.wrapping_add(1);
        let sid = self.qr_session_id;
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| (d.subsec_nanos() as u64).wrapping_mul(2_654_435_761))
            .unwrap_or(123456);
        let svc = format!("studio-{}", (nonce % 900_000) + 100_000);
        let pass = format!("{:06}", ((nonce >> 8) % 900_000) + 100_000);
        self.qr_service_name = svc.clone();
        self.qr_password = pass.clone();
        self.qr_payload = build_adb_qr_payload(&svc, &pass);
        self.qr_matrix = generate_qr_matrix(&self.qr_payload).unwrap_or_default();
        self.qr_status = "Đang chờ thiết bị quét mã...".into();
        self.qr_busy = false;
        self.qr_paired_ok = false;
        self.show_qr_modal = true;
        self.qr_poll_active.store(false, Ordering::SeqCst);
        self.qr_poll_active = Arc::new(AtomicBool::new(true));

        let mut hint_ips: Vec<String> = self
            .devices
            .iter()
            .filter(|d| !d.ip.is_empty())
            .map(|d| d.ip.clone())
            .collect();
        for p in &self.continuity_peers {
            if !p.ip.is_empty() && !hint_ips.contains(&p.ip) {
                hint_ips.push(p.ip.clone());
            }
        }

        let poll_active = Arc::clone(&self.qr_poll_active);
        let events = Arc::clone(&self.events);
        let ctx = self.ctx_ref.clone();
        std::thread::spawn(move || {
            // Pure-Rust RFC 6762 §6.7 unicast DNS-SD + Native Rust SPAKE2/TLS 1.3 pairing
            // (ZERO external `adb` binary calls!).
            let deadline = Instant::now() + Duration::from_secs(120);
            while poll_active.load(Ordering::Relaxed) && Instant::now() < deadline {
                let mut candidate_addrs: Vec<String> = Vec::new();
                for (name, ip, port) in discover_adb_pairing_mdns(Some(&svc), &hint_ips) {
                    if mdns_service_name_matches(&name, &svc) {
                        let formatted = format_host_port(&ip, port);
                        if !candidate_addrs.contains(&formatted) {
                            candidate_addrs.push(formatted);
                        }
                    }
                }

                if !candidate_addrs.is_empty() {
                    let mut paired_addr: Option<String> = None;
                    let mut last_err = String::new();
                    for addr in &candidate_addrs {
                        if !poll_active.load(Ordering::Relaxed) {
                            return;
                        }
                        events.lock().unwrap().push_back(UiEvent::QrPairStatus {
                            session_id: sid,
                            busy: true,
                            ok: false,
                            msg: format!("Đã thấy thiết bị tại {addr}, đang ghép nối Native Rust..."),
                            auto_close: false,
                        });
                        if let Some(c) = &ctx {
                            c.request_repaint();
                        }
                        let (paired, err_msg) =
                            run_adb_pair_native_with_timeout(addr, &pass, Duration::from_secs(15));
                        if paired {
                            paired_addr = Some(addr.clone());
                            break;
                        }
                        last_err = err_msg;
                    }
                    if let Some(addr) = paired_addr {
                        let (pip, _) = split_host_port(&addr, 0);
                        complete_qr_connect_and_record(&pip, sid, &events, ctx.as_ref());
                        poll_active.store(false, Ordering::SeqCst);
                        return;
                    } else {
                        events.lock().unwrap().push_back(UiEvent::QrPairStatus {
                            session_id: sid,
                            busy: false,
                            ok: false,
                            msg: format!("Ghép nối thất bại: {last_err}"),
                            auto_close: false,
                        });
                        if let Some(c) = &ctx {
                            c.request_repaint();
                        }
                    }
                }
                std::thread::sleep(Duration::from_millis(350));
            }
        });
    }

    pub(crate) fn submit_manual_pair_code(&mut self) {
        let raw = self.manual_pair_code.trim().to_string();
        if raw.is_empty() {
            return;
        }
        let manual_addr = self.manual_pair_addr.trim().to_string();
        let sid = self.qr_session_id;
        self.qr_busy = true;
        self.qr_status = "Đang dò cổng pairing & ghép nối...".into();
        let events = Arc::clone(&self.events);
        let ctx = self.ctx_ref.clone();
        let saved_ip = self.devices.first().map(|d| d.ip.clone()).unwrap_or_default();
        let mut hint_ips: Vec<String> = self
            .devices
            .iter()
            .filter(|d| !d.ip.is_empty())
            .map(|d| d.ip.clone())
            .collect();
        for p in &self.continuity_peers {
            if !p.ip.is_empty() && !hint_ips.contains(&p.ip) {
                hint_ips.push(p.ip.clone());
            }
        }
        std::thread::spawn(move || {
            let parts: Vec<&str> = raw.split_whitespace().collect();
            let code = zeroize::Zeroizing::new(parts[0].to_string());
            let mut pair_addr = String::new();
            let resolve_ip_port = |ip_or_port: &str| -> String {
                if ip_or_port.contains(':') {
                    return ip_or_port.to_string();
                }
                if ip_or_port.chars().all(|c| c.is_ascii_digit()) {
                    let mut ip_hint = String::new();
                    if let Some((_, bip, _)) = discover_adb_pairing_mdns(None, &hint_ips).into_iter().next() {
                        ip_hint = bip;
                    }
                    if ip_hint.is_empty() {
                        ip_hint = saved_ip.clone();
                    }
                    if !ip_hint.is_empty() {
                        return format!("{ip_hint}:{ip_or_port}");
                    }
                    return String::new();
                }
                for (_, bip, bport) in discover_adb_pairing_mdns(None, &[ip_or_port.to_string()]) {
                    if bip == ip_or_port {
                        return format_host_port(&bip, bport);
                    }
                }
                String::new()
            };
            if !manual_addr.is_empty() {
                pair_addr = resolve_ip_port(&manual_addr);
            }
            if pair_addr.is_empty() && parts.len() >= 2 {
                pair_addr = resolve_ip_port(parts[1]);
            }
            if pair_addr.is_empty() {
                if let Some((_, bip, bport)) = discover_adb_pairing_mdns(None, &hint_ips).into_iter().next() {
                    pair_addr = format_host_port(&bip, bport);
                }
            }

            if pair_addr.is_empty() {
                drop(code);
                events.lock().unwrap().push_back(UiEvent::QrPairStatus {
                    session_id: sid,
                    busy: false,
                    ok: false,
                    msg: "Không tự dò được cổng pairing. Hãy nhập: <mã 6 số> <ip:cổng>".into(),
                    auto_close: false,
                });
                if let Some(c) = &ctx {
                    c.request_repaint();
                }
                return;
            }
            let (paired, err_msg) =
                run_adb_pair_native_with_timeout(&pair_addr, code.as_str(), Duration::from_secs(15));
            drop(code);
            if paired {
                let (pip, _) = split_host_port(&pair_addr, 0);
                complete_qr_connect_and_record(&pip, sid, &events, ctx.as_ref());
            } else {
                let msg = if err_msg.is_empty() {
                    "Mã 6 số hoặc cổng không khớp.".into()
                } else {
                    format!("Ghép nối thất bại: {err_msg}")
                };
                events.lock().unwrap().push_back(UiEvent::QrPairStatus {
                    session_id: sid,
                    busy: false,
                    ok: false,
                    msg,
                    auto_close: false,
                });
                if let Some(c) = &ctx {
                    c.request_repaint();
                }
            }
        });
    }

    pub(crate) fn enable_wifi_from_usb(&mut self, usb: UsbAdbDevice) {
        let serial = usb.serial.clone();
        let model_hint = usb.display_name();
        let events = Arc::clone(&self.events);
        let ctx = self.ctx_ref.clone();
        let cp = self.continuity.clone();
        self.set_toast(format!("Đang bật Wi-Fi ADB :5555 cho {model_hint}..."));
        std::thread::spawn(move || {
            let push_msg = |msg: String| {
                events.lock().unwrap().push_back(UiEvent::Status(msg));
                if let Some(c) = &ctx {
                    c.request_repaint();
                }
            };
            let client = match AdbHostClient::connect(&serial) {
                Ok(c) => c,
                Err(e) => {
                    push_msg(format!("Lỗi kết nối USB ADB: {e}"));
                    return;
                }
            };
            let wlan_ip = client
                .exec_shell(
                    "ip -f inet addr show wlan0 2>/dev/null | awk '/inet / {sub(/\\/.*/, \"\", $2); print $2; exit}'",
                    Duration::from_secs(3),
                )
                .unwrap_or_default()
                .trim()
                .to_string();
            let model = client
                .exec_shell("getprop ro.product.model", Duration::from_secs(2))
                .unwrap_or(model_hint)
                .trim()
                .to_string();
            let release = client
                .exec_shell("getprop ro.build.version.release", Duration::from_secs(2))
                .unwrap_or_default()
                .trim()
                .to_string();
            if let Err(e) = client.enable_tcpip_5555() {
                push_msg(format!("Lỗi bật tcpip:5555: {e}"));
                return;
            }
            let store = DeviceStore::open_default();
            if !wlan_ip.is_empty() {
                store.upsert_device_with_serial(&model, &wlan_ip, 5555, &release, &serial);
                if let Some(c) = &cp {
                    c.add_hint_ip(&wlan_ip);
                }
                push_msg(format!("Đã bật Wi-Fi :5555 cho {model} ({wlan_ip}:5555)"));
            } else {
                push_msg("Đã bật tcpip:5555 (chưa đọc được IP wlan0 — hãy bấm Quét Wi-Fi)".into());
            }
            std::thread::sleep(Duration::from_millis(600));
            let mut devs = store.load_devices();
            for d in &mut devs {
                d.online = probe_tcp_port(&d.ip, d.port, 800);
            }
            let usbs = list_usb_devices().unwrap_or_default();
            let lip = local_ipv4_for_target(&wlan_ip);
            events
                .lock()
                .unwrap()
                .push_back(UiEvent::DevicesRefreshed(devs, usbs, lip));
            if let Some(c) = &ctx {
                c.request_repaint();
            }
        });
    }

    pub(crate) fn launch_scrcpy_pro(&mut self, target: String, label: String, is_usb: bool) {
        let Some(bin) = self.scrcpy_path.clone() else {
            self.set_toast("Không tìm thấy binary `scrcpy` trên hệ thống — đang dùng engine Rust native.");
            return;
        };
        let mut args: Vec<String> = vec![
            "-s".into(),
            target.clone(),
            format!("--window-title={label} (scrcpy 5.0.1 Pro)"),
            "--video-codec=h264".into(),
            "--max-fps=60".into(),
            "--no-mouse-hover".into(),
            "--prefer-text".into(),
            "--stay-awake".into(),
            "--power-off-on-close".into(),
        ];
        if cfg!(target_os = "macos") {
            args.push("--hwdec=videotoolbox".into());
            args.push("--render-driver=metal".into());
        } else if cfg!(target_os = "linux") {
            args.push("--hwdec=vaapi".into());
            args.push("--render-driver=opengl".into());
        } else if cfg!(target_os = "windows") {
            args.push("--hwdec=d3d11va".into());
            args.push("--render-driver=direct3d".into());
        }
        if is_usb {
            args.push("--video-bit-rate=28M".into());
        } else {
            args.push("--video-bit-rate=12M".into());
            if self.prefs.max_size > 0 {
                args.push(format!("--max-size={}", self.prefs.max_size));
            } else {
                args.push("--max-size=1920".into());
            }
            if self.prefs.smooth_mode {
                args.push("--video-buffer=30".into());
            }
        }
        if self.prefs.turn_screen_off {
            args.push("--turn-screen-off".into());
        }
        match self.prefs.media_audio_mode {
            1 => {
                args.push("--audio-codec=opus".into());
                args.push("--audio-buffer=20".into());
                args.push("--audio-source=playback".into());
                args.push("--audio-dup".into());
            }
            2 => {
                args.push("--audio-codec=opus".into());
                args.push("--audio-buffer=20".into());
                args.push("--audio-source=output".into());
            }
            _ => {
                args.push("--no-audio".into());
            }
        }
        match self.prefs.orientation_mode as i32 {
            ORIENT_INDEPENDENT_REMOTE => {
                let deg = match self.prefs.remote_local_rot & 3 {
                    1 => "90",
                    2 => "180",
                    3 => "270",
                    _ => "0",
                };
                args.push(format!("--display-orientation={deg}"));
            }
            ORIENT_FORCE_PORTRAIT => args.push("--capture-orientation=@0".into()),
            ORIENT_FORCE_LANDSCAPE => args.push("--capture-orientation=@90".into()),
            ORIENT_FORCE_REV_PORTRAIT => args.push("--capture-orientation=@180".into()),
            ORIENT_FORCE_REV_LANDSCAPE => args.push("--capture-orientation=@270".into()),
            _ => {}
        }

        self.set_toast(format!("Đang chạy scrcpy 5.0.1 Pro -> {label} ({target})"));
        let events = Arc::clone(&self.events);
        let ctx = self.ctx_ref.clone();
        std::thread::spawn(move || {
            if !is_usb {
                let _ = adb_host_connect(&target);
            }
            let mut cmd = Command::new(&bin);
            cmd.args(&args);
            #[cfg(unix)]
            {
                let cur_path = std::env::var("PATH").unwrap_or_default();
                let home_bin = std::env::var("HOME")
                    .map(|h| format!("{h}/.local/bin:"))
                    .unwrap_or_default();
                let augmented_path =
                    format!("{home_bin}/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:{cur_path}");
                cmd.env("PATH", augmented_path);
            }
            cmd.stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped());
            match cmd.output() {
                Ok(out) => {
                    let err_txt = String::from_utf8_lossy(&out.stderr).trim().to_string();
                    let err = if out.status.success() || err_txt.is_empty() {
                        None
                    } else {
                        Some(err_txt.lines().last().unwrap_or(&err_txt).to_string())
                    };
                    events
                        .lock()
                        .unwrap()
                        .push_back(UiEvent::ScrcpyExited { label, err });
                }
                Err(e) => {
                    events.lock().unwrap().push_back(UiEvent::ScrcpyExited {
                        label,
                        err: Some(e.to_string()),
                    });
                }
            }
            if let Some(c) = ctx {
                c.request_repaint();
            }
        });
    }

    fn build_video_audio_listeners(
        &self,
        decoder: &Arc<H264Decoder>,
        audio_player_slot: &Arc<Mutex<Option<Arc<AudioPlayer>>>>,
        ctx: &egui::Context,
        rtt_ms_atomic: &Arc<AtomicU32>,
        abr_enabled_atomic: &Arc<AtomicBool>,
    ) -> (
        Arc<dyn VideoListener>,
        Arc<Mutex<Option<Arc<ControlClient>>>>,
        Arc<dyn AudioListener>,
    ) {
        struct VL {
            dec: Arc<H264Decoder>,
            events: Arc<Mutex<VecDeque<UiEvent>>>,
            ctx: egui::Context,
            ctrl_slot: Arc<Mutex<Option<Arc<ControlClient>>>>,
            rtt_ms: Arc<AtomicU32>,
            abr_enabled: Arc<AtomicBool>,
            epoch: Instant,
            last_idr_req_ms: AtomicU64,
        }
        impl VideoListener for VL {
            fn on_annexb_frame(&self, data: &[u8], w: i32, h: i32, cfg: bool, key: bool) {
                self.on_video_frame(data, w, h, cfg, key, VideoCodec::H264, false);
            }
            fn on_video_frame(
                &self,
                data: &[u8],
                _w: i32,
                _h: i32,
                _cfg: bool,
                _key: bool,
                codec: VideoCodec,
                _is_camera: bool,
            ) {
                if let Ok(true) = self.dec.decode_frame(data, codec) {
                    self.ctx.request_repaint();
                }
                if self.dec.take_needs_idr() {
                    let now_ms = self.epoch.elapsed().as_millis() as u64;
                    let prev_ms = self.last_idr_req_ms.load(Ordering::Relaxed);
                    if now_ms.saturating_sub(prev_ms) >= 250
                        && self
                            .last_idr_req_ms
                            .compare_exchange(prev_ms, now_ms, Ordering::Relaxed, Ordering::Relaxed)
                            .is_ok()
                    {
                        self.on_request_idr();
                    }
                }
            }
            fn on_request_idr(&self) {
                if let Some(cc) = self.ctrl_slot.lock().unwrap().as_ref() {
                    cc.send_request_idr();
                }
            }
            fn on_telemetry(&self, t: VideoTelemetry) {
                self.events.lock().unwrap().push_back(UiEvent::Telemetry(t));
                self.ctx.request_repaint();
            }
            fn on_source_rotation(&self, rot: u8) {
                self.events
                    .lock()
                    .unwrap()
                    .push_back(UiEvent::SourceRotationUpdated(rot));
                self.ctx.request_repaint();
            }
            fn on_nack_idr(&self, frame_seq: u32, base_frag_idx: u16, missing_mask32: u32) {
                if let Some(cc) = self.ctrl_slot.lock().unwrap().as_ref() {
                    cc.send_nack_idr(frame_seq, base_frag_idx, missing_mask32);
                }
            }
            fn on_status_report(
                &self,
                loss_permille: u16,
                fec_permille: u16,
                jitter_ms: u16,
                nack_delta: u16,
            ) {
                if let Some(cc) = self.ctrl_slot.lock().unwrap().as_ref() {
                    let rtt = self.rtt_ms.load(Ordering::Relaxed).min(65535) as u16;
                    let abr = self.abr_enabled.load(Ordering::Relaxed);
                    cc.send_receiver_status(
                        loss_permille,
                        fec_permille,
                        jitter_ms,
                        rtt,
                        nack_delta,
                        abr,
                    );
                }
            }
        }

        struct AL {
            player_slot: Arc<Mutex<Option<Arc<AudioPlayer>>>>,
        }
        impl AudioListener for AL {
            fn on_audio_frame(&self, hdr: AudioHeader, pcm_i16: &[i16]) {
                let player = self.player_slot.lock().unwrap().clone();
                if let Some(p) = player {
                    p.push_frame(hdr, pcm_i16);
                }
            }
        }

        let ctrl_slot = Arc::new(Mutex::new(None));
        let vl: Arc<dyn VideoListener> = Arc::new(VL {
            dec: Arc::clone(decoder),
            events: Arc::clone(&self.events),
            ctx: ctx.clone(),
            ctrl_slot: Arc::clone(&ctrl_slot),
            rtt_ms: Arc::clone(rtt_ms_atomic),
            abr_enabled: Arc::clone(abr_enabled_atomic),
            epoch: Instant::now(),
            last_idr_req_ms: AtomicU64::new(0),
        });
        let al: Arc<dyn AudioListener> = Arc::new(AL {
            player_slot: Arc::clone(audio_player_slot),
        });
        (vl, ctrl_slot, al)
    }

    pub(crate) fn start_multicast_watch(&mut self, ctx: &egui::Context) {
        let gpu_pref = GpuPreference::from_str_pref(&self.prefs.gpu_preference);
        let decoder = match H264Decoder::new(gpu_pref) {
            Ok(d) => Arc::new(d),
            Err(e) => {
                self.set_toast(format!("Lỗi khởi tạo bộ giải mã H.264: {e}"));
                return;
            }
        };
        let want_audio = self.prefs.media_audio_mode > 0 || self.prefs.call_audio_mode > 0;
        let audio_player_slot = Arc::new(Mutex::new(if want_audio {
            AudioPlayer::new_with_smooth(self.prefs.smooth_mode).ok().map(Arc::new)
        } else {
            None
        }));

        let (group, vport, aport) = normalized_multicast_endpoint(&self.prefs);
        let iface_ip = local_ipv4_for_target("");
        let rtt_ms_atomic = Arc::new(AtomicU32::new(0));
        let abr_enabled_atomic = Arc::new(AtomicBool::new(self.prefs.adaptive_bitrate));
        let ping_tracker = Arc::new(Mutex::new(PingTracker::default()));
        let (vl, _ctrl_slot, al) = self.build_video_audio_listeners(
            &decoder,
            &audio_player_slot,
            ctx,
            &rtt_ms_atomic,
            &abr_enabled_atomic,
        );

        let mut vr = match UdpVideoReceiver::bind_multicast(&group, vport, &iface_ip, vl.clone()) {
            Ok(r) => r,
            Err(e) => {
                self.set_toast(format!("Không mở được Multicast video {group}:{vport}: {e}"));
                return;
            }
        };
        vr.start();

        let audio_rx = match UdpAudioReceiver::bind_multicast(&group, aport, &iface_ip, al.clone()) {
            Ok(mut ar) => {
                ar.start();
                Some(AudioRxHandle::Udp(Arc::new(ar)))
            }
            Err(e) => {
                self.set_toast(format!("Cảnh báo Multicast audio {group}:{aport}: {e}"));
                None
            }
        };

        let mut stats = TransportStats::default();
        stats.multicast_active = true;
        stats.multicast_video_port = vport;
        stats.multicast_group_ipv4_be = parse_ipv4_be(&group);

        self.connect_gen = self.connect_gen.wrapping_add(1);
        self.active = Some(ActiveMirror {
            connect_gen: self.connect_gen,
            device: SavedDevice {
                id: format!("mcast:{group}:{vport}"),
                name: format!("Multicast {group}"),
                ip: group.clone(),
                port: vport,
                serial: String::new(),
                android_version: "1→N Watch-Only".into(),
                last_seen_ms: 0,
                online: true,
            },
            mode: ConnectionMode::WifiSmooth,
            watch_only_multicast: true,
            prefer_pcm: false,
            status: format!(
                "Đang xem Multicast {group}:{vport}/{aport} (Watch-Only, chờ IDR frame...)"
            ),
            connected: true,
            adb: None,
            ctrl: None,
            video_rx: Some(VideoRxHandle::Udp(vr)),
            audio_rx,
            video_listener: Some(vl),
            audio_listener: Some(al),
            unicast_vid_port: 0,
            unicast_aud_port: 0,
            multicast_active_local: true,
            audio_player_slot,
            mic_capture: None,
            shell_stream: None,
            decoder,
            video_w: 928,
            video_h: 1920,
            source_rotation: 0,
            telemetry: VideoTelemetry::default(),
            transport_stats: stats,
            audio_status: AudioStatus::default(),
            device_health: None,
            last_haptic: None,
            last_haptic_trigger: Instant::now() - Duration::from_secs(1),
            secure_ui: None,
            secure_ui_pinned: false,
            secure_ui_dismissed: false,
            last_health_sensitive: false,
            secure_secret_draft: String::new(),
            secure_target_node: -1,
            rtt_ms: 0,
            abr_enabled_atomic,
            ping_tracker,
            pixel_screen_on: true,
            show_audio_popover: false,
            show_orient_popover: false,
            show_settings_popover: false,
            show_files_modal: false,
            files_tab_apps: false,
            app_search: String::new(),
            pending_uninstall_pkg: None,
            is_fullscreen: false,
            restore_pin_after_fs: self.prefs.always_on_top,
            last_os_fullscreen: None,
            last_toolbar_reveal: Instant::now(),
            toolbar_alpha: 1.0,
            pending_launch_pkg: None,
            quick_text_draft: String::new(),
            current_dir: "/sdcard/Download".into(),
            remote_files: Vec::new(),
            vm_apps: Vec::new(),
            pointer_down: false,
            last_touch_nx: 32768,
            last_touch_ny: 32768,
            pinch_active: false,
            last_pinch_dist: 8000.0,
            pinch_dots: None,
            pinch_idle_frames: 0,
            pinch_last_zoom_at: None,
            last_keepalive: Instant::now(),
            last_ping: Instant::now(),
            last_sent_vm_dims: (0, 0),
            last_resize_check: Instant::now(),
            last_fitted_aspect: 0.0,
            virtual_display_active: false,
            active_camera_mode: self.v7_prefs.virtual_camera_mode,
            active_video_codec: VideoCodec::H264,
            gamepad: GamepadState::default(),
            last_gap_shot_sync: Instant::now(),
        });
        let (mon_w, mon_h) = ctx
            .input(|i| i.viewport().monitor_size.map(|s| (s.x, s.y)))
            .unwrap_or((1512.0, 982.0));
        let (target_w, target_h) =
            crate::ui_mirror::compute_mirror_target_inner_size(9.0 / 19.5, mon_w, mon_h);
        self.close_dashboard_modals();
        ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(egui::vec2(380.0, 380.0)));
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(target_w, target_h)));
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(format!(
            "Omni-Cute — Multicast {group}"
        )));
        self.set_toast(format!("Đã mở Xem Multicast {group}:{vport}/{aport}"));
    }

    pub(crate) fn dispatch_secure_ui_action(
        &self,
        device_ip: &str,
        action: &str,
        node_id: i32,
        nx: f64,
        ny: f64,
        submit: bool,
        global_action: i32,
        secret: &str,
    ) {
        let Some(cp) = self.continuity.as_ref().map(Arc::clone) else {
            return;
        };
        let peers = cp.get_peers();
        let target = if !device_ip.is_empty() {
            peers
                .iter()
                .find(|p| p.ip == device_ip)
                .map(|p| (p.ip.clone(), p.tcp_port))
                .unwrap_or_else(|| (device_ip.to_string(), CONTINUITY_DEFAULT_PORT))
        } else {
            let active_name = self.active.as_ref().map(|m| m.device.name.as_str()).unwrap_or("");
            let agents: Vec<&PeerInfo> = peers
                .iter()
                .filter(|p| p.role.eq_ignore_ascii_case("agent"))
                .collect();
            if let Some(p) = agents
                .iter()
                .find(|p| !active_name.is_empty() && p.name.eq_ignore_ascii_case(active_name))
            {
                (p.ip.clone(), p.tcp_port)
            } else if agents.len() == 1 {
                (agents[0].ip.clone(), agents[0].tcp_port)
            } else {
                return;
            }
        };
        if target.0.is_empty() || target.0 == "127.0.0.1" {
            return;
        }
        let action_s = action.to_string();
        let secret_s = secret.to_string();
        std::thread::spawn(move || {
            let _ = cp.send_secure_ui_action(
                &target.0,
                target.1.max(1),
                &action_s,
                node_id,
                nx,
                ny,
                submit,
                global_action,
                &secret_s,
            );
        });
    }

    pub(crate) fn toggle_session_multicast(&mut self, enable: bool) {
        let (group, vport, aport) = normalized_multicast_endpoint(&self.prefs);
        let mut toast_msg = None;
        let mut ok_flag = false;

        if let Some(m) = &mut self.active {
            if m.watch_only_multicast || m.mode != ConnectionMode::WifiSmooth {
                return;
            }
            let (Some(vl), Some(al)) = (m.video_listener.clone(), m.audio_listener.clone()) else {
                return;
            };
            let iface_ip = local_ipv4_for_target(&m.device.ip);

            m.mic_capture.take();
            if let Some(vr) = m.video_rx.take() {
                vr.stop();
            }
            let prev_aud_rx = m.audio_rx.take();
            if let Some(ref ar) = prev_aud_rx {
                ar.stop();
            }

            if enable {
                match (
                    UdpVideoReceiver::bind_multicast(&group, vport, &iface_ip, vl.clone()),
                    UdpAudioReceiver::bind_multicast(&group, aport, &iface_ip, al.clone()),
                ) {
                    (Ok(mut vr), Ok(mut ar)) => {
                        if let Some(AudioRxHandle::Udp(old_u)) = prev_aud_rx.as_ref() {
                            ar.copy_peer_addr_from(old_u);
                        }
                        vr.start();
                        ar.start();
                        m.video_rx = Some(VideoRxHandle::Udp(vr));
                        m.audio_rx = Some(AudioRxHandle::Udp(Arc::new(ar)));
                        m.multicast_active_local = true;
                        if let Some(cc) = &m.ctrl {
                            cc.send_set_multicast(true, parse_ipv4_be(&group), vport, aport);
                            cc.send_request_idr();
                        }
                        ok_flag = true;
                        toast_msg = Some(format!("Đã bật Multicast 1→N ({group}:{vport}/{aport})"));
                    }
                    (vid_res, aud_res) => {
                        let err_txt = match (vid_res, aud_res) {
                            (Err(e), _) => e,
                            (_, Err(e)) => e,
                            _ => "unknown error".into(),
                        };
                        if let Ok(mut vr) = UdpVideoReceiver::bind_on_port(m.unicast_vid_port, vl) {
                            vr.start();
                            m.video_rx = Some(VideoRxHandle::Udp(vr));
                        }
                        if let Ok(mut ar) = UdpAudioReceiver::bind_on_port(m.unicast_aud_port, al) {
                            if let Some(AudioRxHandle::Udp(old_u)) = prev_aud_rx.as_ref() {
                                ar.copy_peer_addr_from(old_u);
                            }
                            ar.start();
                            m.audio_rx = Some(AudioRxHandle::Udp(Arc::new(ar)));
                        }
                        m.multicast_active_local = false;
                        toast_msg = Some(format!("Lỗi bật Multicast: {err_txt}"));
                    }
                }
            } else {
                let (vr, ar, new_vport, new_aport) = match (
                    UdpVideoReceiver::bind_on_port(m.unicast_vid_port, vl.clone()),
                    UdpAudioReceiver::bind_on_port(m.unicast_aud_port, al.clone()),
                ) {
                    (Ok(mut vr), Ok(mut ar)) => {
                        let vp = vr.local_port;
                        let ap = ar.local_port;
                        if let Some(AudioRxHandle::Udp(old_u)) = prev_aud_rx.as_ref() {
                            ar.copy_peer_addr_from(old_u);
                        }
                        vr.start();
                        ar.start();
                        (Some(vr), Some(ar), vp, ap)
                    }
                    _ => {
                        let (mut vr_opt, mut vp) = (None, 0u16);
                        if let Ok(mut vr) = UdpVideoReceiver::bind(vl) {
                            vp = vr.local_port;
                            vr.start();
                            vr_opt = Some(vr);
                        }
                        let (mut ar_opt, mut ap) = (None, 0u16);
                        if let Ok(mut ar) = UdpAudioReceiver::bind(al) {
                            ap = ar.local_port;
                            if let Some(AudioRxHandle::Udp(old_u)) = prev_aud_rx.as_ref() {
                                ar.copy_peer_addr_from(old_u);
                            }
                            ar.start();
                            ar_opt = Some(ar);
                        }
                        (vr_opt, ar_opt, vp, ap)
                    }
                };
                if let Some(vr) = vr {
                    m.video_rx = Some(VideoRxHandle::Udp(vr));
                }
                if let Some(ar) = ar {
                    m.audio_rx = Some(AudioRxHandle::Udp(Arc::new(ar)));
                }
                if new_vport > 0 {
                    m.unicast_vid_port = new_vport;
                }
                if new_aport > 0 {
                    m.unicast_aud_port = new_aport;
                }
                m.multicast_active_local = false;
                if let Some(cc) = &m.ctrl {
                    cc.send_set_multicast(false, 0, m.unicast_vid_port, m.unicast_aud_port);
                    cc.send_request_idr();
                }
                ok_flag = true;
                toast_msg = Some("Đã chuyển về Wi-Fi UDP Unicast".into());
            }
        }

        self.prefs.multicast_enabled = if enable { ok_flag } else { false };
        self.store.save_prefs(&self.prefs);
        self.sync_mic_capture();
        if let Some(msg) = toast_msg {
            self.set_toast(msg);
        }
    }

    pub(crate) fn start_mirror_session(&mut self, target: LaunchTarget, ctx: &egui::Context) {
        let (mode, dev, usb_serial_opt) = match target {
            LaunchTarget::Usb(u) => {
                if self.prefs.use_scrcpy_fallback && self.scrcpy_path.is_some() {
                    self.launch_scrcpy_pro(u.serial.clone(), u.display_name(), true);
                    return;
                }
                let sd = SavedDevice {
                    id: u.serial.clone(),
                    name: u.display_name(),
                    ip: String::new(),
                    port: 0,
                    serial: u.serial.clone(),
                    android_version: String::new(),
                    last_seen_ms: 0,
                    online: u.is_ready(),
                };
                (ConnectionMode::Usb, sd, Some(u.serial))
            }
            LaunchTarget::Wifi {
                device,
                reliable_tcp,
            } => {
                if reliable_tcp && self.prefs.use_scrcpy_fallback && self.scrcpy_path.is_some() {
                    self.launch_scrcpy_pro(
                        format_host_port(&device.ip, device.port),
                        device.name.clone(),
                        false,
                    );
                    return;
                }
                let m = if reliable_tcp {
                    ConnectionMode::WifiFull
                } else {
                    ConnectionMode::WifiSmooth
                };
                (m, device, None)
            }
        };

        let gpu_pref = GpuPreference::from_str_pref(&self.prefs.gpu_preference);
        let decoder = match H264Decoder::new(gpu_pref) {
            Ok(d) => Arc::new(d),
            Err(e) => {
                self.set_toast(format!("Lỗi khởi tạo bộ giải mã H.264: {e}"));
                return;
            }
        };

        let audio_player_slot = Arc::new(Mutex::new(
            if self.prefs.media_audio_mode > 0 || self.prefs.call_audio_mode > 0 {
                AudioPlayer::new_with_smooth(self.prefs.smooth_mode)
                    .ok()
                    .map(Arc::new)
            } else {
                None
            },
        ));

        let events = Arc::clone(&self.events);
        let ctx_c = ctx.clone();

        let rtt_ms_atomic = Arc::new(AtomicU32::new(0));
        let abr_enabled_atomic = Arc::new(AtomicBool::new(self.prefs.adaptive_bitrate));
        let ping_tracker = Arc::new(Mutex::new(PingTracker::default()));
        let (vl, ctrl_slot, al) = self.build_video_audio_listeners(
            &decoder,
            &audio_player_slot,
            ctx,
            &rtt_ms_atomic,
            &abr_enabled_atomic,
        );

        let use_local_stream = mode != ConnectionMode::WifiSmooth;
        let prefer_pcm = use_local_stream;

        let (mcast_group, mcast_vport, mcast_aport) = normalized_multicast_endpoint(&self.prefs);
        let mut multicast_active_local = false;

        let (init_udp_vid, init_udp_aud, udp_vid_port, udp_aud_port) = if !use_local_stream {
            if self.prefs.multicast_enabled {
                let vp = probe_ephemeral_udp_port().unwrap_or(0);
                let ap = probe_ephemeral_udp_port().unwrap_or(0);
                let iface_ip = local_ipv4_for_target(&dev.ip);
                match (
                    UdpVideoReceiver::bind_multicast(&mcast_group, mcast_vport, &iface_ip, vl.clone()),
                    UdpAudioReceiver::bind_multicast(&mcast_group, mcast_aport, &iface_ip, al.clone()),
                ) {
                    (Ok(mut vr), Ok(mut ar)) if vp > 0 && ap > 0 => {
                        vr.start();
                        ar.start();
                        multicast_active_local = true;
                        (
                            Some(VideoRxHandle::Udp(vr)),
                            Some(AudioRxHandle::Udp(Arc::new(ar))),
                            vp,
                            ap,
                        )
                    }
                    (vid_res, aud_res) => {
                        let err = match (vid_res, aud_res) {
                            (Err(e), _) => e,
                            (_, Err(e)) => e,
                            _ => "Port probe failed".into(),
                        };
                        self.set_toast(format!("Cảnh báo Multicast fallback sang Unicast: {err}"));
                        let mut vr = match UdpVideoReceiver::bind(vl.clone()) {
                            Ok(rx) => rx,
                            Err(e) => {
                                self.set_toast(format!("Không mở được UDP video port: {e}"));
                                return;
                            }
                        };
                        let uvp = vr.local_port;
                        vr.start();
                        let mut ar = match UdpAudioReceiver::bind(al.clone()) {
                            Ok(rx) => rx,
                            Err(e) => {
                                self.set_toast(format!("Không mở được UDP audio port: {e}"));
                                return;
                            }
                        };
                        let uap = ar.local_port;
                        ar.start();
                        (Some(VideoRxHandle::Udp(vr)), Some(AudioRxHandle::Udp(Arc::new(ar))), uvp, uap)
                    }
                }
            } else {
                let mut vr = match UdpVideoReceiver::bind(vl.clone()) {
                    Ok(rx) => rx,
                    Err(e) => {
                        self.set_toast(format!("Không mở được UDP video port: {e}"));
                        return;
                    }
                };
                let vp = vr.local_port;
                vr.start();

                let mut ar = match UdpAudioReceiver::bind(al.clone()) {
                    Ok(rx) => rx,
                    Err(e) => {
                        self.set_toast(format!("Không mở được UDP audio port: {e}"));
                        return;
                    }
                };
                let ap = ar.local_port;
                ar.start();
                (Some(VideoRxHandle::Udp(vr)), Some(AudioRxHandle::Udp(Arc::new(ar))), vp, ap)
            }
        } else {
            (None, None, 0, 0)
        };

        let ip = dev.ip.clone();
        let port = dev.port;
        let prefs = self.prefs.clone();
        let v7_prefs = self.v7_prefs.clone();
        let (mon_w, mon_h) = ctx
            .input(|i| i.viewport().monitor_size.map(|s| (s.x, s.y)))
            .unwrap_or((1512.0, 982.0));
        let (target_win_w, target_win_h) = match prefs.orientation_mode as i32 {
            ORIENT_FORCE_LANDSCAPE | ORIENT_FORCE_REV_LANDSCAPE => {
                crate::ui_mirror::compute_mirror_target_inner_size(16.0 / 9.0, mon_w, mon_h)
            }
            _ => crate::ui_mirror::compute_mirror_target_inner_size(9.0 / 19.5, mon_w, mon_h),
        };
        self.close_dashboard_modals();
        let ppp = ctx.pixels_per_point();
        let init_w = (((target_win_w - 4.0) * ppp).round() as i32).clamp(480, 2560) & !1;
        let init_h = (((target_win_h - 36.0) * ppp).round() as i32).clamp(480, 2560) & !1;

        let mut init_stats = TransportStats::default();
        if mode == ConnectionMode::WifiSmooth {
            init_stats.applied_bitrate_kbps = (prefs.bitrate_bps / 1000) as u32;
            init_stats.fec_level = 1;
            init_stats.multicast_active = multicast_active_local;
            if multicast_active_local {
                init_stats.multicast_video_port = mcast_vport;
                init_stats.multicast_group_ipv4_be = parse_ipv4_be(&mcast_group);
            }
        }

        self.connect_gen = self.connect_gen.wrapping_add(1);
        let my_gen = self.connect_gen;
        self.active = Some(ActiveMirror {
            connect_gen: my_gen,
            device: dev.clone(),
            mode,
            watch_only_multicast: false,
            prefer_pcm,
            status: match mode {
                ConnectionMode::Usb => format!("Đang kết nối USB tới {}...", dev.name),
                ConnectionMode::WifiSmooth => format!(
                    "Đang kết nối Wi-Fi Mượt tới {}...",
                    format_host_port(&dev.ip, dev.port)
                ),
                ConnectionMode::WifiFull => format!(
                    "Đang kết nối Wi-Fi TCP Đầy đủ tới {}...",
                    format_host_port(&dev.ip, dev.port)
                ),
            },
            connected: false,
            adb: None,
            ctrl: None,
            video_rx: init_udp_vid,
            audio_rx: init_udp_aud,
            video_listener: Some(Arc::clone(&vl)),
            audio_listener: Some(Arc::clone(&al)),
            unicast_vid_port: udp_vid_port,
            unicast_aud_port: udp_aud_port,
            multicast_active_local,
            audio_player_slot,
            mic_capture: None,
            shell_stream: None,
            decoder,
            video_w: init_w,
            video_h: init_h,
            source_rotation: 0,
            telemetry: VideoTelemetry::default(),
            transport_stats: init_stats,
            audio_status: AudioStatus::default(),
            device_health: None,
            last_haptic: None,
            last_haptic_trigger: Instant::now() - Duration::from_secs(1),
            secure_ui: None,
            secure_ui_pinned: false,
            secure_ui_dismissed: false,
            last_health_sensitive: false,
            secure_secret_draft: String::new(),
            secure_target_node: -1,
            rtt_ms: 0,
            abr_enabled_atomic: Arc::clone(&abr_enabled_atomic),
            ping_tracker: Arc::clone(&ping_tracker),
            pixel_screen_on: !prefs.turn_screen_off,
            show_audio_popover: false,
            show_orient_popover: false,
            show_settings_popover: false,
            show_files_modal: false,
            files_tab_apps: false,
            app_search: String::new(),
            pending_uninstall_pkg: None,
            is_fullscreen: false,
            restore_pin_after_fs: self.prefs.always_on_top,
            last_os_fullscreen: None,
            last_toolbar_reveal: Instant::now(),
            toolbar_alpha: 1.0,
            pending_launch_pkg: None,
            quick_text_draft: String::new(),
            current_dir: "/sdcard/Download".into(),
            remote_files: Vec::new(),
            vm_apps: Vec::new(),
            pointer_down: false,
            last_touch_nx: 32768,
            last_touch_ny: 32768,
            pinch_active: false,
            last_pinch_dist: 8000.0,
            pinch_dots: None,
            pinch_idle_frames: 0,
            pinch_last_zoom_at: None,
            last_keepalive: Instant::now(),
            last_ping: Instant::now(),
            last_sent_vm_dims: if prefs.fit_vm_display {
                crate::ui_mirror::align_vm_display_dims_for_orient(
                    init_w,
                    init_h,
                    prefs.orientation_mode as i32,
                )
            } else {
                (0, 0)
            },
            last_resize_check: Instant::now(),
            last_fitted_aspect: 0.0,
            virtual_display_active: false,
            active_camera_mode: v7_prefs.virtual_camera_mode,
            active_video_codec: VideoCodec::H264,
            gamepad: GamepadState::with_active(v7_prefs.gamepad_enabled),
            last_gap_shot_sync: Instant::now(),
        });

        ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(egui::vec2(380.0, 380.0)));
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
            target_win_w,
            target_win_h,
        )));
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(format!(
            "Omni-Cute — {}",
            dev.name
        )));

        let rtt_for_cl = Arc::clone(&rtt_ms_atomic);
        let ping_for_cl = Arc::clone(&ping_tracker);
        let mcast_group_arg = mcast_group.clone();
        std::thread::spawn(move || {
            let emit_status = |msg: String| {
                events.lock().unwrap().push_back(UiEvent::Status(msg));
                ctx_c.request_repaint();
            };

            let adb: AdbSession = if let Some(serial) = usb_serial_opt {
                emit_status(format!("Đang mở USB ADB ({serial})..."));
                match AdbHostClient::connect(&serial) {
                    Ok(c) => AdbSession::Usb(Arc::new(c)),
                    Err(e) => {
                        events.lock().unwrap().push_back(UiEvent::SessionError {
                            connect_gen: my_gen,
                            msg: e.to_string(),
                        });
                        ctx_c.request_repaint();
                        return;
                    }
                }
            } else {
                let target = format_host_port(&ip, port);
                emit_status(format!("Đang kết nối ADB tới {target}..."));
                let wait_ev = Arc::clone(&events);
                let wait_ctx = ctx_c.clone();
                let wait_cb = move || {
                    wait_ev.lock().unwrap().push_back(UiEvent::Status(
                        "Đang chờ xác nhận RSA trên điện thoại (bấm Luôn cho phép)...".into(),
                    ));
                    wait_ctx.request_repaint();
                };
                match connect_wifi_preferred(&ip, port, Duration::from_secs(20), Some(&wait_cb)) {
                    Ok(s) => s,
                    Err(e) => {
                        events.lock().unwrap().push_back(UiEvent::SessionError {
                            connect_gen: my_gen,
                            msg: e,
                        });
                        ctx_c.request_repaint();
                        return;
                    }
                }
            };

            let serial_prop = adb
                .exec_shell("getprop ro.serialno", Duration::from_secs(2))
                .unwrap_or_default()
                .trim()
                .to_string();
            let model = adb
                .exec_shell("getprop ro.product.model", Duration::from_secs(2))
                .unwrap_or_default()
                .trim()
                .to_string();
            let release = adb
                .exec_shell("getprop ro.build.version.release", Duration::from_secs(2))
                .unwrap_or_default()
                .trim()
                .to_string();
            if !ip.is_empty() && port > 0 {
                DeviceStore::open_default()
                    .upsert_device_with_serial(&model, &ip, port, &release, &serial_prop);
            }

            emit_status("Đang nạp engine Omni-Cute v6.0...".into());
            let _ = adb.exec_shell(
                "pkill -f '[u]dp-mirror-server-rust\\.jar' || true",
                Duration::from_secs(3),
            );
            if let Err(e) = adb.push_file_sync(
                EMBEDDED_SERVER_JAR,
                "/data/local/tmp/udp-mirror-server-rust.jar",
                0o644,
            ) {
                events
                    .lock()
                    .unwrap()
                    .push_back(UiEvent::SessionError {
                        connect_gen: my_gen,
                        msg: format!("Push server.jar lỗi: {e}"),
                    });
                ctx_c.request_repaint();
                return;
            }
            let _ = adb.exec_shell("input keyevent KEYCODE_WAKEUP", Duration::from_secs(2));

            let sock_name = format!("udpmirror_{}", std::process::id());
            let turn_off_arg = if prefs.turn_screen_off { "1" } else { "0" };
            let audio_flags: u32 = (if prefs.mic_uplink_enabled { AUDIO_FLAG_MIC_UPLINK } else { 0 })
                | (if prefer_pcm { AUDIO_FLAG_PREFER_PCM } else { 0 })
                | AUDIO_FLAG_AUTO_CALL_DETECT
                | (if prefs.prefer_bt_hfp { AUDIO_FLAG_PREFER_BT_HFP } else { 0 })
                | (if prefs.keep_system_audio_on_source { AUDIO_FLAG_KEEP_SYSTEM_ON_SOURCE } else { 0 });
            let orient_arg = format!(
                "orient={},{}",
                prefs.orientation_mode,
                if prefs.force_ignore_app_orient { 1 } else { 0 }
            );
            let audio_mode_arg = format!(
                "audio_mode={},{},{},{}",
                prefs.media_audio_mode,
                prefs.call_audio_mode,
                prefs.audio_sync_delay_ms.clamp(0, 150),
                audio_flags
            );

            let mut cmd = match mode {
                ConnectionMode::Usb => format!(
                    "shell:CLASSPATH=/data/local/tmp/udp-mirror-server-rust.jar app_process / local.mike.udpmirror.Server local 0 localabstract:{sock_name} 0 28000000 60 {turn_off_arg}"
                ),
                ConnectionMode::WifiFull => format!(
                    "shell:CLASSPATH=/data/local/tmp/udp-mirror-server-rust.jar app_process / local.mike.udpmirror.Server local 0 localabstract:{sock_name} 0 16000000 60 {turn_off_arg}"
                ),
                ConnectionMode::WifiSmooth => {
                    let local_ip = local_ipv4_for_target(&ip);
                    let abr_arg = if prefs.adaptive_bitrate { "1" } else { "0" };
                    let mcast_arg = if multicast_active_local {
                        format!(" mcast={mcast_group_arg}:{mcast_vport}:{mcast_aport}")
                    } else {
                        String::new()
                    };
                    format!(
                        "shell:CLASSPATH=/data/local/tmp/udp-mirror-server-rust.jar app_process / local.mike.udpmirror.Server {local_ip} {udp_vid_port} localabstract:{sock_name} {} {} 60 {turn_off_arg} audio_port={udp_aud_port} abr={abr_arg}{mcast_arg}",
                        prefs.max_size, prefs.bitrate_bps
                    )
                }
            };
            if prefs.fit_vm_display {
                let (vm_w, vm_h) = match prefs.orientation_mode as i32 {
                    ORIENT_FORCE_LANDSCAPE | ORIENT_FORCE_REV_LANDSCAPE => {
                        (init_w.max(init_h), init_w.min(init_h))
                    }
                    ORIENT_FORCE_PORTRAIT | ORIENT_FORCE_REV_PORTRAIT => {
                        (init_w.min(init_h), init_w.max(init_h))
                    }
                    _ => (init_w, init_h),
                };
                cmd.push_str(&format!(" {vm_w}x{vm_h} 420"));
            }
            cmd.push(' ');
            cmd.push_str(&audio_mode_arg);
            cmd.push(' ');
            cmd.push_str(&orient_arg);
            for arg in v7_prefs.server_launch_args() {
                cmd.push(' ');
                cmd.push_str(&arg);
            }

            let shell = match adb.open_stream(&cmd, Duration::from_secs(5)) {
                Ok(s) => s,
                Err(e) => {
                    events
                        .lock()
                        .unwrap()
                        .push_back(UiEvent::SessionError {
                            connect_gen: my_gen,
                            msg: format!("Mở server shell lỗi: {e}"),
                        });
                    ctx_c.request_repaint();
                    return;
                }
            };

            let server_log = Arc::new(Mutex::new(String::new()));
            let shell_exited = Arc::new(AtomicBool::new(false));
            {
                let shell_watch = shell.clone();
                let log_ref = Arc::clone(&server_log);
                let exited_ref = Arc::clone(&shell_exited);
                std::thread::spawn(move || {
                    let mut buf = [0u8; 1024];
                    while let Ok(n) = shell_watch.read_bytes(&mut buf) {
                        if n == 0 {
                            break;
                        }
                        let chunk = String::from_utf8_lossy(&buf[..n]);
                        let mut g = log_ref.lock().unwrap();
                        if g.len() < 1024 {
                            let remain = 1024 - g.len();
                            if chunk.len() <= remain {
                                g.push_str(&chunk);
                            } else {
                                let mut cut = remain;
                                while cut > 0 && !chunk.is_char_boundary(cut) {
                                    cut -= 1;
                                }
                                g.push_str(&chunk[..cut]);
                            }
                        }
                    }
                    exited_ref.store(true, Ordering::SeqCst);
                });
            }

            let ctrl_deadline = Instant::now() + Duration::from_secs(10);
            let mut ctrl_stream_opt = None;
            let mut last_ctrl_err = String::new();
            while Instant::now() < ctrl_deadline {
                match adb.open_localabstract_with_retry(&sock_name, Duration::from_millis(750)) {
                    Ok(s) => {
                        ctrl_stream_opt = Some(s);
                        break;
                    }
                    Err(e) => {
                        last_ctrl_err = e.to_string();
                        if shell_exited.load(Ordering::SeqCst) {
                            break;
                        }
                    }
                }
            }
            let ctrl_stream = match ctrl_stream_opt {
                Some(s) => s,
                None => {
                    let extra = server_log.lock().unwrap().trim().to_string();
                    let died = if shell_exited.load(Ordering::SeqCst) {
                        " (server đã thoát)"
                    } else {
                        ""
                    };
                    let msg = if extra.is_empty() {
                        format!("Kết nối control localabstract lỗi{died}: {last_ctrl_err}")
                    } else {
                        format!("Kết nối control localabstract lỗi{died}: {last_ctrl_err}\nServer: {extra}")
                    };
                    events.lock().unwrap().push_back(UiEvent::SessionError {
                        connect_gen: my_gen,
                        msg,
                    });
                    ctx_c.request_repaint();
                    return;
                }
            };

            let (stream_vid_rx, stream_aud_rx) = if use_local_stream {
                let vid_rx = match adb.open_localabstract_raw_with_retry(
                    &format!("{sock_name}_vid"),
                    Duration::from_secs(8),
                ) {
                    Ok(vs) => Some(VideoRxHandle::Stream(StreamVideoReceiver::start(vs, vl.clone()))),
                    Err(e) => {
                        let extra = server_log.lock().unwrap().trim().to_string();
                        let msg = if extra.is_empty() {
                            format!("Kết nối video stream lỗi: {e}")
                        } else {
                            format!("Kết nối video stream lỗi: {e}\nServer: {extra}")
                        };
                        events.lock().unwrap().push_back(UiEvent::SessionError {
                            connect_gen: my_gen,
                            msg,
                        });
                        ctx_c.request_repaint();
                        return;
                    }
                };
                let aud_rx = adb
                    .open_localabstract_raw_with_retry(
                        &format!("{sock_name}_aud"),
                        Duration::from_secs(3),
                    )
                    .ok()
                    .map(|as_| AudioRxHandle::Stream(Arc::new(StreamAudioReceiver::start(as_, al.clone()))));
                (vid_rx, aud_rx)
            } else {
                (None, None)
            };

            struct CL {
                connect_gen: u64,
                events: Arc<Mutex<VecDeque<UiEvent>>>,
                ctx: egui::Context,
                rtt_ms: Arc<AtomicU32>,
                ping_tracker: Arc<Mutex<PingTracker>>,
            }
            impl ControlListener for CL {
                fn on_clipboard(&self, text: String) {
                    self.events
                        .lock()
                        .unwrap()
                        .push_back(UiEvent::RemoteClipboard(text));
                    self.ctx.request_repaint();
                }
                fn on_pong(&self, seq: i32) {
                    if let Some((rtt, is_manual)) = self.ping_tracker.lock().unwrap().complete(seq) {
                        self.rtt_ms.store(rtt as u32, Ordering::Relaxed);
                        self.events.lock().unwrap().push_back(UiEvent::RttUpdated {
                            rtt_ms: rtt,
                            manual_seq: if is_manual { Some(seq) } else { None },
                        });
                    } else {
                        self.events.lock().unwrap().push_back(UiEvent::RttUpdated {
                            rtt_ms: self.rtt_ms.load(Ordering::Relaxed).min(65535) as u16,
                            manual_seq: Some(seq),
                        });
                    }
                    self.ctx.request_repaint();
                }
                fn on_disconnected(&self) {
                    self.events.lock().unwrap().push_back(UiEvent::SessionError {
                        connect_gen: self.connect_gen,
                        msg: "Kết nối điều khiển đã ngắt.".into(),
                    });
                    self.ctx.request_repaint();
                }
                fn on_audio_status(&self, status: AudioStatus) {
                    self.events
                        .lock()
                        .unwrap()
                        .push_back(UiEvent::AudioStatusUpdated(status));
                    self.ctx.request_repaint();
                }
                fn on_transport_stats(&self, stats: TransportStats) {
                    self.events
                        .lock()
                        .unwrap()
                        .push_back(UiEvent::TransportStatsUpdated(stats));
                    self.ctx.request_repaint();
                }
                fn on_haptic(&self, event: HapticEvent) {
                    self.events
                        .lock()
                        .unwrap()
                        .push_back(UiEvent::HapticTriggered(event));
                    self.ctx.request_repaint();
                }
                fn on_device_health(&self, health: DeviceHealth) {
                    self.events
                        .lock()
                        .unwrap()
                        .push_back(UiEvent::DeviceHealthUpdated(health));
                    self.ctx.request_repaint();
                }
            }

            let ctrl = Arc::new(ControlClient::start(
                ctrl_stream,
                Some(Arc::new(CL {
                    connect_gen: my_gen,
                    events: Arc::clone(&events),
                    ctx: ctx_c.clone(),
                    rtt_ms: rtt_for_cl,
                    ping_tracker: ping_for_cl,
                })),
            ));
            *ctrl_slot.lock().unwrap() = Some(Arc::clone(&ctrl));
            ctrl.send_set_video_codec(v7_prefs.video_codec_mode, v7_prefs.feature_mask());
            ctrl.send_set_thermal_policy(
                v7_prefs.thermal_cap_tenths_c,
                if v7_prefs.vrr_idle_enabled { 1 } else { 0 },
            );
            if !v7_prefs.relay_target.trim().is_empty() {
                if let Ok(ep) = RelayEndpoint::parse(&v7_prefs.relay_target) {
                    let ip_be = parse_ipv4_be(&ep.host);
                    if ip_be != 0 {
                        ctrl.send_set_relay_target(ip_be, ep.port);
                    }
                }
            }
            if prefs.turn_screen_off {
                ctrl.send_screen_power(false);
            }
            ctrl.send_request_idr();

            if let Ok(files) = adb.list_dir_sync("/sdcard/Download") {
                events.lock().unwrap().push_back(UiEvent::VmFiles {
                    dir: "/sdcard/Download".into(),
                    files,
                });
            }

            events.lock().unwrap().push_back(UiEvent::SessionConnected {
                connect_gen: my_gen,
                adb,
                ctrl,
                video_rx: stream_vid_rx,
                audio_rx: stream_aud_rx,
                shell_stream: shell,
                model,
                release,
            });
            ctx_c.request_repaint();
        });
    }

    pub(crate) fn ensure_audio_player_if_needed(&mut self) {
        let want = self.prefs.media_audio_mode > 0 || self.prefs.call_audio_mode > 0;
        let Some(m) = &self.active else { return; };
        let mut slot = m.audio_player_slot.lock().unwrap();
        if !want {
            *slot = None;
            return;
        }
        if slot.is_none() {
            if let Ok(p) = AudioPlayer::new_with_smooth(self.prefs.smooth_mode) {
                *slot = Some(Arc::new(p));
            }
        }
    }

    pub(crate) fn sync_audio_config(&mut self) {
        self.ensure_audio_player_if_needed();
        let Some(m) = &self.active else { return; };
        if let Some(cc) = &m.ctrl {
            cc.send_audio_config(
                self.prefs.media_audio_mode as i32,
                self.prefs.call_audio_mode as i32,
                self.prefs.audio_sync_delay_ms,
                self.prefs.mic_uplink_enabled,
                m.prefer_pcm,
                true,
                self.prefs.prefer_bt_hfp,
                self.prefs.keep_system_audio_on_source,
            );
        }
    }

    pub(crate) fn sync_mic_capture(&mut self) {
        let want_mic = self.prefs.mic_uplink_enabled;
        let mut toast_msg: Option<String> = None;
        if let Some(m) = &mut self.active {
            if want_mic && m.connected && m.mic_capture.is_none() {
                if let Some(arx) = m.audio_rx.clone() {
                    let use_adpcm = !m.prefer_pcm;
                    let seq = Arc::new(AtomicU32::new(1));
                    let t0 = Instant::now();
                    match MicCapture::start(move |pcm| {
                        let s = seq.fetch_add(1, Ordering::Relaxed);
                        let pts = t0.elapsed().as_millis() as u32;
                        arx.send_uplink(s, pts, pcm, 16_000, 1, use_adpcm);
                    }) {
                        Ok(cap) => {
                            toast_msg = Some(format!("Đang truyền mic: {}", cap.backend_label()));
                            m.mic_capture = Some(cap);
                        }
                        Err(e) => {
                            toast_msg = Some(format!("Không mở được micro desktop: {e}"));
                        }
                    }
                }
            } else if !want_mic && m.mic_capture.is_some() {
                m.mic_capture.take();
            }
        }
        if let Some(msg) = toast_msg {
            self.set_toast(msg);
        }
    }

    fn next_omnidrop_id(&mut self) -> u64 {
        let id = self.next_card_id;
        self.next_card_id = self.next_card_id.wrapping_add(1);
        id
    }

    pub(crate) fn retire_texture(&mut self, tex: Option<egui::TextureHandle>) {
        if let Some(t) = tex {
            self.retired_textures.push((t, 2));
        }
    }

    pub(crate) fn retire_notif(&mut self, mut n: MirroredNotif) {
        self.retire_texture(n.icon_tex.take());
    }

    pub(crate) fn retire_omnidrop_card(&mut self, card: &mut OmniDropCard) {
        match &mut card.kind {
            OmniDropKind::File { thumb, .. } | OmniDropKind::ImageClip { thumb, .. } => {
                self.retire_texture(thumb.take());
            }
            OmniDropKind::Url { .. } => {}
        }
    }

    pub(crate) fn tick_retired_textures(&mut self) {
        self.retired_textures.retain_mut(|(_, ttl)| {
            if *ttl == 0 {
                false
            } else {
                *ttl -= 1;
                true
            }
        });
    }

    pub(crate) fn retain_notifs_except_key(&mut self, notif_key: &str) {
        let old = std::mem::take(&mut self.notifications);
        for n in old {
            if n.payload.notif_key == notif_key {
                self.retire_notif(n);
            } else {
                self.notifications.push_back(n);
            }
        }
    }

    pub(crate) fn remove_notif_at(&mut self, idx: usize) {
        if let Some(n) = self.notifications.remove(idx) {
            self.retire_notif(n);
        }
    }

    pub(crate) fn clear_all_mirrored_notifs(&mut self) {
        let old = std::mem::take(&mut self.notifications);
        let mut dismiss_targets: Vec<(String, Option<(String, u16)>)> = Vec::new();
        for mut n in old {
            if !n.payload.notif_key.is_empty() {
                let key = n.payload.notif_key.clone();
                if let Some(m) = &self.active {
                    if let Some(cc) = &m.ctrl {
                        cc.send_dismiss_notif(&key);
                    }
                }
                let matched = self.resolve_peer_for_notif(&n.payload);
                dismiss_targets.push((key, matched));
            }
            self.retire_texture(n.icon_tex.take());
        }
        if !dismiss_targets.is_empty() {
            if let Some(cp) = &self.continuity {
                let cp = Arc::clone(cp);
                std::thread::spawn(move || {
                    let fallback_peers = cp.get_peers();
                    for (key, matched) in dismiss_targets {
                        if let Some((ip, port)) = matched {
                            let _ = cp.send_notif_remove(&ip, port, &key);
                        } else {
                            for p in &fallback_peers {
                                let _ = cp.send_notif_remove(&p.ip, p.tcp_port, &key);
                            }
                        }
                    }
                });
            }
        }
    }

    pub(crate) fn remove_omnidrop_card_by_id(&mut self, id: u64) {
        let old = std::mem::take(&mut self.omnidrop_cards);
        for mut c in old {
            if c.id == id {
                self.retire_omnidrop_card(&mut c);
            } else {
                self.omnidrop_cards.push_back(c);
            }
        }
    }

    pub(crate) fn pop_front_omnidrop_card(&mut self) {
        if let Some(mut c) = self.omnidrop_cards.pop_front() {
            self.retire_omnidrop_card(&mut c);
        }
    }

    fn push_omnidrop_card(&mut self, from_name: String, kind: OmniDropKind) {
        let id = self.next_omnidrop_id();
        self.omnidrop_cards.push_front(OmniDropCard {
            id,
            from_name,
            received_at: Instant::now(),
            kind,
        });
        while self.omnidrop_cards.len() > 20 {
            if let Some(mut old) = self.omnidrop_cards.pop_back() {
                self.retire_omnidrop_card(&mut old);
            }
        }
    }

    fn resolve_peer_for_notif(&self, n: &NotificationPayload) -> Option<(String, u16)> {
        if let Some(p) = self.continuity_peers.iter().find(|p| {
            (!n.id.is_empty() && p.id == n.id)
                || (!n.from_ip.is_empty() && p.ip == n.from_ip)
                || (!n.adb_host.is_empty() && p.ip == n.adb_host)
        }) {
            return Some((p.ip.clone(), p.tcp_port));
        }
        let host = if !n.from_ip.is_empty() {
            n.from_ip.clone()
        } else {
            n.adb_host.clone()
        };
        if !host.is_empty() {
            Some((host, CONTINUITY_DEFAULT_PORT))
        } else {
            None
        }
    }

    pub(crate) fn open_app_from_notif(&mut self, payload: NotificationPayload, ctx: &egui::Context) {
        let target_host = if !payload.adb_host.is_empty() {
            payload.adb_host.clone()
        } else {
            payload.from_ip.clone()
        };
        let target_port = if payload.adb_port > 0 {
            payload.adb_port
        } else {
            5555
        };

        let peer_target = self.resolve_peer_for_notif(&payload);
        let launched_msg = if let Some(m) = &self.active {
            let matches_active = m.connected
                && !m.watch_only_multicast
                && (target_host.is_empty()
                    || m.device.ip == target_host
                    || (m.mode == ConnectionMode::Usb
                        && (payload.from_name.is_empty()
                            || m.device.name.eq_ignore_ascii_case(&payload.from_name))));
            if matches_active {
                let app_label = if payload.app_name.is_empty() {
                    payload.pkg.clone()
                } else {
                    payload.app_name.clone()
                };
                if let (Some(cp), Some((ip, port))) = (&self.continuity, peer_target) {
                    if !payload.notif_key.is_empty() {
                        let cp = Arc::clone(cp);
                        let cc_opt = m.ctrl.clone();
                        let nk = payload.notif_key.clone();
                        let pkg = payload.pkg.clone();
                        std::thread::spawn(move || {
                            if cp.send_notif_action(&ip, port, &nk, &pkg, "open", None).is_err() {
                                if let Some(cc) = cc_opt {
                                    cc.send_launch_package(&pkg, Some(nk.as_str()));
                                }
                            }
                        });
                        Some(format!("Đang mở {} trên {}", app_label, m.device.name))
                    } else if let Some(cc) = &m.ctrl {
                        cc.send_launch_package(&payload.pkg, None);
                        Some(format!("Đang mở {} trên {}", app_label, m.device.name))
                    } else {
                        None
                    }
                } else if let Some(cc) = &m.ctrl {
                    cc.send_launch_package(
                        &payload.pkg,
                        if payload.notif_key.is_empty() {
                            None
                        } else {
                            Some(payload.notif_key.as_str())
                        },
                    );
                    Some(format!("Đang mở {} trên {}", app_label, m.device.name))
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };
        if let Some(msg) = launched_msg {
            self.set_toast(msg);
            return;
        }

        if target_host.is_empty() {
            self.set_toast("Không tìm thấy địa chỉ ADB của thiết bị để mở app");
            return;
        }

        let dev = self
            .devices
            .iter()
            .find(|d| d.ip == target_host)
            .cloned()
            .unwrap_or_else(|| SavedDevice {
                id: format_host_port(&target_host, target_port),
                name: if payload.from_name.is_empty() {
                    format!("Android ({target_host})")
                } else {
                    payload.from_name.clone()
                },
                ip: target_host.clone(),
                port: target_port,
                serial: String::new(),
                android_version: String::new(),
                last_seen_ms: 0,
                online: true,
            });
        let reliable_tcp = ConnectionMode::from_pref(&self.prefs.connection_mode) == ConnectionMode::WifiFull;
        self.start_mirror_session(
            LaunchTarget::Wifi {
                device: dev,
                reliable_tcp,
            },
            ctx,
        );
        if let Some(m) = &mut self.active {
            m.pending_launch_pkg = Some((payload.pkg, payload.notif_key));
        }
    }

    pub(crate) fn dismiss_mirrored_notif(&mut self, notif_key: &str) {
        let matched = self
            .notifications
            .iter()
            .find(|n| n.payload.notif_key == notif_key)
            .map(|n| self.resolve_peer_for_notif(&n.payload))
            .flatten();
        self.retain_notifs_except_key(notif_key);
        if let Some(m) = &self.active {
            if let Some(cc) = &m.ctrl {
                cc.send_dismiss_notif(notif_key);
            }
        }
        if let Some(cp) = &self.continuity {
            let cp = Arc::clone(cp);
            let key = notif_key.to_string();
            if let Some((ip, port)) = matched {
                std::thread::spawn(move || {
                    let _ = cp.send_notif_remove(&ip, port, &key);
                });
            } else {
                cp.broadcast_notif_remove(&key);
            }
        }
    }

    pub(crate) fn send_reply_for_notif(&mut self, notif_key: &str, reply_text: &str) {
        let trimmed = reply_text.trim();
        if trimmed.is_empty() {
            return;
        }
        let target = self
            .notifications
            .iter()
            .find(|n| n.payload.notif_key == notif_key)
            .and_then(|n| {
                self.resolve_peer_for_notif(&n.payload)
                    .map(|(ip, port)| (ip, port, n.payload.pkg.clone(), n.payload.app_name.clone()))
            });
        let Some((ip, port, pkg, app_name)) = target else {
            self.set_toast("Không tìm thấy peer OmniAgent để gửi trả lời");
            return;
        };
        if let Some(cp) = &self.continuity {
            let cp = Arc::clone(cp);
            let nk = notif_key.to_string();
            let txt = trimmed.to_string();
            let ev = Arc::clone(&self.events);
            let ctx = self.ctx_ref.clone();
            let label = if app_name.is_empty() { pkg.clone() } else { app_name };
            std::thread::spawn(move || {
                let (ok, msg) = match cp.send_notif_action(&ip, port, &nk, &pkg, "reply", Some(&txt)) {
                    Ok(()) => (true, format!("Đã gửi trả lời nhanh tới {label}")),
                    Err(e) => (false, format!("Lỗi gửi trả lời: {e}")),
                };
                ev.lock().unwrap().push_back(UiEvent::NotifReplyResult {
                    notif_key: nk,
                    ok,
                    msg,
                });
                if let Some(c) = ctx {
                    c.request_repaint();
                }
            });
        }
    }

    pub(crate) fn send_clipboard_image_now(&mut self, target_peer: Option<(String, u16, String)>) {
        let Some(cp) = &self.continuity else {
            self.set_toast("Continuity chưa sẵn sàng");
            return;
        };
        let Some(cb) = &mut self.clipboard else {
            self.set_toast("Không truy cập được clipboard hệ thống");
            return;
        };
        let Ok(img) = cb.get_image() else {
            self.set_toast("Clipboard hiện tại không chứa ảnh");
            return;
        };
        if img.width == 0 || img.height == 0 || img.width * img.height > 4096 * 4096 {
            self.set_toast("Ảnh clipboard không hợp lệ hoặc quá lớn");
            return;
        }
        let rgba = img.bytes.into_owned();
        let w = img.width as u32;
        let h = img.height as u32;
        self.last_synced_image_hash = hash_rgba(img.width, img.height, &rgba);

        let cp = Arc::clone(cp);
        let ev = Arc::clone(&self.events);
        let ctx = self.ctx_ref.clone();
        std::thread::spawn(move || {
            let msg = match encode_rgba_to_png(&rgba, w, h) {
                Ok(png) => {
                    if let Some((ip, port, pname)) = target_peer {
                        match cp.send_image_clipboard(&ip, port, &png, w, h) {
                            Ok(()) => format!("Đã gửi ảnh clipboard ({w}×{h}) -> {pname}"),
                            Err(e) => format!("Lỗi gửi ảnh clipboard: {e}"),
                        }
                    } else {
                        cp.broadcast_image_clipboard(&png, w, h);
                        format!("Đã phát ảnh clipboard ({w}×{h}) tới các máy LAN")
                    }
                }
                Err(e) => format!("Lỗi nén PNG clipboard: {e}"),
            };
            ev.lock().unwrap().push_back(UiEvent::Status(msg));
            if let Some(c) = ctx {
                c.request_repaint();
            }
        });
    }

    fn drain_events(&mut self, ctx: &egui::Context) {
        let pending: Vec<UiEvent> = {
            let mut g = self.events.lock().unwrap();
            g.drain(..).collect()
        };
        for ev in pending {
            match ev {
                UiEvent::Status(msg) => {
                    if let Some(m) = &mut self.active {
                        m.status = msg.clone();
                    }
                    self.set_toast(msg);
                }
                UiEvent::QrPairStatus {
                    session_id,
                    busy,
                    ok,
                    msg,
                    auto_close,
                } => {
                    if session_id == self.qr_session_id {
                        self.qr_busy = busy;
                        self.qr_paired_ok = ok;
                        self.qr_status = msg.clone();
                        if auto_close {
                            self.show_qr_modal = false;
                            self.show_manual_code_modal = false;
                            self.qr_poll_active.store(false, Ordering::SeqCst);
                            self.trigger_device_probe(true);
                            self.set_toast(msg);
                        }
                    }
                }
                UiEvent::AwdlStatus(on) => {
                    self.awdl_active.store(on, Ordering::Relaxed);
                }
                UiEvent::SessionConnected {
                    connect_gen,
                    adb,
                    ctrl,
                    video_rx,
                    audio_rx,
                    shell_stream,
                    model,
                    release,
                } => {
                    let matches_active = self
                        .active
                        .as_ref()
                        .map(|m| m.connect_gen == connect_gen)
                        .unwrap_or(false);
                    if !matches_active {
                        ctrl.send_stop_and_close();
                        if let Some(vr) = video_rx {
                            vr.stop();
                        }
                        if let Some(ar) = audio_rx {
                            ar.stop();
                        }
                        shell_stream.close();
                        adb.close();
                        continue;
                    }
                    let mut qa_action_to_run: Option<String> = None;
                    #[cfg(feature = "gap-agent")]
                    let mut connected_snap: Option<(SavedDevice, Arc<ControlClient>)> = None;
                    if let Some(m) = &mut self.active {
                        m.adb = Some(adb.clone());
                        m.ctrl = Some(Arc::clone(&ctrl));
                        if video_rx.is_some() {
                            m.video_rx = video_rx;
                        }
                        if audio_rx.is_some() {
                            m.audio_rx = audio_rx;
                        }
                        m.shell_stream = Some(shell_stream);
                        m.connected = true;
                        if !model.is_empty() {
                            m.device.name = model;
                        }
                        if !release.is_empty() {
                            m.device.android_version = format!("Android {release}");
                        }
                        m.status = "Đang trình chiếu".into();
                        if let Some((msg, _)) = &self.toast {
                            if msg.starts_with("Đang ") {
                                self.toast = None;
                            }
                        }
                        if let Some((pkg, nk)) = m.pending_launch_pkg.take() {
                            ctrl.send_launch_package(
                                &pkg,
                                if nk.is_empty() { None } else { Some(nk.as_str()) },
                            );
                        }
                        qa_action_to_run = self.qa_panel_pending.take();
                        #[cfg(feature = "gap-agent")]
                        {
                            connected_snap = Some((m.device.clone(), Arc::clone(&ctrl)));
                        }
                    }
                    #[cfg(feature = "gap-agent")]
                    if let Some((dev_snap, c_arc)) = connected_snap {
                        let gap_id = gap_device_key(&dev_snap);
                        self.gap_host.sync_devices(&[dev_snap]);
                        self.gap_host.attach_control(&gap_id, c_arc);
                    }
                    self.sync_mic_capture();
                    if let Some(qa) = qa_action_to_run {
                        self.trigger_qa_mirror_panel(&qa, ctx);
                    }
                }
                UiEvent::SessionError { connect_gen, msg } => {
                    let matches_active = self
                        .active
                        .as_ref()
                        .map(|m| m.connect_gen == connect_gen)
                        .unwrap_or(false);
                    if !matches_active {
                        continue;
                    }
                    if let Some(m) = &mut self.active {
                        m.connected = false;
                        m.pointer_down = false;
                        m.pinch_active = false;
                        m.pinch_last_zoom_at = None;
                        m.mic_capture.take();
                        if let Some(cc) = m.ctrl.take() {
                            cc.send_stop_and_close();
                        }
                        if let Some(vr) = m.video_rx.take() {
                            vr.stop();
                        }
                        if let Some(ar) = m.audio_rx.take() {
                            ar.stop();
                        }
                        m.audio_player_slot.lock().unwrap().take();
                        if let Some(sh) = m.shell_stream.take() {
                            sh.close();
                        }
                        if let Some(adb) = m.adb.take() {
                            adb.close();
                        }
                        m.status = msg.clone();
                    }
                    self.set_toast(msg);
                }
                UiEvent::Telemetry(t) => {
                    if let Some(m) = &mut self.active {
                        if t.video_width > 0
                            && t.video_height > 0
                            && m.decoder.current_video_dims() == (0, 0)
                        {
                            m.video_w = t.video_width;
                            m.video_h = t.video_height;
                        }
                        m.active_video_codec = t.active_codec;
                        m.telemetry = t;
                    }
                }
                UiEvent::TransportStatsUpdated(stats) => {
                    if let Some(m) = &mut self.active {
                        m.transport_stats = stats;
                    }
                }
                UiEvent::RttUpdated { rtt_ms, manual_seq } => {
                    if let Some(m) = &mut self.active {
                        m.rtt_ms = rtt_ms;
                    }
                    if let Some(seq) = manual_seq {
                        self.set_toast(format!("Ping OK (seq={seq}) • RTT {rtt_ms} ms"));
                    }
                }
                UiEvent::AudioStatusUpdated(st) => {
                    if let Some(m) = &mut self.active {
                        m.source_rotation = st.source_rotation;
                        m.audio_status = st;
                    }
                }
                UiEvent::SourceRotationUpdated(rot) => {
                    if let Some(m) = &mut self.active {
                        m.source_rotation = rot & 3;
                    }
                }
                UiEvent::DeviceHealthUpdated(health) => {
                    let mut trigger_refresh = false;
                    let mut peer_ip = String::new();
                    #[cfg(feature = "gap-agent")]
                    let mut gap_sync: Option<(SavedDevice, String, u32, i32, i32)> = None;
                    if let Some(m) = &mut self.active {
                        m.device_health = Some(health);
                        let sensitive = health.keyguard_locked || health.secure_screen;
                        if sensitive && !m.last_health_sensitive {
                            m.secure_ui_dismissed = false;
                            if !m.watch_only_multicast {
                                trigger_refresh = true;
                                peer_ip = m.device.ip.clone();
                            }
                        } else if !sensitive && m.last_health_sensitive {
                            m.secure_ui_dismissed = false;
                        }
                        m.last_health_sensitive = sensitive;
                        #[cfg(feature = "gap-agent")]
                        {
                            gap_sync = Some((
                                m.device.clone(),
                                video_codec_label(m.active_video_codec).to_string(),
                                m.telemetry.fps.max(0) as u32,
                                m.video_w,
                                m.video_h,
                            ));
                        }
                    }
                    #[cfg(feature = "gap-agent")]
                    if let Some((dev, codec_lbl, fps, w, h)) = gap_sync {
                        self.gap_host.sync_health(&dev, health, &codec_lbl, fps, w, h);
                    }
                    if trigger_refresh {
                        self.dispatch_secure_ui_action(&peer_ip, "refresh", -1, -1.0, -1.0, false, 0, "");
                    }
                }
                UiEvent::SecureUiUpdated { from_ip, mut snapshot } => {
                    #[cfg(feature = "gap-agent")]
                    let mut gap_tree_sync: Option<(String, SecureUiSnapshot)> = None;
                    if let Some(m) = &mut self.active {
                        let target_matches = m.device.ip.is_empty()
                            || from_ip.is_empty()
                            || m.device.ip == from_ip
                            || m.mode == ConnectionMode::Usb;
                        if target_matches {
                            for node in &snapshot.nodes {
                                if node.e && node.f {
                                    m.secure_target_node = node.id;
                                    break;
                                }
                            }
                            let was_secure = m.secure_ui.as_ref().map(|s| s.secure).unwrap_or(false);
                            if snapshot.secure && !was_secure {
                                m.secure_ui_dismissed = false;
                            } else if !snapshot.secure && was_secure {
                                m.secure_secret_draft.clear();
                                m.secure_ui_dismissed = false;
                            }
                            if snapshot.w <= 0 {
                                snapshot.w = 1440;
                            }
                            if snapshot.h <= 0 {
                                snapshot.h = 2960;
                            }
                            #[cfg(feature = "gap-agent")]
                            {
                                gap_tree_sync = Some((gap_device_key(&m.device), snapshot.clone()));
                            }
                            m.secure_ui = Some(snapshot);
                        }
                    }
                    #[cfg(feature = "gap-agent")]
                    if let Some((dev_id, snap)) = gap_tree_sync {
                        self.gap_host.sync_secure_ui(&dev_id, &snap);
                    }
                }
                UiEvent::NotifReplyResult { notif_key, ok, msg } => {
                    if ok {
                        self.retain_notifs_except_key(&notif_key);
                    }
                    self.set_toast(msg);
                }
                UiEvent::HapticTriggered(event) => {
                    if event.kind != HAPTIC_OFF && event.duration_ms > 0 && event.intensity > 0 {
                        let kind = event.kind;
                        let should_fire = if let Some(m) = &mut self.active {
                            m.last_haptic = Some((event, Instant::now()));
                            if m.last_haptic_trigger.elapsed() >= Duration::from_millis(20) {
                                m.last_haptic_trigger = Instant::now();
                                true
                            } else {
                                false
                            }
                        } else {
                            true
                        };
                        if should_fire {
                            macos_native::trigger_haptic(kind);
                        }
                    }
                }
                UiEvent::VmFiles { dir, files } => {
                    if let Some(m) = &mut self.active {
                        m.current_dir = dir;
                        m.remote_files = files;
                    }
                }
                UiEvent::VmApps(apps) => {
                    if let Some(m) = &mut self.active {
                        m.vm_apps = apps;
                    }
                }
                UiEvent::RemoteClipboard(text) => {
                    if !text.is_empty() && text != self.last_synced_clip && self.prefs.auto_sync_clipboard {
                        self.last_synced_clip = text.clone();
                        if let Some(cb) = &mut self.clipboard {
                            let _ = cb.set_text(text.clone());
                        }
                        self.refresh_pb_change_count();
                        let exclude_ip = self
                            .active
                            .as_ref()
                            .map(|m| m.device.ip.as_str())
                            .unwrap_or("");
                        if let Some(cp) = &self.continuity {
                            cp.broadcast_clipboard_excluding(&text, exclude_ip);
                        }
                        self.set_toast("Đã đồng bộ clipboard từ VM");
                    }
                }
                UiEvent::ContinuityPeers(list) => {
                    let prev_keys: HashSet<String> = self
                        .continuity_peers
                        .iter()
                        .filter(|p| p.role.eq_ignore_ascii_case("agent"))
                        .map(|p| format!("{}|{}|{}", p.id, p.ip, p.adb_port))
                        .collect();
                    let next_keys: HashSet<String> = list
                        .iter()
                        .filter(|p| p.role.eq_ignore_ascii_case("agent"))
                        .map(|p| format!("{}|{}|{}", p.id, p.ip, p.adb_port))
                        .collect();
                    let mut reconcile_candidates: Vec<(String, u16, String, String, String)> = Vec::new();
                    for p in &list {
                        if p.role.eq_ignore_ascii_case("agent") && !p.ip.is_empty() {
                            if let Some(cp) = &self.continuity {
                                cp.add_hint_ip(&p.ip);
                            }
                            if p.adb_port > 0 {
                                let name_match = self.devices.iter().find(|d| {
                                    d.ip == p.ip
                                        || (!p.name.is_empty() && d.name.eq_ignore_ascii_case(&p.name))
                                });
                                let needs_check = match name_match {
                                    Some(d) => d.ip != p.ip || d.port != p.adb_port,
                                    None => true,
                                };
                                if needs_check {
                                    if let Some(d) = name_match {
                                        reconcile_candidates.push((
                                            p.ip.clone(),
                                            p.adb_port,
                                            d.name.clone(),
                                            d.android_version.replace("Android ", ""),
                                            d.serial.clone(),
                                        ));
                                    } else {
                                        reconcile_candidates.push((
                                            p.ip.clone(),
                                            p.adb_port,
                                            p.name.clone(),
                                            String::new(),
                                            String::new(),
                                        ));
                                    }
                                }
                            }
                        }
                    }
                    if !reconcile_candidates.is_empty() {
                        let ev_bg = Arc::clone(&self.events);
                        let ctx_bg = ctx.clone();
                        std::thread::spawn(move || {
                            let st = DeviceStore::open_default();
                            let mut changed = false;
                            let mut last_ip = String::new();
                            for (pip, pport, name, rel, ser) in reconcile_candidates {
                                if probe_tcp_port(&pip, pport, 200) {
                                    if ser.is_empty() {
                                        st.upsert_device(&name, &pip, pport, &rel);
                                    } else {
                                        st.upsert_device_with_serial(&name, &pip, pport, &rel, &ser);
                                    }
                                    last_ip = pip;
                                    changed = true;
                                }
                            }
                            if changed {
                                let mut devs = st.load_devices();
                                for d in &mut devs {
                                    d.online = probe_tcp_port(&d.ip, d.port, 200);
                                }
                                let usbs = list_usb_devices().unwrap_or_default();
                                let lip = local_ipv4_for_target(&last_ip);
                                ev_bg.lock().unwrap().push_back(UiEvent::DevicesRefreshed(devs, usbs, lip));
                                ctx_bg.request_repaint();
                            }
                        });
                    }
                    for d in &mut self.devices {
                        if list.iter().any(|p| p.role.eq_ignore_ascii_case("agent") && p.adb_port > 0 && p.ip == d.ip && p.adb_port == d.port) {
                            d.online = true;
                        }
                    }
                    self.continuity_peers = list;
                    if prev_keys != next_keys {
                        self.trigger_device_probe(false);
                    }
                }
                UiEvent::ContinuityClipboard { from, text } => {
                    if !text.is_empty() && text != self.last_synced_clip && self.prefs.auto_sync_clipboard {
                        self.last_synced_clip = text.clone();
                        if let Some(cb) = &mut self.clipboard {
                            let _ = cb.set_text(text.clone());
                        }
                        self.refresh_pb_change_count();
                        if let Some(m) = &self.active {
                            if let Some(cc) = &m.ctrl {
                                cc.send_set_clipboard(&text);
                            }
                        }
                        #[cfg(feature = "gap-agent")]
                        {
                            let dev_id = self.active_gap_device_id();
                            self.gap_host.sync_clipboard(&dev_id, &text);
                        }
                        self.set_toast(format!("Nhận clipboard từ {from}"));
                    }
                }
                UiEvent::ContinuityImageClipboard {
                    from,
                    width,
                    height,
                    png_bytes,
                } => {
                    if let Ok((rgba, w, h)) = decode_png_to_rgba(&png_bytes) {
                        let h_val = hash_rgba(w as usize, h as usize, &rgba);
                        if h_val != self.last_synced_image_hash && self.prefs.auto_sync_clipboard {
                            self.last_synced_image_hash = h_val;
                            if let Some(cb) = &mut self.clipboard {
                                let _ = cb.set_image(arboard::ImageData {
                                    width: w as usize,
                                    height: h as usize,
                                    bytes: Cow::Borrowed(&rgba),
                                });
                            }
                            self.refresh_pb_change_count();
                            let card_id = self.next_omnidrop_id();
                            let color_img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
                            let thumb = Some(ctx.load_texture(
                                format!("omnidrop_clip_{card_id}"),
                                color_img,
                                egui::TextureOptions::LINEAR,
                            ));
                            self.omnidrop_cards.push_front(OmniDropCard {
                                id: card_id,
                                from_name: from.clone(),
                                received_at: Instant::now(),
                                kind: OmniDropKind::ImageClip {
                                    width: if w > 0 { w } else { width },
                                    height: if h > 0 { h } else { height },
                                    png_bytes,
                                    saved_path: None,
                                    thumb,
                                },
                            });
                            while self.omnidrop_cards.len() > 20 {
                                self.omnidrop_cards.pop_back();
                            }
                            self.set_toast(format!("Nhận ảnh Clipboard từ {from} ({w}×{h})"));
                        }
                    }
                }
                UiEvent::ContinuityFileSaved { from, path, size } => {
                    let kb = (size / 1024).max(1);
                    let fname = path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("file")
                        .to_string();
                    let thumb = if size <= 8 * 1024 * 1024
                        && path
                            .extension()
                            .and_then(|e| e.to_str())
                            .map(|e| e.eq_ignore_ascii_case("png"))
                            .unwrap_or(false)
                    {
                        std::fs::read(&path).ok().and_then(|bytes| {
                            let id = format!("omnidrop_file_{}", self.next_card_id);
                            png_to_egui_texture(ctx, &id, &bytes)
                        })
                    } else {
                        None
                    };
                    self.push_omnidrop_card(
                        from.clone(),
                        OmniDropKind::File {
                            path: path.clone(),
                            size,
                            thumb,
                        },
                    );
                    if self.prefs.native_notifications {
                        notifications::show_native_notification(
                            &format!("OmniDrop từ {from}"),
                            &fname,
                            &format!("{kb} KB • Đã lưu vào {}", path.display()),
                        );
                    }
                    self.set_toast(format!("Nhận {fname} ({kb} KB) từ {from}"));
                }
                UiEvent::ContinuityUrlHandoff {
                    from,
                    url,
                    title,
                    auto_open,
                } => {
                    if let Some(safe_url) = notifications::is_safe_http_url(&url) {
                        let opened = if auto_open || self.prefs.auto_open_handoff_url {
                            notifications::open_url(&safe_url)
                        } else {
                            false
                        };
                        self.push_omnidrop_card(
                            from.clone(),
                            OmniDropKind::Url {
                                url: safe_url.clone(),
                                title: title.clone(),
                            },
                        );
                        if self.prefs.native_notifications {
                            notifications::show_native_notification(
                                &format!("Liên kết từ {from}"),
                                if title.is_empty() { "OmniDrop URL" } else { &title },
                                &safe_url,
                            );
                        }
                        self.set_toast(if opened {
                            format!("Đang mở liên kết từ {from}")
                        } else {
                            format!("Nhận liên kết từ {from}")
                        });
                    }
                }
                UiEvent::ContinuityNotifPosted(payload) => {
                    let app_lbl = if payload.app_name.is_empty() {
                        payload.pkg.clone()
                    } else {
                        payload.app_name.clone()
                    };
                    let dev_lbl = if payload.from_name.is_empty() {
                        payload.from_ip.clone()
                    } else {
                        payload.from_name.clone()
                    };
                    if self.prefs.auto_copy_otp && !payload.otp.is_empty() {
                        self.last_synced_clip = payload.otp.clone();
                        if let Some(cb) = &mut self.clipboard {
                            let _ = cb.set_text(payload.otp.clone());
                        }
                        self.refresh_pb_change_count();
                        self.set_toast(format!("Đã tự động copy OTP: {}", payload.otp));
                    }
                    if self.prefs.native_notifications {
                        let native_title = format!("[{dev_lbl}] {app_lbl}");
                        let native_body = if !payload.otp.is_empty() {
                            format!("{} (OTP: {})", payload.text, payload.otp)
                        } else {
                            payload.text.clone()
                        };
                        notifications::show_native_notification(
                            &native_title,
                            &payload.title,
                            &native_body,
                        );
                    }
                    let tex_id = format!("notif_ico_{}_{}", payload.pkg, self.next_omnidrop_id());
                    let icon_tex = png_to_egui_texture(ctx, &tex_id, &payload.icon_png);
                    if !payload.notif_key.is_empty() {
                        let dup_key = payload.notif_key.clone();
                        self.retain_notifs_except_key(&dup_key);
                    }
                    #[cfg(feature = "gap-agent")]
                    {
                        let dev_id = self
                            .devices
                            .iter()
                            .find(|d| !payload.from_ip.is_empty() && d.ip == payload.from_ip)
                            .map(gap_device_key)
                            .unwrap_or_else(|| self.active_gap_device_id());
                        self.gap_host.push_notification(&dev_id, payload.clone());
                    }
                    self.notifications.push_front(MirroredNotif {
                        payload,
                        received_at: Instant::now(),
                        icon_tex,
                        reply_draft: String::new(),
                        reply_open: false,
                        banner_dismissed: false,
                    });
                    while self.notifications.len() > 30 {
                        if let Some(old) = self.notifications.pop_back() {
                            self.retire_notif(old);
                        }
                    }
                }
                UiEvent::ContinuityNotifRemoved { notif_key } => {
                    self.retain_notifs_except_key(&notif_key);
                }
                UiEvent::DevicesRefreshed(mut devs, usb_devs, lip) => {
                    for d in &mut devs {
                        if self.continuity_peers.iter().any(|p| {
                            p.role.eq_ignore_ascii_case("agent")
                                && p.adb_port > 0
                                && p.ip == d.ip
                                && p.adb_port == d.port
                        }) {
                            d.online = true;
                        }
                    }
                    #[cfg(feature = "gap-agent")]
                    self.gap_host.sync_devices(&devs);
                    self.devices = devs;
                    self.usb_devices = usb_devs;
                    self.local_ip = lip;
                }
                UiEvent::UsbDirectIps(ips) => {
                    self.usb_direct_ips = ips;
                }
                UiEvent::GapScreenshotReady {
                    device_id,
                    width,
                    height,
                    png_bytes,
                } => {
                    #[cfg(feature = "gap-agent")]
                    self.gap_host
                        .sync_screenshot(&device_id, width, height, png_bytes);
                    #[cfg(not(feature = "gap-agent"))]
                    let _ = (device_id, width, height, png_bytes);
                }
                UiEvent::ApplianceHealth(res) => {
                    self.headless_busy = false;
                    match res {
                        Ok(h) => {
                            let name = h
                                .profile
                                .as_ref()
                                .map(|p| p.marketing_name.as_str())
                                .unwrap_or(&h.model);
                            self.headless_log = format!(
                                "OK: {name} • Bậc quyền: {} • Pin: {}% • Wallet an toàn: {}",
                                h.privilege_tier, h.battery_pct, h.google_wallet_safe
                            );
                            self.headless_health = Some(h);
                        }
                        Err(e) => {
                            self.headless_log = format!("Lỗi kiểm tra /health: {e}");
                        }
                    }
                }
                UiEvent::AppliancePreview(res) => {
                    self.headless_busy = false;
                    match res {
                        Ok(jpg) => {
                            let size = jpg.len();
                            if let Some((w, h, rgba)) = decode_jpeg_rgba_best_effort(&jpg) {
                                let ci = egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba);
                                self.headless_preview_tex = Some(ctx.load_texture(
                                    "headless_viewfinder",
                                    ci,
                                    egui::TextureOptions::LINEAR,
                                ));
                                self.headless_log = format!("Viewfinder OK ({w}x{h}, {size} B)");
                            } else {
                                let out = ContinuityPeer::default_download_dir().join("viewfinder_latest.jpg");
                                let _ = std::fs::create_dir_all(ContinuityPeer::default_download_dir());
                                let _ = std::fs::write(&out, &jpg);
                                self.headless_log = format!("Viewfinder saved ({size} B): {}", out.display());
                            }
                        }
                        Err(e) => {
                            self.headless_log = format!("Lỗi viewfinder: {e}");
                        }
                    }
                }
                UiEvent::ApplianceFiles(res) => {
                    self.headless_busy = false;
                    match res {
                        Ok(list) => {
                            self.headless_log = format!("Đã tải {} tệp từ máy Pixel.", list.len());
                            self.headless_files = list;
                        }
                        Err(e) => {
                            self.headless_log = format!("Lỗi tải danh sách tệp: {e}");
                        }
                    }
                }
                UiEvent::ApplianceLog(msg) => {
                    self.headless_busy = false;
                    self.headless_log = msg;
                }
                UiEvent::ScrcpyExited { label, err } => {
                    if let Some(e) = err {
                        self.set_toast(format!("scrcpy ({label}) thoát: {e}"));
                    } else {
                        self.set_toast(format!("Đã đóng scrcpy ({label})"));
                    }
                }
            }
        }

        if self.prefs.auto_sync_clipboard && self.last_clip_poll.elapsed() >= Duration::from_millis(400) {
            self.last_clip_poll = Instant::now();
            let pb_cc = macos_native::pasteboard_change_count();
            let pb_changed = match (pb_cc, self.last_pb_change_count) {
                (Some(cur), Some(prev)) => cur != prev,
                _ => true,
            };
            if pb_changed {
                self.last_pb_change_count = pb_cc;
                if let Some(cb) = &mut self.clipboard {
                    let has_file_url = macos_native::pasteboard_has_file_url();
                    if !has_file_url {
                        if let Ok(img) = cb.get_image() {
                            if img.width > 0 && img.height > 0 && img.width * img.height <= 4096 * 4096 {
                                let h_val = hash_rgba(img.width, img.height, &img.bytes);
                                if h_val != self.last_synced_image_hash {
                                    self.last_synced_image_hash = h_val;
                                    if let Some(cp) = &self.continuity {
                                        let cp = Arc::clone(cp);
                                        let rgba = img.bytes.into_owned();
                                        let w = img.width as u32;
                                        let h = img.height as u32;
                                        std::thread::spawn(move || {
                                            if let Ok(png) = encode_rgba_to_png(&rgba, w, h) {
                                                cp.broadcast_image_clipboard(&png, w, h);
                                            }
                                        });
                                    }
                                }
                            }
                        }
                    }
                    if let Some(txt) = cb.get_text().ok().filter(|t| !t.is_empty()) {
                        if txt != self.last_synced_clip {
                            self.last_synced_clip = txt.clone();
                            if let Some(m) = &self.active {
                                if let Some(cc) = &m.ctrl {
                                    cc.send_set_clipboard(&txt);
                                }
                            }
                            if let Some(cp) = &self.continuity {
                                cp.broadcast_clipboard(&txt);
                            }
                            #[cfg(feature = "gap-agent")]
                            {
                                let dev_id = self.active_gap_device_id();
                                self.gap_host.sync_clipboard(&dev_id, &txt);
                            }
                        }
                    }
                }
            }
        }

        if let Some(m) = &mut self.active {
            let (dw, dh) = m.decoder.current_video_dims();
            if dw > 0 && dh > 0 {
                m.video_w = dw;
                m.video_h = dh;
            }
            if m.last_keepalive.elapsed() >= Duration::from_millis(1500) {
                m.last_keepalive = Instant::now();
                if let Some(cc) = &m.ctrl {
                    cc.send_keepalive();
                }
            }
            if m.connected
                && !m.watch_only_multicast
                && m.last_ping.elapsed() >= Duration::from_secs(2)
            {
                m.last_ping = Instant::now();
                if let Some(cc) = &m.ctrl {
                    let seq = cc.send_ping();
                    if seq > 0 {
                        m.ping_tracker.lock().unwrap().record(seq, false);
                    }
                }
            }
        }
    }

    pub(crate) fn fetch_dir_async(&self, adb: AdbSession, dir: String) {
        let events = Arc::clone(&self.events);
        let ctx = self.ctx_ref.clone();
        std::thread::spawn(move || {
            match adb.list_dir_sync(&dir) {
                Ok(files) => events.lock().unwrap().push_back(UiEvent::VmFiles { dir, files }),
                Err(e) => events
                    .lock()
                    .unwrap()
                    .push_back(UiEvent::Status(format!("Lỗi đọc {dir}: {e}"))),
            }
            if let Some(c) = ctx {
                c.request_repaint();
            }
        });
    }

    pub(crate) fn pull_file_async(&self, adb: AdbSession, remote_path: String, filename: String) {
        let events = Arc::clone(&self.events);
        let ctx = self.ctx_ref.clone();
        std::thread::spawn(move || {
            let dl_dir = ContinuityPeer::default_download_dir();
            let _ = std::fs::create_dir_all(&dl_dir);
            let safe_name = pixel_core::continuity::sanitize_filename(&filename);
            let dst = dl_dir.join(&safe_name);
            let tmp_dst = dl_dir.join(format!("{safe_name}.part"));
            match File::create(&tmp_dst) {
                Ok(mut f) => {
                    let res = adb.pull_file_sync_to(&remote_path, &mut f);
                    drop(f);
                    match res {
                        Ok(()) => match std::fs::rename(&tmp_dst, &dst) {
                            Ok(()) => {
                                notifications::reveal_in_file_manager(&dst);
                                events
                                    .lock()
                                    .unwrap()
                                    .push_back(UiEvent::Status(format!("Đã tải về {}", dst.display())));
                            }
                            Err(e) => {
                                let _ = std::fs::remove_file(&tmp_dst);
                                events
                                    .lock()
                                    .unwrap()
                                    .push_back(UiEvent::Status(format!("Lỗi lưu {filename}: {e}")));
                            }
                        },
                        Err(e) => {
                            let _ = std::fs::remove_file(&tmp_dst);
                            events
                                .lock()
                                .unwrap()
                                .push_back(UiEvent::Status(format!("Lỗi tải {filename}: {e}")));
                        }
                    }
                }
                Err(e) => events
                    .lock()
                    .unwrap()
                    .push_back(UiEvent::Status(format!("Lỗi tạo tệp: {e}"))),
            }
            if let Some(c) = ctx {
                c.request_repaint();
            }
        });
    }

    pub(crate) fn push_or_install_path_async(&self, adb: AdbSession, path: PathBuf, target_dir: String) {
        let events = Arc::clone(&self.events);
        let ctx = self.ctx_ref.clone();
        std::thread::spawn(move || {
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("upload.bin")
                .to_string();
            match std::fs::read(&path) {
                Ok(bytes) => {
                    if name.to_lowercase().ends_with(".apk") {
                        events
                            .lock()
                            .unwrap()
                            .push_back(UiEvent::Status(format!("Đang cài {name} lên VM...")));
                        match adb.install_apk(&bytes) {
                            Ok(out) => {
                                events.lock().unwrap().push_back(UiEvent::Status(format!(
                                    "Cài APK {name}: {}",
                                    out.trim()
                                )));
                                if let Ok(raw) = adb.exec_shell("pm list packages -3", Duration::from_secs(5)) {
                                    let mut pkgs: Vec<String> = raw
                                        .lines()
                                        .filter_map(|l| l.trim().strip_prefix("package:").map(|s| s.trim().to_string()))
                                        .collect();
                                    pkgs.sort();
                                    events.lock().unwrap().push_back(UiEvent::VmApps(pkgs));
                                }
                            }
                            Err(e) => events
                                .lock()
                                .unwrap()
                                .push_back(UiEvent::Status(format!("Lỗi cài APK: {e}"))),
                        }
                    } else {
                        let safe = pixel_core::continuity::sanitize_filename(&name);
                        let remote = if target_dir.ends_with('/') {
                            format!("{target_dir}{safe}")
                        } else {
                            format!("{target_dir}/{safe}")
                        };
                        match adb.push_file_sync(&bytes, &remote, 0o644) {
                            Ok(()) => {
                                events
                                    .lock()
                                    .unwrap()
                                    .push_back(UiEvent::Status(format!("Đã đẩy {safe} -> {remote}")));
                                if let Ok(files) = adb.list_dir_sync(&target_dir) {
                                    events
                                        .lock()
                                        .unwrap()
                                        .push_back(UiEvent::VmFiles { dir: target_dir, files });
                                }
                            }
                            Err(e) => events
                                .lock()
                                .unwrap()
                                .push_back(UiEvent::Status(format!("Lỗi đẩy {safe}: {e}"))),
                        }
                    }
                }
                Err(e) => events
                    .lock()
                    .unwrap()
                    .push_back(UiEvent::Status(format!("Lỗi đọc file: {e}"))),
            }
            if let Some(c) = ctx {
                c.request_repaint();
            }
        });
    }

    pub(crate) fn capture_screenshot_async(&self, adb: AdbSession) {
        static SHOT_SEQ: AtomicU64 = AtomicU64::new(1);
        let events = Arc::clone(&self.events);
        let ctx = self.ctx_ref.clone();
        let device_id = self.active_gap_device_id();
        let (vw, vh) = self
            .active
            .as_ref()
            .map(|m| (m.video_w, m.video_h))
            .unwrap_or((1440, 2960));
        let seq = SHOT_SEQ.fetch_add(1, Ordering::Relaxed);
        std::thread::spawn(move || {
            let ts_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0);
            let tmp_remote = format!("/data/local/tmp/shot_{}_{}_{}.png", std::process::id(), ts_ms, seq);
            if let Err(e) = adb.exec_shell(&format!("screencap -p '{tmp_remote}'"), Duration::from_secs(6)) {
                events
                    .lock()
                    .unwrap()
                    .push_back(UiEvent::Status(format!("Lỗi chụp ảnh: {e}")));
                if let Some(c) = ctx {
                    c.request_repaint();
                }
                return;
            }
            match adb.pull_file_sync(&tmp_remote) {
                Ok(png) => {
                    let _ = adb.exec_shell(&format!("rm -f '{tmp_remote}'"), Duration::from_secs(2));
                    let dl = ContinuityPeer::default_download_dir();
                    let _ = std::fs::create_dir_all(&dl);
                    let out = dl.join(format!("pixel_shot_{ts_ms}_{seq}.png"));
                    match std::fs::write(&out, &png) {
                        Ok(()) => {
                            notifications::reveal_in_file_manager(&out);
                            events.lock().unwrap().push_back(UiEvent::GapScreenshotReady {
                                device_id: device_id.clone(),
                                width: vw.max(1),
                                height: vh.max(1),
                                png_bytes: png,
                            });
                            events.lock().unwrap().push_back(UiEvent::Status(format!(
                                "Đã lưu ảnh VM: {}",
                                out.display()
                            )));
                        }
                        Err(e) => {
                            events.lock().unwrap().push_back(UiEvent::Status(format!(
                                "Lỗi lưu ảnh VM: {e}"
                            )));
                        }
                    }
                }
                Err(e) => {
                    let _ = adb.exec_shell(&format!("rm -f '{tmp_remote}'"), Duration::from_secs(2));
                    events
                        .lock()
                        .unwrap()
                        .push_back(UiEvent::Status(format!("Lỗi chụp ảnh: {e}")));
                }
            }
            if let Some(c) = ctx {
                c.request_repaint();
            }
        });
    }

    pub(crate) fn load_apps_async(&self, adb: AdbSession) {
        let events = Arc::clone(&self.events);
        let ctx = self.ctx_ref.clone();
        std::thread::spawn(move || {
            if let Ok(raw) = adb.exec_shell("pm list packages -3", Duration::from_secs(5)) {
                let mut pkgs: Vec<String> = raw
                    .lines()
                    .filter_map(|l| l.trim().strip_prefix("package:").map(|s| s.trim().to_string()))
                    .collect();
                pkgs.sort();
                events.lock().unwrap().push_back(UiEvent::VmApps(pkgs));
                if let Some(c) = ctx {
                    c.request_repaint();
                }
            }
        });
    }

    pub(crate) fn handle_exit_mirror(&mut self, ctx: &egui::Context) {
        let was_fs = self.active.as_ref().map(|m| m.is_fullscreen).unwrap_or(false);
        if was_fs {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
        }
        self.active = None;
        self.apply_window_level(ctx, false);
        ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(egui::vec2(620.0, 520.0)));
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(709.0, 635.0)));
        ctx.send_viewport_cmd(egui::ViewportCommand::Title("Omni-Cute".to_string()));
        self.trigger_device_probe(false);
    }

    pub(crate) fn trigger_qa_mirror_panel(&mut self, qa: &str, ctx: &egui::Context) {
        let key = qa.trim().to_ascii_lowercase();
        let mut fetch_dir: Option<(AdbSession, String)> = None;
        let mut fetch_apps: Option<AdbSession> = None;
        let mut refresh_secure_ip: Option<String> = None;
        let mut toggle_mcast: Option<bool> = None;
        let mut orient_send: Option<Arc<ControlClient>> = None;

        if let Some(m) = &mut self.active {
            match key.as_str() {
                "settings" => {
                    m.show_audio_popover = false;
                    m.show_orient_popover = false;
                    m.show_settings_popover = true;
                }
                "audio" => {
                    m.show_settings_popover = false;
                    m.show_orient_popover = false;
                    m.show_audio_popover = true;
                }
                "orient" => {
                    m.show_settings_popover = false;
                    m.show_audio_popover = false;
                    m.show_orient_popover = true;
                }
                "orient-90" => {
                    m.show_settings_popover = false;
                    m.show_audio_popover = false;
                    m.show_orient_popover = true;
                    self.prefs.orientation_mode = ORIENT_INDEPENDENT_REMOTE as u8;
                    self.prefs.remote_local_rot = 1;
                    self.store.save_prefs(&self.prefs);
                    if let Some(cc) = &m.ctrl {
                        orient_send = Some(Arc::clone(cc));
                    }
                }
                "files" => {
                    m.show_settings_popover = false;
                    m.show_audio_popover = false;
                    m.show_orient_popover = false;
                    m.show_files_modal = true;
                    m.files_tab_apps = false;
                    if let Some(adb) = &m.adb {
                        fetch_dir = Some((adb.clone(), m.current_dir.clone()));
                    }
                }
                "apps" => {
                    m.show_settings_popover = false;
                    m.show_audio_popover = false;
                    m.show_orient_popover = false;
                    m.show_files_modal = true;
                    m.files_tab_apps = true;
                    if let Some(adb) = &m.adb {
                        fetch_apps = Some(adb.clone());
                    }
                }
                "secure" => {
                    m.show_settings_popover = false;
                    m.show_audio_popover = false;
                    m.show_orient_popover = false;
                    m.secure_ui_pinned = true;
                    refresh_secure_ip = Some(m.device.ip.clone());
                }
                "fullscreen" => {
                    if !m.is_fullscreen {
                        m.restore_pin_after_fs = self.prefs.always_on_top;
                        m.is_fullscreen = true;
                    } else {
                        m.is_fullscreen = false;
                    }
                }
                "multicast" => {
                    if m.mode == ConnectionMode::WifiSmooth && !m.watch_only_multicast {
                        toggle_mcast = Some(!m.multicast_active_local);
                    }
                }
                "notif" => {
                    self.show_notif_hub = true;
                }
                _ => {}
            }
        }

        if let Some(cc) = orient_send {
            cc.send_orientation(
                self.prefs.orientation_mode as i32,
                self.prefs.force_ignore_app_orient,
            );
        }
        if let Some((adb, dir)) = fetch_dir {
            self.fetch_dir_async(adb, dir);
        }
        if let Some(adb) = fetch_apps {
            self.load_apps_async(adb);
        }
        if let Some(ip) = refresh_secure_ip {
            self.dispatch_secure_ui_action(&ip, "refresh", -1, -1.0, -1.0, false, 0, "");
        }
        if let Some(enable) = toggle_mcast {
            self.toggle_session_multicast(enable);
        }
        if key == "fullscreen" {
            if let Some(m) = &self.active {
                if m.is_fullscreen {
                    self.apply_window_level(ctx, false);
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
                } else {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                    self.apply_window_level(ctx, self.prefs.always_on_top);
                }
            }
        }
    }

    pub(crate) fn active_gap_device_id(&self) -> String {
        if let Some(m) = &self.active {
            return gap_device_key(&m.device);
        }
        self.devices
            .iter()
            .find(|d| d.online)
            .or_else(|| self.devices.first())
            .map(gap_device_key)
            .unwrap_or_default()
    }

    pub(crate) fn sync_v7_control_policies(&self) {
        if let Some(m) = &self.active {
            if let Some(cc) = &m.ctrl {
                cc.send_set_video_codec(self.v7_prefs.video_codec_mode, self.v7_prefs.feature_mask());
                cc.send_set_thermal_policy(
                    self.v7_prefs.thermal_cap_tenths_c,
                    if self.v7_prefs.vrr_idle_enabled { 1 } else { 0 },
                );
                if !self.v7_prefs.relay_target.trim().is_empty() {
                    if let Ok(ep) = RelayEndpoint::parse(&self.v7_prefs.relay_target) {
                        let ip_be = parse_ipv4_be(&ep.host);
                        if ip_be != 0 {
                            cc.send_set_relay_target(ip_be, ep.port);
                        }
                    }
                }
            }
        }
    }

    pub(crate) fn sync_active_frame_to_gap(&mut self) {
        #[cfg(feature = "gap-agent")]
        {
            if !self.gap_host.is_running() {
                return;
            }
            let Some(m) = &mut self.active else {
                return;
            };
            if m.last_gap_shot_sync.elapsed() < Duration::from_secs(2) {
                return;
            }
            m.last_gap_shot_sync = Instant::now();
            let dev_id = gap_device_key(&m.device);
            let Some((w, h, fmt, full_range, y, uv, v)) = m.decoder.snapshot_latest_cpu_frame()
            else {
                return;
            };
            if let Some((png, pw, ph)) = yuv_frame_to_scaled_png(w, h, fmt, full_range, &y, &uv, &v)
            {
                self.gap_host.sync_screenshot(&dev_id, pw, ph, png);
            }
        }
    }

    fn process_tray_actions_and_sync(&mut self, ctx: &egui::Context) {
        if !self.tray.as_ref().is_some_and(|t| t.is_active()) {
            return;
        }
        let actions = self
            .tray
            .as_ref()
            .map(SystemTray::poll_actions)
            .unwrap_or_default();

        let online_count = self
            .devices
            .iter()
            .filter(|d| d.online)
            .count()
            .max(self.usb_devices.iter().filter(|u| u.is_ready()).count());
        let gap_running = {
            #[cfg(feature = "gap-agent")]
            {
                self.gap_host.is_running()
            }
            #[cfg(not(feature = "gap-agent"))]
            {
                false
            }
        };
        let status_line = if let Some(m) = &self.active {
            format!("Đang mirror: {} ({}fps)", m.device.name, m.telemetry.fps)
        } else if gap_running {
            format!("GAP AI Agent chạy • {online_count} thiết bị online")
        } else {
            format!("Omni-Cute v8.0 • {online_count} thiết bị online")
        };
        let tray_devices: Vec<TrayDeviceEntry> = self
            .build_unified_devices()
            .into_iter()
            .map(|d| {
                let is_on = d.wifi_online || d.usb.as_ref().map(|u| u.is_ready()).unwrap_or(false);
                TrayDeviceEntry {
                    id_or_ip: if !d.ip.is_empty() && d.port > 0 {
                        format_host_port(&d.ip, d.port)
                    } else {
                        d.id
                    },
                    label: d.name,
                    online: is_on,
                }
            })
            .collect();
        if let Some(tray) = &mut self.tray {
            tray.update(TraySnapshot {
                status_line,
                gap_running,
                devices: tray_devices,
            });
        }

        for action in actions {
            match action {
                TrayAction::ShowDashboard => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    SystemTray::activate_window();
                }
                TrayAction::QuickConnect(target) => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    SystemTray::activate_window();
                    if self.active.is_some() {
                        self.handle_exit_mirror(ctx);
                    }
                    let unified = self.build_unified_devices();
                    if let Some(u) = unified.into_iter().find(|d| {
                        d.id == target || d.serial == target || format_host_port(&d.ip, d.port) == target
                    }) {
                        if let Some(usb) = u.usb.filter(|uu| uu.is_ready()) {
                            self.start_mirror_session(LaunchTarget::Usb(usb), ctx);
                        } else if !u.ip.is_empty() {
                            self.start_mirror_session(
                                LaunchTarget::Wifi {
                                    device: SavedDevice {
                                        id: u.id,
                                        name: u.name,
                                        ip: u.ip,
                                        port: u.port,
                                        serial: u.serial,
                                        android_version: u.android_version,
                                        last_seen_ms: u.last_seen_ms,
                                        online: u.wifi_online,
                                    },
                                    reliable_tcp: self.prefs.connection_mode == "tcp",
                                },
                                ctx,
                            );
                        }
                    }
                }
                TrayAction::SyncClipboard => {
                    if let Some(cb) = &mut self.clipboard {
                        if let Ok(txt) = cb.get_text() {
                            if !txt.trim().is_empty() {
                                self.last_synced_clip = txt.clone();
                                if let Some(m) = &self.active {
                                    if let Some(cc) = &m.ctrl {
                                        cc.send_set_clipboard(&txt);
                                    }
                                }
                                if let Some(cp) = &self.continuity {
                                    cp.broadcast_clipboard(&txt);
                                }
                                #[cfg(feature = "gap-agent")]
                                {
                                    let did = self.active_gap_device_id();
                                    self.gap_host.sync_clipboard(&did, &txt);
                                }
                                self.set_toast("Đã đồng bộ Clipboard từ khay hệ thống");
                            }
                        }
                    }
                }
                TrayAction::ToggleGapAgent => {
                    #[cfg(feature = "gap-agent")]
                    {
                        if self.gap_host.is_running() {
                            self.gap_host.stop();
                            self.set_toast("Đã tắt GAP AI Agent");
                        } else {
                            match self.gap_host.start_with_secrets(&self.v7_prefs, &self.gap_secrets) {
                                Ok(_) => self.set_toast("Đã khởi động GAP AI Agent"),
                                Err(e) => self.set_toast(format!("Lỗi GAP AI Agent: {e}")),
                            }
                        }
                    }
                }
                TrayAction::Quit => {
                    self.force_quit = true;
                    #[cfg(feature = "gap-agent")]
                    self.gap_host.stop();
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
    }
}

pub(crate) fn gap_device_key(dev: &SavedDevice) -> String {
    if !dev.serial.trim().is_empty() {
        dev.serial.clone()
    } else {
        dev.id.clone()
    }
}

fn yuv_frame_to_scaled_png(
    w: usize,
    h: usize,
    fmt: PixelFormat,
    full_range: bool,
    y_plane: &[u8],
    uv_plane: &[u8],
    v_plane: &[u8],
) -> Option<(Vec<u8>, i32, i32)> {
    if w == 0 || h == 0 || y_plane.len() < w * h {
        return None;
    }
    let scale = if w > 640 { (w / 480).max(2) } else { 1 };
    let out_w = (w / scale).max(1);
    let out_h = (h / scale).max(1);
    let cw = (w + 1) / 2;
    let mut rgba = Vec::with_capacity(out_w * out_h * 4);
    for oy in 0..out_h {
        let sy = (oy * scale).min(h - 1);
        let cy = sy / 2;
        for ox in 0..out_w {
            let sx = (ox * scale).min(w - 1);
            let cx = sx / 2;
            let raw_y = y_plane[sy * w + sx] as f32;
            let (raw_u, raw_v) = match fmt {
                PixelFormat::Nv12 => {
                    let idx = cy * cw * 2 + cx * 2;
                    let u = *uv_plane.get(idx).unwrap_or(&128) as f32;
                    let vv = *uv_plane.get(idx + 1).unwrap_or(&128) as f32;
                    (u, vv)
                }
                PixelFormat::I420 => {
                    let idx = cy * cw + cx;
                    let u = *uv_plane.get(idx).unwrap_or(&128) as f32;
                    let vv = *v_plane.get(idx).unwrap_or(&128) as f32;
                    (u, vv)
                }
            };
            let (yv, uv, vv) = if full_range {
                (raw_y, raw_u - 128.0, raw_v - 128.0)
            } else {
                (
                    (raw_y - 16.0) * (255.0 / 219.0),
                    (raw_u - 128.0) * (255.0 / 224.0),
                    (raw_v - 128.0) * (255.0 / 224.0),
                )
            };
            let r = (yv + 1.5748 * vv).clamp(0.0, 255.0) as u8;
            let g = (yv - 0.187324 * uv - 0.468124 * vv).clamp(0.0, 255.0) as u8;
            let b = (yv + 1.8556 * uv).clamp(0.0, 255.0) as u8;
            rgba.extend_from_slice(&[r, g, b, 255]);
        }
    }
    let png = encode_rgba_to_png(&rgba, out_w as u32, out_h as u32).ok()?;
    Some((png, out_w as i32, out_h as i32))
}

impl eframe::App for PixelMirrorApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.tick_retired_textures();
        self.drain_events(ctx);
        if !self.retired_textures.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(32));
        }
        #[cfg(feature = "gap-agent")]
        {
            let completed = self.gap_host.poll_async_result();
            if completed || self.gap_host.prompt_in_flight {
                ctx.request_repaint_after(Duration::from_millis(80));
            }
        }
        self.process_tray_actions_and_sync(ctx);
        self.sync_active_frame_to_gap();

        let close_req = ctx.input(|i| i.viewport().close_requested());
        if close_req && !self.force_quit {
            if self.active.is_some() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.handle_exit_mirror(ctx);
            } else if self.tray.as_ref().is_some_and(|t| t.is_active()) {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                return;
            }
        }

        if self.active.is_none() {
            if let Some(target) = self.pending_auto_connect.take() {
                let mode_req = self
                    .launch_args
                    .mode
                    .as_deref()
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase();
                if mode_req == "multicast" {
                    self.start_multicast_watch(ctx);
                } else if mode_req == "usb" {
                    if let Some(usb) = self.usb_devices.iter().find(|u| u.is_ready()).cloned() {
                        self.start_mirror_session(LaunchTarget::Usb(usb), ctx);
                    } else {
                        let (ip, port) = split_host_port(&target, 5555);
                        if !ip.is_empty() {
                            let device = self
                                .devices
                                .iter()
                                .find(|d| d.ip == ip && d.port == port)
                                .cloned()
                                .unwrap_or_else(|| SavedDevice {
                                    id: format_host_port(&ip, port),
                                    name: format!("Android ({ip})"),
                                    ip: ip.clone(),
                                    port,
                                    serial: String::new(),
                                    android_version: String::new(),
                                    last_seen_ms: 0,
                                    online: true,
                                });
                            self.start_mirror_session(
                                LaunchTarget::Wifi {
                                    device,
                                    reliable_tcp: false,
                                },
                                ctx,
                            );
                        }
                    }
                } else {
                    let (ip, port) = split_host_port(&target, 5555);
                    if !ip.is_empty() {
                        let reliable_tcp = matches!(mode_req.as_str(), "tcp" | "full" | "tcp_reliable");
                        let device = self
                            .devices
                            .iter()
                            .find(|d| d.ip == ip && d.port == port)
                            .cloned()
                            .unwrap_or_else(|| SavedDevice {
                                id: format_host_port(&ip, port),
                                name: format!("Android ({ip})"),
                                ip: ip.clone(),
                                port,
                                serial: String::new(),
                                android_version: String::new(),
                                last_seen_ms: 0,
                                online: true,
                            });
                        self.start_mirror_session(
                            LaunchTarget::Wifi {
                                device,
                                reliable_tcp,
                            },
                            ctx,
                        );
                    }
                }
            } else if let Some(qa) = self.qa_panel_pending.take() {
                match qa.trim().to_ascii_lowercase().as_str() {
                    "qr" => {
                        self.start_qr_pairing_session();
                        self.show_qr_modal = true;
                    }
                    "oem" => {
                        self.show_oem_guide = true;
                    }
                    "mode-usb" | "modes-usb" => {
                        self.prefs.connection_mode = "usb".to_string();
                        self.store.save_prefs(&self.prefs);
                    }
                    "mode-tcp" | "modes-tcp" => {
                        self.prefs.connection_mode = "tcp".to_string();
                        self.store.save_prefs(&self.prefs);
                    }
                    "notif" => {
                        self.show_notif_hub = true;
                    }
                    "add-ip" => {
                        self.show_peer_ip_modal = true;
                    }
                    "multicast" => {
                        self.start_multicast_watch(ctx);
                    }
                    "adv" => {
                        self.show_advanced_settings = true;
                    }
                    "fleet" => {
                        self.fleet_grid_mode = true;
                    }
                    "agent" => {
                        self.show_gap_modal = true;
                    }
                    _ => {}
                }
            }
        }

        let want_top = self
            .active
            .as_ref()
            .map(|m| self.prefs.always_on_top && !m.is_fullscreen)
            .unwrap_or(false);
        self.apply_window_level(ctx, want_top);

        if self.active.is_some() {
            self.ui_render_mirror(ctx);
        } else {
            self.ui_render_dashboard(ctx);
        }
        self.ui_render_modals_and_toast(ctx);
        ctx.request_repaint_after(Duration::from_millis(250));
    }

    fn on_exit(&mut self) {
        #[cfg(feature = "gap-agent")]
        self.gap_host.stop();
        self.tray = None;
    }
}

fn decode_jpeg_rgba_best_effort(jpg: &[u8]) -> Option<(usize, usize, Vec<u8>)> {
    if jpg.len() < 4 {
        return None;
    }
    #[cfg(target_os = "macos")]
    {
        let tmp = pixel_core::private_runtime_temp_dir();
        let in_path = tmp.join(format!("om_vf_{}.jpg", std::process::id()));
        let out_path = tmp.join(format!("om_vf_{}.png", std::process::id()));
        std::fs::write(&in_path, jpg).ok()?;
        let status = std::process::Command::new("/usr/bin/sips")
            .args(["-s", "format", "png"])
            .arg(&in_path)
            .args(["--out"])
            .arg(&out_path)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .ok()?;
        let _ = std::fs::remove_file(&in_path);
        if !status.success() {
            let _ = std::fs::remove_file(&out_path);
            return None;
        }
        let png_bytes = std::fs::read(&out_path).ok();
        let _ = std::fs::remove_file(&out_path);
        let bytes = png_bytes?;
        let (rgba, w, h) = decode_png_to_rgba(&bytes).ok()?;
        return Some((w as usize, h as usize, rgba));
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

fn find_scrcpy_executable() -> Option<PathBuf> {
    let bin_name = if cfg!(windows) { "scrcpy.exe" } else { "scrcpy" };
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let p = dir.join(bin_name);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        candidates.push(PathBuf::from(home).join(".local/bin").join(bin_name));
    }
    #[cfg(not(windows))]
    {
        candidates.push(PathBuf::from("/opt/homebrew/bin/scrcpy"));
        candidates.push(PathBuf::from("/usr/local/bin/scrcpy"));
        candidates.push(PathBuf::from("/usr/bin/scrcpy"));
    }
    candidates.into_iter().find(|p| p.is_file())
}

pub(crate) fn normalized_multicast_endpoint(prefs: &StreamPrefs) -> (String, u16, u16) {
    let group = if prefs.multicast_group.trim().is_empty() {
        DEFAULT_MULTICAST_GROUP.to_string()
    } else {
        prefs.multicast_group.trim().to_string()
    };
    let vport = if prefs.multicast_video_port == 0 {
        DEFAULT_MULTICAST_VIDEO_PORT
    } else {
        prefs.multicast_video_port
    };
    let aport = if prefs.multicast_audio_port == 0 {
        DEFAULT_MULTICAST_AUDIO_PORT
    } else {
        prefs.multicast_audio_port
    };
    (group, vport, aport)
}

fn probe_ephemeral_udp_port() -> Result<u16, String> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0")
        .map_err(|e| format!("UDP port probe failed: {e}"))?;
    Ok(s.local_addr().map(|a| a.port()).unwrap_or(0))
}

pub(crate) fn save_clip_image_if_needed(saved_path: &mut Option<PathBuf>, png_bytes: &[u8]) -> Option<PathBuf> {
    if let Some(p) = saved_path.as_ref() {
        if p.exists() {
            return Some(p.clone());
        }
    }
    let dl = ContinuityPeer::default_download_dir();
    let _ = std::fs::create_dir_all(&dl);
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let out = dl.join(format!("clip_{ts}.png"));
    if std::fs::write(&out, png_bytes).is_ok() {
        *saved_path = Some(out.clone());
        Some(out)
    } else {
        None
    }
}

pub(crate) fn display_omnidrop_dir() -> String {
    let dir = ContinuityPeer::default_download_dir();
    let s = dir.display().to_string();
    if let Some(home) = std::env::var_os("HOME").map(|h| PathBuf::from(h).display().to_string()) {
        if let Some(rest) = s.strip_prefix(&home) {
            return format!("~{rest}");
        }
    }
    s
}

pub(crate) fn single_line_capped(raw: &str, max_chars: usize) -> String {
    let collapsed = raw
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let trimmed = collapsed.trim();
    if max_chars <= 1 || trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let mut out: String = trimmed.chars().take(max_chars - 1).collect();
    out.push('…');
    out
}

pub(crate) fn draw_dashboard_pill(
    ui: &mut egui::Ui,
    dot_color: Option<egui::Color32>,
    text: &str,
    text_color: egui::Color32,
    bg_color: egui::Color32,
) {
    let avail_w = ui.available_width().max(24.0);
    let pad_x = 7.0_f32;
    let dot_w = if dot_color.is_some() { 10.0 } else { 0.0 };
    let max_text_w = (avail_w - pad_x * 2.0 - dot_w).max(12.0);
    let mut job = egui::text::LayoutJob::single_section(
        text.to_string(),
        egui::TextFormat {
            font_id: font_semibold(10.5),
            color: text_color,
            ..Default::default()
        },
    );
    job.wrap.max_width = max_text_w;
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let galley = ui.painter().layout_job(job);
    let w = (pad_x * 2.0 + dot_w + galley.size().x).min(avail_w);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 18.0), egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter().rect_filled(rect, 9.0, bg_color);
        let mut x = rect.min.x + pad_x;
        if let Some(dc) = dot_color {
            ui.painter().circle_filled(egui::pos2(x + 3.0, rect.center().y), 3.0, dc);
            x += dot_w;
        }
        let clipped = ui.painter_at(rect.intersect(ui.clip_rect()));
        clipped.galley(
            egui::pos2(x, rect.center().y - galley.size().y * 0.5),
            galley,
            text_color,
        );
    }
    resp.on_hover_text(text);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_rgba_encode_decode_roundtrip() {
        let rgba = vec![
            255, 0, 0, 255,
            0, 255, 0, 255,
            0, 0, 255, 128,
            255, 255, 255, 255,
        ];
        let encoded = encode_rgba_to_png(&rgba, 2, 2).unwrap();
        assert!(encoded.starts_with(&[0x89, 0x50, 0x4E, 0x47]));
        let (decoded, w, h) = decode_png_to_rgba(&encoded).unwrap();
        assert_eq!((w, h), (2, 2));
        assert_eq!(decoded, rgba);
    }

    #[test]
    fn tls_bridge_cooldown_blocks_rapid_port_churn() {
        let mut map = HashMap::new();
        let t0 = Instant::now();
        let cd = Duration::from_secs(120);
        assert!(can_attempt_tls_bridge_cooldown(&mut map, "8B2Y0SWD9", t0, cd));
        assert!(!can_attempt_tls_bridge_cooldown(
            &mut map,
            "8B2Y0SWD9",
            t0 + Duration::from_secs(10),
            cd
        ));
        assert!(can_attempt_tls_bridge_cooldown(
            &mut map,
            "OTHER_DEV",
            t0 + Duration::from_secs(10),
            cd
        ));
        assert!(can_attempt_tls_bridge_cooldown(
            &mut map,
            "8B2Y0SWD9",
            t0 + Duration::from_secs(121),
            cd
        ));
    }
}
