# Targets and Portability Strategy

Phoenix is one library with one application-facing API. Everything
platform-specific lives behind the contracts in `phoenix-backend` (shell,
renderer, audio) and `phoenix-core::jobs::Executor`. This page maps the target
landscape and the constraints each class imposes.

## Two target tiers

| Tier | Examples | Core build | Standard library | Integration |
| --- | --- | --- | --- | --- |
| **1 — Hosted** | PC (Linux/Windows/macOS), Android, Steam Deck, modern console SDKs | `phoenix-core` default features | `std` allowed in host/backends | Rust crates in this workspace or C ABI |
| **2 — Freestanding / custom** | PS2, PS3, PSP/PS1 (future), bare-metal | `phoenix-core` with `default-features = false` | No `std` | Shell built with the platform SDK, consuming `libphoenix_ffi` or `Frame`/`VideoDriver` |

The same `App` (`update` + `draw`), the same `DrawList`/`Frame` contract and
the same math/audio/input modules run in both tiers. Only shells, renderers
and executors differ.

## Target matrix

| Target | Tier | Shell | Renderer(s) | Executor | Key constraints |
| --- | --- | --- | --- | --- | --- |
| Linux / Windows / macOS | 1 | SDL3 (bundled source build) | **wgpu 31** (`Vulkan`, `WgpuGl`; `Dx12` on Windows, `Metal` on macOS), `Software` via the SDL3 CPU presenter, headless `Software`/`Null`; planned dedicated OpenGL SDL3 renderer | `ThreadExecutor` (Rayon) | Window, input, SDL3 audio, `Effect` shaders via naga; desktop GPUs or CPU fallback |
| Android | 1 | NDK / `android-activity` | Vulkan, GLES | `ThreadExecutor` or Android pool | Activity lifecycle, touch, AAudio, thermal limits |
| Headless / CI | 1 | in-memory | Software, Null | `ThreadExecutor` or `SerialExecutor` | Deterministic captures, PPM output |
| Linux framebuffer | 1 | `/dev/fb0` | Software | `SerialExecutor` or Rayon | No window system; input via evdev later |
| **PS3** (Cell BE) | 2 | PSL1GHT or official SDK shell (C/C++) | RSX GPU (RSXGL/PSGL or custom), Software fallback | Cell executor: PPE threads + SPE kernels via DMA/C ABI | **Big-endian**, PPE + 6 usable SPEs with 256 KiB local store each, 256 MiB XDR + 256 MiB GDDR3, explicit DMA |
| **PS2** (EE + GS) | 2 | ps2sdk / official SDK shell (C/C++) | `phoenix-gs` (GS packets + VU1 microcode + DMA; see [`PS2_GS_DRIVER.md`](PS2_GS_DRIVER.md)), Software fallback | `SerialExecutor` + VU0/VU1/DMA offload in shell | **Single EE core** (MIPS R5900), VU0/VU1 vector units, 32 MiB RDRAM, **little-endian**, 16-byte DMA alignment, no shader model |
| PS5 | 2 | Official SDK shell (C/C++, NDA) | GNM / GNMX | SDK thread/job pool | NDA toolchain, certification |
| Switch | 2 | Official SDK shell (C/C++, NDA) | NVN | SDK threads | NDA toolchain, memory budget |
| Xbox | 2 | GDK / UWP shell (C/C++) | D3D12 | SDK thread pool | Certification |

PSP (single core + Media Engine + GE) and PS1 are future Tier 2 candidates
that follow the same pattern: freestanding core, software or custom renderer,
serial executor plus hardware offload.

## Rules that make "same code, any platform" hold

1. **The core never assumes an OS.** No filesystem, no `std`, no global
   allocator, no threads, no libm. Memory comes from explicit `Allocator`s
   (per-frame arenas, level arenas). Console shells provide the arena.
2. **No hidden endianness assumptions.** PS2 is little-endian; PS3 Cell is
   big-endian. Baked asset formats, save data and network payloads must be
   encoded/decoded explicitly (fixed little-endian by convention), never by
   `memcpy` of native structs. `#[repr(C)]` types are only for in-memory FFI,
   not for on-disk layouts.
3. **Alignment and DMA are explicit.** PS2 VU/GS and PS3 SPE DMA need
   16-byte-aligned buffers and transfers; renderers for those targets own
   their staging buffers and use the same `Frame`/`DrawList` data.
4. **Parallelism is an executor, not a thread API.** App/renderer code calls
   `Executor::for_each_chunk` with deterministic chunk sizes. PC/Android use
   the persistent Rayon pool; PS2 runs `SerialExecutor` and offloads hot loops
   to VU microcode; PS3 shells map chunks to PPE threads and SPE kernels.
5. **Renderers are replaceable.** The engine records triangles/state into
   `Frame`; the target renderer decides how to draw it (GS packets, RSX
   shaders, GNM/NVN pipelines, GL/Vulkan/D3D12/Metal, CPU rasterizer).
6. **Shells own platform-specific code.** Window/event loop, devkit init,
   audio device, save storage and lifecycle stay in the shell crate outside
   the core. The shell implements the `phoenix-backend` contracts and injects
   its `Executor` into `Host`.
7. **C ABI is the stable seam.** Tier 2 shells link `libphoenix_ffi`
   (`staticlib`), call `phx_host_*`, receive `update`/`draw` callbacks and
   either draw through `phx_draw_*` or implement `VideoDriver`/renderer over
   `Frame` directly.
8. **Native code lives in audited kernel islands.** SIMD, assembly and console
   microcode sit behind safe kernel signatures with scalar references and
   bit-exact tests (ADR 0003); portable crates never contain inline assembly or
   raw hardware access. PS2/PS3/PSP microcode blobs are built by the platform
   toolchain and loaded through validated wrappers.

## Why this is stronger than Vigia for retro consoles

- Vigia's core is already freestanding (a great base), but its parallelism is
  `std::thread::scope` and its platform crate couples SDL3 + GL/software.
- Phoenix keeps the freestanding core, adds a deterministic executor
  abstraction usable from `no_std` to Cell/PS2, and separates shell from
  renderer so GS/RSX/GNM/NVN/Vulkan/D3D12 are peers rather than branches
  inside a platform crate.
- The host, umbrella crate, renderer catalog and C ABI give one application
  source tree across tiers, with CI proving the core still builds for
  bare-metal ARM (`thumbv7em-none-eabi`).
