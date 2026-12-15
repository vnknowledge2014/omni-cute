use crate::audio::{MIC_CHANNELS, MIC_RATE, PLAYBACK_CHANNELS, PLAYBACK_RATE};
use pixel_core::audio_proto::AudioJitterRing;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use windows::Win32::Media::Audio::{
    eCapture, eConsole, eRender, IAudioCaptureClient, IAudioClient, IAudioRenderClient,
    IMMDeviceEnumerator, MMDeviceEnumerator, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, WAVEFORMATEX,
    WAVE_FORMAT_PCM,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
};

fn pcm16_wfx(rate: u32, channels: u16) -> WAVEFORMATEX {
    let block_align = channels * 2;
    WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM as u16,
        nChannels: channels,
        nSamplesPerSec: rate,
        nAvgBytesPerSec: rate * (block_align as u32),
        nBlockAlign: block_align,
        wBitsPerSample: 16,
        cbSize: 0,
    }
}

pub struct WinAudioOutput {
    running: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl WinAudioOutput {
    pub fn start(
        ring: Arc<Mutex<AudioJitterRing>>,
        muted: Arc<AtomicBool>,
    ) -> Result<(Self, String), String> {
        let running = Arc::new(AtomicBool::new(true));
        let r_run = Arc::clone(&running);
        let (tx, rx) = mpsc::sync_channel::<Result<String, String>>(1);

        let handle = std::thread::Builder::new()
            .name("audio-win-out".into())
            .spawn(move || unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                let init_res: Result<(IAudioClient, IAudioRenderClient, u32), String> = (|| {
                    let enumerator: IMMDeviceEnumerator =
                        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                            .map_err(|e| format!("MMDeviceEnumerator failed: {e}"))?;
                    let dev = enumerator
                        .GetDefaultAudioEndpoint(eRender, eConsole)
                        .map_err(|e| format!("GetDefaultAudioEndpoint failed: {e}"))?;
                    let client: IAudioClient = dev
                        .Activate(CLSCTX_ALL, None)
                        .map_err(|e| format!("IMMDevice::Activate(IAudioClient) failed: {e}"))?;
                    let wfx = pcm16_wfx(PLAYBACK_RATE, PLAYBACK_CHANNELS as u16);
                    client
                        .Initialize(
                            AUDCLNT_SHAREMODE_SHARED,
                            AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                                | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                            400_000, // 40ms in 100ns units
                            0,
                            &wfx,
                            None,
                        )
                        .map_err(|e| format!("WASAPI Initialize failed: {e}"))?;
                    let buf_frames = client
                        .GetBufferSize()
                        .map_err(|e| format!("GetBufferSize failed: {e}"))?;
                    let render: IAudioRenderClient = client
                        .GetService()
                        .map_err(|e| format!("GetService(IAudioRenderClient) failed: {e}"))?;
                    client
                        .Start()
                        .map_err(|e| format!("WASAPI Start failed: {e}"))?;
                    Ok((client, render, buf_frames))
                })();

                let (client, render, buf_frames) = match init_res {
                    Ok(v) => {
                        let _ = tx.send(Ok("Windows WASAPI (48kHz Stereo)".to_string()));
                        v
                    }
                    Err(e) => {
                        let _ = tx.send(Err(e));
                        CoUninitialize();
                        return;
                    }
                };

                let mut scratch = Vec::<i16>::with_capacity(4096);
                while r_run.load(Ordering::Relaxed) {
                    let pad = client.GetCurrentPadding().unwrap_or(buf_frames);
                    let avail = buf_frames.saturating_sub(pad);
                    if avail >= (PLAYBACK_RATE / 100) {
                        let write_frames = avail.min(PLAYBACK_RATE / 50);
                        let samples_needed = (write_frames as usize) * (PLAYBACK_CHANNELS as usize);
                        scratch.resize(samples_needed, 0);
                        if muted.load(Ordering::Relaxed) {
                            scratch.fill(0);
                        } else if let Ok(mut g) = ring.lock() {
                            g.pull_i16(&mut scratch);
                        } else {
                            scratch.fill(0);
                        }
                        if let Ok(ptr) = render.GetBuffer(write_frames) {
                            if !ptr.is_null() {
                                let dst = std::slice::from_raw_parts_mut(ptr as *mut i16, samples_needed);
                                dst.copy_from_slice(&scratch);
                            }
                            let _ = render.ReleaseBuffer(write_frames, 0);
                        }
                    } else {
                        std::thread::sleep(Duration::from_millis(4));
                    }
                }
                let _ = client.Stop();
                drop(render);
                drop(client);
                CoUninitialize();
            })
            .map_err(|e| format!("Spawn WASAPI output thread failed: {e}"))?;

        match rx.recv_timeout(Duration::from_secs(3)) {
            Ok(Ok(label)) => Ok((
                Self {
                    running,
                    thread: Some(handle),
                },
                label,
            )),
            Ok(Err(e)) => {
                running.store(false, Ordering::SeqCst);
                let _ = handle.join();
                Err(e)
            }
            Err(_) => {
                running.store(false, Ordering::SeqCst);
                Err("Timed out initializing WASAPI output".into())
            }
        }
    }
}

