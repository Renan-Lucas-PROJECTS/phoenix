use phoenix_backend::{Config, Shell, ShellKind};
use phoenix_shell_sdl3::Sdl3Shell;

#[test]
fn presents_cpu_pixels_on_dummy_window() {
    std::env::set_var("SDL_VIDEODRIVER", "dummy");
    let mut shell = Sdl3Shell::open(&Config::new("present", (16.0, 16.0))).expect("SDL3 window");
    assert_eq!(shell.kind(), ShellKind::Sdl3);
    let pixels = vec![0xff00_ff00u32; 16 * 16];
    shell.present_pixels(&pixels, 16, 16).expect("present");
    let pixels = vec![0xffff_0000u32; 8 * 4];
    shell.present_pixels(&pixels, 8, 4).expect("scaled present");
    let error = shell
        .present_pixels(&pixels, 16, 16)
        .expect_err("short buffers must be rejected");
    assert!(error.contains("expected at least"), "unexpected: {error}");
}
