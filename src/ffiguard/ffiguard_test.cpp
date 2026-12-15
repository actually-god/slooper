// v362 (t_ac999843): test-only throw fixtures for the v42_ffiguard_* pins.
// Built into a SEPARATE static archive that only `cfg(test)` links
// (src/ffiguard.rs #[link]) so the shipped binaries never carry throw entrypoints.
#include <stdexcept>

extern "C" {
void fg_raise_std(void *) { throw std::runtime_error("ffiguard test throw"); }
void fg_raise_other(void *) { throw 42; }
}

// v770 (t_a1ecf124): extra raisers + an MSVC SEH twin, used ONLY by the
// Windows throw-measurement pin (ffiguard.rs v770_*). Built into the same
// test-only archive (build.rs: msvc target only).
extern "C" {
void fg_raise_av(void *) { *(volatile int *)nullptr = 1; }
}
#ifdef _MSC_VER
#include <windows.h>
extern "C" {
typedef void (*fg_fn2)(void *ctx);
// Candidate Windows twin: SEH filter OUTSIDE (no C++ objects in this frame,
// so __try is legal), the C++ catch shim INSIDE it. Returns 0 ok,
// 3 = SEH exception caught (code written to *code).
int fg_try_call_seh(int (*inner)(fg_fn2, void *, char *, int), fg_fn2 fn,
                    void *ctx, char *err, int errlen, unsigned long *code) {
  __try {
    return inner(fn, ctx, err, errlen);
  } __except (EXCEPTION_EXECUTE_HANDLER) {
    *code = GetExceptionCode();
    return 3;
  }
}
}
#endif
