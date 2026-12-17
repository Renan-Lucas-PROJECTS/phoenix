//! CPU renderers: the portable software rasterizer and the Null renderer.
//!
//! These are pure [`RendererInstance`]s: they know nothing about windows,
//! input or OS lifecycle. A frame is rasterized into an RGBA framebuffer at
//! the logical canvas size (`frame.size`) and handed to
//! [`Shell::present_pixels`], so the same renderer works with the headless
//! shell, the Linux framebuffer shell, the SDL3 window shell or any future
//! shell with a CPU presenter.

#![forbid(unsafe_code)]

use phoenix_backend::{Effect, Frame, Renderer, RendererInstance, Shell};
use phoenix_core::color::Color;
use phoenix_core::gfx::soft::Target;

#[cfg(feature = "parallel")]
type Executor = phoenix_core::parallel::ThreadExecutor;
#[cfg(not(feature = "parallel"))]
type Executor = phoenix_core::jobs::SerialExecutor;

/// Renderer APIs provided by this crate.
pub const SUPPORTED_RENDERERS: &[Renderer] = &[Renderer::Software, Renderer::Null];

/// Constructs a renderer instance for `Software` or `Null`.
pub fn open(renderer: Renderer) -> Result<Box<dyn RendererInstance>, String> {
    Ok(Box::new(SoftwareRenderer::new(renderer)?))
}

/// Software/Null renderer instance (no window dependency).
pub struct SoftwareRenderer {
    renderer: Renderer,
    px: Vec<u32>,
    width: usize,
    height: usize,
    executor: Executor,
}

impl SoftwareRenderer {
    pub fn new(renderer: Renderer) -> Result<Self, String> {
        if !SUPPORTED_RENDERERS.contains(&renderer) {
            return Err(format!(
                "software renderer crate does not support renderer {renderer} (supported: software, null)"
            ));
        }
        #[cfg(feature = "parallel")]
        let executor = Executor::new();
        #[cfg(not(feature = "parallel"))]
        let executor = Executor;
        Ok(Self {
            renderer,
            px: Vec::new(),
            width: 0,
            height: 0,
            executor,
        })
    }
}

impl RendererInstance for SoftwareRenderer {
    fn renderer(&self) -> Renderer {
        self.renderer
    }

    fn render(
        &mut self,
        shell: &mut dyn Shell,
        frame: &Frame<'_, '_>,
        effects: &[Effect],
    ) -> Result<(), String> {
        let width = frame.size.x.round().max(1.0) as usize;
        let height = frame.size.y.round().max(1.0) as usize;
        if width != self.width || height != self.height {
            self.width = width;
            self.height = height;
            self.px.resize(width * height, 0);
        }
        if self.renderer == Renderer::Null {
            self.px.fill(0);
        } else {
            let mut target = Target::new(&mut self.px, width, height);
            target.clear(Color::BLACK);
            target.render_frame_with(frame, effects, &self.executor);
        }
        shell.present_pixels(&self.px, width as u32, height as u32)
    }

    fn capture(&mut self) -> Option<(Vec<u32>, u32, u32)> {
        if self.width == 0 || self.height == 0 {
            None
        } else {
            Some((self.px.clone(), self.width as u32, self.height as u32))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use phoenix_backend::{Config, Input, ShellKind};
    use phoenix_core::alloc::FixedBufferAllocator;
    use phoenix_core::color::rgb;
    use phoenix_core::geom::{rect, v2};
    use phoenix_core::gfx::DrawList;
    use phoenix_core::input::Input as CoreInput;

    struct TestShell {
        size: (u32, u32),
        presented: Option<(Vec<u32>, u32, u32)>,
    }

    impl Shell for TestShell {
        fn kind(&self) -> ShellKind {
            ShellKind::Headless
        }
        fn poll(&mut self, _input: &mut Input) {}
        fn size(&self) -> (u32, u32) {
            self.size
        }
        fn title(&self) -> &str {
            "test"
        }
        fn present_pixels(
            &mut self,
            pixels: &[u32],
            width: u32,
            height: u32,
        ) -> Result<(), String> {
            self.presented = Some((pixels.to_vec(), width, height));
            Ok(())
        }
    }

    fn shell(width: u32, height: u32) -> TestShell {
        let _ = Config::new("test", (width as f32, height as f32));
        let _ = CoreInput::default();
        TestShell {
            size: (width, height),
            presented: None,
        }
    }

    #[test]
    fn software_renderer_presents_and_captures() {
        let mut renderer = SoftwareRenderer::new(Renderer::Software).unwrap();
        let mut shell = shell(8, 8);
        let mut mem = vec![0u8; 1 << 14];
        let fba = FixedBufferAllocator::new(&mut mem);
        let mut dl = DrawList::new(&fba, v2(8.0, 8.0));
        dl.rect(rect(0.0, 0.0, 8.0, 8.0), rgb(1.0, 0.0, 0.0));
        renderer.render(&mut shell, &dl.frame(), &[]).unwrap();
        let (presented, w, h) = shell.presented.expect("present_pixels called");
        assert_eq!((w, h), (8, 8));
        assert!(presented.iter().all(|p| *p == 0xffff_0000));
        let (px, cw, ch) = renderer.capture().expect("capture");
        assert_eq!((cw, ch), (8, 8));
        assert_eq!(px[0], 0xffff_0000);
    }

    #[test]
    fn null_renderer_discards_commands() {
        let mut renderer = SoftwareRenderer::new(Renderer::Null).unwrap();
        let mut shell = shell(8, 4);
        let mut mem = vec![0u8; 1 << 12];
        let fba = FixedBufferAllocator::new(&mut mem);
        let mut dl = DrawList::new(&fba, v2(8.0, 4.0));
        dl.rect(rect(0.0, 0.0, 8.0, 4.0), rgb(0.0, 1.0, 0.0));
        renderer.render(&mut shell, &dl.frame(), &[]).unwrap();
        let (px, w, h) = renderer.capture().expect("capture");
        assert_eq!((w, h), (8, 4));
        assert!(px.iter().all(|p| *p == 0));
    }

    #[test]
    fn rejects_foreign_renderers() {
        assert!(SoftwareRenderer::new(Renderer::Vulkan).is_err());
        assert_eq!(
            open(Renderer::Software).unwrap().renderer(),
            Renderer::Software
        );
    }
}
