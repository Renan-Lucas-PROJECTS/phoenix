//! The two orthogonal contracts every Phoenix host composes (ADR 0001).
//!
//! * [`Shell`] — window/framebuffer ownership, OS events, input polling,
//!   fullscreen, presentation of CPU pixels and raw window handles for GPU
//!   renderers. Examples: `Headless`, `Framebuffer`, `Sdl3`, `Android`, `PS2`.
//! * [`RendererInstance`] — consumes recorded work (`Frame`, `Effect`s) and
//!   draws into a surface or offscreen target. Examples: `Software`, `Null`,
//!   `Vulkan`/`WgpuGl`/`Dx12`/`Metal` (wgpu), `OpenGl`, `Gnm`, `Nvn`.
//!
//! The shell and renderer are chosen independently and combined by the host:
//!
//! ```text
//! HostConfig { shell: ShellKind::Sdl3, renderer: Some(Renderer::Vulkan), .. }
//!     -> Shell::poll(input) -> App::update/draw -> DrawList -> Frame
//!     -> RendererInstance::render(shell, frame, effects) -> present
//! ```
//!
//! The core stays `no_std`; this crate is the host-side boundary. Audio is a
//! separate [`Audio`]/[`AudioFactory`] contract opened through the registry.

pub use phoenix_core;
pub use phoenix_core::gfx::{Effect, Frame};
pub use phoenix_core::input::Input;
pub use raw_window_handle::{RawDisplayHandle, RawWindowHandle};

use std::fmt;

/// Window / output configuration shared by every shell.
#[derive(Clone, Debug)]
pub struct Config {
    pub title: String,
    /// Initial window size in pixels (shells may ignore it, e.g. headless/fb).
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

/// Raw window/display handles exposed by a windowed shell so GPU renderers can
/// create a surface without knowing the windowing library.
#[derive(Clone, Copy, Debug)]
pub struct WindowHandles {
    pub window: RawWindowHandle,
    pub display: RawDisplayHandle,
}

/// A window, framebuffer or headless output: OS lifecycle and input only.
///
/// The shell owns the surface/presentation side; rendering is delegated to a
/// [`RendererInstance`]. The host guarantees the shell outlives the renderer
/// attached to it (renderer fields are dropped first), which is the safety
/// contract required by GPU renderers holding a native surface.
pub trait Shell {
    /// Shell identity, for diagnostics, catalog and the dev menu.
    fn kind(&self) -> ShellKind;

    /// Drains OS events into `input` (keys, pads, mouse, quit).
    fn poll(&mut self, input: &mut Input);

    /// Drawable size in pixels (window backing size or framebuffer size).
    fn size(&self) -> (u32, u32);

    /// Window/canvas title.
    fn title(&self) -> &str;

    /// Switches fullscreen when the shell supports it.
    fn set_fullscreen(&mut self, _on: bool) -> Result<(), String> {
        Err("fullscreen is not supported by this shell".to_owned())
    }

    /// Raw window/display handles for GPU renderers; `None` for headless,
    /// framebuffer and console shells without a desktop window.
    fn window_handles(&self) -> Option<WindowHandles> {
        None
    }

    /// Presents a finished CPU framebuffer (used by the software/Null
    /// renderers). Shells without a CPU presenter return an error.
    fn present_pixels(&mut self, _pixels: &[u32], _width: u32, _height: u32) -> Result<(), String> {
        Err("software presentation is not supported by this shell".to_owned())
    }
}

/// A renderer instance attached to a shell (or to an offscreen target).
///
/// One renderer implementation can expose several APIs: the wgpu renderer
/// reports `Vulkan`/`WgpuGl`/`Dx12`/`Metal` depending on the adapter it got.
pub trait RendererInstance {
    /// Graphics API this instance is currently using.
    fn renderer(&self) -> Renderer;

    /// Draws one frame. CPU renderers present their pixels to `shell` here;
    /// GPU renderers record the frame and present it in [`present`](Self::present).
    fn render(
        &mut self,
        shell: &mut dyn Shell,
        frame: &Frame<'_, '_>,
        effects: &[Effect],
    ) -> Result<(), String>;

    /// Presents the last rendered frame (swapchain present; no-op on CPU).
    fn present(&mut self, _shell: &mut dyn Shell) -> Result<(), String> {
        Ok(())
    }

    /// Enables or disables vertical sync at runtime when the renderer supports it.
    fn set_vsync(&mut self, _on: bool) -> Result<(), String> {
        Err("vsync switching is not supported by this renderer".to_owned())
    }

