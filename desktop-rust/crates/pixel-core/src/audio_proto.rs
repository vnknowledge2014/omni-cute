use crate::adb_usb::AdbByteStream;
use crate::video::bind_multicast_udp_socket;
use std::collections::VecDeque;
use std::io;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

pub const MAGIC_AUDS: u32 = 0x4155_4453; // "AUDS" (server -> host)
pub const MAGIC_AUDU: u32 = 0x4155_4455; // "AUDU" (host -> server uplink)
pub const AUDIO_HEADER_SIZE: usize = 20;

pub const CODEC_PCM16: u8 = 0;
pub const CODEC_IMA_ADPCM: u8 = 1;

pub const STREAM_MEDIA: u8 = 0;
pub const STREAM_CALL: u8 = 1;

pub const AUDIO_FLAG_SILENCE: u8 = 0x01;
pub const AUDIO_FLAG_SOURCE_MUTED: u8 = 0x02;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioHeader {
    pub magic: u32,
    pub seq: u32,
    pub pts_ms: u32,
    pub codec: u8,
    pub channels: u8,
    pub sample_rate_div_100: u16,
    pub payload_len: u16,
    pub stream_kind: u8,
    pub flags: u8,
}

impl AudioHeader {
    pub fn sample_rate(&self) -> u32 {
        (self.sample_rate_div_100 as u32) * 100
    }

    pub fn is_silence(&self) -> bool {
        (self.flags & AUDIO_FLAG_SILENCE) != 0
    }

    pub fn is_source_muted(&self) -> bool {
        (self.flags & AUDIO_FLAG_SOURCE_MUTED) != 0
    }

    pub fn encode(&self, out: &mut [u8; AUDIO_HEADER_SIZE]) {
        out[0..4].copy_from_slice(&self.magic.to_be_bytes());
        out[4..8].copy_from_slice(&self.seq.to_be_bytes());
        out[8..12].copy_from_slice(&self.pts_ms.to_be_bytes());
        out[12] = self.codec;
        out[13] = self.channels;
        out[14..16].copy_from_slice(&self.sample_rate_div_100.to_be_bytes());
        out[16..18].copy_from_slice(&self.payload_len.to_be_bytes());
        out[18] = self.stream_kind;
        out[19] = self.flags;
    }

    pub fn decode(buf: &[u8]) -> Option<Self> {
        if buf.len() < AUDIO_HEADER_SIZE {
            return None;
        }
        let magic = u32::from_be_bytes(buf[0..4].try_into().unwrap());
        if magic != MAGIC_AUDS && magic != MAGIC_AUDU {
            return None;
        }
        Some(Self {
            magic,
            seq: u32::from_be_bytes(buf[4..8].try_into().unwrap()),
            pts_ms: u32::from_be_bytes(buf[8..12].try_into().unwrap()),
            codec: buf[12],
            channels: buf[13].clamp(1, 2),
            sample_rate_div_100: u16::from_be_bytes(buf[14..16].try_into().unwrap()),
            payload_len: u16::from_be_bytes(buf[16..18].try_into().unwrap()),
            stream_kind: buf[18],
            flags: buf[19],
        })
    }
}

pub const STEP_TABLE: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
    73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449,
    494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272,
    2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493,
    10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];

pub const INDEX_TABLE: [i32; 16] = [-1, -1, -1, -1, 2, 4, 6, 8, -1, -1, -1, -1, 2, 4, 6, 8];

pub struct ImaAdpcm;

impl ImaAdpcm {
    pub fn max_encoded_bytes(sample_frames: usize, channels: usize) -> usize {
        if sample_frames == 0 {
            return 0;
        }
        let ch = if channels == 2 { 2 } else { 1 };
        let hdr = 4 * ch;
        let rem = sample_frames - 1;
        let body = if ch == 2 { rem } else { (rem + 1) >> 1 };
        hdr + body
    }

    fn initial_step_index(s0: i32, s1: i32) -> usize {
        let d = (s1 - s0).abs();
        for (i, &step) in STEP_TABLE[..88].iter().enumerate() {
            if step >= d {
                return i;
            }
        }
        40
    }

