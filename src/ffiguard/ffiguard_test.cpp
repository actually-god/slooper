// v362 (t_ac999843): test-only throw fixtures for the v42_ffiguard_* pins.
// Built into a SEPARATE static archive that only `cfg(test)` links
// (src/ffiguard.rs #[link]) so the shipped binaries never carry throw entrypoints.
#include <stdexcept>

extern "C" {
void fg_raise_std(void *) { throw std::runtime_error("ffiguard test throw"); }
void fg_raise_other(void *) { throw 42; }
}
