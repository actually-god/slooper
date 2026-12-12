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
> recolored (meters/spectrum/clip colors stay — THEMING.md "Not themable").
> Patch cables are the sibling card `user-feat-20261210-analog-theme-patch-wires`
> (the L2 canvas overlay family this theme's engine extensions enable).

## The look, piece by piece (each → its alternate path)

Every line below is PAINT-ONLY: the control keeps its hit-test, drag,
ranges, hover text, label and status echo; selecting **built-in** (or any
theme without the block) restores the exact pre-theme shapes (pinned:
`v338_analog_live_restyle` walks both directions).

| skin / element | what it paints | alternate path (un-skinned look) |
| --- | --- | --- |
| warm palette (chrome + visuals tokens) | warm charcoal panels, amber accent, warm state tones; every text-family token runs through `ensure_contrast($t, $bg, 3.0)` | select **built-in** — the cool gray palette returns byte-identically |
| `skins.fader` | near-black groove + warm rail on every level control: mix-page vol/gain/pan faders, dock-strip vol/gain/pan sliders, master fader; the cap rides the base slider's OWN normalized value in the accent | remove the `skins.fader` block (or built-in) — the base slider returns |
| `skins.knob` | dark knob face + 270° pointer on the fx-chain param rows | remove the `skins.knob` block — the base slider row returns |
| `skins.toggle` | hardware switch plates on the strip + column **mute** and **solo** buttons; the plate answers ONLY the button's own state; the base labels ("on"↔"mute", "solo") re-paint over the plate | remove the `skins.toggle` block — the base buttons return |
| `skins.led` | the REC/STOP **lamp**: a dark bezel that glows warm red while armed; the STOP label swap re-paints over it | remove the `skins.led` block — the base button returns |
| `tape_strip` / `tape_head` overlay | the scribble tape: a 3 px band at the strip / column-header top edge in each track's OWN painted color (a read of the palette — the chip, the v330 wash and the label all stay authoritative), screw-head rivets on the strip tape | remove the `overlay` block — no band |
| `cheeks` overlay | wood-grain end cheeks: 3 px walnut bands + grain lines at the mix-page column edges, clipped to the column | remove the `overlay` block |
| `ticks` overlay | two warm ticks per mix-page vol/gain fader (four total) at the 25%/75% travel marks — the count is calibrated to the engine's 2 ms frame budget (every `$track` reference is priced per instance; the v338 budget pin tripwires it) | remove the `overlay` block |
| `vu_needle` overlay (STRETCH) | needle + hub + scale dome on the MASTER meter face, anchored at its bottom center; reads `$vm.master.level` — the SAME published meter state the bars and numeric readouts use (one source, § 11.8 honesty); the METER_* bars keep their fixed colors underneath; the readouts are never replaced | remove the `overlay` block |

Engine seams this theme rides (v338 additions, all additive — a theme
without them behaves exactly as before): `sel(cond, a, b)` (the state-
driven chrome color selector), `for: "tracks"` overlay iteration with
`$track` / `$track.<field>` bindings, the VM mute bit + `SeamVars.mute`
from the real `Engine::track_on` state (§ 11.11.3 gap, closed), the
`master.meter` / `master.fader` anchor recording (§ 11.11.2 follow-up),
and the toggle/led seam sites + the completed fader homes (design § 11.4).

## Accessibility (law 8)

- State is never color-alone: mute carries the base's "on"↔"mute" label
  swap (re-painted over the plate), REC carries "REC"↔"STOP", and the
  plates' lightness steps (rest #262119 → mute #3d4148 → solo #6e5a2a →
  rec glow #6e2f2a) read in grayscale. The measured matrix (worst pair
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
| strip-slider tick scales | the dock-strip's level sliders carry no recorded anchor rects (the registry records the mix-page faders); cap + rail land via the skin, ticks need a registry extension | a future `mixer.strip_fader`-family anchor |
| PNG textures (brushed metal, wood grain images) for the BUNDLED theme | assets load from the DISK theme folder only (design § 11.5); the bundled theme ships vector primitives per the § 11.1 sufficiency verdict | copy the theme to your own id + add a `themes/<your-id>/` PNG folder |
| skinned-control hover FILL | the chrome covers the base hover fill (v331 skin-schema contract); tooltip, cursor and value feedback all stay | an additive hover-variant chrome key |
| animated cables / rotary drag | the grammar has no time (static sag per edge); rotary drag is a new gesture class (design § 11.4 knob decision) | future cards, by decision not capability |