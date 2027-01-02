//! slooper — a minimalist clip-based audio DAW for Linux (JACK / PipeWire)
//! and Windows (native WASAPI; see the README).
//!
//! Library surface:
//! - [`audio`]: JACK/PipeWire-JACK backend (manager thread + realtime
//!   handler, transport, clip mixing, take recording).
//! - [`arrange`]: arrangement model — tracks → lanes → clips, placement,
//!   snapping, child-lane rules.
//! - [`assets`]: asset-rack folder store (scan, take saves, resolution).
//! - [`project`]: the `.slooper` save format and projects folder.
//! - [`midi`]: MIDI message parsing, trigger bindings, shortcut migration.
//! - [`quantize`]: metronome grid math, content quantize, silence trim.
//! - [`config`]: persistent settings (rack folders, projects dir, mixer,
//!   shortcuts, MIDI bindings).
//! - [`fx`]: runtime-compiled per-track effects (the effect framework).
//! - [`mcp`]: built-in MCP server (loopback Streamable-HTTP + UI command
//!   bridge + stdio shim; docs/MCP-DESIGN.md).
//! - [`ports`]: enabled-device port filtering for the input/output pickers.
//! - [`ui`]: the egui front-end (used by the binary).

pub mod arrange;
pub mod assets;
pub mod audio;
pub mod audio_io;
pub mod automation;
pub mod backend;
pub mod claphost;
pub mod config;
pub mod crash;
pub mod ffiguard;
pub mod fx;
pub mod fxgui;
pub mod frametime;
/// v357 (card t_ab112cd0): the undo / redo snapshot stack (docs/UNDO-DESIGN.md).
pub mod history;
/// v298 (IGRAPH-1): inter-instance routing graph — frozen model + pure
/// snapshot builder (docs/INTER-INSTANCE.md § 6).
pub mod igraph;
/// v298 (IGRAPH-1): the sibling-instance registry (docs/INTER-INSTANCE.md § 5).
pub mod instances;
pub(crate) mod kit;
/// The maintainer's startup animation, painted only by `ui::Startup`.
mod intro;
pub mod mcp;
pub mod mcp_plugins;
pub mod mcp_settings;
pub mod meter;
pub mod midi;
pub mod midiin;
pub mod midipat;
pub mod paths;
pub mod ports;
pub mod presetbar;
pub mod project;
pub mod quantize;
pub mod sample_edit;
pub mod samples808;
pub mod scriptbuild;
pub mod synth;
pub mod hosttransport;
pub mod tempo;
mod test_sandbox;
pub mod theme;
/// v164: arbitrary N-EDO tuning (single primitive + live atomics).
pub mod tune;
/// v188 (SAMP-XF-1): sampler crossfade-curve model (docs/SAMPLER-XFADE.md).
pub mod xfcurve;
/// The synth-script ABI contract. v149 single-source policy: the ONE copy
/// lives in synths/ (the same file include_str!'d into the binary and seeded
/// into user folders) — do not move it back to a src/ twin.
#[path = "../synths/synth_api.rs"]
pub mod synth_api;
pub mod ui;
pub mod vstedit;
pub mod vsthost;
pub mod wake;
#[cfg(target_os = "linux")]
pub mod wayland_swap;

pub use midi::{MidiAction, MidiBind, MidiMsg};

