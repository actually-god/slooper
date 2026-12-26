#!/bin/sh
# v1670 (card t_5f102ac3): build the note-generating VST3 fixture for BOTH
# OSes. Same doctrine as v401: the .dll is statically linked, the binaries
# are COMMITTED (tests/fixtures/v1670), CI never rebuilds them.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
out="$root/tests/fixtures/v1670"
mkdir -p "$out"

"${CC:-cc}" -O2 -fPIC -shared -o "$out/v1670-seq-vst3.so" "$here/v1670_seq_vst3_fixture.c"
echo "built $out/v1670-seq-vst3.so"

mingw_gcc=${W6_MINGW_GCC:-$HOME/Tools/llvm-mingw-20261104-ucrt-ubuntu-22.04-x86_64/bin/x86_64-w64-mingw32-gcc}
if [ -x "$mingw_gcc" ]; then
	"$mingw_gcc" -O2 -static -shared -o "$out/v1670-seq-vst3.dll" "$here/v1670_seq_vst3_fixture.c"
	echo "built $out/v1670-seq-vst3.dll (via $mingw_gcc)"
else
	echo "WARN: llvm-mingw not at $mingw_gcc - .dll NOT rebuilt (set W6_MINGW_GCC)" >&2
fi
