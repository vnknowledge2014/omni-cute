use crate::adb_usb::AdbByteStream;
use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub const MAGIC_VIDEO: u32 = 0x5544504D; // "UDPM"
pub const MAGIC_VIDEO_STREAM: u32 = 0x55445056; // "UDPV"
pub const HEADER_SIZE: usize = 20;
pub const STREAM_HEADER_SIZE: usize = 18;
pub const MAX_CHUNK_SIZE: usize = 1340;
pub const MAX_RS_FEC_PAYLOAD: usize = MAX_CHUNK_SIZE + 2;
pub const MAX_FEC_GROUPS: usize = 4;

pub const FLAG_CONFIG: u8 = 0x01;
pub const FLAG_KEYFRAME: u8 = 0x02;
pub const FLAG_FEC: u8 = 0x04;
pub const FLAG_RETRANSMIT: u8 = 0x08;
pub const FLAG_CODEC_HEVC: u8 = 0x10;
pub const FLAG_CODEC_AV1: u8 = 0x20;
pub const FLAG_RS_FEC: u8 = 0x40;
pub const FLAG_CAMERA_STREAM: u8 = 0x80;

const FRAME_FLAGS_MASK: u8 =
    FLAG_CONFIG | FLAG_KEYFRAME | FLAG_CODEC_HEVC | FLAG_CODEC_AV1 | FLAG_RS_FEC | FLAG_CAMERA_STREAM;

pub const DSCP_BEST_EFFORT_TOS: u32 = 0x00;
pub const DSCP_EF_TOS: u32 = 0xB8;
pub const DSCP_CS4_TOS: u32 = 0x80;

