# Sidechain routing (v32 R5; tap semantics v95; per-send levels v97; sender send gain/pan v99 RETIRED by v260; LISTEN-ONLY model + hosted plugin SC bus v260)

> **Changed since this was written** (the text below is the design record):
>
> - The live key is one block late (about 2.7 ms at 48 kHz/128); whole-project and stem exports are sample-aligned.
> - The legacy Sidechain Compressor detects the key alone; *duck* scales the gain reduction.
> - CLAP plugins now receive exactly the input-port count they declare; unfed ports get silence.

> **RULING 2026-12-14 (user, intake ask 9) supersedes the per-effect `SC`
> button and the chain-window readout described below. Read
> [`## Ruling 2026-12-14`](#ruling-2026-12-14) first; paragraphs below that
> disagree with it are history until the removal cards land.**

## Ruling 2026-12-14

*User, verbatim:* "Sidechain is still confusingly present on both the main
GUI and on each plugin. Based on current functionality and intended
features, decide on keeping one and remove the other system."

**READING CHECK (what "on each plugin" means here).** slooper never had
source selection INSIDE a plugin's own window: a hosted VST3/CLAP plugin
only has an audio input bus and a scripted effect only has an `ext sc`
amount slider. What the user sees "on each plugin" is therefore the
chain-window ROW of every effect/plugin: the per-effect `SC` button
(`ui.rs` ~44654), the read-only "Sidechain in" line under the chain
(`ui.rs` ~44812), and the `ext sc` / `duck` sliders on stock effects. If
the user meant the plugins' *own* sidechain input pins, those are the
thing that must stay (they are how a keyed compressor hears anything).

### Decision

* **ONE source-selection system = the MIXER (listener-side, main GUI).**
  Every "which tracks key THIS chain / THIS effect" choice is made in the
  mixer: the strip `SC` popup and the drag-to-patch cable chooser (law 6:
  one renderer, `sc_track_row` / `sc_slot_row`). Both already speak the
  same multi-select language and the cable chooser already offers
  "whole track" plus one row group per sidechain-capable effect.
* **REMOVED = every source-picking control on the chain/effect row.** A
  plugin/effect row never again lets you choose sources.
* **What STAYS on the plugin side is amount-only:** the stock effects'
  `ext sc` (0..1 detector blend) and Compressor `duck`, the script ABI
  `sc` argument, and the hosted plugin's SC input bus (VST3 busType-1
  SideChain bus, CLAP non-main audio port) which must stay FED from the
  slot's row exactly as v260/v261 do. No param, ABI or bus is removed.
* **Per-effect keys are an intended feature and are kept** — as DATA
  (`FxSlot::sc_srcs`, `ChainSave::{Fx,Vst}::sc_srcs`, engine
  `set_sc_slot_src`) and as a mixer-side *scope*, not as a second
  surface: the strip `SC` popup gains the cable chooser's "whole track /
  effect k" scope, so per-effect keying is reachable from the one
  surface.

### Why this side and not the other

| intended feature | mixer-only | in-plugin-only |
|---|---|---|
| multi-source keying (several tracks mixed, per-pair receive level) | yes, already (u128 rows + v97 levels) | would need a track picker inside every effect AND every hosted plugin; hosted plugins have NO slooper UI to carry one |
| per-effect keys | yes, as a scope in the mixer popup/chooser | yes, but only for effects slooper draws |
| hosted VST3/CLAP SC input | source choice is host-side by nature (the plugin only sees a bus) | impossible: plugin windows are vendor GUIs |
| analog-theme patch cables (v331/v358/v387 overlay, `EDGE_KIND_SC/SLOT`) | cables ARE the mixer; the chooser is the cable's drop menu | a per-row picker cannot be a cable endpoint |
| keyboard/MCP/automation parity | `mixer.set(sc_send)` already exists | per-plugin pickers are not scriptable |

### Removal list

Each line: surface — anchor — fate. "Card" keys are filed as
`user-req-20261214-sc-*` on the slooper board.

