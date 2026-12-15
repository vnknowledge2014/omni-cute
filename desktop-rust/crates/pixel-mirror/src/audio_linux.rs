#![allow(non_camel_case_types)]

use crate::audio::{MIC_CHANNELS, MIC_RATE, PLAYBACK_CHANNELS, PLAYBACK_RATE};
use libloading::Library;
use pixel_core::audio_proto::AudioJitterRing;
use std::ffi::{c_void, CString};
use std::os::raw::{c_char, c_int, c_long, c_uint, c_ulong};
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

const PA_STREAM_PLAYBACK: c_int = 1;
const PA_STREAM_RECORD: c_int = 2;
const PA_SAMPLE_S16LE: i32 = 3;

#[repr(C)]
struct PaSampleSpec {
    format: i32,
    rate: u32,
    channels: u8,
}

#[repr(C)]
struct PaBufferAttr {
    maxlength: u32,
    tlength: u32,
    prebuf: u32,
    minreq: u32,
    fragsize: u32,
}

type FnPaSimpleNew = unsafe extern "C" fn(
    server: *const c_char,
    name: *const c_char,
    dir: c_int,
    dev: *const c_char,
    stream_name: *const c_char,
    ss: *const PaSampleSpec,
    map: *const c_void,
    attr: *const PaBufferAttr,
    error: *mut c_int,
) -> *mut c_void;
type FnPaSimpleWrite = unsafe extern "C" fn(*mut c_void, *const c_void, usize, *mut c_int) -> c_int;
type FnPaSimpleRead = unsafe extern "C" fn(*mut c_void, *mut c_void, usize, *mut c_int) -> c_int;
type FnPaSimpleFree = unsafe extern "C" fn(*mut c_void);

const SND_PCM_STREAM_PLAYBACK: c_int = 0;
const SND_PCM_STREAM_CAPTURE: c_int = 1;
const SND_PCM_FORMAT_S16_LE: c_int = 2;
const SND_PCM_ACCESS_RW_INTERLEAVED: c_int = 3;

type FnSndPcmOpen = unsafe extern "C" fn(*mut *mut c_void, *const c_char, c_int, c_int) -> c_int;
type FnSndPcmSetParams =
    unsafe extern "C" fn(*mut c_void, c_int, c_int, c_uint, c_uint, c_int, c_uint) -> c_int;
type FnSndPcmWritei = unsafe extern "C" fn(*mut c_void, *const c_void, c_ulong) -> c_long;
type FnSndPcmReadi = unsafe extern "C" fn(*mut c_void, *mut c_void, c_ulong) -> c_long;
type FnSndPcmPrepare = unsafe extern "C" fn(*mut c_void) -> c_int;
type FnSndPcmClose = unsafe extern "C" fn(*mut c_void) -> c_int;

pub struct LinuxAudioOutput {
    running: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl LinuxAudioOutput {
    pub fn start(
        ring: Arc<Mutex<AudioJitterRing>>,
        muted: Arc<AtomicBool>,
    ) -> Result<(Self, String), String> {
        let running = Arc::new(AtomicBool::new(true));
        let r_run = Arc::clone(&running);
        let (tx, rx) = mpsc::sync_channel::<Result<String, String>>(1);

        let handle = std::thread::Builder::new()
            .name("audio-linux-out".into())
            .spawn(move || {
                if let Ok((lib, pa, fn_write, fn_free)) = open_pulse_stream(
                    PA_STREAM_PLAYBACK,
                    "Pixel Mirror Audio",
                    PLAYBACK_RATE,
                    PLAYBACK_CHANNELS,
                ) {
                    let _ = tx.send(Ok("PulseAudio (libpulse-simple 48kHz)".to_string()));
                    let frames = (PLAYBACK_RATE / 100) as usize;
                    let mut pcm = vec![0i16; frames * (PLAYBACK_CHANNELS as usize)];
                    while r_run.load(Ordering::Relaxed) {
                        if muted.load(Ordering::Relaxed) {
                            pcm.fill(0);
                        } else if let Ok(mut g) = ring.lock() {
                            g.pull_i16(&mut pcm);
                        } else {
                            pcm.fill(0);
                        }
                        let mut err: c_int = 0;
                        let ret = unsafe {
                            fn_write(pa, pcm.as_ptr() as *const c_void, pcm.len() * 2, &mut err)
                        };
                        if ret < 0 {
                            std::thread::sleep(Duration::from_millis(10));
                        }
                    }
                    unsafe {
                        fn_free(pa);
                    }
                    drop(lib);
                    return;
                }

                match open_alsa_pcm(SND_PCM_STREAM_PLAYBACK, PLAYBACK_RATE, PLAYBACK_CHANNELS) {
                    Ok((lib, pcm_h, fn_writei, _fn_readi, fn_prepare, fn_close)) => {
                        let _ = tx.send(Ok("ALSA (libasound 48kHz)".to_string()));
                        let frames = (PLAYBACK_RATE / 100) as usize;
                        let mut pcm = vec![0i16; frames * (PLAYBACK_CHANNELS as usize)];
                        while r_run.load(Ordering::Relaxed) {
                            if muted.load(Ordering::Relaxed) {
                                pcm.fill(0);
                            } else if let Ok(mut g) = ring.lock() {
                                g.pull_i16(&mut pcm);
                            } else {
                                pcm.fill(0);
                            }
                            let written = unsafe {
                                fn_writei(pcm_h, pcm.as_ptr() as *const c_void, frames as c_ulong)
                            };
                            if written < 0 {
                                unsafe {
                                    let _ = fn_prepare(pcm_h);
                                }
                            }
                        }
                        unsafe {
                            let _ = fn_close(pcm_h);
                        }
                        drop(lib);
                    }
                    Err(e) => {
                        let _ = tx.send(Err(e));
                    }
                }
            })
            .map_err(|e| format!("Spawn Linux audio thread failed: {e}"))?;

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
                Err("Timed out initializing Linux audio".into())
            }
        }
    }
}

