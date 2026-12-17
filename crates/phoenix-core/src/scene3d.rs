//! 3D scenes made of blocks (OpenShooter's `Block`: box, cylinder, sphere
//! with a flat material), plus ground planes, directional lights and a
//! Godot-style environment. Meshes are built at load time into allocator
//! memory and grouped into chunks for distance culling, like Godot's
//! `BlockBaker.bake_chunked`.

use crate::alloc::{Allocator, ArrayList, OutOfMemory};
use crate::gfx::Texture;
use crate::math::{self, PI, TAU};
use crate::math3d::{v3, Aabb, Transform3, Vec3};

pub const SHAPE_BOX: u8 = 0;
pub const SHAPE_CYLINDER: u8 = 1;
pub const SHAPE_SPHERE: u8 = 2;

pub const FLAG_COLLIDE: u8 = 1;
pub const FLAG_DETAIL: u8 = 2;
pub const FLAG_VISIBLE: u8 = 4;

/// Floats per block in a [`BlockList`] blob.
pub const BLOCK_FLOATS: usize = 26;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Block {
    pub shape: u8,
    pub size: [f32; 3],
    pub xform: [f32; 12],
    /// sRGB albedo + alpha.
    pub color: [f32; 4],
    pub metallic: f32,
    pub roughness: f32,
    pub emission: f32,
    pub flags: u8,
    pub tint: u8,
}

/// Blocks stored as little-endian f32s (26 per block: shape, size×3,
/// xform×12, color×4, metallic, roughness, emission, flags, tint, pad).
#[derive(Clone, Copy, Debug)]
pub struct BlockList<'a> {
    pub data: &'a [u8],
}

impl<'a> BlockList<'a> {
    pub fn len(&self) -> usize {
        self.data.len() / (BLOCK_FLOATS * 4)
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn get(&self, i: usize) -> Option<Block> {
        let base = i.checked_mul(BLOCK_FLOATS * 4)?;
        let bytes = self.data.get(base..base + BLOCK_FLOATS * 4)?;
        let f = |k: usize| {
            f32::from_le_bytes([
                bytes[k * 4],
                bytes[k * 4 + 1],
                bytes[k * 4 + 2],
                bytes[k * 4 + 3],
            ])
        };
        let mut xform = [0.0; 12];
        for (k, x) in xform.iter_mut().enumerate() {
            *x = f(4 + k);
        }
        Some(Block {
            shape: f(0) as u8,
            size: [f(1), f(2), f(3)],
            xform,
            color: [f(16), f(17), f(18), f(19)],
            metallic: f(20),
            roughness: f(21),
            emission: f(22),
            flags: f(23) as u8,
            tint: f(24) as u8,
        })
    }
    pub fn iter(&self) -> impl Iterator<Item = Block> + '_ {
        (0..self.len()).filter_map(move |i| self.get(i))
    }
}

/// A textured ground plane (Godot `PlaneMesh` + `StandardMaterial3D`).
#[derive(Clone, Copy, Debug)]
pub struct Plane<'a> {
    pub size: [f32; 2],
    pub xform: [f32; 12],
    pub albedo: [f32; 4],
    pub texture: Option<&'a Texture<'a>>,
    /// Triplanar UV scale (world units → texture repeats).
    pub uv_scale: f32,
    pub metallic: f32,
    pub roughness: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Light {
    /// Direction the light travels (Godot `-basis.z`).
    pub direction: [f32; 3],
    /// sRGB.
    pub color: [f32; 3],
    pub energy: f32,
    pub specular: f32,
    pub shadow: bool,
    /// Degrees (sun disc size in the sky).
    pub angular_distance: f32,
    pub shadow_max_distance: f32,
}

/// `ProceduralSkyMaterial` (colors sRGB).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sky {
    pub top: [f32; 3],
    pub horizon: [f32; 3],
    pub ground_bottom: [f32; 3],
    pub ground_horizon: [f32; 3],
    pub sky_curve: f32,
    pub ground_curve: f32,
    pub sky_energy: f32,
    pub ground_energy: f32,
    pub sun_angle_max: f32,
    pub sun_curve: f32,
}

