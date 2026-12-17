//! Linux framebuffer backend (`/dev/fb0`), no X11/Wayland/GPU.
//!
//! The game renders at its logical resolution and this backend scales it
//! (nearest) into the framebuffer's BGR/ARGB rows. Input is empty for now;
//! a game can still inject `Input` directly or pair it with evdev.

#![cfg(target_os = "linux")]

use std::fs::{File, OpenOptions};
use std::os::fd::AsRawFd;

use phoenix_backend::{Effect, Frame};
use phoenix_core::color::Color;
use phoenix_core::gfx::soft::Target;
use phoenix_core::input::Input;

#[repr(C)]
#[derive(Clone, Copy)]
struct FbBitfield {
    offset: u32,
    length: u32,
    msb_right: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct FbVar {
    xres: u32,
    yres: u32,
    xres_virtual: u32,
    yres_virtual: u32,
    xoffset: u32,
    yoffset: u32,
    bits_per_pixel: u32,
    grayscale: u32,
    red: FbBitfield,
    green: FbBitfield,
    blue: FbBitfield,
    transp: FbBitfield,
    nonstd: u32,
    activate: u32,
    height: u32,
    width: u32,
    accel_flags: u32,
    pixclock: u32,
    left_margin: u32,
    right_margin: u32,
    upper_margin: u32,
    lower_margin: u32,
    hsync_len: u32,
    vsync_len: u32,
    sync: u32,
    vmode: u32,
    rotate: u32,
    colorspace: u32,
    reserved: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct FbFix {
    id: [u8; 16],
    smem_start: libc::c_ulong,
    smem_len: u32,
    type_: u32,
    type_aux: u32,
    visual: u32,
    xpanstep: u16,
    ypanstep: u16,
    ywrapstep: u16,
    line_length: u32,
    mmio_start: libc::c_ulong,
    mmio_len: u32,
    accel: u32,
    capabilities: u16,
    reserved: [u16; 2],
}

impl Default for FbVar {
    fn default() -> Self {
        // SAFETY: all fields are integers/bitfields, zero is valid.
        unsafe { core::mem::zeroed() }
    }
}
impl Default for FbFix {
    fn default() -> Self {
        // SAFETY: all fields are integers/arrays, zero is valid.
        unsafe { core::mem::zeroed() }
    }
}

const FBIOGET_VSCREENINFO: libc::c_ulong = 0x4600;
const FBIOGET_FSCREENINFO: libc::c_ulong = 0x4602;

pub struct FbVideo {
    file: File,
    map: *mut u8,
    len: usize,
    screen: (u32, u32),
    bpp: u32,
    line: usize,
    logical: (u32, u32),
    px: Vec<u32>,
    workers: usize,
    title: String,
}

impl FbVideo {
    /// Opens `path` (usually `/dev/fb0`); `logical` is the game canvas.
    pub fn open(path: &str, logical: (u32, u32), title: &str) -> Result<FbVideo, String> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .map_err(|e| format!("{path}: {e}"))?;
        let mut vinfo = FbVar::default();
        let mut finfo = FbFix::default();
        // SAFETY: the ioctls fill the C structs whose sizes match the kernel
        // ABI prefixes we declared; the fd is valid for `file`.
        unsafe {
            if libc::ioctl(file.as_raw_fd(), FBIOGET_VSCREENINFO, &mut vinfo) < 0 {
                return Err("FBIOGET_VSCREENINFO failed".into());
            }
            if libc::ioctl(file.as_raw_fd(), FBIOGET_FSCREENINFO, &mut finfo) < 0 {
                return Err("FBIOGET_FSCREENINFO failed".into());
            }
            let len = finfo.smem_len as usize;
            let map = libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                file.as_raw_fd(),
                0,
            );
            if map == libc::MAP_FAILED {
                return Err("mmap /dev/fb0 failed".into());
            }
            let (lw, lh) = logical;
            Ok(FbVideo {
                file,
                map: map.cast(),
                len,
                screen: (vinfo.xres, vinfo.yres),
                bpp: vinfo.bits_per_pixel,
                line: finfo.line_length as usize,
                logical,
                px: vec![0u32; (lw * lh) as usize],
                workers: phoenix_core::parallel::threads(),
                title: title.into(),
            })
        }
    }

