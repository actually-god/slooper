//! v293/MCP-09 — automation lanes over MCP: `automation.list` /
//! `automation.get` / `automation.write` / `automation.record` (board card
//! t_48c356ad, slice 4b; spine docs/MCP-DESIGN.md D3–D7).
//!
//! An automation lane is a `.slauto` ASSET (target id + length + nodes) placed
//! on a track as a clip — the arrangement side (move / split / trim / delete)
//! already rides `clips.*` / `assets.remove`. This module adds the two things
//! an agent could not reach: reading/writing the CURVES, and write-automation
//! RECORDING. Every write rides the automation manager's own bodies:
//!
//! - write NEW  → `App::create_auto_asset_at` (v293 extraction of the
//!   manager's "Save as new asset + clip" body with an optional clip start;
//!   the GUI passes none = playhead snapped to the grid),
//! - write OVER → `App::write_auto_asset_over` (v293 extraction of "Save
//!   (overwrite asset)": curve + the `.slauto` file in place),
//! - record     → `App::toggle_auto_rec` (the arm / stop-and-bounce toggle
//!   the strip's auto source rides) under a SET-semantics guard,
//!
//! after the manager's own `Automation::normalize`. Nothing here pokes the
//! asset table or the arrangement directly (source-pinned).
//!
//! ## Units
//!
//! Node time `t` = samples from the lane start (0..=`len_samples`); node
//! value `v` = the target's NATIVE curve unit — `track.vol` / `master.vol`
//! 0..2 linear, `track.gain` 0..3.162 linear, `track.pan` -1..1,
//! `track.mute` 0..1, `master.tempo` 20..300 bpm, plugin params
//! (`synth:<param>` / `fx:<row>:<param>`) normalized 0..1 — exactly
//! `automation::target_range` (v500: a script FX/synth param maps 0..1 onto its
//! declared min..max at the write seam; hosted plugins are natively normalized);
//! out-of-range is REFUSED (the manager clamps
//! silently, an agent deserves the honest error). `c` = segment curvature
//! −1..1 (0 = linear; the v27/v264 single continuous storage).
//! Length: `len_samples` | `len_seconds` | `len_bars`, default = the last
//! node (new) or the asset's current length (overwrite).
//!
//! `track.solo` is deliberately NOT an automation target (v215: momentary
//! audition switch, per-bar solo curves would make exports
//! non-deterministic).

use serde_json::{Value, json};

use crate::automation::{self as au, Automation, Node};
use crate::mcp::tools::{ToolDef, ToolError, ToolResult};

use super::{App, MAX_LOOPS};