* REMOVE chain-row per-effect `SC` button + `sc_slot_popup` call — `src/ui.rs` `chain_win_body` ~44654-44693 — card `sc-remove-chainrow-button` (after `sc-strip-effect-scope`).
* REMOVE chain window "Sidechain in — set on the mixer" readout — `src/ui.rs` ~44812-44838 — card `sc-remove-chainwin-readout` (after `sc-strip-effect-scope`).
* REMOVE `sc_slot_items` / `sc_slot_popup` as popup bodies once nothing calls them (the `sc_slot_row` renderer SURVIVES: strip scope + cable chooser use it) — `src/ui.rs` ~39176-39255 — same card as the button.
* REMOVE stale "plugin SC bus is future work / plugin rows have no SC bus yet" comments and doc lines (they contradict v260/v261) — `src/ui.rs` 2296, 44513-44518; `docs/EFFECT-SUITE.md` 22-26 ("or in the effect's own chain-row SC override"); this file's "Per-effect overrides (v189) get their OWN picker" bullet — card `sc-remove-docs-stale`.
* RETARGET pins that click the chain-row SC button: `v204_sc_slot_pick_badge_decoupled`, `v204_sc_slot_pick_persists`, `v204_sc_slot_shift_run_and_reset` (`src/ui.rs`), the `v353_sc_mask_run_single_home` slot-site needle, and the `v387` chooser pins stay as is — each removal card owns its retargets in the same commit.
* ADD (prerequisite, not a removal): strip `SC` popup per-effect scope — `src/ui.rs` `sc_popup`/`sc_items` ~39019-39145 reusing `chooser_items`' layout (`src/ui/cable_drag.rs` 267-296) — card `sc-strip-effect-scope`.
* ADD (prerequisite): `StageEntry::has_sc_bus()` (VST3 `sc_channels>0`, CLAP non-main input port) and `fx_row_sc_capable` returning true for such plugin rows, so a hosted keyed plugin is listed in the mixer scope; today `fx_row_sc_capable` is false for every `ChainRow::Vst`, so v260's audible plugin bus can only be reached through the track-level row — `src/vsthost.rs` `StageEntry` ~206 + `sc_channels` 2853/3721, `src/claphost.rs`, `src/ui.rs` 44518 — card `sc-plugin-bus-capable`.
* KEEP strip `SC` row, badge, hover, v97 receive slider — `sc_row`/`sc_row_in`/`sc_items`/`sc_track_row`/`sc_badge`/`sc_hover`, `src/ui.rs` 38979-39175.
* KEEP drag-to-patch Route/Sidechain chooser — `src/ui/cable_drag.rs` (`chooser_items`).
* KEEP data model and engine: `Config::sc_send`, `Config::sc_recv_gain`, `ChainSave::{Fx,Vst}::sc_srcs`, `FxSlot::sc_srcs`, `Engine::set_sc_send/set_sc_slot_src/sc_has_incoming`, tap law v95, per-pair levels v97, offline mirror — `src/config.rs` 329-420/1196-1205, `src/audio/mod.rs` 2211-2373.
* KEEP plugin-side amount controls and ABI: `ext sc` + `duck` (`effects/compressor.rs` 200-201), limiter/multiband/vfilter/delay `ext sc`, script ABI `process_sc` (v2/v3/v4), the sidechain-capable flag (`src/fx.rs` 983/2058).
* KEEP hosted plugin SC bus feed: VST3 `activateBus`+`[main|sc]` frame (`src/vsthost.rs` ~4047-4103, 4694, 5059) and CLAP `audio_inputs[1]` (`src/claphost.rs`).
* KEEP deprecated Sidechain Compressor script LOADABLE, not pickable (v349) — `effects/sidechain_comp.rs`, `fx::DEPRECATED_EXAMPLES`; saved chains using it load and sound as before.
* KEEP `mixer.set(sc_send)` MCP control and the `sidechain` flag in the plugin catalog — `src/ui/mcp_mixer.rs` 553, `src/mcp_plugins/mod.rs` 553/658.
* KEEP master chain hearing no sidechain (v272) — no picker is ever offered there (`src/ui.rs` `chain_win_body`, `loop_i != FX_MASTER` gate).

### Migration / back-compat (no silent loss)

This ruling removes CONTROLS, never data: no field in
`Config`/`ChainSave`/project files is renamed, dropped or reinterpreted, so
every saved project loads bit-exact and every stored per-effect pick keeps
keying that effect. A pick that used to be editable on the chain row is
edited from the strip popup scope instead; the strip badge lists its source
IDs even when only effects listen, and its hover names every effect and source,
so the user can always see and change what the removed button used to show.
Ordering guarantees it: the removal cards depend (native parent link) on
`sc-strip-effect-scope`, so the replacement lands BEFORE the old control
goes. Plugin slots that stored a pick but whose plugin has no SC bus stay
inert exactly as today. The sidechain-comp script and every stock effect's
`ext sc` slider are untouched, so saved presets (incl. "Sidechain duck")
sound identical. Pin `v432_sc_ruling_*` (`src/ui/design_audit.rs`) asserts
this doc section and that the persisted fields above still exist.

### Non-goals

No engine change, no ABI change, no new MCP tool (per-effect MCP keying is a
possible later card), no removal of `ext sc`.


## What sidechaining is

