//! v42: the C++ exception firewall around every plugin-library call.
//!
//! WHY: a dying plugin bridge (measured on a dead yabridge host) throws a
//! C++ exception from inside the plugin library on the calling thread. The
//! exception cannot be caught by Rust; the unwinder reaches `std::terminate`
//! and the whole DAW dies with the user's session. The catch has to be a
//! C++ frame — see `src/ffiguard/ffiguard.cpp`, compiled by `build.rs`.
//!
//! THE RULE: anything that crosses into a `dlopen`ed plugin library
//! (VST2/VST3 dispatch, process, editor ops, instantiation, drops) runs
//! inside [`guarded`]. A caught throw means the entry is wedged: callers
//! surface it and stop using that entry (the plugin entry itself is HELD,
//! never dropped on the spot — a throw may have left its internals dead).
//!
//! v790 (card t_9502ab25): the shim now ships on native Windows (MSVC) too.
//! Measured on windows-latest (v770): without it a plugin C++ throw through
//! `guarded` is a fast-fail (0xc0000409, NO minidump, `catch_unwind` cannot
//! help). `build.rs` compiles the same `ffiguard.cpp` with an EXPLICIT
//! `/EHsc` there: C++ exceptions ONLY. An access violation (SEH) is
//! deliberately NOT swallowed — `catch(...)` over a faulting plugin would
//! leave its state undefined and hide the crash; it still reaches
//! `crash.rs`' unhandled-exception filter and writes the minidump.
//!
//! Only the gnullvm (`target_env = "gnu"` on Windows) cross-check build
//! compiles the fallback [`guarded`] (direct call, no shim): that gate must
//! not require a target C++ toolchain.

/// True when a real catch shim is linked in (unix + Windows MSVC).
pub const GUARD: bool = cfg!(not(all(windows, target_env = "gnu")));

#[cfg(not(all(windows, target_env = "gnu")))]
pub fn guarded<R, F: FnOnce() -> R>(f: F) -> Result<R, String> {
    use std::ffi::c_void;
    extern "C" {
        // C-unwind: a C++ throw must be able to UNWIND THROUGH the thunk
        // frame into the catch in fg_try_call. Plain extern "C" got a
        // panic_cannot_unwind guard emitted (rustc 1.99), aborting the
        // process instead — which is exactly the yabridge-death scenario
        // this firewall exists to survive.
        fn fg_try_call(
            fun: extern "C-unwind" fn(*mut c_void),
            ctx: *mut c_void,
            err: *mut i8,
            errlen: i32,
        ) -> i32;
    }
    struct Pack<F, R> {
        f: Option<F>,
        out: Option<R>,
    }
    extern "C-unwind" fn thunk<F: FnOnce() -> R, R>(p: *mut c_void) {
        // Only ever entered through fg_try_call; a C++ exception is caught
        // out there, so this frame is unwound THROUGH, never returned to.
        let pack = unsafe { &mut *(p as *mut Pack<F, R>) };
        if let Some(f) = pack.f.take() {
            pack.out = Some(f());
        }
    }
    let mut pack = Pack {
        f: Some(f),
        out: None,
    };
    let mut msg = [0i8; 512];
    let r = unsafe {
        fg_try_call(
            thunk::<F, R>,
            &mut pack as *mut _ as *mut c_void,
            msg.as_mut_ptr(),
            msg.len() as i32,
        )
    };
    match r {
        0 => pack
            .out
            .take()
            .ok_or_else(|| "fg_try_call returned OK without running the thunk".into()),
        1 => {
            // The shim wrote an NUL-terminated what() into `msg`.
            let mut bytes: Vec<u8> = msg.iter().map(|b| *b as u8).collect();
            if let Some(z) = bytes.iter().position(|b| *b == 0) {
                bytes.truncate(z);
            }
            let s = String::from_utf8_lossy(&bytes).into_owned();
            if s.is_empty() {
                Err("plugin threw std::exception (no message)".into())
            } else {
                Err(s)
            }
        }
        _ => Err("plugin threw an unknown C++ exception".into()),
    }
}

