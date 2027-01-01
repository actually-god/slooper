/* v3150 (card t_fed145e6): the v520 CLAP pass-through with a load-time import
 * from a private DLL shipped in the plugin's own folder.
 * Windows only. Rebuild with scripts/porting/v3150_build_fixtures.sh */
#define clap_entry v3150_inner_entry
#include "v520_tp_clap_fixture.c"
#undef clap_entry

__declspec(dllimport) int v3150_dep(void);

static bool v3150_init(const char *plugin_path) {
   return v3150_dep() == 3150 && entry_init(plugin_path);
}

CLAP_EXPORT const clap_plugin_entry_t clap_entry = {
   .clap_version = CLAP_VERSION_INIT,
   .init = v3150_init,
   .deinit = entry_deinit,
   .get_factory = entry_get_factory,
};