/// The parts of Godot's `Environment` OpenShooter uses (colors sRGB).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Environment {
    pub sky: Sky,
    pub ambient_color: [f32; 3],
    pub ambient_energy: f32,
    pub fog_enabled: bool,
    pub fog_color: [f32; 3],
    pub fog_energy: f32,
    pub fog_density: f32,
    pub fog_sky_affect: f32,
    pub fog_depth_begin: f32,
    pub fog_depth_end: f32,
    pub fog_depth_curve: f32,
    pub tonemap_mode: u8,
    pub exposure: f32,
    pub agx_white: f32,
    pub agx_contrast: f32,
    pub brightness: f32,
    pub contrast: f32,
    pub saturation: f32,
}

/// A map as exported from Godot.
#[derive(Clone, Copy, Debug)]
pub struct Map<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub blocks: BlockList<'a>,
    pub planes: &'a [Plane<'a>],
    pub lights: &'a [Light],
    pub env: Environment,
    pub spawns: &'a [[f32; 3]],
    pub waypoints: &'a [[f32; 3]],
}

/// GPU vertex: position, normal, linear albedo + roughness, metallic +
/// emission. 48 bytes, no padding.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct Vertex3 {
    pub pos: [f32; 3],
    pub normal: [f32; 3],
    pub color: [f32; 4],
    pub extra: [f32; 2],
}

/// What a chunk is drawn with.
#[derive(Clone, Copy, Debug, Default)]
pub struct Chunk<'a> {
    pub first: u32,
    pub count: u32,
    pub aabb: Aabb,
    /// Small pieces: drawn only up close, cast no shadow.
    pub detail: bool,
    /// Ground planes: albedo texture sampled with world-space UVs.
    pub texture: Option<&'a Texture<'a>>,
    pub uv_scale: f32,
}

/// The renderable mesh of a map.
pub struct Mesh<'a> {
    pub verts: ArrayList<'a, Vertex3>,
    pub indices: ArrayList<'a, u32>,
    pub chunks: ArrayList<'a, Chunk<'a>>,
    /// Bumped whenever the vertex data is rebuilt in place; GPU backends use
    /// it to invalidate their upload cache.
    pub version: u32,
}

/// Godot's `Color.srgb_to_linear` for one channel.
pub fn srgb_to_linear(c: f32) -> f32 {
    if c < 0.04045 {
        c * (1.0 / 12.92)
    } else {
        math::pow((c + 0.055) * (1.0 / 1.055), 2.4)
    }
}

struct Builder<'a, 'm> {
    alloc: &'a dyn Allocator,
    mesh: &'m mut Mesh<'a>,
    aabb: Aabb,
    /// Normal transform (cofactors of the basis) of the last transform
    /// seen by `vert`, keyed by its address: round shapes call `vert` per
    /// vertex with the same transform.
    cof_for: usize,
    cof: [Vec3; 3],
    /// Fewer segments on round shapes (consoles' characters).
    low: bool,
}

