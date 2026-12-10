//! v315 — `instrument.*` over MCP (board card t_3b5e2c10): the ♪ synth
//! picker as a tool family.
//!
//! Binding an instrument (a bundled script synth or a scanned VSTi / CLAP
//! instrument) to a track was GUI-only: `chain.pick` refuses instruments
//! ("they bind via ♪") and `windows.open synth:N` answers `not_found` on an
//! unbound track, so on a fresh project no agent could instantiate a synth
//! and every `plugin.*` / `sampler.*` / `drum.*` tool stayed unreachable
//! (the sweep had to smuggle a hand-built project fixture through
//! `project.load`). This module is the missing seam — a CHILD module of
//! `ui` (the mcp_mixer precedent) so the handlers ride the picker's own
//! click path, `App::set_track_synth_stem_opt` (stem → rebuild → engine
//! `SetTrackSynth` → persist → status echo), not a mirror poke.
//!
//! Contract notes:
//! - `instrument.bind` NEVER opens the plugin's native editor window (the
//!   GUI click does, via the v0.10 auto-GUI rule): an agent call must not
//!   spawn a window; `windows.*` owns window state.
//! - Hosted instruments load ASYNC on the plugin thread (a cold bridged
//!   VSTi takes seconds): the ack is `status:"loading"` and
//!   `instrument.list` reports `loading` -> `ready` (or `failed`), the
//!   `chain.pick` plugin contract. Script synths are synchronous: the ack
//!   is `status:"bound"` with the observed live instance.
//! - Re-binding the already-active instrument is a no-op ack
//!   (`already_bound`) exactly like the picker's `!active` click guard
//!   (a re-bind would reset the synth's parameters).
//! - The read-only latch is the registry's (`read:false` on bind/unbind);
//!   `instrument.list` is read-only.

use serde_json::{Value, json};

use crate::audio::SynthHandle;
use crate::mcp::tools::{ToolDef, ToolError, ToolResult};

use super::mcp_mixer::{ensure_plugin_scan, scan_state_json, wait_plugin_scan};
use super::{App, vst_synth_decode, vst_synth_encode};

#[cfg(test)]
mod tests;

// ── registration ──────────────────────────────────────────────────────────

pub fn register(v: &mut Vec<ToolDef>) {
    v.push(ToolDef {
        name: "instrument.list",
        description: "The \u{266a} synth picker as data: every bindable instrument \
                      (bundled script synths: id = stem; scanned plugin instruments: id = \
                      file path, plus `bind` = the exact stem string) and each track's \
                      current binding with its live status (none | loading | ready | \
                      failed). The first call starts the plugin scan itself (no window \
                      needed); `scanning`/`scanned`/`count`/`scan_note` report the true \
                      scan state \u{2014} poll until scanned=true. Optional `track` narrows the \
                      binding rows to one track. Read-only.",
        schema: json!({
            "type": "object",
            "properties": {
                "track": {"type": "integer", "description": "optional 0-based track index (narrows `tracks` to that row)"},
            },
        }),
        read: true,
        destructive: false,
        idempotent: true,
        execute: instrument_list,
    });
    v.push(ToolDef {
        name: "instrument.bind",
        description: "Bind an instrument to a track \u{2014} the \u{266a} picker's own click path. \
                      `instrument` is a script synth stem (piano, sampler, drums, \u{2026}), a \
                      scanned plugin instrument's file path or exact name, or the exact \
                      `bind` string from instrument.list. Script synths ack \
                      status=\u{201c}bound\u{201d} with the observed live instance; hosted plugins \
                      ack status=\u{201c}loading\u{201d} (async load on the plugin thread \u{2014} poll \
                      instrument.list until the track's status is \u{201c}ready\u{201d}). Effects and \
                      non-instrument plugins are refused (they go on chain.pick). Binding the \
                      already-active instrument acks status=\u{201c}already_bound\u{201d} and changes \
                      nothing. Never opens the plugin's editor window (windows.* owns \
                      windows). A plugin needle starts the plugin scan itself when none has \
                      run; while it is still in flight the answer is the retryable `busy`.",
        schema: json!({
            "type": "object",
            "properties": {
                "track": {"type": "integer", "description": "0-based track index"},
                "instrument": {"type": "string", "description": "script stem, plugin path/name, or `bind` string from instrument.list"},
            },
            "required": ["track", "instrument"],
        }),
        read: false,
        destructive: false,
        idempotent: true,
        execute: instrument_bind,
    });
    v.push(ToolDef {
        name: "instrument.unbind",
        description: "Unbind a track's instrument \u{2014} the picker's \u{201c}piano \u{2014} default\u{201d} \
                      row: the track returns to the default (a MIDI-carrying track plays \
                      through its own default piano instance; a track with no MIDI clips \
                      holds no instance). A hosted plugin instance is held and reaped on the \
                      UI thread exactly as the GUI path does; an in-flight plugin load is \
                      superseded. Acks the observed post-state.",
        schema: json!({
            "type": "object",
            "properties": {
                "track": {"type": "integer", "description": "0-based track index"},
            },
            "required": ["track"],
        }),
        read: false,
        destructive: true,
        idempotent: true,
        execute: instrument_unbind,
    });
}

