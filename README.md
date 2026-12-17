# Phoenix Engine

**A freestanding, portable engine and application library in Rust, born from
[Vigia](docs/VIGIA_LINEAGE.md).**

Phoenix keeps what Vigia proved — a `no_std`, allocation-free, libm-free core,
frame recording decoupled from rasterization, and backends as crates — and
reorganizes it into clear layers so the same code can run on **PC, Android and
consoles**, in games as well as tools, dashboards, kiosks and utilities.

| Pillar | What it means |
| --- | --- |
| **One core** | `phoenix-core` is `no_std`, has no global allocator, no libm and denies `unsafe` outside two audited modules. |
| **One library** | Rust apps and games depend only on the `phoenix` umbrella crate and implement `App`. |
| **Many backends, many renderers** | A backend is a crate; each backend can expose several renderers and switch between them at runtime. |
| **Explicit native kernels** | SIMD, assembly and console microcode live in isolated audited islands behind safe signatures, each with a scalar reference and bit-exact tests. |
| **Open boundaries** | Separate `Shell`/`RendererInstance`/`Audio` contracts, a compile-time registry with two catalogs and a stable C ABI for console or Android shells and other languages. |

> **Status:** functional professional skeleton. The Vigia core has been ported
> with its test suite, the host runs headless and Linux framebuffer, and the
> **PC path** is live: an SDL3 shell (window, input, fullscreen, audio and CPU
> presenter) with either a wgpu 31 renderer (Vulkan/D3D12/Metal/GL, including
> `Effect` shaders via naga) or the CPU software renderer, runtime renderer/vsync
> switching and offscreen readback for tests. The `phoenix` library crate
> builds apps, `phoenix-debug` provides the F1 dev overlay, and the C ABI has a
> real C smoke test. Native OpenGL SDL3 renderers and console backends are on
> the [roadmap](docs/ROADMAP.md).

## Architecture at a glance

```text
                 apps/* (e.g. demo)  ->  depend only on `phoenix`
                              |
              crates/phoenix        umbrella library (rlib): core + host + contract + registry
              /               |                 \
   crates/phoenix-host   crates/phoenix-backend   crates/phoenix-backends
   Host, App, arena      Shell + Renderer         shells(), renderers_for(shell),
   renderer switching    + Audio contracts        supports(), catalog(), open_*
                              |
             +----------------+----------------+
             |                                 |
       backends/*  (shells)             renderers/*  (draw)
       headless, fb, sdl3               software (Software/Null),
       (planned: win32, x11, wayland,   wgpu (Vulkan/WgpuGl/Dx12/Metal)
        android, ps2, ps3, ps5, ...)    (planned: opengl, gles, gs, rsx, gnm, nvn)
             |                                 |
             +----------------+----------------+
                              |
                       crates/phoenix-core   freestanding core: alloc, mem, math,
                                             geom, math3d, color, input, audio,
                                             gfx + software renderer, scene3d,
                                             text, ui, light, parallel

 crates/phoenix-ffi  ->  C ABI (libphoenix_ffi, include/phoenix.h) for shells and other languages
```

Three rules keep the design honest:

1. **The core never knows the platform.** It receives `&dyn Allocator` and
   `Input`, records a `DrawList`, hands a read-only `gfx::Frame` to a
   `gfx::VideoDriver`, and mixes audio with `audio::Mixer`.
2. **Shell and renderer are separate crates, not plugins.** A shell owns the
   window/surface/input (`Shell`), a renderer owns drawing (`RendererInstance`);
   both are selected independently by Cargo features in `phoenix-backends`. No
   `dlopen`, no mutable global state.
3. **Apps only implement `App`.** `update` and `draw` stay identical across
   backends; the host owns the loop, the per-frame arena, input snapshots and
   renderer switching.

### One engine, every core

Parallel work never calls threads directly. The engine describes work through
`phoenix_core::jobs::Executor`: deterministic chunks
(`data.chunks_mut(chunk_size)`) handed to whatever workers the target has.

- **`SerialExecutor`** — always available (`no_std`); used by single-core
  targets such as the PS2 and as the reference implementation.
- **`parallel::ThreadExecutor`** — persistent Rayon pool for PC/Android-class
  hosts; the default executor owned by `Host` when `parallel` is enabled.
