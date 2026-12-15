use crate::decoder::{GpuPreference, H264Decoder};
use crate::fonts::configure_vietnamese_fonts;
use crate::gpu_video::{make_video_paint_callback, GpuAdapterSummary};
use crate::EMBEDDED_SERVER_JAR;
use eframe::egui;
use pixel_core::adb::{AdbStream, AdbTcpClient, RemoteFile};
use pixel_core::adb_crypto::AdbCrypto;
use pixel_core::continuity::{ContinuityEvent, ContinuityPeer, PeerInfo, CONTINUITY_DEFAULT_PORT};
use pixel_core::control::{
    ControlClient, ControlListener, CMD_DOWN, CMD_MOVE, CMD_PINCH_DOWN, CMD_PINCH_MOVE, CMD_PINCH_UP,
    CMD_UP,
};
use pixel_core::coord::{
    compute_video_rect, map_touch_to_normalized, DEFAULT_VM_SNAP_TOLERANCE,
};
use pixel_core::discovery::{
    local_ipv4_for_target, probe_tcp_port, scan_local_subnet_5555, start_mdns_discovery,
    DeviceStore, MdnsHandle, SavedDevice, StreamPrefs,
};
use pixel_core::qr::{build_adb_qr_payload, generate_qr_matrix};
use pixel_core::video::{UdpVideoReceiver, VideoListener, VideoTelemetry};
use std::collections::VecDeque;
use std::fs::File;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

enum UiEvent {
    Status(String),
    SessionConnected {
        adb: Arc<AdbTcpClient>,
        ctrl: Arc<ControlClient>,
        model: String,
        release: String,
    },
    SessionError(String),
    Telemetry(VideoTelemetry),
    VmFiles { dir: String, files: Vec<RemoteFile> },
    VmApps(Vec<String>),
    RemoteClipboard(String),
    ContinuityPeers(Vec<PeerInfo>),
    ContinuityClipboard { from: String, text: String },
    ContinuityFileSaved { from: String, path: PathBuf, size: u64 },
    DevicesRefreshed(Vec<SavedDevice>, String),
}

struct ActiveMirror {
    device: SavedDevice,
    status: String,
    connected: bool,
    adb: Option<Arc<AdbTcpClient>>,
    ctrl: Option<Arc<ControlClient>>,
    video_rx: Option<UdpVideoReceiver>,
    shell_stream: Option<Arc<AdbStream>>,
    decoder: Arc<H264Decoder>,
    video_w: i32,
    video_h: i32,
    telemetry: VideoTelemetry,
    pixel_screen_on: bool,
    sidebar_open: bool,
    current_dir: String,
    remote_files: Vec<RemoteFile>,
    vm_apps: Vec<String>,
    pointer_down: bool,
    pinch_active: bool,
    last_pinch_dist: f32,
    last_keepalive: Instant,
    last_sent_vm_dims: (i32, i32),
    last_resize_check: Instant,
}

impl Drop for ActiveMirror {
    fn drop(&mut self) {
        if let Some(cc) = self.ctrl.take() {
            cc.send_stop_and_close();
        }
        if let Some(rx) = self.video_rx.take() {
            rx.stop();
        }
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
    local_ip: String,
    continuity: Option<Arc<ContinuityPeer>>,
    continuity_peers: Vec<PeerInfo>,
    _mdns: Option<MdnsHandle>,

    events: Arc<Mutex<VecDeque<UiEvent>>>,
    ctx_ref: Option<egui::Context>,

    clipboard: Option<arboard::Clipboard>,
    last_synced_clip: String,
    last_clip_poll: Instant,
    last_device_probe: Instant,
    scanning: Arc<AtomicBool>,

    active: Option<ActiveMirror>,
    toast: Option<(String, Instant)>,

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
}

impl PixelMirrorApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        configure_vietnamese_fonts(&cc.egui_ctx);
        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = egui::Color32::from_rgb(15, 17, 23);
        visuals.window_fill = egui::Color32::from_rgb(24, 29, 41);
        cc.egui_ctx.set_visuals(visuals);

        let store = DeviceStore::open_default();
        let prefs = store.load_prefs();
        let mut devices = store.load_devices();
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
            let st = DeviceStore::open_default();
            let friendly = if !name.is_empty() && !name.starts_with("adb-") {
                name.as_str()
            } else {
                ""
            };
            if port == 5555 || probe_tcp_port(&ip, 5555, 700) {
                st.upsert_device(friendly, &ip, 5555, "");
                let devs = st.load_devices();
                let lip = local_ipv4_for_target(&ip);
                mdns_events.lock().unwrap().push_back(UiEvent::DevicesRefreshed(devs, lip));
                mdns_ctx.request_repaint();
            }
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