    #[inline]
    fn encode_nibble(sample: i32, pred: &mut i32, idx: &mut usize) -> u8 {
        let step = STEP_TABLE[*idx];
        let mut diff = sample - *pred;
        let mut nib = 0u8;
        if diff < 0 {
            nib = 8;
            diff = -diff;
        }
        let mut delta = step >> 3;
        if diff >= step {
            nib |= 4;
            diff -= step;
            delta += step;
        }
        if diff >= (step >> 1) {
            nib |= 2;
            diff -= step >> 1;
            delta += step >> 1;
        }
        if diff >= (step >> 2) {
            nib |= 1;
            delta += step >> 2;
        }
        if (nib & 8) != 0 {
            *pred -= delta;
        } else {
            *pred += delta;
        }
        *pred = (*pred).clamp(-32768, 32767);
        *idx = ((*idx as i32) + INDEX_TABLE[nib as usize]).clamp(0, 88) as usize;
        nib
    }

    #[inline]
    fn decode_nibble(nib: u8, pred: &mut i32, idx: &mut usize) -> i16 {
        let step = STEP_TABLE[*idx];
        let mut delta = step >> 3;
        if (nib & 4) != 0 {
            delta += step;
        }
        if (nib & 2) != 0 {
            delta += step >> 1;
        }
        if (nib & 1) != 0 {
            delta += step >> 2;
        }
        if (nib & 8) != 0 {
            *pred -= delta;
        } else {
            *pred += delta;
        }
        *pred = (*pred).clamp(-32768, 32767);
        *idx = ((*idx as i32) + INDEX_TABLE[(nib & 0x0F) as usize]).clamp(0, 88) as usize;
        *pred as i16
    }

    pub fn encode_block(pcm: &[i16], channels: usize, out: &mut Vec<u8>) -> usize {
        let ch = if channels == 2 { 2 } else { 1 };
        let sample_frames = pcm.len() / ch;
        out.clear();
        if sample_frames == 0 {
            return 0;
        }
        out.reserve(Self::max_encoded_bytes(sample_frames, ch));

        if ch == 2 {
            let mut pred_l = pcm[0] as i32;
            let mut pred_r = pcm[1] as i32;
            let mut idx_l = if sample_frames > 1 {
                Self::initial_step_index(pred_l, pcm[2] as i32)
            } else {
                0
            };
            let mut idx_r = if sample_frames > 1 {
                Self::initial_step_index(pred_r, pcm[3] as i32)
            } else {
                0
            };

            out.extend_from_slice(&(pred_l as i16).to_le_bytes());
            out.push(idx_l as u8);
            out.push(0);

            out.extend_from_slice(&(pred_r as i16).to_le_bytes());
            out.push(idx_r as u8);
            out.push(0);

            for f in 1..sample_frames {
                let base = f * 2;
                let nib_l = Self::encode_nibble(pcm[base] as i32, &mut pred_l, &mut idx_l);
                let nib_r = Self::encode_nibble(pcm[base + 1] as i32, &mut pred_r, &mut idx_r);
                out.push((nib_l & 0x0F) | ((nib_r & 0x0F) << 4));
            }
            return out.len();
        }

        let mut pred = pcm[0] as i32;
        let mut idx = if sample_frames > 1 {
            Self::initial_step_index(pred, pcm[1] as i32)
        } else {
            0
        };
        out.extend_from_slice(&(pred as i16).to_le_bytes());
        out.push(idx as u8);
        out.push(0);

        let mut pending: Option<u8> = None;
        for &s in &pcm[1..sample_frames] {
            let nib = Self::encode_nibble(s as i32, &mut pred, &mut idx);
            if let Some(low) = pending.take() {
                out.push(low | ((nib & 0x0F) << 4));
            } else {
                pending = Some(nib & 0x0F);
            }
        }
        if let Some(low) = pending {
            out.push(low);
        }
        out.len()
    }

