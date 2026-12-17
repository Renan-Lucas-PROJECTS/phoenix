//! Scalar math without libm.
//!
//! `core` has no `sqrt`, `sin`, `exp`... on `no_std`, and a console FPU (the
//! PS2's EE, for one) does not round like IEEE anyway. Everything here is
//! plain arithmetic on `f32`, so it gives the same answer on every target.
//! Accuracy is ~1e-6 relative, which is far below one pixel or one sample.

pub const PI: f32 = core::f32::consts::PI;
pub const TAU: f32 = core::f32::consts::TAU;
pub const FRAC_PI_2: f32 = core::f32::consts::FRAC_PI_2;
pub const LN_2: f32 = core::f32::consts::LN_2;

#[inline]
pub fn abs(x: f32) -> f32 {
    f32::from_bits(x.to_bits() & 0x7fff_ffff)
}

#[inline]
pub fn min(a: f32, b: f32) -> f32 {
    if a < b {
        a
    } else {
        b
    }
}

#[inline]
pub fn max(a: f32, b: f32) -> f32 {
    if a > b {
        a
    } else {
        b
    }
}

#[inline]
pub fn clamp(x: f32, lo: f32, hi: f32) -> f32 {
    if x < lo {
        lo
    } else if x > hi {
        hi
    } else {
        x
    }
}

#[inline]
pub fn saturate(x: f32) -> f32 {
    clamp(x, 0.0, 1.0)
}

#[inline]
pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Moves `from` toward `to` by at most `delta` (Godot `move_toward`).
pub fn move_toward(from: f32, to: f32, delta: f32) -> f32 {
    if abs(to - from) <= delta {
        to
    } else if to > from {
        from + delta
    } else {
        from - delta
    }
}

/// Largest integer value not greater than `x`.
pub fn floor(x: f32) -> f32 {
    if x.is_nan() || abs(x) >= 8_388_608.0 {
        return x; // already integral, inf or NaN
    }
    let i = x as i32 as f32;
    if i > x {
        i - 1.0
    } else {
        i
    }
}

pub fn ceil(x: f32) -> f32 {
    -floor(-x)
}

/// Rounds half away from zero (like C `roundf` and Godot's `round`).
pub fn round(x: f32) -> f32 {
    if x >= 0.0 {
        floor(x + 0.5)
    } else {
        -floor(-x + 0.5)
    }
}

/// `x - y * floor(x / y)`: the result has the sign of `y` (GLSL `mod`).
pub fn fmod_floor(x: f32, y: f32) -> f32 {
    x - y * floor(x / y)
}

pub fn sqrt(x: f32) -> f32 {
    if x <= 0.0 || x.is_nan() {
        return if x == 0.0 { 0.0 } else { f32::NAN };
    }
    if x == f32::INFINITY {
        return x;
    }
    // Scale subnormals up so the bit trick has an exponent to halve.
    let (x, scale) = if x < 1e-30 {
        (x * 1e30, 1e-15)
    } else {
        (x, 1.0)
    };
    let mut y = f32::from_bits((x.to_bits() >> 1) + 0x1fbd_1df5);
    y = 0.5 * (y + x / y);
    y = 0.5 * (y + x / y);
    y = 0.5 * (y + x / y);
    y * scale
}

/// Reduces `x` to `r` in [-pi/4, pi/4] with `x = r + q * pi/2`.
fn reduce_quarter(x: f32) -> (f32, i32) {
    // Cody-Waite: pi/2 split in a part exact in f32 and a correction.
    const P1: f32 = 1.570_312_5;
    const P2: f32 = 4.837_513e-4;
    const P3: f32 = 7.549_79e-8;
    let k = round(x * (2.0 / PI));
    let r = ((x - k * P1) - k * P2) - k * P3;
    (r, k as i32)
}

fn sin_poly(r: f32) -> f32 {
    let r2 = r * r;
    r * (1.0
        + r2 * (-1.0 / 6.0 + r2 * (1.0 / 120.0 + r2 * (-1.0 / 5040.0 + r2 * (1.0 / 362_880.0)))))
}

