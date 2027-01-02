# Undo / redo — design (v377, v2060, v2240, v2490, v2560)

Card t_ab112cd0 (REF-AUDIT-KEYS-R1). Ctrl+Z undoes, Ctrl+Shift+Z / Ctrl+Y
redoes. Code: `src/history.rs` (the stack), `ProjSnap` + `App::history_*`
in `src/ui.rs` (the detector), `src/ui/roll_history.rs` (the piano roll).

There is one app-wide history, `App::hist`, and it holds two kinds of entry in
the order they happened: **snapshots** of the project and **edits** to anything
outside that snapshot (v2060, "Edits" below). Undo and redo walk both, newest
first. Project state, piano roll notes (v2240), effect chains, the mixer (v2200,
`src/ui/mixer_undo.rs`) and the parameters of built-in effects and instruments
(v2180) and of hosted plugins (v2270), the choice of instrument (v2430), track
templates (v2440), the tempo (v2450), automation curves (v2490) and sample
settings (v2560) are in it today; other controls follow.

## Snapshots: taken at rest

Every frame `handle_shortcuts` compares the live project state with the
history **base** (last committed state). When they differ **and no pointer
button is down or was released this frame** (a slider still moves on its release
frame, v2200), the new state is committed as ONE undo entry. Consequences:

* a drag (clip move / trim / fade, note drag) is one step — the commit waits
  for the button-up;
* keyboard edits (Delete, bare `C` clear-track, split, paste…) commit on the
  next frame;
* the detector watches the *state*, not call sites, so every edit path —
  keys, menus, drags, MCP tools — is covered uniformly, and a later edit can
  never be silently reverted by an undo that "forgot" it (the history is
  linear; a fresh edit after an undo drops the redo stack);
* Ctrl+Z pressed while a button is held first commits the pending change
  (so the half-finished drag is itself undone).

## Edits: one object put back (v2060)

A snapshot restores everything in it. That is wrong for a knob: undoing a clip
move would also rewind every fader and plugin parameter that MIDI or automation
has moved since. So anything outside `ProjSnap` is stored as an edit, which
holds the old and new value of **one** object and the function that writes it.

```rust
self.hist.record(
    Scope { place: Place::Mixer(Bus::Track(t)), item: 0 },
    "track 1 volume",   // shown in the status line
    old, new,           // any type with PartialEq
    apply_volume,       // fn(&mut App, Scope, &V) -> Applied
);
```

* **One gesture, one step.** Call `record` on every frame of a drag. Repeats of
  a scope fold together (first old value, last new value). `history_observe`
  ends the gesture with `seal` under the same rule as snapshots: no button down
  and no paint stroke running. Two additions (v2180, `App::edit_gesture`): the
  frame of the button's release still belongs to the drag, because a slider
  follows the pointer in it; and typing in a value box or a run of the wheel is
  one gesture if the control calls `hold_edit(ctx)` in the frame it changes. Every scope touched during the gesture shares the
  entry. A gesture that ends where it began leaves nothing, and keeps redo.
* A gesture that changes both the snapshot and an edit makes two entries, the
  edit below the snapshot. If a control needs that to be one step, record the
  whole change as an edit or put the value in `ProjSnap`.
* **Record at the user's seam, not in the shared setter.** Mouse, keyboard and
  MCP changes are recorded. MIDI binds, automation playback, tap tempo and
  external sync call the same setters and must not be. (While an edit is being
  applied `record` ignores calls, so an apply function may use recording code.)
* **Apply looks its object up by scope, every time.** Never keep an `Arc` to a
  plugin or slot in an edit: an undone removal brings back a new instance.
  Slot and track numbers stay right because history is linear: by the time an
  old entry is reached, every later recorded reorder has been undone. A reorder
  that is *not* recorded must call `forget` for the places it moved.
* **`Applied`** says what happened. `Done` moves the entry to the other stack.
  `Busy(why)` leaves it where it is so the user can press again. `Gone(why)`
  drops the change for good; the rest of its gesture still applies.
* `forget(|place| ...)` removes edits that can never be put back, such as those
  of an editor closed without saving. Snapshots are not affected.

### Built-in effects and instruments (v2180)

Code: `src/ui/param_history.rs`. Recorded: both editors, the "Set value" box,
"defaults" and preset loads (all parameters of one load are one step), the
host sidechain amount, the master chain, and the MCP parameter and preset
tools. One MCP call is one step, even when several run in one frame
(`own_step`). A script canvas that moves its own parameters while it animates is not
an edit, so an effect editor records only in frames with user input.

