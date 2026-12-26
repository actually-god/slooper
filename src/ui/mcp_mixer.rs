//! v110/MCP-04 — direct subwindow controls over MCP: `mixer.*`, `chain.*`,
//! `assets.*` (board card t_e0c0ad5e; spine docs/MCP-DESIGN.md D3–D7).
//!
//! v292 (card t_45065e92, MCP slice 2): the strip GATES join the surface —
//! `solo` / `mute` (the track_on inverse) / `arm` (the REC/STOP button) are
//! fields on the mixer row and controls on mixer.set, riding the exact
//! button seams: `Engine::set_track_solo` (v215), `Engine::set_track_on`
//! (the home `Cmd::ToggleTrackOn`/`SetTrackOn` dispatch to), and
//! `App::toggle_record_all` (v29/v169 — ticked sources + recording-means-
//! playback, SET-semantics guarded). The gate controls persist through the
//! PROJECT save (`build_project` reads the engine atomics), never through
//! save_config — the GUI buttons do the same.
//!
//! A CHILD module of `ui` on purpose (the MCP-03 precedent): every write
//! rides the exact setter seams the mouse path uses — `set_trk_vol/gain/
//! pan/color`, the v110 `set_master_midi`/`set_sc_send_mask` homes,
//! `add_fx_script`/`add_fx_plugin`/`remove_fx_row`, `ensure_asset`/
//! `rack_del`/`remove_asset_at`, and the rack-drop assignment seams
//! (`sampler_set_asset`, `sampler_map_drop_asset`, `assign_pad_file`, the
//! lane_row clip contract). No mirror is ever poked directly, no RT rule
//! is touched: handlers run ONLY on the frame-loop drain thread (D3).
//!
//! Units (MCP-00 D5): the native currency of each seam — mixer values are
//! MIDI-range ints 0..=127 (`vol` 0=-inf/115=0 dB, `gain` 80=0 dB, `pan`
//! 64=centre; the same convention `settings.set` exposes for the backing
//! fields), `color` is the CLIP_PALETTE index, `sc_send` is an ARRAY of
//! destination track indices (JSON numbers cannot carry the u128 mask).
//! Every write echoes the post-change state re-read through the same
//! getters the read tools use (observed-then-ack), plus `app.status`.

use serde_json::{Value, json};

use crate::audio::TR_REC;
use crate::automation::TARGET_TRACK_MUTE;
use crate::mcp::tools::{ToolDef, ToolError, ToolResult};

use super::{
    App, ChainRow, CLIP_PALETTE_NAMES, FX_MASTER, MAX_LOOPS, SmapDrop, chain_row_label,
};

#[cfg(test)]
mod tests;

/// Copy reused by list/get/set so the units never drift between tools.
const UNITS: &str = "mixer values are MIDI-range ints 0..=127 (vol: 0=-inf, 115=0 dB; \
                     gain: 80=0 dB; pan: 64=centre); color = palette index 0..9 or null; \
                     sc_send = array of destination track indices; \
                     route = array of destinations (\"master\", 255, or track index; \
                     empty = master-only), persists with the PROJECT save; \
                     solo / mute / arm are booleans (mute = the track_on inverse; \
                     arm = the REC/STOP button state); chain_on is a boolean (the track's \
                     WHOLE effect chain on/off, default true; per-slot bypass is separate)";

// ── registration ──────────────────────────────────────────────────────────

