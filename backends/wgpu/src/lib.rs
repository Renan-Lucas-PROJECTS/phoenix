//! Phoenix backend: SDL3 window/input + wgpu renderer.
//!
//! One windowing backend can target several graphics APIs through wgpu:
//! `Vulkan`, `Dx12`, `Metal` and `WgpuGl` (OpenGL/GLES). The active renderer
//! can be chosen when opening (`open_with`) and switched at runtime
//! (`set_renderer`) without recreating the window.
//!
//! The frame path consumes the same `gfx::Frame` as the software renderer:
//! premultiplied vertex colors, textures (`Rgba8Premul`, `A8`, `Indexed8`
//! converted to RGBA8 on upload), `Mix`/`Add`/`Sub` blend modes and scissor
//! rectangles are supported. `Effect` shaders are not implemented yet and
//! return an explicit error instead of rendering incorrectly.
//!
//! `WgpuOffscreen` uses the same device code without a window and reads the
//! result back as RGBA8, which keeps golden-frame tests possible in CI.
#![allow(unsafe_code)]

mod audio;
mod renderer;

use phoenix_backend::{Config, Effect, Frame, Renderer, Video};
use phoenix_core::geom::{v2, Vec2};
use phoenix_core::input::{Input, Key};
use sdl3::event::{Event, WindowEvent};
use sdl3::keyboard::Keycode;

pub use audio::{SdlAudio, SdlAudioFactory};
pub use renderer::WgpuOffscreen;

/// Graphics APIs this backend supports at runtime on the current OS.
#[cfg(target_os = "windows")]
pub const SUPPORTED_RENDERERS: &[Renderer] = &[Renderer::Dx12, Renderer::Vulkan, Renderer::WgpuGl];

/// Graphics APIs this backend supports at runtime on the current OS.
#[cfg(target_os = "macos")]
pub const SUPPORTED_RENDERERS: &[Renderer] = &[Renderer::Metal, Renderer::WgpuGl];

/// Graphics APIs this backend supports at runtime on the current OS.
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub const SUPPORTED_RENDERERS: &[Renderer] = &[Renderer::Vulkan, Renderer::WgpuGl];

/// Preferred renderer for this OS.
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

/// Creates a wgpu surface from SDL3's raw window/display handles.
///
/// # Safety
/// The window must outlive the returned surface. `WgpuVideo` declares the
/// `surface` field before `window`, so the surface is dropped first.
fn create_surface(
    instance: &wgpu::Instance,
    window: &sdl3::video::Window,
) -> Result<wgpu::Surface<'static>, String> {
    use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
    let window_handle = window
        .window_handle()
        .map_err(|error| format!("SDL window handle: {error}"))?;
    let display_handle = window
        .display_handle()
        .map_err(|error| format!("SDL display handle: {error}"))?;
    // SAFETY: the returned surface only stores raw handles copied from the SDL
    // window. `WgpuVideo` keeps the window alive and drops `surface` before
    // `window` (field declaration order), satisfying the wgpu contract.
    let surface: wgpu::Surface<'static> = unsafe {
        instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
            raw_display_handle: Some(display_handle.as_raw()),
            raw_window_handle: window_handle.as_raw(),
        })
    }
    .map_err(|error| format!("wgpu surface creation failed: {error}"))?;
    Ok(surface)
}

struct GpuParts {
    surface: wgpu::Surface<'static>,
    surface_config: wgpu::SurfaceConfiguration,
    gpu: renderer::GpuRenderer,
    active_renderer: Renderer,
    adapter_name: String,
}

fn create_gpu_parts(
    window: &sdl3::video::Window,
    config: &Config,
    renderer: Renderer,
) -> Result<GpuParts, String> {
    let instance = renderer::new_instance(renderer)?;
    let surface = create_surface(&instance, window)?;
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

    let size = window.size_in_pixels();
    let (width, height) = (size.0.max(1), size.1.max(1));
    let caps = surface.get_capabilities(&adapter);
    // Prefer a non-sRGB swapchain so shader values match the software renderer
    // byte-for-byte instead of receiving an extra linear->sRGB encoding.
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
    Ok(GpuParts {
        surface,
        surface_config,
        gpu,
        active_renderer,
        adapter_name: format!("{} ({})", info.name, format_backend(info.backend)),
    })
}

