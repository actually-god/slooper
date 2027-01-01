#!/bin/sh
# v3030 (card t_8f1f280b): a Windows VST2 plugin that imports a private DLL
# from its own folder. Binaries are COMMITTED under tests/fixtures/v3030, CI
# never rebuilds them.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out="$here/../../tests/fixtures/v3030"
mkdir -p "$out"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
gcc=${W6_MINGW_GCC:-$HOME/Tools/llvm-mingw-20261104-ucrt-ubuntu-22.04-x86_64/bin/x86_64-w64-mingw32-gcc}
"$gcc" -O2 -static -shared -o "$out/v3030-dep.dll" "$here/v3030_dep.c" "-Wl,--out-implib,$tmp/dep.lib"
"$gcc" -O2 -static -shared -o "$out/v3030-sibling-vst2.dll" "$here/v3030_sibling_vst2_fixture.c" "$tmp/dep.lib"
