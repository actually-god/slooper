//! v3950: a Wayland desktop sends no frame events to a window nobody can see
//! (minimized, other workspace, display unplugged). Mesa waits for one in
//! `eglSwapBuffers`, and all windows are painted on one thread, so a single
//! hidden window froze the whole app. While there is more than the main
//! window, don't wait, and keep the frame rate down here instead.
use eframe::egui::{Context, LayerId, PaintCallback, ViewportId};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const FRAME: Duration = Duration::from_micros(16_600);

/// Call once, on Wayland only.
pub fn install(ctx: &Context) {
    let last = Arc::new(Mutex::new(Instant::now()));
    ctx.on_end_pass("wayland swap", Arc::new(move |ui| {
        let ctx = ui.ctx();
        let (wait, root) = (may_wait(ctx), ctx.viewport_id() == ViewportId::ROOT);
        let last = last.clone();
        // EGL sets this for the window being painted, so do it while painting.
        let paint = eframe::egui_glow::CallbackFn::new(move |_, _| {
            set_interval(wait.into());
            if root && !wait {
                let mut last = last.lock().unwrap_or_else(|e| e.into_inner());
                std::thread::sleep(FRAME.saturating_sub(last.elapsed()));
                *last = Instant::now();
            }
        });
        let rect = ctx.content_rect();
        ctx.layer_painter(LayerId::background()).add(PaintCallback { rect, callback: Arc::new(paint) });
    }));
}

/// Only the main window alone may wait for the desktop.
fn may_wait(ctx: &Context) -> bool {
    ctx.viewport_id() == ViewportId::ROOT && ctx.input(|i| i.raw.viewports.len()) <= 1
}

fn set_interval(frames: i32) {
    type Display = unsafe extern "C" fn() -> *mut std::ffi::c_void;
    type Interval = unsafe extern "C" fn(*mut std::ffi::c_void, i32) -> u32;
    static EGL: std::sync::OnceLock<Option<(Display, Interval)>> = std::sync::OnceLock::new();
    // SAFETY: the signatures are EGL's own; the library is never unloaded.
    unsafe {
        let egl = EGL.get_or_init(|| {
            let lib = std::mem::ManuallyDrop::new(libloading::Library::new("libEGL.so.1").ok()?);
            Some((*lib.get(b"eglGetCurrentDisplay\0").ok()?, *lib.get(b"eglSwapInterval\0").ok()?))
        });
        if let Some((display, interval)) = egl {
            interval(display(), frames);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{RawInput, Shape, ViewportInfo};

    #[test]
    fn v3950_a_hidden_window_never_stops_the_others() {
        let ctx = Context::default();
        install(&ctx);
        let child = ViewportId::from_hash_of("rack");
        for (id, open, want) in [
            (ViewportId::ROOT, vec![ViewportId::ROOT], true),
            (ViewportId::ROOT, vec![ViewportId::ROOT, child], false),
            (child, vec![ViewportId::ROOT, child], false),
        ] {
            let viewports = open.into_iter().map(|v| (v, ViewportInfo::default())).collect();
            let mut out = ctx.run_ui(RawInput { viewport_id: id, viewports, ..Default::default() }, |ui| {
                assert_eq!(may_wait(ui.ctx()), want);
            });
            out.textures_delta.clear();
            let set = out.shapes.iter().filter(|s| matches!(s.shape, Shape::Callback(_))).count();
            assert_eq!(set, 1, "every window says whether it waits");
        }
        // The app has to ask for it.
        let call = concat!("slooper::wayland_swap::", "install(&cc.egui_ctx)");
        assert!(include_str!("main.rs").lines().any(|l| l.trim_start().starts_with(call)));
    }
}
