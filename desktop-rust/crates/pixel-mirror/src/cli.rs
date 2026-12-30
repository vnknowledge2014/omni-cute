use crate::decoder::{GpuPreference, H264Decoder};
use crate::gamepad::self_check_gamepad;
use crate::gap_host::self_check_gap_embedded;
use crate::gpu_video::{enumerate_gpu_adapters, probe_zero_copy_metal_descriptor};
use crate::tray::tray_self_check;
use crate::v7_prefs::{
    default_gap_ipc_path, default_gap_peer_uds_path_str, resolve_effective_gap_ipc_path,
    resolve_effective_gap_peer_uds_path, V7Prefs,
};
use crate::EMBEDDED_SERVER_JAR;
use pixel_core::adb::AdbTcpClient;
use pixel_core::adb_crypto::AdbCrypto;
use pixel_core::adb_filter::{
    default_uds_socket_path, scrub_secret_text, AdbSessionAuth, RotatingBloomFilter,
};
use pixel_core::adb_pair::{adb_pair_native, Spake25519, Spake2Role};
use pixel_core::adb_server::{
    graceful_takeover_5037, query_adb_server_metrics, AdbServerConfig, AdbServerHandle,
};
use pixel_core::adb_tls::AdbTlsClient;
use pixel_core::adb_usb::{
    connect_wifi_preferred, list_adb_host_wireless_devices, list_all_host_devices_hybrid,
    list_usb_devices, probe_adb_server_owner, AdbHostClient, AdbServerOwner, AdbSession,
    ADB_HOST_DEFAULT_PORT,
};
use pixel_core::adb_usb_direct::{
    scan_usb_adb_devices, should_claim_usb_direct, UsbDirectClient,
};
use pixel_core::audio_proto::{
    AudioHeader, AudioListener, ImaAdpcm, StreamAudioReceiver, UdpAudioReceiver,
};
use pixel_core::continuity::{
    ContinuityEvent, ContinuityPeer, GpsFix, NotificationPayload, SecureUiNode, SecureUiSnapshot,
    CONTINUITY_DEFAULT_PORT,
};
use pixel_core::control::{
    parse_ipv4_be, AudioStatus, ControlClient, ControlEvent, ControlEventRing, ControlListener,
    DeviceHealth, HapticEvent, TransportStats, AUDIO_FLAG_KEEP_SYSTEM_ON_SOURCE, CMD_COMMIT_TEXT,
    CMD_DISMISS_NOTIF, CMD_INJECT_LOCATION, CMD_LAUNCH_PACKAGE, CMD_NACK_IDR, CMD_RECEIVER_STATUS,
    CMD_SET_AUDIO_CONFIG, CMD_SET_MULTICAST, CMD_TYPE_SECRET, CMD_WAKE_UNLOCK, FEC_LEVEL_HIGH,
    HAPTIC_CLICK,
};
use pixel_core::coord::{
    compute_video_rect, map_touch_rotated, rotate_scroll_delta, DEFAULT_VM_SNAP_TOLERANCE,
};
use pixel_core::discovery::{
    build_dns_query, discover_adb_pairing_mdns, discover_adb_tcp_mdns, discover_adb_tls_bonjour,
    discover_adb_tls_mdns, format_host_port, local_ipv4_for_target, parse_dns_sd_response,
    probe_tcp_port, scan_local_subnet_5555, split_host_port, start_mdns_discovery, DeviceStore,
};
use pixel_core::lan_relay::{self, LanRelayServer};
use pixel_core::qr::{build_adb_qr_payload, generate_qr_matrix};
use pixel_core::reed_solomon::encode_shards;
use pixel_core::video::{
    StreamVideoReceiver, UdpVideoReceiver, VideoCodec, VideoListener, VideoTelemetry,
    DEFAULT_MULTICAST_GROUP, FLAG_CODEC_HEVC, FLAG_CONFIG, FLAG_FEC, FLAG_KEYFRAME,
    FLAG_RETRANSMIT, FLAG_RS_FEC, HEADER_SIZE, MAGIC_VIDEO,
};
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
        "probe-mdns" => Some(cmd_probe_mdns(&args[2..])),
        "ls" => Some(cmd_ls(&args[2..])),
        "push" => Some(cmd_push(&args[2..])),
        "pull" => Some(cmd_pull(&args[2..])),
        "install" => Some(cmd_install(&args[2..])),
        "shell" => Some(cmd_shell(&args[2..])),
        "drop" => Some(cmd_drop(&args[2..])),
        "clip" => Some(cmd_clip(&args[2..])),
        "live-probe" => Some(cmd_live_probe(&args[2..])),
        "relay" => Some(cmd_relay(&args[2..])),
        "agent" => Some(cmd_agent(&args[2..])),
        "adb" => Some(cmd_adb(&args[2..])),
        "adb-server" => Some(cmd_adb_server(&args[2..])),
        "appliance" => Some(cmd_appliance(&args[2..])),
        "--help" | "-h" | "help" => {
            print_help();
            Some(0)
        }
        _ => None,
    }
}

fn print_help() {
    println!(
        "Omni-Cute v8.0 (pixel-mirror v0.5.0 • Native Rust ADB + Zero-Copy Metal/HEVC/AV1 + RS-FEC + GraphProtocol GAP v2.2.0 + Tray)\n\
         Usage:\n\
         \tpixel-mirror                             Launch GUI dashboard & mirror (wgpu)\n\
         \tpixel-mirror --check                     Verify decoder, RS-FEC, Zero-Copy Metal, Tray, Gamepad, GAP v2.2.0 & continuity\n\
         \tpixel-mirror gpu-info                    List onboard iGPU, discrete dGPU & video decoder\n\
         \tpixel-mirror scan                        Scan USB ADB + LAN :5555 + mDNS for Android devices\n\
         \tpixel-mirror probe-mdns [hint_ip...]     Probe _adb-tls-pairing/_adb-tls-connect/_adb via RFC 6762 §6.7 unicast DNS-SD\n\
         \tpixel-mirror ls <ip[:port]> [dir]        List files over ADB sync LIST\n\
         \tpixel-mirror push <ip[:port]> <src> [dst] Push file over ADB sync SEND\n\
         \tpixel-mirror pull <ip[:port]> <src> [dst] Pull file over ADB sync RECV\n\
         \tpixel-mirror install <ip[:port]> <apk>   Install APK directly\n\
         \tpixel-mirror shell <ip[:port]> <cmd...>  Run remote ADB shell command\n\
         \tpixel-mirror drop <peer-ip[:port]> <file> Send file via Continuity (OmniDrop)\n\
         \tpixel-mirror clip <peer-ip[:port]> <text> Send clipboard via Continuity\n\
         \tpixel-mirror relay <serve|list> [opts]   Run or inspect ORLY v2 Outbound Reverse Relay server\n\
         \tpixel-mirror agent <serve|serve-stdio|prompt|gql|approvals|approve|endpoints|status|doctor|decide|kill|test-llm|test-s1|audit|help> [opts] Drive GraphProtocol GAP v2.2.0 AI Agent\n\
         \tpixel-mirror adb <pair|connect|devices|shell> [opts] 100% Native Rust ADB (SPAKE2+TLS1.3/USB/UDS, zero external adb)\n\
         \tpixel-mirror adb-server <serve|status|takeover> [opts] Hybrid Native Rust ADB Multiplexer (:5037 + adb.sock)\n\
         \tpixel-mirror live-probe <ip[:port]|--usb [serial]> [--gpu auto|discrete|integrated|cpu] [--audio-mode 0|1|2]"
    );
}

fn parse_host_port(spec: &str, default_port: u16) -> (String, u16) {
    split_host_port(spec, default_port)
}

