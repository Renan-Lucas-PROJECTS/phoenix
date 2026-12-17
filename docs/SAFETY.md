# Safety

Vigia's safety rules still apply in Phoenix; the difference is that the audited
exceptions are now explicit per crate.

## Rules

- `unsafe_code` is **denied** across the workspace. The only exceptions are:
  - `phoenix-core::alloc` (explicit allocators) and `phoenix-core::mem`
    (`FixedVec`/`FixedStr` using `MaybeUninit` so large arrays are not zeroed
    on memory-constrained targets);
  - `phoenix-shell-fb` (`/dev/fb0` ioctls/mmap, local crate `allow`);
  - `phoenix-kernels` (audited native SIMD kernels; each has a safe public
    API, a scalar reference and bit-exact conformance tests);
  - `phoenix-renderer-wgpu` (one audited raw-window-handle surface creation
    block for SDL3 windows; the rest of the crate is safe Rust);
  - `phoenix-ffi` (C boundary: pointers, callbacks and the `DrawList` cast).
- `unsafe_op_in_unsafe_fn` is **denied** everywhere: inside an `unsafe fn`,
  every dangerous operation needs its own `unsafe` block with a `// SAFETY:`
  comment. `clippy::undocumented_unsafe_blocks` is **denied** in the new crates
  (`phoenix-host`, `phoenix-ffi`, ...).
- No global allocator, no `static mut`, no locks in the core, no hidden
  recursion on frame paths.
- The `parallel` layer has no `unsafe`: `std::thread::scope`, `chunks_mut` and
  `Send`/`Sync` let the compiler prove the absence of data races.

## `alloc` invariants

- `raw_alloc` returns an aligned, exclusive block that the caller must not use
  after `raw_free`.
- An `ArrayList` only grows with the same allocator that created it (checked in
  `ensure_unused`); the handle is compared by identity.
- `FixedBufferAllocator` is a bump arena: `raw_free` only rewinds the top when
  the block is the last one; `mark`/`rewind` require everything after the mark
  to be dropped.
- `alloc_slice` returns `&mut [T]` derived from the allocator block, not from
  `&self`; the `Allocator` contract forbids two live slices over the same block.
- `raw_resize` returns `Option<NonNull<u8>>`: on success the returned pointer
  is derived from the allocator's backing block and is valid for `new_size`
  bytes (provenance covers the grown range), never a bare copy of the old
  pointer limited to the old slice. `ArrayList` relies on this when growing in
  place; the invariant is verified by Miri (`Stacked Borrows`).

## `mem::FixedVec` invariants

- Only the first `len` slots are initialized; `as_slice`/`as_mut_slice` create
  slices over exactly those.
- `push` writes before incrementing `len`; `pop`/`remove` read before
  decrementing.
- There is no `Drop` for `T` (the container is `Copy + Default`);
  `MaybeUninit` avoids the memset, it does not skip drops.

## C ABI invariants (`phoenix-ffi`)

- `PhxHost` is opaque and created/destroyed by `phx_host_create`/
  `phx_host_destroy`; `phx_host_destroy(NULL)` is a no-op.
- `phx_host_*` catch panics with `catch_unwind` so unwinding never crosses the
  C boundary; they return `PHX_ERR_PANIC` (or `NULL`/`0` for queries).
- `PhxDrawList*` is valid only during the `draw` callback. `draw_list_mut`
  recovers `&mut DrawList` from the erased pointer; its lifetime is bound to the
  exported call, which never stores the reference.
- `app_name` and `path` must be NUL-terminated C strings when non-null; invalid
  UTF-8 falls back to the default name or returns `PHX_ERR_INVALID_ARGUMENT`
  (path).
- Negative, NaN or infinite `delta_seconds` is rejected with
  `PHX_ERR_INVALID_ARGUMENT`.

## Native kernel invariants (`phoenix-kernels`)

- Every kernel exposes a safe public function; callers never write `unsafe` or
  pick raw pointer paths.
- A scalar reference implementation defines the expected result and is used
  whenever a requested native backend is unavailable (the returned
  `FillBackend` reports what actually ran).
- Native bodies are tiny modules with `// SAFETY:` on each block. x86_64 SSE2
  is baseline, AVX2 is only entered after runtime detection (`std` feature) or
  compile-time `target_feature`, AArch64 NEON is mandatory.
- SIMD kernels use unaligned stores for 4/8 `u32` lanes and scalar tails; the
  loops bound every write to `i < dst.len()`, which the bit-exact tests check
  across lengths 0..=70 and offsets 0..4 for every backend.
- Console assembly/microcode follows the same contract: validated blobs,
  safe wrapper, scalar-vs-native conformance scenes, and the same audited
  island lints; inline `asm!` is forbidden in portable crates.

## wgpu renderer invariants (`phoenix-renderer-wgpu`)

- Shells expose raw window handles (`Shell::window_handles()`) instead of
  windowing types, so the wgpu renderer stays independent of SDL. The renderer
  copies those handles into a single `unsafe` block (`create_surface`) and
  hands them to `Instance::create_surface_unsafe`.
- Lifetime contract: `Host` declares the renderer field before the shell, so
  the renderer (and its native surface) is dropped before the window; custom
  hosts using `with_backends_and_executor` must keep the same order. The SDL3
  shell itself uses only the safe `sdl3` crate API.
- `Host::set_renderer` creates the replacement renderer while the shell is
  alive and replaces the old instance; every other operation (device/queue
  creation, pipelines, buffers, textures, offscreen readback) uses wgpu's safe
  API. The crate has no other `unsafe` blocks, and all arguments (textures,
  effect ids) are validated before recording commands.

## `fb` shell invariants

- `FbVar`/`FbFix`/`FbBitfield` are `#[repr(C)]` and size-checked on 32/64-bit
  targets by a test.
- `mmap`/`munmap` are paired in `open`/`Drop`; ioctl/mmap failures return
  `Err(String)` before any write.

## Verification

```sh
cargo xtask ci          # fmt-check, lint, tests, core matrix, freestanding, C smoke
cargo xtask check       # fmt-check, lint, tests, core matrix
cargo xtask ffi-smoke   # C ABI compile + run
cargo xtask freestanding
```

These are the exact tasks CI runs (`.github/workflows/ci.yml`), plus Miri on the
featureless core:

```sh
cargo +nightly miri test -p phoenix-core --no-default-features
```
