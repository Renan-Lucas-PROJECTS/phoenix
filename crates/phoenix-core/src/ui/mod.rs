//! Godot-style UI drawing: `StyleBoxFlat` (borders per side, rounded or
//! chamfered corners, skew, shadow, anti-aliasing) and `Label` placement
//! with Godot's font metrics. Screens compose these with the rectangles
//! their `.tscn` layouts produce.

use crate::color::{Color, Premul};
use crate::geom::{v2, Rect, Vec2, Xform};
use crate::gfx::{offsets, vtx, DrawList, Texture, Vertex, MAX_POINTS};
use crate::math;
use crate::text::Font;

pub mod widgets;

/// Godot `StyleBoxFlat`. Sides are (left, top, right, bottom); corners are
/// (top-left, top-right, bottom-right, bottom-left).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StyleBox {
    pub bg: Color,
    pub draw_center: bool,
    pub border: [f32; 4],
    pub border_color: Color,
    pub radius: [f32; 4],
    pub corner_detail: u8,
    pub skew: Vec2,
    pub shadow_color: Color,
    pub shadow_size: f32,
    pub shadow_offset: Vec2,
    pub expand: [f32; 4],
    /// Content margins (Godot's `content_margin_*`, -1 = unset).
    pub content: [f32; 4],
    pub anti_aliased: bool,
}

impl StyleBox {
    /// Godot's defaults: gray background, no border, 8 corner segments.
    pub const DEFAULT: StyleBox = StyleBox {
        bg: Color {
            r: 0.6,
            g: 0.6,
            b: 0.6,
            a: 1.0,
        },
        draw_center: true,
        border: [0.0; 4],
        border_color: Color {
            r: 0.8,
            g: 0.8,
            b: 0.8,
            a: 1.0,
        },
        radius: [0.0; 4],
        corner_detail: 8,
        skew: Vec2 { x: 0.0, y: 0.0 },
        shadow_color: Color {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.6,
        },
        shadow_size: 0.0,
        shadow_offset: Vec2 { x: 0.0, y: 0.0 },
        expand: [0.0; 4],
        content: [-1.0; 4],
        anti_aliased: true,
    };

    /// Content margin of a side: the explicit one, or the border width.
    pub fn margin(&self, side: usize) -> f32 {
        if self.content[side] >= 0.0 {
            self.content[side]
        } else {
            self.border[side]
        }
    }

    /// Godot `get_minimum_size`.
    pub fn min_size(&self) -> Vec2 {
        v2(
            self.margin(0) + self.margin(2),
            self.margin(1) + self.margin(3),
        )
    }

    /// The rectangle children/content go in.
    pub fn content_rect(&self, r: Rect) -> Rect {
        r.grow_sides(
            -self.margin(0),
            -self.margin(1),
            -self.margin(2),
            -self.margin(3),
        )
    }
}

/// Points of a rounded rectangle, clockwise from the top-left corner, with
/// `detail + 1` points per corner (repeated when a radius is zero, so every
/// ring built from the same detail has the same point count).
fn rounded(r: Rect, radius: [f32; 4], detail: u8, out: &mut [Vec2; MAX_POINTS]) -> usize {
    #[cfg(target_arch = "mips64")]
    let detail = detail.min(2);
    let d = (detail.max(1) as usize).min(MAX_POINTS / 4 - 1);
    let max_r = math::min(r.size.x, r.size.y) * 0.5;
    let (x0, y0, x1, y1) = (r.pos.x, r.pos.y, r.pos.x + r.size.x, r.pos.y + r.size.y);
    let corners = [
        (v2(x0, y0), 1.0f32, 1.0f32, math::PI),
        (v2(x1, y0), -1.0, 1.0, math::PI * 1.5),
        (v2(x1, y1), -1.0, -1.0, 0.0),
        (v2(x0, y1), 1.0, -1.0, math::PI * 0.5),
    ];
    let mut n = 0;
    for (i, (corner, sx, sy, a0)) in corners.iter().enumerate() {
        let rad = math::clamp(radius[i], 0.0, max_r);
        let center = v2(corner.x + sx * rad, corner.y + sy * rad);
        for k in 0..=d {
            let a = a0 + (math::PI * 0.5) * k as f32 / d as f32;
            out[n] = center + v2(math::cos(a), math::sin(a)) * rad;
            n += 1;
        }
    }
    n
}