        let app = Self {
            store,
            prefs,
            devices,
            local_ip,
            continuity,
            continuity_peers: Vec::new(),
            _mdns: mdns,
            events,
            ctx_ref: Some(cc.egui_ctx.clone()),
            clipboard,
            last_synced_clip: String::new(),
            last_clip_poll: Instant::now(),
            last_device_probe: Instant::now(),
            scanning: Arc::new(AtomicBool::new(false)),
            active: None,
            toast: None,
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
        };
        app.trigger_device_probe(false);
        app
    }

    fn set_toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
    }

    fn push_event(&self, ev: UiEvent) {
        self.events.lock().unwrap().push_back(ev);
        if let Some(ctx) = &self.ctx_ref {
            ctx.request_repaint();
        }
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
            let sample = devs.first().map(|d| d.ip.clone()).unwrap_or_default();
            let lip = local_ipv4_for_target(&sample);

            if scan_subnet && lip != "0.0.0.0" {
                let hits = scan_local_subnet_5555(&lip);
                for ip in hits {
                    store.upsert_device("", &ip, 5555, "");
                }
                devs = store.load_devices();
            }
            for d in &mut devs {
                d.online = probe_tcp_port(&d.ip, d.port, 1000);
            }
            scanning.store(false, Ordering::SeqCst);
            events.lock().unwrap().push_back(UiEvent::DevicesRefreshed(devs, lip));
            if let Some(c) = ctx {
                c.request_repaint();
            }
        });
    }

    fn start_mirror_session(&mut self, dev: SavedDevice, ctx: &egui::Context) {
        let gpu_pref = GpuPreference::from_str_pref(&self.prefs.gpu_preference);
        let decoder = match H264Decoder::new(gpu_pref) {
            Ok(d) => Arc::new(d),
            Err(e) => {
                self.set_toast(format!("Lỗi khởi tạo bộ giải mã H.264: {e}"));
                return;
            }
        };

        let events = Arc::clone(&self.events);
        let ctx_c = ctx.clone();

        struct VL {
            dec: Arc<H264Decoder>,
            events: Arc<Mutex<VecDeque<UiEvent>>>,
            ctx: egui::Context,
            ctrl_slot: Mutex<Option<Arc<ControlClient>>>,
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
        }

        let vl = Arc::new(VL {
            dec: Arc::clone(&decoder),
            events: Arc::clone(&events),
            ctx: ctx_c.clone(),
            ctrl_slot: Mutex::new(None),
        });

        let mut video_rx = match UdpVideoReceiver::bind(vl.clone()) {
            Ok(rx) => rx,
            Err(e) => {
                self.set_toast(format!("Không mở được UDP port: {e}"));
                return;
            }
        };
        let udp_port = video_rx.local_port;
        video_rx.start();

        let ip = dev.ip.clone();
        let port = dev.port;
        let max_size = self.prefs.max_size;
        let bitrate = self.prefs.bitrate_bps;
        let turn_off = self.prefs.turn_screen_off;
        let fit_vm = self.prefs.fit_vm_display;
        let screen_rect = ctx.screen_rect();
        let init_w = ((screen_rect.width() * ctx.pixels_per_point()).round() as i32).clamp(480, 2560) & !1;
        let init_h = ((screen_rect.height() * ctx.pixels_per_point()).round() as i32).clamp(480, 2560) & !1;

        self.active = Some(ActiveMirror {
            device: dev.clone(),
            status: format!("Đang kết nối ADB tới {}:{}...", dev.ip, dev.port),
            connected: false,
            adb: None,
            ctrl: None,
            video_rx: Some(video_rx),
            shell_stream: None,
            decoder,
            video_w: 928,
            video_h: 1920,
            telemetry: VideoTelemetry::default(),
            pixel_screen_on: !turn_off,
            sidebar_open: false,
            current_dir: "/sdcard/Download".into(),
            remote_files: Vec::new(),
            vm_apps: Vec::new(),
            pointer_down: false,
            pinch_active: false,
            last_pinch_dist: 100.0,
            last_keepalive: Instant::now(),
            last_sent_vm_dims: (0, 0),
            last_resize_check: Instant::now(),
        });

        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(540.0, 860.0)));

        std::thread::spawn(move || {
            let emit_status = |msg: String| {
                events.lock().unwrap().push_back(UiEvent::Status(msg));
                ctx_c.request_repaint();
            };

            let (crypto, _) = match AdbCrypto::load_default_or_create() {
                Ok(v) => v,
                Err(e) => {
                    events.lock().unwrap().push_back(UiEvent::SessionError(e));
                    ctx_c.request_repaint();
                    return;
                }
            };

            emit_status(format!("Đang xác thực ADB tới {ip}:{port}..."));
            let adb = match AdbTcpClient::connect(&ip, port, &crypto, Duration::from_secs(45), Some(&|| {
                emit_status("Đang chờ xác nhận RSA trên điện thoại (bấm Luôn cho phép)...".into());
            })) {
                Ok(c) => Arc::new(c),
                Err(e) => {
                    events.lock().unwrap().push_back(UiEvent::SessionError(e));
                    ctx_c.request_repaint();
                    return;
                }
            };

            let model = adb.exec_shell("getprop ro.product.model", Duration::from_secs(2)).unwrap_or_default().trim().to_string();
            let release = adb.exec_shell("getprop ro.build.version.release", Duration::from_secs(2)).unwrap_or_default().trim().to_string();
            DeviceStore::open_default().upsert_device(&model, &ip, port, &release);

            emit_status("Đang nạp engine LMAX v3.9...".into());
            let _ = adb.exec_shell("pkill -f local.mike.udpmirror.Server || true", Duration::from_secs(2));
            if let Err(e) = adb.push_file_sync(EMBEDDED_SERVER_JAR, "/data/local/tmp/udp-mirror-server.jar", 0o644) {
                events.lock().unwrap().push_back(UiEvent::SessionError(format!("Push server.jar lỗi: {e}")));
                ctx_c.request_repaint();
                return;
            }
            let _ = adb.exec_shell("input keyevent KEYCODE_WAKEUP", Duration::from_secs(2));

            let local_ip = local_ipv4_for_target(&ip);
            let sock_name = format!("udpmirror_{}", std::process::id());
            let mut cmd = format!(
                "shell:CLASSPATH=/data/local/tmp/udp-mirror-server.jar app_process / local.mike.udpmirror.Server {local_ip} {udp_port} localabstract:{sock_name} {max_size} {bitrate} 60 {}",
                if turn_off { "1" } else { "0" }
            );
            if fit_vm {
                cmd.push_str(&format!(" {init_w}x{init_h} 420"));
            }

            let shell = match adb.open_stream(&cmd, Duration::from_secs(5)) {
                Ok(s) => s,
                Err(e) => {
                    events.lock().unwrap().push_back(UiEvent::SessionError(format!("Mở server shell lỗi: {e}")));
                    ctx_c.request_repaint();
                    return;
                }
            };

            let ctrl_stream = match adb.open_localabstract_with_retry(&sock_name, Duration::from_secs(6)) {
                Ok(s) => s,
                Err(e) => {
                    events.lock().unwrap().push_back(UiEvent::SessionError(format!("Kết nối control localabstract lỗi: {e}")));
                    ctx_c.request_repaint();
                    return;
                }
            };

            struct CL {
                events: Arc<Mutex<VecDeque<UiEvent>>>,
                ctx: egui::Context,
            }
            impl ControlListener for CL {
                fn on_clipboard(&self, text: String) {
                    self.events.lock().unwrap().push_back(UiEvent::RemoteClipboard(text));
                    self.ctx.request_repaint();
                }
                fn on_pong(&self, seq: i32) {
                    self.events.lock().unwrap().push_back(UiEvent::Status(format!("Ping OK (seq={seq})")));
                    self.ctx.request_repaint();
                }
                fn on_disconnected(&self) {
                    self.events.lock().unwrap().push_back(UiEvent::SessionError("Kết nối điều khiển đã ngắt.".into()));
                    self.ctx.request_repaint();
                }
            }

            let ctrl = Arc::new(ControlClient::start(
                ctrl_stream,
                Some(Arc::new(CL {
                    events: Arc::clone(&events),
                    ctx: ctx_c.clone(),
                })),
            ));
            *vl.ctrl_slot.lock().unwrap() = Some(Arc::clone(&ctrl));
            if turn_off {
                ctrl.send_screen_power(false);
            }
            ctrl.send_request_idr();

            // Preload initial directory
            if let Ok(files) = adb.list_dir_sync("/sdcard/Download") {
                events.lock().unwrap().push_back(UiEvent::VmFiles {
                    dir: "/sdcard/Download".into(),
                    files,
                });
            }

            // Hold shell stream in a watcher thread so closing works cleanly
            std::thread::spawn(move || {
                let mut buf = [0u8; 1024];
                while let Ok(n) = shell.read_bytes(&mut buf) {
                    if n == 0 {
                        break;
                    }
                }
            });

            events.lock().unwrap().push_back(UiEvent::SessionConnected {
                adb,
                ctrl,
                model,
                release,
            });
            ctx_c.request_repaint();
        });
    }

    fn drain_events(&mut self, _ctx: &egui::Context) {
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
                UiEvent::SessionConnected { adb, ctrl, model, release } => {
                    if let Some(m) = &mut self.active {
                        m.adb = Some(adb);
                        m.ctrl = Some(ctrl);
                        m.connected = true;
                        if !model.is_empty() {
                            m.device.name = model;
                        }
                        if !release.is_empty() {
                            m.device.android_version = format!("Android {release}");
                        }
                        m.status = "Đang trình chiếu".into();
                    }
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
                        self.set_toast("📋 Đã đồng bộ clipboard từ VM");
                    }
                }
                UiEvent::ContinuityPeers(list) => {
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
                        self.set_toast(format!("📋 Nhận clipboard từ {from}"));
                    }
                }
                UiEvent::ContinuityFileSaved { from, path, size } => {
                    let kb = (size / 1024).max(1);
                    self.set_toast(format!(
                        "📥 Nhận {} ({kb} KB) từ {from} -> {}",
                        path.file_name().and_then(|s| s.to_str()).unwrap_or("file"),
                        path.display()
                    ));
                }
                UiEvent::DevicesRefreshed(devs, lip) => {
                    self.devices = devs;
                    self.local_ip = lip;
                }
            }
        }

        // Poll desktop clipboard every 400ms for 2-way Universal Clipboard
        if self.prefs.auto_sync_clipboard && self.last_clip_poll.elapsed() >= Duration::from_millis(400) {
            self.last_clip_poll = Instant::now();
            if let Some(cb) = &mut self.clipboard {
                if let Ok(txt) = cb.get_text() {
                    if !txt.is_empty() && txt != self.last_synced_clip {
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
                }
            }
        }

        // Sync latest decoded video dimensions and send keepalive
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
        }
    }

    fn fetch_dir_async(&self, adb: Arc<AdbTcpClient>, dir: String) {
        let events = Arc::clone(&self.events);
        let ctx = self.ctx_ref.clone();
        std::thread::spawn(move || {
            match adb.list_dir_sync(&dir) {
                Ok(files) => events.lock().unwrap().push_back(UiEvent::VmFiles { dir, files }),
                Err(e) => events.lock().unwrap().push_back(UiEvent::Status(format!("Lỗi đọc {dir}: {e}"))),
            }
            if let Some(c) = ctx {
                c.request_repaint();
            }
        });
    }

    fn pull_file_async(&self, adb: Arc<AdbTcpClient>, remote_path: String, filename: String) {
        let events = Arc::clone(&self.events);
        let ctx = self.ctx_ref.clone();
        std::thread::spawn(move || {
            let dl_dir = ContinuityPeer::default_download_dir();
            let _ = std::fs::create_dir_all(&dl_dir);
            let dst = dl_dir.join(pixel_core::continuity::sanitize_filename(&filename));
            match File::create(&dst) {
                Ok(mut f) => match adb.pull_file_sync_to(&remote_path, &mut f) {
                    Ok(()) => events.lock().unwrap().push_back(UiEvent::Status(format!("✓ Đã tải về {}", dst.display()))),
                    Err(e) => events.lock().unwrap().push_back(UiEvent::Status(format!("Lỗi tải {filename}: {e}"))),
                },
                Err(e) => events.lock().unwrap().push_back(UiEvent::Status(format!("Lỗi tạo tệp: {e}"))),
            }
            if let Some(c) = ctx {
                c.request_repaint();
            }
        });
    }

    fn push_or_install_path_async(&self, adb: Arc<AdbTcpClient>, path: PathBuf, target_dir: String) {
        let events = Arc::clone(&self.events);
        let ctx = self.ctx_ref.clone();
        std::thread::spawn(move || {
            let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("upload.bin").to_string();
            match std::fs::read(&path) {
                Ok(bytes) => {
                    if name.to_lowercase().ends_with(".apk") {
                        events.lock().unwrap().push_back(UiEvent::Status(format!("Đang cài {name} lên VM...")));
                        match adb.install_apk(&bytes) {
                            Ok(out) => events.lock().unwrap().push_back(UiEvent::Status(format!("Cài APK {name}: {}", out.trim()))),
                            Err(e) => events.lock().unwrap().push_back(UiEvent::Status(format!("Lỗi cài APK: {e}"))),
                        }
                    } else {
                        let safe = pixel_core::continuity::sanitize_filename(&name);
                        let remote = if target_dir.ends_with('/') {
                            format!("{target_dir}{safe}")
                        } else {
                            format!("{target_dir}/{safe}")
                        };
                        match adb.push_file_sync(&bytes, &remote, 0o644) {
                            Ok(()) => events.lock().unwrap().push_back(UiEvent::Status(format!("✓ Đã đẩy {safe} -> {remote}"))),
                            Err(e) => events.lock().unwrap().push_back(UiEvent::Status(format!("Lỗi đẩy {safe}: {e}"))),
                        }
                    }
                }
                Err(e) => events.lock().unwrap().push_back(UiEvent::Status(format!("Lỗi đọc file: {e}"))),
            }
            if let Some(c) = ctx {
                c.request_repaint();
            }
        });
    }

    fn capture_screenshot_async(&self, adb: Arc<AdbTcpClient>) {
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
                        events.lock().unwrap().push_back(UiEvent::Status(format!("📸 Đã lưu ảnh VM: {}", out.display())));
                    }
                }
                Err(e) => {
                    events.lock().unwrap().push_back(UiEvent::Status(format!("Lỗi chụp ảnh: {e}")));
                }
            }
            if let Some(c) = ctx {
                c.request_repaint();
            }
        });
    }

    fn load_apps_async(&self, adb: Arc<AdbTcpClient>) {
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

        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.add_space(6.0);
                // Header
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            egui::RichText::new("Pixel Mirror + Continuity")
                                .size(21.0)
                                .strong()
                                .color(egui::Color32::from_rgb(248, 250, 252)),
                        );
                        let online_n = self.devices.iter().filter(|d| d.online).count();
                        let off_n = self.devices.len().saturating_sub(online_n);
                        ui.label(
                            egui::RichText::new(format!("{online_n} Online • {off_n} Offline • LAN: {}", self.local_ip))
                                .size(12.5)
                                .color(egui::Color32::from_rgb(148, 163, 184)),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let scanning = self.scanning.load(Ordering::Relaxed);
                        if ui
                            .add_enabled(
                                !scanning,
                                egui::Button::new(if scanning { "Đang quét..." } else { "↻ Quét Wi-Fi" }),
                            )
                            .clicked()
                        {
                            self.trigger_device_probe(true);
                        }
                        if ui.button("+ Ghép QR").clicked() {
                            let sid = format!("studio-pm-{}", std::process::id() % 10000);
                            let pass = format!("{:06}", (std::process::id() * 7919) % 1_000_000);
                            self.qr_payload = build_adb_qr_payload(&sid, &pass);
                            self.qr_matrix = generate_qr_matrix(&self.qr_payload).unwrap_or_default();
                            self.show_qr_modal = true;
                        }
                        if ui.button("+ Thêm IP").clicked() {
                            self.show_add_dialog = true;
                        }
                    });
                });

                ui.add_space(8.0);
                egui::Frame::none()
                    .fill(egui::Color32::from_rgba_unmultiplied(59, 130, 246, 30))
                    .stroke(egui::Stroke::new(1.0, egui::Color32::from_rgba_unmultiplied(59, 130, 246, 80)))
                    .rounding(8.0)
                    .inner_margin(8.0)
                    .show(ui, |ui| {
                        ui.label(
                            egui::RichText::new(format!(
                                "⚡ Rust HW Multi-GPU ({}) — Zero ADB/scrcpy • macOS • Linux • Windows",
                                self.active_gpu_label
                            ))
                            .size(12.0)
                            .color(egui::Color32::from_rgb(191, 219, 254)),
                        );
                    });

                ui.add_space(10.0);

                // Device list
                let mut launch_dev: Option<SavedDevice> = None;
                let mut delete_id: Option<String> = None;
                for d in &self.devices {
                    egui::Frame::none()
                        .fill(egui::Color32::from_rgb(26, 30, 41))
                        .stroke(egui::Stroke::new(1.0, egui::Color32::from_white_alpha(28)))
                        .rounding(12.0)
                        .inner_margin(12.0)
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(egui::RichText::new(&d.name).size(16.0).strong());
                                        if d.online {
                                            ui.label(egui::RichText::new("● Online").size(12.0).color(egui::Color32::from_rgb(34, 197, 94)));
                                        } else {
                                            ui.label(egui::RichText::new("● Offline").size(12.0).color(egui::Color32::from_rgb(100, 116, 139)));
                                        }
                                        ui.label(egui::RichText::new("[Wi-Fi]").size(11.0).color(egui::Color32::from_rgb(148, 163, 184)));
                                    });
                                    let meta = if d.android_version.is_empty() {
                                        format!("{}:{}", d.ip, d.port)
                                    } else {
                                        format!("{} • {}", d.android_version, d.ip)
                                    };
                                    ui.label(egui::RichText::new(meta).size(12.5).color(egui::Color32::from_rgb(148, 163, 184)));
                                });

                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if ui.button("🗑").on_hover_text("Xóa khỏi danh sách").clicked() {
                                        delete_id = Some(d.id.clone());
                                    }
                                    if ui.button("Mở máy ảo").clicked() {
                                        launch_dev = Some(d.clone());
                                    }
                                    if ui.button("Reset màn").clicked() {
                                        let ip = d.ip.clone();
                                        let port = d.port;
                                        let ev = Arc::clone(&self.events);
                                        std::thread::spawn(move || {
                                            if let Ok((c, _)) = AdbCrypto::load_default_or_create() {
                                                if let Ok(adb) = AdbTcpClient::connect(&ip, port, &c, Duration::from_secs(10), None) {
                                                    let _ = adb.reset_display();
                                                    ev.lock().unwrap().push_back(UiEvent::Status("✓ Đã reset độ phân giải Pixel gốc".into()));
                                                }
                                            }
                                        });
                                    }
                                });
                            });
                        });
                    ui.add_space(8.0);
                }

                if let Some(id) = delete_id {
                    self.store.remove_device(&id);
                    self.devices = self.store.load_devices();
                }
                if let Some(d) = launch_dev {
                    self.start_mirror_session(d, ctx);
                }

                // Continuity peers card
                egui::Frame::none()
                    .fill(egui::Color32::from_rgb(20, 24, 34))
                    .stroke(egui::Stroke::new(1.0, egui::Color32::from_white_alpha(26)))
                    .rounding(12.0)
                    .inner_margin(12.0)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new("Continuity Peers (AirDrop / Universal Clipboard)").size(14.0).strong());
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.button("↻ Dò peer").clicked() {
                                    if let Some(cp) = &self.continuity {
                                        cp.announce_now();
                                        self.set_toast("Đã phát tín hiệu Continuity trên LAN");
                                    }
                                }
                                if ui.button("+ Nhập IP").clicked() {
                                    self.show_peer_ip_modal = true;
                                }
                            });
                        });
                        ui.label(
                            egui::RichText::new(format!("Thư mục nhận: {}", ContinuityPeer::default_download_dir().display()))
                                .size(11.5)
                                .color(egui::Color32::from_rgb(148, 163, 184)),
                        );
                        ui.add_space(6.0);
                        if self.continuity_peers.is_empty() {
                            ui.label(
                                egui::RichText::new("Chưa phát hiện máy khác. Mở Pixel Mirror v3.0 trên Pixel Fold hoặc máy Linux/Windows/Mac cùng Wi-Fi.")
                                    .size(12.0)
                                    .color(egui::Color32::from_rgb(148, 163, 184)),
                            );
                        } else {
                            let peers = self.continuity_peers.clone();
                            for p in peers {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new(format!("● {} [{} • {}]", p.name, p.os.to_uppercase(), p.ip))
                                            .size(13.0)
                                            .color(egui::Color32::from_rgb(134, 239, 172)),
                                    );
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        if ui.button("📋 Clip").clicked() {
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
                                                                Ok(()) => ev.lock().unwrap().push_back(UiEvent::Status(format!("✓ Đã gửi clipboard -> {pname}"))),
                                                                Err(e) => ev.lock().unwrap().push_back(UiEvent::Status(format!("Lỗi clip: {e}"))),
                                                            }
                                                        });
                                                    }
                                                }
                                            }
                                        }
                                        if ui.button("📁 Gửi tệp").clicked() {
                                            if let Some(file) = rfd::FileDialog::new().pick_file() {
                                                if let Some(cp) = &self.continuity {
                                                    let cp = Arc::clone(cp);
                                                    let ip = p.ip.clone();
                                                    let port = p.tcp_port;
                                                    let pname = p.name.clone();
                                                    let ev = Arc::clone(&self.events);
                                                    std::thread::spawn(move || {
                                                        match cp.send_file_path(&ip, port, &file) {
                                                            Ok(()) => ev.lock().unwrap().push_back(UiEvent::Status(format!("✓ Đã gửi tệp -> {pname}"))),
                                                            Err(e) => ev.lock().unwrap().push_back(UiEvent::Status(format!("Lỗi gửi tệp: {e}"))),
                                                        }
                                                    });
                                                }
                                            }
                                        }
                                    });
                                });
                            }
                        }
                    });

                ui.add_space(10.0);

                // Preferences card
                egui::Frame::none()
                    .fill(egui::Color32::from_rgb(20, 24, 34))
                    .stroke(egui::Stroke::new(1.0, egui::Color32::from_white_alpha(26)))
                    .rounding(12.0)
                    .inner_margin(12.0)
                    .show(ui, |ui| {
                        let mut changed = false;
                        changed |= ui.checkbox(&mut self.prefs.turn_screen_off, "Tắt màn hình vật lý Pixel 3 XL khi mở").changed();
                        changed |= ui.checkbox(&mut self.prefs.auto_sync_clipboard, "Đồng bộ Clipboard tự động 2 chiều (Universal Clipboard)").changed();
                        changed |= ui.checkbox(&mut self.prefs.fit_vm_display, "Khớp độ phân giải máy ảo theo cửa sổ desktop").changed();
                        ui.add_space(4.0);
                        let q_label = if self.prefs.max_size >= 1920 {
                            "Chất lượng: 1920p • 5 Mbps (Chạm đổi 1440p)"
                        } else {
                            "Chất lượng: 1440p • 4 Mbps (Chạm đổi 1920p)"
                        };
                        if ui.button(q_label).clicked() {
                            if self.prefs.max_size >= 1920 {
                                self.prefs.max_size = 1440;
                                self.prefs.bitrate_bps = 4_000_000;
                            } else {
                                self.prefs.max_size = 1920;
                                self.prefs.bitrate_bps = 5_000_000;
                            }
                            changed = true;
                        }
                        ui.add_space(6.0);
                        ui.label(egui::RichText::new("Tăng tốc phần cứng & GPU (Onboard / Card rời):").strong().size(12.5));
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
                                    self.set_toast(format!("Đã chọn GPU: {} (khởi động lại app để đổi adapter wgpu)", pref.label_vi()));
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
                        if changed {
                            self.store.save_prefs(&self.prefs);
                        }
                    });
            });
        });
    }

    fn render_mirror(&mut self, ctx: &egui::Context) {
        let mut exit_mirror = false;
        let Some(m) = self.active.as_mut() else { return; };
        let adb_opt = m.adb.clone();
        let ctrl_opt = m.ctrl.clone();
        let current_dir = m.current_dir.clone();

        // Handle dropped files from host OS (AirDrop / Drag-and-Drop!)
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        let hovering_file = ctx.input(|i| !i.raw.hovered_files.is_empty());

        let mut action_push_pick = false;
        let mut action_screenshot = false;
        let mut action_load_apps = false;
        let mut action_reload_dir: Option<String> = None;
        let mut action_pull_file: Option<(String, String)> = None;
        let mut action_launch_pkg: Option<String> = None;
        let mut action_stop_pkg: Option<String> = None;
        let mut action_uninstall_pkg: Option<String> = None;

        egui::TopBottomPanel::top("mirror_toolbar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                if ui.button("◀ Dashboard").clicked() {
                    exit_mirror = true;
                }
                ui.label(
                    egui::RichText::new(format!(
                        "{} • {} • ⚡ {} fps • {:.1} Mbps • FEC +{} • {}×{}",
                        m.device.name,
                        if m.decoder.is_hardware_accelerated() { "HW" } else { "CPU" },
                        m.telemetry.fps,
                        m.telemetry.mbps,
                        m.telemetry.fec_recovered,
                        m.video_w,
                        m.video_h
                    ))
                    .size(12.0)
                    .color(egui::Color32::from_rgb(148, 163, 184)),
                )
                .on_hover_text(format!("{} | {}", m.decoder.backend_label(), self.active_gpu_label));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(if m.sidebar_open { "Đóng VM ▸" } else { "🔧 Quản lý VM" }).clicked() {
                        m.sidebar_open = !m.sidebar_open;
                        let delta = if m.sidebar_open { 310.0 } else { -310.0 };
                        let cur = ctx.screen_rect().size();
                        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2((cur.x + delta).max(460.0), cur.y)));
                    }
                    if ui.button("📁 Gửi/Cài").clicked() {
                        action_push_pick = true;
                    }
                    if ui.button("📸 Chụp").clicked() {
                        action_screenshot = true;
                    }
                    if ui.button(if m.pixel_screen_on { "🔆" } else { "🌙" }).on_hover_text("Tắt/Bật màn hình Pixel").clicked() {
                        m.pixel_screen_on = !m.pixel_screen_on;
                        if let Some(cc) = &m.ctrl {
                            cc.send_screen_power(m.pixel_screen_on);
                        }
                    }
                    if ui.button("⟳").on_hover_text("Xoay màn hình").clicked() {
                        if let Some(cc) = &m.ctrl {
                            cc.send_rotate();
                        }
                    }
                    if ui.button("▢").on_hover_text("Đa nhiệm").clicked() {
                        if let Some(cc) = &m.ctrl {
                            cc.send_key_tap(187);
                        }
                    }
                    if ui.button("●").on_hover_text("Home").clicked() {
                        if let Some(cc) = &m.ctrl {
                            cc.send_key_tap(3);
                        }
                    }
                    if ui.button("◀").on_hover_text("Back").clicked() {
                        if let Some(cc) = &m.ctrl {
                            cc.send_key_tap(4);
                        }
                    }
                });
            });
        });

        if m.sidebar_open {
            egui::SidePanel::right("vm_sidebar").exact_width(300.0).show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.heading("Trình quản lý VM");
                    ui.separator();

                    ui.horizontal(|ui| {
                        if ui.button("🏓 Ping").clicked() {
                            if let Some(cc) = &m.ctrl {
                                cc.send_ping();
                            }
                        }
                        if ui.button("📋 Dán Clip").clicked() {
                            if let (Some(cc), Some(cb)) = (&m.ctrl, &mut self.clipboard) {
                                if let Ok(txt) = cb.get_text() {
                                    cc.send_paste_text(&txt);
                                }
                            }
                        }
                        if ui.button("📋 Chép VM").clicked() {
                            if let Some(cc) = &m.ctrl {
                                cc.send_copy_sync();
                            }
                        }
                    });

                    ui.add_space(6.0);
                    ui.label(egui::RichText::new("Tệp 2 chiều (Kéo thả vào cửa sổ để gửi/cài)").strong());
                    ui.horizontal_wrapped(|ui| {
                        for dir in ["/sdcard/Download", "/sdcard/DCIM/Camera", "/sdcard/Pictures", "/sdcard/Documents"] {
                            if ui.selectable_label(m.current_dir == dir, dir.rsplit('/').next().unwrap_or(dir)).clicked() {
                                action_reload_dir = Some(dir.to_string());
                            }
                        }
                        if ui.button("↻").clicked() {
                            action_reload_dir = Some(m.current_dir.clone());
                        }
                    });

                    egui::Frame::none()
                        .fill(egui::Color32::from_rgb(20, 24, 34))
                        .rounding(8.0)
                        .inner_margin(6.0)
                        .show(ui, |ui| {
                            if m.remote_files.is_empty() {
                                ui.label("Thư mục trống hoặc bấm ↻ để tải");
                            } else {
                                for f in &m.remote_files {
                                    ui.horizontal(|ui| {
                                        if f.is_dir {
                                            if ui.button(format!("📁 {}", f.name)).clicked() {
                                                let next = if m.current_dir.ends_with('/') {
                                                    format!("{}{}", m.current_dir, f.name)
                                                } else {
                                                    format!("{}/{}", m.current_dir, f.name)
                                                };
                                                action_reload_dir = Some(next);
                                            }
                                        } else {
                                            ui.label(egui::RichText::new(format!("📄 {}", f.name)).size(11.5));
                                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                if ui.small_button("⬇").on_hover_text("Tải về Downloads/PixelDrop").clicked() {
                                                    let full = if m.current_dir.ends_with('/') {
                                                        format!("{}{}", m.current_dir, f.name)
                                                    } else {
                                                        format!("{}/{}", m.current_dir, f.name)
                                                    };
                                                    action_pull_file = Some((full, f.name.clone()));
                                                }
                                            });
                                        }
                                    });
                                }
                            }
                        });

                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("Ứng dụng VM").strong());
                        if ui.button("↻ Tải App").clicked() {
                            action_load_apps = true;
                        }
                    });
                    for pkg in &m.vm_apps {
                        ui.horizontal(|ui| {
                            let short = pkg.rsplit('.').next().unwrap_or(pkg);
                            ui.label(egui::RichText::new(short).size(11.5)).on_hover_text(pkg);
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.small_button("🗑").clicked() {
                                    action_uninstall_pkg = Some(pkg.clone());
                                }
                                if ui.small_button("⏹").clicked() {
                                    action_stop_pkg = Some(pkg.clone());
                                }
                                if ui.small_button("▶").clicked() {
                                    action_launch_pkg = Some(pkg.clone());
                                }
                            });
                        });
                    }
                });
            });
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(egui::Color32::BLACK))
            .show(ctx, |ui| {
                let avail = ui.available_rect_before_wrap();
                let aspect = (m.video_w.max(1) as f32) / (m.video_h.max(1) as f32);
                let tol = if self.prefs.fit_vm_display { DEFAULT_VM_SNAP_TOLERANCE } else { 0.0 };
                let vr = compute_video_rect(avail.width(), avail.height(), aspect, tol);
                let target_rect = egui::Rect::from_min_size(
                    egui::pos2(avail.min.x + vr.x, avail.min.y + vr.y),
                    egui::vec2(vr.width, vr.height),
                );

                // Dynamic window-resize VM resolution sync if enabled
                if self.prefs.fit_vm_display && m.connected && m.last_resize_check.elapsed() >= Duration::from_millis(450) {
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
                    ));
                } else {
                    ui.painter().text(
                        avail.center(),
                        egui::Align2::CENTER_CENTER,
                        &m.status,
                        egui::FontId::proportional(15.0),
                        egui::Color32::WHITE,
                    );
                }

                if hovering_file {
                    ui.painter().rect_filled(
                        avail,
                        0.0,
                        egui::Color32::from_rgba_unmultiplied(30, 58, 138, 170),
                    );
                    ui.painter().text(
                        avail.center(),
                        egui::Align2::CENTER_CENTER,
                        "📥 Thả tệp / APK vào đây để gửi vào VM",
                        egui::FontId::proportional(18.0),
                        egui::Color32::WHITE,
                    );
                }

                // Touch + Scroll + Pinch + Keyboard injection
                let resp = ui.interact(avail, ui.id().with("video_touch"), egui::Sense::click_and_drag());
                if let Some(cc) = &m.ctrl {
                    if let Some(pos) = resp.interact_pointer_pos() {
                        let rel_x = pos.x - target_rect.min.x;
                        let rel_y = pos.y - target_rect.min.y;
                        let pt = map_touch_to_normalized(rel_x, rel_y, target_rect.width(), target_rect.height(), aspect, tol);
                        if resp.drag_started_by(egui::PointerButton::Primary) {
                            m.pointer_down = true;
                            cc.send_touch(CMD_DOWN, pt.nx, pt.ny);
                        } else if resp.dragged_by(egui::PointerButton::Primary) {
                            if !m.pointer_down {
                                m.pointer_down = true;
                                cc.send_touch(CMD_DOWN, pt.nx, pt.ny);
                            } else {
                                cc.send_touch(CMD_MOVE, pt.nx, pt.ny);
                            }
                        } else if resp.drag_stopped_by(egui::PointerButton::Primary) && m.pointer_down {
                            m.pointer_down = false;
                            cc.send_touch(CMD_UP, pt.nx, pt.ny);
                        } else if resp.clicked_by(egui::PointerButton::Primary) && !m.pointer_down {
                            cc.send_touch(CMD_DOWN, pt.nx, pt.ny);
                            cc.send_touch(CMD_UP, pt.nx, pt.ny);
                        }
                    } else if m.pointer_down && !ctx.input(|i| i.pointer.primary_down()) {
                        m.pointer_down = false;
                        cc.send_touch(CMD_UP, 32768, 32768);
                    }

                    if resp.secondary_clicked() {
                        cc.send_key_tap(4); // BACK
                    }
                    if resp.middle_clicked() {
                        cc.send_key_tap(3); // HOME
                    }

                    let (scroll, zoom, ctrl_held, events) = ctx.input(|i| {
                        (
                            i.smooth_scroll_delta,
                            i.zoom_delta(),
                            i.modifiers.ctrl || i.modifiers.mac_cmd,
                            i.events.clone(),
                        )
                    });

                    if let Some(hover) = resp.hover_pos() {
                        let pt = map_touch_to_normalized(
                            hover.x - target_rect.min.x,
                            hover.y - target_rect.min.y,
                            target_rect.width(),
                            target_rect.height(),
                            aspect,
                            tol,
                        );
                        if (zoom - 1.0).abs() > 0.002 {
                            m.last_pinch_dist = (m.last_pinch_dist * zoom).clamp(2000.0, 28000.0);
                            let d = m.last_pinch_dist as i32;
                            if !m.pinch_active {
                                m.pinch_active = true;
                                cc.send_pinch(CMD_PINCH_DOWN, pt.nx, (pt.ny - d).max(0), pt.nx, (pt.ny + d).min(65535));
                            } else {
                                cc.send_pinch(CMD_PINCH_MOVE, pt.nx, (pt.ny - d).max(0), pt.nx, (pt.ny + d).min(65535));
                            }
                        } else if m.pinch_active {
                            let d = m.last_pinch_dist as i32;
                            cc.send_pinch(CMD_PINCH_UP, pt.nx, (pt.ny - d).max(0), pt.nx, (pt.ny + d).min(65535));
                            m.pinch_active = false;
                            m.last_pinch_dist = 8000.0;
                        } else if !ctrl_held && (scroll.x.abs() > 0.5 || scroll.y.abs() > 0.5) {
                            let vm = (scroll.y * 40.0).round() as i32;
                            let hm = (-scroll.x * 40.0).round() as i32;
                            cc.send_scroll(pt.nx, pt.ny, vm, hm);
                        }
                    }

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
                                cc.send_paste_text(&text);
                            }
                            egui::Event::Key { key, pressed: true, .. } => {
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
            });

        // Handle post-UI async dispatches outside borrow of m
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
                    let _ = adb.exec_shell(&format!("monkey -p '{pkg}' -c android.intent.category.LAUNCHER 1"), Duration::from_secs(4));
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
                        ev.lock().unwrap().push_back(UiEvent::Status(format!("Gỡ {pkg}: {}", out.trim())));
                    }
                });
            }
        }
        let _ = ctrl_opt;

        if exit_mirror {
            self.active = None;
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(580.0, 760.0)));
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
                            let port = self.add_port.trim().parse::<u16>().unwrap_or(5555);
                            let ip = self.add_ip.trim().to_string();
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
                                    let min = egui::pos2(rect.min.x + pad + c as f32 * cell, rect.min.y + pad + r as f32 * cell);
                                    painter.rect_filled(egui::Rect::from_min_size(min, egui::vec2(cell + 0.3, cell + 0.3)), 0.0, egui::Color32::BLACK);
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
                    ui.label("Nhập IP máy chạy Pixel Mirror trên LAN:");
                    ui.text_edit_singleline(&mut self.manual_peer_ip);
                    ui.horizontal(|ui| {
                        if ui.button("Kết nối").clicked() {
                            let ip = self.manual_peer_ip.trim().to_string();
                            if !ip.is_empty() {
                                if let Some(cp) = &self.continuity {
                                    cp.add_hint_ip(&ip);
                                    cp.add_manual_peer(format!("manual_{ip}"), ip.clone(), "lan".into(), ip.clone(), CONTINUITY_DEFAULT_PORT);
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

        if let Some((msg, at)) = &self.toast {
            if at.elapsed() < Duration::from_secs(4) {
                egui::Area::new(egui::Id::new("toast_overlay"))
                    .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -18.0))
                    .show(ctx, |ui| {
                        egui::Frame::none()
                            .fill(egui::Color32::from_rgba_unmultiplied(15, 23, 42, 230))
                            .stroke(egui::Stroke::new(1.0, egui::Color32::from_rgb(56, 189, 248)))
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
        if self.active.is_some() {
            self.render_mirror(ctx);
        } else {
            self.render_dashboard(ctx);
        }
        self.render_modals_and_toast(ctx);
        ctx.request_repaint_after(Duration::from_millis(250));
    }
}
