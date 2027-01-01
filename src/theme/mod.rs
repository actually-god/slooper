//! THEME-2 (card t_f90cff4d): the custom-theme engine — the backend
//! framework behind docs/THEMING-DESIGN.md.
//!
//! A **theme** is ONE JSONC file (`<id>.theme.jsonc`) in the per-OS themes
//! folder (`crate::paths::data_dir()/themes`, override `SLOOPER_THEMES_DIR`).
//! It is pure DATA: [`resolve`] is a pure function `(bytes) → Result` that
//! touches no app state, never panics (the whole resolver runs under
//! `catch_unwind`), and is bounded by work budgets (bytes / vars / nodes /
//! depth / files), so a hostile or broken file can never brick the app — the
//! built-in variant always stays active.
//!
//! Pipeline: [`jsonc`] parse (positions on every value) → ABI/base checks →
//! var DAG (memoised, cycle-detected) → token evaluation ([`expr`]
//! expressions, clamps from [`schema::TOKENS`]) → contrast floors
//! ([`crate::kit::contrast_ratio`], law 8) → [`Resolved`].
//!
//! [`ThemeState`] is the GUI-thread seam: it snapshots the base `Style`,
//! pushes a resolved theme onto the `egui::Context` once per change, and
//! restores the snapshot when the theme is deselected — with no theme active
//! the compiled-in look is byte-identical (law 9).
//!
//! `SLOOPER_NO_THEME=1` (read once at boot) forces the built-in.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

use egui::{Color32, Context, CornerRadius, Margin, Style, TextStyle};

pub mod expr;
pub mod jsonc;
pub mod overlay;
pub mod schema;

pub use schema::Diag;

/// The ABI major this build implements (design D7: `"slooper-theme": 1`).
pub const ABI_MAJOR: i64 = 1;

/// Per-file size budget (design D5: ≤ 256 KiB).
pub const MAX_BYTES: usize = 262_144;

/// Files scanned per folder (design D5: ≤ 64).
pub const MAX_FILES: usize = 64;

/// Variables per theme (design D5: ≤ 512).
pub const MAX_VARS: usize = 512;

/// Expression nodes per theme (design D5: ≤ 4096).
pub const MAX_NODES: usize = 4096;

/// Law 8: the minimum contrast ratio a theme-supplied text/indicator tone
/// must hold against every surface it sits on.
pub const FLOOR_RATIO: f32 = 3.0;

/// Longest accepted theme id (design D7: `[a-z0-9_-]{1,32}`).
pub const ID_MAX: usize = 32;

/// Env override of the themes folder (tests; twin of SLOOPER_SYNTHS_DIR).
pub const THEMES_DIR_ENV: &str = "SLOOPER_THEMES_DIR";

/// Env kill-switch: force the built-in look at boot (design failure row 15).
pub const NO_THEME_ENV: &str = "SLOOPER_NO_THEME";

/// The id the MCP/settings surface uses for "no custom theme".
pub const BUILTIN_ID: &str = "builtin";

/// The reserved ids a theme file may never take (design D7).
pub const RESERVED_IDS: &[&str] = &["builtin", "dark", "light", "default", "minimal", "analog"];

/// A file's base variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Base {
    Dark,
    Light,
}

impl Base {
    pub fn visuals(self) -> egui::Visuals {
        match self {
            Base::Dark => crate::kit::dark_visuals(),
            Base::Light => crate::kit::light_visuals(),
        }
    }
}

/// A supplied token's evaluated value.
#[derive(Clone, Debug, PartialEq)]
pub enum TokenValue {
    Color([u8; 4]),
    Num(f64),
    Vec2(f64, f64),
    Bool(bool),
    Str(String),
}

/// A supplied surface value.
#[derive(Clone, Debug, PartialEq)]
pub enum SurfaceValue {
    Bool(bool),
    Str(String),
}

/// The evaluated theme: the tokens the file actually SUPPLIED, resolved and
/// validated, plus surface flags and window suggestions. Absent keys inherit
/// the base variant (so a 3-line theme is valid).
#[derive(Clone, Debug)]
pub struct Resolved {
    pub id: String,
    pub name: String,
    pub base: Base,
    /// Supplied `chrome.*` + `data.*` colors (v390) — the theme overlay on
    /// `kit::Palette` (the key prefix tells the group).
    pub chrome: BTreeMap<&'static str, [u8; 4]>,
    /// Supplied non-chrome tokens.
    pub tokens: BTreeMap<&'static str, TokenValue>,
    /// Supplied `surfaces.*` values.
    pub surfaces: BTreeMap<&'static str, SurfaceValue>,
    /// `suggest.windows` flags (explicit-apply only, never automatic).
    pub windows: BTreeMap<&'static str, bool>,
    /// Non-fatal problems (unknown keys, rejected tokens) — surfaced, never
    /// silent (law 8 / § 3.3).
    pub warnings: Vec<Diag>,
    /// v331 T4 (card t_943c0c14): the resolved `overlay` block (None =
    /// absent OR rejected whole — row 16; either way the zero-cost path).
    pub overlay: Option<overlay::OverlayDoc>,
    /// v331 T4: the resolved `skins` block (None = absent/ignored).
    pub skins: Option<overlay::SkinsDoc>,
}

/// One theme in the registry: the file on disk plus its resolve outcome.
#[derive(Clone, Debug)]
pub struct Entry {
    pub id: String,
    pub file: String,
    /// (mtime, len) at load — the hot-reload stat key (design D5).
    pub stamp: (u128, u64),
    pub name: String,
    pub valid: bool,
    pub theme: Option<Resolved>,
    /// Warnings when valid, all diagnostics when rejected — rendered with
    /// [`Diag::render`].
    pub diags: Vec<Diag>,
}

impl Entry {
    /// The first rendered diagnostic (the echo contract's `<first error>`).
    pub fn first_error(&self) -> Option<String> {
        self.diags.first().map(|d| d.render(&self.id))
    }
}

// ---------------------------------------------------------------------------
// Registry global (twin of `tune::set_packs`): the MCP choices and the
// Settings combo read a published snapshot, never the folder directly.
// ---------------------------------------------------------------------------

static ENTRIES: RwLock<Vec<Entry>> = RwLock::new(Vec::new());
static GEN: Mutex<u64> = Mutex::new(0);

/// Publish a scan result (bumps the generation the apply seam keys on).
pub fn set_registry(entries: Vec<Entry>) {
    *ENTRIES.write().unwrap_or_else(|p| p.into_inner()) = entries;
    *GEN.lock().unwrap_or_else(|p| p.into_inner()) += 1;
}

/// The published snapshot, in scan order.
pub fn registry() -> Vec<Entry> {
    ENTRIES.read().unwrap_or_else(|p| p.into_inner()).clone()
}

/// Borrow one published entry by id under the read guard: no registry
/// deep-clone (each Entry carries whole overlay/skin trees).
pub fn with_entry<R>(id: &str, f: impl FnOnce(&Entry) -> R) -> Option<R> {
    let g = ENTRIES.read().unwrap_or_else(|p| p.into_inner());
    g.iter().find(|e| e.id == id).map(f)
}

pub fn generation() -> u64 {
    *GEN.lock().unwrap_or_else(|p| p.into_inner())
}

/// The MCP/settings choices: `builtin` + every DISCOVERED id (a rejected
/// theme stays selectable so its error remains visible; picking it falls
/// back to the built-in with the stated message — design D5 "never bricks").
/// v1013 (t_2de056d2): the >MAX_FILES scan note rides the registry as an
/// EMPTY-id entry — its diagnostic is the intended surface (`echo` names it),
/// but an empty id is not a theme, so it never becomes a selectable choice
/// (else the Settings combo / palette / MCP enum show a blank row that is
/// just a second spelling of `builtin`).
pub fn choices() -> Vec<String> {
    let mut v = vec![BUILTIN_ID.to_string()];
    v.extend(
        registry()
            .into_iter()
            .filter(|e| !e.id.is_empty())
            .map(|e| e.id),
    );
    v
}

