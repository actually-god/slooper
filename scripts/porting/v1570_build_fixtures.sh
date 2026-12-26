#!/bin/sh
# v1570 (card t_122b9557): build the CLAP input-layout fixture for BOTH OSes.
#  - v1570-inputs.clap       ELF (host pins)
#  - v1570-inputs-win.clap   PE twin (llvm-mingw, static)
# Same doctrine as v1021: binaries COMMITTED under tests/fixtures/v1570, CI
# never rebuilds C.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
out="$root/tests/fixtures/v1570"
mkdir -p "$out"

cc_host=${CC:-cc}
"$cc_host" -O2 -fPIC -shared -I "$root/vendor/clap-headers/include" \
    -o "$out/v1570-inputs.clap" "$here/v1570_clap_inputs_fixture.c" -lm
echo "built $out/v1570-inputs.clap"

mingw_gcc=${W6_MINGW_GCC:-$HOME/Tools/llvm-mingw-20261104-ucrt-ubuntu-22.04-x86_64/bin/x86_64-w64-mingw32-gcc}
if [ -x "$mingw_gcc" ]; then
    "$mingw_gcc" -O2 -static -shared -I "$root/vendor/clap-headers/include" \
        -o "$out/v1570-inputs-win.clap" "$here/v1570_clap_inputs_fixture.c"
    echo "built $out/v1570-inputs-win.clap (via $mingw_gcc)"
else
    echo "WARN: llvm-mingw not at $mingw_gcc - PE twin NOT rebuilt" >&2
fi
