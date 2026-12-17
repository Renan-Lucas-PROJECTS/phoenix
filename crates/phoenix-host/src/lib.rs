//! Phoenix Host: the portable runtime layer that composes a **shell** and a
//! **renderer** around the freestanding core and the game's [`App`]
//! (ADR 0001).
//!
//! * the shell ([`Shell`]) owns window/framebuffer, OS events, input polling,
//!   fullscreen and presentation of CPU pixels;
//! * the renderer ([`RendererInstance`]) consumes the recorded `Frame` and
//!   draws to the shell's surface (or an offscreen target);
//! * the host owns both — the renderer is declared before the shell so it is
//!   dropped first, which keeps raw-window-handle GPU surfaces valid — plus
//!   the per-frame arena, input snapshots, frame timing and the data-parallel
//!   executor.
//!
//! ```no_run
//! use phoenix_host::{App, FrameCtx, Host, HostConfig, ShellKind, WindowConfig};
//! use phoenix_core::color::Color;
//! use phoenix_core::geom::rect;
//! use phoenix_core::gfx::DrawList;
//!
//! struct Game;
//! impl App for Game {
//!     fn update(&mut self, _ctx: &FrameCtx<'_>) {}
//!     fn draw(&mut self, dl: &mut DrawList<'_>, _ctx: &FrameCtx<'_>) {
//!         let (w, h) = (dl.size().x, dl.size().y);
//!         dl.rect(rect(0.0, 0.0, w, h), Color::BLACK);
//!     }
//! }
//!
//! let config = HostConfig::new(ShellKind::Headless, WindowConfig::new("Game", (320.0, 180.0)))
//!     .with_max_frames(3);
//! let mut host = Host::new(config).unwrap();
//! host.run(&mut Game).unwrap();
//! ```

#![forbid(unsafe_code)]

use std::fmt;
use std::time::Instant;

use phoenix_backend::Config;
pub use phoenix_backend::{
    Config as WindowConfig, Effect, Renderer, RendererInstance, Shell, ShellKind,
};
use phoenix_core::alloc::FixedBufferAllocator;
use phoenix_core::geom::v2;
use phoenix_core::gfx::DrawList;
use phoenix_core::input::Input;
pub use phoenix_core::jobs::{Executor, SerialExecutor};

/// Default executor owned by [`Host`]: a persistent Rayon pool when the
/// `parallel` feature is enabled, otherwise the always-available serial one.
#[cfg(feature = "parallel")]
pub type DefaultExecutor = phoenix_core::parallel::ThreadExecutor;
/// Default executor owned by [`Host`] when the `parallel` feature is off.
#[cfg(not(feature = "parallel"))]
pub type DefaultExecutor = SerialExecutor;

/// Host configuration: shell + renderer choice, window config and runtime limits.
#[derive(Clone, Debug)]
pub struct HostConfig {
    /// Window/framebuffer/headless shell to open.
    pub shell: ShellKind,
    /// Renderer override; `None` picks the shell's default compatible renderer.
    pub renderer: Option<Renderer>,
    pub window: Config,
    /// Size of the per-frame arena in bytes (default: 4 MiB).
    pub arena_bytes: usize,
    /// Stop after this many frames (`None` = run until the shell asks to quit).
    pub max_frames: Option<u64>,
}

impl HostConfig {
    pub fn new(shell: ShellKind, window: Config) -> Self {
        HostConfig {
            shell,
            renderer: None,
            window,
            arena_bytes: 4 << 20,
            max_frames: None,
        }
    }

    pub fn with_renderer(mut self, renderer: Renderer) -> Self {
        self.renderer = Some(renderer);
        self
    }

    pub fn with_arena_bytes(mut self, bytes: usize) -> Self {
        self.arena_bytes = bytes;
        self
    }

    pub fn with_max_frames(mut self, frames: u64) -> Self {
        self.max_frames = Some(frames);
        self
    }
}

/// Errors raised by the host runtime.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostError {
    /// The shell or renderer failed to open, render or present, or the pair is
    /// not compatible/compiled in.
    Backend(String),
    /// The host or window configuration is invalid.
    InvalidConfig(&'static str),
}

impl fmt::Display for HostError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HostError::Backend(message) => write!(f, "backend error: {message}"),
            HostError::InvalidConfig(message) => write!(f, "invalid host config: {message}"),
        }
    }
}

impl std::error::Error for HostError {}

impl From<String> for HostError {
    fn from(message: String) -> Self {
        HostError::Backend(message)
    }
}

