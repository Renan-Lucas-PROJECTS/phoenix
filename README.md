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
| **Open boundaries** | A small host contract (`Video`/`Audio`), a compile-time backend registry and a stable C ABI for console or Android shells and other languages. |

> **Status:** functional professional skeleton. The Vigia core has been ported
> with its test suite, the host runs headless and Linux framebuffer, and the
> **wgpu backend for PC** is live: an SDL3 window, input and audio with a
> wgpu 31 renderer (Vulkan/D3D12/Metal/GL), runtime renderer/vsync switching
> and offscreen readback for tests. The `phoenix` library crate builds apps,
> `phoenix-debug` provides the F1 dev overlay, and the C ABI has a real C
> smoke test. OpenGL-specific SDL3 renderers, effects shaders and console
> backends are on the [roadmap](docs/ROADMAP.md).

## Architecture at a glance

```text
                 apps/* (e.g. demo)  ->  depend only on `phoenix`
                              |
              crates/phoenix        umbrella library (rlib): core + host + contract + registry
              /               |                 \
   crates/phoenix-host   crates/phoenix-backend   crates/phoenix-backends
   Host, App, arena      Video/Audio contract     available(), catalog(),
   renderer switching    Kind, Renderer           renderers(kind), open_video_with()
                              |                        |
                       backends/*  (headless, fb, wgpu; planned: sdl3, android,
                                    ps5, switch, xbox) — each with 1..N renderers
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
2. **A backend is a crate, not a plugin.** It implements the small traits in
   `phoenix-backend` and is selected by Cargo features in `phoenix-backends`.
   No `dlopen`, no mutable global state.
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
  `Host::with_video_and_executor`: on the PS3 Cell this can fan chunks out to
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
    let config = HostConfig::new(Kind::Headless, WindowConfig::new("MyApp", (320.0, 180.0)))
        .with_max_frames(3);
    let mut host = Host::new(config)?;
    host.run(&mut MyApp)?;
    Ok(())
}
```

`phoenix` re-exports the core modules (`color`, `geom`, `input`, `math`, `alloc`,
`mem` and the opt-in `gfx`, `audio`, `ui`, `text`, `scene3d`, `light`), the host
(`App`, `FrameCtx`, `Host`, `HostConfig`, `HostError`), the backend contract
(`phoenix::backend`) and the registry (`phoenix::backends`).

Features: `gfx`, `audio`, `math3d`, `scene3d`, `text`, `ui`, `light`,
`simd` (default via umbrella), `parallel` (default via umbrella), `debug`
(default via umbrella), `headless` (default via umbrella), `fb`, `wgpu`. A tiny app can start with
`default-features = false, features = ["gfx", "headless"]`.

## Backends and renderers

Each backend declares the renderers it can actually run; the registry reports
what is compiled into the binary and the host can switch renderers at runtime
without reopening a window.

| Backend (`Kind`) | State | Runtime renderers | Planned renderers |
| --- | --- | --- | --- |
| `Headless` | Available now | `Software`, `Null` | — |
| `Framebuffer` (`fb`) | Available now (Linux) | `Software` | — |
| `Sdl3` | Roadmap | — | `OpenGl`, `Software` |
| `Sdl2` | Roadmap | — | `Software` |
| `Wgpu` | Available now (PC) | `Vulkan`, `WgpuGl` (plus `Dx12` on Windows, `Metal` on macOS) | `WebGpu` (web targets) |
| `Android` | Roadmap | — | `Vulkan`, `Gles` |
| `Ps5` | Roadmap (NDA) | — | `Gnm` |
| `Switch` | Roadmap (NDA) | — | `Nvn` |
| `Xbox` | Roadmap (NDA) | — | `Dx12` |

