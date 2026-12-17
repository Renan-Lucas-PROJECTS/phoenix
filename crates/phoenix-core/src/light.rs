#![allow(clippy::excessive_precision)]
//! The map's lights as the PC's 3D renderer applies them, for renderers
//! that light per vertex (consoles): sun, fill and ambient (Lambert: the
//! PC's Burley diffuse without specular), then the same exposure, AgX
//! curve, sRGB and brightness / contrast / saturation as the PC's tonemap
//! pass. The curves that need `pow` are tables (pow is software on the
//! PS2's EE). Used by the PS2 and by the host baker of its maps.

use crate::math;
use crate::math3d::{v3, Vec3};
use crate::scene3d::{srgb_to_linear, Map};

/// The map's lights and tonemap, as the PC's 3D renderer sets them up.
pub struct Lighting {
    /// Sun visibility along the character's height (0 m .. 2 m), from rays
    /// cast at the map's blocks once at boot: the PC's shadow map, reduced
    /// to what the character needs (it stays on its spot).
    sun_seen: [f32; SHADOW_SAMPLES],
    pub uniform_sun: bool,
    sun_dir: Vec3,
    sun: [f32; 3],
    fill_dir: Vec3,
    fill: [f32; 3],
    ambient: [f32; 3],
    exposure: f32,
    agx: bool,
    awp: [f32; 4],
    bcs: [f32; 3],
    /// The curves that need `pow`, tabulated (pow is software on the EE):
    /// the AgX toe over [0, 0.18) and linear -> sRGB over [0, 1].
    toe: [f32; LUT],
    srgb: [f32; LUT],
}

const LUT: usize = 1024;

/// Linear interpolation in a table covering [0, max].
fn lut(t: &[f32; LUT], x: f32, max: f32) -> f32 {
    let f = math::saturate(x / max) * (LUT - 1) as f32;
    // Clamp before the cast: the table covers [0, max] and Rust's float ->
    // int cast saturates, so this is safe on every target.
    let i = (f as i32).clamp(0, (LUT - 2) as i32) as usize;
    t[i] + (t[i + 1] - t[i]) * (f - i as i32 as f32)
}

const SHADOW_SAMPLES: usize = 21;
const SHADOW_HEIGHT: f32 = 2.0;
/// Where the character stands (avatar.rs: AVATAR_Z, x = 0).
const SPOT: Vec3 = v3(0.0, 0.0, 18.0);

/// True if the ray `o + t*d` (t > 0) hits a block of the map.
fn blocked(map: &Map<'_>, o: Vec3, d: Vec3) -> bool {
    map.blocks
        .iter()
        .filter(|b| b.flags & crate::scene3d::FLAG_DETAIL == 0)
        .any(|b| {
            let t = crate::math3d::Transform3::from_array(&b.xform);
            // Into the block's local space (basis may be scaled): rows of the
            // inverse are the cofactors over the determinant.
            let (a, bb, c) = (t.x, t.y, t.z);
            let (r0, r1, r2) = (bb.cross(c), c.cross(a), a.cross(bb));
            let det = a.dot(r0);
            if math::abs(det) < 1e-9 {
                return false;
            }
            let inv = 1.0 / det;
            let p = o - t.origin;
            let lo = v3(r0.dot(p), r1.dot(p), r2.dot(p)) * inv;
            let ld = v3(r0.dot(d), r1.dot(d), r2.dot(d)) * inv;
            // Slab test against the box [-size/2, size/2].
            let (mut t0, mut t1) = (0.05f32, 1.0e4f32);
            for (o, d, h) in [
                (lo.x, ld.x, b.size[0] * 0.5),
                (lo.y, ld.y, b.size[1] * 0.5),
                (lo.z, ld.z, b.size[2] * 0.5),
            ] {
                if math::abs(d) < 1e-9 {
                    if o < -h || o > h {
                        return false;
                    }
                    continue;
                }
                let (mut a, mut b2) = ((-h - o) / d, (h - o) / d);
                if a > b2 {
                    core::mem::swap(&mut a, &mut b2);
                }
                t0 = math::max(t0, a);
                t1 = math::min(t1, b2);
                if t0 > t1 {
                    return false;
                }
            }
            true
        })
}

