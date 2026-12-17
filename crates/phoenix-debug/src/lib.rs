//! Phoenix in-game developer menu.
//!
//! Press **F1** to open. Up/Down select a row, Left/Right change it, Enter
//! applies, Esc closes. The overlay is drawn into the game's normal
//! [`DrawList`], so it works on every Phoenix renderer (software, wgpu,
//! headless captures, console drivers) without any OS window or imgui.
//!
//! ```ignore
//! let mut dev = DevMenu::new(&[ShellKind::Sdl3], ShellKind::Sdl3, Renderer::Vulkan)
//!     .with_renderers(host.supported_renderers());
//! // each frame, before the game update:
//! let action = dev.update(ctx.input, ctx.previous);
//! let mut game_input = *ctx.input;
//! if dev.blocks_input() {
//!     dev.consume(&mut game_input);
//! }
//! // draw the game, then the overlay:
//! dev.stats = DevStats { fps, frame_ms, triangles, batches };
//! dev.draw(dl, (320.0, 240.0));
//! // apply `action` to the host (renderer, fullscreen, vsync...).
//! ```

use font8x8::UnicodeFonts;
use phoenix_backend::{Renderer, ShellKind};
use phoenix_core::color::{rgb, rgba, Color};
use phoenix_core::geom::{rect, v2, Xform};
use phoenix_core::gfx::{DrawList, Format, Texture};
use phoenix_core::input::{Input, Key, KEY_COUNT, PADS};

/// What the menu asks the game/host to change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DevAction {
    None,
    Shell(ShellKind),
    Renderer(Renderer),
    Fullscreen(bool),
    Vsync(bool),
}

/// Numbers the game can show in the stats panel.
#[derive(Clone, Copy, Debug, Default)]
pub struct DevStats {
    pub fps: f32,
    pub frame_ms: f32,
    pub triangles: usize,
    pub batches: usize,
}

/// Current menu settings (kept in sync with the host by the game).
#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub shell: ShellKind,
    pub renderer: Renderer,
    pub fullscreen: bool,
    pub vsync: bool,
}

/// Glyph cell in the atlas: an 8x8 glyph centered in a 16x16 cell, so
/// bilinear filtering never samples a neighbouring glyph (no rectangular
/// bleed around letters).
const CELL: usize = 16;
const PAD: usize = 4;
const FONT_W: usize = 16 * CELL;
const FONT_H: usize = 6 * CELL;
const ROWS: usize = 6;

/// 8x8 bitmap font atlas (ASCII 32..127), leaked: the texture is `'static`.
struct Font {
    tex: &'static Texture<'static>,
}

impl Font {
    fn new() -> Font {
        let mut data = vec![0u8; FONT_W * FONT_H * 4];
        for code in 32u8..127 {
            let idx = (code - 32) as usize;
            let (cx, cy) = ((idx % 16) * CELL, (idx / 16) * CELL);
            let Some(glyph) = font8x8::BASIC_FONTS.get(code as char) else {
                continue;
            };
            for (y, row) in glyph.iter().enumerate() {
                for x in 0..8 {
                    if row & (1 << x) != 0 {
                        let o = ((cy + PAD + y) * FONT_W + cx + PAD + x) * 4;
                        data[o..o + 4].copy_from_slice(&[255, 255, 255, 255]);
                    }
                }
            }
        }
        let data: &'static [u8] = Box::leak(data.into_boxed_slice());
        let tex = Texture::new(FONT_W as u16, FONT_H as u16, Format::Rgba8Premul, data);
        Font {
            tex: Box::leak(Box::new(tex)),
        }
    }