impl<'a> Builder<'a, '_> {
    fn vert(
        &mut self,
        t: &Transform3,
        p: Vec3,
        n: Vec3,
        color: [f32; 4],
        extra: [f32; 2],
    ) -> Result<u32, OutOfMemory> {
        let key = t as *const Transform3 as usize;
        if key != self.cof_for {
            self.cof_for = key;
            self.cof = [t.y.cross(t.z), t.z.cross(t.x), t.x.cross(t.y)];
        }
        let [cx, cy, cz] = self.cof;
        let wn = (cx * n.x + cy * n.y + cz * n.z).normalized();
        self.vert_wn(t, p, wn.to_array(), color, extra)
    }

    /// [`vert`](Self::vert) with the normal already in world space (a flat
    /// face transforms it once for its four corners).
    fn vert_wn(
        &mut self,
        t: &Transform3,
        p: Vec3,
        wn: [f32; 3],
        color: [f32; 4],
        extra: [f32; 2],
    ) -> Result<u32, OutOfMemory> {
        let wp = t.point(p);
        self.aabb.expand(wp);
        let i = self.mesh.verts.len() as u32;
        self.mesh.verts.push(
            self.alloc,
            Vertex3 {
                pos: wp.to_array(),
                normal: wn,
                color,
                extra,
            },
        )?;
        Ok(i)
    }
    fn tri(&mut self, a: u32, b: u32, c: u32) -> Result<(), OutOfMemory> {
        self.mesh.indices.extend_from_slice(self.alloc, &[a, b, c])
    }
    fn quad(&mut self, a: u32, b: u32, c: u32, d: u32) -> Result<(), OutOfMemory> {
        self.tri(a, b, c)?;
        self.tri(a, c, d)
    }

    /// Godot `BoxMesh`: 6 flat faces, counter-clockwise seen from outside.
    fn cube(
        &mut self,
        t: &Transform3,
        s: Vec3,
        c: [f32; 4],
        e: [f32; 2],
    ) -> Result<(), OutOfMemory> {
        // A new block: its transform may sit where the last one did.
        self.cof_for = 0;
        let h = s * 0.5;
        let faces: [(Vec3, Vec3, Vec3); 6] = [
            (v3(1.0, 0.0, 0.0), v3(0.0, 0.0, -1.0), v3(0.0, 1.0, 0.0)),
            (v3(-1.0, 0.0, 0.0), v3(0.0, 0.0, 1.0), v3(0.0, 1.0, 0.0)),
            (v3(0.0, 1.0, 0.0), v3(1.0, 0.0, 0.0), v3(0.0, 0.0, -1.0)),
            (v3(0.0, -1.0, 0.0), v3(1.0, 0.0, 0.0), v3(0.0, 0.0, 1.0)),
            (v3(0.0, 0.0, 1.0), v3(1.0, 0.0, 0.0), v3(0.0, 1.0, 0.0)),
            (v3(0.0, 0.0, -1.0), v3(-1.0, 0.0, 0.0), v3(0.0, 1.0, 0.0)),
        ];
        for (n, u, v) in faces {
            let center = v3(n.x * h.x, n.y * h.y, n.z * h.z);
            let du = v3(u.x * h.x, u.y * h.y, u.z * h.z);
            let dv = v3(v.x * h.x, v.y * h.y, v.z * h.z);
            let wn = t.normal(n).to_array();
            let a = self.vert_wn(t, center - du - dv, wn, c, e)?;
            let b = self.vert_wn(t, center + du - dv, wn, c, e)?;
            let cc = self.vert_wn(t, center + du + dv, wn, c, e)?;
            let d = self.vert_wn(t, center - du + dv, wn, c, e)?;
            self.quad(a, b, cc, d)?;
        }
        Ok(())
    }

    /// Godot `CylinderMesh`, radial_segments 10, rings 1, with caps.
    fn cylinder(
        &mut self,
        t: &Transform3,
        s: Vec3,
        c: [f32; 4],
        e: [f32; 2],
    ) -> Result<(), OutOfMemory> {
        // A new block: its transform may sit where the last one did.
        self.cof_for = 0;
        const SEG: usize = 10;
        let (r, hh) = (s.x * 0.5, s.y * 0.5);
        let base = self.mesh.verts.len() as u32;
        for i in 0..=SEG {
            let a = TAU * i as f32 / SEG as f32;
            let (x, z) = (math::sin(a), math::cos(a));
            let n = v3(x, 0.0, z);
            self.vert(t, v3(x * r, hh, z * r), n, c, e)?;
            self.vert(t, v3(x * r, -hh, z * r), n, c, e)?;
        }
        for i in 0..SEG as u32 {
            let (top0, bot0, top1, bot1) = (
                base + i * 2,
                base + i * 2 + 1,
                base + i * 2 + 2,
                base + i * 2 + 3,
            );
            self.quad(top0, bot0, bot1, top1)?;
        }
        for (y, ny) in [(hh, 1.0f32), (-hh, -1.0)] {
            let center = self.vert(t, v3(0.0, y, 0.0), v3(0.0, ny, 0.0), c, e)?;
            let ring = self.mesh.verts.len() as u32;
            for i in 0..=SEG {
                let a = TAU * i as f32 / SEG as f32;
                self.vert(
                    t,
                    v3(math::sin(a) * r, y, math::cos(a) * r),
                    v3(0.0, ny, 0.0),
                    c,
                    e,
                )?;
            }
            for i in 0..SEG as u32 {
                if ny > 0.0 {
                    self.tri(center, ring + i, ring + i + 1)?;
                } else {
                    self.tri(center, ring + i + 1, ring + i)?;
                }
            }
        }
        Ok(())
    }

    /// Godot `SphereMesh`, radial_segments 12, rings 6 (an ellipsoid when
    /// height differs from the diameter).
    fn sphere(
        &mut self,
        t: &Transform3,
        s: Vec3,
        c: [f32; 4],
        e: [f32; 2],
    ) -> Result<(), OutOfMemory> {
        // A new block: its transform may sit where the last one did.
        self.cof_for = 0;
        let (rad, rings) = if self.low { (6, 3) } else { (12, 6) };
        let (r, hh) = (s.x * 0.5, s.y * 0.5);
        let base = self.mesh.verts.len() as u32;
        for j in 0..=rings + 1 {
            let v = j as f32 / (rings + 1) as f32;
            let w = math::sin(PI * v);
            let y = math::cos(PI * v);
            for i in 0..=rad {
                let a = TAU * i as f32 / rad as f32;
                let (x, z) = (math::sin(a) * w, math::cos(a) * w);
                self.vert(t, v3(x * r, y * hh, z * r), v3(x, y, z), c, e)?;
            }
        }
        let row = (rad + 1) as u32;
        for j in 0..(rings + 1) as u32 {
            for i in 0..rad as u32 {
                let a = base + j * row + i;
                let b = a + row;
                self.quad(a, b, b + 1, a + 1)?;
            }
        }
        Ok(())
    }
}

