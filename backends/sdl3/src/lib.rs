//! SDL3 shell: window, keyboard/mouse input, fullscreen, raw window handles
//! for GPU renderers, a CPU presenter for software frames, and SDL3 audio
//! output.
//!
//! The shell knows nothing about rendering APIs: GPU renderers (for example
//! `phoenix-renderer-wgpu`) obtain [`WindowHandles`] through
//! [`Shell::window_handles`] and create their own surface, while CPU renderers
//! (`Software`/`Null`) hand finished pixels to [`Shell::present_pixels`], which
//! scales and blits them into the SDL window surface. SDL3 is built from
//! source through the `sdl3` crate so PC builds are self-contained.
//!
//! The crate is safe Rust: SDL3 calls are wrapped by the `sdl3` crate and raw
//! handles are copied out through the `raw-window-handle` traits.

#![forbid(unsafe_code)]

use phoenix_backend::phoenix_core::geom::{v2, Vec2};
use phoenix_backend::phoenix_core::input::{Input, Key};
use phoenix_backend::{Audio, AudioFactory, Config, MixFn, Shell, ShellKind, WindowHandles};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use sdl3::audio::{AudioCallback, AudioFormat, AudioSpec, AudioStream};
use sdl3::event::{Event, WindowEvent};
use sdl3::keyboard::Keycode;
use sdl3::pixels::PixelFormatDetails;

/// SDL3 window shell.
pub struct Sdl3Shell {
    window: sdl3::video::Window,
    event_pump: sdl3::EventPump,
    config: Config,
    _sdl: sdl3::Sdl,
}

impl Sdl3Shell {
    /// Opens an SDL3 window using `config.width`/`height`, title and
    /// fullscreen preference.
    pub fn open(config: &Config) -> Result<Self, String> {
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
        let event_pump = sdl
            .event_pump()
            .map_err(|error| format!("SDL event pump failed: {error}"))?;
        Ok(Self {
            window,
            event_pump,
            config: config.clone(),
            _sdl: sdl,
        })
    }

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

fn mouse_button_slot(button: sdl3::mouse::MouseButton) -> Option<usize> {
    match button {
        sdl3::mouse::MouseButton::Left => Some(0),
        sdl3::mouse::MouseButton::Right => Some(1),
        sdl3::mouse::MouseButton::Middle => Some(2),
        _ => None,
    }
}

impl Shell for Sdl3Shell {
    fn kind(&self) -> ShellKind {
        ShellKind::Sdl3
    }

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

    fn size(&self) -> (u32, u32) {
        let size = self.window.size_in_pixels();
        (size.0.max(1), size.1.max(1))
    }

    fn title(&self) -> &str {
        &self.config.title
    }

    fn set_fullscreen(&mut self, on: bool) -> Result<(), String> {
        self.window
            .set_fullscreen(on)
            .map_err(|error| format!("SDL fullscreen failed: {error}"))
    }

    fn window_handles(&self) -> Option<WindowHandles> {
        let window = self.window.window_handle().ok()?;
        let display = self.window.display_handle().ok()?;
        Some(WindowHandles {
            window: window.as_raw(),
            display: display.as_raw(),
        })
    }

