use crate::decoder::{GpuPreference, H264Decoder};
use crate::gpu_video::enumerate_gpu_adapters;
use crate::EMBEDDED_SERVER_JAR;
use pixel_core::adb::AdbTcpClient;
use pixel_core::adb_crypto::AdbCrypto;
use pixel_core::continuity::{ContinuityPeer, CONTINUITY_DEFAULT_PORT};
use pixel_core::control::{ControlClient, ControlListener};
use pixel_core::coord::{compute_video_rect, DEFAULT_VM_SNAP_TOLERANCE};
use pixel_core::discovery::{
    local_ipv4_for_target, probe_tcp_port, scan_local_subnet_5555, start_mdns_discovery, DeviceStore,
};
use pixel_core::qr::{build_adb_qr_payload, generate_qr_matrix};
use pixel_core::video::{UdpVideoReceiver, VideoListener, VideoTelemetry};
use std::fs::File;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

pub fn try_run_cli(args: &[String]) -> Option<i32> {
    if args.len() <= 1 {
        return None;
    }
    let cmd = args[1].as_str();
    match cmd {
        "--check" => Some(cmd_check()),
        "gpu-info" => Some(cmd_gpu_info()),
        "scan" => Some(cmd_scan()),
        "ls" => Some(cmd_ls(&args[2..])),
        "push" => Some(cmd_push(&args[2..])),
        "pull" => Some(cmd_pull(&args[2..])),
        "install" => Some(cmd_install(&args[2..])),
        "shell" => Some(cmd_shell(&args[2..])),
        "drop" => Some(cmd_drop(&args[2..])),
        "clip" => Some(cmd_clip(&args[2..])),
        "live-probe" => Some(cmd_live_probe(&args[2..])),
        "--help" | "-h" | "help" => {
            print_help();
            Some(0)
        }
        _ => None,
    }
}

fn print_help() {
    println!(
        "Pixel Mirror + Continuity v0.2.0 (Rust Multi-GPU HW + ADB/scrcpy/AirDrop replacement)\n\
         Usage:\n\
         \tpixel-mirror                             Launch GUI dashboard & mirror (wgpu)\n\
         \tpixel-mirror --check                     Verify HW/SW decoder, crypto, FEC, QR & store\n\
         \tpixel-mirror gpu-info                    List onboard iGPU, discrete dGPU & video decoder\n\
         \tpixel-mirror scan                        Scan LAN :5555 + mDNS for Android devices\n\
         \tpixel-mirror ls <ip[:port]> [dir]        List files over ADB sync LIST\n\
         \tpixel-mirror push <ip[:port]> <src> [dst] Push file over ADB sync SEND\n\
         \tpixel-mirror pull <ip[:port]> <src> [dst] Pull file over ADB sync RECV\n\
         \tpixel-mirror install <ip[:port]> <apk>   Install APK directly\n\
         \tpixel-mirror shell <ip[:port]> <cmd...>  Run remote ADB shell command\n\
         \tpixel-mirror drop <peer-ip[:port]> <file> Send file via Continuity (PixelDrop)\n\
         \tpixel-mirror clip <peer-ip[:port]> <text> Send clipboard via Continuity\n\
         \tpixel-mirror live-probe <ip[:port]> [--gpu auto|discrete|integrated|cpu]"
    );
}

fn parse_host_port(spec: &str, default_port: u16) -> (String, u16) {
    if let Some((h, p)) = spec.rsplit_once(':') {
        if let Ok(port) = p.parse::<u16>() {
            return (h.to_string(), port);
        }
    }
    (spec.to_string(), default_port)
}

fn connect_adb(spec: &str) -> Result<AdbTcpClient, String> {
    let (ip, port) = parse_host_port(spec, 5555);
    let (crypto, _) = AdbCrypto::load_default_or_create()?;
    AdbTcpClient::connect(&ip, port, &crypto, Duration::from_secs(15), None)
}

