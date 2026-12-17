# Architecture

Phoenix is Vigia reorganized into explicit layers. Beyond Vigia's proven core
(freestanding core, batch recording decoupled from rasterization, backends as
crates) it adds: a portable host runtime, **orthogonal shells and renderers**
(ADR 0001), an umbrella library crate, audited native kernels, a dev overlay
and a stable C ABI.

## Layers

```text
+-------------------------------------------------------------------------+
| apps / games: implement phoenix_host::App                              |
+-------------------------------------------------------------------------+
| phoenix (umbrella rlib): core + host + shell/renderer contract + registry|
+-------------------------------------------------------------------------+
| phoenix-host: Host, HostConfig, FrameCtx, per-frame arena               |
|   - opens Shell + RendererInstance through the registry (or injected)   |
|   - drops the renderer before the shell (native surface safety)         |
|   - keeps current/previous Input, frame counter, elapsed time           |
|   - switches renderer at runtime, toggles vsync                         |
+------------------------------------+------------------------------------+
| phoenix-backends                   | phoenix-backend                    |
|   independent catalogs:            |   Shell / RendererInstance / Audio |
|   shells(), renderers_for(shell),  |   ShellKind, Renderer, Config      |
|   supports(), catalog(), open_*    |   WindowHandles                    |
+------------------+-----------------+------------------------------------+
| backends/* (shells)                  | renderers/* (draw)              |
|   headless, fb, sdl3                 |   software (Software, Null)      |
|   planned: win32, x11, wayland,      |   wgpu (Vulkan/WgpuGl/Dx12/      |
|   android, ps2, ps3, ps5, switch,    |   Metal + WgpuOffscreen)         |
|   xbox                               |   planned: opengl, gles, gs,     |
|                                      |   rsx, gnm, nvn                  |
+--------------------------------------+----------------------------------+
| phoenix-core: no_std, no global allocator, no libm                      |
|   alloc  mem  math  geom  math3d  color  input                          |
|   gfx (DrawList, Frame, VideoDriver, soft)  audio (Mixer)               |
|   scene3d  text  ui  light  parallel (features)                         |
|   kernels (optional SIMD/asm islands; scalar fallback everywhere)       |
+-------------------------------------------------------------------------+
| phoenix-ffi: stable C ABI (libphoenix_ffi) for shells and tools         |
| phoenix-debug: F1 developer overlay (umbrella feature `debug`)          |
+-------------------------------------------------------------------------+
```

### Dependency rules

- `phoenix-core` depends on no other workspace crate and on no `std` (outside
  `feature = "std"`/`parallel` and tests).
- `phoenix-backend` is the only host-side crate that defines contracts; it
  re-exports the core types shells and renderers need (`Frame`, `Effect`,
  `Input`, `Config`, `ShellKind`, `Renderer`).
- `phoenix-backends` depends on `phoenix-backend` and optional shell/renderer
  crates. Shells never depend on renderers and renderers never depend on
  shells (the wgpu renderer consumes raw window handles, not SDL).
- `phoenix-host` depends on `phoenix-core`, `phoenix-backend` and
  `phoenix-backends` (features `headless`, `fb`, `wgpu`, `parallel`).
- `phoenix` is the umbrella library: it re-exports the core, the host, the
  contracts, the registry and (feature `debug`) `phoenix-debug`. Rust
  applications depend only on this crate.
- `phoenix-kernels` is a dependency of `phoenix-core` only behind the `simd`
  feature; it holds audited native kernels behind safe signatures.
- `phoenix-debug` depends on `phoenix-backend` + `phoenix-core` (`gfx`) and
  draws the F1 overlay into the game's `DrawList`.
- `phoenix-ffi` sits at the top and is the only crate allowed to use `unsafe`
  outside `alloc`/`mem`/`phoenix-shell-fb`/`phoenix-renderer-wgpu`/
  `phoenix-kernels`.

