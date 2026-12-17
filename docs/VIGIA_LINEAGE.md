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

Adapted from `vigia/backends/api`, then redesigned by ADR 0001:

- the monolithic `Video` trait was replaced by two orthogonal contracts:
  `Shell` (window/framebuffer/headless: `kind`, `poll`, `size`, `title`,
  `set_fullscreen`, `window_handles`, `present_pixels`) and
  `RendererInstance` (`renderer`, `render`, `present`, `set_vsync`, `capture`);
- `Kind` became `ShellKind` (`Sdl3`, `Sdl2`, `Headless`, `Framebuffer`, `Win32`,
  `X11`, `Wayland`, `Android`, `Ps2`, `Ps3`, `Ps5`, `Switch`, `Xbox`) and
  `Renderer` was extended (`Gles`, `Null`, `Gs`, `Rsx`, `Gnm`, `Nvn`, ...);
- `WindowHandles` carries raw window/display handles (`raw-window-handle` 0.6)
  so GPU renderers never depend on a windowing crate;
- `Config`, `Audio`, `AudioFactory`, `MixFn` remain compatible with Vigia.

### Registry → `crates/phoenix-backends`

Adapted from `vigia/backends/registry`, now with **two independent catalogs**:

- shell features (`shell-headless`, `shell-fb`, `shell-sdl3`) and renderer
  features (`renderer-software`, `renderer-wgpu`) combined by convenience
  features `headless`, `fb`, `wgpu`;
- `shells()`, `renderers()`, `renderers_for(shell)`, `supports(shell,
  renderer)`, `default_renderer(shell)`, `catalog()` (`ShellEntry { shell,
  renderers }`);
- `open_shell(shell, cfg)`, `open_renderer(shell, renderer, &shell, cfg)`,
  `open_audio(shell, rate, mix)`;
- errors list compiled shells or compatible renderers when a pair is not
  available.

### Headless shell + software renderer → `backends/headless`, `renderers/software`

Adapted from `vigia/backends/headless`:

- `HeadlessShell` (`phoenix-shell-headless`) only provides the logical size,
  title, fullscreen flag, no-op polling/presentation and the headless audio
  factory; PNG capture moved out of the shell;
- `SoftwareRenderer` (`phoenix-renderer-software`) implements
  `Renderer::Software` (rasterizes with `gfx::soft::Target`, persistent Rayon
  pool by default) and `Renderer::Null` (discards the frame, zeroed capture)
  and returns `0xAARRGGBB` frames through `capture()`; it is a pure
  `RendererInstance` with no window dependency;
- PPM writing now lives in the demo/FFI users of `capture()`; headless tests
  cover shell reporting plus software/Null rendering.

### Framebuffer shell → `backends/fb`

Adapted from `vigia/backends/fb` and split from rendering: `FbShell`
(`phoenix-shell-fb`) maps `/dev/fb0` (still the only `unsafe` in the crate) and
implements `Shell::present_pixels` to scale CPU frames from the software
renderer into the framebuffer. `FbAudioFactory` stays silent as in Vigia.

### SDL3 shell + wgpu renderer → `backends/sdl3`, `renderers/wgpu`

Vigia shipped a wgpu backend with its own window. Phoenix splits it into two
new crates:

- `phoenix-shell-sdl3`: SDL3 0.23 (built from source through CMake) window,
  keyboard/mouse/wheel/text input, fullscreen, `WindowHandles` for GPU
  renderers, a CPU presenter (`present_pixels` blits scaled software frames
  into the window surface for `Sdl3 + Software`) and `Sdl3AudioFactory`
  (callback stream). Safe Rust only;
- `phoenix-renderer-wgpu`: current `wgpu 31` renderer implementing
  `RendererInstance`; creates its surface from `Shell::window_handles()` (one
  audited raw-handle `unsafe` block) and supports Linux `Vulkan`/`WgpuGl`,
  Windows `Dx12`/`Vulkan`/`WgpuGl`, macOS `Metal`/`WgpuGl`;
- `Host::set_renderer` rebuilds only the renderer instance on the existing
  shell/window; `Host::set_vsync` reconfigures the swapchain;
- `GpuRenderer` renders the core `Frame` with premultiplied vertex colors,
  textures (`Rgba8Premul`, `A8`, `Indexed8` converted to RGBA8 on upload),
  `Mix`/`Add`/`Sub` blends and scissor rectangles; the swapchain prefers a
  non-sRGB format so colors match the software renderer;
