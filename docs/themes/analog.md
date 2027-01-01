# analog — the bundled hardware-console theme (v338, ANALOG-1)

> `themes/analog.theme.jsonc` — compiled into the binary, always available,
> listed in Settings ▸ GUI ▸ ui theme and the MCP `ui_theme` choices. The
> disk copy in your themes folder is a REFERENCE (edits there change
> nothing — copy it to `<your-id>.theme.jsonc` and edit that).
>
> The ask (user, 2026-12-10): *"create a new UI theme called 'analog', which
> mimics as much analog functionality as possible (patching wires for
> sidechain/mixer boards, knobs and/or sliders with analog-looking textures,
> etc)."* Bounded to what a THEME may do under the T4 contract
> ([THEMING-DESIGN.md](../THEMING-DESIGN.md) § 11 + § 11.11/§ 11.12
> amendments): look and decoration of EXISTING controls and surfaces. No
> audio capability added or removed, no panel moved, no data palette
> recolored (clip/lane/note colors stay — THEMING.md "Not themable", which the
> 2026-12-13 overhaul request amends for the MASTER OUT meter + spectrum (instrument displays share
> that palette);
> v390 / S6 retones those two — see the `data` row below).
> Patch cables (v358, ANALOG-2, card `user-feat-20261210-analog-theme-patch-wires`)
> are documented in [§ Patch cables](#patch-cables-v358-analog-2) below.
>
> **Overhaul shipped (planned 2026-12-13):** the surface-by-surface audit of what is merely
> overlaid vs. replaced vs. untouched (incl. the master spectrum), the target per surface
> and the slice plan live in [analog-overhaul.md](analog-overhaul.md) — each slice rewrites
> this table's "alternate path" column as it ships. **v398 (S4):** the fader / pan / master
> sliders, the mute / solo switches and the REC lamp are now REPLACING skins (the skin is the
> whole paint, the base rail / handle / frame are suppressed — not covered) and carry their
> own printed scale; the `ticks` overlay is retired. **v397 (S7):** the MASTER spectrum and meter housings are skins too (`skins.spectrum` / `skins.meter`, PR #424), so every analog overhaul slice has shipped.

## The look, piece by piece (each → its alternate path)

Every line below is PAINT-ONLY: the control keeps its hit-test, drag,
ranges, hover text, label and status echo; selecting **built-in** (or any
theme without the block) restores the exact pre-theme shapes (pinned:
`v338_analog_live_restyle` walks both directions). The "alternate path" of a
replacing skin is the base widget itself — none of it is painted while the skin
is active (the v392 `replace` scope: transparent widget fills and strokes, no
trailing fill, no handle growth; Sense, hit-test and ranges untouched).

| skin / element | what it paints | alternate path (un-skinned look) |
| --- | --- | --- |
| warm palette (chrome + visuals tokens) | warm charcoal panels, amber accent, warm state tones; every text-family token runs through `ensure_contrast($t, $bg, 3.0)` | select **built-in** — the cool gray palette returns byte-identically |
| `skins.fader` (`replace`, v398) | the WHOLE paint of every level control — mix-page vol/gain/pan faders, dock-strip vol/gain/pan sliders, master fader: a printed **scale** on the slider's own travel line (a mark at each end of the travel + a bright **unity** notch; on pan the same notch is the **centre** mark), a recessed slot whose rim brightens on hover / press, and a **knurled cap** (two grip lines + an index line) riding the base slider's OWN normalized value — the cap lightens on hover and again while dragged. ONE recipe serves both orientations (columns vertical; strips, pan and master horizontal — `$rect` picks the axis) and every size: the marks track the slider's travel at any track height (pin `v398_analog_scale_marks_at_unity`). The base rail, handle and fill are suppressed — none is visible | remove the `skins.fader` block (or built-in) — the base slider returns |
| `skins.knob` + `chrome.knob_*` (v396, S5) | a knob face on EVERY slider param row — the stock editor's auto grid, hosted PARAMETERS windows and script `tr_slider` rows, through the one shared `fxgui::param_row` seam: a dark square face (`h × h`, at the left end of the row's own slider rect — no layout change) with a 270° ring + pointer in the accent; `replace` removes the slider's own rail/handle (the value box, label and hover text are untouched) and a thin 3 px track + accent fill carries the value to the right of the face. Enum picker rows get no face. The script `tr_knob` faces read the `chrome.knob_*` tokens (face `#16120e`, ring `#4c4133`, hover `#201c17` / `#8a7d68`; needle = accent, 8.36:1). Drag, double-click and right-click automation are the base slider's, unchanged | remove the `skins.knob` block (or built-in) — the base slider row returns byte-identically |
| `skins.toggle` (`replace`, v398) | the strip + column **mute** and **solo** buttons as lever switches: a slot in the left gutter, a **bat that sits UP at rest and DOWN while engaged**, and a **legend underline that exists only while engaged** — state by SHAPE as well as by the plate's tone step (rest → mute → solo); the plate answers ONLY the button's own state; the rim brightens on hover / press; the base labels ("on"↔"mute", "solo") re-paint over the plate | remove the `skins.toggle` block — the base buttons return |
| `skins.led` (`replace`, v398) | the REC/STOP **lamp**: a bezel ring (brightens on hover), a lens specular, the lens tone that glows warm red while armed, and a **glow ring that exists only while armed / recording** — lamp state by shape, not tone alone; the STOP label swap re-paints over it | remove the `skins.led` block — the base button returns |
| `tape_strip` / `tape_head` overlay | the scribble tape: a 3 px band at the strip / column-header top edge in each track's OWN painted color (a read of the palette — the chip, the v330 wash and the label all stay authoritative), screw-head rivets on the strip tape | remove the `overlay` block — no band |
| `cheeks` overlay | wood-grain end cheeks: 3 px walnut bands + grain lines at the mix-page column edges, clipped to the column | remove the `overlay` block |
| `data` tokens (v390, S6) | the MASTER OUT **spectrum + meter tones**: amber/cream level ramp (`#a6702f` → `#d9a45f` → `#f6e3b4`, strictly luminance-monotone) on the console groove `#16120e`, cream peak caps, coral keep-peaks hold, amber hairline grid + axis text, sage/amber/vermilion meter bands, cream peak line. TONES ONLY: bar rects (3 px pitch), the dB/frequency mapping and the −12/−3 dB band edges are the engine's and unchanged (pin `v390_spectrum_bars_unchanged_under_analog`); the meter and trace tones are ≥ 3:1 vs their bed and panel (grid lines and beds are exempt) (`v390_analog_supplies_the_data_palette`) | remove the `data` block (or built-in) — the cool gray-blue analyzer and green/yellow/red meter return byte-identically |
| `skins.spectrum` + `skins.meter` (v397, S7) | the MASTER OUT analyzer + meter **housings**: a 1 px walnut bezel ring inside the spectrum panel and the meter face (rect unchanged), the meter's −12 / −3 dB band edges printed as 2 px notches in its left margin, an **LED ladder** (`mask: "ladder"`: 1 px bed-coloured scan rows every 3 px inside each lit bar — POINTS spectrum and the meter) and a **phosphor** afterglow (`trace: "phosphor"`: one 4 px, 25 % alpha stroke under the LINE curve; POINTS never gets one). PAINT ONLY: bar rects, mapping, band edges, hit-tests, hover text and echoes are the engine's (pins `v397_spectrum_ladder_mask_never_alters_bar_rects`, `v397_spectrum_phosphor_second_stroke_only_in_line`, `v397_housing_bezel_inside_panel_clear_of_axis_labels`; cost `v397_master_skins_frame_budget`) | remove the `skins.spectrum` / `skins.meter` blocks (or built-in) — the plain analyzer and meter return byte-identically |
| `vu_needle` overlay (STRETCH) | needle + hub + scale dome on the MASTER meter face, anchored over the **bar columns only** (v397, defect D3 — it no longer covers the dB scale numbers; pin `v397_vu_needle_clear_of_label_galleys`: needle ink ∩ every label galley = ∅ at three meter heights); reads `$vm.master.level` — the SAME published meter state the bars and numeric readouts use (one source, § 11.8 honesty); the meter bars underneath wear the `data` tones above; the readouts are never replaced | remove the `overlay` block |

Engine seams this theme rides (v338 additions, all additive — a theme
without them behaves exactly as before): `sel(cond, a, b)` (the state-
driven chrome color selector), `for: "tracks"` overlay iteration with
`$track` / `$track.<field>` bindings, the VM mute bit + `SeamVars.mute`
from the real `Engine::track_on` state (§ 11.11.3 gap, closed), the
`master.meter` / `master.fader` anchor recording (§ 11.11.2 follow-up),
and the toggle/led seam sites + the completed fader homes (design § 11.4).

## Patch cables (v358, ANALOG-2)

Every routing edge the mixer holds, except routes to Master, is drawn as a sagging patch wire between
two **jack plates** (one per track: OUT jack + IN jack). The cables are a
**VIEW over the real routing table** (sidechain sends, per-effect SC picks,
track→track routes — `docs/MIXER-ROUTING.md` / `docs/SIDECHAIN.md`); they
never create, change or hide a route on their own. **Interactivity (amended
v387, 2026-12-13 — the user's request OVERRULES the v358 "NONE" decision):**
the cable *layer* is still decoration — the T4 design (§ 11.2) still ships
overlays non-interactive, the theme engine still has no `on: { click }`, and
the layer paints through a layer painter that allocates no widget (pinned by
`v358_cables_never_intercept_input_and_yield_to_popups`, retargeted by
v387). The *gesture* lives in the App, not in the theme engine: while a
theme that draws jack plates is active, the user **drags a patch cable
between track jacks** — press a jack plate (OUT or IN), drag to another
track (its jack plate, strip or column body is the target), and a chooser
opens at the drop point offering **Route** (audio) or **Sidechain** (the
whole track, or each sidechain-capable effect on the target track). The
sender is always the OUT side, the receiver the IN side, whichever way the
cable was dragged. Seam: App-side `ui.interact` zones over the RECORDED
jack-plate rects (`MixGeom::strip_jack` / `column_jack`), the rubber band
painted on a Foreground layer painter; every write rides the existing
Route / SC seams (`route_apply_toggle`, `sc_apply_toggle`,
`sc_slot_apply_toggle`) so the popups and the drag can never drift. The
normalled track→master route stays on the Route popup. Pins: `v387_*`.

| what | how it reads |
| --- | --- |
| jack plate | a dark console plate with two sockets (strips: a vertical plate in the right margin, OUT on top / IN below; mixer columns: a horizontal plate in the blank band under the control stack, OUT left / IN right). The theme only paints the plate, for every track; the app adds drag targets on visible plates |
| route cable (track → track) | **cream** `#ece0bf`, **filled disc** plugs |
| sidechain cable (track keys track) | **coral** `#f07f66`, **ring** plugs |
| per-effect SC cable (one slot's pick) | **green** `#8fcf9a`, **square** plugs |
| the normalled master route | **no cable** — every track reaches the master unless routed away; a wire per track would be pure noise (the Route button's badge + hover stay the authority) |
| emphasis (selected / hovered track) | the cable is **thicker** (2 → 3.5 px) with an accent **halo** and an accent **ring** on both plugs — readable without color (plug SHAPE tells the kind; thickness + ring tell the emphasis) |
| sag | the two bezier control points hang below the jacks; the bulge grows with the span and is staggered per kind so a route and a sidechain between the same two tracks never overlap |
| label (v383) | every cable carries a small **plate** at its curve midpoint naming kind + endpoints, 1-based like the Route/SC popups: `SC T3 -> T5` (sidechain), `T2 -> T4` (route), `<effect> T3 -> T5` (per-effect pick: the effect's name, 14 chars, `+n` when several slots listen). Dark plate `#16120e`, cream text `#ece0bf`, 1 px outline in the cable's kind color; the three kinds are staggered 18 pt along the midpoint so cables between the SAME two tracks keep separate plates |

**Curve (v383).** A cable is ONE cubic bezier tessellated by its OWN control
polygon, not a flat step count: `cubic_steps` holds the chord error under
`CURVE_FLAT_TOL_PX = 0.1` px, floored at `CURVE_SUBDIV = 8` and capped at
`CURVE_SUBDIV_MAX = 160` (the worst real cable — 20+ rows across a tall
strip stack, ~2900 px — measures 150 steps, max chord-to-chord turn 5.6 deg;
the old flat 8 measured > 30 deg on the same curve:
`v383_long_cable_has_no_facets`, bound 7 deg). A short cable costs a
fraction of that; the 64-track frame budget (`FRAME_BUDGET_MS = 2.0`,
`v358_cables_density_fallback_and_budget`) holds in the CI profile with the
labels on.

**Scaling with track height (v383).** The jack plate GROWS with its strip (an
independent strip keeps a uniform height, so resizing a track in the arranger
changes the plate only on tied strips):
strip plate long side = 30 pt x `clamp(track_h / 96, 1, 2)`, column plate =
30 pt x `clamp(page_h / 362, 1, 2)` (`MIX_JACK_GROW_MAX`; 1.0 at the minimum
height = the v358 plate exactly). On a track dragged shorter than the plate,
the plate is as tall as its strip (at least 2 pt, v3430). A new anchor key `scale_to: [w, h]` (a 0
axis is ignored) gives the theme the live factor `$a[i].k = min(rect.w / w,
rect.h / h)` (clamped 0.25..4) and scales the anchor's own `offset` by it;
the analog cables multiply their sag, the plug radii and the plate paint by
it (plug/cross-size terms use the precomputed `$a[i].kc` = `min(k, 1.5)` so a
2x plate never makes a cartoon plug — precomputed because the frame-budget
pin prices every expression node). Pin: `v383_cables_scale_with_track_height` (a real track
height sweep) + `v383_cable_sag_and_plug_scale_with_the_jack_plate`.

**Labels (v383) — declutter rule.** The label text is composed at PAINT time
(`text` source `"edge"`: kind from the edge, `T<n>` from its endpoints,
effect names from the same `sc_slot_listeners` read the SC badge uses —
names never enter the view-model). Labels are queued and placed **hot-first**
(a cable of the selected/hovered track claims its spot first), then in paint
order; a label is **dropped** (never moved, never shrunk) when its plate
overlaps an already-placed plate (2 pt gap), touches an open popup, a covering window or a protected control, or does not
fit wholly inside the mixer viewport. A dropped label leaves the bare
cable (still readable by color + plug shape). Law 8, measured from the live
tokens by `v383_cable_label_contrast_floor`: text on plate 14.18:1, text on
panel 12.89:1 / window 12.02:1, outline vs panel 6.40 (sc) / 12.89 (route) / 9.32 (slot).
Past `CABLE_DENSE_CAP` only the hot cables draw, and their labels only while
the hot set is <= 12 (`DENSE_LABEL_MAX_HOT`: more is the hairball the
fallback removes); at most 24 labels are laid out per frame
(`LABEL_ATTEMPT_CAP`, hot-first; the rest drop and are counted).

**Where they paint / clip.** The cables ride the Foreground canvas layer
clipped to the **mixer viewport** (the rect the strips / columns paint
inside) — they follow scroll, track resize, dock moves and edge-class flips
because the jack plates are recorded from the same frame's live layout (never
cached). An endpoint scrolled out of view still anchors (its plate is
recorded at the virtual position), so the cable runs to the viewport edge
instead of vanishing. Both renderings (docked strips and the column page) and
both edge classes are covered. **Popup yield (v383: geometric).** A cable
never sits on top of an open menu: the cables whose curve (or plug) touches
an open popup's area are held back until it closes — and ONLY those. Floating
windows over the mixer hide cables the same way. (v358
yielded the WHOLE layer while ANY popup was open; the Route / SC menus stay
open for multi-toggle, so a pick made in one — or in any unrelated menu —
hid every cable, the new one included, until the user dismissed it: "cables
don't render until I close the subwindow". `v383_cable_appears_while_the_
settings_window_is_still_open` reproduces it; `v383_unrelated_popup_does_
not_hide_cables` pins the fix.)

**Density fallback.** `CABLE_DENSE_CAP = 32` cables. Above it the engine sets
`$dense` and the theme draws **hot cables only** (selected/hovered track). 32
is the legibility limit of a patch bay — a 64-track rack with every track
keyed from two others is 128 wires, a hairball, not a view. The full-density
frame is measured far inside the engine's 2 ms budget
(`v358_cables_density_fallback_and_budget`). Hard cap: 512 edges
(`MAX_EDGES`, later cables are dropped without a warning).

**Limits (stated).** Static curves (no time in the grammar → no cable
motion/swing; the curve itself is smooth — see Curve); cables never block, reorder or hit-test; no cable for the
master-bound route; no cable for plugin-internal sidechain pins (only the
edges the routing table holds); the cable layer itself takes no input — the
drag gesture is App-side (v387, § Interactivity above), not a theme `on: { click }`
hook, which the theme engine still lacks by decision, not capability.

## Accessibility (law 8)

- State is never color-alone: mute carries the base's "on"↔"mute" label
  swap (re-painted over the plate), REC carries "REC"↔"STOP", and (v398) the
  switch's lever-bat position + legend underline and the REC lamp's glow ring
  are SHAPE cues that exist only in their state (pin
  `v398_analog_state_by_shape` — colors masked, the paint still differs); the
  plates' lightness steps (rest #262119 → mute #3d4148 → solo #6e5a2a →
  rec glow #6e2f2a) read in grayscale as the redundant tone cue. The measured matrix (worst pair
  5.07:1 muted-on-selection; plate labels worst 5.26:1) is in the theme
  file's header comment and pinned by `v338_analog_contrast_matrix`.
- Every control stays reachable and labelled exactly as before: no
  `surfaces` folds, no `layout.scale_interactables` opt-in (the fixed-
  interactables law holds — decoration follows live recorded rects).

## Out of reach per the T4 design (recorded, not redesigned)

| need | why | where it could land |
| --- | --- | --- |
| rack-ear WINDOW frames | window-frame anchoring is not in T4 v1 (design § 11.2 — windows move/resize as user data; decorating their frames brushes the deferred T3) | a future additive anchor key |
| transport "tape" styling | no transport surface in the anchor registry | same |
| PNG textures (brushed metal, wood grain images) for the BUNDLED theme | assets load from the DISK theme folder only (design § 11.5); the bundled theme ships vector primitives per the § 11.1 sufficiency verdict | copy the theme to your own id + add a `themes/<your-id>/` PNG folder |
| skinned-control hover FILL | CLOSED (v390 `$hover` / `$active` + v398): the fader cap, slot rim, switch rim and lamp bezel brighten under the pointer and while pressed | — |
| animated cables / rotary drag | the grammar has no time (static sag per edge); rotary drag is a new gesture class (design § 11.4 knob decision) | future cards, by decision not capability |
| dragging a plug | SHIPPED v387 (App-side, see § Patch cables — Interactivity) | - |