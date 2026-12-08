//! v293/MCP-09 — the MIDI-bindings table over MCP: `bindings.list` /
//! `bindings.set` / `bindings.remove` (board card t_48c356ad, slice 4c;
//! spine docs/MCP-DESIGN.md D3–D7).
//!
//! The Settings → MIDI BINDINGS table maps a controller message (NOTE ON /
//! CC / PC + channel + number) onto one of the `MidiAction::ALL` slots. The
//! GUI fills a cell by LEARNING: click, move a control, the next bindable
//! message commits. An agent has no controller, so these tools commit the
//! same body directly:
//!
//! - set    → `App::commit_midi_bind` (v293 extraction of the learn arm's
//!   commit: store, drop the stale axis calibration, `save_config` — which
//!   republishes the RT bound-message mirror — and the "bound X to Y"
//!   echo),
//! - remove → `App::clear_midi_bind` (v293 extraction of the cell's Delete
//!   body: clear + `save_config` + the "cleared MIDI binding" echo),
//!
//! so the tool surface cannot drift from the GUI (source-pinned).
//!
//! ## Addressing
//!
//! A binding row is addressed by its **slot** = the index in
//! `MidiAction::ALL`. That table is POSITION-PERSISTENT (actions are only
//! ever appended — the config stores bindings by action, the engine by
//! slot), so a slot is a stable id across versions and `bindings.list`
//! prints each row's `action` label next to it. `Reserved` holes do not
//! exist in the table and are not listable or settable.
//!
//! ## Units
//!
//! `type` = `NOTE` | `CC` | `PC` (the three bindable message kinds),
//! `channel` = 1..=16 (what the table prints, `ch01`), `number` = 0..=127
//! (note number / controller number / program). Velocity / CC value is
//! never part of a binding (the GUI law). Duplicate messages are allowed by
//! the GUI (one control may fire several actions); `bindings.set` echoes
//! the other slots that share the message as `also_fires` instead of
//! refusing.

use serde_json::{Value, json};

use crate::mcp::tools::{ToolDef, ToolError, ToolResult};
use crate::midi::{MidiAction, MidiBind};

use super::App;

pub fn register(v: &mut Vec<ToolDef>) {
    v.push(ToolDef {
        name: "bindings.list",
        description: "The MIDI-bindings table (Settings \u{2192} MIDI BINDINGS): one row per \
                      bindable action with its `slot` (the stable index in the action table \
                      \u{2014} the id bindings.set / bindings.remove take), the action label, \
                      whether it is `continuous` (a knob action that owns its whole message \
                      axis) and its binding {type NOTE|CC|PC, channel 1..16, number 0..127, \
                      label} or null. Optional `bound_only:true` lists just the bound rows. \
                      Read-only.",
        schema: json!({
            "type": "object",
            "properties": {
                "bound_only": {"type": "boolean", "description": "only rows that currently have a binding"},
            },
        }),
        read: true,
        destructive: false,
        idempotent: true,
        execute: bindings_list,
    });
    v.push(ToolDef {
        name: "bindings.set",
        description: "Bind a controller message to an action slot \u{2014} the MIDI-learn commit \
                      without the learning: `slot` (bindings.list), `type` NOTE | CC | PC, \
                      `channel` 1..16, `number` 0..127 (note / controller / program). Replaces \
                      the slot's previous binding and its knob calibration, persists to the \
                      config, republishes the realtime bound-message set. The ack is the row \
                      re-read from the table plus `also_fires`: other slots that share the same \
                      message (allowed, as in the GUI).",
        schema: json!({
            "type": "object",
            "properties": {
                "slot": {"type": "integer", "description": "action slot (bindings.list)"},
                "type": {"type": "string", "enum": ["NOTE", "CC", "PC"], "description": "message kind"},
                "channel": {"type": "integer", "description": "MIDI channel 1..16"},
                "number": {"type": "integer", "description": "note / controller / program number 0..127"},
            },
            "required": ["slot", "type", "channel", "number"],
        }),
        read: false,
        destructive: false,
        idempotent: true,
        execute: bindings_set,
    });
    v.push(ToolDef {
        name: "bindings.remove",
        description: "Clear the MIDI binding of one action slot (the table cell's Delete). \
                      A slot that has no binding is a no-op that says so. Persists to the \
                      config; the ack is the row re-read from the table.",
        schema: json!({
            "type": "object",
            "properties": {
                "slot": {"type": "integer", "description": "action slot (bindings.list)"},
            },
            "required": ["slot"],
        }),
        read: false,
        destructive: true,
        idempotent: true,
        execute: bindings_remove,
    });
}

// ── helpers ───────────────────────────────────────────────────────────────