pub fn register(v: &mut Vec<ToolDef>) {
    v.push(ToolDef {
        name: "mixer.list",
        description: "Every track's live mixer state (vol/gain/pan/color/sidechain \
                      sends, plus the solo / mute / record-arm gates) plus the \
                      master-out volume, in the seams' native units. Read-only.",
        schema: json!({"type": "object", "properties": {}}),
        read: true,
        destructive: false,
        idempotent: true,
        execute: mixer_list,
    });
    v.push(ToolDef {
        name: "mixer.get",
        description: "One track's mixer state — levels, gates (solo / mute / arm) \
                      included (omit `track` for the master-out entry). Read-only.",
        schema: json!({
            "type": "object",
            "properties": {
                "track": {"type": "integer", "description": "0-based track index"},
            },
        }),
        read: true,
        destructive: false,
        idempotent: true,
        execute: mixer_get,
    });
    v.push(ToolDef {
        name: "mixer.set",
        description: "Write one mixer control through the GUI's own setter seams. \
             Controls: vol | gain | pan | color | sc_send | route | solo | mute | \
             arm | chain_on (need track) and master_vol (no track). \
             Mixer values are MIDI-range ints 0..=127 (vol: 0=-inf, 115=0 dB; gain: \
             80=0 dB; pan: 64=centre); color = palette index 0..9 or null; sc_send = \
             array of destination track indices; route = array of destinations \
             (\"master\", 255, or 0-based track index; empty = master-only \u{b7} cycle- \
             closing destinations are refused \u{b7} the set lives in the project save). \
             solo / mute / arm take BOOLEANS: solo = the v215 solo button (additive \
             multi-solo; mute still wins); mute = the track_on inverse (the strip's \
             on/mute button); arm = the REC/STOP button \u{b7} arming rolls the \
             transport (v169) and arms the track's ticked sources, the audio-take \
             flag lands on the audio manager thread (a fraction of a second) while \
             MIDI/auto arming is immediate \u{2014} poll mixer.get to confirm. \
             chain_on takes a BOOLEAN: the track's whole mixer FX chain on/off (v402; \
             false = every slot is skipped and the dry signal passes, crossfaded \
             click-free; plugin state and per-slot bypass untouched; persists in the \
             project save). Echoes the observed post-change state.",
        schema: json!({
            "type": "object",
            "properties": {
                "track": {"type": "integer", "description": "0-based track index (omit only for master_vol)"},
                "control": {"type": "string", "description": "vol | gain | pan | color | sc_send | route | solo | mute | arm | chain_on | master_vol"},
                "value": {"description": "MIDI 0..=127 int; color: palette int 0..9 or null; sc_send: array of destination track indices; route: array of \"master\"/255/track-index entries; solo/mute/arm/chain_on: boolean"},
            },
            "required": ["control", "value"],
        }),
        read: false,
        destructive: false,
        idempotent: true,
        execute: mixer_set,
    });
    v.push(ToolDef {
        name: "chain.catalog",
        description: "What chain.pick can place: effect scripts (id = stem) and scanned \
                      plugins (id = file path; name also accepted), with kind, instrument \
                      flag and scan errors — the same two combos the MIXER CHAIN window \
                      shows. The first call starts the plugin scan itself (no window \
                      needed); `scanning`/`scanned`/`count`/`scan_note` report the true \
                      scan state — poll until scanned=true. Read-only.",
        schema: json!({"type": "object", "properties": {}}),
        read: true,
        destructive: false,
        idempotent: true,
        execute: chain_catalog,
    });
    v.push(ToolDef {
        name: "chain.list",
        description: "One track's live effect chain: every slot with kind, name, id, \
                      status (loading | ready | failed | dead), bypass, latency_samples \
                      (the plugin's reported latency; 0 for scripts and loading rows) \
                      and editor_open. \
                      track:\"master\" addresses the MASTER OUT chain (script effects \
                      only). Read-only.",
        schema: json!({
            "type": "object",
            "properties": {
                "track": {"type": ["integer", "string"], "description": "0-based track index, or \"master\" for the MASTER OUT chain"},
            },
            "required": ["track"],
        }),
        read: true,
        destructive: false,
        idempotent: true,
        execute: chain_list,
    });
    v.push(ToolDef {
        name: "chain.pick",
        description: "Append an effect to a track's chain — the exact \u{201c}+ effect\u{201d} / \
                      \u{201c}+ VST plugin\u{201d} combo code path. `plugin` is an id or exact \
                      name from chain.catalog. Scripts ack status=\u{201c}added\u{201d}; \
                      plugins ack status=\u{201c}loading\u{201d} (async probe on the plugin \
                      thread \u{2014} poll chain.list until status=\u{201c}ready\u{201d}). \
                      Optional `slot` relocates the new row (insert semantics). \
                      Instruments are refused \u{2014} they bind via instrument.bind (the \u{266a} picker's seam). A plugin \
                      needle starts the plugin scan itself when none has run; while it is \
                      still in flight the answer is the retryable `busy` (never \
                      `not_found`) \u{2014} retry in a few seconds. track:\"master\" \
                      addresses the MASTER OUT chain, which hosts script effects only \
                      (a plugin needle is refused with wrong_kind)."
        ,
        schema: json!({
            "type": "object",
            "properties": {
                "track": {"type": ["integer", "string"], "description": "0-based track index, or \"master\" for the MASTER OUT chain"},
                "plugin": {"type": "string", "description": "script stem or plugin path/name from chain.catalog; `path#plugin_id` picks one plugin of a multi-plugin file"},
                "slot": {"type": "integer", "description": "optional final slot index (default: append)"},
            },
            "required": ["track", "plugin"],
        }),
        read: false,
        destructive: false,
        idempotent: false,
        execute: chain_pick,
    });
    v.push(ToolDef {
        name: "chain.remove",
        description: "Remove one chain slot (the row's \u{2715} button seam: rebuild + \
                      persist + echo; a hosted plugin instance is held, then destroyed on the \
                      plugin thread exactly as the GUI path does). track:\"master\" \
                      removes from the MASTER OUT chain.",
        schema: json!({
            "type": "object",
            "properties": {
                "track": {"type": ["integer", "string"], "description": "0-based track index, or \"master\" for the MASTER OUT chain"},
                "slot": {"type": "integer", "description": "slot index from chain.list"},
            },
            "required": ["track", "slot"],
        }),
        read: false,
        destructive: true,
        idempotent: false,
        execute: chain_remove,
    });
    v.push(ToolDef {
        name: "assets.list",
        description: "The asset rack: every scanned rack folder (files with kind and \
                      path) and the live asset table (asset = 0-based table id). \
                      Read-only.",
        schema: json!({"type": "object", "properties": {}}),
        read: true,
        destructive: false,
        idempotent: true,
        execute: assets_list,
    });
    v.push(ToolDef {
        name: "assets.import",
        description: "Import a file into the live rack (the OS-drop seam: `ensure_asset` \
                      decodes + dedups; the source file is NEVER modified) or add a \
                      folder as a new rack root (the drop-a-folder seam). Echoes the \
                      new table entry.",
        schema: json!({
            "type": "object",
            "properties": {
                "path": {"type": "string", "description": "file (.wav/.aiff/.flac/.mid/.slauto \u{2026}) or folder path"},
            },
            "required": ["path"],
        }),
        read: false,
        destructive: false,
        idempotent: true,
        execute: assets_import,
    });
    v.push(ToolDef {
        name: "assets.remove",
        description: "Delete by table id (`asset`: table-only removal, ids remap \u{2014} the \
                      remove_asset_at seam) or by file `path` (the rack \u{2715} seam \u{2014} \
                      deletes from disk, REFUSED unless the file sits inside a scanned \
                      rack folder: foreign files are never mutated).",
        schema: json!({
            "type": "object",
            "properties": {
                "asset": {"type": "integer", "description": "asset table id from assets.list"},
                "path": {"type": "string", "description": "rack file path (must be inside a rack folder)"},
            },
        }),
        read: false,
        destructive: true,
        idempotent: false,
        execute: assets_remove,
    });
    v.push(ToolDef {
        name: "assets.assign",
        description: "The rack-drag drop seams as a direct call. target=\u{201c}sampler\u{201d}: \
             becomes the bound script synth's asset (needs a script synth on the track). \
             target=\u{201c}keymap\u{201d}: adds a sampler key-map slot (C3, the \u{201c}no \
             samples mapped\u{201d} drop zone). target=\u{201c}pad\u{201d} (+ pad: N): the drum \
             kit pad sound (the pad-row file-drop seam). \
             target=\u{201c}channel\u{201d} (+ optional lane, pos in samples): places the \
             asset as a clip on the arrange grid (the lane-strip drop contract). \
             Source = `asset` (table id) or `path` (imported first via the same seam). \
             Mixer values are MIDI-range ints 0..=127; asset ids are table indices.",
        schema: json!({
            "type": "object",
            "properties": {
                "target": {"type": "string", "description": "sampler | keymap | pad | channel"},
                "track": {"type": "integer", "description": "0-based track index"},
                "asset": {"type": "integer", "description": "asset table id (or give path)"},
                "path": {"type": "string", "description": "file to import-then-assign (or give asset)"},
                "pad": {"type": "integer", "description": "pad index (target=pad)"},
                "lane": {"type": "integer", "description": "lane index, default 0 (target=channel)"},
                "pos": {"type": "integer", "description": "clip position in samples, default 0 (target=channel)"},
            },
            "required": ["target", "track"],
        }),
        read: false,
        destructive: false,
        idempotent: false,
        execute: assets_assign,
    });
}

// ── shared arg helpers ────────────────────────────────────────────────────

pub(super) fn want_track(app: &App, args: &Value) -> Result<usize, ToolError> {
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

fn want_u127(args: &Value, key: &str, control: &str) -> Result<u8, ToolError> {
    let raw = args
        .get(key)
        .ok_or_else(|| ToolError::invalid(format!("needs a \"{key}\" argument")))?;
    let n = raw
        .as_u64()
        .ok_or_else(|| ToolError::invalid(format!("{control}: {key} must be an integer 0..=127, got {raw}")))?;
    if n > 127 {
        return Err(ToolError::out_of_range(format!(
            "{control}: {key} must be 0..=127 (MIDI currency), got {n}"
        )));
    }
    Ok(n as u8)
}

fn want_str<'a>(args: &'a Value, key: &str) -> Result<&'a str, ToolError> {
    args.get(key)
        .and_then(|s| s.as_str())
        .ok_or_else(|| ToolError::invalid(format!("needs a string \"{key}\" argument")))
}

/// v292: the gate controls (solo / mute / arm) take booleans — a number is
/// NOT 0/1 sugar here (the mixer's u8 currency stays where it belongs).
fn want_bool(value: &Value, control: &str) -> Result<bool, ToolError> {
    value.as_bool().ok_or_else(|| {
        ToolError::invalid(format!(
            "{control}: value must be a boolean (true/false), got {value}"
        ))
    })
}

