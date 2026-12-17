#![allow(non_camel_case_types)]

use crate::decoder::{copy_plane_tight, video_codec_label, DecodedFrame, GpuPreference, PixelFormat};
use libloading::{Library, Symbol};
use pixel_core::VideoCodec;
use std::ffi::{c_void, CStr, CString};
use std::fs;
use std::os::raw::{c_char, c_int, c_uint, c_ulong};
use std::ptr;

#[derive(Debug, Clone)]
struct DrmRenderNode {
    node_name: String,
    vendor_id: u32,
}

fn scan_drm_render_nodes() -> Vec<DrmRenderNode> {
    let mut nodes = Vec::new();
    let Ok(entries) = fs::read_dir("/sys/class/drm") else {
        return nodes;
    };
    for ent in entries.flatten() {
        let fname = ent.file_name().to_string_lossy().to_string();
        if !fname.starts_with("renderD") {
            continue;
        }
        let vpath = ent.path().join("device/vendor");
        if let Ok(raw) = fs::read_to_string(vpath) {
            let clean = raw.trim().trim_start_matches("0x");
            if let Ok(vendor_id) = u32::from_str_radix(clean, 16) {
                nodes.push(DrmRenderNode {
                    node_name: fname,
                    vendor_id,
                });
            }
        }
    }
    nodes.sort_by(|a, b| a.node_name.cmp(&b.node_name));
    nodes
}

#[repr(C)]
struct GstMeta {
    flags: c_uint,
    info: *const c_void,
}

#[repr(C)]
struct GstVideoMeta {
    meta: GstMeta,
    buffer: *mut c_void,
    flags: c_int,
    format: c_int,
    id: c_uint,
    width: c_uint,
    height: c_uint,
    n_planes: c_uint,
    offset: [usize; 4],
    stride: [c_int; 4],
}

#[repr(C)]
struct GstMapInfo {
    memory: *mut c_void,
    flags: c_int,
    data: *mut u8,
    size: usize,
    maxsize: usize,
    user_data: [*mut c_void; 4],
    _gst_reserved: [*mut c_void; 4],
}

const GST_MAP_READ: c_int = 1;
const GST_STATE_NULL: c_int = 1;
const GST_STATE_PLAYING: c_int = 4;

type FnGstInit = unsafe extern "C" fn(*mut c_int, *mut *mut *mut c_char);
type FnGstParseLaunch = unsafe extern "C" fn(*const c_char, *mut *mut c_void) -> *mut c_void;
type FnGstBinGetByName = unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void;
type FnGstElementFactoryFind = unsafe extern "C" fn(*const c_char) -> *mut c_void;
type FnGstElementSetState = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
type FnGstObjectUnref = unsafe extern "C" fn(*mut c_void);
type FnGstBufferNewWrapped = unsafe extern "C" fn(*mut c_void, usize) -> *mut c_void;
type FnGstBufferMap = unsafe extern "C" fn(*mut c_void, *mut GstMapInfo, c_int) -> c_int;
type FnGstBufferUnmap = unsafe extern "C" fn(*mut c_void, *mut GstMapInfo);
type FnGstBufferUnref = unsafe extern "C" fn(*mut c_void);
type FnGstSampleGetBuffer = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type FnGstSampleGetCaps = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type FnGstSampleUnref = unsafe extern "C" fn(*mut c_void);
type FnGstCapsGetStructure = unsafe extern "C" fn(*mut c_void, c_uint) -> *mut c_void;
type FnGstStructureGetInt = unsafe extern "C" fn(*mut c_void, *const c_char, *mut c_int) -> c_int;
type FnGstAppSrcPushBuffer = unsafe extern "C" fn(*mut c_void, *mut c_void) -> c_int;
type FnGstAppSinkTryPullSample = unsafe extern "C" fn(*mut c_void, u64) -> *mut c_void;
type FnGstBufferGetMeta = unsafe extern "C" fn(*mut c_void, usize) -> *const GstVideoMeta;
type FnGstVideoMetaApiGetType = unsafe extern "C" fn() -> usize;
type FnGMalloc = unsafe extern "C" fn(c_ulong) -> *mut c_void;