Parameter steps of an instrument stay when another one is chosen: undo brings
their instrument back first (see "Track instruments").

Not covered: the sampler's sample pick and key map, and the drum kit. They are
not script parameters.

### Hosted plugins (v2270)

Slooper's parameter window, the "Set value" box and MCP record like the
built-in editors do. Values are the normalized 0..1 cells of `VstParams`; undo
writes the cell, and the audio block and the open window pick it up from there.

An edit in the plugin's **own window** has to be told apart from everything else
that moves a parameter (automation, MIDI, a preset, meters, LFOs). That is
`KnobWatch` in `src/vstedit/knobs.rs`, one per open window, stepped by the
editor pump of both OS twins:

* **The plugin says so.** VST3 `beginEdit`/`performEdit`/`endEdit`, VST2
  `audioMasterBeginEdit`/`Automate`/`EndEdit`, CLAP gesture events. Once a plugin
  has sent one "begin", only announced edits count. The value a VST2 plugin sends
  along is ignored and read back instead: DPF plugins send 70 for 0.7.
* **Otherwise the mouse decides.** A parameter that moves while a button pressed
  inside the window is down was moved by the user, unless the host wrote it just
  now or it was already moving by itself. More than eight at once is a preset,
  not a knob, and is not recorded here.

A finished edit waits in `VstParams` as a `Gesture` until `history_observe`
files it (`App::file_hosted_edits`), one step each. Wheel notches on one knob
join until 0.4 s of rest; pressing undo files them at once.

With no audio block running (muted slot, no audio device) nothing would carry an
undone value to the plugin, so the pump hands it over itself after 250 ms. For
CLAP that is `params.flush` behind the restart gate, never during `process`.

Limits: a silent plugin's edits by keyboard or wheel are not seen unless it
reports values. See "Plugin state" for whole-patch changes.

### How each kind plugs in

"Places" are the variants of `history::Place`.

| Kind | Place | Value | Record when | Apply |
|---|---|---|---|---|
| Built-in effect / instrument parameter | `Slot(bus, slot)`, `Synth(track)`; item = parameter | `f32` | the slider or MCP call changes it | `set_param` |
| Hosted plugin parameter (built, v2270) | same | normalized `f32` | slooper's parameter window or the plugin's editor reports a user change | `set_param`; `Gone` if the plugin died, `Busy` while it loads |
| Hosted plugin preset / internal state | same, with an item number no parameter uses | `Arc` of state bytes + program | see "Plugin state" | queue the state on the control thread |
| Mixer control (built, v2200) | `Mixer(bus)`; item = which control (`Ctl`) | `Mix` | a user seam wraps its setter call in `App::mix_edit` | the existing `set_trk_*` / engine setter, so engine and UI copies agree |
| Effect chain (shipped, v2170) | `Chain(bus)` | the operation, done or not | a slot is added, removed, moved or muted | run it or its inverse, see "Effect chains" |
| Track instrument (built, v2430) | `Instrument(track)` | the instrument that is off the track | it is chosen, swapped or removed | exchange it with the one on the track, see "Track instruments" |
| First section's tempo (built, v2450) | `Tempo`; item = bpm, beats or beat value | `u32` | a tempo edit is committed, see "Tempo" | write the box and commit it |
| Piano roll (done, v2240) | `Roll(session)` | `Arc<Pattern>` | `roll_hist_observe` sees a finished edit | write the saved asset, the open buffer, or both ("Piano roll" below) |
| Automation curve (built, v2490) | `Automation(session)` | `Arc<Automation>`: target, length, nodes | the curve changed since the last look | write the saved asset, the open editor, or both ("Automation curves" below) |
| Clips, in a step that also changes a curve (built, v3500) | `Clips` | `Arrangement` | an automation clip's edge passes the end of its curve; MCP `clips.trim` | put the clips back |
| Drum grid (built, v3750) | `DrumGrid` | every step's velocity | `App::drum_edit` changed a step | put the grid back, see "Drum grid" |
| Sample settings (built, v2560) | `Sample(asset)` | `SampleEdit` | a setting changes | store it and render from the source, see "Sample settings" |

Rolls and automation editors use a session number because a new roll has no
asset until it is saved. Closing without saving calls `forget` for the session.
Asset removal clears the whole history, so asset numbers inside edits never
dangle. Moving an editor here retires its own stack, its reset sites, its
focus/hover routing in `handle_shortcuts` and the pins that assert them.

### Effect chains (v2170)

