//! Phoenix native kernels: audited target-specific code behind safe Rust
//! signatures.
//!
//! Portable code never calls assembly, microcode or SIMD intrinsics directly.
//! Hot operations live here with:
//!
//! * a **safe** public function (no `unsafe` in the signature);
//! * a **scalar reference** implementation used as the specification on every
//!   target and as the fallback for consoles without the native path;
//! * an **audited native implementation** (SIMD intrinsics today; assembly or
//!   console microcode later) in a small module with `// SAFETY:` comments;
//! * **bit-exact tests** comparing every backend with the scalar reference.
//!
//! Backends are explicit ([`FillBackend`]): the caller can ask for the best
//! kernel for the target at runtime, or force a specific one for tests,
//! benchmarking and console shells. On console targets the shell or a dedicated
//! kernel crate provides the VU/SPE/asm blob behind the same safe signature.
//!
//! The crate is `no_std` (simd intrinsics live in `core::arch`); the optional
//! `std` feature only enables runtime CPU feature detection on x86_64.
#![cfg_attr(not(any(test, feature = "std")), no_std)]
#![deny(unsafe_op_in_unsafe_fn)]
// Audited native islands only: this crate is the single exception to the
// workspace `unsafe_code = deny`, and every block states its invariant.
#![allow(unsafe_code)]

use core::fmt;

/// A kernel backend for [`fill_u32`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FillBackend {
    /// Portable scalar reference (always available, also the console fallback).
    Scalar,
    /// x86_64 SSE2 (16-byte stores, baseline on x86_64).
    Sse2,
    /// x86_64 AVX2 (32-byte stores, selected at runtime when available).
    Avx2,
    /// AArch64 NEON (16-byte stores, mandatory on AArch64).
    Neon,
}

impl FillBackend {
    /// Stable identifier for diagnostics, CLI flags and dev overlays.
    pub const fn id(self) -> &'static str {
        match self {
            FillBackend::Scalar => "scalar",
            FillBackend::Sse2 => "sse2",
            FillBackend::Avx2 => "avx2",
            FillBackend::Neon => "neon",
        }
    }
}

impl fmt::Display for FillBackend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

/// Fills `dst` with `value` using the best kernel available on this target.
///
/// Equivalent to `dst.fill(value)`, but dispatches to the widest kernel that
/// is safe to run on the current CPU (compile-time or runtime selected).
pub fn fill_u32(dst: &mut [u32], value: u32) {
    let _ = fill_u32_with(dst, value, best_fill_backend());
}

/// Fills `dst` with `value` using an explicit `backend`.
///
/// Returns the backend that actually ran. If `backend` is not available on
/// this target/CPU, the scalar reference runs instead and `Scalar` is
/// returned, so callers never need `unsafe` to probe capabilities.
pub fn fill_u32_with(dst: &mut [u32], value: u32, backend: FillBackend) -> FillBackend {
    match backend {
        FillBackend::Scalar => {
            fill_scalar(dst, value);
            FillBackend::Scalar
        }
        FillBackend::Sse2 => fill_sse2_selected(dst, value),
        FillBackend::Avx2 => fill_avx2_selected(dst, value),
        FillBackend::Neon => fill_neon_selected(dst, value),
    }
}

/// Best fill backend for the current target and CPU.
#[cfg(target_arch = "x86_64")]
pub fn best_fill_backend() -> FillBackend {
    #[cfg(feature = "std")]
    {
        if std::arch::is_x86_feature_detected!("avx2") {
            return FillBackend::Avx2;
        }
    }
    #[cfg(not(feature = "std"))]
    if cfg!(target_feature = "avx2") {
        return FillBackend::Avx2;
    }
    FillBackend::Sse2
}

/// Best fill backend for the current target and CPU (AArch64 always has NEON).
#[cfg(target_arch = "aarch64")]
pub fn best_fill_backend() -> FillBackend {
    FillBackend::Neon
}

/// Best fill backend for targets without a native kernel (scalar reference).
#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
pub fn best_fill_backend() -> FillBackend {
    FillBackend::Scalar
}

fn fill_scalar(dst: &mut [u32], value: u32) {
    for slot in dst {
        *slot = value;
    }
}

#[cfg(target_arch = "x86_64")]
fn fill_sse2_selected(dst: &mut [u32], value: u32) -> FillBackend {
    // SAFETY: SSE2 is guaranteed by the x86_64 baseline ISA.
    unsafe { simd::fill_sse2(dst, value) };
    FillBackend::Sse2
}

#[cfg(not(target_arch = "x86_64"))]
fn fill_sse2_selected(dst: &mut [u32], value: u32) -> FillBackend {
    fill_scalar(dst, value);
    FillBackend::Scalar
}

#[cfg(target_arch = "x86_64")]
fn fill_avx2_selected(dst: &mut [u32], value: u32) -> FillBackend {
    #[cfg(feature = "std")]
    let available = std::arch::is_x86_feature_detected!("avx2");
    #[cfg(not(feature = "std"))]
    let available = cfg!(target_feature = "avx2");
    if available {
        // SAFETY: AVX2 availability was checked above (runtime or compile time).
        unsafe { simd::fill_avx2(dst, value) };
        FillBackend::Avx2
    } else {
        fill_scalar(dst, value);
        FillBackend::Scalar
    }
}

#[cfg(not(target_arch = "x86_64"))]
fn fill_avx2_selected(dst: &mut [u32], value: u32) -> FillBackend {
    fill_scalar(dst, value);
    FillBackend::Scalar
}