- **Console shells** inject their own executor through
  `Host::with_backends_and_executor`: on the PS3 Cell this can fan chunks out to
  PPE threads and SPE kernels; on the PS2 it stays serial while hot loops are
  offloaded to VU microcode/DMA.

Chunk boundaries depend only on `chunk_size`, never on the worker count, so
results are identical across executors. `soft::Target::render_with(&dl,
effects, &executor)` already renders horizontal bands through this path. See
[ADR 0002](docs/adr/0002-portable-execution-model.md) and
[`docs/TARGETS.md`](docs/TARGETS.md) for the PS2/PS3 and console constraints
(big-endian PS3, little-endian PS2, DMA alignment, Cell PPE/SPE).

### Native kernels, safe by construction

Portable code never invokes assembly or intrinsics directly. Hot operations are
kernels with a **safe public API**, a **scalar reference implementation**, an
**audited native body** and **bit-exact conformance tests**. `phoenix-kernels`
starts this layer with `fill_u32` (backend `Scalar`, `Sse2`, `Avx2`, `Neon`;
runtime AVX2 detection on hosted x86_64, compile-time selection in `no_std`,
scalar fallback everywhere) and is wired into the software renderer's
`Target::clear` through the core `simd` feature. Console microcode/asm (VU on
PS2, SPE on PS3, VFPU on PSP) follows the same contract; see
[ADR 0003](docs/adr/0003-native-kernels-and-unsafe-islands.md) and the
[PS2 GS driver design](docs/PS2_GS_DRIVER.md).

## Quick start

The repository uses a pinned toolchain with `rustfmt`, `clippy` and the
`thumbv7em-none-eabi` target (`rust-toolchain.toml`). Workspace automation is a
Cargo crate, `xtask`:

```sh
cargo xtask help              # list every workspace task
cargo xtask demo           # 3 headless frames + target/demo.ppm
cargo xtask demo-wgpu      # real SDL3 window with wgpu (close to exit)
cargo xtask demo-wgpu 60   # run exactly 60 frames and exit
cargo xtask check             # fmt-check + lint + tests + core feature matrix
cargo xtask ci                # check + freestanding core + C ABI smoke test
cargo xtask ffi-smoke         # build libphoenix_ffi and run examples/c/smoke.c
cargo xtask freestanding      # check the core on thumbv7em-none-eabi
cargo xtask build             # release build of the workspace
```

The wgpu backend builds SDL3 from source through `sdl3`'s `build-from-source`
feature, so a clean build needs CMake, a C compiler and the usual Linux
X11/Wayland development headers (or the equivalent Windows/macOS toolchain).

Convenience aliases live in `.cargo/config.toml`: `cargo demo`,
`cargo lint` and `cargo test-all`.

## Build your first app

Add the umbrella crate:

```toml
[dependencies]
phoenix = { path = "../phoenix-engine/crates/phoenix" }
```

```rust
use phoenix::prelude::*;

struct MyApp;

impl App for MyApp {
    fn update(&mut self, _ctx: &FrameCtx<'_>) {}

    fn draw(&mut self, dl: &mut DrawList<'_>, _ctx: &FrameCtx<'_>) {
        let (w, h) = (dl.size().x, dl.size().y);
        dl.rect(rect(0.0, 0.0, w, h), Color::hex("#101820"));
        dl.rect(rect(40.0, 40.0, 32.0, 32.0), Color::WHITE);
        dl.line(v2(10.0, 160.0), v2(w - 10.0, 160.0), 2.0, Color::WHITE, true);
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = HostConfig::new(ShellKind::Headless, WindowConfig::new("MyApp", (320.0, 180.0)))
        .with_max_frames(3);
    let mut host = Host::new(config)?;
    host.run(&mut MyApp)?;
    Ok(())
}
```

`phoenix` re-exports the core modules (`color`, `geom`, `input`, `math`, `alloc`,
`mem` and the opt-in `gfx`, `audio`, `ui`, `text`, `scene3d`, `light`), the host
(`App`, `FrameCtx`, `Host`, `HostConfig`, `HostError`), the backend contract
(`phoenix::backend`) and the registry (`phoenix::backends`: `shells()`, `renderers_for(shell)`, `supports()`, `catalog()`, `open_shell()`, `open_renderer()`).

