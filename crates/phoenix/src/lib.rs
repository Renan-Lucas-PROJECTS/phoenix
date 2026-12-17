#![forbid(unsafe_code)]
//! # Phoenix
//!
//! One crate ([`lib`], rlib) to build **applications and games** on Phoenix
//! Engine. It re-exports the freestanding core ([`phoenix_core`]) plus the
//! host runtime and backend layers behind a single dependency:
//!
//! * `phoenix::color`, `geom`, `input`, `math`, `alloc`, `mem`, ... — always
//!   available primitives from the core;
//! * `phoenix::gfx` (`DrawList`, `Frame`, `VideoDriver`, renderer por
//!   software), `phoenix::audio`, `ui`, `text`, `scene3d`, ... — opt-in core
//!   layers (`features = ["gfx", "audio", "ui", ...]`);
//! * [`Host`], [`App`] and [`FrameCtx`] — portable frame loop with arena per
//!   frame and renderer switching ([`Host::set_renderer`]);
//! * [`backend`] — the `Shell` / `RendererInstance` / `Audio` contracts;
//! * [`backends`] — the compiled registry (`shells()`, `catalog()`,
//!   `renderers_for(shell)`, `open_shell()`, `open_renderer()`).
//!
//! This is not game-only: an app is any type implementing [`App`] (a drawing
//! tool, a dashboard, a kiosk UI, an audio utility, a game...). For other
//! languages or console shells, `phoenix-ffi` exposes the C ABI.
//!
//! ```no_run
//! use phoenix::prelude::*;
//!
//! struct MyApp;
//!
//! impl App for MyApp {
//!     fn update(&mut self, _ctx: &FrameCtx<'_>) {}
//!
//!     fn draw(&mut self, dl: &mut DrawList<'_>, _ctx: &FrameCtx<'_>) {
//!         let (w, h) = (dl.size().x, dl.size().y);
//!         dl.rect(rect(0.0, 0.0, w, h), Color::hex("#101820"));
//!     }
//! }
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let config = HostConfig::new(ShellKind::Headless, WindowConfig::new("My App", (320.0, 180.0)))
//!     .with_max_frames(3);
//! let mut host = Host::new(config)?;
//! host.run(&mut MyApp)?;
//! # Ok(())
//! # }
//! ```

pub use phoenix_backend as backend;
pub use phoenix_backends as backends;
pub use phoenix_core::*;
#[cfg(feature = "debug")]
pub use phoenix_debug as debug;
pub use phoenix_host as host;

pub use phoenix_backend::{Renderer, ShellKind};
pub use phoenix_core::jobs::{Executor, SerialExecutor};
pub use phoenix_host::{App, FrameCtx, Host, HostConfig, HostError, WindowConfig};

/// Commonly used types for apps and games.
///
/// ```
/// use phoenix::prelude::*;
/// let _ = Color::hex("#ff7a1a");
/// let _ = rect(0.0, 0.0, 16.0, 16.0);
/// ```
pub mod prelude {
    pub use crate::backend::{Config, Renderer, RendererInstance, Shell, ShellKind};
    pub use crate::host::{App, FrameCtx, Host, HostConfig, WindowConfig};
    pub use phoenix_core::color::{rgb, rgba, Color};
    pub use phoenix_core::geom::{rect, v2};
    pub use phoenix_core::input::{Input, Key};
    pub use phoenix_core::jobs::{Executor, SerialExecutor};
    // `gfx` is always available through `phoenix-host` (the host owns the
    // per-frame `DrawList`), so the prelude can always export these.
    pub use phoenix_core::gfx::{DrawList, Effect, Frame, VideoDriver};
}
