//! # paths — every base directory slooper touches, in ONE place (W2, Windows port)
//!
//! Before this module, XDG/HOME resolution was duplicated (with slightly
//! different edge-case rules!) across config.rs, fx.rs, synth.rs and
//! samples808.rs. The Windows port needs one seam to hang `%LOCALAPPDATA%` /
//! `%APPDATA%` on, so every call site now asks this module.
//!
//! Resolution order (identical on every OS, differing only in which env
//! vars feed it):
//!
//! 1. `SLOOPER_DATA_DIR` / `SLOOPER_CONFIG_DIR` — full-path override
//!    (test/CI convenience; replaces the whole app dir, wins over XDG).
//! 2. XDG vars (`XDG_DATA_HOME`, `XDG_CONFIG_HOME`, `XDG_CACHE_HOME`) on
//!    Unix; on Windows `%LOCALAPPDATA%` / `%APPDATA%`.
//! 3. Home-dir fallback (`~/.local/share`, `~/.config`, `~/.cache`;
//!    Windows: `%USERPROFILE%\AppData\{Local,Roaming}`).
//!
//! An env var set to the empty string counts as UNSET (XDG spec: invalid or
//! unset must be treated the same; the old duplicated sites disagreed about
//! this — the unified rule is the spec-correct one).
//!
//! Linux return values are byte-identical to the old per-file code:
//! `config_dir()`/`data_dir()` INCLUDE the `slooper` folder (call sites used
//! to `.join("slooper")` themselves), `cache_home()` does NOT (the synth
//! script cache lives in `<cache>/slooper-synth`, a name that predates this
//! module and stays).
//!
//! Windows: `config_dir()` = `%APPDATA%\slooper`, `data_dir()` =
//! `%LOCALAPPDATA%\slooper`. On Unix the "app data" and "config" homes
//! differ; Windows app data has no such split, and keeping config in
//! `%APPDATA%` (the roaming one) matches how most Windows DAWs ship.
//!
//! **No caching.** Every call re-reads the environment — the headless test
//! suite swaps `HOME`/`XDG_*` between tests (see `test_app`), so memoizing
//! here would silently freeze every sandboxed test onto the first value.

use std::path::{Path, PathBuf};

/// Replace a file only after all bytes have been written and synced to a
/// unique sibling. Failure leaves the old destination untouched.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_atomic_with(path, bytes, || Ok(()))
}

