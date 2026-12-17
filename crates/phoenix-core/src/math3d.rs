//! 3D math with Godot's conventions: right-handed, Y up, cameras look down
//! -Z, vertical field of view, column vectors (`Mat4::mul_point`).

use crate::math;
use core::ops::{Add, Mul, Neg, Sub};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

pub const fn v3(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3 { x, y, z }
}

impl Vec3 {
    pub const ZERO: Vec3 = v3(0.0, 0.0, 0.0);
    pub const UP: Vec3 = v3(0.0, 1.0, 0.0);
    pub fn dot(self, o: Vec3) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }
    pub fn cross(self, o: Vec3) -> Vec3 {
        v3(
            self.y * o.z - self.z * o.y,
            self.z * o.x - self.x * o.z,
            self.x * o.y - self.y * o.x,
        )
    }
    pub fn length(self) -> f32 {
        math::sqrt(self.dot(self))
    }
    pub fn normalized(self) -> Vec3 {
        let l = self.length();
        if l > 0.0 {
            self * (1.0 / l)
        } else {
            Vec3::ZERO
        }
    }
    pub fn min(self, o: Vec3) -> Vec3 {
        v3(
            math::min(self.x, o.x),
            math::min(self.y, o.y),
            math::min(self.z, o.z),
        )
    }
    pub fn max(self, o: Vec3) -> Vec3 {
        v3(
            math::max(self.x, o.x),
            math::max(self.y, o.y),
            math::max(self.z, o.z),
        )
    }
    pub fn lerp(self, o: Vec3, t: f32) -> Vec3 {
        self + (o - self) * t
    }
    pub fn to_array(self) -> [f32; 3] {
        [self.x, self.y, self.z]
    }
}

