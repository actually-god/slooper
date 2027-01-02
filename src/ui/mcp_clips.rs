//! v291/MCP-08 — arrangement clips over MCP: `clips.list` / `clips.move` /
//! `clips.split` / `clips.delete` / `clips.trim` (board card t_2775f909,
//! slice 3; spine docs/MCP-DESIGN.md D3–D7).
//!
//! Before this module an agent could create assets and instruments but not
//! ARRANGE them. A child module of `ui` (the mcp_transport precedent): every
//! write rides the exact seam the mouse path uses —
//!
//! - move  → `Arrangement::move_clip` (drag, same index) then
//!   `Arrangement::move_clip_to` (the vertical drag / right-click
//!   "Move to track" body; lane == lane count = "new child lane"),
//! - split → `App::split_clips_at` (v291 extraction of the S key's body,
//!   v120 id remap included),
//! - delete → `App::delete_clips` (v291 extraction of Delete / Ctrl+X),
//! - trim  → `App::apply_clip_edge` (v291 extraction of the edge-resize
//!   drag's math: pos / cut / pre_pad / play_len),
//!
//! so the tool surface cannot drift from the GUI. Nothing here pokes
//! `arr` clip fields (source-pinned).
//!
//! ## Addressing (the spike's decision)
//!
//! A clip is addressed by `(track, lane, index)` — 0-based, `index` = its
//! position in the lane's clip Vec, exactly what `clips.list` returns.
//! These are table indices and SHIFT (a delete or split moves every later
//! clip of the lane; a lane/track move re-appends). Three laws keep an agent
//! from silently hitting a neighbour:
//!
//! 1. the address is RE-VALIDATED on every write (bounds → `not_found`);
//! 2. an optional per-address stale guard (`expect_asset`, `expect_pos`)
//!    refuses with `not_found` when the clip there is no longer the one the
//!    agent listed — the agent opts in per call;
//! 3. every ack is OBSERVED: it re-reads the arrangement and names the NEW
//!    address(es) of what it touched (move: the clip's new
//!    `(track, lane, index)`; split: both halves; delete: the affected
//!    lanes' fresh rows), never an echo of the request.
//!
//! Selection ids are table indices too: a write that shifts indices
//! (delete, split, lane/track move) clears the GUI selection and disarms
//! the grid gestures (the Delete key's own rule); a pure position move or
//! trim keeps the selection.
//!
//! Units: positions are engine SAMPLES (`position`), plus `seconds` and
//! 1-based `bar` convenience inputs (transport.set's trio). Trim edges are
//! absolute timeline samples. Overlap law: manual placement may overlap
//! freely (the grid's own rule) — same-lane overlaps crossfade (v3290:
//! unless `auto_xf` is off); the move ack reports the crossfades the moved
//! clip now sits in.
//!
//! Track add / remove / rename: NO GUI seam exists — the track count is the
//! Settings `n_tracks` (already `settings.set`) and tracks carry no names
//! (the UI paints "Track N"). Not invented here; documented in docs/MCP.md.

use serde_json::{Value, json};

use crate::arrange::Clip;
use crate::mcp::tools::{ToolDef, ToolError, ToolResult};

use super::{App, CLIP_PALETTE_NAMES, ClipResize};

/// Sanity ceiling for any timeline sample an agent supplies (~2^40 samples
/// is days of audio; a runaway value would only wrap arithmetic).
const MAX_POS: u64 = 1 << 40;

// ── registration ──────────────────────────────────────────────────────────

fn addr_props() -> Value {
    json!({
        "track": {"type": "integer", "description": "0-based track index (clips.list)"},
        "lane": {"type": "integer", "description": "0-based lane index within the track (0 = the track itself, 1.. = child lanes)"},
        "index": {"type": "integer", "description": "0-based clip index within the lane, as clips.list returned it — SHIFTS after a delete/split/move"},
        "expect_asset": {"type": "integer", "description": "optional stale guard: refuse unless the clip there still places this asset id"},
        "expect_pos": {"type": "integer", "description": "optional stale guard: refuse unless the clip there still starts at this sample"},
    })
}