/// The public release version is Cargo.toml's version — read through
/// `env!("CARGO_PKG_VERSION")` (header, host reports, crash reports, the
/// settings footer's primary row). Single-source law: only the env! macro
/// may read it (pins v91_* hold the seam).
///
/// v325 (card t_3b671b9d): the internal series stamp (the `INTERNAL_VERSION`
/// constant, frozen at "v130" since v217) is RETIRED. It rendered under a
/// `dev chain:` label that promised the current chain while the freeze made
/// it ~191 passes stale — three user reports read it as "the app is old".
/// The chain number has no git source and keeping it accurate would mean
/// every pass editing this one line (the churn v217 froze it over);
/// per-build provenance is BUILD_STAMP's job alone. The settings footer now
/// shows exactly one version row.
///
/// v217 (card t_e894ae51): per-build provenance stamp — `git describe
/// --tags --match 'v[0-9]*' --always --dirty --abbrev=7` of the checkout
/// this binary was compiled from, or the sentinel `nogit` when git metadata
/// was unavailable at build time (release tarballs, hosts without git).
/// Baked by build.rs; it CHANGES with every commit, so one Settings-footer
/// screenshot proves which build is running (desktop freshness triage).
/// v325: the base is the latest RELEASE tag (v0.24.0 when v325 landed; it
/// moves with each release — the plain invocation saw only annotated tags
/// and pinned the base at v0.8.0). The footer's
/// PRIMARY row leads with the public version and carries this stamp
/// (`version: v<semver> · build <stamp>`). Pins v91_*/v217_*/v325_* hold
/// the wiring, sentinel, format.
pub const BUILD_STAMP: &str = env!("SLOOPER_BUILD_SHA");

/// Arm the vendor-teardown hush (v73/S8, shared body): SIGTRAP becomes
/// `_exit(0)`. Built for the production Unix path (below) and, as before,
/// for every test build on both OSes (`any(unix, test)` keeps Windows
/// release binaries free of it).
#[cfg(any(unix, test))]
fn arm_trap_handler() {
    const SIGTRAP: i32 = 5; // glibc/x86-64
    extern "C" {
        fn signal(signum: i32, handler: usize) -> usize;
        fn _exit(code: i32) -> !;
    }
    extern "C" fn exit_on_trap(_sig: i32) {
        unsafe { _exit(0) }
    }
    unsafe {
        signal(SIGTRAP, exit_on_trap as *const () as usize);
    }
}

/// Vendored plugins can trap at PROCESS EXIT: sfizz 1.2.3 leaks one
/// `Layer` per synth and its LeakDetector `__builtin_trap()`s from a
/// static destructor (sfizz-ui LeakDetector.h:60) — long after the
/// editor session ran perfectly, and long after our own last statement.
/// The user saw this as "slooper dies with Trace/breakpoint trap on
/// quit" whenever sfizz was resident (the S8 report class). Called by
/// `main` once the event loop has RETURNED: every slooper-side end
/// task (config saves on change, project autosave) is already done, so
/// the only thing left standing between us and a clean exit is vendor
/// static destruction. Mid-session SIGTRAPs stay fully fatal — the
/// handler is armed only after `eframe::run_native` returns. Built for
/// Windows TEST builds too (the suite-side helper below shares it; only
/// the Unix release binary leaves it out).
#[cfg(any(unix, test))]
pub fn hush_vendor_exit_trap() {
    static SET: std::sync::Once = std::sync::Once::new();
    SET.call_once(arm_trap_handler);
}

/// Test helper: the same hush, armed from every test-side plugin open
/// (the suite's own process exit would otherwise SIGTRAP after
/// "test result: ok", an outcome a static-destruction order lottery).
/// Mid-run traps after results printed still surface: without a
/// `test result:` line the chunk protocol FAILS the run.
#[cfg(test)]
pub fn test_hush_vendor_exit_trap() {
    hush_vendor_exit_trap();
}

/// Test helper: the REAL account home, immune to the `HOME` swaps that
/// sandboxed plugin tests perform mid-suite. Resolved from the passwd
/// database (uid-based), never from the environment.
#[cfg(test)]
pub fn test_real_home() -> String {
    use std::sync::OnceLock;
    static HOME: OnceLock<String> = OnceLock::new();
    HOME.get_or_init(|| {
        let uid = std::process::Command::new("id")
            .arg("-u")
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .and_then(|s| s.trim().parse::<u32>().ok());
        if let Some(u) = uid {
            if let Ok(pw) = std::fs::read_to_string("/etc/passwd") {
                for line in pw.lines() {
                    let f: Vec<&str> = line.split(':').collect();
                    if f.len() >= 6 && f[2].parse::<u32>() == Ok(u) {
                        return f[5].to_string();
                    }
                }
            }
        }
        std::env::var("HOME").unwrap_or_default()
    })
    .clone()
}

