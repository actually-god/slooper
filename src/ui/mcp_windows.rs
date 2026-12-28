//! v111/MCP-03: the `windows.*` tool family (docs/MCP-DESIGN.md D4/D5,
//! board card t_5cd0d1e5).
//!
//! Registry model (design D4): every roster window answers to a STABLE
//! machine id — the four primaries by [`PrimKind`] key
//! (`rack`/`binds`/`monitor`/`mixer`), dynamic windows by `DynKind::key()`
//! with the one params extension (`params:synth:<t>` /
//! `params:chain:<t>:<r>`; `win_id`/`win_slot` in ui.rs). Roster indices
//! never surface. Host-side native plugin editor windows (Linux X11
//! top-levels / Windows embedded chrome) are listed and closed here
//! (`vst:<t>`, `vstfx:<t>:<row>`); move/resize/open of editors is a
//! DOCUMENTED v1 boundary — Linux editors are WM-positioned (no host seam
//! exists), Windows chrome is a roster window with the full float/dock
//! path, and editor OPENING is the crash-guarded GUI action.
//!
//! Every write mutates the SAME UI-thread state the mouse uses (D3 — the
//! handlers run inside `McpServer::drain`), echoes the post-change
//! geometry through the same getter `windows.list` uses
//! (observed-then-ack), and status-echoes like every other user action
//! (v72 doctrine).

use serde_json::{json, Value};

use super::*;
use crate::mcp::tools::{ToolDef, ToolError, ToolResult};

/// Title-band margin that must stay inside the viewport when a floating
/// window is moved (reachable header = closable window).
const MIN_VIS: f32 = 60.0;
/// Usability floor / ceiling for `windows.resize` (ceiling = the
/// viewport: a window larger than the screen is a lost window).
const MIN_W: f32 = 120.0;
const MIN_H: f32 = 80.0;

const EDGE_NAMES: [&str; 4] = ["left", "right", "bottom", "top"];

// ── registration (ONE line in mcp::tools::install_all) ───────────────────

pub(crate) fn register(v: &mut Vec<ToolDef>) {
    let id = json!({"type": "string", "description": ID_DESC});
    let f = |d: &str| json!({"type": "number", "description": d});
    v.push(ToolDef {
        name: "windows.list",
        description: LIST_DESC,
        schema: json!({"type": "object", "properties": {}}),
        read: true,
        destructive: false,
        idempotent: true,
        execute: list,
    });
    v.push(ToolDef {
        name: "windows.open",
        description: OPEN_DESC,
        schema: json!({
            "type": "object",
            "properties": {
                "id": id,
                "asset": {"type": "integer", "minimum": 0, "description":
                    "roll/auto only: asset id (assets.list). roll: MIDI asset \
                     (absent = fresh pattern); auto: automation asset"},
            },
            "required": ["id"],
        }),
        read: false,
        destructive: false,
        idempotent: true,
        execute: open,
    });
    v.push(ToolDef {
        name: "windows.close",
        description: CLOSE_DESC,
        schema: json!({"type": "object", "properties": {"id": id}, "required": ["id"]}),
        read: false,
        destructive: false,
        idempotent: true,
        execute: close,
    });
    v.push(ToolDef {
        name: "windows.move",
        description: MOVE_DESC,
        schema: json!({
            "type": "object",
            "properties": {"id": id, "x": f("window top-left x"), "y": f("window top-left y")},
            "required": ["id", "x", "y"],
        }),
        read: false,
        destructive: false,
        idempotent: true,
        execute: wmove,
    });
    v.push(ToolDef {
        name: "windows.resize",
        description: RESIZE_DESC,
        schema: json!({
            "type": "object",
            "properties": {
                "id": id,
                "w": f("width >=120"),
                "h": f("height >=80"),
            },
            "required": ["id", "w", "h"],
        }),
        read: false,
        destructive: false,
        idempotent: true,
        execute: wresize,
    });
    v.push(ToolDef {
        name: "windows.dock",
        description: DOCK_DESC,
        schema: json!({
            "type": "object",
            "properties": {
                "id": id,
                "edge": {"description": "left | right | bottom | top (or 0..3)",
                          "oneOf": [{"type": "string"}, {"type": "integer", "minimum": 0, "maximum": 3}]},
                "rank": {"type": "integer", "minimum": 0, "description":
                          "slot along the edge (0-based); default tail"},
            },
            "required": ["id", "edge"],
        }),
        read: false,
        destructive: false,
        idempotent: true,
        execute: wdock,
    });
    v.push(ToolDef {
        name: "windows.undock",
        description: UNDOCK_DESC,
        schema: json!({
            "type": "object",
            "properties": {"id": id, "x": f("optional new top-left x"), "y": f("optional new top-left y")},
            "required": ["id"],
        }),
        read: false,
        destructive: false,
        idempotent: true,
        execute: wundock,
    });
    v.push(ToolDef {
        name: "windows.layout.save",
        description: LAYOUT_SAVE_DESC,
        schema: json!({
            "type": "object",
            "properties": {"name": {"type": "string", "description": "template name (re-capture replaces)"}},
            "required": ["name"],
        }),
        read: false,
        destructive: false,
        idempotent: false,
        execute: layout_save,
    });
    v.push(ToolDef {
        name: "windows.layout.restore",
        description: LAYOUT_RESTORE_DESC,
        schema: json!({
            "type": "object",
            "properties": {"name": {"type": "string", "description": "saved template name"}},
            "required": ["name"],
        }),
        read: false,
        destructive: false,
        idempotent: true,
        execute: layout_restore,
    });
}

const ID_DESC: &str = "stable window id from windows.list (e.g. rack, mixer, \
                       drums, roll, chain:<track>, params:synth:<track>, \
                       params:chain:<track>:<row>, vst:<track>, vstfx:<track>:<row>)";

// ── observation (the getter every echo reads through) ────────────────────

fn rect_json(r: [f32; 4]) -> Value {
    json!([
        (r[0] * 10.0).round() / 10.0,
        (r[1] * 10.0).round() / 10.0,
        (r[2] * 10.0).round() / 10.0,
        (r[3] * 10.0).round() / 10.0,
    ])
}

/// The observed state of one roster slot — `windows.list` rows and every
/// write-echo are built HERE, so "did it really happen?" cannot drift
/// between the read and the ack (design D4 observed-then-ack).
fn entry(app: &App, idx: usize) -> Value {
    let docked = is_docked(app, idx);
    let live = if docked {
        app.dock_rects.get(idx).copied().unwrap_or([0.0; 4])
    } else {
        win_rect(app, idx)
    };
    let rect = if live[2] > 8.0 && live[3] > 8.0 {
        rect_json(live)
    } else if docked {
        // Docked but never measured (opened this frame): no lie, no guess.
        Value::Null
    } else {
        rect_json(float_footprint(app, idx))
    };
    let edge = dock_edge(app, idx).clamp(0, 3) as usize;
    json!({
        "id": win_id(app, idx),
        "kind": if idx < 4 { "primary" } else { "dynamic" },
        "title": win_title(app, idx),
        "open": win_visible(app, idx),
        "docked": docked,
        "edge": dock_edge(app, idx),
        "edge_name": EDGE_NAMES[edge],
        "rank": dock_order(app, idx),
        "rect": rect,
        "float_rect": rect_json(win_rect(app, idx)),
    })
}

fn editor_entry(id: String, w: &crate::vstedit::EditorWindow) -> Value {
    let (wpx, hpx) = w.editor_size();
    json!({
        "id": id,
        "kind": "editor",
        "title": w.identity(),
        "open": !w.is_closed(),
        "path": w.path(),
        "size": [wpx, hpx],
    })
}

fn editor_ids(app: &App) -> Vec<(String, DynKind, bool)> {
    // Deterministic order: HashMap iteration is random; agents cache lists.
    let mut out: Vec<(String, DynKind, bool)> = Vec::new();
    let mut ts: Vec<usize> = app.vst_editors.keys().copied().collect();
    ts.sort_unstable();
    for t in ts {
        // Windows embed chrome appears in `windows` as a roster window —
        // never double-list the same window.
        if !app.dyn_wins.iter().any(|w| w.kind == DynKind::Vst(t)) {
            out.push((format!("vst:{t}"), DynKind::Vst(t), true));
        }
    }
    let mut tr: Vec<(usize, usize)> = app.fx_vst_editors.keys().copied().collect();
    tr.sort_unstable();
    for (t, r) in tr {
        if !app.dyn_wins.iter().any(|w| w.kind == DynKind::VstFx(t, r)) {
            out.push((format!("vstfx:{t}:{r}"), DynKind::VstFx(t, r), false));
        }
    }
    out
}

fn list_entries(app: &App) -> Vec<Value> {
    (0..win_count(app)).map(|i| entry(app, i)).collect()
}

// ── argument plumbing ────────────────────────────────────────────────────

fn need_id(args: &Value) -> Result<&str, ToolError> {
    args.get("id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| ToolError::invalid("this tool needs a string \"id\" (see windows.list)"))
}

/// Resolve a stable id to a REGISTERED roster slot; the refusal lists the
/// live ids (design D4: self-documenting errors).
fn resolve(app: &App, id: &str) -> Result<usize, ToolError> {
    if let Some(idx) = win_slot(app, id) {
        return Ok(idx);
    }
    // Editor ids are real ids — they just have no roster slot (v1
    // boundary; close is supported, geometry is not).
    if editor_kind(id).is_some() {
        return Err(ToolError::wrong_kind(
            "native plugin editor windows (kind \"editor\" in windows.editors) \
             are WM-managed top-levels — list/close supported, geometry is not",
        ));
    }
    Err(ToolError::not_found(format!(
        "unknown window id \"{id}\" — live ids: {}",
        win_id_hints(app)
    )))
}

/// Ids that PARSE as editor kinds even while no window is live (so the
/// boundary error is right on closed/never-opened ids too).
fn editor_kind(id: &str) -> Option<DynKind> {
    match DynKind::from_key(id) {
        k @ (Some(DynKind::Vst(_)) | Some(DynKind::VstFx(_, _))) => k,
        _ => None,
    }
}

fn num(args: &Value, key: &str) -> Option<f32> {
    args.get(key).and_then(|v| v.as_f64()).map(|x| x as f32)
}

fn need_num(args: &Value, key: &str) -> Result<f32, ToolError> {
    num(args, key).ok_or_else(|| ToolError::invalid(format!("{key} must be a number")))
}

/// Clamp a wanted top-left so the title band stays reachable (MIN_VIS px
/// of window on every side that could leave the viewport).
fn clamp_pos(app: &App, idx: usize, x: f32, y: f32) -> [f32; 2] {
    let r = win_rect(app, idx);
    let f = float_footprint(app, idx);
    // Only the WIDTH matters for the top-left clamp: the title band is the
    // reachability target (its height is fixed chrome, not window state).
    let w = if r[2] > 8.0 { r[2] } else { f[2] };
    let vp = app.vp_rect;
    let nx = x.clamp(vp[0] + MIN_VIS - w, vp[0] + vp[2] - MIN_VIS);
    let ny = y.clamp(vp[1] + MIN_VIS, vp[1] + vp[3] - MIN_VIS);
    [nx, ny]
}

