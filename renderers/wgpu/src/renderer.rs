//! wgpu command recording for Phoenix frames.
//!
//! `GpuRenderer` owns the device, queue, pipelines and texture cache. It has
//! no window dependency, so the same code renders to a window surface
//! (`WgpuRenderer`) and to offscreen textures (`WgpuOffscreen`, used by tests
//! and golden-frame tools).

use std::collections::HashMap;
use std::sync::mpsc;

use bytemuck::{Pod, Zeroable};
use phoenix_backend::Renderer;
use phoenix_core::gfx::{Blend, Effect, Format, Frame, Texture, NO_EFFECT};

use crate::effects::compile_glsl;

const SHADER: &str = include_str!("shader.wgsl");
const OFFSCREEN_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// 16 params, one scalar stored in the `.x` lane of a `vec4` each.
const EFFECT_PARAMS_BYTES: u64 = 16 * 16;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuVertex {
    pos: [f32; 2],
    uv: [f32; 2],
    color: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Globals {
    canvas: [f32; 2],
    target: [f32; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct EffectKey {
    name: &'static str,
    ptr: usize,
    len: usize,
}

struct EffectPipelines {
    /// Kept alive for diagnostics/lifetime clarity; pipelines also retain it.
    _module: wgpu::ShaderModule,
    pipelines: [wgpu::RenderPipeline; 3],
}

#[allow(clippy::too_many_arguments)]
fn create_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    vertex_module: &wgpu::ShaderModule,
    vertex_entry: &str,
    fragment_module: &wgpu::ShaderModule,
    fragment_entry: &str,
    format: wgpu::TextureFormat,
    blend: Blend,
    label: &str,
) -> wgpu::RenderPipeline {
    let attributes = [
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x2,
            offset: 0,
            shader_location: 0,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x2,
            offset: 8,
            shader_location: 1,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x4,
            offset: 16,
            shader_location: 2,
        },
    ];
    let vertex_layout = wgpu::VertexBufferLayout {
        array_stride: core::mem::size_of::<GpuVertex>() as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &attributes,
    };
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: vertex_module,
            entry_point: Some(vertex_entry),
            compilation_options: Default::default(),
            buffers: &[Some(vertex_layout)],
        },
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
        fragment: Some(wgpu::FragmentState {
            module: fragment_module,
            entry_point: Some(fragment_entry),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(blend_state(blend)),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

type TextureKey = (usize, u16, u16, usize, u8);

struct CachedTexture {
    _texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
}

/// Maps a Phoenix renderer id to the wgpu backend mask.
pub(crate) fn backends_for(renderer: Renderer) -> Result<wgpu::Backends, String> {
    match renderer {
        Renderer::Vulkan => Ok(wgpu::Backends::VULKAN),
        Renderer::Dx12 => Ok(wgpu::Backends::DX12),
        Renderer::Metal => Ok(wgpu::Backends::METAL),
        Renderer::WgpuGl => Ok(wgpu::Backends::GL),
        Renderer::WebGpu => Ok(wgpu::Backends::BROWSER_WEBGPU),
        other => Err(format!(
            "renderer {other} is not handled by the wgpu backend"
        )),
    }
}

pub(crate) fn new_instance(renderer: Renderer) -> Result<wgpu::Instance, String> {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    desc.backends = backends_for(renderer)?;
    Ok(wgpu::Instance::new(desc))
}

pub(crate) fn request_device(
    adapter: &wgpu::Adapter,
) -> Result<(wgpu::Device, wgpu::Queue), String> {
    pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("phoenix-wgpu"),
        required_features: wgpu::Features::empty(),
        required_limits: wgpu::Limits::downlevel_defaults(),
        ..Default::default()
    }))
    .map_err(|error| format!("wgpu device request failed: {error}"))
}

fn blend_state(blend: Blend) -> wgpu::BlendState {
    let color = match blend {
        Blend::Mix => wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        },
        Blend::Add => wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        },
        Blend::Sub => wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::ReverseSubtract,
        },
    };
    // The software renderer keeps the canvas opaque (alpha 0xff). Do the same:
    // leave destination alpha untouched so a frame never becomes translucent.
    let alpha = wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::Zero,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    };
    wgpu::BlendState { color, alpha }
}

fn format_tag(format: Format) -> u8 {
    match format {
        Format::Rgba8Premul => 0,
        Format::A8 => 1,
        Format::Indexed8 => 2,
    }
}