fn cos_poly(r: f32) -> f32 {
    let r2 = r * r;
    1.0 + r2 * (-0.5 + r2 * (1.0 / 24.0 + r2 * (-1.0 / 720.0 + r2 * (1.0 / 40320.0))))
}

pub fn sin(x: f32) -> f32 {
    if x.is_nan() || abs(x) >= 1e7 {
        return if x.is_nan() || x.is_infinite() {
            f32::NAN
        } else {
            sin(fmod_floor(x, TAU))
        };
    }
    let (r, q) = reduce_quarter(x);
    match q & 3 {
        0 => sin_poly(r),
        1 => cos_poly(r),
        2 => -sin_poly(r),
        _ => -cos_poly(r),
    }
}

pub fn cos(x: f32) -> f32 {
    if x.is_nan() || abs(x) >= 1e7 {
        return if x.is_nan() || x.is_infinite() {
            f32::NAN
        } else {
            cos(fmod_floor(x, TAU))
        };
    }
    let (r, q) = reduce_quarter(x);
    match q & 3 {
        0 => cos_poly(r),
        1 => -sin_poly(r),
        2 => -cos_poly(r),
        _ => sin_poly(r),
    }
}

pub fn tan(x: f32) -> f32 {
    sin(x) / cos(x)
}

/// 2^k for integer k, through the exponent bits.
fn pow2i(k: i32) -> f32 {
    if k > 127 {
        f32::INFINITY
    } else if k >= -126 {
        f32::from_bits(((k + 127) as u32) << 23)
    } else if k >= -149 {
        f32::from_bits(1u32 << (k + 149) as u32)
    } else {
        0.0
    }
}

pub fn exp(x: f32) -> f32 {
    if x.is_nan() {
        return x;
    }
    if x > 88.72 {
        return f32::INFINITY;
    }
    if x < -103.97 {
        return 0.0;
    }
    const L1: f32 = 0.693_145_75;
    const L2: f32 = 1.428_606_8e-6;
    let k = round(x / LN_2);
    let r = (x - k * L1) - k * L2;
    let p = 1.0
        + r * (1.0
            + r * (0.5
                + r * (1.0 / 6.0
                    + r * (1.0 / 24.0
                        + r * (1.0 / 120.0 + r * (1.0 / 720.0 + r * (1.0 / 5040.0)))))));
    let k = k as i32;
    // Split the scale so 2^k stays normal near the ends of the range.
    if k < -120 {
        p * pow2i(k + 60) * pow2i(-60)
    } else if k > 120 {
        p * pow2i(k - 60) * pow2i(60)
    } else {
        p * pow2i(k)
    }
}

/// Natural logarithm.
pub fn ln(x: f32) -> f32 {
    if x.is_nan() || x < 0.0 {
        return f32::NAN;
    }
    if x == 0.0 {
        return f32::NEG_INFINITY;
    }
    if x == f32::INFINITY {
        return x;
    }
    let (x, bias) = if x < 1.175_494_4e-38 {
        (x * 8_388_608.0, -23)
    } else {
        (x, 0)
    };
    let bits = x.to_bits();
    let mut e = ((bits >> 23) & 0xff) as i32 - 127 + bias;
    let mut m = f32::from_bits((bits & 0x007f_ffff) | 0x3f80_0000);
    if m > core::f32::consts::SQRT_2 {
        m *= 0.5;
        e += 1;
    }
    let f = (m - 1.0) / (m + 1.0);
    let s = f * f;
    let series = 1.0
        + s * (1.0 / 3.0 + s * (1.0 / 5.0 + s * (1.0 / 7.0 + s * (1.0 / 9.0 + s * (1.0 / 11.0)))));
    e as f32 * LN_2 + 2.0 * f * series
}

