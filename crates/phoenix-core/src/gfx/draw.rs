//! Recording a frame: shapes become triangles in an allocator-backed list.

use super::{Batch, Blend, EffectId, Frame, Scissor, Texture, Vertex, NO_EFFECT, PARAMS};
use crate::alloc::{Allocator, ArrayList};
use crate::color::{Color, Premul};
use crate::geom::{v2, Rect, Vec2, Xform};
use crate::math;

/// Most points a convex shape may have.
pub const MAX_POINTS: usize = 128;

/// AA feather width in pixels (Godot's `anti_aliasing_size` default).
const FEATHER: f32 = 1.0;

/// A frame's worth of triangles. Memory comes from the allocator given to
/// [`DrawList::new`] (usually a per-frame arena). When it runs out, further
/// shapes are dropped and counted ([`dropped`](Self::dropped)); a frame
/// shows less, nothing overflows.
pub struct DrawList<'a> {
    alloc: &'a dyn Allocator,
    verts: ArrayList<'a, Vertex>,
    indices: ArrayList<'a, u32>,
    batches: ArrayList<'a, Batch<'a>>,
    state: Batch<'a>,
    size: Vec2,
    /// Applied to every vertex recorded from now on (HUD rotation). Clips are
    /// not transformed: it is meant for uncropped UI layers.
    xform: Xform,
    dropped: u32,
}

pub(crate) fn vtx(p: Vec2, uv: Vec2, c: Premul) -> Vertex {
    Vertex {
        pos: [p.x, p.y],
        uv: [uv.x, uv.y],
        color: [c.r, c.g, c.b, c.a],
    }
}

/// Signed area ×2 (positive = clockwise on a y-down screen).
fn area2(pts: &[Vec2]) -> f32 {
    let mut a = 0.0;
    for i in 0..pts.len() {
        a += pts[i].cross(pts[(i + 1) % pts.len()]);
    }
    a
}

/// Per-vertex outward offsets of length ~`d` along the edge normals (miter),
/// used to build feather rings.
pub(crate) fn offsets(pts: &[Vec2], d: f32, out: &mut [Vec2; MAX_POINTS]) {
    let n = pts.len();
    let sign = if area2(pts) >= 0.0 { 1.0 } else { -1.0 };
    let normal = |a: Vec2, b: Vec2| {
        let e = (b - a).normalized();
        if e == Vec2::ZERO {
            return Vec2::ZERO;
        }
        // Outward for either winding (sign of the area).
        v2(e.y, -e.x) * sign
    };
    for i in 0..n {
        let prev = pts[(i + n - 1) % n];
        let cur = pts[i];
        let next = pts[(i + 1) % n];
        let n1 = normal(prev, cur);
        let n2 = normal(cur, next);
        // Repeated points (zero-radius corners) have one undefined normal:
        // use the other one as is.
        let (m, k) = if n1 == Vec2::ZERO {
            (n2, 1.0)
        } else if n2 == Vec2::ZERO {
            (n1, 1.0)
        } else {
            let m = (n1 + n2).normalized();
            (m, math::max(m.dot(n1), 0.25))
        };
        out[i] = m * (d / k);
    }
}

impl<'a> DrawList<'a> {
    /// `size` is the logical canvas (1280×720 on PC).
    pub fn new(alloc: &'a dyn Allocator, size: Vec2) -> Self {
        DrawList {
            alloc,
            verts: ArrayList::new(),
            indices: ArrayList::new(),
            batches: ArrayList::new(),
            state: Batch::default(),
            size,
            xform: Xform::IDENTITY,
            dropped: 0,
        }
    }

    /// Empties the list for the next frame, keeping its capacity: a list
    /// that lives across frames stops reallocating once it has seen the
    /// busiest one.
    pub fn clear(&mut self) {
        self.verts.clear();
        self.indices.clear();
        self.batches.clear();
        self.state = Batch::default();
        self.xform = Xform::IDENTITY;
        self.dropped = 0;
    }

    pub fn size(&self) -> Vec2 {
        self.size
    }