    fn text(&self, dl: &mut DrawList<'_>, s: &str, x: f32, y: f32, k: f32, color: Color) -> f32 {
        let mut px = x;
        for b in s.bytes() {
            let code = if (32..127).contains(&b) { b } else { b'?' };
            let idx = (code - 32) as usize;
            let (cx, cy) = ((idx % 16) * CELL, (idx / 16) * CELL);
            dl.image(
                self.tex,
                rect(cx as f32, cy as f32, CELL as f32, CELL as f32),
                Xform::translation(v2(px - PAD as f32 * k, y - PAD as f32 * k)),
                v2(CELL as f32 * k, CELL as f32 * k),
                color,
            );
            px += 8.0 * k;
        }
        px
    }

    fn width(s: &str, k: f32) -> f32 {
        s.len() as f32 * 8.0 * k
    }
}

/// The F1 developer overlay.
pub struct DevMenu {
    font: Font,
    pub open: bool,
    select: usize,
    available: &'static [ShellKind],
    renderers: Option<&'static [Renderer]>,
    pub settings: Settings,
    pub stats: DevStats,
    pub show_stats: bool,
    t: f32,
    toast: Option<(&'static str, f32)>,
}

impl DevMenu {
    /// Creates the menu. `available` lists switchable shells; `shell` and
    /// `renderer` are the initial values. By default renderer choices come
    /// from the planned `ShellKind::renderers()` catalog; use
    /// [`with_renderers`](Self::with_renderers) to pass the compiled
    /// capabilities (`Host::supported_renderers()`).
    pub fn new(available: &'static [ShellKind], shell: ShellKind, renderer: Renderer) -> DevMenu {
        DevMenu {
            font: Font::new(),
            open: false,
            select: 0,
            available,
            renderers: None,
            settings: Settings {
                shell,
                renderer,
                fullscreen: false,
                vsync: true,
            },
            stats: DevStats::default(),
            show_stats: true,
            t: 0.0,
            toast: None,
        }
    }

    /// Overrides the renderer choices cycled by the RENDERER row.
    pub fn with_renderers(mut self, renderers: &'static [Renderer]) -> Self {
        self.renderers = Some(renderers);
        self
    }

    fn renderer_options(&self) -> &'static [Renderer] {
        self.renderers
            .unwrap_or_else(|| self.settings.shell.renderers())
    }

    pub fn blocks_input(&self) -> bool {
        self.open
    }

    pub fn tick(&mut self, dt: f32) {
        self.t += dt;
        if let Some((_, left)) = &mut self.toast {
            *left -= dt;
            if *left <= 0.0 {
                self.toast = None;
            }
        }
    }

    /// Shows a short message at the bottom (e.g. "renderer unavailable").
    pub fn toast(&mut self, message: &'static str) {
        self.toast = Some((message, 2.5));
    }

    /// Handles navigation for this frame and returns the action to apply.
    pub fn update(&mut self, input: &Input, before: &Input) -> DevAction {
        if input.key_pressed(before, Key::F1) {
            self.open = !self.open;
            self.select = 0;
            return DevAction::None;
        }
        if !self.open {
            return DevAction::None;
        }
        if input.key_pressed(before, Key::Escape) {
            self.open = false;
            return DevAction::None;
        }
        let up = input.key_pressed(before, Key::Up);
        let down = input.key_pressed(before, Key::Down);
        let left = input.key_pressed(before, Key::Left);
        let right = input.key_pressed(before, Key::Right);
        let enter = input.key_pressed(before, Key::Enter);
        if up {
            self.select = self.select.saturating_sub(1);
        }
        if down {
            self.select = (self.select + 1).min(ROWS - 1);
        }
        let step = left || right;
        match self.select {
            0 if step => {
                let i = self
                    .available
                    .iter()
                    .position(|k| *k == self.settings.shell)
                    .unwrap_or(0);
                let n = self.available.len().max(1);
                let j = if right { (i + 1) % n } else { (i + n - 1) % n };
                self.settings.shell = self.available[j];
                if self.renderers.is_none() {
                    let rs = self.settings.shell.renderers();
                    if !rs.contains(&self.settings.renderer) && !rs.is_empty() {
                        self.settings.renderer = rs[0];
                    }
                }
                return DevAction::Shell(self.settings.shell);
            }
            1 if step => {
                let rs = self.renderer_options();
                if rs.is_empty() {
                    return DevAction::None;
                }
                let i = rs
                    .iter()
                    .position(|r| *r == self.settings.renderer)
                    .unwrap_or(0);
                let n = rs.len();
                let j = if right { (i + 1) % n } else { (i + n - 1) % n };
                self.settings.renderer = rs[j];
                return DevAction::Renderer(self.settings.renderer);
            }
            2 if step || enter => {
                self.settings.fullscreen = !self.settings.fullscreen;
                return DevAction::Fullscreen(self.settings.fullscreen);
            }
            3 if step || enter => {
                self.settings.vsync = !self.settings.vsync;
                return DevAction::Vsync(self.settings.vsync);
            }
            4 if step || enter => {
                self.show_stats = !self.show_stats;
            }
            5 if enter || right => {
                self.open = false;
            }
            _ => {}
        }
        DevAction::None
    }

