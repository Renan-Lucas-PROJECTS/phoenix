//! wgpu renderer: one implementation for Vulkan, D3D12, Metal, GL/GLES and
//! (web targets) WebGPU.
//!
//! This crate is a pure [`RendererInstance`] provider (ADR 0001): it does not
//! know about SDL or any windowing library. When attached to a shell it asks
//! for [`Shell::window_handles`] and creates its own wgpu surface; the host
//! guarantees the shell outlives the renderer. It can also render offscreen
//! (`WgpuOffscreen`) without any shell at all, which keeps GPU tests possible
//! in CI.
//!
//! The frame path consumes the same `gfx::Frame` as the software renderer:
//! premultiplied vertex colors, textures (`Rgba8Premul`, `A8`, `Indexed8`
//! converted to RGBA8 on upload), `Mix`/`Add`/`Sub` blend modes, scissor
//! rectangles and `Effect` shaders are supported. Effect GLSL bodies are
//! translated to WGSL with naga and cached per effect; the 16 `u_p` parameters
//! are uploaded per batch through a dynamic uniform offset.
#![allow(unsafe_code)]

mod effects;
mod renderer;

use phoenix_backend::{Config, Effect, Frame, Renderer, RendererInstance, Shell, WindowHandles};

pub use renderer::WgpuOffscreen;

/// Graphics APIs this renderer supports at runtime on the current OS.
#[cfg(target_os = "windows")]
pub const SUPPORTED_RENDERERS: &[Renderer] = &[Renderer::Dx12, Renderer::Vulkan, Renderer::WgpuGl];

/// Graphics APIs this renderer supports at runtime on the current OS.
#[cfg(target_os = "macos")]
pub const SUPPORTED_RENDERERS: &[Renderer] = &[Renderer::Metal, Renderer::WgpuGl];

/// Graphics APIs this renderer supports at runtime on the current OS.
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub const SUPPORTED_RENDERERS: &[Renderer] = &[Renderer::Vulkan, Renderer::WgpuGl];

/// Preferred wgpu API for this OS.
pub fn default_renderer() -> Renderer {
    SUPPORTED_RENDERERS[0]
}

fn renderer_from_backend(backend: wgpu::Backend) -> Renderer {
    match backend {
        wgpu::Backend::Vulkan => Renderer::Vulkan,
        wgpu::Backend::Dx12 => Renderer::Dx12,
        wgpu::Backend::Metal => Renderer::Metal,
        wgpu::Backend::Gl => Renderer::WgpuGl,
        wgpu::Backend::BrowserWebGpu => Renderer::WebGpu,
        _ => Renderer::WgpuGl,
    }
}

fn format_backend(backend: wgpu::Backend) -> String {
    match backend {
        wgpu::Backend::Vulkan => "vulkan".to_owned(),
        wgpu::Backend::Dx12 => "dx12".to_owned(),
        wgpu::Backend::Metal => "metal".to_owned(),
        wgpu::Backend::Gl => "gl".to_owned(),
        wgpu::Backend::BrowserWebGpu => "webgpu".to_owned(),
        other => format!("{other:?}"),
    }
}

/// Creates a wgpu surface from a shell's raw window/display handles.
///
/// # Safety
/// The shell that produced `handles` must outlive the returned surface. The
/// host owns the shell next to the renderer and drops the renderer first.
fn create_surface(
    instance: &wgpu::Instance,
    handles: WindowHandles,
) -> Result<wgpu::Surface<'static>, String> {
    // SAFETY: the caller (Host / WgpuRenderer::open contract) keeps the shell
    // alive while the renderer exists and drops the renderer before the shell,
    // so the native window outlives this surface.
    let surface: wgpu::Surface<'static> = unsafe {
        instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
            raw_display_handle: Some(handles.display),
            raw_window_handle: handles.window,
        })
    }
    .map_err(|error| format!("wgpu surface creation failed: {error}"))?;
    Ok(surface)
}

/// Windowed wgpu renderer attached to a shell.
pub struct WgpuRenderer {
    // The surface must be dropped before the shell that owns the window; the
    // host keeps this renderer alive for no longer than the shell.
    surface: wgpu::Surface<'static>,
    surface_config: wgpu::SurfaceConfiguration,
    gpu: renderer::GpuRenderer,
    pending_frame: Option<wgpu::SurfaceTexture>,
    active_renderer: Renderer,
    adapter_name: String,
}