fn set_float_rect(app: &mut App, idx: usize, r: [f32; 4]) {
    if idx < 4 {
        let f = match idx {
            0 => &mut app.side_wins.rack,
            1 => &mut app.side_wins.binds,
            2 => &mut app.side_wins.monitor,
            _ => &mut app.side_wins.mixer,
        };
        *f = r;
    } else {
        app.dyn_wins[idx - 4].rect = r;
    }
}

/// Mutations persist exactly like the mouse paths: dirty + save (the dock
/// helpers' own pair), and echo through the status line (v72).
fn commit(app: &mut App, status: impl Into<String>) {
    app.side_dirty = true;
    app.status = status.into();
    app.save_config();
}

// ── tools ────────────────────────────────────────────────────────────────

const LIST_DESC: &str = "List every window the agent can address: `windows` = \
                         the dock/floating roster (4 primaries + every dynamic \
                         window opened this session) with id, kind, title, open, \
                         docked, edge_name (left/right/bottom/top), rank along the \
                         edge, rect [x,y,w,h] (live dock rect when docked, float \
                         rect otherwise; null only for a window docked before its \
                         first drawn frame) and float_rect. `editors` = host-side \
                         native plugin editor windows (WM-managed; list/close \
                         only — see windows.move). Read-only: touches nothing.";
fn list(app: &mut App, _args: &Value) -> ToolResult {
    let eds: Vec<Value> = editor_ids(app)
        .into_iter()
        .map(|(id, k, synth)| {
            let w = if synth {
                app.vst_editors.get(&match k {
                    DynKind::Vst(t) => t,
                    _ => unreachable!(),
                })
            } else {
                let (t, r) = match k {
                    DynKind::VstFx(t, r) => (t, r),
                    _ => unreachable!(),
                };
                app.fx_vst_editors.get(&(t, r))
            };
            match w {
                Some(w) => editor_entry(id, w),
                None => Value::Null,
            }
        })
        .filter(|v| !v.is_null())
        .collect();
    Ok(json!({"windows": list_entries(app), "editors": eds}))
}

const OPEN_DESC: &str = "Open a window by id. Primaries (rack/binds/monitor/\
                         mixer) and drums/master/chain:<track>/synths:<track> \
                         always; synth:<track> opens the slider window ONLY for \
                         a bound script synth (unbound = not_found naming the \
                         ♪ picker — instruments bind outside chain.*; \
                         hosted-plugin = wrong_kind — its own editor is the \
                         surface); roll with optional {asset} (MIDI \
                         asset id — absent = fresh pattern); auto with optional \
                         {asset} (automation asset); params ONLY by target id \
                         (params:synth:<track> or params:chain:<track>:<row>, \
                         needs a live plugin instance); fx:<track>:<row> needs a \
                         script FX on that row. Native plugin EDITOR windows \
                         (vst:*, vstfx:*) are NOT opened here (crash-guarded GUI \
                         action) — an already-open editor id returns its state. \
                         Ack echoes the window through the windows.list getter.";
fn open(app: &mut App, args: &Value) -> ToolResult {
    let id = need_id(args)?;
    if let Some(p) = PrimKind::from_key(id) {
        set_visible(app, p.idx(), true);
        commit(app, format!("window \"{}\" opened", win_title(app, p.idx())));
        return Ok(json!({"window": entry(app, p.idx()), "status": app.status}));
    }
    let kind = DynKind::from_key(id).ok_or_else(|| {
        ToolError::not_found(format!("unknown window id \"{id}\" — live ids: {}", win_id_hints(app)))
    })?;
    // Track-indexed kinds validate BEFORE touching state.
    let track_of = |k: DynKind| -> Option<usize> {
        match k {
            DynKind::Chain(t) | DynKind::Synth(t) | DynKind::Synths(t) | DynKind::Vst(t) => Some(t),
            DynKind::Fx(t, _) | DynKind::VstFx(t, _) => Some(t),
            _ => None,
        }
    };
    if let Some(t) = track_of(kind) {
        if t >= app.n_tracks {
            return Err(ToolError::out_of_range(format!(
                "track {t} out of range (0..{} for {id})",
                app.n_tracks
            )));
        }
    }
    match kind {
        DynKind::Params => {
            if id.starts_with("params:") && params_target(id).is_none() {
                return Err(ToolError::invalid(
                    "bad params id syntax — use params:synth:<track> or \
                     params:chain:<track>:<row> (bare \"params\" re-shows the \
                     current one)",
                ));
            }
            let Some(target) = params_target(id) else {
                if win_slot(app, "params").is_some_and(|i| win_visible(app, i)) {
                    return Ok(json!({"window": entry(app, win_slot(app, "params").unwrap()), "status": app.status}));
                }
                return Err(ToolError::invalid(
                    "params opens ON a plugin: use id params:synth:<track> or \
                     params:chain:<track>:<row> (live plugins: chain/asset tools)",
                ));
            };
            let Some(entry_arc) = app.target_entry(target) else {
                return Err(ToolError::not_found(format!(
                    "no plugin instance at {id} — open one first (chain tools / binding)"
                )));
            };
            app.params_win = Some(target);
            app.params_filter.clear();
            commit(app, format!("{}: parameter window opened", entry_arc.name()));
        }
        DynKind::Drums => {
            app.show_drums = true;
            commit(app, "DRUM MACHINE opened");
        }
        DynKind::Master => {
            app.show_master = true;
            commit(app, "MASTER OUT opened");
        }
        DynKind::Chain(t) => {
            app.fx_window = Some(t);
            let echo = format!("FX chain opened for {}", app.trk_phrase(t));
            commit(app, echo);
        }
        DynKind::Synth(t) => {
            // v285 (card t_48258de1): the slider window exists only for a
            // BOUND SCRIPT synth — mirror the GUI's own contract (the ♪
            // button gates on a live instance and routes hosted plugins to
            // their OWN window; the draw-path guards self-park everything
            // else, so an unvalidated open used to ack a phantom the
            // roster would never show). Refuse at the door, pre-state.
            let hosted = app
                .track_synth[t]
                .as_deref()
                .is_some_and(|s| vst_synth_decode(s).is_some());
            if hosted {
                return Err(ToolError::wrong_kind(format!(
                    "track {}'s instrument is a hosted plugin — its OWN window \
                     is the parameter surface; windows.open never spawns plugin \
                     editors (the GUI ♪ button opens it; live editors appear in \
                     windows.editors and retire via windows.close vst:{})",
                    t + 1,
                    t
                )));
            }
            if app.track_synth_inst[t].is_none() {
                return Err(ToolError::not_found(format!(
                    "track {} has no instrument bound — bind one with \
                     instrument.bind (the ♪ synth picker's seam; the \
                     picker window itself is id synths:{}); instruments \
                     bind outside chain.* (chain rows are FX)",
                    t + 1,
                    t
                )));
            }
            app.synth_win = Some(t);
            let echo = format!("synth editor opened for {}", app.trk_phrase(t));
            commit(app, echo);
        }
        DynKind::Synths(t) => {
            app.synth_pick = Some(t);
            let echo = format!("synth browser opened for {}", app.trk_phrase(t));
            commit(app, echo);
        }
        DynKind::Roll => {
            let asset = match args.get("asset") {
                None | Some(Value::Null) => None,
                Some(v) => {
                    let a = v.as_u64().ok_or_else(|| {
                        ToolError::invalid("asset must be an integer asset id (assets.list)")
                    })? as usize;
                    if app.assets.get(a).is_none() {
                        return Err(ToolError::not_found(format!("no asset {a} — see assets.list")));
                    }
                    Some(a as u32)
                }
            };
            app.roll_open_or_retarget(asset);
            // (the GUI seam set its own status echo)
            app.side_dirty = true;
            app.save_config();
        }
        DynKind::Auto => {
            let asset = match args.get("asset") {
                None | Some(Value::Null) => None,
                Some(v) => {
                    let a = v.as_u64().ok_or_else(|| {
                        ToolError::invalid("asset must be an integer asset id (assets.list)")
                    })? as usize;
                    match app.assets.get(a) {
                        None => {
                            return Err(ToolError::not_found(format!("no asset {a} — see assets.list")))
                        }
                        Some(x) if x.automation.is_none() => {
                            return Err(ToolError::invalid(format!(
                                "asset {a} is not an automation asset"
                            )))
                        }
                        Some(_) => Some(a),
                    }
                }
            };
            app.open_auto_editor(asset);
            // (the GUI seam set its own status echo — v285 made the Auto
            // seam keep the Roll seam's contract)
            app.side_dirty = true;
            app.save_config();
        }
        DynKind::Fx(t, r) => {
            let is_script = matches!(
                app.fx_rows.get(t).and_then(|rows| rows.get(r)),
                Some(ChainRow::Script { .. })
            );
            let live = app.fx_live.get(t).and_then(|rows| rows.get(r)).is_some_and(|x| x.is_some());
            if !is_script || !live {
                return Err(ToolError::not_found(format!(
                    "no live script FX at track {} row {} — fx rows are loaded by the chain tools",
                    t + 1,
                    r + 1
                )));
            }
            app.open_fx_editor(t, r);
            let echo = format!("FX editor opened — {} row {}", app.trk_phrase(t), r + 1);
            commit(app, echo);
        }
        DynKind::Vst(t) => return open_editor_guard(app, id, DynKind::Vst(t)),
        DynKind::VstFx(t, r) => return open_editor_guard(app, id, DynKind::VstFx(t, r)),
    }
    let echo = match win_slot(app, id) {
        Some(idx) => entry(app, idx),
        None => json!({
            "id": id,
            "open": true,
            "registered": false,
            "note": "geometry lands after the next drawn frame — windows.list again",
        }),
    };
    Ok(json!({"window": echo, "status": app.status}))
}

/// windows.open never SPAWNS a plugin editor (opening is the crash-guarded
/// GUI action — MCP-05 territory); an already-live editor id just echoes
/// its state (idempotent discovery), anything else is the documented
/// boundary refusal.
fn open_editor_guard(app: &App, id: &str, kind: DynKind) -> ToolResult {
    if let Some(idx) = win_slot(app, id) {
        if win_visible(app, idx) {
            return Ok(json!({"window": entry(app, idx), "status": app.status}));
        }
    }
    let e = match kind {
        DynKind::Vst(t) => app.vst_editors.get(&t).map(|w| editor_entry(format!("vst:{t}"), w)),
        DynKind::VstFx(t, r) => app
            .fx_vst_editors
            .get(&(t, r))
            .map(|w| editor_entry(format!("vstfx:{t}:{r}"), w)),
        _ => None,
    };
    if let Some(mut e) = e {
        if e["open"].as_bool() == Some(true) {
            e["note"] = json!("editor already open; windows.open never spawns editors");
            return Ok(json!({"editor": e, "status": app.status}));
        }
    }
    Err(ToolError::wrong_kind(format!(
        "windows.open does not spawn native plugin editor windows (id \"{id}\") — \
         opening is the crash-guarded GUI action; live editors appear in \
         windows.editors and windows.close retires them"
    )))
}

