//! Runtime registry for Phoenix shells and renderers (ADR 0001).
//!
//! Shells and renderers are compiled independently and combined by the host:
//!
//! * [`shells`] lists compiled shells; [`renderers_for`] lists the renderers
//!   compatible with a shell in preference order (empty when the shell is not
//!   compiled); [`renderers`] lists every compiled renderer API;
//! * [`supports`] checks a `(shell, renderer)` pair and [`default_renderer`]
//!   gives the first compatible renderer;
//! * [`catalog`] returns every compiled shell with its compatible renderers;
//! * [`open_shell`], [`open_renderer`] and [`open_audio`] construct the
//!   objects.
//!
//! ```no_run
//! use phoenix_backend::{Config, ShellKind};
//! let cfg = Config::new("Game", (1280.0, 720.0));
//! let shell = phoenix_backends::open_shell(ShellKind::Headless, &cfg).unwrap();
//! let renderer = phoenix_backends::open_renderer(
//!     ShellKind::Headless,
//!     phoenix_backends::default_renderer(ShellKind::Headless),
//!     shell.as_ref(),
//!     &cfg,
//! )
//! .unwrap();
//! ```

pub use phoenix_backend::{
    Audio, AudioFactory, Config, Effect, Frame, Input, MixFn, Renderer, RendererInstance, Shell,
    ShellKind, WindowHandles,
};

/// Shells compiled into this binary.
pub fn shells() -> &'static [ShellKind] {
    const ALL: &[ShellKind] = &[
        #[cfg(feature = "shell-headless")]
        ShellKind::Headless,
        #[cfg(all(feature = "shell-fb", target_os = "linux"))]
        ShellKind::Framebuffer,
        #[cfg(feature = "shell-sdl3")]
        ShellKind::Sdl3,
    ];
    ALL
}

/// Renderer APIs compiled into this binary (union across compiled shells).
pub fn renderers() -> Vec<Renderer> {
    let mut all = Vec::new();
    for &shell in shells() {
        for &renderer in renderers_for(shell) {
            if !all.contains(&renderer) {
                all.push(renderer);
            }
        }
    }
    all
}

/// Renderers compatible with `shell` in this binary, in preference order.
///
/// Returns an empty slice when the shell or a compatible renderer is not
/// compiled into the binary.
pub fn renderers_for(shell: ShellKind) -> &'static [Renderer] {
    match shell {
        #[cfg(feature = "shell-headless")]
        ShellKind::Headless => software_all(),
        #[cfg(all(feature = "shell-fb", target_os = "linux"))]
        ShellKind::Framebuffer => software_visible(),
        #[cfg(feature = "shell-sdl3")]
        ShellKind::Sdl3 => sdl3_all(),
        #[allow(unreachable_patterns)]
        _ => &[],
    }
}

#[cfg(all(feature = "shell-headless", feature = "renderer-software"))]
fn software_all() -> &'static [Renderer] {
    phoenix_renderer_software::SUPPORTED_RENDERERS
}

#[cfg(all(feature = "shell-headless", not(feature = "renderer-software")))]
fn software_all() -> &'static [Renderer] {
    &[]
}

#[cfg(all(
    feature = "shell-fb",
    target_os = "linux",
    feature = "renderer-software"
))]
fn software_visible() -> &'static [Renderer] {
    &[Renderer::Software]
}

#[cfg(all(
    feature = "shell-fb",
    target_os = "linux",
    not(feature = "renderer-software")
))]
fn software_visible() -> &'static [Renderer] {
    &[]
}

#[cfg(feature = "shell-sdl3")]
fn sdl3_all() -> &'static [Renderer] {
    use std::sync::OnceLock;
    static COMPILED: OnceLock<Vec<Renderer>> = OnceLock::new();
    COMPILED.get_or_init(|| {
        let mut list = Vec::new();
        #[cfg(feature = "renderer-wgpu")]
        list.extend_from_slice(phoenix_renderer_wgpu::SUPPORTED_RENDERERS);
        #[cfg(feature = "renderer-software")]
        list.push(Renderer::Software);
        list
    })
}

/// Returns `true` when `shell` is compiled in and supports `renderer`.
pub fn supports(shell: ShellKind, renderer: Renderer) -> bool {
    renderers_for(shell).contains(&renderer)
}

