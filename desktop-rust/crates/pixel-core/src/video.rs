use crate::adb_usb::AdbByteStream;
use std::net::UdpSocket;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const MAGIC_VIDEO: u32 = 0x5544504D; // "UDPM"
pub const MAGIC_VIDEO_STREAM: u32 = 0x55445056; // "UDPV"
pub const HEADER_SIZE: usize = 20;
pub const STREAM_HEADER_SIZE: usize = 18;
pub const MAX_CHUNK_SIZE: usize = 1340;
pub const MAX_FEC_GROUPS: usize = 4;

pub const FLAG_CONFIG: u8 = 0x01;
pub const FLAG_KEYFRAME: u8 = 0x02;
pub const FLAG_FEC: u8 = 0x04;

const RING_SIZE: usize = 16;
const RING_MASK: usize = 15;
const STALE_CUTOFF_NS: u64 = 100_000_000; // 100ms
const IDR_COOLDOWN_NS: u64 = 250_000_000; // 250ms

#[derive(Debug, Clone, Default)]
pub struct VideoTelemetry {
    pub fps: i32,
    pub mbps: f64,
    pub fec_recovered: u64,
    pub dropped_frames: u64,
    pub corrupt_gaps: u64,
    pub delivered_frames: u64,
    pub video_width: i32,
    pub video_height: i32,
}

pub trait VideoListener: Send + Sync {
    fn on_annexb_frame(&self, data: &[u8], vid_w: i32, vid_h: i32, is_config: bool, is_key: bool);
    fn on_request_idr(&self);
    fn on_telemetry(&self, telemetry: VideoTelemetry);
    fn on_source_rotation(&self, _rot: u8) {}
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SlotState {
    Empty,
    Receiving,
    ReadyWaitingOrder,
}

pub struct VideoReassemblySlot {
    state: SlotState,
    pub frame_seq: u32,
    pub data_count: usize,
    pub fec_count: usize,
    pub flags: u8,
    pub video_width: i32,
    pub video_height: i32,
    pub created_at_ns: u64,

    chunk_bufs: Vec<[u8; MAX_CHUNK_SIZE]>,
    chunk_lens: Vec<i32>,
    received_count: usize,

    fec_bufs: Vec<[u8; MAX_CHUNK_SIZE]>,
    fec_len_xors: [i32; MAX_FEC_GROUPS],
    fec_received: [bool; MAX_FEC_GROUPS],
    last_fec_recovered: bool,
}

impl VideoReassemblySlot {
    pub fn new() -> Self {
        Self {
            state: SlotState::Empty,
            frame_seq: 0,
            data_count: 0,
            fec_count: 1,
            flags: 0,
            video_width: 0,
            video_height: 0,
            created_at_ns: 0,
            chunk_bufs: vec![[0u8; MAX_CHUNK_SIZE]; 64],
            chunk_lens: vec![-1; 64],
            received_count: 0,
            fec_bufs: vec![[0u8; MAX_CHUNK_SIZE]; MAX_FEC_GROUPS],
            fec_len_xors: [0; MAX_FEC_GROUPS],
            fec_received: [false; MAX_FEC_GROUPS],
            last_fec_recovered: false,
        }
    }

    fn ensure_capacity(&mut self, dc: usize) {
        if self.chunk_bufs.len() < dc {
            let target = (dc + 16).min(1024);
            self.chunk_bufs.resize(target, [0u8; MAX_CHUNK_SIZE]);
            self.chunk_lens.resize(target, -1);
        }
    }

    pub fn begin(
        &mut self,
        frame_seq: u32,
        data_count: usize,
        fec_count: usize,
        flags: u8,
        vid_w: i32,
        vid_h: i32,
        now_ns: u64,
    ) {
        self.ensure_capacity(data_count);
        self.frame_seq = frame_seq;
        self.data_count = data_count;
        self.fec_count = fec_count.clamp(1, MAX_FEC_GROUPS);
        self.flags = flags;
        self.video_width = vid_w;
        self.video_height = vid_h;
        self.created_at_ns = now_ns;
        self.received_count = 0;
        self.last_fec_recovered = false;
        self.chunk_lens[..data_count].fill(-1);
        self.fec_received.fill(false);
        self.fec_len_xors.fill(0);
        self.state = SlotState::Receiving;
    }