    fn present_pixels(&mut self, pixels: &[u32], width: u32, height: u32) -> Result<(), String> {
        let (lw, lh) = (width as usize, height as usize);
        if lw == 0 || lh == 0 || pixels.is_empty() {
            return Ok(());
        }
        if pixels.len() < lw * lh {
            return Err(format!(
                "present_pixels: expected at least {} pixels ({lw}x{lh}), got {}",
                lw * lh,
                pixels.len()
            ));
        }
        let mut surface = self
            .window
            .surface(&self.event_pump)
            .map_err(|error| format!("SDL window surface failed: {error}"))?;
        let format = surface.pixel_format();
        let details = format.details();
        let bpp = details.bytes_per_pixel as usize;
        if !format.is_packed() || !(1..=4).contains(&bpp) {
            return Err(format!(
                "SDL3 CPU presentation does not support window surface format {format:?}"
            ));
        }
        let layout = PixelLayout::from_details(&details);
        let (sw, sh) = (surface.width() as usize, surface.height() as usize);
        let pitch = surface.pitch() as usize;
        surface.with_lock_mut(|dst| blit_pixels(dst, pitch, sw, sh, layout, pixels, lw, lh))?;
        surface
            .finish()
            .map_err(|error| format!("SDL window surface update failed: {error}"))
    }
}

/// Packed pixel layout of an SDL window surface, derived from its masks.
#[derive(Clone, Copy, Debug)]
struct PixelLayout {
    bytes_per_pixel: usize,
    r_mask: u32,
    g_mask: u32,
    b_mask: u32,
    a_mask: u32,
    r_bits: u8,
    g_bits: u8,
    b_bits: u8,
    a_bits: u8,
    r_shift: u8,
    g_shift: u8,
    b_shift: u8,
    a_shift: u8,
}

impl PixelLayout {
    fn from_details(details: &PixelFormatDetails) -> Self {
        Self {
            bytes_per_pixel: details.bytes_per_pixel as usize,
            r_mask: details.r_mask,
            g_mask: details.g_mask,
            b_mask: details.b_mask,
            a_mask: details.a_mask,
            r_bits: details.r_bits,
            g_bits: details.g_bits,
            b_bits: details.b_bits,
            a_bits: details.a_bits,
            r_shift: details.r_shift,
            g_shift: details.g_shift,
            b_shift: details.b_shift,
            a_shift: details.a_shift,
        }
    }