    /// Clears gameplay keys so moving in the menu does not hit notes.
    pub fn consume(&self, input: &mut Input) {
        if !self.open {
            return;
        }
        input.keys = [false; KEY_COUNT];
        input.buttons = [false; 3];
        input.pads = [0; PADS];
        input.wheel = 0.0;
    }

    /// Draws the overlay into the game's `DrawList` (no-op while closed).
    pub fn draw(&self, dl: &mut DrawList<'_>, screen: (f32, f32)) {
        if !self.open {
            return;
        }
        let (w, h) = screen;
        let k = (w / 640.0).clamp(1.0, 2.0);
        let row_h = 9.0 * k;
        let width = (w - 16.0).min(500.0 * k);
        let stats_h = if self.show_stats {
            row_h * 3.0 + 3.0 * k
        } else {
            0.0
        };
        let height = (18.0 * k + row_h * 6.0 + stats_h + 12.0 * k).min(h - 16.0);
        let x = (w - width) * 0.5;
        let y = (h - height) * 0.5;
        let panel = rect(x, y, width, height);
        dl.rect(rect(0.0, 0.0, w, h), rgba(0.0, 0.0, 0.0, 0.55));
        dl.rect(panel, rgba(0.02, 0.03, 0.05, 0.94));
        dl.rect(rect(x, y, width, 1.0 * k), rgb(0.2, 0.8, 1.0));
        let text = |dl: &mut DrawList, s: &str, tx: f32, ty: f32, c: Color| {
            self.font.text(dl, s, tx, ty, k, c);
        };
        let tx = x + 8.0 * k;
        let mut ty = y + 6.0 * k;
        text(dl, "PHOENIX DEV MENU", tx, ty, rgb(0.2, 0.85, 1.0));
        ty = y + 18.0 * k;

        let rows = [
            ("SHELL", self.settings.shell.id().to_uppercase()),
            ("RENDERER", self.settings.renderer.id().to_uppercase()),
            (
                "FULLSCREEN",
                if self.settings.fullscreen {
                    "ON"
                } else {
                    "OFF"
                }
                .to_string(),
            ),
            (
                "VSYNC",
                if self.settings.vsync { "ON" } else { "OFF" }.to_string(),
            ),
            (
                "STATS",
                if self.show_stats { "ON" } else { "OFF" }.to_string(),
            ),
            ("CLOSE", String::new()),
        ];
        for (i, (label, value)) in rows.iter().enumerate() {
            let selected = i == self.select;
            let c = if selected {
                rgb(1.0, 0.9, 0.25)
            } else {
                rgb(0.85, 0.87, 0.9)
            };
            if selected {
                dl.rect(
                    rect(tx - 4.0 * k, ty - 1.0 * k, width - 8.0 * k, row_h),
                    rgba(1.0, 0.9, 0.2, 0.12),
                );
            }
            text(dl, label, tx, ty, c);
            if !value.is_empty() {
                let vx = x + width - 10.0 * k - Font::width(value, k);
                text(dl, value, vx, ty, c);
            }
            ty += row_h;
        }

        if self.show_stats {
            ty += 3.0 * k;
            let stats = [
                format!(
                    "FPS {:.0}  FRAME {:.2} MS",
                    self.stats.fps, self.stats.frame_ms
                ),
                format!(
                    "TRIANGLES {}  BATCHES {}",
                    self.stats.triangles, self.stats.batches
                ),
                format!(
                    "SHELL {}  {}",
                    self.settings.shell.id(),
                    self.settings.renderer.id()
                ),
            ];
            for line in stats {
                text(dl, &line, tx, ty, rgb(0.6, 0.8, 0.9));
                ty += row_h;
            }
        }

        let help = if width < 420.0 {
            "F1 CLOSE  UP/DOWN  LEFT/RIGHT"
        } else {
            "F1 CLOSE  UP/DOWN SELECT  LEFT/RIGHT CHANGE"
        };
        let hx = x + (width - Font::width(help, k)) * 0.5;
        text(dl, help, hx, y + height - 9.0 * k, rgb(0.55, 0.6, 0.7));

        if let Some((msg, _)) = self.toast {
            let mx = x + (width - Font::width(msg, k)) * 0.5;
            text(dl, msg, mx, y + height - 19.0 * k, rgb(1.0, 0.6, 0.2));
        }
        let _ = self.t;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use phoenix_core::alloc::FixedBufferAllocator;
    use phoenix_core::gfx::soft::Target;

    #[test]
    fn f1_toggles_and_esc_closes() {
        let mut menu = DevMenu::new(&[ShellKind::Sdl3], ShellKind::Sdl3, Renderer::Vulkan)
            .with_renderers(&[Renderer::Vulkan, Renderer::WgpuGl]);
        let mut before = Input::default();
        let mut now = Input::default();
        now.keys[Key::F1 as usize] = true;
        menu.update(&now, &before);
        assert!(menu.open);
        before = now;
        now = Input::default();
        now.keys[Key::Escape as usize] = true;
        menu.update(&now, &before);
        assert!(!menu.open);
    }

    #[test]
    fn cycles_compiled_renderers_and_requests_actions() {
        let mut menu = DevMenu::new(&[ShellKind::Sdl3], ShellKind::Sdl3, Renderer::Vulkan)
            .with_renderers(&[Renderer::Vulkan, Renderer::WgpuGl]);
        menu.open = true;
        menu.select = 1;
        let before = Input::default();
        let mut now = Input::default();
        now.keys[Key::Right as usize] = true;
        assert_eq!(
            menu.update(&now, &before),
            DevAction::Renderer(Renderer::WgpuGl)
        );
        menu.select = 2;
        assert_eq!(menu.update(&now, &before), DevAction::Fullscreen(true));
        menu.select = 3;
        assert_eq!(menu.update(&now, &before), DevAction::Vsync(false));
    }

    #[test]
    fn draws_visible_overlay() {
        let mut mem = vec![0u8; 1 << 20];
        let fba = FixedBufferAllocator::new(&mut mem);
        let mut menu = DevMenu::new(&[ShellKind::Sdl3], ShellKind::Sdl3, Renderer::Vulkan);
        menu.open = true;
        let mut dl = DrawList::new(&fba, v2(320.0, 240.0));
        dl.rect(rect(0.0, 0.0, 320.0, 240.0), rgb(0.1, 0.2, 0.3));
        menu.stats = DevStats {
            fps: 60.0,
            frame_ms: 16.6,
            triangles: 42,
            batches: 3,
        };
        menu.draw(&mut dl, (320.0, 240.0));
        assert!(dl.indices().len() > 300);
        let mut px = vec![0u32; 320 * 240];
        let mut target = Target::new(&mut px, 320, 240);
        target.clear(Color::BLACK);
        target.render(&dl, &[]);
        assert!(px.iter().any(|p| *p != 0xff00_0000));
    }
}
