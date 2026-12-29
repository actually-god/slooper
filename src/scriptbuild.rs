//! v248: shared build machinery for the bundled script compilations
//! (`fx` effects + `synth` instruments). A cold tree — first CI run of a
//! commit, first launch after an install — compiles ~32 small rustc cdylibs
//! (every `fx::EXAMPLES` effect + every `synth::BUNDLED` `.rs`). They used to run strictly one at
//! a time: the fx registry compiles in its rescan loop order, and the synth
//! registry additionally serialized every `compile_synth` behind one global
//! mutex ("test threads must not write the same `.tmp` sidecar" — true, but
//! the lock covers far more ground than the one sidecar that is actually
//! shared). OPT-R2 sweep finding #7 asked for a pool; the contention battery
//! (16-core host, the 32 bundled scripts at v248) measured
//! `P1 2.55 s | P4 0.69 s | P8 0.48 s | P16 0.41 s, 0 failures at any width`
//! — parallelism is near-linear up to the core count, so the pool cap is
//! `min(available_parallelism, 8)` (CI runners have 4; memory stays bounded).
//!
//! Used by both registries:
//! - [`rustc_command`] — the only way slooper starts rustc.
//! - [`compile_mutex_for`] — per-ARTIFACT build locks keyed by the staging
//!   sidecar path (the real shared resource). Same artifact = still fully
//!   serialized (that was the global lock's actual job); different artifacts
//!   never wait on each other — which is what makes the pool safe.
//! - [`run_bounded`] — a std-only bounded worker pool (no new deps, no
//!   crates.io thread-pool) for exactly the blocking `Command::output`
//!   phase. Loading/validating the built libraries stays SEQUENTIAL on the
//!   rescan thread: dlopen policy (never dlclose, editor probes, loader
//!   lock) stays untouched.
//! - [`flush`], [`damaged`] and [`open_build`] — a cached build that a power
//!   cut left empty, zeroed or cut short is built again (v2350).
//!
//! Keying law (W14 mixed-separator lesson): callers must pass artifact
//! paths built by the SAME stamped-artifact builder, so equal artifacts
//! produce byte-equal keys. The registries do exactly that.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// The `rustc` to run, without a window of its own. Every rustc start goes
/// through here (pin: `v2330_every_rustc_start_is_hidden`).
///
/// slooper is a GUI program on Windows and has no console, so Windows gives
/// a console child such as rustc a new, visible one: the first launch, which
/// builds every bundled script, was covered by an empty terminal. With
/// `CREATE_NO_WINDOW` that console exists but is never shown, and the linker
/// rustc starts inherits it.
pub fn rustc_command() -> Command {
    #[allow(unused_mut)] // only the Windows build changes it
    let mut cmd = Command::new("rustc");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(windows::Win32::System::Threading::CREATE_NO_WINDOW.0);
    }
    cmd
}

/// Upper bound on simultaneous rustc children. Beyond ~8 the measured
/// compiles stop speeding up (0.48 s -> 0.41 s) while every child keeps a
/// several-hundred-MB LLVM working set alive.
pub const COMPILE_POOL_CAP: usize = 8;

/// Worker count for a batch: machine parallelism capped at
/// [`COMPILE_POOL_CAP`], never below 1.
pub fn pool_cap() -> usize {
    std::thread::available_parallelism()
        .map(|c| c.get().min(COMPILE_POOL_CAP))
        .unwrap_or(1)
        .max(1)
}

/// Run every item through `f` on at most [`pool_cap`] worker threads, and
/// return the results POSITIONALLY ALIGNED with `items` (a job's slot is
/// written only by the worker that took it). Panics in `f` propagate out of
/// the scope, so a lost slot can never be silently read. Used ONLY for the
/// blocking compile phase — never for RT-path work.
pub fn run_bounded<T, R, F>(items: &[T], f: F) -> Vec<R>
where
    T: Sync,
    R: Send,
    F: Fn(&T) -> R + Sync,
{
    let n = items.len();
    if n == 0 {
        return Vec::new();
    }
    let workers = pool_cap().min(n);
    if workers == 1 {
        return items.iter().map(&f).collect();
    }
    let next = AtomicUsize::new(0);
    let slots: Vec<Mutex<Option<R>>> = (0..n).map(|_| Mutex::new(None)).collect();
    let f = &f;
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= n {
                    break;
                }
                let r = f(&items[i]);
                let mut slot = slots[i].lock().unwrap_or_else(|p| p.into_inner());
                *slot = Some(r);
            });
        }
    });
    slots
        .into_iter()
        .map(|m| {
            m.into_inner()
                .unwrap_or_else(|p| p.into_inner())
                .expect("scriptbuild: worker must fill every job slot")
        })
        .collect()
}