pub struct LinuxHwDecoder {
    _gst_lib: Library,
    _gst_app_lib: Library,
    _gst_video_lib: Option<Library>,
    pref: GpuPreference,
    nodes: Vec<DrmRenderNode>,
    active_codec: VideoCodec,
    pipeline: *mut c_void,
    appsrc: *mut c_void,
    appsink: *mut c_void,
    label: String,
    fn_parse: FnGstParseLaunch,
    fn_bin_get: FnGstBinGetByName,
    fn_factory_find: FnGstElementFactoryFind,
    fn_set_state: FnGstElementSetState,
    fn_obj_unref: FnGstObjectUnref,
    fn_g_malloc: FnGMalloc,
    fn_buf_new_wrapped: FnGstBufferNewWrapped,
    fn_push_buffer: FnGstAppSrcPushBuffer,
    fn_try_pull_sample: FnGstAppSinkTryPullSample,
    fn_sample_get_buffer: FnGstSampleGetBuffer,
    fn_sample_get_caps: FnGstSampleGetCaps,
    fn_sample_unref: FnGstSampleUnref,
    fn_caps_get_structure: FnGstCapsGetStructure,
    fn_struct_get_int: FnGstStructureGetInt,
    fn_buf_map: FnGstBufferMap,
    fn_buf_unmap: FnGstBufferUnmap,
    fn_buf_get_meta: Option<FnGstBufferGetMeta>,
    video_meta_api: usize,
}

unsafe impl Send for LinuxHwDecoder {}

fn build_codec_candidates(
    pref: GpuPreference,
    nodes: &[DrmRenderNode],
    codec: VideoCodec,
) -> Vec<(String, String)> {
    let mut candidates = Vec::new();
    let discrete_va = nodes.iter().find(|n| n.vendor_id == 0x1002 || n.vendor_id == 0x10de);
    let integrated_va = nodes.iter().find(|n| n.vendor_id == 0x8086);

    let (va_sfx, nv_base, va_legacy, vk_base, v4l2_base, sw_fallbacks): (
        &str,
        &str,
        &str,
        &str,
        &str,
        &[&str],
    ) = match codec {
        VideoCodec::H264 => ("h264dec", "nvh264dec", "vaapih264dec", "vulkanh264dec", "v4l2h264dec", &[]),
        VideoCodec::Hevc => ("h265dec", "nvh265dec", "vaapih265dec", "vulkanh265dec", "v4l2h265dec", &["avdec_h265"]),
        VideoCodec::Av1 => ("av1dec", "nvav1dec", "vaapiav1dec", "vulkanav1dec", "v4l2av1dec", &["dav1ddec", "av1dec"]),
    };

    let add_va_node = |list: &mut Vec<(String, String)>, node: &DrmRenderNode, tag: &str| {
        if node.node_name == "renderD128" {
            list.push((format!("va{va_sfx}"), format!("VA-API ({tag})")));
        } else {
            list.push((
                format!("va{}{va_sfx}", node.node_name),
                format!("VA-API {} ({tag})", node.node_name),
            ));
        }
    };

    match pref {
        GpuPreference::Discrete => {
            candidates.push((nv_base.into(), "NVDEC dGPU".into()));
            if codec == VideoCodec::H264 {
                candidates.push(("nvh264sldec".into(), "NVDEC Stateless dGPU".into()));
            }
            if let Some(dn) = discrete_va {
                add_va_node(&mut candidates, dn, "dGPU");
            }
            candidates.push((vk_base.into(), "Vulkan Video dGPU".into()));
            candidates.push((format!("va{va_sfx}"), "VA-API".into()));
            candidates.push((va_legacy.into(), "VAAPI Legacy".into()));
        }
        GpuPreference::Integrated => {
            if let Some(ig) = integrated_va {
                add_va_node(&mut candidates, ig, "iGPU Intel");
            }
            candidates.push((format!("va{va_sfx}"), "VA-API iGPU".into()));
            candidates.push((va_legacy.into(), "VAAPI iGPU".into()));
            candidates.push((v4l2_base.into(), "V4L2 HW".into()));
            candidates.push((vk_base.into(), "Vulkan Video".into()));
            candidates.push((nv_base.into(), "NVDEC".into()));
        }
        _ => {
            candidates.push((format!("va{va_sfx}"), "VA-API HW".into()));
            candidates.push((nv_base.into(), "NVDEC dGPU".into()));
            candidates.push((va_legacy.into(), "VAAPI HW".into()));
            candidates.push((vk_base.into(), "Vulkan Video".into()));
            candidates.push((v4l2_base.into(), "V4L2 HW".into()));
        }
    }
    for sw in sw_fallbacks {
        candidates.push(((*sw).to_string(), "GStreamer SW".into()));
    }
    candidates
}

