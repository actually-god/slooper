//! v290/MCP-07 — `transport.*` + `project.*` over MCP (board card
//! t_515ece15, slice 1; spine docs/MCP-DESIGN.md D3–D7).
//!
//! Before this module an agent could build FX chains and edit sampler /
//! drum / MIDI data but could not PLAY what it built, SAVE it, or reopen
//! it. A CHILD module of `ui` (the mcp_mixer / mcp_windows precedent): every
//! write rides the exact seam the mouse path uses —
//!
//! - play / stop  → the engine's direct transport atomics + `transport_evt`
//!   (the SAME mirror body `Evt::Transport` runs; PlayAll semantics: play
//!   starts AT the playhead and rolls past the project end until STOP
//!   (v474); auditions clear before a real run),
//! - position     → `Engine::seek_to` (clamped only by SEEK_MAX (v456), the echo names
//!   the OBSERVED position),
//! - loop         → `set_loop_tl` (v210 ONE home),
//! - metronome    → `toggle_metro` (v182 ONE home),
//! - bpm / beats  → the grid boxes' `commit_grid_tempo` (v290 extraction of
//!   the topbar's Enter / focus-out body),
//! - project save → `do_save_now`, load → `apply_load` (the load-options
//!   window's own Import body),
//!
//! so the tool surface cannot drift from the GUI. Handlers run ONLY on the
//! frame-loop drain thread (D3); no RT rule is touched.
//!
//! Units: positions are engine SAMPLES (`position`), plus `seconds` and
//! 1-based `bar` convenience inputs; `bpm` 20..=300 and `beats` 1..=16 are
//! the grid boxes' own ranges (out of range is REFUSED here — the mouse path
//! clamps, an agent deserves the honest error). Project names are the file
//! stems `project.list` returns.
//!
//! Deferred to the next slices of the card (documented in docs/MCP.md):
//! `project.new` (the GUI has no New button — nothing to mirror). (Per-track
//! solo/mute/arm landed in v292, arrangement clips in v291 —
//! `ui/mcp_clips.rs`, export/automation/bindings in v293; track
//! add/remove/rename have no GUI seam.)

use serde_json::{Value, json};

use crate::mcp::tools::{ToolDef, ToolError, ToolResult};

use super::{App, LoadSel, MAX_LOOPS};
use crate::audio::TR_REC;

// ── registration ──────────────────────────────────────────────────────────

