//! Rough timings of the CPU backend (`cargo test --release -p phoenix-core --test bench_raster -- --ignored --nocapture`).
use phoenix_core::alloc::FixedBufferAllocator;
use phoenix_core::color::Color;
use phoenix_core::geom::{rect, v2, Xform};
use phoenix_core::gfx::soft::Target;
use phoenix_core::gfx::{Blend, DrawList, Format, Texture};

#[test]
#[ignore]
fn scaled_texture_fullscreen() {
    let data = vec![200u8; 128 * 128 * 4];
    let tex = Texture::new(128, 128, Format::Rgba8Premul, &data);
    let mut mem = vec![0u8; 1 << 20];
    let mut px = vec![0u32; 1280 * 720];
    for (name, blend) in [("mix", Blend::Mix), ("add", Blend::Add)] {
        let fba = FixedBufferAllocator::new(&mut mem);
        let mut dl = DrawList::new(&fba, v2(1280.0, 720.0));
        dl.set_blend(blend);
        for _ in 0..10 {
            dl.image(
                &tex,
                rect(0.0, 0.0, 128.0, 128.0),
                Xform::translation(v2(-500.0, -800.0)),
                v2(2400.0, 2400.0),
                Color::WHITE.with_alpha(0.1),
            );
        }
        let mut t = Target::new(&mut px, 1280, 720);
        let s = std::time::Instant::now();
        t.render(&dl, &[]);
        let ms = s.elapsed().as_secs_f64() * 100.0;
        eprintln!(
            "{name}: {ms:.2} ms per full-screen pass ({:.1} ns/px)",
            ms * 1e6 / (1280.0 * 720.0)
        );
    }
}