/// One-line echo for `reload themes` (v72/v76 contract). v323: this is the
/// ONLY place theme diagnostics are summarised now that the Settings list is
/// gone — the first REJECTION wins; with none, the first WARNING of a valid
/// theme is named, so a warning theme is never silent. Both render as
/// `theme "<id>": <file>:<line>:<col>: <msg>`.
pub fn echo(entries: &[Entry]) -> String {
    let ok = entries.iter().filter(|e| e.valid).count();
    let bad = entries.len() - ok;
    match entries.iter().find(|e| !e.valid).and_then(|e| e.first_error()) {
        Some(err) if bad > 0 => format!("themes: {ok} valid, {bad} rejected — {err}"),
        _ => {
            let warns: usize = entries.iter().map(|e| e.diags.len()).sum();
            match entries.iter().find(|e| !e.diags.is_empty()).and_then(|e| e.first_error()) {
                Some(w) if warns > 0 => format!("themes: {ok} found, {warns} warning(s) — {w}"),
                _ => format!("themes: {ok} found"),
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Folder: seed + scan
// ---------------------------------------------------------------------------

/// `SLOOPER_THEMES_DIR` override, else `<data_dir>/themes` (design D7;
/// chained single-component joins — the W14 mixed-separator trap).
pub fn default_dir() -> PathBuf {
    if let Ok(v) = std::env::var(THEMES_DIR_ENV) {
        if !v.is_empty() {
            return PathBuf::from(v);
        }
    }
    crate::paths::data_dir().join("themes")
}

/// The author-facing contract file (design D8): the complete, commented
/// token/surface table with a worked example.
pub const SCHEMA_FILE: &str = "theme_schema.jsonc";
pub const SCHEMA_SRC: &str = include_str!("../../themes/theme_schema.jsonc");

/// The worked "hello theme" a brand-new folder gets — the minimal example
/// the resolver pins load end to end (design D8 § 8.7).
pub const EXAMPLES: &[(&str, &str)] = &[(
    "hello.theme.jsonc",
    include_str!("../../themes/hello.theme.jsonc"),
)];

/// v307 (THEME-4, card t_2e04a33a): the BUNDLED themes — compiled into the
/// binary like the bundled scripts (`fx::EXAMPLES`), listed first in every
/// published registry, resolved from the EMBEDDED copy so they work with no
/// themes folder at all and survive a deleted disk copy. (id, source). The
/// ids are in [`RESERVED_IDS`], so a user file can never shadow one.
pub const BUNDLED: &[(&str, &str)] = &[
    ("minimal", include_str!("../../themes/minimal.theme.jsonc")),
    // v338 (ANALOG-1, card t_1403f4be): the hardware-console theme — the
    // first bundled theme built on the T4 engine (overlay + skins).
    ("analog", include_str!("../../themes/analog.theme.jsonc")),
];

/// The `file` label a bundled theme's diagnostics carry (never a real path:
/// the hot-reload stat of it is `(0, 0)` = unchanged).
pub fn bundled_file(id: &str) -> String {
    format!("{id}.theme.jsonc (bundled)")
}

/// Resolve every bundled theme into registry entries (pure; no I/O).
pub fn bundled_entries() -> Vec<Entry> {
    BUNDLED
        .iter()
        .map(|(id, src)| {
            let file = bundled_file(id);
            match resolve(&file, id, src) {
                Ok(theme) => Entry {
                    id: (*id).to_string(),
                    file,
                    stamp: (0, 0),
                    name: theme.name.clone(),
                    valid: true,
                    diags: theme.warnings.clone(),
                    theme: Some(theme),
                },
                Err(diags) => Entry {
                    id: (*id).to_string(),
                    file,
                    stamp: (0, 0),
                    name: String::new(),
                    valid: false,
                    theme: None,
                    diags,
                },
            }
        })
        .collect()
}

/// Create the folder and seed the contract + worked example (the `seed_api`
/// content-compare rule: the schema is ALWAYS rewritten when stale, the
/// example is written once and then belongs to the user).
pub fn prepare(dir: &Path) {
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let p = dir.join(SCHEMA_FILE);
    match std::fs::read_to_string(&p) {
        Ok(cur) if cur == SCHEMA_SRC => {}
        Ok(cur) => {
            let _ = std::fs::write(p.with_extension("jsonc.bak"), cur.as_bytes());
            let _ = std::fs::write(&p, SCHEMA_SRC);
        }
        Err(_) => {
            let _ = std::fs::write(&p, SCHEMA_SRC);
        }
    }
    for (name, src) in EXAMPLES {
        let p = dir.join(name);
        if !p.exists() {
            let _ = std::fs::write(&p, src);
        }
    }
    // v307: the bundled themes' REFERENCE copies (design D7) — content-
    // compared like the schema (`.bak` on a stale copy). They are never
    // loaded from disk (`scan` skips their stems; the registry carries the
    // embedded copy), so an edit here changes nothing: copy it to your own id.
    for (id, src) in BUNDLED {
        let p = dir.join(format!("{id}.theme.jsonc"));
        match std::fs::read_to_string(&p) {
            Ok(cur) if cur == *src => {}
            Ok(cur) => {
                let _ = std::fs::write(p.with_extension("jsonc.bak"), cur.as_bytes());
                let _ = std::fs::write(&p, src);
            }
            Err(_) => {
                let _ = std::fs::write(&p, src);
            }
        }
    }
}

/// Scan a themes folder: ≤ [`MAX_FILES`] files, each size-capped, ids
/// validated, everything resolved. Never fails — a missing/unreadable folder
/// is zero themes (design failure row 1).
pub fn scan(dir: &Path) -> Vec<Entry> {
    let mut entries: Vec<Entry> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let rd = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(_) => return entries,
    };
    let mut files: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|x| x.to_str()) == Some("jsonc"))
        .filter(|p| {
            p.file_stem()
                .and_then(|s| s.to_str())
                .map(|s| s.ends_with(".theme"))
                .unwrap_or(false)
        })
        // v307: a bundled theme's seeded reference copy is not a user theme.
        .filter(|p| {
            let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
            let id = stem.strip_suffix(".theme").unwrap_or(stem);
            !BUNDLED.iter().any(|(b, _)| *b == id)
        })
        .collect();
    files.sort();
    let mut notes: Vec<Diag> = Vec::new();
    if files.len() > MAX_FILES {
        notes.push(Diag::new(
            &dir.display().to_string(),
            jsonc::Pos { line: 1, col: 1 },
            format!(
                "too many theme files — scanning the first {MAX_FILES} ({} ignored)",
                files.len() - MAX_FILES
            ),
        ));
        files.truncate(MAX_FILES);
    }
    for path in files {
        let e = scan_one(&path, &mut seen);
        seen.insert(e.id.clone());
        entries.push(e);
    }
    for n in notes {
        entries.push(Entry {
            id: String::new(),
            file: dir.display().to_string(),
            stamp: (0, 0),
            name: String::new(),
            valid: false,
            theme: None,
            diags: vec![n],
        });
    }
    entries
}

fn scan_one(path: &Path, seen: &mut HashSet<String>) -> Entry {
    let file = path.display().to_string();
    let at1 = || jsonc::Pos { line: 1, col: 1 };
    let reject = |id: String, msg: String| Entry {
        id,
        file: file.clone(),
        stamp: (0, 0),
        name: String::new(),
        valid: false,
        theme: None,
        diags: vec![Diag::new(&file, at1(), msg)],
    };
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_string();
    let id = stem.strip_suffix(".theme").unwrap_or(&stem).to_string();
    if !valid_id(&id) {
        let msg = format!("id \"{id}\" is not valid ([a-z0-9_-], max {ID_MAX} chars)");
        return reject(id, msg);
    }
    if RESERVED_IDS.contains(&id.as_str()) {
        let msg = format!("id \"{id}\" is reserved");
        return reject(id, msg);
    }
    if seen.contains(&id) {
        let msg = format!("id \"{id}\" is a duplicate — the first file wins");
        return reject(id, msg);
    }
    let stamp = stamp_of(path);
    let src = match read_capped(path) {
        Ok(s) => s,
        Err(msg) => return reject(id, msg),
    };
    match resolve(&file, &id, &src) {
        Ok(theme) => {
            let diags = theme.warnings.clone();
            Entry {
                id: id.clone(),
                file,
                stamp,
                name: theme.name.clone(),
                valid: true,
                theme: Some(theme),
                diags,
            }
        }
        Err(diags) => Entry {
            id,
            file,
            stamp,
            name: String::new(),
            valid: false,
            theme: None,
            diags,
        },
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= ID_MAX
        && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

/// Boot/rescan entry: prepare the folder, scan it, publish. Returns the
/// published snapshot (the caller renders [`echo`] of it).
pub fn rescan(dir: &Path) -> Vec<Entry> {
    prepare(dir);
    // v307: bundled themes lead the registry (embedded, no disk needed).
    let mut entries = bundled_entries();
    entries.extend(scan(dir));
    set_registry(entries.clone());
    entries
}

/// Read exactly one file, size-capped (design D6: `take(MAX+1)`).
fn read_capped(path: &Path) -> Result<String, String> {
    use std::io::Read;
    let meta = std::fs::metadata(path).map_err(|e| format!("cannot read file: {e}"))?;
    if !meta.is_file() {
        return Err("not a regular file".into());
    }
    let mut f = std::fs::File::open(path).map_err(|e| format!("cannot read file: {e}"))?;
    let mut buf: Vec<u8> = Vec::new();
    f.by_ref().take(MAX_BYTES as u64 + 1).read_to_end(&mut buf).map_err(|e| format!("cannot read file: {e}"))?;
    if buf.len() > MAX_BYTES {
        return Err(format!("file too large ({} > {})", buf.len(), MAX_BYTES));
    }
    String::from_utf8(buf).map_err(|_| "file is not valid UTF-8".to_string())
}

/// Hot-reload identity of a theme file: (mtime in NANOseconds, byte length).
/// Whole-second mtime made a same-length save inside the same second as the
/// last load invisible to `poll` (t_32a4b2b9); the nanosecond field keeps
/// that edit visible on any FS with sub-second timestamps.
fn stamp_of(path: &Path) -> (u128, u64) {
    std::fs::metadata(path)
        .map(|m| {
            let len = m.len();
            let mt = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            (mt, len)
        })
        .unwrap_or((0, 0))
}

// ---------------------------------------------------------------------------
// Resolve
// ---------------------------------------------------------------------------

/// Resolve one theme file's bytes. PURE + total: any failure is a `Diag`; a
/// panic inside becomes one `Diag` too (design failure row 12).
pub fn resolve(file: &str, id: &str, src: &str) -> Result<Resolved, Vec<Diag>> {
    // v379: main's panic hook aborts at panic START, before unwinding — the
    // depth marker makes it stand down so the catch below is reachable.
    let _depth = GuardDepth::enter();
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| resolve_inner(file, id, src)));
    match caught {
        Ok(r) => r,
        Err(_) => {
            eprintln!("slooper: internal error resolving theme {id:?}");
            Err(vec![Diag::new(file, jsonc::Pos { line: 1, col: 1 }, "internal error resolving theme")])
        }
    }
}

thread_local! {
    /// v355/v379: how many theme `catch_unwind` guards (the overlay paint
    /// pass, row 22; the resolver, row 12) this thread is inside.
    static GUARD_DEPTH: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// RAII depth marker for a guarded theme pass — decremented on drop, so the
/// unwind path balances.
pub(crate) struct GuardDepth;

impl GuardDepth {
    pub(crate) fn enter() -> Self {
        GUARD_DEPTH.with(|d| d.set(d.get() + 1));
        GuardDepth
    }
}

impl Drop for GuardDepth {
    fn drop(&mut self) {
        GUARD_DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
    }
}

/// True while THIS thread is inside a guarded pass (theme resolver, overlay
/// paint, or the MCP tool firewall — v830). The process panic hook (main.rs) stands down — prints,
/// but does not abort — exactly then, so the unwind reaches the
/// `catch_unwind`; every other panic keeps the v42 print-and-abort contract.
pub fn guarded() -> bool {
    GUARD_DEPTH.with(|d| d.get() > 0)
}

/// Marker prefix: a cycle error is FATAL (design § 3.3 row 8).
const CYCLE: &str = "\u{1}cycle";

/// Marker prefix: a work-budget error (nodes / depth / vars) is FATAL too
/// (design § 3.3 row 8: "var cycle / budget … theme rejected").
const BUDGET_MARK: &str = "\u{1}budget";

/// Classify a variable/expression error: `Some(message)` = FATAL (reject
/// the whole theme), `None` = token-level (warn, inherit the base value).
fn fatal_err(e: &str) -> Option<String> {
    if let Some(rest) = e.strip_prefix(CYCLE) {
        Some(format!("var cycle{rest}"))
    } else {
        e.strip_prefix(BUDGET_MARK).map(|rest| rest.trim_start().to_string())
    }
}

/// Lazy, memoised, cycle-detected variable table.
struct Vars<'a> {
    nodes: BTreeMap<&'a str, &'a jsonc::Node>,
    memo: HashMap<String, Result<expr::Value, String>>,
    visiting: Vec<String>,
}

impl<'a> Vars<'a> {
    fn get(&mut self, name: &str, budget: &mut usize) -> Result<expr::Value, String> {
        if let Some(v) = self.memo.get(name) {
            return v.clone();
        }
        if self.visiting.iter().any(|p| p == name) {
            let start = self.visiting.iter().position(|p| p == name).unwrap_or(0);
            let mut cyc: Vec<String> = self.visiting[start..].to_vec();
            cyc.push(name.to_string());
            let msg = format!("{CYCLE} {}", cyc.join(" → "));
            self.memo.insert(name.to_string(), Err(msg.clone()));
            return Err(msg);
        }
        let Some(node) = self.nodes.get(name).copied() else {
            let msg = format!("unknown variable ${name}");
            self.memo.insert(name.to_string(), Err(msg.clone()));
            return Err(msg);
        };
        self.visiting.push(name.to_string());
        let r = eval_value(&node.val, self, budget);
        self.visiting.pop();
        self.memo.insert(name.to_string(), r.clone());
        r
    }
}

/// The value of a JSONC node used as a variable body or token value:
/// literal, `$var` reference or `=expr` expression.
fn eval_value(val: &jsonc::Val, vars: &mut Vars, budget: &mut usize) -> Result<expr::Value, String> {
    match val {
        jsonc::Val::Bool(b) => Ok(expr::Value::Bool(*b)),
        jsonc::Val::Num(n) if n.is_finite() => Ok(expr::Value::Num(*n)),
        jsonc::Val::Num(_) => Err("number is not finite".into()),
        jsonc::Val::Str(s) => eval_str(s, vars, budget),
        jsonc::Val::Arr(a) if a.len() == 2 => {
            let x = eval_value(&a[0].val, vars, budget)?;
            let y = eval_value(&a[1].val, vars, budget)?;
            Ok(expr::Value::Vec2(num_of(x, "pair x")?, num_of(y, "pair y")?))
        }
        other => Err(format!("expected a value, got {}", val_kind(other))),
    }
}

fn eval_str(s: &str, vars: &mut Vars, budget: &mut usize) -> Result<expr::Value, String> {
    if let Some(rest) = s.strip_prefix('=') {
        let ex = expr::parse(rest, budget).map_err(|e| match e {
            expr::ExprErr::Msg(m) if m.contains("budget") => format!("{BUDGET_MARK} {m}"),
            expr::ExprErr::Msg(m) => m,
            expr::ExprErr::Budget => format!("{BUDGET_MARK} expression budget exceeded"),
        })?;
        return expr::eval(&ex, &mut |n| vars.get(n, budget));
    }
    if let Some(name) = s.strip_prefix('$') {
        if name.is_empty()
            || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            return Err(format!("\"{s}\" is not a valid variable reference"));
        }
        return vars.get(name, budget);
    }
    if let Some(c) = expr::parse_hex(s) {
        return Ok(expr::Value::Color(c));
    }
    // Plain strings are allowed as variable bodies only where an enum or a
    // string token reads them; elsewhere the caller rejects by type.
    Err(format!("\"{s}\" is not a number, color or expression"))
}