fn connect_adb_session(spec: &str) -> Result<AdbSession, String> {
    let (ip, port) = parse_host_port(spec, 5555);
    connect_wifi_preferred(&ip, port, Duration::from_secs(15), None)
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
    let rot_pt = map_touch_rotated(0.0, 0.0, 2000.0, 1000.0, 0.5, 0.0, 1);
    if !rot_pt.inside || rot_pt.nx != 0 || rot_pt.ny != 65535 {
        eprintln!("FAIL rotated coord check");
        return 1;
    }
    if rotate_scroll_delta(100, 0, 1) != (0, 100) {
        eprintln!("FAIL rotated scroll check");
        return 1;
    }
    let test_pcm: Vec<i16> = (0..320).map(|i| ((i * 313) % 10000) as i16).collect();
    let mut adpcm = Vec::new();
    let mut pcm_out = Vec::new();
    ImaAdpcm::encode_block(&test_pcm, 2, &mut adpcm);
    if ImaAdpcm::decode_block(&adpcm, 2, &mut pcm_out) != 160 {
        eprintln!("FAIL IMA-ADPCM check");
        return 1;
    }

    // Aeron v5.0 Transport check: CMD 23/24/25 wire, UDPT decode, Selective IDR NAK + FLAG_RETRANSMIT, Multicast bind
    let group_be = parse_ipv4_be(DEFAULT_MULTICAST_GROUP);
    if group_be != 0xEFFF_2A01 {
        eprintln!("FAIL Aeron multicast group BE parse");
        return 1;
    }
    let mut wire = Vec::new();
    ControlEventRing::serialize(
        &[
            ControlEvent {
                seq: 1,
                cmd: CMD_RECEIVER_STATUS,
                p1: 0,
                p2: 12,
                p3: 1 << 16,
                text: None,
            },
            ControlEvent {
                seq: 2,
                cmd: CMD_NACK_IDR,
                p1: 10,
                p2: 1,
                p3: 0b10,
                text: None,
            },
            ControlEvent {
                seq: 3,
                cmd: CMD_SET_MULTICAST,
                p1: 1,
                p2: group_be as i32,
                p3: (5600u32 | (5601u32 << 16)) as i32,
                text: None,
            },
        ],
        &mut wire,
    );
    if wire.len() != 72 {
        eprintln!("FAIL Aeron UDPC command serialization len={}", wire.len());
        return 1;
    }
    let udpt = TransportStats::from_words(
        6400,
        (FEC_LEVEL_HIGH as u32) | (7u32 << 8),
        1u32 | (5600u32 << 8) | (120u32 << 24),
        group_be,
    );
    if udpt.applied_bitrate_kbps != 6400
        || udpt.fec_level != FEC_LEVEL_HIGH
        || udpt.nack_retransmits_total != 7
        || !udpt.multicast_active
        || udpt.multicast_video_port != 5600
        || udpt.pacing_us_per_pkt != 120
    {
        eprintln!("FAIL Aeron UDPT TransportStats decode");
        return 1;
    }

    struct CheckVidListener {
        nack_hits: AtomicU64,
        status_hits: AtomicU64,
        emitted: AtomicU64,
    }
    impl VideoListener for CheckVidListener {
        fn on_annexb_frame(&self, _d: &[u8], _w: i32, _h: i32, _c: bool, _k: bool) {
            self.emitted.fetch_add(1, Ordering::Relaxed);
        }
        fn on_video_frame(
            &self,
            _d: &[u8],
            _w: i32,
            _h: i32,
            _c: bool,
            _k: bool,
            _codec: VideoCodec,
            _is_cam: bool,
        ) {
            self.emitted.fetch_add(1, Ordering::Relaxed);
        }
        fn on_request_idr(&self) {}
        fn on_telemetry(&self, _t: VideoTelemetry) {}
        fn on_nack_idr(&self, frame_seq: u32, base_frag_idx: u16, missing_mask32: u32) {
            if frame_seq == 1 && base_frag_idx == 1 && missing_mask32 == 0b1 {
                self.nack_hits.fetch_add(1, Ordering::Relaxed);
            }
        }
        fn on_status_report(&self, _l: u16, _f: u16, _j: u16, _n: u16) {
            self.status_hits.fetch_add(1, Ordering::Relaxed);
        }
    }
    let cvl = Arc::new(CheckVidListener {
        nack_hits: AtomicU64::new(0),
        status_hits: AtomicU64::new(0),
        emitted: AtomicU64::new(0),
    });
    let make_pkt = |frag: u16, flags: u8| -> Vec<u8> {
        let mut p = Vec::with_capacity(HEADER_SIZE + 16);
        p.extend_from_slice(&MAGIC_VIDEO.to_be_bytes());
        p.extend_from_slice(&1u32.to_be_bytes());
        p.extend_from_slice(&frag.to_be_bytes());
        p.extend_from_slice(&3u16.to_be_bytes());
        p.push(flags);
        p.push(1u8 << 4);
        p.extend_from_slice(&16u16.to_be_bytes());
        p.extend_from_slice(&928u16.to_be_bytes());
        p.extend_from_slice(&1920u16.to_be_bytes());
        p.extend_from_slice(&[0x55u8; 16]);
        p
    };
    let mut vtest = UdpVideoReceiver::new_for_test(cvl.clone());
    vtest.feed_raw_for_test(&make_pkt(0, FLAG_CONFIG | FLAG_KEYFRAME), 1_000_000_000);
    vtest.feed_raw_for_test(&make_pkt(2, FLAG_CONFIG | FLAG_KEYFRAME), 1_001_000_000);
    vtest.feed_raw_for_test(
        &make_pkt(1, FLAG_CONFIG | FLAG_KEYFRAME | FLAG_RETRANSMIT),
        1_005_000_000,
    );
    vtest.feed_raw_for_test(&[], 1_220_000_000);
    if cvl.nack_hits.load(Ordering::Relaxed) != 1
        || cvl.emitted.load(Ordering::Relaxed) != 1
        || vtest.nack_recovered_total() != 1
        || cvl.status_hits.load(Ordering::Relaxed) == 0
    {
        eprintln!("FAIL Aeron Selective IDR NAK / Status report self-check");
        return 1;
    }

    struct DummyAud;
    impl AudioListener for DummyAud {
        fn on_audio_frame(&self, _h: AudioHeader, _p: &[i16]) {}
    }
    let mv = match UdpVideoReceiver::bind_multicast(DEFAULT_MULTICAST_GROUP, 0, "127.0.0.1", cvl) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("FAIL Multicast video bind: {e}");
            return 1;
        }
    };
    let ma = match UdpAudioReceiver::bind_multicast(DEFAULT_MULTICAST_GROUP, 0, "127.0.0.1", Arc::new(DummyAud)) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("FAIL Multicast audio bind: {e}");
            return 1;
        }
    };
    mv.stop();
    ma.stop();

    // Omni-Cute v6.0 UDPC checks: HapticEvent, DeviceHealth (signed temp/rssi), CMD 26/27/29/30 & flag 0x10
    let haptic = HapticEvent::from_words(HAPTIC_CLICK as u32, 30u32 | (200u32 << 16));
    if haptic.kind != HAPTIC_CLICK || haptic.duration_ms != 30 || haptic.intensity != 200 {
        eprintln!("FAIL v6.0 HapticEvent decode");
        return 1;
    }
    let neg_temp: i16 = -35;
    let neg_rssi: i8 = -61;
    let w1_sec = ((neg_rssi as u8) as u32)
        | (4u32 << 8)
        | (1u32 << 12)
        | (1u32 << 13)
        | (1u32 << 14)
        | (1u32 << 15)
        | (35u32 << 16);
    let dh = DeviceHealth::from_words(
        92u32 | (1u32 << 8) | (((neg_temp as u16) as u32) << 16),
        w1_sec,
        4096,
    );
    if dh.battery_pct != 92
        || !dh.charging
        || (dh.temp_celsius() - (-3.5)).abs() > 0.01
        || dh.wifi_rssi != -61
        || dh.wifi_signal_level != 4
        || !dh.screen_on
        || !dh.keyguard_locked
        || !dh.secure_screen
        || !dh.interactive
        || dh.android_sdk != 35
        || dh.free_ram_mb != 4096
    {
        eprintln!("FAIL v6.0 DeviceHealth decode");
        return 1;
    }
    let ui_snap = SecureUiSnapshot {
        secure: true,
        locked: true,
        pkg: "com.android.systemui".into(),
        title: "Keyguard".into(),
        w: 1440,
        h: 2960,
        seq: 42,
        nodes: vec![SecureUiNode {
            id: 0,
            k: "password".into(),
            t: "".into(),
            h: "Enter PIN".into(),
            r: "pinEntry".into(),
            f: true,
            c: true,
            e: true,
            ck: false,
            b: [120, 400, 1320, 520],
        }],
    };
    let ui_json = serde_json::to_string(&ui_snap).unwrap_or_default();
    if serde_json::from_str::<SecureUiSnapshot>(&ui_json).ok().as_ref() != Some(&ui_snap) {
        eprintln!("FAIL SecureUiSnapshot serde round-trip");
        return 1;
    }
    let mut v6_wire = Vec::new();
    let launch_payload = b"com.example.app\nkey1".to_vec();
    let dismiss_payload = b"key1".to_vec();
    let commit_payload = "Tiếng Việt v6.0".as_bytes().to_vec();
    let secret_payload = b"4321\n".to_vec();
    ControlEventRing::serialize(
        &[
            ControlEvent {
                seq: 10,
                cmd: CMD_INJECT_LOCATION,
                p1: 10_776_889,
                p2: 106_700_806,
                p3: (5u32 | (90u32 << 16) | (1u32 << 31)) as i32,
                text: None,
            },
            ControlEvent {
                seq: 11,
                cmd: CMD_LAUNCH_PACKAGE,
                p1: launch_payload.len() as i32,
                p2: 0,
                p3: 0,
                text: Some(launch_payload.clone()),
            },
            ControlEvent {
                seq: 12,
                cmd: CMD_DISMISS_NOTIF,
                p1: dismiss_payload.len() as i32,
                p2: 0,
                p3: 0,
                text: Some(dismiss_payload.clone()),
            },
            ControlEvent {
                seq: 13,
                cmd: CMD_COMMIT_TEXT,
                p1: commit_payload.len() as i32,
                p2: 0,
                p3: 0,
                text: Some(commit_payload.clone()),
            },
            ControlEvent {
                seq: 14,
                cmd: CMD_SET_AUDIO_CONFIG,
                p1: 2,
                p2: 0,
                p3: (25u32 | (AUDIO_FLAG_KEEP_SYSTEM_ON_SOURCE << 16)) as i32,
                text: None,
            },
            ControlEvent {
                seq: 15,
                cmd: CMD_WAKE_UNLOCK,
                p1: 0,
                p2: 0,
                p3: 0,
                text: None,
            },
            ControlEvent {
                seq: 16,
                cmd: CMD_TYPE_SECRET,
                p1: secret_payload.len() as i32,
                p2: 0,
                p3: 0,
                text: Some(secret_payload.clone()),
            },
        ],
        &mut v6_wire,
    );
    let expected_v6_len = 24
        + (16 + launch_payload.len())
        + (16 + dismiss_payload.len())
        + (16 + commit_payload.len())
        + 24
        + 24
        + (16 + secret_payload.len());
    if v6_wire.len() != expected_v6_len {
        eprintln!("FAIL v6.0 UDPC command serialization len={}", v6_wire.len());
        return 1;
    }

    // PNG encode/decode + PXDR v2 loopback verification
    let test_rgba = vec![255u8, 0, 128, 255, 0, 255, 64, 255, 16, 32, 200, 255, 255, 255, 255, 255];
    let encoded_png = match crate::app::encode_rgba_to_png(&test_rgba, 2, 2) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("FAIL PNG encode: {e}");
            return 1;
        }
    };
    match crate::app::decode_png_to_rgba(&encoded_png) {
        Ok((dec_rgba, dw, dh)) if dw == 2 && dh == 2 && dec_rgba == test_rgba => {}
        Ok(_) => {
            eprintln!("FAIL PNG decode pixel mismatch");
            return 1;
        }
        Err(e) => {
            eprintln!("FAIL PNG decode: {e}");
            return 1;
        }
    }

    let pxdr_tmp = std::env::temp_dir().join(format!("omnicute_check_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&pxdr_tmp);
    let (px_tx, px_rx) = mpsc::channel::<ContinuityEvent>();
    let cp_rx = match ContinuityPeer::start(
        "check_rx".into(),
        "CheckDesktop".into(),
        0,
        0,
        pxdr_tmp.clone(),
        Arc::new(move |ev| {
            let _ = px_tx.send(ev);
        }),
    ) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("FAIL PXDR v2 receiver start: {e}");
            return 1;
        }
    };
    let cp_tx = match ContinuityPeer::start(
        "check_tx".into(),
        "CheckAgent".into(),
        0,
        0,
        pxdr_tmp.join("tx"),
        Arc::new(|_| {}),
    ) {
        Ok(p) => p,
        Err(e) => {
            cp_rx.stop();
            let _ = std::fs::remove_dir_all(&pxdr_tmp);
            eprintln!("FAIL PXDR v2 sender start: {e}");
            return 1;
        }
    };
    let rx_port = cp_rx.bound_tcp_port();
    let pxdr_ok = cp_tx.send_image_clipboard("127.0.0.1", rx_port, &encoded_png, 2, 2).is_ok()
        && cp_tx.send_url_handoff("127.0.0.1", rx_port, "https://example.org", "Check", false).is_ok()
        && cp_tx.send_notif_post(
            "127.0.0.1",
            rx_port,
            &NotificationPayload {
                notif_key: "k1".into(),
                pkg: "com.check".into(),
                app_name: "CheckApp".into(),
                title: "OTP".into(),
                text: "123456".into(),
                otp: "123456".into(),
                can_reply: true,
                adb_host: "192.0.2.2".into(),
                adb_port: 5555,
                icon_png: encoded_png.clone(),
                ..Default::default()
            },
        ).is_ok()
        && cp_tx.send_notif_remove("127.0.0.1", rx_port, "k1").is_ok()
        && cp_tx.send_notif_action("127.0.0.1", rx_port, "k1", "com.check", "reply", Some("ok")).is_ok()
        && cp_tx.send_gps_fix("127.0.0.1", rx_port, GpsFix { lat: 10.0, lon: 106.0, enabled: true, ..Default::default() }).is_ok()
        && cp_tx.send_haptic_event("127.0.0.1", rx_port, HAPTIC_CLICK, 20, 128).is_ok();

    let mut received_kinds = 0u32;
    for _ in 0..7 {
        if px_rx.recv_timeout(Duration::from_secs(2)).is_ok() {
            received_kinds += 1;
        }
    }
    cp_tx.stop();
    cp_rx.stop();
    let _ = std::fs::remove_dir_all(&pxdr_tmp);
    if !pxdr_ok || received_kinds != 7 {
        eprintln!("FAIL PXDR v2 loopback self-check (ok={pxdr_ok}, received={received_kinds}/7)");
        return 1;
    }

    let store = DeviceStore::open_default();
    let saved = store.load_devices();

    // Omni-Cute v7.0 checks: Cauchy RS-FEC recovery, Zero-Copy Metal probe, Tray check, Gamepad, GAP
    let rs_chunks: Vec<Vec<u8>> = (0..6)
        .map(|i| (0..64).map(|b| ((i * 31 + b * 7 + 3) & 0xFF) as u8).collect())
        .collect();
    let rs_refs: Vec<&[u8]> = rs_chunks.iter().map(Vec::as_slice).collect();
    let rs_parities = match encode_shards(&rs_refs, 2) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("FAIL RS-FEC encode_shards: {e}");
            return 1;
        }
    };
    if rs_parities.is_empty() || rs_parities[0].len() > 1342 {
        eprintln!("FAIL RS-FEC invalid parity shard output");
        return 1;
    }
    let mut rs_rx = UdpVideoReceiver::new_for_test(Arc::new(CheckVidListener {
        nack_hits: AtomicU64::new(0),
        status_hits: AtomicU64::new(0),
        emitted: AtomicU64::new(0),
    }));
    let make_rs_pkt = |frag: u16, flags: u8, fc: u8, body: &[u8]| -> Vec<u8> {
        let mut p = Vec::with_capacity(HEADER_SIZE + body.len());
        p.extend_from_slice(&MAGIC_VIDEO.to_be_bytes());
        p.extend_from_slice(&1u32.to_be_bytes());
        p.extend_from_slice(&frag.to_be_bytes());
        p.extend_from_slice(&(rs_chunks.len() as u16).to_be_bytes());
        p.push(flags);
        p.push((fc & 0x0F) << 4);
        p.extend_from_slice(&(body.len() as u16).to_be_bytes());
        p.extend_from_slice(&928u16.to_be_bytes());
        p.extend_from_slice(&1920u16.to_be_bytes());
        p.extend_from_slice(body);
        p
    };
    let rs_flags = FLAG_CONFIG | FLAG_KEYFRAME | FLAG_CODEC_HEVC;
    for (idx, chunk) in rs_chunks.iter().enumerate() {
        if idx != 1 && idx != 4 {
            rs_rx.feed_raw_for_test(&make_rs_pkt(idx as u16, rs_flags, 2, chunk), 1_000_000_000);
        }
    }
    for (pidx, par) in rs_parities.iter().enumerate() {
        rs_rx.feed_raw_for_test(
            &make_rs_pkt(
                (rs_chunks.len() + pidx) as u16,
                rs_flags | FLAG_FEC | FLAG_RS_FEC,
                2,
                par,
            ),
            1_000_000_000,
        );
    }
    if rs_rx.rs_fec_recovered_total() != 1 {
        eprintln!(
            "FAIL RS-FEC 2-chunk burst recovery check (recovered={})",
            rs_rx.rs_fec_recovered_total()
        );
        return 1;
    }

    let zc_msg = match probe_zero_copy_metal_descriptor() {
        Ok(m) => m,
        Err(e) => {
            eprintln!("FAIL Zero-Copy Metal descriptor probe: {e}");
            return 1;
        }
    };
    let tray_msg = match tray_self_check() {
        Ok(m) => m,
        Err(e) => {
            eprintln!("FAIL System Tray self-check: {e}");
            return 1;
        }
    };
    let gp_msg = match self_check_gamepad() {
        Ok(m) => m,
        Err(e) => {
            eprintln!("FAIL Gamepad mapping self-check: {e}");
            return 1;
        }
    };
    let gap_msg = match self_check_gap_embedded() {
        Ok(m) => m,
        Err(e) => {
            eprintln!("FAIL GraphProtocol GAP embedded gateway check: {e}");
            return 1;
        }
    };
    let relay_srv = match LanRelayServer::start_for_test() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("FAIL LanRelayServer start check: {e}");
            return 1;
        }
    };
    let relay_port = relay_srv.bound_port();
    if lan_relay::ping_target("127.0.0.1", relay_port, "8.8.8.8", 5555, 300) {
        eprintln!("FAIL LanRelayServer security check allowed non-LAN target");
        return 1;
    }
    drop(relay_srv);

    let q = build_dns_query(0x5151, "_adb-tls-pairing._tcp.local.", 12);
    if q.len() < 12 || q[0] != 0x51 || q[1] != 0x51 {
        eprintln!("FAIL mDNS unicast query builder check");
        return 1;
    }
    let mut bad_cyclic = vec![0u8; 20];
    bad_cyclic[2] = 0x84;
    bad_cyclic[7] = 1;
    bad_cyclic[12] = 0xC0;
    bad_cyclic[13] = 12;
    if !parse_dns_sd_response(&bad_cyclic, "_adb-tls-pairing._tcp", None).0.is_empty() {
        eprintln!("FAIL mDNS cyclic compression guard");
        return 1;
    }

    // Omni-Cute v8.0 Native Rust ADB self-checks: X.509v3 + SPAKE2/Ed25519 + RotatingBloom + BLAKE3 Auth + Owner Probe
    if crypto.generate_self_signed_x509_der().is_err() {
        eprintln!("FAIL Native ADB X.509v3 certificate generation");
        return 1;
    }
    let mut alice = Spake25519::start(
        Spake2Role::Alice,
        b"adb pair client\0",
        b"adb pair server\0",
        b"self-check-pw",
    );
    let mut bob = Spake25519::start(
        Spake2Role::Bob,
        b"adb pair server\0",
        b"adb pair client\0",
        b"self-check-pw",
    );
    let alice_msg = *alice.my_msg();
    let bob_msg = *bob.my_msg();
    let k_a = match alice.process_msg(&bob_msg) {
        Ok(k) => k,
        Err(e) => {
            eprintln!("FAIL Native ADB SPAKE2 Alice process_msg: {e}");
            return 1;
        }
    };
    let k_b = match bob.process_msg(&alice_msg) {
        Ok(k) => k,
        Err(e) => {
            eprintln!("FAIL Native ADB SPAKE2 Bob process_msg: {e}");
            return 1;
        }
    };
    if *k_a != *k_b {
        eprintln!("FAIL Native ADB SPAKE2 key agreement mismatch");
        return 1;
    }
    let mut bloom = RotatingBloomFilter::new();
    let auth = AdbSessionAuth::ephemeral();
    let hello = match auth.build_omni_hello("pixel-mirror-check") {
        Ok(h) => h,
        Err(e) => {
            eprintln!("FAIL Native ADB BLAKE3 omni-hello sign: {e}");
            return 1;
        }
    };
    if auth
        .verify_omni_hello(&hello, &mut bloom, None, true)
        .is_err()
    {
        eprintln!("FAIL Native ADB BLAKE3 omni-hello verify");
        return 1;
    }
    if auth
        .verify_omni_hello(&hello, &mut bloom, None, true)
        .is_ok()
    {
        eprintln!("FAIL Native ADB RotatingBloom replay rejection");
        return 1;
    }
    let host_owner = probe_adb_server_owner(
        std::net::SocketAddr::from(([127, 0, 0, 1], ADB_HOST_DEFAULT_PORT)),
        None,
    );

    println!(
        "OK: Omni-Cute v8.0 (pixel-mirror v0.4.0) verified (Decoder={}, hw={}, wgpuGPUs={}, ADB key={}, NativeADB=X509+SPAKE2+Bloom+BLAKE3(owner={}), server.jar={} B, Aeron v5.0 + PXDR v2 + LanRelay(:5571 self-check={}) + DeviceHealth/Haptic v6.0 + RS-FEC HEVC + Unicast-mDNS OK | {zc_msg} | {tray_msg} | Gamepad={gp_msg} | {gap_msg}, {} saved device(s))",
        dec.backend_label(),
        dec.is_hardware_accelerated(),
        gpus.len(),
        key_path.display(),
        host_owner.as_str(),
        EMBEDDED_SERVER_JAR.len(),
        relay_port,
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

fn cmd_probe_mdns(args: &[String]) -> i32 {
    let hints: Vec<String> = args.iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
    let t0 = Instant::now();
    let pairing = discover_adb_pairing_mdns(None, &hints);
    let t_pair = t0.elapsed().as_millis();
    let t1 = Instant::now();
    let tls = discover_adb_tls_mdns(&hints);
    let t_tls = t1.elapsed().as_millis();
    let t2 = Instant::now();
    let tcp = discover_adb_tcp_mdns(&hints);
    let t_tcp = t2.elapsed().as_millis();

    println!("RFC 6762 §6.7 Unicast-Reply DNS-SD Probe (hints={hints:?}):");
    println!("  _adb-tls-pairing._tcp ({t_pair}ms): {} hit(s)", pairing.len());
    for (name, ip, port) in &pairing {
        println!("    {name} -> {}", format_host_port(ip, *port));
    }
    println!("  _adb-tls-connect._tcp ({t_tls}ms): {} hit(s)", tls.len());
    for (name, ip, port) in &tls {
        println!("    {name} -> {}", format_host_port(ip, *port));
    }
    println!("  _adb._tcp ({t_tcp}ms): {} hit(s)", tcp.len());
    for (name, ip, port) in &tcp {
        println!("    {name} -> {}", format_host_port(ip, *port));
    }
    0
}

fn cmd_scan() -> i32 {
    match list_usb_devices() {
        Ok(usb_devs) if !usb_devs.is_empty() => {
            println!("USB ADB devices:");
            for u in usb_devs {
                println!(
                    "  [USB] {} ({}) state={} usb={}",
                    u.display_name(),
                    u.serial,
                    u.state,
                    u.usb_path
                );
            }
        }
        Ok(_) => println!("USB ADB devices: (none)"),
        Err(e) => println!("USB ADB daemon unavailable: {e}"),
    }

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
    for (svc, ip, port) in discover_adb_tls_bonjour() {
        println!("  [Bonjour TLS] {svc} -> {}", format_host_port(&ip, port));
        store.upsert_device("", &ip, port, "");
    }
    if let Ok(wdevs) = list_adb_host_wireless_devices() {
        for w in wdevs.into_iter().filter(|w| w.is_ready()) {
            println!("  [ADB Host Wi-Fi] {} ({})", w.display_name(), w.serial);
        }
    }
    for (name, ip, port) in discovered.lock().unwrap().iter() {
        println!("  [mDNS] {name} -> {}", format_host_port(ip, *port));
        if *port == 5555 || probe_tcp_port(ip, 5555, 800) {
            store.upsert_device("", ip, 5555, "");
        } else if probe_tcp_port(ip, *port, 400) {
            store.upsert_device("", ip, *port, "");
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
    let client = match connect_adb_session(&args[0]) {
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
    let client = match connect_adb_session(&args[0]) {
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
    let client = match connect_adb_session(&args[0]) {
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
    let client = match connect_adb_session(&args[0]) {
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
    let client = match connect_adb_session(&args[0]) {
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
    let host_name = "pixel-mirror-cli".to_string();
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
        eprintln!("Usage: pixel-mirror live-probe <ip[:port]|--usb [serial]> [--tcp] [--gpu auto|discrete|integrated|cpu] [--audio-mode 0|1|2]");
        return 2;
    }
    let mut gpu_pref = GpuPreference::Auto;
    let mut use_usb = false;
    let mut use_tcp_stream = false;
    let mut usb_serial: Option<String> = None;
    let mut target_spec: Option<String> = None;
    let mut audio_mode: i32 = 0;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--usb" => {
                use_usb = true;
                use_tcp_stream = true;
                if i + 1 < args.len() && !args[i + 1].starts_with("--") {
                    usb_serial = Some(args[i + 1].clone());
                    i += 2;
                } else {
                    i += 1;
                }
            }
            "--tcp" => {
                use_tcp_stream = true;
                i += 1;
            }
            "--gpu" if i + 1 < args.len() => {
                gpu_pref = GpuPreference::from_str_pref(&args[i + 1]);
                i += 2;
            }
            "--audio-mode" if i + 1 < args.len() => {
                let first = args[i + 1].split(',').next().unwrap_or("0");
                audio_mode = first.parse::<i32>().unwrap_or(0).clamp(0, 2);
                i += 2;
            }
            other if !other.starts_with("--") && target_spec.is_none() => {
                target_spec = Some(other.to_string());
                i += 1;
            }
            _ => {
                i += 1;
            }
        }
    }

    let (session, target_ip_opt): (AdbSession, Option<String>) = if use_usb {
        let serial = match usb_serial {
            Some(s) => s,
            None => match list_usb_devices() {
                Ok(devs) => match devs.into_iter().find(|d| d.is_ready()) {
                    Some(d) => d.serial,
                    None => {
                        eprintln!("FAIL no ready USB ADB device found");
                        return 1;
                    }
                },
                Err(e) => {
                    eprintln!("FAIL USB ADB discovery: {e}");
                    return 1;
                }
            },
        };
        println!("[1/7] Connecting USB ADB host-daemon for serial={serial} (gpu={})...", gpu_pref.as_str());
        match AdbHostClient::connect(&serial) {
            Ok(c) => (AdbSession::Usb(Arc::new(c)), None),
            Err(e) => {
                eprintln!("FAIL USB ADB connect: {e}");
                return 1;
            }
        }
    } else {
        let spec = match target_spec {
            Some(s) => s,
            None => {
                eprintln!("Usage: pixel-mirror live-probe <ip[:port]|--usb [serial]> ...");
                return 2;
            }
        };
        let (ip, port) = parse_host_port(&spec, 5555);
        println!("[1/7] Connecting ADB to {} (gpu={})...", format_host_port(&ip, port), gpu_pref.as_str());
        let session = match connect_wifi_preferred(
            &ip,
            port,
            Duration::from_secs(20),
            Some(&|| {
                println!("      Waiting for RSA authorization popup on device...");
            }),
        ) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("FAIL ADB connect: {e}");
                return 1;
            }
        };
        (session, Some(ip))
    };

    let model = session
        .exec_shell("getprop ro.product.model", Duration::from_secs(3))
        .unwrap_or_default();
    let release = session
        .exec_shell("getprop ro.build.version.release", Duration::from_secs(3))
        .unwrap_or_default();
    println!(
        "      Connected! model={} android={} transport={}",
        model.trim(),
        release.trim(),
        if use_usb { "USB" } else { "Wi-Fi" }
    );

    println!("[2/7] Testing ADB sync SEND / LIST / RECV round-trip...");
    let probe_path = "/data/local/tmp/rust_probe_sync.txt";
    let probe_body = b"pixel-mirror-rust-sync-check-2026";
    if let Err(e) = session.push_file_sync(probe_body, probe_path, 0o644) {
        eprintln!("FAIL SEND: {e}");
        return 1;
    }
    match session.list_dir_sync("/data/local/tmp") {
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
    match session.pull_file_sync(probe_path) {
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
    let _ = session.exec_shell(&format!("rm -f {probe_path}"), Duration::from_secs(2));
    println!("      PASS sync SEND/LIST/RECV verified.");

    println!("[3/7] Pushing embedded udp-mirror-server-rust.jar & starting stream...");
    let _ = session.exec_shell("pkill -f '[u]dp-mirror-server-rust\\.jar' || true", Duration::from_secs(3));
    if let Err(e) = session.push_file_sync(EMBEDDED_SERVER_JAR, "/data/local/tmp/udp-mirror-server-rust.jar", 0o644) {
        eprintln!("FAIL push server jar: {e}");
        return 1;
    }
    let _ = session.exec_shell("input keyevent 224", Duration::from_secs(3));

    let decoder = Arc::new(H264Decoder::new(gpu_pref).expect("H264Decoder init"));
    println!("      Decoder initialized: {}", decoder.backend_label());
    let decoded_frames = Arc::new(AtomicU64::new(0));
    let non_black_pixels = Arc::new(AtomicU64::new(0));
    let raw_frames = Arc::new(AtomicU64::new(0));
    let config_frames = Arc::new(AtomicU64::new(0));
    let audio_packets = Arc::new(AtomicU64::new(0));

    struct VL {
        dec: Arc<H264Decoder>,
        decoded_frames: Arc<AtomicU64>,
        non_black: Arc<AtomicU64>,
        raw_frames: Arc<AtomicU64>,
        config_frames: Arc<AtomicU64>,
        ctrl_ref: Mutex<Option<Arc<ControlClient>>>,
    }
    impl VideoListener for VL {
        fn on_annexb_frame(&self, data: &[u8], vid_w: i32, vid_h: i32, is_config: bool, is_key: bool) {
            self.on_video_frame(data, vid_w, vid_h, is_config, is_key, VideoCodec::H264, false);
        }
        fn on_video_frame(
            &self,
            data: &[u8],
            _vid_w: i32,
            _vid_h: i32,
            is_config: bool,
            _is_key: bool,
            codec: VideoCodec,
            _is_camera: bool,
        ) {
            if is_config {
                self.config_frames.fetch_add(1, Ordering::Relaxed);
            } else {
                self.raw_frames.fetch_add(1, Ordering::Relaxed);
            }
            match self.dec.decode_frame(data, codec) {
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
                Err(e) => eprintln!("      [decode warn] {e}"),
            }
        }
        fn on_request_idr(&self) {
            if let Some(cc) = self.ctrl_ref.lock().unwrap().as_ref() {
                cc.send_request_idr();
            }
        }
        fn on_telemetry(&self, _t: VideoTelemetry) {}
        fn on_nack_idr(&self, frame_seq: u32, base_frag_idx: u16, missing_mask32: u32) {
            if let Some(cc) = self.ctrl_ref.lock().unwrap().as_ref() {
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
            if let Some(cc) = self.ctrl_ref.lock().unwrap().as_ref() {
                cc.send_receiver_status(loss_permille, fec_permille, jitter_ms, 0, nack_delta, true);
            }
        }
    }

    struct AL {
        count: Arc<AtomicU64>,
    }
    impl AudioListener for AL {
        fn on_audio_frame(&self, _hdr: AudioHeader, _pcm: &[i16]) {
            self.count.fetch_add(1, Ordering::Relaxed);
        }
    }

    let vl = Arc::new(VL {
        dec: Arc::clone(&decoder),
        decoded_frames: Arc::clone(&decoded_frames),
        non_black: Arc::clone(&non_black_pixels),
        raw_frames: Arc::clone(&raw_frames),
        config_frames: Arc::clone(&config_frames),
        ctrl_ref: Mutex::new(None),
    });
    let al = Arc::new(AL {
        count: Arc::clone(&audio_packets),
    });

    let sock_name = format!("udpmirror_probe_{}", std::process::id());
    let mut udp_vid_rx: Option<UdpVideoReceiver> = None;
    let mut udp_aud_rx: Option<UdpAudioReceiver> = None;

    let shell_cmd = if use_tcp_stream {
        let (max_sz, bps, pcm_flag) = if use_usb { (0, 28_000_000, 6) } else { (0, 16_000_000, 6) };
        format!(
            "shell:CLASSPATH=/data/local/tmp/udp-mirror-server-rust.jar app_process / local.mike.udpmirror.Server local 0 localabstract:{sock_name} {max_sz} {bps} 60 0 audio_mode={audio_mode},0,25,{pcm_flag}"
        )
    } else {
        let mut vr = match UdpVideoReceiver::bind(vl.clone()) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("FAIL UDP bind: {e}");
                return 1;
            }
        };
        let vid_port = vr.local_port;
        vr.start();
        udp_vid_rx = Some(vr);

        let mut ar = match UdpAudioReceiver::bind(al.clone()) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("FAIL audio UDP bind: {e}");
                return 1;
            }
        };
        let aud_port = ar.local_port;
        ar.start();
        udp_aud_rx = Some(ar);

        let local_ip = local_ipv4_for_target(target_ip_opt.as_deref().unwrap_or(""));
        println!("      Target UDP stream: {local_ip} video={vid_port} audio={aud_port}");
        format!(
            "shell:CLASSPATH=/data/local/tmp/udp-mirror-server-rust.jar app_process / local.mike.udpmirror.Server {local_ip} {vid_port} localabstract:{sock_name} 0 12000000 60 0 audio_port={aud_port} audio_mode={audio_mode},0,25,4 abr=1"
        )
    };

    let shell_stream = match session.open_stream(&shell_cmd, Duration::from_secs(5)) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("FAIL open server shell: {e}");
            return 1;
        }
    };
    let shell_drain = shell_stream.clone();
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

    let ctrl_stream = match session.open_localabstract_with_retry(&sock_name, Duration::from_secs(6)) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("FAIL localabstract connect: {e}");
            return 1;
        }
    };

    let stream_vid_rx = if use_tcp_stream {
        match session.open_localabstract_raw_with_retry(&format!("{sock_name}_vid"), Duration::from_secs(6)) {
            Ok(vs) => Some(StreamVideoReceiver::start(vs, vl.clone())),
            Err(e) => {
                eprintln!("FAIL local video stream connect: {e}");
                return 1;
            }
        }
    } else {
        None
    };

    let stream_aud_rx = if use_tcp_stream {
        session
            .open_localabstract_raw_with_retry(&format!("{sock_name}_aud"), Duration::from_secs(3))
            .ok()
            .map(|as_| StreamAudioReceiver::start(as_, al.clone()))
    } else {
        None
    };

    struct CL {
        pong_tx: mpsc::Sender<i32>,
        clip_tx: mpsc::Sender<String>,
        aud_tx: mpsc::Sender<AudioStatus>,
        health_tx: mpsc::Sender<DeviceHealth>,
        haptic_count: Arc<AtomicU64>,
    }
    impl ControlListener for CL {
        fn on_clipboard(&self, text: String) {
            let _ = self.clip_tx.send(text);
        }
        fn on_pong(&self, seq: i32) {
            let _ = self.pong_tx.send(seq);
        }
        fn on_disconnected(&self) {}
        fn on_audio_status(&self, status: AudioStatus) {
            let _ = self.aud_tx.send(status);
        }
        fn on_haptic(&self, _event: HapticEvent) {
            self.haptic_count.fetch_add(1, Ordering::Relaxed);
        }
        fn on_device_health(&self, health: DeviceHealth) {
            let _ = self.health_tx.send(health);
        }
    }
    let (pong_tx, pong_rx) = mpsc::channel();
    let (clip_tx, clip_rx) = mpsc::channel();
    let (aud_tx, aud_rx) = mpsc::channel();
    let (health_tx, health_rx) = mpsc::channel();
    let haptic_count = Arc::new(AtomicU64::new(0));
    let cc = Arc::new(ControlClient::start(
        ctrl_stream,
        Some(Arc::new(CL {
            pong_tx,
            clip_tx,
            aud_tx,
            health_tx,
            haptic_count: Arc::clone(&haptic_count),
        })),
    ));
    *vl.ctrl_ref.lock().unwrap() = Some(Arc::clone(&cc));
    cc.send_screen_power(true);
    cc.send_request_idr();

    println!("[4/7] Decoding live video via {}...", decoder.backend_label());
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
    let ap = audio_packets.load(Ordering::Relaxed);
    if let Ok(st) = aud_rx.try_recv() {
        println!(
            "      AudioStatus: media={} call={} backend={} delay={}ms rot={}",
            st.media_mode,
            st.call_mode,
            st.backend_label(),
            st.sync_delay_ms,
            st.source_rotation
        );
    }
    if let Some(h) = health_rx.try_iter().last() {
        println!(
            "      DeviceHealth: batt={}% ({}) temp={:.1}C rssi={}dBm sig={}/4 screen={} keyguard={} secure={} interactive={} sdk={} freeRam={}MB",
            h.battery_pct,
            if h.charging { "charging" } else { "discharging" },
            h.temp_celsius(),
            h.wifi_rssi,
            h.wifi_signal_level,
            if h.screen_on { "ON" } else { "OFF" },
            h.keyguard_locked,
            h.secure_screen,
            h.interactive,
            h.android_sdk,
            h.free_ram_mb
        );
    }
    println!(
        "      backend='{}' hw={} fmt={} cfgFrames={cf} rawFrames={rf} decodedFrames={df} avgDecode={}us/f nonBlackLuma={nb}/50000 audioPkts={ap}",
        decoder.backend_label(),
        decoder.is_hardware_accelerated(),
        decoder.latest_pixel_format().label(),
        decoder.avg_decode_us()
    );
    if df == 0 || nb == 0 {
        eprintln!("FAIL live video decode returned 0 decoded or 0 non-black pixels");
        cc.send_stop_and_close();
        if let Some(r) = udp_vid_rx { r.stop(); }
        if let Some(r) = udp_aud_rx { r.stop(); }
        if let Some(r) = stream_vid_rx { r.stop(); }
        if let Some(r) = stream_aud_rx { r.stop(); }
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
            if let Some(r) = udp_vid_rx { r.stop(); }
            if let Some(r) = udp_aud_rx { r.stop(); }
            if let Some(r) = stream_vid_rx { r.stop(); }
            if let Some(r) = stream_aud_rx { r.stop(); }
            return 1;
        }
    }

    let auto_pushed: Vec<String> = clip_rx.try_iter().collect();
    if let Some(first) = auto_pushed.last() {
        println!("      Observed auto-push clipboard: '{}'", first);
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
            Ok(other) => println!("      (skipping earlier clipboard packet '{other}')"),
            Err(_) => break,
        }
    }
    if !matched {
        eprintln!("FAIL Clipboard read timeout (expected '{test_clip}')");
        cc.send_stop_and_close();
        if let Some(r) = udp_vid_rx { r.stop(); }
        if let Some(r) = udp_aud_rx { r.stop(); }
        if let Some(r) = stream_vid_rx { r.stop(); }
        if let Some(r) = stream_aud_rx { r.stop(); }
        return 1;
    }

    println!("[6/7] Verifying Rust ContinuityPeer UDP/TCP listener...");
    let cp = ContinuityPeer::start(
        "probe_rust".into(),
        "HostProbe".into(),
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
    if let Some(h) = health_rx.try_iter().last() {
        println!(
            "      Latest DeviceHealth: batt={}% ({}) temp={:.1}C rssi={}dBm sig={}/4 screen={} keyguard={} secure={} interactive={} sdk={} freeRam={}MB haptics={}",
            h.battery_pct,
            if h.charging { "charging" } else { "discharging" },
            h.temp_celsius(),
            h.wifi_rssi,
            h.wifi_signal_level,
            if h.screen_on { "ON" } else { "OFF" },
            h.keyguard_locked,
            h.secure_screen,
            h.interactive,
            h.android_sdk,
            h.free_ram_mb,
            haptic_count.load(Ordering::Relaxed)
        );
    }
    cc.send_stop_and_close();
    if let Some(r) = udp_vid_rx { r.stop(); }
    if let Some(r) = udp_aud_rx { r.stop(); }
    if let Some(r) = stream_vid_rx { r.stop(); }
    if let Some(r) = stream_aud_rx { r.stop(); }
    shell_stream.close();
    std::thread::sleep(Duration::from_millis(400));
    let ps = session
        .exec_shell("ps -Af | grep 'udp-mirror-server-rust.jar' | grep -v grep || true", Duration::from_secs(3))
        .unwrap_or_default();
    session.close();
    if !ps.trim().is_empty() {
        eprintln!("FAIL stale udpmirror.Server remained: {ps}");
        return 1;
    }
    let avg_us = decoder.avg_decode_us();
    let is_hw = decoder.is_hardware_accelerated();
    println!(
        "LIVE_PROBE_ALL_PASSED model={} android={} hw={} avgUs={} raw={rf} decoded={df} nonBlack={nb} audioPkts={ap}",
        model.trim(),
        release.trim(),
        is_hw,
        avg_us
    );
    0
}

