//! Bitmap fonts baked at one pixel size (baked by an external tool), laid out
//! like Godot's TextServer: advance + kerning, baseline at `ascent`, line
//! height `ascent + descent`.

use crate::color::Color;
use crate::geom::{rect, v2, Vec2, Xform};
use crate::gfx::{DrawList, Texture};
use crate::math;
use crate::mem::FixedVec;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Glyph {
    pub ch: u32,
    /// Bitmap rectangle in the atlas.
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
    /// Bitmap offset from the pen position: `left` to the right, `top`
    /// down from the baseline (negative above it).
    pub left: i16,
    pub top: i16,
    pub advance: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Kern {
    pub left: u32,
    pub right: u32,
    pub amount: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Font<'a> {
    pub size: u16,
    pub ascent: f32,
    pub descent: f32,
    /// Sorted by `ch`.
    pub glyphs: &'a [Glyph],
    /// Sorted by `(left, right)`.
    pub kerning: &'a [Kern],
    pub atlas: Texture<'a>,
}

/// Character drawn for anything the font does not have.
const FALLBACK: u32 = '?' as u32;

impl<'a> Font<'a> {
    pub fn height(&self) -> f32 {
        self.ascent + self.descent
    }

    pub fn glyph(&self, ch: char) -> Option<&Glyph> {
        let c = ch as u32;
        self.glyphs
            .binary_search_by_key(&c, |g| g.ch)
            .ok()
            .and_then(|i| self.glyphs.get(i))
            .or_else(|| {
                self.glyphs
                    .binary_search_by_key(&FALLBACK, |g| g.ch)
                    .ok()
                    .and_then(|i| self.glyphs.get(i))
            })
    }

    pub fn kern(&self, a: char, b: char) -> f32 {
        let key = (a as u32, b as u32);
        match self
            .kerning
            .binary_search_by(|k| (k.left, k.right).cmp(&key))
        {
            Ok(i) => self.kerning[i].amount,
            Err(_) => 0.0,
        }
    }

    /// Width of one line of text (advances + kerning + tracking between
    /// characters).
    pub fn measure(&self, text: &str) -> f32 {
        self.measure_tracked(text, 0.0)
    }

    pub fn measure_tracked(&self, text: &str, tracking: f32) -> f32 {
        let mut w = 0.0;
        let mut prev: Option<char> = None;
        let mut n = 0;
        for ch in text.chars() {
            if let Some(p) = prev {
                w += self.kern(p, ch);
            }
            w += self.glyph(ch).map(|g| g.advance).unwrap_or(0.0);
            prev = Some(ch);
            n += 1;
        }
        if n > 1 {
            w += tracking * (n - 1) as f32;
        }
        w
    }

    /// Draws one line with its baseline at `pos.y`; returns the width.
    pub fn draw<'d>(&'d self, dl: &mut DrawList<'d>, pos: Vec2, text: &str, color: Color) -> f32 {
        self.draw_ex(dl, pos, text, color, Xform::IDENTITY, 0.0)
    }

    /// Full version: `xf` transforms the laid-out line (rotation, scale);
    /// `tracking` adds space between characters. Untransformed text is
    /// snapped to whole pixels, like Godot's.
    pub fn draw_ex<'d>(
        &'d self,
        dl: &mut DrawList<'d>,
        pos: Vec2,
        text: &str,
        color: Color,
        xf: Xform,
        tracking: f32,
    ) -> f32 {
        let snap = xf.is_translation();
        let mut pen = pos.x;
        let base = if snap {
            math::round(pos.y + xf.origin.y) - xf.origin.y
        } else {
            pos.y
        };
        let mut prev: Option<char> = None;
        for ch in text.chars() {
            if let Some(p) = prev {
                pen += self.kern(p, ch) + tracking;
            }
            prev = Some(ch);
            let Some(g) = self.glyph(ch) else { continue };
            if g.w > 0 && g.h > 0 {
                let mut gx = pen + g.left as f32;
                if snap {
                    gx = math::round(gx + xf.origin.x) - xf.origin.x;
                }
                let gy = base + g.top as f32;
                let size = v2(g.w as f32, g.h as f32);
                let place = xf * Xform::translation(v2(gx, gy));
                dl.image(
                    &self.atlas,
                    rect(g.x as f32, g.y as f32, size.x, size.y),
                    place,
                    size,
                    color,
                );
            }
            pen += g.advance;
        }
        pen - pos.x
    }
}

/// A line of wrapped text: byte range in the source string.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Line {
    pub start: usize,
    pub end: usize,
}

