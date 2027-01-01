# The `minimal` theme — declutter ledger

`minimal` is the bundled example theme (v307, THEME-4). It is a plain theme
file — [`themes/minimal.theme.jsonc`](../../themes/minimal.theme.jsonc) —
written only with the public hooks in
[`themes/theme_schema.jsonc`](../../themes/theme_schema.jsonc); the app has
no `minimal`-specific code (a pin proves it). Select it in **Settings ▸ GUI ▸
ui theme**, with Ctrl+K `ui theme: minimal`, or over MCP
(`settings.set ui_theme minimal`). Choosing **built-in** restores the baked-in
look exactly (pinned: `v307_minimal_deselect_restores_builtin_look`).

Nothing is removed from the app. The theme changes **tone, density and the
default visibility** of secondary chrome; every folded element keeps a path
that still reaches its function. The pins `v307_ledger_matches_theme_surfaces`
and `v307_ledger_paths_reachable` walk the tables below against the real UI.

## Surface ledger

Every surface the theme folds (`surfaces` block). Each row: the hook, what it
hides, and the alternate path that still reaches it.

| surface | hidden / folded element | alternate path (still reaches it) |
|---|---|---|
| `topbar.tier` | the top bar's inline grid / REC cluster (folded at any width; narrow windows still use the compact tier) | the **More…** hub carries the same controls through the same render functions |
| `topbar.version_row` | the small `v…` line under the project name | Settings footer row `version: v… · build …` |
| `topbar.applied_label` | the `applied: N in / M out` I/O suffix | **Apply Selection** in Settings ▸ AUDIO PORTS reports the counts in the status line |
| `hints.inline` | the parenthetical hints `(off: 1 sample)` and `(drag the ruler handles)` | the snap toggle and the loop handles themselves; the status strip echoes the state |
| `mixer.strip_readout` | the strip's `0c/1L` clip / lane counter | the strip's `+` / `−` lane buttons (the status line names the lane count); the arrangement's own lane rows |
| `fx.preset_label` | the plugin editor's `user preset` caption | the combo's own text; selecting a preset applies it, and Save / Delete remain |

Window suggestions (`suggest.windows`: `show_midi`, `show_binds`,
`show_drums` → off) are a *starting point only*: they run through the normal
toggles when you press **Settings ▸ apply theme windows** and never move a
panel by themselves. Every window stays one click away in **Windows**.

## Restyled (paint-only, nothing hidden)

| area | change | token |
|---|---|---|
| palette | one accent (`#8fb8ff`); state tones desaturated into the same calm family | `chrome.*` |
| separators / borders | quieter hairlines; no widget outlines | `chrome.sep`, `chrome.sep_soft`, `chrome.edge`, `visuals.separator`, `visuals.window_stroke`, `visuals.widget_stroke` |
| buttons | a faint resting fill, no outline (neighbours never fuse into one phrase); hover / press step the tone up | `visuals.button_frame`, `visuals.widget_*_bg` |
| surfaces | calm neutrals, softer corners | `visuals.panel_fill`, `visuals.window_fill`, `visuals.*_corner_radius` |
| rhythm | one 4-px scale: gaps 4 / 8 / 16 | `spacing.*` |
| type | one notch larger, quieter hierarchy | `text.scale` |
| motion | shorter fades | `animation_time` |

Contrast (law 8): text and state tones clear 3:1 against the panel *and* window
surfaces; the measured ratios are in the theme file's header and re-computed
by `v307_minimal_tones_clear_the_floor`.

## Fixed interactables (v327 law)