/// Target carried by an extended params id (`None` for the bare key).
fn params_target(id: &str) -> Option<GuiTarget> {
    let rest = id.strip_prefix("params:")?;
    let mut it = rest.splitn(2, ':');
    match (it.next()?, it.next()) {
        ("synth", Some(t)) => Some(GuiTarget::Synth(t.parse().ok()?)),
        ("chain", Some(tr)) => {
            let mut p = tr.splitn(2, ':');
            let (t, r) = (p.next()?.parse().ok()?, p.next()?.parse().ok()?);
            Some(GuiTarget::Chain(t, r))
        }
        _ => None,
    }
}

const CLOSE_DESC: &str = "Close a window by id (roster ids AND native plugin \
                          editor ids vst:<track> / vstfx:<track>:<row>, which \
                          close through the same in-place protocol the editor's \
                          X button uses — state chunks are harvested). Closes \
                          are idempotent for the agent: closing a closed window \
                          is a structured not_found, never a side effect. Ack \
                          echoes the closed window's state.";
fn close(app: &mut App, args: &Value) -> ToolResult {
    let id = need_id(args)?;
    if let Some(p) = PrimKind::from_key(id) {
        if !win_visible(app, p.idx()) {
            return Err(ToolError::not_found(format!("window \"{id}\" is not open")));
        }
        set_visible(app, p.idx(), false);
        commit(app, format!("window \"{id}\" closed"));
        return Ok(json!({"window": entry(app, p.idx()), "status": app.status}));
    }
    let Some(kind) = DynKind::from_key(id) else {
        return Err(ToolError::not_found(format!(
            "unknown window id \"{id}\" — live ids: {}",
            win_id_hints(app)
        )));
    };
    // Host-side editors without roster chrome (the Linux reality): close
    // through the SHARED toggle-close seam so the reaper protocol is exact.
    match kind {
        DynKind::Vst(t)
            if !app.dyn_wins.iter().any(|w| w.kind == DynKind::Vst(t)) =>
        {
            if let Some(ident) = app.close_live_synth_editor(t) {
                return Ok(json!({
                    "editor": {"id": format!("vst:{t}"), "kind": "editor", "title": ident, "open": false},
                    "status": app.status,
                }));
            }
            return Err(ToolError::not_found(format!("no live plugin editor at vst:{t}")));
        }
        DynKind::VstFx(t, r)
            if !app.dyn_wins.iter().any(|w| w.kind == DynKind::VstFx(t, r)) =>
        {
            if let Some(ident) = app.close_live_fx_vst_editor(t, r) {
                return Ok(json!({
                    "editor": {"id": format!("vstfx:{t}:{r}"), "kind": "editor", "title": ident, "open": false},
                    "status": app.status,
                }));
            }
            return Err(ToolError::not_found(format!(
                "no live plugin editor at vstfx:{t}:{r}"
            )));
        }
        _ => {}
    }
    let Some(idx) = win_slot(app, id) else {
        return Err(ToolError::not_found(format!(
            "window \"{id}\" never opened this session (windows.open first)"
        )));
    };
    if !win_visible(app, idx) {
        return Err(ToolError::not_found(format!("window \"{id}\" is not open")));
    }
    dyn_set(app, kind, false);
    commit(app, format!("window \"{}\" closed", win_title(app, idx)));
    Ok(json!({"window": entry(app, idx), "status": app.status}))
}

const MOVE_DESC: &str = "Move a FLOATING window's top-left (viewport \
                         coordinates, screen points). The position is clamped \
                         so the title band stays reachable. Docked windows \
                         refuse (wrong_kind) — docked geometry belongs to the \
                         dock; call windows.undock first. Native editor \
                         windows (windows.editors) refuse: they are \
                         WM-managed top-levels (v1 boundary). Ack echoes the \
                         post-change rect.";
fn wmove(app: &mut App, args: &Value) -> ToolResult {
    let id = need_id(args)?;
    if editor_kind(id).is_some() {
        return Err(ToolError::wrong_kind(
            "native plugin editor windows are WM-managed top-levels — \
             windows.move does not apply (v1 boundary; windows.close works)",
        ));
    }
    let idx = resolve(app, id)?;
    // Argument parsing BEFORE state checks: a missing coordinate is a
    // parameter bug regardless of where the window sits.
    let x = need_num(args, "x")?;
    let y = need_num(args, "y")?;
    if is_docked(app, idx) {
        return Err(ToolError::wrong_kind(format!(
            "window \"{id}\" is docked — docked geometry is owned by the dock; \
             windows.undock first"
        )));
    }
    let r = win_rect(app, idx);
    let f = float_footprint(app, idx);
    let (w, h) = if r[2] > 8.0 { (r[2], r[3]) } else { (f[2], f[3]) };
    let [mut nx, mut ny] = clamp_pos(app, idx, x, y);
    // v305 (card t_34178526): owner floats are egui-constrained into the
    // viewport (the primary draw_float is NOT — it keeps the loose MIN_VIS
    // reachability clamp). Stage the position egui will ACCEPT so the ack
    // IS the landing: a viewport-wide window at x=16 would be pulled to
    // x=0 by the constrain on the very next frame (list ≠ ack).
    if idx >= 4 {
        let vp = app.vp_rect;
        nx = nx.clamp(vp[0], (vp[0] + vp[2] - w).max(vp[0]));
        ny = ny.clamp(vp[1], (vp[1] + vp[3] - h).max(vp[1]));
    }
    set_float_rect(app, idx, [nx, ny, w, h]);
    // v305 (card t_34178526): the store write alone never reaches the
    // screen — egui ignores default_* once the Area/Resize state exists.
    // Stage the forced rect so the next floating frame LANDS on it.
    app.request_float_rect(idx, [nx, ny, w, h]);
    commit(
        app,
        format!("window \"{id}\" moved to ({}, {})", nx.round(), ny.round()),
    );
    Ok(json!({"window": entry(app, idx), "status": app.status}))
}

const RESIZE_DESC: &str = "Resize a FLOATING window (w, h in screen points; \
                           clamped to >=120x80 and <= the viewport). Docked \
                           windows refuse (wrong_kind — dock thickness is \
                           drag-only; undock first). Native editor windows \
                           refuse (WM-managed; v1 boundary). Ack echoes the \
                           post-change rect.";
fn wresize(app: &mut App, args: &Value) -> ToolResult {
    let id = need_id(args)?;
    if editor_kind(id).is_some() {
        return Err(ToolError::wrong_kind(
            "native plugin editor windows are WM-managed top-levels — \
             windows.resize does not apply (v1 boundary; windows.close works)",
        ));
    }
    let idx = resolve(app, id)?;
    // Argument parsing BEFORE state checks (see windows.move).
    // v305 (card t_34178526): clamp to the floor the BUILDER enforces
    // (win_min_size — the one home the float chrome reads), not just the
    // tool floor: an acked rect below the builder's own min would be
    // popped back up on the next frame (list ≠ ack). clamp() panics when
    // lo > hi — a viewport narrower than the floor caps at the floor.
    let [mw, mh] = win_min_size(app, idx);
    let (lo_w, lo_h) = (mw.max(MIN_W), mh.max(MIN_H));
    let (hi_w, hi_h) = (app.vp_rect[2].max(lo_w), app.vp_rect[3].max(lo_h));
    let w = need_num(args, "w")?.clamp(lo_w, hi_w);
    let h = need_num(args, "h")?.clamp(lo_h, hi_h);
    if is_docked(app, idx) {
        return Err(ToolError::wrong_kind(format!(
            "window \"{id}\" is docked — docked thickness is set by dock drags; \
             windows.undock first"
        )));
    }
    let r = win_rect(app, idx);
    let f = float_footprint(app, idx);
    let (mut x, mut y) = if r[2] > 8.0 { (r[0], r[1]) } else { (f[0], f[1]) };
    // v305: same owner-window constrain rule as windows.move — a resize
    // that makes the window viewport-wide must also pull the kept position
    // inside, or the next frame's constrain would drift it (list ≠ ack).
    if idx >= 4 {
        let vp = app.vp_rect;
        x = x.clamp(vp[0], (vp[0] + vp[2] - w).max(vp[0]));
        y = y.clamp(vp[1], (vp[1] + vp[3] - h).max(vp[1]));
    }
    set_float_rect(app, idx, [x, y, w, h]);
    // v305: stage the forced rect — see windows.move.
    app.request_float_rect(idx, [x, y, w, h]);
    commit(
        app,
        format!("window \"{id}\" resized to {}x{}", w.round(), h.round()),
    );
    Ok(json!({"window": entry(app, idx), "status": app.status}))
}

fn edge_of(v: &Value) -> Option<i16> {
    if let Some(n) = v.as_i64() {
        return (0..=3).contains(&n).then_some(n as i16);
    }
    Some(match v.as_str()?.to_ascii_lowercase().as_str() {
        "left" => 0,
        "right" => 1,
        "bottom" => 2,
        "top" => 3,
        _ => return None,
    })
}

const DOCK_DESC: &str = "Dock a window onto an edge (edge: left|right|bottom|\
                         top or 0..3; rank: insertion slot along the edge, \
                         0-based, default = tail; both echoed post-change). \
         Ranks re-pack deterministically among the edge's tab groups, exactly \
         like a mouse drop. Already-docked ids re-rank/re-edge. Native editor \
         windows refuse (WM-managed; v1 boundary).";
fn wdock(app: &mut App, args: &Value) -> ToolResult {
    let id = need_id(args)?;
    if editor_kind(id).is_some() {
        return Err(ToolError::wrong_kind(
            "native plugin editor windows are WM-managed top-levels — \
             windows.dock does not apply (v1 boundary; windows.close works)",
        ));
    }
    let idx = resolve(app, id)?;
    let edge = args
        .get("edge")
        .and_then(edge_of)
        .ok_or_else(|| ToolError::out_of_range("edge must be left|right|bottom|top (or 0..3)"))?;
    let rank = match args.get("rank") {
        None | Some(Value::Null) => i16::MAX,
        Some(v) => {
            let r = v.as_i64().ok_or_else(|| ToolError::invalid("rank must be an integer >= 0"))?;
            if r < 0 {
                return Err(ToolError::out_of_range("rank must be >= 0"));
            }
            r.min(i16::MAX as i64) as i16
        }
    };
    // Rank-addressed dock: the EXACT writes `dock_at` lands on drop
    // (groups preserved, edge re-packed to contiguous ranks, collapse +
    // stale dock-rect reset, along-axis fresh on float→dock) — but
    // addressed by RANK instead of a drop point, because pre-first-draw
    // frames have no live centers and the mouse's center math would
    // collapse every rank to 0 there. Same terminal state, deterministic.
    dock_pack(app, idx, edge, rank as usize);
    commit(
        app,
        format!(
            "window \"{id}\" docked {} rank {}",
            EDGE_NAMES[edge as usize],
            dock_order(app, idx)
        ),
    );
    Ok(json!({"window": entry(app, idx), "status": app.status}))
}

