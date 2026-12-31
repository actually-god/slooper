//! v251 (card t_4b9031f2): the ONE seam background threads use to wake the
//! egui frame loop.
//!
//! The repaint heartbeat used to run unconditionally at 10 Hz, which is what
//! turned every per-frame cost into constant idle CPU. It is now a slow
//! safety net (1 s, see `ui::App::logic`), so every thread that lands state
//! the UI must show *promptly* pings through here instead:
//!
//! * [`crate::audio::EvtTx`] — every successful backend event hand-off.
//! * the editor-probe / async plugin-open / scan / export workers — right
//!   after their completion send.
//! * `mcp::http` keeps its own cloned-context ping (v107); the heartbeat
//!   comment there now points here.
//!
//! A source that forgets to ping still converges — at worst one second late
//! (pins `ui::tests::v258_meter_activity_keeps_fast_tier`; a FOCUSED window never
//! idles at all, v269).
//! That is the contract the backstop exists for; ping anyway, promptly.
//!
//! Registry shape: the live `egui::Context` (an Arc; clone is cheap) stored
//! behind a lock so headless pins can (re)install their own context — the
//! last frame installed wins, which is exactly what a pin wants. `ping()`
//! counts every call into [`PINGS`] so pins can observe wakes without a
//! display; the count is monotonic for the process.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::RwLock;

static UI_CTX: RwLock<Option<egui::Context>> = RwLock::new(None);
static PINGS: AtomicU64 = AtomicU64::new(0);

/// Remember the live context (called once per frame from `App::logic`;
/// cheap Arc clone, and a pin's own `frame()` keeps its registry fresh).
pub fn install(ctx: &egui::Context) {
    let mut w = UI_CTX.write().unwrap_or_else(|p| p.into_inner());
    *w = Some(ctx.clone());
}

/// True once a context has been installed (pins gate on this).
pub fn installed() -> bool {
    UI_CTX.read().unwrap_or_else(|p| p.into_inner()).is_some()
}

/// Wake the frame loop now, if a UI context is registered. Safe from any
/// thread (egui documents `request_repaint` as thread-safe; it coalesces
/// into at most one repaint per iteration). No-op before the first frame.
pub fn ping() {
    PINGS.fetch_add(1, Ordering::Relaxed);
    let g = UI_CTX.read().unwrap_or_else(|p| p.into_inner());
    if let Some(ctx) = g.as_ref() {
        ctx.request_repaint();
    }
}

/// Total `ping()` calls this process (observation seam for pins).
#[cfg(test)] // v730: observation seam, only ui pins read it
pub fn pings() -> u64 {
    PINGS.load(Ordering::Relaxed)
}
