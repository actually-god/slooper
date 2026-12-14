//! v436 (card t_a8287948) — `tempo.sections.*` over MCP: list / add / set /
//! remove time sections of the tempo map (docs/TEMPO-MAP-DESIGN.md).
//!
//! A CHILD module of `ui` (the mcp_transport precedent). Every write rides
//! the exact seam the "+ time" button and the ruler-marker popover use —
//! `TempoMap::insert / set / move_start / remove` on a clone of
//! `App::tempo_now()`, then ONE `App::set_tempo_map` (store + engine
//! publish + metronome push + config save + status echo) and
//! `refresh_section_boxes` — so the tool surface cannot drift from the GUI,
//! and the frame loop's history snapshot makes every call ONE undo step.
//!
//! Units: `index` is the 0-based section index (section 0 is the project's
//! first section — the top-bar bpm / beat boxes edit it); `bar` is the
//! 1-based bar number the section starts on (transport.set's convention).
//! Ranges mirror the model (`bpm` 20..=300, `beats` 1..=16, `den` one of
//! 1|2|4|8|16, `sub` 1..=16; section 0's `sub` must be a metronome
//! subdivision the top-bar picker offers). Out-of-range is REFUSED, never
//! clamped (the mouse path clamps; an agent deserves the honest error),
//! and every argument is validated BEFORE anything is applied.
//!
//! The ack is observed-then-ack: the post-change map re-read through the
//! same row builder `tempo.sections.list` returns.

use serde_json::{Value, json};

use crate::mcp::tools::{ToolDef, ToolError, ToolResult};
use crate::tempo::{TempoEditError, TempoMap};

use super::{App, SUBDIVISIONS};

/// Highest 1-based bar a section may start on (keeps sample math sane).
const MAX_BAR: u64 = 10_000;
const DENS: [u32; 5] = [1, 2, 4, 8, 16];

pub fn register(v: &mut Vec<ToolDef>) {
    v.push(ToolDef {
        name: "tempo.sections.list",
        description: "The project's tempo map: every time section in order — index \
                      (0-based), bar (1-based bar it starts on), bpm, beats (per bar), \
                      den (beat unit: 1|2|4|8|16), sub (metronome clicks per beat) — plus \
                      the count. A project with no added sections has exactly one (index \
                      0). Read-only.",
        schema: json!({"type": "object", "properties": {}}),
        read: true,
        destructive: false,
        idempotent: true,
        execute: sections_list,
    });
    v.push(ToolDef {
        name: "tempo.sections.add",
        description: "Add a time section starting at the 1-based `bar` (>= 2: bar 1 belongs \
                      to section 0), through the '+ time' button's own seam. The new \
                      section inherits the section it splits; any of bpm / beats / den / \
                      sub given overrides that. Refused when a section already starts on \
                      that bar or the map is full (64 sections). One undo step. Echoes \
                      the observed post-change map.",
        schema: json!({
            "type": "object",
            "properties": {
                "bar": {"type": "integer", "description": "1-based bar the section starts on (2..=10000)"},
                "bpm": {"type": "integer", "description": "tempo 20..=300 (default: inherited)"},
                "beats": {"type": "integer", "description": "beats per bar 1..=16 (default: inherited)"},
                "den": {"type": "integer", "description": "beat unit 1|2|4|8|16 (default: inherited)"},
                "sub": {"type": "integer", "description": "metronome clicks per beat 1..=16 (default: inherited)"},
            },
            "required": ["bar"],
        }),
        read: false,
        destructive: false,
        idempotent: false,
        execute: sections_add,
    });
    v.push(ToolDef {
        name: "tempo.sections.set",
        description: "Edit one time section (the marker popover / top-bar boxes' seam): \
                      any subset of bpm / beats / den / sub, and `bar` to MOVE a section \
                      after the first to another 1-based bar (strictly between its \
                      neighbours). At least one field is required; section 0 cannot move. \
                      Validated before anything is applied. One undo step. Echoes the \
                      observed post-change map.",
        schema: json!({
            "type": "object",
            "properties": {
                "index": {"type": "integer", "description": "0-based section index (tempo.sections.list)"},
                "bpm": {"type": "integer", "description": "tempo 20..=300"},
                "beats": {"type": "integer", "description": "beats per bar 1..=16"},
                "den": {"type": "integer", "description": "beat unit 1|2|4|8|16"},
                "sub": {"type": "integer", "description": "metronome clicks per beat 1..=16"},
                "bar": {"type": "integer", "description": "move the section to start on this 1-based bar (index >= 1 only)"},
            },
            "required": ["index"],
        }),
        read: false,
        destructive: false,
        idempotent: true,
        execute: sections_set,
    });
    v.push(ToolDef {
        name: "tempo.sections.remove",
        description: "Remove time section `index` (>= 1; section 0 is permanent): the \
                      previous section extends over its bars. One undo step. Echoes the \
                      observed post-change map.",
        schema: json!({
            "type": "object",
            "properties": {
                "index": {"type": "integer", "description": "0-based section index, >= 1"},
            },
            "required": ["index"],
        }),
        read: false,
        destructive: true,
        idempotent: false,
        execute: sections_remove,
    });
}

