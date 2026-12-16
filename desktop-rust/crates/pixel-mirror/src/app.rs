use crate::audio::{AudioPlayer, MicCapture};
use crate::decoder::{GpuPreference, H264Decoder};
use crate::fonts::configure_vietnamese_fonts;
use crate::gpu_video::{make_video_paint_callback, GpuAdapterSummary};
use crate::icons::{self, Icon};
use crate::notifications;
use crate::EMBEDDED_SERVER_JAR;
use eframe::egui;
use pixel_core::adb::RemoteFile;
use pixel_core::adb_usb::{
    connect_wifi_preferred, list_adb_host_wireless_devices, list_usb_devices, AdbByteStream,
    AdbHostClient, AdbSession, UsbAdbDevice,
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
    AUDIO_FLAG_MIC_UPLINK, AUDIO_FLAG_PREFER_BT_HFP, AUDIO_FLAG_PREFER_PCM, CMD_DOWN, CMD_MOVE,
    CMD_PINCH_DOWN, CMD_PINCH_MOVE, CMD_PINCH_UP, CMD_UP, HAPTIC_OFF, MIC_STATE_BT_HFP_ACTIVE,
    MIC_STATE_NONROOT_USE_BT_HFP, MIC_STATE_SW_INJ, ORIENT_FOLLOW_SOURCE, ORIENT_FORCE_LANDSCAPE,
    ORIENT_FORCE_PORTRAIT, ORIENT_FORCE_REV_LANDSCAPE, ORIENT_FORCE_REV_PORTRAIT,
    ORIENT_INDEPENDENT_REMOTE,
};
use pixel_core::coord::{
    compute_video_rect_rotated, map_touch_rotated, rotate_scroll_delta, DEFAULT_VM_SNAP_TOLERANCE,
};
use pixel_core::discovery::{
    discover_adb_tls_bonjour, extract_serial_from_mdns, format_host_port, local_ipv4_for_target,
    probe_tcp_port, scan_local_subnet_5555, split_host_port, start_mdns_discovery, DeviceStore,
    MdnsHandle, SavedDevice, StreamPrefs,
};
use pixel_core::qr::{build_adb_qr_payload, generate_qr_matrix};
use pixel_core::video::{
    StreamVideoReceiver, UdpVideoReceiver, VideoListener, VideoTelemetry,
    DEFAULT_MULTICAST_AUDIO_PORT, DEFAULT_MULTICAST_GROUP, DEFAULT_MULTICAST_VIDEO_PORT,
};
use std::borrow::Cow;
use std::collections::{HashSet, VecDeque};
use std::fs::File;
use std::io::Cursor;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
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
        let _ = pixel_core::adb_usb::adb_host_connect(&target);
        store.upsert_device_with_serial(&friendly_hint, ip, 5555, "", &mdns_serial);
        return true;
    }

    let _ = pixel_core::adb_usb::adb_host_connect(&target);
    let Ok(client) = AdbHostClient::connect(&target) else {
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
        let _ = pixel_core::adb_usb::adb_host_connect(&format_host_port(&wlan_ip, 5555));
        store.upsert_device_with_serial(&model, &wlan_ip, 5555, &release, &serial);
        return true;
    }
    if !ip.contains(':') && probe_tcp_port(ip, 5555, 250) {
        let _ = pixel_core::adb_usb::adb_host_connect(&format_host_port(ip, 5555));
        store.upsert_device_with_serial(&model, ip, 5555, &release, &serial);
        return true;
    }
    if client.enable_tcpip_5555().is_ok() {
        std::thread::sleep(Duration::from_millis(1300));
        let chosen = if !wlan_ip.is_empty() && probe_tcp_port(&wlan_ip, 5555, 400) {
            Some(wlan_ip.as_str())
        } else if !ip.contains(':') && probe_tcp_port(ip, 5555, 400) {
            Some(ip)
        } else {
            None
        };
        if let Some(host5555) = chosen {
            let tcp_target = format_host_port(host5555, 5555);
            let _ = pixel_core::adb_usb::adb_host_connect(&tcp_target);
            store.upsert_device_with_serial(&model, host5555, 5555, &release, &serial);
            return true;
        }
    }
    if !ip.contains(':') || (!serial.is_empty() && !model.is_empty() && !model.starts_with("Android (")) {
        store.upsert_device_with_serial(&model, ip, port, &release, &serial);
    }
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ConnectionMode {
    Usb,
    WifiSmooth,
    WifiFull,
}

impl ConnectionMode {
    fn from_pref(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "usb" => Self::Usb,
            "tcp" | "tcp_reliable" | "scrcpy" | "full" => Self::WifiFull,
            _ => Self::WifiSmooth,
        }
    }

    fn as_pref(self) -> &'static str {
        match self {
            Self::Usb => "usb",
            Self::WifiSmooth => "udp",
            Self::WifiFull => "tcp",
        }
    }

    fn label_vi(self) -> &'static str {
        match self {
            Self::Usb => "Có dây (USB)",
            Self::WifiSmooth => "Wi-Fi Mượt",
            Self::WifiFull => "Wi-Fi Đầy đủ",
        }
    }

    fn desc_vi(self) -> &'static str {
        match self {
            Self::Usb => "USB pure-Rust (:5037) • Full độ phân giải gốc • 28 Mbps • PCM16 Audio không nén",
            Self::WifiSmooth => "UDP LMAX + XOR FEC • IMA-ADPCM Audio siêu nhẹ • Phản xạ nhanh trên Wi-Fi",
            Self::WifiFull => "Native TCP Reliable (16 Mbps) hoặc scrcpy 5.0.1 Pro • Không mất khung hình",
        }
    }
}

enum LaunchTarget {
    Usb(UsbAdbDevice),
    Wifi {
        device: SavedDevice,
        reliable_tcp: bool,
    },
}

enum VideoRxHandle {
    Udp(UdpVideoReceiver),
    Stream(StreamVideoReceiver),
}

impl VideoRxHandle {
    fn stop(&self) {
        match self {
            Self::Udp(r) => r.stop(),
            Self::Stream(r) => r.stop(),
        }
    }
}

#[derive(Clone)]
enum AudioRxHandle {
    Udp(Arc<UdpAudioReceiver>),
    Stream(Arc<StreamAudioReceiver>),
}

impl AudioRxHandle {
    fn send_uplink(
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

    fn stop(&self) {
        match self {
            Self::Udp(r) => r.stop(),
            Self::Stream(r) => r.stop(),
        }
    }
}

enum UiEvent {
    Status(String),
    SessionConnected {
        adb: AdbSession,
        ctrl: Arc<ControlClient>,
        video_rx: Option<VideoRxHandle>,
        audio_rx: Option<AudioRxHandle>,
        shell_stream: AdbByteStream,
        model: String,
        release: String,
    },
    SessionError(String),
    Telemetry(VideoTelemetry),
    TransportStatsUpdated(TransportStats),
    RttUpdated { rtt_ms: u16, manual_seq: Option<i32> },
    AudioStatusUpdated(AudioStatus),
    SourceRotationUpdated(u8),
    DeviceHealthUpdated(DeviceHealth),
    HapticTriggered(HapticEvent),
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
    ScrcpyExited { label: String, err: Option<String> },
}

struct MirroredNotif {
    payload: NotificationPayload,
    received_at: Instant,
    icon_tex: Option<egui::TextureHandle>,
    reply_draft: String,
    reply_open: bool,
    banner_dismissed: bool,
}

enum OmniDropKind {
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

struct OmniDropCard {
    id: u64,
    from_name: String,
    received_at: Instant,
    kind: OmniDropKind,
}

#[derive(Default)]
struct PingTracker {
    pending: VecDeque<(i32, Instant, bool)>,
}

impl PingTracker {
    fn record(&mut self, seq: i32, is_manual: bool) {
        if self.pending.len() >= 32 {
            self.pending.pop_front();
        }
        self.pending.push_back((seq, Instant::now(), is_manual));
    }

    fn complete(&mut self, seq: i32) -> Option<(u16, bool)> {
        let pos = self.pending.iter().position(|(s, _, _)| *s == seq)?;
        let (_, sent_at, is_manual) = self.pending.remove(pos)?;
        let rtt = sent_at.elapsed().as_millis().clamp(0, 65535) as u16;
        Some((rtt, is_manual))
    }
}

struct ActiveMirror {
    device: SavedDevice,
    mode: ConnectionMode,
    watch_only_multicast: bool,
    prefer_pcm: bool,
    status: String,
    connected: bool,
    adb: Option<AdbSession>,
    ctrl: Option<Arc<ControlClient>>,
    video_rx: Option<VideoRxHandle>,
    audio_rx: Option<AudioRxHandle>,
    video_listener: Option<Arc<dyn VideoListener>>,
    audio_listener: Option<Arc<dyn AudioListener>>,
    unicast_vid_port: u16,
    unicast_aud_port: u16,
    multicast_active_local: bool,
    audio_player: Option<Arc<AudioPlayer>>,
    mic_capture: Option<MicCapture>,
    shell_stream: Option<AdbByteStream>,
    decoder: Arc<H264Decoder>,
    video_w: i32,
    video_h: i32,
    source_rotation: u8,
    telemetry: VideoTelemetry,
    transport_stats: TransportStats,
    audio_status: AudioStatus,
    device_health: Option<DeviceHealth>,
    last_haptic: Option<(HapticEvent, Instant)>,
    secure_ui: Option<SecureUiSnapshot>,
    secure_ui_pinned: bool,
    last_health_sensitive: bool,
    secure_secret_draft: String,
    secure_target_node: i32,
    rtt_ms: u16,
    abr_enabled_atomic: Arc<AtomicBool>,
    ping_tracker: Arc<Mutex<PingTracker>>,
    pixel_screen_on: bool,
    sidebar_open: bool,
    show_settings_popover: bool,
    last_toolbar_reveal: Instant,
    toolbar_alpha: f32,
    pending_launch_pkg: Option<(String, String)>,
    quick_text_draft: String,
    current_dir: String,
    remote_files: Vec<RemoteFile>,
    vm_apps: Vec<String>,
    pointer_down: bool,
    last_touch_nx: i32,
    last_touch_ny: i32,
    pinch_active: bool,
    last_pinch_dist: f32,
    last_keepalive: Instant,
    last_ping: Instant,
    last_sent_vm_dims: (i32, i32),
    last_resize_check: Instant,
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
        self.audio_player.take();
        if let Some(sh) = self.shell_stream.take() {
            sh.close();
        }
        if let Some(adb) = self.adb.take() {
            adb.close();
        }
    }
}

pub struct PixelMirrorApp {
    store: DeviceStore,
    prefs: StreamPrefs,
    devices: Vec<SavedDevice>,
    usb_devices: Vec<UsbAdbDevice>,
    local_ip: String,
    scrcpy_path: Option<PathBuf>,
    continuity: Option<Arc<ContinuityPeer>>,
    continuity_peers: Vec<PeerInfo>,
    _mdns: Option<MdnsHandle>,

    events: Arc<Mutex<VecDeque<UiEvent>>>,
    ctx_ref: Option<egui::Context>,

    clipboard: Option<arboard::Clipboard>,
    last_synced_clip: String,
    last_synced_image_hash: u64,
    last_clip_poll: Instant,
    last_device_probe: Instant,
    scanning: Arc<AtomicBool>,

    active: Option<ActiveMirror>,
    toast: Option<(String, Instant)>,

    notifications: VecDeque<MirroredNotif>,
    omnidrop_cards: VecDeque<OmniDropCard>,
    next_card_id: u64,
    show_notif_hub: bool,
    show_oem_guide: bool,
    show_advanced_settings: bool,

    gpu_adapters: Vec<GpuAdapterSummary>,
    active_gpu_label: String,
    wgpu_target_format: wgpu::TextureFormat,

    // Modals
    show_add_dialog: bool,
    add_name: String,
    add_ip: String,
    add_port: String,

    show_qr_modal: bool,
    qr_matrix: Vec<Vec<bool>>,
    qr_payload: String,

    show_peer_ip_modal: bool,
    manual_peer_ip: String,