fn want_slot(args: &Value) -> Result<usize, ToolError> {
    let s = args
        .get("slot")
        .and_then(|s| s.as_u64())
        .ok_or_else(|| ToolError::invalid("needs an integer \"slot\" (bindings.list)"))?;
    let n = MidiAction::ALL.len() as u64;
    if s >= n {
        return Err(ToolError::out_of_range(format!(
            "slot {s} does not exist \u{2014} the table has {n} slots: 0..{}",
            n - 1
        )));
    }
    let s = s as usize;
    if MidiAction::ALL[s] == MidiAction::Reserved {
        return Err(ToolError::not_found(format!("slot {s} is a retired action (no binding possible)")));
    }
    Ok(s)
}

fn type_name(b: &MidiBind) -> &'static str {
    MidiBind::TYPE_NAMES.get(b.ty as usize).copied().unwrap_or("NOTE")
}

fn bind_json(b: &MidiBind) -> Value {
    json!({
        "type": type_name(b),
        "channel": b.ch as u32 + 1,
        "number": b.d1,
        "label": b.label(),
    })
}

fn row(app: &App, slot: usize) -> Value {
    let a = MidiAction::ALL[slot];
    json!({
        "slot": slot,
        "action": a.label(),
        "continuous": a.is_continuous(),
        "binding": app.midi_binds[slot].as_ref().map(bind_json),
    })
}

// ── tools ─────────────────────────────────────────────────────────────────

fn bindings_list(app: &mut App, args: &Value) -> ToolResult {
    let bound_only = match args.get("bound_only") {
        None | Some(Value::Null) => false,
        Some(v) => v
            .as_bool()
            .ok_or_else(|| ToolError::invalid(format!("bound_only must be a boolean, got {v}")))?,
    };
    let rows: Vec<Value> = (0..MidiAction::ALL.len())
        .filter(|&s| MidiAction::ALL[s] != MidiAction::Reserved)
        .filter(|&s| !bound_only || app.midi_binds[s].is_some())
        .map(|s| row(app, s))
        .collect();
    let bound = app.midi_binds.iter().filter(|b| b.is_some()).count();
    Ok(json!({
        "slots": MidiAction::ALL.len(),
        "bound": bound,
        "bindings": rows,
        "listening": app.midi_learning_slot,
    }))
}

fn bindings_set(app: &mut App, args: &Value) -> ToolResult {
    let slot = want_slot(args)?;
    let ty = match args.get("type").and_then(|t| t.as_str()) {
        Some(t) => MidiBind::TYPE_NAMES
            .iter()
            .position(|n| n.eq_ignore_ascii_case(t))
            .ok_or_else(|| ToolError::invalid(format!("type \u{201c}{t}\u{201d} is unknown \u{2014} use NOTE | CC | PC")))?
            as u8,
        None => return Err(ToolError::invalid("needs a string \"type\": NOTE | CC | PC")),
    };
    let ch = args
        .get("channel")
        .and_then(|c| c.as_u64())
        .ok_or_else(|| ToolError::invalid("needs an integer \"channel\" 1..16"))?;
    if !(1..=16).contains(&ch) {
        return Err(ToolError::out_of_range(format!("channel {ch} is outside 1..16")));
    }
    let d1 = args
        .get("number")
        .and_then(|n| n.as_u64())
        .ok_or_else(|| ToolError::invalid("needs an integer \"number\" 0..127"))?;
    if d1 > 127 {
        return Err(ToolError::out_of_range(format!("number {d1} is outside 0..127")));
    }
    let bind = MidiBind { ty, ch: (ch - 1) as u8, d1: d1 as u8 };
    // The GUI's commit body — store, drop the calibration, persist, echo.
    app.commit_midi_bind(slot, bind);
    let also: Vec<Value> = (0..MidiAction::ALL.len())
        .filter(|&s| s != slot && app.midi_binds[s] == Some(bind))
        .map(|s| json!({"slot": s, "action": MidiAction::ALL[s].label()}))
        .collect();
    let said = app.status.clone();
    app.status = format!("MCP: {said}");
    Ok(json!({
        "row": row(app, slot),
        "also_fires": also,
        "status": app.status,
    }))
}

fn bindings_remove(app: &mut App, args: &Value) -> ToolResult {
    let slot = want_slot(args)?;
    let had = app.midi_binds[slot].is_some();
    if had {
        app.clear_midi_bind(slot);
        let said = app.status.clone();
        app.status = format!("MCP: {said}");
    } else {
        app.status = format!(
            "MCP: {} had no MIDI binding \u{2014} nothing to clear",
            MidiAction::ALL[slot].label()
        );
    }
    Ok(json!({
        "row": row(app, slot),
        "removed": had,
        "status": app.status,
    }))
}

#[cfg(test)]
mod tests;
