use openh264::decoder::Decoder;
use openh264::formats::YUVSource;
use pixel_core::VideoCodec;
#[cfg(target_os = "macos")]
use std::sync::Arc;
use std::sync::atomic::{AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Instant;

static NEXT_DECODER_SESSION_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuPreference {
    Auto,
    Discrete,
    Integrated,
    CpuOnly,
}

impl GpuPreference {
    pub fn from_str_pref(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "discrete" | "dgpu" => Self::Discrete,
            "integrated" | "igpu" | "onboard" => Self::Integrated,
            "cpu" | "cpuonly" => Self::CpuOnly,
            _ => Self::Auto,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Discrete => "discrete",
            Self::Integrated => "integrated",
            Self::CpuOnly => "cpu",
        }
    }

    pub fn label_vi(&self) -> &'static str {
        match self {
            Self::Auto => "Tự động (Ưu tiên GPU rời)",
            Self::Discrete => "Card rời (dGPU)",
            Self::Integrated => "Card onboard (iGPU)",
            Self::CpuOnly => "CPU OpenH264",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelFormat {
    Nv12,
    I420,
}

impl PixelFormat {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Nv12 => "NV12",
            Self::I420 => "I420",
        }
    }
}

pub struct DecodedFrame {
    pub width: usize,
    pub height: usize,
    pub format: PixelFormat,
    pub full_range: bool,
    pub y_plane: Vec<u8>,
    pub uv_plane: Vec<u8>, // NV12 interleaved UV OR I420 U plane
    pub v_plane: Vec<u8>,  // Empty for NV12; V plane for I420
    #[cfg(target_os = "macos")]
    pub hw_surface: Option<Arc<crate::decoder_vt::ZeroCopySurface>>,
    pub seq_id: u64,
}

impl DecodedFrame {
    pub fn new_empty() -> Self {
        Self {
            width: 0,
            height: 0,
            format: PixelFormat::Nv12,
            full_range: false,
            y_plane: Vec::new(),
            uv_plane: Vec::new(),
            v_plane: Vec::new(),
            #[cfg(target_os = "macos")]
            hw_surface: None,
            seq_id: 0,
        }
    }

    pub fn clear_hw_surface(&mut self) {
        #[cfg(target_os = "macos")]
        {
            self.hw_surface = None;
        }
    }

    /// Populates CPU YUV planes from a zero-copy GPU surface on demand (e.g. screenshots / `--check`).
    pub fn readback_cpu_planes(&mut self) -> bool {
        if !self.y_plane.is_empty() {
            return true;
        }
        #[cfg(target_os = "macos")]
        if let Some(surface) = &self.hw_surface {
            if surface.readback_nv12(&mut self.y_plane, &mut self.uv_plane) {
                self.v_plane.clear();
                self.format = PixelFormat::Nv12;
                self.width = surface.width();
                self.height = surface.height();
                self.full_range = surface.full_range();
                return true;
            }
        }
        false
    }

    pub fn sample_non_black_luma(&self, max_samples: usize) -> u64 {
        if max_samples == 0 {
            return 0;
        }
        if !self.y_plane.is_empty() {
            let step = (self.y_plane.len() / max_samples).max(1);
            return self
                .y_plane
                .iter()
                .step_by(step)
                .take(max_samples)
                .filter(|&&y| y > 20)
                .count() as u64;
        }
        #[cfg(target_os = "macos")]
        if let Some(surface) = &self.hw_surface {
            return surface.sample_non_black_luma(max_samples);
        }
        0
    }
}

/// Copies a strided 2D image plane row-by-row into a tightly packed `dst` buffer.
pub(crate) fn copy_plane_tight(
    src: &[u8],
    src_stride: usize,
    row_bytes: usize,
    rows: usize,
    dst: &mut Vec<u8>,
) {
    let total = row_bytes.saturating_mul(rows);
    if dst.len() != total {
        dst.resize(total, 0);
    }
    if total == 0 {
        return;
    }
    if src_stride == row_bytes && src.len() >= total {
        dst.copy_from_slice(&src[..total]);
        return;
    }
    for r in 0..rows {
        let s_off = r.saturating_mul(src_stride);
        let d_off = r.saturating_mul(row_bytes);
        if s_off + row_bytes <= src.len() {
            dst[d_off..d_off + row_bytes].copy_from_slice(&src[s_off..s_off + row_bytes]);
        }
    }
}