## Frame contract (inherited from Vigia)

```text
game -> DrawList (allocator-backed) -> Frame<'t,'b> (read-only)
     -> dyn RendererInstance::render(shell, frame, effects) -> target
     -> dyn RendererInstance::present(shell)
input::Input <- dyn Shell::poll(&mut input)
audio::Mixer::mix(&mut out) <- device callback (dyn Audio)
```

- `DrawList` records triangles with batch state (texture, blend, effect,
  scissor) in memory supplied by an explicit `Allocator`.
- `Frame` is a read-only view (`vertices`, `indices`, `batches`) shared by all
  renderers and by `gfx::soft::Target` workers.
- `Effect` is a small per-pixel program supplied twice: GLSL for GPUs and a
  Rust function for the software renderer. The wgpu renderer translates the
  GLSL body to WGSL with naga (cached per effect) and uploads the 16 `u_p`
  parameters per batch through a dynamic uniform offset.

## Shells and renderers (orthogonal)

**Shell** (`phoenix_backend::Shell`, identity `ShellKind`): window,
framebuffer or headless output.

- `kind()`, `poll(input)`, `size()`, `title()`;
- `set_fullscreen(on)` where supported;
- `window_handles() -> Option<WindowHandles>` — raw window/display handles for
  GPU renderers, so renderers never depend on SDL/Win32/X11;
- `present_pixels(pixels, w, h)` — CPU presenter used by the software/Null
  renderers (headless accepts and ignores pixels; framebuffer and SDL3 scale
  them into `/dev/fb0` and the window surface respectively).

**Renderer** (`phoenix_backend::RendererInstance`, identity `Renderer`):

- `renderer() -> Renderer` — active API (e.g. `Vulkan`, `WgpuGl`, `Software`);
- `render(shell, frame, effects)` — draw one frame; CPU renderers call
  `shell.present_pixels()`, GPU renderers record and store a pending surface
  texture;
- `present(shell)` — swapchain present (no-op for CPU);
- `set_vsync(on)` — runtime vsync toggle (wgpu reconfigures its swapchain);
- `capture()` — optional `0xAARRGGBB` readback for CPU render tests.

Registry (`phoenix-backends`) catalogs and constructors:

- `shells()` — compiled shells; `renderers()` — compiled renderer APIs;
- `renderers_for(shell)` — compatible compiled renderers in preference order;
- `supports(shell, renderer)`; `default_renderer(shell)`;
- `catalog()` — `Vec<ShellEntry { shell, renderers }>`;
- `open_shell(shell, cfg)`; `open_renderer(shell, renderer, &shell, cfg)`;
- `open_audio(shell, rate, mix)` — audio devices belong to the shell family
  (`Sdl3` audio callback stream, `Headless` driven mixer, `Framebuffer` silent).

Compiled matrix today:

| Shell | Compatible renderers | Notes |
| --- | --- | --- |
| `Headless` | `Software`, `Null` | deterministic capture; `Null` zeroes the capture |
| `Framebuffer` | `Software` | `present_pixels` scales into the framebuffer |
| `Sdl3` | wgpu renderer APIs: `Vulkan`, `WgpuGl` (+ `Dx12` Windows, `Metal` macOS); `Software` | window/input/fullscreen + raw handles + CPU presenter + SDL3 audio |

Planned shells (`Sdl2`, `Win32`, `X11`, `Wayland`, `Android`, `Ps2`, `Ps3`,
`Ps5`, `Switch`, `Xbox`) and renderers (`OpenGl`, `Gles`, `Gs`, `Rsx`, `Gnm`,
`Nvn`, `WebGpu`) live in the static catalogs (`ShellKind::renderers()`) and
the registry reports them as not compiled until their crates land.

## Host lifecycle

`Host<E: Executor = DefaultExecutor>` owns the renderer, the shell, input
snapshots, the per-frame arena, frame timing and the executor. Field order is
deliberate: the renderer is declared before the shell so it is dropped first,
which keeps native GPU surfaces valid.

