//! v293/MCP-09 — `export.render` + `export.status` over MCP (board card
//! t_48c356ad, slice 4a; spine docs/MCP-DESIGN.md D3–D7).
//!
//! Before this module an agent could build and arrange a project but never
//! get audio OUT of it. The tools drive the EXPORT window's own state and
//! its own button body, so the agent and the mouse cannot drift:
//!
//! - scope  → the window's three bools (`export_sel`, `export_whole`,
//!   `export_tracks`; the v122/v212 law — track scope = none of them),
//! - Track N scope → `select_track_plain` (the track the radio names is the
//!   SELECTED track, exactly as in the window),
//! - selection scope → `sel_clips` (the grid selection the radio reads),
//! - format → `export_fmt` (index into `ExportFormat::ALL`),
//! - destination → `export_path` (a FILE for the single-file scopes, a
//!   FOLDER for `tracks`),
//! - render → `App::do_export` — the Export button's body: the v34 R10
//!   snapshot push, then the render on the `slooper-export` WORKER thread.
//!
//! ## Async contract (ack `rendering`, poll)
//!
//! A render can take minutes; the MCP bridge answers within its UI timeout.
//! So `export.render` validates everything, starts the worker and returns
//! AT ONCE with `state: "rendering"` + a job id. `export.status` polls the
//! newest job (`idle | rendering | done`); `done` carries `ok`, the worker's
//! own echo line (the same text the status bar shows: what, where, how long)
//! and — for a single file — the OBSERVED byte size on disk. One job at a
//! time: a second `export.render` while one runs is `busy` (the worker is
//! already contending for the engine snapshot it applied).
//!
//! ## Overwrite law
//!
//! The window overwrites silently (the OS save dialog already asked). An
//! agent has no dialog, so existing destination files are REFUSED unless
//! `overwrite: true` (the `project.save` precedent).

use std::path::PathBuf;

use serde_json::{Value, json};

use crate::mcp::tools::{ToolDef, ToolError, ToolResult};

use super::{App, ExportJob};

pub fn register(v: &mut Vec<ToolDef>) {
    v.push(ToolDef {
        name: "export.render",
        description: "Render audio to disk through the EXPORT window's own seam. `scope`: \
                      \u{201c}whole\u{201d} (default \u{2014} every sounding track, lanes, mixer, \
                      effects and the master chain, one file), \u{201c}track\u{201d} (needs \
                      `track`, 0-based: that track alone, no master chain), \
                      \u{201c}tracks\u{201d} (every track that has clips, ONE FILE EACH named \
                      track-<N>.<ext> in the folder `path`), \u{201c}selection\u{201d} (needs \
                      `clips`: [{track,lane,index}] addresses from clips.list \u{2014} the grid \
                      selection becomes exactly them). `format`: wav (default) | flac | mp3 | ogg \
                      (mp3/ogg need ffmpeg on PATH). `path`: destination file (the extension is \
                      added/corrected for the format) or, for scope tracks, the folder; omitted = \
                      the project's folder under the projects dir. ASYNC: returns immediately \
                      with state \u{201c}rendering\u{201d} and a job id \u{2014} poll export.status \
                      for the result. Refuses an existing destination unless `overwrite:true`, \
                      and refuses while another render runs (busy).",
        schema: json!({
            "type": "object",
            "properties": {
                "scope": {"type": "string", "enum": ["whole", "track", "tracks", "selection"], "description": "what to render (default whole)"},
                "track": {"type": "integer", "description": "0-based track for scope=track (also becomes the GUI's selected track, like the Track N radio)"},
                "clips": {
                    "type": "array",
                    "description": "scope=selection: clip addresses (clips.list) to render; replaces the grid selection",
                    "items": {
                        "type": "object",
                        "properties": {
                            "track": {"type": "integer"},
                            "lane": {"type": "integer"},
                            "index": {"type": "integer"}
                        },
                        "required": ["track", "lane", "index"]
                    }
                },
                "format": {"type": "string", "enum": ["wav", "flac", "mp3", "ogg"], "description": "output format (default wav)"},
                "path": {"type": "string", "description": "destination file, or the destination FOLDER for scope=tracks"},
                "overwrite": {"type": "boolean", "description": "allow replacing existing destination file(s) (default false)"},
            },
        }),
        read: false,
        destructive: false,
        idempotent: false,
        execute: export_render,
    });
    v.push(ToolDef {
        name: "export.status",
        description: "Poll the newest export job: state idle (nothing started yet) | rendering | \
                      done. `done` carries `ok`, the worker's own result line (what / where / how \
                      long, or the error) and, for a single-file export, the observed file size \
                      in bytes. The job id grows with every export (GUI button or export.render), \
                      so compare it with the id export.render returned. Read-only.",
        schema: json!({"type": "object", "properties": {}}),
        read: true,
        destructive: false,
        idempotent: true,
        execute: export_status,
    });
}

