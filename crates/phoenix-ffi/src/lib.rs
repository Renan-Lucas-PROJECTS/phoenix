//! Phoenix stable C ABI (`libphoenix_ffi`).
//!
//! This is the only crate in the workspace allowed to use `unsafe`. It exposes
//! a small, versioned surface over [`phoenix_host::Host`] so that platform
//! shells (console SDK entry points, Android JNI glue, tools, other languages)
//! can drive the engine with callbacks and draw with a handful of calls.
//!
//! Layout:
//!
//! * host lifecycle: [`phx_host_create`], [`phx_host_run`], [`phx_host_step`],
//!   [`phx_host_is_running`], [`phx_host_frame`], [`phx_host_capture_ppm`],
//!   [`phx_host_destroy`];
//! * draw calls valid inside the draw callback: [`phx_draw_rect`],
//!   [`phx_draw_line`];
//! * [`phx_version`].
//!
//! Every exported function catches panics so unwinding never crosses the C
//! boundary, and validates its pointers/arguments. The matching C header is
//! `include/phoenix.h`.

#![allow(unsafe_code)]

use std::ffi::{c_char, c_int, c_void, CStr};
use std::io::Write;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::ptr;

use phoenix_backend::{Config, ShellKind};
use phoenix_core::color::rgba;
use phoenix_core::geom::{rect, v2};
use phoenix_core::gfx::DrawList;
use phoenix_host::{App, FrameCtx, Host, HostConfig};

/// Success.
pub const PHX_OK: c_int = 0;
/// A null pointer or invalid argument was passed.
pub const PHX_ERR_INVALID_ARGUMENT: c_int = -1;
/// A Rust panic was caught at the FFI boundary.
pub const PHX_ERR_PANIC: c_int = -2;
/// The backend failed to open, render, present or capture.
pub const PHX_ERR_BACKEND: c_int = -3;
/// File I/O failed while writing a capture.
pub const PHX_ERR_IO: c_int = -4;

const DEFAULT_APP_NAME: &str = "phoenix-app";
const DEFAULT_WIDTH: f32 = 320.0;
const DEFAULT_HEIGHT: f32 = 180.0;
const DEFAULT_ARENA_BYTES: usize = 4 << 20;

/// Called once per frame after input is polled and before draw.
pub type PhxUpdateFn =
    Option<unsafe extern "C" fn(user_data: *mut c_void, info: *const PhxFrameInfo)>;
/// Called once per frame to record draw commands.
pub type PhxDrawFn =
    Option<unsafe extern "C" fn(user_data: *mut c_void, draw_list: *mut PhxDrawList)>;

/// Per-frame timing information delivered to [`PhxUpdateFn`].
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct PhxFrameInfo {
    pub frame: u64,
    pub delta_seconds: f32,
    pub elapsed_seconds: f32,
}

/// Configuration for [`phx_host_create`]. Zero/negative sizes and `NULL` names
/// fall back to defaults (`"phoenix-app"`, 320x180, 4 MiB arena).
#[repr(C)]
pub struct PhxHostConfig {
    pub app_name: *const c_char,
    pub logical_width: f32,
    pub logical_height: f32,
    /// `0` means unlimited.
    pub max_frames: u64,
    /// `0` means the default (4 MiB).
    pub arena_bytes: u64,
    pub update: PhxUpdateFn,
    pub draw: PhxDrawFn,
    pub user_data: *mut c_void,
}

/// Opaque draw handle. Only valid for the duration of a [`PhxDrawFn`] call.
#[repr(C)]
pub struct PhxDrawList {
    inner: *mut c_void,
}

/// Opaque host instance returned by [`phx_host_create`].
pub struct PhxHost {
    host: Host,
    app: FfiApp,
}

struct FfiApp {
    update: PhxUpdateFn,
    draw: PhxDrawFn,
    user_data: *mut c_void,
}

