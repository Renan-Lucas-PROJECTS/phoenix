# Architecture

Phoenix is Vigia reorganized into explicit layers. It keeps what Vigia already
proved — a freestanding core, frame recording decoupled from rasterization, and
backends as crates — and adds the layers required to ship the same application
on PC, Android and consoles: a portable host runtime, a renderer catalog per
backend, an umbrella library crate and a stable C ABI.

## Layers

```text
+----------------------------------------------------------------------+
| apps / games: implement phoenix_host::App                            |
+----------------------------------------------------------------------+
| phoenix (umbrella rlib): core + host + backend contract + registry   |
+----------------------------------------------------------------------+
| phoenix-host: Host, HostConfig, FrameCtx, per-frame arena            |
|   - opens a backend through the registry or receives an injected Video|
|   - keeps current/previous Input, frame counter and elapsed time     |
|   - lists and switches renderers at runtime                          |
+---------------------------+------------------------------------------+
| phoenix-backends          | phoenix-backend                          |
|   feature-gated registry  |   Video / Audio / AudioFactory contracts |
|   available(), catalog(), |   Config, Kind, Renderer                 |
|   renderers(kind), ...    |                                          |
+---------------------------+------------------------------------------+
| backends/*: headless, fb, wgpu, (planned: sdl3, sdl2, android,       |
|             ps5, switch, xbox) — each with 1..N renderers            |
+----------------------------------------------------------------------+
| phoenix-core: no_std, no global allocator, no libm                   |
|   alloc  mem  math  geom  math3d  color  input                       |
|   gfx (DrawList, Frame, VideoDriver, soft)  audio (Mixer)            |
|   scene3d  text  ui  light  parallel (features)                      |
+----------------------------------------------------------------------+
| phoenix-ffi: stable C ABI (libphoenix_ffi) for shells and tools      |
+----------------------------------------------------------------------+
```

### Dependency rules

- `phoenix-core` depends on no other workspace crate and on no `std` (outside
  `feature = "std"`/`parallel` and tests).
- `phoenix-backend` is the only host-side crate that knows the core; it
  re-exports the types backends need (`Frame`, `Effect`, `Input`,
  `phoenix_core`).
- `phoenix-backends` depends on `phoenix-backend` and on optional backend
  crates. Backends never depend on each other.
- `phoenix-host` depends on `phoenix-core`, `phoenix-backend` and
  `phoenix-backends` (features `headless`, `fb`, `parallel`; future backends
  add features or are injected through `Host::with_video`).
- `phoenix` is the umbrella library: it re-exports the core, the host, the
  contract and the registry, forwarding features (`gfx`, `audio`, `ui`, ...,
  `headless`, `fb`). Rust applications should depend only on this crate.
- `phoenix-kernels` is a dependency of `phoenix-core` only behind the `simd`
  feature (re-exported as `phoenix_core::kernels`); it holds audited native
  SIMD/asm/microcode kernels behind safe signatures and never depends on the
  engine crates.
- `phoenix-debug` is an optional umbrella dependency (feature `debug`) offering
  the F1 developer overlay (`DevMenu`, `DevAction`, `DevStats`). It draws into
  the game's `DrawList` and never touches backends directly; the host applies
  the returned actions.
- `phoenix-ffi` sits at the top and is the only crate allowed to use `unsafe`
  outside `alloc`/`mem`/`fb`/`phoenix-kernels`.

## Frame contract (inherited from Vigia)

```text
game -> DrawList (allocator-backed) -> Frame<'t,'b> (read-only)
     -> dyn Video::render(frame, effects) -> backend target
     -> dyn Video::present()
input::Input <- dyn Video::poll(&mut input)
audio::Mixer::mix(&mut out) <- device callback (dyn Audio)
```

- `DrawList` records triangles with batch state (texture, blend, effect,
  scissor) in memory supplied by an explicit `Allocator`.
- `Frame` is a read-only view (`vertices`, `indices`, `batches`) that can be
  shared with workers (`gfx::soft::Target::render_parallel_with`) or handed to
  any `VideoDriver` (OpenGL/GLES, Vulkan, D3D12, Metal, GNM, NVN, software).
