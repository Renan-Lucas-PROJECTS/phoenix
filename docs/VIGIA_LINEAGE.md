# Lineage: Vigia → Phoenix

Phoenix Engine is born from the **Vigia** engine (the `Projetos/vigia`
repository on the external drive, which is also the source of the
GPL-3.0-or-later license this project inherits). This document records what was
brought over, what was adapted and what is new, so migrating games and apps
(OpenShooter, FNF, Renchess, ...) stays predictable.

## Brought over from Vigia

### Core → `crates/phoenix-core`

Copied from `vigia/src/` with minimal changes (crate name in doctests, docs,
and one stale reference to an external baker removed):

| Module | Role | State |
| --- | --- | --- |
| `alloc.rs` | `Allocator`, `FixedBufferAllocator`, `FailingAllocator`, `CountingAllocator`, `ArrayList` | Ported |
| `mem.rs` | `FixedVec`, `FixedStr` (inline, allocator-free) | Ported |
| `math.rs` | `f32` without libm (sin/cos/exp/pow/sqrt, easing, ...) | Ported |
| `geom.rs` | `Vec2`, `Rect`, `Xform` | Ported |
| `math3d.rs` | `Vec3`, `Mat3`, `Mat4`, `Transform3`, `Aabb` | Ported |
| `color.rs` | `Color`, `Premul` | Ported |
| `input.rs` | `Input`, `Key`, `pad`, `Stamp`, `Play` | Ported |
| `audio.rs` | `Mixer`, `Sound`, `VoiceId` | Ported |
| `gfx/{mod,draw,soft}.rs` | `DrawList`, `Frame`, `VideoDriver`, `Texture`, `Effect`, software renderer | Ported |
| `scene3d.rs` | Maps, meshes, 3D camera | Ported |
| `text.rs` | Font atlas and layout | Ported |
| `ui/{mod,widgets}.rs` | Immediate-mode widgets | Ported |
| `light.rs` | Lights and tonemapping | Ported |
| `parallel.rs` | Jobs and parallel bands (`std::thread::scope`) | Ported |
| `tests/bench_raster.rs` | Rasterization benchmark | Ported |

The Vigia `Cargo.toml` features were preserved (`gfx`, `audio`, `math3d`,
`scene3d`, `text`, `ui`, `light`, `std`, `parallel`), and the core remains
`no_std`, allocation-free, libm-free, with `unsafe` confined to `alloc`/`mem`.

One safety fix relative to Vigia's copy: `Allocator::raw_resize` now returns
`Option<NonNull<u8>>` (the resized pointer derived from the allocator's backing
buffer) instead of `bool`. Growing an `ArrayList` in place used to write past
the old slice through a pointer whose provenance only covered the old length —
undefined behavior caught by Miri. With the new contract `ArrayList` growth is
provenance-sound and `cargo +nightly miri test -p phoenix-core
--no-default-features` passes.

### Backend contract → `crates/phoenix-backend`

Adapted from `vigia/backends/api`:

- re-exports `phoenix_core` instead of `vigia`;
- `publish`/author/license come from the workspace;
- `Kind` and `Renderer` were **extended** with the targets Phoenix wants to
  support: `Kind::{Android, Ps5, Switch, Xbox}` and
  `Renderer::{Gles, Gnm, Nvn, Null}`. `Kind::ALL` and `FromStr` already know
  them; the registry answers `not compiled in` until the backend exists;
- `Video` gained **additive default methods** (`renderer()`,
  `supported_renderers()`, `set_renderer()`), so backends ported from Vigia keep
  compiling unchanged and gain multi-renderer support when they override them;
- the rest of the contract (`Config`, `Video`, `Audio`, `AudioFactory`, `MixFn`)
  is identical to Vigia.

### Registry → `crates/phoenix-backends`

Adapted from `vigia/backends/registry`:

- features `headless` (default), `fb` (Linux) and `wgpu` (PC, SDL3 + wgpu 31);
  `sdl3` and `sdl2` arrive when those backends are ported;
- `available()`, `is_available()`, `open_video()`, `open_video_with()`,
  `open_audio()` with the same conceptual signatures;
- **new:** `renderers(kind)`, `supports_renderer(kind, renderer)` and
  `catalog()` report which renderers each compiled backend really supports;
  `open_video_with` forwards the renderer to the backend (with a clear error
  when unsupported);
- error messages now list the compiled backends.

### Headless backend → `backends/headless`

Adapted from `vigia/backends/headless`:

- imports renamed to `phoenix_core`/`phoenix_backend`;
- the `png` dependency was removed; `HeadlessVideo::write_ppm` (P6, zero
  external dependencies) replaced it. PNG can return later as an optional
  feature;
- **new:** two renderers in one backend — `Renderer::Software` (rasterizes with
  `gfx::soft::Target`) and `Renderer::Null` (discards the frame, zeroed
  capture) — with `HeadlessVideo::open_with(config, renderer)` and runtime
  switching via `Video::set_renderer`. This is the reference 1:N backend;
