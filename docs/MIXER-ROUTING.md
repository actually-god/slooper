# Mixer routing graph — design (MIX-RT-0)

> **Changed since this was written** (the text below is the design record):
>
> - Sender send gain and pan were removed; the receiving track picks sources and levels ([SIDECHAIN.md](SIDECHAIN.md)).
> - The **Route** popup lists **None**, **Master**, then the other tracks. Click or Ctrl+click toggles one entry; Shift+click turns on a range.
> - MCP can set routes: `mixer.set` with `control: "route"`.
> - Preview takes record the post-effects track bus, including audio routed into the track.
> - Projects with tempo sections or non-default follow modes are now saved as format 4.

Status: **IMPLEMENTED (series closed)** — MIX-RT-1 v186 (engine),
MIX-RT-2 v197 (mixer UI), MIX-SC-1 v189 (per-effect sidechain sources),
MIX-SC-2 v204 (mixer-native SC UI), MIX-SC-3 v207 (per-instance sweep);
the sidechain half was later revised by v260 (LISTEN-ONLY model — see
SIDECHAIN.md). The sections below stay the binding law for the shipped
code. Filed by feature-creator
2026-11-28 from the user's request: *"every track rewirable to as many
destinations as it likes, and sidechain listening decoupled from routing."*

> **AMENDED 2026-12-03 (v253, card t_609327c5)** — user decision: *"they
> should route pre effect chain, so that the user can chain effects through
> different tracks."* § 4 (tap table + laws 1–3), § 5 (buffer shape) and
> § 12 (the pre-chain rejection) are rewritten: a routed edge now carries
> the source's **pre-effect-chain** contribution into the destination's
> chain input, so the destination's chain processes it. §§ 1–3 and 6–11
> stand as written (the v186 engine shipped §§ 1–12 verbatim; this is the
> first law change to § 4).
>
> **AMENDED 2026-12-03 (v254, card t_a990da43)** — user decision: *"The
> user should be able to route a channel to nowhere (deselect all routing
> options)."* § 7 is REWRITTEN — the v1 never-empty law is revoked: an
> empty destination set is legal, persisted, and means the channel feeds
> nothing (inaudible). § 8's loader law gains the omitted-row vs empty-row
> distinction that keeps legacy files {MASTER}, § 5's setter sentence and
> § 10's refusal language follow. §§ 1–6 and 9–12 stand: a nowhere node
> contributes no edges, so no edge math changes anywhere.
>
> **AMENDED 2026-12-05 (v272, card t_caf1b643)** — user request: *"Add a
> new master channel to the mixer. It should be equivalent to all the other
> tracks, just no need for any kind of MIDI instrument (since it's not a
> track). Routing functions like this: when a track is routed to master,
> its output (AFTER all its instruments, effects, and levels) is then
> passed through the standard route as if that output is the input to the
> master track. This allows, for example, the user to set a 'master EQ' to
> get rid of a universal noise floor or easily tune the entire mix for a
> certain venue (useful especially in live mixing)."* § 13 is ADDED —
> MASTER becomes a first-class processing channel with its own effect
> chain (script-only in v272). §§ 1–12 stand unchanged: the master chain
> is an additive stage downstream of every destination law (the 255
> semantics, the § 4 tap law, the § 7 default route).