Sidechain (dynamic) processing lets *one* signal control a *different*
signal's processor: the classic four-on-the-floor pump is a compressor on
the pad/bus whose detector is driven by the kick, so every kick transient
ducks the pad. The keying signal never appears at the processor's audio
input — it arrives on a separate "sidechain" path that only the detector
sees. VST plugins expose this as an extra input bus (`sidechain` in the
VST3 spec); sequencers expose it as a routing matrix so any track can key
any other track's compressor.

## Design in slooper

Everything runs on the realtime thread with zero allocations and no locks:

* **Listen matrix (v260 naming; field name `sc_send` retained).** Each
  track owns a 128-bit mask (`u128`, stored as an atomic lo/hi `u64` pair
  — there is no `AtomicU128`): bit *k* of track *t*'s word means "track
  *k* keys *t*'s effect chain". Despite the legacy field name the word
  lives on the LISTENER and is edited on the listener's mixer strip — it
  is a *listen* row, not a send row (v260 listen-only model, below).
  `Engine::set_sc_send` clears the self-bit on the way in — a track can
  never key itself (that would be ordinary audio feedback through the
  detector).
* **The SC bus.** `Proc` keeps two per-track block buffers: `sc_build`
  accumulates the *current* block's taps, `sc_apply` is what chains
  consume. They swap at the end of every audio block, so a sidechain
  signal is one block late (~2.6 ms at 48 kHz/128) — well below the
  attack time of any real detector, and it buys a strict one-cycle
  feed-forward graph with no loops and no extra latency bookkeeping.
* **The tap (v95 semantics).** Each routed source sends, every sample,

  ```text
  key = dry × track_gain × (pgl + pgr) / sqrt(2)
  ```

  where `dry` is the track's pre-chain sum (clip samples × clip gain ×
  fades + its live/pattern MIDI synth output). The tap sits **after the
  sender's gain and pan stages** — the gain knob and the pan law are
  *preserved on the key* — and **before, and completely independent of,
  the volume fader, every mute, and track SOLO (v215)** (play
  switch, automation mute, transport stop of the sender aside). Muting
  the sender in the main mix, dragging its fader to zero, or filtering it
  out behind another track's solo silences its AUDIO but never its KEY
  (`v215_solo_never_gates_sc_taps`);
  the master gain also never scales the key.
  The pan factor is the track's own mono-downmix law — centre pan =
  unity (pre-v95 routes keep their level), hard L/R = 0.707 — because
  the bus is mono and the downmix is exactly the contribution the
  sender would make to the master bus (minus fader and mute).
  The tap is block-constant in gain/pan (no per-sample ramp): it only
  ever feeds a detector, so steps are inaudible by construction.
  Zero cost when no routing exists: edges expand to (source, target)
  pairs once per block (`e_src`/`e_tgt`, v117: grow-once tables sized to
  the structural bound `MAX_SC_EDGES` = 128×128 — every legal route fits,
  nothing is ever truncated) and are filtered
  to sources that actually carry material this block — a muted or
  stopped source with clips/MIDI still expands edges (its key flows!),
  a source with nothing to play contributes nothing.
* **The consumers.** `fx_mix` and `run_chain_block` pass the track's
  sidechain row down to scripted slots AND to hosted plugins that expose
  a side-chain input (v260 — see "Hosted plugin side-chain bus" below;
  plugins without a SC bus receive no key, matching pre-v260 behavior).
* **Per-send receive levels (v97).** Each (target, source) pair carries a
  receive level (linear, default 1.0) that scales that source's tap
  *before* the sum — so a target fed by several sources can MIX its keys
  (50 % kick + 100 % bass etc.). The level lives on the receiver's side
  only: the sender's own gain/pan still ride the key per the tap law, and
  its fader/mute/solo still never touch it. RT reads the table once per block
  into the edge list (`e_gain` -> folded into `e_scale`); the live bus and
  the offline mirror apply the identical factor. The slider in the mixer
  (see below) is the only editor; old project/config files carry no
  entries and therefore load at unity — pre-v97 behavior bit-for-bit.