    /// Sets the transform applied to every vertex recorded from now on
    /// (`Xform::IDENTITY` restores screen space). Used to rotate a whole HUD
    /// layer around the screen centre, like Psych's `camHUD.angle`.
    pub fn set_xform(&mut self, xf: Xform) {
        self.xform = xf;
    }

    pub fn xform(&self) -> Xform {
        self.xform
    }
    pub fn dropped(&self) -> u32 {
        self.dropped
    }
    pub fn vertices(&self) -> &[Vertex] {
        self.verts.as_slice()
    }
    pub fn indices(&self) -> &[u32] {
        self.indices.as_slice()
    }
    pub fn batches(&self) -> &[Batch<'a>] {
        self.batches.as_slice()
    }

    /// A read-only view that can be shared with render workers.
    pub fn frame(&self) -> Frame<'a, '_> {
        Frame {
            size: self.size,
            vertices: self.verts.as_slice(),
            indices: self.indices.as_slice(),
            batches: self.batches.as_slice(),
        }
    }

    // -------------------------------------------------------------- state
    pub fn set_blend(&mut self, b: Blend) -> Blend {
        core::mem::replace(&mut self.state.blend, b)
    }

    /// Selects an effect (0 = none) and its parameters for what follows.
    pub fn set_effect(&mut self, effect: EffectId, params: [f32; PARAMS]) {
        self.state.effect = effect;
        self.state.params = params;
    }

    pub fn clear_effect(&mut self) {
        self.set_effect(NO_EFFECT, [0.0; PARAMS]);
    }

    /// Restricts drawing to `r` (intersected with the current clip); returns
    /// the previous clip for [`pop_clip`](Self::pop_clip).
    pub fn push_clip(&mut self, r: Rect) -> Option<Scissor> {
        let old = self.state.scissor;
        let s = Scissor::from_rect(r);
        self.state.scissor = Some(match old {
            Some(o) => o.intersect(s),
            None => s,
        });
        old
    }

    pub fn pop_clip(&mut self, old: Option<Scissor>) {
        self.state.scissor = old;
    }

    // -------------------------------------------------------------- raw
    /// Appends triangles (indices relative to `verts`) with the current
    /// state and `texture`.
    pub fn mesh(&mut self, texture: Option<&'a Texture<'a>>, verts: &[Vertex], idx: &[u32]) {
        self.mesh_with(texture, verts.len(), idx.len(), |v, i| {
            v.copy_from_slice(verts);
            i.copy_from_slice(idx);
        });
    }

    /// Appends `nv` vertices and `ni` indices (relative to those vertices)
    /// that `fill` writes in place: shapes build straight into the list,
    /// without scratch arrays. `fill` must write every element.
    pub fn mesh_with(
        &mut self,
        texture: Option<&'a Texture<'a>>,
        nv: usize,
        ni: usize,
        fill: impl FnOnce(&mut [Vertex], &mut [u32]),
    ) {
        if nv == 0 || ni == 0 {
            return;
        }
        if let Some(t) = texture {
            if !t.is_valid() {
                return;
            }
        }
        let (v0, i0, b0) = (self.verts.len(), self.indices.len(), self.batches.len());
        let base = v0 as u32;
        // Compared in place: a Batch is ~100 bytes, copying it per shape
        // showed up as the top memcpy on the PS2.
        let extend = match self.batches.last_mut() {
            Some(last)
                if last.same_state_with(&self.state, texture)
                    && (last.first + last.count) as usize == i0 =>
            {
                last.count += ni as u32;
                true
            }
            _ => false,
        };
        let pushed = extend || {
            let mut state = self.state;
            state.texture = texture;
            state.first = i0 as u32;
            state.count = ni as u32;
            self.batches.push(self.alloc, state).is_ok()
        };
        let alloc = self.alloc;
        let ok = pushed
            && match (self.verts.grow(alloc, nv), self.indices.grow(alloc, ni)) {
                (Ok(v), Ok(i)) => {
                    fill(v, i);
                    if self.xform != Xform::IDENTITY {
                        for vert in v.iter_mut() {
                            let p = self.xform.xform(v2(vert.pos[0], vert.pos[1]));
                            vert.pos = [p.x, p.y];
                        }
                    }
                    for x in i.iter_mut() {
                        *x += base;
                    }
                    true
                }
                _ => false,
            };
        if !ok {
            // Roll back to the state before this mesh.
            self.verts.truncate(v0);
            self.indices.truncate(i0);
            self.batches.truncate(b0);
            if let Some(last) = self.batches.last_mut() {
                let end = (last.first + last.count) as usize;
                if end > i0 {
                    last.count = i0 as u32 - last.first;
                }
            }
            self.dropped += 1;
        }
    }