// ── helpers ───────────────────────────────────────────────────────────────

fn want_track(app: &App, args: &Value) -> Result<usize, ToolError> {
    let t = args
        .get("track")
        .and_then(|t| t.as_u64())
        .ok_or_else(|| ToolError::invalid("needs an integer \"track\" (0-based)"))?;
    if t >= app.n_tracks as u64 {
        return Err(ToolError::out_of_range(format!(
            "track {t} does not exist \u{2014} this project has {} track(s): 0..{}",
            app.n_tracks,
            app.n_tracks - 1
        )));
    }
    Ok(t as usize)
}

/// One track's binding row, re-read from the live tables (the same source
/// the read tool and the observed-then-ack echo share).
fn track_row(app: &App, t: usize) -> Value {
    let stem = app.track_synth[t].clone().filter(|s| !s.is_empty());
    let live = app.track_synth_inst.get(t).and_then(|s| s.clone());
    let loading = app.vst_synth_open.get(t).is_some_and(|s| s.is_some());
    let status = if loading {
        "loading"
    } else if live.is_some() {
        "ready"
    } else if stem.is_some() {
        "failed"
    } else {
        "none"
    };
    let (kind, name) = match (&stem, live.as_deref()) {
        (Some(s), _) if vst_synth_decode(s).is_some() => {
            let (_, p, _) = vst_synth_decode(s).expect("decoded above");
            let scanned = app.vst_scan.iter().find(|e| e.path.to_string_lossy() == p);
            let name = match live.as_deref() {
                Some(SynthHandle::Vst(e)) => e.name().to_string(),
                _ => scanned.map(|e| e.name.clone()).unwrap_or_else(|| p.to_string()),
            };
            ("plugin", Some(name))
        }
        (Some(s), _) => (
            "script",
            Some(app.synth_registry.desc(s).map(|d| d.name.clone()).unwrap_or_else(|| s.clone())),
        ),
        (None, Some(_)) => ("default", Some("piano".to_string())),
        (None, None) => ("none", None),
    };
    json!({
        "track": t,
        "binding": stem,
        "kind": kind,
        "name": name,
        "status": status,
        "live": live.is_some(),
        "native": live.as_deref().map(|h| matches!(h, SynthHandle::Script(_))),
    })
}

fn rows(app: &App, only: Option<usize>) -> Vec<Value> {
    (0..app.n_tracks).filter(|t| only.is_none_or(|o| o == *t)).map(|t| track_row(app, t)).collect()
}

