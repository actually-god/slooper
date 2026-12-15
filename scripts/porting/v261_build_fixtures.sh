#!/bin/sh
# v261 (card t_4f016777): build the side-chain fixtures for BOTH OSes.
#  - v261-sc-vst3.{so,dll}  raw-C VST3 plugin with a SideChain input bus
#    (same doctrine as v66_build_fixtures.sh: static .dll, COMMITTED
#    binaries, CI never rebuilds).
#  - v261-sc.clap           raw-C CLAP plugin declaring a second non-main
#    input port (ELF).
#  - v261-sc-win.clap       PE twin of the same C source (llvm-mingw,
#    static; claphost's fixture_sc_clap() selects it on Windows so the
#    v261_sc_clap_* pins run on the windows-native lane).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
out="$root/tests/fixtures/v261"
mkdir -p "$out"

cc_host=${CC:-cc}
"$cc_host" -O2 -fPIC -shared -o "$out/v261-sc-vst3.so" "$here/v261_sc_vst3_fixture.c"
echo "built $out/v261-sc-vst3.so"

"$cc_host" -O2 -fPIC -shared -I "$root/vendor/clap-headers/include" \
    -o "$out/v261-sc.clap" "$here/v261_clap_sc_fixture.c" -lm
echo "built $out/v261-sc.clap"

mingw_gcc=${W6_MINGW_GCC:-$HOME/Tools/llvm-mingw-20261104-ucrt-ubuntu-22.04-x86_64/bin/x86_64-w64-mingw32-gcc}
if [ -x "$mingw_gcc" ]; then
	"$mingw_gcc" -O2 -static -shared -o "$out/v261-sc-vst3.dll" "$here/v261_sc_vst3_fixture.c"
	echo "built $out/v261-sc-vst3.dll (via $mingw_gcc)"
	"$mingw_gcc" -O2 -static -shared -I "$root/vendor/clap-headers/include" \
	    -o "$out/v261-sc-win.clap" "$here/v261_clap_sc_fixture.c"
	echo "built $out/v261-sc-win.clap (via $mingw_gcc)"
else
	echo "WARN: llvm-mingw not at $mingw_gcc — .dll NOT rebuilt (set W6_MINGW_GCC)" >&2
fi
