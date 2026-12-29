# Undo / redo — design (v377)

Card t_ab112cd0 (REF-AUDIT-KEYS-R1). Ctrl+Z undoes, Ctrl+Shift+Z / Ctrl+Y
redoes. Code: `src/history.rs` (the stack), `ProjSnap` + `App::history_*`
in `src/ui.rs` (the detector), `roll_hist_observe` (the piano roll).

## Model: snapshot-at-rest

Every frame `handle_shortcuts` compares the live project state with the
history **base** (last committed state). When they differ **and no pointer
button is down**, the new state is committed as ONE undo entry. Consequences:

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

## What is undoable

Project-level stack (`ProjSnap`): the **arrangement** (every clip: position,
trim, fades, gain, color, lanes/child tracks) and the user-owned **binding
tables** — MIDI value binds (per-project), action MIDI binds + calibrations,
keyboard slot table. So: clip delete / cut / paste / split / merge / move,
`C` clear-track, lane add/remove, binding clears and rebinds.

Piano roll: each open roll buffer has its **own** stack over its `Pattern`
(note edits are buffer-local until SAVE). While the roll owns the keyboard,
Ctrl+Z / Ctrl+Y step that stack and never the project's. `bpm` (project tempo
mirror) and `len_ticks` (derived from the notes) are normalised, not edits.
The stack dies with the roll and is reset when the roll retargets another
asset.

**Out of scope** (explicit): rack file removal (confirm-gated, the file
leaves the disk), asset audio edits (sample editor, quantize-asset, takes
being recorded), mixer/FX/synth parameters, transport/tempo, window layout.

## Bound and clearing

* Bound: `HISTORY_CAP` = 100 entries (oldest evicted first). Entries are
  whole snapshots (a clip is ~80 bytes), so memory ≤ cap × project size.
* Cleared (history + redo, re-seeded on the next frame): **project load**
  (`apply_load`) and **asset removal** (`remove_asset_at` — asset ids are
  table indices, every stored snapshot's clip ids would dangle).
* Never persisted: the stack is session memory only.

## Keys

Two new rebindable slots, **appended** to the position-persistent table:
`MidiAction::Undo` = slot 108 (default `Ctrl+Z`), `MidiAction::Redo` = slot 109
(default `Ctrl+Y`). Both always hold a **Ctrl/Cmd combo**: a bare name in an
older table loads as Ctrl + that key (`HISTORY_SLOTS`). They sit behind
the confirm-dialog swallow (v356), the text-focus guard, the focused-roll
early return and the key-learn modes. `Ctrl+Shift+<undo key>` is the fixed
redo alias (like F9 for the mixer flip), unless a slot is bound to it. A MIDI binding on either slot steps
the project history directly. Persisted 108-wide shortcut tables (v363)
migrate 1:1 (and 104-wide ones before that); the new pair defaults on load. Settings ▸ editing rows list both.

## Rejected designs

* Per-seam inverse operations (re-insert removed clips …): precise, but N
  seams × a bespoke inverse each, and any seam nobody wired is a silent hole.
* Snapshot only at the five listed destructive seams: a later,
  non-snapshotted edit would be silently reverted by Ctrl+Z.

Pins: `v377_*` in `ui::tests` and `history::tests`.

## v650: focus follows paint

A piano roll owns the keyboard only while it is both *focused* (last primary
click landed in it) and *painted this frame*. A focused roll that stops
painting (docked panel collapsed, hidden behind a sibling tab) drops focus at
the top of `ui_root` (`roll_painted`), so Ctrl+Z / Ctrl+Y reach the project
history again instead of dying behind a roll nobody can see. Pins: `v650_*`.