/// The per-artifact build mutex guarding `out`'s staging sidecar and final
/// rename. Keyed by the `.tmp` sidecar path — the one file two same-stamp
/// builders would interleave writes on — so equal artifacts share one lock
/// while distinct artifacts never contend. Entries live for the process and
/// are never evicted: ~220 bytes per DISTINCT stamped artifact path built this
/// run (measured 219 B/entry at 100k entries), so the map grows with script
/// EDITS, not with rescans of an unchanged folder. A lock for a pruned
/// artifact is harmless. Pin: `v248_compile_mutex_is_per_artifact`.
pub fn compile_mutex_for(out: &Path) -> Arc<Mutex<()>> {
    // Option-HashMap because std HashMap::new is not const (RandomState).
    static LOCKS: Mutex<Option<HashMap<PathBuf, Arc<Mutex<()>>>>> = Mutex::new(None);
    let key = crate::paths::build_sidecar(out, "tmp");
    let mut guard = LOCKS.lock().unwrap_or_else(|p| p.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    Arc::clone(map.entry(key).or_insert_with(|| Arc::new(Mutex::new(()))))
}

/// Compiles one script (first path) into one artifact (second path).
pub type BuildFn = fn(&Path, &Path) -> Result<(), String>;

/// Write a finished build to disk before it gets its final name. Without
/// this a power cut can leave that name on a file of zeros. Best effort: a
/// failure only loses the guarantee, and [`damaged`] catches the result.
pub fn flush(tmp: &Path) {
    // Windows flushes only through a handle opened for writing.
    if let Ok(f) = std::fs::OpenOptions::new().write(true).open(tmp) {
        let _ = f.sync_all();
    }
}

/// True when the file cannot be a whole library: empty, zeroed or cut short.
/// Must run BEFORE the library is opened: the system maps a cut file without
/// complaint and slooper then dies on SIGBUS or SIGSEGV. Reads only the
/// headers, so a hole in the middle of a file goes unnoticed.
pub fn damaged(lib: &Path) -> bool {
    !headers_match_size(lib).unwrap_or(false)
}

/// `None` = unreadable, or a header points outside the file.
fn headers_match_size(lib: &Path) -> Option<bool> {
    let mut f = std::fs::File::open(lib).ok()?;
    let len = f.metadata().ok()?.len();
    let mut read = |at: u64, n: usize| -> Option<Vec<u8>> {
        let mut b = vec![0; n];
        f.seek(SeekFrom::Start(at)).ok()?;
        f.read_exact(&mut b).ok()?;
        Some(b)
    };
    let u16_at = |b: &[u8], i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
    let u32_at = |b: &[u8], i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    let head = read(0, 64)?;
    if head.starts_with(b"\x7fELF") {
        if head[4..6] != [2, 1] {
            return Some(true); // not 64-bit little-endian: left to the loader
        }
        // The section table is the last thing in the file. Its entry for the
        // section names is a string table (type 3) unless the tail is zeroed.
        let at = u64::from_le_bytes(head[40..48].try_into().ok()?);
        let (size, count, names) = (u16_at(&head, 58), u16_at(&head, 60), u16_at(&head, 62));
        let table = read(at, size as usize * count as usize)?;
        let entry = table.get(size as usize * names as usize..)?;
        return Some(entry.get(4..8)? == [3, 0, 0, 0]);
    }
    if head.starts_with(b"MZ") {
        let at = u32_at(&head, 60) as u64;
        let pe = read(at, 24)?;
        let (count, optional) = (u16_at(&pe, 6), u16_at(&pe, 20));
        if !pe.starts_with(b"PE\0\0") || count == 0 {
            return Some(false);
        }
        for s in read(at + 24 + optional as u64, count as usize * 40)?.as_chunks::<40>().0 {
            let (size, start) = (u32_at(s, 16) as u64, u32_at(s, 20) as u64);
            if start + size > len {
                return Some(false);
            }
            // The last section Windows maps; it never starts with zeros.
            if s.starts_with(b".reloc\0") && size >= 8 && read(start, 8)? == [0; 8] {
                return Some(false);
            }
        }
        return Some(true);
    }
    Some(!cfg!(any(windows, target_os = "linux")))
}

/// Open the build at `lib`. `cached` is the script behind a build this scan
/// did not make itself: if the system refuses that build, it is built once
/// more and opened again.
///
/// A build that still does not open leaves its error in the `.failed` file,
/// and is then not built again on later scans. The next successful build of
/// the script removes that file (`prune_stale` in both registries).
///
/// # Safety
/// Opening a library runs its initializers.
pub unsafe fn open_build(
    lib: &Path,
    cached: Option<&Path>,
    build: BuildFn,
) -> Result<libloading::Library, String> {
    let open = || unsafe { libloading::Library::new(lib) }.map_err(|e| e.to_string());
    let failed = crate::paths::build_sidecar(lib, "failed");
    let mut res = open();
    if let (Err(_), Some(src), false) = (&res, cached, failed.is_file()) {
        build(src, lib)?;
        res = open();
    }
    if let Err(e) = &res {
        let _ = std::fs::write(failed, e);
    }
    res
}

/// v2350 pins: the ways a finished build goes bad. The last one keeps valid
/// headers, so only the system's own loader refuses it.
#[cfg(test)]
pub(crate) fn test_damage(good: &[u8]) -> [(&'static str, Vec<u8>); 7] {
    let n = good.len();
    let zero_from = |at: usize| [&good[..at], &vec![0; n - at][..]].concat();
    let mut machine = good.to_vec();
    let at = if good.starts_with(b"MZ") {
        u32::from_le_bytes(good[60..64].try_into().unwrap()) as usize + 4
    } else {
        18
    };
    machine[at..at + 2].copy_from_slice(&[0xff, 0x7f]);
    [
        ("zeroed", vec![0; n]),
        ("empty", Vec::new()),
        ("cut100", good[..100].to_vec()),
        ("cut4096", good[..4096].to_vec()),
        ("cuthalf", good[..n / 2].to_vec()),
        ("zerotail", zero_from(4096)),
        ("machine", machine),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn v248_rescans_wired_to_pool() {
        // Rot detector: BOTH registries' rescan must actively dispatch the
        // compile jobs through scriptbuild::run_bounded. The behavior pins
        // cannot catch a silently re-serialized rescan (the per-file solo
        // compile fallback preserves behavior while killing the pool), so
        // this pins the wiring itself. Comment-stripped + concat-split
        // needles; the span ends at each rescan's first following fn.
        let marker = ["scriptbuild::run_", "bounded("].concat();
        for (path, end_anchor) in [("src/synth.rs", "fn rejected_synth"), ("src/fx.rs", "fn load_effect")] {
            let src = std::fs::read_to_string(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(path),
            )
            .unwrap();
            let code: String = src
                .lines()
                .filter(|l| !l.trim_start().starts_with("//"))
                .collect::<Vec<_>>()
                .join("\n");
            let i = code
                .find("pub fn rescan")
                .unwrap_or_else(|| panic!("{path}: rescan anchor gone"));
            let rel = code[i..]
                .find(end_anchor)
                .unwrap_or_else(|| panic!("{path}: end anchor {end_anchor} gone"));
            let body = &code[i..i + rel];
            assert!(
                body.contains(&marker),
                "{path}: rescan no longer dispatches compiles through the pool"
            );
        }
    }

    #[test]
    fn v248_run_bounded_aligns_and_runs_once() {
        // Jobs deliberately FINISH out of submission order (the first few
        // sleep) — results must still come back positionally aligned, and
        // every job must execute exactly once.
        let hits = AtomicUsize::new(0);
        let items: Vec<u64> = (0..12).collect();
        let out = run_bounded(
            &items,
            |i| {
                hits.fetch_add(1, Ordering::Relaxed);
                if *i < 4 {
                    std::thread::sleep(Duration::from_millis(60));
                }
                i * 2
            },
        );
        assert_eq!(hits.load(Ordering::Relaxed), 12);
        assert_eq!(out, (0..12u64).map(|i| i * 2).collect::<Vec<_>>());
    }

    #[test]
    fn v248_run_bounded_caps_concurrency() {
        // The high-water mark of simultaneously running jobs never exceeds
        // the documented cap, even with 4× the cap worth of jobs.
        let cap = pool_cap();
        let inflight = AtomicUsize::new(0);
        let hi = AtomicUsize::new(0);
        let items: Vec<u64> = (0..(cap * 4) as u64).collect();
        let n = run_bounded(
            &items,
            |_| {
                let now = inflight.fetch_add(1, Ordering::SeqCst) + 1;
                hi.fetch_max(now, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(30));
                inflight.fetch_sub(1, Ordering::SeqCst);
            },
        );
        assert_eq!(n.len(), cap * 4);
        assert!(hi.load(Ordering::SeqCst) <= cap, "peak {}", hi.load(Ordering::SeqCst));
        if cap > 1 {
            assert!(hi.load(Ordering::SeqCst) >= 2, "pool must actually overlap jobs");
        }
    }

    #[test]
    fn v248_compile_mutex_is_per_artifact() {
        // THE safety property the pool replaces the global lock with:
        // same artifact -> same lock (staging sidecar stays serialized);
        // different artifacts -> independent locks (never block each other).
        let dir = std::env::temp_dir().join("sb-v248-locks");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join(format!("kick.{}", crate::paths::dylib_ext()));
        let b = dir.join(format!("snare.{}", crate::paths::dylib_ext()));

        let ma = compile_mutex_for(&a);
        assert!(
            Arc::ptr_eq(&ma, &compile_mutex_for(&a)),
            "same artifact must share one lock"
        );
        let mb = compile_mutex_for(&b);
        assert!(!Arc::ptr_eq(&ma, &mb), "distinct artifacts must not share");

        let held = ma.lock().unwrap_or_else(|p| p.into_inner());
        let (tx, rx) = mpsc::channel();
        let t = std::thread::spawn(move || {
            let _g = mb.lock().unwrap_or_else(|p| p.into_inner());
            tx.send(()).unwrap();
        });
        // Different artifact: must NOT wait on the held lock...
        rx.recv_timeout(Duration::from_secs(5))
            .expect("distinct artifact blocked behind a held lock");
        // ...while the SAME artifact must block until release.
        let ma2 = compile_mutex_for(&a);
        let (tx2, rx2) = mpsc::channel();
        let t2 = std::thread::spawn(move || {
            let _g = ma2.lock().unwrap_or_else(|p| p.into_inner());
            tx2.send(()).unwrap();
        });
        assert!(
            rx2.recv_timeout(Duration::from_millis(300)).is_err(),
            "second acquirer of the SAME artifact must block"
        );
        drop(held);
        rx2.recv_timeout(Duration::from_secs(5))
            .expect("same-artifact acquirer must proceed after release");
        t.join().unwrap();
        t2.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Source with comment lines and all whitespace removed, so neither a
    /// commented-out line nor a line break inside a call can fool a needle.
    fn squeezed(src: &str) -> String {
        src.lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .flat_map(|l| l.chars().filter(|c| !c.is_whitespace()))
            .collect()
    }

    #[test]
    fn v2330_every_rustc_start_is_hidden() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        // Every use of the program name as a whole string, in any file: it
        // may start rustc only in the helper. A variable holding the name
        // is caught too. Needles are split so this test never matches itself.
        let names = [concat!("\"ru", "stc\""), concat!("\"ru", "stc.exe\"")];
        let mut starts = Vec::new();
        let mut dirs = vec![root.clone()];
        while let Some(dir) = dirs.pop() {
            for e in std::fs::read_dir(&dir).expect("src tree readable") {
                let p = e.expect("dir entry").path();
                if p.is_dir() {
                    dirs.push(p);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    let code = squeezed(&std::fs::read_to_string(&p).expect("source readable"));
                    for name in names {
                        for (at, _) in code.match_indices(name) {
                            // Searching an error text for the word is fine.
                            if !code[..at].ends_with("contains(") {
                                starts.push(p.strip_prefix(&root).unwrap().to_path_buf());
                            }
                        }
                    }
                }
            }
        }
        assert_eq!(
            starts,
            [PathBuf::from("scriptbuild.rs")],
            "start rustc through scriptbuild::rustc_command(), or Windows shows a console window"
        );

        // The three known callers use it, and it asks for no window.
        for (file, calls) in [("fx.rs", 2), ("synth.rs", 1)] {
            let code = squeezed(&std::fs::read_to_string(root.join(file)).unwrap());
            let n = code.matches(concat!("=rustc_", "command()")).count();
            assert_eq!(n, calls, "{file}: rustc_command() calls");
        }
        let me = std::fs::read_to_string(root.join("scriptbuild.rs")).unwrap();
        let body = me.split(concat!("pub fn rustc_", "command()")).nth(1).unwrap();
        let body = squeezed(body.split("\n}\n").next().unwrap());
        assert!(
            body.contains("#[cfg(windows)]")
                && body.contains(concat!("cmd.creation_", "flags(windows::"))
                && body.contains(concat!("CREATE_NO_", "WINDOW.0);")),
            "rustc_command() lost its no-window flag: {body}"
        );
    }

    #[test]
    fn v2330_rustc_command_runs_rustc() {
        let out = rustc_command().arg("--version").output().expect("rustc starts");
        assert!(out.status.success());
        assert!(String::from_utf8_lossy(&out.stdout).contains("rustc"));
    }

    /// A whole build passes and every damaged one is caught before opening.
    #[test]
    fn v2350_damaged_builds_are_told_from_whole_ones() {
        let dir = std::env::temp_dir().join("sb-v2350-damaged");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("one.rs");
        std::fs::write(&src, "#[no_mangle]\npub extern \"C\" fn v2350() -> u32 { 7 }\n").unwrap();
        let lib = dir.join(format!("one.{}", crate::paths::dylib_ext()));
        let out = rustc_command().args(["--crate-type", "cdylib", "-o"]).arg(&lib).arg(&src).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        assert!(!damaged(&lib), "a whole build must pass, or it is rebuilt on every scan");
        for (what, bytes) in test_damage(&std::fs::read(&lib).unwrap()) {
            let p = dir.join(format!("{what}.{}", crate::paths::dylib_ext()));
            std::fs::write(&p, bytes).unwrap();
            assert_eq!(damaged(&p), what != "machine", "{what}");
        }
        assert!(damaged(&dir.join("missing")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v2350_refused_build_is_rebuilt_once_and_only_once() {
        static BUILDS: AtomicUsize = AtomicUsize::new(0);
        fn build(_: &Path, out: &Path) -> Result<(), String> {
            BUILDS.fetch_add(1, Ordering::SeqCst);
            std::fs::write(out, "still not a library").map_err(|e| e.to_string())
        }
        let dir = std::env::temp_dir().join("sb-v2350-once");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("one.rs");
        let open = |lib: &Path, cached| {
            let e = unsafe { open_build(lib, cached, build) }.expect_err("not a library");
            assert!(!e.is_empty());
            BUILDS.load(Ordering::SeqCst)
        };
        let lib = dir.join(format!("cached.{}", crate::paths::dylib_ext()));
        std::fs::write(&lib, "not a library").unwrap();
        assert_eq!(open(&lib, Some(&src)), 1, "a refused cached build is built again");
        assert_eq!(open(&lib, Some(&src)), 1, "but not on every scan");
        // A build this scan just made is not repeated, now or later.
        let lib = dir.join(format!("fresh.{}", crate::paths::dylib_ext()));
        std::fs::write(&lib, "not a library").unwrap();
        assert_eq!(open(&lib, None), 1);
        assert_eq!(open(&lib, Some(&src)), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// No test can cut the power, so this checks the code: both registries
    /// flush the finished build before it gets its final name.
    #[test]
    fn v2350_builds_are_flushed_before_the_rename() {
        for (file, start) in [("fx.rs", "fn compile_effect("), ("synth.rs", "fn compile_synth(")] {
            let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join(file)).unwrap();
            let body = squeezed(src.split(start).nth(1).unwrap().split("\n}\n").next().unwrap());
            let flush = body.find("crate::scriptbuild::flush(&tmp);").unwrap_or_else(|| panic!("{file}: no flush"));
            assert!(flush < body.find("std::fs::rename(&tmp,out)").unwrap(), "{file}: flush comes first");
        }
    }
}
