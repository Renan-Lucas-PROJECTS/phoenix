# ADR 0002 — Portable Execution Model (One Engine, Every Core)

- **Status:** Accepted and partially implemented (`phoenix-core::jobs`,
  `parallel::ThreadExecutor`, `soft::Target::render_with`, `Host<E>`)
- **Date:** 2026-12-17

## Context

Phoenix wants the same application code to run on:

- homogeneous multicore hosts (PC, Android, modern consoles) where using all
  cores smoothly is expected;
- heterogeneous consoles: PS3 Cell (one PPE + six SPEs, each with its own
  256 KiB local store and DMA), PS2 (single EE core plus VU0/VU1 vector units,
  GS, DMA, 32 MiB of RAM);
- targets with no OS threads at all.

Vigia's `parallel` module is `std`-only and creates scoped threads per call.
That is safe and deterministic for PC prototypes, but it cannot represent a
Cell SPE kernel, a persistent game-loop pool, or a PS2 path where "parallel"
means vector/DMA offload. The engine also needs the same *call sites* on all
targets without leaking `std` into the freestanding core.

## Decision

### 1. An `Executor` abstraction in the core

`phoenix-core::jobs` (always compiled, `no_std`, no allocator) defines:

- `Executor` — supplies `workers()` and executes `f(chunk_index, &mut [T])`
  for every chunk of `data.chunks_mut(chunk_size)`;
- `SerialExecutor` — runs every chunk in order on the calling core; always
  available and the reference implementation;
- `rows_per_band()` — deterministic row-aligned band sizing for renderers.

The trait is generic (static dispatch) and uses only `T: Send` and `F: Sync`,
so the compiler proves race freedom. The core never spawns threads, owns
global pools, or uses `unsafe` for scheduling.

### 2. Deterministic chunking

Chunk boundaries are defined solely by `chunk_size`; worker count never changes
which elements belong to which chunk or the chunk index. Results are therefore
identical (bit-for-bit) between `SerialExecutor`, a Rayon pool, or a Cell
executor, and tests can assert equality. Callers pick `chunk_size` for data
locality (rows for band rendering, jobs for task parallelism).

### 3. Hosts with `std` get a persistent pool

`phoenix_core::parallel::ThreadExecutor` (feature `parallel`) implements
`Executor` on a persistent Rayon pool. `phoenix-host` owns the executor
(`Host<E: Executor = DefaultExecutor>`; with feature `parallel` the default is
`ThreadExecutor`) and exposes it via `Host::executor()`/`executor_mut()`.
Consoles and tests inject their own executor with
`Host::with_backends_and_executor`.

### 4. Console executors live in the shell

- **PS3 (Cell):** the shell provides an executor that runs chunks on PPE
  threads and dispatches registered hot kernels to SPEs via DMA into local
  store, behind the same `Executor` API. SPE code is built with the platform
  SDK and exposed through the C ABI; generic Rust chunks still run on PPE.
- **PS2:** the shell provides a serial executor; vectorized inner loops are
  offloaded to VU0/VU1 microcode and DMA through the SDK, while the engine
  keeps the same data-parallel call sites.
- **PS5 / Switch / Xbox:** SDK thread pools or platform job systems implement
  `Executor` in the shell.
- **PC / Android:** `ThreadExecutor` (Rayon) by default.

### 5. Renderers consume the executor

`soft::Target::render_with(&dl, effects, &executor)` splits the framebuffer
into deterministic horizontal bands and hands them to any executor. The
existing `render_parallel_with(workers)` remains for compatibility (scoped
threads). GPU renderers will use the same executor for command recording and
asset uploads where applicable.

## Consequences

**Positive**

- One call site works from a single-core PS2 to a 16-thread desktop; targets
  choose only *where* chunks run.
- Deterministic output independent of worker count, enabling golden tests and
  replay.
- Core stays `no_std`; `std`/Rayon are confined to the optional `parallel`
  feature.
- PS2/PS3 offload can be introduced incrementally inside the shell executor
  without changing game code.

**Negative / cost**

- Heterogeneous kernels must be explicitly exposed to SPE/VU code (C ABI);
  they cannot be arbitrary Rust closures on those targets.
- A persistent pool holds threads for the host lifetime (expected for
  PC/Android; disabled when `parallel` is off).
- Scheduling *dependencies* between jobs (task graphs, frame phases) are not
  part of this ADR; a future scheduler will sit on top of `Executor`.

## Follow-ups

- Fixed-timestep update + interpolated render scheduler on top of the host.
- Frame task graph with phases (input, simulation, render recording, present)
  and priorities.
- Asset streaming/decoding jobs redistributed through the same executor.
- Profiling hooks to verify core utilization on each target.