    /// Appends another list to this one (parallel command buffers: each
    /// worker records its own layer, the main thread merges them). The
    /// other list's transform is already baked into its vertices.
    pub fn append(&mut self, other: &DrawList<'a>) -> Result<(), crate::alloc::OutOfMemory> {
        if other.verts.is_empty() || other.indices.is_empty() {
            return Ok(());
        }
        let vbase = self.verts.len() as u32;
        let ibase = self.indices.len() as u32;
        self.verts.ensure_unused(self.alloc, other.verts.len())?;
        self.indices
            .ensure_unused(self.alloc, other.indices.len())?;
        self.batches
            .ensure_unused(self.alloc, other.batches.len())?;
        self.verts
            .extend_from_slice(self.alloc, other.verts.as_slice())?;
        for &i in other.indices.as_slice() {
            self.indices.push_within(i + vbase)?;
        }
        for b in other.batches.as_slice() {
            let mut merged = *b;
            merged.first += ibase;
            self.batches.push_within(merged)?;
        }
        Ok(())
    }

    /// Many whole-`tex` axis-aligned quads (stars, particles), each a
    /// destination rectangle and a tint.
    pub fn sprites(
        &mut self,
        tex: &'a Texture<'a>,
        max: usize,
        items: impl Iterator<Item = (Rect, Color)>,
    ) {
        if max == 0 || !tex.is_valid() {
            return;
        }
        let (v0, i0, b0) = (self.verts.len(), self.indices.len(), self.batches.len());
        let alloc = self.alloc;
        let (Ok(verts), Ok(idx)) = (
            self.verts.grow(alloc, 4 * max),
            self.indices.grow(alloc, 6 * max),
        ) else {
            self.verts.truncate(v0);
            self.indices.truncate(i0);
            self.dropped += 1;
            return;
        };
        let mut k = 0;
        for (r, color) in items.take(max) {
            let c = color.premul();
            let (o, e) = (r.pos, r.pos + r.size);
            let v = &mut verts[k * 4..k * 4 + 4];
            v[0] = vtx(o, v2(0.0, 0.0), c);
            v[1] = vtx(v2(e.x, o.y), v2(1.0, 0.0), c);
            v[2] = vtx(e, v2(1.0, 1.0), c);
            v[3] = vtx(v2(o.x, e.y), v2(0.0, 1.0), c);
            let b = (v0 + k * 4) as u32;
            idx[k * 6..k * 6 + 6].copy_from_slice(&[b, b + 1, b + 2, b, b + 2, b + 3]);
            k += 1;
        }
        if self.xform != Xform::IDENTITY {
            for vert in verts[..k * 4].iter_mut() {
                let p = self.xform.xform(v2(vert.pos[0], vert.pos[1]));
                vert.pos = [p.x, p.y];
            }
        }
        self.verts.truncate(v0 + 4 * k);
        self.indices.truncate(i0 + 6 * k);
        if k == 0 {
            return;
        }
        let ni = (6 * k) as u32;
        let extend = match self.batches.last_mut() {
            Some(last)
                if last.same_state_with(&self.state, Some(tex))
                    && (last.first + last.count) as usize == i0 =>
            {
                last.count += ni;
                true
            }
            _ => false,
        };
        if !extend {
            let mut state = self.state;
            state.texture = Some(tex);
            state.first = i0 as u32;
            state.count = ni;
            if self.batches.push(alloc, state).is_err() {
                self.verts.truncate(v0);
                self.indices.truncate(i0);
                self.batches.truncate(b0);
                self.dropped += 1;
            }
        }
    }

