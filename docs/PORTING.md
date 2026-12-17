# Porting Phoenix

The core (`phoenix-core`) does not open windows, does not read files and does
not know SDL, OpenGL, Vulkan, GS, GNM or the operating system. Porting Phoenix
to a target means choosing one of three boundaries:

1. **`Video`/`Audio` backend** (PC, Android, console with SDK): implement the
   traits from `phoenix-backend` in a crate under `backends/` and register it by
   feature in `phoenix-backends`. The `phoenix-host` handles the frame loop,
   arena, input snapshots and renderer switching.
2. **`VideoDriver`** (when the target only needs rasterization): implement
   `phoenix_core::gfx::VideoDriver` (`draw(&Frame, &[Effect])`, `present`). The
   software renderer (`gfx::soft::Target`) is already a reference
   implementation, and OpenGL/GLES/Vulkan/D3D12/Metal/GNM/NVN consume the same
   `Frame`.
3. **C/C++ shell through the C ABI** (consoles with proprietary SDKs under NDA,
   embedding engines, tools): link `libphoenix_ffi` (`staticlib`/`cdylib`) and
   use `phoenix.h` to create a host, receive `update`/`draw` callbacks and call
   `phx_draw_rect`/`phx_draw_line` — or expose the core symbols the shell needs.

## Target checklist

| Target | Threads | Video | State |
| --- | --- | --- | --- |
| Headless (CI/tests/sandbox) | `parallel` | `phoenix-backend-headless` | Works today |
| Linux framebuffer | `parallel` | `phoenix-backend-fb` (`/dev/fb0`) | Works today |
| PC SDL3 + OpenGL/software | `parallel` | `backends/sdl3` | Roadmap |
| PC wgpu (Vulkan/D3D12/Metal) | `parallel` | `backends/wgpu` | Roadmap |
| Android | `parallel` | NDK + Vulkan/GLES | Roadmap |
| WASM | serial | WebGL/WebGPU | Roadmap |
| PS5 / Switch / Xbox | per SDK | GNM / NVN / D3D12 via shell | Roadmap (NDA) |

## What each platform must provide

1. **Memory.** A `FixedBufferAllocator` (or a custom `Allocator`) over the
   frame arena; the game receives `&dyn Allocator` and the core has no global
   `malloc`. In `phoenix-host` the arena is a `Vec<u8>` reused every frame
   (`HostConfig::arena_bytes`).
2. **Input.** Fill `input::Input` once per frame (keys, gamepads, `stamps` for
   rhythm games, `Play` for FPS input, `quit_requested`). The `Host` keeps the
   previous snapshot so apps can use `key_pressed`/`clicked`.
3. **Video.** Hand the `gfx::Frame` (vertices, indices, batches) to
   `Video::render` or `VideoDriver::draw`. Reference implementations:
   `gfx::soft::Target` (CPU, serial or parallel bands), `HeadlessVideo`,
   `FbVideo`. In Vigia, `vigia-pc::gl` and `vigia-backend-wgpu` show the same
   contract on the GPU.
4. **Audio.** Call `Mixer::mix(&mut out)` from the device callback (or from the
   test harness clock in headless mode). `Mixer` is `no_std`, fixed-voice and
   thread-free; the device is the backend's `Audio`/`AudioFactory` trait.
5. **Time.** `Host::step(app, dt)` receives the delta from the shell
   (deterministic); `Host::run(app)` measures it with `Instant`.

## Rules

- The core (`alloc`, `mem`, `math`, `geom`, `color`, `input`) does not depend
  on `std`; features such as `gfx`, `audio`, `scene3d`, `text`, `ui` and `light`
  are opt-in.
- `unsafe` lives in the shell/backend (FFI) and in the audited cores of
  `alloc`/`mem` (plus `fb` for ioctl/mmap). In `phoenix-ffi`, every block has a
  `// SAFETY:` comment and every exported function catches panics.
- Game data (`Sound`, `Texture`, fonts) enters as `'static` or with whatever
  lifetime the host chooses; the core never copies it.
- The engine records commands; the host decides when and how to rasterize. That
  is what allows parallel bands, OpenGL/GLES/Vulkan, GS/GNM/NVN and headless
  capture to share the same game.

## Minimal portable app

```rust
use phoenix::prelude::*;

struct Game;

impl App for Game {
    fn update(&mut self, _ctx: &FrameCtx<'_>) {}
    fn draw(&mut self, dl: &mut DrawList<'_>, _ctx: &FrameCtx<'_>) {
        let (w, h) = (dl.size().x, dl.size().y);
        dl.rect(rect(0.0, 0.0, w, h), Color::BLACK);
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut host = Host::new(
        HostConfig::new(Kind::Headless, WindowConfig::new("Game", (320.0, 180.0)))
            .with_max_frames(3),
    )?;
    host.run(&mut Game)?;
    Ok(())
}
```

On a PC with SDL3 (once ported), switch `Kind::Headless` to `Kind::Sdl3`. On a
console or Android, the shell builds the concrete `Video` and calls
`Host::with_video(Box::new(video), config)`.