/// sc_send array -> mask (a track cannot key itself; the GUI chips enforce
/// the same rule at 29.5k).
fn sc_mask(app: &App, track: usize, value: &Value) -> Result<u128, ToolError> {
    let arr = value.as_array().ok_or_else(|| {
        ToolError::invalid("sc_send wants an array of destination track indices, e.g. [3] \u{b7} [] clears")
    })?;
    let mut m = 0u128;
    for d in arr {
        let Some(d) = d.as_u64() else {
            return Err(ToolError::invalid(format!("sc_send entries must be integers, got {d}")));
        };
        if d >= app.n_tracks as u64 {
            return Err(ToolError::out_of_range(format!(
                "sc_send destination {d} does not exist \u{2014} this project has {} track(s)",
                app.n_tracks
            )));
        }
        let d = d as usize;
        if d == track {
            return Err(ToolError::out_of_range("a track cannot key itself"));
        }
        m |= 1u128 << d;
    }
    Ok(m)
}

fn sc_dests(m: u128) -> Vec<u32> {
    (0..MAX_LOOPS)
        .filter(|s| m & (1u128 << s) != 0)
        .map(|s| s as u32)
        .collect()
}

/// v1294: a destination list for the top-bar echo — the 0-based indices,
/// or the labels once any destination is named.
fn echo_dests(app: &App, dests: &[u32]) -> String {
    if dests.iter().all(|&d| app.arr.tracks[d as usize].name.is_none()) {
        return format!("{dests:?}");
    }
    let names: Vec<_> = dests.iter().map(|&d| app.trk_phrase(d as usize)).collect();
    format!("[{}]", names.join(", "))
}

/// v197 (MIX-RT-2): route array -> (mask, master). Accepts "master", 255
/// (the internal MASTER_DEST token) and 0-based track indices; the empty
/// array is NOWHERE (v254 § 7: the never-empty law is revoked — `[]` is
/// a legal, silent, persisted destination set). Self destinations
/// are refused pre-write (the § 6.1 setter law made visible); so are
/// cycle-closing ones — an MCP write is an EDIT, so § 6.2's edit-time
/// rule applies here exactly as it does to the popup (checked per entry
/// against the current table; new edges all leave the sender, so no
/// combination can close a loop the single checks would miss).
fn route_set(app: &App, track: usize, value: &Value) -> Result<(u128, bool), ToolError> {
    let arr = value.as_array().ok_or_else(|| {
        ToolError::invalid(
            "route wants an array of destinations, e.g. [\"master\", 3] or [255] \u{b7} [] = nowhere (silent)"
        )
    })?;
    let mut m = 0u128;
    let mut master = false;
    for d in arr {
        let (idx, is_master) = match d {
            Value::String(s) if s.eq_ignore_ascii_case("master") => (None, true),
            Value::Number(n) => {
                let Some(n) = n.as_u64() else {
                    return Err(ToolError::invalid(format!("route entries must be integers or \"master\", got {d}")));
                };
                if n == 255 {
                    (None, true)
                } else {
                    (Some(n), false)
                }
            }
            other => {
                return Err(ToolError::invalid(format!(
                    "route entries must be integers or \"master\", got {other}"
                )))
            }
        };
        if is_master {
            master = true;
            continue;
        }
        let d = idx.unwrap() as usize;
        if d >= app.n_tracks {
            return Err(ToolError::out_of_range(format!(
                "route destination {d} does not exist \u{b7} this project has {} track(s)",
                app.n_tracks
            )));
        }
        if d == track {
            return Err(ToolError::out_of_range("a track never routes to itself"));
        }
        if super::route_closes_cycle(app, track, d) {
            return Err(ToolError::invalid(format!(
                "route destination {d} would create a cycle with track {}",
                track + 1
            )));
        }
        m |= 1u128 << d;
    }
    Ok((m, master))
}

/// v197: the route readback pair for `mixer_row` (live destinations only;
/// destinations on hidden tracks still ride but read as the count field).
fn route_row_json(app: &App, t: usize) -> (bool, Vec<u32>) {
    (
        app.trk_route_master[t],
        (0..app.n_tracks.min(MAX_LOOPS))
            .filter(|d| *d != t && app.trk_route[t] & (1u128 << *d) != 0)
            .map(|d| d as u32)
            .collect(),
    )
}

/// v292: the REC/STOP button state of one track — the exact predicate the
/// strip and mix-page paint bodies use (`engine rec == TR_REC || the MIDI
/// recorder armed || the automation recorder armed`). Mirrored here so the
/// read surface cannot drift from the button; the WRITE seam is
/// `App::toggle_record_all` (the button's own handler).
fn track_armed(app: &App, t: usize) -> bool {
    app.backend.engine.rec_state_of(t) == TR_REC
        || app.midi_rec.get(t).is_some_and(|m| m.armed)
        || app.auto_rec.get(t).is_some_and(|a| a.armed)
}

/// One track's mixer row — THE read surface both list/get and every write
/// ack share (observed-then-ack: the ack re-runs this after the seam).
fn mixer_row(app: &App, t: usize) -> Value {
    let (route_master, route_tracks) = route_row_json(app, t);
    json!({
        "track": t,
        "vol": app.trk_vol[t],
        "gain": app.trk_gain[t],
        "pan": app.trk_pan[t],
        "color": app.trk_color[t],
        "sc_send": sc_dests(app.sc_send[t]),
        "route_master": route_master,
        "route_tracks": route_tracks,
        // v292 gates: mute is the track_on INVERSE (the strip's on/mute
        // button), solo the v215 flag, arm the REC/STOP button state.
        "mute": !app.backend.engine.track_on(t),
        "solo": app.backend.engine.track_solo(t),
        "arm": track_armed(app, t),
        // v403: the v402 whole-chain enable (default true).
        "chain_on": app.backend.engine.chain_enabled(t),
    })
}

fn asset_kind_json(a: &crate::assets::Asset) -> &'static str {
    if a.is_midi() {
        "midi"
    } else if a.is_auto() {
        "auto"
    } else {
        "audio"
    }
}

// ── mixer.* ───────────────────────────────────────────────────────────────

fn mixer_list(app: &mut App, _args: &Value) -> ToolResult {
    let tracks: Vec<Value> = (0..app.n_tracks).map(|t| mixer_row(app, t)).collect();
    Ok(json!({
        "tracks": tracks,
        "n_tracks": app.n_tracks,
        "master": {"vol": app.master_midi},
        "units": UNITS,
    }))
}

fn mixer_get(app: &mut App, args: &Value) -> ToolResult {
    if args.get("track").is_some() {
        let t = want_track(app, args)?;
        let mut out = mixer_row(app, t);
        out["units"] = json!(UNITS);
        return Ok(out);
    }
    Ok(json!({
        "master": {"vol": app.master_midi},
        "n_tracks": app.n_tracks,
        "units": UNITS,
        "note": "pass \"track\" for a track row",
    }))
}