// ── argument helpers ──────────────────────────────────────────────────────

fn opt_int(args: &Value, key: &str) -> Result<Option<u64>, ToolError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_u64().map(Some).ok_or_else(|| {
            ToolError::invalid(format!("{key} must be a non-negative integer, got {v}"))
        }),
    }
}

fn req_int(args: &Value, key: &str) -> Result<u64, ToolError> {
    opt_int(args, key)?.ok_or_else(|| ToolError::invalid(format!("{key} is required")))
}

fn ranged(args: &Value, key: &str, lo: u64, hi: u64) -> Result<Option<u32>, ToolError> {
    match opt_int(args, key)? {
        None => Ok(None),
        Some(n) if (lo..=hi).contains(&n) => Ok(Some(n as u32)),
        Some(n) => Err(ToolError::out_of_range(format!("{key} must be {lo}..={hi}, got {n}"))),
    }
}

/// The four sectional fields, validated (None = not given).
struct Fields {
    bpm: Option<u32>,
    beats: Option<u32>,
    den: Option<u32>,
    sub: Option<u32>,
}

fn fields(args: &Value) -> Result<Fields, ToolError> {
    let den = match opt_int(args, "den")? {
        None => None,
        Some(d) if DENS.contains(&(d.min(u32::MAX as u64) as u32)) => Some(d as u32),
        Some(d) => {
            return Err(ToolError::invalid(format!(
                "den must be one of 1 | 2 | 4 | 8 | 16, got {d}"
            )));
        }
    };
    Ok(Fields {
        bpm: ranged(args, "bpm", 20, 300)?,
        beats: ranged(args, "beats", 1, 16)?,
        den,
        sub: ranged(args, "sub", 1, 16)?,
    })
}

/// 1-based `bar` -> 0-based start bar.
fn bar_arg(args: &Value, key: &str, min: u64) -> Result<Option<u32>, ToolError> {
    match opt_int(args, key)? {
        None => Ok(None),
        Some(b) if (min..=MAX_BAR).contains(&b) => Ok(Some((b - 1) as u32)),
        Some(b) if b == 1 && min > 1 => Err(ToolError::invalid(
            "bar 1 belongs to section 0 (it always starts there); give a bar >= 2",
        )),
        Some(b) => Err(ToolError::out_of_range(format!(
            "{key} must be {min}..={MAX_BAR} (1-based), got {b}"
        ))),
    }
}

/// Section 0's metronome subdivision must be one the top-bar picker holds
/// (`set_tempo_map` mirrors it into that picker).
fn check_sub0(sub: Option<u32>) -> Result<(), ToolError> {
    if let Some(s) = sub {
        if !SUBDIVISIONS.iter().any(|(c, _)| *c == s) {
            let ok: Vec<String> = SUBDIVISIONS.iter().map(|(c, _)| c.to_string()).collect();
            return Err(ToolError::invalid(format!(
                "section 0's sub must be one of {} (the top-bar subdivision picker), got {s}",
                ok.join(" | ")
            )));
        }
    }
    Ok(())
}