/// Word-wraps `text` to `width` like Godot's `AUTOWRAP_WORD`: breaks at
/// spaces, a word longer than the line stays whole, spaces at the break are
/// dropped. Returns `false` if `out` ran out of room.
pub fn wrap<const N: usize>(
    font: &Font,
    text: &str,
    width: f32,
    out: &mut FixedVec<Line, N>,
) -> bool {
    out.clear();
    let bytes = text.as_bytes();
    let mut line_start = 0;
    let mut last_break: Option<usize> = None; // index of a space
    let mut i = 0;
    while i <= bytes.len() {
        let at_end = i == bytes.len();
        if at_end || bytes[i] == b' ' {
            let candidate = &text[line_start..i];
            if font.measure(candidate) > width {
                if let Some(sp) = last_break {
                    if out
                        .push(Line {
                            start: line_start,
                            end: sp,
                        })
                        .is_err()
                    {
                        return false;
                    }
                    line_start = sp + 1;
                    last_break = None;
                    // Re-check the same position against the new line.
                    continue;
                }
            }
            if !at_end {
                last_break = Some(i);
            }
        }
        i += 1;
    }
    out.push(Line {
        start: line_start,
        end: bytes.len(),
    })
    .is_ok()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::gfx::Format;

    // A fake monospace font: every glyph is a 2x3 block, advance 4.
    static ATLAS: [u8; 6] = [255; 6];
    static GLYPHS: [Glyph; 4] = [
        Glyph {
            ch: ' ' as u32,
            x: 0,
            y: 0,
            w: 0,
            h: 0,
            left: 0,
            top: 0,
            advance: 4.0,
        },
        Glyph {
            ch: '?' as u32,
            x: 0,
            y: 0,
            w: 2,
            h: 3,
            left: 0,
            top: -3,
            advance: 4.0,
        },
        Glyph {
            ch: 'A' as u32,
            x: 0,
            y: 0,
            w: 2,
            h: 3,
            left: 0,
            top: -3,
            advance: 4.0,
        },
        Glyph {
            ch: 'V' as u32,
            x: 0,
            y: 0,
            w: 2,
            h: 3,
            left: 1,
            top: -3,
            advance: 4.0,
        },
    ];
    static KERNING: [Kern; 1] = [Kern {
        left: 'A' as u32,
        right: 'V' as u32,
        amount: -1.0,
    }];

    pub fn fake_font() -> Font<'static> {
        Font {
            size: 4,
            ascent: 3.0,
            descent: 1.0,
            glyphs: &GLYPHS,
            kerning: &KERNING,
            atlas: Texture::new(2, 3, Format::A8, &ATLAS),
        }
    }

    #[test]
    fn measure_uses_advance_kerning_and_fallback() {
        let f = fake_font();
        assert_eq!(f.measure("AA"), 8.0);
        assert_eq!(f.measure("AV"), 7.0);
        assert_eq!(f.measure("Z"), 4.0, "unknown chars use '?'");
        assert_eq!(f.measure_tracked("AAA", 2.0), 16.0);
        assert_eq!(f.measure(""), 0.0);
        assert_eq!(f.height(), 4.0);
    }

    #[test]
    fn draw_puts_glyphs_on_the_baseline() {
        use crate::alloc::FixedBufferAllocator;
        use crate::gfx::soft::Target;
        let f = fake_font();
        let mut mem = vec![0u8; 1 << 16];
        let fba = FixedBufferAllocator::new(&mut mem);
        let mut dl = DrawList::new(&fba, v2(16.0, 8.0));
        let w = f.draw(&mut dl, v2(1.0, 5.0), "AV", Color::WHITE);
        assert_eq!(w, 7.0);
        let mut px = vec![0u32; 16 * 8];
        let mut c = Target::new(&mut px, 16, 8);
        c.clear(Color::BLACK);
        c.render(&dl, &[]);
        assert_eq!(c.pixel(1, 2), 0xffff_ffff); // A: rows 2..5
        assert_eq!(c.pixel(1, 5), 0xff00_0000);
        assert_eq!(c.pixel(1, 1), 0xff00_0000);
        assert_eq!(c.pixel(5, 3), 0xffff_ffff); // V at pen 4 + left 1
        assert_eq!(c.pixel(4, 3), 0xff00_0000);
    }

    #[test]
    fn wrap_breaks_at_spaces() {
        let f = fake_font();
        let mut lines: FixedVec<Line, 8> = FixedVec::new();
        // "AA AA AA": each word 8 px, a space 4 px.
        assert!(wrap(&f, "AA AA AA", 20.0, &mut lines));
        let got: Vec<&str> = lines.iter().map(|l| &"AA AA AA"[l.start..l.end]).collect();
        assert_eq!(got, ["AA AA", "AA"]);
        assert!(wrap(&f, "AAAAAAAA", 10.0, &mut lines));
        assert_eq!(lines.len(), 1, "a long word is not split");
        assert!(wrap(&f, "", 10.0, &mut lines));
        assert_eq!(lines.as_slice(), &[Line { start: 0, end: 0 }]);
        let mut tiny: FixedVec<Line, 1> = FixedVec::new();
        assert!(!wrap(&f, "AA AA AA", 1.0, &mut tiny));
    }
}