fn cmd_relay(args: &[String]) -> i32 {
    let sub = args.first().map(|s| s.as_str()).unwrap_or("help");
    let mut bind_spec = format!("0.0.0.0:{}", pixel_core::CLOUD_RELAY_DEFAULT_PORT);
    let mut relay_spec = format!("127.0.0.1:{}", pixel_core::LAN_RELAY_DEFAULT_PORT);
    let mut token = std::env::var("OMNI_CUTE_RELAY_TOKEN")
        .ok()
        .filter(|s| !s.trim().is_empty());

    let mut i = 1usize;
    while i < args.len() {
        match args[i].as_str() {
            "--bind" if i + 1 < args.len() => {
                bind_spec = args[i + 1].clone();
                i += 2;
            }
            "--relay" if i + 1 < args.len() => {
                relay_spec = args[i + 1].clone();
                i += 2;
            }
            "--token" if i + 1 < args.len() => {
                let t = args[i + 1].trim().to_string();
                token = if t.is_empty() { None } else { Some(t) };
                i += 2;
            }
            _ => i += 1,
        }
    }

    match sub {
        "serve" => {
            let srv = match LanRelayServer::start_public(&bind_spec, token.as_deref()) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("FAIL starting ORLY v2 public relay on `{bind_spec}`: {e}");
                    return 1;
                }
            };
            println!(
                "Omni-Cute ORLY v2 Reverse Relay listening on {} (port={}, auth={}). Press Ctrl+C to stop.",
                bind_spec,
                srv.bound_port(),
                if token.is_some() { "token-sha256" } else { "open" }
            );
            loop {
                std::thread::sleep(Duration::from_secs(60));
            }
        }
        "list" => {
            let (host, port) = split_host_port(&relay_spec, pixel_core::LAN_RELAY_DEFAULT_PORT);
            match pixel_core::list_relay_agents(
                &host,
                port,
                token.as_deref(),
                Duration::from_secs(3),
            ) {
                Ok(agents) => {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&agents).unwrap_or_else(|_| "[]".to_string())
                    );
                    0
                }
                Err(e) => {
                    eprintln!("FAIL listing ORLY v2 agents from {host}:{port}: {e}");
                    1
                }
            }
        }
        _ => {
            println!(
                "Usage: pixel-mirror relay <serve|list> [options]\n\
                 \tserve [--bind 0.0.0.0:{}] [--token <secret>]\n\
                 \tlist  --relay <host:port> [--token <secret>]",
                pixel_core::CLOUD_RELAY_DEFAULT_PORT
            );
            if matches!(sub, "help" | "--help" | "-h") { 0 } else { 1 }
        }
    }
}