fn skew_points(pts: &mut [Vec2], center: Vec2, skew: Vec2) {
    if skew == Vec2::ZERO {
        return;
    }
    for p in pts.iter_mut() {
        let (dx, dy) = (p.x - center.x, p.y - center.y);
        p.x -= skew.x * dy;
        p.y -= skew.y * dx;
    }
}

/// A band between two point rings of equal length, one color each.
fn band(dl: &mut DrawList, outer: &[Vec2], inner: &[Vec2], co: Premul, ci: Premul, xf: &Xform) {
    let n = outer.len();
    let mut v = [Vertex::default(); MAX_POINTS * 2];
    let mut idx = [0u32; MAX_POINTS * 6];
    for i in 0..n {
        v[i] = vtx(xf.xform(outer[i]), Vec2::ZERO, co);
        v[n + i] = vtx(xf.xform(inner[i]), Vec2::ZERO, ci);
    }
    let mut k = 0;
    for i in 0..n {
        let j = (i + 1) % n;
        let (a, b, c, d) = (i as u32, j as u32, (n + j) as u32, (n + i) as u32);
        idx[k..k + 6].copy_from_slice(&[a, b, c, a, c, d]);
        k += 6;
    }
    dl.mesh(None, &v[..2 * n], &idx[..k]);
}

fn fan(dl: &mut DrawList, pts: &[Vec2], c: Premul, xf: &Xform) {
    let n = pts.len();
    let mut v = [Vertex::default(); MAX_POINTS];
    let mut idx = [0u32; MAX_POINTS * 3];
    for i in 0..n {
        v[i] = vtx(xf.xform(pts[i]), Vec2::ZERO, c);
    }
    let mut k = 0;
    for i in 1..n - 1 {
        idx[k..k + 3].copy_from_slice(&[0, i as u32, i as u32 + 1]);
        k += 3;
    }
    dl.mesh(None, &v[..n], &idx[..k]);
}

fn shift(pts: &[Vec2], off: &[Vec2; MAX_POINTS], k: f32, out: &mut [Vec2; MAX_POINTS]) {
    for i in 0..pts.len() {
        out[i] = pts[i] + off[i] * k;
    }
}