/// SDL3 window + wgpu surface backend.
pub struct WgpuVideo {
    // Drop order matters: the surface must be dropped before the SDL window.
    surface: wgpu::Surface<'static>,
    window: sdl3::video::Window,
    gpu: renderer::GpuRenderer,
    surface_config: wgpu::SurfaceConfiguration,
    pending_frame: Option<wgpu::SurfaceTexture>,
    active_renderer: Renderer,
    adapter_name: String,
    config: Config,
    event_pump: sdl3::EventPump,
    _sdl: sdl3::Sdl,
}

impl WgpuVideo {
    /// Opens the window with this OS's preferred renderer.
    pub fn open(config: &Config) -> Result<Self, String> {
        Self::open_with(config, default_renderer())
    }

    /// Opens the window and creates a wgpu device for `renderer`.
    pub fn open_with(config: &Config, renderer: Renderer) -> Result<Self, String> {
        if !SUPPORTED_RENDERERS.contains(&renderer) {
            let supported: Vec<&str> = SUPPORTED_RENDERERS.iter().map(|r| r.id()).collect();
            return Err(format!(
                "wgpu backend does not support renderer {renderer} on this OS (supported: {})",
                supported.join(", ")
            ));
        }

        let sdl = sdl3::init().map_err(|error| format!("SDL init failed: {error}"))?;
        let video = sdl
            .video()
            .map_err(|error| format!("SDL video subsystem failed: {error}"))?;
        let mut window = video
            .window(&config.title, config.width.max(1), config.height.max(1))
            .resizable()
            .build()
            .map_err(|error| format!("SDL window creation failed: {error}"))?;
        if config.fullscreen {
            window
                .set_fullscreen(true)
                .map_err(|error| format!("SDL fullscreen failed: {error}"))?;
        }

        let parts = create_gpu_parts(&window, config, renderer)?;
        let event_pump = sdl
            .event_pump()
            .map_err(|error| format!("SDL event pump failed: {error}"))?;

        Ok(Self {
            surface: parts.surface,
            window,
            gpu: parts.gpu,
            surface_config: parts.surface_config,
            pending_frame: None,
            active_renderer: parts.active_renderer,
            adapter_name: parts.adapter_name,
            config: config.clone(),
            event_pump,
            _sdl: sdl,
        })
    }

    /// Adapter name and wgpu backend in use (diagnostics).
    pub fn adapter_name(&self) -> &str {
        &self.adapter_name
    }

    /// Logical canvas size used for pointer scaling.
    fn pointer_scale(&self) -> Vec2 {
        let size = self.window.size_in_pixels();
        let (lw, lh) = (
            self.config.logical.0.max(1.0),
            self.config.logical.1.max(1.0),
        );
        v2(lw / size.0.max(1) as f32, lh / size.1.max(1) as f32)
    }
}

fn map_keycode(keycode: Keycode) -> Option<Key> {
    use Keycode as K;
    Some(match keycode {
        K::Escape => Key::Escape,
        K::Return => Key::Enter,
        K::Space => Key::Space,
        K::Up => Key::Up,
        K::Down => Key::Down,
        K::Left => Key::Left,
        K::Right => Key::Right,
        K::Tab => Key::Tab,
        K::Backspace => Key::Backspace,
        K::A => Key::A,
        K::S => Key::S,
        K::D => Key::D,
        K::W => Key::W,
        K::R => Key::R,
        K::F => Key::F,
        K::H => Key::H,
        K::J => Key::J,
        K::K => Key::K,
        K::L => Key::L,
        K::G => Key::G,
        K::E => Key::E,
        K::Q => Key::Q,
        K::Z => Key::Z,
        K::V => Key::V,
        K::X => Key::X,
        K::C => Key::C,
        K::_1 => Key::Num1,
        K::_2 => Key::Num2,
        K::_3 => Key::Num3,
        K::_4 => Key::Num4,
        K::_5 => Key::Num5,
        K::_6 => Key::Num6,
        K::_7 => Key::Num7,
        K::_8 => Key::Num8,
        K::_9 => Key::Num9,
        K::F1 => Key::F1,
        K::F2 => Key::F2,
        K::F3 => Key::F3,
        K::F4 => Key::F4,
        K::F5 => Key::F5,
        K::F6 => Key::F6,
        K::F7 => Key::F7,
        K::F8 => Key::F8,
        K::F9 => Key::F9,
        K::F10 => Key::F10,
        K::F11 => Key::F11,
        K::F12 => Key::F12,
        _ => return None,
    })
}