fn cmd_check() -> i32 {
    let dec = match H264Decoder::new(GpuPreference::Auto) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("FAIL decoder init: {e}");
            return 1;
        }
    };
    let gpus = enumerate_gpu_adapters();
    let (crypto, key_path) = match AdbCrypto::load_default_or_create() {
        Ok(v) => v,
        Err(e) => {
            eprintln!("FAIL AdbCrypto: {e}");
            return 1;
        }
    };
    if crypto.encode_adb_public_key_struct().is_err() {
        eprintln!("FAIL pubkey struct");
        return 1;
    }
    let qr_payload = build_adb_qr_payload("pixel-mirror-test", "123456");
    if generate_qr_matrix(&qr_payload).is_err() {
        eprintln!("FAIL QR generation");
        return 1;
    }
    let rect = compute_video_rect(1080.0, 2092.0, 736.0 / 1440.0, DEFAULT_VM_SNAP_TOLERANCE);
    if (rect.width - 1080.0).abs() > 0.1 {
        eprintln!("FAIL coord snap check");
        return 1;
    }
    let store = DeviceStore::open_default();
    let saved = store.load_devices();
    println!(
        "OK: pixel-mirror v0.2.0 verified (Decoder={}, hw={}, wgpuGPUs={}, ADB key={}, server.jar={} B, QR OK, snap coord OK, {} saved device(s))",
        dec.backend_label(),
        dec.is_hardware_accelerated(),
        gpus.len(),
        key_path.display(),
        EMBEDDED_SERVER_JAR.len(),
        saved.len()
    );
    0
}

fn cmd_gpu_info() -> i32 {
    println!("Detected wgpu GPU Adapters:");
    let gpus = enumerate_gpu_adapters();
    if gpus.is_empty() {
        println!("  (none)");
    } else {
        for (i, g) in gpus.iter().enumerate() {
            println!("  [{i}] {} | Backend={} | Type={}", g.name, g.backend, g.device_type);
        }
    }
    for pref in [
        GpuPreference::Auto,
        GpuPreference::Discrete,
        GpuPreference::Integrated,
        GpuPreference::CpuOnly,
    ] {
        match H264Decoder::new(pref) {
            Ok(d) => println!(
                "  Preference={:<10} -> {} (hw={})",
                pref.as_str(),
                d.backend_label(),
                d.is_hardware_accelerated()
            ),
            Err(e) => println!("  Preference={:<10} -> ERR: {e}", pref.as_str()),
        }
    }
    0
}

fn cmd_scan() -> i32 {
    let local_ip = local_ipv4_for_target("");
    println!("Local Wi-Fi/LAN IPv4: {local_ip}");
    let store = DeviceStore::open_default();
    let discovered = Arc::new(Mutex::new(Vec::<(String, String, u16)>::new()));
    let disc_c = Arc::clone(&discovered);
    let _mdns = start_mdns_discovery(Arc::new(move |name, ip, port| {
        disc_c.lock().unwrap().push((name, ip, port));
    }));

    let ips = scan_local_subnet_5555(&local_ip);
    std::thread::sleep(Duration::from_millis(800));
    for ip in &ips {
        store.upsert_device("", ip, 5555, "");
        println!("  [TCP :5555] {ip}:5555");
    }
    for (name, ip, port) in discovered.lock().unwrap().iter() {
        println!("  [mDNS] {name} -> {ip}:{port}");
        if *port == 5555 || probe_tcp_port(ip, 5555, 800) {
            store.upsert_device("", ip, 5555, "");
        }
    }
    println!("Saved devices in store:");
    for mut d in store.load_devices() {
        d.online = probe_tcp_port(&d.ip, d.port, 1000);
        println!(
            "  {} ({}) {} {} [{}]",
            d.name,
            d.ip,
            d.port,
            d.android_version,
            if d.online { "Online" } else { "Offline" }
        );
    }
    0
}

fn cmd_ls(args: &[String]) -> i32 {
    if args.is_empty() {
        eprintln!("Usage: pixel-mirror ls <ip[:port]> [dir]");
        return 2;
    }
    let dir = args.get(1).map(|s| s.as_str()).unwrap_or("/sdcard/Download");
    let client = match connect_adb(&args[0]) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("ERR: {e}");
            return 1;
        }
    };
    match client.list_dir_sync(dir) {
        Ok(files) => {
            for f in files {
                println!(
                    "{} {:>10} {}",
                    if f.is_dir { "DIR " } else { "FILE" },
                    f.size,
                    f.name
                );
            }
            0
        }
        Err(e) => {
            eprintln!("ERR: {e}");
            1
        }
    }
}

