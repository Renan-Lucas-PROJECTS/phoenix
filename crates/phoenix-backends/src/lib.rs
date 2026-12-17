//! Runtime backend selection. Compile with features for the backends you
//! want; [`available`] lists them and [`open_video`] constructs one.
//!
//! ```no_run
//! use phoenix_backend::{Config, Kind};
//! let cfg = Config::new("Game", (1280.0, 720.0));
//! let mut video = phoenix_backends::open_video(Kind::Headless, &cfg).unwrap();
//! ```

pub use phoenix_backend::{Audio, AudioFactory, Config, Kind, MixFn, Renderer, Video};

/// Backends compiled into this binary.
pub fn available() -> &'static [Kind] {
    const ALL: &[Kind] = &[
        #[cfg(feature = "fb")]
        Kind::Framebuffer,
        #[cfg(feature = "headless")]
        Kind::Headless,
        #[cfg(feature = "wgpu")]
        Kind::Wgpu,
    ];
    ALL
}

/// Returns `true` if `kind` was compiled into this build.
pub fn is_available(kind: Kind) -> bool {
    available().contains(&kind)
}

/// Renderers the compiled `kind` backend supports at runtime.
///
/// Returns an empty slice when the backend is not compiled into this binary.
/// The slice is in preference order (the first entry is the default).
pub fn renderers(kind: Kind) -> &'static [Renderer] {
    match kind {
        #[cfg(feature = "headless")]
        Kind::Headless => phoenix_backend_headless::HeadlessVideo::SUPPORTED_RENDERERS,
        #[cfg(all(feature = "fb", target_os = "linux"))]
        Kind::Framebuffer => &[Renderer::Software],
        #[cfg(feature = "wgpu")]
        Kind::Wgpu => phoenix_backend_wgpu::SUPPORTED_RENDERERS,
        #[allow(unreachable_patterns)]
        _ => &[],
    }
}

/// Default renderer used by [`open_video`] for a compiled backend.
pub fn default_renderer(kind: Kind) -> Renderer {
    match kind {
        #[cfg(feature = "wgpu")]
        Kind::Wgpu => phoenix_backend_wgpu::default_renderer(),
        other => other
            .renderers()
            .first()
            .copied()
            .unwrap_or(Renderer::Software),
    }
}

/// Returns `true` when `kind` is compiled in and supports `renderer`.
pub fn supports_renderer(kind: Kind, renderer: Renderer) -> bool {
    renderers(kind).contains(&renderer)
}

/// Description of one compiled backend and its runtime renderers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BackendInfo {
    pub kind: Kind,
    pub renderers: &'static [Renderer],
}

/// Lists every compiled backend with the renderers it actually supports.
pub fn catalog() -> Vec<BackendInfo> {
    available()
        .iter()
        .map(|&kind| BackendInfo {
            kind,
            renderers: renderers(kind),
        })
        .collect()
}

pub fn open_video(kind: Kind, cfg: &Config) -> Result<Box<dyn Video>, String> {
    let renderer = default_renderer(kind);
    open_video_with(kind, renderer, cfg)
}

pub fn open_video_with(
    kind: Kind,
    renderer: Renderer,
    cfg: &Config,
) -> Result<Box<dyn Video>, String> {
    match kind {
        #[cfg(all(feature = "fb", target_os = "linux"))]
        Kind::Framebuffer => {
            if renderer != Renderer::Software {
                return Err(format!(
                    "backend {kind} does not support renderer {renderer} (supported: {})",
                    renderer_list(kind)
                ));
            }
            Ok(Box::new(phoenix_backend_fb::FbVideo::open(
                "/dev/fb0",
                (cfg.logical.0 as u32, cfg.logical.1 as u32),
                &cfg.title,
            )?))
        }
        #[cfg(feature = "headless")]
        Kind::Headless => Ok(Box::new(
            phoenix_backend_headless::HeadlessVideo::open_with(cfg, renderer)?,
        )),
        #[cfg(feature = "wgpu")]
        Kind::Wgpu => Ok(Box::new(phoenix_backend_wgpu::WgpuVideo::open_with(
            cfg, renderer,
        )?)),
        #[allow(unreachable_patterns)]
        other => {
            let _ = (renderer, cfg);
            Err(format!(
                "backend {other} is not compiled in (available: {})",
                format_available()
            ))
        }
    }
}

