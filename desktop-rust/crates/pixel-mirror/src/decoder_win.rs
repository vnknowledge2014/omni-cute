use crate::decoder::{copy_plane_tight, video_codec_label, DecodedFrame, GpuPreference, PixelFormat};
use pixel_core::VideoCodec;
use std::mem::ManuallyDrop;
use windows::core::Interface;
use windows::Win32::Foundation::BOOL;
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D10::ID3D10Multithread;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
    D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory1, DXGI_ADAPTER_DESC1,
    DXGI_ADAPTER_FLAG_SOFTWARE,
};
use windows::Win32::Media::MediaFoundation::{
    CMSH264DecoderMFT, IMF2DBuffer, IMFActivate, IMFDXGIBuffer, IMFDXGIDeviceManager, IMFSample,
    IMFTransform, MFCreateDXGIDeviceManager, MFCreateMediaType, MFCreateMemoryBuffer,
    MFCreateSample, MFMediaType_Video, MFStartup, MFTEnumEx, MFVideoFormat_AV1,
    MFVideoFormat_H264, MFVideoFormat_HEVC, MFVideoFormat_HEVC_ES, MFVideoFormat_NV12,
    MFT_CATEGORY_VIDEO_DECODER, MFT_ENUM_FLAG_ASYNCMFT, MFT_ENUM_FLAG_HARDWARE,
    MFT_ENUM_FLAG_SORTANDFILTER, MFT_ENUM_FLAG_SYNCMFT, MFT_MESSAGE_COMMAND_FLUSH,
    MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, MFT_MESSAGE_NOTIFY_START_OF_STREAM,
    MFT_MESSAGE_SET_D3D_MANAGER, MFT_OUTPUT_DATA_BUFFER, MFT_OUTPUT_STREAM_PROVIDES_SAMPLES,
    MFT_REGISTER_TYPE_INFO, MF_E_TRANSFORM_NEED_MORE_INPUT, MF_E_TRANSFORM_STREAM_CHANGE,
    MF_LOW_LATENCY, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE, MF_VERSION, MFSTARTUP_NOSOCKET,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};

const MF_MT_FRAME_SIZE_GUID: windows::core::GUID =
    windows::core::GUID::from_u128(0x1652c33d_d6b2_4012_b834_72030849a37d);

const CLSID_MS_HEVC_DECODER_MFT: windows::core::GUID =
    windows::core::GUID::from_u128(0x420a51a3_d605_430c_b4fc_45274fa6c562);

fn select_dxgi_adapter(pref: GpuPreference) -> Option<(IDXGIAdapter1, String)> {
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        let mut list: Vec<(IDXGIAdapter1, DXGI_ADAPTER_DESC1, String)> = Vec::new();
        let mut idx = 0u32;
        while let Ok(adp) = factory.EnumAdapters1(idx) {
            idx += 1;
            let Ok(desc) = adp.GetDesc1() else { continue };
            if (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0 {
                continue;
            }
            let len = desc.Description.iter().position(|&c| c == 0).unwrap_or(desc.Description.len());
            let name = String::from_utf16_lossy(&desc.Description[..len]);
            list.push((adp, desc, name));
        }
        if list.is_empty() {
            return None;
        }
        let chosen_idx = match pref {
            GpuPreference::Integrated => list
                .iter()
                .enumerate()
                .find(|(_, (_, d, _))| d.VendorId == 0x8086 || d.DedicatedVideoMemory < 512 * 1024 * 1024)
                .map(|(i, _)| i)
                .unwrap_or(0),
            GpuPreference::Discrete | GpuPreference::Auto => list
                .iter()
                .enumerate()
                .max_by_key(|(_, (_, d, _))| d.DedicatedVideoMemory)
                .map(|(i, _)| i)
                .unwrap_or(0),
            GpuPreference::CpuOnly => return None,
        };
        let (adp, _, name) = list.swap_remove(chosen_idx);
        Some((adp, name))
    }
}