`minimal` follows the v327 FIXED-INTERACTABLES law by DEFAULT: it does not
set `layout.scale_interactables`, and `false` is the built-in behavior —
every mixer control keeps a constant size (only the gaps tighten in very short strips) (top-
anchored in its strip/column) while a track, the mixer dock or the mix
page resizes; only the blank space below/after the controls flexes. A
theme that wants the pre-v327 proportional scaling (controls grow and
shift with their container) opts back in with one token
([reference](../THEMING.md#layout--behavior-flags-v327)):

```jsonc
{
  "slooper-theme": 1,
  "name": "My scaled theme",
  "base": "dark",
  "layout": { "scale_interactables": true }
}
```

## Census

Measured by a headless widget census on one project state at 1440×853
(snap off, loop on, 4 tracks, stock `chorus` editor open; **controls** =
painted non-empty text galleys, **separators** = painted line segments), the
built-in UI vs `minimal`. `v307_minimal_census_reduction_every_surface`
re-measures it and fails if a surface does not shrink (and, on Linux, if these
numbers drift).

| surface | built-in (controls / separators) | minimal (controls / separators) |
|---|---|---|
| arrangement + topbar | 25 / 7 | 14 / 5 |
| mixer | 89 / 18 | 87 / 18 |
| plugin editor | 28 / 3 | 24 / 3 |
| piano roll (config rows) | 30 / 155 | 29 / 155 |

_v3540 (card t_9cadd673): tracks nobody resized are 110 px tall instead of
96, so the two bottom rows of the last strip in view now sit below the docked
mixer's fold (98/18 → 89/18 built-in, 95/18 → 87/18 in Minimal). No control
was removed; scrolling the tracks shows those rows._

_v3450 (card t_75971089): with the larger type, the scrollable grid row's
`auto-quantize new recordings` label now falls outside the measurement band
in Minimal (15/5 → 14/5), and outside the built-in viewport behind the roll
(31/155 → 30/155). Tighter gaps between effect controls and readouts bring
two more texts into view in Minimal (22/3 → 24/3). Window sizes are unchanged._

_v1800 (card t_2ed0aec5): the piano roll's icon row adds the Select, Erase and Pitch curve buttons (vector strokes only); piano-roll built-in 31/127→31/155, minimal 29/127→29/155._

_v1780 (card t_3169d4de): the piano roll's icon row adds the Undo, Redo, Select all and Deselect notes buttons (vector strokes only); piano-roll built-in 31/95→31/127, minimal 29/95→29/127._

_v1770 (card t_f2beaedf): the piano roll's icon row adds the Paste, Duplicate and Delete notes buttons (vector strokes only); piano-roll built-in 31/80→31/95, minimal 29/80→29/95._

_v1750 (card t_09a24be8): the piano roll's icon row adds the Cut notes button (two scissor strokes); piano-roll built-in 31/78→31/80, minimal 29/78→29/80._

_v1720 (card t_0b81ebd1): the top bar's record-group button is gone; arrangement + topbar built-in 26/7→25/7, minimal unchanged (it folds the record cluster into More…)._

_v1350 (card t_2b339fde): the ruler behind the roll now paints section 1's time marker (one tag, one line); piano-roll built-in 30/77→31/78, minimal 28/77→29/78._

_v1256 (card t_5f574bb6): the roll's quantize text button became the Quantize notes icon (one text control fewer, its vector strokes added); piano-roll built-in 31/69→30/77, minimal 29/69→28/77._

_v1254 (card t_45346c2d): the piano roll's icon row adds the Paint notes button and its vector pencil strokes; piano-roll built-in 31/58→32/62, minimal 30/56→30/62._

_v1260 (card t_ce7e3db6): the `vel curve` text toggle becomes a vector icon on the icon row (one text control fewer, seven strokes more); piano-roll built-in 32/62→31/69, minimal 30/62→29/69._

_v1235: removing the Tools button changes the fixed-band paint census: the Minimal tied mixer shows 95 rather than 89 text controls, and the built-in piano-roll sample counts 31 rather than 32, including the underlying arranger paint. The Minimal census still shrinks on every surface._

_v1101: the configurable arranger action strip can wrap onto a second row. The census keeps the same measurement bands, so it also reflects the resulting shift of the grid and tied mixer, including background paint behind the roll._

_v1034 (card t_11da752f, 2026-12-16): plugin editor 24/4 → 25/3 (built-in) and 19/4 → 19/3 (minimal) — the effect window's second header separator retired (one fewer separator; the description caption now sits in the census's control band).

_v1046 (card t_e3f1c6f5, UI sweep native-fx-scroll): plugin editor 25/3 → 28/3 (built-in) and 19/3 → 24/3 (minimal) — the effect window now opens tall enough (and wide enough) for the whole body inside its shared scroll area, so rows the old default height scrolled out of view paint at once; no control was added (measured on the same project state)._

_v1025 (card t_29d2b1d7, 2026-12-16): piano-roll minimal 30→31 — the go-to-start/end
pair left the grid toolbar for the top bar, freeing ~56 px of that row; under
`minimal` the row tail now fits, so the auto-quantize checkbox label paints where
the built-in row (wider: the snap-offset readout still present) keeps it clipped
out. Built-in column unchanged; the reduction holds (81 < 84)._

## Writing your own

Copy `minimal.theme.jsonc` from your themes folder (the app keeps a reference
copy next to `theme_schema.jsonc`), rename it `<your-id>.theme.jsonc`, change a
few lines, then **Settings ▸ GUI ▸ reload** (next to **ui theme**). Edits to the reference
copy itself change nothing — `minimal` always loads from the copy embedded in
the binary.
