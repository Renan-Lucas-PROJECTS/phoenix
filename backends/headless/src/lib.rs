//! Headless backend: no OS window, no audio device, just a memory frame.
//!
//! Perfect for CI screenshots, deterministic tests and servers. `poll` does
//! nothing (a game can inject input directly) and `present` is a no-op.
//! Derived from Vigia's `vigia-backend-headless`; PNG output was replaced by
//! dependency-free PPM so the skeleton builds without external crates.

use std::io::Write;
use std::path::Path;

use phoenix_backend::{Config, Effect, Frame, Renderer};
use phoenix_core::color::Color;
use phoenix_core::gfx::soft::Target;
use phoenix_core::input::Input;

pub struct HeadlessVideo {
    px: Vec<u32>,
    size: (u32, u32),
    workers: usize,
    title: String,
    renderer: Renderer,
}

impl HeadlessVideo {
    /// Renderers this backend can switch between at runtime.
    pub const SUPPORTED_RENDERERS: &'static [Renderer] = &[Renderer::Software, Renderer::Null];

    /// Opens with the default renderer ([`Renderer::Software`]).
    pub fn open(config: &Config) -> Result<HeadlessVideo, String> {
        HeadlessVideo::open_with(config, Renderer::Software)
    }

    /// Opens with a specific renderer from [`Self::SUPPORTED_RENDERERS`].
    pub fn open_with(config: &Config, renderer: Renderer) -> Result<HeadlessVideo, String> {
        if !Self::SUPPORTED_RENDERERS.contains(&renderer) {
            return Err(format!(
                "headless backend does not support renderer {renderer}"
            ));
        }
        let w = config.logical.0.round().max(1.0) as u32;
        let h = config.logical.1.round().max(1.0) as u32;
        Ok(HeadlessVideo {
            px: vec![0u32; (w * h) as usize],
            size: (w, h),
            workers: phoenix_core::parallel::threads(),
            title: config.title.clone(),
            renderer,
        })
    }

    pub fn pixels(&self) -> &[u32] {
        &self.px
    }

    /// Writes the last rendered frame as a binary PPM (P6) image.
    pub fn write_ppm(&self, path: &Path) -> Result<(), String> {
        let (w, h) = (self.size.0 as usize, self.size.1 as usize);
        let mut rgb = Vec::with_capacity(w * h * 3);
        for p in &self.px[..w * h] {
            rgb.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8]);
        }
        let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
        let mut out = std::io::BufWriter::new(file);
        write!(out, "P6\n{w} {h}\n255\n").map_err(|e| e.to_string())?;
        out.write_all(&rgb).map_err(|e| e.to_string())?;
        out.flush().map_err(|e| e.to_string())
    }
}

impl phoenix_backend::Video for HeadlessVideo {
    fn poll(&mut self, _input: &mut Input) {}

    fn render(&mut self, frame: &Frame<'_, '_>, effects: &[Effect]) -> Result<(), String> {
        let (w, h) = (self.size.0 as usize, self.size.1 as usize);
        if self.renderer == Renderer::Null {
            // Null renderer discards the frame and leaves a zeroed capture.
            self.px.fill(0);
            return Ok(());
        }
        let mut target = Target::new(&mut self.px, w, h);
        target.clear(Color::BLACK);
        target.render_frame_parallel_with(frame, effects, self.workers);
        Ok(())
    }

    fn present(&mut self) -> Result<(), String> {
        Ok(())
    }

    fn size(&self) -> (u32, u32) {
        self.size
    }

    fn title(&self) -> &str {
        &self.title
    }

    fn capture(&mut self) -> Option<(Vec<u32>, u32, u32)> {
        Some((self.px.clone(), self.size.0, self.size.1))
    }

    fn renderer(&self) -> Renderer {
        self.renderer
    }

    fn supported_renderers(&self) -> &'static [Renderer] {
        Self::SUPPORTED_RENDERERS
    }

    fn set_renderer(&mut self, renderer: Renderer) -> Result<(), String> {
        if !Self::SUPPORTED_RENDERERS.contains(&renderer) {
            return Err(format!(
                "headless backend does not support renderer {renderer}"
            ));
        }
        self.renderer = renderer;
        Ok(())
    }
}

/// Headless audio: the callback is driven by the host/test runner, not a device.
pub struct HeadlessAudio {
    mix: phoenix_backend::MixFn,
    latency: f32,
    paused: bool,
}

impl HeadlessAudio {
    pub fn open(rate: u32, mix: phoenix_backend::MixFn) -> Result<HeadlessAudio, String> {
        Ok(HeadlessAudio {
            mix,
            latency: 2.0 * 1024.0 / rate as f32,
            paused: false,
        })
    }

    /// Mixes `out` now (the test harness calls this as its clock).
    pub fn mix(&mut self, out: &mut [i16]) {
        if self.paused {
            out.fill(0);
        } else {
            (self.mix)(out);
        }
    }
}

impl phoenix_backend::Audio for HeadlessAudio {
    fn latency(&self) -> f32 {
        self.latency
    }

    fn set_paused(&mut self, paused: bool) -> Result<(), String> {
        self.paused = paused;
        Ok(())
    }
}

pub struct HeadlessAudioFactory;

impl phoenix_backend::AudioFactory for HeadlessAudioFactory {
    fn open(
        rate: u32,
        mix: phoenix_backend::MixFn,
    ) -> Result<Box<dyn phoenix_backend::Audio>, String> {
        Ok(Box::new(HeadlessAudio::open(rate, mix)?))
    }
}