/// Test helper: the app binary, for tests that start it as a child process.
/// A staged path wins (`SLOOPER_PROBE_EXE` in Windows CI,
/// `CARGO_BIN_EXE_slooper` in Linux CI), then the one cargo built in this
/// test's own profile folder. Never the test binary, which would run the
/// suite again, and never build.rs's `SLOOPER_EXE_PATH`, which names
/// `release/` for every optimised profile. `None` when no app is built.
#[cfg(test)]
pub(crate) fn test_app_exe() -> Option<std::path::PathBuf> {
    ["SLOOPER_PROBE_EXE", "CARGO_BIN_EXE_slooper"]
        .iter()
        .find_map(|var| std::env::var_os(var).filter(|p| !p.is_empty()))
        .map(std::path::PathBuf::from)
        .or_else(|| {
            let app = profile_dir(&std::env::current_exe().ok()?)?
                .join(format!("slooper{}", std::env::consts::EXE_SUFFIX));
            app.is_file().then_some(app)
        })
}

/// `target/<profile>` of a test binary. Cargo puts those in `deps/`, or
/// since 1.101 in `build/<package>/<hash>/out/`.
#[cfg(test)]
fn profile_dir(test_exe: &std::path::Path) -> Option<&std::path::Path> {
    test_exe
        .ancestors()
        .find(|d| d.file_name().is_some_and(|n| n == "deps" || n == "build"))?
        .parent()
}

#[cfg(test)]
#[test]
fn v2850_profile_dir_in_both_cargo_layouts() {
    let dir = std::path::Path::new("build/t/citest");
    for exe in ["deps/slooper-1eb11f5f48bab1c2", "build/slooper/3a34ee59187603d0/out/slooper-3a34ee59187603d0"] {
        assert_eq!(profile_dir(&dir.join(exe)), Some(dir), "{exe}");
    }
}

/// Doc-lock for the AGENT-LOCKED README human header (v159, t_b0616ef0):
/// the block must stay byte-identical to its committed golden copy.
#[cfg(test)]
mod readme;

/// Per-thread counting allocator for lib-test binaries (v560: shared so a
/// second module can measure allocations — rustc allows ONE
/// `#[global_allocator]` per binary; theme/expr.rs v451 was the first
/// user, audio v560 the second).
#[cfg(test)]
mod testing_alloc;

/// v2690: files dragged onto the native Wayland window (vendor/winit).
#[cfg(all(test, target_os = "linux"))]
mod v2690_wayland_file_drop_tests;