pub struct WinMfHwDecoder {
    d3d_device: ID3D11Device,
    d3d_ctx: ID3D11DeviceContext,
    dxgi_mgr: IMFDXGIDeviceManager,
    adapter_name: String,
    active_codec: VideoCodec,
    mft: IMFTransform,
    staging_tex: Option<(ID3D11Texture2D, u32, u32)>,
    width: usize,
    height: usize,
    pts_100ns: i64,
    label: String,
    provides_samples: bool,
}

unsafe impl Send for WinMfHwDecoder {}

impl WinMfHwDecoder {
    pub fn try_new(pref: GpuPreference) -> Result<Self, String> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET).map_err(|e| format!("MFStartup failed: {e}"))?;

            let (adapter, adapter_name) = select_dxgi_adapter(pref)
                .ok_or_else(|| "No hardware DXGI adapter available".to_string())?;

            let mut d3d_dev: Option<ID3D11Device> = None;
            let mut d3d_ctx: Option<ID3D11DeviceContext> = None;
            let fls = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
            D3D11CreateDevice(
                &adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                None,
                D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&fls),
                D3D11_SDK_VERSION,
                Some(&mut d3d_dev),
                None,
                Some(&mut d3d_ctx),
            )
            .map_err(|e| format!("D3D11CreateDevice failed: {e}"))?;

            let d3d_device = d3d_dev.ok_or("Missing ID3D11Device")?;
            let d3d_ctx = d3d_ctx.ok_or("Missing ID3D11DeviceContext")?;
            if let Ok(mt) = d3d_device.cast::<ID3D10Multithread>() {
                let _ = mt.SetMultithreadProtected(BOOL(1));
            }

            let mut reset_token = 0u32;
            let mut mgr_opt: Option<IMFDXGIDeviceManager> = None;
            MFCreateDXGIDeviceManager(&mut reset_token, &mut mgr_opt)
                .map_err(|e| format!("MFCreateDXGIDeviceManager failed: {e}"))?;
            let dxgi_mgr = mgr_opt.ok_or("Missing IMFDXGIDeviceManager")?;
            dxgi_mgr
                .ResetDevice(&d3d_device, reset_token)
                .map_err(|e| format!("ResetDevice failed: {e}"))?;

            let (mft, provides_samples, label) =
                Self::create_mft_for_codec(&dxgi_mgr, &adapter_name, VideoCodec::H264)?;

            Ok(Self {
                d3d_device,
                d3d_ctx,
                dxgi_mgr,
                adapter_name,
                active_codec: VideoCodec::H264,
                mft,
                staging_tex: None,
                width: 0,
                height: 0,
                pts_100ns: 0,
                label,
                provides_samples,
            })
        }
    }

    unsafe fn enum_decoder_mft(subtype: windows::core::GUID) -> Option<IMFTransform> {
        let in_info = MFT_REGISTER_TYPE_INFO {
            guidMajorType: MFMediaType_Video,
            guidSubtype: subtype,
        };
        let out_info = MFT_REGISTER_TYPE_INFO {
            guidMajorType: MFMediaType_Video,
            guidSubtype: MFVideoFormat_NV12,
        };
        let mut activates: *mut Option<IMFActivate> = std::ptr::null_mut();
        let mut count = 0u32;
        let flags = MFT_ENUM_FLAG_HARDWARE
            | MFT_ENUM_FLAG_ASYNCMFT
            | MFT_ENUM_FLAG_SYNCMFT
            | MFT_ENUM_FLAG_SORTANDFILTER;
        if MFTEnumEx(
            MFT_CATEGORY_VIDEO_DECODER,
            flags,
            Some(&in_info),
            Some(&out_info),
            &mut activates,
            &mut count,
        )
        .is_err()
            || activates.is_null()
        {
            return None;
        }

        let mut activated: Option<IMFTransform> = None;
        for idx in 0..count as usize {
            let item = activates.add(idx).read();
            if activated.is_none() {
                if let Some(act) = &item {
                    if let Ok(mft) = act.ActivateObject::<IMFTransform>() {
                        activated = Some(mft);
                    }
                }
            }
            drop(item);
        }
        CoTaskMemFree(Some(activates.cast()));
        activated
    }

    unsafe fn create_mft_for_codec(
        dxgi_mgr: &IMFDXGIDeviceManager,
        adapter_name: &str,
        codec: VideoCodec,
    ) -> Result<(IMFTransform, bool, String), String> {
        let (mft, input_subtypes): (IMFTransform, &[windows::core::GUID]) = match codec {
            VideoCodec::H264 => (
                CoCreateInstance(&CMSH264DecoderMFT, None, CLSCTX_INPROC_SERVER)
                    .map_err(|e| format!("Create CMSH264DecoderMFT failed: {e}"))?,
                &[MFVideoFormat_H264],
            ),
            VideoCodec::Hevc => {
                let found = Self::enum_decoder_mft(MFVideoFormat_HEVC_ES)
                    .or_else(|| Self::enum_decoder_mft(MFVideoFormat_HEVC))
                    .or_else(|| CoCreateInstance(&CLSID_MS_HEVC_DECODER_MFT, None, CLSCTX_INPROC_SERVER).ok());
                let mft = found.ok_or_else(|| {
                    "No HEVC Video Extension / MFT decoder installed on Windows".to_string()
                })?;
                (mft, &[MFVideoFormat_HEVC_ES, MFVideoFormat_HEVC])
            }
            VideoCodec::Av1 => {
                let mft = Self::enum_decoder_mft(MFVideoFormat_AV1).ok_or_else(|| {
                    "No AV1 Video Extension / MFT decoder installed on Windows".to_string()
                })?;
                (mft, &[MFVideoFormat_AV1])
            }
        };

        if let Ok(attrs) = mft.GetAttributes() {
            let _ = attrs.SetUINT32(&MF_LOW_LATENCY, 1);
        }
        let _ = mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, dxgi_mgr.as_raw() as usize);

        let mut set_ok = false;
        let mut last_err = String::new();
        for subtype in input_subtypes {
            let in_type = MFCreateMediaType().map_err(|e| format!("MFCreateMediaType failed: {e}"))?;
            in_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).map_err(|e| e.to_string())?;
            in_type.SetGUID(&MF_MT_SUBTYPE, subtype).map_err(|e| e.to_string())?;
            match mft.SetInputType(0, &in_type, 0) {
                Ok(()) => {
                    set_ok = true;
                    break;
                }
                Err(e) => {
                    last_err = e.to_string();
                }
            }
        }
        if !set_ok {
            return Err(format!("SetInputType({}) failed: {last_err}", video_codec_label(codec)));
        }

        Self::negotiate_nv12_output(&mft)?;
        let stream_info = mft.GetOutputStreamInfo(0).map_err(|e| e.to_string())?;
        let provides_samples = (stream_info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32) != 0;

        let _ = mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0);
        let _ = mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0);

        let label = format!(
            "MediaFoundation D3D11 HW ({} • {adapter_name} • NV12)",
            video_codec_label(codec)
        );
        Ok((mft, provides_samples, label))
    }

    unsafe fn negotiate_nv12_output(mft: &IMFTransform) -> Result<(), String> {
        let mut idx = 0u32;
        while let Ok(out_type) = mft.GetOutputAvailableType(0, idx) {
            idx += 1;
            if let Ok(sub) = out_type.GetGUID(&MF_MT_SUBTYPE) {
                if sub == MFVideoFormat_NV12 {
                    mft.SetOutputType(0, &out_type, 0)
                        .map_err(|e| format!("SetOutputType NV12 failed: {e}"))?;
                    return Ok(());
                }
            }
        }
        Err("NV12 output type not offered by MFT".to_string())
    }

    unsafe fn refresh_output_dims(&mut self) {
        if let Ok(cur_type) = self.mft.GetOutputCurrentType(0) {
            if let Ok(packed) = cur_type.GetUINT64(&MF_MT_FRAME_SIZE_GUID) {
                let w = (packed >> 32) as usize;
                let h = (packed & 0xFFFF_FFFF) as usize;
                if w > 0 && h > 0 {
                    self.width = w;
                    self.height = h;
                }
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
        unsafe {
            if codec != self.active_codec {
                let _ = self.mft.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
                let (mft, provides_samples, label) =
                    Self::create_mft_for_codec(&self.dxgi_mgr, &self.adapter_name, codec)?;
                self.mft = mft;
                self.provides_samples = provides_samples;
                self.label = label;
                self.active_codec = codec;
                self.width = 0;
                self.height = 0;
            }

            let buf = MFCreateMemoryBuffer(payload.len() as u32).map_err(|e| e.to_string())?;
            let mut ptr_data = std::ptr::null_mut();
            buf.Lock(&mut ptr_data, None, None).map_err(|e| e.to_string())?;
            std::ptr::copy_nonoverlapping(payload.as_ptr(), ptr_data, payload.len());
            let _ = buf.Unlock();
            buf.SetCurrentLength(payload.len() as u32).map_err(|e| e.to_string())?;

            let sample = MFCreateSample().map_err(|e| e.to_string())?;
            sample.AddBuffer(&buf).map_err(|e| e.to_string())?;
            let _ = sample.SetSampleTime(self.pts_100ns);
            self.pts_100ns += 166_667;

            self.mft
                .ProcessInput(0, &sample, 0)
                .map_err(|e| format!("MFT ProcessInput failed: {e}"))?;

            let mut out_sample: Option<IMFSample> = None;
            for attempt in 0..2 {
                let mut out_sample_holder: Option<IMFSample> = if !self.provides_samples {
                    let s = MFCreateSample().map_err(|e| e.to_string())?;
                    let info = self.mft.GetOutputStreamInfo(0).map_err(|e| e.to_string())?;
                    let b = MFCreateMemoryBuffer(info.cbSize.max(4 * 1024 * 1024)).map_err(|e| e.to_string())?;
                    s.AddBuffer(&b).map_err(|e| e.to_string())?;
                    Some(s)
                } else {
                    None
                };

                let mut out_buf = MFT_OUTPUT_DATA_BUFFER {
                    dwStreamID: 0,
                    pSample: ManuallyDrop::new(out_sample_holder.take()),
                    dwStatus: 0,
                    pEvents: ManuallyDrop::new(None),
                };
                let mut status = 0u32;
                let res = self
                    .mft
                    .ProcessOutput(0, std::slice::from_mut(&mut out_buf), &mut status);

                if let Err(err) = &res {
                    let code = err.code();
                    if code == MF_E_TRANSFORM_STREAM_CHANGE {
                        let _ = ManuallyDrop::take(&mut out_buf.pSample);
                        let _ = ManuallyDrop::take(&mut out_buf.pEvents);
                        Self::negotiate_nv12_output(&self.mft)?;
                        let info = self.mft.GetOutputStreamInfo(0).map_err(|e| e.to_string())?;
                        self.provides_samples =
                            (info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32) != 0;
                        self.refresh_output_dims();
                        if attempt == 0 {
                            continue;
                        }
                        return Ok(false);
                    }
                    if code == MF_E_TRANSFORM_NEED_MORE_INPUT {
                        let _ = ManuallyDrop::take(&mut out_buf.pSample);
                        let _ = ManuallyDrop::take(&mut out_buf.pEvents);
                        return Ok(false);
                    }
                    let _ = ManuallyDrop::take(&mut out_buf.pSample);
                    let _ = ManuallyDrop::take(&mut out_buf.pEvents);
                    return Err(format!("MFT ProcessOutput failed: {err}"));
                }

                out_sample = ManuallyDrop::take(&mut out_buf.pSample);
                let _ = ManuallyDrop::take(&mut out_buf.pEvents);
                break;
            }
            let Some(out_sample) = out_sample else {
                return Ok(false);
            };

            if self.width == 0 || self.height == 0 {
                self.refresh_output_dims();
            }
            let mbuf = out_sample.ConvertToContiguousBuffer().map_err(|e| e.to_string())?;

            let mut got = false;
            if let Ok(dxgi_buf) = mbuf.cast::<IMFDXGIBuffer>() {
                let mut raw_tex: *mut core::ffi::c_void = std::ptr::null_mut();
                if dxgi_buf.GetResource(&ID3D11Texture2D::IID, &mut raw_tex).is_ok() && !raw_tex.is_null() {
                    let gpu_tex: ID3D11Texture2D = Interface::from_raw(raw_tex);
                    let sub_idx = dxgi_buf.GetSubresourceIndex().unwrap_or(0);
                    let mut desc = D3D11_TEXTURE2D_DESC::default();
                    gpu_tex.GetDesc(&mut desc);
                    let need_new = match &self.staging_tex {
                        Some((_, sw, sh)) => *sw != desc.Width || *sh != desc.Height,
                        None => true,
                    };
                    if need_new {
                        desc.Usage = D3D11_USAGE_STAGING;
                        desc.BindFlags = 0;
                        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
                        desc.MiscFlags = 0;
                        desc.ArraySize = 1;
                        desc.MipLevels = 1;
                        let mut st_opt: Option<ID3D11Texture2D> = None;
                        if self.d3d_device.CreateTexture2D(&desc, None, Some(&mut st_opt)).is_ok() {
                            if let Some(st) = st_opt {
                                self.staging_tex = Some((st, desc.Width, desc.Height));
                            }
                        }
                    }
                    if let Some((st, _, _)) = &self.staging_tex {
                        self.d3d_ctx.CopySubresourceRegion(st, 0, 0, 0, 0, &gpu_tex, sub_idx, None);
                        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                        if self.d3d_ctx.Map(st, 0, D3D11_MAP_READ, 0, Some(&mut mapped)).is_ok() {
                            let w = if self.width > 0 {
                                self.width.min(desc.Width as usize)
                            } else {
                                desc.Width as usize
                            };
                            let h = if self.height > 0 {
                                self.height.min(desc.Height as usize)
                            } else {
                                desc.Height as usize
                            };
                            let pitch = mapped.RowPitch as usize;
                            let src_h = desc.Height as usize;
                            let uv_off = pitch * src_h;
                            let cw = (w + 1) / 2;
                            let ch = (h + 1) / 2;
                            let total_needed = uv_off + pitch * ch;
                            if !mapped.pData.is_null()
                                && src_h >= h
                                && pitch >= w
                                && pitch >= cw * 2
                                && total_needed > 0
                            {
                                let bytes = std::slice::from_raw_parts(mapped.pData as *const u8, total_needed);
                                out.width = w;
                                out.height = h;
                                out.format = PixelFormat::Nv12;
                                out.full_range = false;
                                out.v_plane.clear();
                                copy_plane_tight(bytes, pitch, w, h, &mut out.y_plane);
                                copy_plane_tight(&bytes[uv_off..], pitch, cw * 2, ch, &mut out.uv_plane);
                                got = true;
                            }
                            self.d3d_ctx.Unmap(st, 0);
                        }
                    }
                }
            }

            if !got {
                if let Ok(b2d) = mbuf.cast::<IMF2DBuffer>() {
                    let mut pscan = std::ptr::null_mut();
                    let mut pitch = 0i32;
                    if b2d.Lock2D(&mut pscan, &mut pitch).is_ok()
                        && !pscan.is_null()
                        && self.width > 0
                        && self.height > 0
                    {
                        let p = pitch.unsigned_abs() as usize;
                        let w = self.width;
                        let h = self.height;
                        let cw = (w + 1) / 2;
                        let ch = (h + 1) / 2;
                        let bytes = std::slice::from_raw_parts(pscan as *const u8, p * (h + ch));
                        out.width = w;
                        out.height = h;
                        out.format = PixelFormat::Nv12;
                        out.full_range = false;
                        out.v_plane.clear();
                        copy_plane_tight(bytes, p, w, h, &mut out.y_plane);
                        copy_plane_tight(&bytes[p * h..], p, cw * 2, ch, &mut out.uv_plane);
                        let _ = b2d.Unlock2D();
                        got = true;
                    }
                }
            }

            Ok(got)
        }
    }
}

impl Drop for WinMfHwDecoder {
    fn drop(&mut self) {
        unsafe {
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
        }
    }
}