/// Splits an Annex-B byte stream (3-byte `00 00 01` or 4-byte `00 00 00 01` start codes) into NAL unit slices.
pub(crate) fn split_annexb_nals(data: &[u8]) -> Vec<&[u8]> {
    let mut nals = Vec::new();
    let len = data.len();
    let mut i = 0usize;
    let mut nal_start: Option<usize> = None;

    while i + 2 < len {
        if data[i] == 0 && data[i + 1] == 0 {
            let sc_len = if data[i + 2] == 1 {
                Some(3)
            } else if i + 3 < len && data[i + 2] == 0 && data[i + 3] == 1 {
                Some(4)
            } else {
                None
            };
            if let Some(sc) = sc_len {
                if let Some(prev) = nal_start {
                    let mut end = i;
                    while end > prev && data[end - 1] == 0 {
                        end -= 1;
                    }
                    if end > prev {
                        nals.push(&data[prev..end]);
                    }
                }
                i += sc;
                nal_start = Some(i);
                continue;
            }
        }
        i += 1;
    }

    if let Some(prev) = nal_start {
        if prev < len {
            nals.push(&data[prev..len]);
        }
    }
    nals
}

enum BackendEngine {
    #[cfg(target_os = "macos")]
    VideoToolbox(crate::decoder_vt::VideoToolboxDecoder),
    #[cfg(target_os = "linux")]
    LinuxHw(crate::decoder_linux::LinuxHwDecoder),
    #[cfg(target_os = "windows")]
    WinMfHw(crate::decoder_win::WinMfHwDecoder),
    OpenH264(Decoder),
}

#[allow(dead_code)]
pub type VideoDecoder = H264Decoder;

pub fn video_codec_label(codec: VideoCodec) -> &'static str {
    match codec {
        VideoCodec::H264 => "H.264",
        VideoCodec::Hevc => "HEVC",
        VideoCodec::Av1 => "AV1",
    }
}

pub struct H264Decoder {
    session_id: u64,
    #[allow(dead_code)]
    gpu_pref: GpuPreference,
    inner: Mutex<BackendEngine>,
    fallback_sw: Mutex<Option<Decoder>>,
    latest: Mutex<Option<DecodedFrame>>,
    recycled: Mutex<Option<DecodedFrame>>,
    frame_counter: AtomicU64,
    total_decode_us: AtomicU64,
    video_w: AtomicI32,
    video_h: AtomicI32,
    backend_desc: Mutex<String>,
    hw_active: std::sync::atomic::AtomicBool,
    hw_consec_errors: AtomicU32,
    needs_idr: std::sync::atomic::AtomicBool,
    cached_sps_pps: Mutex<(Vec<u8>, Vec<u8>)>,
    latest_format: Mutex<PixelFormat>,
    active_codec: Mutex<VideoCodec>,
}