// ── argument helpers ──────────────────────────────────────────────────────

fn opt_str<'a>(args: &'a Value, key: &str) -> Result<Option<&'a str>, ToolError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_str()
            .map(Some)
            .ok_or_else(|| ToolError::invalid(format!("{key} must be a string, got {v}"))),
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Scope {
    Whole,
    Track,
    Tracks,
    Selection,
}

impl Scope {
    fn name(self) -> &'static str {
        match self {
            Scope::Whole => "whole",
            Scope::Track => "track",
            Scope::Tracks => "tracks",
            Scope::Selection => "selection",
        }
    }
}

fn parse_scope(args: &Value) -> Result<Scope, ToolError> {
    Ok(match opt_str(args, "scope")? {
        None | Some("whole") => Scope::Whole,
        Some("track") => Scope::Track,
        Some("tracks") => Scope::Tracks,
        Some("selection") => Scope::Selection,
        Some(o) => {
            return Err(ToolError::invalid(format!(
                "scope \u{201c}{o}\u{201d} is unknown \u{2014} use whole | track | tracks | selection"
            )));
        }
    })
}

/// `wav|flac|mp3|ogg` → index into `ExportFormat::ALL` (what `export_fmt` holds).
fn parse_format(args: &Value) -> Result<usize, ToolError> {
    let want = opt_str(args, "format")?.unwrap_or("wav").to_ascii_lowercase();
    crate::audio_io::ExportFormat::ALL
        .iter()
        .position(|f| f.extension() == want)
        .ok_or_else(|| {
            ToolError::invalid(format!(
                "format \u{201c}{want}\u{201d} is unknown \u{2014} use wav | flac | mp3 | ogg"
            ))
        })
}

fn parse_clips(app: &App, args: &Value) -> Result<Vec<(usize, usize, usize)>, ToolError> {
    let arr = args
        .get("clips")
        .and_then(|c| c.as_array())
        .filter(|a| !a.is_empty())
        .ok_or_else(|| {
            ToolError::invalid(
                "scope selection needs `clips`: a non-empty array of {track, lane, index} (clips.list)",
            )
        })?;
    let mut out = Vec::with_capacity(arr.len());
    for (n, row) in arr.iter().enumerate() {
        let get = |k: &str| -> Result<usize, ToolError> {
            row.get(k)
                .and_then(|v| v.as_u64())
                .map(|v| v as usize)
                .ok_or_else(|| {
                    ToolError::invalid(format!("clips[{n}].{k} must be a non-negative integer"))
                })
        };
        let (t, k, i) = (get("track")?, get("lane")?, get("index")?);
        let exists = app
            .arr
            .tracks
            .get(t)
            .filter(|_| t < app.n_tracks)
            .and_then(|tr| tr.lanes.get(k))
            .is_some_and(|l| i < l.clips.len());
        if !exists {
            return Err(ToolError::not_found(format!(
                "clips[{n}] (track {t}, lane {k}, index {i}) is not a clip \u{2014} re-run clips.list"
            )));
        }
        if !out.contains(&(t, k, i)) {
            out.push((t, k, i));
        }
    }
    Ok(out)
}

/// The destination the window's own default would pick for an empty field
/// (do_export / do_export_tracks, v34 R9) — only needed for the overwrite
/// pre-check, the real resolution still happens in the seam.
fn resolved_dest(app: &App, scope: Scope, path: &str, ext: &str) -> Vec<PathBuf> {
    let raw = PathBuf::from(path.trim());
    let empty = raw.as_os_str().is_empty() || raw.to_string_lossy() == ".";
    if scope == Scope::Tracks {
        let mut folder = if empty {
            app.projects_dir().join(&app.proj_name)
        } else {
            raw
        };
        // do_export_tracks: a typed FILE path exports into its folder.
        if folder
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.contains('.'))
        {
            if let Some(par) = folder.parent().filter(|p| !p.as_os_str().is_empty()) {
                folder = par.to_path_buf();
            }
        }
        return (1..=app.n_tracks)
            .map(|t| folder.join(format!("{}.{ext}", crate::project::sanitize_name(&format!("track-{t}")))))
            .collect();
    }
    let mut p = if empty {
        let stem = match scope {
            Scope::Selection => "selection".to_string(),
            Scope::Whole => "project".to_string(),
            _ => format!("track-{}", app.selected + 1),
        };
        let base = if app.proj_name.trim().is_empty() {
            "slooper".to_string()
        } else {
            app.proj_name.trim().to_string()
        };
        app.projects_dir().join(&app.proj_name).join(format!("{base}-{stem}"))
    } else {
        raw
    };
    let has = p
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case(ext));
    if !has {
        p.set_extension(ext);
    }
    vec![p]
}

