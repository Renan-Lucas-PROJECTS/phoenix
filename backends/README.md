# Shells and renderers

Phoenix splits platform code into two orthogonal crates (ADR 0001):

- **Shells** (`backends/`) own the window, framebuffer or headless surface, OS
  events, input polling, fullscreen, presentation of CPU pixels and raw window
  handles for GPU renderers. They implement `phoenix_backend::Shell`.
- **Renderers** (`renderers/`) consume the core `Frame` and draw into the
  shell's surface or an offscreen target. They implement
  `phoenix_backend::RendererInstance`.

The registry crate `phoenix-backends` compiles each one independently
(features `shell-*` and `renderer-*`, plus convenience sets `headless`, `fb`,
`wgpu`) and exposes two catalogs: `shells()` / `renderers_for(shell)` (plus
`supports`, `default_renderer`, `catalog`), and constructors `open_shell`,
`open_renderer`, `open_audio`. There are no runtime plugins: a binary only
contains what was compiled in.

| Crate | Kind | IDs | State |
| --- | --- | --- | --- |
| `phoenix-shell-headless` (`backends/headless`) | Shell | `Headless` | Complete (CI, tests, demo) |
| `phoenix-shell-fb` (`backends/fb`) | Shell | `Framebuffer` | Complete (Linux `/dev/fb0`) |
| `phoenix-shell-sdl3` (`backends/sdl3`) | Shell | `Sdl3` | Complete PC window/input/fullscreen + raw handles + CPU presenter + SDL3 audio |
| `phoenix-renderer-software` (`renderers/software`) | Renderer | `Software`, `Null` | Complete (CPU rasterizer + discard) |
| `phoenix-renderer-wgpu` (`renderers/wgpu`) | Renderer | `Vulkan`, `WgpuGl` (+ `Dx12` Windows, `Metal` macOS) | Complete for windowed shells + `WgpuOffscreen`; `Effect` shaders via naga |
| SDL3 OpenGL renderer (planned) | Renderer | `OpenGl` on `Sdl3` | Roadmap |
| Win32 / X11 / Wayland shells (planned) | Shell | `Win32`, `X11`, `Wayland` | Roadmap |
| Android / PS2 / PS3 / PS5 / Switch / Xbox shells + `Gles`, `Gs`, `Rsx`, `Gnm`, `Nvn` renderers | both | planned catalog | Roadmap (console SDKs under NDA) |

Compiled compatibility matrix today:

| Shell | Compatible renderers | Notes |
| --- | --- | --- |
| `Headless` | `Software`, `Null` | deterministic capture; `Null` zeroes the capture |
| `Framebuffer` | `Software` | `present_pixels` scales into the framebuffer |
| `Sdl3` | `Vulkan`, `WgpuGl` (+ `Dx12`/`Metal` per OS), `Software` | wgpu renderer creates its surface from `Shell::window_handles()`; `Software` uses the shell's `present_pixels` |

The planned catalog per shell lives in `ShellKind::renderers()`. The compiled
truth comes from the registry: `phoenix_backends::renderers_for(shell)` returns
an empty slice when the shell or a compatible renderer is not compiled in.

Enable the PC wgpu combination with the `wgpu` feature (registry, host, umbrella
and demo forward it) and try it with:

```sh
cargo xtask demo-wgpu               # SDL3 shell + wgpu renderer, real window
cargo xtask demo-wgpu 60            # renders 60 frames and exits
cargo xtask demo-wgpu 60 software   # SDL3 shell + CPU software renderer
cargo xtask demo                    # headless shell + software renderer
```

See [`docs/ARCHITECTURE.md`](../docs/ARCHITECTURE.md) and
[`docs/adr/0001-shell-renderer-separation.md`](../docs/adr/0001-shell-renderer-separation.md).
