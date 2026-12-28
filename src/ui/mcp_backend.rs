//! v306 — `backend.stats` over MCP (board card t_e6a5b12f).
//!
//! Audio health was topbar-paint-only: the xrun counter lived in one
//! status-strip label (painted only when > 0) and the per-block render
//! time was nowhere at all, so a perf sweep could not measure either
//! without a screenshot. This module is the programmatic seam — a CHILD
//! module of `ui` (the mcp_transport precedent): the handler runs on the
//! frame-loop drain thread (docs/MCP-DESIGN.md D3) and reads atomic
//! counters the RT shims write once per SERVED block
//! (`RtStats::note_block` in jack.rs `JackProc::process` and wasapi.rs
//! `RtCfg::render_cycle`) plus `Backend.xruns` / `Backend.midi_drops`.
//! No RT rule is touched: the reads are relaxed atomic loads on the GUI
//! thread; the writes are four relaxed atomic ops inside the callbacks.
//!
//! Semantics a sweep relies on:
//! - `xruns` / `midi_drops` are CUMULATIVE since start — a window count
//!   is the delta between two reads (no reset: read-only tool).
//! - `blocks` is the served-block count; 0 means the backend never served
//!   a block (null audio / parked / not up yet) and every timing figure
//!   is honestly 0 — the liveness signal.
//! - `dsp_*_load_pct` = block wall time over the quantum budget
//!   (`block_frames` at `sample_rate`), in percent; >100 IS the overload
//!   an xrun follows. `dsp_peak_*` is since start (monotonic).

use serde_json::{json, Value};

use crate::mcp::tools::{ToolDef, ToolResult};

use super::App;
use std::sync::atomic::Ordering;

// ── registration ──────────────────────────────────────────────────────────

pub fn register(v: &mut Vec<ToolDef>) {
    v.push(ToolDef {
        name: "backend.stats",
        description: "Live audio backend health: cumulative xrun and MIDI-drop \
                      counts since start (a window count = the delta between two \
                      reads), served-block count (0 = the backend is not running), \
                      sample rate, current block size (frames + the quantum budget \
                      in ms), and the DSP/RT load: last + peak served-block render \
                      time in ms and as percent of that budget (peak is since \
                      start). Read-only.",
        schema: json!({"type": "object", "properties": {}}),
        read: true,
        destructive: false,
        idempotent: true,
        execute: backend_stats,
    });
}

fn backend_stats(app: &mut App, _args: &Value) -> ToolResult {
    let b = &app.backend;
    let sr = app.sample_rate;
    let frames = b.rt.last_frames.load(Ordering::Relaxed);
    let block_ms = if frames > 0 && sr > 0 {
        frames as f64 / sr as f64 * 1000.0
    } else {
        0.0
    };
    let (last_pct, peak_pct) = b.rt.load_pct(sr);
    let ms3 = |v: f64| (v * 1000.0).round() / 1000.0;
    let pct1 = |v: f64| (v * 10.0).round() / 10.0;
    Ok(json!({
        "xruns": b.xruns.load(Ordering::Relaxed),
        "midi_drops": b.midi_drops.load(Ordering::Relaxed),
        "blocks": b.rt.blocks.load(Ordering::Relaxed),
        "sample_rate": sr,
        "block_frames": frames,
        "block_ms": ms3(block_ms),
        "dsp_last_ms": ms3(b.rt.last_ns.load(Ordering::Relaxed) as f64 / 1e6),
        "dsp_peak_ms": ms3(b.rt.peak_ns.load(Ordering::Relaxed) as f64 / 1e6),
        "dsp_last_load_pct": pct1(last_pct),
        "dsp_peak_load_pct": pct1(peak_pct),
    }))
}

#[cfg(test)]
mod tests;