# Tempo map & time sections — design (v401)

> **Now shipped.** The tempo map and **+ time** sections are in the app. The text below is the design record.

Card t_e6b58301 (tm-design), head of the `tm-*` series. **Design only — no
engine/UI code ships with this doc.** The pin `v401_tempo_design_*`
(`src/quantize.rs` tests) keeps the doc honest: every anchor in § 13 must
still resolve in the tree, every anchor must be claimed by a migration card
in § 10, and the required sections must exist. When a migration card lands and
retires an anchor, it edits § 13 in the same commit.

User asks (2026-12-14, verbatim):

> "A full tempo mapping process, which allows projects to have multiple
> different time signatures and tempos throughout. Add a new button to add a
> new time section, with individually configurable time signatures and
> tempos."
> "Add a toggle for how assets are changed when passing through different
> time sections: preserve rhythm or preserve time."

## 0. Decisions at a glance

| # | Decision |
|---|----------|
| D1 | A project owns an ordered **TempoMap** of `TempoSection`s. Section 0 starts at bar 0; each later section starts at a **whole bar** (`start_bar`, 0-based measure count). Tempo/meter changes mid-bar are out of scope (Q3). |
| D2 | A section carries `bpm` (u32 20..=300, **quarter-note** BPM), `num` (1..=16), `den` (1,2,4,8,16), `sub` (click subdivision, today's `ProjMetro.sub`). Tempo ramps are out of scope (stepped sections only). |
| D3 | ONE conversion seam, new module `src/tempo.rs`: a `TempoMap` compiled per sample rate into an `Arc<CompiledMap>` (immutable, binary-searchable, RT-safe, no allocation on lookup). The scattered `beat_samples` / `unit_samples*` / `Pattern::spb` call sites migrate to it (§ 4). |
| D4 | **A one-section map is bit-identical to today.** The seam keeps BOTH legacy float formulas and BOTH legacy grid laws verbatim for section 0 (§ 3.3). A pin sweeps bpm 20..=300 × sr {44100, 48000, 96000}. |
| D5 | Project JSON: a new optional `tempo` object, written **only when the map has >1 section or a non-quarter beat**; `metro` stays and always mirrors section 0. Single-section files are byte-identical to today's. A multi-section file is stamped `version: 4` so an older build refuses it instead of silently dropping sections (§ 5). |
| D6 | **PRESERVE TIME = today's behavior** (clip keeps its wall-clock footprint and content speed; a map edit never moves it). **PRESERVE RHYTHM = clip keeps its beat position and beat length** (footprint and content warp with the map). |
| D7 | **READING CHECK — scope of the toggle:** stored **per clip** (`Clip.follow`), with ONE **project default** that the visible toggle sets and new clips inherit. Legacy/untagged clips load as `Time`. (Rejected: project-wide only — cannot mix drums that follow the grid with a vocal that must not; per-clip only — no single obvious toggle. Project-wide-only is a strict subset: if you want it, drop the clip-menu item, the stored form is unchanged. Q1.) |
| D8 | Audio preserve-rhythm **does not need a new dependency or code-exec**: the in-tree pure-Rust WSOLA (`sample_edit::wsola`) does it as an off-RT **bake**. Quality is the open question, not feasibility (§ 7). The card is NOT blocked. |
| D9 | The engine receives the map by the existing publish-with-generation pattern (`set_midi_assets` / `midi_gen` precedent). Realtime stays allocation-free. |
| D10 | Series: the manifest's 12 cards are confirmed in order but **amended to 17** (§ 10): split model, split toggle-audio, add `tm-callsites`, `tm-roll-axis`, `tm-toggle-auto`. |

## 1. What exists today (verified; anchors in § 13)

* ONE tempo. `ProjMetro { bpm, num, sub }` (E1) is the only persisted tempo;
  the UI holds it as three strings (`metro_bpm`, `metro_num`, `metro_sub`) and
  parses on every read (`App::bpm()` B1 clamps 20..=300, `beats()` B2 1..=16).
  The engine mirrors them in atomics (`metro_bpm/_sub/_num`, D1) set by
  `Cmd::SetMetro` (D2).
* Beat is implicitly a **quarter note**; `BEATS_PER_WHOLE = 4`. There is no
  denominator today — `num` is "beats per measure".
* Grid math lives in `quantize.rs` (A1–A6) and is called from ui.rs / MCP
  with the global bpm. A bar is `bar_samples()` (B3) = `round(beat_samples ×
  beats)`; the project length rounds up to a multiple of it (B11/B18).
* MIDI clips are placed in samples (`Clip`, F1) but their CONTENT is ticks
  (PPQ 480, F3) converted with the **pattern's own** `Pattern.bpm` (C1–C4).
* Audio assets are mono f32 buffers with **no tempo** (`Asset.data`).
* Automation curves are in samples (`Automation.len_samples`, F4); a clip
  window CLIPS the curve, never stretches (F5).
* Tempo automation (`master.tempo`, E12) writes the engine's `metro_bpm` (D9,
  D10): it drives only the metronome click spacing and the `SyncInfoV1`
  push to scripts. It never moves a clip or a note.

### 1.1 Four findings that shape the design

1. **Today's MIDI is already time-locked.** The roll re-stamps
   `pat.bpm = project bpm` every frame while open (C14), but `Pattern.bpm` of
   a *saved* pattern is frozen: changing the project tempo does NOT retime
   existing MIDI clips (nothing walks `assets[].pattern.bpm`). So today's
   behavior ≡ PRESERVE TIME for MIDI, with `Pattern.bpm` as the *authored
   timebase*. This is the back-compat anchor: legacy clips load as `Time`
   and nothing changes. One nuance the migration must keep: OPENING a clip
   in the roll re-stamps `pat.bpm` with the current project tempo (the
   retarget path near C14) and a save writes that back, so a roll edit
   re-bases that pattern's timebase. Under a map the stamp becomes "the
   tempo of the section the clip starts in" (tm-roll-axis).