/// The `dock_at` terminal writes with a direct insertion rank.
fn dock_pack(app: &mut App, idx: usize, edge: i16, want: usize) {
    let was_free = !is_docked(app, idx);
    let n = win_count(app);
    let mut mem: Vec<usize> = (0..n)
        .filter(|i| *i != idx && is_docked(app, *i) && dock_edge(app, *i) == edge)
        .collect();
    mem.sort_by_key(|i| (dock_order(app, *i), *i));
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for i in mem {
        let o = dock_order(app, i);
        match groups.last_mut() {
            Some(v) if dock_order(app, v[0]) == o => v.push(i),
            _ => groups.push(vec![i]),
        }
    }
    let rank = want.min(groups.len());
    groups.insert(rank, vec![idx]);
    for (r, g) in groups.iter().enumerate() {
        for &i in g {
            if i < 4 {
                app.side_wins.dock[i] = [1, edge, r as i16];
            } else {
                app.dyn_wins[i - 4].dock = [1, edge, r as i16];
            }
        }
    }
    app.dock_collapsed[idx] = false;
    app.dock_rects[idx] = [0.0; 4];
    if was_free {
        reset_dock_along(app, idx, edge);
    }
    app.side_dirty = true;
}

const UNDOCK_DESC: &str = "Float a docked window (optional {x,y} top-left, \
                           clamped so the title band stays reachable; default \
                           = its dock rect, else the stock footprint). \
                           Already-floating ids echo unchanged (idempotent). \
                           Native editor windows refuse (WM-managed; v1 \
                           boundary). Ack echoes the post-change rect.";
fn wundock(app: &mut App, args: &Value) -> ToolResult {
    let id = need_id(args)?;
    if editor_kind(id).is_some() {
        return Err(ToolError::wrong_kind(
            "native plugin editor windows are WM-managed top-levels — \
             windows.undock does not apply (v1 boundary; windows.close works)",
        ));
    }
    let idx = resolve(app, id)?;
    if !is_docked(app, idx) {
        return Ok(json!({"window": entry(app, idx), "status": app.status}));
    }
    let at = match (num(args, "x"), num(args, "y")) {
        (Some(x), Some(y)) => clamp_pos(app, idx, x, y),
        _ => {
            let r = app.dock_rects.get(idx).copied().unwrap_or([0.0; 4]);
            if r[2] > 8.0 {
                [r[0], r[1]]
            } else {
                let f = float_footprint(app, idx);
                [f[0], f[1]]
            }
        }
    };
    undock_to(app, idx, at);
    app.dock_just_floated = Some(idx); // the mouse hand-off, unchanged
    commit(app, format!("window \"{id}\" floated"));
    Ok(json!({"window": entry(app, idx), "status": app.status}))
}

const LAYOUT_SAVE_DESC: &str = "Capture the ENTIRE arrangement (every float \
                                rect, dock edge/rank, tab group and open flag) \
                                into a named layout template, persisted with the \
                                config. Re-capturing a name replaces it. The \
                                stock arrangement auto-persists across restarts \
                                on its own; templates are for variants. Named \
                                layouts also appear in the Windows menu.";
fn layout_save(app: &mut App, args: &Value) -> ToolResult {
    let name = args
        .get("name")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ToolError::invalid("layout save needs a non-empty string \"name\""))?;
    capture_win_layout(app, name.to_string());
    let names: Vec<&str> = app.win_layouts.iter().map(|l| l.name.as_str()).collect();
    Ok(json!({"layout": name, "layouts": names, "status": app.status}))
}

const LAYOUT_RESTORE_DESC: &str = "Apply a saved layout template by name — \
                                   the same machinery the Windows menu uses: \
                                   all rects, dock slots, tab groups and \
                                   visibility (windows that need a live target, \
                                   e.g. params, keep their geometry but reopen \
                                   through their own tool). Unknown names list \
                                   the saved layouts. Ack echoes the roster.";
fn layout_restore(app: &mut App, args: &Value) -> ToolResult {
    let name = args
        .get("name")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ToolError::invalid("layout restore needs a non-empty string \"name\""))?;
    if !app.win_layouts.iter().any(|l| l.name == name) {
        let names: Vec<&str> = app.win_layouts.iter().map(|l| l.name.as_str()).collect();
        return Err(ToolError::not_found(format!(
            "no layout \"{name}\" — saved layouts: [{}]",
            names.join(", ")
        )));
    }
    apply_win_layout(app, name);
    Ok(json!({
        "layout": name,
        "windows": list_entries(app),
        "editors": [],
        "status": app.status,
    }))
}