/// Repo-hygiene pins (vNN series). These walk the checkout on disk — keep
/// them cheap: bounded dirs, nothing inside `target/` or `.git/`.
#[cfg(test)]
mod hygiene_tests {
    /// v144 (card t_57fde1e2): every file under `examples/` must be named
    /// UNAMBIGUOUSLY from at least one live in-tree source outside
    /// `examples/` itself — an `examples/<stem>` or `--example <stem>`
    /// needle — else it is a dead probe that costs `--all-targets` compile
    /// time on every CI push while nobody can tell it from a live tool.
    /// The finding was 13 zero-reference vNN-era probes (v16–v33 era, incl.
    /// oracle.c) sitting there for months; CHANGELOG prose deliberately
    /// does NOT count — history is not a pointer a rename/delete must honor.
    /// Wanted probe: keep the file AND a roster line in docs/AGENT-GUIDE.md.
    /// Rotten probe: delete it, archive the lore to the skill references.
    #[test]
    fn v144_examples_all_referenced() {
        use std::path::{Path, PathBuf};
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));

        fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
            if let Ok(rd) = std::fs::read_dir(dir) {
                for e in rd.flatten() {
                    let p = e.path();
                    if p.is_dir() {
                        walk(&p, out);
                    } else {
                        out.push(p);
                    }
                }
            }
        }

        let mut files: Vec<PathBuf> = Vec::new();
        for d in ["src", "tests", "docs", "scripts", "tools", ".github"] {
            walk(&root.join(d), &mut files);
        }
        for f in ["README.md", "build.rs", "Cargo.toml"] {
            let p = root.join(f);
            if p.is_file() {
                files.push(p);
            }
        }
        let mut blobs: Vec<Vec<u8>> = Vec::new();
        for p in &files {
            if let Ok(bytes) = std::fs::read(p) {
                blobs.push(bytes);
            }
        }

        let mut dead: Vec<String> = Vec::new();
        let mut seen = 0usize;
        for e in std::fs::read_dir(root.join("examples")).unwrap() {
            let p = e.unwrap().path();
            let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("");
            if ext != "rs" && ext != "c" {
                continue;
            }
            seen += 1;
            let stem = p.file_stem().unwrap().to_str().unwrap().to_string();
            let n1 = format!("examples/{stem}").into_bytes();
            let n2 = format!("--example {stem}").into_bytes();
            let found = blobs.iter().any(|b| {
                b.windows(n1.len()).any(|w| w == n1)
                    || b.windows(n2.len()).any(|w| w == n2)
            });
            if !found {
                dead.push(stem);
            }
        }
        // Fingerprint: if the dir ever vanishes this pin must not pass
        // vacuously on an empty roster.
        assert!(seen >= 9, "examples/ holds only {seen} probe files — roster shrank unexpectedly");
        assert!(
            dead.is_empty(),
            "dead example probes with zero `examples/<stem>` / `--example <stem>` \
             refs outside examples/ — delete them (lore to skill state-history) or \
             add a one-line pointer to the docs/AGENT-GUIDE.md roster: {dead:?}"
        );
    }

    /// v341 (card t_cf06dd20): examples/v33_load_probe.rs used to point its
    /// child-process guidance at a "v19 audit driver note" that exists
    /// nowhere in the tree. The real v19 audit driver IS in the tree:
    /// examples/plugin_one.rs ("v19: audit ONE plugin path in a dedicated
    /// process"). Pin all three legs of that contract so the pointer can
    /// never rot back into a phantom reference.
    #[test]
    fn v341_load_probe_points_at_real_v19_driver() {
        use std::path::Path;
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let probe = std::fs::read_to_string(root.join("examples/v33_load_probe.rs"))
            .expect("examples/v33_load_probe.rs vanished");
        // Negative leg: the dead "audit driver note" phrasing is gone.
        assert!(
            !probe.contains("audit driver note"),
            "v33_load_probe.rs references the phantom 'v19 audit driver note' again"
        );
        // Positive leg: the guidance names the real v19 audit driver file.
        assert!(
            probe.contains("examples/plugin_one.rs"),
            "v33_load_probe.rs no longer points at the real v19 audit driver (examples/plugin_one.rs)"
        );
        // Resolve leg: the pointer's target exists in this checkout.
        assert!(
            root.join("examples/plugin_one.rs").is_file(),
            "examples/plugin_one.rs vanished — v33_load_probe's pointer is dead"
        );
    }

    /// v347 (card t_75bf77a7): the vendored-winit `[patch.crates-io]` entry
    /// (the v11 fix for the X11 IM-focus `.expect()` panics that kill the
    /// whole DAW under panic=abort) applies ONLY to dependency requests its
    /// version satisfies. If a dep bump ever requests winit >=0.31, cargo
    /// silently drops the patch from the graph (a warning nobody gates on)
    /// and the BadMatch death class returns with every gate green. Pin: the
    /// lockfile resolves winit exactly once, FROM THE VENDORED PATH (a
    /// path-patched package carries NO `source =` line; a registry one
    /// does), at the vendored version, and the vendored tree still carries
    /// its `SLOOPER PATCH` markers. Red => re-derive per
    /// vendor/winit/VENDOR-NOTES.md (copy a fresh registry winit, re-apply
    /// the SLOOPER PATCH sites) and bump `[patch]`'s base to match.
    #[test]
    fn v347_vendored_winit_patch_is_applied() {
        use std::path::Path;
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let lock = std::fs::read_to_string(root.join("Cargo.lock")).expect("Cargo.lock");
        let norm = lock.replace("\r\n", "\n");
        let stanzas: Vec<&str> = norm
            .split("\n[[package]]\n")
            .filter(|b| b.lines().next() == Some("name = \"winit\""))
            .collect();
        assert_eq!(
            stanzas.len(),
            1,
            "Cargo.lock must resolve winit exactly once (a second copy means the [patch] \
             missed a dependency request); re-derive per vendor/winit/VENDOR-NOTES.md"
        );
        let st = stanzas[0];
        assert!(
            !st.lines().any(|l| l.starts_with("source =")),
            "winit resolves from a registry/git source, not vendor/winit — the \
             [patch.crates-io] entry went INERT (a dep now requests a winit version \
             the patch does not satisfy) and the v11 X11 focus-churn panic=abort death \
             is back; re-derive per vendor/winit/VENDOR-NOTES.md"
        );
        let ver = st
            .lines()
            .find_map(|l| l.strip_prefix("version = \""))
            .and_then(|v| v.strip_suffix('"'))
            .expect("winit stanza has a version");
        let vend = std::fs::read_to_string(root.join("vendor/winit/Cargo.toml"))
            .expect("vendor/winit/Cargo.toml vanished");
        assert!(
            vend.contains(&format!("version = \"{ver}\"")),
            "lock winit {ver} != vendor/winit/Cargo.toml version"
        );
        let ep = std::fs::read_to_string(
            root.join("vendor/winit/src/platform_impl/linux/x11/event_processor.rs"),
        )
        .expect("vendored X11 event_processor.rs vanished");
        assert!(
            ep.matches("SLOOPER PATCH").count() >= 2,
            "vendored winit lost its SLOOPER PATCH markers (FocusIn/FocusOut IM handlers) \
             — a blind re-vendor reverted the v11 fix"
        );
        // v2660: both drop paths report where the pointer is.
        let win = std::fs::read_to_string(
            root.join("vendor/winit/src/platform_impl/windows/drop_handler.rs"),
        )
        .expect("vendored Windows drop_handler.rs vanished");
        let sent = |src: &str, needle: &str| {
            src.lines().filter(|l| !l.trim_start().starts_with("//") && l.contains(needle)).count()
        };
        let xdnd = ep.split_once("atoms[XdndPosition]").expect("XDND handler").1;
        let xdnd = xdnd.split_once("atoms[XdndDrop]").expect("XDND drop").0;
        assert_eq!(sent(xdnd, "WindowEvent::CursorMoved"), 1, "X11 drags lost their pointer");
        assert_eq!(sent(&win, "drop_handler.send_cursor()"), 2, "Windows drags lost their pointer");
        // v3950: without this, unplugging a display goes unnoticed on X11.
        let mon = std::fs::read_to_string(
            root.join("vendor/winit/src/platform_impl/linux/x11/monitor.rs"),
        )
        .expect("vendored X11 monitor.rs vanished");
        assert_eq!(sent(&mon, "XESetWireToEvent)("), 1, "X11 display changes are dropped again");
    }

    /// v369: the package manifest must carry the clip-based DAW positioning
    /// (matching slooper.desktop and the deb/rpm text), not the retired
    /// 2023 looper line that cargo-metadata consumers republish.
    #[test]
    fn v369_cargo_manifest_describes_daw_not_looper() {
        let manifest = include_str!("../Cargo.toml");
        let desc_line = manifest
            .lines()
            .find(|l| l.starts_with("description = "))
            .expect("Cargo.toml has a description");
        assert!(
            desc_line.to_ascii_lowercase().contains("daw"),
            "Cargo.toml description lost DAW positioning: {desc_line}"
        );
        assert!(
            !desc_line.to_ascii_lowercase().contains("looper"),
            "Cargo.toml description regressed to looper-era branding: {desc_line}"
        );
        let kw_line = manifest
            .lines()
            .find(|l| l.starts_with("keywords = "))
            .expect("Cargo.toml has keywords");
        assert!(
            !kw_line.contains("looper") && kw_line.contains("daw"),
            "Cargo.toml keywords must carry daw and drop looper: {kw_line}"
        );
    }

}