2. **Two different float formulas for "samples per beat".**
   `quantize::beat_samples` = `60.0 * sr / bpm` (A1) but `Pattern::spb` =
   `60.0 / bpm * rate` (C1). They differ in the last ulp for **213 of 843**
   (sr, bpm) pairs (measured 44100/48000/96000 × 20..=300). Unifying them
   would flip `round()` in `ticks_to_samples` on rare .5 boundaries — not
   bit-identical. The seam keeps both (§ 3.3).
3. **Two grid laws coexist.** *Integer-bar law*: `bar_samples()` rounds to an
   integer and `total_len`/snap/drum steps use multiples of it (B3, B11,
   B12, A5). *Float-beat law*: the ruler, `pos_label`, the metronome
   `sub_len` and `auto_nudge` use the unrounded `beat_samples` (B6, B9, B10,
   D3). They drift apart by ≤ 0.5 sample per bar. Both must survive for
   section 0 (§ 3.3).
4. **Clip lengths of MIDI clips are position-independent only because the
   tempo is global.** `Asset::timeline_len` (C6) and the RT `alen` (C7) take
   an asset id, not a clip. Under PRESERVE RHYTHM a MIDI clip's length depends
   on WHERE it sits (which sections it crosses) → every id-only length lookup
   (40 `asset_len(` call sites in ui.rs; 3 in assets/arrange) needs a
   clip-aware twin (§ 6.4).

## 2. Data model

```text
TempoSection { start_bar: u32,  // 0-based measure index; section 0 == 0
               bpm: u32,        // 20..=300, quarter-note BPM
               num: u8,         // 1..=16 beats per bar
               den: u8,         // 1|2|4|8|16 (beat = 1/den note)
               sub: u8 }        // clicks per beat (SUBDIVISIONS steps)
TempoMap     { sections: Vec<TempoSection> }  // len 1..=64, start_bar strictly increasing, [0].start_bar == 0
```

* `bpm` is **quarter-note BPM** regardless of `den` (a 6/8 bar at 120 is 3
  eighths = 1.5 quarters = 0.75 s). Quarter is the unit of `PPQ` (480), so
  tick↔beat stays `ticks / PPQ` in every meter. `beat_q = 4/den` quarters per
  beat; `bar_q = num × beat_q`. `den = 4` reproduces today exactly (`beat_q =
  1.0`, `bar_q = num`). Compound-meter pulse (dotted-quarter) is Q2.
* `bpm` stays an integer in v1 (matches `ProjMetro`, the engine atomic, the
  automation round). Widening to fractional BPM is additive later (Q4).
* Bounds mirror today's clamps: bpm 20..=300 (`App::bpm`, `SetMetro`,
  `target_range`), num 1..=16, sub 1..=16. 64-section cap (like the v391
  `SNAP_CUSTOM_CAP` precedent) keeps lookups and the editor bounded.
* A section has no end: it runs to the next `start_bar` (the last runs
  forever). Therefore sections are always whole bars, the downbeat of the
  next section is a barline, and "insert a section" = "split the bar range at
  bar B" — the simplest model that fully serves both asks.
