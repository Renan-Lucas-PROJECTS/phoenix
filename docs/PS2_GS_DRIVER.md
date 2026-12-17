# PS2 GS Driver — Design (`phoenix-gs`)

> **Status:** design document / RFC. No PS2 hardware code is in the workspace
> yet; this specifies the architecture, safety boundaries and measurable goals
> for a GS driver that outperforms GSkit-style drivers on PS2 homebrew while
> sharing the Phoenix `Frame`/`Renderer` contract.

## Goals

Build a GS renderer for the PS2 that is:

1. **Fast and predictable** — minimal EE time per frame, asynchronous DMA,
   VU1 doing the vertex work, no per-primitive EE bottlenecks.
2. **Memory-safe where it can be** — packet encoding, state tracking, VRAM
   allocation and batching are safe, host-testable Rust with no `unsafe`;
   only the tiny hardware access layer and the VU1/asm blobs are audited
   `unsafe` islands (ADR 0003).
3. **Explicit** — no hidden global state, no implicit register writes; VRAM,
   DMA chains and VU1 buffers have explicit owners and lifetimes (arenas).
4. **Portable at the engine boundary** — consumes the same `Frame`
   (`vertices`, `indices`, `batches`, `Effect`) as the software, OpenGL,
   Vulkan and console renderers. Games do not contain GS-specific code.
5. **Testable on the host** — GS packets and state changes are encoded as
   plain data structures in safe Rust and verified by a host-side decoder and
   golden-frame tests, before touching a PS2 or PCSX2.

## PS2 constraints the design embraces

| Resource | Reality | Consequence |
| --- | --- | --- |
| CPU | EE R5900, single core, 128-bit MMI | One main loop; `SerialExecutor`; offload hot work to VU0/VU1 and DMA |
| Vector units | VU0 (coprocessor) and VU1 (with its own micro/data memory) | Microcode kernels for vertex transform/lighting/clip + packet kick (`XGKICK`) |
| Main RAM | 32 MiB RDRAM | Per-frame arenas, double-buffered DMA chains, streaming textures, no hidden heap |
| GS VRAM | 4 MiB | Dedicated VRAM allocator with format/block/alignment rules; framebuffer + texture budget |
| DMA | 16-byte alignment, GIF path, chain mode | Packet chains in aligned main memory, kicked asynchronously; shell handles completion/vsync |
| Endianness | Little-endian | Explicit LE encoding in assets and packets (see `docs/TARGETS.md`) |
| Shading | No modern shader model | Fixed-function GS + programmable VU1 microcode for effects |

## Why GSkit-style drivers leave performance on the table

GSkit and similar homebrew libraries made PS2 graphics accessible, but their
structure has recurring costs:

- immediate-style C API where each draw call touches GS state and emits packets
  from the EE;
- state changes and texture binds interleaved with geometry, causing GIF/GS
  stalls and extra tags;
- ad-hoc VRAM use (fixed framebuffers, manual offsets, fragmentation);
- generic or fixed VU1 microcode that does more work than a given scene needs;
- global mutable state and `unsafe` spread across the library;
- little host-side testing of packet/state correctness.

Phoenix is not bound by that API shape: it receives a recorded `Frame` with
already-batched state (`Batch { texture, blend, effect, params, scissor }`) and
can plan the whole frame before touching the hardware.

## Architecture

```text
phoenix-core Frame (batches, vertices, indices, effects)
        │
        ▼
phoenix-gs (no_std, safe Rust — host-testable)
  ├── GsState        state shadow + dirty tracking, coalescing, sorting keys
  ├── GsPacket       GIF tags / GS register writes / primitives (bit-exact builders)
  ├── GsVram         4 MiB VRAM allocator (blocks, alignments, swizzle, double-buffer)
  ├── GsChain        double-buffered DMA chain builder (16-byte aligned, explicit fences)
  ├── GsBatch        converts Frame batches into GS packets / VU1 work
  └── Vu1Blob        safe ABI for uploading and running VU1 microcode + data
        │  (only boundary with hardware)
        ▼
gs-hw (audited unsafe island: volatile MMIO, DMA/GIF kick, GS CSR, interrupts)
        │
        ▼
PS2 shell (EE main loop, input, SPU2 audio, memory card, CDVD)
```

