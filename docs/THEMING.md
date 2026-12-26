# Custom themes

Slooper's look is **built in** — the compiled-in UI is the default and stays
byte-identical unless you pick a theme. A **theme** is one data file,
`<id>.theme.jsonc`, that restyles the app and folds away secondary chrome.
Themes are data, never code: they set named values (colors, spacing, rounding,
text scale) and flip named surface flags. There is no scripting, no include of
other files, no layout takeover.

The full design rationale is [THEMING-DESIGN.md](THEMING-DESIGN.md); the
bundled quiet example theme is documented in [themes/minimal.md](themes/minimal.md)
and the bundled hardware-console theme in [themes/analog.md](themes/analog.md);
the machine-readable contract that seeds itself into your themes folder is
`theme_schema.jsonc`.

## Quickstart (5 minutes)

1. **Find the themes folder** (first run creates it):

   | OS | location |
   | --- | --- |
   | Linux | `~/.local/share/slooper/themes` (honours `$XDG_DATA_HOME`) |
   | Windows | `%LOCALAPPDATA%\slooper\themes` |

   `SLOOPER_THEMES_DIR=<dir>` overrides it; `SLOOPER_DATA_DIR=<dir>` moves the
   whole app-data folder (and the themes folder with it).
   The folder comes seeded with `theme_schema.jsonc` (the contract — rewritten
   by the app whenever it goes stale), `hello.theme.jsonc` (the worked example)
   and reference copies of `minimal.theme.jsonc` + `analog.theme.jsonc`.

2. **Copy `hello.theme.jsonc`** to `<your-id>.theme.jsonc` — `id` is
   `[a-z0-9_-]`, 1–32 chars; `builtin`, `dark`, `light`, `default`,
   `minimal` and `analog` are reserved. Edit it.