> **AMENDED 2026-12-17 (docs reconcile, card t_e93fa8b6)** — the shipped UI
> gained a second way to set routes: **drag-to-patch** (PR #397, v387) and
> its Route / Sidechain / per-effect **chooser**. It adds no routing law —
> it is another front end on the same setters. § 10 gains the
> *Drag-to-patch* bullet; §§ 1–9 and 11–13 are unchanged.

No product code in this document's PR. Every decision below is stated as a
law ("MUST / never / exactly"), so the downstream cards implement rather
than re-decide. Terms: **track** = the existing clip/FX/fader container;
**destination** = where a track's audible signal goes; **route/edge** = one
(sender → destination) pair; **bus** = a track used purely as a destination.

## 1. Today (grounding)

* The whole mix is one sum: per track, clips+MIDI accumulate into `acc[t]`
  (mono), then the sample loop applies the ramped trim `av`
  (= `vol × trk_gain`), the scripted chain (`fx_mix`, returns a stereo
  pair), equal-power pan (`pgl/pgr`), and adds the pair into the single
  `play_l / play_r` master sum (`Proc::process_block`, src/audio/mod.rs).
  Tracks with `vst_mask` bits run their chain block-wise afterwards and
  mix back into the same pair. There is no per-track output anywhere else.
* Hardware outputs are a **fixed 16-slot pool** (`MAX_SLOTS`, per backend:
  JACK `out{i}`, WASAPI (endpoint, channel) pairs). The engine writes the
  *master* mix into every enabled slot per its `out_mask_l/out_mask_r`
  bits (L bus, R bus, or mono downmix). Slot→device wiring is a Ports
  window concern, entirely below the engine's track model.
* Sidechain is already a separate graph: per-target `u128` send mask,
  per-edge receive level (`sc_recv`), sender send gain/pan (`sc_out_scale`),
  grow-once `(src, tgt)` edge tables capped only by the structural bound
  `MAX_SC_EDGES = MAX_LOOPS × MAX_LOOPS` (v117), and the v95 tap law
  (post sender gain/pan, **pre** chain, **pre** fader, mute-independent —
  docs/SIDECHAIN.md is the authority).
* Track count is `n_tracks` (≤ `MAX_LOOPS` = 128); adding/removing tracks
  shifts every track-indexed table (the `while t + 1 < self.n_tracks`
  remap sweep in src/ui.rs). Asset ids ARE table indices (skill law).
* Project JSON (`Project`, src/project.rs) is `#[serde(default)]`
  field-additive: fields added since v3 always load on old files, and old
  files load with the field absent. `VERSION` stays 3; defaults, not
  version numbers, are the compatibility mechanism.

## 2. Goal and non-goals

Goal: a track's **audible output** fans out to any number of destinations
(master and/or other tracks), the destination set is editable per track on
the mixer, persists, and default projects behave bit-exactly as today.

Non-goals (v1, explicit): per-edge send trim knobs; bus FX beyond what
tracks already do; per-track direct feeds to individual hardware output
slots; subband/aux sends; stems export changes; MCP surface for routes
(file a follow-up if wanted).

## 3. Destination set — the decision

**A track's destination set is: MASTER, and/or any subset of the other
tracks.** That is the complete v1 surface.

* **Internal buses are realized as tracks** (the FL Studio model): a track
  with no clips, an empty arrangement lane, is exactly a bus — it already
  has a fader, gain, pan, mute, FX chain, meter, name and mixer strip.
  Routing into it, renaming it, or chaining it (bus → bus) needs no new
  concept. No separate `Bus` entity ships.
  *Rejected:* a dedicated Bus object — a second entity with its own
  lifecycle, serialization, mixer layout and remap rules, duplicating a
  container that already exists in every way that matters.
* **Hardware out ports are NOT track destinations in v1.** The slot pool
  carries the master mix (or nothing); that is its contract and the Ports
  window already lets the user wire the 16 slots to any device channels.
  A per-track direct-to-slot feed would need a per-slot source selector,
  16 extra render taps, and per-backend divergence — a distinct feature,
  not part of this graph. If it ever ships, the destination model here
  grows a `slot: N` destination kind without touching anything already
  stored (the u8 destination encoding below leaves room: 128..254 are
  reserved).
  *Rejected for v1:* direct-to-port per-track outputs (scope; see above).
* **Destination encoding** is `u8`: `0..=127` = track index, `255` =
  MASTER, `128..=254` reserved (future: hardware slots). Every destination
  list in code, JSON and UI travels as these u8 values.

## 4. Signal semantics (per-destination gain law)

Two tap points exist in slooper and MUST stay distinct — this is the heart
of the design:

| | tap point | chain? | fader×gain? | pan? | mute? |
|---|---|---|---|---|---|
| routing (v253) | node contribution pre-chain, post-trim, mono | **into destination's chain input** | sender's yes / destination's no | destination's only | sender's and destination's: yes |
| sidechain (v95, unchanged) | post sender gain/pan, pre chain | no | trk_gain only | fold | no |

Laws:

1. **The routed signal is the node's contribution BEFORE its own chain** —
   its clips/MIDI accumulated into `acc[t]` (mono), times the ramped trim
   `av` (= `vol × trk_gain` × automation), **plus** everything this node
   received through its own incoming edges (law 3's cascade, § 5's
   topological materialization), delivered into the destination's chain
   input: the destination's FX chain processes `(own × av_dest) + Σ
   received` as one signal. The signal a track adds to MASTER (when routed
   there) is unchanged from before v253 — its OWN processed pair at
   today's exact fold point — so a `{MASTER}`-only project stays
   **bit-exact** (§ 4.5 fast path). *(Amended 2026-12-03; pre-amendment
   this law said the routed pair was the final post-chain post-pan
   `(pl, pr)`.)*
2. **Edges carry no gain.** Fan-out is a unity copy: routing to 3 places
   does not attenuate by 1/3 and there is no per-edge level in v1. Each
   sender's fader/gain rides what it sends (the trim is applied at its own
   tap before the split); the sender's PAN does **not** (the tap is mono,
   pre-pan); the destination's fader affects ONLY its own clips, never
   what it received (received material never re-meets a fader — each
   source's gain was already baked at its own tap). The destination's
   chain, pan and mute DO affect received material — that is the point of
   the v253 tap.
   *Rejected for v1:* per-destination send knobs — deferred deliberately
   (mirrors how SC levels arrived later as sc-4/sc-5 once the matrix
   existed). The u8 JSON entry (§ 8) can grow a level without migration.
3. **The destination's mute/transport gate rides the whole sum.** The
   destination's contribution = (own × `av`) + Σ(incoming routed sums),
   taken at the chain input; the existing audibility gate (`transport &&
   track_on`) decides whether the node runs its chain at all, so muting a
   bus mutes everything it received (cascade), while a sender that also
   routes to master stays audible — correct group behaviour. The fader
   asymmetry survives the amendment (it does NOT ride received material,
   law 2): keeping it buys the bit-exact default path, zero ABI change
   (script chains keep their mono input), and each sender's gain stays
   baked exactly once, at the sender.
   **Cascade forwards at the tap:** when a node that itself received
   material routes onward, it forwards its contribution at the tap point
   — `(own × av) + Σ received`, **pre** its own chain — so a chain
   A→B→C delivers A's signal to C's chain raw and only C's processing
   applies. *(Amended 2026-12-03: the forwarding point moved with the
   tap; pre-amendment the cascade forwarded post-chain post-pan pairs.)*
4. **Master is a pure sink.** `play_l/play_r` receive the contributions of
   tracks routed to MASTER. The metronome and input monitoring keep today's
   law: output-mix-only, never routed, never recorded. *(Amended 2026-12-30,
   v2470:)* a chain is advanced by ONE pass per block, so the monitored input
   of a playing track is added to that track's chain input, after the sends
   and sidechain taps have read it. A track not routed to MASTER runs its
   chain on the input alone, and during a preview take the input bypasses the
   chain.
5. **No added latency.** Routes must be sample-aligned (this is an audio
   path, unlike the SC bus whose one-block lag is pinned acceptable).
   Implementation shape (v253): the receive accumulators are summed from
   senders in topological order **inside the per-block sample loop**, and
   every destination's chain (scripted inline or held-back plugin block)
   consumes `own × av + received` at the same sample index — both mix
   paths read their chain input after the sum, so delivery is same-sample,
   zero-latency. A project whose routes are all default (master-only) MUST
   take today's code path unchanged (fast path + bit-exactness pin).

## 5. Sizing and RT budget (MIX-RT-1)

* Per track: a `u128` **track-destination mask** (bit *d* set = route to
  track *d*), stored as the same atomic lo/hi `u64` pair precedent
  `set_sc_send` uses (there is no `AtomicU128`), **plus** a per-track
  `AtomicU8 master_on` (1 = routed to master; default 1) — `MAX_LOOPS`
  consumes all 128 mask bits, so MASTER rides its own word and the u8
  wire encoding (§ 3) maps `255` to it. Setters clear the self bit
  (precedent: `set_sc_send` clears self); the v1 never-empty
  enforcement was REVOKED by v254 (§ 7) — the setter stores ANY set,
  including the empty one.
* Grow-once engine-owned edge tables `(src, tgt)` exactly like v117's SC
  tables, structural bound `MAX_ROUTE_EDGES = MAX_LOOPS × MAX_LOOPS =
  16384`; an append can never be refused; silent truncation is
  structurally impossible (t_7609b30f law: **no silent caps** — 128-track
  full fan-out fits).
* RT allocates nothing steady-state; materialization (mask scan → edge
  list + topological order) happens when a routing generation counter
  bumps, mirroring the SC block setup; an unrouted project pays ~one
  atomic AND per track (same as SC today). v253 buffer shape: one MONO
  receive accumulator per node with incoming edges (grown once like
  `trk_bufs`), fed inside the sample loop by the senders in topological
  order; the pre-v253 stereo OWN-hold + receive-pair buffers are gone
  (the tap is mono pre-chain, § 4).

## 6. Cycle policy (pinned)

The routing graph is a **DAG, enforced everywhere; the RT thread never
checks and never detects.**

1. **Self-route is impossible at the setter** — the setter clears the
   self bit (precedent: `set_sc_send`).
2. **Edit-time (MIX-RT-2 UI):** a destination candidate `D` is offered for
   track `S` enabled only if enabling it cannot close a loop — i.e. `S` is
   not reachable from `D` through the current routes *plus the edit*.
   Disqualified candidates render **disabled with a reason tooltip**
   ("would create a cycle with track N"). No dialogs, no post-hoc error.
3. **Load-time (MIX-RT-1):** a validated project still runs the breaker,
   because JSON is hand-editable and older builds are future-compatible.
   Deterministic law: consider edges in ascending (source, destination)
   u8 order; insert edge-by-edge; drop any edge whose source is reachable
   from its destination through already-accepted edges. Dropped count is
   echoed once in the status strip: `dropped N routing edge(s) — cycle`.
   Re-saving the project writes the pruned (valid) set.
4. **RT:** topological generations are materialized at routing-change
   time; `debug_assert` that every node was emitted by the topo sort (a
   cycle reaching RT is a bug, not a runtime condition).

## 7. Default-route semantics (pinned)

*(REWRITTEN 2026-12-03 by the v254 amendment; the v1 "never-empty" law
that stood here is revoked. The clauses below are the current law.)*

* A track's default destination set is **{MASTER}** — exactly today's
  behaviour.
* **The empty set is legal and means "nowhere".** A track whose
  destination set is empty feeds no master and no track: it is inaudible
  on every path routing decides — live mix, offline export, and stems
  (a single-track export is exactly what the track adds to the mix,
  § 9, and nowhere adds nothing). The only graph it still sits in is
  the § 9 sidechain table: an inaudible sender still keys its targets,
  and material routed INTO a nowhere bus still runs that bus's chain
  (§ 4.3 cascade) — its processed output simply folds nowhere.
* **UI (v254):** every entry (master included) toggles freely — a plain
  click may remove the LAST destination, and a dedicated `None` row (the
  empty-set choice, listed first, selected exactly when the set is
  empty) clears the whole set in one click. There is no refusal any
  more; accepted changes echo per ts-018 and no-ops echo nothing.
* **Removing all track destinations does NOT re-enable MASTER.**
  Buses-only, nowhere, and {MASTER} are all supported, persisted states.
* **Row presence is the legacy switch.** An **old project (routes field
  absent, or a row absent for a track) is every track {MASTER}** — the
  default, the back-compat story, and the migration target, all one
  thing — while an **explicit empty row `[]` is nowhere** (v254). Save
  writes every row explicitly (§ 8), so only hand-edited files drop
  rows; the loader MUST default an absent row to `[255]`, never to `[]`.
* The § 6.3 cycle breaker **may leave a set empty**: when the last
  surviving track edge closes a loop and MASTER is off, the row ends as
  nowhere. (The pre-v254 `{MASTER}` re-add fallback is gone.)

## 8. Project JSON (serialization + back-compat)

```jsonc
// Project (src/project.rs), additive field, track-indexed like track_synths:
"track_routes": [[255], [255, 3], [1], []]  // t0: master. t1: master+track3. t2: bus1 only. t3: nowhere (v254).
```

* `#[serde(default)] pub track_routes: Vec<Vec<u8>>` — index = track,
  inner = destination u8 list (§ 3). Absent (every pre-feature file) ⇒
  every row absent ⇒ all tracks default to {MASTER} by the § 7 rule
  (v254: the loader defaults each absent row to `[255]` explicitly — a
  row written `[]` is a user decision, never a legacy default). Old apps
  ignore the unknown field (serde default policy); `VERSION` stays 3 —
  field defaults are this repo's compatibility mechanism, not version
  gates.
* **Save writes every track explicitly** (master-only = `[255]`,
  nowhere = `[]`), so save/load round-trip is byte-stable and "did it
  persist" is one pin (MIX-RT-1: `vNN_rt_json_roundtrip`).
* Loader normalization order: default absent rows to `[255]`, then
  per row clamp/drop out-of-range dests (≥ `n_tracks` but ≠ 255), drop
  self-dests, dedup — a row that EMPTIES this way (or arrives `[]`)
  **stays empty = nowhere** (v254 § 7) — then run the § 6 cycle breaker
  (which may also empty a row; same nowhere outcome).
* **Track add/remove/remap:** `track_routes` joins the existing
  track-indexed shift sweep (ui.rs track insert/delete): destinations
  above the removed index shift down, routes to the removed track are
  dropped, then re-normalize. (Asset-ids-are-indices law;
  `vNN_rt_track_remove_remap` pin.)

## 9. Interaction with existing subsystems

* **Track pan/gain/vol/mute:** § 2 table + § 4 laws. Meters keep today's
  law in v1: a strip's meter shows its own signal, not received material
  (documented; a future affordance if ever requested).
* **Bus waveform (v2950, `audio/bus_waveform.rs`):** unlike the meter, it shows
  the whole signal that leaves a track, received material and live input
  included. For a track routed to MASTER that is its processed pair at the
  master fold. A track kept off MASTER shows what it sends, which is taken
  before its own chain (§ 4.1), so that chain is not in the picture.
* **Recording:** the v42 preview-take tap and take capture are unchanged —
  they tap the track bus before the routing sum; routes never alter what a
  take contains. Takes stay raw.
* **Offline render / export (`render_tracks`):** MUST mirror the routing
  graph (export-speakers-agreement law, learned from v117 where export and
  live diverged on edge capacity). A routing pin pair lives on the export
  mirror (`vNN_rt_export_matches_live_fanout`).
* **Metronome / input monitoring / preview playback:** master-output-only,
  never routed (§ 4.4).
* **Sidechain (the decoupling law, for MIX-SC-1):** the routing table and
  the SC edge tables are **disjoint structures with disjoint setters**.
  Writing routes never writes any SC atomic; writing SC state never
  touches routes. The v95 tap point (docs/SIDECHAIN.md) is independent of
  destination sets — a sender keys its targets regardless of where it is
  routed, and a track's SC feed is independent of what is routed into it.
  MIX-SC-1's per-consumer source lists are keyed by (track, chain slot),
  never by a routing destination. The mixer `(SC)` tag reads ONLY the SC
  tables. Pins: `vNN_rt_sc_independence` (changing routes leaves every SC
  row bit-identical) and the SC-1 card's own reverse pin.

## 10. UI contract (for MIX-RT-2 and MIX-SC-2)

* **Routing control = one popup per mixer strip.** Button label `Route`
  (ASCII; do NOT use arrow glyphs — default-font tofu list, skill law).
  The popup lists **Master** first, then every other live track by name.
  Multi-select interaction is the **t_d4479e3d language**: plain click
  toggles an entry, Ctrl/Shift-click extends — same as the sidechain
  source picker, so users carry one interaction across both features.
  Cycle-disqualified entries are disabled + tooltip (§ 6.2). Every entry
  toggles freely and the set MAY be emptied (v254 § 7): the popup lists
  a `None` choice first — selected exactly while the destination set is
  empty, and clicking it clears all destinations in one action.
  *v197 implementation notes (shipped reality, v197 pins v197_*):*
  short strips used to fold the control into the `… more` popup as an
  INLINE Route section and mid-height strips rode a compact `R<n>`
  badge-button — the fold tiers were RETIRED by v218 (MIX-DENSE): every
  strip height paints the full `Route` control directly (the row law
  fits the 96pt floor), so the nested-`Popup::menu` constraint (child
  pops tear both down in egui 0.36) no longer needs a workaround. The
  shared item renderer keeps one interaction language everywhere.
  Echo lines name destinations as `master` / `track N`
  (1-based, matching the popup labels) rather than `bus N`, since
  "bus" could read as bus-index — the raw-ids intent (no internal
  indices leaked) is preserved.
  *v327 amendment (card t_ef7c20a4, FIXED-INTERACTABLES):* v218's
  "fills the strip with NO dead band" half of the row law is
  OVERRULED. The strip rows are now CONSTANT (the 15 pt floor token —
  every control already paints at it on the 96pt floor) and
  TOP-anchored, so resizing a track (or the mixer dock) grows only the
  blank BELOW the control stack; no control ever moves or resizes.
  v218's floor guarantee stays INTACT: below the natural stack height
  the gaps compress exactly as the v218 law did, so the 96pt band is
  byte-identical. A theme can opt back into the proportional law with
  `layout.scale_interactables` (docs/THEMING.md ▸ `layout.*`).
* **Drag-to-patch (second entry point; PR #397, `src/ui/cable_drag.rs`):**
  with a theme that draws jack plates (the bundled **analog** theme), each
  track shows an OUT and an IN jack. Press a jack, drag onto another track
  — its jack plate or its strip / column body — and release: a chooser
  opens at the drop point. The **OUT side is always the sender**, whichever
  jack you pressed (`roles`). Esc, dropping on the same track or on empty
  space opens nothing and changes nothing (status `patch: cancelled ·
  nothing changed`). Dropping onto a track hidden under a floating window
  cancels the same way (PR #642). The chooser lists:
  * **Route (audio)** — sender → receiver, the SAME row as a Route popup
    entry (`route_track_row`), so § 6.2 cycle refusal (disabled + reason
    tooltip), click-toggle and the echo line are identical;
  * **Sidechain · whole track** — the sender keys the receiver's whole
    chain (`sc_track_row`);
  * one **effect N · name** row per effect on the receiver that hears a
    key (`sc_slot_row`; scripted effects with their sidechain on, the
    vocoder, and hosted plugins that expose a sidechain bus —
    `fx_row_sc_capable`); with none, the chooser says
    `no effects with sidechain on in Track N`.

  A row that is already on shows checked and a click removes it; a pick
  writes through the normal seams (`route_apply_toggle`, `sc_apply_toggle`,
  `sc_slot_apply_toggle`), echoes their one status line and closes the
  chooser. Routing and sidechain stay decoupled (§ 9): the chooser offers
  both but a Route pick never writes an SC table and vice versa. The
  default track → MASTER route has no cable and no jack target — set it
  from the Route popup (`None` / `Master`, § 7). With the built-in look
  (no jack plates) the gesture does not exist; the Route popup and strip
  `SC` popup (which also carries the per-effect scopes, PR #466) are the
  whole surface. While the chooser is open, placed cables and their labels
  step aside so they never cover its rows (PR #600). Walkthrough for
  users: USAGE.md and themes/analog.md.
* **Fan-out state visible at a glance (v1094):** the badge beside `Route`
  on strips and MIX columns lists outgoing destinations as 1-based channel
  IDs (`T2, T5`), with `Master` first when it is part of a mixed set.
  Master-only shows no badge; nowhere shows `None` (hover: "sends to
  nowhere yet"). When the list does not fit, `…` marks omitted entries
  without splitting a channel ID or pushing other controls out of the row.
  Hover the badge or `Route` for the complete set, including any stored
  destinations outside the visible track count. Edits refresh the badge
  immediately. No new lane furniture in the arrangement.
* **Echo:** every toggled destination writes one status-strip line naming
  the raw ids (`route 3 > master off`, `route 3 > track 2 on` — several
  destinations join with ` + `; `route_apply_toggle`), ts-018
  echo law; a `None` click echoes `route 3 > None` (v254). A no-op
  echoes nothing (clicking `None` while already nowhere changes
  nothing and says nothing — the refusal class died with the
  never-empty law).
* **One write home:** routes get a single seam like the v110/MCP-04 SC-mask
  seam (mirror + engine push + dirty-mark in one call); no direct pokes.
  Edits land next audio block (block-constant law). State persists with
  project save like every other mixer table.
* **MIX-SC-2 (SC listen picker):** lives on the *effect instance* rows of
  the mixer, uses the same t_d4479e3d multi-select language, and never
  displays or mutates routing — a route into a track NEVER implies it is
  an SC source (that is the user-visible face of § 9's decoupling law).
  The routing doc does NOT decide SC-2's effect-GUI removal list (that is
  the ui-designer's card-comment deliverable per the series protocol).

## 11. Downstream cards this gates

| Card | Id | Consumes |
|---|---|---|
| MIX-RT-1 (engine) | t_06f3524b | §§ 3–6, 8, 9 — masks, edge tables, topo summing, cycle breaker, JSON, remap, export mirror, bit-exact fast path |
| MIX-RT-2 (mixer UI) | t_ccd5ffbe | §§ 6.2, 7, 10 — popup + badge + echo + one-write seam |
| MIX-SC-1 (per-effect SC) | t_55f6e149 | § 9 decoupling law + tap point (UNCHANGED; docs/SIDECHAIN.md stays the tap authority) |
| MIX-SC-2 (SC UI) | t_fa57df56 | § 10 last bullet only |

## 12. Rejected alternatives (one line each)

* **Dedicated Bus entity** — duplicates the track container's every
  relevant affordance; FL's track-as-bus collapses the whole lifecycle
  question into features that already ship.
* **Per-track direct hardware-out destinations** — needs per-slot source
  selectors + 16 extra taps + per-backend split; separate feature, future
  `slot:N` u8 space kept open.
* **Pre-fader routing tap (aux-send model)** — users asking "route this
  track over there" mean its sound, not a dry key; the dry key is exactly
  what the *separate, already-correct* SC graph provides. *The companion
  rejection of a **pre-chain** tap was REVOKED by the user on 2026-12-03
  (§ 4 amendment): routes carry pre-effect-chain material so chains span
  tracks. The pre-FADER part of this rejection stands — each sender's
  trim is baked at its own tap and the destination fader never rides
  received material.*
* **Per-edge send gain in v1** — schema-expressible later without
  migration; shipping the matrix first matches the sc-1→sc-4 history.
* **Mono-folded fan-out** — pre-v253: the contribution was already stereo
  at the tap point; folding would throw away the sender's pan for free
  pain. *v253: the tap moved upstream of the chain and pan, where the
  signal is legitimately mono (`acc[t]`) — the mono carry is now the law
  (§ 4.1), and the sender's pan deliberately does NOT ride the edge.*
* **One-block-delayed summing (SC-style)** — acceptable for detectors,
  wrong for a parallel audio path (comb vs none); § 4.5 pins the
  latency law instead.

## 13. The master channel — a post-FX processing bus (v272)

*Added 2026-12-05 by feature-creator, card **t_caf1b643** (user report
2026-12-05, quoted in the banner above). The user request overrules this
document's silence on the master channel: MASTER gains an effect chain of
its own, and this section is the law for it. Every existing section keeps
its wording — the master chain is strictly additive downstream of them.*

### 13.1 Signal law

* The master channel IS the mix sum: every track whose destination set
  includes MASTER (the 255 semantics of § 3) contributes its **post-chain,
  post-fader** output — the § 4 v253 pre-chain tap governs CROSS-TRACK
  edges only; the contribution the master carries has always been the
  full post-chain fold (that fold *is* the mix), and v272 makes it an
  explicit processing input rather than an implicit output.
* The sum enters the MASTER chain **before the master fader**: the stage
  walks the stereo mix with the ONE chain body the track pass uses
  (`run_chain_refs` — the two owners cannot drift), then the ramped master
  fader applies, then the physical ports. Order: **FX → level → output**.
* An EMPTY master chain skips the stage entirely (`master_active` gate) —
  the default project runs today's code path, bit-exact (§ 13.4).
* Per-row bypass works exactly like a track row (the row mutators mirror
  the track family one-for-one: add / remove / move / bypass).
* **No sidechain on the master bus in v272** — the master slots read
  silence (the chain window says so). A documented v272 limit, not an
  oversight: SC sources are track-keyed (§ 4 SC graph) and the master has
  no track slot to key on.
* **No automation targets on the master bus in v272** — the gesture guard
  keeps slider edits UI-only. Same class of limit.

### 13.2 UI contract

* Entry: the **MASTER OUT** panel's `FX · N` button (N = row count) opens
  the unified chain window, titled `MIXER CHAIN — MASTER`. The window is
  the EXISTING chain window: the master rides the `FX_MASTER` sentinel
  (the 128th index) through the row lists, dock, and editor homes — no
  parallel widget family.
* **Script-only in v272**: the master window offers `+ effect` and NEVER
  `+ VST plugin` (plugin hosting on the master bus is future work; the
  honest limit is painted, not hidden).
* **No instrument slot**: the master channel carries no MIDI/instrument
  surface at all — the user spec's "equivalent to the other tracks, just
  no instrument" read literally. Fader + metering are the existing
  MASTER OUT surfaces (TS-020), unchanged.
* The routing editor lists MASTER exactly as before (the 255 destination
  semantics of § 3) — v272 changes what MASTER *does* with the signal,
  not how it is addressed.

### 13.3 The tap decision (design call, AC #6)

* The master meter / LUFS / spectrum tap (src/meter.rs, the TS-020
  surfaces) sits **POST-master-chain, post-fader = the physical output**.
  Rationale: an analysis surface must agree with what the speakers get —
  § 9's export-agreement law applied to analysis. A pre-chain tap would
  show signal the user cannot hear (and could not tune "for a certain
  venue" against).
* Export agreement: the FULL export (`render_tracks(None)`) runs the
  master chain — the folded mix IS what the speakers get. STEM and
  selection exports (`render_tracks(Some(t))`) do NOT run it — stems are
  per-track/clip contributions and the master bus is not part of a stem
  (consistent with the v215 stem law).
* Master volume (v2510): the fader is not in any export, unless an automation
  clip drives it. Then every scope follows the curve, stems and selections
  included, with the fader set by hand before the first clip.
* With an empty chain the tap is bit-identical to pre-v272, so every
  existing meter pin stands (§ 13.4).

### 13.4 Serialization + migration

* `master_chain` is an ADDITIVE top-level key in the project JSON and the
  session config — the § 8 back-compat law (the `track_routes` precedent):
  serde `default`, never a version gate. VERSION stays 3.
* A legacy file (no key) loads with the EMPTY chain → the stage skips →
  output is **bit-exact** vs pre-v272. Pinned:
  `v272_master_chain_roundtrip_and_legacy_default`,
  `v272_default_master_chain_bit_exact`,
  `v272_export_master_chain_full_only`.

### 13.5 RT law

* The master chain is a DEDICATED owner (`Engine.master_fx`, an Arc swap
  on the manager thread; the RT reads the Arc clone per block — the same
  generation law as the track tables). It is NOT a 129th slot: the
  128-track table sweeps, save/load, and automation machinery never see
  it (the t_7609b30f lesson — no silent caps; the track cap stays 128 and
  the master is additive).
* Grow-once tables seeded parallel to the engine snapshot (the v117
  SC-edge precedent); no RT allocation; block-constant parameter reads
  (the track-chain law).

### 13.6 Pins (v272_)

| pin | law |
| --- | --- |
| `v272_master_chain_processes_the_sum` | § 13.1 (AC a, incl. the fan-out sum leg) |
| `v272_master_excluded_track_absent_from_master` | § 13.1 / § 7 (AC b) |
| `v272_default_master_chain_bit_exact` | § 13.4 (AC c) |
| `v272_export_master_chain_full_only` | § 13.3 |
| `v272_master_chain_roundtrip_and_legacy_default` | § 13.4 |
| `v272_master_fx_entry_opens_chain_window` | § 13.2 |
| `v272_master_chain_window_adds_and_removes` | § 13.2 (real clicks) |
| `v272_master_row_opens_editor` | § 13.2 |