- `Effect` is a small per-pixel program supplied twice: GLSL for GPUs and a
  Rust function for the software renderer.

## Native kernels and unsafe islands

Portable code never embeds target-specific assembly, intrinsics or raw
hardware access. Hot operations are **kernels** with:

1. a safe public API (slices/values in and out, no `unsafe` in signatures);
2. a scalar reference implementation that is the specification and the
   fallback on every target;
3. an audited native body (SIMD intrinsics today; VU/SPE/VFPU microcode and
   assembly in console kernel crates) with `// SAFETY:` on every block;
4. bit-exact conformance tests against the scalar reference for lengths,
   alignments and edge cases.

Backends are explicit: `fill_u32_with(dst, value, FillBackend)` returns the
backend that actually ran, and unavailable kernels fall back to `Scalar`.
`phoenix-kernels` is the first kernel crate (`Scalar`, `Sse2`, `Avx2`, `Neon`);
`soft::Target::clear` calls `fill_u32` when the core `simd` feature is enabled.
Microcode blobs for consoles are versioned data loaded through validated
loaders, built by the platform toolchain outside the public workspace. See
[ADR 0003](adr/0003-native-kernels-and-unsafe-islands.md) and
[`PS2_GS_DRIVER.md`](PS2_GS_DRIVER.md) for a complete console driver design
that uses the same boundary.

## Portable execution model

The core never spawns threads or assumes homogeneous cores. The module
`phoenix_core::jobs` (always compiled, `no_std`, allocator-free) defines the
scheduling contract:

```rust
pub trait Executor: Sync {
    fn workers(&self) -> usize { 1 }
    fn for_each_chunk<T, F>(&self, data: &mut [T], chunk_size: usize, f: &F)
    where
        T: Send,
        F: Fn(usize, &mut [T]) + Sync;
}
```

- Chunk boundaries come only from `data.chunks_mut(chunk_size)`, so chunk
  index `i` maps to the same slice regardless of worker count or scheduling:
  results are deterministic and testable bit-for-bit.
- `SerialExecutor` is always available (single-core / bare-metal targets).
- `parallel::ThreadExecutor` (core feature `parallel`, `std`) runs chunks on a
  persistent Rayon pool for smooth multicore use on PC/Android-class hosts.
- `Host<E: Executor = DefaultExecutor>` owns an executor (`ThreadExecutor`
  when `parallel` is on, `SerialExecutor` otherwise). Shells inject their own
  with `Host::with_video_and_executor` — for example a Cell PPE/SPE executor
  on PS3, or a serial PS2 executor that offloads kernels to VU/DMA.
- `soft::Target::render_with(&dl, effects, &executor)` splits the framebuffer
  into row-aligned bands and dispatches them through any executor. The legacy
  `render_parallel_with(workers)` remains for explicit scoped-thread calls.

See [`docs/TARGETS.md`](TARGETS.md) and
[`docs/adr/0002-portable-execution-model.md`](adr/0002-portable-execution-model.md)
for the PS2/PS3 and heterogeneous-core strategy. Shell/renderer orthogonality
is specified in
[`docs/adr/0001-shell-renderer-separation.md`](adr/0001-shell-renderer-separation.md).

## Host lifecycle

For each `Host::step(app, dt)`:

1. `video.poll(&mut input)` — the backend mutates the persistent `Input`
   (held keys stay pressed; edge fields are reset by the backend).
2. If `input.quit_requested`, the host stops without drawing.
3. Builds `FrameCtx { input, previous, delta_seconds, elapsed_seconds, frame }`.
4. `app.update(&ctx)`.
5. Creates a `FixedBufferAllocator` over `self.arena` (reused every frame, no
   per-frame dynamic allocation) and a `DrawList` over the logical canvas.
6. `app.draw(&mut dl, &ctx)`.
7. `video.render(&dl.frame(), app.effects())` and `video.present()`.
8. Advances frame/time, snapshots `previous = input`, enforces `max_frames`.

`Host::run` is simply a loop that measures deltas with `Instant` and calls
`step`.

### Integration points