- `WgpuOffscreen` renders the same frames to a texture and reads back RGBA8,
  keeping GPU unit tests possible without a window;
- `Effect` shaders: the GLSL body is rewritten/wrapped for the Phoenix
  bindings and translated to WGSL with naga; pipelines are cached per effect
  and the 16 `u_p` parameters are uploaded per batch through a dynamic uniform
  offset. Covered by offscreen GPU tests (params, `uv`/`pos`, invalid GLSL).

## What is new in Phoenix

### `crates/phoenix-host` (new layer)

In Vigia every game wrote its own frame loop (repeating
`poll → update → DrawList → render → present`). Phoenix turns that into a
reusable layer:

- `Host<E>` owns the `Box<dyn RendererInstance>`, the `Box<dyn Shell>` (renderer
  declared first so it drops before the shell), the `input`/`previous`
  snapshots, the `Vec<u8>` arena reused every frame, the frame counter, elapsed
  time and an `Executor`;
- `Host::new` opens shell + renderer through the registry; `Host::with_shell`
  opens a compatible renderer for an injected shell; `Host::with_backends` and
  `Host::with_backends_and_executor` accept custom shell/renderer/executor pairs;
- `Host::step(app, dt)` is deterministic (tests, console loops) and
  `Host::run(app)` measures deltas with `Instant` and clamps frames to 0.25 s;
- `Host::shell()`/`shell_mut()`, `Host::renderer()`,
  `Host::supported_renderers()`, `Host::set_renderer(renderer)` and
  `Host::set_vsync(on)` compose and control the runtime;
- `App` has `update(&mut self, &FrameCtx)`,
  `draw(&mut self, &mut DrawList, &FrameCtx)` and
  `effects(&self) -> &[Effect]` (empty by default);
- `HostConfig` holds `shell: ShellKind`, optional renderer, window `Config`,
  arena size and `max_frames`; `FrameCtx` exposes `input`, `previous`, `delta_seconds`,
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
  `Host::with_backends_and_executor` for custom shell/renderer/executor triples.

### `crates/phoenix` (umbrella crate, new)

- a single library (`rlib`) for Rust applications and games: re-exports the core
  (`phoenix::color`, `geom`, `gfx`, `audio`, `ui`, ...), the host (`App`,
  `FrameCtx`, `Host`, `HostConfig`, `HostError`) and the `phoenix::backend` /
  `phoenix::backends` modules;
- `phoenix::prelude::*` gathers the essentials (`Color`, `rect`, `v2`,
  `DrawList`, `Input`, `Key`, `App`, `Host`, `ShellKind`, `Renderer`, `Shell`, ...);
- features mirror the core (`gfx`, `audio`, `math3d`, `scene3d`, `text`, `ui`,
  `light`, `parallel`) and forward host features (`headless`, `fb`);
  `default-features = false` yields a minimal app;
- `apps/demo` now depends **only** on `phoenix`, proving the umbrella is
  enough for a complete app.

### `crates/phoenix-debug` (ported from `vigia/debug`)

- F1 overlay drawn into the game's `DrawList`, so it works on software, wgpu
  and console renderers with no OS window or immediate-mode dependency;
- rows: shell, renderer, fullscreen, vsync, stats, close; up/down select,
  left/right change, Enter applies, Esc/F1 close;
- **new:** `with_renderers(&'static [Renderer])` lets the game pass the
  compiled renderer capabilities (`Host::supported_renderers()`), and the
  title/help reflect Phoenix; actions (`DevAction`) are applied by the host
  (`Host::set_renderer`, `Host::set_vsync`, `Shell::set_fullscreen`);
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
| `backends/wgpu` (old wgpu/offscreen) | superseded by `phoenix-shell-sdl3` + `phoenix-renderer-wgpu` (wgpu 31, `Effect` shaders via naga) |
| `debug` (F1 dev menu, `font8x8`) | Ported to `crates/phoenix-debug` (done) |
| `examples/frame.rs` and `examples/parallel.rs` | Phoenix `examples/` |
| `docs/DEV_MENU.md`, `docs/PARALLEL.md` | Phoenix docs |

Until those backends arrive, `phoenix-host` + `headless` + `fb` + `wgpu` +
`phoenix-ffi` already let you build and test applications on the ported core.
