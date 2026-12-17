//! Colors. `Color` is Godot's float color (straight alpha, sRGB values, as the
//! 2D renderer uses them). The rasterizer works in premultiplied alpha.

use crate::math;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

pub const fn rgba(r: f32, g: f32, b: f32, a: f32) -> Color {
    Color { r, g, b, a }
}

pub const fn rgb(r: f32, g: f32, b: f32) -> Color {
    Color { r, g, b, a: 1.0 }
}

impl Default for Color {
    fn default() -> Self {
        Color::WHITE
    }
}

impl Color {
    pub const WHITE: Color = rgb(1.0, 1.0, 1.0);
    pub const BLACK: Color = rgb(0.0, 0.0, 0.0);
    pub const TRANSPARENT: Color = rgba(0.0, 0.0, 0.0, 0.0);

    /// `#rrggbb` or `#rrggbbaa` (the leading `#` is optional).
    pub const fn hex(s: &str) -> Color {
        let b = s.as_bytes();
        let off = if !b.is_empty() && b[0] == b'#' { 1 } else { 0 };
        let n = b.len() - off;
        const fn nib(c: u8) -> u32 {
            match c {
                b'0'..=b'9' => (c - b'0') as u32,
                b'a'..=b'f' => (c - b'a' + 10) as u32,
                b'A'..=b'F' => (c - b'A' + 10) as u32,
                _ => 0,
            }
        }
        const fn byte(b: &[u8], i: usize) -> f32 {
            ((nib(b[i]) << 4) | nib(b[i + 1])) as f32 / 255.0
        }
        let a = if n >= 8 { byte(b, off + 6) } else { 1.0 };
        rgba(byte(b, off), byte(b, off + 2), byte(b, off + 4), a)
    }

    pub const fn with_alpha(self, a: f32) -> Color {
        Color { a, ..self }
    }

    /// Component-wise product (Godot `modulate`).
    pub fn modulate(self, m: Color) -> Color {
        rgba(self.r * m.r, self.g * m.g, self.b * m.b, self.a * m.a)
    }

    pub fn lerp(self, o: Color, t: f32) -> Color {
        rgba(
            math::lerp(self.r, o.r, t),
            math::lerp(self.g, o.g, t),
            math::lerp(self.b, o.b, t),
            math::lerp(self.a, o.a, t),
        )
    }

    pub fn premul(self) -> Premul {
        let a = math::saturate(self.a);
        Premul {
            r: math::saturate(self.r) * a,
            g: math::saturate(self.g) * a,
            b: math::saturate(self.b) * a,
            a,
        }
    }
}

/// Premultiplied color, every channel in [0, 1].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Premul {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Premul {
    pub fn scale(self, k: f32) -> Premul {
        Premul {
            r: self.r * k,
            g: self.g * k,
            b: self.b * k,
            a: self.a * k,
        }
    }
}

/// Packs to the framebuffer format, 0xAARRGGBB.
pub fn pack(r: f32, g: f32, b: f32) -> u32 {
    let c = |v: f32| (math::saturate(v) * 255.0 + 0.5) as u32;
    0xff00_0000 | (c(r) << 16) | (c(g) << 8) | c(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_parses() {
        let c = Color::hex("#ff8a1f");
        assert!((c.r - 1.0).abs() < 1e-6 && (c.g - 138.0 / 255.0).abs() < 1e-6 && c.a == 1.0);
        let c = Color::hex("00000080");
        assert!((c.a - 128.0 / 255.0).abs() < 1e-6);
    }

    #[test]
    fn premul_and_pack() {
        let p = rgba(1.0, 0.5, 0.0, 0.5).premul();
        assert_eq!(
            p,
            Premul {
                r: 0.5,
                g: 0.25,
                b: 0.0,
                a: 0.5
            }
        );
        assert_eq!(pack(1.0, 0.0, 0.5), 0xffff0080);
        assert_eq!(pack(2.0, -1.0, 0.0), 0xffff0000);
    }
}