impl App for FfiApp {
    fn update(&mut self, ctx: &FrameCtx<'_>) {
        if let Some(update) = self.update {
            let info = PhxFrameInfo {
                frame: ctx.frame,
                delta_seconds: ctx.delta_seconds,
                elapsed_seconds: ctx.elapsed_seconds,
            };
            // SAFETY: callback and user_data were provided by the C caller and,
            // per the header contract, stay valid while the host is alive.
            unsafe { update(self.user_data, &info) };
        }
    }

    fn draw(&mut self, dl: &mut DrawList<'_>, _ctx: &FrameCtx<'_>) {
        if let Some(draw) = self.draw {
            let mut handle = PhxDrawList {
                inner: ptr::from_mut(dl).cast::<c_void>(),
            };
            // SAFETY: `handle` lives on this stack frame, so it is valid for the
            // entire callback; the header forbids retaining it afterwards.
            unsafe { draw(self.user_data, &mut handle) };
        }
    }
}

/// Returns the engine version as a static NUL-terminated string.
#[no_mangle]
pub extern "C" fn phx_version() -> *const c_char {
    static VERSION: &[u8] = concat!(env!("CARGO_PKG_VERSION"), "\0").as_bytes();
    VERSION.as_ptr().cast::<c_char>()
}

/// Creates a headless host with the given callbacks. Returns `NULL` on failure.
///
/// # Safety
/// `config`, when non-null, must point to a valid [`PhxHostConfig`] for the
/// duration of the call; `app_name` must be null or a NUL-terminated C string;
/// callbacks must be valid function pointers.
#[no_mangle]
pub unsafe extern "C" fn phx_host_create(config: *const PhxHostConfig) -> *mut PhxHost {
    if config.is_null() {
        return ptr::null_mut();
    }
    let created = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: non-null checked above and valid for the call per contract.
        let config = unsafe { &*config };
        let app_name = if config.app_name.is_null() {
            DEFAULT_APP_NAME.to_owned()
        } else {
            // SAFETY: non-null app_name is a NUL-terminated C string per contract.
            match unsafe { CStr::from_ptr(config.app_name) }.to_str() {
                Ok(name) if !name.is_empty() => name.to_owned(),
                _ => DEFAULT_APP_NAME.to_owned(),
            }
        };
        let width = if config.logical_width.is_finite() && config.logical_width > 0.0 {
            config.logical_width
        } else {
            DEFAULT_WIDTH
        };
        let height = if config.logical_height.is_finite() && config.logical_height > 0.0 {
            config.logical_height
        } else {
            DEFAULT_HEIGHT
        };
        let arena_bytes = if config.arena_bytes == 0 {
            DEFAULT_ARENA_BYTES
        } else {
            usize::try_from(config.arena_bytes).unwrap_or(DEFAULT_ARENA_BYTES)
        };

        let mut host_config =
            HostConfig::new(ShellKind::Headless, Config::new(app_name, (width, height)))
                .with_arena_bytes(arena_bytes);
        if config.max_frames > 0 {
            host_config = host_config.with_max_frames(config.max_frames);
        }
        let Ok(host) = Host::new(host_config) else {
            return ptr::null_mut();
        };
        let app = FfiApp {
            update: config.update,
            draw: config.draw,
            user_data: config.user_data,
        };
        Box::into_raw(Box::new(PhxHost { host, app }))
    }));
    created.unwrap_or(ptr::null_mut())
}

/// Destroys a host created by [`phx_host_create`]. Passing `NULL` is a no-op.
///
/// # Safety
/// `host` must be null or a live pointer returned by [`phx_host_create`] that
/// has not been destroyed yet.
#[no_mangle]
pub unsafe extern "C" fn phx_host_destroy(host: *mut PhxHost) {
    if host.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: ownership is taken back exactly once from a live host pointer.
        drop(unsafe { Box::from_raw(host) });
    }));
}