Features: `gfx`, `audio`, `math3d`, `scene3d`, `text`, `ui`, `light`,
`simd` (default via umbrella), `parallel` (default via umbrella), `debug`
(default via umbrella), `headless` (default via umbrella: headless shell +
software renderer), `fb` (framebuffer shell + software renderer), `wgpu`
(SDL3 shell + wgpu renderer). Granular features `shell-*` / `renderer-*` let
you compose custom sets. A tiny app can start with
`default-features = false, features = ["gfx", "headless"]`.

## Shells and renderers

Phoenix separates **shells** (window/framebuffer/headless: input, lifecycle,
surface and presentation) from **renderers** (drawing the core `Frame`), and
the host composes any compatible pair (ADR 0001). The registry reports what is
compiled and compatible, and renderers can be switched at runtime without
reopening the window.

| Shell (`ShellKind`) | State | Compatible renderers today | Planned |
| --- | --- | --- | --- |
| `Headless` | Available | `Software`, `Null` | — |
| `Framebuffer` (`fb`) | Available (Linux) | `Software` | — |
| `Sdl3` | Available (PC) | `Vulkan`, `WgpuGl` (+ `Dx12` Windows, `Metal` macOS) via wgpu renderer; `Software` via CPU presenter | native `OpenGl` renderer |
| `Sdl2` | Roadmap | — | `OpenGl`, `Software` |
| `Win32` / `X11` / `Wayland` | Roadmap | — | `Vulkan`, `OpenGl`, `Gles`/`WgpuGl`, `Software` |
| `Android` | Roadmap | — | `Vulkan`, `Gles` |
| `Ps2` / `Ps3` | Roadmap | — | `Gs`/`Software`, `Rsx`/`Software` |
| `Ps5` / `Switch` / `Xbox` | Roadmap (NDA) | — | `Gnm`, `Nvn`, `Dx12` |

Renderer crates: `phoenix-renderer-software` provides `Software` and `Null`;
`phoenix-renderer-wgpu` provides `Vulkan`, `WgpuGl` (+ `Dx12`/`Metal` per OS)
and `WgpuOffscreen` for tests.

```rust
use phoenix::backends;
use phoenix::prelude::*;

// Discover compiled capabilities:
for entry in backends::catalog() {
    println!("shell {} -> renderers {:?}", entry.shell, entry.renderers);
}
assert!(backends::supports(ShellKind::Headless, Renderer::Null));

// Compose shell + renderer when opening:
let config = HostConfig::new(ShellKind::Headless, WindowConfig::new("App", (320.0, 180.0)))
    .with_renderer(Renderer::Software);
let mut host = Host::new(config)?;

// Switch renderer at runtime (e.g. Software <-> Null, Vulkan <-> WgpuGl):
host.set_renderer(Renderer::Null)?;
assert_eq!(host.renderer(), Renderer::Null);
// The shell is independent of the renderer:
let _ = host.shell().title();
```

With the `Headless` shell, `Software` rasterizes through `gfx::soft::Target`
and `Null` discards the frame (zeroed capture) — handy for logic/audio tests
and benchmarks. With the `Sdl3` shell, the wgpu renderer creates its own
surface from `Shell::window_handles()`, while `Software` rasterizes on the CPU
and the shell blits the frame into the window with `present_pixels`; the same
renderer switch (e.g. Vulkan → Software) works at runtime in the dev menu.
Effect bodies (`Effect::glsl`) are translated to WGSL with naga and cached per
effect by the wgpu renderer.

### Building an app window

Any type implementing `App` is an app: games, tools, dashboards, kiosks. With
the `wgpu` feature (for the SDL3 shell + wgpu/software renderers) a complete
windowed app is just:

```toml
# Cargo.toml
[dependencies]
phoenix = { path = "../phoenix-engine/crates/phoenix", features = ["wgpu"] }
```

