# Custom-theme framework — design (THEME-1)

Status: **DESIGN** — no product code in this doc's PR. **THEME-2 engine landed** (v302, card `t_f90cff4d`): `src/theme/`, `themes/theme_schema.jsonc`, `Config.ui_theme`, MCP `ui_theme`, the `ui_root` apply seam and a minimal Settings picker; painter migration (THEME-3), the minimal theme (THEME-4) and the guide (THEME-5) remain. Filed by feature-creator
2026-12-09 from card `t_0b753966`, quoting the user verbatim:

> *"Add support and documentation for custom theming. Essentially, the user
> should be able to insert a scripted frontend theme, which should have some
> kind of relatively easy, but extremely flexible, backend framework which is
> well documented. Keep the current UI baked in, and create another one as an
> example for the UI changing capabilities; the new one should be a much
> simpler, cleaner UI; remove as much "clutter" as possible without impacting
> configurability/functionality too much."*

This doc settles the eight reading-check questions and gates the four
follow-up cards (§ 8): **THEME-2 engine** (`t_f90cff4d`, feature-creator),
**THEME-3 wire** (`t_fdd2a34f`, ui-designer), **THEME-4 minimal example**
(`t_2e04a33a`, ui-designer), **THEME-5 docs** (`t_f71d844f`,
product-services). Terms: **theme** = one user-visible look, a single
`*.theme.jsonc` file; **built-in** = the compiled-in UI (`dark` / `light`
variants), never a file; **token** = one named, overridable value;
**surface** = one named, optional piece of chrome; **resolved theme** = the
validated, evaluated result the app applies. Every decision is stated as a law
("MUST / never / exactly") so the downstream cards implement rather than
re-decide. Anchors below were re-verified against `origin/staging @ e177806`
(2026-12-09); line numbers are hints, the function / needle names are the
anchor (§ 10 lists them).

## 1. Today (grounding)

- ONE theme bit exists: `Config.theme: String`, `"dark"` default
  (`src/config.rs:1040`, default fn `:1213`). The app mirrors it as
  `App.light_theme: bool` (`src/ui.rs:3386` boot, `:8346` snapshot, `:8751`
  live-apply from MCP) and applies it in exactly one place: `ui_root`'s
  `theme_was_light != Some(light_theme)` block (`src/ui.rs:24816`), which calls
  `ctx.set_visuals(Visuals::light() | Visuals::dark())` once per change.
  NOTHING else in egui's `Style` (spacing, text sizes, rounding, strokes) is
  ever customized globally — the whole app runs on egui defaults plus
  per-site `ui.spacing_mut()` overrides.
- Three UI entry points flip it: Settings ▸ GUI combo (`settings_panel`,
  `selected_text(if app.light_theme …)` `src/ui.rs:40132`), the Ctrl+K palette
  `Act::Theme` (`palette_pass` `:29119`, command `:29177`, handler `:29298`),
  and MCP `settings.set theme` (`src/mcp_settings/mod.rs:139` live-tier list,
  `:207` `meta(...)` choices `["dark","light"]`; `domain_check` `:242` rejects
  anything else — pinned by `v108_settings_set_rejects_domain` with `"neon"`).
- Chrome colors live in `src/kit.rs` as `pub(crate) const` tokens (`ACCENT`,
  `TEXT`, `MUTED`, `DANGER`, `DESTROY`, `WARN`, `REC_ON`, `SEP`, `SEP_SOFT`,
  `EDGE`, `SB_*`, `CAPTION`, `READOUT`, `AUTO`, `MODE_*`, `METER_*`, `SPEC_*`),
  ~150 painter sites (grep `kit::<TOKEN>`: ACCENT 37, MUTED 22, DANGER 21,
  DESTROY 11, WARN 7, REC_ON 6 …). `Kit::of(&Visuals)` (`src/kit.rs:128`) is
  the only theme-resolved kit entry (7 non-test call sites: 5 in `ui.rs`
  `ACCENT` readers, 2 in `fxgui.rs` bridge widgets); its dark branch returns the historical constants
  byte-for-byte. `KIT_BG` is deliberately DARK IN BOTH themes (kit.rs module
  doc) — script canvases are dark-authored.
- Data palettes (clip / note / grid / automation / velocity, 76 `COL_*`
  consts in `ui.rs`, ~120 frozen `COLOR_BASE` rows) are "meaning, not theme"
  (kit.rs module doc) and already stay fixed under the light theme (Settings
  help text under the theme combo says so).
- Precedent for user-extensible content: effects and synths are Rust files the
  user's `rustc` compiles to cdylibs (`src/scriptbuild.rs`, `fx::Registry::
  rescan` `src/fx.rs:1515`, `synth::Registry::rescan` `src/synth.rs:904`,
  contract files `effects/effect_api.rs` / `synths/synth_api.rs` seeded and
  content-compared into the data dir by `seed_api` `src/fx.rs:754`; stock set =
  `fx::EXAMPLES` `src/fx.rs:114`). EDO font packs (`tune::scan_packs`,
  `rescan_edo_packs` `src/ui.rs:24266`) are the precedent for DATA-file
  extensions: scanned folder, per-file validation, `scan.errors` echoed to the
  status bar, results published through `crate::tune::set_packs` (a process
  global the live-tier MCP setting reads).
- Repo reality: `serde_json = "1"` is a runtime dependency (Cargo.toml:37);
  `toml` is in the lock ONLY as `winresource`'s build-dependency
  (`cargo tree -i toml`); no interpreter crate (`rhai`/`mlua`/`wasmi`) is in
  `Cargo.lock`. egui/eframe = 0.36.2. `panic = "unwind"` (Cargo.toml:135), so
  `catch_unwind` is real on every profile.

## 2. Decisions

### D1 — What "scripted" means: a declarative theme SCRIPT, no code execution

**Decision: hybrid (b)+(d) with the code half deferred.** A theme is ONE
JSONC file (`<id>.theme.jsonc`: JSON + `//` and `/* */` comments + trailing
commas) holding: `vars` (named values), **expressions** (`"=mix($fg, $bg,
0.4)"` — a small, total, pure language: arithmetic, `mix/lighten/darken/alpha/
rgb/rgba/min/max/clamp/contrast/ensure_contrast`), `chrome` + `visuals` +
`spacing` token blocks (T1), `surfaces` visibility/density rules (T2), a
`suggest.windows` map, and `base` (`"dark"|"light"`) naming the built-in
variant it patches. Evaluated ONCE at load into a resolved theme; no per-frame
code, no runtime view-model, no loops, no recursion beyond a var DAG.
Authoring loop: copy `minimal.theme.jsonc`, change five lines, save — the UI
re-resolves in <1 s with line:col errors (§ 4, D5).