pub fn register(v: &mut Vec<ToolDef>) {
    v.push(ToolDef {
        name: "clips.list",
        description: "The arrangement: per track and lane, every clip with its address \
                      (track, lane, index) and its asset, kind (audio | midi | automation), \
                      timeline position/length/end in samples, source trim (`cut` = source \
                      samples skipped at the start, `pre_pad` = silence prepended, `play_len` \
                      = bounded length or null = open to the source end), gain, fades, color \
                      and whether the clip is GUI-selected. Optional `track` / `lane` \
                      filters. Addresses are table indices — re-list after any write that \
                      names a shift. Read-only.",
        schema: json!({
            "type": "object",
            "properties": {
                "track": {"type": "integer", "description": "only this 0-based track"},
                "lane": {"type": "integer", "description": "only this 0-based lane (needs track)"},
            },
        }),
        read: true,
        destructive: false,
        idempotent: true,
        execute: clips_list,
    });
    let mut mv = addr_props();
    {
        let o = mv.as_object_mut().unwrap();
        o.insert("position".into(), json!({"type": "integer", "description": "new clip start in engine samples (>= 0)"}));
        o.insert("seconds".into(), json!({"type": "number", "description": "new clip start in seconds (alternative to position)"}));
        o.insert("bar".into(), json!({"type": "integer", "description": "new clip start = the start of this 1-based bar (alternative to position)"}));
        o.insert("to_track".into(), json!({"type": "integer", "description": "move the clip to this 0-based track (the 'Move to track' menu / vertical drag)"}));
        o.insert("to_lane".into(), json!({"type": "integer", "description": "destination lane: 0..lane-count of the destination track; == lane count appends a NEW child lane ('new child lane'). Default = keep the lane slot"}));
    }
    v.push(ToolDef {
        name: "clips.move",
        description: "Move one clip through the grid's own seams: a new start (`position` | \
                      `seconds` | `bar`), another lane (`to_lane`) and/or another track \
                      (`to_track`). All inputs validated BEFORE any is applied. Overlaps are \
                      allowed (additive; same-lane overlaps crossfade). A lane/track move \
                      re-appends the clip at the END of the destination lane, so the ack names \
                      its NEW address — and later clips of the source lane shift down by one. \
                      Echoes the observed row, its crossfades, and the status line.",
        schema: json!({
            "type": "object",
            "properties": mv,
            "required": ["track", "lane", "index"],
        }),
        read: false,
        destructive: false,
        idempotent: true,
        execute: clips_move,
    });
    let mut sp = addr_props();
    {
        let o = sp.as_object_mut().unwrap();
        o.insert("position".into(), json!({"type": "integer", "description": "cut point in engine samples; must lie STRICTLY inside the clip (default = the playhead, the S key's rule)"}));
        o.insert("seconds".into(), json!({"type": "number", "description": "cut point in seconds (alternative to position)"}));
        o.insert("bar".into(), json!({"type": "integer", "description": "cut at the start of this 1-based bar (alternative to position)"}));
    }
    v.push(ToolDef {
        name: "clips.split",
        description: "Split one clip in two at a timeline sample (the S key's body, v120 \
                      semantics): the left half keeps the clip's index and its fade-in, the \
                      right half is inserted at index+1 (every later clip of the lane shifts \
                      by one) and keeps the fade-out. Works on audio and MIDI clips. Refused \
                      when the cut is not strictly inside the clip. The ack names BOTH \
                      halves' observed rows. Clears the GUI selection (its ids shift).",
        schema: json!({
            "type": "object",
            "properties": sp,
            "required": ["track", "lane", "index"],
        }),
        read: false,
        destructive: false,
        idempotent: false,
        execute: clips_split,
    });
    let mut del = addr_props();
    del.as_object_mut().unwrap().insert(
        "clips".into(),
        json!({
            "type": "array",
            "description": "batch form: several addresses {track, lane, index[, expect_asset, expect_pos]} resolved against the SAME listing and removed together (use this instead of N calls — single deletes shift indices). Alternative to the flat track/lane/index",
            "items": {"type": "object"},
        }),
    );
    v.push(ToolDef {
        name: "clips.delete",
        description: "Remove clips from the arrangement (the Delete key's body; the assets \
                      STAY in the rack). One clip by flat `track`/`lane`/`index`, or several \
                      via `clips` — all validated first, then removed against one consistent \
                      listing (a bad or stale address removes NOTHING). Later clips of each \
                      lane shift down; the ack returns the affected lanes' fresh rows. Clears \
                      the GUI selection.",
        schema: json!({"type": "object", "properties": del}),
        read: false,
        destructive: true,
        idempotent: false,
        execute: clips_delete,
    });
    let mut tr = addr_props();
    {
        let o = tr.as_object_mut().unwrap();
        o.insert("start".into(), json!({"type": "integer", "description": "new LEFT edge: absolute timeline sample (moves pos, eats/reveals source via cut, or prepends silence via pre_pad — the left-edge drag). MIDI/automation clips cannot reach left of their own source start"}));
        o.insert("end".into(), json!({"type": "integer", "description": "new RIGHT edge: absolute timeline sample (play_len; past the source end pads silence — the right-edge drag)"}));
    }
    v.push(ToolDef {
        name: "clips.trim",
        description: "Trim one clip's edges through the edge-resize drag's own math: `start` \
                      (new left edge) and/or `end` (new right edge), absolute timeline \
                      samples, at least one. An audio or MIDI asset is never touched. `end` \
                      past the end of an automation clip's curve makes the curve longer, \
                      unless the clip already repeats it. The index does not change. Edges \
                      the grid would clamp (e.g. a MIDI clip's left edge past its source \
                      origin) are clamped identically and the ack says `clamped`. Echoes the \
                      observed row.",
        schema: json!({
            "type": "object",
            "properties": tr,
            "required": ["track", "lane", "index"],
        }),
        read: false,
        destructive: false,
        idempotent: true,
        execute: clips_trim,
    });
}