pub fn register(v: &mut Vec<ToolDef>) {
    v.push(ToolDef {
        name: "automation.list",
        description: "Every automation asset (`.slauto` lane): id, name, target id + human \
                      label, length, node count and WHERE it is placed (clip addresses \
                      track/lane/index/position). Also the write-automation recorders: which \
                      tracks are armed and how many controls each has captured so far. \
                      Read-only.",
        schema: json!({"type": "object", "properties": {}}),
        read: true,
        destructive: false,
        idempotent: true,
        execute: automation_list,
    });
    v.push(ToolDef {
        name: "automation.get",
        description: "One automation asset in full: target, length, and every node {t samples, \
                      v native unit, c curvature} plus the unit range of its target and its \
                      clip placements. Read-only.",
        schema: json!({
            "type": "object",
            "properties": {
                "asset": {"type": "integer", "description": "automation asset id (automation.list)"},
            },
            "required": ["asset"],
        }),
        read: true,
        destructive: false,
        idempotent: true,
        execute: automation_get,
    });
    v.push(ToolDef {
        name: "automation.write",
        description: "Write an automation curve through the manager's own save bodies. With \
                      `asset`: OVERWRITE that automation asset in place (curve + its .slauto \
                      file; `target` optional, defaults to the asset's own). A curve from a \
                      library folder becomes this project's own asset and the library file stays \
                      as it is; the ack's `file` is null until the project is saved. Without: create a \
                      NEW asset (`name`, `target` and `track` required) and place it as a clip \
                      on `track` at `position` | `seconds` | `bar` (default: the playhead, snapped). \
                      `nodes`: [{t samples, v native unit, c curvature -1..1 optional}] \
                      (>= 2, strictly increasing t within 0..length). `target`: track.vol | \
                      track.gain | track.pan | track.mute | master.vol | master.tempo | \
                      synth:<param> | fx:<row>:<param>. On Granular's grain, density, spray, \
                      pitch, scatter and scan, synth:<param> spans the older, smaller range; add \
                      `:full` (synth:<param>:full) for all of it (logarithmic for grain, density and spray). Node values must sit inside the \
                      target's range (vol 0..2, gain 0..3.162, pan -1..1, mute 0..1, tempo \
                      20..300, plugin params 0..1). Length: `len_samples` | `len_seconds` | \
                      `len_bars`. Everything is validated BEFORE anything is written; the ack \
                      is the asset re-read from the table.",
        schema: json!({
            "type": "object",
            "properties": {
                "asset": {"type": "integer", "description": "overwrite this automation asset (omit to create a new one)"},
                "name": {"type": "string", "description": "new asset name (file stem; required when creating)"},
                "target": {"type": "string", "description": "automation target id (required when creating)"},
                "track": {"type": "integer", "description": "0-based track the new clip is placed on (required when creating)"},
                "position": {"type": "integer", "description": "new clip start in samples (default: playhead, snapped)"},
                "seconds": {"type": "number", "description": "new clip start in seconds (alternative to position)"},
                "bar": {"type": "integer", "description": "new clip start = this 1-based bar (alternative to position)"},
                "len_samples": {"type": "integer", "description": "curve length in samples"},
                "len_seconds": {"type": "number", "description": "curve length in seconds (alternative)"},
                "len_bars": {"type": "number", "description": "curve length in bars of the metronome grid (alternative)"},
                "nodes": {
                    "type": "array",
                    "description": "curve nodes, t strictly increasing",
                    "items": {
                        "type": "object",
                        "properties": {
                            "t": {"type": "integer", "description": "samples from the lane start"},
                            "v": {"type": "number", "description": "value in the target's native unit"},
                            "c": {"type": "number", "description": "segment curvature -1..1 (0 = linear)"},
                        },
                        "required": ["t", "v"],
                    },
                },
            },
            "required": ["nodes"],
        }),
        read: false,
        destructive: false,
        idempotent: false,
        execute: automation_write,
    });
    v.push(ToolDef {
        name: "automation.record",
        description: "Arm / stop write-automation recording on one track (the strip's `auto` \
                      source: set `armed` true | false). Arming starts the transport; every \
                      core mixer control moved while armed (mixer.set vol / gain / pan / mute, \
                      the master controls, GUI) is captured, and STOPPING bounces each moved \
                      control into its own automation asset + clip at the take's start \u{2014} \
                      the ack names the new asset ids. Set semantics: arming an armed track or \
                      stopping an idle one is a no-op that says so. Stopping leaves the \
                      transport running (transport.set to stop it).",
        schema: json!({
            "type": "object",
            "properties": {
                "track": {"type": "integer", "description": "0-based track"},
                "armed": {"type": "boolean", "description": "true = arm (starts the transport), false = stop + bounce"},
            },
            "required": ["track", "armed"],
        }),
        read: false,
        destructive: false,
        idempotent: true,
        execute: automation_record,
    });
}

// ── helpers ───────────────────────────────────────────────────────────────

fn want_track(app: &App, args: &Value) -> Result<usize, ToolError> {
    let t = args
        .get("track")
        .and_then(|t| t.as_u64())
        .ok_or_else(|| ToolError::invalid("needs an integer \"track\" (0-based)"))?;
    if t >= app.n_tracks as u64 || t >= MAX_LOOPS as u64 {
        return Err(ToolError::out_of_range(format!(
            "track {t} does not exist \u{2014} this project has {} track(s): 0..{}",
            app.n_tracks,
            app.n_tracks - 1
        )));
    }
    Ok(t as usize)
}

/// Target id grammar: the six core controls, or `synth:<n>` /
/// `synth:<n>:full` / `fx:<row>:<n>` with integer indices.
fn valid_target(t: &str) -> bool {
    match t {
        au::TARGET_TRACK_VOL
        | au::TARGET_TRACK_GAIN
        | au::TARGET_TRACK_PAN
        | au::TARGET_TRACK_MUTE
        | au::TARGET_MASTER_VOL
        | au::TARGET_MASTER_TEMPO => true,
        _ => {
            let ints = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
            if let Some(n) = t.strip_prefix("synth:") {
                ints(n.strip_suffix(":full").unwrap_or(n))
            } else if let Some(r) = t.strip_prefix("fx:") {
                r.split_once(':').is_some_and(|(a, b)| ints(a) && ints(b))
            } else {
                false
            }
        }
    }
}