impl<'a> Mesh<'a> {
    /// Builds the visible blocks and planes of `map`, grouped by
    /// `chunk_size` meters and by detail/non-detail.
    pub fn build(
        alloc: &'a dyn Allocator,
        map: &Map<'a>,
        chunk_size: f32,
    ) -> Result<Mesh<'a>, OutOfMemory> {
        let mut mesh = Mesh {
            verts: ArrayList::new(),
            indices: ArrayList::new(),
            chunks: ArrayList::new(),
            version: 0,
        };
        let key = |b: &Block| -> (i32, i32, bool) {
            (
                math::floor(b.xform[9] / chunk_size) as i32,
                math::floor(b.xform[11] / chunk_size) as i32,
                b.flags & FLAG_DETAIL != 0,
            )
        };
        let visible = |b: &Block| b.flags & FLAG_VISIBLE != 0 && b.size[0] > 0.0 && b.size[1] > 0.0;
        // Unique chunk keys (no hash map: a small list, linear search).
        let mut keys: ArrayList<'a, (i32, i32, bool)> = ArrayList::new();
        for b in map.blocks.iter().filter(visible) {
            let k = key(&b);
            if !keys.as_slice().contains(&k) {
                keys.push(alloc, k)?;
            }
        }
        for &k in keys.as_slice() {
            let first = mesh.indices.len() as u32;
            let mut builder = Builder {
                alloc,
                mesh: &mut mesh,
                aabb: Aabb::EMPTY,
                cof_for: 0,
                cof: [Vec3::ZERO; 3],
                low: false,
            };
            for b in map.blocks.iter().filter(visible) {
                if key(&b) != k {
                    continue;
                }
                let t = Transform3::from_array(&b.xform);
                let color = [
                    srgb_to_linear(b.color[0]),
                    srgb_to_linear(b.color[1]),
                    srgb_to_linear(b.color[2]),
                    b.roughness,
                ];
                let extra = [b.metallic, b.emission];
                let size = v3(b.size[0], b.size[1], b.size[2]);
                match b.shape {
                    SHAPE_CYLINDER => builder.cylinder(&t, size, color, extra)?,
                    SHAPE_SPHERE => builder.sphere(&t, size, color, extra)?,
                    _ => builder.cube(&t, size, color, extra)?,
                }
            }
            let aabb = builder.aabb;
            let count = mesh.indices.len() as u32 - first;
            mesh.chunks.push(
                alloc,
                Chunk {
                    first,
                    count,
                    aabb,
                    detail: k.2,
                    texture: None,
                    uv_scale: 0.0,
                },
            )?;
        }
        for p in map.planes {
            let first = mesh.indices.len() as u32;
            let t = Transform3::from_array(&p.xform);
            let color = [
                srgb_to_linear(p.albedo[0]),
                srgb_to_linear(p.albedo[1]),
                srgb_to_linear(p.albedo[2]),
                p.roughness,
            ];
            let mut builder = Builder {
                alloc,
                mesh: &mut mesh,
                aabb: Aabb::EMPTY,
                cof_for: 0,
                cof: [Vec3::ZERO; 3],
                low: false,
            };
            let (hx, hz) = (p.size[0] * 0.5, p.size[1] * 0.5);
            let n = Vec3::UP;
            let e = [p.metallic, 0.0];
            let a = builder.vert(&t, v3(-hx, 0.0, -hz), n, color, e)?;
            let b = builder.vert(&t, v3(-hx, 0.0, hz), n, color, e)?;
            let c = builder.vert(&t, v3(hx, 0.0, hz), n, color, e)?;
            let d = builder.vert(&t, v3(hx, 0.0, -hz), n, color, e)?;
            builder.quad(a, b, c, d)?;
            let aabb = builder.aabb;
            mesh.chunks.push(
                alloc,
                Chunk {
                    first,
                    count: 6,
                    aabb,
                    detail: false,
                    texture: p.texture,
                    uv_scale: p.uv_scale,
                },
            )?;
        }
        Ok(mesh)
    }

    pub fn empty() -> Mesh<'a> {
        Mesh {
            verts: ArrayList::new(),
            indices: ArrayList::new(),
            chunks: ArrayList::new(),
            version: 0,
        }
    }

    /// Drops the geometry but keeps the allocated capacity.
    pub fn clear(&mut self) {
        self.verts.clear();
        self.indices.clear();
        self.chunks.clear();
        self.version = self.version.wrapping_add(1);
    }

    /// Ensures the lists can hold the given counts, keeping the old geometry
    /// intact if the allocation fails.
    pub fn reserve(
        &mut self,
        alloc: &'a dyn Allocator,
        verts: usize,
        indices: usize,
    ) -> Result<(), OutOfMemory> {
        self.verts.ensure_unused(alloc, verts)?;
        self.indices.ensure_unused(alloc, indices)?;
        self.chunks.ensure_unused(alloc, 1)?;
        Ok(())
    }

    /// Rebuilds this mesh from a small block list (the menu character), one
    /// chunk per block: backends without a depth buffer (the PS2) sort the
    /// blocks, which are convex, instead of the triangles. The caller should
    /// reserve first; on failure the mesh may be partially built, so callers
    /// keep the previous frame on error.
    pub fn rebuild_blocks(
        &mut self,
        alloc: &'a dyn Allocator,
        blocks: &[Block],
    ) -> Result<(), OutOfMemory> {
        self.rebuild_blocks_lod(alloc, blocks, false)
    }

    /// [`rebuild_blocks`](Self::rebuild_blocks); `low`: spheres with half
    /// the segments (6 x 3 instead of 12 x 6).
    pub fn rebuild_blocks_lod(
        &mut self,
        alloc: &'a dyn Allocator,
        blocks: &[Block],
        low: bool,
    ) -> Result<(), OutOfMemory> {
        self.clear();
        let mut builder = Builder {
            alloc,
            mesh: self,
            aabb: Aabb::EMPTY,
            cof_for: 0,
            cof: [Vec3::ZERO; 3],
            low: false,
        };
        builder.low = low;
        // Characters repeat a handful of colors: convert each once.
        let mut last_srgb = [f32::NAN; 3];
        let mut last_lin = [0.0; 3];
        for b in blocks {
            if b.flags & FLAG_VISIBLE == 0 || b.size[0] <= 0.0 || b.size[1] <= 0.0 {
                continue;
            }
            let t = Transform3::from_array(&b.xform);
            let srgb = [b.color[0], b.color[1], b.color[2]];
            if srgb.map(f32::to_bits) != last_srgb.map(f32::to_bits) {
                last_srgb = srgb;
                last_lin = srgb.map(srgb_to_linear);
            }
            let color = [last_lin[0], last_lin[1], last_lin[2], b.roughness];
            let extra = [b.metallic, b.emission];
            let size = v3(b.size[0], b.size[1], b.size[2]);
            let first = builder.mesh.indices.len() as u32;
            builder.aabb = Aabb::EMPTY;
            match b.shape {
                SHAPE_CYLINDER => builder.cylinder(&t, size, color, extra)?,
                SHAPE_SPHERE => builder.sphere(&t, size, color, extra)?,
                _ => builder.cube(&t, size, color, extra)?,
            }
            let count = builder.mesh.indices.len() as u32 - first;
            let aabb = builder.aabb;
            builder.mesh.chunks.push(
                alloc,
                Chunk {
                    first,
                    count,
                    aabb,
                    detail: false,
                    texture: None,
                    uv_scale: 0.0,
                },
            )?;
        }
        self.version = self.version.wrapping_add(1);
        Ok(())
    }
}

