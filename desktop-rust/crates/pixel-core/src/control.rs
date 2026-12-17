use crate::adb_usb::AdbByteStream;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

pub const CTRL_MAGIC: u32 = 0x55445043; // "UDPC"
pub const REPLY_CLIPBOARD: u32 = 0x55445052; // "UDPR"
pub const REPLY_PONG: u32 = 0x55445050; // "UDPP"
pub const REPLY_AUDIO_STATUS: u32 = 0x55445045; // "UDPE"
pub const REPLY_TRANSPORT_STATS: u32 = 0x55445054; // "UDPT"
pub const REPLY_HAPTIC: u32 = 0x5544_5048; // "UDPH"
pub const REPLY_DEVICE_HEALTH: u32 = 0x5544_5042; // "UDPB"

pub const CMD_DOWN: i32 = 1;
pub const CMD_MOVE: i32 = 2;
pub const CMD_UP: i32 = 3;
pub const CMD_SCROLL: i32 = 4;
pub const CMD_KEY: i32 = 5;
pub const CMD_REQUEST_IDR: i32 = 6;
pub const CMD_SCREEN_POWER: i32 = 7;
pub const CMD_KEEPALIVE: i32 = 8;
pub const CMD_TEXT_PASTE: i32 = 9;
pub const CMD_STOP: i32 = 10;
pub const CMD_PINCH_DOWN: i32 = 11;
pub const CMD_PINCH_MOVE: i32 = 12;
pub const CMD_PINCH_UP: i32 = 13;
pub const CMD_ROTATE: i32 = 14;
pub const CMD_COPY_SYNC: i32 = 15;
pub const CMD_GET_CLIPBOARD: i32 = 16;
pub const CMD_PING: i32 = 17;
pub const CMD_SET_CLIPBOARD: i32 = 18;
pub const CMD_SET_VM_DISPLAY: i32 = 19;
pub const CMD_SET_AUDIO_CONFIG: i32 = 20;
pub const CMD_SET_AUDIO_SYNC_OFFSET: i32 = 21;
pub const CMD_SET_ORIENTATION: i32 = 22;
pub const CMD_RECEIVER_STATUS: i32 = 23;
pub const CMD_NACK_IDR: i32 = 24;
pub const CMD_SET_MULTICAST: i32 = 25;
pub const CMD_INJECT_LOCATION: i32 = 26;
pub const CMD_LAUNCH_PACKAGE: i32 = 27;
pub const CMD_DISMISS_NOTIF: i32 = 29;
pub const CMD_COMMIT_TEXT: i32 = 30;
pub const CMD_WAKE_UNLOCK: i32 = 31;
pub const CMD_TYPE_SECRET: i32 = 32;
pub const CMD_SET_BITRATE: i32 = 33;
pub const CMD_SET_VIDEO_CODEC: i32 = 34;
pub const CMD_SET_VIRTUAL_DISPLAY: i32 = 35;
pub const CMD_SET_CAMERA_STREAM: i32 = 36;
pub const CMD_GAMEPAD_EVENT: i32 = 37;
pub const CMD_SET_THERMAL_POLICY: i32 = 38;
pub const CMD_SET_RELAY_TARGET: i32 = 39;

pub const VIDEO_CODEC_H264: i32 = 0;
pub const VIDEO_CODEC_HEVC: i32 = 1;
pub const VIDEO_CODEC_AV1: i32 = 2;
pub const VIDEO_CODEC_AUTO: i32 = 3;

pub const CODEC_FEATURE_INTRA_REFRESH: u32 = 0x01;
pub const CODEC_FEATURE_LOW_LATENCY: u32 = 0x02;
pub const CODEC_FEATURE_IDLE_ZERO_VRR: u32 = 0x04;
pub const CODEC_FEATURE_THERMAL_ABR: u32 = 0x08;
pub const CODEC_FEATURE_RS_FEC: u32 = 0x10;

pub const CAMERA_STREAM_SCREEN: i32 = 0;
pub const CAMERA_STREAM_REAR: i32 = 1;
pub const CAMERA_STREAM_FRONT: i32 = 2;

pub const GAMEPAD_KIND_BTN_DOWN: i32 = 0;
pub const GAMEPAD_KIND_BTN_UP: i32 = 1;
pub const GAMEPAD_KIND_AXES: i32 = 2;
pub const GAMEPAD_KIND_TRIGGERS: i32 = 3;

pub const DSCP_EF_TOS: u32 = 0xB8;
pub const DSCP_CS4_TOS: u32 = 0x80;

pub const AUDIO_FLAG_MIC_UPLINK: u32 = 0x01;
pub const AUDIO_FLAG_PREFER_PCM: u32 = 0x02;
pub const AUDIO_FLAG_AUTO_CALL_DETECT: u32 = 0x04;
pub const AUDIO_FLAG_PREFER_BT_HFP: u32 = 0x08;
pub const AUDIO_FLAG_KEEP_SYSTEM_ON_SOURCE: u32 = 0x10;

pub const HAPTIC_OFF: u8 = 0;
pub const HAPTIC_VIBRATE_ON: u8 = 1;
pub const HAPTIC_CLICK: u8 = 2;
pub const HAPTIC_TICK: u8 = 3;
pub const HAPTIC_HEAVY_CLICK: u8 = 4;
pub const HAPTIC_NOTIF: u8 = 5;
pub const HAPTIC_RING: u8 = 6;

pub const FEC_LEVEL_LEAN: u8 = 0;
pub const FEC_LEVEL_NORMAL: u8 = 1;
pub const FEC_LEVEL_HIGH: u8 = 2;

pub const AUDIO_MODE_SOURCE_ONLY: u8 = 0;
pub const AUDIO_MODE_SYNC_BOTH: u8 = 1;
pub const AUDIO_MODE_REMOTE_ONLY: u8 = 2;

pub const MIC_STATE_OFF: u8 = 0;
pub const MIC_STATE_SW_INJ: u8 = 1;
pub const MIC_STATE_BT_HFP_ACTIVE: u8 = 2;
pub const MIC_STATE_NONROOT_USE_BT_HFP: u8 = 3;

pub const BACKEND_NONE: u8 = 0;
pub const BACKEND_REMOTE_SUBMIX: u8 = 1;
pub const BACKEND_AUDIO_POLICY_DUP: u8 = 2;
pub const BACKEND_VOICE_DOWNLINK: u8 = 3;
pub const BACKEND_VOICE_CALL: u8 = 4;

pub const ORIENT_FOLLOW_SOURCE: i32 = 0;
pub const ORIENT_INDEPENDENT_REMOTE: i32 = 1;
pub const ORIENT_FORCE_PORTRAIT: i32 = 2;
pub const ORIENT_FORCE_LANDSCAPE: i32 = 3;
pub const ORIENT_FORCE_REV_PORTRAIT: i32 = 4;
pub const ORIENT_FORCE_REV_LANDSCAPE: i32 = 5;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AudioStatus {
    pub media_mode: u8,
    pub call_mode: u8,
    pub in_call: bool,
    pub mic_uplink_state: u8,
    pub feedback_tripped: bool,
    pub capture_backend: u8,
    pub sync_delay_ms: u16,
    pub source_rotation: u8,
}

impl AudioStatus {
    pub fn from_words(w0: u32, w1: u32, w2: u32, _w3: u32) -> Self {
        Self {
            media_mode: (w0 & 0xFF) as u8,
            call_mode: ((w0 >> 8) & 0xFF) as u8,
            in_call: ((w0 >> 16) & 0x01) != 0,
            mic_uplink_state: ((w0 >> 24) & 0xFF) as u8,
            feedback_tripped: (w1 & 0x01) != 0,
            capture_backend: ((w1 >> 8) & 0xFF) as u8,
            sync_delay_ms: ((w1 >> 16) & 0xFFFF) as u16,
            source_rotation: (w2 & 0x03) as u8,
        }
    }