/// Runs frames until quit or the configured frame limit.
///
/// # Safety
/// `host` must be null or a live host pointer, with no other live references.
#[no_mangle]
pub unsafe extern "C" fn phx_host_run(host: *mut PhxHost) -> c_int {
    if host.is_null() {
        return PHX_ERR_INVALID_ARGUMENT;
    }
    let status = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: non-null live host pointer; caller grants exclusive access.
        let host = unsafe { &mut *host };
        match host.host.run(&mut host.app) {
            Ok(()) => PHX_OK,
            Err(_) => PHX_ERR_BACKEND,
        }
    }));
    status.unwrap_or(PHX_ERR_PANIC)
}

/// Runs exactly one frame with an explicit delta in seconds.
///
/// # Safety
/// `host` must be null or a live host pointer, with no other live references.
#[no_mangle]
pub unsafe extern "C" fn phx_host_step(host: *mut PhxHost, delta_seconds: f32) -> c_int {
    if host.is_null() || !delta_seconds.is_finite() || delta_seconds < 0.0 {
        return PHX_ERR_INVALID_ARGUMENT;
    }
    let status = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: non-null live host pointer; caller grants exclusive access.
        let host = unsafe { &mut *host };
        match host.host.step(&mut host.app, delta_seconds) {
            Ok(()) => PHX_OK,
            Err(_) => PHX_ERR_BACKEND,
        }
    }));
    status.unwrap_or(PHX_ERR_PANIC)
}

/// Returns `1` while the host is running, `0` otherwise (or for `NULL`).
///
/// # Safety
/// `host` must be null or a live host pointer.
#[no_mangle]
pub unsafe extern "C" fn phx_host_is_running(host: *const PhxHost) -> c_int {
    if host.is_null() {
        return 0;
    }
    let running = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: non-null live host pointer, only read.
        let running = unsafe { &*host }.host.running();
        c_int::from(running)
    }));
    running.unwrap_or(0)
}

/// Returns the number of completed frames (`0` for `NULL`).
///
/// # Safety
/// `host` must be null or a live host pointer.
#[no_mangle]
pub unsafe extern "C" fn phx_host_frame(host: *const PhxHost) -> u64 {
    if host.is_null() {
        return 0;
    }
    let frame = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: non-null live host pointer, only read.
        unsafe { &*host }.host.frame()
    }));
    frame.unwrap_or(0)
}

/// Writes the last captured frame as a binary PPM (P6) to `path`.
///
/// # Safety
/// `host` must be a live host pointer and `path` a NUL-terminated C string.
#[no_mangle]
pub unsafe extern "C" fn phx_host_capture_ppm(host: *mut PhxHost, path: *const c_char) -> c_int {
    if host.is_null() || path.is_null() {
        return PHX_ERR_INVALID_ARGUMENT;
    }
    let status = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: non-null path is a NUL-terminated C string per contract.
        let Ok(path) = unsafe { CStr::from_ptr(path) }.to_str() else {
            return PHX_ERR_INVALID_ARGUMENT;
        };
        // SAFETY: non-null live host pointer; caller grants exclusive access.
        let host = unsafe { &mut *host };
        let Some((px, w, h)) = host.host.capture() else {
            return PHX_ERR_BACKEND;
        };
        let (w, h) = (w as usize, h as usize);
        if px.len() < w * h {
            return PHX_ERR_BACKEND;
        }
        let write_result = (|| -> std::io::Result<()> {
            let file = std::fs::File::create(Path::new(path))?;
            let mut out = std::io::BufWriter::new(file);
            write!(out, "P6\n{w} {h}\n255\n")?;
            let mut rgb = Vec::with_capacity(w * h * 3);
            for p in &px[..w * h] {
                rgb.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8]);
            }
            out.write_all(&rgb)?;
            out.flush()
        })();
        if write_result.is_ok() {
            PHX_OK
        } else {
            PHX_ERR_IO
        }
    }));
    status.unwrap_or(PHX_ERR_PANIC)
}