// ── argument helpers ──────────────────────────────────────────────────────

fn req_idx(args: &Value, key: &str) -> Result<usize, ToolError> {
    match args.get(key) {
        Some(v) => v
            .as_u64()
            .map(|n| n as usize)
            .ok_or_else(|| ToolError::invalid(format!("{key} must be a non-negative integer, got {v}"))),
        None => Err(ToolError::invalid(format!("{key} is required (0-based)"))),
    }
}

fn opt_idx(args: &Value, key: &str) -> Result<Option<usize>, ToolError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .map(|n| Some(n as usize))
            .ok_or_else(|| ToolError::invalid(format!("{key} must be a non-negative integer, got {v}"))),
    }
}

fn opt_pos(args: &Value, key: &str) -> Result<Option<u64>, ToolError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => match v.as_u64() {
            Some(n) if n <= MAX_POS => Ok(Some(n)),
            Some(n) => Err(ToolError::out_of_range(format!("{key} {n} is beyond the sane timeline ceiling {MAX_POS}"))),
            None => Err(ToolError::invalid(format!("{key} must be a non-negative integer sample, got {v}"))),
        },
    }
}

/// `position` | `seconds` | `bar` → engine samples (at most ONE may be given).
pub(super) fn pos_trio(app: &App, args: &Value) -> Result<Option<u64>, ToolError> {
    let samples = opt_pos(args, "position")?;
    let secs = match args.get("seconds") {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_f64() {
            Some(s) if s.is_finite() && s >= 0.0 => Some(s),
            _ => return Err(ToolError::invalid(format!("seconds must be a finite number >= 0, got {v}"))),
        },
    };
    let bar = match args.get("bar") {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_u64() {
            Some(b) if b >= 1 => Some(b),
            _ => return Err(ToolError::invalid(format!("bar is 1-based (the first bar is 1), got {v}"))),
        },
    };
    if [samples.is_some(), secs.is_some(), bar.is_some()].iter().filter(|b| **b).count() > 1 {
        return Err(ToolError::invalid("give ONE of position | seconds | bar, not several"));
    }
    if (secs.is_some() || bar.is_some()) && app.sample_rate == 0 {
        return Err(ToolError::busy("the audio engine is not ready yet (sample rate unknown) \u{2014} retry shortly"));
    }
    let p = if let Some(p) = samples {
        Some(p)
    } else if let Some(s) = secs {
        Some((s * app.sample_rate as f64).round() as u64)
    } else {
        bar.map(|b| (b - 1).saturating_mul(app.bar_samples()))
    };
    match p {
        Some(p) if p > MAX_POS => Err(ToolError::out_of_range(format!("position {p} is beyond the sane timeline ceiling {MAX_POS}"))),
        other => Ok(other),
    }
}