/// A perspective camera (Godot `Camera3D`, vertical FOV in degrees).
#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub xform: Transform3,
    pub fov_deg: f32,
    pub near: f32,
    pub far: f32,
}

/// Everything a 3D backend needs for one frame.
pub struct Frame<'f, 'a> {
    pub mesh: &'f Mesh<'a>,
    /// Optional articulated character (menu showcase). Built from the same
    /// block/vertex format as the map, so every 3D backend draws it the same.
    pub character: Option<&'f Mesh<'a>>,
    /// Everything that moves in a match (players, bots, weapons), drawn
    /// with the map in the same pass: walls hide it, it casts shadows.
    pub actors: Option<&'f Mesh<'a>>,
    pub map: &'f Map<'a>,
    pub camera: Camera,
    pub draw_distance: f32,
    pub detail_distance: f32,
    /// Fraction of the output resolution the 3D view is rendered at.
    pub render_scale: f32,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alloc::FixedBufferAllocator;

    fn blob(blocks: &[Block]) -> Vec<u8> {
        let mut out = Vec::new();
        for b in blocks {
            let mut f = vec![b.shape as f32];
            f.extend_from_slice(&b.size);
            f.extend_from_slice(&b.xform);
            f.extend_from_slice(&b.color);
            f.extend_from_slice(&[
                b.metallic,
                b.roughness,
                b.emission,
                b.flags as f32,
                b.tint as f32,
                0.0,
            ]);
            for v in f {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        out
    }

    fn block(shape: u8, x: f32, flags: u8) -> Block {
        let mut xform = [0.0; 12];
        xform[0] = 1.0;
        xform[4] = 1.0;
        xform[8] = 1.0;
        xform[9] = x;
        Block {
            shape,
            size: [1.0, 2.0, 1.0],
            xform,
            color: [1.0, 0.5, 0.0, 1.0],
            metallic: 0.0,
            roughness: 0.85,
            emission: 0.0,
            flags,
            tint: 0,
        }
    }

    fn map<'a>(blocks: BlockList<'a>) -> Map<'a> {
        Map {
            id: "t",
            name: "T",
            blocks,
            planes: &[],
            lights: &[],
            env: Environment::default(),
            spawns: &[],
            waypoints: &[],
        }
    }

