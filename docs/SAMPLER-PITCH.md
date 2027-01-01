# Sampler pitch: in-roll per-note pitch curves (sampler-pitch series)

> **Changed since this was written** (the text below is the design record):
>
> - Drawn curves work on the bundled sampler, and widen a hosted instrument's bend range as needed.
> - In playback and previews, hosted plugins receive a curve as MIDI pitch bend. One that uses the
>   wheel for something else (Delay Lama: vowel) does not change pitch. Exports bend the audio
>   instead (v2380, [PITCH-BEND-DESIGN.md](PITCH-BEND-DESIGN.md)).
> - The curve-type selector sits in the piano-roll toolbar, not at the bottom of the canvas.
> - The right-click menu offers **Clear curve**; the numeric controls apply to legacy glide segments.
> - The curve fit aims for 4 ¢ but can exceed it at 16 points per stroke.

Status: IMPLEMENTED — engine + curve data model (v101, derived-lane
delivery), in-roll editor UI (v102), scripted-instrument delivery
(v100 bend ABI v2, v105 poly_at ABI v3). Original spec consumers:
**pb-2-curve-engine** (data model + engine), **pb-3-inroll-ui**
(interaction). Card: t_ee1cea7d.
Author: feature-creator, 2026-11-19.

User report (2026-11-18): the sampler pitch bend "is not intuitive and
might not work as intended (so hard to use I can't tell)". Requested
model: septabee's approach — draw the curve directly on the note IN the
piano roll, no separate glide bar.

---

## 1. What exists today (two systems — the report conflates them)

**S1. Sample-editor render sweep** (`src/sample_edit.rs:84-106`,
applied at `268-272`): per-ASSET linear ramp
`bend_start_cents → bend_end_cents` (±2400), edited as a two-dot line +
DragValues in the sample editor (`src/ui.rs:6599-6758`). Rendered
offline into the asset buffer. **Works** (own pins in `sample_edit.rs`).
Not per-note; bakes into the sample, affects every clip of the asset.

**S2. Piano-roll glide lane** (v52 R6): per-CLIP `BendSeg`
(`src/midipat.rs:60-108`: `(t0,v0)-(t1,v1)` in semitones + curve warp,
absolute clip ticks), edited in a separate lane below the roll
(render `src/ui.rs:11809+`, numeric rows `~11473`, hit tests
`~11929-12210`, Z-drag/Shift+RMB language). Source of truth is
`bend_segs`; `Pattern::bake_bends` samples them into the standard
14-bit `bends` lane (`BEND_FULL_ST = 12.0` st full scale).

## 2. Current-behavior verdict (Scope 2)

**Verdict: PARTIALLY BROKEN — broken exactly in the user's case
(bundled sampler); works only for VST instruments.**

| Stage | State | Evidence |
|---|---|---|
| UI: drag in lane → segment | ✅ works | `v52_roll_glide_lane_drag_creates_baked_glide` GREEN on main 77e7681 (2026-11-19, `test result: ok. 1 passed`) |
| State: segment → baked 14-bit lane | ✅ works | same pin asserts `bends` non-empty; numeric rows + delete pins (v52 family) green in CI |
| Sound on **scripted synths** (bundled sampler/piano/drums/fm/…) | ✅ **FIXED v100** | was ❌ dead: host dropped every bend event (`4 \| 5 => {}` in FIVE arms — offline `render_midi_events` +3500/:3727/:3833/:3928-era sites + three audition renderers). Spike on main 77e7681: bake 0→12 st vs flat → **byte-identical audio**. v100: synth ABI v2 (`SynthInfoV2 {abi, bend}` behind optional `slooper_synth_info_v2`) routes roll-space semitones to every arm; all bundled scripts pitch sounding voices by 2^(st/12). Pins `v100_*` (lib + live-RT e2e). |
| Roll-preview audition | ✅ **FIXED v100** | the kind-5 staging at `src/ui.rs:10384` now lands: audition renderers carry the bend arm; pinned live-RT (`v100_audition_baked_glide_heard_on_scripted_synth_live_rt`). |
| Sound on **VST instruments** | ⚠️ works, with a scale trap | `SynthHandle::Vst` forwards `0xE0` raw bytes (`src/audio/mod.rs:3513-3537`). But our full scale = ±12 st (`midipat.rs:77-80`); most plugins default to ±2 st bend range → a drawn octave glide sounds ~6× narrower unless the user retunes the plugin. This is the second half of "I can't tell if it works". |

**→ For scrum-master:** the scripted-synth drop is a real bug class
("glide lane draws a pretty curve that does nothing on default
instruments") — file a separate bug card (per release comment of
2026-11-19). The pb-2 ABI work subsumes the fix, but the bug should
exist as its own card for the changelog. The VST ±2 st default range
mismatch is a second, independent finding (fix = per-track
"bend range in semitones" sent as RPN0, or scale editor-space to the
track's declared range — NOT in pb-2/3 scope; propose follow-up card).

## 3. Reference: how septabee does it (Scope 1)

Septabee (free DAW by Lost Robot; download page
<https://septabee.nekoweb.org>, binaries at `downloads.septabee.com`,
packaged e.g. <https://github.com/JuxGD/septabee-nix>, review
<https://cdm.link/septabee-is-here/>). `septabee.org` (the user's link)
NXDOMAINs on 2026-11-19 — the community wiki is the live docs authority.
The user's "Septor sampler" name matches no wiki/changelog page
(sampler module is documented simply as "Sampler"); the *interaction*
they describe is the documented Waggleboard (piano roll) bend, verified
below. "Septor" may be a recent in-app module rename the wiki hasn't
caught up with.

Primary sources:
- Waggleboard page: <https://septabee.miraheze.org/wiki/Waggleboard>
- Changelog: <https://septabee.miraheze.org/wiki/Changelog> (entries quoted below)

**Where the curve lives.** ON THE NOTE. B_T7 (2026-09-10):
"The Waggleboard supports pitch bending now! Just hold Z and drag. You
can also hold Alt+Z to adjust the curve of the bend. All of this
automatically updates the frequency note parameter with perfect
sample-accuracy." The bend IS a per-note pitch modulation of the note's
frequency parameter — no channel lane, no separate editor.

**How it is drawn.** Hovering a note: `Z + drag` = start/draw a bend,
dragging defines the pitch-over-time path (keybind table: "Pitch Bend:
Hold Z then drag — allows smoothly shifting a note's pitch over time").
`Alt + Z + drag` = adjust the bend's CURVE (shape), not its endpoints.
Drawing is freehand; while dragging, quantize-modifier is Shift.
Visuals follow: B_T8 "Equave ghosts and note colors now follow note
pitch bending" — a bent note is DRAWN as its curve (trailing trail from
the note), and "Improved caching of pitch-bent note drawing" (later B_T)
confirms per-note curve geometry is painted in-roll.

**Snapping / note length.** The curve is carried by the note: moving or
cloning the note carries the bend ("Fixed a Waggleboard bug where
cloning notes…" + per-note model); the curve is expressed against the
note (frequency parameter is evaluated while the note rings), so it
stretches with the note body — culling and previews account for it
(B_T13 "Fixed pitch-bent notes being culled incorrectly").

**Audition.** B_T13: "Note clips now properly show pitch bends in the
previews" and "Waggleboard note previews now take pitch bending into
account" — the CLIP thumbnail shows the curve and the ROLL PREVIEW
(audition) plays it. B_T13 also fixed "notes with pitch bending
ignoring global detune" → bends COMPOSE with detune (multiplicative).

**Secondary industry reference** (same design family, shipped earlier):
MIDISketch "Pitch Curves" — "Pitch bends are drawn on the note itself,
right in the roll" — <https://eliotonic.com/docs/> (Piano Roll · Pitch
Curves section). Confirms: in-roll on-note curves are becoming the
expected idiom for 808/sampler glides; FL Studio-style per-clip automation lanes are what people are escaping.

## 4. Interaction model for pb-3 (decision)

Keep our Z gesture (already the glide-lane language — and coincidentally
septabee's). The glide lane strip is REPLACED by on-note curves.

- **Draw**: hover/hold a note → `Z + drag` outward from the note body.
  The stroke starts where the button goes down and follows the pointer
  in either direction (v3010): x maps to time within the note (clamped to
  note length), y maps to cents (note's row = 0 ¢). Within 4 px of the
  existing curve (0 ¢ on a note without one) it starts on that curve, and
  within 4 px of a note end it reaches that end. Only the span from press
  to release is replaced (`NoteBend::splice`); the rest of the curve stays
  within 1 ¢, steep segments included. Release
  commits through the deterministic
  SMART FIT (v268, card t_91a42416): the FEWEST nodes such that the
  curve reconstructed WITH per-node curvature stays within ε = 4 ¢ of
  the drawn stroke, each node carrying the best curvature from the fit
  ladder (0, ±0.25, ±0.5, ±0.75, ±1 — a superset of the `CURVE_TYPES`
  presets; ties prefer the simplest shape). The error metric IS the
  engine's shaped `cents_at` law, not a straight-line proxy, so the fit
  optimizes the curve the synth actually plays. A node whose best
  curvature is ≈0 stays UNSHAPED (straight strokes keep the v264
  zero-extra-bytes wire), and one stroke gets at most `NB_FIT_PTS` (16)
  nodes. A curve redrawn in parts can hold more, up to `NB_MAX_PTS`.
  Point times are stored in 1/1000 of the note, and where a point needs
  finer, also in 1/1,000,000 in the additive `slooper-nbt` meta (v3010),
  which older readers ignore.
- **Draw modes** (v268; MOVED to the roll's TOP config row by v273, card
  t_001da578 — the bottom band overlapped the velocity lane): toggles how
  a stroke commits — **continuous** = the smart-fit
  multi-point curve above (the default; the pre-v268 commit behaviour
  modulo the fit); **simple** = exactly ONE curve point: the stroke
  becomes a single segment (press → one bend endpoint) carrying the
  best-fit curvature, regardless of tolerance. The mode persists in the
  app config (`nb_draw_mode`; old configs load continuous) and
  switching modes NEVER touches stored curves.
- **Land-on-target preserved**: the v52 "Z-drag from note A, release
  over note B" gesture survives as sugar — on release over B, the curve
  on A ends at `pitch(B) − pitch(A)` cents at A's end. (This makes
  808-style note-to-note slides one gesture.)
- **Edit**: selecting a note reveals its control points as dots on the
  note; drag a dot (Shift = snap t to grid, Ctrl = snap cents to 100).
  Double-click a note = add one dot at that time, at the curve's current
  pitch (a note without a curve gets a flat one; the cap is `NB_MAX_PTS`).
  Right-click a dot = remove it; **Delete** removes the selected dot, not
  the note. The first and last dot stay (the curve spans its note).
  `Alt+Z` + drag on the note = whole-curve magnitude warp (mirrors
  septabee's Alt+Z curve adjust). Right-click note = menu: *clear pitch
  curve*, *numeric editor* (replaces the v52 glide numeric rows; reuse
  that widget). Shift+RMB on the curve = delete (existing language).
- **Type + amount per point** (v264, card t_0dc36e26 — one interaction
  law with the automation manager): grabbing a dot SELECTS it — a
  curve-TYPE selector (`straight / settle / rush`, the documented
  `automation::CURVE_TYPES` presets 0 / +0.75 / −0.75) pops up on a
  band at the window's bottom (canvas bottom edge, above the scrollbar
  — the strategic blank spot). The AMOUNT is the wheel over the point —
  hover, or HOLDING it — ±0.1 per notch, clamp ±2. Up to ±1 this is the
  automation `Node::c` law (exponent `1 + 2|c|`, see src/automation.rs);
  from 1 to 2 the exponent of a roll pitch curve grows geometrically from
  3 to 384, so at +2 almost the whole change happens in the first 1% of
  the segment and at −2 in the last 1%. Automation curves stay at ±1, and
  the stroke fit ladder stays within ±1. Storage: each point
  may carry an optional curvature `NBPt::c` shaping the segment that
  ARRIVES there; all-unshaped curves keep evaluating with the exact
  v105 PCHIP, once any point is shaped the curve evaluates as per-segment
  warp interpolation. Persistence: shapes ride the additive
  `slooper-npbc` meta — readers before v264 ignore it wholesale, so old
  projects load bit-identically and old builds simply play unshaped.
  Builds without the wider range clamp a saved amount beyond ±1 to ±1.
- **Visual**: note body grows a curve trail (cents ↕, note row = 0).
  v267 (card t_f6379199): ONE mapping law — the painted curve IS the
  audio. The keyboard grid IS the curve axis: px-per-cent = row_h / 100
  (one keyboard row of vertical displacement = one row of pitch =
  100 ¢), inverse `cents = (row_center_y - y) * 100 / row_h`; a dot
  painted over row R SOUNDS at row R — matching the `label_pitch*`
  echo and the land-on-target commit law `(pitch(B) − pitch(A))·100¢`.
  Range: bounded by ONLY the musical domain (±`NB_MAX_CENTS` = ±2400 ¢),
  i.e. ±24 rows at EVERY zoom — no px-band law and no draw clamp. The
  retired v168 trail band (max(2·row_h, 24) px = ±1200 ¢) painted the
  audio 5.5x deeper than the screen claimed: a curve maxed down from
  C5 looked capped near a minor third while sounding 2 octaves down.
  No compressing auto-scale (that retirement, v168, survives).
  "Zoom rows" (Alt+wheel / slider) remains the curve-zoom knob — now
  literally: 1 row = 1 semitone at every zoom. Trail painted per note,
  follows the note on move/clone/resize.
- **Echo** (v168, pbc-2): every aim reads back — drag (draw/dot/warp)
  echoes the live pitch as the tune.rs EDO-aware label + cents in the
  status line, hovering a control dot reads that point's pitch on the
  canvas, and the release echoes carry the label. `tune::label_pitch*`
  is the one label home for CONTINUOUS pitches (rows beyond the
  keyboard included).
- **Audition**: commit (mouse-up after draw/edit) auto-previews the note
  once through the TRACK's synth — this is what makes the feature
  "tellable". Live preview during drag is the pb-3 stretch goal.
- **Retire**: the glide-lane strip renders ONLY when the loaded project
  still has legacy `bend_segs` that couldn't migrate (§ 6, "orphan"
  case); otherwise gone from the UI. Pins asserting the lane (v52
  family) get re-targeted to the in-roll equivalents IN the same commit
  (contract-change rule).

Rejected alternatives (recorded per design protocol):
- (a) *Keep the lane, just fix the script drop* — fixes the bug but not
  the UX complaint; rejected by the user's explicit ask.
- (b) *MPE note-expression (per-voice y) instead of pitch* — wrong
  semantics for sampler slides; enormous ABI/plugin surface.
- (c) *Promote the per-asset sample-editor sweep* — cannot do per-note
  or note-to-note slides (single baked ramp per asset).
- (d) *Host-side output resampling of the synth bus* — phasing/formant
  artifacts, polyphonic ambiguity.

## 5. Data model for pb-2 (decision)

Per-NOTE (septor parity). On `Pattern`:

```rust
/// One in-roll pitch curve, attached to its note.
pub struct NoteBend {
    /// Control points, sorted by t, strictly increasing t.
    /// t = fraction of the NOTE LENGTH [0..=1]; cents = semitone x100
    /// offset from the note's own row, clamped ±2400.
    pub pts: Vec<(f32, f32)>,   // 2..=NB_MAX_PTS points
}
// Pattern gains:
pub note_bends: Vec<NoteBend>,        // table; handles below index it
// Note gains (Copy-safe):
pub bend: Option<u32>,                // index into note_bends
```

- **Remap discipline** (asset-ids-are-indices trap): removing/moving a
  NOTE must remap/close `bend` handles in `note_bends` exactly like
  `remove_asset_at` does for assets — pb-2 pins required.
- **Interpolation**: monotone piecewise cubic Hermite (PCHIP) through
  the points (no overshoot on vibrato strokes); 2 points degrades to
  the old linear sweep exactly; legacy `curve` warp maps to an extra
  midpoint (§ 6). Evaluation is per-SAMPLE (septor parity:
  sample-accuracy) → freq multiplier `2^(cents/1200)` composing
  MULTIPLICATIVELY after the note's base frequency and track/global
  detune (B_T13 lesson: bends must compose with detune).
- **End behavior**: value at t=1 (last point) holds until note-off;
  no automatic return to 0 (808 slides stay put — matches FL/septor
  behavior and the old `bake_seg` lane semantics).
- **Engine delivery (the actual fix for § 2)**: scripted synth **ABI
  v2** must deliver per-voice pitch offset. pb-2 chooses the mechanism
  under RT hard rules (no per-block alloc; publish tables + generation
  bump; `SLOOPER_NULL_AUDIO` observability caveat): candidate shapes =
  (a) host publishes a per-block `bend_cents[voice]` snapshot table the
  script samples per block via a new `synth_api` call, or (b)
  per-sample table view handed to the script's process callback.
  VST path needs NOTHING new (raw 0xE0 already flows) — but VST and
  script content must both derive from `note_bends` (single truth).
  **IMPLEMENTED (v101, chose (c) — none of the above):** the derived
  14-bit lane IS the delivery. Curves sample into `bends` (PCHIP,
  dense 8-tick, last-onset wins); gl-1's ABI v2 `bend(ch, st)` already
  rides that lane to scripted synths (all RT arms + offline + the
  audition pool), VSTs take the raw 0xE0, export renders from the same
  events. One truth, zero per-voice ABI surface, VST parity automatic.
  Per-voice expression stays a genuine post-pb-3 candidate only if
  poly curves need independence (channel-semantics caveat already
  documented below).
- **Derived bakes stay**: `bake_bends` becomes a DERIVED lane (per-note
  curves → unified 14-bit channel lane) for MIDI export and the VST
  instrument feed. Overlapping bent notes: last-onset note wins each
  sample interval (document; single-truth conflicts are display-only
  until pb-3 shows them).
- **Range decision**: editor space stays ±2400 ¢ full scale (matches
  the sample-editor sweep users already see). The VST-receiver range
  mismatch (§ 2) is OUT of pb-2/3 — separate card.

## 6. Migration (decision)

On project load, once, when `bend_segs` non-empty (serde-default the new
fields; no project-format bump beyond adding them):

1. For each `BendSeg`, find its OWNER note: the last note with
   `start ≤ t0` whose body contains t0 (tolerance: 1 tick). Value
   re-normalizes: `pts = sample(v(t))` at t_norm = `(t − note.start) /
   note.len` over `[t0,t1] ∩ [note.start, note.end]`; the legacy warp
   contributes one extra midpoint at the warped position (so 2 pts
   linear or 3 pts warped). Values beyond the note end are clamped to
   the note-end value (per-note model has no empty-time curve —
   documented edge).
2. **Orphans** (no containing note — glides drawn into gaps): keep the
   segment in `bend_segs` untouched; the legacy strip shows it in a
   read-only-ish "legacy" mode and continues to bake it. (Never lose
   sound on load.)
3. First save writes `note_bends`; `bend_segs` keeps round-tripping for
   old-app backward compat until the NEXT release line drops it.
4. pb-3 hides the lane strip whenever no orphan segs exist; the v52
   lane pins migrate to on-note gesture pins in the same commit.

**Since v0.26:** `bends` holds only the recorded or imported wheel. Glides bake
into `glide_bends`. A file with glides or curves also stores the wheel in a
`slooper-whl` text record (`<ch>:<value>:<tick>`), because its 0xE events mix
all three. Glides that one curve cannot hold (several on a note, or a chain)
stay glides.

## 7. Acceptance handed down

- pb-2 done when: `note_bends` + interpolation + ABI delivery have
  pins, incl. a render A/B pin (this spike promoted to a REAL pin:
  bend ≠ flat for scripted piano, identical timestamps; sabotage-proof)
  and a remap pin (note remove → handle remap).
- pb-3 done when: vNN_ pins drive draw/edit/land-on-target/audition
  through `frame()`, v52 lane pins re-targeted, boot probe clicks
  through, CI green incl. windows-native full suite.

## 8. Key map × N-EDO tuning (v396, card t_377c8451)

User report 2026-12-14 claimed the sampler plays incorrect pitches /
samples under non-12 EDO. Audit + the contract pins (`v396_edo_sampler_*`,
src/synth.rs) found NO engine defect — the laws are affine-invariant and
hold at every tuning:

- The ROOT key always sounds its own sample NATIVELY (rate 1.0), at any
  EDO and any EDO root — the root cancels in
  `semis = vnote(note) − vnote(slot_root) = (note − slot_root)·12/N`.
- Pitch fans by 12/N semitones per physical step; N steps close exactly
  one sounded octave (2x); the 12-EDO answer is a different frequency
  and the pins reject it.
- The zone law IS the 12-EDO law — nearest root wins, the exact midpoint
  plays the LOWER sample — because `vnote` is affine in the physical key:
  the physical midpoint is the pitch midpoint, and the crossfade fraction
  (and every blend weight) is identical in both spaces.
- The EDO remap (`stage_edo`: nearest 12-EDO key + residual bend) fires
  ONLY on hosted-plugin feeds. A scripted synth always receives raw
  physical keys and tunes itself — it can never be double-tuned.

12-EDO stays bit-identical by construction (v164 pins). If a future
report claims EDO wrongness on the sampler, suspect the INPUT surface
first (which physical key the gesture actually sent) — the engine law
above is pinned at 19- and 24-EDO, roots 60 and 69, cutoff + crossfade
+ velocity layers.