    pub fn reset(&mut self) {
        self.state = SlotState::Empty;
        self.frame_seq = 0;
        self.data_count = 0;
        self.flags = 0;
        self.received_count = 0;
        self.last_fec_recovered = false;
    }

    pub fn store_data_chunk(&mut self, frag_idx: usize, payload: &[u8]) {
        if frag_idx >= self.data_count || self.chunk_lens[frag_idx] >= 0 {
            return;
        }
        let len = payload.len().min(MAX_CHUNK_SIZE);
        self.chunk_bufs[frag_idx][..len].copy_from_slice(&payload[..len]);
        self.chunk_lens[frag_idx] = len as i32;
        self.received_count += 1;
    }

    pub fn store_fec_chunk(&mut self, group_idx: usize, len_xor: i32, payload: &[u8]) {
        if group_idx >= self.fec_count || self.fec_received[group_idx] {
            return;
        }
        self.fec_bufs[group_idx].fill(0);
        let take = payload.len().min(MAX_CHUNK_SIZE);
        self.fec_bufs[group_idx][..take].copy_from_slice(&payload[..take]);
        self.fec_len_xors[group_idx] = len_xor;
        self.fec_received[group_idx] = true;
    }

    pub fn try_complete_in_place(&mut self) -> bool {
        if self.data_count == 0 {
            return false;
        }
        if self.received_count == self.data_count {
            return true;
        }
        let mut recovered_any = false;
        for g in 0..self.fec_count {
            if !self.fec_received[g] {
                continue;
            }
            let mut missing_idx: Option<usize> = None;
            let mut missing_count = 0usize;
            let mut idx = g;
            while idx < self.data_count {
                if self.chunk_lens[idx] < 0 {
                    missing_idx = Some(idx);
                    missing_count += 1;
                    if missing_count > 1 {
                        break;
                    }
                }
                idx += self.fec_count;
            }
            if missing_count == 1 {
                if let Some(m_idx) = missing_idx {
                    let mut recovered_len = self.fec_len_xors[g];
                    let mut j = g;
                    while j < self.data_count {
                        if j != m_idx && self.chunk_lens[j] >= 0 {
                            recovered_len ^= self.chunk_lens[j];
                        }
                        j += self.fec_count;
                    }
                    if recovered_len > 0 && (recovered_len as usize) <= MAX_CHUNK_SIZE {
                        let rlen = recovered_len as usize;
                        self.chunk_bufs[m_idx][..rlen].copy_from_slice(&self.fec_bufs[g][..rlen]);
                        let mut k = g;
                        while k < self.data_count {
                            if k != m_idx && self.chunk_lens[k] >= 0 {
                                let klen = (self.chunk_lens[k] as usize).min(rlen);
                                for b in 0..klen {
                                    self.chunk_bufs[m_idx][b] ^= self.chunk_bufs[k][b];
                                }
                            }
                            k += self.fec_count;
                        }
                        self.chunk_lens[m_idx] = recovered_len;
                        self.received_count += 1;
                        recovered_any = true;
                    }
                }
            }
        }
        if recovered_any {
            self.last_fec_recovered = true;
        }
        self.received_count == self.data_count
    }

    pub fn copy_assembled_into(&self, dst: &mut Vec<u8>) -> usize {
        dst.clear();
        for i in 0..self.data_count {
            if self.chunk_lens[i] > 0 {
                let len = self.chunk_lens[i] as usize;
                dst.extend_from_slice(&self.chunk_bufs[i][..len]);
            }
        }
        dst.len()
    }
}

struct ReceiverCore {
    slots: Vec<VideoReassemblySlot>,
    scratch: Vec<u8>,
    synced_first_idr: bool,
    last_delivered_seq: u32,
    last_pli_request_ns: u64,
    frames_in_window: i32,
    bytes_in_window: u64,
    delivered_total: u64,
    fec_total: u64,
    dropped_total: u64,
    corrupt_gaps_prevented: u64,
    last_stats_ns: u64,
    last_vid_w: i32,
    last_vid_h: i32,
    listener: Arc<dyn VideoListener>,
}

impl ReceiverCore {
    fn new(listener: Arc<dyn VideoListener>, now_ns: u64) -> Self {
        let mut slots = Vec::with_capacity(RING_SIZE);
        for _ in 0..RING_SIZE {
            slots.push(VideoReassemblySlot::new());
        }
        Self {
            slots,
            scratch: Vec::with_capacity(256 * 1024),
            synced_first_idr: false,
            last_delivered_seq: 0,
            last_pli_request_ns: 0,
            frames_in_window: 0,
            bytes_in_window: 0,
            delivered_total: 0,
            fec_total: 0,
            dropped_total: 0,
            corrupt_gaps_prevented: 0,
            last_stats_ns: now_ns,
            last_vid_w: 0,
            last_vid_h: 0,
            listener,
        }
    }