impl WgpuRenderer {
    /// Opens a wgpu renderer for `renderer` on a windowed `shell`.
    pub fn open(renderer: Renderer, shell: &dyn Shell, config: &Config) -> Result<Self, String> {
        if !SUPPORTED_RENDERERS.contains(&renderer) {
            let supported: Vec<&str> = SUPPORTED_RENDERERS.iter().map(|r| r.id()).collect();
            return Err(format!(
                "wgpu renderer does not support {renderer} on this OS (supported: {})",
                supported.join(", ")
            ));
        }
        let handles = shell.window_handles().ok_or_else(|| {
            "wgpu renderer needs a windowed shell (this shell exposes no window handles)".to_owned()
        })?;
        let instance = renderer::new_instance(renderer)?;
        let surface = create_surface(&instance, handles)?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: Some(&surface),
            apply_limit_buckets: false,
        }))
        .map_err(|error| format!("no wgpu adapter for {renderer}: {error}"))?;
        let info = adapter.get_info();
        let active_renderer = renderer_from_backend(info.backend);
        let (device, queue) = renderer::request_device(&adapter)?;

        let (width, height) = shell.size();
        let (width, height) = (width.max(1), height.max(1));
        let caps = surface.get_capabilities(&adapter);
        // Prefer a non-sRGB swapchain so shader values match the software
        // renderer instead of receiving an extra linear->sRGB encoding.
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|format| {
                !matches!(
                    format,
                    wgpu::TextureFormat::Bgra8UnormSrgb | wgpu::TextureFormat::Rgba8UnormSrgb
                )
            })
            .or_else(|| caps.formats.first().copied())
            .ok_or_else(|| format!("wgpu surface has no formats for renderer {renderer}"))?;
        let mut surface_config = surface
            .get_default_config(&adapter, width, height)
            .ok_or_else(|| format!("adapter does not support the window surface ({renderer})"))?;
        surface_config.format = format;
        surface_config.present_mode = if config.vsync {
            wgpu::PresentMode::AutoVsync
        } else {
            wgpu::PresentMode::AutoNoVsync
        };
        surface.configure(&device, &surface_config);

        let gpu = renderer::GpuRenderer::new(device, queue, format);
        Ok(Self {
            surface,
            surface_config,
            gpu,
            pending_frame: None,
            active_renderer,
            adapter_name: format!("{} ({})", info.name, format_backend(info.backend)),
        })
    }

    /// Adapter name and wgpu backend in use (diagnostics).
    pub fn adapter_name(&self) -> &str {
        &self.adapter_name
    }
}

impl RendererInstance for WgpuRenderer {
    fn renderer(&self) -> Renderer {
        self.active_renderer
    }