impl Drop for WinAudioOutput {
    fn drop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
        if let Some(h) = self.thread.take() {
            let _ = h.join();
        }
    }
}

pub struct WinMicCapture {
    running: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl WinMicCapture {
    pub fn start(mut on_pcm: Box<dyn FnMut(&[i16]) + Send>) -> Result<(Self, String), String> {
        let running = Arc::new(AtomicBool::new(true));
        let r_run = Arc::clone(&running);
        let (tx, rx) = mpsc::sync_channel::<Result<String, String>>(1);

        let handle = std::thread::Builder::new()
            .name("audio-win-mic".into())
            .spawn(move || unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                let init_res: Result<(IAudioClient, IAudioCaptureClient), String> = (|| {
                    let enumerator: IMMDeviceEnumerator =
                        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                            .map_err(|e| format!("MMDeviceEnumerator failed: {e}"))?;
                    let dev = enumerator
                        .GetDefaultAudioEndpoint(eCapture, eConsole)
                        .map_err(|e| format!("GetDefaultAudioEndpoint(eCapture) failed: {e}"))?;
                    let client: IAudioClient = dev
                        .Activate(CLSCTX_ALL, None)
                        .map_err(|e| format!("IMMDevice::Activate(IAudioClient) failed: {e}"))?;
                    let wfx = pcm16_wfx(MIC_RATE, MIC_CHANNELS as u16);
                    client
                        .Initialize(
                            AUDCLNT_SHAREMODE_SHARED,
                            AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                                | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                            400_000,
                            0,
                            &wfx,
                            None,
                        )
                        .map_err(|e| format!("WASAPI Mic Initialize failed: {e}"))?;
                    let cap: IAudioCaptureClient = client
                        .GetService()
                        .map_err(|e| format!("GetService(IAudioCaptureClient) failed: {e}"))?;
                    client
                        .Start()
                        .map_err(|e| format!("WASAPI Mic Start failed: {e}"))?;
                    Ok((client, cap))
                })();

                let (client, cap) = match init_res {
                    Ok(v) => {
                        let _ = tx.send(Ok("Windows WASAPI Mic (16kHz Mono)".to_string()));
                        v
                    }
                    Err(e) => {
                        let _ = tx.send(Err(e));
                        CoUninitialize();
                        return;
                    }
                };

                while r_run.load(Ordering::Relaxed) {
                    let mut got_any = false;
                    while let Ok(pkt_frames) = cap.GetNextPacketSize() {
                        if pkt_frames == 0 {
                            break;
                        }
                        got_any = true;
                        let mut ptr: *mut u8 = std::ptr::null_mut();
                        let mut frames_read = 0u32;
                        let mut flags = 0u32;
                        if cap
                            .GetBuffer(&mut ptr, &mut frames_read, &mut flags, None, None)
                            .is_ok()
                        {
                            if frames_read > 0 && !ptr.is_null() {
                                let samples = (frames_read as usize) * (MIC_CHANNELS as usize);
                                let slice = std::slice::from_raw_parts(ptr as *const i16, samples);
                                on_pcm(slice);
                            }
                            let _ = cap.ReleaseBuffer(frames_read);
                        } else {
                            break;
                        }
                    }
                    if !got_any {
                        std::thread::sleep(Duration::from_millis(6));
                    }
                }
                let _ = client.Stop();
                drop(cap);
                drop(client);
                CoUninitialize();
            })
            .map_err(|e| format!("Spawn WASAPI mic thread failed: {e}"))?;

        match rx.recv_timeout(Duration::from_secs(3)) {
            Ok(Ok(label)) => Ok((
                Self {
                    running,
                    thread: Some(handle),
                },
                label,
            )),
            Ok(Err(e)) => {
                running.store(false, Ordering::SeqCst);
                let _ = handle.join();
                Err(e)
            }
            Err(_) => {
                running.store(false, Ordering::SeqCst);
                Err("Timed out initializing WASAPI mic".into())
            }
        }
    }
}

impl Drop for WinMicCapture {
    fn drop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
        if let Some(h) = self.thread.take() {
            let _ = h.join();
        }
    }
}