### 1. `GsPacket` — pure packet encoder (safe, host-tested)

- Typed builders for GIF tags (PATH1/PATH3), packed/reglist/image modes,
  GS registers (`PRIM`, `RGBAQ`, `ST`, `UV`, `FOG`, `XYZ2`, `XYZ3`, `TEX0_1`,
  `CLAMP_1`, `ALPHA_1`, `TEST_1`, `FRAME_1`, `ZBUF_1`, `BITBLTBUF`, `TRXPOS`,
  `TRXDIR`, `SIGNAL`, `FINISH`, ...), and primitives (point, line, triangle,
  sprite, tri-strip, tri-fan, tri-list).
- All encoding happens with explicit bit shifts and little-endian byte writes;
  no `transmute`, no raw struct casting, no `unsafe`.
- A matching **host decoder** lives in tests and tooling: every packet emitted
  by the driver can be decoded back into a canonical `GsCommand` trace. Tests
  assert state deltas, alignment, tag sizes and primitive counts.

### 2. `GsVram` — explicit 4 MiB allocator

- Free-list/block allocator over the 4 MiB VRAM with format-aware alignment
  (PSMCT32/24/16, PSMT8/PSMT4, palettes, mip chains).
- Framebuffer ring (double/triple buffering) with explicit ownership; present
  flips only after the DMA chain signals completion.
- Textures are uploaded through `BITBLTBUF`/`TRXPOS`/`TRXDIR` transfers built by
  `GsPacket`; uploads are staged through aligned main-memory buffers and tied to
  fence tokens in `GsChain`.
- Budget accounting exposed to the engine (VRAM used/peak, texture evictions)
  for a dev overlay.

### 3. `GsChain` — asynchronous DMA chain

- Builds GIF DMA chains in 16-byte aligned main-memory arenas, double-buffered
  so the EE can record frame N+1 while the GS/DMA consumes frame N.
- Chain kicks go through `gs-hw`; completion is observed through GS `SIGNAL` /
  `FINISH` and the shell's vsync/interrupt handling.
- Explicit fence tokens make hazards impossible to miss: texture upload before
  first use, framebuffer draw before flip, VU1 microcode upload before kick.
- No blocking waits in the middle of the frame; the shell decides frame pacing.

### 4. `Vu1Blob` — VU1 microcode pipeline

- VU1 microcode (assembled with the PS2 toolchain, stored as a versioned blob)
  performs vertex transforms, lighting, fog, texture coordinate generation,
  clipping setup and emits primitives directly to the GS via `XGKICK`.
- The blob exposes a small ABI: input buffer (vertices/indices/constants),
  output/state memory layout, entry point and required data memory. A safe Rust
  wrapper validates sizes/alignment and uploads via VIF1 before dispatch.
- Multiple microcode variants can be registered (2D fast path, 3D lit, 3D
  unlit, sprite batch); `GsBatch` selects the cheapest one per batch/effect.
- VU1 code is built outside the workspace toolchain and validated by
  conformance scenes against the software renderer and PCSX2 captures.

### 5. `GsBatch` — Frame to GS planning

- Consumes Phoenix `Frame` batches: coalesces redundant state changes (texture,
  blend, scissor, effect), maps `Blend::{Mix, Add, Sub}` to GS alpha modes,
  maps `Effect` to VU1 microcode parameters, and chooses 2D sprite packets vs
  3D VU1 submission.
- 2D fast path: rectangles/sprites become GS sprite primitives with minimal
  register writes; ideal for HUDs and FNF-style games.
- 3D path: indexed triangle batches are packed into VU1 input buffers; the EE
  does not transform vertices.
- Alpha/blend correctness rules mirror the core renderer (`Mix`, `Add`, `Sub`)
  and are covered by golden tests.

### 6. PS2 shell and executor

