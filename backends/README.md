# Backends

Each backend is a **crate** implementing the small traits of `phoenix-backend`
(`Video`, `Audio`, `AudioFactory`), wired through a feature in the registry
crate `phoenix-backends`. There are no runtime plugins: a binary only contains
the backends compiled into it, which keeps the core `no_std`, binaries small
and the process free of `dlopen`.

A backend can expose **several renderers**. It lists them in
`Video::supported_renderers()`, reports the active one with `Video::renderer()`
and can switch at runtime with `Video::set_renderer()`. The registry exposes
compiled capabilities through `renderers(kind)`, `supports_renderer()`,
`catalog()` and `available()`, and `open_video_with(kind, renderer, cfg)`
selects the renderer when opening.

| Crate | Kind | Runtime renderers | State |
| --- | --- | --- | --- |
| `phoenix-backend-headless` | `Headless` | `Software`, `Null` | Complete (CI, tests, sandbox) |
| `phoenix-backend-fb` | `Framebuffer` | `Software` | Ported from Vigia (`/dev/fb0`) |
| `phoenix-backend-wgpu` | `Wgpu` | `Vulkan`, `WgpuGl` (+ `Dx12` on Windows, `Metal` on macOS) | Available now for PC: SDL3 window/input + wgpu 31 + `WgpuOffscreen` readback; effects/audio pending |
| `phoenix-backend-sdl3` (planned) | `Sdl3` | `OpenGl`, `Software` | Dedicated SDL3 OpenGL/software backend |
| `phoenix-backend-sdl2` (planned) | `Sdl2` | `Software` | Legacy PCs |
| `phoenix-backend-android` (planned) | `Android` | `Vulkan`, `Gles` | Mobile |
| `phoenix-backend-ps5` (planned) | `Ps5` | `Gnm` | Console (NDA) |
| `phoenix-backend-switch` (planned) | `Switch` | `Nvn` | Console (NDA) |
| `phoenix-backend-xbox` (planned) | `Xbox` | `Dx12` | Console |

The planned catalog per kind lives in `Kind::renderers()`. The compiled truth
comes from the registry: `phoenix_backends::renderers(kind)` returns an empty
slice for backends not compiled into the binary.

Enable the PC wgpu backend with the `wgpu` feature (registry, host, umbrella
and sandbox all forward it) and try it with:

```sh
cargo xtask sandbox-wgpu       # opens a real SDL3 window using wgpu
cargo xtask sandbox-wgpu 60    # renders 60 frames and exits
```

Backends live in `backends/`; the host contract is `crates/phoenix-backend` and
the registry is `crates/phoenix-backends`. See
[`docs/ARCHITECTURE.md`](../docs/ARCHITECTURE.md) for the step-by-step guide to
adding one.