    fn feed_packet(&mut self, pkt: &[u8], now_ns: u64) {
        if pkt.len() > HEADER_SIZE && u32::from_be_bytes(pkt[0..4].try_into().unwrap()) == MAGIC_VIDEO {
            let frame_seq = u32::from_be_bytes(pkt[4..8].try_into().unwrap());
            let frag_idx = u16::from_be_bytes(pkt[8..10].try_into().unwrap()) as usize;
            let data_count = u16::from_be_bytes(pkt[10..12].try_into().unwrap()) as usize;
            let flags = pkt[12];
            let fec_count = ((pkt[13] >> 4) & 0x0F).clamp(1, 4) as usize;
            let payload_len = u16::from_be_bytes(pkt[14..16].try_into().unwrap()) as usize;
            let vid_w = u16::from_be_bytes(pkt[16..18].try_into().unwrap()) as i32;
            let vid_h = u16::from_be_bytes(pkt[18..20].try_into().unwrap()) as i32;

            self.bytes_in_window += pkt.len() as u64;
            self.handle_packet(
                frame_seq,
                frag_idx,
                data_count,
                fec_count,
                flags,
                payload_len,
                vid_w,
                vid_h,
                pkt,
                now_ns,
            );
        }
        self.prune_stale_buckets(now_ns);
        self.emit_telemetry_if_due(now_ns);
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_packet(
        &mut self,
        frame_seq: u32,
        frag_idx: usize,
        data_count: usize,
        fec_count: usize,
        flags: u8,
        payload_len: usize,
        vid_w: i32,
        vid_h: i32,
        pkt: &[u8],
        now_ns: u64,
    ) {
        if self.last_delivered_seq != 0 && frame_seq <= self.last_delivered_seq {
            return;
        }
        let slot_idx = (frame_seq as usize) & RING_MASK;
        if self.slots[slot_idx].state == SlotState::ReadyWaitingOrder && self.slots[slot_idx].frame_seq == frame_seq {
            return;
        }
        if !self.synced_first_idr && (flags & (FLAG_KEYFRAME | FLAG_CONFIG)) == 0 {
            self.request_idr_limited(now_ns);
            return;
        }
        if data_count == 0 || data_count > 1024 {
            return;
        }

        let slot = &mut self.slots[slot_idx];
        if slot.state == SlotState::Empty {
            slot.begin(
                frame_seq,
                data_count,
                fec_count,
                flags & (FLAG_CONFIG | FLAG_KEYFRAME),
                vid_w,
                vid_h,
                now_ns,
            );
        } else if slot.frame_seq != frame_seq {
            if frame_seq < slot.frame_seq {
                return;
            }
            if (flags & FLAG_KEYFRAME) != 0 {
                self.dropped_total += 1;
                slot.begin(
                    frame_seq,
                    data_count,
                    fec_count,
                    flags & (FLAG_CONFIG | FLAG_KEYFRAME),
                    vid_w,
                    vid_h,
                    now_ns,
                );
            } else {
                self.trigger_gap_recovery(now_ns, true);
                return;
            }
        } else {
            slot.flags |= flags & (FLAG_CONFIG | FLAG_KEYFRAME);
            if vid_w > 0 && vid_h > 0 {
                slot.video_width = vid_w;
                slot.video_height = vid_h;
            }
        }

        let body = &pkt[HEADER_SIZE..];
        if (flags & FLAG_FEC) != 0 {
            if frag_idx >= data_count {
                let group_idx = frag_idx - data_count;
                let take = body.len().min(MAX_CHUNK_SIZE);
                if group_idx < self.slots[slot_idx].fec_count && take > 0 {
                    self.slots[slot_idx].store_fec_chunk(group_idx, payload_len as i32, &body[..take]);
                }
            }
        } else if frag_idx < data_count {
            let take = payload_len.min(body.len());
            if take > 0 {
                self.slots[slot_idx].store_data_chunk(frag_idx, &body[..take]);
            }
        }

        if self.slots[slot_idx].try_complete_in_place() {
            if self.slots[slot_idx].last_fec_recovered {
                self.fec_total += 1;
            }
            let is_config = (self.slots[slot_idx].flags & FLAG_CONFIG) != 0;
            let is_key = (self.slots[slot_idx].flags & FLAG_KEYFRAME) != 0;
            let is_strictly_next = self.last_delivered_seq == 0 || frame_seq == self.last_delivered_seq + 1;

            if is_key || is_strictly_next {
                self.slots[slot_idx].copy_assembled_into(&mut self.scratch);
                let fw = self.slots[slot_idx].video_width;
                let fh = self.slots[slot_idx].video_height;
                self.slots[slot_idx].reset();

                if is_key {
                    let mut cleared = 0u64;
                    for s in &mut self.slots {
                        if s.state != SlotState::Empty && s.frame_seq < frame_seq {
                            s.reset();
                            cleared += 1;
                        }
                    }
                    self.dropped_total += cleared;
                }

                self.deliver_assembled(fw, fh, is_config, is_key, now_ns);
                self.last_delivered_seq = frame_seq;
                self.drain_consecutive_ready(now_ns);
            } else if !self.synced_first_idr {
                self.slots[slot_idx].reset();
                self.request_idr_limited(now_ns);
            } else {
                self.slots[slot_idx].state = SlotState::ReadyWaitingOrder;
                self.slots[slot_idx].created_at_ns = now_ns;
            }
        }
    }

    fn deliver_assembled(&mut self, vid_w: i32, vid_h: i32, is_config: bool, is_key: bool, now_ns: u64) {
        if self.scratch.is_empty() {
            return;
        }
        if vid_w > 0 && vid_h > 0 {
            self.last_vid_w = vid_w;
            self.last_vid_h = vid_h;
        }
        if is_key {
            self.synced_first_idr = true;
        } else if !is_config && !self.synced_first_idr {
            self.request_idr_limited(now_ns);
            return;
        }
        if !is_config {
            self.frames_in_window += 1;
            self.delivered_total += 1;
        }
        self.listener
            .on_annexb_frame(&self.scratch, vid_w, vid_h, is_config, is_key);
    }

    fn drain_consecutive_ready(&mut self, now_ns: u64) {
        loop {
            let next_seq = self.last_delivered_seq + 1;
            let idx = (next_seq as usize) & RING_MASK;
            if self.slots[idx].state != SlotState::ReadyWaitingOrder || self.slots[idx].frame_seq != next_seq {
                break;
            }
            self.slots[idx].copy_assembled_into(&mut self.scratch);
            let is_config = (self.slots[idx].flags & FLAG_CONFIG) != 0;
            let is_key = (self.slots[idx].flags & FLAG_KEYFRAME) != 0;
            let fw = self.slots[idx].video_width;
            let fh = self.slots[idx].video_height;
            self.slots[idx].reset();
            self.deliver_assembled(fw, fh, is_config, is_key, now_ns);
            self.last_delivered_seq = next_seq;
        }
    }

    fn trigger_gap_recovery(&mut self, now_ns: u64, preserve_fresh_idrs: bool) {
        let mut cleared = 0u64;
        for s in &mut self.slots {
            if s.state == SlotState::Empty {
                continue;
            }
            let is_stale = now_ns.saturating_sub(s.created_at_ns) > STALE_CUTOFF_NS;
            if s.state == SlotState::ReadyWaitingOrder
                || is_stale
                || !preserve_fresh_idrs
                || (s.flags & FLAG_KEYFRAME) == 0
            {
                s.reset();
                cleared += 1;
            }
        }
        self.dropped_total += cleared.max(1);
        self.corrupt_gaps_prevented += 1;
        self.synced_first_idr = false;
        self.request_idr_limited(now_ns);
    }

    fn prune_stale_buckets(&mut self, now_ns: u64) {
        let mut has_stale = false;
        let mut ready_count = 0usize;
        for s in &self.slots {
            if s.state == SlotState::Empty {
                continue;
            }
            if now_ns.saturating_sub(s.created_at_ns) > STALE_CUTOFF_NS {
                has_stale = true;
            }
            if s.state == SlotState::ReadyWaitingOrder {
                ready_count += 1;
            }
        }
        if !has_stale && ready_count <= 8 {
            return;
        }
        self.trigger_gap_recovery(now_ns, true);
    }

    fn request_idr_limited(&mut self, now_ns: u64) {
        if now_ns.saturating_sub(self.last_pli_request_ns) > IDR_COOLDOWN_NS {
            self.last_pli_request_ns = now_ns;
            self.listener.on_request_idr();
        }
    }

    fn emit_telemetry_if_due(&mut self, now_ns: u64) {
        let elapsed = now_ns.saturating_sub(self.last_stats_ns);
        if elapsed < 1_000_000_000 {
            return;
        }
        let secs = (elapsed as f64) / 1_000_000_000.0;
        let fps = ((self.frames_in_window as f64) / secs).round() as i32;
        let mbps = ((self.bytes_in_window as f64) * 8.0) / (secs * 1_000_000.0);
        self.frames_in_window = 0;
        self.bytes_in_window = 0;
        self.last_stats_ns = now_ns;
        self.listener.on_telemetry(VideoTelemetry {
            fps,
            mbps,
            fec_recovered: self.fec_total,
            dropped_frames: self.dropped_total,
            corrupt_gaps: self.corrupt_gaps_prevented,
            delivered_frames: self.delivered_total,
            video_width: self.last_vid_w,
            video_height: self.last_vid_h,
        });
    }
}

pub struct UdpVideoReceiver {
    pub local_port: u16,
    socket: Option<UdpSocket>,
    running: Arc<AtomicBool>,
    core: Option<ReceiverCore>,
}

impl UdpVideoReceiver {
    pub fn bind(listener: Arc<dyn VideoListener>) -> Result<Self, String> {
        let sock = UdpSocket::bind("0.0.0.0:0").map_err(|e| format!("UDP bind failed: {e}"))?;
        let s2 = socket2::SockRef::from(&sock);
        let _ = s2.set_recv_buffer_size(4 * 1024 * 1024);
        let _ = sock.set_read_timeout(Some(Duration::from_millis(15)));
        let local_port = sock.local_addr().map(|a| a.port()).unwrap_or(0);
        Ok(Self {
            local_port,
            socket: Some(sock),
            running: Arc::new(AtomicBool::new(false)),
            core: Some(ReceiverCore::new(listener, 0)),
        })
    }

