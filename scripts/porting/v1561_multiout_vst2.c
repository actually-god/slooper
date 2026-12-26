/* Build from the repository root (set WIN_CC to llvm-mingw x86_64 gcc):
 * cc -O2 -fPIC -shared -o tests/fixtures/v1561/multiout.so scripts/porting/v1561_multiout_vst2.c
 * $WIN_CC -O2 -static -shared -s -o tests/fixtures/v1561/multiout.dll scripts/porting/v1561_multiout_vst2.c
 * Reuse W6's AEffect ABI, dispatcher and note-on observer. */
#define VSTPluginMain w6_main
#include "w6_vst2_fixture.c"
#undef VSTPluginMain

static void render(W6AEffect *e, float *const *in, float *const *out, int n) {
    (void)in;
    if (!g_note_ons)
        return;
    /* Write every pin, then verify the auxiliary buffers are independent.
     * The main pair averages to 3/8. Any alias destroys that signature. */
    for (int ch = 0; ch < e->numOutputs; ++ch)
        for (int i = 0; i < n; ++i)
            out[ch][i] = (ch + 1) * 0.25f;
    for (int ch = 2; ch < e->numOutputs; ++ch)
        for (int i = 0; i < n; ++i)
            if (out[ch][i] != (ch + 1) * 0.25f)
                out[0][i] = 0;
}

W6EXPORT void *VSTPluginMain(void *host_callback) {
    W6AEffect *fx = w6_main(host_callback);
    fx->numInputs = 0;
    fx->numOutputs = 8;
    fx->flags |= 1 << 8; /* synth */
    fx->processReplacing = render;
    return fx;
}