impl H264Decoder {
    pub fn new(pref: GpuPreference) -> Result<Self, String> {
        let mut engine: Option<(BackendEngine, String, bool)> = None;

        if pref != GpuPreference::CpuOnly {
            #[cfg(target_os = "macos")]
            {
                if let Ok(vt) = crate::decoder_vt::VideoToolboxDecoder::new(pref) {
                    let desc = vt.backend_label();
                    let hw = vt.is_hardware_accelerated();
                    engine = Some((BackendEngine::VideoToolbox(vt), desc, hw));
                }
            }
            #[cfg(target_os = "linux")]
            {
                if let Ok(lh) = crate::decoder_linux::LinuxHwDecoder::try_new(pref) {
                    let desc = lh.backend_label();
                    engine = Some((BackendEngine::LinuxHw(lh), desc, true));
                }
            }
            #[cfg(target_os = "windows")]
            {
                if let Ok(wh) = crate::decoder_win::WinMfHwDecoder::try_new(pref) {
                    let desc = wh.backend_label();
                    engine = Some((BackendEngine::WinMfHw(wh), desc, true));
                }
            }
        }

        let (chosen_engine, desc, hw) = match engine {
            Some(v) => v,
            None => {
                let sw = Decoder::new().map_err(|e| format!("OpenH264 init failed: {e}"))?;
                (
                    BackendEngine::OpenH264(sw),
                    "OpenH264 SIMD (CPU -> GPU YUV Shader)".to_string(),
                    false,
                )
            }
        };

        Ok(Self {
            session_id: NEXT_DECODER_SESSION_ID.fetch_add(1, Ordering::Relaxed),
            gpu_pref: pref,
            inner: Mutex::new(chosen_engine),
            fallback_sw: Mutex::new(None),
            latest: Mutex::new(None),
            recycled: Mutex::new(None),
            frame_counter: AtomicU64::new(0),
            total_decode_us: AtomicU64::new(0),
            video_w: AtomicI32::new(0),
            video_h: AtomicI32::new(0),
            backend_desc: Mutex::new(desc),
            hw_active: std::sync::atomic::AtomicBool::new(hw),
            hw_consec_errors: AtomicU32::new(0),
            needs_idr: std::sync::atomic::AtomicBool::new(false),
            cached_sps_pps: Mutex::new((Vec::new(), Vec::new())),
            latest_format: Mutex::new(if hw { PixelFormat::Nv12 } else { PixelFormat::I420 }),
            active_codec: Mutex::new(VideoCodec::H264),
        })
    }

    pub fn take_needs_idr(&self) -> bool {
        self.needs_idr.swap(false, Ordering::Relaxed)
    }

    pub fn session_id(&self) -> u64 {
        self.session_id
    }

    #[allow(dead_code)]
    pub fn active_codec(&self) -> VideoCodec {
        *self.active_codec.lock().unwrap()
    }

    pub fn backend_label(&self) -> String {
        self.backend_desc.lock().unwrap().clone()
    }

    pub fn is_hardware_accelerated(&self) -> bool {
        self.hw_active.load(Ordering::Relaxed)
    }

    pub fn current_video_dims(&self) -> (i32, i32) {
        (
            self.video_w.load(Ordering::Relaxed),
            self.video_h.load(Ordering::Relaxed),
        )
    }

    pub fn total_decoded_frames(&self) -> u64 {
        self.frame_counter.load(Ordering::Relaxed)
    }

    pub fn avg_decode_us(&self) -> u64 {
        let count = self.frame_counter.load(Ordering::Relaxed);
        if count == 0 {
            0
        } else {
            self.total_decode_us.load(Ordering::Relaxed) / count
        }
    }

    pub fn latest_pixel_format(&self) -> PixelFormat {
        *self.latest_format.lock().unwrap()
    }

    #[cfg(test)]
    pub fn decode_annexb(&self, annexb: &[u8]) -> Result<bool, String> {
        self.decode_frame(annexb, VideoCodec::H264)
    }