pub(crate) fn apply_udp_dscp_tos(sock: &socket2::Socket) -> u32 {
    // Keep bulk UDP video in WMM AC_BE (0x00) instead of AC_VO (0xB8 EF) so high-rate
    // bursts never starve AC_BE TCP :5555 ADB control or reconnect handshakes on shared Wi-Fi.
    let _ = sock.set_tos(DSCP_BEST_EFFORT_TOS);
    DSCP_BEST_EFFORT_TOS
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum VideoCodec {
    #[default]
    H264 = 0,
    Hevc = 1,
    Av1 = 2,
}

impl VideoCodec {
    pub fn from_flags(flags: u8) -> Self {
        if (flags & FLAG_CODEC_AV1) != 0 {
            Self::Av1
        } else if (flags & FLAG_CODEC_HEVC) != 0 {
            Self::Hevc
        } else {
            Self::H264
        }
    }

    pub fn from_id(id: u8) -> Self {
        match id {
            1 => Self::Hevc,
            2 => Self::Av1,
            _ => Self::H264,
        }
    }
}

pub const DEFAULT_MULTICAST_GROUP: &str = "239.255.42.1";
pub const DEFAULT_MULTICAST_VIDEO_PORT: u16 = 5600;
pub const DEFAULT_MULTICAST_AUDIO_PORT: u16 = 5601;

const RING_SIZE: usize = 16;
const RING_MASK: usize = 15;
const STALE_CUTOFF_NS: u64 = 100_000_000; // 100ms
const IDR_COOLDOWN_NS: u64 = 250_000_000; // 250ms
const IDR_NACK_AGE_NS: u64 = 12_000_000; // 12ms
const IDR_NACK_COOLDOWN_NS: u64 = 18_000_000; // 18ms
const IDR_NACK_MAX_RETRIES: u8 = 2;
const STATUS_REPORT_INTERVAL_NS: u64 = 200_000_000; // 200ms
const BURST_DRAIN_MAX: usize = 32;

#[derive(Debug, Clone, Default)]
pub struct VideoTelemetry {
    pub fps: i32,
    pub mbps: f64,
    pub fec_recovered: u64,
    pub rs_fec_recovered: u64,
    pub dropped_frames: u64,
    pub corrupt_gaps: u64,
    pub delivered_frames: u64,
    pub nack_recovered: u64,
    pub nack_sent: u64,
    pub jitter_ms: f32,
    pub loss_permille: u16,
    pub fec_permille: u16,
    pub video_width: i32,
    pub video_height: i32,
    pub active_codec: VideoCodec,
}

pub trait VideoListener: Send + Sync {
    fn on_annexb_frame(&self, data: &[u8], vid_w: i32, vid_h: i32, is_config: bool, is_key: bool);
    #[allow(clippy::too_many_arguments)]
    fn on_video_frame(
        &self,
        data: &[u8],
        vid_w: i32,
        vid_h: i32,
        is_config: bool,
        is_key: bool,
        _codec: VideoCodec,
        _is_camera: bool,
    ) {
        self.on_annexb_frame(data, vid_w, vid_h, is_config, is_key);
    }
    fn on_request_idr(&self);
    fn on_telemetry(&self, telemetry: VideoTelemetry);
    fn on_source_rotation(&self, _rot: u8) {}
    fn on_nack_idr(&self, _frame_seq: u32, _base_frag_idx: u16, _missing_mask32: u32) {}
    fn on_status_report(
        &self,
        _loss_permille: u16,
        _fec_permille: u16,
        _jitter_ms: u16,
        _nack_delta: u16,
    ) {
    }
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

    fec_bufs: Vec<[u8; MAX_RS_FEC_PAYLOAD]>,
    fec_lens: [usize; MAX_FEC_GROUPS],
    fec_len_xors: [i32; MAX_FEC_GROUPS],
    fec_received: [bool; MAX_FEC_GROUPS],
    last_fec_recovered: bool,
    last_rs_fec_recovered: bool,
    pub last_nack_ns: u64,
    pub nack_retries: u8,
    pub saw_fec_or_tail: bool,
    pub had_retransmit: bool,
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
            fec_bufs: vec![[0u8; MAX_RS_FEC_PAYLOAD]; MAX_FEC_GROUPS],
            fec_lens: [0; MAX_FEC_GROUPS],
            fec_len_xors: [0; MAX_FEC_GROUPS],
            fec_received: [false; MAX_FEC_GROUPS],
            last_fec_recovered: false,
            last_rs_fec_recovered: false,
            last_nack_ns: 0,
            nack_retries: 0,
            saw_fec_or_tail: false,
            had_retransmit: false,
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
        self.last_rs_fec_recovered = false;
        self.last_nack_ns = 0;
        self.nack_retries = 0;
        self.saw_fec_or_tail = false;
        self.had_retransmit = false;
        self.chunk_lens[..data_count].fill(-1);
        self.fec_received.fill(false);
        self.fec_lens.fill(0);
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
        self.last_rs_fec_recovered = false;
        self.last_nack_ns = 0;
        self.nack_retries = 0;
        self.saw_fec_or_tail = false;
        self.had_retransmit = false;
        self.fec_lens.fill(0);
    }

    pub fn store_data_chunk(&mut self, frag_idx: usize, payload: &[u8]) -> bool {
        if frag_idx >= self.data_count || self.chunk_lens[frag_idx] >= 0 {
            return false;
        }
        let len = payload.len().min(MAX_CHUNK_SIZE);
        self.chunk_bufs[frag_idx][..len].copy_from_slice(&payload[..len]);
        self.chunk_lens[frag_idx] = len as i32;
        self.received_count += 1;
        true
    }

    pub fn missing_chunk_window(&self) -> Option<(u16, u32)> {
        if self.data_count == 0 {
            return None;
        }
        let mut first_missing: Option<usize> = None;
        let mut missing_total = 0usize;
        for i in 0..self.data_count {
            if self.chunk_lens[i] < 0 {
                if first_missing.is_none() {
                    first_missing = Some(i);
                }
                missing_total += 1;
            }
        }
        if missing_total == 0 || missing_total > 32 {
            return None;
        }
        let base = first_missing?;
        let mut mask = 0u32;
        for k in 0..32usize {
            let idx = base + k;
            if idx >= self.data_count {
                break;
            }
            if self.chunk_lens[idx] < 0 {
                mask |= 1u32 << k;
            }
        }
        if mask == 0 {
            None
        } else {
            Some((base as u16, mask))
        }
    }

    pub fn store_fec_chunk(&mut self, group_idx: usize, len_xor: i32, payload: &[u8]) {
        if group_idx >= self.fec_count || self.fec_received[group_idx] {
            return;
        }
        self.fec_bufs[group_idx].fill(0);
        let take = payload.len().min(MAX_RS_FEC_PAYLOAD);
        self.fec_bufs[group_idx][..take].copy_from_slice(&payload[..take]);
        self.fec_lens[group_idx] = take;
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
        if (self.flags & FLAG_RS_FEC) != 0
            && self.data_count <= crate::reed_solomon::RS_MAX_DATA_SHARDS
            && self.fec_count <= crate::reed_solomon::RS_MAX_FEC_SHARDS
        {
            let missing_count = self.data_count.saturating_sub(self.received_count);
            let received_rs_parities = self.fec_received[..self.fec_count]
                .iter()
                .zip(self.fec_lens[..self.fec_count].iter())
                .filter(|(&ok, &len)| ok && len >= 2)
                .count();
            if missing_count >= 1
                && missing_count <= received_rs_parities
                && missing_count <= self.fec_count
            {
                let mut parity_opts: [Option<&[u8]>; MAX_FEC_GROUPS] = [None; MAX_FEC_GROUPS];
                for p in 0..self.fec_count {
                    if self.fec_received[p] && self.fec_lens[p] >= 2 {
                        parity_opts[p] = Some(&self.fec_bufs[p][..self.fec_lens[p]]);
                    }
                }
                let dc = self.data_count;
                let fc = self.fec_count;
                let chunk_bufs = &self.chunk_bufs;
                let chunk_lens = &self.chunk_lens;
                if let Ok(recovered) = crate::reed_solomon::decode_missing_shards_in_place(
                    dc,
                    fc,
                    |idx| {
                        let l = chunk_lens[idx];
                        if l >= 0 {
                            Some(&chunk_bufs[idx][..l as usize])
                        } else {
                            None
                        }
                    },
                    &parity_opts[..fc],
                ) {
                    if recovered
                        .iter()
                        .all(|(_, bytes)| bytes.len() <= MAX_CHUNK_SIZE)
                    {
                        for (idx, bytes) in recovered {
                            let rlen = bytes.len();
                            self.chunk_bufs[idx][..rlen].copy_from_slice(&bytes);
                            self.chunk_lens[idx] = rlen as i32;
                            self.received_count += 1;
                        }
                        self.last_fec_recovered = true;
                        self.last_rs_fec_recovered = true;
                    }
                }
            }
            return self.received_count == self.data_count;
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
    rs_fec_recovered_total: u64,
    dropped_total: u64,
    corrupt_gaps_prevented: u64,
    nack_recovered_total: u64,
    nack_sent_total: u64,
    last_stats_ns: u64,
    last_status_report_ns: u64,
    win_delivered: u64,
    win_dropped: u64,
    win_fec_recovered: u64,
    win_nack_sent: u16,
    last_loss_permille: u16,
    last_fec_permille: u16,
    last_frame_rx_ns: u64,
    last_frame_rx_seq: u32,
    last_frame_dt_ms: f32,
    jitter_ms: f32,
    last_vid_w: i32,
    last_vid_h: i32,
    last_active_codec: VideoCodec,
    last_source_rot: Option<u8>,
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
            rs_fec_recovered_total: 0,
            dropped_total: 0,
            corrupt_gaps_prevented: 0,
            nack_recovered_total: 0,
            nack_sent_total: 0,
            last_stats_ns: now_ns,
            last_status_report_ns: now_ns,
            win_delivered: 0,
            win_dropped: 0,
            win_fec_recovered: 0,
            win_nack_sent: 0,
            last_loss_permille: 0,
            last_fec_permille: 0,
            last_frame_rx_ns: 0,
            last_frame_rx_seq: 0,
            last_frame_dt_ms: 0.0,
            jitter_ms: 0.0,
            last_vid_w: 0,
            last_vid_h: 0,
            last_active_codec: VideoCodec::H264,
            last_source_rot: None,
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
            let src_rot = pkt[13] & 0x03;
            if self.last_source_rot != Some(src_rot) {
                self.last_source_rot = Some(src_rot);
                self.listener.on_source_rotation(src_rot);
            }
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
        self.emit_status_report_if_due(now_ns);
        self.emit_telemetry_if_due(now_ns);
    }

    fn record_arrival_jitter(&mut self, frame_seq: u32, now_ns: u64) {
        if frame_seq <= self.last_frame_rx_seq {
            return;
        }
        if self.last_frame_rx_seq > 0 {
            let dt_ms = (now_ns.saturating_sub(self.last_frame_rx_ns) as f32) / 1_000_000.0;
            if dt_ms <= 120.0 {
                if self.last_frame_dt_ms > 0.0 {
                    let delta = (dt_ms - self.last_frame_dt_ms).abs();
                    self.jitter_ms += (delta - self.jitter_ms) / 8.0;
                }
                self.last_frame_dt_ms = dt_ms;
            } else {
                self.last_frame_dt_ms = 0.0;
            }
        }
        self.last_frame_rx_ns = now_ns;
        self.last_frame_rx_seq = frame_seq;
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
        self.record_arrival_jitter(frame_seq, now_ns);

        let slot = &mut self.slots[slot_idx];
        if slot.state == SlotState::Empty {
            slot.begin(
                frame_seq,
                data_count,
                fec_count,
                flags & FRAME_FLAGS_MASK,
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
                self.win_dropped += 1;
                slot.begin(
                    frame_seq,
                    data_count,
                    fec_count,
                    flags & FRAME_FLAGS_MASK,
                    vid_w,
                    vid_h,
                    now_ns,
                );
            } else {
                self.trigger_gap_recovery(now_ns, true);
                return;
            }
        } else {
            slot.flags |= flags & FRAME_FLAGS_MASK;
            if vid_w > 0 && vid_h > 0 {
                slot.video_width = vid_w;
                slot.video_height = vid_h;
            }
        }

        let body = &pkt[HEADER_SIZE..];
        if (flags & FLAG_FEC) != 0 {
            self.slots[slot_idx].saw_fec_or_tail = true;
            if frag_idx >= data_count {
                let group_idx = frag_idx - data_count;
                let take = if (flags & FLAG_RS_FEC) != 0 && payload_len >= 2 && payload_len <= body.len() {
                    payload_len
                } else {
                    body.len()
                }
                .min(MAX_RS_FEC_PAYLOAD);
                if group_idx < self.slots[slot_idx].fec_count && take > 0 {
                    self.slots[slot_idx].store_fec_chunk(group_idx, payload_len as i32, &body[..take]);
                }
            }
        } else if frag_idx < data_count {
            if frag_idx + 1 == data_count {
                self.slots[slot_idx].saw_fec_or_tail = true;
            }
            let take = payload_len.min(body.len());
            if take > 0 && self.slots[slot_idx].store_data_chunk(frag_idx, &body[..take]) && (flags & FLAG_RETRANSMIT) != 0 {
                self.slots[slot_idx].had_retransmit = true;
            }
        }

        if self.slots[slot_idx].try_complete_in_place() {
            if self.slots[slot_idx].last_fec_recovered {
                self.fec_total += 1;
                self.win_fec_recovered += 1;
                if self.slots[slot_idx].last_rs_fec_recovered {
                    self.rs_fec_recovered_total += 1;
                }
            }
            if self.slots[slot_idx].had_retransmit {
                self.nack_recovered_total += 1;
            }
            let slot_flags = self.slots[slot_idx].flags;
            let is_config = (slot_flags & FLAG_CONFIG) != 0;
            let is_key = (slot_flags & FLAG_KEYFRAME) != 0;
            let codec = VideoCodec::from_flags(slot_flags);
            let is_camera = (slot_flags & FLAG_CAMERA_STREAM) != 0;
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
                    self.win_dropped += cleared;
                }

                self.deliver_assembled(fw, fh, is_config, is_key, codec, is_camera, now_ns);
                self.last_delivered_seq = frame_seq;
                self.drain_consecutive_ready(now_ns);
            } else if !self.synced_first_idr {
                self.slots[slot_idx].reset();
                self.request_idr_limited(now_ns);
            } else {
                self.slots[slot_idx].state = SlotState::ReadyWaitingOrder;
                self.slots[slot_idx].created_at_ns = now_ns;
            }
        } else {
            self.maybe_send_idr_nack_for_slot(slot_idx, now_ns);
        }
    }

    fn maybe_send_idr_nack_for_slot(&mut self, slot_idx: usize, now_ns: u64) {
        let slot = &self.slots[slot_idx];
        if slot.state != SlotState::Receiving || (slot.flags & FLAG_KEYFRAME) == 0 {
            return;
        }
        if slot.nack_retries >= IDR_NACK_MAX_RETRIES {
            return;
        }
        if slot.last_nack_ns != 0 && now_ns.saturating_sub(slot.last_nack_ns) < IDR_NACK_COOLDOWN_NS {
            return;
        }
        let age_ok = now_ns.saturating_sub(slot.created_at_ns) >= IDR_NACK_AGE_NS;
        if !age_ok && !slot.saw_fec_or_tail {
            return;
        }
        let Some((base_frag_idx, missing_mask32)) = slot.missing_chunk_window() else {
            return;
        };
        let frame_seq = slot.frame_seq;
        let slot = &mut self.slots[slot_idx];
        slot.last_nack_ns = now_ns;
        slot.nack_retries = slot.nack_retries.saturating_add(1);
        self.nack_sent_total += 1;
        self.win_nack_sent = self.win_nack_sent.saturating_add(1);
        self.listener.on_nack_idr(frame_seq, base_frag_idx, missing_mask32);
    }

    #[allow(clippy::too_many_arguments)]
    fn deliver_assembled(
        &mut self,
        vid_w: i32,
        vid_h: i32,
        is_config: bool,
        is_key: bool,
        codec: VideoCodec,
        is_camera: bool,
        now_ns: u64,
    ) {
        if self.scratch.is_empty() {
            return;
        }
        if vid_w > 0 && vid_h > 0 {
            let dim_changed = self.last_vid_w > 0
                && self.last_vid_h > 0
                && (vid_w != self.last_vid_w || vid_h != self.last_vid_h);
            self.last_vid_w = vid_w;
            self.last_vid_h = vid_h;
            if dim_changed && !is_key {
                self.synced_first_idr = false;
                if !is_config {
                    self.request_idr_limited(now_ns);
                    return;
                }
            }
        }
        if is_key {
            self.synced_first_idr = true;
        } else if !is_config && !self.synced_first_idr {
            self.request_idr_limited(now_ns);
            return;
        }
        self.last_active_codec = codec;
        if !is_config {
            self.frames_in_window += 1;
            self.delivered_total += 1;
            self.win_delivered += 1;
        }
        self.listener
            .on_video_frame(&self.scratch, vid_w, vid_h, is_config, is_key, codec, is_camera);
    }

    fn drain_consecutive_ready(&mut self, now_ns: u64) {
        loop {
            let next_seq = self.last_delivered_seq + 1;
            let idx = (next_seq as usize) & RING_MASK;
            if self.slots[idx].state != SlotState::ReadyWaitingOrder || self.slots[idx].frame_seq != next_seq {
                break;
            }
            self.slots[idx].copy_assembled_into(&mut self.scratch);
            let slot_flags = self.slots[idx].flags;
            let is_config = (slot_flags & FLAG_CONFIG) != 0;
            let is_key = (slot_flags & FLAG_KEYFRAME) != 0;
            let codec = VideoCodec::from_flags(slot_flags);
            let is_camera = (slot_flags & FLAG_CAMERA_STREAM) != 0;
            let fw = self.slots[idx].video_width;
            let fh = self.slots[idx].video_height;
            self.slots[idx].reset();
            self.deliver_assembled(fw, fh, is_config, is_key, codec, is_camera, now_ns);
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
        let delta_drop = cleared.max(1);
        self.dropped_total += delta_drop;
        self.win_dropped += delta_drop;
        self.corrupt_gaps_prevented += 1;
        self.synced_first_idr = false;
        self.request_idr_limited(now_ns);
    }

    fn prune_stale_buckets(&mut self, now_ns: u64) {
        for idx in 0..self.slots.len() {
            if self.slots[idx].state == SlotState::Receiving
                && now_ns.saturating_sub(self.slots[idx].created_at_ns) <= STALE_CUTOFF_NS
            {
                self.maybe_send_idr_nack_for_slot(idx, now_ns);
            }
        }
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

    fn emit_status_report_if_due(&mut self, now_ns: u64) {
        let elapsed = now_ns.saturating_sub(self.last_status_report_ns);
        if elapsed < STATUS_REPORT_INTERVAL_NS {
            return;
        }
        self.last_status_report_ns = now_ns;
        let total_frames = self.win_delivered + self.win_dropped;
        let loss_permille = if total_frames > 0 {
            ((self.win_dropped * 1000) / total_frames).min(1000) as u16
        } else {
            0
        };
        let fec_permille = if total_frames > 0 {
            ((self.win_fec_recovered * 1000) / total_frames).min(1000) as u16
        } else {
            0
        };
        let jitter_ms = self.jitter_ms.round().clamp(0.0, 65535.0) as u16;
        let nack_delta = self.win_nack_sent;
        self.win_delivered = 0;
        self.win_dropped = 0;
        self.win_fec_recovered = 0;
        self.win_nack_sent = 0;
        self.last_loss_permille = loss_permille;
        self.last_fec_permille = fec_permille;
        self.listener
            .on_status_report(loss_permille, fec_permille, jitter_ms, nack_delta);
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
            rs_fec_recovered: self.rs_fec_recovered_total,
            dropped_frames: self.dropped_total,
            corrupt_gaps: self.corrupt_gaps_prevented,
            delivered_frames: self.delivered_total,
            nack_recovered: self.nack_recovered_total,
            nack_sent: self.nack_sent_total,
            jitter_ms: self.jitter_ms,
            loss_permille: self.last_loss_permille,
            fec_permille: self.last_fec_permille,
            video_width: self.last_vid_w,
            video_height: self.last_vid_h,
            active_codec: self.last_active_codec,
        });
    }
}