`src/ui/chain_edits.rs`. The click and the undo run the same functions
(`chain_take`, `chain_put`, `chain_shift`, `chain_mute`).

* **The entry holds the operation, not the chain before and after.** A whole
  chain would rewind the other slots' knobs when a mute is undone.
* **A removed plugin is really unloaded.** A worker thread closes its window,
  then reads its settings with `StageEntry::live_patch`. Undo puts the slot back
  at once, showing "loading", and a second worker waits for those settings and
  opens the new instance. The UI thread waits for neither, so chain edits never
  answer `Busy`. A knob edit on a slot that is still loading must.
* **Bindings, curves and windows move with their slot.** Bindings are part of
  `ProjSnap`, so the entry carries them before and after and updates the
  history base. Without that, removing a bound plugin would take two undos.
* A script that vanished from the folder changes the chain without an entry
  and calls `chain_forget`.
* The settings of removed plugins stay in memory while their entry does.

### Track instruments (v2430)

`src/ui/instrument_undo.rs`. Both the picker and the MCP tools end in
`set_track_synth_stem_opt`, which records the step.

* **The entry holds the instrument that is off the track**: binding, knobs,
  sample, plugin state and program. Undo and redo exchange it with the one on
  the track, so settings changed without a step (a MIDI knob) survive too.
* **A replaced plugin is really unloaded**, with the two workers of the effect
  chains. The UI waits for neither, and a swap never answers `Busy`. A knob step
  of an instrument that is still loading does.
* **Until the new plugin has loaded, the old one plays.** `synth_is_bound` tells
  the two apart, so knobs and windows never act on the outgoing instance. Undo
  in that time, or after a failed load, keeps that instance: no reload, no gap.
* The plugin's window closes with it, and undo does not reopen it.
* A sampler key map, a drum kit and the bend range belong to the track, not to
  the instrument. A swap leaves them alone.
* A script that left the synths folder cannot come back: undo says so and drops
  that track's instrument steps.

### Track templates (v2440)

`src/ui/template_undo.rs`. Loading a template is one gesture with a part for
each thing it replaces: instrument, effect chain, volume, pan, gain and color.
`History::seal_as` gives the step its own name.

* **The chain part exchanges whole chains**, as the instrument part exchanges
  instruments, and with the same two workers for hosted plugins. Knobs turned
  without a step (MIDI) therefore survive on both sides.
* **Bindings and curves keep their slot numbers.** They drive whatever the
  template has in that slot and fit again after undo. The entry also remembers
  what the track's curves pointed at: an effect added after the load and undone
  again takes along a curve whose slot the template did not have.
* Windows of the old chain close and undo does not reopen them.
* The template window stays open after a load. It blocks the other shortcuts, but
  lets undo and redo through unless its name box has the keyboard.
* If one part cannot come back (its script was deleted), the rest does and the
  status line says which part is missing (`Edits::take_lost`).

### Tempo (v2450)

`src/ui/tempo_undo.rs`. The first section's bpm, beats and beat value are edits;
later sections are in the snapshot. A tempo curve and a MIDI knob move the first
section all the time, and in a snapshot each move would be a step.

* User seams call `App::tempo_edit`: the bar 1 marker, "Set value" and the MCP
  tools. Each call is one step, also when it sets all three numbers.
* **A top bar box is recorded when it is committed** (Enter or leaving it), not
  per key: on the way to 90 the box reads 9. It writes its text straight into
  the app, so `tempo_typed` keeps the value from before the first key. Undo
  from a MIDI pad or MCP while typing commits first, then takes it back. A
  press elsewhere ends the edit at once (`leave_on_press`), so a drag that
  starts there is the next step.
* If a knob or a curve replaces a half-typed value, nothing is recorded.
* **An open marker holds a copy of the numbers.** It follows the live tempo until
  the user types, and commits only the field that was typed in
  (`commit_marker`). It loses the focus without a change too; that must not
  split a drag, so an unchanged commit records nothing.
* The first section's click subdivision (`sub`) is a metronome setting and not
  undoable, also when `tempo.sections.set` writes it.
* Slooper has no tap tempo and no external sync. When they come, they must call
  the plain setters (`commit_grid_tempo`), like MIDI binds do.

### Piano roll

Note edits are edits on `Place::Roll(session)`, holding the whole pattern before
and after. `bpm` (project tempo mirror) and `len_ticks` (derived from the notes)
are not compared. MCP note tools record the same way.

* A **session** is the stretch between two saves of one roll. Its edits exist
  only in the open roll, so undo writes the roll.