pub fn register(v: &mut Vec<ToolDef>) {
    v.push(ToolDef {
        name: "transport.get",
        description: "The live transport: playing, recording (+ which tracks are \
                      record-armed), playhead position (samples, seconds, 1-based bar.beat), \
                      project length (the CONTENT length - end of the last clip/asset; the \
                      playhead is not capped there), loop on/region, grid tempo (bpm) and \
                      beats per measure, metronome on/off, engine sample rate. Read-only.",
        schema: json!({"type": "object", "properties": {}}),
        read: true,
        destructive: false,
        idempotent: true,
        execute: transport_get,
    });
    v.push(ToolDef {
        name: "transport.set",
        description: "Write any subset of the transport through the GUI's own seams \
                      (PLAY/STOP button, playhead seek, loop checkbox, METRO button, \
                      the bpm/beat boxes). Every field is optional but at least one is \
                      required; all are validated BEFORE any is applied, and applied in \
                      the order tempo, loop, metronome, position, playing (so a seek + \
                      play starts from the new position). `playing:true` starts AT the \
                      playhead and rolls on past the project end until STOP (v474: no \
                      restart at the top; loop still wraps at the loop region). \
                      Position is ONE of `position` (engine samples), `seconds` or \
                      `bar` (1-based bar number, seeks to its start). Echoes the \
                      observed post-change transport.",
        schema: json!({
            "type": "object",
            "properties": {
                "playing": {"type": "boolean", "description": "true = PLAY (from the playhead), false = STOP (the playhead holds)"},
                "position": {"type": "integer", "description": "playhead in engine samples (>= 0; no project-end cap - only the SEEK_MAX sanity bound applies (v456/v561))"},
                "seconds": {"type": "number", "description": "playhead in seconds (alternative to position)"},
                "bar": {"type": "integer", "description": "playhead to the start of this 1-based bar of the grid (alternative to position)"},
                "loop": {"type": "boolean", "description": "loop checkbox: the playhead wraps at the loop region end"},
                "bpm": {"type": "integer", "description": "grid tempo 20..=300"},
                "beats": {"type": "integer", "description": "beats per measure 1..=16"},
                "metronome": {"type": "boolean", "description": "metronome click on/off"},
            },
        }),
        read: false,
        destructive: false,
        idempotent: true,
        execute: transport_set,
    });
    v.push(ToolDef {
        name: "project.list",
        description: "The saved projects in the project folder (newest first): name \
                      (the stem project.save/project.load take), path, which one is the \
                      CURRENT project (null = untitled), and the folder itself. Read-only.",
        schema: json!({"type": "object", "properties": {}}),
        read: true,
        destructive: false,
        idempotent: true,
        execute: project_list,
    });
    v.push(ToolDef {
        name: "project.save",
        description: "Save the working project (the Save / Save as buttons). `name` \
                      omitted = save under the current name (an untitled project must be \
                      named); a different `name` = save-as and that name becomes the \
                      current project. Saving over ANOTHER existing project is refused \
                      unless `overwrite:true` (the MCP twin of the GUI's overwrite \
                      confirm). Writes dirty/new assets to the project's audio folder \
                      first. The ack re-reads the file it wrote.",
        schema: json!({
            "type": "object",
            "properties": {
                "name": {"type": "string", "description": "project name (sanitized to a file stem; omit = current name)"},
                "overwrite": {"type": "boolean", "description": "allow replacing a DIFFERENT existing project of that name (default false)"},
            },
        }),
        read: false,
        destructive: true,
        idempotent: true,
        execute: project_save,
    });
    v.push(ToolDef {
        name: "project.load",
        description: "Load a saved project (the Load button's Import) — REPLACES the \
                      current project's tracks, clips and (by default) every setup \
                      slice; save first if the current work matters. Address it by \
                      `name` (a project.list entry) or an absolute `path` to a \
                      .slooper file. `slices` optionally switches setup slices OFF \
                      (instruments | synth_setup | bindings | mixer | fx | drum | \
                      tempo — all default true; tracks, clips and assets always \
                      load). Plugin chains restore asynchronously — poll chain.list.",
        schema: json!({
            "type": "object",
            "properties": {
                "name": {"type": "string", "description": "a project name from project.list"},
                "path": {"type": "string", "description": "absolute path of a .slooper file (alternative to name)"},
                "slices": {"type": "object", "description": "optional {instruments, synth_setup, bindings, mixer, fx, drum, tempo: bool} — false skips that setup slice"},
            },
        }),
        read: false,
        destructive: true,
        idempotent: true,
        execute: project_load,
    });
}

// ── argument helpers ──────────────────────────────────────────────────────

fn opt_bool(args: &Value, key: &str) -> Result<Option<bool>, ToolError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_bool()
            .map(Some)
            .ok_or_else(|| ToolError::invalid(format!("{key} must be a boolean, got {v}"))),
    }
}

pub(super) fn opt_u64(args: &Value, key: &str) -> Result<Option<u64>, ToolError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .map(Some)
            .ok_or_else(|| ToolError::invalid(format!("{key} must be a non-negative integer, got {v}"))),
    }
}

pub(super) fn ranged(args: &Value, key: &str, lo: u64, hi: u64) -> Result<Option<u32>, ToolError> {
    match opt_u64(args, key)? {
        None => Ok(None),
        Some(n) if (lo..=hi).contains(&n) => Ok(Some(n as u32)),
        Some(n) => Err(ToolError::out_of_range(format!(
            "{key} must be {lo}..={hi}, got {n}"
        ))),
    }
}

// ── transport ─────────────────────────────────────────────────────────────