fn placements(app: &App, id: u32) -> Vec<Value> {
    let mut out = Vec::new();
    for (t, tr) in app.arr.tracks.iter().enumerate().take(app.n_tracks) {
        for (k, lane) in tr.lanes.iter().enumerate() {
            for (i, c) in lane.clips.iter().enumerate() {
                if c.asset == id {
                    out.push(json!({"track": t, "lane": k, "index": i, "position": c.pos}));
                }
            }
        }
    }
    out
}

fn nodes_json(a: &Automation) -> Vec<Value> {
    a.nodes
        .iter()
        .map(|n| json!({"t": n.t, "v": n.v, "c": n.c}))
        .collect()
}

fn asset_row(app: &App, k: usize, full: bool) -> Option<Value> {
    let a = app.assets.get(k)?;
    let au = a.automation.as_ref()?;
    let (lo, hi) = au::target_range(&au.target);
    let mut v = json!({
        "asset": a.id,
        "name": a.name,
        "target": au.target,
        "target_label": au::describe_target(&au.target),
        "len_samples": au.len_samples,
        "nodes": au.nodes.len(),
        "clips": placements(app, a.id),
    });
    if full {
        v["nodes"] = json!(nodes_json(au));
        v["range"] = json!({"min": lo, "max": hi});
    }
    Some(v)
}

fn find_auto(app: &App, args: &Value) -> Result<usize, ToolError> {
    let id = args
        .get("asset")
        .and_then(|a| a.as_u64())
        .ok_or_else(|| ToolError::invalid("needs an integer \"asset\" (automation.list)"))?;
    let k = app
        .assets
        .iter()
        .position(|a| a.id as u64 == id)
        .ok_or_else(|| ToolError::not_found(format!("no asset {id} \u{2014} re-run automation.list")))?;
    if app.assets[k].automation.is_none() {
        return Err(ToolError::wrong_kind(format!(
            "asset {id} is not an automation asset (it is {}) \u{2014} automation.list shows the lanes",
            if app.assets[k].is_midi() { "midi" } else { "audio" }
        )));
    }
    Ok(k)
}

// ── tools ─────────────────────────────────────────────────────────────────

fn automation_list(app: &mut App, _args: &Value) -> ToolResult {
    let rows: Vec<Value> = (0..app.assets.len())
        .filter_map(|k| asset_row(app, k, false))
        .collect();
    let rec: Vec<Value> = (0..app.n_tracks.min(app.auto_rec.len()))
        .filter(|&t| app.auto_rec[t].armed)
        .map(|t| {
            json!({
                "track": t,
                "captured_controls": app.auto_rec[t].caps.iter().map(|c| c.target.clone()).collect::<Vec<_>>(),
            })
        })
        .collect();
    Ok(json!({"automation": rows, "recording": rec}))
}

fn automation_get(app: &mut App, args: &Value) -> ToolResult {
    let k = find_auto(app, args)?;
    Ok(asset_row(app, k, true).expect("find_auto proved an automation asset"))
}

fn parse_nodes(args: &Value) -> Result<Vec<Node>, ToolError> {
    let arr = args
        .get("nodes")
        .and_then(|n| n.as_array())
        .ok_or_else(|| ToolError::invalid("needs a \"nodes\" array of {t, v[, c]}"))?;
    if arr.len() < 2 {
        return Err(ToolError::invalid("a curve needs at least 2 nodes"));
    }
    let mut out: Vec<Node> = Vec::with_capacity(arr.len());
    for (n, row) in arr.iter().enumerate() {
        let t = row
            .get("t")
            .and_then(|t| t.as_i64())
            .ok_or_else(|| ToolError::invalid(format!("nodes[{n}].t must be an integer sample count")))?;
        let v = row
            .get("v")
            .and_then(|v| v.as_f64())
            .filter(|v| v.is_finite())
            .ok_or_else(|| ToolError::invalid(format!("nodes[{n}].v must be a finite number")))?
            as f32;
        let c = match row.get("c") {
            None | Some(Value::Null) => 0.0,
            Some(c) => c
                .as_f64()
                .filter(|c| c.is_finite() && (-1.0..=1.0).contains(c))
                .ok_or_else(|| ToolError::out_of_range(format!("nodes[{n}].c must be within -1..1, got {c}")))?
                as f32,
        };
        if t < 0 {
            return Err(ToolError::out_of_range(format!("nodes[{n}].t {t} is before the lane start (>= 0)")));
        }
        if let Some(prev) = out.last() {
            if t <= prev.t {
                return Err(ToolError::invalid(format!(
                    "nodes must have strictly increasing t \u{2014} nodes[{n}].t {t} <= {}",
                    prev.t
                )));
            }
        }
        out.push(Node { t, v, c });
    }
    Ok(out)
}

