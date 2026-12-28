# analog theme overhaul — surface audit + slice plan (v384, design card `t_45ba6e0c`)

> **Now shipped.** The analog overhaul is in the bundled `analog` theme. The text below is the design record.

> **DESIGN doc — docs + audit only; no theme or engine change ships with it.**
> Implementation = card `user-feat-20261213-analog-overhaul-impl` (`t_2b68a8de`), which executes
> the **MUST** slices of § 4 in order, one PR each.
>
> The ask (user, 2026-12-13, verbatim): *"The analog theme needs a major functional and visual
> overhaul. For the most part, it's just analog-looking objects slapped ON TOP OF the existing
> ones, and some things don't even change at all (like the master out spectrum analyzer)."*
> (Patch-cable fidelity and drag-to-patch are separate cards — `t_def61be0`, `t_b470fb82`.)
>
> Laws honoured (doctrine `ui-design-doctrine.md`): **1** paint-only (structure / hit-tests /
> ranges / hover text / echoes never move), **2** spectrum + meter bars stay EQUAL-WIDTH at
> `SPEC_BAR_PITCH_PX = 3.0`, **7** `kit.rs` stays the single token source (new colors are
> `Palette` fields whose BUILTIN values ARE the existing consts), **8** ≥ 3:1, **9** rosters,
> **10** pin in the same commit. Nothing below moves a panel or re-lays-out a surface.
>
> Method: the bundled `analog` theme was run on the real app (desktop slot `b4d6cf8` =
> `origin/staging`, `DISPLAY=:1`, MCP-driven: `windows.open` / `chain.pick` / `mixer.set`, spectacle
> captures). Screenshots live in [`analog-overhaul/`](analog-overhaul/); every row below names the
> capture or the code read that backs its verdict. Line numbers are `src/ui.rs` unless a file is
> named (verified on `b4d6cf8`).

## 0. The verdict in one paragraph

"Slapped on top" is literally how the engine works, in three layers:

1. **Skins paint AFTER the base widget** (`skin_seam` ui.rs:26398 → `overlay::skin_paint`
   overlay.rs:2544): the base slider/button has already painted its own rail, handle and fill;
   the skin then lays an opaque `chrome` rect over it and an accent `cap`/`pointer` on top.
   `hide_base_indicator` (parsed overlay.rs:1317) is the same cover-up — it only *requires* the
   opaque chrome, it suppresses nothing. The bundled theme does not even set it.
2. **L1/L2 overlays are decoration beside/over the base** (tape, cheeks, ticks, VU needle, jack
   plates, cables — overlay.rs:2124-2131), never a replacement.
3. **Whole families of surfaces have no seam at all** — the stock FX editor, synth/sampler/drum
   windows, piano-roll sliders, transport, window frames, and the whole MASTER OUT *data* section
   (spectrum, LED/meter bars, LUFS rows) read only `kit::*` consts that no theme can reach.

The remedy is per-surface (§ 2). The three engine moves that remove the "on top" feel — all
additive, a theme without them behaves byte-identically (§ 4 S1–S3, S5, S7) — are: **(a)** skins
paint inside the host widget's own clip/layer and can **replace** the base paint (scoped visuals,
hit-test untouched), **(b)** a skin can carry a **primitive list** (groove + dB scale + unity notch
+ cap + grip lines) instead of one rect + one accent, **(c)** the shared renderers that lack seams
get them (`fxgui::param_row`, the meter/spectrum painters).

## 1. Inventory

Treatment vocabulary: **base only** (no theme seam; tokens may recolor) · **overlay ON TOP**
(decoration painted after/over the base) · **skin COVERS base** (opaque chrome painted after the
base — the base paint still runs underneath) · **skin REPLACES base** (base paint suppressed;
none exists today) · **untouched** (no seam *and* no token reaches it).

Defects found while auditing are numbered **D1–D5** and referenced by the rows.

### 1.1 Mixer + master

