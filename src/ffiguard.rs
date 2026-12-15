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
//! Windows builds compile the fallback [`guarded`] (direct call, no shim):
//! the guard exists for the wine-bridge/`libstdc++` plugin world, and the
//! gnullvm cross-check gate must not require a target C++ toolchain.

/// True when a real catch shim is linked in (unix).
pub const GUARD: bool = cfg!(not(windows));

#[cfg(not(windows))]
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

#[cfg(windows)]
pub fn guarded<R>(f: impl FnOnce() -> R) -> Result<R, String> {
    // Native Windows plugin hosting: no shim, no bridge EH — direct call.
    Ok(f())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(windows))]
    #[link(name = "slooper_ffiguard_test", kind = "static")]
    extern "C" {
        fn fg_raise_std(ctx: *mut std::ffi::c_void);
        fn fg_raise_other(ctx: *mut std::ffi::c_void);
    }

    /// The whole crash fix rides on THIS: a C++ exception thrown from a
    /// C-callable frame, crossing a real Rust frame (the thunk), must land
    /// in `Err` with the process alive. If unwinding tables ever disappear
    /// (e.g. someone flips the release profile back to panic = "abort"),
    /// this test ABORTS the test process — loud, not silent.
    #[cfg(not(windows))]
    #[test]
    fn v42_ffiguard_catches_std_exception() {
        let r = guarded(|| unsafe { fg_raise_std(std::ptr::null_mut()) });
        let e = r.expect_err("the throw must surface as Err");
        assert!(
            e.contains("ffiguard test throw"),
            "what() must survive the trip: {e}"
        );
    }

    #[cfg(not(windows))]
    #[test]
    fn v42_ffiguard_catches_foreign_and_keeps_working() {
        let r = guarded(|| unsafe { fg_raise_other(std::ptr::null_mut()) });
        assert!(r.is_err());
        // The world still turns after a caught throw.
        assert_eq!(guarded(|| 7u32 * 6).unwrap(), 42);
    }

    // ===================================================== v770 (t_a1ecf124)
    // MEASUREMENT: what does a native Windows plugin's escaping C++ / SEH
    // exception do through the no-shim `guarded`? Each case runs in a CHILD
    // (this same libtest exe re-run with --exact + an env var) because a
    // fatal case kills its process; the parent bounds the wait, prints one
    // `V770-VERDICT` line per case (grep them from the CI log) and asserts
    // only what is already established: the benign passthrough works and the
    // candidate twins (C++ shim / SEH+C++ shim) survive their throws.
    #[cfg(all(windows, target_env = "msvc"))]
    #[link(name = "slooper_ffiguard_test", kind = "static")]
    extern "C-unwind" {
        fn fg_raise_std(ctx: *mut std::ffi::c_void);
        fn fg_raise_av(ctx: *mut std::ffi::c_void);
        fn fg_try_call(
            fun: extern "C-unwind" fn(*mut std::ffi::c_void),
            ctx: *mut std::ffi::c_void,
            err: *mut i8,
            errlen: i32,
        ) -> i32;
        fn fg_try_call_seh(
            inner: unsafe extern "C-unwind" fn(
                extern "C-unwind" fn(*mut std::ffi::c_void),
                *mut std::ffi::c_void,
                *mut i8,
                i32,
            ) -> i32,
            fun: extern "C-unwind" fn(*mut std::ffi::c_void),
            ctx: *mut std::ffi::c_void,
            err: *mut i8,
            errlen: i32,
            code: *mut u32,
        ) -> i32;
    }

    #[cfg(all(windows, target_env = "msvc"))]
    const V770_CASES: &[&str] = &[
        "cxx_direct",      // C++ throw through today's Windows `guarded`
        "av_direct",       // access violation through today's `guarded`
        "cxx_catch_unwind", // ... wrapped in std::panic::catch_unwind
        "cxx_shim",        // C++ throw through the unix shim compiled on MSVC
        "av_shim",         // AV through the C++ shim (catch(...) w/o /EHa)
        "av_seh",          // AV through __try/__except around the shim
    ];

    #[cfg(all(windows, target_env = "msvc"))]
    extern "C-unwind" fn v770_raise_cxx(p: *mut std::ffi::c_void) {
        unsafe { fg_raise_std(p) }
    }
    #[cfg(all(windows, target_env = "msvc"))]
    extern "C-unwind" fn v770_raise_av(p: *mut std::ffi::c_void) {
        unsafe { fg_raise_av(p) }
    }

    /// Run one case in THIS process (child mode). Prints the AFTER marker
    /// only if control returns to Rust.
    #[cfg(all(windows, target_env = "msvc"))]
    fn v770_run_case(case: &str) {
        use std::io::Write;
        use std::panic::{catch_unwind, AssertUnwindSafe};
        let np = std::ptr::null_mut();
        let mut msg = [0i8; 256];
        let say = |s: String| {
            println!("V770-AFTER {case}: {s}");
            let _ = std::io::stdout().flush();
        };
        println!("V770-BEFORE {case}");
        let _ = std::io::stdout().flush();
        match case {
            "cxx_direct" => {
                let r = guarded(|| unsafe { fg_raise_std(np) });
                say(format!("returned {:?}", r.is_ok()));
            }
            "av_direct" => {
                let r = guarded(|| unsafe { fg_raise_av(np) });
                say(format!("returned {:?}", r.is_ok()));
            }
            "cxx_catch_unwind" => {
                let r = catch_unwind(AssertUnwindSafe(|| guarded(|| unsafe { fg_raise_std(np) })));
                say(format!("catch_unwind is_err={}", r.is_err()));
            }
            "cxx_shim" => {
                let c = unsafe { fg_try_call(v770_raise_cxx, np, msg.as_mut_ptr(), 256) };
                say(format!("code={c}"));
            }
            "av_shim" => {
                let c = unsafe { fg_try_call(v770_raise_av, np, msg.as_mut_ptr(), 256) };
                say(format!("code={c}"));
            }
            "av_seh" => {
                let mut code = 0u32;
                let c = unsafe {
                    fg_try_call_seh(fg_try_call, v770_raise_av, np, msg.as_mut_ptr(), 256, &mut code)
                };
                say(format!("code={c} seh=0x{code:08x}"));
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
        let mut survived = std::collections::BTreeMap::new();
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
            survived.insert(*case, after && code == Some(0));
        }
        // The established facts (candidate twins survive; everything else is
        // MEASURED and read from the verdict lines above, not asserted).
        assert!(survived["cxx_shim"], "the C++ shim must catch a C++ throw on MSVC");
        assert!(survived["av_seh"], "the SEH+shim twin must survive an access violation");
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