/// `x^y` for `x >= 0` (NaN for negative bases, like Godot's `pow` on floats).
pub fn pow(x: f32, y: f32) -> f32 {
    if y == 0.0 {
        return 1.0;
    }
    if x == 0.0 {
        return if y > 0.0 { 0.0 } else { f32::INFINITY };
    }
    if x < 0.0 {
        // Integer exponents are well defined.
        let yi = y as i32;
        if yi as f32 == y {
            let v = exp(y * ln(-x));
            return if yi & 1 == 1 { -v } else { v };
        }
        return f32::NAN;
    }
    exp(y * ln(x))
}

/// atan on [-1, 1], minimax polynomial.
fn atan_unit(x: f32) -> f32 {
    let x2 = x * x;
    x * (0.999_977_26
        + x2 * (-0.332_623_47
            + x2 * (0.193_543_46 + x2 * (-0.116_432_87 + x2 * (0.052_653_32 + x2 * -0.011_721_2)))))
}

pub fn atan(x: f32) -> f32 {
    if abs(x) <= 1.0 {
        atan_unit(x)
    } else if x > 0.0 {
        FRAC_PI_2 - atan_unit(1.0 / x)
    } else {
        -FRAC_PI_2 - atan_unit(1.0 / x)
    }
}

pub fn acos(x: f32) -> f32 {
    let x = clamp(x, -1.0, 1.0);
    atan2(sqrt(1.0 - x * x), x)
}

pub fn atan2(y: f32, x: f32) -> f32 {
    if x == 0.0 {
        return if y > 0.0 {
            FRAC_PI_2
        } else if y < 0.0 {
            -FRAC_PI_2
        } else {
            0.0
        };
    }
    let a = atan(y / x);
    if x > 0.0 {
        a
    } else if y >= 0.0 {
        a + PI
    } else {
        a - PI
    }
}

// --------------------------------------------------------------- easing
// The curves Godot's Tween and the GDScript code use.

/// Hermite smoothstep of `x` clamped to [0, 1].
pub fn smooth(x: f32) -> f32 {
    let x = saturate(x);
    x * x * (3.0 - 2.0 * x)
}

pub fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    smooth((x - e0) / (e1 - e0))
}

pub fn ease_out_cubic(x: f32) -> f32 {
    let x = 1.0 - saturate(x);
    1.0 - x * x * x
}

pub fn ease_in_out_cubic(x: f32) -> f32 {
    let x = saturate(x);
    if x < 0.5 {
        4.0 * x * x * x
    } else {
        let y = -2.0 * x + 2.0;
        1.0 - y * y * y * 0.5
    }
}

pub fn ease_out_quad(x: f32) -> f32 {
    let x = saturate(x);
    1.0 - (1.0 - x) * (1.0 - x)
}

pub fn ease_in_quad(x: f32) -> f32 {
    let x = saturate(x);
    x * x
}

pub fn ease_in_cubic(x: f32) -> f32 {
    let x = saturate(x);
    x * x * x
}

/// Godot's TRANS_BACK + EASE_OUT (overshoots ~10% then settles).
pub fn ease_out_back(x: f32) -> f32 {
    let x = saturate(x);
    const S: f32 = 1.701_58;
    let y = x - 1.0;
    y * y * ((S + 1.0) * y + S) + 1.0
}

/// Frame-rate independent approach factor: `1 - e^(-rate * dt)`.
pub fn damp(rate: f32, dt: f32) -> f32 {
    1.0 - exp(-rate * dt)
}

/// Shortest-path angle interpolation (Godot `lerp_angle`).
pub fn lerp_angle(from: f32, to: f32, t: f32) -> f32 {
    let diff = fmod_floor(to - from, TAU);
    let dist = fmod_floor(2.0 * diff, TAU) - diff;
    from + dist * t
}