// ── tools ─────────────────────────────────────────────────────────────────

fn export_render(app: &mut App, args: &Value) -> ToolResult {
    let scope = parse_scope(args)?;
    let fmt_idx = parse_format(args)?;
    let overwrite = match args.get("overwrite") {
        None | Some(Value::Null) => false,
        Some(v) => v
            .as_bool()
            .ok_or_else(|| ToolError::invalid(format!("overwrite must be a boolean, got {v}")))?,
    };
    let path = opt_str(args, "path")?.unwrap_or("").to_string();
    // ── validate EVERYTHING before touching a single GUI field (atomic) ──
    let track = match scope {
        Scope::Track => {
            let t = args
                .get("track")
                .and_then(|t| t.as_u64())
                .ok_or_else(|| ToolError::invalid("scope track needs an integer `track` (0-based)"))?;
            if t >= app.n_tracks as u64 {
                return Err(ToolError::out_of_range(format!(
                    "track {t} does not exist \u{2014} this project has {} track(s): 0..{}",
                    app.n_tracks,
                    app.n_tracks - 1
                )));
            }
            Some(t as usize)
        }
        _ => None,
    };
    let clips = if scope == Scope::Selection {
        Some(parse_clips(app, args)?)
    } else {
        None
    };
    if matches!(app.export_job, ExportJob::Rendering { .. }) {
        return Err(ToolError::busy(
            "an export is still rendering \u{2014} poll export.status, then render again",
        ));
    }
    let ext = crate::audio_io::ExportFormat::ALL[fmt_idx].extension();
    if !overwrite {
        let taken: Vec<String> = resolved_dest(app, scope, &path, ext)
            .into_iter()
            .filter(|p| p.exists())
            .map(|p| p.display().to_string())
            .collect();
        if !taken.is_empty() {
            return Err(ToolError::invalid(format!(
                "destination already exists ({}) \u{2014} pass overwrite:true to replace it, or pick another path",
                taken.join(", ")
            )));
        }
    }
    // ── drive the window's own state, then its own button body ──────────
    app.export_fmt = fmt_idx;
    app.export_path = path;
    app.export_sel = scope == Scope::Selection;
    app.export_whole = scope == Scope::Whole;
    app.export_tracks = scope == Scope::Tracks;
    if let Some(t) = track {
        app.select_track_plain(t);
    }
    if let Some(c) = clips {
        app.sel_clips = c;
    }
    let before = match &app.export_job {
        ExportJob::Idle => 0,
        ExportJob::Rendering { id, .. } | ExportJob::Done { id, .. } => *id,
    };
    app.do_export();
    // Observed-then-ack: the seam either started a worker (a NEW job in
    // `Rendering`) or refused with its own status line.
    match &app.export_job {
        ExportJob::Rendering { id, target } if *id > before => {
            let (id, target) = (*id, target.clone());
            app.status = format!("MCP: export started \u{b7} {} \u{b7} {target}", scope.name());
            Ok(json!({
                "state": "rendering",
                "job": id,
                "scope": scope.name(),
                "format": ext,
                "target": target,
                "poll": "export.status",
            }))
        }
        _ => Err(ToolError::invalid(format!(
            "the export did not start \u{2014} {}",
            app.status
        ))),
    }
}

fn export_status(app: &mut App, _args: &Value) -> ToolResult {
    // A poll must never read older than the worker's channel.
    app.drain_export_results();
    Ok(match &app.export_job {
        ExportJob::Idle => json!({"state": "idle", "job": 0}),
        ExportJob::Rendering { id, target } => json!({
            "state": "rendering",
            "job": id,
            "target": target,
        }),
        ExportJob::Done { id, target, ok, message } => {
            let mut v = json!({
                "state": "done",
                "job": id,
                "ok": ok,
                "target": target,
                "message": message,
            });
            // A single-file target is a file on disk: report what is THERE.
            if *ok {
                if let Ok(md) = std::fs::metadata(target) {
                    if md.is_file() {
                        v["bytes"] = json!(md.len());
                    }
                }
            }
            v
        }
    })
}

#[cfg(test)]
mod tests;