/// The ONE read fragment: `transport.get` returns it and `transport.set`
/// echoes it (observed-then-ack through the same getter).
fn transport_row(app: &App) -> Value {
    let e = &app.backend.engine;
    let sr = app.sample_rate;
    let pos = e.pos();
    let (bar, beat) = super::transport_bar_beat(app, pos);
    let (ls, le) = app.loop_region_eff();
    let armed: Vec<usize> = (0..app.n_tracks.min(MAX_LOOPS))
        .filter(|&t| {
            e.rec_state_of(t) == TR_REC
                || app.midi_rec.get(t).is_some_and(|m| m.armed)
                || app.auto_rec.get(t).is_some_and(|a| a.armed)
        })
        .collect();
    json!({
        "playing": e.transport_on(),
        "recording": e.recording() || !armed.is_empty(),
        "armed_tracks": armed,
        "position": pos,
        "seconds": if sr > 0 { pos as f64 / sr as f64 } else { 0.0 },
        "bar": bar,
        "beat": beat,
        "project_len": e.proj_len(),
        "loop": {"on": app.loop_tl, "start": ls, "end": le},
        "bpm": app.metro_bpm_parsed(),
        "beats": app.metro_num_parsed(),
        "metronome": app.metro_on,
        "sample_rate": sr,
    })
}

fn transport_get(app: &mut App, _args: &Value) -> ToolResult {
    Ok(transport_row(app))
}

fn transport_set(app: &mut App, args: &Value) -> ToolResult {
    // ── validate EVERYTHING first: a refusal never half-applies ──
    let playing = opt_bool(args, "playing")?;
    let lp = opt_bool(args, "loop")?;
    let metro = opt_bool(args, "metronome")?;
    let bpm = ranged(args, "bpm", 20, 300)?;
    let beats = ranged(args, "beats", 1, 16)?;
    let pos_samples = opt_u64(args, "position")?;
    let pos_secs = match args.get("seconds") {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_f64() {
            Some(s) if s.is_finite() && s >= 0.0 => Some(s),
            _ => {
                return Err(ToolError::invalid(format!(
                    "seconds must be a finite number >= 0, got {v}"
                )));
            }
        },
    };
    let bar = match args.get("bar") {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_u64() {
            Some(b) if b >= 1 => Some(b),
            _ => {
                return Err(ToolError::invalid(format!(
                    "bar is 1-based (the first bar is 1), got {v}"
                )));
            }
        },
    };
    if [pos_samples.is_some(), pos_secs.is_some(), bar.is_some()]
        .iter()
        .filter(|b| **b)
        .count()
        > 1
    {
        return Err(ToolError::invalid(
            "give ONE of position | seconds | bar, not several",
        ));
    }
    if playing.is_none()
        && lp.is_none()
        && metro.is_none()
        && bpm.is_none()
        && beats.is_none()
        && pos_samples.is_none()
        && pos_secs.is_none()
        && bar.is_none()
    {
        return Err(ToolError::invalid(
            "transport.set needs at least one of playing | position | seconds | bar | \
             loop | bpm | beats | metronome",
        ));
    }
    // seconds/bar convert through the engine rate (bar_samples clamps a 0-rate
    // beat length up to 1): at sr==0 they would seek to sample 0/N-1 and the ack
    // would echo that as observed. Refuse like clips.pos_trio, BEFORE any apply.
    if (playing == Some(true) || pos_secs.is_some() || bar.is_some()) && app.sample_rate == 0 {
        return Err(ToolError::busy(
            "the audio engine is not ready yet (sample rate unknown) \u{2014} retry shortly",
        ));
    }

    // ── apply: tempo, loop, metronome, position, playing ──
    let mut did: Vec<String> = Vec::new();
    if bpm.is_some() || beats.is_some() {
        if let Some(b) = bpm {
            app.metro_bpm = b.to_string();
        }
        if let Some(n) = beats {
            app.metro_num = n.to_string();
        }
        app.commit_grid_tempo();
        did.push(format!(
            "tempo {} bpm \u{b7} {} beats",
            app.metro_bpm_parsed(),
            app.metro_num_parsed()
        ));
    }
    if let Some(on) = lp {
        if app.loop_tl != on {
            app.set_loop_tl(on);
        }
        did.push(format!("loop {}", if on { "on" } else { "off" }));
    }
    if let Some(on) = metro {
        if app.metro_on != on {
            app.toggle_metro();
        }
        did.push(format!("metronome {}", if on { "on" } else { "off" }));
    }
    let target = if let Some(p) = pos_samples {
        Some(p)
    } else if let Some(s) = pos_secs {
        Some((s * app.sample_rate as f64).round() as u64)
    } else {
        bar.map(|b| super::transport_bar_start(app, b))
    };
    if let Some(p) = target {
        app.backend.engine.seek_to(p);
        did.push(format!("position {}", app.backend.engine.pos()));
    }
    if let Some(on) = playing {
        let e = &app.backend.engine;
        if on {
            if !e.transport_on() {
                // Cmd::PlayAll's engine semantics, applied directly (the
                // v169 start_transport_now precedent): the engine atomics
                // are the single transport truth the GUI mirrors.
                // v474: play starts where the playhead is (no restart-at-0).
                e.stop_preview();
                e.stop_audition();
                e.set_transport(true);
                app.transport_evt(true);
            }
        } else if app.backend.engine.transport_on() {
            let e = &app.backend.engine;
            e.stop_preview();
            e.stop_audition();
            e.set_transport(false);
            app.transport_evt(false);
        }
        did.push(if on { "play".into() } else { "stop".into() });
    }
    app.status = format!("MCP: transport \u{2014} {}", did.join(" \u{b7} "));
    Ok(json!({
        "applied": did,
        "transport": transport_row(app),
        "status": app.status,
    }))
}