/// Records an axis-aligned rectangle in logical pixels. Call only inside
/// [`PhxDrawFn`], with the draw list pointer received by the callback.
///
/// # Safety
/// `draw_list` must be the pointer passed to the current draw callback.
#[no_mangle]
pub unsafe extern "C" fn phx_draw_rect(
    draw_list: *mut PhxDrawList,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    g: f32,
    b: f32,
    a: f32,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: draw_list comes from the active draw callback per contract.
        let Some(list) = (unsafe { draw_list_mut(draw_list) }) else {
            return;
        };
        list.rect(rect(x, y, w, h), rgba(r, g, b, a));
    }));
}

/// Records an anti-aliased line in logical pixels. Call only inside
/// [`PhxDrawFn`], with the draw list pointer received by the callback.
///
/// # Safety
/// `draw_list` must be the pointer passed to the current draw callback.
#[no_mangle]
pub unsafe extern "C" fn phx_draw_line(
    draw_list: *mut PhxDrawList,
    ax: f32,
    ay: f32,
    bx: f32,
    by: f32,
    width: f32,
    r: f32,
    g: f32,
    b: f32,
    a: f32,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: draw_list comes from the active draw callback per contract.
        let Some(list) = (unsafe { draw_list_mut(draw_list) }) else {
            return;
        };
        list.line(v2(ax, ay), v2(bx, by), width, rgba(r, g, b, a), true);
    }));
}