/// Draws `sb` over `rect` (local coordinates placed by `xf`), with every
/// color multiplied by `modulate` (Godot's CanvasItem modulate).
pub fn draw_stylebox(dl: &mut DrawList, sb: &StyleBox, rect: Rect, xf: Xform, modulate: Color) {
    let r = rect.grow_sides(sb.expand[0], sb.expand[1], sb.expand[2], sb.expand[3]);

    if r.size.x <= 0.0 || r.size.y <= 0.0 {
        return;
    }
    let center = r.center();
    let pm = |c: Color| c.modulate(modulate).premul();
    let zero = Premul::default();
    let mut outer = [Vec2::ZERO; MAX_POINTS];
    let mut off = [Vec2::ZERO; MAX_POINTS];
    let mut tmp = [Vec2::ZERO; MAX_POINTS];
    // Shadow: the shape at full shadow color, fading out over shadow_size.
    // The console profile skips it: it is a soft band that costs vertices and
    // a lot of overdraw at 640x360.
    #[cfg(target_arch = "mips64")]
    let shadows = false;
    #[cfg(not(target_arch = "mips64"))]
    let shadows = true;
    if shadows && sb.shadow_size > 0.0 && sb.shadow_color.a > 0.0 {
        let sr = Rect {
            pos: r.pos + sb.shadow_offset,
            size: r.size,
        };
        let n = rounded(sr, sb.radius, sb.corner_detail, &mut outer);
        skew_points(&mut outer[..n], sr.center(), sb.skew);
        offsets(&outer[..n], sb.shadow_size, &mut off);
        shift(&outer[..n], &off, 1.0, &mut tmp);
        let c = pm(sb.shadow_color);
        band(dl, &tmp[..n], &outer[..n], zero, c, &xf);
        fan(dl, &outer[..n], c, &xf);
    }
    let n = rounded(r, sb.radius, sb.corner_detail, &mut outer);
    skew_points(&mut outer[..n], center, sb.skew);
    let has_border = sb.border.iter().any(|&b| b > 0.0) && sb.border_color.a > 0.0;
    let mut inner = [Vec2::ZERO; MAX_POINTS];
    let inner_rect = r.grow_sides(-sb.border[0], -sb.border[1], -sb.border[2], -sb.border[3]);
    let inner_radius = [
        math::max(0.0, sb.radius[0] - math::max(sb.border[0], sb.border[1])),
        math::max(0.0, sb.radius[1] - math::max(sb.border[2], sb.border[1])),
        math::max(0.0, sb.radius[2] - math::max(sb.border[2], sb.border[3])),
        math::max(0.0, sb.radius[3] - math::max(sb.border[0], sb.border[3])),
    ];
    let ni = rounded(inner_rect, inner_radius, sb.corner_detail, &mut inner);
    skew_points(&mut inner[..ni], center, sb.skew);
    let edge_color = if has_border { sb.border_color } else { sb.bg };
    let draws_edge = has_border || sb.draw_center;
    // Anti-aliasing: a 1 px feather straddling the outer edge.
    let mut solid = outer;
    // A feather ring is a lot of geometry for an edge that is already at
    // half resolution on the console; the PS2 profile skips it.
    #[cfg(target_arch = "mips64")]
    let anti_aliased = false;
    #[cfg(not(target_arch = "mips64"))]
    let anti_aliased = sb.anti_aliased;
    if anti_aliased && draws_edge {
        offsets(&outer[..n], 0.5, &mut off);
        shift(&outer[..n], &off, 1.0, &mut tmp);
        shift(&outer[..n], &off, -1.0, &mut solid);
        band(dl, &tmp[..n], &solid[..n], zero, pm(edge_color), &xf);
    }
    if has_border {
        band(
            dl,
            &solid[..n],
            &inner[..ni],
            pm(sb.border_color),
            pm(sb.border_color),
            &xf,
        );
        if sb.draw_center && inner_rect.size.x > 0.0 && inner_rect.size.y > 0.0 {
            fan(dl, &inner[..ni], pm(sb.bg), &xf);
        }
    } else if sb.draw_center {
        fan(dl, &solid[..n], pm(sb.bg), &xf);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HAlign {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VAlign {
    Top,
    Center,
    Bottom,
}

/// Where a one-line Godot `Label` puts its baseline inside `rect`.
pub fn label_origin(font: &Font, rect: Rect, text: &str, h: HAlign, v: VAlign) -> Vec2 {
    let w = font.measure(text);
    let x = match h {
        HAlign::Left => rect.pos.x,
        HAlign::Center => rect.pos.x + math::floor((rect.size.x - w) * 0.5),
        HAlign::Right => rect.pos.x + rect.size.x - w,
    };
    let top = match v {
        VAlign::Top => rect.pos.y,
        VAlign::Center => rect.pos.y + math::floor((rect.size.y - font.height()) * 0.5),
        VAlign::Bottom => rect.pos.y + rect.size.y - font.height(),
    };
    v2(x, top + font.ascent)
}

/// Draws a one-line label in `rect`, placed by `xf` (local → screen).
#[allow(clippy::too_many_arguments)]
pub fn label<'a>(
    dl: &mut DrawList<'a>,
    font: &'a Font<'a>,
    rect: Rect,
    text: &str,
    color: Color,
    h: HAlign,
    v: VAlign,
    xf: Xform,
) {
    let o = label_origin(font, rect, text, h, v);
    font.draw_ex(dl, o, text, color, xf, 0.0);
}

/// Draws a texture stretched over `rect` (Godot TextureRect, STRETCH_SCALE).
pub fn texture_rect<'a>(
    dl: &mut DrawList<'a>,
    tex: &'a Texture<'a>,
    rect: Rect,
    xf: Xform,
    modulate: Color,
) {
    dl.image(
        tex,
        tex.full(),
        xf * Xform::translation(rect.pos),
        rect.size,
        modulate,
    );
}

/// Godot STRETCH_KEEP_ASPECT_CENTERED.
pub fn texture_rect_centered<'a>(
    dl: &mut DrawList<'a>,
    tex: &'a Texture<'a>,
    rect: Rect,
    xf: Xform,
    modulate: Color,
) {
    let ts = tex.size();
    let k = math::min(rect.size.x / ts.x, rect.size.y / ts.y);
    let size = ts * k;
    let pos = rect.pos + (rect.size - size) * 0.5;
    dl.image(
        tex,
        tex.full(),
        xf * Xform::translation(pos),
        size,
        modulate,
    );
}

