# ADR 0003 — Explicit Native Kernels and Memory-Safe Islands

- **Status:** Accepted; first implementation landed (`phoenix-kernels`)
- **Date:** 2026-12-17

## Context

Phoenix must be three things at once:

1. **Extremely portable** — one code base for PC, Android, PS2, PS3 and modern
   consoles, with a `no_std`, allocator-explicit, libm-free core.
2. **Memory safe by default** — `unsafe_code` is denied workspace-wide and the
   compiler proves data-race freedom on every target.
3. **Fast where the hardware is specific** — hot loops need SIMD intrinsics,
   hand-written assembly, GPU/VU/SPE microcode (VU0/VU1 on PS2, SPE/SPU on
   PS3, VFPU on PSP, NEON/AVX on ARM/x86), and console-specific blobs built by
   the platform SDK toolchains.

Sprinkling `#[cfg(target_arch = ...)]`, inline `asm!`, or raw register writes
through portable renderers and math code would destroy all three properties.
The alternative — staying in portable scalar Rust only — leaves too much
performance on the table and makes console drivers mediocre.

## Decision

### 1. Native code lives in isolated kernel islands

Every optimized operation is a **kernel** with four mandatory parts:

| Part | Rule |
| --- | --- |
| **Safe public API** | No `unsafe` in public signatures; inputs and outputs are slices/values; out-of-bounds and empty inputs behave like the scalar reference. |
| **Scalar reference** | A portable implementation that is the specification on every target and the fallback when the native path is unavailable. |
| **Audited native body** | SIMD intrinsics, assembly or microcode wrapper in a small dedicated module, with a `// SAFETY:` comment on every `unsafe` block. |
| **Conformance tests** | Tests compare every backend against the scalar reference **bit for bit** (integers/exact ops) or per the documented tolerance (floating-point), across lengths and alignments. |

Kernel crates opt out of the workspace `unsafe_code = deny` explicitly in their
own `Cargo.toml` / crate root, keep `unsafe_op_in_unsafe_fn = "deny"` and
`clippy::undocumented_unsafe_blocks = "deny"`, and document their invariants in
`docs/SAFETY.md`. The rest of the workspace stays `forbid(unsafe_code)`.

### 2. Backends are explicit

A kernel exposes its backends as a plain enum and lets the caller choose:

```rust
pub enum FillBackend { Scalar, Sse2, Avx2, Neon }

pub fn fill_u32(dst: &mut [u32], value: u32); // best for this target/CPU
pub fn fill_u32_with(dst: &mut [u32], value: u32, backend: FillBackend) -> FillBackend;
pub fn best_fill_backend() -> FillBackend;
```

- On hosted x86_64 (`std` feature) `best_fill_backend` detects AVX2 at runtime.
- In `no_std` builds the choice is compile-time (`cfg(target_feature)`), with
  SSE2 as the x86_64 baseline and NEON on AArch64.
- On targets without a native kernel the scalar reference runs and the returned
  backend says exactly which one executed (`Scalar`).
- Console shells and benchmarks can force a backend explicitly; there is no
  hidden global dispatch or mutable function-pointer table.

### 3. Hosted SIMD first, console microcode behind the same contract

- **PC/Android:** `phoenix-kernels` (SIMD intrinsics via `core::arch`).
- **PS2:** VU0/VU1 microcode and EE MMI/asm live in a PS2 kernel crate/blob,
  built by the PS2 toolchain, wrapped by a safe Rust or C ABI function with the
  same scalar-vs-native tests. Microcode is a **versioned binary blob** loaded
  by an audited loader; it is never generated from untrusted input at build
  time and never inlined into portable crates.
- **PS3:** SPE (SPU) kernels, AltiVec/VMX and PPE assembly follow the same
  pattern, dispatched through the Cell `Executor` and C ABI.
- **PSP/others:** VFPU/assembly kernels follow the same pattern.

### 4. No inline assembly in portable crates

Portable crates (`phoenix-core`, `phoenix-host`, `phoenix`, `phoenix-backend`,
backends) never use `asm!` or target-specific intrinsics directly. They call a
kernel crate through safe functions. This keeps the core buildable for
`thumbv7em-none-eabi` (CI checks it, including with the `simd` feature where the
scalar fallback is selected).

### 5. Integration

- `phoenix-kernels` is the first kernel crate:
  `fill_u32` / `fill_u32_with` / `best_fill_backend` with `Scalar`, `Sse2`,
  `Avx2` and `Neon` backends and bit-exact tests.
- `phoenix-core` feature `simd` depends on `phoenix-kernels` and re-exports it
  as `phoenix_core::kernels`; `gfx::soft::Target::clear` uses
  `fill_u32` when the feature is on (and plain slice fill otherwise).
- The `phoenix` umbrella enables `simd` by default (`phoenix-kernels/std` for
  runtime detection) and keeps `default-features = false` builds minimal.
- Future kernels: premultiplied-alpha tile blending, audio mixing/resampling,
  hashing/checksums, texture swizzle/upload, math batch transforms.

## Consequences

**Positive**

- Portable code stays safe, auditable and target-agnostic.
- Each optimization is measurable, testable on the host, and falls back safely.
- Console microcode/asm gets a disciplined home instead of spreading `unsafe`
  through the core.
- CI can verify the freestanding scalar fallback on bare-metal ARM.

**Negative / cost**

- Every kernel needs a reference implementation and conformance tests — more
  code than a single `#[cfg]` block, on purpose.
- Benchmarking and hardware validation are required to prove each native path
  is actually faster and correct (especially on PS2/PS3).
- Kernel crates are the only places where `unsafe` is allowed, so they need
  careful review and documentation.

## Follow-ups

- Add premultiplied-alpha blending and audio mix kernels with scalar + SIMD
  backends and benchmarks.
- Add `crates/phoenix-kernels-ps2` skeleton for VU/EE asm blobs (built only
  when the PS2 toolchain is present) sharing the same safe API and tests.
- Document PS2 GS driver architecture in
  [`docs/PS2_GS_DRIVER.md`](../PS2_GS_DRIVER.md).