pub fn bind_multicast_udp_socket(
    group_ip: &str,
    port: u16,
    iface_ip: &str,
    rcv_buf_bytes: usize,
    read_timeout: Duration,
) -> Result<UdpSocket, String> {
    let group_v4: Ipv4Addr = group_ip
        .trim()
        .parse()
        .map_err(|e| format!("Invalid multicast group IP '{group_ip}': {e}"))?;
    if !group_v4.is_multicast() {
        return Err(format!("'{group_ip}' is not an IPv4 multicast address"));
    }
    let iface_v4: Ipv4Addr = iface_ip
        .trim()
        .parse::<Ipv4Addr>()
        .unwrap_or(Ipv4Addr::UNSPECIFIED);

    let sock = socket2::Socket::new(
        socket2::Domain::IPV4,
        socket2::Type::DGRAM,
        Some(socket2::Protocol::UDP),
    )
    .map_err(|e| format!("Multicast socket create failed: {e}"))?;

    sock.set_reuse_address(true)
        .map_err(|e| format!("SO_REUSEADDR failed: {e}"))?;
    #[cfg(unix)]
    {
        let _ = sock.set_reuse_port(true);
    }
    let _ = sock.set_recv_buffer_size(rcv_buf_bytes);
    let _ = apply_udp_dscp_tos(&sock);

    let bind_addr = SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port);
    sock.bind(&socket2::SockAddr::from(bind_addr))
        .map_err(|e| format!("Multicast bind 0.0.0.0:{port} failed: {e}"))?;

    if let Err(e) = sock.join_multicast_v4(&group_v4, &iface_v4) {
        if iface_v4 != Ipv4Addr::UNSPECIFIED {
            sock.join_multicast_v4(&group_v4, &Ipv4Addr::UNSPECIFIED)
                .map_err(|e2| {
                    format!(
                        "join_multicast_v4({group_v4}, {iface_v4} / 0.0.0.0) failed: {e}; {e2}"
                    )
                })?;
        } else {
            return Err(format!("join_multicast_v4({group_v4}, 0.0.0.0) failed: {e}"));
        }
    }

    let std_sock: UdpSocket = sock.into();
    let _ = std_sock.set_read_timeout(Some(read_timeout));
    Ok(std_sock)
}