    mcast_vid_port_edit: String,
    mcast_aud_port_edit: String,
    pending_auto_connect: Option<String>,
}

impl PixelMirrorApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        Self::new_with_connect(cc, None)
    }

    pub fn new_with_connect(
        cc: &eframe::CreationContext<'_>,
        auto_connect: Option<String>,
    ) -> Self {
        configure_vietnamese_fonts(&cc.egui_ctx);
        let mut style = (*cc.egui_ctx.style()).clone();
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(10.0, 5.0);
        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = egui::Color32::from_rgb(18, 21, 28);
        visuals.window_fill = egui::Color32::from_rgb(24, 28, 38);
        visuals.extreme_bg_color = egui::Color32::from_rgb(14, 17, 24);
        visuals.window_rounding = egui::Rounding::same(12.0);
        visuals.widgets.noninteractive.bg_fill = egui::Color32::from_rgb(24, 28, 38);
        visuals.widgets.noninteractive.bg_stroke =
            egui::Stroke::new(1.0_f32, egui::Color32::from_rgba_unmultiplied(255, 255, 255, 22));
        visuals.widgets.noninteractive.rounding = egui::Rounding::same(8.0);
        visuals.widgets.inactive.bg_fill = egui::Color32::from_rgb(36, 42, 56);
        visuals.widgets.inactive.weak_bg_fill = egui::Color32::from_rgb(36, 42, 56);
        visuals.widgets.inactive.bg_stroke =
            egui::Stroke::new(1.0_f32, egui::Color32::from_rgba_unmultiplied(255, 255, 255, 28));
        visuals.widgets.inactive.rounding = egui::Rounding::same(8.0);
        visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(48, 56, 74);
        visuals.widgets.hovered.weak_bg_fill = egui::Color32::from_rgb(48, 56, 74);
        visuals.widgets.hovered.bg_stroke =
            egui::Stroke::new(1.0_f32, egui::Color32::from_rgba_unmultiplied(96, 165, 250, 120));
        visuals.widgets.hovered.rounding = egui::Rounding::same(8.0);
        visuals.widgets.active.bg_fill = egui::Color32::from_rgb(37, 99, 235);
        visuals.widgets.active.weak_bg_fill = egui::Color32::from_rgb(37, 99, 235);
        visuals.widgets.active.rounding = egui::Rounding::same(8.0);
        style.visuals = visuals;
        cc.egui_ctx.set_style(style);

        let store = DeviceStore::open_default();
        let prefs = store.load_prefs();
        let mut devices = store.load_devices();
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
                    ContinuityEvent::NotifActionReceived { .. }
                    | ContinuityEvent::GpsFixReceived { .. }
                    | ContinuityEvent::HapticReceived { .. } => {}
                    ContinuityEvent::SecureUiUpdated { from_ip, snapshot, .. } => {
                        g.push_back(UiEvent::SecureUiUpdated { from_ip, snapshot });
                    }
                }
                ctx_c.request_repaint();
            }),
        )
        .ok()
        .map(Arc::new);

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
                        d.online = probe_tcp_port(&d.ip, d.port, 500);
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

        for d in &mut devices {
            d.online = probe_tcp_port(&d.ip, d.port, 450);
        }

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

        let app = Self {
            store,
            prefs,
            devices,
            usb_devices,
            local_ip,
            scrcpy_path: find_scrcpy_executable(),
            continuity,
            continuity_peers: Vec::new(),
            _mdns: mdns,
            events,
            ctx_ref: Some(cc.egui_ctx.clone()),
            clipboard,
            last_synced_clip: String::new(),
            last_synced_image_hash: 0,
            last_clip_poll: Instant::now(),
            last_device_probe: Instant::now(),
            scanning: Arc::new(AtomicBool::new(false)),
            active: None,
            toast: None,
            notifications: VecDeque::new(),
            omnidrop_cards: VecDeque::new(),
            next_card_id: 1,
            show_notif_hub: false,
            show_oem_guide: false,
            show_advanced_settings: false,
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
            show_peer_ip_modal: false,
            manual_peer_ip: String::new(),
            mcast_vid_port_edit,
            mcast_aud_port_edit,
            pending_auto_connect: auto_connect,
        };
        app.trigger_device_probe(false);
        app
    }

    fn set_toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
    }

    fn trigger_device_probe(&self, scan_subnet: bool) {
        if scan_subnet && self.scanning.swap(true, Ordering::SeqCst) {
            return;
        }
        let events = Arc::clone(&self.events);
        let ctx = self.ctx_ref.clone();
        let scanning = Arc::clone(&self.scanning);
        std::thread::spawn(move || {
            let store = DeviceStore::open_default();
            let mut devs = store.load_devices();
            let usb_devs = list_usb_devices().unwrap_or_default();
            let sample = devs.first().map(|d| d.ip.clone()).unwrap_or_default();
            let lip = local_ipv4_for_target(&sample);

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
                // Fast periodic Bonjour check for random TLS ports after a device reboot
                for (svc_name, bip, bport) in discover_adb_tls_bonjour() {
                    let _ = try_auto_bridge_tls(&svc_name, &bip, bport);
                }
                devs = store.load_devices();
            }
            for d in &mut devs {
                d.online = probe_tcp_port(&d.ip, d.port, 1000);
            }
            scanning.store(false, Ordering::SeqCst);
            events
                .lock()
                .unwrap()
                .push_back(UiEvent::DevicesRefreshed(devs, usb_devs, lip));
            if let Some(c) = ctx {
                c.request_repaint();
            }
        });
    }

    fn enable_wifi_from_usb(&mut self, usb: UsbAdbDevice) {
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
                store.upsert_device(&model, &wlan_ip, 5555, &release);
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

    fn launch_scrcpy_pro(&mut self, target: String, label: String, is_usb: bool) {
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
            "--audio-codec=opus".into(),
            "--audio-buffer=20".into(),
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
            }
        }
        if self.prefs.turn_screen_off {
            args.push("--turn-screen-off".into());
        }
        match self.prefs.media_audio_mode {
            1 => {
                args.push("--audio-source=playback".into());
                args.push("--audio-dup".into());
            }
            2 => {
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
            let mut cmd = Command::new(&bin);
            cmd.args(&args)
                .stdin(Stdio::null())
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
        audio_player: &Option<Arc<AudioPlayer>>,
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
        }
        impl VideoListener for VL {
            fn on_annexb_frame(&self, data: &[u8], _w: i32, _h: i32, _cfg: bool, _key: bool) {
                if let Ok(true) = self.dec.decode_annexb(data) {
                    self.ctx.request_repaint();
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
            player: Option<Arc<AudioPlayer>>,
        }
        impl AudioListener for AL {
            fn on_audio_frame(&self, hdr: AudioHeader, pcm_i16: &[i16]) {
                if let Some(p) = &self.player {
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
        });
        let al: Arc<dyn AudioListener> = Arc::new(AL {
            player: audio_player.clone(),
        });
        (vl, ctrl_slot, al)
    }

    fn start_multicast_watch(&mut self, ctx: &egui::Context) {
        let gpu_pref = GpuPreference::from_str_pref(&self.prefs.gpu_preference);
        let decoder = match H264Decoder::new(gpu_pref) {
            Ok(d) => Arc::new(d),
            Err(e) => {
                self.set_toast(format!("Lỗi khởi tạo bộ giải mã H.264: {e}"));
                return;
            }
        };
        let audio_player = match AudioPlayer::new() {
            Ok(p) => Some(Arc::new(p)),
            Err(e) => {
                self.set_toast(format!("Cảnh báo âm thanh (video vẫn chạy): {e}"));
                None
            }
        };

        let (group, vport, aport) = normalized_multicast_endpoint(&self.prefs);
        let iface_ip = local_ipv4_for_target("");
        let rtt_ms_atomic = Arc::new(AtomicU32::new(0));
        let abr_enabled_atomic = Arc::new(AtomicBool::new(self.prefs.adaptive_bitrate));
        let ping_tracker = Arc::new(Mutex::new(PingTracker::default()));
        let (vl, _ctrl_slot, al) = self.build_video_audio_listeners(
            &decoder,
            &audio_player,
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

        self.active = Some(ActiveMirror {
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
            audio_player,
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
            secure_ui: None,
            secure_ui_pinned: false,
            last_health_sensitive: false,
            secure_secret_draft: String::new(),
            secure_target_node: -1,
            rtt_ms: 0,
            abr_enabled_atomic,
            ping_tracker,
            pixel_screen_on: true,
            sidebar_open: false,
            show_settings_popover: false,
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
            last_pinch_dist: 100.0,
            last_keepalive: Instant::now(),
            last_ping: Instant::now(),
            last_sent_vm_dims: (0, 0),
            last_resize_check: Instant::now(),
        });
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(540.0, 860.0)));
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(format!(
            "Omni-Cute — Multicast {group}"
        )));
        self.set_toast(format!("Đã mở Xem Multicast {group}:{vport}/{aport}"));
    }

    fn dispatch_secure_ui_action(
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
        let target = peers
            .iter()
            .find(|p| !device_ip.is_empty() && p.ip == device_ip)
            .or_else(|| peers.iter().find(|p| p.role.eq_ignore_ascii_case("agent")))
            .map(|p| (p.ip.clone(), p.tcp_port))
            .unwrap_or_else(|| (device_ip.to_string(), CONTINUITY_DEFAULT_PORT));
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

    fn toggle_session_multicast(&mut self, enable: bool) {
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
            if let Some(ar) = m.audio_rx.take() {
                ar.stop();
            }

            if enable {
                match (
                    UdpVideoReceiver::bind_multicast(&group, vport, &iface_ip, vl.clone()),
                    UdpAudioReceiver::bind_multicast(&group, aport, &iface_ip, al.clone()),
                ) {
                    (Ok(mut vr), Ok(mut ar)) => {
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
                            ar.start();
                            m.audio_rx = Some(AudioRxHandle::Udp(Arc::new(ar)));
                        }
                        m.multicast_active_local = false;
                        toast_msg = Some(format!("Lỗi bật Multicast: {err_txt}"));
                    }
                }
            } else {
                match (
                    UdpVideoReceiver::bind_on_port(m.unicast_vid_port, vl.clone()),
                    UdpAudioReceiver::bind_on_port(m.unicast_aud_port, al.clone()),
                ) {
                    (Ok(mut vr), Ok(mut ar)) => {
                        vr.start();
                        ar.start();
                        m.video_rx = Some(VideoRxHandle::Udp(vr));
                        m.audio_rx = Some(AudioRxHandle::Udp(Arc::new(ar)));
                    }
                    _ => {
                        if let Ok(mut vr) = UdpVideoReceiver::bind(vl) {
                            vr.start();
                            m.video_rx = Some(VideoRxHandle::Udp(vr));
                        }
                        if let Ok(mut ar) = UdpAudioReceiver::bind(al) {
                            ar.start();
                            m.audio_rx = Some(AudioRxHandle::Udp(Arc::new(ar)));
                        }
                    }
                }
                m.multicast_active_local = false;
                if let Some(cc) = &m.ctrl {
                    cc.send_set_multicast(false, 0, 0, 0);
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

    fn start_mirror_session(&mut self, target: LaunchTarget, ctx: &egui::Context) {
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

        let audio_player = match AudioPlayer::new() {
            Ok(p) => Some(Arc::new(p)),
            Err(e) => {
                self.set_toast(format!("Cảnh báo âm thanh (video vẫn chạy): {e}"));
                None
            }
        };

        let events = Arc::clone(&self.events);
        let ctx_c = ctx.clone();

        let rtt_ms_atomic = Arc::new(AtomicU32::new(0));
        let abr_enabled_atomic = Arc::new(AtomicBool::new(self.prefs.adaptive_bitrate));
        let ping_tracker = Arc::new(Mutex::new(PingTracker::default()));
        let (vl, ctrl_slot, al) = self.build_video_audio_listeners(
            &decoder,
            &audio_player,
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
        let screen_rect = ctx.screen_rect();
        let init_w = ((screen_rect.width() * ctx.pixels_per_point()).round() as i32).clamp(480, 2560) & !1;
        let init_h = ((screen_rect.height() * ctx.pixels_per_point()).round() as i32).clamp(480, 2560) & !1;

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

        self.active = Some(ActiveMirror {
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
            audio_player,
            mic_capture: None,
            shell_stream: None,
            decoder,
            video_w: 928,
            video_h: 1920,
            source_rotation: 0,
            telemetry: VideoTelemetry::default(),
            transport_stats: init_stats,
            audio_status: AudioStatus::default(),
            device_health: None,
            last_haptic: None,
            secure_ui: None,
            secure_ui_pinned: false,
            last_health_sensitive: false,
            secure_secret_draft: String::new(),
            secure_target_node: -1,
            rtt_ms: 0,
            abr_enabled_atomic: Arc::clone(&abr_enabled_atomic),
            ping_tracker: Arc::clone(&ping_tracker),
            pixel_screen_on: !prefs.turn_screen_off,
            sidebar_open: false,
            show_settings_popover: false,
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
            last_pinch_dist: 100.0,
            last_keepalive: Instant::now(),
            last_ping: Instant::now(),
            last_sent_vm_dims: (0, 0),
            last_resize_check: Instant::now(),
        });

        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(540.0, 860.0)));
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
                        events.lock().unwrap().push_back(UiEvent::SessionError(e.to_string()));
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
                        events.lock().unwrap().push_back(UiEvent::SessionError(e));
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
                    .push_back(UiEvent::SessionError(format!("Push server.jar lỗi: {e}")));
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
                cmd.push_str(&format!(" {init_w}x{init_h} 420"));
            }
            cmd.push(' ');
            cmd.push_str(&audio_mode_arg);
            cmd.push(' ');
            cmd.push_str(&orient_arg);

            let shell = match adb.open_stream(&cmd, Duration::from_secs(5)) {
                Ok(s) => s,
                Err(e) => {
                    events
                        .lock()
                        .unwrap()
                        .push_back(UiEvent::SessionError(format!("Mở server shell lỗi: {e}")));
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
                            g.push_str(&chunk);
                            if g.len() > 1024 {
                                g.truncate(1024);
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
                    events.lock().unwrap().push_back(UiEvent::SessionError(msg));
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
                        events.lock().unwrap().push_back(UiEvent::SessionError(msg));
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
                    self.events
                        .lock()
                        .unwrap()
                        .push_back(UiEvent::SessionError("Kết nối điều khiển đã ngắt.".into()));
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
                    events: Arc::clone(&events),
                    ctx: ctx_c.clone(),
                    rtt_ms: rtt_for_cl,
                    ping_tracker: ping_for_cl,
                })),
            ));
            *ctrl_slot.lock().unwrap() = Some(Arc::clone(&ctrl));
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

    fn sync_audio_config(&self) {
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

    fn sync_mic_capture(&mut self) {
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

    fn push_omnidrop_card(&mut self, from_name: String, kind: OmniDropKind) {
        let id = self.next_omnidrop_id();
        self.omnidrop_cards.push_front(OmniDropCard {
            id,
            from_name,
            received_at: Instant::now(),
            kind,
        });
        while self.omnidrop_cards.len() > 20 {
            self.omnidrop_cards.pop_back();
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

    fn open_app_from_notif(&mut self, payload: NotificationPayload, ctx: &egui::Context) {
        if let Some((ip, port)) = self.resolve_peer_for_notif(&payload) {
            if let Some(cp) = &self.continuity {
                let cp = Arc::clone(cp);
                let nk = payload.notif_key.clone();
                let pkg = payload.pkg.clone();
                std::thread::spawn(move || {
                    let _ = cp.send_notif_action(&ip, port, &nk, &pkg, "open", None);
                });
            }
        }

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

        let launched_msg = if let Some(m) = &self.active {
            if m.connected && !m.watch_only_multicast {
                if let Some(cc) = &m.ctrl {
                    cc.send_launch_package(
                        &payload.pkg,
                        if payload.notif_key.is_empty() {
                            None
                        } else {
                            Some(payload.notif_key.as_str())
                        },
                    );
                    Some(format!(
                        "Đang mở {} trên {}",
                        if payload.app_name.is_empty() {
                            &payload.pkg
                        } else {
                            &payload.app_name
                        },
                        m.device.name
                    ))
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

    fn dismiss_mirrored_notif(&mut self, notif_key: &str) {
        let matched = self
            .notifications
            .iter()
            .find(|n| n.payload.notif_key == notif_key)
            .map(|n| self.resolve_peer_for_notif(&n.payload))
            .flatten();
        self.notifications.retain(|n| n.payload.notif_key != notif_key);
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

    fn send_reply_for_notif(&mut self, notif_key: &str, reply_text: &str) {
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
                let msg = match cp.send_notif_action(&ip, port, &nk, &pkg, "reply", Some(&txt)) {
                    Ok(()) => format!("Đã gửi trả lời nhanh tới {label}"),
                    Err(e) => format!("Lỗi gửi trả lời: {e}"),
                };
                ev.lock().unwrap().push_back(UiEvent::Status(msg));
                if let Some(c) = ctx {
                    c.request_repaint();
                }
            });
        }
        self.notifications.retain(|n| n.payload.notif_key != notif_key);
    }

    fn send_clipboard_image_now(&mut self, target_peer: Option<(String, u16, String)>) {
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
                UiEvent::SessionConnected {
                    adb,
                    ctrl,
                    video_rx,
                    audio_rx,
                    shell_stream,
                    model,
                    release,
                } => {
                    if let Some(m) = &mut self.active {
                        m.adb = Some(adb);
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
                    }
                    self.sync_mic_capture();
                }
                UiEvent::SessionError(err) => {
                    if let Some(m) = &mut self.active {
                        m.connected = false;
                        m.status = err.clone();
                    }
                    self.set_toast(err);
                }
                UiEvent::Telemetry(t) => {
                    if let Some(m) = &mut self.active {
                        if t.video_width > 0 && t.video_height > 0 {
                            m.video_w = t.video_width;
                            m.video_h = t.video_height;
                        }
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
                    if let Some(m) = &mut self.active {
                        m.device_health = Some(health);
                        let sensitive = health.keyguard_locked || health.secure_screen;
                        if sensitive && !m.last_health_sensitive && !m.watch_only_multicast {
                            trigger_refresh = true;
                            peer_ip = m.device.ip.clone();
                        }
                        m.last_health_sensitive = sensitive;
                    }
                    if trigger_refresh {
                        self.dispatch_secure_ui_action(&peer_ip, "refresh", -1, -1.0, -1.0, false, 0, "");
                    }
                }
                UiEvent::SecureUiUpdated { from_ip, mut snapshot } => {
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
                            if !snapshot.secure && m.secure_ui.as_ref().map(|s| s.secure).unwrap_or(false) {
                                m.secure_secret_draft.clear();
                            }
                            if snapshot.w <= 0 {
                                snapshot.w = 1440;
                            }
                            if snapshot.h <= 0 {
                                snapshot.h = 2960;
                            }
                            m.secure_ui = Some(snapshot);
                        }
                    }
                }
                UiEvent::HapticTriggered(event) => {
                    if event.kind != HAPTIC_OFF {
                        if let Some(m) = &mut self.active {
                            m.last_haptic = Some((event, Instant::now()));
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
                        if let Some(cp) = &self.continuity {
                            cp.broadcast_clipboard(&text);
                        }
                        self.set_toast("Đã đồng bộ clipboard từ VM");
                    }
                }
                UiEvent::ContinuityPeers(list) => {
                    let mut store_dirty = false;
                    for p in &list {
                        if p.role.eq_ignore_ascii_case("agent") && p.adb_port > 0 {
                            if let Some(cp) = &self.continuity {
                                cp.add_hint_ip(&p.ip);
                            }
                            let already = self.devices.iter().any(|d| {
                                d.ip == p.ip && d.port == p.adb_port && (p.name.is_empty() || d.name == p.name)
                            });
                            if !already {
                                self.store.upsert_device(&p.name, &p.ip, p.adb_port, "");
                                store_dirty = true;
                            }
                        }
                    }
                    if store_dirty {
                        self.devices = self.store.load_devices();
                    }
                    for d in &mut self.devices {
                        if list.iter().any(|p| p.role.eq_ignore_ascii_case("agent") && p.adb_port > 0 && p.ip == d.ip && p.adb_port == d.port) {
                            d.online = true;
                        }
                    }
                    self.continuity_peers = list;
                }
                UiEvent::ContinuityClipboard { from, text } => {
                    if !text.is_empty() && text != self.last_synced_clip && self.prefs.auto_sync_clipboard {
                        self.last_synced_clip = text.clone();
                        if let Some(cb) = &mut self.clipboard {
                            let _ = cb.set_text(text.clone());
                        }
                        if let Some(m) = &self.active {
                            if let Some(cc) = &m.ctrl {
                                cc.send_set_clipboard(&text);
                            }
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
                        self.notifications
                            .retain(|n| n.payload.notif_key != payload.notif_key);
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
                        self.notifications.pop_back();
                    }
                }
                UiEvent::ContinuityNotifRemoved { notif_key } => {
                    self.notifications
                        .retain(|n| n.payload.notif_key != notif_key);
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
                    self.devices = devs;
                    self.usb_devices = usb_devs;
                    self.local_ip = lip;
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
            if let Some(cb) = &mut self.clipboard {
                let text_opt = cb.get_text().ok().filter(|t| !t.is_empty());
                if let Some(txt) = text_opt {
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
                    }
                } else if let Ok(img) = cb.get_image() {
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

    fn fetch_dir_async(&self, adb: AdbSession, dir: String) {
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

    fn pull_file_async(&self, adb: AdbSession, remote_path: String, filename: String) {
        let events = Arc::clone(&self.events);
        let ctx = self.ctx_ref.clone();
        std::thread::spawn(move || {
            let dl_dir = ContinuityPeer::default_download_dir();
            let _ = std::fs::create_dir_all(&dl_dir);
            let dst = dl_dir.join(pixel_core::continuity::sanitize_filename(&filename));
            match File::create(&dst) {
                Ok(mut f) => match adb.pull_file_sync_to(&remote_path, &mut f) {
                    Ok(()) => events
                        .lock()
                        .unwrap()
                        .push_back(UiEvent::Status(format!("Đã tải về {}", dst.display()))),
                    Err(e) => events
                        .lock()
                        .unwrap()
                        .push_back(UiEvent::Status(format!("Lỗi tải {filename}: {e}"))),
                },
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

    fn push_or_install_path_async(&self, adb: AdbSession, path: PathBuf, target_dir: String) {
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
                            Ok(out) => events.lock().unwrap().push_back(UiEvent::Status(format!(
                                "Cài APK {name}: {}",
                                out.trim()
                            ))),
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
                            Ok(()) => events
                                .lock()
                                .unwrap()
                                .push_back(UiEvent::Status(format!("Đã đẩy {safe} -> {remote}"))),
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

    fn capture_screenshot_async(&self, adb: AdbSession) {
        let events = Arc::clone(&self.events);
        let ctx = self.ctx_ref.clone();
        std::thread::spawn(move || {
            let tmp_remote = format!("/data/local/tmp/shot_{}.png", std::process::id());
            let _ = adb.exec_shell(&format!("screencap -p '{tmp_remote}'"), Duration::from_secs(6));
            match adb.pull_file_sync(&tmp_remote) {
                Ok(png) => {
                    let _ = adb.exec_shell(&format!("rm -f '{tmp_remote}'"), Duration::from_secs(2));
                    let dl = ContinuityPeer::default_download_dir();
                    let _ = std::fs::create_dir_all(&dl);
                    let out = dl.join(format!(
                        "pixel_shot_{}.png",
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_secs())
                            .unwrap_or(0)
                    ));
                    if std::fs::write(&out, &png).is_ok() {
                        events.lock().unwrap().push_back(UiEvent::Status(format!(
                            "Đã lưu ảnh VM: {}",
                            out.display()
                        )));
                    }
                }
                Err(e) => {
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

    fn load_apps_async(&self, adb: AdbSession) {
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

    fn render_dashboard(&mut self, ctx: &egui::Context) {
        if self.last_device_probe.elapsed() >= Duration::from_secs(4) {
            self.last_device_probe = Instant::now();
            self.trigger_device_probe(false);
        }

        let mut open_mcast_watch = false;
        let central_frame = egui::Frame::central_panel(&ctx.style())
            .fill(egui::Color32::from_rgb(18, 21, 28))
            .inner_margin(egui::Margin::symmetric(16.0, 14.0));
        egui::CentralPanel::default()
            .frame(central_frame)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let content_w = ui.available_width();
                        // Studio Header
                        let header_right_w = 278.0_f32;
                        let header_left_w = (content_w - header_right_w - 8.0).max(160.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            ui.allocate_ui_with_layout(
                                egui::vec2(header_left_w, 42.0),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 10.0;
                                    let (badge_rect, _) = ui.allocate_exact_size(
                                        egui::vec2(36.0, 36.0),
                                        egui::Sense::hover(),
                                    );
                                    if ui.is_rect_visible(badge_rect) {
                                        ui.painter().rect(
                                            badge_rect,
                                            10.0,
                                            egui::Color32::from_rgb(24, 52, 98),
                                            egui::Stroke::new(
                                                1.0_f32,
                                                egui::Color32::from_rgba_unmultiplied(56, 189, 248, 120),
                                            ),
                                        );
                                        let ico_r = egui::Rect::from_center_size(
                                            badge_rect.center(),
                                            egui::vec2(20.0, 20.0),
                                        );
                                        icons::draw_icon(
                                            ui.painter(),
                                            ico_r,
                                            Icon::Smartphone,
                                            egui::Color32::from_rgb(125, 211, 252),
                                        );
                                    }
                                    let online_n = self.devices.iter().filter(|d| d.online).count();
                                    let usb_n = self.usb_devices.iter().filter(|u| u.is_ready()).count();
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 1.0;
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new("Omni-Cute")
                                                    .size(19.0)
                                                    .strong()
                                                    .color(egui::Color32::from_rgb(248, 250, 252)),
                                            )
                                            .truncate(),
                                        );
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(format!(
                                                    "{usb_n} USB • {online_n} Online • {} Peers • LAN: {}",
                                                    self.continuity_peers.len(),
                                                    self.local_ip
                                                ))
                                                .size(11.5)
                                                .color(egui::Color32::from_rgb(148, 163, 184)),
                                            )
                                            .truncate(),
                                        );
                                    });
                                },
                            );

                            ui.allocate_ui_with_layout(
                                egui::vec2(header_right_w, 42.0),
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    let scanning = self.scanning.load(Ordering::Relaxed);
                                    if ui
                                        .add_enabled_ui(!scanning, |ui| {
                                            icons::icon_text_button(
                                                ui,
                                                Icon::RefreshCw,
                                                egui::Color32::from_rgb(96, 165, 250),
                                                if scanning { "Đang quét..." } else { "Quét" },
                                                28.0,
                                                12.0,
                                                None,
                                                None,
                                            )
                                        })
                                        .inner
                                        .clicked()
                                    {
                                        self.trigger_device_probe(true);
                                    }
                                    if icons::icon_text_button(
                                        ui,
                                        Icon::QrCode,
                                        egui::Color32::from_rgb(56, 189, 248),
                                        "Ghép QR",
                                        28.0,
                                        12.0,
                                        None,
                                        None,
                                    )
                                    .clicked()
                                    {
                                        let sid = format!("studio-pm-{}", std::process::id() % 10000);
                                        let pass = format!("{:06}", (std::process::id() * 7919) % 1_000_000);
                                        self.qr_payload = build_adb_qr_payload(&sid, &pass);
                                        self.qr_matrix = generate_qr_matrix(&self.qr_payload).unwrap_or_default();
                                        self.show_qr_modal = true;
                                    }
                                    if icons::icon_text_button(
                                        ui,
                                        Icon::Plus,
                                        egui::Color32::from_rgb(203, 213, 225),
                                        "Thêm IP",
                                        28.0,
                                        12.0,
                                        None,
                                        None,
                                    )
                                    .clicked()
                                    {
                                        self.show_add_dialog = true;
                                    }
                                    let notif_n = self.notifications.len();
                                    let notif_lbl = if notif_n > 0 {
                                        format!("{notif_n}")
                                    } else {
                                        String::new()
                                    };
                                    let notif_fill = if self.show_notif_hub {
                                        Some(egui::Color32::from_rgba_unmultiplied(59, 130, 246, 85))
                                    } else {
                                        None
                                    };
                                    if icons::icon_text_button(
                                        ui,
                                        Icon::Bell,
                                        egui::Color32::from_rgb(96, 165, 250),
                                        &notif_lbl,
                                        28.0,
                                        12.0,
                                        notif_fill,
                                        None,
                                    )
                                    .on_hover_text("Trung tâm thông báo Android (PXDR v2)")
                                    .clicked()
                                    {
                                        self.show_notif_hub = !self.show_notif_hub;
                                    }
                                },
                            );
                        });

                        ui.add_space(10.0);

                        // Mode Selector Studio Card (equal 1/3 width segmented tabs)
                        let mut selected_mode = ConnectionMode::from_pref(&self.prefs.connection_mode);
                        egui::Frame::none()
                            .fill(egui::Color32::from_rgb(23, 28, 39))
                            .stroke(egui::Stroke::new(
                                1.0_f32,
                                egui::Color32::from_rgba_unmultiplied(56, 189, 248, 65),
                            ))
                            .rounding(12.0)
                            .inner_margin(10.0)
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                egui::Frame::none()
                                    .fill(egui::Color32::from_rgb(14, 18, 27))
                                    .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_white_alpha(20)))
                                    .rounding(9.0)
                                    .inner_margin(3.0)
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        let tray_w = ui.available_width();
                                        let seg_w = ((tray_w - 8.0) / 3.0).max(96.0);
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 4.0;
                                            for m in [
                                                ConnectionMode::Usb,
                                                ConnectionMode::WifiSmooth,
                                                ConnectionMode::WifiFull,
                                            ] {
                                                let active = selected_mode == m;
                                                let (m_ico, base_col) = match m {
                                                    ConnectionMode::Usb => (Icon::Usb, egui::Color32::from_rgb(56, 189, 248)),
                                                    ConnectionMode::WifiSmooth => (Icon::Zap, egui::Color32::from_rgb(250, 204, 21)),
                                                    ConnectionMode::WifiFull => (Icon::Film, egui::Color32::from_rgb(167, 139, 250)),
                                                };
                                                let (rect, resp) = ui.allocate_exact_size(
                                                    egui::vec2(seg_w, 30.0),
                                                    egui::Sense::click(),
                                                );
                                                if ui.is_rect_visible(rect) {
                                                    let fill = if active {
                                                        egui::Color32::from_rgb(37, 99, 235)
                                                    } else if resp.hovered() {
                                                        egui::Color32::from_rgb(31, 38, 54)
                                                    } else {
                                                        egui::Color32::TRANSPARENT
                                                    };
                                                    ui.painter().rect_filled(rect, 7.0, fill);
                                                    let txt_col = if active {
                                                        egui::Color32::WHITE
                                                    } else {
                                                        egui::Color32::from_rgb(203, 213, 225)
                                                    };
                                                    let ico_col = if active { egui::Color32::WHITE } else { base_col };
                                                    let galley = ui.painter().layout_no_wrap(
                                                        m.label_vi().to_string(),
                                                        egui::FontId::proportional(12.5),
                                                        txt_col,
                                                    );
                                                    let ico_sz = 14.0_f32;
                                                    let gap = 5.5_f32;
                                                    let total_w = ico_sz + gap + galley.size().x;
                                                    let start_x = rect.center().x - total_w * 0.5;
                                                    let ico_rect = egui::Rect::from_center_size(
                                                        egui::pos2(start_x + ico_sz * 0.5, rect.center().y),
                                                        egui::vec2(ico_sz, ico_sz),
                                                    );
                                                    icons::draw_icon(ui.painter(), ico_rect, m_ico, ico_col);
                                                    ui.painter().galley(
                                                        egui::pos2(
                                                            start_x + ico_sz + gap,
                                                            rect.center().y - galley.size().y * 0.5,
                                                        ),
                                                        galley,
                                                        txt_col,
                                                    );
                                                }
                                                if resp.clicked() {
                                                    selected_mode = m;
                                                    self.prefs.connection_mode = m.as_pref().to_string();
                                                    self.store.save_prefs(&self.prefs);
                                                }
                                            }
                                        });
                                    });

                                ui.add_space(7.0);
                                ui.label(
                                    egui::RichText::new(selected_mode.desc_vi())
                                        .size(11.5)
                                        .color(egui::Color32::from_rgb(203, 213, 225)),
                                );
                                ui.add_space(3.0);
                                let card_w = ui.available_width();
                                let mcast_btn_w = 166.0_f32;
                                let gpu_w = (card_w - mcast_btn_w - 8.0).max(140.0);
                                let (grp, vp, ap) = normalized_multicast_endpoint(&self.prefs);
                                ui.horizontal(|ui| {
                                    ui.allocate_ui_with_layout(
                                        egui::vec2(gpu_w, 26.0),
                                        egui::Layout::left_to_right(egui::Align::Center),
                                        |ui| {
                                            ui.spacing_mut().item_spacing.x = 5.0;
                                            icons::allocate_icon(
                                                ui,
                                                Icon::Zap,
                                                13.0,
                                                egui::Color32::from_rgb(125, 211, 252),
                                            );
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(format!(
                                                        "{} • Aeron v5.0",
                                                        self.active_gpu_label
                                                    ))
                                                    .size(11.0)
                                                    .color(egui::Color32::from_rgb(125, 211, 252)),
                                                )
                                                .truncate(),
                                            );
                                        },
                                    );
                                    ui.allocate_ui_with_layout(
                                        egui::vec2(mcast_btn_w, 26.0),
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if icons::icon_text_button(
                                                ui,
                                                Icon::Radio,
                                                egui::Color32::from_rgb(52, 211, 153),
                                                "Xem Multicast (1→N)",
                                                25.0,
                                                11.5,
                                                Some(egui::Color32::from_rgb(15, 58, 52)),
                                                Some(egui::Color32::from_rgb(167, 243, 208)),
                                            )
                                            .on_hover_text(format!(
                                                "Nhận luồng thụ động {grp}:{vp}/{ap} (không chiếm ADB)"
                                            ))
                                            .clicked()
                                            {
                                                open_mcast_watch = true;
                                            }
                                        },
                                    );
                                });
                            });

                        ui.add_space(10.0);

                        // Device Cards Section
                        let mut launch_target: Option<LaunchTarget> = None;
                        let mut enable_wifi_usb: Option<UsbAdbDevice> = None;

                        if !self.usb_devices.is_empty() || selected_mode == ConnectionMode::Usb {
                            ui.label(
                                egui::RichText::new("Thiết bị USB trực tiếp (:5037)")
                                    .strong()
                                    .size(13.0)
                                    .color(egui::Color32::from_rgb(203, 213, 225)),
                            );
                            ui.add_space(4.0);
                            if self.usb_devices.is_empty() {
                                egui::Frame::none()
                                    .fill(egui::Color32::from_rgb(24, 28, 39))
                                    .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_white_alpha(20)))
                                    .rounding(12.0)
                                    .inner_margin(12.0)
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.label(
                                            egui::RichText::new("Chưa thấy thiết bị USB. Cắm cáp và bật USB Debugging trên Android.")
                                                .size(12.0)
                                                .color(egui::Color32::from_rgb(148, 163, 184)),
                                        );
                                    });
                                ui.add_space(8.0);
                            } else {
                                for u in &self.usb_devices {
                                    let ready = u.is_ready();
                                    let card_stroke = if ready {
                                        egui::Color32::from_rgba_unmultiplied(34, 197, 94, 95)
                                    } else {
                                        egui::Color32::from_rgba_unmultiplied(245, 158, 11, 95)
                                    };
                                    egui::Frame::none()
                                        .fill(egui::Color32::from_rgb(24, 32, 39))
                                        .stroke(egui::Stroke::new(1.0_f32, card_stroke))
                                        .rounding(12.0)
                                        .inner_margin(egui::Margin::symmetric(12.0, 10.0))
                                        .show(ui, |ui| {
                                            ui.set_min_width(ui.available_width());
                                            let inner_w = ui.available_width();
                                            let actions_w = 216.0_f32;
                                            let center_w = (inner_w - 40.0 - actions_w - 18.0).max(110.0);
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 10.0;
                                                let (sq_rect, _) = ui.allocate_exact_size(
                                                    egui::vec2(38.0, 38.0),
                                                    egui::Sense::hover(),
                                                );
                                                if ui.is_rect_visible(sq_rect) {
                                                    ui.painter().rect(
                                                        sq_rect,
                                                        10.0,
                                                        if ready {
                                                            egui::Color32::from_rgb(18, 45, 38)
                                                        } else {
                                                            egui::Color32::from_rgb(46, 36, 22)
                                                        },
                                                        egui::Stroke::new(1.0_f32, card_stroke),
                                                    );
                                                    icons::draw_icon(
                                                        ui.painter(),
                                                        egui::Rect::from_center_size(sq_rect.center(), egui::vec2(19.0, 19.0)),
                                                        Icon::Usb,
                                                        if ready {
                                                            egui::Color32::from_rgb(74, 222, 128)
                                                        } else {
                                                            egui::Color32::from_rgb(251, 191, 36)
                                                        },
                                                    );
                                                }

                                                ui.allocate_ui_with_layout(
                                                    egui::vec2(center_w, 40.0),
                                                    egui::Layout::top_down(egui::Align::Min),
                                                    |ui| {
                                                        ui.spacing_mut().item_spacing.y = 3.0;
                                                        ui.add(
                                                            egui::Label::new(
                                                                egui::RichText::new(u.display_name())
                                                                    .size(14.5)
                                                                    .strong()
                                                                    .color(egui::Color32::WHITE),
                                                            )
                                                            .truncate(),
                                                        );
                                                        let meta = if u.usb_path.is_empty() {
                                                            format!("{} • Serial: {}", if ready { "USB Sẵn sàng" } else { &u.state }, u.serial)
                                                        } else {
                                                            format!("{} • {} • {}", if ready { "USB Sẵn sàng" } else { &u.state }, u.serial, u.usb_path)
                                                        };
                                                        ui.add(
                                                            egui::Label::new(
                                                                egui::RichText::new(meta)
                                                                    .size(11.5)
                                                                    .color(egui::Color32::from_rgb(148, 163, 184)),
                                                            )
                                                            .truncate(),
                                                        );
                                                    },
                                                );

                                                ui.allocate_ui_with_layout(
                                                    egui::vec2(actions_w, 38.0),
                                                    egui::Layout::right_to_left(egui::Align::Center),
                                                    |ui| {
                                                        ui.spacing_mut().item_spacing.x = 6.0;
                                                        if ui
                                                            .add_enabled_ui(ready, |ui| {
                                                                icons::icon_text_button(
                                                                    ui,
                                                                    Icon::Usb,
                                                                    egui::Color32::WHITE,
                                                                    "Mở USB",
                                                                    30.0,
                                                                    12.0,
                                                                    Some(egui::Color32::from_rgb(37, 99, 235)),
                                                                    Some(egui::Color32::WHITE),
                                                                )
                                                            })
                                                            .inner
                                                            .clicked()
                                                        {
                                                            launch_target = Some(LaunchTarget::Usb(u.clone()));
                                                        }
                                                        if ui
                                                            .add_enabled_ui(ready, |ui| {
                                                                icons::icon_text_button(
                                                                    ui,
                                                                    Icon::Wifi,
                                                                    egui::Color32::from_rgb(52, 211, 153),
                                                                    "Bật :5555",
                                                                    30.0,
                                                                    11.5,
                                                                    None,
                                                                    None,
                                                                )
                                                            })
                                                            .inner
                                                            .clicked()
                                                        {
                                                            enable_wifi_usb = Some(u.clone());
                                                        }
                                                    },
                                                );
                                            });
                                        });
                                    ui.add_space(6.0);
                                }
                            }
                        }

                        if self.devices.is_empty() && self.usb_devices.is_empty() {
                            egui::Frame::none()
                                .fill(egui::Color32::from_rgb(24, 28, 39))
                                .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_white_alpha(22)))
                                .rounding(12.0)
                                .inner_margin(14.0)
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.label(
                                        egui::RichText::new("Chưa phát hiện thiết bị Wi-Fi ADB. Hãy bấm '+ Thêm IP', '+ Ghép QR' hoặc 'Quét'.")
                                            .size(12.5)
                                            .color(egui::Color32::from_rgb(148, 163, 184)),
                                    );
                                });
                            ui.add_space(8.0);
                        }

                        let mut delete_id: Option<String> = None;
                        for d in &self.devices {
                            let border_col = if d.online {
                                egui::Color32::from_rgba_unmultiplied(34, 197, 94, 95)
                            } else {
                                egui::Color32::from_white_alpha(26)
                            };
                            egui::Frame::none()
                                .fill(egui::Color32::from_rgb(25, 30, 42))
                                .stroke(egui::Stroke::new(1.0_f32, border_col))
                                .rounding(12.0)
                                .inner_margin(egui::Margin::symmetric(12.0, 10.0))
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    let inner_w = ui.available_width();
                                    let actions_w = 182.0_f32;
                                    let center_w = (inner_w - 40.0 - actions_w - 20.0).max(110.0);
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 10.0;
                                        // Left squircle icon
                                        let (sq_rect, _) = ui.allocate_exact_size(
                                            egui::vec2(38.0, 38.0),
                                            egui::Sense::hover(),
                                        );
                                        if ui.is_rect_visible(sq_rect) {
                                            ui.painter().rect(
                                                sq_rect,
                                                10.0,
                                                if d.online {
                                                    egui::Color32::from_rgb(18, 44, 37)
                                                } else {
                                                    egui::Color32::from_rgb(31, 37, 52)
                                                },
                                                egui::Stroke::new(1.0_f32, border_col),
                                            );
                                            icons::draw_icon(
                                                ui.painter(),
                                                egui::Rect::from_center_size(sq_rect.center(), egui::vec2(19.0, 19.0)),
                                                if d.online { Icon::Smartphone } else { Icon::Wifi },
                                                if d.online {
                                                    egui::Color32::from_rgb(74, 222, 128)
                                                } else {
                                                    egui::Color32::from_rgb(100, 116, 139)
                                                },
                                            );
                                        }

                                        // Center strictly bounded column (never overlaps actions!)
                                        ui.allocate_ui_with_layout(
                                            egui::vec2(center_w, 42.0),
                                            egui::Layout::top_down(egui::Align::Min),
                                            |ui| {
                                                ui.spacing_mut().item_spacing.y = 3.0;
                                                let badge_reserve = 112.0_f32;
                                                let max_name_w = (center_w - badge_reserve).max(60.0);
                                                let name_galley = ui.painter().layout_no_wrap(
                                                    d.name.clone(),
                                                    egui::FontId::proportional(15.0),
                                                    egui::Color32::WHITE,
                                                );
                                                let actual_name_w = name_galley.size().x.min(max_name_w);

                                                ui.allocate_ui_with_layout(
                                                    egui::vec2(center_w, 21.0),
                                                    egui::Layout::left_to_right(egui::Align::Center),
                                                    |ui| {
                                                        ui.spacing_mut().item_spacing.x = 6.0;
                                                        ui.allocate_ui_with_layout(
                                                            egui::vec2(actual_name_w, 20.0),
                                                            egui::Layout::left_to_right(egui::Align::Center),
                                                            |ui| {
                                                                ui.add(
                                                                    egui::Label::new(
                                                                        egui::RichText::new(&d.name)
                                                                            .size(15.0)
                                                                            .strong()
                                                                            .color(if d.online {
                                                                                egui::Color32::from_rgb(248, 250, 252)
                                                                            } else {
                                                                                egui::Color32::from_rgb(186, 198, 214)
                                                                            }),
                                                                    )
                                                                    .truncate(),
                                                                );
                                                            },
                                                        );
                                                        let (dot_col, status_txt, pill_bg) = if d.online {
                                                            (
                                                                egui::Color32::from_rgb(74, 222, 128),
                                                                "Online",
                                                                egui::Color32::from_rgba_unmultiplied(34, 197, 94, 38),
                                                            )
                                                        } else {
                                                            (
                                                                egui::Color32::from_rgb(148, 163, 184),
                                                                "Offline",
                                                                egui::Color32::from_rgba_unmultiplied(100, 116, 139, 38),
                                                            )
                                                        };
                                                        draw_dashboard_pill(ui, Some(dot_col), status_txt, dot_col, pill_bg);
                                                        draw_dashboard_pill(
                                                            ui,
                                                            None,
                                                            "Wi-Fi",
                                                            egui::Color32::from_rgb(186, 198, 214),
                                                            egui::Color32::from_rgba_unmultiplied(255, 255, 255, 18),
                                                        );
                                                    },
                                                );

                                                let host_disp = if d.port == 5555 {
                                                    d.ip.clone()
                                                } else {
                                                    format_host_port(&d.ip, d.port)
                                                };
                                                let meta = if d.android_version.is_empty() {
                                                    host_disp
                                                } else {
                                                    format!("{} • {}", d.android_version, host_disp)
                                                };
                                                ui.allocate_ui_with_layout(
                                                    egui::vec2(center_w, 17.0),
                                                    egui::Layout::left_to_right(egui::Align::Center),
                                                    |ui| {
                                                        ui.add(
                                                            egui::Label::new(
                                                                egui::RichText::new(meta)
                                                                    .size(11.5)
                                                                    .color(egui::Color32::from_rgb(148, 163, 184)),
                                                            )
                                                            .truncate(),
                                                        );
                                                    },
                                                );
                                            },
                                        );

                                        // Right fixed-width action cluster
                                        ui.allocate_ui_with_layout(
                                            egui::vec2(actions_w, 38.0),
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                ui.spacing_mut().item_spacing.x = 6.0;
                                                if icons::icon_only_button(
                                                    ui,
                                                    Icon::Trash2,
                                                    egui::Color32::from_rgb(248, 113, 113),
                                                    28.0,
                                                    false,
                                                    "Xóa khỏi lịch sử",
                                                )
                                                .clicked()
                                                {
                                                    delete_id = Some(d.id.clone());
                                                }
                                                if icons::icon_only_button(
                                                    ui,
                                                    Icon::RotateCcw,
                                                    egui::Color32::from_rgb(186, 198, 214),
                                                    28.0,
                                                    false,
                                                    "Reset độ phân giải gốc (wm size reset)",
                                                )
                                                .clicked()
                                                {
                                                    let ip = d.ip.clone();
                                                    let port = d.port;
                                                    let ev = Arc::clone(&self.events);
                                                    let ctx_c = self.ctx_ref.clone();
                                                    std::thread::spawn(move || {
                                                        let res = connect_wifi_preferred(
                                                            &ip,
                                                            port,
                                                            Duration::from_secs(10),
                                                            None,
                                                        )
                                                        .and_then(|adb| {
                                                            adb.reset_display().map_err(|e| e.to_string())
                                                        });
                                                        let msg = match res {
                                                            Ok(_) => "Đã reset độ phân giải Pixel gốc".into(),
                                                            Err(e) => format!("Reset màn hình lỗi: {e}"),
                                                        };
                                                        ev.lock().unwrap().push_back(UiEvent::Status(msg));
                                                        if let Some(c) = ctx_c {
                                                            c.request_repaint();
                                                        }
                                                    });
                                                }
                                                let (btn_ico, btn_label, btn_fill, btn_fg) = match selected_mode {
                                                    ConnectionMode::WifiFull => (
                                                        Icon::Film,
                                                        if d.online { "TCP Đầy đủ" } else { "Thử lại" },
                                                        if d.online {
                                                            egui::Color32::from_rgb(109, 40, 217)
                                                        } else {
                                                            egui::Color32::from_rgb(41, 48, 66)
                                                        },
                                                        egui::Color32::WHITE,
                                                    ),
                                                    _ => (
                                                        Icon::Zap,
                                                        if d.online { "Điều khiển" } else { "Thử lại" },
                                                        if d.online {
                                                            egui::Color32::from_rgb(37, 99, 235)
                                                        } else {
                                                            egui::Color32::from_rgb(41, 48, 66)
                                                        },
                                                        egui::Color32::WHITE,
                                                    ),
                                                };
                                                if icons::icon_text_button(
                                                    ui,
                                                    btn_ico,
                                                    btn_fg,
                                                    btn_label,
                                                    30.0,
                                                    12.0,
                                                    Some(btn_fill),
                                                    Some(btn_fg),
                                                )
                                                .clicked()
                                                {
                                                    launch_target = Some(LaunchTarget::Wifi {
                                                        device: d.clone(),
                                                        reliable_tcp: selected_mode == ConnectionMode::WifiFull,
                                                    });
                                                }
                                            },
                                        );
                                    });
                                });
                            ui.add_space(7.0);
                        }

                        if let Some(u) = enable_wifi_usb {
                            self.enable_wifi_from_usb(u);
                        }
                        if let Some(id) = delete_id {
                            self.store.remove_device(&id);
                            self.devices = self.store.load_devices();
                        }
                        if let Some(t) = launch_target {
                            self.start_mirror_session(t, ctx);
                        }

                        ui.add_space(3.0);

                        // OmniDrop & Continuity Studio Card
                        let mut send_img_peer: Option<(String, u16, String)> = None;
                        let mut send_img_all = false;
                        egui::Frame::none()
                            .fill(egui::Color32::from_rgb(21, 25, 36))
                            .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_white_alpha(24)))
                            .rounding(12.0)
                            .inner_margin(12.0)
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                let cw = ui.available_width();
                                let c_right_w = 236.0_f32;
                                let c_left_w = (cw - c_right_w - 8.0).max(120.0);
                                ui.horizontal(|ui| {
                                    ui.allocate_ui_with_layout(
                                        egui::vec2(c_left_w, 26.0),
                                        egui::Layout::left_to_right(egui::Align::Center),
                                        |ui| {
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new("OmniDrop & Clipboard")
                                                        .size(13.5)
                                                        .strong()
                                                        .color(egui::Color32::from_rgb(241, 245, 249)),
                                                )
                                                .truncate(),
                                            );
                                        },
                                    );
                                    ui.allocate_ui_with_layout(
                                        egui::vec2(c_right_w, 26.0),
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.spacing_mut().item_spacing.x = 5.0;
                                            if icons::icon_button(ui, Icon::RefreshCw, egui::Color32::from_rgb(96, 165, 250), "Dò peer").clicked() {
                                                if let Some(cp) = &self.continuity {
                                                    cp.announce_now();
                                                    self.set_toast("Đã phát tín hiệu Continuity trên LAN");
                                                }
                                            }
                                            if icons::icon_button(ui, Icon::Plus, egui::Color32::from_rgb(203, 213, 225), "IP").clicked() {
                                                self.show_peer_ip_modal = true;
                                            }
                                            if icons::icon_button(ui, Icon::Image, egui::Color32::from_rgb(192, 132, 252), "Ảnh Clip")
                                                .on_hover_text("Phát ảnh đang có trong Clipboard")
                                                .clicked()
                                            {
                                                send_img_all = true;
                                            }
                                        },
                                    );
                                });
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(format!(
                                            "Thư mục nhận: {}",
                                            ContinuityPeer::default_download_dir().display()
                                        ))
                                        .size(11.0)
                                        .color(egui::Color32::from_rgb(148, 163, 184)),
                                    )
                                    .truncate(),
                                );
                                ui.add_space(6.0);
                                if self.continuity_peers.is_empty() {
                                    ui.label(
                                        egui::RichText::new("Chưa phát hiện peer. Mở Omni-Cute / OmniAgent trên thiết bị cùng Wi-Fi.")
                                            .size(11.5)
                                            .color(egui::Color32::from_rgb(148, 163, 184)),
                                    );
                                } else {
                                    let peers = self.continuity_peers.clone();
                                    for p in peers {
                                        let peer_w = ui.available_width();
                                        let peer_act_w = 194.0_f32;
                                        let peer_info_w = (peer_w - peer_act_w - 8.0).max(110.0);
                                        ui.horizontal(|ui| {
                                            ui.allocate_ui_with_layout(
                                                egui::vec2(peer_info_w, 24.0),
                                                egui::Layout::left_to_right(egui::Align::Center),
                                                |ui| {
                                                    ui.spacing_mut().item_spacing.x = 6.0;
                                                    let (dr, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
                                                    if ui.is_rect_visible(dr) {
                                                        ui.painter().circle_filled(dr.center(), 3.6, egui::Color32::from_rgb(74, 222, 128));
                                                    }
                                                    let role_badge = if p.role.eq_ignore_ascii_case("agent") {
                                                        if p.adb_port > 0 {
                                                            format!(" • Agent :{}", p.adb_port)
                                                        } else {
                                                            " • Agent".to_string()
                                                        }
                                                    } else if !p.role.is_empty() {
                                                        format!(" • {}", p.role)
                                                    } else {
                                                        String::new()
                                                    };
                                                    ui.add(
                                                        egui::Label::new(
                                                            egui::RichText::new(format!(
                                                                "{} ({} • {}{})",
                                                                p.name,
                                                                p.os.to_uppercase(),
                                                                p.ip,
                                                                role_badge
                                                            ))
                                                            .size(12.5)
                                                            .color(egui::Color32::from_rgb(209, 250, 229)),
                                                        )
                                                        .truncate(),
                                                    );
                                                },
                                            );
                                            ui.allocate_ui_with_layout(
                                                egui::vec2(peer_act_w, 24.0),
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    ui.spacing_mut().item_spacing.x = 5.0;
                                                    if icons::icon_button(ui, Icon::Clipboard, egui::Color32::from_rgb(96, 165, 250), "Clip").clicked() {
                                                        if let (Some(cp), Some(cb)) = (&self.continuity, &mut self.clipboard) {
                                                            if let Ok(txt) = cb.get_text() {
                                                                if !txt.is_empty() {
                                                                    let cp = Arc::clone(cp);
                                                                    let ip = p.ip.clone();
                                                                    let port = p.tcp_port;
                                                                    let pname = p.name.clone();
                                                                    let ev = Arc::clone(&self.events);
                                                                    std::thread::spawn(move || {
                                                                        match cp.send_clipboard_to(&ip, port, &txt) {
                                                                            Ok(()) => ev.lock().unwrap().push_back(UiEvent::Status(format!("Đã gửi clipboard -> {pname}"))),
                                                                            Err(e) => ev.lock().unwrap().push_back(UiEvent::Status(format!("Lỗi clip: {e}"))),
                                                                        }
                                                                    });
                                                                }
                                                            }
                                                        }
                                                    }
                                                    if icons::icon_button(ui, Icon::Image, egui::Color32::from_rgb(192, 132, 252), "Ảnh")
                                                        .on_hover_text("Gửi ảnh Clipboard qua PXDR v2")
                                                        .clicked()
                                                    {
                                                        send_img_peer = Some((p.ip.clone(), p.tcp_port, p.name.clone()));
                                                    }
                                                    if icons::icon_button(ui, Icon::Folder, egui::Color32::from_rgb(56, 189, 248), "Tệp").clicked() {
                                                        if let Some(file) = rfd::FileDialog::new().pick_file() {
                                                            if let Some(cp) = &self.continuity {
                                                                let cp = Arc::clone(cp);
                                                                let ip = p.ip.clone();
                                                                let port = p.tcp_port;
                                                                let pname = p.name.clone();
                                                                let ev = Arc::clone(&self.events);
                                                                std::thread::spawn(move || {
                                                                    match cp.send_file_path(&ip, port, &file) {
                                                                        Ok(()) => ev.lock().unwrap().push_back(UiEvent::Status(format!("Đã gửi tệp -> {pname}"))),
                                                                        Err(e) => ev.lock().unwrap().push_back(UiEvent::Status(format!("Lỗi gửi tệp: {e}"))),
                                                                    }
                                                                });
                                                            }
                                                        }
                                                    }
                                                },
                                            );
                                        });
                                        ui.add_space(3.0);
                                    }
                                }
                            });

                        if let Some(target) = send_img_peer {
                            self.send_clipboard_image_now(Some(target));
                        } else if send_img_all {
                            self.send_clipboard_image_now(None);
                        }

                        // OmniDrop Received Cards
                        if !self.omnidrop_cards.is_empty() {
                            ui.add_space(8.0);
                            let mut remove_card_id: Option<u64> = None;
                            let mut clear_cards = false;
                            let mut toast_after: Option<String> = None;
                            egui::Frame::none()
                                .fill(egui::Color32::from_rgb(20, 26, 38))
                                .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(56, 189, 248).linear_multiply(0.35)))
                                .rounding(12.0)
                                .inner_margin(12.0)
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        icons::icon_heading(
                                            ui,
                                            Icon::Download,
                                            egui::Color32::from_rgb(56, 189, 248),
                                            egui::RichText::new(format!("OmniDrop Đã Nhận ({})", self.omnidrop_cards.len())).size(13.5).strong(),
                                            15.0,
                                        );
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                            if ui.small_button("Xóa hết").clicked() {
                                                clear_cards = true;
                                            }
                                        });
                                    });
                                    ui.add_space(4.0);
                                    for card in &mut self.omnidrop_cards {
                                        egui::Frame::none()
                                            .fill(egui::Color32::from_rgb(27, 34, 49))
                                            .rounding(8.0)
                                            .inner_margin(8.0)
                                            .show(ui, |ui| {
                                                ui.set_min_width(ui.available_width());
                                                ui.horizontal(|ui| {
                                                    match &card.kind {
                                                        OmniDropKind::File { thumb: Some(tex), .. }
                                                        | OmniDropKind::ImageClip { thumb: Some(tex), .. } => {
                                                            ui.image((tex.id(), egui::vec2(44.0, 44.0)));
                                                        }
                                                        _ => {}
                                                    }
                                                    ui.vertical(|ui| {
                                                        match &mut card.kind {
                                                            OmniDropKind::File { path, size, .. } => {
                                                                let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("file");
                                                                let kb = (*size / 1024).max(1);
                                                                icons::icon_label(ui, Icon::File, egui::Color32::from_rgb(148, 163, 184), egui::RichText::new(format!("{name} ({kb} KB)")).strong().size(12.5));
                                                                ui.add(egui::Label::new(egui::RichText::new(format!("Từ {} • {}", card.from_name, path.display())).size(11.0).color(egui::Color32::from_rgb(148, 163, 184))).truncate());
                                                                ui.horizontal(|ui| {
                                                                    if ui.small_button("Mở ngay").clicked() {
                                                                        notifications::open_file(path);
                                                                    }
                                                                    if ui.small_button("Mở thư mục").clicked() {
                                                                        notifications::reveal_in_file_manager(path);
                                                                    }
                                                                });
                                                            }
                                                            OmniDropKind::ImageClip { width, height, png_bytes, saved_path, .. } => {
                                                                icons::icon_label(ui, Icon::Image, egui::Color32::from_rgb(192, 132, 252), egui::RichText::new(format!("Ảnh Clipboard ({width}×{height})")).strong().size(12.5));
                                                                ui.label(egui::RichText::new(format!("Từ {} • Đã nạp vào Clipboard hệ thống", card.from_name)).size(11.0).color(egui::Color32::from_rgb(148, 163, 184)));
                                                                ui.horizontal(|ui| {
                                                                    if ui.small_button("Mở ngay").clicked() {
                                                                        let p = save_clip_image_if_needed(saved_path, png_bytes);
                                                                        if let Some(ref path) = p {
                                                                            notifications::open_file(path);
                                                                        }
                                                                    }
                                                                    if ui.small_button("Mở thư mục").clicked() {
                                                                        let p = save_clip_image_if_needed(saved_path, png_bytes);
                                                                        if let Some(ref path) = p {
                                                                            notifications::reveal_in_file_manager(path);
                                                                        }
                                                                    }
                                                                });
                                                            }
                                                            OmniDropKind::Url { url, title } => {
                                                                let ttl = if title.is_empty() { "Liên kết OmniDrop" } else { title.as_str() };
                                                                icons::icon_label(ui, Icon::Link, egui::Color32::from_rgb(56, 189, 248), egui::RichText::new(ttl).strong().size(12.5));
                                                                ui.add(egui::Label::new(egui::RichText::new(format!("Từ {} • {url}", card.from_name)).size(11.0).color(egui::Color32::from_rgb(125, 211, 252))).truncate());
                                                                ui.horizontal(|ui| {
                                                                    if ui.small_button("Mở liên kết").clicked() {
                                                                        notifications::open_url(url);
                                                                    }
                                                                    if icons::icon_small_button(ui, Icon::Clipboard, egui::Color32::from_rgb(96, 165, 250), "Copy URL").clicked() {
                                                                        if let Some(cb) = &mut self.clipboard {
                                                                            let _ = cb.set_text(url.clone());
                                                                        }
                                                                        self.last_synced_clip = url.clone();
                                                                        toast_after = Some("Đã copy URL".to_string());
                                                                    }
                                                                });
                                                            }
                                                        }
                                                    });
                                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                                                        if icons::icon_only_button(ui, Icon::X, egui::Color32::from_rgb(148, 163, 184), 20.0, false, "Đóng").clicked() {
                                                            remove_card_id = Some(card.id);
                                                        }
                                                    });
                                                });
                                            });
                                        ui.add_space(4.0);
                                    }
                                });
                            if clear_cards {
                                self.omnidrop_cards.clear();
                            } else if let Some(id) = remove_card_id {
                                self.omnidrop_cards.retain(|c| c.id != id);
                            }
                            if let Some(msg) = toast_after {
                                self.set_toast(msg);
                            }
                        }

                        ui.add_space(8.0);

                        // Compact Bottom Settings Strip + Collapsible Advanced Options
                        egui::Frame::none()
                            .fill(egui::Color32::from_rgb(21, 25, 36))
                            .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_white_alpha(24)))
                            .rounding(12.0)
                            .inner_margin(10.0)
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                let mut changed = false;
                                let strip_w = ui.available_width();
                                let q_btn_w = 172.0_f32;
                                let chk_w = (strip_w - q_btn_w - 8.0).max(160.0);
                                ui.horizontal(|ui| {
                                    ui.allocate_ui_with_layout(
                                        egui::vec2(chk_w, 26.0),
                                        egui::Layout::left_to_right(egui::Align::Center),
                                        |ui| {
                                            ui.spacing_mut().item_spacing.x = 12.0;
                                            changed |= ui.checkbox(&mut self.prefs.turn_screen_off, "Tắt màn hình máy").changed();
                                            changed |= ui.checkbox(&mut self.prefs.auto_sync_clipboard, "Đồng bộ Clipboard").changed();
                                        },
                                    );
                                    ui.allocate_ui_with_layout(
                                        egui::vec2(q_btn_w, 26.0),
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            let q_label = if self.prefs.max_size <= 0 {
                                                "Native • 12 Mbps"
                                            } else if self.prefs.max_size >= 1920 {
                                                "1920p • 10 Mbps"
                                            } else {
                                                "1440p • 6 Mbps"
                                            };
                                            if icons::icon_text_button(
                                                ui,
                                                Icon::Sliders,
                                                egui::Color32::from_rgb(125, 211, 252),
                                                q_label,
                                                25.0,
                                                11.5,
                                                None,
                                                None,
                                            )
                                            .on_hover_text("Đổi độ phân giải & bitrate Wi-Fi Mượt (Native / 1920p / 1440p)")
                                            .clicked()
                                            {
                                                if self.prefs.max_size <= 0 {
                                                    self.prefs.max_size = 1920;
                                                    self.prefs.bitrate_bps = 10_000_000;
                                                } else if self.prefs.max_size >= 1920 {
                                                    self.prefs.max_size = 1440;
                                                    self.prefs.bitrate_bps = 6_000_000;
                                                } else {
                                                    self.prefs.max_size = 0;
                                                    self.prefs.bitrate_bps = 12_000_000;
                                                }
                                                changed = true;
                                            }
                                        },
                                    );
                                });

                                ui.add_space(4.0);
                                let adv_arrow = if self.show_advanced_settings {
                                    Icon::ChevronDown
                                } else {
                                    Icon::ChevronRight
                                };
                                if icons::icon_button(
                                    ui,
                                    adv_arrow,
                                    egui::Color32::from_rgb(148, 163, 184),
                                    "Cài đặt nâng cao (Aeron / Audio / GPU / Multicast / Hướng dẫn OEM)",
                                )
                                .clicked()
                                {
                                    self.show_advanced_settings = !self.show_advanced_settings;
                                }

                                if self.show_advanced_settings {
                                    ui.separator();
                                    changed |= icons::icon_checkbox(ui, &mut self.prefs.auto_copy_otp, Icon::Key, egui::Color32::from_rgb(251, 191, 36), "Tự động copy mã OTP từ thông báo Android");
                                    changed |= icons::icon_checkbox(ui, &mut self.prefs.native_notifications, Icon::Bell, egui::Color32::from_rgb(96, 165, 250), "Hiện thông báo hệ thống (macOS/Linux/Windows)");
                                    changed |= icons::icon_checkbox(ui, &mut self.prefs.auto_open_handoff_url, Icon::Globe, egui::Color32::from_rgb(56, 189, 248), "Tự động mở liên kết nhận từ OmniDrop");
                                    let mut mute_sys_on_remote = !self.prefs.keep_system_audio_on_source;
                                    if icons::icon_checkbox(
                                        ui,
                                        &mut mute_sys_on_remote,
                                        Icon::BellOff,
                                        egui::Color32::from_rgb(251, 191, 36),
                                        "Tắt tiếng bàn phím/thông báo trên máy gốc khi REMOTE_ONLY",
                                    ) {
                                        self.prefs.keep_system_audio_on_source = !mute_sys_on_remote;
                                        changed = true;
                                    }
                                    changed |= ui.checkbox(&mut self.prefs.fit_vm_display, "Khớp độ phân giải máy ảo theo cửa sổ desktop").changed();
                                    changed |= icons::icon_checkbox(ui, &mut self.prefs.adaptive_bitrate, Icon::Rocket, egui::Color32::from_rgb(56, 189, 248), "Aeron ABR/FEC Tự động (Wi-Fi UDP)");
                                    changed |= icons::icon_checkbox(ui, &mut self.prefs.multicast_enabled, Icon::Radio, egui::Color32::from_rgb(52, 211, 153), "Phát Multicast 1→N khi mở Wi-Fi UDP");

                                    ui.horizontal(|ui| {
                                        ui.label(egui::RichText::new("Multicast:").size(12.0));
                                        if ui.add(egui::TextEdit::singleline(&mut self.prefs.multicast_group).desired_width(115.0)).changed() {
                                            changed = true;
                                        }
                                        ui.label("V:");
                                        if ui.add(egui::TextEdit::singleline(&mut self.mcast_vid_port_edit).desired_width(52.0)).changed() {
                                            if let Ok(p) = self.mcast_vid_port_edit.trim().parse::<u16>() {
                                                if p > 0 {
                                                    self.prefs.multicast_video_port = p;
                                                    changed = true;
                                                }
                                            }
                                        }
                                        ui.label("A:");
                                        if ui.add(egui::TextEdit::singleline(&mut self.mcast_aud_port_edit).desired_width(52.0)).changed() {
                                            if let Ok(p) = self.mcast_aud_port_edit.trim().parse::<u16>() {
                                                if p > 0 {
                                                    self.prefs.multicast_audio_port = p;
                                                    changed = true;
                                                }
                                            }
                                        }
                                    });

                                    let scrcpy_avail = self.scrcpy_path.is_some();
                                    ui.horizontal(|ui| {
                                        changed |= ui
                                            .add_enabled(
                                                scrcpy_avail,
                                                egui::Checkbox::new(
                                                    &mut self.prefs.use_scrcpy_fallback,
                                                    "Dùng scrcpy 5.0.1 Pro cho USB / Wi-Fi Đầy đủ (Opus 20ms + HWDec)",
                                                ),
                                            )
                                            .changed();
                                        if !scrcpy_avail {
                                            ui.label(
                                                egui::RichText::new("(chưa cài scrcpy)")
                                                    .size(11.0)
                                                    .color(egui::Color32::from_rgb(100, 116, 139)),
                                            );
                                        }
                                    });

                                    ui.add_space(4.0);
                                    ui.label(egui::RichText::new("Tăng tốc phần cứng & GPU (Onboard / Card rời):").strong().size(12.0));
                                    let cur_pref = GpuPreference::from_str_pref(&self.prefs.gpu_preference);
                                    ui.horizontal_wrapped(|ui| {
                                        for pref in [
                                            GpuPreference::Auto,
                                            GpuPreference::Discrete,
                                            GpuPreference::Integrated,
                                            GpuPreference::CpuOnly,
                                        ] {
                                            if ui.selectable_label(cur_pref == pref, pref.label_vi()).clicked() {
                                                self.prefs.gpu_preference = pref.as_str().to_string();
                                                changed = true;
                                                self.set_toast(format!(
                                                    "Đã chọn GPU: {} (khởi động lại app để đổi adapter wgpu)",
                                                    pref.label_vi()
                                                ));
                                            }
                                        }
                                    });
                                    if !self.gpu_adapters.is_empty() {
                                        let summary: Vec<String> = self
                                            .gpu_adapters
                                            .iter()
                                            .map(|g| {
                                                let kind = if g.is_discrete {
                                                    "dGPU"
                                                } else if g.is_integrated {
                                                    "iGPU"
                                                } else {
                                                    &g.device_type
                                                };
                                                format!("{} [{} • {}]", g.name, kind, g.backend)
                                            })
                                            .collect();
                                        ui.label(
                                            egui::RichText::new(format!("GPU phát hiện: {}", summary.join(" | ")))
                                                .size(11.0)
                                                .color(egui::Color32::from_rgb(148, 163, 184)),
                                        );
                                    }

                                    ui.add_space(4.0);
                                    let arrow_ico = if self.show_oem_guide { Icon::ChevronDown } else { Icon::ChevronRight };
                                    if icons::icon_button(
                                        ui,
                                        arrow_ico,
                                        egui::Color32::from_rgb(148, 163, 184),
                                        "Hướng dẫn cài đặt OEM (Xiaomi / Oppo / Samsung / Android 14–16)",
                                    )
                                    .clicked()
                                    {
                                        self.show_oem_guide = !self.show_oem_guide;
                                    }
                                    if self.show_oem_guide {
                                        ui.add_space(4.0);
                                        for (brand, tips) in [
                                            (
                                                "Xiaomi / Redmi / POCO (MIUI / HyperOS)",
                                                "• Bật 'USB debugging (Security settings)' để cho phép cảm ứng & bàn phím.\n\
                                                 • Nếu bị chặn cài APK hoặc tạo màn hình ảo, bật 'Install via USB' / tắt 'MIUI Optimization' (nếu có).\n\
                                                 • Mở OmniAgent -> Khóa ứng dụng trong Đa nhiệm + bật Autostart + Không hạn chế pin.",
                                            ),
                                            (
                                                "Oppo / Realme / OnePlus (ColorOS)",
                                                "• Vào Developer Options -> cuối danh sách bật 'Disable Permission Monitoring'.\n\
                                                 • Bật Autostart & Cho phép chạy nền cho OmniAgent để đồng bộ thông báo & OTP liên tục.",
                                            ),
                                            (
                                                "Samsung (One UI)",
                                                "• Cấp quyền Notification Access cho OmniAgent; vào Pin -> Ứng dụng không ngủ để giữ PXDR :5567.\n\
                                                 • Nếu dùng Mock GPS, chọn OmniAgent trong 'Select mock location app'.",
                                            ),
                                            (
                                                "Android 14 / 15 / 16 (Pixel & AOSP)",
                                                "• Với APK cài tay: App Info -> ⋮ góc trên -> 'Allow restricted settings' trước khi bật Notification Listener.\n\
                                                 • Cấp quyền POST_NOTIFICATIONS và Location khi cần dùng Share / Mock GPS.",
                                            ),
                                        ] {
                                            ui.label(egui::RichText::new(brand).strong().size(12.0).color(egui::Color32::from_rgb(125, 211, 252)));
                                            ui.label(egui::RichText::new(tips).size(11.5).color(egui::Color32::from_rgb(186, 198, 214)));
                                            ui.add_space(3.0);
                                        }
                                    }
                                }

                                if changed {
                                    self.store.save_prefs(&self.prefs);
                                }
                            });
                    });
            });
        if open_mcast_watch {
            self.start_multicast_watch(ctx);
        }
    }

    fn render_mirror(&mut self, ctx: &egui::Context) {
        let mut exit_mirror = false;
        let mut audio_cfg_dirty = false;
        let mut sync_delay_dirty = false;
        let mut mic_toggle_dirty = false;
        let mut orient_dirty = false;
        let mut prefs_dirty = false;
        let mut abr_dirty = false;
        let mut action_toggle_mcast: Option<bool> = None;

        let Some(m) = self.active.as_mut() else {
            return;
        };
        let watch_only = m.watch_only_multicast;
        let rot_quarter = if watch_only || self.prefs.orientation_mode as i32 == ORIENT_INDEPENDENT_REMOTE {
            self.prefs.remote_local_rot & 3
        } else {
            0
        };
        let adb_opt = m.adb.clone();
        let current_dir = m.current_dir.clone();

        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        let hovering_file = !watch_only && ctx.input(|i| !i.raw.hovered_files.is_empty());

        let mut action_push_pick = false;
        let mut action_screenshot = false;
        let mut action_send_clip_img = false;
        let mut action_load_apps = false;
        let mut action_reload_dir: Option<String> = None;
        let mut action_pull_file: Option<(String, String)> = None;
        let mut action_launch_pkg: Option<String> = None;
        let mut action_stop_pkg: Option<String> = None;
        let mut action_uninstall_pkg: Option<String> = None;
        let mut action_toggle_notif_hub = false;
        let mut action_wake_unlock = false;
        let mut action_type_secret: Option<String> = None;
        let mut pending_secure_action: Option<(String, i32, f64, f64, bool, i32, String)> = None;
        let device_ip_copy = m.device.ip.clone();

        if m.sidebar_open && !watch_only {
            egui::SidePanel::right("vm_sidebar")
                .exact_width(310.0)
                .show(ctx, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        ui.heading("Trình quản lý VM");
                        ui.separator();

                        if let Some(dh) = m.device_health {
                            egui::Frame::none()
                                .fill(egui::Color32::from_rgb(20, 28, 36))
                                .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(34, 197, 94).linear_multiply(0.35)))
                                .rounding(8.0)
                                .inner_margin(8.0)
                                .show(ui, |ui| {
                                    icons::icon_heading(ui, Icon::Activity, egui::Color32::from_rgb(52, 211, 153), egui::RichText::new("Sức khỏe thiết bị").strong(), 14.0);
                                    let (batt_ico, batt_col) = if dh.charging {
                                        (Icon::BatteryCharging, egui::Color32::from_rgb(134, 239, 172))
                                    } else {
                                        (Icon::Battery, egui::Color32::from_rgb(134, 239, 172))
                                    };
                                    icons::icon_label(
                                        ui,
                                        batt_ico,
                                        batt_col,
                                        egui::RichText::new(format!(
                                            "{}% • {:.1}°C • RAM trống {} MB",
                                            dh.battery_pct,
                                            dh.temp_celsius(),
                                            dh.free_ram_mb
                                        ))
                                        .size(11.5)
                                        .color(egui::Color32::from_rgb(134, 239, 172)),
                                    );
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "Wi-Fi {} dBm ({}/4) • SDK {} • Màn hình: {}",
                                            dh.wifi_rssi,
                                            dh.wifi_signal_level,
                                            dh.android_sdk,
                                            if dh.screen_on { "Bật" } else { "Tắt" }
                                        ))
                                        .size(11.0)
                                        .color(egui::Color32::from_rgb(148, 163, 184)),
                                    );
                                });
                            ui.add_space(6.0);
                        }

                        if m.mode == ConnectionMode::WifiSmooth {
                            let mcast_on = m.multicast_active_local || m.transport_stats.multicast_active;
                            egui::Frame::none()
                                .fill(egui::Color32::from_rgb(20, 28, 40))
                                .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(56, 189, 248).linear_multiply(0.35)))
                                .rounding(8.0)
                                .inner_margin(8.0)
                                .show(ui, |ui| {
                                    icons::icon_heading(ui, Icon::Rocket, egui::Color32::from_rgb(56, 189, 248), egui::RichText::new("Aeron Transport").strong(), 14.0);
                                    if icons::icon_checkbox(ui, &mut self.prefs.adaptive_bitrate, Icon::Rocket, egui::Color32::from_rgb(56, 189, 248), "Aeron ABR/FEC Tự động") {
                                        m.abr_enabled_atomic
                                            .store(self.prefs.adaptive_bitrate, Ordering::Relaxed);
                                        abr_dirty = true;
                                        prefs_dirty = true;
                                    }
                                    let mut mcast_chk = mcast_on;
                                    if icons::icon_checkbox(ui, &mut mcast_chk, Icon::Radio, egui::Color32::from_rgb(52, 211, 153), "Multicast 1→N (LAN)") {
                                        action_toggle_mcast = Some(mcast_chk);
                                    }
                                    let abr_mbps = if m.transport_stats.applied_bitrate_kbps > 0 {
                                        m.transport_stats.applied_bitrate_kbps as f32 / 1000.0
                                    } else {
                                        self.prefs.bitrate_bps as f32 / 1_000_000.0
                                    };
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "ABR: {abr_mbps:.2} Mbps • FEC: {} • Pacing: {} µs/pkt",
                                            m.transport_stats.fec_label(),
                                            m.transport_stats.pacing_us_per_pkt
                                        ))
                                        .size(11.0)
                                        .color(egui::Color32::from_rgb(148, 163, 184)),
                                    );
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "NAK gửi: {} • NAK cứu: {} (Retx: {}) • Jitter: {:.1} ms • RTT: {} ms",
                                            m.telemetry.nack_sent,
                                            m.telemetry.nack_recovered,
                                            m.transport_stats.nack_retransmits_total,
                                            m.telemetry.jitter_ms,
                                            m.rtt_ms
                                        ))
                                        .size(11.0)
                                        .color(egui::Color32::from_rgb(134, 239, 172)),
                                    );
                                });
                            ui.add_space(6.0);
                        }

                        // 1. Media Audio
                        egui::Frame::none()
                            .fill(egui::Color32::from_rgb(20, 24, 34))
                            .rounding(8.0)
                            .inner_margin(8.0)
                            .show(ui, |ui| {
                                icons::icon_heading(ui, Icon::Volume2, egui::Color32::from_rgb(96, 165, 250), egui::RichText::new("Media Audio").strong(), 14.0);
                                ui.horizontal_wrapped(|ui| {
                                    for (idx, lbl) in [
                                        (0u8, "Máy gốc"),
                                        (1u8, "Đồng bộ 2 máy"),
                                        (2u8, "Chỉ Remote"),
                                    ] {
                                        if ui
                                            .selectable_label(self.prefs.media_audio_mode == idx, lbl)
                                            .clicked()
                                        {
                                            self.prefs.media_audio_mode = idx;
                                            audio_cfg_dirty = true;
                                            prefs_dirty = true;
                                        }
                                    }
                                });
                                let mut mute_sys_on_remote = !self.prefs.keep_system_audio_on_source;
                                if icons::icon_checkbox(
                                    ui,
                                    &mut mute_sys_on_remote,
                                    Icon::BellOff,
                                    egui::Color32::from_rgb(251, 191, 36),
                                    "Tắt tiếng bàn phím/thông báo máy gốc (REMOTE_ONLY)",
                                ) {
                                    self.prefs.keep_system_audio_on_source = !mute_sys_on_remote;
                                    audio_cfg_dirty = true;
                                    prefs_dirty = true;
                                }
                                ui.horizontal(|ui| {
                                    ui.label("Sync Delay:");
                                    let resp = ui.add(
                                        egui::Slider::new(&mut self.prefs.audio_sync_delay_ms, 0..=120)
                                            .suffix(" ms"),
                                    );
                                    if resp.changed() {
                                        sync_delay_dirty = true;
                                    }
                                    if resp.drag_stopped() {
                                        prefs_dirty = true;
                                    }
                                });
                            });

                        ui.add_space(6.0);

                        // 2. Call Audio + Mic Uplink + Live AudioStatus
                        egui::Frame::none()
                            .fill(egui::Color32::from_rgb(20, 24, 34))
                            .rounding(8.0)
                            .inner_margin(8.0)
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    icons::icon_heading(ui, Icon::Phone, egui::Color32::from_rgb(52, 211, 153), egui::RichText::new("Đàm thoại Audio").strong(), 14.0);
                                    if m.audio_status.in_call {
                                        icons::status_dot_label(
                                            ui,
                                            egui::Color32::from_rgb(34, 197, 94),
                                            egui::RichText::new("Đang gọi")
                                                .size(11.5)
                                                .color(egui::Color32::from_rgb(34, 197, 94)),
                                        );
                                    }
                                });
                                ui.horizontal_wrapped(|ui| {
                                    for (idx, lbl) in [
                                        (0u8, "Máy gốc"),
                                        (1u8, "Đồng bộ 2 máy"),
                                        (2u8, "Chỉ Remote"),
                                    ] {
                                        if ui
                                            .selectable_label(self.prefs.call_audio_mode == idx, lbl)
                                            .clicked()
                                        {
                                            self.prefs.call_audio_mode = idx;
                                            audio_cfg_dirty = true;
                                            prefs_dirty = true;
                                        }
                                    }
                                });
                                ui.horizontal(|ui| {
                                    if icons::icon_checkbox(ui, &mut self.prefs.mic_uplink_enabled, Icon::Mic, egui::Color32::from_rgb(96, 165, 250), "Mic Uplink") {
                                        audio_cfg_dirty = true;
                                        mic_toggle_dirty = true;
                                        prefs_dirty = true;
                                    }
                                    if ui
                                        .checkbox(&mut self.prefs.prefer_bt_hfp, "BT HFP")
                                        .changed()
                                    {
                                        audio_cfg_dirty = true;
                                        prefs_dirty = true;
                                    }
                                });

                                let player_info = m
                                    .audio_player
                                    .as_ref()
                                    .map(|p| {
                                        let st = p.stats();
                                        format!(" • Buf {}ms ({} pkt)", st.buffered_ms, st.packets_rx)
                                    })
                                    .unwrap_or_default();
                                ui.label(
                                    egui::RichText::new(format!(
                                        "Backend: {}{player_info}",
                                        m.audio_status.backend_label()
                                    ))
                                    .size(11.0)
                                    .color(egui::Color32::from_rgb(148, 163, 184)),
                                );

                                match m.audio_status.mic_uplink_state {
                                    MIC_STATE_SW_INJ => {
                                        icons::icon_label(
                                            ui,
                                            Icon::Check,
                                            egui::Color32::from_rgb(134, 239, 172),
                                            egui::RichText::new("Mic Software Injector đang truyền")
                                                .size(11.0)
                                                .color(egui::Color32::from_rgb(134, 239, 172)),
                                        );
                                    }
                                    MIC_STATE_BT_HFP_ACTIVE => {
                                        icons::icon_label(
                                            ui,
                                            Icon::Check,
                                            egui::Color32::from_rgb(134, 239, 172),
                                            egui::RichText::new("Bluetooth HFP đang hoạt động")
                                                .size(11.0)
                                                .color(egui::Color32::from_rgb(134, 239, 172)),
                                        );
                                    }
                                    MIC_STATE_NONROOT_USE_BT_HFP => {
                                        icons::icon_label(
                                            ui,
                                            Icon::Info,
                                            egui::Color32::from_rgb(251, 191, 36),
                                            egui::RichText::new(
                                                "Android 12 non-root: cần ghép tai nghe/máy tính qua Bluetooth HFP (Hands-Free) để truyền mic khi gọi.",
                                            )
                                            .size(11.0)
                                            .color(egui::Color32::from_rgb(251, 191, 36)),
                                        );
                                    }
                                    _ => {}
                                }

                                if m.audio_status.feedback_tripped {
                                    egui::Frame::none()
                                        .fill(egui::Color32::from_rgba_unmultiplied(220, 38, 38, 45))
                                        .rounding(6.0)
                                        .inner_margin(6.0)
                                        .show(ui, |ui| {
                                            icons::icon_label(
                                                ui,
                                                Icon::AlertTriangle,
                                                egui::Color32::from_rgb(252, 165, 165),
                                                egui::RichText::new(
                                                    "Feedback Guard: Đã tự ngắt loa máy gốc để chống hú vòng lặp!",
                                                )
                                                .size(11.0)
                                                .color(egui::Color32::from_rgb(252, 165, 165)),
                                            );
                                        });
                                }
                            });

                        ui.add_space(6.0);

                        // 3. Orientation Control
                        egui::Frame::none()
                            .fill(egui::Color32::from_rgb(20, 24, 34))
                            .rounding(8.0)
                            .inner_margin(8.0)
                            .show(ui, |ui| {
                                icons::icon_heading(ui, Icon::RefreshCw, egui::Color32::from_rgb(167, 139, 250), egui::RichText::new("Xoay màn hình").strong(), 14.0);
                                ui.horizontal_wrapped(|ui| {
                                    for (mode_id, lbl) in [
                                        (ORIENT_FOLLOW_SOURCE as u8, "Theo máy gốc"),
                                        (ORIENT_INDEPENDENT_REMOTE as u8, "Xoay độc lập"),
                                        (ORIENT_FORCE_PORTRAIT as u8, "Force Dọc"),
                                        (ORIENT_FORCE_LANDSCAPE as u8, "Force Ngang"),
                                    ] {
                                        if ui
                                            .selectable_label(self.prefs.orientation_mode == mode_id, lbl)
                                            .clicked()
                                        {
                                            self.prefs.orientation_mode = mode_id;
                                            orient_dirty = true;
                                            prefs_dirty = true;
                                        }
                                    }
                                });
                                if self.prefs.orientation_mode as i32 == ORIENT_INDEPENDENT_REMOTE {
                                    ui.horizontal(|ui| {
                                        if icons::icon_button(ui, Icon::RotateCcw, egui::Color32::from_rgb(167, 139, 250), "-90°").clicked() {
                                            self.prefs.remote_local_rot = (self.prefs.remote_local_rot + 3) & 3;
                                            prefs_dirty = true;
                                        }
                                        let deg = (self.prefs.remote_local_rot & 3) as u16 * 90;
                                        ui.label(egui::RichText::new(format!("Góc cửa sổ: {deg}°")).size(11.5));
                                        if icons::icon_button(ui, Icon::RotateCw, egui::Color32::from_rgb(167, 139, 250), "+90°").clicked() {
                                            self.prefs.remote_local_rot = (self.prefs.remote_local_rot + 1) & 3;
                                            prefs_dirty = true;
                                        }
                                    });
                                }
                                if ui
                                    .checkbox(&mut self.prefs.force_ignore_app_orient, "Ép app cứng đầu")
                                    .changed()
                                {
                                    orient_dirty = true;
                                    prefs_dirty = true;
                                }
                            });

                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            if icons::icon_button(ui, Icon::Activity, egui::Color32::from_rgb(56, 189, 248), "Ping").clicked() {
                                if let Some(cc) = &m.ctrl {
                                    let seq = cc.send_ping();
                                    if seq > 0 {
                                        m.ping_tracker.lock().unwrap().record(seq, true);
                                    }
                                }
                            }
                            if icons::icon_button(ui, Icon::Clipboard, egui::Color32::from_rgb(96, 165, 250), "Dán Clip").clicked() {
                                if let (Some(cc), Some(cb)) = (&m.ctrl, &mut self.clipboard) {
                                    if let Ok(txt) = cb.get_text() {
                                        cc.send_paste_text(&txt);
                                    }
                                }
                            }
                            if icons::icon_button(ui, Icon::Clipboard, egui::Color32::from_rgb(52, 211, 153), "Chép VM").clicked() {
                                if let Some(cc) = &m.ctrl {
                                    cc.send_copy_sync();
                                }
                            }
                            if icons::icon_button(ui, Icon::Image, egui::Color32::from_rgb(192, 132, 252), "Ảnh Clip").clicked() {
                                action_send_clip_img = true;
                            }
                        });

                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            let resp = ui.add(
                                egui::TextEdit::singleline(&mut m.quick_text_draft)
                                    .hint_text("Gõ tiếng Việt / Unicode (CMD_COMMIT_TEXT)...")
                                    .desired_width(215.0),
                            );
                            let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                            if (ui.button("Gửi").clicked() || enter) && !m.quick_text_draft.trim().is_empty() {
                                if let Some(cc) = &m.ctrl {
                                    cc.send_commit_text(&m.quick_text_draft);
                                }
                                m.quick_text_draft.clear();
                            }
                        });

                        ui.add_space(6.0);
                        ui.label(egui::RichText::new("Tệp 2 chiều (Kéo thả vào cửa sổ để gửi/cài)").strong());
                        ui.horizontal_wrapped(|ui| {
                            for dir in [
                                "/sdcard/Download",
                                "/sdcard/DCIM/Camera",
                                "/sdcard/Pictures",
                                "/sdcard/Documents",
                            ] {
                                if ui
                                    .selectable_label(
                                        m.current_dir == dir,
                                        dir.rsplit('/').next().unwrap_or(dir),
                                    )
                                    .clicked()
                                {
                                    action_reload_dir = Some(dir.to_string());
                                }
                            }
                            if icons::icon_only_button(ui, Icon::RefreshCw, egui::Color32::from_rgb(96, 165, 250), 22.0, false, "Làm mới").clicked() {
                                action_reload_dir = Some(m.current_dir.clone());
                            }
                        });

                        egui::Frame::none()
                            .fill(egui::Color32::from_rgb(20, 24, 34))
                            .rounding(8.0)
                            .inner_margin(6.0)
                            .show(ui, |ui| {
                                if m.remote_files.is_empty() {
                                    ui.label("Thư mục trống hoặc bấm làm mới để tải");
                                } else {
                                    for f in &m.remote_files {
                                        ui.horizontal(|ui| {
                                            if f.is_dir {
                                                if icons::icon_button(ui, Icon::Folder, egui::Color32::from_rgb(251, 191, 36), &f.name).clicked() {
                                                    let next = if m.current_dir.ends_with('/') {
                                                        format!("{}{}", m.current_dir, f.name)
                                                    } else {
                                                        format!("{}/{}", m.current_dir, f.name)
                                                    };
                                                    action_reload_dir = Some(next);
                                                }
                                            } else {
                                                icons::icon_label(ui, Icon::File, egui::Color32::from_rgb(148, 163, 184), egui::RichText::new(&f.name).size(11.5));
                                                ui.with_layout(
                                                    egui::Layout::right_to_left(egui::Align::Center),
                                                    |ui| {
                                                        if icons::icon_only_button(
                                                            ui,
                                                            Icon::Download,
                                                            egui::Color32::from_rgb(56, 189, 248),
                                                            20.0,
                                                            false,
                                                            "Tải về Downloads/OmniDrop",
                                                        )
                                                        .clicked()
                                                        {
                                                            let full = if m.current_dir.ends_with('/') {
                                                                format!("{}{}", m.current_dir, f.name)
                                                            } else {
                                                                format!("{}/{}", m.current_dir, f.name)
                                                            };
                                                            action_pull_file = Some((full, f.name.clone()));
                                                        }
                                                    },
                                                );
                                            }
                                        });
                                    }
                                }
                            });

                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new("Ứng dụng VM").strong());
                            if icons::icon_button(ui, Icon::RefreshCw, egui::Color32::from_rgb(96, 165, 250), "Tải App").clicked() {
                                action_load_apps = true;
                            }
                        });
                        for pkg in &m.vm_apps {
                            ui.horizontal(|ui| {
                                let short = pkg.rsplit('.').next().unwrap_or(pkg);
                                ui.label(egui::RichText::new(short).size(11.5))
                                    .on_hover_text(pkg);
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if icons::icon_only_button(ui, Icon::Trash2, egui::Color32::from_rgb(248, 113, 113), 20.0, false, "Gỡ app").clicked() {
                                        action_uninstall_pkg = Some(pkg.clone());
                                    }
                                    if icons::icon_only_button(ui, Icon::Square, egui::Color32::from_rgb(251, 191, 36), 20.0, false, "Dừng app").clicked() {
                                        action_stop_pkg = Some(pkg.clone());
                                    }
                                    if icons::icon_only_button(ui, Icon::Play, egui::Color32::from_rgb(52, 211, 153), 20.0, false, "Mở app").clicked() {
                                        action_launch_pkg = Some(pkg.clone());
                                    }
                                });
                            });
                        }
                    });
                });
        }

        let mut avail_rect = ctx.available_rect();
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(egui::Color32::BLACK))
            .show(ctx, |ui| {
                let avail = ui.available_rect_before_wrap();
                avail_rect = avail;
                let src_aspect = (m.video_w.max(1) as f32) / (m.video_h.max(1) as f32);
                let tol = if self.prefs.fit_vm_display {
                    DEFAULT_VM_SNAP_TOLERANCE
                } else {
                    0.0
                };
                let vr = compute_video_rect_rotated(
                    avail.width(),
                    avail.height(),
                    src_aspect,
                    tol,
                    rot_quarter,
                );
                let target_rect = egui::Rect::from_min_size(
                    egui::pos2(avail.min.x + vr.x, avail.min.y + vr.y),
                    egui::vec2(vr.width, vr.height),
                );

                if self.prefs.fit_vm_display
                    && m.connected
                    && m.last_resize_check.elapsed() >= Duration::from_millis(450)
                {
                    m.last_resize_check = Instant::now();
                    let ppp = ctx.pixels_per_point();
                    let vw = ((avail.width() * ppp).round() as i32).clamp(480, 2560) & !1;
                    let vh = ((avail.height() * ppp).round() as i32).clamp(480, 2560) & !1;
                    if (vw - m.last_sent_vm_dims.0).abs() > 24 || (vh - m.last_sent_vm_dims.1).abs() > 24 {
                        m.last_sent_vm_dims = (vw, vh);
                        if let Some(cc) = &m.ctrl {
                            cc.send_set_vm_display(vw, vh, 420);
                        }
                    }
                }

                if m.decoder.total_decoded_frames() > 0 {
                    ui.painter().add(make_video_paint_callback(
                        target_rect,
                        Arc::clone(&m.decoder),
                        self.wgpu_target_format,
                        rot_quarter,
                    ));
                } else {
                    egui::Area::new(egui::Id::new("mirror_connecting_card"))
                        .order(egui::Order::Middle)
                        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                        .show(ctx, |ui| {
                            ui.set_max_width(320.0);
                            egui::Frame::none()
                                .fill(egui::Color32::from_rgba_unmultiplied(20, 25, 38, 238))
                                .stroke(egui::Stroke::new(
                                    1.0_f32,
                                    egui::Color32::from_rgba_unmultiplied(56, 189, 248, 95),
                                ))
                                .rounding(14.0)
                                .inner_margin(egui::Margin::symmetric(20.0, 18.0))
                                .show(ui, |ui| {
                                    ui.vertical_centered(|ui| {
                                        ui.add(egui::Spinner::new().size(24.0).color(egui::Color32::from_rgb(56, 189, 248)));
                                        ui.add_space(10.0);
                                        ui.label(
                                            egui::RichText::new(&m.device.name)
                                                .size(15.0)
                                                .strong()
                                                .color(egui::Color32::WHITE),
                                        );
                                        ui.add_space(4.0);
                                        ui.label(
                                            egui::RichText::new(&m.status)
                                                .size(12.5)
                                                .color(egui::Color32::from_rgb(203, 213, 225)),
                                        );
                                        ui.add_space(12.0);
                                        if icons::icon_text_button(
                                            ui,
                                            Icon::ArrowLeft,
                                            egui::Color32::from_rgb(248, 113, 113),
                                            "Hủy & Quay lại",
                                            28.0,
                                            12.0,
                                            Some(egui::Color32::from_rgb(48, 26, 34)),
                                            Some(egui::Color32::from_rgb(254, 202, 202)),
                                        )
                                        .clicked()
                                        {
                                            exit_mirror = true;
                                        }
                                    });
                                });
                        });
                }

                if hovering_file {
                    ui.painter().rect_filled(
                        avail,
                        0.0,
                        egui::Color32::from_rgba_unmultiplied(30, 58, 138, 170),
                    );
                    let drop_ico_rect = egui::Rect::from_center_size(
                        avail.center() - egui::vec2(0.0, 26.0),
                        egui::vec2(38.0, 38.0),
                    );
                    icons::draw_icon(ui.painter(), drop_ico_rect, Icon::Download, egui::Color32::WHITE);
                    ui.painter().text(
                        avail.center() + egui::vec2(0.0, 12.0),
                        egui::Align2::CENTER_CENTER,
                        "Thả tệp / APK vào đây để gửi vào VM",
                        egui::FontId::proportional(17.0),
                        egui::Color32::WHITE,
                    );
                }

                // Touch + Scroll + Pinch + Keyboard injection (with inverse rotation)
                let show_secure_overlay = !watch_only
                    && (m.secure_ui_pinned
                        || m.device_health.map(|d| d.secure_screen).unwrap_or(false)
                        || m.secure_ui.as_ref().map(|s| s.secure).unwrap_or(false));
                let resp = ui.interact(avail, ui.id().with("video_touch"), egui::Sense::click_and_drag());
                let over_overlay = show_secure_overlay || ctx.is_pointer_over_area();
                if let Some(cc) = &m.ctrl {
                    let (primary_down, primary_pressed, press_origin, latest_pos) = ctx.input(|i| {
                        (
                            i.pointer.primary_down(),
                            i.pointer.button_pressed(egui::PointerButton::Primary),
                            i.pointer.press_origin(),
                            i.pointer.latest_pos(),
                        )
                    });
                    if !m.pointer_down && primary_pressed && !over_overlay {
                        if let Some(pos) = resp.interact_pointer_pos().or(press_origin) {
                            if avail.contains(pos) {
                                let pt = map_touch_rotated(
                                    pos.x - avail.min.x,
                                    pos.y - avail.min.y,
                                    avail.width(),
                                    avail.height(),
                                    src_aspect,
                                    tol,
                                    rot_quarter,
                                );
                                m.pointer_down = true;
                                m.last_touch_nx = pt.nx.clamp(0, 65535);
                                m.last_touch_ny = pt.ny.clamp(0, 65535);
                                cc.send_touch(CMD_DOWN, m.last_touch_nx, m.last_touch_ny);
                            }
                        }
                    } else if m.pointer_down && primary_down {
                        if let Some(pos) = resp.interact_pointer_pos().or(latest_pos) {
                            let cx = pos.x.clamp(avail.min.x, avail.max.x);
                            let cy = pos.y.clamp(avail.min.y, avail.max.y);
                            let pt = map_touch_rotated(
                                cx - avail.min.x,
                                cy - avail.min.y,
                                avail.width(),
                                avail.height(),
                                src_aspect,
                                tol,
                                rot_quarter,
                            );
                            m.last_touch_nx = pt.nx.clamp(0, 65535);
                            m.last_touch_ny = pt.ny.clamp(0, 65535);
                            cc.send_touch(CMD_MOVE, m.last_touch_nx, m.last_touch_ny);
                        }
                    } else if m.pointer_down && !primary_down {
                        m.pointer_down = false;
                        if let Some(pos) = resp.interact_pointer_pos().or(latest_pos) {
                            let cx = pos.x.clamp(avail.min.x, avail.max.x);
                            let cy = pos.y.clamp(avail.min.y, avail.max.y);
                            let pt = map_touch_rotated(
                                cx - avail.min.x,
                                cy - avail.min.y,
                                avail.width(),
                                avail.height(),
                                src_aspect,
                                tol,
                                rot_quarter,
                            );
                            m.last_touch_nx = pt.nx.clamp(0, 65535);
                            m.last_touch_ny = pt.ny.clamp(0, 65535);
                        }
                        cc.send_touch(CMD_UP, m.last_touch_nx, m.last_touch_ny);
                    }

                    if !over_overlay && resp.secondary_clicked() {
                        cc.send_key_tap(4);
                    }
                    if !over_overlay && resp.middle_clicked() {
                        cc.send_key_tap(3);
                    }

                    let (scroll, zoom, ctrl_held, events) = ctx.input(|i| {
                        (
                            i.smooth_scroll_delta,
                            i.zoom_delta(),
                            i.modifiers.ctrl || i.modifiers.mac_cmd,
                            i.events.clone(),
                        )
                    });

                    if !over_overlay {
                        if let Some(hover) = resp.hover_pos() {
                            let hx = hover.x - avail.min.x;
                            let hy = hover.y - avail.min.y;
                            let pt = map_touch_rotated(
                                hx,
                                hy,
                                avail.width(),
                                avail.height(),
                                src_aspect,
                                tol,
                                rot_quarter,
                            );
                            if (zoom - 1.0).abs() > 0.002 {
                                m.last_pinch_dist = (m.last_pinch_dist * zoom).clamp(2000.0, 28000.0);
                                let px_d = (m.last_pinch_dist / 65535.0)
                                    * target_rect.height().min(target_rect.width());
                                let p0 = map_touch_rotated(
                                    hx,
                                    hy - px_d,
                                    avail.width(),
                                    avail.height(),
                                    src_aspect,
                                    tol,
                                    rot_quarter,
                                );
                                let p1 = map_touch_rotated(
                                    hx,
                                    hy + px_d,
                                    avail.width(),
                                    avail.height(),
                                    src_aspect,
                                    tol,
                                    rot_quarter,
                                );
                                if !m.pinch_active {
                                    m.pinch_active = true;
                                    cc.send_pinch(CMD_PINCH_DOWN, p0.nx, p0.ny, p1.nx, p1.ny);
                                } else {
                                    cc.send_pinch(CMD_PINCH_MOVE, p0.nx, p0.ny, p1.nx, p1.ny);
                                }
                            } else if m.pinch_active {
                                let px_d = (m.last_pinch_dist / 65535.0)
                                    * target_rect.height().min(target_rect.width());
                                let p0 = map_touch_rotated(
                                    hx,
                                    hy - px_d,
                                    avail.width(),
                                    avail.height(),
                                    src_aspect,
                                    tol,
                                    rot_quarter,
                                );
                                let p1 = map_touch_rotated(
                                    hx,
                                    hy + px_d,
                                    avail.width(),
                                    avail.height(),
                                    src_aspect,
                                    tol,
                                    rot_quarter,
                                );
                                cc.send_pinch(CMD_PINCH_UP, p0.nx, p0.ny, p1.nx, p1.ny);
                                m.pinch_active = false;
                                m.last_pinch_dist = 8000.0;
                            } else if !ctrl_held && (scroll.x.abs() > 0.5 || scroll.y.abs() > 0.5) {
                                let vm = (scroll.y * 40.0).round() as i32;
                                let hm = (-scroll.x * 40.0).round() as i32;
                                let (hm_rot, vm_rot) = rotate_scroll_delta(hm, vm, rot_quarter);
                                cc.send_scroll(pt.nx, pt.ny, vm_rot, hm_rot);
                            }
                        }
                    }

                    if !ctx.wants_keyboard_input() {
                        for ev in events {
                            match ev {
                                egui::Event::Paste(text) if !text.is_empty() => {
                                    self.last_synced_clip = text.clone();
                                    cc.send_paste_text(&text);
                                }
                                egui::Event::Copy => {
                                    cc.send_copy_sync();
                                }
                                egui::Event::Text(text) if !ctrl_held && !text.is_empty() => {
                                    cc.send_commit_text(&text);
                                }
                                egui::Event::Key {
                                    key,
                                    pressed: true,
                                    modifiers,
                                    ..
                                } => {
                                    if (modifiers.mac_cmd || modifiers.ctrl) && key == egui::Key::U {
                                        action_wake_unlock = true;
                                        continue;
                                    }
                                    let code = match key {
                                        egui::Key::Enter => Some(66),
                                        egui::Key::Backspace => Some(67),
                                        egui::Key::Delete => Some(112),
                                        egui::Key::Tab => Some(61),
                                        egui::Key::Escape => Some(4),
                                        egui::Key::ArrowUp => Some(19),
                                        egui::Key::ArrowDown => Some(20),
                                        egui::Key::ArrowLeft => Some(21),
                                        egui::Key::ArrowRight => Some(22),
                                        _ => None,
                                    };
                                    if let Some(kc) = code {
                                        cc.send_key_tap(kc);
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                }
            });

        // Auto-hiding Apple-grade floating top toolbar + bottom navigation pill (mathematically zero-overlap)
        let hover_pos = ctx.input(|i| i.pointer.hover_pos());
        let pointer_near_top = hover_pos
            .map(|p| avail_rect.contains(p) && p.y <= avail_rect.min.y + 60.0)
            .unwrap_or(false);
        let pointer_near_bottom = hover_pos
            .map(|p| avail_rect.contains(p) && p.y >= avail_rect.max.y - 62.0)
            .unwrap_or(false);
        let pinned_toolbar = !m.connected
            || watch_only
            || m.sidebar_open
            || m.show_settings_popover
            || self.show_notif_hub;
        if pointer_near_top || pointer_near_bottom || pinned_toolbar {
            m.last_toolbar_reveal = Instant::now();
        }
        let target_alpha = if m.pointer_down && !pinned_toolbar {
            0.0
        } else if pinned_toolbar || m.last_toolbar_reveal.elapsed() < Duration::from_millis(2200) {
            1.0
        } else {
            0.0
        };
        let alpha_delta = target_alpha - m.toolbar_alpha;
        if alpha_delta.abs() > 0.02 {
            m.toolbar_alpha += alpha_delta.signum() * alpha_delta.abs().min(0.18);
            ctx.request_repaint_after(Duration::from_millis(20));
        } else {
            m.toolbar_alpha = target_alpha;
        }
        let haptic_active = m
            .last_haptic
            .as_ref()
            .map(|(_, at)| at.elapsed() < Duration::from_millis(450))
            .unwrap_or(false);
        if haptic_active {
            ctx.request_repaint_after(Duration::from_millis(40));
        }

        if m.toolbar_alpha > 0.04 {
            let alpha = m.toolbar_alpha;
            let bar_w = (avail_rect.width() - 16.0).max(260.0);
            egui::Area::new(egui::Id::new("mirror_floating_toolbar"))
                .order(egui::Order::Foreground)
                .fixed_pos(egui::pos2(avail_rect.min.x + 8.0, avail_rect.min.y + 8.0))
                .show(ctx, |ui| {
                    ui.set_opacity(alpha);
                    ui.set_min_width(bar_w);
                    ui.set_max_width(bar_w);
                    egui::Frame::none()
                        .fill(egui::Color32::from_rgba_unmultiplied(15, 21, 34, 235))
                        .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_white_alpha(38)))
                        .rounding(12.0)
                        .inner_margin(egui::Margin::symmetric(10.0, 6.0))
                        .show(ui, |ui| {
                            let inner_w = (bar_w - 20.0).max(200.0);
                            let right_w = if watch_only { 128.0_f32 } else { 190.0_f32 };
                            let left_w = (inner_w - right_w - 8.0).max(60.0);
                            let mode_tag = if watch_only {
                                "MCAST"
                            } else {
                                match m.mode {
                                    ConnectionMode::Usb => "USB",
                                    ConnectionMode::WifiSmooth => "UDP",
                                    ConnectionMode::WifiFull => "TCP",
                                }
                            };
                            let mut summary = if m.connected {
                                format!(
                                    "{} • {mode_tag} {}fps • {:.1}M",
                                    m.device.name,
                                    m.telemetry.fps,
                                    m.telemetry.mbps,
                                )
                            } else {
                                format!("{} • Đang kết nối...", m.device.name)
                            };
                            if let Some(dh) = m.device_health {
                                if left_w > 280.0 && m.connected {
                                    summary.push_str(&format!(" • {}%", dh.battery_pct));
                                }
                            }
                            if let Some((hev, at)) = &m.last_haptic {
                                if at.elapsed() < Duration::from_millis(450) && left_w > 320.0 {
                                    summary.push_str(&format!(" • {}", hev.kind_label()));
                                }
                            }
                            let mut tip = format!(
                                "{}×{} • {} | {}",
                                m.video_w,
                                m.video_h,
                                m.decoder.backend_label(),
                                self.active_gpu_label
                            );
                            if let Some(dh) = m.device_health {
                                tip.push_str(&format!(
                                    "\nPin {}% • {:.1}°C • Wi-Fi {} dBm ({}/4) • RAM {} MB • SDK {}",
                                    dh.battery_pct,
                                    dh.temp_celsius(),
                                    dh.wifi_rssi,
                                    dh.wifi_signal_level,
                                    dh.free_ram_mb,
                                    dh.android_sdk
                                ));
                            }

                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                ui.allocate_ui_with_layout(
                                    egui::vec2(left_w, 26.0),
                                    egui::Layout::left_to_right(egui::Align::Center),
                                    |ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0;
                                        if icons::icon_only_button(
                                            ui,
                                            Icon::ArrowLeft,
                                            egui::Color32::from_rgb(226, 232, 240),
                                            25.0,
                                            false,
                                            "Về Dashboard",
                                        )
                                        .clicked()
                                        {
                                            exit_mirror = true;
                                        }
                                        let (dr, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
                                        if ui.is_rect_visible(dr) {
                                            ui.painter().circle_filled(
                                                dr.center(),
                                                3.8,
                                                if m.connected {
                                                    egui::Color32::from_rgb(74, 222, 128)
                                                } else {
                                                    egui::Color32::from_rgb(251, 191, 36)
                                                },
                                            );
                                        }
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(summary)
                                                    .size(12.0)
                                                    .color(egui::Color32::from_rgb(241, 245, 249)),
                                            )
                                            .truncate(),
                                        )
                                        .on_hover_text(tip);
                                    },
                                );

                                ui.allocate_ui_with_layout(
                                    egui::vec2(right_w, 26.0),
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.spacing_mut().item_spacing.x = 5.0;
                                        if !watch_only {
                                            if icons::icon_only_button(
                                                ui,
                                                Icon::Wrench,
                                                egui::Color32::from_rgb(226, 232, 240),
                                                25.0,
                                                m.sidebar_open,
                                                "Mở/đóng trình quản lý VM",
                                            )
                                            .clicked()
                                            {
                                                m.sidebar_open = !m.sidebar_open;
                                                let delta = if m.sidebar_open { 320.0 } else { -320.0 };
                                                let cur = ctx.screen_rect().size();
                                                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                                                    (cur.x + delta).max(460.0),
                                                    cur.y,
                                                )));
                                            }
                                            if icons::icon_only_button(
                                                ui,
                                                Icon::Settings,
                                                egui::Color32::from_rgb(226, 232, 240),
                                                25.0,
                                                m.show_settings_popover,
                                                "Cài đặt nhanh & Âm thanh / Aeron",
                                            )
                                            .clicked()
                                            {
                                                m.show_settings_popover = !m.show_settings_popover;
                                            }
                                        }
                                        let notif_n = self.notifications.len();
                                        let n_lbl = if notif_n > 0 {
                                            format!("{notif_n}")
                                        } else {
                                            String::new()
                                        };
                                        let n_fill = if self.show_notif_hub {
                                            Some(egui::Color32::from_rgba_unmultiplied(59, 130, 246, 85))
                                        } else {
                                            None
                                        };
                                        if icons::icon_text_button(
                                            ui,
                                            Icon::Bell,
                                            egui::Color32::from_rgb(96, 165, 250),
                                            &n_lbl,
                                            25.0,
                                            11.5,
                                            n_fill,
                                            None,
                                        )
                                        .on_hover_text("Trung tâm thông báo Android")
                                        .clicked()
                                        {
                                            action_toggle_notif_hub = true;
                                        }
                                        if let Some(ap) = &m.audio_player {
                                            let muted = ap.is_muted();
                                            let (a_ico, a_col) = if muted {
                                                (Icon::VolumeX, egui::Color32::from_rgb(248, 113, 113))
                                            } else if m.audio_status.in_call {
                                                (Icon::Phone, egui::Color32::from_rgb(52, 211, 153))
                                            } else if watch_only || self.prefs.media_audio_mode > 0 || self.prefs.call_audio_mode > 0 {
                                                (Icon::Volume2, egui::Color32::from_rgb(96, 165, 250))
                                            } else {
                                                (Icon::Volume1, egui::Color32::from_rgb(148, 163, 184))
                                            };
                                            if icons::icon_only_button(ui, a_ico, a_col, 25.0, false, "Tắt/Bật tiếng loa desktop").clicked() {
                                                ap.set_muted(!muted);
                                            }
                                        }
                                        if watch_only {
                                            if icons::icon_only_button(ui, Icon::RotateCw, egui::Color32::from_rgb(226, 232, 240), 25.0, false, "Xoay +90°").clicked() {
                                                self.prefs.remote_local_rot = (self.prefs.remote_local_rot + 1) & 3;
                                                prefs_dirty = true;
                                            }
                                            if icons::icon_only_button(ui, Icon::RotateCcw, egui::Color32::from_rgb(226, 232, 240), 25.0, false, "Xoay -90°").clicked() {
                                                self.prefs.remote_local_rot = (self.prefs.remote_local_rot + 3) & 3;
                                                prefs_dirty = true;
                                            }
                                        } else {
                                            let sec_active = m.secure_ui_pinned
                                                || m.device_health.map(|d| d.secure_screen).unwrap_or(false)
                                                || m.secure_ui.as_ref().map(|s| s.secure).unwrap_or(false);
                                            if icons::icon_only_button(
                                                ui,
                                                Icon::Shield,
                                                if sec_active {
                                                    egui::Color32::from_rgb(56, 189, 248)
                                                } else {
                                                    egui::Color32::from_rgb(226, 232, 240)
                                                },
                                                25.0,
                                                m.secure_ui_pinned,
                                                "Màn hình bảo mật (FLAG_SECURE Accessibility Bridge)",
                                            )
                                            .clicked()
                                            {
                                                m.secure_ui_pinned = !m.secure_ui_pinned;
                                                if m.secure_ui_pinned {
                                                    pending_secure_action = Some(("refresh".into(), -1, -1.0, -1.0, false, 0, String::new()));
                                                }
                                            }
                                            let lock_tint = if m.device_health.map(|d| d.keyguard_locked || !d.interactive).unwrap_or(false) {
                                                egui::Color32::from_rgb(45, 212, 191)
                                            } else {
                                                egui::Color32::from_rgb(226, 232, 240)
                                            };
                                            if icons::icon_only_button(ui, Icon::Lock, lock_tint, 25.0, false, "Đánh thức & Mở khóa (Cmd+U)").clicked() {
                                                action_wake_unlock = true;
                                            }
                                        }
                                    },
                                );
                            });
                        });
                });

            if !watch_only && m.connected {
                let nav_x = (avail_rect.center().x - 134.0).max(avail_rect.min.x + 8.0);
                let nav_y = (avail_rect.max.y - 46.0).max(avail_rect.min.y + 52.0);
                egui::Area::new(egui::Id::new("mirror_bottom_nav_pill"))
                    .order(egui::Order::Foreground)
                    .fixed_pos(egui::pos2(nav_x, nav_y))
                    .show(ctx, |ui| {
                        ui.set_opacity(alpha);
                        egui::Frame::none()
                            .fill(egui::Color32::from_rgba_unmultiplied(15, 21, 34, 235))
                            .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_white_alpha(38)))
                            .rounding(16.0)
                            .inner_margin(egui::Margin::symmetric(10.0, 5.0))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    if icons::icon_only_button(ui, Icon::ArrowLeft, egui::Color32::from_rgb(226, 232, 240), 26.0, false, "Back").clicked() {
                                        if let Some(cc) = &m.ctrl { cc.send_key_tap(4); }
                                    }
                                    if icons::icon_only_button(ui, Icon::CircleDot, egui::Color32::from_rgb(226, 232, 240), 26.0, false, "Home").clicked() {
                                        if let Some(cc) = &m.ctrl { cc.send_key_tap(3); }
                                    }
                                    if icons::icon_only_button(ui, Icon::Square, egui::Color32::from_rgb(226, 232, 240), 26.0, false, "Đa nhiệm").clicked() {
                                        if let Some(cc) = &m.ctrl { cc.send_key_tap(187); }
                                    }
                                    if self.prefs.orientation_mode as i32 == ORIENT_INDEPENDENT_REMOTE {
                                        if icons::icon_only_button(ui, Icon::RotateCw, egui::Color32::from_rgb(167, 139, 250), 26.0, false, "Xoay cửa sổ +90°").clicked() {
                                            self.prefs.remote_local_rot = (self.prefs.remote_local_rot + 1) & 3;
                                            prefs_dirty = true;
                                        }
                                    } else if icons::icon_only_button(ui, Icon::RefreshCw, egui::Color32::from_rgb(226, 232, 240), 26.0, false, "Xoay màn hình Android").clicked() {
                                        if let Some(cc) = &m.ctrl { cc.send_rotate(); }
                                    }
                                    let (p_ico, p_col) = if m.pixel_screen_on {
                                        (Icon::Sun, egui::Color32::from_rgb(251, 191, 36))
                                    } else {
                                        (Icon::Moon, egui::Color32::from_rgb(167, 139, 250))
                                    };
                                    if icons::icon_only_button(ui, p_ico, p_col, 26.0, false, "Tắt/Bật màn hình Android").clicked() {
                                        m.pixel_screen_on = !m.pixel_screen_on;
                                        if let Some(cc) = &m.ctrl { cc.send_screen_power(m.pixel_screen_on); }
                                    }
                                    if icons::icon_only_button(ui, Icon::Camera, egui::Color32::from_rgb(56, 189, 248), 26.0, false, "Chụp màn hình").clicked() {
                                        action_screenshot = true;
                                    }
                                    if icons::icon_only_button(ui, Icon::Folder, egui::Color32::from_rgb(251, 191, 36), 26.0, false, "Gửi tệp / Cài APK").clicked() {
                                        action_push_pick = true;
                                    }
                                });
                            });
                    });
            }

            if m.show_settings_popover && !watch_only {
                let pop_pos = egui::pos2((avail_rect.max.x - 328.0).max(avail_rect.min.x + 8.0), avail_rect.min.y + 52.0);
                egui::Area::new(egui::Id::new("mirror_settings_popover"))
                    .order(egui::Order::Foreground)
                    .fixed_pos(pop_pos)
                    .show(ctx, |ui| {
                        ui.set_max_width(320.0);
                        egui::Frame::none()
                            .fill(egui::Color32::from_rgba_unmultiplied(20, 26, 40, 245))
                            .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(56, 189, 248).linear_multiply(0.5)))
                            .rounding(12.0)
                            .inner_margin(12.0)
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    icons::icon_heading(ui, Icon::Settings, egui::Color32::from_rgb(96, 165, 250), egui::RichText::new("Cài đặt nhanh Omni-Cute").strong().size(13.0), 14.0);
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        if icons::icon_only_button(ui, Icon::X, egui::Color32::from_rgb(148, 163, 184), 20.0, false, "Đóng").clicked() {
                                            m.show_settings_popover = false;
                                        }
                                    });
                                });
                                ui.separator();

                                if m.mode == ConnectionMode::WifiSmooth {
                                    let mcast_on = m.multicast_active_local || m.transport_stats.multicast_active;
                                    let abr_mbps = if m.transport_stats.applied_bitrate_kbps > 0 {
                                        m.transport_stats.applied_bitrate_kbps as f32 / 1000.0
                                    } else {
                                        self.prefs.bitrate_bps as f32 / 1_000_000.0
                                    };
                                    icons::icon_label(
                                        ui,
                                        Icon::Rocket,
                                        egui::Color32::from_rgb(134, 239, 172),
                                        egui::RichText::new(format!(
                                            "ABR {abr_mbps:.1}M • FEC {} • NAK +{} • Jitter {:.0}ms • RTT {}ms",
                                            m.transport_stats.fec_label(),
                                            m.telemetry.nack_recovered,
                                            m.telemetry.jitter_ms,
                                            m.rtt_ms
                                        ))
                                        .size(11.0)
                                        .color(egui::Color32::from_rgb(134, 239, 172)),
                                    );
                                    if icons::icon_checkbox(ui, &mut self.prefs.adaptive_bitrate, Icon::Rocket, egui::Color32::from_rgb(56, 189, 248), "Aeron ABR/FEC Tự động") {
                                        m.abr_enabled_atomic.store(self.prefs.adaptive_bitrate, Ordering::Relaxed);
                                        abr_dirty = true;
                                        prefs_dirty = true;
                                    }
                                    let mut mc = mcast_on;
                                    if icons::icon_checkbox(ui, &mut mc, Icon::Radio, egui::Color32::from_rgb(52, 211, 153), "Multicast 1→N") {
                                        action_toggle_mcast = Some(mc);
                                    }
                                    ui.separator();
                                }

                                ui.label(egui::RichText::new("Âm thanh Media:").size(11.5).strong());
                                ui.horizontal_wrapped(|ui| {
                                    for (idx, lbl) in [(0u8, "Máy gốc"), (1u8, "2 máy"), (2u8, "Chỉ Remote")] {
                                        if ui.selectable_label(self.prefs.media_audio_mode == idx, lbl).clicked() {
                                            self.prefs.media_audio_mode = idx;
                                            audio_cfg_dirty = true;
                                            prefs_dirty = true;
                                        }
                                    }
                                });
                                let mut mute_sys = !self.prefs.keep_system_audio_on_source;
                                if icons::icon_checkbox(ui, &mut mute_sys, Icon::BellOff, egui::Color32::from_rgb(251, 191, 36), "Tắt tiếng hệ thống máy gốc (REMOTE_ONLY)") {
                                    self.prefs.keep_system_audio_on_source = !mute_sys;
                                    audio_cfg_dirty = true;
                                    prefs_dirty = true;
                                }
                                if icons::icon_checkbox(ui, &mut self.prefs.auto_copy_otp, Icon::Key, egui::Color32::from_rgb(251, 191, 36), "Tự động copy OTP") {
                                    prefs_dirty = true;
                                }
                                if icons::icon_checkbox(ui, &mut self.prefs.native_notifications, Icon::Bell, egui::Color32::from_rgb(96, 165, 250), "Thông báo OS") {
                                    prefs_dirty = true;
                                }
                            });
                    });
            }

            let show_secure_ui = !watch_only
                && (m.secure_ui_pinned
                    || m.device_health.map(|d| d.secure_screen).unwrap_or(false)
                    || m.secure_ui.as_ref().map(|s| s.secure).unwrap_or(false));
            let need_unlock_pill = !watch_only
                && !show_secure_ui
                && m.device_health
                    .map(|d| d.keyguard_locked || !d.interactive)
                    .unwrap_or(false);

            if need_unlock_pill {
                let dh = m.device_health.unwrap_or_default();
                let pill_label = if dh.keyguard_locked {
                    "Đánh thức & Mở khóa"
                } else {
                    "Đánh thức màn hình"
                };
                egui::Area::new(egui::Id::new("mirror_unlock_pill"))
                    .order(egui::Order::Foreground)
                    .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 56.0))
                    .show(ctx, |ui| {
                        egui::Frame::none()
                            .fill(egui::Color32::from_rgba_unmultiplied(15, 118, 110, 235))
                            .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(45, 212, 191)))
                            .rounding(18.0)
                            .inner_margin(egui::Margin::symmetric(14.0, 6.0))
                            .show(ui, |ui| {
                                if icons::icon_text_button(
                                    ui,
                                    Icon::Lock,
                                    egui::Color32::WHITE,
                                    pill_label,
                                    22.0,
                                    12.5,
                                    None,
                                    None,
                                )
                                .clicked()
                                {
                                    action_wake_unlock = true;
                                }
                            });
                    });
            }

            if show_secure_ui {
                let ov_size = egui::vec2(
                    (avail_rect.width() - 20.0).clamp(300.0, 500.0),
                    (avail_rect.height() - 68.0).clamp(360.0, 780.0),
                );
                let ov_pos = egui::pos2(
                    avail_rect.center().x - ov_size.x * 0.5,
                    (avail_rect.min.y + 54.0).min(avail_rect.max.y - ov_size.y - 10.0).max(avail_rect.min.y + 8.0),
                );
                egui::Area::new(egui::Id::new("mirror_secure_ui_overlay"))
                    .order(egui::Order::Foreground)
                    .fixed_pos(ov_pos)
                    .show(ctx, |ui| {
                        ui.set_min_size(ov_size);
                        ui.set_max_size(ov_size);
                        egui::Frame::none()
                            .fill(egui::Color32::from_rgba_unmultiplied(11, 15, 23, 246))
                            .stroke(egui::Stroke::new(1.2_f32, egui::Color32::from_rgb(56, 189, 248).linear_multiply(0.6)))
                            .rounding(14.0)
                            .inner_margin(12.0)
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    icons::allocate_icon(ui, Icon::Shield, 16.0, egui::Color32::from_rgb(56, 189, 248));
                                    let head = if let Some(s) = &m.secure_ui {
                                        let kind = if s.secure { "FLAG_SECURE" } else if s.locked { "Màn hình khóa" } else { "Inspector" };
                                        let ttl = if !s.title.is_empty() { &s.title } else if !s.pkg.is_empty() { &s.pkg } else { "Thiết bị gốc" };
                                        format!("{kind} • {ttl} ({})", s.nodes.len())
                                    } else {
                                        "Màn hình bảo mật (Đang đồng bộ...)".to_string()
                                    };
                                    ui.label(egui::RichText::new(head).strong().size(13.0).color(egui::Color32::from_rgb(241, 245, 249)));
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        if icons::icon_only_button(ui, Icon::X, egui::Color32::from_rgb(148, 163, 184), 22.0, false, "Đóng").clicked() {
                                            m.secure_ui_pinned = false;
                                        }
                                        if icons::icon_only_button(ui, Icon::RefreshCw, egui::Color32::from_rgb(56, 189, 248), 22.0, false, "Làm mới cây UI").clicked() {
                                            pending_secure_action = Some(("refresh".into(), -1, -1.0, -1.0, false, 0, String::new()));
                                        }
                                    });
                                });
                                ui.label(
                                    egui::RichText::new("Android ẩn hình FLAG_SECURE khi không root. Nếu hiện hộp thoại vân tay/khuôn mặt hãy bấm 'Use PIN' / 'Dùng mã PIN' bên dưới.")
                                        .size(11.0)
                                        .color(egui::Color32::from_rgb(148, 163, 184)),
                                );
                                ui.add_space(6.0);

                                let canvas_h = (ov_size.y - 160.0).max(160.0);
                                if let Some(snap) = m.secure_ui.clone() {
                                    let aspect = (snap.w.max(1) as f32) / (snap.h.max(1) as f32);
                                    let avail_w = ui.available_width();
                                    let mut box_w = avail_w;
                                    let mut box_h = box_w / aspect.max(0.25);
                                    if box_h > canvas_h {
                                        box_h = canvas_h;
                                        box_w = box_h * aspect;
                                    }
                                    let (canvas_rect, _) = ui.allocate_exact_size(egui::vec2(box_w.max(140.0), box_h.max(160.0)), egui::Sense::hover());
                                    ui.painter().rect(
                                        canvas_rect,
                                        10.0,
                                        egui::Color32::from_rgb(16, 22, 34),
                                        egui::Stroke::new(1.0_f32, egui::Color32::from_rgba_unmultiplied(56, 189, 248, 60)),
                                    );
                                    if snap.nodes.is_empty() {
                                        ui.painter().text(
                                            canvas_rect.center(),
                                            egui::Align2::CENTER_CENTER,
                                            "Chưa có node tương tác.\nBấm Làm mới hoặc kiểm tra Accessibility trên Omni Agent.",
                                            egui::FontId::proportional(12.5),
                                            egui::Color32::from_rgb(148, 163, 184),
                                        );
                                    } else {
                                        let sx = canvas_rect.width() / (snap.w.max(1) as f32);
                                        let sy = canvas_rect.height() / (snap.h.max(1) as f32);
                                        for node in &snap.nodes {
                                            let l = canvas_rect.min.x + (node.b[0] as f32 * sx).clamp(0.0, canvas_rect.width() - 18.0);
                                            let t = canvas_rect.min.y + (node.b[1] as f32 * sy).clamp(0.0, canvas_rect.height() - 16.0);
                                            let r = canvas_rect.min.x + (node.b[2] as f32 * sx).clamp(l - canvas_rect.min.x + 26.0, canvas_rect.width());
                                            let b = canvas_rect.min.y + (node.b[3] as f32 * sy).clamp(t - canvas_rect.min.y + 20.0, canvas_rect.height());
                                            let nrect = egui::Rect::from_min_max(egui::pos2(l, t), egui::pos2(r, b));
                                            let is_input = node.e || node.k == "password" || node.k == "input";
                                            let interactive = node.c || is_input || node.k == "button" || node.k == "switch" || node.k == "check";
                                            let label = node.display_label();
                                            if interactive {
                                                let fill = if is_input {
                                                    egui::Color32::from_rgb(22, 34, 56)
                                                } else if node.ck {
                                                    egui::Color32::from_rgb(15, 76, 68)
                                                } else {
                                                    egui::Color32::from_rgb(30, 41, 59)
                                                };
                                                let stroke = if node.f || node.id == m.secure_target_node {
                                                    egui::Color32::from_rgb(56, 189, 248)
                                                } else {
                                                    egui::Color32::from_rgb(71, 85, 105)
                                                };
                                                let display = if is_input {
                                                    format!("[] {label}")
                                                } else {
                                                    label
                                                };
                                                let btn = egui::Button::new(
                                                    egui::RichText::new(display)
                                                        .size(11.0)
                                                        .color(egui::Color32::WHITE),
                                                )
                                                .fill(fill)
                                                .stroke(egui::Stroke::new(1.0_f32, stroke))
                                                .rounding(6.0);
                                                if ui.put(nrect, btn).clicked() {
                                                    if is_input {
                                                        m.secure_target_node = node.id;
                                                    }
                                                    let cx = ((node.b[0] + node.b[2]) as f64 * 0.5) / (snap.w.max(1) as f64);
                                                    let cy = ((node.b[1] + node.b[3]) as f64 * 0.5) / (snap.h.max(1) as f64);
                                                    pending_secure_action = Some(("click".into(), node.id, cx, cy, false, 0, String::new()));
                                                }
                                            } else if !label.is_empty() {
                                                ui.painter().text(
                                                    egui::pos2(nrect.min.x + 2.0, nrect.center().y),
                                                    egui::Align2::LEFT_CENTER,
                                                    label,
                                                    egui::FontId::proportional(11.0),
                                                    egui::Color32::from_rgb(203, 213, 225),
                                                );
                                            }
                                        }
                                    }
                                } else {
                                    ui.allocate_ui(egui::vec2(ui.available_width(), canvas_h), |ui| {
                                        ui.centered_and_justified(|ui| {
                                            ui.label(egui::RichText::new("Đang đợi Omni Agent gửi giao diện qua :5567...").color(egui::Color32::from_rgb(148, 163, 184)));
                                        });
                                    });
                                }

                                ui.add_space(6.0);
                                ui.horizontal(|ui| {
                                    if icons::icon_text_button(ui, Icon::Lock, egui::Color32::from_rgb(45, 212, 191), "Mở khóa", 24.0, 11.5, Some(egui::Color32::from_rgb(15, 76, 68)), None).clicked() {
                                        action_wake_unlock = true;
                                    }
                                    if icons::icon_text_button(ui, Icon::ArrowLeft, egui::Color32::from_rgb(226, 232, 240), "Quay lại", 24.0, 11.5, None, None).clicked() {
                                        pending_secure_action = Some(("global".into(), -1, -1.0, -1.0, false, 1, String::new()));
                                    }
                                });
                                ui.horizontal(|ui| {
                                    let edit_resp = ui.add(
                                        egui::TextEdit::singleline(&mut m.secure_secret_draft)
                                            .password(true)
                                            .hint_text("PIN / Mật khẩu (ẩn cục bộ)...")
                                            .desired_width((ui.available_width() - 170.0).max(110.0)),
                                    );
                                    let enter_submit = edit_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                                    if (enter_submit
                                        || icons::icon_text_button(ui, Icon::Key, egui::Color32::WHITE, "Gửi Agent", 24.0, 11.5, Some(egui::Color32::from_rgb(37, 99, 235)), None).clicked())
                                        && !m.secure_secret_draft.is_empty()
                                    {
                                        let secret = std::mem::take(&mut m.secure_secret_draft);
                                        pending_secure_action = Some(("set_text".into(), m.secure_target_node, -1.0, -1.0, true, 0, secret));
                                    }
                                    if icons::icon_text_button(ui, Icon::Keyboard, egui::Color32::from_rgb(226, 232, 240), "Phím cứng", 24.0, 11.5, None, None).clicked()
                                        && !m.secure_secret_draft.is_empty()
                                    {
                                        let mut secret = std::mem::take(&mut m.secure_secret_draft);
                                        secret.push('\n');
                                        action_type_secret = Some(secret);
                                    }
                                });
                            });
                    });
            }
        }

        if prefs_dirty {
            self.store.save_prefs(&self.prefs);
        }
        if audio_cfg_dirty {
            self.sync_audio_config();
        } else if sync_delay_dirty {
            if let Some(m) = &self.active {
                if let Some(cc) = &m.ctrl {
                    cc.send_audio_sync_offset(self.prefs.audio_sync_delay_ms);
                }
            }
        }
        if mic_toggle_dirty {
            self.sync_mic_capture();
        }
        if orient_dirty {
            if let Some(m) = &self.active {
                if let Some(cc) = &m.ctrl {
                    cc.send_orientation(
                        self.prefs.orientation_mode as i32,
                        self.prefs.force_ignore_app_orient,
                    );
                }
            }
        }
        if abr_dirty {
            if let Some(m) = &self.active {
                if let Some(cc) = &m.ctrl {
                    cc.send_receiver_status(
                        m.telemetry.loss_permille,
                        m.telemetry.fec_permille,
                        m.telemetry.jitter_ms.round().clamp(0.0, 65535.0) as u16,
                        m.rtt_ms,
                        0,
                        self.prefs.adaptive_bitrate,
                    );
                }
            }
        }
        if let Some(enable) = action_toggle_mcast {
            self.toggle_session_multicast(enable);
        }
        if action_wake_unlock {
            if let Some(m) = &self.active {
                if let Some(cc) = &m.ctrl {
                    cc.send_wake_unlock(true);
                }
            }
            self.dispatch_secure_ui_action(&device_ip_copy, "wake_unlock", -1, -1.0, -1.0, false, 0, "");
            self.dispatch_secure_ui_action(&device_ip_copy, "refresh", -1, -1.0, -1.0, false, 0, "");
        }
        if let Some(secret) = action_type_secret {
            if let Some(m) = &self.active {
                if let Some(cc) = &m.ctrl {
                    cc.send_type_secret(&secret);
                }
            }
        }
        if let Some((act, node_id, nx, ny, submit, global_action, secret)) = pending_secure_action {
            self.dispatch_secure_ui_action(&device_ip_copy, &act, node_id, nx, ny, submit, global_action, &secret);
        }

        // Post-UI async dispatches outside borrow of m
        if !dropped.is_empty() {
            if let Some(adb) = adb_opt.clone() {
                for df in dropped {
                    if let Some(path) = df.path {
                        self.push_or_install_path_async(adb.clone(), path, current_dir.clone());
                    }
                }
            }
        }
        if action_push_pick {
            if let (Some(adb), Some(path)) = (adb_opt.clone(), rfd::FileDialog::new().pick_file()) {
                self.push_or_install_path_async(adb, path, current_dir.clone());
            }
        }
        if action_screenshot {
            if let Some(adb) = adb_opt.clone() {
                self.capture_screenshot_async(adb);
            }
        }
        if action_load_apps {
            if let Some(adb) = adb_opt.clone() {
                self.load_apps_async(adb);
            }
        }
        if let Some(dir) = action_reload_dir {
            if let Some(adb) = adb_opt.clone() {
                self.fetch_dir_async(adb, dir);
            }
        }
        if let Some((rp, name)) = action_pull_file {
            if let Some(adb) = adb_opt.clone() {
                self.pull_file_async(adb, rp, name);
            }
        }
        if let Some(pkg) = action_launch_pkg {
            if let Some(adb) = adb_opt.clone() {
                std::thread::spawn(move || {
                    let _ = adb.exec_shell(
                        &format!("monkey -p '{pkg}' -c android.intent.category.LAUNCHER 1"),
                        Duration::from_secs(4),
                    );
                });
            }
        }
        if let Some(pkg) = action_stop_pkg {
            if let Some(adb) = adb_opt.clone() {
                std::thread::spawn(move || {
                    let _ = adb.exec_shell(&format!("am force-stop '{pkg}'"), Duration::from_secs(4));
                });
            }
        }
        if let Some(pkg) = action_uninstall_pkg {
            if let Some(adb) = adb_opt {
                let ev = Arc::clone(&self.events);
                std::thread::spawn(move || {
                    if let Ok(out) = adb.exec_shell(&format!("pm uninstall '{pkg}'"), Duration::from_secs(15)) {
                        ev.lock()
                            .unwrap()
                            .push_back(UiEvent::Status(format!("Gỡ {pkg}: {}", out.trim())));
                    }
                });
            }
        }

        if action_toggle_notif_hub {
            self.show_notif_hub = !self.show_notif_hub;
        }
        if action_send_clip_img {
            self.send_clipboard_image_now(None);
        }

        if exit_mirror {
            self.active = None;
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(620.0, 720.0)));
            ctx.send_viewport_cmd(egui::ViewportCommand::Title("Omni-Cute".to_string()));
            self.trigger_device_probe(false);
        }
    }

    fn render_modals_and_toast(&mut self, ctx: &egui::Context) {
        if self.show_add_dialog {
            egui::Window::new("Thêm thiết bị Wi-Fi ADB")
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Tên máy:");
                        ui.text_edit_singleline(&mut self.add_name);
                    });
                    ui.horizontal(|ui| {
                        ui.label("IP:      ");
                        ui.text_edit_singleline(&mut self.add_ip);
                    });
                    ui.horizontal(|ui| {
                        ui.label("Cổng:    ");
                        ui.text_edit_singleline(&mut self.add_port);
                    });
                    ui.horizontal(|ui| {
                        if ui.button("Lưu").clicked() {
                            let default_port = self.add_port.trim().parse::<u16>().unwrap_or(5555);
                            let (ip, port) = split_host_port(&self.add_ip, default_port);
                            let name = self.add_name.trim().to_string();
                            if !ip.is_empty() && port > 0 {
                                self.store.upsert_device(&name, &ip, port, "");
                                if let Some(cp) = &self.continuity {
                                    cp.add_hint_ip(&ip);
                                }
                                self.devices = self.store.load_devices();
                                self.trigger_device_probe(false);
                                self.show_add_dialog = false;
                            }
                        }
                        if ui.button("Hủy").clicked() {
                            self.show_add_dialog = false;
                        }
                    });
                });
        }

        if self.show_qr_modal {
            egui::Window::new("Ghép nối Wireless Debugging QR")
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.label("Mở Tùy chọn nhà phát triển -> Gỡ lỗi qua Wi-Fi -> Ghép nối thiết bị bằng mã QR:");
                    ui.add_space(6.0);
                    let n = self.qr_matrix.len();
                    if n > 0 {
                        let size = 220.0;
                        let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
                        let painter = ui.painter();
                        painter.rect_filled(rect, 4.0, egui::Color32::WHITE);
                        let pad = 12.0;
                        let cell = (size - pad * 2.0) / (n as f32);
                        for (r, row) in self.qr_matrix.iter().enumerate() {
                            for (c, &dark) in row.iter().enumerate() {
                                if dark {
                                    let min = egui::pos2(
                                        rect.min.x + pad + c as f32 * cell,
                                        rect.min.y + pad + r as f32 * cell,
                                    );
                                    painter.rect_filled(
                                        egui::Rect::from_min_size(min, egui::vec2(cell + 0.3, cell + 0.3)),
                                        0.0,
                                        egui::Color32::BLACK,
                                    );
                                }
                            }
                        }
                    }
                    ui.label(egui::RichText::new(&self.qr_payload).size(11.0).monospace());
                    if ui.button("Đóng").clicked() {
                        self.show_qr_modal = false;
                    }
                });
        }

        if self.show_peer_ip_modal {
            egui::Window::new("Thêm Continuity Peer (IP LAN)")
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.label("Nhập IP máy chạy Omni-Cute trên LAN:");
                    ui.text_edit_singleline(&mut self.manual_peer_ip);
                    ui.horizontal(|ui| {
                        if ui.button("Kết nối").clicked() {
                            let ip = self.manual_peer_ip.trim().to_string();
                            if !ip.is_empty() {
                                if let Some(cp) = &self.continuity {
                                    cp.add_hint_ip(&ip);
                                    cp.add_manual_peer(
                                        format!("manual_{ip}"),
                                        ip.clone(),
                                        "lan".into(),
                                        ip.clone(),
                                        CONTINUITY_DEFAULT_PORT,
                                    );
                                    cp.announce_now();
                                }
                                self.show_peer_ip_modal = false;
                            }
                        }
                        if ui.button("Hủy").clicked() {
                            self.show_peer_ip_modal = false;
                        }
                    });
                });
        }

        // Notification Hub Window
        if self.show_notif_hub {
            let mut copy_otp_val: Option<String> = None;
            let mut open_notif: Option<NotificationPayload> = None;
            let mut dismiss_key: Option<String> = None;
            let mut reply_submit: Option<(String, String)> = None;
            let mut clear_all = false;
            let mut prefs_dirty = false;
            let mut open_win = self.show_notif_hub;

            egui::Window::new("Trung tâm thông báo Android")
                .open(&mut open_win)
                .default_width(360.0)
                .max_height(460.0)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        if icons::icon_checkbox(ui, &mut self.prefs.auto_copy_otp, Icon::Key, egui::Color32::from_rgb(251, 191, 36), "Tự copy OTP") {
                            prefs_dirty = true;
                        }
                        if icons::icon_checkbox(ui, &mut self.prefs.native_notifications, Icon::Bell, egui::Color32::from_rgb(96, 165, 250), "Thông báo OS") {
                            prefs_dirty = true;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if !self.notifications.is_empty() && ui.small_button("Xóa hết").clicked() {
                                clear_all = true;
                            }
                        });
                    });
                    ui.separator();
                    if self.notifications.is_empty() {
                        ui.label(
                            egui::RichText::new("Chưa có thông báo nào từ OmniAgent.")
                                .size(12.0)
                                .color(egui::Color32::from_rgb(148, 163, 184)),
                        );
                    } else {
                        egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                            for n in &mut self.notifications {
                                render_notif_card(
                                    ui,
                                    n,
                                    false,
                                    &mut copy_otp_val,
                                    &mut open_notif,
                                    &mut dismiss_key,
                                    &mut reply_submit,
                                );
                                ui.add_space(6.0);
                            }
                        });
                    }
                });
            self.show_notif_hub = open_win;
            if prefs_dirty {
                self.store.save_prefs(&self.prefs);
            }
            if clear_all {
                self.notifications.clear();
            }
            if let Some(otp) = copy_otp_val {
                self.last_synced_clip = otp.clone();
                if let Some(cb) = &mut self.clipboard {
                    let _ = cb.set_text(otp.clone());
                }
                self.set_toast(format!("Đã copy OTP: {otp}"));
            }
            if let Some((key, txt)) = reply_submit {
                self.send_reply_for_notif(&key, &txt);
            }
            if let Some(key) = dismiss_key {
                self.dismiss_mirrored_notif(&key);
            }
            if let Some(payload) = open_notif {
                self.open_app_from_notif(payload, ctx);
            }
        }

        // Floating Notification Toast Banners (top-right, max 2 active)
        let has_banner = self.notifications.iter().any(|n| {
            !n.banner_dismissed
                && (n.reply_open || n.received_at.elapsed() < Duration::from_secs(12))
        });
        if has_banner {
            let mut copy_otp_val: Option<String> = None;
            let mut open_notif: Option<NotificationPayload> = None;
            let mut dismiss_key: Option<String> = None;
            let mut reply_submit: Option<(String, String)> = None;
            let y_off = if self.active.is_some() { 58.0 } else { 12.0 };
            egui::Area::new(egui::Id::new("notif_floating_banners"))
                .order(egui::Order::Foreground)
                .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-12.0, y_off))
                .show(ctx, |ui| {
                    ui.set_max_width(330.0);
                    let mut shown = 0usize;
                    for n in &mut self.notifications {
                        if n.banner_dismissed
                            || (!n.reply_open && n.received_at.elapsed() >= Duration::from_secs(12))
                        {
                            continue;
                        }
                        render_notif_card(
                            ui,
                            n,
                            true,
                            &mut copy_otp_val,
                            &mut open_notif,
                            &mut dismiss_key,
                            &mut reply_submit,
                        );
                        ui.add_space(6.0);
                        shown += 1;
                        if shown >= 2 {
                            break;
                        }
                    }
                });
            if let Some(otp) = copy_otp_val {
                self.last_synced_clip = otp.clone();
                if let Some(cb) = &mut self.clipboard {
                    let _ = cb.set_text(otp.clone());
                }
                self.set_toast(format!("Đã copy OTP: {otp}"));
            }
            if let Some((key, txt)) = reply_submit {
                self.send_reply_for_notif(&key, &txt);
            }
            if let Some(key) = dismiss_key {
                self.dismiss_mirrored_notif(&key);
            }
            if let Some(payload) = open_notif {
                self.open_app_from_notif(payload, ctx);
            }
        }

        // Recent OmniDrop Floating Card while mirroring
        if self.active.is_some() {
            if let Some(card) = self.omnidrop_cards.front_mut() {
                if card.received_at.elapsed() < Duration::from_secs(10) {
                    let mut close_card = false;
                    let mut copied_url = false;
                    egui::Area::new(egui::Id::new("omnidrop_mirror_card"))
                        .order(egui::Order::Foreground)
                        .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-12.0, -56.0))
                        .show(ctx, |ui| {
                            ui.set_max_width(320.0);
                            egui::Frame::none()
                                .fill(egui::Color32::from_rgba_unmultiplied(18, 25, 39, 240))
                                .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(56, 189, 248)))
                                .rounding(12.0)
                                .inner_margin(10.0)
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        match &card.kind {
                                            OmniDropKind::File { thumb: Some(tex), .. }
                                            | OmniDropKind::ImageClip { thumb: Some(tex), .. } => {
                                                ui.image((tex.id(), egui::vec2(38.0, 38.0)));
                                            }
                                            _ => {}
                                        }
                                        ui.vertical(|ui| {
                                            match &mut card.kind {
                                                OmniDropKind::File { path, .. } => {
                                                    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("file");
                                                    icons::icon_label(ui, Icon::Download, egui::Color32::from_rgb(56, 189, 248), egui::RichText::new(name).strong().size(12.0));
                                                    ui.horizontal(|ui| {
                                                        if ui.small_button("Mở ngay").clicked() {
                                                            notifications::open_file(path);
                                                        }
                                                        if ui.small_button("Mở thư mục").clicked() {
                                                            notifications::reveal_in_file_manager(path);
                                                        }
                                                    });
                                                }
                                                OmniDropKind::ImageClip { width, height, png_bytes, saved_path, .. } => {
                                                    icons::icon_label(ui, Icon::Image, egui::Color32::from_rgb(192, 132, 252), egui::RichText::new(format!("Ảnh Clip ({width}×{height})")).strong().size(12.0));
                                                    ui.horizontal(|ui| {
                                                        if ui.small_button("Mở ngay").clicked() {
                                                            if let Some(p) = save_clip_image_if_needed(saved_path, png_bytes) {
                                                                notifications::open_file(&p);
                                                            }
                                                        }
                                                        if ui.small_button("Mở thư mục").clicked() {
                                                            if let Some(p) = save_clip_image_if_needed(saved_path, png_bytes) {
                                                                notifications::reveal_in_file_manager(&p);
                                                            }
                                                        }
                                                    });
                                                }
                                                OmniDropKind::Url { url, title } => {
                                                    let ttl = if title.is_empty() { "Liên kết OmniDrop" } else { title.as_str() };
                                                    icons::icon_label(ui, Icon::Link, egui::Color32::from_rgb(56, 189, 248), egui::RichText::new(ttl).strong().size(12.0));
                                                    ui.horizontal(|ui| {
                                                        if ui.small_button("Mở liên kết").clicked() {
                                                            notifications::open_url(url);
                                                        }
                                                        if icons::icon_small_button(ui, Icon::Clipboard, egui::Color32::from_rgb(96, 165, 250), "Copy").clicked() {
                                                            copied_url = true;
                                                        }
                                                    });
                                                }
                                            }
                                        });
                                        if icons::icon_only_button(ui, Icon::X, egui::Color32::from_rgb(148, 163, 184), 20.0, false, "Đóng").clicked() {
                                            close_card = true;
                                        }
                                    });
                                });
                        });
                    if copied_url {
                        if let Some(OmniDropCard { kind: OmniDropKind::Url { url, .. }, .. }) = self.omnidrop_cards.front() {
                            let u = url.clone();
                            self.last_synced_clip = u.clone();
                            if let Some(cb) = &mut self.clipboard {
                                let _ = cb.set_text(u);
                            }
                            self.set_toast("Đã copy URL");
                        }
                    }
                    if close_card {
                        self.omnidrop_cards.pop_front();
                    }
                }
            }
        }

        if let Some((msg, at)) = &self.toast {
            if at.elapsed() < Duration::from_secs(4) {
                let y_off = if self.active.is_some() { -60.0 } else { -18.0 };
                egui::Area::new(egui::Id::new("toast_overlay"))
                    .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, y_off))
                    .show(ctx, |ui| {
                        egui::Frame::none()
                            .fill(egui::Color32::from_rgba_unmultiplied(15, 23, 42, 230))
                            .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(56, 189, 248)))
                            .rounding(10.0)
                            .inner_margin(egui::Margin::symmetric(14.0, 8.0))
                            .show(ui, |ui| {
                                ui.label(egui::RichText::new(msg).color(egui::Color32::WHITE).size(12.5));
                            });
                    });
            } else {
                self.toast = None;
            }
        }
    }
}