    pub fn new_for_test(listener: Arc<dyn VideoListener>) -> Self {
        Self {
            local_port: 0,
            socket: None,
            running: Arc::new(AtomicBool::new(false)),
            core: Some(ReceiverCore::new(listener, 1_000_000_000)),
        }
    }

    pub fn feed_raw_for_test(&mut self, pkt: &[u8], now_ns: u64) {
        if let Some(core) = &mut self.core {
            core.feed_packet(pkt, now_ns);
        }
    }

    pub fn corrupt_gaps_prevented(&self) -> u64 {
        self.core.as_ref().map(|c| c.corrupt_gaps_prevented).unwrap_or(0)
    }

    pub fn fec_total(&self) -> u64 {
        self.core.as_ref().map(|c| c.fec_total).unwrap_or(0)
    }

    pub fn start(&mut self) {
        if self.running.swap(true, Ordering::SeqCst) {
            return;
        }
        let Some(sock) = self.socket.take() else {
            return;
        };
        let Some(mut core) = self.core.take() else {
            return;
        };
        let running = Arc::clone(&self.running);
        let start = Instant::now();
        core.last_stats_ns = 0;

        std::thread::Builder::new()
            .name("udp-video-rx".into())
            .spawn(move || {
                let mut buf = [0u8; 2048];
                while running.load(Ordering::Relaxed) {
                    let now_ns = start.elapsed().as_nanos() as u64;
                    match sock.recv_from(&mut buf) {
                        Ok((n, _)) => core.feed_packet(&buf[..n], now_ns),
                        Err(e)
                            if e.kind() == std::io::ErrorKind::WouldBlock
                                || e.kind() == std::io::ErrorKind::TimedOut =>
                        {
                            core.prune_stale_buckets(now_ns);
                            core.emit_telemetry_if_due(now_ns);
                        }
                        Err(_) => {
                            if !running.load(Ordering::Relaxed) {
                                break;
                            }
                        }
                    }
                }
            })
            .ok();
    }