pub struct UdpVideoReceiver {
    pub local_port: u16,
    socket: Option<UdpSocket>,
    running: Arc<AtomicBool>,
    core: Option<ReceiverCore>,
    join_handle: Mutex<Option<JoinHandle<()>>>,
}

impl UdpVideoReceiver {
    pub fn bind(listener: Arc<dyn VideoListener>) -> Result<Self, String> {
        Self::bind_on_port(0, listener)
    }

    pub fn bind_on_port(port: u16, listener: Arc<dyn VideoListener>) -> Result<Self, String> {
        let sock = socket2::Socket::new(
            socket2::Domain::IPV4,
            socket2::Type::DGRAM,
            Some(socket2::Protocol::UDP),
        )
        .map_err(|e| format!("UDP socket create failed: {e}"))?;
        let _ = sock.set_reuse_address(true);
        let _ = sock.set_recv_buffer_size(4 * 1024 * 1024);
        let _ = apply_udp_dscp_tos(&sock);
        sock.bind(&socket2::SockAddr::from(SocketAddrV4::new(
            Ipv4Addr::UNSPECIFIED,
            port,
        )))
        .map_err(|e| format!("UDP bind 0.0.0.0:{port} failed: {e}"))?;
        let std_sock: UdpSocket = sock.into();
        let _ = std_sock.set_read_timeout(Some(Duration::from_millis(15)));
        let local_port = std_sock.local_addr().map(|a| a.port()).unwrap_or(port);
        Ok(Self {
            local_port,
            socket: Some(std_sock),
            running: Arc::new(AtomicBool::new(false)),
            core: Some(ReceiverCore::new(listener, 0)),
            join_handle: Mutex::new(None),
        })
    }

