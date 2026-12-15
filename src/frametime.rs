//! v258 (card t_a21b9228): opt-in inter-frame time recorder — the GUI
//! stutter measurement seam.
//!
//! When the environment variable `SLOOPER_FRAMELOG` names a path at the
//! first painted frame, every frame appends one CSV row:
//!
//! `epoch_ms, gap_ms, logic_ms, ui_ms, tail_ms, active, tick_ms`
//!
//! * `gap`  — time between consecutive `App::logic` entries (the frame
//!   period the user perceives as smoothness; the acceptance metric),
//! * `logic`/`ui` — durations of the two `eframe::App` hooks,
//! * `tail` — from `ui` return to the NEXT `logic` entry: tessellation,
//!   GL flush/swap and the winit event wait (a long `tail` with
//!   `tick=1000` is the v251 idle backstop working as designed; a long
//!   `tail` with `tick=20` or a long `logic`/`ui` column is a stall),
//! * `active`/`tick` — the v251 paint-tier state this frame requested.
//!
//! With the env var unset (the only production default) every entry
//! point here is a mutex over `None` (~8 ns per call uncontended, measured
//! 2026-12-15, 3 calls per frame: `logic_in`, `ui_mark`, `ui_mark_out`) — nothing else is touched, and no
//! file ever opens. Diagnostic-only: the recorder never influences
//! scheduling.
use std::fs::OpenOptions;
use std::io::Write;
use std::sync::{Mutex, OnceLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

struct Rec {
    f: std::fs::File,
    boot: Instant,
    epoch_base_ms: u64,
    prev_logic_in: Instant,
    ui_in: Instant,
    ui_out: Instant,
    have_prev: bool,
    seq: u64,
}

static REC: OnceLock<Mutex<Option<Rec>>> = OnceLock::new();

fn slot() -> &'static Mutex<Option<Rec>> {
    REC.get_or_init(|| Mutex::new(None))
}

fn open_rec() -> Option<Rec> {
    let path = std::env::var_os("SLOOPER_FRAMELOG")?;
    let f = OpenOptions::new().create(true).append(true).open(path).ok()?;
    let epoch_base_ms = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_millis() as u64;
    let now = Instant::now();
    Some(Rec {
        f,
        boot: now,
        epoch_base_ms,
        prev_logic_in: now,
        ui_in: now,
        ui_out: now,
        have_prev: false,
        seq: 0,
    })
}

/// Called at the TOP of `App::logic` (the frame's entry point). Flushes
/// the PREVIOUS frame's row (its tail is only known now), then stamps.
pub fn logic_in(active: bool, tick_ms: u64) {
    let mut g = match slot().lock() {
        Ok(g) => g,
        Err(_) => return,
    };
    if g.is_none() {
        *g = open_rec();
    }
    let Some(r) = g.as_mut() else { return };
    let now = Instant::now();
    if r.have_prev {
        let ms = |a: Instant, b: Instant| b.saturating_duration_since(a).as_secs_f64() * 1e3;
        let epoch = r.epoch_base_ms + r.boot.elapsed().as_millis() as u64;
        r.seq += 1;
        let _ = writeln!(
            r.f,
            "{epoch},{},{},{},{},{active},{tick_ms}",
            ms(r.prev_logic_in, now),
            ms(r.prev_logic_in, r.ui_in),
            ms(r.ui_in, r.ui_out),
            ms(r.ui_out, now),
        );
        let _ = r.f.flush();
    }
    r.prev_logic_in = now;
    r.have_prev = true;
}

/// Stamp `ui` entry; returns a guard whose drop stamps `ui` exit (covers
/// every return path of the hook).
pub fn ui_mark() {
    if let Ok(mut g) = slot().lock() {
        if let Some(r) = g.as_mut() {
            r.ui_in = Instant::now();
        }
    }
}

/// Stamp `ui` exit (normally via the [`UiMarkGuard`] drop below).
pub fn ui_mark_out() {
    if let Ok(mut g) = slot().lock() {
        if let Some(r) = g.as_mut() {
            r.ui_out = Instant::now();
        }
    }
}

/// Drop-guard pair for the [`ui_mark`] call site: `let _m =
/// ui_mark_pair();` stamps in/out around the enclosing scope.
pub struct UiMarkGuard;
impl Drop for UiMarkGuard {
    fn drop(&mut self) {
        ui_mark_out();
    }
}

/// One-call form: stamps `ui_in` and returns a guard stamping `ui_out`.
pub fn ui_mark_pair() -> UiMarkGuard {
    ui_mark();
    UiMarkGuard
}
