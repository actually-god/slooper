/* v3030 (card t_8f1f280b): the v710 VST2 delay with a load-time import from
 * a private DLL, v3030-dep.dll, shipped in the plugin's own folder. The host
 * must let Windows search that folder or LoadLibrary fails with error 126.
 * Windows only. Rebuild with scripts/porting/v3030_build_fixtures.sh */
#define VSTPluginMain v3030_inner_main
#include "v710_lat_vst2_fixture.c"
#undef VSTPluginMain

__declspec(dllimport) int v3030_dep(void);

W6EXPORT void *VSTPluginMain(void *host_callback) {
    return v3030_dep() == 3030 ? v3030_inner_main(host_callback) : 0;
}