- The PS2 shell is freestanding C/C++ (ps2sdk or official SDK) linking
  `phoenix-core` as a `staticlib` and/or the C ABI: EE main loop, controllers,
  SPU2 audio via `audio::Mixer`, memory card, CDVD, vsync.
- Executor: `SerialExecutor` in the core; hot kernels (raster fallback, audio
  mix, math) are offloaded to VU0/VU1/DMA microcode through the shell/kernel
  crate (ADR 0002, ADR 0003).
- Fallback renderer: the software rasterizer (`gfx::soft`) targeting the GS
  framebuffer path or a debug output, used for bring-up and reference tests.

## Why this can beat GSkit-style drivers — and how we prove it

"Better" is defined by measurements, not claims. The driver will ship with
benchmark scenes and a measurement harness:

| Metric | How measured | Target direction |
| --- | --- | --- |
| EE cycles per frame (CPU cost of recording/submitting) | EE `COP0` cycle counter / timer around frame phases | Lower than GSkit-style immediate submission on the same scenes |
| DMA/GIF bandwidth and chain size | Bytes and tags per frame, emulator logs | Fewer redundant state writes and tags; state coalescing measurable |
| GPU utilization / stalls | GS `CSR` busy/status + frame time on hardware/PCSX2 | Fewer waits; overlap of chain N with recording N+1 |
| VRAM footprint / fragmentation | `GsVram` accounting | Explicit, bounded; no ad-hoc offsets |
| Vertex processing | EE vs VU1 split | 3D transforms off the EE |
| Correctness | Golden frames vs software renderer/PCSX2, packet decoder tests | Deterministic traces; visual tolerance documented |
| Frame-time consistency | Frame time percentiles in stress scenes | Fewer spikes from stalls and sync points |

Representative scenes: (a) 2D rhythm-game HUD with hundreds of animated quads;
(b) 3D corridor with textured, lit triangles and fog; (c) dynamic texture
streaming. Results are recorded on PCSX2 and real PS2 hardware before any
"faster than GSkit" claim is published.

## Safety strategy

- **Safe by default:** `GsPacket`, `GsVram`, `GsChain` bookkeeping and
  `GsBatch` are safe Rust with no `unsafe`; they build and test on the host
  (including under Miri for the pure-data parts).
- **Audited hardware island:** `gs-hw` (volatile MMIO writes, DMA kick, GIF/GS
  control registers, cache/TLB maintenance, interrupt hooks) follows ADR 0003:
  safe functions wrapping small unsafe blocks with `// SAFETY:` comments.
- **Microcode as data:** VU1 blobs are versioned, size-checked, uploaded via a
  validated loader; they are never generated from untrusted data at build time.
- **No global mutable state:** framebuffer ring, chain arenas and VRAM allocator
  are owned explicitly by the renderer/host; lifetimes are checked by Rust or
  documented at the C ABI boundary.
- **C ABI stability:** the shell talks to the engine through the same `phx_*`
  surface used by other platforms.

## Implementation stages

1. **Host model** — `GsPacket` encoder + decoder, state coalescing tests,
   canonical traces for clear/rect/sprite/triangle; integrate as a stub
   `GsRenderer` behind a `ps2` feature that compiles on the host.
2. **2D on PCSX2** — clear, sprites, scissor, blend modes, double-buffered
   framebuffers; compare golden frames with the software renderer.
3. **VRAM + textures** — allocator, uploads with fence tokens, texture formats
   used by PS1/PS2-era assets (`Rgba8Premul`, `A8`, `Indexed8`).
4. **Async DMA chain** — double-buffered chains, `SIGNAL`/`FINISH` sync, vsync
   pacing in the shell.
5. **VU1 pipeline** — 3D vertex transform/lighting/fog microcode, `XGKICK`
   submission, multiple microcode variants.
6. **Benchmarks and tuning** — the metric harness above on PCSX2 + hardware.
7. **Generalize** — PS3 RSX/SPE and other console drivers reuse the same
   packet-planner / explicit-allocator / audited-hardware-island structure.