fn num_of(v: expr::Value, what: &str) -> Result<f64, String> {
    match v {
        expr::Value::Num(n) => Ok(n),
        o => Err(format!("{what} needs a number, got {}", o.type_name())),
    }
}

fn val_kind(v: &jsonc::Val) -> &'static str {
    match v {
        jsonc::Val::Null => "null",
        jsonc::Val::Bool(_) => "a boolean",
        jsonc::Val::Num(_) => "a number",
        jsonc::Val::Str(_) => "a string",
        jsonc::Val::Arr(_) => "an array",
        jsonc::Val::Obj(_) => "an object",
    }
}

/// One token's evaluated value, or why it was rejected.
enum Tok {
    Ok(TokenValue),
    /// Token-level rejection (warning, the base value inherits).
    Warn(String),
    /// Fatal (cycle / budget): the whole theme is rejected.
    Fatal(String),
}

/// Test-only panic injector (design § 8 item 9: a pin proves the resolver
/// hook path returns `Err` instead of unwinding into the GUI thread).
/// v355: `check` takes the context name — the resolver AND the overlay
/// paint pass (row 22's guard) ride this one-shot seam.
#[cfg(test)]
mod panic_hook {
    use std::sync::atomic::{AtomicBool, Ordering};
    static NEXT: AtomicBool = AtomicBool::new(false);
    pub(crate) fn inject() {
        NEXT.store(true, Ordering::SeqCst);
    }
    pub(crate) fn check(what: &str) {
        if NEXT.swap(false, Ordering::SeqCst) {
            panic!("injected {what} panic");
        }
    }
}