impl Add for Vec3 {
    type Output = Vec3;
    fn add(self, o: Vec3) -> Vec3 {
        v3(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}
impl Sub for Vec3 {
    type Output = Vec3;
    fn sub(self, o: Vec3) -> Vec3 {
        v3(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}
impl Mul<f32> for Vec3 {
    type Output = Vec3;
    fn mul(self, s: f32) -> Vec3 {
        v3(self.x * s, self.y * s, self.z * s)
    }
}
impl Neg for Vec3 {
    type Output = Vec3;
    fn neg(self) -> Vec3 {
        v3(-self.x, -self.y, -self.z)
    }
}

/// Godot `Transform3D`: basis columns `x, y, z` plus `origin`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform3 {
    pub x: Vec3,
    pub y: Vec3,
    pub z: Vec3,
    pub origin: Vec3,
}

impl Default for Transform3 {
    fn default() -> Self {
        Transform3::IDENTITY
    }
}

impl Transform3 {
    pub const IDENTITY: Transform3 = Transform3 {
        x: v3(1.0, 0.0, 0.0),
        y: v3(0.0, 1.0, 0.0),
        z: v3(0.0, 0.0, 1.0),
        origin: Vec3::ZERO,
    };

    /// From Godot's 12 floats (basis x, y, z columns, then origin).
    pub fn from_array(a: &[f32; 12]) -> Transform3 {
        Transform3 {
            x: v3(a[0], a[1], a[2]),
            y: v3(a[3], a[4], a[5]),
            z: v3(a[6], a[7], a[8]),
            origin: v3(a[9], a[10], a[11]),
        }
    }
    pub fn basis(&self, v: Vec3) -> Vec3 {
        self.x * v.x + self.y * v.y + self.z * v.z
    }
    pub fn point(&self, v: Vec3) -> Vec3 {
        self.basis(v) + self.origin
    }
    /// Transforms a normal (inverse transpose of the basis), normalized.
    pub fn normal(&self, n: Vec3) -> Vec3 {
        // Rows of the inverse-transpose = cofactors of the basis.
        let (a, b, c) = (self.x, self.y, self.z);
        let cx = b.cross(c);
        let cy = c.cross(a);
        let cz = a.cross(b);
        (cx * n.x + cy * n.y + cz * n.z).normalized()
    }
    /// Godot `looking_at`: -Z toward `target`.
    pub fn looking_at(eye: Vec3, target: Vec3, up: Vec3) -> Transform3 {
        let z = (eye - target).normalized();
        let x = up.cross(z).normalized();
        let y = z.cross(x);
        Transform3 {
            x,
            y,
            z,
            origin: eye,
        }
    }
}

/// Column-major 4×4 matrix (OpenGL layout).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat4(pub [f32; 16]);

impl Mat4 {
    pub const IDENTITY: Mat4 = Mat4([
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ]);

    fn at(&self, row: usize, col: usize) -> f32 {
        self.0[col * 4 + row]
    }

    pub fn mul(&self, o: &Mat4) -> Mat4 {
        let mut r = [0.0; 16];
        for c in 0..4 {
            for row in 0..4 {
                let mut s = 0.0;
                for k in 0..4 {
                    s += self.at(row, k) * o.at(k, c);
                }
                r[c * 4 + row] = s;
            }
        }
        Mat4(r)
    }

    /// Projects a point (with the perspective divide).
    pub fn project(&self, p: Vec3) -> Vec3 {
        let x = self.at(0, 0) * p.x + self.at(0, 1) * p.y + self.at(0, 2) * p.z + self.at(0, 3);
        let y = self.at(1, 0) * p.x + self.at(1, 1) * p.y + self.at(1, 2) * p.z + self.at(1, 3);
        let z = self.at(2, 0) * p.x + self.at(2, 1) * p.y + self.at(2, 2) * p.z + self.at(2, 3);
        let w = self.at(3, 0) * p.x + self.at(3, 1) * p.y + self.at(3, 2) * p.z + self.at(3, 3);
        let iw = if w != 0.0 { 1.0 / w } else { 0.0 };
        v3(x * iw, y * iw, z * iw)
    }

    /// Godot/OpenGL perspective: vertical `fov_y` in radians.
    pub fn perspective(fov_y: f32, aspect: f32, near: f32, far: f32) -> Mat4 {
        let f = 1.0 / math::tan(fov_y * 0.5);
        let nf = 1.0 / (near - far);
        Mat4([
            f / aspect,
            0.0,
            0.0,
            0.0,
            0.0,
            f,
            0.0,
            0.0,
            0.0,
            0.0,
            (far + near) * nf,
            -1.0,
            0.0,
            0.0,
            2.0 * far * near * nf,
            0.0,
        ])
    }

    pub fn orthographic(l: f32, r: f32, b: f32, t: f32, n: f32, f: f32) -> Mat4 {
        Mat4([
            2.0 / (r - l),
            0.0,
            0.0,
            0.0,
            0.0,
            2.0 / (t - b),
            0.0,
            0.0,
            0.0,
            0.0,
            -2.0 / (f - n),
            0.0,
            -(r + l) / (r - l),
            -(t + b) / (t - b),
            -(f + n) / (f - n),
            1.0,
        ])
    }

    /// View matrix (inverse of a rigid camera transform).
    pub fn view(cam: &Transform3) -> Mat4 {
        let (x, y, z, o) = (cam.x, cam.y, cam.z, cam.origin);
        Mat4([
            x.x,
            y.x,
            z.x,
            0.0,
            x.y,
            y.y,
            z.y,
            0.0,
            x.z,
            y.z,
            z.z,
            0.0,
            -x.dot(o),
            -y.dot(o),
            -z.dot(o),
            1.0,
        ])
    }
}

/// Axis-aligned box.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Aabb {
    pub min: Vec3,
    pub max: Vec3,
}

impl Aabb {
    pub const EMPTY: Aabb = Aabb {
        min: v3(f32::INFINITY, f32::INFINITY, f32::INFINITY),
        max: v3(f32::NEG_INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY),
    };
    pub fn expand(&mut self, p: Vec3) {
        self.min = self.min.min(p);
        self.max = self.max.max(p);
    }
    pub fn center(&self) -> Vec3 {
        (self.min + self.max) * 0.5
    }
    pub fn is_empty(&self) -> bool {
        self.min.x > self.max.x
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: Vec3, b: Vec3) -> bool {
        (a - b).length() < 1e-4
    }

    #[test]
    fn camera_looks_down_minus_z() {
        let cam = Transform3::looking_at(v3(0.0, 1.0, 5.0), v3(0.0, 1.0, 0.0), Vec3::UP);
        assert!(near(cam.z, v3(0.0, 0.0, 1.0)));
        let vp = Mat4::perspective(1.0, 16.0 / 9.0, 0.1, 100.0).mul(&Mat4::view(&cam));
        let c = vp.project(v3(0.0, 1.0, 0.0));
        assert!(
            c.x.abs() < 1e-5 && c.y.abs() < 1e-5 && c.z > -1.0 && c.z < 1.0,
            "target projects to the center"
        );
        let up = vp.project(v3(0.0, 2.0, 0.0));
        assert!(up.y > 0.0, "y up on screen");
        let behind = Mat4::view(&cam).project(v3(0.0, 1.0, 10.0));
        assert!(behind.z > 0.0, "behind the camera is +z in view space");
    }

    #[test]
    fn transforms_and_normals() {
        let t =
            Transform3::from_array(&[2.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 3.0]);
        assert!(near(t.point(v3(1.0, 1.0, 1.0)), v3(3.0, 3.0, 4.0)));
        // Non-uniform scale: normals stay perpendicular to the surface.
        let sheared = Transform3 {
            x: v3(1.0, 1.0, 0.0),
            y: v3(0.0, 1.0, 0.0),
            z: v3(0.0, 0.0, 1.0),
            origin: Vec3::ZERO,
        };
        let n = sheared.normal(v3(0.0, 1.0, 0.0));
        let tangent = sheared.basis(v3(1.0, 0.0, 0.0));
        assert!(n.dot(tangent).abs() < 1e-5);
    }

    #[test]
    fn ortho_maps_the_box_to_ndc() {
        let m = Mat4::orthographic(-10.0, 10.0, -5.0, 5.0, 1.0, 21.0);
        assert!(near(m.project(v3(10.0, 5.0, -1.0)), v3(1.0, 1.0, -1.0)));
        assert!(near(m.project(v3(-10.0, -5.0, -21.0)), v3(-1.0, -1.0, 1.0)));
        assert_eq!(Mat4::IDENTITY.mul(&m), m);
    }
}