- **PC / Linux / headless:** `Host::new(HostConfig::new(Kind::Headless, ...))`.
- **Android / console:** the shell builds the concrete `Video` and calls
  `Host::with_video(Box::new(video), config)`. Lifecycle hooks (pause/resume,
  `onNativeWindowCreated`, ...) stay in the shell.
- **C/C++/other languages:** `phoenix-ffi` exposes `phx_host_create` with
  `update`/`draw` callbacks and minimal draw calls (`phx_draw_rect`,
  `phx_draw_line`).

## Backends and renderers (1:N)

A backend is a crate that provides video/audio output; inside it there can be
**several renderers**. The contract lives in `phoenix-backend`:

- `Video::renderer()` — active renderer (defaults to `Software`);
- `Video::supported_renderers()` — static slice of renderers supported at
  runtime (defaults to `&[Software]`);
- `Video::set_renderer(renderer)` — switches without reopening the window
  (default accepts only the current renderer; multi-renderer backends override
  it);
- `Video::set_vsync(on)` — optional runtime vsync toggle (default reports it
  as unavailable; the wgpu backend reconfigures its swapchain).

The registry (`phoenix-backends`) reports what was compiled:

- `available()` / `is_available(kind)` — backends present in the binary;
- `renderers(kind)` — real renderers of the compiled backend (empty when the
  backend is not compiled in);
- `supports_renderer(kind, renderer)`;
- `catalog()` — `Vec<BackendInfo { kind, renderers }>` for menus, CLI and dev
  tooling;
- `open_video_with(kind, renderer, cfg)` — picks backend **and** renderer at
  open time, with a clear error when unsupported.

On the host side:

- `HostConfig::with_renderer(renderer)` selects the initial renderer;
- `Host::renderer()`, `Host::supported_renderers()` and
  `Host::set_renderer(renderer)` expose and switch renderers at runtime,
  returning `HostError::Backend` and preserving state when unsupported.

| Backend | Runtime renderers today | Planned renderers |
| --- | --- | --- |
| `Headless` | `Software`, `Null` | — |
| `Framebuffer` (`fb`) | `Software` | — |
| `Sdl3` | — | `OpenGl`, `Software` |
| `Sdl2` | — | `Software` |
| `Wgpu` | `Vulkan`, `WgpuGl` (+ `Dx12` on Windows, `Metal` on macOS) | `WebGpu` (web targets) |
| `Android` | — | `Vulkan`, `Gles` |
| `Ps5` | — | `Gnm` |
| `Switch` | — | `Nvn` |
| `Xbox` | — | `Dx12` |

In the headless backend, `Software` rasterizes with `gfx::soft::Target` and
`Null` discards the frame (zeroed capture) — useful for logic/audio tests and
benchmarks. The same pattern applies to SDL3 (OpenGL ↔ Software) when ported:
the backend owns the active renderer, `set_renderer` rebuilds only the graphics
state, and the `Frame` stays unchanged.

The **wgpu backend** (`backends/wgpu`) implements this for PC today: SDL3 owns
the window and input polling, while wgpu 31 renders the `Frame` through
`Vulkan`, `WgpuGl` (OpenGL/GLES), `Dx12` (Windows) or `Metal` (macOS). The
active API can be switched at runtime with `set_renderer` (the window is kept).
The same device code renders to offscreen textures (`WgpuOffscreen`) with RGBA8
readback for deterministic tests and golden frames. Base shader, textures
(`Rgba8Premul`/`A8`/`Indexed8` converted on upload), `Mix`/`Add`/`Sub` blends
and scissor are implemented; `Effect` shaders and audio output are not yet and
fail explicitly.

```rust
use phoenix::backends;
use phoenix::prelude::*;

assert!(backends::supports_renderer(Kind::Headless, Renderer::Null));
let mut host = Host::new(
    HostConfig::new(Kind::Headless, WindowConfig::new("App", (320.0, 180.0)))
        .with_renderer(Renderer::Null),
)?;
host.set_renderer(Renderer::Software)?; // runtime switch
```

## Applications, games and other languages