    pub fn stop(&self) {
        self.running.store(false, Ordering::SeqCst);
    }
}

impl Drop for UdpVideoReceiver {
    fn drop(&mut self) {
        self.stop();
    }
}

pub struct StreamVideoReceiver {
    stream: AdbByteStream,
    running: Arc<AtomicBool>,
}

impl StreamVideoReceiver {
    pub fn start(stream: AdbByteStream, listener: Arc<dyn VideoListener>) -> Self {
        let running = Arc::new(AtomicBool::new(true));
        let r_run = Arc::clone(&running);
        let r_stream = stream.clone();
        std::thread::Builder::new()
            .name("stream-video-rx".into())
            .spawn(move || {
                let mut hdr = [0u8; STREAM_HEADER_SIZE];
                let mut payload = Vec::with_capacity(256 * 1024);
                let mut frames_in_window = 0i32;
                let mut bytes_in_window = 0u64;
                let mut delivered_total = 0u64;
                let mut last_stats = Instant::now();
                let mut last_w = 0i32;
                let mut last_h = 0i32;
                let mut last_rot = 255u8;

                while r_run.load(Ordering::Relaxed) {
                    if r_stream.read_exact(&mut hdr).is_err() {
                        break;
                    }
                    let magic = u32::from_be_bytes(hdr[0..4].try_into().unwrap());
                    if magic != MAGIC_VIDEO_STREAM {
                        break;
                    }
                    let _frame_seq = u32::from_be_bytes(hdr[4..8].try_into().unwrap());
                    let flags = hdr[8];
                    let rot = hdr[9] & 0x03;
                    let vid_w = u16::from_be_bytes(hdr[10..12].try_into().unwrap()) as i32;
                    let vid_h = u16::from_be_bytes(hdr[12..14].try_into().unwrap()) as i32;
                    let payload_len = u32::from_be_bytes(hdr[14..18].try_into().unwrap()) as usize;
                    if payload_len > 16 * 1024 * 1024 {
                        break;
                    }
                    payload.resize(payload_len, 0);
                    if payload_len > 0 && r_stream.read_exact(&mut payload[..payload_len]).is_err() {
                        break;
                    }

                    if rot != last_rot {
                        last_rot = rot;
                        listener.on_source_rotation(rot);
                    }
                    let is_config = (flags & FLAG_CONFIG) != 0;
                    let is_key = (flags & FLAG_KEYFRAME) != 0;
                    if vid_w > 0 && vid_h > 0 {
                        last_w = vid_w;
                        last_h = vid_h;
                    }
                    if payload_len > 0 {
                        if !is_config {
                            frames_in_window += 1;
                            delivered_total += 1;
                        }
                        bytes_in_window += (STREAM_HEADER_SIZE + payload_len) as u64;
                        listener.on_annexb_frame(&payload[..payload_len], vid_w, vid_h, is_config, is_key);
                    }

                    let elapsed = last_stats.elapsed();
                    if elapsed >= Duration::from_secs(1) {
                        let secs = elapsed.as_secs_f64();
                        let fps = ((frames_in_window as f64) / secs).round() as i32;
                        let mbps = ((bytes_in_window as f64) * 8.0) / (secs * 1_000_000.0);
                        frames_in_window = 0;
                        bytes_in_window = 0;
                        last_stats = Instant::now();
                        listener.on_telemetry(VideoTelemetry {
                            fps,
                            mbps,
                            fec_recovered: 0,
                            dropped_frames: 0,
                            corrupt_gaps: 0,
                            delivered_frames: delivered_total,
                            video_width: last_w,
                            video_height: last_h,
                        });
                    }
                }
            })
            .ok();

        Self { stream, running }
    }

