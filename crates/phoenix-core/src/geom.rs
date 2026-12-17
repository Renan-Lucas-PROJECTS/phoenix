//! 2D geometry with Godot's conventions (y down, `Transform2D` columns).

use crate::math;
use core::ops::{Add, AddAssign, Div, Mul, Neg, Sub, SubAssign};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

pub const fn v2(x: f32, y: f32) -> Vec2 {
    Vec2 { x, y }
}

impl Vec2 {
    pub const ZERO: Vec2 = v2(0.0, 0.0);
    pub const ONE: Vec2 = v2(1.0, 1.0);

    pub fn splat(v: f32) -> Vec2 {
        v2(v, v)
    }
    pub fn dot(self, o: Vec2) -> f32 {
        self.x * o.x + self.y * o.y
    }
    pub fn cross(self, o: Vec2) -> f32 {
        self.x * o.y - self.y * o.x
    }
    pub fn length_squared(self) -> f32 {
        self.dot(self)
    }
    pub fn length(self) -> f32 {
        math::sqrt(self.length_squared())
    }
    pub fn distance_to(self, o: Vec2) -> f32 {
        (self - o).length()
    }
    pub fn normalized(self) -> Vec2 {
        let l = self.length();
        if l > 0.0 {
            self / l
        } else {
            Vec2::ZERO
        }
    }
    pub fn lerp(self, o: Vec2, t: f32) -> Vec2 {
        self + (o - self) * t
    }
    pub fn mul_v(self, o: Vec2) -> Vec2 {
        v2(self.x * o.x, self.y * o.y)
    }
    pub fn floor(self) -> Vec2 {
        v2(math::floor(self.x), math::floor(self.y))
    }
    pub fn round(self) -> Vec2 {
        v2(math::round(self.x), math::round(self.y))
    }
}

impl Add for Vec2 {
    type Output = Vec2;
    fn add(self, o: Vec2) -> Vec2 {
        v2(self.x + o.x, self.y + o.y)
    }
}
impl AddAssign for Vec2 {
    fn add_assign(&mut self, o: Vec2) {
        *self = *self + o;
    }
}
impl Sub for Vec2 {
    type Output = Vec2;
    fn sub(self, o: Vec2) -> Vec2 {
        v2(self.x - o.x, self.y - o.y)
    }
}
impl SubAssign for Vec2 {
    fn sub_assign(&mut self, o: Vec2) {
        *self = *self - o;
    }
}
impl Mul<f32> for Vec2 {
    type Output = Vec2;
    fn mul(self, s: f32) -> Vec2 {
        v2(self.x * s, self.y * s)
    }
}
impl Div<f32> for Vec2 {
    type Output = Vec2;
    fn div(self, s: f32) -> Vec2 {
        v2(self.x / s, self.y / s)
    }
}
impl Neg for Vec2 {
    type Output = Vec2;
    fn neg(self) -> Vec2 {
        v2(-self.x, -self.y)
    }
}

/// Axis-aligned rectangle (Godot `Rect2`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub pos: Vec2,
    pub size: Vec2,
}

pub const fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect {
        pos: v2(x, y),
        size: v2(w, h),
    }
}

impl Rect {
    pub fn end(&self) -> Vec2 {
        self.pos + self.size
    }
    pub fn center(&self) -> Vec2 {
        self.pos + self.size * 0.5
    }
    pub fn has_point(&self, p: Vec2) -> bool {
        p.x >= self.pos.x
            && p.y >= self.pos.y
            && p.x < self.pos.x + self.size.x
            && p.y < self.pos.y + self.size.y
    }
    pub fn grow(&self, by: f32) -> Rect {
        rect(
            self.pos.x - by,
            self.pos.y - by,
            self.size.x + 2.0 * by,
            self.size.y + 2.0 * by,
        )
    }
    /// Grows each side independently (left, top, right, bottom).
    pub fn grow_sides(&self, l: f32, t: f32, r: f32, b: f32) -> Rect {
        rect(
            self.pos.x - l,
            self.pos.y - t,
            self.size.x + l + r,
            self.size.y + t + b,
        )
    }
    pub fn intersection(&self, o: &Rect) -> Rect {
        let x0 = math::max(self.pos.x, o.pos.x);
        let y0 = math::max(self.pos.y, o.pos.y);
        let x1 = math::min(self.end().x, o.end().x);
        let y1 = math::min(self.end().y, o.end().y);
        rect(x0, y0, math::max(0.0, x1 - x0), math::max(0.0, y1 - y0))
    }
}