#[cfg(test)]
pub(crate) use panic_hook::inject as inject_panic;

#[cfg(not(test))]
fn resolver_panic_hook() {}

#[cfg(test)]
fn resolver_panic_hook() {
    panic_hook::check("resolver");
}

fn resolve_inner(file: &str, id: &str, src: &str) -> Result<Resolved, Vec<Diag>> {
    resolver_panic_hook();
    let mut diags: Vec<Diag> = Vec::new();
    let node = match jsonc::parse(src) {
        Ok(n) => n,
        Err(e) => return Err(vec![Diag::new(file, e.pos, e.msg)]),
    };
    let jsonc::Val::Obj(root) = &node.val else {
        return Err(vec![Diag::new(file, node.pos, format!("expected an object, got {}", node.kind()))]);
    };
    let fatal = |msg: String, pos: jsonc::Pos| -> Vec<Diag> {
        vec![Diag::new(file, pos, msg)]
    };

    // —— ABI key (required, design D7) ------------------------------
    let Some(abi) = root.iter().find(|m| m.key == "slooper-theme") else {
        return Err(fatal(
            "missing required key \"slooper-theme\": 1 (see theme_schema.jsonc)".into(),
            node.pos,
        ));
    };
    match &abi.node.val {
        jsonc::Val::Num(n) if *n == ABI_MAJOR as f64 => {}
        other => {
            let got = match other {
                jsonc::Val::Num(n) => format!("{n}"),
                v => val_kind(v).to_string(),
            };
            return Err(fatal(
                format!("needs slooper-theme ABI {got}, this build supports {ABI_MAJOR}"),
                abi.node.pos,
            ));
        }
    }

    // —— base + name -------------------------------------------------
    let base = match root.iter().find(|m| m.key == "base") {
        Some(m) => match &m.node.val {
            jsonc::Val::Str(s) if s == "dark" => Base::Dark,
            jsonc::Val::Str(s) if s == "light" => Base::Light,
            _ => {
                return Err(fatal(
                    format!("base must be \"dark\" or \"light\", got {}", m.node.kind()),
                    m.node.pos,
                ))
            }
        },
        None => Base::Dark,
    };
    let name = match root.iter().find(|m| m.key == "name") {
        Some(m) => match &m.node.val {
            jsonc::Val::Str(s) if !s.trim().is_empty() => s.clone(),
            _ => {
                diags.push(Diag::new(file, m.node.pos, "name must be a non-empty string — using the file id"));
                id.to_string()
            }
        },
        None => id.to_string(),
    };

    // —— unknown top-level keys (warning, forward compat) ------------
    for m in root {
        if !schema::TOP_KEYS.contains(&m.key.as_str()) {
            diags.push(Diag::new(file, m.key_pos, format!("unknown key \"{}\"", m.key)));
        }
    }

    // —— vars ----------------------------------------------------------
    let mut nodes: BTreeMap<&str, &jsonc::Node> = BTreeMap::new();
    if let Some(v) = root.iter().find(|m| m.key == "vars") {
        if let jsonc::Val::Obj(members) = &v.node.val {
            if members.len() > MAX_VARS {
                return Err(fatal(
                    format!("expression budget exceeded: {} vars (max {MAX_VARS})", members.len()),
                    v.node.pos,
                ));
            }
            for m in members {
                nodes.insert(m.key.as_str(), &m.node);
            }
        } else {
            diags.push(Diag::new(
                file,
                v.node.pos,
                format!("vars must be an object, got {} — ignored", v.node.kind()),
            ));
        }
    }
    let mut vars = Vars { nodes, memo: HashMap::new(), visiting: Vec::new() };
    let mut budget = MAX_NODES;
    // Evaluate every declared var once (a broken unused var is a warning,
    // not a silent hole; a cycle anywhere is fatal per design row 8).
    let var_names: Vec<&str> = vars.nodes.keys().copied().collect();
    for n in var_names {
        let name = n.to_string();
        if let Err(e) = vars.get(&name, &mut budget) {
            if let Some(m) = fatal_err(&e) {
                return Err(fatal(m, jsonc::Pos { line: 1, col: 1 }));
            }
            diags.push(Diag::new(file, jsonc::Pos { line: 1, col: 1 }, format!("var \"{name}\" is broken — {e}")));
        }
    }

    // —— token blocks ---------------------------------------------------
    let mut chrome: BTreeMap<&'static str, [u8; 4]> = BTreeMap::new();
    let mut tokens: BTreeMap<&'static str, TokenValue> = BTreeMap::new();
    let mut pos: BTreeMap<&'static str, jsonc::Pos> = BTreeMap::new();
    for block in schema::TOKEN_BLOCKS {
        let Some(b) = root.iter().find(|m| m.key == *block) else { continue };
        let jsonc::Val::Obj(members) = &b.node.val else {
            diags.push(Diag::new(
                file,
                b.node.pos,
                format!("{block} must be an object, got {} — ignored", b.node.kind()),
            ));
            continue;
        };
        for m in members {
            let key = format!("{block}.{}", m.key);
            let Some(tok) = schema::token(&key) else {
                diags.push(Diag::new(file, m.key_pos, format!("unknown key \"{key}\"")));
                continue;
            };
            match eval_token(tok, &m.node, &mut vars, &mut budget) {
                Tok::Ok(tv) => {
                    pos.insert(tok.key, m.node.pos);
                    match (tok.key, &tv) {
                        (_, TokenValue::Color(c))
                            if tok.key.starts_with("chrome.") || tok.key.starts_with("data.") =>
                        {
                            chrome.insert(tok.key, *c);
                        }
                        _ => {
                            tokens.insert(tok.key, tv);
                        }
                    }
                }
                Tok::Warn(msg) => diags.push(Diag::new(file, m.node.pos, msg)),
                Tok::Fatal(msg) => return Err(fatal(msg, m.node.pos)),
            }
        }
    }
    // top-level animation_time (the § 3.1 table lists it bare)
    if let Some(m) = root.iter().find(|m| m.key == "animation_time") {
        let Some(tok) = schema::token("animation_time") else { unreachable!() };
        match eval_token(tok, &m.node, &mut vars, &mut budget) {
            Tok::Ok(TokenValue::Num(x)) => {
                pos.insert(tok.key, m.node.pos);
                tokens.insert(tok.key, TokenValue::Num(x));
            }
            Tok::Ok(_) => diags.push(Diag::new(file, m.node.pos, "animation_time needs a number")),
            Tok::Warn(msg) => diags.push(Diag::new(file, m.node.pos, msg)),
            Tok::Fatal(msg) => return Err(fatal(msg, m.node.pos)),
        }
    }

    // —— surfaces ---------------------------------------------------------
    let mut surfaces: BTreeMap<&'static str, SurfaceValue> = BTreeMap::new();
    if let Some(s) = root.iter().find(|m| m.key == "surfaces") {
        if let jsonc::Val::Obj(members) = &s.node.val {
            for m in members {
                let Some(sur) = schema::surface(&m.key) else {
                    diags.push(Diag::new(file, m.key_pos, format!("unknown surface key \"{}\"", m.key)));
                    continue;
                };
                match (&sur.kind, &m.node.val) {
                    (schema::Kind::Bool, jsonc::Val::Bool(b)) => {
                        if !*b && sur.protect {
                            diags.push(Diag::new(file, m.node.pos, format!("{} is protected", sur.key)));
                        } else {
                            surfaces.insert(sur.key, SurfaceValue::Bool(*b));
                        }
                    }
                    (schema::Kind::Enum(opts), jsonc::Val::Str(sv)) if opts.contains(&sv.as_str()) => {
                        surfaces.insert(sur.key, SurfaceValue::Str(sv.clone()));
                    }
                    (kind, other) => diags.push(Diag::new(
                        file,
                        m.node.pos,
                        format!("{} expects {}, got {}", sur.key, kind_name(kind), val_kind(other)),
                    )),
                }
            }
        } else {
            diags.push(Diag::new(
                file,
                s.node.pos,
                format!("surfaces must be an object, got {} — ignored", s.node.kind()),
            ));
        }
    }

    // —— suggest.windows ----------------------------------------------------
    let mut windows: BTreeMap<&'static str, bool> = BTreeMap::new();
    if let Some(s) = root.iter().find(|m| m.key == "suggest") {
        if let Some(w) = s.node.get("windows") {
            if let jsonc::Val::Obj(members) = &w.val {
                for m in members {
                    let Some(wk) = schema::WINDOW_KEYS.iter().find(|k| **k == m.key) else {
                        diags.push(Diag::new(file, m.key_pos, format!("unknown window key \"{}\"", m.key)));
                        continue;
                    };
                    match &m.node.val {
                        jsonc::Val::Bool(b) => {
                            windows.insert(wk, *b);
                        }
                        other => diags.push(Diag::new(
                            file,
                            m.node.pos,
                            format!("suggest.windows.{} expects a boolean, got {}", m.key, val_kind(other)),
                        )),
                    }
                }
            } else {
                diags.push(Diag::new(
                    file,
                    w.pos,
                    format!("suggest.windows must be an object, got {} — ignored", w.kind()),
                ));
            }
        } else {
            diags.push(Diag::new(file, s.node.pos, "suggest must contain a \"windows\" object"));
        }
    }

    // —— contrast floors (law 8, design § 3.1) ------------------------------
    let mut palette = crate::kit::palette_from_chrome(&chrome);
    // Surfaces the theme supplies (else the base variant's).
    let vbase = base.visuals();
    let tok_color = |k: &str, t: &BTreeMap<&str, TokenValue>, p: &crate::kit::Palette| -> Option<Color32> {
        match t.get(k) {
            Some(TokenValue::Color(c)) => Some(expr::to_color32(*c)),
            _ => match k.strip_prefix("visuals.") {
                Some("panel_fill") => Some(vbase.panel_fill),
                Some("window_fill") => Some(vbase.window_fill),
                Some("selection_bg") => Some(vbase.selection.bg_fill),
                _ => None,
            },
        }
        .or_else(|| match k.strip_prefix("chrome.") {
            Some("accent") => Some(p.accent),
            Some("text") => Some(p.text),
            Some("muted") => Some(p.muted),
            Some("danger") => Some(p.danger),
            Some("destroy") => Some(p.destroy),
            Some("warn") => Some(p.warn),
            Some("rec_on") => Some(p.rec_on),
            Some("auto") => Some(p.auto),
            Some("caption") => Some(p.caption),
            Some("readout") => Some(p.readout),
            Some("sb_track") => Some(p.sb_track),
            Some("sb_thumb") => Some(p.sb_thumb),
            Some("sb_thumb_hi") => Some(p.sb_thumb_hi),
            _ => None,
        })
        .or_else(|| match k.strip_prefix("data.") {
            Some("spec_bed") => Some(p.spec_bed),
            Some("spec_txt") => Some(p.spec_txt),
            Some("spec_lo") => Some(p.spec_lo),
            Some("spec_mid") => Some(p.spec_mid),
            Some("spec_hi") => Some(p.spec_hi),
            Some("spec_trace") => Some(p.spec_trace),
            Some("spec_hold") => Some(p.spec_hold),
            Some("meter_bed") => Some(p.meter_bed),
            Some("meter_ok") => Some(p.meter_ok),
            Some("meter_warn") => Some(p.meter_warn),
            Some("meter_hot") => Some(p.meter_hot),
            Some("meter_hold") => Some(p.meter_hold),
            Some("meter_peak") => Some(p.meter_peak),
            _ => None,
        })
    };
    // (fg, bg) pairs from the design table § 3.1. Decorative hairlines
    // (sep/sep_soft/edge), the knob family and sb_track are exempt.
    let pairs: &[(&str, &str)] = &[
        ("chrome.accent", "visuals.panel_fill"),
        ("chrome.accent", "visuals.window_fill"),
        ("chrome.text", "visuals.panel_fill"),
        ("chrome.text", "visuals.window_fill"),
        ("chrome.muted", "visuals.panel_fill"),
        ("chrome.muted", "visuals.window_fill"),
        ("chrome.danger", "visuals.panel_fill"),
        ("chrome.danger", "visuals.window_fill"),
        ("chrome.destroy", "visuals.panel_fill"),
        ("chrome.destroy", "visuals.window_fill"),
        ("chrome.warn", "visuals.panel_fill"),
        ("chrome.warn", "visuals.window_fill"),
        ("chrome.rec_on", "visuals.panel_fill"),
        ("chrome.rec_on", "visuals.window_fill"),
        ("chrome.auto", "visuals.panel_fill"),
        ("chrome.auto", "visuals.window_fill"),
        ("chrome.caption", "visuals.panel_fill"),
        ("chrome.readout", "visuals.panel_fill"),
        ("chrome.text", "visuals.selection_bg"),
        ("chrome.muted", "visuals.selection_bg"),
        // v390 (card t_3300c7c1, S6): the data-palette floors (analog-overhaul
        // § 3.2) — every spectrum tone that carries meaning vs ITS bed AND the
        // panel; every meter band/scale tone vs the meter bed AND the panel.
        // spec_grid / meter_bed / meter_track are decorative or surfaces
        // (exempt, like the sep family). The panel pairs are checked only when
        // the THEME supplied the data tone (a built-in tone never rejects the
        // theme's own panel — see the loop).
        ("data.spec_lo", "data.spec_bed"),
        ("data.spec_mid", "data.spec_bed"),
        ("data.spec_hi", "data.spec_bed"),
        ("data.spec_trace", "data.spec_bed"),
        ("data.spec_hold", "data.spec_bed"),
        ("data.spec_txt", "data.spec_bed"),
        ("data.spec_lo", "visuals.panel_fill"),
        ("data.spec_mid", "visuals.panel_fill"),
        ("data.spec_hi", "visuals.panel_fill"),
        ("data.spec_trace", "visuals.panel_fill"),
        ("data.spec_hold", "visuals.panel_fill"),
        ("data.spec_txt", "visuals.panel_fill"),
        ("data.meter_ok", "data.meter_bed"),
        ("data.meter_warn", "data.meter_bed"),
        ("data.meter_hot", "data.meter_bed"),
        ("data.meter_hold", "data.meter_bed"),
        ("data.meter_peak", "data.meter_bed"),
        ("data.meter_ok", "visuals.panel_fill"),
        ("data.meter_warn", "visuals.panel_fill"),
        ("data.meter_hot", "visuals.panel_fill"),
        ("data.meter_hold", "visuals.panel_fill"),
        ("data.meter_peak", "visuals.panel_fill"),
    ];
    let mut loop_guard = 0;
    loop {
        loop_guard += 1;
        if loop_guard > pairs.len() * 2 + 4 {
            break;
        }
        let mut rejected: Option<(Vec<&'static str>, String)> = None;
        for (fg, bg) in pairs {
            let fg_supplied = chrome.contains_key(fg) || tokens.contains_key(*fg);
            let bg_supplied = chrome.contains_key(bg) || tokens.contains_key(*bg);
            if !fg_supplied && !bg_supplied {
                continue;
            }
            // v390: a BUILT-IN data tone never rejects a theme's panel (a
            // theme that only re-surfaces the panel keeps the stock meter).
            if fg.starts_with("data.") && !fg_supplied && bg.starts_with("visuals.") {
                continue;
            }
            let (Some(f), Some(b)) = (tok_color(fg, &tokens, &palette), tok_color(bg, &tokens, &palette)) else {
                continue;
            };
            // v1018 (card t_4c2d282a): measure the COMPOSITED pixel — a
            // translucent token (alpha() / #rrggbbaa) paints source-over
            // blended onto its surface, so the floor must judge the blend,
            // not the raw RGB of either side.
            let ratio = crate::kit::composited_contrast_ratio(f, b);
            if ratio < FLOOR_RATIO {
                // Reject the token the THEME supplied (fg first — it is the
                // one the author just wrote); the base value then inherits.
                let victim = if fg_supplied { *fg } else { *bg };
                rejected = Some((
                    vec![victim],
                    format!(
                        "ratio {:.2} < {:.2} vs {}",
                        ratio,
                        FLOOR_RATIO,
                        bg.trim_start_matches("visuals.")
                    ),
                ));
                break;
            }
        }
        // v390 (S6, § 3.2): the two STRUCTURAL data rules, judged on the
        // palette the floors left. (1) the spectrum ramp must be strictly
        // luminance-monotone (lo < mid < hi) — a theme cannot make loud look
        // quiet; every supplied stop is dropped so the built-in ramp returns.
        // (2) the keep-peaks hold trace must differ from the peak caps — two
        // layers on one hue are indistinguishable (v276 intent).
        if rejected.is_none() {
            let ramp = ["data.spec_lo", "data.spec_mid", "data.spec_hi"];
            if ramp.iter().any(|k| chrome.contains_key(k)) {
                let (a, b, c) = (
                    crate::kit::rel_luminance(palette.spec_lo),
                    crate::kit::rel_luminance(palette.spec_mid),
                    crate::kit::rel_luminance(palette.spec_hi),
                );
                if !(a < b && b < c) {
                    rejected = Some((
                        ramp.iter().copied().filter(|k| chrome.contains_key(k)).collect(),
                        format!(
                            "ramp not strictly luminance-monotone (lo {a:.3} < mid {b:.3} < hi {c:.3} required)"
                        ),
                    ));
                }
            }
        }
        if rejected.is_none()
            && (chrome.contains_key("data.spec_trace") || chrome.contains_key("data.spec_hold"))
            && palette.spec_trace == palette.spec_hold
        {
            let victim = if chrome.contains_key("data.spec_hold") { "data.spec_hold" } else { "data.spec_trace" };
            rejected = Some((vec![victim], "equals the other peak layer (trace must differ from hold)".to_string()));
        }
        match rejected {
            Some((victims, msg)) => {
                for victim in victims {
                    let p = pos.get(&victim).copied().unwrap_or(jsonc::Pos { line: 1, col: 1 });
                    diags.push(Diag::new(file, p, format!("{victim} {msg}")));
                    chrome.remove(&victim);
                    tokens.remove(&victim);
                    pos.remove(&victim);
                }
                // Rebuild the palette without the rejected tone(s).
                palette = crate::kit::palette_from_chrome(&chrome);
            }
            None => break,
        }
    }

    // —— v331 T4: the overlay + skins blocks (additive top-level keys,
    // design § 11) — resolved AFTER the floor loop so the row-21 text
    // check sees the FINAL resolved surfaces (the values the token floor
    // settled on). A budget violation kills the overlay BLOCK only (row
    // 16: "tokens+skins survive"); element-level failures drop the
    // element. Diags ride the SAME path as every other failure.
    let floor_surfaces: Vec<Color32> = ["visuals.panel_fill", "visuals.window_fill"]
        .iter()
        .filter_map(|k| tok_color(k, &tokens, &palette))
        .collect();
    let ro = overlay::resolve_blocks(file, root, &floor_surfaces);
    diags.extend(ro.diags);

    Ok(Resolved {
        id: id.to_string(),
        name,
        base,
        chrome,
        tokens,
        surfaces,
        windows,
        warnings: diags,
        overlay: ro.overlay,
        skins: ro.skins,
    })
}

fn kind_name(k: &schema::Kind) -> &'static str {
    match k {
        schema::Kind::Color => "a color",
        schema::Kind::Num(..) => "a number",
        schema::Kind::Vec2(..) => "a [x, y] pair",
        schema::Kind::Bool => "a boolean",
        schema::Kind::Enum(_) => "a string from the table",
    }
}