* Edits are map-level operations (pure fns on `TempoMap`): `insert(bar, …)`
  (inherits the previous section's values), `set(idx, …)`, `remove(idx)`
  (the previous section extends), `move_start(idx, bar)`. Section 0 cannot be
  removed or moved.

### 2.1 Compiled form (the thing everything reads)

`TempoMap::compile(sr) -> CompiledMap` precomputes, per section k:
`start_bar`, `start_q` (cumulative quarters, exact f64 — `bar_q` is a dyadic
rational so the sum is exact), `start_s_f` (cumulative exact f64 samples),
`spq_grid` (= `60.0 * sr / bpm`, A1's formula) and `spq_tick` (=
`60.0 / bpm * sr`, C1's formula), `bar_int` (= `round(num·beat_q·spq_grid).max(1)`, B3's
law), `num`, `den`, `sub`. `start_s_f` is built from the **exact** bar length
(`bars_j × bar_q_j × spq_grid_j`), so adding or editing a later section never
moves an earlier boundary and the sample↔quarter map is exactly continuous and
monotone. ≤ 64 entries → `partition_point` binary search, no allocation.
The compiled map is rebuilt at publish time (edit rate), never in RT.

## 3. The seam: `src/tempo.rs`

### 3.1 Surface (names are the design; exact signatures are tm-model-a's)

| Group | Functions (all take `&CompiledMap`) |
|-------|-------------------------------------|
| section lookup | `section_at_sample(s)`, `section_at_bar(b)`, `section_bounds(k)` |
| sample ↔ beats (float-beat law, continuous across sections) | `samples_to_q(s) -> f64`, `q_to_samples(q) -> f64` (quarters, absolute from bar 0) |
| bar/beat read-out | `bar_beat(s) -> (bar, beat_in_bar, frac)` (replaces `pos_label` math, B9) |
| integer-bar law | `bar_len_at(s) -> u64` (replaces `bar_samples()`, B3), `bar_edge_at_or_after(s)`, `round_up_to_bar(s)` (B11/B18), `bar_edge(k, j)` |
| grid units | `unit_at(s, denom) -> f64` (replaces `unit_samples`/`unit_samples_denom`, A2/A3/B4/B5), `snap(s, denom)` (replaces `snap_start`, A5, section-aware: grid lines restart at each section's first barline), `denominator_fits_at(s, denom)` (A4) |
| tick domain (PRESERVE RHYTHM only) | `walk_ticks(clip_pos, ticks) -> u64` and `walk_len(clip_pos, len_ticks)` — the "relative walk" of § 6.2 |
| metronome | `next_click_at_or_after(s) -> Click { sample, downbeat, beat_in_bar }` (D3–D5) |
| sync push | `sync_at(s) -> (bpm, bar_q, pos_beats)` for `SyncInfoV1` (D6–D8; ABI unchanged for den = 4) |

### 3.2 Boundary and snap conventions

* A section's bars are laid at `bar_int` spacing from its integer start
  `round(start_s_f)`; the section boundary (= next section's rounded start)
  closes the last bar, which may be shorter/longer than `bar_int` by at most
  `bars/2 + 1` samples. Edges are strictly increasing.
* `snap(s, denom)` snaps within the section containing `s`, grid lines at
  `section_start + i·unit`, clamped to the section end, so every downbeat is
  reachable at any 1/N.
* Metronome clicks of section k stop at the boundary; the next section's click
  0 is its downbeat. Accent = `beat_in_bar == 0`, where the bar restarts at
  every section start (bar-aligned sections make this free).

### 3.3 Bit-identity law for section 0 / single-section maps

For a map with ONE section the seam must return the exact bits of today's
functions:

| Seam call (1 section) | Legacy expression it must equal |
|---|---|
| `q_to_samples`, grid float domain | `quantize::beat_samples(sr, bpm)` = `60.0 * sr / bpm` (A1) |
| tick domain | `Pattern::spb` = `60.0 / bpm * rate` (C1), then `.round()` |
| `bar_len_at` | `(beat_samples × beats).round().max(1.0) as u64` (B3) |
| `unit_at(s, n)` | `unit_samples_denom` (A3) — `4x` and `/4` are exact power-of-two scalings, already pinned by v389 |
| `snap`, `round_up_to_bar` | `snap_start(pos, unit)` / `round_up_to(max_end, bar)` with the integer bar |
| click spacing | `60.0·sr / bpm / sub` (D3) |

Pin: sweep bpm 20..=300 × sr {44100, 48000, 96000} × sub {1,2,3,4,6,8},
compare `to_bits()`. During the migration `beat_samples`/`unit_samples*`/
`Pattern::spb` become thin section-0 shims; a source pin then forbids NEW
direct calls (concat-split needles, active-scan law — the v176 tripwire
lessons).

## 4. Call-site inventory

Every anchor in § 13 is a verified `file @@ needle` pair; ids group as:

* **A** — quantize.rs grid primitives (6)
* **B** — UI/MCP/arrangement grid maths (18): the `bar_samples()` family has
  18 callers in ui.rs + 3 in `ui/mcp_*.rs`; `beat_samples` is called 6× in
  ui.rs (+1 MCP); `unit_samples_denom` 6× in `ui.rs` and once in
  `ui/auto_inner.rs` (B8).
* **C** — tick domain (14): `ticks_to_samples` has 20 sites in `audio/mod.rs`
  (4 render fns), 14 in ui.rs; `samples_to_ticks` 2 in ui.rs; `len_samples`
  is also used by `Asset::timeline_len`.
* **D** — engine metronome/sync (10)
* **E** — project/config/publish/undo/automation target (12)
* **F** — content models the toggle touches (8)

Non-obvious hidden consumers (found by grep, NOT by the manifest's list):
`App::total_len` + `Arrangement::total_len` (bar round-up, B11/B18),
`DrumKit::step_samples` (B12), `overlay_metro_clicks` (B13, hard-wired 4/4:
`% 4`), the bounce-to-one-pattern merge (C9, flat spb), SMF export
(C5, one tempo meta), `mcp_automation len_bars` (B17) and the roll's time
axis / playhead (C12–C14).

## 5. Project JSON and back-compat

```jsonc
// today (unchanged for one quarter-beat section, byte-identical):
"metro": { "bpm": 120, "num": 4, "sub": 3 },
// added ONLY when sections.len() > 1, or section 0 has den != 4 (v1380):
"tempo": { "sections": [
  { "start_bar": 0,  "bpm": 120, "num": 4, "den": 4, "sub": 3 },
  { "start_bar": 16, "bpm": 90,  "num": 6, "den": 8, "sub": 3 } ],
  "follow_default": "time" }
```

* `metro` ALWAYS mirrors section 0 (`bpm/num/sub`). Loader rule: `tempo`
  absent → `TempoMap` = ONE section from `metro` (`den 4`, `start_bar 0`) =
  today's behavior. `tempo` present but invalid (unsorted, section 0 not at
  bar 0, out-of-range) → clamp/repair, never reject (the `normalize` law
  the repo already uses for Automation nodes).
* `Project.tempo: Option<ProjTempo>` is `#[serde(default,
  skip_serializing_if = "Option::is_none")]`; there is no
  `deny_unknown_fields` anywhere (grep-verified), so an old build parses a new
  file without error — and would SILENTLY drop the sections on re-save.
  Therefore: `Project::file_version()` = 4 iff sections are saved, else
  3 (E2/E3 — the existing `version > VERSION` guard then refuses a
  multi-section file in an old build with a clear message). `VERSION`
  becomes 4; single-section quarter-beat saves keep writing 3.
* v1380: a lone section with `den != 4` is saved, stamped 4 and compiled like
  a multi-section map (grid, snap, roll). The engine keeps its one-tempo
  path for it and only scales the beat by `4/den` (`CompiledMap::lone_den`).
* `ProjClip` gains `follow` (`#[serde(default)]` → `Time`) in tm-toggle-model;
  the project-level `follow_default` lives inside `tempo` (so it too is
  absent for single-section files).
* `Config.metro_bpm/_num/_sub` (E10) stay: they are the *last-used boxes /
  new-project defaults*, not project state. The `settings.set` keys (E11)
  stay aliases of section 0.
* Undo: `ProjSnap` (E9) gains the `TempoMap` (snapshot-at-rest already
  diffs state, so keys, menus, drags and MCP tools are covered uniformly). A
  map edit and its clip `retime` (§ 6.5) happen in the same frame = ONE entry.
* `playhead`, loop region, record positions are **time-anchored** samples
  and never retimed (transport is wall-clock).

## 6. PRESERVE RHYTHM vs PRESERVE TIME

### 6.1 Definitions

Let `M` be the map. A clip `c` has start sample `pos`, content, and a mode
`follow ∈ {Time, Rhythm}`.

* **PRESERVE TIME (`Time`)** — the clip's wall-clock footprint
  `[pos, pos+span)` and its content's wall-clock layout are independent of
  `M`. A map edit never moves, resizes or retimes it. The bars/beats it
  covers are whatever the map says there. For MIDI the tick→sample
  conversion is the pattern's own authored `Pattern.bpm` — **exactly
  today's code path** (C2–C4 untouched).
* **PRESERVE RHYTHM (`Rhythm`)** — the clip's *beat* position and *beat*
  length are the invariant. Its start is `B0 = M.samples_to_q(pos)`; content
  is laid out in quarters from `B0` and mapped to samples through `M`, so
  across a tempo change notes/audio compress or stretch with the grid, and
  the clip's wall-clock length changes. A map edit **moves and resizes** the
  clip (§ 6.5).

### 6.2 Per content kind

| | MIDI clip | Audio clip | Automation clip |
|---|---|---|---|
| **Time** | notes at `pos + ticks_to_samples(t)` with `Pattern.bpm` (today). Length = `Pattern::len_samples` or `play_len`. | plays 1:1 from `cut`, length `play_len`/rest of source (today). | window over the curve in samples (`clip_source_pos`, F5; today). |
| **Rhythm** | a note at tick `t` sounds at the sample reached by **walking** `t` ticks from `pos` through the sections (relative-walk law below). Length = `walk(len_ticks)`. | the source plays through **time-stretch**: in a section with tempo `b`, stretch factor (output/input) = `native_bpm / b`; the clip's length in beats is `native_len_beats`. | curve time is warped by the same piecewise factor (`native_bpm / b`): evaluate the curve at the inverse-mapped time. No DSP. |
| trims/fades | `cut` is interpreted in the **authored** timebase (ticks at `Pattern.bpm`); `pre_pad`, `play_len`, `fade_in/out` are timeline quantities → converted through beats on retime. | `cut` = source samples (unstretched); timeline-facing fields converted through beats on retime. | same as audio. |

**Relative-walk law (MIDI Rhythm).** Start at the section containing `pos`
with cursor `cur = pos`. Convert ticks at that section's `spq_tick`;
if the span would pass the section's end sample, consume only the ticks that
fit, set `cur` = the boundary, and continue the remainder at the next section's
`spq_tick`. A clip that never crosses a boundary therefore computes exactly
`pos + round(spq_tick · t / PPQ)` — bit-identical to `Pattern::ticks_to_samples`
when `Pattern.bpm == section bpm`. (Rejected: converting through absolute
quarters `samples_to_q(pos)`→`q_to_samples`: the float round-trip through
two different spq formulas perturbs even the single-section result.)

**Native tempo for Rhythm audio/automation.** Neither carries a tempo today.
Design: `Clip.native_bpm: Option<u16>` (additive, `serde(default)`), stamped
with the section tempo at the moment the clip is recorded/imported/created;
`None` (legacy, or a clip never stamped) = "the tempo of the section the clip
STARTS in", so such a clip plays 1:1 where it starts and warps only after it
crosses into a differently-tempo'd section. Re-stamping is a clip-menu action
(Q5: tap/detect is out of scope).

### 6.3 The tempo-automation target

`master.tempo` automation stays what it is: an **override of the playing
section's bpm for the metronome and for `SyncInfoV1` only**. It never moves
clips or notes in either mode (it does not today). Clips whose target is
`master.tempo` are always `Time`. Hosted plugins get the same tempo, and an
export hands it to effects and plugins along the timeline as playback does
(v2550). Whether that target should be retired in favor of the map is Q6.

### 6.4 Where lengths become position-dependent

Under `Rhythm` a MIDI clip's span depends on `pos`. Id-only length lookups
(C6, C7, B11 `asset_len`, `Arrangement::total_len(alen: &dyn Fn(u32) ->
u64)`) need clip-aware twins (`clip_span(&Clip)`); the RT path already has
the clip in hand (C7's closure receives it). Two options for the ~40 ui.rs
sites; **tm-toggle-midi starts with a spike** that counts the sites that
truly have a `Clip` at hand and picks:
(i) *clip-aware span everywhere* (recommended — keeps "play_len = None tracks
the pattern, so a roll edit that grows the pattern grows the clip");
(ii) *materialize `play_len = Some(walk_len)`* at retime time so the 40 sites
keep seeing samples — cheap, but loses auto-grow. Decide in the spike; the
model fields allow both.

### 6.5 Retime (the edit-time half of the toggle)

`tempo::retime(&mut Arrangement, old: &CompiledMap, new: &CompiledMap, assets)`
is a **pure function** applied when the map changes (add/remove/move a
section, change a section's bpm/num/den):

* for each `Rhythm` clip: `B0 = old.samples_to_q(pos)`; `pos' =
  round(new.q_to_samples(B0))`; the same for `pre_pad`, `play_len`,
  `fade_in`, `fade_out` as beat *intervals* anchored at the clip's own
  start; audio/automation source fields untouched;
* `Time` clips: untouched;
* overlapping results are fine — slooper stacks overlapping clips additively
  (and the v219 overlap crossfade exists); retime never resolves collisions.
* Idempotent (`retime(a→a)` is the identity) and invertible up to sample
  rounding; pinned both ways.

Moving a single clip across a section boundary in the UI needs no retime:
dragging edits sample fields at the CURRENT map; the engine reads the
clip's mode at play time.

### 6.6 Per clip or project-wide? (READING CHECK — my reading)

"a toggle for how assets are changed when passing through different time
sections" → I read it as ONE two-state switch the user flips, and I make it
**per clip with a project default**. The toggle the user sees in the section
UI sets the project default (and, on click, offers "apply to all clips");
each clip's context menu carries "Follow tempo: Rhythm | Time" to override.
Stored: `Clip.follow` and `tempo.follow_default`. Legacy files: every clip
`Time`. New projects: default `Time` (zero surprise) until the user flips it
(Q1: recommend `Rhythm` for MIDI-only default?).

**New-clip inheritance (v440).** Every genuinely NEW clip (record take, MIDI
take, rack/OS drop, drum commit, automation drop, MCP place, rack-asset
paste) is built by `App::new_clip` and starts with the project
`follow_default`. COPIES keep their source: duplicate/paste carry the source
clip's `follow` (a copy of a Rhythm clip stays Rhythm, a Time copy stays Time
under a Rhythm default), and a merge keeps the earliest clip's mode. A `Time`
default is byte-identical to the legacy `Clip::new`.

## 7. Audio time-stretch need

**Does PRESERVE RHYTHM for audio need a stretch engine? Yes — and one
already exists.** `sample_edit::wsola` (F6) is a pure-Rust, FFT-free,
mono-f32 WSOLA (Hann 2048-window, best-continuity search) driven by
`SampleEdit.stretch` (clamp 0.05..=20.0 in `render`, UI 0.25..=4); pitch
preserved. `audio_io::resample_to` (F8) and `sample_edit::resample_to` are
varispeed (pitch moves with the ratio) — available as a fallback, NOT
acceptable as the default. So:

* **No new dependency, no code-exec → this card does not block.**
* Needed new code (not in this card): (a) a *piecewise-factor* render
  `render_warped(src, sr, &[Segment { in_len, factor }])` = per-segment
  `wsola` with a short equal-power seam crossfade — pure, pinned against
  synthetic signals the way v63's `wsola_periodic_tone` is; (b) an **off-RT
  bake** with a content-addressed cache keyed `(asset id, cut, play_len,
  native_bpm, map signature)` and a bake-state indicator; (c) a publish seam
  that gives the engine the baked buffer per `Rhythm` audio clip (a table
  parallel to the arrangement published with `Cmd::SetProject`; the exact
  shape is tm-toggle-audio-b's decision after a spike — clips have no
  stable id, so keying by `(track, lane, index)` is the thing to avoid).
  The engine stays untouched in its inner loop: it plays an ordinary buffer.
* **Clips whose ratio is 1.0 never bake** (single-section projects, clips
  that do not cross a differently-tempo'd section): zero cost, zero risk.
* Cost: WSOLA scans ~256 candidates × 512 samples per 1024-sample hop ≈ 130
  ops/sample ≈ 6 M ops per second of audio — a 10-minute bake is seconds of
  background CPU. Must run off the GUI thread with a "baking…" clip badge.
* Quality limits (why Q7 exists): WSOLA is best on monophonic/periodic
  material, smears transients and chords outside ~0.5×–2×; the editor's UI
  already clamps 0.25–4. Kicks/hats are the weak spot. A higher-quality
  engine (a Rubber Band / Signalsmith-class library) would be a **new
  dependency** (GPL for Rubber Band — licensing) and would need your
  approval; it is NOT required for v1.

## 8. Engine / realtime notes

* Publish: `Cmd::SetTempoMap(Arc<CompiledMap>)` + `Engine::set_tempo_map` +
  a `tempo_gen: AtomicU64`; the RT `Proc` snapshots on a gen change with
  `try_lock`, exactly like `midi_cache`/`midi_gen` (E7/E8). Every RT conversion
  is a binary search over ≤ 64 entries — zero allocation. The RT `Proc`
  literal must be seeded (hard rule): the snapshot field is initialized from
  `engine.tempo_map()`.
* Metronome (D3–D5): replace the single `sub_len` and `idx`-modulo accent
  with a cursor: `next_click_at_or_after(pos)` on start/seek/loop-wrap
  (D5 re-anchor), then advance by the current section's click spacing; stop at
  the section end, restart at the next downbeat. `auto.tempo` (D9/D10) keeps
  today's meaning: it substitutes the playing section's bpm for click spacing
  while a tempo curve sounds (Q6).
* `SyncInfoV1` (D6–D8): `block()` currently derives `pos_beats = pos·bpm/
  (60·sr)`. With a map it must be passed the continuous quarter position
  (`samples_to_q`), the playing section's `bpm`, and `beats_per_bar = bar_q`.
  **ABI unchanged** (field meanings are identical for 4/4 and single-section
  projects; `den ≠ 4` just reports the bar length in quarters). No ABI bump.
* Offline renders (`audio/export_clock.rs`, D7, and the MIDI stagers C8) must
  use the SAME compiled map so export == playback.
* MIDI note staging for `Rhythm` clips (C8, 4 render fns × 20 conversion
  sites) goes through `walk_ticks`; `Time` clips keep the legacy path
  byte-for-byte.

## 9. Interaction designs (from the user's seat)

1. **"+ Section" chip strip + button (chosen).** A `+ Section` button beside
   the tempo boxes inserts a section at the playhead's bar (snapped to the
   bar), opens an inline popover with *bar · bpm · num/den · sub · delete*;
   sections show as coloured chips along the top of the ruler, click a chip to
   edit. The existing bpm/beats boxes edit the section under the playhead
   (a small `§n` tag shows which; single-section projects look exactly like
   today). Right-click the ruler → "Insert time section here…" is the cheap
   second path. No new keyboard bindings in v1 (Q8).
2. **A dedicated tempo-track lane** (Cubase/Logic style). Rejected: a new lane
   type, a new editor and new hit-testing for what the user asked as "a
   button".
3. **A modal "Tempo map…" table editor.** Rejected as the primary path
   (breaks the draw-on-the-grid feel), but its row form is what the chip
   popover reuses.

The toggle (D7) sits in the same popover (project default + "apply to all")
and in each clip's context menu.

## 10. Series slicing — confirm / amend

Manifest (12 cards) is **confirmed in order**, amended as follows. New cards
are suggestions for the orchestrator to file (card-sizing law: one ask each).

| Key | Lane | Depends | Anchors it migrates / owns |
|---|---|---|---|
| tm-design (this) | feature-creator | — | — |
| **tm-model-a** (split from tm-model) | feature-creator | design | `src/tempo.rs` pure seam + compile + bit-identity sweep; A1, A2, A3, A4, A5, A6, C1, C2, C3, C4 become section-0 shims |
| **tm-model-b** (split) | feature-creator | model-a | `Project.tempo` JSON + `file_version()` law, `App.tempo` field (boxes bind to section-at-playhead), `ProjSnap`, section edit fns; B1, B2, E1, E2, E3, E4, E9, E10 (Config boxes stay last-used defaults) |
| **tm-callsites** (NEW) | feature-creator | model-b | migrate B3, B4, B5, B6, B7, B8 (now in `ui/auto_inner.rs`), B11, B12, B18 to positional seam calls without changing painting; single-section bit-identical; ui.rs hotspot, so it runs BEFORE the painters |
| tm-engine-timeline | feature-creator | model-b | publish seam E7, E8; sync push D6, D7, D8; length lookups C6, C7 |
| tm-engine-metro | feature-creator | model-b | D1, D2, D3, D4, D5, D9, D10, E12 |
| tm-grid-ui | ui-designer | **callsites** | painters B9, B10, B13 + section chips on the ruler |
| tm-add-section-button | ui-designer | grid-ui | E5, E6 (the box→section commit path), button + popover |
| **tm-roll-axis** (NEW) | ui-designer | add-section-button | roll time axis/playhead C12, C13, C14 (shows the clip's start-section tempo; straddling display = Q9) |
| tm-mcp | feature-creator | model-b | tools `tempo.get/add_section/set_section/remove_section`; `transport.get/set` bpm/beats = section-0 alias + optional `section`; B14, B15, B16, B17, E11 |
| tm-toggle-model | feature-creator | model-b | `Clip.follow`, `ProjClip`, `follow_default`, pure `retime`, `Clip.native_bpm`; F1, F2 |
| tm-toggle-midi | feature-creator | toggle-model + engine-timeline | spike (§ 6.4) then Rhythm MIDI: C8, C10, C11, F3; deferred: C5, C9 |
| **tm-toggle-auto** (NEW — manifest gap) | feature-creator | toggle-model + engine-timeline | Rhythm automation: warped `clip_source_pos`; F4, F5 |
| **tm-toggle-audio-a** (split) | feature-creator | model-a | pure `render_warped`; F6, F7, F8 (reference only) — no engine, can start early |
| **tm-toggle-audio-b** (split) | feature-creator | audio-a + toggle-model + engine-timeline | bake cache + publish + badge |
| tm-toggle-ui | ui-designer | toggle-model | project-default toggle, "apply to all", clip menu item |

Dependencies that are single-parent become native links; the two multi-parent
cards (`tm-toggle-midi`, `tm-toggle-auto`, `tm-toggle-audio-b`) stay
manifest-gated, "DONE *and MERGED*" as the manifest rule says. Remaining
ui.rs cards (callsites → grid-ui → add-section-button → roll-axis) are
chained on purpose: ui.rs is a 117 k-line collision hotspot and parallel
lanes have already tripped over each other there. Deferred (not carded —
out of the user's ask, listed so they are decisions, not accidents):
**C5** SMF export writes one tempo meta; **C9** the bounce-to-one-pattern
merge keeps a single `Pattern.bpm` (warn on multi-section maps); both are Q9.

## 11. Pin plan (what each card must prove — vNN_ numbers are the cards')

* model-a: single-section bit-identity sweep (§ 3.3); two-section
  continuity/monotonicity of `samples_to_q`/`q_to_samples`; `retime`-free
  properties (idempotent compile; adding a later section never moves an
  earlier boundary).
* model-b: JSON round-trip; legacy file ⇒ one section; single-section save
  is byte-identical to today's; multi-section save is version 4 and an
  old-version guard rejects it; invalid `tempo` repairs; undo of a map edit.
* callsites / grid-ui: every migrated site equals the legacy value with one
  section; headless clicks through `frame()` (add chip, edit chip) once the
  UI cards land.
* engine-metro/timeline: click positions + accents across a boundary (real
  `Proc`-adjacent helpers, per the "RT value needs an Engine method" rule);
  loop-wrap re-anchor; sync push continuity.
* toggle-*: Rhythm vs Time footprint after a map edit; straddling clip;
  retime idempotence; `Time` path bit-identical to legacy.
* Every card: Linux + gnullvm clippy-zero, Windows-native full suite is the
  parity verdict, no `join("a/b")` path compares, no Unix-only paths.

## 12. Open questions (need the user; none block the design)

1. **Q1 — toggle scope.** Per clip with a project default (my reading) or
   strictly project-wide? And the default for NEW projects: `Time`
   (recommended: zero surprise) or `Rhythm` for MIDI?
2. **Q2 — compound meters.** Does 6/8 pulse in eighths or dotted quarters
   (affects metronome accents and "beat" units)? v1 pulses every `1/den`.
3. **Q3 — mid-bar changes.** Sections are whole-bar-aligned; do you need a
   tempo change at beat 3 of a bar?
4. **Q4 — fractional BPM** (e.g. 97.5)? v1 keeps integer.
5. **Q5 — native tempo of existing audio.** Stamp = project tempo at
   record/import; tap-tempo / detect is out of scope. OK?
6. **Q6 — `master.tempo` automation.** Keep it as a metronome/sync override,
   or retire it now that the map exists?
7. **Q7 — stretch quality.** Is in-tree WSOLA good enough for v1, or do you
   want a vetted external stretch library (new dependency, licensing review)?
8. **Q8 — keyboard.** Any key for "add section at playhead"?
9. **Q9 — deferred surfaces.** SMF export (C5), merge-to-one-pattern (C9),
   roll display of a straddling clip: acceptable to ship as documented gaps?

## 13. Anchors (verified by the v401 pin — `file @@ needle @@ role`)

```anchors
src/quantize.rs @@ pub fn beat_samples(sr: u32, bpm: u32) -> f64 @@ A1 samples/beat — `60*sr/bpm` (≈L18)
src/quantize.rs @@ pub fn denom_of_steps(steps: u32) -> u32 @@ A2 grid unit by steps/beat (retired v890: steps map to 1/N via denom_of_steps, unit = A3)
src/quantize.rs @@ pub fn unit_samples_denom(sr: u32, bpm: u32, n: u32) -> f64 @@ A3 grid unit by 1/N (v389) (≈L57)
src/quantize.rs @@ pub fn denominator_fits(sr: u32, bpm: u32, n: u32) -> bool @@ A4 1/N >= 1 sample guard (≈L113)
src/quantize.rs @@ pub fn snap_start(pos: u64, unit: f64) -> u64 @@ A5 constant-unit snap (≈L119)
src/quantize.rs @@ pub fn quantize_take(buf: &[f32], unit: f64) @@ A6 take quantise by one unit (≈L214)
src/ui.rs @@ fn bpm(&self) -> u32 { @@ B1 App::bpm — parses the top-bar box (≈L8009)
src/ui.rs @@ fn beats(&self) -> u32 { @@ B2 App::beats — beats/measure box (≈L8017)
src/ui.rs @@ fn bar_samples(&self) -> u64 { @@ B3 THE bar length (constant) — 18 callers in ui.rs + 3 MCP (≈L8027)
src/ui.rs @@ quantize::unit_samples_denom(self.sample_rate, self.bpm(), self.q_denom()) @@ B4 App::q_unit (≈L8034)
src/ui.rs @@ quantize::unit_samples_denom(self.sample_rate, self.bpm(), self.snap_denom()) @@ B5 App::snap_unit (≈L8130)
src/ui.rs @@ let beat_s = quantize::beat_samples(sr, bpm); @@ B6 auto_nudge (v363) (≈L5471)
src/ui.rs @@ let beat_s = quantize::beat_samples(self.sample_rate.max(1), bpm).max(1.0); @@ B7 automation editor bars view (≈L14864)
src/ui/auto_inner.rs @@ quantize::unit_samples_denom(self.sample_rate.max(1), bpm, ed.snap_denom()) @@ B8 automation editor snap unit (≈L333)
src/ui.rs @@ fn transport_bar_beat(app: &App, pos: u64) -> (u64, u64) { @@ B9 pos_label (bar.beat read-out, sectioned since v1340)
src/ui.rs @@ let beat_px = quantize::beat_samples(sr as u32, app.bpm()) * (px / sr); @@ B10 timeline ruler/grid painter (≈L40205)
src/ui.rs @@ fn total_len(&self) -> u64 { @@ B11 project length rounds up to a bar (≈L8215)
src/ui.rs @@ fn step_samples(&self, bar: u64, beats: u32) -> u64 { @@ B12 drum step grid per bar (≈L525)
src/ui.rs @@ fn overlay_metro_clicks(buf: &mut [f32], sr: u32, sec_per_beat: f32, lead: usize) @@ B13 preview metronome overlay (hard 4/4) (≈L16599)
src/ui/mcp_transport.rs @@ super::transport_bar_beat(app, pos) @@ B14 transport.get bar/beat read-out (sectioned since v1340)
src/ui/mcp_transport.rs @@ super::transport_bar_start(app, b) @@ B15 transport.set bar -> sample (sectioned since v1340)
src/ui/mcp_clips.rs @@ (b - 1).saturating_mul(app.bar_samples()) @@ B16 clips bar -> sample (≈L262)
src/ui/mcp_automation.rs @@ (b * app.bar_samples() as f64).round() as i64 @@ B17 automation len_bars (≈L355)
src/arrange.rs @@ pub fn total_len(&self, alen: &dyn Fn(u32) -> u64, bar: u64) -> u64 @@ B18 arrangement length / bar round-up (≈L436)
src/midipat.rs @@ pub fn spb(&self, rate: u32) -> f64 { @@ C1 samples/beat — `60/bpm*rate` (NOT bit-equal to A1) (≈L737)
src/midipat.rs @@ pub fn ticks_to_samples(&self, ticks: u32, rate: u32) -> u64 { @@ C2 tick -> sample (rounded) (≈L741)
src/midipat.rs @@ pub fn samples_to_ticks(&self, samples: u64, rate: u32) -> u32 { @@ C3 sample -> tick (rounded) (≈L745)
src/midipat.rs @@ pub fn len_samples(&self, rate: u32) -> u64 { @@ C4 pattern span in samples (≈L750)
src/midipat.rs @@ let us = (60_000_000u32 / self.bpm.max(1) as u32) @@ C5 SMF export: ONE tempo meta (≈L890)
src/assets.rs @@ (Some(pat), _) => pat.len_samples(sample_rate.max(1)), @@ C6 Asset::timeline_len (≈L66)
src/audio/mod.rs @@ Some(Some(pat)) => tc.alen(pat, c, sr), @@ C7 clip length of a MIDI clip (v420: via TickCtx; selection render) (≈L3379)
src/audio/mod.rs @@ let Some((on, len_s)) = tc.place_note(pat, cl, note, span, sr) else { continue }; @@ C8 (v420 DONE: TickCtx walk; v3130: via `TickCtx::place_note` / `place`, stretch included) RT/offline note scheduling (x20 ticks_to_samples sites, 4 render fns) (≈L5364)
src/ui.rs @@ let Some((on, held)) = ctx.place_note(&pat, cl, n, span, sr) else { @@ C9 (v3720: via `TickCtx::legacy`, trim and stretch included; the map itself stays deferred) bounce-to-one-pattern (≈L10694)
src/ui.rs @@ pat.samples_to_ticks(at.saturating_sub(start), self.sample_rate.max(1)) @@ C10 roll record/paste position (≈L16099)
src/ui.rs @@ let base = pat.ticks_to_samples(from_tick, sr); @@ C11 MIDI audition/preview render (≈L16255)
src/ui.rs @@ let sec_per_beat = 60.0 / roll.pat.bpm.max(20) as f64; @@ C12 piano-roll time axis (≈L16811)
src/ui.rs @@ * (roll.pat.bpm.max(20) as f64 / 60.0) @@ C13 roll playhead -> tick (x2) (≈L16931)
src/ui.rs @@ None => self.bpm_by_hand().clamp(20, 999) as u16, @@ C14 roll mirrors project tempo every frame; v443: the start-section bpm under a multi-section map (≈L17350)
src/audio/mod.rs @@ metro_bpm: AtomicU32, @@ D1 engine tempo atomic (section-0 mirror) (≈L1428)
src/audio/mod.rs @@ Ok(Cmd::SetMetro { on, bpm, sub, num }) => { @@ D2 SetMetro command (≈L3909)
src/audio/mod.rs @@ let metro_grid = crate::tempo::metro::MetroGrid::new( @@ D3 RT click grid = `tempo::metro::MetroGrid` (v422, per-section spacing) (≈L7948)
src/audio/mod.rs @@ self.metro_tone = metro_grid.tone(idx); @@ D4 accent = `MetroGrid::tone` (per-section sub/num, v422) (≈L8575)
src/audio/mod.rs @@ self.metro_idx = metro_grid.anchor_before(pos_now as f64); @@ D5 loop-wrap click re-anchor via `MetroGrid::anchor_before` (v422) (≈L8905)
src/audio/mod.rs @@ crate::fx::SyncInfoV1::block_at(p0 as i64, playing, mb, bq, self.sr.max(1) as f64, pq) @@ D6 (v420 DONE: map push) RT script sync push (≈L6493)
src/audio/export_clock.rs @@ pub(super) fn sync(&self, pos: u64) -> SyncInfoV1 { @@ D7 offline-render sync push, by timeline position (v2550)
src/fx.rs @@ pos_samples as f64 * bpm / (60.0 * sample_rate) @@ D8 SyncInfoV1 pos_beats derivation (≈L82)
src/audio/mod.rs @@ crate::automation::TARGET_MASTER_TEMPO => out.tempo = @@ D9 tempo automation -> AutoOut.tempo (≈L6633)
src/audio/mod.rs @@ pub fn apply_auto_real(&self, auto: &AutoOut) { @@ D10 automation writes metro_bpm back (≈L2073)
src/project.rs @@ pub struct ProjMetro { @@ E1 the ONLY persisted tempo (bpm,num,sub) (≈L143)
src/project.rs @@ pub const TEMPO_VERSION: u32 = 4; @@ E2 file version of a multi-section map (v407; single-section saves still write BASE_VERSION 3). v2960: the newest READABLE one is `VERSION` = 5, a stretched clip (≈L39)
src/project.rs @@ if self.version == 0 || self.version > VERSION { @@ E3 newer-file guard (≈L249)
src/ui.rs @@ bpm: self.bpm(), @@ E4 project save builds ProjMetro from the boxes (≈L9866)
src/ui.rs @@ fn send_metro(&mut self) { @@ E5 UI -> engine metro push (≈L9598)
src/ui.rs @@ fn commit_grid_tempo(&mut self) { @@ E6 single commit home of the tempo boxes (≈L9615)
src/ui.rs @@ fn capture_export_snapshot(&mut self) @@ E7 offline export captures the UI tempo map alongside arrangement and asset tables
src/audio/mod.rs @@ pub fn set_midi_assets(&self, midi: Arc<Vec<Option<Arc<crate::midipat::Pattern>>>>) { @@ E8 publish-with-generation precedent (≈L2440)
src/ui.rs @@ struct ProjSnap { @@ E9 undo snapshot the map must join (≈L867)
src/config.rs @@ metro_bpm @@ E10 Config mirror of the boxes (≈L958)
src/mcp_settings/mod.rs @@ "metro_bpm", @@ E11 settings.set key (section-0 alias) (≈L68)
src/automation.rs @@ pub const TARGET_MASTER_TEMPO: &str = "master.tempo"; @@ E12 tempo automation target (≈L375)
src/arrange.rs @@ pub struct Clip { @@ F1 clip: pos/cut/pre_pad/play_len/fades in SAMPLES (≈L32)
src/arrange.rs @@ pub fn span(&self, alen: u64) -> u64 { @@ F2 clip span (≈L88)
src/midipat.rs @@ pub struct Pattern { @@ F3 MIDI content in ticks + own `bpm: u16` (≈L370)
src/automation.rs @@ pub struct Automation { @@ F4 automation curve in samples (`len_samples`) (≈L105)
src/automation.rs @@ pub fn clip_source_pos(len_samples: i64, cut: u64, play_len: Option<u64>, off: i64) -> Option<i64> { @@ F5 automation clip window (clips, never stretches) (≈L384)
src/sample_edit.rs @@ fn wsola(x: &[f32], factor: f64) -> Vec<f32> { @@ F6 EXISTING pitch-preserving stretcher (≈L247)
src/sample_edit.rs @@ pub fn render(src: &[f32], sr: u32, e: &SampleEdit) -> Vec<f32> { @@ F7 offline edit pipeline (stretch stage) (≈L335)
src/audio_io.rs @@ fn resample_to(src: Vec<f32>, src_rate: u32, dst_rate: u32) @@ F8 rate-convert-on-import (varispeed building block) (≈L139)
```