| # | surface | seam that paints it (`file:line`) | treatment today | evidence |
|---|---|---|---|---|
| 1 | mix-page vol/gain faders (vertical) | sliders 36242 / 36248; skin 36397-36402 (`fader`, vertical); ticks overlay `ticks` anchors `mixer.fader`/`mixer.gain` (analog.theme.jsonc `ticks`) | **skin COVERS base** + **overlay ON TOP** (2 ticks at 25 %/75 %: D2) | [mix-columns.png](analog-overhaul/mix-columns.png) — groove + accent cap, no scale; code read: base `Slider` paints first, `skin_paint` after (overlay.rs:2563-2580) |
| 2 | mix-page pan slider | slider 36322; skin 36337-36340 | **skin COVERS base**; no center mark (D2) | same capture; code read |
| 3 | mix-page REC lamp / mute / solo | `led` 36091, `toggle` 36129 / 36167, base label re-painted by `skin_label` 26423 | **skin COVERS base** + label re-painted over the plate | [strip-faders.png](analog-overhaul/strip-faders.png) (plates on `REC`/`on`/`solo`); code read |
| 4 | mix-page column header (chip, name, ▾ menu) | head 36050 region; `tape_head` overlay (anchor `mixer.head`) | **base only** + **overlay ON TOP** (3 px tape) | mix-columns.png |
| 5 | mix-page column body / cheeks | strip tint 36014; `cheeks` overlay (`mixer.column`) | **overlay ON TOP** (walnut bands + grain line) | mix-columns.png |
| 6 | dock-strip level sliders (vol/gain/pan rows) | `level_row` 41552, slider 41608, skin 41675-41677 | **skin COVERS base**; NO scale/ticks (no anchor — analog.md "Out of reach") | [strip-faders.png](analog-overhaul/strip-faders.png) |
| 7 | dock-strip mute/solo/REC | `led` 37530, `toggle` 37692 / 37730 | **skin COVERS base** (as row 3) | strip-faders.png |
| 8 | dock-strip header / tape | `mixer_strip` 37349; strip tint 37450; `tape_strip` overlay (`mixer.strip`) | **base only** + **overlay ON TOP** | strip-faders.png |
| 9 | strip dB/value readouts, route / SC / FX / synth rows | `route_row` 37026, `sc_row` 37256, `strip_fx_row` 37817, `strip_synth_row` 37838 | **base only** (token-recolored buttons) | strip-faders.png (plain `FX` / `Route` / `SC` / `♪ piano` buttons) |
| 10 | jack plates | `mix_geom.strip_jack` 36631, `column_jack` 35976; `jacks_*` overlays | **overlay ON TOP**, unclipped to the mixer view (D1) | [skin-bleed.png](analog-overhaul/skin-bleed.png) — jack rings sit over the MASTER OUT header |
| 11 | patch cables | overlay `cables_*` (L2) | out of scope (cards `t_def61be0`/`t_b470fb82`) | — |
| 12 | MASTER fader | `master_volume_controls` 34996, slider 35004, skin 35015-35025 | **skin COVERS base** | [master-out.png](analog-overhaul/master-out.png) (cap in groove) |
| 13 | MASTER numeric readouts (`-1.1`, `0`, peak L/R) | master_out_body 13589 (left column), `db_num` 41017 | **base only** | master-out.png |
| 14 | MASTER FX chip / `reset I` | master_out_body 13589 (FX chip + `reset I` in the left `ui.vertical`) | **base only** | master-out.png |
| 15 | MASTER **meter bars** + dB scale | `paint_stereo_meters` 35084 (reads `kit::METER_BG/GREEN/YELLOW/HOT/TRACK/HOLD`, `CLIP_LED`; no `active_palette`/`theme::` reference) | **untouched** (bars) | master-out.png (meter idle — no signal in the capture) + code read of 35084-35172: only `kit::` consts |
| 16 | MASTER **VU needle + dome** | `vu_needle` overlay, anchor `master.meter` (recorded 13720) | **overlay ON TOP** of the untouched bars; the dome (r = 32) spans the 58 px face and **covers the `-40`/`-60` label galleys** (D3) | [master-out.png](analog-overhaul/master-out.png) |
| 17 | MASTER clip LED | 13700-13706 (`kit::CLIP_LED`) | **untouched** | code read |
| 18 | MASTER **LUFS rows** | `lufs_row` 34972 (caption token, `monospace()` value) | **base only** (caption/readout tokens) | master-out.png |
| 19 | MASTER **spectrum** (frame, grid, labels, bars/line, peak caps) | `paint_spectrum` 35196; bars `paint_trace_points` 35358; line `paint_trace_line` 35424 / `bezier_curve` 35477; ramp `spec_color` 35329; hold/probe `spec_overlay` 13902; calls 13857 / 13885 | **untouched** — reads `kit::SPEC_BG/GRID/TXT/TRACE/PK_HOLD` consts only; **no theme token, skin or overlay anchor reaches it** | [master-out.png](analog-overhaul/master-out.png) — identical to the built-in look; code read of 35196-35328 (no `active_palette`, no `theme::`) |
| 20 | spectrum config row (`points` / `line`, `keep peaks`, `clear`) | `spec_trace_row` 13510 | **base only** | master-out.png |

### 1.2 FX / instrument windows