* **Per-sender send levels (v99) — RETIRED by v260 (LISTEN-ONLY model).**
  v99 gave every SENDER a general send gain + send pan applied to its tap
  before any receiver, edited by `send`/`s-pan` rows on the MIX page, and
  persisted them as SELF-PAIR entries (`t == s`) in `Config::sc_recv_gain`.
  The user ruling of 2026-12-03 ("a SC send AND a SC listen is redundant;
  sidechain should be the LISTENING selection") overrides that design:
  source selection lives ONLY on the consumer side (the listener's mixer
  `SC` popup — track-level row plus the per-effect scope — and the
  drag-to-patch cable chooser), and per-key level shaping
  lives ONLY on the receiver's side (the v97 per-pair receive level).
  The sender-side sliders, the engine `sc_out_*` atomics, and the
  `sc_out_scale` fold are REMOVED from both the live bus and the offline
  mirror; the tap is exactly the v95 law (`dry × track_gain × pan-law`).
  Migration: self-pair entries in old `sc_recv_gain` tables still
  deserialize (old files must load) but are IGNORED on load and never
  re-written; per-pair v97 entries are untouched. (`v260_sc_*` pins.)
* **MIDI senders.** A muted source track's patterns still key the
  target when its synth instance is DEDICATED to that track. Tracks
  sharing one synth instance (e.g. several strips on the default piano)
  cannot be rendered for the key while muted without leaking their
  notes through the audible owner's row — a known limitation: route
  from an audible track or give the sender its own instrument.

## Script ABI v4 (sidechain key; v2 legacy)

A scripted effect takes the sidechain key through the **v4 table**, the
newest rung of the optional ladder. Export `slooper_effect_info_v4`
returning an `EffectInfoV4` whose nullable `process_sc` slot is
`Some(fn)`:

```rust
#[no_mangle]
pub extern "C" fn slooper_effect_info_v4() -> *const EffectInfoV4 { &DESC4 }
```

`process_sc(state, input, params, sc)` receives `sc: f32`, the summed key
for this slot (sources picked on the effect itself feed it exclusively,
else the strip's sidechain bus; silence / 0.0 when nothing is routed).
A mono key-only effect sets `process_st` to null and `stereo` to 0; the
v4 sidechain flag is then set. A v4 table that carries BOTH `process_sc`
and a real `process_st` is never flagged as a sidechain slot (exact-v2
rule, `v144`/`v354` pins in `src/fx.rs`). `process_sc` set to null keeps
the mono fallback: the host runs `process` on the mid sample, so the
slot never claims a key it does not read. Do not stub the fn to fake the
capability.

The loader probes v4, then v3, v2, v1 and runs the newest table it finds
(`effects/template.rs`, "THE OPTIONAL LADDER", is the copy-me skeleton).
The v4 table also carries `set_sync` and `param_meta`, which a v2 export
cannot — the reason new sidechain effects should start at v4.

**v2 is legacy, compat-only.** A script that still exports only
`slooper_effect_info_v2` loads through the same `process_sc` shape and
keeps working, but it cannot publish transport sync, param metadata or a
stereo pair. Do not copy the v2 table for new work. The v354 sweep
removed the dead v2/v3 entry symbols from the bundled scripts; the loader
still reads v2 for third-party builds.

The bundled reference is `effects/sidechain_comp.rs`, now a v1 + v4
script (its `DESC4` / `slooper_effect_info_v4` carry `process_sc`). It is
deprecated as a user-facing effect: the stock Compressor's `ext sc` +
`duck` replace it, and the script stays as the `process_sc` ABI reference
so saved chains load. Its detector takes `max(|input|, depth × |sc|)`,
i.e. key-only ducking at `depth = 1`.

## Host key duck for keyless scripts (v1214)

A scripted insert without its own key path can let a sidechain source
push the insert toward dry. The setting belongs to the slot: `0` is off
(the original wet output is bit-exact), and `1` allows the full dry
signal through under a full-strength key. The same blend is applied to
each channel using that slot's input, not the track's untouched input.
The effect still runs, so its tails keep advancing while ducked.

The detector follows the absolute mono key (clamped at unity) with a
5 ms attack and 140 ms release. It uses the slot's own mixer picks if
present, otherwise the track's SC row. Silent keys release the duck;
muted source tracks still key under the existing tap law. Project and
stem exports use the same detector with the sample-aligned offline key
(the live bus still delivers the key one callback later).

The optional `sc_duck_amount` lives on the saved scripted chain slot;
old projects load with it off. Compressor, limiter, multiband, vfilter,
delay, vocoder, and the legacy Sidechain Compressor keep their native
key behavior. Unknown scripts with a key-capable callback are also left
in charge of their key; no script ABI changes. Hosted plugins and the
master chain are unchanged.

## Amendment 2026-12-22: native effect editor readout

Native track effect editors show a sidechain row above the effect surface.
**Source selection stays in the mixer** (`SC` popup or cable chooser).
The row identifies the slot's exclusive **own picks**, the inherited
**track row**, or that no source is configured. Turning the effect's key
off leaves those mixer picks intact; turning it back on restores its
last nonzero amount (100% if no amount has been set yet).

The amount is the existing `ext sc` detector blend on Compressor,
Limiter, Multiband, VFilter and Delay. Vocoder scales its existing
modulator feed, with 100% preserving the original sound. Keyless native
effects use the host wet-to-dry duck amount described above. Legacy and
third-party scripts with their own unrecognized key controls show the
source without overriding their key behavior. The master chain has no
sidechain row because it has no key input. Hosted plugin windows are
unchanged.

## Offline mirror

`render_tracks` exports with the same tap law: source rows are held
**for every routed source regardless of the play flag**, scaled by
`gain × (pgl + pgr) / sqrt(2)` only (never volume), sample-aligned (the
live one-block detector lag cannot be reproduced without knowing the RT
block size and is not part of what the user hears "as mixed"). Live and
export therefore duck identically.

## Per-consumer sidechain sources (v189, MIX-SC-1)

Every chain SLOT may pick its OWN source tracks, independent of the
track-level row and independent of mixer routing (docs/MIXER-ROUTING.md
§ 9 — a routing change NEVER moves a sidechain feed):

* `FxSlot::sc_srcs: u128` — bit s set = track s keys THIS slot.
  **Empty (0) = the legacy track-level feed, bit-exact** (the slot reads
  the track's sidechain row exactly as before v189). **Non-zero =
  EXCLUSIVE**: the track-level send mask contributes nothing to that
  slot; the effect hears exactly its own source list.
* The per-consumer row applies the SAME laws as the track row: tap
  post sender pan/gain and mute/volume-independent (v95), the v97
  per-pair receive level, summed per block with the same one-block
  detector lag. A source keyed into both
  a track row and a slot row contributes the identical scaled tap to
  both. `Engine::sc_src_mask()` ORs a published slot-source union, so
  a muted source feeding only a SLOT still renders and keys it (v95
  gate). `sc_has_incoming(t)` (pin readback, `cfg(test)`) reports any incoming
  key; the mixer (SC) tag reads `app.sc_send` + its own chain rows.
* Engine seam: `Engine::set_sc_slot_src(t, k, mask)` (reads:
  `sc_slot_src`, `sc_has_incoming`); the App seam is `set_slot_sc_src`.
  Every write rides the whole-chain republish (v80 bypass law) —
  removal/reorder remaps for free because the row IS the slot.
* RT: per-slot edges live in parallel grow-once edge tables (source,
  target track, target slot, receive level → folded scale). Chains are
  unbounded, so an append can NEVER be refused (the v117 no-silent-cap
  law, pinned for the slot tables too).
* Offline export mirrors it EXACTLY: `render_tracks` builds per-slot
  rows from the same held taps and feeds them through
  `run_chain_over`'s per-slot row argument — a masked slot's export
  duck equals its live duck (export-speakers-agreement law; pinned by
  `v189_slot_export_mirror_mutes_and_volumes`).
* Persistence: `ChainSave::Fx/Vst.sc_srcs: Vec<u8>` (sorted indices,
  serde-default — old projects load empty = bit-exact legacy behavior).
  The row format is shared by project saves, `Config.track_chain` and
  track templates, so all three round-trip the pick.
* **Plugins ride the row audibly (v260).** A plugin slot stores its pick
  (persists and republishes like a script slot), and since v260 the pick
  FEEDS the plugin's side-chain input bus when it has one — the same
  two-tier law as scripts: `sc_srcs` non-zero = own row, zero = the
  track-level row. See "Hosted plugin side-chain bus" below.
* **Stock effects ride the row too (v207, MIX-SC-3).** The bundled
  dynamics + wah read their slot's row behind an appended `ext sc`
  (0..1) slider — `det = (1-amt)*|input| + amt*|key|`, amt=0 keeping the
  pre-v207 path bit-exact: **compressor / limiter / multiband** (all
  detectors) duck on the chosen sources, **vfilter** becomes a keyed
  wah (its follower rides the row), and **delay** ducks its wet tail on
  it. vocoder and sidechain_comp consumed the row already.
* **Who the mixer scope lists (v1276).** The strip `SC` popup and the
  cable chooser list a scripted effect while it hears a key: `ext sc`
  above zero (compressor, limiter, multiband, vfilter, delay), the host
  duck above zero (keyless scripts), always for the vocoder, and on the
  loader's EXACT-v2 flag for other key readers (sidechain_comp,
  third-party). Hosted plugins are listed when their open entry exposes an
  SC bus (v435). Turning a key off unlists the effect and keeps its stored
  picks; the strip badge and hover still name them.

**Hosted plugins (v435).** A hosted VST3/CLAP row whose OPEN entry
exposes a side-chain input bus (`StageEntry::has_sc_bus`: VST3 activated
SideChain bus, CLAP non-main input port) joins the same per-effect scope
(strip `SC` popup + cable chooser) and stores its pick in
`ChainSave::Vst.sc_srcs`; VST2, SC-less plugins and still-loading rows are
never offered (v80 honesty).

## LISTEN-ONLY model (v260)

Source selection is a LISTENER's decision and nothing else. The only
sidechain selectors in the whole app are consumer-side, and after the
2026-12-14 ruling they all live in the mixer:

* the `SC` popup on the LISTENING track's mixer strip, which carries BOTH
  rows — the track-level row ("what keys THIS chain") and, since v436,
  one scope group per sidechain-capable effect (per-slot row — "what
  keys THIS effect"; empty = fall back to the track row), and
* the drag-to-patch cable chooser, which edits the same rows (one
  renderer, `sc_track_row` / `sc_slot_row`).

Both speak the t_d4479e3d multi-select language. There is NO sender-side
surface: v32's send-mask framing, v97's MIX-page relocation, and v99's
sender `send`/`s-pan` trims are all overridden — v97's per-pair receive
slider survives but lives inside the LISTENER's popup (it shapes what the
listener mixes in, which is a listener decision). A source track's
mixer strip never shows or edits who keys off it. Engine routing is
derived from consumer requests only (track rows + slot rows); the tap
law (v95) and the SC-vs-routing disjointness (docs/MIXER-ROUTING.md § 9)
are unchanged by this ruling.

## Hosted plugin side-chain bus (v260)

Hosted plugins that expose a side-chain input now HEAR the selected
sources; scripts keep their ABI-v4 `process_sc` path untouched, and
plugins without a SC input behave exactly as before (no bus, no key).

* **VST3.** At open, the audio INPUT bus list is enumerated
  (`IComponent::getBusInfo`; the vendored vst3-host gained a
  `audio_input_bus_types()` accessor — official `busType 1` =
  SideChain). The SC bus is activated with `IComponent::activateBus`
  before `start_processing` — the vendored crate REFUSES bus edits
  while processing, so detection+activation must precede it (found via
  the fixture: activation after start_processing left the bus silent).
  Real SC plugins ship the bus INACTIVE; a host that never opts in
  never gets a key). Routing stays on the
  flat `AudioBuffers` frame: input channels are laid out
  `[main.. | sc..]` in bus-index order — the vendored crate flattens
  bus buffers in that order — so channels `[out_ch .. out_ch+sc_ch)`
  carry the slot's key row (mono key duplicated across the SC bus's
  channels; balance semantics are meaningless for a mono-downmixed
  key — documented v99 consequence). The frame and its SC staging
  vector are built ONCE at open (no per-block allocation on RT).