    pub fn pixels(&self) -> &[u32] {
        &self.px
    }

    fn blit(&mut self) {
        let (sw, sh) = self.screen;
        let (lw, lh) = (self.logical.0 as usize, self.logical.1 as usize);
        let scale = (sw as f32 / lw as f32).min(sh as f32 / lh as f32);
        let dw = (lw as f32 * scale) as usize;
        let dh = (lh as f32 * scale) as usize;
        let ox = (sw as usize - dw) / 2;
        let oy = (sh as usize - dh) / 2;
        // SAFETY: `map` covers `len` bytes; we only write inside the visible
        // rows (line <= line_length, bpp checked below).
        unsafe {
            let bytes = std::slice::from_raw_parts_mut(self.map, self.len);
            let bpp = (self.bpp / 8) as usize;
            for y in 0..dh {
                let ly = (y as f32 / scale) as usize;
                let row = oy + y;
                if row >= sh as usize {
                    break;
                }
                for x in 0..dw {
                    let lx = (x as f32 / scale) as usize;
                    let p = self.px[ly.min(lh - 1) * lw + lx.min(lw - 1)];
                    let off = row * self.line + (ox + x) * bpp;
                    if off + bpp > bytes.len() {
                        continue;
                    }
                    let (r, g, b) = ((p >> 16) as u8, (p >> 8) as u8, p as u8);
                    match bpp {
                        4 => bytes[off..off + 4].copy_from_slice(&[b, g, r, 0xff]),
                        3 => bytes[off..off + 3].copy_from_slice(&[b, g, r]),
                        2 => {
                            let v = (((r as u16 >> 3) << 11)
                                | ((g as u16 >> 2) << 5)
                                | (b as u16 >> 3))
                                .to_le_bytes();
                            bytes[off..off + 2].copy_from_slice(&v);
                        }
                        _ => break,
                    }
                }
            }
        }
    }
}

impl phoenix_backend::Video for FbVideo {
    fn poll(&mut self, _input: &mut Input) {}

    fn render(&mut self, frame: &Frame<'_, '_>, effects: &[Effect]) -> Result<(), String> {
        let (w, h) = (self.logical.0 as usize, self.logical.1 as usize);
        let mut target = Target::new(&mut self.px, w, h);
        target.clear(Color::BLACK);
        target.render_frame_parallel_with(frame, effects, self.workers);
        Ok(())
    }

    fn present(&mut self) -> Result<(), String> {
        self.blit();
        Ok(())
    }

    fn size(&self) -> (u32, u32) {
        self.screen
    }

    fn title(&self) -> &str {
        &self.title
    }

    fn capture(&mut self) -> Option<(Vec<u32>, u32, u32)> {
        Some((self.px.clone(), self.logical.0, self.logical.1))
    }
}

impl Drop for FbVideo {
    fn drop(&mut self) {
        // SAFETY: `map`/`len` came from mmap in `open`.
        unsafe {
            libc::munmap(self.map.cast(), self.len);
        }
        let _ = &self.file;
    }
}

/// No audio device on a raw framebuffer; the game runs silently.
pub struct FbAudio;

impl phoenix_backend::Audio for FbAudio {
    fn latency(&self) -> f32 {
        0.0
    }
}

pub struct FbAudioFactory;

impl phoenix_backend::AudioFactory for FbAudioFactory {
    fn open(
        _rate: u32,
        _mix: phoenix_backend::MixFn,
    ) -> Result<Box<dyn phoenix_backend::Audio>, String> {
        Err("framebuffer backend has no audio; use SDL/ALSA/PS2 audio".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kernel_abi_sizes() {
        assert_eq!(core::mem::size_of::<FbVar>(), 160);
        #[cfg(target_pointer_width = "64")]
        assert_eq!(core::mem::size_of::<FbFix>(), 80);
        #[cfg(target_pointer_width = "32")]
        assert_eq!(core::mem::size_of::<FbFix>(), 72);
    }
}