/// Default renderer for `shell` (first compiled compatible renderer).
pub fn default_renderer(shell: ShellKind) -> Renderer {
    renderers_for(shell)
        .first()
        .copied()
        .unwrap_or(Renderer::Software)
}

/// One compiled shell with the renderers it supports in this binary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShellEntry {
    pub shell: ShellKind,
    pub renderers: &'static [Renderer],
}

/// Lists every compiled shell with its compatible renderers.
pub fn catalog() -> Vec<ShellEntry> {
    shells()
        .iter()
        .map(|&shell| ShellEntry {
            shell,
            renderers: renderers_for(shell),
        })
        .collect()
}

/// Opens a shell (window, framebuffer or headless) from the compiled catalog.
pub fn open_shell(shell: ShellKind, cfg: &Config) -> Result<Box<dyn Shell>, String> {
    let _ = cfg;
    match shell {
        #[cfg(feature = "shell-headless")]
        ShellKind::Headless => Ok(Box::new(phoenix_shell_headless::HeadlessShell::open(cfg)?)),
        #[cfg(all(feature = "shell-fb", target_os = "linux"))]
        ShellKind::Framebuffer => Ok(Box::new(phoenix_shell_fb::FbShell::open(
            "/dev/fb0", &cfg.title,
        )?)),
        #[cfg(feature = "shell-sdl3")]
        ShellKind::Sdl3 => Ok(Box::new(phoenix_shell_sdl3::Sdl3Shell::open(cfg)?)),
        #[allow(unreachable_patterns)]
        other => Err(format!(
            "shell {other} is not compiled in (available: {})",
            format_list(shells().iter().map(|shell| shell.id()))
        )),
    }
}

/// Opens a renderer for `shell`. `target` is the already-open matching shell
/// (GPU renderers use its raw window handles); `cfg` carries preferences such
/// as vsync.
pub fn open_renderer(
    shell: ShellKind,
    renderer: Renderer,
    target: &dyn Shell,
    cfg: &Config,
) -> Result<Box<dyn RendererInstance>, String> {
    let _ = (target, cfg);
    let supported = renderers_for(shell);
    if supported.is_empty() {
        if !shells().contains(&shell) {
            return Err(format!(
                "shell {shell} is not compiled in (available: {})",
                format_list(shells().iter().map(|shell| shell.id()))
            ));
        }
        return Err(format!(
            "no renderer is compiled in for shell {shell} (wanted {renderer})"
        ));
    }
    if !supported.contains(&renderer) {
        return Err(format!(
            "shell {shell} does not support renderer {renderer} (supported: {})",
            format_list(supported.iter().map(|renderer| renderer.id()))
        ));
    }
    match renderer {
        Renderer::Software | Renderer::Null => {
            #[cfg(feature = "renderer-software")]
            {
                phoenix_renderer_software::open(renderer)
            }
            #[cfg(not(feature = "renderer-software"))]
            {
                Err(format!("renderer {renderer} is not compiled in"))
            }
        }
        other => {
            #[cfg(feature = "renderer-wgpu")]
            {
                Ok(Box::new(phoenix_renderer_wgpu::WgpuRenderer::open(
                    other, target, cfg,
                )?))
            }
            #[cfg(not(feature = "renderer-wgpu"))]
            {
                Err(format!("renderer {other} is not compiled in"))
            }
        }
    }
}

/// Opens an audio device for the given shell kind.
pub fn open_audio(shell: ShellKind, rate: u32, mix: MixFn) -> Result<Box<dyn Audio>, String> {
    match shell {
        #[cfg(feature = "shell-headless")]
        ShellKind::Headless => phoenix_shell_headless::HeadlessAudioFactory::open(rate, mix),
        #[cfg(all(feature = "shell-fb", target_os = "linux"))]
        ShellKind::Framebuffer => phoenix_shell_fb::FbAudioFactory::open(rate, mix),
        #[cfg(feature = "shell-sdl3")]
        ShellKind::Sdl3 => phoenix_shell_sdl3::Sdl3AudioFactory::open(rate, mix),
        #[allow(unreachable_patterns)]
        other => {
            let _ = (rate, mix);
            Err(format!(
                "audio shell {other} is not compiled in (available: {})",
                format_list(shells().iter().map(|shell| shell.id()))
            ))
        }
    }
}