fn mixer_set(app: &mut App, args: &Value) -> ToolResult {
    let control = want_str(args, "control")?;
    let value = args
        .get("value")
        .ok_or_else(|| ToolError::invalid("mixer.set needs {control, value}"))?;
    let echo = match control {
        "master_vol" => {
            let v = want_u127(args, "value", control)?;
            app.set_master_midi(v);
            app.status = format!("MCP: master volume = {v}");
            json!({"control": control, "master": {"vol": app.master_midi}})
        }
        "vol" | "gain" | "pan" => {
            let t = want_track(app, args)?;
            let v = want_u127(args, "value", control)?;
            match control {
                "vol" => app.set_trk_vol(t, v),
                "gain" => app.set_trk_gain(t, v),
                "pan" => app.set_trk_pan(t, v),
                _ => unreachable!(),
            }
            app.status = format!("MCP: {} {control} = {v}", app.trk_phrase(t));
            json!({"control": control, "track": t, "row": mixer_row(app, t)})
        }
        "color" => {
            let t = want_track(app, args)?;
            let col = if value.is_null() {
                None
            } else {
                let i = value.as_u64().ok_or_else(|| {
                    ToolError::invalid(format!("color must be a palette index 0..{} or null, got {value}", CLIP_PALETTE_NAMES.len() - 1))
                })?;
                if i >= CLIP_PALETTE_NAMES.len() as u64 {
                    return Err(ToolError::out_of_range(format!(
                        "color must be 0..{} or null, got {i}",
                        CLIP_PALETTE_NAMES.len() - 1
                    )));
                }
                Some(i as u8)
            };
            app.set_trk_color(t, col);
            app.status = format!(
                "MCP: {} color = {}",
                app.trk_phrase(t),
                col.map(|i| CLIP_PALETTE_NAMES[i as usize].to_string())
                    .unwrap_or_else(|| "default".into())
            );
            json!({"control": control, "track": t, "row": mixer_row(app, t)})
        }
        "sc_send" => {
            let t = want_track(app, args)?;
            let m = sc_mask(app, t, value)?;
            app.set_sc_send_mask(t, m);
            app.status = format!("MCP: {} sidechain send -> {}", app.trk_phrase(t), echo_dests(app, &sc_dests(m)));
            json!({"control": control, "track": t, "row": mixer_row(app, t)})
        }
        "route" => {
            // v197 (MIX-RT-2): the GUI popup's one-write home is also
            // MCP's — the seam owns the normalization laws (§ 6.1/§ 7).
            let t = want_track(app, args)?;
            let (m, master) = route_set(app, t, value)?;
            app.set_track_route(t, m, master);
            let (rm, rt) = route_row_json(app, t);
            app.status = format!(
                "MCP: {} route -> {}{}",
                app.trk_phrase(t),
                if rm {
                    "master"
                } else if rt.is_empty() {
                    "nowhere"
                } else {
                    "(buses only)"
                },
                echo_dests(app, &rt)
            );
            json!({"control": control, "track": t, "row": mixer_row(app, t)})
        }
        // ── v292 (card t_45065e92): the strip GATES ──────────────────────
        "solo" => {
            let t = want_track(app, args)?;
            let want = want_bool(value, control)?;
            // The v215 solo-button seam verbatim: direct atomic (the
            // engine is the source of truth; additive multi-solo; the
            // mute>solo law and the sidechain/recording/stem exemptions
            // are engine-side). No save_config — solo rides the PROJECT
            // save (build_project reads the atomic), like the button.
            app.backend.engine.set_track_solo(t, want);
            app.status = format!("MCP: {} solo = {want}", app.trk_phrase(t));
            json!({"control": control, "track": t, "row": mixer_row(app, t)})
        }
        "mute" => {
            let t = want_track(app, args)?;
            let want = want_bool(value, control)?;
            // Mouse-path parity FIRST (v0.11 R5 polarity: the value the
            // write MOVES TO — 1 = muted; a no-op unless the track's
            // auto-rec is armed), then the setter the manager's
            // Cmd::ToggleTrackOn/SetTrackOn dispatch to. The direct
            // atomic is the same write, synchronous and headless-
            // observable — the v215 solo lesson.
            app.note_auto(t, TARGET_TRACK_MUTE, if want { 1.0 } else { 0.0 });
            app.backend.engine.set_track_on(t, !want);
            app.status = format!("MCP: {} mute = {want}", app.trk_phrase(t));
            json!({"control": control, "track": t, "row": mixer_row(app, t)})
        }
        // ── v403 (card t_e8cd1e20): the per-track whole-chain FX toggle ──
        "chain_on" => {
            let t = want_track(app, args)?;
            let want = want_bool(value, control)?;
            // The v402 seam verbatim (Engine::set_chain_enabled — off-RT
            // like set_track_solo; the RT crossfades wet<->dry). No
            // save_config: it rides the PROJECT save (ProjTrack.chain_on).
            app.backend.engine.set_chain_enabled(t, want);
            app.status = format!("MCP: {} fx chain = {}", app.trk_phrase(t), if want { "on" } else { "off" });
            json!({"control": control, "track": t, "row": mixer_row(app, t)})
        }
        "arm" => {
            let t = want_track(app, args)?;
            let want = want_bool(value, control)?;
            // SET semantics over the TOGGLE seam: the REC/STOP handler
            // fires only when the state actually changes — arm=true on an
            // armed track must not stop it, arm=false on an unarmed one
            // must not start anything.
            let mut note = None;
            if want != track_armed(app, t) {
                // v29/v169 button semantics: recording means playback
                // (start_transport_now), EVERY ticked source arms at
                // once, the stop path disarms + commits and ends the
                // transport. The seam's own status echo ("recording…" /
                // "recording stopped" / the "tick a source" refusal)
                // gets the last word — v72 contract.
                // Per track: an API arm never fans out to the selection.
                if want {
                    app.record_start(&[t]);
                } else {
                    app.record_stop(&[t]);
                }
                if want
                    && (app.rec_src[t].audio || app.rec_src[t].preview)
                {
                    note = Some(
                        "the audio-take flag lands on the audio manager thread \
                         (a fraction of a second) — MIDI/auto arming is \
                         immediate; poll mixer.get for the settled state"
                            .to_string(),
                    );
                }
            } else {
                app.status = if want {
                    format!("MCP: {} already recording", app.trk_phrase(t))
                } else {
                    format!("MCP: {} not recording", app.trk_phrase(t))
                };
            }
            let mut out =
                json!({"control": control, "track": t, "row": mixer_row(app, t)});
            if let Some(n) = note {
                out["note"] = json!(n);
            }
            out
        }
        other => {
            return Err(ToolError::invalid(format!(
                "unknown mixer control \"{other}\" \u{2014} valid: vol, gain, pan, \
                 color, sc_send, route, solo, mute, arm, chain_on (with track) and master_vol \
                 (no track)"
            )));
        }
    };
    // Persist exactly like the settings surface does — a mixer move lives
    // through restart (the GUI defers via fx_save_pending; an agent call
    // is discrete, so it lands now). v292: the GATES are not config fields
    // — solo/mute ride the PROJECT save (build_project reads the engine
    // atomics) and arm changes no persisted field, so the buttons' own
    // no-save contract holds here too.
    if !matches!(control, "solo" | "mute" | "arm" | "chain_on") {
        app.save_config();
    }
    let mut out = echo;
    out["status"] = json!(app.status);
    out["units"] = json!(UNITS);
    Ok(out)
}

// ── chain.* ───────────────────────────────────────────────────────────────

/// v313: the row table a chain address (track index OR `FX_MASTER`) owns.
fn chain_table(app: &App, t: usize) -> &Vec<ChainRow> {
    if t == FX_MASTER {
        &app.master_fx_rows
    } else {
        &app.fx_rows[t]
    }
}

/// v313: how a chain address is echoed — the track index, or \"master\".
fn chain_addr_json(t: usize) -> Value {
    if t == FX_MASTER {
        json!("master")
    } else {
        json!(t)
    }
}