```rust
use phoenix::prelude::*;

struct Hello;

impl App for Hello {
    fn update(&mut self, _ctx: &FrameCtx<'_>) {}

    fn draw(&mut self, dl: &mut DrawList<'_>, _ctx: &FrameCtx<'_>) {
        let (w, h) = (dl.size().x, dl.size().y);
        dl.rect(rect(0.0, 0.0, w, h), Color::hex("#101820"));
        dl.rect(rect(20.0, 20.0, w - 40.0, 40.0), rgb(1.0, 0.5, 0.1));
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = HostConfig::new(ShellKind::Sdl3, WindowConfig::new("Hello", (640.0, 360.0)));
    let mut host = Host::new(config)?;
    host.run(&mut Hello)?; // F1 dev menu when the `debug` feature is on
    Ok(())
}
```

Leave `.with_renderer(...)` unset for the fastest GPU API, or pick
`Renderer::Software` to run without a GPU. Change `ShellKind::Sdl3` to
`ShellKind::Headless` for the same app in CI/screenshots. Input arrives in
`ctx.input` (`Key`, pointer, buttons), and `phoenix::ui`/`text` add widgets and
font rendering on top of the same `DrawList`.

## Workspace layout

```text
phoenix-engine/
├── crates/
│   ├── phoenix/             umbrella library for apps and games
│   ├── phoenix-core/        freestanding core (no_std, no global allocator)
│   ├── phoenix-kernels/     audited native kernels (scalar + SIMD/asm islands)
│   ├── phoenix-debug/       F1 developer overlay (backend/renderer, fullscreen, vsync, stats)
│   ├── phoenix-backend/     contracts: Shell, RendererInstance, Audio, ShellKind, Renderer
│   ├── phoenix-backends/    registry: shells(), renderers_for(shell), open_shell/renderer/audio
│   ├── phoenix-host/        Host composing shell + renderer, App, arena, switching
│   └── phoenix-ffi/         stable C ABI (include/phoenix.h, cbindgen.toml)
├── backends/                shells
│   ├── headless/            windowless shell (deterministic tests/CI)
│   ├── fb/                  Linux framebuffer /dev/fb0 shell (CPU presenter)
│   └── sdl3/                SDL3 window/input/fullscreen/raw handles + SDL3 audio
├── renderers/               renderers
│   ├── software/            CPU rasterizer (Software) + Null
│   └── wgpu/                wgpu 31 renderer (Vulkan/WgpuGl/Dx12/Metal) + WgpuOffscreen
├── apps/
│   └── demo/                reference app built only on the `phoenix` crate
├── examples/c/smoke.c       C ABI smoke test
├── xtask/                   workspace automation (`cargo xtask ...`)
├── docs/                    architecture, targets, PS2 GS driver, lineage, porting, safety, roadmap, adr/
├── .cargo/config.toml       Cargo aliases
├── .github/workflows/ci.yml CI running the same xtask tasks
└── Cargo.toml               workspace manifest
```

## Development workflow

Everything is driven by Cargo:

| Command | Purpose |
| --- | --- |
| `cargo xtask fmt` / `fmt-check` | Format or verify formatting |
| `cargo xtask lint` | Clippy on all targets/features with `-D warnings` |
| `cargo xtask test` | Full workspace test suite with all features |
| `cargo xtask core` | Core feature matrix and umbrella feature checks |
| `cargo xtask freestanding` | `thumbv7em-none-eabi` check of the freestanding core |
| `cargo xtask ffi-smoke` | Build `libphoenix_ffi`, compile and run the C smoke test |
| `cargo xtask demo` / `demo-fb` / `demo-wgpu` | Run the demo with `headless+software`, `fb+software` or `sdl3+wgpu` |
| `cargo xtask build` | Release build |
| `cargo xtask check` / `ci` | Local gate; `ci` also runs freestanding and C smoke |

CI (`.github/workflows/ci.yml`) calls the same tasks; there are no shell or make
files to maintain.

## Lineage from Vigia