    pub fn decode_block(data: &[u8], channels: usize, pcm_out: &mut Vec<i16>) -> usize {
        pcm_out.clear();
        let ch = if channels == 2 { 2 } else { 1 };
        let hdr = 4 * ch;
        if data.len() < hdr {
            return 0;
        }

        if ch == 2 {
            let mut pred_l = i16::from_le_bytes([data[0], data[1]]) as i32;
            let mut idx_l = (data[2] as usize).min(88);
            let mut pred_r = i16::from_le_bytes([data[4], data[5]]) as i32;
            let mut idx_r = (data[6] as usize).min(88);

            pcm_out.reserve(2 + (data.len() - hdr) * 2);
            pcm_out.push(pred_l as i16);
            pcm_out.push(pred_r as i16);
            let mut frames = 1usize;

            for &packed in &data[hdr..] {
                let nib_l = packed & 0x0F;
                let nib_r = (packed >> 4) & 0x0F;
                let s_l = Self::decode_nibble(nib_l, &mut pred_l, &mut idx_l);
                let s_r = Self::decode_nibble(nib_r, &mut pred_r, &mut idx_r);
                pcm_out.push(s_l);
                pcm_out.push(s_r);
                frames += 1;
            }
            return frames;
        }

        let mut pred = i16::from_le_bytes([data[0], data[1]]) as i32;
        let mut idx = (data[2] as usize).min(88);
        pcm_out.reserve(1 + (data.len() - hdr) * 2);
        pcm_out.push(pred as i16);
        let mut frames = 1usize;

        for &packed in &data[hdr..] {
            let nib0 = packed & 0x0F;
            let nib1 = (packed >> 4) & 0x0F;
            pcm_out.push(Self::decode_nibble(nib0, &mut pred, &mut idx));
            frames += 1;
            pcm_out.push(Self::decode_nibble(nib1, &mut pred, &mut idx));
            frames += 1;
        }
        frames
    }
}

pub fn decode_audio_payload(codec: u8, channels: u8, payload: &[u8], pcm_out: &mut Vec<i16>) {
    pcm_out.clear();
    if payload.is_empty() {
        return;
    }
    let ch = channels.clamp(1, 2) as usize;
    if codec == CODEC_PCM16 {
        pcm_out.reserve(payload.len() / 2);
        for chunk in payload.chunks_exact(2) {
            pcm_out.push(i16::from_le_bytes([chunk[0], chunk[1]]));
        }
    } else if codec == CODEC_IMA_ADPCM {
        ImaAdpcm::decode_block(payload, ch, pcm_out);
    }
}

pub fn encode_pcm16_le(pcm: &[i16], out: &mut Vec<u8>) {
    out.clear();
    out.reserve(pcm.len() * 2);
    for &s in pcm {
        out.extend_from_slice(&s.to_le_bytes());
    }
}

pub fn resample_pcm_i16(
    input: &[i16],
    src_rate: u32,
    src_ch: u8,
    dst_rate: u32,
    dst_ch: u8,
    out: &mut Vec<i16>,
) {
    out.clear();
    let sch = src_ch.clamp(1, 2) as usize;
    let dch = dst_ch.clamp(1, 2) as usize;
    let src_frames = input.len() / sch;
    if src_frames == 0 || src_rate == 0 || dst_rate == 0 {
        return;
    }

    if src_rate == dst_rate {
        if sch == dch {
            out.extend_from_slice(&input[..src_frames * sch]);
        } else if sch == 1 && dch == 2 {
            out.reserve(src_frames * 2);
            for &s in &input[..src_frames] {
                out.push(s);
                out.push(s);
            }
        } else {
            out.reserve(src_frames);
            for pair in input[..src_frames * 2].chunks_exact(2) {
                out.push(((pair[0] as i32 + pair[1] as i32) / 2) as i16);
            }
        }
        return;
    }

    let dst_frames = ((src_frames as u64 * dst_rate as u64) / src_rate as u64).max(1) as usize;
    out.reserve(dst_frames * dch);
    let step = src_rate as f64 / dst_rate as f64;
    for i in 0..dst_frames {
        let pos = (i as f64) * step;
        let idx0 = (pos.floor() as usize).min(src_frames - 1);
        let idx1 = (idx0 + 1).min(src_frames - 1);
        let frac = pos - (idx0 as f64);
        if sch == 1 {
            let s0 = input[idx0] as f64;
            let s1 = input[idx1] as f64;
            let v = (s0 + (s1 - s0) * frac).round().clamp(-32768.0, 32767.0) as i16;
            if dch == 2 {
                out.push(v);
                out.push(v);
            } else {
                out.push(v);
            }
        } else {
            let l0 = input[idx0 * 2] as f64;
            let r0 = input[idx0 * 2 + 1] as f64;
            let l1 = input[idx1 * 2] as f64;
            let r1 = input[idx1 * 2 + 1] as f64;
            let vl = (l0 + (l1 - l0) * frac).round().clamp(-32768.0, 32767.0) as i16;
            let vr = (r0 + (r1 - r0) * frac).round().clamp(-32768.0, 32767.0) as i16;
            if dch == 2 {
                out.push(vl);
                out.push(vr);
            } else {
                out.push(((vl as i32 + vr as i32) / 2) as i16);
            }
        }
    }
}

