#!/bin/sh
# v1023 (card t_18c8b380): build the 3-output-port CLAP fixture for BOTH OSes.
#  - v1023-3out.clap       ELF (host pins)
#  - v1023-3out-win.clap   PE twin (llvm-mingw, static)
# Same doctrine as v520/v710: binaries COMMITTED under tests/fixtures/v1023,
# CI never rebuilds C. The fixture declares 3 output ports and records what
# the host presented (audio_outputs_count + writable/extra_bad observers) so
# the v1023 pins can prove audio_outputs_count == audio-ports->count(false).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
out="$root/tests/fixtures/v1023"
mkdir -p "$out"

cc_host=${CC:-cc}
"$cc_host" -O2 -fPIC -shared -I "$root/vendor/clap-headers/include" \
    -o "$out/v1023-3out.clap" "$here/v1023_clap_3out_fixture.c" -lm
echo "built $out/v1023-3out.clap"

mingw_gcc=${W6_MINGW_GCC:-$HOME/Tools/llvm-mingw-20261104-ucrt-ubuntu-22.04-x86_64/bin/x86_64-w64-mingw32-gcc}
if [ -x "$mingw_gcc" ]; then
    "$mingw_gcc" -O2 -static -shared -I "$root/vendor/clap-headers/include" \
        -o "$out/v1023-3out-win.clap" "$here/v1023_clap_3out_fixture.c"
    echo "built $out/v1023-3out-win.clap (via $mingw_gcc)"
else
    echo "WARN: llvm-mingw not at $mingw_gcc - PE twin NOT rebuilt" >&2
fi