#[cfg(target_arch = "aarch64")]
fn fill_neon_selected(dst: &mut [u32], value: u32) -> FillBackend {
    // SAFETY: NEON is mandatory in the AArch64 architecture.
    unsafe { simd::fill_neon(dst, value) };
    FillBackend::Neon
}

#[cfg(not(target_arch = "aarch64"))]
fn fill_neon_selected(dst: &mut [u32], value: u32) -> FillBackend {
    fill_scalar(dst, value);
    FillBackend::Scalar
}

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
mod simd {
    /// x86_64 SSE2 fill: 4 `u32` lanes per store, unaligned stores, scalar tail.
    #[cfg(target_arch = "x86_64")]
    pub(super) unsafe fn fill_sse2(dst: &mut [u32], value: u32) {
        use core::arch::x86_64::*;
        let len = dst.len();
        let ptr = dst.as_mut_ptr();
        // SAFETY: the caller guarantees SSE2 support; the loops only write
        // `i < len`, and `storeu` imposes no alignment requirement.
        unsafe {
            let v = _mm_set1_epi32(value as i32);
            let mut i = 0;
            while i + 4 <= len {
                _mm_storeu_si128(ptr.add(i).cast::<__m128i>(), v);
                i += 4;
            }
            while i < len {
                *ptr.add(i) = value;
                i += 1;
            }
        }
    }

    /// x86_64 AVX2 fill: 8 `u32` lanes per store, unaligned stores, scalar tail.
    #[cfg(target_arch = "x86_64")]
    pub(super) unsafe fn fill_avx2(dst: &mut [u32], value: u32) {
        use core::arch::x86_64::*;
        let len = dst.len();
        let ptr = dst.as_mut_ptr();
        // SAFETY: the caller checked AVX2 support; the loops only write
        // `i < len`, and `storeu` imposes no alignment requirement.
        unsafe {
            let v = _mm256_set1_epi32(value as i32);
            let mut i = 0;
            while i + 8 <= len {
                _mm256_storeu_si256(ptr.add(i).cast::<__m256i>(), v);
                i += 8;
            }
            while i < len {
                *ptr.add(i) = value;
                i += 1;
            }
        }
    }

    /// AArch64 NEON fill: 4 `u32` lanes per store, scalar tail.
    #[cfg(target_arch = "aarch64")]
    pub(super) unsafe fn fill_neon(dst: &mut [u32], value: u32) {
        use core::arch::aarch64::*;
        let len = dst.len();
        let ptr = dst.as_mut_ptr();
        // SAFETY: NEON is mandatory on AArch64; the loops only write
        // `i < len`, and `vst1q_u32` accepts unaligned pointers.
        unsafe {
            let v = vdupq_n_u32(value);
            let mut i = 0;
            while i + 4 <= len {
                vst1q_u32(ptr.add(i), v);
                i += 4;
            }
            while i < len {
                *ptr.add(i) = value;
                i += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BACKENDS: [FillBackend; 4] = [
        FillBackend::Scalar,
        FillBackend::Sse2,
        FillBackend::Avx2,
        FillBackend::Neon,
    ];

    fn check_backend(backend: FillBackend) {
        const VALUE: u32 = 0x1234_5678;
        for len in 0..=70 {
            for offset in 0..4 {
                let mut buffer = vec![0xdead_beef; len + offset + 5];
                let used = fill_u32_with(&mut buffer[offset..offset + len], VALUE, backend);
                assert_eq!(used, backend_or_scalar(used, backend));
                assert!(buffer[..offset].iter().all(|&v| v == 0xdead_beef));
                assert!(buffer[offset..offset + len].iter().all(|&v| v == VALUE));
                assert!(buffer[offset + len..].iter().all(|&v| v == 0xdead_beef));
            }
        }
    }

    fn backend_or_scalar(actual: FillBackend, requested: FillBackend) -> FillBackend {
        if actual == requested {
            requested
        } else {
            FillBackend::Scalar
        }
    }

    #[test]
    fn every_backend_matches_the_scalar_reference() {
        for backend in BACKENDS {
            check_backend(backend);
        }
    }

    #[test]
    fn best_backend_matches_scalar() {
        let mut expected = vec![0u32; 37];
        fill_u32_with(&mut expected, 0xfeed_face, FillBackend::Scalar);

        let mut actual = vec![0u32; 37];
        fill_u32(&mut actual, 0xfeed_face);
        assert_eq!(actual, expected);
        assert!(!best_fill_backend().id().is_empty());
    }

    #[test]
    fn unavailable_backends_fall_back_to_scalar() {
        #[cfg(not(target_arch = "aarch64"))]
        assert_eq!(
            fill_u32_with(&mut [0u32; 8], 1, FillBackend::Neon),
            FillBackend::Scalar
        );
        #[cfg(not(target_arch = "x86_64"))]
        assert_eq!(
            fill_u32_with(&mut [0u32; 8], 1, FillBackend::Sse2),
            FillBackend::Scalar
        );
        #[cfg(not(target_arch = "x86_64"))]
        assert_eq!(
            fill_u32_with(&mut [0u32; 8], 1, FillBackend::Avx2),
            FillBackend::Scalar
        );
    }

    #[test]
    fn backend_ids_are_stable() {
        assert_eq!(FillBackend::Scalar.id(), "scalar");
        assert_eq!(FillBackend::Sse2.id(), "sse2");
        assert_eq!(FillBackend::Avx2.id(), "avx2");
        assert_eq!(FillBackend::Neon.id(), "neon");
        assert_eq!(FillBackend::Avx2.to_string(), "avx2");
    }
}