pub struct AudioJitterRing {
    sample_rate: u32,
    channels: usize,
    target_samples: usize,
    max_samples: usize,
    buf: VecDeque<i16>,
    prebuffering: bool,
    last_frame: [i16; 2],
    plc_frames: usize,
    pub stream_kind: u8,
    pub source_muted: bool,
    pub underruns: u64,
    pub drift_drops: u64,
    pub packets_rx: u64,
}

impl AudioJitterRing {
    pub fn new(sample_rate: u32, channels: u8, target_ms: u32, max_ms: u32) -> Self {
        let ch = channels.clamp(1, 2) as usize;
        let sr = sample_rate.max(8000);
        let target_frames = ((sr as u64 * target_ms.max(5) as u64) / 1000) as usize;
        let max_frames = ((sr as u64 * max_ms.max(target_ms + 10) as u64) / 1000) as usize;
        Self {
            sample_rate: sr,
            channels: ch,
            target_samples: target_frames * ch,
            max_samples: max_frames * ch,
            buf: VecDeque::with_capacity(max_frames * ch * 2),
            prebuffering: true,
            last_frame: [0; 2],
            plc_frames: 0,
            stream_kind: STREAM_MEDIA,
            source_muted: false,
            underruns: 0,
            drift_drops: 0,
            packets_rx: 0,
        }
    }

    pub fn clear(&mut self) {
        self.buf.clear();
        self.prebuffering = true;
        self.last_frame = [0; 2];
        self.plc_frames = 0;
    }

    pub fn buffered_ms(&self) -> u32 {
        let frames = self.buf.len() / self.channels;
        ((frames as u64 * 1000) / self.sample_rate as u64) as u32
    }

    pub fn buffered_samples(&self) -> usize {
        self.buf.len()
    }

    pub fn push_pcm(&mut self, samples: &[i16], stream_kind: u8, source_muted: bool) {
        self.stream_kind = stream_kind;
        self.source_muted = source_muted;
        self.packets_rx += 1;
        let aligned = (samples.len() / self.channels) * self.channels;
        if aligned == 0 {
            return;
        }
        self.buf.extend(&samples[..aligned]);

        // Drift clamp: if latency exceeds max_samples (~60ms), trim oldest frames back to target (~20ms)
        if self.buf.len() > self.max_samples {
            let excess = self.buf.len() - self.target_samples;
            let drop_samples = (excess / self.channels) * self.channels;
            for _ in 0..drop_samples {
                let _ = self.buf.pop_front();
            }
            self.drift_drops += (drop_samples / self.channels) as u64;
        }
    }

    pub fn pull_i16(&mut self, dst: &mut [i16]) {
        if dst.is_empty() {
            return;
        }
        if self.prebuffering {
            if self.buf.len() < self.target_samples {
                dst.fill(0);
                return;
            }
            self.prebuffering = false;
            self.plc_frames = 0;
        }

        let frames = dst.len() / self.channels;
        let avail_frames = self.buf.len() / self.channels;
        let copy_frames = frames.min(avail_frames);

        for f in 0..copy_frames {
            for c in 0..self.channels {
                let s = self.buf.pop_front().unwrap_or(0);
                dst[f * self.channels + c] = s;
                self.last_frame[c] = s;
            }
        }
        if copy_frames > 0 {
            self.plc_frames = 0;
        }

        if copy_frames < frames {
            self.underruns += 1;
            let max_plc = (self.sample_rate / 25) as usize; // 40ms max PLC decay
            for f in copy_frames..frames {
                if self.plc_frames < max_plc {
                    self.plc_frames += 1;
                    for c in 0..self.channels {
                        let decayed = ((self.last_frame[c] as i32 * 92) / 100) as i16;
                        self.last_frame[c] = decayed;
                        dst[f * self.channels + c] = decayed;
                    }
                } else {
                    for c in 0..self.channels {
                        dst[f * self.channels + c] = 0;
                        self.last_frame[c] = 0;
                    }
                    self.prebuffering = true;
                }
            }
        }
    }
}

