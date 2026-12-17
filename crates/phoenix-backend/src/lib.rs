//! The tiny contract every Phoenix backend implements.
//!
//! Derived from Vigia's `vigia-backend`: a backend is a **video output**
//! ([`Video`]) and/or an **audio device** ([`Audio`]). Input is part of
//! [`Video::poll`] because it comes from the same window/event source. Nothing
//! here knows about SDL, wgpu, fbdev, Android or a console SDK: adding a
//! backend is implementing these methods in a new crate.
//!
//! ```text
//! game -> DrawList -> Frame -> dyn Video::render -> backend
//!                   input::Input <- dyn Video::poll
//!                   Mixer -> dyn Audio
//! ```
//!
//! The core stays `no_std`; this crate is the host-side boundary.

pub use phoenix_core;
pub use phoenix_core::gfx::{Effect, Frame};
pub use phoenix_core::input::Input;

use std::fmt;

/// Window / output configuration shared by every video backend.
#[derive(Clone, Debug)]
pub struct Config {
    pub title: String,
    /// Initial window size (backend may ignore for headless/fb/console).
    pub width: u32,
    pub height: u32,
    /// Logical canvas the game draws into (e.g. 320x240 or 1280x720).
    pub logical: (f32, f32),
    /// Window/canvas scale.
    pub scale: f32,
    pub fullscreen: bool,
    pub vsync: bool,
}

impl Config {
    pub fn new(title: impl Into<String>, logical: (f32, f32)) -> Config {
        Config {
            title: title.into(),
            width: logical.0 as u32,
            height: logical.1 as u32,
            logical,
            scale: 1.0,
            fullscreen: false,
            vsync: true,
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Config::new("Phoenix", (1280.0, 720.0))
    }
}

/// A window/display that consumes a finished [`Frame`].
pub trait Video {
    /// Drains OS events into `input` (keys, pads, mouse, quit).
    fn poll(&mut self, input: &mut Input);

    /// Draws one frame into the backend's internal target.
    fn render(&mut self, frame: &Frame<'_, '_>, effects: &[Effect]) -> Result<(), String>;

    /// Presents the last rendered frame.
    fn present(&mut self) -> Result<(), String>;

    /// Drawable size in pixels (may differ from the logical canvas).
    fn size(&self) -> (u32, u32);

    fn set_fullscreen(&mut self, _on: bool) -> Result<(), String> {
        Ok(())
    }

    fn title(&self) -> &str {
        ""
    }

    /// Reads the last frame back as 0xAARRGGBB pixels (headless captures).
    fn capture(&mut self) -> Option<(Vec<u32>, u32, u32)> {
        None
    }

    /// Renderer this backend is currently using.
    fn renderer(&self) -> Renderer {
        Renderer::Software
    }

    /// Renderers this backend supports at runtime. Backends with more than one
    /// renderer (for example SDL3 with OpenGL + Software, or wgpu with
    /// Vulkan/D3D12/Metal) override this and [`Video::set_renderer`].
    fn supported_renderers(&self) -> &'static [Renderer] {
        &[Renderer::Software]
    }

    /// Switches renderer at runtime without reopening the window. The default
    /// implementation only accepts the renderer already in use.
    fn set_renderer(&mut self, renderer: Renderer) -> Result<(), String> {
        if renderer == self.renderer() {
            Ok(())
        } else {
            Err(format!(
                "renderer {renderer} is not supported by this backend"
            ))
        }
    }

    /// Enables or disables vertical sync at runtime when the backend supports
    /// it. The default implementation reports that it is unavailable.
    fn set_vsync(&mut self, _on: bool) -> Result<(), String> {
        Err("vsync switching is not supported by this backend".to_owned())
    }
}

/// Audio callback: fill interleaved stereo `i16` samples.
pub type MixFn = Box<dyn FnMut(&mut [i16]) + Send>;

/// An open audio device. The callback lives inside the backend.
pub trait Audio {
    /// Seconds between mixing a sample and hearing it.
    fn latency(&self) -> f32;
    fn set_paused(&mut self, paused: bool) -> Result<(), String> {
        let _ = paused;
        Ok(())
    }
}

/// Opens audio devices of one backend kind.
pub trait AudioFactory {
    fn open(rate: u32, mix: MixFn) -> Result<Box<dyn Audio>, String>;
}

/// Graphics API inside a window backend.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Renderer {
    OpenGl,
    Gles,
    Software,
    Vulkan,
    Dx12,
    Metal,
    WgpuGl,
    WebGpu,
    /// Discards draw commands (only clears the target). Useful for logic/audio
    /// tests and benchmarks that do not need pixels.
    Null,
    /// PlayStation 5 GNM (proprietary SDK, under NDA).
    Gnm,
    /// Nintendo Switch NVN (proprietary SDK, under NDA).
    Nvn,
}