    pub fn stop(&self) {
        if self.running.swap(false, Ordering::SeqCst) {
            self.stream.close();
        }
    }
}

impl Drop for StreamVideoReceiver {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    struct TestListener {
        emitted: AtomicUsize,
        idr_reqs: AtomicUsize,
    }

    impl VideoListener for TestListener {
        fn on_annexb_frame(&self, _data: &[u8], _vid_w: i32, _vid_h: i32, _is_config: bool, _is_key: bool) {
            self.emitted.fetch_add(1, Ordering::SeqCst);
        }
        fn on_request_idr(&self) {
            self.idr_reqs.fetch_add(1, Ordering::SeqCst);
        }
        fn on_telemetry(&self, _telemetry: VideoTelemetry) {}
    }

    fn make_udp_pkt(seq: u32, frag_idx: u16, dc: u16, flags: u8, fc: u8, plen: u16, body: &[u8]) -> Vec<u8> {
        let mut p = Vec::with_capacity(HEADER_SIZE + body.len());
        p.extend_from_slice(&MAGIC_VIDEO.to_be_bytes());
        p.extend_from_slice(&seq.to_be_bytes());
        p.extend_from_slice(&frag_idx.to_be_bytes());
        p.extend_from_slice(&dc.to_be_bytes());
        p.push(flags);
        p.push((fc & 0x0F) << 4);
        p.extend_from_slice(&plen.to_be_bytes());
        p.extend_from_slice(&928u16.to_be_bytes());
        p.extend_from_slice(&1920u16.to_be_bytes());
        p.extend_from_slice(body);
        p
    }