    // -------------------------------------------------------------- shapes
    /// Axis-aligned rectangle (Godot `draw_rect`, not anti-aliased).
    pub fn rect(&mut self, r: Rect, color: Color) {
        self.rect_colors(r, [color; 4]);
    }

    /// Rectangle with one color per corner: top-left, top-right,
    /// bottom-right, bottom-left (gradients).
    pub fn rect_colors(&mut self, r: Rect, c: [Color; 4]) {
        let p = [
            r.pos,
            v2(r.end().x, r.pos.y),
            r.end(),
            v2(r.pos.x, r.end().y),
        ];
        let uv = [v2(0.0, 0.0), v2(1.0, 0.0), v2(1.0, 1.0), v2(0.0, 1.0)];
        let v = [0, 1, 2, 3].map(|i| vtx(p[i], uv[i], c[i].premul()));
        self.mesh(None, &v, &[0, 1, 2, 0, 2, 3]);
    }

    /// Convex polygon (either winding); `aa` adds Godot's 1 px feather.
    pub fn poly(&mut self, pts: &[Vec2], color: Color, aa: bool) {
        let n = pts.len();
        if !(3..=MAX_POINTS).contains(&n) {
            return;
        }
        let c = color.premul();
        let mut v = [Vertex::default(); MAX_POINTS * 2];
        let mut idx = [0u32; MAX_POINTS * 9];
        let mut k = 0;
        if !aa {
            for i in 0..n {
                v[i] = vtx(pts[i], Vec2::ZERO, c);
            }
            for i in 1..n - 1 {
                idx[k..k + 3].copy_from_slice(&[0, i as u32, i as u32 + 1]);
                k += 3;
            }
            self.mesh(None, &v[..n], &idx[..k]);
            return;
        }
        let mut off = [Vec2::ZERO; MAX_POINTS];
        offsets(pts, FEATHER * 0.5, &mut off);
        for i in 0..n {
            v[i] = vtx(pts[i] - off[i], Vec2::ZERO, c);
            v[n + i] = vtx(pts[i] + off[i], Vec2::ZERO, Premul::default());
        }
        for i in 1..n - 1 {
            idx[k..k + 3].copy_from_slice(&[0, i as u32, i as u32 + 1]);
            k += 3;
        }
        for i in 0..n {
            let j = (i + 1) % n;
            let (a, b, oa, ob) = (i as u32, j as u32, (n + i) as u32, (n + j) as u32);
            idx[k..k + 6].copy_from_slice(&[a, oa, ob, a, ob, b]);
            k += 6;
        }
        self.mesh(None, &v[..2 * n], &idx[..k]);
    }

    /// The band between `outer` and `inner` (same number of points, same
    /// winding): StyleBox borders. `aa` feathers both edges.
    pub fn ring(&mut self, outer: &[Vec2], inner: &[Vec2], color: Color, aa: bool) {
        let n = outer.len();
        if n != inner.len() || !(3..=MAX_POINTS).contains(&n) {
            return;
        }
        let c = color.premul();
        let z = Premul::default();
        let mut v = [Vertex::default(); MAX_POINTS * 4];
        let mut idx = [0u32; MAX_POINTS * 18];
        let mut k = 0;
        let quad = |idx: &mut [u32], k: &mut usize, a: u32, b: u32, c2: u32, d: u32| {
            idx[*k..*k + 6].copy_from_slice(&[a, b, c2, a, c2, d]);
            *k += 6;
        };
        if !aa {
            for i in 0..n {
                v[i] = vtx(outer[i], Vec2::ZERO, c);
                v[n + i] = vtx(inner[i], Vec2::ZERO, c);
            }
            for i in 0..n {
                let j = (i + 1) % n;
                quad(
                    &mut idx,
                    &mut k,
                    i as u32,
                    j as u32,
                    (n + j) as u32,
                    (n + i) as u32,
                );
            }
            self.mesh(None, &v[..2 * n], &idx[..k]);
            return;
        }
        let mut oo = [Vec2::ZERO; MAX_POINTS];
        let mut io = [Vec2::ZERO; MAX_POINTS];
        offsets(outer, FEATHER * 0.5, &mut oo);
        offsets(inner, FEATHER * 0.5, &mut io);
        // Rings: 0 outer fade, 1 outer solid, 2 inner solid, 3 inner fade.
        for i in 0..n {
            v[i] = vtx(outer[i] + oo[i], Vec2::ZERO, z);
            v[n + i] = vtx(outer[i] - oo[i], Vec2::ZERO, c);
            v[2 * n + i] = vtx(inner[i] + io[i], Vec2::ZERO, c);
            v[3 * n + i] = vtx(inner[i] - io[i], Vec2::ZERO, z);
        }
        for r in 0..3 {
            for i in 0..n {
                let j = (i + 1) % n;
                let (a, b) = ((r * n + i) as u32, (r * n + j) as u32);
                quad(&mut idx, &mut k, a, b, b + n as u32, a + n as u32);
            }
        }
        self.mesh(None, &v[..4 * n], &idx[..k]);
    }

