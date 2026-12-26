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

#[cfg(not(all(windows, target_env = "gnu")))]
pub fn guarded<R, F: FnOnce() -> R>(f: F) -> Result<R, String> {
    use std::ffi::c_void;
    // The block is C-unwind too: the shim rethrows a glibc forced unwind.
    extern "C-unwind" {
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

/// v1560: holds pthread cancellation off on the calling thread until dropped.
///
/// WHY: PipeWire-JACK stops its data loop with `pthread_cancel`. glibc runs
/// that as a forced unwind from the next cancellation point, and a frame that
/// catches it without rethrowing aborts the whole process ("FATAL: exception
/// not rethrown"). Inside an audio callback such frames are the jack crate's
/// `catch_unwind` (the measured crash) and whatever `catch (...)` a plugin
/// library holds, neither of which we can edit. While this guard is alive the
/// request stays pending and takes effect at the loop's next cancellation
/// point, outside the callback. No allocation, lock or syscall.
#[must_use]
pub struct CancelGuard {
    #[cfg(target_os = "linux")]
    prior: std::ffi::c_int,
}

#[cfg(target_os = "linux")]
extern "C" {
    fn pthread_setcancelstate(state: std::ffi::c_int, old: *mut std::ffi::c_int)
        -> std::ffi::c_int;
}

impl CancelGuard {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        #[cfg(target_os = "linux")]
        {
            const PTHREAD_CANCEL_DISABLE: std::ffi::c_int = 1;
            let mut prior = 0;
            // SAFETY: changes only the calling thread's own cancel state.
            unsafe { pthread_setcancelstate(PTHREAD_CANCEL_DISABLE, &mut prior) };
            CancelGuard { prior }
        }
        #[cfg(not(target_os = "linux"))]
        CancelGuard {}
    }
}

#[cfg(target_os = "linux")]
impl Drop for CancelGuard {
    fn drop(&mut self) {
        // SAFETY: restores this thread's own earlier state (the guard is only
        // ever a stack local of one callback).
        unsafe { pthread_setcancelstate(self.prior, std::ptr::null_mut()) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ============================================================= v1560
    // Thread cancellation. Each case runs in a CHILD (this libtest exe re-run
    // with --exact + an env var) because the failure mode is an abort.
    // std::thread is unusable here (its own catch_unwind eats the forced
    // unwind), so the victim is a raw pthread.
    #[cfg(target_os = "linux")]
    mod cancel {
        use super::super::*;
        use std::ffi::{c_int, c_void};
        use std::sync::atomic::{AtomicBool, Ordering};

        type Start = extern "C-unwind" fn(*mut c_void) -> *mut c_void;
        extern "C-unwind" {
            fn pause() -> c_int;
            fn usleep(usec: u32) -> c_int;
            fn pthread_create(
                t: *mut libc::pthread_t,
                attr: *const c_void,
                f: Start,
                arg: *mut c_void,
            ) -> c_int;
        }

        static ENTERED: AtomicBool = AtomicBool::new(false);
        static CANCEL_SENT: AtomicBool = AtomicBool::new(false);
        static INNER_DROPPED: AtomicBool = AtomicBool::new(false);
        static OUTER_DROPPED: AtomicBool = AtomicBool::new(false);
        static WORK_FINISHED: AtomicBool = AtomicBool::new(false);
        static RETURNED: AtomicBool = AtomicBool::new(false);

        struct Flag(&'static AtomicBool);
        impl Drop for Flag {
            fn drop(&mut self) {
                self.0.store(true, Ordering::SeqCst);
            }
        }

        extern "C-unwind" fn in_guarded(_: *mut c_void) -> *mut c_void {
            let _outer = Flag(&OUTER_DROPPED);
            let _ = guarded(|| {
                let _inner = Flag(&INNER_DROPPED);
                ENTERED.store(true, Ordering::SeqCst);
                loop {
                    // SAFETY: plain cancellation point.
                    unsafe { pause() };
                }
            });
            RETURNED.store(true, Ordering::SeqCst);
            std::ptr::null_mut()
        }

        /// The jack crate's shape: a Rust `catch_unwind` around the callback.
        extern "C-unwind" fn in_callback(_: *mut c_void) -> *mut c_void {
            let _ = std::panic::catch_unwind(|| {
                let _nc = CancelGuard::new();
                ENTERED.store(true, Ordering::SeqCst);
                while !CANCEL_SENT.load(Ordering::SeqCst) {
                    std::hint::spin_loop();
                }
                // SAFETY: a cancellation point with the request pending.
                unsafe { usleep(1000) };
                WORK_FINISHED.store(true, Ordering::SeqCst);
            });
            loop {
                // SAFETY: the loop's own cancellation point, outside the catch.
                unsafe { pause() };
            }
        }

        fn cancel_and_join(f: Start) {
            // SAFETY: a fresh thread, cancelled and joined exactly once.
            unsafe {
                let mut t: libc::pthread_t = std::mem::zeroed();
                let rc = pthread_create(&mut t, std::ptr::null(), f, std::ptr::null_mut());
                assert_eq!(rc, 0);
                while !ENTERED.load(Ordering::SeqCst) {
                    std::thread::yield_now();
                }
                assert_eq!(libc::pthread_cancel(t), 0);
                CANCEL_SENT.store(true, Ordering::SeqCst);
                let mut ret: *mut c_void = std::ptr::null_mut();
                assert_eq!(libc::pthread_join(t, &mut ret), 0);
                assert_eq!(ret as isize, -1, "thread must end as PTHREAD_CANCELED");
            }
        }

        /// Parent: re-run `name` in a child and demand a clean exit + marker.
        /// Returns false in the child, which then runs the case itself.
        fn ran_in_child(name: &str) -> bool {
            if std::env::var("SLOOPER_V1560_CASE").as_deref() == Ok(name) {
                return false;
            }
            let out = std::process::Command::new(std::env::current_exe().expect("harness exe"))
                .args(["--exact", &format!("ffiguard::tests::cancel::{name}")])
                .args(["--nocapture", "--test-threads=1"])
                .env("SLOOPER_V1560_CASE", name)
                .output()
                .expect("spawn child");
            let text = String::from_utf8_lossy(&out.stdout);
            assert!(
                out.status.success() && text.contains("V1560-SURVIVED"),
                "{name}: child died: {:?}\n{text}\n{}",
                out.status,
                String::from_utf8_lossy(&out.stderr)
            );
            true
        }

        #[test]
        fn v1560_cancel_inside_guarded_passes_through() {
            if ran_in_child("v1560_cancel_inside_guarded_passes_through") {
                return;
            }
            cancel_and_join(in_guarded);
            assert!(INNER_DROPPED.load(Ordering::SeqCst), "closure frame must unwind");
            assert!(OUTER_DROPPED.load(Ordering::SeqCst), "caller frame must unwind");
            assert!(!RETURNED.load(Ordering::SeqCst), "guarded must not swallow the cancel");
            println!("V1560-SURVIVED");
        }

        #[test]
        fn v1560_cancel_guard_defers_past_a_rust_catch() {
            if ran_in_child("v1560_cancel_guard_defers_past_a_rust_catch") {
                return;
            }
            cancel_and_join(in_callback);
            assert!(WORK_FINISHED.load(Ordering::SeqCst), "callback must run to its end");
            println!("V1560-SURVIVED");
        }
    }

    /// The JACK shim takes the guard before anything else in the callback.
    #[test]
    fn v1560_jack_process_holds_cancel_guard_first() {
        let src = include_str!("audio/jack.rs");
        let needle = concat!("impl ProcessHandler for ", "JackProc {");
        let body = src.split_once(needle).expect("shim missing").1;
        let body = body.split_once(concat!("-> ", "Control {")).expect("process missing").1;
        let first = body
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty() && !l.starts_with("//"))
            .expect("empty body");
        assert_eq!(first, "let _no_cancel = crate::ffiguard::CancelGuard::new();");
    }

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
        let g = concat!("#[cfg(not(all(windows, target_env = ", "\"gnu\")))]\npub fn guarded");
        assert!(rs.contains(g));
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