fn instrument_list(app: &mut App, args: &Value) -> ToolResult {
    let only = match args.get("track") {
        None | Some(Value::Null) => None,
        Some(_) => Some(want_track(app, args)?),
    };
    ensure_plugin_scan(app);
    app.poll_vst_opens();
    let scripts: Vec<Value> = app
        .synth_registry
        .stems()
        .into_iter()
        .map(|stem| {
            json!({
                "id": stem,
                "name": app.synth_registry.desc(&stem).map(|d| d.name.clone()).unwrap_or_else(|| stem.clone()),
                "bind": stem,
            })
        })
        .collect();
    let plugins: Vec<Value> = app
        .vst_scan
        .iter()
        .filter(|e| e.instrument)
        .map(|e| {
            json!({
                "id": e.path.to_string_lossy(),
                "name": e.name,
                "kind": e.kind.tag(),
                "plugin_id": e.plugin_id,
                "bind": vst_synth_encode(e.kind, &e.path.to_string_lossy(), e.plugin_id.as_deref()),
                "error": e.error,
            })
        })
        .collect();
    let mut out = json!({
        "scripts": scripts,
        "plugins": plugins,
        "tracks": rows(app, only),
        "note": "instrument.bind accepts a script id, a plugin path/name, or a `bind` string; \
                 plugins load async (status loading -> ready). The plugin scan starts on the \
                 first list/bind call (no window needed).",
    });
    if let (Some(o), Some(st)) = (out.as_object_mut(), scan_state_json(app).as_object()) {
        for (k, v) in st {
            o.insert(k.clone(), v.clone());
        }
    }
    Ok(out)
}

/// What the needle resolved to.
enum Resolved {
    Script(String),
    Plugin { stem: String, name: String },
}

fn resolve(app: &mut App, needle: &str, name_match: &mut Option<Value>) -> Result<Resolved, ToolError> {
    // 1) a script synth stem (the picker's [rust] rows).
    if app.synth_registry.stems().iter().any(|s| s == needle) {
        return Ok(Resolved::Script(needle.to_string()));
    }
    // 2) an effect stem is a precise mistake worth naming.
    if app.fx_registry.stems().iter().any(|s| s == needle) {
        return Err(ToolError::wrong_kind(format!(
            "\"{needle}\" is an effect script, not an instrument \u{2014} effects go on a chain \
             (chain.pick); instrument.list names the bindable instruments"
        )));
    }
    // 3) a scanned plugin: needs the scan.
    ensure_plugin_scan(app);
    let known = |app: &App| {
        app.vst_scan.iter().any(|e| {
            e.path.to_string_lossy() == needle
                || e.name == needle
                || vst_synth_encode(e.kind, &e.path.to_string_lossy(), e.plugin_id.as_deref()) == needle
        })
    };
    if !known(app) {
        wait_plugin_scan(app, std::time::Duration::from_millis(2000));
        if !known(app) && app.vst_scan_rx.is_some() {
            return Err(ToolError::busy(format!(
                "the plugin scan is still running (started by this call) \u{2014} \"{needle}\" is \
                 not resolvable yet; retry instrument.bind in a few seconds (instrument.list \
                 reports scanning/count)"
            )));
        }
    }
    let by_stem = |e: &crate::vsthost::VstEntry| {
        vst_synth_encode(e.kind, &e.path.to_string_lossy(), e.plugin_id.as_deref()) == needle
    };
    let hits: Vec<crate::vsthost::VstEntry> = {
        let exact: Vec<_> = app
            .vst_scan
            .iter()
            .filter(|e| by_stem(e) || e.path.to_string_lossy() == needle)
            .cloned()
            .collect();
        if exact.is_empty() {
            app.vst_scan.iter().filter(|e| e.name == needle).cloned().collect()
        } else {
            exact
        }
    };
    if hits.is_empty() {
        return Err(ToolError::not_found(format!(
            "unknown instrument \"{needle}\" \u{2014} instrument.list names {} script synth(s) + {} \
             scanned plugin instrument(s) (a plugin id is its file path)",
            app.synth_registry.stems().len(),
            app.vst_scan.iter().filter(|e| e.instrument && e.error.is_none()).count()
        )));
    }
    // Deterministic pick across duplicate copies (the v310 chain.pick rule,
    // instrument-flavoured): first USABLE instrument copy in scan order.
    let pick = hits
        .iter()
        .find(|e| e.error.is_none() && e.instrument)
        .unwrap_or(&hits[0])
        .clone();
    if hits.len() > 1 {
        *name_match = Some(json!({
            "rule": "matched several entries: first usable instrument in scan order wins \
                     (pass the exact `bind` string to choose another)",
            "chosen": pick.path.to_string_lossy(),
            "others": hits.iter().filter(|e| e.path != pick.path || e.plugin_id != pick.plugin_id)
                .map(|e| e.path.to_string_lossy().into_owned()).collect::<Vec<_>>(),
        }));
    }
    if let Some(err) = &pick.error {
        return Err(ToolError::wrong_kind(format!(
            "\"{}\" failed to open during the scan: {err} \u{2014} fix the folder or rescan",
            pick.name
        )));
    }
    if !pick.instrument {
        return Err(ToolError::wrong_kind(format!(
            "\"{}\" is an effect plugin, not an instrument \u{2014} effects go on a chain \
             (chain.pick); instrument.list names the bindable instruments",
            pick.name
        )));
    }
    Ok(Resolved::Plugin {
        stem: vst_synth_encode(pick.kind, &pick.path.to_string_lossy(), pick.plugin_id.as_deref()),
        name: pick.name,
    })
}

