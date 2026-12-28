#!/bin/sh
# v710 (card t_473f1089): build the fixed-latency (100 samples) delay fixtures,
# one per plugin format. Same doctrine as v520: .dll/.clap-win statically
# linked, binaries COMMITTED under tests/fixtures/v710, CI never rebuilds.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
out="$root/tests/fixtures/v710"
mkdir -p "$out"
cc_host=${CC:-cc}
"$cc_host" -O2 -fPIC -shared -o "$out/v710-lat-vst3.so" "$here/v710_lat_vst3_fixture.c"
"$cc_host" -O2 -fPIC -shared -o "$out/v710-lat-vst2.so" "$here/v710_lat_vst2_fixture.c"
"$cc_host" -O2 -fPIC -shared -I "$root/vendor/clap-headers/include" \
    -o "$out/v710-lat.clap" "$here/v710_lat_clap_fixture.c" -lm
echo "built host fixtures in $out"
mingw_gcc=${W6_MINGW_GCC:-$HOME/Tools/llvm-mingw-20261104-ucrt-ubuntu-22.04-x86_64/bin/x86_64-w64-mingw32-gcc}
if [ -x "$mingw_gcc" ]; then
	"$mingw_gcc" -O2 -static -shared -o "$out/v710-lat-vst3.dll" "$here/v710_lat_vst3_fixture.c"
	"$mingw_gcc" -O2 -static -shared -o "$out/v710-lat-vst2.dll" "$here/v710_lat_vst2_fixture.c"
	"$mingw_gcc" -O2 -static -shared -I "$root/vendor/clap-headers/include" \
	    -o "$out/v710-lat-win.clap" "$here/v710_lat_clap_fixture.c"
	echo "built windows fixtures via $mingw_gcc"
else
	echo "WARN: llvm-mingw not at $mingw_gcc - Windows binaries NOT rebuilt" >&2
fi