// ── v111 quick-tier pins ─────────────────────────────────────────────────
//
// Contract (docs/MCP-DESIGN.md D6): every pin drives `rpc::dispatch` — the
// real dispatcher the frame loop drains — never the tool fns, so gate order,
// taxonomy, the read-only latch and observed-then-ack are exercised exactly
// as production reaches them. `tick` = one drawn frame (registers windows,
// measures dock rects) so geometry asserts read the same values the mouse
// user sees.

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::testkit::{self, call as resp, is_error, structured as sc};

    thread_local! {
        static TICK_T: std::cell::Cell<f64> = const { std::cell::Cell::new(1.0) };
    }

    /// One headless frame at the standard 1440×853 viewport (mirrors the
    /// ui::tests `frame` harness; no input events — registry and geometry
    /// only).
    pub(crate) fn tick(app: &mut App, ctx: &egui::Context) {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1440.0, 853.0),
            )),
            time: Some(TICK_T.with(|c| {
                let t = c.get();
                c.set(t + 1.0 / 30.0);
                t
            })),
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
        let prims = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
        drop(prims);
        out.textures_delta.clear();
    }

    fn wins(app: &mut App) -> Vec<Value> {
        sc(app, "windows.list", json!({}))["windows"]
            .as_array()
            .cloned()
            .unwrap()
    }

    fn find<'a>(list: &'a [Value], id: &str) -> &'a Value {
        list.iter()
            .find(|w| w["id"] == id)
            .unwrap_or_else(|| panic!("no window {id} in {list:?}"))
    }

    fn err(app: &mut App, name: &str, args: Value) -> (String, String) {
        let v = is_error(app, name, args);
        (
            v["error"].as_str().unwrap_or("").to_string(),
            v["message"].as_str().unwrap_or("").to_string(),
        )
    }

    // ── R1/R2: registry + ids ─────────────────────────────────────────────

    #[test]
    fn v111_mcp_windows_list_registry() {
        let mut app = headless_app("v111reg");
        let ctx = egui::Context::default();
        // Stock roster: the four primaries, stable keys, stock dock slots
        // (default_dock = rack left/0, binds bottom/1, monitor bottom/0,
        // mixer right/0) — no dynamic window has registered yet.
        let l = wins(&mut app);
        let ids: Vec<&str> = l.iter().map(|w| w["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["rack", "binds", "monitor", "mixer"], "primary ids are PrimKind keys");
        for w in &l {
            for k in ["id", "kind", "title", "open", "docked", "edge", "edge_name", "rank", "rect", "float_rect"] {
                assert!(
                    !w[k].is_null() || k == "rect" || k == "float_rect",
                    "{}: field {k} missing",
                    w["id"]
                );
            }
            assert_eq!(w["kind"], "primary");
        }
        assert_eq!(find(&l, "rack")["title"], "ASSET RACK");
        assert_eq!(find(&l, "rack")["edge"], 0);
        assert_eq!(find(&l, "rack")["rank"], 0);
        assert_eq!(find(&l, "binds")["edge"], 2);
        assert_eq!(find(&l, "binds")["rank"], 1);
        assert_eq!(find(&l, "mixer")["edge"], 1);
        // open flags mirror the app's own visibility getters (one truth).
        for w in &l {
            let id = w["id"].as_str().unwrap();
            assert_eq!(w["open"].as_bool(), Some(win_visible(&app, win_slot(&app, id).unwrap())));
        }
        // A dynamic kind joins the roster once open + drawn.
        let ack = sc(&mut app, "windows.open", json!({"id": "drums"}));
        assert_eq!(ack["window"]["id"], "drums");
        assert_eq!(ack["window"]["open"], true);
        tick(&mut app, &ctx);
        let l = wins(&mut app);
        let d = find(&l, "drums");
        assert_eq!(d["kind"], "dynamic");
        assert_eq!(d["open"], true);
        assert!(d["rect"].is_array(), "drawn float carries measured geometry: {d}");
        assert_eq!(d["docked"], false, "fresh dyn windows float (dyn default [0,1,0])");
    }

    // ── R3: params key extension, BOTH directions ─────────────────────────

    #[test]
    fn v111_mcp_windows_params_key_both_ways() {
        let mut app = headless_app("v111pk");
        // Config back-compat: the unit kind still parses from its bare key.
        assert_eq!(DynKind::from_key("params"), Some(DynKind::Params));
        assert_eq!(DynKind::from_key("params:chain:2:1"), Some(DynKind::Params));
        assert_eq!(DynKind::from_key("params:synth:9"), Some(DynKind::Params));
        // Registry direction: a live params window REPORTS its extended id…
        app.params_win = Some(GuiTarget::Chain(2, 1));
        let idx = app.dyn_reg(DynKind::Params, "Test — parameters".into());
        assert_eq!(win_id(&app, idx), "params:chain:2:1");
        // …and that id RESOLVES back to the same slot; so does the bare key.
        assert_eq!(win_slot(&app, "params:chain:2:1"), Some(idx));
        assert_eq!(win_slot(&app, "params"), Some(idx));
        app.params_win = Some(GuiTarget::Synth(1));
        assert_eq!(win_id(&app, idx), "params:synth:1");
        // Tool level: the close resolves through the bare key…
        let ack = sc(&mut app, "windows.close", json!({"id": "params"}));
        assert_eq!(ack["window"]["id"], "params");
        assert_eq!(app.params_win, None, "closed through bare id");
        // …and through the extended id.
        app.params_win = Some(GuiTarget::Synth(0));
        let ack = sc(&mut app, "windows.close", json!({"id": "params:synth:0"}));
        assert_eq!(ack["window"]["open"], false);
        assert_eq!(app.params_win, None, "closed through extended id");
        // An open with a target that has no live plugin is honest failure.
        let (kind, msg) = err(&mut app, "windows.open", json!({"id": "params:chain:0:0"}));
        assert_eq!(kind, "not_found", "{msg}");
    }

    // ── R2 + errors: bad ids, bad edges ───────────────────────────────────

    #[test]
    fn v111_mcp_windows_bad_id_and_edge() {
        let mut app = headless_app("v111bad");
        let (kind, msg) = err(&mut app, "windows.move", json!({"id": "nope", "x": 10.0, "y": 10.0}));
        assert_eq!(kind, "not_found");
        assert!(msg.contains("rack") && msg.contains("mixer"), "refusal lists live ids: {msg}");
        let (kind, _) = err(&mut app, "windows.dock", json!({"id": "rack", "edge": "sideways"}));
        assert_eq!(kind, "out_of_range");
        let (kind, _) = err(&mut app, "windows.dock", json!({"id": "rack", "edge": 7}));
        assert_eq!(kind, "out_of_range");
        let (kind, _) = err(&mut app, "windows.move", json!({"id": "rack", "x": 10.0}));
        assert_eq!(kind, "invalid_params");
    }

    // ── R4: open/close round-trip ─────────────────────────────────────────

    #[test]
    fn v111_mcp_windows_open_close_roundtrip() {
        let mut app = headless_app("v111oc");
        let ctx = egui::Context::default();
        for (id, check) in [("drums", "show_drums"), ("master", "show_master")] {
            let ack = sc(&mut app, "windows.open", json!({"id": id}));
            assert_eq!(ack["window"]["open"], true, "{id} open-ack");
            tick(&mut app, &ctx);
            let l = wins(&mut app);
            assert_eq!(find(&l, id)["open"], true, "{id} observed open");
            let _ = check;
        }
        assert!(app.show_drums && app.show_master);
        // close round-trip + idempotence refusal
        let ack = sc(&mut app, "windows.close", json!({"id": "drums"}));
        assert_eq!(ack["window"]["open"], false, "ack echoes the CLOSED state");
        assert!(!app.show_drums);
        let (kind, msg) = err(&mut app, "windows.close", json!({"id": "drums"}));
        assert_eq!(kind, "not_found", "second close is a clean refusal: {msg}");
        // track-indexed kinds validate bounds BEFORE touching state
        let ack = sc(&mut app, "windows.open", json!({"id": "chain:0"}));
        assert_eq!(ack["window"]["open"], true);
        assert_eq!(app.fx_window, Some(0));
        let (kind, msg) = err(&mut app, "windows.open", json!({"id": "chain:99"}));
        assert_eq!(kind, "out_of_range", "{msg}");
        // echo carries the status echo (v72: every MCP write is visible)
        assert!(app.status.contains("chain"), "status echo: {}", app.status);
    }

    // ── R5: move + viewport clamping ──────────────────────────────────────

    #[test]
    fn v111_mcp_windows_move_clamps() {
        let mut app = headless_app("v111mv");
        let _ctx = egui::Context::default();
        sc(&mut app, "windows.undock", json!({"id": "rack"}));
        // Far corner: clamped so >=60 px of the title band stay in-view —
        // the top-left may reach viewport edge minus the margin (the
        // window body may hang off; the header stays grabbable).
        let ack = sc(&mut app, "windows.move", json!({"id": "rack", "x": 99999.0, "y": 99999.0}));
        let r = ack["window"]["rect"].as_array().unwrap().clone();
        assert_eq!((r[0].as_f64().unwrap(), r[1].as_f64().unwrap()), (1440.0 - 60.0, 853.0 - 60.0));
        // Far top-left: title band cannot leave the top-left either.
        let ack = sc(&mut app, "windows.move", json!({"id": "rack", "x": -99999.0, "y": -99999.0}));
        let r = ack["window"]["rect"].as_array().unwrap().clone();
        assert_eq!((r[0].as_f64().unwrap(), r[1].as_f64().unwrap()), (60.0 - 340.0, 60.0));
        // A normal move lands exactly.
        let ack = sc(&mut app, "windows.move", json!({"id": "rack", "x": 300.0, "y": 200.0}));
        let r = ack["window"]["rect"].as_array().unwrap().clone();
        assert_eq!((r[0].as_f64(), r[1].as_f64()), (Some(300.0), Some(200.0)));
        assert!(app.status.contains("moved"));
    }

    #[test]
    fn v111_mcp_windows_docked_move_resize_refused() {
        let mut app = headless_app("v111dm");
        // rack/mixer are docked per the stock layout.
        let (kind, msg) = err(&mut app, "windows.move", json!({"id": "rack", "x": 10.0, "y": 10.0}));
        assert_eq!(kind, "wrong_kind");
        assert!(msg.contains("undock"), "refusal names the way out: {msg}");
        let (kind, _) = err(&mut app, "windows.resize", json!({"id": "mixer", "w": 300.0, "h": 300.0}));
        assert_eq!(kind, "wrong_kind");
        // undock -> resize -> re-dock: the full mouse-free path works.
        let ack = sc(&mut app, "windows.undock", json!({"id": "mixer"}));
        assert_eq!(ack["window"]["docked"], false);
        let ack = sc(&mut app, "windows.resize", json!({"id": "mixer", "w": 10.0, "h": 10.0}));
        let r = ack["window"]["rect"].as_array().unwrap().clone();
        assert_eq!((r[2].as_f64().unwrap(), r[3].as_f64().unwrap()), (120.0, 80.0), "min clamp");
        let ack = sc(&mut app, "windows.resize", json!({"id": "mixer", "w": 99999.0, "h": 99999.0}));
        let r = ack["window"]["rect"].as_array().unwrap().clone();
        assert_eq!((r[2].as_f64().unwrap(), r[3].as_f64().unwrap()), (1440.0, 853.0), "viewport clamp");
        let ack = sc(&mut app, "windows.dock", json!({"id": "mixer", "edge": "left", "rank": 0}));
        assert_eq!(ack["window"]["docked"], true);
        assert_eq!(ack["window"]["edge"], 0);
        assert_eq!(ack["window"]["rank"], 0);
    }

    // ── R7/R8: dock ranks + undock round-trip ─────────────────────────────

    #[test]
    fn v111_mcp_windows_dock_rank() {
        let mut app = headless_app("v111rk");
        // Stock: rack left/0. Pull monitor onto left rank 0 — rack shifts.
        let ack = sc(&mut app, "windows.dock", json!({"id": "monitor", "edge": "left", "rank": 0}));
        assert_eq!(ack["window"]["rank"], 0);
        let l = wins(&mut app);
        assert_eq!(find(&l, "rack")["rank"], 1, "existing occupant re-packed after the insert");
        assert_eq!(find(&l, "rack")["edge"], 0);
        // Tail insert (no rank) goes after every group; ranks stay contiguous.
        let ack = sc(&mut app, "windows.dock", json!({"id": "mixer", "edge": "left"}));
        assert_eq!(ack["window"]["rank"], 2);
        // Over-large rank clamps to the tail deterministically.
        let ack = sc(&mut app, "windows.dock", json!({"id": "binds", "edge": 0, "rank": 999}));
        assert_eq!(ack["window"]["rank"], 3);
        let ranks: Vec<i64> = wins(&mut app)
            .iter()
            .filter(|w| w["edge"] == 0)
            .map(|w| w["rank"].as_i64().unwrap())
            .collect();
        assert_eq!(ranks.len(), 4);
        let mut sorted = ranks.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, vec![0, 1, 2, 3], "edge ranks are contiguous 0..n");
    }

    #[test]
    fn v111_mcp_windows_undock_roundtrip() {
        let mut app = headless_app("v111ud");
        let ack = sc(&mut app, "windows.undock", json!({"id": "rack"}));
        assert_eq!(ack["window"]["docked"], false);
        let rect0 = ack["window"]["rect"].clone();
        assert!(rect0.is_array(), "float carries geometry: {ack}");
        // Idempotence: already-floating echoes unchanged, no error.
        let ack2 = sc(&mut app, "windows.undock", json!({"id": "rack"}));
        assert_eq!(ack2["window"]["docked"], false);
        assert_eq!(ack2["window"]["rect"], rect0);
        // Optional position lands (and clamps).
        let ack = sc(&mut app, "windows.dock", json!({"id": "rack", "edge": "right"}));
        assert_eq!(ack["window"]["docked"], true);
        let ack = sc(&mut app, "windows.undock", json!({"id": "rack", "x": 500.0, "y": 120.0}));
        let r = ack["window"]["rect"].as_array().unwrap().clone();
        assert_eq!((r[0].as_f64(), r[1].as_f64()), (Some(500.0), Some(120.0)));
        assert!(app.status.contains("floated"));
    }

    // ── R9: layout save/restore + restart reproduction ────────────────────

    #[test]
    fn v111_mcp_windows_layout_save_restore() {
        let mut app = headless_app("v111lay");
        let ctx = egui::Context::default();
        // A non-trivial arrangement: drums floated at an exact spot/size,
        // rack docked bottom/0, mixer floated.
        sc(&mut app, "windows.open", json!({"id": "drums"}));
        tick(&mut app, &ctx);
        sc(&mut app, "windows.move", json!({"id": "drums", "x": 100.0, "y": 90.0}));
        sc(&mut app, "windows.resize", json!({"id": "drums", "w": 200.0, "h": 150.0}));
        sc(&mut app, "windows.dock", json!({"id": "rack", "edge": "bottom", "rank": 0}));
        sc(&mut app, "windows.undock", json!({"id": "mixer"}));
        let saved = sc(&mut app, "windows.layout.save", json!({"name": "odd"}));
        assert_eq!(saved["layout"], "odd");
        assert_eq!(saved["layouts"].as_array().unwrap().len(), 1);
        // Wreck it: rack back left, mixer docked, drums moved.
        sc(&mut app, "windows.dock", json!({"id": "rack", "edge": "left"}));
        sc(&mut app, "windows.dock", json!({"id": "mixer", "edge": "right"}));
        sc(&mut app, "windows.move", json!({"id": "drums", "x": 600.0, "y": 400.0}));
        // Restore: the arrangement comes back EXACTLY as observed.
        let rest = sc(&mut app, "windows.layout.restore", json!({"name": "odd"}));
        let l = rest["windows"].as_array().unwrap().clone();
        assert_eq!(find(&l, "rack")["edge"], 2);
        assert_eq!(find(&l, "rack")["rank"], 0);
        assert_eq!(find(&l, "rack")["docked"], true);
        assert_eq!(find(&l, "mixer")["docked"], false);
        assert_eq!(find(&l, "drums")["float_rect"], json!([100.0, 90.0, 200.0, 150.0]));
        // Unknown name self-documents the saved set.
        let (kind, msg) = err(&mut app, "windows.layout.restore", json!({"name": "ghost"}));
        assert_eq!(kind, "not_found");
        assert!(msg.contains("odd"), "{msg}");
    }

    #[test]
    fn v111_mcp_windows_layout_restart() {
        let mut app = headless_app("v111rs");
        let ctx = egui::Context::default();
        sc(&mut app, "windows.open", json!({"id": "drums"}));
        tick(&mut app, &ctx);
        sc(&mut app, "windows.move", json!({"id": "drums", "x": 140.0, "y": 80.0}));
        sc(&mut app, "windows.resize", json!({"id": "drums", "w": 260.0, "h": 180.0}));
        sc(&mut app, "windows.dock", json!({"id": "monitor", "edge": "left", "rank": 0}));
        sc(&mut app, "windows.layout.save", json!({"name": "rest"}));
        drop(app);
        // Simulated restart: same config dir, a brand-new App.
        let mut app2 = App::new(crate::audio::Backend::start());
        assert!(
            app2.win_layouts.iter().any(|l| l.name == "rest"),
            "named template survives restart: {:?}",
            app2.win_layouts.iter().map(|l| &l.name).collect::<Vec<_>>()
        );
        let rest = sc(&mut app2, "windows.layout.restore", json!({"name": "rest"}));
        let l = rest["windows"].as_array().unwrap().clone();
        assert_eq!(find(&l, "monitor")["edge"], 0, "dock edge reproduced");
        assert_eq!(find(&l, "monitor")["rank"], 0, "dock rank reproduced");
        assert!(app2.show_drums, "open flags reproduced");
        let ctx2 = egui::Context::default();
        tick(&mut app2, &ctx2);
        let l = wins(&mut app2);
        assert_eq!(
            find(&l, "drums")["float_rect"],
            // v178: the drum grid was a ScrollArea, so the window's minimum
            // content height (a restored rect that under-fits) read 10 px
            // shorter than the old flat grid (170). v1093: the whole body now
            // rides the shared scroll wrapper, which replaces the content-min
            // auto-shrink - the restored 180 px rect is HELD exactly.
            json!([140.0, 80.0, 260.0, 180.0]),
            "float geometry reproduced after drawing"
        );
    }

    // ── R10: native editor boundary ───────────────────────────────────────

    #[test]
    fn v111_mcp_windows_editor_boundary() {
        let mut app = headless_app("v111ed");
        // No live editors: list carries the (empty) editors array.
        let s = sc(&mut app, "windows.list", json!({}));
        assert_eq!(s["editors"].as_array().unwrap().len(), 0);
        // Geometry tools refuse editor ids with the documented boundary…
        for tool in ["windows.move", "windows.resize", "windows.dock", "windows.undock"] {
            let args = if tool == "windows.move" {
                json!({"id": "vst:0", "x": 1.0, "y": 1.0})
            } else if tool == "windows.resize" {
                json!({"id": "vst:0", "w": 1.0, "h": 1.0})
            } else if tool == "windows.dock" {
                json!({"id": "vst:0", "edge": "left"})
            } else {
                json!({"id": "vstfx:1:2"})
            };
            let (kind, msg) = err(&mut app, tool, args);
            assert_eq!(kind, "wrong_kind", "{tool}: {msg}");
            assert!(msg.contains("WM-managed") || msg.contains("editor"), "{tool}: {msg}");
        }
        // …open refuses to SPAWN one…
        let (kind, msg) = err(&mut app, "windows.open", json!({"id": "vst:0"}));
        assert_eq!(kind, "wrong_kind", "{msg}");
        // …and close is the supported lifecycle half: a clean not_found
        // while nothing is live (the seam goes through the shared GUI
        // toggle-close protocol — the same code path as the X button).
        let (kind, msg) = err(&mut app, "windows.close", json!({"id": "vst:0"}));
        assert_eq!(kind, "not_found", "{msg}");
        let (kind, _) = err(&mut app, "windows.close", json!({"id": "vstfx:1:2"}));
        assert_eq!(kind, "not_found");
    }

    // ── R2/R4: every kind's key round-trips; opens land their app field ───

    #[test]
    fn v111_mcp_windows_registry_keys_roundtrip() {
        // The complete key vocabulary of the registry (v107 D4 ids):
        for key in [
            "params",
            "params:synth:1",
            "params:chain:2:0",
            "drums",
            "master",
            "roll",
            "auto",
            "chain:3",
            "synth:2",
            "synths:1",
            "fx:1:0",
            "vst:0",
            "vstfx:1:2",
        ] {
            assert!(DynKind::from_key(key).is_some(), "registry key {key:?} unparseable");
        }
        // Track-indexed kinds REQUIRE their index (no silent track 0).
        assert_eq!(DynKind::from_key("chain"), None);
        assert_eq!(DynKind::from_key("chain:x"), None);
        // Simultaneous windows get DISTINCT ids resolving to their own
        // slots. The sandbox's DEFAULT open windows (show_master=true per
        // Config::default) are part of the honest baseline.
        let mut app = headless_app("v111keys");
        sc(&mut app, "windows.open", json!({"id": "chain:0"}));
        // v285 retarget (mirror rule): an unbound-track synth open is now
        // a typed refusal at the seam — sc() would panic on it; expect the
        // error here and keep the roster wall below.
        let (skind, smsg) = err(&mut app, "windows.open", json!({"id": "synth:1"}));
        assert_eq!(skind, "not_found", "{smsg}");
        sc(&mut app, "windows.open", json!({"id": "drums"}));
        let ctx = egui::Context::default();
        tick(&mut app, &ctx);
        let l = wins(&mut app);
        let mut dyn_ids: Vec<&str> = l
            .iter()
            .filter(|w| w["kind"] == "dynamic")
            .map(|w| w["id"].as_str().unwrap())
            .collect();
        dyn_ids.sort_unstable();
        assert_eq!(dyn_ids, ["chain:0", "drums", "master"]);
        // The refused synth open never registers either — the v35
        // self-park guard (empty-track synth editor cannot DRAW) is the
        // SECOND wall behind the v285 seam refusal: the roster shows
        // windows that actually exist, never phantom entries.
        assert!(!dyn_ids.contains(&"synth:1"), "refused open registered anyway");
        for id in dyn_ids {
            let idx = win_slot(&app, id).unwrap_or_else(|| panic!("{id} must resolve"));
            assert_eq!(win_id(&app, idx), id, "id round-trips through win_slot");
        }
    }

    #[test]
    fn v111_mcp_windows_open_dyn_fields() {
        let mut app = headless_app("v111dyn");
        // Every dynamic kind maps 1:1 onto the field the mouse writes.
        sc(&mut app, "windows.open", json!({"id": "chain:2"}));
        assert_eq!(app.fx_window, Some(2));
        // v285 retarget (mirror rule): synth:<track> opens only for a
        // bound script synth — bind through the GUI seam first, then the
        // 1:1 field mapping holds (the unbound refusal is v285's own pin).
        app.mcp05_set_track_synth(1, "piano");
        sc(&mut app, "windows.open", json!({"id": "synth:1"}));
        assert_eq!(app.synth_win, Some(1));
        sc(&mut app, "windows.open", json!({"id": "synths:0"}));
        assert_eq!(app.synth_pick, Some(0));
        sc(&mut app, "windows.open", json!({"id": "drums"}));
        assert!(app.show_drums);
        // master is default-open (Config::default show_master=true): the
        // MCP open is an idempotent no-op that still acks.
        let ack = sc(&mut app, "windows.open", json!({"id": "master"}));
        assert_eq!(ack["window"]["open"], true, "reopen default-open window");
        assert!(app.show_master);
        // Roll and automation open through the GUI seam fns (fresh pattern
        // / fresh curve — the toolbar-button contract, not a parallel path).
        sc(&mut app, "windows.open", json!({"id": "roll"}));
        assert!(app.piano_roll.is_some(), "roll seam opened a fresh pattern");
        let ack = sc(&mut app, "windows.open", json!({"id": "auto"}));
        assert!(app.auto_edit.is_some(), "auto seam opened a fresh curve");
        assert_eq!((ack["window"]["id"].as_str(), ack["window"]["open"].as_bool()), (Some("auto"), Some(true)));
        // Bad asset references are typed, never panics.
        let (kind, msg) = err(&mut app, "windows.open", json!({"id": "auto", "asset": 99999}));
        assert_eq!(kind, "not_found", "{msg}");
        if !app.assets.is_empty() {
            let (kind, msg) = err(&mut app, "windows.open", json!({"id": "roll", "asset": 99998}));
            assert_eq!(kind, "not_found", "{msg}");
        }
    }

    // ── v285 (card t_48258de1): the window-ACK contract — an open that
    // cannot happen is a typed error, a close of a phantom is structured,
    // and every ack's status is ITS OWN (observed-then-ack, docs/MCP.md
    // § Conventions). The sweep's three violations, pinned.

    #[test]
    fn v285_mcp_windows_open_unbound_synth_is_typed_error() {
        let mut app = headless_app("v285unbound");
        // Closing a window that was never opened is refused by name, and the
        // refusal registers nothing.
        for id in ["synth:1", "chain:9"] {
            let (kind, msg) = err(&mut app, "windows.close", json!({"id": id}));
            assert_eq!(kind, "not_found", "{id}: phantom close is structured: {msg}");
            assert!(msg.contains(id), "message names the id: {msg}");
            assert!(!wins(&mut app).iter().any(|w| w["id"] == id), "roster never invented {id}");
        }
        // The sweep's exact shape: phantom opens on tracks with no binding
        // (the roster was always honest — they never register — but the
        // ack claimed open:true, so an agent following the docs believed
        // an editor was open). Refusal must be typed AND total.
        for t in [1usize, 2, 5] {
            let r = resp(&mut app, "windows.open", json!({"id": format!("synth:{t}")}));
            let res = &r["result"];
            assert_eq!(
                res["isError"],
                json!(true),
                "synth:{t} on an unbound track must be a typed error, got: {res}"
            );
            let sc = &res["structuredContent"];
            assert_eq!(sc["error"], json!("not_found"), "unbound synth is not_found: {sc}");
            let msg = res["content"][0]["text"].as_str().unwrap_or("");
            assert!(
                msg.contains('\u{266a}') && msg.contains("synth picker"),
                "message names the ♪ synth picker binding path: {msg}"
            );
            assert!(
                msg.contains("outside chain.*"),
                "message names where instruments DO bind: {msg}"
            );
            assert_eq!(app.synth_win, None, "refusal is total — no phantom field set");
        }
        // The roster stays honest (it always did — the ack was the lie).
        let l = wins(&mut app);
        assert!(!l.iter().any(|w| w["id"] == "synth:1"));
        // AC-2 sequence: after the refused phantom open, close is still
        // structured — no half-registered state can make it echo null.
        let (kind, _) = err(&mut app, "windows.close", json!({"id": "synth:1"}));
        assert_eq!(kind, "not_found");
        // The binding path the message names still opens: the browser IS
        // the picker — never gated.
        let ack = sc(&mut app, "windows.open", json!({"id": "synths:1"}));
        assert_eq!(ack["window"]["open"], true, "synths browser is not gated");
        assert_eq!(app.synth_pick, Some(1));
    }

    #[test]
    fn v285_mcp_windows_open_vst_synth_is_wrong_kind() {
        let mut app = headless_app("v285vst");
        // Sibling of the same class: a track bound to a HOSTED plugin.
        // Stem-only = the state an async VST bind leaves (the instance
        // lands via poll_vst_opens): the gate must refuse BEFORE any
        // instance exists — the GUI's own ♪ button also refuses these
        // (it routes hosted plugins to toggle_synth_gui, never synth_win;
        // the draw-path Vst guard self-parks the window). Poked directly:
        // the gate reads exactly this stem-only state.
        app.track_synth[0] = Some("vst3:/nonexistent/Synth.vst3".to_string());
        let r = resp(&mut app, "windows.open", json!({"id": "synth:0"}));
        let res = &r["result"];
        assert_eq!(
            res["isError"],
            json!(true),
            "a hosted-plugin track must not phantom-ack, got: {res}"
        );
        assert_eq!(
            res["structuredContent"]["error"],
            json!("wrong_kind"),
            "hosted plugin is wrong_kind (its own window is the surface)"
        );
        let msg = res["content"][0]["text"].as_str().unwrap_or("");
        assert!(
            msg.contains("windows.editors"),
            "message points at the editor surface: {msg}"
        );
        assert!(msg.contains("vst:0"), "message names the editor id: {msg}");
        assert_eq!(app.synth_win, None, "refusal is total");
    }

    #[test]
    fn v285_mcp_windows_open_bound_synth_roundtrip() {
        let mut app = headless_app("v285bound");
        let ctx = egui::Context::default();
        // The positive path the v285 gate must PRESERVE (wall — green
        // pre-fix by design: bound tracks never hit the refusal): a bound
        // script synth opens, acks open:true, registers on the next drawn
        // frame (observed-then-ack), and closes cleanly.
        app.mcp05_set_track_synth(1, "piano");
        assert!(
            app.track_synth_inst[1].is_some(),
            "the bind seam lands the script instance synchronously"
        );
        let ack = sc(&mut app, "windows.open", json!({"id": "synth:1"}));
        assert_eq!(ack["window"]["open"], true, "bound script synth acks open");
        assert!(
            ack["status"].as_str().unwrap_or("").contains("synth editor opened"),
            "status echo: {}",
            ack["status"]
        );
        assert_eq!(app.synth_win, Some(1));
        tick(&mut app, &ctx);
        let l = wins(&mut app);
        assert_eq!(
            find(&l, "synth:1")["open"],
            true,
            "the roster shows the real window after the frame"
        );
        let ack = sc(&mut app, "windows.close", json!({"id": "synth:1"}));
        assert_eq!(ack["window"]["open"], false, "close echoes the closed state");
        assert_eq!(app.synth_win, None);
    }

    #[test]
    fn v285_mcp_windows_close_phantom_is_structured_not_found() {
        let mut app = headless_app("v285close");
        // AC-2 WALL (green pre-fix by design, v269 precedent): the swept
        // build's close of a phantom id was live-verified ALREADY
        // structured (card comment 1691 — the filed "structuredContent
        // null" did not reproduce on the live socket; the sweep evidence
        // records no close call at all). This locks the contract so no
        // refactor can regress it to null or an Ok ack.
        let (kind, msg) = err(&mut app, "windows.close", json!({"id": "synth:1"}));
        assert_eq!(kind, "not_found", "phantom dynamic close is structured: {msg}");
        assert!(msg.contains("synth:1"), "message names the id: {msg}");
        let (kind, _) = err(&mut app, "windows.close", json!({"id": "chain:9"}));
        assert_eq!(kind, "not_found", "parseable never-opened id: same class");
        let l = wins(&mut app);
        assert!(!l.iter().any(|w| w["id"] == "synth:1"), "roster never invented it");
    }

    #[test]
    fn v285_mcp_windows_open_auto_ack_describes_automation() {
        let mut app = headless_app("v285auto");
        let ctx = egui::Context::default();
        // The sweep's exact order: open roll, close roll, open auto. The
        // Auto seam set NO status pre-v285, so the ack relayed whatever
        // the previous action left — in this order the CLOSE's echo
        // ("window ♫ Piano roll closed"; the filed transcript saw the
        // roll's OPEN status because their roll-close took another path).
        // The ack's status must describe the AUTOMATION window: the Auto
        // seam sets it like the Roll seam's GUI contract.
        sc(&mut app, "windows.open", json!({"id": "roll"}));
        tick(&mut app, &ctx); // registration pass — the roster only knows drawn windows
        let roll_status = app.status.clone();
        assert!(roll_status.contains("piano roll"), "roll seam echo: {roll_status}");
        sc(&mut app, "windows.close", json!({"id": "roll"}));
        let ack = sc(&mut app, "windows.open", json!({"id": "auto"}));
        let status = ack["status"].as_str().unwrap_or("");
        assert!(
            status.contains("automation"),
            "auto ack status describes automation, not a foreign echo: {status}"
        );
        assert!(
            !status.contains("piano roll") && !status.contains("Piano roll"),
            "no roll echo: {status}"
        );
        assert!(
            status.contains("fresh curve"),
            "fresh-curve wording mirrors the roll seam: {status}"
        );
        assert!(app.auto_edit.is_some(), "the auto seam opened a fresh curve");
        // Reopen after close: still automation wording, never the close echo.
        // (tick first: the roster only knows DRAWN windows — close of an
        // opened-but-never-drawn id is the honest "never opened" refusal.)
        tick(&mut app, &ctx);
        sc(&mut app, "windows.close", json!({"id": "auto"}));
        let ack = sc(&mut app, "windows.open", json!({"id": "auto"}));
        assert!(
            ack["status"].as_str().unwrap_or("").contains("automation"),
            "reopen echo: {}",
            ack["status"]
        );
    }

    // ── R12: the read-only latch covers this family ───────────────────────

    #[test]
    fn v111_mcp_windows_read_latch() {
        let mut app = headless_app("v111latch");
        app.mcp_read_only = true;
        let r = resp(&mut app, "windows.open", json!({"id": "drums"}));
        assert_eq!(r["error"]["code"], -32003, "writes refused: {r}");
        assert!(!app.show_drums, "refusal is total — nothing changed");
        let l = wins(&mut app);
        assert_eq!(l.len(), 4, "the read tool still works");
    }

    // ── R11: a REAL client over a REAL socket (slow tier) ─────────────────

    #[test]
    #[ignore = "slow-tier: real socket"]
    fn v111_mcp_windows_socket_e2e() {
        // The socket harness pumps the real queue until the reply, then
        // draws one frame so our following reads observe window geometry.
        let _dir = testkit::isolated_data_dir("v111sock");
        let mut app = headless_app("v111sock");
        let ctx = egui::Context::default();
        let (port, token) = testkit::start_mcp_socket(
            &mut app, &ctx, Some(std::time::Duration::from_millis(800)));

        let mut tcall = |name: &str, args: Value| -> Value {
            testkit::socket_json_with(
                &mut app, port, &token,
                &json!({"jsonrpc":"2.0","id":7,"method":"tools/call",
                        "params":{"name":name,"arguments":args}})
                    .to_string(),
                |a| tick(a, &ctx),
            )["result"]["structuredContent"].clone()
        };
        let ack = tcall("windows.open", json!({"id": "drums"}));
        assert_eq!(ack["window"]["open"], true);
        let ack = tcall("windows.list", json!({}));
        let l = ack["windows"].as_array().unwrap().clone();
        assert_eq!(find(&l, "drums")["open"], true, "observed by a later read");
        let ack = tcall("windows.undock", json!({"id": "rack"}));
        assert_eq!(ack["window"]["docked"], false);
        let ack = tcall("windows.move", json!({"id": "rack", "x": 300.0, "y": 200.0}));
        assert_eq!(
            ack["window"]["rect"].as_array().unwrap()[0].as_f64().unwrap().round(),
            300.0
        );
        let ack = tcall("windows.dock", json!({"id": "rack", "edge": "left", "rank": 0}));
        assert_eq!((ack["window"]["docked"].as_bool(), ack["window"]["edge"].as_i64()), (Some(true), Some(0)));
        let ack = tcall("windows.layout.save", json!({"name": "sock"}));
        assert_eq!(ack["layout"], "sock");
        let ack = tcall("windows.close", json!({"id": "drums"}));
        assert_eq!(ack["window"]["open"], false);

        drop(app); // McpServer::Drop closes the listener + endpoint file
        testkit::clear_data_dir();
    }

    // ── v305 (card t_34178526): MCP float geometry must actually LAND ─────
    //
    // Card symptom: `windows.resize`/`windows.move` ack the requested rect
    // while the floating window never changes. Root cause class: every
    // float builder applies the remembered rect through
    // `default_pos`/`default_size`, which egui 0.36 honours ONLY while the
    // window's Area/Resize state is empty — after the first drawn frame the
    // frame paints the old rect and the rect write-back rolls the store
    // back, so the ack (read pre-frame) and the screen disagree forever.
    // The v111 pins stayed green because they assert the ack only.
    //
    // These pins drive the REAL dispatcher + REAL frames and hold the ack
    // to what `windows.list` reports afterwards (AC1/AC2/AC3).

    /// Rect components equal within 1 px (round_ui lands on whole physical
    /// pixels; the bug class is off-by-hundreds).
    fn rect_near(a: &[Value], b: &[Value]) -> bool {
        a.len() == 4
            && b.len() == 4
            && a.iter()
                .zip(b.iter())
                .all(|(x, y)| (x.as_f64().unwrap_or(f64::NAN) - y.as_f64().unwrap_or(f64::NAN)).abs() <= 1.0)
    }

    /// AC1+AC2: after resize/move the acked rect IS the listed rect within
    /// 2 frames — for every floating dynamic kind on the card plus one
    /// primary (the draw_float path). RED pre-fix.
    #[test]
    fn v305_mcp_float_rect_ack_equals_listed_rect() {
        for (i, id) in ["roll", "drums", "master", "chain:0", "auto", "rack"]
            .iter()
            .enumerate()
        {
            let mut app = headless_app(&format!("v305land{i}"));
            let ctx = egui::Context::default();
            for _ in 0..4 {
                tick(&mut app, &ctx);
            }
            sc(&mut app, "windows.open", json!({"id": id}));
            for _ in 0..4 {
                tick(&mut app, &ctx);
            }
            sc(&mut app, "windows.undock", json!({"id": id}));
            for _ in 0..4 {
                tick(&mut app, &ctx);
            }
            // RESIZE — ack, then the listed rect must be the acked one.
            let ack = sc(
                &mut app,
                "windows.resize",
                json!({"id": id, "w": 500.0, "h": 380.0}),
            );
            let ack_rect = ack["window"]["rect"].as_array().unwrap().clone();
            for _ in 0..2 {
                tick(&mut app, &ctx);
            }
            let l = wins(&mut app);
            let listed = find(&l, id)["rect"].as_array().unwrap().clone();
            eprintln!("V305 {id} resize: ack={ack_rect:?} listed={listed:?}");
            assert!(
                rect_near(&listed, &ack_rect),
                "{id}: resize ack {ack_rect:?} must BE the listed rect {listed:?} \
                 (default_pos/default_size are ignored once the Area/Resize state exists)"
            );
            // MOVE — same contract on position.
            let ack = sc(
                &mut app,
                "windows.move",
                json!({"id": id, "x": 120.0, "y": 140.0}),
            );
            let ack_rect = ack["window"]["rect"].as_array().unwrap().clone();
            for _ in 0..2 {
                tick(&mut app, &ctx);
            }
            let l = wins(&mut app);
            let listed = find(&l, id)["rect"].as_array().unwrap().clone();
            eprintln!("V305 {id} move: ack={ack_rect:?} listed={listed:?}");
            assert!(
                rect_near(&listed, &ack_rect),
                "{id}: move ack {ack_rect:?} must BE the listed rect {listed:?}"
            );
        }
    }

    /// AC3: a clamped request acks the CLAMPED rect and the window lands on
    /// it — below the floor (tool floor AND the per-window builder floor)
    /// and above the viewport. RED pre-fix (the ack is right, the landing
    /// is not).
    #[test]
    fn v305_mcp_float_rect_clamp_acks_and_lands() {
        // Both use the shared builder floor on at least one axis. Drums
        // needs 88 pt vertically for the solid bar; the tool still imposes
        // its 120 pt minimum width (builder width is 80).
        for (i, (id, fw, fh)) in [
            ("drums", 120.0f32, NATIVE_SCROLL_WIN_MIN_H),
            ("chain:0", 240.0, 120.0),
        ]
        .iter()
        .enumerate()
        {
            let mut app = headless_app(&format!("v305clamp{i}"));
            let ctx = egui::Context::default();
            for _ in 0..4 {
                tick(&mut app, &ctx);
            }
            sc(&mut app, "windows.open", json!({"id": id}));
            for _ in 0..4 {
                tick(&mut app, &ctx);
            }
            sc(&mut app, "windows.undock", json!({"id": id}));
            for _ in 0..4 {
                tick(&mut app, &ctx);
            }
            // Below the floor.
            let ack = sc(
                &mut app,
                "windows.resize",
                json!({"id": id, "w": 10.0, "h": 10.0}),
            );
            let ack_rect = ack["window"]["rect"].as_array().unwrap().clone();
            assert!(
                (ack_rect[2].as_f64().unwrap() - (*fw as f64)).abs() <= 1.0
                    && (ack_rect[3].as_f64().unwrap() - (*fh as f64)).abs() <= 1.0,
                "{id}: 10x10 must ack the floor {fw}x{fh}, got {ack_rect:?}"
            );
            for _ in 0..2 {
                tick(&mut app, &ctx);
            }
            let l = wins(&mut app);
            let listed = find(&l, id)["rect"].as_array().unwrap().clone();
            eprintln!("V305 {id} floor: ack={ack_rect:?} listed={listed:?}");
            assert!(
                rect_near(&listed, &ack_rect),
                "{id}: floor ack {ack_rect:?} must BE the listed rect {listed:?}"
            );
            // Above the viewport.
            let ack = sc(
                &mut app,
                "windows.resize",
                json!({"id": id, "w": 99999.0, "h": 99999.0}),
            );
            let ack_rect = ack["window"]["rect"].as_array().unwrap().clone();
            assert!(
                (ack_rect[2].as_f64().unwrap() - 1440.0).abs() <= 1.0
                    && (ack_rect[3].as_f64().unwrap() - 853.0).abs() <= 1.0,
                "{id}: 99999 must ack the viewport cap 1440x853, got {ack_rect:?}"
            );
            for _ in 0..2 {
                tick(&mut app, &ctx);
            }
            let l = wins(&mut app);
            let listed = find(&l, id)["rect"].as_array().unwrap().clone();
            eprintln!("V305 {id} vp: ack={ack_rect:?} listed={listed:?}");
            assert!(
                rect_near(&listed, &ack_rect),
                "{id}: viewport-cap ack {ack_rect:?} must BE the listed rect {listed:?}"
            );
        }
    }

    /// v305 sibling (same class as the card): undocking a window that
    /// FLOATED BEFORE must land at the undock rect — the previous float
    /// session's Area/Resize state would otherwise win (the re-undock
    /// floated at the stale spot; the mouse float-out path did the same).
    #[test]
    fn v305_undock_after_redock_lands_at_the_undock_rect() {
        let mut app = headless_app("v305redock");
        let ctx = egui::Context::default();
        for _ in 0..4 {
            tick(&mut app, &ctx);
        }
        sc(&mut app, "windows.open", json!({"id": "drums"}));
        for _ in 0..4 {
            tick(&mut app, &ctx);
        }
        // Float at a known rect (this seeds the stale-state winner), dock.
        sc(&mut app, "windows.move", json!({"id": "drums", "x": 100.0, "y": 90.0}));
        sc(&mut app, "windows.resize", json!({"id": "drums", "w": 400.0, "h": 300.0}));
        for _ in 0..3 {
            tick(&mut app, &ctx);
        }
        sc(&mut app, "windows.dock", json!({"id": "drums", "edge": "bottom", "rank": 0}));
        for _ in 0..3 {
            tick(&mut app, &ctx);
        }
        // Re-undock ELSEWHERE: the stale [100,90] float state must lose.
        let ack = sc(
            &mut app,
            "windows.undock",
            json!({"id": "drums", "x": 250.0, "y": 160.0}),
        );
        let ack_rect = ack["window"]["rect"].as_array().unwrap().clone();
        for _ in 0..2 {
            tick(&mut app, &ctx);
        }
        let l = wins(&mut app);
        let listed = find(&l, "drums")["rect"].as_array().unwrap().clone();
        eprintln!("V305 redock-undock: ack={ack_rect:?} listed={listed:?}");
        // The sibling fix's contract is the POSITION: a previous float
        // session's stale Area/Resize state must NOT win — the undock
        // target lands. (Remove `request_float_rect` from `undock_to` and
        // this goes red: the window re-floats at the stale [100,90].)
        assert!(
            (listed[0].as_f64().unwrap() - 250.0).abs() <= 1.0
                && (listed[1].as_f64().unwrap() - 160.0).abs() <= 1.0,
            "re-undock must land at the requested (250,160), got {listed:?}"
        );
        // The forced float frame must also be STABLE — two more frames may
        // not drift it (the ratchet this version's filler caught). The WIDTH
        // is not asserted against the ack: a lone bottom dock leaks a
        // sub-content-minimum width into the store, and a window can never
        // render narrower than its content (drum grid floor), so the acked
        // width is physically unlandable here — that is the dock-leak's
        // pre-existing quirk, not this card's resize/move contract (AC2
        // covers resize/move, where the fit-clamp guarantees ack==listed).
        for _ in 0..2 {
            tick(&mut app, &ctx);
        }
        let l2 = wins(&mut app);
        let listed2 = find(&l2, "drums")["rect"].as_array().unwrap().clone();
        assert!(
            rect_near(&listed, &listed2),
            "undocked rect must be stable across frames: {listed:?} vs {listed2:?}"
        );
    }

    /// v305 sibling: a mid-session layout restore must MOVE the live float
    /// windows — the store write alone is invisible once the Area/Resize
    /// state exists (the card's class). The wreck below makes the stale
    /// state diverge from the saved rect, so a restore that only writes
    /// the store lands on the STALE rect (red).
    #[test]
    fn v305_layout_restore_moves_live_float_windows() {
        let mut app = headless_app("v305lay");
        let ctx = egui::Context::default();
        for _ in 0..4 {
            tick(&mut app, &ctx);
        }
        sc(&mut app, "windows.open", json!({"id": "drums"}));
        for _ in 0..4 {
            tick(&mut app, &ctx);
        }
        sc(&mut app, "windows.move", json!({"id": "drums", "x": 100.0, "y": 90.0}));
        sc(&mut app, "windows.resize", json!({"id": "drums", "w": 400.0, "h": 300.0}));
        for _ in 0..3 {
            tick(&mut app, &ctx);
        }
        sc(&mut app, "windows.layout.save", json!({"name": "v305odd"}));
        // Wreck the live state: float drums SOMEWHERE ELSE (the stale
        // Area/Resize state diverges from the saved rect), then dock it.
        sc(&mut app, "windows.move", json!({"id": "drums", "x": 600.0, "y": 400.0}));
        for _ in 0..3 {
            tick(&mut app, &ctx);
        }
        sc(&mut app, "windows.dock", json!({"id": "drums", "edge": "bottom", "rank": 0}));
        for _ in 0..3 {
            tick(&mut app, &ctx);
        }
        // Restore: the saved floating arrangement must come back ON SCREEN.
        sc(&mut app, "windows.layout.restore", json!({"name": "v305odd"}));
        for _ in 0..2 {
            tick(&mut app, &ctx);
        }
        let l = wins(&mut app);
        let r = find(&l, "drums")["rect"].as_array().unwrap().clone();
        eprintln!("V305 layout-restore: {r:?}");
        assert!(
            (r[0].as_f64().unwrap() - 100.0).abs() <= 1.0
                && (r[1].as_f64().unwrap() - 90.0).abs() <= 1.0,
            "layout restore must land drums at the SAVED (100,90), not the stale state: {r:?}"
        );
    }

    /// AC1 params coverage: the stand-in params window (the banned-editor
    /// surface, v23 doctrine) must LAND a resize/move like every other
    /// float builder. Fixture-gated like v23 (skip when wolf-shaper is
    /// absent — the source pins carry params coverage on CI).
    #[test]
    fn v305_params_window_rect_lands() {
        let home = std::env::var("HOME").unwrap_or_default();
        let wolf = format!("{home}/.vst3/wolf-shaper.vst3");
        if !std::path::Path::new(&wolf).is_dir() {
            eprintln!("skip: no wolf-shaper");
            return;
        }
        let mut app = headless_app("v305params");
        let ctx = egui::Context::default();
        let load = crate::vsthost::open(
            std::path::Path::new(&wolf),
            crate::vsthost::VstKind::V3,
            48_000,
            None,
        )
        .expect("wolf-shaper opens");
        let entry = load.entry;
        app.fx_rows[0].push(ChainRow::Vst {
            bypass: false,
            sc_srcs: 0,
            path: wolf.clone(),
            kind: crate::vsthost::VstKind::V3,
            plugin_id: None,
            name: "wolf".into(),
            params: vec![0.0; entry.descs().len()],
            entry: Some(entry.clone()),
            state: None,
            open_rx: None,
            program: None,
        });
        // The stand-in window: the banned-editor surface (v23 doctrine).
        app.params_win = Some(GuiTarget::Chain(0, 0));
        for _ in 0..4 {
            tick(&mut app, &ctx);
        }
        let pid = "params:chain:0:0";
        sc(&mut app, "windows.undock", json!({"id": "params"}));
        for _ in 0..4 {
            tick(&mut app, &ctx);
        }
        let ack = sc(
            &mut app,
            "windows.resize",
            json!({"id": "params", "w": 480.0, "h": 360.0}),
        );
        let ack_rect = ack["window"]["rect"].as_array().unwrap().clone();
        for _ in 0..2 {
            tick(&mut app, &ctx);
        }
        let l = wins(&mut app);
        let listed = find(&l, pid)["rect"].as_array().unwrap().clone();
        eprintln!("V305 params resize: ack={ack_rect:?} listed={listed:?}");
        assert!(
            rect_near(&listed, &ack_rect),
            "params: resize ack {ack_rect:?} must BE the listed rect {listed:?}"
        );
        let ack = sc(
            &mut app,
            "windows.move",
            json!({"id": "params", "x": 130.0, "y": 150.0}),
        );
        let ack_rect = ack["window"]["rect"].as_array().unwrap().clone();
        for _ in 0..2 {
            tick(&mut app, &ctx);
        }
        let l = wins(&mut app);
        let listed = find(&l, pid)["rect"].as_array().unwrap().clone();
        eprintln!("V305 params move: ack={ack_rect:?} listed={listed:?}");
        assert!(
            rect_near(&listed, &ack_rect),
            "params: move ack {ack_rect:?} must BE the listed rect {listed:?}"
        );
    }
}