impl LinuxHwDecoder {
    pub fn try_new(pref: GpuPreference) -> Result<Self, String> {
        let nodes = scan_drm_render_nodes();

        unsafe {
            let gst_lib = Library::new("libgstreamer-1.0.so.0")
                .map_err(|e| format!("libgstreamer-1.0.so.0 unavailable: {e}"))?;
            let gst_app_lib = Library::new("libgstapp-1.0.so.0")
                .map_err(|e| format!("libgstapp-1.0.so.0 unavailable: {e}"))?;
            let gst_video_lib = Library::new("libgstvideo-1.0.so.0").ok();
            let fn_buf_get_meta: Option<FnGstBufferGetMeta> = gst_lib
                .get::<FnGstBufferGetMeta>(b"gst_buffer_get_meta\0")
                .ok()
                .map(|sym| *sym);

            let fn_init: Symbol<FnGstInit> = gst_lib.get(b"gst_init\0").map_err(|e| e.to_string())?;
            let fn_parse: FnGstParseLaunch = *gst_lib
                .get::<FnGstParseLaunch>(b"gst_parse_launch\0")
                .map_err(|e| e.to_string())?;
            let fn_bin_get: FnGstBinGetByName = *gst_lib
                .get::<FnGstBinGetByName>(b"gst_bin_get_by_name\0")
                .map_err(|e| e.to_string())?;
            let fn_factory_find: FnGstElementFactoryFind = *gst_lib
                .get::<FnGstElementFactoryFind>(b"gst_element_factory_find\0")
                .map_err(|e| e.to_string())?;
            let fn_set_state: FnGstElementSetState = *gst_lib
                .get::<FnGstElementSetState>(b"gst_element_set_state\0")
                .map_err(|e| e.to_string())?;
            let fn_obj_unref: FnGstObjectUnref = *gst_lib
                .get::<FnGstObjectUnref>(b"gst_object_unref\0")
                .map_err(|e| e.to_string())?;
            let fn_g_malloc: FnGMalloc = *gst_lib.get::<FnGMalloc>(b"g_malloc\0").map_err(|e| e.to_string())?;
            let fn_buf_new_wrapped: FnGstBufferNewWrapped = *gst_lib
                .get::<FnGstBufferNewWrapped>(b"gst_buffer_new_wrapped\0")
                .map_err(|e| e.to_string())?;
            let fn_buf_map: FnGstBufferMap =
                *gst_lib.get::<FnGstBufferMap>(b"gst_buffer_map\0").map_err(|e| e.to_string())?;
            let fn_buf_unmap: FnGstBufferUnmap =
                *gst_lib.get::<FnGstBufferUnmap>(b"gst_buffer_unmap\0").map_err(|e| e.to_string())?;
            let fn_sample_get_buffer: FnGstSampleGetBuffer = *gst_lib
                .get::<FnGstSampleGetBuffer>(b"gst_sample_get_buffer\0")
                .map_err(|e| e.to_string())?;
            let fn_sample_get_caps: FnGstSampleGetCaps = *gst_lib
                .get::<FnGstSampleGetCaps>(b"gst_sample_get_caps\0")
                .map_err(|e| e.to_string())?;
            let fn_sample_unref: FnGstSampleUnref = *gst_lib
                .get::<FnGstSampleUnref>(b"gst_mini_object_unref\0")
                .map_err(|e| e.to_string())?;
            let fn_caps_get_structure: FnGstCapsGetStructure = *gst_lib
                .get::<FnGstCapsGetStructure>(b"gst_caps_get_structure\0")
                .map_err(|e| e.to_string())?;
            let fn_struct_get_int: FnGstStructureGetInt = *gst_lib
                .get::<FnGstStructureGetInt>(b"gst_structure_get_int\0")
                .map_err(|e| e.to_string())?;
            let fn_push_buffer: FnGstAppSrcPushBuffer = *gst_app_lib
                .get::<FnGstAppSrcPushBuffer>(b"gst_app_src_push_buffer\0")
                .map_err(|e| e.to_string())?;
            let fn_try_pull_sample: FnGstAppSinkTryPullSample = *gst_app_lib
                .get::<FnGstAppSinkTryPullSample>(b"gst_app_sink_try_pull_sample\0")
                .map_err(|e| e.to_string())?;

            let _unused: Option<Symbol<FnGstBufferUnref>> = gst_lib.get(b"gst_mini_object_unref\0").ok();
            fn_init(ptr::null_mut(), ptr::null_mut());
            let video_meta_api: usize = gst_video_lib
                .as_ref()
                .and_then(|lib| lib.get::<FnGstVideoMetaApiGetType>(b"gst_video_meta_api_get_type\0").ok())
                .map(|sym| (*sym)())
                .unwrap_or(0);

            let (pipeline, appsrc, appsink, label) = Self::open_pipeline_for_codec(
                pref,
                &nodes,
                VideoCodec::H264,
                fn_factory_find,
                fn_parse,
                fn_bin_get,
                fn_obj_unref,
                fn_set_state,
            )?;

            Ok(Self {
                _gst_lib: gst_lib,
                _gst_app_lib: gst_app_lib,
                _gst_video_lib: gst_video_lib,
                pref,
                nodes,
                active_codec: VideoCodec::H264,
                pipeline,
                appsrc,
                appsink,
                label,
                fn_parse,
                fn_bin_get,
                fn_factory_find,
                fn_set_state,
                fn_obj_unref,
                fn_g_malloc,
                fn_buf_new_wrapped,
                fn_push_buffer,
                fn_try_pull_sample,
                fn_sample_get_buffer,
                fn_sample_get_caps,
                fn_sample_unref,
                fn_caps_get_structure,
                fn_struct_get_int,
                fn_buf_map,
                fn_buf_unmap,
                fn_buf_get_meta,
                video_meta_api,
            })
        }
    }