    pub fn backend_label(&self) -> &'static str {
        match self.capture_backend {
            BACKEND_REMOTE_SUBMIX => "RemoteSubmix",
            BACKEND_AUDIO_POLICY_DUP => "AudioPolicy Dup",
            BACKEND_VOICE_DOWNLINK => "VoiceDownlink",
            BACKEND_VOICE_CALL => "VoiceCall",
            _ => "Chưa kích hoạt",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TransportStats {
    pub applied_bitrate_kbps: u32,
    pub fec_level: u8,
    pub active_codec: u8,
    pub rs_fec_active: bool,
    pub thermal_throttled: bool,
    pub vrr_idle: bool,
    pub virtual_display_active: bool,
    pub nack_retransmits_total: u32,
    pub multicast_active: bool,
    pub multicast_video_port: u16,
    pub pacing_us_per_pkt: u8,
    pub multicast_group_ipv4_be: u32,
}

impl TransportStats {
    pub fn from_words(w0: u32, w1: u32, w2: u32, w3: u32) -> Self {
        Self {
            applied_bitrate_kbps: w0,
            fec_level: (w1 & 0x03) as u8,
            active_codec: ((w1 >> 2) & 0x03) as u8,
            rs_fec_active: (w1 & 0x10) != 0,
            thermal_throttled: (w1 & 0x20) != 0,
            vrr_idle: (w1 & 0x40) != 0,
            virtual_display_active: (w1 & 0x80) != 0,
            nack_retransmits_total: (w1 >> 8) & 0x00FF_FFFF,
            multicast_active: (w2 & 0x01) != 0,
            multicast_video_port: ((w2 >> 8) & 0xFFFF) as u16,
            pacing_us_per_pkt: ((w2 >> 24) & 0xFF) as u8,
            multicast_group_ipv4_be: w3,
        }
    }

    pub fn fec_label(&self) -> &'static str {
        match self.fec_level {
            FEC_LEVEL_LEAN => "Lean",
            FEC_LEVEL_HIGH => "High",
            _ => "Norm",
        }
    }

    pub fn codec_label(&self) -> &'static str {
        match self.active_codec {
            1 => "HEVC",
            2 => "AV1",
            3 => "Auto",
            _ => "H.264",
        }
    }

    pub fn multicast_group_str(&self) -> String {
        if self.multicast_group_ipv4_be == 0 {
            String::new()
        } else {
            Ipv4Addr::from(self.multicast_group_ipv4_be).to_string()
        }
    }
}

/// Applies DSCP QoS (`0xB8` EF, fallback `0x80` CS4) on a UDP control socket.
pub fn set_control_udp_dscp_tos(sock: &UdpSocket) -> u32 {
    let sock_ref = socket2::SockRef::from(sock);
    if sock_ref.set_tos(DSCP_EF_TOS).is_ok() {
        DSCP_EF_TOS
    } else if sock_ref.set_tos(DSCP_CS4_TOS).is_ok() {
        DSCP_CS4_TOS
    } else {
        0
    }
}

/// Binds an IPv4 UDP control socket with DSCP QoS (`0xB8` fallback `0x80`) configured.
pub fn bind_control_udp_socket(port: u16) -> std::io::Result<UdpSocket> {
    let sock = socket2::Socket::new(
        socket2::Domain::IPV4,
        socket2::Type::DGRAM,
        Some(socket2::Protocol::UDP),
    )?;
    let _ = sock.set_reuse_address(true);
    let _ = sock.set_send_buffer_size(256 * 1024);
    let _ = sock.set_recv_buffer_size(256 * 1024);
    if sock.set_tos(DSCP_EF_TOS).is_err() {
        let _ = sock.set_tos(DSCP_CS4_TOS);
    }
    sock.bind(&socket2::SockAddr::from(SocketAddrV4::new(
        Ipv4Addr::UNSPECIFIED,
        port,
    )))?;
    Ok(sock.into())
}