    pub fn decode_frame(&self, payload: &[u8], codec: VideoCodec) -> Result<bool, String> {
        if payload.len() < 4 {
            return Ok(false);
        }
        *self.active_codec.lock().unwrap() = codec;

        if codec == VideoCodec::H264 {
            // Cache H.264 SPS/PPS so hot-fallback to OpenH264 mid-stream has parameter sets.
            let mut g = self.cached_sps_pps.lock().unwrap();
            for nal in split_annexb_nals(payload) {
                if !nal.is_empty() {
                    match nal[0] & 0x1F {
                        7 => g.0 = nal.to_vec(),
                        8 => g.1 = nal.to_vec(),
                        _ => {}
                    }
                }
            }
        }

        let mut frame = self
            .recycled
            .lock()
            .unwrap()
            .take()
            .unwrap_or_else(DecodedFrame::new_empty);
        frame.clear_hw_surface();

        let t0 = Instant::now();
        let mut engine = self.inner.lock().unwrap();

        let decode_res: Result<bool, String> = match &mut *engine {
            #[cfg(target_os = "macos")]
            BackendEngine::VideoToolbox(vt) => {
                let r = vt.decode_frame(payload, codec, &mut frame);
                if vt.take_needs_idr() {
                    self.needs_idr.store(true, Ordering::Relaxed);
                }
                if vt.did_verify_hw() {
                    self.hw_active.store(vt.is_hardware_accelerated(), Ordering::Relaxed);
                    *self.backend_desc.lock().unwrap() = vt.backend_label();
                }
                r
            }
            #[cfg(target_os = "linux")]
            BackendEngine::LinuxHw(lh) => {
                let r = lh.decode_frame(payload, codec, &mut frame);
                *self.backend_desc.lock().unwrap() = lh.backend_label();
                r
            }
            #[cfg(target_os = "windows")]
            BackendEngine::WinMfHw(wh) => {
                let r = wh.decode_frame(payload, codec, &mut frame);
                *self.backend_desc.lock().unwrap() = wh.backend_label();
                r
            }
            BackendEngine::OpenH264(dec) => {
                if codec != VideoCodec::H264 {
                    Err(format!(
                        "OpenH264 software backend only supports H.264 (got {})",
                        video_codec_label(codec)
                    ))
                } else {
                    decode_openh264_i420(dec, payload, &mut frame)
                }
            }
        };

        let got = match decode_res {
            Ok(v) => {
                self.hw_consec_errors.store(0, Ordering::Relaxed);
                v
            }
            Err(hw_err) if !matches!(&*engine, BackendEngine::OpenH264(_)) => {
                let err_streak = self.hw_consec_errors.fetch_add(1, Ordering::Relaxed) + 1;
                if err_streak < 5 || codec != VideoCodec::H264 {
                    #[cfg(target_os = "macos")]
                    if err_streak < 5 && matches!(&*engine, BackendEngine::VideoToolbox(_)) {
                        if let Ok(mut fresh_vt) = crate::decoder_vt::VideoToolboxDecoder::new(self.gpu_pref) {
                            if codec == VideoCodec::H264 {
                                let (sps, pps) = self.cached_sps_pps.lock().unwrap().clone();
                                fresh_vt.seed_sps_pps(&sps, &pps);
                            }
                            *engine = BackendEngine::VideoToolbox(fresh_vt);
                            self.needs_idr.store(true, Ordering::Relaxed);
                        }
                    }
                    *self.recycled.lock().unwrap() = Some(frame);
                    if codec != VideoCodec::H264 && err_streak >= 5 {
                        return Err(hw_err);
                    }
                    return Ok(false);
                }
                // Automatic safe fallback to OpenH264 after repeated unrecoverable H.264 HW failures
                let mut sw = match Decoder::new() {
                    Ok(d) => d,
                    Err(e) => {
                        *self.recycled.lock().unwrap() = Some(frame);
                        return Err(format!("HW error ({hw_err}) and OpenH264 fallback failed: {e}"));
                    }
                };
                let (sps, pps) = self.cached_sps_pps.lock().unwrap().clone();
                if !sps.is_empty() && !pps.is_empty() {
                    let mut cfg = Vec::with_capacity(8 + sps.len() + pps.len());
                    cfg.extend_from_slice(&[0, 0, 0, 1]);
                    cfg.extend_from_slice(&sps);
                    cfg.extend_from_slice(&[0, 0, 0, 1]);
                    cfg.extend_from_slice(&pps);
                    let _ = sw.decode(&cfg);
                }
                let ok = decode_openh264_i420(&mut sw, payload, &mut frame);
                *engine = BackendEngine::OpenH264(sw);
                self.hw_active.store(false, Ordering::Relaxed);
                *self.backend_desc.lock().unwrap() = "OpenH264 SIMD Fallback (CPU -> GPU YUV)".to_string();
                let _ = &self.fallback_sw;
                ok?
            }
            Err(e) => {
                *self.recycled.lock().unwrap() = Some(frame);
                return Err(e);
            }
        };

        let elapsed_us = t0.elapsed().as_micros() as u64;
        if got && frame.width > 0 && frame.height > 0 {
            self.total_decode_us.fetch_add(elapsed_us, Ordering::Relaxed);
            self.video_w.store(frame.width as i32, Ordering::Relaxed);
            self.video_h.store(frame.height as i32, Ordering::Relaxed);
            *self.latest_format.lock().unwrap() = frame.format;
            let seq_id = self.frame_counter.fetch_add(1, Ordering::Relaxed) + 1;
            frame.seq_id = seq_id;
            let prev = self.latest.lock().unwrap().replace(frame);
            if let Some(old) = prev {
                *self.recycled.lock().unwrap() = Some(old);
            }
            Ok(true)
        } else {
            *self.recycled.lock().unwrap() = Some(frame);
            Ok(false)
        }
    }