/// Converts a core texture into tightly packed RGBA8 (premultiplied) bytes.
fn texture_to_rgba8(texture: &Texture<'_>) -> Result<Vec<u8>, String> {
    if !texture.is_valid() {
        return Err(format!(
            "wgpu backend: invalid texture ({}x{}, format {:?})",
            texture.w, texture.h, texture.format
        ));
    }
    let (w, h) = (texture.w as usize, texture.h as usize);
    let px = w * h;
    let data = texture.data;
    let mut out = Vec::with_capacity(px * 4);
    match texture.format {
        Format::Rgba8Premul => out.extend_from_slice(&data[..px * 4]),
        Format::A8 => {
            for &alpha in &data[..px] {
                out.extend_from_slice(&[alpha, alpha, alpha, alpha]);
            }
        }
        Format::Indexed8 => {
            let palette = &data[..phoenix_core::gfx::PALETTE_BYTES];
            let indices = &data[phoenix_core::gfx::PALETTE_BYTES..];
            let pitch = texture.pitch();
            for y in 0..h {
                let row = &indices[y * pitch..y * pitch + w];
                for &index in row {
                    let offset = index as usize * 4;
                    out.extend_from_slice(&palette[offset..offset + 4]);
                }
            }
        }
    }
    Ok(out)
}

/// GPU device state shared by the window backend and offscreen rendering.
pub(crate) struct GpuRenderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    target_format: wgpu::TextureFormat,
    vertex_shader: wgpu::ShaderModule,
    pipeline_layout: wgpu::PipelineLayout,
    params_layout: wgpu::BindGroupLayout,
    params_stride: u64,
    pipelines: [wgpu::RenderPipeline; 3],
    effect_pipelines: HashMap<EffectKey, EffectPipelines>,
    globals_buffer: wgpu::Buffer,
    globals_bind_group: wgpu::BindGroup,
    texture_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    white_bind_group: wgpu::BindGroup,
    textures: HashMap<TextureKey, CachedTexture>,
}