3. **Settings ▸ GUI ▸ ui theme ▸ reload** (or `Ctrl+K` → `reload themes`) to
   rescan the folder, then pick your id in the same **ui theme** combo.
   Only the *active* theme's file is watched; saving it rescans the folder, which also
   picks up new files (see [Hot reload](#hot-reload)).

4. Over MCP or from a script: `settings.set {"name":"ui_theme","value":"<id>"}`
   (`settings.list` shows the live `choices`). Choosing `builtin` restores the
   compiled-in look exactly.

That is the whole loop. Everything below is reference.

## Author tour (one page)

What a theme can touch, in the order you will meet it:

1. **Tokens** — named colors, spacing, rounding, text scale (`chrome.*`,
   `visuals.*`, `spacing.*`, `text.*`). Set a value, or derive it from `vars`
   with an expression. Every text tone is checked against the 3:1 floor on the
   surfaces it sits on. Full list: [Token reference](#token-reference-t1).
2. **Surfaces** — `surfaces` folds secondary chrome away (never deletes it).
   Protected surfaces refuse `false`. See [Surface flags](#surface-flags-t2--fold-never-delete).
3. **Layout behavior** — `layout.scale_interactables` (default `false`) keeps
   mixer controls a fixed size while a track or the mixer resizes. Set `true`
   only to restore proportional scaling. See [layout flags](#layout--behavior-flags-v327).
4. **Custom elements** — `overlay` draws shapes anchored to a named surface
   (a mixer fader, a strip, the master meter); `skins` re-paints the fader, knob,
   toggle and LED without changing hit-tests or values. Both are data, not
   code. See [Custom elements](#custom-elements-t4--overlay-and-skins).

**Add a decoration (minimal example).** Put this in your theme file. It draws a
small orange bar on top of track 0's fader, and nothing else changes:

```jsonc
{
  "slooper-theme": 1,
  "name": "Fader marker",
  "overlay": {
    "elements": [
      {
        "id": "fader-marker",
        "layer": "surface",
        "anchors": [ { "surface": "mixer.fader", "track": 0, "point": "center" } ],
        "primitives": [
          { "kind": "rect", "x": "=$a[0].x - 9.0", "y": "=$a[0].y - 2.0",
            "w": 18.0, "h": 4.0, "fill": "#ff6a3d", "radius": 2.0 }
        ]
      }
    ]
  }
}
```

Anchor and primitive names come from the [overlay section](#overlay--anchored-primitives);
`$a[0].x` / `$a[0].y` are the resolved anchor point. An element whose anchor is
hidden or scrolled out this frame is dropped, never drawn in a stale spot.

**Worked example: `analog`.** The bundled hardware-console theme uses every
layer above: the palette and `ensure_contrast` for chrome, `skins.fader` /
`skins.toggle` / `skins.led` for the console controls, `for: "tracks"` for the
per-track tape bands, and `for: "cables"` for the patch cables over the mixer
routing. Read [themes/analog.md](themes/analog.md) for what each piece does and
how to turn it off.

## File anatomy

```jsonc
{
  "slooper-theme": 1,        // REQUIRED — the ABI major this build speaks
  "name": "My theme",        // picker label (default: the file id)
  "base": "dark",            // the built-in variant patched: "dark" | "light"
  "vars": { "hi": "#ffb86b" },          // named values, referenced "$hi"
  "chrome":  { "accent": "$hi" },       // app chrome colors (kit::Palette)
  "data":    { "spec_mid": "#d9a45f" },  // MASTER OUT spectrum + meter tones (v390)
  "visuals": { "panel_fill": "#14161a" }, // egui surfaces, rounding, strokes
  "spacing": { "item_spacing": [4, 3] },  // px
  "text":    { "scale": 1.0 },           // text-size multiplier
  "layout":  { "scale_interactables": false }, // behavior flags (v327)
  "animation_time": 0.15,                // 0–0.5 s (top level)
  "surfaces": { "hints.inline": false }, // fold named chrome (never delete)
  "suggest":  { "windows": { "show_binds": false } } // explicit-apply hints
}
```

Every key is OPTIONAL except `slooper-theme`. Anything you omit inherits the
built-in variant, so a valid theme can be one line:

```jsonc
{ "slooper-theme": 1, "name": "My theme" }
```

- **File format**: JSONC — JSON plus `//` and `/* */` comments and trailing
  commas. UTF-8 required; a leading BOM and CRLF line endings are accepted.
- **Values**: `"#rgb"`, `"#rrggbb"` or `"#rrggbbaa"`, a number, a boolean, a
  `[x, y]` pair, one of the listed strings, or an expression: `"$name"` (a
  `vars` entry) or `"=expr"` (a pure expression).
- **Unknown keys are ignored with a warning** (forward compatibility) —
  `chrome: { "accnt": … }` never silently works, it says so.
- **Budgets** (work limits, deterministic): ≤ 256 KiB per file, ≤ 64 theme
  files scanned, ≤ 512 vars per theme, ≤ 4096 expression nodes, expression
  nesting ≤ 16.

## Expressions

A small, total, pure language: no loops, no I/O, no state.

```
expr := number | #hex | $name | fn(expr,…) | expr (+|-|*|/) expr | (expr)
```

| function | result |
| --- | --- |
| `mix` | lerp two colors (gamma space) or two numbers, `t` 0..1 |
| `lighten` | `mix` toward white, `k` 0..1 |
| `darken` | `mix` toward black, `k` 0..1 |
| `alpha` | same color with opacity `a` (0..1) |
| `rgb` / `rgba` | build a color (channels 0..255, `a` 0..1) |
| `min` / `max` / `clamp` | numbers |
| `contrast` | WCAG contrast ratio of two colors (a number) |
| `ensure_contrast` | nudge `fg` toward white/black until the ratio holds — the one-call fix for the contrast floor |
| `sel` | pick `a` when `cond` (a bool) holds, else `b` — the state-driven lamp/plate idiom (v338) |
| `and` / `or` / `not` | boolean combinators over bool bindings (`sel(or($is_sc, $is_slot), …)`) — the cable-gate idiom (v358); the language still has no bool literals or comparison operators |

Example — a derived muted text tone that always clears 3:1 on the panel:

```jsonc
{ "slooper-theme": 1,
  "vars": { "bg": "#14161a", "fg": "#e4e6eb" },
  "visuals": { "panel_fill": "$bg", "selection_bg": "#2a2c33" },
  "chrome": { "muted": "=ensure_contrast(mix($fg, $bg, 0.45), $bg, 3.0)" } }
```

Exceeding a budget or a var cycle is FATAL (the whole theme is rejected); every
other expression problem rejects only the token that used it.

## Token reference (T1)

Every token a theme may set, with the built-in dark default, the range and the
surfaces its contrast floor is checked against (`—` = decorative/exempt). This
table is checked against the engine's tables by a test — a token that ships
without a row here fails CI.

### `chrome.*` — app chrome colors (`kit::Palette`)

| token | what it paints | dark default | floor vs |
| --- | --- | --- | --- |
| `chrome.accent` | selection frames, drag highlights, kit readouts, knob needle | `#96c8ff` | panel, window |
| `chrome.text` | bridge captions, noninteractive text | gray 170 `#aaaaaa` | panel, window, selection_bg |
| `chrome.muted` | secondary text | gray 110 `#6e6e6e` | panel, window, selection_bg |
| `chrome.danger` | "broken or bypassed" labels | `rgb(220,120,120)` | panel, window |
| `chrome.destroy` | irreversible-action labels | `rgb(255,120,120)` | panel, window |
| `chrome.warn` | amber warning text | `rgb(220,180,120)` | panel, window |
| `chrome.rec_on` | record / rec-arm lamp | `rgb(255,90,90)` | panel, window |
| `chrome.auto` | automation-active tint | `rgb(120,210,140)` | panel, window |
| `chrome.caption` | dim master-panel captions | `rgb(150,150,158)` | panel |
| `chrome.readout` | bright readout headers | `rgb(178,178,186)` | panel |
| `chrome.sep` | hairline separator | gray 64 `#404040` | — |
| `chrome.sep_soft` | inner rule | gray 48 `#303030` | — |
| `chrome.edge` | canvas frame edge | gray 58 `#3a3a3a` | — |
| `chrome.sb_track` | scrollbar bed | black @ 90 % | — |
| `chrome.sb_thumb` | scrollbar thumb | gray 120 `#787878` | vs track over panel |
| `chrome.sb_thumb_hi` | thumb hover/press | gray 155 `#9b9b9b` | vs track over panel |
| `chrome.knob_fill` | bridge knob face | `rgb(48,52,60)` | — |
| `chrome.knob_fill_hover` | knob face, hovered | `rgb(60,64,74)` | — |
| `chrome.knob_ring` | knob ring stroke | gray 110 `#6e6e6e` | — |
| `chrome.knob_ring_hover` | knob ring, hovered | gray 170 `#aaaaaa` | — |

### `data.*` — MASTER OUT spectrum + meter tones (v390, `kit::Palette`)

The one data surface a theme may retone (see *Not themable* below). **Tones
only** — the equal-width bar geometry, the dB / frequency mapping and the meter
band edges (−12 / −3 dB) stay engine-owned, so a theme can change what the
analyzer *looks like* but never what it *says*. Absent keys keep the built-in
tone byte for byte.

| key | paints | built-in default | floor vs |
| --- | --- | --- | --- |
| `data.spec_bed` | spectrum panel bed | `rgb(24,24,29)` | — (the surface the floors measure against) |
| `data.spec_grid` | decade / dB hairlines | `rgb(58,58,66)` | — (decorative) |
| `data.spec_txt` | axis labels, "no audio" | `rgb(120,120,128)` | spec_bed, panel |
| `data.spec_lo` | level ramp, quietest stop | `rgb(46,130,120)` | spec_bed, panel |
| `data.spec_mid` | level ramp, middle stop | `rgb(70,220,200)` | spec_bed, panel |
| `data.spec_hi` | level ramp, loudest stop | `rgb(240,235,170)` | spec_bed, panel |
| `data.spec_trace` | peak caps, LINE peak line, hold-click cursor | `rgb(220,220,220)` | spec_bed, panel |
| `data.spec_hold` | "keep peaks" hold trace + its readout line | `rgb(255,190,80)` | spec_bed, panel |
| `data.meter_bed` | meter well | `rgb(30,30,34)` | — (surface) |
| `data.meter_track` | the L / R letters over the bars | `rgb(20,20,24)` | — |
| `data.meter_ok` | band below −12 dB | `rgb(60,200,90)` | meter_bed, panel |
| `data.meter_warn` | band −12 … −3 dB | `rgb(224,204,70)` | meter_bed, panel |
| `data.meter_hot` | band above −3 dB | `rgb(232,84,60)` | meter_bed, panel |
| `data.meter_hold` | dB scale ticks + numbers | `rgb(130,130,138)` | meter_bed, panel |
| `data.meter_peak` | peak-hold line | white | meter_bed, panel |

Two STRUCTURAL rules on top of the 3:1 floor (a level scale must read without
hue; the two peak layers must stay distinguishable): the ramp stops must be
**strictly luminance-monotone** (`spec_lo` < `spec_mid` < `spec_hi`, judged on
the final stops incl. inherited built-in ones) and `data.spec_trace` must
differ from `data.spec_hold`. A violation rejects the supplied stop group /
tone with a warning (`data.spec_lo … ramp not strictly luminance-monotone …`)
and the built-in value returns.

### `visuals.*` — egui surfaces, rounding, strokes

| token | kind | range | dark default | what it paints |
| --- | --- | --- | --- | --- |
| `visuals.panel_fill` | color | — | gray 27 `#1b1b1b` | the main panel surface |
| `visuals.window_fill` | color | — | gray 27 `#1b1b1b` | floating windows |
| `visuals.faint_bg` | color | — | near-black `#050505` (alpha 0) | barely-visible fill |
| `visuals.extreme_bg` | color | — | gray 10 `#0a0a0a` | TextEdit background |
| `visuals.selection_bg` | color | — | `#005c80` | text-selection fill |
| `visuals.selection_stroke` | color | — | `#c0deff` | text-selection outline |
| `visuals.widget_inactive_bg` | color | — | gray 60 `#3c3c3c` | button / slider fill |
| `visuals.widget_hover_bg` | color | — | gray 70 `#464646` | same, hovered |
| `visuals.widget_active_bg` | color | — | gray 55 `#373737` | same, pressed |
| `visuals.widget_stroke` | px | 0–2.5 | 0.0 | every widget outline width |
| `visuals.button_frame` | bool | — | true | framed buttons |
| `visuals.striped` | bool | — | false | striped rows |
| `visuals.window_stroke` | color | — | gray 60 `#3c3c3c` | window outline |
| `visuals.separator` | color | — | gray 60 `#3c3c3c` | every `ui.separator()` line (exempt) |
| `visuals.window_corner_radius` | px | 0–12 | 6 | window rounding |
| `visuals.menu_corner_radius` | px | 0–12 | 6 | menu rounding |
| `visuals.widget_corner_radius` | px | 0–12 | 2 | widget rounding |

### `spacing.*` (px) and `text.*`

| token | range | dark default | what it is |
| --- | --- | --- | --- |
| `spacing.item_spacing` | `[x, y]`, 2–4 px | `[8, 3]` | gaps between widgets |
| `spacing.button_padding` | `[x, y]`, 2–3 px | `[4, 1]` | padding inside buttons |
| `spacing.window_margin` | 0–12 px | 6 | window content margin |
| `spacing.menu_margin` | 0–12 px | 6 | menu content margin |
| `spacing.indent` | 0–24 px | 18 | indentation |
| `text.scale` | 0.9–1.05 × | 1.0 | every text style size |
| `text.mono_scale` | 0.9–1.05 × | 1.0 | the monospace style only |
| `animation_time` | 0–0.5 s | 0.2 | egui fade-in time (top level; 0 disables) |

Two built-in defaults sit OUTSIDE their settable range on purpose — the v30
mixer-alignment law bounds what a theme may do to the layout envelope:
`spacing.item_spacing` x = 8 (settable 2–4) and `spacing.button_padding`
y = 1 (floor 2). Setting those tokens changes them inside the range; omitting
them keeps the built-in.

### `layout.*` — behavior flags (v327)

| token | type | default | what it is |
| --- | --- | --- | --- |
| `layout.scale_interactables` | bool | `false` | the FIXED-INTERACTABLES opt-in (v327, card t_ef7c20a4) |

The v327 law: every mixer control keeps a CONSTANT size at a CONSTANT
position — resizing a track (or the mixer dock / column view) grows only the
blank space below/after the controls, never a button, slider or chip.
`false` — the built-in AND the bundled `minimal` theme — is that law.
`true` restores the pre-v327 proportional law: strip rows, mix-page faders
and slider widths scale with their container again. A non-bool value is a
resolve-time WARNING naming the key and the built-in default stands (the
[validate-fall-back contract](#validation-and-fallback) — the token never
lands in the resolved set).

```jsonc
{
  "slooper-theme": 1,
  "name": "Scaled",
  "base": "dark",
  "layout": { "scale_interactables": true }
}
```

### `tint.*` — the whole-track wash (v330)

| token | type | default | what it is |
| --- | --- | --- | --- |
| `tint.track_alpha` | number (0–0.30) | built-in constants | the explicit whole-track color wash (v330, card t_61687f01) |

A track with a color set wears this alpha on EVERY surface of the track —
the arrangement lane rows, the mixer strip body / mix-page column, and the
header plate (which stacks the wash on the strip's wash). ABSENT (the
built-in pair and every pre-v330 theme), the built-in per-(base, surface)
constants rule (built-in dark: lane 0.055 / strip 0.09 / head 0.06;
built-in light: 0.055 / 0.04 / 0.09 — the law-8 caps, measured by the v330
matrix pin). The bundled `minimal` theme supplies a quieter explicit value
(0.05) — the theme FILE carries its look (the v307 law: no theme-id branch
in painter code). Out of range → a resolve-time WARNING and the built-in
constants stand (the [validate-fall-back contract](#validation-and-fallback)
— the token never lands in the resolved set).

```jsonc
{
  "slooper-theme": 1,
  "name": "Tinted",
  "base": "dark",
  "tint": { "track_alpha": 0.05 }
}
```

### The contrast floor (law 8)

Every text/indicator color token is checked ≥ 3:1 against BOTH surfaces it sits
on (`visuals.panel_fill`, `visuals.window_fill`, and — for `chrome.text` /
`chrome.muted` — `visuals.selection_bg`; the `data.*` tones against their own
bed AND `visuals.panel_fill`) at resolve time, against whatever the
theme supplied for the surfaces. A violating tone is REJECTED with the measured
ratio and the built-in value takes over; nothing is silently dimmed. Decorative
hairlines (`chrome.sep`, `chrome.sep_soft`, `chrome.edge`), the knob family,
`chrome.sb_track` and the `data.*` surfaces / hairlines (`spec_bed`,
`spec_grid`, `meter_bed`, `meter_track`) are exempt.

Practical consequences:

- Setting `visuals.panel_fill` re-arms the floor for every chrome tone you
  supplied against the NEW panel. A gray-on-gray combination that was fine on
  the built-in panel can be rejected on yours.
- `ensure_contrast()` is the author-side fix; `contrast()` lets you measure.
- The floor is checked iteratively: fixing one pair may reject another, and the
  messages come one at a time.

## Surface flags (T2) — fold, never delete

`surfaces` hides secondary chrome. Every foldable surface keeps an alternate
path to its function (the contract file names it per key); hiding something
whose function would be unreachable cannot ship. Setting a PROTECTED surface to
`false` is refused with `… is protected` and the surface stays.

| surface | values | folds |
| --- | --- | --- |
| `topbar.tier` | `"auto"` \| `"fold"` \| `"compact"` | forces the top-bar fold tier at any width (controls stay in the **More…** hub) |
| `topbar.version_row` | bool | the `v…` line under the project name (Settings footer keeps it) |
| `topbar.applied_label` | bool | the `applied: N in / M out` I/O suffix (status strip echoes it) |
| `hints.inline` | bool | parenthetical hints such as `(off: 1 sample)` / `(drag the ruler handles)` |
| `mixer.strip_readout` | bool | the strip's `0c/1L` clip/lane counter (arrangement lane rows remain) |
| `fx.preset_label` | bool | the plugin editor's `user preset` caption (apply via combo; Save and Delete remain) |
| `topbar.xruns`, `topbar.status`, `topbar.transport`, `topbar.auto_miss`, `mixer.rows`, `mixer.master` | — | PROTECTED — refuse `false` |

### `suggest.windows` — explicit apply only

A theme never moves your panels. `suggest.windows` lists starting-point
toggles (`show_rack`, `show_mixer`, `show_midi`, `show_binds`, `show_drums`,
`show_master`); when the ACTIVE theme supplied any, Settings ▸ GUI shows an
**apply theme windows** button that runs them through the normal window
toggles and saves your config. Nothing moves until you click.

## Validation and fallback

A theme load is a pure function of the file's bytes: nothing is applied until
the whole file validates. Two severities:

- **Error** — the whole theme is rejected and the built-in look stays active.
- **Warning** — that one token/surface/key is rejected and inherits the
  built-in value; the theme still loads.

Every message has ONE format — `theme "<id>": <file>:<line>:<col>: <message>`
— reported through the **status line** (there is no list in Settings): after
**reload** / `reload themes` (the first rejection, or the first warning when
nothing is rejected), when you pick the theme (`theme "<id>" unavailable —
using built-in — <first error>` for a rejected one, `ui theme: <id> — N
warning(s) — <first warning>` for one that loads with warnings) and after a
hot reload of the active file.

The catalogue, with the real messages (paths shortened) and the fix:

| message | severity | cause → fix |
| --- | --- | --- |
| `expected a value, found \`tru\`` | error | JSONC syntax at that position — the parser names the offending word (`unterminated string`, `expected ':' after key`, `duplicate key "name"`, `nesting deeper than 32 levels`, `unexpected characters after the top-level value`). |
| `missing required key "slooper-theme": 1 (see theme_schema.jsonc)` | error | add `"slooper-theme": 1` |
| `needs slooper-theme ABI 2, this build supports 1` | error | the file targets a newer/older major — this build speaks exactly 1 |
| `base must be "dark" or "light", got a string` | error | `base` is one of those two words |
| `file too large (262145 > 262144)` | error | over the 256 KiB cap |
| `too many object members (max 512)` | error | one object carries more than 512 members — split it up; real themes stay far below (a whole theme is <200 keys) |
| `file is not valid UTF-8` | error | save as UTF-8 |
| `id "BadID" is not valid ([a-z0-9_-], max 32 chars)` | error | rename the file (lowercase, digits, `-`, `_`) |
| `id "dark" is reserved` | error | reserved ids: `builtin`, `dark`, `light`, `default`, `minimal`, `analog` |
| `id "x" is a duplicate — the first file wins` | error | two files map to one id (`a.theme.jsonc` and `a.x.theme.jsonc`) |
| `theme "x" unavailable — using built-in` (status line) | — | the selected id no longer exists or is rejected; the built-in look runs and the id is KEPT in config, so fixing the file recovers on the next reload |
| `unknown key "colour"` / `unknown key "chrome.accnt"` / `unknown surface key "topbar.nope"` / `unknown window key "show_nothing"` | warning | typo or a newer-app key — ignored, nothing painted |
| `chrome.accent expects a color, got a number` | warning | wrong value kind (`expects a [x, y] pair`, `expects a boolean`, `expects a string from the table`) |
| `spacing.item_spacing [40, 3] outside 2–4 px` | warning | out of range — a rejection, never a clamp (`text.scale 2 outside 0.9–1.05 x`, `animation_time 3 outside 0–0.5 s`) |
| `chrome.text ratio 1.06 < 3.00 vs panel_fill` | warning | contrast floor violated — raise the tone or lower the surface, or use `ensure_contrast()` |
| `topbar.xruns is protected` | warning | that surface can never be hidden |
| `topbar.tier expects a string from the table, got a string` | warning | `topbar.tier` was set to something other than `auto`/`fold`/`compact` |
| `unknown variable $fgg` | warning (token) | a `$name` with no matching `vars` entry |
| `unknown function \`glow()\`` | warning (token) | not one of the functions in the table above |
| `mix() takes 3 arguments, got 1` | warning (token) | wrong arity |
| `division by zero`, `clamp(): min is above max`, `x needs a color, got a number` | warning (token) | expression evaluation failed |
| `var cycle a → b → a` | **error** | variables reference each other in a loop |
| `expression budget exceeded: nested deeper than 16` / `… 4096 nodes` / `… 512 vars` | **error** | too much expression work — split into more vars |
| `internal error resolving theme` | error | a resolver bug (also on stderr) — file it |

Rejected themes stay in the **ui theme** list on purpose, so their error stays
visible instead of vanishing; picking one falls back to the built-in with the
message above.

## Hot reload

- **`reload`** (Settings ▸ GUI, beside the ui theme combo) and `Ctrl+K` →
  `reload themes` rescan the folder and echo one status line:
  `themes: 3 found`, `themes: 3 found, 1 warning(s) — <first warning>`, or
  `themes: 2 valid, 1 rejected — <first error>`.
- **The active theme's own file** is stat-checked at most once a second from
  the paint tick: save it in your editor, alt-tab back, and the change is in.
  New files, edited inactive files and the schema are picked up by an explicit
  `reload`, or when a change to the active theme triggers a rescan.
- A theme that breaks WHILE active never bricks the app: the built-in look
  takes over, the status line says `theme "<id>" unavailable — using built-in
  — <error>`, and your `ui_theme` config value is kept.
- Last resort when a theme makes the UI unreadable: start slooper with
  `SLOOPER_NO_THEME=1` (read once at boot) — it forces the built-in look.

## Trust and safety

A theme is DATA. The resolver reads exactly the one file it was handed (size
capped), runs under a panic guard, is bounded by work budgets, and touches
nothing else — no filesystem, network, environment, process, project, audio,
clipboard or MIDI access, because no code executes. There is no `include` /
`extends` (a theme file cannot pull in another path), and symlinks are read
like any file with the cap applied. A theme can make the UI ugly; it cannot
make it unreadable (the floor), hide a protected surface, or persist anything
besides the normal config when YOU pick it. The built-in UI is compiled in: no
file, present or deleted, is ever required to render it.

## Versioning and compatibility

`"slooper-theme": 1` is the ABI major and is required. A build accepts exactly
the majors it implements and says so otherwise.

- **Adding** a token, surface or function: no bump. A v1 loader warns on keys
  it doesn't know and ignores them, so an older theme keeps working on a newer
  app.
- **Changing** a meaning or removing a key: bump, with a shim for the previous
  major for one release.
- The `theme` config field (`dark`/`light`) and the new `ui_theme` field are
  independent: an older slooper ignores `ui_theme`, and downgrading never
  loses your variant choice.

## Porting the built-in look

The built-in dark look IS the default: a file that sets nothing but the ABI key
reproduces it exactly, and deselecting a theme (`ui_theme` = `builtin`)
restores the compiled-in style byte for byte. To port the built-in look onto
another base — say, take the built-in chrome and put it on your own panel
color — copy the values above into your file and change only the tokens you
want, one family at a time (chrome first, then surfaces, then spacing). The
floor will tell you when a chrome tone no longer works on the new panel;
`ensure_contrast()` is the fix. Two worked variants:

Flat, quiet, dark:

```jsonc
{ "slooper-theme": 1, "name": "Flat", "vars": { "bg": "#1b1c20", "fg": "#d6d8de" },
  "chrome": { "text": "$fg", "muted": "=ensure_contrast(mix($fg, $bg, 0.45), $bg, 3.0)" },
  "visuals": { "panel_fill": "$bg", "window_fill": "$bg", "selection_bg": "#2a2c33",
               "button_frame": false,
               "widget_stroke": 0, "window_stroke": "$bg", "separator": "#26282e",
               "widget_corner_radius": 4, "window_corner_radius": 4 },
  "spacing": { "item_spacing": [4, 3] } }
```

High contrast (black panel, bright text and accent):

```jsonc
{ "slooper-theme": 1, "name": "High contrast",
  "visuals": { "panel_fill": "#000000", "window_fill": "#000000",
               "widget_inactive_bg": "#1f1f1f", "selection_bg": "#1a3a6a" },
  "chrome": { "text": "#ffffff", "muted": "#9e9e9e",
              "accent": "#9ec9ff" } }
```

A light-base variant is `"base": "light"` plus the same overrides — note the
floor is checked against the LIGHT surfaces then.

## Custom elements (T4) — `overlay` and `skins`

Themes can draw custom elements ON TOP of the base GUI and re-skin the four
core widgets — still pure data (no code execution, no fs/net/env access; a
theme stays data by design).

### `overlay` — anchored primitives

`overlay.elements[]` lists elements; each element carries:

- `id` (unique string), `layer`: `"surface"` (L1 — clipped to the anchor's
  rect) or `"canvas"` (L2 — above the panels, clipped to the anchor union
  minus visible protected controls and readouts),
  an optional `when` bool-expression gate (v358: a gate is a BOOL binding
  — `$show`, `$hot`, `$track.mute`, `and(…)`/`or(…)`/`not(…)` over them;
  the language has no comparison operators or bool literals, so a number
  or color gate skips the element with a diagnostic), optional `for: "edges"` (one iteration per routing edge —
  the patch-cable pattern) or `for: "tracks"` (v338 — one iteration per
  VM track: `$track` binds the index, anchor track bindings ride it, and
  `$track.<field>` reads the SAME view-model table `$vm.track[i]` does —
  the per-track decoration family: tapes, cheeks, tick scales) or
  `for: "cables"` (v358 — one iteration per routing edge EXCEPT the
  normalled master routes: the patch-cable view; see below), and an
  optional `clip: "mixer.view"` (v358 — clip the element to the mixer's
  viewport instead of the anchor union, so a slack loop that bulges
  outside its two jack rects still draws, and a cable to a scrolled-away
  strip runs to the viewport edge; protected footprints are still
  excluded from canvas paint, and the element drops when no mixer is painted).
- `anchors[]`: `{ "surface": <name>, "track": <int or "=expr"> }` — a
  surface is one of `mixer.column|head|fader|gain|pan|strip`,
  `mixer.strip_jack|column_jack` (v358 — the patch-cable jack plates, one
  per track, recorded for EVERY track incl. scrolled-away ones),
  `master.meter|fader`, `param.row` or `topbar.status` (protected —
  anchoring to it is rejected). An anchor that is hidden, scrolled out or
  absent this frame DROPS the element — never a stale rect. `$a[0]`,
  `$a[1]` bind the resolved anchor points (`.x` / `.y`).
- `primitives[]`: the closed set — `rect`, `circle`, `line`, `arc`, `bezier`, `polyline`, `text`, `image`. Every numeric/color parameter accepts a literal or a
  `"=expr"` binding over the expression language plus the read-only
  view-model `$vm.*` below.

An `image` `src` names a file inside the theme's OWN asset folder
(`themes/<name>/`); names are validated (no traversal, lowercase, PNG,
≤ 2048 px, ≤ 4 MiB DECODED per theme — the cap counts w*h*4 RGBA bytes
per image, never the compressed file length). A decode failure falls back
to a flat fill + a diagnostic — never a crash.

### The view-model `$vm.*` (read-only)

Binding `$vm.*` asks the engine for a once-per-frame snapshot — built ONLY
when some binding actually reads it (a theme without `$vm` bindings pays
nothing; the built-in look pays nothing):

- `$vm.track[i]` — `.color`, `.flags` bits (selected / mute / solo /
  rec-arm / hover — v358: the pointer is over the track's strip/column), `.fader`, `.gain`, `.pan` (0..1 through the SAME helpers the
  dB readouts use), and the recorded surface rects
  (`.column/.head/.fader/.gain/.pan/.strip` each with `.x/.y/.w/.h/.cx/.cy`).
- `$vm.edges[k]` — `.src`, `.dst`, `.kind`: the REAL routing topology
  (sidechain sends, per-effect sidechain picks, track→track routes,
  master-bound routes). `.kind`: 0 master-bound (`dst` = 65535), 1
  sidechain, 2 per-effect sidechain slot, 3 track→track route (v358 split
  the routes off the master kind).
- Inside a `for: "edges"` / `for: "cables"` iteration: `$src`, `$dst`,
  `$kind` plus (v358) the cable family — `$is_sc` / `$is_slot` /
  `$is_route` (kind predicates), `$hot` (either end's track is selected or
  under the pointer — the emphasis state), `$dense` (more than
  `CABLE_DENSE_CAP` = 32 cables) and `$show` (`not($dense) or $hot` — the
  density fallback gate: past the cap only hot cables draw). A cable
  element's `bezier` `width` is a binding like every other parameter
  (`sel($hot, 3.5, 2.0)`; 0 = not drawn — the halo idiom).
- `$vm.master` — `.level`, `.peak`, `.fader`.
- Inside a `for: "tracks"` iteration (v338): `$track` (the index) and
  `$track.<field>` — the same table as `$vm.track[i]`, so a per-track
  element reads its own color/rects without knowing its index in advance.

No handles, paths or names cross into the theme — the snapshot is plain
data, bounded (≤ 512 edges, silently truncated above that).

### `skins` — paint-only widget recipes

`skins.fader|knob|toggle|led` each accept
`{ "chrome": { "fill" | "src" | "stroke" | "stroke_width" | "radius", "fit" },
"indicator": "cap" | "pointer",
"paint": [ …primitives… ], "replace": bool }`.
(`skins.spectrum|meter` take a narrower shape — see *Data-surface skins* below.)
A skin re-paints ONLY: the base widget keeps hit-testing, ranges, hover
text, keyboard/MIDI-learn behavior and cursor. To cover the base widget
use `"replace": true` (below). The old `hide_base_indicator` key (v331) never
had a painter after v392 — it is still ACCEPTED so old themes load, but it is
ignored and logs one deprecation diagnostic.

**`paint` + `replace` (v392).** `paint` is a list of the SAME primitives an
overlay element takes (`rect circle line arc bezier polyline text image`),
evaluated against the seam names below plus `$rect.x/.y/.w/.h`, **at most 12
per skin kind** (`SKIN_PRIM_CAP`; a 13th drops that skin with a stated
warning, the rest of the block lives). They paint after the chrome and
before the indicator. `"replace": true` stops the BASE widget painting at
all: the seam runs the slider/button inside a scoped `Visuals` override
(widget fills + strokes transparent, no trailing fill, no handle growth), so
the skin's own chrome / `paint` / indicator IS the control — not a cover over
it. Sense, hit-test, ranges, hover text, keyboard/MIDI-learn and the status
echo are untouched; a skin without `replace` (or no skin) runs the widget
with no scope at all — byte-identical to before. `replace` needs something
to draw (a chrome, a `paint` list or an indicator), else the skin is
rejected. Bound sites: the fader slider sites (strip/column/master), the
strip + column mute/solo buttons, the REC lamp, and (v396, S5) the FX param
rows — the knob skin's `$rect.*` is the square knob zone at the left end of the
row's slider rect, and `replace` strips only the slider's rail/handle (the value
box + label stay). The bundled `analog` theme has used `replace` + `paint`
on `fader`, `toggle` and `led` since v398 (its `ticks` overlay is gone — the
printed scale lives in the fader skin). Orientation recipe: the language has no
comparison operator, so ONE `paint` list serves a vertical and a horizontal
slider by blending on `clamp($rect.h - $rect.w, 0.0, 1.0)`; a slider's handle
centre rides `n * L + (0.3 - 0.6 * n) * T` from its low end (`T` =
`min($rect.w, $rect.h)`, `L` = `max(...)`) — a mark placed at `$unity` with the
same formula sits under the cap at unity.

Seam homes (v338 completes the design § 11.4 list): **fader** = the
mix-page vol/gain/pan faders + the dock-strip vol/gain/pan sliders + the
master fader; **knob** = every slider param row through the shared `fxgui::param_row` (stock FX editor, hosted PARAMETERS window, script `tr_slider`); **toggle** = the strip +
column mute/solo buttons; **led** = the strip + column REC/STOP lamp. A
toggle/led seam answers ONLY its own control's state (`$mute` on the mute
switch, `$solo` on the solo switch, `$rec` on the REC lamp — the others
read false, so a plate never shows another control's state); `$norm`
rides the slider's own value, `$color` the track's painted color. State-
driven chrome colors bind through `sel` (the bundled `analog` theme is
the worked example).

**Data-surface skins (v397): `skins.spectrum` and `skins.meter`.** The two
MASTER OUT painters take a skin that carries ONLY `"paint": [ …primitives… ]`
(≤ 12, the same grammar and `$rect.*` names; evaluated ONCE per frame over the
panel / meter-face rect AFTER the base painter, so a housing bezel or graticule
rides on top of the bars) and two engine toggles: `"mask": "ladder"` (on
`spectrum` and `meter`) lays 1 px bed-coloured scan rows every 3 px
(`SPEC_BAR_PITCH_PX`) **inside each lit bar's own x-extent** so the bars read as
stacked LED segments, and `"trace": "phosphor"` (on `spectrum` only) adds ONE
wide dim stroke (4 px, 25 % alpha) under the LINE-mode curve — POINTS mode never
gets a stroke. Both toggles default off. A `chrome`, `indicator`
or `replace` on these two kinds is rejected with a stated
warning (a chrome would cover the bars; there is no base widget to replace), and
a bad `mask` / `trace` value drops that skin, the rest of the block lives. Paint
only: bar rects, the dB / frequency mapping, the −12 / −3 dB band edges, hit
tests, hover text and the status echo are the engine's and unchanged
(`v397_spectrum_ladder_mask_never_alters_bar_rects`); a theme without the skins
paints the pre-S7 pixels byte-for-byte.

Skin seam names (v390): `$norm $mute $solo $rec $selected $color` plus
`$hover` (the base widget reports hovered), `$active` (pressed / dragging),
`$kind` (0 volume · 1 gain · 2 pan · 3 master fader · 4 anything else),
`$unity` (0..1 slider-travel fraction of the 0 dB notch for vol / gain /
master and of the centre notch for pan; 0 for kind 4) and the skin's own
widget rect `$rect.x $rect.y $rect.w $rect.h` (screen points). All are
read-only: the base widget keeps hit-testing, hover text, cursor and
value echo, so a `sel($hover, …)` chrome fill gives a skinned control its
hover / pressed feedback back without changing what the control does.

### Budgets and the failure model (design § 11.5)

Caps: 256 elements, 64 primitives per element, 1024 primitives total,
512 edges, 256 binding nodes, 2048 px images, 4 MiB of DECODED image data
per theme (w*h*4 RGBA bytes per image, v1019 — not compressed file bytes).
A budget violation rejects the whole `overlay` block (tokens and skins
survive); an element-level problem (malformed binding, unknown anchor,
sub-floor text color) drops ONLY that element. Every load-time diagnosis carries
line:col and rides the STATUS echo — never a Settings list. The overlay
pass is paint-tier: it never requests a repaint (v251/v269 law).

## Not themable (v1)

- **Data palettes** — clip/note/lane colors, the arrangement grid and lane bed,
  the clip LED and the script-canvas fill. They encode meaning, not decoration,
  and stay fixed exactly like the built-in light theme. Settings ▸ GUI says the
  same: "the canvas and piano roll keep their fixed studio palette".
  **Amended 2026-12-13 (user request, verbatim: "some things don't even change
  at all (like the master out spectrum analyzer)" — design card `t_45ba6e0c`,
  [themes/analog-overhaul.md](themes/analog-overhaul.md) § 3.3):** the MASTER OUT
  **meter bars and spectrum analyzer** are no longer in this list. A theme may
  restyle their *tones* and housing — the equal-width bar geometry
  (`SPEC_BAR_PITCH_PX`, law 2), the dB/frequency mapping and the 3:1 readability
  floor stay engine-owned, and a level scale must stay readable without hue
  (ramp stops strictly luminance-monotone). **v390 (slice S6) ships the TONE
  seam: the `data.*` tokens** ([above](#data--master-out-spectrum--meter-tones-v390-kitpalette));
  **v397 (slice S7) ships the HOUSING seams: `skins.spectrum` / `skins.meter`**
  ([below](#skins--paint-only-widget-recipes)). A theme without a `data` block or meter/spectrum skins paints the meter and spectrum
  exactly as before. Everything else in this bullet stays fixed.
- **Fonts** — only `text.scale` / `text.mono_scale` (0.9–1.05 ×).
- **Layout** — panel arrangement, dock order and window templates are user
  data a theme must never own; `suggest.windows` covers "start with fewer
  panels" through the normal toggles. The ONE themable layout behavior is
  `layout.scale_interactables` (v327): whether mixer controls scale with
  their container or stay fixed while the blank space flexes.
- **Code / custom widgets** — none. Themes are data by design; a scripted-hook
  tier would be a new ABI major with its own design. v331 (T4) added the
  DECLARATIVE custom-element layer — `overlay` primitives + `skins` recipes
  (above) — still pure data: no code execution, and the skin tier is
  paint-only (the base widget keeps every behavior).

## Troubleshooting

| symptom | cause → fix |
| --- | --- |
| `reload themes` says `themes: 0 found` | wrong folder — check the table above; `SLOOPER_THEMES_DIR` / `SLOOPER_DATA_DIR` overrides win over `$XDG_DATA_HOME` |
| my id is not in the combo | the file must be `<id>.theme.jsonc` with a valid id, and you must press **reload** (new files never appear on their own) |
| combo shows my id but nothing changes | the file is rejected: read the status line — `unavailable — using built-in — <file>:<line>:<col>: …` — or press **reload** to echo the first error again |
| a color changed but my text tone didn't | the floor rejected it (`ratio X.XX < 3.00 vs …`); the built-in tone stays. `ensure_contrast()` or a lighter surface |
| `topbar.version_row: false` does nothing | the surface key lives in `surfaces`, not at the top level: `"surfaces": { "topbar.version_row": false }` |
| windows didn't move | by design — press **apply theme windows** in Settings ▸ GUI |
| the UI is unreadable and the app won't start clean | `SLOOPER_NO_THEME=1` at boot, then fix the file |
| edits to the seeded `minimal.theme.jsonc` do nothing | a BUNDLED theme (`minimal`, `analog`) loads from the copy embedded in the binary (the disk copies are reference only) — copy one to your own id and edit that |

## Where things live

| file | role |
| --- | --- |
| `theme_schema.jsonc` (in your themes folder) | the contract: every token/surface with default, range, floor pair and an `// example:` line — rewritten by the app when stale |
| `hello.theme.jsonc` | the worked example seeded into a fresh folder |
| `minimal.theme.jsonc` | reference copy of the bundled example theme ([ledger](themes/minimal.md)) |
| `analog.theme.jsonc` | reference copy of the bundled hardware-console theme ([ledger](themes/analog.md)) |
| [themes/minimal.theme.jsonc](../themes/minimal.theme.jsonc) | the bundled `minimal` theme, compiled into the binary |
| [themes/analog.theme.jsonc](../themes/analog.theme.jsonc) | the bundled `analog` theme, compiled into the binary |
| [THEMING-DESIGN.md](THEMING-DESIGN.md) | the design spine (decisions, tier table, failure model) |