    /// Reads back the latest decoded frame into CPU NV12/I420 planes on-demand (used for PNG screenshots).
    pub fn snapshot_latest_cpu_frame(&self) -> Option<(usize, usize, PixelFormat, bool, Vec<u8>, Vec<u8>, Vec<u8>)> {
        let mut g = self.latest.lock().unwrap();
        let frame = g.as_mut()?;
        if !frame.readback_cpu_planes() && frame.y_plane.is_empty() {
            return None;
        }
        Some((
            frame.width,
            frame.height,
            frame.format,
            frame.full_range,
            frame.y_plane.clone(),
            frame.uv_plane.clone(),
            frame.v_plane.clone(),
        ))
    }

    pub fn take_latest_if_newer(&self, last_seen_seq: u64) -> Option<DecodedFrame> {
        let mut g = self.latest.lock().unwrap();
        match g.as_ref() {
            Some(f) if f.seq_id > last_seen_seq => g.take(),
            _ => None,
        }
    }

    pub fn recycle_frame(&self, frame: DecodedFrame) {
        *self.recycled.lock().unwrap() = Some(frame);
    }
}

fn decode_openh264_i420(dec: &mut Decoder, annexb: &[u8], out: &mut DecodedFrame) -> Result<bool, String> {
    out.clear_hw_surface();
    match dec.decode(annexb) {
        Ok(Some(yuv)) => {
            let (w, h) = yuv.dimensions();
            if w == 0 || h == 0 {
                return Ok(false);
            }
            let (sy, su, sv) = yuv.strides();
            let cw = (w + 1) / 2;
            let ch = (h + 1) / 2;
            out.width = w;
            out.height = h;
            out.format = PixelFormat::I420;
            out.full_range = false;
            copy_plane_tight(yuv.y(), sy, w, h, &mut out.y_plane);
            copy_plane_tight(yuv.u(), su, cw, ch, &mut out.uv_plane);
            copy_plane_tight(yuv.v(), sv, cw, ch, &mut out.v_plane);
            Ok(true)
        }
        Ok(None) => Ok(false),
        Err(e) => Err(format!("OpenH264 decode error: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn annexb_nal_splitter_3_and_4_byte_start_codes() {
        let stream: Vec<u8> = vec![
            0, 0, 0, 1, 0x67, 0x42, 0xC0, 0x1F, // SPS (4-byte start)
            0, 0, 1, 0x68, 0xCE, 0x3C, 0x80,    // PPS (3-byte start)
            0, 0, 0, 1, 0x65, 0x88, 0x84,       // IDR (4-byte start)
        ];
        let nals = split_annexb_nals(&stream);
        assert_eq!(nals.len(), 3);
        assert_eq!(nals[0], &[0x67, 0x42, 0xC0, 0x1F]);
        assert_eq!(nals[1], &[0x68, 0xCE, 0x3C, 0x80]);
        assert_eq!(nals[2], &[0x65, 0x88, 0x84]);
    }

    #[test]
    fn hevc_parameter_set_nals_parsed() {
        let stream: Vec<u8> = vec![
            0, 0, 0, 1, 0x40, 0x01, 0x0C, 0x01, // VPS (type 32: (0x40 >> 1) & 0x3F = 32)
            0, 0, 0, 1, 0x42, 0x01, 0x01, 0x01, // SPS (type 33)
            0, 0, 0, 1, 0x44, 0x01, 0xC0, 0xF3, // PPS (type 34)
            0, 0, 0, 1, 0x26, 0x01, 0xAF, 0x08, // IDR_W_RADL (type 19)
        ];
        let nals = split_annexb_nals(&stream);
        assert_eq!(nals.len(), 4);
        assert_eq!((nals[0][0] >> 1) & 0x3F, 32);
        assert_eq!((nals[1][0] >> 1) & 0x3F, 33);
        assert_eq!((nals[2][0] >> 1) & 0x3F, 34);
        assert_eq!((nals[3][0] >> 1) & 0x3F, 19);
    }

    #[test]
    fn strided_plane_copy_compacts_tightly() {
        let src = vec![
            10, 11, 12, 13, 99, 99,
            20, 21, 22, 23, 88, 88,
        ];
        let mut dst = Vec::new();
        copy_plane_tight(&src, 6, 4, 2, &mut dst);
        assert_eq!(dst, vec![10, 11, 12, 13, 20, 21, 22, 23]);
    }

    #[test]
    fn decode_sps_pps_does_not_deadlock() {
        use openh264::encoder::Encoder;
        use openh264::formats::{RgbSliceU8, YUVBuffer};

        let raw_rgb = vec![128u8; 64 * 64 * 3];
        let yuv = YUVBuffer::from_rgb_source(RgbSliceU8::new(&raw_rgb, (64, 64)));
        let mut enc = Encoder::new().expect("encoder init");
        let bs = enc.encode(&yuv).expect("encode test frame").to_vec();

        let mut cfg_prefix = Vec::new();
        for nal in split_annexb_nals(&bs) {
            if nal.is_empty() {
                continue;
            }
            let ntype = nal[0] & 0x1F;
            if ntype == 7 || ntype == 8 {
                cfg_prefix.extend_from_slice(&[0, 0, 0, 1]);
                cfg_prefix.extend_from_slice(nal);
            }
        }
        assert!(!cfg_prefix.is_empty());

        for pref in [GpuPreference::Auto, GpuPreference::CpuOnly] {
            let dec = H264Decoder::new(pref).expect("decoder init");
            let res_cfg = dec.decode_annexb(&cfg_prefix);
            assert!(res_cfg.is_ok(), "cfg decode failed for {pref:?}: {res_cfg:?}");
            let res_full = dec.decode_annexb(&bs);
            assert!(res_full.is_ok(), "frame decode failed for {pref:?}: {res_full:?}");
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn vt_reconfig_skips_pre_idr_pframe_without_fallback() {
        use openh264::encoder::Encoder;
        use openh264::formats::{RgbSliceU8, YUVBuffer};

        let raw_p = vec![120u8; 64 * 96 * 3];
        let yuv_p = YUVBuffer::from_rgb_source(RgbSliceU8::new(&raw_p, (64, 96)));
        let mut enc_p = Encoder::new().expect("portrait encoder");
        let bs_p_idr = enc_p.encode(&yuv_p).expect("portrait idr").to_vec();

        let raw_l = vec![160u8; 128 * 64 * 3];
        let yuv_l0 = YUVBuffer::from_rgb_source(RgbSliceU8::new(&raw_l, (128, 64)));
        let mut enc_l = Encoder::new().expect("landscape encoder");
        let bs_l_idr = enc_l.encode(&yuv_l0).expect("landscape idr").to_vec();
        let yuv_l1 = YUVBuffer::from_rgb_source(RgbSliceU8::new(&raw_l, (128, 64)));
        let bs_l_p = enc_l.encode(&yuv_l1).expect("landscape pframe").to_vec();

        let mut cfg_land = Vec::new();
        for nal in split_annexb_nals(&bs_l_idr) {
            if !nal.is_empty() && matches!(nal[0] & 0x1F, 7 | 8) {
                cfg_land.extend_from_slice(&[0, 0, 0, 1]);
                cfg_land.extend_from_slice(nal);
            }
        }
        assert!(!cfg_land.is_empty());

        let dec = H264Decoder::new(GpuPreference::Auto).expect("vt decoder");
        assert_eq!(dec.decode_annexb(&bs_p_idr), Ok(true));
        assert_eq!(dec.current_video_dims(), (64, 96));
        assert!(dec.snapshot_latest_cpu_frame().is_some());

        assert_eq!(dec.decode_annexb(&cfg_land), Ok(false));
        let pre_idr = dec.decode_annexb(&bs_l_p);
        assert!(pre_idr.is_ok());
        if matches!(pre_idr, Ok(false)) {
            assert!(dec.take_needs_idr());
        }
        assert_eq!(dec.decode_annexb(&bs_l_idr), Ok(true));
        assert_eq!(dec.current_video_dims(), (128, 64));
    }
}