impl GpuRenderer {
    pub(crate) fn new(
        device: wgpu::Device,
        queue: wgpu::Queue,
        format: wgpu::TextureFormat,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("phoenix-wgpu-shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });

        let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("phoenix-wgpu-globals-layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let texture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("phoenix-wgpu-texture-layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let params_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("phoenix-wgpu-params-layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: wgpu::BufferSize::new(EFFECT_PARAMS_BYTES),
                },
                count: None,
            }],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("phoenix-wgpu-pipeline-layout"),
            bind_group_layouts: &[
                Some(&globals_layout),
                Some(&texture_layout),
                Some(&params_layout),
            ],
            immediate_size: 0,
        });

        let mut pipelines_vec = Vec::with_capacity(3);
        for (label, blend) in [
            ("phoenix-wgpu-mix", Blend::Mix),
            ("phoenix-wgpu-add", Blend::Add),
            ("phoenix-wgpu-sub", Blend::Sub),
        ] {
            pipelines_vec.push(create_pipeline(
                &device,
                &pipeline_layout,
                &shader,
                "vs_main",
                &shader,
                "fs_main",
                format,
                blend,
                label,
            ));
        }
        let pipelines: [wgpu::RenderPipeline; 3] = pipelines_vec
            .try_into()
            .map_err(|_| "invalid pipeline count".to_owned())
            .expect("three blend pipelines");
        let align = u64::from(device.limits().min_uniform_buffer_offset_alignment.max(1));
        let params_stride = EFFECT_PARAMS_BYTES.div_ceil(align) * align;

        let globals_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("phoenix-wgpu-globals"),
            size: core::mem::size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let globals_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("phoenix-wgpu-globals-bind-group"),
            layout: &globals_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: globals_buffer.as_entire_binding(),
            }],
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("phoenix-wgpu-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });

        // 1x1 opaque white texture used by untextured shapes.
        let white_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("phoenix-wgpu-white"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &white_texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &[255, 255, 255, 255],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4),
                rows_per_image: Some(1),
            },
            wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
        let white_view = white_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let white_bind_group = make_texture_bind_group(
            &device,
            &texture_layout,
            &sampler,
            &white_view,
            "phoenix-wgpu-white-bind-group",
        );

        Self {
            device,
            queue,
            target_format: format,
            vertex_shader: shader,
            pipeline_layout,
            params_layout,
            params_stride,
            pipelines,
            effect_pipelines: HashMap::new(),
            globals_buffer,
            globals_bind_group,
            texture_layout,
            sampler,
            white_bind_group,
            textures: HashMap::new(),
        }
    }

    fn ensure_effect_pipelines(&mut self, effect: &Effect) -> Result<EffectKey, String> {
        let key = EffectKey {
            name: effect.name,
            ptr: effect.glsl.as_ptr() as usize,
            len: effect.glsl.len(),
        };
        if self.effect_pipelines.contains_key(&key) {
            return Ok(key);
        }
        let wgsl = compile_glsl(effect.glsl, effect.name)?;
        let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let module = self
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("phoenix-wgpu-effect"),
                source: wgpu::ShaderSource::Wgsl(wgsl.into()),
            });
        let mut pipelines_vec = Vec::with_capacity(3);
        for (label, blend) in [
            ("phoenix-wgpu-effect-mix", Blend::Mix),
            ("phoenix-wgpu-effect-add", Blend::Add),
            ("phoenix-wgpu-effect-sub", Blend::Sub),
        ] {
            pipelines_vec.push(create_pipeline(
                &self.device,
                &self.pipeline_layout,
                &self.vertex_shader,
                "vs_main",
                &module,
                "main",
                self.target_format,
                blend,
                label,
            ));
        }
        let error = pollster::block_on(scope.pop());
        if let Some(error) = error {
            return Err(format!(
                "wgpu effect {:?}: pipeline creation failed: {error}",
                effect.name
            ));
        }
        let pipelines: [wgpu::RenderPipeline; 3] = pipelines_vec
            .try_into()
            .map_err(|_| format!("wgpu effect {:?}: invalid pipeline count", effect.name))?;
        self.effect_pipelines.insert(
            key,
            EffectPipelines {
                _module: module,
                pipelines,
            },
        );
        Ok(key)
    }

    pub(crate) fn device(&self) -> &wgpu::Device {
        &self.device
    }

    pub(crate) fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }

    fn upload_texture(&mut self, texture: &Texture<'_>) -> Result<(), String> {
        let key: TextureKey = (
            texture.key(),
            texture.w,
            texture.h,
            texture.data.len(),
            format_tag(texture.format),
        );
        if self.textures.contains_key(&key) {
            return Ok(());
        }
        let rgba = texture_to_rgba8(texture)?;
        let (w, h) = (u32::from(texture.w), u32::from(texture.h));
        let gpu_texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("phoenix-wgpu-texture"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &gpu_texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * 4),
                rows_per_image: Some(h),
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        let view = gpu_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = make_texture_bind_group(
            &self.device,
            &self.texture_layout,
            &self.sampler,
            &view,
            "phoenix-wgpu-texture-bind-group",
        );
        self.textures.insert(
            key,
            CachedTexture {
                _texture: gpu_texture,
                bind_group,
            },
        );
        Ok(())
    }

    fn texture_bind_group(&self, texture: Option<&Texture<'_>>) -> Option<&wgpu::BindGroup> {
        let Some(texture) = texture else {
            return Some(&self.white_bind_group);
        };
        let key: TextureKey = (
            texture.key(),
            texture.w,
            texture.h,
            texture.data.len(),
            format_tag(texture.format),
        );
        self.textures.get(&key).map(|cached| &cached.bind_group)
    }

    /// Records and submits one frame into `target_view`.
    pub(crate) fn render(
        &mut self,
        target_view: &wgpu::TextureView,
        target_width: u32,
        target_height: u32,
        frame: &Frame<'_, '_>,
        effects: &[Effect],
    ) -> Result<(), String> {
        let mut batch_effects: Vec<Option<EffectKey>> = vec![None; frame.batches.len()];
        for (index, batch) in frame.batches.iter().enumerate() {
            if batch.effect != NO_EFFECT {
                let effect = effects.get(batch.effect as usize - 1).ok_or_else(|| {
                    format!(
                        "wgpu backend: effect id {} is not defined ({} effect(s) supplied)",
                        batch.effect,
                        effects.len()
                    )
                })?;
                batch_effects[index] = Some(self.ensure_effect_pipelines(effect)?);
            }
            if let Some(texture) = batch.texture {
                if !texture.is_valid() {
                    return Err(format!(
                        "wgpu backend: invalid texture ({}x{}, format {:?})",
                        texture.w, texture.h, texture.format
                    ));
                }
                self.upload_texture(texture)?;
            }
        }

        let target = [frame.size.x.max(1.0), frame.size.y.max(1.0)];
        let globals = Globals {
            canvas: target,
            target: [target_width as f32, target_height as f32],
        };
        self.queue
            .write_buffer(&self.globals_buffer, 0, bytemuck::bytes_of(&globals));

        let drawable = !frame.vertices.is_empty()
            && !frame.indices.is_empty()
            && frame.batches.iter().any(|batch| batch.count > 0);

        let vertex_buffer = if drawable {
            let vertices: Vec<GpuVertex> = frame
                .vertices
                .iter()
                .map(|vertex| GpuVertex {
                    pos: vertex.pos,
                    uv: vertex.uv,
                    color: vertex.color,
                })
                .collect();
            let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("phoenix-wgpu-vertices"),
                size: (vertices.len() * core::mem::size_of::<GpuVertex>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.queue
                .write_buffer(&buffer, 0, bytemuck::cast_slice(&vertices));
            Some(buffer)
        } else {
            None
        };

        let index_buffer = if drawable {
            let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("phoenix-wgpu-indices"),
                size: core::mem::size_of_val(frame.indices) as u64,
                usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.queue
                .write_buffer(&buffer, 0, bytemuck::cast_slice(frame.indices));
            Some(buffer)
        } else {
            None
        };

        let (_params_buffer, params_bind_group) = if drawable {
            let stride = self.params_stride as usize;
            let mut data = vec![0u8; stride * frame.batches.len().max(1)];
            for (index, batch) in frame.batches.iter().enumerate() {
                let base = index * stride;
                for (slot, value) in batch.params.iter().enumerate() {
                    let offset = base + slot * 16;
                    data[offset..offset + 4].copy_from_slice(&value.to_ne_bytes());
                }
            }
            let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("phoenix-wgpu-effect-params"),
                size: data.len() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.queue.write_buffer(&buffer, 0, &data);
            let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("phoenix-wgpu-effect-params-bind-group"),
                layout: &self.params_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &buffer,
                        offset: 0,
                        size: Some(
                            wgpu::BufferSize::new(EFFECT_PARAMS_BYTES).expect("params size"),
                        ),
                    }),
                }],
            });
            (Some(buffer), Some(bind_group))
        } else {
            (None, None)
        };

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("phoenix-wgpu-encoder"),
            });

        {
            let color_attachment = Some(wgpu::RenderPassColorAttachment {
                view: target_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: 0.0,
                        g: 0.0,
                        b: 0.0,
                        a: 1.0,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            });
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("phoenix-wgpu-pass"),
                color_attachments: &[color_attachment],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });

            if let (Some(vertex_buffer), Some(index_buffer)) = (&vertex_buffer, &index_buffer) {
                pass.set_bind_group(0, &self.globals_bind_group, &[]);
                pass.set_vertex_buffer(0, vertex_buffer.slice(..));
                pass.set_index_buffer(index_buffer.slice(..), wgpu::IndexFormat::Uint32);

                let scale_x = target_width as f32 / target[0];
                let scale_y = target_height as f32 / target[1];
                let mut scissor: Option<(u32, u32, u32, u32)> = None;

                for (batch_index, batch) in frame.batches.iter().enumerate() {
                    if batch.count == 0 {
                        continue;
                    }
                    let pipeline_index = match batch.blend {
                        Blend::Mix => 0,
                        Blend::Add => 1,
                        Blend::Sub => 2,
                    };
                    let pipeline = match batch_effects[batch_index] {
                        Some(key) => {
                            let effect = self.effect_pipelines.get(&key).ok_or_else(|| {
                                "wgpu backend: effect pipeline disappeared".to_owned()
                            })?;
                            &effect.pipelines[pipeline_index]
                        }
                        None => &self.pipelines[pipeline_index],
                    };
                    pass.set_pipeline(pipeline);

                    let bind_group = self
                        .texture_bind_group(batch.texture)
                        .ok_or_else(|| "wgpu backend: texture was not uploaded".to_owned())?;
                    pass.set_bind_group(1, bind_group, &[]);
                    if let Some(params_bind_group) = &params_bind_group {
                        let offset = (batch_index as u64 * self.params_stride) as u32;
                        pass.set_bind_group(2, params_bind_group, &[offset]);
                    }

                    let wanted_scissor =
                        batch
                            .scissor
                            .map_or((0, 0, target_width, target_height), |s| {
                                let x0 = (s.x0 as f32 * scale_x)
                                    .floor()
                                    .clamp(0.0, target_width as f32)
                                    as u32;
                                let y0 = (s.y0 as f32 * scale_y)
                                    .floor()
                                    .clamp(0.0, target_height as f32)
                                    as u32;
                                let x1 = (s.x1 as f32 * scale_x)
                                    .ceil()
                                    .clamp(0.0, target_width as f32)
                                    as u32;
                                let y1 = (s.y1 as f32 * scale_y)
                                    .ceil()
                                    .clamp(0.0, target_height as f32)
                                    as u32;
                                (x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0))
                            });
                    let (x, y, width, height) = wanted_scissor;
                    if width == 0 || height == 0 {
                        continue;
                    }
                    if scissor != Some(wanted_scissor) {
                        pass.set_scissor_rect(x, y, width, height);
                        scissor = Some(wanted_scissor);
                    }

                    pass.draw_indexed(batch.first..batch.first + batch.count, 0, 0..1);
                }
            }
        }

        self.queue.submit(Some(encoder.finish()));
        Ok(())
    }
}

