#!/bin/sh
# v520 (card t_d2de8ad2): build the host-TRANSPORT recording fixtures.
#  - v520-tp-vst3.{so,dll}  raw-C VST3 that records the ProcessContext it
#                           is handed (tempo / signature / playing / ppq)
#  - v520-tp.clap           raw-C CLAP that records clap_process.transport
#                           (ELF; v520-tp-win.clap is the PE twin)
# (the VST2 twin is the w6 fixture, extended with a getTime observer —
# scripts/porting/w6_build_fixtures.sh.)
# Same doctrine as v261/v270: the .dll/.clap-win are statically linked,
# the binaries are COMMITTED (tests/fixtures/v520), CI never rebuilds.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
out="$root/tests/fixtures/v520"
mkdir -p "$out"

cc_host=${CC:-cc}
"$cc_host" -O2 -fPIC -shared -o "$out/v520-tp-vst3.so" "$here/v520_tp_vst3_fixture.c"
echo "built $out/v520-tp-vst3.so"
"$cc_host" -O2 -fPIC -shared -I "$root/vendor/clap-headers/include" \
    -o "$out/v520-tp.clap" "$here/v520_tp_clap_fixture.c" -lm
echo "built $out/v520-tp.clap"

mingw_gcc=${W6_MINGW_GCC:-$HOME/Tools/llvm-mingw-20261104-ucrt-ubuntu-22.04-x86_64/bin/x86_64-w64-mingw32-gcc}
if [ -x "$mingw_gcc" ]; then
	"$mingw_gcc" -O2 -static -shared -o "$out/v520-tp-vst3.dll" "$here/v520_tp_vst3_fixture.c"
	echo "built $out/v520-tp-vst3.dll (via $mingw_gcc)"
	"$mingw_gcc" -O2 -static -shared -I "$root/vendor/clap-headers/include" \
	    -o "$out/v520-tp-win.clap" "$here/v520_tp_clap_fixture.c"
	echo "built $out/v520-tp-win.clap (via $mingw_gcc)"
else
	echo "WARN: llvm-mingw not at $mingw_gcc — Windows binaries NOT rebuilt (set W6_MINGW_GCC)" >&2
fi