/// v313 (card t_5dfd74f9): the chain.* address. An integer is a 0-based
/// track (unchanged); the string \"master\" is the MASTER OUT bus chain
/// (the FX_MASTER sentinel every GUI seam already speaks). Any other
/// value is refused with the supported spellings named.
fn want_chain_target(app: &App, args: &Value) -> Result<usize, ToolError> {
    match args.get("track") {
        Some(Value::String(s)) if s.eq_ignore_ascii_case("master") => Ok(FX_MASTER),
        Some(Value::String(s)) => Err(ToolError::invalid(format!(
            "track \"{s}\" is not a chain address — use a 0-based track integer, \
             or \"master\" for the MASTER OUT chain"
        ))),
        Some(Value::Number(n)) => match n.as_u64() {
            Some(t) if t < app.n_tracks as u64 => Ok(t as usize),
            Some(t) => Err(ToolError::out_of_range(format!(
                "track {t} does not exist \u{2014} this project has {} track(s): 0..{} \
                 (the MASTER OUT chain is addressed as track:\"master\")",
                app.n_tracks,
                app.n_tracks - 1
            ))),
            None => Err(ToolError::invalid(
                "needs a 0-based integer \"track\" (or \"master\" for the MASTER OUT chain)",
            )),
        },
        _ => Err(ToolError::invalid(
            "needs an integer \"track\" (0-based) or \"master\" for the MASTER OUT chain",
        )),
    }
}

fn chain_row_json(app: &App, t: usize, k: usize) -> Value {
    let row = match chain_table(app, t).get(k) {
        Some(r) => r,
        None => return Value::Null,
    };
    let (kind, tag, name, id) = match row {
        ChainRow::Script { stem, .. } => (
            "script",
            "FX",
            app.fx_registry
                .desc(stem)
                .map(|d| d.name.clone())
                .unwrap_or_else(|| stem.clone()),
            stem.clone(),
        ),
        ChainRow::Vst {
            kind: vk,
            name,
            path,
            ..
        } => ("plugin", vk.tag(), name.clone(), path.clone()),
    };
    let plugin_id = match row {
        ChainRow::Script { .. } => None,
        ChainRow::Vst { plugin_id, .. } => plugin_id.clone(),
    };
    let (loaded, dead, loading) = match row {
        ChainRow::Script { stem, .. } => (app.fx_registry.desc(stem).is_some(), false, false),
        ChainRow::Vst { entry, open_rx, .. } => (
            entry.is_some(),
            entry.as_ref().is_some_and(|e| e.is_dead()),
            entry.is_none() && open_rx.is_some(),
        ),
    };
    let bypass = match row {
        ChainRow::Script { bypass, .. } | ChainRow::Vst { bypass, .. } => *bypass,
    };
    // v710 (card t_473f1089): the slot's REPORTED plugin latency in samples
    // (0 for scripts and for a plugin still loading / reporting none).
    let latency_samples = match row {
        ChainRow::Vst { entry: Some(e), .. } => e.latency_samples(),
        _ => 0,
    };
    let editor_open = match row {
        ChainRow::Script { .. } => app
            .fx_editor
            .as_ref()
            .is_some_and(|e| e.loop_i == t && e.slot == k),
        ChainRow::Vst { .. } => app
            .fx_vst_editors
            .get(&(t, k))
            .is_some_and(|w| !w.is_closed()),
    };
    let status = if dead {
        "dead"
    } else if loading {
        "loading"
    } else if !loaded {
        "failed"
    } else {
        "ready"
    };
    json!({
        "slot": k,
        "kind": kind,
        "tag": tag,
        "name": name,
        "id": id,
        "plugin_id": plugin_id,
        "status": status,
        "bypass": bypass,
        "latency_samples": latency_samples,
        "editor_open": editor_open,
    })
}

fn chain_rows(app: &App, t: usize) -> Vec<Value> {
    (0..chain_table(app, t).len())
        .map(|k| chain_row_json(app, t, k))
        .collect()
}

fn chain_catalog_json(app: &App) -> (Vec<Value>, Vec<Value>) {
    let scripts: Vec<Value> = app
        .fx_registry
        .stems()
        .into_iter()
        .map(|stem| {
            json!({
                "id": stem,
                "name": app.fx_registry.desc(&stem).map(|d| d.name.clone()).unwrap_or_else(|| stem.clone()),
            })
        })
        .collect();
    let plugins: Vec<Value> = app
        .vst_scan
        .iter()
        .map(|e| {
            json!({
                "id": e.path.to_string_lossy(),
                "name": e.name,
                "kind": e.kind.tag(),
                "plugin_id": e.plugin_id,
                "instrument": e.instrument,
                "error": e.error,
            })
        })
        .collect();
    (scripts, plugins)
}

/// v289: the catalog's TRUE scan state (it used to echo `vst_note`, the
/// last unrelated status line — "MVerb: loaded" forever on a fresh boot).
pub(super) fn scan_state_json(app: &App) -> Value {
    let scanning = app.vst_scan_rx.is_some();
    let ready = app.vst_scan.iter().filter(|e| e.error.is_none()).count();
    let failed = app.vst_scan.len() - ready;
    let note = if scanning {
        "scanning plugin folders \u{2014} call chain.catalog again shortly".to_string()
    } else if app.vst_scanned {
        format!("scan complete: {ready} plugin(s) ready, {failed} failed to open")
    } else {
        "not scanned".to_string()
    };
    json!({"scanning": scanning, "scanned": app.vst_scanned,
           "count": ready, "failed": failed, "scan_note": note})
}

/// v289: the agent surface must not depend on a GUI side effect. The
/// plugin scan used to start ONLY from the paint bodies of the chain
/// window / synth picker, so on a fresh boot with no window opened
/// `vst_scan` stayed empty forever and chain.pick answered not_found for
/// an installed plugin. Idempotent: starts the async scan when none has
/// landed and none is in flight (the one seam the windows also use).
pub(super) fn ensure_plugin_scan(app: &mut App) {
    if !app.vst_scanned && app.vst_scan_rx.is_none() {
        app.vst_rescan();
    }
}