impl Renderer {
    pub const fn id(self) -> &'static str {
        match self {
            Renderer::OpenGl => "opengl",
            Renderer::Gles => "gles",
            Renderer::Software => "software",
            Renderer::Vulkan => "vulkan",
            Renderer::Dx12 => "dx12",
            Renderer::Metal => "metal",
            Renderer::WgpuGl => "wgpu-gl",
            Renderer::WebGpu => "webgpu",
            Renderer::Null => "null",
            Renderer::Gnm => "gnm",
            Renderer::Nvn => "nvn",
        }
    }
}

impl fmt::Display for Renderer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

impl core::str::FromStr for Renderer {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_ascii_lowercase().as_str() {
            "opengl" | "gl" => Ok(Renderer::OpenGl),
            "gles" | "gles2" | "gles3" => Ok(Renderer::Gles),
            "software" | "soft" | "cpu" => Ok(Renderer::Software),
            "vulkan" | "vk" => Ok(Renderer::Vulkan),
            "dx12" | "d3d12" => Ok(Renderer::Dx12),
            "metal" => Ok(Renderer::Metal),
            "wgpu-gl" | "wgpu_gl" => Ok(Renderer::WgpuGl),
            "webgpu" | "wgpu" => Ok(Renderer::WebGpu),
            "null" | "none" => Ok(Renderer::Null),
            "gnm" | "gnmx" => Ok(Renderer::Gnm),
            "nvn" => Ok(Renderer::Nvn),
            other => Err(format!("unknown renderer {other:?}")),
        }
    }
}

/// Backend identity, for CLI selection and diagnostics.
///
/// The catalog includes the planned Phoenix targets (`Android`, `Ps5`,
/// `Switch`, `Xbox`) so tools such as the dev menu can list them before their
/// backend crates exist; the registry reports "not compiled in" until then.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Sdl3,
    Sdl2,
    Wgpu,
    Framebuffer,
    Headless,
    Android,
    Ps5,
    Switch,
    Xbox,
}

impl Kind {
    /// Full catalog used by the dev menu (compile-time availability is
    /// checked by the registry; unavailable ones can still be listed).
    pub const ALL: &'static [Kind] = &[
        Kind::Sdl3,
        Kind::Sdl2,
        Kind::Wgpu,
        Kind::Framebuffer,
        Kind::Headless,
        Kind::Android,
        Kind::Ps5,
        Kind::Switch,
        Kind::Xbox,
    ];

    /// Graphics APIs this backend can implement, in preference order.
    ///
    /// This is the *planned catalog* used by menus and tools. To know what a
    /// compiled binary supports, ask the registry:
    /// `phoenix_backends::renderers(kind)` / `phoenix_backends::supports_renderer`.
    pub const fn renderers(self) -> &'static [Renderer] {
        match self {
            Kind::Sdl3 => &[Renderer::OpenGl, Renderer::Software],
            Kind::Sdl2 => &[Renderer::Software],
            Kind::Wgpu => &[
                Renderer::Vulkan,
                Renderer::Dx12,
                Renderer::Metal,
                Renderer::WgpuGl,
                Renderer::WebGpu,
            ],
            Kind::Framebuffer => &[Renderer::Software],
            Kind::Headless => &[Renderer::Software, Renderer::Null],
            Kind::Android => &[Renderer::Vulkan, Renderer::Gles],
            Kind::Ps5 => &[Renderer::Gnm],
            Kind::Switch => &[Renderer::Nvn],
            Kind::Xbox => &[Renderer::Dx12],
        }
    }

    pub const fn id(self) -> &'static str {
        match self {
            Kind::Sdl3 => "sdl3",
            Kind::Sdl2 => "sdl2",
            Kind::Wgpu => "wgpu",
            Kind::Framebuffer => "fb",
            Kind::Headless => "headless",
            Kind::Android => "android",
            Kind::Ps5 => "ps5",
            Kind::Switch => "switch",
            Kind::Xbox => "xbox",
        }
    }
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

impl core::str::FromStr for Kind {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_ascii_lowercase().as_str() {
            "sdl3" | "sdl" => Ok(Kind::Sdl3),
            "sdl2" => Ok(Kind::Sdl2),
            "wgpu" | "gpu" => Ok(Kind::Wgpu),
            "fb" | "framebuffer" | "fbdev" => Ok(Kind::Framebuffer),
            "headless" | "null" => Ok(Kind::Headless),
            "android" => Ok(Kind::Android),
            "ps5" | "playstation" => Ok(Kind::Ps5),
            "switch" | "nintendo" => Ok(Kind::Switch),
            "xbox" | "xbox-series" => Ok(Kind::Xbox),
            other => Err(format!("unknown backend {other:?}")),
        }
    }
}
