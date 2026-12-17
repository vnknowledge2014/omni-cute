use crate::decoder::{DecodedFrame, H264Decoder, PixelFormat};
use eframe::egui;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

static ZERO_COPY_METAL_ACTIVE: AtomicBool = AtomicBool::new(false);

pub fn is_zero_copy_metal_active() -> bool {
    ZERO_COPY_METAL_ACTIVE.load(Ordering::Relaxed)
}

#[cfg(target_os = "macos")]
pub fn probe_zero_copy_metal_descriptor() -> Result<String, String> {
    use foreign_types::ForeignType;
    use std::ffi::c_void;
    use std::os::raw::c_char;

    extern "C" {
        fn sel_registerName(str: *const c_char) -> *const c_void;
        fn objc_msgSend();
    }

    let Some(mtl_dev) = metal::Device::system_default() else {
        return Err("No default Metal GPU device available".to_string());
    };
    let desc = metal::TextureDescriptor::new();
    desc.set_texture_type(metal::MTLTextureType::D2);
    desc.set_pixel_format(metal::MTLPixelFormat::R8Unorm);
    desc.set_width(1280);
    desc.set_height(720);
    desc.set_mipmap_level_count(1);
    desc.set_storage_mode(metal::MTLStorageMode::Shared);
    desc.set_usage(metal::MTLTextureUsage::ShaderRead);

    let responds = unsafe {
        let sel_resp = sel_registerName(b"respondsToSelector:\0".as_ptr() as *const c_char);
        let sel_new_io =
            sel_registerName(b"newTextureWithDescriptor:iosurface:plane:\0".as_ptr() as *const c_char);
        let fn_resp: unsafe extern "C" fn(*mut c_void, *const c_void, *const c_void) -> u8 =
            std::mem::transmute(objc_msgSend as *const ());
        fn_resp(mtl_dev.as_ptr() as *mut c_void, sel_resp, sel_new_io) != 0
    };
    if !responds {
        return Err("MTLDevice does not respond to newTextureWithDescriptor:iosurface:plane:".to_string());
    }
    Ok(format!(
        "Zero-Copy IOSurface->Metal ready ({} • R8Unorm/RG8Unorm Shared ShaderRead)",
        mtl_dev.name()
    ))
}

#[cfg(not(target_os = "macos"))]
pub fn probe_zero_copy_metal_descriptor() -> Result<String, String> {
    Ok("Zero-Copy IOSurface->Metal N/A on this OS (WGPU YUV upload path active)".to_string())
}

#[derive(Debug, Clone)]
pub struct GpuAdapterSummary {
    pub name: String,
    pub backend: String,
    pub device_type: String,
    pub is_discrete: bool,
    pub is_integrated: bool,
}

pub fn enumerate_gpu_adapters() -> Vec<GpuAdapterSummary> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::PRIMARY | wgpu::Backends::GL,
        ..Default::default()
    });
    instance
        .enumerate_adapters(wgpu::Backends::PRIMARY | wgpu::Backends::GL)
        .into_iter()
        .map(|a| {
            let info = a.get_info();
            let (dtype, is_discrete, is_integrated) = match info.device_type {
                wgpu::DeviceType::DiscreteGpu => ("Discrete GPU (dGPU)".to_string(), true, false),
                wgpu::DeviceType::IntegratedGpu => ("Integrated GPU (iGPU)".to_string(), false, true),
                wgpu::DeviceType::VirtualGpu => ("Virtual GPU".to_string(), false, false),
                wgpu::DeviceType::Cpu => ("Software / CPU".to_string(), false, false),
                wgpu::DeviceType::Other => ("GPU".to_string(), false, false),
            };
            GpuAdapterSummary {
                name: info.name,
                backend: format!("{:?}", info.backend),
                device_type: dtype,
                is_discrete,
                is_integrated,
            }
        })
        .collect()
}

#[repr(C)]
#[derive(Copy, Clone, bytemuck::Pod, bytemuck::Zeroable)]
struct YuvUniforms {
    mode: u32,        // 0 = NV12, 1 = I420
    full_range: u32,  // 0 = studio/video range (16..235), 1 = full range (0..255)
    is_srgb: u32,     // 1 if target framebuffer applies sRGB encoding
    rot_quarter: u32, // 0 = 0°, 1 = 90°CW, 2 = 180°, 3 = 270°CW
}

const YUV_WGSL: &str = r#"
struct Uniforms {
    mode: u32,
    full_range: u32,
    is_srgb: u32,
    rot_quarter: u32,
};