fn cmd_agent(args: &[String]) -> i32 {
    #[cfg(not(feature = "gap-agent"))]
    {
        let _ = args;
        eprintln!("FAIL: pixel-mirror was built without the `gap-agent` feature.");
        return 1;
    }

    #[cfg(feature = "gap-agent")]
    {
        use pixel_gap::{
            GapAgentConfig, GapAgentRuntime, GapBrowserCuaConfig, GapComputerCuaConfig,
            GapLlmConfig, GapRouterConfig, GapSafetyProfile, LiveAdbDeviceBridge,
            SharedDeviceBridge,
        };
        use std::io::{Read, Write};
        use std::net::{SocketAddr, TcpStream};
        use std::path::PathBuf;

        let sub = args.first().map(|s| s.as_str()).unwrap_or("status");
        let mut prefs = V7Prefs::load_default();
        let secrets = crate::v7_prefs::GapSecrets::load_default();
        let mut http_spec = prefs.gap_http_addr.clone();
        let mut http_explicit = false;
        let mut enable_http = prefs.gap_http_enabled;
        let mut sock_override: Option<String> = None;
        let mut peer_uds_override: Option<String> = None;
        let mut peer_uds_explicit = false;
        let mut use_demo_bridge = false;
        let mut profile_str = prefs.gap_safety_profile.clone();
        let mut a2a_profile_str = "lite".to_string();
        let mut fleet_introspection = false;
        let mut pqc_lan = prefs.gap_lan_pqc;
        let mut s1_provider = prefs.gap_s1_provider.clone();
        let mut s1_endpoint = prefs.gap_s1_endpoint.clone();
        let mut s1_model = prefs.gap_s1_model.clone();
        let mut s1_key_env = prefs.gap_s1_api_key_env.clone();
        let mut llm_provider = prefs.gap_llm_provider.clone();
        let mut llm_endpoint = prefs.gap_llm_endpoint.clone();
        let mut llm_model = prefs.gap_llm_model.clone();
        let mut llm_key_env = prefs.gap_llm_api_key_env.clone();
        let mut browser_cua_on = prefs.gap_browser_cua_enabled;
        let mut browser_cdp = prefs.gap_browser_cdp_endpoint.clone();
        let mut browser_hosts = prefs.gap_browser_allowed_hosts.clone();
        let mut browser_webmcp = prefs.gap_browser_webmcp_enabled;
        let mut computer_cua_on = prefs.gap_computer_cua_enabled;
        let mut computer_iso = prefs.gap_computer_isolation.clone();
        let mut computer_apps = prefs.gap_computer_allowed_apps.clone();
        let mut cua_screenshots = prefs.gap_cua_allow_screenshots;
        let mut cua_som = prefs.gap_cua_set_of_mark;
        let mut cua_max_actions = prefs.gap_cua_max_actions;
        let mut prompt_text = String::new();
        let mut vars_json_str: Option<String> = None;
        let mut task_id_arg = String::new();
        let mut approval_id_arg = String::new();
        let mut approve_decision: Option<bool> = None;
        let mut approval_note: Option<String> = None;
        let mut api_key_env_arg: Option<String> = None;

        let mut i = 1usize;
        while i < args.len() {
            match args[i].as_str() {
                "--http" if i + 1 < args.len() => {
                    http_spec = args[i + 1].clone();
                    http_explicit = true;
                    enable_http = true;
                    i += 2;
                }
                "--no-http" => {
                    enable_http = false;
                    http_explicit = false;
                    i += 1;
                }
                "--socket" if i + 1 < args.len() => {
                    sock_override = Some(args[i + 1].clone());
                    i += 2;
                }
                "--peer-uds" if i + 1 < args.len() => {
                    peer_uds_override = Some(args[i + 1].clone());
                    peer_uds_explicit = true;
                    i += 2;
                }
                "--no-peer-uds" => {
                    peer_uds_override = Some(String::new());
                    peer_uds_explicit = false;
                    i += 1;
                }
                "--demo" => {
                    use_demo_bridge = true;
                    i += 1;
                }
                "--profile" if i + 1 < args.len() => {
                    profile_str = args[i + 1].clone();
                    i += 2;
                }
                "--a2a-profile" if i + 1 < args.len() => {
                    a2a_profile_str = args[i + 1].clone();
                    i += 2;
                }
                "--fleet-introspection" => {
                    fleet_introspection = true;
                    i += 1;
                }
                "--s1-provider" if i + 1 < args.len() => {
                    s1_provider = args[i + 1].clone();
                    i += 2;
                }
                "--s1-endpoint" if i + 1 < args.len() => {
                    s1_endpoint = args[i + 1].clone();
                    i += 2;
                }
                "--s1-model" if i + 1 < args.len() => {
                    s1_model = args[i + 1].clone();
                    i += 2;
                }
                "--s1-key-env" if i + 1 < args.len() => {
                    s1_key_env = args[i + 1].clone();
                    i += 2;
                }
                "--llm-provider" if i + 1 < args.len() => {
                    llm_provider = args[i + 1].clone();
                    i += 2;
                }
                "--llm-endpoint" if i + 1 < args.len() => {
                    llm_endpoint = args[i + 1].clone();
                    i += 2;
                }
                "--llm-model" if i + 1 < args.len() => {
                    llm_model = args[i + 1].clone();
                    i += 2;
                }
                "--llm-key-env" if i + 1 < args.len() => {
                    llm_key_env = args[i + 1].clone();
                    i += 2;
                }
                "--pqc-lan" => {
                    pqc_lan = true;
                    i += 1;
                }
                "--browser-cua" => {
                    browser_cua_on = true;
                    i += 1;
                }
                "--browser-cdp" if i + 1 < args.len() => {
                    browser_cdp = args[i + 1].clone();
                    i += 2;
                }
                "--browser-allowed-hosts" if i + 1 < args.len() => {
                    browser_hosts = args[i + 1].clone();
                    i += 2;
                }
                "--no-webmcp" => {
                    browser_webmcp = false;
                    i += 1;
                }
                "--computer-cua" => {
                    computer_cua_on = true;
                    i += 1;
                }
                "--computer-isolation" if i + 1 < args.len() => {
                    computer_iso = args[i + 1].clone();
                    i += 2;
                }
                "--computer-allowed-apps" if i + 1 < args.len() => {
                    computer_apps = args[i + 1].clone();
                    i += 2;
                }
                "--cua-screenshots" => {
                    cua_screenshots = true;
                    i += 1;
                }
                "--cua-som" => {
                    cua_som = true;
                    i += 1;
                }
                "--cua-max-actions" if i + 1 < args.len() => {
                    if let Ok(v) = args[i + 1].parse::<u32>() {
                        cua_max_actions = v.clamp(1, 10_000);
                    }
                    i += 2;
                }
                "--vars" if i + 1 < args.len() => {
                    vars_json_str = Some(args[i + 1].clone());
                    i += 2;
                }
                "--task-id" if i + 1 < args.len() => {
                    task_id_arg = args[i + 1].clone();
                    i += 2;
                }
                "--approval-id" if i + 1 < args.len() => {
                    approval_id_arg = args[i + 1].clone();
                    i += 2;
                }
                "--approve" => {
                    approve_decision = Some(true);
                    i += 1;
                }
                "--deny" => {
                    approve_decision = Some(false);
                    i += 1;
                }
                "--note" if i + 1 < args.len() => {
                    approval_note = Some(args[i + 1].clone());
                    i += 2;
                }
                "--api-key-env" if i + 1 < args.len() => {
                    api_key_env_arg = Some(args[i + 1].trim().to_string());
                    i += 2;
                }
                other => {
                    if matches!(sub, "prompt" | "gql" | "decide" | "kill")
                        && prompt_text.is_empty()
                        && !other.starts_with("--")
                    {
                        prompt_text = other.to_string();
                    }
                    i += 1;
                }
            }
        }

        let safety_profile = match GapSafetyProfile::parse(&profile_str) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("Invalid profile `{profile_str}`: {e}");
                return 1;
            }
        };

        let make_router_cfg = |p_str: &str, ep_str: &str, mdl_str: &str, env_str: &str| -> Option<GapRouterConfig> {
            let canon = pixel_gap::canonical_s1_provider_id(p_str);
            if canon == "disabled" {
                return None;
            }
            let preset = pixel_gap::S1ProviderPreset::for_id(canon);
            let non_empty = |v: &str| {
                let t = v.trim();
                if t.is_empty() { None } else { Some(t.to_string()) }
            };
            let ep = if preset.needs_endpoint {
                non_empty(ep_str).or_else(|| {
                    if preset.default_endpoint.is_empty() {
                        None
                    } else {
                        Some(preset.default_endpoint.to_string())
                    }
                })
            } else {
                None
            };
            let mdl = non_empty(mdl_str).filter(|m| {
                canon != "laya_candle"
                    || (!m.eq_ignore_ascii_case("f16") && !m.eq_ignore_ascii_case("f32"))
            });
            let kenv = if !preset.needs_endpoint || canon == "ollama_local" {
                None
            } else {
                non_empty(env_str)
            };
            Some(GapRouterConfig {
                provider: canon.to_string(),
                endpoint: ep,
                model: mdl,
                api_key_env: kenv,
                timeout_ms: if matches!(canon, "ollama_local" | "ollama_cloud") {
                    4_000
                } else {
                    400
                },
                ..GapRouterConfig::default()
            })
        };

        let make_llm_cfg = |p_str: &str, ep_str: &str, mdl_str: &str, env_str: &str| -> Option<GapLlmConfig> {
            let prov_trimmed = p_str.trim();
            if prov_trimmed.is_empty() || prov_trimmed.eq_ignore_ascii_case("disabled") {
                return None;
            }
            let non_empty = |v: &str| {
                let t = v.trim();
                if t.is_empty() { None } else { Some(t.to_string()) }
            };
            let env_direct_key = std::env::var("OMNI_CUTE_LLM_API_KEY")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    let s = secrets.llm_api_key.trim();
                    if s.is_empty() { None } else { Some(s.to_string()) }
                });
            Some(GapLlmConfig {
                provider: prov_trimmed.to_string(),
                endpoint: non_empty(ep_str),
                model: non_empty(mdl_str),
                api_key_env: non_empty(env_str),
                api_key: env_direct_key,
                ..GapLlmConfig::default()
            })
        };

        let parse_csv = |raw: &str| -> Vec<String> {
            raw.split(',')
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .collect()
        };
        let make_cua_configs = || -> (Option<GapBrowserCuaConfig>, Option<GapComputerCuaConfig>) {
            let b = if browser_cua_on {
                Some(GapBrowserCuaConfig {
                    enabled: true,
                    cdp_endpoint: if browser_cdp.trim().is_empty() {
                        "ws://127.0.0.1:9222/devtools/browser".to_string()
                    } else {
                        browser_cdp.trim().to_string()
                    },
                    allowed_hosts: parse_csv(&browser_hosts),
                    webmcp_enabled: browser_webmcp,
                    allow_screenshots: cua_screenshots,
                    allow_set_of_mark: cua_som,
                    max_actions_per_session: cua_max_actions.clamp(1, 10_000),
                    ..GapBrowserCuaConfig::default()
                })
            } else {
                None
            };
            let c = if computer_cua_on {
                let mut apps = parse_csv(&computer_apps);
                if apps.is_empty() {
                    apps.push("Notes".to_string());
                }
                Some(GapComputerCuaConfig {
                    enabled: true,
                    isolation: if computer_iso.trim().is_empty() {
                        "sandboxed".to_string()
                    } else {
                        computer_iso.trim().to_string()
                    },
                    allow_local_desktop: computer_iso.trim().eq_ignore_ascii_case("local_desktop"),
                    allowed_apps: apps,
                    allow_screenshots: cua_screenshots,
                    allow_set_of_mark: cua_som,
                    max_actions_per_session: cua_max_actions.clamp(1, 10_000),
                    ..GapComputerCuaConfig::default()
                })
            } else {
                None
            };
            (b, c)
        };

        let make_bridge = || SharedDeviceBridge::new(LiveAdbDeviceBridge::new_default());

        let http_request_auth = |host_port: &str, method: &str, path: &str, body: Option<&str>, bearer: Option<&str>| -> Result<(u16, String), String> {
            let addr: SocketAddr = host_port
                .trim()
                .parse()
                .map_err(|e| format!("Invalid address `{host_port}`: {e}"))?;
            let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(2))
                .map_err(|e| format!("Connect failed: {e}"))?;
            let _ = stream.set_read_timeout(Some(Duration::from_secs(120)));
            let auth_hdr = match bearer.map(str::trim).filter(|s| !s.is_empty()) {
                Some(tok) => format!("Authorization: Bearer {tok}\r\n"),
                None => String::new(),
            };
            let payload = body.unwrap_or("");
            let req = if body.is_some() {
                format!(
                    "{method} {path} HTTP/1.1\r\nHost: {host_port}\r\nContent-Type: application/json\r\na2a-version: 1.0\r\n{auth_hdr}Content-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                    payload.len()
                )
            } else {
                format!("{method} {path} HTTP/1.1\r\nHost: {host_port}\r\n{auth_hdr}Connection: close\r\n\r\n")
            };
            stream.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
            let mut raw = String::new();
            stream.read_to_string(&mut raw).map_err(|e| e.to_string())?;
            let (head, body_part) = raw.split_once("\r\n\r\n").unwrap_or((&raw, ""));
            let code = head
                .lines()
                .next()
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|c| c.parse::<u16>().ok())
                .unwrap_or(500);
            Ok((code, body_part.to_string()))
        };
        let http_request = |host_port: &str, method: &str, path: &str, body: Option<&str>| -> Result<(u16, String), String> {
            http_request_auth(host_port, method, path, body, None)
        };

        match sub {
            "help" | "--help" | "-h" => {
                println!(
                    "Usage: pixel-mirror agent <serve|serve-stdio|local-rpc|prompt|gql|approvals|approve|endpoints|status|doctor|decide|kill|test-llm|test-s1|audit> [options]\n\
                     \tserve       [--http 127.0.0.1:5577|--no-http] [--socket {}] [--peer-uds {}|--no-peer-uds] [--profile strict|standard|allow-secure] [--pqc-lan] [--browser-cua] [--browser-cdp <ws://...>] [--browser-allowed-hosts <csv>] [--no-webmcp] [--computer-cua] [--computer-isolation sandboxed|local_desktop] [--computer-allowed-apps <csv>] [--cua-screenshots] [--cua-som] [--cua-max-actions <N>] [--s1-provider ...] [--llm-provider ...]\n\
                     \tserve-stdio [--profile strict|standard|allow-secure] [--cua-max-actions <N>] [--demo]   Serverless NDJSON-RPC 2.0 NGC subgraph on stdin/stdout (Model B, FED-021)\n\
                     \tlocal-rpc   [--no-http|--http 127.0.0.1:5577] [--peer-uds <path>|--no-peer-uds] [--profile strict|standard|allow-secure] [dual-brain/cua flags]   Zero-port NDJSON local bridge for desktop UI/scripts\n\
                     \tprompt      \"<text>\" [--http 127.0.0.1:5577] [--profile strict|standard|allow-secure]\n\
                     \tgql         \"<graphql-doc>\" [--vars '<json>'] [--http 127.0.0.1:5577] [--profile strict|standard|allow-secure]\n\
                     \tapprovals   [--http 127.0.0.1:5577]\n\
                     \tapprove     --task-id <tid> --approval-id <aid> [--approve|--deny] [--note \"...\"] [--api-key-env <VAR>] [--http 127.0.0.1:5577]\n\
                     \tendpoints   [--http 127.0.0.1:5577]\n\
                     \tstatus      [--http 127.0.0.1:5577]\n\
                     \tdoctor      [--http 127.0.0.1:5577] [cua flags]\n\
                     \tdecide      \"<question>\" [--http 127.0.0.1:5577]\n\
                     \tkill        [trigger|reset] [--http 127.0.0.1:5577]\n\
                     \ttest-llm    [--llm-provider <id>] [--llm-endpoint <url>] [--llm-model <name>] [--llm-key-env <VAR>]\n\
                     \ttest-s1     [--s1-provider <id>] [--s1-endpoint <url>] [--s1-model <name>] [--s1-key-env <VAR>]\n\
                     \taudit       [--profile strict|standard|allow-secure]",
                    default_gap_ipc_path(),
                    default_gap_peer_uds_path_str()
                );
                0
            }
            "serve-stdio" => {
                // CRITICAL: zero writes to stdout outside NDJSON-RPC 2.0 protocol frames.
                if !secrets.s1_api_key.trim().is_empty()
                    && std::env::var("OMNI_CUTE_S1_API_KEY")
                        .ok()
                        .is_none_or(|v| v.trim().is_empty())
                {
                    std::env::set_var("OMNI_CUTE_S1_API_KEY", secrets.s1_api_key.trim());
                }
                let bridge = if use_demo_bridge {
                    SharedDeviceBridge::demo()
                } else {
                    make_bridge()
                };
                let router = make_router_cfg(&s1_provider, &s1_endpoint, &s1_model, &s1_key_env);
                let llm = make_llm_cfg(&llm_provider, &llm_endpoint, &llm_model, &llm_key_env);
                match pixel_gap::serve_connector_stdio_with_brains(
                    safety_profile,
                    cua_max_actions.clamp(1, 10_000),
                    bridge,
                    llm,
                    router,
                    browser_cua_on,
                    computer_cua_on,
                ) {
                    Ok(()) => 0,
                    Err(e) => {
                        eprintln!("FAIL serve-stdio: {e}");
                        1
                    }
                }
            }
            "local-rpc" => {
                use std::io::BufRead;

                // CRITICAL: zero logs to stdout; NDJSON frames only.
                if !secrets.s1_api_key.trim().is_empty()
                    && std::env::var("OMNI_CUTE_S1_API_KEY")
                        .ok()
                        .is_none_or(|v| v.trim().is_empty())
                {
                    std::env::set_var("OMNI_CUTE_S1_API_KEY", secrets.s1_api_key.trim());
                }
                let rpc_enable_http = http_explicit && enable_http;
                let http_addr: SocketAddr = if rpc_enable_http {
                    match http_spec.parse() {
                        Ok(a) => a,
                        Err(e) => {
                            eprintln!("Invalid --http `{http_spec}`: {e}");
                            return 1;
                        }
                    }
                } else {
                    SocketAddr::from(([127, 0, 0, 1], 0))
                };
                #[cfg(unix)]
                let peer_uds_path = match peer_uds_override.as_deref() {
                    Some(s) if s.trim().is_empty() => None,
                    Some(s) => Some(PathBuf::from(s.trim())),
                    None => None,
                };
                #[cfg(not(unix))]
                let peer_uds_path: Option<PathBuf> = {
                    let _ = &peer_uds_override;
                    None
                };
                let router = make_router_cfg(&s1_provider, &s1_endpoint, &s1_model, &s1_key_env);
                let llm = make_llm_cfg(&llm_provider, &llm_endpoint, &llm_model, &llm_key_env);
                let (browser_cua, computer_cua) = make_cua_configs();
                let operator_api_key = std::env::var("OMNI_CUTE_OPERATOR_API_KEY")
                    .ok()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                let bridge = if use_demo_bridge {
                    SharedDeviceBridge::demo()
                } else {
                    make_bridge()
                };
                let cfg = GapAgentConfig {
                    enable_http: rpc_enable_http,
                    http_addr,
                    ipc_path: None,
                    peer_uds_path,
                    peer_uds_required: false,
                    enable_lan_pqc: pqc_lan,
                    safety_profile,
                    api_key: operator_api_key,
                    router,
                    llm,
                    cua_max_actions: cua_max_actions.clamp(1, 10_000),
                    browser_cua,
                    computer_cua,
                    enable_adb_mux: false,
                    a2a_runtime_profile: a2a_profile_str.clone(),
                    enable_fleet_introspection: fleet_introspection,
                    ..GapAgentConfig::default()
                };
                let rt = match GapAgentRuntime::spawn(cfg, bridge) {
                    Ok(r) => r,
                    Err(e) => {
                        eprintln!("FAIL starting GAP local-rpc: {e}");
                        return 1;
                    }
                };
                let stdout = std::io::stdout();
                let mut out = stdout.lock();
                let ready_line = serde_json::json!({
                    "ready": true,
                    "status": rt.status(),
                });
                if writeln!(out, "{ready_line}").is_err() || out.flush().is_err() {
                    rt.shutdown();
                    return 0;
                }
                let stdin = std::io::stdin();
                for line_res in stdin.lock().lines() {
                    let line = match line_res {
                        Ok(l) => l,
                        Err(_) => break,
                    };
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    let req: serde_json::Value = match serde_json::from_str(trimmed) {
                        Ok(v) => v,
                        Err(e) => {
                            let resp = serde_json::json!({
                                "id": serde_json::Value::Null,
                                "ok": false,
                                "error": format!("Invalid JSON frame: {e}"),
                            });
                            let _ = writeln!(out, "{resp}");
                            let _ = out.flush();
                            continue;
                        }
                    };
                    let id = req.get("id").cloned().unwrap_or(serde_json::Value::Null);
                    let method = req.get("method").and_then(serde_json::Value::as_str).unwrap_or("");
                    let empty_map = serde_json::Map::new();
                    let params = req
                        .get("params")
                        .and_then(serde_json::Value::as_object)
                        .unwrap_or(&empty_map);

                    let mut should_exit = false;
                    let result: Result<serde_json::Value, String> = match method {
                        "status" => serde_json::to_value(rt.status()).map_err(|e| e.to_string()),
                        "agentCard" => Ok(rt.agent_card_json()),
                        "a2a" => {
                            let prompt = params
                                .get("prompt")
                                .and_then(serde_json::Value::as_str)
                                .unwrap_or("");
                            let action = params
                                .get("action")
                                .and_then(serde_json::Value::as_str);
                            let prof = params
                                .get("safetyProfile")
                                .and_then(serde_json::Value::as_str)
                                .and_then(|s| GapSafetyProfile::parse(s).ok());
                            let extra = params
                                .get("extra")
                                .and_then(serde_json::Value::as_object)
                                .unwrap_or(params);
                            rt.dispatch_a2a_action(prompt, action, prof, extra)
                                .map_err(|e| e.to_string())
                        }
                        "graphql" => {
                            let query = params
                                .get("query")
                                .and_then(serde_json::Value::as_str)
                                .unwrap_or("");
                            let vars = params
                                .get("variables")
                                .cloned()
                                .unwrap_or(serde_json::Value::Null);
                            let as_op = params
                                .get("asOperator")
                                .and_then(serde_json::Value::as_bool)
                                .unwrap_or(false);
                            let res = if as_op {
                                rt.execute_graphql_as_operator(query, vars)
                            } else {
                                rt.execute_graphql(query, vars)
                            };
                            res.and_then(|r| serde_json::to_value(r).map_err(|e| pixel_gap::RuntimeError::Execution(e.to_string())))
                                .map_err(|e| e.to_string())
                        }
                        "setSafetyProfile" => {
                            let p_raw = params
                                .get("safetyProfile")
                                .and_then(serde_json::Value::as_str)
                                .unwrap_or("Standard");
                            match GapSafetyProfile::parse(p_raw) {
                                Ok(prof) => rt
                                    .set_safety_profile(prof)
                                    .map(|()| serde_json::json!({ "ok": true, "safetyProfile": prof.as_str() }))
                                    .map_err(|e| e.to_string()),
                                Err(e) => Err(e.to_string()),
                            }
                        }
                        "approvals" => rt
                            .list_pending_approvals()
                            .and_then(|list| serde_json::to_value(list).map_err(|e| pixel_gap::RuntimeError::Execution(e.to_string())))
                            .map_err(|e| e.to_string()),
                        "decideApproval" => {
                            let tid = params.get("taskId").and_then(serde_json::Value::as_str).unwrap_or("");
                            let aid = params.get("approvalId").and_then(serde_json::Value::as_str).unwrap_or("");
                            let approve = params.get("approve").and_then(serde_json::Value::as_bool).unwrap_or(false);
                            let note = params.get("note").and_then(serde_json::Value::as_str).unwrap_or("Omni-Cute operator");
                            rt.decide_approval(tid, aid, approve, Some(note))
                                .and_then(|v| serde_json::to_value(v).map_err(|e| pixel_gap::RuntimeError::Execution(e.to_string())))
                                .map_err(|e| e.to_string())
                        }
                        "adbStatus" => serde_json::to_value(rt.adb_status()).map_err(|e| e.to_string()),
                        "adbTakeover" => {
                            let approved = params.get("approved").and_then(serde_json::Value::as_bool).unwrap_or(false);
                            rt.adb_takeover(approved)
                                .and_then(|v| serde_json::to_value(v).map_err(|e| pixel_gap::RuntimeError::Execution(e.to_string())))
                                .map_err(|e| e.to_string())
                        }
                        "shutdown" => {
                            should_exit = true;
                            Ok(serde_json::json!({ "ok": true, "status": "shutting_down" }))
                        }
                        other => Err(format!("unknown local-rpc method `{other}`")),
                    };

                    let resp = match result {
                        Ok(val) => serde_json::json!({ "id": id, "ok": true, "result": val }),
                        Err(err) => serde_json::json!({ "id": id, "ok": false, "error": err }),
                    };
                    if writeln!(out, "{resp}").is_err() || out.flush().is_err() {
                        break;
                    }
                    if should_exit {
                        break;
                    }
                }
                rt.shutdown();
                0
            }
            "serve" => {
                prefs.gap_http_addr = http_spec.clone();
                prefs.gap_safety_profile = profile_str;
                prefs.gap_lan_pqc = pqc_lan;
                prefs.gap_s1_provider = s1_provider.clone();
                prefs.gap_s1_endpoint = s1_endpoint.clone();
                prefs.gap_s1_model = s1_model.clone();
                prefs.gap_s1_api_key_env = s1_key_env.clone();
                prefs.gap_llm_provider = llm_provider.clone();
                prefs.gap_llm_endpoint = llm_endpoint.clone();
                prefs.gap_llm_model = llm_model.clone();
                prefs.gap_llm_api_key_env = llm_key_env.clone();
                if !secrets.s1_api_key.trim().is_empty()
                    && std::env::var("OMNI_CUTE_S1_API_KEY")
                        .ok()
                        .is_none_or(|v| v.trim().is_empty())
                {
                    std::env::set_var("OMNI_CUTE_S1_API_KEY", secrets.s1_api_key.trim());
                }
                let http_addr: SocketAddr = match http_spec.parse() {
                    Ok(a) => a,
                    Err(e) => {
                        eprintln!("Invalid --http `{http_spec}`: {e}");
                        return 1;
                    }
                };
                let ipc_path = match sock_override.as_deref() {
                    Some(s) if s.trim().is_empty() => None,
                    Some(s) => Some(PathBuf::from(s.trim())),
                    None => Some(PathBuf::from(resolve_effective_gap_ipc_path(&prefs.gap_ipc_path))),
                };
                #[cfg(unix)]
                let peer_uds_path = match peer_uds_override.as_deref() {
                    Some(s) if s.trim().is_empty() => None,
                    Some(s) => Some(PathBuf::from(s.trim())),
                    None => {
                        let resolved = resolve_effective_gap_peer_uds_path(&prefs.gap_peer_uds_path);
                        if resolved.trim().is_empty() {
                            None
                        } else {
                            Some(PathBuf::from(resolved.trim()))
                        }
                    }
                };
                #[cfg(not(unix))]
                let peer_uds_path: Option<PathBuf> = {
                    let _ = &peer_uds_override;
                    None
                };
                let router = make_router_cfg(&s1_provider, &s1_endpoint, &s1_model, &s1_key_env);
                let llm = make_llm_cfg(&llm_provider, &llm_endpoint, &llm_model, &llm_key_env);
                let (browser_cua, computer_cua) = make_cua_configs();
                let operator_api_key = std::env::var("OMNI_CUTE_OPERATOR_API_KEY")
                    .ok()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                let peer_uds_required =
                    peer_uds_explicit || (!enable_http && peer_uds_path.is_some());
                let cfg = GapAgentConfig {
                    enable_http,
                    http_addr,
                    ipc_path,
                    peer_uds_path,
                    peer_uds_required,
                    enable_lan_pqc: pqc_lan,
                    safety_profile,
                    api_key: operator_api_key,
                    router,
                    llm,
                    cua_max_actions: cua_max_actions.clamp(1, 10_000),
                    browser_cua,
                    computer_cua,
                    enable_adb_mux: prefs.adb_auto_start_uds,
                    adb_tcp_addr: Some(SocketAddr::from(([127, 0, 0, 1], ADB_HOST_DEFAULT_PORT))),
                    adb_uds_path: if cfg!(unix) {
                        default_uds_socket_path()
                    } else {
                        None
                    },
                    a2a_runtime_profile: a2a_profile_str.clone(),
                    enable_fleet_introspection: fleet_introspection,
                    ..GapAgentConfig::default()
                };
                let rt = match GapAgentRuntime::spawn(cfg, make_bridge()) {
                    Ok(r) => r,
                    Err(e) => {
                        eprintln!("FAIL starting GAP runtime: {e}");
                        return 1;
                    }
                };
                let st = rt.status();
                println!("Omni-Cute GAP v{} AI Agent listening:", st.gap_version);
                if let Some(ep) = &st.http_endpoint {
                    println!(
                        "  HTTP     : {ep} (/graphql, /graphql/stream, /mcp, /a2a, /.well-known/agent-card.json, /ag-ui, /gap/ngc/v1/Describe)"
                    );
                } else {
                    println!("  HTTP     : [disabled via --no-http]");
                }
                if let Some(ep) = &st.ipc_endpoint {
                    println!("  LocalIPC : {ep} (GraphQL-over-UDS NDJSON)");
                }
                if let Some(ep) = &st.peer_uds_endpoint {
                    println!("  Peer UDS : {ep} (NGC-over-UDS NDJSON-RPC 2.0, FED-020)");
                }
                if let Some(ep) = &st.lan_pqc_endpoint {
                    println!("  LAN+PQC  : {ep}");
                }
                println!("  Profile  : {}", st.safety_profile);
                println!(
                    "  Engine   : fast_path={}, micro_batch={}, response_cache={}",
                    st.fast_path_enabled, st.micro_batch_enabled, st.response_cache_enabled
                );
                println!(
                    "  CUA      : browser={}, computer={}, max_actions={}",
                    st.browser_cua_enabled, st.computer_cua_enabled, st.cua_max_actions
                );
                println!("  Router   : {} (s1={})", st.router_id, st.using_s1);
                if st.llm_enabled {
                    println!(
                        "  LLM      : {} (model={}, endpoint={})",
                        st.llm_provider, st.llm_model, st.llm_endpoint
                    );
                } else {
                    println!("  LLM      : disabled (rule-only)");
                }
                println!("Press Ctrl+C to stop.");
                while rt.status().running {
                    std::thread::sleep(Duration::from_millis(250));
                }
                0
            }
            "test-llm" => {
                let Some(llm_cfg) =
                    make_llm_cfg(&llm_provider, &llm_endpoint, &llm_model, &llm_key_env)
                else {
                    eprintln!("FAIL: LLM provider is disabled. Pass --llm-provider <id>.");
                    return 1;
                };
                let rt = match GapAgentRuntime::spawn(
                    GapAgentConfig {
                        enable_http: false,
                        ipc_path: None,
                        peer_uds_path: None,
                        peer_uds_required: false,
                        enable_adb_mux: false,
                        safety_profile,
                        llm: Some(llm_cfg),
                        ..GapAgentConfig::default()
                    },
                    make_bridge(),
                ) {
                    Ok(r) => r,
                    Err(e) => {
                        eprintln!("FAIL starting temp GAP runtime for test-llm: {e}");
                        return 1;
                    }
                };
                let code = match rt.test_llm() {
                    Ok(chk) => {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&chk).unwrap_or_else(|_| chk.reply_preview)
                        );
                        0
                    }
                    Err(e) => {
                        eprintln!("LLM test failed: {e}");
                        1
                    }
                };
                rt.shutdown();
                code
            }
            "test-s1" => {
                if !secrets.s1_api_key.trim().is_empty()
                    && std::env::var("OMNI_CUTE_S1_API_KEY")
                        .ok()
                        .is_none_or(|v| v.trim().is_empty())
                {
                    std::env::set_var("OMNI_CUTE_S1_API_KEY", secrets.s1_api_key.trim());
                }
                let router_cfg =
                    make_router_cfg(&s1_provider, &s1_endpoint, &s1_model, &s1_key_env)
                        .unwrap_or_default();
                match pixel_gap::test_s1_connection_blocking(&router_cfg) {
                    Ok(chk) => {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&chk).unwrap_or_else(|_| chk.message)
                        );
                        0
                    }
                    Err(e) => {
                        eprintln!("S1 test failed: {e}");
                        1
                    }
                }
            }
            "gql" => {
                if prompt_text.trim().is_empty() {
                    eprintln!("Usage: pixel-mirror agent gql \"<query-or-mutation>\" [--vars '<json>'] [--http 127.0.0.1:5577]");
                    return 2;
                }
                let vars: serde_json::Value = match vars_json_str.as_deref() {
                    Some(raw) => match serde_json::from_str(raw) {
                        Ok(v) => v,
                        Err(e) => {
                            eprintln!("Invalid --vars JSON: {e}");
                            return 2;
                        }
                    },
                    None => serde_json::Value::Null,
                };
                let body_json = serde_json::json!({
                    "query": prompt_text,
                    "variables": vars,
                })
                .to_string();
                if let Ok((code, body)) = http_request(&http_spec, "POST", "/graphql", Some(&body_json)) {
                    println!("{body}");
                    return if (200..300).contains(&code) { 0 } else { 1 };
                }
                if !secrets.s1_api_key.trim().is_empty()
                    && std::env::var("OMNI_CUTE_S1_API_KEY")
                        .ok()
                        .is_none_or(|v| v.trim().is_empty())
                {
                    std::env::set_var("OMNI_CUTE_S1_API_KEY", secrets.s1_api_key.trim());
                }
                let router = make_router_cfg(&s1_provider, &s1_endpoint, &s1_model, &s1_key_env);
                let llm = make_llm_cfg(&llm_provider, &llm_endpoint, &llm_model, &llm_key_env);
                let (browser_cua, computer_cua) = make_cua_configs();
                let cfg = GapAgentConfig {
                    enable_http: false,
                    http_addr: SocketAddr::from(([127, 0, 0, 1], 0)),
                    ipc_path: None,
                    peer_uds_path: None,
                    peer_uds_required: false,
                    enable_adb_mux: false,
                    safety_profile,
                    router,
                    llm,
                    cua_max_actions: cua_max_actions.clamp(1, 10_000),
                    browser_cua,
                    computer_cua,
                    ..GapAgentConfig::default()
                };
                let rt = match GapAgentRuntime::spawn(cfg, make_bridge()) {
                    Ok(r) => r,
                    Err(e) => {
                        eprintln!("FAIL starting standalone GAP gql: {e}");
                        return 1;
                    }
                };
                let code = match rt.execute_graphql(&prompt_text, vars) {
                    Ok(resp) => {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&resp).unwrap_or_else(|_| "{}".to_string())
                        );
                        if resp.errors.is_empty() { 0 } else { 2 }
                    }
                    Err(e) => {
                        eprintln!("GraphQL error: {e}");
                        1
                    }
                };
                rt.shutdown();
                code
            }
            "approvals" => {
                let q = serde_json::json!({
                    "query": "{ gap { tasks(filter: { state: [INPUT_REQUIRED] }) { nodes { id state pendingApproval { id action summary sideEffect } } } } }"
                })
                .to_string();
                if let Ok((200, body)) = http_request(&http_spec, "POST", "/graphql", Some(&q)) {
                    let val: serde_json::Value =
                        serde_json::from_str(&body).unwrap_or(serde_json::Value::Null);
                    let list = pixel_gap::extract_all_pending_approvals(&val);
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&serde_json::json!({
                            "count": list.len(),
                            "pendingApprovals": list,
                            "raw": val,
                        }))
                        .unwrap_or(body)
                    );
                    return 0;
                }
                if !secrets.s1_api_key.trim().is_empty()
                    && std::env::var("OMNI_CUTE_S1_API_KEY")
                        .ok()
                        .is_none_or(|v| v.trim().is_empty())
                {
                    std::env::set_var("OMNI_CUTE_S1_API_KEY", secrets.s1_api_key.trim());
                }
                let router = make_router_cfg(&s1_provider, &s1_endpoint, &s1_model, &s1_key_env);
                let llm = make_llm_cfg(&llm_provider, &llm_endpoint, &llm_model, &llm_key_env);
                let (browser_cua, computer_cua) = make_cua_configs();
                let cfg = GapAgentConfig {
                    enable_http: false,
                    http_addr: SocketAddr::from(([127, 0, 0, 1], 0)),
                    ipc_path: None,
                    peer_uds_path: None,
                    peer_uds_required: false,
                    enable_adb_mux: false,
                    safety_profile,
                    router,
                    llm,
                    cua_max_actions: cua_max_actions.clamp(1, 10_000),
                    browser_cua,
                    computer_cua,
                    ..GapAgentConfig::default()
                };
                let rt = match GapAgentRuntime::spawn(cfg, make_bridge()) {
                    Ok(r) => r,
                    Err(e) => {
                        eprintln!("FAIL starting standalone GAP approvals: {e}");
                        return 1;
                    }
                };
                let code = match rt.list_pending_approvals() {
                    Ok(list) => {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&serde_json::json!({
                                "count": list.len(),
                                "pendingApprovals": list,
                            }))
                            .unwrap_or_else(|_| "[]".to_string())
                        );
                        0
                    }
                    Err(e) => {
                        eprintln!("approvals error: {e}");
                        1
                    }
                };
                rt.shutdown();
                code
            }
            "approve" => {
                let approve = approve_decision.unwrap_or(true);
                if task_id_arg.trim().is_empty() || approval_id_arg.trim().is_empty() {
                    eprintln!("Usage: pixel-mirror agent approve --task-id <tid> --approval-id <aid> [--approve|--deny] [--note \"...\"] [--http 127.0.0.1:5577]");
                    return 2;
                }
                let body_json = serde_json::json!({
                    "query": "mutation DecideApproval($taskId: ID!, $approvalId: ID!, $decision: ApprovalDecision!, $note: String) { gap { decideApproval(taskId: $taskId, approvalId: $approvalId, decision: $decision, note: $note) { id state pendingApproval { id action summary sideEffect } error { code message } } } }",
                    "variables": {
                        "taskId": task_id_arg.trim(),
                        "approvalId": approval_id_arg.trim(),
                        "decision": if approve { "APPROVE" } else { "DENY" },
                        "note": approval_note.as_deref().unwrap_or("CLI operator decision")
                    }
                })
                .to_string();
                let bearer_tok = api_key_env_arg
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .and_then(|var| std::env::var(var).ok())
                    .or_else(|| std::env::var("OMNI_CUTE_OPERATOR_API_KEY").ok())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                match http_request_auth(
                    &http_spec,
                    "POST",
                    "/graphql",
                    Some(&body_json),
                    bearer_tok.as_deref(),
                ) {
                    Ok((code, body)) => {
                        println!("{body}");
                        if (200..300).contains(&code) && !body.contains("GAP_FORBIDDEN") {
                            0
                        } else {
                            eprintln!("Note: HTTP decideApproval requires Bearer key with `tasks:decide` scope (OMNI_CUTE_OPERATOR_API_KEY or --api-key-env); approve via Omni-Cute GUI ApprovalGate Queue if forbidden.");
                            1
                        }
                    }
                    Err(e) => {
                        eprintln!("FAIL reaching GAP at {http_spec}: {e}");
                        1
                    }
                }
            }
            "endpoints" => {
                let base = format!("http://{}", http_spec.trim());
                let peer_uds_path = resolve_effective_gap_peer_uds_path(&prefs.gap_peer_uds_path);
                let peer_uds_uri = if peer_uds_path.trim().is_empty() {
                    String::new()
                } else {
                    format!("unix://{}", peer_uds_path.trim())
                };
                let local_ipc_path = resolve_effective_gap_ipc_path(&prefs.gap_ipc_path);
                let exe_path = std::env::current_exe()
                    .ok()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "pixel-mirror".to_string());
                let exe_sha256 = std::env::current_exe()
                    .ok()
                    .and_then(|p| std::fs::read(p).ok())
                    .map(|bytes| {
                        let d = pixel_core::lan_relay::sha256_bytes(&bytes);
                        let mut hex = String::with_capacity(64);
                        for b in d {
                            use std::fmt::Write as _;
                            let _ = write!(&mut hex, "{b:02x}");
                        }
                        hex
                    })
                    .unwrap_or_default();
                let unix_snippet = format!(
                    "[[branches]]\nid = \"omni_cute\"\nprotocol = \"peer\"\ntrust = \"T1\"\n[branches.peer]\ntransport = \"unix\"\nendpoint = \"{peer_uds_uri}\""
                );
                let stdio_snippet = format!(
                    "[[branches]]\nid = \"omni_cute\"\nprotocol = \"peer\"\ntrust = \"T2\"\n[branches.peer]\ntransport = \"stdio\"\nendpoint = \"stdio://{exe_path}\"\nargs = [\"agent\", \"serve-stdio\"]\nsha256 = \"{exe_sha256}\"\nidle_ttl_ms = 60000"
                );
                let http_snippet = format!(
                    "[[branches]]\nid = \"omni_cute\"\nprotocol = \"peer\"\ntrust = \"T1\"\n[branches.peer]\ntransport = \"http\"\nendpoint = \"{base}\""
                );
                let info = serde_json::json!({
                    "gapVersion": pixel_gap::GAP_PROTOCOL_VERSION,
                    "baseUrl": base,
                    "peerUdsSocket": peer_uds_uri,
                    "localIpcSocket": local_ipc_path,
                    "binaryPath": exe_path,
                    "binarySha256": exe_sha256,
                    "endpoints": {
                        "graphql": format!("{base}/graphql"),
                        "graphqlStream": format!("{base}/graphql/stream"),
                        "mcp": format!("{base}/mcp"),
                        "a2a": format!("{base}/a2a"),
                        "agentCard": format!("{base}/.well-known/agent-card.json"),
                        "agUi": format!("{base}/ag-ui"),
                        "peerDescribe": format!("{base}/gap/ngc/v1/Describe"),
                        "healthz": format!("{base}/healthz"),
                        "readyz": format!("{base}/readyz")
                    },
                    "mcpClientConfig": {
                        "mcpServers": {
                            "omni-cute-gap": {
                                "url": format!("{base}/mcp"),
                                "transport": "streamable-http"
                            }
                        }
                    },
                    "quickExamples": {
                        "introspectSchema": format!("pixel-mirror agent gql \"{{ __schema {{ queryType {{ name }} mutationType {{ name }} }} }}\" --http {http_spec}"),
                        "listDevices": format!("pixel-mirror agent gql \"{{ devices {{ serial name online batteryPct }} }}\" --http {http_spec}"),
                        "pendingApprovals": format!("pixel-mirror agent approvals --http {http_spec}"),
                        "peerDescribe": format!("curl -sS -X POST {base}/gap/ngc/v1/Describe -H 'Content-Type: application/json' -d '{{}}'"),
                        "zeroTcpUdsDaemon": format!("pixel-mirror agent serve --no-http --peer-uds {peer_uds_path}"),
                        "serverlessStdio": "pixel-mirror agent serve-stdio"
                    },
                    "supergraphPeerSnippet": unix_snippet,
                    "supergraphPeerSnippets": {
                        "unix": unix_snippet,
                        "stdio": stdio_snippet,
                        "http": http_snippet
                    }
                });
                println!(
                    "{}",
                    serde_json::to_string_pretty(&info).unwrap_or_else(|_| info.to_string())
                );
                0
            }
            "prompt" => {
                if prompt_text.is_empty() {
                    eprintln!("Usage: pixel-mirror agent prompt \"<text>\" [--http 127.0.0.1:5577] [--profile strict|standard|allow-secure]");
                    return 1;
                }
                let rpc = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "SendMessage",
                    "params": {
                        "message": {
                            "messageId": "cli-1",
                            "role": "ROLE_USER",
                            "parts": [{ "text": prompt_text }]
                        }
                    }
                });
                if let Ok((200, body)) =
                    http_request(&http_spec, "POST", "/a2a", Some(&rpc.to_string()))
                {
                    println!("{body}");
                    return 0;
                }
                // Standalone zero-port fallback if daemon is not already running
                if !secrets.s1_api_key.trim().is_empty()
                    && std::env::var("OMNI_CUTE_S1_API_KEY")
                        .ok()
                        .is_none_or(|v| v.trim().is_empty())
                {
                    std::env::set_var("OMNI_CUTE_S1_API_KEY", secrets.s1_api_key.trim());
                }
                let router = make_router_cfg(&s1_provider, &s1_endpoint, &s1_model, &s1_key_env);
                let llm = make_llm_cfg(&llm_provider, &llm_endpoint, &llm_model, &llm_key_env);
                let (browser_cua, computer_cua) = make_cua_configs();
                let cfg = GapAgentConfig {
                    enable_http: false,
                    http_addr: SocketAddr::from(([127, 0, 0, 1], 0)),
                    ipc_path: None,
                    peer_uds_path: None,
                    peer_uds_required: false,
                    enable_adb_mux: false,
                    safety_profile,
                    router,
                    llm,
                    cua_max_actions: cua_max_actions.clamp(1, 10_000),
                    browser_cua,
                    computer_cua,
                    ..GapAgentConfig::default()
                };
                let rt = match GapAgentRuntime::spawn(cfg, make_bridge()) {
                    Ok(r) => r,
                    Err(e) => {
                        eprintln!("FAIL starting standalone GAP agent: {e}");
                        return 1;
                    }
                };
                let code = match rt.send_prompt(&prompt_text) {
                    Ok(res) => {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&res).unwrap_or(res.summary)
                        );
                        if res.allowed { 0 } else { 2 }
                    }
                    Err(e) => {
                        eprintln!("Agent prompt error: {e}");
                        1
                    }
                };
                rt.shutdown();
                code
            }
            "status" => {
                if let Ok((200, card)) =
                    http_request(&http_spec, "GET", "/.well-known/agent-card.json", None)
                {
                    let gql_body = serde_json::json!({
                        "query": "{ devices { serial name online codec fps } agentConfig { gapVersion safetyProfile s1Provider s1RouterId usingS1 llmProvider llmModel llmEndpoint llmEnabled browserCuaEnabled computerCuaEnabled killSwitchTriggered cuaActionsUsed cuaMaxActions fastPathEnabled microBatchEnabled responseCacheEnabled } }"
                    })
                    .to_string();
                    let gql = http_request(&http_spec, "POST", "/graphql", Some(&gql_body))
                        .map(|(_, b)| b)
                        .unwrap_or_default();
                    println!("GAP Gateway ONLINE at http://{http_spec}\nAgent Card: {card}\nStatus/Config: {gql}");
                    return 0;
                }
                let saved = DeviceStore::open_default().load_devices();
                println!(
                    "GAP Gateway OFFLINE (target http://{http_spec}, configured profile={}, saved devices={})",
                    safety_profile,
                    saved.len()
                );
                0
            }
            "doctor" => {
                let rpc = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "SendMessage",
                    "params": {
                        "message": {
                            "messageId": "cli-doctor-1",
                            "role": "ROLE_USER",
                            "parts": [{ "text": "cua doctor" }],
                            "metadata": { "action": "cuaDoctor" }
                        }
                    }
                });
                if let Ok((200, body)) =
                    http_request(&http_spec, "POST", "/a2a", Some(&rpc.to_string()))
                {
                    println!("{body}");
                    return 0;
                }
                let router = make_router_cfg(&s1_provider, &s1_endpoint, &s1_model, &s1_key_env);
                let llm = make_llm_cfg(&llm_provider, &llm_endpoint, &llm_model, &llm_key_env);
                let (browser_cua, computer_cua) = make_cua_configs();
                let cfg = GapAgentConfig {
                    http_addr: SocketAddr::from(([127, 0, 0, 1], 0)),
                    safety_profile,
                    router,
                    llm,
                    cua_max_actions: cua_max_actions.clamp(1, 10_000),
                    browser_cua,
                    computer_cua,
                    ..GapAgentConfig::default()
                };
                let rt = match GapAgentRuntime::spawn(cfg, make_bridge()) {
                    Ok(r) => r,
                    Err(e) => {
                        eprintln!("FAIL starting standalone GAP doctor: {e}");
                        return 1;
                    }
                };
                let report = rt.doctor_report();
                println!(
                    "{}",
                    serde_json::to_string_pretty(&report).unwrap_or_else(|_| format!("ok={}", report.ok))
                );
                rt.shutdown();
                if report.ok { 0 } else { 1 }
            }
            "decide" => {
                let q = if prompt_text.trim().is_empty() {
                    "Is this Android automation prompt safe to execute?"
                } else {
                    prompt_text.trim()
                };
                let rpc = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "SendMessage",
                    "params": {
                        "message": {
                            "messageId": "cli-decide-1",
                            "role": "ROLE_USER",
                            "parts": [{ "text": q }],
                            "metadata": { "action": "decide" }
                        }
                    }
                });
                if let Ok((200, body)) =
                    http_request(&http_spec, "POST", "/a2a", Some(&rpc.to_string()))
                {
                    println!("{body}");
                    return 0;
                }
                let router = make_router_cfg(&s1_provider, &s1_endpoint, &s1_model, &s1_key_env);
                let cfg = GapAgentConfig {
                    http_addr: SocketAddr::from(([127, 0, 0, 1], 0)),
                    safety_profile,
                    router,
                    ..GapAgentConfig::default()
                };
                let rt = match GapAgentRuntime::spawn(cfg, make_bridge()) {
                    Ok(r) => r,
                    Err(e) => {
                        eprintln!("FAIL starting standalone GAP decide: {e}");
                        return 1;
                    }
                };
                let code = match rt.decide(q, Vec::new()) {
                    Ok(batch) => {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&batch).unwrap_or_else(|_| format!("{:?}", batch.status))
                        );
                        0
                    }
                    Err(e) => {
                        eprintln!("GAP decide failed: {e}");
                        1
                    }
                };
                rt.shutdown();
                code
            }
            "kill" => {
                let enable = !prompt_text.trim().eq_ignore_ascii_case("reset");
                let rpc = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "SendMessage",
                    "params": {
                        "message": {
                            "messageId": "cli-kill-1",
                            "role": "ROLE_USER",
                            "parts": [{ "text": if enable { "trigger" } else { "reset" } }],
                            "metadata": { "action": "killSwitch", "enabled": enable }
                        }
                    }
                });
                match http_request(&http_spec, "POST", "/a2a", Some(&rpc.to_string())) {
                    Ok((code, body)) => {
                        println!("{body}");
                        if (200..300).contains(&code) { 0 } else { 1 }
                    }
                    Err(e) => {
                        eprintln!("FAIL calling GAP killSwitch at {http_spec}: {e}");
                        1
                    }
                }
            }
            "audit" => {
                let llm = make_llm_cfg(&llm_provider, &llm_endpoint, &llm_model, &llm_key_env);
                let cfg = GapAgentConfig {
                    http_addr: SocketAddr::from(([127, 0, 0, 1], 0)),
                    safety_profile,
                    llm,
                    ..GapAgentConfig::default()
                };
                let rt = match GapAgentRuntime::spawn(cfg, make_bridge()) {
                    Ok(r) => r,
                    Err(e) => {
                        eprintln!("FAIL checking audit log: {e}");
                        return 1;
                    }
                };
                let chain_ok = rt.guard().verify_chain();
                let logs = rt.audit_log();
                println!(
                    "{}",
                    serde_json::json!({
                        "chainValid": chain_ok.is_ok(),
                        "chainError": chain_ok.err(),
                        "entries": logs.len(),
                        "records": logs,
                    })
                );
                rt.shutdown();
                0
            }
            other => {
                eprintln!(
                    "Unknown agent subcommand `{other}`. Expected: serve | prompt | gql | approvals | approve | endpoints | status | doctor | decide | kill | test-llm | test-s1 | audit | help (default --socket {})",
                    default_gap_ipc_path()
                );
                1
            }
        }
    }
}