#[cfg(all(windows, target_env = "gnu"))]
pub fn guarded<R>(f: impl FnOnce() -> R) -> Result<R, String> {
    // gnullvm cross-check build: no shim (no target C++ toolchain) — direct call.
    Ok(f())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(all(windows, target_env = "gnu")))]
    #[link(name = "slooper_ffiguard_test", kind = "static")]
    extern "C-unwind" {
        fn fg_raise_std(ctx: *mut std::ffi::c_void);
        fn fg_raise_other(ctx: *mut std::ffi::c_void);
    }

    /// The whole crash fix rides on THIS: a C++ exception thrown from a
    /// C-callable frame, crossing a real Rust frame (the thunk), must land
    /// in `Err` with the process alive. If unwinding tables ever disappear
    /// (e.g. someone flips the release profile back to panic = "abort"),
    /// this test ABORTS the test process — loud, not silent.
    #[cfg(not(all(windows, target_env = "gnu")))]
    #[test]
    fn v42_ffiguard_catches_std_exception() {
        let r = guarded(|| unsafe { fg_raise_std(std::ptr::null_mut()) });
        let e = r.expect_err("the throw must surface as Err");
        assert!(
            e.contains("ffiguard test throw"),
            "what() must survive the trip: {e}"
        );
    }

    #[cfg(not(all(windows, target_env = "gnu")))]
    #[test]
    fn v42_ffiguard_catches_foreign_and_keeps_working() {
        let r = guarded(|| unsafe { fg_raise_other(std::ptr::null_mut()) });
        assert!(r.is_err());
        // The world still turns after a caught throw.
        assert_eq!(guarded(|| 7u32 * 6).unwrap(), 42);
    }

    // ===================================================== v770 / v790
    // Windows (MSVC) throw matrix THROUGH THE REAL `guarded`. Each case runs
    // in a CHILD (this same libtest exe re-run with --exact + an env var)
    // because a fatal case kills its process; the parent bounds the wait and
    // prints one `V770-VERDICT` line per case. v770 measured the no-shim
    // build (cxx_direct = 0xc0000409 fast-fail, no minidump); v790 ships the
    // shim and pins the new contract per row.
    #[cfg(all(windows, target_env = "msvc"))]
    #[link(name = "slooper_ffiguard_test", kind = "static")]
    extern "C-unwind" {
        fn fg_raise_av(ctx: *mut std::ffi::c_void);
    }

    #[cfg(all(windows, target_env = "msvc"))]
    const V770_CASES: &[&str] = &[
        "cxx_direct",       // C++ throw through `guarded` -> Err, process lives
        "cxx_catch_unwind", // ... wrapped in std::panic::catch_unwind: still Err
        "av_direct",        // access violation: NOT swallowed -> minidump + death
    ];

    /// Run one case in THIS process (child mode). Prints the AFTER marker
    /// only if control returns to Rust.
    #[cfg(all(windows, target_env = "msvc"))]
    fn v770_run_case(case: &str) {
        use std::io::Write;
        use std::panic::{catch_unwind, AssertUnwindSafe};
        let np = std::ptr::null_mut();
        let say = |s: String| {
            println!("V770-AFTER {case}: {s}");
            let _ = std::io::stdout().flush();
        };
        println!("V770-BEFORE {case}");
        let _ = std::io::stdout().flush();
        match case {
            "cxx_direct" => {
                let r = guarded(|| unsafe { fg_raise_std(np) });
                say(format!("err={:?}", r.err()));
            }
            "av_direct" => {
                let r = guarded(|| unsafe { fg_raise_av(np) });
                say(format!("returned {:?}", r.is_ok()));
            }
            "cxx_catch_unwind" => {
                let r = catch_unwind(AssertUnwindSafe(|| guarded(|| unsafe { fg_raise_std(np) })));
                say(format!("panicked={} err={:?}", r.is_err(), r.ok().and_then(|g| g.err())));
            }
            other => say(format!("unknown case {other}")),
        }
    }

    #[cfg(all(windows, target_env = "msvc"))]
    #[test]
    fn v770_w14_windows_throw_matrix() {
        if let Ok(case) = std::env::var("SLOOPER_V770_CASE") {
            // Child mode: arm the REAL crash backstop (minidump filter),
            // quiet + into the dir the parent named.
            crate::crash::install();
            v770_run_case(&case);
            return;
        }
        use std::io::Read;
        use std::process::{Command, Stdio};
        use std::time::{Duration, Instant};
        let exe = std::env::current_exe().expect("harness exe");
        // case -> (after-marker reached, exit code, minidumps, stdout)
        let mut got = std::collections::BTreeMap::new();
        for case in V770_CASES {
            let dir = std::env::temp_dir().join(format!("v770-crash-{case}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let mut child = Command::new(&exe)
                .args([
                    "--exact",
                    "ffiguard::tests::v770_w14_windows_throw_matrix",
                    "--nocapture",
                    "--test-threads=1",
                ])
                .env("SLOOPER_V770_CASE", case)
                .env("SLOOPER_CRASH_QUIET", "1")
                .env("SLOOPER_CRASH_DIR", &dir)
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .expect("spawn child");
            let t0 = Instant::now();
            let status = loop {
                if let Some(s) = child.try_wait().expect("try_wait") {
                    break Some(s);
                }
                if t0.elapsed() > Duration::from_secs(90) {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                std::thread::sleep(Duration::from_millis(50));
            };
            let mut out = String::new();
            if let Some(mut so) = child.stdout.take() {
                let _ = so.read_to_string(&mut out);
            }
            let after = out.lines().any(|l| l.starts_with("V770-AFTER"));
            let dumps = std::fs::read_dir(&dir)
                .map(|d| {
                    d.filter_map(|e| e.ok())
                        .filter(|e| e.path().extension().is_some_and(|x| x == "dmp"))
                        .count()
                })
                .unwrap_or(0);
            let code = status.and_then(|s| s.code());
            // Direct stderr write: libtest's capture only intercepts the
            // print macros, so a PASSING test still shows this in the log.
            let line = format!(
                "V770-VERDICT case={case} exit={} hung={} reached_after_marker={after} minidumps={dumps} out={:?}\n",
                code.map_or("none".into(), |c| format!("0x{:08x}", c as u32)),
                status.is_none(),
                out.lines().filter(|l| l.starts_with("V770-")).collect::<Vec<_>>()
            );
            {
                use std::io::Write;
                let _ = std::io::stderr().write_all(line.as_bytes());
                if let Some(p) = std::env::var_os("GITHUB_STEP_SUMMARY") {
                    if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(p) {
                        let _ = f.write_all(line.as_bytes());
                    }
                }
            }
            got.insert(*case, (after, code, dumps, out));
        }
        // v790 contract. A plugin C++ throw is an Err the host survives, with
        // what() intact, through plain guarded AND catch_unwind (no panic).
        for c in ["cxx_direct", "cxx_catch_unwind"] {
            let (after, code, dumps, out) = &got[c];
            assert!(*after && *code == Some(0), "{c}: process must live (exit 0): {code:?} {out}");
            assert!(out.contains("ffiguard test throw"), "{c}: what() must survive: {out}");
            assert_eq!(*dumps, 0, "{c}: a caught throw is not a crash");
        }
        assert!(got["cxx_catch_unwind"].3.contains("panicked=false"), "{}", got["cxx_catch_unwind"].3);
        // AV POLICY (pinned): the shim is /EHsc = C++ exceptions only. An
        // access violation is NOT swallowed - it reaches crash.rs' filter:
        // exit 0xc0000005 + exactly one minidump, never the AFTER marker.
        let (after, code, dumps, _) = &got["av_direct"];
        assert!(!*after, "an AV must not be swallowed by guarded");
        assert_eq!(*code, Some(0xc0000005u32 as i32), "AV must die with the AV code");
        assert_eq!(*dumps, 1, "AV must leave one minidump");
    }

    /// v790: the build seam. `guarded` routes through the C++ shim everywhere
    /// except the gnullvm cross-check, and build.rs forces /EHsc on MSVC so
    /// `catch(...)` can never swallow an SEH access violation.
    #[test]
    fn v790_shim_seam_pinned() {
        let rs = include_str!("ffiguard.rs");
        let b = include_str!("../build.rs");
        let g = concat!("pub const GUARD: bool = cfg!(not(all(windows, target_env = ", "\"gnu\")));");
        assert!(rs.contains(g));
        assert!(GUARD == cfg!(not(all(windows, target_env = "gnu"))));
        assert!(b.contains(concat!("flag(\"/EH", "sc\")")), "build.rs must pin /EHsc");
        // ONE build_shim() helper feeds BOTH archives (shim + fixtures).
        assert_eq!(b.matches(concat!("flag(\"/EH", "sc\")")).count(), 1);
        assert!(b.contains("build_shim(true)"), "MSVC must call the helper");
        assert!(!b.contains(concat!("/EH", "a")), "never async EH: it would swallow AVs");
    }

    #[test]
    fn v42_ffiguard_passes_values_through() {
        assert_eq!(guarded(|| String::from("ok")).unwrap(), "ok");
        let v: Vec<u32> = guarded(|| vec![1, 2, 3]).unwrap();
        assert_eq!(v.len(), 3);
        // Err path runs the closure NOT at all is not the contract: a
        // successful call runs it exactly once (out is taken).
        let mut n = 0u32;
        let _ = guarded(|| n += 1);
        assert_eq!(n, 1);
    }
}
