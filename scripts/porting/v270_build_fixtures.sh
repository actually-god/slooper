#!/bin/sh
# v270 (card t_36d000e8): build the SLOW-INIT fixtures for BOTH OSes.
#  - v270-slow.clap        raw-C CLAP effect whose init() sleeps
#                          SLOOPER_V270_DELAY_MS (default 400) — Linux
#                          ELF. v270-slow-win.clap is the Windows PE twin
#                          (same C source, _WIN32 Sleep branch, statically
#                          linked — libloading wraps LoadLibraryExW, so a
#                          PE .clap loads on the parity lane; the v261-era
#                          "CLAP fixtures are Linux-only" note is superseded).
#  - v270-slow-vst3.{so,dll}  raw-C VST3 whose IComponent::initialize sleeps
#                          the same env — the .dll is statically linked
#                          (v66/w6 doctrine: a fixture importing mingw runtime
#                          DLLs would LoadLibrary-fail on a clean CI runner).
# The binaries are COMMITTED (tests/fixtures/v270) — CI never rebuilds them.
# The delay proves the headless-load law: add/restore returns to the GUI
# lane in <100 ms while dlopen/init proceeds on the plugin thread.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
out="$root/tests/fixtures/v270"
mkdir -p "$out"

cc_host=${CC:-cc}
"$cc_host" -O2 -fPIC -shared -I "$root/vendor/clap-headers/include" \
    -o "$out/v270-slow.clap" "$here/v270_slow_clap_fixture.c" -lm
echo "built $out/v270-slow.clap"

"$cc_host" -O2 -fPIC -shared -o "$out/v270-slow-vst3.so" "$here/v270_slow_vst3_fixture.c"
echo "built $out/v270-slow-vst3.so"

mingw_gcc=${W6_MINGW_GCC:-$HOME/Tools/llvm-mingw-20261104-ucrt-ubuntu-22.04-x86_64/bin/x86_64-w64-mingw32-gcc}
if [ -x "$mingw_gcc" ]; then
	"$mingw_gcc" -O2 -static -shared -o "$out/v270-slow-vst3.dll" "$here/v270_slow_vst3_fixture.c"
	echo "built $out/v270-slow-vst3.dll (via $mingw_gcc)"
	"$mingw_gcc" -O2 -static -shared -I "$root/vendor/clap-headers/include" \
	    -o "$out/v270-slow-win.clap" "$here/v270_slow_clap_fixture.c"
	echo "built $out/v270-slow-win.clap (via $mingw_gcc)"
else
	echo "WARN: llvm-mingw not at $mingw_gcc — .dll NOT rebuilt (set W6_MINGW_GCC)" >&2
fi
