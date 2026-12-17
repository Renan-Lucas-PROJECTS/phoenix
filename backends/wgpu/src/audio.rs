//! SDL3 audio output for the wgpu backend.
//!
//! The mixer callback runs on SDL's audio thread and fills interleaved stereo
//! `i16` samples, matching [`phoenix_core::audio::Mixer::mix`]. Opening a
//! stream requires an SDL audio device; callers on machines without one get a
//! descriptive `Err(String)` (the FNF platform falls back to silent play).

use phoenix_backend::{Audio, AudioFactory, MixFn};
use sdl3::audio::{AudioCallback, AudioFormat, AudioSpec, AudioStream};

struct MixCallback {
    mix: MixFn,
    buffer: Vec<i16>,
}

impl AudioCallback<i16> for MixCallback {
    fn callback(&mut self, stream: &mut AudioStream, requested: i32) {
        let samples = requested.max(0) as usize;
        if samples == 0 {
            return;
        }
        self.buffer.clear();
        self.buffer.resize(samples, 0);
        (self.mix)(&mut self.buffer);
        let _ = stream.put_data_i16(&self.buffer);
    }
}

/// Open SDL3 playback stream backed by a Phoenix `MixFn`.
pub struct SdlAudio {
    // Drop order: the stream must be destroyed before its device and subsystem.
    stream: sdl3::audio::AudioStreamWithCallback<MixCallback>,
    _device: sdl3::audio::AudioDevice,
    _audio: sdl3::AudioSubsystem,
    _sdl: sdl3::Sdl,
    latency: f32,
    paused: bool,
}

impl SdlAudio {
    pub fn open(rate: u32, mix: MixFn) -> Result<Self, String> {
        let sdl = sdl3::init().map_err(|error| format!("SDL init failed: {error}"))?;
        let audio = sdl
            .audio()
            .map_err(|error| format!("SDL audio subsystem failed: {error}"))?;
        let spec = AudioSpec {
            freq: Some(rate as i32),
            channels: Some(2),
            format: Some(AudioFormat::s16_sys()),
        };
        let device = audio
            .open_playback_device(&spec)
            .map_err(|error| format!("SDL audio device failed: {error}"))?;
        let latency = device
            .format()
            .ok()
            .and_then(|(device_spec, frames)| {
                let freq = device_spec.freq?;
                let frames = frames?;
                (freq > 0).then_some(2.0 * frames as f32 / freq as f32)
            })
            .unwrap_or(0.04);
        let stream = device
            .open_playback_stream_with_callback(
                &spec,
                MixCallback {
                    mix,
                    buffer: Vec::new(),
                },
            )
            .map_err(|error| format!("SDL audio stream failed: {error}"))?;
        stream
            .resume()
            .map_err(|error| format!("SDL audio resume failed: {error}"))?;
        Ok(Self {
            stream,
            _device: device,
            _audio: audio,
            _sdl: sdl,
            latency,
            paused: false,
        })
    }
}

impl Audio for SdlAudio {
    fn latency(&self) -> f32 {
        self.latency
    }

    fn set_paused(&mut self, paused: bool) -> Result<(), String> {
        if paused == self.paused {
            return Ok(());
        }
        let result = if paused {
            self.stream.pause()
        } else {
            self.stream.resume()
        };
        result.map_err(|error| format!("SDL audio pause/resume failed: {error}"))?;
        self.paused = paused;
        Ok(())
    }
}

/// Opens SDL3 playback devices for the wgpu backend.
pub struct SdlAudioFactory;

impl AudioFactory for SdlAudioFactory {
    fn open(rate: u32, mix: MixFn) -> Result<Box<dyn Audio>, String> {
        Ok(Box::new(SdlAudio::open(rate, mix)?))
    }
}