@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var tex_y: texture_2d<f32>;
@group(0) @binding(2) var tex_uv: texture_2d<f32>;
@group(0) @binding(3) var tex_u: texture_2d<f32>;
@group(0) @binding(4) var tex_v: texture_2d<f32>;
@group(0) @binding(5) var samp: sampler;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 3.0, -1.0),
        vec2<f32>(-1.0,  3.0),
    );
    var uvs = array<vec2<f32>, 3>(
        vec2<f32>(0.0, 1.0),
        vec2<f32>(2.0, 1.0),
        vec2<f32>(0.0, -1.0),
    );
    var out: VsOut;
    out.pos = vec4<f32>(positions[idx], 0.0, 1.0);
    out.uv = uvs[idx];
    return out;
}

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let low = c / 12.92;
    let high = pow((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(high, low, c <= vec3<f32>(0.04045));
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    var uv = in.uv;
    let rq = u.rot_quarter & 3u;
    if (rq == 1u) {
        uv = vec2<f32>(in.uv.y, 1.0 - in.uv.x);
    } else if (rq == 2u) {
        uv = vec2<f32>(1.0 - in.uv.x, 1.0 - in.uv.y);
    } else if (rq == 3u) {
        uv = vec2<f32>(1.0 - in.uv.y, in.uv.x);
    }
    let raw_y = textureSample(tex_y, samp, uv).r;
    var cb: f32;
    var cr: f32;
    if (u.mode == 0u) {
        let uv_val = textureSample(tex_uv, samp, uv).rg;
        cb = uv_val.x;
        cr = uv_val.y;
    } else {
        cb = textureSample(tex_u, samp, uv).r;
        cr = textureSample(tex_v, samp, uv).r;
    }

    var y: f32;
    var u_val: f32;
    var v_val: f32;
    if (u.full_range != 0u) {
        y = raw_y;
        u_val = cb - 0.5;
        v_val = cr - 0.5;
    } else {
        y = (raw_y - 16.0 / 255.0) * (255.0 / 219.0);
        u_val = (cb - 128.0 / 255.0) * (255.0 / 224.0);
        v_val = (cr - 128.0 / 255.0) * (255.0 / 224.0);
    }

    // BT.709 YUV -> RGB
    let r = y + 1.5748 * v_val;
    let g = y - 0.187324 * u_val - 0.468124 * v_val;
    let b = y + 1.8556 * u_val;
    var rgb = clamp(vec3<f32>(r, g, b), vec3<f32>(0.0), vec3<f32>(1.0));
    if (u.is_srgb != 0u) {
        rgb = srgb_to_linear(rgb);
    }
    return vec4<f32>(rgb, 1.0);
}
"#;

pub struct GpuVideoResources {
    pipeline: wgpu::RenderPipeline,
    bgl: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniform_buf: wgpu::Buffer,
    dummy_r8: wgpu::Texture,
    dummy_rg8: wgpu::Texture,
    tex_y: Option<wgpu::Texture>,
    tex_uv: Option<wgpu::Texture>,
    tex_u: Option<wgpu::Texture>,
    tex_v: Option<wgpu::Texture>,
    #[cfg(target_os = "macos")]
    retained_surface: Option<Arc<crate::decoder_vt::ZeroCopySurface>>,
    bind_group: Option<wgpu::BindGroup>,
    cur_w: u32,
    cur_h: u32,
    cur_format: PixelFormat,
    cur_full_range: bool,
    cur_rot_quarter: u32,
    cur_session_id: usize,
    last_uploaded_seq: u64,
    is_srgb: bool,
}

impl GpuVideoResources {
    fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("pixel_mirror_yuv_shader"),
            source: wgpu::ShaderSource::Wgsl(YUV_WGSL.into()),
        });

        let tex_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };

        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("pixel_mirror_yuv_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                tex_entry(1),
                tex_entry(2),
                tex_entry(3),
                tex_entry(4),
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("pixel_mirror_yuv_layout"),
            bind_group_layouts: &[&bgl],
            push_constant_ranges: &[],
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("pixel_mirror_yuv_pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: "vs_main",
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: "fs_main",
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: None,
                unclipped_depth: false,
                polygon_mode: wgpu::PolygonMode::Fill,
                conservative: false,
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("pixel_mirror_yuv_sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Nearest,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });

        let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("pixel_mirror_yuv_uniform"),
            size: std::mem::size_of::<YuvUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let dummy_r8 = create_2d_texture(device, "dummy_r8", 1, 1, wgpu::TextureFormat::R8Unorm);
        let dummy_rg8 = create_2d_texture(device, "dummy_rg8", 1, 1, wgpu::TextureFormat::Rg8Unorm);

        Self {
            pipeline,
            bgl,
            sampler,
            uniform_buf,
            dummy_r8,
            dummy_rg8,
            tex_y: None,
            tex_uv: None,
            tex_u: None,
            tex_v: None,
            #[cfg(target_os = "macos")]
            retained_surface: None,
            bind_group: None,
            cur_w: 0,
            cur_h: 0,
            cur_format: PixelFormat::Nv12,
            cur_full_range: false,
            cur_rot_quarter: 0,
            cur_session_id: 0,
            last_uploaded_seq: 0,
            is_srgb: target_format.is_srgb(),
        }
    }

    fn update_uniforms(&mut self, queue: &wgpu::Queue, rot_quarter: u32) {
        self.cur_rot_quarter = rot_quarter & 3;
        let uniforms = YuvUniforms {
            mode: if self.cur_format == PixelFormat::Nv12 { 0 } else { 1 },
            full_range: if self.cur_full_range { 1 } else { 0 },
            is_srgb: if self.is_srgb { 1 } else { 0 },
            rot_quarter: self.cur_rot_quarter,
        };
        queue.write_buffer(&self.uniform_buf, 0, bytemuck::bytes_of(&uniforms));
    }

    #[cfg(target_os = "macos")]
    fn try_bind_iosurface_metal(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        surface: &Arc<crate::decoder_vt::ZeroCopySurface>,
        rot_quarter: u32,
    ) -> bool {
        use foreign_types::ForeignType;
        use std::ffi::c_void;
        use std::os::raw::c_char;

        extern "C" {
            fn sel_registerName(str: *const c_char) -> *const c_void;
            fn objc_msgSend();
        }

        let iosurface_ptr = surface.iosurface_ptr();
        let w = surface.width() as u32;
        let h = surface.height() as u32;
        if iosurface_ptr.is_null() || w == 0 || h == 0 {
            return false;
        }
        let cw = ((w + 1) / 2).max(1);
        let ch = ((h + 1) / 2).max(1);

        let hal_pair = unsafe {
            device.as_hal::<wgpu_hal::api::Metal, _, _>(|hal_dev_opt| {
                let hal_dev = hal_dev_opt?;
                let sel_new = sel_registerName(
                    b"newTextureWithDescriptor:iosurface:plane:\0".as_ptr() as *const c_char,
                );
                let fn_new_tex: unsafe extern "C" fn(
                    *mut c_void,
                    *const c_void,
                    *mut c_void,
                    *mut c_void,
                    usize,
                ) -> *mut metal::MTLTexture = std::mem::transmute(objc_msgSend as *const ());

                let desc_y = metal::TextureDescriptor::new();
                desc_y.set_texture_type(metal::MTLTextureType::D2);
                desc_y.set_pixel_format(metal::MTLPixelFormat::R8Unorm);
                desc_y.set_width(w as u64);
                desc_y.set_height(h as u64);
                desc_y.set_mipmap_level_count(1);
                desc_y.set_storage_mode(metal::MTLStorageMode::Shared);
                desc_y.set_usage(metal::MTLTextureUsage::ShaderRead);

                let desc_uv = metal::TextureDescriptor::new();
                desc_uv.set_texture_type(metal::MTLTextureType::D2);
                desc_uv.set_pixel_format(metal::MTLPixelFormat::RG8Unorm);
                desc_uv.set_width(cw as u64);
                desc_uv.set_height(ch as u64);
                desc_uv.set_mipmap_level_count(1);
                desc_uv.set_storage_mode(metal::MTLStorageMode::Shared);
                desc_uv.set_usage(metal::MTLTextureUsage::ShaderRead);

                let raw_dev_guard = hal_dev.raw_device().lock();
                let mtl_dev_ptr = raw_dev_guard.as_ptr() as *mut c_void;
                let raw_y = fn_new_tex(
                    mtl_dev_ptr,
                    sel_new,
                    desc_y.as_ptr() as *mut c_void,
                    iosurface_ptr,
                    0,
                );
                let raw_uv = fn_new_tex(
                    mtl_dev_ptr,
                    sel_new,
                    desc_uv.as_ptr() as *mut c_void,
                    iosurface_ptr,
                    1,
                );
                drop(raw_dev_guard);

                if raw_y.is_null() || raw_uv.is_null() {
                    if !raw_y.is_null() {
                        drop(metal::Texture::from_ptr(raw_y));
                    }
                    if !raw_uv.is_null() {
                        drop(metal::Texture::from_ptr(raw_uv));
                    }
                    return None;
                }

                let tex_y = metal::Texture::from_ptr(raw_y);
                let tex_uv = metal::Texture::from_ptr(raw_uv);
                let hal_y = wgpu_hal::metal::Device::texture_from_raw(
                    tex_y,
                    wgpu::TextureFormat::R8Unorm,
                    metal::MTLTextureType::D2,
                    1,
                    1,
                    wgpu_hal::CopyExtent {
                        width: w,
                        height: h,
                        depth: 1,
                    },
                );
                let hal_uv = wgpu_hal::metal::Device::texture_from_raw(
                    tex_uv,
                    wgpu::TextureFormat::Rg8Unorm,
                    metal::MTLTextureType::D2,
                    1,
                    1,
                    wgpu_hal::CopyExtent {
                        width: cw,
                        height: ch,
                        depth: 1,
                    },
                );
                Some((hal_y, hal_uv))
            })
        };

        let Some(Some((hal_y, hal_uv))) = hal_pair else {
            return false;
        };

        let y_tex = unsafe {
            device.create_texture_from_hal::<wgpu_hal::api::Metal>(
                hal_y,
                &wgpu::TextureDescriptor {
                    label: Some("iosurface_y"),
                    size: wgpu::Extent3d {
                        width: w,
                        height: h,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::R8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
            )
        };
        let uv_tex = unsafe {
            device.create_texture_from_hal::<wgpu_hal::api::Metal>(
                hal_uv,
                &wgpu::TextureDescriptor {
                    label: Some("iosurface_uv"),
                    size: wgpu::Extent3d {
                        width: cw,
                        height: ch,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rg8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
            )
        };

        let y_view = y_tex.create_view(&Default::default());
        let uv_view = uv_tex.create_view(&Default::default());
        let dummy_u = self.dummy_r8.create_view(&Default::default());
        let dummy_v = self.dummy_r8.create_view(&Default::default());

        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("pixel_mirror_iosurface_bg"),
            layout: &self.bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.uniform_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&y_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&uv_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&dummy_u),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(&dummy_v),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });

        self.tex_y = Some(y_tex);
        self.tex_uv = Some(uv_tex);
        self.tex_u = None;
        self.tex_v = None;
        self.retained_surface = Some(Arc::clone(surface));
        self.bind_group = Some(bg);
        self.cur_w = w;
        self.cur_h = h;
        self.cur_format = PixelFormat::Nv12;
        self.cur_full_range = surface.full_range();
        self.update_uniforms(queue, rot_quarter);
        ZERO_COPY_METAL_ACTIVE.store(true, Ordering::Relaxed);
        true
    }

    fn ensure_textures_and_upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &mut DecodedFrame,
        rot_quarter: u32,
    ) {
        #[cfg(target_os = "macos")]
        if let Some(surface) = frame.hw_surface.as_ref() {
            if self.try_bind_iosurface_metal(device, queue, surface, rot_quarter) {
                self.last_uploaded_seq = frame.seq_id;
                return;
            }
            let _ = frame.readback_cpu_planes();
        }

        ZERO_COPY_METAL_ACTIVE.store(false, Ordering::Relaxed);
        #[cfg(target_os = "macos")]
        {
            self.retained_surface = None;
        }

        let w = frame.width as u32;
        let h = frame.height as u32;
        if w == 0 || h == 0 {
            return;
        }
        let cw = ((w + 1) / 2).max(1);
        let ch = ((h + 1) / 2).max(1);

        if self.cur_w != w
            || self.cur_h != h
            || self.cur_format != frame.format
            || self.bind_group.is_none()
            || self.tex_y.is_none()
        {
            let y_tex = create_2d_texture(device, "yuv_y", w, h, wgpu::TextureFormat::R8Unorm);
            let y_view = y_tex.create_view(&Default::default());

            let (uv_tex, u_tex, v_tex) = match frame.format {
                PixelFormat::Nv12 => (
                    Some(create_2d_texture(device, "yuv_uv", cw, ch, wgpu::TextureFormat::Rg8Unorm)),
                    None,
                    None,
                ),
                PixelFormat::I420 => (
                    None,
                    Some(create_2d_texture(device, "yuv_u", cw, ch, wgpu::TextureFormat::R8Unorm)),
                    Some(create_2d_texture(device, "yuv_v", cw, ch, wgpu::TextureFormat::R8Unorm)),
                ),
            };

            let uv_view = uv_tex
                .as_ref()
                .unwrap_or(&self.dummy_rg8)
                .create_view(&Default::default());
            let u_view = u_tex
                .as_ref()
                .unwrap_or(&self.dummy_r8)
                .create_view(&Default::default());
            let v_view = v_tex
                .as_ref()
                .unwrap_or(&self.dummy_r8)
                .create_view(&Default::default());

            let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("pixel_mirror_yuv_bg"),
                layout: &self.bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.uniform_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&y_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&uv_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(&u_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::TextureView(&v_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                ],
            });

            self.tex_y = Some(y_tex);
            self.tex_uv = uv_tex;
            self.tex_u = u_tex;
            self.tex_v = v_tex;
            self.bind_group = Some(bg);
            self.cur_w = w;
            self.cur_h = h;
            self.cur_format = frame.format;
        }

        self.cur_full_range = frame.full_range;
        self.update_uniforms(queue, rot_quarter);

        if let Some(ty) = &self.tex_y {
            upload_plane(queue, ty, &frame.y_plane, w, h, w);
        }
        match frame.format {
            PixelFormat::Nv12 => {
                if let Some(tuv) = &self.tex_uv {
                    upload_plane(queue, tuv, &frame.uv_plane, cw, ch, cw * 2);
                }
            }
            PixelFormat::I420 => {
                if let Some(tu) = &self.tex_u {
                    upload_plane(queue, tu, &frame.uv_plane, cw, ch, cw);
                }
                if let Some(tv) = &self.tex_v {
                    upload_plane(queue, tv, &frame.v_plane, cw, ch, cw);
                }
            }
        }
        self.last_uploaded_seq = frame.seq_id;
    }
}

