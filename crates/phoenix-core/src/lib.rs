//! Phoenix Core: a freestanding engine core, derived from Vigia.
//!
//! * `no_std`, no global allocator: memory comes from explicit, Zig-style
//!   allocators passed as parameters ([`alloc`]).
//! * `unsafe` is denied everywhere except the audited cores of [`alloc`] and
//!   the inline storage in [`mem`].
//! * No libm: [`math`] is plain `f32` arithmetic, identical on every target.
//! * No threads, no globals with mutable state, no recursion.
//!
//! A platform (PC, Android, console...) owns the window, the audio device and
//! the memory; each frame it hands the game an [`input::Input`] and an
//! allocator, gets back a [`gfx::DrawList`] for its renderer (GPU or
//! [`gfx::soft`]), and pulls audio from an [`audio::Mixer`].
//!
//! This crate is the portable heart of Phoenix Engine and carries over the
//! contracts proven in Vigia (see `docs/VIGIA_LINEAGE.md`). Host-side layers
//! (`phoenix-backend`, `phoenix-backends`, `phoenix-host`, `phoenix-ffi`) live
//! in separate crates so the core stays `no_std` and allocation-free.
#![cfg_attr(not(any(test, feature = "std")), no_std)]
#![deny(unsafe_op_in_unsafe_fn)]

// Always available: the freestanding core.
pub mod alloc;
pub mod color;
pub mod geom;
pub mod input;
pub mod jobs;
pub mod math;
pub mod mem;

// Opt-in layers (default: all). A game only pays for what it imports.
#[cfg(feature = "audio")]
pub mod audio;
#[cfg(feature = "gfx")]
pub mod gfx;
#[cfg(feature = "light")]
pub mod light;
#[cfg(feature = "math3d")]
pub mod math3d;
#[cfg(feature = "parallel")]
pub mod parallel;
#[cfg(feature = "scene3d")]
pub mod scene3d;
#[cfg(feature = "text")]
pub mod text;
#[cfg(feature = "ui")]
pub mod ui;

/// Audited native kernels (SIMD/asm islands with safe signatures), re-exported
/// when the `simd` feature is enabled.
#[cfg(feature = "simd")]
pub use phoenix_kernels as kernels;