/// `len_samples` | `len_seconds` | `len_bars` (at most one) → samples.
fn parse_len(app: &App, args: &Value) -> Result<Option<i64>, ToolError> {
    let ls = match args.get("len_samples") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            v.as_i64()
                .filter(|n| *n >= 1)
                .ok_or_else(|| ToolError::invalid(format!("len_samples must be an integer >= 1, got {v}")))?,
        ),
    };
    let lsec = match args.get("len_seconds") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            v.as_f64()
                .filter(|s| s.is_finite() && *s > 0.0)
                .ok_or_else(|| ToolError::invalid(format!("len_seconds must be a number > 0, got {v}")))?,
        ),
    };
    let lbars = match args.get("len_bars") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            v.as_f64()
                .filter(|s| s.is_finite() && *s > 0.0)
                .ok_or_else(|| ToolError::invalid(format!("len_bars must be a number > 0, got {v}")))?,
        ),
    };
    if [ls.is_some(), lsec.is_some(), lbars.is_some()].iter().filter(|b| **b).count() > 1 {
        return Err(ToolError::invalid("give ONE of len_samples | len_seconds | len_bars"));
    }
    if (lsec.is_some() || lbars.is_some()) && app.sample_rate == 0 {
        return Err(ToolError::busy("the audio engine is not ready yet (sample rate unknown) \u{2014} retry shortly"));
    }
    let n = if let Some(n) = ls {
        Some(n)
    } else if let Some(s) = lsec {
        Some((s * app.sample_rate as f64).round() as i64)
    } else {
        lbars.map(|b| (b * app.bar_samples() as f64).round() as i64)
    };
    Ok(n.map(|n| n.max(1)))
}