fn create_2d_texture(
    device: &wgpu::Device,
    label: &str,
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

fn upload_plane(queue: &wgpu::Queue, tex: &wgpu::Texture, data: &[u8], w: u32, h: u32, bytes_per_row: u32) {
    let needed = (bytes_per_row as usize).saturating_mul(h as usize);
    if data.len() < needed || needed == 0 {
        return;
    }
    queue.write_texture(
        wgpu::ImageCopyTexture {
            texture: tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &data[..needed],
        wgpu::ImageDataLayout {
            offset: 0,
            bytes_per_row: Some(bytes_per_row),
            rows_per_image: Some(h),
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
}

pub struct VideoPaintCallback {
    pub decoder: Arc<H264Decoder>,
    pub target_format: wgpu::TextureFormat,
    pub session_id: usize,
    pub rot_quarter: u8,
}

impl egui_wgpu::CallbackTrait for VideoPaintCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _screen_descriptor: &egui_wgpu::ScreenDescriptor,
        _egui_encoder: &mut wgpu::CommandEncoder,
        callback_resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        if callback_resources.get::<GpuVideoResources>().is_none() {
            callback_resources.insert(GpuVideoResources::new(device, self.target_format));
        }
        if let Some(res) = callback_resources.get_mut::<GpuVideoResources>() {
            if res.cur_session_id != self.session_id {
                res.cur_session_id = self.session_id;
                res.last_uploaded_seq = 0;
                res.bind_group = None;
                #[cfg(target_os = "macos")]
                {
                    res.retained_surface = None;
                }
                ZERO_COPY_METAL_ACTIVE.store(false, Ordering::Relaxed);
            }
            let rq = (self.rot_quarter & 3) as u32;
            if let Some(mut frame) = self.decoder.take_latest_if_newer(res.last_uploaded_seq) {
                res.ensure_textures_and_upload(device, queue, &mut frame, rq);
                self.decoder.recycle_frame(frame);
            } else if res.cur_rot_quarter != rq && res.bind_group.is_some() {
                res.update_uniforms(queue, rq);
            }
        }
        Vec::new()
    }

    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        render_pass: &mut wgpu::RenderPass<'static>,
        callback_resources: &egui_wgpu::CallbackResources,
    ) {
        if let Some(res) = callback_resources.get::<GpuVideoResources>() {
            if let Some(bg) = &res.bind_group {
                render_pass.set_pipeline(&res.pipeline);
                render_pass.set_bind_group(0, bg, &[]);
                render_pass.draw(0..3, 0..1);
            }
        }
    }
}

pub fn make_video_paint_callback(
    rect: egui::Rect,
    decoder: Arc<H264Decoder>,
    target_format: wgpu::TextureFormat,
    rot_quarter: u8,
) -> egui::PaintCallback {
    let session_id = decoder.session_id() as usize;
    egui_wgpu::Callback::new_paint_callback(
        rect,
        VideoPaintCallback {
            decoder,
            target_format,
            session_id,
            rot_quarter: rot_quarter & 3,
        },
    )
}