```rust
use phoenix::backends;
use phoenix::prelude::*;

// Discover compiled capabilities:
for info in backends::catalog() {
    println!("{} -> {:?}", info.kind, info.renderers);
}
assert!(backends::supports_renderer(Kind::Headless, Renderer::Null));

// Choose backend and renderer when opening:
let config = HostConfig::new(Kind::Headless, WindowConfig::new("App", (320.0, 180.0)))
    .with_renderer(Renderer::Software);
let mut host = Host::new(config)?;

// Switch at runtime (e.g. Software <-> Null, or OpenGL <-> Software):
host.set_renderer(Renderer::Null)?;
assert_eq!(host.renderer(), Renderer::Null);
```

In the headless backend, `Software` rasterizes through `gfx::soft::Target` while
`Null` discards the frame and leaves a zeroed capture — handy for logic/audio
tests and benchmarks. The same shape applies to SDL3 (OpenGL/software) and wgpu
(Vulkan/D3D12/Metal/WebGPU) once ported.

## Workspace layout

```text
phoenix-engine/
├── crates/
│   ├── phoenix/             umbrella library for apps and games
│   ├── phoenix-core/        freestanding core (no_std, no global allocator)
│   ├── phoenix-kernels/     audited native kernels (scalar + SIMD/asm islands)
│   ├── phoenix-debug/       F1 developer overlay (backend/renderer, fullscreen, vsync, stats)
│   ├── phoenix-backend/     host contract: Video, Audio, AudioFactory, Kind, Renderer
│   ├── phoenix-backends/    feature-gated backend registry and renderer catalog
│   ├── phoenix-host/        Host, App, FrameCtx, per-frame arena, renderer switching
│   └── phoenix-ffi/         stable C ABI (include/phoenix.h, cbindgen.toml)
├── backends/
│   ├── headless/            in-memory software renderer + PPM capture (Software, Null)
│   ├── fb/                  Linux framebuffer /dev/fb0 (Software)
│   └── wgpu/                SDL3 window/input + wgpu renderer (Vulkan/Dx12/Metal/GL) + offscreen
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
| `cargo xtask demo` / `demo-fb` / `demo-wgpu` | Run the reference app (headless, framebuffer or wgpu window) |
| `cargo xtask build` | Release build |
| `cargo xtask check` / `ci` | Local gate; `ci` also runs freestanding and C smoke |

CI (`.github/workflows/ci.yml`) calls the same tasks; there are no shell or make
files to maintain.

## Lineage from Vigia

| Vigia | Phoenix | State |
| --- | --- | --- |
| `vigia` core (`src/`) | `phoenix-core` | Ported with tests |
| `vigia-backend` | `phoenix-backend` | Ported, plus per-backend renderers, runtime switching and an extended catalog |
| `vigia-backends` | `phoenix-backends` | Ported, plus `catalog()`, `renderers(kind)`, `supports_renderer` |
| `vigia-backend-headless` | `phoenix-backend-headless` | Ported; PNG replaced by dependency-free PPM; `Software` + `Null` renderers |
| `vigia-backend-fb` | `phoenix-backend-fb` | Ported |
| `debug` (F1 dev menu, `font8x8`) | `crates/phoenix-debug` | Ported: F1 overlay on the game's `DrawList`, compiled renderer choices, actions applied by the host |
| `platform/pc`, `sdl2` | — | On the roadmap, to be ported on top of `phoenix-host` |
| `backends/wgpu` | `phoenix-backend-wgpu` | Available now for PC: SDL3 window/input + wgpu 31 (Vulkan/Dx12/Metal/GL), runtime renderer/vsync switching, SDL3 audio output, offscreen readback; effects shaders pending |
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
  (ioctls/mmap), the wgpu backend (a single raw-window-handle block for SDL3
  surface creation, with drop order enforced by fields) and the C ABI crate.
  `unsafe_op_in_unsafe_fn` is denied everywhere.
- No global allocator, no `static mut`, no locks in the core; the optional
  `parallel` layer relies on `std::thread::scope` and disjoint slices.
- Every exported C function validates pointers and catches panics, so unwinding
  never crosses the FFI boundary.
- Consoles are reached through the freestanding core plus the C ABI: a thin
  C/C++ shell built with the official SDK (under NDA) drives the host or
  implements `Video`/`VideoDriver` over the same `Frame`.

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