    unsafe fn open_pipeline_for_codec(
        pref: GpuPreference,
        nodes: &[DrmRenderNode],
        codec: VideoCodec,
        fn_factory_find: FnGstElementFactoryFind,
        fn_parse: FnGstParseLaunch,
        fn_bin_get: FnGstBinGetByName,
        fn_obj_unref: FnGstObjectUnref,
        fn_set_state: FnGstElementSetState,
    ) -> Result<(*mut c_void, *mut c_void, *mut c_void, String), String> {
        let candidates = build_codec_candidates(pref, nodes, codec);
        let mut chosen: Option<(String, String)> = None;
        for (factory, tag) in candidates {
            let c_name = CString::new(factory.as_str()).unwrap();
            let fac = fn_factory_find(c_name.as_ptr());
            if !fac.is_null() {
                fn_obj_unref(fac);
                chosen = Some((factory, tag));
                break;
            }
        }
        let (elem, tag) = chosen
            .ok_or_else(|| format!("No GStreamer {} decoder plugin found", video_codec_label(codec)))?;

        let (src_caps, parser) = match codec {
            VideoCodec::H264 => ("video/x-h264,stream-format=byte-stream", "h264parse"),
            VideoCodec::Hevc => ("video/x-h265,stream-format=byte-stream", "h265parse"),
            VideoCodec::Av1 => ("video/x-av1", "av1parse"),
        };

        let pipe_desc = format!(
            "appsrc name=src is-live=true format=time caps=\"{src_caps}\" \
             ! {parser} ! {elem} ! videoconvert ! video/x-raw,format=NV12 \
             ! appsink name=sink sync=false max-buffers=2 drop=true"
        );
        let c_pipe = CString::new(pipe_desc).unwrap();
        let mut gerr: *mut c_void = ptr::null_mut();
        let pipeline = fn_parse(c_pipe.as_ptr(), &mut gerr);
        if pipeline.is_null() {
            return Err(format!("GStreamer pipeline parse failed for {elem}"));
        }

        let c_src = CString::new("src").unwrap();
        let c_sink = CString::new("sink").unwrap();
        let appsrc = fn_bin_get(pipeline, c_src.as_ptr());
        let appsink = fn_bin_get(pipeline, c_sink.as_ptr());
        if appsrc.is_null() || appsink.is_null() {
            if !appsrc.is_null() {
                fn_obj_unref(appsrc);
            }
            if !appsink.is_null() {
                fn_obj_unref(appsink);
            }
            fn_obj_unref(pipeline);
            return Err("Missing appsrc/appsink".to_string());
        }

        fn_set_state(pipeline, GST_STATE_PLAYING);
        let label = format!("GStreamer {tag} ({} • {elem} • NV12)", video_codec_label(codec));
        Ok((pipeline, appsrc, appsink, label))
    }