fn format_list<'a>(items: impl Iterator<Item = &'a str>) -> String {
    let names: Vec<&str> = items.collect();
    if names.is_empty() {
        "none".to_owned()
    } else {
        names.join(", ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct DummyShell;

    impl Shell for DummyShell {
        fn kind(&self) -> ShellKind {
            ShellKind::Headless
        }
        fn poll(&mut self, _input: &mut Input) {}
        fn size(&self) -> (u32, u32) {
            (8, 8)
        }
        fn title(&self) -> &str {
            "test"
        }
    }

    #[test]
    #[cfg(feature = "headless")]
    fn headless_is_available_by_default_with_software_and_null() {
        assert!(shells().contains(&ShellKind::Headless));
        assert_eq!(
            renderers_for(ShellKind::Headless),
            &[Renderer::Software, Renderer::Null]
        );
        assert!(supports(ShellKind::Headless, Renderer::Software));
        assert!(supports(ShellKind::Headless, Renderer::Null));
        assert!(!supports(ShellKind::Headless, Renderer::Vulkan));
        assert_eq!(default_renderer(ShellKind::Headless), Renderer::Software);
        let catalog = catalog();
        assert!(catalog
            .iter()
            .any(|entry| entry.shell == ShellKind::Headless
                && entry.renderers.contains(&Renderer::Null)));
    }

    #[test]
    #[cfg(feature = "headless")]
    fn opens_headless_shell_renderers_and_audio() {
        let config = Config::new("test", (8.0, 8.0));
        let shell = open_shell(ShellKind::Headless, &config).expect("headless shell");
        assert_eq!(shell.size(), (8, 8));
        assert_eq!(shell.title(), "test");

        let renderer = open_renderer(
            ShellKind::Headless,
            Renderer::Software,
            shell.as_ref(),
            &config,
        )
        .expect("software renderer");
        assert_eq!(renderer.renderer(), Renderer::Software);

        let null_renderer =
            open_renderer(ShellKind::Headless, Renderer::Null, shell.as_ref(), &config)
                .expect("null renderer");
        assert_eq!(null_renderer.renderer(), Renderer::Null);

        let audio =
            open_audio(ShellKind::Headless, 48_000, Box::new(|out| out.fill(0))).expect("audio");
        assert!(audio.latency() > 0.0);
    }

    #[test]
    fn planned_targets_are_not_compiled() {
        let config = Config::new("test", (8.0, 8.0));
        let error = open_shell(ShellKind::Ps5, &config)
            .err()
            .expect("ps5 shell is not compiled");
        assert!(error.contains("not compiled in"), "unexpected: {error}");
        assert!(!supports(ShellKind::Ps5, Renderer::Gnm));
        assert!(renderers_for(ShellKind::Ps5).is_empty());

        let error = open_renderer(ShellKind::Headless, Renderer::Gnm, &DummyShell, &config)
            .err()
            .expect("gnm is not compatible with headless");
        assert!(
            error.contains("does not support renderer"),
            "unexpected: {error}"
        );
    }

    #[test]
    #[cfg(feature = "wgpu")]
    fn sdl3_shell_exposes_compiled_renderers() {
        assert!(shells().contains(&ShellKind::Sdl3));
        let sdl3_renderers = renderers_for(ShellKind::Sdl3);
        assert!(!sdl3_renderers.is_empty());
        assert!(sdl3_renderers.contains(&default_renderer(ShellKind::Sdl3)));
        #[cfg(feature = "renderer-software")]
        assert!(supports(ShellKind::Sdl3, Renderer::Software));
        #[cfg(not(feature = "renderer-software"))]
        assert!(!supports(ShellKind::Sdl3, Renderer::Software));
        assert!(renderers().iter().any(|r| sdl3_renderers.contains(r)));
        let catalog = catalog();
        assert!(catalog.iter().any(|entry| entry.shell == ShellKind::Sdl3));

        let config = Config::new("test", (8.0, 8.0));
        let error = open_renderer(ShellKind::Sdl3, Renderer::Gnm, &DummyShell, &config)
            .err()
            .expect("gnm is not a wgpu renderer");
        assert!(
            error.contains("does not support renderer"),
            "unexpected: {error}"
        );
    }
}
