# Roadmap

## Phase 0 — Foundation on top of Vigia (done)

- [x] Freestanding core ported from Vigia (`alloc`, `mem`, `math`, `geom`,
      `math3d`, `color`, `input`, `audio`, `gfx` + software renderer,
      `scene3d`, `text`, `ui`, `light`, `parallel`)
- [x] Host contract (`phoenix-backend`) with per-backend renderers, runtime
      switching and a catalog extended for Android/PS5/Switch/Xbox
- [x] Feature-gated registry (`phoenix-backends`) with `headless` and `fb`,
      plus `catalog()`, `renderers(kind)` and `supports_renderer(kind, renderer)`
- [x] Headless backend (memory + PPM) and Linux framebuffer backend ported
- [x] Multi-renderer backend (headless: `Software` + `Null`) and runtime
      renderer switching (`Video::set_renderer`, `Host::set_renderer`)
- [x] `phoenix-host`: `Host`, `HostConfig`, `App`, `FrameCtx`, per-frame arena
- [x] Portable execution model: `jobs::Executor`, `SerialExecutor`,
      `parallel::ThreadExecutor` (persistent Rayon pool), `Host<E>` executor
      injection, `soft::Target::render_with` deterministic bands
- [x] ADRs 0001 (shell/renderer separation), 0002 (portable execution
      model) and 0003 (native kernels/unsafe islands), plus `docs/TARGETS.md`
      with PC/Android/PS2/PS3/console constraints
- [x] `phoenix-kernels`: safe signatures, scalar references, audited SIMD
      backends (`Scalar`, `Sse2`, `Avx2`, `Neon`), bit-exact tests; `simd`
      feature wired into `soft::Target::clear`
- [x] PS2 GS driver design (`docs/PS2_GS_DRIVER.md`): safe GS packet
      encoder, VRAM allocator, async DMA chains, VU1 microcode blob, measurable
      benchmarks against GSkit-style drivers
- [x] Umbrella library `phoenix` (rlib) as the single dependency for apps/games
- [x] `phoenix-ffi`: `phx_*` C ABI, `include/phoenix.h`, C smoke test
- [x] `apps/demo` built only on the `phoenix` crate
- [x] Cargo-native workflow: `xtask`, `.cargo/config.toml` aliases,
      `rust-toolchain.toml`, CI running the same tasks, Miri on the core
- [x] Documentation in English with architecture, lineage, porting, safety and
      roadmap guides
- [x] `backends/wgpu` for PC: SDL3 window/input + wgpu 31 renderer
      (`Vulkan`, `WgpuGl`, plus `Dx12` on Windows and `Metal` on macOS),
      runtime `set_renderer`/`set_vsync`, `WgpuOffscreen` RGBA8 readback,
      offscreen tests, `wgpu` features in registry, host, umbrella and demo
- [x] SDL3 `AudioFactory` (callback stream) for the wgpu backend
- [x] `crates/phoenix-debug`: F1 developer overlay ported from `vigia/debug`,
      with compiled renderer choices and host-applied actions; umbrella feature
      `debug`

## Phase 1 — Shell × Renderer + real PC backends (next)

- [ ] Implement ADR 0001: split `Shell`/`Surface` and `Renderer` in
      `phoenix-backend`, two catalogs in `phoenix-backends`, composition in
      `phoenix-host`; migrate `headless` and `fb` first
- [ ] Port `vigia/platform/pc` to `backends/sdl3` as a shell and
      `renderers/opengl` as a renderer (OpenGL 3.3/GLES + Software + Software
      surface presenter); wire `Sdl3 + OpenGl`, `Sdl3 + Software`
- [ ] Register `sdl3` and `opengl` in `phoenix-backends`, `phoenix-host`,
      `phoenix` and `demo`; keep `set_renderer` switching at runtime
- [ ] Port `examples/frame.rs` and `examples/parallel.rs`
- [ ] CI job with SDL dummy video driver + windowed smoke test for SDL3/wgpu
- [ ] wgpu backend polish: `Effect` shaders (GLSL→WGSL/naga or WGSL effects),
      SDL3 gamepads and text input coverage
- [ ] Port `vigia/backends/sdl2` as `backends/sdl2`
- [ ] WebGPU (`WebGpu` renderer) on wasm/web targets

## Phase 2 — Complete audio and input

- [x] Real `AudioFactory` in the SDL3-backed wgpu backend
- [ ] ALSA/`cpal` alternative audio backend
- [ ] Gamepads, relative mouse, custom cursor and input stamps in host/backends
- [ ] Fullscreen and vsync in the host
- [ ] Windowed integration tests for runtime renderer switching in real
      backends (SDL3 OpenGL ↔ software; wgpu Vulkan ↔ GL/D3D12/Metal)
- [ ] Fixed-timestep simulation scheduler with interpolated rendering on top
      of `Host`, plus a frame task graph (update / record / present phases)
- [ ] Frame-phase profiling hooks to verify core utilization per executor

## Phase 3 — Android

- [ ] `backends/android` with `android-activity`/NDK: lifecycle
      (`onNativeWindowCreated`, pause/resume), touch and gamepad
- [ ] Vulkan renderer through `wgpu` or a native Vulkan backend (GLES fallback)
- [ ] AAudio/OpenSL ES audio
- [ ] Gradle packaging + `cargo apk`/`xbuild` in CI

## Phase 4 — Consoles and retro targets

- [ ] **PS2** (EE + GS): `no_std` core as `staticlib`, ps2sdk/SDK shell,
      `phoenix-gs` renderer (host-tested GS packet encoder → VRAM allocator →
      async DMA chains → VU1 microcode), `SerialExecutor` + VU offload kernels
- [ ] **PS3** (Cell BE + RSX): big-endian `no_std` core, PSL1GHT/SDK shell
      with RSX renderer and a Cell `Executor` (PPE threads + SPE kernels via
      DMA/C ABI)
- [ ] **Xbox** (ID@Xbox): D3D12 renderer + UWP/GDK shell using `phoenix-ffi`
      or a Rust crate with a supported target
- [ ] **Switch** (Nintendo Developer Portal): C/C++ shell with NVN consuming
      `Frame`/C ABI; memory budget and load times
- [ ] **PS5** (PlayStation Partners): C/C++ shell with GNM/GNMX consuming
      `Frame`/C ABI
- [ ] Endianness-safe asset/save format layer (PS3 big-endian vs PS2/PC
      little-endian) and DMA alignment tests
- [ ] Certification requirements (TRC/TCR/Lotcheck) documented per target
- [ ] Console builds always kept outside the public repository (NDA)

## Phase 5 — Tools and production

- [ ] More native kernels behind `phoenix-kernels` (premultiplied-alpha tile
      blend, audio mix/resample, texture swizzle/upload) with benchmarks
- [ ] Asset pipeline (baking textures/fonts/sounds into `Rgba8Premul`/`A8`/
      `Indexed8` and `Sound`)
- [ ] Editor/tools on top of `phoenix-host` and the C ABI
- [ ] General-purpose apps (tools, dashboards, kiosks, audio utilities) using
      the `phoenix` crate as a UI/audio/input library
- [ ] Profiler and stats overlay reusing the dev menu
- [ ] Internal crate publication / API docs (`cargo doc`)