/// Evaluate one token node against its declared kind.
fn eval_token(
    tok: &'static schema::Token,
    node: &jsonc::Node,
    vars: &mut Vars,
    budget: &mut usize,
) -> Tok {
    let shape = schema::shape_of(&tok.kind, node);
    let v = match shape {
        schema::Shape::OrExpr | schema::Shape::Num => match &node.val {
            jsonc::Val::Str(s) => match eval_str(s, vars, budget) {
                Ok(v) => v,
                Err(e) => {
                    return match fatal_err(&e) {
                        Some(m) => Tok::Fatal(m),
                        None => Tok::Warn(e),
                    }
                }
            },
            jsonc::Val::Num(n) if shape == schema::Shape::Num && n.is_finite() => expr::Value::Num(*n),
            jsonc::Val::Num(_) => return Tok::Warn("number is not finite".into()),
            other => {
                return Tok::Warn(format!("{} expects {}, got {}", tok.key, kind_name(&tok.kind), val_kind(other)))
            }
        },
        schema::Shape::Pair => match &node.val {
            jsonc::Val::Arr(a) => {
                let x = eval_value(&a[0].val, vars, budget);
                let y = eval_value(&a[1].val, vars, budget);
                match (x, y) {
                    (Ok(x), Ok(y)) => match (num_of(x, "x"), num_of(y, "y")) {
                        (Ok(x), Ok(y)) => expr::Value::Vec2(x, y),
                        (Err(e), _) | (_, Err(e)) => return Tok::Warn(e),
                    },
                    (Err(e), _) | (_, Err(e)) => {
                        return match fatal_err(&e) {
                            Some(m) => Tok::Fatal(m),
                            None => Tok::Warn(e),
                        }
                    }
                }
            }
            other => {
                return Tok::Warn(format!(
                    "{} expects {}, got {}",
                    tok.key,
                    kind_name(&tok.kind),
                    val_kind(other)
                ))
            }
        },
        schema::Shape::Bool => match &node.val {
            jsonc::Val::Bool(b) => expr::Value::Bool(*b),
            other => {
                return Tok::Warn(format!(
                    "{} expects {}, got {}",
                    tok.key,
                    kind_name(&tok.kind),
                    val_kind(other)
                ))
            }
        },
        schema::Shape::Enum => match &node.val {
            jsonc::Val::Str(s) => expr::Value::Str(s.clone()),
            other => {
                return Tok::Warn(format!(
                    "{} expects {}, got {}",
                    tok.key,
                    kind_name(&tok.kind),
                    val_kind(other)
                ))
            }
        },
        schema::Shape::Bad => {
            return Tok::Warn(format!(
                "{} expects {}, got {}",
                tok.key,
                kind_name(&tok.kind),
                node.kind()
            ))
        }
    };
    // Type + range enforcement (an out-of-range value is a rejection, never
    // a silent clamp — design § 3.1).
    match (&tok.kind, &v) {
        (schema::Kind::Color, expr::Value::Color(c)) => Tok::Ok(TokenValue::Color(*c)),
        (schema::Kind::Num(unit, lo, hi), expr::Value::Num(n)) if n.is_finite() => {
            if n < lo || n > hi {
                Tok::Warn(format!("{} {n} outside {lo}–{hi} {unit}", tok.key))
            } else {
                Tok::Ok(TokenValue::Num(*n))
            }
        }
        (schema::Kind::Vec2(unit, lo, hi), expr::Value::Vec2(x, y)) if x.is_finite() && y.is_finite() => {
            if x < lo || x > hi || y < lo || y > hi {
                Tok::Warn(format!("{} [{x}, {y}] outside {lo}–{hi} {unit}", tok.key))
            } else {
                Tok::Ok(TokenValue::Vec2(*x, *y))
            }
        }
        (schema::Kind::Bool, expr::Value::Bool(b)) => Tok::Ok(TokenValue::Bool(*b)),
        (schema::Kind::Enum(_), expr::Value::Str(s)) => Tok::Ok(TokenValue::Str(s.clone())),
        _ => Tok::Warn(format!("{} expects {}, got {}", tok.key, kind_name(&tok.kind), v.type_name())),
    }
}