- the `renders_to_memory` test was kept, with new tests for PPM and renderer
  switching.

### Framebuffer backend → `backends/fb`

Adapted from `vigia/backends/fb`: only imports were renamed. It still uses
`libc` and local `unsafe` for `/dev/fb0` ioctls/mmap, as in Vigia.

### wgpu backend → `backends/wgpu` (new implementation)

Vigia shipped a wgpu backend; Phoenix writes a new crate,
`phoenix-backend-wgpu`, around current `wgpu 31` and SDL3:

- SDL3 (`sdl3` 0.23, built from source through CMake for portability) owns the
  window, input polling (keyboard, mouse, wheel, text, close), fullscreen and
  `vsync` preference; wgpu owns rendering;
- renderers per OS: Linux/other `Vulkan`, `WgpuGl`; Windows `Dx12`, `Vulkan`,
  `WgpuGl`; macOS `Metal`, `WgpuGl`. `set_renderer` rebuilds only the
  device/surface on the existing window;
- `GpuRenderer` renders the core `Frame` with premultiplied vertex colors,
  textures (`Rgba8Premul`, `A8`, `Indexed8` converted to RGBA8 on upload),
  `Mix`/`Add`/`Sub` blends and scissor rectangles; the swapchain prefers a
  non-sRGB format so colors match the software renderer;
- `WgpuOffscreen` renders the same frames to a texture and reads back RGBA8,
  giving CI-friendly unit tests of shapes, blending and textures without a
  window;
- SDL3 audio (`SdlAudioFactory`) provides the callback stream for
  `phoenix_backends::open_audio(Kind::Wgpu, ...)`; runtime vsync toggling is
  supported through `Video::set_vsync`;
- `Effect` shaders are not implemented yet and return explicit errors;
- one tiny audited `unsafe` block creates the surface from SDL3 raw window
  handles; field declaration order guarantees the surface drops before the
  window. The rest of the crate is safe Rust (`unsafe_code` allowed locally).

## What is new in Phoenix

### `crates/phoenix-host` (new layer)

In Vigia every game wrote its own frame loop (repeating
`poll → update → DrawList → render → present`). Phoenix turns that into a
reusable layer:

- `Host` owns the `Box<dyn Video>`, the `input`/`previous` snapshots, the
  `Vec<u8>` arena reused every frame, the frame counter and elapsed time;
- `Host::new` opens the backend through the registry; `Host::with_video`
  accepts an already-built `Video` (Android/console/tests);
- `Host::step(app, dt)` is deterministic (tests, console loops) and
  `Host::run(app)` measures deltas with `Instant` and clamps frames to 0.25 s;
- `Host::renderer()`, `Host::supported_renderers()` and
  `Host::set_renderer(renderer)` expose and switch renderers at runtime;
- `App` has `update(&mut self, &FrameCtx)`,
  `draw(&mut self, &mut DrawList, &FrameCtx)` and
  `effects(&self) -> &[Effect]` (empty by default);
- `HostConfig` holds backend, renderer, window `Config`, arena size and
  `max_frames`; `FrameCtx` exposes `input`, `previous`, `delta_seconds`,
  `elapsed_seconds` and `frame`.

### Native kernels (new)

Vigia keeps `unsafe` only in `alloc`/`mem` and has no native code layer.
Phoenix adds `phoenix-kernels` and the `simd` core feature:

- safe public API + scalar reference + audited native body + bit-exact tests
  for every kernel (ADR 0003);
- `fill_u32` / `fill_u32_with` / `best_fill_backend` with `Scalar`, `Sse2`,
  `Avx2` and `Neon` backends; runtime AVX2 detection on hosted x86_64, compile
  time selection in `no_std`, scalar fallback elsewhere;
- `soft::Target::clear` uses the kernel when `simd` is enabled; the freestanding
  ARM check also verifies `--features "gfx simd"` builds with the scalar path;
- `docs/PS2_GS_DRIVER.md` specifies the first console driver built on the same
  model: safe GS packet encoder/decoder, explicit 4 MiB VRAM allocator,
  double-buffered DMA chains, VU1 microcode blob and benchmarks against
  GSkit-style drivers.

### Portable execution model (new)

Vigia's `parallel` module spawns scoped `std` threads per call. Phoenix keeps
that module and its API for compatibility, and adds a portable layer on top:

- `phoenix-core::jobs` (always compiled, `no_std`, allocator-free):
  `Executor` trait with deterministic `for_each_chunk(data, chunk_size, f)`,
  `SerialExecutor`, and `rows_per_band()`;
- `parallel::ThreadExecutor` (feature `parallel`, `std`): implements
  `Executor` on a persistent Rayon pool, so PC/Android hosts reuse worker
  threads across frames instead of scoping threads every call;
- `soft::Target::render_with(&dl, effects, &executor)` (always compiled):
  renders row-aligned bands through any executor; console shells can supply
  a Cell (PPE + SPE) or PS2 (serial + VU/DMA) implementation without touching
  app or renderer code;