pub fn lin(c: [f32; 3]) -> [f32; 3] {
    c.map(srgb_to_linear)
}

impl Lighting {
    pub fn new(map: &Map<'_>) -> Lighting {
        let to_light = |d: [f32; 3]| -> Vec3 { -v3(d[0], d[1], d[2]).normalized() };
        // Lights: the sun (the one with a shadow) and the fill.
        let sun = map.lights.iter().find(|l| l.shadow).or(map.lights.first());
        let fill = map.lights.iter().find(|l| !l.shadow);
        let (sun_dir, sun_c) = match sun {
            // Godot's directional energy is in physical units (x PI); the
            // Burley/Lambert term divides by PI again.
            Some(l) => (to_light(l.direction), lin(l.color).map(|c| c * l.energy)),
            None => (v3(0.0, 1.0, 0.0), [0.0; 3]),
        };
        let (fill_dir, fill_c) = match fill {
            Some(l) => (to_light(l.direction), lin(l.color).map(|c| c * l.energy)),
            None => (v3(0.0, 1.0, 0.0), [0.0; 3]),
        };
        let env = &map.env;
        let mut sun_seen = [1.0; SHADOW_SAMPLES];
        for (i, seen) in sun_seen.iter_mut().enumerate() {
            let y = SHADOW_HEIGHT * i as f32 / (SHADOW_SAMPLES - 1) as f32;
            if blocked(map, SPOT + v3(0.0, y, 0.0), sun_dir) {
                *seen = 0.0;
            }
        }
        let awp = agx_params(env.agx_contrast, env.agx_white);
        let mut toe = [0.0; LUT];
        let mut srgb = [0.0; LUT];
        for i in 0..LUT {
            let x = i as f32 / (LUT - 1) as f32;
            let t = math::pow(x * 0.18, awp[0]);
            toe[i] = t / (t + awp[1]);
            srgb[i] = linear_to_srgb(x);
        }
        let uniform_sun = sun_seen.iter().all(|&v| v == sun_seen[0]);
        Lighting {
            uniform_sun,
            toe,
            srgb,
            sun_seen,
            sun_dir,
            sun: sun_c,
            fill_dir,
            fill: fill_c,
            ambient: lin(env.ambient_color).map(|c| c * env.ambient_energy),
            exposure: env.exposure,
            agx: env.tonemap_mode >= 4,
            awp,
            bcs: [env.brightness, env.contrast, env.saturation],
        }
    }

    /// A surface fully in the sun (the match map: no shadow map here).
    pub fn shade_open(&self, albedo: [f32; 3], emission: f32, n: Vec3) -> [f32; 3] {
        let ks = math::max(n.dot(self.sun_dir), 0.0);
        let kf = math::max(n.dot(self.fill_dir), 0.0);
        let mut c = [0.0; 3];
        for i in 0..3 {
            let light = self.sun[i] * ks + self.fill[i] * kf + self.ambient[i];
            c[i] = math::max(albedo[i] * (light + emission) * self.exposure, 0.0);
        }
        self.display(c)
    }

    /// Linear radiance (already exposed) to the display color: AgX, sRGB,
    /// brightness / contrast / saturation, as the PC's tonemap pass.
    pub fn display(&self, c: [f32; 3]) -> [f32; 3] {
        let c = if self.agx {
            tonemap_agx(c, &self.awp, &self.toe)
        } else {
            c
        };
        let mut c = c.map(|v| lut(&self.srgb, v, 1.0));
        let [b, k, s] = self.bcs;
        for v in c.iter_mut() {
            *v = 0.5 + (*v * b - 0.5) * k;
        }
        let g = (c[0] + c[1] + c[2]) * (1.0 / 3.0);
        c.map(|v| math::saturate(g + (v - g) * s))
    }

    /// [`shade_open`](Self::shade_open) from the two light terms (N.sun,
    /// N.fill, both clamped at 0): players' colors come from a table over
    /// them.
    pub fn shade_k(&self, albedo: [f32; 3], emission: f32, ks: f32, kf: f32) -> [f32; 3] {
        let mut c = [0.0; 3];
        for i in 0..3 {
            let light = self.sun[i] * ks + self.fill[i] * kf + self.ambient[i];
            c[i] = math::max(albedo[i] * (light + emission) * self.exposure, 0.0);
        }
        self.display(c)
    }

