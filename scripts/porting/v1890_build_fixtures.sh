#!/bin/sh
# v1890 (card t_72cc7128): build the patch fixtures (VST2 with programs, VST2
# with a state chunk, CLAP). Same doctrine as v710: Windows binaries statically
# linked, all of them COMMITTED under tests/fixtures/v1890, CI never rebuilds.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
out="$root/tests/fixtures/v1890"
mkdir -p "$out"

build() { # compiler and flags, library suffix, CLAP name suffix
	$1 -O2 -s -shared -o "$out/v1890-program.$2" "$here/v1890_patch_vst2_fixture.c" -lm
	$1 -O2 -s -shared -DV1890_CHUNK -o "$out/v1890-chunk.$2" "$here/v1890_patch_vst2_fixture.c" -lm
	$1 -O2 -s -shared -I "$root/vendor/clap-headers/include" \
		-o "$out/v1890-patch$3.clap" "$here/v1890_patch_clap_fixture.c" -lm
}
build "${CC:-cc} -fPIC" so ""
mingw_gcc=${W6_MINGW_GCC:-$HOME/Tools/llvm-mingw-20261104-ucrt-ubuntu-22.04-x86_64/bin/x86_64-w64-mingw32-gcc}
if [ -x "$mingw_gcc" ]; then
	build "$mingw_gcc -static" dll -win
else
	echo "WARN: llvm-mingw not at $mingw_gcc - Windows binaries NOT rebuilt" >&2
fi
ls -l "$out"