// ── project ───────────────────────────────────────────────────────────────

fn current_json(app: &App) -> Value {
    if app.proj_name.is_empty() {
        Value::Null
    } else {
        json!(app.proj_name)
    }
}

fn project_list(app: &mut App, _args: &Value) -> ToolResult {
    let dir = app.projects_dir();
    let rows: Vec<Value> = crate::project::list_projects(&dir)
        .into_iter()
        .map(|(name, path)| {
            json!({
                "name": name,
                "path": path.to_string_lossy(),
                "current": name == app.proj_name,
            })
        })
        .collect();
    Ok(json!({
        "dir": dir.to_string_lossy(),
        "current": current_json(app),
        "projects": rows,
    }))
}

fn project_save(app: &mut App, args: &Value) -> ToolResult {
    let overwrite = opt_bool(args, "overwrite")?.unwrap_or(false);
    let raw = match args.get("name") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            v.as_str()
                .ok_or_else(|| ToolError::invalid(format!("name must be a string, got {v}")))?,
        ),
    };
    let name = match raw {
        Some(r) => {
            if r.trim().is_empty() {
                return Err(ToolError::invalid("name must not be empty"));
            }
            crate::project::sanitize_name(r)
        }
        None => {
            if app.proj_name.is_empty() {
                return Err(ToolError::invalid(
                    "this project is untitled \u{2014} pass a \"name\" to save it",
                ));
            }
            app.proj_name.clone()
        }
    };
    let dir = app.projects_dir();
    let path = crate::project::project_path(&dir, &name);
    if name != app.proj_name && path.exists() && !overwrite {
        return Err(ToolError::invalid(format!(
            "a project named \u{201c}{name}\u{201d} already exists \u{2014} pass \
             overwrite:true to replace it (its audio folder is rewritten), or pick \
             another name"
        )));
    }
    let was = current_json(app);
    // The save body past the GUI's confirm gate — `overwrite` IS the
    // agent's yes. Failure paths echo "save: …" on app.status.
    app.do_save_now(&name);
    if !app.status.starts_with("saved project") {
        return Err(ToolError::invalid(format!(
            "the save did not complete \u{2014} {}",
            app.status
        )));
    }
    // Observed-then-ack: re-read the file through the loader project.load uses.
    let pr = crate::project::load(&path).map_err(|e| {
        ToolError::invalid(format!(
            "saved but the file does not read back: {e} ({})",
            path.display()
        ))
    })?;
    // Keep what the save said after the path (v1590: a plugin window that
    // did not answer), so the agent sees it too.
    let shown = path.display().to_string();
    let note = app.status.split_once(&shown).map_or("", |(_, note)| note).to_string();
    app.status = format!("MCP: saved project \u{201c}{name}\u{201d} \u{b7} {shown}{note}");
    Ok(json!({
        "name": pr.name,
        "path": path.to_string_lossy(),
        "assets": pr.assets.len(),
        "tracks": pr.n_tracks,
        "previous_current": was,
        "current": current_json(app),
        "status": app.status,
    }))
}