| # | surface | seam (`file:line`) | treatment today | evidence |
|---|---|---|---|---|
| 21 | hosted-plugin param rows (`params:` window) | `params_body` 6532 → `fxgui::param_row` 370 (slider branch 415-426); **knob skin only at the call site** 6935-6941 | **skin COVERS base** (150 × 18 px slider rect gets a ≈ 7 px pointer disc: the face is not a face) | code read (live capture NOT obtained — the 3BandEQ's native editor opened instead of the param window; honest gap) |
| 22 | stock **script-FX editor** (Compressor etc.) | `fxgui::body` 986; auto-grid `param_row` call 1311; `tr_slider` 669; `tr_knob` 744 (paints from `Kit` knob tokens 810-840); `tr_button` 877; `tr_checkbox` 895 | **base only** — NO skin seam; the `chrome.knob_*` tokens exist but analog sets none | [fx-editor.png](analog-overhaul/fx-editor.png) — plain egui sliders under analog |
| 23 | MIXER CHAIN window | `effects_window` 42371 (title 42380-42382) | **base only** | [chain-window.png](analog-overhaul/chain-window.png) |
| 24 | synth sliders / sampler map | `synth_sliders_body` 21902 (`Slider` 22121, 22394), `smap_body` 21078 | **base only** | code read (no `skin_seam` call in either body: `grep skin_seam` = the call sites listed in § 1.1/1.2 only: 6940, 35017, 36091, 36129, 36167, 36339, 36401-36402, 37530, 37692, 37730, 41677) |
| 25 | drum machine / sample editor | `drum_window` 13347; `sample_edit_window` 10179 (`Slider` 10491) | **base only** | chain-window.png / code read |
| 26 | piano roll chrome + sliders | `roll_inner` 17043 (`Slider` 19576-19590), `auto_inner` 14537 (15177) | **base only**; the roll *grid/notes* are data palettes (not themable) | [chain-window.png](analog-overhaul/chain-window.png) |

### 1.3 Frame, transport, canvas, popups

| # | surface | seam | treatment today | evidence |
|---|---|---|---|---|
| 27 | top bar / transport (PLAY, REC GROUP, METRO, bpm/beat) | `top_bar` 27651; PLAY 27876; `rec_group_button` 28258; METRO ≈ 27908 | **base only** (palette-recolored) | code read of 27651-27930 (the bar is outside the captured crops) + analog.md "Out of reach: transport tape — no anchor" |
| 28 | window title bars / frames | `docked_head` 31390, `embed_chrome` 22857, `dyn_window` 27326, `win_title` 29605; visuals tokens theme/mod.rs:1197-1245 (`window_fill`, `window_stroke`, radii) | **base only** (token-recolored) | chain-window.png (title bars = base egui) |
| 29 | popups / menus | `Popup::menu` 27952, 28169; `visuals.menu_corner_radius` | **base only** | code read |
| 30 | timeline header / ruler / grid toolbar | `ruler_row` 39158, `paint_grid` 39009 (lane bed = `kit::SPEC_BG`, 39030), `grid_toolbar` 38223 (`Slider` 38473) | **base only**; the grid canvas is a data palette (v330 pins the lane bed byte-exact) | code read |
| 31 | clip bodies / waveforms | `clip_paint_color` 1503, fill 39549 | **untouched** (data palette) | code read |
| 32 | scrollbars | `sb_*` tokens, 36813-36818 | **base only** (token-recolored) | code read |
| 33 | settings panel | `settings_panel` 43515 | **base only** | code read |

### 1.4 Defects the audit found (each lands in a slice)

- **D1 — skins and jack plates bleed through windows.** `skin_paint` sets
  `p.set_clip_rect(rect)` (overlay.rs:2565) — the *widget* rect, **not** intersected with the host
  ui's clip rect — and paints into ONE global layer `LayerId(Middle, "slooper-theme-skin")`
  (overlay.rs:2563) above every window. A strip partly scrolled/clipped out of the MIXER panel
  keeps painting its faders where the base widget is clipped away — the likely cause of the faders
  + jack rings drawn over the MASTER OUT header in
  [skin-bleed.png](analog-overhaul/skin-bleed.png) (the capture shows the symptom, the clip read
  at overlay.rs:2563-2565 is the mechanism; S1's pin proves it).
  The jack plates (`jacks_*`, L1 `window_side` → Middle, overlay.rs:2124-2130; clip = the plate's
  own rect) are the same defect class → **S1** (skins) and, for the plates, the cables-fidelity
  card if it touches `mixer.view` clipping (see § 6).
- **D2 — the tick marks mean nothing.** `ticks` draws marks at 25 %/75 % of travel on 2 of the
  4 columns' faders and nowhere on strips. A hardware fader scale marks **unity (0 dB)**, the −∞
  end and +6; pan marks **center**. The marks need `unity`/`kind` seam values (§ 5 F1/F3) → **S2**.
- **D3 — the VU dome covers dB labels** (row 16): a law-8 breach (a decoration covering a text
  galley) → **S7** moves the needle off the label column; pin = needle rect ∩ label galleys = ∅.
- **D4 — skinned controls lose hover/press feedback.** The opaque chrome covers the base hover
  fill (analog.md "Out of reach": *skinned-control hover FILL*). Value + tooltip + cursor survive,
  but the control looks dead → **S2** adds `$hover` / `$active` seam vars.
- **D5 — one skin recipe per KIND for every orientation/size.** The `knob` recipe paints a
  ≈ 7 px pointer disc in a 150 × 18 px slider rect (row 21); the face is not square. A skin needs
  `$rect.w/.h` + primitives to draw an honest face → **S3/S4**.

## 2. Target per surface — hardware-console treatment, seam, cost

Mechanisms: **T** = token recolor (exists) · **K** = existing skin (cover) · **O** = existing
overlay · **new seam** = additive engine work (name given; a theme without the key behaves exactly
as before; each gets its own pin). Cost is against `FRAME_BUDGET_MS = 2.0`; **baselines measured
on `b4d6cf8`** (`cargo test --profile citest --lib -- v338_analog_frame_budget
v358_cables_density_fallback_and_budget v329_line_paint_cost_bounded --nocapture`):
overlay pass `0.196 ms` (v338, 64 tracks), cables `0.281 ms` (cap) / `0.619 ms` (dense 128),
LINE-mode spectrum `0.169 ms` (1200 px). All new costs below are **estimates to be replaced by the
slice's budget pin**.

| surfaces (§ 1 rows) | hardware target | mechanism | cost |
|---|---|---|---|
| 1, 2, 6, 12 faders | a channel fader: recessed slot, **dB scale with unity notch**, a knurled cap with grip lines; the base rail/handle **gone**, not hidden under | **new seam `skin_scope`** (paint inside the host's clip + layer, base paint suppressed via a scoped `Visuals` override while the widget runs — Sense/hit-test/ranges untouched) + **new skin key `paint: [primitives]`** with `$rect.*`, `$norm`, `$unity`, `$kind`, `$hover`, `$active` (S1–S4); retires the `ticks` overlay for faders | ≤ 12 prims × (3 sliders × visible strips); ≈ 0.1 µs/prim measured by the cable budget ⇒ ~0.3-0.5 ms at 64 strips; pin measures |
| 3, 7 mute / solo | a lever/rocker switch whose *throw* shows state (lever up / down + lit legend) | `skins.toggle.paint` with `$mute` / `$solo` (S3/S4) | 2 × 6 prims per strip |
| 3, 7 REC | a lamp with bezel, lens highlight and a glow ring when armed | `skins.led.paint` with `$rec` (S4) | ≤ 8 prims |
| 21, 22 param rows | a rotary knob (skirt, 270° tick ring, pointer) — drawn at the row's *knob zone*, not the 150 × 18 slider rect | move the knob seam INTO the shared renderer `fxgui::param_row` (law 6: hosted `params_body` + stock FX editor + `fxauto-row` share it; the call-site seam 6935-6941 is deleted) and add the same seam to `tr_slider` / `tr_knob` (S5) | per-row ≤ 10 prims |
| 22 (knob tokens) | script-FX `tr_knob` faces in the console palette | **T**: set `chrome.knob_fill/_hover/_ring/_ring_hover` in analog (no engine change; S5) | 0 |
| 15, 16 meter | a two-column **LED ladder** (2 px lit segment per 3 px of travel) with printed bands, a graticule and a recessed bezel; needle kept but off the label column | `data.meter_*` tokens (S6) + new skin kind `skins.meter` housing/mask (S7) | 1 mesh of ≈ h/3 full-width mask strips |
| **19, 20 spectrum** | a **phosphor/LED-ladder analyzer in a recessed bezel**; see § 3 | `data.spec_*` tokens (S6) + new skin kind `skins.spectrum` (S7) | ≈ +0.05 ms POINTS / ≈ +0.17 ms LINE (second stroke) |
| 18 LUFS rows | a segment-display strip would need a font (not themable — only `text.scale`) | **T** only (caption/readout tokens). No bezel is proposed: the rows have no anchor and adding one is layout-adjacent. Stays **base only**, recorded (§ 5 F12) | 0 |
| 13, 14 numerics / chips | base buttons are token-recolored | **T** (done) | 0 |
| 17 clip LED | a real lamp | `skins.led` seam at 13700 (S11, STRETCH) | ≤ 8 prims |
| 23, 24, 25, 26 | slider rows as knobs/faders to match the strips | shared helper `skin_slider(ui, kind, &resp, norm)` called at the plain `Slider::new` sites (S10, STRETCH) | per-row ≤ 10 prims |
| 27 transport | hardware transport keys (PLAY/STOP/REC lamp/METRO) | `toggle`/`led` seams at 27876 / 28258 / 27908 (S9, STRETCH) | ≤ 6 prims × 4 |
| 28 window frames | rack ears + engraved title plate | **new additive kind `skins.window`** + a `window.frame` anchor (S8, STRETCH) — windows are user data; decoration FOLLOWS the live frame rect, never owns it | 1 element / open window |
| 29, 30, 31, 32, 33 | popups, ruler, canvas, clips, scrollbars, settings | **T** only. Clip/lane/grid stay data palettes (§ 3 does NOT overrule them) | 0 |
| 9 | route / SC / FX / synth chips | **T** only (they are *buttons*; hardware-ize via `skins.toggle` is a STRETCH of S9) | 0 |

**What is explicitly NOT proposed (would be layout, law 1):** relocating any panel, adding a
segment-display panel, resizing the meter face, adding rack-rails around docks. Decorations must
stay inside the rect the base already allocated.

## 3. The master-out spectrum analyzer (the user's named example)

**Today (row 19, verified):** `paint_spectrum` (35196) / `paint_trace_*` (35358, 35424) /
`spec_overlay` (13902) read only `kit::SPEC_BG/GRID/TXT/TRACE/PK_HOLD` and `spec_color`'s fixed
teal→cyan→warm ramp. Under analog the panel is *pixel-identical* to the built-in look — a cool
gray-blue slab inside a warm console — which is exactly the report.

### 3.1 The treatment — "LED-ladder / phosphor" analyzer in a recessed bezel

- **Housing.** A recessed bezel around the panel rect: 2 px outer ring in the wood tone, 1 px
  inner shadow on top/left (two hairlines), four rivets at the corners (the tape-rivet idiom).
  Painted by the new `skins.spectrum` housing primitives **inside the allocated rect** (rect
  unchanged — law 1).
- **Bed + graticule.** Bed = the console groove `#16120e` (`data.spec_bed`; the *arrangement lane
  canvas keeps `SPEC_BG`* — see § 3.3). The decade verticals (100/300/1k/3k/10k) and the dB
  horizontals sit at the **exact positions the base computes** (`x_of`, `spec_y_of`) retoned as
  amber hairlines (`data.spec_grid`); axis text uses the caption tone.
- **POINTS mode = LED ladder.** The 2 px bars (3 px pitch — `spec_bar_geometry`, untouched) are
  recolored through the ramp below and then crossed by **one mesh of 1 px bed-colored scan rows
  every 3 px** (full panel width, painted after the bars): each lit bar reads as stacked 2 px LED
  segments. The mask never touches an x-extent — bar rects are byte-identical to built-in.
- **LINE mode = phosphor.** The existing smoothed spline is stroked twice: a wide dim underlay
  (width 4.0, 25 % alpha of the core tone) then the unchanged 1.6 px core — the afterglow of a
  scope trace. Same `bezier_curve` batching (v329), one extra batched mesh.
- **Peak caps / hold.** Cap = a pale cream (`data.spec_trace`); `keep peaks` hold = coral
  (`data.spec_hold`) — the two layers stay distinguishable in hue AND luminance (v276 intent).
- **Ramp.** Same level→t map as today (`t = (db+120)/120`, `spec_color` 35329 stays the ONE
  mapping home — it just reads three palette stops instead of three literals).

### 3.2 Data-meaning is preserved — the rules the resolver enforces

| rule | how |
|---|---|
| **equal-width bars (law 2)** | `SPEC_BAR_PITCH_PX`, `spec_bar_geometry`, `spec_bar_first_cell`, `spec_cell_of_x` untouched; pins `v274_bar_geometry_equal_width`, `v274_eq_bars_mirror_width_law` stay green and a new pin asserts the analog bar rects (x, width) equal the built-in rects frame for frame |
| **level reads without hue** | ramp stops must be **strictly luminance-monotone** (`lo < mid < hi`); the resolver REJECTS the `data.spec_*` group otherwise (a theme cannot make loud look quiet) |
| **3:1 (law 8)** | each ramp stop, trace, hold, grid-label ≥ 3:1 vs `data.spec_bed` AND vs the panel; checked at resolve like the chrome floors |
| **thresholds** | meter band edges stay −12 / −3 dB (`seg(...)` calls in 35084) — only the tones change; bands are also coded by position + the dB scale + the numeric peak readout (never color alone) |
| **no second mapping** | the theme supplies tones, never a transform; the dB→y, f→x laws live where they live today |

**Proposed analog values** (contrast measured, WCAG; bed `#16120e` / panel `#201c17`):

| token | value | vs bed | vs panel | note |
|---|---|---|---|---|
| `data.spec_lo` | `#a6702f` | 4.42 | 4.02 | lum 0.199 |
| `data.spec_mid` | `#d9a45f` | 8.36 | 7.60 | lum 0.421 (= analog accent) |
| `data.spec_hi` | `#f6e3b4` | 14.70 | 13.36 | lum 0.712 |
| `data.spec_trace` | `#fff1cc` | 16.60 | 15.09 | peak caps |
| `data.spec_hold` | `#f07f66` | 7.04 | 6.40 | `keep peaks` (the cable-coral tone) |
| `data.spec_txt` | `#a2967f` | 6.39 | 5.81 | axis labels (= `chrome.caption`) |
| `data.spec_grid` | `#4c4133` | 1.87 | 1.70 | decorative hairline — exempt like the sep family, never carries meaning |
| `data.meter_ok` / `_warn` / `_hot` | `#94c391` / `#d9a45f` / `#e0553f` | 9.29 / 8.36 / 4.92 | 8.45 / 7.60 / 4.47 | bands also by position (above) |
| `data.meter_hold` | `#ece4d4` | 14.74 | 13.40 | peak-hold line |

(Reproduce: the WCAG formula in `kit::contrast_ratio`, kit.rs:277.)

### 3.3 `docs/THEMING.md` § "Not themable (v1)" — what the request overrules and what it does not

- **Overruled (this PR amends THEMING.md with the 2026-12-13 citation):** the **MASTER OUT meter
  and spectrum painters only** — the `METER_*` bars and `SPEC_*` panel/trace/hold/text tones,
  through the new `data.*` token family + the `skins.meter` / `skins.spectrum` kinds. The user named
  the master-out analyzer ("things don't even change at all (like the master out spectrum
  analyzer)"); the meter is the same section (rows 15-17) and the same 'data painted in a console'
  contradiction.
- **NOT overruled (stay fixed):** clip / note / lane colors, the **arrangement grid and lane bed**
  (`paint_grid` reads `kit::SPEC_BG` and the v330 pins hold it byte-exact — so `data.spec_bed` is a
  *separate* `Palette` field, never a retint of `SPEC_BG`), the clip LED's alarm tone (`CLIP_LED`,
  until the STRETCH lamp slice S11 gives it a *skin* rather than a recolor), and the script-canvas
  fill. The v1 rationale ("they encode meaning, not decoration") still holds for those.
- **Why `Palette` fields, not new `kit` consts:** `kit.rs` stays the single home (law 7); the new
  fields' BUILTIN values reference the existing consts, so `COLOR_BASE` (law 9) gains **zero**
  literal rows; the data painters switch from `kit::SPEC_*` to `kit::active_palette().spec_*`.

### 3.4 Allocation + repaint

`paint_spectrum` / `paint_trace_*` / `bezier_curve` are source-scanned by
`v163_paint_path_never_allocates`; the new skin seam call therefore lives in `master_out_body`
(before / after the `paint_spectrum` call at 13857 / 13885), **not** inside those bodies. The
overlay/skin pass is paint-tier — it never requests a repaint (v251/v269 law); the meter pump
already drives the spectrum's repaint.

## 4. Slice plan

IDs are stable; ONE PR per slice; **MUST** = removes the "slapped on top" feel for the most-used
surfaces (mixer strips/columns, fx param rows, master out) + the spectrum. Pins are named
`v<NN>_<stem>` where `<NN>` = the next free version at implementation time (the stems are the
contract). Every slice: `cargo test design_audit` before pixel changes, both-OS clippy
(`--all-targets` native AND `x86_64-pc-windows-gnullvm`), `scripts/test-quick.sh` green, and
**built-in byte-identical** (`v338_analog_live_restyle` walks both directions).

| id | tag | title | one-line scope |
|---|---|---|---|
| S1 | MUST | skins honour the host clip + layer (D1) | seam fix, no new look |
| S2 | MUST | skin state vars + scale values (D2, D4) | `$hover $active $kind $unity $rect.*` |
| S3 | MUST | skin `paint[]` primitives + `replace` scope (D5) | the engine half of "not on top" |
| S4 | MUST | bundled analog: fader / pan / toggle / led rebuilt as replacing skins | the visible half |
| S5 | MUST | FX param rows: seam into the shared `fxgui::param_row` + `tr_*` + knob tokens | stock editor finally themed |
| S6 | MUST | `data.*` palette tokens for MASTER meter + spectrum | spectrum visibly changes |
| S7 | MUST | `skins.spectrum` + `skins.meter` housing / LED-ladder / phosphor; VU off the labels (D3) | the named example, finished |
| S8 | STRETCH | `skins.window` + `window.frame` anchor (rack ears, title plates) | frames |
| S9 | STRETCH | transport + chips as hardware keys via toggle/led seams | top bar |
| S10 | STRETCH | `skin_slider` helper at the plain `Slider::new` sites (synth/sampler/drum/roll/automation/settings) | remaining windows |
| S11 | STRETCH | clip LED → `skins.led` lamp (keeps the alarm tone) | meter lamp |
| B1-B4 | BASE-GUI | behavior changes — **separate cards, not this program** (§ 5) | detents, rotary drag, ballistics |

### S1 — skins honour the host clip + layer *(MUST)*
- **Change:** `skin_seam` (ui.rs:26398) passes `ui.clip_rect()` and `ui.layer_id()`;
  `skin_paint` (overlay.rs:2544) clips to `rect ∩ host_clip` and paints into the HOST's layer
  (`ctx.layer_painter(host_layer)`, shapes added after the base widget's, so z-order = paint
  order); `skin_text` (overlay.rs:2672) likewise. The `order: Order` parameter and the global
  `slooper-theme-skin` layer id go away (nothing outside `skin_seam` calls them).
- **Acceptance (observable):** with a strip clipped out of the MIXER panel by the viewport, **no
  skin shape lands outside the panel clip**; the MASTER OUT header shows no fader/jack paint
  ([skin-bleed.png](analog-overhaul/skin-bleed.png) fixed). A skin under a floating window is
  covered by it. Built-in unaffected.
- **Pins:** `v<NN>_skin_clips_to_host_clip_rect` (shape census: every skin shape's clip ⊆ host
  clip), `v<NN>_skin_z_order_follows_host_layer`, retarget `v331_overlay_no_repaint_wake`'s source
  anchors and the v331 AC4 `skin_seam`/`skin_paint` source pins (ui.rs:58872-58880).
- **Cost:** none. **Seam:** existing, argument change.
- **SHIPPED v388 (2026-12-13):** `skin_paint`/`skin_text` take a `SkinHost { layer, clip }` built by `App::skin_host(ui)` (the calling Ui's own layer + clip rect); clip = `rect ∩ host.clip`; the global skin layer ids are gone. Pins `v388_skin_clips_to_host_clip_rect`, `v388_skin_z_order_follows_host_layer`.

### S2 — skin state vars + scale values *(MUST)*
- **Change:** `SeamVars` (overlay.rs:1357) gains `hover`, `active` (pressed/dragging; from the
  base `Response`, which the call sites already hold), `kind` (0 vol · 1 gain · 2 pan · 3 master),
  `unity` (normalized 0 dB for vol/gain — `VOL_UNITY_MIDI`/127, `GAIN_UNITY_MIDI`/127 —, centre
  64/127 for pan), and the expression names `$hover $active $kind $unity $rect.x/.y/.w/.h`
  (documented in THEMING.md, v315 doc pin). No base behavior changes.
- **Acceptance:** an analog chrome fill bound to `sel($hover, …)` changes when the pointer is on
  the control and the control still reports `hovered()`, tooltip, cursor and value echo exactly as
  before (D4 fixed); `$unity` equals the helper values at every call site.
- **Pins:** `v<NN>_skin_hover_active_vars`, `v<NN>_skin_unity_matches_helpers` (reads
  `VOL_UNITY_MIDI` / `GAIN_UNITY_MIDI`, no literals), extend `v331_skin_values_identical`.
- **Cost:** negligible (bools/floats on an existing struct).
- **SHIPPED v390 (2026-12-13):** `SeamVars` gains `hover`/`active`/`kind`/`unity`/`rect` (`SEAM_KIND_*`, `seam_unity()`, `PAN_CENTRE_MIDI`; `App::seam_vars_for` + `SeamVars::with_response` at every call site). Pins `v390_skin_hover_active_vars`, `v390_skin_unity_matches_helpers`; `v331_skin_values_identical` now carries a `sel($active,…$hover…)` chrome.

### S3 — skin `paint[]` primitives + `replace` scope *(MUST)*
- **Change:** (a) `skins.<kind>.paint: [primitives]` — the SAME closed primitive grammar as
  overlays (`rect/circle/line/bezier/text/arc`; `image` allowed), evaluated against the seam vars +
  `$rect.*`, **cap 12 prims per skin kind** (`SKIN_PRIM_CAP`, a `GEOM_BASE` row), evaluated only for
  *painted* widgets. (b) `"replace": true` (supersedes the cover-up semantics of
  `hide_base_indicator`, accepted-and-ignored since v392, deprecation diag added v900): the seam wraps the widget in
  **`skin_scope(ui, kind, |ui| …)`** which, when a skin with `replace` is active, runs the widget
  under a scoped `Visuals` override (inactive/hovered/active/open `bg_fill`, `weak_bg_fill`,
  `fg_stroke`, `bg_stroke` = transparent, `slider_trailing_fill = false`, handle expansion 0) —
  Sense, hit-test, ranges, hover text, keyboard/MIDI-learn untouched (law 1). With no skin /
  no `replace` the closure runs directly: **no scope, no clone, byte-identical**.
- **Acceptance:** in analog, the vol fader's *base* rail and handle shapes are absent (shape census
  inside the rect = only the skin's), the control still drags, double-click-resets, shows its tooltip
  and echoes `track N: vol …`; built-in unchanged.
- **Pins:** `v<NN>_skin_replace_suppresses_base_paint` (census), `v<NN>_skin_replace_keeps_hit_test`
  (drives drag + double-click through `frame()`), `v<NN>_skin_prim_cap_and_budget` (64 tracks ×
  vol+gain+pan+mute+solo+rec at the cap ⇒ < `FRAME_BUDGET_MS`, DIAG line), `v<NN>_skin_scope_noop_without_skin`,
  `design_audit` GEOM row + justification.
- **Cost:** ≈ one scoped `Visuals` clone per replaced widget **only when a replacing skin is active**
  (estimate ≤ 0.2 ms at 64 strips; the budget pin is the arbiter).
- **Risk to watch:** `Slider` paints handle/rail from `ui.style().interact(response)` — if egui
  0.36's slider reads visuals the override misses, the census pin goes red; do NOT widen the
  scope — fall back to `hide_base_indicator`-style cover for that kind and record it.

- **SHIPPED v392 (2026-12-13):** `skins.<kind>.paint` (overlay grammar through the one `paint_prim`; `SKIN_PRIM_CAP` = 12, a `GEOM_BASE` row) + `"replace": true` → `App::skin_scope` (a scoped `Style` swap — widget fills/strokes/selection transparent, no trailing fill, no handle growth — only when the active skin for that kind replaces; otherwise the closure runs directly, no clone). Wrapped sites: fader sliders (strip/column vol-gain-pan, master), strip + column mute/solo, REC lamp. egui 0.36's `Slider` honours the override (rail = `widgets.inactive.bg_fill`, handle = `interact().bg_fill/fg_stroke/expansion`; trailing fill = the visuals flag), so no `hide_base_indicator` fallback was needed. The replaced widget still EMITS its rail/handle shapes, fully transparent (zero visible pixels) — the census pin counts visible shapes. Pins `v392_skin_replace_suppresses_base_paint`, `v392_skin_replace_keeps_hit_test`, `v392_skin_prim_cap_and_budget`, `v392_skin_scope_noop_without_skin`, `v392_skin_paint_replace_schema`. The `knob` kind's scope site lands with S5 (the shared `fxgui::param_row`).

- **SHIPPED v396 (2026-12-14, S5):** the `knob` seam moved INTO the shared renderer: `fxgui::knob_seam` is the ONE `skin_seam_in(.., "knob"` in the tree, called from `param_row`'s slider branch and `tr_slider`; the `params_body` call-site seam is deleted (law 6). The knob zone is `thickness × thickness` at the left end of the slider's own rect (`$rect.w/.h` = the zone); `App::skin_scope_readout` is the knob kind's `replace` scope — unlike the fader scope it keeps the value box's frame/text (a param row is slider + value box) and removes only the rail/handle, then `knob_seam` paints the thin 3 px track + accent fill (the fill rides the true handle position). Enum picker rows get no face. Analog sets `chrome.knob_*`. Pins `v396_param_row_knob_seam_shared`, `v396_stock_fx_editor_gets_knob_skin`, `v396_hosted_param_rows_get_knob_skin`, `v396_script_knob_tokens_themed`.

### S4 — bundled analog rebuilt on replacing skins *(MUST)*
- **Change (theme-file only + retargeted pins):** `themes/analog.theme.jsonc` fader/pan/toggle/led
  skins gain `replace: true` + `paint[]`: groove, **dB scale with unity notch** (`$unity`), −∞/+6
  end marks, knurled cap with grip lines, hover/active variants; pan gets a **center notch**; mute /
  solo get a lever whose throw (up/down) + lit legend show state; REC gets bezel + lens + glow ring.
  The `ticks` overlay element is **removed** (its job is now inside the skin, on strips too — D2).
  Header comment's contrast matrix updated (law 8, measured).
- **Acceptance:** dock strips and mix-page columns show a unity-marked scale on every level control
  and a centre mark on pan; mute/solo/REC read by SHAPE (lever position/lamp glow) as well as tone;
  no base rail/handle visible; selecting built-in restores the base paint.
- **Pins:** retarget `v338_analog_paint_only`, `v338_analog_contrast_matrix`,
  `v338_fader_seam_strip`, `v338_toggle_led_seams`, `v338_analog_ledger_doc` (needles `ticks`
  → `scale`); add `v<NN>_analog_scale_marks_at_unity` (mark y == unity y within 0.5 px for vol/gain
  at two track heights), `v<NN>_analog_state_by_shape` (mute/solo/rec differ with colors masked).
- **Docs:** `analog.md` "alternate path" table rewritten per control (the skin is now the whole
  paint; the un-themed path = built-in).
- **SHIPPED v398 (2026-12-14):** `themes/analog.theme.jsonc` `fader` / `toggle` / `led` are replacing skins (8 / 3 / 3 `paint[]` primitives); the `ticks` overlay element is gone (8 overlay elements remain). ONE fader recipe serves both orientations by blending on `clamp($rect.h - $rect.w, 0, 1)` and mirrors egui's slider travel maths, so the printed unity notch sits exactly under the cap at unity. Pins `v398_analog_scale_marks_at_unity`, `v398_analog_state_by_shape`, `v398_analog_replaces_base_paint_everywhere`; retargeted `v338_analog_paint_only` / `_contrast_matrix` / `_ledger_doc` / `_fader_seam_strip` / `_toggle_led_seams` / `v338_analog_bundled_resolves_clean`.

### S5 — FX param rows themed through the SHARED renderer *(MUST)*
- **Change:** move the `knob` seam INTO `fxgui::param_row` (370; slider branch 415-426) and add the
  seam to `tr_slider` (669) / `tr_knob` (744); delete the call-site seam at ui.rs:6935-6941 (law 6:
  hosted `params_body` 6932, stock auto-grid 1311, `fxauto-row` all inherit it). The knob skin
  paints at a **square knob zone** (left of the slider rect, `h × h`, `$rect.w/.h` = the zone) and
  the slider renders under the S3 `replace` scope as a thin track, so the row is *knob + value*
  rather than a pointer in a slider. `tr_knob`'s hand-painted face already reads the
  `chrome.knob_*` tokens — analog sets them (`knob_fill #16120e`, `knob_ring #4c4133`, hover
  variants, all measured). **No layout change**: the zone lives inside the row rect the slider
  already occupies.
- **Acceptance:** the Compressor editor under analog shows knob faces on every param row
  ([fx-editor.png](analog-overhaul/fx-editor.png) before → after); hosted param windows too;
  built-in byte-identical; drag/double-click/right-click-automation unchanged.
- **Pins:** `v<NN>_param_row_knob_seam_shared` (source pin: exactly ONE `skin_seam(.., "knob"` in
  the tree and it is inside `fxgui::param_row`; retarget the v74 `param_row` needle pins, ui.rs:
  77043-77049), `v<NN>_stock_fx_editor_gets_knob_skin` (census in the real `fxgui::body`),
  `v<NN>_script_knob_tokens_themed`.
- **Cost:** ≤ 10 prims × rows in view.

### S6 — `data.*` palette tokens for MASTER meter + spectrum *(MUST)*
- **Change:** `kit::Palette` gains the § 3.2 fields (`spec_bed/_grid/_txt/_lo/_mid/_hi/_trace/_hold`,
  `meter_bed/_track/_ok/_warn/_hot/_hold`; BUILTIN = the existing consts — zero new literals);
  `schema.rs` + `theme_schema.jsonc` gain the `data.*` tokens with floor pairs; the resolver
  enforces § 3.2 (≥ 3:1 vs `data.spec_bed`/panel; ramp strictly luminance-monotone; trace ≠ hold);
  `paint_stereo_meters` / `paint_spectrum` / `paint_trace_*` / `spec_color` / `spec_overlay` read
  `active_palette()`. `docs/THEMING.md` token reference + the **Not themable amendment (this PR
  drafts the text; S6 wires it)**. Analog sets the § 3.2 values.
- **Acceptance:** the analog spectrum + meter are visibly amber/cream on the console bed and
  **the built-in look is byte-identical**; bar geometry identical.
- **Pins:** `v<NN>_data_tokens_builtin_identical` (Palette BUILTIN == consts; the v174 frozen-token
  pin family extended), `v<NN>_data_ramp_monotone_rejected`, `v<NN>_data_floor_rejected`,
  `v<NN>_spectrum_bars_unchanged_under_analog` (rects equal built-in), `v274_*` and
  `v163_paint_path_never_allocates` green, `v315_theming_guide_documents_every_hook`.
- **Cost:** zero per frame beyond a `Palette` read.

### S7 — `skins.spectrum` + `skins.meter`; VU off the labels *(MUST)*
- **Change:** two new skin kinds (additive; the resolver rejects an unknown kind today — add them
  to the closed set) with `paint[]` housing/graticule primitives evaluated once per frame at the
  seam sites in `master_out_body` (not inside the scanned painters, § 3.4), plus two engine toggles
  the skin can request: `mask: "ladder"` (the 3 px scan-row mesh, § 3.1) and `trace: "phosphor"`
  (the second batched stroke). The `vu_needle` overlay is re-anchored so needle + dome sit over the
  bar columns only (no label galley overlap, D3).
- **Acceptance:** [master-out.png](analog-overhaul/master-out.png) after: bezel + graticule + LED
  ladder in POINTS, phosphor in LINE, hold coral, labels retoned and unobstructed; every bar the
  built-in x/width (law 2).
- **Pins:** `v<NN>_spectrum_ladder_mask_never_alters_bar_rects`,
  `v<NN>_spectrum_phosphor_second_stroke_only_in_line`, `v<NN>_vu_needle_clear_of_label_galleys`
  (needle rect ∩ galley rects = ∅ at 3 meter heights), `v<NN>_master_skins_frame_budget`
  (< 2.0 ms incl. LINE), retarget `v338_master_anchors`.
- **Cost:** POINTS ≈ +0.05 ms; LINE ≈ +0.17 ms (estimates; pin arbitrates).

### S8-S11 — STRETCH (posted on the impl card as `SLICE <id> <title> | owner-lane | priority`)
- **S8** `skins.window` + `window.frame` anchor — rack-ear frames/title plates. Windows are user
  data: decoration follows the live frame rect only. Needs a `v1` anchor in `AnchorGeom`
  (overlay.rs:1861). | ui-designer | 2
- **S9** transport PLAY/STOP/REC-GROUP/METRO + route/SC/FX chips as hardware keys via the existing
  `toggle`/`led` seams at 27876 / 28258 / 27908 and the chip rows (9). | ui-designer | 2
- **S10** `skin_slider` helper at the plain `Slider::new` sites (22121, 22394, 10491, 19576-19590,
  15177, 38473, 43567) so synth / sampler / drum / roll / settings sliders match. | ui-designer | 2
- **S11** clip LED lamp via `skins.led` (keeps `CLIP_LED` as the lit tone). | ui-designer | 1

## 5. The functional half — real analog control behavior, without adding capability

"Functional" means *behaviour a hardware control teaches the hand*, never new capability, never a
moved panel. Each item is classified **THEME** (paint/state-feedback a theme can do once S1-S4 land)
or **BASE-GUI** (changes how the control *behaves* — a separate card, flagged, not in the impl
program).

| # | analog behavior | usability win | class | lands in |
|---|---|---|---|---|
| F1 | **Unity notch + end marks on level faders** (0 dB / −∞ / +6; gain 0 dB / −∞ / +10) | finds unity without reading the number; D2 | THEME | S2 (`$unity $kind`) + S4 |
| F2 | **Pan center notch** (64 = centre) | centres by eye | THEME | S2 + S4 |
| F3 | **Hover / pressed feedback on skinned controls** (D4) | a skinned control no longer looks dead under the pointer | THEME | S2 + S4 (`$hover $active`) |
| F4 | **Toggle throw** — mute/solo lever up/down + lit legend (state by shape, not only tone) | a11y + glanceable | THEME | S3 + S4 (`$mute $solo`) |
| F5 | **REC lamp glow ring** when armed / recording | glanceable record state | THEME | S4 (`$rec`) |
| F6 | **Knob face with a 270° tick ring** matching the hosted + stock param rows | the same control reads the same everywhere (law 6) | THEME | S5 |
| F7 | **LED-ladder meter bands printed on the face** (−12 / −3 dB edges) | band thresholds readable without color | THEME | S7 |
| F8 | **Unity-detent SNAP** (magnetic ±1-step stick at 0 dB while dragging) | exact unity by hand | **BASE-GUI** (value mapping in `level_row`/`mix_column`) | **B1** — own card; note: double-click-to-unity already exists (ui.rs:41740) so the win is smaller than it sounds |
| F9 | **Pan centre detent** (stick at 64) | exact centre by hand | **BASE-GUI** | **B2** (same card as B1) |
| F10 | **Rotary-drag knobs** (vertical drag like `tr_knob`'s 180 px full range, vs the horizontal linear slider the param rows use today) | the pointer's motion matches the gesture | **BASE-GUI** (new gesture class; design § 11.4 deferred it *by decision*) | **B3** — needs a user decision (conflicts with the linear-drag muscle memory of hosted rows) |
| F11 | **Real VU ballistics** (300 ms integrate) on the needle | looks like a VU | **BASE-GUI / honesty conflict**: the needle reads the SAME published level as the numeric readout (design § 11.8 "no hidden smoothing"); smoothing it makes the needle disagree with the number | **B4** — recommend **do not do**; listed for completeness |
| F12 | Segment-display *font* for LUFS rows | looks like hardware | **NOT POSSIBLE**: fonts are not themable (`text.scale` only) — recorded, not slice |

## 6. Open decisions and coordination (none blocks the MUST slices)

- **No slice moves a panel or re-lays-out a surface** (checked slice by slice) — so this card
  completes rather than blocks; the impl card is unblocked on merge.
- **Decisions for the user (B-slices only; not needed for S1-S7):** B1/B2 (detent snap — wanted
  at all?), B3 (rotary drag vs the current linear drag on param rows — which gesture?),
  B4 (VU ballistics — recommended NO). Posted as a card comment.
- **Coordination with `t_def61be0` (cable fidelity):** D1's *jack-plate* half (the `jacks_*` L1
  plates paint through windows because their clip is the plate rect) is the same family as the
  cable layer's mixer-viewport clip. Whichever lands first owns the plates; S1 here covers only the
  SKIN half. The impl card must `git grep jacks_` on staging before touching it.
- **Not a regression of anything shipped:** every existing pin that quotes the old contract
  (`ticks` overlay, `hide_base_indicator` = cover, `skin_seam(.., Order::Middle)`) is named in the
  slice that retargets it (law 10 mirror rule).

## 7. Evidence index

| file | what it shows |
|---|---|
| [analog-overhaul/strip-faders.png](analog-overhaul/strip-faders.png) | dock strips under analog: groove + cap, plates, jack plate, plain chips |
| [analog-overhaul/mix-columns.png](analog-overhaul/mix-columns.png) | mix-page columns: vertical faders with caps, no scale; tape + cheeks |
| [analog-overhaul/master-out.png](analog-overhaul/master-out.png) | MASTER OUT: untouched meter + spectrum, VU dome over label column |
| [analog-overhaul/skin-bleed.png](analog-overhaul/skin-bleed.png) | D1: faders + jack rings painting over the MASTER OUT header |
| [analog-overhaul/fx-editor.png](analog-overhaul/fx-editor.png) | stock script-FX editor: plain sliders under analog (row 22) |
| [analog-overhaul/chain-window.png](analog-overhaul/chain-window.png) | MIXER CHAIN / roll / drum windows: base chrome under analog |

Honest gaps: row 21 (hosted param window) has **no live capture** — the 3BandEQ opened its
native editor instead of the param window; the verdict rests on the code read (ui.rs:6932-6941).
Rows 24-26, 29-33 rest on code reads (named per row), not captures.