/// [`write_atomic`] with a seam: `before_rename` runs after the temp file
/// is fully written and synced; an Err there models a fault (ENOSPC, kill)
/// at the commit point and must leave the destination byte-identical.
pub fn write_atomic_with(
    path: &Path,
    bytes: &[u8],
    before_rename: impl FnOnce() -> std::io::Result<()>,
) -> std::io::Result<()> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let name = path.file_name().ok_or_else(|| std::io::Error::new(
        std::io::ErrorKind::InvalidInput, "destination has no filename"))?;
    let parent = path.parent().unwrap_or_else(|| Path::new(""));
    let (tmp, mut file) = loop {
        let mut tmp_name = name.to_os_string();
        tmp_name.push(format!(".tmp-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        let tmp = parent.join(tmp_name);
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp) {
            Ok(file) => break (tmp, file),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    };
    let result = file
        .write_all(bytes)
        .and_then(|()| file.sync_all())
        .and_then(|()| before_rename());
    drop(file);
    let result = result.and_then(|()| std::fs::rename(&tmp, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Env var: full replacement for [`data_dir`] (wins over XDG).
pub const DATA_DIR_ENV: &str = "SLOOPER_DATA_DIR";
/// Env var: full replacement for [`config_dir`] (wins over XDG).
const CONFIG_DIR_ENV: &str = "SLOOPER_CONFIG_DIR";

/// A set, non-empty environment variable as a path. Empty means unset.
fn env_path(var: &str) -> Option<PathBuf> {
    std::env::var(var)
        .ok()
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
}

/// The user's home folder: `HOME` on Unix; `USERPROFILE` (then `HOME`) on
/// Windows; `.` when nothing is set (matches the pre-W2 fallbacks —
/// relative paths are preferable to panicking in a headless test).
fn home_dir() -> PathBuf {
    #[cfg(windows)]
    {
        env_path("USERPROFILE")
            .or_else(|| env_path("HOME"))
            .unwrap_or_else(|| PathBuf::from("."))
    }
    #[cfg(not(windows))]
    {
        env_path("HOME").unwrap_or_else(|| PathBuf::from("."))
    }
}

/// Unix: `$XDG_CONFIG_HOME` or `~/.config`, un-joined home of the fallback
/// chain only when needed. Windows: `%APPDATA%` or
/// `%USERPROFILE%\AppData\Roaming`.
fn config_home() -> PathBuf {
    #[cfg(windows)]
    {
        env_path("APPDATA").unwrap_or_else(|| home_dir().join("AppData").join("Roaming"))
    }
    #[cfg(not(windows))]
    {
        env_path("XDG_CONFIG_HOME").unwrap_or_else(|| home_dir().join(".config"))
    }
}

/// Unix: `$XDG_DATA_HOME` or `~/.local/share`. Windows: `%LOCALAPPDATA%`
/// or `%USERPROFILE%\AppData\Local`.
fn data_home() -> PathBuf {
    #[cfg(windows)]
    {
        env_path("LOCALAPPDATA").unwrap_or_else(|| home_dir().join("AppData").join("Local"))
    }
    #[cfg(not(windows))]
    {
        env_path("XDG_DATA_HOME").unwrap_or_else(|| home_dir().join(".local").join("share"))
    }
}

/// Unix: `$XDG_CACHE_HOME` or `~/.cache`. Windows: `%LOCALAPPDATA%` (no
/// roaming cache). Returned WITHOUT the app folder — the one in-tree
/// consumer joins its own pre-W2 folder name (`slooper-synth`).
pub fn cache_home() -> PathBuf {
    #[cfg(windows)]
    {
        env_path("LOCALAPPDATA").unwrap_or_else(|| home_dir().join("AppData").join("Local"))
    }
    #[cfg(not(windows))]
    {
        env_path("XDG_CACHE_HOME").unwrap_or_else(|| home_dir().join(".cache"))
    }
}

/// Where slooper keeps its per-user data: `config.json` lives under
/// [`config_dir`], effects/synths/samples/impulses under this one.
///
/// Linux: `$XDG_DATA_HOME/slooper` (default `~/.local/share/slooper`).
/// Windows: `%LOCALAPPDATA%\slooper`.
pub fn data_dir() -> PathBuf {
    let dir = env_path(DATA_DIR_ENV).unwrap_or_else(|| data_home().join("slooper"));
    crate::test_sandbox::keep_off_account(dir, "data")
}

/// Config home + `slooper`.
///
/// Linux: `$XDG_CONFIG_HOME/slooper` (default `~/.config/slooper`).
/// Windows: `%APPDATA%\slooper`.
pub fn config_dir() -> PathBuf {
    let dir = env_path(CONFIG_DIR_ENV).unwrap_or_else(|| config_home().join("slooper"));
    crate::test_sandbox::keep_off_account(dir, "config")
}

/// `<data_dir>/impulses` — the convolver IR drop-folder (the bundled
/// convolver effect script re-implements this resolution standalone; keep
/// the two in sync — see `effects/convolver.rs`).
#[cfg(test)] // v730: test-only pin of the drop-folder path law (zero prod callers)
pub fn impulses_dir() -> PathBuf {
    data_dir().join("impulses")
}

/// `<home>/slooper-projects` — the default projects folder when
/// `Config.project_dir` is unset.
pub fn default_projects_dir() -> PathBuf {
    // Test apps move `HOME` only. Without this, every test on Windows shares
    // the account's folder and sees the projects other tests saved there.
    #[cfg(all(test, windows))]
    if let Some(home) = env_path("HOME") {
        return home.join("slooper-projects");
    }
    home_dir().join("slooper-projects")
}

/// Suffix (no dot) the platform gives a loadable shared object: `so` on
/// Unix, `dll` on Windows. Used by the two runtime-compile loaders
/// (`fx.rs`, `synth.rs`) so no call site hardcodes `.so` again — this is
/// the W3 step of the Windows port. The Linux value is unchanged.
pub fn dylib_ext() -> &'static str {
    if cfg!(windows) {
        "dll"
    } else {
        "so"
    }
}

/// Does this path string carry the *other* OS's absolute-path syntax?
/// (WINDOWS-PORT W12d — config round-trip.)
///
/// A config file carried between OSes holds absolute paths the receiving OS
/// can never host — and they are NOT syntactically invalid there: Windows
/// `C:\Users\x\rack` is a perfectly legal *relative* directory name on
/// Linux, and Linux `/home/x/rack` is a legal drive-rooted path on Windows.
/// Consumers that create-or-seed folders ([`crate::fx::prepare_effects_dir`],
/// project save, rack recording) would happily WRITE into such junk trees,
/// so `Config::load` drops these shapes and per-OS defaults come back.
///
/// Rules (checked on the trimmed string):
/// * Windows: foreign ⟺ starts with `/` (Unix-root syntax). Native shapes
///   stay: drive paths `X:\`/`X:/`, UNC `\\server\share` (backslashes!),
///   and relative paths of any kind.
/// * Unix: foreign ⟺ drive-letter root — `X:` alone or `X:` immediately
///   followed by `/` or `\` — or the UNC prefix `\\`. Backslashes inside
///   an otherwise relative name are legal POSIX filename characters and
///   stay untouched; drive-relative `C:foo` is deliberately NOT matched
///   (no picker ever writes it, and on Linux it is a legal relative file
///   name — `mkdir 'C:foo'` succeeds, measured 2026-12-15 — so a consumer
///   that keeps it just treats it as relative to the cwd; pinned by
///   `config::tests::w12d_path_shape_foreign_rules`).
pub fn path_is_foreign(s: &str) -> bool {
    let s = s.trim();
    if cfg!(windows) {
        s.starts_with('/')
    } else {
        if s.starts_with("\\\\") {
            return true;
        }
        let b = s.as_bytes();
        if b.len() < 2 || !b[0].is_ascii_alphabetic() || b[1] != b':' {
            return false;
        }
        // Drive-letter root: `X:` alone, or `X:` + separator.
        b.len() == 2 || b[2] == b'/' || b[2] == b'\\'
    }
}

/// A file next to `artifact` carrying `tag`:
/// `kick.so` → `kick.so.tmp` / `kick.so.failed`. Both compile loaders use
/// this for their staging and poison-marker files so those names follow
/// the platform suffix too. Linux names are unchanged.
pub fn build_sidecar(artifact: &Path, tag: &str) -> PathBuf {
    artifact.with_extension(format!("{}.{}", dylib_ext(), tag))
}

/// Env var: full replacement for [`crash_dir`] (W12e). Headless harnesses
/// and the functional pins set this so a crash never writes the real user
/// folder — the W12d `%APPDATA%` bleed rule, extended to crash artifacts.
pub const CRASH_DIR_ENV: &str = "SLOOPER_CRASH_DIR";

/// Where fatal-crash artifacts (minidumps + text notes) are written.
/// `SLOOPER_CRASH_DIR` override; else `<data_dir>/crashes` — i.e.
/// `%LOCALAPPDATA%\slooper\crashes` on Windows, `~/.local/share/slooper/crashes`
/// on Linux (where nothing writes them: the handler is Windows-only and
/// Linux keeps coredumpctl forensics — see `crash.rs`).
///
/// NOT created by resolution — only the writers create it, so merely
/// calling this has no side effect on any OS.
pub fn crash_dir() -> PathBuf {
    env_path(CRASH_DIR_ENV).unwrap_or_else(|| data_dir().join("crashes"))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct EnvSandbox {
        saved: Vec<(&'static str, Option<String>)>,
    }

    impl EnvSandbox {
        /// Sandboxes exactly these vars, pointing HOME/XDG at clearly
        /// distinct temp roots so precedence mistakes cannot pass.
        fn new(extra: &[&'static str]) -> Self {
            let mut keys: Vec<&'static str> = vec![
                "HOME",
                "USERPROFILE",
                "XDG_CONFIG_HOME",
                "XDG_DATA_HOME",
                "XDG_CACHE_HOME",
                DATA_DIR_ENV,
                CONFIG_DIR_ENV,
            ];
            keys.extend_from_slice(extra);
            let mut saved = Vec::new();
            for k in keys {
                saved.push((k, std::env::var(k).ok()));
            }
            // Wipe everything we own, then set a fake home.
            for (k, _) in &saved {
                std::env::remove_var(k);
            }
            let fake = std::env::temp_dir().join(format!("w2-paths-{}", std::process::id()));
            std::env::set_var("HOME", fake.join("home"));
            std::env::set_var("USERPROFILE", fake.join("userprofile"));
            Self { saved }
        }
    }

    impl Drop for EnvSandbox {
        fn drop(&mut self) {
            for (k, v) in self.saved.iter() {
                match v {
                    Some(v) => std::env::set_var(k, v),
                    None => std::env::remove_var(k),
                }
            }
        }
    }

    #[cfg(unix)] // Linux XDG/HOME folder semantics (Windows twin: windows_folder_shapes)
    #[test]
    fn w2_paths_xdg_beats_home_fallback() {
        let _sb = EnvSandbox::new(&["XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME"]);
        std::env::set_var("XDG_CONFIG_HOME", "/xdg/cfg");
        std::env::set_var("XDG_DATA_HOME", "/xdg/data");
        std::env::set_var("XDG_CACHE_HOME", "/xdg/cache");
        assert_eq!(config_dir(), PathBuf::from("/xdg/cfg/slooper"));
        assert_eq!(data_dir(), PathBuf::from("/xdg/data/slooper"));
        assert_eq!(cache_home(), PathBuf::from("/xdg/cache"));
        assert_eq!(impulses_dir(), PathBuf::from("/xdg/data/slooper/impulses"));
    }

    #[cfg(unix)]
    #[test]
    fn w2_paths_home_fallback_when_xdg_unset() {
        let _sb = EnvSandbox::new(&[]);
        std::env::set_var("HOME", "/home/zoinks");
        assert_eq!(config_dir(), PathBuf::from("/home/zoinks/.config/slooper"));
        assert_eq!(
            data_dir(),
            PathBuf::from("/home/zoinks/.local/share/slooper")
        );
        assert_eq!(cache_home(), PathBuf::from("/home/zoinks/.cache"));
        assert_eq!(
            default_projects_dir(),
            PathBuf::from("/home/zoinks/slooper-projects")
        );
    }

    #[cfg(unix)] // Linux XDG/HOME folder semantics (Windows twin: windows_folder_shapes)
    #[test]
    fn w2_paths_empty_env_vars_count_as_unset() {
        let _sb = EnvSandbox::new(&[]);
        std::env::set_var("HOME", "/home/zoinks");
        std::env::set_var("XDG_CONFIG_HOME", "");
        std::env::set_var("XDG_DATA_HOME", "");
        std::env::set_var(DATA_DIR_ENV, "");
        std::env::set_var(CONFIG_DIR_ENV, "");
        assert_eq!(config_dir(), PathBuf::from("/home/zoinks/.config/slooper"));
        assert_eq!(
            data_dir(),
            PathBuf::from("/home/zoinks/.local/share/slooper")
        );
    }

    #[test]
    fn w2_paths_slooper_overrides_beat_xdg() {
        let _sb = EnvSandbox::new(&["XDG_DATA_HOME", "XDG_CONFIG_HOME"]);
        std::env::set_var("XDG_DATA_HOME", "/xdg/data");
        std::env::set_var("XDG_CONFIG_HOME", "/xdg/cfg");
        std::env::set_var(DATA_DIR_ENV, "/sandbox/data");
        std::env::set_var(CONFIG_DIR_ENV, "/sandbox/cfg");
        // The override REPLACES the whole app dir — no joined "slooper".
        assert_eq!(data_dir(), PathBuf::from("/sandbox/data"));
        assert_eq!(config_dir(), PathBuf::from("/sandbox/cfg"));
        assert_eq!(impulses_dir(), PathBuf::from("/sandbox/data/impulses"));
    }

    #[cfg(unix)] // Linux XDG/HOME folder semantics (Windows twin: windows_folder_shapes)
    #[test]
    fn w2_paths_resolution_is_live_not_memoized() {
        // The test suite swaps HOME/XDG mid-suite (test_app); a memoized
        // base dir would freeze every sandboxed test onto the first value.
        let _sb = EnvSandbox::new(&["XDG_DATA_HOME"]);
        std::env::set_var("XDG_DATA_HOME", "/first/data");
        let a = data_dir();
        std::env::set_var("XDG_DATA_HOME", "/second/data");
        let b = data_dir();
        assert_eq!(a, PathBuf::from("/first/data/slooper"));
        assert_eq!(b, PathBuf::from("/second/data/slooper"));
        assert_ne!(a, b);
    }

    #[cfg(unix)] // Linux XDG/HOME folder semantics (Windows twin: windows_folder_shapes)
    #[test]
    fn w2_paths_config_json_lives_in_config_dir() {
        let _sb = EnvSandbox::new(&["XDG_CONFIG_HOME"]);
        std::env::set_var("XDG_CONFIG_HOME", "/xdg/cfg");
        assert_eq!(
            crate::config::Config::path(),
            PathBuf::from("/xdg/cfg/slooper/config.json")
        );
    }

    #[cfg(unix)] // Linux XDG/HOME folder semantics (Windows twin: windows_folder_shapes)
    #[test]
    fn w2_paths_effect_and_synth_dirs_follow_data_dir() {
        let _sb = EnvSandbox::new(&["XDG_DATA_HOME", "SLOOPER_SYNTHS_DIR"]);
        std::env::remove_var("SLOOPER_SYNTHS_DIR"); // the seam must NOT win here
                                                    // Temp root (not /xdg): the effects fallback best-effort-CREATES.
        let root = std::env::temp_dir().join(format!("w2-eff-{}", std::process::id()));
        std::env::set_var("XDG_DATA_HOME", &root);
        assert_eq!(
            crate::synth::default_dir(),
            root.join("slooper").join("synths")
        );
        assert_eq!(
            crate::fx::default_effects_fallback_dir(),
            root.join("slooper").join("effects")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn w2_paths_samples_data_dir_is_the_shared_one() {
        let _sb = EnvSandbox::new(&["XDG_DATA_HOME"]);
        std::env::set_var("XDG_DATA_HOME", "/xdg/data");
        assert_eq!(crate::samples808::data_dir(), data_dir());
    }

    #[cfg(windows)]
    #[test]
    fn w2_paths_windows_folder_shapes() {
        let _sb = EnvSandbox::new(&["APPDATA", "LOCALAPPDATA"]);
        std::env::set_var("APPDATA", "C:\\Users\\u\\AppData\\Roaming");
        std::env::set_var("LOCALAPPDATA", "C:\\Users\\u\\AppData\\Local");
        assert_eq!(
            config_dir(),
            PathBuf::from("C:\\Users\\u\\AppData\\Roaming").join("slooper")
        );
        assert_eq!(
            data_dir(),
            PathBuf::from("C:\\Users\\u\\AppData\\Local").join("slooper")
        );
        assert_eq!(cache_home(), PathBuf::from("C:\\Users\\u\\AppData\\Local"));
    }

    #[test]
    fn w3_dylib_ext_matches_target() {
        // Each OS asserts its own truth (W3): the runtime-compile loaders
        // build and load `so` on Unix, `dll` on Windows.
        if cfg!(windows) {
            assert_eq!(dylib_ext(), "dll");
        } else {
            assert_eq!(dylib_ext(), "so");
        }
    }

    #[test]
    fn w3_build_sidecar_follows_target_ext() {
        let art = PathBuf::from("/x").join(format!("kick-abcd.{}", dylib_ext()));
        let p = build_sidecar(&art, "tmp");
        assert_eq!(
            p.file_name().unwrap().to_str().unwrap(),
            format!("kick-abcd.{}.tmp", dylib_ext())
        );
        let p = build_sidecar(&art, "failed");
        assert_eq!(
            p.file_name().unwrap().to_str().unwrap(),
            format!("kick-abcd.{}.failed", dylib_ext())
        );
    }

    // ---- W11: Windows release packaging (icon, subsystem, assets) ----

    /// Repo file as ONE string with CRLF normalized — Windows runners were
    /// proven (W10) to differ in line endings, and source pins must read
    /// identical on both OSes regardless of `.gitattributes` drift.
    fn w11_repo_file(rel: &str) -> String {
        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel);
        std::fs::read_to_string(&p)
            .unwrap_or_else(|e| panic!("read {}: {e}", p.display()))
            .replace("\r\n", "\n")
    }

    /// v1400 (card t_b7f1c68b): the shipped icon.png is the maintainer's
    /// Manim artwork — a wireframe sloop — NOT the flat placeholder it
    /// replaced (that one measured 5 distinct pixel values, 2026-12-15).
    /// Decoded-pixel proof: antialiased teal lines give hundreds
    /// of distinct RGBA values; a flat-fill regression trips the floor.
    #[test]
    fn v1400_icon_png_is_art_not_flat_fill() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/icon.png");
        let bytes = std::fs::read(&path).expect("assets/icon.png must exist");
        let img = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
            .unwrap_or_else(|e| panic!("assets/icon.png is not a decodable PNG: {e}"));
        assert_eq!(
            (img.width(), img.height()),
            (256, 256),
            "assets/icon.png must be the 256px export (tests/packaging.sh pins this size)"
        );
        let rgba = img.to_rgba8();
        let distinct: std::collections::HashSet<[u8; 4]> = rgba.pixels().map(|p| p.0).collect();
        assert!(
            distinct.len() >= 100,
            "assets/icon.png has {} distinct pixel values — a flat fill \
             (placeholder = 5), not the sloop artwork",
            distinct.len()
        );
    }

    /// v1400 (card t_b7f1c68b): the Windows ico ships the full 7-size pack
    /// (16/24/32/48/64/128/256) — the simplified art below 64px keeps the
    /// wireframe legible at taskbar scale. Directory parse only; the PNG
    /// payloads need no decoding for the size contract.
    #[test]
    fn v1400_icon_ico_holds_all_seven_sizes() {
        let raw = std::fs::read(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/icon.ico"))
            .expect("assets/icon.ico must exist");
        assert_eq!((&raw[0..4]), &[0, 0, 1, 0], "not an ICO (magic/type)");
        let count = u16::from_le_bytes([raw[4], raw[5]]) as usize;
        assert_eq!(count, 7, "ico must hold exactly 7 images, found {count}");
        let mut sizes: Vec<u32> = Vec::new();
        for i in 0..count {
            let e = 6 + i * 16;
            let w = if raw[e] == 0 { 256 } else { raw[e] as u32 };
            let h = if raw[e + 1] == 0 { 256 } else { raw[e + 1] as u32 };
            assert_eq!(w, h, "ico entry {i} not square ({w}x{h})");
            let bytes_in_res =
                u32::from_le_bytes([raw[e + 8], raw[e + 9], raw[e + 10], raw[e + 11]]) as usize;
            let offset =
                u32::from_le_bytes([raw[e + 12], raw[e + 13], raw[e + 14], raw[e + 15]]) as usize;
            assert!(
                offset + bytes_in_res <= raw.len(),
                "ico entry {i} payload runs past EOF"
            );
            assert!(bytes_in_res >= 100, "ico entry {i} payload too small to be an image");
            sizes.push(w);
        }
        sizes.sort_unstable();
        assert_eq!(sizes, vec![16, 24, 32, 48, 64, 128, 256], "ico size set mismatch");
    }

    /// v1410 (card t_1ced094a): the hicolor PNGs the Linux packages install
    /// are the maintainer's exports, simplified up to 48px and detailed
    /// above. The ico carries those same seven PNGs byte for byte, so each
    /// file must equal its ico payload.
    #[test]
    fn v1410_hicolor_icons_match_the_ico_exports() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let ico = std::fs::read(root.join("assets/icon.ico")).expect("assets/icon.ico");
        let le32 = |at: usize| u32::from_le_bytes(ico[at..at + 4].try_into().unwrap()) as usize;
        for i in 0..7 {
            let entry = 6 + i * 16;
            let size = if ico[entry] == 0 { 256 } else { u32::from(ico[entry]) };
            let payload = &ico[le32(entry + 12)..le32(entry + 12) + le32(entry + 8)];
            let path = root.join(format!("assets/icons/hicolor/{size}x{size}/apps/slooper.png"));
            let png = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            assert!(png == payload, "{size}px hicolor icon differs from the ico export");
        }
    }

    /// v1460 (card t_66d150f3): the icon sits on backgrounds slooper does
    /// not control, so everything around and between the lines is alpha 0
    /// and every visible pixel is the pure line colour (a soft edge blended
    /// toward a background colour shows as a dark fringe on white). The
    /// hicolor files equal the ico payloads (v1410), so these cover them.
    #[test]
    fn v1460_icons_are_the_line_colour_on_nothing() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let ico = std::fs::read(root.join("assets/icon.ico")).expect("assets/icon.ico");
        let le32 = |at: usize| u32::from_le_bytes(ico[at..at + 4].try_into().unwrap()) as usize;
        let mut pngs = vec![std::fs::read(root.join("assets/icon.png")).expect("assets/icon.png")];
        pngs.extend((0..7).map(|i| {
            let entry = 6 + i * 16;
            ico[le32(entry + 12)..le32(entry + 12) + le32(entry + 8)].to_vec()
        }));
        for bytes in pngs {
            let img = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
                .expect("icon PNG")
                .to_rgba8();
            let (w, h) = img.dimensions();
            for (x, y) in [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)] {
                assert_eq!(img.get_pixel(x, y)[3], 0, "{w}px: corner ({x},{y}) is not clear");
            }
            let clear = img.pixels().filter(|p| p[3] == 0).count();
            assert!(
                clear * 3 > (w * h) as usize,
                "{w}px: only {clear} clear pixels — the background is filled"
            );
            assert!(img.pixels().any(|p| p[3] == 255), "{w}px: no solid line pixel");
            for p in img.pixels().filter(|p| p[3] > 0) {
                assert_eq!(p.0[..3], [0x4F, 0xD1, 0xC5], "{w}px: off-colour edge pixel");
                assert!(p[3] >= 8, "{w}px: alpha {} haze between the lines", p[3]);
            }
        }
    }

    #[test]
    fn w11_build_rs_embeds_icon_for_target_windows_only() {
        let src = w11_repo_file("build.rs");
        // Gate is the TARGET OS env (a build script's cfg! is the HOST —
        // W11 trap), the icon is winresource's, and the ffiguard skip stays.
        assert!(
            src.contains(r#"CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")"#),
            "icon embed must gate on CARGO_CFG_TARGET_OS, not cfg!"
        );
        assert!(src.contains("winresource::WindowsResource::new"));
        assert!(src.contains(r#""assets/icon.ico""#));
        assert!(
            src.contains("catch_unwind"),
            "toolchain probing must stay best-effort"
        );
        assert!(src.contains("cargo:rerun-if-changed=assets/icon.ico"));
    }

    #[test]
    fn w11_main_rs_is_gui_subsystem_on_windows_only() {
        let src = w11_repo_file("src/main.rs");
        assert!(
            src.contains(r#"#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]"#),
            "main.rs must drop the console window ONLY on Windows targets"
        );
    }

    #[test]
    fn w11_release_workflow_ships_both_assets() {
        let wf = w11_repo_file(".github/workflows/release.yml");
        assert!(
            wf.contains("slooper-win64.zip"),
            "Windows asset name is contractual"
        );
        assert!(
            wf.contains("--zstd"),
            "Linux asset must be tar.zst (ledger contract)"
        );
        assert!(
            wf.contains("windows-latest"),
            "Windows ships from a native MSVC host (W10-proven)"
        );
        assert!(
            wf.contains("cargo build --release --locked"),
            "assets ride the shipping profile"
        );
        // Dispatch runs publish a DRAFT so the pipeline can be proven
        // without shipping anything.
        assert!(wf.contains(r#"draft: ${{ github.event_name == 'workflow_dispatch' }}"#));
    }

    /// v375 (t_e5ca355c): the windows-cross job and the quick gate's win leg
    /// must LINT (clippy) the gnullvm target, not just `cargo check` it —
    /// native clippy never compiles cfg(windows) items.
    #[test]
    fn v375_windows_leg_runs_clippy() {
        let needle = concat!("cargo clippy --target x86_64-pc-windows", "-gnullvm --all-targets --locked");
        let active = |t: &str| t.lines().any(|l| !l.trim_start().starts_with('#') && l.contains(needle));
        let wf = w11_repo_file(".github/workflows/ci.yml");
        let start = wf.find("  windows-cross:").expect("windows-cross anchor");
        let end = wf.find("  windows-native:").expect("windows-native anchor");
        assert!(active(&wf[start..end]), "windows-cross must run gnullvm clippy");
        let q = w11_repo_file("scripts/test-quick.sh");
        assert!(active(&q), "quick gate win leg must run gnullvm clippy");
    }

    /// v2720 (t_ad972e5c): both CI clippy steps grep their log for
    /// `^warning: `. The workflow colours cargo output, and a colour code at
    /// the start of the line hid every warning, so each step turns it off.
    #[test]
    fn v2720_ci_clippy_steps_grep_plain_text() {
        let wf = w11_repo_file(".github/workflows/ci.yml");
        let steps: Vec<&str> = wf.split("\n      - name: ").filter(|s| s.starts_with("Clippy zero")).collect();
        assert_eq!(steps.len(), 2, "one native and one gnullvm clippy step");
        for step in steps {
            let active = |needle: &str| step.lines().any(|l| l.trim_start().starts_with(needle));
            assert!(active("CARGO_TERM_COLOR: never"), "coloured log defeats the grep:\n{step}");
            assert!(active("! grep -qE '^warning: |^error' clippy"), "the log is the verdict:\n{step}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn v1173_compiler_gates_share_harness_admission() {
        let output = std::process::Command::new("bash")
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .arg("scripts/tests/v1173_test_slot.sh")
            .output()
            .expect("run the Linux test-slot fixture");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{stdout}{}", String::from_utf8_lossy(&output.stderr));
        print!("{stdout}");
    }

    /// v2580 (t_8e866046): changelog.d fragments merge side by side, and a
    /// rehearsed cut puts each one into the published notes exactly once.
    #[cfg(target_os = "linux")]
    #[test]
    fn v2580_changelog_fragments_reach_release_notes_once() {
        let output = std::process::Command::new("bash")
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .arg("scripts/tests/v2580_changelog_fragments.sh")
            .output()
            .expect("run the changelog fragment fixture");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{stdout}{}", String::from_utf8_lossy(&output.stderr));
        print!("{stdout}");
    }

    /// v2860 (t_deda74d9): a skipped test counts as passed, so the release
    /// check reads the skip messages (wired up in the v1173 fixture above).
    /// A skip for a plugin in the account's home fails, even when the test
    /// looked in a sandbox; a missing plugin or an opt-in variable does not.
    #[cfg(target_os = "linux")]
    #[test]
    fn v2860_skip_guard_fails_only_on_installed_plugins() {
        let dir = std::env::temp_dir().join(format!("sp-v2860-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let home = dir.join("home");
        std::fs::create_dir_all(home.join(".vst3").join("here.vst3")).unwrap();
        let log = dir.join("run.log");
        let green = |output: &str| {
            std::fs::write(&log, format!("\nsuccesses:\n\n---- a::b stdout ----\n{output}\n\nsuccesses:\n    a::b\n")).unwrap();
            let out = std::process::Command::new("python3")
                .current_dir(env!("CARGO_MANIFEST_DIR"))
                .arg("scripts/skip-guard.py")
                .arg("--home")
                .args([&home, &log])
                .output()
                .expect("run the skip guard");
            let said = String::from_utf8_lossy(&out.stdout).into_owned();
            assert!(said.contains("SKIP-GUARD "), "no verdict: {said}{}", String::from_utf8_lossy(&out.stderr));
            out.status.success()
        };
        for line in [
            "skip: /sandbox/.vst3/here.vst3 is not installed",
            "skip vst3: /sandbox/.vst3/here.vst3 is not installed",
            "skip: /sandbox/.vst/gone.so or /sandbox/.vst3/here.vst3 is not installed",
            "skip: no here on this host",
            "skip: here.vst3 editor never painted",
        ] {
            assert!(!green(line), "accepted: {line}");
        }
        for line in [
            "",
            "skip: /sandbox/.vst3/gone.vst3 is not installed",
            "skip: /sandbox/.vst/gone.so or /sandbox/.vst3/gone.vst3 is not installed",
            "skip: SLOOPER_VST_SMOKE=1 + DISPLAY required",
            "skip vst2: SLOOPER_TEST_MOUSE does not name this display",
            "skip: SLOOPER_CLAP_REAL_TEST unset (opt-in evidence pin)",
            "V266REPRO SKIP no plugin fixture env (set V266_PLUGIN)",
            "skip: no X display",
        ] {
            assert!(green(line), "refused: {line}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// v246 (OPT-R2 sweep #4, t_c80efae0): the Linux CI job must carry NO
    /// shipping-profile (`--release`) build — it ran fat-LTO minutes per
    /// push/PR while NOTHING downstream consumed target/release/ (the slow
    /// tier builds its own `--profile citest --bins` and hands the v107
    /// probe pin target/citest/slooper). Proof-of-build duty for the
    /// shipping profile lives in release.yml (per tag, floor-asserted on
    /// the real artifact) and the windows-native winrel proof.
    #[test]
    fn v246_ci_linux_job_profile_law() {
        let wf = w11_repo_file(".github/workflows/ci.yml");
        // Slice the linux JOB only (header comments excluded — prose may
        // discuss the retired build without tripping the negative needle).
        let start = wf.find("  linux:\n").expect("linux job anchor");
        let end = wf.find("  windows-cross:").expect("windows-cross job anchor");
        assert!(start < end, "linux job must precede windows-cross");
        let linux = &wf[start..end];
        assert!(
            !linux.contains("--release"),
            "Linux CI job must not run a fat-LTO --release build: no \
             downstream step consumes target/release/ (v246)"
        );
        // The exe staging the old step was often mistaken for must stay
        // citest-based (v107 CARGO_BIN_EXE seam for the MCP bridge pin).
        assert!(linux.contains("cargo build --profile citest --bins --locked"));
        assert!(linux.contains("target/citest/slooper"));
        // Positive home: the per-tag shipping-profile proof survives.
        let rl = w11_repo_file(".github/workflows/release.yml");
        assert!(
            rl.contains("cargo build --release --locked"),
            "release.yml must keep the shipping-profile build (assets \
             ride it — see w11_release_workflow_ships_both_assets)"
        );
    }

    /// v870 (t_8709cf2d): the v259 real-CLAP evidence step is BLOCKING.
    /// It ran continue-on-error until the output of three consecutive
    /// windows-native runs proved a real cargo run (`evidence: painted
    /// 913x569` + CLAP-EVIDENCE-GREEN). A continue-on-error step reports
    /// `success` on script failure, so re-adding it would silently
    /// un-gate Windows CLAP hosting. Also pins that the step still derives
    /// its verdict from the OUTPUT (evidence-line grep + sentinel).
    #[test]
    fn v870_clap_evidence_step_is_blocking() {
        let wf = w11_repo_file(".github/workflows/ci.yml");
        let name = concat!("- name: Real CLAP editor evidence", " (v259");
        let start = wf.find(name).expect("CLAP evidence step anchor");
        let rest = &wf[start + name.len()..];
        let end = rest.find("\n      - name:").expect("next step anchor");
        let step = &rest[..end];
        let coe = concat!("continue-on-error", ":");
        let active_coe: Vec<&str> =
            step.lines().filter(|l| !l.trim_start().starts_with('#') && l.contains(coe)).collect();
        assert!(active_coe.is_empty(), "CLAP evidence step must be blocking (v870): {active_coe:?}");
        let active = |needle: &str| {
            step.lines().any(|l| !l.trim_start().starts_with('#') && l.contains(needle))
        };
        assert!(active("grep -q \"evidence: painted\""), "verdict must come from the output evidence line");
        assert!(active("echo \"CLAP-EVIDENCE-GREEN\""), "sentinel line must stay");
        assert!(active("exit 1"), "failure paths must exit nonzero");
        // The lookup waits out Surge's upload gap in the script the fixture below
        // runs. A failed or empty lookup still ends the step.
        assert!(active("URL=$(bash scripts/ci-surge-asset.sh) || exit 1"), "lookup must use the tested script");
        assert!(active("test -n \"$URL\" || {"), "an empty URL must fail the step");
        // Sibling steps stay as they were: the full lib suite is blocking too.
        let full = wf.find("- name: Full lib suite (BLOCKING").expect("full-suite anchor");
        assert!(start < full, "evidence step precedes the full suite");
    }

    /// t_ef6ec0b7: Surge deletes its nightly assets before it uploads the new
    /// ones, so the evidence step looks for the win64 zip more than once. Runs
    /// the real lookup offline: an asset that appears late is found, another
    /// architecture is never taken, and a missing one fails after a fixed wait.
    #[cfg(target_os = "linux")]
    #[test]
    fn v870_surge_asset_lookup_waits_then_fails() {
        let output = std::process::Command::new("bash")
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .arg("scripts/tests/v870_surge_asset_lookup.sh")
            .output()
            .expect("run the Surge asset lookup fixture");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{stdout}{}", String::from_utf8_lossy(&output.stderr));
        print!("{stdout}");
    }

    /// v376 (t_2895d794): the v84 doctrine — "every lib-suite run is wrapped
    /// by scripts/ci-suite-guard.sh" — must be TRUE in ci.yml, not
    /// aspirational. A bare `cargo test` step false-greens a dead pin when
    /// the v35/v73 vendor exit-hush forces rc 0 after libtest printed
    /// `test result: FAILED` (v79). The Doctests + both isolated-pair steps
    /// were bare until v376. Two deliberate exceptions stay unwrapped, each
    /// with a stated premise (mirrored in the ci.yml comment): `--no-run`
    /// (compile-only — no `test result:` line can exist, so the guard's
    /// missing-summary rule would FALSE-FAIL it) and the v259 CLAP-evidence
    /// step (win job, BLOCKING since v870; its evidence-line verdict rules out
    /// skip-paths AND filtered-out vacuity, which a 0-passed/filtered-out
    /// summary line would pass).
    #[test]
    fn v376_every_ci_suite_run_is_guard_wrapped() {
        let wf = w11_repo_file(".github/workflows/ci.yml");
        // Active lines only: the doctrine comment and the W7 staging prose
        // discuss `cargo test` without running it.
        let mut bare: Vec<&str> = Vec::new();
        for l in wf.lines() {
            let l = l.trim_start();
            if l.starts_with('#') {
                continue;
            }
            if !l.contains("cargo test") || l.contains("ci-suite-guard.sh") {
                continue;
            }
            // The two named exceptions (premise above + ci.yml comment).
            if l.contains("--no-run") || l.contains("v259_real_clap_editor_paints_any_os") {
                continue;
            }
            bare.push(l);
        }
        assert!(
            bare.is_empty(),
            "bare `cargo test` step(s) bypass ci-suite-guard.sh (v84 doctrine) \
             — wrap them, or justify an exception in the ci.yml comment: {bare:#?}"
        );
        // Positive leg: the six v376 wraps are live. The labels are the log
        // file names + SUMMARY-GUARD markers; a rename must retarget this
        // pin in the same commit (house mirror rule).
        for label in [
            "linux-doctests",
            "linux-pair-editor-docks",
            "linux-pair-editor-resizes",
            "linux-pair-fx-auto-slider",
            "linux-pair-fx-bridge-slider",
            "linux-pair-fx-teardown",
        ] {
            assert!(
                wf.contains(&format!("ci-suite-guard.sh {label} ")),
                "guard label `{label}` missing — the v376 wrap was removed or renamed"
            );
        }
    }

    /// The Windows lib suite runs in two shards behind one gate job that keeps
    /// the required-check name (branch protection + slooper-train match it). The
    /// gate must run always() and demand success: a skipped required check
    /// counts as passing. Shards keep the v84 guard around every chunk.
    #[test]
    fn v1300_windows_suite_shards_report_through_required_gate() {
        let wf = w11_repo_file(".github/workflows/ci.yml");
        let gate = &wf[wf.find("  windows-gate:\n").expect("windows-gate anchor")..];
        for needle in [
            "name: Windows (MSVC build + port pins)",
            "needs: [windows-native, windows-suite]",
            "if: ${{ always() }}",
            "needs.windows-native.result }}\" = success",
            "needs.windows-suite.result }}\" = success",
        ] {
            assert!(gate.contains(needle), "windows-gate lost `{needle}`");
        }
        assert!(wf.contains("shard: [1, 2]"), "two shards");
        assert!(wf.contains("run: bash scripts/ci-win-shard.sh ${{ matrix.shard }} 2"));
        let sh = w11_repo_file("scripts/ci-win-shard.sh");
        assert!(sh.contains("bash scripts/ci-suite-guard.sh"), "every chunk is guard-judged");
        assert!(sh.contains("--include-ignored --exact"), "slow tier stays in");
    }

    /// v840 (code sweep, card t_7e332940): the e2e comment that said
    /// "no shipped build reads [the igraph registry] until IGRAPH-2 lands"
    /// was STALE — IGRAPH-2 landed and both the JACK idle tick and the
    /// routing-graph window consume it. Pin the live call sites so the
    /// comment (and any future "not yet read" claim) is checked against
    /// code, not memory. Source-scan with concat! needles so this file
    /// does not match its own assertion.
    #[test]
    fn v840_igraph_registry_has_shipped_readers() {
        let jack = w11_repo_file("src/audio/jack.rs");
        let ui = crate::ui::ui_src();
        let e2e = w11_repo_file("tests/e2e.rs");
        assert_eq!(
            jack.matches(concat!("crate::igraph::graph_read_", "due(")).count(),
            1,
            "the JACK idle tick must gate the registry read on graph_read_due"
        );
        assert_eq!(
            ui.matches(concat!("igraph_view::", "window(ui, self)")).count(),
            1,
            "the routing-graph window must render from the shipped UI"
        );
        assert!(
            !e2e.contains(concat!("until IGRAPH-2", " lands")),
            "the e2e igraph comment must not claim IGRAPH-2 is pending"
        );
    }

    /// v840 (code sweep, card t_7e332940): three tooling comments excused or
    /// misdescribed live behavior — the VST3 fixtures called the Linux-only
    /// ModuleEntry/ModuleExit exports "harmless" on Windows (the Windows
    /// loader never looks them up), ci.yml still called the CLAP evidence step
    /// continue-on-error after v870 made it blocking, and release.yml said the
    /// gnullvm target "cannot embed" the icon while build.rs embeds it when a
    /// windres sits beside the cross linker. Needles are concat!-split so this
    /// file does not match its own assertions.
    #[test]
    fn v840_tooling_comments_state_current_contracts() {
        for rel in [
            "scripts/porting/v66_vst3_fixture.c",
            "scripts/porting/v78_multi_fixture.c",
            "scripts/porting/v270_slow_vst3_fixture.c",
            "scripts/porting/v401_vst3_fixture.c",
        ] {
            let src = w11_repo_file(rel);
            assert!(
                !src.contains(concat!("the rest ", "harmless")),
                "{rel}: the Windows loader invariant must be stated, not waved off"
            );
            assert!(src.contains("never looked up"), "{rel}: loader invariant missing");
        }
        let ci = w11_repo_file(".github/workflows/ci.yml");
        assert!(
            !ci.contains(concat!("(win job, continue-on-", "error)")),
            "ci.yml must not call the blocking CLAP evidence step continue-on-error"
        );
        let rel = w11_repo_file(".github/workflows/release.yml");
        assert!(
            !rel.contains(concat!("it ", "cannot embed the")),
            "release.yml must not claim gnullvm can never embed the icon"
        );
    }

    // ---- third-party notices on every release medium (t_2d1da517, v1880
    // t_5f83efb5): the piano model's MIT notice and the notation font's OFL
    // text must travel with the binary, not just sit in the repo. Pins scan
    // active lines, so a commented-out copy step cannot satisfy them.

    fn v1880_active(rel: &str, comment: char) -> String {
        w11_repo_file(rel)
            .lines()
            .filter(|l| !l.trim_start().starts_with(comment))
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn v1880_release_files_name_no_retired_piano_license() {
        let gone = concat!("LICENSE-GPL-", "2.0.txt");
        assert!(!std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(gone).exists(), "{gone} is retired");
        for rel in [
            ".github/workflows/release.yml",
            "packaging/aur/PKGBUILD",
            "packaging/slooper.nsi",
            "scripts/porting/w13d_make_deb.sh",
            "scripts/porting/w14_make_rpm.sh",
            "synths/THIRD-PARTY-NOTICES.md",
            "synths/piano.rs",
            "docs/USAGE.md",
            "docs/INSTALL.md",
            "docs/AGENT-GUIDE.md",
            "README.md",
        ] {
            for (i, l) in w11_repo_file(rel).lines().enumerate() {
                for needle in [concat!("Tim", "GM"), concat!("GPL", "-2")] {
                    assert!(!l.contains(needle), "{rel}:{} still says {needle}: {l}", i + 1);
                }
            }
        }
    }

    #[test]
    fn v1880_tarball_and_zip_stage_the_notices() {
        let wf = v1880_active(".github/workflows/release.yml", '#');
        for need in [
            r#"cp README.md LICENSE docs/INSTALL.md synths/THIRD-PARTY-NOTICES.md "$P/""#,
            r#"cp assets/edo-fonts/24edo-standard/OFL.txt "$P/LICENSE-OFL-EdoAccidentals.txt""#,
            "Copy-Item LICENSE stage/LICENSE",
            "Copy-Item synths/THIRD-PARTY-NOTICES.md stage/THIRD-PARTY-NOTICES.md",
            "Copy-Item assets/edo-fonts/24edo-standard/OFL.txt stage/LICENSE-OFL-EdoAccidentals.txt",
        ] {
            assert!(wf.contains(need), "release.yml lost: {need}");
        }
    }

    #[test]
    fn v1880_deb_ships_and_self_checks_the_notices() {
        let s = v1880_active("scripts/porting/w13d_make_deb.sh", '#');
        for need in [
            r#"mkdir -p "$ROOT/usr/share/doc/slooper""#,
            r#"cp -a "$PKG/LICENSE" "$PKG/THIRD-PARTY-NOTICES.md""#,
            r#""$PKG/LICENSE-OFL-EdoAccidentals.txt" "$ROOT/usr/share/doc/slooper/""#,
            "grep -q 'usr/share/doc/slooper/THIRD-PARTY-NOTICES.md' <<<",
            "grep -q 'usr/share/doc/slooper/LICENSE-OFL-EdoAccidentals.txt' <<<",
        ] {
            assert!(s.contains(need), "w13d_make_deb.sh lost: {need}");
        }
    }

    #[test]
    fn v1880_rpm_and_aur_declare_mit_and_ofl_and_ship_the_notices() {
        let s = v1880_active("scripts/porting/w14_make_rpm.sh", '#');
        for need in [
            "License:        MIT AND OFL-1.1\n",
            "install -m 644 %{SOURCE1} %{SOURCE2} %{SOURCE3} %{buildroot}%{_docdir}/slooper/",
            "%doc %{_docdir}/slooper/LICENSE\n",
            "%doc %{_docdir}/slooper/THIRD-PARTY-NOTICES.md",
            "%doc %{_docdir}/slooper/LICENSE-OFL-EdoAccidentals.txt",
            "grep -q '/usr/share/doc/slooper/THIRD-PARTY-NOTICES.md' <<<",
            "grep -q '/usr/share/doc/slooper/LICENSE-OFL-EdoAccidentals.txt' <<<",
        ] {
            assert!(s.contains(need), "w14_make_rpm.sh lost: {need}");
        }
        let a = v1880_active("packaging/aur/PKGBUILD", '#');
        for need in [
            "license=('MIT AND OFL-1.1')\n",
            "install -Dm644 LICENSE synths/THIRD-PARTY-NOTICES.md",
            "/LICENSE-OFL-EdoAccidentals.txt\"",
        ] {
            assert!(a.contains(need), "PKGBUILD lost: {need}");
        }
    }

    // v346 (t_1c4c0f02): the rpm packager container and the W13b smoke
    // matrix track a SUPPORTED Fedora (F40 went EOL 2025-05; it only kept
    // working off the archive feed). Both must name the SAME release, at
    // or above the floor, and the spec must opt out of debuginfo (rpm 6
    // aborts on an empty debugsourcefiles.list for a prebuilt binary).
    // Needles are concat!-split so this source never matches itself.
    #[test]
    fn v346_rpm_leg_pins_a_supported_fedora_in_both_places() {
        let fedora_ver = |text: &str, prefix: &str| -> u32 {
            let line = text
                .lines()
                .find(|l| l.trim_start().starts_with(prefix) && l.contains("fedora:"))
                .unwrap_or_else(|| panic!("no active `{prefix}` fedora line"));
            let tail = line.split(concat!("fedo", "ra:")).nth(1).unwrap();
            let digits: String = tail.chars().take_while(|c| c.is_ascii_digit()).collect();
            digits.parse().unwrap_or_else(|_| panic!("unparseable fedora tag in {line:?}"))
        };
        let wf = w11_repo_file(".github/workflows/release.yml");
        let mx = w11_repo_file("scripts/porting/w13b_matrix.sh");
        let job = fedora_ver(&wf, concat!("container", ":"));
        let matrix = fedora_ver(&mx, concat!("IMAGES=(arch", "linux"));
        assert_eq!(job, matrix, "rpm job container and w13b matrix must pin the same Fedora");
        assert!(job >= 43, "Fedora {job} is EOL (F42 EOL 2026-05-27) - bump the rpm leg");
        let rpm = w11_repo_file("scripts/porting/w14_make_rpm.sh");
        assert!(
            rpm.contains(concat!("%global debug_", "package %{nil}")),
            "rpm spec must disable debuginfo generation (empty debugsourcefiles.list abort)"
        );
    }

    // v1830 (t_065dd41a): a payload check that pipes the listing into
    // `grep -q` fails at random under pipefail, because grep quits at the
    // match and the writer dies on the closed pipe. Both packagers must
    // grep a stored listing instead.
    #[test]
    fn v1830_package_self_checks_never_pipe_into_grep_q() {
        for path in ["scripts/porting/w13d_make_deb.sh", "scripts/porting/w14_make_rpm.sh"] {
            let s = w11_repo_file(path);
            let active: Vec<&str> = s.lines().filter(|l| !l.trim_start().starts_with('#')).collect();
            assert!(active.iter().any(|l| l.contains("pipefail")), "{path} must keep pipefail");
            assert!(active.iter().any(|l| l.starts_with("listing=")), "{path} must store the listing");
            for l in active {
                let piped = l.replace("||", ";");
                let quiet = piped.split('|').skip(1).any(|seg| {
                    let mut words = seg.split_whitespace();
                    words.next() == Some("grep")
                        && words
                            .take_while(|w| w.starts_with('-'))
                            .any(|w| w == "--quiet" || (!w.starts_with("--") && w.contains('q')))
                });
                assert!(!quiet, "{path} pipes into grep -q: {l}");
            }
        }
    }

    #[test]
    fn v1880_nsis_ships_the_notices_and_shows_one_license_page() {
        let n = v1880_active("packaging/slooper.nsi", ';');
        for f in ["LICENSE", "THIRD-PARTY-NOTICES.md", "LICENSE-OFL-EdoAccidentals.txt"] {
            assert!(n.contains(&format!("File \"${{SLOOPER_SRC}}\\{f}\"")), "installer must ship {f}");
            assert!(n.contains(&format!("Delete \"$INSTDIR\\{f}\"")), "uninstall must remove {f}");
        }
        let at = |needle: &str| n.find(needle).unwrap_or_else(|| panic!("missing {needle}"));
        let page = "!insertmacro MUI_PAGE_LICENSE";
        assert_eq!(n.matches(page).count(), 1, "one license page: slooper's own");
        assert!(n[at(page)..].lines().next().unwrap().ends_with(r#"\LICENSE""#));
        assert!(at(page) < at("!insertmacro MUI_PAGE_DIRECTORY"), "license page precedes the directory page");
    }

    /// v940 (t_003e6fe2): tests/e2e.rs carries `#[ignore = "slow-tier: …"]`
    /// pins (v186 live-JACK fan-out) that every `--lib`-scoped runner skips —
    /// scripts/test-full.sh must give them their own ACTIVE step, and the CI
    /// non-mirroring decision must stay documented beside it.
    #[test]
    fn v940_test_full_runs_the_e2e_slow_tier() {
        let full = w11_repo_file("scripts/test-full.sh");
        let active: Vec<&str> = full.lines().filter(|l| !l.trim_start().starts_with('#')).collect();
        let step = active
            .iter()
            .find(|l| l.contains("run_step e2e-slow "))
            .expect("test-full.sh lost its active e2e-slow step");
        for needle in ["--test e2e", "--locked", "--ignored"] {
            assert!(step.contains(needle), "e2e-slow step lacks `{needle}`: {step}");
        }
        assert!(!step.contains("--lib"), "e2e-slow step must target the e2e binary, not --lib: {step}");
        // the vacuous-run guard (a run that reports no passing pin must fail)
        assert!(
            active.iter().any(|l| l.contains("NO slow-tier e2e pin reported ok")),
            "e2e-slow step lost its vacuous-run guard"
        );
        // CI disposition stays stated in the step's comment block
        assert!(
            full.contains("NOT mirrored in .github/workflows/ci.yml"),
            "e2e-slow step must document the CI disposition"
        );
        // the pin it exists for is still an ignored slow-tier e2e test
        let e2e = w11_repo_file("tests/e2e.rs");
        let at = e2e.find("fn e2e_v186_rt_fanout_live_mix").expect("v186 e2e pin");
        assert!(
            e2e[..at].rsplit("#[test]").next().unwrap().contains("#[ignore = \"slow-tier:"),
            "v186 must stay an ignored slow-tier pin (or this runner has nothing to run)"
        );
    }

    #[test]
    fn v1880_notices_keep_the_model_and_font_credits() {
        let n = w11_repo_file("synths/THIRD-PARTY-NOTICES.md");
        for need in [
            "Copyright (c) 2024 fan455",
            "Permission is hereby granted, free of charge",
            "Steinberg Media Technologies GmbH",
            "SIL Open Font License, Version 1.1",
            "LICENSE-OFL-EdoAccidentals.txt",
        ] {
            assert!(n.contains(need), "notices lost: {need}");
        }
        let ofl = w11_repo_file("assets/edo-fonts/24edo-standard/OFL.txt");
        assert!(ofl.contains("SIL OPEN FONT LICENSE Version 1.1"), "OFL text missing");
    }
}