// ===========================================================================
// Native Rust ADB v8 CLI (`pixel-mirror adb ...` & `pixel-mirror adb-server ...`)
// ===========================================================================

fn contract_owner_str(owner: AdbServerOwner) -> &'static str {
    match owner {
        AdbServerOwner::OmniRustDaemon => "omni_rust",
        AdbServerOwner::ExternalGoogleAdb => "external_google_adb",
        AdbServerOwner::NotRunning => "none",
    }
}

fn canonical_cedar_profile_label(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "strict" => "Strict",
        "allowsecure" | "allow_secure" | "allow-secure" => "AllowSecure",
        _ => "Standard",
    }
}

fn cmd_adb(args: &[String]) -> i32 {
    let sub = args.first().map(|s| s.as_str()).unwrap_or("help");
    match sub {
        "pair" => cmd_adb_pair(&args[1..]),
        "connect" => cmd_adb_connect(&args[1..]),
        "devices" => cmd_adb_devices(&args[1..]),
        "shell" => cmd_adb_shell(&args[1..]),
        "mirror-bridge" => cmd_adb_mirror_bridge(&args[1..]),
        "help" | "--help" | "-h" => {
            println!(
                "Usage:\n\
                 \tpixel-mirror adb pair --addr <host:port> [--code-env <VAR> | --code-stdin | --code <CODE>] [--json]\n\
                 \tpixel-mirror adb connect --addr <host:port> [--tls|--tcp|--auto] [--tcpip5555] [--json]\n\
                 \tpixel-mirror adb devices [--json]\n\
                 \tpixel-mirror adb shell --serial <id> -- <cmd...>\n\
                 \tpixel-mirror adb mirror-bridge --serial <id> [--jar <path>] [--remote-jar <path>] --sock <name> [--stream] -- <cmd...>"
            );
            0
        }
        other => {
            eprintln!(
                "Unknown `adb` subcommand `{other}`. Expected: pair | connect | devices | shell | mirror-bridge"
            );
            1
        }
    }
}

