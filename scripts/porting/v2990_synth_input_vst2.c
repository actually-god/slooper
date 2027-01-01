/* A VST2 synth that also takes audio (effFlagsSynth set, numInputs = 1), the
 * Analog Lab V shape. Build from the repository root:
 * cc -O2 -fPIC -shared -s -o tests/fixtures/v2990/synth-in.so scripts/porting/v2990_synth_input_vst2.c
 * Linux only: Windows scans no VST2 folders. Reuses W6's AEffect. */
#define VSTPluginMain w6_main
#include "w6_vst2_fixture.c"
#undef VSTPluginMain

W6EXPORT void *VSTPluginMain(void *host_callback) {
    W6AEffect *fx = w6_main(host_callback);
    fx->flags |= 1 << 8; /* synth */
    return fx;
}