pub fn open_audio(kind: Kind, rate: u32, mix: MixFn) -> Result<Box<dyn Audio>, String> {
    match kind {
        #[cfg(feature = "headless")]
        Kind::Headless => phoenix_backend_headless::HeadlessAudioFactory::open(rate, mix),
        #[cfg(all(feature = "fb", target_os = "linux"))]
        Kind::Framebuffer => phoenix_backend_fb::FbAudioFactory::open(rate, mix),
        #[cfg(feature = "wgpu")]
        Kind::Wgpu => {
            let _ = (rate, mix);
            Err("audio output is not implemented for the wgpu backend yet".to_owned())
        }
        #[allow(unreachable_patterns)]
        other => {
            let _ = (rate, mix);
            Err(format!(
                "audio backend {other} is not compiled in (available: {})",
                format_available()
            ))
        }
    }
}

fn format_available() -> String {
    let names: Vec<&'static str> = available().iter().map(|kind| kind.id()).collect();
    if names.is_empty() {
        "none".to_owned()
    } else {
        names.join(", ")
    }
}

#[cfg(all(feature = "fb", target_os = "linux"))]
fn renderer_list(kind: Kind) -> String {
    let names: Vec<&'static str> = renderers(kind)
        .iter()
        .map(|renderer| renderer.id())
        .collect();
    if names.is_empty() {
        "none".to_owned()
    } else {
        names.join(", ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headless_is_available_by_default() {
        assert!(is_available(Kind::Headless));
        assert!(available().contains(&Kind::Headless));
    }

    #[test]
    fn planned_console_backends_are_reported_as_not_compiled() {
        let config = Config::new("test", (8.0, 8.0));
        let error = open_video(Kind::Ps5, &config)
            .err()
            .expect("ps5 backend is not compiled");
        assert!(
            error.contains("not compiled in"),
            "unexpected error: {error}"
        );
    }

    #[cfg(feature = "headless")]
    #[test]
    fn opens_headless_video_and_audio() {
        let config = Config::new("test", (8.0, 8.0));
        let video = open_video(Kind::Headless, &config).expect("headless video");
        assert_eq!(video.size(), (8, 8));
        assert_eq!(video.title(), "test");
        assert_eq!(video.renderer(), Renderer::Software);

        let audio = open_audio(Kind::Headless, 48_000, Box::new(|out| out.fill(0))).expect("audio");
        assert!(audio.latency() > 0.0);
    }

    #[cfg(feature = "wgpu")]
    #[test]
    fn wgpu_backend_is_cataloged_with_native_renderers() {
        assert!(is_available(Kind::Wgpu));
        let wgpu_renderers = renderers(Kind::Wgpu);
        assert!(!wgpu_renderers.is_empty());
        assert!(wgpu_renderers.contains(&default_renderer(Kind::Wgpu)));
        assert!(!supports_renderer(Kind::Wgpu, Renderer::Software));
        let catalog = catalog();
        assert!(catalog.iter().any(|info| info.kind == Kind::Wgpu));

        let config = Config::new("test", (8.0, 8.0));
        let error = open_video_with(Kind::Wgpu, Renderer::Gnm, &config)
            .err()
            .expect("gnm is not a wgpu renderer");
        assert!(
            error.contains("does not support renderer"),
            "unexpected: {error}"
        );
    }

    #[cfg(feature = "headless")]
    #[test]
    fn exposes_renderers_per_backend_and_selects_them() {
        assert_eq!(
            renderers(Kind::Headless),
            &[Renderer::Software, Renderer::Null]
        );
        assert!(supports_renderer(Kind::Headless, Renderer::Null));
        assert!(!supports_renderer(Kind::Ps5, Renderer::Gnm));
        assert!(renderers(Kind::Ps5).is_empty());

        let catalog = catalog();
        assert!(catalog
            .iter()
            .any(|info| info.kind == Kind::Headless && info.renderers.contains(&Renderer::Null)));

        let config = Config::new("renderers", (8.0, 8.0));
        let null_video = open_video_with(Kind::Headless, Renderer::Null, &config).expect("null");
        assert_eq!(null_video.renderer(), Renderer::Null);
        assert_eq!(
            null_video.supported_renderers(),
            &[Renderer::Software, Renderer::Null]
        );

        let error = open_video_with(Kind::Headless, Renderer::Vulkan, &config)
            .err()
            .expect("vulkan is not a headless renderer");
        assert!(
            error.contains("does not support renderer"),
            "unexpected: {error}"
        );
    }
}