// ---------------------------------------------------------------------------
// Apply seam (design § 3.4): snapshot → patch → install, restore on change.
// ---------------------------------------------------------------------------

/// Push a resolved theme onto a style (the apply half of the seam; the
/// caller owns the snapshot/restore protocol). Design § 8 item 4.
pub fn apply(style: &mut Style, theme: &Resolved) {
    style.visuals = theme.base.visuals();
    for (k, v) in &theme.tokens {
        patch_style(style, k, v);
    }
    // chrome tokens that also live on the Style (design § 3.1).
    if let Some(c) = theme.chrome.get("chrome.text") {
        style.visuals.widgets.noninteractive.fg_stroke.color = expr::to_color32(*c);
    }
    if let Some(c) = theme.chrome.get("chrome.muted") {
        style.visuals.weak_text_color = Some(expr::to_color32(*c));
    }
}

/// One token onto the style. Floats are clamped here too (design D5: the
/// apply step never lets egui see a NaN/negative size).
fn patch_style(style: &mut Style, key: &str, v: &TokenValue) {
    match (key, v) {
        ("visuals.panel_fill", TokenValue::Color(c)) => style.visuals.panel_fill = expr::to_color32(*c),
        ("visuals.window_fill", TokenValue::Color(c)) => style.visuals.window_fill = expr::to_color32(*c),
        ("visuals.faint_bg", TokenValue::Color(c)) => style.visuals.faint_bg_color = expr::to_color32(*c),
        ("visuals.extreme_bg", TokenValue::Color(c)) => style.visuals.extreme_bg_color = expr::to_color32(*c),
        ("visuals.selection_bg", TokenValue::Color(c)) => style.visuals.selection.bg_fill = expr::to_color32(*c),
        ("visuals.selection_stroke", TokenValue::Color(c)) => style.visuals.selection.stroke.color = expr::to_color32(*c),
        ("visuals.widget_inactive_bg", TokenValue::Color(c)) => {
            style.visuals.widgets.inactive.bg_fill = expr::to_color32(*c);
            // egui paints a Button's frame from weak_bg_fill, NOT bg_fill
            // (bg_fill reaches sliders/checkboxes): one token drives both so
            // a themed button actually follows it (v320, card t_7088e9b2).
            style.visuals.widgets.inactive.weak_bg_fill = expr::to_color32(*c);
        }
        ("visuals.widget_hover_bg", TokenValue::Color(c)) => {
            style.visuals.widgets.hovered.bg_fill = expr::to_color32(*c);
            // egui paints a Button's frame from weak_bg_fill, NOT bg_fill
            // (bg_fill reaches sliders/checkboxes): one token drives both so
            // a themed button actually follows it (v320, card t_7088e9b2).
            style.visuals.widgets.hovered.weak_bg_fill = expr::to_color32(*c);
        }
        ("visuals.widget_active_bg", TokenValue::Color(c)) => {
            style.visuals.widgets.active.bg_fill = expr::to_color32(*c);
            // egui paints a Button's frame from weak_bg_fill, NOT bg_fill
            // (bg_fill reaches sliders/checkboxes): one token drives both so
            // a themed button actually follows it (v320, card t_7088e9b2).
            style.visuals.widgets.active.weak_bg_fill = expr::to_color32(*c);
        }
        ("visuals.widget_stroke", TokenValue::Num(w)) => {
            let w = (*w as f32).clamp(0.0, 2.5);
            for wv in [
                &mut style.visuals.widgets.inactive,
                &mut style.visuals.widgets.hovered,
                &mut style.visuals.widgets.active,
                &mut style.visuals.widgets.open,
            ] {
                wv.bg_stroke.width = w;
            }
        }
        ("visuals.button_frame", TokenValue::Bool(b)) => style.visuals.button_frame = *b,
        ("visuals.striped", TokenValue::Bool(b)) => style.visuals.striped = *b,
        ("visuals.window_stroke", TokenValue::Color(c)) => style.visuals.window_stroke.color = expr::to_color32(*c),
        ("visuals.separator", TokenValue::Color(c)) => {
            style.visuals.widgets.noninteractive.bg_stroke.color = expr::to_color32(*c);
        }
        ("visuals.window_corner_radius", TokenValue::Num(r)) => {
            style.visuals.window_corner_radius = CornerRadius::same(r.clamp(0.0, 12.0) as u8);
        }
        ("visuals.menu_corner_radius", TokenValue::Num(r)) => {
            style.visuals.menu_corner_radius = CornerRadius::same(r.clamp(0.0, 12.0) as u8);
        }
        ("visuals.widget_corner_radius", TokenValue::Num(r)) => {
            let r = CornerRadius::same(r.clamp(0.0, 12.0) as u8);
            style.visuals.widgets.inactive.corner_radius = r;
            style.visuals.widgets.hovered.corner_radius = r;
            style.visuals.widgets.active.corner_radius = r;
            style.visuals.widgets.open.corner_radius = r;
        }
        ("spacing.item_spacing", TokenValue::Vec2(x, y)) => {
            // v304 FINAL clamp (design § 3.1 / § 6 Wire item 5 — the
            // layout-extremes pin owns the numbers; v30 alignment law).
            style.spacing.item_spacing = egui::vec2(x.clamp(2.0, 4.0) as f32, y.clamp(2.0, 4.0) as f32);
        }
        ("spacing.button_padding", TokenValue::Vec2(x, y)) => {
            style.spacing.button_padding = egui::vec2(x.clamp(2.0, 3.0) as f32, y.clamp(2.0, 3.0) as f32);
        }
        ("spacing.window_margin", TokenValue::Num(m)) => {
            style.spacing.window_margin = Margin::same(m.clamp(0.0, 12.0) as i8);
        }
        ("spacing.menu_margin", TokenValue::Num(m)) => {
            style.spacing.menu_margin = Margin::same(m.clamp(0.0, 12.0) as i8);
        }
        ("spacing.indent", TokenValue::Num(m)) => {
            style.spacing.indent = m.clamp(0.0, 24.0) as f32;
        }
        ("text.scale", TokenValue::Num(k)) => {
            let k = k.clamp(0.9, 1.05) as f32;
            for f in style.text_styles.values_mut() {
                f.size *= k;
            }
        }
        ("text.mono_scale", TokenValue::Num(k)) => {
            if let Some(f) = style.text_styles.get_mut(&TextStyle::Monospace) {
                f.size *= k.clamp(0.9, 1.05) as f32;
            }
        }
        ("animation_time", TokenValue::Num(t)) => {
            style.animation_time = t.clamp(0.0, 0.5) as f32;
        }
        _ => {}
    }
}