/// Godot STRETCH_TILE: the texture at its own size, repeated from the
/// top-left corner and cut at the right and bottom edges.
pub fn texture_tiled<'a>(
    dl: &mut DrawList<'a>,
    tex: &'a Texture<'a>,
    rect: Rect,
    xf: Xform,
    modulate: Color,
) {
    let ts = tex.size();
    let mut y = 0.0;
    while y < rect.size.y {
        let h = math::min(ts.y, rect.size.y - y);
        let mut x = 0.0;
        while x < rect.size.x {
            let w = math::min(ts.x, rect.size.x - x);
            let at = xf * Xform::translation(rect.pos + v2(x, y));
            dl.image(
                tex,
                Rect {
                    pos: Vec2::ZERO,
                    size: v2(w, h),
                },
                at,
                v2(w, h),
                modulate,
            );
            x += ts.x;
        }
        y += ts.y;
    }
}

/// A Control's transform: position, then scale and rotation about the
/// pivot (Godot `pivot_offset`, here the rect's center).
pub fn control_xform(rect: Rect, scale: f32, rotation: f32) -> Xform {
    let pivot = rect.center();
    Xform::translation(pivot)
        * Xform::rotation(rotation)
        * Xform::scale(v2(scale, scale))
        * Xform::translation(-pivot)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alloc::FixedBufferAllocator;
    use crate::geom::rect;
    use crate::gfx::soft::Target;

    fn render(f: impl FnOnce(&mut DrawList)) -> Vec<u32> {
        let mut mem = vec![0u8; 1 << 20];
        let fba = FixedBufferAllocator::new(&mut mem);
        let mut dl = DrawList::new(&fba, v2(64.0, 64.0));
        f(&mut dl);
        let mut px = vec![0u32; 64 * 64];
        let mut t = Target::new(&mut px, 64, 64);
        t.clear(Color::BLACK);
        t.render(&dl, &[]);
        px
    }

    #[test]
    fn chamfered_corner_is_cut() {
        let sb = StyleBox {
            bg: Color::WHITE,
            radius: [0.0, 16.0, 0.0, 0.0],
            corner_detail: 1,
            anti_aliased: false,
            ..StyleBox::DEFAULT
        };
        let px = render(|dl| {
            draw_stylebox(
                dl,
                &sb,
                rect(8.0, 8.0, 48.0, 48.0),
                Xform::IDENTITY,
                Color::WHITE,
            )
        });
        assert_eq!(px[10 * 64 + 10], 0xffff_ffff, "top-left stays square");
        assert_eq!(px[9 * 64 + 54], 0xff00_0000, "top-right is chamfered");
        assert_eq!(px[30 * 64 + 54], 0xffff_ffff);
    }

    #[test]
    fn border_only_on_one_side() {
        let sb = StyleBox {
            bg: Color::BLACK,
            border: [4.0, 0.0, 0.0, 0.0],
            border_color: Color::WHITE,
            anti_aliased: false,
            ..StyleBox::DEFAULT
        };
        let px = render(|dl| {
            draw_stylebox(
                dl,
                &sb,
                rect(8.0, 8.0, 48.0, 48.0),
                Xform::IDENTITY,
                Color::WHITE,
            )
        });
        assert_eq!(px[30 * 64 + 9], 0xffff_ffff, "left border");
        assert_eq!(px[30 * 64 + 30], 0xff00_0000, "center is the background");
        assert_eq!(sb.min_size(), v2(4.0, 0.0), "margins default to borders");
    }

    #[test]
    fn skew_leans_the_top_right() {
        let sb = StyleBox {
            bg: Color::WHITE,
            skew: v2(0.5, 0.0),
            anti_aliased: false,
            ..StyleBox::DEFAULT
        };
        let px = render(|dl| {
            draw_stylebox(
                dl,
                &sb,
                rect(16.0, 16.0, 32.0, 32.0),
                Xform::IDENTITY,
                Color::WHITE,
            )
        });
        // 32 px tall, skew 0.5: the top edge moves 8 px right, the bottom 8 left.
        assert_eq!(px[17 * 64 + 54], 0xffff_ffff, "top shifted right");
        assert_eq!(px[17 * 64 + 20], 0xff00_0000, "top-left corner moved away");
        assert_eq!(px[46 * 64 + 10], 0xffff_ffff, "bottom shifted left");
    }

    #[test]
    fn label_centers_with_godot_metrics() {
        let f = crate::text::tests::fake_font();
        let o = label_origin(
            &f,
            rect(0.0, 0.0, 20.0, 10.0),
            "AA",
            HAlign::Center,
            VAlign::Center,
        );
        assert_eq!(o, v2(6.0, 3.0 + 3.0));
    }
}