| Vigia | Phoenix | State |
| --- | --- | --- |
| `vigia` core (`src/`) | `phoenix-core` | Ported with tests |
| `vigia-backend` | `phoenix-backend` | Replaced monolith `Video` by orthogonal `Shell` + `RendererInstance` contracts (ADR 0001) with `ShellKind`/`Renderer` catalogs |
| `vigia-backends` | `phoenix-backends` | Independent shell and renderer catalogs: `shells()`, `renderers_for(shell)`, `supports()`, `catalog()`, `open_shell()`, `open_renderer()`, `open_audio()` |
| `vigia-backend-headless` | `phoenix-shell-headless` + `phoenix-renderer-software` | Shell/audio ported; software/Null renderers live in their own renderer crate |
| `vigia-backend-fb` | `phoenix-shell-fb` | Ported as a shell with a `present_pixels` CPU presenter |
| `debug` (F1 dev menu, `font8x8`) | `crates/phoenix-debug` | Ported: F1 overlay on the game's `DrawList`, compiled renderer choices, actions applied by the host |
| `platform/pc`, `sdl2` | — | On the roadmap, to be ported on top of `phoenix-host` |
| `backends/wgpu` | `phoenix-shell-sdl3` + `phoenix-renderer-wgpu` | Split into SDL3 shell (window/input/fullscreen/raw handles/CPU presenter/audio) and wgpu 31 renderer (Vulkan/WgpuGl/Dx12/Metal, `Effect` shaders via naga, vsync, `WgpuOffscreen`) |
| — | `phoenix` umbrella | New: one library for apps and games |
| — | `phoenix-host` | New: portable frame loop, arena, `App`, renderer switching |
| — | `phoenix-kernels` | New: audited native kernels (safe API, scalar reference, SIMD/asm islands) |
| — | `phoenix-ffi` | New: C ABI for platform shells and other languages |

The full accounting — what was copied, adapted, added or deferred — is in
[`docs/VIGIA_LINEAGE.md`](docs/VIGIA_LINEAGE.md).

## Safety and portability

- `unsafe_code` is denied workspace-wide. The only audited exceptions are
  `phoenix-core::alloc`/`mem`, `phoenix-kernels` (native SIMD kernels with
  scalar references and bit-exact tests), the Linux framebuffer backend
  (ioctls/mmap), `phoenix-renderer-wgpu` (a single raw-window-handle block
  creating the surface from `Shell::window_handles()`; the host drops the
  renderer before the shell) and the C ABI crate.
  `unsafe_op_in_unsafe_fn` is denied everywhere.
- No global allocator, no `static mut`, no locks in the core; the optional
  `parallel` layer relies on `std::thread::scope` and disjoint slices.
- Every exported C function validates pointers and catches panics, so unwinding
  never crosses the FFI boundary.
- Consoles are reached through the freestanding core plus the C ABI: a thin
  C/C++ shell built with the official SDK (under NDA) drives the host or
  implements `Shell`/`RendererInstance`/`VideoDriver` over the same `Frame`.

See [`docs/SAFETY.md`](docs/SAFETY.md) and [`docs/PORTING.md`](docs/PORTING.md).

## Documentation

- [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) — layers, frame contract, execution model, host lifecycle, renderers, adding a backend, C ABI, consoles.
- [`docs/TARGETS.md`](docs/TARGETS.md) — target tiers, PS2/PS3 (Cell)/PSP/console constraints and portability rules.
- [`docs/adr/0001-shell-renderer-separation.md`](docs/adr/0001-shell-renderer-separation.md) — why shells and renderers are separate axes.
- [`docs/adr/0002-portable-execution-model.md`](docs/adr/0002-portable-execution-model.md) — the `Executor` contract, deterministic chunking and heterogeneous cores.
- [`docs/adr/0003-native-kernels-and-unsafe-islands.md`](docs/adr/0003-native-kernels-and-unsafe-islands.md) — safe APIs, scalar references and audited SIMD/asm/microcode islands.
- [`docs/PS2_GS_DRIVER.md`](docs/PS2_GS_DRIVER.md) — design of the PS2 GS driver (`phoenix-gs`): packet builder, VRAM, DMA chains, VU1 microcode and measurable goals.
- [`docs/VIGIA_LINEAGE.md`](docs/VIGIA_LINEAGE.md) — exact map from Vigia to Phoenix.
- [`docs/PORTING.md`](docs/PORTING.md) — how to port Phoenix to a new target.
- [`docs/SAFETY.md`](docs/SAFETY.md) — safety rules, invariants and verification.
- [`docs/ROADMAP.md`](docs/ROADMAP.md) — phases from PC window backends to consoles and tools.
- [`docs/DEV_MENU.md`](docs/DEV_MENU.md) — the F1 developer overlay (`phoenix-debug`).
- [`backends/README.md`](backends/README.md) — backend and renderer matrix.

## License

GPL-3.0-or-later, inherited from Vigia.
