//! Phoenix Demo: the smallest possible application built **only** on the
//! `phoenix` library crate (the same crate any app or game depends on).
//!
//! Default run uses the headless shell + software renderer (deterministic,
//! 3 frames) and writes `target/demo.ppm`. Try another compiled shell with:
//!
//! ```text
//! cargo run -p phoenix-demo --features fb -- fb
//! cargo run -p phoenix-demo --features wgpu -- sdl3 60
//! cargo run -p phoenix-demo --features wgpu -- sdl3 60 software
//! ```

use std::io::Write;
use std::path::Path;

use phoenix::backends;
use phoenix::prelude::*;

#[derive(Default)]
struct DemoApp {
    updates: u32,
    frames: Vec<u64>,
}

impl App for DemoApp {
    fn update(&mut self, ctx: &FrameCtx<'_>) {
        self.updates += 1;
        self.frames.push(ctx.frame);
        if ctx.input.key_pressed(ctx.previous, Key::Escape) {
            // A real app would change its own state here; the host stops on
            // `input.quit_requested` coming from the shell.
        }
    }

    fn draw(&mut self, dl: &mut DrawList<'_>, ctx: &FrameCtx<'_>) {
        let (w, h) = (dl.size().x, dl.size().y);

        // Background.
        dl.rect(rect(0.0, 0.0, w, h), Color::hex("#101820"));
        // Animated marker: moves with the frame index.
        let x = 40.0 + (ctx.frame as f32) * 30.0;
        dl.rect(rect(x, 60.0, 40.0, 40.0), rgba(1.0, 0.478, 0.102, 1.0));
        // Static corner block and horizon line.
        dl.rect(rect(20.0, 20.0, 20.0, 20.0), rgb(0.2, 0.8, 0.4));
        dl.line(
            v2(10.0, 160.0),
            v2(w - 10.0, 160.0),
            2.0,
            Color::WHITE,
            true,
        );
    }
}

fn write_ppm(path: &Path, px: &[u32], w: u32, h: u32) -> std::io::Result<()> {
    let (w, h) = (w as usize, h as usize);
    let file = std::fs::File::create(path)?;
    let mut out = std::io::BufWriter::new(file);
    write!(out, "P6\n{w} {h}\n255\n")?;
    let mut rgb = Vec::with_capacity(w * h * 3);
    for p in &px[..w * h] {
        rgb.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8]);
    }
    out.write_all(&rgb)?;
    out.flush()
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let shell_kind: ShellKind = args
        .next()
        .unwrap_or_else(|| "headless".to_owned())
        .parse()?;
    let frames: Option<u64> = args.next().and_then(|value| value.parse().ok());
    let renderer: Option<Renderer> = args
        .next()
        .map(|value| value.parse())
        .transpose()
        .map_err(|error| format!("renderer: {error}"))?;

    let mut window = WindowConfig::new("Phoenix Demo", (320.0, 180.0));
    // Windowed backends scale the 320x180 logical canvas to a 3x window.
    window.width = 960;
    window.height = 540;

    let mut config = HostConfig::new(shell_kind, window).with_arena_bytes(1 << 20);
    if let Some(renderer) = renderer {
        config = config.with_renderer(renderer);
    }
    let max_frames = match frames {
        Some(count) => Some(count),
        None if shell_kind == ShellKind::Headless => Some(3),
        None => None,
    };
    if let Some(count) = max_frames {
        config = config.with_max_frames(count);
    }

    let mut host = Host::new(config)?;
    let mut app = DemoApp::default();

    println!(
        "Phoenix {} | shell={} ({}) | surface={:?}",
        env!("CARGO_PKG_VERSION"),
        shell_kind,
        host.shell().title(),
        host.shell().size()
    );
    for entry in backends::catalog() {
        let renderers: Vec<&str> = entry.renderers.iter().map(|r| r.id()).collect();
        println!("  shell {} -> renderers {renderers:?}", entry.shell);
    }
    let supported: Vec<&str> = host
        .supported_renderers()
        .iter()
        .map(|renderer| renderer.id())
        .collect();
    println!(
        "active renderer: {} (supported: {supported:?})",
        host.renderer()
    );

    while host.running() {
        host.step(&mut app, 1.0 / 60.0)?;
    }

    println!(
        "updates={} frames={} elapsed={:.4}s",
        app.updates,
        host.frame(),
        host.elapsed_seconds()
    );

    if let Some((px, w, h)) = host.capture() {
        let out = Path::new("target/demo.ppm");
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent)?;
        }
        write_ppm(out, &px, w, h)?;
        println!("captured {w}x{h} frame -> {}", out.display());
    }

    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("demo error: {error}");
        std::process::exit(1);
    }
}