* **CLAP.** FINDING (v261 research): the CLAP 1.x headers this tree
  vendors define NO `side-channels` extension — the canonical
  mechanism is the **audio-ports** extension: a plugin declares its
  side-chain feed as an extra NON-MAIN input port
  (`CLAP_AUDIO_PORT_IS_MAIN` absent; main is port 0), and
  `clap_process.audio_inputs` is an ARRAY of per-port buffers mapped
  by port index. The host scans input ports at instantiate and feeds
  input port 1 as the SC port when the plugin declares EXACTLY two input
  ports and port 0 is main (`audio_inputs[1]`, from the same slot rows,
  mono key duplicated across the port's channels); any other topology
  stays unfed. Known gap (measured v610): the process call's
  `audio_inputs_count` is then still 1-2, not the declared port count
  (card t_ce8d56d8).
* **Row law.** The SC buffer fed to a plugin slot is chosen exactly like
  a scripted slot's: `sc_srcs != 0` → the per-slot row; `0` → the track
  row. The offline export mirror feeds the identical rows (export-
  speakers-agreement law).
* **Test rigs.** Deterministic: compiled-C fixtures
  (`scripts/porting/v261_sc_vst3_fixture.c` — VST3 with an opt-in
  SideChain bus + energy observers in the state chunk;
  `scripts/porting/v261_clap_sc_fixture.c` — CLAP declaring a second
  non-main input port + hidden probe params `sc_sum`/`sc_blocks`/
  `blocks`) report the RECEIVED SC energy to the pins.
  Real-world (LOCAL rig only, never bundled): lsp-plugins VST3 (GPL) —
  its compressor/limiter/gate classes carry side-chain input buses.

## Mixer integration

* v204 (MIX-SC-2) moved sidechain INTO the mixer: the mixer strip and
  column-layout channel (the mixer window's column view, flipped with F9)
  carry an **`SC`** button opening a popup in the shared click-toggle
  language (plain click toggles a source track, Shift+click extends a run,
  `none` clears; self excluded). The badge lists track-level and per-effect
  source IDs together (for example, `T2, T5`), in track order and without
  duplicates. Effect-only sources are included; with no sources there is no
  badge. Edits update it immediately. When the list is too wide, `…` marks
  omitted IDs; hover the badge or `SC` button to see all sources and the
  per-effect breakdown. An ON row carries the
  per-source **receive level slider** (v97, relocated verbatim; on the
  LISTENER's side — the v260 listen-only model keeps it): 0–200 %,
  `nnn %`
  readout, hover explains it and the status line echoes the pair +
  percent on release. The chain window's old **Sidechain in** editor is
  REMOVED (v204), and its read-only replacement line went with it
  (v437, 2026-12-14 ruling) — the chain window offers no sidechain
  surface at all.
* **Drag-to-patch (v387, PR #397).** With an analog-style theme active
  (one that draws jack plates), press a track's jack plate, drag to
  another track's plate and release: a chooser opens at the drop point
  with a `Route (audio)` row, then a `Sidechain` group — `whole track`
  plus one row per sidechain-capable effect on the receiver
  (`src/ui/cable_drag.rs` `chooser_items`). The OUT half of a plate is
  the sender and the IN half the receiver, whichever end you start from.
  The rows are the same ones the strip `SC` popup shows, so a pick
  writes the same keys and echoes the same status line; clicking a
  checked row removes the route. The built-in theme draws no jack
  plates and has no cable gesture — use the strip `SC` popup there. The
  master track's normalled route stays on the `Route` popup.
* Per-effect overrides (v189) are edited from the MIXER, never on the
  effect row: the strip `SC` popup carries one scope group per
  sidechain-capable effect (v436) and the cable chooser paints the same
  rows. A pick sets what THIS effect listens to (the group header states
  the law: empty = the track's `SC` row; a pick makes the effect listen
  to those tracks ALONE; the group's `track row` button — or toggling
  every pick off — hands the effect back to the track row, v441). Echo:
  `sc "<effect>" listens to track n on/off`. The chain-window `SC`
  button that used to offer this is REMOVED (v441, ruling 2026-12-14).
* The mixer column layout's sender-side **send rows** (v99: `send` level +
  `s-pan`) are REMOVED by v260 — they were the last sender-side surface,
  and the listen-only model (above) retires them together with the
  engine's per-sender trim. Columns now carry only the consumer-side
  `SC` row. (`v260_sc_no_sender_rows_paint` pins the negative.)
* Listen rows persist per project (`Config::sc_send` — the legacy name
  of the consumer's listen mask; mirrored into the engine
  on boot and on every change; `write_config_deferred`). Receive levels
  persist sparsely as `Config::sc_recv_gain: Vec<ScRecvGain { t, s, gain, pan }>`
  — only non-unity pairs are written (v97). v99-era files may carry
  SELF-PAIR entries (`t == s`) that stored the retired sender trims:
  they still deserialize (old files must load) but are IGNORED on load
  and never re-written (v260 migration law, pinned in config.rs); the
  optional `pan` key of older files loads and vanishes harmlessly.
* The chain window's `fx:sc` tag marks v2 sidechain scripts; some stereo inserts (the
  Vocoder, for one) use a key without the tag.

## Limitations / future work

* The bus is mono (post-pan downmix factor per the tap law above).
  Stereo side-chain inputs on hosted plugins therefore receive the mono
  key duplicated (v260) — documented, since the tap law already folds
  the key to mono; true stereo keys would need a per-side tap law, not
  yet designed.
* Muted MIDI sources key only through dedicated synth instances (above).
* 128 tracks max ⇒ exactly one `u128` per track; no per-target edge
  budget tuning needed at this scale. v117: the live edge table carries
  the FULL 128×128 route space (16384 edges, grow-once buffers) — the
  pre-v117 fixed 256-entry table silently dropped everything past the
  cap while the offline export mirror was uncapped, so exports ducked
  but speakers did not; truncation is now structurally impossible.

## Tests

* `v261_sc_vst3_bus_activated_and_fed` / `v261_sc_vst3_unfed_key_stays_silent`
  / `v261_sc_entry_without_bus_is_unchanged` (`vsthost.rs`): the raw-C
  fixture (`scripts/porting/v261_sc_vst3_fixture.c`) with a busType-1
  opt-in SideChain bus — fed key lands sample-exactly (OUT = IN + 0.5*SC)
  and the plugin's own state observers count it; an un-fed key stays
  exactly silent (negative control); a plugin WITHOUT the bus is
  bit-identical through the new `process_with_sc` seam.
* `v261_sc_clap_feed_port_and_energy` / `v261_sc_clap_unfed_port_stays_silent`
  (`claphost.rs`): the second NON-MAIN input port is discovered at open;
  the key arrives on `audio_inputs[1]` (echo + probe-param energy
  counters), silence law otherwise.
* `v261_sc_chain_row_law_reaches_plugin_slots` (`audio/mod.rs`): stub
  plugin entries in a real chain prove the per-slot LISTEN row law is
  the scripted arm's row law (empty mask → track row; own mask → own
  row only) — the engine hands the RIGHT row to the host seam above.
* `v117_live_edge_table_*` (`audio/mod.rs`): the LIVE path driven
  directly (`new_proc` + stub `BlockIo`) — 400-edge and 16,002-edge
  rigs demand every routed target's key arrives (pre-v117 the 256-entry
  table keyed only the first two), plus a source-scan pin that the
  append-time cap never returns.