/// Recovers the engine `DrawList` from the opaque callback handle.
///
/// # Safety
/// `draw_list` must be the pointer passed to the currently executing
/// [`PhxDrawFn`] callback; the returned borrow must not outlive that call.
unsafe fn draw_list_mut<'a>(draw_list: *mut PhxDrawList) -> Option<&'a mut DrawList<'a>> {
    if draw_list.is_null() {
        return None;
    }
    // SAFETY: non-null handle is valid for the duration of the draw callback.
    let inner = unsafe { (*draw_list).inner };
    if inner.is_null() {
        return None;
    }
    // SAFETY: `inner` was erased from the live `&mut DrawList` owned by the
    // host for this callback; no other reference exists while it runs.
    Some(unsafe { &mut *inner.cast::<DrawList<'a>>() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::ffi::CString;

    #[derive(Default)]
    struct State {
        updates: Cell<u32>,
        draws: Cell<u32>,
        last_frame: Cell<u64>,
    }

    unsafe extern "C" fn on_update(user_data: *mut c_void, info: *const PhxFrameInfo) {
        // SAFETY: the test passes a valid State pointer and a non-null info.
        let state = unsafe { &*user_data.cast::<State>() };
        // SAFETY: info points to a stack value valid for this callback.
        let info = unsafe { &*info };
        assert_eq!(info.frame, u64::from(state.updates.get()));
        assert!(info.delta_seconds >= 0.0);
        state.updates.set(state.updates.get() + 1);
        state.last_frame.set(info.frame);
    }

    unsafe extern "C" fn on_draw(user_data: *mut c_void, draw_list: *mut PhxDrawList) {
        // SAFETY: the test passes a valid State pointer.
        let state = unsafe { &*user_data.cast::<State>() };
        state.draws.set(state.draws.get() + 1);
        // SAFETY: draw_list is the handle from the active draw callback.
        unsafe {
            phx_draw_rect(draw_list, 0.0, 0.0, 16.0, 16.0, 0.0, 0.0, 0.0, 1.0);
            phx_draw_rect(draw_list, 4.0, 4.0, 8.0, 8.0, 1.0, 0.0, 0.0, 1.0);
            phx_draw_line(draw_list, 0.0, 1.0, 16.0, 1.0, 1.0, 0.0, 1.0, 0.0, 1.0);
        }
    }

    #[test]
    fn host_callbacks_run_and_capture() {
        let state = State::default();
        let config = PhxHostConfig {
            app_name: c"phoenix-ffi-test".as_ptr(),
            logical_width: 16.0,
            logical_height: 16.0,
            max_frames: 2,
            arena_bytes: 1 << 14,
            update: Some(on_update),
            draw: Some(on_draw),
            user_data: ptr::from_ref(&state).cast_mut().cast::<c_void>(),
        };
        // SAFETY: config and callbacks stay valid for the whole test.
        let host = unsafe { phx_host_create(&config) };
        assert!(!host.is_null());

        // SAFETY: host is live and exclusively owned here.
        assert_eq!(unsafe { phx_host_run(host) }, PHX_OK);
        // SAFETY: host is live; read-only queries.
        assert_eq!(unsafe { phx_host_frame(host) }, 2);
        // SAFETY: host is live; read-only query.
        assert_eq!(unsafe { phx_host_is_running(host) }, 0);
        assert_eq!(state.updates.get(), 2);
        assert_eq!(state.draws.get(), 2);
        assert_eq!(state.last_frame.get(), 1);

        let path = std::env::temp_dir().join(format!("phoenix_ffi_{}.ppm", std::process::id()));
        let path_c = CString::new(path.to_str().expect("utf-8 temp path")).expect("no NUL");
        // SAFETY: host is live and path_c is NUL-terminated.
        let capture_status = unsafe { phx_host_capture_ppm(host, path_c.as_ptr()) };
        assert_eq!(capture_status, PHX_OK);
        let bytes = std::fs::read(&path).expect("capture file");
        let header = b"P6\n16 16\n255\n";
        assert!(bytes.starts_with(header));
        let pixel = |x: usize, y: usize| -> [u8; 3] {
            let i = header.len() + (y * 16 + x) * 3;
            [bytes[i], bytes[i + 1], bytes[i + 2]]
        };
        assert_eq!(pixel(8, 8), [255, 0, 0]);
        assert_eq!(pixel(0, 15), [0, 0, 0]);
        let _ = std::fs::remove_file(&path);

        // SAFETY: destroyed exactly once.
        unsafe { phx_host_destroy(host) };
    }

    #[test]
    fn null_and_invalid_arguments_are_rejected() {
        // SAFETY: all calls use null pointers, which every entry point accepts.
        unsafe {
            assert!(phx_host_create(ptr::null()).is_null());
            assert_eq!(phx_host_run(ptr::null_mut()), PHX_ERR_INVALID_ARGUMENT);
            assert_eq!(
                phx_host_step(ptr::null_mut(), 0.016),
                PHX_ERR_INVALID_ARGUMENT
            );
            assert_eq!(phx_host_is_running(ptr::null()), 0);
            assert_eq!(phx_host_frame(ptr::null()), 0);
            assert_eq!(
                phx_host_capture_ppm(ptr::null_mut(), ptr::null()),
                PHX_ERR_INVALID_ARGUMENT
            );
            phx_host_destroy(ptr::null_mut());
            phx_draw_rect(ptr::null_mut(), 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0);
        }

        // SAFETY: phx_version returns a static NUL-terminated string.
        let version = unsafe { CStr::from_ptr(phx_version()) }
            .to_str()
            .expect("utf-8 version");
        assert_eq!(version, env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn defaults_and_invalid_delta() {
        let config = PhxHostConfig {
            app_name: ptr::null(),
            logical_width: 0.0,
            logical_height: f32::NAN,
            max_frames: 1,
            arena_bytes: 0,
            update: None,
            draw: None,
            user_data: ptr::null_mut(),
        };
        // SAFETY: config is valid; null app_name and zero sizes use defaults.
        let host = unsafe { phx_host_create(&config) };
        assert!(!host.is_null());

        // SAFETY: host is live; negative/NaN deltas must be rejected.
        unsafe {
            assert_eq!(phx_host_step(host, -1.0), PHX_ERR_INVALID_ARGUMENT);
            assert_eq!(phx_host_step(host, f32::NAN), PHX_ERR_INVALID_ARGUMENT);
            assert_eq!(phx_host_step(host, 0.016), PHX_OK);
            assert_eq!(phx_host_frame(host), 1);
            assert_eq!(phx_host_is_running(host), 0);
            phx_host_destroy(host);
        }
    }
}
