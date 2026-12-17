//! Phoenix workspace automation, invoked as `cargo xtask <task>`.
//!
//! This crate has no external dependencies: tasks are thin, readable wrappers
//! around `cargo` and, for the C ABI smoke test, the system C compiler.
#![forbid(unsafe_code)]

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

const HELP: &str = "\
Phoenix workspace tasks

Usage: cargo xtask <task> [args...]

Tasks:
  fmt           Format the whole workspace (cargo fmt --all)
  fmt-check     Check formatting without modifying files
  lint          Clippy on the whole workspace, all targets/features, -D warnings
  test          Run every workspace test with all features
  core          Run the core feature matrix and umbrella feature checks
  freestanding  Check the freestanding core on thumbv7em-none-eabi
  ffi-smoke     Build libphoenix_ffi, compile examples/c/smoke.c and run it
  demo          Run phoenix-demo (extra args are forwarded, e.g. `cargo xtask demo fb`)
  demo-fb       Run phoenix-demo with the Linux framebuffer feature
  demo-wgpu     Run phoenix-demo with SDL3 shell + wgpu renderer (optional frame count)
  build         Build the whole workspace in release mode
  check         fmt-check + lint + test + core
  ci            check + freestanding + ffi-smoke
  help          Show this message
";

fn main() {
    let root = workspace_root();
    let mut args = env::args().skip(1);
    let task = args.next().unwrap_or_else(|| "help".to_owned());
    let rest: Vec<String> = args.collect();

    let result = match task.as_str() {
        "fmt" => cargo(&root, &["fmt", "--all"]),
        "fmt-check" => cargo(&root, &["fmt", "--all", "--", "--check"]),
        "lint" => lint(&root),
        "test" => cargo(&root, &["test", "--workspace", "--all-features"]),
        "core" => core(&root),
        "freestanding" => freestanding(&root),
        "ffi-smoke" => ffi_smoke(&root),
        "demo" => demo(&root, &rest, None),
        "demo-fb" => demo(&root, &rest, Some("fb")),
        "demo-wgpu" => demo(&root, &rest, Some("sdl3")),
        "build" => cargo(&root, &["build", "--workspace", "--release"]),
        "check" => check(&root),
        "ci" => ci(&root),
        "help" | "--help" | "-h" => {
            print!("{HELP}");
            Ok(())
        }
        other => Err(format!("unknown task {other:?}\n\n{HELP}")),
    };

    if let Err(error) = result {
        eprintln!("\nerror: {error}");
        std::process::exit(1);
    }
}

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
}

fn cargo_bin() -> String {
    env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned())
}

fn run(root: &Path, program: &str, args: &[String]) -> Result<(), String> {
    println!("> {program} {}", args.join(" "));
    let status = Command::new(program)
        .args(args)
        .current_dir(root)
        .status()
        .map_err(|error| format!("failed to run {program}: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{program} {} failed ({status})", args.join(" ")))
    }
}

fn cargo(root: &Path, args: &[&str]) -> Result<(), String> {
    let owned: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
    run(root, &cargo_bin(), &owned)
}

fn lint(root: &Path) -> Result<(), String> {
    cargo(
        root,
        &[
            "clippy",
            "--workspace",
            "--all-targets",
            "--all-features",
            "--",
            "-D",
            "warnings",
        ],
    )
}

fn core(root: &Path) -> Result<(), String> {
    cargo(
        root,
        &["test", "-p", "phoenix-core", "--no-default-features"],
    )?;
    cargo(
        root,
        &[
            "test",
            "-p",
            "phoenix-core",
            "--no-default-features",
            "--features",
            "gfx",
        ],
    )?;
    cargo(
        root,
        &[
            "test",
            "-p",
            "phoenix-core",
            "--no-default-features",
            "--features",
            "gfx audio text ui",
        ],
    )?;
    cargo(
        root,
        &[
            "test",
            "-p",
            "phoenix-core",
            "--no-default-features",
            "--features",
            "gfx math3d scene3d light",
        ],
    )?;
    cargo(root, &["check", "-p", "phoenix", "--no-default-features"])?;
    cargo(
        root,
        &[
            "check",
            "-p",
            "phoenix",
            "--no-default-features",
            "--features",
            "gfx headless",
        ],
    )
}

fn freestanding(root: &Path) -> Result<(), String> {
    let target = "thumbv7em-none-eabi";
    cargo(
        root,
        &[
            "check",
            "-p",
            "phoenix-core",
            "--no-default-features",
            "--target",
            target,
        ],
    )
    .map_err(|error| {
        format!("{error}\nhint: install the target with `rustup target add {target}`")
    })?;
    cargo(
        root,
        &[
            "check",
            "-p",
            "phoenix-core",
            "--no-default-features",
            "--features",
            "gfx audio math3d scene3d text ui light",
            "--target",
            target,
        ],
    )?;
    // Native kernels must also build for bare-metal targets (scalar fallback).
    cargo(
        root,
        &[
            "check",
            "-p",
            "phoenix-core",
            "--no-default-features",
            "--features",
            "gfx simd",
            "--target",
            target,
        ],
    )
}

fn ffi_smoke(root: &Path) -> Result<(), String> {
    cargo(root, &["build", "-p", "phoenix-ffi"])?;

    let profile_dir = root.join("target").join("debug");
    let cc = env::var("CC").unwrap_or_else(|_| "cc".to_owned());
    let binary = profile_dir.join(format!("phoenix-c-smoke{}", env::consts::EXE_SUFFIX));

    let mut args: Vec<String> = vec![
        root.join("examples/c/smoke.c").display().to_string(),
        format!("-I{}", root.join("crates/phoenix-ffi/include").display()),
        format!("-L{}", profile_dir.display()),
        "-lphoenix_ffi".to_owned(),
    ];
    if env::consts::OS != "windows" {
        args.push(format!("-Wl,-rpath,{}", profile_dir.display()));
    }
    args.push("-o".to_owned());
    args.push(binary.display().to_string());

    run(root, &cc, &args).map_err(|error| {
        format!("{error}\nhint: install a C compiler or set CC (C ABI smoke test)")
    })?;

    run(root, &binary.display().to_string(), &[])
}

fn demo(root: &Path, rest: &[String], shell: Option<&str>) -> Result<(), String> {
    let mut args: Vec<String> = vec!["run".to_owned(), "-p".to_owned(), "phoenix-demo".to_owned()];
    if let Some(feature) = shell {
        args.push("--features".to_owned());
        // Demo feature names are `fb` / `wgpu`; the shell name is `fb` / `sdl3`.
        args.push(if feature == "sdl3" {
            "wgpu".to_owned()
        } else {
            feature.to_owned()
        });
    }
    args.push("--".to_owned());
    if let Some(shell) = shell {
        args.push(shell.to_owned());
        args.extend(rest.iter().cloned());
    } else {
        args.extend(rest.iter().cloned());
    }
    run(root, &cargo_bin(), &args)
}

fn check(root: &Path) -> Result<(), String> {
    cargo(root, &["fmt", "--all", "--", "--check"])?;
    lint(root)?;
    cargo(root, &["test", "--workspace", "--all-features"])?;
    core(root)
}

fn ci(root: &Path) -> Result<(), String> {
    check(root)?;
    freestanding(root)?;
    ffi_smoke(root)
}