/// An address plus its optional stale guards.
#[derive(Clone, Copy, Debug)]
struct Addr {
    t: usize,
    k: usize,
    i: usize,
    expect_asset: Option<u64>,
    expect_pos: Option<u64>,
}

impl Addr {
    fn id(&self) -> (usize, usize, usize) {
        (self.t, self.k, self.i)
    }
}

fn parse_addr(args: &Value) -> Result<Addr, ToolError> {
    Ok(Addr {
        t: req_idx(args, "track")?,
        k: req_idx(args, "lane")?,
        i: req_idx(args, "index")?,
        expect_asset: opt_pos(args, "expect_asset")?,
        expect_pos: opt_pos(args, "expect_pos")?,
    })
}

/// Re-validate an address against the LIVE arrangement (law 1) and its
/// stale guards (law 2). Returns the clip by value.
fn resolve(app: &App, a: &Addr) -> Result<Clip, ToolError> {
    if a.t >= app.n_tracks.min(app.arr.tracks.len()) {
        return Err(ToolError::not_found(format!(
            "no track {} (the project has {} tracks, 0-based)",
            a.t, app.n_tracks
        )));
    }
    let tr = &app.arr.tracks[a.t];
    let Some(lane) = tr.lanes.get(a.k) else {
        return Err(ToolError::not_found(format!(
            "track {} has {} lane(s); no lane {} (0-based) \u{2014} re-run clips.list",
            a.t,
            tr.lanes.len(),
            a.k
        )));
    };
    let Some(cl) = lane.clips.get(a.i).copied() else {
        return Err(ToolError::not_found(format!(
            "track {} lane {} holds {} clip(s); no index {} \u{2014} indices shift after a delete/split/move, re-run clips.list",
            a.t,
            a.k,
            lane.clips.len(),
            a.i
        )));
    };
    if let Some(ea) = a.expect_asset {
        if cl.asset as u64 != ea {
            return Err(ToolError::not_found(format!(
                "stale address: (track {}, lane {}, index {}) now places asset {} but expect_asset was {ea} \u{2014} re-run clips.list",
                a.t, a.k, a.i, cl.asset
            )));
        }
    }
    if let Some(ep) = a.expect_pos {
        if cl.pos != ep {
            return Err(ToolError::not_found(format!(
                "stale address: (track {}, lane {}, index {}) now starts at {} but expect_pos was {ep} \u{2014} re-run clips.list",
                a.t, a.k, a.i, cl.pos
            )));
        }
    }
    writable(app, a.t)?;
    Ok(cl)
}

/// v3520: a read-only track refuses every clip write, as it does in the GUI.
pub(super) fn writable(app: &App, t: usize) -> Result<(), ToolError> {
    if app.track_read_only(t) {
        return Err(ToolError::wrong_kind(format!(
            "{} is read-only \u{2014} its clips cannot be changed until that is turned off",
            app.trk_phrase(t)
        )));
    }
    Ok(())
}

// ── observed rows ─────────────────────────────────────────────────────────

fn kind_of(app: &App, asset: u32) -> &'static str {
    match app.assets.get(asset as usize) {
        Some(a) if a.is_auto() => "automation",
        Some(a) if a.is_midi() => "midi",
        Some(_) => "audio",
        None => "missing",
    }
}

/// The ONE row fragment: `clips.list` returns it, every write's ack echoes
/// it (observed-then-ack through the same reader).
fn clip_row(app: &App, id: (usize, usize, usize), cl: &Clip) -> Value {
    let alen = app.asset_len(cl.asset);
    json!({
        "track": id.0,
        "lane": id.1,
        "index": id.2,
        "asset": cl.asset,
        "asset_name": app.assets.get(cl.asset as usize).map(|a| a.name.clone()),
        "kind": kind_of(app, cl.asset),
        "position": cl.pos,
        "length": cl.span(alen),
        "end": cl.end(alen),
        "cut": cl.cut,
        "pre_pad": cl.pre_pad,
        "play_len": cl.play_len,
        "source_len": alen,
        "gain": cl.gain,
        "fade_in": cl.fade_in,
        "fade_out": cl.fade_out,
        "color": cl.color,
        "color_name": cl.color.and_then(|c| CLIP_PALETTE_NAMES.get(c as usize).copied()),
        "selected": app.sel_clips.contains(&id),
    })
}