/// v289: bounded wait for an in-flight scan to land. The scan runs on the
/// plugin thread (never the UI thread), so draining its channel here is
/// safe; the budget stays well under the 5 s -32002 worker wait and a
/// cold ~70-plugin scan outlasts it by design — the caller then answers
/// the retryable `busy`, never `not_found`.
pub(super) fn wait_plugin_scan(app: &mut App, budget: std::time::Duration) {
    let t0 = std::time::Instant::now();
    while app.vst_scan_rx.is_some() {
        app.poll_vst_opens();
        if app.vst_scan_rx.is_none() || t0.elapsed() >= budget {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

fn chain_catalog(app: &mut App, _args: &Value) -> ToolResult {
    ensure_plugin_scan(app);
    // A catalog read stays non-blocking: it kicks the scan and reports
    // truthfully; the agent polls.
    app.poll_vst_opens();
    let (scripts, plugins) = chain_catalog_json(app);
    let mut out = json!({
        "scripts": scripts,
        "plugins": plugins,
        "note": "chain.pick accepts a script id or a plugin id/name; entries with an \
                 error or instrument=true are refused (instruments bind via instrument.bind, the \u{266a} \
                 synth picker's seam). The plugin scan starts on the first catalog/pick call \
                 (no window needed): while scanning=true the plugin list is still filling.",
    });
    if let (Some(o), Some(st)) = (out.as_object_mut(), scan_state_json(app).as_object()) {
        for (k, v) in st {
            o.insert(k.clone(), v.clone());
        }
    }
    Ok(out)
}

fn chain_list(app: &mut App, args: &Value) -> ToolResult {
    let t = want_chain_target(app, args)?;
    Ok(json!({
        "track": chain_addr_json(t),
        "rows": chain_rows(app, t),
        "count": chain_table(app, t).len(),
    }))
}

/// v1570: `path#plugin_id`, the exact id of one plugin in a multi-plugin
/// file (the bare path when the file holds one plugin).
fn in_file_id(e: &crate::vsthost::VstEntry) -> String {
    let path = e.path.to_string_lossy();
    match &e.plugin_id {
        Some(id) => format!("{path}#{id}"),
        None => path.into_owned(),
    }
}

fn chain_pick(app: &mut App, args: &Value) -> ToolResult {
    let t = want_chain_target(app, args)?;
    let needle = want_str(args, "plugin")?;
    let slot = match args.get("slot") {
        Some(s) => Some(s.as_u64().ok_or_else(|| {
            ToolError::invalid(format!("slot must be an integer, got {s}"))
        })?),
        None => None,
    };
    // v289: a plugin needle needs the scan; a script stem never does.
    let wants_plugin = !app.fx_registry.stems().iter().any(|s| s == needle);
    // v313: the MASTER bus is script-only (v272 law) — refuse a plugin
    // needle BEFORE any scan work, naming the way forward.
    if t == FX_MASTER && wants_plugin {
        return Err(ToolError::wrong_kind(format!(
            "\"{needle}\" is not an effect script \u{2014} the MASTER OUT chain hosts script \
             effects only (chain.catalog `scripts`); plugins go on a track chain \
             (track: 0-based integer)"
        )));
    }
    if wants_plugin {
        ensure_plugin_scan(app);
        let known = |app: &App| {
            app.vst_scan
                .iter()
                .any(|e| {
                    e.name == needle || e.path.to_string_lossy() == needle || in_file_id(e) == needle
                })
        };
        if !known(app) {
            wait_plugin_scan(app, std::time::Duration::from_millis(2000));
            if !known(app) && app.vst_scan_rx.is_some() {
                return Err(ToolError::busy(format!(
                    "the plugin scan is still running (started by this call) \u{2014} \"{needle}\" \
                     is not resolvable yet; retry chain.pick in a few seconds \
                     (chain.catalog reports scanning/count)"
                )));
            }
        }
    }
    let (scripts, plugins) = chain_catalog_json(app);
    // 1) a script stem? (the \u{201c}+ effect\u{201d} combo iterates the SAME stems())
    let is_script = app
        .fx_registry
        .stems()
        .iter()
        .any(|s| s == needle);
    // 2) otherwise resolve against the scan list exactly as the plugin combo
    //    offers them (path id wins; unique-name match as the ergonomic alias).
    let mut ambiguous: Option<Value> = None;
    let entry = if is_script {
        None
    } else if let Some(e) = app
        .vst_scan
        .iter()
        .find(|e| in_file_id(e) == needle)
        .or_else(|| {
            // A bare path in a multi-plugin file: its first usable effect.
            let in_file = || app.vst_scan.iter().filter(|e| e.path.to_string_lossy() == needle);
            in_file().find(|e| e.error.is_none() && !e.instrument).or_else(|| in_file().next())
        })
    {
        Some(e.clone())
    } else {
        let hits: Vec<_> = app.vst_scan.iter().filter(|e| e.name == needle).collect();
        match hits.len() {
            0 => {
                return Err(ToolError::not_found(format!(
                    "unknown plugin \"{needle}\" \u{2014} chain.catalog lists {} script(s) + {} \
                     scan entry(s) (a plugin id is its file path)",
                    scripts.len(),
                    plugins.len()
                )));
            }
            1 => Some(hits[0].clone()),
            _ => {
                // v310: several DISTINCT copies of one plugin (the same
                // bundle behind symlinked roots was already collapsed by
                // the scan). Deterministic rule, echoed in the ack: the
                // first USABLE copy (no scan error, not an instrument) in
                // scan-root order wins; else the first copy (its own
                // refusal then explains itself).
                let pick = hits
                    .iter()
                    .find(|e| e.error.is_none() && !e.instrument)
                    .unwrap_or(&hits[0]);
                ambiguous = Some(json!({
                    "rule": "name matched several copies: first usable copy in scan-root \
                             order wins (pass the exact path id to choose another)",
                    "chosen": pick.path.to_string_lossy(),
                    "others": hits
                        .iter()
                        .filter(|e| e.path != pick.path)
                        .map(|e| e.path.to_string_lossy().into_owned())
                        .collect::<Vec<_>>(),
                }));
                Some((*pick).clone())
            }
        }
    };
    if let Some(e) = &entry {
        if let Some(err) = &e.error {
            return Err(ToolError::wrong_kind(format!(
                "\"{}\" failed to open during the scan: {err} \u{2014} fix the folder or rescan",
                e.name
            )));
        }
        if e.instrument {
            return Err(ToolError::invalid(format!(
                "{} is an instrument \u{2014} bind it with instrument.bind \
                 (the \u{266a} synth picker's seam; the mixer chain never hosts instruments)",
                e.name
            )));
        }
    }
    // The final slot position must exist AFTER the append.
    let len_after = chain_table(app, t).len() + 1;
    if let Some(s) = slot {
        if s >= len_after as u64 {
            return Err(ToolError::out_of_range(format!(
                "slot {s} \u{2014} the chain will hold {len_after} slot(s) after this pick"
            )));
        }
    }
    // Ride the exact UI seams (they rebuild, persist and echo themselves).
    let ack_status = if is_script {
        app.add_fx_script(t, needle);
        "added"
    } else {
        app.add_fx_plugin(t, entry.as_ref().expect("resolved entry"));
        // An instrument can sneak past only via the entry check above;
        // add_fx_plugin guards too (belt-and-braces echo, no row added).
        if chain_table(app, t).len() < len_after {
            return Err(ToolError::wrong_kind(
                app.vst_note.clone(),
            ));
        }
        "loading"
    };
    // Optional relocation (the combos only ever append; `slot` is the MCP
    // ergonomic that matches chain.list indices afterwards).
    let from = len_after - 1;
    if let Some(s) = slot {
        let to = s as usize;
        if to != from && t == FX_MASTER {
            // v313: the master table has no per-track bindings/curves to
            // remap (value binds + automation are track-owned) — a plain
            // move, then the master rebuild + persist seams.
            let row = app.master_fx_rows.remove(from);
            app.master_fx_rows.insert(to, row);
            app.rebuild_master_fx();
            app.save_config();
        } else if to != from {
            let rows = &mut app.fx_rows[t];
            let row = rows.remove(from);
            rows.insert(to, row);
            // v115: ONE drift seam (was: a pending-load-only loop, the v110
            // lesson) — pending loads, curves, bindings and live views all
            // ride the identical map: the fresh row lands on `to`, rows in
            // [to, from) slide down one.
            app.remap_fx_rows(t, &|r| {
                if r == from {
                    Some(to)
                } else if r >= to && r < from {
                    Some(r + 1)
                } else {
                    Some(r)
                }
            });
            app.rebuild_fx(t);
            app.save_config();
        }
    }
    let mut out = json!({
        "track": chain_addr_json(t),
        "status": ack_status,
        "note": if ack_status == "loading" {
            "async load on the plugin thread \u{2014} poll chain.list until the row's status is \"ready\""
        } else {
            "script effect installed and audible from the next block"
        },
        "rows": chain_rows(app, t),
        "status_line": app.status,
    });
    if ack_status == "loading" {
        // v108 echo-inventory contract: the started-echo lives in the seam.
        out["loading_note"] = json!(app.vst_note);
    }
    if let Some(a) = ambiguous {
        out["name_match"] = a;
    }
    Ok(out)
}

fn chain_remove(app: &mut App, args: &Value) -> ToolResult {
    let t = want_chain_target(app, args)?;
    let k = args
        .get("slot")
        .and_then(|s| s.as_u64())
        .ok_or_else(|| ToolError::invalid("chain.remove needs an integer \"slot\""))? as usize;
    let n = chain_table(app, t).len();
    if k >= n {
        let who = if t == FX_MASTER {
            "MASTER OUT".to_string()
        } else {
            format!("track {}", t + 1)
        };
        return Err(ToolError::out_of_range(format!(
            "slot {k} \u{2014} the {who} chain has {n} slot(s)"
        )));
    }
    let label = chain_row_label(&chain_table(app, t)[k]);
    app.remove_fx_row(t, k);
    Ok(json!({
        "track": chain_addr_json(t),
        "removed": label,
        "rows": chain_rows(app, t),
        "status": app.status,
    }))
}

// ── assets.* ──────────────────────────────────────────────────────────────

fn assets_list(app: &mut App, _args: &Value) -> ToolResult {
    // v286 (card t_8fc836c2): the refresh moved OFF the UI thread — the
    // old inline rescan walked every rack tree per call; a 16k-file rack
    // made every list call a multi-second freeze (the -32002 report).
    // The snapshot below answers instantly; folders with no job in flight
    // get one started NOW (same refresh frequency as the old inline
    // rescan, worker-side), and the per-rack `indexing` flag tells the
    // agent when the snapshot may be partial and to re-read.
    for fi in 0..app.rack.len() {
        app.rack_index_start(fi, crate::assets::IndexKind::Scan, super::RackIndexEcho::None);
    }
    let racks: Vec<Value> = app
        .rack
        .iter()
        .enumerate()
        .map(|(fi, f)| {
            json!({
                "root": f.path,
                "err": f.err,
                "indexing": app.rack_indexing(fi),
                "files": f.files.iter().map(|rf| json!({
                    "name": rf.name,
                    "dir": rf.dir,
                    "path": rf.path.to_string_lossy(),
                    "kind": if rf.is_midi { "midi" } else if rf.is_auto { "auto" } else { "audio" },
                })).collect::<Vec<_>>(),
            })
        })
        .collect();
    let assets: Vec<Value> = app
        .assets
        .iter()
        .enumerate()
        .map(|(k, a)| {
            json!({
                "asset": k,
                "name": a.name,
                "kind": asset_kind_json(a),
                "path": a.path.to_string_lossy(),
                "samples": a.samples(),
                "dirty": a.dirty,
            })
        })
        .collect();
    Ok(json!({
        "racks": racks,
        "rack_count": racks.len(),
        "assets": assets,
        "asset_count": assets.len(),
        "note": "asset ids are table indices and remap when an asset is removed; \
                 re-read assets.list after every removal; a rack with \
                 \"indexing\": true is mid-scan — its file list may be \
                 partial, re-read after it clears",
    }))
}

fn importable(path: &std::path::Path) -> bool {
    crate::assets::is_audio_file(path)
        || crate::assets::is_midi_file(path)
        || crate::assets::is_auto_file(path)
}

fn assets_import(app: &mut App, args: &Value) -> ToolResult {
    let raw = want_str(args, "path")?;
    let p = std::path::PathBuf::from(raw);
    if !p.exists() {
        return Err(ToolError::invalid(format!(
            "\u{201c}{raw}\u{201d} does not exist"
        )));
    }
    if p.is_dir() {
        // The drop-a-folder seam verbatim: new rack root + index on a
        // worker thread + persist. v286 (card t_8fc836c2): the walk moved
        // OFF the UI thread — a 16k-file import used to freeze the frame
        // loop (and every MCP read riding it) until the scan finished.
        // The ack answers immediately with `indexing: true`; the count
        // grows in the rack as batches land, and the landing echo keeps
        // the historic "rack: added folder X (N file(s))" text.
        let f = crate::assets::RackFolder::new(p.to_string_lossy().into_owned());
        let label = p
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| p.display().to_string());
        let fi = app.rack.len();
        app.rack.push(f);
        app.rack_index_start(
            fi,
            crate::assets::IndexKind::Scan,
            super::RackIndexEcho::Added {
                label: label.clone(),
            },
        );
        let n = app.rack[fi].files.len();
        app.save_config();
        app.status = format!("rack: indexing {label}\u{2026}");
        return Ok(json!({
            "kind": "rack_folder",
            "root": raw,
            "files": n,
            "indexing": true,
            "status": app.status,
        }));
    }
    if !importable(&p) {
        return Err(ToolError::invalid(format!(
            "\u{201c}{}\u{201d} is not an importable type (audio / .mid / .slauto)",
            p.display()
        )));
    }
    // The OS-drop file seam verbatim: ensure_asset decodes + dedups +
    // selects; the source file is only READ.
    let Some(k) = app.ensure_asset(&p) else {
        return Err(ToolError::invalid(format!(
            "could not decode \u{201c}{}\u{201d}",
            p.display()
        )));
    };
    let name = app
        .assets
        .get(k)
        .map(|a| a.name.clone())
        .unwrap_or_default();
    let kind = app.assets.get(k).map(asset_kind_json).unwrap_or("audio");
    app.status = format!("rack: imported {name}");
    // The GUI defers (its next edit persists); an agent call is discrete.
    app.save_config();
    app.push_project();
    Ok(json!({
        "kind": "asset",
        "asset": k,
        "name": name,
        "asset_kind": kind,
        "path": raw,
        "status": app.status,
    }))
}

fn in_rack(app: &App, p: &std::path::Path) -> Option<String> {
    let canon = p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    for f in &app.rack {
        let root = std::path::PathBuf::from(&f.path);
        let rcanon = root.canonicalize().unwrap_or(root);
        if canon.starts_with(&rcanon) {
            return Some(f.path.clone());
        }
    }
    None
}

fn assets_remove(app: &mut App, args: &Value) -> ToolResult {
    if args.get("asset").is_some() {
        let k = args["asset"]
            .as_u64()
            .ok_or_else(|| ToolError::invalid("asset must be an integer table id"))?
            as usize;
        if k >= app.assets.len() {
            return Err(ToolError::out_of_range(format!(
                "asset {k} \u{2014} the table holds {} entries (ids 0..{})",
                app.assets.len(),
                app.assets.len().saturating_sub(1)
            )));
        }
        let name = app.assets[k].name.clone();
        app.remove_asset_at(k); // remaps referencing views (its own contract)
        app.save_config();
        app.status = format!("MCP: removed asset \u{201c}{name}\u{201d}");
        return Ok(json!({
            "table_removal": true,
            "name": name,
            "asset_count": app.assets.len(),
            "status": app.status,
            "note": "asset ids remap \u{2014} re-read assets.list",
        }));
    }
    if let Some(raw) = args.get("path").and_then(|p| p.as_str()) {
        let p = std::path::PathBuf::from(raw);
        if !p.exists() {
            return Err(ToolError::not_found(format!("\u{201c}{raw}\u{201d} does not exist")));
        }
        // THE foreign-file guard: rack_del deletes from disk, so MCP only
        // ever points it inside a scanned rack root.
        let Some(root) = in_rack(app, &p) else {
            let roots: Vec<&str> = app.rack.iter().map(|f| f.path.as_str()).collect();
            return Err(ToolError::invalid(format!(
                "\u{201c}{raw}\u{201d} is not inside a rack folder \u{2014} foreign files \
                 are never deleted. Rack roots: {roots:?}"
            )));
        };
        app.rack_del(&p.to_string_lossy()); // rescan + push_project + echo (its seam)
        app.save_config();
        return Ok(json!({
            "deleted_file": raw,
            "rack_root": root,
            "asset_count": app.assets.len(),
            "status": app.status,
        }));
    }
    Err(ToolError::invalid("assets.remove needs {asset: id} or {path: \"rack file\"}"))
}

fn assets_assign(app: &mut App, args: &Value) -> ToolResult {
    let target = want_str(args, "target")?;
    let t = want_track(app, args)?;
    if args.get("asset").is_some() == args.get("path").is_some() {
        return Err(ToolError::invalid(
            "assets.assign needs EXACTLY ONE source: {asset: id} or {path: \"file\"}",
        ));
    }
    let a = if let Some(id) = args.get("asset").and_then(|a| a.as_u64()) {
        if id as usize >= app.assets.len() {
            return Err(ToolError::out_of_range(format!(
                "asset {id} \u{2014} the table holds {} entries",
                app.assets.len()
            )));
        }
        id as usize
    } else {
        let raw = want_str(args, "path")?;
        let p = std::path::PathBuf::from(raw);
        if !p.exists() {
            return Err(ToolError::invalid(format!("\u{201c}{raw}\u{201d} does not exist")));
        }
        if !importable(&p) {
            return Err(ToolError::invalid(format!(
                "\u{201c}{}\u{201d} is not an importable type (audio / .mid / .slauto)",
                p.display()
            )));
        }
        app.ensure_asset(&p)
            .ok_or_else(|| ToolError::invalid(format!("could not decode \u{201c}{raw}\u{201d}")))?
    };
    let asset_name = app
        .assets
        .get(a)
        .map(|x| x.name.clone())
        .unwrap_or_default();
    let is_audio = !app.assets[a].is_midi() && !app.assets[a].is_auto();
    let mut out = json!({"target": target, "track": t, "asset": a, "name": asset_name});
    match target {
        "sampler" => {
            if !is_audio {
                return Err(ToolError::wrong_kind(format!(
                    "\u{201c}{asset_name}\u{201d} is not an audio asset"
                )));
            }
            let scripted = app
                .track_synth_inst
                .get(t)
                .and_then(|o| o.as_ref())
                .is_some_and(|h| matches!(&**h, crate::audio::SynthHandle::Script(_)));
            if !scripted {
                return Err(ToolError::wrong_kind(format!(
                    "track {} has no script synth bound \u{2014} the sampler assignment \
                     needs the sampler/drum script synth (bind it with instrument.bind)",
                    t + 1
                )));
            }
            app.sampler_set_asset(t, a);
            app.status = format!("MCP: {} sampler -> \u{201c}{asset_name}\u{201d}", app.trk_phrase(t));
            out["slot0_asset"] = json!(app
                .sampler_maps
                .get(t)
                .and_then(|m| m.as_ref())
                .and_then(|m| m.slots.first())
                .map(|s| s.asset.clone()));
            // The LIVE synth param the seam wrote (source of truth when no
            // key-map was opened yet — the legacy-single-asset route).
            out["synth_param0"] = app
                .track_synth_inst
                .get(t)
                .and_then(|h| h.as_ref())
                .map(|h| match &**h {
                    crate::audio::SynthHandle::Script(i) => {
                        json!(i.values().first().copied())
                    }
                    crate::audio::SynthHandle::Vst(_) => Value::Null,
                })
                .unwrap_or(Value::Null);
        }
        "keymap" => {
            if !is_audio {
                return Err(ToolError::wrong_kind(format!(
                    "\u{201c}{asset_name}\u{201d} is not an audio asset"
                )));
            }
            // The key-map window's \u{201c}no samples mapped\u{201d} drop zone verbatim:
            // first layer at C3 (sampler_map_drop_asset seeds the map,
            // refuses non-audio itself, pushes to the live synth, persists).
            app.sampler_map_drop_asset(t, SmapDrop::Empty, a);
            out["slots"] = json!(app
                .sampler_maps
                .get(t)
                .and_then(|m| m.as_ref())
                .map(|m| m.slots.len()));
        }
        "pad" => {
            let p = args
                .get("pad")
                .and_then(|p| p.as_u64())
                .ok_or_else(|| ToolError::invalid("target=pad needs an integer \"pad\""))?
                as usize;
            if p >= app.kit(t).len() {
                return Err(ToolError::out_of_range(format!(
                    "pad {p} \u{2014} track {}'s kit has {} pad(s)",
                    t + 1,
                    app.kit(t).len()
                )));
            }
            if !is_audio {
                return Err(ToolError::wrong_kind(format!(
                    "\u{201c}{asset_name}\u{201d} is not an audio asset"
                )));
            }
            let src = app.assets[a].path.clone();
            // The pad-row OS-drop flow
            // (kit take-put, ensure_rows, persist, echo).
            let mut kit = std::mem::take(app.kit_mut(t));
            let ok = app.assign_pad_file(&mut kit, p, &src).is_some();
            *app.kit_mut(t) = kit;
            if !ok {
                return Err(ToolError::wrong_kind(format!(
                    "pad {} of track {} refused \u{201c}{asset_name}\u{201d}",
                    p + 1,
                    t + 1
                )));
            }
            app.drum.ensure_rows(app.kit(t).len());
            app.save_config();
            app.status = format!("MCP: drum kit {} pad {} -> \u{201c}{asset_name}\u{201d}", app.trk_phrase(t), p + 1);
            out["pad"] = json!(p);
            out["pad_asset_path"] = json!(app.kit(t)[p].asset_path.clone());
        }
        "channel" => {
            let lane = args.get("lane").and_then(|l| l.as_u64()).unwrap_or(0) as usize;
            let pos = args.get("pos").and_then(|p| p.as_u64()).unwrap_or(0);
            if app.arr.tracks.get(t).is_none() {
                return Err(ToolError::out_of_range(format!(
                    "track {t} has no arrange row yet"
                )));
            }
            // The lane-strip rack-drop contract (27049+): insert, select,
            // persist, echo — only the pointer-snapped pos becomes an
            // explicit sample position.
            let nc = app.new_clip(a as u32, pos);
            app.arr.insert(t, lane, nc);
            let li = app.arr.tracks[t].lanes[lane].clips.len() - 1;
            app.select_one((t, lane, li));
            app.push_project();
            app.status = format!(
                "MCP: clip placed on {} \u{b7} {}",
                app.trk_phrase(t),
                if lane == 0 { "track" } else { "child lane" }
            );
            out["lane"] = json!(lane);
            out["clip"] = json!({"slot": li, "pos": pos, "asset": a});
        }
        other => {
            return Err(ToolError::invalid(format!(
                "unknown assign target \"{other}\" \u{2014} valid: sampler, keymap, pad, channel"
            )));
        }
    }
    out["status"] = json!(app.status);
    Ok(out)
}