/// `SLOOPER_NO_THEME=1` (or `true`) forces the built-in look; read ONCE
/// at boot (design failure row 15).
pub fn no_theme_env() -> bool {
    std::env::var(NO_THEME_ENV)
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
}

// ---------------------------------------------------------------------------
// Active-theme read side (THEME-3, card t_fdd2a34f): the installed theme's
// T2 surface flags + `suggest.windows` + identity. Same writer rule as
// `kit::active_palette` — painters READ, only [`ThemeState::sync`] WRITES —
// so with no theme every reader answers the built-in default (law 9: the
// compiled-in look stays byte-identical). Surfaces resolve into
// [`Resolved::surfaces`]; painters read them through the readers below
// (`surface_bool`); `suggest.windows` stays EXPLICIT-apply only (design § 3.2: a theme never
// rearranges windows by itself).
// ---------------------------------------------------------------------------

/// The installed theme's identity + the two read-side maps the UI consumes.
#[derive(Clone)]
pub struct ActiveTheme {
    pub id: String,
    pub base: Base,
    pub surfaces: BTreeMap<&'static str, SurfaceValue>,
    pub windows: BTreeMap<&'static str, bool>,
    /// v327 (card t_ef7c20a4): the `layout.scale_interactables` opt-in —
    /// true restores the pre-v327 proportional mixer geometry.
    pub scale_interactables: bool,
    /// v331 T4 (card t_943c0c14): the resolved custom-element layer.
    /// `Arc` so the per-frame read side clones a pointer, never the doc.
    pub overlay: Option<Arc<overlay::OverlayDoc>>,
    pub skins: Option<Arc<overlay::SkinsDoc>>,
    /// v330 (card t_61687f01): the `tint.track_alpha` explicit whole-track
    /// wash — None (built-in + pre-v330 themes) lets the built-in per-(base,
    /// surface) constants in ui.rs rule.
    pub track_tint_alpha: Option<f64>,
}

thread_local! {
    static ACTIVE_THEME: std::cell::RefCell<Option<ActiveTheme>> =
        const { std::cell::RefCell::new(None) };
}

/// Install (`Some`) or clear (`None`) the active theme read side. Called by
/// the apply seam ([`ThemeState::sync`]) only.
pub(crate) fn set_active_theme(t: Option<ActiveTheme>) {
    ACTIVE_THEME.with(|a| *a.borrow_mut() = t);
}

/// Does this frame need to collect the base paint footprints for L2?
pub(crate) fn overlay_has_canvas() -> bool {
    ACTIVE_THEME.with(|a| {
        a.borrow().as_ref().and_then(|t| t.overlay.as_ref()).is_some_and(|doc| {
            doc.elements.iter().any(|el| el.layer == overlay::Layer::Canvas)
        })
    })
}

/// The installed theme's id (None = built-in / `SLOOPER_NO_THEME`).
pub fn active_id() -> Option<String> {
    ACTIVE_THEME.with(|a| a.borrow().as_ref().map(|t| t.id.clone()))
}

/// The installed theme's effective base variant — the Settings combo shows it
/// disabled while a theme is active (design D4: the user's `theme` config
/// value is never overwritten, so deselecting restores it).
pub fn active_base() -> Option<Base> {
    ACTIVE_THEME.with(|a| a.borrow().as_ref().map(|t| t.base))
}

/// A T2 surface bool; `default` IS the built-in behavior (shown).
pub fn surface_bool(key: &str, default: bool) -> bool {
    ACTIVE_THEME.with(|a| match a.borrow().as_ref() {
        Some(t) => match t.surfaces.get(key) {
            Some(SurfaceValue::Bool(b)) => *b,
            _ => default,
        },
        None => default,
    })
}

/// A T2 surface enum value as the theme wrote it (None = unset → built-in).
pub fn surface_str(key: &str) -> Option<String> {
    ACTIVE_THEME.with(|a| match a.borrow().as_ref() {
        Some(t) => match t.surfaces.get(key) {
            Some(SurfaceValue::Str(s)) => Some(s.clone()),
            _ => None,
        },
        None => None,
    })
}