/// Read-only per-frame context handed to [`App::update`] and [`App::draw`].
pub struct FrameCtx<'a> {
    /// Input snapshot for the current frame.
    pub input: &'a Input,
    /// Input snapshot of the previous frame (use with `key_pressed`, `clicked`, ...).
    pub previous: &'a Input,
    /// Duration of the frame in seconds.
    pub delta_seconds: f32,
    /// Seconds elapsed before this frame started.
    pub elapsed_seconds: f32,
    /// Zero-based frame index.
    pub frame: u64,
}

/// A Phoenix game/app. Implement these two methods once and run on any
/// compatible shell + renderer combination.
pub trait App {
    /// Advances simulation state for this frame.
    fn update(&mut self, ctx: &FrameCtx<'_>);

    /// Records the frame into the allocator-backed [`DrawList`].
    fn draw(&mut self, dl: &mut DrawList<'_>, ctx: &FrameCtx<'_>);

    /// Per-pixel programs needed by `draw` for this frame.
    fn effects(&self) -> &[Effect] {
        &[]
    }
}

/// Owns the renderer, shell, input snapshots, per-frame arena, timing and the
/// data-parallel executor (`E`).
pub struct Host<E: Executor = DefaultExecutor> {
    // Drop order matters: the renderer may hold a native surface created from
    // the shell's window handles, so it must be dropped before the shell.
    renderer: Box<dyn RendererInstance>,
    shell: Box<dyn Shell>,
    config: HostConfig,
    input: Input,
    previous: Input,
    arena: Vec<u8>,
    executor: E,
    frame: u64,
    elapsed: f32,
    running: bool,
}

impl Host<DefaultExecutor> {
    /// Opens the configured shell and renderer through the `phoenix-backends`
    /// registry and composes them.
    pub fn new(config: HostConfig) -> Result<Self, HostError> {
        if config.arena_bytes == 0 {
            return Err(HostError::InvalidConfig(
                "arena_bytes must be greater than zero",
            ));
        }
        let shell = phoenix_backends::open_shell(config.shell, &config.window)?;
        Host::with_shell(shell, config)
    }

    /// Builds a host around an already-open shell, opening a compatible
    /// renderer through the registry.
    ///
    /// This is the integration point for platform shells that construct their
    /// shell directly (Android activity, console main loop, tests).
    pub fn with_shell(shell: Box<dyn Shell>, config: HostConfig) -> Result<Self, HostError> {
        if config.arena_bytes == 0 {
            return Err(HostError::InvalidConfig(
                "arena_bytes must be greater than zero",
            ));
        }
        let renderer_kind = config
            .renderer
            .unwrap_or_else(|| phoenix_backends::default_renderer(config.shell));
        let renderer = phoenix_backends::open_renderer(
            config.shell,
            renderer_kind,
            shell.as_ref(),
            &config.window,
        )
        .map_err(HostError::Backend)?;
        Ok(Host::with_backends_and_executor(
            shell,
            renderer,
            config,
            DefaultExecutor::default(),
        ))
    }
}

impl<E: Executor> Host<E> {
    /// Builds a host from an already-open shell and renderer using the default
    /// executor. Useful for tests and custom platforms that inject their own
    /// implementations of both contracts.
    pub fn with_backends(
        shell: Box<dyn Shell>,
        renderer: Box<dyn RendererInstance>,
        config: HostConfig,
    ) -> Self
    where
        E: Default,
    {
        Host::with_backends_and_executor(shell, renderer, config, E::default())
    }

    /// Builds a host from an already-open shell, renderer and custom executor.
    ///
    /// The caller must keep `shell` alive at least as long as `renderer`; the
    /// host stores both and drops the renderer first.
    pub fn with_backends_and_executor(
        shell: Box<dyn Shell>,
        renderer: Box<dyn RendererInstance>,
        config: HostConfig,
        executor: E,
    ) -> Self {
        let arena = vec![0u8; config.arena_bytes.max(1)];
        Host {
            renderer,
            shell,
            config,
            input: Input::default(),
            previous: Input::default(),
            arena,
            executor,
            frame: 0,
            elapsed: 0.0,
            running: true,
        }
    }

    /// The shell (window/framebuffer/headless) currently owned by the host.
    pub fn shell(&self) -> &dyn Shell {
        self.shell.as_ref()
    }

    /// Mutable access to the shell (fullscreen, title, ...).
    pub fn shell_mut(&mut self) -> &mut dyn Shell {
        self.shell.as_mut()
    }

    /// Executor used for data-parallel work on this host.
    pub fn executor(&self) -> &E {
        &self.executor
    }

    /// Mutable access to the host executor.
    pub fn executor_mut(&mut self) -> &mut E {
        &mut self.executor
    }

    pub fn running(&self) -> bool {
        self.running
    }

    /// Number of frames completed so far.
    pub fn frame(&self) -> u64 {
        self.frame
    }