fn row_at(app: &App, id: (usize, usize, usize)) -> Value {
    app.arr
        .tracks
        .get(id.0)
        .and_then(|t| t.lanes.get(id.1))
        .and_then(|l| l.clips.get(id.2))
        .map(|c| clip_row(app, id, c))
        .unwrap_or(Value::Null)
}

fn lane_rows(app: &App, t: usize, k: usize) -> Vec<Value> {
    app.arr.tracks[t].lanes[k]
        .clips
        .iter()
        .enumerate()
        .map(|(i, c)| clip_row(app, (t, k, i), c))
        .collect()
}

/// The automatic crossfades the clip at `id` sits in; none while they are off.
fn crossfades(app: &App, id: (usize, usize, usize)) -> Vec<Value> {
    if !app.auto_xf {
        return Vec::new();
    }
    let alen = |a: u32| app.assets.get(a as usize).map_or(0, |a| a.samples());
    let me = (id.1, id.2);
    app.arr
        .auto_pairs(id.0, &alen, &|_, _| true)
        .into_iter()
        .filter(|p| p.from == me || p.to == me)
        .map(|p| {
            let (other, fades) = if p.from == me { (p.to, "out") } else { (p.from, "in") };
            json!({
                "with_lane": other.0,
                "with_index": other.1,
                "start": p.start,
                "end": p.end,
                "fades": fades,
            })
        })
        .collect()
}

// ── clips.list ────────────────────────────────────────────────────────────

fn clips_list(app: &mut App, args: &Value) -> ToolResult {
    let nt = app.n_tracks.min(app.arr.tracks.len());
    let track = opt_idx(args, "track")?;
    let lane = opt_idx(args, "lane")?;
    if lane.is_some() && track.is_none() {
        return Err(ToolError::invalid("lane filter needs track"));
    }
    if let Some(t) = track {
        if t >= nt {
            return Err(ToolError::out_of_range(format!("track must be 0..{} (0-based), got {t}", nt.saturating_sub(1))));
        }
        if let Some(k) = lane {
            let nl = app.arr.tracks[t].lanes.len();
            if k >= nl {
                return Err(ToolError::out_of_range(format!("track {t} has {nl} lane(s); lane must be 0..{}, got {k}", nl - 1)));
            }
        }
    }
    let mut tracks: Vec<Value> = Vec::new();
    let mut total = 0usize;
    for t in 0..nt {
        if track.is_some_and(|x| x != t) {
            continue;
        }
        let mut lanes: Vec<Value> = Vec::new();
        for k in 0..app.arr.tracks[t].lanes.len() {
            if lane.is_some_and(|x| x != k) {
                continue;
            }
            let rows = lane_rows(app, t, k);
            total += rows.len();
            lanes.push(json!({"lane": k, "clips": rows}));
        }
        tracks.push(json!({"track": t, "lane_count": app.arr.tracks[t].lanes.len(), "lanes": lanes}));
    }
    Ok(json!({
        "tracks": tracks,
        "clip_count": total,
        "n_tracks": app.n_tracks,
        "sample_rate": app.sample_rate,
        "project_len": app.backend.engine.proj_len(),
        "selected": app.sel_clips.len(),
    }))
}

// ── clips.move ────────────────────────────────────────────────────────────