fn cmd_push(args: &[String]) -> i32 {
    if args.len() < 2 {
        eprintln!("Usage: pixel-mirror push <ip[:port]> <local_file> [remote_path]");
        return 2;
    }
    let src = Path::new(&args[1]);
    let data = match std::fs::read(src) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("ERR reading {}: {e}", src.display());
            return 1;
        }
    };
    let name = src.file_name().and_then(|s| s.to_str()).unwrap_or("upload.bin");
    let remote = args
        .get(2)
        .cloned()
        .unwrap_or_else(|| format!("/sdcard/Download/{name}"));
    let client = match connect_adb(&args[0]) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("ERR: {e}");
            return 1;
        }
    };
    match client.push_file_sync(&data, &remote, 0o644) {
        Ok(()) => {
            println!("OK pushed {} B -> {}", data.len(), remote);
            0
        }
        Err(e) => {
            eprintln!("ERR: {e}");
            1
        }
    }
}

fn cmd_pull(args: &[String]) -> i32 {
    if args.len() < 2 {
        eprintln!("Usage: pixel-mirror pull <ip[:port]> <remote_path> [local_path]");
        return 2;
    }
    let remote = &args[1];
    let default_name = Path::new(remote)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("pulled.bin")
        .to_string();
    let dst_path = args.get(2).cloned().unwrap_or(default_name);
    let client = match connect_adb(&args[0]) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("ERR: {e}");
            return 1;
        }
    };
    let mut f = match File::create(&dst_path) {
        Ok(file) => file,
        Err(e) => {
            eprintln!("ERR creating {}: {e}", dst_path);
            return 1;
        }
    };
    match client.pull_file_sync_to(remote, &mut f) {
        Ok(()) => {
            println!("OK pulled {} -> {}", remote, dst_path);
            0
        }
        Err(e) => {
            eprintln!("ERR: {e}");
            1
        }
    }
}

fn cmd_install(args: &[String]) -> i32 {
    if args.len() < 2 {
        eprintln!("Usage: pixel-mirror install <ip[:port]> <apk>");
        return 2;
    }
    let data = match std::fs::read(&args[1]) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("ERR reading APK: {e}");
            return 1;
        }
    };
    let client = match connect_adb(&args[0]) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("ERR: {e}");
            return 1;
        }
    };
    match client.install_apk(&data) {
        Ok(out) => {
            println!("Install output: {}", out.trim());
            0
        }
        Err(e) => {
            eprintln!("ERR: {e}");
            1
        }
    }
}

fn cmd_shell(args: &[String]) -> i32 {
    if args.len() < 2 {
        eprintln!("Usage: pixel-mirror shell <ip[:port]> <cmd...>");
        return 2;
    }
    let cmd = args[1..].join(" ");
    let client = match connect_adb(&args[0]) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("ERR: {e}");
            return 1;
        }
    };
    match client.exec_shell(&cmd, Duration::from_secs(15)) {
        Ok(out) => {
            print!("{out}");
            0
        }
        Err(e) => {
            eprintln!("ERR: {e}");
            1
        }
    }
}

fn cmd_drop(args: &[String]) -> i32 {
    if args.len() < 2 {
        eprintln!("Usage: pixel-mirror drop <peer-ip[:port]> <local_file>");
        return 2;
    }
    let (ip, port) = parse_host_port(&args[0], CONTINUITY_DEFAULT_PORT);
    let path = Path::new(&args[1]);
    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("file.bin");
    let mut f = match File::open(path) {
        Ok(file) => file,
        Err(e) => {
            eprintln!("ERR open {}: {e}", path.display());
            return 1;
        }
    };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let host_name = format!("pixel-mirror-cli");
    match pixel_core::continuity::send_frame_raw(
        &ip,
        port,
        pixel_core::continuity::KIND_FILE_PUSH,
        "cli_sender",
        &host_name,
        ContinuityPeer::default_os_name(),
        Some(&pixel_core::continuity::sanitize_filename(name)),
        len,
        &mut f,
    ) {
        Ok(()) => {
            println!("OK dropped {} ({} B) -> {}:{}", name, len, ip, port);
            0
        }
        Err(e) => {
            eprintln!("ERR drop: {e}");
            1
        }
    }
}