    /// Seconds elapsed before the next frame.
    pub fn elapsed_seconds(&self) -> f32 {
        self.elapsed
    }

    pub fn config(&self) -> &HostConfig {
        &self.config
    }

    pub fn input(&self) -> &Input {
        &self.input
    }

    /// Mutable input, used by headless tests and platforms that inject input.
    pub fn input_mut(&mut self) -> &mut Input {
        &mut self.input
    }

    /// Reads the last rendered frame back, when the renderer supports capture.
    pub fn capture(&mut self) -> Option<(Vec<u32>, u32, u32)> {
        self.renderer.capture()
    }

    /// Renderer API currently in use by the renderer instance.
    pub fn renderer(&self) -> Renderer {
        self.renderer.renderer()
    }

    /// Renderers compatible with the configured shell in this binary.
    pub fn supported_renderers(&self) -> &'static [Renderer] {
        phoenix_backends::renderers_for(self.config.shell)
    }

    /// Replaces the renderer instance at runtime, keeping the shell/window.
    /// Returns an error and keeps the current renderer when the requested
    /// renderer is not compatible or fails to initialize.
    pub fn set_renderer(&mut self, renderer: Renderer) -> Result<(), HostError> {
        if !self.supported_renderers().contains(&renderer) {
            let supported: Vec<&'static str> = self
                .supported_renderers()
                .iter()
                .map(|candidate| candidate.id())
                .collect();
            let supported = if supported.is_empty() {
                "none".to_owned()
            } else {
                supported.join(", ")
            };
            return Err(HostError::Backend(format!(
                "renderer {renderer} is not supported by shell {} (supported: {supported})",
                self.config.shell
            )));
        }
        let new_renderer = phoenix_backends::open_renderer(
            self.config.shell,
            renderer,
            self.shell.as_ref(),
            &self.config.window,
        )
        .map_err(HostError::Backend)?;
        self.renderer = new_renderer;
        self.config.renderer = Some(renderer);
        Ok(())
    }

    /// Enables or disables vertical sync on the current renderer at runtime.
    pub fn set_vsync(&mut self, on: bool) -> Result<(), HostError> {
        self.renderer.set_vsync(on).map_err(HostError::Backend)
    }

    /// Runs exactly one frame with an explicit delta (deterministic loops,
    /// tests, console/platform callbacks that already own the clock).
    pub fn step<A: App>(&mut self, app: &mut A, delta_seconds: f32) -> Result<(), HostError> {
        if !self.running {
            return Ok(());
        }
        let delta_seconds = if delta_seconds.is_finite() && delta_seconds >= 0.0 {
            delta_seconds
        } else {
            0.0
        };

        // Shells mutate `input` in place (held keys stay set); `previous` keeps
        // the snapshot taken at the end of the last frame, like the
        // `before = input` step in Vigia's game loops.
        self.shell.poll(&mut self.input);
        if self.input.quit_requested {
            self.running = false;
            return Ok(());
        }

        let ctx = FrameCtx {
            input: &self.input,
            previous: &self.previous,
            delta_seconds,
            elapsed_seconds: self.elapsed,
            frame: self.frame,
        };
        app.update(&ctx);

        let logical = self.config.window.logical;
        let fba = FixedBufferAllocator::new(&mut self.arena);
        let mut dl = DrawList::new(&fba, v2(logical.0, logical.1));
        app.draw(&mut dl, &ctx);
        let frame = dl.frame();
        self.renderer
            .render(self.shell.as_mut(), &frame, app.effects())
            .map_err(HostError::Backend)?;
        self.renderer
            .present(self.shell.as_mut())
            .map_err(HostError::Backend)?;

        self.frame += 1;
        self.elapsed += delta_seconds;
        self.previous = self.input;
        if let Some(max) = self.config.max_frames {
            if self.frame >= max {
                self.running = false;
            }
        }
        Ok(())
    }

