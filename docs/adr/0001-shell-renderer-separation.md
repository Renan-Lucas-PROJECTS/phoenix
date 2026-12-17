# ADR 0001 — Separate Shells from Renderers

- **Status:** Accepted (implementation tracked in the roadmap)
- **Date:** 2026-12-17
- **Supersedes:** the backend-centric `Video` contract inherited from Vigia

## Context

In Vigia a backend bundles everything: `platform/pc` couples SDL3 with OpenGL
and software rendering, `backends/wgpu` brings its own window, and the SDL3
renderer is an enum inside the backend. Phoenix already exposes several
renderers per `Kind`, and `Video` gained `renderer()` / `set_renderer()`, but
the axis is still wrong: windowing and drawing are one object.

That becomes a wall as soon as the target list grows beyond PCs:

- a console shell (PS2 EE/GS, PS3 Cell/RSX, Switch NVN, PS5 GNM, Xbox D3D12)
  owns the OS, memory and event loop — it should not own engine rendering;
- the same `Frame` can go to software, OpenGL/GLES, Vulkan, D3D12, Metal, GNM
  or NVN;
- a renderer must be testable offscreen (headless CI, golden frames) without a
  window;
- duplicating "window + renderer" pairs for every combination does not scale.

## Decision

Split the host contract into two orthogonal axes:

1. **Shell / Surface** — owns the window or framebuffer, OS events, input
   polling, lifecycle (pause/resume, resize, fullscreen), presentation and
   timing. Examples: `Headless`, `Framebuffer`, `SDL3`, `Win32`,
   `X11/Wayland`, `Android`, `PS2`, `PS3`, `PS5`, `Switch`, `Xbox`.
2. **Renderer** — consumes recorded work (`Frame`, later `Scene3D`) and draws
   into a surface or an offscreen target. Examples: `Software`, `Null`,
   `OpenGl`, `Gles`, `Vulkan`, `Dx12`, `Metal`, `Gnm`, `Nvn`.

The host composes both:

```text
HostConfig { shell: ShellKind::Sdl3, renderer: Renderer::OpenGl, .. }
    -> Shell::open(config) -> Surface + Input + lifecycle
    -> Renderer::new(surface caps, config) -> ActiveRenderer
    -> per frame: surface.poll(input) -> App::update/draw -> renderer.draw(frame, surface) -> surface.present()
```

The registry exposes two catalogs (`shells()`, `renderers()`) plus a
compatibility check (`supports(shell, renderer)`), because some renderers
need a specific surface kind (Vulkan needs `VkSurfaceKHR`, OpenGL needs a GL
context, software needs only a pixel buffer). Renderers can also be created
with an offscreen target, independent of any shell.

The existing `Video` trait stays as a thin adapter until the refactor is
complete, so the headless, framebuffer, FFI smoke test and sandbox keep
working during the migration.

## Consequences

**Positive**

- N shells × M renderers with no duplicated backends.
- PS2/PS3/console shells only implement the OS/surface side; the engine
  renderers (software today; GNM/NVN/RSX/GS later) stay reusable.
- Renderers run offscreen in CI; golden-image tests do not need a display.
- `Host::set_renderer` has a natural boundary: tear down and rebuild only the
  renderer, keeping the shell and app state.
- The C ABI can stay stable while the Rust-side contract evolves.

**Negative / cost**

- `phoenix-backend`, `phoenix-backends`, `phoenix-host`, `phoenix-ffi`, the
  `phoenix` umbrella and the sandbox need one coordinated refactor.
- Renderer compatibility rules must be explicit (context creation, surface
  formats, sRGB, vsync).
- A small amount of adapter code bridges windowing details (resize, DPI,
  fullscreen) between shells and renderers.

## Migration plan

1. Introduce `Shell`/`Surface` and `Renderer` traits in `phoenix-backend`
   alongside `Video`; add compatibility metadata.
2. Move `Headless` and `Framebuffer` to the new traits; keep `Software` in
   `phoenix-core` and `Null` in core or a tiny renderer crate.
3. Update `phoenix-backends` with `shells()`, `renderers()`, `supports()`,
   then `phoenix-host` to compose them (including executor injection).
4. Port `backends/sdl3` as a shell and `renderers/opengl` as a renderer; wire
   `Sdl3 + OpenGl`, `Sdl3 + Software`, `Headless + Software/Null`.
5. Update `phoenix-ffi`, umbrella features, docs and tests.

Done when the same `App` runs on `Sdl3+OpenGl`, `Sdl3+Software` and
`Headless+Software/Null` and `cargo xtask ci` is green.