fn edit_err(e: TempoEditError) -> ToolError {
    match e {
        TempoEditError::NoSuchSection => ToolError::not_found(e.to_string()),
        TempoEditError::Full => ToolError::out_of_range(e.to_string()),
        _ => ToolError::invalid(e.to_string()),
    }
}

// ── read fragment (list + every ack) ──────────────────────────────────────

fn rows(app: &App) -> Value {
    let m = app.tempo_now();
    let secs: Vec<Value> = m
        .sections()
        .iter()
        .enumerate()
        .map(|(i, s)| {
            json!({
                "index": i,
                "bar": s.start_bar + 1,
                "bpm": s.bpm,
                "beats": s.num,
                "den": s.den,
                "sub": s.sub,
            })
        })
        .collect();
    json!({"count": secs.len(), "sections": secs})
}

fn ack(app: &App, mut extra: Value) -> Value {
    let mut out = rows(app);
    if let (Some(o), Some(e)) = (out.as_object_mut(), extra.as_object_mut()) {
        o.append(e);
    }
    out
}

fn sections_list(app: &mut App, _args: &Value) -> ToolResult {
    Ok(rows(app))
}

// ── writes ────────────────────────────────────────────────────────────────

fn sections_add(app: &mut App, args: &Value) -> ToolResult {
    let bar = bar_arg(args, "bar", 2)?
        .ok_or_else(|| ToolError::invalid("tempo.sections.add needs the 1-based `bar`"))?;
    let f = fields(args)?;
    let mut m: TempoMap = app.tempo_now();
    let i = m.insert(bar).map_err(edit_err)?;
    let s = m.sections()[i];
    m.set(
        i,
        f.bpm.unwrap_or(s.bpm),
        f.beats.unwrap_or(s.num),
        f.den.unwrap_or(s.den),
        f.sub.unwrap_or(s.sub),
    )
    .map_err(edit_err)?;
    app.set_tempo_map(m);
    app.refresh_section_boxes();
    Ok(ack(app, json!({"added": i})))
}

fn sections_set(app: &mut App, args: &Value) -> ToolResult {
    let idx = req_int(args, "index")? as usize;
    let f = fields(args)?;
    let bar = bar_arg(args, "bar", 1)?;
    if f.bpm.is_none() && f.beats.is_none() && f.den.is_none() && f.sub.is_none() && bar.is_none()
    {
        return Err(ToolError::invalid(
            "tempo.sections.set needs at least one of bpm | beats | den | sub | bar",
        ));
    }
    let mut m: TempoMap = app.tempo_now();
    let s = *m
        .sections()
        .get(idx)
        .ok_or_else(|| ToolError::not_found(format!("no tempo section {idx} (count {})", m.len())))?;
    if idx == 0 {
        check_sub0(f.sub)?;
        if bar.is_some() {
            return Err(ToolError::invalid(
                "section 0 always starts at bar 1; only sections after the first can move",
            ));
        }
    }
    if let Some(b) = bar {
        m.move_start(idx, b).map_err(edit_err)?;
    }
    m.set(
        idx,
        f.bpm.unwrap_or(s.bpm),
        f.beats.unwrap_or(s.num),
        f.den.unwrap_or(s.den),
        f.sub.unwrap_or(s.sub),
    )
    .map_err(edit_err)?;
    app.set_tempo_map(m);
    app.refresh_section_boxes();
    Ok(ack(app, json!({"set": idx})))
}

fn sections_remove(app: &mut App, args: &Value) -> ToolResult {
    let idx = req_int(args, "index")? as usize;
    let mut m: TempoMap = app.tempo_now();
    m.remove(idx).map_err(edit_err)?;
    app.set_tempo_map(m);
    app.refresh_section_boxes();
    Ok(ack(app, json!({"removed": idx})))
}

#[cfg(test)]
mod tests;