    /// Reads the last frame back as `0xAARRGGBB` pixels (software renderers).
    fn capture(&mut self) -> Option<(Vec<u32>, u32, u32)> {
        None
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

/// Opens audio devices for one shell kind.
pub trait AudioFactory {
    fn open(rate: u32, mix: MixFn) -> Result<Box<dyn Audio>, String>;
}

/// Graphics API / renderer identity.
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
    /// PlayStation 2 Graphics Synthesizer.
    Gs,
    /// PlayStation 3 RSX.
    Rsx,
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
            Renderer::Gs => "gs",
            Renderer::Rsx => "rsx",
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
            "gs" | "gif" => Ok(Renderer::Gs),
            "rsx" | "ps3" => Ok(Renderer::Rsx),
            "gnm" | "gnmx" => Ok(Renderer::Gnm),
            "nvn" => Ok(Renderer::Nvn),
            other => Err(format!("unknown renderer {other:?}")),
        }
    }
}

/// Shell (platform/window/surface) identity.
///
/// The catalog includes planned Phoenix targets so tools can list them before
/// their shell crates exist; the registry reports "not compiled in" until then.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ShellKind {
    Sdl3,
    Sdl2,
    Headless,
    Framebuffer,
    Win32,
    X11,
    Wayland,
    Android,
    Ps2,
    Ps3,
    Ps5,
    Switch,
    Xbox,
}

impl ShellKind {
    /// Full catalog used by menus/tools (availability comes from the registry).
    pub const ALL: &'static [ShellKind] = &[
        ShellKind::Sdl3,
        ShellKind::Sdl2,
        ShellKind::Headless,
        ShellKind::Framebuffer,
        ShellKind::Win32,
        ShellKind::X11,
        ShellKind::Wayland,
        ShellKind::Android,
        ShellKind::Ps2,
        ShellKind::Ps3,
        ShellKind::Ps5,
        ShellKind::Switch,
        ShellKind::Xbox,
    ];

    /// Planned renderers for this shell, in preference order. This is the
    /// static catalog; the registry (`phoenix_backends::renderers_for`) tells
    /// what is actually compiled and compatible.
    pub const fn renderers(self) -> &'static [Renderer] {
        match self {
            ShellKind::Sdl3 => &[
                Renderer::Vulkan,
                Renderer::OpenGl,
                Renderer::Gles,
                Renderer::WgpuGl,
                Renderer::Software,
            ],
            ShellKind::Sdl2 => &[Renderer::OpenGl, Renderer::Software],
            ShellKind::Headless => &[Renderer::Software, Renderer::Null],
            ShellKind::Framebuffer => &[Renderer::Software],
            ShellKind::Win32 => &[
                Renderer::Dx12,
                Renderer::Vulkan,
                Renderer::OpenGl,
                Renderer::WgpuGl,
                Renderer::Software,
            ],
            ShellKind::X11 | ShellKind::Wayland => &[
                Renderer::Vulkan,
                Renderer::OpenGl,
                Renderer::Gles,
                Renderer::WgpuGl,
                Renderer::Software,
            ],
            ShellKind::Android => &[Renderer::Vulkan, Renderer::Gles],
            ShellKind::Ps2 => &[Renderer::Gs, Renderer::Software],
            ShellKind::Ps3 => &[Renderer::Rsx, Renderer::Software],
            ShellKind::Ps5 => &[Renderer::Gnm],
            ShellKind::Switch => &[Renderer::Nvn],
            ShellKind::Xbox => &[Renderer::Dx12],
        }
    }

    pub const fn id(self) -> &'static str {
        match self {
            ShellKind::Sdl3 => "sdl3",
            ShellKind::Sdl2 => "sdl2",
            ShellKind::Headless => "headless",
            ShellKind::Framebuffer => "fb",
            ShellKind::Win32 => "win32",
            ShellKind::X11 => "x11",
            ShellKind::Wayland => "wayland",
            ShellKind::Android => "android",
            ShellKind::Ps2 => "ps2",
            ShellKind::Ps3 => "ps3",
            ShellKind::Ps5 => "ps5",
            ShellKind::Switch => "switch",
            ShellKind::Xbox => "xbox",
        }
    }
}

impl fmt::Display for ShellKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

impl core::str::FromStr for ShellKind {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_ascii_lowercase().as_str() {
            "sdl3" | "sdl" => Ok(ShellKind::Sdl3),
            "sdl2" => Ok(ShellKind::Sdl2),
            "headless" | "null" => Ok(ShellKind::Headless),
            "fb" | "framebuffer" | "fbdev" => Ok(ShellKind::Framebuffer),
            "win32" | "windows" => Ok(ShellKind::Win32),
            "x11" => Ok(ShellKind::X11),
            "wayland" => Ok(ShellKind::Wayland),
            "android" => Ok(ShellKind::Android),
            "ps2" | "playstation2" => Ok(ShellKind::Ps2),
            "ps3" | "playstation3" => Ok(ShellKind::Ps3),
            "ps5" | "playstation" => Ok(ShellKind::Ps5),
            "switch" | "nintendo" => Ok(ShellKind::Switch),
            "xbox" | "xbox-series" => Ok(ShellKind::Xbox),
            other => Err(format!("unknown shell {other:?}")),
        }
    }
}