* **Save** ties the session to the asset it wrote and starts the next one. From
  then on undo and redo of those edits write the asset (file, memory and engine),
  and the open roll too if it shows that same pattern. Switching the roll to
  another clip saves first, so it keeps its steps.
* **Closing** forgets the current session: its edits were never saved. `history_observe`
  notices that the session is gone, so every way to close a roll is covered.
* If the file cannot be written the answer is `Busy`, and nothing moves.

### Automation curves (v2490)

`src/ui/auto_history.rs`. Sessions, saving and closing work exactly as in the
piano roll; both use `SessionLog`. An edit holds the whole curve: target, length
and nodes. Name and snap settings are not part of it.

* **Edits are found by comparing**, after the editor has run and once more at the
  start of each frame, so keys, the target picker and the wheel are covered
  without a call of their own. A freehand stroke, a node drag, typing in a value
  box and a run of the wheel are one step each (`hold_edit`).
* While the editor's REC flag is set (nothing sets it today) nothing is
  recorded; a take counts once it has ended.
* **The value boxes must not change a curve by painting it.** egui clamps a value
  to the box's range by default. Right after an undo that would be a new edit
  and drop redo, hence `clamp_existing_to_range(false)`.
* The wheel on a curve in the arranger and MCP `automation.write` with an `asset`
  change the asset directly and record it the same way. They use a session that
  counts as saved from the start.
* Node edits in the arranger are recorded the same way, one step per click or
  drag (v3500). A step made on the asset is put back exactly as recorded, without
  the clean-up a save in the editor does.
* **Dragging a clip's right edge past the end of its curve changes the clip and
  the curve** (v3500). `clips_and_curves_step` makes that one step: the clips get a
  part of their own (`Place::Clips`) and the history base is moved along, so no
  snapshot follows. The curve grows when the edge is let go (`end_clip_edge`),
  and nothing is committed while an edge is held.
* Retargeting curves when effect slots move is part of the chain edit. When a
  script leaves the folder, slots move without a step: the recorded versions of
  the curves that were retargeted are renumbered in place (`History::revise`),
  so no curve step is lost.

### Sample settings (v2560)

`src/ui/sample_undo.rs`. The editor, the clip row and the canvas all end in
`se_commit_now`, which records the whole `SampleEdit` of one asset.

* **A setting step stores only settings.** Undo renders again from the source
  in `se_source`, so no audio is kept per step and no file is written.
* A step that differs only in loop, trim or envelope settings renders nothing
  (`SampleEdit::same_audio`).
* Apply to all is one step with a part for each recording it wrote.
* A canvas, slider or box gesture is one step (`se_user_commit`).
* Trim silence and quantize rewrite the audio itself. Their result is the new
  source and the settings it already contains go back to default (`se_bake`);
  sampler settings stay. The step holds the audio before and after, so earlier
  setting steps stay valid. After a save in between, undo leaves the asset
  unsaved.

### Drum grid (v3750)

`src/ui/drum_paint.rs`. Every change to the steps goes through `App::drum_edit`:
a click or stroke, the wheel (`hold_edit`), **x**, **clear all**, Delete over a
step, and MCP `settings.set` with `drum`. An edit holds the whole grid, which is
small. Nothing but the user writes it: playback, MIDI and automation do not.

* The kit, the target track and the subdivision are not part of it. Undo fits the
  grid to the pads and steps per bar of today.

### Plugin state

`vsthost/presets.rs` (v2420) keeps a journal per live instance. The factory
program picker and CLAP location/file loads put two revision handles in the
history at click time. The plugin owner fills them in one job: read, load,
read again. Each revision includes the program, shared chunk (when supported)
and normalized values, including tweaks still waiting for the next audio block.
Undo and redo look up the slot or synth afresh and post to that same queue.
An unfinished load returns `Busy`. Neither direction rebuilds the plugin or
stops processing. The history limit is 100 gestures, not a byte limit.

A named user preset is just a list of parameters. Its changed controls share
one ordinary parameter step. Inside a native editor, `KnobWatch` compares a
completed gesture with the state at editor open or the preceding gesture.
CLAP can also report a preset without a window. These are best-effort: a
plugin that exposes neither a program nor usable state can only return its
parameters. An unreported change outside an observed click may be missed.
No idle frame requests a chunk.

## What is undoable

Project snapshot (`ProjSnap`): the **arrangement** (every clip: position,
trim, fades, gain, color, lanes/child tracks) and the user-owned **binding
tables** — MIDI value binds (per-project), action MIDI binds + calibrations,
keyboard slot table, script actions (v3600). It also covers whole-chain enable flags and later tempo-map
sections. So: clip delete / cut /
paste / split / merge / move,
`C` clear-track, lane add/remove, binding clears and rebinds.