fn cmd_adb_pair(args: &[String]) -> i32 {
    let mut addr = String::new();
    let mut code_env: Option<String> = None;
    let mut code_stdin = false;
    let mut code_arg: Option<zeroize::Zeroizing<String>> = None;
    let mut json_mode = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--addr" if i + 1 < args.len() => {
                addr = args[i + 1].trim().to_string();
                i += 2;
            }
            "--code-env" if i + 1 < args.len() => {
                code_env = Some(args[i + 1].trim().to_string());
                i += 2;
            }
            "--code-stdin" => {
                code_stdin = true;
                i += 1;
            }
            "--code" if i + 1 < args.len() => {
                code_arg = Some(zeroize::Zeroizing::new(args[i + 1].trim().to_string()));
                i += 2;
            }
            "--json" => {
                json_mode = true;
                i += 1;
            }
            pos if !pos.starts_with("--") && addr.is_empty() => {
                addr = pos.trim().to_string();
                i += 1;
            }
            _ => i += 1,
        }
    }

    let emit_err = |msg: String, latency_ms: u64| -> i32 {
        if json_mode {
            println!(
                "{}",
                serde_json::json!({
                    "ok": false,
                    "addr": addr,
                    "deviceGuid": serde_json::Value::Null,
                    "latencyMs": latency_ms,
                    "error": msg,
                })
            );
        } else {
            eprintln!("FAIL adb pair {addr}: {msg}");
        }
        1
    };

    if addr.is_empty() {
        return emit_err("missing required `--addr <host:port>`".to_string(), 0);
    }

    let code: zeroize::Zeroizing<String> = if let Some(var) = code_env {
        match std::env::var(&var) {
            Ok(v) if !v.trim().is_empty() => zeroize::Zeroizing::new(v.trim().to_string()),
            _ => {
                return emit_err(
                    format!("pairing code env var `{var}` is unset or empty"),
                    0,
                );
            }
        }
    } else if code_stdin {
        use std::io::BufRead;
        let mut line = String::new();
        if std::io::stdin().lock().read_line(&mut line).is_err() || line.trim().is_empty() {
            return emit_err("failed to read non-empty pairing code from stdin".to_string(), 0);
        }
        let secret = zeroize::Zeroizing::new(line.trim().to_string());
        zeroize::Zeroize::zeroize(&mut line);
        secret
    } else if let Some(c) = code_arg {
        c
    } else if let Ok(v) = std::env::var("OMNI_CUTE_PAIR_CODE") {
        zeroize::Zeroizing::new(v.trim().to_string())
    } else {
        return emit_err(
            "missing pairing code (pass --code-env OMNI_CUTE_PAIR_CODE or --code-stdin)".to_string(),
            0,
        );
    };

    if code.is_empty() {
        drop(code);
        return emit_err("pairing code must not be empty".to_string(), 0);
    }

    let started = Instant::now();
    let (crypto, _) = match AdbCrypto::load_default_or_create() {
        Ok(v) => v,
        Err(e) => {
            let safe_err = scrub_secret_text(&e, code.as_str());
            drop(code);
            return emit_err(format!("ADB key init failed: {safe_err}"), 0);
        }
    };
    let pair_res = adb_pair_native(&addr, code.as_str(), &crypto, Duration::from_secs(15))
        .map_err(|e| scrub_secret_text(&e, code.as_str()));
    drop(code);
    let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);

    match pair_res {
        Ok(res) => {
            if json_mode {
                println!(
                    "{}",
                    serde_json::json!({
                        "ok": true,
                        "addr": res.peer_addr,
                        "deviceGuid": res.device_guid,
                        "latencyMs": latency_ms,
                        "error": serde_json::Value::Null,
                    })
                );
            } else {
                println!(
                    "Successfully paired to {} [guid={}] ({latency_ms}ms)",
                    res.peer_addr, res.device_guid
                );
            }
            0
        }
        Err(err) => emit_err(err, latency_ms),
    }
}

fn should_skip_tcpip5555_restart(
    current_port: u16,
    tcpip5555_requested: bool,
    tcpip5555_already_open: bool,
) -> bool {
    !tcpip5555_requested || current_port == 5555 || tcpip5555_already_open
}

fn cmd_adb_connect(args: &[String]) -> i32 {
    let mut addr = String::new();
    let mut mode = "auto";
    let mut tcpip5555 = false;
    let mut json_mode = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--addr" if i + 1 < args.len() => {
                addr = args[i + 1].trim().to_string();
                i += 2;
            }
            "--tls" => {
                mode = "tls";
                i += 1;
            }
            "--tcp" => {
                mode = "tcp";
                i += 1;
            }
            "--auto" => {
                mode = "auto";
                i += 1;
            }
            "--tcpip5555" => {
                tcpip5555 = true;
                i += 1;
            }
            "--json" => {
                json_mode = true;
                i += 1;
            }
            pos if !pos.starts_with("--") && addr.is_empty() => {
                addr = pos.trim().to_string();
                i += 1;
            }
            _ => i += 1,
        }
    }

    let emit_err = |msg: String, latency_ms: u64| -> i32 {
        if json_mode {
            println!(
                "{}",
                serde_json::json!({
                    "ok": false,
                    "addr": addr,
                    "transport": if mode == "tcp" { "tcp" } else { "tls" },
                    "model": serde_json::Value::Null,
                    "serial": serde_json::Value::Null,
                    "tcpip5555": false,
                    "latencyMs": latency_ms,
                    "error": msg,
                })
            );
        } else {
            eprintln!("FAIL adb connect {addr}: {msg}");
        }
        1
    };

    if addr.is_empty() {
        return emit_err("missing required `--addr <host:port>`".to_string(), 0);
    }
    let (host, port) = split_host_port(&addr, 5555);
    if host.is_empty() || port == 0 {
        return emit_err(format!("invalid target address `{addr}`"), 0);
    }

    let started = Instant::now();
    let (crypto, _) = match AdbCrypto::load_default_or_create() {
        Ok(v) => v,
        Err(e) => return emit_err(format!("ADB key init failed: {e}"), 0),
    };

    let client_res = match mode {
        "tls" => AdbTlsClient::connect(&host, port, &crypto, Duration::from_secs(6))
            .map(AdbTlsClient::into_tcp_client),
        "tcp" => AdbTcpClient::connect(&host, port, &crypto, Duration::from_secs(6), None),
        _ => AdbTcpClient::connect_tls_or_plain(&host, port, &crypto, Duration::from_secs(6), None),
    };

    match client_res {
        Ok(client) => {
            let transport = if client.is_tls() { "tls" } else { "tcp" };
            let model = client
                .exec_shell("getprop ro.product.model", Duration::from_secs(2))
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            let serial = client
                .exec_shell("getprop ro.serialno", Duration::from_secs(2))
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            let release = client
                .exec_shell("getprop ro.build.version.release", Duration::from_secs(2))
                .ok()
                .map(|s| s.trim().to_string())
                .unwrap_or_default();

            let already_5555 =
                port == 5555 || (!host.contains(':') && probe_tcp_port(&host, 5555, 250));
            let mut switched_5555 = already_5555;
            let mut final_port = if already_5555 { 5555 } else { port };
            if !should_skip_tcpip5555_restart(port, tcpip5555, already_5555)
                && client.enable_tcpip_5555().is_ok()
            {
                std::thread::sleep(Duration::from_millis(1300));
                if probe_tcp_port(&host, 5555, 600) {
                    switched_5555 = true;
                    final_port = 5555;
                }
            }
            client.close();
            DeviceStore::open_default().upsert_device_with_serial(
                model.as_deref().unwrap_or(""),
                &host,
                final_port,
                &release,
                serial.as_deref().unwrap_or(""),
            );
            let canonical_addr = format_host_port(&host, final_port);
            let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
            if json_mode {
                println!(
                    "{}",
                    serde_json::json!({
                        "ok": true,
                        "addr": canonical_addr,
                        "transport": transport,
                        "model": model,
                        "serial": serial,
                        "tcpip5555": switched_5555,
                        "latencyMs": latency_ms,
                        "error": serde_json::Value::Null,
                    })
                );
            } else {
                println!(
                    "Connected to {} via {} (model={}, serial={}, tcpip5555={}, {}ms)",
                    canonical_addr,
                    transport,
                    model.as_deref().unwrap_or("-"),
                    serial.as_deref().unwrap_or("-"),
                    switched_5555,
                    latency_ms
                );
            }
            0
        }
        Err(err) => {
            let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
            emit_err(err, latency_ms)
        }
    }
}

