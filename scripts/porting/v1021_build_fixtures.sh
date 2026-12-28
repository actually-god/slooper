#!/bin/sh
# v1021 (card t_ce8d56d8): build the 3-input-port CLAP fixture for BOTH OSes.
#  - v1021-3in.clap       ELF (host pins)
#  - v1021-3in-win.clap   PE twin (llvm-mingw, static)
# Same doctrine as v520/v710: binaries COMMITTED under tests/fixtures/v1021,
# CI never rebuilds C. The fixture declares 3 input ports and records what
# the host presented (audio_inputs_count + silent-entry observers) so the
# v1021 pins can prove audio_inputs_count == audio-ports->count(true).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
out="$root/tests/fixtures/v1021"
mkdir -p "$out"

cc_host=${CC:-cc}
"$cc_host" -O2 -fPIC -shared -I "$root/vendor/clap-headers/include" \
    -o "$out/v1021-3in.clap" "$here/v1021_clap_3in_fixture.c" -lm
echo "built $out/v1021-3in.clap"

mingw_gcc=${W6_MINGW_GCC:-$HOME/Tools/llvm-mingw-20261104-ucrt-ubuntu-22.04-x86_64/bin/x86_64-w64-mingw32-gcc}
if [ -x "$mingw_gcc" ]; then
    "$mingw_gcc" -O2 -static -shared -I "$root/vendor/clap-headers/include" \
        -o "$out/v1021-3in-win.clap" "$here/v1021_clap_3in_fixture.c"
    echo "built $out/v1021-3in-win.clap (via $mingw_gcc)"
else
    echo "WARN: llvm-mingw not at $mingw_gcc - PE twin NOT rebuilt" >&2
fi