Piano roll notes: see "Piano roll" below.

Automation curves: see "Automation curves" above.

Effect chains: adding, removing, moving and muting a slot, on tracks and the
master, also through the `chain.*` MCP tools.

Instruments: choosing, swapping and removing a track's instrument.

Track templates: loading one, as a single step.

Tempo: bpm, beats and beat value of every section, from the boxes, the ruler
markers, Set value or MCP. MIDI bindings and tempo curves add nothing.

Mixer (v2200): volume, gain, pan, mute, solo, color (v2440), sidechain keys and their levels,
route, plugin-note route and master volume, from the mouse, a key, Set value or
MCP; also the sidechain sources picked for one effect. MIDI bindings and
automation playback add nothing.

Plugin parameters: see "Built-in effects and instruments" and "Hosted plugins"
above.

Drum grid (v3750): every step and its velocity.

Sample settings: fades, pitch, bend, stretch, reverse, ping-pong, loop, seam
curve, attack skip, tail cut, envelope, reset, apply to all, and Trim and
Quantize on a rack asset.

**Out of scope** (explicit): rack file removal (confirm-gated, the file
leaves the disk), takes being recorded, transport position,
window layout.

## Bound and clearing

* Bound: `HISTORY_CAP` = 100 entries of all kinds together (oldest evicted
  first). A snapshot entry is a whole snapshot (a clip is ~80 bytes), an edit
  entry is the values it changed.
* Cleared (history + redo, re-seeded on the next frame): **project load**
  (`apply_load`) and **asset removal** (`remove_asset_at` — asset ids are
  table indices, every stored snapshot's clip ids would dangle).
* Never persisted: the stack is session memory only.

## Keys

Two new rebindable slots, **appended** to the position-persistent table:
`MidiAction::Undo` = slot 108 (default `Ctrl+Z`), `MidiAction::Redo` = slot 109
(default `Ctrl+Y`). Both always hold a **Ctrl/Cmd combo**: a bare name in an
older table loads as Ctrl + that key (`HISTORY_SLOTS`). They sit behind
the confirm-dialog swallow (v356), the text-focus guard and the key-learn
modes. `Ctrl+Shift+<undo key>` is the fixed
redo alias (like F9 for the mixer flip), unless a slot is bound to it. A MIDI binding on either slot steps
the project history directly. Persisted 108-wide shortcut tables (v363)
migrate 1:1 (and 104-wide ones before that); the new pair defaults on load. Settings ▸ editing rows list both.

## Rejected designs

* Per-seam inverse operations (re-insert removed clips …): precise, but N
  seams × a bespoke inverse each, and any seam nobody wired is a silent hole.
* Snapshot only at the five listed destructive seams: a later,
  non-snapshotted edit would be silently reverted by Ctrl+Z.

* Every kind of change inside `ProjSnap`: undoing one edit would rewind every
  live-controlled knob, and plugin state would have to be read every frame.
* One `enum` with a variant per kind of edit: every new kind edits the same
  enum and the same `match`. An apply function keeps each kind in its own file.

Pins: `v377_*`, `v406_*`, `v2060_*`, `v2170_*`, `v2180_*`, `v2200_*`,
`v2240_*`, `v2270_hosted_*`, `v2430_*`, `v2440_*`, `v2450_*`, `v2490_*`, `v2560_*` and `v3750_*` in `ui::tests`, `ui::v2060_change_log_pins`,
`ui::v2170_chain_undo_pins`, `ui::v2180_param_undo_pins`,
`ui::v2200_mixer_undo_pins`, `ui::v2270_hosted_undo_pins`, `ui::v2430_instrument_undo_pins`,
`ui::v2440_template_undo_pins`, `ui::v2450_tempo_undo_pins`,
`vstedit::knobs::tests` and `history::tests`. `ui::v2270_real_editor_pins` turns
knobs in real plugin windows on a display of its own (see the file header).

## v650: focus follows paint

A piano roll owns its edit keys only while it is both *focused* (last primary
click landed in it) and *painted this frame*. A focused roll that stops
painting (docked panel collapsed, hidden behind a sibling tab) drops focus at
the top of `ui_root` (`roll_painted`). Since v2240 Ctrl+Z / Ctrl+Y are not among
those keys: they take the same step whether or not the roll is focused. Pins:
`v650_*`, `v2240_*`.