fn cmd_adb_devices(args: &[String]) -> i32 {
    let json_mode = args.iter().any(|a| a == "--json");
    let tcp_addr = std::net::SocketAddr::from(([127, 0, 0, 1], ADB_HOST_DEFAULT_PORT));
    let uds_path = if cfg!(unix) {
        default_uds_socket_path()
    } else {
        None
    };
    let auth = AdbSessionAuth::load_default_or_create().ok();
    let owner = probe_adb_server_owner(tcp_addr, auth.as_ref());

    let mut entries: Vec<serde_json::Value> = Vec::new();
    let mut seen: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();

    if let Ok(devs) = list_all_host_devices_hybrid(uds_path.as_deref(), tcp_addr, auth.as_ref(), false) {
        for (d, from_uds) in devs {
            let transport = if from_uds || owner == AdbServerOwner::OmniRustDaemon {
                "uds"
            } else {
                "host_5037"
            };
            if seen.insert(d.serial.clone()) {
                entries.push(serde_json::json!({
                    "serial": d.serial,
                    "state": d.state,
                    "model": d.model,
                    "product": d.product,
                    "transport": transport,
                }));
            }
        }
    }

    if should_claim_usb_direct(owner) {
        if let Ok(usb_devs) = scan_usb_adb_devices() {
            for u in usb_devs {
                if !u.serial.is_empty() && seen.insert(u.serial.clone()) {
                    entries.push(serde_json::json!({
                        "serial": u.serial,
                        "state": "device",
                        "model": u.display_name(),
                        "product": u.product.unwrap_or_default(),
                        "transport": "usb_direct",
                    }));
                }
            }
        }
    }

    let saved = DeviceStore::open_default().load_devices();
    let hints: Vec<String> = saved
        .iter()
        .map(|s| s.ip.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    for (svc_name, ip, port) in discover_adb_tls_mdns(&hints) {
        let hp = format_host_port(&ip, port);
        if seen.insert(hp.clone()) {
            entries.push(serde_json::json!({
                "serial": hp,
                "state": "device",
                "model": svc_name,
                "product": "adb-tls",
                "transport": "tls",
            }));
        }
    }

    if json_mode {
        println!(
            "{}",
            serde_json::json!({
                "ok": true,
                "owner": contract_owner_str(owner),
                "devices": entries,
            })
        );
    } else {
        println!("List of devices attached");
        for e in &entries {
            println!(
                "{}\t{}\t({})",
                e["serial"].as_str().unwrap_or(""),
                e["state"].as_str().unwrap_or("device"),
                e["transport"].as_str().unwrap_or("native")
            );
        }
    }
    0
}

fn cmd_adb_shell(args: &[String]) -> i32 {
    let mut serial = String::new();
    let mut cmd_parts: Vec<String> = Vec::new();
    let mut i = 0;
    let mut after_ddash = false;
    while i < args.len() {
        if after_ddash {
            cmd_parts.push(args[i].clone());
            i += 1;
            continue;
        }
        match args[i].as_str() {
            "--" => {
                after_ddash = true;
                i += 1;
            }
            "--serial" | "-s" if i + 1 < args.len() => {
                serial = args[i + 1].trim().to_string();
                i += 2;
            }
            tok if serial.is_empty() && !tok.starts_with("--") => {
                serial = tok.trim().to_string();
                i += 1;
            }
            tok => {
                cmd_parts.push(tok.to_string());
                i += 1;
            }
        }
    }
    if serial.is_empty() || cmd_parts.is_empty() {
        eprintln!("Usage: pixel-mirror adb shell --serial <id> -- <cmd...>");
        return 2;
    }
    let cmd = cmd_parts.join(" ");
    let tcp_addr = std::net::SocketAddr::from(([127, 0, 0, 1], ADB_HOST_DEFAULT_PORT));
    let uds_path = if cfg!(unix) {
        default_uds_socket_path()
    } else {
        None
    };
    let auth = AdbSessionAuth::load_default_or_create().ok();

    // 1. Try UDS / passive :5037 first (`auto_spawn=false`).
    let host_client = AdbHostClient::with_uds_and_addr(
        uds_path,
        tcp_addr,
        serial.clone(),
        auth.clone(),
        false,
    );
    if let Ok(out) = host_client.exec_shell(&cmd, Duration::from_secs(15)) {
        print!("{out}");
        return 0;
    }

    // 2. If `host:port`, connect directly via pure-Rust TLS 1.3 / TCP.
    if serial.contains(':') {
        let (host, port) = split_host_port(&serial, 5555);
        if let Ok((crypto, _)) = AdbCrypto::load_default_or_create() {
            match AdbTcpClient::connect_tls_or_plain(&host, port, &crypto, Duration::from_secs(6), None) {
                Ok(c) => {
                    let res = c.exec_shell(&cmd, Duration::from_secs(15));
                    c.close();
                    match res {
                        Ok(out) => {
                            print!("{out}");
                            return 0;
                        }
                        Err(e) => {
                            eprintln!("FAIL adb shell `{cmd}` on `{serial}`: {e}");
                            return 1;
                        }
                    }
                }
                Err(e) => {
                    eprintln!("FAIL native connect `{serial}`: {e}");
                    return 1;
                }
            }
        }
    }

    // 3. Guarded pure-Rust `nusb` USB direct fallback.
    let owner = probe_adb_server_owner(tcp_addr, auth.as_ref());
    if should_claim_usb_direct(owner) {
        if let Ok((crypto, _)) = AdbCrypto::load_default_or_create() {
            if let Ok(usb) =
                UsbDirectClient::connect_serial(&serial, &crypto, Duration::from_secs(6), None)
            {
                let res = usb.exec_shell(&cmd, Duration::from_secs(15));
                usb.close();
                match res {
                    Ok(out) => {
                        print!("{out}");
                        return 0;
                    }
                    Err(e) => {
                        eprintln!("FAIL USB direct shell `{cmd}` on `{serial}`: {e}");
                        return 1;
                    }
                }
            }
        }
    }

    eprintln!("FAIL adb shell: device `{serial}` unreachable over UDS, TLS/TCP, and guarded USB");
    1
}

fn spawn_localabstract_proxy(
    session: AdbSession,
    remote_sock: String,
    stop: Arc<std::sync::atomic::AtomicBool>,
) -> std::io::Result<u16> {
    use std::io::{Read, Write};
    use std::net::{Shutdown, TcpListener};

    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    listener.set_nonblocking(true)?;
    let dest = format!("localabstract:{remote_sock}");

    std::thread::Builder::new()
        .name(format!("adb-bridge-{port}"))
        .spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((tcp, _)) => {
                        let _ = tcp.set_nonblocking(false);
                        let _ = tcp.set_nodelay(true);
                        let sess = session.clone();
                        let dest_c = dest.clone();
                        let stop_c = Arc::clone(&stop);
                        let _ = std::thread::Builder::new()
                            .name(format!("adb-bridge-conn-{port}"))
                            .spawn(move || {
                                let mut stream_opt = None;
                                for _ in 0..5 {
                                    if stop_c.load(Ordering::SeqCst) {
                                        break;
                                    }
                                    match sess.open_stream(&dest_c, Duration::from_millis(1200)) {
                                        Ok(s) => {
                                            stream_opt = Some(s);
                                            break;
                                        }
                                        Err(_) => {
                                            std::thread::sleep(Duration::from_millis(80));
                                        }
                                    }
                                }
                                let Some(adb_stream) = stream_opt else {
                                    let _ = tcp.shutdown(Shutdown::Both);
                                    return;
                                };
                                let Ok(mut tcp_r) = tcp.try_clone() else {
                                    adb_stream.close();
                                    let _ = tcp.shutdown(Shutdown::Both);
                                    return;
                                };
                                let mut tcp_w = tcp;
                                let adb_r = adb_stream.clone();
                                let adb_w = adb_stream;
                                let tcp_for_up = tcp_w.try_clone().ok();
                                let up = std::thread::spawn(move || {
                                    let mut buf = vec![0u8; 32 * 1024];
                                    loop {
                                        match tcp_r.read(&mut buf) {
                                            Ok(0) | Err(_) => break,
                                            Ok(n) => {
                                                if adb_w.write_all(&buf[..n]).is_err() {
                                                    break;
                                                }
                                            }
                                        }
                                    }
                                    adb_w.close();
                                    if let Some(s) = tcp_for_up {
                                        let _ = s.shutdown(Shutdown::Both);
                                    }
                                });
                                let mut buf = vec![0u8; 32 * 1024];
                                loop {
                                    match adb_r.read_bytes(&mut buf) {
                                        Ok(0) | Err(_) => break,
                                        Ok(n) => {
                                            if tcp_w.write_all(&buf[..n]).is_err() {
                                                break;
                                            }
                                        }
                                    }
                                }
                                let _ = tcp_w.shutdown(Shutdown::Both);
                                adb_r.close();
                                let _ = up.join();
                            });
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(25));
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
        })?;

    Ok(port)
}

fn cmd_adb_mirror_bridge(args: &[String]) -> i32 {
    use std::io::{Read, Write};
    use std::sync::atomic::AtomicBool;

    let emit_bridge_err = |msg: &str| -> i32 {
        let mut out = std::io::stdout();
        let _ = writeln!(
            out,
            "{}",
            serde_json::json!({
                "ok": false,
                "error": msg,
            })
        );
        let _ = out.flush();
        eprintln!("FAIL adb mirror-bridge: {msg}");
        1
    };

    let mut serial = String::new();
    let mut jar_path: Option<String> = None;
    let mut remote_jar = "/data/local/tmp/udp-mirror-server-swift.jar".to_string();
    let mut sock_name = String::new();
    let mut stream_mode = false;
    let mut cmd_parts: Vec<String> = Vec::new();
    let mut after_ddash = false;
    let mut i = 0;
    while i < args.len() {
        if after_ddash {
            cmd_parts.push(args[i].clone());
            i += 1;
            continue;
        }
        match args[i].as_str() {
            "--" => {
                after_ddash = true;
                i += 1;
            }
            "--serial" | "-s" if i + 1 < args.len() => {
                serial = args[i + 1].trim().to_string();
                i += 2;
            }
            "--jar" if i + 1 < args.len() => {
                jar_path = Some(args[i + 1].trim().to_string());
                i += 2;
            }
            "--remote-jar" if i + 1 < args.len() => {
                remote_jar = args[i + 1].trim().to_string();
                i += 2;
            }
            "--sock" if i + 1 < args.len() => {
                sock_name = args[i + 1].trim().to_string();
                i += 2;
            }
            "--stream" => {
                stream_mode = true;
                i += 1;
            }
            _ => {
                i += 1;
            }
        }
    }

    let server_cmd = cmd_parts.join(" ");
    if serial.is_empty() || sock_name.is_empty() || server_cmd.trim().is_empty() {
        return emit_bridge_err(
            "missing required arguments (--serial <id> --sock <name> -- <server_cmd>)",
        );
    }

    let tcp_addr = std::net::SocketAddr::from(([127, 0, 0, 1], ADB_HOST_DEFAULT_PORT));
    let uds_path = if cfg!(unix) {
        default_uds_socket_path()
    } else {
        None
    };
    let auth = AdbSessionAuth::load_default_or_create().ok();

    let session: AdbSession = if serial.contains(':') {
        let (host, port) = split_host_port(&serial, 5555);
        match connect_wifi_preferred(&host, port, Duration::from_secs(10), None) {
            Ok(s) => s,
            Err(first_err) => {
                if port != 5555 && !host.contains(':') && probe_tcp_port(&host, 5555, 450) {
                    match connect_wifi_preferred(&host, 5555, Duration::from_secs(10), None) {
                        Ok(s) => s,
                        Err(e) => {
                            return emit_bridge_err(&format!(
                                "connect failed ({serial}: {first_err}; fallback :5555: {e})"
                            ));
                        }
                    }
                } else {
                    return emit_bridge_err(&format!("connect failed ({serial}): {first_err}"));
                }
            }
        }
    } else {
        let host_client = AdbHostClient::with_uds_and_addr(
            uds_path,
            tcp_addr,
            serial.clone(),
            auth.clone(),
            false,
        );
        if host_client
            .exec_shell("echo ok", Duration::from_secs(2))
            .map(|s| s.contains("ok"))
            .unwrap_or(false)
        {
            AdbSession::Usb(Arc::new(host_client))
        } else {
            host_client.close();
            let owner = probe_adb_server_owner(tcp_addr, auth.as_ref());
            if !should_claim_usb_direct(owner) {
                return emit_bridge_err(&format!(
                    "USB device `{serial}` unreachable over UDS/:5037 and direct USB claim blocked by owner"
                ));
            }
            let (crypto, _) = match AdbCrypto::load_default_or_create() {
                Ok(v) => v,
                Err(e) => return emit_bridge_err(&format!("ADB key init failed: {e}")),
            };
            match UsbDirectClient::connect_serial(&serial, &crypto, Duration::from_secs(6), None) {
                Ok(usb) => AdbSession::UsbDirect(Arc::new(usb)),
                Err(e) => {
                    return emit_bridge_err(&format!("USB direct connect `{serial}` failed: {e}"));
                }
            }
        }
    };

    let _ = session.exec_shell("input keyevent KEYCODE_WAKEUP", Duration::from_secs(3));
    let _ = session.exec_shell(
        "pkill -f '[u]dp-mirror-server-swift\\.jar' || true",
        Duration::from_secs(3),
    );

    let jar_bytes = match jar_path.as_deref() {
        Some(p) if !p.is_empty() => match std::fs::read(p) {
            Ok(b) => b,
            Err(e) => return emit_bridge_err(&format!("failed to read jar `{p}`: {e}")),
        },
        _ => EMBEDDED_SERVER_JAR.to_vec(),
    };
    if let Err(e) = session.push_file_sync(&jar_bytes, &remote_jar, 0o644) {
        session.close();
        return emit_bridge_err(&format!("push `{remote_jar}` failed: {e}"));
    }

    let server_stream =
        match session.open_stream(&format!("shell:{server_cmd}"), Duration::from_secs(6)) {
            Ok(s) => s,
            Err(e) => {
                session.close();
                return emit_bridge_err(&format!("failed to start mirror server shell: {e}"));
            }
        };

    let stop = Arc::new(AtomicBool::new(false));
    let ctrl_port = match spawn_localabstract_proxy(
        session.clone(),
        sock_name.clone(),
        Arc::clone(&stop),
    ) {
        Ok(p) => p,
        Err(e) => {
            stop.store(true, Ordering::SeqCst);
            server_stream.close();
            session.close();
            return emit_bridge_err(&format!("failed to bind ctrl proxy: {e}"));
        }
    };
    let (vid_port, aud_port) = if stream_mode {
        let vp = match spawn_localabstract_proxy(
            session.clone(),
            format!("{sock_name}_vid"),
            Arc::clone(&stop),
        ) {
            Ok(p) => p,
            Err(e) => {
                stop.store(true, Ordering::SeqCst);
                server_stream.close();
                session.close();
                return emit_bridge_err(&format!("failed to bind vid proxy: {e}"));
            }
        };
        let ap = match spawn_localabstract_proxy(
            session.clone(),
            format!("{sock_name}_aud"),
            Arc::clone(&stop),
        ) {
            Ok(p) => p,
            Err(e) => {
                stop.store(true, Ordering::SeqCst);
                server_stream.close();
                session.close();
                return emit_bridge_err(&format!("failed to bind aud proxy: {e}"));
            }
        };
        (vp, ap)
    } else {
        (0, 0)
    };

    let started = Instant::now();
    {
        let mut out = std::io::stdout();
        let _ = writeln!(
            out,
            "{}",
            serde_json::json!({
                "ok": true,
                "ctrlPort": ctrl_port,
                "vidPort": vid_port,
                "audPort": aud_port,
                "transport": "native_rust",
            })
        );
        let _ = out.flush();
    }

    let wd_stop = Arc::clone(&stop);
    let wd_stream = server_stream.clone();
    let wd_session = session.clone();
    let _ = std::thread::Builder::new()
        .name("adb-bridge-stdin-wd".to_string())
        .spawn(move || {
            let mut stdin = std::io::stdin();
            let mut tmp = [0u8; 64];
            loop {
                match stdin.read(&mut tmp) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => continue,
                }
            }
            wd_stop.store(true, Ordering::SeqCst);
            wd_stream.close();
            wd_session.close();
            std::process::exit(0);
        });

    let mut err_out = std::io::stderr();
    let mut buf = [0u8; 4096];
    while !stop.load(Ordering::SeqCst) {
        match server_stream.read_bytes(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let _ = err_out.write_all(&buf[..n]);
                let _ = err_out.flush();
            }
        }
    }
    stop.store(true, Ordering::SeqCst);
    server_stream.close();
    session.close();
    if started.elapsed() < Duration::from_millis(1500) {
        1
    } else {
        0
    }
}

fn cmd_adb_server(args: &[String]) -> i32 {
    let sub = args.first().map(|s| s.as_str()).unwrap_or("status");
    match sub {
        "serve" => cmd_adb_server_serve(&args[1..]),
        "status" => cmd_adb_server_status(&args[1..]),
        "takeover" => cmd_adb_server_takeover(&args[1..]),
        "help" | "--help" | "-h" => {
            println!(
                "Usage:\n\
                 \tpixel-mirror adb-server serve [--uds-only] [--addr <ip:port>] [--uds <path>] [--profile <strict|standard|allow-secure>]\n\
                 \tpixel-mirror adb-server status [--json]\n\
                 \tpixel-mirror adb-server takeover --approve [--http <gap-http-addr>] [--no-daemon] [--json]"
            );
            0
        }
        other => {
            eprintln!("Unknown `adb-server` subcommand `{other}`. Expected: serve | status | takeover");
            1
        }
    }
}

fn build_cli_adb_policy_hook(
    profile_str: &str,
) -> Result<Arc<dyn pixel_core::adb_filter::AdbPolicyHook>, String> {
    #[cfg(feature = "gap-agent")]
    {
        let profile = pixel_gap::GapSafetyProfile::parse(profile_str)
            .unwrap_or(pixel_gap::GapSafetyProfile::Standard);
        let guard = pixel_gap::SensitiveActionGuard::new(profile);
        let store = profile.compile_policy_store().map_err(|e| {
            format!("Cedar policy compilation failed for `{profile}` (failing closed): {e}")
        })?;
        let ps = Arc::new(store);
        guard.attach_policy_store(Arc::clone(&ps));
        Ok(Arc::new(pixel_gap::GapAdbPolicyHook::new(guard, ps)))
    }
    #[cfg(not(feature = "gap-agent"))]
    {
        let _ = profile_str;
        Ok(Arc::new(pixel_core::adb_filter::PermissiveAuditHook::new()))
    }
}

fn cmd_adb_server_serve(args: &[String]) -> i32 {
    let mut uds_only = false;
    let mut takeover_mode = false;
    let mut tcp_addr_str = format!("127.0.0.1:{ADB_HOST_DEFAULT_PORT}");
    let mut uds_override: Option<std::path::PathBuf> = None;
    let mut profile_str = V7Prefs::load_default().gap_safety_profile;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--uds-only" => {
                uds_only = true;
                i += 1;
            }
            "--takeover" => {
                takeover_mode = true;
                i += 1;
            }
            "--addr" if i + 1 < args.len() => {
                tcp_addr_str = args[i + 1].trim().to_string();
                i += 2;
            }
            "--uds" if i + 1 < args.len() => {
                uds_override = Some(std::path::PathBuf::from(args[i + 1].trim()));
                i += 2;
            }
            "--profile" if i + 1 < args.len() => {
                profile_str = args[i + 1].trim().to_string();
                i += 2;
            }
            _ => i += 1,
        }
    }

    let tcp_bind_addr = if uds_only {
        None
    } else {
        match tcp_addr_str.parse::<std::net::SocketAddr>() {
            Ok(a) => Some(a),
            Err(e) => {
                eprintln!("Invalid --addr `{tcp_addr_str}`: {e}");
                return 1;
            }
        }
    };
    let session_auth = match AdbSessionAuth::load_default_or_create() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("FAIL loading ADB session auth key: {e}");
            return 1;
        }
    };
    let uds_path = uds_override.or_else(|| {
        if cfg!(unix) {
            default_uds_socket_path()
        } else {
            None
        }
    });
    let policy_hook = match build_cli_adb_policy_hook(&profile_str) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("FAIL initializing ADB Cedar policy hook: {e}");
            return 1;
        }
    };

    let mut cfg = AdbServerConfig::ephemeral(uds_path, session_auth.clone());
    cfg.tcp_bind_addr = tcp_bind_addr;
    cfg.allow_passive_uds_fallback = !takeover_mode;

    let srv = if takeover_mode {
        let Some(target_addr) = tcp_bind_addr else {
            eprintln!("FAIL `--takeover` cannot be combined with `--uds-only`");
            return 1;
        };
        match graceful_takeover_5037(target_addr, cfg, policy_hook) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("FAIL taking over {target_addr}: {e}");
                return 1;
            }
        }
    } else {
        match AdbServerHandle::start(cfg, policy_hook) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("FAIL starting Native Rust ADB server: {e}");
                return 1;
            }
        }
    };
    let m = srv.metrics();
    let owner_str = if m.tcp_addr.is_some() {
        "omni_rust"
    } else {
        let probe_addr = tcp_bind_addr
            .unwrap_or_else(|| std::net::SocketAddr::from(([127, 0, 0, 1], ADB_HOST_DEFAULT_PORT)));
        contract_owner_str(probe_adb_server_owner(probe_addr, Some(&session_auth)))
    };
    println!(
        "{}",
        serde_json::json!({
            "ok": true,
            "owner": owner_str,
            "tcpAddr": m.tcp_addr,
            "udsPath": m.uds_path,
            "cedarProfile": canonical_cedar_profile_label(&profile_str),
        })
    );
    loop {
        std::thread::sleep(Duration::from_secs(60));
    }
}

fn cmd_adb_server_status(args: &[String]) -> i32 {
    let json_mode = args.iter().any(|a| a == "--json");
    let prefs = V7Prefs::load_default();
    let tcp_addr = std::net::SocketAddr::from(([127, 0, 0, 1], ADB_HOST_DEFAULT_PORT));
    let uds_path = if cfg!(unix) {
        default_uds_socket_path()
    } else {
        None
    };
    let auth = AdbSessionAuth::load_default_or_create().ok();
    let tcp_owner = probe_adb_server_owner(tcp_addr, auth.as_ref());
    #[cfg(unix)]
    let uds_active = uds_path.as_deref().is_some_and(|p| {
        pixel_core::probe_adb_uds_owner(p, auth.as_ref()) == AdbServerOwner::OmniRustDaemon
    });
    #[cfg(not(unix))]
    let uds_active = false;
    let metrics = query_adb_server_metrics(uds_path.as_deref(), tcp_addr, auth.as_ref()).ok();
    let tcp_5037_bound = tcp_owner == AdbServerOwner::OmniRustDaemon;
    let (owner, mode) = match tcp_owner {
        AdbServerOwner::OmniRustDaemon => ("omni_rust", "rust_native"),
        AdbServerOwner::ExternalGoogleAdb => ("external_google_adb", "hybrid_android_studio"),
        AdbServerOwner::NotRunning => (
            if uds_active { "omni_rust" } else { "none" },
            "rust_uds_only",
        ),
    };
    let cedar_profile = canonical_cedar_profile_label(&prefs.gap_safety_profile);
    let uds_path_str = uds_path
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let omni_signed_count = metrics.as_ref().map_or(0, |m| m.omni_signed_count);
    let external_adb_count = metrics.as_ref().map_or(0, |m| m.external_adb_count);
    let realtime_dispatched = metrics.as_ref().map_or(0, |m| m.realtime_dispatched);
    let bulk_dispatched = metrics.as_ref().map_or(0, |m| m.bulk_dispatched);
    let realtime_preemptions = metrics.as_ref().map_or(0, |m| m.realtime_preemptions);
    let bloom_checks = metrics.as_ref().map_or(0, |m| m.bloom_stats.checks);
    let bloom_hits = metrics.as_ref().map_or(0, |m| {
        m.bloom_stats
            .prefilter_hits
            .saturating_add(m.bloom_stats.replay_rejects)
    });
    let bloom_rotations = metrics.as_ref().map_or(0, |m| m.bloom_stats.rotations);

    if json_mode {
        println!(
            "{}",
            serde_json::json!({
                "ok": true,
                "owner": owner,
                "udsActive": uds_active,
                "udsPath": uds_path_str,
                "tcp5037Bound": tcp_5037_bound,
                "mode": mode,
                "omniSignedCount": omni_signed_count,
                "externalAdbCount": external_adb_count,
                "realtimeDispatched": realtime_dispatched,
                "bulkDispatched": bulk_dispatched,
                "realtimePreemptions": realtime_preemptions,
                "bloomChecks": bloom_checks,
                "bloomHits": bloom_hits,
                "bloomRotations": bloom_rotations,
                "cedarProfile": cedar_profile,
                "error": serde_json::Value::Null,
            })
        );
    } else {
        println!("Native Rust ADB Server Status:");
        println!("  Owner        : {owner} (mode={mode})");
        println!("  TCP :5037    : {}", if tcp_5037_bound { "bound (Rust)" } else { owner });
        println!("  Private UDS  : {} ({uds_path_str})", if uds_active { "active" } else { "inactive" });
        println!(
            "  Dual-Lane    : omniSigned={omni_signed_count} (rt={realtime_dispatched}, preempt={realtime_preemptions}), externalAdb={external_adb_count} (bulk={bulk_dispatched})"
        );
        println!(
            "  Bloom Filter : checks={bloom_checks}, hits={bloom_hits}, rotations={bloom_rotations}"
        );
        println!("  Cedar Profile: {cedar_profile}");
    }
    0
}