/// Godot `angle_difference`: `to - from` wrapped to [-PI, PI].
pub fn angle_difference(from: f32, to: f32) -> f32 {
    let d = (to - from) % TAU;
    (2.0 * d) % TAU - d
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32, tol: f32) -> bool {
        let scale = if b.abs() > 1.0 { b.abs() } else { 1.0 };
        (a - b).abs() <= tol * scale
    }

    fn sweep(lo: f32, hi: f32, n: usize) -> impl Iterator<Item = f32> {
        (0..=n).map(move |i| lo + (hi - lo) * i as f32 / n as f32)
    }

    #[test]
    fn sqrt_matches_std() {
        for x in sweep(0.0, 1000.0, 10_000).chain(sweep(0.0, 1e-3, 1000)) {
            assert!(close(sqrt(x), x.sqrt(), 2e-7), "sqrt({x})");
        }
        assert_eq!(sqrt(0.0), 0.0);
        assert!(sqrt(-1.0).is_nan());
        assert!(close(sqrt(1e-40), 1e-40f32.sqrt(), 1e-5));
        assert!(close(sqrt(3e38), 3e38f32.sqrt(), 1e-6));
    }

    #[test]
    fn trig_matches_std() {
        for x in sweep(-100.0, 100.0, 40_000) {
            assert!((sin(x) - x.sin()).abs() < 2e-6, "sin({x})");
            assert!((cos(x) - x.cos()).abs() < 2e-6, "cos({x})");
        }
        for x in sweep(-1.4, 1.4, 1000) {
            assert!(close(tan(x), x.tan(), 1e-5), "tan({x})");
        }
    }

    #[test]
    fn exp_ln_pow_match_std() {
        for x in sweep(-80.0, 80.0, 20_000) {
            assert!(close(exp(x), x.exp(), 2e-6), "exp({x})");
        }
        for x in sweep(1e-6, 1e6, 20_000).chain(sweep(1e-3, 3.0, 5000)) {
            assert!(
                (ln(x) - x.ln()).abs() < 2e-6 * x.ln().abs().max(1.0),
                "ln({x})"
            );
        }
        for (x, y) in [
            (2.0f32, 10.0f32),
            (0.5, 0.85),
            (1.5, 3.0),
            (10.0, -2.0),
            (0.3, 2.2),
        ] {
            assert!(close(pow(x, y), x.powf(y), 1e-5), "pow({x},{y})");
        }
        assert!(close(pow(-2.0, 3.0), -8.0, 1e-5));
        assert!(pow(-2.0, 0.5).is_nan());
        assert!(ln(1e-40) < -90.0);
        assert_eq!(exp(-200.0), 0.0);
        assert_eq!(exp(200.0), f32::INFINITY);
    }

    #[test]
    fn atan2_matches_std() {
        for i in 0..2000 {
            let a = i as f32 * 0.0031415 * 2.0 - PI;
            for r in [0.01f32, 1.0, 250.0] {
                let (y, x) = (a.sin() * r, a.cos() * r);
                assert!((atan2(y, x) - y.atan2(x)).abs() < 2e-5, "atan2({y},{x})");
            }
        }
        assert_eq!(atan2(0.0, 0.0), 0.0);
    }

    #[test]
    fn rounding() {
        for x in sweep(-50.0, 50.0, 1001) {
            assert_eq!(floor(x), x.floor(), "floor({x})");
            assert_eq!(ceil(x), x.ceil(), "ceil({x})");
            assert_eq!(round(x), x.round(), "round({x})");
        }
        assert_eq!(fmod_floor(-1.0, 3.0), 2.0);
        assert_eq!(floor(1e9), 1e9);
    }

    #[test]
    fn easing_endpoints() {
        for f in [
            smooth,
            ease_out_cubic,
            ease_in_out_cubic,
            ease_out_quad,
            ease_in_quad,
            ease_out_back,
        ] {
            assert!(f(0.0).abs() < 1e-6);
            assert!((f(1.0) - 1.0).abs() < 1e-6);
            assert_eq!(f(-5.0), f(0.0));
            assert_eq!(f(5.0), f(1.0));
        }
        assert!(ease_out_back(0.6) > 1.0, "back overshoots");
        assert!((lerp_angle(3.0, -3.0, 1.0) - (3.0 + (TAU - 6.0))).abs() < 1e-5);
    }
}