    fn teardown_pipeline(&mut self) {
        unsafe {
            if !self.pipeline.is_null() {
                (self.fn_set_state)(self.pipeline, GST_STATE_NULL);
            }
            if !self.appsrc.is_null() {
                (self.fn_obj_unref)(self.appsrc);
                self.appsrc = ptr::null_mut();
            }
            if !self.appsink.is_null() {
                (self.fn_obj_unref)(self.appsink);
                self.appsink = ptr::null_mut();
            }
            if !self.pipeline.is_null() {
                (self.fn_obj_unref)(self.pipeline);
                self.pipeline = ptr::null_mut();
            }
        }
    }

    pub fn backend_label(&self) -> String {
        self.label.clone()
    }

    #[allow(dead_code)]
    pub fn decode_annexb(&mut self, annexb: &[u8], out: &mut DecodedFrame) -> Result<bool, String> {
        self.decode_frame(annexb, VideoCodec::H264, out)
    }

    pub fn decode_frame(
        &mut self,
        payload: &[u8],
        codec: VideoCodec,
        out: &mut DecodedFrame,
    ) -> Result<bool, String> {
        if payload.is_empty() {
            return Ok(false);
        }
        if codec != self.active_codec {
            self.teardown_pipeline();
            let (pipeline, appsrc, appsink, label) = unsafe {
                Self::open_pipeline_for_codec(
                    self.pref,
                    &self.nodes,
                    codec,
                    self.fn_factory_find,
                    self.fn_parse,
                    self.fn_bin_get,
                    self.fn_obj_unref,
                    self.fn_set_state,
                )?
            };
            self.pipeline = pipeline;
            self.appsrc = appsrc;
            self.appsink = appsink;
            self.label = label;
            self.active_codec = codec;
        }
        unsafe {
            let mem = (self.fn_g_malloc)(payload.len() as c_ulong);
            if mem.is_null() {
                return Err("g_malloc failed".to_string());
            }
            ptr::copy_nonoverlapping(payload.as_ptr(), mem as *mut u8, payload.len());
            let gst_buf = (self.fn_buf_new_wrapped)(mem, payload.len());
            let ret = (self.fn_push_buffer)(self.appsrc, gst_buf);
            if ret != 0 {
                return Err(format!("appsrc push failed: {ret}"));
            }

            let sample = (self.fn_try_pull_sample)(self.appsink, 25_000_000);
            if sample.is_null() {
                return Ok(false);
            }

            let mut got = false;
            let caps = (self.fn_sample_get_caps)(sample);
            let mut w: c_int = 0;
            let mut h: c_int = 0;
            if !caps.is_null() {
                let st = (self.fn_caps_get_structure)(caps, 0);
                if !st.is_null() {
                    let kw = CStr::from_bytes_with_nul_unchecked(b"width\0");
                    let kh = CStr::from_bytes_with_nul_unchecked(b"height\0");
                    (self.fn_struct_get_int)(st, kw.as_ptr(), &mut w);
                    (self.fn_struct_get_int)(st, kh.as_ptr(), &mut h);
                }
            }

            let buf = (self.fn_sample_get_buffer)(sample);
            if !buf.is_null() && w > 0 && h > 0 {
                let mut map: GstMapInfo = std::mem::zeroed();
                if (self.fn_buf_map)(buf, &mut map, GST_MAP_READ) != 0 && !map.data.is_null() {
                    let wu = w as usize;
                    let hu = h as usize;
                    let cw = (wu + 1) / 2;
                    let ch = (hu + 1) / 2;
                    let mut y_off = 0usize;
                    let mut y_stride = wu;
                    let mut uv_off = wu * hu;
                    let mut uv_stride = cw * 2;
                    if self.video_meta_api != 0 {
                        if let Some(get_meta) = self.fn_buf_get_meta {
                            let vmeta = get_meta(buf, self.video_meta_api);
                            if !vmeta.is_null() && (*vmeta).n_planes >= 2 {
                                let s0 = (*vmeta).stride[0];
                                let s1 = (*vmeta).stride[1];
                                let o0 = (*vmeta).offset[0];
                                let o1 = (*vmeta).offset[1];
                                if s0 >= w && s1 >= (cw * 2) as c_int {
                                    let ys = s0 as usize;
                                    let uvs = s1 as usize;
                                    let y_end = o0.saturating_add(ys.saturating_mul(hu));
                                    let uv_end = o1.saturating_add(uvs.saturating_mul(ch));
                                    if y_end <= map.size && uv_end <= map.size {
                                        y_off = o0;
                                        y_stride = ys;
                                        uv_off = o1;
                                        uv_stride = uvs;
                                    }
                                }
                            }
                        }
                    }
                    let y_need = y_off.saturating_add(y_stride.saturating_mul(hu));
                    let uv_need = uv_off.saturating_add(uv_stride.saturating_mul(ch));
                    if y_need <= map.size && uv_need <= map.size {
                        let raw = std::slice::from_raw_parts(map.data, map.size);
                        out.width = wu;
                        out.height = hu;
                        out.format = PixelFormat::Nv12;
                        out.full_range = false;
                        out.v_plane.clear();
                        copy_plane_tight(&raw[y_off..], y_stride, wu, hu, &mut out.y_plane);
                        copy_plane_tight(&raw[uv_off..], uv_stride, cw * 2, ch, &mut out.uv_plane);
                        got = true;
                    }
                    (self.fn_buf_unmap)(buf, &mut map);
                }
            }
            (self.fn_sample_unref)(sample);
            Ok(got)
        }
    }
}

impl Drop for LinuxHwDecoder {
    fn drop(&mut self) {
        self.teardown_pipeline();
    }
}