fn automation_write(app: &mut App, args: &Value) -> ToolResult {
    let nodes = parse_nodes(args)?;
    let over: Option<usize> = match args.get("asset") {
        None | Some(Value::Null) => None,
        Some(_) => Some(find_auto(app, args)?),
    };
    let target = match args.get("target") {
        None | Some(Value::Null) => match over {
            Some(k) => app.assets[k].automation.as_ref().map(|a| a.target.clone()).unwrap_or_default(),
            None => return Err(ToolError::invalid("creating a lane needs a \"target\" (e.g. track.vol)")),
        },
        Some(v) => v
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| ToolError::invalid(format!("target must be a string, got {v}")))?,
    };
    if !valid_target(&target) {
        return Err(ToolError::invalid(format!(
            "target \u{201c}{target}\u{201d} is not an automation target \u{2014} use track.vol | \
             track.gain | track.pan | track.mute | master.vol | master.tempo | synth:<param> | \
             fx:<row>:<param>"
        )));
    }
    let len = match parse_len(app, args)? {
        Some(n) => n,
        None => match over {
            Some(k) => app.assets[k].automation.as_ref().map(|a| a.len_samples).unwrap_or(1),
            None => nodes.last().map(|n| n.t).unwrap_or(1).max(1),
        },
    };
    let (lo, hi) = au::target_range(&target);
    for (n, nd) in nodes.iter().enumerate() {
        if nd.t > len {
            return Err(ToolError::out_of_range(format!(
                "nodes[{n}].t {} is past the curve length {len} samples \u{2014} lengthen it (len_samples | len_seconds | len_bars)",
                nd.t
            )));
        }
        if nd.v < lo - 1e-4 || nd.v > hi + 1e-4 {
            return Err(ToolError::out_of_range(format!(
                "nodes[{n}].v {} is outside {} range {lo}..{hi}",
                nd.v,
                au::describe_target(&target)
            )));
        }
    }
    // Creation needs a name, a track and a placement — validated up front.
    let create = if over.is_none() {
        let name = args
            .get("name")
            .and_then(|n| n.as_str())
            .filter(|n| !n.trim().is_empty())
            .ok_or_else(|| ToolError::invalid("creating a lane needs a non-empty \"name\""))?
            .to_string();
        let track = want_track(app, args)?;
        super::mcp_clips::writable(app, track)?;
        let at = super::mcp_clips::pos_trio(app, args)?;
        Some((name, track, at))
    } else {
        None
    };
    let mut auto = Automation { target: target.clone(), len_samples: len, nodes };
    auto.normalize(0, f32::INFINITY);
    let json = auto
        .to_json()
        .map_err(|e| ToolError::invalid(format!("curve does not serialize: {e}")))?;
    let (k, said) = match (over, create) {
        (Some(k), _) => {
            // v2490: one undo step, like a curve saved in the manager.
            let written = app.own_step(|app| {
                let old = app.assets[k].automation.clone();
                let name = app.write_auto_asset_over(k, &auto, &json)?;
                app.record_asset_curve(k, old);
                Some(name)
            });
            let Some(nm) = written else {
                return Err(ToolError::invalid(format!(
                    "the .slauto file could not be written \u{2014} {}",
                    app.assets[k].path.display()
                )));
            };
            app.push_project();
            app.status = format!("MCP: automation \u{201c}{nm}\u{201d} saved");
            (k, app.status.clone())
        }
        (None, Some((name, track, at))) => {
            let n0 = app.assets.len();
            let Some((id, Some(lane))) = app.create_auto_asset_at(&auto, &json, &name, track, at) else {
                return Err(ToolError::invalid(format!(
                    "the lane was not created \u{2014} {}",
                    app.status
                )));
            };
            let k = app
                .assets
                .iter()
                .position(|a| a.id == id && a.automation.is_some())
                .filter(|_| app.assets.len() == n0 + 1)
                .ok_or_else(|| ToolError::invalid("the new asset did not land in the table"))?;
            app.status = format!("MCP: automation asset {id} placed on {} lane {}", app.trk_phrase(track), lane + 1);
            (k, app.status.clone())
        }
        (None, None) => unreachable!("create is Some whenever over is None"),
    };
    // Observed-then-ack: the row from the table + the file read back.
    // v3460: a curve taken over from a library has no file until the project
    // is saved.
    let mut row = asset_row(app, k, true).expect("automation asset");
    row["file"] = Value::Null;
    if !app.assets[k].dirty {
        let path = app.assets[k].path.clone();
        let back = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| Automation::from_json(&t).ok())
            .ok_or_else(|| ToolError::invalid(format!("written but the file does not read back: {}", path.display())))?;
        row["file"] = json!({"path": path.to_string_lossy(), "nodes": back.nodes.len(), "len_samples": back.len_samples});
    }
    Ok(json!({"asset": row, "overwrote": over.is_some(), "status": said}))
}

fn automation_record(app: &mut App, args: &Value) -> ToolResult {
    let t = want_track(app, args)?;
    let want = args
        .get("armed")
        .and_then(|a| a.as_bool())
        .ok_or_else(|| ToolError::invalid("needs a boolean \"armed\""))?;
    let armed = app.auto_rec[t].armed;
    if want == armed {
        app.status = format!(
            "MCP: {} automation recorder already {}",
            app.trk_phrase(t),
            if armed { "armed" } else { "idle" }
        );
        return Ok(json!({
            "track": t,
            "armed": armed,
            "changed": false,
            "new_assets": [],
            "status": app.status,
        }));
    }
    if app.sample_rate == 0 {
        return Err(ToolError::busy("the audio engine is not ready yet (sample rate unknown) \u{2014} retry shortly"));
    }
    if want {
        super::mcp_clips::writable(app, t)?;
    }
    let ids_before: Vec<u32> = app.assets.iter().map(|a| a.id).collect();
    app.toggle_auto_rec(t); // arm, or stop-and-bounce — the strip's own body
    let now = app.auto_rec[t].armed;
    let new_assets: Vec<Value> = (0..app.assets.len())
        .filter(|&k| !ids_before.contains(&app.assets[k].id))
        .filter_map(|k| asset_row(app, k, false))
        .collect();
    let said = app.status.clone();
    app.status = format!("MCP: {said}");
    Ok(json!({
        "track": t,
        "armed": now,
        "changed": now != armed,
        "new_assets": new_assets,
        "transport_playing": app.backend.engine.transport_on(),
        "status": app.status,
    }))
}

#[cfg(test)]
mod tests;