    fn render(
        &mut self,
        shell: &mut dyn Shell,
        frame: &Frame<'_, '_>,
        effects: &[Effect],
    ) -> Result<(), String> {
        let size = shell.size();
        if size.0 == 0 || size.1 == 0 {
            return Ok(());
        }
        if (size.0, size.1) != (self.surface_config.width, self.surface_config.height) {
            self.surface_config.width = size.0;
            self.surface_config.height = size.1;
            self.surface
                .configure(self.gpu.device(), &self.surface_config);
        }

        let texture = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(texture)
            | wgpu::CurrentSurfaceTexture::Suboptimal(texture) => texture,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface
                    .configure(self.gpu.device(), &self.surface_config);
                return Ok(());
            }
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                return Ok(());
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                return Err("wgpu surface validation error".to_owned());
            }
        };
        let view = texture
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        self.gpu.render(
            &view,
            self.surface_config.width,
            self.surface_config.height,
            frame,
            effects,
        )?;
        self.pending_frame = Some(texture);
        Ok(())
    }

    fn present(&mut self, _shell: &mut dyn Shell) -> Result<(), String> {
        if let Some(texture) = self.pending_frame.take() {
            self.gpu.queue().present(texture);
        }
        Ok(())
    }

    fn set_vsync(&mut self, on: bool) -> Result<(), String> {
        self.surface_config.present_mode = if on {
            wgpu::PresentMode::AutoVsync
        } else {
            wgpu::PresentMode::AutoNoVsync
        };
        self.surface
            .configure(self.gpu.device(), &self.surface_config);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use phoenix_core::alloc::FixedBufferAllocator;
    use phoenix_core::color::{rgb, rgba, Color};
    use phoenix_core::geom::{rect, v2, Xform};
    use phoenix_core::gfx::{DrawList, Format, Texture};

    fn open_offscreen(width: u32, height: u32) -> Option<WgpuOffscreen> {
        for &renderer in SUPPORTED_RENDERERS {
            match WgpuOffscreen::new(renderer, width, height) {
                Ok(offscreen) => return Some(offscreen),
                Err(error) => eprintln!("wgpu: renderer {renderer} unavailable: {error}"),
            }
        }
        None
    }

    fn pixel(pixels: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
        let index = ((y * width + x) * 4) as usize;
        [
            pixels[index],
            pixels[index + 1],
            pixels[index + 2],
            pixels[index + 3],
        ]
    }

    fn approx(actual: [u8; 4], expected: [u8; 4], tolerance: u8) {
        for channel in 0..4 {
            assert!(
                actual[channel].abs_diff(expected[channel]) <= tolerance,
                "expected {expected:?}, got {actual:?}"
            );
        }
    }

    #[test]
    fn offscreen_renders_shapes_blends_and_textures() {
        let Some(mut offscreen) = open_offscreen(32, 32) else {
            eprintln!("skipping wgpu offscreen test: no adapter available");
            return;
        };

        static TEX_DATA: [u8; 4] = [0, 0, 255, 255];
        let texture = Texture::new(1, 1, Format::Rgba8Premul, &TEX_DATA);
        let mut mem = vec![0u8; 1 << 18];
        let fba = FixedBufferAllocator::new(&mut mem);
        let mut dl = DrawList::new(&fba, v2(32.0, 32.0));
        dl.rect(rect(0.0, 0.0, 32.0, 32.0), Color::BLACK);
        dl.rect(rect(2.0, 2.0, 8.0, 8.0), rgb(1.0, 0.0, 0.0));
        dl.rect(rect(16.0, 2.0, 8.0, 8.0), rgba(0.0, 0.0, 1.0, 0.5));
        dl.image(
            &texture,
            texture.full(),
            Xform::translation(v2(0.0, 16.0)),
            v2(8.0, 8.0),
            Color::WHITE,
        );
        offscreen.render(&dl.frame(), &[]).expect("render");
        let pixels = offscreen.read_pixels().expect("readback");

        approx(pixel(&pixels, 32, 6, 6), [255, 0, 0, 255], 2);
        approx(pixel(&pixels, 32, 20, 6), [0, 0, 128, 255], 3);
        approx(pixel(&pixels, 32, 4, 20), [0, 0, 255, 255], 2);
        approx(pixel(&pixels, 32, 30, 30), [0, 0, 0, 255], 1);
    }

    #[test]
    fn offscreen_works_with_every_available_renderer() {
        let mut tested = 0;
        for &renderer in SUPPORTED_RENDERERS {
            let Ok(mut offscreen) = WgpuOffscreen::new(renderer, 8, 8) else {
                continue;
            };
            let mut mem = vec![0u8; 1 << 14];
            let fba = FixedBufferAllocator::new(&mut mem);
            let mut dl = DrawList::new(&fba, v2(8.0, 8.0));
            dl.rect(rect(0.0, 0.0, 8.0, 8.0), Color::BLACK);
            dl.rect(rect(0.0, 0.0, 8.0, 8.0), rgb(0.0, 1.0, 0.0));
            offscreen.render(&dl.frame(), &[]).expect("render");
            let pixels = offscreen.read_pixels().expect("readback");
            approx(pixel(&pixels, 8, 4, 4), [0, 255, 0, 255], 2);
            tested += 1;
        }
        if tested == 0 {
            eprintln!("skipping wgpu backend test: no renderer adapter available");
        }
    }

    #[test]
    fn unsupported_renderer_is_rejected() {
        let error = WgpuOffscreen::new(Renderer::Software, 8, 8)
            .err()
            .expect("software is not a wgpu renderer");
        assert!(error.contains("not handled by the wgpu backend"), "{error}");
    }

    fn ignore_soft(
        _: &phoenix_core::gfx::Fragment,
        _: &[f32; phoenix_core::gfx::PARAMS],
    ) -> phoenix_core::color::Premul {
        phoenix_core::color::Premul {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.0,
        }
    }

    static EFFECTS: [Effect; 3] = [
        Effect {
            name: "solid",
            glsl: r#"
vec4 effect(vec2 uv, vec2 pos, vec4 color, vec4 tex) {
    return vec4(u_p[0], u_p[1], u_p[2], 1.0);
}
"#,
            soft: ignore_soft,
        },
        Effect {
            name: "gradient",
            glsl: r#"
vec4 effect(vec2 uv, vec2 pos, vec4 color, vec4 tex) {
    float a = (1.0 - smoothstep(u_p[3], u_p[4], pow(uv.x, u_p[6]))) * u_p[5];
    return vec4(vec3(u_p[0], u_p[1], u_p[2]) * a, a);
}
"#,
            soft: ignore_soft,
        },
        Effect {
            name: "position",
            glsl: r#"
vec4 effect(vec2 uv, vec2 pos, vec4 color, vec4 tex) {
    return vec4(pos.x / u_p[0], pos.y / u_p[1], 0.0, 1.0);
}
"#,
            soft: ignore_soft,
        },
    ];

    fn effect_params(values: &[f32]) -> [f32; phoenix_core::gfx::PARAMS] {
        let mut params = [0.0; phoenix_core::gfx::PARAMS];
        for (slot, value) in params.iter_mut().zip(values) {
            *slot = *value;
        }
        params
    }

    #[test]
    fn offscreen_applies_effect_glsl_and_per_batch_params() {
        let Some(mut offscreen) = open_offscreen(16, 8) else {
            eprintln!("skipping wgpu effect test: no adapter available");
            return;
        };
        let mut mem = vec![0u8; 1 << 16];
        let fba = FixedBufferAllocator::new(&mut mem);
        let mut dl = DrawList::new(&fba, v2(16.0, 8.0));
        dl.rect(rect(0.0, 0.0, 16.0, 8.0), Color::BLACK);
        dl.set_effect(1, effect_params(&[1.0, 0.0, 0.0]));
        dl.rect(rect(0.0, 0.0, 8.0, 8.0), Color::WHITE);
        dl.set_effect(1, effect_params(&[0.0, 1.0, 0.0]));
        dl.rect(rect(8.0, 0.0, 8.0, 8.0), Color::WHITE);
        offscreen.render(&dl.frame(), &EFFECTS).expect("render");
        let pixels = offscreen.read_pixels().expect("readback");
        approx(pixel(&pixels, 16, 2, 4), [255, 0, 0, 255], 2);
        approx(pixel(&pixels, 16, 14, 4), [0, 255, 0, 255], 2);
    }

    #[test]
    fn offscreen_effect_uv_and_logical_position_match_contract() {
        let Some(mut offscreen) = open_offscreen(16, 8) else {
            eprintln!("skipping wgpu effect test: no adapter available");
            return;
        };
        let mut mem = vec![0u8; 1 << 16];
        let fba = FixedBufferAllocator::new(&mut mem);
        let mut dl = DrawList::new(&fba, v2(16.0, 8.0));
        dl.rect(rect(0.0, 0.0, 16.0, 8.0), Color::BLACK);
        dl.set_effect(2, effect_params(&[1.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0]));
        dl.rect(rect(0.0, 0.0, 16.0, 8.0), Color::WHITE);
        offscreen.render(&dl.frame(), &EFFECTS).expect("render");
        let pixels = offscreen.read_pixels().expect("readback");
        let left = pixel(&pixels, 16, 0, 4);
        let right = pixel(&pixels, 16, 15, 4);
        assert!(left[0] > 230, "left should be bright at uv.x ~ 0: {left:?}");
        assert!(right[0] < 25, "right should be dark at uv.x ~ 1: {right:?}");

        let mut dl = DrawList::new(&fba, v2(16.0, 8.0));
        dl.rect(rect(0.0, 0.0, 16.0, 8.0), Color::BLACK);
        dl.set_effect(3, effect_params(&[16.0, 8.0]));
        dl.rect(rect(0.0, 0.0, 16.0, 8.0), Color::WHITE);
        offscreen.render(&dl.frame(), &EFFECTS).expect("render");
        let pixels = offscreen.read_pixels().expect("readback");
        approx(pixel(&pixels, 16, 0, 0), [8, 16, 0, 255], 3);
        approx(pixel(&pixels, 16, 15, 7), [247, 239, 0, 255], 4);
    }

    #[test]
    fn offscreen_reports_missing_and_invalid_effects() {
        let Some(mut offscreen) = open_offscreen(8, 8) else {
            eprintln!("skipping wgpu effect test: no adapter available");
            return;
        };
        let mut mem = vec![0u8; 1 << 14];
        let fba = FixedBufferAllocator::new(&mut mem);
        let mut dl = DrawList::new(&fba, v2(8.0, 8.0));
        dl.set_effect(9, effect_params(&[]));
        dl.rect(rect(0.0, 0.0, 8.0, 8.0), Color::WHITE);
        let error = offscreen
            .render(&dl.frame(), &EFFECTS)
            .expect_err("unknown effect id must fail");
        assert!(error.contains("effect id 9"), "unexpected: {error}");

        let broken = [Effect {
            name: "broken",
            glsl: "vec4 effect(vec2 uv, vec2 pos, vec4 color, vec4 tex) { return nope; }",
            soft: ignore_soft,
        }];
        let mut dl = DrawList::new(&fba, v2(8.0, 8.0));
        dl.set_effect(1, effect_params(&[]));
        dl.rect(rect(0.0, 0.0, 8.0, 8.0), Color::WHITE);
        let error = offscreen
            .render(&dl.frame(), &broken)
            .expect_err("invalid GLSL must fail");
        assert!(error.contains("broken"), "unexpected: {error}");
        assert!(error.contains("GLSL parse"), "unexpected: {error}");
    }
}
