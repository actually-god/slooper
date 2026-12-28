//! v306 pins — `backend.stats` (card t_e6a5b12f): the xrun count + DSP/RT
//! load readable WITHOUT a screenshot.
//!
//! Pins drive the REAL dispatcher (`rpc::dispatch` via the testkit, the
//! v107 contract). The headless engine runs NULL audio: the Backend
//! atomics are real and directly observable while the RT thread never
//! runs — so the pins write through the SAME seams the OS shims use
//! (`RtStats::note_block`, the `xruns` fetch_add the JACK notification
//! handler performs) and read back through the tool. The shim-side write
//! SITES are proven by the active-line source pin at the bottom: both
//! files exist in the tree on every OS (wasapi.rs is cfg(windows) for
//! COMPILATION only), so the pin runs on the Windows suite too.
//! Requirement -> pin map: ~/.hermes/cache/scratch/slooper-v306/REQUIREMENTS.md.

use serde_json::json;

use crate::audio::RtStats;
use crate::mcp::testkit::structured;
use crate::ui::headless_app;
use std::sync::atomic::Ordering;

// ── registration + declared flags ─────────────────────────────────────────

#[test]
fn v306_backend_stats_registered() {
    let t = crate::mcp::tools::table()
        .into_iter()
        .find(|t| t.name == "backend.stats")
        .expect("backend.stats must be registered (v306)");
    assert!(t.read, "readOnlyHint");
    assert!(!t.destructive, "destructiveHint");
    assert!(t.idempotent, "idempotentHint (same args, same end state)");
}

// ── headless shape (AC1/AC2: every figure present, honest zeros) ─────────

#[test]
fn v306_backend_stats_shape_headless() {
    let mut app = headless_app("v306shape");
    let s = structured(&mut app, "backend.stats", json!({}));
    for k in [
        "xruns",
        "midi_drops",
        "blocks",
        "sample_rate",
        "block_frames",
        "block_ms",
        "dsp_last_ms",
        "dsp_peak_ms",
        "dsp_last_load_pct",
        "dsp_peak_load_pct",
    ] {
        assert!(s.get(k).is_some(), "backend.stats must carry {k}: {s}");
        assert!(s[k].is_number(), "{k} must be numeric: {s}");
    }
    // NULL audio: the backend never served a block — blocks == 0 is the
    // "not running" signal and every timing figure is honestly 0.
    assert_eq!(s["xruns"], json!(0));
    assert_eq!(s["midi_drops"], json!(0));
    assert_eq!(s["blocks"], json!(0));
    assert_eq!(s["block_frames"], json!(0));
    assert_eq!(s["block_ms"].as_f64(), Some(0.0));
    assert_eq!(s["dsp_last_ms"].as_f64(), Some(0.0));
    assert_eq!(s["dsp_peak_ms"].as_f64(), Some(0.0));
    assert_eq!(s["dsp_last_load_pct"].as_f64(), Some(0.0));
    assert_eq!(s["dsp_peak_load_pct"].as_f64(), Some(0.0));
    assert_eq!(s["sample_rate"], json!(48_000), "the headless rate (v290 pin)");
}

// ── live write -> read roundtrip through the REAL dispatcher (AC2) ───────

#[test]
fn v306_backend_stats_live_roundtrip() {
    let mut app = headless_app("v306live");
    // The shims' own write paths: a NotificationHandler-style xrun bump +
    // RtStats::note_block once per served block. 480 frames @ 48 kHz =
    // a 10 ms quantum budget.
    app.backend.xruns.fetch_add(3, Ordering::Relaxed);
    app.backend.midi_drops.fetch_add(1, Ordering::Relaxed);
    app.backend.rt.note_block(4_000_000, 480);
    app.backend.rt.note_block(12_000_000, 480);
    app.backend.rt.note_block(5_000_000, 480);

    let s = structured(&mut app, "backend.stats", json!({}));
    assert_eq!(
        s["xruns"],
        json!(3),
        "the counter the JACK notify handler bumps: {s}"
    );
    assert_eq!(s["midi_drops"], json!(1));
    assert_eq!(s["blocks"], json!(3), "served-block count: {s}");
    assert_eq!(s["block_frames"], json!(480));
    assert_eq!(s["block_ms"].as_f64(), Some(10.0), "480 @ 48k = 10 ms: {s}");
    assert_eq!(
        s["dsp_last_ms"].as_f64(),
        Some(5.0),
        "the MOST RECENT block, not the peak: {s}"
    );
    assert_eq!(s["dsp_peak_ms"].as_f64(), Some(12.0), "peak is since start: {s}");
    assert_eq!(s["dsp_last_load_pct"].as_f64(), Some(50.0));
    assert_eq!(
        s["dsp_peak_load_pct"].as_f64(),
        Some(120.0),
        ">100% is the overload an xrun follows"
    );

    // LIVE update: a later served block changes what the next read shows
    // (a sweep's "0 xruns over N minutes" loop reads exactly this way).
    app.backend.xruns.fetch_add(1, Ordering::Relaxed);
    app.backend.rt.note_block(2_000_000, 480);
    let s2 = structured(&mut app, "backend.stats", json!({}));
    assert_eq!(s2["xruns"], json!(4));
    assert_eq!(s2["blocks"], json!(4));
    assert_eq!(s2["dsp_last_ms"].as_f64(), Some(2.0));
    assert_eq!(s2["dsp_peak_ms"].as_f64(), Some(12.0), "peak does not regress");
    assert!(
        s2["dsp_last_load_pct"].as_f64().unwrap() < s["dsp_last_load_pct"].as_f64().unwrap(),
        "the load figure tracks the latest block: {s2}"
    );
}