impl Video for WgpuVideo {
    fn poll(&mut self, input: &mut Input) {
        input.nstamps = 0;
        input.any_press = false;
        input.wheel = 0.0;
        input.typed_len = 0;
        input.erase = 0;
        input.play.look_mouse = Vec2::ZERO;
        input.play.slot = -1;
        input.play.cycle = 0;

        let scale = self.pointer_scale();
        for event in self.event_pump.poll_iter() {
            match event {
                Event::Quit { .. } => {
                    input.quit_requested = true;
                }
                Event::Window {
                    win_event: WindowEvent::CloseRequested,
                    ..
                } => {
                    input.quit_requested = true;
                }
                Event::KeyDown {
                    keycode, repeat, ..
                } => {
                    if let Some(key) = keycode.and_then(map_keycode) {
                        input.keys[key as usize] = true;
                        if !repeat {
                            input.any_press = true;
                        }
                        if key == Key::Backspace {
                            input.erase = input.erase.saturating_add(1);
                        }
                    }
                }
                Event::KeyUp { keycode, .. } => {
                    if let Some(key) = keycode.and_then(map_keycode) {
                        input.keys[key as usize] = false;
                    }
                }
                Event::TextInput { text, .. } => {
                    input.push_typed(&text);
                }
                Event::MouseMotion { x, y, .. } => {
                    input.pointer = v2(x * scale.x, y * scale.y);
                    input.pointer_valid = true;
                }
                Event::MouseButtonDown {
                    mouse_btn, x, y, ..
                } => {
                    if let Some(slot) = mouse_button_slot(mouse_btn) {
                        input.buttons[slot] = true;
                    }
                    input.pointer = v2(x * scale.x, y * scale.y);
                    input.pointer_valid = true;
                }
                Event::MouseButtonUp {
                    mouse_btn, x, y, ..
                } => {
                    if let Some(slot) = mouse_button_slot(mouse_btn) {
                        input.buttons[slot] = false;
                    }
                    input.pointer = v2(x * scale.x, y * scale.y);
                    input.pointer_valid = true;
                }
                Event::MouseWheel { y, .. } => {
                    input.wheel += y;
                }
                _ => {}
            }
        }
    }

    fn render(&mut self, frame: &Frame<'_, '_>, effects: &[Effect]) -> Result<(), String> {
        let size = self.window.size_in_pixels();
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

    fn present(&mut self) -> Result<(), String> {
        if let Some(texture) = self.pending_frame.take() {
            self.gpu.queue().present(texture);
        }
        Ok(())
    }

    fn size(&self) -> (u32, u32) {
        let size = self.window.size_in_pixels();
        (size.0.max(1), size.1.max(1))
    }

    fn set_fullscreen(&mut self, on: bool) -> Result<(), String> {
        self.window
            .set_fullscreen(on)
            .map_err(|error| format!("SDL fullscreen failed: {error}"))
    }

    fn title(&self) -> &str {
        &self.config.title
    }

    fn renderer(&self) -> Renderer {
        self.active_renderer
    }

    fn supported_renderers(&self) -> &'static [Renderer] {
        SUPPORTED_RENDERERS
    }

    fn set_renderer(&mut self, renderer: Renderer) -> Result<(), String> {
        if !SUPPORTED_RENDERERS.contains(&renderer) {
            let supported: Vec<&str> = SUPPORTED_RENDERERS.iter().map(|r| r.id()).collect();
            return Err(format!(
                "wgpu backend does not support renderer {renderer} on this OS (supported: {})",
                supported.join(", ")
            ));
        }
        if renderer == self.active_renderer {
            return Ok(());
        }
        self.pending_frame = None;
        let parts = create_gpu_parts(&self.window, &self.config, renderer)?;
        self.surface = parts.surface;
        self.surface_config = parts.surface_config;
        self.gpu = parts.gpu;
        self.active_renderer = parts.active_renderer;
        self.adapter_name = parts.adapter_name;
        Ok(())
    }

    fn set_vsync(&mut self, on: bool) -> Result<(), String> {
        self.config.vsync = on;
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

fn mouse_button_slot(button: sdl3::mouse::MouseButton) -> Option<usize> {
    match button {
        sdl3::mouse::MouseButton::Left => Some(0),
        sdl3::mouse::MouseButton::Right => Some(1),
        sdl3::mouse::MouseButton::Middle => Some(2),
        _ => None,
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
        // 50% blue over black: premultiplied (0, 0, 0.5, 0.5) -> ~128 blue.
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
}