    fn pack(self, pixel: u32) -> u32 {
        fn channel(v: u32, bits: u8, shift: u8, mask: u32) -> u32 {
            if bits == 0 || mask == 0 {
                return 0;
            }
            let scaled = if bits >= 8 {
                v << (bits - 8)
            } else {
                v >> (8 - bits)
            };
            (scaled << shift) & mask
        }
        let r = (pixel >> 16) & 0xff;
        let g = (pixel >> 8) & 0xff;
        let b = pixel & 0xff;
        let a = (pixel >> 24) & 0xff;
        channel(r, self.r_bits, self.r_shift, self.r_mask)
            | channel(g, self.g_bits, self.g_shift, self.g_mask)
            | channel(b, self.b_bits, self.b_shift, self.b_mask)
            | channel(a, self.a_bits, self.a_shift, self.a_mask)
    }
}

/// Scales `pixels` (0xAARRGGBB) into a packed SDL surface, keeping the aspect
/// ratio with black letterbox bars.
#[allow(clippy::too_many_arguments)]
fn blit_pixels(
    dst: &mut [u8],
    pitch: usize,
    sw: usize,
    sh: usize,
    layout: PixelLayout,
    pixels: &[u32],
    lw: usize,
    lh: usize,
) -> Result<(), String> {
    let bpp = layout.bytes_per_pixel;
    if lw == 0 || lh == 0 || sw == 0 || sh == 0 {
        return Ok(());
    }
    if pixels.len() < lw * lh {
        return Err(format!(
            "present_pixels: expected at least {} pixels ({lw}x{lh}), got {}",
            lw * lh,
            pixels.len()
        ));
    }
    if pitch < sw * bpp || dst.len() < pitch * sh {
        return Err("present_pixels: SDL surface buffer is smaller than expected".to_owned());
    }
    dst.fill(0);
    let scale = (sw as f32 / lw as f32).min(sh as f32 / lh as f32);
    let dw = ((lw as f32 * scale).round() as usize).clamp(1, sw);
    let dh = ((lh as f32 * scale).round() as usize).clamp(1, sh);
    let ox = (sw - dw) / 2;
    let oy = (sh - dh) / 2;
    for y in 0..dh {
        let sy = (y * lh / dh).min(lh - 1);
        let src_row = &pixels[sy * lw..sy * lw + lw];
        let row_start = (oy + y) * pitch + ox * bpp;
        let row = &mut dst[row_start..row_start + dw * bpp];
        for x in 0..dw {
            let sx = (x * lw / dw).min(lw - 1);
            let bytes = layout.pack(src_row[sx]).to_ne_bytes();
            let out = if cfg!(target_endian = "big") {
                &bytes[4 - bpp..]
            } else {
                &bytes[..bpp]
            };
            row[x * bpp..(x + 1) * bpp].copy_from_slice(out);
        }
    }
    Ok(())
}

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
pub struct Sdl3Audio {
    // Drop order: the stream must be destroyed before its device and subsystem.
    stream: sdl3::audio::AudioStreamWithCallback<MixCallback>,
    _device: sdl3::audio::AudioDevice,
    _audio: sdl3::AudioSubsystem,
    _sdl: sdl3::Sdl,
    latency: f32,
    paused: bool,
}

impl Sdl3Audio {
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

impl Audio for Sdl3Audio {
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

/// Opens SDL3 playback devices for the SDL3 shell.
pub struct Sdl3AudioFactory;

impl AudioFactory for Sdl3AudioFactory {
    fn open(rate: u32, mix: MixFn) -> Result<Box<dyn Audio>, String> {
        Ok(Box::new(Sdl3Audio::open(rate, mix)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packs_argb_into_xrgb8888_and_rgb565() {
        let xrgb = PixelLayout {
            bytes_per_pixel: 4,
            r_mask: 0x00ff_0000,
            g_mask: 0x0000_ff00,
            b_mask: 0x0000_00ff,
            a_mask: 0,
            r_bits: 8,
            g_bits: 8,
            b_bits: 8,
            a_bits: 0,
            r_shift: 16,
            g_shift: 8,
            b_shift: 0,
            a_shift: 0,
        };
        assert_eq!(xrgb.pack(0xff12_3456), 0x0012_3456);
        let rgb565 = PixelLayout {
            bytes_per_pixel: 2,
            r_mask: 0xf800,
            g_mask: 0x07e0,
            b_mask: 0x001f,
            a_mask: 0,
            r_bits: 5,
            g_bits: 6,
            b_bits: 5,
            a_bits: 0,
            r_shift: 11,
            g_shift: 5,
            b_shift: 0,
            a_shift: 0,
        };
        assert_eq!(rgb565.pack(0xffff_ffff), 0xffff);
        assert_eq!(rgb565.pack(0xffff_0000), 0xf800);
        assert_eq!(rgb565.pack(0xff00_ff00), 0x07e0);
    }

    #[test]
    fn blit_scales_nearest_and_letterboxes() {
        let layout = PixelLayout {
            bytes_per_pixel: 4,
            r_mask: 0x00ff_0000,
            g_mask: 0x0000_ff00,
            b_mask: 0x0000_00ff,
            a_mask: 0,
            r_bits: 8,
            g_bits: 8,
            b_bits: 8,
            a_bits: 0,
            r_shift: 16,
            g_shift: 8,
            b_shift: 0,
            a_shift: 0,
        };
        let src = [0xffff_0000, 0xff00_00ff];
        let mut dst = vec![0xaa; 4 * 4 * 4];
        blit_pixels(&mut dst, 16, 4, 4, layout, &src, 2, 1).unwrap();
        let px = |x: usize, y: usize| {
            let o = y * 16 + x * 4;
            u32::from_le_bytes([dst[o], dst[o + 1], dst[o + 2], dst[o + 3]])
        };
        assert_eq!(px(0, 0), 0);
        assert_eq!(px(0, 1), 0x00ff_0000);
        assert_eq!(px(3, 1), 0x0000_00ff);
        assert_eq!(px(3, 2), 0x0000_00ff);
        assert_eq!(px(0, 3), 0);
    }
}
