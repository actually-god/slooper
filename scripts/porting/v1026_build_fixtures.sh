#!/bin/sh
# v1026 (card t_3f2da7be): build the request_restart CLAP fixture for BOTH OSes.
#  - v1026-restart.clap       ELF (host pins)
#  - v1026-restart-win.clap   PE twin (llvm-mingw, static)
# Same doctrine as v520/v710/v1023: binaries COMMITTED under tests/fixtures/v1026,
# CI never rebuilds C. The fixture calls host->request_restart once and counts
# activate/deactivate/start/stop so the v1026 pins can prove the host honors it.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
out="$root/tests/fixtures/v1026"
mkdir -p "$out"

cc_host=${CC:-cc}
"$cc_host" -O2 -fPIC -shared -I "$root/vendor/clap-headers/include" \
    -o "$out/v1026-restart.clap" "$here/v1026_clap_restart_fixture.c" -lm
echo "built $out/v1026-restart.clap"

mingw_gcc=${W6_MINGW_GCC:-$HOME/Tools/llvm-mingw-20261104-ucrt-ubuntu-22.04-x86_64/bin/x86_64-w64-mingw32-gcc}
if [ -x "$mingw_gcc" ]; then
    "$mingw_gcc" -O2 -static -shared -I "$root/vendor/clap-headers/include" \
        -o "$out/v1026-restart-win.clap" "$here/v1026_clap_restart_fixture.c"
    echo "built $out/v1026-restart-win.clap (via $mingw_gcc)"
else
    echo "WARN: llvm-mingw not at $mingw_gcc - PE twin NOT rebuilt" >&2
fi