**How it satisfies BOTH asks.** *Relatively easy:* no toolchain, no
compile step, copy-edit-save, every token has a built-in default so a theme
may be 3 lines; the contract file explains every key in place. *Extremely
flexible:* every kit chrome token, every themable egui `Visuals`/`Style`
field, and a documented surface catalogue are addressable; variables and
expressions let one author derive a whole palette from two colors and
auto-satisfy the contrast floor (`ensure_contrast`); themes patch a chosen
built-in variant so nothing has to be re-stated. **Honest limit:** it is not
Turing-complete — it can restyle and de-clutter everything in the catalogue
but cannot add a widget or compute from live state. That limit is the price of
"never bricks the app" (D5/D6) and is reversible: T4 (§ 3) reserves a
compiled hook behind ABI major 2 without breaking major-1 files. The user may
overrule this by asking for T4 sooner (see the NO-OPERATOR-GATE note, § 9).

**Rejected:**
- (a) **rustc-cdylib themes** (same as effects/synths). Pro: one authoring
  model, ABI + dlopen policy exist. Con: needs a Rust toolchain (INSTALL.md:121
  lists it as OPTIONAL at runtime — a theme would make it mandatory for a
  *look*); a rustc round-trip per edit (scriptbuild's measured batch of 32 scripts = 2.55 s serial, 0.41 s on 16 cores — a cold single-theme save still waits on rustc); a
  native-code theme runs on the GUI thread, so a segfault/UB takes the whole
  app down with no `catch_unwind` possible across `extern "C"` (the exact class
  `ffiguard` exists to survive for plugins) and a theme cannot be contrast-
  validated; per-frame FFI paint callbacks would be a new perf surface (v251/
  v269 paint-tier laws). Kept only as the T4 route.
- (c) **embedded interpreter** (`rhai`, `mlua`, `wasmi`). Not in the lock;
  would add a new crates.io dependency (+ its transitive tree) to BOTH OS
  builds (`mlua` needs a C toolchain on the gnullvm cross target — worse),
  binary-size growth against the 13 MB release budget, and an in-process
  sandbox whose op/stack limits must be maintained forever. Nothing in T1/T2
  needs it. If T4 ever wants scripting, that is a NEW operator-confirmed card.
- (b) alone (**pure declarative, no expressions**): easy but not "extremely
  flexible" — a 20-token palette would be 20 hand-copied hexes with no way to
  keep contrast; expressions are the cheap 10 % that buys the flexibility.
- **TOML / YAML** instead of JSONC: a runtime `toml` dependency (not present),
  and JSON is already the app's one structured format (config, projects, MCP).
  JSONC adds only comments + trailing commas, implemented std-only (spike,
  § 7).

### D2 — How far "UI changing" reaches (tier table)

| Tier | What | Ships in v1? | Notes |
| --- | --- | --- | --- |
| **T1** tokens | kit chrome colors; egui `Visuals` colors / rounding / strokes / shadows / `button_frame` / `striped`; `Style` spacing; text-size scale | **YES** | tables in § 3.1 |
| **T2** visibility + density | named surface flags; top-bar fold tier; `suggest.windows` (explicit apply) | **YES** | catalogue § 3.2; hiding = FOLDING (reachable elsewhere), protected set never hideable |
| **T3** layout | panel arrangement / default dock / window templates | **DEFERRED** | window + dock state is persisted USER data (`win_layouts`, `dyn_docks`, restart-tier in MCP); a theme owning it would clobber user work and brush law 1 (structure). `suggest.windows` covers the "start with fewer panels" ask through the normal setters |
| **T4** custom-painted widgets / hook script | per-frame code, new widgets | **DEFERRED** | reserved: ABI major 2 = optional `hook` (rustc-cdylib, D1-(a)); needs its own design + operator confirm |

Also deferred inside T1 ("T1b"): **data palettes** (`COL_*` clip/note/grid/
automation/velocity, meters, spectrum, clip LED, `KIT_BG`) and **custom fonts**
(file-based; would reuse the v172 `skrifa::FontRef::from_index` validation —
`Cargo.toml:35`, `tune::scan_packs`). Reason: they encode meaning, are
tripwired in ~120 frozen rows, and migrating them is a separate mechanical
sweep. V1 therefore says plainly (in-app + docs) that clip/note/grid/meter
colors stay fixed, exactly like today's light theme.

### D3 — Doctrine compatibility (laws 1, 7, 8, 9)

- **Law 7 (kit is the single source) — overlay, never fork.** The kit consts
  STAY the defaults. `kit.rs` gains a `Palette` struct (one field per themable
  chrome token) with `Palette::BUILTIN` built FROM the existing consts (no new
  literal anywhere), and a frame-top installed "active palette" (storage choice
  — egui `Context` data vs. a GUI-thread cell — belongs to the engine card;
  RULE: painters read it, nothing else mutates it, and with no theme the
  returned palette IS `BUILTIN`). `Kit::of`'s dark branch stays byte-for-byte;
  its light branch and the new palette share one derivation. THEME-3 migrates
  each themable `kit::TOKEN` painter site to the palette read (mechanical; ~150
  sites). A theme value never becomes a second constant anywhere.
- **Law 9 (frozen palette/geometry) — extend, never silence.** `COLOR_BASE`
  and `GEOM_BASE` (`src/ui/design_audit.rs:270`, `:433`) are NOT edited: no
  existing row changes, nothing is deleted, the 120/100-row anti-vacuity
  asserts stay. New code lives in `src/theme/**` and uses computed colors only
  (`Color32::from_rgba_unmultiplied(r, g, b, a)` with runtime args = a
  conversion, not a literal — the audit's own rule) so COLOR_BASE gains ZERO
  rows. Numeric consts the theme module needs (`MAX_BYTES`, `MAX_NODES`, …)
  trip `v176_geometry_const_tripwire`; each gets ONE new `GEOM_BASE` row with
  a justification comment in the claphost style (`// non-UI file theme/…:
  loader budget const`), added in the engine commit with a card comment. That
  is the whole baseline delta (exact list § 6).
- **Byte-identical default — proven self-referentially, never against a
  cross-OS golden.** Shape-fingerprint spike (§ 7): the same frame hashed in
  one process is stable across fresh contexts; a theme apply → restore
  returns `Style` to a bit-equal snapshot and the shapes match from the SECOND
  frame (egui re-lays-out once after a style change). Pins therefore compare
  *in-process*: never-themed vs. themed-then-deselected vs. `BUILTIN`, never a
  recorded hash (Windows text layout would make a golden a flake).
- **Law 8 (3:1 floor) — enforced at resolve time.** Text/indicator tokens are
  checked against the surfaces they sit on (pair table § 3.1) with the SAME
  WCAG formula as `v280_contrast` (`src/ui.rs:94002`; the engine hoists it to
  a non-test `kit::contrast_ratio` and retargets that pin in the same commit —
  mirror rule). A violating token is REJECTED with `ratio X.XX < 3.00 vs
  panel_fill (line:col)`; `ensure_contrast(fg, bg, 3.0)` is the author's
  one-call fix. Decorative hairlines (`sep`, `sep_soft`, `edge`) are exempt —
  the built-ins already are (`SEP` gray64 on gray27 = 1.66:1 measured; only the
  draggable `COL_SEP_BAR` grab affordance is floored by v275) — and are
  documented as such.
- **Law 1 (paint-only) — scoped.** T1 is paint. T2 FOLDS (moves a control to
  the More… hub or leaves it reachable via palette/Settings) or hides purely
  informational labels; it never deletes a function and never changes a hit
  geometry const. Density is bounded by clamps (§ 3.1) that a layout-extremes
  pin proves against the existing fixed-rect pins (mixer strip alignment
  v30/v32/v218, top-bar tiers v182) — spike lesson: `mixer_strip` lowers
  `interact_size.y` per strip and `top_bar` is `exact_size(TOPBAR_H=44)`, so
  an unclamped spacing/text scale silently overflows them.
- **Laws 2–6, 10:** untouched surfaces; every user-visible change in the
  series ships its `vNN_` pin in the SAME commit (law 10); the v25 theme pin
  and the v108 MCP pins are RE-TARGETED, never deleted (§ 6).

### D4 — Back-compat

**Decision: two orthogonal config fields.** `theme: String` (`"dark"|"light"`)
keeps meaning "built-in variant" and is untouched on disk, in `Config`, in MCP
(`choices` stay `["dark","light"]`), in the palette and in
`light_theme`. A NEW `ui_theme: String` (serde-default `""` = built-in, no
overlay) names the active theme id. Old configs have no `ui_theme` →
resolves to `""` → the exact pre-theme path, byte-identical. While a theme with
fixed `base` is active, the EFFECTIVE variant is the theme's `base` (the
Settings combo shows it disabled with the hover "set by theme '<id>'"); the
user's `theme` value is never overwritten, so deselecting the theme restores it.
The palette command `switch to dark/light theme` while a theme is active reads
`use built-in light theme` and sets `ui_theme = ""` + flips `theme` (one
action, one echo). The built-in UI is compiled in: no file, deletable or not,
is ever required to render it.

**Rejected:** overloading `theme` with theme ids (`theme = "minimal"`): breaks
every pin/enum on `"dark"|"light"` (`light_theme = cfg.theme == "light"`
`:8751`, the MCP domain pin), and a downgrade would read an unknown value as
dark silently. Two fields keep downgrade trivially safe (older builds ignore
`ui_theme`).

### D5 — Failure model

A theme load is a pure function `(bytes) → Result<Resolved, Vec<Diag>>` that
never touches app state; the app swaps the resolved theme in only on `Ok`.
Policy: **fatal** problems reject the whole theme, **token-level** problems
reject only that token (it inherits the base variant's value) and the theme
loads with warnings. Everything falls back to the built-in base. Table § 3.3.

- **Load-time budget:** ≤ 256 KiB per file, ≤ 512 vars, ≤ 4096 expression
  nodes, expression depth ≤ 16, ≤ 64 theme files scanned. Budgets are WORK
  limits (deterministic), not wall clocks (flaky on CI). Measured (spike, § 7):
  147 KiB / 4000 expressions blank+parse = 1.5 ms release — the scan runs
  synchronously on the UI thread at boot and on reload; no worker thread, no
  new lock.
- **Panic safety:** the resolver runs under `std::panic::catch_unwind(
  AssertUnwindSafe(..))` (`panic = "unwind"` guaranteed; precedent
  `claphost.rs:744`). `ffiguard` covers C++ exceptions through the plugin FFI
  and does NOT apply to pure-Rust code — cited so nobody reaches for it. The
  APPLY step clamps every float (finite, per-token range) so egui never sees a
  NaN/negative size.
- **Hot-reload:** (1) explicit `reload themes` — a Settings button and a Ctrl+K
  command — rescans the folder, re-resolves the active theme, and echoes ONE
  status line (v72/v76 echo contract: `themes: 3 valid, 1 rejected — <first
  error>`); (2) the ACTIVE file's `(mtime, len)` is stat-checked at most once
  per second from the existing paint tick — NO new repaint wake (v251 wake
  law): an idle/unfocused UI picks the change up on its next frame, which is
  the "save in editor, alt-tab back, it updated" flow.
- **Never bricks:** a rejected/missing active theme at boot or reload falls
  back to the built-in base, KEEPS the `ui_theme` id in config (so a fixed
  file recovers on the next reload), and says so in the status echo. Floors
  guarantee readable text, so Ctrl+K stays usable under any accepted theme.
  Last resort for a user who cannot see: `SLOOPER_NO_THEME=1` (env, read at
  boot only) forces the built-in — the same env-override idiom as
  `SLOOPER_FORCE_X11`.

### D6 — Safety / trust

A theme is DATA. The resolver is pure Rust over bytes: it reads exactly the
one file it was handed (size-capped via `take(MAX+1)`), and exposes NOTHING of
the app — no filesystem, network, environment, process, project, audio,
clipboard, MIDI or live view-model access — because no code executes. Output
domain = `{Color32, clamped f32, bool, small enums}` applied through ONE
function onto `egui::Context`. Symlinked theme files are read like any file
(cap still applies); there is no `include`/`extends` of other files in v1
(no path traversal surface) — `extends` names only built-in variants. A theme
CAN make the UI ugly; it cannot make it unreadable (floors), cannot remove a
protected surface (§ 3.2), cannot persist anything except through the normal
config path when the user picks it. If T4 ever adds code, THAT card owns a
real sandbox story; this doc grants none.

### D7 — Surfaces & ownership

- **On disk:** `<data_dir>/themes/` — `crate::paths::data_dir().join("themes")`
  (Linux `~/.local/share/slooper/themes`; Windows `%LOCALAPPDATA%\slooper\
  themes`), overridable with `SLOOPER_THEMES_DIR` for tests (twin of
  `synth::default_dir`'s `SLOOPER_SYNTHS_DIR`). Path law: chained
  single-component `.join()` only (W14 mixed-separator trap). UTF-8 only;
  a leading BOM (Windows editors) is stripped; CRLF accepted.
- **Identity:** file `<id>.theme.jsonc`, `id` = `[a-z0-9_-]{1,32}`; duplicates
  and reserved ids (`builtin`, `dark`, `light`, `default`, `minimal`) are
  rejected with a message. `minimal` is BUNDLED: its source is `include_str!`
  into the binary (`theme::EXAMPLES`, twin of `fx::EXAMPLES`) and resolves from
  the embedded copy even if the disk copy is deleted; `seed` also writes
  `minimal.theme.jsonc` + `theme_schema.jsonc` (content-compared, `.bak`, the
  `seed_api` rule) so users have a reference — user edits go under their own
  id.
- **Inserting one:** (1) drop the file into the folder → `reload themes`
  (or focus-return auto-reload of the active file); (2) Settings ▸ GUI
  **ui theme** combo (built-in + discovered, beside the existing variant combo;
  per-theme warnings/errors in a collapsible list with file:line:col) + the
  `reload themes` button + the folder path shown with hover; (3) Ctrl+K
  `ui theme: <id>` / `ui theme: built-in` / `reload themes`; (4) MCP
  `settings.set ui_theme` (LIVE tier) — choices are DYNAMIC (`"builtin"` +
  discovered ids), read from a process-global registry snapshot published like
  `tune::set_packs`, so `domain_check` (`mcp_settings/mod.rs:242`) needs a
  choices hook, not a literal list. No new MCP tool is added (the 64-tool
  registry/doc-count pins are untouched); `docs/MCP.md`'s settings table gains
  the `ui_theme` row.
- **ABI naming/versioning:** `"slooper-theme": 1` (integer MAJOR) is required.
  Rule: adding tokens/surfaces/functions = no bump (a v1 loader warns on keys
  it does not know and ignores them; an older theme runs on a newer app);
  changing a meaning or removing a key = bump + keep a shim for N-1 for one
  release. A loader accepts exactly the majors it implements and says `theme
  needs slooper-theme ABI 2, this build supports 1` otherwise.
- **Error text (one format, § 3.3):** `theme "<id>": <file>:<line>:<col>:
  <message>`; line:col come from serde_json for syntax and from a
  JSON-path→position index for semantic errors (spike, § 7).

### D8 — Documentation plan

- **Author-facing contract file** (twin of `effects/effect_api.rs`):
  `themes/theme_schema.jsonc` — self-documenting, heavily commented, a COMPLETE
  worked example listing EVERY token and surface with default, range, floor
  pair and an `// example:` line; embedded in the binary, seeded to the themes
  folder (always rewritten). Its single-source rule: a Rust table
  (`theme::TOKENS`, `theme::SURFACES`) drives the resolver, the MCP choices
  and a PIN that every table row's key appears in the schema file AND in
  `docs/THEMING.md` — docs cannot drift from the engine.
- **`docs/THEMING.md`** (THEME-5, product-services) MUST cover: the 5-minute
  quickstart (copy minimal → edit → reload); file anatomy; the expression
  language (grammar, every function, examples); the token tables (T1) and the
  surface catalogue (T2) with the "folded, not removed" rule; the contrast
  floor and `ensure_contrast`; protected surfaces; the error catalogue with
  fixes; hot reload + `SLOOPER_NO_THEME`; where files live per OS; ABI
  versioning; what is NOT themable in v1 (data palettes, fonts, layout, code)
  and why; a cookbook (flat, high-contrast, light-minimal variants).
- **Other copy that must change:** README docs table + `docs/AGENT-GUIDE.md`
  roster/module entry; `docs/USAGE.md` Settings paragraph (the `theme` chip
  copy); `docs/MCP.md` settings table; CHANGELOG `[Unreleased]`; Settings help
  text under the theme combo (today: "Panels and windows switch immediately.
  The arrangement canvas and piano roll keep their fixed studio palette…" —
  must name `ui theme` and keep the fixed-palette honesty); GitHub wiki: new
  "Custom themes" page + sidebar link (separate repo, product-services).

## 3. Tables

### 3.1 T1 token table (ships)

`chrome.*` = kit tokens via `Palette`; `visuals.*`/`spacing.*`/`text.*` = egui
fields applied to the `Context` style by ONE `theme::apply` over a snapshot of
the base variant's `Style`. Floor = checked ≥ 3:1 (law 8) against BOTH named
surfaces; `—` = decorative/exempt. The engine card may extend the table
additively (ABI-minor) but MUST NOT shrink it.

| Key | Maps to | Floor vs |
| --- | --- | --- |
| `chrome.accent` | `kit::ACCENT` (+ `Kit.accent`) | panel_fill, window_fill |
| `chrome.text` | `kit::TEXT`, noninteractive `fg_stroke` | panel_fill, window_fill |
| `chrome.muted` | `kit::MUTED`, `weak_text_color` | panel_fill, window_fill |
| `chrome.danger` / `destroy` / `warn` / `rec_on` / `auto` | `kit::DANGER/DESTROY/WARN/REC_ON/AUTO` | panel_fill, window_fill |
| `chrome.caption` / `readout` | `kit::CAPTION/READOUT` | panel_fill |
| `chrome.sep` / `sep_soft` / `edge` | `kit::SEP/SEP_SOFT/EDGE` | — |
| `chrome.sb_track` / `sb_thumb` / `sb_thumb_hi` | `kit::SB_*` | thumb vs track-over-panel |
| `chrome.knob_*` | `Kit` knob fill/ring | — |
| `visuals.panel_fill` / `window_fill` / `faint_bg` / `extreme_bg` | `Visuals.panel_fill/window_fill/faint_bg_color/extreme_bg_color` | (they ARE the surfaces) |
| `visuals.selection_bg` / `selection_stroke` | `Visuals.selection` | text vs selection_bg |
| `visuals.widget_inactive/hover/active_bg` | `widgets.*.bg_fill/weak_bg_fill` | widget text vs fill |
| `visuals.widget_stroke` (width) | `widgets.*.bg_stroke.width` | — |
| `visuals.button_frame`, `striped` | `Visuals.button_frame/striped` | — |
| `visuals.window_stroke`, `window_shadow`, `popup_shadow` | same-named | — |
| `visuals.window_corner_radius` / `menu_corner_radius` / `widget_corner_radius` | same-named | — |
| `spacing.item_spacing`, `button_padding`, `window_margin`, `menu_margin`, `indent` | `Style.spacing.*` | — |
| `text.scale`, `text.mono_scale` | `Style.text_styles` sizes × k | — |
| `animation_time` | `Style.animation_time` | — |

Clamps — FINAL numbers set by the v304 layout-extremes pin (card t_fdd2a34f,
design § 6 Wire item 5): `item_spacing` 2–4 px, `button_padding` 2–3 px, radii
0–12, widget stroke 0–2.5 px, `text.scale`/`text.mono_scale` 0.9–1.05,
`animation_time` 0–0.5 s. Any value outside is a token rejection, never a
silent clamp. NOT themable in v1 (fixed, stated in the docs): `KIT_BG`,
`COL_*` data palettes, `METER_*`/`SPEC_*`/`CLIP_LED` (level/data semantics),
fonts, every `GEOM_BASE` geometry constant.

Why the density ranges are tight: the v30 mixer-alignment law (|grid−mixer
label| < 6.0 px at 1440) is the binding constraint on the STACKED envelope —
the extremes pin measures it at the clamp caps. The initial maxima stacked
(sp[12]/pad[10]/text 1.15) measured 12.1 px drift (RED); spacing and padding
dominate (text 1.15→1.05 moves 0.4 px; sp 12/pad 10→sp 8/pad 6 moves 4 px).
The final caps measure 4.5 px stacked — margin 1.5 px; egui's bundled fonts
make galley metrics platform-independent, so the margin holds on the Windows
parity arbiter. Consequence (deliberate): the loose direction is nearly
closed — the built-in `item_spacing` x=8 and `button_padding` x=4 sit ABOVE
the settable ranges (same pattern as `button_padding` y=1 below its floor);
omit a token to keep the built-in. Revisit only with a density-invariant
alignment fix or a relaxed v30 law.

### 3.2 T2 surface catalogue (ships; v1 deliberately small and verified)

A surface key takes `true|false` (shown/hidden) unless noted. "Hide" is only
legal when the control is reachable another way; the table names the way and a
pin enumerates it. PROTECTED surfaces reject `false` (the echo contract and
honesty laws: warnings are never silent).

| Surface key | Real anchor | `false` / value means | Still reachable via |
| --- | --- | --- | --- |
| `topbar.tier` (`"auto"\|"fold"\|"compact"`) | `top_bar` `let fold` / `let compact` (`src/ui.rs:25732-25733`; consts `TOPBAR_FOLD_AVAIL`/`COMPACT_AVAIL` `:25635-6`) | force the existing fold/compact tier at any width | the More… hub (same render fns) |
| `topbar.version_row` | `top_bar` `format!("v{}", env!(..))` `:25708` | hide the small version line under the title | Settings footer `version: v…` `:40993` |
| `topbar.applied_label` | `top_bar` `applied: {} in / {} out` `:25800` | hide the informational suffix | status strip idle summary |
| `settings.dev_chain_row` | `settings_panel` `dev chain: …` `:41006` | hide the secondary footer row | primary footer row stays |
| **PROTECTED** `topbar.xruns`, `topbar.status`, `topbar.transport`, `mixer.*` rows (v218 "none tooltip-only" law), `topbar.auto_miss` | `:25804`, status echo, play button, `mixer_strip` `:34161`, `:25812` | `false` → warning "protected surface" | — |
| `suggest.windows` (map of `show_*` → bool) | the live-apply seam `App::apply_live_setting` family (`:8674-8751`) | an explicit Settings button "apply this theme's window layout" runs the SAME setter path as MCP `settings.set` and saves config — NEVER automatic | every window toggle stays in the Windows menu |

Catalogue growth is additive (ABI-minor) and each new row ships with its
reachability pin; mixer strip rows and arrangement geometry are NOT surfaces.

### 3.3 Failure-model table

| # | Failure | Detection | Response | Surfaced |
| --- | --- | --- | --- | --- |
| 1 | themes dir missing/unreadable | `read_dir` Err | zero themes; built-in | reload echo `themes: 0 found` |
| 2 | file > 256 KiB / > 64 files | capped read / count | file rejected / extras ignored | `file too large (N > 262144)` |
| 3 | JSON/JSONC syntax error | serde_json after the blanker (positions preserved) | theme rejected | `file:line:col: expected value` |
| 4 | `slooper-theme` missing / major unsupported | key check | theme rejected | `needs ABI 2, this build supports 1` |
| 5 | unknown key (forward compat) | schema walk | ignored, WARNING | `file:line:col: unknown key "chrome.foo"` |
| 6 | wrong type / out-of-range value | per-token parse + clamp table | token rejected → base value; warning | `…: spacing.item_spacing [40, 3] outside 2–4 px` |
| 7 | contrast floor violated | `kit::contrast_ratio` on the pair table | token rejected; warning with ratio | `…: chrome.text ratio 2.10 < 3.00 vs panel_fill` |
| 8 | var cycle / budget (nodes, depth, vars) | resolver | theme rejected | `var cycle a → b → a` / `expression budget exceeded` |
| 9 | unresolved `$ref` / bad function call | resolver | token rejected | `unknown variable $fgg` |
| 10 | protected surface set false | surface check | key rejected, warning | `topbar.xruns is protected` |
| 11 | reserved / duplicate id | scan | later file rejected | `id "dark" is reserved` |
| 12 | panic inside resolver | `catch_unwind` | theme rejected, app continues | `internal error resolving theme` + stderr |
| 13 | active theme missing/rejected at boot or reload | registry lookup | built-in base; config id KEPT | status echo `theme "x" unavailable — using built-in` |
| 14 | hidden-but-unreachable foldable | pin by construction | cannot ship | `v…_surfaces_all_reachable` |
| 15 | user cannot see the UI | env | `SLOOPER_NO_THEME=1` | docs + Settings help |

### 3.4 Hook-point table (existing code → what the series does)

| Hook | Real anchor (staging @ e177806) | Series action |
| --- | --- | --- |
| config field | `Config.theme` `src/config.rs:1040`, `default_theme` `:1213` | keep; ADD `ui_theme` (serde default `""`) + every `Config { .. }` literal (E0063 rule) |
| live-apply mirror | `App::apply_live_setting` arm `"theme" => self.light_theme = …` `src/ui.rs:8751`, snapshot `:8346`, boot `:3386` | add `"ui_theme"` arm beside it; snapshot + boot twins |
| **apply seam** | `ui_root` `theme_was_light != Some(..)` block `src/ui.rs:24816` | key becomes `(variant, ui_theme id, theme_gen)`; on change: restore base `Style` snapshot THEN `theme::apply`; deselect = restore only |
| kit overlay | `Kit::of` `src/kit.rs:128`; consts `src/kit.rs` | add `Palette` + `BUILTIN` (from consts) + installed active palette; light branch shares derivation |
| painter sites | `kit::ACCENT` etc. across `src/ui.rs`, `fxgui.rs`, `presetbar.rs` (~150) | migrate to the palette read (THEME-3) |
| top bar tiers | `top_bar` `src/ui.rs:25648`, `fold`/`compact` `:25732-3` | `topbar.tier` override of the two bools |
| surface flags | `:25708`, `:25800`, `:41006` | gate each behind its surface flag (protected set excluded) |
| palette | `palette_pass` `:29119`, `Act::Theme` `:29177` / `:29298` | new `Act` variants appended (`Act` is local); `ui theme: <id>`, `ui theme: built-in`, `reload themes` |
| Settings | `settings_panel` `:39952`, combo `:40132` | `ui theme` combo + reload + error list + apply-windows button; variant combo disabled when a fixed-base theme is active |
| MCP settings | `LIVE` list `src/mcp_settings/mod.rs:139`, `meta` `:187/:207`, `domain_check` `:242` | add `ui_theme` to LIVE; dynamic choices hook; `theme` stays `["dark","light"]` |
| registry global | twin of `tune::set_packs` | `theme::set_registry` snapshot read by MCP + UI |
| scan/seed/paths | `paths::data_dir` `src/paths.rs:114`; `seed_api` `src/fx.rs:754` | `theme::default_dir` (+`SLOOPER_THEMES_DIR`), `theme::seed` |
| rescan echo | `rescan_fx` `src/ui.rs:6744`, `rescan_edo_packs` `:24266` | `reload themes` echoes one line the same way |
| contrast | `v280_contrast` (tests) `src/ui.rs:94002` | hoist to `kit::contrast_ratio`; retarget the pin |
| tripwires | `design_audit.rs:270/:433/:654/:671` | § 6 |

## 4. Theme file shape and expression language (contract sketch)

```jsonc
{
  "slooper-theme": 1,            // REQUIRED ABI major
  "name": "Minimal",             // shown in the picker
  "base": "dark",                // "dark" | "light" — the built-in variant patched
  "vars": { "bg": "#1b1c20", "fg": "#d6d8de", "hi": "#8fb8ff" },
  "chrome":  { "accent": "$hi", "text": "$fg",
               "muted": "=ensure_contrast(mix($fg, $bg, 0.45), $bg, 3.0)" },
  "visuals": { "panel_fill": "$bg", "button_frame": false,
               "window_corner_radius": 4, "widget_stroke": 0 },
  "spacing": { "item_spacing": [6, 5] },
  "surfaces": { "topbar.tier": "fold", "topbar.version_row": false },
  "suggest": { "windows": { "show_binds": false, "show_midi": false } }
}
```

- Values: color `#rgb|#rrggbb|#rrggbbaa`, number, bool, `[x,y]`, string enum,
  or `"=expr"` / `"$var"`.
- Grammar: `expr := number | color | $name | fn(expr,…) | expr (+|-|*|/) expr |
  (expr)`. Functions (closed set, all total): `mix(a,b,t)` (gamma-space lerp =
  egui `lerp_to_gamma`), `lighten/darken(c,k)` (mix toward white/black),
  `alpha(c,a)`, `rgb(r,g,b)`, `rgba(r,g,b,a)`, `min/max/clamp`,
  `contrast(a,b)` (number), `ensure_contrast(fg,bg,ratio)` (nudges `fg` toward
  white/black until the ratio holds or returns the best effort, which the floor
  check then judges). Evaluation order = var DAG, topological; a cycle is
  fatal. No strings ops, no recursion, no I/O, no randomness, no time.
- Resolution: base variant `Style` → apply vars → evaluate tokens → validate
  (types, ranges, floors) → `Resolved`. Absent keys inherit the base variant
  (so a 3-line theme is valid). Position info: a JSON-path → (line, col) index
  built in the same single pass that blanks comments (spike).

## 5. Interaction design (user's seat) — chosen vs rejected

- **Chosen — (A) picker + palette + folder + hot reload.** Settings ▸ GUI
  `ui theme` combo next to the variant combo; Ctrl+K `ui theme: minimal`;
  author edits the file in any editor, alt-tabs back, UI updated; errors read
  `minimal.theme.jsonc:12:9: …` in the picker. Zero new top-level chrome — the
  feature adds NOTHING to the always-visible UI (it would contradict its own
  brief).
- **Rejected — (B) a top-bar "Theme" menu with hover live-preview.** Adds
  chrome to the surface the minimal theme is trying to empty; hover-preview
  fights the apply-restore snapshot protocol.
- **Rejected — (C) in-app theme editor (sliders + color pickers).** A product
  in itself; the edit-save-reload loop already gives live feedback with the
  author's own editor, and the file stays the single artifact to share.

## 6. Exact tripwire / pin changes the engine + wire cards must make

Prefixes: each card claims the next free `vNN` at pickup (verify
`origin/staging` max + remote branches + board — v299 was merged just before
this doc; do not hard-code) and uses `vNN_theme_<what>`.

**Engine (THEME-2):**
1. `GEOM_BASE`: add ONLY the new numeric theme consts (one row each, with
   `// non-UI file theme/…: loader budget const — card t_f90cff4d`). No
   existing row edited or removed; `COLOR_BASE` unchanged (computed colors only).
   `v176_color_literal_tripwire` + `v176_geometry_const_tripwire` stay green
   WITHOUT regenerating the whole baseline (`diff` must report exactly the
   added rows, none stale).
2. `v280_contrast` pin helper → `kit::contrast_ratio` (non-test) in the same
   commit; `v280_*` pins re-targeted, same numbers.
3. Back-compat pins: `…_old_config_has_no_ui_theme` (config JSON without the
   key → `""`, snapshot round-trip unchanged), `…_theme_dark_light_still_work`
   (re-target — do not delete — `v25_settings_theme_toggle_applies_and_persists`
   `src/ui.rs:53436`, `Config` round-trips in `config.rs` tests
   `theme: "light"`, and MCP `v108_settings_*`: `choices == ["dark","light"]`,
   `"neon"` still `out_of_range`).
4. Identity pins: `…_builtin_palette_equals_consts` (every `Palette::BUILTIN`
   field == its `kit` const), `…_empty_resolved_apply_is_noop` (Style bit-equal
   before/after), `…_apply_then_restore_style_equal` (snapshot equality; spike
   confirmed).
5. Failure pins, one per § 3.3 row (1–13), driving the real loader on fixture
   strings incl. CRLF + BOM; budget pins at the exact limits (N and N+1);
   a panic-injection pin proves row 12 (feed a resolver hook that panics →
   `Err`, app state untouched); sabotage-prove each polarity (concat-split
   source pins, hand-edit the call site only).
6. `…_tokens_table_in_schema_file`: every `theme::TOKENS`/`SURFACES` key
   appears in `themes/theme_schema.jsonc`; MCP `ui_theme` row pins
   (`list` shows choices, unknown id `out_of_range`, live apply).
7. Gates: clippy native + gnullvm `--all-targets` zero; `test-quick`; CI
   windows-native full suite is the parity arbiter (BOM/CRLF/path pins run
   there for real).

**Wire (THEME-3):**
1. Source pin with allowlist: no themable `kit::<TOKEN>` const read left at a
   painter site (allow `kit.rs`, `Palette::BUILTIN`); count goes to zero.
2. Frame-identity pins (in-process, § D3): never-themed ≡ themed-then-
   deselected ≡ palette-`BUILTIN`, compared from the second frame, for top
   bar, settings, one mixer strip, piano-roll chrome.
3. Re-target the `coverage_audit.rs` rows keyed on the theme combo
   (`:1018/:1019/:1024`: `theme_cb`, the two `selectable_value` rows) — the
   variant combo keeps its `skip:` rows; every NEW control (ui-theme combo,
   reload, apply-windows, error list) gets hover text + status echo, no new
   `skip:`. Palette `Act` additions extend the existing palette pins (grep `palette_pass` in the test tree).
4. Surface pins: each T2 key click-through (set flag → galley absent; unset →
   present), protected keys refuse, `v…_surfaces_all_reachable` enumerates the
   "Still reachable via" column against real galleys.
5. Layout-extremes pin: apply min and max clamp values and run the existing
   fixed-rect pins (v30/v32/v218 mixer alignment, v182 top-bar tiers, TOPBAR
   overlap) — this is what sets the final § 3.1 clamp numbers.
6. `v25` combo pin re-targeted for the disabled-while-fixed-base behavior;
   palette `use built-in … theme` pin.

**Minimal (THEME-4):** pins on the bundled theme as USER sees it: loads clean
(zero warnings), every floor pair ≥ 3:1 measured and stated in comments, the
surface set it uses is all non-protected, screenshot evidence (kanban
screenshot recipe), and a "less clutter" measurable: count of visible
top-bar controls + strokes at 1440×853 strictly below built-in (the brief's
acceptance, not "looks better").

**Docs (THEME-5):** doc-content pins (v269/v264 precedent: include_str! +
concat-split needles) that `THEMING.md` names every table key, the error
catalogue strings match the engine's, README/AGENT-GUIDE rows exist.

## 7. Spike evidence (throwaway proofs, scratch → `slooper-evidence/theme1-spike/`)

1. **Style snapshot/restore** (`style_restore_spike.rs`, egui 0.36.2):
   `Context` default visuals == `Visuals::dark()` (true); a frame's shape
   fingerprint is identical across fresh contexts (true) and across re-runs;
   a themed frame differs; restoring a cloned `Style` snapshot via
   `global_style_mut(|s| *s = snapshot)` gives `Style == snapshot` (true) and
   shape fingerprints equal the original from the 2nd frame (frame 1 after a
   style change differs — egui's sizing pass). Consequence: the apply seam
   MUST snapshot the base `Style` and pins compare from frame 2; also
   `ctx.run_ui` output needs `textures_delta.clear()` (else a drop panic).
2. **JSONC blanker** (`jsonc_blank_spike.rs`, std + serde_json): comments and
   trailing commas replaced by spaces (newlines kept) so `serde_json`'s
   `line()/column()` point into the ORIGINAL text — `"b": tru` reported at
   line 4 col 10 of the commented source; `//` and `]` inside strings
   untouched; 147 KiB / 4000 expressions = 1.5 ms release.
3. **Path→position index** (`jsonc_path_index_spike.rs`): one tokenizer pass
   also yields `colors.accent → (5,14)`, `list.2 → (8,17)` on a CRLF source —
   the semantic-error positions (rows 5–10) need no second parser.
4. **Contrast measurements** (law 8 numbers, WCAG formula = `v280_contrast`):
   `TEXT` gray170 on gray27 = 7.41; `MUTED` gray110 = 3.38; `ACCENT` = 9.84;
   `SB_THUMB` = 3.90; `SEP` gray64 = 1.66 and `SEP_SOFT` gray48 = 1.31 —
   hence hairlines are exempt (D3) and the minimal theme must state ratios for
   the tokens it does floor.

## 8. Work items (the cards implement THESE, not the card bodies)

**THEME-2 — engine (`t_f90cff4d`, feature-creator):** headless, no `ui.rs`
integration.
1. `src/theme/{mod,jsonc,expr,schema,registry}.rs`: JSONC blanker + path index
   (BOM/CRLF), expression evaluator with the § 4 budgets, `Diag{file,line,col,
   severity,msg}`, `Resolved`.
2. `theme::TOKENS` / `theme::SURFACES` tables (§ 3.1/§ 3.2) as the single
   source; clamps and floor pairs as data.
3. `kit::Palette` + `BUILTIN` + `kit::contrast_ratio`; `Kit::of` unchanged for
   dark.
4. `theme::apply(&egui::Context, &Resolved, &Style /*base snapshot*/)` and
   `theme::restore`; all floats clamped.
5. `theme::default_dir` (+`SLOOPER_THEMES_DIR`), scan (≤64 files, 256 KiB, regular
   files, reserved/dup ids), `seed` of `theme_schema.jsonc` (+ `EXAMPLES`
   hook, empty until THEME-4), registry snapshot global + `set_registry`.
6. `Config.ui_theme` (+ all literals), MCP `ui_theme` (LIVE, dynamic choices),
   `SLOOPER_NO_THEME` env read.
7. `themes/theme_schema.jsonc` (complete contract + worked, commented example).
8. Pins per § 6 Engine; docs: this file's § 8 status line, AGENT-GUIDE
   module entry, CHANGELOG.
9. `catch_unwind` wrapper + panic-injection seam; resolver never panics on
   fuzz-ish inputs (property-style pin over truncated/garbled fixtures).

**THEME-3 — wire (`t_fdd2a34f`, ui-designer):** `ui.rs` integration only.
1. Apply seam rewrite at `ui_root` (key, snapshot, restore, 1 Hz active-file
   stat from the paint tick, no new wake).
2. Migrate themable `kit::TOKEN` painter sites to the palette read.
3. T2 flags at the four anchor sites + `topbar.tier` override.
4. Settings: `ui theme` combo, reload, error list, apply-windows button, variant
   combo disabled-with-hover; help-text copy update.
5. Palette: `ui theme: …`, `reload themes`, `use built-in <variant> theme`.
6. Echo contract (v72) for every action; `SLOOPER_NO_THEME` honored at boot.
7. Pins per § 6 Wire; coverage_audit re-targets; flag `hotspot: src/ui.rs`
   on the card (94k lines; sibling lanes).

**THEME-4 — minimal example (`t_2e04a33a`, ui-designer):**
1. `themes/minimal.theme.jsonc` — heavily commented, `base: dark`, flat buttons,
   no widget strokes, hairlines softened, `topbar.tier: fold`,
   `version_row`/`applied_label`/`dev_chain_row` hidden,
   `suggest.windows` fewer panels; every floored token via `ensure_contrast`.
2. Register in `theme::EXAMPLES`; seed; screenshot + measured clutter delta;
   layout-extremes sanity on the real theme; zero warnings pin.
3. Optionally a light twin `minimal-light` ONLY if the dark one lands clean
   (not required).

**THEME-5 — docs (`t_f71d844f`, product-services):**
1. `docs/THEMING.md` per D8; README docs-table row; AGENT-GUIDE roster/module;
   USAGE Settings paragraph; MCP.md settings row; CHANGELOG.
2. Wiki "Custom themes" page + sidebar; in-app help copy review with ui-designer.
3. Doc pins per § 6 Docs.

## 9. Operator gate

**NO-OPERATOR-GATE: declarative JSONC theme script + pure expression language.**
New crates.io dependencies: NONE (`serde_json` already linked; JSONC is
std-only; no interpreter). Nothing new to vendor; Windows gnullvm/MSVC impact =
zero extra crates. The one judgement the user may overrule is D1's "scripted"
reading (declarative script, not executable code) — if they want per-frame code
themes, that is T4: a separate, operator-confirmed design card.

## 10. Anchor index (verified on `origin/staging @ e177806`, 2026-12-09)

| File | Needle | ~Line |
| --- | --- | --- |
| `src/config.rs` | `pub theme: String` / `fn default_theme` | 1040 / 1213 |
| `src/ui.rs` | `light_theme: cfg.theme` (boot) | 3386 |
| `src/ui.rs` | `theme: if self.light_theme` (snapshot) | 8346 |
| `src/ui.rs` | `"theme" => self.light_theme` | 8751 |
| `src/ui.rs` | `fn ui_root` / `theme_was_light != Some` | 24731 / 24816 |
| `src/ui.rs` | `fn top_bar` / `let fold = avail` / `let compact = avail` | 25648 / 25732 / 25733 |
| `src/ui.rs` | `const TOPBAR_FOLD_AVAIL` / `COMPACT_AVAIL` | 25635 / 25636 |
| `src/ui.rs` | `format!("v{}", env!` / `applied: {} in` / `xruns: {}` | 25708 / 25800 / 25804 |
| `src/ui.rs` | `fn palette_pass` / `Act::Theme` | 29119 / 29177, 29298 |
| `src/ui.rs` | `fn settings_panel` / `selected_text(if app.light_theme` | 39952 / 40132 |
| `src/ui.rs` | `version: v{} ` / `dev chain: ` | 40993 / 41006 |
| `src/ui.rs` | `fn mixer_strip` / `fn rescan_fx` / `fn rescan_edo_packs` | 34161 / 6744 / 24266 |
| `src/ui.rs` | `fn v25_settings_theme_toggle_applies_and_persists` / `fn v280_contrast` | 53436 / 94002 |
| `src/kit.rs` | `pub(crate) fn of(v: &Visuals)` | 128 |
| `src/mcp_settings/mod.rs` | `"theme",` (LIVE) / `"theme" => meta` / `fn domain_check` | 139 / 207 / 242 |
| `src/mcp_settings/tests.rs` | `v108_settings_set_rejects_domain` / `v108_settings_list_schema_meta` | 232 / 325 |
| `src/ui/design_audit.rs` | `const COLOR_BASE` / `const GEOM_BASE` / tripwires | 270 / 433 / 654, 671 |
| `src/ui/coverage_audit.rs` | `theme_cb` + the two theme `selectable_value` rows | 1018–1024 |
| `src/fx.rs` | `pub const EXAMPLES` / `fn seed_api` / `pub fn rescan` | 114 / 754 / 1515 |
| `src/synth.rs` | `pub fn default_dir` / `pub fn rescan` | 63 / 904 |
| `src/paths.rs` | `pub fn data_dir` | 114 |
| `src/scriptbuild.rs` | module doc (pool measurements) | 1 |
| `src/claphost.rs` | `catch_unwind` precedent | 744 |
| `Cargo.toml` | `serde_json = "1"` / `skrifa = "0.44"` / `panic = "unwind"` | 37 / 35 / 135 |
