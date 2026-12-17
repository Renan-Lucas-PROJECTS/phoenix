use phoenix_backend::{Config, Video};
use phoenix_core::alloc::FixedBufferAllocator;
use phoenix_core::color::{rgb, Color};
use phoenix_core::geom::{rect, v2};
use phoenix_core::gfx::DrawList;

#[test]
fn renders_to_memory() {
    let mut video =
        phoenix_backend_headless::HeadlessVideo::open(&Config::new("test", (16.0, 16.0))).unwrap();
    let mut mem = vec![0u8; 1 << 14];
    let fba = FixedBufferAllocator::new(&mut mem);
    let mut dl = DrawList::new(&fba, v2(16.0, 16.0));
    dl.rect(rect(0.0, 0.0, 16.0, 16.0), Color::BLACK);
    dl.rect(rect(4.0, 4.0, 8.0, 8.0), rgb(1.0, 0.0, 0.0));
    video.render(&dl.frame(), &[]).unwrap();
    video.present().unwrap();
    let px = video.pixels();
    assert_eq!(px[8 * 16 + 8], 0xffff_0000);
    assert_eq!(px[0], 0xff00_0000);
}

#[test]
fn writes_ppm_capture() {
    let mut video =
        phoenix_backend_headless::HeadlessVideo::open(&Config::new("ppm", (4.0, 2.0))).unwrap();
    let mut mem = vec![0u8; 1 << 12];
    let fba = FixedBufferAllocator::new(&mut mem);
    let mut dl = DrawList::new(&fba, v2(4.0, 2.0));
    dl.rect(rect(0.0, 0.0, 4.0, 2.0), rgb(1.0, 0.0, 0.0));
    video.render(&dl.frame(), &[]).unwrap();

    let path = std::env::temp_dir().join(format!("phoenix_ppm_{}.ppm", std::process::id()));
    video.write_ppm(&path).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    assert!(bytes.starts_with(b"P6\n4 2\n255\n"));
    assert_eq!(&bytes[bytes.len() - 3..], &[255, 0, 0]);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn switches_between_software_and_null_renderers() {
    use phoenix_backend::Renderer;

    let config = Config::new("switch", (8.0, 8.0));
    let mut video = phoenix_backend_headless::HeadlessVideo::open(&config).unwrap();
    assert_eq!(video.renderer(), Renderer::Software);
    assert_eq!(
        video.supported_renderers(),
        &[Renderer::Software, Renderer::Null]
    );

    let mut mem = vec![0u8; 1 << 12];
    let fba = FixedBufferAllocator::new(&mut mem);
    let mut dl = DrawList::new(&fba, v2(8.0, 8.0));
    dl.rect(rect(0.0, 0.0, 8.0, 8.0), rgb(0.0, 0.0, 1.0));

    video.render(&dl.frame(), &[]).unwrap();
    assert_eq!(video.pixels()[0], 0xff00_00ff);

    video.set_renderer(Renderer::Null).unwrap();
    assert_eq!(video.renderer(), Renderer::Null);
    video.render(&dl.frame(), &[]).unwrap();
    assert_eq!(video.pixels()[0], 0);

    video.set_renderer(Renderer::Software).unwrap();
    video.render(&dl.frame(), &[]).unwrap();
    assert_eq!(video.pixels()[0], 0xff00_00ff);

    assert!(video.set_renderer(Renderer::Vulkan).is_err());
    assert!(phoenix_backend_headless::HeadlessVideo::open_with(&config, Renderer::Gnm).is_err());
}