    /// Runs frames with a wall-clock delta until the app quits or `max_frames`
    /// is reached.
    pub fn run<A: App>(&mut self, app: &mut A) -> Result<(), HostError> {
        let mut last = Instant::now();
        while self.running {
            let now = Instant::now();
            let dt = now.duration_since(last).as_secs_f32().min(0.25);
            last = now;
            self.step(app, dt)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use phoenix_core::color::rgb;
    use phoenix_core::geom::rect;
    use phoenix_core::input::Key;

    #[derive(Default)]
    struct RectApp {
        updates: u32,
        draws: u32,
    }

    impl App for RectApp {
        fn update(&mut self, ctx: &FrameCtx<'_>) {
            assert_eq!(ctx.frame, u64::from(self.updates));
            self.updates += 1;
        }

        fn draw(&mut self, dl: &mut DrawList<'_>, _ctx: &FrameCtx<'_>) {
            self.draws += 1;
            let (w, h) = (dl.size().x, dl.size().y);
            dl.rect(rect(0.0, 0.0, w, h), rgb(0.0, 0.0, 0.0));
            dl.rect(rect(4.0, 4.0, 8.0, 8.0), rgb(1.0, 0.0, 0.0));
        }
    }

    fn headless_config(size: f32) -> HostConfig {
        HostConfig::new(
            ShellKind::Headless,
            WindowConfig::new("host-test", (size, size)),
        )
        .with_arena_bytes(1 << 14)
    }

    #[test]
    fn runs_frames_and_captures_pixels() {
        let mut host = Host::new(headless_config(16.0).with_max_frames(2)).expect("headless host");
        let mut app = RectApp::default();
        host.run(&mut app).expect("run");

        assert_eq!(app.updates, 2);
        assert_eq!(app.draws, 2);
        assert_eq!(host.frame(), 2);
        assert!(!host.running());

        let (px, w, h) = host.capture().expect("headless capture");
        assert_eq!((w, h), (16, 16));
        assert_eq!(px[8 * 16 + 8], 0xffff_0000);
        assert_eq!(px[0], 0xff00_0000);
    }

    #[test]
    fn edge_detection_uses_previous_snapshot() {
        struct EdgeApp {
            pressed: Vec<bool>,
        }
        impl App for EdgeApp {
            fn update(&mut self, ctx: &FrameCtx<'_>) {
                self.pressed
                    .push(ctx.input.key_pressed(ctx.previous, Key::Space));
            }
            fn draw(&mut self, _dl: &mut DrawList<'_>, _ctx: &FrameCtx<'_>) {}
        }

        let mut host = Host::new(headless_config(8.0)).expect("headless host");
        let mut app = EdgeApp {
            pressed: Vec::new(),
        };

        host.input_mut().keys[Key::Space as usize] = true;
        host.step(&mut app, 1.0 / 60.0).expect("frame 0");
        host.step(&mut app, 1.0 / 60.0).expect("frame 1");

        assert_eq!(app.pressed, vec![true, false]);
        assert_eq!(host.frame(), 2);
    }

    #[test]
    fn quit_request_stops_without_drawing() {
        let mut host = Host::new(headless_config(8.0)).expect("headless host");
        let mut app = RectApp::default();
        host.input_mut().quit_requested = true;
        host.step(&mut app, 0.016).expect("step");

        assert!(!host.running());
        assert_eq!(app.updates, 0);
        assert_eq!(app.draws, 0);

        host.step(&mut app, 0.016).expect("no-op after quit");
        assert_eq!(app.draws, 0);
    }

    #[test]
    fn switches_renderer_at_runtime() {
        let mut host = Host::new(headless_config(16.0)).expect("headless host");
        let mut app = RectApp::default();
        assert_eq!(host.renderer(), Renderer::Software);
        assert_eq!(
            host.supported_renderers(),
            &[Renderer::Software, Renderer::Null]
        );

        host.step(&mut app, 1.0 / 60.0).expect("software frame");
        let (px, _, _) = host.capture().expect("capture");
        assert_eq!(px[8 * 16 + 8], 0xffff_0000);

        host.set_renderer(Renderer::Null).expect("null renderer");
        assert_eq!(host.renderer(), Renderer::Null);
        host.step(&mut app, 1.0 / 60.0).expect("null frame");
        let (px, _, _) = host.capture().expect("capture");
        assert_eq!(px[8 * 16 + 8], 0);

        let error = host
            .set_renderer(Renderer::Vulkan)
            .expect_err("vulkan is rejected by headless shell");
        assert!(
            matches!(error, HostError::Backend(_)),
            "unexpected: {error:?}"
        );
        assert_eq!(host.renderer(), Renderer::Null);

        host.set_renderer(Renderer::Software)
            .expect("back to software");
        host.step(&mut app, 1.0 / 60.0).expect("software again");
        let (px, _, _) = host.capture().expect("capture");
        assert_eq!(px[8 * 16 + 8], 0xffff_0000);
    }

    #[test]
    fn rejects_zero_sized_arena() {
        let config = headless_config(8.0).with_arena_bytes(0);
        assert_eq!(
            Host::new(config).err(),
            Some(HostError::InvalidConfig(
                "arena_bytes must be greater than zero"
            ))
        );
    }

    #[test]
    fn set_vsync_reports_unsupported_on_headless_software() {
        let mut host = Host::new(headless_config(8.0)).expect("headless host");
        assert!(host.set_vsync(false).is_err());
    }
}
