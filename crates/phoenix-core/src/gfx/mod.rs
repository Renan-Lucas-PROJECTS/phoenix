//! Graphics: the game records a [`DrawList`] of triangles (like Godot's
//! canvas renderer); a backend draws it.
//!
//! * [`soft`] — the portable CPU backend (`no_std`), used for headless
//!   captures, tests and any machine without a GPU.
//! * GPU backends live in the platform crates (OpenGL 3.3 on PC; a console
//!   can feed the same triangles to its own GPU, e.g. the PS2's GS).
//!
//! Colors in vertices are premultiplied. Shapes are anti-aliased with
//! geometry (a 1 px feather ring that fades to transparent), the way Godot
//! does it, so every backend gets the same edges.
//!
//! Effects are small per-pixel programs (planet shading, gradients...): the
//! game provides each one twice, as GLSL text and as a Rust function for the
//! CPU backend ([`Effect`]).

mod draw;
pub mod soft;

#[cfg(feature = "ui")]
pub(crate) use draw::{offsets, vtx};
pub use draw::{DrawList, MAX_POINTS};

use crate::color::Premul;
use crate::geom::{v2, Rect, Vec2};
use crate::math;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blend {
    /// Normal "over" blending (premultiplied: ONE, ONE_MINUS_SRC_ALPHA).
    Mix,
    /// Additive (Godot `BLEND_MODE_ADD`: ONE, ONE).
    Add,
    /// Subtractive (the PS1's semi-transparency mode 2: `B - F`), used by
    /// PSXFunkin's transition gradient.
    Sub,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// 4 bytes per texel, premultiplied alpha.
    Rgba8Premul,
    /// 1 byte per texel: coverage/alpha (white).
    A8,
    /// A 256-entry palette (RGBA8 premultiplied, 1024 bytes), then 1 byte
    /// per texel with rows of [`Texture::pitch`] bytes. The PS1 sheets are
    /// paletted; this keeps them a quarter of the RGBA size and maps 1:1 to
    /// the PS2 GS's PSMT8.
    Indexed8,
}

/// Bytes of an [`Format::Indexed8`] palette.
pub const PALETTE_BYTES: usize = 1024;

/// Read-only image data (usually baked into the executable). Backends key
/// their GPU copies by the address of the data, so a texture must not move
/// while a backend knows it (baked statics never do).
#[derive(Clone, Copy, Debug)]
pub struct Texture<'a> {
    pub w: u16,
    pub h: u16,
    pub format: Format,
    pub data: &'a [u8],
}

impl<'a> Texture<'a> {
    pub const fn new(w: u16, h: u16, format: Format, data: &'a [u8]) -> Self {
        Texture { w, h, format, data }
    }

    pub fn size(&self) -> Vec2 {
        v2(self.w as f32, self.h as f32)
    }

    /// The whole texture as a source rectangle.
    pub fn full(&self) -> Rect {
        Rect {
            pos: Vec2::ZERO,
            size: self.size(),
        }
    }

    pub fn expected_len(w: u16, h: u16, format: Format) -> usize {
        let px = w as usize * h as usize;
        match format {
            Format::Rgba8Premul => px * 4,
            Format::A8 => px,
            Format::Indexed8 => PALETTE_BYTES + Self::pitch_of(w) * h as usize,
        }
    }

    /// Row stride of [`Format::Indexed8`] indices: the width rounded up to
    /// 16 (whole quadwords per row, as DMA uploads want).
    pub const fn pitch_of(w: u16) -> usize {
        (w as usize + 15) & !15
    }

    pub fn pitch(&self) -> usize {
        Self::pitch_of(self.w)
    }

    /// The palette and the indices of an [`Format::Indexed8`] texture.
    pub fn indexed(&self) -> Option<(&'a [u8], &'a [u8])> {
        if self.format != Format::Indexed8 || !self.is_valid() {
            return None;
        }
        Some(self.data.split_at(PALETTE_BYTES))
    }

    pub fn is_valid(&self) -> bool {
        self.w > 0
            && self.h > 0
            && self.data.len() >= Self::expected_len(self.w, self.h, self.format)
    }

    /// Identity used by GPU backends to cache uploads.
    pub fn key(&self) -> usize {
        self.data.as_ptr() as usize
    }

