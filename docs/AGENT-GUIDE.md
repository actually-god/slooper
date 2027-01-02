# AGENT-GUIDE — slooper for AI agents & automation

Machine-readable orientation for agents asked to install, use, build, or
extend this repo. Humans: see [../README.md](../README.md),
[INSTALL.md](INSTALL.md), [USAGE.md](USAGE.md), [PLUGINS.md](PLUGINS.md).
(This file follows the `AGENTS.md` convention; there is deliberately no
root `AGENTS.md` file — if your tooling requires one, point it at
`docs/AGENT-GUIDE.md`.)

## What this is

- **slooper**: a small clip-based **DAW** for **Linux + Windows** — Rust,
  egui/eframe GUI; Linux audio over JACK (PipeWire's JACK shim or jack2),
  Windows audio over native **WASAPI** (no bridge). One crate, OS seams
  behind `paths.rs` / `audio/` / `vstedit/`; CI builds + tests both OSes.
- up to 128 tracks (`MAX_LOOPS`; the count is a setting, default 16) on one global, draggable playhead over a
  metronome-defined bar grid; asset-rack drag & drop; additive child lanes;
  audio takes **and MIDI takes (MREC)** → asset + auto-placed clip; clip
  edge trimming (cut / silent extension); a full piano-roll editor;
  per-track **synths** (bundled modelled piano, sampler script, scanned VSTi);
  one **mixer chain** per track mixing runtime-compiled Rust effect scripts
  with binary **VST2/VST3 plugins**; group editing + clipboard;
  metronome-based quantize/trim; `.slooper` project files; MIDI + keyboard
  binding; WAV/FLAC/MP3/OGG export incl. current-selection export;
  23 bundled effect scripts, mono and stereo (docs/EFFECT-SUITE.md); MPE;
  automation sources; preview bounce + loop record; dock/float window
  system with layout templates; MASTER OUT meters + LUFS + spectrum.
  (v0.1's loop-pedal model — per-loop buffers, overdub,
  independent/dependent modes — was replaced in v0.2.)
- License: **MIT** ([../LICENSE](../LICENSE)). Upstream:
  `https://github.com/actually-god/slooper` (branch `main`, releases are
  semver tags `v<X.Y.Z>`; version of record is `version` in `Cargo.toml`).

## Install (headless-safe summary)

```sh
# Arch: the AUR package (slooper) is PENDING PUBLICATION — do not script
# a `yay -S` against it yet; use the source build below (see INSTALL.md).

# Any distro: needs stable Rust, cargo, pkgconf, JACK headers (see INSTALL.md)
cargo build --release && ./target/release/slooper
```

The app connects to JACK with `NO_START` — it never spawns a server; a running PipeWire/jack2 is required, or it logs an error and idles.
  (Windows uses native WASAPI and needs no JACK.) GUI needs a
display (X11 or Wayland); native VST2 plugin editor windows additionally
require an X11 display (XWayland counts).

## Repository layout

```
src/            application source (Rust 2021 edition)
  main.rs         entry point, window setup
  lib.rs          crate root (pub mods)
  readme.rs       README human-header immutability guard (invariant #11:
                  golden copy src/readme_human_header.golden.md + pin)
  audio/mod.rs    backend-neutral realtime DAW engine (Cmd/Evt channels);
                  the RT core is Proc::process_block (W4) — every audio
                  backend calls exactly that per block (jack: Linux,
                  wasapi: Windows); clip-lane mixing, take recording
                  (Evt::Take handshake), global transport/seek/loop-wrap,
                  metronome, per-track synth + chain playback, stereo buses
                  with per-track equal-power pan + per-output L/R routing,
                  offline renders
  audio/jack.rs   Linux shim: JACK/PipeWire-JACK client (NO_START)
  audio/wasapi.rs Windows shim: WASAPI shared-mode, event-driven
  audio/routing.rs
                  v186 (MIX-RT-1): the track-routing graph core — per-track
                  multi-destination edges fed by the mono pre-chain,
                  post-trim tap (design authority: docs/MIXER-ROUTING.md,
                  § 4 as amended by v253)
  audio/bent_note.rs
                  v1930: one bent note rendered offline on a private plugin
                  copy, without the pitch wheel (not connected yet; steps in
                  docs/PITCH-BEND-DESIGN.md). v1950: `Shifter::pick` chooses per
                  patch between tape and audio/voice_shift.rs, which keeps
                  the vowel
  arrange.rs      arrangement model: tracks → lanes → clips
                  (asset id + start sample + `cut` trim offset + `play_len`
                  — `play_len > avail` renders a silent extension;
                  v2960 `stretch` — an exact timeline:source ratio per
                  clip. `cut` counts source samples, every other length
                  timeline samples; convert with `Stretch::to_source` /
                  `to_timeline`, and bound a 1:1 read with `read_end`.
                  v3710: Alt at the press of an edge drag sets it
                  (`ClipResize::stretch0`, `apply_clip_edge`).
                  MIDI events get their time from `TickCtx::place` /
                  `place_note` in tempo.rs, never from ticks directly);
                  insert/move/remove, snap, edge-trim math, auto child-lane
                  on overlap, lane removal rules. v3060: `auto_fades`
                  derives the automatic crossfades of a track on demand,
                  a stored `fade_in` / `fade_out` multiplies them; `Clip::spill`
                  marks a clip that only sits on a child lane because
                  `place_auto` found the base lane busy. v3290: playback
                  (`xf_table`), exports and merge (`ClipXfTable::track` in
                  audio/mod.rs) all take their crossfades from `auto_pairs`;
                  v3600: so do the lines on the clips (ui/xfade_view.rs),
                  through `Engine::played_pairs`, which adds the tempo warp
  assets.rs       asset rack store: folder scan (audio + .mid), take WAVs
                  into the primary folder, name resolution
  midipat.rs      SMF format-0 MIDI pattern model (PPQ 480; notes with
                  channel pressure, CC, channel pressure; v42/MPE adds
                  14-bit pitch-bend + per-note aftertouch lanes, read +
                  write; pattern length survives via a private text meta)
  ffiguard.rs     C++ exception firewall wrapped around every call into a
                  plugin library (the fg_try_call shim in src/ffiguard/
                  *.cpp, compiled by build.rs via cc): a yabridge/C++
                  throw on the RT, GUI, editor-pump, probe or drop path
                  becomes an Err (and a parked, bypassed entry) instead
                  of std::terminate. Requires release panic = "unwind";
                  the release pins in ffiguard::tests verify the round
                  trip — switching back to panic = "abort" makes them
                  abort, loudly.
  synth.rs        scripted synth plugins (rust-script): ABI v1 + optional v2/v3
                companion tables (bend; poly_at) + host
                  vtable, global-Mutex compile cache, bundled piano (modelled
                  strings, no samples) + sampler seeded/updated-in-place in the
                  synths folder (SLOOPER_SYNTHS_DIR override)
  synth_api.rs    the synth-script ABI contract — the ONE copy lives in
                  synths/ (compiled via #[path] + embedded via include_str!
                  from there; v149 single source, never recreate a src/ twin)
  scriptbuild.rs  v248: shared build machinery for the bundled script
                  compilations (fx effects + synth instruments compile in
                  parallel on a cold tree)
  vsthost.rs      VST2/VST3 hosting: folder scan, block-based processing
                  (live RT 512-block queue + offline renders), parameter
                  relay via generation counter (VST2 via the patched
                  vendor/vst2 crate, VST3 via vst3-host; plugin libraries
                  are NEVER dlclosed)
  claphost.rs     CLAP 1.2 hosting (v34): hand-written binding to the
                  vendored headers in vendor/clap-headers; same never-dlclose
                  + shared-GUI-thread rules as the VST hosts
  automation.rs   automation sources (LFO / step / curve) bound to any
                  plugin param, synth param, mixer or FX control;
                  v2950: `Automation::extended` gives a curve more time
                  (a clip longer than its curve repeats it instead).
                  `Automation::in_clip` is the one clip-time rule (playback +
                  export): v3090 reads a stretched clip's curve slower or
                  faster; it never edits the shared nodes or length.
                  v3460: change an asset's curve through `Asset::set_curve`
                  (arranger: `App::edit_asset_curve`), never in place: it
                  makes a library curve the project's own and marks it unsaved
  sample_edit.rs  "Edit sample" backend (v50): reverse/ping-pong/fades/
                  pitch/bend/stretch as non-destructive per-asset edits
                  v3080 `stretch_to` bakes one stretched CLIP. The audio
                  mixers never see a clip stretch: `derive_stretch` in
                  audio/mod.rs swaps those clips for plain buffers on
                  project publish and export prepare, off the RT thread
  meter.rs        peak/RMS meters + BS.1770-4 loudness + STFT spectrum
                  (feeds the MASTER OUT window)
  wake.rs         v251: the ONE seam background threads use to wake the egui
                  frame loop (replaced the unconditional 10 Hz repaint
                  heartbeat; the paint-tier decisions read its pings).
                  v269 (card t_b00ed840, user directive 2026-12-04): the
                  FOCUSED window OVERRULES the v251 idle backstop — the GUI
                  framerate must NOT depend on how many pixels are actually
                  changing. The quiet focused UI crawled at ~1 fps (the 1 s
                  pacer); mouse movement only masked it — winit input events
                  wake the loop regardless of the tier. Paint-tier law (`paint_tier_ms`, src/ui.rs; the v269_ pins hold this table; docs are law):
                    focused Some(true), any scene -> PAINT_MS_ACTIVE 20 ms (~50 fps) ALWAYS
                    focused Some(false) + alive -> PAINT_MS_BG 50 ms (~20 fps)
                    focused Some(false) + quiet -> PAINT_MS_IDLE 1000 ms (v251 CPU goal)
                    focus None (not yet plumbed) -> v251 semantics: active -> 20 ms, else 1000 ms
                  "alive" = transport/preview/audition/rec, RT audio-activity
                  bumps, open plugin editors, or the 1500 ms post-activity
                  tail; "scene_live" = master peak > 1e-4. The unfocused
                  tiers are byte-identical to v257 (card t_554e161c); the
                  v251 CPU goal survives for the unfocused/unknown-focus
                  tiers.
  frametime.rs    v258: opt-in inter-frame time recorder (SLOOPER_FRAMELOG)
                  — the GUI stutter measurement seam
  crash.rs        Windows crash reporting: minidump + in-app report window
  vstedit/        VST2 + VST3 editor hosting, OS seam (W8a): mod.rs wires
                  cfg(unix)=x11.rs (the shipped X11 plug/replug container,
                  frozen) and cfg(windows)=win32.rs (top-level container
                  window per editor: effEditOpen/attached(HWND), message
                  pump on the vst2-gui thread, WM_CLOSE protocol, sentinel
                  paint verification, WM_GETMINMAXINFO fixed pin). Both
                  twins expose one surface (seam pins `w8_*` guard it);
                  VST3 attaches to the sounding instance (LiveEditor, v1530);
                  W12c DPI rule: the plugin's effEditRect is PHYSICAL px
                  kept 1:1 by the container at any scale; the egui chrome
                  reserves px / live pixels_per_point (pure helper
                  `editor_slot_points` in mod.rs — never treat plugin px
                  as logical points); see PLUGINS.md
  project.rs      `.slooper` save format (versioned JSON), projects-dir
                  listing, audio re-resolution by file name
  audio_io.rs     import (symphonia: wav/mp3/ogg/flac/m4a/aac/aiff…) +
                  export (WAV/FLAC native; MP3/OGG shell out to ffmpeg)
  config.rs       JSON persistence: config from paths::config_dir()/config.json
                  (rack folders, projects dir, quantize/snap, mixer,
                  `track_chain` + `track_synth`(+params), `vst_dirs`,
                  `n_tracks`, shortcut + MIDI tables + `midi_axis` cal)
  backend.rs      audio-backend contract (W4): BlockIo slot buffers + the
                  per-block rules every backend shim must follow; the RT
                  entry point itself is `Proc::process_block` (audio/mod.rs)
  paths.rs        SINGLE source of base dirs (W2): config_dir()/data_dir()/
                  cache_home() — XDG+HOME on Linux, %APPDATA%/%LOCALAPPDATA%
                  on Windows, SLOOPER_DATA_DIR/SLOOPER_CONFIG_DIR override;
                  never memoized (tests swap HOME/XDG mid-suite). A test
                  binary that resolves the launch account's data/config
                  folder gets a temp one instead (test_sandbox.rs), so
                  unsandboxed tests cannot rewrite installed scripts. Also the
                  target-suffix helpers dylib_ext()/build_sidecar() (W3) —
                  fx.rs/synth.rs never hardcode `.so` for build artifacts
  fx.rs           effects scan/compile/cache/load, ABI validation, chains,
                  hand-rolled user-preset JSON. Unit tests share compiled
                  effects (fx/shared_builds.rs); a test ABOUT compiling
                  opens its registry with `.real_builds()`
  fxgui.rs        child editor windows (auto sliders or scripted GUIs)
  kit.rs          v54 design tokens — the single source for CHROME colors
                  (ACCENT, EDGE, KIT_BG, text/edge tokens; `Kit::of` gives
                  a surface the theme's set): never hand-write an accent
                  RGB again, import it from here. Data palettes (clip/note/
                  grid colors) deliberately live with their owning painter —
                  they encode meaning, not theme. Also the shared menu
                  bodies: `scrolled` (every menu) and `searchable` (v2970:
                  the search box of a dropdown that lists choices).
  theme/          v302 (THEME-2) the custom-theme ENGINE: `jsonc.rs` (position-
                  carrying JSONC parser), `expr.rs` (pure expression language),
                  `schema.rs` (TOKENS/SURFACES tables = single source of the
                  contract), `mod.rs` (resolver under catch_unwind, folder
                  scan/seed, registry global, `ThemeState` apply seam: snapshot
                  → patch → restore). Spec: docs/THEMING-DESIGN.md; author
                  contract: themes/theme_schema.jsonc. `kit::Palette` +
                  `Palette::BUILTIN` (built FROM the consts) is the overlay
                  base — painters read `kit::active_palette()` (THEME-3).
                  THEME-7 (v331) adds the T4 custom-element layer: declarative
                  `overlay` primitives + `skins` recipes (src/theme/overlay.rs —
                  resolver, view-model snapshot, paint pass under catch_unwind,
                  theme-scoped PNG assets); anchors bind live recorded rects
                  (MixGeom), the pass is paint-tier (never request_repaint).
                  THEME-4 bundles the `minimal` theme; THEME-5 is the author
                  guide docs/THEMING.md (pin: v315_theming_guide_*).
  presetbar.rs    v77 ONE preset/persistence bar shared by the five preset
                  surfaces (hosted plugin params, sampler key map, track
                  templates, script-synth sliders, drum kits): a surface
                  supplies a `PresetBarSpec` + cached list and gets back a
                  `PresetBarAction` it executes itself (deferred-action
                  pattern — never here); `PresetStore` parameterizes
                  storage, `sanitize()` is this module's traversal-safe
                  sanitizer. Effect/automation presets keep the INTENTIONAL
                  lenient `fx::sanitize_preset_name` fork (v142 note).
  midi.rs         MIDI message parsing, MidiBind matching, MidiAction
                  table, keyboard-shortcut layout migration (v0.1 → v0.2)
  midiin.rs       W9 Windows MIDI bus: lock-free MPMC event ring (WinMM
                  callback threads push WITH their µs timestamps, WASAPI
                  RT loop drains into process_block) + label dedupe /
                  selection math + W12b spread(): batch-relative stamp ->
                  sub-block frame offsets (anchor = block start, wrap-safe
                  u32-ms deltas, honest block-start fallback for unstamped
                  drivers). Linux never builds the WinMM side — the
                  ring itself is OS-neutral so every w9/w12b pin runs
                  everywhere.
  mcp/            built-in MCP server (v107, docs/MCP-DESIGN.md): mod.rs
                  lifecycle (hot start/stop from the frame loop, endpoint
                  file, token), http.rs (loopback HTTP gate: Host/Origin/
                  token), rpc.rs (JSON-RPC dispatcher + error taxonomy),
                  tools.rs (global tool registry — MCP-02..05 register
                  via install_all seams, read-only latch is flag-declared,
                  never name-parsed), bridge.rs (`--mcp-bridge` stdio
                  shim). UI pumps requests; execution is UI-thread only. The
                  sibling MCP families live at their own paths and keep
                  their own entries below: `mcp_settings/` (v108),
                  `mcp_plugins/` (v128), `ui/mcp_mixer.rs` (v110),
                  `ui/mcp_windows.rs` (v111), `ui/mcp_transport.rs` (v290:
                  `transport.*` + `project.*`), `ui/mcp_clips.rs` (v291:
                  `clips.*` — rides the extracted grid seams
                  `delete_clips` / `split_clips_at` / `apply_clip_edge`),
                  `ui/mcp_export.rs` (v293: `export.*` — async job over
                  `do_export`, state in `App::export_job`),
                  `ui/mcp_automation.rs` (v293: `automation.*` — rides
                  `create_auto_asset_at` / `write_auto_asset_over` /
                  `toggle_auto_rec`), `ui/mcp_bindings.rs` (v293:
                  `bindings.*` — rides `commit_midi_bind` /
                  `clear_midi_bind`) — all speak this registry's
                  UI-thread, observed-then-ack contract.
  mcp_settings/   v108/MCP-02: `settings.list/get/set` over Config serde
                  reflection — the config snapshot IS the field list (a
                  new `Config` field appears automatically; the
                  completeness pins fail until it is classified Live or
                  Restart). Live tier applies through the GUI's own
                  setter seams; Restart tier persists to config.json +
                  `App::mcp_cfg_pending` overlay (re-applied across
                  saves). Validation = full `from_value::<Config>`
                  round-trip: a refusal changes nothing.
  mcp_plugins/    v128/MCP-05: `plugins.*`/`plugin.*`/`sampler.*`/
                  `drum.*`/`midi.*` for the NATIVE (bundled script)
                  plugin instances only, over the ui.rs `mcp05_*` seams;
                  values speak the param's declared desc-range currency
                  (every schema carries min/max/unit/step/labels).
                  Hosted VST/CLAP answer `wrong_kind` — their editors
                  own their parameters.
  ui/mcp_instrument.rs
                  v315 (card t_3b5e2c10): `instrument.list/bind/unbind`
                  — the ♪ synth picker as MCP: bind a script synth stem
                  or scanned plugin instrument to a track through the
                  picker's own seam (`set_track_synth_stem_opt`, whose
                  auto-GUI flag the GUI click sets true and the tool
                  false). Hosted loads stay async (loading -> ready);
                  re-binding the active instrument is a no-op.
  audio/rt_recovery.rs
                  W12a pure recovery table: the WASAPI RT thread classifies
                  its own death (none/stream/device-invalidated), the idle
                  hook asks plan() whether to auto-re-Apply, announce a
                  vanished device, or give up (bounded budget). Pure +
                  OS-neutral so the Linux suite pins the whole table.
  ports.rs        JACK port enumeration helpers
  quantize.rs     metronome grid math, content quantize, silence trim,
                  zero-crossing refinement + seam crossfade
  tune.rs         v164: arbitrary N-EDO tuning core — one primitive maps a
                  physical MIDI key to a sounding pitch (EDO key labels,
                  per-note pitch-curve math ride it)
  xfcurve.rs      v188 (SAMP-XF-1): sampler crossfade-curve model — the
                  host-side source of truth for crossfade weight pairs
                  (design authority: docs/SAMPLER-XFADE.md)
  samples808.rs   bundled TR-808 pack: WAVs embedded via include_bytes!,
                  seeded to $XDG_DATA_HOME/slooper/samples/808 on startup
                  (size-compare, so deletions self-heal); default rack folder
  ui.rs           the whole egui app (top bar transport, asset rack, grid
                  toolbar with loop/snap/♫ Piano roll controls, seamless
                  per-track lane blocks + ruler + loop handles + playhead
                  scrub + clip edge drag, Mixer dock aligned per track
                  (strips, MIXER CHAIN window, synth bindings, VST plugin
                  picker), group selection + clipboard, piano-roll window,
                  settings, project prompt/browser, export, MIDI monitor)
  ui/             child modules of the `ui` mod (ui.rs + ui/ dir):
  ui/auto_inner.rs
                  v2770: the automation manager's body (`App::auto_inner`):
                  target picker, config rows, curve canvas and node gestures;
                  the window, focus and saving stay in ui.rs (`auto_pass`,
                  `auto_scrolled`)
  ui/drum_grid.rs
                  v3640: the drum machine's step surface (`App::drum_grid`):
                  pad names, beat groups, velocity bars, step cursor and step
                  edits, and the pad controls (`pad_name_box`,
                  `pad_sound_rows`, `pad_velocity`, `pad_mute`, v3940;
                  `pad_preview`, v4090) that
                  the kit in the synth window uses too. The local preview clock (v3870) advances on UI time;
                  `drum_win_body` in ui.rs reads the edited column and sends
                  one mixed preview. Only `drum_commit` stamps clips.
  ui/drum_paint.rs
                  v3750: paint and erase strokes on that grid, and
                  `App::drum_edit`, the one way to change its steps (records
                  the undo step; docs/UNDO-DESIGN.md "Drum grid")
  ui/roll_body.rs
                  v2750: the piano roll's body (`App::roll_body`): toolbar,
                  keys, note grid, lanes and their gestures; the window, focus
                  and saving stay in ui.rs (`roll_pass`, `roll_inner`)
  ui/pitch_stroke.rs
                  v3010: one freehand pitch stroke on a note, from the pen's
                  samples to the note's new curve (only its range changes)
  ui/sample_edit_window.rs
                  v2760: the "Edit sample" window (`App::sample_edit_window`):
                  canvas, trim and fade handles, controls; opening, commits
                  and confirms stay in ui.rs (`se_commit`)
  ui/ui_source.rs
                  v2750, tests only: `ui_src()` is the ui.rs text that source
                  pins scan, moved renderers put back in place. Scan it, not
                  `include_str!("ui.rs")`
  ui/chain_edits.rs
                  v2170: add / remove / move / mute of an effect slot and
                  their undo; reads a removed plugin's settings and reopens
                  it on worker threads (docs/UNDO-DESIGN.md "Effect chains")
  ui/fx_editors.rs
                  v2520: the open built-in effect editors, one per chain
                  slot: find, close, bring to front, place, follow chain edits
  ui/synth_windows.rs
                  v2630: the open windows of built-in synths, one per track:
                  open, close, preset names and lists, target of a dropped file
  ui/instrument_output.rs
                  v2710: the live output plots of each synth window and of the
                  drum machine; audio/synth_output.rs has a tap for every track,
                  open only while its window paints the plots
  audio/bus_waveform.rs
                  v2950: what leaves each track (after effects, gain, pan and
                  mute, before the master) as min/max columns of 256 frames.
                  `set_bus_waveform_tracks` picks the tracks to record,
                  `bus_waveform` copies the newest columns
  ui/sampler_windows.rs
                  v2660: what one sampler window owns: selected layer, name
                  boxes, and the notes its keys preview
  ui/bus_view.rs
                  v3590: a read-only track shows its live output (the v2950
                  columns) across its lanes. Paint only: the lanes and clips
                  keep their places and can still be selected
  ui/track_guard.rs
                  v3520: a read-only track keeps its clips and lanes. Every
                  path that writes clips asks `refuse_read_only` (MCP:
                  `mcp_clips::writable`); `v3520_every_clip_writer_asks_the_guard`
                  fails on a new one that does not
  ui/script_action.rs
                  v3580: "run script file": pick, dry-run, ask, then run a
                  `.slscript` on its own thread, one call per frame
                  (docs/SCRIPTING-DESIGN.md §11)
  ui/user_scripts.rs
                  v3600: scripts the user added as actions: the saved list,
                  their keys, their Settings rows (§11.1). Check a new key
                  against `App::bound_keys`, which has theirs too
  ui/instrument_undo.rs
                  v2430: Ctrl+Z for choosing, swapping and removing a track's
                  instrument (docs/UNDO-DESIGN.md "Track instruments")
  ui/params_windows.rs
                  v2670: the open PARAMETERS windows of hosted plugins, one
                  per plugin: open, close, typed text, preset and program lists
  ui/chain_windows.rs
                  v2700: the open FX chain windows, one per track and one for
                  MASTER: open, close, the note of each
  ui/template_undo.rs
                  v2440: loading a track template and its undo
                  (docs/UNDO-DESIGN.md "Track templates")
  ui/param_history.rs
                  v2180/v2270: Ctrl+Z for plugin parameters, built-in and
                  hosted; edits made in a plugin's own window are found by
                  vstedit/knobs.rs (docs/UNDO-DESIGN.md "Hosted plugins")
  ui/mixer_undo.rs v2200: Ctrl+Z for mixer controls; user seams wrap their
                  setter call in `App::mix_edit`, MIDI/automation do not
  ui/auto_history.rs
                  v2490: Ctrl+Z for automation curves, in the editor and after
                  saving (docs/UNDO-DESIGN.md "Automation curves"); v3500: the
                  longer curve when a clip's right edge is dragged past its end
  ui/tempo_undo.rs v2450: Ctrl+Z for the first section's tempo; user seams call
                  `App::tempo_edit` (docs/UNDO-DESIGN.md "Tempo")
  ui/sample_undo.rs
                  v2560: Ctrl+Z for sample-editor settings; `se_commit_now` and
                  apply-to-all record them (docs/UNDO-DESIGN.md "Sample settings")
  ui/sample_header_tools/fade_curves.rs
                  v2640: fade curves saved by name, one JSON file each in
                  `<data>/fade curves/`, and their part of the curve menu
  ui/mcp_mixer.rs v110/MCP-04: `mixer.*`/`chain.*`/`assets.*` — a child
                  module of `ui` on purpose: every write rides the exact
                  setter seams the mouse path uses (`set_trk_vol/gain/
                  pan/color`, the v110 `set_master_midi`/`set_sc_send_mask`
                  homes, chain add/remove, rack + drop-assignment seams);
                  v292 adds the strip gates as mixer.set controls + row
                  fields (solo/mute/arm ride `set_track_solo`/
                  `set_track_on`/`toggle_record_all` — the buttons' own
                  seams). MIDI-range int units (vol 0=-inf/115=0 dB),
                  observed-then-ack + status echo. `tests.rs` drives the
                  real dispatcher.
  ui/mcp_windows.rs
                  v111/MCP-03: the `windows.*` family — stable machine
                  ids (four primaries by `PrimKind`, dynamic windows by
                  `DynKind::key()` + `params:` extensions; roster indices
                  never surface), open/close/move/resize/dock/undock +
                  named layout save/restore via the WinLayout config
                  table; native plugin editor windows are list/close-only
                  (opening stays a crash-guarded GUI action); every ack
                  echoes post-change geometry.
  ui/coverage_audit.rs
                  v173 (TS-027): whole-program hover + status-echo
                  invariant harness (the program-wide coverage scan the
                  narrow per-surface audits could not make)
  ui/design_audit.rs
                  v176 (ts-028): the design-language tripwire — a NEW
                  literal color, numeric geometry const, or forked row
                  painter fails CI until migrated to its token home
synths/         bundled synth scripts (piano, sampler, drums, granular,
                pad, fm, additive, pluck, tri_osc — 9 scripts, all seeded
                + updated in place)
                + synth_api.rs
                + THIRD-PARTY-NOTICES.md (piano model + font credits; ships
                in every release artifact)
effects/        effect-script authoring kit: template.rs (start here),
                effect_api.rs (ABI) + the bundled native suite
                (docs/EFFECT-SUITE.md is the roster: 23 shipping effects)
vendor/vst2/    in-tree patched VST2 crate (see VENDOR-NOTES.md; keep the
                entry-name + chunk patches when vendoring anything newer)
vendor/winit/, vendor/smithay-clipboard/
                patched window and Wayland clipboard crates; they share one
                data device (see the VENDOR-NOTES.md of each)
examples/       live dev probes run via `cargo run --example <name>`.
                ROSTER — every file in examples/ MUST appear here AND be
                named (`examples/<stem>`) from src/tests/docs/scripts:
                the guard pin v144_examples_all_referenced enforces it.
                v144 pruned 13 zero-ref vNN-era probes (midi_tester,
                ports, oracle.c, v16_open/v16_scan/v17_appflow/
                v17_synth probes, v20_desc_dump, v22_chunk_probe,
                v33_midi_soak, vst_perf_probe, vst_pump_probe,
                sinco_emu) — recoverable from git history if ever
                wanted again; lore lives in the skill references.
                  examples/editor_smoke    VST2 editor paints (X11 smoke)
                  examples/plugin_audit    all plugins audibly alive
                  examples/v266_remove_midopen
                                  v266 loader-seam repro rig: remove an FX
                                  row while its plugin is still opening
                  examples/plugin_one      one plugin per child process
                  examples/plugin_sustain  long-note sustain host path
                  examples/audit_note_hold v192 note-hold/coupling sweep rig
                  examples/v20_chunkdiff   chunk save/restore round-trip
                  examples/v23_sweep       per-plugin full-surface sweep
                  examples/v33_load_probe  plugin open-path timing
                  examples/alv_editor_live editor-during-RT crash repro
                  examples/mcp_tool_dump   live MCP table -> docs/MCP.md
                  examples/v165_bend_probe v165 bend-audibility audio arbiter
                  examples/latency_probe   v281 latency audit rig (two-client
                                  impulse loopback; methodology of docs/LATENCY.md)
                  examples/scripts/        NOT probes: five runnable .slscript
                                  automation scripts (mixer, sections, clip
                                  arrange, automation lane, export stems);
                                  pin v426 in src/mcp/script/tests.rs runs
                                  every file in the dir (header, tool names)
tests/e2e.rs    end-to-end tests that drive a LIVE JACK server
tests/packaging.sh  packaging regression test (checks packaging/aur/PKGBUILD)
packaging/      aur/PKGBUILD (Arch recipe), slooper.nsi (Windows installer)
assets/icons/   hicolor PNGs, 16-256px, installed by the Linux packages
                (simplified art up to 48px)
assets/icon.png 256x256 app icon (artist-made — see the README
                human header)
assets/edo-fonts/24edo-standard/  v336 bundled 24-EDO notation pack:
                pack.toml + OFL.txt + edo-accidentals.otf (Bravura subset,
                renamed per OFL §3). Embedded in the binary (src/tune.rs
                BUNDLED_*), boot-seeded into <data_dir>/edo-fonts (stamped =
                ours, refreshed on content diff; unstamped = user's, never
                touched) and bound to 24-EDO by default. Shipping it = packaging
                obligation: OFL.txt must travel with the font.
slooper.desktop  freedesktop menu entry
docs/           INSTALL.md, USAGE.md, PLUGINS.md, EFFECT-SUITE.md,
                SIDECHAIN.md, SAMPLER-PITCH.md, MCP.md (human docs),
                LATENCY.md (the v281 latency audit: budget + rig),
                MCP-DESIGN.md (the MCP series design spine),
                UNDO-DESIGN.md (undo/redo: one history of snapshots + edits,
                how to make a control undoable, scope, bound),
                PITCH-BEND-DESIGN.md (drawn pitch curves without the plugin's
                wheel: design, probe results and what is built so far),
                MIXER-ROUTING.md / SAMPLER-XFADE.md / INTER-INSTANCE.md
                (series design spines — binding law for their card series;
                INTER-INSTANCE = the multi-instance routing-graph series),
                THEMING.md = the custom-theme AUTHOR guide (tokens, surfaces,
                error catalogue, cookbook), THEMING-DESIGN.md = the design
                spine (THEME-1..5: declarative JSONC themes, law-bound tiers),
                themes/minimal.md = the bundled example theme's ledger,
                WINDOWS-PORT.md (the W-series port log), host-notes.md
                (maintainer-machine plugin lore — NOT user docs), this file.
                Tutorials live in the GitHub wiki
```

## Build & test commands

| Command | Notes |
| --- | --- |
| `cargo build --release` | release profile: LTO + `panic = "unwind"` (real unwind tables are load-bearing — the plugin FFI firewall catches C++ throws through Rust frames; see the `ffiguard.rs` entry above); ~26 MB binary |
| `scripts/test-quick.sh` | **dev-loop gate (tier 1, ~minutes):** fast lib pins (everything NOT `#[ignore = "slow-tier: …"]` and NOT in `scripts/quick-skip.txt`, the ≥ 1 s pins; `SLOOPER_QUICK_ALL=1` includes them) + gnullvm clippy + native clippy-zero. Single process on purpose (shared 16 GiB citest cgroup — never shard). A pin you just wrote that is on the skip list: `cargo test vNN_` it directly. CI + `test-full.sh` still run every pin. |
| `scripts/test-full.sh` | **release gate (tier 2):** quick tier + the slow tier in its own process (plugin-dlopen/heavy pins — the old 3-chunk deadlock split, now mechanism-based) + live-JACK e2e + a skip check (red when a test skipped a plugin this host has, `scripts/skip-guard.py`) + doctests + both parity gates + an informational version/CHANGELOG drift report (never fails the gate). Run before a release tag; CI runs the same coverage on every push/PR. |
| `python3 scripts/changelog-fold.py --check` | validates `changelog.d/`. A user-facing PR adds one `changelog.d/<branch>.md` and does not edit `CHANGELOG.md`; release prep folds them with `python3 scripts/changelog-fold.py X.Y.Z` before the tag. Format and steps: [changelog.d/README.md](../changelog.d/README.md) |
| `cargo test -- --test-threads=1` | raw full monolith (everything incl. ignored); the two scripts above are the sanctioned workflow — a monolith risks the known dlopen deadlock class |
| `cargo test --release` | the release suite is the clean reference — the DEBUG lib suite has a known intermittent glibc `corrupted size vs. prev_size` abort inside dlopen (~15–30 % of runs) unrelated to correctness; verify with `--release` before chasing |
| `cargo clippy --all-targets` | repo standard: zero warnings (check with `... 2>&1 | grep -cE "^warning: \|^error"` = 0 — grepping just `^error` false-passes) |
| `./tests/packaging.sh` | packaging checks on `packaging/aur/PKGBUILD`; set `PKGBUILD_PATH` to check another copy, such as an AUR checkout. The version check fails until the release bump if `pkgver` is already set to the next version |

Unit tests cover MIDI parsing + shortcut migration, the SMF pattern
round-trip, synth script load/render, quantize/trim math, the arrangement
model (incl. edge trimming), chain persistence, asset store, project format,
engine renders, and the egui layer headlessly (real clicks/drags through
`App::ui`). Feature work lands as **acceptance pins** named
`vNN_<area>_<behavior>` (e.g. `v07_roll_fills_scrolls_gates_and_closes`)
that drive the real UI, not the implementer directly — run `cargo test
vNN_` first. **New pins are quick-tier by default**; add
`#[ignore = "slow-tier: <why>"]` only when a test dlopens a plugin binary,
spawns probe/editor processes, or sleeps in real time beyond ~2 s — then
`test-full.sh` and CI still gate it. A test that needs an installed plugin
looks in `crate::test_real_home()` and, when the file is missing, prints
`skip: <absolute path> is not installed` before it returns. The release check
fails on wording it does not know, but it cannot see a test that returns
without printing. The e2e tests drive real JACK clients in real time (transport,
seek, loop wrap, metronome grid, record→take, MIDI capture + sinco fire, VST
processing in export, export, MIDI monitor, mixing/routing). **Never remove
the `E2E_LOCK` mutex serialization in `tests/e2e.rs`** — concurrent e2e runs
starve each other's JACK clients ("ensemble stalled"). Tests never open
JACK for app startup (`SLOOPER_NULL_AUDIO=1` in `test_app`).

For new UI pins, add a standalone `src/ui/vNN_<area>_tests.rs` file and
append one complete registration line to `src/ui/pins.rs`, for example:

```rust
#[path = "vNN_area_tests.rs"] mod vNN_area_pins;
```

The registry is included at `ui` module scope under `#[cfg(test)]`, so
pins can use `super::*` and the shared helpers in `super::tests`. Keep
one registration per line: the registry uses Git's `union` merge driver
so concurrent additions survive. Do not add new registrations or pin
`include!` calls to `src/ui.rs`. Verify discovery with
`cargo test --lib vNN_ -- --list` before running the pins.

## Runtime state (outside the repo)

- Base dirs resolve through `paths.rs` (W2): Linux `$XDG_CONFIG_HOME/slooper`
  / `$XDG_DATA_HOME/slooper` (fallbacks `~/.config/…`, `~/.local/share/…`);
  Windows `%APPDATA%\slooper` / `%LOCALAPPDATA%\slooper`;
  `SLOOPER_CONFIG_DIR` / `SLOOPER_DATA_DIR` override everything.
- Config: `paths::config_dir()/config.json`
- Projects: `~/slooper-projects/` by default (`%USERPROFILE%\slooper-projects`
  on Windows; setting in the config: `project_dir`); one `<name>.slooper`
  JSON per project,
  plus a `<name> audio/` sidecar folder for derived assets at save time
- Rack folders: `rack_folders: [...]` — **entry 0 is the primary folder**
  (take WAVs, MREC `.mid` and piano-roll `roll.mid` go to the chosen recordings
  folder, or a default resolved from the rack)
- Effects folder: `fx::default_effects_dir()` — `<prefix>/share/slooper/effects`
  beside an installed `bin/slooper`, else `<exe>/effects` (dev builds), with
  `~/.local/share/slooper/effects/` as the fallback; configurable, and
  `SLOOPER_EFFECTS_DIR` overrides. App-shipped scripts **update in place**
  when stale (`.bak` backup)
- Synth scripts: `~/.local/share/slooper/synths/` (same in-place update;
  `SLOOPER_SYNTHS_DIR` override); compile cache `~/.cache/slooper-synth`
  (artifact suffix = `paths::dylib_ext()`: `.so` Linux, `.dll` Windows)
- VST scan dirs: config `vst_dirs` (defaults `~/.vst`, `~/.vst3`, system
  dirs; yabridge dirs scan transparently)

## Invariants an agent must not break

1. **Realtime safety**: the JACK `ProcessHandler` must stay lock-free and
   allocation-free; GUI↔audio only via bounded Cmd/Evt channels + atomics.
   Mix/transport/take logic lives ONLY in `Proc::process_block` (W4) —
   backend shims (jack on Linux, wasapi on Windows) stay pure plumbing
   (frames/MIDI/buffers in, call, return); `w4_*` pins guard the seam.
   The arrangement crosses as one `Arc<Arrangement>` per edit
   (`Cmd::SetProject`); never read GUI state from RT. Replaced chain
   entries are HELD until the RT thread let go of them (`drain_vst_held`).
   Dropping the last reference to a VST2/VST3 entry is safe on any thread,
   RT included: `RtStageEntry::drop` only queues it and the vst2-gui thread
   runs the destructor (`vsthost::Teardown`, v1580).
2. **Plugin/effect libraries are NEVER dlclosed** (`ManuallyDrop` handle):
   dlclose frees a plugin's embedded Rust runtime bookkeeping while host
   teardown destructors still run → heap-corruption abort at exit.
3. **`MidiAction::ALL` is position-persistent** — persisted bindings index it
   by slot. New actions may only be APPENDED, never inserted or reordered
   (the table length IS the contract: `N_ACTIONS = MidiAction::ALL.len()`
   — currently 118). The one sanctioned REMOVAL pattern (v255 retired the
   per-track knob trio, 152 → 104): drop a contiguous dead region, remove
   the variants (old config names then deserialize to `Reserved` via
   `#[serde(other)]` and MUST be filtered by the loaders — `idx()`'s
   fallback is 0, an unfiltered Reserved entry would hijack slot 0), and
   migrate every positional table: `migrate_shortcuts` gains the old widths
   as arms, and `midi_axis` calibration slots are remapped era-wise
   (`migrate_axis_slot`, era = the persisted shortcuts width). The keyboard
   table persists positionally too: layout changes require a width change +
   a migration arm in `midi::migrate_shortcuts` — never renumber in place.
4. **Behavior specs live in tests and docs** (`README.md`, `docs/USAGE.md`,
   `tests/e2e.rs`, and the `vNN_*` pins; `IDEA.md` is a one-line project
   blurb, not a spec). Current pins: the
   metronome defines the grid and runs on its own free-running clock while
   the transport is stopped (metro on + transport off = click track,
   playhead frozen, clips silent); the click is
   output-only, never recorded; a take with signal becomes a rack asset **and** an auto-placed clip (silent captures are discarded), and overlaps open child lanes instead of touching
   existing clips; quantize is always metronome-based; takes are written to the chosen recordings folder, or a default resolved from the rack; looping is a user toggle (default on, mode
   *current longest*) with area / longest / whole-song modes — area handles
   drag with snap; paste targets the track nearest the last click at the
   playhead **and scrolls the view to the pasted clips**; group clipboard
   preserves trims + relative offsets; clip edges re-expose cut audio
   (SIGNED cut math) and extend into silent padding; the piano roll follows
   the main bpm, gates main shortcuts while focused, and its X closes only
   the roll; MREC records only UNBOUND messages. Code aligns to them;
   changing behavior means deliberately updating tests + docs.
   **Track geometry is shared state**: the timeline and the Mixer dock draw
   from `App::track_h(t)` (user height from `trk_height`, else auto =
   `lanes × LANE_H`, at least `TRACK_AUTO_H`, the height where the mixer
   strip's six rows stop moving; v3540) plus the
   per-frame `grid_anchor` (top of the track stack) and shared `vscroll` —
   if you touch track layout, both consumers must agree. The separation bar
   under each track is also its resize handle (`TRACK_SEP_HIT`); Alt+wheel over
   the lanes scales all heights (`App::zoom_tracks`, v3720).
5. **Adding a `Config` field**: `#[serde(default)]` covers deserialization
   but NOT struct literals — update every `Config { .. }` literal in
   `config.rs` (Default impl + round-trip test) in the same edit.
6. **Audio server**: keep `NO_START`; never auto-spawn jackd or bypass JACK.
7. **Packaging**: `packaging/aur/PKGBUILD` fetches the GitHub **tag
   tarball**; at a tag, `pkgver` must equal the `Cargo.toml` version. The
   in-repo copy keeps `sha256sums=('SKIP')`, because a file inside the tag
   cannot hold that tag's checksum. The copy for the AUR package repo carries
   the real `sha256sums` of the pushed tag, plus `.SRCINFO`. Start it from
   the recipe inside that tag, so its license list matches what it builds.
   Version bumps
   commit `Cargo.lock` in the same push (`--locked` builds). GitHub
   regenerates tag assets lazily — download and hash the live tarball to
   confirm before trusting a checksum. Never run `makepkg -C` inside a
   checkout (`-C` wipes `$PWD/src` = the Rust sources).
8. **Releases**: source commit on `main`, with `pkgver` in
   `packaging/aur/PKGBUILD` matching `Cargo.toml` → tag `vX.Y.Z` → push tag →
   update the AUR repo (`pkgver`/`pkgrel`, checksum, fresh
   `makepkg --printsrcinfo`). Do not force-move public tags after the AUR
   package references them.
9. **Grid/UI interaction rules (v18)**:
   - OS file drops drain EXACTLY ONCE per frame from `raw.dropped_files`
     at the top of `ui_root` into `App::os_drops`; the router there hands
     them to sampler window → lane strips → rack. Never read raw drops
     inside a widget: two consumers meant one silently ate the drop.
   - Grid gestures (`drag_clip`, `clip_resize`, marquee) carry raw
     `(track, lane, clip)` indices. Any code path that REMOVES clips must
     call `App::cancel_grid_gestures()` — the cut-while-dragging crash.
   - NEVER call `ui.close()` inside an `egui::Window` body unless the
     window owns `.open(&mut flag)`: closing leaves a PERMANENT closed
     state on that window id and it paints `None` forever after (this is
     how the right-click value menu died; egui context-menu hosts close
     themselves — see `auto_menu`).
   - Hover feedback brightens painted fills; the test probe
     `painted_rects()` parks the pointer away before reading rgb.
   - V44 window contracts (ui.rs): (a) window BODIES draw through
     `body_clipped` — a body's minimum must never propagate past the
     frame it was offered, so windows shrink below content and panels
     FOLD first (`fit_mono`/width gates); do not add un-wrapped
     `ui.horizontal` rows to a foldable body without a width gate.
     (b) MASTER OUT is the ONLY master section — the mixer carries no
     master controls (v44 pins assert both sides); master needles must
     target the MASTER OUT rect, not "first painted galley".
     (c) docking: docked windows stay docked when a title carry is
     released off-band; dock/float are the header buttons
     (`dock_last`/`float_out`); float-window dock buttons are painted
     on a Foreground layer and hit-tested in `free_drag_pass` (egui
     0.36 Windows take no title-bar widgets).
     A carried window docks only on a `drop_target` (v3510): the edge's
     `dock_strip` or a docked header. The preview and the release both
     read it; `snap_zone` only picks which strip shows. Escape =
     `cancel_carry`.
     Only this carry moves a floating window (v3560): `free_drag_pass`
     stops egui's own Area/title drag, and `place_at` positions it. A hold
     arms the carry, the window follows only past `DOCK_CARRY_ARM_PX`. A
     press another widget drags (resize edge) or a popup covers
     (`gesture_layer_owns`) starts nothing. The painted title-bar buttons
     act on the click, not the press.
     (d) a dock edge owns its thickness (v3020, `App.dock_thick`): the first
     window on an empty edge brings its saved or default size, later ones
     take the edge's, and only the edge's divider changes it
     (`draw_docked_edge`). Contents never resize a slot (`docked_window`).
     The ALONG share is each window's own (`remember_dock_size`).
     (e) dock-geometry history (v337): EVERY transition entry snapshots
     the context it leaves (`dock_hist_leave` at dock_at/dock_tab_into/
     dock_last/undock_to/dock_all_windows) and every landing restores
     that context's record through the SAME lookup the ghost uses
     (`dock_hist_lookup` — ghost == landed, single source; on an occupied
     edge the edge's thickness wins over the recorded one); the store is
     `Config.dock_hist` (lenient loader that can never quarantine a
     config, bounded count-only LRU, NO time expiry). Layout templates
     stay authoritative — a template apply never reads or writes the
     history.
     (f) windows outside the main window (v3950, `ui/native_panel/place.rs`):
     `Config.external_wins` keeps the display's name, the offset from its
     corner in that display's points, and the size. Compute positions in
     physical pixels; points differ per display. A window we placed keeps its
     saved spot until the user moves it, so a replugged display gets it back.
     Wayland tells no positions: there the compositor restores the window by
     its name (`Config.window_session`, vendor/winit `types/xdg_session.rs`).
     After displays were rearranged or rescaled KWin has no spot, and the window
     opens in the middle of `ExternalWin.wayland_display`.
     Without `xdg_session_manager_v1` (Sway 1.12) the display and the size
     return, not the position: the window asks for fullscreen on its display
     and takes that back right after its first image (`VISITING`).
     A hidden Wayland window gets no frame events, so `wayland_swap.rs` stops
     waiting for them while more than the main window is open.
10. **EXPORT IDENTITY (v48)**: offline renders reproduce the live bus — a
   track's clip sum (per-clip gain × fade, post vol × gain trim) feeds ONE
   continuous fresh-chain pass over the whole render span, then the pan
   fold (`render_tracks`/`render_selection` + `run_chain_over`). Never
   reintroduce per-clip fresh-chain passes: they cut delay/reverb tails at
   clip ends and reset chain state (pins `v48_export_*`). Routed sidechain sends feed the target's chain the summed dry taps of the selected
   sources, muted ones included. The playhead never matters (v2480): curves
   write the live values only, and an export reads the value the user set, kept
   beside each (`Engine::set_mix`, `set` in the param tables, `App::bpm_curve`).
   User writes go through the plain setters, curve writes through `drive` /
   `set_param_rt` / `set_param_norm`. Volume, gain, pan, mute and master curves
   are in the file (v2510): `src/audio/export_curves.rs` reads the clips at
   timeline positions, `Automation::in_clip` is the one clip rule for playback
   and export. Instrument and effect parameter curves (v2540) go on the private
   copies only: `ExportCurves::instrument` / `chain`, applied by `drive` every
   `CURVE_STEP` samples for scripts and every `VST_BLOCK` for hosted plugins.
   Tempo, signature and beat position (v2550) come from
   `src/audio/export_clock.rs` by timeline position, on the same steps: it is
   the export's twin of `Proc::sync_for` / `host_tp_for`; change them together.
   A tempo curve never moves clips or notes. Playback reads it
   (`Proc::curve_tempo`) before the instruments render.
11. **README human header is AGENT-LOCKED**: the block at the top of `README.md`
   between the `BEGIN AGENT-LOCKED HUMAN HEADER` and `END AGENT-LOCKED HUMAN
   HEADER` comments is the maintainer's own words, hand-written. Never edit,
   reword, reformat, re-wrap, move, or delete it — not for docs-sync sweeps,
   de-brand batches, style fixes, or "conciseness" passes (the conciseness
   doctrine does not apply inside the block). If a docs change would otherwise
   touch it, leave the block byte-identical and put the diff anywhere else.
   Enforced in CI by pin `readme::tests::v159_readme_human_header_immutable`
   (`src/readme.rs` + golden copy `src/readme_human_header.golden.md`): an
   edit, move, or duplicated fence turns the suite red. If the pin is ever
   red, revert the block — never regenerate the golden without maintainer
   sign-off.
12. **Chrome colors come from `kit.rs`** (v54): the accent/edge/text tokens
   are the single authority — never hand-write an accent RGB in a painter
   (the ~20 chrome paint sites once drifted into two near-identical blues).
   Import from `kit::` instead. Data palettes (clip/note/grid colors that
   encode meaning) deliberately stay with their owning painter, and
   `KIT_BG` stays dark in BOTH themes (script canvas colors are
   dark-authored floats).
13. **Themes are data, never code** (v302): a custom theme can only set the
   tokens/surfaces listed in `theme::schema::{TOKENS,SURFACES}`; add a row
   there AND in `themes/theme_schema.jsonc` (the
   `v302_theme_tokens_table_in_schema_file` pin enforces both). The no-theme
   path is the legacy `set_visuals` call — keep it byte-identical (law 9).

## Where things are wired (quick grep targets)

- Commands/events: `Cmd::` / `Evt::` in `src/audio/mod.rs` (take placement
  lands in the manager thread's `Evt::Take` handler)
- Take sources (v42): the mixer's `a/p/m/x` ticks live in `RecSrc`
  (`src/ui.rs`, persisted as `rec_src` + parallel `rec_prev` bool vec in
  config; v423 retired the per-track "l" chip — loop record is the ONE
  top-bar toggle `rec_loop_all`, and `Config::migrate_legacy_rec_loop`
  folds an old `rec_loop[t]=true` into it). Engine-side: `set_rec_preview`/`set_rec_loop`
  arm flags snapshotted by `start_rec` (`rec_is_preview`/`rec_is_loop`
  read the live snapshot; `*_armed` the arm flags). A PREVIEW take
  captures the post-FX track bus (tap in the RT mix, transport-gated);
  a LOOP take survives the timeline wrap — each wrap commits one pass
  (`mark_take_pending`) and RT restarts capture ~50 ms later
  (`lr_restart`), so passes stack as child clips. STOP clears both.
  Loop recording is the global **LOOP REC** switch (the per-track `l` toggle is gone); a preview takes the TIMELINE loop, must not be armed while
  playing, plays exactly one pass (seek-to-start honored once, then
  self-disarm — never re-arms; `v42_preview_take_arming_snapshots_and_clears`),
  while a loop take RE-ARMS every pass
  (`v42_loop_take_flags_survive_pass_restarts`).
- Per-device fan-out (v172): a PLAIN audio take records ONE clip per
  ticked INPUTS slot. RT captures each connected slot into
  `dev_bufs[slot]` under one shared cursor (`dev_len`; run set snapshotted
  into `fan_mask` at record start — selection is locked for the run),
  each take remembering `fan_start[t]` (+ latency skip); plain takes skip
  the summed `rec_sample` capture. Buffers are published manager-side
  (`ensure_dev_bufs` before arm — never allocate in RT).
  `ship_take` fans one `Evt::Take { device: Some(port-name) }` per slot
  (`input_names()` on `ManagerBackend`), zero slots = the summed dry on slot 0, discarded if silent. `take_pipeline` names the asset
  `[project]-[device]-Track N` (`take_asset_name`, every component
  sanitized, empty parts skipped) with the folder's `-2` unique suffix.
  PREVIEW and LOOP takes keep the summed per-track path untouched. The
  live ghost (v169) streams the primary (lowest) slot for fan takes.
- Selective project import (v42): `do_load` = full import; the picker
  parks the parsed file in `pending_proj` and `load_opts_window` picks
  the slices (`LoadSel`: instruments / synth_setup / bindings / mixer /
  fx / drum / tempo — arrangement always loads) fed to
  `apply_load(dir, pr, sel)`. `bind_lands(vb)` decides which MIDI
  bindings import: `fx:{row}:{param}` needs a chain slot owning that
  param, `synth:{param}` needs an instrument on the track, mixer/master
  targets always land; skipped count rides the status line.
- Asset merge (v42): right-click a rack row (both menus), same kind
  only, automation NEVER merges. `Pattern::merged_with` layers all lanes
  (sorted, longer length wins), `assets::mix_audio` sums sample-wise.
  Result = NEW asset `merge-a+b` (id = len) written to the primary
  rack's folder; originals untouched.
- MPE (v42): `Config.mpe` (Settings ▸ MPE section; default OFF = legacy omni)
  drives the
  per-device `ChannelStrategy::Mpe` — zone 0 channel 1 is OMNI for
  non-MPE sources, zone 1+ own channels 2..16; expression rides the
  pattern lanes (per-note `press`, per-note `poly`, per-note channel
  pitch-bend `bends`) and round-trips through SMF. `bends` is the recorded
  wheel only; baked glides live in `glide_bends`, and playback reads both
  through `Pattern::lane_bends`.
- GL backend (v45, crash forensics attempt #4): `main()` forces
  `LIBGL_ALWAYS_SOFTWARE=1` (llvmpipe) by default — policy fn
  `gl_force_software`, pinned `v45_*` x3. WHY: Mesa 26.2.x `abort()`s the
  whole process when the kernel rejects ANY command stream on a non-robust
  context (`amdgpu_ctx_set_sw_reset_status` → abort; winit/eframe never
  request lose-context-on-reset), and the non-aborting variant of the same
  fault hangs the UI thread in `dri_flush` forever — slooper's
  "no obvious cause" freezes AND crashes were both this (kernel `bo ...
  va ... conflict` line precedes every instance; Mesa 26.2.5's own VA
  manager made the off-by-one overlap). v41's windowing split cannot help:
  plugin editors share the process. Escape hatch `SLOOPER_GPU_GL=1`
  (wins over everything); an externally-set `LIBGL_ALWAYS_SOFTWARE` value
  is honored verbatim. Never re-enable kernel GL as a default.
- Clip/lane rules: `src/arrange.rs` (`insert`, `place_auto`, `remove_lane`)
  + edge drag in `src/ui.rs` (`ClipResize`, signed `new_cut`)
- MIDI pattern IO: `Pattern::save_mid` / `Pattern::load_mid` (`src/midipat.rs`)
- Synth bindings: `App::track_synth` + `synth::Registry` (`src/synth.rs`);
  Plugin instrument bindings encode as `vst2:` / `vst3:` / `clap:<abs path>`, with an
  optional `#<plugin-id>`
  (`vst_synth_encode`)
- Mixer chain: `FxSlot` (`src/audio/mod.rs`), `App::fx_rows` / `rebuild_fx` +
  the chain window (`src/ui.rs`), persistence `ChainSave` / `Config::chain`
  (migrates legacy `track_fx` + `track_vst`)
- VST scanning/editing: `src/vsthost.rs` (`scan`, `default_vst_dirs`),
  `src/vstedit/` (OS twins behind one surface — never edit `x11.rs` from
  Windows work; the `w8_*` seam pins enforce that).
  Windows port (W6): `default_vst_dirs()` branches to
  `windows_vst_dirs()` (ProgramFiles/CLAP conventions); `scan_inner`
  dispatches native `.dll` as VST2 and resolves real VST3 bundles
  (`Contents/<arch>-win/*.vst3dll`) — both only under `cfg(windows)`,
  Linux stays byte-exact. All yabridge/Wine heuristics early-return on
  Windows. Probe isolation is OS-split (W7): Linux keeps the fork twin
  untouched; Windows re-execs the app as `slooper --slooper-probe
  <kind> <path>` (hidden argv[1] flag intercepted in `main` before the
  audio backend exists; JSON row reply on stdout; exit code 0 == reply
  delivered, NTSTATUS/`code N` labels the crash; deadline kill shared
  with fork). Helper exe resolves via `SLOOPER_PROBE_EXE` (tests) then
  the build.rs-baked `SLOOPER_EXE_PATH`; `SLOOPER_SCAN_INLINE` still
  forces in-process probes on both OSes. OS-split semantics: `w6_*` /
  `w7_*` pins. `run_probes` (v3000) keeps up to four of these children
  going at once, Wine bridges one at a time; forks and the scan cache stay
  on the scan thread. Keep starting VST3s that declare their type: the
  start is what greys out a plugin that crashes on load.
- Loop region math: `loop_wrap`/`region_end` (`src/audio/mod.rs`); handles +
  modes in the grid toolbar (`src/ui.rs`, `LoopMode`)
- Project format + migration: `src/project.rs`, `midi::migrate_shortcuts`
- All bindable actions + key defaults: `MidiAction::ALL`, `SHORTCUT_DEFAULTS` (`src/ui.rs`)
- Effect ABI (audio v1, v2 sidechain + GUI v1): `effects/effect_api.rs`;
  synth ABI: `synths/synth_api.rs` (v149: the one copy — embedded and
  compiled from there); suite roster + coverage map:
  [EFFECT-SUITE.md](EFFECT-SUITE.md)
- Import formats: `IMPORT_EXTENSIONS` (`src/audio_io.rs`)
- Export formats: `ExportFormat` (`src/audio_io.rs`)

## Writing slooper scripts (for agents)

A `.slscript` is a deterministic list of MCP calls run by
`slooper --run-script` (same tools as [MCP.md](MCP.md); not the rust-script
effect/synth system). Full how-to, exit codes and a copy-paste prompt:
[SCRIPTING.md](SCRIPTING.md#writing-scripts-with-an-agent).

1. Discover tools: `cargo run --example mcp_tool_dump` (exact names, args, modes).
2. Start from [docs/scripting/skeleton.slscript](scripting/skeleton.slscript),
   the same file SCRIPTING.md embeds and the pin
   `v427_scripting_agent_section_pins_the_skeleton_file` checks.
3. Validate: `slooper --run-script <file> --dry-run` (offline), then `--live`.
4. Do not break: validate before the first call; stop at first failure (except calls marked `"optional": true`); never
   retry `-32002`; same script + vars + project = same request bytes; scripts
   cannot touch `mcp_enabled`/`mcp_port`/`mcp_read_only`. Works the same on
   Linux and Windows (`slooper.exe`).

## Docs map

| Audience | Read |
| --- | --- |
| end user | [USAGE.md](USAGE.md) |
| sysadmin / packager | [INSTALL.md](INSTALL.md) |
| effect-script author | `effects/template.rs` (self-documenting) + *Track effects & plugins* in USAGE.md + bundled suite examples (`effects/`, roster in [EFFECT-SUITE.md](EFFECT-SUITE.md)) |
| synth-script / VST author | [PLUGINS.md](PLUGINS.md) + `synths/synth_api.rs` |
| AI agent driving the app | [MCP.md](MCP.md) (enable flow, token, bridge, tool reference) |
| scripted automation (`.slscript`) | [SCRIPTING.md](SCRIPTING.md) (format, exit codes, recipes); design in [SCRIPTING-DESIGN.md](SCRIPTING-DESIGN.md) |
| CI/automation agents | this file |