/// Affine transform, Godot `Transform2D`: `p' = x * p.x + y * p.y + origin`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Xform {
    pub x: Vec2,
    pub y: Vec2,
    pub origin: Vec2,
}

impl Default for Xform {
    fn default() -> Self {
        Xform::IDENTITY
    }
}

impl Xform {
    pub const IDENTITY: Xform = Xform {
        x: v2(1.0, 0.0),
        y: v2(0.0, 1.0),
        origin: v2(0.0, 0.0),
    };

    pub fn translation(t: Vec2) -> Xform {
        Xform {
            origin: t,
            ..Xform::IDENTITY
        }
    }
    pub fn scale(s: Vec2) -> Xform {
        Xform {
            x: v2(s.x, 0.0),
            y: v2(0.0, s.y),
            origin: Vec2::ZERO,
        }
    }
    pub fn rotation(a: f32) -> Xform {
        let (s, c) = (math::sin(a), math::cos(a));
        Xform {
            x: v2(c, s),
            y: v2(-s, c),
            origin: Vec2::ZERO,
        }
    }
    /// Godot's Control transform: translate to `pos`, then rotate and scale
    /// around `pivot` (local coordinates).
    pub fn control(pos: Vec2, rotation: f32, scale: Vec2, pivot: Vec2) -> Xform {
        let rs = Xform::rotation(rotation) * Xform::scale(scale);
        Xform::translation(pos + pivot) * rs * Xform::translation(-pivot)
    }
    pub fn xform(&self, p: Vec2) -> Vec2 {
        self.x * p.x + self.y * p.y + self.origin
    }
    pub fn basis_xform(&self, p: Vec2) -> Vec2 {
        self.x * p.x + self.y * p.y
    }
    pub fn determinant(&self) -> f32 {
        self.x.cross(self.y)
    }
    pub fn inverse(&self) -> Xform {
        let det = self.determinant();
        let inv = if det != 0.0 { 1.0 / det } else { 0.0 };
        let x = v2(self.y.y * inv, -self.x.y * inv);
        let y = v2(-self.y.x * inv, self.x.x * inv);
        let origin = -(x * self.origin.x + y * self.origin.y);
        Xform { x, y, origin }
    }
    /// True when the transform only translates.
    pub fn is_translation(&self) -> bool {
        self.x == v2(1.0, 0.0) && self.y == v2(0.0, 1.0)
    }
}

impl Mul for Xform {
    type Output = Xform;
    fn mul(self, o: Xform) -> Xform {
        Xform {
            x: self.basis_xform(o.x),
            y: self.basis_xform(o.y),
            origin: self.xform(o.origin),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: Vec2, b: Vec2) -> bool {
        (a - b).length() < 1e-4
    }

    #[test]
    fn inverse_round_trips() {
        let m = Xform::control(v2(100.0, 50.0), 0.3, v2(1.2, 0.8), v2(10.0, 20.0));
        let p = v2(7.0, -3.0);
        assert!(near(m.inverse().xform(m.xform(p)), p));
        assert!(near((m * m.inverse()).xform(p), p));
    }

    #[test]
    fn control_pivot_is_fixed() {
        // Scaling around the pivot leaves the pivot where it was.
        let m = Xform::control(v2(30.0, 40.0), 0.0, v2(2.0, 2.0), v2(5.0, 5.0));
        assert!(near(m.xform(v2(5.0, 5.0)), v2(35.0, 45.0)));
        assert!(near(m.xform(v2(0.0, 0.0)), v2(25.0, 35.0)));
    }

    #[test]
    fn rect_ops() {
        let r = rect(10.0, 10.0, 20.0, 10.0);
        assert!(r.has_point(v2(10.0, 10.0)));
        assert!(!r.has_point(v2(30.0, 15.0)));
        assert_eq!(r.grow(2.0), rect(8.0, 8.0, 24.0, 14.0));
        assert_eq!(
            r.intersection(&rect(25.0, 0.0, 100.0, 15.0)),
            rect(25.0, 10.0, 5.0, 5.0)
        );
        assert_eq!(
            r.intersection(&rect(100.0, 100.0, 1.0, 1.0)).size,
            Vec2::ZERO
        );
    }
}