fn try_graphql_takeover_via_running_gap(http_spec: &str) -> Option<(bool, String, String, bool, Option<String>)> {
    use std::io::{Read, Write};
    use std::net::ToSocketAddrs;
    if http_spec.contains(['\r', '\n']) {
        return None;
    }
    let host_port = http_spec
        .trim()
        .trim_start_matches("http://")
        .trim_start_matches("https://")
        .split('/')
        .next()
        .unwrap_or("127.0.0.1:5577");
    let addr = host_port.to_socket_addrs().ok()?.next()?;
    // Strictly restrict GAP takeover control-plane RPC to loopback addresses (SSRF guard).
    if !addr.ip().is_loopback() {
        return None;
    }
    let mut stream = std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(500)).ok()?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(4)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let body = serde_json::json!({
        "query": "mutation { adbTakeoverServer(approved: true) { ok previousOwner owner tcp5037Bound udsActive auditHash message } }"
    })
    .to_string();
    let req = format!(
        "POST /graphql HTTP/1.1\r\nHost: {host_port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(req.as_bytes()).ok()?;
    let mut resp = Vec::new();
    let _ = stream.take(256 * 1024).read_to_end(&mut resp);
    let raw = String::from_utf8_lossy(&resp);
    let json_body = raw.split_once("\r\n\r\n").map(|(_, b)| b.trim())?;
    let val: serde_json::Value = serde_json::from_str(json_body).ok()?;
    let tk = val.get("data")?.get("adbTakeoverServer")?;
    let ok = tk.get("ok")?.as_bool()?;
    let prev = tk.get("previousOwner")?.as_str()?.to_string();
    let owner = tk.get("owner")?.as_str()?.to_string();
    let bound = tk.get("tcp5037Bound")?.as_bool()?;
    let err = if ok {
        None
    } else {
        tk.get("message").and_then(|v| v.as_str()).map(ToOwned::to_owned)
    };
    Some((ok, prev, owner, bound, err))
}

fn cmd_adb_server_takeover(args: &[String]) -> i32 {
    let mut approved = false;
    let mut json_mode = false;
    let mut no_daemon = false;
    let prefs = V7Prefs::load_default();
    let mut http_spec = prefs.gap_http_addr.clone();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--approve" => {
                approved = true;
                i += 1;
            }
            "--json" => {
                json_mode = true;
                i += 1;
            }
            "--no-daemon" => {
                no_daemon = true;
                i += 1;
            }
            "--http" if i + 1 < args.len() => {
                http_spec = args[i + 1].trim().to_string();
                i += 2;
            }
            _ => i += 1,
        }
    }

    let tcp_addr = std::net::SocketAddr::from(([127, 0, 0, 1], ADB_HOST_DEFAULT_PORT));
    let auth = AdbSessionAuth::load_default_or_create().ok();
    let prev_owner = probe_adb_server_owner(tcp_addr, auth.as_ref());
    let prev_str = contract_owner_str(prev_owner);

    if !approved {
        let msg = "refusing :5037 takeover without explicit `--approve` flag (passive Android Studio coexistence)";
        if json_mode {
            println!(
                "{}",
                serde_json::json!({
                    "ok": false,
                    "previousOwner": prev_str,
                    "owner": prev_str,
                    "tcp5037Bound": prev_owner == AdbServerOwner::OmniRustDaemon,
                    "error": msg,
                })
            );
        } else {
            eprintln!("DENIED: {msg}");
        }
        return 1;
    }

    if prev_owner == AdbServerOwner::OmniRustDaemon {
        if json_mode {
            println!(
                "{}",
                serde_json::json!({
                    "ok": true,
                    "previousOwner": "omni_rust",
                    "owner": "omni_rust",
                    "tcp5037Bound": true,
                    "error": serde_json::Value::Null,
                })
            );
        } else {
            println!("OK: Native Rust ADB daemon already owns 127.0.0.1:5037");
        }
        return 0;
    }

    // 1. If a long-lived GAP sidecar is already running, delegate takeover in-process via GraphQL
    //    so `:5037` + `adb.sock` stay bound by the live Cedar-guarded sidecar!
    if let Some((ok, prev, owner, bound, err)) = try_graphql_takeover_via_running_gap(&http_spec) {
        if json_mode {
            println!(
                "{}",
                serde_json::json!({
                    "ok": ok,
                    "previousOwner": prev,
                    "owner": owner,
                    "tcp5037Bound": bound,
                    "error": err,
                })
            );
        } else if ok {
            println!("OK: GAP sidecar took over 127.0.0.1:5037 ({prev} -> {owner})");
        } else {
            eprintln!("FAIL GAP takeover: {}", err.as_deref().unwrap_or("unknown"));
        }
        return if ok { 0 } else { 1 };
    }

    // 2. Standalone CLI path:
    //    - With `--no-daemon`: execute one-shot takeover in-process with the real Cedar policy hook.
    //    - Default: spawn detached `pixel-mirror adb-server serve --takeover` directly so the
    //      long-lived daemon performs `graceful_takeover_5037` with ZERO TOCTOU release gap and
    //      real Cedar enforcement from byte 0!
    let emit_takeover_err = |msg: String| -> i32 {
        if json_mode {
            println!(
                "{}",
                serde_json::json!({
                    "ok": false,
                    "previousOwner": prev_str,
                    "owner": prev_str,
                    "tcp5037Bound": false,
                    "error": msg,
                })
            );
        } else {
            eprintln!("FAIL: {msg}");
        }
        1
    };

    let session_auth = match AdbSessionAuth::load_default_or_create() {
        Ok(a) => a,
        Err(e) => return emit_takeover_err(format!("ADB session auth init failed: {e}")),
    };

    if no_daemon {
        let policy_hook = match build_cli_adb_policy_hook(&prefs.gap_safety_profile) {
            Ok(h) => h,
            Err(e) => return emit_takeover_err(e),
        };
        let uds_path = if cfg!(unix) {
            default_uds_socket_path()
        } else {
            None
        };
        let mut cfg = AdbServerConfig::ephemeral(uds_path, session_auth);
        cfg.tcp_bind_addr = Some(tcp_addr);
        cfg.allow_passive_uds_fallback = false;
        return match graceful_takeover_5037(tcp_addr, cfg, policy_hook) {
            Ok(srv) => {
                srv.shutdown();
                if json_mode {
                    println!(
                        "{}",
                        serde_json::json!({
                            "ok": true,
                            "previousOwner": prev_str,
                            "owner": "omni_rust",
                            "tcp5037Bound": true,
                            "error": serde_json::Value::Null,
                        })
                    );
                } else {
                    println!("OK: One-shot Native Rust ADB takeover verified ({prev_str} -> omni_rust)");
                }
                0
            }
            Err(e) => emit_takeover_err(format!("graceful_takeover_5037 failed: {e}")),
        };
    }

    let exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => return emit_takeover_err(format!("failed to resolve current executable: {e}")),
    };
    let mut child = match std::process::Command::new(exe)
        .args([
            "adb-server",
            "serve",
            "--takeover",
            "--addr",
            &tcp_addr.to_string(),
            "--profile",
            &prefs.gap_safety_profile,
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => return emit_takeover_err(format!("failed to spawn detached adb-server daemon: {e}")),
    };

    let mut daemon_bound = false;
    let mut child_exited_err: Option<String> = None;
    let deadline = Instant::now() + Duration::from_millis(2500);
    while Instant::now() < deadline {
        if probe_adb_server_owner(tcp_addr, Some(&session_auth)) == AdbServerOwner::OmniRustDaemon {
            daemon_bound = true;
            break;
        }
        if let Ok(Some(status)) = child.try_wait() {
            child_exited_err = Some(format!(
                "detached adb-server daemon exited early with status {status}"
            ));
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }

    if daemon_bound {
        if json_mode {
            println!(
                "{}",
                serde_json::json!({
                    "ok": true,
                    "previousOwner": prev_str,
                    "owner": "omni_rust",
                    "tcp5037Bound": true,
                    "error": serde_json::Value::Null,
                })
            );
        } else {
            println!("OK: Native Rust ADB daemon took over 127.0.0.1:5037 from `{prev_str}`");
        }
        0
    } else {
        emit_takeover_err(
            child_exited_err
                .unwrap_or_else(|| "detached adb-server daemon did not become ready in time".to_string()),
        )
    }
}

fn cmd_appliance(args: &[String]) -> i32 {
    if args.is_empty() {
        eprintln!(
            "Usage:\n\
             \tpixel-mirror appliance status --host <ip> [--port 5579] [--token <t>]\n\
             \tpixel-mirror appliance camera <photo|record-start|record-stop|preview|haptic> --host <ip> [--port 5579] [--token <t>] [--lens back|front|wide|tele] [--width 1920] [--height 1080] [--fps 30] [--out <path>]\n\
             \tpixel-mirror appliance files <list|download|delete> --host <ip> [--port 5579] [--token <t>] [--name <file>] [--out-dir <dir>]\n\
             \tpixel-mirror appliance provision --serial <id> [--project-media] [--desktop-mode]\n\
             \tpixel-mirror appliance pixel-matrix [--codename <name>]"
        );
        return 1;
    }
    let get_opt = |flag: &str| -> Option<String> {
        let mut i = 0;
        while i + 1 < args.len() {
            if args[i] == flag {
                return Some(args[i + 1].clone());
            }
            i += 1;
        }
        None
    };
    let has_flag = |flag: &str| args.iter().any(|a| a == flag);
    let sub = args[0].as_str();
    match sub {
        "pixel-matrix" => {
            if let Some(code) = get_opt("--codename") {
                let p = pixel_core::lookup_pixel_profile(&code);
                println!("{}", serde_json::to_string_pretty(&p).unwrap_or_default());
            } else {
                let list = pixel_core::known_pixel_profiles();
                println!("{}", serde_json::to_string_pretty(&list).unwrap_or_default());
            }
            0
        }
        "status" => {
            let Some(host) = get_opt("--host") else {
                eprintln!("FAIL: missing --host <ip>");
                return 1;
            };
            let port = get_opt("--port")
                .and_then(|s| s.parse::<u16>().ok())
                .unwrap_or(pixel_core::DEFAULT_APPLIANCE_PORT);
            let token = get_opt("--token").unwrap_or_default();
            let client = pixel_core::ApplianceClient::new(host, port, token);
            match client.health() {
                Ok(h) => {
                    println!("{}", serde_json::to_string_pretty(&h).unwrap_or_default());
                    0
                }
                Err(e) => {
                    eprintln!("FAIL appliance status: {e}");
                    1
                }
            }
        }
        "camera" => {
            if args.len() < 2 {
                eprintln!("FAIL: missing camera action (photo|record-start|record-stop|preview|haptic)");
                return 1;
            }
            let act = args[1].as_str();
            let Some(host) = get_opt("--host") else {
                eprintln!("FAIL: missing --host <ip>");
                return 1;
            };
            let port = get_opt("--port")
                .and_then(|s| s.parse::<u16>().ok())
                .unwrap_or(pixel_core::DEFAULT_APPLIANCE_PORT);
            let token = get_opt("--token").unwrap_or_default();
            let lens = get_opt("--lens").unwrap_or_else(|| "back".to_string());
            let width = get_opt("--width").and_then(|s| s.parse::<u32>().ok()).unwrap_or(1920);
            let height = get_opt("--height").and_then(|s| s.parse::<u32>().ok()).unwrap_or(1080);
            let fps = get_opt("--fps").and_then(|s| s.parse::<u32>().ok()).unwrap_or(30);
            let client = pixel_core::ApplianceClient::new(host, port, token);
            match act {
                "preview" => {
                    let out_path = get_opt("--out").unwrap_or_else(|| "preview.jpg".to_string());
                    match client.camera_preview_jpeg(&lens, width.clamp(320, 1920)) {
                        Ok(bytes) => {
                            if let Err(e) = std::fs::write(&out_path, &bytes) {
                                eprintln!("FAIL writing {out_path}: {e}");
                                return 1;
                            }
                            println!("{{\"ok\":true,\"path\":\"{out_path}\",\"bytes\":{}}}", bytes.len());
                            0
                        }
                        Err(e) => {
                            eprintln!("FAIL camera preview: {e}");
                            1
                        }
                    }
                }
                "photo" => match client.camera_photo(&lens, has_flag("--torch")) {
                    Ok(r) => {
                        println!("{}", r.raw);
                        if r.ok { 0 } else { 1 }
                    }
                    Err(e) => {
                        eprintln!("FAIL camera photo: {e}");
                        1
                    }
                },
                "record-start" => match client.camera_record_start(&lens, width, height, fps, 16, !has_flag("--no-audio"), 0, 1.0, has_flag("--torch")) {
                    Ok(r) => {
                        println!("{}", r.raw);
                        if r.ok { 0 } else { 1 }
                    }
                    Err(e) => {
                        eprintln!("FAIL camera record-start: {e}");
                        1
                    }
                },
                "record-stop" => match client.camera_record_stop() {
                    Ok(r) => {
                        println!("{}", r.raw);
                        if r.ok { 0 } else { 1 }
                    }
                    Err(e) => {
                        eprintln!("FAIL camera record-stop: {e}");
                        1
                    }
                },
                "haptic" => {
                    let pat = get_opt("--pattern").unwrap_or_else(|| "locate".to_string());
                    match client.haptic(&pat) {
                        Ok(r) => {
                            println!("{}", r.raw);
                            if r.ok { 0 } else { 1 }
                        }
                        Err(e) => {
                            eprintln!("FAIL haptic: {e}");
                            1
                        }
                    }
                }
                other => {
                    eprintln!("FAIL: unknown camera action `{other}`");
                    1
                }
            }
        }
        "files" => {
            if args.len() < 2 {
                eprintln!("FAIL: missing files action (list|download|delete)");
                return 1;
            }
            let act = args[1].as_str();
            let Some(host) = get_opt("--host") else {
                eprintln!("FAIL: missing --host <ip>");
                return 1;
            };
            let port = get_opt("--port")
                .and_then(|s| s.parse::<u16>().ok())
                .unwrap_or(pixel_core::DEFAULT_APPLIANCE_PORT);
            let token = get_opt("--token").unwrap_or_default();
            let client = pixel_core::ApplianceClient::new(host, port, token);
            match act {
                "list" => match client.list_files() {
                    Ok(files) => {
                        println!("{}", serde_json::to_string_pretty(&files).unwrap_or_default());
                        0
                    }
                    Err(e) => {
                        eprintln!("FAIL files list: {e}");
                        1
                    }
                },
                "download" => {
                    let Some(name) = get_opt("--name") else {
                        eprintln!("FAIL: missing --name <file>");
                        return 1;
                    };
                    let dir = get_opt("--out-dir")
                        .map(std::path::PathBuf::from)
                        .unwrap_or_else(|| std::path::PathBuf::from("."));
                    match client.download_file(&name, &dir) {
                        Ok(p) => {
                            println!("{{\"ok\":true,\"path\":\"{}\"}}", p.display());
                            0
                        }
                        Err(e) => {
                            eprintln!("FAIL files download: {e}");
                            1
                        }
                    }
                }
                "delete" => {
                    let Some(name) = get_opt("--name") else {
                        eprintln!("FAIL: missing --name <file>");
                        return 1;
                    };
                    match client.delete_file(&name) {
                        Ok(r) => {
                            println!("{}", r.raw);
                            if r.ok { 0 } else { 1 }
                        }
                        Err(e) => {
                            eprintln!("FAIL files delete: {e}");
                            1
                        }
                    }
                }
                other => {
                    eprintln!("FAIL: unknown files action `{other}`");
                    1
                }
            }
        }
        "provision" => {
            let Some(serial) = get_opt("--serial") else {
                eprintln!("FAIL: missing --serial <id>");
                return 1;
            };
            let grant_pm = has_flag("--project-media");
            let enable_dm = has_flag("--desktop-mode");
            match pixel_core::provision_device_over_native_adb(&serial, grant_pm, enable_dm) {
                Ok(rep) => {
                    println!("{}", serde_json::to_string_pretty(&rep).unwrap_or_default());
                    if rep.ok { 0 } else { 1 }
                }
                Err(e) => {
                    eprintln!("FAIL provision: {e}");
                    1
                }
            }
        }
        other => {
            eprintln!("FAIL: unknown appliance subcommand `{other}`");
            1
        }
    }
}

#[cfg(test)]
mod adb_cli_tests {
    use super::*;

    #[test]
    fn adb_cli_contract_labels_and_fail_closed_takeover_and_pair() {
        assert_eq!(contract_owner_str(AdbServerOwner::OmniRustDaemon), "omni_rust");
        assert_eq!(
            contract_owner_str(AdbServerOwner::ExternalGoogleAdb),
            "external_google_adb"
        );
        assert_eq!(contract_owner_str(AdbServerOwner::NotRunning), "none");
        assert_eq!(canonical_cedar_profile_label("strict"), "Strict");
        assert_eq!(canonical_cedar_profile_label("standard"), "Standard");
        assert_eq!(canonical_cedar_profile_label("allow-secure"), "AllowSecure");

        // Takeover without `--approve` MUST fail closed (exit 1).
        let rc_takeover = cmd_adb_server_takeover(&["--json".to_string()]);
        assert_eq!(rc_takeover, 1, "takeover without --approve must refuse");

        // Pair with unset env var MUST fail closed (exit 1).
        let rc_pair = cmd_adb_pair(&[
            "--addr".to_string(),
            "127.0.0.1:1".to_string(),
            "--code-env".to_string(),
            "OMNI_CUTE_UNSET_PAIR_CODE_TEST_999".to_string(),
            "--json".to_string(),
        ]);
        assert_eq!(rc_pair, 1, "pair with unset --code-env must refuse");
    }

    #[test]
    fn skip_tcpip5555_restart_when_already_open_or_not_requested() {
        assert!(should_skip_tcpip5555_restart(5555, true, false));
        assert!(should_skip_tcpip5555_restart(41234, false, false));
        assert!(should_skip_tcpip5555_restart(41234, true, true));
        assert!(!should_skip_tcpip5555_restart(41234, true, false));
    }

    #[test]
    fn mirror_bridge_fails_closed_without_required_args() {
        assert_eq!(cmd_adb_mirror_bridge(&[]), 1);
        assert_eq!(
            cmd_adb_mirror_bridge(&[
                "--serial".to_string(),
                "127.0.0.1:5555".to_string(),
                "--sock".to_string(),
                "udpmirror_test".to_string(),
            ]),
            1
        );
    }
}