impl Drop for LinuxAudioOutput {
    fn drop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
        if let Some(h) = self.thread.take() {
            let _ = h.join();
        }
    }
}

pub struct LinuxMicCapture {
    running: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl LinuxMicCapture {
    pub fn start(mut on_pcm: Box<dyn FnMut(&[i16]) + Send>) -> Result<(Self, String), String> {
        let running = Arc::new(AtomicBool::new(true));
        let r_run = Arc::clone(&running);
        let (tx, rx) = mpsc::sync_channel::<Result<String, String>>(1);

        let handle = std::thread::Builder::new()
            .name("audio-linux-mic".into())
            .spawn(move || {
                if let Ok((lib, pa, fn_read, fn_free)) = open_pulse_record(
                    "Pixel Mirror Mic",
                    MIC_RATE,
                    MIC_CHANNELS,
                ) {
                    let _ = tx.send(Ok("PulseAudio Mic (16kHz Mono)".to_string()));
                    let frames = (MIC_RATE / 100) as usize;
                    let mut pcm = vec![0i16; frames * (MIC_CHANNELS as usize)];
                    while r_run.load(Ordering::Relaxed) {
                        let mut err: c_int = 0;
                        let ret = unsafe {
                            fn_read(pa, pcm.as_mut_ptr() as *mut c_void, pcm.len() * 2, &mut err)
                        };
                        if ret >= 0 {
                            on_pcm(&pcm);
                        } else {
                            std::thread::sleep(Duration::from_millis(10));
                        }
                    }
                    unsafe {
                        fn_free(pa);
                    }
                    drop(lib);
                    return;
                }

                match open_alsa_pcm(SND_PCM_STREAM_CAPTURE, MIC_RATE, MIC_CHANNELS) {
                    Ok((lib, pcm_h, _fn_writei, fn_readi, fn_prepare, fn_close)) => {
                        let _ = tx.send(Ok("ALSA Mic (16kHz Mono)".to_string()));
                        let frames = (MIC_RATE / 100) as usize;
                        let mut pcm = vec![0i16; frames * (MIC_CHANNELS as usize)];
                        while r_run.load(Ordering::Relaxed) {
                            let n = unsafe {
                                fn_readi(pcm_h, pcm.as_mut_ptr() as *mut c_void, frames as c_ulong)
                            };
                            if n > 0 {
                                let samples = (n as usize) * (MIC_CHANNELS as usize);
                                on_pcm(&pcm[..samples.min(pcm.len())]);
                            } else if n < 0 {
                                unsafe {
                                    let _ = fn_prepare(pcm_h);
                                }
                            }
                        }
                        unsafe {
                            let _ = fn_close(pcm_h);
                        }
                        drop(lib);
                    }
                    Err(e) => {
                        let _ = tx.send(Err(e));
                    }
                }
            })
            .map_err(|e| format!("Spawn Linux mic thread failed: {e}"))?;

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
                Err("Timed out initializing Linux mic".into())
            }
        }
    }
}

impl Drop for LinuxMicCapture {
    fn drop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
        if let Some(h) = self.thread.take() {
            let _ = h.join();
        }
    }
}