    #[test]
    fn xor_fec_and_sequence_gap_gate() {
        let mut slot = VideoReassemblySlot::new();
        let chunks: Vec<Vec<u8>> = (0..16)
            .map(|i| {
                let len = if i == 15 { 433 } else { 1340 };
                (0..len).map(|b| ((b * 31 + i * 17 + 7) & 0xFF) as u8).collect()
            })
            .collect();
        let orig: Vec<u8> = chunks.iter().flatten().copied().collect();

        let fec_count = 4usize;
        let mut fec_bufs = vec![[0u8; MAX_CHUNK_SIZE]; fec_count];
        let mut fec_len_xors = [0i32; MAX_FEC_GROUPS];
        let mut fec_max_lens = [0usize; MAX_FEC_GROUPS];
        for (i, ch) in chunks.iter().enumerate() {
            let g = i % fec_count;
            for (b, byte) in ch.iter().enumerate() {
                fec_bufs[g][b] ^= *byte;
            }
            fec_len_xors[g] ^= ch.len() as i32;
            fec_max_lens[g] = fec_max_lens[g].max(ch.len());
        }

        slot.begin(45, chunks.len(), fec_count, 0, 928, 1920, 0);
        for (i, ch) in chunks.iter().enumerate() {
            if !(5..=8).contains(&i) {
                slot.store_data_chunk(i, ch);
            }
        }
        for g in 0..fec_count {
            slot.store_fec_chunk(g, fec_len_xors[g], &fec_bufs[g][..fec_max_lens[g]]);
        }
        assert!(slot.try_complete_in_place() && slot.last_fec_recovered);
        let mut assembled = Vec::new();
        slot.copy_assembled_into(&mut assembled);
        assert_eq!(assembled, orig);

        let tl = Arc::new(TestListener {
            emitted: AtomicUsize::new(0),
            idr_reqs: AtomicUsize::new(0),
        });
        let mut rx = UdpVideoReceiver::new_for_test(tl.clone());
        let idr = [0u8, 0, 0, 1, 0x65, 1, 2, 3, 4];
        let p_frame = [0u8, 0, 0, 1, 0x41, 9, 8, 7];

        let mut t = 1_000_000_000u64;
        rx.feed_raw_for_test(&make_udp_pkt(1, 0, 1, FLAG_CONFIG | FLAG_KEYFRAME, 1, idr.len() as u16, &idr), t);
        assert_eq!(tl.emitted.load(Ordering::SeqCst), 1);

        t += 16_000_000;
        rx.feed_raw_for_test(&make_udp_pkt(2, 0, 1, 0, 1, p_frame.len() as u16, &p_frame), t);
        assert_eq!(tl.emitted.load(Ordering::SeqCst), 2);

        // Gap on seq 3 -> seq 4 must not emit
        t += 16_000_000;
        rx.feed_raw_for_test(&make_udp_pkt(3, 0, 4, 0, 2, 4, &[1, 2, 3, 4]), t);
        t += 5_000_000;
        rx.feed_raw_for_test(&make_udp_pkt(4, 0, 1, 0, 1, p_frame.len() as u16, &p_frame), t);
        assert_eq!(tl.emitted.load(Ordering::SeqCst), 2);

        t += 110_000_000;
        rx.feed_raw_for_test(&[], t);
        assert!(tl.idr_reqs.load(Ordering::SeqCst) >= 1 && rx.corrupt_gaps_prevented() >= 1);
    }

