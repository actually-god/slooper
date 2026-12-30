#!/bin/sh
# v66: build the VST3 program-list fixture for BOTH OSes (see the C header).
# Same doctrine as w6_build_fixtures.sh: the .dll is statically linked — a
# fixture importing mingw runtime DLLs would LoadLibrary-fail on a clean
# Windows CI runner. The binaries are COMMITTED (tests/fixtures/v66) — CI
# never rebuilds them, matching the w6 flow.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
out="$root/tests/fixtures/v66"
mkdir -p "$out"

cc_host=${CC:-cc}
"$cc_host" -O2 -fPIC -shared -o "$out/v66-vst3.so" "$here/v66_vst3_fixture.c"
echo "built $out/v66-vst3.so"
# v1570: three plugins in one bundle.
suite_out="$root/tests/fixtures/v1570"
mkdir -p "$suite_out"
"$cc_host" -O2 -fPIC -shared -o "$suite_out/v1570-suite.so" "$here/v1570_vst3_fixture.c"
echo "built $suite_out/v1570-suite.so"
# v1540: same plugin with an editor view and call counters.
view_out="$root/tests/fixtures/v1540"
mkdir -p "$view_out"
"$cc_host" -O2 -fPIC -shared -DSLOOPER_FIXTURE_VIEW -o "$view_out/v1540-vst3.so" "$here/v66_vst3_fixture.c"
echo "built $view_out/v1540-vst3.so"
# v1580: same plugin with a record of its own teardown.
down_out="$root/tests/fixtures/v1580"
mkdir -p "$down_out"
"$cc_host" -O2 -fPIC -shared -o "$down_out/v1580-vst3.so" "$here/v1580_vst3_fixture.c"
echo "built $down_out/v1580-vst3.so"
# v2540: same plugin as an effect whose level is heard.
gain_out="$root/tests/fixtures/v2540"
mkdir -p "$gain_out"
"$cc_host" -O2 -s -fPIC -shared -o "$gain_out/v2540-gain-vst3.so" "$here/v2540_gain_vst3_fixture.c"
echo "built $gain_out/v2540-gain-vst3.so"

mingw_gcc=${W6_MINGW_GCC:-$HOME/Tools/llvm-mingw-20261104-ucrt-ubuntu-22.04-x86_64/bin/x86_64-w64-mingw32-gcc}
if [ -x "$mingw_gcc" ]; then
	"$mingw_gcc" -O2 -static -shared -o "$out/v66-vst3.dll" "$here/v66_vst3_fixture.c"
	echo "built $out/v66-vst3.dll (via $mingw_gcc)"
	"$mingw_gcc" -O2 -static -shared -o "$suite_out/v1570-suite.dll" "$here/v1570_vst3_fixture.c"
	echo "built $suite_out/v1570-suite.dll"
	"$mingw_gcc" -O2 -static -shared -DSLOOPER_FIXTURE_VIEW -o "$view_out/v1540-vst3.dll" "$here/v66_vst3_fixture.c"
	echo "built $view_out/v1540-vst3.dll"
	"$mingw_gcc" -O2 -static -shared -o "$down_out/v1580-vst3.dll" "$here/v1580_vst3_fixture.c"
	echo "built $down_out/v1580-vst3.dll"
	"$mingw_gcc" -O2 -s -static -shared -o "$gain_out/v2540-gain-vst3.dll" "$here/v2540_gain_vst3_fixture.c"
	echo "built $gain_out/v2540-gain-vst3.dll"
else
	echo "WARN: llvm-mingw not at $mingw_gcc — .dll NOT rebuilt (set W6_MINGW_GCC)" >&2
fi
