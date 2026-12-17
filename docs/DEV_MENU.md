# Phoenix Dev Menu (F1)

`phoenix-debug` is Phoenix's in-game developer overlay, ported from Vigia's
`vigia-debug`. It is drawn into the game's normal `DrawList`, so it works on
every shell and renderer (software, wgpu, headless captures, console drivers)
without an OS window or an external UI library.

## Controls

| Key | Action |
| --- | --- |
| `F1` | Open/close the overlay |
| `Up` / `Down` | Select a row |
| `Left` / `Right` | Change the selected value |
| `Enter` | Apply / toggle |
| `Esc` | Close |

Rows: **Shell**, **Renderer**, **Fullscreen**, **Vsync**, **Stats**, **Close**.

While the menu is open, gameplay input can be cleared with
`DevMenu::consume(&mut input)` so navigating the menu does not hit notes or
move the player.

## Integration

Enable the umbrella feature (on by default):

```toml
phoenix = { path = "../phoenix-engine/crates/phoenix", features = ["wgpu", "debug"] }
```

```rust
use phoenix::debug::{DevAction, DevMenu, DevStats};

// once, after opening the host:
let mut dev = DevMenu::new(&[ShellKind::Sdl3], ShellKind::Sdl3, host.renderer())
    .with_renderers(host.supported_renderers());
dev.settings.fullscreen = fullscreen;
dev.open = open_at_start; // e.g. --dev-menu

// every frame, before the game's update:
dev.tick(dt);
let action = dev.update(ctx.input, ctx.previous);
let mut game_input = *ctx.input;
if dev.blocks_input() {
    dev.consume(&mut game_input);
}
game.update(&game_input, dt);

// while drawing:
game.draw(dl);
dev.stats = DevStats { fps, frame_ms, triangles, batches };
dev.draw(dl, (320.0, 240.0));

// after host.step(...), apply the returned action:
match action {
    DevAction::Renderer(r) => { let _ = host.set_renderer(r); }
    DevAction::Fullscreen(on) => { let _ = host.shell_mut().set_fullscreen(on); }
    DevAction::Vsync(on) => { let _ = host.set_vsync(on); }
    DevAction::Shell(_) => dev.toast("restart required for shell"),
    DevAction::None => {}
}
```

`DevMenu::new` lists the planned `ShellKind::renderers()` catalog by default; pass
`with_renderers(host.supported_renderers())` to cycle only what the current
binary/OS really supports. Unsupported actions are reported with a toast by
the game/host.

## Used by

- `apps/demo` (optional)
- **Phoenix FNF** (`phoenix-fnf`), where F1 opens the overlay during gameplay
  and menus, with stats, renderer (Vulkan ↔ WGPU-GL ↔ Software), fullscreen
  and vsync.