pub trait AudioListener: Send + Sync {
    fn on_audio_frame(&self, hdr: AudioHeader, pcm_i16: &[i16]);
}

pub struct UdpAudioReceiver {
    pub local_port: u16,
    is_multicast: bool,
    socket: Arc<UdpSocket>,
    uplink_socket: Mutex<Option<UdpSocket>>,
    peer_addr: Arc<Mutex<Option<SocketAddr>>>,
    running: Arc<AtomicBool>,
    listener: Option<Arc<dyn AudioListener>>,
    join_handle: Mutex<Option<JoinHandle<()>>>,
}

impl UdpAudioReceiver {
    pub fn bind(listener: Arc<dyn AudioListener>) -> Result<Self, String> {
        Self::bind_on_port(0, listener)
    }

    pub fn bind_on_port(port: u16, listener: Arc<dyn AudioListener>) -> Result<Self, String> {
        let sock = socket2::Socket::new(
            socket2::Domain::IPV4,
            socket2::Type::DGRAM,
            Some(socket2::Protocol::UDP),
        )
        .map_err(|e| format!("Audio UDP socket failed: {e}"))?;
        let _ = sock.set_reuse_address(true);
        let _ = sock.set_recv_buffer_size(512 * 1024);
        let _ = sock.set_send_buffer_size(256 * 1024);
        sock.bind(&socket2::SockAddr::from(SocketAddrV4::new(
            Ipv4Addr::UNSPECIFIED,
            port,
        )))
        .map_err(|e| format!("Audio UDP bind 0.0.0.0:{port} failed: {e}"))?;
        let std_sock: UdpSocket = sock.into();
        let _ = std_sock.set_read_timeout(Some(Duration::from_millis(25)));
        let local_port = std_sock.local_addr().map(|a| a.port()).unwrap_or(port);
        Ok(Self {
            local_port,
            is_multicast: false,
            socket: Arc::new(std_sock),
            uplink_socket: Mutex::new(None),
            peer_addr: Arc::new(Mutex::new(None)),
            running: Arc::new(AtomicBool::new(false)),
            listener: Some(listener),
            join_handle: Mutex::new(None),
        })
    }

    pub fn bind_multicast(
        group_ip: &str,
        port: u16,
        iface_ip: &str,
        listener: Arc<dyn AudioListener>,
    ) -> Result<Self, String> {
        let std_sock = bind_multicast_udp_socket(
            group_ip,
            port,
            iface_ip,
            512 * 1024,
            Duration::from_millis(25),
        )?;
        let local_port = std_sock.local_addr().map(|a| a.port()).unwrap_or(port);
        Ok(Self {
            local_port,
            is_multicast: true,
            socket: Arc::new(std_sock),
            uplink_socket: Mutex::new(None),
            peer_addr: Arc::new(Mutex::new(None)),
            running: Arc::new(AtomicBool::new(false)),
            listener: Some(listener),
            join_handle: Mutex::new(None),
        })
    }

    pub fn peer_addr(&self) -> Option<SocketAddr> {
        *self.peer_addr.lock().unwrap()
    }

