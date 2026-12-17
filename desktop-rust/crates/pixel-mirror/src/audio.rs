use pixel_core::audio_proto::{resample_pcm_i16, AudioHeader, AudioJitterRing};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub const PLAYBACK_RATE: u32 = 48_000;
pub const PLAYBACK_CHANNELS: u8 = 2;
pub const MIC_RATE: u32 = 16_000;
pub const MIC_CHANNELS: u8 = 1;

#[cfg(target_os = "macos")]
use crate::audio_macos::{MacAudioOutput as PlatformAudioOutput, MacMicCapture as PlatformMicCapture};
#[cfg(target_os = "linux")]
use crate::audio_linux::{LinuxAudioOutput as PlatformAudioOutput, LinuxMicCapture as PlatformMicCapture};
#[cfg(target_os = "windows")]
use crate::audio_win::{WinAudioOutput as PlatformAudioOutput, WinMicCapture as PlatformMicCapture};

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
mod fallback_stub {
    use pixel_core::audio_proto::AudioJitterRing;
    use std::sync::atomic::AtomicBool;
    use std::sync::{Arc, Mutex};

    pub struct StubOut;
    impl StubOut {
        pub fn start(_ring: Arc<Mutex<AudioJitterRing>>, _muted: Arc<AtomicBool>) -> Result<(Self, String), String> {
            Err("Audio output unsupported on this target".into())
        }
    }
    pub struct StubMic;
    impl StubMic {
        pub fn start(_on_pcm: Box<dyn FnMut(&[i16]) + Send>) -> Result<(Self, String), String> {
            Err("Mic capture unsupported on this target".into())
        }
    }
}
#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
use fallback_stub::{StubMic as PlatformMicCapture, StubOut as PlatformAudioOutput};

#[derive(Debug, Clone, Default)]
#[allow(dead_code)]
pub struct AudioPlaybackStats {
    pub backend_label: String,
    pub buffered_ms: u32,
    pub underruns: u64,
    pub drift_drops: u64,
    pub packets_rx: u64,
    pub stream_kind: u8,
    pub source_muted: bool,
}

pub struct AudioPlayer {
    ring: Arc<Mutex<AudioJitterRing>>,
    muted: Arc<AtomicBool>,
    resample_scratch: Mutex<Vec<i16>>,
    backend_label: String,
    output: Option<PlatformAudioOutput>,
}

impl AudioPlayer {
    #[allow(dead_code)]
    pub fn new() -> Result<Self, String> {
        Self::new_with_smooth(false)
    }

    pub fn new_with_smooth(smooth_mode: bool) -> Result<Self, String> {
        let target_fill_ms = if smooth_mode { 30 } else { 20 };
        let ring = Arc::new(Mutex::new(AudioJitterRing::new(
            PLAYBACK_RATE,
            PLAYBACK_CHANNELS,
            target_fill_ms,
            60,
        )));
        let muted = Arc::new(AtomicBool::new(false));
        let (output, backend_label) =
            PlatformAudioOutput::start(Arc::clone(&ring), Arc::clone(&muted))?;
        Ok(Self {
            ring,
            muted,
            resample_scratch: Mutex::new(Vec::with_capacity(4096)),
            backend_label,
            output: Some(output),
        })
    }

    pub fn push_frame(&self, hdr: AudioHeader, pcm_i16: &[i16]) {
        if self.muted.load(Ordering::Relaxed) || pcm_i16.is_empty() {
            return;
        }
        let src_rate = hdr.sample_rate().max(8000);
        let src_ch = hdr.channels.clamp(1, 2);
        let mut scratch = self.resample_scratch.lock().unwrap();
        resample_pcm_i16(
            pcm_i16,
            src_rate,
            src_ch,
            PLAYBACK_RATE,
            PLAYBACK_CHANNELS,
            &mut scratch,
        );
        if !scratch.is_empty() {
            let mut ring = self.ring.lock().unwrap();
            ring.push_pcm(&scratch, hdr.stream_kind, hdr.is_source_muted());
        }
    }

    pub fn set_muted(&self, muted: bool) {
        self.muted.store(muted, Ordering::Relaxed);
        if muted {
            self.ring.lock().unwrap().clear();
        }
    }

    #[allow(dead_code)]
    pub fn is_muted(&self) -> bool {
        self.muted.load(Ordering::Relaxed)
    }

    #[allow(dead_code)]
    pub fn backend_label(&self) -> &str {
        &self.backend_label
    }

    #[allow(dead_code)]
    pub fn stats(&self) -> AudioPlaybackStats {
        let g = self.ring.lock().unwrap();
        AudioPlaybackStats {
            backend_label: self.backend_label.clone(),
            buffered_ms: g.buffered_ms(),
            underruns: g.underruns,
            drift_drops: g.drift_drops,
            packets_rx: g.packets_rx,
            stream_kind: g.stream_kind,
            source_muted: g.source_muted,
        }
    }

    pub fn stop(&mut self) {
        self.output.take();
    }
}

impl Drop for AudioPlayer {
    fn drop(&mut self) {
        self.stop();
    }
}

pub struct MicCapture {
    backend_label: String,
    capture: Option<PlatformMicCapture>,
}

impl MicCapture {
    pub fn start<F>(on_pcm: F) -> Result<Self, String>
    where
        F: FnMut(&[i16]) + Send + 'static,
    {
        let (capture, backend_label) = PlatformMicCapture::start(Box::new(on_pcm))?;
        Ok(Self {
            backend_label,
            capture: Some(capture),
        })
    }

    #[allow(dead_code)]
    pub fn backend_label(&self) -> &str {
        &self.backend_label
    }

    pub fn stop(&mut self) {
        self.capture.take();
    }
}

impl Drop for MicCapture {
    fn drop(&mut self) {
        self.stop();
    }
}
