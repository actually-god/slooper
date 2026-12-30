/* v2540: a VST3 effect whose "level" parameter is heard: out = in * level.
 * Built by v66_build_fixtures.sh from v66's plumbing.
 */
#define GetPluginFactory v66_unused_factory
#include "v66_vst3_fixture.c"
#undef GetPluginFactory

static const void* gain_vt[11];

static tresult gain_process(void* s, ProcessData* d) {
    tresult r = ap_process(s, d); /* takes the parameter changes, clears the outputs */
    if (!d || d->numInputs < 1 || d->numOutputs < 1) return r;
    AudioBusBuffers* in = (AudioBusBuffers*)d->inputs;
    AudioBusBuffers* out = (AudioBusBuffers*)d->outputs;
    float** from = (float**)in->channelBuffers;
    float** to = (float**)out->channelBuffers;
    for (int32_t c = 0; c < in->numChannels && c < out->numChannels; c++)
        for (int32_t k = 0; k < d->numSamples; k++) to[c][k] = (float)(from[c][k] * FX(s)->level);
    return r;
}

static tresult gain_create(void* s, const char* cid, const char* iid, void** out) {
    tresult r = fac_createInstance(s, cid, iid, out);
    if (r == kResultOk) FX(*out)->ap.vt = gain_vt;
    return r;
}

FX_API void* GetPluginFactory(void) {
    static const void* factory_vt[8];
    static Slot factory = { factory_vt, 0 };
    Slot* base = (Slot*)v66_unused_factory();
    memcpy(gain_vt, VT_AP, sizeof(VT_AP));
    gain_vt[9] = (void*)gain_process;
    memcpy(factory_vt, base->vt, 7 * sizeof(void*));
    factory_vt[6] = (void*)gain_create;
    return &factory;
}