* `fx.rs`: v2 example compiles and loads, `sidechain` flag set; v1
  scripts still load through the v1 path.
* `v207_sc_sweep_duck_recover_and_deaf_default` (`fx.rs`): each upgraded
  stock script (compressor, limiter, multiband, vfilter, delay) ducks /
  opens / tail-ducks on a live key through `call_sample_sc`, recovers
  when it stops, and every leg carries an `ext sc = 0` DEAF control (the
  pre-v207 behavior). `v207_stock_compressor_slot_keys_duck_only_chosen_source`
  (`audio/mod.rs`): the REAL bundled compressor in a slot with a
  per-instance source mask, through the render rig — the target ducks
  only while the CHOSEN source carries material, recovers after it, and
  an amt=0 leg stays untouched.
* `e2e_sidechain_ducks_target_track`: real JACK loop — key panned hard
  left, target tone hard right, probe listens to the right bus only (the
  key's own energy can never bias the measurement). Asserts the tone is
  audible unrouted, drops >30 % when the send is armed, and recovers
  after the send is cleared. Sabotage-tested: removing the routing makes
  the pin fail.
* `e2e_v95_sc_zero_volume_sender_ducks`: the same rig — then fader-to-zero
  the SENDER: the duck must NOT move. Mute (play switch) is pinned by
  `v260_sc_slot_and_track_rows_share_the_tap` (`audio/mod.rs`) and
  `e2e_v260_sc_recv_levels_shape_both_targets_live`.
  `e2e_v95_sc_sender_vol_move_keeps_duck_depth`:
  a 20 dB sender fader move leaves the duck depth unchanged.
* `v95_sc_export_muted_sender_still_keys` / `v95_sc_export_tap_tracks_gain_pan`:
  the offline mirror — exact duck values prove the export tap is
  mute/fader-independent and gain/pan-preserving (depth ∝ gain, hard
  pan × 1/√2, volume has zero effect). `v48_export_sidechain_ducks_target`
  re-targeted to the new contract in the same commit.
* v97 receive levels: `v97_engine_sc_recv_defaults_and_clamp` (unity
  table, clamping, per-pair independence); `v97_sc_export_recv_gain_scales_pair`
  (two senders, exact duck math per pair level, unity = pre-v97 blend);
  `v97_config_sc_recv_gain_old_files_unity_roundtrip` (sparse persistence);
  `v97_ui_send_level_slider_paints_drag_and_echoes` +
  `v97_ui_send_level_hover_copy_present` (paints, drags, echoes, persists);
  `e2e_v97_sc_send_gain_scales_duck` (live bus: 0 un-keys, 0.5 shallows,
  1.0 restores, 2.0 deepens) and `e2e_v97_sc_two_source_mix_swaps_duck`
  (two unequal keys, 50/100 vs 100/50 measurably differ).
* v99 sender send gain/pan: `v99_engine_sc_out_defaults_and_clamps`
  (unity/centre tables, clamps, per-sender independence, send MASK table
  untouched); `v99_sc_export_send_level_scales_both_targets_exactly`
  (one muted sender → two targets: both ducks scale IDENTICALLY, hard
  send pan = exact ×1/√2 fold, zero send opens both, receive levels mix
  UNDER the send); `v99_config_send_entry_roundtrip` (self-pair sparse
  persistence; a v97-era JSON without `pan` loads centred);
  `v99_ui_mix_send_rows_paint_drag_echo` + `v99_ui_mix_send_rows_aligned`
  + `v99_ui_send_row_hover_copy_present` (paints in every column, drags
  mirror + engine + echo, self-pair save round trip, fixed row geometry,
  hover copy exact-once); `e2e_v99_sc_send_gain_moves_both_targets_equally`
  (live JACK, dual-bus probe: a MUTED sender ducks two hard-panned
  targets, half send lightens BOTH together within ratio margin — a
  per-edge misapplication would split them: causal fingerprint — zero
  send opens both, unity restores); and
  `e2e_v99_sc_send_pan_folds_key_level` (hard send pan lightens both
  ducks via the documented mono fold, centre restores, zero + pan
  opens).
