#![allow(non_camel_case_types, non_upper_case_globals)]

use crate::audio::{MIC_CHANNELS, MIC_RATE, PLAYBACK_CHANNELS, PLAYBACK_RATE};
use pixel_core::audio_proto::AudioJitterRing;
use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

type AudioQueueRef = *mut c_void;
type OSStatus = i32;

const K_AUDIO_FORMAT_LINEAR_PCM: u32 = 0x6C70_636D; // 'lpcm'
const K_AUDIO_FORMAT_FLAG_IS_SIGNED_INTEGER: u32 = 1 << 2;
const K_AUDIO_FORMAT_FLAG_IS_PACKED: u32 = 1 << 3;

#[repr(C)]
#[derive(Clone, Copy)]
struct AudioStreamBasicDescription {
    m_sample_rate: f64,
    m_format_id: u32,
    m_format_flags: u32,
    m_bytes_per_packet: u32,
    m_frames_per_packet: u32,
    m_bytes_per_frame: u32,
    m_channels_per_frame: u32,
    m_bits_per_channel: u32,
    m_reserved: u32,
}

#[repr(C)]
struct AudioQueueBuffer {
    m_audio_data_bytes_capacity: u32,
    m_audio_data: *mut c_void,
    m_audio_data_byte_size: u32,
    m_user_data: *mut c_void,
    m_packet_description_capacity: u32,
    m_packet_descriptions: *mut c_void,
    m_packet_description_count: u32,
}

type AudioQueueOutputCallback =
    unsafe extern "C" fn(in_user_data: *mut c_void, in_aq: AudioQueueRef, in_buffer: *mut AudioQueueBuffer);

type AudioQueueInputCallback = unsafe extern "C" fn(
    in_user_data: *mut c_void,
    in_aq: AudioQueueRef,
    in_buffer: *mut AudioQueueBuffer,
    in_start_time: *const c_void,
    in_num_packet_descs: u32,
    in_packet_descs: *const c_void,
);

#[link(name = "AudioToolbox", kind = "framework")]
extern "C" {
    fn AudioQueueNewOutput(
        in_format: *const AudioStreamBasicDescription,
        in_callback_proc: AudioQueueOutputCallback,
        in_user_data: *mut c_void,
        in_callback_run_loop: *const c_void,
        in_callback_run_loop_mode: *const c_void,
        in_flags: u32,
        out_aq: *mut AudioQueueRef,
    ) -> OSStatus;

    fn AudioQueueNewInput(
        in_format: *const AudioStreamBasicDescription,
        in_callback_proc: AudioQueueInputCallback,
        in_user_data: *mut c_void,
        in_callback_run_loop: *const c_void,
        in_callback_run_loop_mode: *const c_void,
        in_flags: u32,
        out_aq: *mut AudioQueueRef,
    ) -> OSStatus;

    fn AudioQueueAllocateBuffer(
        in_aq: AudioQueueRef,
        in_buffer_byte_size: u32,
        out_buffer: *mut *mut AudioQueueBuffer,
    ) -> OSStatus;

    fn AudioQueueEnqueueBuffer(
        in_aq: AudioQueueRef,
        in_buffer: *mut AudioQueueBuffer,
        in_num_packet_descs: u32,
        in_packet_descs: *const c_void,
    ) -> OSStatus;

    fn AudioQueueStart(in_aq: AudioQueueRef, in_start_time: *const c_void) -> OSStatus;
    fn AudioQueueStop(in_aq: AudioQueueRef, in_immediate: u8) -> OSStatus;
    fn AudioQueueDispose(in_aq: AudioQueueRef, in_immediate: u8) -> OSStatus;
}

fn pcm16_asbd(rate: u32, channels: u8) -> AudioStreamBasicDescription {
    let ch = channels as u32;
    let bytes_per_frame = ch * 2;
    AudioStreamBasicDescription {
        m_sample_rate: rate as f64,
        m_format_id: K_AUDIO_FORMAT_LINEAR_PCM,
        m_format_flags: K_AUDIO_FORMAT_FLAG_IS_SIGNED_INTEGER | K_AUDIO_FORMAT_FLAG_IS_PACKED,
        m_bytes_per_packet: bytes_per_frame,
        m_frames_per_packet: 1,
        m_bytes_per_frame: bytes_per_frame,
        m_channels_per_frame: ch,
        m_bits_per_channel: 16,
        m_reserved: 0,
    }
}

struct MacOutputCtx {
    ring: Arc<Mutex<AudioJitterRing>>,
    muted: Arc<AtomicBool>,
    stopped: AtomicBool,
}