    /// A straight line `width` px wide (Godot `draw_line`); `aa` feathers it.
    pub fn line(&mut self, a: Vec2, b: Vec2, width: f32, color: Color, aa: bool) {
        let d = b - a;
        if d.length() < 1e-6 {
            return;
        }
        let n = v2(-d.y, d.x).normalized();
        let c = color.premul();
        let h = width * 0.5;
        if !aa {
            let v = [
                vtx(a + n * h, Vec2::ZERO, c),
                vtx(b + n * h, Vec2::ZERO, c),
                vtx(b - n * h, Vec2::ZERO, c),
                vtx(a - n * h, Vec2::ZERO, c),
            ];
            self.mesh(None, &v, &[0, 1, 2, 0, 2, 3]);
            return;
        }
        // Thin lines keep their energy: a 1 px line is a 2 px ramp whose
        // peak alpha is the line's coverage.
        let core = math::max(h - 0.5, 0.0);
        let peak = c.scale(math::min(1.0, width));
        let z = Premul::default();
        let rows = [(h + 0.5, z), (core, peak), (-core, peak), (-(h + 0.5), z)];
        let mut v = [Vertex::default(); 8];
        for (r, (o, col)) in rows.iter().enumerate() {
            v[r * 2] = vtx(a + n * *o, Vec2::ZERO, *col);
            v[r * 2 + 1] = vtx(b + n * *o, Vec2::ZERO, *col);
        }
        let mut idx = [0u32; 18];
        for r in 0..3u32 {
            let (p, q) = (r * 2, r * 2 + 2);
            idx[(r * 6) as usize..(r * 6 + 6) as usize].copy_from_slice(&[
                p,
                p + 1,
                q + 1,
                p,
                q + 1,
                q,
            ]);
        }
        self.mesh(None, &v, &idx);
    }

    /// The `src` region (texels) of `tex` stretched over a `size` rectangle
    /// placed by `xf`, tinted by `modulate` (Godot `draw_texture_rect_region`).
    pub fn image(
        &mut self,
        tex: &'a Texture<'a>,
        src: Rect,
        xf: Xform,
        size: Vec2,
        modulate: Color,
    ) {
        let ts = tex.size();
        let (u0, v0) = (src.pos.x / ts.x, src.pos.y / ts.y);
        let (u1, v1) = (
            (src.pos.x + src.size.x) / ts.x,
            (src.pos.y + src.size.y) / ts.y,
        );
        let c = modulate.premul();
        let v = [
            vtx(xf.xform(Vec2::ZERO), v2(u0, v0), c),
            vtx(xf.xform(v2(size.x, 0.0)), v2(u1, v0), c),
            vtx(xf.xform(size), v2(u1, v1), c),
            vtx(xf.xform(v2(0.0, size.y)), v2(u0, v1), c),
        ];
        self.mesh(Some(tex), &v, &[0, 1, 2, 0, 2, 3]);
    }

