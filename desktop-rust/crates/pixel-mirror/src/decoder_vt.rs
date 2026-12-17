#![allow(non_camel_case_types, non_upper_case_globals)]

use crate::decoder::{copy_plane_tight, split_annexb_nals, DecodedFrame, GpuPreference, PixelFormat};
use pixel_core::VideoCodec;
use std::ffi::{c_void, CStr};
use std::os::raw::{c_char, c_int};
use std::ptr;
use std::sync::Arc;

type CFTypeRef = *const c_void;
type CFAllocatorRef = *const c_void;
type CFStringRef = *const c_void;
type CFDictionaryRef = *const c_void;
type CFArrayRef = *const c_void;
type CFNumberRef = *const c_void;
type CMVideoFormatDescriptionRef = *mut c_void;
type CMBlockBufferRef = *mut c_void;
type CMSampleBufferRef = *mut c_void;
type VTDecompressionSessionRef = *mut c_void;
type CVImageBufferRef = *mut c_void;
type CVPixelBufferRef = *mut c_void;
type OSStatus = i32;

const K_CF_NUMBER_SINT32_TYPE: isize = 3;
const K_CF_NUMBER_SINT64_TYPE: isize = 4;
const K_CM_TIME_FLAGS_VALID: u32 = 1;
const K_CV_PIXEL_FORMAT_420V: i32 = 0x3432_3076; // '420v' NV12 video range
const K_CV_PIXEL_FORMAT_420F: i32 = 0x3432_3066; // '420f' NV12 full range
const K_CV_PIXEL_BUFFER_LOCK_READ_ONLY: u64 = 1;
const K_VT_DECODE_INFO_ASYNCHRONOUS: u32 = 1;

#[repr(C)]
#[derive(Clone, Copy)]
struct CMTime {
    value: i64,
    timescale: i32,
    flags: u32,
    epoch: i64,
}

impl CMTime {
    const INVALID: Self = Self {
        value: 0,
        timescale: 0,
        flags: 0,
        epoch: 0,
    };

