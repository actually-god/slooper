# Custom-theme framework — design (THEME-1)

Status: **DESIGN** — no product code in this doc's PR. **THEME-2 engine landed** (v302, card `t_f90cff4d`): `src/theme/`, `themes/theme_schema.jsonc`, `Config.ui_theme`, MCP `ui_theme`, the `ui_root` apply seam and a minimal Settings picker. **THEME-3 wire (v304), THEME-4 minimal (v307) and the THEME-5 guide (`docs/THEMING.md`) have since landed too.** **THEME-6 (T4 custom elements) is DESIGNED in § 11** (2026-12-10, card `t_1d2e9636`, docs-only; engine build = card `t_943c0c14`). Filed by feature-creator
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

> **AMENDED 2026-12-10 — THEME-6 (§ 11, card `t_1d2e9636`).** The user asked
> explicitly for custom UI elements on top of the base GUI ("Ensure custom UI
> themes have the ability to add custom UI elements on top of the base GUI…"),
> which this doc read as the operator confirmation to design T4. The
> reservation is RE-SPECIFIED, not lifted into code: **T4 ships as declarative
> overlay DATA** (bounded drawing primitives + skins + a read-only view-model,
> § 11), ABI major stays 1. The rustc-cdylib hook stays REJECTED for the
> reasons in (a) below — unchanged — and D1's "no code executes" law is now
> the load-bearing basis of § 11, not a deferral placeholder.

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

> **AMENDED 2026-12-10 — THEME-6 (§ 11, card `t_1d2e9636`).** The T4 row is
> **DESIGNED**: custom-painted elements ship as declarative overlay data +
> widget skins (§ 11), engine card `t_943c0c14`; ABI major stays **1** (the
> overlay/skin keys are additive). The "hook script / ABI major 2 cdylib"
> reservation in that row is **WITHDRAWN** — see the D1 amendment; T3 (layout)
> remains DEFERRED unchanged, and § 11 keeps it that way (a theme must never
> move user panels; overlays anchor to painted rects, they never own layout).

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
- **T4 addition (2026-12-10, card `t_1d2e9636`):** overlay/skin/asset failures
  extend this table — rows 16–22 in § 11.5. Policy is unchanged (block-level
  budget/schema faults reject the overlay BLOCK with an error diag while the
  rest of the theme still loads; per-element faults drop that element with a
  warning diag; every failure falls back to the built-in decoration and echoes
  through the STATUS strip — card `t_ee4574f7` (v323, PR #319) RETIRED the
  Settings theme-issues list, so T4 diagnostics ride the status echo and must
  not depend on any Settings list).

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

> **AMENDED 2026-12-10 — THEME-6 (§ 11, card `t_1d2e9636`).** T4 has been
> designed and it adds **no code**: overlays, skins and theme images are DATA
> resolved by the same pure loader, painted by the same bounded painter calls.
> The only new read surface is the read-only view-model snapshot (§ 11.3):
> POD fields (indices, colors as painted, rects, normalized values, levels,
> bool flags, edge topology) — no names, no paths, no handles, no project
> data, no setter path — plus size-capped PNG assets read from the ACTIVE
> theme's own subfolder of the themes dir (no traversal, decode failure
> degrades to flat fill). D6's "theme is DATA" law is strengthened, not
> weakened; the sandbox sentence above still governs any FUTURE code tier.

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
   (BOM/CRLF), expression evaluator with the § 4 budgets, `Diag{file,line,col,msg}`,
   `Resolved`. The resolver returns errors in `Err` and warnings in
   `Resolved::warnings`; the MCP reload response labels them by entry validity.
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

## 11. T4 — custom elements (THEME-6 amendment, 2026-12-10, card `t_1d2e9636`)

> User, verbatim (2026-12-10, scrum-master intake):
> *"Ensure custom UI themes have the ability to add custom UI elements on top
> of the base GUI. With that, create tasks to create a new UI theme called
> 'analog', which mimics as much analog functionality as possible (patching
> wires for sidechain/mixer boards, knobs and/or sliders with analog-looking
> textures, etc)."*
>
> This section is the design T4 waited for (D1/D2 amendments above). It is
> **docs-only** — no engine code ships in this card's PR; the engine build is
> card `t_943c0c14` (§ 11.10 is its delta list). T3 (layout) stays DEFERRED:
> an overlay anchors to painted rects and must never own layout. What T4 adds
> is three things: **overlays** (decorative drawing primitives anchored to
> named base-GUI surfaces), **skins** (paint-only re-skins of the existing
> slider/knob/toggle/meter family) and the **read-only view-model** that lets
> them follow live state. No code executes; ABI major stays 1.

### 11.0 Interaction designs considered (authoring + layering)

- **Chosen — (A) `overlay` + `skins` blocks inside the single theme JSONC.**
  One artifact per look, one loader pass, the existing hot-reload / echo /
  diag machinery untouched; the author edits with the same editor loop the
  T1 tokens already use (save → alt-tab → it's in).
- **Rejected — (B) sidecar `<id>.overlay.jsonc`.** Two files per theme drift
  apart, and the scan/seed/identity surface doubles for zero benefit — the
  theme file IS the per-id artifact.
- **Rejected — (C) in-app overlay editor (place cables by dragging).** A
  product in itself (§ 5 rejected the in-app editor for tokens on the same
  grounds), and it needs an input-capture surface on the base UI that a theme
  file could abuse.
- **Rejected — one flat "above everything" overlay layer.** Skins must sit
  UNDER widget text while cables must sit ABOVE panels; a single layer cannot
  be both, and a topmost-only layer would cover text (law 8 / protected
  surfaces). The three-layer model (§ 11.2) is the smallest that serves both.
- **Rejected — per-widget child windows for decoration.** Windows are user
  surface (dock state is persisted user data; T3 deferred); a theme placing
  windows is layout ownership.

### 11.1 Mechanism (card item 1)

**Decision: (a) declarative OVERLAY DATA in the theme file.** A theme gains
two optional blocks: `overlay` — a bounded list of elements, each a set of
drawing primitives (`rect` / `line` / `circle` / `arc` / `bezier` / `polyline`
/ `text` / `image`) anchored to named base-GUI surfaces, with primitive
parameters allowed to be `"=expr"` bindings over a READ-ONLY once-per-frame
view-model (§ 11.3) evaluated by the EXISTING pure expression language
(§ 4 — same closed function set, same budgets, no time, no randomness, no
I/O); and `skins` — paint recipes for the existing control family (§ 11.4).
Everything resolves at load into the `Resolved` theme; the per-frame work is
bounded painter calls, nothing more.

**Rejected — (b) rustc-cdylib hook (ABI major 2).** D1-(a)'s rejections stand
verbatim and none of them changed with the user's ask: a Rust toolchain would
become mandatory for a *look*; a rustc round-trip per edit; native code on the
GUI thread takes the whole app down on a segfault with no `catch_unwind`
possible across `extern "C"`; a binary theme cannot be contrast-validated;
per-frame FFI paint callbacks are a new perf surface against the v251/v269
paint-tier laws. The D2 reservation of this route is WITHDRAWN, not deferred.

**Rejected — (c) embedded interpreter (`rhai`/`mlua`/`wasmi`).** A new
crates.io tree on BOTH OS builds against the 13 MB release budget, plus an
in-process sandbox whose op/stack limits must be maintained forever. Not
needed: every analog-theme requirement in § 11.7 is expressible in (a).

**What (a) cannot express (stated, with the sufficiency verdict):**
1. *Stateful/custom widget logic and animation* — the grammar has no time or
   randomness (§ 4), so a cable cannot wiggle; cable sag is a static
   per-edge control point. Suffices: the analog brief asks for looks, not
   motion.
2. *Arbitrary input capture / new gestures* — by design (§ 11.2 input policy).
   Suffices: the brief is decorative; the deferred interactive contract is
   specified there for later.
3. *Procedural texture synthesis* — no per-pixel shaders or noise functions;
   textures are PNG images from the theme folder or vector primitives.
   Suffices: "analog-looking textures" = images or gradients/scratches drawn
   as primitives.
4. *Layout ownership* (T3) — anchors follow painted rects. Suffices, and is
   the point: decoration FOLLOWS the base layout.
5. *Per-instance targeting* — skins are kind-level in v1 (`fader`, `knob`,
   `toggle`, `led`). Suffices for the brief; per-instance selectors are an
   additive future key.

### 11.2 "On top of the base GUI": layers, anchors, input (card item 2)

**Z-order — three layers, all existing painter calls, no new egui machinery:**

| Layer | Painted | Clips | Holds |
| --- | --- | --- | --- |
| **L0 `skin`** | INSIDE the base widget's own paint call (§ 11.4) | the widget rect | fader caps, knob faces, LED lamps — under the widget's own text, never over it |
| **L1 `surface`** | after the panel's content, same painter | the anchor surface's rect; floating windows and popups paint ABOVE it | cheeks, scribble strips, panel textures, VU faces |
| **L2 `canvas`** | `ctx.layer_painter(LayerId::new(Order::Foreground, …))` | bounding union of the anchor rects, or the mixer viewport with `clip: "mixer.view"`; separate popup/window yield. Protected footprints are not yet excluded (see § 11.11 item 5). | patch cables |

**Anchors — a named-surface registry, single home = the `MixGeom` family.**
`MixGeom` (`src/ui.rs:33635`) already records per-column `head` / `fader` /
`gain` / `pan` rects EVERY frame (reset at `mix_page` start, asserted
one-per-track by the v184-era pins) — the anchor registry EXTENDS that
precedent instead of inventing a second geometry source:

- exists today: `mixer.column[t]`, `mixer.head[t]`, `mixer.fader[t]`,
  `mixer.gain[t]`, `mixer.pan[t]`;
- engine-card additions (same record-at-paint pattern): `mixer.strip[t]`
  (docked strip rect, recorded in `mixer_strip`), `master.meter` (meter face
  rect), `master.fader`, and `param.row[t,k]` for rendered plugin-parameter
  rows (feeds the view-model's `params[]`, § 11.3);
- anchor semantics: `{ surface, track?, point? }` with `point` =
  `center|top|bottom|left|right` or a fixed xy offset; resolved AT PAINT TIME
  from the frame's recorded rects. A surface hidden by a T2 flag, scrolled
  out, or absent → the element is DROPPED with a warning diag (§ 11.5 row 18);
- **window-frame anchoring is NOT in v1**: windows move/resize as user data
  and decorating their frames brushes T3; the analog brief's cables live in
  the mixer. Deferred, not forbidden — a future additive anchor key.

Because anchors resolve from LIVE rects, decoration follows the base layout
in every mode — including whichever `layout.scale_interactables` mode the
sibling card ships (§ 11.6). A theme never computes geometry.

**Input policy: overlays are NON-INTERACTIVE, always, in the T4 engine.**
L0 skins paint over widget rects but never allocate a response — the base
widget keeps hit-testing, drag, keyboard, hover and the value computation.
L1/L2 paint via painter / layer-painter calls, which allocate no widgets and
receive no input. Rationale: input capture from theme data is the largest
attack-surface expansion a data theme could get (a file could shadow the
whole UI), and the user's ask is decorative — the simplest design that fully
serves the goal is paint-only.

> **v387 note (2026-12-13):** the user's request for cable drag-patching
> overrules the "paint-only, popups are the one edit path" rationale FOR
> CABLES ONLY. It ships App-side (`ui.interact` over recorded jack rects),
> not through this deferred contract — the theme engine stays input-free.

**The deferred interactive contract (specified now so the analog cards never
re-invent it; NOT shipped by the T4 engine):** an element may carry
`on: { click: "<action>" }` where `<action>` is drawn from a CLOSED table
mapped 1:1 onto EXISTING setters/commands — `mixer.solo[t]`, `mixer.mute[t]`,
`mixer.rec_arm[t]`, `sc.toggle[src,dst]`, `transport.play`, `transport.stop`,
`window.toggle<name>`. A theme can thereby invoke ONLY existing capability,
never new capability: unknown action → element rejected at resolve
(`overlay action "<x>" is not in the closed set`); when this tier ever ships,
a base-widget response at the same point always wins the pointer, and
protected surfaces refuse interactive anchors.

### 11.3 The read-only view-model (card item 3)

One snapshot struct `OverlayVm`, built ONCE per frame on the UI thread after
layout and before the paint passes; every field POD (`Copy`), no
`String`/`PathBuf`/handles; caps enforced at build time:

- `tracks[0..n_tracks]` (≤ `MAX_LOOPS` = 128): `idx u16`; `color Color32`
  (the track color the base UI ALREADY paints — reading it to draw is fine,
  the theme cannot write it); `flags u8` bitset (selected, mute, solo,
  rec_arm); `norm` f32 ×3 (fader, gain, pan→0..1, derived through the SAME
  `vol_amp` the dB readouts use); rects ×6 (column/head/fader/gain/pan/strip).
- `edges[0..n_edges]` (cap 512; truncation → warning diag): `(src u16,
  dst u16, kind {Master, Sc, Slot})`, built from the REAL routing topology:
  `Engine::sc_send(t)` (exists, `src/audio/mod.rs:2155` — a direct atomic
  read, observable without an RT drain), per-slot `sc_slot_src(t,k)`, and the
  route destination masks + `master_on` (per-track dest getter = engine-card
  item, mirroring the existing `routes_all_master`). INDICES ONLY — never
  names.
- `master`: `level f32` + `peak f32` (the v39 master-meter state,
  `src/audio/mod.rs:2863`, published-table read once per frame) and fader
  norm.
- `params[0..n_params]` (cap 512): the plugin-parameter rows RENDERED this
  frame (track idx, kind, norm 0..1, rect) — `fxgui::param_row` returns the
  painted `kind` (0 = slider, 1 = enum picker; knob/toggle/meter row kinds
  do not exist in v1 param painting) + the row's normalized value after the
  frame's edit, and the hosted params window (`params_body`) records them
  with the OWNING TRACK (synth or chain slot; the MASTER chain is
  script-only and paints no hosted rows). v711: these were placeholders
  (`track 0`, `kind = row index`, `norm 0`) before. The VM only ever knows
  about what is actually painted, never the whole project.

**Label rule:** the expression language NEVER sees text. A `text` primitive
may declare `source: "anchor"`, and the engine copies the base widget's OWN
painted label into that rect at paint time (scribble strips, § 11.7 row 5) —
a paint-time copy with no VM field and no expression exposure.

**Safe vs hidden (the card's question, answered explicitly):**

| SAFE (exposed to bindings) | HIDDEN (never in the VM) |
| --- | --- |
| track/param indices, edge topology (src/dst/kind) | track, asset and plugin NAMES |
| colors as already painted (`Color32` reads) | file paths, rack paths |
| painted rects (anchor registry) | clip/note/MIDI contents, automation data |
| normalized values (fader/gain/pan/param), levels (master) | sample rate, project name |
| bool flags (selected/mute/solo/rec_arm) | engine handles, any setter path — the VM has no `&mut` and no command channel; read-only BY CONSTRUCTION |

### 11.4 Widget skins + the knob decision (card item 4)

**`skins` block, kind-level keys (v1 set: `fader`, `knob`, `toggle`, `led`).**
A skin is a paint recipe the SHARED renderer consults at its own paint seam —
law 6's homes: `fxgui::param_row`, the `mix_column` vol/gain faders, the
docked-strip fader, the master fader. One seam per control kind; stock and
themed paint through the same code; no twin renderers.

**Paint-only contract.** The base widget keeps EVERYTHING functional:
response allocation, hit-test, drag axis, ranges, keyboard behavior, hover
text, value computation. The skin changes only what is painted inside the
widget rect:

- `chrome` — replaces the chrome zone (track groove / knob face / switch
  plate) with a vector recipe (fill/stroke/radius) or an `image` from the
  theme folder (fit/tile);
- `indicator` — `cap` (fader: a cap rect at the value position) or `pointer`
  (knob: a line at `angle(value)`), computed by the engine from the SAME
  normalized value the base widget uses, clamped 0..1;
- `hide_base_indicator: bool` — **RETIRED v900 (superseded by v392 `replace`;
  parsed, ignored, one deprecation diag).** Original v331 intent: suppress the base fill/handle ONLY when an
  indicator is present. Numeric/dB readouts are NEVER suppressible: a skin
  may replace how a value LOOKS on the control, never that it is readable.

**Knob decision: paint-only re-skin of the existing slider.** The drag axis
stays linear-vertical; the knob visual is a round face with a pointer at
`angle(value)`. *User-visible tradeoff, stated:* a true rotary drag (angle
delta, wrap-around, fine mode) would feel more console-like, but it is a new
gesture class — a new input contract, wrap/fine semantics, and a hit geometry
that must stay stable under the fixed-interactables law — and law 5 says new
resizable/gesture surfaces join an existing family, not a fresh one. The
brief asks for *textures* ("knobs and/or sliders with analog-looking
textures"), which paint satisfies; rotation is conveyed by the pointer. True
rotary drag = a future opt-in token (`skins.knob.interaction: "rotary"`) with
its own card IF the user asks — deferred by decision, not by capability.

**LED / toggle skins** bind indicator color to existing state
(`$vm.track[i].rec_arm` etc.) — honest because real state drives the lamp;
adjacent data-palette elements keep their fixed colors (§ 11.8).

### 11.5 Safety + budget (card item 5)

Caps are WORK limits, deterministic — the D5 philosophy:

- ≤ **256** overlay elements per theme; ≤ **64** primitives per element;
  ≤ **256** expression nodes per element binding (existing evaluator, depth
  ≤ 16); overlay block total ≤ **1024** primitives.
- **Images:** PNG only — the `image` crate with its `png` feature is ALREADY
  a runtime dependency (bundled-icon decode, `Cargo.toml`), so this adds
  ZERO new crates on both OS builds. ≤ 512 KiB per file, ≤ 2048×2048 px,
  ≤ 4 MiB total DECODED per theme (charged as w*h*4 RGBA bytes per image,
  v1019 — the compressed file length never counts against the cap); read
  ONLY from `<themes dir>/<active-id>/`
  (a theme-scoped subfolder: the scanner ignores subdirectories, the asset
  loader reads the ACTIVE theme's own folder only, file names
  `[a-z0-9_.-]{1,64}` with no `..`, size-capped reads; decode failure
  degrades to flat fill + warning diag). JPEG is not in v1 (enabling the
  crate's `jpeg` feature is a one-word change, not a new crate — an engine
  decision, not a dependency one).
- **Per-frame cost:** the pass is O(elements × primitives); budget
  **≤ 2 ms/frame at 64 tracks** (§ 11.9 measures; the engine card pins the
  cap). The overlay pass NEVER calls `request_repaint`: the v251 law
  (event-driven wakes + 1 s idle backstop) and the v269 law (focused window
  = 20 ms tier always) are untouched — an idle UI stays on the backstop tier
  painting the same static snapshot, and meter-driven repaint already exists
  while `scene_live` (the VU needle inherits it and adds no wake).
- **Law-8 floor:** text-carrying primitives (scribble strips) are checked
  ≥ 3:1 at resolve time against the resolved surface they sit on — the
  existing floor machinery. Decorative strokes (cables, textures, cheeks) are
  exempt like hairlines, BUT an exemption is not a licence to hide meaning:
  an overlay may never be the SOLE carrier of routing/state information —
  the SC badge, route rows, meters and numeric readouts stay authoritative
  and are never suppressed by an overlay.
- **Protected surfaces:** the shipped name check rejects an element at
  resolve (`overlay anchored to protected surface "topbar.status"`). The
  L2 visual requirement is separate: foreground decoration must not
  obscure protected base text or controls. That requires excluding their
  geometry from the actual paint footprint; the app does not enforce it
  today (see § 11.11 item 5). Paint-only means clicks still reach the base
  widgets, not that those widgets remain visible.
- **D5 failure-table extension (rows 16–22 of § 3.3):**

| # | Failure | Detection | Response | Surfaced |
| --- | --- | --- | --- | --- |
| 16 | overlay budget exceeded (elements / primitives / nodes) | resolver | overlay BLOCK rejected; tokens+skins survive | `overlay budget exceeded: 257 > 256 elements` (error) |
| 17 | unknown anchor surface name | resolver | element dropped | `overlay element "c1": unknown anchor "mixer.colun"` (warning) |
| 18 | anchor surface hidden (T2 flag) or absent this frame | paint | element dropped this frame | `overlay element "c1": anchor "mixer.strip_readout" is hidden` (warning, once per reload) |
| 19 | anchor on a protected surface | resolver | element rejected | `overlay anchored to protected surface "topbar.status"` (warning) |
| 20 | image missing / oversize / decode failure | asset load | flat-fill fallback | `overlay image "wood.png": decode failed — flat fill` (warning) |
| 21 | text primitive below the floor | resolver floor | element rejected | `overlay text ratio 2.10 < 3.00 vs panel_fill` (warning) |
| 22 | panic inside the overlay pass | `catch_unwind` | pass skipped this frame, app continues | `internal error painting overlays` (error + stderr) |

Every failure falls back to the built-in decoration and echoes through the
STATUS strip — NOT through a Settings list: card `t_ee4574f7` (v323, PR #319)
retired the Settings theme-issues list, so the status echo is the only
diagnostic surface T4 may use (§ D5 amendment).

### 11.6 Back-compat + reconciliation with `scale_interactables` (card item 6)

- **`"slooper-theme": 1` files keep loading byte-identically.** `overlay` and
  `skins` are ADDITIVE top-level keys; absent = today's behavior bit for
  bit. **No ABI bump** — D7's rule ("adding tokens/surfaces/functions = no
  bump") covers this exactly. An older build meeting a T4 file warns on the
  keys it does not know and ignores them — the EXACT text is the existing
  unknown-key warning, `unknown key "overlay"` / `unknown key "skins"`
  (theme loads, tokens apply, decoration absent). No new error text exists
  for a too-old build because none is needed; a major bump is warranted only
  if a meaning changes or a key is removed — stated so nobody "helpfully"
  bumps the ABI for additive data.
- **Reconciliation with `layout.scale_interactables`** (card
  `t_ef7c20a4`, same schema, same loader pass): both are additive top-level
  keys validated in ONE loader pass; overlays anchor to LIVE recorded rects
  (the `MixGeom` family), never to theme-computed geometry, so decoration
  follows the fixed-interactables law automatically in EITHER mode the theme
  picks. The series manifest sequences `t_943c0c14` AFTER `t_ef7c20a4`; if
  the order ever inverts, the registry records whatever rects the base
  layout paints — zero overlay rework either way. There is no ordering
  coupling in the schema itself.

### 11.7 The analog theme's needs (card item 7)

Derived from the user's words; each row carries the required verdict form
("deliverable by <mechanism> because <reason>" / "needs <extra>"):

| # | Need | Tier | Verdict |
| --- | --- | --- | --- |
| 1 | Sidechain patch wires between strips, from the REAL SC/route edges, incl. cable sag/bezier + plug ends | **MUST** | **Deliverable by L2 canvas overlays (§ 11.2) because** `edges[]` carries the real engine topology (`sc_send` masks, § 11.3) and `bezier` + `circle`/`arc` primitives draw sag and plug ends between two anchor points; spike § 11.9 proves it end-to-end. Needs nothing beyond engine card `t_943c0c14`. |
| 2 | Sliders/faders with analog-looking textures | **MUST** | **Deliverable by `skins.fader` (§ 11.4) because** the chrome zone takes an image or vector groove and `indicator: cap` rides the base slider's own normalized value; hit-test, range and keyboard stay in the base widget. |
| 3 | Knobs with analog-looking textures | **MUST** | **Deliverable by `skins.knob` as a paint-only re-skin of the slider (§ 11.4) because** the brief asks for texture; the pointer at `angle(value)` conveys rotation while drag stays linear. True rotary drag **needs extra** (a new gesture contract + its own card) — deferred by decision, not by capability. |
| 4 | Mixer-board look: channel-strip cheeks | STRETCH | **Deliverable by L1 `rect`/`line` primitives anchored to `mixer.column[t]` (§ 11.2) because** cheeks are decoration beside the column, clipped to it; vector wood tones or PNG. |
| 5 | Mixer-board look: scribble-strip labels | STRETCH | **Deliverable by a `text` primitive with `source: "anchor"` (§ 11.3 label rule) because** the engine copies the strip's own painted label at paint time; names never enter the view-model. |
| 6 | Toggle/switch and LED-lamp skins | STRETCH | **Deliverable by `skins.toggle` / `skins.led` with state bindings (§ 11.4) because** the mute/solo/rec-arm bools are in the VM and the indicator color is driven by real state. |
| 7 | Optional VU needle on MASTER OUT as a decoration of the existing meter (never replacing the numeric readouts) | STRETCH | **Deliverable by an L1 needle (`line`/bezier) anchored to `master.meter` because** the VM carries the published master level (§ 11.3); the needle reads the SAME value the numeric readout shows and never replaces it (readouts stay authoritative + protected). Honesty per § 11.8. |
| 8 | Panel textures | STRETCH | **Deliverable by L1 image fills on named panel rects (§ 11.5 assets) because** assets are theme-scoped PNGs with the flat-fill fallback. |

**Out of reach in T4 v1 (stated, not hidden):** animated cables (the grammar
has no time — static sag per edge; animation would be a NEW additive
expression function, a future decision); rotary drag (row 3); per-instance
skin targets (kind-level v1); procedural texture synthesis (images or vector
primitives only).

### 11.8 Doctrine reading + palette honesty + Windows parity (card item 8)

- **Law 1 (paint-only):** overlays and skins ONLY paint. No control moves,
  resizes or re-parents; anchors follow painted rects (including whichever
  fixed-interactables mode ships). The single structure-adjacent act —
  suppressing the base indicator — is bounded (§ 11.4) and never touches
  readouts.
- **Law 5 (gesture families):** no new resizable surface; the rotary deferral
  keeps this true.
- **Law 6 (shared renderers):** skins hook the law-6 homes
  (`fxgui::param_row`, mix-column/strip/master fader paint seams) — one seam
  per control kind; stock and themed paint through ONE renderer.
- **Law 7 (kit single source):** overlay/skin colors come from the theme's
  resolved palette/vars through the existing expression machinery; the anchor
  registry EXTENDS `MixGeom`'s single home; no new chrome constants, no
  second geometry source.
- **Law 8 (3:1 floor):** applies to every text-carrying overlay primitive at
  resolve time; exemptions (cables, textures, cheeks) are stated, and the
  "never the sole carrier of meaning" rule keeps exempt decoration honest.
- **Law 9 (frozen rosters):** the new budget constants (256/64/256/512/1024,
  4 MiB, 2 ms …) each get ONE `GEOM_BASE` row with a justification comment
  in the engine commit (the D3 pattern); `COLOR_BASE` gains ZERO rows —
  overlay colors are theme-supplied/computed, painted through
  `Color32::from_rgba_unmultiplied` at runtime.
- **Law 10 (pins in the same commit):** the engine card ships every
  user-visible behavior with its `vNN_` pins in the same commit (§ 11.10
  item 9). This card is docs-only; the AC waives pins HERE — the waiver is
  recorded, not exercised.
- **Data palettes stay fixed (THEMING.md "Not themable"):** an overlay may
  DRAW over a data-palette surface but never recolor it. The analog theme's
  "VU" stays honest three ways: (1) the needle angle reads the SAME published
  master level the numeric readout uses — one source, no hidden smoothing
  beyond what the meter already applies; (2) the meter's own `METER_*` bars
  keep their fixed colors underneath; (3) the needle decorates the meter
  FACE — readouts are never replaced or suppressed.
- **Windows parity:** the mechanism is pure Rust + egui painters + the
  already-linked `image` (png) crate — zero unix-only deps, zero new crates.
  The spike (§ 11.9) proves it on Linux; the engine card's CI windows-native
  FULL suite (MSVC) + gnullvm check is the parity arbiter per the standing
  both-OS order.

### 11.9 Spike evidence (throwaway — NEVER merged; card item 9)

Branch **`spike/t4-overlay`** off `origin/staging @ 2f01a66` — kept LOCAL on
HunterPC (worktree `~/Projects/slooper-t4`, `git branch spike/t4-overlay`)
for the engine card's reference; not a PR, never merged.

- **What it proves:** (1) a declarative JSON overlay list (serde_json — the
  same shape the `overlay` block will take) renders BEZIER PATCH CABLES
  between two mix-page columns, anchors from the LIVE `MixGeom` head rects,
  edges from REAL `Engine::set_sc_send` masks read back through
  `Engine::sc_send()`, with plug ends; (2) ONE skinned fader — a vector
  groove + cap painted over the real track-0 vertical `Slider`'s rect, cap
  position from the same `trk_vol` value the slider uses, base hit-test
  untouched; (3) the frame-time cost at 64 tracks.
- **Rig:** headless `frame()` (`ctx.run_ui` + tessellate, `src/ui.rs:43071`),
  `app.n_tracks = 64` (precedent: the 128-track pin at `:49707`),
  `app.mix_tab = true`, 8 SC edges between tracks < 64; the overlay pass runs
  at the end of `mix_page` (after the final layout allocation — the frame
  that just recorded the anchor rects) behind a spike-only bool; timing =
  `Instant` around `frame()`, warmup discarded, baseline vs overlay,
  **citest profile** (CI parity) with `RUST_TEST_THREADS=1`.
- **Numbers (two runs, 150 frames per phase, 30-frame warmup discarded;
  mean/p95/max in ms):**
  - run 1: baseline 0.702/0.853/1.114 · overlay 0.712/0.818/1.252 ·
    **delta mean +0.010 ms**;
  - run 2: baseline 0.630/0.765/0.955 · overlay 0.656/0.776/0.781 ·
    **delta mean +0.027 ms**;
  - `drawn/dropped = 7/2` on BOTH runs — 6 visible bezier cables + 1 skinned
    fader drawn, and the 2 cables whose endpoint columns scrolled off-screen
    DROPPED through the `Rect::NOTHING` anchor path (§ 11.5 row 18 exercised
    for real); the topology assert (`extract_cables == 8`, read back from
    `Engine::sc_send` after real `set_sc_send` calls) passed on both runs;
  - **verdict vs the § 11.5 budget:** worst observed delta **+0.027 ms/frame
    (≈ 27 µs)** against the **2 ms** cap at 64 tracks — ~75× headroom; the
    p95/max deltas sit inside run-to-run jitter (one run's overlay p95 came
    in BELOW baseline). The overlay's share of the frame is ~20 paint shapes
    (6× 25-point polylines + 12 plug circles + 4 skin shapes) against the
    thousands the 64-track mixer column view already paints. The mechanism is
    confirmed: declarative data → anchored beziers over REAL routing state,
    skinned slider, sub-0.03 ms at the worst track count the app allows.
- **Traps hit (for the engine card):** (1) JSON carrying `"#rrggbb"` colors
  needs `r##"…"##` — a `r#"…"#` raw string terminates at the first `"#` (the
  skill's documented trap, re-confirmed); (2) egui 0.36 `Rect` has NO
  `is_finished()` — filter recorded rects with
  `is_finite() && width() > 1.0` (covers `Rect::NOTHING` whether it lands
  degenerate or infinite).
- **Rebuild recipe:** the spike branch touches exactly two files —
  `src/ui/overlay_spike.rs` (new, ~190 lines: SPEC JSON → cable extraction
  from `sc_send` masks → cubic-bezier tessellation + plug circles on an
  `Order::Foreground` layer painter → fader groove/cap painted over
  `mix_geom.fader[0]` at the slider's own `trk_vol` value) and `src/ui.rs`
  (four seams: `mod overlay_spike;` beside `mod design_audit;`, an App field
  `t4_spike_on` + its init, the one gated call at the end of `mix_page`, one
  timing test at the tail of `mod tests`). The engine card rebuilds the real
  thing inside `src/theme/` with the full schema; the spike's code is
  deliberately minimal and is NOT the implementation.

### 11.10 Engine-card delta list (card item 10 — `t_943c0c14` implements THIS, its body is the delta)

1. **Primitives (closed set):** `rect`, `line`, `circle`, `arc`, `bezier`
   (cubic; control points = expressions over anchor geometry + optional
   static offset), `polyline` (the tessellated paint form), `text`
   (`source: "anchor"` label copy | literal), `image` (theme-folder PNG;
   fit/tile/stretch).
2. **Schema keys:** `overlay: { elements: [ { id, layer: "surface"|"canvas",
   anchors: [...], when (optional visibility expression), primitives: [...] }
   ] }` and `skins: { fader|knob|toggle|led: { chrome: {...}, indicator:
   "cap"|"pointer"|null, hide_base_indicator: bool (retired v900) } }` — additive top-level
   keys, no ABI bump (§ 11.6); `theme_schema.jsonc` gains both blocks with
   `// example:` lines (the D8 single-source rule: every key appears in the
   schema AND `docs/THEMING.md` — a pin enforces it).
3. **Bindings:** `$vm.track[i].{color,selected,mute,solo,rec_arm,fader,gain,
   pan,rect.*}`, `$vm.edges[k].{src,dst}`, `$vm.master.{level,peak,fader}`,
   `$vm.params[j].{norm,…}` — evaluated by the EXISTING expression language;
   no new functions (time/random stay out).
4. **Validation:** § 11.5 caps + protected-anchor rejection + hidden-anchor
   drop + image rules + text floor; diags = D5 rows 16–22; echo through the
   STATUS strip (never a Settings list — `t_ee4574f7`/v323 retired it).
5. **Paint seams:** L0 inside the shared-renderer homes (`fxgui::param_row`,
   `mix_column` faders, strip fader, master fader); L1 after panel content,
   clipped to the surface rect; L2 via
   `layer_painter(LayerId::new(Order::Foreground, …))` (precedent
   `src/ui.rs:30686`); the original clip-exclusion design is still open
   (§ 11.11 item 5).
6. **Anchor registry:** extend `MixGeom` (`src/ui.rs:33635` —
   column/head/fader/gain/pan exist) with `strip[t]` (recorded in
   `mixer_strip`), `master.meter` face, `master.fader`; param-row recording
   in `fxgui::param_row` feeds `params[]`.
7. **View-model:** `OverlayVm` builder in `src/theme/` — once per frame, POD,
   caps (§ 11.3); topology getters: `sc_send` exists; the per-track route
   destination-mask getter is a new engine getter (mirroring
   `routes_all_master`).
8. **Assets:** PNG loader from `<themes>/<active-id>/`, capped, flat-fill
   fallback; the theme scanner ignores subdirectories.
9. **Pins** (the engine card claims the next free `vNN` at pickup — § 6
   rule; NOT claimed here): cable follows real SC edges (`set_sc_send` →
   cable appears/moves/disappears); skin preserves hit-test (a click at the
   skinned fader still drags the base slider, value unchanged by painting);
   cap/pointer track the value (move the fader → indicator moves, same
   normalized value); budget pins at the exact caps (N and N+1);
   protected-anchor refusal; hidden-anchor drop; decode failure → flat fill;
   no-repaint-wake source pin (the overlay pass never calls
   `request_repaint`); frame-budget pin at 64 tracks; back-compat pins (an
   ABI-1 file without overlay/skins loads byte-identically; unknown-key
   warning pins for old-build behavior); sabotage-prove each polarity (§ 6
   doctrine — concat-split needles, hand-edit the call site only).
10. **Docs:** `THEMING.md` overlay/skins sections + `theme_schema.jsonc`
    blocks + a `docs/themes/analog` worked example — engine card or the docs
    sweep card `t_17b1db96` (sequence per the series manifest).

### 11.11 Implementation amendments (v331, card `t_943c0c14` — SHIPPED)

The engine shipped with these deltas against the § 11 sketch (the design
wins on conflict; reality is recorded here so the next reader trusts the
code):

1. **Anchor bindings resolve to POINTS.** `$a[i]` carries the resolved
   anchor `Pos2` with `.x` / `.y` only (the sketch implied rect fields).
   Rect extents are available through the view-model instead:
   `$vm.track[i].<surface>.w/.h/.cx/.cy`.
2. **Master + param surfaces ship unrecorded.** The anchor table names
   `master.meter`, `master.fader` and `param.row`, but v1 records only
   `mixer.column|head|fader|gain|pan|strip` (plus param rows where the
   fx-chain editor paints them). Anchors to an unrecorded surface DROP
   per the hidden-surface rule (§ 11.6) — never a stale rect. Recording
   the master section is a follow-up.
3. **The mute flag bit ships as 0.** The VM publishes selected / solo /
   rec-arm; the mute table has no published getter yet, so bit 1 is
   reserved-false until one lands (the `SeamVars.mute` seam field has the
   same gap).
4. **`when` gates are reserved.** The expression language has no bool
   result in an overlay context (only the skin-seam context answers
   bools), so a `when` gate cannot be expressed yet — a non-bool gate
   skips the element with a diagnostic. Comparison functions are a
   follow-up to the shared language (additive; existing inputs unaffected).
5. **Geometric protection is still needed (v1207 audit); it is not shipped.**
   Row 19 rejects exact protected T2 names before the T4 anchor lookup:
   `topbar.xruns|status|transport|auto_miss` and `mixer.rows|master`.
   None of those six names appears among the eleven T4 anchors. That is
   a namespace boundary, not a spatial one: `mixer.head` and `mixer.column`
   resolve over live mixer controls; `master.meter` and `master.fader`
   resolve on MASTER OUT (v338). A canvas can paint inside those footprints
   without naming `mixer.rows` or `mixer.master`. Popup/window yield is a
   separate stacking rule; it does not protect docked base controls or
   controls in the canvas's own mixer window.

   `App` passes `protected: &[]`. The painter's dormant hook drops a canvas
   iteration whose anchor-rect union intersects a supplied rect rather than
   subtracting that rect. The `v1207_overlay_protected_rect_probe` shows
   this with a legal `mixer.head` anchor; the separate v331 resolver pin
   only proves name rejection. Wiring the existing hook as-is would not
   establish the invariant: `clip: "mixer.view"` permits paint outside that
   union, and treating whole mixer/master panels as protected would also
   reject intended decoration in gaps and on dedicated decorative faces.
   A follow-up needs frame-local footprints for the base information and
   controls that must stay legible, exclusion against the effective L2
   paint (including the viewport override), and a real-frame pin showing
   both a protected control spared and adjacent decoration still visible.
   This audit changes no paint behavior.
6. **Skin seams wired in v1:** `fader` (mix-column vol + gain) and
   `knob` (fx-chain param rows). `toggle` / `led` schemas validate and
   resolve; their seams land with the analog-theme card.
7. **Budget semantics confirmed:** a budget violation (elements / prims
   per element / total prims / binding nodes) rejects the WHOLE overlay
   block; a malformed BINDING or unknown anchor drops only its element.
   The frame-budget tripwire uses `FRAME_BUDGET_MS = 2.0` at the max
   load (64 tracks, 1024 prims).
8. **The pass is the LAST step of `ui_root`** and never calls
   `request_repaint` (v251/v269 paint-tier law; the source pin
   `v331_overlay_no_repaint_wake` owns it, concat-split needles).

### 11.12 Analog-theme amendments (v338, card `t_1403f4be` — SHIPPED)

The analog theme is the first bundled theme on the T4 engine. Its card
needed six engine deltas; all are ADDITIVE (a theme without them behaves
exactly as before — the v331 back-compat pins stay green):

1. **`sel(cond, a, b)`** — the bool-consuming selector (expr language).
   § 11.11.4 reserved "comparison functions" as a follow-up; this is the
   minimal form the state-driven lamp plates need. A non-bool condition
   is an error; existing inputs are unaffected (the name was unknown).
2. **`for: "tracks"` iteration** — one element iteration per VM track.
   `$track` binds the index (anchor track bindings ride it), `$track.<field>`
   binds any VmTrack field — the SAME table `$vm.track[i]` reads. The
   design's per-track decoration family (§ 11.7 rows 4–5: cheeks, scribble
   strips) needs it; v1 shipped only Once/Edges. `$track.*` bindings gate
   the snapshot build exactly like `$vm.*` (needs_vm).
3. **The mute bit rides real state** — VM flags bit1 + `SeamVars.mute`
   come from `!Engine::track_on(i)`, the getter the mixer's mute button
   already reads. § 11.11.3's "no published getter" gap is CLOSED.
4. **Master anchors recorded** — `master.meter` (the meter face rect) +
   `master.fader` join the registry at paint time (§ 11.11.2 follow-up;
   the fields + anchor plumbing shipped in v331, the recording is new).
   Unrecorded-when-closed = the hidden-surface drop, unchanged.
5. **Seam sites completed** (the § 11.11.6 handoff): `fader` joins the
   dock-strip vol/gain/pan sliders (`level_row`), the mix-column pan
   slider and the master fader (the design § 11.4 homes); `toggle` lands
   on the strip + column mute/solo buttons; `led` on the strip + column
   REC/STOP lamp. `skin_seam` returns whether a chrome landed; the
   toggle/led sites re-paint the base label over the plate (`skin_text` —
   the L0 intent: the label rides the plate, never hides under it).
6. **Per-control seam state** — a toggle/led seam answers ONLY its own
   control's state (the call sites zero the rest): kind-level skins plus
   overlapping track states (a muted AND soloed track) would otherwise
   cross-talk one button's plate into another's state.

The theme itself ships bundled (`BUNDLED` + `RESERVED_IDS`, vector-only
textures per § 11.1's sufficiency verdict — PNG assets need a disk theme
folder). Out of reach per the design and recorded in
`docs/themes/analog.md`: rack-ear window frames (no window-frame anchor
in v1), transport tape (no transport anchor), strip-slider tick scales
(the strip's level sliders carry no anchor rects), bundled PNG textures,
skinned-control hover fill (the chrome covers it; tooltip + cursor +
value feedback stay).

### 11.13 Patch-cable amendments (v358, card `t_4fd7b076` — SHIPPED)

ANALOG-2 draws the routing table as patch cables with the bundled analog
theme. **Interactivity decision (the card's gate): NONE** — § 11.2 ships
overlays non-interactive and DEFERS the `on: { click }` contract, so cables
are decoration; the Route/SC popups remain the one edit path.
**v387 amendment (2026-12-13, user request — card `t_b470fb82`):** the user
asked to create routes / sidechains by DRAGGING a cable between jacks. That
overrules "popups are the one edit path" for the analog theme, NOT the
overlay contract: the engine still allocates no widget and still defers
`on: { click }`. The drag is App-side hit-testing over the recorded jack
rects with a Foreground rubber-band painter; writes ride the existing
Route/SC seams. Engine deltas
(all additive — a theme without them behaves exactly as before):

1. **`for: "cables"`** — one iteration per routing edge EXCEPT the
   normalled master routes (every track reaches the master by default; a
   wire per track is noise). Binds `$src/$dst/$kind` plus the cable family
   `$is_sc/$is_slot/$is_route`, `$hot` (either end's track selected or
   under the pointer), `$dense`, `$show` (= not dense or hot).
2. **Edge kinds** — `EDGE_KIND_ROUTE = 3` splits track→track routes off
   the master kind (v331 filed both under Master); `EDGE_KIND_SLOT` is now
   emitted from the per-effect SC picks (`sc_slot_listeners`, the same read
   the SC badge uses).
3. **Jack anchors** — `mixer.strip_jack` / `mixer.column_jack`, recorded by
   the mixer at paint time for EVERY track incl. scrolled-away ones (the
   virtual layout position), so a cable to an off-screen end still runs to
   the viewport edge. Paint-only plates; no widget lives there.
4. **`clip: "mixer.view"`** — an element clip key (the mixer viewport,
   recorded per frame) replacing the anchor-union clip: a sag loop bulges
   outside its two jack rects.
5. **Bezier `width` is a binding**; `and()/or()/not()` bool combinators
   (the language still has no bool literals / comparisons); VM flag bit 4 =
   hover; `OverlayVm.dense` + `CABLE_DENSE_CAP = 32`.
6. **L2 yields to popups** — the Foreground canvas shares an order with
   egui popups, so the pass skips L2 while any popup is open (the Route/SC
   menus are the authoritative editor; a cable must not sit on top).

Density fallback: above 32 cables only HOT cables draw (selected/hovered).
Measured 0.29 ms (32 cables, all hot) / 0.68 ms (128 edges, all hot) per
pass at 64 tracks vs the 2 ms budget (`v358_cables_density_fallback_and_budget`).

