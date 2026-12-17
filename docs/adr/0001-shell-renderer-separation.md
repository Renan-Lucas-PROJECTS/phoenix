# ADR 0001 — Separate Shells from Renderers

- **Status:** Accepted and implemented
- **Date:** 2026-12-17
- **Supersedes:** the backend-centric `Video` contract inherited from Vigia

## Context

In Vigia a backend bundles everything: `platform/pc` couples SDL3 with OpenGL
and software rendering, `backends/wgpu` brings its own window, and the SDL3
renderer is an enum inside the backend. That becomes a wall as soon as the
target list grows beyond PCs:

- a console shell (PS2 EE/GS, PS3 Cell/RSX, Switch NVN, PS5 GNM, Xbox D3D12)
  owns the OS, memory and event loop — it should not own engine rendering;
- the same `Frame` can go to software, OpenGL/GLES, Vulkan, D3D12, Metal, GNM
  or NVN;
- a renderer must be testable offscreen (headless CI, golden frames) without a
  window;
- duplicating "window + renderer" pairs for every combination does not scale.

## Decision

Split the host contract into two orthogonal axes:

1. **Shell** ([`phoenix_backend::Shell`]) — owns the window/framebuffer, OS
   events, input polling, lifecycle (fullscreen), presentation of CPU pixels
   (`present_pixels`) and raw window handles (`WindowHandles`) for GPU
   renderers. Identified by `ShellKind`.
2. **Renderer** ([`phoenix_backend::RendererInstance`]) — consumes recorded
   work (`Frame`, `Effect`s) and draws into the shell's surface or an offscreen
   target. Identified by `Renderer`; exposes `renderer()`, `render()`,
   `present()`, `set_vsync()` and optional CPU `capture()`.

The host composes both and guarantees drop order (renderer before shell, so a
GPU surface never outlives its window):

```text
HostConfig { shell: ShellKind::Sdl3, renderer: Some(Renderer::Vulkan), .. }
    -> open_shell(shell, cfg) -> Box<dyn Shell>
    -> open_renderer(shell, renderer, &shell, cfg) -> Box<dyn RendererInstance>
    -> per frame: shell.poll(input) -> App::update/draw -> Frame
       -> renderer.render(shell, frame, effects) -> renderer.present(shell)
```

The registry (`phoenix-backends`) exposes independent catalogs:

- `shells()` and `renderers()` — compiled shells and renderer APIs;
- `renderers_for(shell)` / `supports(shell, renderer)` / `default_renderer(shell)`
  — compatibility, filtered by what is compiled in this binary;
- `catalog()` — every compiled shell with its compatible renderers;
- `open_shell()`, `open_renderer()`, `open_audio(shell, ...)` — constructors.

The old monolithic `Video` trait was removed; `phoenix-host`, `phoenix-ffi`,
the `phoenix` umbrella, `phoenix-debug`, `phoenix-demo` and the separate FNF
game were migrated to the shell/renderer split.

## Implemented layout

| Axis | Crate | Identities / capabilities |
| --- | --- | --- |
| Shell | `phoenix-shell-headless` (`backends/headless`) | `Headless` |
| Shell | `phoenix-shell-fb` (`backends/fb`) | `Framebuffer` (Linux `/dev/fb0`) |
| Shell | `phoenix-shell-sdl3` (`backends/sdl3`) | `Sdl3` (window, input, fullscreen, raw handles, SDL3 audio) |
| Renderer | `phoenix-renderer-software` (`renderers/software`) | `Software`, `Null` |
| Renderer | `phoenix-renderer-wgpu` (`renderers/wgpu`) | `Vulkan`, `WgpuGl` (+ `Dx12` on Windows, `Metal` on macOS) for windowed shells; `WgpuOffscreen` for GPU tests |

Compatibility matrix compiled today: `Headless → {Software, Null}`,
`Framebuffer → {Software}`, `Sdl3 → wgpu renderer APIs`. Planned shells
(`Win32`, `X11`, `Wayland`, `Android`, `Ps2`, `Ps3`, `Ps5`, `Switch`, `Xbox`)
and renderers (`OpenGl`/`Gles` native, `Gs`, `Rsx`, `Gnm`, `Nvn`) are in the
catalog and reported as not compiled until their crates land.

## Consequences

**Positive**

- N shells × M renderers without duplicating backends; capabilities are
  explicit (`supports`, `renderers_for`).
- Console/Android shells only implement the OS/surface side; GPU renderers no
  longer depend on SDL (the wgpu renderer consumes raw window handles).
- Renderers run offscreen in CI (`WgpuOffscreen`; software renderer against a
  test shell).
- `Host::set_renderer` rebuilds only the renderer instance, keeping the shell
  and app state.

**Negative / cost**

- More crates and a compatibility matrix to maintain.
- Shells that want to display software frames need a CPU presenter
  (`present_pixels`); headless, framebuffer and SDL3 implement it today.

## Follow-ups

- Native `renderers/opengl` (OpenGL 3.3/GLES) and SDL3 gamepad coverage.
- `Win32`/`X11`/`Wayland` shells and a native OpenGL/GLES renderer.
- Android shell + Vulkan/GLES renderer; console shells (PS2 GS, PS3 RSX,
  PS5 GNM, Switch NVN, Xbox D3D12) behind the same traits and the C ABI.
