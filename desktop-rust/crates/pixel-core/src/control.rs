use crate::adb_usb::AdbByteStream;
use std::net::Ipv4Addr;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

pub const CTRL_MAGIC: u32 = 0x55445043; // "UDPC"
pub const REPLY_CLIPBOARD: u32 = 0x55445052; // "UDPR"
pub const REPLY_PONG: u32 = 0x55445050; // "UDPP"
pub const REPLY_AUDIO_STATUS: u32 = 0x55445045; // "UDPE"
pub const REPLY_TRANSPORT_STATS: u32 = 0x55445054; // "UDPT"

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
            fec_level: (w1 & 0xFF) as u8,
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

    pub fn multicast_group_str(&self) -> String {
        if self.multicast_group_ipv4_be == 0 {
            String::new()
        } else {
            Ipv4Addr::from(self.multicast_group_ipv4_be).to_string()
        }
    }
}

pub fn parse_ipv4_be(ip: &str) -> u32 {
    ip.trim()
        .parse::<Ipv4Addr>()
        .map(u32::from)
        .unwrap_or(0)
}

const RING_SIZE: usize = 256;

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
            if ev.cmd == CMD_TEXT_PASTE || ev.cmd == CMD_SET_CLIPBOARD {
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
    ) {
        let flags: u32 = (if mic_uplink { 0x01 } else { 0 })
            | (if prefer_pcm { 0x02 } else { 0 })
            | (if auto_call_detect { 0x04 } else { 0 })
            | (if prefer_bt_hfp { 0x08 } else { 0 });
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
}