/// v327 (card t_ef7c20a4) FIXED-INTERACTABLES opt-in: the active theme's
/// `layout.scale_interactables` flag. `false` — the built-in AND the bundled
/// minimal theme — is the law: every mixer control keeps a constant size at
/// a constant position while a track/dock/page resizes (only the blank
/// flexes). `true` restores the pre-v327 proportional law (strip rows,
/// mix-page faders and slider widths scale with their container) for a theme
/// that asks for it. Absent/invalid → `false` (the validate-fall-back
/// contract: a non-bool value is a resolve-time WARNING, the token never
/// lands in [`Resolved::tokens`]).
pub fn scale_interactables() -> bool {
    ACTIVE_THEME.with(|a| {
        a.borrow()
            .as_ref()
            .map(|t| t.scale_interactables)
            .unwrap_or(false)
    })
}

/// v331 T4: the active theme's resolved overlay doc (None = no block /
/// built-in — the zero-cost path). Clones the Arc, never the doc.
pub fn active_overlay() -> Option<Arc<overlay::OverlayDoc>> {
    ACTIVE_THEME.with(|a| a.borrow().as_ref().and_then(|t| t.overlay.clone()))
}

/// v331 T4: the active theme's resolved skins doc (None = no block).
pub fn active_skins() -> Option<Arc<overlay::SkinsDoc>> {
    ACTIVE_THEME.with(|a| a.borrow().as_ref().and_then(|t| t.skins.clone()))
}

/// v397 (ANALOG-S7): the engine toggles the active theme's `skins.<kind>`
/// (`spectrum` | `meter`) requests — `mask: "ladder"` / `trace: "phosphor"`.
/// Default (no theme, no skin, built-in) = both off. Read ONCE per painter
/// call; a thread-local borrow, no clone, no allocation (the v163
/// paint-path law).
pub fn data_fx(kind: &str) -> overlay::DataFx {
    ACTIVE_THEME.with(|a| {
        a.borrow()
            .as_ref()
            .and_then(|t| t.skins.as_ref())
            .and_then(|d| d.get(kind))
            .map(|s| overlay::DataFx { ladder: s.mask_ladder, phosphor: s.trace_phosphor })
            .unwrap_or_default()
    })
}

/// v330 (card t_61687f01): the active theme's `tint.track_alpha` explicit
/// whole-track wash. `None` — the built-in base pair AND every pre-v330
/// theme — lets the built-in per-(base, surface) constants in ui.rs rule;
/// a theme that supplies it (the bundled minimal theme does, quieter) owns
/// the wash for every tinted surface. Absent/invalid → `None` (the
/// validate-fall-back contract: a non-number is a resolve-time WARNING, the
/// token never lands in [`Resolved::tokens`]). The ONE reader the painter
/// consumes — no theme-id branch anywhere in ui.rs (the v307 law).
pub fn track_tint_alpha() -> Option<f32> {
    ACTIVE_THEME.with(|a| {
        a.borrow()
            .as_ref()
            .and_then(|t| t.track_tint_alpha)
            .map(|v| v as f32)
    })
}

/// The active theme's `suggest.windows` flags — the Settings apply button is
/// the ONE consumer (explicit apply, design § 3.2).
pub fn active_windows() -> BTreeMap<&'static str, bool> {
    ACTIVE_THEME.with(|a| {
        a.borrow()
            .as_ref()
            .map(|t| t.windows.clone())
            .unwrap_or_default()
    })
}

/// The GUI-thread theme seam. Owns the base `Style` snapshot, the installed
/// palette and the change key; `sync` is the ONE place that pushes Visuals
/// (design § 3.4 apply-seam row). With no theme active the built-in path
/// runs byte-for-byte: `set_visuals(light_visuals() | Visuals::dark())`.
#[derive(Default)]
pub struct ThemeState {
    key: Option<(bool, String, u64)>,
    applied: Option<String>,
    base: Option<Style>,
    no_theme: bool,
    last_poll: Option<(std::time::Instant, (u128, u64))>,
}

impl ThemeState {
    /// Boot constructor honouring the `SLOOPER_NO_THEME` kill-switch.
    pub fn with_no_theme(v: bool) -> Self {
        ThemeState { no_theme: v, ..Default::default() }
    }

    /// Apply (or restore) iff the key changed. Returns the status echo the
    /// caller shows (design D5: the active theme's unavailable message).
    pub fn sync(&mut self, ctx: &Context, light: bool, ui_theme: &str) -> Option<String> {
        let gen = crate::theme::generation();
        let id = if self.no_theme { "" } else { ui_theme.trim() };
        let builtin = id.is_empty() || id == crate::theme::BUILTIN_ID;
        let key = (light, id.to_string(), gen);
        if self.key.as_ref() == Some(&key) {
            return None;
        }
        if self.key.replace(key).is_none() {
            // First sync of this context: the base every theme scales.
            ctx.all_styles_mut(crate::kit::default_text_sizes);
        }
        if builtin {
            set_active_theme(None);
            if self.applied.take().is_some() {
                if let Some(base) = self.base.take() {
                    ctx.set_global_style(base);
                }
                crate::kit::set_active_palette(None);
            }
            ctx.set_visuals(if light { crate::kit::light_visuals() } else { crate::kit::dark_visuals() });
            return None;
        }
        let entry = crate::theme::with_entry(id, Entry::clone);
        match entry {
            Some(e) if e.valid => {
                let theme = e.theme.clone().expect("valid entry has a theme");
                if self.base.is_none() {
                    self.base = Some((*ctx.global_style()).clone());
                }
                let base = self.base.clone().expect("just set");
                let mut style = base.clone();
                apply(&mut style, &theme);
                ctx.set_global_style(style);
                crate::kit::set_active_palette(Some((
                    crate::kit::palette_from_chrome(&theme.chrome),
                    theme.chrome.keys().copied().collect(),
                )));
                set_active_theme(Some(ActiveTheme {
                    id: theme.id.clone(),
                    base: theme.base,
                    surfaces: theme.surfaces.clone(),
                    windows: theme.windows.clone(),
                    // v327: the layout opt-in rides the SAME resolved-token
                    // map as every T1 token (an invalid value never lands
                    // here — resolve rejected it with a warning).
                    scale_interactables: matches!(
                        theme.tokens.get("layout.scale_interactables"),
                        Some(TokenValue::Bool(true))
                    ),
                    // v331 T4: the custom-element layer rides the same
                    // resolved theme (absent blocks = None = zero cost).
                    overlay: theme.overlay.clone().map(Arc::new),
                    skins: theme.skins.clone().map(Arc::new),
                    // v330: the track-tint wash rides the same map; a
                    // non-number never lands (resolve-time warning).
                    track_tint_alpha: match theme.tokens.get("tint.track_alpha") {
                        Some(TokenValue::Num(v)) => Some(*v),
                        _ => None,
                    },
                }));
                self.applied = Some(id.to_string());
                None
            }
            Some(e) => {
                // Rejected/missing active theme: built-in base, config id
                // KEPT, stated message (design D5 + failure row 13).
                set_active_theme(None);
                if self.applied.take().is_some() {
                    if let Some(base) = self.base.take() {
                        ctx.set_global_style(base);
                    }
                    crate::kit::set_active_palette(None);
                }
                ctx.set_visuals(if light { crate::kit::light_visuals() } else { crate::kit::dark_visuals() });
                Some(format!(
                    "theme \"{}\" unavailable — using built-in{}",
                    e.id,
                    e.first_error().map(|s| format!(" — {s}")).unwrap_or_default()
                ))
            }
            None => {
                set_active_theme(None);
                if self.applied.take().is_some() {
                    if let Some(base) = self.base.take() {
                        ctx.set_global_style(base);
                    }
                    crate::kit::set_active_palette(None);
                }
                ctx.set_visuals(if light { crate::kit::light_visuals() } else { crate::kit::dark_visuals() });
                Some(format!("theme \"{id}\" unavailable — using built-in"))
            }
        }
    }

    /// 1 Hz hot-reload check (design D5): has the ACTIVE file's (mtime, len)
    /// changed since load? The caller passes `now` from its paint tick — no
    /// new repaint wake is ever scheduled (v251 wake law).
    pub fn poll(&mut self, now: std::time::Instant) -> bool {
        let Some(id) = self.applied.clone() else { return false };
        if let Some((t, _)) = self.last_poll {
            if now.duration_since(t) < std::time::Duration::from_secs(1) {
                return false;
            }
        }
        let entry = crate::theme::with_entry(&id, |e| (e.file.clone(), e.stamp));
        let Some((file, e_stamp)) = entry else { return false };
        let stamp = stamp_of(Path::new(&file));
        self.last_poll = Some((now, stamp));
        if stamp != e_stamp {
            crate::theme::rescan(&crate::theme::default_dir());
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests;