fn clips_move(app: &mut App, args: &Value) -> ToolResult {
    let a = parse_addr(args)?;
    let to_track = opt_idx(args, "to_track")?;
    let to_lane = opt_idx(args, "to_lane")?;
    let new_pos = pos_trio(app, args)?;
    if new_pos.is_none() && to_track.is_none() && to_lane.is_none() {
        return Err(ToolError::invalid(
            "clips.move needs at least one of position | seconds | bar | to_track | to_lane",
        ));
    }
    resolve(app, &a)?;
    let dest_t = to_track.unwrap_or(a.t);
    if dest_t >= app.n_tracks.min(app.arr.tracks.len()) {
        return Err(ToolError::out_of_range(format!(
            "to_track must be 0..{} (0-based), got {dest_t}",
            app.n_tracks.saturating_sub(1)
        )));
    }
    writable(app, dest_t)?;
    let dest_nl = app.arr.tracks[dest_t].lanes.len();
    let dest_k = to_lane.unwrap_or(a.k);
    // `dest_nl` itself is legal = "new child lane"; the keep-the-slot
    // default on ANOTHER track must also exist there or be exactly the
    // append slot (the GUI menu offers only these).
    if dest_k > dest_nl {
        return Err(ToolError::out_of_range(format!(
            "track {dest_t} has {dest_nl} lane(s); to_lane must be 0..={dest_nl} ({dest_nl} = a new child lane), got {dest_k}"
        )));
    }

    // ── apply (drag order): position at the same index, then the lane/track hop ──
    let mut did: Vec<String> = Vec::new();
    if let Some(p) = new_pos {
        app.arr.move_clip(a.t, a.k, a.i, p);
        did.push(format!("start {p}"));
    }
    let mut at = (a.t, a.k, a.i);
    if dest_t != a.t || dest_k != a.k {
        let Some((nl, ni)) = app.arr.move_clip_to(a.t, a.k, a.i, dest_t, to_lane) else {
            return Err(ToolError::not_found("the clip vanished before the move (re-run clips.list)"));
        };
        at = (dest_t, nl, ni);
        // Indices of the source lane shifted: selection + armed gestures
        // hold raw ids (the delete rule).
        app.cancel_grid_gestures();
        app.sel_clips.clear();
        app.sel_anchor = None;
        did.push(format!("to {} lane {}", app.trk_phrase(dest_t), nl + 1));
    }
    app.push_project();
    app.status = format!("MCP: clip moved \u{2014} {}", did.join(" \u{b7} "));
    Ok(json!({
        "applied": did,
        "from": {"track": a.t, "lane": a.k, "index": a.i},
        "clip": row_at(app, at),
        "crossfades": crossfades(app, at),
        "status": app.status,
    }))
}

// ── clips.split ───────────────────────────────────────────────────────────

fn clips_split(app: &mut App, args: &Value) -> ToolResult {
    let a = parse_addr(args)?;
    let at = match pos_trio(app, args)? {
        Some(p) => p,
        None => app.backend.engine.pos(),
    };
    let cl = resolve(app, &a)?;
    let alen = app.asset_len(cl.asset);
    if cl.split_at(at, alen).is_none() {
        return Err(ToolError::out_of_range(format!(
            "cut {at} is not strictly inside the clip (it spans {}..{}); pick a sample in ({}, {})",
            cl.pos,
            cl.end(alen),
            cl.pos,
            cl.end(alen)
        )));
    }
    let (done, _remapped) = app.split_clips_at(&[a.id()], at);
    let Some((left, right)) = done.first().copied() else {
        return Err(ToolError::busy("the split did not apply (the clip changed under it) \u{2014} re-run clips.list"));
    };
    app.cancel_grid_gestures();
    app.sel_clips.clear();
    app.sel_anchor = None;
    app.status = format!("MCP: clip split at {at}");
    Ok(json!({
        "at": at,
        "left": row_at(app, left),
        "right": row_at(app, right),
        "lane_clip_count": app.arr.tracks[a.t].lanes[a.k].clips.len(),
        "status": app.status,
    }))
}

// ── clips.delete ──────────────────────────────────────────────────────────