fn slices_from(args: &Value) -> Result<LoadSel, ToolError> {
    let mut sel = LoadSel::all();
    let Some(v) = args.get("slices").filter(|v| !v.is_null()) else {
        return Ok(sel);
    };
    let obj = v
        .as_object()
        .ok_or_else(|| ToolError::invalid(format!("slices must be an object, got {v}")))?;
    for (k, val) in obj {
        let b = val
            .as_bool()
            .ok_or_else(|| ToolError::invalid(format!("slices.{k} must be a boolean, got {val}")))?;
        match k.as_str() {
            "instruments" => sel.instruments = b,
            "synth_setup" => sel.synth_setup = b,
            "bindings" => sel.bindings = b,
            "mixer" => sel.mixer = b,
            "fx" => sel.fx = b,
            "drum" => sel.drum = b,
            "tempo" => sel.tempo = b,
            other => {
                return Err(ToolError::invalid(format!(
                    "unknown slice \u{201c}{other}\u{201d} \u{2014} valid: instruments, \
                     synth_setup, bindings, mixer, fx, drum, tempo"
                )));
            }
        }
    }
    Ok(sel)
}

fn project_load(app: &mut App, args: &Value) -> ToolResult {
    let sel = slices_from(args)?;
    let name = args.get("name").and_then(|v| v.as_str());
    let raw_path = args.get("path").and_then(|v| v.as_str());
    let path = match (name, raw_path) {
        (Some(_), Some(_)) => {
            return Err(ToolError::invalid("give name OR path, not both"));
        }
        (None, None) => {
            return Err(ToolError::invalid(
                "project.load needs a \"name\" (from project.list) or an absolute \"path\"",
            ));
        }
        (Some(n), None) => {
            let listed = crate::project::list_projects(&app.projects_dir());
            match listed.iter().find(|(ln, _)| ln == n) {
                Some((_, p)) => p.clone(),
                None => {
                    return Err(ToolError::not_found(format!(
                        "no project named \u{201c}{n}\u{201d} \u{2014} available: {}",
                        if listed.is_empty() {
                            "(none saved yet)".to_string()
                        } else {
                            listed
                                .iter()
                                .map(|(ln, _)| ln.as_str())
                                .collect::<Vec<_>>()
                                .join(", ")
                        }
                    )));
                }
            }
        }
        (None, Some(p)) => {
            if crate::paths::path_is_foreign(p) {
                return Err(ToolError::invalid(format!(
                    "\u{201c}{p}\u{201d} is a path in the other OS's syntax"
                )));
            }
            let pb = std::path::PathBuf::from(p);
            if !pb.is_file() {
                return Err(ToolError::not_found(format!(
                    "\u{201c}{p}\u{201d} is not a file"
                )));
            }
            pb
        }
    };
    let pr = crate::project::load(&path).map_err(|e| {
        ToolError::invalid(format!("cannot read project {}: {e}", path.display()))
    })?;
    let replaced = current_json(app);
    let dir = path
        .parent()
        .map(|d| d.to_path_buf())
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    app.apply_load(&dir, &pr, &sel);
    if app.proj_name != pr.name {
        return Err(ToolError::invalid(format!(
            "the load did not complete \u{2014} {}",
            app.status
        )));
    }
    let load_status = app.status.clone();
    app.status = format!("MCP: {load_status}");
    Ok(json!({
        "name": pr.name,
        "path": path.to_string_lossy(),
        "assets": app.assets.len(),
        "tracks": app.n_tracks,
        "replaced": replaced,
        "current": current_json(app),
        "status": app.status,
        "transport": transport_row(app),
    }))
}

#[cfg(test)]
mod tests;