pub fn send_control_events_udp(
    sock: &UdpSocket,
    target: SocketAddr,
    events: &[ControlEvent],
) -> std::io::Result<usize> {
    let mut wire = Vec::with_capacity(events.len() * 24);
    ControlEventRing::serialize(events, &mut wire);
    if wire.is_empty() {
        return Ok(0);
    }
    sock.send_to(&wire, target)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HapticEvent {
    pub kind: u8,
    pub duration_ms: u16,
    pub intensity: u8,
}

impl HapticEvent {
    pub fn from_words(kind_word: u32, w2: u32) -> Self {
        Self {
            kind: (kind_word & 0xFF) as u8,
            duration_ms: (w2 & 0xFFFF) as u16,
            intensity: ((w2 >> 16) & 0xFF) as u8,
        }
    }

    pub fn kind_label(&self) -> &'static str {
        match self.kind {
            HAPTIC_OFF => "OFF",
            HAPTIC_VIBRATE_ON => "VIBRATE",
            HAPTIC_CLICK => "CLICK",
            HAPTIC_TICK => "TICK",
            HAPTIC_HEAVY_CLICK => "HEAVY",
            HAPTIC_NOTIF => "NOTIF",
            HAPTIC_RING => "RING",
            _ => "HAPTIC",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DeviceHealth {
    pub battery_pct: u8,
    pub charging: bool,
    pub battery_temp_tenths_c: i16,
    pub wifi_rssi: i8,
    pub wifi_signal_level: u8,
    pub screen_on: bool,
    pub keyguard_locked: bool,
    pub secure_screen: bool,
    pub interactive: bool,
    pub android_sdk: u8,
    pub free_ram_mb: u32,
}

impl DeviceHealth {
    pub fn from_words(w0: u32, w1: u32, w2: u32) -> Self {
        Self {
            battery_pct: (w0 & 0xFF) as u8,
            charging: ((w0 >> 8) & 0x01) != 0,
            battery_temp_tenths_c: ((w0 >> 16) & 0xFFFF) as u16 as i16,
            wifi_rssi: (w1 & 0xFF) as u8 as i8,
            wifi_signal_level: ((w1 >> 8) & 0x0F) as u8,
            screen_on: ((w1 >> 12) & 0x01) != 0,
            keyguard_locked: ((w1 >> 13) & 0x01) != 0,
            secure_screen: ((w1 >> 14) & 0x01) != 0,
            interactive: ((w1 >> 15) & 0x01) != 0,
            android_sdk: ((w1 >> 16) & 0xFF) as u8,
            free_ram_mb: w2,
        }
    }

    pub fn temp_celsius(&self) -> f32 {
        self.battery_temp_tenths_c as f32 / 10.0
    }
}

pub fn parse_ipv4_be(ip: &str) -> u32 {
    ip.trim()
        .parse::<Ipv4Addr>()
        .map(u32::from)
        .unwrap_or(0)
}

const RING_SIZE: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GamepadEvent {
    Button {
        down: bool,
        keycode: i32,
        flags: i32,
    },
    Axes {
        lx: i16,
        ly: i16,
        rx: i16,
        ry: i16,
    },
    Triggers {
        lt: u16,
        rt: u16,
        hat_x: i8,
        hat_y: i8,
    },
}

#[derive(Debug, Clone)]
pub struct ControlEvent {
    pub seq: i32,
    pub cmd: i32,
    pub p1: i32,
    pub p2: i32,
    pub p3: i32,
    pub text: Option<Vec<u8>>,
}

pub struct ControlEventRing {
    ring: Vec<Option<ControlEvent>>,
    head: usize,
    tail: usize,
    count: usize,
}

impl ControlEventRing {
    pub fn new() -> Self {
        Self {
            ring: vec![None; RING_SIZE],
            head: 0,
            tail: 0,
            count: 0,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn push(&mut self, ev: ControlEvent) {
        if self.count == RING_SIZE {
            self.head = (self.head + 1) & (RING_SIZE - 1);
            self.count -= 1;
        }
        self.ring[self.tail] = Some(ev);
        self.tail = (self.tail + 1) & (RING_SIZE - 1);
        self.count += 1;
    }

    pub fn drain_into(&mut self, out: &mut Vec<ControlEvent>) {
        out.clear();
        while self.count > 0 {
            if let Some(ev) = self.ring[self.head].take() {
                out.push(ev);
            }
            self.head = (self.head + 1) & (RING_SIZE - 1);
            self.count -= 1;
        }
    }

    pub fn coalesce(input: &[ControlEvent], out: &mut Vec<ControlEvent>) {
        out.clear();
        for ev in input {
            if ev.cmd == CMD_MOVE || ev.cmd == CMD_PINCH_MOVE {
                if let Some(last) = out.last_mut() {
                    if last.cmd == ev.cmd {
                        *last = ev.clone();
                        continue;
                    }
                }
            } else if ev.cmd == CMD_SCROLL {
                if let Some(last) = out.last_mut() {
                    if last.cmd == CMD_SCROLL {
                        last.seq = ev.seq;
                        last.p1 = ev.p1;
                        last.p2 = last.p2.saturating_add(ev.p2);
                        last.p3 = last.p3.saturating_add(ev.p3);
                        continue;
                    }
                }
            } else if ev.cmd == CMD_GAMEPAD_EVENT && ev.p1 == GAMEPAD_KIND_AXES {
                if let Some(last) = out.last_mut() {
                    if last.cmd == CMD_GAMEPAD_EVENT && last.p1 == GAMEPAD_KIND_AXES {
                        *last = ev.clone();
                        continue;
                    }
                }
            }
            out.push(ev.clone());
        }
    }

    pub fn serialize(events: &[ControlEvent], buf: &mut Vec<u8>) {
        buf.clear();
        for ev in events {
            buf.extend_from_slice(&CTRL_MAGIC.to_be_bytes());
            buf.extend_from_slice(&ev.seq.to_be_bytes());
            buf.extend_from_slice(&ev.cmd.to_be_bytes());
            if matches!(
                ev.cmd,
                CMD_TEXT_PASTE
                    | CMD_SET_CLIPBOARD
                    | CMD_LAUNCH_PACKAGE
                    | CMD_DISMISS_NOTIF
                    | CMD_COMMIT_TEXT
                    | CMD_TYPE_SECRET
                    | CMD_SET_VIRTUAL_DISPLAY
            ) {
                let bytes = ev.text.as_deref().unwrap_or(&[]);
                buf.extend_from_slice(&(bytes.len() as i32).to_be_bytes());
                buf.extend_from_slice(bytes);
            } else {
                buf.extend_from_slice(&ev.p1.to_be_bytes());
                buf.extend_from_slice(&ev.p2.to_be_bytes());
                buf.extend_from_slice(&ev.p3.to_be_bytes());
            }
        }
    }
}

pub trait ControlListener: Send + Sync {
    fn on_clipboard(&self, text: String);
    fn on_pong(&self, seq: i32);
    fn on_disconnected(&self);
    fn on_audio_status(&self, _status: AudioStatus) {}
    fn on_transport_stats(&self, _stats: TransportStats) {}
    fn on_haptic(&self, _event: HapticEvent) {}
    fn on_device_health(&self, _health: DeviceHealth) {}
}

struct SharedState {
    ring: ControlEventRing,
    wake_pending: bool,
    writer_done: bool,
    closed: bool,
    seq: i32,
}

pub struct ControlClient {
    shared: Arc<(Mutex<SharedState>, Condvar)>,
    stream: AdbByteStream,
}

impl ControlClient {
    pub fn start(stream: impl Into<AdbByteStream>, listener: Option<Arc<dyn ControlListener>>) -> Self {
        let stream: AdbByteStream = stream.into();
        let shared = Arc::new((
            Mutex::new(SharedState {
                ring: ControlEventRing::new(),
                wake_pending: false,
                writer_done: false,
                closed: false,
                seq: 0,
            }),
            Condvar::new(),
        ));

        // Writer thread
        let w_shared = Arc::clone(&shared);
        let w_stream = stream.clone();
        std::thread::Builder::new()
            .name("ctrl-tx".into())
            .spawn(move || {
                let mut drained = Vec::with_capacity(64);
                let mut coalesced = Vec::with_capacity(64);
                let mut tx_buf = Vec::with_capacity(32 * 1024);
                loop {
                    drained.clear();
                    {
                        let (lock, cvar) = &*w_shared;
                        let mut st = lock.lock().unwrap();
                        while st.ring.is_empty() && !st.closed {
                            st.wake_pending = false;
                            st = cvar.wait(st).unwrap();
                        }
                        if !st.ring.is_empty() {
                            st.ring.drain_into(&mut drained);
                        } else if st.closed {
                            break;
                        }
                    }
                    if !drained.is_empty() {
                        ControlEventRing::coalesce(&drained, &mut coalesced);
                        ControlEventRing::serialize(&coalesced, &mut tx_buf);
                        if !tx_buf.is_empty() && w_stream.write_all(&tx_buf).is_err() {
                            break;
                        }
                    }
                }
                let (lock, cvar) = &*w_shared;
                let mut st = lock.lock().unwrap();
                st.writer_done = true;
                cvar.notify_all();
            })
            .ok();

        // Reader thread
        let r_shared = Arc::clone(&shared);
        let r_stream = stream.clone();
        std::thread::Builder::new()
            .name("ctrl-rx".into())
            .spawn(move || {
                let mut hdr = [0u8; 4];
                loop {
                    {
                        let (lock, _) = &*r_shared;
                        if lock.lock().unwrap().closed {
                            break;
                        }
                    }
                    if r_stream.read_exact(&mut hdr).is_err() {
                        break;
                    }
                    let magic = u32::from_be_bytes(hdr);
                    if magic == REPLY_CLIPBOARD {
                        if r_stream.read_exact(&mut hdr).is_err() {
                            break;
                        }
                        let len = i32::from_be_bytes(hdr);
                        if len < 0 || len > 65536 {
                            break;
                        }
                        if len == 0 {
                            if let Some(l) = &listener {
                                l.on_clipboard(String::new());
                            }
                        } else {
                            let mut payload = vec![0u8; len as usize];
                            if r_stream.read_exact(&mut payload).is_err() {
                                break;
                            }
                            let text = String::from_utf8_lossy(&payload).to_string();
                            if let Some(l) = &listener {
                                l.on_clipboard(text);
                            }
                        }
                    } else if magic == REPLY_PONG {
                        if r_stream.read_exact(&mut hdr).is_err() {
                            break;
                        }
                        let seq = i32::from_be_bytes(hdr);
                        if let Some(l) = &listener {
                            l.on_pong(seq);
                        }
                    } else if magic == REPLY_AUDIO_STATUS {
                        let mut words = [0u8; 16];
                        if r_stream.read_exact(&mut words).is_err() {
                            break;
                        }
                        let w0 = u32::from_be_bytes(words[0..4].try_into().unwrap());
                        let w1 = u32::from_be_bytes(words[4..8].try_into().unwrap());
                        let w2 = u32::from_be_bytes(words[8..12].try_into().unwrap());
                        let w3 = u32::from_be_bytes(words[12..16].try_into().unwrap());
                        let status = AudioStatus::from_words(w0, w1, w2, w3);
                        if let Some(l) = &listener {
                            l.on_audio_status(status);
                        }
                    } else if magic == REPLY_TRANSPORT_STATS {
                        let mut words = [0u8; 16];
                        if r_stream.read_exact(&mut words).is_err() {
                            break;
                        }
                        let w0 = u32::from_be_bytes(words[0..4].try_into().unwrap());
                        let w1 = u32::from_be_bytes(words[4..8].try_into().unwrap());
                        let w2 = u32::from_be_bytes(words[8..12].try_into().unwrap());
                        let w3 = u32::from_be_bytes(words[12..16].try_into().unwrap());
                        let stats = TransportStats::from_words(w0, w1, w2, w3);
                        if let Some(l) = &listener {
                            l.on_transport_stats(stats);
                        }
                    } else if magic == REPLY_HAPTIC {
                        let mut words = [0u8; 8];
                        if r_stream.read_exact(&mut words).is_err() {
                            break;
                        }
                        let kind_word = u32::from_be_bytes(words[0..4].try_into().unwrap());
                        let w2 = u32::from_be_bytes(words[4..8].try_into().unwrap());
                        let ev = HapticEvent::from_words(kind_word, w2);
                        if let Some(l) = &listener {
                            l.on_haptic(ev);
                        }
                    } else if magic == REPLY_DEVICE_HEALTH {
                        let mut words = [0u8; 12];
                        if r_stream.read_exact(&mut words).is_err() {
                            break;
                        }
                        let w0 = u32::from_be_bytes(words[0..4].try_into().unwrap());
                        let w1 = u32::from_be_bytes(words[4..8].try_into().unwrap());
                        let w2 = u32::from_be_bytes(words[8..12].try_into().unwrap());
                        let health = DeviceHealth::from_words(w0, w1, w2);
                        if let Some(l) = &listener {
                            l.on_device_health(health);
                        }
                    } else {
                        break;
                    }
                }
                let was_open = !r_shared.0.lock().unwrap().closed;
                if was_open {
                    if let Some(l) = &listener {
                        l.on_disconnected();
                    }
                }
            })
            .ok();

        Self { shared, stream }
    }

    fn enqueue(&self, cmd: i32, p1: i32, p2: i32, p3: i32, text: Option<Vec<u8>>) -> i32 {
        let (lock, cvar) = &*self.shared;
        let mut st = lock.lock().unwrap();
        if st.closed {
            return 0;
        }
        st.seq += 1;
        let cur_seq = st.seq;
        st.ring.push(ControlEvent {
            seq: cur_seq,
            cmd,
            p1,
            p2,
            p3,
            text,
        });
        if !st.wake_pending {
            st.wake_pending = true;
            cvar.notify_all();
        }
        cur_seq
    }

    pub fn send_touch(&self, cmd: i32, norm_x: i32, norm_y: i32) {
        self.enqueue(cmd, norm_x.clamp(0, 65535), norm_y.clamp(0, 65535), 0, None);
    }

    pub fn send_scroll(&self, norm_x: i32, norm_y: i32, v_milli: i32, h_milli: i32) {
        let nx = norm_x.clamp(0, 65535) as u32;
        let ny = norm_y.clamp(0, 65535) as u32;
        let packed = (nx & 0xFFFF) | ((ny & 0xFFFF) << 16);
        self.enqueue(CMD_SCROLL, packed as i32, v_milli, h_milli, None);
    }

    pub fn send_pinch(&self, cmd: i32, nx0: i32, ny0: i32, nx1: i32, ny1: i32) {
        let p1 = ((nx0.clamp(0, 65535) as u32) & 0xFFFF) | (((ny0.clamp(0, 65535) as u32) & 0xFFFF) << 16);
        let p2 = ((nx1.clamp(0, 65535) as u32) & 0xFFFF) | (((ny1.clamp(0, 65535) as u32) & 0xFFFF) << 16);
        self.enqueue(cmd, p1 as i32, p2 as i32, 0, None);
    }

    pub fn send_key_tap(&self, keycode: i32) {
        self.enqueue(CMD_KEY, keycode, 2, 0, None);
    }

    pub fn send_key_action(&self, keycode: i32, action_mode: i32, meta_state: i32) {
        self.enqueue(CMD_KEY, keycode, action_mode, meta_state, None);
    }

    pub fn send_rotate(&self) {
        self.enqueue(CMD_ROTATE, 0, 0, 0, None);
    }

    pub fn send_screen_power(&self, on: bool) {
        self.enqueue(CMD_SCREEN_POWER, if on { 1 } else { 0 }, 0, 0, None);
    }

    pub fn send_request_idr(&self) {
        self.enqueue(CMD_REQUEST_IDR, 0, 0, 0, None);
    }

    pub fn send_keepalive(&self) {
        self.enqueue(CMD_KEEPALIVE, 0, 0, 0, None);
    }

    pub fn send_copy_sync(&self) {
        self.enqueue(CMD_COPY_SYNC, 0, 0, 0, None);
    }

    pub fn send_get_clipboard(&self) {
        self.enqueue(CMD_GET_CLIPBOARD, 0, 0, 0, None);
    }

    pub fn send_ping(&self) -> i32 {
        self.enqueue(CMD_PING, 0, 0, 0, None)
    }

    pub fn send_paste_text(&self, text: &str) {
        self.send_text_cmd(CMD_TEXT_PASTE, text);
    }

    pub fn send_set_clipboard(&self, text: &str) {
        self.send_text_cmd(CMD_SET_CLIPBOARD, text);
    }

    pub fn send_set_vm_display(&self, w: i32, h: i32, dpi: i32) {
        let packed = ((w as u32) & 0xFFFF) | (((h as u32) & 0xFFFF) << 16);
        self.enqueue(CMD_SET_VM_DISPLAY, packed as i32, dpi, 1, None);
    }

    pub fn send_reset_vm_display(&self) {
        self.enqueue(CMD_SET_VM_DISPLAY, 0, 0, 0, None);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn send_audio_config(
        &self,
        media_mode: i32,
        call_mode: i32,
        sync_delay_ms: i32,
        mic_uplink: bool,
        prefer_pcm: bool,
        auto_call_detect: bool,
        prefer_bt_hfp: bool,
        keep_system_audio_on_source: bool,
    ) {
        let flags: u32 = (if mic_uplink { AUDIO_FLAG_MIC_UPLINK } else { 0 })
            | (if prefer_pcm { AUDIO_FLAG_PREFER_PCM } else { 0 })
            | (if auto_call_detect { AUDIO_FLAG_AUTO_CALL_DETECT } else { 0 })
            | (if prefer_bt_hfp { AUDIO_FLAG_PREFER_BT_HFP } else { 0 })
            | (if keep_system_audio_on_source { AUDIO_FLAG_KEEP_SYSTEM_ON_SOURCE } else { 0 });
        let p3 = ((sync_delay_ms.clamp(0, 150) as u32) & 0xFFFF) | ((flags & 0xFFFF) << 16);
        self.enqueue(
            CMD_SET_AUDIO_CONFIG,
            media_mode.clamp(0, 2),
            call_mode.clamp(0, 2),
            p3 as i32,
            None,
        );
    }

    pub fn send_audio_sync_offset(&self, sync_delay_ms: i32) {
        self.enqueue(CMD_SET_AUDIO_SYNC_OFFSET, sync_delay_ms.clamp(0, 150), 0, 0, None);
    }

    pub fn send_orientation(&self, mode: i32, force_ignore_app: bool) {
        self.enqueue(
            CMD_SET_ORIENTATION,
            mode.clamp(0, 5),
            if force_ignore_app { 1 } else { 0 },
            0,
            None,
        );
    }

    pub fn send_receiver_status(
        &self,
        loss_permille: u16,
        fec_permille: u16,
        jitter_ms: u16,
        rtt_ms: u16,
        nack_delta: u16,
        adaptive_enabled: bool,
    ) {
        let p1 = ((loss_permille as u32) & 0xFFFF) | (((fec_permille as u32) & 0xFFFF) << 16);
        let p2 = ((jitter_ms as u32) & 0xFFFF) | (((rtt_ms as u32) & 0xFFFF) << 16);
        let receiver_flags: u32 = if adaptive_enabled { 1 } else { 0 };
        let p3 = ((nack_delta as u32) & 0xFFFF) | ((receiver_flags & 0xFFFF) << 16);
        self.enqueue(
            CMD_RECEIVER_STATUS,
            p1 as i32,
            p2 as i32,
            p3 as i32,
            None,
        );
    }

    pub fn send_nack_idr(&self, frame_seq: u32, base_frag_idx: u16, missing_mask32: u32) {
        self.enqueue(
            CMD_NACK_IDR,
            frame_seq as i32,
            base_frag_idx as i32,
            missing_mask32 as i32,
            None,
        );
    }

    pub fn send_set_multicast(
        &self,
        enable: bool,
        group_ipv4_be: u32,
        video_port: u16,
        audio_port: u16,
    ) {
        let p1 = if enable { 1 } else { 0 };
        let p2 = group_ipv4_be as i32;
        let p3 = ((video_port as u32) & 0xFFFF) | (((audio_port as u32) & 0xFFFF) << 16);
        self.enqueue(CMD_SET_MULTICAST, p1, p2, p3 as i32, None);
    }

    pub fn send_inject_location(
        &self,
        lat: f64,
        lon: f64,
        accuracy_m: f32,
        bearing_deg: f32,
        enabled: bool,
    ) {
        let lat_e6 = (lat * 1_000_000.0)
            .round()
            .clamp(i32::MIN as f64, i32::MAX as f64) as i32;
        let lon_e6 = (lon * 1_000_000.0)
            .round()
            .clamp(i32::MIN as f64, i32::MAX as f64) as i32;
        let acc = (accuracy_m.round().clamp(0.0, 65535.0) as u32) & 0xFFFF;
        let brg = ((bearing_deg.rem_euclid(360.0).round() as u32) & 0x1FF) << 16;
        let en = if enabled { 1u32 << 31 } else { 0 };
        let p3 = (acc | brg | en) as i32;
        self.enqueue(CMD_INJECT_LOCATION, lat_e6, lon_e6, p3, None);
    }

    pub fn send_launch_package(&self, pkg: &str, notif_key: Option<&str>) {
        let clean_pkg = pkg.trim();
        let clean_key = notif_key.map(str::trim).unwrap_or("");
        if clean_pkg.is_empty() && clean_key.is_empty() {
            return;
        }
        let payload = if !clean_key.is_empty() {
            format!("{clean_pkg}\n{clean_key}")
        } else {
            clean_pkg.to_string()
        };
        self.send_text_cmd(CMD_LAUNCH_PACKAGE, &payload);
    }

    pub fn send_dismiss_notif(&self, notif_key: &str) {
        self.send_text_cmd(CMD_DISMISS_NOTIF, notif_key);
    }

    pub fn send_commit_text(&self, text: &str) {
        self.send_text_cmd(CMD_COMMIT_TEXT, text);
    }

    pub fn send_wake_unlock(&self, dismiss_keyguard: bool) {
        let p1 = if dismiss_keyguard { 0 } else { 1 };
        self.enqueue(CMD_WAKE_UNLOCK, p1, 0, 0, None);
    }

    pub fn send_type_secret(&self, secret: &str) {
        self.send_text_cmd(CMD_TYPE_SECRET, secret);
    }

    pub fn send_set_bitrate(&self, bitrate_bps: i32) {
        let clamped = bitrate_bps.clamp(500_000, 50_000_000);
        self.enqueue(CMD_SET_BITRATE, clamped, 0, 0, None);
    }

    pub fn send_set_video_codec(&self, codec_id: u8, feature_mask: u32) {
        self.enqueue(
            CMD_SET_VIDEO_CODEC,
            (codec_id.min(3)) as i32,
            feature_mask as i32,
            0,
            None,
        );
    }

    pub fn send_set_virtual_display(
        &self,
        active: bool,
        width: u16,
        height: u16,
        dpi: u16,
        package_name: Option<&str>,
    ) {
        let payload = if active {
            let pkg = package_name.map(str::trim).unwrap_or("");
            format!("1|{width}|{height}|{dpi}|{pkg}")
        } else {
            "0|0|0|0|".to_string()
        };
        self.send_text_cmd(CMD_SET_VIRTUAL_DISPLAY, &payload);
    }

    pub fn send_set_camera_stream(&self, mode: u8, width: u16, height: u16, fps: u16) {
        let p1 = (mode.min(2)) as i32;
        let p2 = (((width as u32) & 0xFFFF) | (((height as u32) & 0xFFFF) << 16)) as i32;
        let p3 = fps as i32;
        self.enqueue(CMD_SET_CAMERA_STREAM, p1, p2, p3, None);
    }

    pub fn send_gamepad_button(&self, down: bool, android_keycode: i32, flags: i32) {
        let kind = if down {
            GAMEPAD_KIND_BTN_DOWN
        } else {
            GAMEPAD_KIND_BTN_UP
        };
        self.enqueue(CMD_GAMEPAD_EVENT, kind, android_keycode, flags, None);
    }

    pub fn send_gamepad_axes(&self, lx: i16, ly: i16, rx: i16, ry: i16) {
        let p2 = (((lx as u16 as u32) << 16) | (ly as u16 as u32)) as i32;
        let p3 = (((rx as u16 as u32) << 16) | (ry as u16 as u32)) as i32;
        self.enqueue(CMD_GAMEPAD_EVENT, GAMEPAD_KIND_AXES, p2, p3, None);
    }

    pub fn send_gamepad_triggers(&self, lt: u16, rt: u16, hat_x: i8, hat_y: i8) {
        let p2 = (((lt as u32) << 16) | (rt as u32)) as i32;
        let p3 = (((hat_x as u8 as u32) & 0xFF) | (((hat_y as u8 as u32) & 0xFF) << 8)) as i32;
        self.enqueue(CMD_GAMEPAD_EVENT, GAMEPAD_KIND_TRIGGERS, p2, p3, None);
    }

    pub fn send_gamepad_event(&self, event: GamepadEvent) {
        match event {
            GamepadEvent::Button {
                down,
                keycode,
                flags,
            } => self.send_gamepad_button(down, keycode, flags),
            GamepadEvent::Axes { lx, ly, rx, ry } => self.send_gamepad_axes(lx, ly, rx, ry),
            GamepadEvent::Triggers {
                lt,
                rt,
                hat_x,
                hat_y,
            } => self.send_gamepad_triggers(lt, rt, hat_x, hat_y),
        }
    }

    pub fn send_set_thermal_policy(&self, max_temp_tenths_c: u16, vrr_mode: u8) {
        self.enqueue(
            CMD_SET_THERMAL_POLICY,
            max_temp_tenths_c as i32,
            vrr_mode as i32,
            0,
            None,
        );
    }

    pub fn send_set_relay_target(&self, ipv4_be: u32, port: u16) {
        self.enqueue(
            CMD_SET_RELAY_TARGET,
            ipv4_be as i32,
            port as i32,
            0,
            None,
        );
    }

    fn send_text_cmd(&self, cmd: i32, text: &str) {
        if text.is_empty() {
            return;
        }
        let mut bytes = text.as_bytes().to_vec();
        if bytes.len() > 16384 {
            let mut end = 16384;
            while end > 0 && std::str::from_utf8(&bytes[..end]).is_err() {
                end -= 1;
            }
            bytes.truncate(end);
        }
        self.enqueue(cmd, bytes.len() as i32, 0, 0, Some(bytes));
    }

    pub fn send_stop_and_close(&self) {
        self.enqueue(CMD_STOP, 0, 0, 0, None);
        let (lock, cvar) = &*self.shared;
        let deadline = std::time::Instant::now() + Duration::from_millis(140);
        let mut st = lock.lock().unwrap();
        if !st.closed {
            st.closed = true;
            st.wake_pending = true;
            cvar.notify_all();
        }
        while !st.writer_done {
            let rem = deadline.saturating_duration_since(std::time::Instant::now());
            if rem.is_zero() {
                break;
            }
            let res = cvar.wait_timeout(st, rem).unwrap();
            st = res.0;
        }
        self.stream.close();
    }
}

impl Drop for ControlClient {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.shared;
        let mut st = lock.lock().unwrap();
        if !st.closed {
            st.closed = true;
            st.wake_pending = true;
            cvar.notify_all();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_event_ring_conflation_and_wire_serialization() {
        let mut ring = ControlEventRing::new();
        ring.push(ControlEvent { seq: 1, cmd: CMD_DOWN, p1: 1000, p2: 2000, p3: 0, text: None });
        ring.push(ControlEvent { seq: 2, cmd: CMD_MOVE, p1: 1100, p2: 2100, p3: 0, text: None });
        ring.push(ControlEvent { seq: 3, cmd: CMD_MOVE, p1: 1200, p2: 2200, p3: 0, text: None });
        ring.push(ControlEvent { seq: 4, cmd: CMD_UP, p1: 1200, p2: 2200, p3: 0, text: None });

        let mut drained = Vec::new();
        let mut coalesced = Vec::new();
        ring.drain_into(&mut drained);
        ControlEventRing::coalesce(&drained, &mut coalesced);
        assert_eq!(coalesced.len(), 3);
        assert_eq!(coalesced[1].cmd, CMD_MOVE);
        assert_eq!(coalesced[1].p1, 1200);
        assert_eq!(coalesced[1].seq, 3);

        ring.push(ControlEvent { seq: 10, cmd: CMD_SCROLL, p1: 0x1000_1000, p2: 100, p3: -50, text: None });
        ring.push(ControlEvent { seq: 11, cmd: CMD_SCROLL, p1: 0x2000_2000, p2: 250, p3: 20, text: None });
        ring.drain_into(&mut drained);
        ControlEventRing::coalesce(&drained, &mut coalesced);
        assert_eq!(coalesced.len(), 1);
        assert_eq!(coalesced[0].p2, 350);
        assert_eq!(coalesced[0].p3, -30);

        let mut wire = Vec::new();
        let packed_fold = (2208u32 & 0xFFFF) | ((1840u32 & 0xFFFF) << 16);
        let events = vec![
            ControlEvent { seq: 1, cmd: CMD_SET_CLIPBOARD, p1: 3, p2: 0, p3: 0, text: Some(b"abc".to_vec()) },
            ControlEvent { seq: 2, cmd: CMD_SET_VM_DISPLAY, p1: packed_fold as i32, p2: 420, p3: 1, text: None },
        ];
        ControlEventRing::serialize(&events, &mut wire);
        assert_eq!(wire.len(), 19 + 24);
    }

    #[test]
    fn v4_audio_and_orientation_commands_and_status_parse() {
        let mut wire = Vec::new();
        let flags: u32 = 0x01 | 0x02 | 0x04 | 0x08;
        let p3 = (45u32 & 0xFFFF) | ((flags & 0xFFFF) << 16);
        let events = vec![
            ControlEvent { seq: 1, cmd: CMD_SET_AUDIO_CONFIG, p1: 1, p2: 2, p3: p3 as i32, text: None },
            ControlEvent { seq: 2, cmd: CMD_SET_AUDIO_SYNC_OFFSET, p1: 80, p2: 0, p3: 0, text: None },
            ControlEvent { seq: 3, cmd: CMD_SET_ORIENTATION, p1: ORIENT_FORCE_LANDSCAPE, p2: 1, p3: 0, text: None },
        ];
        ControlEventRing::serialize(&events, &mut wire);
        assert_eq!(wire.len(), 72);
        assert_eq!(i32::from_be_bytes(wire[8..12].try_into().unwrap()), CMD_SET_AUDIO_CONFIG);
        assert_eq!(i32::from_be_bytes(wire[20..24].try_into().unwrap()), p3 as i32);
        assert_eq!(i32::from_be_bytes(wire[32..36].try_into().unwrap()), CMD_SET_AUDIO_SYNC_OFFSET);
        assert_eq!(i32::from_be_bytes(wire[56..60].try_into().unwrap()), CMD_SET_ORIENTATION);

        let w0 = 2u32 | (1u32 << 8) | (1u32 << 16) | (3u32 << 24);
        let w1 = 1u32 | (2u32 << 8) | (65u32 << 16);
        let st = AudioStatus::from_words(w0, w1, 2, 0);
        assert_eq!(st.media_mode, 2);
        assert_eq!(st.call_mode, 1);
        assert!(st.in_call);
        assert_eq!(st.mic_uplink_state, 3);
        assert!(st.feedback_tripped);
        assert_eq!(st.capture_backend, 2);
        assert_eq!(st.sync_delay_ms, 65);
        assert_eq!(st.source_rotation, 2);
    }

    #[test]
    fn v5_aeron_commands_and_transport_stats_roundtrip() {
        let loss_pm = 15u16;
        let fec_pm = 120u16;
        let jitter_ms = 22u16;
        let rtt_ms = 48u16;
        let nack_delta = 3u16;
        let p1_sm = ((loss_pm as u32) & 0xFFFF) | (((fec_pm as u32) & 0xFFFF) << 16);
        let p2_sm = ((jitter_ms as u32) & 0xFFFF) | (((rtt_ms as u32) & 0xFFFF) << 16);
        let p3_sm = ((nack_delta as u32) & 0xFFFF) | (1u32 << 16);

        let group_be = parse_ipv4_be("239.255.42.1");
        assert_eq!(group_be, 0xEFFF_2A01);
        let p3_mcast = (5600u32 & 0xFFFF) | ((5601u32 & 0xFFFF) << 16);

        let events = vec![
            ControlEvent { seq: 1, cmd: CMD_RECEIVER_STATUS, p1: p1_sm as i32, p2: p2_sm as i32, p3: p3_sm as i32, text: None },
            ControlEvent { seq: 2, cmd: CMD_NACK_IDR, p1: 77, p2: 4, p3: 0b1011, text: None },
            ControlEvent { seq: 3, cmd: CMD_SET_MULTICAST, p1: 1, p2: group_be as i32, p3: p3_mcast as i32, text: None },
        ];
        let mut wire = Vec::new();
        ControlEventRing::serialize(&events, &mut wire);
        assert_eq!(wire.len(), 72);
        assert_eq!(i32::from_be_bytes(wire[8..12].try_into().unwrap()), CMD_RECEIVER_STATUS);
        assert_eq!(i32::from_be_bytes(wire[12..16].try_into().unwrap()), p1_sm as i32);
        assert_eq!(i32::from_be_bytes(wire[32..36].try_into().unwrap()), CMD_NACK_IDR);
        assert_eq!(i32::from_be_bytes(wire[44..48].try_into().unwrap()), 0b1011);
        assert_eq!(i32::from_be_bytes(wire[56..60].try_into().unwrap()), CMD_SET_MULTICAST);
        assert_eq!(u32::from_be_bytes(wire[64..68].try_into().unwrap()), 0xEFFF_2A01);

        let w0 = 6400u32;
        let w1 = (FEC_LEVEL_HIGH as u32) | ((42u32 & 0xFF_FFFF) << 8);
        let w2 = 1u32 | ((5600u32 & 0xFFFF) << 8) | ((140u32 & 0xFF) << 24);
        let w3 = 0xEFFF_2A01u32;
        let ts = TransportStats::from_words(w0, w1, w2, w3);
        assert_eq!(ts.applied_bitrate_kbps, 6400);
        assert_eq!(ts.fec_level, FEC_LEVEL_HIGH);
        assert_eq!(ts.fec_label(), "High");
        assert_eq!(ts.nack_retransmits_total, 42);
        assert!(ts.multicast_active);
        assert_eq!(ts.multicast_video_port, 5600);
        assert_eq!(ts.pacing_us_per_pkt, 140);
        assert_eq!(ts.multicast_group_ipv4_be, 0xEFFF_2A01);
        assert_eq!(ts.multicast_group_str(), "239.255.42.1");

        // Also test Stream reader decoding REPLY_TRANSPORT_STATS
        let (c_sock, mut s_sock) = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let a = l.local_addr().unwrap();
            let c = std::net::TcpStream::connect(a).unwrap();
            let (s, _) = l.accept().unwrap();
            (c, s)
        };
        use std::io::Write;
        let mut reply = Vec::with_capacity(20);
        reply.extend_from_slice(&REPLY_TRANSPORT_STATS.to_be_bytes());
        reply.extend_from_slice(&w0.to_be_bytes());
        reply.extend_from_slice(&w1.to_be_bytes());
        reply.extend_from_slice(&w2.to_be_bytes());
        reply.extend_from_slice(&w3.to_be_bytes());
        s_sock.write_all(&reply).unwrap();
        s_sock.flush().unwrap();

        struct L { tx: std::sync::mpsc::Sender<TransportStats> }
        impl ControlListener for L {
            fn on_clipboard(&self, _text: String) {}
            fn on_pong(&self, _seq: i32) {}
            fn on_disconnected(&self) {}
            fn on_transport_stats(&self, stats: TransportStats) {
                let _ = self.tx.send(stats);
            }
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let stream = crate::adb_usb::HostAdbStream::from_tcp(c_sock).unwrap();
        let client = ControlClient::start(AdbByteStream::Host(stream), Some(Arc::new(L { tx })));
        let got = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(got, ts);
        drop(s_sock);
        client.send_stop_and_close();
    }

    #[test]
    fn v6_haptic_device_health_and_commands_roundtrip() {
        // Test HapticEvent decode
        let h_w2 = (35u32 & 0xFFFF) | ((180u32 & 0xFF) << 16);
        let h = HapticEvent::from_words(HAPTIC_CLICK as u32, h_w2);
        assert_eq!(h.kind, HAPTIC_CLICK);
        assert_eq!(h.duration_ms, 35);
        assert_eq!(h.intensity, 180);
        assert_eq!(h.kind_label(), "CLICK");

        // Test DeviceHealth decode including signed negative battery temp and signed Wi-Fi RSSI
        let temp_neg: i16 = -45; // -4.5 C
        let rssi_neg: i8 = -63;
        let w0_neg = (87u32 & 0xFF) | (1u32 << 8) | (((temp_neg as u16) as u32) << 16);
        let w1_neg = ((rssi_neg as u8) as u32) | ((3u32 & 0x0F) << 8) | (1u32 << 12) | (35u32 << 16);
        let w2_ram = 4096u32;
        let dh_neg = DeviceHealth::from_words(w0_neg, w1_neg, w2_ram);
        assert_eq!(dh_neg.battery_pct, 87);
        assert!(dh_neg.charging);
        assert_eq!(dh_neg.battery_temp_tenths_c, -45);
        assert!((dh_neg.temp_celsius() - (-4.5)).abs() < 0.01);
        assert_eq!(dh_neg.wifi_rssi, -63);
        assert_eq!(dh_neg.wifi_signal_level, 3);
        assert!(dh_neg.screen_on);
        assert_eq!(dh_neg.android_sdk, 35);
        assert_eq!(dh_neg.free_ram_mb, 4096);

        let temp_pos: i16 = 342; // 34.2 C
        let w0_pos = (54u32 & 0xFF) | (((temp_pos as u16) as u32) << 16);
        let dh_pos = DeviceHealth::from_words(w0_pos, w1_neg, 2048);
        assert!(!dh_pos.charging);
        assert!((dh_pos.temp_celsius() - 34.2).abs() < 0.01);

        // Test wire serialization of CMD_INJECT_LOCATION, CMD_LAUNCH_PACKAGE, CMD_DISMISS_NOTIF, CMD_COMMIT_TEXT, and audio flag 0x10
        let commit_bytes = "Xin chào Việt Nam".as_bytes().to_vec();
        let launch_bytes = "com.example.chat\n0|com.example.chat|42".as_bytes().to_vec();
        let dismiss_bytes = "0|com.example.chat|42".as_bytes().to_vec();
        let p3_loc = (12u32 & 0xFFFF) | ((90u32 & 0x1FF) << 16) | (1u32 << 31);
        let p3_aud = (25u32 & 0xFFFF) | ((AUDIO_FLAG_KEEP_SYSTEM_ON_SOURCE & 0xFFFF) << 16);

        let events = vec![
            ControlEvent { seq: 1, cmd: CMD_INJECT_LOCATION, p1: 10_776_889, p2: 106_700_806, p3: p3_loc as i32, text: None },
            ControlEvent { seq: 2, cmd: CMD_LAUNCH_PACKAGE, p1: launch_bytes.len() as i32, p2: 0, p3: 0, text: Some(launch_bytes.clone()) },
            ControlEvent { seq: 3, cmd: CMD_DISMISS_NOTIF, p1: dismiss_bytes.len() as i32, p2: 0, p3: 0, text: Some(dismiss_bytes.clone()) },
            ControlEvent { seq: 4, cmd: CMD_COMMIT_TEXT, p1: commit_bytes.len() as i32, p2: 0, p3: 0, text: Some(commit_bytes.clone()) },
            ControlEvent { seq: 5, cmd: CMD_SET_AUDIO_CONFIG, p1: 2, p2: 0, p3: p3_aud as i32, text: None },
        ];
        let mut wire = Vec::new();
        ControlEventRing::serialize(&events, &mut wire);
        let expected_len = 24
            + (16 + launch_bytes.len())
            + (16 + dismiss_bytes.len())
            + (16 + commit_bytes.len())
            + 24;
        assert_eq!(wire.len(), expected_len);
        assert_eq!(i32::from_be_bytes(wire[8..12].try_into().unwrap()), CMD_INJECT_LOCATION);
        assert_eq!(i32::from_be_bytes(wire[12..16].try_into().unwrap()), 10_776_889);
        assert_eq!(i32::from_be_bytes(wire[16..20].try_into().unwrap()), 106_700_806);
        assert_eq!(i32::from_be_bytes(wire[20..24].try_into().unwrap()), p3_loc as i32);

        // Test reader loop parsing REPLY_HAPTIC (12B) + REPLY_DEVICE_HEALTH (16B) + REPLY_PONG (8B) back-to-back
        let (c_sock, mut s_sock) = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let a = l.local_addr().unwrap();
            let c = std::net::TcpStream::connect(a).unwrap();
            let (s, _) = l.accept().unwrap();
            (c, s)
        };
        use std::io::Write;
        let mut stream_bytes = Vec::new();
        stream_bytes.extend_from_slice(&REPLY_HAPTIC.to_be_bytes());
        stream_bytes.extend_from_slice(&(HAPTIC_CLICK as u32).to_be_bytes());
        stream_bytes.extend_from_slice(&h_w2.to_be_bytes());
        stream_bytes.extend_from_slice(&REPLY_DEVICE_HEALTH.to_be_bytes());
        stream_bytes.extend_from_slice(&w0_neg.to_be_bytes());
        stream_bytes.extend_from_slice(&w1_neg.to_be_bytes());
        stream_bytes.extend_from_slice(&w2_ram.to_be_bytes());
        stream_bytes.extend_from_slice(&REPLY_PONG.to_be_bytes());
        stream_bytes.extend_from_slice(&99i32.to_be_bytes());
        s_sock.write_all(&stream_bytes).unwrap();
        s_sock.flush().unwrap();

        struct L6 {
            tx_h: std::sync::mpsc::Sender<HapticEvent>,
            tx_d: std::sync::mpsc::Sender<DeviceHealth>,
            tx_p: std::sync::mpsc::Sender<i32>,
        }
        impl ControlListener for L6 {
            fn on_clipboard(&self, _text: String) {}
            fn on_pong(&self, seq: i32) {
                let _ = self.tx_p.send(seq);
            }
            fn on_disconnected(&self) {}
            fn on_haptic(&self, ev: HapticEvent) {
                let _ = self.tx_h.send(ev);
            }
            fn on_device_health(&self, health: DeviceHealth) {
                let _ = self.tx_d.send(health);
            }
        }
        let (tx_h, rx_h) = std::sync::mpsc::channel();
        let (tx_d, rx_d) = std::sync::mpsc::channel();
        let (tx_p, rx_p) = std::sync::mpsc::channel();
        let stream = crate::adb_usb::HostAdbStream::from_tcp(c_sock).unwrap();
        let client = ControlClient::start(
            AdbByteStream::Host(stream),
            Some(Arc::new(L6 { tx_h, tx_d, tx_p })),
        );
        assert_eq!(rx_h.recv_timeout(Duration::from_secs(2)).unwrap(), h);
        assert_eq!(rx_d.recv_timeout(Duration::from_secs(2)).unwrap(), dh_neg);
        assert_eq!(rx_p.recv_timeout(Duration::from_secs(2)).unwrap(), 99);
        drop(s_sock);
        client.send_stop_and_close();

        // Test lockscreen/FLAG_SECURE bits 13/14/15 and CMD_WAKE_UNLOCK / CMD_TYPE_SECRET serialization
        let w1_sec = ((-58i8) as u8 as u32)
            | (4u32 << 8)
            | (1u32 << 12)
            | (1u32 << 13)
            | (1u32 << 14)
            | (1u32 << 15)
            | (31u32 << 16);
        let dh_sec = DeviceHealth::from_words(w0_neg, w1_sec, w2_ram);
        assert!(dh_sec.screen_on && dh_sec.keyguard_locked && dh_sec.secure_screen && dh_sec.interactive);

        let mut sec_wire = Vec::new();
        let secret_bytes = b"pin9876\n".to_vec();
        ControlEventRing::serialize(
            &[
                ControlEvent {
                    seq: 201,
                    cmd: CMD_WAKE_UNLOCK,
                    p1: 0,
                    p2: 0,
                    p3: 0,
                    text: None,
                },
                ControlEvent {
                    seq: 202,
                    cmd: CMD_TYPE_SECRET,
                    p1: secret_bytes.len() as i32,
                    p2: 0,
                    p3: 0,
                    text: Some(secret_bytes.clone()),
                },
                ControlEvent {
                    seq: 203,
                    cmd: CMD_SET_BITRATE,
                    p1: 12_000_000,
                    p2: 0,
                    p3: 0,
                    text: None,
                },
            ],
            &mut sec_wire,
        );
        assert_eq!(sec_wire.len(), 24 + 16 + secret_bytes.len() + 24);
        assert_eq!(i32::from_be_bytes(sec_wire[8..12].try_into().unwrap()), CMD_WAKE_UNLOCK);
        assert_eq!(i32::from_be_bytes(sec_wire[32..36].try_into().unwrap()), CMD_TYPE_SECRET);
        let br_off = 24 + 16 + secret_bytes.len();
        assert_eq!(i32::from_be_bytes(sec_wire[br_off + 8..br_off + 12].try_into().unwrap()), CMD_SET_BITRATE);
        assert_eq!(i32::from_be_bytes(sec_wire[br_off + 12..br_off + 16].try_into().unwrap()), 12_000_000);
    }

    #[test]
    fn v7_opcodes_transport_stats_unpack_and_control_udp_dscp() {
        // 1. TransportStats bit unpacking across all v7 flags
        let w0 = 14_500u32;
        let w1 = (FEC_LEVEL_NORMAL as u32)
            | (1u32 << 2) // active_codec = HEVC
            | 0x10        // rs_fec_active
            | 0x20        // thermal_throttled
            | 0x40        // vrr_idle
            | 0x80        // virtual_display_active
            | ((0x0012_3456u32) << 8);
        let w2 = (80u32 << 24) | (5600u32 << 8) | 1u32;
        let w3 = parse_ipv4_be("239.255.42.1");
        let ts = TransportStats::from_words(w0, w1, w2, w3);
        assert_eq!(ts.applied_bitrate_kbps, 14_500);
        assert_eq!(ts.fec_level, FEC_LEVEL_NORMAL);
        assert_eq!(ts.fec_label(), "Norm");
        assert_eq!(ts.active_codec, 1);
        assert_eq!(ts.codec_label(), "HEVC");
        assert!(ts.rs_fec_active);
        assert!(ts.thermal_throttled);
        assert!(ts.vrr_idle);
        assert!(ts.virtual_display_active);
        assert_eq!(ts.nack_retransmits_total, 0x0012_3456);
        assert!(ts.multicast_active);
        assert_eq!(ts.multicast_video_port, 5600);
        assert_eq!(ts.pacing_us_per_pkt, 80);

        let ts_av1 = TransportStats::from_words(4000, (FEC_LEVEL_HIGH as u32) | (2u32 << 2) | (9u32 << 8), 0, 0);
        assert_eq!(ts_av1.fec_level, FEC_LEVEL_HIGH);
        assert_eq!(ts_av1.active_codec, 2);
        assert_eq!(ts_av1.codec_label(), "AV1");
        assert!(!ts_av1.rs_fec_active);
        assert!(!ts_av1.thermal_throttled);
        assert!(!ts_av1.vrr_idle);
        assert!(!ts_av1.virtual_display_active);
        assert_eq!(ts_av1.nack_retransmits_total, 9);

        // 2. ControlClient typed methods -> exact wire bytes over loopback TCP
        let (c_sock, mut s_sock) = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let a = l.local_addr().unwrap();
            let c = std::net::TcpStream::connect(a).unwrap();
            let (s, _) = l.accept().unwrap();
            (c, s)
        };
        s_sock.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let stream = crate::adb_usb::HostAdbStream::from_tcp(c_sock).unwrap();
        let client = ControlClient::start(AdbByteStream::Host(stream), None);

        let feature_mask = CODEC_FEATURE_INTRA_REFRESH
            | CODEC_FEATURE_LOW_LATENCY
            | CODEC_FEATURE_IDLE_ZERO_VRR
            | CODEC_FEATURE_THERMAL_ABR
            | CODEC_FEATURE_RS_FEC;
        client.send_set_video_codec(VIDEO_CODEC_HEVC as u8, feature_mask);
        client.send_set_virtual_display(true, 1080, 2160, 420, Some("com.android.settings"));
        client.send_set_virtual_display(false, 0, 0, 0, None);
        client.send_set_camera_stream(CAMERA_STREAM_REAR as u8, 1280, 720, 30);
        client.send_gamepad_event(GamepadEvent::Button {
            down: true,
            keycode: 96,
            flags: 0,
        });
        client.send_gamepad_event(GamepadEvent::Axes {
            lx: -16384,
            ly: 16384,
            rx: 512,
            ry: -512,
        });
        client.send_gamepad_event(GamepadEvent::Triggers {
            lt: 65535,
            rt: 12345,
            hat_x: -1,
            hat_y: 1,
        });
        client.send_set_thermal_policy(400, 1);
        let relay_ip = parse_ipv4_be("203.0.113.10");
        client.send_set_relay_target(relay_ip, 5570);
        std::thread::sleep(Duration::from_millis(60));
        client.send_stop_and_close();

        use std::io::Read;
        let mut wire = Vec::new();
        let _ = s_sock.read_to_end(&mut wire);

        let mut cmds: Vec<(i32, i32, i32, i32, Option<String>)> = Vec::new();
        let mut off = 0usize;
        while off + 16 <= wire.len() {
            let magic = u32::from_be_bytes(wire[off..off + 4].try_into().unwrap());
            assert_eq!(magic, CTRL_MAGIC);
            let cmd = i32::from_be_bytes(wire[off + 8..off + 12].try_into().unwrap());
            let p1 = i32::from_be_bytes(wire[off + 12..off + 16].try_into().unwrap());
            if cmd == CMD_SET_VIRTUAL_DISPLAY {
                let slen = p1 as usize;
                let s = std::str::from_utf8(&wire[off + 16..off + 16 + slen])
                    .unwrap()
                    .to_string();
                cmds.push((cmd, p1, 0, 0, Some(s)));
                off += 16 + slen;
            } else {
                let p2 = i32::from_be_bytes(wire[off + 16..off + 20].try_into().unwrap());
                let p3 = i32::from_be_bytes(wire[off + 20..off + 24].try_into().unwrap());
                cmds.push((cmd, p1, p2, p3, None));
                off += 24;
            }
        }
        assert_eq!(off, wire.len());
        assert_eq!(cmds[0], (CMD_SET_VIDEO_CODEC, 1, feature_mask as i32, 0, None));
        assert_eq!(
            cmds[1],
            (
                CMD_SET_VIRTUAL_DISPLAY,
                36,
                0,
                0,
                Some("1|1080|2160|420|com.android.settings".to_string())
            )
        );
        assert_eq!(
            cmds[2],
            (CMD_SET_VIRTUAL_DISPLAY, 8, 0, 0, Some("0|0|0|0|".to_string()))
        );
        assert_eq!(
            cmds[3],
            (
                CMD_SET_CAMERA_STREAM,
                1,
                (1280u32 | (720u32 << 16)) as i32,
                30,
                None
            )
        );
        assert_eq!(cmds[4], (CMD_GAMEPAD_EVENT, GAMEPAD_KIND_BTN_DOWN, 96, 0, None));
        let axes_p2 = ((((-16384i16) as u16 as u32) << 16) | ((16384i16) as u16 as u32)) as i32;
        let axes_p3 = (((512i16 as u16 as u32) << 16) | ((-512i16) as u16 as u32)) as i32;
        assert_eq!(cmds[5], (CMD_GAMEPAD_EVENT, GAMEPAD_KIND_AXES, axes_p2, axes_p3, None));
        let trig_p2 = ((65535u32 << 16) | 12345u32) as i32;
        let trig_p3 = ((((-1i8) as u8 as u32) & 0xFF) | (((1i8 as u8 as u32) & 0xFF) << 8)) as i32;
        assert_eq!(cmds[6], (CMD_GAMEPAD_EVENT, GAMEPAD_KIND_TRIGGERS, trig_p2, trig_p3, None));
        assert_eq!(cmds[7], (CMD_SET_THERMAL_POLICY, 400, 1, 0, None));
        assert_eq!(cmds[8], (CMD_SET_RELAY_TARGET, relay_ip as i32, 5570, 0, None));
        assert_eq!(cmds[9].0, CMD_STOP);

        // 3. Control UDP socket DSCP QoS (0xB8 or fallback 0x80)
        let ctrl_udp = bind_control_udp_socket(0).unwrap();
        let tos = socket2::SockRef::from(&ctrl_udp).tos().unwrap();
        assert!(
            tos == DSCP_EF_TOS || tos == DSCP_CS4_TOS,
            "unexpected UDP control IP_TOS: 0x{tos:02x}"
        );
    }
}
