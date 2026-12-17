//! Headless shell: no OS window, no video device, no audio hardware.
//!
//! This shell only carries the logical canvas size, title and an optional
//! fullscreen flag. Combined with `Software`/`Null` renderers it gives
//! deterministic offscreen frames for CI, tests and servers; `poll` does
//! nothing (tests can inject input directly through the host).

#![forbid(unsafe_code)]

use phoenix_backend::{Audio, AudioFactory, Config, Input, MixFn, Shell, ShellKind};

/// Windowless shell (headless).
pub struct HeadlessShell {
    title: String,
    size: (u32, u32),
    fullscreen: bool,
}

impl HeadlessShell {
    /// Opens a headless shell at the logical canvas size.
    pub fn open(config: &Config) -> Result<Self, String> {
        let width = config.logical.0.round().max(1.0) as u32;
        let height = config.logical.1.round().max(1.0) as u32;
        Ok(Self {
            title: config.title.clone(),
            size: (width, height),
            fullscreen: config.fullscreen,
        })
    }
}

impl Shell for HeadlessShell {
    fn kind(&self) -> ShellKind {
        ShellKind::Headless
    }

    fn poll(&mut self, _input: &mut Input) {}

    fn size(&self) -> (u32, u32) {
        self.size
    }

    fn title(&self) -> &str {
        &self.title
    }

    fn set_fullscreen(&mut self, on: bool) -> Result<(), String> {
        self.fullscreen = on;
        Ok(())
    }

    fn present_pixels(&mut self, _pixels: &[u32], _width: u32, _height: u32) -> Result<(), String> {
        Ok(())
    }
}

/// Headless audio: the callback is driven by the host/test runner, not a device.
pub struct HeadlessAudio {
    mix: MixFn,
    latency: f32,
    paused: bool,
}

impl HeadlessAudio {
    pub fn open(rate: u32, mix: MixFn) -> Result<HeadlessAudio, String> {
        Ok(HeadlessAudio {
            mix,
            latency: 2.0 * 1024.0 / rate.max(1) as f32,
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

impl Audio for HeadlessAudio {
    fn latency(&self) -> f32 {
        self.latency
    }

    fn set_paused(&mut self, paused: bool) -> Result<(), String> {
        self.paused = paused;
        Ok(())
    }
}

pub struct HeadlessAudioFactory;

impl AudioFactory for HeadlessAudioFactory {
    fn open(rate: u32, mix: MixFn) -> Result<Box<dyn Audio>, String> {
        Ok(Box::new(HeadlessAudio::open(rate, mix)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use phoenix_backend::Config;

    #[test]
    fn shell_reports_logical_size_and_title() {
        let shell = HeadlessShell::open(&Config::new("test", (16.0, 8.0))).unwrap();
        assert_eq!(shell.kind(), ShellKind::Headless);
        assert_eq!(shell.size(), (16, 8));
        assert_eq!(shell.title(), "test");
        assert!(shell.window_handles().is_none());
    }

    #[test]
    fn audio_pauses_and_mixes() {
        let mut audio = HeadlessAudio::open(48_000, Box::new(|out| out.fill(7))).unwrap();
        let mut out = [0i16; 4];
        audio.mix(&mut out);
        assert_eq!(out, [7; 4]);
        audio.set_paused(true).unwrap();
        audio.mix(&mut out);
        assert_eq!(out, [0; 4]);
    }
}