For each `Host::step(app, dt)`:

1. `shell.poll(&mut input)` — the shell mutates the persistent `Input`.
2. If `input.quit_requested`, the host stops without drawing.
3. Builds `FrameCtx { input, previous, delta_seconds, elapsed_seconds, frame }`.
4. `app.update(&ctx)`.
5. Creates a `FixedBufferAllocator` over the reused `arena` and a `DrawList`.
6. `app.draw(&mut dl, &ctx)`.
7. `renderer.render(shell, &dl.frame(), app.effects())` then
   `renderer.present(shell)`.
8. Advances frame/time, snapshots `previous = input`, enforces `max_frames`.

`Host::run` measures deltas with `Instant` (clamped to 0.25 s) and calls
`step`.

### Integration points

- **PC / headless:** `Host::new(HostConfig::new(ShellKind::Headless, ...))` or
  `ShellKind::Sdl3` with the wgpu renderer.
- **Android / console:** the platform shell implements `Shell` and either
  injects a renderer with `Host::with_backends_and_executor(...)` or exposes
  its shell through a custom registry; `Host::with_shell(shell, config)` opens
  a compiled compatible renderer for an injected shell.
- **C/C++/other languages:** `phoenix-ffi` exposes `phx_host_create` with
  `update`/`draw` callbacks and minimal draw calls.

## Native kernels and unsafe islands

Portable code never embeds target-specific assembly, intrinsics or raw
hardware access. Hot operations are **kernels** with: a safe public API, a
scalar reference implementation, an audited native body and bit-exact
conformance tests. Backends are explicit: `fill_u32_with(dst, value,
FillBackend)` returns the backend that actually ran, and unavailable kernels
fall back to `Scalar`. `phoenix-kernels` provides `Scalar`, `Sse2`, `Avx2`,
`Neon`; `soft::Target::clear` uses `fill_u32` with the core `simd` feature.
Console microcode/asm follows the same contract (ADR 0003); see
[`PS2_GS_DRIVER.md`](PS2_GS_DRIVER.md).

## Portable execution model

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

- Chunk boundaries come only from `data.chunks_mut(chunk_size)`, so results
  are deterministic and independent of worker count.
- `SerialExecutor` is always available; `parallel::ThreadExecutor` (feature
  `parallel`) runs chunks on a persistent Rayon pool.
- `Host<E: Executor = DefaultExecutor>` owns an executor and exposes it;
  shells/consoles inject their own via `with_backends_and_executor`.
- `soft::Target::render_with(&dl, effects, &executor)` renders row-aligned
  bands through any executor; `SoftwareRenderer` uses a persistent pool.

See [`TARGETS.md`](TARGETS.md) and
[`adr/0002-portable-execution-model.md`](adr/0002-portable-execution-model.md).

## Applications, games and other languages

- **Rust apps and games:** depend only on `phoenix`. Use `phoenix::prelude::*`
  for `App`, `FrameCtx`, `Host`, `HostConfig`, `ShellKind`, `Renderer`,
  `DrawList`, `Color`, `rect`, `v2`, `Input`, `Key`, and `phoenix::backends`
  for the shell/renderer catalogs. Implement `update`/`draw` once; nothing
  changes between shells or renderers.
- **Other languages / console and Android shells:** link `libphoenix_ffi`
  (`cdylib`/`staticlib`) and use `phoenix.h`; call `phx_host_step`/
  `phx_host_run` and draw through `phx_draw_*`, or implement `Shell`/
  `RendererInstance`/`VideoDriver` over the same `Frame` and inject them with
  `Host::with_backends_and_executor`.
- **Developer overlay:** `phoenix::debug` (`phoenix-debug`, umbrella feature
  `debug`) provides the F1 `DevMenu`; see [`DEV_MENU.md`](DEV_MENU.md).
