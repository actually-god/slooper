#!/bin/sh
# v3150 (card t_fed145e6): Windows VST3 and CLAP plugins that import a private
# DLL from their own folder. Binaries are COMMITTED under tests/fixtures/v3150,
# CI never rebuilds them. Each plugin has its own DLL: Windows reuses a loaded
# DLL by name, so a shared one would let the first test hide a failure in the
# second.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
out="$root/tests/fixtures/v3150"
mkdir -p "$out"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
gcc=${W6_MINGW_GCC:-$HOME/Tools/llvm-mingw-20261104-ucrt-ubuntu-22.04-x86_64/bin/x86_64-w64-mingw32-gcc}
for kind in vst3 clap; do
	"$gcc" -O2 -s -static -shared -o "$out/v3150-$kind-dep.dll" "$here/v3150_dep.c" "-Wl,--out-implib,$tmp/$kind.lib"
done
"$gcc" -O2 -s -static -shared -o "$out/v3150-sibling-vst3.dll" "$here/v3150_sibling_vst3_fixture.c" "$tmp/vst3.lib"
"$gcc" -O2 -s -static -shared -I "$root/vendor/clap-headers/include" \
	-o "$out/v3150-sibling-win.clap" "$here/v3150_sibling_clap_fixture.c" "$tmp/clap.lib"