// ── RtStats semantics (the math behind the figures) ──────────────────────

#[test]
fn v306_rt_note_block_semantics() {
    let rt = RtStats::default();
    // Nothing served yet: loads are honestly zero, not NaN/garbage.
    assert_eq!(rt.load_pct(48_000), (0.0, 0.0));
    assert_eq!(rt.load_pct(0), (0.0, 0.0), "unknown rate: no division");
    rt.note_block(9_000_000, 480);
    rt.note_block(3_000_000, 480);
    assert_eq!(rt.last_ns.load(Ordering::Relaxed), 3_000_000);
    assert_eq!(
        rt.peak_ns.load(Ordering::Relaxed),
        9_000_000,
        "fetch_max: the peak never regresses"
    );
    assert_eq!(rt.blocks.load(Ordering::Relaxed), 2);
    assert_eq!(rt.last_frames.load(Ordering::Relaxed), 480);
    // 9 ms of a 10 ms quantum = 90% peak; the last block sits at 30%.
    let (last, peak) = rt.load_pct(48_000);
    assert!((last - 30.0).abs() < 1e-9, "last load: {last}");
    assert!((peak - 90.0).abs() < 1e-9, "peak load: {peak}");
}

// ── shim write sites: both OS callbacks time their served blocks (AC2/AC3) ─

/// Active (non-comment) source lines, CRLF-normalized — the W12e lesson:
/// a needle inside a `//` comment must never satisfy a source pin, and
/// Windows CI checkouts may carry CRLF.
fn active_lines(src: &str) -> Vec<String> {
    src.replace("\r\n", "\n")
        .lines()
        .map(|l| l.trim_start().to_string())
        .filter(|l| !l.starts_with("//"))
        .collect()
}

/// The callback `fn_needle` starts must contain, as ACTIVE lines: a clock
/// read (`Instant::now()`), the engine call (`process_block(`), and the
/// timing note (`note_needle`) AFTER it — i.e. the note brackets the whole
/// callback body, which is what an xrun is measured against.
fn assert_callback_times_blocks(src: &str, path: &str, fn_needle: &str, note_needle: &str) {
    let src = src.replace("\r\n", "\n");
    let fn_at = src
        .find(fn_needle)
        .unwrap_or_else(|| panic!("{fn_needle} not found in {path}"));
    let rest = &src[fn_at..];
    let note_at = rest
        .find(note_needle)
        .unwrap_or_else(|| panic!("{note_needle} not found after {fn_needle} in {path}"));
    let window = active_lines(&rest[..note_at]);
    assert!(
        window.iter().any(|l| l.contains("Instant::now()")),
        "{path}: the callback must read the clock (active line)"
    );
    assert!(
        window.iter().any(|l| l.contains("process_block(")),
        "{path}: the callback must run the engine core (active line)"
    );
    // The note itself must be an ACTIVE line in the file (not a comment).
    assert!(
        active_lines(&src)
            .iter()
            .any(|l| l.contains(note_needle)),
        "{path}: {note_needle} must appear on an active line"
    );
}

#[test]
fn v306_shims_note_served_blocks() {
    // include_str! from src/ui/mcp_backend/tests.rs: both shim files are
    // in the tree on EVERY OS (wasapi.rs compiles only on Windows, but the
    // source scan runs everywhere — the Windows suite scans it too).
    assert_callback_times_blocks(
        include_str!("../../audio/jack.rs"),
        "src/audio/jack.rs",
        "fn process(&mut self",
        "self.rt.note_block(",
    );
    assert_callback_times_blocks(
        include_str!("../../audio/wasapi.rs"),
        "src/audio/wasapi.rs",
        "fn render_cycle(",
        "self.rt_stats.note_block(",
    );
}