- The host is not game-specific: any application is simply an `App`.

## Adding a shell

1. Create `backends/<name>` (package `phoenix-shell-<name>`) depending on
   `phoenix-backend`.
2. Implement `Shell`: `kind()`, `poll(input)`, `size()`, `title()`,
   `set_fullscreen` when possible, `window_handles()` for windowed shells and
   `present_pixels()` if it can show CPU frames. Add an `AudioFactory` if the
   platform has audio.
3. Add the optional dependency and `shell-<name>` feature in
   `phoenix-backends`; add the arm to `shells()`, `renderers_for()` fallbacks
   and `open_shell()`/`open_audio()`.
4. Forward the feature through `phoenix-host`, `phoenix`, `phoenix-demo` if it
   is a PC default; update `ShellKind::renderers()` planned catalog and
   `backends/README.md`.
5. Add tests and a `cargo xtask demo-*` path if applicable.

## Adding a renderer

1. Create `renderers/<name>` (package `phoenix-renderer-<name>`) depending on
   `phoenix-backend` and `phoenix-core` (`gfx`).
2. Implement `RendererInstance` (`renderer()`, `render(shell, frame, effects)`,
   `present`, optional `set_vsync`/`capture`). Prefer implementing
   `gfx::VideoDriver` over `Frame` so OpenGL/GLES/Vulkan/D3D12/Metal/GNM/NVN
   share the same recorded frame. For GPU surfaces use
   `Shell::window_handles()`; never import a windowing crate.
3. Add `SUPPORTED_RENDERERS`, the optional dependency and feature
   `renderer-<name>` in `phoenix-backends`, and arms in `renderers_for()` and
   `open_renderer()`.
4. Update the compatibility matrix, `backends/README.md` and tests (offscreen
   rendering is ideal for CI).

## C ABI (`phoenix-ffi`)

- `phx_*` symbols, versioned via `phx_version()`.
- `PhxHostConfig` accepts a null `app_name`, invalid sizes and a zero arena with
  documented fallbacks in the header.
- Callbacks: `update(user_data, PhxFrameInfo*)` and
  `draw(user_data, PhxDrawList*)`. `PhxDrawList*` is valid only during the draw
  callback; `phx_draw_*` recovers the original `DrawList` bound to that call.
- Every exported function uses `catch_unwind` and validates arguments; errors
  are `PHX_*` codes (`PHX_OK`, `PHX_ERR_INVALID_ARGUMENT`, `PHX_ERR_PANIC`,
  `PHX_ERR_BACKEND`, `PHX_ERR_IO`).
- `include/phoenix.h` is the C reference; `cbindgen.toml` is ready if the header
  needs regeneration.

## Consoles

1. The core already builds for targets without `std` (CI checks
   `thumbv7em-none-eabi`).
2. Official SDKs (PS5, Switch, Xbox) are C/C++ under NDA: the console shell
   stays outside the public workspace, compiles `phoenix-core` as a `staticlib`
   and calls the C ABI or implements `Shell`/`RendererInstance`/`VideoDriver`
   on top of the same `Frame`.
3. `ShellKind`/`Renderer` already reserve the targets (`Ps5`/`Gnm`,
   `Switch`/`Nvn`, `Xbox`/`Dx12`, `Ps2`/`Gs`, `Ps3`/`Rsx`, `Android`/`Vulkan` +
   `Gles`); the registry only advertises them once the corresponding crates are
   compiled.

## Style rules

- `unsafe` only where unavoidable, with a `// SAFETY:` comment on every block.
- No mutable global state, no locks in the core, no hidden recursion on the
  frame path.
- Contract errors are `Result<_, String>`; host errors are `HostError`;
  allocation errors are `OutOfMemory`.
- Core features are additive; a small game or target uses
  `default-features = false` and enables only what it needs.
- Workspace automation lives in `xtask` (`cargo xtask <task>`).
