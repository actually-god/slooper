/* v3150 (card t_fed145e6): the v520 VST3 pass-through with a load-time import
 * from a private DLL shipped in the plugin's own folder. The host must let
 * Windows search that folder or LoadLibrary fails with error 126.
 * Windows only. Rebuild with scripts/porting/v3150_build_fixtures.sh */
#define GetPluginFactory v3150_inner_factory
#include "v520_tp_vst3_fixture.c"
#undef GetPluginFactory

__declspec(dllimport) int v3150_dep(void);

FX_API void* GetPluginFactory(void) {
    return v3150_dep() == 3150 ? v3150_inner_factory() : 0;
}