    fn pts(idx: i64) -> Self {
        Self {
            value: idx,
            timescale: 1000,
            flags: K_CM_TIME_FLAGS_VALID,
            epoch: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CMSampleTimingInfo {
    duration: CMTime,
    presentation_time_stamp: CMTime,
    decode_time_stamp: CMTime,
}

#[repr(C)]
struct VTDecompressionOutputCallbackRecord {
    decompression_output_callback: Option<
        unsafe extern "C" fn(
            decompression_output_ref_con: *mut c_void,
            source_frame_ref_con: *mut c_void,
            status: OSStatus,
            info_flags: u32,
            image_buffer: CVImageBufferRef,
            presentation_time_stamp: CMTime,
            presentation_duration: CMTime,
        ),
    >,
    decompression_output_ref_con: *mut c_void,
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    static kCFAllocatorNull: CFAllocatorRef;
    static kCFBooleanTrue: CFTypeRef;
    static kCFTypeDictionaryKeyCallBacks: [usize; 6];
    static kCFTypeDictionaryValueCallBacks: [usize; 6];

    fn CFRelease(cf: CFTypeRef);
    fn CFBooleanGetValue(boolean: CFTypeRef) -> u8;
    fn CFNumberCreate(allocator: CFAllocatorRef, the_type: isize, value_ptr: *const c_void) -> CFNumberRef;
    fn CFDictionaryCreate(
        allocator: CFAllocatorRef,
        keys: *const CFTypeRef,
        values: *const CFTypeRef,
        num_values: isize,
        key_callbacks: *const c_void,
        value_callbacks: *const c_void,
    ) -> CFDictionaryRef;
}

#[link(name = "CoreMedia", kind = "framework")]
extern "C" {
    fn CMVideoFormatDescriptionCreateFromH264ParameterSets(
        allocator: CFAllocatorRef,
        parameter_set_count: usize,
        parameter_set_pointers: *const *const u8,
        parameter_set_sizes: *const usize,
        nal_unit_header_length: c_int,
        format_description_out: *mut CMVideoFormatDescriptionRef,
    ) -> OSStatus;

    fn CMVideoFormatDescriptionCreateFromHEVCParameterSets(
        allocator: CFAllocatorRef,
        parameter_set_count: usize,
        parameter_set_pointers: *const *const u8,
        parameter_set_sizes: *const usize,
        nal_unit_header_length: c_int,
        extensions: CFDictionaryRef,
        format_description_out: *mut CMVideoFormatDescriptionRef,
    ) -> OSStatus;

    fn CMBlockBufferCreateWithMemoryBlock(
        structure_allocator: CFAllocatorRef,
        memory_block: *mut c_void,
        block_length: usize,
        block_allocator: CFAllocatorRef,
        custom_block_source: *const c_void,
        offset_to_data: usize,
        data_length: usize,
        flags: u32,
        block_buffer_out: *mut CMBlockBufferRef,
    ) -> OSStatus;

    fn CMSampleBufferCreateReady(
        allocator: CFAllocatorRef,
        data_buffer: CMBlockBufferRef,
        format_description: CMVideoFormatDescriptionRef,
        num_samples: isize,
        num_sample_timing_entries: isize,
        sample_timing_array: *const CMSampleTimingInfo,
        num_sample_size_entries: isize,
        sample_size_array: *const usize,
        sample_buffer_out: *mut CMSampleBufferRef,
    ) -> OSStatus;
}

#[link(name = "CoreVideo", kind = "framework")]
extern "C" {
    static kCVPixelBufferPixelFormatTypeKey: CFStringRef;
    static kCVPixelBufferIOSurfacePropertiesKey: CFStringRef;
    static kCVPixelBufferMetalCompatibilityKey: CFStringRef;

    fn CVPixelBufferRetain(pixel_buffer: CVPixelBufferRef) -> CVPixelBufferRef;
    fn CVPixelBufferRelease(pixel_buffer: CVPixelBufferRef);
    fn CVPixelBufferGetIOSurface(pixel_buffer: CVPixelBufferRef) -> *mut c_void;
    fn CVPixelBufferLockBaseAddress(pixel_buffer: CVPixelBufferRef, lock_flags: u64) -> i32;
    fn CVPixelBufferUnlockBaseAddress(pixel_buffer: CVPixelBufferRef, unlock_flags: u64) -> i32;
    fn CVPixelBufferGetWidth(pixel_buffer: CVPixelBufferRef) -> usize;
    fn CVPixelBufferGetHeight(pixel_buffer: CVPixelBufferRef) -> usize;
    fn CVPixelBufferGetPixelFormatType(pixel_buffer: CVPixelBufferRef) -> u32;
    fn CVPixelBufferGetPlaneCount(pixel_buffer: CVPixelBufferRef) -> usize;
    fn CVPixelBufferGetHeightOfPlane(pixel_buffer: CVPixelBufferRef, plane_index: usize) -> usize;
    fn CVPixelBufferGetBaseAddressOfPlane(pixel_buffer: CVPixelBufferRef, plane_index: usize) -> *mut u8;
    fn CVPixelBufferGetBytesPerRowOfPlane(pixel_buffer: CVPixelBufferRef, plane_index: usize) -> usize;
}

#[link(name = "VideoToolbox", kind = "framework")]
extern "C" {
    static kVTVideoDecoderSpecification_EnableHardwareAcceleratedVideoDecoder: CFStringRef;
    static kVTVideoDecoderSpecification_PreferredDecoderGPURegistryID: CFStringRef;
    static kVTDecompressionPropertyKey_UsingHardwareAcceleratedVideoDecoder: CFStringRef;

    fn VTDecompressionSessionCreate(
        allocator: CFAllocatorRef,
        video_format_description: CMVideoFormatDescriptionRef,
        video_decoder_specification: CFDictionaryRef,
        destination_image_buffer_attributes: CFDictionaryRef,
        output_callback: *const VTDecompressionOutputCallbackRecord,
        decompression_session_out: *mut VTDecompressionSessionRef,
    ) -> OSStatus;

    fn VTDecompressionSessionDecodeFrame(
        session: VTDecompressionSessionRef,
        sample_buffer: CMSampleBufferRef,
        decode_flags: u32,
        source_frame_ref_con: *mut c_void,
        info_flags_out: *mut u32,
    ) -> OSStatus;

    fn VTDecompressionSessionWaitForAsynchronousFrames(session: VTDecompressionSessionRef) -> OSStatus;
    fn VTDecompressionSessionInvalidate(session: VTDecompressionSessionRef);

    fn VTSessionCopyProperty(
        session: VTDecompressionSessionRef,
        property_key: CFStringRef,
        allocator: CFAllocatorRef,
        property_value_out: *mut CFTypeRef,
    ) -> OSStatus;
}

#[link(name = "Metal", kind = "framework")]
extern "C" {
    fn MTLCopyAllDevices() -> CFArrayRef;
}

#[link(name = "objc")]
extern "C" {
    fn sel_registerName(str: *const c_char) -> *const c_void;
    fn objc_msgSend();
}

/// RAII wrapper holding a retained `CVPixelBufferRef` + `IOSurfaceRef` for zero-copy Metal binding.
pub struct ZeroCopySurface {
    pixel_buffer: CVPixelBufferRef,
    iosurface: *mut c_void,
    width: usize,
    height: usize,
    full_range: bool,
}

unsafe impl Send for ZeroCopySurface {}
unsafe impl Sync for ZeroCopySurface {}

impl ZeroCopySurface {
    fn retain_from(
        pixel_buffer: CVPixelBufferRef,
        iosurface: *mut c_void,
        width: usize,
        height: usize,
        full_range: bool,
    ) -> Option<Self> {
        if pixel_buffer.is_null() || iosurface.is_null() || width == 0 || height == 0 {
            return None;
        }
        unsafe {
            let retained = CVPixelBufferRetain(pixel_buffer);
            if retained.is_null() {
                return None;
            }
            Some(Self {
                pixel_buffer: retained,
                iosurface,
                width,
                height,
                full_range,
            })
        }
    }

    pub fn iosurface_ptr(&self) -> *mut c_void {
        self.iosurface
    }

    pub fn width(&self) -> usize {
        self.width
    }

    pub fn height(&self) -> usize {
        self.height
    }

    pub fn full_range(&self) -> bool {
        self.full_range
    }

    /// On-demand CPU readback used only for screenshots / offline probes (never called in GPU render path).
    pub fn readback_nv12(&self, y_plane: &mut Vec<u8>, uv_plane: &mut Vec<u8>) -> bool {
        unsafe { copy_cv_pixel_buffer_nv12(self.pixel_buffer, y_plane, uv_plane) }
    }

    pub fn sample_non_black_luma(&self, max_samples: usize) -> u64 {
        if max_samples == 0 || self.pixel_buffer.is_null() {
            return 0;
        }
        unsafe {
            if CVPixelBufferLockBaseAddress(self.pixel_buffer, K_CV_PIXEL_BUFFER_LOCK_READ_ONLY) != 0 {
                return 0;
            }
            let mut non_black = 0u64;
            let w = CVPixelBufferGetWidth(self.pixel_buffer);
            let h = CVPixelBufferGetHeight(self.pixel_buffer);
            let ptr0 = CVPixelBufferGetBaseAddressOfPlane(self.pixel_buffer, 0);
            let stride0 = CVPixelBufferGetBytesPerRowOfPlane(self.pixel_buffer, 0);
            if !ptr0.is_null() && stride0 >= w && w > 0 && h > 0 {
                let total = w.saturating_mul(h);
                let step = (total / max_samples).max(1);
                let slice = std::slice::from_raw_parts(ptr0, stride0 * h);
                let mut idx = 0usize;
                let mut taken = 0usize;
                while idx < total && taken < max_samples {
                    let row = idx / w;
                    let col = idx % w;
                    if slice[row * stride0 + col] > 20 {
                        non_black += 1;
                    }
                    idx += step;
                    taken += 1;
                }
            }
            CVPixelBufferUnlockBaseAddress(self.pixel_buffer, K_CV_PIXEL_BUFFER_LOCK_READ_ONLY);
            non_black
        }
    }
}

impl Drop for ZeroCopySurface {
    fn drop(&mut self) {
        unsafe {
            if !self.pixel_buffer.is_null() {
                CVPixelBufferRelease(self.pixel_buffer);
                self.pixel_buffer = ptr::null_mut();
            }
        }
    }
}

unsafe fn copy_cv_pixel_buffer_nv12(
    image_buffer: CVPixelBufferRef,
    y_plane: &mut Vec<u8>,
    uv_plane: &mut Vec<u8>,
) -> bool {
    if image_buffer.is_null() {
        return false;
    }
    if CVPixelBufferLockBaseAddress(image_buffer, K_CV_PIXEL_BUFFER_LOCK_READ_ONLY) != 0 {
        return false;
    }
    let plane_count = CVPixelBufferGetPlaneCount(image_buffer);
    let w = CVPixelBufferGetWidth(image_buffer);
    let h = CVPixelBufferGetHeight(image_buffer);
    let mut ok = false;
    if plane_count >= 2 && w > 0 && h > 0 {
        let ptr0 = CVPixelBufferGetBaseAddressOfPlane(image_buffer, 0);
        let stride0 = CVPixelBufferGetBytesPerRowOfPlane(image_buffer, 0);
        if !ptr0.is_null() && stride0 >= w {
            let src0 = std::slice::from_raw_parts(ptr0, stride0 * h);
            copy_plane_tight(src0, stride0, w, h, y_plane);
        }
        let ptr1 = CVPixelBufferGetBaseAddressOfPlane(image_buffer, 1);
        let stride1 = CVPixelBufferGetBytesPerRowOfPlane(image_buffer, 1);
        let cw = (w + 1) / 2;
        let ch = ((h + 1) / 2).min(CVPixelBufferGetHeightOfPlane(image_buffer, 1));
        let row_bytes1 = cw * 2;
        if !ptr1.is_null() && stride1 >= row_bytes1 && ch > 0 {
            let src1 = std::slice::from_raw_parts(ptr1, stride1 * ch);
            copy_plane_tight(src1, stride1, row_bytes1, ch, uv_plane);
            ok = true;
        }
    }
    CVPixelBufferUnlockBaseAddress(image_buffer, K_CV_PIXEL_BUFFER_LOCK_READ_ONLY);
    ok
}

#[derive(Debug, Clone)]
pub struct MetalGpuDevice {
    pub name: String,
    pub registry_id: u64,
    pub is_low_power: bool,
}

pub fn list_metal_devices() -> Vec<MetalGpuDevice> {
    let mut out = Vec::new();
    unsafe {
        let arr = MTLCopyAllDevices();
        if arr.is_null() {
            return out;
        }
        let sel_count = sel_registerName(b"count\0".as_ptr() as *const c_char);
        let sel_obj_at = sel_registerName(b"objectAtIndex:\0".as_ptr() as *const c_char);
        let sel_name = sel_registerName(b"name\0".as_ptr() as *const c_char);
        let sel_utf8 = sel_registerName(b"UTF8String\0".as_ptr() as *const c_char);
        let sel_reg = sel_registerName(b"registryID\0".as_ptr() as *const c_char);
        let sel_low = sel_registerName(b"isLowPower\0".as_ptr() as *const c_char);

        let fn_count: unsafe extern "C" fn(CFTypeRef, *const c_void) -> usize =
            std::mem::transmute(objc_msgSend as *const ());
        let fn_obj_at: unsafe extern "C" fn(CFTypeRef, *const c_void, usize) -> CFTypeRef =
            std::mem::transmute(objc_msgSend as *const ());
        let fn_name: unsafe extern "C" fn(CFTypeRef, *const c_void) -> CFTypeRef =
            std::mem::transmute(objc_msgSend as *const ());
        let fn_utf8: unsafe extern "C" fn(CFTypeRef, *const c_void) -> *const c_char =
            std::mem::transmute(objc_msgSend as *const ());
        let fn_reg: unsafe extern "C" fn(CFTypeRef, *const c_void) -> u64 =
            std::mem::transmute(objc_msgSend as *const ());
        let fn_low: unsafe extern "C" fn(CFTypeRef, *const c_void) -> u8 =
            std::mem::transmute(objc_msgSend as *const ());

        let count = fn_count(arr, sel_count);
        for i in 0..count {
            let dev = fn_obj_at(arr, sel_obj_at, i);
            if dev.is_null() {
                continue;
            }
            let ns_name = fn_name(dev, sel_name);
            let name = if !ns_name.is_null() {
                let cptr = fn_utf8(ns_name, sel_utf8);
                if !cptr.is_null() {
                    CStr::from_ptr(cptr).to_string_lossy().to_string()
                } else {
                    "Metal GPU".to_string()
                }
            } else {
                "Metal GPU".to_string()
            };
            let registry_id = fn_reg(dev, sel_reg);
            let is_low_power = fn_low(dev, sel_low) != 0;
            out.push(MetalGpuDevice {
                name,
                registry_id,
                is_low_power,
            });
        }
        CFRelease(arr);
    }
    out
}

struct VtSlot {
    frame: *mut DecodedFrame,
    got_frame: bool,
    status: OSStatus,
}

unsafe extern "C" fn vt_output_callback(
    _decompression_output_ref_con: *mut c_void,
    source_frame_ref_con: *mut c_void,
    status: OSStatus,
    _info_flags: u32,
    image_buffer: CVImageBufferRef,
    _presentation_time_stamp: CMTime,
    _presentation_duration: CMTime,
) {
    if source_frame_ref_con.is_null() {
        return;
    }
    let slot = &mut *(source_frame_ref_con as *mut VtSlot);
    slot.status = status;
    if status != 0 || image_buffer.is_null() {
        return;
    }

    let plane_count = CVPixelBufferGetPlaneCount(image_buffer);
    let w = CVPixelBufferGetWidth(image_buffer);
    let h = CVPixelBufferGetHeight(image_buffer);
    if plane_count < 2 || w == 0 || h == 0 {
        return;
    }

    let full_range = CVPixelBufferGetPixelFormatType(image_buffer) == (K_CV_PIXEL_FORMAT_420F as u32);
    let frame = &mut *slot.frame;
    frame.width = w;
    frame.height = h;
    frame.format = PixelFormat::Nv12;
    frame.full_range = full_range;
    frame.v_plane.clear();

    let iosurface = CVPixelBufferGetIOSurface(image_buffer);
    if let Some(surface) = ZeroCopySurface::retain_from(image_buffer, iosurface, w, h, full_range) {
        // Hot path: wrap IOSurface cleanly without locking/copying planes on CPU.
        frame.y_plane.clear();
        frame.uv_plane.clear();
        frame.hw_surface = Some(Arc::new(surface));
        slot.got_frame = true;
        return;
    }

    // Fallback when IOSurface is unavailable
    frame.hw_surface = None;
    if copy_cv_pixel_buffer_nv12(image_buffer, &mut frame.y_plane, &mut frame.uv_plane) {
        slot.got_frame = true;
    } else {
        slot.status = -1;
    }
}

pub struct VideoToolboxDecoder {
    pref: GpuPreference,
    preferred_gpu: Option<MetalGpuDevice>,
    active_codec: VideoCodec,
    session: VTDecompressionSessionRef,
    format_desc: CMVideoFormatDescriptionRef,
    active_vps: Vec<u8>,
    active_sps: Vec<u8>,
    active_pps: Vec<u8>,
    pending_vps: Vec<u8>,
    pending_sps: Vec<u8>,
    pending_pps: Vec<u8>,
    avcc_scratch: Vec<u8>,
    frame_pts: i64,
    verified_hw: bool,
    using_hw: bool,
    awaiting_idr: bool,
    needs_idr_flag: bool,
}

unsafe impl Send for VideoToolboxDecoder {}

impl VideoToolboxDecoder {
    pub fn new(pref: GpuPreference) -> Result<Self, String> {
        let devs = list_metal_devices();
        let preferred_gpu = match pref {
            GpuPreference::Discrete => devs.iter().find(|d| !d.is_low_power).or_else(|| devs.first()).cloned(),
            GpuPreference::Integrated => devs.iter().find(|d| d.is_low_power).or_else(|| devs.first()).cloned(),
            GpuPreference::Auto => devs.iter().find(|d| !d.is_low_power).or_else(|| devs.first()).cloned(),
            GpuPreference::CpuOnly => None,
        };
        Ok(Self {
            pref,
            preferred_gpu,
            active_codec: VideoCodec::H264,
            session: ptr::null_mut(),
            format_desc: ptr::null_mut(),
            active_vps: Vec::new(),
            active_sps: Vec::new(),
            active_pps: Vec::new(),
            pending_vps: Vec::new(),
            pending_sps: Vec::new(),
            pending_pps: Vec::new(),
            avcc_scratch: Vec::with_capacity(256 * 1024),
            frame_pts: 1,
            verified_hw: false,
            using_hw: true,
            awaiting_idr: true,
            needs_idr_flag: false,
        })
    }

    pub fn take_needs_idr(&mut self) -> bool {
        std::mem::take(&mut self.needs_idr_flag)
    }

    pub fn seed_sps_pps(&mut self, sps: &[u8], pps: &[u8]) {
        if !sps.is_empty() && !pps.is_empty() {
            self.pending_sps = sps.to_vec();
            self.pending_pps = pps.to_vec();
            self.awaiting_idr = true;
            self.needs_idr_flag = true;
        }
    }

    pub fn did_verify_hw(&self) -> bool {
        self.verified_hw
    }

    pub fn is_hardware_accelerated(&self) -> bool {
        self.using_hw
    }

    pub fn backend_label(&self) -> String {
        let gpu_tag = match &self.preferred_gpu {
            Some(g) if self.pref == GpuPreference::Integrated => format!("iGPU: {}", g.name),
            Some(g) => format!("{}: {}", if g.is_low_power { "iGPU" } else { "dGPU" }, g.name),
            None => "Default".to_string(),
        };
        let hw_mode = if self.using_hw { "HW" } else { "SW" };
        let codec_tag = match self.active_codec {
            VideoCodec::H264 => "H.264",
            VideoCodec::Hevc => "HEVC",
            VideoCodec::Av1 => "AV1",
        };
        format!("VideoToolbox {hw_mode} ({codec_tag} • {gpu_tag} • IOSurface NV12)")
    }

    fn destroy_session(&mut self) {
        unsafe {
            if !self.session.is_null() {
                VTDecompressionSessionInvalidate(self.session);
                CFRelease(self.session as CFTypeRef);
                self.session = ptr::null_mut();
            }
            if !self.format_desc.is_null() {
                CFRelease(self.format_desc as CFTypeRef);
                self.format_desc = ptr::null_mut();
            }
        }
    }

    fn reset_param_sets(&mut self) {
        self.destroy_session();
        self.active_vps.clear();
        self.active_sps.clear();
        self.active_pps.clear();
        self.pending_vps.clear();
        self.pending_sps.clear();
        self.pending_pps.clear();
        self.awaiting_idr = true;
        self.needs_idr_flag = true;
    }

    fn recreate_session(&mut self) -> Result<(), String> {
        self.destroy_session();

        unsafe {
            let mut fmt_desc: CMVideoFormatDescriptionRef = ptr::null_mut();
            match self.active_codec {
                VideoCodec::H264 => {
                    if self.pending_sps.is_empty() || self.pending_pps.is_empty() {
                        return Err("Missing SPS/PPS for VideoToolbox H.264".to_string());
                    }
                    let ptrs = [self.pending_sps.as_ptr(), self.pending_pps.as_ptr()];
                    let sizes = [self.pending_sps.len(), self.pending_pps.len()];
                    let st = CMVideoFormatDescriptionCreateFromH264ParameterSets(
                        ptr::null(),
                        2,
                        ptrs.as_ptr(),
                        sizes.as_ptr(),
                        4,
                        &mut fmt_desc,
                    );
                    if st != 0 || fmt_desc.is_null() {
                        return Err(format!(
                            "CMVideoFormatDescriptionCreateFromH264ParameterSets failed: OSStatus {st}"
                        ));
                    }
                }
                VideoCodec::Hevc => {
                    if self.pending_vps.is_empty()
                        || self.pending_sps.is_empty()
                        || self.pending_pps.is_empty()
                    {
                        return Err("Missing VPS/SPS/PPS for VideoToolbox HEVC".to_string());
                    }
                    let ptrs = [
                        self.pending_vps.as_ptr(),
                        self.pending_sps.as_ptr(),
                        self.pending_pps.as_ptr(),
                    ];
                    let sizes = [
                        self.pending_vps.len(),
                        self.pending_sps.len(),
                        self.pending_pps.len(),
                    ];
                    let st = CMVideoFormatDescriptionCreateFromHEVCParameterSets(
                        ptr::null(),
                        3,
                        ptrs.as_ptr(),
                        sizes.as_ptr(),
                        4,
                        ptr::null(),
                        &mut fmt_desc,
                    );
                    if st != 0 || fmt_desc.is_null() {
                        return Err(format!(
                            "CMVideoFormatDescriptionCreateFromHEVCParameterSets failed: OSStatus {st}"
                        ));
                    }
                }
                VideoCodec::Av1 => {
                    return Err("VideoToolbox does not decode raw OBU AV1 streams directly".to_string());
                }
            }

            let mut spec_keys: Vec<CFTypeRef> = Vec::with_capacity(2);
            let mut spec_vals: Vec<CFTypeRef> = Vec::with_capacity(2);
            let mut reg_num: CFNumberRef = ptr::null();

            spec_keys.push(kVTVideoDecoderSpecification_EnableHardwareAcceleratedVideoDecoder);
            spec_vals.push(kCFBooleanTrue);

            if matches!(self.pref, GpuPreference::Discrete | GpuPreference::Integrated) {
                if let Some(gpu) = &self.preferred_gpu {
                    let reg_val = gpu.registry_id as i64;
                    reg_num = CFNumberCreate(
                        ptr::null(),
                        K_CF_NUMBER_SINT64_TYPE,
                        &reg_val as *const i64 as *const c_void,
                    );
                    if !reg_num.is_null() {
                        spec_keys.push(kVTVideoDecoderSpecification_PreferredDecoderGPURegistryID);
                        spec_vals.push(reg_num);
                    }
                }
            }

            let spec_dict = CFDictionaryCreate(
                ptr::null(),
                spec_keys.as_ptr(),
                spec_vals.as_ptr(),
                spec_keys.len() as isize,
                kCFTypeDictionaryKeyCallBacks.as_ptr() as *const c_void,
                kCFTypeDictionaryValueCallBacks.as_ptr() as *const c_void,
            );

            // Destination image attributes: NV12 ('420v') + IOSurface + Metal compatibility
            let fmt_val: i32 = K_CV_PIXEL_FORMAT_420V;
            let fmt_num = CFNumberCreate(
                ptr::null(),
                K_CF_NUMBER_SINT32_TYPE,
                &fmt_val as *const i32 as *const c_void,
            );
            let empty_dict = CFDictionaryCreate(
                ptr::null(),
                ptr::null(),
                ptr::null(),
                0,
                kCFTypeDictionaryKeyCallBacks.as_ptr() as *const c_void,
                kCFTypeDictionaryValueCallBacks.as_ptr() as *const c_void,
            );

            let dst_keys = [
                kCVPixelBufferPixelFormatTypeKey as CFTypeRef,
                kCVPixelBufferMetalCompatibilityKey as CFTypeRef,
                kCVPixelBufferIOSurfacePropertiesKey as CFTypeRef,
            ];
            let dst_vals = [fmt_num, kCFBooleanTrue, empty_dict];
            let dst_dict = CFDictionaryCreate(
                ptr::null(),
                dst_keys.as_ptr(),
                dst_vals.as_ptr(),
                3,
                kCFTypeDictionaryKeyCallBacks.as_ptr() as *const c_void,
                kCFTypeDictionaryValueCallBacks.as_ptr() as *const c_void,
            );

            let cb_rec = VTDecompressionOutputCallbackRecord {
                decompression_output_callback: Some(vt_output_callback),
                decompression_output_ref_con: ptr::null_mut(),
            };

            let mut session: VTDecompressionSessionRef = ptr::null_mut();
            let sst = VTDecompressionSessionCreate(
                ptr::null(),
                fmt_desc,
                spec_dict,
                dst_dict,
                &cb_rec,
                &mut session,
            );

            if !dst_dict.is_null() {
                CFRelease(dst_dict);
            }
            if !empty_dict.is_null() {
                CFRelease(empty_dict);
            }
            if !fmt_num.is_null() {
                CFRelease(fmt_num);
            }
            if !spec_dict.is_null() {
                CFRelease(spec_dict);
            }
            if !reg_num.is_null() {
                CFRelease(reg_num);
            }

            if sst != 0 || session.is_null() {
                CFRelease(fmt_desc as CFTypeRef);
                return Err(format!("VTDecompressionSessionCreate failed: OSStatus {sst}"));
            }

            let mut hw_prop: CFTypeRef = ptr::null();
            if VTSessionCopyProperty(
                session,
                kVTDecompressionPropertyKey_UsingHardwareAcceleratedVideoDecoder,
                ptr::null(),
                &mut hw_prop,
            ) == 0
                && !hw_prop.is_null()
            {
                self.using_hw = CFBooleanGetValue(hw_prop) != 0;
                CFRelease(hw_prop);
            } else {
                self.using_hw = true;
            }
            self.verified_hw = true;

            self.format_desc = fmt_desc;
            self.session = session;
            self.active_vps = self.pending_vps.clone();
            self.active_sps = self.pending_sps.clone();
            self.active_pps = self.pending_pps.clone();
            self.awaiting_idr = true;
            Ok(())
        }
    }

    #[allow(dead_code)]
    pub fn decode_annexb(&mut self, annexb: &[u8], out: &mut DecodedFrame) -> Result<bool, String> {
        self.decode_frame(annexb, VideoCodec::H264, out)
    }

    pub fn decode_frame(
        &mut self,
        annexb: &[u8],
        codec: VideoCodec,
        out: &mut DecodedFrame,
    ) -> Result<bool, String> {
        if codec == VideoCodec::Av1 {
            return Err("VideoToolbox AV1 hardware decode requires container framing; select HEVC or H.264".to_string());
        }
        if codec != self.active_codec {
            self.active_codec = codec;
            self.reset_param_sets();
        }

        let nals = split_annexb_nals(annexb);
        if nals.is_empty() {
            return Ok(false);
        }

        self.avcc_scratch.clear();
        let mut params_changed = false;
        let mut contains_idr = false;

        match codec {
            VideoCodec::H264 => {
                for nal in nals {
                    if nal.is_empty() {
                        continue;
                    }
                    let nal_type = nal[0] & 0x1F;
                    match nal_type {
                        7 => {
                            if self.pending_sps.as_slice() != nal {
                                self.pending_sps.clear();
                                self.pending_sps.extend_from_slice(nal);
                                params_changed = true;
                            }
                        }
                        8 => {
                            if self.pending_pps.as_slice() != nal {
                                self.pending_pps.clear();
                                self.pending_pps.extend_from_slice(nal);
                                params_changed = true;
                            }
                        }
                        _ => {
                            if nal_type == 5 {
                                contains_idr = true;
                            }
                            let len_be = (nal.len() as u32).to_be_bytes();
                            self.avcc_scratch.extend_from_slice(&len_be);
                            self.avcc_scratch.extend_from_slice(nal);
                        }
                    }
                }
            }
            VideoCodec::Hevc => {
                for nal in nals {
                    if nal.len() < 2 {
                        continue;
                    }
                    let nal_type = (nal[0] >> 1) & 0x3F;
                    match nal_type {
                        32 => {
                            if self.pending_vps.as_slice() != nal {
                                self.pending_vps.clear();
                                self.pending_vps.extend_from_slice(nal);
                                params_changed = true;
                            }
                        }
                        33 => {
                            if self.pending_sps.as_slice() != nal {
                                self.pending_sps.clear();
                                self.pending_sps.extend_from_slice(nal);
                                params_changed = true;
                            }
                        }
                        34 => {
                            if self.pending_pps.as_slice() != nal {
                                self.pending_pps.clear();
                                self.pending_pps.extend_from_slice(nal);
                                params_changed = true;
                            }
                        }
                        _ => {
                            if (16..=21).contains(&nal_type) {
                                contains_idr = true;
                            }
                            let len_be = (nal.len() as u32).to_be_bytes();
                            self.avcc_scratch.extend_from_slice(&len_be);
                            self.avcc_scratch.extend_from_slice(nal);
                        }
                    }
                }
            }
            VideoCodec::Av1 => unreachable!(),
        }

        let have_params = match codec {
            VideoCodec::H264 => !self.pending_sps.is_empty() && !self.pending_pps.is_empty(),
            VideoCodec::Hevc => {
                !self.pending_vps.is_empty()
                    && !self.pending_sps.is_empty()
                    && !self.pending_pps.is_empty()
            }
            VideoCodec::Av1 => false,
        };
        let params_differ = self.pending_vps != self.active_vps
            || self.pending_sps != self.active_sps
            || self.pending_pps != self.active_pps;
        let need_session = self.session.is_null() || (params_changed && params_differ);
        if need_session && have_params {
            self.recreate_session()?;
        }

        if self.avcc_scratch.is_empty() || self.session.is_null() || self.format_desc.is_null() {
            return Ok(false);
        }

        if self.awaiting_idr {
            if !contains_idr {
                self.needs_idr_flag = true;
                return Ok(false);
            }
            self.awaiting_idr = false;
        }

        unsafe {
            let mut bbuf: CMBlockBufferRef = ptr::null_mut();
            let bst = CMBlockBufferCreateWithMemoryBlock(
                ptr::null(),
                self.avcc_scratch.as_mut_ptr() as *mut c_void,
                self.avcc_scratch.len(),
                kCFAllocatorNull,
                ptr::null(),
                0,
                self.avcc_scratch.len(),
                0,
                &mut bbuf,
            );
            if bst != 0 || bbuf.is_null() {
                return Err(format!("CMBlockBufferCreateWithMemoryBlock failed: OSStatus {bst}"));
            }

            let timing = CMSampleTimingInfo {
                duration: CMTime::INVALID,
                presentation_time_stamp: CMTime::pts(self.frame_pts),
                decode_time_stamp: CMTime::INVALID,
            };
            self.frame_pts += 1;
            let sample_size = self.avcc_scratch.len();
            let mut sbuf: CMSampleBufferRef = ptr::null_mut();
            let sst = CMSampleBufferCreateReady(
                ptr::null(),
                bbuf,
                self.format_desc,
                1,
                1,
                &timing,
                1,
                &sample_size,
                &mut sbuf,
            );
            if sst != 0 || sbuf.is_null() {
                CFRelease(bbuf as CFTypeRef);
                return Err(format!("CMSampleBufferCreateReady failed: OSStatus {sst}"));
            }

            let mut slot = VtSlot {
                frame: out as *mut DecodedFrame,
                got_frame: false,
                status: 0,
            };
            let mut info_flags: u32 = 0;
            let dst = VTDecompressionSessionDecodeFrame(
                self.session,
                sbuf,
                0,
                &mut slot as *mut VtSlot as *mut c_void,
                &mut info_flags,
            );
            if dst == 0 && (info_flags & K_VT_DECODE_INFO_ASYNCHRONOUS) != 0 {
                VTDecompressionSessionWaitForAsynchronousFrames(self.session);
            }

            CFRelease(sbuf as CFTypeRef);
            CFRelease(bbuf as CFTypeRef);

            if dst != 0 {
                return Err(format!("VTDecompressionSessionDecodeFrame failed: OSStatus {dst}"));
            }
            if slot.status != 0 {
                return Err(format!("VT output callback failed: OSStatus {}", slot.status));
            }
            Ok(slot.got_frame)
        }
    }
}

impl Drop for VideoToolboxDecoder {
    fn drop(&mut self) {
        self.destroy_session();
    }
}