    pub fn fill_dir(&self) -> Vec3 {
        self.fill_dir
    }

    pub fn exposure(&self) -> f32 {
        self.exposure
    }

    pub fn sun_dir(&self) -> Vec3 {
        self.sun_dir
    }

    /// Display color (sRGB, 0..1) of a surface point.
    pub fn shade(&self, albedo: [f32; 3], emission: f32, n: Vec3, height: f32) -> [f32; 3] {
        let f = math::saturate(height / SHADOW_HEIGHT) * (SHADOW_SAMPLES - 1) as f32;
        let i = (f as usize).min(SHADOW_SAMPLES - 2);
        let seen = self.sun_seen[i] + (self.sun_seen[i + 1] - self.sun_seen[i]) * (f - i as f32);
        let ks = math::max(n.dot(self.sun_dir), 0.0) * seen;
        let kf = math::max(n.dot(self.fill_dir), 0.0);
        let mut c = [0.0; 3];
        for i in 0..3 {
            let light = self.sun[i] * ks + self.fill[i] * kf + self.ambient[i];
            c[i] = math::max(albedo[i] * (light + emission) * self.exposure, 0.0);
        }
        if self.agx {
            c = tonemap_agx(c, &self.awp, &self.toe);
        }
        let mut c = c.map(|v| lut(&self.srgb, v, 1.0));
        // Brightness / contrast / saturation (Godot apply_bcs).
        let [b, k, s] = self.bcs;
        for v in c.iter_mut() {
            *v = 0.5 + (*v * b - 0.5) * k;
        }
        let g = (c[0] + c[1] + c[2]) * (1.0 / 3.0);
        c.map(|v| math::saturate(g + (v - g) * s))
    }
}

/// The PC's `agx_params`: allenwp curve through middle gray.
fn agx_params(contrast: f32, white: f32) -> [f32; 4] {
    let cp = 0.18f32;
    let shoulder_max = 1.0 - cp;
    let toe_a = (1.0 / cp - 1.0) * math::pow(cp, contrast);
    let den = math::pow(cp, contrast) + toe_a;
    let slope = contrast * math::pow(cp, contrast - 1.0) * toe_a / (den * den);
    let s0 = math::max(white - cp, 1e-3);
    let w = slope * s0 * s0 / shoulder_max;
    [contrast, toe_a, slope, w]
}

/// Godot 4.7 `tonemap_agx` (Rec.2020 inset, allenwp curve, outset).
fn tonemap_agx(c: [f32; 3], awp: &[f32; 4], toe: &[f32; LUT]) -> [f32; 3] {
    // GLSL mat3 constants are column-major: row i = (m[i], m[3+i], m[6+i]).
    const INSET: [f32; 9] = [
        0.544_814_7,
        0.140_416_95,
        0.088_810_42,
        0.373_787_4,
        0.754_137_55,
        0.178_871_76,
        0.081_397_855,
        0.105_445_5,
        0.732_317_8,
    ];
    const OUTSET: [f32; 9] = [
        1.964_887_4,
        -0.299_313_37,
        -0.164_352_74,
        -0.855_988_5,
        1.326_398,
        -0.238_183_97,
        -0.108_898_92,
        -0.027_084_6,
        1.402_536_7,
    ];
    let mul = |m: &[f32; 9], v: [f32; 3]| {
        [
            m[0] * v[0] + m[3] * v[1] + m[6] * v[2],
            m[1] * v[0] + m[4] * v[1] + m[7] * v[2],
            m[2] * v[0] + m[5] * v[1] + m[8] * v[2],
        ]
    };
    let x = mul(&INSET, c);
    let curve = |x: f32| -> f32 {
        const CROSS: f32 = 0.18;
        if x < CROSS {
            lut(toe, x, CROSS)
        } else {
            let s = x - CROSS;
            let ss = awp[2] * s;
            ss * (1.0 + s / awp[3]) / (1.0 + ss / (1.0 - CROSS)) + CROSS
        }
    };
    let y = x.map(|v| math::min(curve(v), 1.0));
    mul(&OUTSET, y)
}

fn linear_to_srgb(c: f32) -> f32 {
    let c = math::max(c, 0.0);
    if c < 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * math::pow(c, 1.0 / 2.4) - 0.055
    }
}