    pub fn bind_multicast(
        group_ip: &str,
        port: u16,
        iface_ip: &str,
        listener: Arc<dyn VideoListener>,
    ) -> Result<Self, String> {
        let std_sock = bind_multicast_udp_socket(
            group_ip,
            port,
            iface_ip,
            4 * 1024 * 1024,
            Duration::from_millis(15),
        )?;
        let local_port = std_sock.local_addr().map(|a| a.port()).unwrap_or(port);
        Ok(Self {
            local_port,
            socket: Some(std_sock),
            running: Arc::new(AtomicBool::new(false)),
            core: Some(ReceiverCore::new(listener, 0)),
            join_handle: Mutex::new(None),
        })
    }

    pub fn new_for_test(listener: Arc<dyn VideoListener>) -> Self {
        Self {
            local_port: 0,
            socket: None,
            running: Arc::new(AtomicBool::new(false)),
            core: Some(ReceiverCore::new(listener, 1_000_000_000)),
            join_handle: Mutex::new(None),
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

    pub fn rs_fec_recovered_total(&self) -> u64 {
        self.core.as_ref().map(|c| c.rs_fec_recovered_total).unwrap_or(0)
    }

    pub fn nack_recovered_total(&self) -> u64 {
        self.core.as_ref().map(|c| c.nack_recovered_total).unwrap_or(0)
    }

    pub fn nack_sent_total(&self) -> u64 {
        self.core.as_ref().map(|c| c.nack_sent_total).unwrap_or(0)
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
        core.last_status_report_ns = 0;

        if let Ok(jh) = std::thread::Builder::new()
            .name("udp-video-rx".into())
            .spawn(move || {
                let mut buf = [0u8; 2048];
                while running.load(Ordering::Relaxed) {
                    let now_ns = start.elapsed().as_nanos() as u64;
                    match sock.recv_from(&mut buf) {
                        Ok((n, _)) => {
                            core.feed_packet(&buf[..n], now_ns);
                            if sock.set_nonblocking(true).is_ok() {
                                for _ in 1..BURST_DRAIN_MAX {
                                    if !running.load(Ordering::Relaxed) {
                                        break;
                                    }
                                    match sock.recv_from(&mut buf) {
                                        Ok((m, _)) => {
                                            let burst_ns = start.elapsed().as_nanos() as u64;
                                            core.feed_packet(&buf[..m], burst_ns);
                                        }
                                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                                            break
                                        }
                                        Err(_) => break,
                                    }
                                }
                                let _ = sock.set_nonblocking(false);
                            }
                        }
                        Err(e)
                            if e.kind() == std::io::ErrorKind::WouldBlock
                                || e.kind() == std::io::ErrorKind::TimedOut =>
                        {
                            core.prune_stale_buckets(now_ns);
                            core.emit_status_report_if_due(now_ns);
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
        {
            *self.join_handle.lock().unwrap() = Some(jh);
        }
    }

    pub fn stop(&self) {
        self.running.store(false, Ordering::SeqCst);
        if let Some(jh) = self.join_handle.lock().unwrap().take() {
            if std::thread::current().id() != jh.thread().id() {
                let _ = jh.join();
            }
        }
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
                    let codec = VideoCodec::from_flags(flags);
                    let is_camera = (flags & FLAG_CAMERA_STREAM) != 0;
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
                        listener.on_video_frame(&payload[..payload_len], vid_w, vid_h, is_config, is_key, codec, is_camera);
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
                            rs_fec_recovered: 0,
                            dropped_frames: 0,
                            corrupt_gaps: 0,
                            delivered_frames: delivered_total,
                            video_width: last_w,
                            video_height: last_h,
                            active_codec: codec,
                            ..Default::default()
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

    #[test]
    fn selective_idr_nack_bitmap_and_retransmit_recovery() {
        use std::sync::Mutex;

        struct NackListener {
            emitted: Mutex<Vec<(Vec<u8>, bool)>>,
            nacks: Mutex<Vec<(u32, u16, u32)>>,
            statuses: Mutex<Vec<(u16, u16, u16, u16)>>,
            telemetries: Mutex<Vec<VideoTelemetry>>,
        }
        impl VideoListener for NackListener {
            fn on_annexb_frame(&self, data: &[u8], _w: i32, _h: i32, _cfg: bool, is_key: bool) {
                self.emitted.lock().unwrap().push((data.to_vec(), is_key));
            }
            fn on_request_idr(&self) {}
            fn on_telemetry(&self, t: VideoTelemetry) {
                self.telemetries.lock().unwrap().push(t);
            }
            fn on_nack_idr(&self, frame_seq: u32, base_frag_idx: u16, missing_mask32: u32) {
                self.nacks
                    .lock()
                    .unwrap()
                    .push((frame_seq, base_frag_idx, missing_mask32));
            }
            fn on_status_report(
                &self,
                loss_permille: u16,
                fec_permille: u16,
                jitter_ms: u16,
                nack_delta: u16,
            ) {
                self.statuses
                    .lock()
                    .unwrap()
                    .push((loss_permille, fec_permille, jitter_ms, nack_delta));
            }
        }

        let nl = Arc::new(NackListener {
            emitted: Mutex::new(Vec::new()),
            nacks: Mutex::new(Vec::new()),
            statuses: Mutex::new(Vec::new()),
            telemetries: Mutex::new(Vec::new()),
        });
        let mut rx = UdpVideoReceiver::new_for_test(nl.clone());

        // Build 6-chunk keyframe; lose chunks 2 and 4 (same FEC group 0 -> XOR FEC cannot recover both)
        let chunks: Vec<Vec<u8>> = (0..6)
            .map(|i| (0..120).map(|b| ((i * 29 + b) & 0xFF) as u8).collect())
            .collect();
        let orig: Vec<u8> = chunks.iter().flatten().copied().collect();

        let mut fec0 = vec![0u8; 120];
        let mut fec0_len_xor = 0i32;
        for i in [0usize, 2, 4] {
            for b in 0..120 {
                fec0[b] ^= chunks[i][b];
            }
            fec0_len_xor ^= 120;
        }

        let mut t = 1_000_000_000u64;
        for i in [0usize, 1, 3, 5] {
            rx.feed_raw_for_test(
                &make_udp_pkt(10, i as u16, 6, FLAG_CONFIG | FLAG_KEYFRAME, 2, 120, &chunks[i]),
                t,
            );
            t += 1_000_000;
        }
        // Last chunk (idx=5, frag_idx + 1 == data_count) triggered NACK #1 for missing chunks 2 and 4 -> base=2, mask=0b101 (bits 0 and 2)
        {
            let nacks = nl.nacks.lock().unwrap();
            assert_eq!(nacks.len(), 1);
            assert_eq!(nacks[0], (10, 2, 0b101));
        }

        // FEC packet arrives 1ms later (within 18ms cooldown) -> must NOT duplicate NACK
        rx.feed_raw_for_test(
            &make_udp_pkt(10, 6, 6, FLAG_CONFIG | FLAG_KEYFRAME | FLAG_FEC, 2, fec0_len_xor as u16, &fec0),
            t,
        );
        assert_eq!(nl.nacks.lock().unwrap().len(), 1);

        // Retransmit chunk 2 with FLAG_RETRANSMIT -> XOR FEC recovers chunk 4 automatically!
        t += 5_000_000;
        rx.feed_raw_for_test(
            &make_udp_pkt(
                10,
                2,
                6,
                FLAG_CONFIG | FLAG_KEYFRAME | FLAG_RETRANSMIT,
                2,
                120,
                &chunks[2],
            ),
            t,
        );
        assert_eq!(rx.nack_recovered_total(), 1);
        assert_eq!(rx.nack_sent_total(), 1);
        assert_eq!(rx.fec_total(), 1);
        {
            let em = nl.emitted.lock().unwrap();
            assert_eq!(em.len(), 1);
            assert!(em[0].1);
            assert_eq!(em[0].0, orig);
        }

        // Feed P-frames with jitter (16ms -> 52ms -> 4ms -> 48ms) and jump past 200ms for on_status_report
        let p = [0u8, 0, 0, 1, 0x41, 7, 8, 9];
        t += 16_000_000;
        rx.feed_raw_for_test(&make_udp_pkt(11, 0, 1, 0, 1, p.len() as u16, &p), t);
        t += 52_000_000;
        rx.feed_raw_for_test(&make_udp_pkt(12, 0, 1, 0, 1, p.len() as u16, &p), t);
        t += 4_000_000;
        rx.feed_raw_for_test(&make_udp_pkt(13, 0, 1, 0, 1, p.len() as u16, &p), t);
        t += 48_000_000;
        rx.feed_raw_for_test(&make_udp_pkt(14, 0, 1, 0, 1, p.len() as u16, &p), t);
        t += 100_000_000; // > 200ms since 1_000_000_000
        rx.feed_raw_for_test(&[], t);

        let statuses = nl.statuses.lock().unwrap();
        assert!(!statuses.is_empty());
        let (loss_pm, fec_pm, jitter_ms, nack_delta) = statuses[0];
        assert_eq!(loss_pm, 0);
        assert!(fec_pm > 0);
        assert!(jitter_ms >= 5);
        assert_eq!(nack_delta, 1);
    }

    #[test]
    fn selective_idr_nack_age_12ms_cooldown_and_max_retries() {
        use std::sync::Mutex;
        struct NL {
            nacks: Mutex<Vec<(u32, u16, u32)>>,
        }
        impl VideoListener for NL {
            fn on_annexb_frame(&self, _d: &[u8], _w: i32, _h: i32, _c: bool, _k: bool) {}
            fn on_request_idr(&self) {}
            fn on_telemetry(&self, _t: VideoTelemetry) {}
            fn on_nack_idr(&self, frame_seq: u32, base_frag_idx: u16, missing_mask32: u32) {
                self.nacks
                    .lock()
                    .unwrap()
                    .push((frame_seq, base_frag_idx, missing_mask32));
            }
        }
        let nl = Arc::new(NL {
            nacks: Mutex::new(Vec::new()),
        });
        let mut rx = UdpVideoReceiver::new_for_test(nl.clone());
        let mut t = 1_000_000_000u64;
        // Only chunk 0 of a 4-chunk keyframe arrives (neither tail nor FEC arrived yet)
        rx.feed_raw_for_test(&make_udp_pkt(20, 0, 4, FLAG_KEYFRAME, 1, 10, &[1; 10]), t);
        assert_eq!(nl.nacks.lock().unwrap().len(), 0);
        // At +10ms (<12ms), still no NACK
        t += 10_000_000;
        rx.feed_raw_for_test(&[], t);
        assert_eq!(nl.nacks.lock().unwrap().len(), 0);
        // At +13ms (>=12ms), NACK #1 fires for chunks 1,2,3 -> base=1, mask=0b111
        t += 3_000_000;
        rx.feed_raw_for_test(&[], t);
        assert_eq!(*nl.nacks.lock().unwrap(), vec![(20, 1, 0b111)]);
        // At +10ms (within 18ms cooldown), no NACK #2 yet
        t += 10_000_000;
        rx.feed_raw_for_test(&[], t);
        assert_eq!(nl.nacks.lock().unwrap().len(), 1);
        // After 18ms cooldown, NACK #2 fires
        t += 10_000_000;
        rx.feed_raw_for_test(&[], t);
        assert_eq!(nl.nacks.lock().unwrap().len(), 2);
        // Max 2 retries -> no NACK #3 after another 25ms
        t += 25_000_000;
        rx.feed_raw_for_test(&[], t);
        assert_eq!(nl.nacks.lock().unwrap().len(), 2);
    }

    #[test]
    fn multicast_video_bind_and_loopback() {
        use std::sync::mpsc;
        struct ML {
            tx: mpsc::Sender<Vec<u8>>,
        }
        impl VideoListener for ML {
            fn on_annexb_frame(&self, data: &[u8], _w: i32, _h: i32, _c: bool, _k: bool) {
                let _ = self.tx.send(data.to_vec());
            }
            fn on_request_idr(&self) {}
            fn on_telemetry(&self, _t: VideoTelemetry) {}
        }
        let (tx, rx_chan) = mpsc::channel();
        let mut rx = UdpVideoReceiver::bind_multicast("239.255.42.99", 0, "127.0.0.1", Arc::new(ML { tx })).unwrap();
        let port = rx.local_port;
        assert_ne!(port, 0);
        rx.start();

        let sender = UdpSocket::bind("127.0.0.1:0").unwrap();
        let _ = sender.set_multicast_loop_v4(true);
        let _ = socket2::SockRef::from(&sender).set_multicast_if_v4(&Ipv4Addr::LOCALHOST);
        let idr = [0u8, 0, 0, 1, 0x65, 11, 22, 33, 44];
        let pkt = make_udp_pkt(1, 0, 1, FLAG_CONFIG | FLAG_KEYFRAME, 1, idr.len() as u16, &idr);
        let dst = SocketAddrV4::new(Ipv4Addr::new(239, 255, 42, 99), port);
        if sender.send_to(&pkt, dst).is_ok() {
            if let Ok(got) = rx_chan.recv_timeout(Duration::from_millis(600)) {
                assert_eq!(got, idr);
            }
        }
        rx.stop();
    }

    #[test]
    fn midstream_dimension_change_drops_pframe_until_new_idr() {
        use std::sync::Mutex;
        struct DimListener {
            emitted: Mutex<Vec<(i32, i32, bool, bool)>>,
            idr_reqs: std::sync::atomic::AtomicUsize,
        }
        impl VideoListener for DimListener {
            fn on_annexb_frame(&self, _data: &[u8], vid_w: i32, vid_h: i32, is_config: bool, is_key: bool) {
                self.emitted.lock().unwrap().push((vid_w, vid_h, is_config, is_key));
            }
            fn on_request_idr(&self) {
                self.idr_reqs.fetch_add(1, Ordering::SeqCst);
            }
            fn on_telemetry(&self, _t: VideoTelemetry) {}
        }

        let dl = Arc::new(DimListener {
            emitted: Mutex::new(Vec::new()),
            idr_reqs: std::sync::atomic::AtomicUsize::new(0),
        });
        let mut rx = UdpVideoReceiver::new_for_test(dl.clone());
        let mut t = 1_000_000_000u64;

        let make_sized_pkt = |seq: u32, flags: u8, w: u16, h: u16, body: &[u8]| -> Vec<u8> {
            let mut pkt = Vec::with_capacity(HEADER_SIZE + body.len());
            pkt.extend_from_slice(&MAGIC_VIDEO.to_be_bytes());
            pkt.extend_from_slice(&seq.to_be_bytes());
            pkt.extend_from_slice(&0u16.to_be_bytes());
            pkt.extend_from_slice(&1u16.to_be_bytes());
            pkt.push(flags);
            pkt.push((1 << 4) | 0);
            pkt.extend_from_slice(&(body.len() as u16).to_be_bytes());
            pkt.extend_from_slice(&w.to_be_bytes());
            pkt.extend_from_slice(&h.to_be_bytes());
            pkt.extend_from_slice(body);
            pkt
        };

        // 1. Portrait IDR + P-frame
        let p_idr = [0u8, 0, 0, 1, 0x65, 1, 2];
        let p_slice = [0u8, 0, 0, 1, 0x41, 3, 4];
        rx.feed_raw_for_test(&make_sized_pkt(1, FLAG_CONFIG | FLAG_KEYFRAME, 1440, 2960, &p_idr), t);
        t += 16_000_000;
        rx.feed_raw_for_test(&make_sized_pkt(2, 0, 1440, 2960, &p_slice), t);

        // 2. Landscape config arrives (2560x1440) -> forwarded to decoder, resets synced_first_idr
        t += 300_000_000;
        let l_cfg = [0u8, 0, 0, 1, 0x67, 5, 6];
        rx.feed_raw_for_test(&make_sized_pkt(3, FLAG_CONFIG, 2560, 1440, &l_cfg), t);

        // 3. Trailing P-frame before landscape IDR -> must be dropped and trigger IDR request
        t += 16_000_000;
        rx.feed_raw_for_test(&make_sized_pkt(4, 0, 2560, 1440, &p_slice), t);
        assert!(dl.idr_reqs.load(Ordering::SeqCst) >= 1);

        // 4. Landscape IDR arrives -> delivered cleanly
        t += 16_000_000;
        rx.feed_raw_for_test(&make_sized_pkt(5, FLAG_KEYFRAME, 2560, 1440, &p_idr), t);

        let em = dl.emitted.lock().unwrap();
        assert_eq!(
            *em,
            vec![
                (1440, 2960, true, true),
                (1440, 2960, false, false),
                (2560, 1440, true, false),
                (2560, 1440, false, true),
            ]
        );
    }

    #[test]
    fn rs_fec_1_to_4_burst_losses_hevc_av1_camera_and_dscp_qos() {
        use std::sync::Mutex;

        struct V7Listener {
            frames: Mutex<Vec<(Vec<u8>, i32, i32, bool, bool, VideoCodec, bool)>>,
            telemetries: Mutex<Vec<VideoTelemetry>>,
        }
        impl VideoListener for V7Listener {
            fn on_annexb_frame(&self, _d: &[u8], _w: i32, _h: i32, _c: bool, _k: bool) {
                panic!("on_video_frame was overridden and should be called directly");
            }
            fn on_video_frame(
                &self,
                data: &[u8],
                vid_w: i32,
                vid_h: i32,
                is_config: bool,
                is_key: bool,
                codec: VideoCodec,
                is_camera: bool,
            ) {
                self.frames.lock().unwrap().push((
                    data.to_vec(),
                    vid_w,
                    vid_h,
                    is_config,
                    is_key,
                    codec,
                    is_camera,
                ));
            }
            fn on_request_idr(&self) {}
            fn on_telemetry(&self, t: VideoTelemetry) {
                self.telemetries.lock().unwrap().push(t);
            }
        }

        let l = Arc::new(V7Listener {
            frames: Mutex::new(Vec::new()),
            telemetries: Mutex::new(Vec::new()),
        });
        let mut rx = UdpVideoReceiver::new_for_test(l.clone());

        // Frame 1: HEVC + Camera + RS-FEC with 12 chunks (max 1340B + 23B tail) and 4 consecutive lost chunks [3,4,5,6]
        let f1_chunks: Vec<Vec<u8>> = (0..12)
            .map(|i| {
                let len = if i == 11 { 23 } else { MAX_CHUNK_SIZE };
                (0..len).map(|b| ((b * 13 + i * 29 + 5) & 0xFF) as u8).collect()
            })
            .collect();
        let f1_orig: Vec<u8> = f1_chunks.iter().flatten().copied().collect();
        let f1_refs: Vec<&[u8]> = f1_chunks.iter().map(|c| c.as_slice()).collect();
        let f1_parities = crate::reed_solomon::encode_shards(&f1_refs, 4).unwrap();
        assert_eq!(f1_parities[0].len(), MAX_RS_FEC_PAYLOAD);

        let mut t = 1_000_000_000u64;
        let f1_flags = FLAG_CONFIG | FLAG_KEYFRAME | FLAG_CODEC_HEVC | FLAG_CAMERA_STREAM;
        for (i, ch) in f1_chunks.iter().enumerate() {
            if !(3..=6).contains(&i) {
                rx.feed_raw_for_test(
                    &make_udp_pkt(1, i as u16, 12, f1_flags, 4, ch.len() as u16, ch),
                    t,
                );
            }
        }
        for (p, par) in f1_parities.iter().enumerate() {
            rx.feed_raw_for_test(
                &make_udp_pkt(
                    1,
                    (12 + p) as u16,
                    12,
                    f1_flags | FLAG_FEC | FLAG_RS_FEC,
                    4,
                    par.len() as u16,
                    par,
                ),
                t,
            );
        }
        assert_eq!(rx.rs_fec_recovered_total(), 1);
        assert_eq!(rx.fec_total(), 1);

        // Frame 2: HEVC non-camera P-frame losing tail chunk [7] + [0,1] + parity 2 lost
        let f2_chunks: Vec<Vec<u8>> = (0..8)
            .map(|i| {
                let len = if i == 7 { 17 } else { 512 };
                (0..len).map(|b| ((b * 41 + i * 7 + 9) & 0xFF) as u8).collect()
            })
            .collect();
        let f2_orig: Vec<u8> = f2_chunks.iter().flatten().copied().collect();
        let f2_refs: Vec<&[u8]> = f2_chunks.iter().map(|c| c.as_slice()).collect();
        let f2_parities = crate::reed_solomon::encode_shards(&f2_refs, 4).unwrap();

        t += 16_000_000;
        for (i, ch) in f2_chunks.iter().enumerate() {
            if i != 0 && i != 1 && i != 7 {
                rx.feed_raw_for_test(
                    &make_udp_pkt(2, i as u16, 8, FLAG_CODEC_HEVC, 4, ch.len() as u16, ch),
                    t,
                );
            }
        }
        for p in [0usize, 1, 3] {
            let par = &f2_parities[p];
            rx.feed_raw_for_test(
                &make_udp_pkt(
                    2,
                    (8 + p) as u16,
                    8,
                    FLAG_CODEC_HEVC | FLAG_FEC | FLAG_RS_FEC,
                    4,
                    par.len() as u16,
                    par,
                ),
                t,
            );
        }
        assert_eq!(rx.rs_fec_recovered_total(), 2);

        // Frame 3: AV1 frame without FLAG_RS_FEC -> legacy XOR recovery still works seamlessly
        let f3_c0 = vec![0u8, 0, 0, 1, 0x12, 0x34, 0x56];
        let f3_c1 = vec![0xAA, 0xBB, 0xCC];
        let mut f3_xor = f3_c0.clone();
        for (b, v) in f3_c1.iter().enumerate() {
            f3_xor[b] ^= *v;
        }
        let f3_len_xor = (f3_c0.len() ^ f3_c1.len()) as u16;
        t += 16_000_000;
        rx.feed_raw_for_test(
            &make_udp_pkt(3, 0, 2, FLAG_CODEC_AV1, 1, f3_c0.len() as u16, &f3_c0),
            t,
        );
        rx.feed_raw_for_test(
            &make_udp_pkt(3, 2, 2, FLAG_CODEC_AV1 | FLAG_FEC, 1, f3_len_xor, &f3_xor),
            t,
        );
        assert_eq!(rx.rs_fec_recovered_total(), 2);
        assert_eq!(rx.fec_total(), 3);

        // Jump >= 1s to trigger VideoTelemetry
        t += 1_050_000_000;
        rx.feed_raw_for_test(&[], t);

        let frames = l.frames.lock().unwrap();
        assert_eq!(frames.len(), 3);
        assert_eq!(frames[0].0, f1_orig);
        assert_eq!(frames[0].5, VideoCodec::Hevc);
        assert!(frames[0].6); // is_camera
        assert_eq!(frames[1].0, f2_orig);
        assert_eq!(frames[1].5, VideoCodec::Hevc);
        assert!(!frames[1].6);
        let mut f3_expected = f3_c0.clone();
        f3_expected.extend_from_slice(&f3_c1);
        assert_eq!(frames[2].0, f3_expected);
        assert_eq!(frames[2].5, VideoCodec::Av1);
        assert!(!frames[2].6);

        let tels = l.telemetries.lock().unwrap();
        assert!(!tels.is_empty());
        let last_t = tels.last().unwrap();
        assert_eq!(last_t.rs_fec_recovered, 2);
        assert_eq!(last_t.fec_recovered, 3);
        assert_eq!(last_t.active_codec, VideoCodec::Av1);

        // Verify bulk UDP video socket uses AC_BE (0x00), never WMM AC_VO (0xB8)
        let bound_rx = UdpVideoReceiver::bind(l.clone()).unwrap();
        let tos = socket2::SockRef::from(bound_rx.socket.as_ref().unwrap())
            .tos()
            .unwrap();
        assert_eq!(
            tos, DSCP_BEST_EFFORT_TOS,
            "unexpected UDP video IP_TOS: 0x{tos:02x}"
        );

        // Verify XOR fallback when data_count > 250 (server disables RS-FEC and omits FLAG_RS_FEC)
        let mut big_slot = VideoReassemblySlot::new();
        let dc = 251usize;
        let big_chunks: Vec<Vec<u8>> = (0..dc)
            .map(|i| vec![(i & 0xFF) as u8, ((i * 3) & 0xFF) as u8, 0x5A, 0xA5])
            .collect();
        let mut xor_g1 = [0u8; 4];
        let mut xor_len1 = 0i32;
        for (i, ch) in big_chunks.iter().enumerate() {
            if i % 4 == 1 {
                for b in 0..4 {
                    xor_g1[b] ^= ch[b];
                }
                xor_len1 ^= 4;
            }
        }
        big_slot.begin(99, dc, 4, FLAG_CODEC_HEVC, 1080, 1920, 0);
        for (i, ch) in big_chunks.iter().enumerate() {
            if i != 5 {
                big_slot.store_data_chunk(i, ch);
            }
        }
        big_slot.store_fec_chunk(1, xor_len1, &xor_g1);
        assert!(big_slot.try_complete_in_place());
        assert!(big_slot.last_fec_recovered && !big_slot.last_rs_fec_recovered);
        let mut big_out = Vec::new();
        big_slot.copy_assembled_into(&mut big_out);
        let big_orig: Vec<u8> = big_chunks.iter().flatten().copied().collect();
        assert_eq!(big_out, big_orig);
    }
}