fn make_texture_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    view: &wgpu::TextureView,
    label: &str,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(label),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}

/// Offscreen wgpu renderer: renders a Phoenix frame into a texture and reads
/// the pixels back. Used by tests, golden-frame tools and thumbnails.
pub struct WgpuOffscreen {
    gpu: GpuRenderer,
    texture: wgpu::Texture,
    width: u32,
    height: u32,
}

impl WgpuOffscreen {
    /// Creates an offscreen target for the requested renderer backend.
    pub fn new(renderer: Renderer, width: u32, height: u32) -> Result<Self, String> {
        let width = width.max(1);
        let height = height.max(1);
        let instance = new_instance(renderer)?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: None,
            apply_limit_buckets: false,
        }))
        .map_err(|error| format!("no wgpu adapter for {renderer}: {error}"))?;
        let (device, queue) = request_device(&adapter)?;
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("phoenix-wgpu-offscreen"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: OFFSCREEN_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let gpu = GpuRenderer::new(device, queue, OFFSCREEN_FORMAT);
        Ok(Self {
            gpu,
            texture,
            width,
            height,
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// Renders one frame into the offscreen texture.
    pub fn render(&mut self, frame: &Frame<'_, '_>, effects: &[Effect]) -> Result<(), String> {
        let view = self
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        self.gpu
            .render(&view, self.width, self.height, frame, effects)
    }

    /// Reads back the last rendered frame as tightly packed RGBA8 pixels.
    pub fn read_pixels(&self) -> Result<Vec<u8>, String> {
        let bytes_per_row = (self.width * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
            * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let buffer = self.gpu.device().create_buffer(&wgpu::BufferDescriptor {
            label: Some("phoenix-wgpu-readback"),
            size: u64::from(bytes_per_row * self.height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder =
            self.gpu
                .device()
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("phoenix-wgpu-readback"),
                });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &self.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bytes_per_row),
                    rows_per_image: Some(self.height),
                },
            },
            wgpu::Extent3d {
                width: self.width,
                height: self.height,
                depth_or_array_layers: 1,
            },
        );
        self.gpu.queue().submit(Some(encoder.finish()));

        let slice = buffer.slice(..);
        let (sender, receiver) = mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = sender.send(result);
        });
        self.gpu
            .device()
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|error| format!("wgpu poll failed: {error}"))?;
        receiver
            .recv()
            .map_err(|_| "wgpu map callback dropped".to_owned())?
            .map_err(|error| format!("wgpu buffer map failed: {error}"))?;

        let data = slice
            .get_mapped_range()
            .map_err(|error| format!("wgpu mapped range failed: {error}"))?;
        let row_bytes = (self.width * 4) as usize;
        let mut out = Vec::with_capacity(row_bytes * self.height as usize);
        for row in 0..self.height {
            let start = (row * bytes_per_row) as usize;
            out.extend_from_slice(&data[start..start + row_bytes]);
        }
        drop(data);
        buffer.unmap();
        Ok(out)
    }
}
