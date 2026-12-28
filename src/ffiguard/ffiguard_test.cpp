// v362 (t_ac999843): test-only throw fixtures for the v42_ffiguard_* pins.
// Built into a SEPARATE static archive that only `cfg(test)` links
// (src/ffiguard.rs #[link]) so the shipped binaries never carry throw entrypoints.
#include <stdexcept>

extern "C" {
void fg_raise_std(void *) { throw std::runtime_error("ffiguard test throw"); }
void fg_raise_other(void *) { throw 42; }
}

// v770/v790: access-violation raiser, used ONLY by the Windows throw-matrix
// pin (ffiguard.rs v770_*) to prove an AV is NOT swallowed by the shim.
extern "C" {
void fg_raise_av(void *) { *(volatile int *)nullptr = 1; }
}