- `Host<E: Executor = DefaultExecutor>` owns the executor (`ThreadExecutor`
  with `parallel`, `SerialExecutor` otherwise) and exposes
  `Host::with_video_and_executor` for custom shell executors.

### `crates/phoenix` (umbrella crate, new)

- a single library (`rlib`) for Rust applications and games: re-exports the core
  (`phoenix::color`, `geom`, `gfx`, `audio`, `ui`, ...), the host (`App`,
  `FrameCtx`, `Host`, `HostConfig`, `HostError`) and the `phoenix::backend` /
  `phoenix::backends` modules;
- `phoenix::prelude::*` gathers the essentials (`Color`, `rect`, `v2`,
  `DrawList`, `Input`, `Key`, `App`, `Host`, `Kind`, `Renderer`, `Video`, ...);
- features mirror the core (`gfx`, `audio`, `math3d`, `scene3d`, `text`, `ui`,
  `light`, `parallel`) and forward host features (`headless`, `fb`);
  `default-features = false` yields a minimal app;
- `apps/demo` now depends **only** on `phoenix`, proving the umbrella is
  enough for a complete app.

### `crates/phoenix-debug` (ported from `vigia/debug`)

- F1 overlay drawn into the game's `DrawList`, so it works on software, wgpu
  and console renderers with no OS window or immediate-mode dependency;
- rows: backend, renderer, fullscreen, vsync, stats, close; up/down select,
  left/right change, Enter applies, Esc/F1 close;
- **new:** `with_renderers(&'static [Renderer])` lets the game pass the
  compiled renderer capabilities (`Host::supported_renderers()`), and the
  title/help reflect Phoenix; actions (`DevAction`) are applied by the host
  (`Host::set_renderer`, `Host::set_vsync`, `Video::set_fullscreen`);
- exposed through the `phoenix` umbrella behind the default `debug` feature
  (`phoenix::debug`), and wired into the Phoenix-hosted FNF game.

### `crates/phoenix-ffi` (new layer)

- crate with `crate-type = ["cdylib", "staticlib", "rlib"]` and
  `[lib] name = "phoenix_ffi"`, producing
  `libphoenix_ffi.so`/`.a`/`.dylib`/`phoenix_ffi.dll` (the name `phoenix` is
  reserved for the Rust umbrella crate);
- minimal versioned C API: `phx_version`, host create/run/step/destroy,
  frame/running queries, PPM capture and drawing (`phx_draw_rect`,
  `phx_draw_line`);
- C callbacks for `update` and `draw` with `PhxFrameInfo` and an opaque
  `PhxDrawList`;
- hand-written `include/phoenix.h` (C and C++ friendly), optional
  `cbindgen.toml`, and `examples/c/smoke.c` as a real link-and-run test;
- every symbol catches panics and validates arguments; the crate's only
  `unsafe` is the C boundary.

### Workspace, tooling and documentation

- workspace with `crates/*`, `backends/*`, `apps/*` and `xtask`;
- Cargo-native automation: `cargo xtask <task>` (no Makefile), with helper
  aliases in `.cargo/config.toml` and a pinned `rust-toolchain.toml`
  (components plus the `thumbv7em-none-eabi` target);
- `xtask` tasks: `fmt`, `fmt-check`, `lint`, `test`, `core`, `freestanding`,
  `ffi-smoke`, `demo`, `demo-fb`, `demo-wgpu`, `build`, `check`, `ci`;
- documentation adds `docs/TARGETS.md` (PC/Android/PS2/PS3/PS5/Switch/Xbox
  constraints and portability rules) and ADRs under `docs/adr/` (0001 shell ×
  renderer separation, 0002 portable execution model);
- CI runs the same tasks: formatting, clippy `-D warnings`, all workspace tests,
  the core feature matrix, umbrella feature checks, `cargo check` of the core on
  `thumbv7em-none-eabi` (proof it remains freestanding), and the C ABI smoke
  test, plus Miri on the featureless core;
- `apps/demo`: reference app that depends only on `phoenix`, runs 3 headless
  frames, prints the backend/renderer catalog, and writes `target/demo.ppm`
  (another compiled backend can be selected via argument).

## Not ported yet (roadmap)

| Vigia item | Phoenix destination |
| --- | --- |
| `platform/pc` (SDL3 + OpenGL/software + audio + screenshot) | `backends/sdl3` |
| `backends/sdl2` | `backends/sdl2` |
| `backends/wgpu` (old wgpu/offscreen) | superseded by `phoenix-backend-wgpu` (wgpu 31 + SDL3); effects/audio still pending |
| `debug` (F1 dev menu, `font8x8`) | Ported to `crates/phoenix-debug` (done) |
| `examples/frame.rs` and `examples/parallel.rs` | Phoenix `examples/` |
| `docs/DEV_MENU.md`, `docs/PARALLEL.md` | Phoenix docs |

Until those backends arrive, `phoenix-host` + `headless` + `fb` + `wgpu` +
`phoenix-ffi` already let you build and test applications on the ported core.