- **Rust apps and games:** depend only on `phoenix`. Use `phoenix::prelude::*`
  for `App`, `FrameCtx`, `Host`, `HostConfig`, `Kind`, `Renderer`, `DrawList`,
  `Color`, `rect`, `v2`, `Input`, `Key`, and `phoenix::backends` to inspect the
  backend/renderer catalog. Implement `App::update` and `App::draw`; nothing
  else changes between backends.
- **Other languages / console and Android shells:** link `libphoenix_ffi`
  (`cdylib`/`staticlib`) and use `phoenix.h`; call `phx_host_step`/
  `phx_host_run` and draw through `phx_draw_*`, or implement
  `Video`/`VideoDriver` in C/C++ for SDK targets and inject it through
  `Host::with_video`.
- The host is not game-specific: any application (tool, dashboard, kiosk, audio
  utility, visualizer) is simply an `App`.

## Adding a backend

1. Create `backends/<name>` depending on `phoenix-core` (features `gfx`,
   `audio`) and `phoenix-backend`.
2. Implement `Video` (`poll`, `render`, `present`, `size`, and optionally
   `capture`, `set_fullscreen`, `title`) plus `AudioFactory` when audio is
   available. For multiple renderers, expose `SUPPORTED_RENDERERS`, implement
   `renderer()`, `supported_renderers()` and `set_renderer()`, and accept the
   initial renderer in a constructor such as `open_with`.
3. In `phoenix-backends`, add the feature, the optional dependency, and arms in
   `available()`, `renderers(kind)`, `open_video_with()` and `open_audio()`.
4. Forward the feature in `phoenix-host`, the `phoenix` umbrella and
   `phoenix-demo`; keep `Kind::renderers()` as the planned catalog.
5. Add tests (open per renderer, runtime switch, invalid renderer) and update
   `backends/README.md`.

For rendering, the cheapest path is to implement `gfx::VideoDriver` (the
backend receives `Frame`) and keep `Video` focused on window, input and
presentation. OpenGL/GLES, Vulkan, D3D12, Metal, GNM and NVN then consume the
exact same `Frame`.

## C ABI (`phoenix-ffi`)

- `phx_*` symbols, versioned; the version is available through `phx_version()`.
- `PhxHostConfig` accepts a null `app_name`, invalid sizes and a zero arena with
  documented fallbacks in the header.
- Callbacks: `update(user_data, PhxFrameInfo*)` and
  `draw(user_data, PhxDrawList*)`. `PhxDrawList*` is valid only during the draw
  callback; `phx_draw_*` recovers the original `DrawList` with a lifetime bound
  to that call.
- Every exported function uses `catch_unwind` and validates arguments; errors
  are returned as `PHX_*` codes (`PHX_OK`, `PHX_ERR_INVALID_ARGUMENT`,
  `PHX_ERR_PANIC`, `PHX_ERR_BACKEND`, `PHX_ERR_IO`).
- `include/phoenix.h` is the C reference; `cbindgen.toml` is ready if the header
  needs to be regenerated.

## Consoles

1. The core already builds for targets without `std` (CI checks
   `thumbv7em-none-eabi`).
2. Official SDKs (PS5, Switch, Xbox) are C/C++ and under NDA: the console shell
   stays outside the public workspace, compiles `phoenix-core` as a `staticlib`
   and calls the C ABI or implements `Video`/`VideoDriver` on top of `Frame`.
3. `Kind`/`Renderer` already reserve the targets (`Ps5`/`Gnm`, `Switch`/`Nvn`,
   `Xbox`/`Dx12`, `Android`/`Vulkan` + `Gles`); the registry only advertises
   them once the corresponding backend crate is compiled.

## Style rules

- `unsafe` only where unavoidable, with a `// SAFETY:` comment on every block.
- No mutable global state, no locks in the core, no hidden recursion on the
  frame path.
- Backend errors are `Result<_, String>` (the `phoenix-backend` contract); host
  errors are `HostError`; allocation errors are `OutOfMemory`.
- Core features are additive; a small game or target uses
  `default-features = false` and enables only what it needs.
- Workspace automation lives in `xtask` and is invoked as `cargo xtask <task>`.