    #[test]
    fn stream_video_receiver_parses_18b_udpv_frames() {
        use crate::adb_usb::AdbHostClient;
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::mpsc;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let sps_pps = vec![0u8, 0, 0, 1, 0x67, 0x42, 0x80, 0x1F, 0, 0, 0, 1, 0x68, 0xCE, 0x3C, 0x80];
        let idr = vec![0u8, 0, 0, 1, 0x65, 0x88, 0x84, 0x21];
        let p_frame = vec![0u8, 0, 0, 1, 0x41, 0x9A, 0x11];
        let exp_sps = sps_pps.clone();
        let exp_idr = idr.clone();
        let exp_p = p_frame.clone();

        std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut lbuf = [0u8; 4];
            for _ in 0..2 {
                s.read_exact(&mut lbuf).unwrap();
                let n = usize::from_str_radix(std::str::from_utf8(&lbuf).unwrap(), 16).unwrap();
                let mut cmd = vec![0u8; n];
                s.read_exact(&mut cmd).unwrap();
                s.write_all(b"OKAY").unwrap();
            }
            let write_udpv = |sock: &mut std::net::TcpStream, seq: u32, flags: u8, rot: u8, w: u16, h: u16, body: &[u8]| {
                let mut pkt = Vec::with_capacity(STREAM_HEADER_SIZE + body.len());
                pkt.extend_from_slice(&MAGIC_VIDEO_STREAM.to_be_bytes());
                pkt.extend_from_slice(&seq.to_be_bytes());
                pkt.push(flags);
                pkt.push(rot);
                pkt.extend_from_slice(&w.to_be_bytes());
                pkt.extend_from_slice(&h.to_be_bytes());
                pkt.extend_from_slice(&(body.len() as u32).to_be_bytes());
                pkt.extend_from_slice(body);
                sock.write_all(&pkt).unwrap();
            };
            write_udpv(&mut s, 1, FLAG_CONFIG, 1, 1440, 2960, &sps_pps);
            write_udpv(&mut s, 2, FLAG_KEYFRAME, 1, 1440, 2960, &idr);
            write_udpv(&mut s, 3, 0, 1, 1440, 2960, &p_frame);
            s.flush().unwrap();
            std::thread::sleep(Duration::from_millis(120));
        });

        struct SL {
            tx: mpsc::Sender<(Vec<u8>, i32, i32, bool, bool)>,
            rot_tx: mpsc::Sender<u8>,
        }
        impl VideoListener for SL {
            fn on_annexb_frame(&self, data: &[u8], vid_w: i32, vid_h: i32, is_config: bool, is_key: bool) {
                let _ = self.tx.send((data.to_vec(), vid_w, vid_h, is_config, is_key));
            }
            fn on_request_idr(&self) {}
            fn on_telemetry(&self, _t: VideoTelemetry) {}
            fn on_source_rotation(&self, rot: u8) {
                let _ = self.rot_tx.send(rot);
            }
        }
        let (tx, rx) = mpsc::channel();
        let (rot_tx, rot_rx) = mpsc::channel();
        let client = AdbHostClient::with_addr(addr, "USB1", false);
        let stream = client.open_localabstract_raw_with_retry("udpmirror_vid", Duration::from_secs(2)).unwrap();
        let receiver = StreamVideoReceiver::start(AdbByteStream::Host(stream), Arc::new(SL { tx, rot_tx }));

        let f1 = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(f1, (exp_sps, 1440, 2960, true, false));
        let f2 = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(f2, (exp_idr, 1440, 2960, false, true));
        let f3 = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(f3, (exp_p, 1440, 2960, false, false));
        assert_eq!(rot_rx.recv_timeout(Duration::from_secs(2)).unwrap(), 1);
        receiver.stop();
    }
}