    /// Texel at integer coordinates, clamped to the edges.
    pub fn texel(&self, x: i32, y: i32) -> Premul {
        if !self.is_valid() {
            return Premul::default();
        }
        let x = x.clamp(0, self.w as i32 - 1) as usize;
        let y = y.clamp(0, self.h as i32 - 1) as usize;
        let i = y * self.w as usize + x;
        const K: f32 = 1.0 / 255.0;
        match self.format {
            Format::Rgba8Premul => {
                let p = &self.data[i * 4..i * 4 + 4];
                Premul {
                    r: p[0] as f32 * K,
                    g: p[1] as f32 * K,
                    b: p[2] as f32 * K,
                    a: p[3] as f32 * K,
                }
            }
            Format::A8 => {
                let a = self.data[i] as f32 * K;
                Premul {
                    r: a,
                    g: a,
                    b: a,
                    a,
                }
            }
            Format::Indexed8 => {
                let c = self.data[PALETTE_BYTES + y * self.pitch() + x] as usize * 4;
                let p = &self.data[c..c + 4];
                Premul {
                    r: p[0] as f32 * K,
                    g: p[1] as f32 * K,
                    b: p[2] as f32 * K,
                    a: p[3] as f32 * K,
                }
            }
        }
    }

    /// Bilinear sample at texel-space coordinates (texel centers at +0.5),
    /// clamp-to-edge. Fixed-point weights: this is the CPU hot loop.
    #[inline]
    pub fn sample(&self, u: f32, v: f32) -> Premul {
        if !self.is_valid() {
            return Premul::default();
        }
        let fx = u - 0.5;
        let fy = v - 0.5;
        let x0f = math::floor(fx);
        let y0f = math::floor(fy);
        let tx = ((fx - x0f) * 256.0) as u32;
        let ty = ((fy - y0f) * 256.0) as u32;
        let (w, h) = (self.w as i32, self.h as i32);
        let xi = math::clamp(x0f, -1.0, w as f32) as i32;
        let yi = math::clamp(y0f, -1.0, h as f32) as i32;
        let x0 = xi.clamp(0, w - 1) as usize;
        let x1 = (xi + 1).clamp(0, w - 1) as usize;
        let y0 = yi.clamp(0, h - 1) as usize;
        let y1 = (yi + 1).clamp(0, h - 1) as usize;
        let row0 = y0 * self.w as usize;
        let row1 = y1 * self.w as usize;
        let (ix, iy) = (256 - tx, 256 - ty);
        const K: f32 = 1.0 / (255.0 * 65536.0);
        // In range: coordinates are clamped and `is_valid()` holds.
        let d = self.data;
        match self.format {
            Format::Rgba8Premul => {
                let (a, b, c, e) = (
                    (row0 + x0) * 4,
                    (row0 + x1) * 4,
                    (row1 + x0) * 4,
                    (row1 + x1) * 4,
                );
                let ch = |o: usize| {
                    let top = d[a + o] as u32 * ix + d[b + o] as u32 * tx;
                    let bot = d[c + o] as u32 * ix + d[e + o] as u32 * tx;
                    (top * iy + bot * ty) as f32 * K
                };
                Premul {
                    r: ch(0),
                    g: ch(1),
                    b: ch(2),
                    a: ch(3),
                }
            }
            Format::Indexed8 => {
                let pitch = self.pitch();
                let idx = |y: usize, x: usize| d[PALETTE_BYTES + y * pitch + x] as usize * 4;
                let (a, b, c, e) = (idx(y0, x0), idx(y0, x1), idx(y1, x0), idx(y1, x1));
                let ch = |o: usize| {
                    let top = d[a + o] as u32 * ix + d[b + o] as u32 * tx;
                    let bot = d[c + o] as u32 * ix + d[e + o] as u32 * tx;
                    (top * iy + bot * ty) as f32 * K
                };
                Premul {
                    r: ch(0),
                    g: ch(1),
                    b: ch(2),
                    a: ch(3),
                }
            }
            Format::A8 => {
                let top = d[row0 + x0] as u32 * ix + d[row0 + x1] as u32 * tx;
                let bot = d[row1 + x0] as u32 * ix + d[row1 + x1] as u32 * tx;
                let a = (top * iy + bot * ty) as f32 * K;
                Premul {
                    r: a,
                    g: a,
                    b: a,
                    a,
                }
            }
        }
    }
}