fn clips_delete(app: &mut App, args: &Value) -> ToolResult {
    let addrs: Vec<Addr> = match args.get("clips") {
        Some(Value::Array(list)) => {
            if args.get("track").is_some() || args.get("lane").is_some() || args.get("index").is_some() {
                return Err(ToolError::invalid("give EITHER flat track/lane/index OR `clips`, not both"));
            }
            if list.is_empty() {
                return Err(ToolError::invalid("`clips` is empty \u{2014} nothing to delete"));
            }
            list.iter().map(parse_addr).collect::<Result<_, _>>()?
        }
        Some(Value::Null) | None => vec![parse_addr(args)?],
        Some(v) => return Err(ToolError::invalid(format!("clips must be an array of addresses, got {v}"))),
    };
    // Validate EVERY address against the same pre-state before removing any.
    for a in &addrs {
        resolve(app, a)?;
    }
    let mut ids: Vec<(usize, usize, usize)> = addrs.iter().map(Addr::id).collect();
    ids.sort();
    let before = ids.len();
    ids.dedup();
    if ids.len() != before {
        return Err(ToolError::invalid("the same clip address is listed twice"));
    }
    let removed: Vec<Value> = ids.iter().map(|id| row_at(app, *id)).collect();
    let n = app.delete_clips(&ids);
    app.status = format!("MCP: {n} clip(s) removed (assets stay in the rack)");
    let mut lanes: Vec<(usize, usize)> = ids.iter().map(|(t, k, _)| (*t, *k)).collect();
    lanes.dedup();
    let after: Vec<Value> = lanes
        .iter()
        .map(|&(t, k)| json!({"track": t, "lane": k, "clips": lane_rows(app, t, k)}))
        .collect();
    Ok(json!({
        "deleted": n,
        "removed": removed,
        "lanes_after": after,
        "status": app.status,
    }))
}

// ── clips.trim ────────────────────────────────────────────────────────────

fn clips_trim(app: &mut App, args: &Value) -> ToolResult {
    let a = parse_addr(args)?;
    let start = opt_pos(args, "start")?;
    let end = opt_pos(args, "end")?;
    if start.is_none() && end.is_none() {
        return Err(ToolError::invalid("clips.trim needs at least one of start | end"));
    }
    let cl = resolve(app, &a)?;
    let alen = app.asset_len(cl.asset);
    let (cur_start, cur_end) = (cl.pos, cl.end(alen));
    let want_start = start.unwrap_or(cur_start);
    let want_end = end.unwrap_or(cur_end);
    if want_end <= want_start {
        return Err(ToolError::out_of_range(format!(
            "the clip would be empty: start {want_start} must be < end {want_end} (it spans {cur_start}..{cur_end})"
        )));
    }
    if end.is_some_and(|e| e <= cl.data_start()) && !start.is_some_and(|s| s < cl.data_start()) {
        return Err(ToolError::out_of_range(format!(
            "end {} leaves no audio: the source starts at {} (right edge must be past it)",
            end.unwrap_or(0),
            cl.data_start()
        )));
    }

    // ── apply: right edge first (it never moves `pos`), then the left ──
    let mk = |c: &Clip, alen: u64| ClipResize {
        t: a.t,
        lane: a.k,
        c: a.i,
        edge: 0,
        pos0: c.pos,
        cut0: c.cut,
        end0: c.end(alen),
        pre_pad0: c.pre_pad,
        stretch0: None,
    };
    let mut did: Vec<String> = Vec::new();
    app.cancel_grid_gestures();
    app.own_step(|app| app.clips_and_curves_step("trim clip", |app| {
        if let Some(e) = end {
            let cur = app.arr.tracks[a.t].lanes[a.k].clips[a.i];
            let mut r = mk(&cur, alen);
            r.edge = 1;
            app.apply_clip_edge(r, e, 1);
            did.push(format!("end {e}"));
            // v3500: past the end of a curve the curve grows, as in the grid.
            if let Some((curve, clip)) = app.longer_curve(r) {
                app.extend_curve(r, curve, clip);
                did.push("curve extended".into());
            }
        }
        if let Some(s) = start {
            let cur = app.arr.tracks[a.t].lanes[a.k].clips[a.i];
            let mut r = mk(&cur, app.asset_len(cur.asset));
            r.edge = 0;
            app.apply_clip_edge(r, s, 1);
            did.push(format!("start {s}"));
        }
    }));
    app.push_project();
    let obs = app.arr.tracks[a.t].lanes[a.k].clips[a.i];
    let obs_end = obs.end(app.asset_len(obs.asset));
    app.status = format!("MCP: clip trimmed \u{2014} {}", did.join(" \u{b7} "));
    Ok(json!({
        "applied": did,
        "clamped": {
            "start": start.is_some_and(|s| s != obs.pos),
            "end": end.is_some_and(|e| e != obs_end),
        },
        "clip": row_at(app, a.id()),
        "status": app.status,
    }))
}

#[cfg(test)]
mod tests;