fn cmd_clip(args: &[String]) -> i32 {
    if args.len() < 2 {
        eprintln!("Usage: pixel-mirror clip <peer-ip[:port]> <text...>");
        return 2;
    }
    let (ip, port) = parse_host_port(&args[0], CONTINUITY_DEFAULT_PORT);
    let text = args[1..].join(" ");
    let bytes = text.as_bytes();
    match pixel_core::continuity::send_frame_raw(
        &ip,
        port,
        pixel_core::continuity::KIND_CLIP_TEXT,
        "cli_sender",
        "pixel-mirror-cli",
        ContinuityPeer::default_os_name(),
        None,
        bytes.len() as u64,
        &mut &bytes[..],
    ) {
        Ok(()) => {
            println!("OK sent clipboard ({} B) -> {}:{}", bytes.len(), ip, port);
            0
        }
        Err(e) => {
            eprintln!("ERR clip: {e}");
            1
        }
    }
}

fn cmd_live_probe(args: &[String]) -> i32 {
    if args.is_empty() {
        eprintln!("Usage: pixel-mirror live-probe <ip[:port]> [--gpu auto|discrete|integrated|cpu]");
        return 2;
    }
    let mut gpu_pref = GpuPreference::Auto;
    let mut i = 1usize;
    while i < args.len() {
        if args[i] == "--gpu" && i + 1 < args.len() {
            gpu_pref = GpuPreference::from_str_pref(&args[i + 1]);
            i += 2;
        } else {
            i += 1;
        }
    }
    let (ip, port) = parse_host_port(&args[0], 5555);
    println!("[1/7] Connecting ADB TCP to {ip}:{port} (gpu={})...", gpu_pref.as_str());
    let (crypto, key_path) = match AdbCrypto::load_default_or_create() {
        Ok(v) => v,
        Err(e) => {
            eprintln!("FAIL AdbCrypto: {e}");
            return 1;
        }
    };
    println!("      Using RSA key: {}", key_path.display());

    let client = match AdbTcpClient::connect(&ip, port, &crypto, Duration::from_secs(20), Some(&|| {
        println!("      Waiting for RSA authorization popup on device...");
    })) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("FAIL ADB connect: {e}");
            return 1;
        }
    };

    let model = client
        .exec_shell("getprop ro.product.model", Duration::from_secs(3))
        .unwrap_or_default();
    let release = client
        .exec_shell("getprop ro.build.version.release", Duration::from_secs(3))
        .unwrap_or_default();
    println!(
        "      Connected! model={} android={} banner={}",
        model.trim(),
        release.trim(),
        client.device_banner
    );

    println!("[2/7] Testing ADB sync SEND / LIST / RECV round-trip...");
    let probe_path = "/data/local/tmp/rust_probe_sync.txt";
    let probe_body = b"pixel-mirror-rust-sync-check-2026";
    if let Err(e) = client.push_file_sync(probe_body, probe_path, 0o644) {
        eprintln!("FAIL SEND: {e}");
        return 1;
    }
    match client.list_dir_sync("/data/local/tmp") {
        Ok(list) => {
            if !list.iter().any(|f| f.name == "rust_probe_sync.txt") {
                eprintln!("FAIL LIST missing uploaded probe file");
                return 1;
            }
        }
        Err(e) => {
            eprintln!("FAIL LIST: {e}");
            return 1;
        }
    }
    match client.pull_file_sync(probe_path) {
        Ok(pulled) => {
            if pulled != probe_body {
                eprintln!("FAIL RECV mismatch");
                return 1;
            }
        }
        Err(e) => {
            eprintln!("FAIL RECV: {e}");
            return 1;
        }
    }
    let _ = client.exec_shell(&format!("rm -f {probe_path}"), Duration::from_secs(2));
    println!("      PASS sync SEND/LIST/RECV verified.");

    println!("[3/7] Pushing embedded udp-mirror-server.jar v3.9 & starting stream...");
    let _ = client.exec_shell("pkill -f local.mike.udpmirror.Server || true", Duration::from_secs(3));
    if let Err(e) = client.push_file_sync(EMBEDDED_SERVER_JAR, "/data/local/tmp/udp-mirror-server.jar", 0o644) {
        eprintln!("FAIL push server jar: {e}");
        return 1;
    }
    let _ = client.exec_shell("input keyevent 224", Duration::from_secs(3));

    let decoder = Arc::new(H264Decoder::new(gpu_pref).expect("H264Decoder init"));
    println!("      Decoder initialized: {}", decoder.backend_label());
    let decoded_frames = Arc::new(AtomicU64::new(0));
    let non_black_pixels = Arc::new(AtomicU64::new(0));
    let raw_frames = Arc::new(AtomicU64::new(0));
    let config_frames = Arc::new(AtomicU64::new(0));

    struct VL {
        dec: Arc<H264Decoder>,
        decoded_frames: Arc<AtomicU64>,
        non_black: Arc<AtomicU64>,
        raw_frames: Arc<AtomicU64>,
        config_frames: Arc<AtomicU64>,
        ctrl_ref: Mutex<Option<Arc<ControlClient>>>,
    }
    impl VideoListener for VL {
        fn on_annexb_frame(&self, data: &[u8], _vid_w: i32, _vid_h: i32, is_config: bool, _is_key: bool) {
            if is_config {
                self.config_frames.fetch_add(1, Ordering::Relaxed);
            } else {
                self.raw_frames.fetch_add(1, Ordering::Relaxed);
            }
            match self.dec.decode_annexb(data) {
                Ok(true) => {
                    self.decoded_frames.fetch_add(1, Ordering::Relaxed);
                    if let Some(frame) = self.dec.take_latest_if_newer(0) {
                        let nb = frame.sample_non_black_luma(50_000);
                        if nb > self.non_black.load(Ordering::Relaxed) {
                            self.non_black.store(nb, Ordering::Relaxed);
                        }
                        self.dec.recycle_frame(frame);
                    }
                }
                Ok(false) => {}
                Err(e) => {
                    eprintln!("      [decode warn] {e}");
                }
            }
        }
        fn on_request_idr(&self) {
            if let Some(cc) = self.ctrl_ref.lock().unwrap().as_ref() {
                cc.send_request_idr();
            }
        }
        fn on_telemetry(&self, _t: VideoTelemetry) {}
    }

    let vl = Arc::new(VL {
        dec: Arc::clone(&decoder),
        decoded_frames: Arc::clone(&decoded_frames),
        non_black: Arc::clone(&non_black_pixels),
        raw_frames: Arc::clone(&raw_frames),
        config_frames: Arc::clone(&config_frames),
        ctrl_ref: Mutex::new(None),
    });
    let mut rx = match UdpVideoReceiver::bind(vl.clone()) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("FAIL UDP bind: {e}");
            return 1;
        }
    };
    let udp_port = rx.local_port;
    rx.start();
    let local_ip = local_ipv4_for_target(&ip);
    println!("      Target UDP stream: {local_ip}:{udp_port}");
    let sock_name = format!("udpmirror_probe_{}", std::process::id());
    let shell_cmd = format!(
        "shell:CLASSPATH=/data/local/tmp/udp-mirror-server.jar app_process / local.mike.udpmirror.Server {local_ip} {udp_port} localabstract:{sock_name} 1440 4000000 60 0"
    );
    let shell_stream = match client.open_stream(&shell_cmd, Duration::from_secs(5)) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("FAIL open server shell: {e}");
            return 1;
        }
    };
    let shell_drain = Arc::clone(&shell_stream);
    std::thread::spawn(move || {
        let mut buf = [0u8; 1024];
        while let Ok(n) = shell_drain.read_bytes(&mut buf) {
            if n == 0 {
                break;
            }
            let s = String::from_utf8_lossy(&buf[..n]);
            for line in s.lines() {
                if !line.trim().is_empty() {
                    println!("      [server] {}", line.trim());
                }
            }
        }
    });
    let ctrl_stream = match client.open_localabstract_with_retry(&sock_name, Duration::from_secs(6)) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("FAIL localabstract connect: {e}");
            return 1;
        }
    };

    struct CL {
        pong_tx: mpsc::Sender<i32>,
        clip_tx: mpsc::Sender<String>,
    }
    impl ControlListener for CL {
        fn on_clipboard(&self, text: String) {
            let _ = self.clip_tx.send(text);
        }
        fn on_pong(&self, seq: i32) {
            let _ = self.pong_tx.send(seq);
        }
        fn on_disconnected(&self) {}
    }
    let (pong_tx, pong_rx) = mpsc::channel();
    let (clip_tx, clip_rx) = mpsc::channel();
    let cc = Arc::new(ControlClient::start(ctrl_stream, Some(Arc::new(CL { pong_tx, clip_tx }))));
    *vl.ctrl_ref.lock().unwrap() = Some(Arc::clone(&cc));
    cc.send_screen_power(true);
    cc.send_request_idr();

    println!("[4/7] Decoding live UDP video via {}...", decoder.backend_label());
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(4) {
        if decoded_frames.load(Ordering::Relaxed) >= 25 && non_black_pixels.load(Ordering::Relaxed) > 100 {
            break;
        }
        cc.send_touch(pixel_core::control::CMD_DOWN, 32768, 42000);
        cc.send_touch(pixel_core::control::CMD_MOVE, 32768, 36000);
        cc.send_touch(pixel_core::control::CMD_UP, 32768, 30000);
        std::thread::sleep(Duration::from_millis(180));
    }
    let df = decoded_frames.load(Ordering::Relaxed);
    let rf = raw_frames.load(Ordering::Relaxed);
    let cf = config_frames.load(Ordering::Relaxed);
    let nb = non_black_pixels.load(Ordering::Relaxed);
    println!(
        "      backend='{}' hw={} fmt={} cfgFrames={cf} rawFrames={rf} decodedFrames={df} avgDecode={}us/f nonBlackLuma={nb}/50000",
        decoder.backend_label(),
        decoder.is_hardware_accelerated(),
        decoder.latest_pixel_format().label(),
        decoder.avg_decode_us()
    );
    if df == 0 || nb == 0 {
        eprintln!("FAIL live video decode returned 0 decoded or 0 non-black pixels");
        cc.send_stop_and_close();
        rx.stop();
        return 1;
    }

    println!("[5/7] Testing Ping/Pong RTT & 2-way Universal Clipboard...");
    let p0 = Instant::now();
    let ping_seq = cc.send_ping();
    match pong_rx.recv_timeout(Duration::from_secs(3)) {
        Ok(got) if got == ping_seq => {
            println!("      PASS Pong seq={got} rtt={:.1}ms", p0.elapsed().as_secs_f64() * 1000.0);
        }
        _ => {
            eprintln!("FAIL Ping/Pong timeout");
            cc.send_stop_and_close();
            rx.stop();
            return 1;
        }
    }

    let auto_pushed: Vec<String> = clip_rx.try_iter().collect();
    if let Some(first) = auto_pushed.last() {
        println!("      Observed v3.9 auto-push clipboard from Pixel: '{}'", first);
    }

    let test_clip = format!("rust_universal_clip_{}", std::process::id());
    cc.send_set_clipboard(&test_clip);
    std::thread::sleep(Duration::from_millis(350));
    cc.send_get_clipboard();
    let clip_deadline = Instant::now() + Duration::from_secs(3);
    let mut matched = false;
    while Instant::now() < clip_deadline {
        match clip_rx.recv_timeout(Duration::from_millis(400)) {
            Ok(got) if got == test_clip => {
                println!("      PASS Clipboard synced exact match ({got})");
                matched = true;
                break;
            }
            Ok(other) => {
                println!("      (skipping earlier clipboard packet '{other}')");
            }
            Err(_) => break,
        }
    }
    if !matched {
        eprintln!("FAIL Clipboard read timeout (expected '{test_clip}')");
        cc.send_stop_and_close();
        rx.stop();
        return 1;
    }

    println!("[6/7] Verifying Rust ContinuityPeer UDP/TCP listener...");
    let cp = ContinuityPeer::start(
        "probe_rust".into(),
        "MacProbe".into(),
        0,
        0,
        std::env::temp_dir().join("pixel_probe_dl"),
        Arc::new(|_| {}),
    );
    if let Err(e) = cp {
        eprintln!("FAIL ContinuityPeer bind: {e}");
        return 1;
    }
    println!("      PASS ContinuityPeer bound tcp={}", cp.unwrap().bound_tcp_port());

    println!("[7/7] Clean shutdown & verifying no stale server process...");
    cc.send_stop_and_close();
    rx.stop();
    shell_stream.close();
    std::thread::sleep(Duration::from_millis(400));
    let ps = client
        .exec_shell("ps -Af | grep udpmirror.Server | grep -v grep || true", Duration::from_secs(3))
        .unwrap_or_default();
    client.close();
    if !ps.trim().is_empty() {
        eprintln!("FAIL stale udpmirror.Server remained: {ps}");
        return 1;
    }
    let avg_us = decoder.avg_decode_us();
    let is_hw = decoder.is_hardware_accelerated();
    println!(
        "LIVE_PROBE_ALL_PASSED model={} android={} hw={} avgUs={} raw={rf} decoded={df} nonBlack={nb}",
        model.trim(),
        release.trim(),
        is_hw,
        avg_us
    );
    0
}