unsafe extern "C" fn aq_output_cb(
    in_user_data: *mut c_void,
    in_aq: AudioQueueRef,
    in_buffer: *mut AudioQueueBuffer,
) {
    if in_user_data.is_null() || in_buffer.is_null() {
        return;
    }
    let ctx = &*(in_user_data as *const MacOutputCtx);
    if ctx.stopped.load(Ordering::Acquire) {
        return;
    }
    let buf = &mut *in_buffer;
    let cap_bytes = buf.m_audio_data_bytes_capacity as usize;
    let samples_len = cap_bytes / 2;
    if !buf.m_audio_data.is_null() && samples_len > 0 {
        let slice = std::slice::from_raw_parts_mut(buf.m_audio_data as *mut i16, samples_len);
        if ctx.muted.load(Ordering::Relaxed) {
            slice.fill(0);
        } else if let Ok(mut g) = ctx.ring.lock() {
            g.pull_i16(slice);
        } else {
            slice.fill(0);
        }
        buf.m_audio_data_byte_size = (samples_len * 2) as u32;
    }
    if !ctx.stopped.load(Ordering::Acquire) {
        let _ = AudioQueueEnqueueBuffer(in_aq, in_buffer, 0, ptr::null());
    }
}

pub struct MacAudioOutput {
    queue: AudioQueueRef,
    ctx_ptr: *mut MacOutputCtx,
}

unsafe impl Send for MacAudioOutput {}
unsafe impl Sync for MacAudioOutput {}

impl MacAudioOutput {
    pub fn start(
        ring: Arc<Mutex<AudioJitterRing>>,
        muted: Arc<AtomicBool>,
    ) -> Result<(Self, String), String> {
        let asbd = pcm16_asbd(PLAYBACK_RATE, PLAYBACK_CHANNELS);
        let ctx = Box::new(MacOutputCtx {
            ring,
            muted,
            stopped: AtomicBool::new(false),
        });
        let ctx_ptr = Box::into_raw(ctx);
        let mut queue: AudioQueueRef = ptr::null_mut();

        unsafe {
            let st = AudioQueueNewOutput(
                &asbd,
                aq_output_cb,
                ctx_ptr as *mut c_void,
                ptr::null(),
                ptr::null(),
                0,
                &mut queue,
            );
            if st != 0 || queue.is_null() {
                drop(Box::from_raw(ctx_ptr));
                return Err(format!("AudioQueueNewOutput failed: OSStatus {st}"));
            }

            // 4 x 10ms buffers = 40ms hardware queue at 48kHz stereo
            let buf_bytes = (PLAYBACK_RATE / 100) * (PLAYBACK_CHANNELS as u32) * 2;
            for _ in 0..4 {
                let mut buf: *mut AudioQueueBuffer = ptr::null_mut();
                let ast = AudioQueueAllocateBuffer(queue, buf_bytes, &mut buf);
                if ast != 0 || buf.is_null() {
                    AudioQueueDispose(queue, 1);
                    drop(Box::from_raw(ctx_ptr));
                    return Err(format!("AudioQueueAllocateBuffer failed: OSStatus {ast}"));
                }
                let b = &mut *buf;
                if !b.m_audio_data.is_null() {
                    ptr::write_bytes(b.m_audio_data as *mut u8, 0, buf_bytes as usize);
                }
                b.m_audio_data_byte_size = buf_bytes;
                let est = AudioQueueEnqueueBuffer(queue, buf, 0, ptr::null());
                if est != 0 {
                    AudioQueueDispose(queue, 1);
                    drop(Box::from_raw(ctx_ptr));
                    return Err(format!("AudioQueueEnqueueBuffer failed: OSStatus {est}"));
                }
            }

            let start_st = AudioQueueStart(queue, ptr::null());
            if start_st != 0 {
                AudioQueueDispose(queue, 1);
                drop(Box::from_raw(ctx_ptr));
                return Err(format!("AudioQueueStart failed: OSStatus {start_st}"));
            }
        }

        Ok((
            Self { queue, ctx_ptr },
            "macOS AudioToolbox (48kHz Stereo)".to_string(),
        ))
    }
}

impl Drop for MacAudioOutput {
    fn drop(&mut self) {
        unsafe {
            if !self.ctx_ptr.is_null() {
                (*self.ctx_ptr).stopped.store(true, Ordering::Release);
            }
            if !self.queue.is_null() {
                let _ = AudioQueueStop(self.queue, 1);
                let _ = AudioQueueDispose(self.queue, 1);
                self.queue = ptr::null_mut();
            }
            if !self.ctx_ptr.is_null() {
                drop(Box::from_raw(self.ctx_ptr));
                self.ctx_ptr = ptr::null_mut();
            }
        }
    }
}