fn open_pulse_stream(
    dir: c_int,
    stream_name: &str,
    rate: u32,
    channels: u8,
) -> Result<(Library, *mut c_void, FnPaSimpleWrite, FnPaSimpleFree), String> {
    unsafe {
        let lib = Library::new("libpulse-simple.so.0").map_err(|e| e.to_string())?;
        let fn_new: FnPaSimpleNew = *lib.get::<FnPaSimpleNew>(b"pa_simple_new\0").map_err(|e| e.to_string())?;
        let fn_write: FnPaSimpleWrite = *lib.get::<FnPaSimpleWrite>(b"pa_simple_write\0").map_err(|e| e.to_string())?;
        let fn_free: FnPaSimpleFree = *lib.get::<FnPaSimpleFree>(b"pa_simple_free\0").map_err(|e| e.to_string())?;

        let app = CString::new("Pixel Mirror").unwrap();
        let sname = CString::new(stream_name).unwrap();
        let spec = PaSampleSpec {
            format: PA_SAMPLE_S16LE,
            rate,
            channels,
        };
        let bytes_20ms = (rate / 50) * (channels as u32) * 2;
        let attr = PaBufferAttr {
            maxlength: u32::MAX,
            tlength: bytes_20ms,
            prebuf: u32::MAX,
            minreq: u32::MAX,
            fragsize: bytes_20ms / 2,
        };
        let mut err: c_int = 0;
        let pa = fn_new(
            ptr::null(),
            app.as_ptr(),
            dir,
            ptr::null(),
            sname.as_ptr(),
            &spec,
            ptr::null(),
            &attr,
            &mut err,
        );
        if pa.is_null() {
            return Err(format!("pa_simple_new failed: {err}"));
        }
        Ok((lib, pa, fn_write, fn_free))
    }
}

fn open_pulse_record(
    stream_name: &str,
    rate: u32,
    channels: u8,
) -> Result<(Library, *mut c_void, FnPaSimpleRead, FnPaSimpleFree), String> {
    unsafe {
        let lib = Library::new("libpulse-simple.so.0").map_err(|e| e.to_string())?;
        let fn_new: FnPaSimpleNew = *lib.get::<FnPaSimpleNew>(b"pa_simple_new\0").map_err(|e| e.to_string())?;
        let fn_read: FnPaSimpleRead = *lib.get::<FnPaSimpleRead>(b"pa_simple_read\0").map_err(|e| e.to_string())?;
        let fn_free: FnPaSimpleFree = *lib.get::<FnPaSimpleFree>(b"pa_simple_free\0").map_err(|e| e.to_string())?;

        let app = CString::new("Pixel Mirror").unwrap();
        let sname = CString::new(stream_name).unwrap();
        let spec = PaSampleSpec {
            format: PA_SAMPLE_S16LE,
            rate,
            channels,
        };
        let bytes_10ms = (rate / 100) * (channels as u32) * 2;
        let attr = PaBufferAttr {
            maxlength: u32::MAX,
            tlength: u32::MAX,
            prebuf: u32::MAX,
            minreq: u32::MAX,
            fragsize: bytes_10ms,
        };
        let mut err: c_int = 0;
        let pa = fn_new(
            ptr::null(),
            app.as_ptr(),
            PA_STREAM_RECORD,
            ptr::null(),
            sname.as_ptr(),
            &spec,
            ptr::null(),
            &attr,
            &mut err,
        );
        if pa.is_null() {
            return Err(format!("pa_simple_new record failed: {err}"));
        }
        Ok((lib, pa, fn_read, fn_free))
    }
}

fn open_alsa_pcm(
    stream_dir: c_int,
    rate: u32,
    channels: u8,
) -> Result<
    (
        Library,
        *mut c_void,
        FnSndPcmWritei,
        FnSndPcmReadi,
        FnSndPcmPrepare,
        FnSndPcmClose,
    ),
    String,
> {
    unsafe {
        let lib = Library::new("libasound.so.2").map_err(|e| format!("libpulse-simple & libasound unavailable: {e}"))?;
        let fn_open: FnSndPcmOpen = *lib.get::<FnSndPcmOpen>(b"snd_pcm_open\0").map_err(|e| e.to_string())?;
        let fn_set: FnSndPcmSetParams = *lib.get::<FnSndPcmSetParams>(b"snd_pcm_set_params\0").map_err(|e| e.to_string())?;
        let fn_writei: FnSndPcmWritei = *lib.get::<FnSndPcmWritei>(b"snd_pcm_writei\0").map_err(|e| e.to_string())?;
        let fn_readi: FnSndPcmReadi = *lib.get::<FnSndPcmReadi>(b"snd_pcm_readi\0").map_err(|e| e.to_string())?;
        let fn_prepare: FnSndPcmPrepare = *lib.get::<FnSndPcmPrepare>(b"snd_pcm_prepare\0").map_err(|e| e.to_string())?;
        let fn_close: FnSndPcmClose = *lib.get::<FnSndPcmClose>(b"snd_pcm_close\0").map_err(|e| e.to_string())?;

        let dev = CString::new("default").unwrap();
        let mut pcm: *mut c_void = ptr::null_mut();
        let rc = fn_open(&mut pcm, dev.as_ptr(), stream_dir, 0);
        if rc < 0 || pcm.is_null() {
            return Err(format!("snd_pcm_open failed: {rc}"));
        }
        let ps = fn_set(
            pcm,
            SND_PCM_FORMAT_S16_LE,
            SND_PCM_ACCESS_RW_INTERLEAVED,
            channels as c_uint,
            rate as c_uint,
            1,
            25_000,
        );
        if ps < 0 {
            let _ = fn_close(pcm);
            return Err(format!("snd_pcm_set_params failed: {ps}"));
        }
        Ok((lib, pcm, fn_writei, fn_readi, fn_prepare, fn_close))
    }
}