impl eframe::App for PixelMirrorApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_events(ctx);
        if self.active.is_none() {
            if let Some(target) = self.pending_auto_connect.take() {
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
        }
        if self.active.is_some() {
            self.render_mirror(ctx);
        } else {
            self.render_dashboard(ctx);
        }
        self.render_modals_and_toast(ctx);
        ctx.request_repaint_after(Duration::from_millis(250));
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

fn normalized_multicast_endpoint(prefs: &StreamPrefs) -> (String, u16, u16) {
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

fn save_clip_image_if_needed(saved_path: &mut Option<PathBuf>, png_bytes: &[u8]) -> Option<PathBuf> {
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

fn render_notif_card(
    ui: &mut egui::Ui,
    n: &mut MirroredNotif,
    is_banner: bool,
    copy_otp_val: &mut Option<String>,
    open_notif: &mut Option<NotificationPayload>,
    dismiss_key: &mut Option<String>,
    reply_submit: &mut Option<(String, String)>,
) {
    let dev = if n.payload.from_name.is_empty() {
        n.payload.from_ip.as_str()
    } else {
        n.payload.from_name.as_str()
    };
    let app = if n.payload.app_name.is_empty() {
        n.payload.pkg.as_str()
    } else {
        n.payload.app_name.as_str()
    };
    egui::Frame::none()
        .fill(egui::Color32::from_rgba_unmultiplied(20, 27, 42, 242))
        .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(56, 189, 248).linear_multiply(0.55)))
        .rounding(12.0)
        .inner_margin(10.0)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                if let Some(tex) = &n.icon_tex {
                    ui.image((tex.id(), egui::vec2(30.0, 30.0)));
                } else {
                    icons::allocate_icon(ui, Icon::Bell, 20.0, egui::Color32::from_rgb(96, 165, 250));
                }
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(format!("[{dev}] {app}"))
                                .size(11.0)
                                .color(egui::Color32::from_rgb(125, 211, 252)),
                        );
                        if !n.payload.sub_text.is_empty() {
                            ui.label(
                                egui::RichText::new(&n.payload.sub_text)
                                    .size(10.5)
                                    .color(egui::Color32::from_rgb(148, 163, 184)),
                            );
                        }
                    });
                    if !n.payload.title.is_empty() {
                        ui.label(egui::RichText::new(&n.payload.title).strong().size(12.5));
                    }
                    if !n.payload.text.is_empty() {
                        ui.label(
                            egui::RichText::new(&n.payload.text)
                                .size(11.5)
                                .color(egui::Color32::from_rgb(203, 213, 225)),
                        );
                    }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                    if icons::icon_only_button(ui, Icon::X, egui::Color32::from_rgb(148, 163, 184), 20.0, false, "Đóng thông báo 2 chiều").clicked() {
                        if n.payload.notif_key.is_empty() {
                            n.banner_dismissed = true;
                        } else {
                            *dismiss_key = Some(n.payload.notif_key.clone());
                        }
                    }
                    if is_banner && ui.small_button("Ẩn").on_hover_text("Ẩn banner (giữ trong Hub)").clicked() {
                        n.banner_dismissed = true;
                    }
                });
            });

            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                if !n.payload.otp.is_empty()
                    && icons::icon_small_button(
                        ui,
                        Icon::Clipboard,
                        egui::Color32::from_rgb(251, 191, 36),
                        &format!("Copy OTP: {}", n.payload.otp),
                    )
                    .clicked()
                {
                    *copy_otp_val = Some(n.payload.otp.clone());
                }
                if !n.payload.pkg.is_empty() && icons::icon_small_button(ui, Icon::Smartphone, egui::Color32::from_rgb(52, 211, 153), "Mở App").clicked() {
                    *open_notif = Some(n.payload.clone());
                }
                if n.payload.can_reply && icons::icon_small_button(ui, Icon::MessageSquare, egui::Color32::from_rgb(96, 165, 250), "Trả lời").clicked() {
                    n.reply_open = !n.reply_open;
                }
            });

            if n.reply_open && n.payload.can_reply {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut n.reply_draft)
                            .hint_text("Nhập trả lời nhanh...")
                            .desired_width(210.0),
                    );
                    let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if (ui.small_button("Gửi").clicked() || enter) && !n.reply_draft.trim().is_empty() {
                        *reply_submit = Some((n.payload.notif_key.clone(), n.reply_draft.clone()));
                        n.reply_draft.clear();
                        n.reply_open = false;
                    }
                });
            }
        });
}

fn draw_dashboard_pill(
    ui: &mut egui::Ui,
    dot_color: Option<egui::Color32>,
    text: &str,
    text_color: egui::Color32,
    bg_color: egui::Color32,
) {
    let galley = ui.painter().layout_no_wrap(
        text.to_string(),
        egui::FontId::proportional(10.5),
        text_color,
    );
    let pad_x = 7.0_f32;
    let dot_w = if dot_color.is_some() { 10.0 } else { 0.0 };
    let w = pad_x * 2.0 + dot_w + galley.size().x;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 18.0), egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter().rect_filled(rect, 9.0, bg_color);
        let mut x = rect.min.x + pad_x;
        if let Some(dc) = dot_color {
            ui.painter().circle_filled(egui::pos2(x + 3.0, rect.center().y), 3.0, dc);
            x += dot_w;
        }
        ui.painter().galley(
            egui::pos2(x, rect.center().y - galley.size().y * 0.5),
            galley,
            text_color,
        );
    }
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
}