fn instrument_bind(app: &mut App, args: &Value) -> ToolResult {
    let t = want_track(app, args)?;
    let needle = args
        .get("instrument")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ToolError::invalid("needs a string \"instrument\" (see instrument.list)"))?
        .to_string();
    let mut name_match = None;
    let resolved = resolve(app, &needle, &mut name_match)?;
    let (stem, label, is_plugin) = match &resolved {
        Resolved::Script(s) => (s.clone(), s.clone(), false),
        Resolved::Plugin { stem, name } => (stem.clone(), name.clone(), true),
    };
    // The picker's `!active` click guard: re-binding what already plays
    // would reset the synth's parameters for nothing.
    let status = if app.track_synth[t].as_deref() == Some(stem.as_str())
        && (app.track_synth_inst[t].is_some() || app.vst_synth_open[t].is_some())
    {
        "already_bound"
    } else {
        // Ride the picker's own click path; never auto-open the editor.
        app.set_track_synth_stem_opt(t, &stem, false);
        if is_plugin {
            "loading"
        } else if app.track_synth_inst[t].is_some() {
            "bound"
        } else {
            return Err(ToolError::wrong_kind(format!(
                "binding \"{label}\" produced no live instance: {}",
                app.status
            )));
        }
    };
    let mut out = json!({
        "track": t,
        "status": status,
        "instrument": track_row(app, t),
        "status_line": app.status,
        "note": match (status, is_plugin) {
            ("loading", _) => "async load on the plugin thread \u{2014} poll instrument.list until \
                               this track's status is \"ready\" (or \"failed\")",
            ("already_bound", _) => "this instrument is already bound to the track \u{2014} nothing changed",
            _ => "script synth bound and live; plugin.describe / plugin.params address it as \
                  {track}",
        },
    });
    if let Some(m) = name_match {
        out["name_match"] = m;
    }
    Ok(out)
}

fn instrument_unbind(app: &mut App, args: &Value) -> ToolResult {
    let t = want_track(app, args)?;
    let before = track_row(app, t);
    let was_bound = !before["binding"].is_null() || app.vst_synth_open[t].is_some();
    if was_bound {
        app.set_track_synth_stem_opt(t, "", false);
    }
    Ok(json!({
        "track": t,
        "status": if was_bound { "unbound" } else { "already_unbound" },
        "was": before,
        "instrument": track_row(app, t),
        "status_line": app.status,
    }))
}