    pub fn copy_peer_addr_from(&self, other: &UdpAudioReceiver) {
        if let Some(addr) = other.peer_addr() {
            let mut slot = self.peer_addr.lock().unwrap();
            if slot.is_none() {
                *slot = Some(addr);
            }
            if self.is_multicast {
                let mut u = self.uplink_socket.lock().unwrap();
                if u.is_none() {
                    if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
                        *u = Some(sock);
                    }
                }
            }
        }
    }

    pub fn start(&mut self) {
        if self.running.swap(true, Ordering::SeqCst) {
            return;
        }
        let Some(listener) = self.listener.take() else {
            return;
        };
        let sock = Arc::clone(&self.socket);
        let peer_slot = Arc::clone(&self.peer_addr);
        let running = Arc::clone(&self.running);
        let is_multicast = self.is_multicast;

        if let Ok(jh) = std::thread::Builder::new()
            .name("udp-audio-rx".into())
            .spawn(move || {
                let mut pkt = [0u8; 8192];
                let mut pcm = Vec::with_capacity(2048);
                while running.load(Ordering::Relaxed) {
                    match sock.recv_from(&mut pkt) {
                        Ok((n, src)) => {
                            if let Some(hdr) = AudioHeader::decode(&pkt[..n]) {
                                if hdr.magic != MAGIC_AUDS {
                                    continue;
                                }
                                if !is_multicast {
                                    let mut p = peer_slot.lock().unwrap();
                                    if *p != Some(src) {
                                        *p = Some(src);
                                    }
                                }
                                let plen = hdr.payload_len as usize;
                                if AUDIO_HEADER_SIZE + plen <= n {
                                    decode_audio_payload(
                                        hdr.codec,
                                        hdr.channels,
                                        &pkt[AUDIO_HEADER_SIZE..AUDIO_HEADER_SIZE + plen],
                                        &mut pcm,
                                    );
                                    listener.on_audio_frame(hdr, &pcm);
                                }
                            }
                        }
                        Err(e)
                            if e.kind() == io::ErrorKind::WouldBlock
                                || e.kind() == io::ErrorKind::TimedOut => {}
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

    pub fn send_uplink(
        &self,
        seq: u32,
        pts_ms: u32,
        pcm_i16: &[i16],
        sample_rate: u32,
        channels: u8,
        use_adpcm: bool,
    ) -> io::Result<()> {
        let Some(addr) = *self.peer_addr.lock().unwrap() else {
            return Ok(());
        };
        let pkt = build_uplink_packet(seq, pts_ms, pcm_i16, sample_rate, channels, use_adpcm);
        if self.is_multicast {
            let mut u = self.uplink_socket.lock().unwrap();
            if u.is_none() {
                if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
                    *u = Some(sock);
                }
            }
            if let Some(ref sock) = *u {
                return sock.send_to(&pkt, addr).map(|_| ());
            }
        }
        self.socket.send_to(&pkt, addr).map(|_| ())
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

impl Drop for UdpAudioReceiver {
    fn drop(&mut self) {
        self.stop();
    }
}

pub struct StreamAudioReceiver {
    stream: AdbByteStream,
    running: Arc<AtomicBool>,
}

impl StreamAudioReceiver {
    pub fn start(stream: AdbByteStream, listener: Arc<dyn AudioListener>) -> Self {
        let running = Arc::new(AtomicBool::new(true));
        let r_run = Arc::clone(&running);
        let r_stream = stream.clone();
        std::thread::Builder::new()
            .name("stream-audio-rx".into())
            .spawn(move || {
                let mut hdr_buf = [0u8; AUDIO_HEADER_SIZE];
                let mut payload = Vec::with_capacity(4096);
                let mut pcm = Vec::with_capacity(2048);
                while r_run.load(Ordering::Relaxed) {
                    if r_stream.read_exact(&mut hdr_buf).is_err() {
                        break;
                    }
                    let Some(hdr) = AudioHeader::decode(&hdr_buf) else {
                        break;
                    };
                    if hdr.magic != MAGIC_AUDS {
                        break;
                    }
                    let plen = hdr.payload_len as usize;
                    if plen > 65536 {
                        break;
                    }
                    payload.resize(plen, 0);
                    if plen > 0 && r_stream.read_exact(&mut payload[..plen]).is_err() {
                        break;
                    }
                    decode_audio_payload(hdr.codec, hdr.channels, &payload[..plen], &mut pcm);
                    listener.on_audio_frame(hdr, &pcm);
                }
            })
            .ok();

        Self { stream, running }
    }

    pub fn send_uplink(
        &self,
        seq: u32,
        pts_ms: u32,
        pcm_i16: &[i16],
        sample_rate: u32,
        channels: u8,
        use_adpcm: bool,
    ) -> io::Result<()> {
        if !self.running.load(Ordering::Relaxed) {
            return Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "Audio stream stopped",
            ));
        }
        let pkt = build_uplink_packet(seq, pts_ms, pcm_i16, sample_rate, channels, use_adpcm);
        self.stream.write_all(&pkt)
    }

    pub fn stop(&self) {
        if self.running.swap(false, Ordering::SeqCst) {
            self.stream.close();
        }
    }
}

impl Drop for StreamAudioReceiver {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn build_uplink_packet(
    seq: u32,
    pts_ms: u32,
    pcm_i16: &[i16],
    sample_rate: u32,
    channels: u8,
    use_adpcm: bool,
) -> Vec<u8> {
    let ch = channels.clamp(1, 2);
    let mut body = Vec::with_capacity(pcm_i16.len() * 2);
    let codec = if use_adpcm {
        ImaAdpcm::encode_block(pcm_i16, ch as usize, &mut body);
        CODEC_IMA_ADPCM
    } else {
        encode_pcm16_le(pcm_i16, &mut body);
        CODEC_PCM16
    };
    let hdr = AudioHeader {
        magic: MAGIC_AUDU,
        seq,
        pts_ms,
        codec,
        channels: ch,
        sample_rate_div_100: (sample_rate / 100) as u16,
        payload_len: body.len().min(u16::MAX as usize) as u16,
        stream_kind: STREAM_CALL,
        flags: 0,
    };
    let mut pkt = vec![0u8; AUDIO_HEADER_SIZE + body.len()];
    let mut hbuf = [0u8; AUDIO_HEADER_SIZE];
    hdr.encode(&mut hbuf);
    pkt[..AUDIO_HEADER_SIZE].copy_from_slice(&hbuf);
    pkt[AUDIO_HEADER_SIZE..].copy_from_slice(&body);
    pkt
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn snr_db(orig: &[i16], dec: &[i16]) -> f64 {
        let n = orig.len().min(dec.len());
        let mut sig = 0.0f64;
        let mut err = 0.0f64;
        for i in 0..n {
            let o = orig[i] as f64;
            let d = dec[i] as f64;
            sig += o * o;
            err += (o - d) * (o - d);
        }
        if err <= 1e-9 {
            return 99.0;
        }
        10.0 * (sig / err).log10()
    }

    #[test]
    fn ima_adpcm_stereo_and_mono_snr_above_28db() {
        // Stereo 480 frames (10ms @ 48kHz) sine wave
        let frames = 480usize;
        let mut stereo = Vec::with_capacity(frames * 2);
        for f in 0..frames {
            let t = f as f64 / 48000.0;
            let l = ((2.0 * std::f64::consts::PI * 440.0 * t).sin() * 20000.0) as i16;
            let r = ((2.0 * std::f64::consts::PI * 880.0 * t).sin() * 18000.0) as i16;
            stereo.push(l);
            stereo.push(r);
        }
        let mut enc_st = Vec::new();
        ImaAdpcm::encode_block(&stereo, 2, &mut enc_st);
        assert_eq!(enc_st.len(), 8 + (frames - 1));
        let mut dec_st = Vec::new();
        let dec_frames_st = ImaAdpcm::decode_block(&enc_st, 2, &mut dec_st);
        assert_eq!(dec_frames_st, frames);
        let db_st = snr_db(&stereo, &dec_st);
        assert!(db_st > 28.0, "Stereo SNR too low: {db_st:.2} dB");

        // Mono 160 frames (10ms @ 16kHz), odd tail test too (161 frames -> odd nibbles)
        let mono_frames = 161usize;
        let mut mono = Vec::with_capacity(mono_frames);
        for f in 0..mono_frames {
            let t = f as f64 / 16000.0;
            mono.push(((2.0 * std::f64::consts::PI * 520.0 * t).sin() * 22000.0) as i16);
        }
        let mut enc_mo = Vec::new();
        ImaAdpcm::encode_block(&mono, 1, &mut enc_mo);
        assert_eq!(enc_mo.len(), 4 + ((mono_frames - 1) + 1) / 2);
        let mut dec_mo = Vec::new();
        let dec_frames_mo = ImaAdpcm::decode_block(&enc_mo, 1, &mut dec_mo);
        assert_eq!(dec_frames_mo, mono_frames);
        let db_mo = snr_db(&mono, &dec_mo);
        assert!(db_mo > 28.0, "Mono SNR too low: {db_mo:.2} dB");
    }

    #[test]
    fn audio_header_roundtrip() {
        let hdr = AudioHeader {
            magic: MAGIC_AUDS,
            seq: 42,
            pts_ms: 123456,
            codec: CODEC_IMA_ADPCM,
            channels: 2,
            sample_rate_div_100: 480,
            payload_len: 487,
            stream_kind: STREAM_CALL,
            flags: AUDIO_FLAG_SOURCE_MUTED,
        };
        let mut bytes = [0u8; AUDIO_HEADER_SIZE];
        hdr.encode(&mut bytes);
        let dec = AudioHeader::decode(&bytes).unwrap();
        assert_eq!(dec, hdr);
        assert_eq!(dec.sample_rate(), 48000);
        assert!(!dec.is_silence());
        assert!(dec.is_source_muted());
    }

    #[test]
    fn jitter_ring_prebuffer_drift_clamp_and_plc() {
        let mut ring = AudioJitterRing::new(48000, 2, 20, 60);
        // 10ms = 960 samples (still prebuffering < 20ms)
        let block_10ms: Vec<i16> = (0..960).map(|i| ((i % 20) as i16) * 500 + 1000).collect();
        ring.push_pcm(&block_10ms, STREAM_MEDIA, false);
        let mut out = vec![0i16; 960];
        ring.pull_i16(&mut out);
        assert!(out.iter().all(|&s| s == 0));

        // Push 7 more 10ms blocks -> triggers >60ms drift clamp back to 20ms (+ final block = 30ms)
        for _ in 0..7 {
            ring.push_pcm(&block_10ms, STREAM_MEDIA, false);
        }
        assert!(ring.drift_drops > 0);
        assert!(ring.buffered_ms() <= 35);

        // Drain all buffered frames then trigger PLC on underflow
        let mut drain = vec![0i16; ring.buffered_samples()];
        ring.pull_i16(&mut drain);
        assert!(drain.iter().any(|&s| s != 0));
        ring.pull_i16(&mut out); // buffer now empty -> PLC decays last_frame instead of hard zero
        assert!(ring.underruns >= 1);
        assert!(out[0].abs() > 0 && out[958].abs() < out[0].abs());
    }

    #[test]
    fn udp_audio_symmetric_uplink_roundtrip() {
        struct AL {
            tx: mpsc::Sender<(AudioHeader, Vec<i16>)>,
        }
        impl AudioListener for AL {
            fn on_audio_frame(&self, hdr: AudioHeader, pcm_i16: &[i16]) {
                let _ = self.tx.send((hdr, pcm_i16.to_vec()));
            }
        }
        let (tx, rx) = mpsc::channel();
        let mut aud = UdpAudioReceiver::bind(Arc::new(AL { tx })).unwrap();
        let port = aud.local_port;
        aud.start();

        let peer = UdpSocket::bind("127.0.0.1:0").unwrap();
        peer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let mut keepalive = [0u8; AUDIO_HEADER_SIZE];
        AudioHeader {
            magic: MAGIC_AUDS,
            seq: 1,
            pts_ms: 10,
            codec: CODEC_PCM16,
            channels: 2,
            sample_rate_div_100: 480,
            payload_len: 0,
            stream_kind: STREAM_MEDIA,
            flags: AUDIO_FLAG_SILENCE,
        }
        .encode(&mut keepalive);
        peer.send_to(&keepalive, SocketAddr::from(([127, 0, 0, 1], port)))
            .unwrap();

        let (h, samples) = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(h.seq, 1);
        assert!(samples.is_empty());
        assert_eq!(aud.peer_addr().unwrap().port(), peer.local_addr().unwrap().port());

        let uplink_pcm: Vec<i16> = (0..160).map(|i| (i * 100) as i16).collect();
        aud.send_uplink(7, 50, &uplink_pcm, 16000, 1, false)
            .unwrap();
        let mut rbuf = [0u8; 1024];
        let (n, _) = peer.recv_from(&mut rbuf).unwrap();
        let uh = AudioHeader::decode(&rbuf[..n]).unwrap();
        assert_eq!(uh.magic, MAGIC_AUDU);
        assert_eq!(uh.seq, 7);
        assert_eq!(uh.payload_len as usize, 320);
        aud.stop();
    }

    #[test]
    fn multicast_audio_bind_works() {
        struct AL;
        impl AudioListener for AL {
            fn on_audio_frame(&self, _hdr: AudioHeader, _pcm_i16: &[i16]) {}
        }
        let mut aud = UdpAudioReceiver::bind_multicast(
            "239.255.42.99",
            0,
            "127.0.0.1",
            Arc::new(AL),
        )
        .unwrap();
        assert_ne!(aud.local_port, 0);
        aud.start();
        aud.stop();
    }
}
