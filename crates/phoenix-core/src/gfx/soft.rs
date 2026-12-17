//! The CPU backend: rasterizes a [`DrawList`] into a `u32` framebuffer
//! (0xAARRGGBB). Same rules as a GPU: pixel centers at +0.5, top-left fill
//! rule (shared edges are drawn once), perspective-free interpolation,
//! bilinear clamp-to-edge sampling, premultiplied blending.

use super::{Blend, DrawList, Effect, Fragment, Frame, Scissor, Vertex, NO_EFFECT};
use crate::color::{pack, Color, Premul};
use crate::geom::{v2, Vec2};
use crate::jobs::{self, Executor};

pub struct Target<'p> {
    px: &'p mut [u32],
    w: usize,
    /// Rows this target owns (a band of the full frame).
    h: usize,
    /// First row of the full frame that this target covers.
    y0: usize,
    /// Full frame height, used for the logical -> target scale.
    full_h: usize,
}

impl<'p> Target<'p> {
    /// `px` must hold at least `w * h` pixels.
    pub fn new(px: &'p mut [u32], w: usize, h: usize) -> Target<'p> {
        assert!(px.len() >= w * h, "soft::Target: buffer smaller than w*h");
        Target {
            px,
            w,
            h,
            y0: 0,
            full_h: h,
        }
    }

    fn band(px: &'p mut [u32], w: usize, y0: usize, h: usize, full_h: usize) -> Target<'p> {
        Target {
            px,
            w,
            h,
            y0,
            full_h,
        }
    }

    pub fn width(&self) -> usize {
        self.w
    }
    pub fn height(&self) -> usize {
        self.h
    }

    pub fn clear(&mut self, c: Color) {
        let v = pack(c.r, c.g, c.b);
        let pixels = &mut self.px[..self.w * self.h];
        #[cfg(feature = "simd")]
        phoenix_kernels::fill_u32(pixels, v);
        #[cfg(not(feature = "simd"))]
        pixels.fill(v);
    }

    pub fn pixel(&self, x: usize, y: usize) -> u32 {
        if x >= self.w || y >= self.h {
            return 0;
        }
        self.px[y * self.w + x]
    }

    /// Draws every batch of `dl`, scaled from its logical size to the
    /// target. `effects[i]` implements effect id `i + 1`.
    pub fn render(&mut self, dl: &DrawList, effects: &[Effect]) {
        self.render_frame(&dl.frame(), effects);
    }

    /// [`render`](Self::render) from a read-only [`Frame`] (shared by the
    /// parallel bands).
    pub fn render_frame(&mut self, frame: &Frame<'_, '_>, effects: &[Effect]) {
        let size = frame.size;
        let scale = v2(self.w as f32 / size.x, self.full_h as f32 / size.y);
        let verts = frame.vertices;
        let idx = frame.indices;
        let screen = Scissor {
            x0: 0,
            y0: self.y0 as i32,
            x1: self.w as i32,
            y1: (self.y0 + self.h) as i32,
        };
        for b in frame.batches {
            let clip = match b.scissor {
                Some(s) => Scissor {
                    x0: (s.x0 as f32 * scale.x) as i32,
                    y0: (s.y0 as f32 * scale.y) as i32,
                    x1: (s.x1 as f32 * scale.x) as i32,
                    y1: (s.y1 as f32 * scale.y) as i32,
                }
                .intersect(screen),
                None => screen,
            };
            if clip.is_empty() {
                continue;
            }
            let effect = if b.effect == NO_EFFECT {
                None
            } else {
                effects.get(b.effect as usize - 1)
            };
            let end = (b.first + b.count) as usize;
            let Some(tris) = idx.get(b.first as usize..end) else {
                continue;
            };
            for t in tris.as_chunks::<3>().0 {
                let (Some(a), Some(bb), Some(c)) = (
                    verts.get(t[0] as usize),
                    verts.get(t[1] as usize),
                    verts.get(t[2] as usize),
                ) else {
                    continue;
                };
                self.triangle(
                    [a, bb, c],
                    scale,
                    clip,
                    b.texture,
                    b.blend,
                    effect,
                    &b.params,
                );
            }
        }
    }

    /// Rasterizes `dl` using any [`Executor`], splitting the framebuffer into
    /// horizontal bands (one per worker at most). The result is
    /// pixel-identical to [`render`](Self::render).
    ///
    /// This is the portable parallel path: it works on `no_std` targets with
    /// [`jobs::SerialExecutor`] and scales on PC/Android with the persistent
    /// Rayon executor (or a console shell's own executor).
    pub fn render_with<E: Executor + ?Sized>(
        &mut self,
        dl: &DrawList,
        effects: &[Effect],
        executor: &E,
    ) {
        self.render_frame_with(&dl.frame(), effects, executor);
    }

    /// [`render_with`](Self::render_with) from a read-only [`Frame`].
    pub fn render_frame_with<E: Executor + ?Sized>(
        &mut self,
        frame: &Frame<'_, '_>,
        effects: &[Effect],
        executor: &E,
    ) {
        if self.w == 0 || self.h == 0 {
            return;
        }
        let workers = executor.workers().clamp(1, self.h);
        if workers == 1 {
            self.render_frame(frame, effects);
            return;
        }
        let rows = jobs::rows_per_band(self.h, workers);
        let (w, full_h) = (self.w, self.full_h);
        let px = &mut self.px[..self.w * self.h];
        executor.for_each_chunk(px, w * rows, &|index, chunk| {
            let y0 = index * rows;
            let h = chunk.len() / w;
            let mut band = Target::band(chunk, w, y0, h, full_h);
            band.render_frame(frame, effects);
        });
    }

    /// Rasterizes into horizontal bands, one per worker, writing disjoint
    /// rows of the same framebuffer. Only compiled with the `parallel`
    /// feature; the result is pixel-identical to [`render`](Self::render).
    ///
    /// Prefer [`render_with`](Self::render_with) with a persistent
    /// [`crate::parallel::ThreadExecutor`]; this helper scopes threads per
    /// call for callers that want an explicit worker count.
    #[cfg(feature = "parallel")]
    pub fn render_parallel(&mut self, dl: &DrawList, effects: &[Effect]) {
        self.render_parallel_with(dl, effects, crate::parallel::threads());
    }

    /// [`render_parallel`](Self::render_parallel) with an explicit worker
    /// count (0/1 falls back to the serial path).
    #[cfg(feature = "parallel")]
    pub fn render_parallel_with(&mut self, dl: &DrawList, effects: &[Effect], workers: usize) {
        self.render_frame_parallel_with(&dl.frame(), effects, workers);
    }

    /// [`render_frame`](Self::render_frame) split into horizontal bands.
    #[cfg(feature = "parallel")]
    pub fn render_frame_parallel_with(
        &mut self,
        frame: &Frame<'_, '_>,
        effects: &[Effect],
        workers: usize,
    ) {
        if self.w == 0 || self.h == 0 {
            return;
        }
        let workers = workers.clamp(1, self.h);
        if workers == 1 {
            self.render_frame(frame, effects);
            return;
        }
        let rows = self.h.div_ceil(workers);
        let (w, full_h) = (self.w, self.full_h);
        let px = &mut self.px[..self.w * self.h];
        std::thread::scope(|scope| {
            for (i, chunk) in px.chunks_mut(w * rows).enumerate() {
                let y0 = i * rows;
                let h = chunk.len() / w;
                let frame = &frame;
                scope.spawn(move || {
                    let mut band = Target::band(chunk, w, y0, h, full_h);
                    band.render_frame(frame, effects);
                });
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn triangle(
        &mut self,
        v: [&Vertex; 3],
        scale: Vec2,
        clip: Scissor,
        tex: Option<&super::Texture>,
        blend: Blend,
        effect: Option<&Effect>,
        params: &[f32; super::PARAMS],
    ) {
        let mut p = [0usize, 1, 2].map(|i| v2(v[i].pos[0] * scale.x, v[i].pos[1] * scale.y));
        let mut vv = v;
        let edge =
            |a: Vec2, b: Vec2, q: Vec2| (b.x - a.x) * (q.y - a.y) - (b.y - a.y) * (q.x - a.x);
        let mut area = edge(p[0], p[1], p[2]);
        if crate::math::abs(area) < 1e-12 {
            return;
        }
        if area < 0.0 {
            p.swap(1, 2);
            vv.swap(1, 2);
            area = -area;
        }
        let lo = v2(
            p[0].x.min(p[1].x).min(p[2].x),
            p[0].y.min(p[1].y).min(p[2].y),
        );
        let hi = v2(
            p[0].x.max(p[1].x).max(p[2].x),
            p[0].y.max(p[1].y).max(p[2].y),
        );
        let x0 = (crate::math::floor(lo.x) as i32).max(clip.x0);
        let y0 = (crate::math::floor(lo.y) as i32).max(clip.y0);
        let x1 = (crate::math::ceil(hi.x) as i32).min(clip.x1);
        let y1 = (crate::math::ceil(hi.y) as i32).min(clip.y1);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        // Edge i is opposite vertex i. Top-left rule: a pixel exactly on an
        // edge belongs to only one of the two triangles sharing it.
        let edges = [(p[1], p[2]), (p[2], p[0]), (p[0], p[1])];
        let owns_tie = edges.map(|(a, b)| {
            let d = b - a;
            d.y > 0.0 || (d.y == 0.0 && d.x > 0.0)
        });
        // Per-pixel steps of each edge function.
        let dx = edges.map(|(a, b)| -(b.y - a.y));
        let inv = 1.0 / area;
        let tw = tex
            .map(|t| v2(t.w as f32, t.h as f32))
            .unwrap_or(Vec2::ZERO);
        let attr = |i: usize| {
            let c = vv[i].color;
            ([vv[i].uv[0], vv[i].uv[1]], c)
        };
        let (uv0, c0) = attr(0);
        let (uv1, c1) = attr(1);
        let (uv2, c2) = attr(2);
        for y in y0..y1 {
            let q = v2(x0 as f32 + 0.5, y as f32 + 0.5);
            let mut e = [
                edge(edges[0].0, edges[0].1, q),
                edge(edges[1].0, edges[1].1, q),
                edge(edges[2].0, edges[2].1, q),
            ];
            let row = (y as usize - self.y0) * self.w;
            for x in x0..x1 {
                let inside = (0..3).all(|i| e[i] > 0.0 || (e[i] == 0.0 && owns_tie[i]));
                if inside {
                    let (l0, l1, l2) = (e[0] * inv, e[1] * inv, e[2] * inv);
                    let lerp = |a: f32, b: f32, c: f32| a * l0 + b * l1 + c * l2;
                    let color = Premul {
                        r: lerp(c0[0], c1[0], c2[0]),
                        g: lerp(c0[1], c1[1], c2[1]),
                        b: lerp(c0[2], c1[2], c2[2]),
                        a: lerp(c0[3], c1[3], c2[3]),
                    };
                    let uv = v2(lerp(uv0[0], uv1[0], uv2[0]), lerp(uv0[1], uv1[1], uv2[1]));
                    let texel = match tex {
                        Some(t) => t.sample(uv.x * tw.x, uv.y * tw.y),
                        None => Premul {
                            r: 1.0,
                            g: 1.0,
                            b: 1.0,
                            a: 1.0,
                        },
                    };
                    let out = match effect {
                        None => Premul {
                            r: texel.r * color.r,
                            g: texel.g * color.g,
                            b: texel.b * color.b,
                            a: texel.a * color.a,
                        },
                        Some(fx) => {
                            let pos = v2((x as f32 + 0.5) / scale.x, (y as f32 + 0.5) / scale.y);
                            (fx.soft)(
                                &Fragment {
                                    uv,
                                    pos,
                                    color,
                                    tex: texel,
                                },
                                params,
                            )
                        }
                    };
                    blend_px(&mut self.px[row + x as usize], out, blend);
                }
                for i in 0..3 {
                    e[i] += dx[i];
                }
            }
        }
    }
}

impl super::VideoDriver for Target<'_> {
    type Error = core::convert::Infallible;

    fn draw(&mut self, frame: &Frame<'_, '_>, effects: &[Effect]) -> Result<(), Self::Error> {
        self.render_frame(frame, effects);
        Ok(())
    }
}

#[inline]
fn blend_px(dst: &mut u32, s: Premul, blend: Blend) {
    if s.a <= 0.0 && (blend == Blend::Mix || (s.r <= 0.0 && s.g <= 0.0 && s.b <= 0.0)) {
        return;
    }
    let d = *dst;
    let dr = ((d >> 16) & 0xff) as f32;
    let dg = ((d >> 8) & 0xff) as f32;
    let db = (d & 0xff) as f32;
    let (r, g, b) = match blend {
        Blend::Mix => {
            let k = 1.0 - s.a;
            (
                s.r * 255.0 + dr * k,
                s.g * 255.0 + dg * k,
                s.b * 255.0 + db * k,
            )
        }
        Blend::Add => (dr + s.r * 255.0, dg + s.g * 255.0, db + s.b * 255.0),
        Blend::Sub => (dr - s.r * 255.0, dg - s.g * 255.0, db - s.b * 255.0),
    };
    let c = |v: f32| {
        if v >= 255.0 {
            255u32
        } else if v <= 0.0 {
            0
        } else {
            (v + 0.5) as u32
        }
    };
    *dst = 0xff00_0000 | (c(r) << 16) | (c(g) << 8) | c(b);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alloc::FixedBufferAllocator;
    use crate::color::{rgb, rgba};
    use crate::geom::{rect, Xform};
    use crate::gfx::{Format, Texture, PARAMS};

    fn red(p: u32) -> u32 {
        (p >> 16) & 0xff
    }

    fn draw(w: usize, h: usize, f: impl FnOnce(&mut DrawList)) -> Vec<u32> {
        let mut mem = vec![0u8; 1 << 20];
        let fba = FixedBufferAllocator::new(&mut mem);
        let mut dl = DrawList::new(&fba, v2(w as f32, h as f32));
        f(&mut dl);
        let mut px = vec![0u32; w * h];
        let mut t = Target::new(&mut px, w, h);
        t.clear(Color::BLACK);
        t.render(&dl, &EFFECTS);
        px
    }

    fn half_red(_: &Fragment, p: &[f32; PARAMS]) -> Premul {
        Premul {
            r: p[0],
            g: 0.0,
            b: 0.0,
            a: 1.0,
        }
    }
    static EFFECTS: [Effect; 1] = [Effect {
        name: "test",
        glsl: "",
        soft: half_red,
    }];

    #[test]
    fn rect_covers_exact_pixels() {
        let px = draw(16, 16, |dl| {
            dl.rect(rect(2.0, 2.0, 4.0, 4.0), rgb(1.0, 0.0, 0.0))
        });
        assert_eq!(red(px[2 * 16 + 2]), 255);
        assert_eq!(red(px[5 * 16 + 5]), 255);
        assert_eq!(red(px[6 * 16 + 6]), 0);
        assert_eq!(red(px[16 + 1]), 0);
    }

    #[test]
    fn shared_diagonal_is_blended_once() {
        // A translucent quad: if the diagonal were drawn by both triangles,
        // pixels on it would be darker/brighter than the rest.
        let px = draw(8, 8, |dl| {
            dl.rect(rect(0.0, 0.0, 8.0, 8.0), rgba(1.0, 1.0, 1.0, 0.5))
        });
        let first = px[0];
        assert!(px.iter().all(|&p| p == first), "uniform fill");
    }

    #[test]
    fn additive_saturates_and_mix_blends() {
        let px = draw(2, 1, |dl| {
            dl.rect(rect(0.0, 0.0, 2.0, 1.0), rgb(0.0, 0.0, 1.0));
            dl.rect(rect(0.0, 0.0, 1.0, 1.0), rgba(1.0, 0.0, 0.0, 0.5));
            dl.set_blend(Blend::Add);
            dl.rect(rect(1.0, 0.0, 1.0, 1.0), rgb(1.0, 1.0, 1.0));
        });
        assert_eq!(px[0], 0xff80_0080);
        assert_eq!(px[1], 0xffff_ffff);
    }

    #[test]
    fn feathered_edges_are_partial() {
        let px = draw(20, 20, |dl| {
            dl.poly(
                &[v2(2.0, 2.0), v2(18.0, 2.0), v2(2.0, 18.0)],
                Color::WHITE,
                true,
            )
        });
        assert_eq!(px[4 * 20 + 4], 0xffff_ffff);
        assert_eq!(px[17 * 20 + 17], 0xff00_0000);
        let e = red(px[9 * 20 + 10]);
        assert!(e > 0 && e < 255, "edge {e}");
    }

    #[test]
    fn textures_sample_and_scale() {
        static DATA: [u8; 16] = [255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 0, 0, 0, 0];
        static TEX: Texture = Texture::new(2, 2, Format::Rgba8Premul, &DATA);
        let px = draw(8, 8, |dl| {
            dl.image(
                &TEX,
                TEX.full(),
                Xform::translation(v2(1.0, 1.0)),
                v2(2.0, 2.0),
                Color::WHITE,
            );
            dl.image(
                &TEX,
                TEX.full(),
                Xform::translation(v2(4.0, 4.0)),
                v2(4.0, 4.0),
                Color::WHITE,
            );
        });
        assert_eq!(px[8 + 1], 0xffff_0000);
        assert_eq!(px[8 + 2], 0xff00_ff00);
        assert_eq!(px[2 * 8 + 1], 0xff00_00ff);
        assert_eq!(px[2 * 8 + 2], 0xff00_0000);
        assert_eq!(px[4 * 8 + 4], 0xffff_0000, "scaled corner keeps its texel");
    }

    #[test]
    fn scissor_and_effects() {
        let px = draw(10, 1, |dl| {
            let old = dl.push_clip(rect(0.0, 0.0, 5.0, 1.0));
            dl.rect(rect(0.0, 0.0, 10.0, 1.0), Color::WHITE);
            dl.pop_clip(old);
            let mut p = [0.0; PARAMS];
            p[0] = 0.5;
            dl.effect_quad(
                1,
                p,
                Xform::translation(v2(9.0, 0.0)),
                v2(1.0, 1.0),
                Color::WHITE,
            );
        });
        assert_eq!(px[4], 0xffff_ffff);
        assert_eq!(px[5], 0xff00_0000);
        assert_eq!(px[9], 0xff80_0000);
    }

    #[test]
    fn executor_bands_match_serial_pixels() {
        let mut mem = vec![0u8; 1 << 18];
        let fba = FixedBufferAllocator::new(&mut mem);
        let mut dl = DrawList::new(&fba, v2(160.0, 90.0));
        dl.rect(rect(0.0, 0.0, 160.0, 90.0), rgba(0.1, 0.2, 0.3, 1.0));
        dl.rect(rect(20.0, 10.0, 50.0, 40.0), rgba(1.0, 0.0, 0.0, 0.5));
        dl.line(v2(5.0, 80.0), v2(150.0, 5.0), 3.0, Color::WHITE, true);

        let mut serial = vec![0u32; 160 * 90];
        let mut a = Target::new(&mut serial, 160, 90);
        a.clear(Color::BLACK);
        a.render(&dl, &EFFECTS);

        let mut via_serial = vec![0u32; 160 * 90];
        let mut b = Target::new(&mut via_serial, 160, 90);
        b.clear(Color::BLACK);
        b.render_with(&dl, &EFFECTS, &crate::jobs::SerialExecutor);
        assert_eq!(serial, via_serial);

        #[cfg(feature = "parallel")]
        {
            let executor = crate::parallel::ThreadExecutor::with_workers(7);
            let mut threaded = vec![0u32; 160 * 90];
            let mut c = Target::new(&mut threaded, 160, 90);
            c.clear(Color::BLACK);
            c.render_with(&dl, &EFFECTS, &executor);
            assert_eq!(serial, threaded);
        }
    }

    #[cfg(feature = "parallel")]
    #[test]
    fn parallel_bands_match_serial_pixels() {
        static DATA: [u8; 16] = [255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 0, 0, 0, 0];
        static TEX: Texture = Texture::new(2, 2, Format::Rgba8Premul, &DATA);
        let mut mem = vec![0u8; 1 << 20];
        let fba = FixedBufferAllocator::new(&mut mem);
        let mut dl = DrawList::new(&fba, v2(320.0, 180.0));
        dl.rect(rect(0.0, 0.0, 320.0, 180.0), rgb(0.1, 0.2, 0.3));
        dl.image(
            &TEX,
            TEX.full(),
            Xform::translation(v2(30.0, 10.0)),
            v2(120.0, 90.0),
            Color::WHITE,
        );
        dl.push_clip(rect(40.0, 20.0, 100.0, 120.0));
        dl.rect(rect(0.0, 0.0, 320.0, 180.0), rgba(1.0, 0.0, 0.0, 0.5));
        dl.pop_clip(None);
        let mut a = vec![0u32; 320 * 180];
        let mut b = vec![0u32; 320 * 180];
        let mut ta = Target::new(&mut a, 320, 180);
        ta.clear(Color::BLACK);
        ta.render(&dl, &EFFECTS);
        let mut tb = Target::new(&mut b, 320, 180);
        tb.clear(Color::BLACK);
        tb.render_parallel_with(&dl, &EFFECTS, 7);
        assert_eq!(a, b);
    }

    #[test]
    fn appended_lists_render_like_one_list() {
        let mut mem = vec![0u8; 1 << 20];
        let fba = FixedBufferAllocator::new(&mut mem);
        let mut one = DrawList::new(&fba, v2(16.0, 16.0));
        one.rect(rect(0.0, 0.0, 8.0, 16.0), rgb(1.0, 0.0, 0.0));
        one.rect(rect(8.0, 0.0, 8.0, 16.0), rgb(0.0, 1.0, 0.0));
        let mut a = DrawList::new(&fba, v2(16.0, 16.0));
        a.rect(rect(0.0, 0.0, 8.0, 16.0), rgb(1.0, 0.0, 0.0));
        let mut b = DrawList::new(&fba, v2(16.0, 16.0));
        b.rect(rect(8.0, 0.0, 8.0, 16.0), rgb(0.0, 1.0, 0.0));
        a.append(&b).unwrap();
        let mut pa = vec![0u32; 16 * 16];
        let mut pb = vec![0u32; 16 * 16];
        let mut ta = Target::new(&mut pa, 16, 16);
        ta.clear(Color::BLACK);
        ta.render(&one, &[]);
        let mut tb = Target::new(&mut pb, 16, 16);
        tb.clear(Color::BLACK);
        tb.render(&a, &[]);
        assert_eq!(pa, pb);
    }

    #[test]
    fn renders_at_a_different_resolution() {
        let mut mem = vec![0u8; 1 << 16];
        let fba = FixedBufferAllocator::new(&mut mem);
        let mut dl = DrawList::new(&fba, v2(10.0, 10.0));
        dl.rect(rect(0.0, 0.0, 5.0, 5.0), Color::WHITE);
        let mut px = vec![0u32; 20 * 20];
        let mut t = Target::new(&mut px, 20, 20);
        t.clear(Color::BLACK);
        t.render(&dl, &[]);
        assert_eq!(t.pixel(9, 9), 0xffff_ffff);
        assert_eq!(t.pixel(10, 10), 0xff00_0000);
    }
}