    /// A quad run through `effect` with `params`; uv goes 0..1 across it.
    pub fn effect_quad(
        &mut self,
        effect: EffectId,
        params: [f32; PARAMS],
        xf: Xform,
        size: Vec2,
        color: Color,
    ) {
        let saved = (self.state.effect, self.state.params);
        self.set_effect(effect, params);
        let c = color.premul();
        let v = [
            vtx(xf.xform(Vec2::ZERO), v2(0.0, 0.0), c),
            vtx(xf.xform(v2(size.x, 0.0)), v2(1.0, 0.0), c),
            vtx(xf.xform(size), v2(1.0, 1.0), c),
            vtx(xf.xform(v2(0.0, size.y)), v2(0.0, 1.0), c),
        ];
        self.mesh(None, &v, &[0, 1, 2, 0, 2, 3]);
        self.set_effect(saved.0, saved.1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alloc::FixedBufferAllocator;
    use crate::geom::rect;

    #[test]
    fn batches_merge_and_split_on_state() {
        let mut mem = vec![0u8; 1 << 16];
        let fba = FixedBufferAllocator::new(&mut mem);
        let mut dl = DrawList::new(&fba, v2(100.0, 100.0));
        dl.rect(rect(0.0, 0.0, 10.0, 10.0), Color::WHITE);
        dl.rect(rect(10.0, 0.0, 10.0, 10.0), Color::WHITE);
        assert_eq!(dl.batches().len(), 1);
        assert_eq!(dl.batches()[0].count, 12);
        dl.set_blend(Blend::Add);
        dl.rect(rect(0.0, 0.0, 1.0, 1.0), Color::WHITE);
        assert_eq!(dl.batches().len(), 2);
        let old = dl.push_clip(rect(0.0, 0.0, 5.0, 5.0));
        dl.rect(rect(0.0, 0.0, 1.0, 1.0), Color::WHITE);
        dl.pop_clip(old);
        assert_eq!(dl.batches().len(), 3);
        assert_eq!(
            dl.batches()[2].scissor,
            Some(Scissor {
                x0: 0,
                y0: 0,
                x1: 5,
                y1: 5
            })
        );
        assert_eq!(dl.indices().len(), 24);
        assert_eq!(dl.vertices().len(), 16);
    }

    #[test]
    fn running_out_of_memory_drops_whole_shapes() {
        let mut mem = vec![0u8; 900];
        let fba = FixedBufferAllocator::new(&mut mem);
        let mut dl = DrawList::new(&fba, v2(10.0, 10.0));
        for _ in 0..50 {
            dl.rect(rect(0.0, 0.0, 1.0, 1.0), Color::WHITE);
        }
        assert!(dl.dropped() > 0);
        // What was kept is consistent: indices point at existing vertices
        // and batches cover exactly the index list.
        let nv = dl.vertices().len() as u32;
        assert!(dl.indices().iter().all(|&i| i < nv));
        let covered: u32 = dl.batches().iter().map(|b| b.count).sum();
        assert_eq!(covered as usize, dl.indices().len());
        assert_eq!(dl.indices().len() % 6, 0);
    }

    #[test]
    fn feathered_poly_has_a_fading_ring() {
        let mut mem = vec![0u8; 1 << 16];
        let fba = FixedBufferAllocator::new(&mut mem);
        let mut dl = DrawList::new(&fba, v2(100.0, 100.0));
        let sq = [
            v2(10.0, 10.0),
            v2(20.0, 10.0),
            v2(20.0, 20.0),
            v2(10.0, 20.0),
        ];
        dl.poly(&sq, Color::WHITE, true);
        let v = dl.vertices();
        assert_eq!(v.len(), 8);
        assert_eq!(v[0].pos, [10.5, 10.5]);
        assert_eq!(v[4].pos, [9.5, 9.5]);
        assert_eq!(v[4].color[3], 0.0);
        // Same result for the other winding.
        let mut rev = sq;
        rev.reverse();
        let mut dl2 = DrawList::new(&fba, v2(100.0, 100.0));
        dl2.poly(&rev, Color::WHITE, true);
        assert_eq!(dl2.vertices()[4].pos, [9.5, 20.5]);
    }
}