struct MacInputCtx {
    tx: std::sync::mpsc::SyncSender<Vec<i16>>,
    stopped: AtomicBool,
}

unsafe extern "C" fn aq_input_cb(
    in_user_data: *mut c_void,
    in_aq: AudioQueueRef,
    in_buffer: *mut AudioQueueBuffer,
    _in_start_time: *const c_void,
    _in_num_packet_descs: u32,
    _in_packet_descs: *const c_void,
) {
    if in_user_data.is_null() || in_buffer.is_null() {
        return;
    }
    let ctx = &*(in_user_data as *const MacInputCtx);
    if ctx.stopped.load(Ordering::Acquire) {
        return;
    }
    let buf = &*in_buffer;
    let byte_len = buf.m_audio_data_byte_size as usize;
    if !buf.m_audio_data.is_null() && byte_len >= 2 {
        let samples = std::slice::from_raw_parts(buf.m_audio_data as *const i16, byte_len / 2);
        let _ = ctx.tx.try_send(samples.to_vec());
    }
    if !ctx.stopped.load(Ordering::Acquire) {
        let _ = AudioQueueEnqueueBuffer(in_aq, in_buffer, 0, ptr::null());
    }
}

pub struct MacMicCapture {
    queue: AudioQueueRef,
    ctx_ptr: *mut MacInputCtx,
}

unsafe impl Send for MacMicCapture {}
unsafe impl Sync for MacMicCapture {}

impl MacMicCapture {
    pub fn start(mut on_pcm: Box<dyn FnMut(&[i16]) + Send>) -> Result<(Self, String), String> {
        let asbd = pcm16_asbd(MIC_RATE, MIC_CHANNELS);
        let (tx, rx) = std::sync::mpsc::sync_channel::<Vec<i16>>(8);
        std::thread::Builder::new()
            .name("mac-mic-uplink".into())
            .spawn(move || {
                while let Ok(buf) = rx.recv() {
                    on_pcm(&buf);
                }
            })
            .map_err(|e| format!("Failed spawning mic uplink thread: {e}"))?;
        let ctx = Box::new(MacInputCtx {
            tx,
            stopped: AtomicBool::new(false),
        });
        let ctx_ptr = Box::into_raw(ctx);
        let mut queue: AudioQueueRef = ptr::null_mut();

        unsafe {
            let st = AudioQueueNewInput(
                &asbd,
                aq_input_cb,
                ctx_ptr as *mut c_void,
                ptr::null(),
                ptr::null(),
                0,
                &mut queue,
            );
            if st != 0 || queue.is_null() {
                drop(Box::from_raw(ctx_ptr));
                return Err(format!("AudioQueueNewInput failed: OSStatus {st}"));
            }

            let buf_bytes = (MIC_RATE / 100) * (MIC_CHANNELS as u32) * 2; // 10ms @ 16kHz mono
            for _ in 0..4 {
                let mut buf: *mut AudioQueueBuffer = ptr::null_mut();
                let ast = AudioQueueAllocateBuffer(queue, buf_bytes, &mut buf);
                if ast != 0 || buf.is_null() {
                    AudioQueueDispose(queue, 1);
                    drop(Box::from_raw(ctx_ptr));
                    return Err(format!("AudioQueueAllocateBuffer input failed: OSStatus {ast}"));
                }
                let est = AudioQueueEnqueueBuffer(queue, buf, 0, ptr::null());
                if est != 0 {
                    AudioQueueDispose(queue, 1);
                    drop(Box::from_raw(ctx_ptr));
                    return Err(format!("AudioQueueEnqueueBuffer input failed: OSStatus {est}"));
                }
            }

            let start_st = AudioQueueStart(queue, ptr::null());
            if start_st != 0 {
                AudioQueueDispose(queue, 1);
                drop(Box::from_raw(ctx_ptr));
                return Err(format!("AudioQueueStart input failed: OSStatus {start_st}"));
            }
        }

        Ok((
            Self { queue, ctx_ptr },
            "macOS AudioToolbox Mic (16kHz Mono)".to_string(),
        ))
    }
}

impl Drop for MacMicCapture {
    fn drop(&mut self) {
        unsafe {
            if !self.ctx_ptr.is_null() {
                (*self.ctx_ptr).stopped.store(true, Ordering::Release);
            }
            if !self.queue.is_null() {
                let _ = AudioQueueStop(self.queue, 1);
                let _ = AudioQueueDispose(self.queue, 1);
                self.queue = ptr::null_mut();
            }
            if !self.ctx_ptr.is_null() {
                drop(Box::from_raw(self.ctx_ptr));
                self.ctx_ptr = ptr::null_mut();
            }
        }
    }
}