/// One vertex: position in logical pixels, texture coordinates (0..1 over
/// the texture, or over the quad for effects without texture), and a
/// premultiplied color.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct Vertex {
    pub pos: [f32; 2],
    pub uv: [f32; 2],
    pub color: [f32; 4],
}

/// Effect 0 is the plain "texture × color" program.
pub type EffectId = u16;
pub const NO_EFFECT: EffectId = 0;
pub const PARAMS: usize = 16;

/// What an effect sees for one pixel.
#[derive(Clone, Copy, Debug)]
pub struct Fragment {
    pub uv: Vec2,
    /// Logical position of the pixel center.
    pub pos: Vec2,
    /// Interpolated vertex color (premultiplied).
    pub color: Premul,
    /// Sampled texel (premultiplied), white without a texture.
    pub tex: Premul,
}

/// A per-pixel program, in GLSL for GPUs and in Rust for the CPU backend.
///
/// The GLSL is the body of `vec4 effect(vec2 uv, vec2 pos, vec4 color,
/// vec4 tex)`; parameters are `u_p[0..16]`. Both versions must agree.
#[derive(Clone, Copy)]
pub struct Effect {
    pub name: &'static str,
    pub glsl: &'static str,
    pub soft: fn(&Fragment, &[f32; PARAMS]) -> Premul,
}

/// Integer scissor rectangle in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Scissor {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl Scissor {
    pub fn from_rect(r: Rect) -> Scissor {
        Scissor {
            x0: math::floor(r.pos.x) as i32,
            y0: math::floor(r.pos.y) as i32,
            x1: math::ceil(r.pos.x + r.size.x) as i32,
            y1: math::ceil(r.pos.y + r.size.y) as i32,
        }
    }
    pub fn intersect(self, o: Scissor) -> Scissor {
        Scissor {
            x0: self.x0.max(o.x0),
            y0: self.y0.max(o.y0),
            x1: self.x1.min(o.x1),
            y1: self.y1.min(o.y1),
        }
    }
    pub fn is_empty(&self) -> bool {
        self.x0 >= self.x1 || self.y0 >= self.y1
    }
}

/// Read-only snapshot of a finished `DrawList`, for renderers and worker
/// threads. It borrows only the vertex/index/batch arrays (the allocator is
/// not part of it), so it is `Send + Sync` whenever its textures are.
#[derive(Clone, Copy, Debug)]
pub struct Frame<'t, 'b> {
    pub size: Vec2,
    pub vertices: &'b [Vertex],
    pub indices: &'b [u32],
    pub batches: &'b [Batch<'t>],
}

/// A video backend that consumes a finished [`Frame`]: OpenGL/GLES, the
/// software rasterizer, the PS2 GS, or a future Vulkan backend. The platform
/// owns the window/context; the driver only draws and presents.
pub trait VideoDriver {
    type Error;
    /// Draws one frame. GL backends may ignore `effects` when they already
    /// compiled the shaders named by the batches.
    fn draw(&mut self, frame: &Frame<'_, '_>, effects: &[Effect]) -> Result<(), Self::Error>;
    /// Swaps buffers / flushes; no-op for the CPU target.
    fn present(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
}

/// A run of triangles sharing the same state.
#[derive(Clone, Copy, Debug)]
pub struct Batch<'a> {
    pub texture: Option<&'a Texture<'a>>,
    pub blend: Blend,
    pub effect: EffectId,
    pub params: [f32; PARAMS],
    pub scissor: Option<Scissor>,
    /// Range in the index list.
    pub first: u32,
    pub count: u32,
}

impl Default for Batch<'_> {
    fn default() -> Self {
        Batch {
            texture: None,
            blend: Blend::Mix,
            effect: NO_EFFECT,
            params: [0.0; PARAMS],
            scissor: None,
            first: 0,
            count: 0,
        }
    }
}

impl Batch<'_> {
    /// Compares the batch state with a texture passed apart (shapes choose
    /// it per call without copying a `Batch`).
    pub(crate) fn same_state_with(&self, o: &Batch, texture: Option<&Texture>) -> bool {
        let same_tex = match (self.texture, texture) {
            (None, None) => true,
            (Some(a), Some(b)) => a.key() == b.key(),
            _ => false,
        };
        // Cheap fields first; the parameters only matter with an effect.
        same_tex
            && self.blend == o.blend
            && self.effect == o.effect
            && self.scissor == o.scissor
            && (self.effect == NO_EFFECT || self.params == o.params)
    }
}