    #[test]
    fn block_blob_round_trips() {
        let b = block(SHAPE_SPHERE, 3.0, FLAG_VISIBLE | FLAG_COLLIDE);
        let data = blob(&[b, b]);
        let list = BlockList { data: &data };
        assert_eq!(list.len(), 2);
        assert_eq!(list.get(1), Some(b));
        assert_eq!(list.get(2), None);
        assert_eq!(BlockList { data: &data[..10] }.len(), 0);
    }

    #[test]
    fn meshes_face_outward_and_chunk() {
        let blocks = [
            block(SHAPE_BOX, 0.0, FLAG_VISIBLE),
            block(SHAPE_CYLINDER, 1.0, FLAG_VISIBLE),
            block(SHAPE_SPHERE, 2.0, FLAG_VISIBLE | FLAG_DETAIL),
            block(SHAPE_BOX, 50.0, FLAG_VISIBLE),
            block(SHAPE_BOX, 0.0, 0), // invisible (collision only)
        ];
        let data = blob(&blocks);
        let m = map(BlockList { data: &data });
        let mut mem = vec![0u8; 1 << 20];
        let fba = FixedBufferAllocator::new(&mut mem);
        let mesh = Mesh::build(&fba, &m, 24.0).unwrap();
        assert_eq!(mesh.chunks.len(), 3, "near, near-detail, far");
        let v = mesh.verts.as_slice();
        // Every triangle winds counter-clockwise around its outward normal.
        for t in mesh.indices.as_slice().as_chunks::<3>().0 {
            let p = |i: u32| {
                let a = v[i as usize].pos;
                v3(a[0], a[1], a[2])
            };
            let face = (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0]));
            if face.length() < 1e-6 {
                continue; // sphere poles
            }
            let n = v[t[0] as usize].normal;
            assert!(face.dot(v3(n[0], n[1], n[2])) > 0.0, "inward triangle");
        }
        assert!(
            (v[0].color[0] - 1.0).abs() < 1e-6
                && (v[0].color[1] - srgb_to_linear(0.5)).abs() < 1e-6
        );
        assert!(mesh.chunks.as_slice().iter().all(|c| !c.aabb.is_empty()));
    }

    #[test]
    fn mesh_build_reports_out_of_memory() {
        let data = blob(&[block(SHAPE_SPHERE, 0.0, FLAG_VISIBLE)]);
        let m = map(BlockList { data: &data });
        let mut mem = vec![0u8; 2048];
        let fba = FixedBufferAllocator::new(&mut mem);
        assert!(Mesh::build(&fba, &m, 24.0).is_err());
    }
}
