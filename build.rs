//! v42 build script: compiles the C++ exception-firewall shim
//! (`src/ffiguard/ffiguard.cpp`) into a static lib linked against the crate.
//! Skipped on Windows: native VST hosting there has no yabridge — and the
//! gnullvm cross-check gate stays free of a target C++ toolchain.

fn main() {
    println!("cargo:rerun-if-changed=src/ffiguard/ffiguard.cpp");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=build.rs");
    // v217 (card t_e894ae51): bake the per-build provenance stamp. Emitted
    // BEFORE the Windows early-return so winrel, gnullvm and the MSVC CI
    // all get a value (or the sentinel) — no git on the build host is a
    // normal fallback path, never a build failure.
    emit_build_stamp();
    // W7: bake the path of the slooper executable THIS build produces so
    // unit tests can re-exec it as a probe child (the test-harness binary
    // cannot re-exec itself — libtest would reject `--slooper-probe`).
    // Build scripts get CARGO_TARGET_DIR; the fallback is cargo's default.
    // EXE suffix from the TARGET cfg, not the build script's host consts.
    let target = std::env::var("CARGO_TARGET_DIR")
        .or_else(|_| std::env::var("CARGO_MANIFEST_DIR").map(|m| format!("{m}/target")))
        .unwrap_or_else(|_| "target".to_string());
    let profile = std::env::var("PROFILE").unwrap_or_else(|_| "debug".to_string());
    let sfx = if std::env::var("CARGO_CFG_WINDOWS").is_ok() {
        ".exe"
    } else {
        ""
    };
    println!("cargo:rustc-env=SLOOPER_EXE_PATH={target}/{profile}/slooper{sfx}");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        // W11: embed the app icon (+ version info; winresource 0.1.34 adds
        // no manifest by default on either path — proved: RT_MANIFEST 0 in
        // both built exes) into every Windows-targeted exe. Gated on
        // the TARGET OS, not cfg! — a build script's cfg! is the HOST.
        // cargo reports CARGO_CFG_TARGET_ENV=gnu for gnullvm, so winresource
        // takes its GNU/windres path there too and locates windres NEXT TO
        // the configured cross-linker (proved locally: .rsrc = 5xRT_ICON +
        // RT_GROUP_ICON + RT_VERSION in the cross-built exe). Best-effort
        // regardless: catch_unwind because WindowsResource::new() probes
        // toolchains, and a host with no resource compiler anywhere must
        // keep the gnullvm compile-check green with a warning, not a panic.
        let embed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut res = winresource::WindowsResource::new();
            res.set_icon("assets/icon.ico");
            res.compile()
        }));
        if embed.map_or(true, |r| r.is_err()) {
            println!(
                "cargo:warning=winresource skipped (no resource compiler for \
                 this target) — slooper.exe ships without the embedded icon"
            );
        }
        // v770 (t_a1ecf124): MSVC only (the gnullvm cross-check stays free
        // of a target C++ toolchain). The shipped exe still links NO shim on
        // Windows; this archive holds the throw-measurement fixtures + a
        // candidate twin of the shim, linked by cfg(test) ONLY (ffiguard.rs).
        if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
            cc::Build::new()
                .cpp(true)
                .file("src/ffiguard/ffiguard.cpp")
                .file("src/ffiguard/ffiguard_test.cpp")
                .warnings(false)
                .cargo_metadata(false)
                .compile("slooper_ffiguard_test");
            println!(
                "cargo:rustc-link-search=native={}",
                std::env::var("OUT_DIR").unwrap()
            );
            println!("cargo:rerun-if-changed=src/ffiguard/ffiguard_test.cpp");
        }
        return;
    }
    cc::Build::new()
        .cpp(true)
        .file("src/ffiguard/ffiguard.cpp")
        .opt_level(2)
        .warnings(false)
        .compile("slooper_ffiguard");
    // v362: throw fixtures live in their own archive; cargo_metadata(false) =
    // no unconditional link-lib (only cfg(test) #[link]s it).
    cc::Build::new()
        .cpp(true)
        .file("src/ffiguard/ffiguard_test.cpp")
        .opt_level(2)
        .warnings(false)
        .cargo_metadata(false)
        .compile("slooper_ffiguard_test");
    println!(
        "cargo:rustc-link-search=native={}",
        std::env::var("OUT_DIR").unwrap()
    );
    println!("cargo:rerun-if-changed=src/ffiguard/ffiguard_test.cpp");
}

/// v217 (card t_e894ae51): bake `git describe` of the checkout being built
/// into `SLOOPER_BUILD_SHA` (read at compile time as `crate::BUILD_STAMP`,
/// painted by the settings footer). v325 (card t_3b671b9d): `--tags --match
/// 'v[0-9]*'` — the base is the latest RELEASE tag (v0.24.0), not the only
/// annotated tag the plain invocation saw (v0.8.0 — 29 of the 30 release
/// tags are lightweight), and non-release tags (rollback markers like
/// `pre-v311-backmerge`, measured CLOSER to HEAD than v0.24.0) never become
/// the base. A fixed `--abbrev` length keeps releases byte-deterministic
/// per commit — a
/// byte-identical checkout must produce a byte-identical binary, that is
/// exactly how the desktop-freshness triage (skill Triage-1) proves a
/// rebuild matches an install. ANY failure (no git binary, not a repo,
/// non-zero status, empty or non-UTF8 output) falls back to the sentinel
/// `nogit`: never empty, never panics. Pins v217_* hold the seams.
fn emit_build_stamp() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".to_string());
    // Cache invalidation: watch the files git resolves HEAD through, so a
    // commit/checkout re-runs this script and a warm target dir can never
    // serve a stale stamp. Only EXISTING files: a non-existent
    // rerun-if-changed path makes cargo re-run the script on every build,
    // recompiling the C++ firewall shim each time (dev-loop poison).
    if let Ok(out) = std::process::Command::new("git")
        .args(["rev-parse", "--git-dir"])
        .current_dir(&dir)
        .output()
    {
        if out.status.success() {
            let rel = String::from_utf8_lossy(&out.stdout).trim().to_string();
            let git_dir = std::path::Path::new(&dir).join(rel);
            let head = git_dir.join("HEAD");
            if head.is_file() {
                println!("cargo:rerun-if-changed={}", head.display());
                if let Ok(txt) = std::fs::read_to_string(&head) {
                    if let Some(r) = txt.trim().strip_prefix("ref: ") {
                        let rf = git_dir.join(r.trim());
                        if rf.is_file() {
                            println!("cargo:rerun-if-changed={}", rf.display());
                        }
                    }
                }
            }
            let packed = git_dir.join("packed-refs");
            if packed.is_file() {
                println!("cargo:rerun-if-changed={}", packed.display());
            }
        }
    }
    let stamp = match std::process::Command::new("git")
        .args(["describe", "--tags", "--match", "v[0-9]*", "--always", "--dirty", "--abbrev=7"])
        .current_dir(&dir)
        .output()
    {
        Ok(o) if o.status.success() => {
            let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
            if s.is_empty() {
                "nogit".to_string()
            } else {
                s
            }
        }
        _ => "nogit".to_string(),
    };
    println!("cargo:rustc-env=SLOOPER_BUILD_SHA={stamp}");
}
