# SLOOPER PATCH — vst3-host 0.10.0 (vendored)

Upstream: https://github.com/HelgeSverre/rust-vst3-host/ v0.10.0
Vendored: 2026-11-25, card t_8d4e7e7a (v165), for slooper.
Patched file: `src/internal/plugin_impl.rs` (search `SLOOPER PATCH` — 5 sites).
`Cargo.toml`: `homepage` dropped, it repeats `repository` and cargo warns about it.

## Bug (upstream)

`send_midi_event_at` validated host→plugin deliveries of
`PitchBend`/`ControlChange`/`ProgramChange`/`ChannelAftertouch` against
"Legacy MIDI CC events are plugin output only" and dropped them. The
runner swallows the error, so hosted VST3 plugins silently never see
pitch bend, CC (incl. RPN0 bend-range announcements), channel
aftertouch, or program change — only note on/off, poly AT and params.
The raw `kLegacyMIDICCOutEvent` conversion machinery already existed on
the output side; only input validation blocked it.

## Patch (law: raw always; mapped params additionally when advertised)

All four arms now ALWAYS queue the raw legacy-MIDI event into
`input_events` (`controlNumber` 0..=127 = CC, 128 = channel AT,
129 = pitch bend (14-bit, `value`/`value2`), 130 = program change) —
exactly the VST3 `LegacyMidiData` contract — and *additionally* keep
the crate's IMidiMapping mapped-parameter route where a mapping exists.
Same-value double delivery is idempotent and matches mature hosts.

Why "always raw" is load-bearing, not belt-and-suspenders padding:
DPF-wrapped plugins (Nekobi, Vitalium, …) advertise IMidiMapping onto
DISPLAY/automation params whose own wrapper `appendEvent()` rejects
`kLegacyMIDICCOutEvent`-derived… rather: whose parameter decode path is
the plugin's own ABI; a mapping-gated route that *skips* raw delivery
silently drops bend for raw-consuming plugins, while a mapping-gated
route that *only* sends params silently drops it for DPF plugins whose
mapping ids don't land on consumable internal params. Observed on both
this host's DPF (Nekobi) and bespoke-wrapper (js80p) plugins.

## slooper-side re-sync checklist

- Keep the arm comments (they are the proof the fixture pins cite).
- `scripts/porting/v66_vst3_fixture.c` is the acceptance observer for
  this patch: its state stream exposes per-kind raw-event counts.
- Pins: `v165_vst3_*` in `src/vsthost.rs`; audio arbiter:
  `cargo run --release --example v165_bend_probe -- ~/.vst3/"Surge XT.vst3" V3`
  (pre_bend vs pre_bend_neg Hz must straddle center at 2^(2·cents/1200)).
- On rebase to a newer upstream, re-check the validator's
  `validate_midi_event` for LegacyMidiCcOut input policy first; if
  upstream fixed it properly, upstream the raw-always law as a feature
  request instead of patching.

## v1570 patch (card t_73e482d2): every audio class of a bundle

Patched files: `src/discovery.rs`, `src/host.rs`, `src/plugin.rs`,
`src/internal/plugin_impl.rs`, `src/internal/module_info.rs` (search
`SLOOPER PATCH (v1570)`). `discovery::get_audio_classes` lists a bundle's audio
classes from the factory without instantiating any, and `Plugin::audio_classes`
carries the same list on a loaded plugin. `load_plugin_class` no longer refuses
an id that `moduleinfo.json` leaves out (lsp-plugins ships one without a
`Classes` section): it asks the factory. Pins: `v1570_*` in `src/vsthost.rs`
(fixture `tests/fixtures/v1570`).

## v401 patch (card t_8497ae2e) — per-note tuning voices in the RT runner

Patched file: `src/realtime.rs` (search `SLOOPER PATCH (v401)`).
Upstream's `RtControl` carries only `MidiEvent` (note id -1), so the per-voice
`Plugin::note_on_at` + `send_note_expression_at(Tuning)` pair that the crate
already implements was unreachable from the lock-free runner. New commands:
`RtControl::note_on_tuned_at(ch, note, vel, slot, tuning, offset)` (starts a voice and
queues a `kTuningTypeID` expression at the SAME offset; the runner remembers the minted
`NoteId` under the caller's `slot` < `TUNED_SLOTS`), `note_off_tuned_at(slot, offset)`,
`note_off_all_tuned()`. Pins: `v401_rt_*` in src/vsthost.rs (fixture
tests/fixtures/v401). On rebase to a newer upstream, check whether it grew an
id-bearing RT note API first.

## v1530 patch (card t_1f167fa5) — `LiveEditor` for a runner-owned plugin

Patched files: `src/internal/plugin_impl.rs`, `src/plugin.rs`, `src/lib.rs`
(search `SLOOPER PATCH (v1530)`). `Plugin::live_editor()` hands out the
sounding instance's editor (controller + component references, plug frame,
run loop, edit queues) before the plugin moves into the RT runner, so slooper
opens VST3 windows on the instance that makes the audio instead of loading a
second, silent one. The attach/detach/run-loop/resize/state bodies were moved
into free functions that `PluginImpl` and `LiveEditor` both call. Pins:
`v1530_*` in `src/vstedit/x11.rs`. On rebase, check whether upstream grew a
way to open an editor on a runner-owned plugin first.

## v1540 patch (card t_ab268133): editor-view probe answered once per class

Patched file: `src/internal/plugin_impl.rs` (search `SLOOPER PATCH (v1540)`).
Upstream builds and drops an editor view on every load just to fill
`PluginInfo::has_gui` (180-670 ms per open for Ultra). A positive answer is now
remembered per (binary, size, mtime, class id). Pin:
`v1540_vst3_open_creates_one_component_and_probes_the_view_once` in
`src/vsthost.rs` (fixture `tests/fixtures/v1540`).

## v1580 patch (card t_1627cb0a): a loaded module stays loaded

Patched file: `src/internal/plugin_impl.rs` (search `SLOOPER PATCH (v1580)`).
Upstream calls `ModuleExit`/`ExitDll` and unloads the library when a `Plugin`
drops. slooper now really drops removed plugins, and it never unloads plugin
libraries (docs/AGENT-GUIDE.md, invariant 2), so the module and the host context
it may still point at are kept. Pins: `v1580_*` in
`src/vsthost/v1580_teardown_tests.rs`.

## v2270 patch (card t_557e2632): edit gestures on `LiveEditor`

Patched file: `src/internal/plugin_impl.rs` (search `SLOOPER PATCH (v2270)`).
`LiveEditor::take_gestures` returns the begin/value/end log that upstream only
offers on `Plugin`; the undo history needs it. `forget_queued_edits` drops an
editor edit no `process()` has fetched when the host sets the same parameter,
so undoing a knob of a muted plugin holds after it is unmuted. Pins: `v2270_*`
in `src/vstedit`.

## v3150 patch (card t_fed145e6): DLLs beside the plugin (Windows)

Patched file: `src/internal/module_loader/windows.rs` (search
`SLOOPER PATCH (v3150)`). The module loads with
`LOAD_WITH_ALTERED_SEARCH_PATH`, so a plugin finds the private DLLs in its own
folder. Scoped to that load; the process search path is unchanged. Pin:
`v3150_vst3_*` in `src/vsthost/v3150_sibling_dll_tests.rs`.
